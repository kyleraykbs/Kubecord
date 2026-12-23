//! What was typed and not sent, kept over a restart (kc-app's
//! [`kc_app::drafts`], in the desktop's format).

use std::sync::Arc;

use kc_app::drafts::{Draft, Drafts, SAVE_DELAY};
use kc_core::Snowflake;
use serde_json::{Value, json};

use super::{Inner, Shared, accounts, to_json};

/// The drafts of every account on this phone, read when first needed.
#[derive(Default)]
pub(super) struct Kept {
    drafts: Option<Drafts>,
    saving: bool,
}

/// What the account in front is called in the file: its key, known before
/// Discord says who it is.
fn owner(inner: &Inner) -> Option<String> {
    inner.session.as_ref()?;
    Some(accounts::stored_key(&inner.key).to_owned())
}

impl Shared {
    /// The account's drafts by channel; null when signed out.
    pub(super) fn drafts(&self) -> Value {
        let mut inner = self.lock();
        let Some(owner) = owner(&inner) else { return Value::Null };
        let drafts = inner.kept.drafts.get_or_insert_with(Drafts::read).of(&owner);
        json!({"account": owner, "drafts": to_json(drafts)})
    }

    /// Files what a channel's message box holds, and writes it down shortly.
    pub(super) fn keep_draft(self: &Arc<Self>, account: Option<String>, channel: Snowflake, draft: Draft) {
        {
            let mut inner = self.lock();
            let Some(owner) = account.or_else(|| owner(&inner)) else { return };
            // Logged out meanwhile: nothing more of it is kept.
            if !inner.everyone().any(|(_, key, _)| accounts::stored_key(key) == owner) {
                return;
            }
            let changed = inner.kept.drafts.get_or_insert_with(Drafts::read).store(&owner, channel, draft);
            if !changed || std::mem::replace(&mut inner.kept.saving, true) {
                return;
            }
        }
        let shared = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(SAVE_DELAY).await;
            // Written under the lock, so an older copy never lands last.
            let mut inner = shared.lock();
            inner.kept.saving = false;
            if let Some(drafts) = &inner.kept.drafts {
                drafts.write();
            }
        });
    }

    /// An account was logged out: its drafts go with it.
    pub(super) fn forget_drafts(&self, key: &str) {
        let mut inner = self.lock();
        let drafts = inner.kept.drafts.get_or_insert_with(Drafts::read);
        if drafts.forget(accounts::stored_key(key)) {
            drafts.write();
        }
    }
}
