//! What the phone draws of polls and of apps' buttons, menus and layouts,
//! and the lists the chat's own screens show: pins, search results, posts.

use kc_app::components::{self, kind};
use kc_app::polls;
use kc_app::rich;
use kc_app::session::Session;
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Attachment, ChannelType, Message, State};
use serde::Serialize;
use serde_json::Value;

use super::{File, MessageRow, Names, Picture, Screen, Span, mosaic, row, spans};

/// An emoji on a button, menu option or poll answer: `text`, or a picture.
#[derive(Debug, Serialize)]
pub struct Emoji {
    pub text: String,
    pub url: Option<String>,
}

fn emoji(from: &Value) -> Option<Emoji> {
    let text = from["name"].as_str().unwrap_or_default().to_owned();
    let url = from["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .map(|id| cdn::emoji(Snowflake(id), from["animated"] == true, 48));
    (url.is_some() || !text.is_empty()).then_some(Emoji { text, url })
}

#[derive(Debug, Serialize)]
pub struct PollAnswer {
    pub id: u32,
    pub text: String,
    pub emoji: Option<Emoji>,
    pub votes: String,
    pub percent: u32,
    pub mine: bool,
    /// Has the most votes (of an ended poll).
    pub won: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollView {
    pub question: String,
    pub hint: &'static str,
    pub answers: Vec<PollAnswer>,
    pub several: bool,
    pub closed: bool,
    pub voted: bool,
    /// "5 votes", and the time left.
    pub votes: String,
    pub left: Option<String>,
}

pub(super) fn poll(message: &Message) -> Option<PollView> {
    let poll = message.poll.as_ref()?;
    let closed = poll.is_closed(polls::now_ms());
    let total = poll.total();
    let most = poll.answers.iter().map(|answer| poll.count(answer.answer_id)).max().unwrap_or(0);
    Some(PollView {
        question: poll.question.text.clone().unwrap_or_else(|| "Poll".to_owned()),
        hint: if closed {
            "Voting has ended"
        } else if poll.allow_multiselect {
            "Select one or more answers"
        } else {
            "Select one answer"
        },
        answers: poll
            .answers
            .iter()
            .map(|answer| {
                let count = poll.count(answer.answer_id);
                PollAnswer {
                    id: answer.answer_id,
                    text: answer.poll_media.text.clone().unwrap_or_default(),
                    emoji: answer.poll_media.emoji.as_ref().map(|emoji| Emoji {
                        text: emoji.name.clone().unwrap_or_default(),
                        url: emoji.id.map(|id| cdn::emoji(id, emoji.animated, 48)),
                    }),
                    votes: polls::votes(count),
                    percent: (count * 100 + total / 2).checked_div(total).unwrap_or(0),
                    mine: poll.voted(answer.answer_id),
                    won: closed && most > 0 && count == most,
                }
            })
            .collect(),
        several: poll.allow_multiselect,
        closed,
        voted: poll.has_voted(),
        votes: polls::votes(total),
        left: (!closed).then(|| polls::time_left(poll)).flatten(),
    })
}

#[derive(Debug, Serialize)]
pub struct Choice {
    pub label: String,
    pub value: String,
    pub detail: String,
    pub emoji: Option<Emoji>,
    pub chosen: bool,
}

/// One component. `kind` says which of the rest it has.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    /// `row`, `button`, `select`, `section`, `text`, `thumbnail`,
    /// `gallery`, `file`, `separator` or `container`.
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    /// A section's button or thumbnail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessory: Option<Box<Part>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub text: Vec<Span>,
    /// A button's words, a menu's chosen options or placeholder, a
    /// thumbnail's description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<Emoji>,
    /// `primary`, `secondary`, `success`, `danger` or `link`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// What the app knows it by, and its component type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    pub disabled: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    pub min: u64,
    pub max: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
    pub height: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<File>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u64>,
    /// A separator with a line, and with more room.
    pub line: bool,
    pub large: bool,
}

struct Place<'a> {
    state: &'a State,
    guild: Option<Snowflake>,
    names: &'a Names<'a>,
    screen: Screen,
}

pub(super) fn components(message: &Message, state: &State, guild: Option<Snowflake>, names: &Names, screen: Screen) -> Vec<Part> {
    let place = Place { state, guild, names, screen };
    message.components.iter().filter_map(|component| part(component, &place)).collect()
}

fn inside(component: &Value, place: &Place) -> Vec<Part> {
    component["components"].as_array().into_iter().flatten().filter_map(|child| part(child, place)).collect()
}

