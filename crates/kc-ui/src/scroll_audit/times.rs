//! `KUBECORD_AUDIT_TIMES`: how long the frames of a scroll take. The same
//! conversation as the audit's, with everyone's picture, scrolled up twice:
//! first with the older pages loading ("loading"), then with everything there
//! ("again"). Prints for each the median, 95th percentile and longest of
//!
//! - layout: from the start of a frame to its painting (the glide's step,
//!   rows being built, styles, layout);
//! - paint: drawing and handing the frame over;
//! - frame: both;
//! - apart: from one painted frame to the next,
//!
//! and how many frames took longer than 120 Hz allows, or came later than
//! one and a half of the hidden display's frames after the one before
//! (`KC_HZ=120 scripts/headless`). `KUBECORD_AUDIT_TIMES=big` does it in an
//! account with many servers. `KC_TIMING` prints each frame over 4 ms.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, glib};
use kc_core::Snowflake;

use super::CHANNEL;
use crate::shell::AppState;

/// A frame at 120 Hz.
const FRAME_MS: f64 = 1000.0 / 120.0;

pub(super) fn wanted() -> bool {
    std::env::var_os("KUBECORD_AUDIT_TIMES").is_some_and(|on| !on.is_empty())
}

/// How many pages of older messages there are (`KUBECORD_AUDIT_PAGES`).
pub(super) fn pages() -> u32 {
    std::env::var("KUBECORD_AUDIT_PAGES").ok().and_then(|pages| pages.parse().ok()).unwrap_or(super::PAGES)
}

/// Someone's picture, as large as Discord sends one for the chat.
pub(super) fn face(id: u64) -> Option<gdk::Texture> {
    const SIDE: usize = 80;
    let pixels: Vec<u8> = (0..SIDE * SIDE)
        .flat_map(|at| [(at % SIDE * 3) as u8, (at / SIDE * 3) as u8, (id * 60) as u8, 255])
        .collect();
    let bytes = glib::Bytes::from_owned(pixels);
    Some(gdk::MemoryTexture::new(SIDE as i32, SIDE as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, SIDE * 4).upcast())
}

/// One frame (ms).
struct Frame {
    layout: f64,
    paint: f64,
    /// Since the one before, while the view was moving.
    apart: Option<f64>,
}

fn say(part: &str, frames: &[Frame]) {
    let line = |name: &str, mut all: Vec<f64>| {
        all.sort_unstable_by(f64::total_cmp);
        let at = |percent: usize| all.get((all.len().max(1) - 1) * percent / 100).copied().unwrap_or(0.0);
        format!("{name} {:.2} {:.2} {:.2}", at(50), at(95), at(100))
    };
    let whole = |frame: &Frame| frame.layout + frame.paint;
    let apart: Vec<f64> = frames.iter().filter_map(|frame| frame.apart).collect();
    eprintln!(
        "times: {part}: {} frames; {}; {}; {}; {}; {} too long, {} late",
        frames.len(),
        line("layout", frames.iter().map(|frame| frame.layout).collect()),
        line("paint", frames.iter().map(|frame| frame.paint).collect()),
        line("frame", frames.iter().map(whole).collect()),
        line("apart", apart.clone()),
        frames.iter().filter(|frame| whole(frame) > FRAME_MS).count(),
        apart.iter().filter(|apart| **apart > FRAME_MS * 1.5).count(),
    );
}

impl AppState {
    pub(super) fn time_frames(self: &Rc<Self>) {
        let Some(clock) = self.window.frame_clock() else { return };
        let frames: Rc<RefCell<Vec<Frame>>> = Rc::default();
        let began = Rc::new(Cell::new(None::<Instant>));
        let laid_out = Rc::new(Cell::new(None::<Instant>));
        let start = began.clone();
        clock.connect_before_paint(move |_| start.set(Some(Instant::now())));
        let lay = laid_out.clone();
        // The layout can run again: the last one counts.
        clock.connect_layout(move |_| lay.set(Some(Instant::now())));
        let last = Cell::new(None::<Instant>);
        let told = std::env::var_os("KC_TIMING").is_some();
        let (seen, scroll) = (frames.clone(), self.messages_scroll.clone());
        clock.connect_after_paint(move |_| {
            let now = Instant::now();
            let gliding = crate::smooth_scroll::glide_state(&scroll).is_some();
            let before = last.replace(gliding.then_some(now));
            let (Some(began), Some(laid_out)) = (began.take(), laid_out.take()) else { return };
            if gliding || before.is_some() {
                let ms = |from: Instant, to: Instant| to.duration_since(from).as_secs_f64() * 1000.0;
                if told && ms(began, now) > 4.0 {
                    eprintln!("timing: frame: layout {:.1} paint {:.1}", ms(began, laid_out), ms(laid_out, now));
                }
                seen.borrow_mut().push(Frame {
                    layout: ms(began, laid_out),
                    paint: ms(laid_out, now),
                    apart: before.map(|before| ms(before, now)),
                });
            }
        });
        let renderer = self.window.renderer().map(|renderer| renderer.type_().name());
        eprintln!("times: {}x{} drawn by {renderer:?}", self.window.width(), self.window.height());
        let app = self.clone();
        glib::spawn_future_local(async move {
            let view = app.messages_scroll.vadjustment();
            for part in ["loading", "again"] {
                frames.borrow_mut().clear();
                let began = Instant::now();
                let mut step = 0u32;
                loop {
                    let all_loaded = app
                        .with_session(|session| {
                            session.history.get(&Snowflake::new(CHANNEL)).is_some_and(|history| history.reached_top && !history.loading)
                        })
                        .unwrap_or(false);
                    if (all_loaded && view.value() <= 0.5) || began.elapsed() > super::LIMIT {
                        break;
                    }
                    // As the audit spins the wheel.
                    if step % 18 < 14 {
                        crate::smooth_scroll::glide_by(&app.messages_scroll, -1.5);
                    }
                    step += 1;
                    glib::timeout_future(Duration::from_millis(45)).await;
                }
                say(part, &frames.borrow());
                view.set_value(view.upper());
                glib::timeout_future(Duration::from_millis(1500)).await;
            }
            eprintln!("times: {} rows, {:.0} px", app.messages_shown(), view.upper());
            std::process::exit(0);
        });
    }
}
