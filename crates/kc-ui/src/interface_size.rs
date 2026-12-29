//! Interface Size (Settings → Theming): everything Kubecord draws, bigger or
//! smaller than the system asks for.
//!
//! GTK has no such setting: CSS sizes, icons and pictures are in the
//! system's pixels, and only text can be scaled on its own. So each window's
//! contents are laid out in a space of another size and drawn through a
//! transform. GTK rasterizes text and icons after it, at their final size,
//! so they stay sharp, and turns the pointer's place back through it.
//! It multiplies the system's own scale, which it knows nothing about.
//!
//! Windows and popovers of every kind (menus, tooltips and pickers GTK opens
//! itself, too) have to follow, so it is put into GTK's two classes for
//! them, once, by [`install`]:
//! - `GtkWindow` measures and lays out its contents scaled;
//! - `GtkPopover` gets a [`Scaled`] layout inside its frame when it opens.
//!   Its frame, arrow and shadow are the system's size, as GTK places the
//!   popover by them.
//!
//! Tooltips only have text and get CSS. What a drag carries is wrapped by
//! [`scaled`].
//!
//! `window.width()` and `default_size()` stay in the system's pixels; use
//! [`inner_size`] to size something inside the window by them.

use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::sync::OnceLock;

use gtk::glib;
use gtk::glib::translate::*;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{ffi, gsk};
use libadwaita as adw;
use libadwaita::prelude::BinExt;

/// What Settings offers, in percent. 0 is Automatic: the system's size.
pub(crate) const CHOICES: [(u16, &str); 9] = [
    (0, "Automatic"),
    (75, "75 %"),
    (90, "90 %"),
    (100, "100 %"),
    (110, "110 %"),
    (125, "125 %"),
    (150, "150 %"),
    (175, "175 %"),
    (200, "200 %"),
];

/// Room kept for a taskbar or panel.
const PANEL: i32 = 48;

