//! The dialogs of the safety limits (kc-app's `safety`): asking before an
//! action past the soft limit, refusing one past the hard limit.

use std::cell::RefCell;
use std::rc::Rc;

use libadwaita as adw;
use libadwaita::prelude::*;

use kc_app::safety;
pub(crate) use kc_app::safety::{Action, Verdict, logged_in};
use kc_core::Snowflake;

use crate::shell::AppState;

impl AppState {
    /// The signed-in account's user ID.
    fn safety_user(&self) -> Option<Snowflake> {
        let (_, _, store) = self.active()?;
        store.read(|state| state.me.as_ref().map(|me| me.id))
    }

    /// Whether the limits are on.
    pub(crate) fn safety_on(&self) -> bool {
        self.capture.borrow().safety_limits
    }

    /// Does `proceed` if the limits allow `action`: at once, after asking,
    /// or not at all (saying when it will be allowed).
    pub(crate) fn guard(self: &Rc<Self>, action: Action, proceed: impl FnOnce(&Rc<Self>) + 'static) {
        self.guard_with_cancel(
            action,
            proceed,
            |app, reason| {
                // Discord's lists of thresholds are not public; these are on
                // the safe side and can be switched off in Settings.
                let dialog = adw::AlertDialog::new(Some("Limit Reached"), Some(&reason));
                dialog.add_response("ok", "OK");
                dialog.set_default_response(Some("ok"));
                dialog.set_close_response("ok");
                dialog.present(Some(&app.window));
            },
            |_| {},
        );
    }

    /// [`Self::guard`], with `refused` (given the reason) instead of the
    /// "Limit Reached" alert, and `cancelled` when the user says no at the
    /// warning.
    pub(crate) fn guard_with_cancel(
        self: &Rc<Self>,
        action: Action,
        proceed: impl FnOnce(&Rc<Self>) + 'static,
        refused: impl FnOnce(&Rc<Self>, String) + 'static,
        cancelled: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        let Some(user) = self.safety_user() else {
            proceed(self);
            return;
        };
        let verdict = if self.safety_on() { safety::verdict(user, action) } else { Verdict::Allow };
        match verdict {
            Verdict::Allow => {
                safety::record(user, action);
                proceed(self);
            }
            Verdict::Warn(reason) => self.ask_anyway_or(
                action.verb(),
                &reason,
                move |app| {
                    safety::record(user, action);
                    proceed(app);
                },
                cancelled,
            ),
            Verdict::Block(reason) => refused(self, reason),
        }
    }

    /// Whether sending `text` to `channel` repeats a message just sent to
    /// other channels (and the limits are on).
    pub(crate) fn would_repeat(&self, channel: Snowflake, text: &str) -> bool {
        self.safety_on()
            && self.safety_user().is_some_and(|user| safety::repeats(user, channel, text))
    }

    /// Notes a message sent to `channel`, for [`Self::would_repeat`].
    pub(crate) fn note_sent(&self, channel: Snowflake, text: &str) {
        if let Some(user) = self.safety_user() {
            safety::record_message(user, channel, text);
        }
    }

    /// Asks before sending a message repeated across channels.
    pub(crate) fn ask_repeat(self: &Rc<Self>, send: impl FnOnce(&Rc<Self>) + 'static) {
        self.ask_anyway(
            "Send the Same Message Again?",
            "You've sent this message to other channels in the last few minutes. The same text posted to \
             several channels is what spam looks like to Discord.",
            send,
        );
    }

    /// Asks whether to go ahead despite `reason`; Cancel is the default.
    fn ask_anyway(self: &Rc<Self>, heading: &str, reason: &str, proceed: impl FnOnce(&Rc<Self>) + 'static) {
        self.ask_anyway_or(heading, reason, proceed, |_| {});
    }

    /// [`Self::ask_anyway`], calling `cancelled` when the answer is no.
    fn ask_anyway_or(
        self: &Rc<Self>,
        heading: &str,
        reason: &str,
        proceed: impl FnOnce(&Rc<Self>) + 'static,
        cancelled: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        let dialog = adw::AlertDialog::new(Some(heading), Some(reason));
        dialog.add_responses(&[("cancel", "Cancel"), ("anyway", "Do It Anyway")]);
        dialog.set_response_appearance("anyway", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let app = self.clone();
        let proceed = RefCell::new(Some(proceed));
        let cancelled = RefCell::new(Some(cancelled));
        dialog.connect_response(None, move |_, response| {
            if response == "anyway" {
                if let Some(proceed) = proceed.take() {
                    proceed(&app);
                }
            } else if let Some(cancelled) = cancelled.take() {
                cancelled(&app);
            }
        });
        dialog.present(Some(&self.window));
    }
}

/// The demo: notes `action` as done `age` seconds ago.
pub(crate) fn demo_record(app: &AppState, action: Action, age: u64) {
    if let Some(user) = app.safety_user() {
        safety::record_past(user, action, age);
    }
}
