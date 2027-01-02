//! Persisted capture-quality preferences.

use crate::number::Number;
use kc_core::paths::{config_dir, ensure_dir};
use kc_media::video::{CameraFormat, EncoderPreference, VideoSettings};
use serde::{Deserialize, Serialize};

pub const RESOLUTIONS: [(u32, u32, &str); 4] = [
    (1920, 1080, "1920 × 1080"),
    (1280, 720, "1280 × 720"),
    (960, 540, "960 × 540"),
    (640, 360, "640 × 360"),
];

/// A framerate, and the lowest and highest of an automatic one.
pub const FRAMERATE: Number = Number::new(5.0, 60.0, 5.0, "fps");

/// A bitrate, or the highest an automatic one may go up to.
pub const BITRATE: Number = Number::new(500.0, 50_000.0, 500.0, "kbps").or("Automatic", 2500.0);
/// The lowest an automatic bitrate may go down to.
pub const BITRATE_FLOOR: Number = Number::new(100.0, 20_000.0, 100.0, "kbps").or("Automatic", 1000.0);

/// How far one person's volume can be turned up, as a multiple of normal.
pub const VOLUME_BOOST: Number = Number::new(1.0, 10.0, 1.0, "×");
pub const USUAL_BOOST: f64 = 3.0;

/// The longest a stream goes without a keyframe, in seconds.
pub const KEYFRAME_GAP: Number = Number::new(1.0, 60.0, 1.0, "s").or("Off", 5.0);

pub const DROP_AFTER: Number = Number::new(10.0, 5000.0, 50.0, "ms").or("Never", 250.0);

/// These are kept in ms and shown in seconds.
pub const RETRANSMIT_WINDOW: Number = Number::new(0.1, 10.0, 0.5, "s").or("Off", 2.0);
pub const STREAM_DELAY: Number = Number::new(0.1, 3.0, 0.5, "s").or("None", 0.5);

/// Which of Discord's dark themes its colors come from (Discord's own names).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscordDarkTheme {
    /// The lighter grey.
    Ash,
    /// Discord's default dark theme.
    #[default]
    Dark,
    /// Pure black.
    Onyx,
}

/// When messages in the open channel stay quiet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenChannelQuiet {
    /// While Kubecord is the focused window (as Discord does).
    #[default]
    WhileFocused,
    /// Whenever it is the open channel, even with Kubecord in the background.
    Always,
    /// Never: the open channel notifies like any other.
    Never,
}

/// The choices, in the order the Notifications page lists them.
pub const OPEN_CHANNEL_QUIET: [(OpenChannelQuiet, &str); 3] = [
    (OpenChannelQuiet::WhileFocused, "While Kubecord Is Focused"),
    (OpenChannelQuiet::Always, "Always"),
    (OpenChannelQuiet::Never, "Never"),
];

/// Whether the compositor is asked to draw its border as a border. Some paint
/// it as a solid rectangle behind windows that decorate themselves, which
/// shows through a transparent one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BorderFix {
    /// While the window is transparent, on compositors known to do that.
    #[default]
    Auto,
    On,
    Off,
}

pub const BORDER_FIX: [(BorderFix, &str); 3] =
    [(BorderFix::Auto, "Automatic"), (BorderFix::On, "On"), (BorderFix::Off, "Off")];

impl BorderFix {
    /// Whether to ask, on `desktop` (`XDG_CURRENT_DESKTOP`); `socket` is
    /// whether niri or Tethum left theirs, for sessions that say no name.
    /// Never by itself elsewhere: KWin and sway would add a title bar.
    pub fn wanted(self, transparent: bool, desktop: Option<&str>, socket: bool) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Auto => {
                transparent
                    && desktop.filter(|names| !names.is_empty()).map_or(socket, |names| {
                        names.split(':').any(|name| ["niri", "tethum"].iter().any(|known| name.eq_ignore_ascii_case(known)))
                    })
            }
        }
    }
}

/// Least time between keyframes sent because packets were lost.
pub const LOSS_KEYFRAME_SPACING: Number = Number::new(0.25, 10.0, 0.5, "s");

/// Sound collected before someone's speech starts playing.
pub const PLAYBACK_BUFFER: Number = Number::new(20.0, 200.0, 10.0, "ms");
/// The most sound that may wait before playback skips ahead.
pub const PLAYBACK_MAX: Number = Number::new(200.0, 1000.0, 50.0, "ms");
/// The microphone's bitrate; none: the voice channel's own.
pub const SEND_BITRATE: Number = Number::new(8.0, 384.0, 8.0, "kbps").or("Channel's", 64.0);
/// Loss the microphone's encoder plans for; none: no recovery data.
pub const SEND_LOSS: Number = Number::new(1.0, 100.0, 5.0, "%").or("Off", 10.0);
/// How long playback waits for a late packet; none: it doesn't.
pub const LATE_SOUND_WAIT: Number = Number::new(10.0, 200.0, 10.0, "ms").or("Off", 40.0);
/// How long playback must be steady before extra delay is shed (kept in ms).
pub const PLAYBACK_SETTLE: Number = Number::new(0.5, 60.0, 1.0, "s").or("Never", 2.0);

/// `ms` in seconds, and back.
pub fn seconds(ms: u32) -> f64 {
    f64::from(ms) / 1000.0
}

