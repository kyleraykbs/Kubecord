//! Keeps when people were last seen across restarts, one file per account
//! (`last-seen/<user>.json` in the data folder). See [`kc_state::last_seen`].

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use kc_core::Snowflake;
use kc_state::Store;
use kc_state::time::unix_millis_now;

/// How often it is saved. The app may end at any time (a phone ends it
/// without a word), so at most this much is lost.
pub const EVERY: Duration = Duration::from_secs(120);

fn path(user: Snowflake) -> Option<PathBuf> {
    Some(kc_core::paths::data_dir().ok()?.join("last-seen").join(format!("{user}.json")))
}

fn read(path: &Path) -> HashMap<Snowflake, u64> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<BTreeMap<String, u64>>(&bytes).ok())
        .into_iter()
        .flatten()
        .filter_map(|(user, at)| Some((user.parse().ok()?, at)))
        .collect()
}

fn write(path: &Path, seen: &HashMap<Snowflake, u64>) -> Result<(), String> {
    let named: BTreeMap<String, u64> = seen.iter().map(|(user, at)| (user.to_string(), *at)).collect();
    let bytes = serde_json::to_vec(&named).map_err(|error| error.to_string())?;
    if let Some(dir) = path.parent() {
        kc_core::paths::ensure_dir(dir).map_err(|error| error.to_string())?;
    }
    kc_core::paths::replace_file(path, &bytes).map_err(|error| error.to_string())
}

/// Of one account's session.
#[derive(Default)]
pub struct Keeper {
    file: Option<PathBuf>,
    /// Statuses are as of now: not while the connection is lost.
    connected: bool,
}

impl Keeper {
    /// The account is known and connected.
    pub fn ready(&mut self, store: &Store) {
        self.connected = true;
        if self.file.is_none()
            && let Some(file) = store.read(|state| state.my_id()).and_then(path)
        {
            self.load(store, file);
        }
    }

    fn load(&mut self, store: &Store, file: PathBuf) {
        let before = read(&file);
        store.write(|state| {
            for (user, at) in before {
                state.last_seen.note(user, at);
            }
        });
        self.file = Some(file);
    }

    pub fn resumed(&mut self) {
        self.connected = true;
    }

    /// The connection is gone: who was online was last seen now.
    pub fn lost(&mut self, store: &Store) {
        self.save(store);
        self.connected = false;
    }

    pub fn save(&self, store: &Store) {
        let Some(file) = &self.file else { return };
        let seen = store.write(|state| {
            if self.connected {
                state.note_online(unix_millis_now());
            }
            state.last_seen.trim();
            state.last_seen.take_changed().then(|| state.last_seen.all().clone())
        });
        if let Some(seen) = seen
            && let Err(error) = write(file, &seen)
        {
            tracing::warn!(error, "could not save when people were last seen");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn friend(status: &str) -> Store {
        let store = Store::new();
        store.apply("RELATIONSHIP_ADD", &json!({"id": "2", "type": 1, "user": {"id": "2", "username": "ada"}}));
        store.apply("PRESENCE_UPDATE", &json!({"user": {"id": "2"}, "status": status, "activities": [], "client_status": {}}));
        store
    }

    #[test]
    fn it_is_there_after_a_restart_and_not_made_up_while_disconnected() {
        let dir = std::env::temp_dir().join(format!("kc-last-seen-{}", std::process::id()));
        let file = dir.join("1.json");
        let store = friend("online");
        let mut keeper = Keeper { file: None, connected: true };
        keeper.load(&store, file.clone());
        keeper.lost(&store);
        let seen = read(&file)[&Snowflake(2)];
        assert!(unix_millis_now() - seen < 60_000);
        std::thread::sleep(Duration::from_millis(5));
        keeper.save(&store);
        assert_eq!(read(&file)[&Snowflake(2)], seen, "nobody is watched while disconnected");

        let after = friend("offline");
        assert_eq!(after.read(|state| state.last_seen(Snowflake(2))), None);
        Keeper::default().load(&after, file);
        assert_eq!(after.read(|state| state.last_seen(Snowflake(2))), Some(seen));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
