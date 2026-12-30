//! Where the main thread is while a turn of it is late: some samples a
//! minute go to the log, which `scripts/stuck` turns into names.
//!
//! The thread stands still only while its registers and its stack are copied,
//! with nothing called that could wait for it. The way back up the calls is
//! then found in the copy. Not by Windows' own `RtlVirtualUnwind`: it believes
//! what it reads, and a thread stopped between two instructions that belong
//! together has registers that lead nowhere. That ended the program.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, ReadProcessMemory, RtlLookupFunctionEntry};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, GetCurrentThreadStackLimits, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME,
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
    /// Its stack, which grows from the end to the start.
    stack: std::ops::Range<usize>,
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
        Ok(Self { thread, stack: low..high, copy: vec![0; STACK] })
    }

    /// The calls it is in now, the innermost first.
    fn calls(&mut self) -> Vec<u64> {
        let mut state = State(CONTEXT { ContextFlags: CONTEXT_FULL_AMD64, ..Default::default() });
        // SAFETY: between the two only the system itself is called, which waits
        // for no lock of the thread's. It copies, as it says no where nothing
        // is to be read: the thread may be on another stack for a while.
        let words = unsafe {
            if SuspendThread(self.thread) == u32::MAX {
                return Vec::new();
            }
            let from = GetThreadContext(self.thread, &mut state.0).map_or(0, |()| state.0.Rsp as usize);
            let words = if from % 8 == 0 && self.stack.contains(&from) { ((self.stack.end - from) / 8).min(STACK) } else { 0 };
            let copied = words != 0 && ReadProcessMemory(GetCurrentProcess(), from as *const _, self.copy.as_mut_ptr().cast(), words * 8, None).is_ok();
            ResumeThread(self.thread);
            if copied { words } else { 0 }
        };
        if words == 0 {
            return Vec::new();
        }
        let at = &state.0;
        let stack = Stack { from: at.Rsp, words: &self.copy[..words] };
        let registers = [
            at.Rax, at.Rcx, at.Rdx, at.Rbx, at.Rsp, at.Rbp, at.Rsi, at.Rdi, at.R8, at.R9, at.R10, at.R11, at.R12, at.R13, at.R14, at.R15,
        ];
        let mut call = Call { at: at.Rip, registers };
        let mut calls = Vec::with_capacity(DEPTH);
        while calls.len() < DEPTH && call.at != 0 {
            calls.push(call.at);
            let below = call.registers[RSP];
            // Always further up: whatever it reads, this ends.
            match call.caller(&stack) {
                Some(caller) if caller.registers[RSP] > below => call = caller,
                _ => break,
            }
        }
        calls
    }
}

/// What was copied of a stack that began at `from`.
struct Stack<'a> {
    from: u64,
    words: &'a [u64],
}

impl Stack<'_> {
    /// What stood at `address`, if that was copied.
    fn read(&self, address: u64) -> Option<u64> {
        let away = address.checked_sub(self.from)?;
        (away % 8 == 0).then(|| self.words.get((away / 8) as usize).copied()).flatten()
    }
}

const RSP: usize = 4;

/// Where a call is, and what its registers hold.
struct Call {
    at: u64,
    registers: [u64; 16],
}

impl Call {
    /// The one it returns to, by what the library's table says of how the
    /// function sets up its stack ("x64 exception handling", UNWIND_INFO).
    fn caller(self, stack: &Stack) -> Option<Self> {
        let mut base = 0;
        // SAFETY: only looks the address up.
        let function = unsafe { RtlLookupFunctionEntry(self.at, &mut base, None) };
        if function.is_null() {
            // Calls nothing, so its caller is on top of the stack.
            return self.returned(stack);
        }
        // SAFETY: an entry of a library's table, which stays as it is. Three
        // numbers: where the function begins and ends, and what tells of it.
        let [begins, _, told] = unsafe { std::ptr::read_unaligned(function.cast::<[u32; 3]>()) };
        let offset = self.at.saturating_sub(base + u64::from(begins));
        // SAFETY: as above.
        unsafe { self.undone(stack, base, told, offset) }
    }

    fn returned(mut self, stack: &Stack) -> Option<Self> {
        self.at = stack.read(self.registers[RSP])?;
        self.registers[RSP] += 8;
        Some(self)
    }

