//! Calls: joining and leaving, ringing, mute, volumes, and what the call
//! screens draw. The sessions do the work, as on the desktop (kc-ui's
//! `voice.rs`); the sound goes through [`kc_audio::plug`].

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kc_app::session::{self, AccountId, Command, Session, UiEvent, VoiceUiState};
use kc_app::volumes::{self, Volumes};
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Channel, ChannelType, State, StoreEvent, permissions};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Shared, to_json};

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

/// What the call screens ask for.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// Joins a voice channel, or the call in a DM (starting it if there is
    /// none, which rings the others).
    JoinCall { channel: Snowflake },
    /// Joins the call that rings us; never rings anyone back.
    AcceptCall { channel: Snowflake },
    LeaveCall,
    DeclineCall { channel: Snowflake },
    Mute { muted: bool },
    Deafen { deafened: bool },
    /// `volume` is a slider's position: 1 is normal.
    UserVolume { user: Snowflake, volume: f64 },
    /// The call the account is in.
    Call,
    /// The call in a channel, whoever is in it.
    CallIn { channel: Snowflake },
    /// Who is in each voice channel of a server.
    VoicePeople { server: Snowflake },
    /// The DMs with a call going on.
    DmCalls,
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
    /// The interface is about to be told of a change.
    telling: bool,
}

impl Calls {
    fn volumes(&mut self) -> &mut HashMap<Snowflake, f32> {
        self.volumes.get_or_insert_with(|| Volumes::load().users())
    }

