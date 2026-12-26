//! A website's video on Linux: WebKitGTK over its thumbnail in the chat, in
//! a corner of the window once the chat is left (`mini_player`), or in a
//! window when popped out or in full screen.
//!
//! YouTube's player is shown bare, under the controls of every other video
//! here: its own cover most of a picture as small as one in the chat. What
//! our controls do is asked of it through its player API. Whenever it shows
//! something other than the video (an advert, a question, an error) the
//! clicks are its own; see [`SiteStream::is_ours`]. Other sites keep their
//! controls.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;
use libadwaita as adw;
use webkit6::prelude::*;

use super::{PAGE_ADDRESS, Place, Told, WebVideo, told};
use crate::shell::AppState;
use crate::site_stream::{Ask, SiteStream};
use crate::video_controls::Player;
use crate::widgets::{icon_button, open_uri};

/// A player that has answered but plays nothing for this long is shown: it
/// may be an advert, or have a question.
const SHOWN_AFTER: Duration = Duration::from_secs(4);
/// And one that has not even answered.
const SHOWN_ANYWAY_AFTER: Duration = Duration::from_secs(12);

/// Our controls over a bare player.
#[derive(Clone)]
struct Ours {
    player: Player,
    stream: SiteStream,
}

/// The video that plays.
struct Playing {
    app: Weak<AppState>,
    link: String,
    video: WebVideo,
    view: webkit6::WebView,
    /// The view over the video's still, which shows until the video does,
    /// and again at its end.
    stage: gtk::Overlay,
    ours: RefCell<Option<Ours>>,
    /// The stage, the controls and the buttons over it: this is what moves
    /// about.
    holder: gtk::Overlay,
    spinner: gtk::Widget,
    buttons: gtk::Box,
    pop: gtk::Button,
    close: gtk::Button,
    back: gtk::Button,
    hovered: Cell<bool>,
    place: RefCell<Place>,
    /// The channel and message it was started from.
    message: Option<(Snowflake, Snowflake)>,
    window: RefCell<Option<adw::Window>>,
    /// In the corner of the window.
    mini: Cell<bool>,
    title: RefCell<Option<String>>,
    /// The window is only there for the full screen.
    for_full_screen: Cell<bool>,
    began: Instant,
    /// The player has said something.
    answered: Cell<bool>,
    /// It said it cannot play this.
    failed: Cell<bool>,
}

thread_local! {
    static PLAYING: RefCell<Option<Rc<Playing>>> = const { RefCell::new(None) };
    /// Shared by the videos of a run, and gone with it.
    static SESSION: webkit6::NetworkSession = webkit6::NetworkSession::new_ephemeral();
}

fn playing() -> Option<Rc<Playing>> {
    PLAYING.with_borrow(Clone::clone)
}

/// Stops the video that plays, wherever it is, and frees its web view.
pub(crate) fn stop() {
    let Some(playing) = PLAYING.take() else { return };
    playing.leave_place();
    if let Some(window) = playing.window.take() {
        window.close();
    }
    // At once: the view itself may live a little longer.
    playing.view.terminate_web_process();
}

/// [`stop`], if `playing` is still what plays.
fn stop_this(which: &Weak<Playing>) {
    if let (Some(which), Some(now)) = (which.upgrade(), playing())
        && Rc::ptr_eq(&which, &now)
    {
        stop();
    }
}

/// A video taken out of a row whose content is being replaced.
pub(crate) struct Leaving(Rc<Playing>);

/// Takes the video out of `row`, if it plays there.
pub(crate) fn leave(row: &gtk::Widget) -> Option<Leaving> {
    let playing = playing()?;
    let there = playing.holder.is_ancestor(row);
    there.then(|| {
        playing.leave_place();
        Leaving(playing)
    })
}

/// Puts it into the new content of `row`, where it carries on; it stops if
/// its link is not there any more.
pub(crate) fn enter(leaving: Leaving, row: &gtk::Widget) {
    let playing = leaving.0;
    match place_of(row, &playing.link) {
        Some(place) => playing.enter_place(place),
        None => stop_this(&Rc::downgrade(&playing)),
    }
}

