//! A website's video on Linux: WebKitGTK over its thumbnail in the chat, or
//! in a window once popped out or in full screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use webkit6::prelude::*;

use super::{PAGE_ADDRESS, Place, Told, WebVideo, told};
use crate::shell::AppState;
use crate::widgets::{icon_button, open_uri};

/// The video that plays.
struct Playing {
    link: String,
    view: webkit6::WebView,
    /// The view and the buttons over it: this is what moves about.
    holder: gtk::Overlay,
    place: RefCell<Place>,
    window: RefCell<Option<adw::Window>>,
    title: RefCell<Option<String>>,
    /// The window is only there for the full screen.
    for_full_screen: Cell<bool>,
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
fn stop_this(which: &std::rc::Weak<Playing>) {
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
    fn leave_place(&self) {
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
                // It may have moved on: into a window, or the row's new content.
                let gone = which.upgrade().is_some_and(|playing| {
                    let place = playing.place.borrow().frame.upgrade();
                    playing.window.borrow().is_none() && place.is_none_or(|frame| frame.root().is_none())
                });
                if gone {
                    stop_this(&which);
                }
            });
        })));
    }

    /// Into a window of its own, where it carries on.
    fn pop_out(self: &Rc<Self>, app: &Rc<AppState>) {
        if self.window.borrow().is_some() {
            return;
        }
        let size = (
            (f64::from(app.window.width()) * 0.7) as i32,
            (f64::from(app.window.height()) * 0.7) as i32,
        );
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
        window.connect_fullscreened_notify(move |window| view.set_reveal_top_bars(!window.is_fullscreen()));
        *self.window.borrow_mut() = Some(window.clone());
        window.present();
    }

    /// Back into the chat after the full screen; it stays in its window if
    /// its row is gone.
    fn pop_in(self: &Rc<Self>) {
        let place = self.place.borrow().clone();
        if place.frame.upgrade().is_none_or(|frame| frame.root().is_none()) {
            return;
        }
        let Some(window) = self.window.take() else { return };
        if let Some(view) = self.holder.parent().and_then(|bin| bin.ancestor(adw::ToolbarView::static_type()))
            && let Some(view) = view.downcast_ref::<adw::ToolbarView>()
        {
            view.set_content(gtk::Widget::NONE);
        }
        self.enter_place(place);
        window.close();
    }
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
    (view, manager)
}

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

