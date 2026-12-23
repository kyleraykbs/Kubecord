//! Reading what is typed in the message search box, the web client's way:
//! words and filters (`from:ada has:image before:2026-01-01 cats`).

use kc_core::Snowflake;
use kc_http::search::{AuthorType, Has, SearchParams};
use kc_state::State;

/// The filters the box understands, by the name typed before the colon.
pub const KEYS: [(&str, Key); 17] = [
    ("from", Key::From),
    ("mentions", Key::Mentions),
    ("mention", Key::Mentions),
    ("has", Key::Has),
    ("in", Key::In),
    ("pinned", Key::Pinned),
    ("before", Key::Before),
    ("after", Key::After),
    ("during", Key::During),
    ("on", Key::During),
    ("authortype", Key::AuthorType),
    ("author", Key::AuthorType),
    ("linkfrom", Key::LinkFrom),
    ("link", Key::LinkFrom),
    ("filetype", Key::FileType),
    ("filename", Key::FileName),
    ("file", Key::FileName),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    From,
    Mentions,
    Has,
    In,
    Pinned,
    Before,
    After,
    During,
    AuthorType,
    LinkFrom,
    FileType,
    FileName,
}

impl Key {
    /// The name written back into the box.
    pub const fn name(self) -> &'static str {
        match self {
            Key::From => "from",
            Key::Mentions => "mentions",
            Key::Has => "has",
            Key::In => "in",
            Key::Pinned => "pinned",
            Key::Before => "before",
            Key::After => "after",
            Key::During => "during",
            Key::AuthorType => "authorType",
            Key::LinkFrom => "linkFrom",
            Key::FileType => "fileType",
            Key::FileName => "fileName",
        }
    }
}

/// Splits what was typed into its words and its `key:value` filters. Values
/// (and words) may be quoted to hold spaces. An unknown `key:` is a word.
pub fn parse_query(text: &str) -> (String, Vec<(Key, String)>) {
    let mut words: Vec<String> = Vec::new();
    let mut filters = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }
        // One token: quoted parts keep their spaces.
        let mut token = String::new();
        let mut quoted_value = false;
        let mut in_quotes = false;
        while let Some(&c) = chars.peek() {
            if c == '"' {
                in_quotes = !in_quotes;
                chars.next();
                if token.ends_with(':') || token.is_empty() {
                    quoted_value = true;
                }
                continue;
            }
            if c.is_whitespace() && !in_quotes {
                break;
            }
            token.push(c);
            chars.next();
        }
        let filter = token.split_once(':').and_then(|(key, value)| {
            let key = key.to_ascii_lowercase().replace('_', "");
            let key = KEYS.iter().find(|(name, _)| *name == key)?.1;
            (!value.trim().is_empty()).then(|| (key, value.trim().to_owned()))
        });
        match filter {
            Some(filter) => filters.push(filter),
            None if quoted_value && token.contains(' ') => words.push(format!("\"{token}\"")),
            None => words.push(token),
        }
    }
    (words.join(" "), filters)
}

/// A value written into the box, quoted when it holds a space.
pub fn quote(value: &str) -> String {
    if value.contains(char::is_whitespace) {
        format!("\"{value}\"")
    } else {
        value.to_owned()
    }
}

/// The lowest id a message sent at `unix` (seconds) could have.
pub fn snowflake_of(unix: i64) -> Snowflake {
    const DISCORD_EPOCH_MS: i64 = 1_420_070_400_000;
    Snowflake(((unix * 1000 - DISCORD_EPOCH_MS).max(0) as u64) << 22)
}

/// The search as chosen: what was typed, resolved (names to ids), with the
/// names kept for the chips.
#[derive(Clone, Debug, Default)]
pub struct Filters {
    pub content: String,
    /// Each filter as typed (for the box and the chips) and as sent.
    pub items: Vec<(Key, String)>,
    pub params: SearchParams,
}

impl Filters {
    /// The box's text for these filters.
    pub fn text(&self) -> String {
        let mut parts: Vec<String> = self
            .items
            .iter()
            .map(|(key, value)| format!("{}:{}", key.name(), quote(value)))
            .collect();
        if !self.content.trim().is_empty() {
            parts.push(self.content.trim().to_owned());
        }
        parts.join(" ")
    }

    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }
}