/// Where the video of `link` goes under `widget`.
fn place_of(widget: &gtk::Widget, link: &str) -> Option<Place> {
    if let Some(frame) = widget.downcast_ref::<gtk::Overlay>()
        && frame.has_css_class("kc-video-frame")
        && frame.widget_name() == link
    {
        let mut cover = Vec::new();
        let mut child = frame.first_child();
        while let Some(widget) = child {
            if widget.has_css_class("kc-play-badge") {
                cover.push(widget.downgrade());
            }
            child = widget.next_sibling();
        }
        return Some(Place { frame: frame.downgrade(), cover });
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        if let Some(found) = place_of(&widget, link) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

impl Playing {
    /// Out of wherever it is, except a window.
    fn leave_place(&self) {
        if self.mini.replace(false) {
            crate::mini_player::hide();
        }
        let place = self.place.borrow().clone();
        if let Some(frame) = place.frame.upgrade()
            && self.holder.parent().as_ref() == Some(frame.upcast_ref())
        {
            frame.remove_overlay(&self.holder);
        }
        place.set_playing(false);
    }

    fn enter_place(self: &Rc<Self>, place: Place) {
        let Some(frame) = place.frame.upgrade() else {
            return stop_this(&Rc::downgrade(self));
        };
        frame.add_overlay(&self.holder);
        place.set_playing(true);
        *self.place.borrow_mut() = place;
        self.show_buttons();
        // The row went: another channel, or too far away to keep. Not from
        // within: the row is being taken apart just then.
        let which = Rc::downgrade(self);
        let once = Rc::new(Cell::new(None));
        let handler = once.clone();
        once.set(Some(frame.connect_root_notify(move |frame| {
            if frame.root().is_some() {
                return;
            }
            if let Some(handler) = handler.take() {
                frame.disconnect(handler);
            }
            let which = which.clone();
            glib::idle_add_local_once(move || {
                let Some(playing) = which.upgrade() else { return };
                // It may have moved on: into a window, the corner, or the
                // row's new content.
                let place = playing.place.borrow().frame.upgrade();
                let gone = playing.window.borrow().is_none()
                    && !playing.mini.get()
                    && place.is_none_or(|frame| frame.root().is_none());
                if gone && !(playing.goes_on() && playing.enter_corner()) {
                    stop_this(&which);
                }
            });
        })));
    }

    /// Whether it carries on in the corner when its chat is left: one that
    /// is paused does not follow you about.
    fn goes_on(&self) -> bool {
        let wanted = self.app.upgrade().is_some_and(|app| app.capture.borrow().mini_player);
        let ours = self.ours.borrow();
        let plays = ours.as_ref().is_some_and(|ours| ours.stream.is_playing() && !ours.stream.is_ended());
        wanted && plays && !self.failed.get() && playing().is_some_and(|now| std::ptr::eq(&*now, self))
    }

    /// Into the corner of the window; false if that cannot be.
    fn enter_corner(&self) -> bool {
        let Some(app) = self.app.upgrade() else { return false };
        self.leave_place();
        let shape = if self.video.tall { 9.0 / 16.0 } else { 16.0 / 9.0 };
        let there = crate::mini_player::show(&app, &self.holder, shape);
        self.mini.set(there);
        self.show_buttons();
        there
    }

    /// From the corner to the message it is from.
    fn go_back(self: &Rc<Self>) {
        let (Some(app), Some((channel, message))) = (self.app.upgrade(), self.message) else { return };
        app.jump_to_result(channel, message);
        // Its place is there once the channel is.
        let (which, tries) = (Rc::downgrade(self), Cell::new(0));
        glib::timeout_add_local(Duration::from_millis(100), move || {
            tries.set(tries.get() + 1);
            let (Some(playing), Some(app)) = (which.upgrade(), app_of(&which)) else {
                return glib::ControlFlow::Break;
            };
            if !playing.mini.get() || tries.get() > 50 {
                return glib::ControlFlow::Break;
            }
            let row = app.chat.borrow().rows.iter().find(|entry| entry.id == message).map(|entry| entry.row.clone());
            match row.and_then(|row| place_of(row.upcast_ref(), &playing.link)) {
                Some(place) => {
                    playing.leave_place();
                    playing.enter_place(place);
                    glib::ControlFlow::Break
                }
                None => glib::ControlFlow::Continue,
            }
        });
    }

    /// Into a window of its own, where it carries on.
    fn pop_out(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade().filter(|_| self.window.borrow().is_none()) else {
            return;
        };
        let size = if self.video.tall {
            (405, 720)
        } else {
            (
                (f64::from(app.window.width()) * 0.7) as i32,
                (f64::from(app.window.height()) * 0.7) as i32,
            )
        };
        self.leave_place();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&self.holder));
        let title = self.title.borrow().clone();
        let (window, _) = app.aux_window(&format!("web-video:{}", self.link), title.as_deref().unwrap_or("Video"), size, &view);
        let which = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            // Not when it goes back into the chat: then the window is none
            // of its own any more.
            if which.upgrade().is_some_and(|playing| playing.window.take().is_some()) {
                stop_this(&which);
            }
            glib::Propagation::Proceed
        });
        let which = Rc::downgrade(self);
        window.connect_fullscreened_notify(move |window| {
            view.set_reveal_top_bars(!window.is_fullscreen());
            let Some(playing) = which.upgrade() else { return };
            let Some(ours) = playing.ours.borrow().clone() else { return };
            ours.player.show_full_screen(window.is_fullscreen());
            if !window.is_fullscreen() && playing.for_full_screen.take() {
                glib::idle_add_local_once(move || playing.pop_in());
            }
        });
        if let Some(ours) = &*self.ours.borrow() {
            ours.player.take_keys_of(&window);
        }
        *self.window.borrow_mut() = Some(window.clone());
        self.show_buttons();
        window.present();
    }

    /// Fills the screen, and back to where it was.
    fn toggle_full_screen(self: &Rc<Self>) {
        let window = self.window.borrow().clone();
        match window {
            Some(_) if self.for_full_screen.take() => self.pop_in(),
            Some(window) if window.is_fullscreen() => window.unfullscreen(),
            Some(window) => window.fullscreen(),
            None => {
                self.for_full_screen.set(true);
                self.pop_out();
                if let Some(window) = &*self.window.borrow() {
                    window.fullscreen();
                }
            }
        }
    }

    /// Back into the chat after the full screen, or the corner if the chat
    /// has been left; it stays in its window if it can be in neither.
    fn pop_in(self: &Rc<Self>) {
        let place = self.place.borrow().clone();
        let here = place.frame.upgrade().is_some_and(|frame| frame.root().is_some());
        if !here && self.ours.borrow().is_none() {
            return;
        }
        let Some(window) = self.window.take() else { return };
        if let Some(ours) = &*self.ours.borrow() {
            ours.player.show_full_screen(false);
        }
        if let Some(view) = self.holder.parent().and_then(|bin| bin.ancestor(adw::ToolbarView::static_type()))
            && let Some(view) = view.downcast_ref::<adw::ToolbarView>()
        {
            view.set_content(gtk::Widget::NONE);
        }
        if here {
            self.enter_place(place);
        } else if !self.enter_corner() {
            stop_this(&Rc::downgrade(self));
        }
        window.close();
    }

    /// Puts what is shown in step with what the player does.
    fn settle(&self) {
        let Some(ours) = self.ours.borrow().clone() else {
            // The site's player says for itself what it does.
            if self.answered.get() || self.began.elapsed() > SHOWN_AFTER {
                self.spinner.set_visible(false);
                self.view.set_opacity(1.0);
            }
            return;
        };
        let waited = self.began.elapsed();
        let ended = ours.stream.is_ended();
        let shown = !ended
            && (ours.stream.began()
                || self.failed.get()
                || (self.answered.get() && waited > SHOWN_AFTER)
                || waited > SHOWN_ANYWAY_AFTER);
        self.view.set_opacity(if shown { 1.0 } else { 0.0 });
        self.view.set_can_target(shown);
        self.spinner.set_visible(!shown && !ended);
        ours.player.set_hands_off(self.failed.get() || !ours.stream.is_ours());
        self.show_buttons();
    }

    /// The buttons that belong where it is, while the pointer is there.
    fn show_buttons(&self) {
        let windowed = self.window.borrow().is_some();
        self.close.set_visible(!windowed);
        self.pop.set_visible(!windowed);
        self.back.set_visible(self.mini.get() && self.message.is_some());
        // They go with the controls once the pointer rests.
        let resting = self.ours.borrow().as_ref().is_some_and(|ours| {
            ours.stream.is_ours() && !self.failed.get() && !ours.player.controls_shown()
        });
        self.buttons.set_visible(self.hovered.get() && !resting);
    }

    /// Our controls make way for the site's own (its quality menu, its
    /// chapters), from where the video is.
    fn use_sites_controls(self: &Rc<Self>) {
        let Some(ours) = self.ours.take() else { return };
        let at = (ours.stream.timestamp() / 1_000_000).max(0) as u64;
        ours.player.set_media_stream(gtk::MediaStream::NONE);
        ours.player.let_go();
        self.holder.set_child(Some(&self.stage));
        self.view.set_can_target(true);
        self.buttons.set_orientation(gtk::Orientation::Vertical);
        self.buttons.set_valign(gtk::Align::Center);
        self.view.load_html(&self.video.page(false, Some(at)), Some(PAGE_ADDRESS));
    }
}

