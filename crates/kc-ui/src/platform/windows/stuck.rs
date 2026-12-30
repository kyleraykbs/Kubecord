//! Where the main thread is while a turn of it is late: some samples a
//! minute go to the log, which `scripts/stuck` turns into names.
//!
//! The thread stands still only while its registers and its stack are copied,
//! with nothing called that could wait for it. The way back up the calls is
//! then found in the copy, whose own addresses are moved along.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, GetCurrentThreadStackLimits, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME,
};

/// A turn this long is looked into.
const LATE: Duration = Duration::from_millis(20);
const EVERY: Duration = Duration::from_millis(8);
/// Samples told of in a minute, any of those taken as likely as another.
const TOLD: usize = 16;
/// Calls looked back on.
const DEPTH: usize = 48;
/// As much of the stack as is copied, in words.
const STACK: usize = 32 * 1024;

/// Windows fills these with instructions that need the alignment.
#[repr(C, align(16))]
struct State(CONTEXT);

struct Main {
    thread: HANDLE,
    /// The end of its stack.
    top: usize,
    copy: Vec<u64>,
}

// SAFETY: a handle may be used from any thread.
unsafe impl Send for Main {}

impl Main {
    /// The thread this is called on; it has to outlive all who ask.
    fn this() -> windows::core::Result<Self> {
        let (mut low, mut high) = (0, 0);
        // SAFETY: asks for this thread's own.
        let thread = unsafe {
            GetCurrentThreadStackLimits(&mut low, &mut high);
            OpenThread(THREAD_GET_CONTEXT | THREAD_SUSPEND_RESUME, false, GetCurrentThreadId())?
        };
        Ok(Self { thread, top: high, copy: vec![0; STACK] })
    }

    /// The calls it is in now, the innermost first.
    fn calls(&mut self) -> Vec<u64> {
        let mut state = State(CONTEXT { ContextFlags: CONTEXT_FULL_AMD64, ..Default::default() });
        // SAFETY: between the two nothing is called that waits or allocates,
        // as the thread may hold any lock; what is copied is its stack from
        // its innermost call on, all of it in use.
        let words = unsafe {
            if SuspendThread(self.thread) == u32::MAX {
                return Vec::new();
            }
            let from = GetThreadContext(self.thread, &mut state.0).map_or(0, |()| state.0.Rsp as usize);
            let words = if from != 0 && from % 8 == 0 && from < self.top { ((self.top - from) / 8).min(STACK) } else { 0 };
            std::ptr::copy_nonoverlapping(from as *const u64, self.copy.as_mut_ptr(), words);
            ResumeThread(self.thread);
            words
        };
        if words == 0 {
            return Vec::new();
        }
        let at = &mut state.0;
        let (from, here) = (at.Rsp, self.copy.as_ptr() as u64);
        let end = from + words as u64 * 8;
        let moved = |word: u64| if (from..end).contains(&word) { word - from + here } else { word };
        for word in &mut self.copy[..words] {
            *word = moved(*word);
        }
        for register in [&mut at.Rsp, &mut at.Rbp, &mut at.Rbx, &mut at.Rsi, &mut at.Rdi, &mut at.R12, &mut at.R13, &mut at.R14, &mut at.R15] {
            *register = moved(*register);
        }
        // Room for what unwinding a call reads past where it stands.
        let inside = here..here + (words as u64).saturating_sub(64) * 8;
        let mut calls = Vec::with_capacity(DEPTH);
        while calls.len() < DEPTH && at.Rip != 0 && inside.contains(&at.Rsp) {
            calls.push(at.Rip);
            // SAFETY: reads the copy, which `at` points into, and tables of
            // the libraries.
            unsafe {
                let mut base = 0;
                let function = RtlLookupFunctionEntry(at.Rip, &mut base, None);
                if function.is_null() {
                    // Calls nothing, so its caller is on top of the stack.
                    if at.Rsp % 8 != 0 {
                        break;
                    }
                    at.Rip = *(at.Rsp as *const u64);
                    at.Rsp += 8;
                } else {
                    let (mut data, mut frame): (*mut c_void, u64) = (std::ptr::null_mut(), 0);
                    RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, at.Rip, function, at, &mut data, &mut frame, None);
                }
            }
        }
        calls
    }
}

/// Watches the thread this is called on. `turn` tells for how long it has
/// been at its present turn, if at one, and what it does there.
pub(crate) fn watch(turn: impl Fn() -> Option<(Duration, &'static str)> + Send + 'static) {
    let mut main = match Main::this() {
        Ok(main) => main,
        Err(error) => return tracing::warn!(%error, "slow moments are not looked into"),
    };
    let watching = std::thread::Builder::new().name("kc-sampler".to_owned()).spawn(move || {
        let mut kept: Vec<(u64, &'static str, Vec<u64>)> = Vec::with_capacity(TOLD);
        let (mut minute, mut seen, mut dice) = (Instant::now(), 0_u64, 0x9E37_79B9_7F4A_7C15_u64);
        loop {
            std::thread::sleep(EVERY);
            if let Some((lasted, what)) = turn().filter(|(lasted, _)| *lasted >= LATE) {
                let calls = main.calls();
                if !calls.is_empty() {
                    seen += 1;
                    dice ^= dice << 13;
                    dice ^= dice >> 7;
                    dice ^= dice << 17;
                    let sample = (lasted.as_millis() as u64, what, calls);
                    if kept.len() < TOLD {
                        kept.push(sample);
                    } else if let Some(place) = kept.get_mut((dice % seen) as usize) {
                        *place = sample;
                    }
                }
            }
            if minute.elapsed() >= Duration::from_secs(60) {
                if seen > 0 {
                    tracing::info!(samples = seen, told = kept.len(), "slow moments of the last minute");
                }
                for (ms, what, calls) in kept.drain(..) {
                    let place = calls.into_iter().map(super::crashes::place).collect::<Vec<_>>().join(" < ");
                    tracing::info!(ms, what, place, "the window is held here");
                }
                (minute, seen) = (Instant::now(), 0);
            }
        }
    });
    if let Err(error) = watching {
        tracing::warn!(%error, "slow moments are not looked into");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[inline(never)]
    fn deep(left: u32, tell: &std::sync::mpsc::Sender<Main>) -> u32 {
        if left == 0 {
            tell.send(Main::this().unwrap()).unwrap();
            std::thread::sleep(Duration::from_secs(3600));
        }
        deep(left - 1, tell) + std::hint::black_box(1)
    }

    #[test]
    fn a_stuck_thread_says_where_it_is() {
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || deep(12, &tell));
        let mut main = told.recv().unwrap();
        // Until it has gone to sleep.
        for _ in 0..600 {
            std::thread::sleep(Duration::from_millis(100));
            let calls = main.calls();
            // The same place in `deep` for each time it called itself.
            let most = calls.iter().map(|call| calls.iter().filter(|other| *other == call).count()).max().unwrap_or(0);
            if most >= 11 {
                return;
            }
        }
        panic!("{:x?}", main.calls());
    }
}