pub fn milliseconds(seconds: Option<f64>) -> u32 {
    (seconds.unwrap_or(0.0) * 1000.0).round() as u32
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CapturePreferences {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Let the framerate follow the network instead of holding `fps`:
    /// between `fps_auto_min` and `fps_auto_max`.
    pub fps_auto: bool,
    pub fps_auto_min: u32,
    pub fps_auto_max: u32,
    /// From before the range was just a lowest and a highest: read, and
    /// folded into those by `normalize`.
    pub fps_auto_target: Option<u32>,
    /// `None` means automatic: the bitrate follows the network.
    pub bitrate_kbps: Option<u32>,
    /// The range an automatic bitrate moves in, in kbit/s. `None` leaves
    /// that end to kubecord: the top from resolution and framerate, the
    /// bottom at three tenths of the top.
    pub auto_bitrate_min: Option<u32>,
    pub auto_bitrate_max: Option<u32>,
    /// Read and folded away like `fps_auto_target`.
    pub auto_bitrate_target: Option<u32>,
    /// With both automatic, which is kept longest when the connection
    /// struggles: 0 balanced, 1 bitrate, 2 framerate.
    pub adapt_priority: u32,
    /// Seconds between scheduled Go Live keyframes: folded into
    /// `keyframe_gap_secs`, which does the same without sending one that
    /// is not needed.
    /// Stored under a new name so the old two-second default, which made
    /// viewers hitch, does not carry over.
    #[serde(rename = "stream_keyframe_secs")]
    pub keyframe_secs: u32,
    /// Drop a frame when it has waited this long beyond the configured delay.
    /// Zero disables dropping.
    pub drop_frames_after_ms: u32,
    /// Drop old frames in the capture queue instead of accumulating latency.
    pub leaky_queue: bool,
    /// How long sent packets are kept to repair a network dropout by
    /// retransmission. Zero disables retransmission.
    pub retransmit_ms: u32,
    /// Fixed Go Live buffering delay in milliseconds. Saved under a new
    /// name since 2026-11-19 so the old default of one second, which also
    /// delayed every recovery from loss by a second, does not carry over.
    #[serde(rename = "go_live_delay_ms")]
    pub stream_delay_ms: u64,
    /// Send every video packet a second time, 20 ms later.
    pub send_twice: bool,
    /// Force the software x264 encoder instead of trying the graphics card first.
    pub cpu_encoder: bool,
    /// Windows builds before the card's encoders were tried saved
    /// `cpu_encoder` as on, which nobody had chosen; it was switched off once.
    #[serde(default)]
    pub cpu_encoder_was_reset: bool,
    /// Microphone device node name; empty for the system default.
    pub input_device: String,
    /// Output (speaker/headphone) device node name; empty for the default.
    pub output_device: String,
    /// Microphone volume, 0.0 to 2.0.
    pub input_volume: f32,
    /// Speaker volume, 0.0 to 2.0.
    pub output_volume: f32,
    /// Name of the camera the camera button uses; empty to ask each time.
    pub camera: String,
    /// What the screen-share picker offers: 0 screens and windows, 1
    /// screens, 2 windows.
    pub share_source: u32,
    /// Where a stream's sound comes from: 0 none, 1 everything playing
    /// (except kubecord), 2 one program, 3 a node for a patchbay.
    pub share_audio: u32,
    /// The program shared when `share_audio` is 2, by its
    /// [`kc_media::share_audio::AudioApp::key`], and the name it showed.
    pub share_audio_app: Option<String>,
    pub share_audio_app_name: Option<String>,
    /// Boost on the user's own outgoing shared-stream sound (what viewers
    /// hear), as a linear multiplier; `1.0` leaves it unchanged. Does not
    /// touch the user's own output/monitor volume. The struct's `serde(default)`
    /// fills it with `1.0` (from [`Default`]) for settings files written
    /// before this existed.
    pub stream_audio_gain: f32,
    /// Width of the channel sidebar in pixels.
    pub sidebar_width: i32,
    /// Start the camera preview as soon as the camera popup opens.
    pub always_preview: bool,
    /// Our Go Live's preview (what people see hovering it) is the picture
    /// chosen in Settings rather than a still of the stream.
    pub custom_stream_preview: bool,
    /// Keep the server list sorted by how often each server is used, pinned
    /// servers first (Settings → Server List).
    pub auto_sort_servers: bool,
    /// How loud soundboard sounds play here (1.0 = as sent), before each
    /// person's own soundboard volume.
    pub soundboard_volume: f32,
    /// Microphone bitrate in kbps; 0 follows the voice channel's.
    pub send_bitrate_kbps: u32,
    /// Loss the microphone's encoder plans for (recovery data), percent.
    pub send_loss_percent: u32,
    /// The microphone goes out as one channel, not left and right.
    pub mono_microphone: bool,
    /// Interface motion (menus popping in, page changes, effects). The
    /// system's reduce-motion setting wins when it asks for none.
    pub animations: bool,
    /// How fast it is: one of [`crate::motion::MOTION_SPEEDS`].
    pub motion_speed: crate::motion::MotionSpeed,
    /// How much what is dragged swings from the pointer: one of
    /// [`crate::motion::DRAG_WOBBLES`].
    pub drag_wobble: crate::motion::DragWobble,
    /// Buttons give under the pointer and spring back.
    pub button_motion: bool,
    /// People joining a call, reactions and new messages move in.
    pub arrival_motion: bool,
    /// A mouse wheel's steps glide rather than jump (only with motion on).
    pub smooth_scrolling: bool,
    /// How many times as fast as a browser's middle-click scrolling gets.
    pub middle_click_speed: f64,
    /// Show Discord's captchas in kubecord instead of sending the user to
    /// the browser.
    pub captcha_in_app: bool,
    /// Windows: the graphics card draws the window, from the next start on.
    pub draw_on_card: bool,
    /// Ask before, and stop, the actions Discord's spam filter watches
    /// (new DMs, friend requests, server joins) past a safe pace. On by
    /// default; see `safety.rs`.
    pub safety_limits: bool,
    /// Tell Discord when you are typing, so others see it.
    pub send_typing: bool,
    /// Show as Idle after `idle_minutes` away from the app, as Discord's
    /// own clients do (only from Online). Off by default.
    pub auto_idle: bool,
    /// How long away before showing as Idle (Discord's clients: 10).
    pub idle_minutes: u32,

    // Features (Settings → Features), each on or off with its options.
    /// A link to a Discord message shows a preview of that message.
    pub message_link_embeds: bool,
    /// Pointing at a reaction lists who reacted.
    pub who_reacted: bool,
    /// Also show the reactors' faces beside each reaction (fetches each
    /// shown message's reactors, which the website does only on hover).
    pub who_reacted_inline: bool,
    /// Remove tracking parameters (utm_…, si=, fbclid, …) from links you send.
    pub strip_tracking: bool,
    /// "View Raw" in message, channel, server and user menus.
    pub view_raw: bool,
    /// List channels you cannot open, locked, with what is known of them.
    pub show_hidden_channels: bool,
    /// Pin DMs to the top of the DM list (pins are kept per account).
    pub pin_dms: bool,
    /// A button to mark every server read.
    pub read_all_button: bool,
    /// "Permissions" in member, role and channel menus.
    pub permissions_viewer: bool,
    /// Group DMs you share, on profiles.
    pub mutual_group_dms: bool,
    /// Tell you when a friend, group DM or server drops you.
    pub relationship_notifier: bool,
    pub notify_friend_removed: bool,
    pub notify_group_removed: bool,
    pub notify_server_removed: bool,
    /// Apply chosen notification settings to servers you join.
    pub new_server_settings: bool,
    pub new_server_mute: bool,
    pub new_server_suppress_everyone: bool,
    pub new_server_suppress_roles: bool,
    pub new_server_hide_muted_channels: bool,
    pub new_server_mute_events: bool,
    pub new_server_mobile_push: bool,
    /// Say which settings were applied, in a dialog, after joining.
    pub new_server_popup: bool,
    /// The captions of favourite GIFs are not read until this is off again.
    pub gif_captions_paused: bool,
    /// They are read many at once, on every core.
    pub gif_captions_fast: bool,
    /// Alert when a device you have not seen logs in to the account.
    pub new_device_alerts: bool,
    /// Open pictures, videos and GIFs over the window (dimmed behind),
    /// rather than in a window of their own.
    pub media_in_window: bool,
    /// A website's video goes on in a corner of the window when its chat is
    /// left.
    pub mini_player: bool,
    /// The volume videos start at (0 to 1): the one last chosen.
    pub video_volume: f64,
    /// How much of a DM's height its call takes above the chat (0 to 1),
    /// if chosen: with only faces in it, and with something to watch.
    pub call_share_faces: Option<f64>,
    pub call_share_watching: Option<f64>,
    /// Camera capture format: 0 automatic, 1 MJPEG, 2 raw.
    pub camera_format: u32,
    /// Show your own camera and stream in the call.
    pub self_preview: bool,
    /// Least time between keyframes sent because packets were lost.
    pub loss_keyframe_ms: u32,
    /// Send a keyframe when none has gone out for this many seconds (0:
    /// only when asked or on loss). Saved under a new name since
    /// 2026-11-19 so the old default of 5 s, whose keyframes showed as a
    /// pulse of compression artifacts, does not carry over.
    #[serde(rename = "full_frame_gap_secs")]
    pub keyframe_gap_secs: u32,
    /// The most one person's volume can be turned up, as a multiple of
    /// normal (the top of the User Volume slider).
    pub volume_boost_cap: f64,
    /// Look for newer versions (see [`crate::updates`]).
    pub check_updates: bool,
    /// Write the log file (see [`crate::logging`]).
    pub log_to_file: bool,
    /// Also log every media and voice event; far larger.
    pub log_detailed: bool,
    /// Log performance diagnostics (main-thread stalls and sidebar rebuild
    /// timings), to investigate a hitch. Off by default.
    #[serde(default)]
    pub log_diagnostics: bool,
    /// Show times on a 24-hour clock (`17:58`) instead of `5:58 PM`.
    #[serde(rename = "use_24_hour_time")]
    pub use_24_hour: bool,
    /// Free memory by unloading messages far from where you are reading (they
    /// reload when you scroll back). Off keeps every message you scroll into
    /// view. On by default.
    #[serde(default = "default_true")]
    pub unload_distant_messages: bool,
    /// Keep GIFs animating even when the window is not focused. Off by default
    /// (GIFs pause when unfocused, to save work).
    #[serde(default)]
    pub animate_gifs_unfocused: bool,
    /// Use the system's libadwaita colors (and its light/dark preference).
    /// On by default; off uses Discord's own palette, in `dark_scheme`.
    pub follow_system_scheme: bool,
    /// Discord's dark (true) or light theme, when not following the system.
    pub dark_scheme: bool,
    /// Which of Discord's dark themes, while `dark_scheme` is on.
    pub discord_dark_theme: DiscordDarkTheme,
    /// Discord's colors from before its 2025 redesign, in place of today's.
    pub classic_discord_colors: bool,
    /// People's and servers' pictures as squares with rounded corners.
    pub square_icons: bool,
    /// Names in the font their owner picked (Nitro).
    pub name_fonts: bool,
    /// Names in the colours their owner, or their role, has.
    pub name_effects: bool,
    /// What people have around their avatars.
    pub avatar_decorations: bool,
    /// Avatars that move, while pointed at and while their owner talks.
    pub moving_avatars: bool,
    /// The banner at the top of a profile; else a plain colour.
    pub profile_banners: bool,
    /// Banners of profiles that move.
    pub moving_banners: bool,
    /// Profiles in the two colours their owner picked.
    pub profile_colors: bool,
    /// A profile's banner behind its window too.
    pub profile_backdrop: bool,
    /// The effect that plays over a profile, from when it opens.
    pub profile_effects: bool,
    /// The frame around a profile's card.
    pub profile_frames: bool,
    /// The tag of the server someone wears, after their name.
    pub server_tags: bool,
    /// The picture or emoji of someone's highest role that has one.
    pub role_icons: bool,
    /// Use Discord's typeface (gg sans, downloaded on request). Off by default.
    pub discord_font: bool,
    /// Draw emoji with Twemoji, as Discord does. On by default.
    pub discord_emoji: bool,
    /// The size of everything in Kubecord's windows, in percent of the
    /// system's ([`crate::interface_size::PERCENT`]); 0 follows the system.
    pub interface_size: u16,
    /// See through the main window's background to the desktop behind it.
    /// Off by default.
    pub transparent_background: bool,
    /// How opaque the background is while transparent, in percent (1-100).
    pub background_opacity: u8,
    /// Whether to have the compositor draw its border as a border, not as a
    /// backdrop behind the see-through window (see [`crate::decorations`]).
    pub border_fix: BorderFix,
    /// The older form of `border_fix`: `true` is read as [`BorderFix::On`].
    pub kde_transparency_workaround: bool,
    /// Activity mods switched on, by folder name (Settings → Activity Mods).
    pub enabled_activity_mods: Vec<String>,
    /// The Web Inspector in Activity windows, for writing mods.
    pub activity_inspector: bool,
    /// What the message logger keeps, and for how long.
    pub logger: crate::logger::LoggerPrefs,
    /// How long to keep particular people's messages, by user ID: wins over
    /// the rules in `logger`.
    pub logger_people: std::collections::BTreeMap<String, crate::logger::KeepPair>,
    /// The account shown when the app starts (by its user ID; the first
    /// account when unset or no longer logged in).
    pub default_account: Option<kc_core::Snowflake>,
    /// Underline misspelled words in the message box. On by default.
    #[serde(default = "default_true")]
    pub spellcheck: bool,
    /// How many of your most used emoji the picker shows at its top (0
    /// hides the section).
    pub frequent_emoji_count: u32,
    /// Noise suppression: one of [`NOISE_SUPPRESSION`].
    pub noise_suppression: u32,
    /// How much of the noise goes, in percent; none is as much as suits
    /// what was chosen ([`Self::strength`]).
    pub noise_strength: Option<u32>,
    /// The question how the microphone should sound was asked, at the first
    /// call.
    pub microphone_asked: bool,
    pub echo_cancellation: bool,
    pub auto_gain_control: bool,
    /// Let kubecord decide which microphone frames are speech; when off,
    /// `input_threshold_db` does.
    pub auto_input_sensitivity: bool,
    /// Microphone frames quieter than this (dBFS) are not sent.
    pub input_threshold_db: f32,
    /// Other people's sound collected before it starts playing, in ms: one
    /// of [`PLAYBACK_BUFFER`].
    pub playback_buffer_ms: u32,
    /// The most of it that may wait before playback skips ahead, in ms: one
    /// of [`PLAYBACK_MAX`].
    pub playback_buffer_max_ms: u32,
    /// How long playback waits for late sound instead of skipping it, in
    /// ms: one of [`LATE_SOUND_WAIT`] (0: it doesn't wait).
    pub late_sound_wait_ms: u32,
    /// How long playback must be steady before delay added by waiting is
    /// shed again, in ms: one of [`PLAYBACK_SETTLE`] (0: never).
    pub playback_settle_ms: u32,
    /// Show desktop notifications.
    pub notify_desktop: bool,
    /// Put the message text in a notification.
    pub notify_preview: bool,
    /// Every DM message notifies (off: only pings in DMs).
    pub notify_all_dms: bool,
    /// Only mentions notify, whatever servers and channels say.
    pub notify_mentions_only: bool,
    /// `@everyone` and `@here` notify where the server allows them.
    pub notify_everyone: bool,
    /// Mentions of your roles notify where the server allows them.
    pub notify_roles: bool,
    /// Incoming DM and group calls notify.
    pub notify_calls: bool,
    /// When messages in the channel you have open stay quiet (no sound, no
    /// notification): one of [`OPEN_CHANNEL_QUIET`].
    pub open_channel_quiet: OpenChannelQuiet,
    /// Show the number of new notifications in the window title until the
    /// window is looked at again.
    pub notify_mark_window: bool,
    /// Play interface sounds at all.
    pub sounds_enabled: bool,
    /// Their volume, 0.0 to 1.0.
    pub sound_volume: f32,
    /// Sounds switched off, by [`crate::sounds::SoundEvent::key`].
    pub sounds_off: Vec<String>,
    /// Each sound's own volume, 0.0 to 1.0, by key; applied on top of
    /// `sound_volume`. A sound not listed plays at 1.0 (100 %).
    pub sound_volumes: std::collections::BTreeMap<String, f32>,
    /// Which of Discord's sound packs plays.
    pub sound_pack: kc_app::sound_packs::SoundPack,
    /// Use the current season's sounds in place of the pack's.
    pub seasonal_sounds: bool,
}

impl CapturePreferences {
    /// The volume one sound plays at: the overall sound volume times its own.
    pub fn sound_volume_of(&self, key: &str) -> f32 {
        self.sound_volume * self.sound_level(key)
    }

    /// A sound's own volume, 0.0 to 1.0 (1.0 when never set).
    pub fn sound_level(&self, key: &str) -> f32 {
        self.sound_volumes.get(key).copied().unwrap_or(1.0)
    }
}

/// In the order they are stored in.
pub const NOISE_SUPPRESSION: [&str; 5] = ["Off", "WebRTC", "RNNoise", "DeepFilterNet", "DeepFilterNet + RNNoise"];
pub const NOISE_OFF: u32 = 0;
pub const NOISE_BOTH: u32 = 4;
/// The input sensitivity slider's range, in dBFS.
pub const THRESHOLD_MIN_DB: f32 = -100.0;
/// What "Raw Audio" sets: low enough for any voice, over the hiss of a
/// microphone nobody talks into.
const RAW_THRESHOLD_DB: f32 = -90.0;
pub const THRESHOLD_MAX_DB: f32 = 0.0;

pub const CAMERA_FORMATS: [&str; 3] = ["Automatic", "MJPEG (compressed)", "Raw (uncompressed)"];

/// Default and least height of the call area above a DM's chat.
/// How much of a DM's height its call takes until that is chosen.
pub const CALL_SHARE_FACES: f64 = 0.5;
pub const CALL_SHARE_WATCHING: f64 = 0.5;
pub const CALL_HEIGHT_MIN: i32 = 120;

/// Default and limits of the resizable channel sidebar.
pub const SIDEBAR_WIDTH: i32 = 340;
/// The own name in the bar below has room beside its buttons.
pub const SIDEBAR_MIN: i32 = 260;
/// The least until 2.1.1, which also kept it when a small window pushed the
/// channels in.
const SIDEBAR_MIN_ONCE: i32 = 220;
pub const SIDEBAR_MAX: i32 = 480;

pub const SHARE_SOURCES: [&str; 3] = ["Screen or Window", "Entire Screen", "Window"];

impl Default for CapturePreferences {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 30,
            fps_auto: false,
            fps_auto_min: 15,
            fps_auto_max: 30,
            fps_auto_target: None,
            bitrate_kbps: None,
            auto_bitrate_min: None,
            auto_bitrate_max: None,
            auto_bitrate_target: None,
            adapt_priority: 0,
            keyframe_secs: 0,
            drop_frames_after_ms: 250,
            leaky_queue: true,
            retransmit_ms: 2000,
            stream_delay_ms: 0,
            send_twice: false,
            // On Windows each encoder is tried before a call uses it.
            cpu_encoder: cfg!(not(windows)),
            cpu_encoder_was_reset: true,
            input_device: String::new(),
            output_device: String::new(),
            input_volume: 1.0,
            output_volume: 1.0,
            camera: String::new(),
            share_source: 0,
            share_audio: 1,
            share_audio_app: None,
            share_audio_app_name: None,
            stream_audio_gain: 1.0,
            sidebar_width: SIDEBAR_WIDTH,
            always_preview: false,
            custom_stream_preview: false,
            auto_sort_servers: false,
            soundboard_volume: 1.0,
            send_bitrate_kbps: 0,
            send_loss_percent: 10,
            mono_microphone: true,
            animations: true,
            motion_speed: crate::motion::MotionSpeed::Normal,
            drag_wobble: crate::motion::DragWobble::Normal,
            button_motion: true,
            arrival_motion: true,
            smooth_scrolling: true,
            middle_click_speed: crate::autoscroll::USUAL_SPEED,
            captcha_in_app: true,
            draw_on_card: true,
            safety_limits: true,
            send_typing: true,
            auto_idle: false,
            idle_minutes: 10,
            message_link_embeds: true,
            who_reacted: true,
            who_reacted_inline: false,
            strip_tracking: true,
            view_raw: true,
            show_hidden_channels: false,
            pin_dms: true,
            read_all_button: true,
            permissions_viewer: true,
            mutual_group_dms: true,
            relationship_notifier: true,
            notify_friend_removed: true,
            notify_group_removed: true,
            notify_server_removed: true,
            new_server_settings: false,
            new_server_mute: true,
            new_server_suppress_everyone: true,
            new_server_suppress_roles: true,
            new_server_hide_muted_channels: false,
            new_server_mute_events: true,
            new_server_mobile_push: false,
            new_server_popup: true,
            gif_captions_paused: false,
            gif_captions_fast: false,
            new_device_alerts: true,
            media_in_window: true,
            mini_player: true,
            video_volume: 1.0,
            call_share_faces: None,
            call_share_watching: None,
            camera_format: 0,
            self_preview: true,
            loss_keyframe_ms: 1000,
            keyframe_gap_secs: 0,
            volume_boost_cap: USUAL_BOOST,
            log_to_file: true,
            log_detailed: false,
            log_diagnostics: false,
            check_updates: crate::updates::usually(),
            use_24_hour: false,
            unload_distant_messages: true,
            animate_gifs_unfocused: false,
            spellcheck: true,
            frequent_emoji_count: 20,
            follow_system_scheme: true,
            dark_scheme: true,
            discord_dark_theme: DiscordDarkTheme::Dark,
            classic_discord_colors: false,
            square_icons: false,
            name_fonts: true,
            name_effects: true,
            avatar_decorations: true,
            moving_avatars: true,
            profile_banners: true,
            moving_banners: true,
            profile_colors: true,
            profile_backdrop: true,
            profile_effects: true,
            profile_frames: true,
            server_tags: true,
            role_icons: true,
            discord_font: false,
            discord_emoji: true,
            interface_size: 0,
            transparent_background: false,
            background_opacity: 80,
            border_fix: BorderFix::Auto,
            kde_transparency_workaround: false,
            enabled_activity_mods: Vec::new(),
            activity_inspector: false,
            logger: crate::logger::LoggerPrefs::default(),
            logger_people: Default::default(),
            default_account: None,
            noise_suppression: NOISE_BOTH,
            noise_strength: None,
            microphone_asked: false,
            echo_cancellation: false,
            auto_gain_control: false,
            auto_input_sensitivity: true,
            input_threshold_db: kc_media::processing::DEFAULT_THRESHOLD_DB,
            playback_buffer_ms: kc_media::receive::Buffering::DEFAULT.target_ms,
            playback_buffer_max_ms: kc_media::receive::Buffering::DEFAULT.max_ms,
            late_sound_wait_ms: kc_media::receive::Buffering::DEFAULT.late_wait_ms,
            playback_settle_ms: kc_media::receive::Buffering::DEFAULT.settle_ms,
            notify_desktop: true,
            notify_preview: true,
            notify_all_dms: true,
            notify_mentions_only: false,
            notify_everyone: true,
            notify_roles: true,
            notify_calls: true,
            open_channel_quiet: OpenChannelQuiet::WhileFocused,
            notify_mark_window: true,
            sounds_enabled: true,
            sound_volume: 0.6,
            sounds_off: Vec::new(),
            sound_volumes: std::collections::BTreeMap::new(),
            sound_pack: Default::default(),
            seasonal_sounds: true,
        }
    }
}

