//! The inbox's rules: which channels are unread, which mentions its filters
//! show, and how far it looks back.

use std::collections::HashSet;

use kc_core::Snowflake;
use kc_state::{Message, State};

/// At most this many pages are fetched to fill one view when a filter
/// that Discord can't apply (notifications) hides most of a page.
pub const MAX_PAGES: usize = 4;
/// Enough mentions shown to stop fetching more pages.
pub const ENOUGH: usize = 10;
/// Unread channels listed at most.
pub const MAX_UNREAD_CHANNELS: usize = 30;
/// Unread messages shown at most in one channel's card.
pub const MAX_UNREAD_MESSAGES: usize = 5;
/// How many messages are fetched to show a channel's unread ones: the first
/// page, as opening the channel asks for.
pub const UNREAD_PAGE: u8 = 10;

/// Which servers' mentions are shown, by whether they notify you.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Notified {
    #[default]
    Any,
    /// Servers that notify you: not muted, not set to Nothing.
    On,
    /// Muted servers, or ones set to Nothing.
    Off,
}

/// The inbox's filters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filters {
    /// One server, or all of them (and DMs).
    pub guild: Option<Snowflake>,
    pub notified: Notified,
    pub roles: bool,
    pub everyone: bool,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            guild: None,
            notified: Notified::Any,
            roles: true,
            everyone: true,
        }
    }
}

/// Whether a server notifies you: not muted, and not set to Nothing (its
/// own default when you haven't chosen).
pub fn guild_notifies(state: &State, guild_id: Snowflake) -> bool {
    if state.guild_muted(guild_id) {
        return false;
    }
    let level = state
        .guild_settings
        .get(&Some(guild_id))
        .map_or(3, |settings| settings.message_notifications);
    let level = if level == 3 {
        state
            .guilds
            .get(&guild_id)
            .and_then(|guild| guild.default_message_notifications)
            .unwrap_or(0)
    } else {
        level
    };
    level != 2
}

/// Whether a mention passes the filters Discord can't apply.
pub fn shown(state: &State, filters: &Filters, message: &Message) -> bool {
    let guild = message
        .guild_id
        .or_else(|| state.channels.get(&message.channel_id).and_then(|channel| channel.guild_id));
    match (filters.notified, guild) {
        (Notified::Any, _) => true,
        // DMs always notify.
        (Notified::On, None) => true,
        (Notified::Off, None) => false,
        (Notified::On, Some(guild)) => guild_notifies(state, guild),
        (Notified::Off, Some(guild)) => !guild_notifies(state, guild),
    }
}

/// The unread channels, newest first: those the sidebar marks unread
/// (unread and not muted, or with a mention), minus any in `marked` (read
/// here, before the store knows).
pub fn unread_channels(state: &State, marked: &HashSet<Snowflake>) -> Vec<Snowflake> {
    let mut channels: Vec<(Snowflake, Snowflake)> = state
        .channels
        .values()
        .filter(|channel| !marked.contains(&channel.id) && state.unread(channel.id))
        .filter_map(|channel| Some((state.last_message_id(channel.id)?, channel.id)))
        .collect();
    channels.sort_unstable_by(|a, b| b.cmp(a));
    channels.into_iter().take(MAX_UNREAD_CHANNELS).map(|(_, id)| id).collect()
}

/// A channel's unread messages, those already here, oldest first.
pub fn unread_messages(state: &State, channel: Snowflake) -> Vec<Message> {
    let read_up_to = state.read_states.get(&channel).and_then(|read| read.last_message_id);
    state
        .messages(channel)
        .into_iter()
        .filter(|message| read_up_to.is_none_or(|read| message.id > read))
        .collect()
}

/// Where a channel is: "#general · Garden Club", or a DM's name.
pub fn place(state: &State, channel: Snowflake, guild: Option<Snowflake>) -> String {
    match (state.channels.get(&channel), guild.and_then(|guild| state.guilds.get(&guild))) {
        (Some(channel), Some(guild)) => format!("#{} · {}", state.channel_title(channel), guild.name),
        (Some(channel), None) => state.channel_title(channel),
        _ => "Unknown channel".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_notification_filter_follows_mutes_and_levels() {
        let store = kc_state::Store::new();
        store.apply("READY", &json!({"session_id": "s", "user": {"id": "1", "username": "me"}, "users": [],
            "guilds": [
                {"id": "10", "name": "Loud", "default_message_notifications": 0},
                {"id": "20", "name": "Muted"},
                {"id": "30", "name": "Nothing"},
                {"id": "40", "name": "Quiet by default", "default_message_notifications": 1}
            ],
            "private_channels": [], "relationships": [], "read_state": {"entries": []},
            "user_guild_settings": {"entries": [
                {"guild_id": "20", "muted": true, "message_notifications": 0},
                {"guild_id": "30", "muted": false, "message_notifications": 2}
            ]}}));
        store.read(|state| {
            assert!(guild_notifies(state, Snowflake(10)));
            assert!(!guild_notifies(state, Snowflake(20)));
            assert!(!guild_notifies(state, Snowflake(30)));
            // Only mentions still notifies of a mention.
            assert!(guild_notifies(state, Snowflake(40)));
            let mention = |guild: Option<&str>| -> Message {
                serde_json::from_value(json!({"id": "5", "channel_id": "6", "guild_id": guild,
                    "author": {"id": "2", "username": "a"}, "content": "hi"}))
                .unwrap()
            };
            let on = Filters { notified: Notified::On, ..Filters::default() };
            let off = Filters { notified: Notified::Off, ..Filters::default() };
            assert!(shown(state, &on, &mention(Some("10"))));
            assert!(!shown(state, &on, &mention(Some("20"))));
            assert!(shown(state, &off, &mention(Some("30"))));
            assert!(shown(state, &on, &mention(None)), "DMs notify");
            assert!(!shown(state, &off, &mention(None)));
            assert!(shown(state, &Filters::default(), &mention(Some("20"))));
        });
    }
}
