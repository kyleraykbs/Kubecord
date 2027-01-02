//! Windows: Kubecord's own screen picker, toasts from the system, and a
//! named event that keeps it to one instance.

mod activation;
mod captcha;
mod crashes;
mod drawing;
mod files;
mod glass;
#[cfg(test)]
mod frames;
mod font;
mod instance;
#[cfg(test)]
mod old_bar;
mod picker;
mod screens;
mod stuck;
mod toasts;
mod web_capture;
mod webview;

use std::rc::Rc;

use gtk::gio;
use gtk::prelude::*;
use libadwaita as adw;

use crate::shell::AppState;

pub(crate) use captcha::show_captcha;
pub(crate) use crashes::record as record_crashes;
pub(crate) use drawing::{choose as choose_renderer, forget as try_card_again};
pub(crate) use files::{copied_files, copy_file, has_copied_files};
pub(crate) use font::set_font;
pub(crate) use glass::{set_glass, watch};
pub(crate) use stuck::watch as watch_slow_moments;
pub(crate) use instance::another_is_running;
pub(crate) use toasts::{Notification, notify, withdraw};
pub(crate) use web_capture::{
    Mouse, Page, Said, WebCapture, is_safe as capture_is_safe, went_well as capture_went_well,
};
pub(crate) use webview::{Events, Setup, WebWindow, installed as web_view_installed, missing as web_view_missing};

/// The window as Windows knows it, once it is up.
fn handle_of(window: &impl IsA<gtk::Window>) -> Option<::windows::Win32::Foundation::HWND> {
    unsafe extern "C" {
        fn gdk_win32_surface_get_handle(surface: *mut gtk::gdk::ffi::GdkSurface) -> *mut std::ffi::c_void;
    }
    let surface = window.as_ref().surface()?;
    // SAFETY: on Windows every surface is a GdkWin32Surface.
    let handle = unsafe { gdk_win32_surface_get_handle(surface.as_ptr()) };
    (!handle.is_null()).then_some(::windows::Win32::Foundation::HWND(handle))
}

/// Windows opens every new window on the main screen, and one that then fills
/// the screen fills that one: `window` is put over `main`, wherever that is.
pub(crate) fn opens_over(window: &impl IsA<gtk::Window>, main: &impl IsA<gtk::Window>) {
    let main = main.as_ref().downgrade();
    window.as_ref().connect_map(move |window| {
        if let Some(main) = main.upgrade().filter(|_| !window.is_fullscreen()) {
            put_over(window, &main);
        }
    });
}

/// Moves `window` to the middle of `main`, if it is on another screen.
fn put_over(window: &gtk::Window, main: &gtk::Window) {
    use ::windows::Win32::Foundation::RECT;
    use ::windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use ::windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos};
    let (Some(own), Some(main)) = (handle_of(window), handle_of(main)) else { return };
    // SAFETY: both windows are up, and the rest is ours.
    unsafe {
        let screen = MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST);
        if screen == MonitorFromWindow(own, MONITOR_DEFAULTTONEAREST) {
            return;
        }
        let mut area = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(screen, &mut area).as_bool() {
            return;
        }
        // Once more for a screen of another scale, where it has another size.
        for _ in 0..2 {
            let (mut size, mut over) = (RECT::default(), RECT::default());
            if GetWindowRect(own, &mut size).is_err() || GetWindowRect(main, &mut over).is_err() {
                return;
            }
            let x = middle((over.left, over.right), size.right - size.left, (area.rcWork.left, area.rcWork.right));
            let y = middle((over.top, over.bottom), size.bottom - size.top, (area.rcWork.top, area.rcWork.bottom));
            let _ = SetWindowPos(own, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// Where something `length` long starts to be in the middle of `over`, and
/// within `room`.
fn middle(over: (i32, i32), length: i32, room: (i32, i32)) -> i32 {
    (over.0 + (over.1 - over.0 - length) / 2).min(room.1 - length).max(room.0)
}

#[cfg(test)]
mod place_tests {
    #[test]
    fn a_window_opens_over_the_other_and_on_its_screen() {
        let screen = (1920, 3840);
        assert_eq!(super::middle((2000, 3000), 500, screen), 2250);
        assert_eq!(super::middle((1950, 2050), 500, screen), 1920, "not over the edge");
        assert_eq!(super::middle((3700, 3830), 500, screen), 3340);
        assert_eq!(super::middle((2000, 3000), 2500, screen), 1920, "too long: from the start");
    }
}

/// Windows draws no second title bar, so there is nothing to work around.
pub(crate) const HAS_BORDER_FIX: bool = false;

/// What the settings say about the see-through background.
pub(crate) const TRANSPARENCY_TEXT: &str = "Let what is behind the window show through its background, blurred like frosted glass. Windows shows a plain color in its place while Transparency Effects are off in its own settings, or to save the battery.";

pub(crate) fn set_server_side(_: &impl IsA<gtk::Window>, _: bool) {}

/// Pickers are Kubecord's own and belong to its window anyway.
pub(crate) async fn picker_parent(_: &adw::ApplicationWindow) -> Option<kc_media::portal::PickerParent> {
    None
}

/// GLib would start a D-Bus daemon to find another instance;
/// [`another_is_running`] does it instead.
pub(crate) const UNIQUE: gio::ApplicationFlags = gio::ApplicationFlags::NON_UNIQUE;

/// Runs `play` once sound and video are ready, or cannot be: now, usually.
/// The first start takes a while (see `kc_media::startup`).
pub(crate) fn when_media_ready(play: impl FnOnce() + 'static) {
    if !kc_media::startup::pending() {
        return play();
    }
    let mut play = Some(play);
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        if kc_media::startup::pending() {
            return gtk::glib::ControlFlow::Continue;
        }
        if let Some(play) = play.take() {
            play();
        }
        gtk::glib::ControlFlow::Break
    });
}

/// Sets up what needs the window.
pub(crate) fn install(app: &Rc<AppState>) {
    // A window that is busy for a few seconds stays as it is: Windows would
    // put one of its own over it, with an old title bar and "Not Responding".
    // SAFETY: takes nothing.
    unsafe { windows::Win32::UI::WindowsAndMessaging::DisableProcessWindowsGhosting() };
    picker::install(app);
    instance::present_when_asked(app);
    toasts::register(app);
    screens::watch(app);
    // When its first frame is drawn, not only asked for.
    app.window.connect_map(|window| {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let Some(clock) = window.frame_clock() else { return };
        clock.connect_after_paint(|_| {
            ONCE.call_once(|| {
                let after_ms = kc_media::startup::running_for().as_millis() as u64;
                tracing::info!(after_ms, media_pending = kc_media::startup::pending(), "the window is up");
            });
        });
    });
    kc_media::diagnose::log_computer();
    if std::env::var("KUBECORD_DEMO").is_ok_and(|demo| demo == "captcha") {
        gtk::glib::timeout_add_seconds_local_once(3, captcha::demo);
    }
}
