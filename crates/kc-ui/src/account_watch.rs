//! Acts on what kc-app's [`kc_app::account_watch`] noticed about the account.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use kc_core::Snowflake;
use kc_state::Store;

pub(crate) use kc_app::account_watch::*;

use crate::session::AccountId;
use crate::shell::AppState;

thread_local! {
    /// Accounts whose snapshot is due to be redone.
    static SNAPSHOT_QUEUED: RefCell<HashSet<AccountId>> = RefCell::new(HashSet::new());
}

/// How long after a change the snapshot is redone (changes come in runs).
const SNAPSHOT_DELAY: Duration = Duration::from_secs(3);

impl AppState {
    /// One of the account features' gateway findings arrived.
    pub(crate) fn account_change(self: &Rc<Self>, account: AccountId, change: AccountChange) {
        match change {
            AccountChange::Ready { auth_session_id_hash } => {
                if let Some(hash) = auth_session_id_hash {
                    set_auth_session_hash(account, hash);
                }
                self.removals_after_login(account);
            }
            AccountChange::Removed(removal) => self.removed(account, removal),
            AccountChange::Changed => self.queue_snapshot(account),
            AccountChange::Joined { guild_id, name } => self.joined_server(account, guild_id, name),
            AccountChange::Sessions(kinds) => self.sessions_seen(account, &kinds),
        }
    }

    /// A signed-in account's user id (once READY is in) and store.
    pub(crate) fn account_owner(&self, account: AccountId) -> Option<(Snowflake, Store)> {
        let model = self.model.borrow();
        let session = model.sessions.get(&account)?;
        let user_id = session
            .store
            .read(|state| state.me.as_ref().map(|me| me.id))
            .or(session.account.user_id)?;
        Some((user_id, session.store.clone()))
    }

    /// The account's name as the account menu shows it.
    pub(crate) fn account_label(&self, account: AccountId) -> String {
        self.model
            .borrow()
            .sessions
            .get(&account)
            .map(|session| session.account.display_name().to_owned())
            .unwrap_or_default()
    }

    /// More than one account is signed in: notices say which.
    pub(crate) fn several_accounts(&self) -> bool {
        self.model.borrow().sessions.len() > 1
    }

    /// Redoes the account's snapshot a moment from now (once for a run of
    /// changes), so what it had stays known for the next login.
    fn queue_snapshot(self: &Rc<Self>, account: AccountId) {
        if !SNAPSHOT_QUEUED.with_borrow_mut(|queued| queued.insert(account)) {
            return;
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(SNAPSHOT_DELAY, move || {
            SNAPSHOT_QUEUED.with_borrow_mut(|queued| queued.remove(&account));
            if let Some(app) = app.upgrade() {
                app.retake_snapshot(account);
            }
        });
    }

    fn retake_snapshot(&self, account: AccountId) {
        let Some((user_id, store)) = self.account_owner(account) else {
            return;
        };
        let mut now = store.read(Snapshot::of);
        let changed = with_saved(user_id, |saved| {
            // Not before this login's READY was compared with it.
            let Some(old) = &saved.snapshot else {
                return false;
            };
            now.keep_names(old);
            if now.is_empty() || &now == old {
                return false;
            }
            saved.snapshot = Some(now);
            true
        });
        if changed {
            write_saved(user_id);
        }
    }
}
