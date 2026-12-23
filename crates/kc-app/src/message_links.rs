//! Links to Discord messages in a message's text, and the short form of a
//! linked message shown under it.

use std::sync::LazyLock;

use kc_core::Snowflake;
use kc_state::{Message, State, permissions};
use regex::Regex;

/// The preview's text is cut to this many lines and characters.
pub const LINES: usize = 4;
pub const CHARS: usize = 300;

/// At most this many previews under one message.
pub const MOST: usize = 3;
/// A linked message: its channel and id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageLink {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
}

/// The message links in `content`, first to last, each once, leaving out
/// those in code and those in `<…>` (which Discord shows without a
/// preview too).
pub fn message_links(content: &str) -> Vec<MessageLink> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(<)?https://(?:(?:ptb|canary|www)\.)?discord(?:app)?\.com/channels/(?:@me|\d+)/(\d+)/(\d+)",
        )
        .expect("a valid message link regex")
    });
    let code = code_spans(content);
    let mut links: Vec<MessageLink> = Vec::new();
    for caps in LINK.captures_iter(content) {
        let whole = caps.get(0).expect("the whole match");
        if caps.get(1).is_some() || code.iter().any(|(start, end)| (*start..*end).contains(&whole.start())) {
            continue;
        }
        let (Some(channel_id), Some(message_id)) = (
            caps.get(2).and_then(|id| id.as_str().parse().ok()),
            caps.get(3).and_then(|id| id.as_str().parse().ok()),
        ) else {
            continue;
        };
        let link = MessageLink { channel_id, message_id };
        if !links.contains(&link) {
            links.push(link);
        }
    }
    links
}

/// Byte ranges of code blocks and inline code in `text`.
fn code_spans(text: &str) -> Vec<(usize, usize)> {
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)```.*?```|``[^`]+?``|`[^`]+?`").expect("a valid code regex")
    });
    CODE.find_iter(text).map(|found| (found.start(), found.end())).collect()
}

/// The start of `text` for a preview: its first [`LINES`] lines and
/// [`CHARS`] characters, with "…" when cut.
pub fn preview_text(text: &str) -> String {
    let mut out = String::new();
    let mut cut = false;
    for (index, line) in text.trim().lines().enumerate() {
        if index == LINES {
            cut = true;
            break;
        }
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    if out.chars().count() > CHARS {
        out = out.chars().take(CHARS).collect();
        cut = true;
    }
    if cut {
        out = out.trim_end().to_owned();
        out.push('…');
    }
    out
}

/// Whether the account has `channel_id` and may read its history.
pub fn readable(state: &State, channel_id: Snowflake) -> bool {
    let Some(channel) = state.channels.get(&channel_id) else {
        return false;
    };
    channel.is_private()
        || (state.can(channel_id, permissions::VIEW_CHANNEL)
            && state.can(channel_id, permissions::READ_MESSAGE_HISTORY))
}

/// Where a linked message is: "#general · Server", or whose DM.
pub fn place(state: &State, linked: &Message) -> String {
    let channel = state.channels.get(&linked.channel_id);
    let guild = linked.guild_id.or_else(|| channel.and_then(|channel| channel.guild_id));
    match channel {
        Some(channel) if channel.is_private() => match channel.dm_recipient() {
            Some(user) => format!("Direct Message with {}", state.display_name(None, user)),
            None => channel.display_name(),
        },
        Some(channel) => {
            let server = guild
                .and_then(|guild| state.guilds.get(&guild))
                .map(|guild| format!(" · {}", guild.name))
                .unwrap_or_default();
            format!("#{}{server}", channel.display_name())
        }
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(channel: u64, message: u64) -> MessageLink {
        MessageLink { channel_id: Snowflake::new(channel), message_id: Snowflake::new(message) }
    }

    #[test]
    fn finds_links_on_every_host() {
        let text = "a https://discord.com/channels/1/2/3 b https://ptb.discord.com/channels/@me/4/5 \
                    c https://canary.discordapp.com/channels/1/6/7 d https://discordapp.com/channels/1/8/9";
        assert_eq!(message_links(text), vec![link(2, 3), link(4, 5), link(6, 7), link(8, 9)]);
    }

    #[test]
    fn skips_code_brackets_repeats_and_channel_links() {
        let text = "`https://discord.com/channels/1/2/3` <https://discord.com/channels/1/2/4> \
                    https://discord.com/channels/1/2 https://discord.com/channels/1/2/5 \
                    https://discord.com/channels/1/2/5\n```\nhttps://discord.com/channels/1/2/6\n```";
        assert_eq!(message_links(text), vec![link(2, 5)]);
    }

    #[test]
    fn preview_text_is_cut_to_a_few_lines() {
        assert_eq!(preview_text("one\ntwo"), "one\ntwo");
        assert_eq!(preview_text("1\n2\n3\n4\n5\n6"), "1\n2\n3\n4…");
        assert_eq!(preview_text(&"x".repeat(400)).chars().count(), CHARS + 1);
    }
}