/// Reads the box's text into filters, naming what could not be understood.
/// `channel` is the open one; `day` gives the ids where a typed day and the
/// one after it begin.
pub fn resolve(
    state: &State,
    text: &str,
    guild: Option<Snowflake>,
    channel: Option<Snowflake>,
    day: &dyn Fn(&str) -> Option<(Snowflake, Option<Snowflake>)>,
) -> (Filters, Vec<String>) {
    let (content, typed) = parse_query(text);
    let mut filters = Filters {
        content: content.clone(),
        params: SearchParams {
            content,
            ..SearchParams::default()
        },
        ..Filters::default()
    };
    let mut problems = Vec::new();
    let find_user = |name: &str| -> Option<Snowflake> {
        let name = name.trim().trim_start_matches('@');
        if let Ok(id) = name.parse::<u64>()
            && id > 1 << 32
        {
            return Some(Snowflake(id));
        }
        let lower = name.to_lowercase();
        let mut candidates: Vec<kc_state::User> = match guild {
            Some(guild) => state.guild_member_users(guild),
            None => Vec::new(),
        };
        if let Some(channel) = channel.and_then(|id| state.channels.get(&id)) {
            candidates.extend(channel.recipients.iter().flatten().cloned());
        }
        candidates.extend(state.me.clone());
        candidates.extend(state.users.values().cloned());
        candidates
            .iter()
            .find(|user| {
                user.username.to_lowercase() == lower
                    || user.global_name.as_deref().is_some_and(|n| n.to_lowercase() == lower)
                    || state.display_name(guild, user).to_lowercase() == lower
            })
            .map(|user| user.id)
    };
    for (key, value) in typed {
        let mut ok = true;
        match key {
            Key::From | Key::Mentions => match find_user(&value) {
                Some(id) if key == Key::From => filters.params.authors.push(id),
                Some(id) => filters.params.mentions.push(id),
                None => {
                    problems.push(format!("No one called “{value}” here"));
                    ok = false;
                }
            },
            Key::Has => match Has::named(&value) {
                Some(has) => filters.params.has.push(has),
                None => {
                    problems.push(format!("“has:{value}” isn't a kind of content"));
                    ok = false;
                }
            },
            Key::AuthorType => match AuthorType::named(&value) {
                Some(kind) => filters.params.author_types.push(kind),
                None => {
                    problems.push(format!("“{value}” isn't user, bot or webhook"));
                    ok = false;
                }
            },
            Key::Pinned => match value.to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" => filters.params.pinned = Some(true),
                "false" | "no" | "0" => filters.params.pinned = Some(false),
                _ => {
                    problems.push(format!("“pinned:{value}” is true or false"));
                    ok = false;
                }
            },
            Key::In => {
                let name = value.trim_start_matches('#').to_lowercase();
                let found = guild.and_then(|guild| {
                    state
                        .channels
                        .values()
                        .filter(|channel| channel.guild_id == Some(guild))
                        .find(|channel| {
                            channel.id.to_string() == name
                                || channel.name.as_deref().is_some_and(|n| n.to_lowercase() == name)
                        })
                        .map(|channel| channel.id)
                });
                match found {
                    Some(id) => filters.params.channels.push(id),
                    None => {
                        problems.push(format!("No channel called “{value}” here"));
                        ok = false;
                    }
                }
            }
            Key::Before | Key::After | Key::During => match day(&value) {
                Some((start, next)) => match key {
                    Key::Before => filters.params.max_id = Some(start),
                    Key::After => filters.params.min_id = next,
                    _ => {
                        filters.params.min_id = Some(start);
                        filters.params.max_id = next;
                    }
                },
                None => {
                    problems.push(format!("“{value}” isn't a date like 2026-01-31"));
                    ok = false;
                }
            },
            Key::LinkFrom => filters.params.link_hostnames.push(value.trim().to_lowercase()),
            Key::FileType => filters
                .params
                .extensions
                .push(value.trim().trim_start_matches('.').to_lowercase()),
            Key::FileName => filters.params.filenames.push(value.trim().to_owned()),
        }
        if ok {
            filters.items.push((key, value));
        }
    }
    (filters, problems)
}