thread_local! {
    /// As set in Settings.
    static WANTED: Cell<f64> = const { Cell::new(1.0) };
    /// As used: less on a screen too small for it.
    static SCALE: Cell<f64> = const { Cell::new(1.0) };
    static MAIN: RefCell<Option<glib::WeakRef<adw::ApplicationWindow>>> = const { RefCell::new(None) };
    static TOOLTIP_CSS: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

/// How many of the system's pixels one of the interface's is.
pub(crate) fn scale() -> f64 {
    SCALE.get()
}

/// Device pixels to fetch or draw a picture at, for each of the
/// interface's.
pub(crate) fn picture_scale(widget: &impl IsA<gtk::Widget>) -> u32 {
    (f64::from(widget.scale_factor().max(1)) * scale()).ceil().max(1.0) as u32
}

/// A size in the system's pixels in the interface's.
pub(crate) fn inner_size((width, height): (i32, i32)) -> (i32, i32) {
    (inner(width, scale()), inner(height, scale()))
}

/// What fits in `size` of the system's pixels. Rounded up: the last pixel is
/// then partly outside, instead of a gap at the edge.
fn inner(size: i32, scale: f64) -> i32 {
    if size < 0 { size } else { (f64::from(size) / scale - 1e-6).ceil() as i32 }
}

/// The room `size` of the interface's pixels takes.
fn outer(size: i32, scale: f64) -> i32 {
    (f64::from(size) * scale - 1e-6).ceil() as i32
}

/// The room everything needs at once (servers, channels, a chat and its
/// members), in the interface's pixels: more where the system's text is
/// large.
fn smallest(text: f64) -> (i32, i32) {
    let (width, height) = (860, 440);
    let larger = larger(text);
    ((f64::from(width) * larger) as i32, (f64::from(height) * larger) as i32)
}

fn larger(text: f64) -> f64 {
    (text / 16.0).max(1.0)
}

/// How many times larger than usual the system's text is, at least 1: what
/// has a size of its own and text in it needs as much more room.
pub(crate) fn text_scale() -> f64 {
    larger(text_pixels())
}

/// The size of the system's text in pixels.
fn text_pixels() -> f64 {
    let Some(settings) = gtk::Settings::default() else { return 16.0 };
    let font = gtk::pango::FontDescription::from_string(&settings.gtk_font_name().unwrap_or_default());
    let size = f64::from(font.size()) / f64::from(gtk::pango::SCALE);
    if font.is_size_absolute() {
        return size;
    }
    let dpi = f64::from(settings.gtk_xft_dpi()) / 1024.0;
    size * if dpi > 0.0 { dpi } else { 96.0 } / 72.0
}

/// `wanted`, or the most at which the `smallest` window still fits `screen`:
/// anything bigger could put Settings out of reach.
fn fitting(wanted: f64, screen: Option<(i32, i32)>, (width, height): (i32, i32)) -> f64 {
    let Some((across, down)) = screen.filter(|(across, down)| *across > 0 && *down > PANEL) else {
        return wanted;
    };
    let most = (f64::from(across) / f64::from(width)).min(f64::from(down - PANEL) / f64::from(height));
    wanted.min(most.max(1.0))
}

/// Uses `percent` (0: the system's size) from now on.
pub(crate) fn apply(percent: u16) {
    WANTED.set(if percent == 0 { 1.0 } else { f64::from(percent.clamp(75, 200)) / 100.0 });
    refresh();
}

/// Follows the main window from screen to screen.
pub(crate) fn watch(window: &adw::ApplicationWindow) {
    MAIN.set(Some(window.downgrade()));
    window.connect_realize(|window| {
        let Some(surface) = window.surface() else { return };
        // Not in the middle of the layout that may have brought it about.
        surface.connect_enter_monitor(|_, _| {
            glib::idle_add_local_once(refresh);
        });
        surface.connect_scale_notify(|_| {
            glib::idle_add_local_once(refresh);
        });
    });
    refresh();
}

/// The screen the main window is on, or the first.
fn screen(window: Option<&adw::ApplicationWindow>) -> Option<(i32, i32)> {
    let display = gtk::gdk::Display::default()?;
    let area = window
        .and_then(|window| window.surface())
        .and_then(|surface| display.monitor_at_surface(&surface))
        .or_else(|| display.monitors().item(0).and_downcast())?
        .geometry();
    Some((area.width(), area.height()))
}

fn refresh() {
    if !gtk::is_initialized_main_thread() {
        return;
    }
    let main = MAIN.with_borrow(|main| main.as_ref().and_then(|main| main.upgrade()));
    let scale = fitting(WANTED.get(), screen(main.as_ref()), smallest(text_pixels()));
    let changed = SCALE.replace(scale) != scale;
    if let Some(main) = &main {
        let (width, height) = crate::window_size::SMALLEST;
        main.set_size_request(outer(width, scale), outer(height, scale));
    }
    if !changed {
        return;
    }
    for window in gtk::Window::list_toplevels() {
        window.queue_resize();
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    TOOLTIP_CSS.with_borrow_mut(|slot| {
        if let Some(old) = slot.take() {
            gtk::style_context_remove_provider_for_display(&display, &old);
        }
        if scale != 1.0 {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&format!(
                "tooltip {{ font-size: {scale}em; padding: {}px {}px; }}",
                (6.0 * scale).round(),
                (10.0 * scale).round()
            ));
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            *slot = Some(provider);
        }
    });
}

/// `child` at the interface's size, for a surface that is neither a window
/// nor a popover (what a drag carries).
pub(crate) fn scaled(child: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let bin = adw::Bin::new();
    bin.set_layout_manager(Some(Scaled::now()));
    bin.set_child(Some(child));
    bin.upcast()
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Scaled {
        pub(super) scale: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Scaled {
        const NAME: &'static str = "KcScaled";
        type Type = super::Scaled;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Scaled {}

    fn children(widget: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> {
        std::iter::successors(widget.first_child(), |child| child.next_sibling()).filter(|child| child.should_layout())
    }

    impl LayoutManagerImpl for Scaled {
        fn request_mode(&self, widget: &gtk::Widget) -> gtk::SizeRequestMode {
            children(widget).next().map_or(gtk::SizeRequestMode::ConstantSize, |child| child.request_mode())
        }

        fn measure(&self, widget: &gtk::Widget, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let scale = self.scale.get();
            let (minimum, natural) = children(widget).fold((0, 0), |most, child| {
                let (minimum, natural, ..) = child.measure(orientation, inner(for_size, scale));
                (most.0.max(minimum), most.1.max(natural))
            });
            (outer(minimum, scale), outer(natural, scale), -1, -1)
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, height: i32, _baseline: i32) {
            let scale = self.scale.get();
            for child in children(widget) {
                child.allocate(inner(width, scale), inner(height, scale), -1, transform(scale));
            }
        }
    }
}

glib::wrapper! {
    /// Lays a widget's child out in the interface's pixels.
    pub struct Scaled(ObjectSubclass<imp::Scaled>) @extends gtk::LayoutManager;
}

impl Scaled {
    fn now() -> Self {
        let this: Self = glib::Object::new();
        this.imp().scale.set(scale());
        this
    }
}

fn transform(scale: f64) -> Option<gsk::Transform> {
    (scale != 1.0).then(|| gsk::Transform::new().scale(scale as f32, scale as f32))
}

type Measure = unsafe extern "C" fn(
    *mut ffi::GtkWidget,
    ffi::GtkOrientation,
    c_int,
    *mut c_int,
    *mut c_int,
    *mut c_int,
    *mut c_int,
);
type SizeAllocate = unsafe extern "C" fn(*mut ffi::GtkWidget, c_int, c_int, c_int);
type Show = unsafe extern "C" fn(*mut ffi::GtkWidget);

/// GTK's own functions, called by ours.
static WINDOW: OnceLock<(Measure, SizeAllocate)> = OnceLock::new();
static POPOVER_SHOW: OnceLock<Show> = OnceLock::new();

/// Puts the size into GTK's windows and popovers. Once, before the first of
/// them is made: classes derived from these copy their functions.
pub(crate) fn install() {
    if WINDOW.get().is_some() {
        return;
    }
    // SAFETY: on GTK's thread, and the classes (never freed) are GtkWidget's.
    // Each function is put back where one of the same type was.
    unsafe {
        let class = |class: glib::Type| {
            &mut *(glib::gobject_ffi::g_type_class_ref(class.into_glib()) as *mut ffi::GtkWidgetClass)
        };
        let window = class(gtk::Window::static_type());
        let (Some(measure), Some(allocate)) = (window.measure, window.size_allocate) else { return };
        let _ = WINDOW.set((measure, allocate));
        window.measure = Some(window_measure);
        window.size_allocate = Some(window_allocate);
        let popover = class(gtk::Popover::static_type());
        if let Some(show) = popover.show {
            let _ = POPOVER_SHOW.set(show);
            popover.show = Some(popover_show);
        }
    }
}

unsafe extern "C" fn window_measure(
    widget: *mut ffi::GtkWidget,
    orientation: ffi::GtkOrientation,
    for_size: c_int,
    minimum: *mut c_int,
    natural: *mut c_int,
    minimum_baseline: *mut c_int,
    natural_baseline: *mut c_int,
) {
    let Some((measure, _)) = WINDOW.get() else { return };
    let scale = scale();
    // SAFETY: GTK's own arguments, handed on.
    unsafe {
        measure(widget, orientation, inner(for_size, scale), minimum, natural, minimum_baseline, natural_baseline);
        for size in [minimum, natural] {
            if let Some(size) = size.as_mut() {
                *size = outer(*size, scale);
            }
        }
    }
}

unsafe extern "C" fn window_allocate(widget: *mut ffi::GtkWidget, width: c_int, height: c_int, baseline: c_int) {
    let Some((_, allocate)) = WINDOW.get() else { return };
    let scale = scale();
    // SAFETY: as above.
    let window: gtk::Widget = unsafe {
        allocate(widget, inner(width, scale), inner(height, scale), baseline);
        from_glib_none(widget)
    };
    if scale == 1.0 {
        return;
    }
    // GTK has laid them out side by side in the interface's pixels; the same
    // again, scaled. Nothing inside is laid out twice, its size being the
    // same. Popovers and the like have surfaces of their own.
    let children = std::iter::successors(window.first_child(), |child| child.next_sibling());
    for child in children.filter(|child| child.should_layout()) {
        let mut place = gtk::gdk::ffi::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
        // SAFETY: a widget and a place to write to.
        unsafe { ffi::gtk_widget_get_allocation(child.to_glib_none().0, &mut place) };
        let at = gtk::graphene::Point::new(place.x as f32, place.y as f32);
        let transform = gsk::Transform::new().scale(scale as f32, scale as f32).translate(&at);
        child.allocate(place.width, place.height, -1, Some(transform));
    }
}

unsafe extern "C" fn popover_show(widget: *mut ffi::GtkWidget) {
    // SAFETY: as above.
    let popover: gtk::Widget = unsafe { from_glib_none(widget) };
    let inside = std::iter::successors(popover.first_child(), |child| child.next_sibling())
        .find(|child| child.type_().name() == "GtkPopoverContent");
    if let Some(inside) = inside {
        let layout = inside.layout_manager().and_downcast::<Scaled>();
        let known = layout.as_ref().map_or(1.0, |layout| layout.imp().scale.get());
        if known != scale() {
            match layout {
                Some(layout) => {
                    layout.imp().scale.set(scale());
                    layout.layout_changed();
                }
                None => inside.set_layout_manager(Some(Scaled::now())),
            }
        }
    }
    if let Some(popover) = popover.downcast_ref::<gtk::Popover>() {
        crate::leaks::popover_shown(popover);
    }
    if let Some(show) = POPOVER_SHOW.get() {
        // SAFETY: as above.
        unsafe { show(widget) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libadwaita::prelude::AdwWindowExt;

    #[test]
    fn sizes_go_there_and_back() {
        for (percent, _) in CHOICES.into_iter().skip(1) {
            let scale = f64::from(percent) / 100.0;
            for size in 0..2000 {
                // What a widget needs always fits in the room asked for it,
                // with no gap left at the edge.
                assert!(inner(outer(size, scale), scale) >= size);
                assert!(f64::from(inner(size, scale)) * scale >= f64::from(size) - 0.01);
            }
        }
        assert_eq!(inner(-1, 1.5), -1);
    }

    #[test]
    fn a_small_screen_holds_it_back() {
        let small = smallest(14.7);
        assert_eq!(fitting(2.0, Some((2560, 1440)), small), 2.0);
        assert_eq!(fitting(1.5, None, small), 1.5);
        let held = fitting(2.0, Some((1280, 720)), small);
        assert!(held > 1.4 && held < 1.55, "{held}");
        // Large text needs a larger window.
        assert!(fitting(2.0, Some((1280, 720)), smallest(21.0)) < held);
        // Never less than the system's size, nor more than asked for.
        assert_eq!(fitting(1.25, Some((700, 400)), small), 1.0);
        assert_eq!(fitting(0.75, Some((700, 400)), small), 0.75);
    }

    /// Waits until `done`, however long a slow computer takes.
    fn wait(done: impl Fn() -> bool) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while !done() && std::time::Instant::now() < end {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        done()
    }

    /// Where `widget` is in its window, in the system's pixels.
    fn bounds(widget: &impl IsA<gtk::Widget>) -> (f32, f32) {
        let native = widget.native().expect("shown");
        let bounds = widget.compute_bounds(&native).expect("in the window");
        (bounds.width(), bounds.height())
    }

    #[gtk::test]
    fn windows_and_popovers_follow_while_open() {
        if !gtk::is_initialized() || std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return;
        }
        install();
        apply(0);
        let spot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spot.set_size_request(100, 40);
        spot.set_halign(gtk::Align::Start);
        spot.set_valign(gtk::Align::Start);
        let window = adw::Window::new();
        window.set_default_size(600, 400);
        window.set_content(Some(&spot));
        window.present();
        assert!(wait(|| spot.is_mapped() && spot.width() == 100));
        assert_eq!(bounds(&spot), (100.0, 40.0));

        apply(150);
        assert!(wait(|| bounds(&spot) == (150.0, 60.0)), "{:?}", bounds(&spot));
        // The window did not change, only what is in it.
        assert_eq!((window.width(), spot.width()), (600, 100));

        let inside = gtk::Box::new(gtk::Orientation::Vertical, 0);
        inside.set_size_request(80, 20);
        let popover = gtk::Popover::new();
        popover.set_child(Some(&inside));
        popover.set_parent(&spot);
        popover.popup();
        assert!(wait(|| inside.is_mapped() && inside.width() > 0));
        assert_eq!(bounds(&inside), (120.0, 30.0));
        // The same popover again, at another size.
        popover.popdown();
        assert!(wait(|| !inside.is_mapped()));
        apply(125);
        popover.popup();
        assert!(wait(|| inside.is_mapped() && bounds(&inside) == (100.0, 25.0)), "{:?}", bounds(&inside));
        popover.popdown();
        popover.unparent();

        apply(0);
        assert!(wait(|| bounds(&spot) == (100.0, 40.0)), "{:?}", bounds(&spot));
        window.destroy();
    }
}
