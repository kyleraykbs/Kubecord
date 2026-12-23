//! Sharing messages: which ones are chosen (a range, single ones added
//! outside it, ones redacted inside it), gathering them, and the export as
//! text. How they are picked and drawn as a picture is the interface's.

use std::collections::BTreeSet;

use kc_core::Snowflake;
use kc_http::HttpClient;
use kc_state::{Message, State};
use serde::{Deserialize, Serialize};

use crate::logger;
use crate::rich::{self, Resolver};

/// Messages fetched at most for an export of messages no longer loaded.
const MAX_FETCH_PAGES: usize = 100;

/// How a message takes part in the share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Out,
    In,
    /// In the range but taken out: shown blocked out (or left out).
    Redacted,
    /// Only in an export: this many messages between two shared ones were
    /// not shared (the message given with it is the first of them).
    Skipped(usize),
}

/// What to export from `messages` (oldest first, every message from the
/// first shared to the last): the shared ones, with a [`Mark::Skipped`]
/// wherever shared messages are not neighbours.
pub fn export_items(
    messages: Vec<Message>,
    selection: &Selection,
    leave_out_redacted: bool,
) -> Vec<(Message, Mark)> {
    let mut out: Vec<(Message, Mark)> = Vec::new();
    let mut skipped: Option<(Message, usize)> = None;
    for message in messages {
        let mark = selection.mark(message.id);
        let hidden = mark == Mark::Out || (mark == Mark::Redacted && leave_out_redacted);
        if hidden {
            // Only between shared messages (not before the first).
            if !out.is_empty() {
                match &mut skipped {
                    Some((_, count)) => *count += 1,
                    None => skipped = Some((message, 1)),
                }
            }
            continue;
        }
        if let Some((first, count)) = skipped.take() {
            out.push((first, Mark::Skipped(count)));
        }
        out.push((message, mark));
    }
    out
}

/// "1 message skipped", "12 messages skipped".
pub fn skipped_text(count: usize) -> String {
    if count == 1 {
        "1 message skipped".to_owned()
    } else {
        format!("{count} messages skipped")
    }
}

/// What is chosen: a range, single messages added outside it, and ones
/// redacted inside it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Selection {
    /// The first message clicked, while waiting for the last.
    pub anchor: Option<Snowflake>,
    /// The message under the pointer while picking (previewed as the end).
    pub hover: Option<Snowflake>,
    /// The chosen range, oldest first (inclusive).
    pub range: Option<(Snowflake, Snowflake)>,
    pub included: BTreeSet<Snowflake>,
    pub excluded: BTreeSet<Snowflake>,
}

impl Selection {
    /// The range shown: the chosen one, or while picking, the first click to
    /// the pointer.
    pub fn shown_range(&self) -> Option<(Snowflake, Snowflake)> {
        self.range.or_else(|| {
            let anchor = self.anchor?;
            let other = self.hover.unwrap_or(anchor);
            Some((anchor.min(other), anchor.max(other)))
        })
    }

    fn in_range(&self, id: Snowflake) -> bool {
        self.shown_range()
            .is_some_and(|(start, end)| start <= id && id <= end)
    }

    pub fn mark(&self, id: Snowflake) -> Mark {
        if self.in_range(id) {
            if self.excluded.contains(&id) {
                Mark::Redacted
            } else {
                Mark::In
            }
        } else if self.included.contains(&id) {
            Mark::In
        } else {
            Mark::Out
        }
    }

    /// A right-click: inside the range it redacts (or restores), outside it
    /// adds (or removes) the message.
    pub fn toggle(&mut self, id: Snowflake) {
        let set = if self.in_range(id) {
            &mut self.excluded
        } else {
            &mut self.included
        };
        if !set.remove(&id) {
            set.insert(id);
        }
    }

    /// A click while picking: the first one starts the range, the second
    /// ends it. Does nothing once a range is chosen.
    pub fn click(&mut self, id: Snowflake) {
        if self.range.is_some() {
            return;
        }
        match self.anchor {
            None => {
                self.anchor = Some(id);
                self.hover = Some(id);
            }
            Some(anchor) => self.finish(anchor, id),
        }
    }

    /// Chooses the range from `a` to `b` (either order).
    pub fn finish(&mut self, a: Snowflake, b: Snowflake) {
        self.range = Some((a.min(b), a.max(b)));
        self.anchor = None;
        self.hover = None;
        // Messages now inside the range are in it; those added outside it
        // stay added only while outside.
        let range = self.range;
        self.included
            .retain(|id| !range.is_some_and(|(start, end)| start <= *id && *id <= end));
    }

