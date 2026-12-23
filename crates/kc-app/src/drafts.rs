//! Drafts: what was typed and not sent in each channel, per account, and on
//! disk (`drafts.json` in the data folder, readable only by you), so a
//! restart or a crash loses nothing.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use kc_core::Snowflake;
use serde::{Deserialize, Serialize};

/// How long after the last keystroke drafts are written to disk.
pub const SAVE_DELAY: Duration = Duration::from_millis(800);

/// One channel's draft: the text, and the mentions and emoji in it with what
/// they stand for (`@Name` → `<@123>`), so they still send as mentions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub text: String,
    #[serde(default)]
    pub tokens: Vec<(String, String)>,
}

/// Drafts by account (its user ID) and channel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Drafts(BTreeMap<String, BTreeMap<String, Draft>>);

fn path() -> Option<PathBuf> {
    kc_core::paths::data_dir().ok().map(|dir| dir.join("drafts.json"))
}

impl Drafts {
    /// The drafts on disk; none when there are none, or they are unreadable.
    pub fn read() -> Self {
        path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Writes the drafts to disk (atomically, readable only by you).
    pub fn write(&self) {
        let Some(path) = path() else { return };
        let Ok(bytes) = serde_json::to_vec_pretty(self) else { return };
        if let Some(dir) = path.parent() {
            let _ = kc_core::paths::ensure_dir(dir);
        }
        let temporary = path.with_extension("json.tmp");
        if std::fs::write(&temporary, bytes).is_ok() {
            let _ = kc_core::paths::restrict(&temporary);
            if let Err(error) = std::fs::rename(&temporary, &path) {
                tracing::warn!(%error, "could not save drafts");
            }
        }
    }

    /// Files `draft` (an empty one removes it). Whether anything changed.
    pub fn store(&mut self, account: &str, channel: Snowflake, draft: Draft) -> bool {
        let channel = channel.to_string();
        let drafts = self.0.entry(account.to_owned()).or_default();
        let changed = if draft.text.trim().is_empty() {
            drafts.remove(&channel).is_some()
        } else {
            drafts.insert(channel, draft.clone()).as_ref() != Some(&draft)
        };
        if drafts.is_empty() {
            self.0.remove(account);
        }
        changed
    }

    /// Drops an account's drafts. Whether it had any.
    pub fn forget(&mut self, account: &str) -> bool {
        self.0.remove(account).is_some()
    }

    pub fn load(&self, account: &str, channel: Snowflake) -> Draft {
        self.0
            .get(account)
            .and_then(|drafts| drafts.get(&channel.to_string()))
            .cloned()
            .unwrap_or_default()
    }

    /// An account's drafts by channel.
    pub fn of(&self, account: &str) -> BTreeMap<String, Draft> {
        self.0.get(account).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Draft {
        Draft { text: text.into(), tokens: vec![] }
    }

    #[test]
    fn drafts_are_kept_per_account_and_channel_and_empty_ones_dropped() {
        let mut drafts = Drafts::default();
        let (a, b) = (Snowflake::new(10), Snowflake::new(11));
        assert!(drafts.store("1", a, text("hello")));
        assert!(drafts.store("2", a, text("other account")));
        assert_eq!(drafts.load("1", a).text, "hello");
        assert_eq!(drafts.load("1", b), Draft::default());
        assert_eq!(drafts.load("2", a).text, "other account");
        // Storing the same again is no change; clearing removes it.
        assert!(!drafts.store("1", a, text("hello")));
        assert!(drafts.store("1", a, text("   ")));
        assert_eq!(drafts.load("1", a), Draft::default());
        assert!(drafts.of("1").is_empty());
        assert!(!drafts.0.contains_key("1"));
    }

    #[test]
    fn drafts_round_trip_through_json() {
        let mut drafts = Drafts::default();
        let draft = Draft { text: "hi @Ada".into(), tokens: vec![("@Ada".into(), "<@2>".into())] };
        drafts.store("1", Snowflake::new(10), draft);
        let json = serde_json::to_string(&drafts).unwrap();
        assert_eq!(json, r#"{"1":{"10":{"text":"hi @Ada","tokens":[["@Ada","<@2>"]]}}}"#);
        assert_eq!(serde_json::from_str::<Drafts>(&json).unwrap(), drafts);
    }
}
