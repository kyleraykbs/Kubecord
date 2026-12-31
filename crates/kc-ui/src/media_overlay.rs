//! The in-window media viewer (Settings → Features → Open Media in the
//! Window): a picture, GIF or video from the chat opened over the main
//! window, as on Discord. The window behind is dimmed and slightly
//! blurred; the media is fitted to most of it (never enlarged past its own
//! size until zoomed). Top left, who posted it and when; top right, a pill
//! of actions (zoom, open in the browser, pop out to the separate viewer,
//! save, more, close). The other media of the same message are a Left /
//! Right away, with a counter. Pictures zoom like the separate viewer
//! (wheel about the pointer, pinch, double-click, drag to pan); videos play
//! with GTK's controls; GIFs animate. A click outside the media, or
//! Escape, closes it.
//!
//! Media widgets in the chat are marked with what they show
//! ([`mark_item`]), and message bodies with whose message it is
//! ([`mark_owner`]), so a click can find its message's other media.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::User;

use crate::image_viewer::{Viewer, zoomable};
use crate::media_menu::MediaLinks;
use crate::shell::AppState;
use crate::widgets::{icon_button, open_uri};

const ITEM_KEY: &str = "kc-media-item";
const OWNER_KEY: &str = "kc-media-owner";
const FRAME_CLASS: &str = "kc-media-frame";

/// Room kept free around the fitted media, each side: the bars above it and
/// the arrows beside it.
const INSET: (f64, f64) = (80.0, 72.0);
/// How long the viewer takes to fade in or out (none with Animations off).
const FADE_MS: u32 = 160;
/// The arrows hide when the pointer has been still this long.
const NAV_LINGER_MS: u64 = 1800;

/// What a piece of media in the chat is, to the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemKind {
    Image,
    /// A real animated GIF.
    AnimatedGif,
    /// A GIF that is a short video (gifv): looping, muted.
    GifVideo,
    /// A video file, played with controls.
    Video,
}

/// One piece of media as the viewer opens it.
pub(crate) struct MediaItem {
    pub kind: ItemKind,
    /// The media itself: the original image or GIF, or the video file.
    pub url: String,
    /// A still already in memory, shown while `url` loads ("" for none).
    pub preview: String,
    /// Its own size, when the message says it.
    pub size: Option<(u32, u32)>,
    /// Open, copy and save.
    pub links: MediaLinks,
    /// A spoiler's cover is up (it is left out until revealed).
    pub hidden: Option<Rc<Cell<bool>>>,
}

impl MediaItem {
    fn hidden(&self) -> bool {
        self.hidden.as_ref().is_some_and(|hidden| hidden.get())
    }
}

/// Whose message the media is in.
pub(crate) struct MediaOwner {
    pub author: User,
    pub guild: Option<Snowflake>,
    /// The message's ISO 8601 time.
    pub timestamp: String,
}

/// Marks `frame` as showing `item`.
pub(crate) fn mark_item(frame: &impl IsA<gtk::Widget>, item: MediaItem) {
    frame.add_css_class(FRAME_CLASS);
    // SAFETY: always stored and read as `Rc<MediaItem>` under this key.
    unsafe {
        frame.set_data(ITEM_KEY, Rc::new(item));
    }
}

/// Marks a message body as `owner`'s, for the media in it.
pub(crate) fn mark_owner(body: &impl IsA<gtk::Widget>, owner: MediaOwner) {
    // SAFETY: always stored and read as `Rc<MediaOwner>` under this key.
    unsafe {
        body.set_data(OWNER_KEY, Rc::new(owner));
    }
}

/// Whether `frame` can be opened in the viewer.
pub(crate) fn is_item(frame: &gtk::Widget) -> bool {
    item_of(frame).is_some()
}

/// What `frame` shows.
pub(crate) fn url_of(frame: &gtk::Widget) -> Option<String> {
    item_of(frame).map(|item| item.url.clone())
}

/// Whether `frame` shows the media at `url`. What follows the `?` is only
/// the link's signature, which an edited message has anew.
pub(crate) fn shows(frame: &gtk::Widget, url: &str) -> bool {
    item_of(frame).is_some_and(|item| item.url.split('?').next() == url.split('?').next())
}

fn item_of(widget: &gtk::Widget) -> Option<Rc<MediaItem>> {
    // SAFETY: see `mark_item`.
    unsafe {
        widget
            .data::<Rc<MediaItem>>(ITEM_KEY)
            .map(|item| item.as_ref().clone())
    }
}

fn owner_of(widget: &gtk::Widget) -> Option<Rc<MediaOwner>> {
    // SAFETY: see `mark_owner`.
    unsafe {
        widget
            .data::<Rc<MediaOwner>>(OWNER_KEY)
            .map(|owner| owner.as_ref().clone())
    }
}

