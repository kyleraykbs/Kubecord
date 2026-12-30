//! Keeping the message being read in place while the chat's content
//! changes height: older messages going in above, images and embeds
//! taking their size, link previews filling in, a row being rebuilt.
//!
//! Whenever the user scrolls, the message at the top of the view and how
//! far below the top it sits are remembered (an [`Anchor`]). After every
//! layout, before the frame is painted, [`settle`] looks at where that
//! message was really put and moves the view so it shows where it was;
//! GTK then places the list again before painting, so no frame shows it
//! anywhere else.
//!
//! The view is never moved from the adjustment's `changed` signal. GTK's
//! viewport emits it at the end of its own allocation, after placing the
//! list for the old value, and drops the re-placement a new value asks for
//! there: the value is right but the list is drawn where it was, until
//! something else moves it (a frame later, mid-scroll). That showed as a
//! frame or two out of place whenever a row changed height. Measuring a
//! row's place from the value, rather than from where it is in the window,
//! cannot see it, so the tests here and the scroll audit measure the
//! latter.

use gtk::glib;
use gtk::prelude::*;

/// The message being read and where it sits.
#[derive(Clone, Debug)]
pub(crate) struct Anchor {
    pub row: glib::WeakRef<gtk::ListBoxRow>,
    /// How far the row's top is below the top of the view (negative when
    /// it starts above it).
    pub offset: f64,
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

/// Where the view goes so a row whose top is at `top` in the content stays
/// `offset` below the view's top, kept within the scrollable range
/// `lower..=highest`.
pub(crate) fn anchored_value(top: f64, offset: f64, lower: f64, highest: f64) -> f64 {
    (top - offset).clamp(lower, highest.max(lower))
}

/// Whether content whose top is drawn at `drawn_top` in the view is where
/// the scroll `value` says (GTK places it at a whole pixel, the value's
/// fraction dropped).
pub(crate) fn drawn_at(drawn_top: f64, value: f64) -> bool {
    (drawn_top + value).abs() < 1.0
}

/// The viewport GTK put between `scroll` and its child.
fn viewport_of(scroll: &gtk::ScrolledWindow) -> Option<gtk::Viewport> {
    scroll.child().and_downcast::<gtk::Viewport>()
}

/// What is scrolled: its top is position 0 of the adjustment.
fn content_of(scroll: &gtk::ScrolledWindow) -> Option<gtk::Widget> {
    viewport_of(scroll)?.child()
}

/// Whether the content is drawn where the scroll value says. False while a
/// value set during the viewport's allocation has not moved it.
pub(crate) fn placed(scroll: &gtk::ScrolledWindow) -> bool {
    let Some(viewport) = viewport_of(scroll) else {
        return true;
    };
    let Some(content) = viewport.child() else {
        return true;
    };
    if !content.is_mapped() {
        return true;
    }
    let Some(bounds) = content.compute_bounds(&viewport) else {
        return true;
    };
    let top = f64::from(bounds.y()) - f64::from(content.margin_top());
    drawn_at(top, scroll.vadjustment().value())
}

/// The message at the top of the view at `value` (the first row whose
/// bottom is below it), from the rows as laid out now: `count` rows,
/// oldest first, `row_at` giving each.
pub(crate) fn record(
    count: usize,
    row_at: &dyn Fn(usize) -> gtk::ListBoxRow,
    scroll: &gtk::ScrolledWindow,
    value: f64,
) -> Option<Anchor> {
    let content = content_of(scroll)?;
    // Rows are in order down the content: the first whose bottom is below
    // the top of the view, found by halving.
    let bottom = |index: usize| -> Option<(f64, f64)> {
        let row = row_at(index);
        if !row.is_visible() || !row.is_child_visible() {
            return None;
        }
        let bounds = row.compute_bounds(&content)?;
        Some((f64::from(bounds.y()), f64::from(bounds.y() + bounds.height())))
    };
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = (low + high) / 2;
        match bottom(middle) {
            Some((_, end)) if end <= value => low = middle + 1,
            _ => high = middle,
        }
    }
    (low..count).find_map(|index| {
        let (top, _) = bottom(index)?;
        Some(Anchor { row: row_at(index).downgrade(), offset: top - value })
    })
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
    /// The content's height or the view's changed since the last settle.
    resized: bool,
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

    /// Holds `row`, laid out now, with its top `offset` below the view's.
    pub(crate) fn hold_row(&mut self, row: &gtk::ListBoxRow, offset: f64, value: f64) {
        self.anchor = Some(Anchor { row: row.downgrade(), offset });
        self.at = value;
        self.stale = false;
    }

