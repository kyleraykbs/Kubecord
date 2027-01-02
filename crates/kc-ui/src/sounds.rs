//! Interface sounds: notifications, joining and leaving, mute and deafen,
//! ringing, streams.
//!
//! The sounds are Discord's own, but they are not part of kubecord: on
//! first need they are downloaded from Discord's public web assets into
//! `~/.cache/kubecord/sounds/` (no token, no account data, just the files
//! every browser loads). Which file is which is not published, so
//! [`discover`] reads the web app's script bundles, where the build maps
//! each sound's name (`./message1.mp3`) to a webpack module that exports
//! its hashed file name (`n.p+"3ed22d14f3c30bc4.mp3"`). The result is kept
//! in `manifest.json`. Until the files are there, or if Discord changes
//! its bundles so the names cannot be found, a short tone made here plays
//! instead. Which pack's sound plays (the chosen one's, or the season's) is
//! decided by [`kc_app::sound_packs`]. A file dropped in `~/.config/kubecord/sounds/<event>.mp3`
//! (or `.ogg`, `.wav`, `.flac`, `.opus`) replaces any sound.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

use gtk::glib;
use kc_app::sound_packs::{self, MonthDay, SoundPack};
use kc_core::Snowflake;
use kc_media::sound::Sound;
use kc_state::{ChannelType, State};
use serde::{Deserialize, Serialize};

use crate::session::AccountId;
use crate::shell::AppState;

/// Every sound kubecord plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SoundEvent {
    Message,
    Mention,
    VoiceJoin,
    VoiceLeave,
    UserJoin,
    UserLeave,
    Mute,
    Unmute,
    Deafen,
    Undeafen,
    IncomingRing,
    OutgoingRing,
    StreamStart,
    StreamStop,
    ViewerJoin,
    ViewerLeave,
    Disconnected,
}

impl SoundEvent {
    pub(crate) const ALL: [SoundEvent; 17] = [
        Self::Message,
        Self::Mention,
        Self::VoiceJoin,
        Self::VoiceLeave,
        Self::UserJoin,
        Self::UserLeave,
        Self::Mute,
        Self::Unmute,
        Self::Deafen,
        Self::Undeafen,
        Self::IncomingRing,
        Self::OutgoingRing,
        Self::StreamStart,
        Self::StreamStop,
        Self::ViewerJoin,
        Self::ViewerLeave,
        Self::Disconnected,
    ];

    /// The name in settings and of an override file.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Mention => "mention",
            Self::VoiceJoin => "voice_join",
            Self::VoiceLeave => "voice_leave",
            Self::UserJoin => "user_join",
            Self::UserLeave => "user_leave",
            Self::Mute => "mute",
            Self::Unmute => "unmute",
            Self::Deafen => "deafen",
            Self::Undeafen => "undeafen",
            Self::IncomingRing => "incoming_ring",
            Self::OutgoingRing => "outgoing_ring",
            Self::StreamStart => "stream_start",
            Self::StreamStop => "stream_stop",
            Self::ViewerJoin => "viewer_join",
            Self::ViewerLeave => "viewer_leave",
            Self::Disconnected => "disconnected",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Message => "Message",
            Self::Mention => "Mention",
            Self::VoiceJoin => "You Join a Call",
            Self::VoiceLeave => "You Leave a Call",
            Self::UserJoin => "Someone Joins Your Call",
            Self::UserLeave => "Someone Leaves Your Call",
            Self::Mute => "Mute",
            Self::Unmute => "Unmute",
            Self::Deafen => "Deafen",
            Self::Undeafen => "Undeafen",
            Self::IncomingRing => "Incoming Call",
            Self::OutgoingRing => "Outgoing Call",
            Self::StreamStart => "You Go Live",
            Self::StreamStop => "Your Stream Ends",
            Self::ViewerJoin => "Someone Watches Your Stream",
            Self::ViewerLeave => "Someone Stops Watching",
            Self::Disconnected => "Call Disconnected",
        }
    }

    /// The default sound's name in Discord's web app.
    pub(crate) fn discord_name(self) -> &'static str {
        match self {
            Self::Message | Self::Mention => "message1",
            Self::VoiceJoin | Self::UserJoin => "user_join",
            Self::VoiceLeave | Self::Disconnected => "disconnect",
            Self::UserLeave => "user_leave",
            Self::Mute => "mute",
            Self::Unmute => "unmute",
            Self::Deafen => "deafen",
            Self::Undeafen => "undeafen",
            Self::IncomingRing => "call_ringing",
            Self::OutgoingRing => "call_calling",
            Self::StreamStart => "stream_started",
            Self::StreamStop => "stream_ended",
            Self::ViewerJoin => "stream_user_joined",
            Self::ViewerLeave => "stream_user_left",
        }
    }

    /// Plays over and over until stopped.
    pub(crate) fn loops(self) -> bool {
        matches!(self, Self::IncomingRing | Self::OutgoingRing)
    }

    /// The built-in stand-in: notes as `(Hz, ms)`, 0 Hz a rest.
    fn tone(self) -> &'static [(f32, u32)] {
        match self {
            Self::Message => &[(880.0, 90), (1320.0, 130)],
            Self::Mention => &[(988.0, 80), (1319.0, 80), (1760.0, 150)],
            Self::VoiceJoin => &[(523.0, 90), (784.0, 150)],
            Self::VoiceLeave => &[(784.0, 90), (523.0, 150)],
            Self::UserJoin => &[(659.0, 80), (988.0, 120)],
            Self::UserLeave => &[(988.0, 80), (659.0, 120)],
            Self::Mute => &[(440.0, 70), (330.0, 90)],
            Self::Unmute => &[(330.0, 70), (440.0, 90)],
            Self::Deafen => &[(392.0, 70), (262.0, 110)],
            Self::Undeafen => &[(262.0, 70), (392.0, 110)],
            Self::IncomingRing => &[(784.0, 180), (0.0, 60), (988.0, 180), (0.0, 1000)],
            Self::OutgoingRing => &[(440.0, 400), (0.0, 1400)],
            Self::StreamStart => &[(523.0, 70), (659.0, 70), (784.0, 130)],
            Self::StreamStop => &[(784.0, 70), (659.0, 70), (523.0, 130)],
            Self::ViewerJoin => &[(1047.0, 90)],
            Self::ViewerLeave => &[(784.0, 90)],
            Self::Disconnected => &[(330.0, 150), (220.0, 260)],
        }
    }
}

