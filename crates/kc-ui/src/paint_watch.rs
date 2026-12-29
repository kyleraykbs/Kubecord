//! Notices a click after which the window paints nothing, and logs which of
//! two things held it: this program (its main loop was busy), or the desktop
//! (the loop was free, but no frame was given to paint in; a resize gives
//! one).

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

/// A click is answered by a frame well within this.
const LATE: Duration = Duration::from_millis(600);
/// The timer this much later than asked means the loop was busy.
const BUSY: Duration = Duration::from_millis(200);
/// Looks this many times before giving up.
const LOOKS: u32 = 10;

thread_local! {
    static CLICKED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Whether the mouse button went down long enough ago for the pressed look
/// to be on the screen.
pub(crate) fn press_was_seen() -> bool {
    CLICKED.get().is_some_and(|clicked| (Duration::from_millis(40)..Duration::from_secs(2)).contains(&clicked.elapsed()))
}

/// Logs what a click on a channel waited for: until it was opened, until
/// the window was filled, and until that was drawn. Call it first; what it
/// returns, when the window is filled.
pub(crate) fn channel_opens(window: &impl IsA<gtk::Widget>, channel: kc_core::Snowflake) -> impl FnOnce() + 'static {
    let since_click = CLICKED.take().map(|clicked| clicked.elapsed());
    // Now, too: what goes wrong in it may be the last thing told.
    tracing::info!(%channel, "a channel opens");
    let clock = window.as_ref().frame_clock();
    let began = Instant::now();
    move || {
        let filled = began.elapsed();
        let Some(clock) = clock else { return };
        let handler: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let own = handler.clone();
        handler.set(Some(clock.connect_after_paint(move |clock| {
            if let Some(handler) = own.take() {
                clock.disconnect(handler);
            }
            tracing::info!(%channel, ?since_click, ?filled, drawn = ?began.elapsed(), "a channel was opened");
        })));
        clock.request_phase(gtk::gdk::FrameClockPhase::PAINT);
    }
}

pub(crate) fn install(window: &impl IsA<gtk::Widget>) {
    let click = gtk::GestureClick::new();
    click.set_button(0);
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let watched = window.as_ref().downgrade();
    click.connect_pressed(move |_, _, _, _| {
        if let Some(clock) = watched.upgrade().and_then(|window| window.frame_clock()) {
            watch(clock);
        }
    });
    window.add_controller(click);
}

fn watch(clock: gtk::gdk::FrameClock) {
    let clicked = Instant::now();
    CLICKED.set(Some(clicked));
    let painted = Rc::new(Cell::new(None::<Duration>));
    let seen = painted.clone();
    let mut handler = Some(clock.connect_after_paint(move |_| {
        if seen.get().is_none() {
            seen.set(Some(clicked.elapsed()));
        }
    }));
    clock.request_phase(gtk::gdk::FrameClockPhase::PAINT);
    let mut looks = 0;
    glib::timeout_add_local(LATE, move || {
        looks += 1;
        let waited = clicked.elapsed();
        let after = painted.get();
        match after {
            Some(after) if after > LATE => tracing::warn!(?after, "a click was painted late"),
            None if looks == 1 || looks == LOOKS => {
                let why = if waited > LATE * looks + BUSY { "the window was busy" } else { "the desktop gave no frame" };
                tracing::warn!(?waited, why, "a click has not been painted");
            }
            _ => {}
        }
        if after.is_none() && looks < LOOKS {
            return glib::ControlFlow::Continue;
        }
        if let Some(handler) = handler.take() {
            clock.disconnect(handler);
        }
        glib::ControlFlow::Break
    });
}
