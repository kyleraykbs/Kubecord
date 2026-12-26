//! A website's video on Windows: WebView2 in a window of its own.
//!
//! Not in the chat: WebView2 is a window that lies over what GTK draws. It
//! would trail behind the chat while it scrolls, stick out over the bars
//! above and below it, and cover dialogs and notices.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;

use super::{PAGE_ADDRESS, Place, Told, WebVideo, told};
use crate::platform::{Events, Setup, WebWindow, web_view_installed};
use crate::shell::AppState;
use crate::widgets::open_uri;

thread_local! {
    static PLAYING: RefCell<Option<Playing>> = const { RefCell::new(None) };
    /// How many have played: a window that closes late is told from the one
    /// that took its place.
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

/// The video that plays.
struct Playing {
    number: u64,
    link: String,
    window: WebWindow,
}

/// The window of video `number`, if that still plays.
fn window_of(number: u64) -> Option<WebWindow> {
    PLAYING.with_borrow(|playing| playing.as_ref().filter(|at| at.number == number).map(|at| at.window))
}

/// Closes the video that plays.
pub(crate) fn stop() {
    if let Some(playing) = PLAYING.take() {
        playing.window.close();
    }
}

/// Nothing plays in the messages themselves.
pub(crate) struct Leaving;

pub(crate) fn leave(_: &gtk::Widget) -> Option<Leaving> {
    None
}

pub(crate) fn enter(_: Leaving, _: &gtk::Widget) {}

pub(super) fn play(app: &Rc<AppState>, place: &Place, video: &WebVideo, link: &str) -> bool {
    if !web_view_installed() {
        return false;
    }
    let open = PLAYING.with_borrow(|playing| playing.as_ref().filter(|at| at.link == link).map(|at| at.window));
    if let Some(window) = open {
        window.present();
        return true;
    }
    stop();

    let scale = app.window.surface().map_or(1.0, |surface| surface.scale());
    let (width, height) = if video.tall { (405.0, 720.0) } else { (960.0, 540.0) };
    let setup = Setup {
        title: "Video".to_owned(),
        // With room for the frame, the title and the menu.
        size: (((width + 16.0) * scale) as i32, ((height + 59.0) * scale) as i32),
        // Everything asked of discord.com: the view never talks to Discord.
        answered: "https://discord.com/*",
        address: PAGE_ADDRESS,
        folder: "videos",
        private: true,
        inspector: false,
        on_top_of_app: false,
        autoplay: true,
        menu: &["Open in Browser"],
    };
    // The site will not play it here, or the view did not start.
    let elsewhere = {
        let (to, place, link) = (Rc::downgrade(app), place.clone(), link.to_owned());
        Rc::new(move || {
            stop();
            if let Some(app) = to.upgrade() {
                app.play_without_web_view(&place, link.clone());
            }
        })
    };
    let number = COUNT.get() + 1;
    COUNT.set(number);
    let refused = elsewhere.clone();
    let (page, parent) = (link.to_owned(), app.window.downgrade());
    let browser = app.window.downgrade();
    let events = Events {
        message: Box::new(move |text| match told(text) {
            Some(Told::Refused) if window_of(number).is_some() => refused(),
            Some(Told::Title(title)) => {
                if let Some(window) = window_of(number) {
                    window.set_title(&title);
                }
            }
            _ => {}
        }),
        menu: Box::new(move |_| {
            // Not in two places at once.
            if let Some(window) = window_of(number) {
                window.run(super::PAUSE);
            }
            open_uri(parent.upgrade().as_ref().map(|window| window.upcast_ref()), &page);
        }),
        closed: Box::new(move || {
            PLAYING.with_borrow_mut(|playing| {
                playing.take_if(|at| at.number == number);
            });
        }),
        link: Some(Box::new(move |uri| {
            if uri.starts_with("https://") {
                open_uri(browser.upgrade().as_ref().map(|window| window.upcast_ref()), uri);
            }
        })),
        failed: Some(Box::new(move || {
            if window_of(number).is_some() {
                elsewhere();
            }
        })),
    };
    match WebWindow::open(setup, events) {
        Ok(window) => {
            PLAYING.set(Some(Playing { number, link: link.to_owned(), window }));
            window.load(video.page(false, None));
            true
        }
        Err(error) => {
            tracing::warn!(%error, "could not show the video");
            false
        }
    }
}

/// Development aid: runs `script` in the page around the player.
pub(crate) fn demo_run(script: &str) {
    match PLAYING.with_borrow(|playing| playing.as_ref().map(|at| at.window)) {
        Some(window) => window.run(script),
        None => eprintln!("demo: no website video plays"),
    }
}
