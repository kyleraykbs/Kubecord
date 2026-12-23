//! Text that leaves nothing behind when it moves.
//!
//! GTK draws only the part of the window that changed, and takes a text's
//! part to be the exact outline of its letters. It then draws the text at
//! the nearest whole pixel, up to half a pixel off, so the faint last row
//! under round letters (e, o, s) can be outside. That row is not drawn over
//! when the text moves or changes: with JetBrains Mono at 16 pt each slow
//! step of a scroll left one, as dots under the last message.
//!
//! So every label, and every message with emoji (`rich_text.rs`), also has two
//! strips of nothing, a pixel high, above and below its letters. They draw no
//! pixel and only make the part GTK draws again that much taller. They do not
//! overlap the letters: an overlap would cost a label with an opacity a
//! picture of its own.

use std::hash::{DefaultHasher, Hasher};
use std::sync::OnceLock;

use gtk::glib;
use gtk::glib::translate::*;
use gtk::prelude::*;
use gtk::{ffi, gdk, graphene};

/// How far past its outline a text may be drawn, in the interface's pixels:
/// half of one of the screen's, or less than one at the smallest Interface
/// Size.
const EDGE: f32 = 1.0;

type Snapshot = unsafe extern "C" fn(*mut ffi::GtkWidget, *mut ffi::GtkSnapshot);

/// GTK's own function, called by ours.
static LABEL: OnceLock<Snapshot> = OnceLock::new();

/// Gives every label its strips. Once, before the first window.
pub(crate) fn install() {
    if LABEL.get().is_some() {
        return;
    }
    // SAFETY: on GTK's thread, and the class (never freed) is a GtkWidget's.
    // The function is put back where one of the same type was. Nothing can
    // derive from GtkLabel and have copied it.
    unsafe {
        let class = glib::gobject_ffi::g_type_class_ref(gtk::Label::static_type().into_glib());
        let class = &mut *(class as *mut ffi::GtkWidgetClass);
        if let Some(snapshot) = class.snapshot {
            let _ = LABEL.set(snapshot);
            class.snapshot = Some(label_snapshot);
        }
    }
}

unsafe extern "C" fn label_snapshot(widget: *mut ffi::GtkWidget, snapshot: *mut ffi::GtkSnapshot) {
    let Some(own) = LABEL.get() else { return };
    let drawn = gtk::Snapshot::new();
    // SAFETY: GTK's own arguments, handed on, with a snapshot of ours.
    let (snapshot, text) = unsafe {
        own(widget, drawn.to_glib_none().0);
        let text = ffi::gtk_label_get_text(widget as *mut ffi::GtkLabel);
        let snapshot: Borrowed<gtk::Snapshot> = from_glib_borrow(snapshot);
        (snapshot, if text.is_null() { &[][..] } else { std::ffi::CStr::from_ptr(text).to_bytes() })
    };
    append(&snapshot, drawn, text);
}

/// Adds what was `drawn` for a widget showing `text`, with the strips.
pub(crate) fn append(snapshot: &gtk::Snapshot, drawn: gtk::Snapshot, text: &[u8]) {
    let Some(node) = drawn.to_node() else { return };
    let bounds = node.bounds();
    snapshot.append_node(&node);
    // Another text, another colour of nothing: that is a change, so what the
    // old text left at its edge is drawn over too.
    let color = nothing(text);
    for y in [bounds.y() - EDGE, bounds.y() + bounds.height()] {
        snapshot.append_color(&color, &graphene::Rect::new(bounds.x(), y, bounds.width(), EDGE));
    }
}

/// A fully transparent colour of `text`'s own.
fn nothing(text: &[u8]) -> gdk::RGBA {
    let mut hasher = DefaultHasher::new();
    hasher.write(text);
    let hash = hasher.finish();
    let part = |shift: u32| (hash >> shift & 0xffff) as f32 / 65535.0;
    gdk::RGBA::new(part(0), part(16), part(32), 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gsk;

    #[test]
    fn nothing_is_the_same_for_the_same_text_only() {
        assert_eq!(nothing(b"3:59"), nothing(b"3:59"));
        assert_ne!(nothing(b"3:59"), nothing(b"4:00"));
        assert_eq!(nothing(b"3:59").alpha(), 0.0);
    }

    /// The rows `widget` draws in that are outside what GTK takes to be its
    /// part of the window.
    fn outside(renderer: &gsk::GLRenderer, widget: &gtk::Widget) -> Option<String> {
        // As wide as a chat: a text view has no width of its own.
        let width = 700;
        let height = widget.measure(gtk::Orientation::Vertical, width).1;
        widget.allocate(width, height, -1, None);
        let snapshot = gtk::Snapshot::new();
        // SAFETY: the class's function, as GTK calls it for a frame, with a
        // widget that is laid out and a snapshot.
        unsafe {
            let widget: *mut ffi::GtkWidget = widget.to_glib_none().0;
            let class = *(widget as *const *const ffi::GtkWidgetClass);
            (*class).snapshot.expect("a function")(widget, snapshot.to_glib_none().0);
        }
        let node = snapshot.to_node().expect("a text");
        let part = node.bounds();
        let (width, height) = (width as usize, height as usize + 20);
        let view = graphene::Rect::new(0.0, -10.0, width as f32, height as f32);
        let texture = renderer.render_texture(&node, Some(&view));
        let mut pixels = vec![0u8; width * height * 4];
        texture.download(&mut pixels, width * 4);
        let drawn = |row: usize| pixels[row * width * 4..(row + 1) * width * 4].iter().any(|value| *value != 0);
        let first = (0..height).find(|row| drawn(*row)).expect("something drawn") as f32 - 10.0;
        let last = (0..height).rfind(|row| drawn(*row)).expect("something drawn") as f32 - 9.0;
        (first < part.y().floor() || last > (part.y() + part.height()).ceil())
            .then(|| format!("rows {first}..{last}, part {part:?}"))
    }

    /// What a text draws is inside what GTK takes to be its part of the
    /// window. Fails at some of these sizes without the strips.
    #[gtk::test]
    fn a_text_draws_nothing_outside_its_part_of_the_window() {
        install();
        let Some(display) = gdk::Display::default() else { return };
        let renderer = gsk::GLRenderer::new();
        if renderer.realize_for_display(&display).is_err() {
            eprintln!("skipped: no OpenGL");
            return;
        }
        let window = gtk::Window::new();
        window.present();
        let mut wrong = Vec::new();
        for half_points in 16..48 {
            let points = f64::from(half_points) / 2.0;
            let text = format!("<span font='Monospace {points}'>there's more food</span>");
            let label = gtk::Label::new(None);
            label.set_markup(&text);
            let view = crate::rich_text::RichText::new();
            view.buffer().insert_markup(&mut view.buffer().end_iter(), &text);
            for widget in [label.upcast::<gtk::Widget>(), view.upcast()] {
                window.set_child(Some(&widget));
                // A text view works its text out once it is on the screen.
                let until = std::time::Instant::now() + std::time::Duration::from_millis(40);
                while std::time::Instant::now() < until || !widget.is_mapped() {
                    glib::MainContext::default().iteration(false);
                }
                if let Some(what) = outside(&renderer, &widget) {
                    wrong.push(format!("{} at {points} pt: {what}", widget.type_()));
                }
            }
        }
        window.destroy();
        renderer.unrealize();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
