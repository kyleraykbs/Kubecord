// No console window behind Kubecord on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod bundle;

fn main() -> glib::ExitCode {
    #[cfg(target_os = "macos")]
    bundle::find_own_files();
    #[cfg(target_os = "linux")]
    if kc_ui::decoder_trial() {
        return glib::ExitCode::SUCCESS;
    }
    #[cfg(target_os = "linux")]
    use_freedesktop_notifications();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    give_pictures_back();
    #[cfg(windows)]
    if kc_ui::media_helper() {
        return glib::ExitCode::SUCCESS;
    }
    kc_ui::logging::init();
    let ended = kc_ui::run();
    // Without this line the run before was cut short.
    tracing::info!("Kubecord closes");
    ended
}

/// Has memory for pictures (128 KB and more) taken from the system one by one
/// and given back when freed. By default glibc raises that limit to 32 MB as
/// pictures are freed; later ones then leave holes it keeps: 140 MB after a
/// look through 50 channels.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_pictures_back() {
    // SAFETY: called before any thread exists.
    unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024) };
}

/// Sends desktop notifications straight to the notification daemon
/// (`org.freedesktop.Notifications`, which GNOME, KDE, quickshell, mako, dunst
/// and the rest all provide) instead of letting GLib route them through the
/// xdg portal, whose Notification backend may forward to GNOME Shell even where
/// GNOME Shell is not running -- dropping every notification silently. Inside
/// a Flatpak the portal is the only way out, so it is left alone there, and an
/// explicit `GNOTIFICATION_BACKEND` from the user always wins.
#[cfg(target_os = "linux")]
fn use_freedesktop_notifications() {
    let sandboxed = std::path::Path::new("/.flatpak-info").exists();
    if sandboxed || std::env::var_os("GNOTIFICATION_BACKEND").is_some() {
        return;
    }
    // SAFETY: called first thing in `main`, before any thread exists.
    unsafe { std::env::set_var("GNOTIFICATION_BACKEND", "freedesktop") };
}
