//! Middle-click scrolling, as in browsers and Discord's own client: a
//! middle click in a scrolling area leaves a mark at the pointer, and the
//! area scrolls toward the pointer, faster the further it is from the
//! mark. A click, Escape, a key or the wheel ends it; so does letting go of
//! the button when it was held while moving.
//!
//! Every view with smooth scrolling has it ([`crate::smooth_scroll::attach`]).
//! One view at most scrolls this way at a time, and the window it is in is
//! listened to only meanwhile. It also ends when the view goes away, a
//! dialog opens or closes, the window loses the focus, or [`stop`] is
//! called (another channel opened).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib, graphene};

/// Within this far of the mark (pixels) nothing moves, and letting go of
/// the button leaves the scrolling on.
const DEAD_ZONE: f64 = 15.0;
/// The mark's width and height.
const MARK_SIZE: i32 = 30;
/// Never faster than this (pixels a second), times the chosen gain.
const FASTEST: f64 = 9000.0;
/// Up to this far from the mark it is as fast as in Chromium; from there it
/// gains, to as many times that as was chosen at [`FULL_GAIN`].
const PRECISE: f64 = 100.0;
const FULL_GAIN: f64 = 560.0;
/// How many times as fast as Chromium it gets (Settings → Theming → Motion).
pub(crate) const SPEEDS: [(u32, &str); 6] =
    [(1, "1× (as in browsers)"), (2, "2× (default)"), (3, "3×"), (5, "5×"), (8, "8×"), (12, "12×")];
pub(crate) const USUAL_SPEED: u32 = 2;
/// How often a view that is scrolled up is asked for more above it.
const ASK_EVERY_US: i64 = 200_000;

/// How fast the view moves (pixels a second, negative: up) with the pointer
/// `distance` pixels below the mark: Chromium's curve near the mark, slow for
/// reading along, and up to the chosen times as fast further away.
fn speed(distance: f64) -> f64 {
    speed_with(distance, f64::from(GAIN.get()))
}

fn speed_with(distance: f64, most: f64) -> f64 {
    let away = distance.abs();
    if away <= DEAD_ZONE {
        return 0.0;
    }
    let along = ((away - PRECISE) / (FULL_GAIN - PRECISE)).clamp(0.0, 1.0);
    let gain = 1.0 + (most - 1.0) * along * along * (3.0 - 2.0 * along);
    (away.powf(2.2) * 0.008 * gain).min(FASTEST * most).copysign(distance)
}

/// What a view scrolled this way tells: whether it is going up.
type Scrolled = Rc<dyn Fn(bool)>;

/// Sets how fast it gets; one of [`SPEEDS`].
pub(crate) fn set_speed(times: u32) {
    GAIN.set(times.clamp(1, 12));
}

thread_local! {
    static GAIN: Cell<u32> = const { Cell::new(USUAL_SPEED) };
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static LISTENERS: RefCell<Vec<(glib::WeakRef<gtk::ScrolledWindow>, Scrolled)>> = RefCell::default();
}

/// The scrolling under way.
struct Session {
    scroll: gtk::ScrolledWindow,
    /// The window (or popover) the view is in.
    native: gtk::Native,
    /// Where it was clicked, and how far below that the pointer is.
    origin: (f64, f64),
    distance: f64,
    /// How far this scrolling moved the view so far (pixels).
    travelled: f64,
    /// The middle button is still down, and whether the pointer left the
    /// dead zone since (letting go then ends it).
    held: bool,
    dragged: bool,
    mark: gtk::Popover,
    drawing: gtk::DrawingArea,
    /// Which way the mark points: -1 up, 0 neither, 1 down.
    pointing: Rc<Cell<i32>>,
    tick: gtk::TickCallbackId,
    controllers: Vec<gtk::EventController>,
    signals: Vec<(glib::Object, glib::SignalHandlerId)>,
    /// What stopped taking the pointer meanwhile: nothing under it lights
    /// up as it passes by, or has its own pointer.
    untargeted: Vec<gtk::Widget>,
    cursor: Option<gdk::Cursor>,
}

