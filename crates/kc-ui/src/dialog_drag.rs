//! Dialogs do not move the window.
//!
//! A dialog is drawn inside its window. Its header bars, an alert's whole
//! face and the dimmed rest of the window are `GtkWindowHandle`s all the
//! same, so dragging any blank space there moved the window, a double click
//! maximized it and a right click opened the window's menu. Here they only
//! do so where the window's own title bar is.

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;

/// Watches every window of the program, those to come too.
pub(crate) fn install() {
    fn watch_from(windows: &gtk::gio::ListModel, from: u32, count: u32) {
        for position in from..from + count {
            if let Some(window) = windows.item(position).and_downcast::<gtk::Window>() {
                watch(&window);
            }
        }
    }
    let windows = gtk::Window::toplevels();
    watch_from(&windows, 0, windows.n_items());
    windows.connect_items_changed(|windows, position, _, added| watch_from(windows, position, added));
    // The list has to live for its signal to come.
    std::mem::forget(windows);
}

fn watch(window: &gtk::Window) {
    const NAME: &str = "kc-dialog-drag";
    let watched = window.observe_controllers().iter::<glib::Object>().flatten().any(|controller| {
        controller.downcast_ref::<gtk::EventController>().and_then(|controller| controller.name()).as_deref()
            == Some(NAME)
    });
    if watched {
        return;
    }
    // Sees every press before the handle under it does, and claims none.
    let presses = gtk::GestureClick::new();
    presses.set_name(Some(NAME));
    presses.set_button(0);
    presses.set_propagation_phase(gtk::PropagationPhase::Capture);
    presses.connect_pressed(|gesture, _, x, y| {
        let Some(window) = gesture.widget().and_downcast::<gtk::Window>() else { return };
        // A popover's own surface has its own coordinates.
        let elsewhere = gesture
            .current_event()
            .and_then(|event| event.surface())
            .is_some_and(|surface| Some(surface) != window.surface());
        if !elsewhere {
            pressed(&window, x, y);
        }
    });
    window.add_controller(presses);
}

/// Lets the handles at a place move the window, or not. There may be
/// several: a header bar is one, and the top of a toolbar view another.
fn pressed(window: &gtk::Window, x: f64, y: f64) {
    let handles: Vec<gtk::Widget> = up_from(window.pick(x, y, gtk::PickFlags::DEFAULT))
        .filter(|widget| widget.is::<gtk::WindowHandle>() && in_dialog(widget))
        .collect();
    if handles.is_empty() {
        return;
    }
    let phase = if y < title_bar_bottom(window.upcast_ref()).unwrap_or(0.0) {
        gtk::PropagationPhase::Bubble
    } else {
        gtk::PropagationPhase::None
    };
    for controller in handles.iter().flat_map(own_gestures) {
        controller.set_propagation_phase(phase);
    }
}

/// A widget and all it is in.
fn up_from(widget: Option<gtk::Widget>) -> impl Iterator<Item = gtk::Widget> {
    std::iter::successors(widget, |widget| widget.parent())
}

fn in_dialog(widget: &gtk::Widget) -> bool {
    up_from(Some(widget.clone())).any(|widget| {
        widget.is::<adw::Dialog>() || matches!(widget.type_().name(), "AdwFloatingSheet" | "AdwBottomSheet")
    })
}

/// The two gestures a handle is made with: its first ones, which GTK lists
/// last. Others were added to it for something else.
fn own_gestures(handle: &gtk::Widget) -> Vec<gtk::EventController> {
    let all: Vec<gtk::EventController> = handle
        .observe_controllers()
        .iter::<glib::Object>()
        .flatten()
        .filter_map(|controller| controller.downcast().ok())
        .collect();
    let click = all.iter().rev().find(|controller| controller.is::<gtk::GestureClick>());
    let drag = all.iter().rev().find(|controller| controller.is::<gtk::GestureDrag>());
    click.into_iter().chain(drag).cloned().collect()
}

