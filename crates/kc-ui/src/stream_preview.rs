//! Go Live previews: the still Discord keeps of each stream, seen without
//! being in the call. Resting the pointer on someone LIVE in the channel
//! list shows theirs beside the row; a stream tile not being watched shows
//! it behind its button.
//!
//! The web client asks for a preview each time one is shown; here an
//! answer is reused for [`FRESH_FOR`], so running the pointer up and down
//! the list does not ask again and again.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;

use crate::shell::AppState;

/// How long a preview's address (or its absence) is reused. Discord
/// replaces a stream's still every few minutes.
const FRESH_FOR: Duration = Duration::from_secs(30);
/// How long "it has none" is reused: a stream just started gets one within
/// seconds.
const MISSING_FOR: Duration = Duration::from_secs(2);
/// When a stream's tile without a still asks again, after each answer.
const ASK_AGAIN: [u64; 5] = [2, 3, 5, 10, 30];

fn fresh(asked: &Instant, url: &Option<String>) -> bool {
    asked.elapsed() < if url.is_some() { FRESH_FOR } else { MISSING_FOR }
}

/// How long the pointer rests on a row before its preview shows.
const HOVER_DELAY: Duration = Duration::from_millis(350);

/// The popover's picture, 16:9.
const PREVIEW_SIZE: (i32, i32) = (288, 162);

type Waiter = Box<dyn FnOnce(&Rc<AppState>, Option<&str>)>;

thread_local! {
    /// Each stream key's preview address (`None`: it has none), and when
    /// Discord was asked.
    static KNOWN: RefCell<HashMap<String, (Instant, Option<String>)>> = RefCell::default();
    /// Who waits on a request already on its way, by stream key.
    static WAITING: RefCell<HashMap<String, Vec<Waiter>>> = RefCell::default();
}

impl AppState {
    /// Calls `done` with where `key`'s preview is, or `None` when the stream
    /// has none (yet) or it cannot be fetched.
    fn stream_preview_url(self: &Rc<Self>, key: &str, done: impl FnOnce(&Rc<AppState>, Option<&str>) + 'static) {
        let known = KNOWN.with_borrow(|known| {
            known
                .get(key)
                .filter(|(asked, url)| fresh(asked, url))
                .map(|(_, url)| url.clone())
        });
        if let Some(url) = known {
            done(self, url.as_deref());
            return;
        }
        let first = WAITING.with_borrow_mut(|waiting| {
            let entry = waiting.entry(key.to_owned()).or_default();
            entry.push(Box::new(done));
            entry.len() == 1
        });
        if !first {
            return;
        }
        let Some((_, http, _)) = self.active() else {
            self.stream_preview_answered(key.to_owned(), None);
            return;
        };
        let asked = key.to_owned();
        self.spawn(
            async move { http.stream_preview(&asked).await },
            {
                let key = key.to_owned();
                move |app, result| {
                    let url = match result {
                        Ok(url) => Some(url),
                        Err(error) => {
                            tracing::debug!(%error, "no stream preview");
                            None
                        }
                    };
                    app.stream_preview_answered(key, url);
                }
            },
        );
    }

    fn stream_preview_answered(self: &Rc<Self>, key: String, url: Option<String>) {
        KNOWN.with_borrow_mut(|known| {
            known.retain(|_, (asked, url)| fresh(asked, url));
            known.insert(key.clone(), (Instant::now(), url.clone()));
        });
        let waiters = WAITING.with_borrow_mut(|waiting| waiting.remove(&key)).unwrap_or_default();
        for done in waiters {
            done(self, url.as_deref());
        }
    }

    /// Fills `picture` with `key`'s preview; `missing` runs instead when
    /// there is none to show.
    pub(crate) fn fill_stream_preview(
        self: &Rc<Self>,
        key: &str,
        picture: &gtk::Picture,
        missing: impl FnOnce() + 'static,
    ) {
        let picture = picture.downgrade();
        self.stream_preview_url(key, move |app, url| {
            let Some(url) = url else {
                missing();
                return;
            };
            let Some(picture) = picture.upgrade() else {
                return;
            };
            app.images.set_picture(&picture, url);
        });
    }

