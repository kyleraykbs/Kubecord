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

/// A volume slider's position (1.0 = 100%) as the gain it plays at, on
/// Discord's own curve (its `perceptualToAmplitude`): below 100% the gain
/// is the position to the power 2.8, so the bottom of the slider fades out
/// the way hearing expects (50% is about −17 dB, 10% about −56 dB, 1%
/// silent); above it, every 100% adds 6 dB (200% is twice the gain).
/// Gains are what is kept, as Discord keeps them.
pub(crate) fn slider_to_gain(position: f64) -> f64 {
    if position <= 0.0 {
        0.0
    } else if position < 1.0 {
        position.powf(2.8)
    } else {
        10f64.powf((position - 1.0) * 6.0 / 20.0)
    }
}

/// The slider position that plays at `gain` (Discord's
/// `amplitudeToPerceptual`); the inverse of [`slider_to_gain`].
pub(crate) fn gain_to_slider(gain: f64) -> f64 {
    if gain <= 0.0 {
        0.0
    } else if gain < 1.0 {
        gain.powf(1.0 / 2.8)
    } else {
        20.0 * gain.log10() / 6.0 + 1.0
    }
}

/// How long after the last slider movement the file is written.
const SAVE_DELAY: Duration = Duration::from_millis(600);

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Volumes {
    /// Voice volume by user ID.
    pub users: BTreeMap<String, f32>,
    /// Stream sound volume by user ID.
    pub streams: BTreeMap<String, f32>,
    /// Soundboard volume by user ID: how loud the sounds they play are.
    pub soundboard: BTreeMap<String, f32>,
}

impl Volumes {
    pub fn load() -> Self {
        path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// From the in-memory maps, leaving out anyone at normal volume.
    pub fn from_maps(
        users: &HashMap<Snowflake, f32>,
        streams: &HashMap<Snowflake, f32>,
        soundboard: &HashMap<Snowflake, f32>,
    ) -> Self {
        let keep = |map: &HashMap<Snowflake, f32>| {
            map.iter()
                .filter(|(_, volume)| (**volume - 1.0).abs() > 0.001)
                .map(|(id, volume)| (id.to_string(), *volume))
                .collect()
        };
        Volumes {
            users: keep(users),
            streams: keep(streams),
            soundboard: keep(soundboard),
        }
    }

    pub fn users(&self) -> HashMap<Snowflake, f32> {
        parse(&self.users)
    }

    pub fn streams(&self) -> HashMap<Snowflake, f32> {
        parse(&self.streams)
    }

    pub fn soundboard(&self) -> HashMap<Snowflake, f32> {
        parse(&self.soundboard)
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
            let volumes = Volumes::from_maps(
                &app.user_volumes.borrow(),
                &app.stream_volumes.borrow(),
                &app.soundboard_volumes.borrow(),
            );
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
    fn the_slider_follows_discords_curve() {
        assert_eq!(slider_to_gain(0.0), 0.0);
        assert_eq!(slider_to_gain(1.0), 1.0);
        assert!((slider_to_gain(2.0) - 1.995).abs() < 0.001);
        // Halfway down is well under half as loud; 1% is all but silent.
        assert!((slider_to_gain(0.5) - 0.1436).abs() < 0.001);
        assert!(slider_to_gain(0.01) < 1e-5);
        for gain in [0.0, 0.01, 0.3, 1.0, 2.0, 3.0, 5.0] {
            assert!((slider_to_gain(gain_to_slider(gain)) - gain).abs() < 1e-9, "{gain}");
        }
    }

    #[test]
    fn only_changed_volumes_are_kept_and_read_back() {
        let users = HashMap::from([(Snowflake(1), 0.4), (Snowflake(2), 1.0)]);
        let streams = HashMap::from([(Snowflake(1), 2.5)]);
        let soundboard = HashMap::from([(Snowflake(4), 0.25)]);
        let volumes = Volumes::from_maps(&users, &streams, &soundboard);
        assert_eq!(volumes.users.len(), 1);
        let text = serde_json::to_string(&volumes).unwrap();
        let back: Volumes = serde_json::from_str(&text).unwrap();
        assert_eq!(back.users(), HashMap::from([(Snowflake(1), 0.4)]));
        assert_eq!(back.streams(), HashMap::from([(Snowflake(1), 2.5)]));
        assert_eq!(back.soundboard(), soundboard);
        // A file with junk in it still loads what it can.
        let odd: Volumes = serde_json::from_str(r#"{"users": {"x": 0.5, "3": 0.2}}"#).unwrap();
        assert_eq!(odd.users(), HashMap::from([(Snowflake(3), 0.2)]));
    }
}