    /// Whether anything would be shared.
    pub fn has_any(&self) -> bool {
        self.range.is_some() || !self.included.is_empty()
    }

    /// The oldest and newest messages taking part.
    pub fn bounds(&self) -> Option<(Snowflake, Snowflake)> {
        let mut ids: Vec<Snowflake> = self.included.iter().copied().collect();
        if let Some((start, end)) = self.range {
            ids.push(start);
            ids.push(end);
        }
        Some((*ids.iter().min()?, *ids.iter().max()?))
    }
}

/// How to export.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOptions {
    pub picture: bool,
    pub times: bool,
    pub leave_out_redacted: bool,
    pub markdown: bool,
    pub high_resolution: bool,
}

/// The text of one message for a text export: its content with mentions
/// named, then its attachments and embeds.
pub fn message_text(message: &Message, resolver: &dyn Resolver) -> String {
    let pieces = rich::parse(&message.content);
    let mut text = rich::to_plain(&pieces, resolver, true);
    for attachment in &message.attachments {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("[{}] {}", attachment.filename, attachment.url));
    }
    for embed in &message.embeds {
        let title = embed.title.as_deref().or(embed.url.as_deref());
        if let Some(title) = title {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&format!("[embed] {title}"));
        }
    }
    text
}

/// The text export of `items` (oldest first). `name` and `body` give each
/// message's author and text; `time` its time.
pub fn format_text(
    items: &[(Message, Mark)],
    name: &dyn Fn(&Message) -> String,
    body: &dyn Fn(&Message) -> String,
    time: &dyn Fn(&Message) -> String,
    system: &dyn Fn(&Message) -> Option<String>,
    options: ExportOptions,
) -> String {
    let mut out = String::new();
    let mut last_author: Option<Snowflake> = None;
    for (message, mark) in items {
        match mark {
            Mark::Out => continue,
            Mark::Skipped(count) => {
                if options.markdown {
                    out.push_str(&format!("\n*··· {} ···*\n", skipped_text(*count)));
                } else {
                    out.push_str(&format!("··· {} ···\n", skipped_text(*count)));
                }
                last_author = None;
                continue;
            }
            Mark::Redacted if options.leave_out_redacted => continue,
            Mark::Redacted => {
                if options.markdown {
                    out.push_str("\n*[redacted message]*\n");
                } else {
                    out.push_str("[redacted message]\n");
                }
                last_author = None;
                continue;
            }
            Mark::In => {}
        }
        // A call, pin, join...: its sentence on a line of its own.
        if let Some(sentence) = system(message) {
            if options.markdown {
                out.push_str(&format!("\n*{sentence}*"));
                if options.times {
                    out.push_str(&format!(" · {}", time(message)));
                }
                out.push('\n');
            } else {
                if options.times {
                    out.push_str(&format!("[{}] ", time(message)));
                }
                out.push_str(&format!("{sentence}\n"));
            }
            last_author = None;
            continue;
        }
        let mut text = body(message);
        // Earlier versions the message logger kept, oldest first.
        if !message.edits.is_empty() {
            let earlier: Vec<String> = message
                .edits
                .iter()
                .map(|edit| {
                    if options.markdown {
                        format!("~~{}~~ *(edited)*", edit.content)
                    } else {
                        format!("[before edit] {}", edit.content)
                    }
                })
                .collect();
            text = format!("{}\n{text}", earlier.join("\n"));
        }
        // Kept by the message logger after it was deleted.
        if message.deleted {
            text = if options.markdown {
                format!("{text} *(deleted)*")
            } else {
                format!("{text} [deleted]")
            };
        }
        if options.markdown {
            if last_author != Some(message.author.id) {
                out.push('\n');
                out.push_str(&format!("**{}**", name(message)));
                if options.times {
                    out.push_str(&format!(" · {}", time(message)));
                }
                out.push('\n');
            }
            out.push_str(&text);
            out.push('\n');
        } else {
            let mut lines = text.lines();
            let first = lines.next().unwrap_or_default();
            if options.times {
                out.push_str(&format!("[{}] ", time(message)));
            }
            out.push_str(&format!("{}: {first}\n", name(message)));
            for line in lines {
                out.push_str(&format!("    {line}\n"));
            }
        }
        last_author = Some(message.author.id);
    }
    out.trim_start_matches('\n').to_owned()
}

/// How wide the bars are that stand for a redacted message's text in a
/// picture: roughly as long as it was, each at most `widest`.
pub fn redacted_bars(message: &Message, widest: i32) -> Vec<i32> {
    let mut left = message.content.chars().count().max(12) as i32 * 7;
    let mut bars = Vec::new();
    while left > 0 && bars.len() < 6 {
        let width = left.min(widest);
        bars.push(width);
        left -= width;
    }
    bars
}

