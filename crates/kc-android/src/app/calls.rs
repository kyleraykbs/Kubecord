//! Calls: joining and leaving, ringing, mute, volumes, and what the call
//! screens draw. The sessions do the work, as on the desktop (kc-ui's
//! `voice.rs`); the sound goes through [`kc_audio::plug`].

use std::collections::HashMap;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use kc_app::call_sounds::{CallSound, Wishes};
use kc_app::media;
use kc_app::media::portal::ShareSources;
use kc_app::media::share_audio::AudioShare;
use kc_app::media::video::VideoSettings;
use kc_app::session::{self, AccountId, Command, UiEvent, VoiceUiState};
use kc_app::volumes::{self, Volumes};
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Channel, ChannelType, RingAction, StartCall, State, StoreEvent, permissions};
use kc_video::plug::Incoming;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::accounts::{self, OnSide};
use super::call_sounds::Sounds;
use super::{Inner, Shared, to_json};

/// Avatars in a call are asked for at this many pixels.
const FACE: u32 = 256;
/// A join Discord does not answer is given up after this long.
const JOIN_LIMIT: Duration = Duration::from_secs(20);
/// Someone is rung for at most this long.
const RING_LIMIT: Duration = Duration::from_secs(60);
/// In a call's first moments Discord may list nobody as rung (the desktop's
/// `RING_GRACE`).
const RING_GRACE: Duration = Duration::from_secs(4);
/// Voice states come in bursts; the interface hears of one.
const GATHER: Duration = Duration::from_millis(60);
/// How long leaving a call may take to be confirmed.
const LEAVE_LIMIT: Duration = Duration::from_secs(10);
/// How long a stream's still is taken for the newest, and "it has none" for
/// true (the desktop's `stream_preview.rs`).
const STILL_FRESH: Duration = Duration::from_secs(30);
const STILL_MISSING: Duration = Duration::from_secs(2);

/// What the call screens ask for.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// Joins a voice channel, or the call in a DM (starting it if there is
    /// none, which rings the others).
    JoinCall {
        channel: Snowflake,
        /// Off: a call started here rings nobody.
        #[serde(default = "super::yes")]
        ring: bool,
    },
    /// Joins the call that rings us; never rings anyone back.
    AcceptCall { channel: Snowflake },
    LeaveCall,
    DeclineCall { channel: Snowflake },
    Mute { muted: bool },
    Deafen { deafened: bool },
    /// `volume` is a slider's position: 1 is normal.
    UserVolume { user: Snowflake, volume: f64 },
    /// Turns the camera on. Only ever asked for by the person. Answers
    /// whether it will be tried, as `Share` does.
    Camera { quality: Quality },
    CameraOff,
    /// Shares the screen Android just let us have, with what the other apps
    /// play when `sound`.
    Share { quality: Quality, sound: bool },
    /// Those of a DM's call who are not in it, with what can be done.
    Ringable { channel: Snowflake },
    /// Rings `user`, or stops that; none: everyone.
    Ring { channel: Snowflake, user: Option<Snowflake> },
    /// The still Discord keeps of someone's stream: a `streamStill` event
    /// has its address, or none.
    StreamStill { user: Snowflake },
    /// Changes the running share.
    TuneShare { quality: Quality, sound: bool },
    StopShare,
    /// Opens someone's stream, instead of the one open now.
    Watch { user: Snowflake },
    StopWatching,
    /// How loud someone's stream is, apart from their voice.
    StreamVolume { user: Snowflake, volume: f64 },
    /// The call the account is in.
    Call,
    /// The call in a channel, whoever is in it.
    CallIn { channel: Snowflake },
    /// Who is in each voice channel of a server.
    VoicePeople { server: Snowflake },
    /// The DMs with a call going on.
    DmCalls,
    /// Which sounds of a call are wanted.
    Sounds { wishes: Wishes },
}

/// A video's size and framerate, as the desktop offers them.
#[derive(Clone, Copy, Deserialize)]
pub(super) struct Quality {
    height: u32,
    fps: u32,
}

impl Quality {
    /// The desktop's settings for it, everything else at its defaults.
    fn settings(self) -> VideoSettings {
        let height = self.height.clamp(180, 1080);
        let width = (height * 16 / 9).next_multiple_of(2);
        let fps = self.fps.clamp(5, 60);
        VideoSettings {
            width,
            height,
            fps,
            bitrate_kbps: VideoSettings::automatic_bitrate_kbps(width, height, fps),
            ..VideoSettings::default()
        }
    }
}

/// Our own share.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Share {
    #[default]
    Off,
    Starting,
    Live,
}

/// How the connection to the voice server is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Link {
    #[default]
    Connecting,
    Connected,
    Reconnecting,
}

#[derive(Default)]
pub(super) struct Calls {
    /// Whose call it is, or was last: not always the account in front.
    account: Option<AccountId>,
    /// The channel being joined, until the call has a connection.
    joining: Option<Snowflake>,
    /// Counts joins, so an old one's time limit does nothing.
    joins: u64,
    link: Link,
    /// We hung up, and the session has not said so yet: what it still says
    /// about the old call is not news.
    left: Option<Instant>,
    /// The channel ringing us, and on which account.
    ringing: Option<(AccountId, Snowflake)>,
    /// The DM whose others we are ringing, and since when.
    calling: Option<(Snowflake, Instant)>,
    volumes: Option<HashMap<Snowflake, f32>>,
    stream_volumes: Option<HashMap<Snowflake, f32>>,
    soundboard_volumes: Option<HashMap<Snowflake, f32>>,
    /// The videos arriving, by whose they are and whether it is their
    /// stream. Our own camera is among them.
    videos: HashMap<(Snowflake, bool), Incoming>,
    share: Share,
    pub(super) sounds: Sounds,
    /// A picture of our stream is being sent, and the one to send after it.
    still: Option<Option<Vec<u8>>>,
    /// What the connection was last told about a stage's audience.
    pub(super) suppressed: bool,
    /// Where streams' stills are (none: it has none), and when Discord said.
    stills: HashMap<String, (Instant, Option<String>)>,
    /// The interface is about to be told of a change.
    telling: bool,
}

impl Calls {
    fn volumes(&mut self) -> &mut HashMap<Snowflake, f32> {
        self.volumes.get_or_insert_with(|| Volumes::load().users())
    }

    fn stream_volumes(&mut self) -> &mut HashMap<Snowflake, f32> {
        self.stream_volumes.get_or_insert_with(|| Volumes::load().streams())
    }

    pub(super) fn soundboard_volumes(&mut self) -> &mut HashMap<Snowflake, f32> {
        self.soundboard_volumes.get_or_insert_with(|| Volumes::load().soundboard())
    }

    /// The call is over: nothing of it is shown or sent.
    fn end_video(&mut self) {
        self.videos.clear();
        self.stills.clear();
        self.share = Share::Off;
        self.still = None;
    }

    fn leaving(&self) -> bool {
        self.left.is_some_and(|left| left.elapsed() < LEAVE_LIMIT)
    }

