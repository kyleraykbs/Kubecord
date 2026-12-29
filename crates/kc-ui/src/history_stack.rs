//! Where the chat keeps the pages of older messages: a container that
//! draws its children from the bottom up, the first at the bottom and each
//! later one above the one before.
//!
//! Older messages belong above what is shown, but must not be put *before*
//! it among a parent's children: GTK then works out afresh the style of
//! every sibling after the new widget, and of everything inside them (a new
//! widget's "my parent changed" is passed on to the siblings that follow
//! it, `_gtk_css_change_for_sibling`). In one list, every page loaded
//! restyled every message already there: 0.13 ms each, 10 ms a page at 60
//! messages and 250 ms at 2000. A widget added *after* its siblings costs
//! them nothing, so each page is added last here and drawn on top.
//!
//! Only the pages near what shows are handed to GTK (see [`crate::long_list`]).

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// Where each child goes in a stack `height` high, given the children's
/// heights first to last: `(top, height)` each, the first ending at the
/// bottom and each later one ending where the one before starts.
pub(crate) fn places(heights: &[i32], height: i32) -> Vec<(i32, i32)> {
    let mut bottom = height;
    heights
        .iter()
        .map(|child| {
            bottom -= child;
            (bottom, *child)
        })
        .collect()
}

mod imp {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::long_list::{Drawn, follow};

    #[derive(Default)]
    pub struct HistoryStack {
        /// Where each page was put, first to last.
        places: RefCell<Vec<(i32, i32)>>,
        /// Pages not drawn yet.
        pub(super) new: RefCell<Vec<gtk::Widget>>,
        drawn: Rc<Drawn>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HistoryStack {
        const NAME: &'static str = "KcHistoryStack";
        type Type = super::HistoryStack;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for HistoryStack {
        fn constructed(&self) {
            self.parent_constructed();
            follow(&*self.obj(), &self.drawn);
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for HistoryStack {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (mut minimum, mut natural) = (0, 0);
            let mut next = self.obj().first_child();
            while let Some(child) = next {
                next = child.next_sibling();
                if !child.should_layout() {
                    continue;
                }
                let (child_minimum, child_natural, _, _) = child.measure(orientation, for_size);
                if orientation == gtk::Orientation::Vertical {
                    // As a list gives its rows: each its least height.
                    minimum += child_minimum;
                    natural += child_minimum;
                } else {
                    minimum = minimum.max(child_minimum);
                    natural = natural.max(child_natural);
                }
            }
            (minimum, natural, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let mut children = Vec::new();
            let mut next = self.obj().first_child();
            while let Some(child) = next {
                next = child.next_sibling();
                if child.should_layout() {
                    children.push(child);
                }
            }
            let heights: Vec<i32> = children
                .iter()
                .map(|child| child.measure(gtk::Orientation::Vertical, width).0)
                .collect();
            let places = places(&heights, height);
            for (child, (top, child_height)) in children.iter().zip(&places) {
                child.size_allocate(&gtk::Allocation::new(0, *top, width, *child_height), -1);
            }
            self.places.replace(places);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let stack = self.obj();
            let part = self.drawn.part(&*stack);
            let new = self.new.take();
            // GTK keeps what a widget drew: the first time costs the most, so
            // that is here, with the few rows of one frame, and not when a
            // fast scroll shows many pages at once.
            let ahead = gtk::Snapshot::new();
            let mut next = stack.first_child();
            for (top, height) in self.places.borrow().iter() {
                while next.as_ref().is_some_and(|child| !child.should_layout()) {
                    next = next.and_then(|child| child.next_sibling());
                }
                let Some(child) = next else { break };
                if part.touches(*top, *height) {
                    stack.snapshot_child(&child, snapshot);
                } else if new.contains(&child) {
                    stack.snapshot_child(&child, &ahead);
                }
                next = child.next_sibling();
            }
        }
    }
}

glib::wrapper! {
    pub struct HistoryStack(ObjectSubclass<imp::HistoryStack>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for HistoryStack {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryStack {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Adds `child` above everything already here: last among the
    /// children, so none of them is styled again.
    pub(crate) fn add_above(&self, child: &impl IsA<gtk::Widget>) {
        child.insert_before(self, gtk::Widget::NONE);
        self.imp().new.borrow_mut().push(child.clone().upcast());
    }

    /// Removes every child and returns them.
    pub(crate) fn clear(&self) -> Vec<gtk::Widget> {
        self.imp().new.take();
        let mut children = Vec::new();
        while let Some(child) = self.first_child() {
            child.unparent();
            children.push(child);
        }
        children
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_stack_from_the_bottom_up() {
        // Three pages of 100, 40 and 60 px in a stack exactly their height.
        assert_eq!(places(&[100, 40, 60], 200), vec![(100, 100), (60, 40), (0, 60)]);
        assert_eq!(places(&[], 50), vec![]);
        // Spare height stays above the last (oldest) page.
        assert_eq!(places(&[30, 30], 100), vec![(70, 30), (40, 30)]);
    }

    /// The point of the stack, against real widgets: a page added above is
    /// drawn above, comes last among the children, and leaves those already
    /// there exactly where they were in the tree.
    #[gtk::test]
    fn a_page_added_above_is_drawn_above_and_comes_last() {
        if !gtk::is_initialized() {
            return;
        }
        let stack = HistoryStack::new();
        let page = |height: i32| {
            let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
            page.set_size_request(50, height);
            page
        };
        let (newest, older, oldest) = (page(100), page(40), page(60));
        stack.add_above(&newest);
        stack.add_above(&older);
        let window = gtk::Window::new();
        window.set_child(Some(&stack));
        window.present();
        let run = || {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(150);
            while std::time::Instant::now() < until {
                while glib::MainContext::default().iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
        };
        run();
        stack.add_above(&oldest);
        run();
        // Last among the children; the others first, in the order added.
        assert_eq!(stack.first_child().as_ref(), Some(newest.upcast_ref::<gtk::Widget>()));
        assert_eq!(newest.next_sibling().as_ref(), Some(older.upcast_ref::<gtk::Widget>()));
        assert_eq!(stack.last_child().as_ref(), Some(oldest.upcast_ref::<gtk::Widget>()));
        // Drawn oldest on top.
        let top = |page: &gtk::Box| page.compute_bounds(&stack).map(|bounds| bounds.y() as i32);
        let height = stack.height();
        assert!(height >= 200);
        assert_eq!(top(&newest), Some(height - 100));
        assert_eq!(top(&older), Some(height - 140));
        assert_eq!(top(&oldest), Some(height - 200));
        assert_eq!(stack.measure(gtk::Orientation::Vertical, 50).0, 200);
        window.destroy();
    }
}
