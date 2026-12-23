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
