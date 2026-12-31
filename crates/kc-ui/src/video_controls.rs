//! The video player used everywhere a video plays (in the chat, the media
//! viewer, a player window): the picture with our own controls over it.
//!
//! - A click anywhere on the picture plays or pauses it, and replays it
//!   once it has ended.
//! - On hover a bar along the bottom (play, time, seek, mute) and a volume
//!   slider at the middle right show, and hide again a moment after the
//!   pointer rests while it plays.
//! - The speaker button mutes and unmutes.
//! - A double click, or the last button, fills the screen (where the player
//!   has been given a way to, [`Player::on_full_screen`]).
//! - One video plays at a time: starting one pauses the others.
//!
//! The picture is the stream's own, or a widget that shows it by itself (a
//! website's player, [`Player::over`]).
//!
//! GTK's own `GtkVideo` controls could not do these: a click on the picture
//! did nothing, and the volume was a button opening a popover.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::media_stream::UriStream;

/// How long the controls stay after the pointer last moved, while playing.
const LINGER: std::time::Duration = std::time::Duration::from_millis(2000);

thread_local! {
    /// The volume last chosen: each video starts at it.
    static VOLUME: Cell<f64> = const { Cell::new(1.0) };
    /// Keeps it for the next run.
    static KEEP_VOLUME: RefCell<Option<Rc<dyn Fn(f64)>>> = const { RefCell::new(None) };
    /// The video that plays.
    static PLAYS: RefCell<Option<glib::WeakRef<gtk::MediaStream>>> = const { RefCell::new(None) };
}

/// How far the arrow keys go.
const KEY_SEEK: i64 = 5_000_000;
const KEY_VOLUME: f64 = 0.05;
/// As loud as videos and audio files can be made.
pub(crate) const MOST_VOLUME: f64 = 1.5;

/// Videos start at `volume`; `keep` is given each one chosen after.
pub(crate) fn remember_volume(volume: f64, keep: impl Fn(f64) + 'static) {
    VOLUME.set(volume.clamp(0.05, MOST_VOLUME));
    KEEP_VOLUME.set(Some(Rc::new(keep)));
}

/// A volume bar of ours, up to [`MOST_VOLUME`]: a line at 100 %, which the
/// pointer is held at when near it.
pub(crate) fn volume_scale() -> gtk::Scale {
    let volume = gtk::Scale::with_range(gtk::Orientation::Vertical, 0.0, MOST_VOLUME, 0.05);
    volume.add_css_class("kc-volume");
    volume.set_inverted(true);
    volume.set_draw_value(false);
    allow_boost(&volume, true);
    volume.connect_change_value(|volume, how, value| {
        let held = held_at_full(value);
        if how != gtk::ScrollType::Jump || held == value {
            return glib::Propagation::Proceed;
        }
        volume.set_value(held);
        // The other listeners want the value as it is now.
        volume.emit_by_name::<bool>("change-value", &[&how, &held]);
        glib::Propagation::Stop
    });
    volume
}

/// Whether the bar goes past 100 %.
fn allow_boost(volume: &gtk::Scale, allowed: bool) {
    let most = if allowed { MOST_VOLUME } else { 1.0 };
    volume.clear_marks();
    if allowed {
        // On both sides: with one, the knob is drawn as an arrow to it.
        volume.add_mark(1.0, gtk::PositionType::Left, None);
        volume.add_mark(1.0, gtk::PositionType::Right, None);
    }
    volume.set_range(0.0, most);
    // The same distance for the same change.
    volume.set_size_request(-1, (92.0 * most).round() as i32);
}

/// `value`, or 1 when it is about that.
fn held_at_full(value: f64) -> f64 {
    if (value - 1.0).abs() < 0.06 { 1.0 } else { value }
}

/// How loud `stream` plays, 1 being as it is.
fn loudness(stream: &gtk::MediaStream) -> f64 {
    stream.volume() * stream.downcast_ref::<UriStream>().map_or(1.0, UriStream::boost)
}

/// The most `stream` can be turned up to: a website's own player has no more
/// than 100 %.
fn most_volume(stream: &gtk::MediaStream) -> f64 {
    if stream.is::<UriStream>() { MOST_VOLUME } else { 1.0 }
}