fn app_of(which: &Weak<Playing>) -> Option<Rc<AppState>> {
    which.upgrade()?.app.upgrade()
}

fn new_view() -> (webkit6::WebView, webkit6::UserContentManager) {
    let manager = webkit6::UserContentManager::new();
    manager.register_script_message_handler("kubecord", None);
    // The click was on our play button: the player starts by itself, with sound.
    let policies = webkit6::WebsitePolicies::builder().autoplay(webkit6::AutoplayPolicy::Allow).build();
    let view = SESSION.with(|session| {
        webkit6::WebView::builder().user_content_manager(&manager).network_session(session).website_policies(&policies).build()
    });
    view.set_background_color(&gtk::gdk::RGBA::BLACK);
    if let Some(settings) = WebViewExt::settings(&view) {
        settings.set_media_playback_requires_user_gesture(false);
        settings.set_enable_fullscreen(true);
        // Development aid: the player's console on stdout.
        settings.set_enable_write_console_messages_to_stdout(std::env::var_os("KUBECORD_VIDEO_CONSOLE").is_some());
    }
    // Development aid: what the player's picture is like, each second.
    if std::env::var_os("KUBECORD_VIDEO_STATS").is_some() {
        manager.add_script(&webkit6::UserScript::new(STATS, webkit6::UserContentInjectedFrames::AllFrames, webkit6::UserScriptInjectionTime::End, &[], &[]));
    }
    (view, manager)
}

