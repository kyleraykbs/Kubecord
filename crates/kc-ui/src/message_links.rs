//! Message Link Previews (Settings → Features): a link to a Discord message
//! (`https://discord.com/channels/<server or @me>/<channel>/<message>`, also
//! on `ptb.`/`canary.` and `discordapp.com`) shows a small card of that
//! message under the one that links it: who wrote it and when, its text
//! (a few lines), its first picture, and where it is. Clicking the card
//! goes to the message.
//!
//! The message comes from the store when it is loaded; otherwise it is
//! fetched the way the web client's `fetchMessage` does (a user account
//! cannot `GET` one message by id): `GET /channels/{c}/messages?limit=1&
//! around={m}`. Each link is fetched at most once a session per account,
//! failures (deleted, no access) included, and never for a channel the
//! account does not have or cannot read.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use gtk::glib;
use gtk::prelude::*;
use regex::Regex;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Message, State, permissions};

use crate::content::format_time;
use crate::fitted::Fitted;
use crate::session::AccountId;
use crate::shell::AppState;
use crate::widgets::{hex_color, label, max_width};

/// At most this many previews under one message.
const MOST: usize = 3;
/// The preview's text is cut to this many lines and characters.
const LINES: usize = 4;
const CHARS: usize = 300;
/// A card is at most this wide.
const WIDTH: i32 = 520;

/// A linked message: its channel and id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MessageLink {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
}