fn set_loudness(stream: &gtk::MediaStream, volume: f64) {
    if let Some(stream) = stream.downcast_ref::<UriStream>() {
        stream.set_boost(volume.max(1.0));
    }
    stream.set_volume(volume.min(1.0));
}

pub(crate) fn chosen_volume() -> f64 {
    VOLUME.get()
}

pub(crate) fn choose_volume(volume: f64) {
    VOLUME.set(volume);
    if let Some(keep) = KEEP_VOLUME.with_borrow(Clone::clone) {
        keep(volume);
    }
}

/// Pauses the video that plays.
pub(crate) fn pause_playing() {
    if let Some(playing) = PLAYS.take().and_then(|playing| playing.upgrade()) {
        playing.pause();
    }
}

/// `stream` has started: whatever played before pauses.
fn plays_now(stream: &gtk::MediaStream) {
    let before = PLAYS.replace(Some(stream.downgrade())).and_then(|before| before.upgrade());
    if let Some(before) = before.filter(|before| before != stream && before.is_playing()) {
        before.pause();
    }
}

/// What a click on the picture does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Click {
    Play,
    Pause,
    Replay,
}

/// What a click on the picture does for a stream `playing` or `ended`.
pub(crate) fn click_action(playing: bool, ended: bool) -> Click {
    if ended {
        Click::Replay
    } else if playing {
        Click::Pause
    } else {
        Click::Play
    }
}

/// The play button's icon and tooltip.
pub(crate) fn play_icon(playing: bool, ended: bool) -> (&'static str, &'static str) {
    match click_action(playing, ended) {
        Click::Replay => ("media-playlist-repeat-symbolic", "Replay"),
        Click::Pause => ("media-playback-pause-symbolic", "Pause"),
        Click::Play => ("media-playback-start-symbolic", "Play"),
    }
}

/// The speaker button's icon and tooltip at `volume` (1: as it is).
pub(crate) fn volume_icon(volume: f64, muted: bool) -> (&'static str, &'static str) {
    if muted || volume <= 0.0 {
        ("audio-volume-muted-symbolic", "Unmute")
    } else if volume < 0.34 {
        ("audio-volume-low-symbolic", "Mute")
    } else if volume < 0.67 {
        ("audio-volume-medium-symbolic", "Mute")
    } else {
        ("audio-volume-high-symbolic", "Mute")
    }
}

