//! DMs and group DMs pinned to the top of the DM list, in the order they
//! were pinned or dragged to. Discord has no such thing, so the pins are
//! local: kept per account (by user id) in `dm_pins.json` in the data folder.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use kc_core::Snowflake;

const FILE: &str = "dm_pins.json";

#[derive(Default, Serialize, Deserialize)]
struct Record {
    /// Per account (its user id): the pinned channels' ids, in order.
    #[serde(default)]
    accounts: HashMap<String, Vec<String>>,
}

static RECORD: Mutex<Option<Record>> = Mutex::new(None);

fn path() -> Option<std::path::PathBuf> {
    kc_core::paths::data_dir().ok().map(|dir| dir.join(FILE))
}

fn with_record<R>(f: impl FnOnce(&mut Record) -> R) -> R {
    let mut slot = RECORD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(slot.get_or_insert_with(|| {
        path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }))
}

/// `pins` with `moved` taken out and put back before `target`, or after it
/// with `after`. Unchanged when either is not pinned.
pub fn moved(pins: &[Snowflake], moved: Snowflake, target: Snowflake, after: bool) -> Vec<Snowflake> {
    if moved == target || !pins.contains(&moved) || !pins.contains(&target) {
        return pins.to_vec();
    }
    let mut list: Vec<Snowflake> = pins.iter().copied().filter(|id| *id != moved).collect();
    let at = list.iter().position(|id| *id == target).unwrap_or(list.len());
    list.insert(if after { at + 1 } else { at }, moved);
    list
}

/// The pinned DMs saved for the account of user `user`.
pub fn pinned(user: Snowflake) -> Vec<Snowflake> {
    with_record(|record| {
        record
            .accounts
            .get(&user.to_string())
            .map(|pins| pins.iter().filter_map(|id| id.parse().ok()).collect())
            .unwrap_or_default()
    })
}

/// Saves `user`'s pinned DMs.
pub fn set(user: Snowflake, pins: &[Snowflake]) {
    let text = with_record(|record| {
        if pins.is_empty() {
            record.accounts.remove(&user.to_string());
        } else {
            record.accounts.insert(user.to_string(), pins.iter().map(Snowflake::to_string).collect());
        }
        serde_json::to_string(record).ok()
    });
    let (Some(path), Some(text)) = (path(), text) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(error) = std::fs::write(&path, text) {
        tracing::debug!(%error, "could not save the DM pins");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[u64]) -> Vec<Snowflake> {
        list.iter().map(|id| Snowflake::new(*id)).collect()
    }

    #[test]
    fn moving_a_pin_puts_it_beside_the_target() {
        let pins = ids(&[1, 2, 3, 4]);
        let s = Snowflake::new;
        assert_eq!(moved(&pins, s(4), s(1), false), ids(&[4, 1, 2, 3]));
        assert_eq!(moved(&pins, s(1), s(3), true), ids(&[2, 3, 1, 4]));
        assert_eq!(moved(&pins, s(2), s(4), true), ids(&[1, 3, 4, 2]));
        // Onto itself, or something not pinned: nothing moves.
        assert_eq!(moved(&pins, s(2), s(2), true), pins);
        assert_eq!(moved(&pins, s(9), s(2), true), pins);
    }
}