/// Run in every frame of the page for `KUBECORD_VIDEO_STATS`.
const STATS: &str = r#"
if (window !== top) {
  const tell = (text) => window.webkit.messageHandlers.kubecord.postMessage("stats:" + text);
  addEventListener("error", (event) => tell("error " + event.message));
  let last = 0;
  setInterval(() => {
    const video = document.querySelector("video");
    if (!video) return tell("no video yet: " + document.title);
    const q = video.getVideoPlaybackQuality(), ranges = [];
    for (let i = 0; i < video.buffered.length; i++) ranges.push(video.buffered.start(i).toFixed(1) + "-" + video.buffered.end(i).toFixed(1));
    tell("at=" + video.currentTime.toFixed(1) + " picture=" + video.videoWidth + "x" + video.videoHeight +
      " shown=" + innerWidth + "x" + innerHeight + "@" + devicePixelRatio + " frames=" + (q.totalVideoFrames - last) +
      " dropped=" + q.droppedVideoFrames + " volume=" + video.volume + " muted=" + video.muted + " ready=" + video.readyState +
      " network=" + video.networkState + " paused=" + video.paused + " buffered=" + ranges.join(",") + " error=" + video.error?.message);
    last = q.totalVideoFrames;
  }, 1000);
}"#;

/// Lets the page scroll the chat under it: the player has no use for the
/// wheel, and would keep it. (Wheel steps are usually taken before this, by
/// `smooth_scroll`.)
fn pass_scrolling_on(holder: &gtk::Overlay) {
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    scroll.connect_scroll(|scroll, _, dy| {
        let list = scroll.widget().and_then(|widget| widget.ancestor(gtk::ScrolledWindow::static_type()));
        let Some(list) = list.and_downcast::<gtk::ScrolledWindow>() else {
            return glib::Propagation::Proceed;
        };
        let place = list.vadjustment();
        let step = if scroll.unit() == gtk::gdk::ScrollUnit::Wheel { place.step_increment().max(40.0) } else { 1.0 };
        place.set_value(place.value() + dy * step);
        glib::Propagation::Stop
    });
    holder.add_controller(scroll);
}