impl CapturePreferences {
    pub fn video_settings(&self) -> VideoSettings {
        // An automatic framerate starts at the top of its range.
        let fps = if self.fps_auto {
            self.fps_auto_max
        } else {
            self.fps
        };
        let automatic = self.bitrate_kbps.is_none();
        // An automatic bitrate starts at what the picture needs and climbs
        // to its highest as the connection proves itself.
        let needed = VideoSettings::automatic_bitrate_kbps(self.width, self.height, fps);
        let (target, top) = match self.bitrate_kbps {
            Some(fixed) => (fixed, fixed),
            None => {
                let top = self.auto_bitrate_max.unwrap_or(needed);
                (needed.max(self.auto_bitrate_min.unwrap_or(0)).min(top), top)
            }
        };
        VideoSettings {
            width: self.width,
            height: self.height,
            fps,
            bitrate_kbps: target,
            bitrate_top_kbps: top,
            bitrate_floor_kbps: match self.auto_bitrate_min {
                Some(floor) if automatic => floor.min(target),
                _ => 0,
            },
            // A bitrate set by hand is trusted over Discord's estimate.
            bitrate_follows_estimate: !(automatic && self.auto_bitrate_max.is_some()),
            adapt_priority: match self.adapt_priority {
                1 => kc_media::video::AdaptPriority::Bitrate,
                2 => kc_media::video::AdaptPriority::Framerate,
                _ => kc_media::video::AdaptPriority::Balanced,
            },
            fps_floor: if self.fps_auto {
                self.fps_auto_min.min(fps)
            } else {
                0
            },
            keyframe_secs: self.keyframe_secs,
            drop_frames_after_ms: self.drop_frames_after_ms,
            leaky_queue: self.leaky_queue,
            retransmit_ms: self.retransmit_ms,
            preset: "ultrafast".into(),
            encoder: if self.cpu_encoder {
                EncoderPreference::Cpu
            } else {
                EncoderPreference::Auto
            },
            camera_format: match self.camera_format {
                1 => CameraFormat::Mjpeg,
                2 => CameraFormat::Raw,
                _ => CameraFormat::Auto,
            },
            // A bitrate chosen by hand is kept to; Automatic follows the
            // network.
            adaptive_bitrate: self.bitrate_kbps.is_none(),
            loss_keyframe_ms: self.loss_keyframe_ms,
            keyframe_gap_secs: self.keyframe_gap_secs,
            send_twice: self.send_twice,
        }
    }

