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