/// The message links in `content`, first to last, each once, leaving out
/// those in code and those in `<…>` (which Discord shows without a
/// preview too).
pub(crate) fn message_links(content: &str) -> Vec<MessageLink> {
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
fn preview_text(text: &str) -> String {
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

/// What is known of a linked message this session.
enum Linked {
    /// Being fetched; the cards waiting for it.
    Pending(Vec<glib::WeakRef<gtk::Box>>),
    Found(Box<Message>),
    /// Deleted, not readable, or the request failed.
    Missing,
}

thread_local! {
    static LINKED: RefCell<HashMap<(AccountId, Snowflake), Linked>> = RefCell::default();
}

/// Whether the account has `channel_id` and may read its history.
fn readable(state: &State, channel_id: Snowflake) -> bool {
    let Some(channel) = state.channels.get(&channel_id) else {
        return false;
    };
    channel.is_private()
        || (state.can(channel_id, permissions::VIEW_CHANNEL)
            && state.can(channel_id, permissions::READ_MESSAGE_HISTORY))
}

impl AppState {
    /// Preview cards for the message links in `message` (none when the
    /// feature is off).
    pub(crate) fn message_link_cards(self: &Rc<Self>, message: &Message, state: &State) -> Vec<gtk::Widget> {
        if !self.capture.borrow().message_link_embeds || !message.content.contains("/channels/") {
            return Vec::new();
        }
        let Some((account, http, store)) = self.active() else {
            return Vec::new();
        };
        let mut cards = Vec::new();
        for link in message_links(&message.content)
            .into_iter()
            .filter(|link| link.message_id != message.id)
            .take(MOST)
        {
            if !readable(state, link.channel_id) {
                continue;
            }
            let frame = gtk::Box::new(gtk::Orientation::Vertical, 4);
            frame.add_css_class("kc-embed");
            frame.add_css_class("kc-message-link");
            frame.set_size_request(320, -1);
            frame.set_margin_top(2);

            // The store's copy first: it is the newest.
            if let Some(found) = state
                .messages
                .get(&link.channel_id)
                .and_then(|buffer| buffer.get(link.message_id))
            {
                self.fill_message_link(&frame, found, state);
                cards.push(max_width(&frame, WIDTH).upcast());
                continue;
            }
            let key = (account, link.message_id);
            let known = LINKED.with_borrow_mut(|linked| match linked.get_mut(&key) {
                Some(Linked::Found(found)) => Some(Some(found.clone())),
                Some(Linked::Missing) => Some(None),
                Some(Linked::Pending(waiting)) => {
                    waiting.push(frame.downgrade());
                    None
                }
                None => {
                    linked.insert(key, Linked::Pending(vec![frame.downgrade()]));
                    let store = store.clone();
                    let http = http.clone();
                    // The web client's fetchMessage: one message around the id.
                    crate::video_setup::spawn_local(
                        self,
                        async move { http.messages_around(link.channel_id, 1, link.message_id).await },
                        move |app, result| app.message_link_fetched(key, link, result.ok(), &store),
                    );
                    None
                }
            });
            match known {
                // Missing: no card at all.
                Some(None) => continue,
                Some(Some(found)) => self.fill_message_link(&frame, &found, state),
                None => {
                    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    line.append(&crate::widgets::loader(16));
                    line.append(&label("Loading message…", &["caption", "dim-label"]));
                    frame.append(&line);
                }
            }
            cards.push(max_width(&frame, WIDTH).upcast());
        }
        cards
    }

    fn message_link_fetched(
        self: &Rc<Self>,
        key: (AccountId, Snowflake),
        link: MessageLink,
        messages: Option<Vec<Message>>,
        store: &kc_state::Store,
    ) {
        // "Around" answers with a neighbour when the message is gone.
        let found = messages
            .into_iter()
            .flatten()
            .find(|found| found.id == link.message_id && found.channel_id == link.channel_id);
        let waiting = LINKED.with_borrow_mut(|linked| {
            let entry = match &found {
                Some(found) => Linked::Found(Box::new(found.clone())),
                None => Linked::Missing,
            };
            match linked.insert(key, entry) {
                Some(Linked::Pending(waiting)) => waiting,
                _ => Vec::new(),
            }
        });
        for frame in waiting.iter().filter_map(glib::WeakRef::upgrade) {
            crate::widgets::clear_box(&frame);
            match &found {
                Some(found) => store.read(|state| self.fill_message_link(&frame, found, state)),
                None => frame.set_visible(false),
            }
        }
    }

    /// Draws `linked` into a preview card.
    fn fill_message_link(self: &Rc<Self>, frame: &gtk::Box, linked: &Message, state: &State) {
        let channel = state.channels.get(&linked.channel_id);
        let guild = linked.guild_id.or_else(|| channel.and_then(|channel| channel.guild_id));

        // Who and when.
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let name = state.display_name(guild, &linked.author);
        let avatar_url = guild
            .and_then(|guild| {
                let hash = state.member(guild, linked.author.id)?.avatar.clone()?;
                Some(cdn::member_avatar(guild, linked.author.id, &hash, 40))
            })
            .unwrap_or_else(|| cdn::user_avatar(linked.author.id, linked.author.avatar.as_deref(), 40));
        header.append(&self.images.avatar(20, &name, Some(&avatar_url)));
        let author = gtk::Label::new(None);
        let escaped = glib::markup_escape_text(&name);
        match guild.and_then(|guild| state.member_color(guild, linked.author.id)) {
            Some(color) => author.set_markup(&format!(
                "<span foreground=\"{}\" weight=\"bold\">{escaped}</span>",
                hex_color(color)
            )),
            None => author.set_markup(&format!("<b>{escaped}</b>")),
        }
        author.set_ellipsize(gtk::pango::EllipsizeMode::End);
        header.append(&author);
        header.append(&label(&format_time(&linked.timestamp), &["caption", "dim-label"]));
        frame.append(&header);

        // What it says, rendered as in the chat but cut short.
        let text = if linked.content.trim().is_empty() {
            linked
                .embeds
                .iter()
                .find_map(|embed| embed.description.clone().or_else(|| embed.title.clone()))
                .unwrap_or_default()
        } else {
            linked.content.clone()
        };
        match self.text_widget(&preview_text(&text), guild, state) {
            Some(widget) => {
                if let Some(text) = widget.downcast_ref::<gtk::Label>() {
                    text.set_lines(LINES as i32);
                    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
                }
                frame.append(&widget);
            }
            None => {
                let what = match linked.attachments.len() {
                    0 => "Click to see message".to_owned(),
                    1 => linked.attachments[0].filename.clone(),
                    count => format!("{count} attachments"),
                };
                frame.append(&label(&what, &["dim-label"]));
            }
        }

        // Its first picture (not a spoiler).
        let picture = linked
            .attachments
            .iter()
            .find(|attachment| attachment.is_image() && !attachment.is_spoiler())
            .map(|attachment| {
                let url = if attachment.proxy_url.is_empty() { &attachment.url } else { &attachment.proxy_url };
                (url.clone(), attachment.width.unwrap_or(1), attachment.height.unwrap_or(1))
            })
            .or_else(|| {
                linked.embeds.iter().find_map(|embed| {
                    let media = embed.image.as_ref().or(embed.thumbnail.as_ref())?;
                    let url = media.proxy_url.clone().or_else(|| media.url.clone())?;
                    Some((url, media.width.unwrap_or(1), media.height.unwrap_or(1)))
                })
            });
        if let Some((url, width, height)) = picture {
            let scale = (160.0 / f64::from(width.max(1))).min(120.0 / f64::from(height.max(1))).min(1.0);
            let picture = gtk::Picture::new();
            picture.set_can_shrink(true);
            picture.set_content_fit(gtk::ContentFit::Cover);
            let around = gtk::Overlay::new();
            around.set_child(Some(&picture));
            let place = Fitted::new(
                &around,
                (((f64::from(width) * scale) as i32).max(24), ((f64::from(height) * scale) as i32).max(24)),
            );
            picture.add_css_class("kc-media");
            picture.set_overflow(gtk::Overflow::Hidden);
            let url = cdn::resized(&url, 320, 240);
            self.images.set_picture(&picture, &url);
            self.images.loader_over(&around, &picture, &[&url], 20);
            frame.append(&place);
        }

        // Where it is.
        let place = match channel {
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
        };
        if !place.is_empty() {
            let where_label = label(&place, &["caption", "dim-label"]);
            where_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            where_label.set_xalign(0.0);
            frame.append(&where_label);
        }

        frame.set_tooltip_text(Some("Go to Message"));
        frame.set_cursor_from_name(Some("pointer"));
        let click = gtk::GestureClick::new();
        let app = self.clone();
        let (channel_id, message_id) = (linked.channel_id, linked.id);
        click.connect_released(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            app.jump_to_result(channel_id, message_id);
        });
        frame.add_controller(click);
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