/// Makes a middle click in `scroll` start scrolling it.
pub(crate) fn attach(scroll: &gtk::ScrolledWindow) {
    // Before what is inside: a text that cannot be edited would take the
    // click, for nothing. What does use it is looked for instead.
    let press = gtk::EventControllerLegacy::new();
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    press.set_name(Some(ATTACHED));
    press.connect_event(|press, event| {
        let Some(click) = event.downcast_ref::<gdk::ButtonEvent>() else {
            return glib::Propagation::Proceed;
        };
        if event.event_type() != gdk::EventType::ButtonPress || click.button() != gdk::BUTTON_MIDDLE {
            return glib::Propagation::Proceed;
        }
        let started = press.widget().and_downcast::<gtk::ScrolledWindow>().is_some_and(|scroll| {
            let Some((native, x, y)) = place(&scroll, event) else {
                return false;
            };
            !taken_at(&scroll, &native, x, y) && start(&scroll, x, y)
        });
        if started { glib::Propagation::Stop } else { glib::Propagation::Proceed }
    });
    scroll.add_controller(press);
}

/// The name of the controller [`attach`] adds.
const ATTACHED: &str = "kc-autoscroll";

/// Calls `scrolled` when `scroll` starts to be scrolled this way, and every
/// now and then while it goes on, with whether it is going up.
pub(crate) fn connect_scrolled(scroll: &gtk::ScrolledWindow, scrolled: Scrolled) {
    LISTENERS.with_borrow_mut(|listeners| {
        listeners.retain(|(view, _)| view.upgrade().is_some());
        listeners.push((scroll.downgrade(), scrolled));
    });
}

fn tell(scroll: &gtk::ScrolledWindow, up: bool) {
    let listeners: Vec<Scrolled> = LISTENERS.with_borrow(|listeners| {
        listeners.iter().filter(|(view, _)| view.upgrade().as_ref() == Some(scroll)).map(|(_, tell)| tell.clone()).collect()
    });
    for scrolled in listeners {
        scrolled(up);
    }
}

/// Where in the window (or popover) `scroll` is in `event` happened. None
/// for an event of another surface: a menu opened from the view.
fn place(scroll: &gtk::ScrolledWindow, event: &gdk::Event) -> Option<(gtk::Native, f64, f64)> {
    let native = scroll.native()?;
    if event.surface() != native.surface() {
        return None;
    }
    let (x, y) = event.position()?;
    let (left, top) = native.surface_transform();
    Some((native, x - left, y - top))
}

fn has_room(scroll: &gtk::ScrolledWindow) -> bool {
    let adjustment = scroll.vadjustment();
    adjustment.upper() - adjustment.page_size() > adjustment.lower() + 0.5
}

/// Whether what is at `x, y` of `native` has its own use for a middle
/// click: a text being written (Linux pastes the selection), a link, a
/// slider or scrollbar, another view inside `scroll` that scrolls.
fn taken_at(scroll: &gtk::ScrolledWindow, native: &gtk::Native, x: f64, y: f64) -> bool {
    let mut at = native.pick(x, y, gtk::PickFlags::DEFAULT);
    while let Some(widget) = at {
        if widget == *scroll.upcast_ref::<gtk::Widget>() {
            return false;
        }
        if takes_middle_click(&widget) {
            return true;
        }
        at = widget.parent();
    }
    false
}