    /// Fills a stream tile's `picture`, asking again for a while when the
    /// stream has no preview yet (it was just started).
    pub(crate) fn follow_stream_preview(self: &Rc<Self>, key: String, picture: &gtk::Picture, asked: usize) {
        let (app, weak) = (Rc::downgrade(self), picture.downgrade());
        self.fill_stream_preview(&key.clone(), picture, move || {
            let Some(wait) = ASK_AGAIN.get(asked) else {
                return;
            };
            glib::timeout_add_local_once(Duration::from_secs(*wait), move || {
                if let (Some(app), Some(picture)) = (app.upgrade(), weak.upgrade()) {
                    app.follow_stream_preview(key, &picture, asked + 1);
                }
            });
        });
    }

    /// Shows `key`'s preview beside `row` while the pointer rests on it.
    pub(crate) fn attach_stream_preview(self: &Rc<Self>, row: &impl IsA<gtk::Widget>, key: String, name: &str) {
        let row = row.as_ref();
        // Each enter and leave starts a new turn; a timer from an earlier
        // turn does nothing.
        let turn = Rc::new(Cell::new(0u64));
        let shown: Rc<RefCell<Option<gtk::Popover>>> = Rc::default();
        let hide = {
            let shown = shown.clone();
            move || {
                // Taken first: closing runs the popover's handler, which
                // looks at `shown` too.
                let popover = shown.borrow_mut().take();
                if let Some(popover) = popover {
                    popover.popdown();
                }
            }
        };

        let motion = gtk::EventControllerMotion::new();
        let app = self.clone();
        let name = name.to_owned();
        let (enter_turn, enter_shown) = (turn.clone(), shown.clone());
        motion.connect_enter(move |motion, _, _| {
            let this_turn = enter_turn.get() + 1;
            enter_turn.set(this_turn);
            let Some(row) = motion.widget() else {
                return;
            };
            let row = row.downgrade();
            let (app, key, name, turn, shown) =
                (app.clone(), key.clone(), name.clone(), enter_turn.clone(), enter_shown.clone());
            glib::timeout_add_local_once(HOVER_DELAY, move || {
                let Some(row) = row.upgrade() else {
                    return;
                };
                if turn.get() != this_turn || !row.is_mapped() || shown.borrow().is_some() {
                    return;
                }
                let popover = app.stream_preview_popover(&row, &key, &name);
                let gone = shown.clone();
                popover.connect_closed(move |popover| {
                    gone.borrow_mut().take_if(|shown| *shown == *popover);
                    popover.unparent();
                });
                *shown.borrow_mut() = Some(popover.clone());
                popover.popup();
            });
        });
        let (leave_turn, leave_hide) = (turn.clone(), hide.clone());
        motion.connect_leave(move |_| {
            leave_turn.set(leave_turn.get() + 1);
            // Not while GTK still tells who the pointer left: the preview is
            // among them if the pointer was on it. And not if it came back.
            let (turn, hide, left) = (leave_turn.clone(), leave_hide.clone(), leave_turn.get());
            glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                if turn.get() == left {
                    hide();
                }
                glib::ControlFlow::Break
            });
        });
        row.add_controller(motion);
        // A redraw of the list takes the row away under the pointer.
        row.connect_unmap(move |_| {
            turn.set(turn.get() + 1);
            hide();
        });
    }

    fn stream_preview_popover(self: &Rc<Self>, row: &gtk::Widget, key: &str, name: &str) -> gtk::Popover {
        let popover = gtk::Popover::new();
        popover.set_parent(row);
        popover.set_position(gtk::PositionType::Right);
        popover.set_has_arrow(false);
        // It only shows something: it takes no focus and leaves with the pointer.
        popover.set_autohide(false);
        popover.set_can_focus(false);
        popover.set_can_target(false);
        popover.add_css_class("kc-stream-preview");

        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let frame = gtk::Overlay::new();
        frame.add_css_class("kc-stream-preview-frame");
        frame.set_overflow(gtk::Overflow::Hidden);
        frame.set_size_request(PREVIEW_SIZE.0, PREVIEW_SIZE.1);

        let spinner = crate::widgets::loader(28);
        frame.set_child(Some(&spinner));

        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        frame.add_overlay(&picture);
        // The spinner gives way to the picture once it has something.
        let waiting = spinner.downgrade();
        picture.connect_paintable_notify(move |picture| {
            if picture.paintable().is_some()
                && let Some(spinner) = waiting.upgrade()
            {
                spinner.set_visible(false);
            }
        });

        let live = gtk::Label::new(Some("LIVE"));
        live.add_css_class("kc-badge");
        live.set_halign(gtk::Align::Start);
        live.set_valign(gtk::Align::Start);
        live.set_margin_start(6);
        live.set_margin_top(6);
        frame.add_overlay(&live);
        content.append(&frame);

        let caption = gtk::Label::new(Some(&format!("{name} is streaming")));
        caption.add_css_class("caption-heading");
        caption.set_xalign(0.0);
        caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
        caption.set_max_width_chars(36);
        content.append(&caption);
        popover.set_child(Some(&content));

        let (spinner, frame_ref) = (spinner.downgrade(), frame.downgrade());
        self.fill_stream_preview(key, &picture, move || {
            if let (Some(spinner), Some(frame)) = (spinner.upgrade(), frame_ref.upgrade()) {
                spinner.set_visible(false);
                let none = gtk::Label::new(Some("No preview yet"));
                none.add_css_class("dim-label");
                none.set_halign(gtk::Align::Center);
                none.set_valign(gtk::Align::Center);
                frame.add_overlay(&none);
            }
        });
        popover
    }
}

