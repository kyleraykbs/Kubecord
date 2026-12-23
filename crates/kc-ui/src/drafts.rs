//! Drafts: what was typed in each channel's message box, kept per account
//! and channel, so switching away and back finds it again, and on disk
//! (`$XDG_DATA_HOME/kubecord/drafts.json`, readable only by you), so a
//! restart or a crash loses nothing.
//!
//! The message box shows one channel's draft at a time: [`AppState::sync_draft`]
//! notices when the account or channel changed (it runs whenever the box is
//! redrawn), files the text under the old one and brings up the new one's.
//! Editing a message borrows the box: the draft is set aside and comes back
//! when the edit is sent or cancelled.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib;
use kc_app::drafts::{Draft, Drafts, SAVE_DELAY};
use kc_core::Snowflake;

use crate::shell::AppState;

/// Whose draft the message box shows: account and channel.
type Owner = (String, Snowflake);

thread_local! {
    static DRAFTS: RefCell<Option<Drafts>> = const { RefCell::new(None) };
    static OWNER: RefCell<Option<Owner>> = const { RefCell::new(None) };
    /// The box holds a message being edited; its draft is stored aside.
    static EDITING: Cell<bool> = const { Cell::new(false) };
    /// A draft is being put into the box: not typing.
    static LOADING: Cell<bool> = const { Cell::new(false) };
    static SAVE_PENDING: Cell<bool> = const { Cell::new(false) };
}

fn with_drafts<R>(work: impl FnOnce(&mut Drafts) -> R) -> R {
    DRAFTS.with_borrow_mut(|slot| work(slot.get_or_insert_with(Drafts::read)))
}

/// Files `draft` under `owner` (an empty one removes it).
fn store(owner: &Owner, draft: Draft) -> bool {
    with_drafts(|drafts| drafts.store(&owner.0, owner.1, draft))
}

fn load(owner: &Owner) -> Draft {
    with_drafts(|drafts| drafts.load(&owner.0, owner.1))
}

/// Writes the drafts to disk now.
pub(crate) fn save_now() {
    SAVE_PENDING.set(false);
    DRAFTS.with_borrow(|drafts| {
        if let Some(drafts) = drafts {
            drafts.write();
        }
    });
}

fn save_soon() {
    if SAVE_PENDING.replace(true) {
        return;
    }
    glib::timeout_add_local_once(SAVE_DELAY, save_now);
}

/// Whether a draft is being put into the message box right now (so the
/// change is not typing).
pub(crate) fn loading() -> bool {
    LOADING.get()
}

impl AppState {
    /// The account (its user ID, else its session) and channel whose draft
    /// the message box should show.
    fn draft_owner(&self) -> Option<Owner> {
        let (account, ..) = self.active()?;
        self.with_session(|session| {
            let channel = session.selected_channel?;
            let key = session
                .account
                .user_id
                .map_or_else(|| format!("session-{account}"), |id| id.to_string());
            Some((key, channel))
        })
        .flatten()
    }

    fn current_draft(&self) -> Draft {
        Draft {
            text: self.composer_text(),
            tokens: crate::composer::composer_tokens(),
        }
    }

    fn show_draft(&self, draft: Draft) {
        LOADING.set(true);
        self.set_composer_text(&draft.text);
        crate::composer::set_composer_tokens(draft.tokens);
        LOADING.set(false);
    }

    /// Brings up the right draft when the account or channel changed: the
    /// box's text is filed under the one it belonged to, and the new one's
    /// draft takes its place. Cheap when nothing changed.
    pub(crate) fn sync_draft(&self) {
        let now = self.draft_owner();
        if OWNER.with_borrow(|owner| *owner == now) {
            return;
        }
        if let Some(previous) = OWNER.with_borrow(Clone::clone)
            && !EDITING.replace(false)
            && store(&previous, self.current_draft())
        {
            save_soon();
        }
        EDITING.set(false);
        OWNER.with_borrow_mut(|owner| owner.clone_from(&now));
        match &now {
            Some(owner) => self.show_draft(load(owner)),
            None => self.show_draft(Draft::default()),
        }
    }

    /// After typing: keeps the draft current and saves it shortly.
    pub(crate) fn note_draft_changed(&self) {
        if LOADING.get() || EDITING.get() {
            return;
        }
        let Some(owner) = OWNER.with_borrow(Clone::clone) else {
            return;
        };
        if store(&owner, self.current_draft()) {
            save_soon();
        }
    }

    /// Editing a message borrows the box: the draft is set aside first.
    pub(crate) fn set_draft_aside(&self) {
        if EDITING.get() {
            return;
        }
        if let Some(owner) = OWNER.with_borrow(Clone::clone)
            && store(&owner, self.current_draft())
        {
            save_soon();
        }
        EDITING.set(true);
    }

    /// The edit is sent or cancelled: the draft comes back.
    pub(crate) fn restore_draft_after_edit(&self) {
        if !EDITING.replace(false) {
            return;
        }
        let draft = OWNER.with_borrow(|owner| owner.as_ref().map(load)).unwrap_or_default();
        self.show_draft(draft);
    }

    /// A sent message: its draft is gone, on disk too.
    pub(crate) fn clear_draft(self: &Rc<Self>) {
        if let Some(owner) = OWNER.with_borrow(Clone::clone)
            && store(&owner, Draft::default())
        {
            save_soon();
        }
    }
}
