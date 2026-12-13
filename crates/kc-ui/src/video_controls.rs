//! The video player used everywhere a video plays (in the chat, the media
//! viewer, a player window): the picture with our own controls over it.
//!
//! - A click anywhere on the picture plays or pauses it, and replays it
//!   once it has ended.
//! - On hover a bar along the bottom (play, time, seek, mute) and a volume
//!   slider at the middle right show, and hide again a moment after the
//!   pointer rests while it plays.
//! - The speaker button mutes and unmutes.
//!
//! GTK's own `GtkVideo` controls could not do these: a click on the picture
//! did nothing, and the volume was a button opening a popover.

use std::cell::{Cell, OnceCell, RefCell};

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// How long the controls stay after the pointer last moved, while playing.
const LINGER: std::time::Duration = std::time::Duration::from_millis(2000);

thread_local! {
    /// The volume last chosen: each video starts at it.
    static VOLUME: Cell<f64> = const { Cell::new(1.0) };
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

/// The speaker button's icon and tooltip at `volume` (0 to 1).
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
    volume: gtk::Scale,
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
    let bar = gtk::Revealer::new();
    bar.set_transition_type(gtk::RevealerTransitionType::Crossfade);
    bar.set_child(Some(&row));
    bar.set_valign(gtk::Align::End);
    bar.set_margin_start(8);
    bar.set_margin_end(8);
    bar.set_margin_bottom(8);

    // Volume: up is louder.
    let volume = gtk::Scale::with_range(gtk::Orientation::Vertical, 0.0, 1.0, 0.05);
    volume.set_inverted(true);
    volume.set_draw_value(false);
    volume.set_size_request(-1, 96);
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

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&picture));
    overlay.add_overlay(&bar);
    overlay.add_overlay(&side);

    // A click on the picture plays, pauses or replays.
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_PRIMARY);
    let weak = player.downgrade();
    click.connect_released(move |gesture, presses, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        if presses == 1
            && let Some(player) = weak.upgrade()
        {
            player.content_clicked();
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
            player.show_controls(false);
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
        if let Some(stream) = weak.upgrade().and_then(|player| player.media_stream()) {
            if stream.is_muted() || stream.volume() <= 0.0 {
                if stream.volume() <= 0.0 {
                    stream.set_volume(VOLUME.get().max(0.5));
                }
                stream.set_muted(false);
            } else {
                stream.set_muted(true);
            }
        }
    });
    let weak = player.downgrade();
    volume.connect_change_value(move |_, _, value| {
        let value = value.clamp(0.0, 1.0);
        if let Some(stream) = weak.upgrade().and_then(|player| player.media_stream()) {
            stream.set_volume(value);
            stream.set_muted(value <= 0.0);
        }
        if value > 0.0 {
            VOLUME.set(value);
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

    Parts { picture, overlay, bar, side, play, position, seek, length, mute, volume }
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
        parts.length.set_label(&clock(duration));
        if !self.seeking.get() {
            parts.seek.set_value(stream.timestamp() as f64);
            self.position_label(stream.timestamp());
        }
        let (icon, tip) = volume_icon(stream.volume(), stream.is_muted());
        if parts.mute.icon_name().as_deref() != Some(icon) {
            parts.mute.set_icon_name(icon);
            parts.mute.set_tooltip_text(Some(tip));
        }
        let shown = if stream.is_muted() { 0.0 } else { stream.volume() };
        if (parts.volume.value() - shown).abs() > 0.001 {
            parts.volume.set_value(shown);
        }
        // A prepared stream with no sound has nothing to turn up.
        let sound = !stream.is_prepared() || stream.has_audio();
        parts.mute.set_visible(sound);
        parts.side.set_visible(sound);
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
        let Some(stream) = stream else {
            return;
        };
        stream.set_volume(VOLUME.get());
        let mut handlers = Vec::new();
        for property in ["playing", "ended", "timestamp", "duration", "volume", "muted", "seekable", "prepared"] {
            let weak = self.downgrade();
            handlers.push(stream.connect_notify_local(Some(property), move |_, spec| {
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
        if !imp.hovered.get() {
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
                    if !player.imp().seeking.get() {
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
        parts.picture.set_cursor_from_name(Some(if shown { "pointer" } else { "none" }));
    }

    /// For demos: as if the pointer were over it.
    pub(crate) fn hover(&self) {
        self.imp().hovered.set(true);
        self.poke();
    }

    /// Whether the controls are showing (for tests).
    #[cfg(test)]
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
}
