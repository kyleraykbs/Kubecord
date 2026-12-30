//! Logs how smooth each scroll through messages was.
//!
//! `stalls` tells only of what held the window for 50 ms and more. A scroll
//! feels rough well before that.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

/// A scroll is over when nothing has moved for this long.
const OVER: Duration = Duration::from_millis(250);
/// Frames of a scroll too short to say anything of.
const FEW: u32 = 12;

thread_local! {
    static ROWS: Cell<usize> = const { Cell::new(0) };
    /// All there ever were.
    static BUILT: Cell<usize> = const { Cell::new(0) };
}

/// Whether a view with first `before`, then `now` px below its top moves too
/// little in a frame for a late one to be seen: the end of a glide.
pub(crate) fn still(before: f64, now: f64) -> bool {
    (now - before).abs() < 3.0
}

/// Messages were built in this frame.
pub(crate) fn rows_built(count: usize) {
    ROWS.set(ROWS.get() + count);
    BUILT.set(BUILT.get() + count);
}

#[derive(Clone, Copy)]
struct Scroll {
    moved: Instant,
    /// What was below the view, whatever goes in above it.
    below: f64,
    /// Moved since the frame before, enough to see it stop.
    moving: bool,
    frame: Instant,
    frames: u32,
    late: u32,
    late_with_rows: u32,
    rows: usize,
    worst: Duration,
}

impl Scroll {
    /// The frame that began at `now`, with `rows` built in the one before.
    fn frame(&mut self, now: Instant, rows: usize, interval: Duration) {
        let took = now - self.frame;
        self.frame = now;
        self.frames += 1;
        self.rows += rows;
        self.worst = self.worst.max(took);
        // Between two turns of the wheel nothing moves, and nobody sees it.
        let moving = std::mem::take(&mut self.moving);
        if moving && took > interval.mul_f64(1.6) {
            self.late += 1;
            self.late_with_rows += u32::from(rows > 0);
        }
    }
}

/// Watches the scrolls of `scroll`.
pub(crate) fn watch(scroll: &gtk::ScrolledWindow) {
    let under_way: Rc<Cell<Option<Scroll>>> = Rc::default();
    let target = scroll.downgrade();
    scroll.vadjustment().connect_value_changed(move |_| {
        let now = Instant::now();
        if let Some(mut now_scrolling) = under_way.get() {
            now_scrolling.moved = now;
            under_way.set(Some(now_scrolling));
            return;
        }
        let Some(scroll) = target.upgrade() else { return };
        ROWS.set(0);
        under_way.set(Some(Scroll { moved: now, below: f64::NAN, moving: false, frame: now, frames: 0, late: 0, late_with_rows: 0, rows: 0, worst: Duration::ZERO }));
        let state = under_way.clone();
        scroll.add_tick_callback(move |scroll, _| {
            let now = Instant::now();
            let Some(mut this) = state.get() else { return glib::ControlFlow::Break };
            if now - this.moved > OVER {
                state.set(None);
                let seen = SEEN.get();
                SEEN.set((seen.0 + this.frames, seen.1 + this.late, seen.2 + this.late_with_rows));
                if this.frames >= FEW {
                    tracing::info!(frames = this.frames, late = this.late, late_with_rows = this.late_with_rows, rows = this.rows,
                        worst_ms = this.worst.as_millis() as u64, "messages were scrolled");
                }
                return glib::ControlFlow::Break;
            }
            let at = scroll.vadjustment();
            let below = at.upper() - at.value();
            this.moving = !still(std::mem::replace(&mut this.below, below), below);
            this.frame(now, ROWS.take(), crate::frame_share::interval());
            state.set(Some(this));
            glib::ControlFlow::Continue
        });
    });
}

thread_local! {
    /// The scrolls logged: frames, those late, and those with rows of them.
    static SEEN: Cell<(u32, u32, u32)> = const { Cell::new((0, 0, 0)) };
}

