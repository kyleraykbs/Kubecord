//! The sounds of a call for apps without the desktop's own sound code: which
//! there are, Discord's files for them, and who coming and going is heard.
//!
//! The files are Discord's public web assets, found and kept as kc-ui's
//! `sounds.rs` describes (its code is the same, but bound to GTK). Until
//! they are there a short tone made here plays.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kc_core::Snowflake;
use kc_state::{ChannelType, State};
use serde::{Deserialize, Serialize};

use crate::sound_packs::{self, MonthDay, SoundPack};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallSound {
    VoiceJoin,
    VoiceLeave,
    Disconnected,
    UserJoin,
    UserLeave,
    Mute,
    Unmute,
    Deafen,
    Undeafen,
    /// Over and over while the others are rung.
    Calling,
    StreamStart,
    StreamStop,
    ViewerJoin,
    ViewerLeave,
}

impl CallSound {
    pub const ALL: [Self; 14] = [
        Self::VoiceJoin,
        Self::VoiceLeave,
        Self::Disconnected,
        Self::UserJoin,
        Self::UserLeave,
        Self::Mute,
        Self::Unmute,
        Self::Deafen,
        Self::Undeafen,
        Self::Calling,
        Self::StreamStart,
        Self::StreamStop,
        Self::ViewerJoin,
        Self::ViewerLeave,
    ];

    /// The default sound's name in Discord's web app.
    pub fn discord_name(self) -> &'static str {
        match self {
            Self::VoiceJoin | Self::UserJoin => "user_join",
            Self::VoiceLeave | Self::Disconnected => "disconnect",
            Self::UserLeave => "user_leave",
            Self::Mute => "mute",
            Self::Unmute => "unmute",
            Self::Deafen => "deafen",
            Self::Undeafen => "undeafen",
            Self::Calling => "call_calling",
            Self::StreamStart => "stream_started",
            Self::StreamStop => "stream_ended",
            Self::ViewerJoin => "stream_user_joined",
            Self::ViewerLeave => "stream_user_left",
        }
    }

    /// The stand-in: notes as `(Hz, ms)`, 0 Hz a rest.
    fn tone(self) -> &'static [(f32, u32)] {
        match self {
            Self::VoiceJoin => &[(523.0, 90), (784.0, 150)],
            Self::VoiceLeave => &[(784.0, 90), (523.0, 150)],
            Self::Disconnected => &[(330.0, 150), (220.0, 260)],
            Self::UserJoin => &[(659.0, 80), (988.0, 120)],
            Self::UserLeave => &[(988.0, 80), (659.0, 120)],
            Self::Mute => &[(440.0, 70), (330.0, 90)],
            Self::Unmute => &[(330.0, 70), (440.0, 90)],
            Self::Deafen => &[(392.0, 70), (262.0, 110)],
            Self::Undeafen => &[(262.0, 70), (392.0, 110)],
            Self::Calling => &[(440.0, 400), (0.0, 1400)],
            Self::StreamStart => &[(523.0, 70), (659.0, 70), (784.0, 130)],
            Self::StreamStop => &[(784.0, 70), (659.0, 70), (523.0, 130)],
            Self::ViewerJoin => &[(1047.0, 90)],
            Self::ViewerLeave => &[(784.0, 90)],
        }
    }
}

/// What the user wants to hear.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Wishes {
    pub on: bool,
    pub joining: bool,
    pub muting: bool,
    pub calling: bool,
    pub streams: bool,
    pub pack: SoundPack,
    /// The season's sounds while it lasts, before the pack's.
    pub seasonal: bool,
}

impl Default for Wishes {
    fn default() -> Self {
        Self { on: true, joining: true, muting: true, calling: true, streams: true, pack: SoundPack::Classic, seasonal: true }
    }
}

