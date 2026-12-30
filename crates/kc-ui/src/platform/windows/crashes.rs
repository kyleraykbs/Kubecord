//! What the log says when the program is ended by a fault or by a library
//! that gives up. Windows' own record of it is switched off on some
//! computers, and names no place inside Kubecord.
//!
//! Each place is a library and an offset in it, which `addr2line` turns into
//! a line of code with the very build that was run.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, CONTEXT, EXCEPTION_POINTERS, RtlCaptureContext, RtlLookupFunctionEntry, RtlVirtualUnwind, SetUnhandledExceptionFilter,
    UNW_FLAG_NHANDLER,
};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};
use windows::Win32::System::Threading::{GetCurrentThreadId, SetThreadStackGuarantee};
use windows::core::PCWSTR;

/// Calls looked back on.
const DEPTH: usize = 40;

const SIGABRT: i32 = 22;

/// Ends of the program that may never reach the filter for unhandled faults:
/// there is no stack left for it, it cannot be found, or Windows ends the
/// program itself.
const NEVER_HANDLED: [u32; 6] = [
    0xC000_00FD, // stack overflow
    0xC000_0374, // damaged heap
    // The way back up the stack is lost: the filter is found by it.
    0xC000_00FF, // bad function table
    0xC000_0028, // bad stack
    0xC000_0029, // invalid unwind target
    0xC000_0026, // invalid disposition
];

/// Stack kept for telling of its overflow, in bytes.
const KEPT_STACK: u32 = 128 * 1024;

unsafe extern "C" {
    fn signal(number: i32, handler: extern "C" fn(i32)) -> *const c_void;
}

/// Windows fills these with instructions that need the alignment, of which
/// the `windows` crate's type knows nothing.
#[repr(C, align(16))]
struct State(CONTEXT);

/// Records from here on what ends the program.
pub(crate) fn record() {
    // SAFETY: both functions stay for as long as the program does.
    unsafe {
        SetUnhandledExceptionFilter(Some(fault));
        AddVectoredExceptionHandler(1, Some(early));
        let mut kept = KEPT_STACK;
        if SetThreadStackGuarantee(&mut kept).is_err() {
            tracing::warn!("no stack is kept for telling of a crash");
        }
        signal(SIGABRT, gives_up);
    }
}

fn say(line: &str) {
    crate::logging::write_at_once(format!("{line}\n").as_bytes());
}

/// One fault is told of; one in the telling is not.
fn first() -> bool {
    static TOLD: AtomicBool = AtomicBool::new(false);
    !TOLD.swap(true, Ordering::SeqCst)
}

/// Sees every fault before anything else does; most are dealt with later.
unsafe extern "system" fn early(told: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: Windows hands it over, valid during the call.
    if NEVER_HANDLED.contains(&unsafe { (*(*told).ExceptionRecord).ExceptionCode.0 as u32 }) {
        // SAFETY: as above.
        unsafe { fault(told) };
    }
    0
}

unsafe extern "system" fn fault(told: *const EXCEPTION_POINTERS) -> i32 {
    const CONTINUE_SEARCH: i32 = 0;
    if first() {
        // SAFETY: Windows hands both over, valid during the call.
        unsafe {
            let record = &*(*told).ExceptionRecord;
            // Before anything that could fail as well.
            say(&format!(
                "KUBECORD CRASHED: code {:#010x} at {:#x}, thread {}",
                record.ExceptionCode.0,
                record.ExceptionAddress as usize,
                GetCurrentThreadId()
            ));
            if record.NumberParameters >= 2 {
                say(&format!("crash: about {:#x}, {:#x}", record.ExceptionInformation[0], record.ExceptionInformation[1]));
            }
            look_back(State(*(*told).ContextRecord));
        }
    }
    CONTINUE_SEARCH
}

extern "C" fn gives_up(_: i32) {
    if first() {
        let mut here = State(CONTEXT::default());
        // SAFETY: `here` is this thread's own.
        unsafe {
            say(&format!("KUBECORD ENDED ITSELF (abort), thread {}", GetCurrentThreadId()));
            RtlCaptureContext(&mut here.0);
            look_back(here);
        }
    }
}

/// Says which calls led to `at`, the latest first.
///
/// # Safety
/// `at` is the state of this thread.
unsafe fn look_back(mut state: State) {
    let at = &mut state.0;
    for depth in 0..DEPTH {
        if at.Rip == 0 {
            break;
        }
        say(&format!("crash {depth:2}: {}", place(at.Rip)));
        // SAFETY: as the caller promises; the stack is only read.
        unsafe {
            let mut base = 0;
            let function = RtlLookupFunctionEntry(at.Rip, &mut base, None);
            if function.is_null() {
                // Calls nothing, so its caller is on top of the stack.
                if at.Rsp == 0 || at.Rsp % 8 != 0 {
                    break;
                }
                at.Rip = *(at.Rsp as *const u64);
                at.Rsp += 8;
            } else {
                let (mut data, mut frame) = (std::ptr::null_mut(), 0);
                RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, at.Rip, function, at, &mut data, &mut frame, None);
            }
        }
    }
}

/// The library an address is in, and where in it.
pub(super) fn place(address: u64) -> String {
    let mut module = HMODULE::default();
    let mut name = [0u16; 260];
    // SAFETY: the address is only looked up, and the buffers are ours.
    let length = unsafe {
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, PCWSTR(address as *const u16), &mut module).is_err() {
            return format!("{address:#x}");
        }
        GetModuleFileNameW(Some(module), &mut name) as usize
    };
    let path = String::from_utf16_lossy(&name[..length]);
    let file = path.rsplit('\\').next().unwrap_or_default();
    format!("{file}+{:#x}", address - module.0 as u64)
}
