//! Smooth scrolling (Settings → Theming → Motion): a mouse wheel's steps
//! glide instead of jumping. Touchpads, which already scroll smoothly, are
//! left alone, and it stays off while interface motion is off (the
//! Animations setting, or the system asking for none).
//!
//! Each view chases a target: a wheel step moves the target, and every
//! frame the view closes a share of the distance left, by how much time
//! passed (so it is as smooth at 144 Hz as at 60, and a slow frame catches
//! up rather than lagging). Steps in a row move one target, so a spin of
//! the wheel is one continuous glide, not a stop and start per step.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};

thread_local! {
    static ON: Cell<bool> = const { Cell::new(true) };
}

/// How quickly the view closes on its target: after this long, about 63%
/// of the way is covered (95% after three times it).
const TAU_SECS: f64 = 0.05;
/// Closer than this (pixels), the view is at its target.
const ARRIVED: f64 = 0.5;
/// The same for a glide to the end ([`glide_to_end`]), which goes further.
const TO_END_TAU_SECS: f64 = 0.085;
/// How long a glide to the end takes to come up to speed.
const TO_END_START_SECS: f64 = 0.12;
/// A glide to the end begins at most this many views away from it.
const TO_END_VIEWS: f64 = 5.0;
/// How long a glide aimed past the top waits there for older messages.
const WAIT_AT_TOP_US: i64 = 1_000_000;

/// Turns smooth scrolling on or off (from the setting).
pub(crate) fn set(on: bool) {
    ON.set(on);
}

fn wanted() -> bool {
    ON.get() && gtk::Settings::default().is_some_and(|settings| settings.is_gtk_enable_animations())
}

/// GTK's own wheel step for a view `page` pixels high.
pub(crate) fn wheel_step(page: f64) -> f64 {
    page.max(0.0).powf(2.0 / 3.0)
}

/// The target after `steps` wheel steps (negative: up) from `from`, kept
/// within `lower..=highest`.
pub(crate) fn add_steps(from: f64, steps: f64, step: f64, lower: f64, highest: f64) -> f64 {
    (from + steps * step).clamp(lower, highest.max(lower))
}

/// Where the view is after `dt` seconds of chasing `target` from `value`:
/// the distance left shrinks by `e^(-dt/τ)`. Never past the target.
pub(crate) fn chase(value: f64, target: f64, dt: f64) -> f64 {
    let left = (target - value) * (-dt.max(0.0) / TAU_SECS).exp();
    if left.abs() < ARRIVED { target } else { target - left }
}

/// Where a wheel step starts from: where a glide under way is aimed, so
/// steps in a row add up, unless the step turns back (then from where the
/// view is: steps that piled up past the top must not have to be undone
/// before it moves).
pub(crate) fn start_from(gliding: bool, aimed: f64, value: f64, steps: f64) -> f64 {
    let turning = (aimed - value) * steps < 0.0;
    if gliding && !turning { aimed } else { value }
}

/// Where a wheel step aims: `from` moved by `steps`, past the bottom never,
/// past the top only for a view that loads more there (`past_top`).
pub(crate) fn aim(from: f64, steps: f64, step: f64, lower: f64, highest: f64, past_top: bool) -> f64 {
    let aimed = (from + steps * step).min(highest.max(lower));
    if past_top { aimed } else { aimed.max(lower) }
}

/// Whether something other than the glide moved the view since the glide
/// last set it to `last` (a jump to a message, say): the glide stops.
pub(crate) fn moved_by_another(last: f64, now: f64) -> bool {
    (now - last).abs() > 1.0
}

