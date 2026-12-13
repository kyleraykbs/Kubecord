//! Keeping the message being read in place while the chat's content
//! changes height: older messages going in above, images and embeds
//! taking their size, link previews filling in, a row being rebuilt.
//!
//! Whenever the user scrolls, the message at the top of the view and how
//! far below the top it sits are remembered (an [`Anchor`]). Whenever the
//! content's height changes, which GTK reports while laying the list out
//! and before the frame is drawn, that message's new place is worked out
//! from the rows' measured heights and the view moved to keep it where it
//! was, in the same frame. Corrected any later (an idle callback, the next
//! frame's tick) one frame showed the view pushed down and then back.

use gtk::glib;
use gtk::prelude::*;

/// The message being read and where it sits.
#[derive(Clone, Debug)]
pub(crate) struct Anchor {
    pub row: glib::WeakRef<gtk::ListBoxRow>,
    /// How far the row's top is below the top of the view (negative when
    /// it starts above it).
    pub offset: f64,
    /// Where the first row starts in the list (its padding): a row's top is
    /// this plus the heights of the rows above it.
    pub base: f64,
    /// The scrolled window's width less the list's, to know the list's new
    /// width from the window's while the window is being resized.
    pub margin: i32,
}

/// What the view does when the content's height changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    /// A message jumped to is kept in the middle (handled where the jump is).
    Pinned,
    /// Following the newest messages: stay at the bottom.
    Bottom,
    /// Keep the message being read where it is.
    Anchor,
    /// Nothing to keep.
    Free,
}

/// Which hold applies. A jump wins, then following the bottom, then the
/// message being read.
pub(crate) fn hold(pinned: bool, at_bottom: bool, anchored: bool) -> Hold {
    if pinned {
        Hold::Pinned
    } else if at_bottom {
        Hold::Bottom
    } else if anchored {
        Hold::Anchor
    } else {
        Hold::Free
    }
}

/// Where the view goes so a row stays `offset` below its top: the row's top
/// (`base` plus the heights above it) less `offset`, kept within the
/// scrollable range `lower..=highest`.
pub(crate) fn anchored_value(
    base: f64,
    heights_above: impl IntoIterator<Item = f64>,
    offset: f64,
    lower: f64,
    highest: f64,
) -> f64 {
    let top = base + heights_above.into_iter().sum::<f64>();
    (top - offset).clamp(lower, highest.max(lower))
}

/// The heights the list gives its visible rows above `target` at `width`,
/// as it lays them out (each row's minimum height for that width). None
/// when `target` is not in the list.
fn heights_above(list: &gtk::ListBox, target: &gtk::ListBoxRow, width: i32) -> Option<Vec<f64>> {
    let mut heights = Vec::new();
    let mut child = list.first_child();
    while let Some(widget) = child {
        if widget == *target.upcast_ref::<gtk::Widget>() {
            return Some(heights);
        }
        if widget.is_visible() && widget.is_child_visible() {
            heights.push(f64::from(widget.measure(gtk::Orientation::Vertical, width).0));
        }
        child = widget.next_sibling();
    }
    None
}

/// The message at the top of the view at `value` (the first row whose
/// bottom is below it), from the list as laid out now.
pub(crate) fn record(list: &gtk::ListBox, scroll: &gtk::ScrolledWindow, value: f64) -> Option<Anchor> {
    let width = list.width();
    if width <= 0 {
        return None;
    }
    // Where the rows start: the first one's top as laid out. A row's top is
    // that plus the heights of the rows above it (they share their
    // margins). Taken from the layout, not by measuring the rows now: a row
    // above may have changed size since the frame was laid out, and its new
    // height paired with the old places put one frame wrong.
    let mut base = None;
    let mut child = list.first_child();
    while let Some(widget) = child {
        if let Some(row) = widget.downcast_ref::<gtk::ListBoxRow>()
            && row.is_visible()
            && row.is_child_visible()
            && let Some(bounds) = row.compute_bounds(list)
        {
            let top = f64::from(bounds.y());
            let base = *base.get_or_insert(top);
            if top + f64::from(bounds.height()) > value {
                return Some(Anchor {
                    row: row.downgrade(),
                    offset: top - value,
                    base,
                    margin: scroll.width() - width,
                });
            }
        }
        child = widget.next_sibling();
    }
    None
}

