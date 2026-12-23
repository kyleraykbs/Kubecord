//! Frosted glass: while the background is see-through, Windows shows what is
//! behind the window blurred. Windows 11 (22H2 on) has a backdrop for this,
//! drawn under everything the window leaves clear; Windows 10 only a blur
//! that Microsoft never documented, and where that is missing too the
//! desktop simply shows through.
//!
//! The backdrop fills the whole window, so there must be no clear margin
//! around it: GTK's own shadow goes (`kc-glass`, see
//! `nix/windows/gtk/glass-to-the-edge.patch`) and Windows draws one.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    DWMWCP_ROUND, DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, MSG, WM_DWMCOMPOSITIONCHANGED, WM_NCACTIVATE};
use windows::core::{BOOL, s, w};

/// On the window while Windows draws glass behind it.
const CLASS: &str = "kc-glass";

/// What is behind the window now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Behind {
    /// Windows 11's acrylic.
    Backdrop,
    /// Windows 10's blur.
    Blur,
    /// The desktop as it is.
    Clear,
}

thread_local! {
    static WANTED: Cell<bool> = const { Cell::new(false) };
    static WINDOW: RefCell<glib::WeakRef<gtk::Window>> = RefCell::new(glib::WeakRef::new());
    /// What [`apply`] did last, and to which window.
    static SHOWN: Cell<Option<(isize, Behind)>> = const { Cell::new(None) };
}

/// Turns the glass on or off, now or once the window is there.
pub(crate) fn set_glass(on: bool) {
    if WANTED.replace(on) != on {
        apply();
    }
}

/// Puts the glass behind `window` whenever it is wanted.
pub(crate) fn watch(window: &impl IsA<gtk::Window>) {
    let window = window.as_ref();
    WINDOW.with_borrow(|known| known.set(Some(window)));
    window.connect_realize(|_| apply());
    // GTK sets the window's styles when it is shown.
    window.connect_map(|_| apply());
    adw::StyleManager::default().connect_dark_notify(|_| apply());
    add_filter(&gtk::prelude::WidgetExt::display(window));
}

fn apply() {
    let Some(window) = WINDOW.with_borrow(|window| window.upgrade()) else { return };
    let Some(handle) = super::handle_of(&window) else { return };
    let key = handle.0 as isize;
    let before = SHOWN.get().filter(|(of, _)| *of == key).map(|(_, behind)| behind);
    if !WANTED.get() {
        if let Some(behind) = before {
            remove(handle, behind);
            SHOWN.set(None);
            fill(&window, false);
            tracing::info!("window glass off");
        }
        return;
    }
    // Acrylic comes in a dark and a light tint.
    let dark = BOOL::from(adw::StyleManager::default().is_dark());
    let _ = attribute(handle, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark);
    let behind = add(handle);
    SHOWN.set(Some((key, behind)));
    fill(&window, behind != Behind::Clear);
    if before != Some(behind) {
        tracing::info!(?behind, alpha_bits = alpha_bits(handle), "window glass on");
    }
}

/// How finely OpenGL can say how clear the window is: with none it shows
/// black. `None` where the processor draws, which always can.
fn alpha_bits(handle: HWND) -> Option<u8> {
    use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
    use windows::Win32::Graphics::OpenGL::{DescribePixelFormat, GetPixelFormat, PIXELFORMATDESCRIPTOR};
    let mut format = PIXELFORMATDESCRIPTOR::default();
    // SAFETY: the window is there, and the size is that of `format`.
    unsafe {
        let context = GetDC(Some(handle));
        let number = GetPixelFormat(context);
        let known = number > 0
            && DescribePixelFormat(context, number, size_of_val(&format) as u32, Some(&mut format)) > 0;
        ReleaseDC(Some(handle), context);
        known.then_some(format.cAlphaBits)
    }
}

/// Whether the window's content goes to its very edge.
fn fill(window: &gtk::Window, on: bool) {
    if window.has_css_class(CLASS) == on {
        return;
    }
    if on {
        window.add_css_class(CLASS);
    } else {
        window.remove_css_class(CLASS);
    }
    window.queue_resize();
}

