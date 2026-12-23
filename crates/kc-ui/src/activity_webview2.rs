//! What shows an Activity on Windows: a window with WebView2.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use kc_core::Snowflake;
use serde_json::json;

use super::frame::Frame;
use crate::activity_mods::{RunAt, World};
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
        self.0.set_scripts(scripts(enabled, application_id));
    }
}

/// The switched-on mods for `application_id` as scripts that act only in
/// the Activity's own frame. WebView2 has no separate world for scripts, so
/// mods that ask for one share the page's.
fn scripts(enabled: &[String], application_id: Snowflake) -> Vec<String> {
    let origin = json!(format!("https://{application_id}.discordsays.com"));
    let mut scripts = Vec::new();
    for found in crate::activity_mods::enabled_for(application_id, enabled) {
        let (sources, styles) = match found.sources() {
            Ok(sources) => sources,
            Err(error) => {
                tracing::warn!(activity_mod = %found.id, %error, "activity mod not loaded");
                continue;
            }
        };
        let at_end = |body: &str| {
            format!(
                "if (location.origin === {origin}) {{ const run = () => {{ {body}\n}}; \
                 document.readyState === \"loading\" ? addEventListener(\"DOMContentLoaded\", run) : run(); }}"
            )
        };
        for source in &sources {
            scripts.push(match found.run_at {
                RunAt::Start => format!("if (location.origin === {origin}) {{ {source}\n}}"),
                RunAt::End => at_end(source),
            });
        }
        for style in &styles {
            scripts.push(at_end(&format!(
                "const style = document.createElement(\"style\"); style.textContent = {}; document.head.append(style);",
                json!(style)
            )));
        }
        let shares_page = found.world == World::Isolated;
        tracing::info!(activity_mod = %found.id, app = %application_id, shares_page, "activity mod loaded");
    }
    scripts
}
