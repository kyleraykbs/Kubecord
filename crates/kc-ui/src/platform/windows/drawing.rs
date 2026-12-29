//! Drawing on the graphics card, which GTK does through OpenGL (see
//! `nix/windows/gtk/draw-on-the-card.patch`), with a way back: where
//! Kubecord ends early twice while it draws so, or a first picture comes out
//! wrong, the processor draws for a while.

use std::path::PathBuf;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

/// Drawing this long without ending is fine.
const FINE_AFTER: Duration = Duration::from_secs(20);
/// How often it may end early before the processor draws.
pub(super) const TRIES: u32 = 2;
/// Where that is noted, in the cache folder.
const NOTE: &str = "drawing.txt";
/// The card is tried again after this long, or with another version.
const TRY_AGAIN: Duration = Duration::from_secs(7 * 24 * 3600);

/// Before GTK starts: whether the card may draw.
pub(crate) fn choose() {
    log_reasons();
    if std::env::var_os("GSK_RENDERER").is_some() {
        return;
    }
    if !crate::settings::CapturePreferences::load().draw_on_card {
        tracing::info!("the processor draws, as set");
        // SAFETY: called before the threads that read variables start.
        unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
        return;
    }
    let early = early_ends(NOTE);
    if early >= TRIES {
        tracing::warn!("Kubecord ended early or drew wrong on the graphics card; the processor draws");
        // SAFETY: called before the threads that read variables start.
        unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
    } else {
        note(NOTE, early + 1);
    }
}

/// How often this version ended early while it did what is noted in the
/// file `name`, in the last week.
pub(super) fn early_ends(name: &str) -> u32 {
    let Some(file) = file(name) else { return 0 };
    let is_old = std::fs::metadata(&file)
        .and_then(|about| about.modified())
        .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > TRY_AGAIN));
    std::fs::read_to_string(&file).ok().filter(|_| !is_old).map_or(0, |said| ended_early(&said))
}

/// How often this version ended early, by what was noted.
fn ended_early(said: &str) -> u32 {
    match said.split_once(' ') {
        Some((env!("CARGO_PKG_VERSION"), times)) => times.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn file(name: &str) -> Option<PathBuf> {
    Some(kc_core::paths::cache_dir().ok()?.join(name))
}

pub(super) fn note(name: &str, times: u32) {
    if let Some(file) = file(name) {
        let _ = std::fs::write(file, format!("{} {times}", env!("CARGO_PKG_VERSION")));
    }
}

/// Forgets what went wrong, so that the card draws from the next start on.
pub(crate) fn forget() {
    clear(NOTE);
}

pub(super) fn clear(name: &str) {
    if let Some(file) = file(name) {
        let _ = std::fs::remove_file(file);
    }
}

/// Once the window is there: tries a picture, and notes that all is well
/// after a while, or when Kubecord is closed.
pub(super) fn watch(window: &impl IsA<gtk::Window>, renderer: &gsk::Renderer) {
    if renderer.type_().name() == "GskCairoRenderer" {
        return;
    }
    if !draws_right(renderer) {
        tracing::warn!("the graphics card draws wrong; the processor draws from the next start on");
        note(NOTE, TRIES);
        return;
    }
    glib::timeout_add_local_once(FINE_AFTER, forget);
    window.as_ref().connect_close_request(|_| {
        forget();
        glib::Propagation::Proceed
    });
}

/// Draws two colours and reads them back.
fn draws_right(renderer: &gsk::Renderer) -> bool {
    let picture = gtk::Snapshot::new();
    picture.append_color(&gdk::RGBA::RED, &graphene::Rect::new(0.0, 0.0, 8.0, 16.0));
    picture.append_color(&gdk::RGBA::BLUE, &graphene::Rect::new(8.0, 0.0, 8.0, 16.0));
    let Some(node) = picture.to_node() else { return true };
    let texture = renderer.render_texture(&node, None);
    if (texture.width(), texture.height()) != (16, 16) {
        return false;
    }
    let mut pixels = gdk::TextureDownloader::new(&texture);
    pixels.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = pixels.download_bytes();
    let at = |x: usize| bytes[8 * stride + x * 4..][..4].to_vec();
    at(2) == [255, 0, 0, 255] && at(13) == [0, 0, 255, 255]
}

/// Puts what GTK says about drawing into our log. Not all it says: its
/// warnings about texts would quote them.
fn log_reasons() {
    for domain in ["Gsk", "Gdk"] {
        let levels = glib::LogLevels::LEVEL_CRITICAL | glib::LogLevels::LEVEL_WARNING | glib::LogLevels::LEVEL_MESSAGE;
        glib::log_set_handler(Some(domain), levels, false, false, move |_, _, said| {
            use std::collections::HashSet;
            use std::sync::Mutex;
            static SAID: Mutex<Option<HashSet<String>>> = Mutex::new(None);
            // Each once: some come with every frame or menu.
            let new = SAID.lock().is_ok_and(|mut all| {
                let all = all.get_or_insert_default();
                all.len() < 100 && all.insert(said.to_owned())
            });
            if new {
                tracing::info!(from = domain, said, "GTK");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_version_counts() {
        assert_eq!(ended_early(&format!("{} 2", env!("CARGO_PKG_VERSION"))), 2);
        assert_eq!(ended_early("0.0.1 2"), 0);
        assert_eq!(ended_early(""), 0);
    }

    #[gtk::test]
    fn a_right_picture_is_known() {
        let window = gtk::Window::new();
        window.present();
        assert!(draws_right(&window.renderer().expect("a renderer")));
        window.destroy();
    }
}