/// A view's glide.
#[derive(Default)]
struct Glide {
    /// Where the view is headed.
    target: f64,
    /// Where the wheel aimed it, past the top included: once older messages
    /// go in above, the glide carries on into them.
    aimed: f64,
    /// Waiting at the top with some of the aim left, until this frame time
    /// (µs), for older messages to arrive.
    wait_until: Option<i64>,
    /// The value the glide last set.
    last: f64,
    /// The frame clock time (µs) of the last frame, while gliding.
    frame_time: Option<i64>,
    /// The per-frame callback, while gliding.
    tick: Option<gtk::TickCallbackId>,
    /// Bumped whenever the target moves other than with the content (a
    /// wheel step): for tests, which hold what is shown steady between.
    generation: u64,
    /// More loads above the top (the chat): a glide aimed past it carries
    /// on into what loads.
    past_top: bool,
    /// Headed for the end, wherever that is by then, and for how long (s).
    to_end: Option<f64>,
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

/// Makes `scroll`'s vertical wheel scrolling glide, and a middle click
/// scroll it ([`crate::autoscroll`]).
pub(crate) fn attach(scroll: &gtk::ScrolledWindow) {
    crate::autoscroll::attach(scroll);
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
/// glide under way is headed. False when there is nothing to scroll.
pub(crate) fn glide_by(scroll: &gtk::ScrolledWindow, steps: f64) -> bool {
    let adjustment = scroll.vadjustment();
    let lower = adjustment.lower();
    let highest = adjustment.upper() - adjustment.page_size();
    if highest <= lower {
        return false;
    }
    let glide = glide_of(scroll);
    let mut state = glide.borrow_mut();
    let gliding = state.tick.is_some() && !moved_by_another(state.last, adjustment.value());
    let from = start_from(gliding, state.aimed, adjustment.value(), steps);
    let step = wheel_step(adjustment.page_size());
    state.aimed = aim(from, steps, step, lower, highest, state.past_top);
    state.target = add_steps(from, steps, step, lower, highest);
    state.to_end = None;
    begin(scroll, &glide, state, gliding);
    true
}

/// Glides `scroll` quickly to its end, and on to where the end moves
/// meanwhile. False when it does not glide (the setting, or nothing to go).
pub(crate) fn glide_to_end(scroll: &gtk::ScrolledWindow) -> bool {
    let adjustment = scroll.vadjustment();
    let page = adjustment.page_size();
    let highest = adjustment.upper() - page;
    if !wanted() || highest - adjustment.value() <= ARRIVED {
        return false;
    }
    stop(scroll);
    if highest - adjustment.value() > page * TO_END_VIEWS {
        adjustment.set_value(highest - page * TO_END_VIEWS);
    }
    let glide = glide_of(scroll);
    let mut state = glide.borrow_mut();
    state.aimed = highest;
    state.target = highest;
    state.to_end = Some(0.0);
    begin(scroll, &glide, state, false);
    true
}

/// Whether `scroll` is on its way to its end ([`glide_to_end`]), and nothing
/// else moved it since.
pub(crate) fn gliding_to_end(scroll: &gtk::ScrolledWindow) -> bool {
    let glide = glide_of(scroll);
    let state = glide.borrow();
    state.tick.is_some() && state.to_end.is_some() && !moved_by_another(state.last, scroll.vadjustment().value())
}

/// How much of `dt` a glide to the end uses after `going` seconds: little at
/// first, and less than a wheel step's glide throughout.
pub(crate) fn to_end_time(going: f64, dt: f64) -> f64 {
    dt * (TAU_SECS / TO_END_TAU_SECS) * ((going + dt) / TO_END_START_SECS).clamp(0.1, 1.0)
}

/// Sets the glide in `state` going, unless it is (`gliding`).
fn begin(scroll: &gtk::ScrolledWindow, glide: &Rc<RefCell<Glide>>, mut state: std::cell::RefMut<Glide>, gliding: bool) {
    let adjustment = scroll.vadjustment();
    state.wait_until = None;
    state.generation += 1;
    if !gliding {
        if let Some(tick) = state.tick.take() {
            tick.remove();
        }
        state.last = adjustment.value();
        state.frame_time = None;
        let glide = glide.clone();
        state.tick = Some(scroll.add_tick_callback(move |scroll, clock| {
            let adjustment = scroll.vadjustment();
            let mut state = glide.borrow_mut();
            if moved_by_another(state.last, adjustment.value()) {
                state.tick = None;
                return glib::ControlFlow::Break;
            }
            let now = clock.frame_time();
            // Frames come one after another while gliding: a long gap is
            // the window being held (written down, with what held it).
            if let Some(before) = state.frame_time {
                crate::stalls::frame_gap(now - before, clock.refresh_info(now).0);
            }
            // The first frame moves by one frame's worth.
            let dt = state.frame_time.map_or(1.0 / 60.0, |before| (now - before) as f64 / 1_000_000.0);
            state.frame_time = Some(now);
            let dt = match state.to_end {
                Some(going) => {
                    state.target = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
                    state.aimed = state.target;
                    state.to_end = Some(going + dt);
                    to_end_time(going, dt)
                }
                None => dt,
            };
            let next = chase(adjustment.value(), state.target, dt);
            if (next - adjustment.value()).abs() > f64::EPSILON {
                // Not held while others hear of it: they may ask about it.
                state.last = next;
                drop(state);
                adjustment.set_value(next);
                state = glide.borrow_mut();
            }
            state.last = adjustment.value();
            if (state.target - adjustment.value()).abs() < ARRIVED {
                // Aimed past the top: wait there a moment for older
                // messages, and carry on into them if they come.
                if state.aimed < state.target - ARRIVED {
                    let until = *state.wait_until.get_or_insert(now + WAIT_AT_TOP_US);
                    if now < until {
                        return glib::ControlFlow::Continue;
                    }
                }
                state.tick = None;
                state.wait_until = None;
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        }));
    }
}

/// Ends the glide under way where the view is now.
pub(crate) fn stop(scroll: &gtk::ScrolledWindow) {
    let tick = {
        let glide = glide_of(scroll);
        let mut state = glide.borrow_mut();
        state.wait_until = None;
        state.tick.take()
    };
    if let Some(tick) = tick {
        tick.remove();
    }
}

/// `scroll` loads more above its top (the chat): wheel steps past the top
/// are kept, and the glide carries on into what loads there.
pub(crate) fn remember_past_top(scroll: &gtk::ScrolledWindow) {
    glide_of(scroll).borrow_mut().past_top = true;
}

/// The view was moved by `by` to keep what is read in place (older
/// messages going in above): a glide under way goes on from there.
pub(crate) fn shift(scroll: &gtk::ScrolledWindow, by: f64) {
    let glide = glide_of(scroll);
    let mut state = glide.borrow_mut();
    if state.tick.is_some() {
        state.last += by;
        state.aimed += by;
        let adjustment = scroll.vadjustment();
        let highest = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        let target = retarget(state.target + by, state.aimed, adjustment.lower(), highest);
        // Carrying on past where the top was: the aim changed on screen.
        if (target - (state.target + by)).abs() > ARRIVED {
            state.generation += 1;
            state.wait_until = None;
        }
        state.target = target;
    }
}

/// Where a glide goes once the content moved under it: where it was going
/// (`shifted`), or further toward its aim when room opened up past the top.
pub(crate) fn retarget(shifted: f64, aimed: f64, lower: f64, highest: f64) -> f64 {
    if aimed < shifted { aimed.clamp(lower, highest.max(lower)) } else { shifted }
}

/// For tests: where `scroll`'s glide is headed and its generation, while
/// it glides.
pub(crate) fn glide_state(scroll: &gtk::ScrolledWindow) -> Option<(f64, u64)> {
    let glide = glide_of(scroll);
    let state = glide.borrow();
    state.tick.is_some().then_some((state.target, state.generation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_past_the_top_pile_up_only_where_more_loads() {
        // A list that ends at its top (the DM list): spinning the wheel up
        // there aims at the top, however many steps.
        let mut aimed = 0.0;
        for _ in 0..30 {
            aimed = aim(start_from(true, aimed, 0.0, -1.0), -1.0, 100.0, 0.0, 5000.0, false);
        }
        assert_eq!(aimed, 0.0);
        // One step down then moves down at once.
        assert_eq!(aim(start_from(true, aimed, 0.0, 1.0), 1.0, 100.0, 0.0, 5000.0, false), 100.0);
        // The chat keeps them: older messages are coming.
        assert_eq!(aim(start_from(true, -300.0, 0.0, -1.0), -1.0, 100.0, 0.0, 5000.0, true), -400.0);
        // Never past the bottom.
        assert_eq!(aim(4950.0, 1.0, 100.0, 0.0, 5000.0, true), 5000.0);
    }

    #[test]
    fn a_glide_to_the_end_starts_gently_and_is_soon_there() {
        for hz in [60.0, 120.0, 240.0] {
            let (mut value, mut going, dt) = (0.0, 0.0, 1.0 / hz);
            let mut fastest = 0.0_f64;
            let mut first = None;
            while 4000.0 - value > ARRIVED {
                let next = chase(value, 4000.0, to_end_time(going, dt));
                assert!(next > value && next <= 4000.0);
                first.get_or_insert(next - value);
                fastest = fastest.max(next - value);
                value = next;
                going += dt;
                assert!(going < 1.0, "still {} away after a second at {hz} Hz", 4000.0 - value);
            }
            assert!(first.unwrap() < fastest / 1.5, "{first:?} of {fastest} at {hz} Hz");
        }
    }

    #[test]
    fn turning_back_starts_from_where_the_view_is() {
        // Aimed 3000 px past the top while waiting there, then a step down:
        // from the view, not from the aim.
        assert_eq!(start_from(true, -3000.0, 0.0, 1.0), 0.0);
        // Mid-glide downward, another step down adds to the aim.
        assert_eq!(start_from(true, 800.0, 500.0, 1.0), 800.0);
        // Down to up mid-glide: from the view.
        assert_eq!(start_from(true, 800.0, 500.0, -1.0), 500.0);
        // No glide under way: from the view.
        assert_eq!(start_from(false, 800.0, 500.0, 1.0), 500.0);
    }

    /// A glide simulated frame by frame at `hz`, `seconds` long.
    fn run(from: f64, target: f64, hz: f64, seconds: f64) -> Vec<f64> {
        let mut value = from;
        let mut out = Vec::new();
        for _ in 0..(seconds * hz).round() as usize {
            value = chase(value, target, 1.0 / hz);
            out.push(value);
        }
        out
    }

    #[test]
    fn a_glide_arrives_quickly_and_exactly() {
        let frames = run(0.0, 300.0, 60.0, 0.4);
        assert_eq!(*frames.last().unwrap(), 300.0, "not there after 0.4 s: {frames:?}");
        // Most of the way within a tenth of a second: it feels immediate.
        assert!(frames[5] > 250.0, "too slow: {frames:?}");
    }

    #[test]
    fn a_glide_moves_every_frame_and_never_overshoots() {
        let frames = run(0.0, 300.0, 60.0, 0.3);
        let moving: Vec<_> = frames.iter().take_while(|value| **value < 300.0).collect();
        assert!(moving.len() >= 5, "too few frames of motion: {frames:?}");
        for pair in frames.windows(2) {
            assert!(pair[1] >= pair[0], "went back: {frames:?}");
            assert!(pair[1] <= 300.0, "overshot: {frames:?}");
        }
        // Up as well as down.
        for value in run(500.0, 100.0, 60.0, 0.3) {
            assert!((100.0..=500.0).contains(&value));
        }
    }

    #[test]
    fn a_glide_slows_down_as_it_arrives() {
        let frames = run(0.0, 300.0, 60.0, 0.3);
        let steps: Vec<f64> = std::iter::once(frames[0]).chain(frames.windows(2).map(|pair| pair[1] - pair[0])).collect();
        for pair in steps.windows(2).take_while(|pair| pair[1] > 0.0) {
            assert!(pair[1] <= pair[0] + 1e-9, "sped up: {steps:?}");
        }
    }

    #[test]
    fn the_refresh_rate_does_not_change_the_glide() {
        // At 144 Hz the view is where it would be at 60 Hz at the same time.
        // 1/12 s: 5 frames at 60 Hz, 12 at 144 Hz.
        let slow = run(0.0, 300.0, 60.0, 1.0 / 12.0);
        let fast = run(0.0, 300.0, 144.0, 1.0 / 12.0);
        assert!((slow.last().unwrap() - fast.last().unwrap()).abs() < 1.0, "{slow:?} vs {fast:?}");
        // A dropped frame catches up instead of lagging behind.
        let one = chase(0.0, 300.0, 2.0 / 60.0);
        let two = chase(chase(0.0, 300.0, 1.0 / 60.0), 300.0, 1.0 / 60.0);
        assert!((one - two).abs() < 1e-6);
    }

    #[test]
    fn steps_in_a_row_make_one_continuous_glide() {
        // Three wheel steps 50 ms apart: the view keeps moving the whole
        // time (no stop between steps) and ends three steps away.
        let step = wheel_step(600.0);
        let mut value = 0.0;
        let mut target = 0.0;
        let mut speeds = Vec::new();
        for frame in 0..36 {
            if frame % 3 == 0 && frame < 9 {
                target = add_steps(target, 1.0, step, 0.0, 10_000.0);
            }
            let next = chase(value, target, 1.0 / 60.0);
            speeds.push(next - value);
            value = next;
        }
        assert!(speeds[..12].iter().all(|speed| *speed > 0.5), "stalled between steps: {speeds:?}");
        assert!((value - 3.0 * step).abs() < ARRIVED, "ended at {value}, wanted {}", 3.0 * step);
    }

    /// A glide aimed past the top carries on into older messages that load
    /// while it is under way (or waiting at the top); one aimed within
    /// the content just moves with it.
    #[test]
    fn a_glide_aimed_past_the_top_carries_on_into_what_loads() {
        // At the top (0) with 300 px of aim left above it, 2000 px load:
        // everything moved down 2000, the aim is 1700 now, within reach.
        assert_eq!(retarget(0.0 + 2000.0, -300.0 + 2000.0, 0.0, 9000.0), 1700.0);
        // Not aimed past the top: just moves with the content.
        assert_eq!(retarget(500.0 + 2000.0, 500.0 + 2000.0, 0.0, 9000.0), 2500.0);
        // Aimed further than what loaded: to the new top, waiting again.
        assert_eq!(retarget(0.0 + 200.0, -900.0 + 200.0, 0.0, 9000.0), 0.0);
    }

    #[test]
    fn steps_stop_at_the_ends() {
        assert_eq!(add_steps(10.0, -5.0, 100.0, 0.0, 1000.0), 0.0);
        assert_eq!(add_steps(990.0, 5.0, 100.0, 0.0, 1000.0), 1000.0);
        assert_eq!(add_steps(0.0, 1.0, 100.0, 0.0, -5.0), 0.0);
    }

    #[test]
    fn a_step_is_gtks_own() {
        assert!((wheel_step(1000.0) - 100.0).abs() < 1e-6);
        assert_eq!(wheel_step(0.0), 0.0);
    }

    #[test]
    fn another_move_stops_the_glide_but_its_own_do_not() {
        assert!(!moved_by_another(120.0, 120.4));
        assert!(moved_by_another(120.0, 900.0));
    }
}
