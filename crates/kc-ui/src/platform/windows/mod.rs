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