pub(super) fn play(app: &Rc<AppState>, place: &Place, video: &WebVideo, link: &str) -> bool {
    if let Some(playing) = playing().filter(|playing| playing.link == link)
        && let Some(window) = playing.window.borrow().as_ref()
    {
        window.present();
        return true;
    }
    stop();
    let (view, manager) = new_view();
    let holder = gtk::Overlay::new();
    holder.set_child(Some(&view));
    holder.add_css_class("kc-web-video");
    holder.set_overflow(gtk::Overflow::Hidden);
    pass_scrolling_on(&holder);
    let spinner = crate::widgets::loader(48);
    spinner.add_css_class("kc-loader-over");
    spinner.set_can_target(false);
    holder.add_overlay(&spinner);

    // At the side: the player has its own controls above and below.
    let buttons = gtk::Box::new(gtk::Orientation::Vertical, 6);
    buttons.add_css_class("kc-web-video-buttons");
    buttons.set_halign(gtk::Align::End);
    buttons.set_valign(gtk::Align::Center);
    buttons.set_margin_end(6);
    buttons.set_visible(false);
    let button = |icon: &str, tip: &str| {
        let button = icon_button(icon, tip);
        button.add_css_class("circular");
        button.set_focus_on_click(false);
        buttons.append(&button);
        button
    };
    let close = button("window-close-symbolic", "Stop");
    let pop = button("window-new-symbolic", "Pop Out");
    let open = button("web-browser-symbolic", "Open in Browser");
    holder.add_overlay(&buttons);
    let hover = gtk::EventControllerMotion::new();
    let shown = buttons.downgrade();
    hover.connect_contains_pointer_notify(move |hover| {
        if let Some(buttons) = shown.upgrade() {
            buttons.set_visible(hover.contains_pointer());
        }
    });
    holder.add_controller(hover);

    let playing = Rc::new(Playing {
        link: link.to_owned(),
        view: view.clone(),
        holder,
        place: RefCell::new(place.clone()),
        window: RefCell::new(None),
        title: RefCell::new(None),
        for_full_screen: Cell::new(false),
    });

    let which = Rc::downgrade(&playing);
    close.connect_clicked(move |_| {
        // The button goes with it.
        let which = which.clone();
        glib::idle_add_local_once(move || stop_this(&which));
    });
    let (which, to) = (Rc::downgrade(&playing), Rc::downgrade(app));
    pop.connect_clicked(move |pop| {
        if let (Some(playing), Some(app)) = (which.upgrade(), to.upgrade()) {
            if playing.window.borrow().is_some() {
                return;
            }
            pop.set_visible(false);
            playing.pop_out(&app);
        }
    });
    let (page, parent) = (link.to_owned(), app.window.downgrade());
    let paused = view.downgrade();
    open.connect_clicked(move |_| {
        // Not in two places at once.
        if let Some(view) = paused.upgrade() {
            run(&view, super::PAUSE);
        }
        open_uri(parent.upgrade().as_ref().map(|window| window.upcast_ref()), &page);
    });

    let (which, to, waiting) = (Rc::downgrade(&playing), Rc::downgrade(app), spinner.downgrade());
    manager.connect_script_message_received(Some("kubecord"), move |_, value| {
        let said = told(&value.to_str());
        if said.is_some()
            && let Some(spinner) = waiting.upgrade()
        {
            spinner.set_visible(false);
        }
        if let Some(Told::Title(title)) = &said
            && let Some(playing) = which.upgrade()
        {
            if let Some(window) = playing.window.borrow().as_ref() {
                window.set_title(Some(title));
            }
            *playing.title.borrow_mut() = Some(title.clone());
        }
        if said == Some(Told::Refused)
            && let (Some(playing), Some(app)) = (which.upgrade(), to.upgrade())
        {
            let place = playing.place.borrow().clone();
            stop_this(&which);
            app.play_without_web_view(&place, playing.link.clone());
        }
    });
    let waiting = spinner.downgrade();
    view.connect_load_changed(move |_, event| {
        if event == webkit6::LoadEvent::Finished
            && let Some(spinner) = waiting.upgrade()
        {
            spinner.set_visible(false);
        }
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
    let (which, to) = (Rc::downgrade(&playing), Rc::downgrade(app));
    view.connect_web_process_terminated(move |_, _| {
        // Ended by `stop` it is not what plays any more.
        let ours = which.upgrade().zip(self::playing()).is_some_and(|(this, now)| Rc::ptr_eq(&this, &now));
        if ours {
            stop();
            if let Some(app) = to.upgrade() {
                app.tell("The video stopped unexpectedly.", 5);
            }
        }
    });
    // WebKit makes the window it is in fill the screen: that must be one
    // with nothing but the video.
    let (which, to) = (Rc::downgrade(&playing), Rc::downgrade(app));
    view.connect_enter_fullscreen(move |_| {
        if let (Some(playing), Some(app)) = (which.upgrade(), to.upgrade())
            && playing.window.borrow().is_none()
        {
            playing.for_full_screen.set(true);
            playing.pop_out(&app);
        }
        false
    });
    let which = Rc::downgrade(&playing);
    view.connect_leave_fullscreen(move |_| {
        let which = which.clone();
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
    view.load_html(&video.page(), Some(PAGE_ADDRESS));
    true
}

fn run(view: &webkit6::WebView, script: &str) {
    view.evaluate_javascript(script, None, None, gtk::gio::Cancellable::NONE, |_| {});
}

/// Development aid: runs `script` in the page around the player.
pub(crate) fn demo_run(script: &str) {
    match playing() {
        Some(playing) => run(&playing.view, script),
        None => eprintln!("demo: no website video plays"),
    }
}
