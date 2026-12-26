use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

const APP: &str = "kubecord";

/// `$XDG_CONFIG_HOME/kubecord`, falling back to `~/.config/kubecord`.
pub fn config_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME")
        && !dir.is_empty()
    {
        return Ok(PathBuf::from(dir).join(APP));
    }
    dirs::config_dir()
        .map(|dir| dir.join(APP))
        .ok_or(Error::NoConfigDir)
}

/// `$XDG_DATA_HOME/kubecord`, falling back to `~/.local/share/kubecord`.
pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME")
        && !dir.is_empty()
    {
        return Ok(PathBuf::from(dir).join(APP));
    }
    // Windows has one local folder for a program's data and its cache.
    #[cfg(windows)]
    let dir = dirs::data_local_dir().map(|dir| dir.join(APP).join("data"));
    #[cfg(not(windows))]
    let dir = dirs::data_dir().map(|dir| dir.join(APP));
    dir
        .ok_or(Error::NoConfigDir)
}

/// `$XDG_CACHE_HOME/kubecord`, falling back to `~/.cache/kubecord`.
pub fn cache_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CACHE_HOME")
        && !dir.is_empty()
    {
        return Ok(PathBuf::from(dir).join(APP));
    }
    #[cfg(windows)]
    let dir = dirs::cache_dir().map(|dir| dir.join(APP).join("cache"));
    #[cfg(not(windows))]
    let dir = dirs::cache_dir().map(|dir| dir.join(APP));
    dir
        .ok_or(Error::NoConfigDir)
}

pub fn accounts_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("accounts.json"))
}

pub fn ensure_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(|source| Error::Io {
        path: path.to_owned(),
        source,
    })
}

/// Restricts a path to its owner. Best effort on non-Unix platforms.
pub fn restrict(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if path.is_dir() { 0o700 } else { 0o600 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(
            |source| Error::Io {
                path: path.to_owned(),
                source,
            },
        )?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Replaces a small file with `bytes`, readable only by its owner. The old
/// file stays whole until the new one is complete: writing over it empties it
/// first, and on a full disk that is all that is left of it.
pub fn replace_file(path: &Path, bytes: &[u8]) -> Result<()> {
    replace(path, bytes, false)
}

/// [`replace_file`] for what must also outlive a power cut. It waits for the
/// disk, so not for anything saved while the user drags a slider.
pub fn replace_file_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    replace(path, bytes, true)
}

fn replace(path: &Path, bytes: &[u8], sync: bool) -> Result<()> {
    // A linked file (a settings folder kept elsewhere) stays a link.
    let target = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()),
        _ => path.to_owned(),
    };
    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(".tmp");
    let temporary = target.with_file_name(name);
    let written = write_new(&temporary, bytes, sync).and_then(|()| std::fs::rename(&temporary, &target));
    written.map_err(|source| {
        // On a full disk it would only take more room.
        let _ = std::fs::remove_file(&temporary);
        Error::Io {
            path: target,
            source,
        }
    })
}

fn write_new(path: &Path, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    use std::io::Write;
    // One left by a crash may have other permissions.
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    // From the start: a token must not be readable even for a moment.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    if sync {
        file.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kubecord-test-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_replaced_file_is_private_and_leaves_nothing_beside_it() {
        let dir = temp_dir("replace");
        let path = dir.join("settings.json");
        std::fs::write(&path, "old, and longer").unwrap();
        // Left by a crash.
        std::fs::write(dir.join("settings.json.tmp"), "half").unwrap();
        replace_file(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(names(&dir), ["settings.json"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_write_keeps_the_old_file() {
        let dir = temp_dir("full");
        let path = dir.join("accounts.json");
        std::fs::write(&path, "the accounts").unwrap();
        // A folder in the way of the new file stands in for the full disk.
        std::fs::create_dir(dir.join("accounts.json.tmp")).unwrap();
        assert!(replace_file_synced(&path, b"new").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"the accounts");
        std::fs::remove_dir(dir.join("accounts.json.tmp")).unwrap();
        // The last step fails: the new file must not stay behind.
        let taken = dir.join("taken");
        std::fs::create_dir_all(taken.join("full")).unwrap();
        assert!(replace_file(&taken, b"new").is_err());
        assert_eq!(names(&dir), ["accounts.json", "taken"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_stays_a_link() {
        let dir = temp_dir("link");
        std::fs::write(dir.join("real.json"), "old").unwrap();
        std::os::unix::fs::symlink(dir.join("real.json"), dir.join("link.json")).unwrap();
        replace_file(&dir.join("link.json"), b"new").unwrap();
        assert!(std::fs::symlink_metadata(dir.join("link.json")).unwrap().is_symlink());
        assert_eq!(std::fs::read(dir.join("real.json")).unwrap(), b"new");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
