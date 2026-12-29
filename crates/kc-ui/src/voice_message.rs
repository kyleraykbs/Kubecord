//! Voice messages: a player in the message (play, pause, click the waveform
//! to jump), and recording one from the message box's menu. Audio files play
//! with the same engine, with a seek bar and their volume.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_media::voice_message::{Clip, Player, Recorder};
use kc_core::Snowflake;
use kc_state::{Attachment, permissions};

use crate::shell::AppState;
use crate::video_controls::{choose_volume, chosen_volume, volume_icon};
use crate::widgets::{icon_button, label};

/// The longest voice message Discord takes. A longer recording is sent as
/// several.
const LONGEST_SECS: f64 = 20.0 * 60.0;
/// How long before that a pause is taken to split at, instead of a word.
const LOOK_FOR_PAUSE_SECS: f64 = 30.0;

/// The longest part of a recording that may be sent where files may have
/// `upload_limit` bytes (they are recorded at 64 kbit/s).
fn longest_part(upload_limit: usize) -> f64 {
    LONGEST_SECS.min(upload_limit as f64 * 0.95 / 8000.0)
}

/// Whether to go on in another part: at the first pause (the last 0.3 s
/// quiet) near the end of this one, or else at its end.
fn is_part_full(elapsed: f64, longest: f64, peaks: &[f32]) -> bool {
    let quiet = peaks.len() >= 3 && peaks[peaks.len() - 3..].iter().all(|&peak| peak < 0.03);
    // A second to spare, since the time is looked at now and then.
    elapsed >= longest - 1.0 || (quiet && elapsed >= longest - LOOK_FOR_PAUSE_SECS.min(longest / 4.0))
}
const PLAY_ICON: &str = "media-playback-start-symbolic";
const PAUSE_ICON: &str = "media-playback-pause-symbolic";

/// "0:07", "12:34".
fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Draws `levels` (0-255) as rounded bars across `area`, those before
/// `played` (0.0-1.0) in the accent colour.
fn draw_waveform(area: &gtk::DrawingArea, cr: &gtk::cairo::Context, width: i32, height: i32, levels: &[u8], played: f64) {
    let foreground = area.color();
    let accent = gtk::gdk::RGBA::new(0.35, 0.55, 1.0, 1.0);
    let bars = ((width as f64) / 4.0).floor().max(1.0) as usize;
    let (width, height) = (f64::from(width), f64::from(height));
    for bar in 0..bars {
        let level = if levels.is_empty() {
            0.0
        } else {
            let index = bar * levels.len() / bars;
            f64::from(levels[index.min(levels.len() - 1)]) / 255.0
        };
        let tall = (level * (height - 2.0)).max(2.0);
        let x = bar as f64 * width / bars as f64;
        let colour = if (bar as f64 + 0.5) / bars as f64 <= played { accent } else { foreground };
        cr.set_source_rgba(
            f64::from(colour.red()),
            f64::from(colour.green()),
            f64::from(colour.blue()),
            if (bar as f64 + 0.5) / bars as f64 <= played { 1.0 } else { 0.45 },
        );
        cr.rectangle(x, (height - tall) / 2.0, 2.0, tall);
        let _ = cr.fill();
    }
}

/// The seek bar of an audio file.
struct Bar {
    scale: gtk::Scale,
    /// When the user last moved it: it stays there until the sound is, too.
    moved: Cell<Option<Instant>>,
    /// Where it is to go, once it rests there.
    wanted: Cell<Option<f64>>,
    /// Where it last went.
    went: Cell<Option<f64>>,
}

/// How long the seek bar rests before the sound goes there: each move of a
/// drag, and of a click that is not quite still, began the sound anew.
const REST: Duration = Duration::from_millis(60);

