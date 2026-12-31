//! macOS: GTK's own window frame, and GLib's single instance.

use std::rc::Rc;

mod captcha;
mod fonts;
mod notices;

pub(crate) use captcha::show_captcha;
pub(crate) use fonts::add_font_file;
pub(crate) use notices::{Notification, notify, withdraw};

use gtk::gio;
use gtk::prelude::*;
use libadwaita as adw;

use crate::shell::AppState;

/// Whether the border fix (see `decorations`) means anything here.
pub(crate) const HAS_BORDER_FIX: bool = false;

pub(crate) fn set_server_side(_: &impl IsA<gtk::Window>, _: bool) {}

pub(crate) fn watch(window: &impl IsA<gtk::Window>) {
    keep_buttons(window);
}

/// The Mac's own buttons go to the middle of a bar as high as GTK told it.
/// After the full screen it forgets that, and they are half out of the window
/// until the bar changes its height: it is told again.
fn keep_buttons(window: &impl IsA<gtk::Window>) {
    window.as_ref().connect_fullscreened_notify(|window| {
        let window = window.clone();
        gtk::glib::spawn_future_local(async move {
            crate::platform::screen_changed(&window).await;
            place_buttons(&window);
            // Once more when all is drawn: macOS lays its bar out on its own time.
            gtk::glib::timeout_future(std::time::Duration::from_millis(250)).await;
            place_buttons(&window);
        });
    });
}

/// Where GTK keeps room for the Mac's buttons in `window`: from the top, and how high.
fn room_for_buttons(window: &gtk::Window) -> Option<(f64, f64)> {
    let room = crate::rail::descendants(window.upcast_ref())
        .into_iter()
        .find(|widget| widget.type_().name() == "GtkWindowButtonsQuartz" && widget.is_mapped())?;
    let bounds = room.compute_bounds(window)?;
    Some((f64::from(bounds.y()), f64::from(bounds.height())))
}

fn place_buttons(window: &gtk::Window) {
    use objc2::runtime::AnyObject;
    use objc2::{msg_send, sel};
    if window.is_fullscreen() || changes_screen(window) {
        return;
    }
    let (Some(own), Some((top, high))) = (native(window), room_for_buttons(window)) else { return };
    let height = top * 2.0 + high;
    // SAFETY: see `native`. The height is what GTK sets as well.
    unsafe {
        let own = own.as_ptr();
        let can: bool = msg_send![own, respondsToSelector: sel!(setTitlebarHeight:)];
        if !can {
            return;
        }
        // The same height again would change nothing.
        let () = msg_send![own, setTitlebarHeight: height + 1.0];
        let () = msg_send![own, setTitlebarHeight: height];
        let view: *mut AnyObject = msg_send![own, contentView];
        if !view.is_null() {
            let () = msg_send![view, setNeedsLayout: true];
        }
    }
}


/// What the settings say about the see-through background.
pub(crate) const TRANSPARENCY_TEXT: &str = "Let the desktop behind the window show through its background.";

/// Blurring what is behind a window is the compositor's own choice here.
pub(crate) fn set_glass(_: bool) {}

/// How the portals are told which window a picker belongs to.
pub(crate) async fn picker_parent(_: &adw::ApplicationWindow) -> Option<kc_media::portal::PickerParent> {
    None
}

/// Uses the Mac's font at a size that goes with the rest: GTK takes
/// 12 pixels of it, and everything here (icons, avatars, emoji in the message
/// box) is laid out around text of about 15, as on the other systems.
pub(crate) fn set_font() {
    const LARGER: f64 = 14.67 / 12.0;
    let Some(settings) = gtk::Settings::default() else { return };
    let before = settings.gtk_font_name().unwrap_or_default();
    let mut font = gtk::pango::FontDescription::from_string(&before);
    if font.size() <= 0 {
        return;
    }
    let size = (f64::from(font.size()) * LARGER).round();
    if font.is_size_absolute() {
        font.set_absolute_size(size);
    } else {
        font.set_size(size as i32);
    }
    let name = font.to_str();
    tracing::info!(%before, %name, dpi = settings.gtk_xft_dpi() / 1024, "font");
    settings.set_gtk_font_name(Some(&name));
}

/// GLib makes sure there is only one Kubecord.
pub(crate) const UNIQUE: gio::ApplicationFlags = gio::ApplicationFlags::empty();

/// Nothing to do: see [`UNIQUE`].
pub(crate) fn another_is_running() -> bool {
    false
}

/// Runs `play`: sound and video are ready from the start.
pub(crate) fn when_media_ready(play: impl FnOnce() + 'static) {
    play();
}

/// GTK reads copied files here (as `GdkFileList`); on Windows it does not.
pub(crate) fn has_copied_files() -> bool {
    false
}

pub(crate) fn copied_files() -> Vec<std::path::PathBuf> {
    Vec::new()
}

/// Puts the file itself on the clipboard.
pub(crate) fn copy_file(window: &impl IsA<gtk::Widget>, path: &std::path::Path) -> std::io::Result<()> {
    let files = gtk::gdk::FileList::from_array(&[gio::File::for_path(path)]);
    window
        .clipboard()
        .set_content(Some(&gtk::gdk::ContentProvider::for_value(&files.to_value())))
        .map_err(std::io::Error::other)
}

