//! How long a call has been going: labels that tick once a second, for
//! occupied voice channels and DM calls (whether or not you are in them).

use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;
use kc_state::CallStart;

thread_local! {
    /// Every label showing a call's length, and when its call began.
    static LABELS: RefCell<Vec<(glib::WeakRef<gtk::Label>, CallStart)>> = const { RefCell::new(Vec::new()) };
    static TICKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A small label showing how long the call that began at `start` has been
/// going, kept current until it is dropped.
pub(crate) fn label(start: CallStart) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("caption");
    label.add_css_class("numeric");
    label.add_css_class("dim-label");
    label.add_css_class("kc-call-time");
    label.set_tooltip_text(Some(if start.exact {
        "How long this call has been going"
    } else {
        "This call was already going when Kubecord connected: it has gone on at least this long"
    }));
    refresh(&label, start, kc_state::time::unix_millis_now());
    LABELS.with_borrow_mut(|labels| labels.push((label.downgrade(), start)));
    if !TICKING.get() {
        TICKING.set(true);
        glib::timeout_add_seconds_local(1, || {
            let now = kc_state::time::unix_millis_now();
            let alive = LABELS.with_borrow_mut(|labels| {
                labels.retain(|(label, start)| match label.upgrade() {
                    Some(label) => {
                        refresh(&label, *start, now);
                        true
                    }
                    None => false,
                });
                !labels.is_empty()
            });
            TICKING.set(alive);
            if alive { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }
    label
}

fn refresh(label: &gtk::Label, start: CallStart, now: u64) {
    if label.is_mapped() || label.label().is_empty() {
        label.set_label(&text(start, now));
    }
}

/// `4:07`, `1:02:09` past an hour, and `≥ ` before it when the start is
/// only a lower bound.
pub(crate) fn text(start: CallStart, now: u64) -> String {
    let duration = duration(now.saturating_sub(start.at) / 1000);
    if start.exact { duration } else { format!("≥ {duration}") }
}

/// A length in seconds as a clock: `4:07`, or `1:02:09` past an hour.
pub(crate) fn duration(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_minutes_then_hours() {
        assert_eq!(duration(0), "0:00");
        assert_eq!(duration(247), "4:07");
        assert_eq!(duration(3729), "1:02:09");
    }

    #[test]
    fn an_unknown_start_reads_as_at_least() {
        let start = CallStart { at: 1_000, exact: false };
        assert_eq!(text(start, 248_000), "≥ 4:07");
        assert_eq!(text(CallStart { exact: true, ..start }, 248_000), "4:07");
    }
}
