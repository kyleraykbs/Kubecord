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
            time_resizes(&clock, &surface);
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
        if let Some(steps) = paint_steps() {
            tracing::info!(steps, "steps of painting, on average and at most, in ms");
        }
        if let Some([frames, preparing, sending, steps, uploads, drawn, all]) = draw_parts() {
            let each = |all: u64| all as f32 / frames as f32;
            tracing::info!(
                preparing_ms = each(preparing) / 1000.0,
                sending_ms = each(sending) / 1000.0,
                steps = each(steps),
                uploads = each(uploads),
                of_the_window_percent = drawn as f32 / all.max(1) as f32 * 100.0,
                "drawing a frame, on average"
            );
        }
        took.clear();
        since.set(Instant::now());
        every.set(Duration::from_secs(60));
    });
}

/// What our GTK counted since the last call, by the exported function
/// `name`; its first number is how many frames.
fn counted<const N: usize>(name: windows::core::PCSTR) -> Option<[u64; N]> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::core::w;
    let mut counted = [0; N];
    // SAFETY: the function is ours and fills that many numbers.
    unsafe {
        let gtk = GetModuleHandleW(w!("libgtk-4-1.dll")).ok()?;
        let take = GetProcAddress(gtk, name)?;
        let take: unsafe extern "C" fn(*mut u64) = std::mem::transmute(take);
        take(counted.as_mut_ptr());
    }
    (counted[0] > 0).then_some(counted)
}

/// Frames, and in microseconds all swaps together and the longest
/// (`time-the-swap.patch`).
fn take_swaps() -> Option<[u64; 3]> {
    counted(windows::core::s!("kubecord_take_swaps"))
}

/// Which step of painting took how long, on average and at most
/// (`time-the-paint.patch`).
fn paint_steps() -> Option<String> {
    let counted: [u64; 11] = counted(windows::core::s!("kubecord_take_paint_steps"))?;
    let steps = ["context", "wait for a frame", "begin", "draw", "hand over"];
    let told: Vec<String> = steps
        .iter()
        .zip(counted[1..].chunks(2))
        .map(|(step, took)| format!("{step} {:.1} ({:.0})", took[0] as f64 / counted[0] as f64 / 1000.0, took[1] as f64 / 1000.0))
        .collect();
    Some(told.join(", "))
}

/// Frames, microseconds preparing and sending them, steps, uploads, and the
/// pixels drawn of those there were (`only-what-changed.patch`).
fn draw_parts() -> Option<[u64; 7]> {
    counted(windows::core::s!("kubecord_take_draw_parts"))
}

/// Logs each time the window was resized for a while: how often it was
/// drawn meanwhile, and what a frame took.
fn time_resizes(clock: &gdk::FrameClock, surface: &gdk::Surface) {
    /// Frames in a row with a new size: when the first began and the last
    /// ended, and what the layouts and the painting took.
    #[derive(Default)]
    struct Resize {
        began: Option<Instant>,
        ended: Option<Instant>,
        layouts: Vec<Duration>,
        paints: Vec<Duration>,
    }
    let resize: Rc<RefCell<Resize>> = Rc::default();
    let frame: Rc<Cell<Option<Instant>>> = Rc::default();
    let laid_out: Rc<Cell<Option<Instant>>> = Rc::default();
    let begun = frame.clone();
    clock.connect_before_paint(move |_| begun.set(Some(Instant::now())));
    let done = laid_out.clone();
    clock.connect_layout(move |_| done.set(Some(Instant::now())));
    let size = Cell::new((surface.width(), surface.height()));
    let surface = surface.downgrade();
    clock.connect_after_paint(move |_| {
        let (Some(surface), Some(began), Some(laid_out)) = (surface.upgrade(), frame.take(), laid_out.take()) else { return };
        let now = (surface.width(), surface.height());
        if size.replace(now) == now {
            return;
        }
        let first = {
            let mut resize = resize.borrow_mut();
            resize.layouts.push(laid_out.duration_since(began));
            resize.paints.push(laid_out.elapsed());
            resize.ended = Some(Instant::now());
            let first = resize.began.is_none();
            resize.began.get_or_insert(began);
            first
        };
        if !first {
            return;
        }
        let resize = resize.clone();
        gtk::glib::timeout_add_local(Duration::from_millis(500), move || {
            if resize.borrow().ended.is_some_and(|ended| ended.elapsed() < Duration::from_millis(500)) {
                return gtk::glib::ControlFlow::Continue;
            }
            let Resize { began, ended, mut layouts, mut paints } = resize.take();
            if let (Some(began), Some(ended)) = (began, ended)
                && layouts.len() >= 5
            {
                let middle = |all: &mut Vec<Duration>| {
                    all.sort_unstable();
                    all[all.len() / 2].as_secs_f32() * 1000.0
                };
                let seconds = ended.duration_since(began).as_secs_f32();
                tracing::info!(
                    frames = layouts.len(),
                    per_second = layouts.len() as f32 / seconds,
                    layout_ms = middle(&mut layouts),
                    paint_ms = middle(&mut paints),
                    "the window was resized"
                );
            }
            gtk::glib::ControlFlow::Break
        });
    });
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