fn add(handle: HWND) -> Behind {
    if attribute(handle, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_TRANSIENTWINDOW).is_ok() {
        // The backdrop is drawn where the frame is: everywhere, with -1.
        extend_frame(handle, -1);
        let _ = attribute(handle, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND);
        let _ = attribute(handle, DWMWA_BORDER_COLOR, &DWMWA_COLOR_DEFAULT);
        Behind::Backdrop
    } else if accent(handle, ACCENT_ENABLE_BLURBEHIND) {
        // No frame here: Windows 10 fills that with a solid colour.
        Behind::Blur
    } else {
        Behind::Clear
    }
}

fn remove(handle: HWND, behind: Behind) {
    match behind {
        Behind::Backdrop => {
            let _ = attribute(handle, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_NONE);
            extend_frame(handle, 0);
            // Border, corners and shadow are GTK's again.
            let _ = attribute(handle, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_DONOTROUND);
            let _ = attribute(handle, DWMWA_BORDER_COLOR, &DWMWA_COLOR_NONE);
        }
        Behind::Blur => {
            accent(handle, ACCENT_DISABLED);
        }
        Behind::Clear => {}
    }
}

fn attribute<T>(handle: HWND, which: DWMWINDOWATTRIBUTE, value: &T) -> windows::core::Result<()> {
    // SAFETY: the pointer and size are those of `value`.
    unsafe { DwmSetWindowAttribute(handle, which, std::ptr::from_ref(value).cast(), size_of::<T>() as u32) }
}

fn extend_frame(handle: HWND, by: i32) {
    let margins = MARGINS { cxLeftWidth: by, cxRightWidth: by, cyTopHeight: by, cyBottomHeight: by };
    // SAFETY: `margins` outlives the call.
    if let Err(error) = unsafe { DwmExtendFrameIntoClientArea(handle, &margins) } {
        tracing::warn!(%error, "could not extend the window's frame");
    }
}

const ACCENT_DISABLED: u32 = 0;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    color: u32,
    animation: u32,
}

#[repr(C)]
struct CompositionAttribute {
    which: u32,
    data: *mut c_void,
    size: usize,
}

/// `SetWindowCompositionAttribute`, which is in no header.
fn accent(handle: HWND, state: u32) -> bool {
    const WCA_ACCENT_POLICY: u32 = 19;
    type Set = unsafe extern "system" fn(HWND, *mut CompositionAttribute) -> BOOL;
    // SAFETY: user32 stays loaded; the function has had this form since
    // Windows 7, and gets pointers that outlive the call.
    unsafe {
        let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else { return false };
        let Some(set) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else { return false };
        let set: Set = std::mem::transmute(set);
        let mut policy = AccentPolicy { state, flags: 0, color: 0, animation: 0 };
        let mut wanted = CompositionAttribute {
            which: WCA_ACCENT_POLICY,
            data: (&raw mut policy).cast(),
            size: size_of::<AccentPolicy>(),
        };
        set(handle, &mut wanted).as_bool()
    }
}

/// Sees the window's messages before GTK does.
fn add_filter(display: &gtk::gdk::Display) {
    type Filter =
        unsafe extern "C" fn(*mut gtk::gdk::ffi::GdkDisplay, *mut MSG, *mut i32, glib::ffi::gpointer) -> i32;
    unsafe extern "C" {
        fn gdk_win32_display_add_filter(
            display: *mut gtk::gdk::ffi::GdkDisplay,
            filter: Filter,
            data: glib::ffi::gpointer,
        );
    }
    thread_local! {
        static ADDED: Cell<bool> = const { Cell::new(false) };
    }
    if !ADDED.replace(true) {
        // SAFETY: on Windows every display is a GdkWin32Display; the filter
        // needs no data and is never removed.
        unsafe { gdk_win32_display_add_filter(display.as_ptr(), filter, std::ptr::null_mut()) };
    }
}