impl Wishes {
    pub fn wants(&self, sound: CallSound) -> bool {
        use CallSound::*;
        self.on
            && match sound {
                VoiceJoin | VoiceLeave | Disconnected | UserJoin | UserLeave => self.joining,
                Mute | Unmute | Deafen | Undeafen => self.muting,
                Calling => self.calling,
                StreamStart | StreamStop | ViewerJoin | ViewerLeave => self.streams,
            }
    }

    /// Discord's files to have at hand on `days`.
    pub fn files(&self, days: &[MonthDay]) -> Vec<&'static str> {
        let wanted = CallSound::ALL.into_iter().filter(|sound| self.wants(*sound)).map(CallSound::discord_name);
        sound_packs::needed(wanted, self.pack, self.seasonal, days)
    }
}

/// `sounds` in the cache folder: the downloaded sounds and the tones.
pub fn folder() -> Option<PathBuf> {
    kc_core::paths::cache_dir().ok().map(|dir| dir.join("sounds"))
}

/// The file that plays for `sound` on `day`: the first of Discord's that is
/// here, else a tone, made when it is not there yet.
pub fn file(dir: &Path, manifest: Option<&Manifest>, sound: CallSound, wishes: &Wishes, day: MonthDay) -> Option<PathBuf> {
    let name = sound.discord_name();
    let ours = sound_packs::choices(name, wishes.pack, wishes.seasonal, day)
        .into_iter()
        .find_map(|(_, file)| downloaded(dir, manifest, file));
    ours.or_else(|| {
        let tones = dir.join("builtin");
        let path = tones.join(format!("{sound:?}.wav").to_lowercase());
        if !path.is_file() {
            std::fs::create_dir_all(&tones).ok()?;
            std::fs::write(&path, kc_audio::tone::tone_wav(sound.tone(), 0.6)).ok()?;
        }
        Some(path)
    })
}

/// Whether all of `wanted` is here: nothing to ask Discord for.
pub fn complete(dir: &Path, manifest: Option<&Manifest>, wanted: &[&str]) -> bool {
    wanted.iter().all(|name| downloaded(dir, manifest, name).is_some())
}

/// Which file Discord's web app uses for each sound name, as found by
/// [`discover`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Seconds since 1970 when it was found.
    pub discovered: u64,
    /// Sound name (`message1`) → file name (`3ed22d14f3c30bc4.mp3`).
    pub files: BTreeMap<String, String>,
}

impl Manifest {
    pub fn load(dir: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).ok()?).ok()
    }

    fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec_pretty(self).unwrap_or_default(),
        )
    }
}

/// Where Discord's sound `name` is kept, when it has been downloaded.
fn downloaded(cache: &Path, manifest: Option<&Manifest>, name: &str) -> Option<PathBuf> {
    let path = cache.join("discord").join(manifest?.files.get(name)?);
    path.is_file().then_some(path)
}

// -- finding and fetching -----------------------------------------------------

const WEB_APP: &str = "https://discord.com/app";
const ASSETS: &str = "https://discord.com/assets/";
/// Scripts read at most while looking for the sounds.
const MAX_SCRIPTS: usize = 40;

static SCRIPT_SRC: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"src="(/assets/[A-Za-z0-9._-]+\.js)""#).unwrap());
/// `"./message1.mp3":"31742"` (the id may be unquoted).
static SOUND_MODULE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#""\./([a-z0-9_]+)\.mp3"\s*:\s*"?(\d+)"?"#).unwrap());
/// `31742(e,t,n){"use strict";e.exports=n.p+"3ed22d14f3c30bc4.mp3"}`, or
/// the older `31742:function(e,t,n){…}` / `31742:(e,t,n)=>{…}` forms.
static MODULE_FILE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r#"(?:^|[,{])\s*(\d+)\s*(?::\s*(?:function\s*)?)?\(\s*\w+\s*,\s*\w+\s*,\s*\w+\s*\)\s*(?:=>\s*)?\{\s*(?:"use strict";\s*)?\w+\.exports\s*=\s*\w+\.p\s*\+\s*"([0-9a-f]+\.mp3)""#,
    )
    .unwrap()
});

