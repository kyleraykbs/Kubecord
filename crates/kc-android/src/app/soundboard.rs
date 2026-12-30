//! The soundboard, as the desktop's `soundboard.rs`: Discord's sounds from
//! its catalog, once; a server's from the gateway when the soundboard opens;
//! playing one tells Discord, and is heard here at once. What others play
//! comes over the gateway. Kotlin gets the sound's address and plays it.

use kc_app::session;
use kc_app::volumes;
use kc_core::Snowflake;
use kc_state::{SoundboardSound, State, StatusEmoji, User, permissions};
use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// The sounds that can be played in the call: asks for those not known,
    /// and `soundboardChanged` says when they are, until it is closed.
    OpenSoundboard,
    Soundboard,
    CloseSoundboard,
    /// To everyone in the call.
    PlaySound { sound: Snowflake },
    /// Here alone.
    HearSound { sound: Snowflake },
    /// How loud all of them are here: a slider's position.
    SoundboardVolume { volume: f64 },
    /// How loud those someone plays are.
    PersonSoundboardVolume { user: Snowflake, volume: f64 },
}

/// The account's soundboard.
#[derive(Default)]
pub(super) struct Board {
    open: bool,
    /// Discord's own sounds.
    defaults: Option<Vec<SoundboardSound>>,
    /// How loud all are; none is as they come.
    volume: Option<f64>,
}

/// Whether sounds may be played in the channel, and the servers whose sounds
/// may: its own, and with Nitro the rest.
fn sources(state: &State, channel: Snowflake, guild: Option<Snowflake>) -> (bool, Vec<Snowflake>) {
    let nitro = state.me.as_ref().is_some_and(User::has_nitro);
    let granted = state.permissions_in(channel);
    let private = guild.is_none();
    let external = nitro && (private || granted & permissions::USE_EXTERNAL_SOUNDS != 0);
    let others = state.ordered_guilds().into_iter().map(|guild| guild.id).filter(|id| external && Some(*id) != guild);
    (private || granted & permissions::USE_SOUNDBOARD != 0, guild.into_iter().chain(others).collect())
}

fn emoji(id: Option<Snowflake>, name: Option<&str>) -> Value {
    match (id, name) {
        (Some(id), name) => json!({"text": name.unwrap_or_default(), "url": kc_http::cdn::emoji(id, false, 48)}),
        (None, Some(name)) => json!({"text": name}),
        (None, None) => Value::Null,
    }
}