/// The messages from `low` to `high`, when all of them are loaded.
pub fn loaded(state: &State, channel: Snowflake, low: Snowflake, high: Snowflake) -> Option<Vec<Message>> {
    let messages = state.messages.get(&channel)?.messages();
    // The store keeps one unbroken stretch: it has them all when that
    // stretch covers both bounds.
    let covered = messages.first()?.id <= low && messages.last()?.id >= high;
    covered.then(|| messages.iter().filter(|message| low <= message.id && message.id <= high).cloned().collect())
}

/// Asks Discord for the messages from `low` to `high`, and adds what the
/// message log kept of them.
pub async fn fetch(
    http: &HttpClient,
    channel: Snowflake,
    low: Snowflake,
    high: Snowflake,
) -> kc_http::Result<Vec<Message>> {
    let mut found: Vec<Message> = Vec::new();
    let mut after = Snowflake::new(low.get().saturating_sub(1));
    for _ in 0..MAX_FETCH_PAGES {
        let mut page = http.messages_after(channel, 100, after).await?;
        page.sort_by_key(|message| message.id);
        let full = page.len() == 100;
        let Some(last) = page.last().map(|message| message.id) else {
            break;
        };
        found.extend(page.into_iter().filter(|message| message.id <= high));
        if last >= high || !full {
            break;
        }
        after = last;
    }
    // Deleted messages the logger kept are not on Discord any more.
    found.extend(logger::deleted_between(channel, low, high));
    found.sort_by_key(|message| message.id);
    found.dedup_by_key(|message| message.id);
    let mut edits = logger::edits_between(channel, low, high);
    for message in &mut found {
        if message.edits.is_empty()
            && let Some(earlier) = edits.remove(&message.id)
        {
            message.edits = earlier;
        }
    }
    Ok(found)
}