/// The web app's script URLs, the main bundle (`web.*.js`) first.
fn script_urls(html: &str) -> Vec<String> {
    let mut urls: Vec<String> = SCRIPT_SRC
        .captures_iter(html)
        .map(|capture| format!("https://discord.com{}", &capture[1]))
        .collect();
    // Drop every duplicate (not just adjacent ones), keeping first order, so
    // the fetch budget is not spent twice on the same script.
    let mut seen = std::collections::HashSet::new();
    urls.retain(|url| seen.insert(url.clone()));
    urls.sort_by_key(|url| !url.contains("/assets/web."));
    urls
}

/// What one script tells about the sounds.
#[derive(Default)]
struct Clues {
    /// Sound name → module id.
    names: HashMap<String, String>,
    /// Module id → file name.
    files: HashMap<String, String>,
}

impl Clues {
    fn read(&mut self, script: &str) {
        for capture in SOUND_MODULE.captures_iter(script) {
            self.names
                .insert(capture[1].to_owned(), capture[2].to_owned());
        }
        for capture in MODULE_FILE.captures_iter(script) {
            self.files
                .insert(capture[1].to_owned(), capture[2].to_owned());
        }
    }

    /// Sound name → file, for every name whose module was found.
    fn files(&self) -> BTreeMap<String, String> {
        self.names
            .iter()
            .filter_map(|(name, module)| Some((name.clone(), self.files.get(module)?.clone())))
            .collect()
    }

    fn has_all(&self, names: &[&str]) -> bool {
        let files = self.files();
        names.iter().all(|name| files.contains_key(*name))
    }
}

