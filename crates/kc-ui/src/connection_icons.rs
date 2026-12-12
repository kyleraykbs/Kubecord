//! The logos of the services people link to their profile (GitHub, Steam,
//! Spotify…), as Discord shows them in Connections.
//!
//! Like the sounds (see `sounds.rs`), they are Discord's own public web
//! assets, not part of kubecord: on first need the web app's main script is
//! read for its platform list, where each service names its icons
//! (`type:…GITHUB,name:"GitHub",…,icon:{…lightSVG:n(514003),darkSVG:
//! n(911272)…}`) and each icon module exports a file
//! (`911272(e){e.exports="/assets/a35ff3e86ffa1eb2.svg"}`). What was found
//! is kept in `manifest.json`, the logos in the same cache folder, fetched
//! as they are needed. No account data is sent.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::LazyLock;

use gtk::prelude::*;
use serde::{Deserialize, Serialize};

use crate::shell::AppState;

const WEB_APP: &str = "https://discord.com/app";
/// Scripts read at most while looking for the platform list.
const MAX_SCRIPTS: usize = 12;

/// `type:l.fg2.GITHUB,name:"GitHub",color:…,icon:{lightPNG:n(1),…}`.
static PLATFORM: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"type:\w+\.\w+\.([A-Z_]+),name:"[^"]*",.{0,160}?icon:\{([^}]*)\}"#).unwrap()
});
/// `darkSVG:n(911272)` inside an icon list.
static ICON: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"(lightSVG|darkSVG):\w+\((\d+)\)"#).unwrap());
/// `911272(e){"use strict";e.exports="/assets/a35ff3e86ffa1eb2.svg"}`.
static SVG_MODULE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r#"(?:^|[,{])\s*(\d+)\s*(?::\s*(?:function\s*)?)?\(\s*\w+(?:\s*,\s*\w+)*\s*\)\s*(?:=>\s*)?\{\s*(?:"use strict";\s*)?\w+\.exports\s*=\s*(?:\w+\.p\s*\+\s*)?"/?(?:assets/)?([0-9a-f]+\.svg)""#,
    )
    .unwrap()
});

/// A service's two logos (asset file names), for light and dark themes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Logos {
    light: Option<String>,
    dark: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Manifest {
    /// By service, as [`key`] writes it.
    services: BTreeMap<String, Logos>,
}

/// A service's type as one key: Discord's constants (`EPIC_GAMES`) and the
/// connection types (`epicgames`, `amazon-music`) meet as `epicgames`,
/// `amazonmusic`.
fn key(kind: &str) -> String {
    kind.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// Reads the platform list and the icon modules out of `scripts`.
fn read(scripts: &[String]) -> Manifest {
    let mut modules: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut files: HashMap<String, String> = HashMap::new();
    for script in scripts {
        for platform in PLATFORM.captures_iter(script) {
            let service = key(&platform[1]);
            for icon in ICON.captures_iter(&platform[2]) {
                modules
                    .entry(service.clone())
                    .or_default()
                    .push((icon[1].to_owned(), icon[2].to_owned()));
            }
        }
        for module in SVG_MODULE.captures_iter(script) {
            files.insert(module[1].to_owned(), module[2].to_owned());
        }
    }
    let services = modules
        .into_iter()
        .map(|(service, icons)| {
            let mut logos = Logos::default();
            for (which, module) in icons {
                let file = files.get(&module).cloned();
                if which == "lightSVG" {
                    logos.light = file;
                } else {
                    logos.dark = file;
                }
            }
            (service, logos)
        })
        .filter(|(_, logos)| logos.light.is_some() || logos.dark.is_some())
        .collect();
    Manifest { services }
}

fn folder() -> Option<PathBuf> {
    kc_core::paths::cache_dir().ok().map(|dir| dir.join("connections"))
}

/// Finds the logos in the web app (the main script first, where the
/// platform list lives).
async fn discover() -> Result<Manifest, String> {
    let html = kc_http::cdn::fetch(WEB_APP)
        .await
        .map_err(|error| format!("could not load Discord's web app: {error}"))?;
    let urls = crate::sounds::script_urls(&String::from_utf8_lossy(&html));
    let mut scripts = Vec::new();
    for url in urls.iter().take(MAX_SCRIPTS) {
        if let Ok(script) = kc_http::cdn::fetch(url).await {
            scripts.push(String::from_utf8_lossy(&script).into_owned());
            let found = read(&scripts);
            // Most services resolved: enough.
            if found.services.len() >= 15 {
                return Ok(found);
            }
        }
    }
    let found = read(&scripts);
    if found.services.is_empty() {
        return Err("no service logos found in Discord's web app".to_owned());
    }
    Ok(found)
}

/// The logo file for `service` (light or dark), downloading what is
/// missing: the manifest first (found once), then the logo itself.
async fn ensure(service: String, dark: bool) -> Option<PathBuf> {
    let dir = folder()?;
    let _ = tokio::fs::create_dir_all(&dir).await;
    let manifest_path = dir.join("manifest.json");
    let manifest: Manifest = match tokio::fs::read(&manifest_path).await {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Manifest::default(),
    };
    let manifest = if manifest.services.is_empty() {
        let found = match discover().await {
            Ok(found) => found,
            Err(error) => {
                tracing::debug!(%error, "service logos");
                return None;
            }
        };
        if let Ok(text) = serde_json::to_vec(&found) {
            let _ = tokio::fs::write(&manifest_path, text).await;
        }
        found
    } else {
        manifest
    };
    let logos = manifest.services.get(&service)?;
    let file = if dark { logos.dark.as_ref().or(logos.light.as_ref()) } else { logos.light.as_ref().or(logos.dark.as_ref()) }?;
    let path = dir.join(file);
    if tokio::fs::try_exists(&path).await.unwrap_or(false) {
        return Some(path);
    }
    let bytes = kc_http::cdn::fetch(&format!("https://discord.com/assets/{file}")).await.ok()?;
    if !String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).contains("<svg") {
        return None;
    }
    let partial = path.with_extension("part");
    tokio::fs::write(&partial, &bytes).await.ok()?;
    tokio::fs::rename(&partial, &path).await.ok()?;
    Some(path)
}

