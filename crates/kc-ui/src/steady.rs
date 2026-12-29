//! Waiting in tests, and in demos that check themselves. No check may fail on
//! a slow computer, so nothing here goes by the clock alone: a wait is so many
//! turns of the main loop, each with an answer from the display. A quick
//! computer is through in the time asked for; a slow one gets as many turns,
//! however long they take. And what must happen is waited for with [`until`]:
//! only never is a fault.

use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

/// One turn, at least this long.
const TURN: u64 = 10;
/// A minute at the very least, many on a slow computer.
const NEVER: u32 = 1200;

/// The display has seen to all that was asked of it.
fn answered() {
    if let Some(display) = gtk::gdk::Display::default() {
        display.sync();
    }
}

/// As many turns as fit in `ms` on a quick computer.
pub(crate) async fn wait(ms: u64) {
    for _ in 0..ms.div_ceil(TURN) {
        glib::timeout_future(Duration::from_millis(TURN)).await;
        answered();
    }
}

/// Waits until `what` holds. False if it never does.
pub(crate) async fn until(what: impl Fn() -> bool) -> bool {
    for _ in 0..NEVER {
        if what() {
            return true;
        }
        wait(50).await;
    }
    what()
}

/// Waits until `value` stays as it is.
pub(crate) async fn at_rest(value: impl Fn() -> f64) {
    let mut last = f64::NAN;
    for _ in 0..NEVER {
        let now = value();
        if now == last {
            return;
        }
        last = now;
        wait(200).await;
    }
}

/// [`wait`] for a test, which has no main loop running.
#[cfg(test)]
pub(crate) fn run(ms: u64) {
    for _ in 0..ms.div_ceil(TURN) {
        // Bounded: something that is always ready must not hold it here.
        for _ in 0..1000 {
            if !glib::MainContext::default().iteration(false) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(TURN));
        answered();
    }
    while glib::MainContext::default().iteration(false) {}
}

/// [`until`] for a test.
#[cfg(test)]
pub(crate) fn run_until(what: impl Fn() -> bool) -> bool {
    for _ in 0..NEVER * 5 {
        if what() {
            return true;
        }
        run(TURN);
    }
    what()
}
