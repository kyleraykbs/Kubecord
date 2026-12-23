//! Writes to the log how things are drawn: each screen's size and scale, the
//! scale the window has, and what draws it. At the start and when it changes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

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
            super::drawing::watch(window, &renderer);
        }
        if let Some(clock) = window.frame_clock() {
            time_paints(&clock);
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

/// Logs after ten seconds and then once a minute, if anything was drawn, how long that took.
fn time_paints(clock: &gdk::FrameClock) {
    let began: Rc<Cell<Option<Instant>>> = Rc::default();
    let laid_out = began.clone();
    // After GTK's own handler: what follows is the painting.
    clock.connect_layout(move |_| laid_out.set(Some(Instant::now())));
    let since = Cell::new(Instant::now());
    let every = Cell::new(Duration::from_secs(10));
    let took: RefCell<Vec<Duration>> = RefCell::default();
    clock.connect_after_paint(move |_| {
        let Some(began) = began.take() else { return };
        let mut took = took.borrow_mut();
        took.push(began.elapsed());
        if since.get().elapsed() < every.get() {
            return;
        }
        took.sort_unstable();
        let at = |percent: usize| took[(took.len() - 1) * percent / 100].as_secs_f32() * 1000.0;
        tracing::info!(frames = took.len(), median_ms = at(50), slowest_twentieth_ms = at(95), worst_ms = at(100), "painting");
        if let Some([frames, swapping, worst]) = take_swaps() {
            tracing::info!(
                frames,
                mean_ms = swapping as f32 / frames as f32 / 1000.0,
                worst_ms = worst as f32 / 1000.0,
                "handing frames of all windows to the screen"
            );
        }
        took.clear();
        since.set(Instant::now());
        every.set(Duration::from_secs(60));
    });
}

/// What our GTK counted since the last call (`time-the-swap.patch`):
/// frames, and in microseconds all swaps together and the longest.
fn take_swaps() -> Option<[u64; 3]> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::core::{s, w};
    let mut counted = [0; 3];
    // SAFETY: the function is ours and fills three numbers.
    unsafe {
        let gtk = GetModuleHandleW(w!("libgtk-4-1.dll")).ok()?;
        let take = GetProcAddress(gtk, s!("kubecord_take_swaps"))?;
        let take: unsafe extern "C" fn(*mut u64) = std::mem::transmute(take);
        take(counted.as_mut_ptr());
    }
    (counted[0] > 0).then_some(counted)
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