/// A logo wanted: the service's key, and whether the dark form.
type Wanted = (String, bool);

thread_local! {
    /// Logos asked for and not yet here: who is waiting for each.
    static WAITING: RefCell<HashMap<Wanted, Vec<glib::WeakRef<gtk::Image>>>> =
        RefCell::new(HashMap::new());
    /// Logos looked for this run: found (a path) or not to be had.
    static KNOWN: RefCell<HashMap<Wanted, Option<PathBuf>>> = RefCell::new(HashMap::new());
}

use gtk::glib;

impl AppState {
    /// Puts `service`'s logo in `image` (in the theme's light or dark form),
    /// now if it is cached, else once it has been fetched. `image` keeps
    /// whatever generic icon it shows until then, or for good if Discord
    /// has no logo for the service.
    pub(crate) fn connection_logo(self: &Rc<Self>, service: &str, image: &gtk::Image) {
        let dark = libadwaita::StyleManager::default().is_dark();
        let wanted = (key(service), dark);
        if let Some(known) = KNOWN.with_borrow(|known| known.get(&wanted).cloned()) {
            if let Some(path) = known {
                image.set_from_file(Some(&path));
            }
            return;
        }
        let first = WAITING.with_borrow_mut(|waiting| {
            let list = waiting.entry(wanted.clone()).or_default();
            list.push(image.downgrade());
            list.len() == 1
        });
        if !first {
            return;
        }
        let (service, dark) = wanted.clone();
        self.spawn(async move { ensure(service, dark).await }, move |_, path| {
            KNOWN.with_borrow_mut(|known| known.insert(wanted.clone(), path.clone()));
            let images = WAITING.with_borrow_mut(|waiting| waiting.remove(&wanted)).unwrap_or_default();
            if let Some(path) = path {
                for image in images.iter().filter_map(glib::WeakRef::upgrade) {
                    image.set_from_file(Some(&path));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logos_are_read_from_the_platform_list() {
        let script = r#"{type:l.fg2.GITHUB,name:"GitHub",color:(0,a.dE)("PLATFORM_GITHUB"),icon:{lightPNG:n(442932),darkPNG:n(325031),whitePNG:n(325031),lightSVG:n(514003),darkSVG:n(911272),whiteSVG:n(911272)},enabled:!0},{type:l.fg2.EPIC_GAMES,name:"Epic Games",color:(0,a.dE)("PLATFORM_EPIC_GAMES"),icon:{lightSVG:n(7),darkSVG:n(8)}}
            ,911272(e){"use strict";e.exports="/assets/a35ff3e86ffa1eb2.svg"},514003(e){"use strict";e.exports="/assets/0b1c2d3e4f5a6b7c.svg"},8(e){e.exports="/assets/88.svg"}"#;
        let manifest = read(&[script.to_owned()]);
        assert_eq!(
            manifest.services.get("github"),
            Some(&Logos {
                light: Some("0b1c2d3e4f5a6b7c.svg".to_owned()),
                dark: Some("a35ff3e86ffa1eb2.svg".to_owned()),
            })
        );
        // `EPIC_GAMES` meets the connection type `epicgames`.
        assert_eq!(manifest.services.get(&key("epicgames")).and_then(|logos| logos.dark.clone()), Some("88.svg".to_owned()));
        assert_eq!(key("amazon-music"), key("AMAZON_MUSIC"));
    }
}
