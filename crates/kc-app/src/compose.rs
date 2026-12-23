//! Writing a message, whatever draws the box: what is suggested for the
//! `@`, `#` or `:` word being typed, and what the text becomes when sent.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{ChannelType, State};

use crate::emoji_usage;

/// Suggestions shown at once.
pub const COMPLETIONS: usize = 8;

/// One autocomplete suggestion.
pub struct Completion {
    /// Shown in the list.
    pub title: String,
    pub detail: String,
    pub icon: Option<String>,
    /// A standard emoji shown instead of an icon.
    pub glyph: Option<String>,
    /// Text placed in the composer.
    pub display: String,
    /// What `display` becomes when the message is sent.
    pub raw: String,
    /// The buffer range `display` replaces; `None` for the `@`/`#`/`:`
    /// word at the cursor.
    pub span: Option<(i32, i32)>,
    /// Whether a space follows what is put in.
    pub trail: bool,
}

/// Standard emoji whose shortcode holds `query`, those starting with it
/// first, at most `limit`.
pub fn standard_emoji_matches(query: &str, limit: usize) -> Vec<Completion> {
    let mut hits: Vec<(bool, &str, &'static emojis::Emoji)> = emojis::iter()
        .filter(|emoji| emoji.skin_tone().is_none_or(|tone| tone == emojis::SkinTone::Default))
        .filter_map(|emoji| {
            let code = emoji.shortcodes().find(|code| code.contains(query))?;
            Some((!code.starts_with(query), code, emoji))
        })
        .collect();
    hits.sort_by_key(|(later, code, _)| (*later, code.len()));
    hits.into_iter()
        .take(limit)
        .map(|(_, code, emoji)| Completion {
            title: format!(":{code}:"),
            detail: String::new(),
            icon: None,
            glyph: Some(emoji.as_str().to_owned()),
            display: emoji.as_str().to_owned(),
            raw: emoji.as_str().to_owned(),
            span: None,
            trail: true,
        })
        .collect()
}

/// `:name:` shortcodes in `text` made emoji: standard ones become the
/// emoji, `custom(name)` gives others (server emoji) their `<:name:id>`.
/// Code (`inline` and fenced) is left alone, as Discord does.
pub fn expand_shortcodes(text: &str, custom: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        // Code spans pass through untouched.
        if let Some(after) = rest.strip_prefix("```") {
            let end = after.find("```").map_or(rest.len(), |end| end + 6);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('`') {
            let end = after.find('`').map_or(rest.len(), |end| end + 2);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        // So does a server emoji, `<:wave:5>`: its `:wave:` is no shortcode.
        if let Some(after) = rest.strip_prefix("<:").or_else(|| rest.strip_prefix("<a:"))
            && let Some(end) = after.find('>')
            && let Some((name, id)) = after[..end].split_once(':')
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !id.is_empty()
            && id.chars().all(|c| c.is_ascii_digit())
        {
            let whole = rest.len() - after.len() + end + 1;
            out.push_str(&rest[..whole]);
            rest = &rest[whole..];
            continue;
        }
        if let Some(after) = rest.strip_prefix(':') {
            let name_len = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+')))
                .unwrap_or(after.len());
            let name = &after[..name_len];
            if !name.is_empty() && after[name_len..].starts_with(':') {
                let found = emojis::get_by_shortcode(name)
                    .map(|emoji| emoji.as_str().to_owned())
                    .or_else(|| custom(name));
                if let Some(found) = found {
                    out.push_str(&found);
                    rest = &after[name_len + 1..];
                    continue;
                }
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The text as it will be sent: display tokens (`@Name`, `:emoji:`, longest
/// first) swapped for what Discord expects, and `:name:` shortcodes made
/// emoji: standard ones, then those `(name, mention)` of the servers.
pub fn outgoing(typed: &str, tokens: &[(String, String)], server_emoji: &[(String, String)]) -> String {
    let mut content = typed.trim().to_owned();
    for (display, raw) in tokens {
        content = content.replace(display, raw);
    }
    expand_shortcodes(&content, &|name| {
        server_emoji.iter().find(|(known, _)| known == name).map(|(_, mention)| mention.clone())
    })
}

/// What [`outgoing`] needs of the emoji usable in `guild` (or a DM).
pub fn server_emoji(state: &State, guild: Option<Snowflake>, nitro: bool) -> Vec<(String, String)> {
    state
        .sendable_emojis(guild, nitro)
        .into_iter()
        .flat_map(|(_, emojis)| emojis)
        .map(|emoji| (emoji.name.clone(), emoji.mention()))
        .collect()
}

/// The longest message Discord takes: 2000 characters, 4000 with Nitro.
pub const MESSAGE_LIMIT: usize = 2000;
pub const MESSAGE_LIMIT_NITRO: usize = 4000;

/// The `@`, `#` or `:` word that ends `before` (the text up to the cursor):
/// its trigger, the rest in lowercase, and where it starts in characters.
pub fn word_at(before: &str) -> Option<(char, String, i32)> {
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| !ch.is_whitespace())
        .last()
        .map(|(index, _)| index)?;
    let token = &before[start..];
    let trigger = token.chars().next()?;
    if !matches!(trigger, '@' | '#' | ':') {
        return None;
    }
    let query = &token[trigger.len_utf8()..];
    // `:` needs two characters so smileys do not open the list.
    if trigger == ':' && query.chars().count() < 2 {
        return None;
    }
    if query.contains(['@', '#', ':']) {
        return None;
    }
    Some((trigger, query.to_lowercase(), before[..start].chars().count() as i32))
}

/// A sent message's text as it is written: mentions and server emoji as
/// `@Name` and `:emoji:`, with what each stands for (longest first, for
/// [`outgoing`]). One whose name is taken, or already in the text, stays as
/// it is.
pub fn editable(content: &str, names: &impl crate::rich::Resolver) -> (String, Vec<(String, String)>) {
    static RAW: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"<(?:@!?(?P<user>\d+)|@&(?P<role>\d+)|#(?P<channel>\d+)|a?:(?P<emoji>\w+):\d+)>").expect("a valid pattern")
    });
    // `<:wave:5>` has `:wave:` in it, which is no plain text.
    let plain = RAW.replace_all(content, " ");
    let mut tokens: Vec<(String, String)> = Vec::new();
    let text = RAW.replace_all(content, |found: &regex::Captures| {
        let raw = found[0].to_owned();
        let id = |name: &str| found.name(name).and_then(|id| id.as_str().parse().ok()).map(Snowflake);
        let display = if let Some(id) = id("user") {
            names.user(id).map(|name| format!("@{name}"))
        } else if let Some(id) = id("role") {
            names.role(id).map(|(name, _)| format!("@{name}"))
        } else if let Some(id) = id("channel") {
            names.channel(id).map(|name| format!("#{name}"))
        } else {
            found.name("emoji").map(|name| format!(":{}:", name.as_str()))
        };
        let Some(display) = display.filter(|display| !plain.contains(display.as_str())) else { return raw };
        match tokens.iter().find(|(known, _)| *known == display) {
            Some((_, known)) if *known != raw => return raw,
            Some(_) => {}
            None => tokens.push((display.clone(), raw)),
        }
        display
    });
    let text = text.into_owned();
    longest_first(&mut tokens);
    (text, tokens)
}

/// `@Anna` is replaced before `@Ann`.
pub fn longest_first(tokens: &mut [(String, String)]) {
    tokens.sort_by_key(|(display, _)| std::cmp::Reverse(display.len()));
}

/// The suggestions for the word `query` (lowercase) typed after `trigger`
/// (`@`, `#` or `:`) in a channel of `guild` (or a DM).
pub fn word_matches(
    state: &State,
    guild: Option<Snowflake>,
    channel_id: Snowflake,
    nitro: bool,
    trigger: char,
    query: &str,
) -> Vec<Completion> {
    match trigger {
        '@' => {
            let mut users: Vec<&kc_state::User> = match guild {
                Some(guild) => state
                    .guild_members
                    .get(&guild)
                    .into_iter()
                    .flatten()
                    .filter_map(|id| state.users.get(id))
                    .collect(),
                None => state
                    .channels
                    .get(&channel_id)
                    .and_then(|channel| channel.recipients.as_ref())
                    .into_iter()
                    .flatten()
                    .collect(),
            };
            users.sort_by_key(|user| user.username.clone());
            users
                .into_iter()
                .filter_map(|user| {
                    let name = state.display_name(guild, user);
                    let hit = name.to_lowercase().contains(query)
                        || user.username.to_lowercase().contains(query);
                    hit.then(|| Completion {
                        display: format!("@{name}"),
                        raw: format!("<@{}>", user.id),
                        span: None,
                        trail: true,
                        detail: user.username.clone(),
                        glyph: None,
                        icon: Some(cdn::user_avatar(
                            user.id,
                            user.avatar.as_deref(),
                            48,
                        )),
                        title: name,
                    })
                })
                .take(COMPLETIONS)
                .collect()
        }
        '#' => guild
            .map(|guild| state.channel_tree(guild))
            .unwrap_or_default()
            .into_iter()
            .flat_map(|section| section.channels)
            .filter(|channel| {
                matches!(
                    channel.kind,
                    ChannelType::GuildText
                        | ChannelType::GuildAnnouncement
                        | ChannelType::GuildForum
                ) || channel.kind.is_thread()
            })
            .filter(|channel| {
                channel.display_name().to_lowercase().contains(query)
            })
            .take(COMPLETIONS)
            .map(|channel| Completion {
                title: format!("#{}", channel.display_name()),
                detail: String::new(),
                icon: None,
                glyph: None,
                display: format!("#{}", channel.display_name()),
                raw: format!("<#{}>", channel.id),
                span: None,
                trail: true,
            })
            .collect(),
        // Your most used first; otherwise server emoji, then
        // standard ones by shortcode (those that start with
        // the query before the rest).
        _ => {
            let mut found: Vec<(String, Completion)> = state
                .sendable_emojis(guild, nitro)
                .into_iter()
                .flat_map(|(_, emojis)| emojis)
                .filter(|emoji| emoji.name.to_lowercase().contains(query))
                .map(|emoji| (emoji_usage::custom_key(emoji.id), Completion {
                    title: format!(":{}:", emoji.name),
                    detail: String::new(),
                    icon: Some(cdn::emoji(emoji.id, false, 48)),
                    glyph: None,
                    display: format!(":{}:", emoji.name),
                    raw: emoji.mention(),
                    span: None,
                    trail: true,
                }))
                .collect();
            found.extend(
                standard_emoji_matches(query, usize::MAX)
                    .into_iter()
                    .map(|found| (emoji_usage::standard_key(&found.raw), found)),
            );
            // Stable: unused ones keep the order above.
            found.sort_by_cached_key(|(key, _)| emoji_usage::rank(key));
            found.into_iter().take(COMPLETIONS).map(|(_, found)| found).collect()
        }
    }
}

/// `text` cut into messages of at most `limit` characters each, at the
/// best place available: a blank line, else a line break, else a space
/// (none of them in the first half of a part), else exactly at the limit;
/// never inside a `<...>` mention or custom emoji. A code block cut in two
/// is closed at the end of one part and reopened (with its language) at the
/// start of the next, so both still show as code.
pub fn split_message(text: &str, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest: String = text.to_owned();
    // The fence a part has to reopen: "```" plus its language.
    let mut reopen: Option<String> = None;
    while !rest.is_empty() {
        let mut part = String::new();
        if let Some(fence) = &reopen {
            part.push_str(fence);
            part.push('\n');
        }
        // Room left in this part, keeping four characters to close a code
        // block that is still open where it is cut.
        let room = limit.saturating_sub(part.chars().count()).saturating_sub(4).max(1);
        if part.chars().count() + rest.chars().count() <= limit {
            part.push_str(&rest);
            parts.push(part);
            break;
        }
        let chars: Vec<(usize, char)> = rest.char_indices().collect();
        let hard = chars.get(room).map_or(rest.len(), |(byte, _)| *byte);
        let window = &rest[..hard];
        let half = window.len() / 2;
        let cut = [window.rfind("\n\n"), window.rfind('\n'), window.rfind(char::is_whitespace)]
            .into_iter()
            .flatten()
            .find(|at| *at >= half && *at > 0)
            .unwrap_or(hard);
        // Not inside <@123>, <#123>, <:name:123> and the like.
        let cut = match (window[..cut].rfind('<'), window[..cut].rfind('>')) {
            (Some(open), close) if close.is_none_or(|close| close < open) && open > 0 => open,
            _ => cut,
        };
        let (head, tail) = rest.split_at(cut);
        part.push_str(head.trim_end());
        // Is a code block open at the end of this part? (A reopened one
        // starts the part, so its fence line counts like any other.)
        let mut fence: Option<String> = None;
        for line in part.lines() {
            if let Some(after) = line.trim_start().strip_prefix("```") {
                fence = match fence {
                    Some(_) => None,
                    None => Some(format!("```{}", after.split_whitespace().next().unwrap_or(""))),
                };
            }
        }
        if fence.is_some() {
            part.push_str("\n```");
        }
        parts.push(part);
        reopen = fence;
        rest = tail.trim_start_matches([' ', '\t']).trim_start_matches('\n').to_owned();
        if reopen.is_none() {
            rest = rest.trim_start().to_owned();
        }
    }
    parts
}

/// A search already sent is not sent again for this long.
const MEMBER_SEARCH_REMEMBER: Duration = Duration::from_secs(10 * 60);
/// How long typing must pause before a member search goes to Discord.
pub const MEMBER_SEARCH_PAUSE: Duration = Duration::from_millis(400);

/// Whether `query` in `guild` is worth asking Discord about: not asked in
/// the last few minutes. Notes it as asked when it is.
pub fn member_search_due(
    searches: &mut HashMap<(Snowflake, String), Instant>,
    guild: Snowflake,
    query: &str,
    now: Instant,
) -> bool {
    searches.retain(|_, sent| now.duration_since(*sent) < MEMBER_SEARCH_REMEMBER);
    let key = (guild, query.to_lowercase());
    if searches.contains_key(&key) {
        return false;
    }
    searches.insert(key, now);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_text_is_no_parts() {
        // send_current turns this into one empty part for the files.
        assert!(split_message("", 2000).is_empty());
    }

    #[test]
    fn short_messages_stay_whole() {
        assert_eq!(split_message("hello", 2000), ["hello"]);
        assert_eq!(split_message(&"a".repeat(2000), 2000).len(), 1);
    }

    #[test]
    fn long_messages_split_at_paragraphs_then_lines_then_spaces() {
        let text = format!("{}\n\n{}", "a".repeat(1500), "b".repeat(1500));
        assert_eq!(split_message(&text, 2000), ["a".repeat(1500), "b".repeat(1500)]);
        let words = "word ".repeat(1000);
        let parts = split_message(words.trim(), 2000);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|part| part.chars().count() <= 2000));
        assert!(parts.iter().all(|part| !part.starts_with(' ') && !part.ends_with(' ')));
        assert_eq!(parts.join(" "), words.trim());
    }

    #[test]
    fn text_without_spaces_is_cut_at_the_limit() {
        let parts = split_message(&"x".repeat(4500), 2000);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|part| part.chars().count() <= 2000));
        assert_eq!(parts.concat(), "x".repeat(4500));
    }

    #[test]
    fn mentions_and_custom_emoji_are_never_cut() {
        let text = format!("{}<:blob:123456789012345678> tail", "y".repeat(1990));
        let parts = split_message(&text, 2000);
        assert!(parts[1].starts_with("<:blob:123456789012345678>"), "{parts:?}");
    }

    #[test]
    fn a_code_block_cut_in_two_is_closed_and_reopened() {
        let code: String = (0..300).map(|n| format!("let line_{n} = {n};\n")).collect();
        let text = format!("look:\n```rust\n{code}```\ndone");
        let parts = split_message(&text, 2000);
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|part| part.chars().count() <= 2000), "{:?}", parts.iter().map(|p| p.chars().count()).collect::<Vec<_>>());
        assert!(parts[0].ends_with("\n```"));
        assert!(parts[1].starts_with("```rust\n"));
        for part in &parts {
            assert_eq!(part.matches("```").count() % 2, 0, "unbalanced: {part}");
        }
    }

    #[test]
    fn unicode_counts_characters_not_bytes() {
        let parts = split_message(&"é".repeat(3000), 2000);
        assert_eq!(parts.iter().map(|part| part.chars().count()).collect::<Vec<_>>().iter().sum::<usize>(), 3000);
        assert!(parts.iter().all(|part| part.chars().count() <= 2000));
    }

    #[test]
    fn shortcodes_become_emoji_outside_code() {
        let custom = |name: &str| (name == "kubecord").then(|| "<:kubecord:42>".to_owned());
        assert_eq!(
            expand_shortcodes("hi :smile: and :kubecord: :nope: 12:30:45", &custom),
            "hi 😄 and <:kubecord:42> :nope: 12:30:45"
        );
        assert_eq!(expand_shortcodes("`:smile:` ```\n:smile:\n```", &custom), "`:smile:` ```\n:smile:\n```");
        assert_eq!(expand_shortcodes(":+1: :thumbsup:", &custom), "👍 👍");
        // A server emoji named as a standard one stays the server's.
        assert_eq!(expand_shortcodes("<:wave:55> <a:wave:56> :wave:", &custom), "<:wave:55> <a:wave:56> 👋");
        assert_eq!(expand_shortcodes("<:wave: 5>", &custom), "<👋 5>");
    }

    #[test]
    fn standard_emoji_complete_by_shortcode() {
        let found = standard_emoji_matches("smile", 5);
        assert_eq!(found.first().map(|c| c.title.as_str()), Some(":smile:"));
        assert!(found.iter().all(|c| c.glyph.is_some() && c.display == c.raw));
    }

    #[test]
    fn a_search_is_sent_once_until_it_is_old() {
        let mut searches = HashMap::new();
        let start = Instant::now();
        let guild = Snowflake(1);
        assert!(member_search_due(&mut searches, guild, "jo", start));
        assert!(!member_search_due(&mut searches, guild, "JO", start + Duration::from_secs(5)));
        assert!(member_search_due(&mut searches, guild, "joh", start));
        assert!(member_search_due(&mut searches, Snowflake(2), "jo", start));
        assert!(member_search_due(&mut searches, guild, "jo", start + MEMBER_SEARCH_REMEMBER));
    }

    struct Names;

    impl crate::rich::Resolver for Names {
        fn user(&self, id: Snowflake) -> Option<String> {
            (id.0 < 3).then(|| "Ann".to_owned())
        }
        fn role(&self, _: Snowflake) -> Option<(String, u32)> {
            Some(("Mods".to_owned(), 0))
        }
        fn channel(&self, _: Snowflake) -> Option<String> {
            None
        }
        fn timestamp(&self, _: i64, _: char) -> String {
            String::new()
        }
    }

    #[test]
    fn an_edit_shows_names_and_sends_what_they_stand_for() {
        let raw = "hi <@1> <@1> <@2> <@&9> <:wave:55> <#4>";
        let (text, tokens) = editable(raw, &Names);
        // Another Ann, and a channel not known here, stay as they are.
        assert_eq!(text, "hi @Ann @Ann <@2> @Mods :wave: <#4>");
        assert_eq!(outgoing(&text, &tokens, &[]), raw);
        // A name already written as plain text is not made a mention.
        assert_eq!(editable("@Ann is <@1>", &Names).0, "@Ann is <@1>");
    }

    #[test]
    fn the_word_at_the_cursor_is_found() {
        assert_eq!(word_at("hé @Jo"), Some(('@', "jo".to_owned(), 3)));
        assert_eq!(word_at("a :x"), None);
        assert_eq!(word_at("a@b"), None);
        assert_eq!(word_at("done @jo "), None);
    }
}