/// The media frames under `root`, in order (not looking inside a frame).
fn frames_under(root: &gtk::Widget, found: &mut Vec<gtk::Widget>) {
    let mut child = root.first_child();
    while let Some(widget) = child {
        if widget.has_css_class(FRAME_CLASS) {
            found.push(widget.clone());
        } else {
            frames_under(&widget, found);
        }
        child = widget.next_sibling();
    }
}

/// The size `media` is shown at in `area`: fitted, never enlarged.
pub(crate) fn fitted_size(media: (f64, f64), area: (f64, f64)) -> (f64, f64) {
    let scale = crate::image_viewer::fit_scale(media, area);
    (
        (media.0 * scale).round().max(1.0),
        (media.1 * scale).round().max(1.0),
    )
}

/// "Today at 2:03 PM", "Yesterday at 2:03 PM", or the date and time.
fn posted_at(iso: &str) -> String {
    let local = glib::DateTime::from_iso8601(iso, None)
        .ok()
        .and_then(|time| time.to_local().ok());
    let now = glib::DateTime::now_local().ok();
    match (local, now) {
        (Some(time), Some(now))
            if (time.year(), time.day_of_year()) == (now.year(), now.day_of_year()) =>
        {
            format!("Today at {}", crate::content::clock_of(&time, false))
        }
        _ => crate::content::format_time(iso),
    }
}

thread_local! {
    /// The viewer open over the window (one at a time).
    static OPEN: RefCell<Option<Rc<MediaOverlay>>> = const { RefCell::new(None) };
}

/// What the viewer shows of the current item.
enum Stage {
    Picture(Rc<Viewer>),
    Video {
        frame: gtk::Overlay,
        video: crate::video_controls::Player,
    },
}

struct MediaOverlay {
    app: Weak<AppState>,
    /// The window's own overlay the viewer is in, or would be with no dialog
    /// open.
    page: gtk::Overlay,
    /// What is dimmed under it, and out of the keyboard's reach.
    behind: Vec<glib::WeakRef<gtk::Widget>>,
    root: gtk::Overlay,
    /// Holds the stage, under the bars.
    slot: gtk::Box,
    counter: gtk::Label,
    zoom: gtk::Button,
    pop: gtk::Button,
    save: gtk::Button,
    items: Vec<Rc<MediaItem>>,
    index: Cell<usize>,
    stage: RefCell<Option<Stage>>,
    /// What had the keyboard before it opened.
    focus_before: Option<glib::WeakRef<gtk::Widget>>,
    closing: Cell<bool>,
    /// Hides the arrows once the pointer rests.
    linger: RefCell<Option<glib::SourceId>>,
    fade: RefCell<Option<adw::TimedAnimation>>,
    /// Done once it closes.
    after: RefCell<Option<Box<dyn FnOnce()>>>,
    /// A video that comes from the chat, for the first item.
    arriving: RefCell<Option<crate::video_controls::Player>>,
}

impl AppState {
    /// Whether media opens over the window rather than in one of its own.
    pub(crate) fn media_in_window(&self) -> bool {
        self.capture.borrow().media_in_window
    }

    /// Opens the media `frame` shows (see [`mark_item`]) over the window,
    /// with the rest of its message's media a Left/Right away. False when
    /// `frame` is not marked or the window has no room for it.
    pub(crate) fn open_media_overlay(self: &Rc<Self>, frame: &gtk::Widget) -> bool {
        self.open_media_overlay_with(frame, None)
    }

    /// The same, with `video` (out of its place in the chat) carrying on in it.
    pub(crate) fn open_media_overlay_with(self: &Rc<Self>, frame: &gtk::Widget, video: Option<crate::video_controls::Player>) -> bool {
        let Some(clicked) = item_of(frame) else {
            return false;
        };
        let Some(page) = self.window.content().and_downcast::<gtk::Overlay>() else {
            return false;
        };
        // The message it is in, and its other media (spoilers still
        // covered left out).
        let mut message = frame.parent();
        while let Some(widget) = &message {
            if owner_of(widget).is_some() {
                break;
            }
            message = widget.parent();
        }
        let owner = message.as_ref().and_then(owner_of);
        let mut items = Vec::new();
        let mut index = 0;
        if let Some(message) = &message {
            let mut frames = Vec::new();
            frames_under(message, &mut frames);
            for widget in frames {
                if &widget == frame {
                    index = items.len();
                    items.push(clicked.clone());
                } else if let Some(item) = item_of(&widget).filter(|item| !item.hidden()) {
                    items.push(item);
                }
            }
        }
        if items.is_empty() {
            items.push(clicked);
            index = 0;
        }

        self.present_overlay(page, items, index, owner.as_deref(), video, None);
        true
    }

