//! A video that goes on in a corner of the main window after its chat has
//! been left. It can be dragged to any corner, and stays in that one.

use std::cell::{Cell, RefCell};

use gtk::prelude::*;
use libadwaita::prelude::AdwApplicationWindowExt;

use crate::shell::AppState;

const WIDTH: i32 = 360;
/// From the window's sides; more above and below, for the header and the
/// message box.
const SIDE: i32 = 16;
const TOP: i32 = 104;
const BOTTOM: i32 = 88;
/// A press that moves this far is a drag.
const DRAG_FROM: f64 = 10.0;

thread_local! {
    /// The corner it was last in: at the right, at the bottom.
    static CORNER: Cell<(bool, bool)> = const { Cell::new((true, true)) };
    static SHOWN: RefCell<Option<Mini>> = const { RefCell::new(None) };
}

struct Mini {
    page: gtk::Overlay,
    frame: gtk::Box,
    drag: gtk::GestureDrag,
}

/// Its size for a picture of `shape` (width over height).
fn size_for(shape: f64) -> (i32, i32) {
    let shape = if shape.is_finite() && shape > 0.0 { shape } else { 16.0 / 9.0 };
    if shape >= 1.0 {
        (WIDTH, (f64::from(WIDTH) / shape).round() as i32)
    } else {
        ((f64::from(WIDTH) * shape).round() as i32, WIDTH)
    }
}

/// The corner nearest to a point, in a page of `size`.
fn corner_at(at: (f64, f64), size: (f64, f64)) -> (bool, bool) {
    (at.0 > size.0 / 2.0, at.1 > size.1 / 2.0)
}

fn put_in_corner(frame: &gtk::Box, (right, bottom): (bool, bool)) {
    frame.set_halign(if right { gtk::Align::End } else { gtk::Align::Start });
    frame.set_valign(if bottom { gtk::Align::End } else { gtk::Align::Start });
    frame.set_margin_start(SIDE);
    frame.set_margin_end(SIDE);
    frame.set_margin_top(TOP);
    frame.set_margin_bottom(BOTTOM);
}

/// Shows `what` in the corner; false if the window has no room for it.
pub(crate) fn show(app: &AppState, what: &impl IsA<gtk::Widget>, shape: f64) -> bool {
    hide();
    let Some(page) = AdwApplicationWindowExt::content(&app.window).and_downcast::<gtk::Overlay>() else {
        return false;
    };
    let (width, height) = size_for(shape);
    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.add_css_class("kc-mini-player");
    frame.set_overflow(gtk::Overflow::Hidden);
    frame.set_size_request(width, height);
    what.set_vexpand(true);
    frame.append(what);
    put_in_corner(&frame, CORNER.get());
    page.add_overlay(&frame);

    // On the page, not on the frame: that moves under the pointer.
    let drag = gtk::GestureDrag::new();
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    let from = std::rc::Rc::new(Cell::new((0.0, 0.0)));
    let moving = std::rc::Rc::new(Cell::new(false));
    let (moved, origin, starts) = (frame.downgrade(), from.clone(), moving.clone());
    drag.connect_drag_begin(move |drag, x, y| {
        starts.set(false);
        let (Some(frame), Some(page)) = (moved.upgrade(), drag.widget()) else { return };
        let picked = page.pick(x, y, gtk::PickFlags::DEFAULT).filter(|at| at.is_ancestor(&frame));
        // The seek bar and the buttons have drags and clicks of their own.
        let free = picked.is_some_and(|at| {
            [gtk::Scale::static_type(), gtk::Button::static_type(), gtk::Popover::static_type()]
                .iter()
                .all(|kind| !at.type_().is_a(*kind) && at.ancestor(*kind).is_none_or(|over| !over.is_ancestor(&frame)))
        });
        match frame.compute_bounds(&page).filter(|_| free) {
            Some(bounds) => origin.set((f64::from(bounds.x()), f64::from(bounds.y()))),
            None => {
                drag.set_state(gtk::EventSequenceState::Denied);
            }
        }
    });
    let (moved, origin, moves) = (frame.downgrade(), from, moving.clone());
    drag.connect_drag_update(move |drag, dx, dy| {
        let (Some(frame), Some(page)) = (moved.upgrade(), drag.widget()) else { return };
        if !moves.get() {
            if dx.hypot(dy) < DRAG_FROM {
                return;
            }
            // Now it is no click any more.
            drag.set_state(gtk::EventSequenceState::Claimed);
            moves.set(true);
        }
        let place = |from: f64, by: f64, own: i32, page: i32| (from + by).clamp(0.0, f64::from((page - own).max(0))) as i32;
        let (x, y) = origin.get();
        frame.set_halign(gtk::Align::Start);
        frame.set_valign(gtk::Align::Start);
        frame.set_margin_start(place(x, dx, frame.width(), page.width()));
        frame.set_margin_top(place(y, dy, frame.height(), page.height()));
        frame.set_margin_end(0);
        frame.set_margin_bottom(0);
    });
    let moved = frame.downgrade();
    drag.connect_drag_end(move |drag, _, _| {
        let (Some(frame), Some(page)) = (moved.upgrade(), drag.widget()) else { return };
        if !moving.replace(false) {
            return;
        }
        let middle = (
            f64::from(frame.margin_start() + frame.width() / 2),
            f64::from(frame.margin_top() + frame.height() / 2),
        );
        CORNER.set(corner_at(middle, (f64::from(page.width()), f64::from(page.height()))));
        put_in_corner(&frame, CORNER.get());
    });
    page.add_controller(drag.clone());
    SHOWN.set(Some(Mini { page, frame, drag }));
    true
}

/// Takes what is in the corner out of it.
pub(crate) fn hide() {
    if let Some(mini) = SHOWN.take() {
        crate::widgets::remove_controller_later(&mini.page, &mini.drag);
        while let Some(child) = mini.frame.first_child() {
            mini.frame.remove(&child);
        }
        mini.page.remove_overlay(&mini.frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_the_pictures_shape() {
        assert_eq!(size_for(16.0 / 9.0), (360, 203));
        assert_eq!(size_for(9.0 / 16.0), (203, 360));
        assert_eq!(size_for(0.0), (360, 203));
    }

    #[test]
    fn it_goes_to_the_nearest_corner() {
        assert_eq!(corner_at((10.0, 10.0), (1000.0, 800.0)), (false, false));
        assert_eq!(corner_at((900.0, 100.0), (1000.0, 800.0)), (true, false));
        assert_eq!(corner_at((900.0, 700.0), (1000.0, 800.0)), (true, true));
    }
}