    /// Undoes what the function did up to `offset` in it, and returns.
    ///
    /// # Safety
    /// `told` leads from `base` to an UNWIND_INFO of a loaded library.
    unsafe fn undone(mut self, stack: &Stack, base: u64, mut told: u32, mut offset: u64) -> Option<Self> {
        // A function in parts names the part before: a few at most.
        for _ in 0..32 {
            // SAFETY: as the caller promises, as far as it says it goes.
            let byte = |at: u64| unsafe { *((base + u64::from(told) + at) as *const u8) };
            let slot = |index: u64| u64::from(byte(4 + index * 2)) | u64::from(byte(5 + index * 2)) << 8;
            let (flags, prologue, count) = (byte(0) >> 3, u64::from(byte(1)), u64::from(byte(2)));
            let (frame, frame_offset) = (usize::from(byte(3) & 15), u64::from(byte(3) >> 4) * 16);
            let mut index = 0;
            let mut framed = false;
            while index < count {
                let (when, what) = (slot(index) & 0xFF, slot(index) >> 8);
                let (what, with) = (what & 15, what >> 4);
                let far = || slot(index + 1) | slot(index + 2) << 16;
                let slots = match what {
                    1 if with == 0 => 2,
                    1 | 5 | 7 | 9 => 3,
                    4 | 6 | 8 => 2,
                    _ => 1,
                };
                if index + slots > count && what != 6 {
                    return None;
                }
                // Not done yet where it was stopped.
                if offset >= prologue || when <= offset {
                    // Where its fixed part of the stack begins.
                    let fixed = if frame != 0 && !framed { self.registers[frame].wrapping_sub(frame_offset) } else { self.registers[RSP] };
                    match what {
                        0 => {
                            self.registers[with as usize] = stack.read(self.registers[RSP])?;
                            self.registers[RSP] += 8;
                        }
                        1 if with == 0 => self.registers[RSP] = self.registers[RSP].checked_add(slot(index + 1) * 8)?,
                        1 => self.registers[RSP] = self.registers[RSP].checked_add(far())?,
                        2 => self.registers[RSP] = self.registers[RSP].checked_add(with * 8 + 8)?,
                        3 => {
                            self.registers[RSP] = self.registers[frame].wrapping_sub(frame_offset);
                            framed = true;
                        }
                        4 => self.registers[with as usize] = stack.read(fixed.checked_add(slot(index + 1) * 8)?)?,
                        5 => self.registers[with as usize] = stack.read(fixed.checked_add(far())?)?,
                        // Windows itself called in between.
                        10 => {
                            let top = self.registers[RSP].checked_add(with * 8)?;
                            self.at = stack.read(top)?;
                            self.registers[RSP] = stack.read(top.checked_add(24)?)?;
                            return Some(self);
                        }
                        _ => {}
                    }
                }
                index += slots;
            }
            const CHAINED: u8 = 4;
            if flags & CHAINED == 0 {
                return self.returned(stack);
            }
            let next = 4 + (count + 1) / 2 * 4;
            let number = |at: u64| u32::from_le_bytes([byte(at), byte(at + 1), byte(at + 2), byte(at + 3)]);
            told = number(next + 8);
            offset = u64::MAX;
        }
        None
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

    /// Stopped anywhere at all, thousands of times, it neither ends the
    /// program nor harms what is stopped.
    #[test]
    fn a_busy_thread_can_be_stopped_anywhere() {
        fn work(left: u32, words: &mut Vec<String>) -> usize {
            if left == 0 {
                words.sort();
                return words.iter().map(String::len).sum();
            }
            words.push(format!("{left:?} {:.3}", f64::from(left).sqrt()));
            let sum = work(left - 1, words);
            words.pop();
            sum + 1
        }
        let (tell, told) = std::sync::mpsc::channel();
        let over = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = over.clone();
        let working = std::thread::spawn(move || {
            tell.send(Main::this().unwrap()).unwrap();
            let first = work(60, &mut Vec::new());
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                assert_eq!(work(60, &mut Vec::new()), first);
            }
        });
        let mut main = told.recv().unwrap();
        let deep = (0..20_000).filter(|_| main.calls().len() > 5).count();
        over.store(true, std::sync::atomic::Ordering::Relaxed);
        working.join().unwrap();
        assert!(deep > 10_000, "{deep}");
    }
}
