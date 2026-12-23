//! The message log on the phone: kc-app keeps the messages as they come;
//! here they are put back where they were in the chat, as the desktop does,
//! and what to keep is chosen.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use kc_app::logger::{self, Keep, KeepPair, LoggerPrefs};
use kc_core::Snowflake;
use kc_app::session::AccountId;
use serde_json::{Value, json};

use super::{Shared, changed, pins, to_json};

/// What has expired goes at the start and then this often.
const PRUNE_EVERY: Duration = Duration::from_secs(60 * 60);

/// As on the desktop, except that nothing is downloaded to keep it (the
/// phone may be on mobile data) and the log stays small.
fn defaults() -> LoggerPrefs {
    let desktop = LoggerPrefs::default();
    let text = |pair: KeepPair| KeepPair { text: pair.text, media: Keep::Off };
    LoggerPrefs {
        viewed: text(desktop.viewed),
        notifying: text(desktop.notifying),
        other: text(desktop.other),
        pinned_servers: text(desktop.pinned_servers),
        pinned_dms: text(desktop.pinned_dms),
        pinned_people: text(desktop.pinned_people),
        week_cap_mb: 256,
        month_cap_mb: 512,
        year_cap_mb: 1024,
        ..desktop
    }
}

fn path() -> Option<PathBuf> {
    kc_core::paths::data_dir().ok().map(|dir| dir.join("message-log.json"))
}

fn saved() -> LoggerPrefs {
    path()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(defaults)
}

fn save(prefs: &LoggerPrefs) -> std::io::Result<()> {
    let Some(path) = path() else { return Ok(()) };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(prefs)?)?;
    std::fs::rename(temporary, path)
}

/// Starts keeping what was chosen, and dropping what has expired.
pub(super) fn start(runtime: &tokio::runtime::Handle) {
    logger::set_prefs(saved(), Default::default());
    runtime.spawn(async {
        loop {
            let _ = tokio::task::spawn_blocking(logger::prune).await;
            tokio::time::sleep(PRUNE_EVERY).await;
        }
    });
}

/// What is kept, the choices there are, and what the log holds.
pub(super) async fn settings() -> Value {
    let (all, deleted, bytes) = tokio::task::spawn_blocking(logger::stats).await.unwrap_or_default();
    json!({
        "prefs": to_json(saved()),
        "keeps": Keep::ALL.iter().map(|keep| json!({"key": to_json(keep), "label": keep.label()})).collect::<Vec<_>>(),
        "messages": all,
        "deleted": deleted,
        "bytes": bytes,
    })
}

impl Shared {
    pub(super) fn set_log_prefs(&self, prefs: &LoggerPrefs) {
        logger::set_prefs(*prefs, Default::default());
        if let Err(error) = save(prefs) {
            tracing::warn!(%error, "could not save what the message log keeps");
            self.notice("Could not save this setting");
        }
    }

    fn store(&self) -> Option<kc_state::Store> {
        self.lock().session.as_ref().map(|session| session.store.clone())
    }

    /// Which channel is being read, for how long its messages are kept.
    pub(super) fn note_viewed(&self, shown: bool) {
        let inner = self.lock();
        if let (Some(account), Some(session)) = (inner.account, &inner.session) {
            logger::set_viewed(account, session.selected_channel.filter(|_| shown));
        }
    }

    /// A message was deleted: it stays, marked, when the log kept it.
    pub(super) fn keep_deleted(&self, channel: Snowflake, message: Snowflake) {
        if let (Some(kept), Some(store)) = (logger::deleted(message), self.store()) {
            store.write(|state| logger::put_back(state, channel, kept));
        }
    }

    /// An edit replaced a message: its earlier versions go back on it.
    pub(super) fn attach_edits(&self, channel: Snowflake, message: Snowflake) {
        let edits = logger::edits(message);
        if edits.is_empty() {
            return;
        }
        if let Some(store) = self.store() {
            store.write(|state| {
                if let Some(buffer) = state.messages.get_mut(&channel) {
                    buffer.update_with(message, |message| message.edits = edits);
                }
            });
        }
    }

    /// Puts what the log keeps of `channel` with the messages loaded.
    pub(super) fn merge_logged(self: &Arc<Self>, channel: Snowflake) {
        let Some(store) = self.store() else { return };
        let Some((low, high)) = store.read(|state| logger::logged_span(state, channel)) else { return };
        let shared = self.clone();
        self.runtime.spawn_blocking(move || {
            let found = (logger::deleted_between(channel, low, high), logger::edits_between(channel, low, high));
            let (added, edited) = store.write(|state| logger::apply_logged(state, channel, found));
            if !added.is_empty() || !edited.is_empty() {
                shared.mark(changed::MESSAGES);
            }
        });
    }

    /// Takes a message out of the log, or only its earlier versions.
    pub(super) fn forget_logged(&self, channel: Snowflake, message: Snowflake, only_edits: bool) {
        if only_edits {
            logger::forget_edits(message);
        } else {
            logger::forget(message);
        }
        if let Some(store) = self.store() {
            store.write(|state| {
                let Some(buffer) = state.messages.get_mut(&channel) else { return };
                if only_edits {
                    buffer.update_with(message, |message| message.edits.clear());
                } else {
                    buffer.remove(message);
                }
            });
        }
        self.mark(changed::MESSAGES);
    }

    pub(super) fn clear_log(&self) {
        logger::clear();
        let stores: Vec<_> = self.lock().everyone().map(|(_, _, session)| session.store.clone()).collect();
        for store in stores {
            store.write(|state| {
                for buffer in state.messages.values_mut() {
                    let kept: Vec<(Snowflake, bool)> = buffer
                        .messages()
                        .iter()
                        .filter(|message| message.deleted || !message.edits.is_empty())
                        .map(|message| (message.id, message.deleted))
                        .collect();
                    for (id, deleted) in kept {
                        if deleted {
                            buffer.remove(id);
                        } else {
                            buffer.update_with(id, |message| message.edits.clear());
                        }
                    }
                }
            });
        }
        self.mark(changed::MESSAGES);
    }

    pub(super) fn pins_changed(&self) {
        let account = self.lock().account;
        if let Some(account) = account {
            self.note_pins(account);
        }
    }

    /// What is pinned may be kept longer: the DMs, and the people in them.
    /// (The phone has no pinned servers.)
    pub(super) fn note_pins(&self, account: AccountId) {
        let store = self.lock().aside(account, |inner| inner.session.as_ref().map(|session| session.store.clone()));
        let Some(store) = store.flatten() else { return };
        let pins = store.read(|state| {
            let dms: std::collections::HashSet<Snowflake> = pins(state).into_iter().collect();
            let me = state.my_id();
            let people = dms
                .iter()
                .filter_map(|id| state.channels.get(id))
                .flat_map(|channel| channel.recipients.iter().flatten().map(|person| person.id))
                .filter(|id| Some(*id) != me)
                .collect();
            logger::Pins { dms, people, ..Default::default() }
        });
        logger::set_pins(account, pins);
    }
}
