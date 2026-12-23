// No console window behind Kubecord on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> glib::ExitCode {
    #[cfg(target_os = "linux")]
    use_freedesktop_notifications();
    #[cfg(windows)]
    use_own_media_plugins();
    kc_ui::logging::init();
    kc_ui::run()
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

/// Keeps GStreamer to the plugins in Kubecord's own folder. Settings that
/// another program left in the environment would replace them, and the default
/// registry file is shared with every other GStreamer on the PC.
#[cfg(windows)]
fn use_own_media_plugins() {
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let Some(root) = program.parent().and_then(std::path::Path::parent) else {
        return;
    };
    let plugins = root.join("lib").join("gstreamer-1.0");
    // A build that is not packaged uses what the developer has set.
    if !plugins.is_dir() {
        return;
    }
    let scanner = root.join("libexec/gstreamer-1.0/gst-plugin-scanner.exe");
    // SAFETY: called first thing in `main`, before any thread exists.
    unsafe {
        for name in ["GST_PLUGIN_PATH", "GST_PLUGIN_PATH_1_0", "GST_PLUGIN_SYSTEM_PATH"] {
            std::env::remove_var(name);
        }
        std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", &plugins);
        if scanner.is_file() {
            std::env::set_var("GST_PLUGIN_SCANNER_1_0", &scanner);
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let registry = std::path::Path::new(&local).join("kubecord/cache/gstreamer-registry.bin");
            std::env::set_var("GST_REGISTRY_1_0", registry);
        }
    }
}
