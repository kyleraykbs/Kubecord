//! A name over a status line that wraps once only when there is already
//! room: the status takes a second line (then ends in "…") if the height
//! the row gives it fits two lines, and one line otherwise. It asks for no
//! more height than the name and one line, so a long status never makes a
//! row taller. Built by [`crate::widgets::name_and_status`].

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct NameStatus;

    #[glib::object_subclass]
    impl ObjectSubclass for NameStatus {
        const NAME: &'static str = "KcNameStatus";
        type Type = super::NameStatus;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for NameStatus {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for NameStatus {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some((name, one, _)) = self.obj().parts() else {
                return (0, 0, -1, -1);
            };
            let (name_min, name_nat, _, _) = name.measure(orientation, for_size);
            let (one_min, one_nat, _, _) = one.measure(orientation, for_size);
            match orientation {
                gtk::Orientation::Horizontal => (name_min.max(one_min), name_nat.max(one_nat), -1, -1),
                _ => (name_min + one_min, name_nat + one_nat, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let Some((name, one, two)) = self.obj().parts() else {
                return;
            };
            let name_h = name.measure(gtk::Orientation::Vertical, width).1;
            let one_h = one.measure(gtk::Orientation::Vertical, width).1;
            let two_h = two.measure(gtk::Orientation::Vertical, width).1;
            // Two lines only when the text needs them and they fit.
            let wrap = two_h > one_h && name_h + two_h <= height;
            let (shown, hidden, status_h) = if wrap { (&two, &one, two_h) } else { (&one, &two, one_h) };
            shown.set_child_visible(true);
            hidden.set_child_visible(false);
            let top = ((height - name_h - status_h) / 2).max(0);
            name.size_allocate(&gtk::Allocation::new(0, top, width, name_h), -1);
            shown.size_allocate(&gtk::Allocation::new(0, top + name_h, width, status_h), -1);
        }
    }
}

glib::wrapper! {
    pub struct NameStatus(ObjectSubclass<imp::NameStatus>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl NameStatus {
    /// `one` is the status on one line, `two` the same status allowed two.
    pub(crate) fn new(name: &impl IsA<gtk::Widget>, one: &impl IsA<gtk::Widget>, two: &impl IsA<gtk::Widget>) -> Self {
        let widget: Self = glib::Object::new();
        name.set_parent(&widget);
        one.set_parent(&widget);
        two.set_parent(&widget);
        widget.set_overflow(gtk::Overflow::Hidden);
        widget
    }

    fn parts(&self) -> Option<(gtk::Widget, gtk::Widget, gtk::Widget)> {
        let name = self.first_child()?;
        let one = name.next_sibling()?;
        let two = one.next_sibling()?;
        Some((name, one, two))
    }
}