/// Asks YouTube's player for something, in the page around it.
fn command(view: &webkit6::WebView, func: &str, args: &serde_json::Value) {
    run(view, &format!("ask({{ event: \"command\", func: \"{func}\", args: {args} }})"));
}

fn ask_player(view: &webkit6::WebView, what: Ask) {
    use serde_json::json;
    match what {
        Ask::Play => command(view, "playVideo", &json!([])),
        Ask::Pause => command(view, "pauseVideo", &json!([])),
        Ask::Seek(to) => command(view, "seekTo", &json!([to, true])),
        Ask::Volume(volume) => command(view, "setVolume", &json!([(volume * 100.0).round() as i64])),
        Ask::Mute(true) => command(view, "mute", &json!([])),
        Ask::Mute(false) => command(view, "unMute", &json!([])),
    }
}

const SPEEDS: [(f64, &str); 6] = [(0.5, "0.5×"), (0.75, "0.75×"), (1.0, "1×"), (1.25, "1.25×"), (1.5, "1.5×"), (2.0, "2×")];

/// What YouTube's own controls had and the bar does not.
fn more_menu(which: &Weak<Playing>, view: &webkit6::WebView, player: &Player) -> gtk::MenuButton {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let heading = gtk::Label::new(Some("Speed"));
    heading.add_css_class("heading");
    heading.set_halign(gtk::Align::Start);
    column.append(&heading);
    let speeds = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    speeds.add_css_class("linked");
    let mut first: Option<gtk::ToggleButton> = None;
    for (speed, name) in SPEEDS {
        let button = gtk::ToggleButton::with_label(name);
        button.set_group(first.as_ref());
        button.set_active(speed == 1.0);
        let view = view.downgrade();
        button.connect_toggled(move |button| {
            if button.is_active()
                && let Some(view) = view.upgrade()
            {
                command(&view, "setPlaybackRate", &serde_json::json!([speed]));
            }
        });
        speeds.append(&button);
        first.get_or_insert(button);
    }
    column.append(&speeds);
    let captions = gtk::CheckButton::with_label("Captions");
    let shown = view.downgrade();
    captions.connect_toggled(move |captions| {
        if let Some(view) = shown.upgrade() {
            let what = if captions.is_active() { "loadModule" } else { "unloadModule" };
            command(&view, what, &serde_json::json!(["captions"]));
        }
    });
    column.append(&captions);
    let site = gtk::Button::with_label("Use YouTube's Controls");
    site.set_tooltip_text(Some("With its quality settings and chapters"));
    column.append(&site);

    let popover = gtk::Popover::new();
    popover.set_child(Some(&column));
    let which = which.clone();
    let closes = popover.downgrade();
    site.connect_clicked(move |_| {
        if let Some(popover) = closes.upgrade() {
            popover.popdown();
        }
        // The button goes with our controls.
        let which = which.clone();
        glib::idle_add_local_once(move || {
            if let Some(playing) = which.upgrade() {
                playing.use_sites_controls();
            }
        });
    });
    let holds = player.downgrade();
    popover.connect_visible_notify(move |popover| {
        if let Some(player) = holds.upgrade() {
            player.hold_controls(popover.is_visible());
        }
    });
    let button = gtk::MenuButton::new();
    button.set_icon_name("view-more-symbolic");
    button.set_tooltip_text(Some("Speed and Captions"));
    button.add_css_class("flat");
    button.add_css_class("circular");
    button.set_valign(gtk::Align::Center);
    button.set_direction(gtk::ArrowType::Up);
    button.set_popover(Some(&popover));
    button
}