unsafe extern "C" fn filter(
    _: *mut gtk::gdk::ffi::GdkDisplay,
    message: *mut MSG,
    result: *mut i32,
    _: glib::ffi::gpointer,
) -> i32 {
    const CONTINUE: i32 = 0;
    const REMOVE: i32 = 1;
    // SAFETY: GTK passes a message and room for its result.
    let message = unsafe { &*message };
    let Some((key, Behind::Backdrop)) = SHOWN.get() else { return CONTINUE };
    if message.hwnd.0 as isize != key {
        return CONTINUE;
    }
    match message.message {
        // Behind a window that is not active, Windows makes acrylic a plain
        // colour. So its frame, which is all this message is about, never
        // hears of it. (-1: there is no frame to repaint.)
        WM_NCACTIVATE => {
            // SAFETY: the window is GTK's, and this its own thread.
            unsafe { *result = DefWindowProcW(message.hwnd, WM_NCACTIVATE, WPARAM(1), LPARAM(-1)).0 as i32 };
            REMOVE
        }
        // Windows' compositor started again, and forgot the frame.
        WM_DWMCOMPOSITIONCHANGED => {
            glib::idle_add_local_once(apply);
            CONTINUE
        }
        _ => CONTINUE,
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, SendMessageW, WM_ACTIVATE};

    use super::*;

    fn run(milliseconds: u64) {
        let done = std::rc::Rc::new(Cell::new(false));
        let flag = done.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(milliseconds), move || flag.set(true));
        while !done.get() {
            glib::MainContext::default().iteration(true);
        }
    }

    /// The clear margin left and right of the content, in the window's units.
    fn margin(window: &gtk::Window) -> f64 {
        let mut area = RECT::default();
        // SAFETY: the window is shown.
        unsafe { GetClientRect(super::super::handle_of(window).unwrap(), &mut area).unwrap() };
        f64::from(area.right) / window.surface().unwrap().scale() - f64::from(window.width())
    }

    #[gtk::test]
    fn glass_reaches_the_edge_and_goes_again() {
        adw::init().unwrap();
        crate::style::install();
        let window = adw::ApplicationWindow::builder().default_width(400).default_height(300).build();
        watch(&window);
        window.present();
        run(500);
        let window: gtk::Window = window.upcast();
        let (width, height) = (window.width(), window.height());
        let shadow = margin(&window);
        assert!(shadow >= 24.0, "GTK's own shadow: {shadow}");

        set_glass(true);
        run(500);
        assert!(window.has_css_class(CLASS), "{:?}", SHOWN.get());
        assert!(margin(&window).abs() < 1.0, "a clear margin of {}", margin(&window));
        // The window stays where it is; its content takes the shadow's place.
        assert_eq!(f64::from(window.width() - width), shadow);

        // Losing the focus reaches GTK, but not the frame.
        let handle = super::super::handle_of(&window).unwrap();
        // SAFETY: as Windows sends them.
        let let_go = unsafe {
            SendMessageW(handle, WM_ACTIVATE, Some(WPARAM(0)), Some(LPARAM(0)));
            SendMessageW(handle, WM_NCACTIVATE, Some(WPARAM(0)), Some(LPARAM(0)))
        };
        assert_eq!(let_go.0, 1);

        set_glass(false);
        run(500);
        assert!(!window.has_css_class(CLASS) && SHOWN.get().is_none());
        assert_eq!(margin(&window), shadow);
        assert_eq!((window.width(), window.height()), (width, height));
        window.destroy();

        // On from the start, as with a saved setting.
        set_glass(true);
        let window = adw::ApplicationWindow::builder().default_width(400).default_height(300).build();
        watch(&window);
        window.present();
        run(500);
        assert_eq!((window.width(), window.height()), (400, 300));
        assert!(margin(window.upcast_ref()).abs() < 1.0);
        let alpha = alpha_bits(super::super::handle_of(&window).unwrap());
        println!("{} with {:?}, alpha {alpha:?}", window.renderer().unwrap().type_().name(), SHOWN.get());
        assert_ne!(alpha, Some(0));
        window.destroy();
        set_glass(false);
    }
}