// -- our own Go Live's preview -------------------------------------------

/// The size Discord's web client sends a preview at.
const OWN_PREVIEW_SIZE: (i32, i32) = (512, 288);

/// Our stream's preview, per account: the stream's key, and its upload.
#[derive(Default)]
struct OwnStream {
    key: String,
    /// An upload is on its way.
    sending: bool,
    /// The newest still waiting for it to finish (older ones are dropped).
    next: Option<Vec<u8>>,
}

thread_local! {
    static OWN_STREAMS: RefCell<HashMap<crate::session::AccountId, OwnStream>> = RefCell::default();
}

/// The picture chosen to stand in for our stream (a 512×288 JPEG).
fn custom_picture_path() -> Option<std::path::PathBuf> {
    kc_core::paths::config_dir().ok().map(|dir| dir.join("stream-preview.jpg"))
}

fn custom_picture() -> Option<Vec<u8>> {
    std::fs::read(custom_picture_path()?).ok()
}

/// `bytes` (any picture GdkPixbuf or the WebP decoder reads) cropped to
/// 16:9 about its middle, as a preview-sized JPEG. Transparency is black.
fn preview_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    use gtk::gdk_pixbuf::InterpType;
    let pixbuf = crate::upload_compress::Source::decode(bytes)?.pixbuf();
    let (width, height) = (pixbuf.width(), pixbuf.height());
    let (crop_width, crop_height) = if width * 9 > height * 16 {
        (height * 16 / 9, height)
    } else {
        (width, width * 9 / 16)
    };
    let cropped = pixbuf.new_subpixbuf(
        (width - crop_width) / 2,
        (height - crop_height) / 2,
        crop_width.max(1),
        crop_height.max(1),
    );
    let (out_width, out_height) = OWN_PREVIEW_SIZE;
    let scaled = cropped.composite_color_simple(
        out_width,
        out_height,
        InterpType::Bilinear,
        255,
        64,
        0xff00_0000,
        0xff00_0000,
    )?;
    scaled.save_to_bufferv("jpeg", &[("quality", "85")]).ok()
}

impl AppState {
    /// A still of our Go Live arrived: it becomes the stream's preview,
    /// unless a picture of our own is to be shown instead.
    pub(crate) fn own_stream_preview(self: &Rc<Self>, account: crate::session::AccountId, key: String, still: Vec<u8>) {
        OWN_STREAMS.with_borrow_mut(|streams| {
            let stream = streams.entry(account).or_default();
            if stream.key != key {
                *stream = OwnStream { key, ..OwnStream::default() };
            }
        });
        let custom = self.capture.borrow().custom_stream_preview.then(custom_picture).flatten();
        self.send_own_preview(account, custom.unwrap_or(still));
    }

