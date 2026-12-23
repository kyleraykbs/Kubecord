//! The message log (kc-app's [`kc_app::logger`]) and this window's chat: what
//! it kept put back where the messages were.

use std::rc::Rc;

use kc_core::Snowflake;

pub(crate) use kc_app::logger::*;

use crate::session::AccountId;

impl crate::shell::AppState {
    /// Puts a message that was just deleted back in `account`'s store from
    /// the log (marked deleted), when the log kept it and it belongs in the
    /// loaded stretch of its channel. False when it goes away as usual.
    pub(crate) fn keep_deleted(&self, account: AccountId, channel: Snowflake, message_id: Snowflake) -> bool {
        let Some(message) = deleted(message_id) else {
            return false;
        };
        let store = self
            .model
            .borrow()
            .sessions
            .get(&account)
            .map(|session| session.store.clone());
        let Some(store) = store else {
            return false;
        };
        store.write(|state| {
            let Some(buffer) = state.messages.get_mut(&channel) else {
                return false;
            };
            let messages = buffer.messages();
            let (Some(first), Some(last)) = (messages.first(), messages.last()) else {
                return false;
            };
            let inside = message_id >= first.id && (message_id <= last.id || !buffer.is_detached());
            if inside {
                buffer.insert(message);
            }
            inside
        })
    }

    /// Gives a message in `account`'s store the earlier versions of its text
    /// the log kept (after an edit replaced it).
    pub(crate) fn attach_edits(&self, account: AccountId, channel: Snowflake, message_id: Snowflake) {
        let found = edits(message_id);
        if found.is_empty() {
            return;
        }
        let store = self
            .model
            .borrow()
            .sessions
            .get(&account)
            .map(|session| session.store.clone());
        if let Some(store) = store {
            store.write(|state| {
                if let Some(buffer) = state.messages.get_mut(&channel) {
                    buffer.update_with(message_id, |message| message.edits = found);
                }
            });
        }
    }

    pub(crate) fn store_of(&self, account: AccountId) -> Option<kc_state::Store> {
        self.model.borrow().sessions.get(&account).map(|session| session.store.clone())
    }

    /// Puts what the log keeps of `channel` (deleted messages, earlier
    /// versions) with the messages loaded, and in the chat if it is open.
    /// The log is asked off the main thread: it is big, and another pass
    /// may be using it.
    pub(crate) fn merge_logged_later(self: &Rc<Self>, account: AccountId, channel: Snowflake) {
        let Some(store) = self.store_of(account) else {
            return;
        };
        let Some((low, high)) = store.read(|state| logged_span(state, channel)) else {
            return;
        };
        self.spawn(
            async move {
                tokio::task::spawn_blocking(move || (deleted_between(channel, low, high), edits_between(channel, low, high)))
                    .await
                    .ok()
            },
            move |app, found| {
                let Some(found) = found else {
                    return;
                };
                let Some(store) = app.store_of(account) else {
                    return;
                };
                let (added, edited) = store.write(|state| apply_logged(state, channel, found));
                crate::stalls::mark(format!("log: {} deleted, {} edited added", added.len(), edited.len()), None);
                for id in added {
                    app.message_added(channel, id);
                }
                for id in edited {
                    app.message_updated(channel, id);
                }
            },
        );
    }
}