    /// The app's own settings (`settings.json`) with anything declared by
    /// the NixOS or Home Manager module merged over them (see
    /// [`crate::declared`]).
    pub fn load() -> Self {
        use crate::declared;
        // The app's settings in full (defaults filled in), so a declared
        // value deep inside one (logger.viewed.media) has the rest around
        // it, and putting a declared value back on save leaves it complete.
        let mut own: Self = config_dir()
            .ok()
            .and_then(|dir| std::fs::read(dir.join("settings.json")).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if cfg!(windows) {
            own.reset_encoder_once();
        }
        let imperative = serde_json::to_value(&own).unwrap_or_else(|_| serde_json::Value::Object(Default::default()));
        let system = declared::read(&declared::system_path());
        let user = declared::user_path()
            .map(|path| declared::read(&path))
            .unwrap_or_else(|| serde_json::Value::Object(Default::default()));
        let valid = |value: &serde_json::Value| serde_json::from_value::<Self>(value.clone()).is_ok();
        let mut layers = declared::layer(&imperative, &system, &user, valid);
        for (key, source) in &layers.rejected {
            tracing::warn!(key, from = source.describe(), "declared setting has the wrong type; ignored");
        }
        let mut prefs: Self = serde_json::from_value(layers.effective.clone()).unwrap_or_default();
        // Keys the settings do not have (a typo, or one since removed).
        if let Ok(known) = serde_json::to_value(&prefs) {
            layers.sources.retain(|path, _| {
                let exists = declared::get(&known, path).is_some();
                if !exists {
                    tracing::warn!(key = %path, "declared setting is not a Kubecord setting; ignored");
                }
                exists
            });
        }
        declared::install(&layers, imperative);
        prefs.normalize();
        prefs
    }

    /// Where a stream's sound comes from, or `None` for no sound. Choosing
    /// one program without having picked it shares nothing.
    pub fn audio_share(&self) -> Option<kc_media::share_audio::AudioShare> {
        use kc_media::share_audio::AudioShare;
        match self.share_audio {
            1 => Some(AudioShare::Desktop),
            2 => self
                .share_audio_app
                .clone()
                .map(|key| AudioShare::Application { key }),
            3 => Some(AudioShare::Node),
            _ => None,
        }
    }

    /// The notification choices for [`kc_state::notify::decide`].
    pub fn notify_prefs(&self) -> kc_state::notify::NotifyPrefs {
        kc_state::notify::NotifyPrefs {
            all_dm_messages: self.notify_all_dms,
            mentions_only: self.notify_mentions_only,
            everyone: self.notify_everyone,
            roles: self.notify_roles,
        }
    }

    /// How much of the noise goes, in percent. WebRTC takes from the voice,
    /// too, when it does all it can.
    pub fn strength(&self) -> u32 {
        self.noise_strength.unwrap_or(if self.noise_suppression == 1 { 50 } else { 100 })
    }

    /// The microphone as it is: one channel, and nothing done to what is
    /// heard.
    pub fn raw_microphone(&mut self) {
        self.mono_microphone = true;
        self.noise_suppression = NOISE_OFF;
        self.echo_cancellation = false;
        self.auto_gain_control = false;
        // Only near silence is left out: with no threshold at all they would
        // seem to talk all the time.
        self.auto_input_sensitivity = false;
        self.input_threshold_db = RAW_THRESHOLD_DB;
    }

    /// The microphone processing these settings ask for.
    pub fn voice_processing(&self) -> kc_media::processing::VoiceProcessing {
        use kc_media::processing::{NoiseSuppression, VoiceProcessing};
        VoiceProcessing {
            noise_suppression: match self.noise_suppression {
                1 => NoiseSuppression::WebRtc,
                2 => NoiseSuppression::RnNoise,
                3 => NoiseSuppression::DeepFilter,
                NOISE_BOTH => NoiseSuppression::Both,
                _ => NoiseSuppression::Off,
            },
            noise_strength: self.strength() as f32 / 100.0,
            echo_cancellation: self.echo_cancellation,
            auto_gain: self.auto_gain_control,
            auto_sensitivity: self.auto_input_sensitivity,
            threshold_db: self.input_threshold_db,
        }
    }

    /// How other people's sound is buffered before it plays.
    pub fn playback_buffering(&self) -> kc_media::receive::Buffering {
        kc_media::receive::Buffering {
            target_ms: self.playback_buffer_ms,
            max_ms: self.playback_buffer_max_ms,
            late_wait_ms: self.late_sound_wait_ms,
            settle_ms: self.playback_settle_ms,
        }
    }

    /// Pushes the chosen devices and volumes into the media pipelines.
    pub fn apply_devices(&self) {
        crate::motion::apply(self);
        crate::interface_size::apply(self.interface_size);
        crate::smooth_scroll::set(self.smooth_scrolling);
        crate::autoscroll::set_speed(self.middle_click_speed);
        kc_media::processing::set(self.voice_processing());
        kc_media::audio::set_sending(kc_media::audio::Sending {
            bitrate_kbps: self.send_bitrate_kbps,
            loss_percent: self.send_loss_percent,
            mono: self.mono_microphone,
        });
        kc_media::receive::set_buffering(self.playback_buffering());
        kc_media::devices::set_input_device(
            (!self.input_device.is_empty()).then(|| self.input_device.clone()),
        );
        kc_media::devices::set_output_device(
            (!self.output_device.is_empty()).then(|| self.output_device.clone()),
        );
        crate::session::set_self_preview(self.self_preview);
        crate::content::set_24_hour(self.use_24_hour);
        kc_state::set_unload_distant(self.unload_distant_messages);
        crate::animation::set_animate_unfocused(self.animate_gifs_unfocused);
        crate::spelling::set_enabled(self.spellcheck);
        crate::logger::set_prefs(self.logger, self.notify_prefs());
        crate::logger::set_people(&self.logger_people);
        crate::theme::apply_color_scheme(self);
        crate::logging::configure(self.log_to_file, self.log_detailed);
        crate::logging::set_diagnostics(self.log_diagnostics);
        kc_media::devices::set_input_gain(self.input_volume);
        kc_media::devices::set_output_gain(self.output_volume);
        kc_media::portal::set_share_sources(match self.share_source {
            1 => kc_media::portal::ShareSources::Screen,
            2 => kc_media::portal::ShareSources::Window,
            _ => kc_media::portal::ShareSources::ScreenOrWindow,
        });
    }

    /// Puts the stream quality settings (and the advanced ones) back to
    /// their defaults, keeping devices, volumes and layout.
    pub fn reset_video(&mut self) {
        let defaults = Self::default();
        self.width = defaults.width;
        self.height = defaults.height;
        self.fps = defaults.fps;
        self.fps_auto = defaults.fps_auto;
        self.fps_auto_min = defaults.fps_auto_min;
        self.fps_auto_max = defaults.fps_auto_max;
        self.fps_auto_target = defaults.fps_auto_target;
        self.bitrate_kbps = defaults.bitrate_kbps;
        self.auto_bitrate_min = defaults.auto_bitrate_min;
        self.auto_bitrate_max = defaults.auto_bitrate_max;
        self.auto_bitrate_target = defaults.auto_bitrate_target;
        self.adapt_priority = defaults.adapt_priority;
        self.keyframe_secs = defaults.keyframe_secs;
        self.drop_frames_after_ms = defaults.drop_frames_after_ms;
        self.leaky_queue = defaults.leaky_queue;
        self.retransmit_ms = defaults.retransmit_ms;
        self.stream_delay_ms = defaults.stream_delay_ms;
        self.send_twice = defaults.send_twice;
        self.cpu_encoder = defaults.cpu_encoder;
        self.camera_format = defaults.camera_format;
        self.loss_keyframe_ms = defaults.loss_keyframe_ms;
        self.keyframe_gap_secs = defaults.keyframe_gap_secs;
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = config_dir().map_err(|error| error.to_string())?;
        ensure_dir(&dir).map_err(|error| error.to_string())?;
        let path = dir.join("settings.json");
        // Declared values keep what the file had: changed in the app, they
        // last only until the next start.
        let value = serde_json::to_value(self).map_err(|error| error.to_string())?;
        let bytes = serde_json::to_vec_pretty(&crate::declared::for_saving(value))
            .map_err(|error| error.to_string())?;
        std::fs::write(&path, bytes).map_err(|error| error.to_string())?;
        let _ = kc_core::paths::restrict(&path);
        Ok(())
    }

    fn reset_encoder_once(&mut self) {
        if !std::mem::replace(&mut self.cpu_encoder_was_reset, true) {
            self.cpu_encoder = false;
        }
    }

    fn normalize(&mut self) {
        if std::mem::take(&mut self.kde_transparency_workaround) && self.border_fix == BorderFix::Auto {
            self.border_fix = BorderFix::On;
        }
        if !RESOLUTIONS
            .iter()
            .any(|(width, height, _)| *width == self.width && *height == self.height)
        {
            self.width = 1280;
            self.height = 720;
        }
        if !FRAMERATE.takes(self.fps.into()) {
            self.fps = 30;
        }
        if !FRAMERATE.takes(self.fps_auto_max.into()) {
            self.fps_auto_max = 30;
        }
        if !FRAMERATE.takes(self.fps_auto_min.into()) {
            self.fps_auto_min = 15;
        }
        if self
            .auto_bitrate_min
            .is_some_and(|floor| floor == 0 || !BITRATE_FLOOR.takes(floor.into()))
        {
            self.auto_bitrate_min = None;
        }
        if self
            .auto_bitrate_max
            .is_some_and(|top| top == 0 || !BITRATE.takes(top.into()))
        {
            self.auto_bitrate_max = None;
        }
        // Settings that said the same as others: what they held goes on in
        // those.
        self.fps_auto_target = None;
        if let Some(target) = self.auto_bitrate_target.take()
            && self.auto_bitrate_max.is_none()
            && target > 0
            && BITRATE.takes(target.into())
        {
            self.auto_bitrate_max = Some(target);
        }
        self.leaky_queue = true;
        if self.adapt_priority > 2 {
            self.adapt_priority = 0;
        }
        if let Some(bitrate) = self.bitrate_kbps
            && (bitrate == 0 || !BITRATE.takes(bitrate.into()))
        {
            self.bitrate_kbps = None;
        }
        if !STREAM_DELAY.takes(self.stream_delay_ms as f64 / 1000.0) {
            self.stream_delay_ms = 0;
        }
        if !DROP_AFTER.takes(self.drop_frames_after_ms.into()) {
            self.drop_frames_after_ms = 250;
        }
        if !RETRANSMIT_WINDOW.takes(seconds(self.retransmit_ms)) {
            self.retransmit_ms = 2000;
        }
        for volume in [&mut self.input_volume, &mut self.output_volume] {
            if !volume.is_finite() || !(0.0..=2.0).contains(volume) {
                *volume = 1.0;
            }
        }
        if !LOSS_KEYFRAME_SPACING.takes(seconds(self.loss_keyframe_ms)) {
            self.loss_keyframe_ms = 1000;
        }
        if !KEYFRAME_GAP.takes(self.keyframe_gap_secs.into()) {
            self.keyframe_gap_secs = 0;
        }
        let scheduled = std::mem::take(&mut self.keyframe_secs);
        if scheduled > 0 && self.keyframe_gap_secs == 0 {
            self.keyframe_gap_secs = scheduled.min(KEYFRAME_GAP.most as u32);
        }
        if !VOLUME_BOOST.takes(self.volume_boost_cap) {
            self.volume_boost_cap = USUAL_BOOST;
        }
        if !SEND_BITRATE.takes(self.send_bitrate_kbps.into()) {
            self.send_bitrate_kbps = 0;
        }
        if !crate::autoscroll::SPEED.takes(self.middle_click_speed) {
            self.middle_click_speed = crate::autoscroll::USUAL_SPEED;
        }
        if !SEND_LOSS.takes(self.send_loss_percent.into()) {
            self.send_loss_percent = 10;
        }
        if !self.soundboard_volume.is_finite() || !(0.0..=1.0).contains(&self.soundboard_volume) {
            self.soundboard_volume = 1.0;
        }
        if !self.sound_volume.is_finite() || !(0.0..=1.0).contains(&self.sound_volume) {
            self.sound_volume = 0.6;
        }
        self.noise_strength = self.noise_strength.map(|strength| strength.min(100));
        if self.noise_suppression as usize >= NOISE_SUPPRESSION.len() {
            self.noise_suppression = NOISE_BOTH;
        }
        if !self.input_threshold_db.is_finite()
            || !(THRESHOLD_MIN_DB..=THRESHOLD_MAX_DB).contains(&self.input_threshold_db)
        {
            self.input_threshold_db = kc_media::processing::DEFAULT_THRESHOLD_DB;
        }
        let buffering = kc_media::receive::Buffering::DEFAULT;
        if !PLAYBACK_BUFFER.takes(self.playback_buffer_ms.into()) {
            self.playback_buffer_ms = buffering.target_ms;
        }
        if !PLAYBACK_MAX.takes(self.playback_buffer_max_ms.into()) {
            self.playback_buffer_max_ms = buffering.max_ms;
        }
        if !LATE_SOUND_WAIT.takes(self.late_sound_wait_ms.into()) {
            self.late_sound_wait_ms = buffering.late_wait_ms;
        }
        if !PLAYBACK_SETTLE.takes(seconds(self.playback_settle_ms)) {
            self.playback_settle_ms = buffering.settle_ms;
        }
        if self.camera_format > 2 {
            self.camera_format = 0;
        }
        if self.share_audio > 3 {
            self.share_audio = 1;
        }
        if self.share_source > 2 {
            self.share_source = 0;
        }
        if self.sidebar_width <= SIDEBAR_MIN_ONCE {
            self.sidebar_width = SIDEBAR_WIDTH;
        }
        self.sidebar_width = self.sidebar_width.clamp(SIDEBAR_MIN, SIDEBAR_MAX);
        for share in [&mut self.call_share_faces, &mut self.call_share_watching] {
            *share = share.filter(|share| (0.05..=0.95).contains(share));
        }
        self.sound_volumes
            .retain(|_, level| level.is_finite() && (0.0..=1.0).contains(level));
    }
}

/// serde default for a bool field that should be `true` when a saved settings
/// file predates it.
fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_bitrate_is_derived_from_resolution_and_fps() {
        let prefs = CapturePreferences::default();
        let settings = prefs.video_settings();
        assert_eq!(settings.width, 1280);
        assert_eq!(settings.height, 720);
        assert_eq!(settings.fps, 30);
        assert_eq!(
            settings.bitrate_kbps,
            VideoSettings::automatic_bitrate_kbps(1280, 720, 30)
        );
        assert_eq!(settings.drop_frames_after_ms, 250);
        assert!(settings.leaky_queue);
    }

