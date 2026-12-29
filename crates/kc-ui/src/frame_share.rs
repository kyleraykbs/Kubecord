//! One time limit per frame for everything that loads.
//!
//! Channels, members, inbox cards and message rows each came a few a frame,
//! with a limit of its own: together, all at once after a click on a server,
//! they went over the frame. Now they share one, a part of however long a
//! frame is on this screen (16.7 ms at 60 Hz, 8.3 at 120). The messages go
//! first; what they took is not there for the others.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gtk::prelude::*;

/// A frame at 60 Hz, which the limits asked for are meant for.
const AT_60: Duration = Duration::from_micros(16_667);
/// The part of a frame that loading may take. Laying out and painting what
/// was made comes on top of it.
const PART: f64 = 0.35;
/// Everyone gets on by a little each frame, whoever came before.
const LEAST: Duration = Duration::from_micros(250);

#[derive(Clone, Copy)]
struct Frame {
    began: Instant,
    interval: Duration,
    spent: Duration,
}

thread_local! {
    static FRAME: Cell<Option<Frame>> = const { Cell::new(None) };
}

/// Tells the frames of `window` apart, and how long they are.
pub(crate) fn watch(window: &impl IsA<gtk::Widget>) {
    window.as_ref().connect_realize(|window| {
        let Some(clock) = window.frame_clock() else { return };
        clock.connect_before_paint(|clock| {
            let interval = clock.refresh_info(clock.frame_time()).0;
            let interval = if interval > 0 { Duration::from_micros(interval as u64) } else { AT_60 };
            // A screen that says something odd: as 60 to 240 Hz at most.
            begin(interval.clamp(AT_60 / 4, AT_60));
        });
    });
}

fn begin(interval: Duration) {
    FRAME.set(Some(Frame { began: Instant::now(), interval, spent: Duration::ZERO }));
}

/// This frame; where none is drawn (nothing changes) one goes by all the same.
fn frame() -> Frame {
    let now = Instant::now();
    let known = FRAME.get();
    let interval = known.map_or(AT_60, |frame| frame.interval);
    let frame = known
        .filter(|frame| now - frame.began < interval)
        .unwrap_or(Frame { began: now, interval, spent: Duration::ZERO });
    FRAME.set(Some(frame));
    frame
}

/// How long a frame is on this screen.
pub(crate) fn interval() -> Duration {
    FRAME.get().map_or(AT_60, |frame| frame.interval)
}

/// `at_60`, meant for a frame of 60 Hz, for one of this screen.
pub(crate) fn scaled(at_60: Duration) -> Duration {
    at_60.mul_f64(interval().as_secs_f64() / AT_60.as_secs_f64())
}

/// How many rows a frame, where `at_60` are right at 60 Hz: as many a second on
/// a faster screen, so fewer in each of its frames. Two at least.
pub(crate) fn each_frame(at_60: usize) -> usize {
    let share = interval().as_secs_f64() / AT_60.as_secs_f64();
    ((at_60 as f64 * share).ceil() as usize).max(2)
}

/// Something that loads took this much of the frame.
pub(crate) fn spend(took: Duration) {
    let mut frame = frame();
    frame.spent += took;
    FRAME.set(Some(frame));
}

/// One loader's turn in a frame.
pub(crate) struct Turn {
    began: Instant,
    may_take: Duration,
}

/// A turn of at most `at_60` (at 60 Hz), or what is left of the frame's
/// share. Make one thing, then ask [`Turn::is_over`].
pub(crate) fn turn(at_60: Duration) -> Turn {
    let frame = frame();
    let left = frame.interval.mul_f64(PART).saturating_sub(frame.spent);
    Turn { began: Instant::now(), may_take: scaled(at_60).min(left).max(LEAST) }
}

impl Turn {
    pub(crate) fn is_over(&self) -> bool {
        self.began.elapsed() >= self.may_take
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        spend(self.began.elapsed());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn loaders_share_one_frame() {
        // Long frames, so that none ends during the test.
        FRAME.set(Some(Frame { began: Instant::now(), interval: Duration::from_secs(10_000), spent: Duration::ZERO }));
        let share = Duration::from_secs(3500);
        assert!(turn(AT_60).may_take <= share);
        spend(share - 2 * MS);
        assert!(turn(AT_60).may_take <= 2 * MS, "only what is left");
        spend(share);
        assert_eq!(turn(AT_60).may_take, LEAST, "but never nothing");
    }

    #[test]
    fn limits_follow_the_screen() {
        begin(AT_60 / 2);
        let half = scaled(4 * MS);
        assert!((half.as_secs_f64() - 0.002).abs() < 0.00001, "{half:?}");
        assert_eq!((each_frame(5), each_frame(4), each_frame(1)), (3, 2, 2));
        FRAME.set(None);
        assert_eq!(scaled(4 * MS), 4 * MS);
        assert_eq!(each_frame(5), 5);
    }

    #[test]
    fn a_frame_goes_by_even_where_none_is_drawn() {
        begin(5 * MS);
        spend(5 * MS);
        std::thread::sleep(6 * MS);
        assert!(turn(AT_60).may_take > LEAST);
    }
}