pub(super) fn play(app: &Rc<AppState>, place: &Place, video: &WebVideo, link: &str) -> bool {
    if let Some(playing) = playing().filter(|playing| playing.link == link) {
        if let Some(window) = &*playing.window.borrow() {
            window.present();
            return true;
        }
        // From the corner back to where it was clicked.
        if playing.mini.get() {
            playing.leave_place();
            playing.enter_place(place.clone());
            return true;
        }
    }
    stop();
    let bare = video.takes_controls();
    let (view, manager) = new_view();
    // Under the still until there is something to see.
    view.set_opacity(0.0);
    let still = gtk::Picture::new();
    still.set_can_shrink(true);
    still.set_content_fit(gtk::ContentFit::Cover);
    still.add_css_class("kc-web-still");
    if let Some(picture) = place.frame.upgrade().and_then(|frame| frame.child()).and_downcast::<gtk::Picture>() {
        still.set_paintable(picture.paintable().as_ref());
    }
    let stage = gtk::Overlay::new();
    // Both over nothing: the still would ask for its own size, wherever the
    // video goes.
    stage.set_child(Some(&gtk::Box::new(gtk::Orientation::Vertical, 0)));
    stage.add_overlay(&still);
    stage.add_overlay(&view);
    let holder = gtk::Overlay::new();
    holder.add_css_class("kc-web-video");
    holder.set_overflow(gtk::Overflow::Hidden);
    pass_scrolling_on(&holder);

    let ours = bare.then(|| {
        let player = Player::new();
        player.over(&stage);
        let asked = view.downgrade();
        let stream = SiteStream::new(move |what| {
            if let Some(view) = asked.upgrade() {
                ask_player(&view, what);
            }
        });
        player.set_media_stream(Some(&stream));
        player.set_hands_off(true);
        Ours { player, stream }
    });
    match &ours {
        Some(ours) => holder.set_child(Some(&ours.player)),
        None => {
            holder.set_child(Some(&stage));
            // The others' players come before ours only by stopping them.
            crate::video_controls::pause_playing();
        }
    }
    let spinner = crate::widgets::loader(48);
    spinner.add_css_class("kc-loader-over");
    spinner.set_can_target(false);
    holder.add_overlay(&spinner);

    // Above our controls; at the side of the site's, which has its own above
    // and below.
    let buttons = gtk::Box::new(if bare { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical }, 6);
    buttons.add_css_class("kc-web-video-buttons");
    buttons.set_halign(gtk::Align::End);
    buttons.set_valign(if bare { gtk::Align::Start } else { gtk::Align::Center });
    buttons.set_margin_top(6);
    buttons.set_margin_end(6);
    buttons.set_visible(false);
    let button = |icon: &str, tip: &str| {
        let button = icon_button(icon, tip);
        button.add_css_class("circular");
        button.set_focus_on_click(false);
        buttons.append(&button);
        button
    };
    let back = button("go-jump-symbolic", "Go to Message");
    let open = button("web-browser-symbolic", "Open in Browser");
    let pop = button("window-new-symbolic", "Pop Out");
    let close = button("window-close-symbolic", "Stop");
    holder.add_overlay(&buttons);

    let message = place
        .frame
        .upgrade()
        .and_then(|frame| frame.ancestor(gtk::ListBoxRow::static_type()))
        .and_then(|row| app.chat.borrow().rows.iter().find(|entry| *entry.row.upcast_ref::<gtk::Widget>() == row).map(|entry| entry.id))
        .zip(app.with_session(|session| session.selected_channel).flatten())
        .map(|(message, channel)| (channel, message));

    let playing = Rc::new(Playing {
        app: Rc::downgrade(app),
        link: link.to_owned(),
        video: video.clone(),
        view: view.clone(),
        stage,
        ours: RefCell::new(ours.clone()),
        holder: holder.clone(),
        spinner: spinner.upcast(),
        buttons,
        pop: pop.clone(),
        close: close.clone(),
        back: back.clone(),
        hovered: Cell::new(false),
        place: RefCell::new(place.clone()),
        message,
        window: RefCell::new(None),
        mini: Cell::new(false),
        title: RefCell::new(None),
        for_full_screen: Cell::new(false),
        began: Instant::now(),
        answered: Cell::new(false),
        failed: Cell::new(false),
    });

    let which = Rc::downgrade(&playing);
    let hover = gtk::EventControllerMotion::new();
    let over = which.clone();
    hover.connect_contains_pointer_notify(move |hover| {
        if let Some(playing) = over.upgrade() {
            playing.hovered.set(hover.contains_pointer());
            playing.show_buttons();
        }
    });
    holder.add_controller(hover);
    if let Some(Ours { player, stream }) = &ours {
        player.add_control(&more_menu(&which, &view, player));
        let fills = which.clone();
        player.on_full_screen(move || {
            if let Some(playing) = fills.upgrade() {
                playing.toggle_full_screen();
            }
        });
        let shown = which.clone();
        player.connect_controls_shown(move || {
            if let Some(playing) = shown.upgrade() {
                playing.show_buttons();
            }
        });
        for property in ["ended", "playing"] {
            let which = which.clone();
            stream.connect_notify_local(Some(property), move |_, _| {
                // Not from within: it may be in the middle of a change.
                let which = which.clone();
                glib::idle_add_local_once(move || {
                    if let Some(playing) = which.upgrade() {
                        playing.settle();
                    }
                });
            });
        }
    }
    let watched = which.clone();
    glib::timeout_add_local(Duration::from_millis(500), move || match watched.upgrade() {
        Some(playing) if self::playing().is_some_and(|now| Rc::ptr_eq(&now, &playing)) => {
            playing.settle();
            glib::ControlFlow::Continue
        }
        _ => glib::ControlFlow::Break,
    });

    let ends = which.clone();
    close.connect_clicked(move |_| {
        // The button goes with it.
        let which = ends.clone();
        glib::idle_add_local_once(move || stop_this(&which));
    });
    let out = which.clone();
    pop.connect_clicked(move |_| {
        if let Some(playing) = out.upgrade() {
            playing.pop_out();
        }
    });
    let returns = which.clone();
    back.connect_clicked(move |_| {
        if let Some(playing) = returns.upgrade() {
            playing.go_back();
        }
    });
    let (page, parent) = (link.to_owned(), app.window.downgrade());
    let paused = which.clone();
    open.connect_clicked(move |_| {
        // Not in two places at once.
        if let Some(playing) = paused.upgrade() {
            let ours = playing.ours.borrow().clone();
            match ours {
                Some(ours) => ours.stream.pause(),
                None => run(&playing.view, super::PAUSE),
            }
        }
        open_uri(parent.upgrade().as_ref().map(|window| window.upcast_ref()), &page);
    });

    let heard = which.clone();
    manager.connect_script_message_received(Some("kubecord"), move |_, value| {
        let (Some(said), Some(playing)) = (told(&value.to_str()), heard.upgrade()) else { return };
        if !playing.answered.replace(true) {
            tracing::info!(after_ms = playing.began.elapsed().as_millis() as u64, "the video's player answered");
        }
        match said {
            Told::Info(report) => {
                let ours = playing.ours.borrow().clone();
                if let Some(ours) = ours {
                    let began = ours.stream.began();
                    ours.stream.told(&report);
                    if !began && ours.stream.began() {
                        tracing::info!(after_ms = playing.began.elapsed().as_millis() as u64, "the website's video plays");
                    }
                }
            }
            Told::Title(title) => {
                if let Some(window) = &*playing.window.borrow() {
                    window.set_title(Some(&title));
                }
                *playing.title.borrow_mut() = Some(title);
            }
            Told::Refused => {
                let (place, app) = (playing.place.borrow().clone(), playing.app.upgrade());
                stop_this(&heard);
                if let Some(app) = app {
                    app.play_without_web_view(&place, playing.link.clone());
                }
                return;
            }
            Told::Error => playing.failed.set(true),
        }
        playing.settle();
    });
    // Links in the player ("Watch on YouTube") go to the browser, and
    // nothing takes our page's place.
    let parent = app.window.downgrade();
    view.connect_create(move |_, action| {
        let uri = action.clone().request().and_then(|request| request.uri());
        if let Some(uri) = uri.filter(|uri| uri.starts_with("https://")) {
            open_uri(parent.upgrade().as_ref().map(|window| window.upcast_ref()), &uri);
        }
        None
    });
    // A menu of the page's (Reload, Back) means nothing here.
    view.connect_context_menu(|_, _, _| true);
    view.connect_permission_request(|_, request| {
        request.deny();
        true
    });
    let (ended, to) = (which.clone(), Rc::downgrade(app));
    view.connect_web_process_terminated(move |_, _| {
        // Ended by `stop` it is not what plays any more.
        let ours = ended.upgrade().zip(self::playing()).is_some_and(|(this, now)| Rc::ptr_eq(&this, &now));
        if ours {
            stop();
            if let Some(app) = to.upgrade() {
                app.tell("The video stopped unexpectedly.", 5);
            }
        }
    });
    // The site's own full screen button: WebKit makes the window it is in
    // fill the screen, which must be one with nothing but the video.
    let fills = which.clone();
    view.connect_enter_fullscreen(move |_| {
        if let Some(playing) = fills.upgrade()
            && playing.window.borrow().is_none()
        {
            playing.for_full_screen.set(true);
            playing.pop_out();
        }
        false
    });
    let leaves = which.clone();
    view.connect_leave_fullscreen(move |_| {
        let which = leaves.clone();
        glib::idle_add_local_once(move || {
            if let Some(playing) = which.upgrade()
                && playing.for_full_screen.take()
            {
                playing.pop_in();
            }
        });
        false
    });

    PLAYING.set(Some(playing.clone()));
    playing.enter_place(place.clone());
    playing.settle();
    view.load_html(&video.page(bare, None), Some(PAGE_ADDRESS));
    true
}

fn run(view: &webkit6::WebView, script: &str) {
    view.evaluate_javascript(script, None, None, gtk::gio::Cancellable::NONE, |_| {});
}

/// Development aid: as if the pointer were over the video.
pub(crate) fn demo_hover() {
    if let Some(playing) = playing() {
        playing.hovered.set(true);
        if let Some(ours) = &*playing.ours.borrow() {
            ours.player.hover();
        }
        playing.show_buttons();
    }
}

/// Development aid: runs `script` in the page around the player.
pub(crate) fn demo_run(script: &str) {
    match playing() {
        Some(playing) => run(&playing.view, script),
        None => eprintln!("demo: no website video plays"),
    }
}
