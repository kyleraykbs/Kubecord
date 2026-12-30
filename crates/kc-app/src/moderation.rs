//! Moderating a member: what is offered, on the desktop and the phone.

use kc_state::time::millis_to_iso;

/// Timeout lengths offered, as Discord offers them.
pub const TIMEOUTS: &[(&str, u64)] = &[
    ("60 Seconds", 60),
    ("5 Minutes", 300),
    ("10 Minutes", 600),
    ("1 Hour", 3_600),
    ("1 Day", 86_400),
    ("1 Week", 604_800),
];

/// How much of a banned user's message history to delete.
pub const BAN_HISTORY: &[(&str, u32)] = &[
    ("Don't Delete Any", 0),
    ("Previous Hour", 3_600),
    ("Previous 6 Hours", 21_600),
    ("Previous 12 Hours", 43_200),
    ("Previous 24 Hours", 86_400),
    ("Previous 3 Days", 259_200),
    ("Previous 7 Days", 604_800),
];

/// The ISO 8601 moment a timeout of `seconds` started at `now_millis`
/// ends, as `communication_disabled_until` takes it.
pub fn timeout_until(now_millis: u64, seconds: u64) -> String {
    format!(
        "{}+00:00",
        millis_to_iso(now_millis + seconds.saturating_mul(1000))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeouts_end_after_their_length_in_utc() {
        let now = kc_state::time::iso_to_unix_millis("2026-11-19T23:59:30+00:00").unwrap();
        assert_eq!(timeout_until(now, 60), "2026-11-20T00:00:30+00:00");
        assert_eq!(timeout_until(now, 604_800), "2026-11-26T23:59:30+00:00");
        let lengths: Vec<u64> = TIMEOUTS.iter().map(|(_, seconds)| *seconds).collect();
        assert_eq!(lengths, [60, 300, 600, 3_600, 86_400, 604_800]);
    }

    #[test]
    fn ban_history_stays_within_discords_week() {
        assert!(BAN_HISTORY.iter().all(|(_, seconds)| *seconds <= 604_800));
        assert_eq!(BAN_HISTORY[0].1, 0);
    }
}
