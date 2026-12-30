//! The log file: `kubecord.log` in the cache folder, the run before as
//! `kubecord.log.1`, as the desktop's `logging.rs` keeps them, but smaller.
//! The app's own messages from info on, others' warnings.

use std::fs::File;
use std::io::{Error, ErrorKind, Result, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The most one run's log takes, in its two parts.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// The most that is copied as text: Android passes the clipboard on in one
/// message of a megabyte, two bytes a letter.
const MAX_TEXT: usize = 200 * 1024;

struct Log {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    most: u64,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

fn beside(path: &Path, name: &str) -> PathBuf {
    path.with_file_name(name)
}

impl Log {
    fn begin(folder: &Path, most: u64) -> Self {
        let _ = std::fs::create_dir_all(folder);
        let path = folder.join("kubecord.log");
        // Both parts of the last run become one.
        let earlier = beside(&path, "kubecord.log.0");
        if earlier.exists() {
            let joined = std::fs::OpenOptions::new().append(true).open(&earlier).and_then(|mut to| std::io::copy(&mut File::open(&path)?, &mut to));
            let _ = std::fs::rename(if joined.is_ok() { &earlier } else { &path }, beside(&path, "kubecord.log.1"));
            let _ = std::fs::remove_file(&earlier);
        } else {
            let _ = std::fs::rename(&path, beside(&path, "kubecord.log.1"));
        }
        Self { file: File::create(&path).ok(), path, size: 0, most }
    }

    fn write(&mut self, bytes: &[u8]) {
        let Some(file) = &mut self.file else { return };
        let _ = file.write_all(bytes);
        self.size += bytes.len() as u64;
        if self.size >= self.most / 2 {
            let _ = std::fs::rename(&self.path, beside(&self.path, "kubecord.log.0"));
            self.file = File::create(&self.path).ok();
            self.size = 0;
        }
    }

    fn read(&self, last: bool) -> Result<Vec<u8>> {
        if last {
            return std::fs::read(beside(&self.path, "kubecord.log.1"));
        }
        let mut bytes = std::fs::read(beside(&self.path, "kubecord.log.0")).unwrap_or_default();
        bytes.extend(std::fs::read(&self.path)?);
        Ok(bytes)
    }

    /// A run's log, and whether only its newest part is.
    fn text(&self, last: bool, most: usize) -> Result<(String, bool)> {
        let mut bytes = self.read(last)?;
        if bytes.is_empty() {
            return Err(Error::new(ErrorKind::NotFound, "nothing was written"));
        }
        let cut = bytes.len() > most;
        if cut {
            let from = bytes.len() - most;
            // From the start of a line on.
            let line = bytes[from..].iter().position(|byte| *byte == b'\n').map_or(from, |at| from + at + 1);
            bytes.drain(..line);
        }
        Ok((String::from_utf8_lossy(&bytes).replace('\0', ""), cut))
    }
}

/// Starts this run's log.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn begin(folder: &Path) {
    *LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Log::begin(folder, MAX_BYTES));
}

fn log<T>(read: impl FnOnce(&Log) -> Result<T>) -> Result<T> {
    let log = LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    log.as_ref().map_or_else(|| Err(ErrorKind::NotFound.into()), read)
}

/// The log of this run, or of the last, as text; and whether it is cut.
pub fn text(last: bool) -> Result<(String, bool)> {
    log(|log| log.text(last, MAX_TEXT))
}

/// Writes both to one file.
pub fn both(to: &Path) -> Result<()> {
    let (before, now) = log(|log| Ok((log.read(true).unwrap_or_default(), log.read(false)?)))?;
    std::fs::write(to, [b"--- the run before ---\n", &before[..], b"\n--- this run ---\n", &now].concat())
}

/// Writes to the log file; never fails the caller.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct Writer;

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        if let Some(log) = LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            log.write(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_run_has_its_log_and_a_long_one_keeps_its_end() {
        let folder = std::env::temp_dir().join(format!("kubecord-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut first = Log::begin(&folder, 100);
        assert!(first.text(true, 1000).is_err() && first.text(false, 1000).is_err(), "nothing yet");
        for line in 0..12 {
            first.write(format!("line {line:>3}\n").as_bytes());
        }
        let (text, cut) = first.text(false, 1000).unwrap();
        assert!(text.ends_with("line  11\n") && text.len() <= 100 && !cut, "{text}");
        assert_eq!(first.text(false, 12).unwrap(), ("line  11\n".to_owned(), true));
        let mut second = Log::begin(&folder, 100);
        second.write(b"again\n");
        assert_eq!(second.text(false, 1000).unwrap().0, "again\n");
        assert_eq!(second.text(true, 1000).unwrap().0, text);
        // And the one before that is gone.
        assert_eq!(Log::begin(&folder, 100).text(true, 1000).unwrap().0, "again\n");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