/// A time in microseconds as the player shows it: `m:ss`, or `h:mm:ss`
/// from an hour.
pub(crate) fn clock(micros: i64) -> String {
    let seconds = micros.max(0) / 1_000_000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// The player's widgets.
pub struct Parts {
    picture: gtk::Picture,
    overlay: gtk::Overlay,
    bar: gtk::Revealer,
    side: gtk::Revealer,
    play: gtk::Button,
    position: gtk::Label,
    seek: gtk::Scale,
    length: gtk::Label,
    mute: gtk::Button,
    /// More controls of whoever uses the player.
    extras: gtk::Box,
    full: gtk::Button,
    volume: gtk::Scale,
    /// Buttons of whoever uses the player, at the top.
    corner: gtk::Revealer,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Player {
        pub parts: OnceCell<Parts>,
        pub stream: RefCell<Option<gtk::MediaStream>>,
        /// What is connected to the stream, to let go of with it.
        pub handlers: RefCell<Vec<glib::SignalHandlerId>>,
        /// Hides the controls once the pointer rests.
        pub linger: RefCell<Option<glib::SourceId>>,
        pub hovered: Cell<bool>,
        /// The seek bar is being dragged: the stream does not move it.
        pub seeking: Cell<bool>,
        /// A menu of the controls is open: they stay.
        pub held: Cell<bool>,
        /// What is shown takes the clicks itself.
        pub hands_off: Cell<bool>,
        pub full_screen: RefCell<Option<Rc<dyn Fn()>>>,
        pub fills_screen: Cell<bool>,
        /// How wide and high its place is, where that is little.
        pub room: Cell<Option<(i32, i32)>>,
        /// Its place in the chat, while it is out of it.
        pub home: glib::WeakRef<gtk::Overlay>,
        /// The channel and message that is in.
        pub message: Cell<Option<(kc_core::Snowflake, kc_core::Snowflake)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Player {
        const NAME: &'static str = "KcPlayer";
        type Type = super::Player;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("kcplayer");
        }
    }

    impl ObjectImpl for Player {
        fn constructed(&self) {
            self.parent_constructed();
            let player = self.obj();
            let parts = super::build(&player);
            parts.overlay.set_parent(&*player);
            let _ = self.parts.set(parts);
        }

        fn dispose(&self) {
            self.obj().set_media_stream(gtk::MediaStream::NONE);
            if let Some(source) = self.linger.take() {
                source.remove();
            }
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Player {}
}

glib::wrapper! {
    pub struct Player(ObjectSubclass<imp::Player>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

/// A round flat button with an icon, for the controls.
fn control(icon: &str, tip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(tip));
    button.add_css_class("flat");
    button.add_css_class("circular");
    button.set_valign(gtk::Align::Center);
    button
}

fn build(player: &Player) -> Parts {
    let picture = gtk::Picture::new();
    picture.set_can_shrink(true);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    let play = control("media-playback-start-symbolic", "Play");
    let position = gtk::Label::new(Some("0:00"));
    position.add_css_class("numeric");
    position.add_css_class("caption");
    let seek = gtk::Scale::new(gtk::Orientation::Horizontal, None::<&gtk::Adjustment>);
    seek.set_hexpand(true);
    seek.set_draw_value(false);
    seek.set_valign(gtk::Align::Center);
    let length = gtk::Label::new(Some("0:00"));
    length.add_css_class("numeric");
    length.add_css_class("caption");
    let mute = control("audio-volume-high-symbolic", "Mute");

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.add_css_class("osd");
    row.add_css_class("kc-player-bar");
    row.append(&play);
    row.append(&position);
    row.append(&seek);
    row.append(&length);
    row.append(&mute);
    let extras = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.append(&extras);
    let full = control("view-fullscreen-symbolic", "Full Screen");
    full.set_visible(false);
    row.append(&full);
    let bar = gtk::Revealer::new();
    bar.set_transition_type(gtk::RevealerTransitionType::Crossfade);
    bar.set_child(Some(&row));
    bar.set_valign(gtk::Align::End);
    bar.set_margin_start(8);
    bar.set_margin_end(8);
    bar.set_margin_bottom(8);

    // Volume: up is louder.
    let volume = volume_scale();
    volume.set_tooltip_text(Some("Volume"));
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.add_css_class("osd");
    column.add_css_class("kc-player-volume");
    column.append(&volume);
    let side = gtk::Revealer::new();
    side.set_transition_type(gtk::RevealerTransitionType::Crossfade);
    side.set_child(Some(&column));
    side.set_halign(gtk::Align::End);
    side.set_valign(gtk::Align::Center);
    side.set_margin_end(8);

    let corner = gtk::Revealer::new();
    corner.set_transition_type(gtk::RevealerTransitionType::Crossfade);
    corner.set_halign(gtk::Align::End);
    corner.set_valign(gtk::Align::Start);
    corner.set_margin_top(6);
    corner.set_margin_end(6);
    corner.add_css_class("kc-video-corner");

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&picture));
    overlay.add_overlay(&bar);
    overlay.add_overlay(&side);
    overlay.add_overlay(&corner);

    // A click on the picture plays, pauses or replays.
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_PRIMARY);
    let weak = player.downgrade();
    click.connect_released(move |gesture, presses, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let Some(player) = weak.upgrade() else { return };
        match presses {
            1 => player.content_clicked(),
            // The first click has paused or played it: undone.
            2 if player.imp().full_screen.borrow().is_some() => {
                player.content_clicked();
                player.fill_screen();
            }
            _ => {}
        }
    });
    // Before the frames around the video (a poster's click) see it.
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    picture.add_controller(click);
    picture.set_cursor_from_name(Some("pointer"));

    // Hover shows the controls.
    let motion = gtk::EventControllerMotion::new();
    let weak = player.downgrade();
    motion.connect_enter(move |_, _, _| {
        if let Some(player) = weak.upgrade() {
            player.imp().hovered.set(true);
            player.poke();
        }
    });
    let weak = player.downgrade();
    motion.connect_motion(move |_, _, _| {
        if let Some(player) = weak.upgrade() {
            player.poke();
        }
    });
    let weak = player.downgrade();
    motion.connect_leave(move |_| {
        if let Some(player) = weak.upgrade() {
            player.imp().hovered.set(false);
            if !player.imp().held.get() {
                player.show_controls(false);
            }
        }
    });
    overlay.add_controller(motion);

    let weak = player.downgrade();
    play.connect_clicked(move |_| {
        if let Some(player) = weak.upgrade() {
            player.content_clicked();
        }
    });
    let weak = player.downgrade();
    mute.connect_clicked(move |_| {
        if let Some(player) = weak.upgrade() {
            player.toggle_mute();
        }
    });
    let weak = player.downgrade();
    full.connect_clicked(move |_| {
        if let Some(player) = weak.upgrade() {
            player.fill_screen();
        }
    });
    let weak = player.downgrade();
    volume.connect_change_value(move |_, _, value| {
        let mut value = value.clamp(0.0, MOST_VOLUME);
        if let Some(stream) = weak.upgrade().and_then(|player| player.media_stream()) {
            value = value.min(most_volume(&stream));
            set_loudness(&stream, value);
            stream.set_muted(value <= 0.0);
        }
        if value > 0.0 {
            choose_volume(value);
        }
        glib::Propagation::Proceed
    });
    let weak = player.downgrade();
    seek.connect_change_value(move |_, _, value| {
        if let Some(player) = weak.upgrade()
            && let Some(stream) = player.media_stream()
            && stream.is_seekable()
        {
            stream.seek(value as i64);
            player.imp().position_label(value as i64);
        }
        glib::Propagation::Proceed
    });
    // While the seek bar is held, the stream's position does not move it.
    let held = gtk::GestureClick::new();
    held.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = player.downgrade();
    held.connect_pressed(move |_, _, _, _| {
        if let Some(player) = weak.upgrade() {
            player.imp().seeking.set(true);
        }
    });
    let weak = player.downgrade();
    held.connect_stopped(move |_| {
        if let Some(player) = weak.upgrade() {
            player.imp().seeking.set(false);
        }
    });
    let weak = player.downgrade();
    held.connect_released(move |_, _, _, _| {
        if let Some(player) = weak.upgrade() {
            player.imp().seeking.set(false);
        }
    });
    seek.add_controller(held);

    Parts { picture, overlay, bar, side, play, position, seek, length, mute, extras, full, volume, corner }
}

