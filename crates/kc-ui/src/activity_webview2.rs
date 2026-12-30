//! What shows an Activity on Windows: a window with WebView2.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use kc_core::Snowflake;

use super::frame::Frame;
use crate::platform::{Events, Setup, WebWindow};
use crate::shell::AppState;

pub(super) struct Shown(WebWindow);

const MENU: [&str; 2] = ["Reload with Mods", "Web Inspector"];

impl Shown {
    /// A window for an Activity. `frame` is who hears what happens in it,
    /// once set.
    pub(super) fn open(
        app: &Rc<AppState>,
        name: &str,
        application_id: Snowflake,
        frame: Rc<RefCell<Weak<Frame>>>,
    ) -> Option<Self> {
        if crate::platform::web_view_missing(app, "Activities") {
            return None;
        }
        let inspector = app.capture.borrow().activity_inspector;
        let setup = Setup {
            title: name.to_owned(),
            size: (1100, 760),
            // Only the page around the Activity is Kubecord's own.
            answered: "https://discord.com/activities",
            address: "https://discord.com/activities",
            // Their sign-ins and saved games outlive a window.
            folder: "activities",
            private: false,
            inspector,
            on_top_of_app: false,
            autoplay: false,
            menu: if inspector { &MENU } else { &MENU[..1] },
        };
        let (heard, chosen, closed) = (frame.clone(), frame.clone(), frame);
        let events = Events {
            message: Box::new(move |text| {
                let frame = heard.borrow().upgrade();
                if let Some(frame) = frame {
                    frame.received(text);
                }
            }),
            menu: Box::new(move |entry| {
                let frame = chosen.borrow().upgrade();
                match (frame, entry) {
                    (Some(frame), 0) => frame.reload_with_mods(),
                    (Some(frame), 1) => frame.shown.0.inspect(),
                    _ => {}
                }
            }),
            closed: Box::new(move || {
                let frame = closed.borrow().upgrade();
                if let Some(frame) = frame {
                    frame.closed();
                }
            }),
            link: None,
            failed: None,
        };
        let shown = WebWindow::open(setup, events)
            .inspect_err(|error| tracing::warn!(%error, "could not open a window for the activity"))
            .ok()
            .map(Self)?;
        shown.set_mods(&app.capture.borrow().enabled_activity_mods, application_id);
        Some(shown)
    }

    pub(super) fn load(&self, page: &str) {
        self.0.load(page.to_owned());
    }

    pub(super) fn run(&self, script: &str) {
        self.0.run(script);
    }

    pub(super) fn close(&self) {
        self.0.close();
    }

    pub(super) fn present(&self) {
        self.0.present();
    }

    /// The window dialogs about the Activity belong to: a web window can
    /// hold none.
    pub(super) fn parent(&self, app: &Rc<AppState>) -> gtk::Window {
        app.window.present();
        app.window.clone().upcast()
    }

    pub(super) fn set_mods(&self, enabled: &[String], application_id: Snowflake) {
        self.0.set_scripts(crate::activity_mods::as_scripts(enabled, application_id));
    }
}
