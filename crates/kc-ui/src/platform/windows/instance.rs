//! One Kubecord at a time: a second start brings the first one's window up.

use std::rc::Rc;
use std::sync::OnceLock;

use gtk::glib;
use gtk::prelude::*;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::w;

use crate::shell::AppState;

/// An event handle; any thread may wait on or set it.
#[derive(Clone, Copy)]
struct Event(HANDLE);
// SAFETY: kernel handles belong to the process, not to a thread.
unsafe impl Send for Event {}
// SAFETY: as above, and the calls on it are thread-safe.
unsafe impl Sync for Event {}

/// Kept open for as long as Kubecord runs: that is what others find.
static OPEN: OnceLock<Event> = OnceLock::new();

/// Whether another Kubecord runs already. It is then asked to come up.
pub(crate) fn another_is_running() -> bool {
    // SAFETY: a constant name and no pointers kept; the handle stays open.
    unsafe {
        let Ok(event) = CreateEventW(None, false, false, w!("Local\\io.github.kyleraykbs.Kubecord")) else {
            return false;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Windows only lets the program in front hand the focus on.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = SetEvent(event);
            return true;
        }
        let _ = OPEN.set(Event(event));
    }
    false
}

/// Brings the window up whenever another start asks for it.
pub(super) fn present_when_asked(app: &Rc<AppState>) {
    let Some(event) = OPEN.get().copied() else {
        return;
    };
    let (asked, asks) = async_channel::unbounded::<()>();
    std::thread::spawn(move || {
        let event = event;
        // SAFETY: the handle is never closed.
        while unsafe { WaitForSingleObject(event.0, INFINITE) } == WAIT_OBJECT_0 {
            if asked.send_blocking(()).is_err() {
                break;
            }
        }
    });
    let window = app.window.downgrade();
    glib::spawn_future_local(async move {
        while asks.recv().await.is_ok() {
            let Some(window) = window.upgrade() else { break };
            window.present();
        }
    });
}
