//! The chat header's icon, name and topic in a row, where the topic gets
//! only what the name leaves. A box shares missing room out between the two,
//! and cuts a short name for a long topic.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// Between two of them.
const GAP: i32 = 6;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TitleRow;

    #[glib::object_subclass]
    impl ObjectSubclass for TitleRow {
        const NAME: &'static str = "KcTitleRow";
        type Type = super::TitleRow;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for TitleRow {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for TitleRow {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let sizes = self.obj().shown().into_iter().map(|child| child.measure(orientation, -1));
            let (least, natural) = if orientation == gtk::Orientation::Horizontal {
                let (least, natural, count) =
                    sizes.fold((0, 0, 0), |(least, natural, count), size| (least + size.0, natural + size.1, count + 1));
                let gaps = GAP * (count - 1).max(0);
                (least + gaps, natural + gaps)
            } else {
                sizes.fold((0, 0), |(least, natural), size| (least.max(size.0), natural.max(size.1)))
            };
            (least, natural, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let shown = self.obj().shown();
            let sizes: Vec<(i32, i32)> = shown
                .iter()
                .map(|child| child.measure(gtk::Orientation::Horizontal, -1))
                .map(|size| (size.0, size.1))
                .collect();
            let mut at = 0;
            for (child, own) in shown.iter().zip(widths(&sizes, width)) {
                child.size_allocate(&gtk::Allocation::new(at, 0, own, height), -1);
                at += own + GAP;
            }
        }
    }
}

/// How wide each is in `room`: those before get what they ask for first, as
/// long as those after keep their least; the last takes what is left.
fn widths(sizes: &[(i32, i32)], room: i32) -> Vec<i32> {
    let mut left = room - GAP * (sizes.len() as i32 - 1).max(0);
    let mut after: i32 = sizes.iter().map(|size| size.0).sum();
    let mut all = Vec::with_capacity(sizes.len());
    for (index, (least, natural)) in sizes.iter().enumerate() {
        after -= least;
        let most = (left - after).max(*least);
        let own = if index + 1 == sizes.len() { most } else { most.min(*natural) };
        left -= own;
        all.push(own);
    }
    all
}

glib::wrapper! {
    pub struct TitleRow(ObjectSubclass<imp::TitleRow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl TitleRow {
    pub(crate) fn new(children: &[&gtk::Widget]) -> Self {
        let row: Self = glib::Object::new();
        for child in children {
            child.set_parent(&row);
        }
        row.set_overflow(gtk::Overflow::Hidden);
        row
    }

    fn shown(&self) -> Vec<gtk::Widget> {
        let mut shown = Vec::new();
        let mut child = self.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget.should_layout() {
                shown.push(widget);
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_comes_before_the_topic() {
        // Name (least 20, asks 80) and topic (least 10, asks 300).
        let sizes = [(20, 80), (10, 300)];
        assert_eq!(widths(&sizes, 400), [80, 314], "the topic takes the rest");
        assert_eq!(widths(&sizes, 116), [80, 30], "a tight fit cuts the topic");
        assert_eq!(widths(&sizes, 76), [60, 10], "then the name");
        assert_eq!(widths(&[(20, 80)], 60), [60], "alone");
        assert!(widths(&[], 60).is_empty());
    }
}
