//! The volume you set for each person's voice and for their stream's sound,
//! remembered across restarts (`$XDG_CONFIG_HOME/kubecord/volumes.json`).
//! Only values changed from normal (1.0) are kept.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use gtk::glib;
use kc_core::Snowflake;
use serde::{Deserialize, Serialize};

/// How long after the last slider movement the file is written.
const SAVE_DELAY: Duration = Duration::from_millis(600);

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Volumes {
    /// Voice volume by user ID.
    pub users: BTreeMap<String, f32>,
    /// Stream sound volume by user ID.
    pub streams: BTreeMap<String, f32>,
}

impl Volumes {
    pub fn load() -> Self {
        path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// From the in-memory maps, leaving out anyone at normal volume.
    pub fn from_maps(users: &HashMap<Snowflake, f32>, streams: &HashMap<Snowflake, f32>) -> Self {
        let keep = |map: &HashMap<Snowflake, f32>| {
            map.iter()
                .filter(|(_, volume)| (**volume - 1.0).abs() > 0.001)
                .map(|(id, volume)| (id.to_string(), *volume))
                .collect()
        };
        Volumes {
            users: keep(users),
            streams: keep(streams),
        }
    }

    pub fn users(&self) -> HashMap<Snowflake, f32> {
        parse(&self.users)
    }

    pub fn streams(&self) -> HashMap<Snowflake, f32> {
        parse(&self.streams)
    }

    fn save(&self) -> Result<(), String> {
        let path = path().ok_or("no config directory")?;
        if let Some(dir) = path.parent() {
            kc_core::paths::ensure_dir(dir).map_err(|error| error.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        std::fs::write(&path, bytes).map_err(|error| error.to_string())?;
        let _ = kc_core::paths::restrict(&path);
        Ok(())
    }
}

fn parse(map: &BTreeMap<String, f32>) -> HashMap<Snowflake, f32> {
    map.iter()
        .filter_map(|(id, volume)| Some((id.parse().ok()?, volume.clamp(0.0, 10.0))))
        .collect()
}

fn path() -> Option<PathBuf> {
    kc_core::paths::config_dir().ok().map(|dir| dir.join("volumes.json"))
}

thread_local! {
    static SAVE_PENDING: Cell<bool> = const { Cell::new(false) };
}

impl crate::shell::AppState {
    /// Writes the volumes to disk a moment after the last change.
    pub(crate) fn save_volumes_soon(self: &std::rc::Rc<Self>) {
        if SAVE_PENDING.replace(true) {
            return;
        }
        let weak = std::rc::Rc::downgrade(self);
        glib::timeout_add_local_once(SAVE_DELAY, move || {
            SAVE_PENDING.set(false);
            let Some(app) = weak.upgrade() else {
                return;
            };
            let volumes = Volumes::from_maps(&app.user_volumes.borrow(), &app.stream_volumes.borrow());
            if let Err(error) = volumes.save() {
                tracing::warn!("could not save volumes: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changed_volumes_are_kept_and_read_back() {
        let users = HashMap::from([(Snowflake(1), 0.4), (Snowflake(2), 1.0)]);
        let streams = HashMap::from([(Snowflake(1), 2.5)]);
        let volumes = Volumes::from_maps(&users, &streams);
        assert_eq!(volumes.users.len(), 1);
        let text = serde_json::to_string(&volumes).unwrap();
        let back: Volumes = serde_json::from_str(&text).unwrap();
        assert_eq!(back.users(), HashMap::from([(Snowflake(1), 0.4)]));
        assert_eq!(back.streams(), HashMap::from([(Snowflake(1), 2.5)]));
        // A file with junk in it still loads what it can.
        let odd: Volumes = serde_json::from_str(r#"{"users": {"x": 0.5, "3": 0.2}}"#).unwrap();
        assert_eq!(odd.users(), HashMap::from([(Snowflake(3), 0.2)]));
    }
}
