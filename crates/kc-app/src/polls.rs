//! Polls: Discord's limits, and the words shown on them.

use kc_state::Poll;

/// Durations offered when making a poll, in hours.
pub const DURATIONS: [(&str, u32); 7] = [
    ("1 Hour", 1),
    ("4 Hours", 4),
    ("8 Hours", 8),
    ("24 Hours", 24),
    ("3 Days", 72),
    ("1 Week", 168),
    ("2 Weeks", 336),
];
/// Discord's limits.
pub const MAX_ANSWERS: usize = 10;
pub const MAX_QUESTION: usize = 300;
pub const MAX_ANSWER: usize = 55;

pub fn now_ms() -> u64 {
    kc_state::time::unix_millis_now()
}

/// "3 days left", "5 hours left", "12 minutes left".
pub fn time_left(poll: &Poll) -> Option<String> {
    let end = poll.expiry.as_deref().and_then(kc_state::time::iso_to_unix_millis)?;
    let minutes = end.saturating_sub(now_ms()) / 60_000;
    let (amount, unit) = match minutes {
        0 => return Some("Ending now".to_owned()),
        minutes if minutes < 60 => (minutes, "minute"),
        minutes if minutes < 48 * 60 => (minutes / 60, "hour"),
        minutes => (minutes / (24 * 60), "day"),
    };
    Some(format!("{amount} {unit}{} left", if amount == 1 { "" } else { "s" }))
}

pub fn votes(count: u32) -> String {
    format!("{count} vote{}", if count == 1 { "" } else { "s" })
}

