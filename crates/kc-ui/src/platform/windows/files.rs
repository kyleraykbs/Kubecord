//! Files on the clipboard. GDK offers them to its own programs only.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use gtk::prelude::*;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::core::w;

/// `CF_HDROP`: a list of files.
const FILES: u32 = 15;
/// `DROPEFFECT_COPY`: pasting leaves the file where it is.
const COPY: u32 = 1;

pub(crate) fn copy_file(window: &impl IsA<gtk::Window>, path: &Path) -> std::io::Result<()> {
    let window = super::handle_of(window).ok_or_else(|| std::io::Error::other("the window is not up"))?;
    put(window, path).map_err(std::io::Error::other)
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
        // Another program may be reading it.
        let mut tries = 0;
        while let Err(error) = OpenClipboard(Some(window)) {
            tries += 1;
            if tries == 10 {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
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
        let Ok(reader) = std::env::var("KUBECORD_CLIPBOARD_READER") else {
            return;
        };
        let read = std::process::Command::new(reader).output().unwrap();
        let read = String::from_utf8(read.stdout).unwrap();
        assert_eq!(read.trim(), format!("{} copy 1", file.display()));
    }
}
