//! A record of hitches: while a smooth scroll glides, frames come one after
//! another, so a gap of several frames is the window being held. Each one
//! goes to `stalls.log` in the cache folder with what the window did just
//! before (the marks below), to find what held it without guessing.
//!
//! Work worth suspecting leaves a [`mark`] (cheap: a few in a ring).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Write;
use std::time::{Duration, Instant};

/// How many recent marks a stall is reported with.
const KEPT: usize = 24;
/// How long ago a mark may be and still be reported with a stall.
const RECENT: Duration = Duration::from_millis(1500);
/// The log stops growing past this (it is for looking at, not keeping).
const MAX_LOG: u64 = 512 * 1024;

thread_local! {
    static MARKS: RefCell<VecDeque<(Instant, String)>> = RefCell::new(VecDeque::with_capacity(KEPT));
}

/// Notes that `what` happened now (and took `took`, when timed).
pub(crate) fn mark(what: impl Into<String>, took: Option<Duration>) {
    let what = match took {
        Some(took) => format!("{} ({:.1} ms)", what.into(), took.as_secs_f64() * 1000.0),
        None => what.into(),
    };
    MARKS.with_borrow_mut(|marks| {
        if marks.len() == KEPT {
            marks.pop_front();
        }
        marks.push_back((Instant::now(), what));
    });
}

/// Whether a gap of `gap_us` between frames, where frames come every
/// `interval_us` (0: unknown, 60 Hz then), is a stall: three frames or
/// more, and at least 25 ms.
pub(crate) fn is_stall(gap_us: i64, interval_us: i64) -> bool {
    let interval = if interval_us > 0 { interval_us } else { 16_667 };
    gap_us >= 3 * interval && gap_us >= 25_000
}

/// The report of a stall of `gap_us`, with the marks from before it (oldest
/// first, each with how long before the stall's end it was).
pub(crate) fn report(gap_us: i64, now: Instant, marks: &[(Instant, String)]) -> String {
    let mut text = format!(
        "{} stall of {:.1} ms while scrolling\n",
        glib_time(),
        gap_us as f64 / 1000.0
    );
    for (at, what) in marks {
        let before = now.saturating_duration_since(*at);
        if before <= RECENT {
            text += &format!("  {:>7.1} ms before: {what}\n", before.as_secs_f64() * 1000.0);
        }
    }
    text
}

fn glib_time() -> String {
    gtk::glib::DateTime::now_local()
        .ok()
        .and_then(|time| time.format("%F %T").ok())
        .map(|text| text.to_string())
        .unwrap_or_default()
}

/// A gap of `gap_us` between gliding frames, `interval_us` apart normally:
/// written down if it is a stall.
pub(crate) fn frame_gap(gap_us: i64, interval_us: i64) {
    if !is_stall(gap_us, interval_us) {
        return;
    }
    let now = Instant::now();
    let marks: Vec<(Instant, String)> = MARKS.with_borrow(|marks| marks.iter().cloned().collect());
    let text = report(gap_us, now, &marks);
    tracing::info!("{}", text.trim_end());
    let Ok(dir) = kc_core::paths::cache_dir() else {
        return;
    };
    let path = dir.join("stalls.log");
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_LOG) {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(text.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stall_is_three_frames_and_25_ms() {
        // 144 Hz: 7 ms frames. A dropped frame or two is not reported.
        assert!(!is_stall(14_000, 6_944));
        assert!(!is_stall(21_000, 6_944));
        assert!(is_stall(30_000, 6_944));
        // 60 Hz: three frames is 50 ms.
        assert!(!is_stall(40_000, 16_667));
        assert!(is_stall(50_001, 16_667));
        // Unknown rate: as 60 Hz.
        assert!(is_stall(60_000, 0));
    }

    #[test]
    fn a_report_names_what_came_just_before() {
        let now = Instant::now();
        let marks = vec![
            (now - Duration::from_secs(5), "long ago".to_owned()),
            (now - Duration::from_millis(40), "history page (2.0 ms)".to_owned()),
            (now - Duration::from_millis(5), "row slice".to_owned()),
        ];
        let text = report(48_000, now, &marks);
        assert!(text.contains("stall of 48.0 ms"));
        assert!(!text.contains("long ago"));
        let page = text.find("history page").expect("the page");
        let slice = text.find("row slice").expect("the slice");
        assert!(page < slice, "oldest first:\n{text}");
    }
}