impl imp::Player {
    fn parts(&self) -> &Parts {
        self.parts.get().expect("built in constructed")
    }

    fn position_label(&self, micros: i64) {
        self.parts().position.set_label(&clock(micros));
    }

    /// Puts every control in step with the stream.
    fn sync(&self) {
        let parts = self.parts();
        let Some(stream) = self.stream.borrow().clone() else {
            return;
        };
        let (icon, tip) = play_icon(stream.is_playing(), stream.is_ended());
        if parts.play.icon_name().as_deref() != Some(icon) {
            parts.play.set_icon_name(icon);
            parts.play.set_tooltip_text(Some(tip));
        }
        let duration = stream.duration();
        parts.seek.set_range(0.0, (duration as f64).max(1.0));
        parts.seek.set_sensitive(stream.is_seekable() && duration > 0);
        // Nothing to go to and no end: it is live.
        let live = stream.is_prepared() && duration == 0 && !stream.is_seekable();
        parts.length.set_label(&if live { "LIVE".to_owned() } else { clock(duration) });
        let (width, height) = self.room.get().unwrap_or((i32::MAX, i32::MAX));
        parts.position.set_visible(!live && width >= 300);
        parts.length.set_visible(width >= 300);
        if !self.seeking.get() {
            parts.seek.set_value(stream.timestamp() as f64);
            self.position_label(stream.timestamp());
        }
        let (icon, tip) = volume_icon(stream.volume(), stream.is_muted());
        if parts.mute.icon_name().as_deref() != Some(icon) {
            parts.mute.set_icon_name(icon);
            parts.mute.set_tooltip_text(Some(tip));
        }
        let shown = if stream.is_muted() { 0.0 } else { loudness(&stream) };
        if (parts.volume.value() - shown).abs() > 0.001 {
            parts.volume.set_value(shown);
        }
        // A prepared stream with no sound has nothing to turn up.
        let sound = !stream.is_prepared() || stream.has_audio();
        parts.mute.set_visible(sound && width >= 230);
        parts.side.set_visible(sound && height >= 270);
    }
}