    /// Our Go Live ended.
    pub(crate) fn own_stream_ended(&self, account: crate::session::AccountId) {
        OWN_STREAMS.with_borrow_mut(|streams| streams.remove(&account));
    }

    /// One upload at a time per stream; a still that comes meanwhile waits,
    /// replacing any that already waited.
    fn send_own_preview(self: &Rc<Self>, account: crate::session::AccountId, jpeg: Vec<u8>) {
        let key = OWN_STREAMS.with_borrow_mut(|streams| {
            let stream = streams.get_mut(&account)?;
            if stream.sending {
                stream.next = Some(jpeg.clone());
                return None;
            }
            stream.sending = true;
            Some(stream.key.clone())
        });
        let Some(key) = key else {
            return;
        };
        let http = self
            .model
            .borrow()
            .sessions
            .get(&account)
            .map(|session| session.http.clone());
        let Some(http) = http else {
            self.own_stream_ended(account);
            return;
        };
        self.spawn(
            async move { http.upload_stream_preview(&key, &jpeg).await },
            move |app, result| {
                if let Err(error) = result {
                    tracing::warn!(%error, "could not send the stream preview");
                }
                let next = OWN_STREAMS.with_borrow_mut(|streams| {
                    let stream = streams.get_mut(&account)?;
                    stream.sending = false;
                    stream.next.take()
                });
                if let Some(next) = next {
                    app.send_own_preview(account, next);
                }
            },
        );
    }

    /// The preview setting or picture changed: streams running now show
    /// the change at once (the picture, or a fresh still).
    fn own_preview_setting_changed(self: &Rc<Self>) {
        let accounts: Vec<_> = OWN_STREAMS.with_borrow(|streams| streams.keys().copied().collect());
        let custom = self.capture.borrow().custom_stream_preview.then(custom_picture).flatten();
        for account in accounts {
            match &custom {
                Some(picture) => self.send_own_preview(account, picture.clone()),
                None => {
                    let _ = self
                        .cmd_tx
                        .try_send(crate::session::Command::RefreshStreamPreview { account });
                }
            }
        }
    }

    /// Settings → Video: what people see when they hover our Go Live.
    pub(crate) fn stream_preview_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        use libadwaita::prelude::*;
        let group = adw::PreferencesGroup::new();
        group.set_title("Stream Preview");
        group.set_description(Some(
            "What people see when they hover your Go Live without watching it. Normally a still of your stream, sent as it starts and every five minutes.",
        ));

        let switch = adw::SwitchRow::new();
        crate::settings_panel::mark_declared(&switch, "custom_stream_preview");
        switch.set_title("Use My Own Picture");
        switch.set_subtitle("Show the picture below instead of your stream");
        let has_picture = custom_picture_path().is_some_and(|path| path.exists());
        switch.set_active(self.capture.borrow().custom_stream_preview);
        switch.set_sensitive(has_picture);
        let app = self.clone();
        switch.connect_active_notify(move |row| {
            let active = row.is_active();
            app.update_prefs(|prefs| prefs.custom_stream_preview = active);
            app.own_preview_setting_changed();
        });
        group.add(&switch);

        let row = adw::ActionRow::new();
        row.set_title("Picture");
        let thumbnail = gtk::Picture::new();
        thumbnail.set_content_fit(gtk::ContentFit::Cover);
        thumbnail.set_can_shrink(true);
        thumbnail.set_size_request(96, 54);
        thumbnail.set_valign(gtk::Align::Center);
        thumbnail.add_css_class("kc-stream-preview-frame");
        thumbnail.set_overflow(gtk::Overflow::Hidden);
        row.add_prefix(&thumbnail);
        let show = {
            let (row, thumbnail) = (row.clone(), thumbnail.clone());
            move || {
                let texture = custom_picture_path()
                    .filter(|path| path.exists())
                    .and_then(|path| gtk::gdk::Texture::from_filename(path).ok());
                row.set_subtitle(if texture.is_some() {
                    "Cropped to 16:9"
                } else {
                    "None chosen"
                });
                thumbnail.set_visible(texture.is_some());
                // The row's box for prefixes keeps its margin while empty,
                // which set this title in from the one above.
                if let Some(prefixes) = thumbnail.parent() {
                    prefixes.set_visible(texture.is_some());
                }
                thumbnail.set_paintable(texture.as_ref());
            }
        };
        show();

