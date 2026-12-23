//! A container that keeps its child at the start edge, no wider than a limit.
//!
//! `AdwClamp` did this, but passed on a question GTK asks of anything not
//! filling its place: how wide it would be at a given height. A wrapping
//! label answers by laying its text out again at one width after another,
//! and a card of them does so for each: a channel of large embeds took 2 s
//! for one frame. A card's width does not follow from its height, so here
//! the answer is the same for every height.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct MaxWidth {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) most: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MaxWidth {
        const NAME: &'static str = "KcMaxWidth";
        type Type = super::MaxWidth;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for MaxWidth {
        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl MaxWidth {
        /// The least and the wished-for width.
        fn widths(&self, child: &gtk::Widget) -> (i32, i32) {
            let (minimum, natural, ..) = child.measure(gtk::Orientation::Horizontal, -1);
            (minimum, natural.min(self.most.get()).max(minimum))
        }
    }

    impl WidgetImpl for MaxWidth {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let child = self.child.borrow();
            let Some(child) = child.as_ref().filter(|child| child.should_layout()) else {
                return (0, 0, -1, -1);
            };
            let (minimum, natural) = self.widths(child);
            if orientation == gtk::Orientation::Horizontal {
                return (minimum, natural, -1, -1);
            }
            let width = if for_size < 0 { natural } else { for_size.min(self.most.get()).max(minimum) };
            let (minimum, natural, ..) = child.measure(orientation, width);
            (minimum, natural, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let child = self.child.borrow();
            let Some(child) = child.as_ref().filter(|child| child.should_layout()) else {
                return;
            };
            let width = width.min(self.most.get()).max(self.widths(child).0);
            child.size_allocate(&gtk::Allocation::new(0, 0, width, height), -1);
        }
    }
}

glib::wrapper! {
    pub struct MaxWidth(ObjectSubclass<imp::MaxWidth>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MaxWidth {
    pub(crate) fn new(child: &impl IsA<gtk::Widget>, most: i32) -> Self {
        let this: Self = glib::Object::new();
        this.set_halign(gtk::Align::Start);
        child.set_parent(&this);
        this.imp().most.set(most);
        this.imp().child.replace(Some(child.clone().upcast()));
        this
    }

    pub(crate) fn set_most(&self, most: i32) {
        if self.imp().most.replace(most) != most {
            self.queue_resize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gtk::test]
    fn the_width_is_limited_and_never_asked_for_by_height() {
        if !gtk::is_initialized() {
            return;
        }
        let text = gtk::Label::new(Some(&"some words to wrap ".repeat(40)));
        text.set_wrap(true);
        let long = MaxWidth::new(&text, 300);
        let (minimum, natural, ..) = long.measure(gtk::Orientation::Horizontal, -1);
        assert!(minimum < 300 && natural == 300, "{minimum} {natural}");
        // However tall: no search for a width that fits.
        assert_eq!(long.measure(gtk::Orientation::Horizontal, 40).1, 300);
        // More room does not make it wider, so not lower either.
        assert_eq!(long.measure(gtk::Orientation::Vertical, 300), long.measure(gtk::Orientation::Vertical, 2000));
        assert!(long.measure(gtk::Orientation::Vertical, 150).1 > long.measure(gtk::Orientation::Vertical, 300).1);
        // A short one keeps to its text.
        let short = MaxWidth::new(&gtk::Label::new(Some("hi")), 300);
        assert!(short.measure(gtk::Orientation::Horizontal, -1).1 < 100);
    }
}
