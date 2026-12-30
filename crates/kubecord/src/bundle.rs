//! Inside `Kubecord.app`: the libraries were built for other folders, so they
//! are told where their plugins and data are (packaging/macos/bundle.py puts
//! them there).

use std::path::Path;

/// Called first thing in `main`, before any thread exists. Does nothing for a
/// program that is not in an app.
pub fn find_own_files() {
    let Some(contents) = std::env::current_exe()
        .ok()
        .and_then(|program| program.canonicalize().ok())
        .and_then(|program| Some(program.parent()?.parent()?.to_owned()))
        .filter(|contents| contents.join("Info.plist").exists())
    else {
        return;
    };
    let (frameworks, resources) = (contents.join("Frameworks"), contents.join("Resources"));
    let set = |name: &str, value: &Path| {
        // SAFETY: no other thread exists yet.
        unsafe { std::env::set_var(name, value) }
    };
    set("XDG_DATA_DIRS", &resources.join("share"));
    set("GSETTINGS_SCHEMA_DIR", &resources.join("share/glib-2.0/schemas"));
    set("GST_PLUGIN_SYSTEM_PATH_1_0", &frameworks.join("gstreamer"));
    set("GST_PLUGIN_SCANNER", &contents.join("Helpers/gst-plugin-scanner"));
    set("GIO_MODULE_DIR", &frameworks.join("gio"));
    // yt-dlp last, so that one of the user's own, which may be newer, is first.
    let mut programs: Vec<_> = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
    programs.push(resources.join("yt-dlp"));
    if let Ok(path) = std::env::join_paths(programs) {
        set("PATH", Path::new(&path));
    }
    if let Some(list) = picture_loaders(&frameworks, &resources) {
        set("GDK_PIXBUF_MODULE_FILE", &list);
    }
}

/// GdkPixbuf's list of loaders names each by its full path, and an app can be
/// anywhere: the list is written anew for where this one is.
fn picture_loaders(frameworks: &Path, resources: &Path) -> Option<std::path::PathBuf> {
    let list = std::fs::read_to_string(resources.join("loaders.cache")).ok()?;
    let list = list.replace("@LOADERS@", frameworks.join("pixbuf").to_str()?);
    let folder = kc_core::paths::cache_dir().ok()?;
    let path = folder.join("loaders.cache");
    if std::fs::read_to_string(&path).is_ok_and(|there| there == list) {
        return Some(path);
    }
    std::fs::create_dir_all(&folder).ok()?;
    kc_core::paths::replace_file(&path, list.as_bytes()).ok()?;
    Some(path)
}