/// The word being typed at `cursor` (a character index): where it starts
/// and its text.
pub fn token_at(text: &str, cursor: usize) -> (usize, String) {
    let before: Vec<char> = text.chars().take(cursor).collect();
    let mut start = before.len();
    let mut quotes = before.iter().filter(|c| **c == '"').count() % 2 == 1;
    while start > 0 {
        let c = before[start - 1];
        if c == '"' {
            quotes = !quotes;
        } else if c.is_whitespace() && !quotes {
            break;
        }
        start -= 1;
    }
    (start, before[start..].iter().collect())
}

/// The filter names starting with `typed` (`fr` → `from:`).
pub fn key_suggestions(typed: &str, guild: bool) -> Vec<(String, String)> {
    let typed = typed.to_lowercase();
    let all: [(Key, &str); 12] = [
        (Key::From, "a person"),
        (Key::Mentions, "a person"),
        (Key::Has, "link, image, video, file, …"),
        (Key::In, "a channel"),
        (Key::Before, "a date"),
        (Key::During, "a date"),
        (Key::After, "a date"),
        (Key::Pinned, "true or false"),
        (Key::AuthorType, "user, bot or webhook"),
        (Key::LinkFrom, "a website"),
        (Key::FileType, "an extension"),
        (Key::FileName, "part of a file's name"),
    ];
    all.into_iter()
        .filter(|(key, _)| guild || *key != Key::In)
        .filter(|(key, _)| key.name().to_lowercase().starts_with(&typed) && !typed.is_empty())
        .map(|(key, what)| (format!("{}:", key.name()), what.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_reads_words_and_filters() {
        let (content, filters) = parse_query("from:ada has:image cats in:\"general chat\" pinned:true dogs");
        assert_eq!(content, "cats dogs");
        assert_eq!(
            filters,
            vec![
                (Key::From, "ada".to_owned()),
                (Key::Has, "image".to_owned()),
                (Key::In, "general chat".to_owned()),
                (Key::Pinned, "true".to_owned()),
            ]
        );
        // Unknown keys and empty values are words.
        let (content, filters) = parse_query("time:12 from: ok");
        assert_eq!(content, "time:12 from: ok");
        assert!(filters.is_empty());
        // Names are matched however they are cased.
        let (_, filters) = parse_query("AuthorType:bot fileName:report LinkFrom:x.com");
        assert_eq!(
            filters,
            vec![
                (Key::AuthorType, "bot".to_owned()),
                (Key::FileName, "report".to_owned()),
                (Key::LinkFrom, "x.com".to_owned()),
            ]
        );
    }

    #[test]
    fn filters_write_back_what_reads_the_same() {
        let filters = Filters {
            content: "hello there".into(),
            items: vec![(Key::From, "ada lovelace".into()), (Key::Has, "image".into())],
            ..Filters::default()
        };
        let text = filters.text();
        assert_eq!(text, "from:\"ada lovelace\" has:image hello there");
        let (content, items) = parse_query(&text);
        assert_eq!(content, "hello there");
        assert_eq!(items, filters.items);
    }

    #[test]
    fn the_word_at_the_cursor_is_completed() {
        assert_eq!(token_at("cats fr", 7), (5, "fr".to_owned()));
        assert_eq!(token_at("from:ada has:im", 15), (9, "has:im".to_owned()));
        assert_eq!(token_at("in:\"general ch", 14), (0, "in:\"general ch".to_owned()));
        assert_eq!(token_at("cats ", 5), (5, String::new()));
        let keys: Vec<String> = key_suggestions("fr", true).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["from:"]);
        let keys: Vec<String> = key_suggestions("f", false).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["from:", "fileType:", "fileName:"]);
        assert!(key_suggestions("i", false).is_empty(), "no in: outside a server");
        assert!(key_suggestions("", true).is_empty());
    }
}
