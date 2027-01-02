//! Windows' old title bar, which must never show over ours. To keep Windows
//! from drawing it, GTK makes the window invisible for a moment, by its style;
//! every such change is a WM_STYLECHANGED. Once these went round in circles
//! whenever the window lost the focus, and the bar flashed: see
//! `nix/windows/gtk/no-bar-when-unfocused.patch`.

use std::cell::Cell;

use adw::prelude::*;
use gtk::glib;
use gtk::glib::translate::ToGlibPtr;
use libadwaita as adw;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongPtrW, MSG, SendMessageW, WA_INACTIVE, WM_ACTIVATE, WM_ACTIVATEAPP, WM_NCACTIVATE,
    WM_STYLECHANGED, WS_VISIBLE,
};

thread_local! {
    static CHANGES: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "C" fn count(
    _: *mut gtk::gdk::ffi::GdkDisplay,
    message: *mut MSG,
    _: *mut i32,
    _: glib::ffi::gpointer,
) -> i32 {
    // SAFETY: GTK passes a message.
    if unsafe { (*message).message } == WM_STYLECHANGED {
        CHANGES.set(CHANGES.get() + 1);
    }
    0
}

unsafe extern "C" {
    fn gdk_win32_display_add_filter(
        display: *mut gtk::gdk::ffi::GdkDisplay,
        filter: unsafe extern "C" fn(*mut gtk::gdk::ffi::GdkDisplay, *mut MSG, *mut i32, glib::ffi::gpointer) -> i32,
        data: glib::ffi::gpointer,
    );
}

#[gtk::test]
fn losing_the_focus_does_not_touch_the_style() {
    adw::init().unwrap();
    let window = adw::ApplicationWindow::builder().default_width(400).default_height(300).build();
    window.present();
    let until = std::time::Instant::now() + std::time::Duration::from_millis(500);
    while std::time::Instant::now() < until {
        glib::MainContext::default().iteration(false);
    }
    let handle = super::handle_of(window.upcast_ref::<gtk::Window>()).unwrap();
    let display = gtk::prelude::WidgetExt::display(&window);
    // SAFETY: on Windows every display is a GdkWin32Display; the filter needs
    // no data.
    unsafe { gdk_win32_display_add_filter(display.to_glib_none().0, count, std::ptr::null_mut()) };
    let changes = |what: &dyn Fn()| {
        CHANGES.set(0);
        what();
        // SAFETY: the window is shown.
        assert!(unsafe { GetWindowLongPtrW(handle, GWL_STYLE) } as u32 & WS_VISIBLE.0 != 0, "visible again");
        CHANGES.get()
    };
    for active in [false, true] {
        let times = changes(&|| {
            // SAFETY: as Windows sends them.
            unsafe {
                let on = WPARAM(usize::from(active));
                let proceed = SendMessageW(handle, WM_NCACTIVATE, Some(on), Some(LPARAM(0)));
                assert_eq!(proceed.0, 1);
                if !active {
                    SendMessageW(handle, WM_ACTIVATE, Some(WPARAM(WA_INACTIVE as usize)), Some(LPARAM(0)));
                }
                SendMessageW(handle, WM_ACTIVATEAPP, Some(on), Some(LPARAM(0)));
            }
        });
        println!("active {active}: the style changed {times} times");
        assert_eq!(times, 0);
    }
    // A new title: gone and back, once each.
    let times = changes(&|| window.set_title(Some("another title")));
    println!("a new title: the style changed {times} times");
    assert!(times <= 2, "{times}");
    window.destroy();
}