/// One player, of a voice message or an audio file, shared by its widgets.
struct Playback {
    url: String,
    /// In seconds; 0 while not known.
    duration: Cell<f64>,
    player: RefCell<Option<Player>>,
    /// The share played, for drawing.
    played: Cell<f64>,
    loading: Cell<bool>,
    muted: Cell<bool>,
    /// [`Self::follow`] is under way.
    following: Cell<bool>,
    button: gtk::Button,
    /// A voice message's waveform.
    area: Option<gtk::DrawingArea>,
    /// An audio file's seek bar.
    bar: Option<Bar>,
    app: Weak<AppState>,
    time: gtk::Label,
}

thread_local! {
    /// The one playing now (starting another pauses it).
    static PLAYING: RefCell<Weak<Playback>> = const { RefCell::new(Weak::new()) };
}

impl Playback {
    fn show(&self) {
        let playing = self.player.borrow().as_ref().is_some_and(Player::is_playing);
        self.button.set_icon_name(if playing { PAUSE_ICON } else { PLAY_ICON });
        self.button.set_tooltip_text(Some(if playing { "Pause" } else { "Play" }));
        let position = self.player.borrow().as_ref().map_or(0.0, Player::position);
        if let Some(bar) = &self.bar {
            let whole = self.player.borrow().as_ref().and_then(Player::duration).unwrap_or(self.duration.get());
            self.time.set_text(&if whole > 0.0 {
                format!("{}/{}", clock(position), clock(whole))
            } else {
                clock(position)
            });
            if bar.moved.get().is_none_or(|at| at.elapsed() > Duration::from_millis(300)) {
                bar.scale.set_value(self.played.get());
            }
        } else {
            self.time.set_text(&if playing || position > 0.0 {
                clock(position)
            } else {
                clock(self.duration.get())
            });
        }
        if let Some(area) = &self.area {
            area.queue_draw();
        }
    }

    /// Plays as loud as chosen.
    fn hear(&self) {
        if let Some(player) = self.player.borrow().as_ref() {
            player.set_volume(if self.muted.get() { 0.0 } else { chosen_volume() });
        }
    }

    fn pause(&self) {
        if let Some(player) = self.player.borrow_mut().as_mut() {
            player.pause();
        }
        self.show();
    }

    /// Follows the playback until it stops.
    fn follow(self: &Rc<Self>) {
        if self.following.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(me) = me.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let (failed, playing, position, duration) = {
                let mut player = me.player.borrow_mut();
                let Some(player) = player.as_mut() else {
                    me.following.set(false);
                    return glib::ControlFlow::Break;
                };
                let failed = player.poll().err();
                (failed, player.is_playing(), player.position(), player.duration().unwrap_or(me.duration.get()))
            };
            if let (Some(error), Some(app)) = (failed, me.app.upgrade()) {
                app.set_status(&format!("Could not play this: {error}"));
            }
            if duration > 0.0 {
                me.played.set((position / duration).clamp(0.0, 1.0));
            }
            me.show();
            if playing {
                glib::ControlFlow::Continue
            } else {
                me.following.set(false);
                glib::ControlFlow::Break
            }
        });
    }

    fn start(self: &Rc<Self>) {
        let previous = PLAYING.with_borrow(Weak::upgrade);
        if let Some(previous) = previous.filter(|previous| !Rc::ptr_eq(previous, self)) {
            previous.pause();
        }
        PLAYING.with_borrow_mut(|playing| *playing = Rc::downgrade(self));
        if let Some(player) = self.player.borrow_mut().as_mut() {
            player.play();
        }
        // Another player's slider may have been moved since.
        self.hear();
        self.show();
        self.follow();
    }
}