impl Player {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// The stream shown, if any.
    pub(crate) fn media_stream(&self) -> Option<gtk::MediaStream> {
        self.imp().stream.borrow().clone()
    }

    /// Shows `stream` (or nothing). It starts at the volume last chosen.
    pub(crate) fn set_media_stream(&self, stream: Option<&impl IsA<gtk::MediaStream>>) {
        let imp = self.imp();
        let old = imp.stream.take();
        for handler in imp.handlers.take() {
            if let Some(old) = &old {
                old.disconnect(handler);
            }
        }
        let stream = stream.map(|stream| stream.clone().upcast::<gtk::MediaStream>());
        imp.parts().picture.set_paintable(stream.as_ref());
        if stream.as_ref().is_some_and(|stream| stream.is_playing()) {
            plays_now(stream.as_ref().expect("just looked"));
        }
        let Some(stream) = stream else {
            return;
        };
        set_loudness(&stream, VOLUME.get());
        allow_boost(&imp.parts().volume, most_volume(&stream) > 1.0);
        let mut handlers = Vec::new();
        for property in ["playing", "ended", "timestamp", "duration", "volume", "muted", "seekable", "prepared"] {
            let weak = self.downgrade();
            handlers.push(stream.connect_notify_local(Some(property), move |stream, spec| {
                if spec.name() == "playing" && stream.is_playing() {
                    plays_now(stream);
                }
                if let Some(player) = weak.upgrade() {
                    player.imp().sync();
                    // Paused or ended: the controls stay while hovered.
                    if matches!(spec.name(), "playing" | "ended") {
                        player.poke();
                    }
                }
            }));
        }
        imp.handlers.replace(handlers);
        imp.stream.replace(Some(stream));
        imp.sync();
    }

    /// A click on the picture (or the play button): play, pause, or from
    /// the start once ended.
    pub(crate) fn content_clicked(&self) {
        let Some(stream) = self.media_stream() else {
            return;
        };
        match click_action(stream.is_playing(), stream.is_ended()) {
            Click::Replay => {
                stream.seek(0);
                stream.play();
            }
            Click::Pause => stream.pause(),
            Click::Play => stream.play(),
        }
        self.poke();
    }

    /// The pointer moved (or the stream started or stopped): the controls
    /// show, and hide after a moment if it plays on and the pointer rests.
    fn poke(&self) {
        let imp = self.imp();
        if !imp.hovered.get() || imp.hands_off.get() {
            return;
        }
        self.show_controls(true);
        if let Some(source) = imp.linger.take() {
            source.remove();
        }
        let playing = self.media_stream().is_some_and(|stream| stream.is_playing());
        if playing {
            let weak = self.downgrade();
            imp.linger.replace(Some(glib::timeout_add_local_once(LINGER, move || {
                if let Some(player) = weak.upgrade() {
                    player.imp().linger.replace(None);
                    if !player.imp().seeking.get() && !player.imp().held.get() {
                        player.show_controls(false);
                    }
                }
            })));
        }
    }

    fn show_controls(&self, shown: bool) {
        let parts = self.imp().parts();
        parts.bar.set_reveal_child(shown);
        parts.side.set_reveal_child(shown);
        parts.corner.set_reveal_child(shown);
        // Hidden only where it rests on the running video.
        let rests = !shown && self.imp().hovered.get() && !self.imp().hands_off.get();
        parts.picture.set_cursor_from_name(Some(if rests { "none" } else { "pointer" }));
    }

    fn toggle_mute(&self) {
        let Some(stream) = self.media_stream() else { return };
        if stream.is_muted() || stream.volume() <= 0.0 {
            if stream.volume() <= 0.0 {
                set_loudness(&stream, VOLUME.get().max(0.5));
            }
            stream.set_muted(false);
        } else {
            stream.set_muted(true);
        }
    }

