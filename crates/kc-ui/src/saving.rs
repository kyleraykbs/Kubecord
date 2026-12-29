//! Files written off the main thread: a write waits for the disk, and on
//! Windows for the virus scanner, while the window stands still.
//!
//! One thread writes them all, in the order they were given, so a newer
//! text of a file is never replaced by an older one. What is given as the
//! program ends may not be written: only for what is no loss.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

pub(crate) fn write_later(path: PathBuf, text: String) {
    static WRITER: OnceLock<Sender<(PathBuf, String)>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (writer, files) = channel::<(PathBuf, String)>();
        let _ = std::thread::Builder::new().name("saving".into()).spawn(move || {
            while let Ok((path, text)) = files.recv() {
                if let Some(folder) = path.parent() {
                    let _ = std::fs::create_dir_all(folder);
                }
                if let Err(error) = std::fs::write(&path, text) {
                    tracing::debug!(%error, "could not save a file");
                }
            }
        });
        writer
    });
    let _ = writer.send((path, text));
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_last_text_given_stays() {
        let folder = std::env::temp_dir().join(format!("kc-saving-{}", std::process::id()));
        let path = folder.join("inner/file");
        for n in 0..50 {
            super::write_later(path.clone(), n.to_string());
        }
        let done = (0..12_000).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            std::fs::read_to_string(&path).is_ok_and(|text| text == "49")
        });
        let _ = std::fs::remove_dir_all(&folder);
        assert!(done);
    }
}