/// A file name for the export: the channel's name and today's date.
pub fn file_stem(channel: &str, date: &str) -> String {
    let safe: String = channel
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' { c } else { '-' })
        .collect();
    format!("{safe}-{date}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> Snowflake {
        Snowflake::new(n)
    }

    #[test]
    fn two_clicks_choose_a_range_and_right_clicks_toggle() {
        let mut selection = Selection::default();
        selection.click(id(30));
        assert_eq!(selection.range, None);
        selection.hover = Some(id(10));
        assert_eq!(selection.mark(id(20)), Mark::In);
        selection.click(id(10));
        assert_eq!(selection.range, Some((id(10), id(30))));
        // Inside the range: redact, then restore.
        selection.toggle(id(20));
        assert_eq!(selection.mark(id(20)), Mark::Redacted);
        selection.toggle(id(20));
        assert_eq!(selection.mark(id(20)), Mark::In);
        // Outside: add, then remove.
        assert_eq!(selection.mark(id(50)), Mark::Out);
        selection.toggle(id(50));
        assert_eq!(selection.mark(id(50)), Mark::In);
        assert_eq!(selection.bounds(), Some((id(10), id(50))));
        selection.toggle(id(50));
        assert_eq!(selection.mark(id(50)), Mark::Out);
    }

    #[test]
    fn moving_an_end_past_the_other_swaps_them() {
        let mut selection = Selection::default();
        selection.finish(id(10), id(20));
        // Dragging the start (the end 20 stays) down past 20.
        let fixed = id(20);
        let moved = id(25);
        selection.range = Some((fixed.min(moved), fixed.max(moved)));
        assert_eq!(selection.range, Some((id(20), id(25))));
    }

    #[test]
    fn messages_not_next_to_each_other_say_how_many_are_between() {
        let message = |n: u64| -> Message {
            serde_json::from_value(serde_json::json!({
                "id": n.to_string(), "channel_id": "1", "content": "",
                "author": {"id": "1", "username": "a"}, "timestamp": "2026-11-21T10:00:00+00:00"
            }))
            .unwrap()
        };
        let mut selection = Selection::default();
        // Picked singly: 2 and 6; a range 8..=9 with 9 redacted.
        selection.toggle(id(2));
        selection.toggle(id(6));
        selection.finish(id(8), id(9));
        selection.toggle(id(9));
        let all: Vec<Message> = (1..=10).map(message).collect();
        let marks = |items: Vec<(Message, Mark)>| -> Vec<(u64, Mark)> {
            items.into_iter().map(|(message, mark)| (message.id.get(), mark)).collect()
        };
        assert_eq!(
            marks(export_items(all.clone(), &selection, false)),
            vec![
                (2, Mark::In),
                (3, Mark::Skipped(3)),
                (6, Mark::In),
                (7, Mark::Skipped(1)),
                (8, Mark::In),
                (9, Mark::Redacted),
            ]
        );
        // Redacted ones left out are not shown, so they are not at the end
        // either (nothing follows them).
        assert_eq!(
            marks(export_items(all, &selection, true)),
            vec![(2, Mark::In), (3, Mark::Skipped(3)), (6, Mark::In), (7, Mark::Skipped(1)), (8, Mark::In)]
        );
        assert_eq!(skipped_text(1), "1 message skipped");
    }

    #[test]
    fn edit_history_comes_before_the_text() {
        let mut message: Message = serde_json::from_value(serde_json::json!({
            "id": "1", "channel_id": "1", "content": "Meet at 6.",
            "author": {"id": "7", "username": "linus"}, "timestamp": "2026-11-21T10:00:00+00:00"
        }))
        .unwrap();
        message.edits = vec![kc_state::MessageEdit { content: "Meet at 5.".to_owned(), at: String::new() }];
        let items = vec![(message, Mark::In)];
        let name = |m: &Message| m.author.username.clone();
        let body = |m: &Message| m.content.clone();
        let time = |_: &Message| "10:00".to_owned();
        let system = |_: &Message| None;
        let mut options = ExportOptions {
            picture: false,
            times: false,
            leave_out_redacted: false,
            markdown: false,
            high_resolution: false,
        };
        assert_eq!(
            format_text(&items, &name, &body, &time, &system, options),
            "linus: [before edit] Meet at 5.\n    Meet at 6.\n"
        );
        options.markdown = true;
        assert_eq!(
            format_text(&items, &name, &body, &time, &system, options),
            "**linus**\n~~Meet at 5.~~ *(edited)*\nMeet at 6.\n"
        );
    }

    #[test]
    fn text_export_in_both_styles() {
        let message = |n: u64, author: u64, text: &str| -> Message {
            serde_json::from_value(serde_json::json!({
                "id": n.to_string(), "channel_id": "1", "content": text,
                "author": {"id": author.to_string(), "username": format!("user{author}")},
                "timestamp": "2026-11-21T10:00:00+00:00"
            }))
            .unwrap()
        };
        let mut call = message(5, 8, "");
        call.kind = 3;
        let mut gone = message(4, 8, "bye");
        gone.deleted = true;
        let items = vec![
            (message(1, 7, "hello\nthere"), Mark::In),
            (message(2, 7, "again"), Mark::In),
            (message(3, 8, "secret"), Mark::Redacted),
            (gone, Mark::In),
            (message(5, 8, ""), Mark::Skipped(2)),
            (call, Mark::In),
        ];
        let name = |m: &Message| m.author.username.clone();
        let body = |m: &Message| m.content.clone();
        let time = |_: &Message| "10:00".to_owned();
        let system = |m: &Message| (m.kind == 3).then(|| format!("{} started a call.", m.author.username));
        let mut options = ExportOptions {
            picture: false,
            times: true,
            leave_out_redacted: false,
            markdown: false,
            high_resolution: false,
        };
        assert_eq!(
            format_text(&items, &name, &body, &time, &system, options),
            "[10:00] user7: hello\n    there\n[10:00] user7: again\n[redacted message]\n[10:00] user8: bye [deleted]\n··· 2 messages skipped ···\n[10:00] user8 started a call.\n"
        );
        options.markdown = true;
        options.leave_out_redacted = true;
        options.times = false;
        assert_eq!(
            format_text(&items, &name, &body, &time, &system, options),
            "**user7**\nhello\nthere\nagain\n\n**user8**\nbye *(deleted)*\n\n*··· 2 messages skipped ···*\n\n*user8 started a call.*\n"
        );
    }
    #[test]
    fn a_redacted_message_leaves_only_bars() {
        let message = |text: &str| -> Message {
            serde_json::from_value(serde_json::json!({
                "id": "1", "channel_id": "1", "content": text,
                "author": {"id": "1", "username": "a"}, "timestamp": "2026-11-21T10:00:00+00:00"
            }))
            .unwrap()
        };
        assert_eq!(redacted_bars(&message(""), 560), [84]);
        assert_eq!(redacted_bars(&message(&"x".repeat(100)), 560), [560, 140]);
        assert_eq!(redacted_bars(&message(&"x".repeat(4000)), 560), [560; 6]);
        assert_eq!(file_stem("a/b c-d", "2026-05-06"), "a-b-c-d-2026-05-06");
    }
}