    /// Lays the controls over `view`, which shows the stream by itself.
    pub(crate) fn over(&self, view: &impl IsA<gtk::Widget>) {
        let parts = self.imp().parts();
        parts.overlay.set_child(None::<&gtk::Widget>);
        parts.overlay.set_child(Some(view));
        // The picture stays, with nothing in it: it takes the clicks.
        parts.overlay.add_overlay(&parts.picture);
        parts.picture.insert_after(&parts.overlay, Some(view));
    }

    /// Takes the controls off what [`Self::over`] put them on.
    pub(crate) fn let_go(&self) {
        self.imp().parts().overlay.set_child(None::<&gtk::Widget>);
    }

    /// `what` runs when the controls show or hide.
    pub(crate) fn connect_controls_shown(&self, what: impl Fn() + 'static) {
        self.imp().parts().bar.connect_reveal_child_notify(move |_| what());
    }

    /// Whether clicks go to what is under the controls, which hide.
    pub(crate) fn set_hands_off(&self, off: bool) {
        if self.imp().hands_off.replace(off) == off {
            return;
        }
        let parts = self.imp().parts();
        parts.picture.set_can_target(!off);
        parts.bar.set_can_target(!off);
        parts.side.set_can_target(!off);
        if off {
            self.show_controls(false);
        } else {
            self.poke();
        }
    }

    /// Leaves out of the controls what a place this wide and high has no room
    /// for; the seek bar and the full screen button stay. `None`: all of it.
    pub(crate) fn fit_controls(&self, room: Option<(i32, i32)>) {
        self.imp().room.set(room);
        self.imp().sync();
    }

    /// `buttons` show at the top with the controls, instead of those before.
    pub(crate) fn set_corner(&self, buttons: Option<&gtk::Widget>) {
        self.imp().parts().corner.set_child(buttons);
    }

    /// Its place in the chat, where it goes back to.
    pub(crate) fn home(&self) -> Option<gtk::Overlay> {
        self.imp().home.upgrade()
    }

    pub(crate) fn set_home(&self, home: &gtk::Overlay, message: Option<(kc_core::Snowflake, kc_core::Snowflake)>) {
        self.imp().home.set(Some(home));
        self.imp().message.set(message);
    }

    /// The channel and message it is from.
    pub(crate) fn message(&self) -> Option<(kc_core::Snowflake, kc_core::Snowflake)> {
        self.imp().message.get()
    }

    /// Adds a control ahead of the full screen button.
    pub(crate) fn add_control(&self, control: &impl IsA<gtk::Widget>) {
        self.imp().parts().extras.append(control);
    }

    /// Keeps the controls up while a menu of theirs is open.
    pub(crate) fn hold_controls(&self, held: bool) {
        self.imp().held.set(held);
        if held {
            // Whether or not the pointer is known to be here: on Windows a
            // menu's window takes it before the menu says that it shows, and
            // the controls, gone by then, would take the menu with them.
            if !self.imp().hands_off.get() {
                self.show_controls(true);
            }
        } else if !self.imp().hovered.get() {
            self.show_controls(false);
        } else {
            self.poke();
        }
    }

    /// Gives the player its full screen button; `what` turns it on and off.
    pub(crate) fn on_full_screen(&self, what: impl Fn() + 'static) {
        self.imp().full_screen.replace(Some(Rc::new(what)));
        self.imp().parts().full.set_visible(true);
    }

    pub(crate) fn fill_screen(&self) {
        let what = self.imp().full_screen.borrow().clone();
        if let Some(what) = what {
            what();
        }
    }

    /// Says on the button whether the screen is filled.
    pub(crate) fn show_full_screen(&self, on: bool) {
        self.imp().fills_screen.set(on);
        let tip = if on { "Leave Full Screen" } else { "Full Screen" };
        self.imp().parts().full.set_tooltip_text(Some(tip));
    }

