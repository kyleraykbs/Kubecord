//! Activity mods: scripts and styles of your own, run inside Discord
//! Activities when they open.
//!
//! A mod is a folder (often a symlink to a project of its own) in
//! `~/.config/kubecord/activity-mods/`, described by its `mod.json`:
//!
//! ```json
//! {
//!   "name": "Aim Line",
//!   "description": "Shows where the ball will go.",
//!   "activities": ["945737671223947305"],
//!   "scripts": ["aim.js"],
//!   "styles": ["aim.css"],
//!   "world": "page",
//!   "run_at": "start"
//! }
//! ```
//!
//! `activities` lists the app ids it runs in (`"*"`: every Activity).
//! `world` is `"page"` (the Activity's own JavaScript world, so the mod can
//! reach the game's objects) or `"isolated"` (a world of its own that sees
//! only the DOM). `run_at` is `"start"` (before the page's scripts) or
//! `"end"`. A mod runs only once switched on in Settings → Activity Mods.

// Without a web view, mods are listed in Settings but never run.
#![cfg_attr(not(any(windows, target_os = "macos", feature = "activities")), allow(dead_code))]

use std::path::{Component, Path, PathBuf};

use kc_core::Snowflake;
use serde::Deserialize;

/// Where mods live.
pub(crate) fn mods_dir() -> Option<PathBuf> {
    kc_core::paths::config_dir()
        .ok()
        .map(|dir| dir.join("activity-mods"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum World {
    /// The Activity's own JavaScript world.
    #[default]
    Page,
    /// A world of the mod's own, sharing only the DOM.
    Isolated,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RunAt {
    /// Before the page's own scripts run.
    #[default]
    Start,
    /// Once the document has loaded.
    End,
}

/// A mod's `mod.json`.
#[derive(Clone, Debug, Deserialize)]
struct Manifest {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    activities: Vec<String>,
    #[serde(default)]
    scripts: Vec<String>,
    #[serde(default)]
    styles: Vec<String>,
    #[serde(default)]
    world: World,
    #[serde(default)]
    run_at: RunAt,
}

/// A mod found in the folder.
#[derive(Clone, Debug)]
pub(crate) struct ActivityMod {
    /// Its folder's name: what Settings switches on and off.
    pub id: String,
    pub dir: PathBuf,
    pub name: String,
    pub description: String,
    /// App ids, or `"*"`.
    pub activities: Vec<String>,
    pub scripts: Vec<String>,
    pub styles: Vec<String>,
    pub world: World,
    pub run_at: RunAt,
}

/// A folder that is not a usable mod, and why.
#[derive(Clone, Debug)]
pub(crate) struct Broken {
    pub id: String,
    pub reason: String,
}

impl ActivityMod {
    /// Whether it runs in `application_id`.
    pub(crate) fn applies_to(&self, application_id: Snowflake) -> bool {
        let id = application_id.to_string();
        self.activities
            .iter()
            .any(|activity| activity == "*" || *activity == id)
    }

    /// Its scripts' and styles' text, read now (so an edit shows on the
    /// next load).
    pub(crate) fn sources(&self) -> Result<(Vec<String>, Vec<String>), String> {
        let read = |files: &[String]| -> Result<Vec<String>, String> {
            files
                .iter()
                .map(|file| {
                    std::fs::read_to_string(self.dir.join(file))
                        .map_err(|error| format!("{file}: {error}"))
                })
                .collect()
        };
        Ok((read(&self.scripts)?, read(&self.styles)?))
    }
}

/// A file a manifest names must stay inside the mod's folder.
fn inside(file: &str) -> bool {
    let path = Path::new(file);
    !file.is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn load(id: String, dir: PathBuf) -> Result<ActivityMod, Broken> {
    let broken = |reason: String| Broken {
        id: id.clone(),
        reason,
    };
    let text = std::fs::read_to_string(dir.join("mod.json"))
        .map_err(|error| broken(format!("mod.json: {error}")))?;
    let manifest: Manifest =
        serde_json::from_str(&text).map_err(|error| broken(format!("mod.json: {error}")))?;
    if let Some(bad) = manifest
        .scripts
        .iter()
        .chain(&manifest.styles)
        .find(|file| !inside(file))
    {
        return Err(broken(format!("{bad} is outside the mod's folder")));
    }
    if manifest.scripts.is_empty() && manifest.styles.is_empty() {
        return Err(broken("mod.json names no scripts or styles".to_owned()));
    }
    Ok(ActivityMod {
        id,
        dir,
        name: manifest.name,
        description: manifest.description,
        activities: manifest.activities,
        scripts: manifest.scripts,
        styles: manifest.styles,
        world: manifest.world,
        run_at: manifest.run_at,
    })
}

/// Every mod in the folder (symlinks followed), by name, and the folders
/// that could not be read as one.
pub(crate) fn discover() -> (Vec<ActivityMod>, Vec<Broken>) {
    let Some(root) = mods_dir() else {
        return (Vec::new(), Vec::new());
    };
    discover_in(&root)
}

fn discover_in(root: &Path) -> (Vec<ActivityMod>, Vec<Broken>) {
    let mut mods = Vec::new();
    let mut broken = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return (mods, broken);
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        // `is_dir` follows a symlink to the project it points at.
        if !dir.is_dir() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        if id.starts_with('.') {
            continue;
        }
        match load(id, dir) {
            Ok(found) => mods.push(found),
            Err(problem) => broken.push(problem),
        }
    }
    mods.sort_by_key(|found| found.name.to_lowercase());
    broken.sort_by(|a, b| a.id.cmp(&b.id));
    (mods, broken)
}

/// The mods switched on in `enabled` that run in `application_id`.
pub(crate) fn enabled_for(application_id: Snowflake, enabled: &[String]) -> Vec<ActivityMod> {
    discover()
        .0
        .into_iter()
        .filter(|found| enabled.contains(&found.id) && found.applies_to(application_id))
        .collect()
}

/// The switched-on mods for `application_id` as scripts that act only in
/// the Activity's own frame. They share the page's world, also the mods that
/// ask for one of their own: WebView2 has no other.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn as_scripts(enabled: &[String], application_id: Snowflake) -> Vec<String> {
    use serde_json::json;
    let origin = json!(format!("https://{application_id}.discordsays.com"));
    let mut scripts = Vec::new();
    for found in enabled_for(application_id, enabled) {
        let (sources, styles) = match found.sources() {
            Ok(sources) => sources,
            Err(error) => {
                tracing::warn!(activity_mod = %found.id, %error, "activity mod not loaded");
                continue;
            }
        };
        let at_end = |body: &str| {
            format!(
                "if (location.origin === {origin}) {{ const run = () => {{ {body}\n}}; \
                 document.readyState === \"loading\" ? addEventListener(\"DOMContentLoaded\", run) : run(); }}"
            )
        };
        for source in &sources {
            scripts.push(match found.run_at {
                RunAt::Start => format!("if (location.origin === {origin}) {{ {source}\n}}"),
                RunAt::End => at_end(source),
            });
        }
        for style in &styles {
            scripts.push(at_end(&format!(
                "const style = document.createElement(\"style\"); style.textContent = {}; document.head.append(style);",
                json!(style)
            )));
        }
        let shares_page = found.world == World::Isolated;
        tracing::info!(activity_mod = %found.id, app = %application_id, shares_page, "activity mod loaded");
    }
    scripts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn mods_are_read_from_their_folders() {
        let root = std::env::temp_dir().join(format!("kc-mods-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        write(
            &root.join("aim/mod.json"),
            r#"{"name": "Aim Line", "activities": ["945737671223947305"], "scripts": ["aim.js"]}"#,
        );
        write(&root.join("aim/aim.js"), "console.log('hi')");
        write(
            &root.join("sneaky/mod.json"),
            r#"{"name": "Sneaky", "activities": ["*"], "scripts": ["../../etc/passwd"]}"#,
        );
        write(&root.join("empty/mod.json"), r#"{"name": "Empty"}"#);
        write(&root.join("notes.txt"), "not a mod");

        let (mods, broken) = discover_in(&root);
        assert_eq!(mods.len(), 1);
        let aim = &mods[0];
        assert_eq!(aim.id, "aim");
        assert_eq!(aim.world, World::Page);
        assert_eq!(aim.run_at, RunAt::Start);
        assert!(aim.applies_to(Snowflake::new(945737671223947305)));
        assert!(!aim.applies_to(Snowflake::new(1)));
        assert_eq!(aim.sources().unwrap().0, ["console.log('hi')"]);
        let reasons: Vec<&str> = broken.iter().map(|problem| problem.id.as_str()).collect();
        assert_eq!(reasons, ["empty", "sneaky"]);
        assert!(broken[1].reason.contains("outside"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