/// Where a sound comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// A file the user put in the config folder.
    Override(PathBuf),
    /// Discord's own, downloaded, from this pack.
    Discord(PathBuf, SoundPack),
    /// A tone made here.
    Builtin(PathBuf),
}

impl Source {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::Override(path) | Self::Discord(path, _) | Self::Builtin(path) => path,
        }
    }

    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Override(_) => "Your own file".to_owned(),
            Self::Discord(_, SoundPack::Classic) => "Discord's sound".to_owned(),
            Self::Discord(_, pack) => format!("Discord's {} sound", pack.title()),
            Self::Builtin(_) => "Built-in tone".to_owned(),
        }
    }
}

const OVERRIDE_EXTENSIONS: [&str; 5] = ["mp3", "ogg", "wav", "flac", "opus"];

/// `~/.config/kubecord/sounds`: files here replace the sounds.
pub(crate) fn override_dir() -> Option<PathBuf> {
    kc_core::paths::config_dir()
        .ok()
        .map(|dir| dir.join("sounds"))
}

/// `~/.cache/kubecord/sounds`: the downloaded sounds and the tones.
fn cache_dir() -> Option<PathBuf> {
    kc_core::paths::cache_dir()
        .ok()
        .map(|dir| dir.join("sounds"))
}

/// Which file Discord's web app uses for each sound name, as found by
/// [`discover`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Manifest {
    /// Seconds since 1970 when it was found.
    pub discovered: u64,
    /// Sound name (`message1`) → file name (`3ed22d14f3c30bc4.mp3`).
    pub files: BTreeMap<String, String>,
}