/// The speaker of a player: a click turns the sound off and on, and over it a
/// slider for how loud (as loud as videos; the choice is kept).
fn speaker_button(playback: &Rc<Playback>) -> gtk::Box {
    // Holds both: a slider inside the button would press it, too.
    let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    holder.set_valign(gtk::Align::Center);
    let speaker = icon_button("audio-volume-high-symbolic", "Mute");
    speaker.set_valign(gtk::Align::Center);
    let show = |speaker: &gtk::Button, playback: &Playback| {
        let (icon, tip) = volume_icon(chosen_volume(), playback.muted.get());
        speaker.set_icon_name(icon);
        speaker.update_property(&[gtk::accessible::Property::Label(tip)]);
        playback.hear();
    };
    speaker.set_tooltip_text(None);
    show(&speaker, playback);
    let target = Rc::downgrade(playback);
    speaker.connect_clicked(move |speaker| {
        if let Some(playback) = target.upgrade() {
            playback.muted.set(!playback.muted.get());
            show(speaker, &playback);
        }
    });

    // Made when the pointer comes, gone when it leaves both.
    let open: Rc<RefCell<Option<gtk::Popover>>> = Rc::default();
    // Over the speaker, and over the slider: entering one may be told before
    // leaving the other.
    let inside: Rc<[Cell<bool>; 2]> = Rc::default();
    let leave: Rc<dyn Fn(usize)> = {
        let (open, inside) = (open.clone(), inside.clone());
        Rc::new(move |which| {
            inside[which].set(false);
            let (open, inside) = (open.clone(), inside.clone());
            glib::timeout_add_local_once(Duration::from_millis(250), move || {
                if inside.iter().all(|inside| !inside.get())
                    && let Some(popover) = open.take()
                {
                    popover.popdown();
                    popover.unparent();
                }
            });
        })
    };
    let hover = gtk::EventControllerMotion::new();
    {
        let (open, inside, leave) = (open.clone(), inside.clone(), leave.clone());
        let target = Rc::downgrade(playback);
        let button = speaker.downgrade();
        hover.connect_enter(move |hover, _, _| {
            inside[0].set(true);
            let (Some(holder), Some(speaker), Some(playback)) = (hover.widget(), button.upgrade(), target.upgrade()) else {
                return;
            };
            if open.borrow().is_some() {
                return;
            }
            let volume = crate::video_controls::volume_scale();
            volume.update_property(&[gtk::accessible::Property::Label("Volume")]);
            volume.set_value(if playback.muted.get() { 0.0 } else { chosen_volume() });
            let (target, button) = (Rc::downgrade(&playback), speaker.downgrade());
            volume.connect_value_changed(move |volume| {
                if let (Some(playback), Some(button)) = (target.upgrade(), button.upgrade()) {
                    playback.muted.set(volume.value() <= 0.0);
                    // Silent is off, not a choice for the next one.
                    if volume.value() > 0.0 {
                        choose_volume(volume.value());
                    }
                    show(&button, &playback);
                }
            });
            let popover = gtk::Popover::new();
            popover.add_css_class("kc-volume-popover");
            popover.set_autohide(false);
            popover.set_position(gtk::PositionType::Top);
            popover.set_child(Some(&volume));
            popover.set_parent(&holder);
            let over = gtk::EventControllerMotion::new();
            let stay = inside.clone();
            over.connect_enter(move |_, _, _| stay[1].set(true));
            let leave = leave.clone();
            over.connect_leave(move |_| leave(1));
            popover.add_controller(over);
            popover.popup();
            open.replace(Some(popover));
        });
    }
    let left = leave.clone();
    hover.connect_leave(move |_| left(0));
    holder.append(&speaker);
    holder.add_controller(hover);
    holder.connect_unmap(move |_| {
        inside.iter().for_each(|inside| inside.set(false));
        if let Some(popover) = open.take() {
            popover.unparent();
        }
    });
    holder
}