/// Where the view must be for `anchor`'s row to stay in its place, worked
/// out from the rows' sizes now (valid while the list is being laid out,
/// before the rows have their new places). None when the row is gone.
pub(crate) fn value_for(anchor: &Anchor, list: &gtk::ListBox, scroll: &gtk::ScrolledWindow) -> Option<f64> {
    let row = anchor.row.upgrade()?;
    let width = scroll.width() - anchor.margin;
    if width <= 0 {
        return None;
    }
    let heights = heights_above(list, &row, width)?;
    let adjustment = scroll.vadjustment();
    Some(anchored_value(
        anchor.base,
        heights,
        anchor.offset,
        adjustment.lower(),
        adjustment.upper() - adjustment.page_size(),
    ))
}

/// The chat's anchor and what it needs to stay right.
#[derive(Default)]
pub(crate) struct Keeper {
    anchor: Option<Anchor>,
    /// The scroll value the anchor's offset is for.
    at: f64,
    /// To be taken again from the next frame painted (the view moved).
    stale: bool,
    /// The view is being moved to keep the anchor, not by the user.
    holding: bool,
}

impl Keeper {
    /// The view is being moved to keep the anchor (not by the user).
    pub(crate) fn holding(&self) -> bool {
        self.holding
    }

    /// The anchor, if its row is still there.
    pub(crate) fn anchor(&self) -> Option<&Anchor> {
        self.anchor.as_ref().filter(|anchor| anchor.row.upgrade().is_some())
    }

    /// Forgets the anchor (a different list is shown).
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The view's value changed. By the user (or GTK): the row being read
    /// moved by as much, and is taken again after the next paint. While
    /// [`Keeper::hold_to`] moves it: nothing to follow.
    pub(crate) fn value_changed(&mut self, value: f64) {
        if !self.holding {
            if let Some(anchor) = self.anchor.as_mut() {
                anchor.offset -= value - self.at;
            }
            self.stale = true;
        }
        self.at = value;
    }

    /// After a frame is painted (places valid): takes the row at the top
    /// again if the view moved since.
    pub(crate) fn painted(&mut self, list: &gtk::ListBox, scroll: &gtk::ScrolledWindow) {
        if std::mem::replace(&mut self.stale, false) {
            let value = scroll.vadjustment().value();
            if let Some(anchor) = record(list, scroll, value) {
                self.anchor = Some(anchor);
                self.at = value;
            }
        }
    }

    /// Before rows change: an anchor already held stays (its offset follows
    /// every scroll; taken again between a change and its layout, old
    /// places would mix with new heights). One is taken only when there is
    /// none.
    pub(crate) fn ensure(&mut self, list: &gtk::ListBox, scroll: &gtk::ScrolledWindow) {
        if self.anchor().is_some() {
            return;
        }
        let value = scroll.vadjustment().value();
        if let Some(anchor) = record(list, scroll, value) {
            self.anchor = Some(anchor);
            self.at = value;
            self.stale = false;
        }
    }

    /// `old` was replaced by `new`: if it was the row being read, the new
    /// one is, at the same place.
    pub(crate) fn replaced(&mut self, old: &gtk::ListBoxRow, new: &gtk::ListBoxRow) {
        if let Some(anchor) = self.anchor.as_mut()
            && anchor.row.upgrade().is_none_or(|row| row == *old)
        {
            anchor.row = new.downgrade();
        }
    }

    /// Where the view must go to keep the row being read in place (asked
    /// while the list is laid out).
    pub(crate) fn wanted(&self, list: &gtk::ListBox, scroll: &gtk::ScrolledWindow) -> Option<f64> {
        value_for(self.anchor()?, list, scroll)
    }

    /// Where the view must be for the row being read to be where it was,
    /// from the places as laid out (valid after layout, before painting).
    /// None when it is not laid out.
    pub(crate) fn laid_out(&self, list: &gtk::ListBox, scroll: &gtk::ScrolledWindow) -> Option<f64> {
        let anchor = self.anchor()?;
        let row = anchor.row.upgrade()?;
        if !row.is_mapped() || row.height() <= 0 {
            return None;
        }
        let top = f64::from(row.compute_bounds(list)?.y());
        let adjustment = scroll.vadjustment();
        let highest = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        Some((top - anchor.offset).clamp(adjustment.lower(), highest))
    }

