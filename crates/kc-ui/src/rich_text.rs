//! A text view that is always exactly as high as its text.
//!
//! `GtkTextView` answers how high it is with the height it last worked out,
//! whatever width it is asked about, and works it out anew only once it has
//! been given its new width. The change that brings is asked for while the
//! window is being laid out, where GTK drops it. So a message with emoji
//! kept the height of its old width when only the chat got wider (a panel
//! closed, the window was maximized): blank space under the text, above the
//! reactions, until something else had it measured again; and lines cut off
//! when the chat got narrower. Here the text is worked out whole as soon as
//! the width is known, and the window is laid out once more before it is
//! painted when the height came out different.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Higher than any message: a text view works out only the lines that
    /// fit in what it is given, the others when nothing else is going on.
    const WHOLE: i32 = 200_000;

    #[derive(Default)]
    pub struct RichText {
        /// The height last answered with.
        answered: Cell<i32>,
        /// The width and height the window was last laid out again for.
        asked: Cell<(i32, i32)>,
        /// That was wrong for the width given since.
        wrong: Cell<bool>,
        after_layout: RefCell<Option<(gtk::gdk::FrameClock, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RichText {
        const NAME: &'static str = "KcRichText";
        type Type = super::RichText;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for RichText {}
    impl TextViewImpl for RichText {}

    impl WidgetImpl for RichText {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let answer = self.parent_measure(orientation, for_size);
            if orientation == gtk::Orientation::Vertical {
                self.answered.set(answer.0);
            }
            answer
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height.max(WHOLE), baseline);
            self.parent_size_allocate(width, height, baseline);
            let needed = self.parent_measure(gtk::Orientation::Vertical, width).0;
            // Compared with the answer, not the height given: a parent may
            // well give more than was asked for.
            if asks_again(&self.asked, (width, needed), self.answered.get()) {
                self.wrong.set(true);
                if let Some(clock) = self.obj().frame_clock() {
                    clock.request_phase(gtk::gdk::FrameClockPhase::LAYOUT);
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let drawn = gtk::Snapshot::new();
            self.parent_snapshot(&drawn);
            let buffer = self.obj().buffer();
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            crate::text_edges::append(snapshot, drawn, text.as_bytes());
        }

        fn realize(&self) {
            self.parent_realize();
            let Some(clock) = self.obj().frame_clock() else {
                return;
            };
            // Once the window is laid out a new size may be asked for, and
            // is given before the frame is painted.
            let view = self.obj().downgrade();
            let id = clock.connect_layout(move |_| {
                if let Some(view) = view.upgrade()
                    && view.imp().wrong.replace(false)
                {
                    view.queue_resize();
                }
            });
            self.after_layout.replace(Some((clock, id)));
        }

        fn unrealize(&self) {
            if let Some((clock, id)) = self.after_layout.take() {
                clock.disconnect(id);
            }
            self.parent_unrealize();
        }
    }
}

/// Whether a text of this width and height, whose height was last `answered`
/// as something else, has the window laid out again. Once for each: when it
/// comes out the same, its parent asked about another width last, and once
/// more would not help. `asked`: what it was done for last.
fn asks_again(asked: &std::cell::Cell<(i32, i32)>, size: (i32, i32), answered: i32) -> bool {
    if size.1 == answered {
        asked.set((0, 0));
        return false;
    }
    asked.replace(size) != size
}

glib::wrapper! {
    pub struct RichText(ObjectSubclass<imp::RichText>)
        @extends gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl RichText {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[gtk::test]
    fn the_text_has_its_own_height_in_every_painted_frame() {
        if !gtk::is_initialized() {
            return;
        }
        let words = "some words that go on for a while and wrap over several lines ";
        let view = RichText::new();
        view.set_editable(false);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        let buffer = view.buffer();
        buffer.set_text(&words.repeat(3));
        let anchor = buffer.create_child_anchor(&mut buffer.end_iter());
        let emoji = gtk::Image::new();
        emoji.set_pixel_size(22);
        view.add_child_at_anchor(&emoji, &anchor);
        buffer.insert(&mut buffer.end_iter(), &format!("\n{}\nlast", words.repeat(6)));
        let under = gtk::Label::new(Some("reactions"));
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.set_valign(gtk::Align::Start);
        column.append(&view);
        column.append(&under);
        let window = gtk::Window::new();
        window.set_default_size(900, 700);
        window.set_child(Some(&column));
        window.present();
        // How far what follows is drawn from the end of the text.
        let worst = Rc::new(Cell::new(0));
        {
            let (view, under, worst) = (view.clone(), under.clone(), worst.clone());
            window.frame_clock().expect("a frame clock").connect_after_paint(move |_| {
                let end = view.iter_location(&view.buffer().end_iter());
                let Some(place) = under.compute_bounds(&view) else { return };
                worst.set(worst.get().max((place.y() as i32 - (end.y() + end.height())).abs()));
            });
        }
        let run = || {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
            while std::time::Instant::now() < until {
                while glib::MainContext::default().iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
        };
        run();
        let mut heights = vec![view.height()];
        for less in [500, 0, 650, 300, 0] {
            column.set_margin_end(less);
            run();
            heights.push(view.height());
        }
        assert!(heights[1] > heights[0] && heights[3] > heights[1], "{heights:?}");
        assert_eq!((heights[2], heights[5]), (heights[0], heights[0]), "{heights:?}");
        // Its text changes.
        buffer.set_text("short");
        run();
        assert!(view.height() < heights[0]);
        assert!(worst.get() <= 1, "a frame showed {} px between the text and what follows", worst.get());
        window.destroy();
    }

    /// A parent that asks about one width and gives another had the window
    /// laid out four times in every frame that touched it.
    #[test]
    fn it_asks_for_the_same_height_once() {
        let asked = Cell::new((0, 0));
        assert!(asks_again(&asked, (300, 120), 40), "the answer was for another width");
        assert!(!asks_again(&asked, (300, 120), 40), "asking did not help");
        assert!(asks_again(&asked, (300, 160), 40), "the text changed");
        assert!(!asks_again(&asked, (300, 160), 160), "it came right");
        assert!(asks_again(&asked, (300, 160), 40), "and is wrong anew");
        assert!(asks_again(&asked, (500, 90), 160));
    }
}