    /// The session says we are in `channel`. False when that is about a call
    /// already left, or not the one being joined.
    fn joined(&mut self, voice: Option<Snowflake>, channel: Snowflake) -> bool {
        if self.leaving() || self.joining.is_some_and(|joining| joining != channel) {
            return false;
        }
        self.joining = None;
        // Said once when the connection starts and again when it is made
        // (also after a reconnect); a move starts over.
        self.link = if voice == Some(channel) { Link::Connected } else { Link::Connecting };
        true
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    id: String,
    name: String,
    avatar: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    looks: Option<crate::looks::Looks>,
    me: bool,
    muted: bool,
    deafened: bool,
    /// By a moderator, not by their own choice.
    server_muted: bool,
    server_deafened: bool,
    /// Sharing a screen, or a camera.
    streaming: bool,
    video: bool,
    /// The arriving video of each, for `CallVideo.next`; none before its
    /// first keyframe, and for a stream nobody opened.
    camera: Option<u64>,
    stream: Option<u64>,
    stream_volume: f64,
    /// The volume slider's position.
    volume: f64,
    /// How loud the sounds they play are.
    soundboard_volume: f64,
    /// In a stage's audience, and there with a hand up.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    listening: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    hand: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CallView {
    /// Whose call it is, and their name when another account is shown.
    account: String,
    account_name: Option<String>,
    channel: String,
    title: String,
    /// The server; none for a DM.
    server: Option<String>,
    /// The DM's own picture.
    icon: Option<String>,
    /// `connecting`, `connected`, `reconnecting`, or `none` when the account
    /// is not in this call.
    state: &'static str,
    muted: bool,
    deafened: bool,
    /// The others are being rung.
    calling: bool,
    /// What plays while they are rung; none when switched off.
    ring_sound: Option<String>,
    can_join: bool,
    /// Why not, when it cannot be joined.
    refusal: Option<&'static str>,
    /// When the call began (Unix ms), if known exactly.
    since: Option<u64>,
    /// Our camera is on.
    camera: bool,
    /// Our own share: `off`, `starting` or `live`.
    share: &'static str,
    /// Whose stream is open.
    watching: Option<String>,
    /// Whether the account may send video here.
    can_share: bool,
    /// In a stage channel only.
    stage: Option<super::stage::Stage>,
    people: Vec<Person>,
}

/// Who is in a channel's call, by name.
fn people(state: &State, channel: &Channel, own: Option<&VoiceUiState>, calls: &mut Calls) -> Vec<Person> {
    calls.volumes();
    calls.stream_volumes();
    calls.soundboard_volumes();
    let calls = &*calls;
    let slider = |volumes: &Option<HashMap<Snowflake, f32>>, user| {
        let gain = volumes.as_ref().and_then(|volumes| volumes.get(&user)).copied().unwrap_or(1.0);
        volumes::gain_to_slider(f64::from(gain))
    };
    let here = own.is_some_and(|own| own.channel_id == channel.id);
    let video = |user, stream| calls.videos.get(&(user, stream)).filter(|_| here).map(|video| video.id);
    let me = state.my_id();
    let guild = channel.guild_id;
    let stage = channel.kind == ChannelType::GuildStageVoice;
    let mut people: Vec<Person> = state
        .voice_states
        .values()
        .filter(|voice| voice.channel_id == Some(channel.id))
        .filter_map(|voice| {
            let user = state.users.get(&voice.user_id)?;
            let own_picture = guild.and_then(|guild| {
                let hash = state.member(guild, user.id)?.avatar.clone()?;
                Some(cdn::member_avatar(guild, user.id, &hash, FACE))
            });
            // Our own switches show at once, not when Discord echoes them.
            let (muted, deafened) = own
                .filter(|_| Some(user.id) == me)
                .and_then(|own| own.own_flags(channel.id))
                .unwrap_or((voice.self_mute, voice.self_deaf));
            Some(Person {
                id: user.id.to_string(),
                name: state.display_name(guild, user),
                avatar: own_picture.unwrap_or_else(|| cdn::user_avatar(user.id, user.avatar.as_deref(), FACE)),
                looks: crate::looks::looks(state, guild, user),
                me: Some(user.id) == me,
                muted: voice.mute || muted,
                deafened: voice.deaf || deafened,
                server_muted: voice.mute,
                server_deafened: voice.deaf,
                streaming: voice.self_stream,
                video: voice.self_video,
                camera: video(user.id, false),
                stream: video(user.id, true),
                volume: slider(&calls.volumes, user.id),
                stream_volume: slider(&calls.stream_volumes, user.id),
                soundboard_volume: slider(&calls.soundboard_volumes, user.id),
                listening: stage && voice.suppress,
                hand: stage && voice.suppress && voice.request_to_speak_timestamp.is_some(),
            })
        })
        .collect();
    people.sort_by_key(|person| person.name.to_lowercase());
    people
}

/// Why the account cannot join a channel's call; none when it can.
fn refusal(state: &State, channel: &Channel, people: usize) -> Option<&'static str> {
    if channel.is_private() {
        return None;
    }
    if !matches!(channel.kind, ChannelType::GuildVoice | ChannelType::GuildStageVoice) {
        return Some("This is not a voice channel");
    }
    if !state.can(channel.id, permissions::CONNECT) {
        return Some("You do not have permission to join");
    }
    let full = channel.user_limit.is_some_and(|limit| limit > 0 && people >= limit as usize);
    (full && !state.can(channel.id, permissions::MOVE_MEMBERS)).then_some("This channel is full")
}

/// Whether anyone but us is in a DM's call.
fn others_in(state: &State, channel: Snowflake) -> bool {
    let me = state.my_id();
    state
        .voice_states
        .values()
        .any(|voice| voice.guild_id.is_none() && voice.channel_id == Some(channel) && Some(voice.user_id) != me)
}

/// A channel's call as an account sees it: `key` is its own, `named` its name
/// when it is not the account shown.
fn view(inner: &mut Inner, id: Snowflake, named: Option<String>) -> Value {
    let Some(session) = &inner.session else { return Value::Null };
    let (key, calls) = (&inner.key, &mut inner.calls);
    // Two accounts may be in the same server, or group.
    let mine = calls.account == inner.account;
    let own = session.voice.as_ref();
    let here = own.filter(|voice| voice.channel_id == id);
    let status = match (here, calls.link) {
        (Some(_), Link::Connected) => "connected",
        (Some(_), Link::Reconnecting) => "reconnecting",
        (Some(_), Link::Connecting) => "connecting",
        (None, _) if mine && calls.joining == Some(id) => "connecting",
        (None, _) => "none",
    };
    let calling = mine && calls.calling.is_some_and(|(channel, since)| channel == id && since.elapsed() < RING_LIMIT);
    let share = match (here, calls.share) {
        (None, _) | (_, Share::Off) => "off",
        (_, Share::Starting) => "starting",
        (_, Share::Live) => "live",
    };
    let ring_sound = calling.then(|| calls.sounds.file(CallSound::Calling)).flatten();
    session.store.read(|state| {
        let Some(channel) = state.channels.get(&id) else { return Value::Null };
        let people = people(state, channel, own, calls);
        let refusal = refusal(state, channel, people.len());
        let person = channel.dm_recipient();
        to_json(CallView {
            account: key.clone(),
            account_name: named,
            channel: id.to_string(),
            title: state.channel_title(channel),
            server: channel.guild_id.and_then(|guild| Some(state.guild(guild)?.name.clone())),
            icon: icon(channel, person.map(|user| (user.id, user.avatar.as_deref()))),
            state: status,
            muted: here.is_some_and(|voice| voice.muted || voice.deafened),
            deafened: here.is_some_and(|voice| voice.deafened),
            calling,
            ring_sound,
            can_join: refusal.is_none(),
            refusal,
            since: state.call_starts.get(&id).filter(|start| start.exact && !people.is_empty()).map(|start| start.at),
            camera: here.is_some_and(|voice| voice.camera),
            share,
            watching: here.and_then(|voice| voice.watching).map(|user| user.to_string()),
            can_share: may_share(state, channel),
            stage: super::stage::stage(state, channel),
            people,
        })
    })
}

/// Whether the account may show its camera or screen in a channel.
fn may_share(state: &State, channel: &Channel) -> bool {
    channel.is_private() || state.can(channel.id, permissions::STREAM)
}

fn icon(channel: &Channel, person: Option<(Snowflake, Option<&str>)>) -> Option<String> {
    match person {
        Some((id, avatar)) => Some(cdn::user_avatar(id, avatar, FACE)),
        None if channel.is_private() => channel.icon.as_deref().map(|hash| cdn::channel_icon(channel.id, hash, FACE)),
        None => None,
    }
}