/// The window of macOS behind `window`, once it is realized.
fn native(window: &impl IsA<gtk::Window>) -> Option<std::ptr::NonNull<objc2::runtime::AnyObject>> {
    unsafe extern "C" {
        fn gdk_macos_surface_get_native_window(surface: *mut std::ffi::c_void) -> *mut objc2::runtime::AnyObject;
    }
    let surface = window.as_ref().surface()?;
    // SAFETY: a window's surface here is a `GdkMacosSurface`, whose NSWindow
    // lives as long as it. All that is done with it is on the main thread,
    // where GTK is.
    std::ptr::NonNull::new(unsafe { gdk_macos_surface_get_native_window(surface.as_ptr().cast()) })
}

/// Whether `window` is on its way into or out of the full screen, which takes
/// the Mac a second: it can be neither closed nor turned back before the end.
pub(crate) fn changes_screen(window: &impl IsA<gtk::Window>) -> bool {
    // SAFETY: see `native`; the method is `GdkMacosWindow`'s.
    native(window).is_some_and(|own| unsafe { objc2::msg_send![own.as_ptr(), inFullscreenTransition] })
}

/// With `main` in the full screen macOS would open `window` in a full screen
/// of its own, without a button to close it: it opens over `main` instead.
pub(crate) fn opens_over(window: &impl IsA<gtk::Window>, main: &impl IsA<gtk::Window>) {
    keep_buttons(window);
    let main = main.as_ref().downgrade();
    window.as_ref().connect_realize(move |window| {
        const FULL_SCREEN_AUXILIARY: usize = 1 << 8;
        if main.upgrade().is_some_and(|main| main.is_fullscreen())
            && let Some(own) = native(window)
        {
            // SAFETY: see `native`.
            let () = unsafe { objc2::msg_send![own.as_ptr(), setCollectionBehavior: FULL_SCREEN_AUXILIARY] };
        }
    });
}

/// Before `window` fills the screen: one that opened over another could not.
pub(crate) fn may_fill_screen(window: &impl IsA<gtk::Window>) {
    const FULL_SCREEN_PRIMARY: usize = 1 << 7;
    if let Some(own) = native(window) {
        // SAFETY: see `native`.
        let () = unsafe { objc2::msg_send![own.as_ptr(), setCollectionBehavior: FULL_SCREEN_PRIMARY] };
    }
}

/// Whether `window` has the Mac's own close button where it should be, and it can be clicked;
/// and how all three are, for the tests.
pub(crate) fn close_button(window: &impl IsA<gtk::Window>) -> Option<(bool, String)> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSRect;
    let own = native(window)?.as_ptr();
    // SAFETY: see `native`.
    unsafe {
        let mask: usize = msg_send![own, styleMask];
        let mut says = format!("style {mask:#x}");
        let mut closes = false;
        for (at, name) in ["close", "minimize", "zoom"].into_iter().enumerate() {
            let button: *mut AnyObject = msg_send![own, standardWindowButton: at];
            if button.is_null() {
                says += &format!(", no {name}");
                continue;
            }
            let hidden: bool = msg_send![button, isHiddenOrHasHiddenAncestor];
            let enabled: bool = msg_send![button, isEnabled];
            let frame: NSRect = msg_send![button, frame];
            says += &format!(", {name} hidden {hidden} enabled {enabled} at {:.0},{:.0}", frame.origin.x, frame.origin.y);
            if at > 0 {
                continue;
            }
            // From the bottom left of the window.
            let holder: *mut AnyObject = msg_send![button, superview];
            let there: NSRect = msg_send![holder, convertRect: frame, toView: std::ptr::null_mut::<AnyObject>()];
            let whole: NSRect = msg_send![own, frame];
            let top = whole.size.height - there.origin.y - there.size.height;
            let middle = room_for_buttons(window.as_ref()).map(|(from, high)| from + high / 2.0);
            let off = middle.map(|middle| top + there.size.height / 2.0 - middle);
            says += &format!(", {top:.0} from the top, {off:?} below the middle of the bar");
            closes = !hidden && enabled && top >= 2.0 && off.is_some_and(|off| off.abs() <= 3.0);
        }
        Some((closes, says))
    }
}

pub(crate) fn install(app: &Rc<AppState>) {
    stay_awake();
    notices::listen(app);
}

/// Before the first window. After a crash macOS asks whether to open the
/// windows again, and nothing works until that is answered; Kubecord finds its
/// own way back.
pub(crate) fn before_start() {
    use objc2_foundation::{NSUserDefaults, ns_string};
    NSUserDefaults::standardUserDefaults().setBool_forKey(true, ns_string!("ApplePersistenceIgnoreState"));
    fonts::make_known();
}

/// Keeps macOS from slowing Kubecord to one turn a second while its window is
/// not in front (App Nap): messages, calls and notifications go on then. The
/// computer may still go to sleep.
fn stay_awake() {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
    let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        &NSString::from_str("Messages and calls arrive at any time"),
    );
    // It ends when this is dropped: never.
    std::mem::forget(activity);
}