    /// Opens one picture that is in no message (an avatar) over the window;
    /// `after` is done once it closes. False when the window has no room.
    pub(crate) fn open_picture_overlay(self: &Rc<Self>, item: MediaItem, after: impl FnOnce() + 'static) -> bool {
        let Some(page) = self.window.content().and_downcast::<gtk::Overlay>() else {
            return false;
        };
        self.present_overlay(page, vec![Rc::new(item)], 0, None, None, Some(Box::new(after)));
        true
    }

    fn present_overlay(
        self: &Rc<Self>,
        page: gtk::Overlay,
        items: Vec<Rc<MediaItem>>,
        index: usize,
        owner: Option<&MediaOwner>,
        video: Option<crate::video_controls::Player>,
        after: Option<Box<dyn FnOnce()>>,
    ) {
        close_now();
        let overlay = MediaOverlay::build(self, page, items, owner);
        overlay.after.replace(after);
        overlay.arriving.replace(video);
        OPEN.with_borrow_mut(|open| *open = Some(overlay.clone()));
        overlay.show(index);
        overlay.appear();
    }

    /// Development aid: the open viewer's zoom, Left/Right and Pop Out.
    pub(crate) fn demo_media_overlay(&self, action: &str) {
        let Some(overlay) = OPEN.with_borrow(|open| open.clone()) else {
            eprintln!("demo: no media viewer open");
            return;
        };
        match action {
            "next" => overlay.step(1),
            "prev" => overlay.step(-1),
            "zoom" => overlay.zoom.emit_clicked(),
            "pop" => overlay.pop.emit_clicked(),
            "close" => overlay.close(),
            _ => {}
        }
        let stage = match &*overlay.stage.borrow() {
            Some(Stage::Picture(viewer)) => format!("picture zoomed={}", viewer.zoomed()),
            Some(Stage::Video { frame, .. }) => {
                format!("video {}x{}", frame.width(), frame.height())
            }
            None => "nothing".to_owned(),
        };
        eprintln!(
            "demo: media viewer {action}: item {} of {}, {stage}",
            overlay.index.get() + 1,
            overlay.items.len()
        );
    }
}

/// Closes an open viewer as its button does (demos).
pub(crate) fn close_open() {
    if let Some(overlay) = OPEN.with_borrow(|open| open.clone()) {
        overlay.close();
    }
}

/// Whether a viewer is open, or still fading out.
pub(crate) fn is_open() -> bool {
    OPEN.with_borrow(|open| open.is_some())
}

/// Where libadwaita puts the window's dialogs: each child of it has all of
/// the window, the last on top.
fn dialog_layer(page: &gtk::Overlay) -> Option<gtk::Widget> {
    std::iter::successors(page.parent(), |widget| widget.parent()).find(|widget| widget.type_().name() == "AdwDialogHost")
}

