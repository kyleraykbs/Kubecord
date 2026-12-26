//! The main window's size: what it opens at, and remembering it.
//!
//! The first launch opens at 1280×800 (Discord's desktop window is 1280
//! wide), smaller when the screen is, so it never opens bigger than the
//! monitor. After that it opens as it was last closed, maximized or not.
//! Kept in `window.json` in the data folder, apart from the settings a Nix
//! module may write.

use gtk::prelude::*;
use serde::{Deserialize, Serialize};

/// The first launch's size.
const DEFAULT: (i32, i32) = (1280, 800);
/// The share of the screen the first launch may take at most.
const MOST_OF_SCREEN: f64 = 0.85;
/// The first launch shows the channels beside a chat, however small the screen.
const DEFAULT_LEAST: (i32, i32) = (720, 420);
/// The smallest the window can be made (`interface_size.rs` sets it as the
/// minimum, at the interface's size): a chat or a call, whose buttons take the
/// most, alone (see `narrow`).
pub(crate) const SMALLEST: (i32, i32) = (500, 420);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Saved {
    width: i32,
    height: i32,
    #[serde(default)]
    maximized: bool,
}

fn path() -> Option<std::path::PathBuf> {
    kc_core::paths::data_dir().ok().map(|dir| dir.join("window.json"))
}

fn load() -> Option<Saved> {
    let text = std::fs::read_to_string(path()?).ok()?;
    serde_json::from_str(&text).ok()
}

/// The first monitor's size, in application pixels.
fn screen() -> Option<(i32, i32)> {
    let display = gtk::gdk::Display::default()?;
    let monitor = display.monitors().item(0)?.downcast::<gtk::gdk::Monitor>().ok()?;
    let area = monitor.geometry();
    Some((area.width(), area.height()))
}

/// `DEFAULT`, shrunk to fit a screen of `screen` size.
fn fitted(screen: Option<(i32, i32)>) -> (i32, i32) {
    let Some((width, height)) = screen.filter(|(w, h)| *w > 0 && *h > 0) else {
        return DEFAULT;
    };
    let most = |side: i32| (f64::from(side) * MOST_OF_SCREEN) as i32;
    (
        DEFAULT.0.min(most(width)).max(DEFAULT_LEAST.0),
        DEFAULT.1.min(most(height)).max(DEFAULT_LEAST.1),
    )
}

/// The size to open at, and whether to open maximized.
pub(crate) fn initial() -> ((i32, i32), bool) {
    match load() {
        Some(saved) if saved.width >= SMALLEST.0 && saved.height >= SMALLEST.1 => {
            ((saved.width, saved.height), saved.maximized)
        }
        _ => (fitted(screen()), false),
    }
}

/// Remembers the window's size for the next launch. The size kept is its
/// unmaximized one (`default-width`/`default-height`), so un-maximizing
/// next time goes back to it.
pub(crate) fn remember(window: &impl IsA<gtk::Window>) {
    let window = window.as_ref();
    let (width, height) = window.default_size();
    if width < SMALLEST.0 || height < SMALLEST.1 {
        return;
    }
    let saved = Saved {
        width,
        height,
        maximized: window.is_maximized(),
    };
    let Some(path) = path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string(&saved)
        && let Err(error) = std::fs::write(&path, text)
    {
        tracing::debug!(%error, "could not remember the window size");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_window_fits_the_screen() {
        assert_eq!(fitted(None), DEFAULT);
        assert_eq!(fitted(Some((2560, 1440))), DEFAULT);
        // A 1366×768 laptop: 85% of it.
        assert_eq!(fitted(Some((1366, 768))), (1161, 652));
        // Never below the window's minimum.
        assert_eq!(fitted(Some((800, 480))), (720, 420));
    }
}