    /// What an account left behind says of its call is not about the next.
    pub(super) fn forget_left(&mut self) {
        self.left = None;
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
    me: bool,
    muted: bool,
    deafened: bool,
    /// By a moderator, not by their own choice.
    server_muted: bool,
    server_deafened: bool,
    /// Sharing a screen or a camera, which the phone does not show yet.
    streaming: bool,
    video: bool,
    /// The volume slider's position.
    volume: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CallView {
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
    can_join: bool,
    /// Why not, when it cannot be joined.
    refusal: Option<&'static str>,
    /// When the call began (Unix ms), if known exactly.
    since: Option<u64>,
    people: Vec<Person>,
}

/// Who is in a channel's call, by name.
fn people(state: &State, channel: &Channel, own: Option<&VoiceUiState>, volumes: &HashMap<Snowflake, f32>) -> Vec<Person> {
    let me = state.my_id();
    let guild = channel.guild_id;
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
                me: Some(user.id) == me,
                muted: voice.mute || muted,
                deafened: voice.deaf || deafened,
                server_muted: voice.mute,
                server_deafened: voice.deaf,
                streaming: voice.self_stream,
                video: voice.self_video,
                volume: volumes::gain_to_slider(f64::from(volumes.get(&user.id).copied().unwrap_or(1.0))),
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
    if channel.kind != ChannelType::GuildVoice {
        return Some("Stages are not on the phone yet");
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

fn view(session: &Session, calls: &mut Calls, id: Snowflake) -> Value {
    let own = session.voice.as_ref();
    let here = own.filter(|voice| voice.channel_id == id);
    let status = match (here, calls.link) {
        (Some(_), Link::Connected) => "connected",
        (Some(_), Link::Reconnecting) => "reconnecting",
        (Some(_), Link::Connecting) => "connecting",
        (None, _) if calls.joining == Some(id) => "connecting",
        (None, _) => "none",
    };
    let calling = calls.calling.is_some_and(|(channel, since)| channel == id && since.elapsed() < RING_LIMIT);
    let volumes = calls.volumes();
    session.store.read(|state| {
        let Some(channel) = state.channels.get(&id) else { return Value::Null };
        let people = people(state, channel, own, volumes);
        let refusal = refusal(state, channel, people.len());
        let person = channel.dm_recipient();
        to_json(CallView {
            channel: id.to_string(),
            title: state.channel_title(channel),
            server: channel.guild_id.and_then(|guild| Some(state.guild(guild)?.name.clone())),
            icon: icon(channel, person.map(|user| (user.id, user.avatar.as_deref()))),
            state: status,
            muted: here.is_some_and(|voice| voice.muted || voice.deafened),
            deafened: here.is_some_and(|voice| voice.deafened),
            calling,
            can_join: refusal.is_none(),
            refusal,
            since: state.call_starts.get(&id).filter(|start| start.exact && !people.is_empty()).map(|start| start.at),
            people,
        })
    })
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
            Request::JoinCall { channel } => self.join_call(channel, true),
            Request::AcceptCall { channel } => {
                let ringing = self.lock().calls.ringing;
                match ringing {
                    Some((account, id)) if id == channel => {
                        // On another account: that one comes to the front, in
                        // the conversation that called.
                        if self.lock().account != Some(account) {
                            self.switch_for_call(account);
                            self.say(json!({"type": "openChannel", "channel": channel.to_string()}));
                        }
                        self.join_call(channel, false);
                    }
                    _ => self.notice("The call is over"),
                }
            }
            Request::LeaveCall => self.leave_call(),
            Request::DeclineCall { channel } => self.decline_call(channel),
            Request::Mute { muted } => self.set_voice_flags(|voice| {
                let changed = voice.muted != muted;
                voice.muted = muted;
                changed
            }, |account| Command::SetMute { account, muted }),
            Request::Deafen { deafened } => self.set_voice_flags(|voice| {
                let changed = voice.deafened != deafened;
                voice.deafened = deafened;
                changed
            }, |account| Command::SetDeafen { account, deafened }),
            Request::UserVolume { user, volume } => self.set_user_volume(user, volume),
            Request::Call => {
                let mut inner = self.lock();
                let inner = &mut *inner;
                let Some(session) = &inner.session else { return Value::Null };
                let here = inner.calls.joining.or(session.voice.as_ref().map(|voice| voice.channel_id));
                return here.map_or(Value::Null, |id| view(session, &mut inner.calls, id));
            }
            Request::CallIn { channel } => {
                let mut inner = self.lock();
                let inner = &mut *inner;
                let Some(session) = &inner.session else { return Value::Null };
                return view(session, &mut inner.calls, channel);
            }
            Request::VoicePeople { server } => {
                let mut inner = self.lock();
                let inner = &mut *inner;
                let Some(session) = &inner.session else { return Value::Null };
                let volumes = inner.calls.volumes();
                return session.store.read(|state| {
                    let mut channels: Vec<Snowflake> =
                        state.guild_voice_states(server).iter().filter_map(|voice| voice.channel_id).collect();
                    channels.sort_unstable();
                    channels.dedup();
                    let rows = channels.into_iter().filter_map(|id| {
                        let people = people(state, state.channels.get(&id)?, session.voice.as_ref(), volumes);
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

    /// The desktop's `join_voice_channel` and `join_call`. The open chat
    /// stays the open chat; for a DM the interface opens it first.
    fn join_call(self: &Arc<Self>, id: Snowflake, ring: bool) {
        self.stop_ringing_us(id);
        let mut inner = self.lock();
        let inner = &mut *inner;
        let (Some(account), Some(session)) = (inner.account, &mut inner.session) else { return };
        let Some(channel) = session.store.read(|state| state.channels.get(&id).cloned()) else { return };
        let here = session.voice.as_ref().is_some_and(|voice| voice.channel_id == id);
        if (here && !inner.calls.leaving()) || inner.calls.joining == Some(id) {
            return;
        }
        let (refused, alone) = session.store.read(|state| {
            let people = state.voice_states.values().filter(|voice| voice.channel_id == Some(id)).count();
            (refusal(state, &channel, people), !others_in(state, id))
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
        self.command(Command::JoinVoice {
            account,
            guild_id: channel.guild_id,
            channel_id: id,
        });
        let calls = &mut inner.calls;
        calls.joining = Some(id);
        calls.link = Link::Connecting;
        calls.joins += 1;
        calls.calling = None;
        // Starting a call rings the others; joining one going does not.
        if ring && channel.is_private() && alone {
            calls.calling = Some((id, Instant::now()));
            let http = session.http.clone();
            self.runtime.spawn(async move { http.ring_call(id).await });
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
    pub(super) fn leave_call(self: &Arc<Self>) {
        let mut inner = self.lock();
        let inner = &mut *inner;
        let (Some(account), Some(session)) = (inner.account, &mut inner.session) else { return };
        let was_in = session.voice.take().is_some();
        if inner.calls.joining.take().is_none() && !was_in {
            return;
        }
        inner.calls.calling = None;
        inner.calls.left = Some(Instant::now());
        self.command(Command::LeaveVoice { account });
        self.calls_changed();
    }

    fn decline_call(self: &Arc<Self>, id: Snowflake) {
        let ringing = self.lock().calls.ringing.filter(|(_, ringing)| *ringing == id).map(|(account, _)| account);
        self.stop_ringing_us(id);
        let asked = {
            let mut inner = self.lock();
            ringing.or(inner.account).and_then(|account| {
                inner.aside(account, |inner| {
                    let session = inner.session.as_ref()?;
                    Some((session.http.clone(), session.store.read(|state| state.my_id())))
                })
            })
        };
        let Some((http, me)) = asked.flatten() else { return };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let me: Vec<Snowflake> = me.into_iter().collect();
            if let Err(error) = http.stop_ringing(id, Some(&me)).await {
                shared.notice(format!("Could not decline: {error}"));
            }
        });
    }

    fn set_voice_flags(
        self: &Arc<Self>,
        change: impl FnOnce(&mut VoiceUiState) -> bool,
        command: impl FnOnce(AccountId) -> Command,
    ) {
        let mut inner = self.lock();
        let account = inner.account;
        let voice = inner.session.as_mut().and_then(|session| session.voice.as_mut());
        if let (Some(account), Some(voice)) = (account, voice)
            && change(voice)
        {
            self.command(command(account));
            self.calls_changed();
        }
    }

    fn set_user_volume(self: &Arc<Self>, user_id: Snowflake, position: f64) {
        let volume = volumes::slider_to_gain(position.clamp(0.0, 2.0)) as f32;
        let mut inner = self.lock();
        let Some(account) = inner.account else { return };
        inner.calls.volumes().insert(user_id, volume);
        self.command(Command::SetUserVolume { account, user_id, volume });
        let saved = Volumes::load();
        let saved = Volumes::from_maps(inner.calls.volumes(), &saved.streams(), &saved.soundboard());
        if let Err(error) = saved.save() {
            tracing::warn!(%error, "the volumes could not be saved");
        }
        self.calls_changed();
    }

    // -- events --------------------------------------------------------------

    pub(super) fn call_event(self: &Arc<Self>, event: UiEvent) {
        let current = self.lock().account;
        match event {
            UiEvent::VoiceJoined { account, channel_id } if current == Some(account) => {
                let mut inner = self.lock();
                let inner = &mut *inner;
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
                match &mut session.voice {
                    Some(voice) if voice.channel_id == channel_id => {}
                    // Moved: the switches stay as they were.
                    Some(voice) => {
                        voice.guild_id = guild_id;
                        voice.channel_id = channel_id;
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
            }
            UiEvent::VoiceLeft { account, .. } if current == Some(account) => {
                let mut inner = self.lock();
                inner.calls.left = None;
                if inner.calls.joining.is_none() {
                    inner.calls.calling = None;
                }
                if let Some(session) = &mut inner.session {
                    session.voice = None;
                }
            }
            UiEvent::VoiceSpeaking {
                account,
                user_id,
                speaking,
            } if current == Some(account) => {
                return self.say(json!({"type": "speaking", "user": user_id.to_string(), "speaking": speaking}));
            }
            UiEvent::VoiceError { account, message } if current == Some(account) => {
                let failed = {
                    let mut inner = self.lock();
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
                    self.notice(message);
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
                if ringing { self.ring_us(account, channel_id) } else { self.stop_ringing_us(channel_id) }
            }
            _ => return,
        }
        self.calls_changed();
    }

    /// Who is in a call changed, or a channel or server they are in.
    pub(super) fn call_store_event(self: &Arc<Self>, event: &StoreEvent) {
        match event {
            StoreEvent::VoiceStateUpdated { .. } => {
                let mut inner = self.lock();
                let inner = &mut *inner;
                if let (Some(session), Some((channel, _))) = (&inner.session, inner.calls.calling)
                    && session.store.read(|state| others_in(state, channel))
                {
                    // They answered.
                    inner.calls.calling = None;
                }
            }
            StoreEvent::Ready
            | StoreEvent::CallStartUpdated(_)
            | StoreEvent::GuildAdded(_)
            | StoreEvent::ChannelUpdated(_)
            | StoreEvent::ChannelRemoved(_) => {}
            _ => return,
        }
        self.calls_changed();
    }

    /// The account is gone or another: no call, and nothing rings.
    pub(super) fn forget_calls(self: &Arc<Self>) {
        let ringing = self.lock().calls.ringing;
        if let Some((_, channel)) = ringing {
            self.stop_ringing_us(channel);
        }
        self.lock().calls = Calls::default();
        self.calls_changed();
    }

    pub(super) fn in_or_joining_call(&self) -> bool {
        self.in_call() || self.lock().calls.joining.is_some()
    }

    fn in_call(&self) -> bool {
        self.lock().session.as_ref().is_some_and(|session| session.voice.is_some())
    }

    /// Someone calls: Kotlin rings, and shows who.
    fn ring_us(self: &Arc<Self>, account: AccountId, id: Snowflake) {
        let ring = {
            let mut inner = self.lock();
            let front = inner.account == Some(account);
            if inner.calls.ringing == Some((account, id)) || front && inner.calls.joining == Some(id) {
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
            shared.stop_ringing_us(id);
        });
    }

    fn stop_ringing_us(&self, id: Snowflake) {
        {
            let mut inner = self.lock();
            if inner.calls.ringing.is_none_or(|(_, ringing)| ringing != id) {
                return;
            }
            inner.calls.ringing = None;
        }
        self.say(json!({"type": "ringStopped", "channel": id.to_string()}));
    }

    /// Tells the interface to ask for the call again, once for a burst.
    fn calls_changed(self: &Arc<Self>) {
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use kc_core::Token;
    use kc_core::account::Account;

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
            let dir = std::env::temp_dir().join(format!("kc-android-calls-{}", std::process::id()));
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
        assert_eq!(kc_app::volumes::Volumes::load().users().len(), 1);
    }
}
