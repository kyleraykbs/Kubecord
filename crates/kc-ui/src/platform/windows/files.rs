//! Files on the clipboard. GDK neither offers them to other programs nor
//! reads those that others offer.

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gtk::prelude::*;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::w;

/// `CF_HDROP`: a list of files.
const FILES: u32 = 15;
/// `DROPEFFECT_COPY`: pasting leaves the file where it is.
const COPY: u32 = 1;

pub(crate) fn copy_file(window: &impl IsA<gtk::Window>, path: &Path) -> std::io::Result<()> {
    let window = super::handle_of(window).ok_or_else(|| std::io::Error::other("the window is not up"))?;
    put(window, path).map_err(std::io::Error::other)
}

/// Whether files were copied, here or in another program.
pub(crate) fn has_copied_files() -> bool {
    // SAFETY: only asks.
    unsafe { IsClipboardFormatAvailable(FILES) }.is_ok()
}

/// The files that were copied, here or in another program.
pub(crate) fn copied_files() -> Vec<PathBuf> {
    if !has_copied_files() {
        return Vec::new();
    }
    // SAFETY: the clipboard is open while its list is read, which stays its
    // own, and closed after; each name gets as much room as Windows asks for.
    unsafe {
        if let Err(error) = open(None) {
            tracing::warn!(%error, "could not read the copied files");
            return Vec::new();
        }
        let files = GetClipboardData(FILES).map(|list| {
            let list = HDROP(list.0);
            (0..DragQueryFileW(list, u32::MAX, None))
                .map(|file| {
                    let mut name = vec![0; DragQueryFileW(list, file, None) as usize + 1];
                    let length = DragQueryFileW(list, file, Some(&mut name)) as usize;
                    PathBuf::from(std::ffi::OsString::from_wide(&name[..length]))
                })
                .collect()
        });
        let _ = CloseClipboard();
        files.unwrap_or_default()
    }
}

/// Opens the clipboard, which another program may be reading.
///
/// # Safety
/// `CloseClipboard` has to follow.
unsafe fn open(window: Option<HWND>) -> windows::core::Result<()> {
    let mut tries = 0;
    // SAFETY: the window is one of ours, or none.
    while let Err(error) = unsafe { OpenClipboard(window) } {
        tries += 1;
        if tries == 10 {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// `DROPFILES`, which is 20 bytes, then the paths, then an empty one.
fn list_of(path: &Path) -> Vec<u8> {
    let mut list = Vec::new();
    // Where the paths begin; a point and a flag that only dragging uses;
    // that the paths are UTF-16.
    for number in [20u32, 0, 0, 0, 1] {
        list.extend(number.to_le_bytes());
    }
    for unit in path.as_os_str().encode_wide().chain([0, 0]) {
        list.extend(unit.to_le_bytes());
    }
    list
}

fn put(window: HWND, path: &Path) -> windows::core::Result<()> {
    // SAFETY: the clipboard is open between the calls and closed on every
    // way out; `set` hands over memory of the size it wrote.
    unsafe {
        open(Some(window))?;
        let result = EmptyClipboard().and_then(|()| set(FILES, &list_of(path)));
        if result.is_ok() {
            let _ = set(RegisterClipboardFormatW(w!("Preferred DropEffect")), &COPY.to_le_bytes());
        }
        let _ = CloseClipboard();
        result
    }
}

/// # Safety
/// The clipboard is open, and this program's.
unsafe fn set(format: u32, bytes: &[u8]) -> windows::core::Result<()> {
    // SAFETY: the memory is as large as `bytes`, and Windows' once it is
    // on the clipboard.
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let place = GlobalLock(memory).cast::<u8>();
        if place.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        place.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        let _ = GlobalUnlock(memory);
        SetClipboardData(format, Some(HANDLE(memory.0)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WINDOW_EX_STYLE, WINDOW_STYLE};

    use super::*;

    #[test]
    fn another_program_gets_the_file() {
        let file = std::env::temp_dir().join("Kubecord lög.txt");
        std::fs::write(&file, "hello").unwrap();
        // SAFETY: a hidden window of a class Windows has.
        let window = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 1, 1, None, None, None, None)
        }
        .unwrap();
        put(window, &file).unwrap();
        assert!(has_copied_files());
        assert_eq!(copied_files(), [file.clone()]);
        let Ok(reader) = std::env::var("KUBECORD_CLIPBOARD_READER") else {
            return;
        };
        let read = std::process::Command::new(reader).output().unwrap();
        let read = String::from_utf8(read.stdout).unwrap();
        assert_eq!(read.trim(), format!("{} copy 1", file.display()));
    }
}
