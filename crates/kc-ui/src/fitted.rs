//! A picture's place in the chat: a size known ahead, smaller in the same
//! proportions where there is less room.
//!
//! `GtkPicture` wishes for as many pixels as its image has, whatever size it
//! was asked for: `set_size_request` only sets the least. One fetched at
//! twice or three times the size for a dense screen came out that much
//! larger wherever nothing around it held it back. Here the image has no say.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// The narrowest a picture gets.
const LEAST: i32 = 48;

mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct Fitted {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) size: Cell<(i32, i32)>,
        /// Never smaller, and says so.
        pub(super) still: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Fitted {
        const NAME: &'static str = "KcFitted";
        type Type = super::Fitted;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Fitted {
        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl Fitted {
        /// The place taken where there is `room` across.
        fn place(&self, room: i32) -> (i32, i32) {
            let (width, height) = self.size.get();
            let across = room.min(width).max(LEAST.min(width));
            let down = (f64::from(height) * f64::from(across) / f64::from(width)).round() as i32;
            (across, down.max(1))
        }
    }

    impl WidgetImpl for Fitted {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            if self.still.get() { gtk::SizeRequestMode::ConstantSize } else { gtk::SizeRequestMode::HeightForWidth }
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (width, height) = self.size.get();
            if self.still.get() {
                let size = if orientation == gtk::Orientation::Horizontal { width } else { height };
                return (size, size, -1, -1);
            }
            if orientation == gtk::Orientation::Horizontal {
                return (LEAST.min(width), width, -1, -1);
            }
            if for_size < 0 {
                // The least at any width: boxes never go below it.
                return (self.place(0).1, height, -1, -1);
            }
            let height = self.place(for_size).1;
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let child = self.child.borrow();
            let Some(child) = child.as_ref().filter(|child| child.should_layout()) else {
                return;
            };
            let (width, height) = self.place(width);
            // A widget must be measured before it is given a size.
            let _ = child.measure(gtk::Orientation::Horizontal, -1);
            child.allocate(width, height, -1, None);
        }
    }
}

glib::wrapper! {
    pub struct Fitted(ObjectSubclass<imp::Fitted>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Fitted {
    /// `child` at `size`, or as much of it as there is room for.
    pub(crate) fn new(child: &impl IsA<gtk::Widget>, size: (i32, i32)) -> Self {
        let this: Self = glib::Object::new();
        this.set_halign(gtk::Align::Start);
        child.set_parent(&this);
        this.imp().child.replace(Some(child.clone().upcast()));
        this.set_size(size);
        this
    }

    /// `child` at `size`, whatever the room: beside a text that wraps, which
    /// is measured many times over next to anything whose size may change
    /// (`widgets::dear_text`).
    pub(crate) fn still(child: &impl IsA<gtk::Widget>, size: (i32, i32)) -> Self {
        let this = Self::new(child, size);
        this.imp().still.set(true);
        this
    }

    pub(crate) fn set_size(&self, (width, height): (i32, i32)) {
        let size = (width.max(1), height.max(1));
        if self.imp().size.replace(size) != size {
            self.queue_resize();
        }
    }
}

/// Fills the picture's place while the image has about its shape; one of
/// another shape than was said is shown whole, not cut.
pub(crate) fn show_whole(picture: &gtk::Picture, size: (i32, i32)) {
    let wanted = f64::from(size.0.max(1)) / f64::from(size.1.max(1));
    picture.connect_paintable_notify(move |picture| {
        let shape = picture.paintable().map_or(0.0, |image| image.intrinsic_aspect_ratio());
        let same = shape <= 0.0 || (shape / wanted - 1.0).abs() < 0.03;
        let fit = if same { gtk::ContentFit::Cover } else { gtk::ContentFit::Contain };
        if picture.content_fit() != fit {
            picture.set_content_fit(fit);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gtk::test]
    fn the_image_has_no_say_in_the_size() {
        if !gtk::is_initialized() {
            return;
        }
        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        let place = Fitted::new(&picture, (300, 150));
        let sizes = |place: &Fitted| {
            let (_, width, ..) = place.measure(gtk::Orientation::Horizontal, -1);
            (width, place.measure(gtk::Orientation::Vertical, width).1)
        };
        // Empty, then with an image of many more pixels.
        assert_eq!(sizes(&place), (300, 150));
        picture.set_paintable(Some(&gtk::gdk::Paintable::new_empty(1800, 900)));
        assert_eq!(sizes(&place), (300, 150));
        // Less room: smaller, in the same shape; more: not larger.
        assert_eq!(place.measure(gtk::Orientation::Vertical, 200).1, 100);
        assert_eq!(place.measure(gtk::Orientation::Vertical, 2000).1, 150);
        // In a message's row (a box beside the avatar) no gap is left under it.
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&Fitted::new(&gtk::Picture::new(), (300, 150)));
        row.append(&column);
        assert_eq!(row.measure(gtk::Orientation::Vertical, 200).0, 100);
        // Smaller than the least width: as it is.
        let small = Fitted::new(&gtk::Picture::new(), (20, 10));
        assert_eq!(sizes(&small), (20, 10));
    }

    #[gtk::test]
    fn an_image_of_another_shape_is_not_cut() {
        if !gtk::is_initialized() {
            return;
        }
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        show_whole(&picture, (550, 310));
        picture.set_paintable(Some(&gtk::gdk::Paintable::new_empty(1100, 619)));
        assert_eq!(picture.content_fit(), gtk::ContentFit::Cover);
        picture.set_paintable(Some(&gtk::gdk::Paintable::new_empty(500, 500)));
        assert_eq!(picture.content_fit(), gtk::ContentFit::Contain);
    }
}
