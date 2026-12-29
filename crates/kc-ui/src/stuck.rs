//! Where the main thread is while it holds the window: the functions it is
//! in, taken from outside by the thread that watches (stalls.rs).
//!
//! A signal has the main thread write down its own return addresses. They
//! go to the log as `file+offset`, with a name where the file tells one;
//! `scripts/stuck` turns the rest into names.

use std::ffi::{CStr, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const DEPTH: usize = 64;
/// Beginning with this many of the innermost: the handler's own.
const OWN: usize = 2;

static FRAMES: [AtomicPtr<c_void>; DEPTH] = [const { AtomicPtr::new(std::ptr::null_mut()) }; DEPTH];
static COUNT: AtomicUsize = AtomicUsize::new(0);
static ASKED: AtomicBool = AtomicBool::new(false);
/// Which thread is asked: a late answer of another is none.
static WHO: AtomicUsize = AtomicUsize::new(0);
/// There is room for one answer: one asks at a time.
static ASKING: Mutex<()> = Mutex::new(());

unsafe extern "C" {
    fn backtrace(frames: *mut *mut c_void, most: c_int) -> c_int;
}

fn signal() -> c_int {
    libc::SIGRTMIN() + 9
}

extern "C" fn answer(_: c_int) {
    // SAFETY: only names this thread.
    if WHO.load(Ordering::Acquire) != unsafe { libc::pthread_self() } as usize {
        return;
    }
    // Once for each time asked, whoever sends the signal.
    if !ASKED.swap(false, Ordering::Acquire) {
        return;
    }
    let mut frames = [std::ptr::null_mut(); DEPTH];
    // SAFETY: room for DEPTH; it was called before (`Thread::this`), so it
    // loads and allocates nothing now. The errno of what is interrupted is
    // kept.
    let count = unsafe {
        let errno = *libc::__errno_location();
        let count = backtrace(frames.as_mut_ptr(), DEPTH as c_int);
        *libc::__errno_location() = errno;
        count
    };
    for (kept, frame) in FRAMES.iter().zip(frames) {
        kept.store(frame, Ordering::Relaxed);
    }
    COUNT.store(count.max(0) as usize, Ordering::Release);
}

/// A thread that can be asked where it is.
#[derive(Clone, Copy)]
pub(crate) struct Thread(libc::pthread_t);

impl Thread {
    /// The one this is called on; it has to outlive all who ask.
    pub(crate) fn this() -> Self {
        let mut first = [std::ptr::null_mut(); 4];
        // SAFETY: a handler that only does what a handler may.
        unsafe {
            backtrace(first.as_mut_ptr(), 4);
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = answer as extern "C" fn(c_int) as usize;
            action.sa_flags = libc::SA_RESTART;
            libc::sigaction(signal(), &action, std::ptr::null_mut());
            Self(libc::pthread_self())
        }
    }

    /// The functions it is in now, the innermost first.
    pub(crate) fn place(self) -> Option<String> {
        let _alone = ASKING.lock().unwrap_or_else(PoisonError::into_inner);
        COUNT.store(0, Ordering::Relaxed);
        WHO.store(self.0 as usize, Ordering::Release);
        ASKED.store(true, Ordering::Release);
        // SAFETY: the thread lives as long as the program.
        if unsafe { libc::pthread_kill(self.0, signal()) } != 0 {
            return None;
        }
        let since = Instant::now();
        while COUNT.load(Ordering::Acquire) == 0 {
            if since.elapsed() > Duration::from_millis(50) {
                ASKED.store(false, Ordering::Relaxed);
                return None;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let count = COUNT.load(Ordering::Acquire).min(DEPTH);
        let places: Vec<String> = FRAMES[..count].iter().skip(OWN).map(|frame| named(frame.load(Ordering::Relaxed))).collect();
        Some(places.join(" < "))
    }
}

fn named(address: *mut c_void) -> String {
    // SAFETY: only looks the address up.
    unsafe {
        let mut found: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(address, &mut found) == 0 || found.dli_fname.is_null() {
            return "?".to_owned();
        }
        let file = CStr::from_ptr(found.dli_fname).to_string_lossy();
        let file = file.rsplit('/').next().unwrap_or_default();
        let offset = address as usize - found.dli_fbase as usize;
        // The program's own names are not told here, or wrongly.
        if found.dli_sname.is_null() || !file.contains(".so") {
            return format!("{file}+{offset:#x}");
        }
        format!("{}@{}", CStr::from_ptr(found.dli_sname).to_string_lossy(), file.split(".so").next().unwrap_or(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_thread_says_where_it_is() {
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            tell.send(Thread::this().0 as usize).unwrap();
            std::thread::sleep(Duration::from_secs(3600));
        });
        let thread = Thread(told.recv().unwrap() as libc::pthread_t);
        // A busy computer takes a while to put it to sleep, and to answer.
        let mut said = Vec::new();
        for _ in 0..6000 {
            let place = thread.place().unwrap_or_default();
            if place.contains("nanosleep") {
                said.push(place);
            }
            if said.len() == 3 {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{said:?}, last {:?}", thread.place());
    }
}