/// The normal call sounds, which are always there to find.
fn defaults() -> Vec<&'static str> {
    Wishes { seasonal: false, ..Wishes::default() }.files(&[(1, 5)])
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Reads Discord's web app for the sound files' names.
async fn discover(wanted: &[&'static str]) -> Result<Manifest, String> {
    let html = kc_http::cdn::fetch(WEB_APP)
        .await
        .map_err(|error| format!("could not load Discord's web app: {error}"))?;
    let html = String::from_utf8_lossy(&html);
    let scripts = script_urls(&html);
    if scripts.is_empty() {
        return Err("Discord's web app lists no scripts".to_owned());
    }
    let mut clues = Clues::default();
    for url in scripts.iter().take(MAX_SCRIPTS) {
        match kc_http::cdn::fetch(url).await {
            Ok(script) => clues.read(&String::from_utf8_lossy(&script)),
            Err(error) => tracing::debug!(%error, url, "web app script"),
        }
        if clues.has_all(wanted) {
            break;
        }
    }
    let files = clues.files();
    if files.is_empty() {
        return Err("no sounds found in Discord's web app".to_owned());
    }
    Ok(Manifest {
        discovered: unix_now(),
        files,
    })
}

/// Whether bytes look like an MP3 (ID3 tag or an MPEG frame).
fn looks_like_mp3(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ID3") || (bytes.len() > 1 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0)
}

/// Downloads every wanted sound the manifest names and the cache lacks.
/// Returns how many of the wanted sounds are present afterwards.
async fn download(dir: &Path, manifest: &Manifest, wanted: &[&'static str]) -> (usize, Vec<String>) {
    let folder = dir.join("discord");
    let _ = tokio::fs::create_dir_all(&folder).await;
    let mut present = 0;
    let mut problems = Vec::new();
    for name in wanted {
        let Some(file) = manifest.files.get(*name) else {
            problems.push(format!("{name}: not found in the web app"));
            continue;
        };
        let path = folder.join(file);
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            present += 1;
            continue;
        }
        match kc_http::cdn::fetch(&format!("{ASSETS}{file}")).await {
            Ok(bytes) if looks_like_mp3(&bytes) => {
                let partial = path.with_extension("part");
                if tokio::fs::write(&partial, &bytes).await.is_ok()
                    && tokio::fs::rename(&partial, &path).await.is_ok()
                {
                    present += 1;
                }
            }
            Ok(_) => problems.push(format!("{name}: not an MP3")),
            Err(error) => problems.push(format!("{name}: {error}")),
        }
    }
    (present, problems)
}

/// Makes sure Discord's sounds are in the cache: reads the manifest (or,
/// with `rediscover` or none saved, finds it again) and downloads what is
/// missing. A download that fails with a saved manifest triggers one
/// fresh discovery, since Discord may have renamed the files; for a pack's
/// or season's sounds, which it may have dropped, at most once a day.
pub async fn ensure(dir: PathBuf, wanted: Vec<&'static str>, rediscover: bool) -> Result<(Manifest, usize, Vec<String>), String> {
    let known = Manifest::load(&dir);
    let find = async || {
        let mut names = defaults();
        names.extend(&wanted);
        let mut found = discover(&names).await?;
        // A sound no longer named may still be here, or be there to download.
        for (name, file) in known.iter().flat_map(|known| &known.files) {
            found.files.entry(name.clone()).or_insert_with(|| file.clone());
        }
        Ok::<_, String>(found)
    };
    let (mut manifest, fresh) = match &known {
        Some(known) if !rediscover => (known.clone(), false),
        _ => (find().await?, true),
    };
    let (mut present, mut problems) = download(&dir, &manifest, &wanted).await;
    if !fresh && present < wanted.len() {
        let complete = defaults()
            .iter()
            .all(|name| downloaded(&dir, Some(&manifest), name).is_some());
        if !complete || unix_now().saturating_sub(manifest.discovered) > 24 * 60 * 60 {
            match find().await {
                Ok(found) => {
                    manifest = found;
                    (present, problems) = download(&dir, &manifest, &wanted).await;
                }
                Err(error) if complete => problems.push(error),
                Err(error) => return Err(error),
            }
        }
    }
    manifest
        .save(&dir)
        .map_err(|error| format!("could not save the sound list: {error}"))?;
    Ok((manifest, present, problems))
}

// -- who comes and goes -------------------------------------------------------

/// In a bigger crowd than this, people coming and going make no sound (as
/// on Discord).
const CROWD: usize = 25;

/// Whether somebody came (`true`) or went (`false`) audibly.
fn came_or_went(before: &HashSet<Snowflake>, after: &HashSet<Snowflake>) -> Option<bool> {
    let (joined, left) = (after.difference(before).count(), before.difference(after).count());
    (before.len() <= CROWD && joined + left > 0).then_some(joined > 0)
}

/// The people (other than you) in a call, and which of Discord's tellings
/// of it they are from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallPeople {
    guild_id: Option<Snowflake>,
    channel_id: Snowflake,
    snapshot: (u64, u64),
    people: HashSet<Snowflake>,
}

impl CallPeople {
    pub fn look(state: &State, guild_id: Option<Snowflake>, channel_id: Snowflake) -> Self {
        let me = state.my_id();
        Self {
            guild_id,
            channel_id,
            snapshot: state.voice_snapshot(guild_id, channel_id),
            people: state
                .voice_states
                .values()
                .filter(|voice| voice.channel_id == Some(channel_id))
                .map(|voice| voice.user_id)
                .filter(|user| Some(*user) != me)
                .collect(),
        }
    }

    /// Looks again: the sound for who came or went since. None when Discord
    /// told the whole list anew (a new gateway session, a server back from
    /// an outage): who is missing then left some time ago, or not at all.
    pub fn update(&mut self, state: &State) -> Option<CallSound> {
        let now = Self::look(state, self.guild_id, self.channel_id);
        let before = std::mem::replace(self, now);
        let stage = state.channels.get(&self.channel_id).is_some_and(|channel| channel.kind == ChannelType::GuildStageVoice);
        if before.snapshot != self.snapshot || stage {
            return None;
        }
        came_or_went(&before.people, &self.people)
            .map(|came| if came { CallSound::UserJoin } else { CallSound::UserLeave })
    }
}

