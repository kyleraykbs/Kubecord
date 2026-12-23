//! The bar at the rail's left edge: a dot beside what is unread, tall beside
//! what is open. It springs from one to the other. The rail builds a slot
//! afresh whenever it changes, so how tall each bar is now is kept here, and
//! the new slot's takes it from there (a bar still moving too).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use kc_core::Snowflake;
use libadwaita as adw;
use libadwaita::prelude::*;

/// Heights beside the open one and an unread one.
const OPEN: f64 = 36.0;
const UNREAD: f64 = 8.0;
const WIDTH: i32 = 4;
/// The most it may be for a moment, springing past its height.
const ROOM: i32 = 44;

/// Whose bar it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Beside {
    Home,
    Dm(Snowflake),
    Guild(Snowflake),
    Folder(i64),
}

thread_local! {
    static HEIGHTS: RefCell<HashMap<Beside, Rc<Cell<f64>>>> = RefCell::default();
}

fn height(open: bool, unread: bool) -> f64 {
    if open {
        OPEN
    } else if unread {
        UNREAD
    } else {
        0.0
    }
}

/// The bar for `beside`, on its way to how it should be now.
pub(crate) fn new(beside: Beside, open: bool, unread: bool) -> gtk::DrawingArea {
    let wanted = height(open, unread);
    // One seen for the first time is simply there.
    let shown = HEIGHTS.with_borrow_mut(|heights| {
        heights.entry(beside).or_insert_with(|| Rc::new(Cell::new(wanted))).clone()
    });
    let bar = gtk::DrawingArea::new();
    bar.add_css_class("kc-pill");
    bar.set_content_width(WIDTH);
    bar.set_content_height(ROOM);
    bar.set_halign(gtk::Align::Start);
    bar.set_valign(gtk::Align::Center);
    bar.set_can_target(false);
    let drawn = shown.clone();
    bar.set_draw_func(move |bar, cairo, width, room| {
        let tall = drawn.get().clamp(0.0, f64::from(room));
        if tall < 0.5 {
            return;
        }
        let (width, top) = (f64::from(width), (f64::from(room) - tall) / 2.0);
        let round = width.min(tall / 2.0);
        let quarter = std::f64::consts::FRAC_PI_2;
        cairo.move_to(0.0, top);
        cairo.arc(width - round, top + round, round, -quarter, 0.0);
        cairo.arc(width - round, top + tall - round, round, 0.0, quarter);
        cairo.line_to(0.0, top + tall);
        cairo.close_path();
        let ink = bar.color();
        cairo.set_source_rgba(ink.red().into(), ink.green().into(), ink.blue().into(), ink.alpha().into());
        let _ = cairo.fill();
    });
    // Once it is on screen (before, an animation is over at once), and again
    // if the rail was redrawn with this bar on its way.
    bar.connect_map(move |bar| {
        if (shown.get() - wanted).abs() > 0.5 {
            spring(bar, &shown, wanted);
        }
    });
    bar
}

/// Every bar's height now (for the `rail-bar` demo).
pub(crate) fn heights() -> String {
    HEIGHTS.with_borrow(|heights| {
        let mut all: Vec<String> = heights.iter().map(|(beside, tall)| format!("{beside:?} {:.1}", tall.get())).collect();
        all.sort();
        all.join(", ")
    })
}

fn spring(bar: &gtk::DrawingArea, shown: &Rc<Cell<f64>>, wanted: f64) {
    let target = adw::CallbackAnimationTarget::new({
        let (bar, shown) = (bar.downgrade(), shown.clone());
        move |tall| {
            // A bar taken off the rail leaves the height to its successor.
            if let Some(bar) = bar.upgrade().filter(|bar| bar.is_mapped()) {
                shown.set(tall);
                bar.queue_draw();
            }
        }
    });
    let stiffness = 520.0 / crate::motion::pace().powi(2);
    let animation = adw::SpringAnimation::new(
        bar,
        shown.get(),
        wanted,
        adw::SpringParams::new(0.68, 1.0, stiffness),
        target,
    );
    animation.set_epsilon(0.01);
    animation.play();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_is_tallest_and_read_is_none() {
        assert!(height(true, true) == OPEN && height(true, false) == OPEN);
        assert_eq!(height(false, true), UNREAD);
        assert_eq!(height(false, false), 0.0);
        assert!(OPEN < f64::from(ROOM));
    }
}
