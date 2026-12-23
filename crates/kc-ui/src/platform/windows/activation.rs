//! A click on a notification brings Kubecord to the front.
//!
//! Windows lets a program come to the front only when the user just did
//! something with it. A click on a toast is that, for the toast's "activator":
//! an object Windows calls, and hands the right to come to the front with
//! the call. A toast's `Activated` event has no such promise. The right is
//! used at once, on the thread of the call: by the time the main thread gets
//! to it, the user may have clicked elsewhere.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_POINTER, HWND};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoInitializeEx, CoRegisterClassObject, IClassFactory,
    IClassFactory_Impl, REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Notifications::{
    INotificationActivationCallback, INotificationActivationCallback_Impl, NOTIFICATION_USER_INPUT_DATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
};
// `implement` writes this name.
use windows::core as windows_core;
use windows::core::{BOOL, GUID, IUnknown, Interface, PCWSTR, Ref, implement};

/// Kubecord's activator. Also in `packaging/windows/installer.nsi`.
const CLASS: GUID = GUID::from_u128(0x5e0b6c0d_7e1c_4c53_9b1f_4b1c0e7d2a91);

/// The main window, for other threads.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static APPLICATION: Mutex<Option<glib::SendWeakRef<gtk::Application>>> = Mutex::new(None);
/// The last click: Windows may tell of it both ways.
static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);

pub(super) fn class_id() -> String {
    format!("{{{CLASS:?}}}")
}

pub(super) fn set_application(application: &gtk::Application) {
    if let Ok(mut known) = APPLICATION.lock() {
        *known = Some(glib::SendWeakRef::from(application.downgrade()));
    }
}

/// Splits what a toast hands back into the action and its target.
fn parse(launch: &str) -> Option<(&str, &str)> {
    launch.split_once(' ').filter(|(action, _)| !action.is_empty())
}

/// Whether `launch` is the click before told again.
fn told_before(last: &mut Option<(String, Instant)>, launch: &str, now: Instant) -> bool {
    let again = last
        .as_ref()
        .is_some_and(|(known, at)| known == launch && now.duration_since(*at) < Duration::from_secs(1));
    *last = Some((launch.to_owned(), now));
    again
}

/// A toast was clicked. On any thread.
pub(super) fn clicked(launch: &str, told_by: &str) {
    let in_front = come_to_front();
    let again = LAST.lock().is_ok_and(|mut last| told_before(&mut last, launch, Instant::now()));
    tracing::info!(told_by, in_front, again, "a notification was clicked");
    if again {
        return;
    }
    let Some((action, target)) = parse(launch) else { return };
    let (action, target) = (action.to_owned(), target.to_owned());
    glib::MainContext::default().invoke(move || {
        let application = APPLICATION.lock().ok().and_then(|known| known.as_ref().and_then(|known| known.upgrade()));
        if let Some(application) = application {
            application.activate_action(&action, Some(&target.to_variant()));
        }
    });
}

/// False when Windows does not let us; it flashes the taskbar button then.
fn come_to_front() -> bool {
    let window = HWND(WINDOW.load(Ordering::Acquire) as *mut _);
    if window.is_invalid() {
        return false;
    }
    // SAFETY: calls on a window handle, which may also be a stale one.
    unsafe {
        // For the main thread, which presents the window once more.
        let _ = AllowSetForegroundWindow(GetCurrentProcessId());
        if IsIconic(window).as_bool() {
            // Not waiting for the main thread, which owns the window.
            let _ = ShowWindowAsync(window, SW_RESTORE);
        }
        SetForegroundWindow(window).as_bool()
    }
}

#[implement(INotificationActivationCallback)]
struct Activator;