    /// Forgets the anchor (a different list is shown).
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The content's height or the view's changed (the adjustment's
    /// `changed`): the next [`settle`] keeps the bottom if it is followed.
    pub(crate) fn resized(&mut self) {
        self.resized = true;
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
    pub(crate) fn painted(
        &mut self,
        count: usize,
        row_at: &dyn Fn(usize) -> gtk::ListBoxRow,
        scroll: &gtk::ScrolledWindow,
    ) {
        if std::mem::replace(&mut self.stale, false) {
            let value = scroll.vadjustment().value();
            if let Some(anchor) = record(count, row_at, scroll, value) {
                self.anchor = Some(anchor);
                self.at = value;
            }
        }
    }

    /// Before rows change: an anchor already held stays (its offset follows
    /// every scroll; taken again between a change and its layout, old
    /// places would mix with new rows). One is taken only when there is
    /// none.
    pub(crate) fn ensure(
        &mut self,
        count: usize,
        row_at: &dyn Fn(usize) -> gtk::ListBoxRow,
        scroll: &gtk::ScrolledWindow,
    ) {
        if self.anchor().is_some() {
            return;
        }
        let value = scroll.vadjustment().value();
        if let Some(anchor) = record(count, row_at, scroll, value) {
            self.anchor = Some(anchor);
            self.at = value;
            self.stale = false;
        }
    }

    /// Where the view must be for the row being read to be where it was,
    /// from the places as laid out (valid after layout, before painting).
    /// None when it is not laid out.
    pub(crate) fn laid_out(&self, scroll: &gtk::ScrolledWindow) -> Option<f64> {
        let anchor = self.anchor()?;
        let row = anchor.row.upgrade()?;
        if !row.is_mapped() || row.height() <= 0 {
            return None;
        }
        let top = f64::from(row.compute_bounds(&content_of(scroll)?)?.y());
        let adjustment = scroll.vadjustment();
        let highest = adjustment.upper() - adjustment.page_size();
        Some(anchored_value(top, anchor.offset, adjustment.lower(), highest))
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

/// Puts the view right for the frame about to be painted. To be called
/// after every layout (GTK's own done), before the paint: from the frame
/// clock's `layout`, connected once the window is realized.
///
/// Following the bottom (`how` is [`Hold::Bottom`]) and the content or the
/// view changed height: the view goes to the bottom. Reading a message
/// ([`Hold::Anchor`]): it goes where that message is where it was. Then, if
/// the content is not drawn where the value says, the viewport is told to
/// place it again. Whatever was changed, GTK lays out once more before
/// painting. Returns how far the view was moved.
pub(crate) fn settle(keeper: &std::cell::RefCell<Keeper>, scroll: &gtk::ScrolledWindow, how: Hold) -> f64 {
    let adjustment = scroll.vadjustment();
    let resized = std::mem::replace(&mut keeper.borrow_mut().resized, false);
    let wanted = match how {
        Hold::Bottom if resized => Some((adjustment.upper() - adjustment.page_size()).max(adjustment.lower())),
        Hold::Anchor => keeper.borrow().laid_out(scroll),
        Hold::Bottom | Hold::Pinned | Hold::Free => None,
    };
    let mut moved = 0.0;
    if let Some(wanted) = wanted {
        let by = wanted - adjustment.value();
        if by.abs() > 0.5 {
            Keeper::hold_to(keeper, &adjustment, wanted);
            moved = by;
        }
    }
    if !placed(scroll)
        && let Some(viewport) = viewport_of(scroll)
    {
        viewport.queue_allocate();
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[test]
    fn a_jump_wins_then_the_bottom_then_the_message_being_read() {
        assert_eq!(hold(true, true, true), Hold::Pinned);
        assert_eq!(hold(false, true, true), Hold::Bottom);
        assert_eq!(hold(false, false, true), Hold::Anchor);
        assert_eq!(hold(false, false, false), Hold::Free);
    }

    #[test]
    fn older_messages_above_move_the_view_by_exactly_their_height() {
        // Reading a row whose top is at 120, 10 px into it.
        let before = anchored_value(120.0, -10.0, 0.0, 10_000.0);
        assert_eq!(before, 130.0);
        // A page of 20 rows of 74 px goes in above: its top moves down.
        let after = anchored_value(120.0 + 20.0 * 74.0, -10.0, 0.0, 10_000.0);
        assert_eq!(after - before, 20.0 * 74.0);
    }

    #[test]
    fn a_row_above_changing_height_moves_the_view_with_it() {
        // An image above finishing loading (40 px to 300 px), and a row
        // above settling smaller (58 px to 24 px).
        let before = anchored_value(88.0, 0.0, 0.0, 10_000.0);
        assert_eq!(anchored_value(88.0 + 260.0, 0.0, 0.0, 10_000.0) - before, 260.0);
        assert_eq!(anchored_value(88.0 - 34.0, 0.0, 0.0, 10_000.0) - before, -34.0);
    }

    #[test]
    fn the_view_stays_within_what_can_be_scrolled() {
        assert_eq!(anchored_value(10.0, 50.0, 0.0, 1000.0), 0.0);
        assert_eq!(anchored_value(5000.0, 0.0, 0.0, 1000.0), 1000.0);
        // Content shorter than the view: only the top.
        assert_eq!(anchored_value(5000.0, 0.0, 0.0, -20.0), 0.0);
    }

    #[test]
    fn content_is_drawn_at_the_whole_pixel_of_the_value() {
        // GTK drops the value's fraction when it places the content.
        assert!(drawn_at(-100.0, 100.0));
        assert!(drawn_at(-100.0, 100.9));
        assert!(drawn_at(0.0, 0.0));
        // Placed for another value: even one row's settling is seen.
        assert!(!drawn_at(-100.0, 134.0));
        assert!(!drawn_at(-134.0, 100.0));
        assert!(!drawn_at(-100.0, 4600.0));
    }

    /// A list set up and wired as the chat's is, in a window on screen.
    struct Bench {
        window: gtk::Window,
        list: gtk::ListBox,
        scroll: gtk::ScrolledWindow,
        keeper: Rc<RefCell<Keeper>>,
        /// Following the bottom (the chat's `at_bottom`).
        at_bottom: Rc<Cell<bool>>,
        /// Frames painted with the content not where the value says.
        misplaced: Rc<Cell<u32>>,
        /// Layouts GTK finished with the content not where the value says
        /// (before [`settle`] put it right).
        dropped: Rc<Cell<u32>>,
    }

    fn row(text: &str) -> gtk::ListBoxRow {
        let label = gtk::Label::new(Some(text));
        label.set_wrap(true);
        let row = gtk::ListBoxRow::new();
        row.set_activatable(false);
        row.set_selectable(false);
        row.set_child(Some(&label));
        row
    }

    impl Bench {
        /// None without a display (a sandboxed build): GTK does not start.
        fn new(rows: usize) -> Option<Self> {
            if !gtk::is_initialized() {
                return None;
            }
            // The keyboard in a message box below the list (a focused row
            // being removed would scroll the list to the next one, which
            // the chat avoids where it replaces rows).
            let list = gtk::ListBox::new();
            list.set_selection_mode(gtk::SelectionMode::None);
            let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
            spacer.set_vexpand(true);
            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content.append(&spacer);
            content.append(&list);
            content.set_margin_bottom(4);
            let scroll = gtk::ScrolledWindow::new();
            scroll.set_child(Some(&content));
            scroll.set_vexpand(true);
            let composer = gtk::Entry::new();
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            column.append(&scroll);
            column.append(&composer);
            let window = gtk::Window::new();
            window.set_default_size(320, 280);
            window.set_child(Some(&column));
            for index in 0..rows {
                list.append(&row(&format!("Message {index} with enough words in it to wrap onto a second line here")));
            }
            let keeper: Rc<RefCell<Keeper>> = Rc::default();
            let at_bottom = Rc::new(Cell::new(false));
            let adjustment = scroll.vadjustment();
            {
                let keeper = keeper.clone();
                adjustment.connect_value_changed(move |adjustment| keeper.borrow_mut().value_changed(adjustment.value()));
            }
            {
                let keeper = keeper.clone();
                adjustment.connect_changed(move |_| keeper.borrow_mut().resized());
            }
            window.present();
            composer.grab_focus();
            let clock = window.frame_clock().expect("a frame clock");
            let misplaced = Rc::new(Cell::new(0));
            let dropped = Rc::new(Cell::new(0));
            {
                let (keeper, scroll, at_bottom, dropped) = (keeper.clone(), scroll.clone(), at_bottom.clone(), dropped.clone());
                clock.connect_layout(move |_| {
                    if !placed(&scroll) {
                        dropped.set(dropped.get() + 1);
                    }
                    let anchored = keeper.borrow().anchor().is_some();
                    settle(&keeper, &scroll, hold(false, at_bottom.get(), anchored));
                });
            }
            {
                let (keeper, list, scroll, misplaced) = (keeper.clone(), list.clone(), scroll.clone(), misplaced.clone());
                clock.connect_after_paint(move |_| {
                    if !placed(&scroll) {
                        misplaced.set(misplaced.get() + 1);
                    }
                    keeper.borrow_mut().painted(list.observe_children().n_items() as usize, &|index| list.row_at_index(index as i32).unwrap(), &scroll);
                });
            }
            let bench = Self { window, list, scroll, keeper, at_bottom, misplaced, dropped };
            bench.run();
            Some(bench)
        }

        /// Frames come on the frame clock: runs the loop for a while.
        fn run(&self) {
            crate::steady::run(300);
        }

        /// Where `row`'s top is in the window's view, as drawn: from where
        /// GTK put it, not from the scroll value.
        fn on_screen(&self, row: &gtk::ListBoxRow) -> f64 {
            f64::from(row.compute_bounds(&self.scroll).expect("the row is laid out").y())
        }

        /// Watches `row` on every painted frame from now: the furthest it
        /// shows from `expected`.
        fn watch(&self, row: &gtk::ListBoxRow, expected: &Rc<Cell<f64>>) -> Rc<Cell<f64>> {
            let worst = Rc::new(Cell::new(0.0f64));
            let (row, scroll, expected, seen) = (row.clone(), self.scroll.clone(), expected.clone(), worst.clone());
            self.window.frame_clock().expect("a frame clock").connect_after_paint(move |_| {
                if let Some(bounds) = row.compute_bounds(&scroll) {
                    seen.set(seen.get().max((f64::from(bounds.y()) - expected.get()).abs()));
                }
            });
            worst
        }
    }

    /// The chat's whole mechanism against a real list, checked on every
    /// frame painted, by where the row is really drawn: the row being read
    /// never shows out of place while rows go in above, a row is rebuilt
    /// before it is laid out, rows above grow and shrink, and after the
    /// user scrolls (their scroll is kept).
    #[gtk::test]
    fn the_row_being_read_holds_in_every_painted_frame() {
        let Some(bench) = Bench::new(30) else {
            return;
        };
        let (list, scroll, keeper) = (&bench.list, &bench.scroll, &bench.keeper);
        let adjustment = scroll.vadjustment();
        adjustment.set_value(400.0);
        bench.run();

        // A message on screen, and where it should stay.
        let watched = list.row_at_index(12).expect("a row");
        let expected = Rc::new(Cell::new(bench.on_screen(&watched)));
        let worst = bench.watch(&watched, &expected);
        let check = |what: &str| {
            assert!(worst.get() < 1.0, "{what}: a frame showed the row {:.0} px out of place", worst.get());
            assert_eq!(bench.misplaced.get(), 0, "{what}: a frame showed the list placed for another scroll value");
        };

        // Older messages go in above.
        keeper.borrow_mut().ensure(list.observe_children().n_items() as usize, &|index| list.row_at_index(index as i32).unwrap(), scroll);
        let old_first = list.row_at_index(0).unwrap();
        for index in 0..10 {
            list.insert(&row(&format!("Older {index}\nwith\nthree lines")), index);
        }
        // The old first message is rebuilt (it now has one above it)
        // before the list is laid out, as regrouping does: the row stays
        // and takes new content.
        keeper.borrow_mut().ensure(list.observe_children().n_items() as usize, &|index| list.row_at_index(index as i32).unwrap(), scroll);
        let rebuilt = row("Message 0, rebuilt\nnow taller than it was");
        let content = rebuilt.child();
        rebuilt.set_child(gtk::Widget::NONE);
        old_first.set_child(content.as_ref());
        bench.run();
        check("older messages and a rebuilt row");

        // A row above grows, as an image finishing loading does.
        list.row_at_index(3).unwrap().set_size_request(-1, 400);
        bench.run();
        check("a row above growing");

        // A row above shrinks, as text settling its wrapping does (with
        // nothing else moving the view that frame).
        list.row_at_index(3).unwrap().set_size_request(-1, 366);
        bench.run();
        check("a row above shrinking");

        // Several rows above change in frames that follow each other.
        for (index, height) in [(1, 90), (5, 120), (2, 60), (1, 30)] {
            list.row_at_index(index).unwrap().set_size_request(-1, height);
            for _ in 0..3 {
                while gtk::glib::MainContext::default().iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
        }
        bench.run();
        check("rows above changing in consecutive frames");

        // The user scrolls down a little; the new place is kept through
        // the next change rather than undone.
        adjustment.set_value(adjustment.value() + 50.0);
        bench.run();
        expected.set(bench.on_screen(&watched));
        // (The frames of the scroll itself moved the row, as they should.)
        worst.set(0.0);
        for index in 0..5 {
            list.insert(&row(&format!("Even older {index}")), index);
        }
        bench.run();
        check("rows going in after the user scrolled");

        // Scrolling in the very frame a row above changes (a glide under
        // way while an image arrives): the row moves by the scroll alone.
        list.row_at_index(4).unwrap().set_size_request(-1, 200);
        adjustment.set_value(adjustment.value() + 7.0);
        expected.set(expected.get() - 7.0);
        bench.run();
        check("a scroll and a row above growing in one frame");

        // The rare one (seen at 144 Hz): a row above changes size after a
        // frame was laid out, and the anchor is taken again from that
        // frame (after its paint, as the user scrolled) before the next
        // layout.
        adjustment.set_value(adjustment.value() + 30.0);
        bench.run();
        expected.set(bench.on_screen(&watched));
        worst.set(0.0);
        list.row_at_index(2).unwrap().set_size_request(-1, 260);
        adjustment.set_value(adjustment.value() + 1.0);
        expected.set(expected.get() - 1.0);
        keeper.borrow_mut().painted(list.observe_children().n_items() as usize, &|index| list.row_at_index(index as i32).unwrap(), scroll);
        bench.run();
        check("a row above resized before the anchor was taken again");
        bench.window.destroy();
    }

    /// Why the view is never moved from the adjustment's `changed`: GTK
    /// takes the value but leaves the list drawn for the old one. This is
    /// what showed as a frame out of place; [`settle`] has the list placed
    /// again before the frame is painted.
    #[gtk::test]
    fn a_value_set_while_the_list_is_laid_out_never_reaches_the_screen_misplaced() {
        let Some(bench) = Bench::new(30) else {
            return;
        };
        let adjustment = bench.scroll.vadjustment();
        adjustment.set_value(300.0);
        bench.run();
        assert_eq!(bench.dropped.get(), 0);
        // Something moves the view from `changed`, as the chat once did.
        let once = Rc::new(Cell::new(true));
        {
            let once = once.clone();
            adjustment.connect_changed(move |adjustment| {
                if once.replace(false) {
                    adjustment.set_value(adjustment.value() + 120.0);
                }
            });
        }
        bench.list.row_at_index(20).unwrap().set_size_request(-1, 300);
        bench.run();
        assert!(!once.get(), "the content changed height");
        assert_eq!(adjustment.value(), 420.0);
        assert!(bench.dropped.get() > 0, "GTK placed the list for the new value by itself: this guard may go");
        assert_eq!(bench.misplaced.get(), 0, "a frame was painted with the list placed for the old value");
        assert!(placed(&bench.scroll));
        bench.window.destroy();
    }

    /// Following the newest messages: every painted frame shows the end of
    /// the list at the bottom of the view while messages arrive and rows
    /// change height, and scrolling up a little is not undone.
    #[gtk::test]
    fn the_bottom_is_followed_in_every_painted_frame() {
        let Some(bench) = Bench::new(30) else {
            return;
        };
        let (list, scroll) = (&bench.list, &bench.scroll);
        let adjustment = scroll.vadjustment();
        adjustment.set_value(adjustment.upper() - adjustment.page_size());
        bench.at_bottom.set(true);
        bench.run();
        // How far the end of the content is drawn from the view's bottom.
        let gap = {
            let scroll = scroll.clone();
            move || {
                let content = content_of(&scroll).expect("content");
                let bounds = content.compute_bounds(&scroll).expect("laid out");
                f64::from(bounds.y() + bounds.height()) + f64::from(content.margin_bottom()) - f64::from(scroll.height())
            }
        };
        let worst = Rc::new(Cell::new(0.0f64));
        {
            let (gap, worst) = (gap.clone(), worst.clone());
            bench.window.frame_clock().expect("a frame clock").connect_after_paint(move |_| {
                worst.set(worst.get().max(gap().abs()));
            });
        }
        for index in 0..4 {
            list.append(&row(&format!("New message {index}\nof two lines")));
            for _ in 0..2 {
                while gtk::glib::MainContext::default().iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
        }
        list.row_at_index(31).unwrap().set_size_request(-1, 220);
        bench.run();
        list.row_at_index(31).unwrap().set_size_request(-1, 80);
        bench.run();
        assert!(worst.get() < 1.0, "a frame showed the newest message {:.0} px from the bottom", worst.get());
        assert_eq!(bench.misplaced.get(), 0);

        // A small scroll up while still counted as following is the
        // user's: nothing changed height, so it stays.
        let bottom = adjustment.value();
        adjustment.set_value(bottom - 20.0);
        bench.run();
        assert_eq!(adjustment.value(), bottom - 20.0);
        bench.window.destroy();
    }
}