impl AppState {
    /// A voice message's player card.
    pub(crate) fn voice_message_widget(self: &Rc<Self>, attachment: &Attachment) -> gtk::Widget {
        let card = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        card.add_css_class("kc-voice-message");
        card.set_halign(gtk::Align::Start);
        card.set_margin_top(2);

        let button = icon_button(PLAY_ICON, "Play");
        button.add_css_class("circular");
        button.remove_css_class("flat");
        button.add_css_class("suggested-action");
        button.set_valign(gtk::Align::Center);
        card.append(&button);

        let area = gtk::DrawingArea::new();
        area.set_content_width(220);
        area.set_content_height(28);
        area.set_valign(gtk::Align::Center);
        area.set_cursor_from_name(Some("pointer"));
        area.set_tooltip_text(Some("Click to jump"));
        card.append(&area);

        let duration = attachment.duration_secs.unwrap_or(0.0);
        let time = label(&clock(duration), &["caption", "numeric"]);
        time.set_width_chars(5);
        card.append(&time);

        let url = if attachment.url.is_empty() { attachment.proxy_url.clone() } else { attachment.url.clone() };

        // Saving it, as any attachment: a button, and Download on a
        // right-click of the card.
        let download = icon_button(
            crate::widgets::first_icon(&["folder-download-symbolic", "document-save-symbolic"]),
            "Download",
        );
        download.add_css_class("kc-download");
        download.set_valign(gtk::Align::Center);
        let app = self.clone();
        let (save_url, filename) = (url.clone(), attachment.filename.clone());
        download.connect_clicked(move |_| app.download_attachment(&save_url, &filename));
        card.append(&download);
        let menu = gtk::GestureClick::new();
        menu.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let (save_url, filename) = (url.clone(), attachment.filename.clone());
        menu.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let Some(anchor) = gesture.widget() else {
                return;
            };
            let popover = gtk::Popover::new();
            let item = crate::menu::menu_item("Download", false);
            let inner = popover.clone();
            let app_item = app.clone();
            let (url, name) = (save_url.clone(), filename.clone());
            item.connect_clicked(move |_| {
                inner.popdown();
                app_item.download_attachment(&url, &name);
            });
            let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
            items.add_css_class("kc-menu");
            items.append(&item);
            popover.set_child(Some(&items));
            app.anchor_popover(&popover, &anchor, x, y);
            popover.popup();
        });
        card.add_controller(menu);
        let playback = Rc::new(Playback {
            url,
            duration: Cell::new(duration),
            player: RefCell::new(None),
            played: Cell::new(0.0),
            loading: Cell::new(false),
            muted: Cell::new(false),
            following: Cell::new(false),
            button: button.clone(),
            area: Some(area.clone()),
            bar: None,
            app: Rc::downgrade(self),
            time,
        });

        let levels = attachment.waveform_levels();
        let weak = Rc::downgrade(&playback);
        area.set_draw_func(move |area, cr, width, height| {
            let played = weak.upgrade().map_or(0.0, |playback| playback.played.get());
            draw_waveform(area, cr, width, height, &levels, played);
        });

        self.play_with(&button, &playback, "ogg");
        card.insert_child_after(&speaker_button(&playback), Some(&playback.time));

        let click = gtk::GestureClick::new();
        let app = self.clone();
        let target = playback.clone();
        click.connect_pressed(move |gesture, _, x, _| {
            let width = f64::from(gesture.widget().map_or(1, |widget| widget.width()).max(1));
            let fraction = (x / width).clamp(0.0, 1.0);
            target.played.set(fraction);
            let loaded = target.player.borrow().is_some();
            if loaded {
                if let Some(player) = target.player.borrow_mut().as_mut() {
                    player.seek(fraction);
                }
                target.start();
            } else {
                app.load_audio(&target, "ogg", Some(fraction));
            }
        });
        area.add_controller(click);

        // Keeps the player as long as its card is shown.
        unsafe {
            card.set_data("kc-playback", playback);
        }
        card.upcast()
    }

    /// Play downloads the file first (once), then plays it.
    fn play_with(self: &Rc<Self>, button: &gtk::Button, playback: &Rc<Playback>, extension: &str) {
        let app = Rc::downgrade(self);
        // The player holds its button: held back here, neither would go.
        let target = Rc::downgrade(playback);
        let extension = extension.to_owned();
        button.connect_clicked(move |_| {
            let (Some(app), Some(target)) = (app.upgrade(), target.upgrade()) else {
                return;
            };
            let playing = target.player.borrow().as_ref().is_some_and(Player::is_playing);
            if playing {
                target.pause();
            } else if target.player.borrow().is_some() {
                target.start();
            } else {
                app.load_audio(&target, &extension, None);
            }
        });
    }

    /// The player under an audio file's name: play, how far, a bar to jump
    /// with, and the volume.
    pub(crate) fn audio_player(self: &Rc<Self>, attachment: &Attachment) -> gtk::Widget {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.add_css_class("kc-audio");
        let button = icon_button(PLAY_ICON, "Play");
        button.set_valign(gtk::Align::Center);
        row.append(&button);
        let time = label(&clock(0.0), &["caption", "numeric"]);
        // Room for the length, so that the bar stays when it comes.
        time.set_width_chars(9);
        row.append(&time);
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        scale.set_size_request(210, -1);
        scale.set_valign(gtk::Align::Center);
        scale.update_property(&[gtk::accessible::Property::Label("Position")]);
        row.append(&scale);

        let url = if attachment.url.is_empty() { attachment.proxy_url.clone() } else { attachment.url.clone() };
        let extension: String = attachment
            .filename
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_lowercase())
            .filter(|extension| (1..=5).contains(&extension.len()) && extension.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or_else(|| "audio".to_owned());
        let playback = Rc::new(Playback {
            url,
            duration: Cell::new(attachment.duration_secs.unwrap_or(0.0)),
            player: RefCell::new(None),
            played: Cell::new(0.0),
            loading: Cell::new(false),
            muted: Cell::new(false),
            following: Cell::new(false),
            button: button.clone(),
            area: None,
            bar: Some(Bar { scale: scale.clone(), moved: Cell::new(None), wanted: Cell::new(None), went: Cell::new(None) }),
            app: Rc::downgrade(self),
            time,
        });
        self.play_with(&button, &playback, &extension);

        self.show_length(&playback, &extension, attachment.size, &row);
        let app = Rc::downgrade(self);
        let target = Rc::downgrade(&playback);
        scale.connect_change_value(move |scale, _, value| {
            let (Some(app), Some(target)) = (app.upgrade(), target.upgrade()) else {
                return glib::Propagation::Proceed;
            };
            let fraction = value.clamp(0.0, 1.0);
            target.played.set(fraction);
            let Some(bar) = &target.bar else { return glib::Propagation::Proceed };
            // The same place still, but for a shaky hand.
            let near = 1.5 / f64::from(scale.width().max(1));
            let there = bar.moved.get().is_some_and(|at| at.elapsed() < Duration::from_secs(1))
                && bar.wanted.get().or(bar.went.get()).is_some_and(|last| (last - fraction).abs() < near);
            if there {
                return glib::Propagation::Proceed;
            }
            bar.moved.set(Some(Instant::now()));
            let waiting = bar.wanted.replace(Some(fraction)).is_some();
            if !waiting {
                let extension = extension.clone();
                glib::timeout_add_local(REST / 3, move || {
                    let Some(bar) = &target.bar else { return glib::ControlFlow::Break };
                    if bar.moved.get().is_some_and(|at| at.elapsed() < REST) {
                        return glib::ControlFlow::Continue;
                    }
                    let Some(fraction) = bar.wanted.take() else { return glib::ControlFlow::Break };
                    bar.went.set(Some(fraction));
                    bar.moved.set(Some(Instant::now()));
                    let loaded = target.player.borrow_mut().as_mut().map(|player| player.seek(fraction)).is_some();
                    if loaded {
                        target.show();
                    } else {
                        app.load_audio(&target, &extension, Some(fraction));
                    }
                    glib::ControlFlow::Break
                });
            }
            glib::Propagation::Proceed
        });

        row.append(&speaker_button(&playback));
        // Keeps the player as long as its card is there.
        // SAFETY: never read back, and dropped with the row.
        unsafe {
            row.set_data("kc-playback", playback);
        }
        row.upcast()
    }

    /// Says how long the file is before it is played: a small one is fetched
    /// once it is on screen (a larger one only when played).
    fn show_length(&self, playback: &Rc<Playback>, extension: &str, size: u64, row: &gtk::Box) {
        const SMALL: u64 = 8 << 20;
        playback.show();
        if playback.duration.get() > 0.0 || size > SMALL {
            return;
        }
        let (images, extension) = (self.images.clone(), extension.to_owned());
        let target = Rc::downgrade(playback);
        let asked = Cell::new(false);
        row.connect_map(move |_| {
            let Some(playback) = target.upgrade().filter(|_| !asked.replace(true)) else {
                return;
            };
            let target = target.clone();
            images.file(&playback.url, &extension, move |path| {
                let Some(path) = path else { return };
                glib::spawn_future_local(async move {
                    let length = gtk::gio::spawn_blocking(move || kc_media::voice_message::length(&path)).await;
                    if let (Ok(Some(length)), Some(playback)) = (length, target.upgrade()) {
                        playback.duration.set(length);
                        playback.show();
                    }
                });
            });
        });
    }

    fn load_audio(self: &Rc<Self>, playback: &Rc<Playback>, extension: &str, at: Option<f64>) {
        if playback.loading.replace(true) {
            return;
        }
        playback.button.set_sensitive(false);
        playback.button.set_child(Some(&adw::Spinner::new()));
        let app = self.clone();
        let target = playback.clone();
        self.images.file(&playback.url, extension, move |path| {
            target.loading.set(false);
            target.button.set_sensitive(true);
            let opened = path.ok_or_else(|| "download failed".to_owned()).and_then(|path| {
                Player::open(&path).map_err(|error| error.to_string())
            });
            match opened {
                Ok(mut player) => {
                    if let Some(fraction) = at {
                        player.seek(fraction);
                    }
                    target.player.replace(Some(player));
                    target.hear();
                    target.start();
                }
                Err(error) => {
                    target.show();
                    app.set_status(&format!("Could not play this: {error}"));
                }
            }
        });
    }

    /// Whether voice messages may be sent in the open channel.
    pub(crate) fn can_send_voice_messages(&self) -> bool {
        self.with_session(|session| {
            let channel = session.selected_channel?;
            Some(session.store.read(|state| {
                let private = state.channels.get(&channel).is_some_and(|channel| channel.guild_id.is_none());
                state.can_send(channel)
                    && (private
                        || state.permissions_in(channel) & permissions::SEND_VOICE_MESSAGES != 0)
            }))
        })
        .flatten()
        .unwrap_or(false)
    }

    /// Records a voice message: the message box gives way to a bar with
    /// the time, a live waveform, Cancel and Send.
    pub(crate) fn record_voice_message(self: &Rc<Self>) {
        let Some((channel_id, reply_to)) =
            self.with_session(|session| session.selected_channel.map(|channel| (channel, session.reply_to))).flatten()
        else {
            return;
        };
        let recorder = match Recorder::start() {
            Ok(recorder) => Rc::new(RefCell::new(Some(recorder))),
            Err(error) => {
                self.set_status(&format!("Could not record: {error}"));
                return;
            }
        };
        let Some(parent) = self.composer_box.parent().and_downcast::<gtk::Box>() else {
            return;
        };

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        bar.add_css_class("kc-composer");
        bar.add_css_class("kc-recording");
        bar.set_height_request(self.composer_box.height().max(44));
        let cancel = icon_button("user-trash-symbolic", "Discard");
        cancel.add_css_class("circular");
        cancel.set_valign(gtk::Align::Center);
        cancel.set_margin_start(6);
        bar.append(&cancel);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("kc-recording-dot");
        dot.set_valign(gtk::Align::Center);
        bar.append(&dot);
        let time = label("0:00", &["numeric"]);
        bar.append(&time);
        let area = gtk::DrawingArea::new();
        area.set_hexpand(true);
        area.set_content_height(28);
        area.set_valign(gtk::Align::Center);
        bar.append(&area);
        let send = icon_button(
            crate::widgets::first_icon(&["paper-plane-symbolic", "kc-send-symbolic"]),
            "Send Voice Message",
        );
        send.add_css_class("circular");
        send.remove_css_class("flat");
        send.add_css_class("suggested-action");
        send.set_valign(gtk::Align::Center);
        send.set_margin_end(6);
        bar.append(&send);

        parent.insert_child_after(&bar, Some(&self.composer_box));
        self.composer_box.set_visible(false);

        // The live waveform: the latest stretch, newest at the right.
        let live = recorder.clone();
        let earlier: Rc<RefCell<Vec<f32>>> = Rc::default();
        let kept = earlier.clone();
        area.set_draw_func(move |area, cr, width, height| {
            let mut peaks = kept.borrow().clone();
            peaks.extend(live.borrow().as_ref().map(Recorder::peaks).unwrap_or_default());
            let fit = (width / 4).max(1) as usize;
            let recent = &peaks[peaks.len().saturating_sub(fit)..];
            let levels: Vec<u8> = recent.iter().map(|peak| (peak.sqrt() * 255.0).min(255.0) as u8).collect();
            // Bars fill from the left until the recording is wider than the bar.
            let mut padded = levels;
            padded.resize(fit, 0);
            draw_waveform(area, cr, width, height, &padded, 0.0);
        });

        // Parts that are full already, sent with the last one.
        let parts: Rc<RefCell<Vec<Clip>>> = Rc::default();
        let done: Rc<dyn Fn(bool)> = {
            let (app, recorder, bar) = (self.clone(), recorder.clone(), bar.clone());
            let parts = parts.clone();
            Rc::new(move |keep: bool| {
                let Some(recorder) = recorder.borrow_mut().take() else {
                    return;
                };
                parent.remove(&bar);
                app.composer_box.set_visible(true);
                app.composer.grab_focus();
                if !keep {
                    return;
                }
                let mut clips = parts.take();
                match recorder.finish() {
                    Ok(clip) if clip.duration_secs >= 0.5 => clips.push(clip),
                    Ok(_) if clips.is_empty() => app.set_status("Too short to send"),
                    Ok(_) => {}
                    Err(error) => app.set_status(&format!("Could not record: {error}")),
                }
                if clips.is_empty() {
                    return;
                }
                if reply_to.is_some() {
                    app.cancel_context();
                }
                app.send_voice_clips(channel_id, clips, reply_to);
            })
        };

        {
            let done = done.clone();
            cancel.connect_clicked(move |_| done(false));
        }
        {
            let done = done.clone();
            send.connect_clicked(move |_| done(true));
        }
        let keys = gtk::EventControllerKey::new();
        {
            let done = done.clone();
            keys.connect_key_pressed(move |_, key, _, _| match key {
                gtk::gdk::Key::Escape => {
                    done(false);
                    glib::Propagation::Stop
                }
                gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter => {
                    done(true);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            });
        }
        bar.add_controller(keys);
        send.grab_focus();

        let app = self.clone();
        // Demos split sooner.
        let longest = std::env::var("KUBECORD_DEMO_VOICE_PART")
            .ok()
            .and_then(|seconds| seconds.parse().ok())
            .unwrap_or_else(|| longest_part(self.upload_limit()));
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let (elapsed, failed, full) = match recorder.borrow().as_ref() {
                Some(recorder) => (
                    recorder.elapsed(),
                    recorder.failed(),
                    is_part_full(recorder.elapsed(), longest, &recorder.peaks()),
                ),
                None => return glib::ControlFlow::Break,
            };
            if let Some(error) = failed {
                app.set_status(&format!("Could not record: {error}"));
                // What was recorded before is not lost with it.
                done(!parts.borrow().is_empty());
                return glib::ControlFlow::Break;
            }
            let before: f64 = parts.borrow().iter().map(|part| part.duration_secs).sum();
            time.set_text(&clock(before + elapsed));
            area.queue_draw();
            if full {
                // The next part starts before this one ends: nothing said
                // meanwhile is missed.
                match Recorder::start() {
                    Ok(next) => {
                        let full = recorder.borrow_mut().replace(next);
                        // For the picture only: the last of it is enough.
                        if let Some(full) = &full {
                            let peaks = full.peaks();
                            earlier.replace(peaks[peaks.len().saturating_sub(1000)..].to_vec());
                        }
                        match full.map(Recorder::finish) {
                            Some(Ok(clip)) => parts.borrow_mut().push(clip),
                            Some(Err(error)) => app.set_status(&format!("Could not record: {error}")),
                            None => {}
                        }
                        let count = parts.borrow().len() + 1;
                        tracing::info!(count, before = before + elapsed, "the recording goes on in another part");
                        time.set_tooltip_text(Some(&format!("Will be sent as {count} voice messages")));
                    }
                    Err(error) => {
                        app.set_status(&format!("Could not record on: {error}"));
                        done(true);
                        return glib::ControlFlow::Break;
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    /// Sends the parts of a recording one after the other. If one fails, that
    /// and the rest are kept to try again.
    fn send_voice_clips(self: &Rc<Self>, channel_id: Snowflake, clips: Vec<Clip>, reply_to: Option<Snowflake>) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        self.set_status(if clips.len() > 1 { "Sending voice messages…" } else { "Sending voice message…" });
        self.spawn(
            async move {
                let mut left = clips;
                let mut reply_to = reply_to;
                while let Some(clip) = left.first() {
                    let sent = http
                        .send_voice_message(channel_id, clip.ogg.clone(), clip.duration_secs, &clip.waveform, reply_to)
                        .await;
                    if let Err(error) = sent {
                        return Err((error.to_string(), left, reply_to));
                    }
                    left.remove(0);
                    // Only the first answers the message.
                    reply_to = None;
                }
                Ok(())
            },
            move |app, result| {
                app.set_status("");
                let Err((error, left, reply_to)) = result else {
                    return;
                };
                let dialog = adw::AlertDialog::new(Some("Could Not Send the Voice Message"), Some(&error));
                dialog.add_responses(&[("discard", "Discard"), ("retry", "Try Again")]);
                dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
                dialog.set_response_appearance("retry", adw::ResponseAppearance::Suggested);
                dialog.set_default_response(Some("retry"));
                dialog.set_close_response("discard");
                let left = RefCell::new(left);
                let again = app.clone();
                dialog.connect_response(Some("retry"), move |_, _| {
                    again.send_voice_clips(channel_id, left.take(), reply_to);
                });
                dialog.present(Some(&app.window));
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_recording_is_split_at_a_pause_near_the_limit() {
        let (loud, quiet) = ([0.5; 9], [0.5, 0.5, 0.01, 0.0, 0.02]);
        assert_eq!(longest_part(10 << 20), LONGEST_SECS);
        assert!(longest_part(8 << 20) < LONGEST_SECS, "the file would be too big before");
        assert!(!is_part_full(600.0, 1200.0, &quiet), "pauses before that are part of it");
        assert!(!is_part_full(1180.0, 1200.0, &loud));
        assert!(is_part_full(1180.0, 1200.0, &quiet));
        assert!(is_part_full(1199.0, 1200.0, &loud), "no pause: in time all the same");
    }

    #[test]
    fn clock_reads_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(7.4), "0:07");
        assert_eq!(clock(754.0), "12:34");
    }
}