impl Manifest {
    fn load(dir: &Path) -> Option<Self> {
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

/// Picks the file for `event`: an override, else the first of Discord's
/// `choices` that is downloaded, else the built-in tone.
pub(crate) fn resolve(
    event: SoundEvent,
    overrides: Option<&Path>,
    cache: &Path,
    manifest: Option<&Manifest>,
    choices: &[(SoundPack, &'static str)],
) -> Source {
    if let Some(dir) = overrides {
        for extension in OVERRIDE_EXTENSIONS {
            let path = dir.join(format!("{}.{extension}", event.key()));
            if path.is_file() {
                return Source::Override(path);
            }
        }
    }
    for (pack, name) in choices {
        if let Some(path) = downloaded(cache, manifest, name) {
            return Source::Discord(path, *pack);
        }
    }
    Source::Builtin(cache.join("builtin").join(format!("{}.wav", event.key())))
}

// -- discovery ---------------------------------------------------------------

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
pub(crate) fn script_urls(html: &str) -> Vec<String> {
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
pub(crate) struct Clues {
    /// Sound name → module id.
    names: HashMap<String, String>,
    /// Module id → file name.
    files: HashMap<String, String>,
}

impl Clues {
    pub(crate) fn read(&mut self, script: &str) {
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
    pub(crate) fn files(&self) -> BTreeMap<String, String> {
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

/// The default sounds kubecord uses.
fn defaults() -> Vec<&'static str> {
    wanted(SoundPack::Classic, false, &[(1, 1)])
}

/// The files kubecord needs with these settings on these days.
fn wanted(pack: SoundPack, seasonal: bool, days: &[MonthDay]) -> Vec<&'static str> {
    let names = SoundEvent::ALL.iter().map(|event| event.discord_name());
    sound_packs::needed(names, pack, seasonal, days)
}

/// The local date `ahead` days from now.
fn day(ahead: i32) -> MonthDay {
    glib::DateTime::now_local()
        .and_then(|now| now.add_days(ahead))
        .map_or((1, 5), |date| (date.month() as u32, date.day_of_month() as u32))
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
async fn ensure(dir: PathBuf, wanted: Vec<&'static str>, rediscover: bool) -> Result<(Manifest, usize, Vec<String>), String> {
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

// -- playing -----------------------------------------------------------------

/// Discord's sounds: where they stand.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Download {
    /// Not looked at yet this run.
    #[default]
    NotYet,
    Working,
    /// This many of the wanted sounds are present.
    Ready { present: usize, wanted: usize },
    Failed(String),
}

impl Download {
    /// What the Sounds page says about Discord's sounds.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::NotYet => "Fetched from discord.com when needed.".to_owned(),
            Self::Working => "Getting the sounds from discord.com…".to_owned(),
            Self::Ready { present, wanted } if present == wanted => {
                format!("All {wanted} of the sounds you use are here.")
            }
            Self::Ready { present, wanted } => {
                format!("{present} of {wanted} found; the others play the default sound or a built-in tone.")
            }
            Self::Failed(why) => format!("Using built-in tones: {why}."),
        }
    }
}

/// Told of download changes; returns false when it is no longer needed.
pub(crate) type DownloadListener = Box<dyn Fn(&Download) -> bool>;

/// The sounds' running state.
#[derive(Default)]
pub(crate) struct Sounds {
    manifest: RefCell<Option<Manifest>>,
    pub(crate) download: RefCell<Download>,
    /// The files asked for so far this run.
    asked: RefCell<HashSet<&'static str>>,
    /// When to try again what could not be had, and the wait after that.
    retry: Cell<Option<(std::time::Instant, std::time::Duration)>>,
    /// Called when the download state changes (the Sounds page); a
    /// listener returns false once it is no longer needed.
    pub(crate) on_change: RefCell<Vec<DownloadListener>>,
    /// The incoming ring, for a call's channel.
    ring: RefCell<Option<(Snowflake, Sound)>>,
    /// The ring while we call someone.
    calling: RefCell<Option<(Snowflake, Sound)>>,
    /// Bumped per ring, so an old timeout does not stop a newer ring. One per
    /// direction ([0] incoming, [1] outgoing), so a ring in one direction
    /// does not defeat the other's auto-stop backstop.
    ring_serial: [Cell<u64>; 2],
    /// When our outgoing ring started.
    calling_since: Cell<Option<std::time::Instant>>,
    /// Whether that ring is for everyone in the conversation.
    pub(crate) calling_all: Cell<bool>,
    /// The call each account is in and the others in it.
    calls: RefCell<HashMap<AccountId, CallPeople>>,
    /// Who watches each of your streams.
    viewers: RefCell<HashMap<(AccountId, String), Watched>>,
}

/// The first wait before trying a failed download again; it doubles up to
/// [`RETRY_LONGEST`].
const RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(60);
const RETRY_LONGEST: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);
/// How often to look whether other sounds are needed (a season nears).
const READY_CHECK_SECS: u32 = 10 * 60;
/// How many days before a season its sounds are fetched.
const SEASON_AHEAD_DAYS: i32 = 7;

/// The longest a ring plays if nobody answers or hangs up.
const RING_LIMIT_SECS: u32 = 60;
/// How long Discord's word that nobody is rung is not taken, after we
/// start calling.
const RING_GRACE: std::time::Duration = std::time::Duration::from_secs(4);

impl AppState {
    /// The file to play for `event` now.
    pub(crate) fn sound_source(&self, event: SoundEvent) -> Option<Source> {
        let cache = cache_dir()?;
        if self.sounds.manifest.borrow().is_none() {
            *self.sounds.manifest.borrow_mut() = Manifest::load(&cache);
        }
        let choices = {
            let prefs = self.capture.borrow();
            sound_packs::choices(event.discord_name(), prefs.sound_pack, prefs.seasonal_sounds, day(0))
        };
        let manifest = self.sounds.manifest.borrow();
        Some(resolve(
            event,
            override_dir().as_deref(),
            &cache,
            manifest.as_ref(),
            &choices,
        ))
    }

    /// Plays `event` if sounds and that sound are switched on. Loops are
    /// returned for the caller to stop.
    pub(crate) fn play_sound(self: &Rc<Self>, event: SoundEvent) -> Option<Sound> {
        {
            let prefs = self.capture.borrow();
            if !prefs.sounds_enabled || prefs.sounds_off.iter().any(|key| key == event.key()) {
                return None;
            }
        }
        self.play_sound_anyway(event)
    }

    /// Plays `event` whatever the switches say (the preview buttons).
    pub(crate) fn play_sound_anyway(self: &Rc<Self>, event: SoundEvent) -> Option<Sound> {
        self.fetch_sounds(false);
        let source = self.sound_source(event)?;
        let path = source.path().to_path_buf();
        if let Source::Builtin(path) = &source
            && !path.is_file()
        {
            let wav = kc_media::sound::tone_wav(event.tone(), 0.6);
            let written = path
                .parent()
                .is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
                && std::fs::write(path, wav).is_ok();
            if !written {
                return None;
            }
        }
        let volume = f64::from(self.capture.borrow().sound_volume_of(event.key()));
        if dry_run() {
            eprintln!(
                "demo: sound {} from {} ({})",
                event.key(),
                source.describe(),
                path.display()
            );
            return None;
        }
        match kc_media::sound::play(&path, volume, event.loops()) {
            Ok(sound) => Some(sound),
            Err(error) => {
                tracing::warn!(%error, sound = event.key(), "could not play a sound");
                None
            }
        }
    }

    /// Fetches the sounds in use now, and from time to time looks whether
    /// others are needed, so a season's are here before it starts.
    pub(crate) fn keep_sounds_ready(self: &Rc<Self>) {
        let check = |app: &Rc<Self>| {
            if app.capture.borrow().sounds_enabled {
                app.fetch_sounds(false);
            }
        };
        check(self);
        let app = Rc::downgrade(self);
        glib::timeout_add_seconds_local(READY_CHECK_SECS, move || {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            check(&app);
            glib::ControlFlow::Continue
        });
    }

    /// The pack or the seasonal switch changed: fetches what is missing and
    /// has the Sounds page show it.
    pub(crate) fn sound_choice_changed(self: &Rc<Self>) {
        self.fetch_sounds(false);
        let state = self.sounds.download.borrow().clone();
        self.set_download(state);
    }

    /// Fetches the sounds the settings need in the background, each once per
    /// run (or again with `again`, the Refresh button); what failed is tried
    /// again later.
    pub(crate) fn fetch_sounds(self: &Rc<Self>, again: bool) {
        if *self.sounds.download.borrow() == Download::Working {
            return;
        }
        let wanted = {
            let prefs = self.capture.borrow();
            wanted(prefs.sound_pack, prefs.seasonal_sounds, &[day(0), day(SEASON_AHEAD_DAYS)])
        };
        let retry = self.sounds.retry.get();
        let due = retry.is_some_and(|(at, _)| at <= std::time::Instant::now());
        let new = wanted.iter().any(|name| !self.sounds.asked.borrow().contains(name));
        if !again && !due && !new {
            return;
        }
        let Some(dir) = cache_dir() else {
            return;
        };
        if dry_run() || std::env::var_os("KUBECORD_NO_SOUND_DOWNLOAD").is_some() {
            self.set_download(Download::Failed("downloads are switched off".to_owned()));
            return;
        }
        self.sounds.asked.borrow_mut().extend(&wanted);
        self.set_download(Download::Working);
        let count = wanted.len();
        self.spawn(ensure(dir, wanted, again), move |app, result| {
            let failed = !matches!(&result, Ok((_, present, _)) if *present == count);
            app.sounds.retry.set(failed.then(|| {
                let wait = retry.map_or(RETRY_FIRST, |(_, wait)| (wait * 2).min(RETRY_LONGEST));
                (std::time::Instant::now() + wait, wait)
            }));
            match result {
                Ok((manifest, present, problems)) => {
                    if !problems.is_empty() {
                        tracing::warn!(?problems, "some of Discord's sounds are missing");
                    }
                    tracing::info!(present, "Discord's sounds ready");
                    *app.sounds.manifest.borrow_mut() = Some(manifest);
                    app.set_download(Download::Ready { present, wanted: count });
                }
                Err(error) => {
                    tracing::warn!(%error, "could not get Discord's sounds; using built-in tones");
                    app.set_download(Download::Failed(error));
                }
            }
            // The settings may have changed meanwhile.
            app.fetch_sounds(false);
        });
    }

    /// Plays a pack's sample, downloading it first if need be. `done` hears
    /// whether it could be had.
    pub(crate) fn play_pack_sample(self: &Rc<Self>, pack: SoundPack, done: impl FnOnce(bool) + 'static) {
        let Some(dir) = cache_dir() else {
            return done(false);
        };
        let name = pack.sample();
        if dry_run() {
            eprintln!("demo: sample {name}");
            return done(true);
        }
        let have = downloaded(&dir, self.sounds.manifest.borrow().as_ref(), name);
        if let Some(path) = have {
            return done(self.play_sample(&path));
        }
        // `done` holds widgets, so it waits here and not in the task.
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let found = ensure(dir.clone(), vec![name], false).await;
            let path = found.ok().and_then(|(manifest, ..)| downloaded(&dir, Some(&manifest), name));
            let _ = tx.send(path);
        });
        let app = self.clone();
        glib::spawn_future_local(async move {
            let path = rx.await.ok().flatten();
            done(path.is_some_and(|path| app.play_sample(&path)));
        });
    }

    fn play_sample(&self, path: &Path) -> bool {
        let volume = f64::from(self.capture.borrow().sound_volume);
        kc_media::sound::play(path, volume, false).is_ok()
    }

    fn set_download(&self, state: Download) {
        *self.sounds.download.borrow_mut() = state.clone();
        self.sounds
            .on_change
            .borrow_mut()
            .retain(|listener| listener(&state));
    }

    /// The sound for a message that notifies.
    pub(crate) fn notification_sound(self: &Rc<Self>, mention: bool) {
        self.play_sound(if mention {
            SoundEvent::Mention
        } else {
            SoundEvent::Message
        });
    }

    /// Starts the incoming ring for `channel_id` (stopped by
    /// [`AppState::stop_ring`], or after a minute).
    pub(crate) fn start_ring(self: &Rc<Self>, channel_id: Snowflake, outgoing: bool) {
        let slot = if outgoing {
            &self.sounds.calling
        } else {
            &self.sounds.ring
        };
        if slot
            .borrow()
            .as_ref()
            .is_some_and(|(ringing, _)| *ringing == channel_id)
        {
            return;
        }
        self.stop_ring(outgoing);
        let event = if outgoing {
            SoundEvent::OutgoingRing
        } else {
            SoundEvent::IncomingRing
        };
        let Some(sound) = self.play_sound(event) else {
            return;
        };
        *slot.borrow_mut() = Some((channel_id, sound));
        if outgoing {
            self.sounds
                .calling_since
                .set(Some(std::time::Instant::now()));
        }
        let serial = self.sounds.ring_serial[outgoing as usize].get() + 1;
        self.sounds.ring_serial[outgoing as usize].set(serial);
        let app = Rc::downgrade(self);
        glib::timeout_add_seconds_local_once(RING_LIMIT_SECS, move || {
            if let Some(app) = app.upgrade()
                && app.sounds.ring_serial[outgoing as usize].get() == serial
            {
                app.stop_ring(outgoing);
                app.refresh_voice_view();
            }
        });
    }

    /// Whether the incoming ring is playing.
    pub(crate) fn is_ringing(&self) -> bool {
        self.sounds.ring.borrow().is_some()
    }

    pub(crate) fn stop_ring(&self, outgoing: bool) {
        let slot = if outgoing {
            &self.sounds.calling
        } else {
            &self.sounds.ring
        };
        if let Some((_, sound)) = slot.borrow_mut().take() {
            sound.stop();
        }
    }

    /// Discord says nobody is rung in our call any more. The first
    /// moments are ignored: the call is created before we ask Discord to
    /// ring the others, and its first update may list nobody.
    pub(crate) fn call_stopped_ringing(&self) {
        let started = self.sounds.calling_since.get();
        if started.is_some_and(|started| started.elapsed() > RING_GRACE) {
            self.stop_ring(true);
        }
    }

    /// The channel we are ringing others in, if any.
    pub(crate) fn calling_channel(&self) -> Option<Snowflake> {
        self.sounds
            .calling
            .borrow()
            .as_ref()
            .map(|(channel, _)| *channel)
    }
}

/// What the Seasonal Sounds switch says: which season is on now, and when
/// they are. Under 110 characters, or the page cuts it short.
pub(crate) fn season_text() -> String {
    let now = sound_packs::Season::on(day(0)).map_or("none", |season| season.pack().title());
    format!(
        "On now: {now}. Used instead of the pack's: Halloween in October, Winter from December 14 to January 4."
    )
}

/// Demo runs print the sounds instead of playing them, and download
/// nothing.
fn dry_run() -> bool {
    // One demo looks whether it rings, played to nowhere.
    let listens = std::env::var_os("KUBECORD_TEST_SILENT").is_some();
    std::env::var_os("KUBECORD_DEMO").is_some_and(|demo| !listens || demo != "call-elsewhere")
}

/// Who arrived and who went, between two looks at a group of people.
pub(crate) fn arrivals(before: &HashSet<Snowflake>, after: &HashSet<Snowflake>) -> (usize, usize) {
    (
        after.difference(before).count(),
        before.difference(after).count(),
    )
}

/// In a bigger crowd than this, people coming and going make no sound (as
/// on Discord).
const CROWD: usize = 25;

/// Whether somebody came (`true`) or went (`false`) audibly.
fn came_or_went(before: &HashSet<Snowflake>, after: &HashSet<Snowflake>) -> Option<bool> {
    let (joined, left) = arrivals(before, after);
    (before.len() <= CROWD && joined + left > 0).then_some(joined > 0)
}

/// The people (other than you) in a call, and which of Discord's tellings
/// of it they are from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CallPeople {
    guild_id: Option<Snowflake>,
    channel_id: Snowflake,
    snapshot: (u64, u64),
    people: HashSet<Snowflake>,
}

impl CallPeople {
    fn look(state: &State, guild_id: Option<Snowflake>, channel_id: Snowflake) -> Self {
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
    fn update(&mut self, state: &State) -> Option<SoundEvent> {
        let now = Self::look(state, self.guild_id, self.channel_id);
        let before = std::mem::replace(self, now);
        let stage = state.channels.get(&self.channel_id).is_some_and(|channel| channel.kind == ChannelType::GuildStageVoice);
        if before.snapshot != self.snapshot || stage {
            return None;
        }
        came_or_went(&before.people, &self.people)
            .map(|came| if came { SoundEvent::UserJoin } else { SoundEvent::UserLeave })
    }
}

/// Who watches one of your streams.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Watched {
    /// Which stream of this key: one made again starts with nobody.
    opened: u64,
    viewers: HashSet<Snowflake>,
}

/// The sound for a change of who watches a stream of yours.
fn watching_changed(before: Option<&Watched>, now: &Watched) -> Option<SoundEvent> {
    let before = before.filter(|before| before.opened == now.opened)?;
    came_or_went(&before.viewers, &now.viewers)
        .map(|came| if came { SoundEvent::ViewerJoin } else { SoundEvent::ViewerLeave })
}

/// The account's stream `key` as it is now, if it is its own and goes on.
fn own_stream(state: &State, key: &str) -> Option<Watched> {
    let me = state.my_id()?;
    let stream = state.streams.get(key).filter(|_| key.rsplit(':').next() == Some(me.to_string().as_str()))?;
    Some(Watched {
        opened: stream.opened,
        viewers: stream.viewer_ids.iter().copied().filter(|user| *user != me).collect(),
    })
}

impl AppState {
    /// You joined `channel_id` (or were moved there): its people are
    /// known from now on, without a sound each.
    pub(crate) fn sounds_call_joined(
        self: &Rc<Self>,
        account: AccountId,
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
        fresh: bool,
    ) {
        if fresh {
            self.play_sound(SoundEvent::VoiceJoin);
        }
        if let Some(store) = self.store_of(account) {
            let call = store.read(|state| CallPeople::look(state, guild_id, channel_id));
            self.sounds.calls.borrow_mut().insert(account, call);
        }
    }