impl crate::shell::AppState {
    /// Demo `wheel-history`: a chat is scrolled up by wheel, three steps and a
    /// pause, while older pages come. With `KUBECORD_AUDIT_ROWS_LATE` a frame
    /// with rows built in it takes that many ms more. Says how many frames
    /// were late while the view moved. Ends with PASS once a good way up.
    pub(crate) fn wheel_history(self: &Rc<Self>, store: &kc_state::Store) {
        use kc_core::Snowflake;
        use serde_json::json;
        let channel = Snowflake::new(8_800_003);
        store.apply("CHANNEL_CREATE", &json!({"id": channel.to_string(), "type": 1, "recipients": [{"id": "2", "username": "ada"}]}));
        self.with_session_mut(|session| session.fetched.insert(channel));
        let page = move |before: u64, count: u64| -> Vec<kc_state::Message> {
            (before.saturating_sub(count)..before)
                .filter_map(|n| {
                    serde_json::from_value(json!({"id": n.to_string(), "channel_id": channel.to_string(), "type": 0,
                        "content": format!("Message {n} {}", "and a few words more ".repeat((n % 9) as usize)),
                        "author": {"id": (2 + n % 2).to_string(), "username": if n % 2 == 0 { "ada" } else { "grace" }},
                        "timestamp": "2026-12-28T12:00:00+00:00", "attachments": [], "embeds": [], "mentions": []}))
                    .ok()
                })
                .collect()
        };
        crate::chat::set_history_source(Some(Rc::new(move |_, before: Snowflake, limit| (page(before.get(), limit.into()), 250))));
        store.load_history(channel, page(9_000_000_000, kc_app::pages::initial_page(self.window.height()).into()));
        if let Some(channel) = store.read(|state| state.channels.get(&channel).cloned()) {
            self.open_channel(channel);
        }
        if let Some(late) = std::env::var("KUBECORD_AUDIT_ROWS_LATE").ok().and_then(|ms| ms.parse::<u64>().ok())
            && let Some(clock) = self.window.frame_clock()
        {
            let before = Cell::new(0);
            clock.connect_layout(move |_| {
                if before.replace(BUILT.get()) != BUILT.get() {
                    std::thread::sleep(Duration::from_millis(late));
                }
            });
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            let pause = |ms| glib::timeout_future(Duration::from_millis(ms));
            pause(500).await;
            let at = app.messages_scroll.vadjustment();
            // `KUBECORD_AUDIT_WHEEL`: steps a turn, instead of three.
            let steps = std::env::var("KUBECORD_AUDIT_WHEEL").ok().and_then(|steps| steps.parse().ok()).unwrap_or(3);
            let mut top = 0;
            for _ in 0..40 {
                for _ in 0..steps {
                    crate::smooth_scroll::glide_by(&app.messages_scroll, -1.0);
                    pause(45).await;
                }
                pause(180).await;
                top += u32::from(at.value() < 1.0);
            }
            pause(600).await;
            let (frames, late, with_rows) = SEEN.get();
            let rows = app.chat.borrow().rows.len();
            eprintln!("wheel-history: {frames} frames, {late} late while moving, {with_rows} of them with messages built; {rows} messages; at the very top after {top} of 40 turns");
            eprintln!("wheel-history: {}", if rows > 60 { "PASS" } else { "FAULT" });
            app.window.close();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_frames_are_told_apart_by_what_was_built_in_them() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let mut scroll = Scroll { moved: start, below: 0.0, moving: true, frame: start, frames: 0, late: 0, late_with_rows: 0, rows: 0, worst: Duration::ZERO };
        scroll.frame(start + ms(7), 3, ms(7));
        scroll.moving = true;
        scroll.frame(start + ms(37), 3, ms(7));
        scroll.moving = true;
        scroll.frame(start + ms(57), 0, ms(7));
        // It stood still.
        scroll.frame(start + ms(87), 3, ms(7));
        assert_eq!((scroll.frames, scroll.late, scroll.late_with_rows, scroll.rows, scroll.worst), (4, 2, 1, 9, ms(30)));
    }
}