impl Shared {
    pub(super) fn call_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::JoinCall { channel, ring } => self.join_call(channel, ring),
            Request::AcceptCall { channel } => {
                let ringing = self.lock().calls.ringing;
                match ringing {
                    Some((account, id)) if id == channel => {
                        // On another account: that one comes to the front, in
                        // the conversation that called.
                        if self.lock().account != Some(account) {
                            self.bring_forward(account);
                            self.say(json!({"type": "openChannel", "channel": channel.to_string()}));
                        }
                        self.join_call(channel, false);
                    }
                    _ => self.notice("The call is over"),
                }
            }
            Request::Sounds { wishes } => self.set_sounds(wishes),
            Request::LeaveCall => self.leave_call(),
            Request::DeclineCall { channel } => self.decline_call(channel),
            Request::Mute { muted } => self.set_voice_flags(|voice| {
                let changed = voice.muted != muted;
                voice.muted = muted;
                changed
            }, |account| Command::SetMute { account, muted }, if muted { CallSound::Mute } else { CallSound::Unmute }),
            Request::Deafen { deafened } => self.set_voice_flags(|voice| {
                let changed = voice.deafened != deafened;
                voice.deafened = deafened;
                changed
            }, |account| Command::SetDeafen { account, deafened }, if deafened { CallSound::Deafen } else { CallSound::Undeafen }),
            Request::UserVolume { user, volume } => self.set_user_volume(user, volume),
            Request::Camera { quality } => return json!(self.start_camera(quality)),
            Request::CameraOff => {
                // Also when it is only starting: the session does one after
                // the other.
                let mut inner = self.call_side();
                let account = inner.account;
                let voice = inner.session.as_mut().and_then(|session| session.voice.as_mut());
                if let (Some(account), Some(voice)) = (account, voice) {
                    voice.camera = false;
                    self.command(Command::SetCamera { account, camera: false });
                    self.calls_changed();
                }
            }
            Request::Share { quality, sound } => return json!(self.start_share(quality, sound)),
            Request::TuneShare { quality, sound } => {
                let inner = self.call_side();
                if let (Some(account), Share::Starting | Share::Live) = (inner.account, inner.calls.share) {
                    self.command(Command::RetuneStream { account, settings: quality.settings() });
                    self.command(Command::SetStreamAudio { account, audio: sound.then_some(AudioShare::Desktop) });
                }
            }
            Request::Ringable { channel } => return self.ringable(channel),
            Request::Ring { channel, user } => self.ring(channel, user),
            Request::StreamStill { user } => self.stream_still(user),
            Request::StopShare => self.stop_share(),
            Request::Watch { user } => {
                let inner = self.call_side();
                if let (Some(account), Some(_)) = (inner.account, inner.session.as_ref().and_then(|session| session.voice.as_ref())) {
                    self.command(Command::WatchStream { account, user_id: user });
                }
            }
            Request::StopWatching => {
                let mut inner = self.call_side();
                let account = inner.account;
                let voice = inner.session.as_mut().and_then(|session| session.voice.as_mut());
                if let (Some(account), Some(_)) = (account, voice.and_then(|voice| voice.watching.take())) {
                    self.command(Command::StopWatching { account });
                    self.calls_changed();
                }
            }
            Request::StreamVolume { user, volume } => self.set_stream_volume(user, volume),
            Request::Call => {
                let front = self.lock().account;
                let mut inner = self.call_side();
                let Some(session) = &inner.session else { return Value::Null };
                let Some(id) = inner.calls.joining.or(session.voice.as_ref().map(|voice| voice.channel_id)) else {
                    return Value::Null;
                };
                let named = (inner.account != front)
                    .then(|| accounts::name(session).unwrap_or_else(|| "another account".to_owned()));
                return view(&mut inner, id, named);
            }
            Request::CallIn { channel } => {
                return view(&mut self.lock(), channel, None);
            }
            Request::VoicePeople { server } => {
                let mut inner = self.lock();
                let inner = &mut *inner;
                let Some(session) = &inner.session else { return Value::Null };
                let calls = &mut inner.calls;
                return session.store.read(|state| {
                    let mut channels: Vec<Snowflake> =
                        state.guild_voice_states(server).iter().filter_map(|voice| voice.channel_id).collect();
                    channels.sort_unstable();
                    channels.dedup();
                    let rows = channels.into_iter().filter_map(|id| {
                        let people = people(state, state.channels.get(&id)?, session.voice.as_ref(), calls);
                        Some((id.to_string(), to_json(people)))
                    });
                    Value::Object(rows.collect())
                });
            }
            Request::DmCalls => {
                return self.draw(|session| {
                    session.store.read(|state| {
                        let mut going: Vec<String> = state
                            .voice_states
                            .values()
                            .filter(|voice| voice.guild_id.is_none())
                            .filter_map(|voice| voice.channel_id)
                            .map(|id| id.to_string())
                            .collect();
                        going.sort_unstable();
                        going.dedup();
                        to_json(going)
                    })
                });
            }
        }
        Value::Null
    }

    /// The desktop's `join_voice_channel` and `join_call`, on the account in
    /// front; a call on another one is left. The open chat stays the open
    /// chat; for a DM the interface opens it first.
    fn join_call(self: &Arc<Self>, id: Snowflake, ring: bool) {
        let mut inner = self.lock();
        let inner = &mut *inner;
        let (Some(account), Some(session)) = (inner.account, &mut inner.session) else { return };
        self.stop_ringing(&mut inner.calls, account, id);
        let mine = inner.calls.account == Some(account);
        let Some(channel) = session.store.read(|state| state.channels.get(&id).cloned()) else { return };
        let here = session.voice.as_ref().is_some_and(|voice| voice.channel_id == id);
        if mine && ((here && !inner.calls.leaving()) || inner.calls.joining == Some(id)) {
            return;
        }
        let (refused, alone) = session.store.read(|state| {
            let people = state.voice_states.values().filter(|voice| voice.channel_id == Some(id)).count();
            (refusal(state, &channel, people), state.start_call(id) != StartCall::Join)
        });
        if let Some(refused) = refused {
            return self.notice(refused);
        }
        if let Some(guild) = channel.guild_id
            && session.subscribed_guilds.insert(guild)
            && let Some(gateway) = session::gateway(account)
        {
            gateway.subscribe_guild(guild);
        }
        if !mine {
            // One call at a time.
            if let Some(other) = inner.calls.account {
                inner.aside(other, |inner| self.hang_up(inner));
            }
            // What that account still says of its call is not about this one.
            inner.calls.left = None;
            inner.calls.account = Some(account);
        }
        // Starting a call rings the others; joining one going does not.
        let ring = ring && channel.is_private() && alone;
        self.command(Command::JoinVoice {
            account,
            guild_id: channel.guild_id,
            channel_id: id,
            ring,
        });
        // Once this lets go of the account.
        let fetching = self.clone();
        self.runtime.spawn(async move { fetching.fetch_sounds() });
        let calls = &mut inner.calls;
        calls.joining = Some(id);
        calls.link = Link::Connecting;
        calls.joins += 1;
        calls.calling = None;
        if ring {
            calls.calling = Some((id, Instant::now()));
            let shared = self.clone();
            self.runtime.spawn(async move {
                tokio::time::sleep(RING_LIMIT).await;
                shared.calls_changed();
            });
        }
        let join = calls.joins;
        let shared = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(JOIN_LIMIT).await;
            let waiting = {
                let inner = shared.lock();
                inner.calls.joins == join && inner.calls.joining.is_some()
            };
            if waiting {
                shared.leave_call();
                shared.notice("Could not join the call: Discord did not answer");
            }
        });
        self.calls_changed();
    }

    /// Hangs up, also while still connecting. The call is gone from the
    /// screen at once.
    fn leave_call(self: &Arc<Self>) {
        self.hang_up(&mut self.call_side());
    }

    fn hang_up(self: &Arc<Self>, inner: &mut Inner) {
        let (Some(account), Some(session)) = (inner.account, &mut inner.session) else { return };
        let was_in = session.voice.take().is_some();
        if inner.calls.joining.take().is_none() && !was_in {
            return;
        }
        inner.calls.calling = None;
        inner.calls.end_video();
        inner.calls.left = Some(Instant::now());
        inner.calls.sounds.left();
        self.command(Command::LeaveVoice { account });
        if was_in {
            self.hear(&mut inner.calls, CallSound::VoiceLeave);
        }
        self.calls_changed();
    }

    fn decline_call(self: &Arc<Self>, id: Snowflake) {
        let (http, me) = {
            let mut inner = self.lock();
            // As the account that is rung, and no other.
            let Some((account, _)) = inner.calls.ringing.filter(|(_, ringing)| *ringing == id) else { return };
            self.stop_ringing(&mut inner.calls, account, id);
            let inner = self.side_of(inner, account);
            let Some(session) = &inner.session else { return };
            (session.http.clone(), session.store.read(|state| state.my_id()))
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let me: Vec<Snowflake> = me.into_iter().collect();
            if let Err(error) = http.stop_ringing(id, Some(&me)).await {
                shared.notice(format!("Could not decline: {error}"));
            }
        });
    }

    fn ringable(&self, id: Snowflake) -> Value {
        let inner = self.call_side();
        let Some(session) = &inner.session else { return Value::Null };
        session.store.read(|state| {
            let Some(channel) = state.channels.get(&id) else { return Value::Null };
            let here: Vec<Snowflake> = state.in_dm_call(id).collect();
            let mut others: Vec<_> = channel.recipients.iter().flatten().filter(|user| !here.contains(&user.id)).map(|user| {
                let user = state.users.get(&user.id).unwrap_or(user);
                (state.ring_action(id, user.id), state.display_name(None, user), user)
            }).collect();
            others.sort_by_key(|(action, name, _)| (action.is_none(), name.to_lowercase()));
            Value::Array(others.into_iter().map(|(action, name, user)| json!({
                "id": user.id.to_string(), "name": name, "avatar": cdn::user_avatar(user.id, user.avatar.as_deref(), 128),
                // Discord lets only friends be rung one by one.
                "can": action.is_some(), "ringing": action == Some(RingAction::StopRinging),
            })).collect())
        })
    }

    fn ring(self: &Arc<Self>, id: Snowflake, user: Option<Snowflake>) {
        let (http, action, others) = {
            let mut inner = self.call_side();
            let inner = &mut *inner;
            let Some(session) = &inner.session else { return };
            if session.voice.as_ref().is_none_or(|voice| voice.channel_id != id) {
                return;
            }
            let (action, alone, others) = session.store.read(|state| (
                user.map_or(Some(RingAction::Ring), |user| state.ring_action(id, user)),
                state.start_call(id) != StartCall::Join,
                user.is_some_and(|user| state.ringing(id).iter().any(|other| *other != user)),
            ));
            // They may have answered meanwhile.
            let Some(action) = action else { return };
            // As in the web client, the ring is heard until someone is there.
            if action == RingAction::Ring && (alone || user.is_none()) {
                inner.calls.calling = Some((id, Instant::now()));
            }
            (session.http.clone(), action, others)
        };
        self.calls_changed();
        let shared = self.clone();
        self.runtime.spawn(async move {
            let result = match (user, action) {
                (None, _) => http.ring_call(id).await,
                (Some(user), RingAction::Ring) => http.ring_person(id, user).await,
                (Some(user), RingAction::StopRinging) => http.stop_ringing(id, Some(&[user])).await,
            };
            if !others && (result.is_err() || action == RingAction::StopRinging) {
                let mut inner = shared.lock();
                if inner.calls.calling.is_some_and(|(channel, _)| channel == id) {
                    inner.calls.calling = None;
                }
            }
            if let Err(error) = result {
                shared.trouble(&format!("Could not {}: {error}", if action == RingAction::Ring { "ring" } else { "stop ringing them" }));
            }
            shared.calls_changed();
        });
    }

    fn stream_still(self: &Arc<Self>, user: Snowflake) {
        let (http, key) = {
            let inner = self.call_side();
            let Some(session) = &inner.session else { return };
            let Some(voice) = &session.voice else { return };
            let key = session::stream_key(voice.guild_id, voice.channel_id, user);
            if let Some((asked, url)) = inner.calls.stills.get(&key)
                && asked.elapsed() < if url.is_some() { STILL_FRESH } else { STILL_MISSING }
            {
                return self.say(json!({"type": "streamStill", "user": user.to_string(), "url": url}));
            }
            (session.http.clone(), key)
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let url = http.stream_preview(&key).await.ok();
            shared.lock().calls.stills.insert(key, (Instant::now(), url.clone()));
            shared.say(json!({"type": "streamStill", "user": user.to_string(), "url": url}));
        });
    }

    fn set_voice_flags(
        self: &Arc<Self>,
        change: impl FnOnce(&mut VoiceUiState) -> bool,
        command: impl FnOnce(AccountId) -> Command,
        sound: CallSound,
    ) {
        let mut inner = self.call_side();
        let inner = &mut *inner;
        let account = inner.account;
        let voice = inner.session.as_mut().and_then(|session| session.voice.as_mut());
        if let (Some(account), Some(voice)) = (account, voice)
            && change(voice)
        {
            self.command(command(account));
            self.hear(&mut inner.calls, sound);
            self.calls_changed();
        }
    }

    fn set_user_volume(self: &Arc<Self>, user_id: Snowflake, position: f64) {
        let volume = volumes::slider_to_gain(position.clamp(0.0, 2.0)) as f32;
        let mut inner = self.call_side();
        let Some(account) = inner.account else { return };
        inner.calls.volumes().insert(user_id, volume);
        self.command(Command::SetUserVolume { account, user_id, volume });
        self.save_volumes(&mut inner.calls);
    }

    fn set_stream_volume(self: &Arc<Self>, user_id: Snowflake, position: f64) {
        let volume = volumes::slider_to_gain(position.clamp(0.0, 2.0)) as f32;
        let mut inner = self.call_side();
        let Some(account) = inner.account else { return };
        inner.calls.stream_volumes().insert(user_id, volume);
        self.command(Command::SetStreamVolume { account, user_id, volume });
        self.save_volumes(&mut inner.calls);
    }

    pub(super) fn set_soundboard_volume(self: &Arc<Self>, user_id: Snowflake, position: f64) {
        let volume = volumes::slider_to_gain(position.clamp(0.0, 2.0)) as f32;
        let mut inner = self.lock();
        inner.calls.soundboard_volumes().insert(user_id, volume);
        self.save_volumes(&mut inner.calls);
    }

    fn save_volumes(self: &Arc<Self>, calls: &mut Calls) {
        let soundboard = calls.soundboard_volumes().clone();
        let streams = calls.stream_volumes().clone();
        if let Err(error) = Volumes::from_maps(calls.volumes(), &streams, &soundboard).save() {
            tracing::warn!(%error, "the volumes could not be saved");
        }
        self.calls_changed();
    }

    // -- our own video -------------------------------------------------------

    /// The call the account is in, when it may show video there; says why
    /// not otherwise.
    fn sharing_call(&self, inner: &super::Inner) -> Option<AccountId> {
        let session = inner.session.as_ref()?;
        let Some(voice) = &session.voice else {
            self.trouble("Join a call first");
            return None;
        };
        let allowed = session
            .store
            .read(|state| state.channels.get(&voice.channel_id).is_some_and(|channel| may_share(state, channel)));
        if !allowed {
            self.trouble("You do not have permission to share video here");
            return None;
        }
        inner.account
    }

    fn start_camera(self: &Arc<Self>, quality: Quality) -> bool {
        let inner = self.call_side();
        let (Some(account), Some(access)) = (self.sharing_call(&inner), media::phone_camera()) else { return false };
        self.command(Command::SetCameraDevice {
            account,
            access,
            node_id: 0,
            settings: quality.settings(),
        });
        true
    }

    fn start_share(self: &Arc<Self>, quality: Quality, sound: bool) -> bool {
        let mut inner = self.call_side();
        let Some(account) = self.sharing_call(&inner) else { return false };
        if inner.calls.share != Share::Off {
            return false;
        }
        let settings = quality.settings();
        // Taken now, not when Discord answers: Android gave us the screen
        // for this one share.
        let capture = match media::phone_screen(&settings) {
            Ok(capture) => capture,
            Err(error) => {
                self.trouble(&format!("Could not share the screen: {error}"));
                return false;
            }
        };
        inner.calls.share = Share::Starting;
        self.command(Command::StartStream {
            account,
            parent: None,
            settings,
            delay_ms: 0,
            sources: ShareSources::Screen,
            capture: Some(Box::new(capture)),
            audio: sound.then_some(AudioShare::Desktop),
        });
        self.calls_changed();
        true
    }

    fn stop_share(self: &Arc<Self>) {
        let mut inner = self.call_side();
        let Some(account) = inner.account else { return };
        if std::mem::take(&mut inner.calls.share) == Share::Off {
            return;
        }
        if let Some(voice) = inner.session.as_mut().and_then(|session| session.voice.as_mut()) {
            voice.streaming = false;
        }
        self.command(Command::StopStream { account });
        self.calls_changed();
    }

    /// Sends the picture others see of our stream before they open it, one
    /// at a time.
    fn send_still(self: &Arc<Self>, key: String, jpeg: Vec<u8>) {
        let http = {
            let mut inner = self.call_side();
            let inner = &mut *inner;
            if let Some(next) = &mut inner.calls.still {
                *next = Some(jpeg);
                return;
            }
            let (Some(session), Share::Starting | Share::Live) = (&inner.session, inner.calls.share) else { return };
            inner.calls.still = Some(None);
            session.http.clone()
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            if let Err(error) = http.upload_stream_preview(&key, &jpeg).await {
                tracing::warn!(%error, "could not send the stream preview");
            }
            let next = shared.lock().calls.still.take().flatten();
            if let Some(next) = next {
                shared.send_still(key, next);
            }
        });
    }

    // -- events --------------------------------------------------------------

    pub(super) fn call_event(self: &Arc<Self>, event: UiEvent) {
        let current = {
            let mut inner = self.lock();
            if let UiEvent::VoiceJoined { account, .. } = &event {
                inner.calls.account.get_or_insert(*account);
            }
            inner.calls.account
        };
        match event {
            UiEvent::VoiceJoined { account, channel_id } if current == Some(account) => {
                let mut guard = self.call_side();
                let inner = &mut *guard;
                let Some(session) = &mut inner.session else { return };
                let voice = session.voice.as_ref().map(|voice| voice.channel_id);
                if !inner.calls.joined(voice, channel_id) {
                    return;
                }
                let (guild_id, bitrate) = session.store.read(|state| {
                    let channel = state.channels.get(&channel_id);
                    (channel.and_then(|channel| channel.guild_id), channel.and_then(|channel| channel.bitrate))
                });
                // As the desktop: the channel's bitrate, 64 kbps in DMs.
                kc_audio::send::set_channel_bitrate(bitrate.unwrap_or(64_000));
                if voice != Some(channel_id) {
                    session.store.read(|state| inner.calls.sounds.joined(state, guild_id, channel_id));
                }
                if voice.is_none() {
                    self.hear(&mut inner.calls, CallSound::VoiceJoin);
                }
                match &mut session.voice {
                    Some(voice) if voice.channel_id == channel_id => {}
                    // Moved: the switches stay as they were.
                    Some(voice) => {
                        voice.guild_id = guild_id;
                        voice.channel_id = channel_id;
                        voice.watching = None;
                        voice.since = Instant::now();
                    }
                    none => {
                        *none = Some(VoiceUiState {
                            guild_id,
                            channel_id,
                            muted: false,
                            deafened: false,
                            camera: false,
                            streaming: false,
                            watching: None,
                            since: Instant::now(),
                        });
                    }
                }
                drop(guard);
                self.sync_suppressed(true);
            }
            UiEvent::VoiceLeft { account, lost } if current == Some(account) => {
                let mut inner = self.call_side();
                let inner = &mut *inner;
                inner.calls.left = None;
                inner.calls.end_video();
                if inner.calls.joining.is_none() {
                    inner.calls.calling = None;
                }
                // Hanging up was heard as it was tapped.
                if inner.session.as_mut().is_some_and(|session| session.voice.take().is_some()) {
                    inner.calls.sounds.left();
                    self.hear(&mut inner.calls, if lost { CallSound::Disconnected } else { CallSound::VoiceLeave });
                }
            }
            UiEvent::VoiceSpeaking {
                account,
                user_id,
                speaking,
            } if current == Some(account) => {
                return self.say(json!({"type": "speaking", "user": user_id.to_string(), "speaking": speaking}));
            }
            // About our camera, not the connection (session.rs words it so).
            UiEvent::VoiceError { account, message } if current == Some(account) && message.starts_with("camera: ") => {
                self.trouble(&message.replacen("camera: ", "The camera did not start: ", 1));
            }
            UiEvent::CameraStarted { account } if current == Some(account) => {
                self.own_voice(|voice, _| voice.camera = true);
            }
            UiEvent::CameraFailed { account } if current == Some(account) => {
                self.say(json!({"type": "cameraFailed"}));
                self.own_voice(|voice, _| voice.camera = false);
            }
            UiEvent::CameraStopped { account } if current == Some(account) => {
                self.own_voice(|voice, _| voice.camera = false);
            }
            UiEvent::StreamStarted { account } if current == Some(account) => {
                self.own_voice(|voice, calls| {
                    if !std::mem::replace(&mut voice.streaming, true) {
                        self.hear(calls, CallSound::StreamStart);
                    }
                    calls.share = Share::Live;
                });
            }
            UiEvent::StreamStopped { account } if current == Some(account) => {
                self.own_voice(|voice, calls| {
                    if std::mem::replace(&mut voice.streaming, false) {
                        self.hear(calls, CallSound::StreamStop);
                    }
                    calls.share = Share::Off;
                });
            }
            UiEvent::StreamError { account, message } if current == Some(account) => {
                self.own_voice(|voice, calls| {
                    voice.streaming = false;
                    calls.share = Share::Off;
                });
                self.trouble(&message);
            }
            UiEvent::StreamPreview { account, key, jpeg } if current == Some(account) => {
                return self.send_still(key, jpeg);
            }
            UiEvent::StreamWatch { account, user_id } if current == Some(account) => {
                self.own_voice(|voice, _| voice.watching = user_id);
            }
            UiEvent::VideoStarted { account, user_id, stream, feed } => {
                let mut inner = self.call_side();
                let me = inner.session.as_ref().and_then(|session| session.store.read(|state| state.my_id()));
                if current != Some(account) || (stream && me == Some(user_id)) || inner.calls.leaving() {
                    // Our own screen is not shown within itself. Someone has
                    // to take the frames, or the feed keeps them.
                    feed.attach(|_| {});
                    return;
                }
                inner.calls.videos.insert((user_id, stream), Incoming::new(feed));
            }
            UiEvent::VideoStopped { account, user_id, stream, feed } if current == Some(account) => {
                let mut inner = self.lock();
                let key = (user_id, stream);
                // A newer one may have taken its place.
                if inner.calls.videos.get(&key).is_none_or(|video| !video.is(&feed)) {
                    return;
                }
                inner.calls.videos.remove(&key);
            }
            UiEvent::VoiceError { account, message } if current == Some(account) => {
                let failed = {
                    let mut inner = self.call_side();
                    let in_call = inner.session.as_ref().is_some_and(|session| session.voice.is_some());
                    if in_call {
                        // It says so while it reconnects; the call's own
                        // screen shows that.
                        inner.calls.link = Link::Reconnecting;
                    }
                    !in_call && inner.calls.joining.is_some()
                };
                if failed {
                    self.leave_call();
                }
                if failed || !self.in_call() {
                    // Why it ended, said just after it did. An event of its
                    // own: the app may not be on screen.
                    self.say(json!({"type": "callEnded", "text": message}));
                }
            }
            UiEvent::CallRinging {
                account,
                channel_id,
                ringing,
                anyone,
            } => {
                if current == Some(account) {
                    let mut inner = self.lock();
                    let calls = &mut inner.calls;
                    if !anyone
                        && calls
                            .calling
                            .is_some_and(|(channel, since)| channel == channel_id && since.elapsed() > RING_GRACE)
                    {
                        calls.calling = None;
                    }
                }
                if ringing { self.ring_us(account, channel_id) } else { self.stop_ringing_us(account, channel_id) }
            }
            _ => return,
        }
        self.calls_changed();
    }

    /// Who is in a call changed, or a channel or server they are in: news
    /// for the account in front, whose lists show calls, and the call's own.
    pub(super) fn call_store_event(self: &Arc<Self>, account: AccountId, event: &StoreEvent) {
        let mine = {
            let mut inner = self.lock();
            // We are in the call that rings: answered on another device.
            if let (StoreEvent::VoiceStateUpdated { .. } | StoreEvent::VoiceStatesReplaced, Some((rung, channel))) =
                (event, inner.calls.ringing)
                && rung == account
                && inner.aside(account, |inner| inner.session.as_ref().is_some_and(|session| session.store.read(|state| {
                    let me = state.my_id();
                    state.voice_states.values().any(|voice| Some(voice.user_id) == me && voice.channel_id == Some(channel))
                }))) == Some(true)
            {
                self.stop_ringing(&mut inner.calls, account, channel);
            }
            let mine = inner.calls.account == Some(account);
            if !mine && inner.account != Some(account) {
                return;
            }
            mine
        };
        match event {
            StoreEvent::VoiceStateUpdated { .. } | StoreEvent::VoiceStatesReplaced if mine => {
                let mut guard = self.call_side();
                let inner = &mut *guard;
                if let (Some(session), Some((channel, _))) = (&inner.session, inner.calls.calling)
                    && session.store.read(|state| others_in(state, channel))
                {
                    // They answered.
                    inner.calls.calling = None;
                }
                if let Some(session) = &inner.session
                    && let Some(sound) = session.store.read(|state| inner.calls.sounds.someone(state))
                {
                    self.hear(&mut inner.calls, sound);
                }
                drop(guard);
                self.sync_suppressed(false);
            }
            StoreEvent::StreamUpdated(key) if mine => {
                let mut inner = self.call_side();
                let inner = &mut *inner;
                if let Some(session) = &inner.session
                    && let Some(sound) = session.store.read(|state| inner.calls.sounds.viewers(state, key))
                {
                    self.hear(&mut inner.calls, sound);
                }
                return;
            }
            StoreEvent::SoundboardPlayed { channel_id, user_id, sound_id, volume, emoji } => {
                if mine {
                    self.sound_played(*channel_id, *user_id, *sound_id, *volume, emoji.as_ref());
                }
                return;
            }
            StoreEvent::GuildUpdated(_) => {
                self.sounds_came();
                return;
            }
            StoreEvent::Ready
            | StoreEvent::VoiceStateUpdated { .. }
            | StoreEvent::VoiceStatesReplaced
            | StoreEvent::CallStartUpdated(_)
            | StoreEvent::GuildAdded(_)
            | StoreEvent::ChannelUpdated(_)
            | StoreEvent::ChannelRemoved(_) => {}
            _ => return,
        }
        self.calls_changed();
    }

    /// The account is gone, or about to be: its call ends, and it rings no
    /// more. Another account's call goes on. `tell`: Discord is told that we
    /// hang up, where it still listens to this account.
    pub(super) fn end_calls_of(self: &Arc<Self>, account: AccountId, tell: bool) {
        let mut inner = self.lock();
        if let Some((_, channel)) = inner.calls.ringing.filter(|(rung, _)| *rung == account) {
            self.stop_ringing(&mut inner.calls, account, channel);
        }
        if inner.calls.account != Some(account) {
            return;
        }
        if tell {
            inner.aside(account, |inner| self.hang_up(inner));
        } else {
            inner.aside(account, |inner| inner.session.as_mut().map(|session| session.voice = None));
        }
        let calls = &mut inner.calls;
        calls.end_video();
        calls.sounds.left();
        (calls.account, calls.joining, calls.calling, calls.left) = (None, None, None, None);
        self.calls_changed();
    }

    /// The call's account as if it were in front, whichever is; without a
    /// call, the one in front.
    pub(super) fn call_side(&self) -> OnSide<'_> {
        let inner = self.lock();
        match inner.calls.account.or(inner.account) {
            Some(account) => self.side_of(inner, account),
            None => OnSide::new(inner, None),
        }
    }

    fn side_of<'a>(&self, inner: MutexGuard<'a, Inner>, account: AccountId) -> OnSide<'a> {
        OnSide::new(inner, Some(account))
    }

    /// Something about our video, said on the call's own screen.
    pub(super) fn trouble(&self, text: &str) {
        self.say(json!({"type": "callTrouble", "text": text}));
    }

    fn own_voice(&self, change: impl FnOnce(&mut VoiceUiState, &mut Calls)) {
        let mut inner = self.call_side();
        let inner = &mut *inner;
        if let Some(voice) = inner.session.as_mut().and_then(|session| session.voice.as_mut()) {
            change(voice, &mut inner.calls);
        }
    }

    fn in_call(&self) -> bool {
        self.call_side().session.as_ref().is_some_and(|session| session.voice.is_some())
    }

    /// Someone calls: Kotlin rings, and shows who.
    fn ring_us(self: &Arc<Self>, account: AccountId, id: Snowflake) {
        let ring = {
            let mut inner = self.lock();
            let mine = inner.calls.account == Some(account);
            if inner.calls.ringing == Some((account, id)) || mine && inner.calls.joining == Some(id) {
                return;
            }
            let ring = inner.aside(account, |inner| {
                let session = inner.session.as_ref()?;
                if session.voice.as_ref().is_some_and(|voice| voice.channel_id == id) {
                    return None;
                }
                session.store.read(|state| {
                    let channel = state.channels.get(&id)?;
                    let person = channel.dm_recipient();
                    Some(json!({
                        "type": "ring",
                        "account": inner.key,
                        "channel": id.to_string(),
                        "name": state.channel_title(channel),
                        "avatar": icon(channel, person.map(|user| (user.id, user.avatar.as_deref()))),
                        "group": person.is_none(),
                        // Do Not Disturb shows calls without a sound.
                        "silent": state.status.as_deref() == Some("dnd"),
                    }))
                })
            });
            let Some(ring) = ring.flatten() else { return };
            inner.calls.ringing = Some((account, id));
            ring
        };
        self.say(ring);
        let shared = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(RING_LIMIT).await;
            shared.stop_ringing_us(account, id);
        });
    }

    fn stop_ringing_us(&self, account: AccountId, id: Snowflake) {
        self.stop_ringing(&mut self.lock().calls, account, id);
    }

    fn stop_ringing(&self, calls: &mut Calls, account: AccountId, id: Snowflake) {
        if calls.ringing == Some((account, id)) {
            calls.ringing = None;
            self.say(json!({"type": "ringStopped", "channel": id.to_string()}));
        }
    }

    /// Tells the interface to ask for the call again, once for a burst.
    pub(super) fn calls_changed(self: &Arc<Self>) {
        let shared = self.clone();
        self.runtime.spawn(async move {
            if std::mem::replace(&mut shared.lock().calls.telling, true) {
                return;
            }
            tokio::time::sleep(GATHER).await;
            shared.lock().calls.telling = false;
            // An event of its own: the call goes on, and ends, also when
            // no screen is up to read what else changed.
            shared.say(json!({"type": "callsChanged"}));
        });
    }
}