    pub(crate) fn sounds_call_left(self: &Rc<Self>, account: AccountId, lost: bool) {
        let call = self.sounds.calls.borrow_mut().remove(&account);
        // Another account's call may be the one that rings.
        let ringing = self.calling_channel();
        if call.is_none_or(|call| ringing == Some(call.channel_id)) {
            self.stop_ring(true);
        }
        self.play_sound(if lost {
            SoundEvent::Disconnected
        } else {
            SoundEvent::VoiceLeave
        });
    }

    /// Voice states changed: someone may have joined or left your call.
    pub(crate) fn sounds_voice_changed(self: &Rc<Self>, account: AccountId) {
        let Some(store) = self.store_of(account) else {
            return;
        };
        let (sound, answered) = {
            let mut calls = self.sounds.calls.borrow_mut();
            let Some(call) = calls.get_mut(&account) else {
                return;
            };
            let sound = store.read(|state| call.update(state));
            (sound, (!call.people.is_empty()).then_some(call.channel_id))
        };
        // Someone answered: stop ringing them.
        if answered.is_some() && self.calling_channel() == answered {
            self.stop_ring(true);
        }
        if let Some(sound) = sound {
            self.play_sound(sound);
        }
    }

    /// A stream's state changed: for your own, someone may have started or
    /// stopped watching.
    pub(crate) fn sounds_stream_changed(self: &Rc<Self>, account: AccountId, key: &str) {
        let Some(store) = self.store_of(account) else {
            return;
        };
        let now = store.read(|state| own_stream(state, key));
        let slot = (account, key.to_owned());
        let sound = {
            let mut viewers = self.sounds.viewers.borrow_mut();
            let before = viewers.remove(&slot);
            // None: not yours, or it ended.
            now.and_then(|now| {
                let sound = watching_changed(before.as_ref(), &now);
                viewers.insert(slot, now);
                sound
            })
        };
        if let Some(sound) = sound {
            self.play_sound(sound);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// Against the real discord.com (public files, no account): run with
    /// `cargo test -p kc-ui discord_sounds -- --ignored`.
    #[test]
    #[ignore = "downloads from discord.com"]
    fn discord_sounds_are_found_and_downloaded() {
        let dir =
            std::env::temp_dir().join(format!("kubecord-discord-sounds-{}", std::process::id()));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        // Every pack's sounds.
        let mut all: Vec<&str> = SoundPack::ALL.iter().flat_map(|pack| wanted(*pack, false, &[(1, 1)])).collect();
        all.sort_unstable();
        all.dedup();
        let (manifest, present, problems) = runtime.block_on(ensure(dir.clone(), all.clone(), true)).unwrap();
        eprintln!(
            "found {} names; {present} wanted present; problems {problems:?}",
            manifest.files.len()
        );
        assert_eq!(present, all.len(), "{problems:?}");
        // They decode and play (into a fakesink, not the speakers).
        gstreamer::init().unwrap();
        for name in &all {
            let file = &manifest.files[*name];
            let bytes = std::fs::read(dir.join("discord").join(file)).unwrap();
            assert!(looks_like_mp3(&bytes), "{name}");
            let sink = gstreamer::ElementFactory::make("fakesink")
                .property("sync", false)
                .build()
                .unwrap();
            let sound = kc_media::sound::play_on(&dir.join("discord").join(file), 0.5, false, sink).unwrap();
            let started = std::time::Instant::now();
            while !sound.finished() && started.elapsed() < std::time::Duration::from_secs(120) {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(sound.played(), "{name}");
        }
        // A second run downloads nothing new and keeps the manifest.
        let again = runtime.block_on(ensure(dir.clone(), all, false)).unwrap();
        assert_eq!(again.0.files, manifest.files);
        let _ = std::fs::remove_dir_all(dir);
    }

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
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(3, Some(10))), Some(SoundEvent::UserJoin));
        // Muting, or the same state told again.
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(3, Some(10))), None);
        // Someone in another channel comes and goes.
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(4, Some(11))), None);
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(4, None)), None);
        // Our own state goes with the old session.
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(1, None)), None);
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(1, Some(10))), None);
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(3, None)), Some(SoundEvent::UserLeave));
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(3, None)), None);
        assert_eq!(hear(&mut state, "VOICE_STATE_UPDATE", voice(2, Some(11))), Some(SoundEvent::UserLeave));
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
        assert_eq!(call.update(&state), Some(SoundEvent::UserLeave));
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
        assert_eq!(call.update(&state), Some(SoundEvent::UserLeave));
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
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"viewer_ids": ["1", "2"]})), Some(SoundEvent::ViewerJoin));
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"paused": true})), None);
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"region": "x"})), None);
        // Lost with the gateway session and made again.
        assert_eq!(hear(&mut state, "STREAM_CREATE", json!({"viewer_ids": []})), None);
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"viewer_ids": ["2"]})), Some(SoundEvent::ViewerJoin));
        assert_eq!(hear(&mut state, "STREAM_UPDATE", json!({"viewer_ids": []})), Some(SoundEvent::ViewerLeave));
        // Someone else's stream is not ours to hear.
        state.apply("STREAM_CREATE", &json!({"stream_key": "guild:5:10:2", "viewer_ids": ["1"]}));
        assert_eq!(own_stream(&state, "guild:5:10:2"), None);
    }

    #[test]
    fn arrivals_count_both_ways() {
        let before: HashSet<Snowflake> = [Snowflake(1), Snowflake(2)].into();
        let after: HashSet<Snowflake> = [Snowflake(2), Snowflake(3), Snowflake(4)].into();
        assert_eq!(arrivals(&before, &after), (2, 1));
        assert_eq!(arrivals(&after, &after), (0, 0));
    }

    #[test]
    fn every_event_has_a_distinct_key_and_a_tone() {
        let mut keys: Vec<&str> = SoundEvent::ALL.iter().map(|event| event.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), SoundEvent::ALL.len());
        for event in SoundEvent::ALL {
            assert!(!event.tone().is_empty());
            assert!(!event.title().is_empty());
        }
        assert!(SoundEvent::IncomingRing.loops() && !SoundEvent::Message.loops());
    }

    /// Shaped like the web app's main bundle (2026-11): the context map of
    /// sound names to module ids, and the modules exporting the files.
    const BUNDLE: &str = r#"var a={"./mention1.mp3":"369135","./message1.mp3":"31742","./mute.mp3":645951,"./call_ringing.mp3":"159944"};
        ,31742(e,t,n){"use strict";e.exports=n.p+"3ed22d14f3c30bc4.mp3"},87636(e,t,n){"use strict";e.exports=n.p+"00b48ea9fc787786.mp3"}
        ,645951:function(e,t,n){e.exports=n.p+"7d8709c9f90d5d1e.mp3"},159944:(e,t,n)=>{"use strict";e.exports=n.p+"aaaa1111bbbb2222.mp3"}"#;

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
    fn overrides_then_discord_then_the_tone() {
        let root = std::env::temp_dir().join(format!("kubecord-sounds-{}", std::process::id()));
        let overrides = root.join("config");
        let cache = root.join("cache");
        std::fs::create_dir_all(cache.join("discord")).unwrap();
        std::fs::create_dir_all(&overrides).unwrap();
        let manifest = Manifest {
            discovered: 1,
            files: BTreeMap::from([("mute".to_owned(), "abc.mp3".to_owned()), ("winter_mute".to_owned(), "def.mp3".to_owned())]),
        };
        let mute = sound_packs::choices("mute", SoundPack::Classic, true, (12, 25));
        // Named but not downloaded: the tone.
        assert_eq!(
            resolve(SoundEvent::Mute, Some(&overrides), &cache, Some(&manifest), &mute),
            Source::Builtin(cache.join("builtin/mute.wav"))
        );
        std::fs::write(cache.join("discord/abc.mp3"), b"ID3").unwrap();
        assert_eq!(
            resolve(SoundEvent::Mute, Some(&overrides), &cache, Some(&manifest), &mute),
            // The season's is not here, so the default plays.
            Source::Discord(cache.join("discord/abc.mp3"), SoundPack::Classic)
        );
        std::fs::write(cache.join("discord/def.mp3"), b"ID3").unwrap();
        assert_eq!(
            resolve(SoundEvent::Mute, Some(&overrides), &cache, Some(&manifest), &mute),
            Source::Discord(cache.join("discord/def.mp3"), SoundPack::Winter)
        );
        std::fs::write(overrides.join("mute.ogg"), b"x").unwrap();
        assert_eq!(
            resolve(SoundEvent::Mute, Some(&overrides), &cache, Some(&manifest), &mute),
            Source::Override(overrides.join("mute.ogg"))
        );
        // Another event is untouched by that override.
        assert!(matches!(
            resolve(
                SoundEvent::Unmute,
                Some(&overrides),
                &cache,
                Some(&manifest),
                &[(SoundPack::Classic, "unmute")]
            ),
            Source::Builtin(_)
        ));
        let saved = root.join("saved");
        manifest.save(&saved).unwrap();
        assert_eq!(Manifest::load(&saved), Some(manifest));
        let _ = std::fs::remove_dir_all(root);
    }
}