impl INotificationActivationCallback_Impl for Activator_Impl {
    fn Activate(
        &self,
        _: &PCWSTR,
        launch: &PCWSTR,
        _: *const NOTIFICATION_USER_INPUT_DATA,
        _: u32,
    ) -> windows::core::Result<()> {
        // SAFETY: Windows passes a NUL-terminated text, or none.
        let launch = if launch.is_null() { String::new() } else { unsafe { launch.to_string() }.unwrap_or_default() };
        clicked(&launch, "activator");
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface: *const GUID,
        object: *mut *mut std::ffi::c_void,
    ) -> windows::core::Result<()> {
        if object.is_null() || interface.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked above; COM's rules make the rest the caller's.
        unsafe {
            *object = std::ptr::null_mut();
            if !outer.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let activator: INotificationActivationCallback = Activator.into();
            activator.query(interface, object).ok()
        }
    }

    fn LockServer(&self, _: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Offers the activator to Windows for as long as Kubecord runs, and says
/// how to start Kubecord for a click after that.
pub(super) fn serve(window: &impl IsA<gtk::Window>) -> bool {
    let known = |window: &gtk::Window| {
        let handle = super::handle_of(window).map_or(0, |handle| handle.0 as isize);
        WINDOW.store(handle, Ordering::Release);
    };
    known(window.as_ref());
    window.as_ref().connect_map(known);

    let (tell, told) = mpsc::channel();
    // Windows calls on its own threads as long as one like this one lives.
    let started = std::thread::Builder::new().name("kc-toasts".to_owned()).spawn(move || {
        // SAFETY: plain COM calls; the factory is kept by COM.
        let result = unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().and_then(|()| {
                let factory: IClassFactory = Factory.into();
                CoRegisterClassObject(&CLASS, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)
            })
        };
        let _ = tell.send(result.map(|_| ()));
        loop {
            std::thread::park();
        }
    });
    let result = started.is_ok().then(|| told.recv_timeout(Duration::from_secs(2)));
    if !matches!(result, Some(Ok(Ok(())))) {
        tracing::warn!(?result, "clicks on notifications may not bring the window up");
        return false;
    }
    if let Ok(program) = std::env::current_exe() {
        super::toasts::set_registry(
            &format!(r"Software\Classes\CLSID\{}\LocalServer32", class_id()),
            None,
            &format!("\"{}\"", program.display()),
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::CoCreateInstance;
    use windows::core::w;

    #[test]
    fn a_click_is_taken_once() {
        assert_eq!(parse("open-message 1:2:3"), Some(("open-message", "1:2:3")));
        assert_eq!(parse(""), None);
        let (mut last, now) = (None, Instant::now());
        assert!(!told_before(&mut last, "a 1", now));
        assert!(told_before(&mut last, "a 1", now + Duration::from_millis(50)));
        assert!(!told_before(&mut last, "a 2", now + Duration::from_millis(60)));
        assert!(!told_before(&mut last, "a 2", now + Duration::from_secs(5)));
    }

    #[test]
    fn the_registry_and_the_installer_know_the_class() {
        assert_eq!(class_id(), "{5E0B6C0D-7E1C-4C53-9B1F-4B1C0E7D2A91}");
        assert!(include_str!("../../../../../packaging/windows/installer.nsi").contains(&class_id()));
    }

    /// Calls the activator the way Windows does: through COM, by its class.
    #[test]
    fn windows_reaches_the_activator() {
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: as in `serve`, with a constant text.
            let result = unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok().and_then(|()| {
                    let factory: IClassFactory = Factory.into();
                    CoRegisterClassObject(&CLASS, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)?;
                    let activator: INotificationActivationCallback =
                        CoCreateInstance(&CLASS, None, CLSCTX_LOCAL_SERVER)?;
                    activator.Activate(w!("Kubecord"), w!("test-click 7"), &[], 0)
                })
            };
            let _ = tell.send(result);
        });
        told.recv_timeout(Duration::from_secs(20)).unwrap().unwrap();
        assert_eq!(LAST.lock().unwrap().as_ref().unwrap().0, "test-click 7");
    }
}
