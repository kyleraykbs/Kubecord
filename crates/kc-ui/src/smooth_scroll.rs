//! Smooth scrolling (Settings → Theming → Motion): a mouse wheel's steps
//! glide instead of jumping. Touchpads, which already scroll smoothly, are
//! left alone, and it stays off while interface motion is off (the
//! Animations setting, or the system asking for none).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use libadwaita as adw;
use libadwaita::prelude::AnimationExt;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(true) };
}

/// How long a step's glide takes.
const GLIDE_MS: u32 = 200;

/// Turns smooth scrolling on or off (from the setting).
pub(crate) fn set(on: bool) {
    ON.set(on);
}

fn wanted() -> bool {
    ON.get() && gtk::Settings::default().is_some_and(|settings| settings.is_gtk_enable_animations())
}

/// The glide in progress: its animation, where it is headed, and the value
/// it last set (anything else moving the view stops it).
#[derive(Default)]
struct Glide {
    animation: Option<adw::TimedAnimation>,
    target: f64,
    last: Rc<Cell<f64>>,
}

/// A view and its glide.
type ViewGlide = (glib::WeakRef<gtk::ScrolledWindow>, Rc<RefCell<Glide>>);

thread_local! {
    /// Each view's glide.
    static GLIDES: RefCell<Vec<ViewGlide>> = RefCell::default();
}

fn glide_of(scroll: &gtk::ScrolledWindow) -> Rc<RefCell<Glide>> {
    GLIDES.with_borrow_mut(|glides| {
        glides.retain(|(view, _)| view.upgrade().is_some());
        if let Some((_, glide)) = glides.iter().find(|(view, _)| view.upgrade().as_ref() == Some(scroll)) {
            return glide.clone();
        }
        let glide: Rc<RefCell<Glide>> = Rc::default();
        glides.push((scroll.downgrade(), glide.clone()));
        glide
    })
}

/// Makes `scroll`'s vertical wheel scrolling glide.
pub(crate) fn attach(scroll: &gtk::ScrolledWindow) {
    let controller = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    // Ahead of the scrolled window's own handling of the wheel.
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = scroll.downgrade();
    controller.connect_scroll(move |controller, _, dy| {
        let Some(scroll) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        // Touchpads and other smooth devices, Ctrl (zoom elsewhere), or the
        // setting off: GTK's own scrolling.
        let wheel = controller.unit() == gdk::ScrollUnit::Wheel;
        let ctrl = controller.current_event_state().contains(gdk::ModifierType::CONTROL_MASK);
        if !wanted() || !wheel || ctrl || dy == 0.0 || !glide_by(&scroll, dy) {
            return glib::Propagation::Proceed;
        }
        glib::Propagation::Stop
    });
    scroll.add_controller(controller);
}

/// Glides `scroll` by `steps` wheel steps (negative: up), on from where a
/// glide already running is headed. False when there is nothing to scroll.
pub(crate) fn glide_by(scroll: &gtk::ScrolledWindow, steps: f64) -> bool {
    let adjustment = scroll.vadjustment();
    let top = adjustment.lower();
    let bottom = (adjustment.upper() - adjustment.page_size()).max(top);
    if bottom <= top {
        return false;
    }
    // GTK's own wheel step for this view's height.
    let step = adjustment.page_size().powf(2.0 / 3.0);
    let glide = glide_of(scroll);
    let mut glide = glide.borrow_mut();
    let running = glide
        .animation
        .as_ref()
        .is_some_and(|animation| animation.state() == adw::AnimationState::Playing)
        && (adjustment.value() - glide.last.get()).abs() < 1.0;
    let from = adjustment.value();
    let base = if running { glide.target } else { from };
    let target = (base + steps * step).clamp(top, bottom);
    if let Some(animation) = glide.animation.take() {
        animation.pause();
    }
    let last = Rc::new(Cell::new(from));
    let weak_adjustment = adjustment.downgrade();
    let set_last = last.clone();
    let stopped = Rc::new(Cell::new(false));
    let callback = adw::CallbackAnimationTarget::new(move |value| {
        let Some(adjustment) = weak_adjustment.upgrade() else { return };
        if stopped.get() {
            return;
        }
        // Something else moved the view (older messages going in above, a
        // jump to a message): stop gliding rather than fight it.
        if (adjustment.value() - set_last.get()).abs() > 1.0 {
            stopped.set(true);
            return;
        }
        adjustment.set_value(value);
        set_last.set(adjustment.value());
    });
    let animation = adw::TimedAnimation::new(scroll, from, target, GLIDE_MS, callback);
    animation.set_easing(adw::Easing::EaseOutCubic);
    animation.play();
    *glide = Glide { animation: Some(animation), target, last };
    true
}