    /// Takes the usual players' keys anywhere in `window`, which is the
    /// video's own.
    pub(crate) fn take_keys_of(&self, window: &impl IsA<gtk::Widget>) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = self.downgrade();
        keys.connect_key_pressed(move |keys, key, _, state| {
            use gtk::gdk::ModifierType;
            let Some(player) = weak.upgrade() else { return glib::Propagation::Proceed };
            let here = keys.widget().is_some_and(|window| player.is_ancestor(&window));
            let with = state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SUPER_MASK);
            if here && !with && !player.imp().held.get() && player.key(key) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        window.add_controller(keys);
    }

    /// Does what `key` does in a video player; false if it does nothing.
    fn key(&self, key: gtk::gdk::Key) -> bool {
        use gtk::gdk::Key;
        // Out of the full screen whatever is shown.
        if key == Key::Escape && self.imp().fills_screen.get() {
            self.fill_screen();
            return true;
        }
        let Some(stream) = self.media_stream().filter(|_| !self.imp().hands_off.get()) else {
            return false;
        };
        let seek = |by: i64| {
            if stream.is_seekable() {
                stream.seek((stream.timestamp() + by).clamp(0, stream.duration()));
            }
        };
        let volume = |by: f64| {
            let volume = (loudness(&stream) + by).clamp(0.0, most_volume(&stream));
            set_loudness(&stream, volume);
            stream.set_muted(volume <= 0.0);
            if volume > 0.0 {
                choose_volume(volume);
            }
        };
        match key {
            Key::space | Key::k | Key::K => self.content_clicked(),
            Key::Left => seek(-KEY_SEEK),
            Key::Right => seek(KEY_SEEK),
            Key::j | Key::J => seek(-2 * KEY_SEEK),
            Key::l | Key::L => seek(2 * KEY_SEEK),
            Key::Up => volume(KEY_VOLUME),
            Key::Down => volume(-KEY_VOLUME),
            Key::m | Key::M => self.toggle_mute(),
            Key::f | Key::F | Key::F11 if self.imp().full_screen.borrow().is_some() => self.fill_screen(),
            _ => return false,
        }
        true
    }

    /// For demos: as if the pointer were over it.
    pub(crate) fn hover(&self) {
        self.imp().hovered.set(true);
        self.poke();
    }

