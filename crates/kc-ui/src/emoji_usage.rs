//! How often you use each emoji, learned from what you send.
//!
//! Every message you send is scanned for emoji (however they got there: the
//! picker, `:name:` autocomplete, a shortcode typed in full, or pasted), and
//! so is every reaction you add. The counts feed the picker's Frequently
//! Used section and put your favourites first when searching or completing
//! `:name`.
//!
//! Kept on this machine in `emoji_usage.json` beside `settings.json`. Keys
//! are the emoji itself for standard ones (in the `emojis` crate's form, so
//! `❤` and `❤️` count as one) and `custom:<id>` for server emoji (so a
//! rename keeps its count).

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use kc_core::Snowflake;
use kc_core::paths::{config_dir, ensure_dir};
use serde::{Deserialize, Serialize};

const FILE: &str = "emoji_usage.json";

/// One emoji's record.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Use {
    /// Times used.
    count: u32,
    /// When last used, in seconds since the epoch (breaks ties).
    last: u64,
}

/// An emoji from the usage record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Used {
    Standard(String),
    Custom(Snowflake),
}

thread_local! {
    /// Loaded from disk on first use.
    static USAGE: RefCell<Option<HashMap<String, Use>>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut HashMap<String, Use>) -> R) -> R {
    USAGE.with_borrow_mut(|usage| {
        let usage = usage.get_or_insert_with(load);
        f(usage)
    })
}

fn load() -> HashMap<String, Use> {
    config_dir()
        .ok()
        .and_then(|dir| std::fs::read(dir.join(FILE)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save(usage: &HashMap<String, Use>) {
    let Ok(dir) = config_dir() else {
        return;
    };
    if ensure_dir(&dir).is_err() {
        return;
    }
    let path = dir.join(FILE);
    match serde_json::to_vec(usage) {
        Ok(bytes) => {
            if let Err(error) = std::fs::write(&path, bytes) {
                tracing::warn!(%error, "could not save emoji usage");
            }
            let _ = kc_core::paths::restrict(&path);
        }
        Err(error) => tracing::warn!(%error, "could not encode emoji usage"),
    }
}

/// The usage key of a standard emoji.
pub(crate) fn standard_key(emoji: &str) -> String {
    emojis::get(emoji).map_or_else(|| emoji.to_owned(), |found| found.as_str().to_owned())
}

/// The usage key of a server emoji.
pub(crate) fn custom_key(id: Snowflake) -> String {
    format!("custom:{id}")
}

/// The usage key of a reaction's emoji as the API takes it: a standard
/// emoji, or `name:id` for a server one.
fn reaction_key(emoji: &str) -> String {
    match emoji.rsplit_once(':').and_then(|(_, id)| id.parse::<u64>().ok()) {
        Some(id) => custom_key(Snowflake(id)),
        None => standard_key(emoji),
    }
}

/// The emoji in a message as sent, as usage keys (repeats included).
/// Code (`inline` and fenced) is skipped, as it shows no emoji.
fn keys_in(content: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut rest = content;
    while !rest.is_empty() {
        // Code passes by uncounted.
        let skip = if let Some(after) = rest.strip_prefix("```") {
            Some(after.find("```").map_or(rest.len(), |end| end + 6))
        } else {
            rest.strip_prefix('`')
                .map(|after| after.find('`').map_or(rest.len(), |end| end + 2))
        };
        if let Some(skip) = skip {
            rest = &rest[skip..];
            continue;
        }
        // `<:name:id>` or `<a:name:id>`.
        if let Some(after) = rest.strip_prefix('<')
            && let Some(end) = after.find('>')
        {
            let inner = &after[..end];
            let body = inner.strip_prefix("a:").or_else(|| inner.strip_prefix(':'));
            if let Some((name, id)) = body.and_then(|body| body.split_once(':'))
                && !name.is_empty()
                && let Ok(id) = id.parse::<u64>()
            {
                keys.push(custom_key(Snowflake(id)));
                rest = &after[end + 1..];
                continue;
            }
        }
        // Plain text up to the next code span or `<`, searched for emoji.
        let next = rest
            .char_indices()
            .skip(1)
            .find(|(_, c)| matches!(c, '`' | '<'))
            .map_or(rest.len(), |(index, _)| index);
        for segment in crate::discord_emoji::split_with(&rest[..next], &|candidate| {
            emojis::get(candidate).is_some()
        }) {
            if let crate::discord_emoji::Segment::Emoji(emoji) = segment {
                keys.push(standard_key(&emoji));
            }
        }
        rest = &rest[next..];
    }
    keys
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn record_keys(keys: Vec<String>) {
    if keys.is_empty() {
        return;
    }
    let now = now();
    with(|usage| {
        for key in keys {
            let entry = usage.entry(key).or_default();
            entry.count = entry.count.saturating_add(1);
            entry.last = now;
        }
        save(usage);
    });
}

/// Counts the emoji in a message just sent.
pub(crate) fn record_message(content: &str) {
    record_keys(keys_in(content));
}

/// Counts a reaction just added (`emoji` as the API takes it).
pub(crate) fn record_reaction(emoji: &str) {
    record_keys(vec![reaction_key(emoji)]);
}

/// A sort key putting the most used first (then the most recently used).
pub(crate) fn rank(key: &str) -> std::cmp::Reverse<(u32, u64)> {
    with(|usage| {
        let entry = usage.get(key).copied().unwrap_or_default();
        std::cmp::Reverse((entry.count, entry.last))
    })
}

/// Every emoji used, most used first.
pub(crate) fn most_used() -> Vec<Used> {
    let mut entries: Vec<(String, Use)> =
        with(|usage| usage.iter().map(|(key, entry)| (key.clone(), *entry)).collect());
    entries.sort_by(|(a_key, a), (b_key, b)| {
        (b.count, b.last).cmp(&(a.count, a.last)).then_with(|| a_key.cmp(b_key))
    });
    entries
        .into_iter()
        .filter(|(_, entry)| entry.count > 0)
        .filter_map(|(key, _)| match key.strip_prefix("custom:") {
            Some(id) => id.parse::<u64>().ok().map(|id| Used::Custom(Snowflake(id))),
            None => Some(Used::Standard(key)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_standard_and_server_emoji_outside_code() {
        assert_eq!(
            keys_in("hi 🧡🧡 <:kc:123> <a:spin:456> `🙂` ```\n😀\n``` 👍🏽 <b>"),
            vec![
                "🧡".to_owned(),
                "🧡".to_owned(),
                "custom:123".to_owned(),
                "custom:456".to_owned(),
                "👍🏽".to_owned(),
            ]
        );
    }

    #[test]
    fn heart_with_or_without_selector_is_one_emoji() {
        assert_eq!(standard_key("\u{2764}"), standard_key("\u{2764}\u{fe0f}"));
    }

    #[test]
    fn reactions_key_server_emoji_by_id() {
        assert_eq!(reaction_key("kc:123"), "custom:123");
        assert_eq!(reaction_key("🧡"), "🧡");
    }
}
