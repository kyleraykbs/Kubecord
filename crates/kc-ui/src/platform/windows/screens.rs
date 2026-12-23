//! Writes to the log how things are drawn: each screen's size and scale, the
//! scale the window has, and what draws it. At the start and when it changes.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::gdk;
use gtk::prelude::*;

use crate::shell::AppState;

pub(super) fn watch(app: &Rc<AppState>) {
    app.window.connect_realize(|window| {
        let Some(surface) = window.surface() else { return };
        let last = Rc::new(RefCell::new(String::new()));
        log_screens(&surface, &last);
        let again = last.clone();
        surface.connect_scale_notify(move |surface| log_screens(surface, &again));
        surface.connect_enter_monitor(move |surface, _| log_screens(surface, &last));
        if let Some(renderer) = window.renderer() {
            let (card, version) = open_gl(&surface).unwrap_or_default();
            let software = renderer.type_().name() == "GskCairoRenderer"
                || ["GDI Generic", "llvmpipe", "SwiftShader", "Basic Render"]
                    .iter()
                    .any(|name| card.contains(name));
            tracing::info!(renderer = renderer.type_().name(), card, version, software, "drawing");
        }
    });
}

/// Logs the screens if anything differs from `last`.
fn log_screens(surface: &gdk::Surface, last: &RefCell<String>) {
    let screens: Vec<String> = surface
        .display()
        .monitors()
        .iter::<gdk::Monitor>()
        .flatten()
        .map(|screen| {
            let (size, scale) = (screen.geometry(), screen.scale());
            format!(
                "{:.0}x{:.0} at {:.0} %, {} Hz",
                f64::from(size.width()) * scale,
                f64::from(size.height()) * scale,
                scale * 100.0,
                screen.refresh_rate() / 1000
            )
        })
        .collect();
    let window = format!("{:.0} %", surface.scale() * 100.0);
    let now = format!("{screens:?} {window}");
    if *last.borrow() != now {
        tracing::info!(?screens, window, "screens");
        *last.borrow_mut() = now;
    }
}

/// The card and version OpenGL works with, if GTK can use it.
fn open_gl(surface: &gdk::Surface) -> Option<(String, String)> {
    use windows::Win32::Graphics::OpenGL::{GL_RENDERER, GL_VERSION, glGetString};
    let context = surface.create_gl_context().ok()?;
    context.realize().ok()?;
    context.make_current();
    let text = |name| {
        // SAFETY: the context is current; the text belongs to the driver and
        // stays while it is.
        unsafe {
            let text = glGetString(name);
            (!text.is_null()).then(|| std::ffi::CStr::from_ptr(text.cast()).to_string_lossy().into_owned())
        }
    };
    let found = text(GL_RENDERER).zip(text(GL_VERSION));
    gdk::GLContext::clear_current();
    found
}
