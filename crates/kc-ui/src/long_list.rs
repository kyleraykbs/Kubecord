//! Long lists that hand GTK only what is near the visible part.
//!
//! GTK draws only what shows, but goes through everything it was handed, for
//! every frame: a list's rows are all handed over, however far away, and the
//! drawing begins by going through each part of each of them
//! (`gsk_render_node_replace_copy_paste`). With 840 messages loaded that was
//! most of a frame's time, and it grew with every page loaded.
//!
//! So these lists hand over their rows within a view's height of what shows,
//! and again after every eighth of a view scrolled: few rows are new to GTK
//! each time. Rows left out stay as they are, mapped and laid out.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;

use gtk::glib::translate::*;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{ffi, gdk, glib};

/// How much above and below what shows is handed over, in views, and how much
/// is scrolled until it is done again.
const ROOM: f64 = 1.0;
const STEP: f64 = 0.125;

/// The part of a list, from its top (pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Part {
    pub(crate) top: f64,
    pub(crate) bottom: f64,
}

impl Part {
    /// Everything.
    pub(crate) const ALL: Self = Self { top: f64::NEG_INFINITY, bottom: f64::INFINITY };

    pub(crate) fn touches(&self, top: i32, height: i32) -> bool {
        f64::from(top) < self.bottom && f64::from(top + height) > self.top
    }

    /// With `views` as much again above and below.
    fn with_room(self, views: f64) -> Self {
        let room = (self.bottom - self.top) * views;
        Self { top: self.top - room, bottom: self.bottom + room }
    }

    fn holds(&self, other: Self) -> bool {
        self.top <= other.top && self.bottom >= other.bottom
    }
}

/// What a list last handed over; `None` before it was drawn.
#[derive(Default)]
pub(crate) struct Drawn(Cell<Option<Part>>);

impl Drawn {
    /// What `list` should hand over now.
    pub(crate) fn part(&self, list: &impl IsA<gtk::Widget>) -> Part {
        let part = shown(list.as_ref()).map_or(Part::ALL, |shown| shown.with_room(ROOM));
        self.0.set(Some(part));
        part
    }

    /// The view moved past what was handed over.
    fn is_short(&self, list: &gtk::Widget) -> bool {
        match (self.0.get(), shown(list)) {
            (Some(drawn), Some(shown)) => {
                // What is above or below the list is nothing to draw.
                let height = f64::from(list.height());
                let near = shown.with_room(ROOM - STEP);
                let near = Part { top: near.top.clamp(0.0, height), bottom: near.bottom.clamp(0.0, height) };
                near.top < near.bottom && !drawn.holds(near)
            }
            _ => false,
        }
    }
}

/// The part of `list` that its scrolled window shows, if it is in one.
fn shown(list: &gtk::Widget) -> Option<Part> {
    let scroll = list.ancestor(gtk::ScrolledWindow::static_type())?;
    let top = -f64::from(list.compute_bounds(&scroll)?.y());
    Some(Part { top, bottom: top + f64::from(scroll.height()) })
}

/// Has `list` drawn again when the view nears the end of what it `drew`:
/// looked at after every layout, before the painting.
pub(crate) fn follow(list: &impl IsA<gtk::Widget>, drawn: &Rc<Drawn>) {
    let list = list.as_ref();
    let watch: Rc<Cell<Option<(gdk::FrameClock, glib::SignalHandlerId)>>> = Rc::default();
    let (watching, drawn) = (watch.clone(), drawn.clone());
    let start = move |list: &gtk::Widget| {
        let Some(clock) = list.frame_clock() else { return };
        let (weak, drawn) = (list.downgrade(), drawn.clone());
        let handler = clock.connect_layout(move |_| {
            if let Some(list) = weak.upgrade()
                && list.is_mapped()
                && drawn.is_short(&list)
            {
                list.queue_draw();
            }
        });
        if let Some((clock, before)) = watching.replace(Some((clock, handler))) {
            clock.disconnect(before);
        }
    };
    if list.is_realized() {
        start(list);
    }
    list.connect_realize(start);
    list.connect_unrealize(move |_| {
        if let Some((clock, handler)) = watch.take() {
            clock.disconnect(handler);
        }
    });
}

/// Draws the children of `list` that are in `part`.
#[allow(deprecated)] // `allocation`: where a child is without any maths.
fn draw(list: &gtk::Widget, part: Part, snapshot: &gtk::Snapshot) {
    let mut next = list.first_child();
    while let Some(child) = next {
        next = child.next_sibling();
        let place = child.allocation();
        if part.touches(place.y(), place.height()) {
            list.snapshot_child(&child, snapshot);
        }
    }
}

type Snapshot = unsafe extern "C" fn(*mut ffi::GtkWidget, *mut ffi::GtkSnapshot);

/// `GtkListBox`'s own function, called by ours.
static LIST_BOX: OnceLock<Snapshot> = OnceLock::new();

thread_local! {
    static DRAWN: glib::Quark = glib::Quark::from_str("kc-long-list");
}

/// Makes `list`, which cannot be a type of our own, one of these.
pub(crate) fn shorten(list: &gtk::ListBox) {
    install();
    let drawn: Rc<Drawn> = Rc::default();
    follow(list, &drawn);
    // SAFETY: only this module uses this name, always with this type.
    unsafe { list.set_qdata(DRAWN.with(|name| *name), drawn) };
}