fn takes_middle_click(widget: &gtk::Widget) -> bool {
    // Labels and the chat's text views show a hand over a link. (A label's
    // `current_uri` is only the link being clicked or focused.)
    let on_link = || widget.cursor().and_then(|cursor| cursor.name()).is_some_and(|name| name == "pointer");
    if widget.is::<gtk::Label>() {
        return on_link();
    }
    if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
        return view.is_editable() || on_link();
    }
    if widget.is::<gtk::Text>() || widget.is::<gtk::Range>() || widget.is::<gtk::Scrollbar>() {
        return true;
    }
    let controllers = widget.observe_controllers();
    let mut controllers = controllers.iter::<glib::Object>().flatten();
    if let Some(inner) = widget.downcast_ref::<gtk::ScrolledWindow>() {
        return has_room(inner)
            && controllers.any(|controller| {
                controller.downcast_ref::<gtk::EventController>().and_then(|one| one.name()).is_some_and(|name| name == ATTACHED)
            });
    }
    controllers.any(|controller| {
        controller.downcast_ref::<gtk::GestureSingle>().is_some_and(|gesture| gesture.button() == gdk::BUTTON_MIDDLE)
    })
}

/// Starts scrolling `scroll` around `x, y` of the window it is in, the
/// middle button down. False when there is nothing to scroll.
fn start(scroll: &gtk::ScrolledWindow, x: f64, y: f64) -> bool {
    stop();
    let Some(native) = scroll.native() else {
        return false;
    };
    if !has_room(scroll) || !scroll.is_mapped() {
        return false;
    }
    let Some(point) = native.compute_point(scroll, &graphene::Point::new(x as f32, y as f32)) else {
        return false;
    };
    // A glide under way ends here, and a touchpad's.
    crate::smooth_scroll::stop(scroll);
    if scroll.is_kinetic_scrolling() {
        scroll.set_kinetic_scrolling(false);
        scroll.set_kinetic_scrolling(true);
    }
    tell(scroll, false);

    let pointing = Rc::new(Cell::new(0));
    let (mark, drawing) = mark(&pointing);
    mark.set_parent(scroll);
    mark.set_pointing_to(Some(&gdk::Rectangle::new(point.x() as i32, point.y() as i32, 1, 1)));
    mark.popup();

    let mut controllers: Vec<gtk::EventController> = Vec::new();
    let motion = gtk::EventControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    motion.connect_motion(|_, _, y| pointer_at(y));
    controllers.push(motion.upcast());
    let input = gtk::EventControllerLegacy::new();
    input.set_propagation_phase(gtk::PropagationPhase::Capture);
    input.connect_event(|_, event| on_input(event));
    controllers.push(input.upcast());
    for controller in &controllers {
        native.add_controller(controller.clone());
    }

    let mut signals: Vec<(glib::Object, glib::SignalHandlerId)> = Vec::new();
    signals.push((scroll.clone().upcast(), scroll.connect_unmap(|_| stop_as("the view was hidden"))));
    if let Some(window) = scroll.root().and_downcast::<gtk::Window>() {
        let id = window.connect_is_active_notify(|window| {
            if !window.is_active() {
                stop_as(LEFT);
            }
        });
        signals.push((window.clone().upcast(), id));
        if window.has_property("visible-dialog") {
            let id = window.connect_notify_local(Some("visible-dialog"), |_, _| stop_as("a dialog"));
            signals.push((window.upcast(), id));
        }
    }

    let mut untargeted = Vec::new();
    let mut child = native.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if widget.can_target() && !widget.is::<gtk::Popover>() {
            widget.set_can_target(false);
            untargeted.push(widget);
        }
    }

    let last_frame = Cell::new(None::<i64>);
    let last_asked = Cell::new(0i64);
    let tick = scroll.add_tick_callback(move |scroll, clock| {
        let now = clock.frame_time();
        let before = last_frame.replace(Some(now));
        let speed = SESSION.with_borrow(|session| session.as_ref().map_or(0.0, |session| speed(session.distance)));
        if let Some(before) = before
            && speed != 0.0
        {
            crate::stalls::frame_gap(now - before, clock.refresh_info(now).0);
            // A held window goes on from where it was, without a leap.
            let dt = ((now - before) as f64 / 1_000_000.0).clamp(0.0, 0.1);
            let moved = step(scroll, speed * dt);
            SESSION.with_borrow_mut(|session| {
                if let Some(session) = session {
                    session.travelled += moved;
                }
            });
            if now - last_asked.get() >= ASK_EVERY_US {
                last_asked.set(now);
                tell(scroll, speed < 0.0);
            }
        }
        glib::ControlFlow::Continue
    });

    let session = Session {
        scroll: scroll.clone(),
        cursor: native.cursor(),
        native,
        origin: (x, y),
        distance: 0.0,
        travelled: 0.0,
        held: true,
        dragged: false,
        mark,
        drawing,
        pointing,
        tick,
        controllers,
        signals,
        untargeted,
    };
    session.show_direction();
    SESSION.set(Some(session));
    true
}

