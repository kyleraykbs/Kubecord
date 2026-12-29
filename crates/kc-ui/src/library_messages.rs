//! What the libraries print (GTK, WebKit, FFmpeg, GStreamer) goes to the log
//! as well: started from a menu, Kubecord's own error output leads nowhere,
//! and some of them end the program after a last message there.
//!
//! C's `stderr` is a variable. It gets a stream that writes on to the real
//! one and to the log, at once. Programs Kubecord starts keep the real one.
//! GLib writes to no stream without a file number, so it gets a writer.
//!
//! On Windows the C library's stream cannot be replaced: there only what
//! GLib's log hears is kept, which is GTK's and GStreamer's last words.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
#[cfg(not(windows))]
use std::ffi::c_int;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::glib::ffi::{
    G_LOG_WRITER_HANDLED, GFALSE, GLogField, GLogLevelFlags, GLogWriterOutput, g_free, g_log_set_writer_func, g_log_writer_format_fields,
};

/// The same message goes into the log this often in [`WINDOW`], and all of
/// them together [`MOST`] times.
const SAME: u32 = 3;
const MOST: u32 = 200;
const WINDOW: Duration = Duration::from_secs(60);

#[cfg(not(windows))]
#[repr(C)]
struct Functions {
    read: *const c_void,
    write: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize) -> isize>,
    seek: *const c_void,
    close: *const c_void,
}

unsafe extern "C" {
    #[cfg(not(windows))]
    static mut stderr: *mut libc::FILE;
    /// GLib's (2.68); its Rust binding is only there with some features.
    fn g_log_writer_default_would_drop(level: GLogLevelFlags, domain: *const c_char) -> gtk::glib::ffi::gboolean;
    #[cfg(not(windows))]
    fn fopencookie(cookie: *mut c_void, mode: *const c_char, functions: Functions) -> *mut libc::FILE;
}

/// What is to be written of what is printed.
#[derive(Default)]
struct Sieve {
    /// A line not ended yet.
    begun: Vec<u8>,
    since: Option<Instant>,
    seen: HashMap<String, u32>,
    lines: u32,
}

impl Sieve {
    /// Takes what was printed and returns the lines to write.
    fn take(&mut self, printed: &[u8], now: Instant) -> Vec<String> {
        self.begun.extend_from_slice(printed);
        let mut out = Vec::new();
        while let Some(end) = self.begun.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.begun.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line).trim().to_owned();
            if !line.is_empty() && self.wanted(&line, now) {
                out.push(line);
            }
        }
        // Not a line at all.
        if self.begun.len() > 4096 {
            self.begun.clear();
        }
        out
    }

    fn wanted(&mut self, line: &str, now: Instant) -> bool {
        if self.since.is_none_or(|since| now.duration_since(since) >= WINDOW) {
            *self = Self { begun: std::mem::take(&mut self.begun), since: Some(now), ..Self::default() };
        }
        if self.lines >= MOST {
            return false;
        }
        // Times, process numbers and addresses differ in the same message.
        let same: String = line.chars().filter(|letter| !letter.is_ascii_hexdigit()).take(120).collect();
        let times = self.seen.entry(same).or_default();
        *times += 1;
        let wanted = *times <= SAME;
        self.lines += u32::from(wanted);
        wanted
    }
}

static SIEVE: Mutex<Option<Sieve>> = Mutex::new(None);

#[cfg(not(windows))]
unsafe extern "C" fn write(_: *mut c_void, bytes: *const c_char, count: usize) -> isize {
    // SAFETY: what C's stream holds.
    pass_on(unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), count) });
    count as isize
}

unsafe extern "C" fn glib_writes(level: GLogLevelFlags, fields: *const GLogField, count: usize, _: *mut c_void) -> GLogWriterOutput {
    // SAFETY: what GLib calls its writers with, handed on to its own.
    unsafe {
        if g_log_writer_default_would_drop(level, std::ptr::null()) == GFALSE {
            let text = g_log_writer_format_fields(level, fields, count, GFALSE);
            pass_on(&[CStr::from_ptr(text).to_bytes(), b"\n"].concat());
            g_free(text.cast());
        }
    }
    G_LOG_WRITER_HANDLED
}

fn pass_on(printed: &[u8]) {
    #[cfg(windows)]
    let _ = std::io::Write::write_all(&mut std::io::stderr(), printed);
    // SAFETY: 2 is the real error output.
    #[cfg(not(windows))]
    unsafe { libc::write(2, printed.as_ptr().cast(), printed.len()) };
    // Never waits: this can be a program about to end, or a message from
    // within the writing of another.
    if let Ok(mut sieve) = SIEVE.try_lock() {
        for line in sieve.get_or_insert_default().take(printed, Instant::now()) {
            crate::logging::write_foreign(&line);
        }
    }
}

/// Sends what GLib's log hears to ours too, from here on.
#[cfg(windows)]
pub(crate) fn follow() {
    // SAFETY: called once, before anything logs.
    unsafe { g_log_set_writer_func(Some(glib_writes), std::ptr::null_mut(), None) };
}

/// Sends what C libraries print to the log too, from here on.
#[cfg(not(windows))]
pub(crate) fn follow() {
    let functions = Functions { read: std::ptr::null(), write: Some(write), seek: std::ptr::null(), close: std::ptr::null() };
    // SAFETY: called before any other thread exists; the stream is never
    // closed, and unbuffered, as the one it takes the place of.
    unsafe {
        let stream = fopencookie(std::ptr::null_mut(), c"w".as_ptr(), functions);
        if !stream.is_null() {
            libc::setvbuf(stream, std::ptr::null_mut(), libc::_IONBF as c_int, 0);
            stderr = stream;
        }
        g_log_set_writer_func(Some(glib_writes), std::ptr::null_mut(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_of_one_message_leaves_room_for_others() {
        let (mut sieve, now) = (Sieve::default(), Instant::now());
        let mut kept = 0;
        for at in 0..5000 {
            kept += sieve.take(format!("(kubecord:{at}): Gdk-CRITICAL **: 19:23:{at}: no texture\n").as_bytes(), now).len();
        }
        assert_eq!(kept, SAME as usize);
        assert!(sieve.take(b"ERROR **: video meta uses ", now).is_empty());
        assert_eq!(sieve.take(b"432x240\n\n", now), ["ERROR **: video meta uses 432x240"]);
        // A minute later it is told again.
        assert_eq!(sieve.take(b"(kubecord:1): Gdk-CRITICAL **: 19:23:1: no texture\n", now + WINDOW).len(), 1);
    }

    #[cfg(not(windows))]
    #[test]
    fn what_libraries_print_is_followed() {
        unsafe extern "C" {
            fn fputs(text: *const c_char, stream: *mut libc::FILE) -> c_int;
        }
        follow();
        // More than once: a line said while another test's is being written
        // is passed over.
        for left in (0..50).rev() {
            // SAFETY: a valid text and stream.
            unsafe { fputs(c"zzz printed\n".as_ptr(), stderr) };
            gtk::glib::g_warning!("Tests", "zzz warned");
            let mut sieve = SIEVE.lock().unwrap();
            let seen: Vec<&String> = sieve.get_or_insert_default().seen.keys().filter(|line| line.contains("zzz")).collect();
            if seen.len() == 2 {
                return;
            }
            assert!(left > 0, "{seen:?}");
            drop(sieve);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}