fn children(widget: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> {
    std::iter::successors(widget.first_child(), |child| child.next_sibling())
}

/// Closes an open viewer at once (another is opening).
fn close_now() {
    if let Some(overlay) = OPEN.with_borrow(|open| open.clone()) {
        overlay.close();
        let fade = overlay.fade.borrow().clone();
        if let Some(fade) = fade {
            fade.skip();
        }
    }
}

impl MediaOverlay {
    fn build(
        app: &Rc<AppState>,
        page: gtk::Overlay,
        items: Vec<Rc<MediaItem>>,
        owner: Option<&MediaOwner>,
    ) -> Rc<Self> {
        let root = gtk::Overlay::new();
        root.add_css_class("kc-media-viewer");
        root.set_focusable(true);
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_opacity(0.0);
        let scrim = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        scrim.add_css_class("kc-media-scrim");
        scrim.set_hexpand(true);
        scrim.set_vexpand(true);
        root.set_child(Some(&scrim));

        let slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        slot.set_hexpand(true);
        slot.set_vexpand(true);
        root.add_overlay(&slot);

        // Who posted it, and when.
        if let Some(owner) = owner {
            root.add_overlay(&owner_header(app, owner));
        }

        // The actions.
        let pill = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        pill.add_css_class("kc-media-pill");
        pill.set_halign(gtk::Align::End);
        pill.set_valign(gtk::Align::Start);
        pill.set_margin_top(14);
        pill.set_margin_end(16);
        let zoom = icon_button("zoom-in-symbolic", "Zoom");
        let open = icon_button("web-browser-symbolic", "Open in Browser");
        let pop = icon_button("window-new-symbolic", "Pop Out");
        let save = icon_button("document-save-symbolic", "Save");
        let more = icon_button("view-more-symbolic", "More");
        let close = icon_button("window-close-symbolic", "Close (Esc)");
        for button in [&zoom, &open, &pop, &save, &more] {
            pill.append(button);
        }
        let divider = gtk::Separator::new(gtk::Orientation::Vertical);
        divider.set_margin_top(6);
        divider.set_margin_bottom(6);
        pill.append(&divider);
        pill.append(&close);
        root.add_overlay(&pill);

        // Between the message's media.
        let prev = icon_button("go-previous-symbolic", "Previous (←)");
        let next = icon_button("go-next-symbolic", "Next (→)");
        for (button, align) in [(&prev, gtk::Align::Start), (&next, gtk::Align::End)] {
            button.add_css_class("circular");
            button.add_css_class("kc-media-nav");
            button.set_halign(align);
            button.set_valign(gtk::Align::Center);
            button.set_margin_start(16);
            button.set_margin_end(16);
            button.set_visible(items.len() > 1);
            root.add_overlay(button);
        }
        let counter = gtk::Label::new(None);
        counter.add_css_class("kc-media-counter");
        counter.add_css_class("numeric");
        counter.set_halign(gtk::Align::Center);
        counter.set_valign(gtk::Align::End);
        counter.set_margin_bottom(18);
        counter.set_can_target(false);
        counter.set_visible(items.len() > 1);
        root.add_overlay(&counter);

        let mut behind: Vec<gtk::Widget> = vec![app.stack.clone().upcast()];
        let dialogs = dialog_layer(&page).filter(|_| app.window.visible_dialog().is_some());
        if let Some(layer) = &dialogs {
            behind.extend(children(layer).filter(|child| child.is::<adw::Dialog>()));
        }
        let focus_before = GtkWindowExt::focus(&app.window).map(|widget| widget.downgrade());
        let overlay = Rc::new(Self {
            app: Rc::downgrade(app),
            page: page.clone(),
            behind: behind.iter().map(|widget| widget.downgrade()).collect(),
            root: root.clone(),
            slot: slot.clone(),
            counter,
            zoom: zoom.clone(),
            pop: pop.clone(),
            save: save.clone(),
            items,
            index: Cell::new(0),
            stage: RefCell::new(None),
            focus_before,
            closing: Cell::new(false),
            linger: RefCell::new(None),
            fade: RefCell::new(None),
            after: RefCell::new(None),
            arriving: RefCell::new(None),
        });

        let weak = Rc::downgrade(&overlay);
        let act = move |action: fn(&Rc<MediaOverlay>, &gtk::Button)| {
            let weak = weak.clone();
            move |button: &gtk::Button| {
                if let Some(overlay) = weak.upgrade() {
                    action(&overlay, button);
                }
            }
        };
        zoom.connect_clicked(act(|overlay, _| {
            if let Some(Stage::Picture(viewer)) = &*overlay.stage.borrow() {
                viewer.toggle_zoom(viewer.centre());
            }
            overlay.update_zoom_button();
        }));
        open.connect_clicked(act(|overlay, _| {
            if let (Some(app), Some(item)) = (overlay.app.upgrade(), overlay.item()) {
                open_uri(Some(app.window.upcast_ref()), &item.links.link);
            }
        }));
        pop.connect_clicked(act(|overlay, _| overlay.pop_out()));
        save.connect_clicked(act(|overlay, _| {
            if let (Some(app), Some(item)) = (overlay.app.upgrade(), overlay.item())
                && let Some(file) = &item.links.file
            {
                let parent: gtk::Window = app.window.clone().upcast();
                app.save_media(file, item.links.kind, &parent);
            }
        }));
        more.connect_clicked(act(|overlay, button| {
            if let (Some(app), Some(item)) = (overlay.app.upgrade(), overlay.item()) {
                let (x, y) = (f64::from(button.width()) / 2.0, f64::from(button.height()));
                app.show_media_menu(button.upcast_ref(), x, y, &item.links)
                    .popup();
            }
        }));
        close.connect_clicked(act(|overlay, _| overlay.close()));
        prev.connect_clicked(act(|overlay, _| overlay.step(-1)));
        next.connect_clicked(act(|overlay, _| overlay.step(1)));

        // A click outside the media closes (not the end of a drag: the
        // click is cancelled once the pointer moves).
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(&overlay);
        click.connect_released(move |gesture, presses, x, y| {
            if presses != 1 {
                return;
            }
            if let Some(overlay) = weak.upgrade()
                && let Some(slot) = gesture.widget()
                && !overlay.on_media(&slot, (x, y))
            {
                overlay.close();
            }
        });
        slot.add_controller(click);

        // The keyboard, ahead of anything focused in the viewer.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&overlay);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            use gtk::gdk::{Key, ModifierType};
            let Some(overlay) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if modifiers.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let picture = match &*overlay.stage.borrow() {
                Some(Stage::Picture(viewer)) => Some(viewer.clone()),
                _ => None,
            };
            match (key, picture) {
                (Key::Escape, _) => overlay.close(),
                (Key::Left | Key::KP_Left, _) => overlay.step(-1),
                (Key::Right | Key::KP_Right, _) => overlay.step(1),
                (Key::plus | Key::equal | Key::KP_Add, Some(viewer)) => {
                    viewer.zoom_by(crate::image_viewer::STEP, viewer.centre());
                    overlay.update_zoom_button();
                }
                (Key::minus | Key::KP_Subtract, Some(viewer)) => {
                    viewer.zoom_by(1.0 / crate::image_viewer::STEP, viewer.centre());
                    overlay.update_zoom_button();
                }
                (Key::_0 | Key::KP_0, Some(viewer)) => {
                    viewer.fit();
                    overlay.update_zoom_button();
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        root.add_controller(keys);

        // The arrows show while the pointer moves.
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&overlay);
        motion.connect_motion(move |_, _, _| {
            if let Some(overlay) = weak.upgrade() {
                overlay.wake_nav();
            }
        });
        root.add_controller(motion);

        // Over everything in the window but its notices (a "Link copied"
        // still shows). Dialogs (the pinned messages) are over the page, so
        // with one open it goes over them, where each child has all the room.
        page.remove_overlay(&app.notices);
        if let Some(layer) = &dialogs {
            root.insert_before(layer, gtk::Widget::NONE);
            app.notices.insert_before(layer, gtk::Widget::NONE);
        } else {
            page.add_overlay(&root);
            page.add_overlay(&app.notices);
        }
        for widget in &behind {
            widget.add_css_class("kc-media-behind");
            // Tab stays in the viewer.
            widget.set_can_focus(false);
        }
        overlay
    }

    fn item(&self) -> Option<Rc<MediaItem>> {
        self.items.get(self.index.get()).cloned()
    }

    /// Whether `point` (in `slot`'s coordinates) is on the media shown.
    fn on_media(&self, slot: &gtk::Widget, point: (f64, f64)) -> bool {
        match &*self.stage.borrow() {
            Some(Stage::Picture(viewer)) => viewer.contains(point),
            Some(Stage::Video { frame, .. }) => slot
                .compute_point(
                    frame,
                    &gtk::graphene::Point::new(point.0 as f32, point.1 as f32),
                )
                .is_some_and(|inside| {
                    let (x, y) = (f64::from(inside.x()), f64::from(inside.y()));
                    x >= 0.0
                        && y >= 0.0
                        && x <= f64::from(frame.width())
                        && y <= f64::from(frame.height())
                }),
            None => false,
        }
    }

    /// Fades in, and takes the keyboard.
    fn appear(self: &Rc<Self>) {
        let root = self.root.clone();
        let target = adw::CallbackAnimationTarget::new(move |value| root.set_opacity(value));
        let fade = adw::TimedAnimation::new(&self.root, 0.0, 1.0, FADE_MS, target);
        fade.set_easing(adw::Easing::EaseOutCubic);
        fade.play();
        self.fade.replace(Some(fade));
        self.root.grab_focus();
        self.wake_nav();
    }

    /// Shows the arrows until the pointer rests.
    fn wake_nav(self: &Rc<Self>) {
        self.root.add_css_class("kc-media-active");
        if let Some(source) = self.linger.take() {
            source.remove();
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(
            std::time::Duration::from_millis(NAV_LINGER_MS),
            move || {
                if let Some(overlay) = weak.upgrade() {
                    overlay.linger.take();
                    overlay.root.remove_css_class("kc-media-active");
                }
            },
        );
        self.linger.replace(Some(source));
    }

    /// Moves by `delta` through the message's media, round the ends.
    fn step(self: &Rc<Self>, delta: isize) {
        let count = self.items.len() as isize;
        if count < 2 {
            return;
        }
        let index = (self.index.get() as isize + delta).rem_euclid(count) as usize;
        self.show(index);
        self.wake_nav();
    }

    /// Shows item `index`.
    fn show(self: &Rc<Self>, index: usize) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(item) = self.items.get(index).cloned() else {
            return;
        };
        self.teardown();
        self.index.set(index);
        self.counter
            .set_label(&format!("{} / {}", index + 1, self.items.len()));
        let stage = match item.kind {
            ItemKind::Video => self.video_stage(&app, &item),
            _ => self.picture_stage(&app, &item),
        };
        self.stage.replace(Some(stage));
        self.pop.set_sensitive(true);
        self.save.set_sensitive(item.links.file.is_some());
        self.update_zoom_button();
    }

    fn picture_stage(self: &Rc<Self>, app: &Rc<AppState>, item: &MediaItem) -> Stage {
        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Fill);
        picture.add_css_class("kc-media-shown");
        if !item.preview.is_empty() {
            app.images.set_picture(&picture, &item.preview);
        }
        match item.kind {
            ItemKind::AnimatedGif => app.images.set_animated_picture(&picture, &item.url),
            ItemKind::GifVideo => app.play_gif(&picture, &item.url),
            _ => app.images.set_picture(&picture, &item.url),
        }
        app.attach_media_menu(&picture, item.links.clone());
        let viewer = zoomable(&picture);
        viewer.set_layout(item.size, INSET);
        // The zoom button follows wheel and pinch zooms too.
        let weak = Rc::downgrade(self);
        viewer.on_change(move || {
            if let Some(overlay) = weak.upgrade() {
                overlay.update_zoom_button();
            }
        });
        self.slot.append(viewer.widget());
        Stage::Picture(viewer)
    }

    fn video_stage(self: &Rc<Self>, app: &Rc<AppState>, item: &MediaItem) -> Stage {
        let frame = gtk::Overlay::new();
        frame.add_css_class("kc-media-video");
        frame.set_halign(gtk::Align::Center);
        frame.set_valign(gtk::Align::Center);
        frame.set_hexpand(true);
        frame.set_vexpand(true);
        frame.set_overflow(gtk::Overflow::Hidden);
        let poster = gtk::Picture::new();
        poster.set_can_shrink(true);
        poster.set_content_fit(gtk::ContentFit::Contain);
        if !item.preview.is_empty() {
            app.images.set_picture(&poster, &item.preview);
        }
        frame.set_child(Some(&poster));
        let spinner = crate::widgets::loader(48);
        frame.add_overlay(&spinner);

        let arrived = self.arriving.take();
        let video = arrived.clone().unwrap_or_default();
        video.remove_css_class("kc-inline-video");
        video.fit_controls(None);
        video.set_corner(None);
        video.set_halign(gtk::Align::Fill);
        video.set_valign(gtk::Align::Fill);
        frame.add_overlay(&video);
        app.attach_media_menu(&frame, item.links.clone());
        self.slot.append(&frame);
        // Full screen: in a window of its own, and into the chat after it.
        let (viewer, moving) = (Rc::downgrade(self), video.downgrade());
        video.on_full_screen(move || {
            if let (Some(viewer), Some(video)) = (viewer.upgrade(), moving.upgrade())
                && video.media_stream().is_some()
            {
                let (app, link) = (viewer.app.upgrade(), viewer.item().map(|item| item.links.link.clone()));
                viewer.pop_out();
                if let (Some(app), Some(link)) = (app, link) {
                    app.fill_screen_once(&video, &link);
                }
            }
        });

        // Sized from the message, else from the video once it knows.
        let size = item
            .size
            .map(|(width, height)| (f64::from(width), f64::from(height)));
        let laid_out = Cell::new((0, 0, 0, 0));
        let slot = self.slot.downgrade();
        let watched = video.downgrade();
        frame.add_tick_callback(move |frame, _| {
            let (Some(slot), Some(video)) = (slot.upgrade(), watched.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            let intrinsic = video
                .media_stream()
                .map(|stream| (stream.intrinsic_width(), stream.intrinsic_height()))
                .filter(|(width, height)| *width > 0 && *height > 0)
                .map(|(width, height)| (f64::from(width), f64::from(height)));
            let media = match (size, intrinsic) {
                (Some(size), Some(own)) if !crate::image_viewer::same_shape(size, own) => own,
                (Some(size), _) => size,
                (None, own) => own.unwrap_or((1280.0, 720.0)),
            };
            let key = (slot.width(), slot.height(), media.0 as i32, media.1 as i32);
            if key != laid_out.get() && key.0 > 0 && key.1 > 0 {
                laid_out.set(key);
                let area = (
                    (f64::from(key.0) - 2.0 * INSET.0).max(1.0),
                    (f64::from(key.1) - 2.0 * INSET.1).max(1.0),
                );
                let (width, height) = fitted_size(media, area);
                frame.set_size_request(width as i32, height as i32);
            }
            glib::ControlFlow::Continue
        });

        if let Some(stream) = arrived.and_then(|video| video.media_stream()) {
            // It has all it needs already, or shows that it waits.
            spinner.set_visible(!stream.is_prepared() && stream.error().is_none());
            if let Some(stream) = stream.downcast_ref::<crate::media_stream::UriStream>() {
                let shown = spinner.downgrade();
                stream.connect_short(move |short| {
                    if let Some(spinner) = shown.upgrade() {
                        spinner.set_visible(short);
                    }
                });
            }
            let shown = spinner.downgrade();
            stream.connect_prepared_notify(move |_| {
                if let Some(spinner) = shown.upgrade() {
                    spinner.set_visible(false);
                }
            });
            return Stage::Video { frame, video };
        }
        let (url, app, player) = (item.url.clone(), app.clone(), video.downgrade());
        crate::platform::when_media_ready(move || {
            let Some(video) = player.upgrade() else {
                return;
            };
            match crate::media_stream::UriStream::fetched(&app.runtime, &url) {
                Some(stream) => {
                    video.set_media_stream(Some(&stream));
                    let shown = spinner.downgrade();
                    stream.connect_short(move |short| {
                        if let Some(spinner) = shown.upgrade() {
                            spinner.set_visible(short);
                        }
                    });
                    let shown = spinner.downgrade();
                    stream.connect_prepared_notify(move |stream| {
                        if stream.is_prepared()
                            && let Some(spinner) = shown.upgrade()
                        {
                            spinner.set_visible(false);
                        }
                    });
                    let weak = Rc::downgrade(&app);
                    let shown = spinner.downgrade();
                    stream.connect_error_notify(move |stream| {
                        if let Some(error) = stream.error() {
                            if let Some(spinner) = shown.upgrade() {
                                spinner.set_visible(false);
                            }
                            if let Some(app) = weak.upgrade() {
                                app.tell(&format!("Could not play the video: {}", error.message()), 6);
                            }
                        }
                    });
                    stream.play();
                }
                None => {
                    spinner.set_visible(false);
                    app.tell("This video cannot be played here.", 5);
                }
            }
        });
        Stage::Video { frame, video }
    }

    /// Lets the current item go: its video stops, its widgets leave.
    fn teardown(&self) {
        let Some(stage) = self.stage.take() else {
            return;
        };
        match stage {
            Stage::Picture(viewer) => self.slot.remove(viewer.widget()),
            Stage::Video { frame, video } => {
                // Unless it was popped out (the widget moved on, playing).
                if video.parent().as_ref() == Some(frame.upcast_ref()) {
                    if let Some(stream) = video.media_stream() {
                        stream.pause();
                    }
                    video.set_media_stream(gtk::MediaStream::NONE);
                }
                self.slot.remove(&frame);
            }
        }
    }

    fn update_zoom_button(&self) {
        let zoomed = match &*self.stage.borrow() {
            Some(Stage::Picture(viewer)) => {
                self.zoom.set_sensitive(true);
                viewer.zoomed()
            }
            _ => {
                self.zoom.set_sensitive(false);
                false
            }
        };
        let (icon, tip) = if zoomed {
            ("zoom-out-symbolic", "Fit (0)")
        } else {
            ("zoom-in-symbolic", "Zoom (+)")
        };
        if self.zoom.icon_name().as_deref() != Some(icon) {
            self.zoom.set_icon_name(icon);
            self.zoom.set_tooltip_text(Some(tip));
        }
    }

    /// Into the separate viewer: a picture or GIF opens there, a video
    /// moves there (still playing). The in-window viewer closes.
    fn pop_out(self: &Rc<Self>) {
        let (Some(app), Some(item)) = (self.app.upgrade(), self.item()) else {
            return;
        };
        let moving = match &*self.stage.borrow() {
            Some(Stage::Video { frame, video }) if video.media_stream().is_some() => {
                frame.remove_overlay(video);
                Some(video.clone())
            }
            _ => None,
        };
        self.close();
        match moving {
            Some(video) => app.pop_out_chat_video(video, &item.links.link),
            None if item.kind == ItemKind::Video => app.show_video(&item.url, &item.preview),
            None => app.show_image(&item.url, &item.preview),
        }
    }

    /// Fades out and goes.
    fn close(self: &Rc<Self>) {
        if self.closing.replace(true) {
            return;
        }
        // A video stops at once; the rest fades with the viewer.
        if let Some(Stage::Video { video, .. }) = &*self.stage.borrow()
            && let Some(stream) = video.media_stream()
        {
            stream.pause();
        }
        if let Some(source) = self.linger.take() {
            source.remove();
        }
        for widget in self.behind.iter().filter_map(|widget| widget.upgrade()) {
            widget.remove_css_class("kc-media-behind");
            widget.set_can_focus(true);
        }
        // The keyboard back where it was (the composer, usually).
        match self
            .focus_before
            .as_ref()
            .and_then(|widget| widget.upgrade())
        {
            Some(widget) if widget.is_mapped() => {
                widget.grab_focus();
            }
            _ => {
                if let Some(app) = self.app.upgrade() {
                    // A dialog hears Escape only with the keyboard in it.
                    match app.window.visible_dialog() {
                        Some(dialog) => _ = dialog.grab_focus(),
                        None => GtkWindowExt::set_focus(&app.window, gtk::Widget::NONE),
                    }
                }
            }
        }
        if let Some(after) = self.after.take() {
            after();
        }
        self.root.set_can_target(false);
        if let Some(fade) = self.fade.take() {
            fade.skip();
        }
        let root = self.root.clone();
        let target = adw::CallbackAnimationTarget::new(move |value| root.set_opacity(value));
        let fade = adw::TimedAnimation::new(&self.root, self.root.opacity(), 0.0, FADE_MS, target);
        fade.set_easing(adw::Easing::EaseInCubic);
        let overlay = self.clone();
        fade.connect_done(move |_| {
            overlay.teardown();
            if overlay.root.parent().as_ref() == Some(overlay.page.upcast_ref()) {
                overlay.page.remove_overlay(&overlay.root);
            } else if overlay.root.parent().is_some() {
                overlay.root.unparent();
                if let Some(app) = overlay.app.upgrade() {
                    app.notices.unparent();
                    overlay.page.add_overlay(&app.notices);
                }
            }
            OPEN.with_borrow_mut(|open| {
                if open.as_ref().is_some_and(|open| Rc::ptr_eq(open, &overlay)) {
                    *open = None;
                }
            });
            overlay.fade.take();
        });
        self.fade.replace(Some(fade.clone()));
        fade.play();
    }
}

/// The poster's avatar, name and the message's time, top left.
fn owner_header(app: &Rc<AppState>, owner: &MediaOwner) -> gtk::Box {
    let (name, avatar_url) = app
        .with_session(|session| {
            session.store.read(|state| {
                let name = state.display_name(owner.guild, &owner.author);
                let member_avatar = owner.guild.and_then(|guild| {
                    let hash = state.member(guild, owner.author.id)?.avatar.clone()?;
                    Some(cdn::member_avatar(guild, owner.author.id, &hash, 80))
                });
                (name, member_avatar)
            })
        })
        .unwrap_or_else(|| (owner.author.display_name().to_owned(), None));
    let avatar_url = avatar_url
        .unwrap_or_else(|| cdn::user_avatar(owner.author.id, owner.author.avatar.as_deref(), 80));

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    header.add_css_class("kc-media-owner");
    header.set_halign(gtk::Align::Start);
    header.set_valign(gtk::Align::Start);
    header.set_margin_top(14);
    header.set_margin_start(16);
    header.set_can_target(false);
    let avatar = app.images.avatar(36, &name, Some(&avatar_url));
    avatar.set_valign(gtk::Align::Center);
    header.append(&avatar);
    let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
    text.set_valign(gtk::Align::Center);
    let title = gtk::Label::new(Some(&name));
    title.add_css_class("heading");
    title.set_xalign(0.0);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(40);
    text.append(&title);
    let when = gtk::Label::new(Some(&posted_at(&owner.timestamp)));
    when.add_css_class("caption");
    when.add_css_class("kc-media-time");
    when.set_xalign(0.0);
    text.append(&when);
    header.append(&text);
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_is_fitted_but_never_enlarged() {
        // A large picture fills the area's narrower side.
        assert_eq!(
            fitted_size((3200.0, 1800.0), (1600.0, 1200.0)),
            (1600.0, 900.0)
        );
        assert_eq!(
            fitted_size((1000.0, 2000.0), (1600.0, 1000.0)),
            (500.0, 1000.0)
        );
        // A small one keeps its own size.
        assert_eq!(
            fitted_size((320.0, 240.0), (1600.0, 1000.0)),
            (320.0, 240.0)
        );
    }

    #[gtk::test]
    fn a_picture_goes_over_an_open_dialog() {
        // No display (the sandboxed build): nothing to lay out.
        if !gtk::is_initialized() || adw::init().is_err() {
            return;
        }
        let page = gtk::Overlay::new();
        let window = adw::ApplicationWindow::builder().default_width(900).default_height(700).content(&page).build();
        window.present();
        let dialog = adw::Dialog::builder().content_width(500).content_height(400).build();
        dialog.present(Some(&window));
        // libadwaita's own part, found by its name.
        let layer = dialog_layer(&page).expect("the dialogs' layer");
        assert_eq!(dialog.parent().as_ref(), Some(&layer));
        let over = gtk::Box::new(gtk::Orientation::Vertical, 0);
        over.insert_before(&layer, gtk::Widget::NONE);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < until && over.width() == 0 {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!((over.width(), over.height()), (layer.width(), layer.height()), "all of the window");
        assert_eq!(window.pick(450.0, 350.0, gtk::PickFlags::DEFAULT).as_ref(), Some(over.upcast_ref()), "on top");
        over.unparent();
        window.destroy();
    }
}