        let choose = gtk::Button::with_label("Choose…");
        choose.set_valign(gtk::Align::Center);
        let app = self.clone();
        let (chosen_switch, chosen_show) = (switch.clone(), show.clone());
        choose.connect_clicked(move |button| {
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Stream Preview Picture");
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Pictures"));
            for mime in ["image/png", "image/jpeg", "image/gif", "image/webp"] {
                filter.add_mime_type(mime);
            }
            let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            dialog.set_filters(Some(&filters));
            let window = button.root().and_downcast::<gtk::Window>();
            let (app, switch, show) = (app.clone(), chosen_switch.clone(), chosen_show.clone());
            crate::file_picker::open(&dialog, window.as_ref(), move |result| {
                let Ok(file) = result else {
                    return;
                };
                glib::spawn_future_local(async move {
                    let saved = match file.load_bytes_future().await {
                        Ok((bytes, _)) => preview_jpeg(&bytes)
                            .ok_or_else(|| "That file is not a picture Kubecord can read".to_owned())
                            .and_then(|jpeg| {
                                let path = custom_picture_path()
                                    .ok_or_else(|| "No settings folder to keep it in".to_owned())?;
                                if let Some(dir) = path.parent() {
                                    kc_core::paths::ensure_dir(dir).map_err(|error| error.to_string())?;
                                }
                                std::fs::write(&path, jpeg).map_err(|error| error.to_string())
                            }),
                        Err(error) => Err(error.to_string()),
                    };
                    if let Err(error) = saved {
                        app.set_status(&format!("Could not use that picture: {error}"));
                        return;
                    }
                    show();
                    switch.set_sensitive(true);
                    if switch.is_active() {
                        app.own_preview_setting_changed();
                    } else {
                        // Choosing a picture is asking for it to be used.
                        switch.set_active(true);
                    }
                });
            });
        });
        row.add_suffix(&choose);

        let remove = gtk::Button::from_icon_name("user-trash-symbolic");
        remove.add_css_class("flat");
        remove.set_valign(gtk::Align::Center);
        remove.set_tooltip_text(Some("Remove the Picture"));
        let app = self.clone();
        let (removed_switch, removed_show) = (switch.clone(), show.clone());
        remove.connect_clicked(move |_| {
            if let Some(path) = custom_picture_path() {
                let _ = std::fs::remove_file(path);
            }
            removed_show();
            if removed_switch.is_active() {
                // Its handler puts the stream's own still back.
                removed_switch.set_active(false);
            } else {
                app.own_preview_setting_changed();
            }
            removed_switch.set_sensitive(false);
        });
        row.add_suffix(&remove);
        group.add(&row);
        group
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gdk_pixbuf::{Colorspace, Pixbuf};

    #[test]
    fn a_chosen_picture_becomes_a_preview_sized_jpeg() {
        // Tall and with transparency: cropped to 16:9 and flattened.
        let pixbuf = Pixbuf::new(Colorspace::Rgb, true, 8, 300, 900).unwrap();
        pixbuf.fill(0x3366_cc80);
        let png = pixbuf.save_to_bufferv("png", &[]).unwrap();
        let jpeg = preview_jpeg(&png).unwrap();
        let back = Pixbuf::from_stream(
            &gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from(&jpeg)),
            gtk::gio::Cancellable::NONE,
        )
        .unwrap();
        assert_eq!((back.width(), back.height()), OWN_PREVIEW_SIZE);
        assert!(!back.has_alpha());
    }

    #[test]
    fn what_is_not_a_picture_is_refused() {
        assert!(preview_jpeg(b"not a picture").is_none());
    }
}
