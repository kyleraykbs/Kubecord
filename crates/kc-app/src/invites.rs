//! Invites: reading the code out of what was pasted, and making links.

use std::collections::HashMap;
use std::sync::Mutex;

use kc_core::Snowflake;
use kc_state::{State, permissions};

/// Invite lifetimes, in seconds (0: never).
pub const INVITE_AGES: &[(&str, u32)] = &[
    ("30 Minutes", 1_800),
    ("1 Hour", 3_600),
    ("6 Hours", 21_600),
    ("12 Hours", 43_200),
    ("1 Day", 86_400),
    ("7 Days", 604_800),
    ("Never", 0),
];

/// Invite use limits (0: none).
pub const INVITE_USES: &[(&str, u32)] = &[
    ("No Limit", 0),
    ("1 Use", 1),
    ("5 Uses", 5),
    ("10 Uses", 10),
    ("25 Uses", 25),
    ("50 Uses", 50),
    ("100 Uses", 100),
];

/// The place of 7 Days in [`INVITE_AGES`], which Discord starts on.
pub const DEFAULT_AGE: usize = 5;

/// The code last made for each channel. The web client names it when it
/// makes another, and Discord hands it back while it is still good.
static LAST: Mutex<Option<HashMap<Snowflake, String>>> = Mutex::new(None);

pub fn last(channel: Snowflake) -> Option<String> {
    LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref()?.get(&channel).cloned()
}

pub fn note(channel: Snowflake, code: &str) {
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    last.get_or_insert_default().insert(channel, code.to_owned());
}

pub fn link(code: &str) -> String {
    format!("https://discord.gg/{code}")
}

/// The channels of a server an invite can be made for, `selected` first and
/// text channels before voice, with their names ("#general").
pub fn channels(state: &State, guild: Snowflake, selected: Option<Snowflake>) -> Vec<(Snowflake, String)> {
    let mut channels: Vec<_> = state
        .channels
        .values()
        .filter(|channel| {
            channel.guild_id == Some(guild)
                && !channel.kind.is_category()
                && !channel.kind.is_thread()
                && state.can(channel.id, permissions::VIEW_CHANNEL)
                && state.can(channel.id, permissions::CREATE_INSTANT_INVITE)
        })
        .collect();
    channels.sort_by_key(|channel| (Some(channel.id) != selected, !channel.kind.is_text(), channel.sort_key()));
    channels
        .into_iter()
        .map(|channel| {
            let prefix = if channel.kind.is_text() { "#" } else { "🔊 " };
            (channel.id, format!("{prefix}{}", channel.display_name()))
        })
        .collect()
}

/// The invite code from whatever the user pasted: a bare code, or a
/// `discord.gg/…` / `discord.com/invite/…` link (with or without scheme or
/// trailing query).
pub fn invite_code(input: &str) -> String {
    let trimmed = input.trim();
    let without_scheme = trimmed.split("://").last().unwrap_or(trimmed);
    let path = without_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(without_scheme);
    path.rsplit('/')
        .find(|segment| !segment.is_empty())
        .unwrap_or("")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_codes_are_extracted_from_links() {
        assert_eq!(invite_code("abc123"), "abc123");
        assert_eq!(invite_code("  abc123 "), "abc123");
        assert_eq!(invite_code("https://discord.gg/abc123"), "abc123");
        assert_eq!(invite_code("discord.gg/abc123/"), "abc123");
        assert_eq!(invite_code("https://discord.com/invite/abc123"), "abc123");
        assert_eq!(invite_code("http://discordapp.com/invite/xyz?foo=1"), "xyz");
        assert_eq!(invite_code(""), "");
        assert_eq!(invite_code("   "), "");
    }
}