    #[test]
    fn explicit_bitrate_is_preserved() {
        let prefs = CapturePreferences {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: Some(6000),
            keyframe_secs: 4,
            drop_frames_after_ms: 500,
            leaky_queue: false,
            retransmit_ms: 5000,
            stream_delay_ms: 1000,
            cpu_encoder: true,
            ..CapturePreferences::default()
        };
        let settings = prefs.video_settings();
        assert_eq!(settings.bitrate_kbps, 6000);
        assert_eq!(settings.drop_frames_after_ms, 500);
        assert!(!settings.leaky_queue);
    }

    #[test]
    fn an_old_encoder_default_is_left_once() {
        let mut old: CapturePreferences = serde_json::from_str(r#"{"cpu_encoder":true}"#).unwrap();
        old.reset_encoder_once();
        assert!(!old.cpu_encoder);
        // Switched on after that, it stays.
        old.cpu_encoder = true;
        let saved = serde_json::to_string(&old).unwrap();
        let mut again: CapturePreferences = serde_json::from_str(&saved).unwrap();
        again.reset_encoder_once();
        assert!(again.cpu_encoder);
    }

    #[test]
    fn defaults_are_the_recommended_settings() {
        let prefs = CapturePreferences::default();
        assert_eq!((prefs.width, prefs.height, prefs.fps), (1280, 720, 30));
        assert_eq!(prefs.bitrate_kbps, None);
        assert_eq!(prefs.stream_delay_ms, 0);
        assert!(!prefs.send_twice);
        assert_eq!(prefs.keyframe_secs, 0);
        // The processor encodes: every viewer can play what x264 makes.
        // On Windows the graphics card does, once it passed its trial.
        assert_eq!(prefs.cpu_encoder, cfg!(not(windows)));
        assert!(prefs.log_to_file && !prefs.log_detailed);
        assert!(!prefs.use_24_hour);
        // Automatic bitrate stays within what Discord carries for a stream.
        assert_eq!(VideoSettings::automatic_bitrate_kbps(1280, 720, 30), 1935);
        assert_eq!(VideoSettings::automatic_bitrate_kbps(1920, 1080, 30), 4354);
        assert_eq!(VideoSettings::automatic_bitrate_kbps(1920, 1080, 60), 6000);
    }

    #[test]
    fn saved_settings_without_the_clock_get_twelve_hours() {
        let old: CapturePreferences = serde_json::from_str(r#"{"fps": 24}"#).unwrap();
        assert!(!old.use_24_hour);
        let set: CapturePreferences =
            serde_json::from_str(r#"{"use_24_hour_time": true}"#).unwrap();
        assert!(set.use_24_hour);
    }

    #[test]
    fn old_settings_get_the_default_pack_and_seasonal_sounds() {
        use kc_app::sound_packs::SoundPack;
        let old: CapturePreferences = serde_json::from_str(r#"{"sound_volume": 0.3}"#).unwrap();
        assert!(old.seasonal_sounds);
        assert_eq!(old.sound_pack, SoundPack::Classic);
        let set: CapturePreferences =
            serde_json::from_str(r#"{"sound_pack": "ducky", "seasonal_sounds": false}"#).unwrap();
        assert!(!set.seasonal_sounds);
        assert_eq!(set.sound_pack, SoundPack::Ducky);
    }

    #[test]
    fn old_settings_get_the_voice_defaults() {
        let mut old: CapturePreferences = serde_json::from_str(r#"{"fps": 30}"#).unwrap();
        old.normalize();
        assert!(old.notify_desktop && old.notify_preview && old.notify_calls);
        assert_eq!(old.notify_prefs(), kc_state::notify::NotifyPrefs::default());
        let processing = old.voice_processing();
        let usual = kc_media::processing::VoiceProcessing { noise_suppression: kc_media::processing::NoiseSuppression::Both, ..Default::default() };
        assert_eq!(processing, usual);
        assert!(processing.auto_sensitivity);

        let mut odd: CapturePreferences =
            serde_json::from_str(r#"{"noise_suppression": 7, "input_threshold_db": 12.0}"#)
                .unwrap();
        odd.normalize();
        assert_eq!(odd.noise_suppression, NOISE_BOTH);
        assert_eq!(
            odd.input_threshold_db,
            kc_media::processing::DEFAULT_THRESHOLD_DB
        );

        let chosen: CapturePreferences = serde_json::from_str(
            r#"{"noise_suppression": 2, "echo_cancellation": true, "auto_input_sensitivity": false, "input_threshold_db": -42.0}"#,
        )
        .unwrap();
        let processing = chosen.voice_processing();
        assert_eq!(
            processing.noise_suppression,
            kc_media::processing::NoiseSuppression::RnNoise
        );
        assert!(processing.echo_cancellation && !processing.auto_gain);
        assert_eq!(processing.noise_strength, 1.0);
        // As it was before there was a strength.
        let light: CapturePreferences = serde_json::from_str(r#"{"noise_suppression": 1}"#).unwrap();
        assert_eq!(light.strength(), 50);
        let mut raw = chosen.clone();
        raw.raw_microphone();
        let untouched = raw.voice_processing();
        assert!(raw.mono_microphone && !untouched.echo_cancellation && !untouched.auto_gain);
        assert_eq!(untouched.noise_suppression, kc_media::processing::NoiseSuppression::Off);
        assert_eq!(untouched.sensitivity(), kc_media::processing::Sensitivity::Manual(-90.0));
        assert_eq!(
            processing.sensitivity(),
            kc_media::processing::Sensitivity::Manual(-42.0)
        );
    }

    #[test]
    fn the_border_fix_is_used_where_it_helps() {
        use BorderFix::*;
        assert!(Auto.wanted(true, Some("niri"), false));
        assert!(Auto.wanted(true, Some("Tethum:GNOME"), false));
        assert!(Auto.wanted(true, None, true) && Auto.wanted(true, Some(""), true));
        assert!(!Auto.wanted(true, None, false));
        assert!(!Auto.wanted(false, Some("niri"), true));
        assert!(!Auto.wanted(true, Some("KDE"), true));
        assert!(On.wanted(false, Some("KDE"), false));
        assert!(!Off.wanted(true, Some("niri"), true));
    }

    #[test]
    fn the_older_kde_workaround_setting_still_counts() {
        let read = |text: &str| {
            let mut prefs: CapturePreferences = serde_json::from_str(text).unwrap();
            prefs.normalize();
            prefs.border_fix
        };
        assert_eq!(read(r#"{"kde_transparency_workaround": true}"#), BorderFix::On);
        // Off was every settings file's default, chosen or not.
        assert_eq!(read(r#"{"kde_transparency_workaround": false}"#), BorderFix::Auto);
        assert_eq!(read(r#"{"kde_transparency_workaround": true, "border_fix": "off"}"#), BorderFix::Off);
    }

    #[test]
    fn playback_buffering_defaults_and_reaches_the_mixer() {
        use kc_media::receive::Buffering;
        // Settings from before these existed get the defaults.
        let mut old: CapturePreferences = serde_json::from_str(r#"{"fps": 30}"#).unwrap();
        old.normalize();
        assert_eq!(old.playback_buffering(), Buffering::DEFAULT);
        // Every default is one of the choices the settings offer.
        assert!(PLAYBACK_BUFFER.takes(Buffering::DEFAULT.target_ms.into()));
        assert!(PLAYBACK_MAX.takes(Buffering::DEFAULT.max_ms.into()));
        assert!(LATE_SOUND_WAIT.takes(Buffering::DEFAULT.late_wait_ms.into()));
        assert!(PLAYBACK_SETTLE.takes(seconds(Buffering::DEFAULT.settle_ms)));

        // Values the app does not offer fall back to the defaults.
        let mut odd: CapturePreferences = serde_json::from_str(
            r#"{"playback_buffer_ms": 7, "playback_buffer_max_ms": 99999, "late_sound_wait_ms": 3, "playback_settle_ms": 1}"#,
        )
        .unwrap();
        odd.normalize();
        assert_eq!(odd.playback_buffering(), Buffering::DEFAULT);

        let mut chosen: CapturePreferences = serde_json::from_str(
            r#"{"playback_buffer_ms": 100, "playback_buffer_max_ms": 1000, "late_sound_wait_ms": 0, "playback_settle_ms": 0}"#,
        )
        .unwrap();
        chosen.normalize();
        assert_eq!(
            chosen.playback_buffering(),
            Buffering {
                target_ms: 100,
                max_ms: 1000,
                late_wait_ms: 0,
                settle_ms: 0,
            }
        );
    }

    #[test]
    fn automatic_ranges_reach_the_capture() {
        // Left alone: the top from the picture, Discord's estimate heeded.
        let mut prefs = CapturePreferences::default();
        let settings = prefs.video_settings();
        assert_eq!((settings.bitrate_floor_kbps, settings.fps_floor), (0, 0));
        assert!(settings.bitrate_follows_estimate);

        // A range set by hand, and a framerate that adapts.
        prefs.auto_bitrate_min = Some(2000);
        prefs.auto_bitrate_max = Some(6000);
        prefs.fps_auto = true;
        prefs.fps_auto_min = 15;
        prefs.fps_auto_max = 24;
        let settings = prefs.video_settings();
        assert!(settings.adaptive_bitrate && !settings.bitrate_follows_estimate);
        assert_eq!(
            (settings.bitrate_floor_kbps, settings.bitrate_kbps, settings.bitrate_top_kbps),
            // Starts at the lowest: the picture needs less than that.
            (2000, 2000, 6000)
        );
        assert_eq!((settings.fps_floor, settings.fps), (15, 24));

        // A fixed bitrate has no range; a floor above the top is the top.
        prefs.bitrate_kbps = Some(2500);
        assert_eq!(prefs.video_settings().bitrate_floor_kbps, 0);
        prefs.bitrate_kbps = None;
        prefs.auto_bitrate_min = Some(4000);
        prefs.auto_bitrate_max = Some(2500);
        assert_eq!(prefs.video_settings().bitrate_floor_kbps, 2500);
        prefs.fps_auto_min = 30;
        assert_eq!(prefs.video_settings().fps_floor, 24);
    }

    #[test]
    fn only_an_automatic_bitrate_adapts() {
        let mut prefs = CapturePreferences::default();
        assert!(prefs.video_settings().adaptive_bitrate);
        assert_eq!(prefs.video_settings().loss_keyframe_ms, 1000);
        assert_eq!(prefs.video_settings().keyframe_gap_secs, 0);
        prefs.bitrate_kbps = Some(2500);
        let settings = prefs.video_settings();
        assert!(!settings.adaptive_bitrate);
        assert_eq!(settings.bitrate_kbps, 2500);
    }

    #[test]
    fn the_old_keyframe_schedule_does_not_carry_over() {
        // A settings file from before keyframes became on-demand.
        let old = r#"{"width":1280,"height":720,"fps":30,"keyframe_secs":2}"#;
        let mut prefs: CapturePreferences = serde_json::from_str(old).unwrap();
        prefs.normalize();
        assert_eq!(prefs.keyframe_secs, 0);
        assert_eq!(prefs.video_settings().keyframe_secs, 0);
    }

    #[test]
    fn settings_that_said_the_same_are_folded_together() {
        let old = r#"{"fps_auto":true,"fps_auto_max":30,"fps_auto_target":24,"auto_bitrate_target":4000,"stream_keyframe_secs":4,"leaky_queue":false}"#;
        let mut prefs: CapturePreferences = serde_json::from_str(old).unwrap();
        prefs.normalize();
        assert_eq!((prefs.fps_auto_target, prefs.auto_bitrate_target), (None, None));
        assert_eq!((prefs.fps_auto_max, prefs.auto_bitrate_max), (30, Some(4000)));
        assert_eq!((prefs.keyframe_secs, prefs.keyframe_gap_secs), (0, 4));
        assert!(prefs.leaky_queue);
        // What is set by hand is kept.
        let both = r#"{"auto_bitrate_max":20000,"auto_bitrate_target":10000,"full_frame_gap_secs":3,"stream_keyframe_secs":10}"#;
        let mut prefs: CapturePreferences = serde_json::from_str(both).unwrap();
        prefs.normalize();
        assert_eq!((prefs.auto_bitrate_max, prefs.keyframe_gap_secs), (Some(20000), 3));
    }

    #[test]
    fn reset_video_keeps_devices_and_layout() {
        let mut prefs = CapturePreferences {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: Some(8000),
            cpu_encoder: false,
            leaky_queue: false,
            input_device: "mic".into(),
            output_volume: 0.5,
            camera: "Webcam".into(),
            sidebar_width: 400,
            ..CapturePreferences::default()
        };
        prefs.reset_video();
        let defaults = CapturePreferences::default();
        assert_eq!((prefs.width, prefs.height, prefs.fps), (1280, 720, 30));
        assert_eq!(prefs.bitrate_kbps, None);
        assert_eq!(prefs.cpu_encoder, defaults.cpu_encoder);
        assert_eq!(prefs.leaky_queue, defaults.leaky_queue);
        assert_eq!(prefs.input_device, "mic");
        assert_eq!(prefs.output_volume, 0.5);
        assert_eq!(prefs.camera, "Webcam");
        assert_eq!(prefs.sidebar_width, 400);
    }
}