/// A command about a call, by the account it goes to.
#[cfg(test)]
pub(super) fn told_to(command: &Command) -> Option<(AccountId, &'static str)> {
    Some(match command {
        Command::JoinVoice { account, .. } => (*account, "join"),
        Command::LeaveVoice { account } => (*account, "leave"),
        Command::SetMute { account, .. } => (*account, "mute"),
        Command::SetDeafen { account, .. } => (*account, "deafen"),
        Command::SetSuppressed { account, suppressed } => (*account, if *suppressed { "listen" } else { "speak" }),
        Command::SetUserVolume { account, .. } => (*account, "volume"),
        Command::SetStreamVolume { account, .. } => (*account, "stream volume"),
        Command::SetCameraDevice { account, .. } => (*account, "camera"),
        Command::SetCamera { account, .. } => (*account, "camera off"),
        Command::StartStream { account, .. } => (*account, "share"),
        Command::RetuneStream { account, .. } => (*account, "tune"),
        Command::SetStreamAudio { account, .. } => (*account, "share sound"),
        Command::StopStream { account } => (*account, "stop share"),
        Command::WatchStream { account, .. } => (*account, "watch"),
        Command::StopWatching { account } => (*account, "stop watching"),
        Command::StopAccount { account } => (*account, "stop"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use kc_app::media::decode::VideoFeed;
    use kc_app::session::Session;
    use kc_core::Token;
    use kc_core::account::Account;
    use kc_video::plug;

    use super::super::App;
    use super::*;

    const ME: AccountId = 1;
    const DM: Snowflake = Snowflake(10);
    const VOICE: Snowflake = Snowflake(20);

    struct Phone {
        app: App,
        said: Arc<Mutex<Vec<Value>>>,
    }

    impl Phone {
        /// Signed in without a connection: Ann (2) has a DM with me (1), and
        /// the server has two voice channels.
        fn new() -> Self {
            let dir = crate::app::test_folder();
            let said = Arc::new(Mutex::new(Vec::new()));
            let heard = said.clone();
            let config = json!({"offline": true, "files": dir, "cache": dir}).to_string();
            let app = App::start(&config, move |event| {
                heard.lock().unwrap().push(serde_json::from_str(event).unwrap());
            });
            let session = Session::new(Account { user_id: None, token: Token::new("not-a-token"), label: None });
            session.store.apply("READY", &json!({
                "v": 9, "session_id": "s", "user": {"id": "1", "username": "me"},
                "users": [{"id": "2", "username": "ann"}],
                "private_channels": [{"id": "10", "type": 1, "recipients": [{"id": "2", "username": "ann"}]}],
                "guilds": [{"id": "5", "name": "Garden", "owner_id": "1", "roles": [{"id": "5", "name": "@everyone", "permissions": "0"}],
                    "channels": [
                        {"id": "20", "type": 2, "name": "Shed", "position": 0, "bitrate": 96000},
                        {"id": "21", "type": 2, "name": "Lawn", "position": 1}]}],
            }));
            {
                let mut inner = app.shared.lock();
                inner.account = Some(ME);
                inner.session = Some(session);
            }
            Self { app, said }
        }

        fn ask(&self, request: Value) -> Value {
            serde_json::from_str(&self.app.call(&request.to_string())).unwrap()
        }

        fn event(&self, event: UiEvent) {
            self.app.shared.event(event);
        }

        fn joined(&self, channel_id: Snowflake) {
            self.event(UiEvent::VoiceJoined { account: ME, channel_id });
        }

        fn state(&self) -> Value {
            self.ask(json!({"do": "call"}))["state"].clone()
        }

        fn in_voice(&self, user: u64, guild: Option<u64>, channel: Option<Snowflake>) {
            let store = self.app.shared.lock().session.as_ref().unwrap().store.clone();
            store.apply("VOICE_STATE_UPDATE", &json!({
                "user_id": user.to_string(), "guild_id": guild.map(|id| id.to_string()),
                "channel_id": channel.map(|id| id.to_string()), "session_id": "x",
            }));
        }

        fn ring(&self, ringing: bool) {
            self.event(UiEvent::CallRinging { account: ME, channel_id: DM, ringing, anyone: ringing });
        }

        fn said(&self, kind: &str) -> usize {
            self.said.lock().unwrap().iter().filter(|event| event["type"] == kind).count()
        }
    }

    #[test]
    fn a_call_connects_moves_and_reconnects() {
        let phone = Phone::new();
        assert_eq!(phone.ask(json!({"do": "call"})), Value::Null);
        phone.ask(json!({"do": "joinCall", "channel": "20"}));
        assert_eq!(phone.state(), "connecting");
        phone.joined(VOICE);
        assert_eq!(phone.state(), "connecting", "the connection only started");
        phone.joined(VOICE);
        assert_eq!(phone.state(), "connected");
        phone.ask(json!({"do": "mute", "muted": true}));

        phone.event(UiEvent::VoiceError { account: ME, message: "lost".into() });
        assert_eq!(phone.state(), "reconnecting");
        phone.joined(VOICE);
        assert_eq!(phone.state(), "connected");

        // A moderator moves us: still muted.
        phone.joined(Snowflake(21));
        let call = phone.ask(json!({"do": "call"}));
        assert_eq!((&call["title"], &call["state"], &call["muted"]), (&json!("Lawn"), &json!("connecting"), &json!(true)));
        phone.event(UiEvent::VoiceLeft { account: ME, lost: true });
        assert_eq!(phone.ask(json!({"do": "call"})), Value::Null);
    }

    #[test]
    fn the_call_is_heard_and_a_new_session_is_nobody_leaving() {
        let phone = Phone::new();
        let heard = || {
            let mut said = phone.said.lock().unwrap();
            let files: Vec<String> = said
                .iter()
                .filter(|event| event["type"] == "sound")
                .map(|event| event["file"].as_str().unwrap().rsplit('/').next().unwrap().to_owned())
                .collect();
            said.retain(|event| event["type"] != "sound");
            files
        };
        phone.in_voice(2, Some(5), Some(VOICE));
        phone.ask(json!({"do": "joinCall", "channel": "20"}));
        phone.joined(VOICE);
        phone.joined(VOICE);
        assert_eq!(heard(), ["voicejoin.wav"], "once, and not for who was there");
        let store = phone.app.shared.lock().session.as_ref().unwrap().store.clone();
        let told = |event| phone.app.shared.call_store_event(ME, &event);
        let update = |user: u64, channel| {
            phone.in_voice(user, Some(5), channel);
            told(StoreEvent::VoiceStateUpdated { guild_id: Some(Snowflake(5)), user_id: Snowflake(user) });
        };
        update(3, Some(VOICE));
        update(3, Some(VOICE));
        update(3, None);
        assert_eq!(heard(), ["userjoin.wav", "userleave.wav"]);

        // The connection was away: Discord tells anew who is there.
        store.apply("GUILD_CREATE", &json!({"id": "5", "name": "Garden", "voice_states": []}));
        told(StoreEvent::VoiceStatesReplaced);
        assert!(heard().is_empty());

        phone.ask(json!({"do": "mute", "muted": true}));
        phone.ask(json!({"do": "mute", "muted": true}));
        phone.ask(json!({"do": "sounds", "wishes": {"muting": false}}));
        phone.ask(json!({"do": "mute", "muted": false}));
        assert_eq!(heard(), ["mute.wav"]);
        phone.ask(json!({"do": "leaveCall"}));
        phone.event(UiEvent::VoiceLeft { account: ME, lost: false });
        assert_eq!(heard(), ["voiceleave.wav"], "once");

        // Rung with a sound, which can be switched off.
        phone.ask(json!({"do": "joinCall", "channel": "10"}));
        assert!(phone.ask(json!({"do": "call"}))["ringSound"].as_str().unwrap().ends_with("calling.wav"));
        phone.ask(json!({"do": "sounds", "wishes": {"on": false}}));
        assert_eq!(phone.ask(json!({"do": "call"}))["ringSound"], Value::Null);
    }

    #[test]
    fn a_groups_call_can_be_started_without_ringing() {
        let phone = Phone::new();
        let store = phone.app.shared.lock().session.as_ref().unwrap().store.clone();
        store.apply("CHANNEL_CREATE", &json!({"id": "11", "type": 3, "name": "Weeders", "recipients": [{"id": "2", "username": "ann"}]}));
        phone.ask(json!({"do": "joinCall", "channel": "11", "ring": false}));
        assert_eq!(phone.ask(json!({"do": "call"}))["calling"], false);
        phone.ask(json!({"do": "leaveCall"}));
        phone.ask(json!({"do": "joinCall", "channel": "11", "ring": true}));
        assert_eq!(phone.ask(json!({"do": "call"}))["calling"], true);
        phone.ask(json!({"do": "leaveCall"}));
        phone.in_voice(2, None, Some(Snowflake(11)));
        phone.ask(json!({"do": "joinCall", "channel": "11", "ring": true}));
        assert_eq!(phone.ask(json!({"do": "call"}))["calling"], false, "someone is in it already");
    }

    #[test]
    fn a_call_left_while_connecting_stays_left() {
        let phone = Phone::new();
        phone.ask(json!({"do": "joinCall", "channel": "20"}));
        phone.ask(json!({"do": "leaveCall"}));
        assert_eq!(phone.ask(json!({"do": "call"})), Value::Null);
        // Said before the session heard of it.
        phone.joined(VOICE);
        assert_eq!(phone.ask(json!({"do": "call"})), Value::Null);

        // The next call is not mistaken for the one just left.
        phone.ask(json!({"do": "joinCall", "channel": "21"}));
        phone.joined(VOICE);
        assert_eq!(phone.ask(json!({"do": "call"}))["title"], "Lawn");
        phone.event(UiEvent::VoiceLeft { account: ME, lost: false });
        assert_eq!(phone.state(), "connecting");
        phone.joined(Snowflake(21));
        phone.joined(Snowflake(21));
        assert_eq!(phone.state(), "connected");
    }

    #[test]
    fn someone_calling_rings_once_and_nothing_joins_by_itself() {
        let phone = Phone::new();
        phone.in_voice(2, None, Some(DM));
        phone.ring(true);
        phone.ring(true);
        assert_eq!(phone.said("ring"), 1);
        assert_eq!(phone.said.lock().unwrap().iter().find(|event| event["type"] == "ring").unwrap()["name"], "ann");
        assert_eq!(phone.ask(json!({"do": "call"})), Value::Null, "ringing is not joining");
        phone.ring(false);
        assert_eq!(phone.said("ringStopped"), 1);

        // Answering stops the ring, and does not ring them back.
        phone.ask(json!({"do": "acceptCall", "channel": "10"}));
        assert_eq!(phone.ask(json!({"do": "call"})), Value::Null, "they hung up first");
        phone.ring(true);
        phone.ask(json!({"do": "acceptCall", "channel": "10"}));
        assert_eq!(phone.said("ringStopped"), 2);
        let call = phone.ask(json!({"do": "call"}));
        assert_eq!((&call["state"], &call["calling"]), (&json!("connecting"), &json!(false)));
        assert_eq!(phone.ask(json!({"do": "dmCalls"})), json!(["10"]));
        phone.ring(true);
        assert_eq!(phone.said("ring"), 2, "not for the call we are in");
    }

    #[test]
    fn people_are_listed_with_their_volume_and_our_own_switches() {
        let _volumes = crate::app::VOLUMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let phone = Phone::new();
        phone.in_voice(2, Some(5), Some(VOICE));
        phone.in_voice(1, Some(5), Some(VOICE));
        phone.joined(VOICE);
        phone.joined(VOICE);
        phone.ask(json!({"do": "deafen", "deafened": true}));
        phone.ask(json!({"do": "userVolume", "user": "2", "volume": 0.5}));
        let call = phone.ask(json!({"do": "callIn", "channel": "20"}));
        assert_eq!(call["server"], "Garden");
        let people = call["people"].as_array().unwrap();
        assert_eq!(people.len(), 2);
        assert_eq!(people[0]["name"], "ann");
        assert!((people[0]["volume"].as_f64().unwrap() - 0.5).abs() < 0.001);
        assert_eq!((&people[1]["me"], &people[1]["muted"], &people[1]["deafened"]), (&json!(true), &json!(true), &json!(true)));
        let rows = phone.ask(json!({"do": "voicePeople", "server": "5"}));
        assert_eq!(rows["20"].as_array().unwrap().len(), 2);
        // Their stream's is its own, and both are kept.
        phone.ask(json!({"do": "streamVolume", "user": "2", "volume": 0.25}));
        let ann = phone.ask(json!({"do": "callIn", "channel": "20"}))["people"][0].clone();
        assert!((ann["streamVolume"].as_f64().unwrap() - 0.25).abs() < 0.001 && (ann["volume"].as_f64().unwrap() - 0.5).abs() < 0.001);
        let saved = kc_app::volumes::Volumes::load();
        assert_eq!((saved.users().len(), saved.streams().len()), (1, 1));
    }

    #[test]
    fn a_stages_audience_listens_until_it_is_asked_up() {
        let phone = Phone::new();
        let store = phone.app.shared.lock().session.as_ref().unwrap().store.clone();
        store.apply("CHANNEL_CREATE", &json!({"id": "22", "type": 13, "name": "Hall", "guild_id": "5"}));
        let state = |user: &str, suppress: bool, hand: Value| {
            store.apply("VOICE_STATE_UPDATE", &json!({"user_id": user, "guild_id": "5", "channel_id": "22", "session_id": "x",
                "suppress": suppress, "request_to_speak_timestamp": hand}));
            let event = StoreEvent::VoiceStatesReplaced;
            phone.app.shared.call_store_event(ME, &event);
        };
        let told = || phone.app.shared.lock().calls.suppressed;
        phone.ask(json!({"do": "joinCall", "channel": "22"}));
        assert_eq!(phone.state(), "connecting");
        phone.joined(Snowflake(22));
        assert!(told(), "a newcomer listens");
        state("1", true, json!("2026-01-01T00:00:00Z"));
        state("2", false, Value::Null);
        let call = phone.ask(json!({"do": "call"}));
        assert_eq!(call["stage"], json!({"topic": null, "moderator": true}));
        let person = |id: &str| call["people"].as_array().unwrap().iter().find(|person| person["id"] == id).unwrap().clone();
        assert_eq!((&person("1")["listening"], &person("1")["hand"], &person("2")["listening"]), (&json!(true), &json!(true), &Value::Null));
        store.apply("STAGE_INSTANCE_CREATE", &json!({"id": "90", "guild_id": "5", "channel_id": "22", "topic": "Roses"}));
        assert_eq!(phone.ask(json!({"do": "call"}))["stage"]["topic"], "Roses");
        state("1", false, Value::Null);
        assert!(!told());
        // Elsewhere nobody is an audience.
        phone.joined(VOICE);
        assert_eq!((told(), &phone.ask(json!({"do": "call"}))["stage"]), (false, &Value::Null));
    }

    #[test]
    fn sounds_are_played_shown_and_heard() {
        let _volumes = crate::app::VOLUMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let phone = Phone::new();
        let played = |user: &str, volume: f64| {
            let store = phone.app.shared.lock().session.as_ref().unwrap().store.clone();
            store.apply("VOICE_CHANNEL_EFFECT_SEND", &json!({"channel_id": "20", "user_id": user, "sound_id": "90", "sound_volume": volume, "emoji": {"name": "🦆"}}));
            let event = StoreEvent::SoundboardPlayed {
                channel_id: VOICE, user_id: user.parse().unwrap(), sound_id: Snowflake(90), volume, emoji: Some(kc_state::StatusEmoji::Unicode("🦆".into())),
            };
            phone.app.shared.call_store_event(ME, &event);
        };
        let last = || phone.said.lock().unwrap().iter().rev().find(|said| said["type"] == "soundboard").cloned().unwrap_or_default();
        assert_eq!(phone.ask(json!({"do": "soundboard"})), Value::Null);
        phone.in_voice(1, Some(5), Some(VOICE));
        phone.joined(VOICE);
        phone.joined(VOICE);
        phone.app.shared.lock().session.as_ref().unwrap().store.apply("SOUNDBOARD_SOUNDS", &json!({"guild_id": "5", "soundboard_sounds": [
            {"sound_id": "90", "name": "Quack", "volume": 0.5, "emoji_name": "🦆", "guild_id": "5", "available": true},
            {"sound_id": "91", "name": "Gone", "volume": 1.0, "available": false}]}));
        // The owner may play here.
        let board = phone.ask(json!({"do": "soundboard"}));
        assert_eq!(board["mayPlay"], true);
        assert_eq!(board["groups"], json!([{"name": "Garden", "sounds": [{"id": "90", "name": "Quack", "emoji": {"text": "🦆"}}]}]));
        phone.ask(json!({"do": "playSound", "sound": "90"}));
        assert_eq!((&last()["person"], &last()["volume"], &last()["emoji"]["text"]), (&json!("1"), &json!(0.5), &json!("🦆")));
        assert_eq!(last()["url"], "https://cdn.discordapp.com/soundboard-sounds/90");
        phone.ask(json!({"do": "hearSound", "sound": "90"}));
        assert_eq!(last()["person"], Value::Null);
        // Our own coming back is no second one.
        let before = phone.said("soundboard");
        played("1", 0.5);
        assert_eq!(phone.said("soundboard"), before);
        // Someone else's, at the volume of theirs; not heard while deafened.
        phone.ask(json!({"do": "personSoundboardVolume", "user": "2", "volume": 0.0}));
        played("2", 1.0);
        assert_eq!((&last()["person"], &last()["volume"]), (&json!("2"), &json!(0.0)));
        phone.ask(json!({"do": "deafen", "deafened": true}));
        played("2", 1.0);
        assert_eq!(last()["url"], Value::Null);
        assert_eq!(kc_app::volumes::Volumes::load().soundboard().len(), 1);
    }

    /// A keyframe and a frame after it, as Annex-B.
    const KEY: [u8; 6] = [0, 0, 0, 1, 0x65, 1];

    impl Phone {
        fn started(&self, user: u64, stream: bool) -> Arc<VideoFeed> {
            let feed = Arc::new(VideoFeed::default());
            feed.push(KEY.to_vec(), true);
            self.event(UiEvent::VideoStarted { account: ME, user_id: Snowflake(user), stream, feed: feed.clone() });
            feed
        }

        fn stopped(&self, user: u64, stream: bool, feed: Arc<VideoFeed>) {
            self.event(UiEvent::VideoStopped { account: ME, user_id: Snowflake(user), stream, feed });
        }

        fn call(&self) -> Value {
            self.ask(json!({"do": "call"}))
        }

        fn in_call() -> Self {
            let phone = Self::new();
            phone.in_voice(1, Some(5), Some(VOICE));
            phone.in_voice(2, Some(5), Some(VOICE));
            phone.joined(VOICE);
            phone.joined(VOICE);
            phone
        }
    }

    #[test]
    fn arriving_video_is_listed_until_it_ends() {
        let phone = Phone::in_call();
        assert_eq!(phone.call()["people"][0]["camera"], Value::Null);
        let first = phone.started(2, false);
        let id = phone.call()["people"][0]["camera"].as_u64().unwrap();
        assert!(matches!(plug::next(id, Duration::ZERO), plug::Next::Frame(_)));
        // Replaced by a newer one: the end of the first is no news.
        let second = phone.started(2, false);
        let newer = phone.call()["people"][0]["camera"].as_u64().unwrap();
        assert_ne!(id, newer);
        assert!(matches!(plug::next(id, Duration::ZERO), plug::Next::Closed));
        phone.stopped(2, false, first);
        assert_eq!(phone.call()["people"][0]["camera"], newer);
        phone.stopped(2, false, second);
        assert_eq!(phone.call()["people"][0]["camera"], Value::Null);

        // Our own screen is not shown to us; the end of the call ends all.
        phone.started(1, true);
        phone.started(1, false);
        let me = phone.call()["people"][1].clone();
        assert_eq!((&me["stream"], me["camera"].is_u64()), (&Value::Null, true));
        phone.ask(json!({"do": "leaveCall"}));
        let own = me["camera"].as_u64().unwrap();
        assert!(matches!(plug::next(own, Duration::ZERO), plug::Next::Closed));
    }

    #[test]
    fn a_stream_is_watched_only_when_opened() {
        let phone = Phone::in_call();
        assert_eq!(phone.call()["watching"], Value::Null);
        phone.event(UiEvent::StreamWatch { account: ME, user_id: Some(Snowflake(2)) });
        assert_eq!(phone.call()["watching"], "2");
        phone.ask(json!({"do": "stopWatching"}));
        assert_eq!(phone.call()["watching"], Value::Null);
        // A move ends it, as on the desktop.
        phone.event(UiEvent::StreamWatch { account: ME, user_id: Some(Snowflake(2)) });
        phone.joined(Snowflake(21));
        assert_eq!(phone.call()["watching"], Value::Null);
    }

    #[test]
    fn our_video_starts_only_when_asked_and_a_failure_is_not_a_lost_call() {
        let phone = Phone::in_call();
        let call = phone.call();
        assert_eq!((&call["camera"], &call["share"], &call["canShare"]), (&json!(false), &json!("off"), &json!(true)));
        phone.event(UiEvent::CameraStarted { account: ME });
        assert_eq!(phone.call()["camera"], true);
        phone.ask(json!({"do": "cameraOff"}));
        assert_eq!(phone.call()["camera"], false);
        phone.event(UiEvent::VoiceError { account: ME, message: "camera: it is in use".into() });
        phone.event(UiEvent::CameraFailed { account: ME });
        assert_eq!(phone.state(), "connected");
        assert_eq!((phone.said("callTrouble"), phone.said("cameraFailed")), (1, 1));

        phone.event(UiEvent::StreamStarted { account: ME });
        assert_eq!(phone.call()["share"], "live");
        phone.event(UiEvent::StreamError { account: ME, message: "gone".into() });
        assert_eq!(phone.call()["share"], "off");
        // Nothing of ours carries over to the next call.
        phone.event(UiEvent::CameraStarted { account: ME });
        phone.event(UiEvent::StreamStarted { account: ME });
        phone.ask(json!({"do": "leaveCall"}));
        phone.event(UiEvent::VoiceLeft { account: ME, lost: false });
        phone.ask(json!({"do": "joinCall", "channel": "20"}));
        phone.joined(VOICE);
        let call = phone.call();
        assert_eq!((&call["camera"], &call["share"]), (&json!(false), &json!("off")));
    }

    #[test]
    fn a_quality_is_the_desktops() {
        let settings = |height, fps| Quality { height, fps }.settings();
        let usual = settings(720, 30);
        let desktop = VideoSettings::default();
        assert_eq!((usual.width, usual.height, usual.bitrate_kbps), (desktop.width, desktop.height, desktop.bitrate_kbps));
        assert_eq!((settings(540, 15).width, settings(1080, 60).width, settings(360, 24).width), (960, 1920, 640));
    }
}