/// How far down the window's own title bar goes.
fn title_bar_bottom(window: &gtk::Widget) -> Option<f64> {
    fn search(widget: &gtk::Widget, window: &gtk::Widget) -> Option<f64> {
        if !widget.is_mapped() || widget.type_().name() == "AdwFloatingSheet" || widget.is::<adw::Dialog>() {
            return None;
        }
        if widget.is::<gtk::WindowHandle>() {
            let bounds = widget.compute_bounds(window)?;
            return (bounds.y() <= 1.0).then(|| f64::from(bounds.y() + bounds.height()));
        }
        std::iter::successors(widget.first_child(), |child| child.next_sibling())
            .find_map(|child| search(&child, window))
    }
    search(window, window)
}

#[cfg(test)]
mod tests {
    use super::*;
    use libadwaita::prelude::*;

    fn phases(handle: &gtk::Widget) -> Vec<gtk::PropagationPhase> {
        own_gestures(handle).iter().map(|controller| controller.propagation_phase()).collect()
    }

    /// All handles in `widget`, outermost first.
    fn handles(widget: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut found = Vec::new();
        if widget.is::<gtk::WindowHandle>() {
            found.push(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            found.extend(handles(&current));
            child = current.next_sibling();
        }
        found
    }

    fn middle(widget: &gtk::Widget, window: &gtk::Widget) -> (f64, f64) {
        let bounds = widget.compute_bounds(window).unwrap();
        (f64::from(bounds.x() + bounds.width() / 2.0), f64::from(bounds.y() + bounds.height() / 2.0))
    }

    #[gtk::test]
    fn only_the_title_bar_moves_the_window() {
        // No display (the sandboxed build): nothing to lay out.
        if !gtk::is_initialized() || adw::init().is_err() {
            return;
        }
        let page = adw::ToolbarView::new();
        page.add_top_bar(&adw::HeaderBar::new());
        page.set_content(Some(&gtk::Label::new(Some("behind"))));
        let window = adw::Window::builder().default_width(900).default_height(700).content(&page).build();
        install();
        let face = adw::ToolbarView::new();
        face.add_top_bar(&adw::HeaderBar::new());
        face.set_content(Some(&gtk::Label::new(Some("settings"))));
        let dialog = adw::Dialog::builder().content_width(500).content_height(400).child(&face).build();
        window.present();
        dialog.present(Some(&window));
        let context = glib::MainContext::default();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < until {
            context.iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        let window: gtk::Window = window.upcast();
        let root: &gtk::Widget = window.upcast_ref();
        // Through the gesture `install` added, as a press would.
        let gesture = root
            .observe_controllers()
            .iter::<glib::Object>()
            .flatten()
            .filter_map(|controller| controller.downcast::<gtk::GestureClick>().ok())
            .find(|controller| controller.name().as_deref() == Some("kc-dialog-drag"))
            .expect("the window is watched");
        let press = |x: f64, y: f64| gesture.emit_by_name::<()>("pressed", &[&1i32, &x, &y]);

        let bottom = title_bar_bottom(root).expect("the window has a title bar");
        assert!((30.0..80.0).contains(&bottom), "{bottom}");
        let all = handles(root);
        let own = all.iter().find(|handle| !in_dialog(handle)).unwrap();
        let headers = handles(face.upcast_ref());
        assert!(headers.len() > 1, "libadwaita puts one handle in another");
        let dimming = all.iter().find(|handle| handle.css_name() == "dimming").unwrap();
        for handle in headers.iter().chain([own, dimming]) {
            assert_eq!(phases(handle), [gtk::PropagationPhase::Bubble; 2]);
        }

        let (x, y) = middle(&headers[0], root);
        press(x, y);
        for handle in up_from(root.pick(x, y, gtk::PickFlags::DEFAULT)).filter(|widget| headers.contains(widget)) {
            assert_eq!(phases(&handle), [gtk::PropagationPhase::None; 2], "the dialog's header bar");
        }
        press(20.0, 600.0);
        assert_eq!(phases(dimming), [gtk::PropagationPhase::None; 2], "beside the dialog");
        press(20.0, bottom / 2.0);
        assert_eq!(phases(dimming), [gtk::PropagationPhase::Bubble; 2], "over the title bar");
        assert_eq!(phases(own), [gtk::PropagationPhase::Bubble; 2], "the title bar itself");
        window.destroy();
    }
}
