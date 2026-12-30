//! Fonts of our own. Pango cannot add one on macOS, and lists what there is
//! once, as GTK starts: those already here are made known to macOS before
//! that, for this program alone, and one that comes later waits for the next
//! start.

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};

use gtk::pango;
use objc2_foundation::{NSString, NSURL};

/// `kCTFontManagerScopeProcess`
const THIS_PROGRAM: u32 = 1;

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontManagerRegisterFontsForURL(font: *const c_void, scope: u32, error: *mut *const c_void) -> bool;
}

thread_local! {
    static KNOWN: RefCell<HashSet<PathBuf>> = RefCell::default();
}

/// Before GTK is there.
pub(super) fn make_known() {
    let Some(files) = crate::theme::font_dir().and_then(|dir| std::fs::read_dir(dir).ok()) else { return };
    for file in files.flatten().map(|file| file.path()) {
        let Some(name) = file.to_str() else { continue };
        let address = NSURL::fileURLWithPath(&NSString::from_str(name));
        // SAFETY: an NSURL is a CFURL, and no error is asked for.
        if unsafe { CTFontManagerRegisterFontsForURL((&raw const *address).cast(), THIS_PROGRAM, std::ptr::null_mut()) } {
            KNOWN.with_borrow_mut(|known| known.insert(file));
        }
    }
}

/// Whether the fonts in `file` can be used.
pub(crate) fn add_font_file(_: &pango::FontMap, file: &Path) -> Result<(), String> {
    if KNOWN.with_borrow(|known| known.contains(file)) { Ok(()) } else { Err("from the next start on".to_owned()) }
}