/// Moves the view by `by`, within its content: how far it went.
fn step(scroll: &gtk::ScrolledWindow, by: f64) -> f64 {
    let adjustment = scroll.vadjustment();
    let highest = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
    let from = adjustment.value();
    let to = (from + by).clamp(adjustment.lower(), highest);
    if to != from {
        adjustment.set_value(to);
    }
    to - from
}

/// The pointer is at `y` of the window.
fn pointer_at(y: f64) {
    SESSION.with_borrow_mut(|session| {
        let Some(session) = session else {
            return;
        };
        session.distance = y - session.origin.1;
        if session.held && session.distance.abs() > DEAD_ZONE {
            session.dragged = true;
        }
        session.show_direction();
    });
}

/// What the window is sent meanwhile, before anything in it.
fn on_input(event: &gdk::Event) -> glib::Propagation {
    if SESSION.with_borrow(|session| session.is_none()) {
        return glib::Propagation::Proceed;
    }
    match event.event_type() {
        // The click that ends it does nothing else.
        gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => {
            stop();
            glib::Propagation::Stop
        }
        gdk::EventType::ButtonRelease => {
            let middle = event.downcast_ref::<gdk::ButtonEvent>().is_some_and(|click| click.button() == gdk::BUTTON_MIDDLE);
            if middle {
                let_go();
            }
            glib::Propagation::Proceed
        }
        gdk::EventType::Scroll => {
            stop();
            glib::Propagation::Proceed
        }
        gdk::EventType::KeyPress => {
            stop();
            let escape = event.downcast_ref::<gdk::KeyEvent>().is_some_and(|key| key.keyval() == gdk::Key::Escape);
            // Escape is for this, not also for the dialog it is in.
            if escape { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        }
        _ => glib::Propagation::Proceed,
    }
}

/// The middle button was let go of: the end after moving with it held,
/// otherwise the scrolling goes on without it.
fn let_go() {
    let done = SESSION.with_borrow_mut(|session| {
        session.as_mut().is_some_and(|session| {
            session.held = false;
            session.dragged
        })
    });
    if done {
        stop();
    }
}

/// Why the scrolling ended when the window is no longer the one in use.
pub(crate) const LEFT: &str = "another window came to the front";

thread_local! {
    static ENDED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// For tests: as when another window comes to the front.
pub(crate) fn window_left() {
    stop_as(LEFT);
}

/// For tests: why the last scrolling ended, told once.
pub(crate) fn why_ended() -> Option<&'static str> {
    ENDED.take()
}

/// Ends the scrolling under way, if there is any.
pub(crate) fn stop() {
    stop_as("it was ended");
}

fn stop_as(why: &'static str) {
    let Some(session) = SESSION.take() else {
        return;
    };
    ENDED.set(Some(why));
    session.tick.remove();
    for (object, id) in session.signals {
        object.disconnect(id);
    }
    // Not now: this may be one of them being run, and GTK goes on to the
    // next in its list, which must still be there. They do nothing more.
    let (native, controllers) = (session.native.clone(), session.controllers);
    glib::idle_add_local_full(glib::Priority::HIGH, move || {
        for controller in &controllers {
            native.remove_controller(controller);
        }
        glib::ControlFlow::Break
    });
    for widget in &session.untargeted {
        widget.set_can_target(true);
    }
    session.native.set_cursor(session.cursor.as_ref());
    session.mark.popdown();
    session.mark.unparent();
}

/// Whether `scroll` is being scrolled up this way.
pub(crate) fn going_up(scroll: &gtk::ScrolledWindow) -> bool {
    SESSION.with_borrow(|session| {
        session.as_ref().is_some_and(|session| session.scroll == *scroll && speed(session.distance) < 0.0)
    })
}

/// For tests: a middle click in the middle of `scroll`, the pointer then
/// `distance` pixels below it.
pub(crate) fn drive(scroll: &gtk::ScrolledWindow, distance: f64) -> bool {
    let middle = graphene::Point::new(scroll.width() as f32 / 2.0, scroll.height() as f32 / 2.0);
    let Some(at) = scroll.native().and_then(|native| scroll.compute_point(&native, &middle)) else {
        return false;
    };
    let started = start(scroll, at.x().into(), at.y().into());
    let_go();
    pointer_at(f64::from(at.y()) + distance);
    started
}

/// How far `scroll` was moved this way so far, while it is.
pub(crate) fn travelled(scroll: &gtk::ScrolledWindow) -> Option<f64> {
    SESSION.with_borrow(|session| session.as_ref().filter(|session| session.scroll == *scroll).map(|session| session.travelled))
}

impl Session {
    /// The pointer and the mark show which way it goes.
    fn show_direction(&self) {
        let speed = speed(self.distance);
        let way = if speed == 0.0 { 0 } else { speed.signum() as i32 };
        let name = match way {
            -1 => "n-resize",
            1 => "s-resize",
            _ => "all-scroll",
        };
        if self.native.cursor().and_then(|cursor| cursor.name()).is_none_or(|now| now != name) {
            self.native.set_cursor_from_name(Some(name));
            self.mark.set_cursor_from_name(Some(name));
        }
        if self.pointing.replace(way) != way {
            self.drawing.queue_draw();
        }
    }
}

/// The mark: a disc with a dot and an arrow each way, the one it is going
/// brighter. A popover, so it shows over whatever the view is in; it takes
/// no focus and no room.
fn mark(pointing: &Rc<Cell<i32>>) -> (gtk::Popover, gtk::DrawingArea) {
    let drawing = gtk::DrawingArea::new();
    drawing.set_content_width(MARK_SIZE);
    drawing.set_content_height(MARK_SIZE);
    let pointing = pointing.clone();
    drawing.set_draw_func(move |drawing, cairo, width, height| {
        let color = drawing.color();
        let (middle, centre) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
        let paint = |alpha: f32| {
            cairo.set_source_rgba(color.red().into(), color.green().into(), color.blue().into(), (color.alpha() * alpha).into());
            let _ = cairo.fill();
        };
        cairo.arc(middle, centre, 2.0, 0.0, std::f64::consts::TAU);
        paint(1.0);
        for way in [-1, 1] {
            let side = f64::from(way);
            cairo.move_to(middle, centre + side * 11.0);
            cairo.line_to(middle - 4.5, centre + side * 6.0);
            cairo.line_to(middle + 4.5, centre + side * 6.0);
            cairo.close_path();
            let going = pointing.get();
            paint(if going == way { 1.0 } else if going == 0 { 0.75 } else { 0.3 });
        }
    });
    let mark = gtk::Popover::new();
    mark.add_css_class("kc-autoscroll");
    mark.set_autohide(false);
    mark.set_has_arrow(false);
    mark.set_can_focus(false);
    mark.set_position(gtk::PositionType::Bottom);
    // Its middle on the point rather than its top edge below it.
    mark.set_offset(0, -(MARK_SIZE / 2) - 1);
    mark.set_child(Some(&drawing));
    (mark, drawing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use libadwaita as adw;
    use libadwaita::prelude::*;

    #[test]
    fn faster_further_away_and_still_near_the_mark() {
        assert_eq!(speed(0.0), 0.0);
        assert_eq!(speed(DEAD_ZONE), 0.0);
        assert_eq!(speed(-DEAD_ZONE), 0.0);
        // Near the mark as in Chromium, twice that far from it.
        let chromium = |distance: f64| distance.powf(2.2) * 0.008;
        assert_eq!(speed(80.0), chromium(80.0));
        assert!((speed(560.0) / chromium(560.0) - 2.0).abs() < 0.01, "{}", speed(560.0));
        assert_eq!(speed(2000.0), FASTEST * 2.0);
        // Whatever was chosen: the same near the mark, never slower further.
        for (times, _) in SPEEDS {
            let times = f64::from(times);
            assert_eq!(speed_with(80.0, times), chromium(80.0));
            assert_eq!(speed_with(-2000.0, times), -FASTEST * times);
            assert!((16..2000).all(|n| speed_with(f64::from(n + 1), times) >= speed_with(n.into(), times)));
        }
        // Slow enough to read by just outside, and no jump there.
        assert!(speed(DEAD_ZONE + 1.0) > 0.0 && speed(DEAD_ZONE + 1.0) < 10.0);
        let mut last = 0.0;
        for distance in 16..2000 {
            let now = speed(distance.into());
            assert!(now >= last, "slower at {distance}");
            assert_eq!(speed(-f64::from(distance)), -now);
            last = now;
        }
        assert_eq!(last, FASTEST * 2.0);
    }

    use crate::steady::{run, run_until};

    /// A window with a long list, scrolled some way down.
    fn bench() -> Option<(gtk::Window, gtk::ScrolledWindow, gtk::Box)> {
        if !gtk::is_initialized() {
            return None;
        }
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        for index in 0..200 {
            list.append(&gtk::Button::with_label(&format!("Row {index}")));
        }
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_child(Some(&list));
        let window = gtk::Window::new();
        window.set_default_size(300, 400);
        window.set_child(Some(&scroll));
        window.present();
        run(300);
        scroll.vadjustment().set_value(2000.0);
        run(100);
        Some((window, scroll, list))
    }

    /// Nothing under way, the window as it was, and the view at rest.
    fn over(window: &gtk::Window, scroll: &gtk::ScrolledWindow) {
        assert!(travelled(scroll).is_none(), "still scrolling");
        assert!(window.child().unwrap().can_target(), "the window no longer takes clicks");
        assert!(window.cursor().is_none(), "the pointer was left as it was");
        let mut child = scroll.first_child();
        while let Some(widget) = child {
            assert!(!widget.is::<gtk::Popover>(), "the mark was left behind");
            child = widget.next_sibling();
        }
        let value = scroll.vadjustment().value();
        run(150);
        assert_eq!(scroll.vadjustment().value(), value, "it still moves");
    }

    #[gtk::test]
    fn it_scrolls_both_ways_and_nothing_is_left_after() {
        let Some((window, scroll, _)) = bench() else {
            return;
        };
        let value = || scroll.vadjustment().value();
        // In the dead zone: the mark, but no movement.
        assert!(drive(&scroll, 5.0));
        run(150);
        assert_eq!(value(), 2000.0);
        assert!(!going_up(&scroll));
        pointer_at(-1000.0);
        assert!(going_up(&scroll));
        run_until(|| value() < 1900.0);
        let up = value();
        assert!(up < 1900.0, "did not go up: {up}");
        pointer_at(5000.0);
        run_until(|| value() > up + 100.0);
        assert!(value() > up + 100.0, "did not go down: {} from {up}", value());
        stop();
        over(&window, &scroll);

        // To the very top and no further, then the view goes away.
        assert!(drive(&scroll, -2000.0));
        run_until(|| value() == 0.0);
        run(150);
        assert_eq!(value(), 0.0);
        window.set_child(None::<&gtk::Widget>);
        assert!(travelled(&scroll).is_none(), "outlived its view");
        window.close();
    }

    #[gtk::test]
    fn holding_the_button_ends_it_where_a_click_keeps_it() {
        let Some((window, scroll, _)) = bench() else {
            return;
        };
        // Let go within the dead zone: it goes on.
        assert!(start(&scroll, 100.0, 100.0));
        pointer_at(108.0);
        let_go();
        pointer_at(200.0);
        assert!(travelled(&scroll).is_some());
        // Held while moving, even if back at the mark: over.
        assert!(start(&scroll, 100.0, 100.0));
        pointer_at(200.0);
        pointer_at(100.0);
        let_go();
        over(&window, &scroll);
        window.close();
    }

    #[gtk::test]
    fn a_dialog_opening_ends_it() {
        if !gtk::is_initialized() || adw::init().is_err() {
            return;
        }
        let tall = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tall.set_size_request(-1, 5000);
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_child(Some(&tall));
        let window = adw::Window::new();
        window.set_default_size(400, 400);
        window.set_content(Some(&scroll));
        window.present();
        run(300);
        assert!(drive(&scroll, 200.0));
        // Its first frame can take a while on a busy machine.
        run_until(|| travelled(&scroll).is_some_and(|by| by > 0.0));
        assert!(travelled(&scroll).is_some_and(|by| by > 0.0));
        let dialog = adw::Dialog::new();
        dialog.set_child(Some(&gtk::Label::new(Some("Opened by itself"))));
        dialog.present(Some(&window));
        run(100);
        over(window.upcast_ref(), &scroll);
        window.close();
    }

    #[gtk::test]
    fn a_messages_link_keeps_its_middle_click() {
        if !gtk::is_initialized() {
            return;
        }
        let view = gtk::TextView::new();
        view.set_editable(false);
        view.set_cursor_from_name(Some("pointer"));
        assert!(takes_middle_click(view.upcast_ref()), "a text view's link");
        view.set_cursor_from_name(Some("text"));
        assert!(!takes_middle_click(view.upcast_ref()));
        let label = gtk::Label::new(Some("a link"));
        assert!(!takes_middle_click(label.upcast_ref()));
        label.set_cursor_from_name(Some("pointer"));
        assert!(takes_middle_click(label.upcast_ref()), "a label's link");
    }

    #[gtk::test]
    fn what_uses_a_middle_click_keeps_it() {
        let Some((window, scroll, list)) = bench() else {
            return;
        };
        let native = scroll.native().unwrap();
        let taken = |widget: &gtk::Widget| {
            list.prepend(widget);
            scroll.vadjustment().set_value(0.0);
            run(200);
            let middle = graphene::Point::new(widget.width() as f32 / 2.0, widget.height() as f32 / 2.0);
            let at = widget.compute_point(&native, &middle).expect("in the window");
            let taken = taken_at(&scroll, &native, at.x().into(), at.y().into());
            list.remove(widget);
            taken
        };
        let view = |editable: bool| {
            let view = gtk::TextView::new();
            view.set_editable(editable);
            view.buffer().set_text("some text\nto look at");
            view.upcast::<gtk::Widget>()
        };
        assert!(taken(&view(true)), "a text being written pastes");
        assert!(taken(gtk::Entry::new().upcast_ref()), "an entry pastes");
        assert!(taken(gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 9.0, 1.0).upcast_ref()));
        assert!(!taken(&view(false)), "a message cannot be pasted into");
        assert!(!taken(gtk::Button::with_label("A channel").upcast_ref()));
        assert!(!taken(gtk::Label::new(Some("Plain words to scroll over")).upcast_ref()));
        window.close();
    }
}