impl Shared {
    pub(super) fn soundboard_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::OpenSoundboard => self.open_soundboard(),
            Request::Soundboard => return self.soundboard(),
            Request::CloseSoundboard => self.lock().board.open = false,
            Request::PlaySound { sound } => self.play_sound(sound),
            Request::HearSound { sound } => {
                if let Some(sound) = self.find_sound(sound) {
                    self.hear_sound(None, sound.sound_id, sound.volume, Value::Null, true);
                }
            }
            Request::SoundboardVolume { volume } => self.lock().board.volume = Some(volumes::slider_to_gain(volume.clamp(0.0, 1.0))),
            Request::PersonSoundboardVolume { user, volume } => self.set_soundboard_volume(user, volume),
        }
        Value::Null
    }

    fn open_soundboard(self: &Arc<Self>) {
        let ask = {
            let mut inner = self.call_side();
            inner.board.open = true;
            let (Some(account), Some(session)) = (inner.account, &inner.session) else { return };
            let Some(voice) = &session.voice else { return };
            let missing: Vec<Snowflake> = session.store.read(|state| {
                let (_, sources) = sources(state, voice.channel_id, voice.guild_id);
                sources.into_iter().filter(|id| state.guilds.get(id).is_some_and(|guild| guild.soundboard_sounds.is_empty())).collect()
            });
            if let Some(gateway) = session::gateway(account) {
                gateway.request_soundboard_sounds(&missing);
            }
            inner.board.defaults.is_none().then(|| session.http.clone())
        };
        let Some(http) = ask else { return };
        let shared = self.clone();
        self.runtime.spawn(async move {
            match http.default_soundboard_sounds().await {
                Ok(sounds) => {
                    shared.lock().board.defaults = Some(sounds);
                    shared.say(json!({"type": "soundboardChanged"}));
                }
                Err(error) => shared.notice(format!("Could not load Discord's sounds: {error}")),
            }
        });
    }

    fn soundboard(&self) -> Value {
        let inner = self.call_side();
        let Some(session) = &inner.session else { return Value::Null };
        let Some(voice) = &session.voice else { return Value::Null };
        session.store.read(|state| {
            let (may_play, sources) = sources(state, voice.channel_id, voice.guild_id);
            let discords = inner.board.defaults.as_deref().map(|sounds| ("Discord", sounds));
            let servers = sources.iter().filter_map(|id| state.guilds.get(id)).map(|guild| (guild.name.as_str(), guild.soundboard_sounds.as_slice()));
            let groups: Vec<Value> = discords
                .into_iter()
                .chain(servers)
                .filter_map(|(name, sounds)| {
                    let sounds: Vec<Value> = sounds
                        .iter()
                        .filter(|sound| sound.available)
                        .map(|sound| json!({"id": sound.sound_id.to_string(), "name": sound.name, "emoji": emoji(sound.emoji_id, sound.emoji_name.as_deref())}))
                        .collect();
                    (!sounds.is_empty()).then(|| json!({"name": name, "sounds": sounds}))
                })
                .collect();
            json!({"mayPlay": may_play, "groups": groups})
        })
    }

    /// One that can be played in the call.
    fn find_sound(&self, id: Snowflake) -> Option<SoundboardSound> {
        let inner = self.call_side();
        let session = inner.session.as_ref()?;
        let voice = session.voice.as_ref()?;
        session.store.read(|state| {
            let (_, sources) = sources(state, voice.channel_id, voice.guild_id);
            let servers = sources.iter().filter_map(|id| state.guilds.get(id)).flat_map(|guild| &guild.soundboard_sounds);
            inner.board.defaults.iter().flatten().chain(servers).find(|sound| sound.sound_id == id).cloned()
        })
    }

    fn play_sound(self: &Arc<Self>, id: Snowflake) {
        let Some(sound) = self.find_sound(id) else { return };
        let (http, channel, me) = {
            let inner = self.call_side();
            let Some(session) = &inner.session else { return };
            let Some(voice) = &session.voice else { return };
            if !session.store.read(|state| sources(state, voice.channel_id, voice.guild_id).0) {
                return;
            }
            (session.http.clone(), voice.channel_id, session.store.read(State::my_id))
        };
        // Shown on us, as others see it, and heard at once.
        self.hear_sound(me, id, sound.volume, emoji(sound.emoji_id, sound.emoji_name.as_deref()), true);
        let shared = self.clone();
        self.runtime.spawn(async move {
            if let Err(error) = http.send_soundboard_sound(channel, &sound).await {
                shared.trouble(&format!("Could not play the sound: {error}"));
            }
        });
    }

    /// Someone played one: heard when we are in that call and not deafened.
    pub(super) fn sound_played(&self, channel: Snowflake, user: Snowflake, sound: Snowflake, volume: f64, shown: Option<&StatusEmoji>) {
        let hears = {
            let inner = self.call_side();
            let Some(session) = &inner.session else { return };
            // Ours was heard, and shown, as we played it.
            if session.store.read(State::my_id) == Some(user) {
                return;
            }
            session.voice.as_ref().is_some_and(|voice| voice.channel_id == channel && !voice.deafened)
        };
        let shown = match shown {
            Some(StatusEmoji::Custom { id, name, .. }) => emoji(Some(*id), Some(name)),
            Some(StatusEmoji::Unicode(text)) => emoji(None, Some(text)),
            None => Value::Null,
        };
        self.hear_sound(Some(user), sound, volume, shown, hears);
    }

    fn hear_sound(&self, player: Option<Snowflake>, sound: Snowflake, volume: f64, emoji: Value, hears: bool) {
        let volume = {
            let mut inner = self.lock();
            let theirs = player.and_then(|user| inner.calls.soundboard_volumes().get(&user).copied()).map_or(1.0, f64::from);
            volume.clamp(0.0, 1.0) * inner.board.volume.unwrap_or(1.0) * theirs
        };
        self.say(json!({
            "type": "soundboard",
            "person": player.map(|user| user.to_string()),
            "url": hears.then(|| format!("https://cdn.discordapp.com/soundboard-sounds/{sound}")),
            "volume": volume,
            "emoji": emoji,
        }));
    }

    /// A server's sounds came, or changed.
    pub(super) fn sounds_came(&self) {
        if self.lock().board.open {
            self.say(json!({"type": "soundboardChanged"}));
        }
    }
}
