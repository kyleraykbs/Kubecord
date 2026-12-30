//! Where a message can be forwarded to.

use kc_core::Snowflake;
use kc_state::{ChannelType, State};

/// Discord forwards to at most this many places at once.
pub const MAX_DESTINATIONS: usize = 5;

/// Somewhere a message can go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub channel_id: Snowflake,
    /// "ada" for a DM, "#general" for a channel.
    pub title: String,
    /// The server's name, for a channel.
    pub place: Option<String>,
    pub private: bool,
}

/// DMs (most recent first), then the channels of each server one may post
/// in, in sidebar order.
pub fn destinations(state: &State) -> Vec<Destination> {
    let mut all: Vec<Destination> = state
        .dm_channels()
        .into_iter()
        .map(|channel| Destination {
            channel_id: channel.id,
            title: state.channel_title(channel),
            place: None,
            private: true,
        })
        .collect();
    for guild in state.ordered_guilds() {
        for channel in state.guild_channels(guild.id) {
            if matches!(channel.kind, ChannelType::GuildText | ChannelType::GuildAnnouncement)
                && state.can_send(channel.id)
            {
                all.push(Destination {
                    channel_id: channel.id,
                    title: format!("#{}", channel.name.as_deref().unwrap_or("channel")),
                    place: Some(guild.name.clone()),
                    private: false,
                });
            }
        }
    }
    all
}

/// Whether a destination matches what was typed (every word, anywhere in
/// its title or server, ignoring case and a leading `#`).
pub fn matches(destination: &Destination, query: &str) -> bool {
    let haystack = format!(
        "{} {}",
        destination.title.to_lowercase(),
        destination.place.as_deref().unwrap_or("").to_lowercase()
    );
    query
        .split_whitespace()
        .map(|word| word.trim_start_matches('#').to_lowercase())
        .all(|word| haystack.contains(&word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_every_word_in_title_or_server() {
        let dest = Destination {
            channel_id: Snowflake(1),
            title: "#general".into(),
            place: Some("Rust Lovers".into()),
            private: false,
        };
        assert!(matches(&dest, ""));
        assert!(matches(&dest, "#gen"));
        assert!(matches(&dest, "rust gen"));
        assert!(!matches(&dest, "rust random"));
    }
}
