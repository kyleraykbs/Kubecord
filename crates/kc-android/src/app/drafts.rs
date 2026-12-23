//! What was typed and not sent, kept over a restart (kc-app's
//! [`kc_app::drafts`], in the desktop's format).

use std::sync::Arc;

use kc_app::drafts::{Draft, Drafts, SAVE_DELAY};
use kc_core::Snowflake;
use serde_json::{Value, json};

use super::{Inner, Shared, to_json};

/// The drafts of every account on this phone, read when first needed.
#[derive(Default)]
pub(super) struct Kept {
    drafts: Option<Drafts>,
    saving: bool,
}

fn owner(inner: &Inner) -> Option<String> {
    let session = inner.session.as_ref()?;
    let id = session.user.as_ref().map(|user| user.id).or(session.account.user_id);
    id.or_else(|| session.store.read(|state| state.me.as_ref().map(|me| me.id))).map(|id| id.to_string())
}

impl Shared {
    /// The account's drafts by channel; none while it is not known whose
    /// account this is.
    pub(super) fn drafts(&self) -> Value {
        let mut inner = self.lock();
        let Some(owner) = owner(&inner) else { return Value::Null };
        let drafts = inner.kept.drafts.get_or_insert_with(Drafts::read).of(&owner);
        json!({"account": owner, "drafts": to_json(drafts)})
    }

    /// Files what a channel's message box holds, and writes it down shortly.
    pub(super) fn keep_draft(self: &Arc<Self>, channel: Snowflake, draft: Draft) {
        {
            let mut inner = self.lock();
            let Some(owner) = owner(&inner) else { return };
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
}