    /// Moves the view to `value` to keep the anchor (not a user scroll).
    pub(crate) fn hold_to(keeper: &std::cell::RefCell<Self>, adjustment: &gtk::Adjustment, value: f64) {
        keeper.borrow_mut().holding = true;
        adjustment.set_value(value);
        let mut keeper = keeper.borrow_mut();
        keeper.holding = false;
        keeper.at = adjustment.value();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jump_wins_then_the_bottom_then_the_message_being_read() {
        assert_eq!(hold(true, true, true), Hold::Pinned);
        assert_eq!(hold(false, true, true), Hold::Bottom);
        assert_eq!(hold(false, false, true), Hold::Anchor);
        assert_eq!(hold(false, false, false), Hold::Free);
    }

    #[test]
    fn older_messages_above_move_the_view_by_exactly_their_height() {
        // Reading the row after 3 rows of 40 px (top 120), 10 px into it.
        let before = anchored_value(0.0, [40.0, 40.0, 40.0], -10.0, 0.0, 10_000.0);
        assert_eq!(before, 130.0);
        // A page of 20 rows of 74 px goes in above.
        let mut above = vec![74.0; 20];
        above.extend([40.0, 40.0, 40.0]);
        let after = anchored_value(0.0, above, -10.0, 0.0, 10_000.0);
        assert_eq!(after - before, 20.0 * 74.0);
    }

    #[test]
    fn a_row_above_growing_later_moves_the_view_with_it() {
        // An image above finishing loading: 40 px to 300 px.
        let before = anchored_value(8.0, [40.0, 40.0], 0.0, 0.0, 10_000.0);
        let after = anchored_value(8.0, [300.0, 40.0], 0.0, 0.0, 10_000.0);
        assert_eq!(after - before, 260.0);
    }

    #[test]
    fn rows_below_changing_leave_the_view_alone() {
        // Only what is above the row counts: a row below growing (the
        // list's total height changing) does not move what is read.
        let before = anchored_value(0.0, [50.0, 60.0], 5.0, 0.0, 10_000.0);
        let after = anchored_value(0.0, [50.0, 60.0], 5.0, 0.0, 20_000.0);
        assert_eq!(before, after);
    }

    #[test]
    fn the_view_stays_within_what_can_be_scrolled() {
        assert_eq!(anchored_value(0.0, [10.0], 50.0, 0.0, 1000.0), 0.0);
        assert_eq!(anchored_value(0.0, [5000.0], 0.0, 0.0, 1000.0), 1000.0);
        // Content shorter than the view: only the top.
        assert_eq!(anchored_value(0.0, [5000.0], 0.0, 0.0, -20.0), 0.0);
    }

    /// The chat's whole mechanism against a real list, checked on every
    /// frame painted: the row being read never shows out of place while
    /// rows go in above, a row is replaced before it is laid out, a row
    /// above grows, and after the user scrolls (their scroll is kept).
    #[gtk::test]
    fn the_row_being_read_holds_in_every_painted_frame() {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;
        // Without a display (a sandboxed build) GTK does not start: skip.
        if !gtk::is_initialized() {
            return;
        }
        // Set up as the chat's list is, the keyboard in a message box
        // below it (a focused row being removed would scroll the list to
        // the next one, which the chat avoids where it replaces rows).
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_valign(gtk::Align::End);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&list));
        scroll.set_vexpand(true);
        let composer = gtk::Entry::new();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&scroll);
        column.append(&composer);
        let window = gtk::Window::new();
        window.set_default_size(320, 280);
        window.set_child(Some(&column));
        let row = |text: &str| {
            let label = gtk::Label::new(Some(text));
            label.set_wrap(true);
            let row = gtk::ListBoxRow::new();
            row.set_activatable(false);
            row.set_selectable(false);
            row.set_child(Some(&label));
            row
        };
        for index in 0..30 {
            list.append(&row(&format!("Message {index} with enough words in it to wrap onto a second line here")));
        }
        // Wired as the chat wires it.
        let keeper: Rc<RefCell<Keeper>> = Rc::default();
        let adjustment = scroll.vadjustment();
        {
            let keeper = keeper.clone();
            adjustment.connect_value_changed(move |adjustment| keeper.borrow_mut().value_changed(adjustment.value()));
        }
        {
            let (keeper, list, scroll) = (keeper.clone(), list.clone(), scroll.clone());
            adjustment.connect_changed(move |adjustment| {
                let wanted = keeper.borrow().wanted(&list, &scroll);
                if let Some(wanted) = wanted
                    && (wanted - adjustment.value()).abs() > 0.5
                {
                    Keeper::hold_to(&keeper, adjustment, wanted);
                }
            });
        }
        window.present();
        composer.grab_focus();
        let clock = window.frame_clock().expect("a frame clock");
        {
            let (keeper, list, scroll) = (keeper.clone(), list.clone(), scroll.clone());
            clock.connect_after_paint(move |_| keeper.borrow_mut().painted(&list, &scroll));
        }
        // Frames come on the frame clock: run the loop for a while.
        let settle = || {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(300);
            while std::time::Instant::now() < until {
                while gtk::glib::MainContext::default().iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
        };
        settle();
        adjustment.set_value(400.0);
        settle();

        // A message on screen, and where it should stay.
        let watched = list.row_at_index(12).expect("a row");
        let offset = |list: &gtk::ListBox, scroll: &gtk::ScrolledWindow| {
            f64::from(watched.compute_bounds(list).unwrap().y()) - scroll.vadjustment().value()
        };
        let expected = Rc::new(Cell::new(offset(&list, &scroll)));
        let worst = Rc::new(Cell::new(0.0f64));
        {
            let (list, scroll, expected, worst, watched) =
                (list.clone(), scroll.clone(), expected.clone(), worst.clone(), watched.clone());
            clock.connect_after_paint(move |_| {
                if let Some(bounds) = watched.compute_bounds(&list) {
                    let off = (f64::from(bounds.y()) - scroll.vadjustment().value() - expected.get()).abs();
                    worst.set(worst.get().max(off));
                }
            });
        }
        let check = |what: &str| {
            assert!(worst.get() < 1.0, "{what}: a frame showed the row {:.0} px out of place", worst.get());
        };

        // Older messages go in above.
        keeper.borrow_mut().ensure(&list, &scroll);
        let old_first = list.row_at_index(0).unwrap();
        for index in 0..10 {
            list.insert(&row(&format!("Older {index}\nwith\nthree lines")), index);
        }
        // The old first message is rebuilt (it now has one above it)
        // before the list is laid out, as regrouping does.
        keeper.borrow_mut().ensure(&list, &scroll);
        let rebuilt = row("Message 0, rebuilt\nnow taller than it was");
        list.remove(&old_first);
        list.insert(&rebuilt, 10);
        keeper.borrow_mut().replaced(&old_first, &rebuilt);
        settle();
        check("older messages and a rebuilt row");

        // A row above grows, as an image finishing loading does.
        list.row_at_index(3).unwrap().set_size_request(-1, 400);
        settle();
        check("a row above growing");

        // The user scrolls down a little; the new place is kept through
        // the next change rather than undone.
        adjustment.set_value(adjustment.value() + 50.0);
        settle();
        expected.set(offset(&list, &scroll));
        // (The frames of the scroll itself moved the row, as they should.)
        worst.set(0.0);
        for index in 0..5 {
            list.insert(&row(&format!("Even older {index}")), index);
        }
        settle();
        check("rows going in after the user scrolled");

        // The rare one (seen at 144 Hz): a row above changes size (a text
        // view finishing its wrapping, an image arriving) after a frame was
        // laid out, and the anchor is taken again from that frame (after
        // its paint, as the user scrolled) before the next layout. Its
        // place must come from the frame as laid out, not mixed with the
        // row's new, not yet laid out, size.
        adjustment.set_value(adjustment.value() + 30.0);
        settle();
        expected.set(offset(&list, &scroll));
        worst.set(0.0);
        list.row_at_index(2).unwrap().set_size_request(-1, 260);
        adjustment.set_value(adjustment.value() + 1.0);
        expected.set(expected.get() - 1.0);
        keeper.borrow_mut().painted(&list, &scroll);
        settle();
        check("a row above resized before the anchor was taken again");
        window.destroy();
    }
}
