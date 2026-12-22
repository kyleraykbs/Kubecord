//! The mosaic several pictures in one message share. Where each goes is
//! worked out in `kc_state::mosaic`, from the pictures' sizes alone, so the
//! message has its full height before any of them has loaded.

use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use kc_state::mosaic::arrange;

/// The widest a mosaic gets; narrower chats rearrange it.
pub(crate) const WIDTH: i32 = 520;
/// The narrowest it is drawn.
const LEAST_WIDTH: i32 = 200;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Mosaic {
        /// Each child's picture size, in order.
        pub(super) sizes: RefCell<Vec<(u32, u32)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Mosaic {
        const NAME: &'static str = "KcMosaic";
        type Type = super::Mosaic;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Mosaic {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Mosaic {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Horizontal {
                return (LEAST_WIDTH, WIDTH, -1, -1);
            }
            let width = if for_size < 0 { WIDTH } else { for_size };
            let (_, height) = arrange(&self.sizes.borrow(), width);
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let (tiles, _) = arrange(&self.sizes.borrow(), width);
            let mut next = self.obj().first_child();
            for tile in tiles {
                let Some(child) = next else {
                    break;
                };
                next = child.next_sibling();
                // A widget must be measured before it is given a size.
                let _ = child.measure(gtk::Orientation::Horizontal, -1);
                child.size_allocate(&gtk::Allocation::new(tile.x, tile.y, tile.width, tile.height), -1);
            }
        }
    }
}

glib::wrapper! {
    pub struct Mosaic(ObjectSubclass<imp::Mosaic>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Mosaic {
    /// A mosaic of `tiles`, each with its picture's size.
    pub(crate) fn new(tiles: Vec<(gtk::Widget, (u32, u32))>) -> Self {
        let mosaic: Self = glib::Object::new();
        mosaic.add_css_class("kc-mosaic");
        mosaic.set_overflow(gtk::Overflow::Hidden);
        for (widget, size) in tiles {
            widget.set_parent(&mosaic);
            mosaic.imp().sizes.borrow_mut().push(size);
        }
        mosaic
    }
}
