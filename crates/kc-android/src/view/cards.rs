//! What the phone draws for the links in a message (other messages,
//! invites, Discord's own media), and what the message log kept of it.

use kc_app::links::{self, LinkMedia};
use kc_app::message_links::{self, MOST};
use kc_app::{greeting, rich};
use kc_core::Snowflake;
use kc_http::cdn;
use kc_http::client::Invite;
use kc_state::{Message, State, User};
use serde::Serialize;

use super::{Names, Picture, Screen, Span, Sticker, spans};

/// A linked message, looked up once its card is on screen.
#[derive(Debug, Serialize)]
pub struct Link {
    pub channel: String,
    pub message: String,
}

/// A link to a file on Discord that no embed shows. Its size is not known.
#[derive(Debug, Serialize)]
pub struct MediaLink {
    pub url: String,
    pub name: String,
    pub video: bool,
}

/// An earlier version of the text, kept by the message log.
#[derive(Debug, Serialize)]
pub struct Version {
    pub text: Vec<Span>,
    pub millis: u64,
}

/// An Activity someone started.
#[derive(Debug, Serialize)]
pub struct Game {
    pub name: String,
    pub icon: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Extras {
    pub linked: Vec<Link>,
    pub invites: Vec<String>,
    #[serde(rename = "media")]
    pub media: Vec<MediaLink>,
    /// The sticker to greet someone who joined with.
    pub wave: Option<Sticker>,
    pub deleted: bool,
    pub versions: Vec<Version>,
    pub game: Option<Game>,
}

impl Extras {
    pub(super) fn of(state: &State, guild: Option<Snowflake>, message: &Message, names: &Names) -> Self {
        let previews = message.flags & Message::FLAG_SUPPRESS_EMBEDS == 0;
        let mut invites = Vec::new();
        for code in links::invite_codes(&message.content).into_iter().filter(|_| previews) {
            if !invites.contains(&code) {
                invites.push(code);
            }
        }
        Self {
            linked: message_links::message_links(&message.content)
                .into_iter()
                .filter(|link| previews && link.message_id != message.id)
                .take(MOST)
                .filter(|link| message_links::readable(state, link.channel_id))
                .map(|link| Link { channel: link.channel_id.to_string(), message: link.message_id.to_string() })
                .collect(),
            invites,
            media: if previews { unshown_media(message) } else { Vec::new() },
            wave: greeting::offers_wave(state, guild, message).then(|| {
                let (id, format) = greeting::greet_sticker(state.my_id(), message.id);
                Sticker::new(id, format, "Wave")
            }),
            deleted: message.deleted,
            versions: message
                .edits
                .iter()
                .map(|edit| Version {
                    text: spans(&rich::parse(&edit.content), names),
                    millis: kc_state::time::iso_to_unix_millis(&edit.at).unwrap_or(0),
                })
                .collect(),
            game: message.activity_instance.as_ref().and(message.application.as_ref()).map(|app| Game {
                name: if app.name.is_empty() { "Activity".to_owned() } else { app.name.clone() },
                icon: app.icon.as_deref().map(|hash| cdn::app_icon(app.id, hash, 128)),
            }),
        }
    }
}

/// The links to media on Discord that no embed of the message shows.
fn unshown_media(message: &Message) -> Vec<MediaLink> {
    links::discord_media_links(&message.content)
        .into_iter()
        .filter(|link| {
            let same = |url: &Option<String>| url.as_deref().is_some_and(|url| links::same_link(url, link));
            !message.embeds.iter().any(|embed| {
                same(&embed.url)
                    || [&embed.thumbnail, &embed.image, &embed.video]
                        .into_iter()
                        .flatten()
                        .any(|media| same(&media.url) || same(&media.proxy_url))
            })
        })
        .map(|url| MediaLink {
            name: url.split(['?', '#']).next().and_then(|path| path.rsplit('/').next()).unwrap_or("Video").to_owned(),
            video: links::link_media_kind(&url) == Some(LinkMedia::Video),
            url,
        })
        .collect()
}

/// Whether the message is only a link to media shown under it.
pub(super) fn only_unshown_media(message: &Message) -> bool {
    message.embeds.is_empty()
        && message.flags & Message::FLAG_SUPPRESS_EMBEDS == 0
        && links::discord_media_links(&message.content).first().is_some_and(|link| link == message.content.trim())
}

/// A voice message's length and loudness over time.
#[derive(Debug, Serialize)]
pub struct Voice {
    pub seconds: f64,
    pub levels: Vec<u8>,
}

/// The message a link leads to, in short.
#[derive(Debug, Serialize)]
pub struct Linked {
    pub channel: String,
    pub message: String,
    pub name: String,
    pub color: Option<u32>,
    pub avatar: String,
    pub millis: u64,
    pub text: Vec<Span>,
    /// What it holds, when it has no text.
    pub instead: Option<String>,
    pub picture: Option<Picture>,
    pub place: String,
}

pub fn linked(state: &State, message: &Message, width: i32, scale: f32) -> Linked {
    let guild =
        message.guild_id.or_else(|| state.channels.get(&message.channel_id).and_then(|channel| channel.guild_id));
    let names = Names { state, guild, mentions: &message.mentions };
    let text = if message.content.trim().is_empty() {
        message
            .embeds
            .iter()
            .find_map(|embed| embed.description.clone().or_else(|| embed.title.clone()))
            .unwrap_or_default()
    } else {
        message.content.clone()
    };
    let text = spans(&rich::parse(&message_links::preview_text(&text)), &names);
    let picture = message
        .attachments
        .iter()
        .find(|file| file.is_image() && !file.is_spoiler())
        .map(|file| {
            let url = if file.proxy_url.is_empty() { &file.url } else { &file.proxy_url };
            (url.clone(), file.width.unwrap_or(1), file.height.unwrap_or(1))
        })
        .or_else(|| {
            message.embeds.iter().find_map(|embed| {
                let media = embed.image.as_ref().or(embed.thumbnail.as_ref())?;
                let url = media.proxy_url.clone().or_else(|| media.url.clone())?;
                Some((url, media.width.unwrap_or(1), media.height.unwrap_or(1)))
            })
        });
    let screen = Screen::new(width, scale);
    Linked {
        channel: message.channel_id.to_string(),
        message: message.id.to_string(),
        name: state.display_name(guild, &message.author),
        color: guild.and_then(|guild| state.member_color(guild, message.author.id)),
        avatar: guild
            .and_then(|guild| {
                let hash = state.member(guild, message.author.id)?.avatar.clone()?;
                Some(cdn::member_avatar(guild, message.author.id, &hash, 64))
            })
            .unwrap_or_else(|| cdn::user_avatar(message.author.id, message.author.avatar.as_deref(), 64)),
        millis: kc_state::time::iso_to_unix_millis(&message.timestamp).unwrap_or(0),
        instead: text.is_empty().then(|| match message.attachments.as_slice() {
            [] => "Tap to see message".to_owned(),
            [file] => file.filename.clone(),
            files => format!("{} attachments", files.len()),
        }),
        text,
        picture: picture.map(|(url, width, height)| Picture::small(&url, (width, height), (160.0, 120.0), screen)),
        place: message_links::place(state, message),
    }
}

/// The server an invite leads to.
#[derive(Debug, Serialize)]
pub struct Invited {
    pub code: String,
    pub server: String,
    pub name: String,
    pub icon: Option<String>,
    pub online: u32,
    pub members: u32,
    /// When the server was made.
    pub since: u64,
    pub joined: bool,
}

pub fn invited(state: &State, code: &str, invite: &Invite) -> Invited {
    let guild = invite.guild.as_ref();
    let id = guild.map(|guild| guild.id).unwrap_or_default();
    Invited {
        code: code.to_owned(),
        server: id.to_string(),
        name: guild.and_then(|guild| guild.name.clone()).unwrap_or_else(|| "Unknown Server".to_owned()),
        icon: guild.and_then(|guild| guild.icon.as_deref()).map(|hash| cdn::guild_icon(id, hash, 128)),
        online: invite.approximate_presence_count,
        members: invite.approximate_member_count,
        since: guild.map_or(0, |guild| guild.id.timestamp()),
        joined: state.guilds.contains_key(&id),
    }
}

#[derive(Debug, Serialize)]
pub struct Person {
    pub name: String,
    pub username: String,
    pub avatar: String,
}

/// The first people who reacted, and how many more there are.
#[derive(Debug, Serialize)]
pub struct Reactors {
    pub people: Vec<Person>,
    pub more: usize,
}

pub fn reactors(state: &State, channel: Snowflake, users: &[User], count: u32) -> Reactors {
    let guild = state.channels.get(&channel).and_then(|channel| channel.guild_id);
    let people: Vec<Person> = users
        .iter()
        .filter(|user| !state.is_blocked(user.id))
        .map(|user| Person {
            name: state.display_name(guild, user),
            username: user.username.clone(),
            avatar: cdn::user_avatar(user.id, user.avatar.as_deref(), 64),
        })
        .collect();
    Reactors { more: (count as usize).saturating_sub(people.len()), people }
}