/// Who watches one of your streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watched {
    /// Which stream of this key: one made again starts with nobody.
    opened: u64,
    viewers: HashSet<Snowflake>,
}

/// The sound for a change of who watches a stream of yours.
pub fn watching_changed(before: Option<&Watched>, now: &Watched) -> Option<CallSound> {
    let before = before.filter(|before| before.opened == now.opened)?;
    came_or_went(&before.viewers, &now.viewers)
        .map(|came| if came { CallSound::ViewerJoin } else { CallSound::ViewerLeave })
}

/// The account's stream `key` as it is now, if it is its own and goes on.
pub fn own_stream(state: &State, key: &str) -> Option<Watched> {
    let me = state.my_id()?;
    let stream = state.streams.get(key).filter(|_| key.rsplit(':').next() == Some(me.to_string().as_str()))?;
    Some(Watched {
        opened: stream.opened,
        viewers: stream.viewer_ids.iter().copied().filter(|user| *user != me).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const BUNDLE: &str = r#"var a={"./mention1.mp3":"369135","./message1.mp3":"31742","./mute.mp3":645951,"./call_ringing.mp3":"159944"};
        ,31742(e,t,n){"use strict";e.exports=n.p+"3ed22d14f3c30bc4.mp3"},87636(e,t,n){"use strict";e.exports=n.p+"00b48ea9fc787786.mp3"}
        ,645951:function(e,t,n){e.exports=n.p+"7d8709c9f90d5d1e.mp3"},159944:(e,t,n)=>{"use strict";e.exports=n.p+"aaaa1111bbbb2222.mp3"}"#;

    fn voice(user: u64, channel: Option<u64>) -> Value {
        json!({
            "guild_id": "5", "user_id": user.to_string(), "session_id": format!("s{user}"),
            "channel_id": channel.map(|id| id.to_string()),
        })
    }

    /// READY and its supplement, with these people (1 is us) in channel 10.
    fn new_session(state: &mut State, people: &[u64]) {
        state.apply(
            "READY",
            &json!({
                "user": {"id": "1", "username": "me"}, "session_id": "x",
                "guilds": [{"id": "5", "name": "g", "channels": [
                    {"id": "10", "type": 2, "name": "v"}, {"id": "11", "type": 2, "name": "w"}
                ]}],
            }),
        );
        let states: Vec<Value> = people.iter().map(|user| voice(*user, Some(10))).collect();
        state.apply("READY_SUPPLEMENTAL", &json!({"guilds": [{"id": "5", "voice_states": states}]}));
    }

    fn in_a_call(people: &[u64]) -> (State, CallPeople) {
        let mut state = State::default();
        new_session(&mut state, people);
        let call = CallPeople::look(&state, Some(Snowflake(5)), Snowflake(10));
        (state, call)
    }

    #[test]
    fn only_people_of_this_call_coming_and_going_are_heard() {
        let (mut state, mut call) = in_a_call(&[1, 2]);
        let mut hear = |state: &mut State, name: &str, data: Value| {
            state.apply(name, &data);
            call.update(state)
        };
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(3, Some(10))), Some(CallSound::UserJoin));
        // Muting, or the same state told again.
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(3, Some(10))), None);
        // Someone in another channel comes and goes.
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(4, Some(11))), None);
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(4, None)), None);
        // Our own state goes with the old session.
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(1, None)), None);
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(1, Some(10))), None);
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(3, None)), Some(CallSound::UserLeave));
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(3, None)), None);
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(2, Some(11))), Some(CallSound::UserLeave));
    }

    #[test]
    fn a_new_gateway_session_is_nobody_leaving_then_or_later() {
        let (mut state, mut call) = in_a_call(&[1, 2, 3]);
        // 3 left while the connection was away; so did our own state.
        new_session(&mut state, &[2]);
        assert_eq!(call.update(&state), None);
        assert_eq!(call.people, HashSet::from([Snowflake(2)]));
        state.apply("VOICE_STATE_UPDATE", &voice(1, Some(10)));
        assert_eq!(call.update(&state), None);
        // 3 goes on to join another channel: gone from this one long ago.
        state.apply("VOICE_STATE_UPDATE", &voice(3, Some(11)));
        assert_eq!(call.update(&state), None);
        // From here on, who really leaves is heard again.
        state.apply("VOICE_STATE_UPDATE", &voice(2, None));
        assert_eq!(call.update(&state), Some(CallSound::UserLeave));
    }

    #[test]
    fn a_server_going_away_or_told_again_is_nobody_leaving() {
        let (mut state, mut call) = in_a_call(&[1, 2, 3]);
        state.apply("GUILD_DELETE", &json!({"id": "5", "unavailable": true}));
        assert_eq!(call.update(&state), None);
        assert!(call.people.is_empty());
        state.apply("GUILD_CREATE", &json!({"id": "5", "name": "g", "voice_states": [voice(2, Some(10))]}));
        assert_eq!(call.update(&state), None);
        assert_eq!(call.people, HashSet::from([Snowflake(2)]));
    }

    #[test]
    fn a_dm_call_told_again_is_silent_and_its_end_is_heard() {
        let (mut state, _) = in_a_call(&[]);
        let in_dm = |user: u64| json!({"user_id": user.to_string(), "channel_id": "20"});
        let listing = |people: &[u64]| {
            json!({"channel_id": "20", "voice_states": people.iter().map(|user| in_dm(*user)).collect::<Vec<_>>()})
        };
        state.apply("CALL_CREATE", &listing(&[1, 2, 3]));
        let mut call = CallPeople::look(&state, None, Snowflake(20));
        state.apply("CALL_CREATE", &listing(&[1, 2]));
        assert_eq!(call.update(&state), None);
        assert_eq!(call.people, HashSet::from([Snowflake(2)]));
        state.apply("CALL_DELETE", &json!({"channel_id": "20", "unavailable": true}));
        assert_eq!(call.update(&state), None);
        state.apply("CALL_CREATE", &listing(&[1, 2]));
        assert_eq!(call.update(&state), None);
        state.apply("CALL_DELETE", &json!({"channel_id": "20"}));
        assert_eq!(call.update(&state), Some(CallSound::UserLeave));
    }

    #[test]
    fn a_crowd_is_not_heard() {
        let crowd: HashSet<Snowflake> = (0..26).map(Snowflake).collect();
        let fewer: HashSet<Snowflake> = (0..25).map(Snowflake).collect();
        assert_eq!(came_or_went(&crowd, &fewer), None);
        assert_eq!(came_or_went(&fewer, &crowd), Some(true));
    }

    #[test]
    fn a_stream_paused_moved_or_made_again_loses_no_viewers_aloud() {
        let (mut state, _) = in_a_call(&[1, 2]);
        let key = "guild:5:10:1";
        let mut last: Option<Watched> = None;
        let mut hear = |state: &mut State, name: &str, mut data: Value| {
            data["stream_key"] = json!(key);
            state.apply(name, &data);
            let now = own_stream(state, key)?;
            let sound = watching_changed(last.as_ref(), &now);
            last = Some(now);
            sound
        };
        assert_eq!(hear(&mut state, "STREAM_CREATE", json!({"viewer_ids": [], "rtc_server_id": "9"})), None);
        // We count as a viewer of our own to Discord.
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"viewer_ids": ["1"]})), None);
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"viewer_ids": ["1", "2"]})), Some(CallSound::ViewerJoin));
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"paused": true})), None);
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"region": "x"})), None);
        // Lost with the gateway session and made again.
        assert_eq!(hear(&mut state, "STREAM_CREATE", json!({"viewer_ids": []})), None);
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"viewer_ids": ["2"]})), Some(CallSound::ViewerJoin));
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"viewer_ids": []})), Some(CallSound::ViewerLeave));
        // Someone else's stream is not ours to hear.
        state.apply("STREAM_CREATE", &json!({"stream_key": "guild:5:10:2", "viewer_ids": ["1"]}));
        assert_eq!(own_stream(&state, "guild:5:10:2"), None);
    }

    #[test]
    fn sound_files_are_found_in_the_bundle() {
        let mut clues = Clues::default();
        clues.read(BUNDLE);
        let files = clues.files();
        assert_eq!(files["message1"], "3ed22d14f3c30bc4.mp3");
        assert_eq!(files["mute"], "7d8709c9f90d5d1e.mp3");
        assert_eq!(files["call_ringing"], "aaaa1111bbbb2222.mp3");
        // A name whose module is in no script read so far.
        assert!(!files.contains_key("mention1"));
        assert!(clues.has_all(&["message1", "mute"]));
        assert!(!clues.has_all(&["message1", "mention1"]));
    }

    #[test]
    fn names_and_files_may_come_from_different_scripts() {
        let mut clues = Clues::default();
        clues.read(r#"{"./deafen.mp3":"12"}"#);
        assert!(clues.files().is_empty());
        clues.read(r#",12(e,t,n){"use strict";e.exports=n.p+"0123456789abcdef.mp3"}"#);
        assert_eq!(clues.files()["deafen"], "0123456789abcdef.mp3");
    }

    #[test]
    fn the_main_bundle_is_read_first() {
        let html = r#"<script defer src="/assets/123.aa.js"></script>
            <script defer src="/assets/web.f53eaa9877e51f2f.js"></script>
            <link href="/assets/x.css"><script src="/assets/9.bb.js"></script>"#;
        assert_eq!(
            script_urls(html),
            [
                "https://discord.com/assets/web.f53eaa9877e51f2f.js",
                "https://discord.com/assets/123.aa.js",
                "https://discord.com/assets/9.bb.js"
            ]
        );
    }

    #[test]
    fn mp3s_are_recognised() {
        assert!(looks_like_mp3(b"ID3\x04rest"));
        assert!(looks_like_mp3(&[0xFF, 0xFB, 0x90]));
        assert!(!looks_like_mp3(b"<!DOCTYPE html>"));
    }

    #[test]
    fn a_kind_switched_off_is_neither_heard_nor_fetched() {
        let wishes: Wishes = serde_json::from_value(json!({"streams": false, "pack": "winter"})).unwrap();
        assert!(wishes.wants(CallSound::Mute) && !wishes.wants(CallSound::ViewerJoin));
        let files = wishes.files(&[(6, 1)]);
        assert!(files.contains(&"winter_mute") && files.contains(&"mute") && !files.contains(&"stream_ended"));
        assert!(Wishes { on: false, ..wishes }.files(&[(12, 20)]).is_empty());
    }

    #[test]
    fn the_seasons_file_then_the_normal_one_then_a_tone() {
        let dir = std::env::temp_dir().join(format!("kc-call-sounds-{}", std::process::id()));
        let play = |manifest: Option<&Manifest>, day| file(&dir, manifest, CallSound::Mute, &Wishes::default(), day).unwrap();
        assert!(std::fs::read(play(None, (12, 20))).unwrap().starts_with(b"RIFF"));
        let files = [("mute", "aa.mp3"), ("winter_mute", "bb.mp3")].map(|(name, file)| (name.to_owned(), file.to_owned()));
        let manifest = Manifest { discovered: 0, files: files.into() };
        std::fs::create_dir_all(dir.join("discord")).unwrap();
        std::fs::write(dir.join("discord/aa.mp3"), b"ID3").unwrap();
        assert!(play(Some(&manifest), (12, 20)).ends_with("aa.mp3"));
        assert!(!complete(&dir, Some(&manifest), &["mute", "winter_mute"]));
        std::fs::write(dir.join("discord/bb.mp3"), b"ID3").unwrap();
        assert!(play(Some(&manifest), (12, 20)).ends_with("bb.mp3"));
        assert!(play(Some(&manifest), (6, 1)).ends_with("aa.mp3"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