fn part(component: &Value, place: &Place) -> Option<Part> {
    let known = component["type"].as_u64()?;
    Some(match known {
        kind::ACTION_ROW => Part { kind: "row", parts: inside(component, place), ..Part::default() },
        kind::BUTTON => {
            let style = component["style"].as_u64().unwrap_or(2);
            Part {
                kind: "button",
                label: component["label"].as_str().filter(|text| !text.is_empty()).map(str::to_owned),
                emoji: emoji(&component["emoji"]),
                style: Some(match style {
                    1 => "primary",
                    3 => "success",
                    4 => "danger",
                    5 => "link",
                    _ => "secondary",
                }),
                url: component["url"].as_str().map(str::to_owned),
                id: component["custom_id"].as_str().map(str::to_owned),
                component: Some(known),
                // A premium button buys something; that is for Discord's own client.
                disabled: component["disabled"] == true || style == 6,
                ..Part::default()
            }
        }
        kind::STRING_SELECT | kind::USER_SELECT | kind::ROLE_SELECT | kind::MENTIONABLE_SELECT | kind::CHANNEL_SELECT => {
            let choices = choices(component, known, place.state, place.guild);
            let chosen: Vec<&str> =
                choices.iter().filter(|choice| choice.chosen).map(|choice| choice.label.as_str()).collect();
            Part {
                kind: "select",
                label: Some(if chosen.is_empty() {
                    component["placeholder"].as_str().unwrap_or("Make a selection").to_owned()
                } else {
                    chosen.join(", ")
                }),
                id: component["custom_id"].as_str().map(str::to_owned),
                component: Some(known),
                disabled: component["disabled"] == true,
                min: component["min_values"].as_u64().unwrap_or(1),
                max: component["max_values"].as_u64().unwrap_or(1).max(1),
                choices,
                ..Part::default()
            }
        }
        kind::TEXT_DISPLAY => Part {
            kind: "text",
            text: spans(&rich::parse(component["content"].as_str()?), place.names),
            ..Part::default()
        },
        kind::SECTION => Part {
            kind: "section",
            parts: inside(component, place),
            accessory: part(&component["accessory"], place).map(Box::new),
            ..Part::default()
        },
        kind::THUMBNAIL => {
            let media = &component["media"];
            Part {
                kind: "thumbnail",
                url: media["proxy_url"].as_str().or(media["url"].as_str()).map(str::to_owned),
                label: component["description"].as_str().map(str::to_owned),
                ..Part::default()
            }
        }
        kind::MEDIA_GALLERY => {
            let items: Vec<Attachment> = component["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let mut media = components::media_attachment(&item["media"], None)?;
                    if item["spoiler"] == true {
                        media.flags |= 1 << 3;
                    }
                    Some(media)
                })
                .collect();
            media("gallery", &items, place.screen)
        }
        kind::FILE => {
            media("file", &[components::media_attachment(&component["file"], component["name"].as_str())?], place.screen)
        }
        kind::SEPARATOR => Part {
            kind: "separator",
            line: component["divider"].as_bool().unwrap_or(true),
            large: component["spacing"] == 2,
            ..Part::default()
        },
        kind::CONTAINER => {
            let inner = Screen { width: place.screen.width - 28, ..place.screen };
            Part {
                kind: "container",
                parts: inside(component, &Place { screen: inner, ..*place }),
                color: component["accent_color"].as_u64().filter(|color| *color != 0),
                ..Part::default()
            }
        }
        _ => return None,
    })
}

/// Attachments as in any message: pictures together, the rest listed.
fn media(kind: &'static str, items: &[Attachment], screen: Screen) -> Part {
    let (shown, listed): (Vec<&Attachment>, Vec<&Attachment>) = items.iter().partition(|file| super::is_shown(file));
    let (pictures, height) = mosaic(&shown, screen);
    Part { kind, pictures, height, files: listed.into_iter().map(File::of).collect(), ..Part::default() }
}

/// A menu's options: its own, or the people, roles or channels here.
pub(crate) fn choices(select: &Value, kind: u64, state: &State, guild: Option<Snowflake>) -> Vec<Choice> {
    if kind != kind::STRING_SELECT {
        return components::select_choices(kind, guild, state)
            .into_iter()
            .map(|(label, value, detail, _, chosen)| Choice { label, value, detail, emoji: None, chosen })
            .collect();
    }
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    select["options"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|option| Choice {
            label: text(&option["label"]),
            value: text(&option["value"]),
            detail: text(&option["description"]),
            emoji: emoji(&option["emoji"]),
            chosen: option["default"] == true,
        })
        .collect()
}

/// A message away from its channel, and where it is.
#[derive(Debug, Serialize)]
pub struct Found {
    pub channel: String,
    pub place: String,
    pub message: MessageRow,
}

/// Messages found by a search or pinned, each with its own header.
pub fn found(session: &Session, messages: &[Message], width: i32, scale: f32) -> Vec<Found> {
    let screen = Screen::new(width, scale);
    session.store.read(|state| {
        messages
            .iter()
            .map(|message| {
                let channel = state.channels.get(&message.channel_id);
                let guild = channel.and_then(|channel| channel.guild_id);
                Found {
                    channel: message.channel_id.to_string(),
                    place: channel.map_or_else(String::new, |channel| {
                        let title = state.channel_title(channel);
                        if channel.is_private() { title } else { format!("#{title}") }
                    }),
                    message: row(state, guild, message, None, screen),
                }
            })
            .collect()
    })
}

/// A post in a forum or media channel.
#[derive(Debug, Serialize)]
pub struct Post {
    pub id: String,
    pub name: String,
    /// When something was last said in it.
    pub millis: u64,
    pub unread: bool,
    pub mentions: u32,
}

#[derive(Debug, Serialize)]
pub struct Forum {
    pub title: String,
    pub topic: Option<String>,
    pub posts: Vec<Post>,
}

/// A forum's active posts, the latest first: threads the store has, which
/// come with the server.
pub fn forum(state: &State, id: Snowflake) -> Option<Forum> {
    let forum = state.channels.get(&id)?;
    let mut posts: Vec<Post> = state
        .channels
        .values()
        .filter(|channel| channel.parent_id == Some(id) && channel.kind.is_thread())
        .map(|channel| Post {
            id: channel.id.to_string(),
            name: state.channel_title(channel),
            millis: channel.last_message_id.unwrap_or(channel.id).timestamp(),
            unread: state.unread(channel.id),
            mentions: state.mention_count(channel.id),
        })
        .collect();
    posts.sort_by_key(|post| std::cmp::Reverse(post.millis));
    Some(Forum { title: state.channel_title(forum), topic: forum.topic.clone().filter(|topic| !topic.trim().is_empty()), posts })
}

pub fn is_forum(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::GuildForum | ChannelType::GuildMedia)
}