fn install() {
    if LIST_BOX.get().is_some() {
        return;
    }
    // SAFETY: as in `text_edges::install`: GTK's thread, a GtkWidget's class
    // that is never freed, a function of the same type. Nothing can derive
    // from GtkListBox and have copied it.
    unsafe {
        let class = glib::gobject_ffi::g_type_class_ref(gtk::ListBox::static_type().into_glib());
        let class = &mut *(class as *mut ffi::GtkWidgetClass);
        if let Some(snapshot) = class.snapshot {
            let _ = LIST_BOX.set(snapshot);
            class.snapshot = Some(list_box_snapshot);
        }
    }
}

unsafe extern "C" fn list_box_snapshot(widget: *mut ffi::GtkWidget, snapshot: *mut ffi::GtkSnapshot) {
    // SAFETY: GTK's own arguments; the data is as `shorten` set it.
    unsafe {
        let list: Borrowed<gtk::Widget> = from_glib_borrow(widget);
        let Some(drawn) = list.qdata::<Rc<Drawn>>(DRAWN.with(|name| *name)) else {
            if let Some(own) = LIST_BOX.get() {
                own(widget, snapshot);
            }
            return;
        };
        let snapshot: Borrowed<gtk::Snapshot> = from_glib_borrow(snapshot);
        draw(&list, drawn.as_ref().part(&*list), &snapshot);
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LongBox {
        drawn: Rc<Drawn>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LongBox {
        const NAME: &'static str = "KcLongBox";
        type Type = super::LongBox;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for LongBox {
        fn constructed(&self) {
            self.parent_constructed();
            follow(&*self.obj(), &self.drawn);
        }
    }

    impl WidgetImpl for LongBox {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let list = self.obj();
            draw(list.upcast_ref(), self.drawn.part(&*list), snapshot);
        }
    }

    impl BoxImpl for LongBox {}
}

glib::wrapper! {
    pub struct LongBox(ObjectSubclass<imp::LongBox>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

/// A vertical box for a long list in a scrolled window.
pub(crate) fn long_box(spacing: i32) -> gtk::Box {
    let list: LongBox = glib::Object::new();
    list.set_orientation(gtk::Orientation::Vertical);
    list.set_spacing(spacing);
    list.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gsk;

    /// How many of a list's rows are in what it handed over.
    fn handed(list: &gtk::Widget) -> usize {
        let snapshot = gtk::Snapshot::new();
        list.parent().expect("a viewport").snapshot_child(list, &snapshot);
        fn letters(node: &gsk::RenderNode) -> usize {
            if let Some(node) = node.downcast_ref::<gsk::ContainerNode>() {
                return (0..node.n_children()).map(|at| letters(&node.child(at))).sum();
            }
            if let Some(node) = node.downcast_ref::<gsk::TransformNode>() {
                return letters(&node.child());
            }
            if let Some(node) = node.downcast_ref::<gsk::DebugNode>() {
                return letters(&node.child());
            }
            usize::from(node.is::<gsk::TextNode>())
        }
        snapshot.to_node().map_or(0, |node| letters(&node))
    }

    /// Wherever the view is, in the very first frame painted there, all rows
    /// that show are among those handed over, and never many more.
    #[gtk::test]
    fn what_shows_is_always_drawn_and_the_far_rows_never() {
        if !gtk::is_initialized() {
            return;
        }
        const ROWS: usize = 300;
        const ROW: i32 = 40;
        let boxed = long_box(0);
        let listed = gtk::ListBox::new();
        shorten(&listed);
        for number in 0..ROWS {
            for list in [boxed.upcast_ref::<gtk::Widget>(), listed.upcast_ref()] {
                let label = gtk::Label::new(Some(&number.to_string()));
                label.set_size_request(80, ROW);
                match list.downcast_ref::<gtk::ListBox>() {
                    Some(list) => list.append(&label),
                    None => boxed.append(&label),
                }
            }
        }
        for list in [boxed.upcast::<gtk::Widget>(), listed.upcast()] {
            let scroll = gtk::ScrolledWindow::new();
            scroll.set_child(Some(&list));
            let window = gtk::Window::new();
            window.set_default_size(300, 400);
            window.set_child(Some(&scroll));
            window.present();
            let wrong: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
            let painted = Rc::new(Cell::new(0));
            let (seen, count, list, view) = (wrong.clone(), painted.clone(), list.clone(), scroll.clone());
            window.frame_clock().expect("a frame clock").connect_after_paint(move |_| {
                if view.height() == 0 {
                    return;
                }
                count.set(count.get() + 1);
                let rows = list.height() as usize / ROWS;
                let least = view.height() as usize / rows;
                let handed = handed(&list);
                let value = view.vadjustment().value();
                // At an end, half of the room is past it.
                if handed < least || handed > least * 3 + 6 {
                    seen.borrow_mut().push(format!("{handed} rows handed over at {value}, {least} show"));
                }
            });
            let run = |ms: u64| {
                let until = std::time::Instant::now() + std::time::Duration::from_millis(ms);
                while std::time::Instant::now() < until {
                    while glib::MainContext::default().iteration(false) {}
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            };
            run(300);
            let adjustment = scroll.vadjustment();
            for to in [100.0, 130.0, 6000.0, 6399.0, 6801.0, 11_000.0, 90_000.0, 0.0] {
                adjustment.set_value(to);
                run(60);
            }
            assert!(painted.get() >= 8, "{} frames", painted.get());
            assert!(wrong.borrow().is_empty(), "{:?}", wrong.borrow());
            window.destroy();
        }
    }
}
