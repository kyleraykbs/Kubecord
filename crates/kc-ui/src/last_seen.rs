//! When people were last seen online, shown where their status is.
//!
//! Discord never says: Kubecord notes it itself (see `kc_app::last_seen`).

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use kc_core::Snowflake;
use kc_state::State;
use kc_state::time::unix_millis_now;

use crate::shell::AppState;
use crate::widgets::status_label;

/// Says where the time comes from.
pub(crate) const NOTE: &str = "When this Kubecord last saw them online or writing. Discord does not tell.";

/// "Last seen 5 minutes ago" for someone offline, where that is known.
pub(crate) fn seen(state: &State, user: Snowflake) -> Option<String> {
    let at = state.last_seen(user)?;
    Some(kc_state::last_seen_words(at, unix_millis_now()))
}

/// Someone's status in words: when they were last seen in place of "Offline".
pub(crate) fn status_words(state: &State, user: Snowflake) -> String {
    seen(state, user).unwrap_or_else(|| status_label(&state.dot_status(user)).to_owned())
}

impl AppState {
    /// The words grow old: they are written again every minute, where they
    /// show.
    pub(crate) fn keep_last_seen_fresh(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        glib::timeout_add_seconds_local(60, move || {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if app.window.is_mapped() {
                app.render_dm_status();
                if app.friends_box.is_mapped() {
                    app.queue_friends();
                }
            }
            glib::ControlFlow::Continue
        });
    }

    /// Under the name in the header of a one-to-one DM: their status, or
    /// when they were last seen.
    pub(crate) fn render_dm_status(&self) {
        let words = self
            .with_session(|session| {
                let channel = session.selected_channel?;
                session.store.read(|state| {
                    let user = state.channels.get(&channel)?.dm_recipient()?.id;
                    Some((status_words(state, user), seen(state, user).is_some()))
                })
            })
            .flatten();
        if let Some((words, seen)) = words {
            self.channel_topic_label.set_label(&words);
            self.channel_topic_label.set_tooltip_text(seen.then_some(NOTE));
        }
    }
}