    /// Whether the controls are showing.
    pub(crate) fn controls_shown(&self) -> bool {
        self.imp().parts().bar.reveals_child()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_plays_pauses_and_replays() {
        assert_eq!(click_action(false, false), Click::Play);
        assert_eq!(click_action(true, false), Click::Pause);
        // Ended: from the start, whatever `playing` says.
        assert_eq!(click_action(false, true), Click::Replay);
        assert_eq!(click_action(true, true), Click::Replay);
    }

    #[test]
    fn the_play_button_says_what_a_click_does() {
        assert_eq!(play_icon(false, true).0, "media-playlist-repeat-symbolic");
        assert_eq!(play_icon(true, false).0, "media-playback-pause-symbolic");
        assert_eq!(play_icon(false, false).0, "media-playback-start-symbolic");
    }

    #[test]
    fn the_speaker_shows_how_loud_and_mutes() {
        assert_eq!([0.5, 0.93, 0.97, 1.0, 1.05, 1.07, 1.5].map(held_at_full), [0.5, 0.93, 1.0, 1.0, 1.0, 1.07, 1.5]);
        assert_eq!(volume_icon(1.0, false), ("audio-volume-high-symbolic", "Mute"));
        assert_eq!(volume_icon(0.5, false).0, "audio-volume-medium-symbolic");
        assert_eq!(volume_icon(0.1, false).0, "audio-volume-low-symbolic");
        assert_eq!(volume_icon(1.0, true), ("audio-volume-muted-symbolic", "Unmute"));
        assert_eq!(volume_icon(0.0, false).1, "Unmute");
    }

    #[test]
    fn times_read_as_minutes_and_seconds() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(9_400_000), "0:09");
        assert_eq!(clock(75_000_000), "1:15");
        assert_eq!(clock(3_725_000_000), "1:02:05");
        assert_eq!(clock(-5), "0:00");
    }

    /// A stream that plays and seeks when asked (and decodes nothing).
    mod fake {
        use gtk::glib;
        use gtk::prelude::*;
        use gtk::subclass::prelude::*;

        #[derive(Default)]
        pub struct Stream;

        #[glib::object_subclass]
        impl ObjectSubclass for Stream {
            const NAME: &'static str = "KcTestStream";
            type Type = super::FakeStream;
            type ParentType = gtk::MediaStream;
        }

        impl ObjectImpl for Stream {}
        impl gtk::gdk::subclass::prelude::PaintableImpl for Stream {
            fn snapshot(&self, _: &gtk::gdk::Snapshot, _: f64, _: f64) {}
        }
        impl MediaStreamImpl for Stream {
            fn play(&self) -> bool {
                true
            }
            fn pause(&self) {}
            fn seek(&self, timestamp: i64) {
                self.obj().seek_success();
                self.obj().update(timestamp);
            }
        }
    }

    glib::wrapper! {
        pub struct FakeStream(ObjectSubclass<fake::Stream>)
            @extends gtk::MediaStream,
            @implements gtk::gdk::Paintable;
    }

    /// The controls over a stream: hidden until hovered, a click on the
    /// picture plays, pauses and replays, the speaker mutes.
    #[gtk::test]
    fn clicking_the_video_and_the_speaker_work() {
        if !gtk::is_initialized() {
            return;
        }
        let player = Player::new();
        let stream: FakeStream = glib::Object::new();
        player.set_media_stream(Some(&stream));
        assert!(!player.controls_shown());
        assert_eq!(player.media_stream().as_ref(), Some(stream.upcast_ref::<gtk::MediaStream>()));

        stream.stream_prepared(true, true, true, 10_000_000);
        player.content_clicked();
        assert!(stream.is_playing());
        player.content_clicked();
        assert!(!stream.is_playing());
        stream.stream_ended();
        assert!(stream.is_ended());
        player.content_clicked();
        assert!(!stream.is_ended(), "a click on an ended video plays it again");

        let parts = player.imp().parts();
        parts.mute.emit_clicked();
        assert!(stream.is_muted());
        assert_eq!(parts.mute.icon_name().as_deref(), Some("audio-volume-muted-symbolic"));
        parts.mute.emit_clicked();
        assert!(!stream.is_muted());

        player.set_media_stream(gtk::MediaStream::NONE);
        assert!(player.media_stream().is_none());
    }

    #[gtk::test]
    fn the_keys_work_and_one_video_plays_at_a_time() {
        use gtk::gdk::Key;
        if !gtk::is_initialized() {
            return;
        }
        let new = || {
            let (player, stream) = (Player::new(), glib::Object::new::<FakeStream>());
            player.set_media_stream(Some(&stream));
            stream.stream_prepared(true, true, true, 60_000_000);
            (player, stream)
        };
        let (player, stream) = new();
        assert!(player.key(Key::space) && stream.is_playing());
        assert!(player.key(Key::Right) && stream.timestamp() == KEY_SEEK);
        assert!(player.key(Key::j) && stream.timestamp() == 0, "not before the start");
        assert!(player.key(Key::m) && stream.is_muted());
        assert!(!player.key(Key::a) && !player.key(Key::f), "no full screen here");
        let full = Rc::new(Cell::new(0));
        let count = full.clone();
        player.on_full_screen(move || count.set(count.get() + 1));
        assert!(player.key(Key::f) && full.get() == 1);

        let (other, second) = new();
        second.play();
        assert!(second.is_playing() && !stream.is_playing());
        other.set_hands_off(true);
        assert!(!other.key(Key::space) && second.is_playing(), "the keys are the site's then");
    }

    /// Controls over a widget that shows the video itself: under them, and
    /// the bar above what takes the clicks.
    #[gtk::test]
    fn the_controls_lie_over_a_view() {
        if !gtk::is_initialized() {
            return;
        }
        let (player, view) = (Player::new(), gtk::Label::new(None));
        player.over(&view);
        let parts = player.imp().parts();
        let first = parts.overlay.first_child().unwrap();
        assert_eq!(first, view);
        assert_eq!(first.next_sibling().unwrap(), parts.picture);
        assert_eq!(parts.picture.next_sibling().unwrap(), parts.bar);
    }
}
