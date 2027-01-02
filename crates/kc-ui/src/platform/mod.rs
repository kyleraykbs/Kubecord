//! What each desktop does its own way: decorations, the window a picker
//! belongs to, notifications and being the only Kubecord running. Each
//! platform is a module with the same functions.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;

#[cfg(not(any(windows, target_os = "macos")))]
mod linux;
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) use linux::*;

/// A program run in the background, without a window of its own.
pub(crate) fn quiet_command(program: &str) -> tokio::process::Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = tokio::process::Command::new(program);
    // CREATE_NO_WINDOW: no black console flashing up.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

/// Makes the fonts in `file` known to `map`.
#[cfg(not(target_os = "macos"))]
pub(crate) fn add_font_file(map: &gtk::pango::FontMap, file: &std::path::Path) -> Result<(), String> {
    use gtk::prelude::*;
    map.add_font_file(file).map_err(|error| error.to_string())
}

/// Whether `window` is on its way into or out of the full screen; only macOS
/// takes its time for that.
#[cfg(not(target_os = "macos"))]
pub(crate) fn changes_screen(_: &impl gtk::prelude::IsA<gtk::Window>) -> bool {
    false
}

/// Where a window opens: a Linux desktop puts it with the one in use by itself.
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn opens_over(_: &impl gtk::prelude::IsA<gtk::Window>, _: &impl gtk::prelude::IsA<gtk::Window>) {}

/// Before a window fills the screen, as above.
#[cfg(not(target_os = "macos"))]
pub(crate) fn may_fill_screen(_: &impl gtk::prelude::IsA<gtk::Window>) {}

/// Has `window`, which is not up yet, fill the screen that `main` is on. Left
/// to itself it takes the main screen on Windows.
pub(crate) fn fill_screen_of(window: &impl gtk::prelude::IsA<gtk::Window>, main: &impl gtk::prelude::IsA<gtk::Window>) {
    use gtk::prelude::*;
    let surface = main.as_ref().surface();
    match surface.and_then(|surface| surface.display().monitor_at_surface(&surface)) {
        Some(screen) => window.as_ref().fullscreen_on_monitor(&screen),
        None => window.as_ref().fullscreen(),
    }
}

/// Waits until `window` is in the full screen, or out of it.
pub(crate) async fn screen_changed(window: &impl gtk::prelude::IsA<gtk::Window>) {
    while changes_screen(window) {
        gtk::glib::timeout_future(std::time::Duration::from_millis(50)).await;
    }
}
