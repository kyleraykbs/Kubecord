//! What the screens about people draw: the member list, profiles, friends
//! and message requests.

use kc_app::members::MemberRow;
use kc_app::profile::{Connection, Look, Model, Mutual};
use kc_app::rich;
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Channel, Message, Relationship, State, StatusEmoji, StatusLine};
use serde::Serialize;

use crate::looks::{self, Fancy, Looks, Tag, Theme, looks};
use crate::view::{Names, Span, spans};

/// Avatars in lists, in pixels.
const FACE: u32 = 128;

/// A status under a name: an emoji (a character, or a picture) and text.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub text: String,
    pub emoji: Option<String>,
    pub picture: Option<String>,
}

pub fn status(line: &StatusLine) -> Status {
    let (emoji, picture) = match &line.emoji {
        Some(StatusEmoji::Unicode(emoji)) => (Some(emoji.clone()), None),
        Some(StatusEmoji::Custom { id, animated, .. }) => (None, Some(cdn::emoji(*id, *animated, 48))),
        None => (None, None),
    };
    Status { text: line.text.clone(), emoji, picture }
}

/// "Last seen 5 minutes ago", of someone offline whom this phone saw online.
fn last_seen(state: &State, user: Snowflake) -> Option<String> {
    Some(kc_state::last_seen_words(state.last_seen(user)?, kc_state::time::unix_millis_now()))
}

/// The other person of an open one-to-one DM, for the chat's top bar.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Partner {
    pub user: String,
    /// `online-mobile`: on a phone only.
    pub status: String,
    /// Their custom status, or what they are doing.
    pub line: Option<Status>,
    pub last_seen: Option<String>,
}

/// None in a group or a server.
pub fn partner(state: &State, channel: Snowflake) -> Option<Partner> {
    let user = state.channels.get(&channel)?.dm_recipient()?.id;
    let status = state.dot_status(user);
    Some(Partner {
        user: user.to_string(),
        // Activities of someone who left stay in their last presence.
        line: state.presence(user).filter(|_| status != "offline").and_then(|presence| presence.status_line()).as_ref().map(self::status),
        last_seen: last_seen(state, user),
        status,
    })
}

/// What picking an emoji gives (`name:id` for a server's, the character
/// otherwise), as a status keeps it.
pub fn picked_emoji(key: &str) -> Option<StatusEmoji> {
    if key.is_empty() {
        return None;
    }
    Some(match key.rsplit_once(':').map(|(name, id)| (name, id.parse())) {
        // Whether it moves is only for drawing it here, until Discord says.
        Some((name, Ok(id))) => StatusEmoji::Custom { id, name: name.to_owned(), animated: false },
        _ => StatusEmoji::Unicode(key.to_owned()),
    })
}

/// The other way around.
pub fn emoji_key(emoji: &StatusEmoji) -> String {
    match emoji {
        StatusEmoji::Unicode(emoji) => emoji.clone(),
        StatusEmoji::Custom { id, name, .. } => format!("{name}:{id}"),
    }
}

/// A heading (`header` alone) or a member.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Status>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bot: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub looks: Option<Looks>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Members {
    pub title: String,
    pub server: Option<String>,
    /// A group DM, and whether the account owns it.
    pub group: bool,
    pub owner: bool,
    /// All of them and those online, once Discord has said.
    pub total: Option<u32>,
    pub online: Option<u32>,
    pub rows: Vec<Row>,
}

pub fn members(state: &State, channel: Snowflake) -> Option<Members> {
    let list = kc_app::members::list(state, channel, FACE)?;
    let channel = state.channels.get(&channel)?;
    let guild = channel.guild_id;
    let group = guild.is_none();
    Some(Members {
        title: match channel.guild_id.and_then(|guild| state.guilds.get(&guild)) {
            Some(guild) => guild.name.clone(),
            None => state.channel_title(channel),
        },
        server: channel.guild_id.map(|guild| guild.to_string()),
        group,
        owner: group && channel.owner_id.is_some() && channel.owner_id == state.my_id(),
        total: list.counts.map(|(total, _)| total),
        online: list.counts.map(|(_, online)| online),
        rows: list
            .rows
            .into_iter()
            .map(|row| match row {
                MemberRow::Header(text) => Row { header: Some(text), ..Row::default() },
                MemberRow::Member { id, name, avatar, color, status: dot, summary, bot } => Row {
                    id: Some(id.to_string()),
                    name: Some(name),
                    avatar: Some(avatar),
                    color,
                    status: Some(dot),
                    line: summary.as_ref().map(status),
                    bot,
                    looks: state.users.get(&id).and_then(|user| looks(state, guild, user)),
                    ..Row::default()
                },
            })
            .collect(),
    })
}

/// How a user relates to the account.
pub fn relation(kind: Option<u8>) -> Option<&'static str> {
    match kind? {
        Relationship::FRIEND => Some("friend"),
        Relationship::BLOCKED => Some("blocked"),
        Relationship::INCOMING_REQUEST => Some("incoming"),
        Relationship::OUTGOING_REQUEST => Some("outgoing"),
        _ => None,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Friend {
    pub id: String,
    pub name: String,
    pub username: String,
    pub avatar: String,
    pub status: String,
    pub line: Option<Status>,
    pub last_seen: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub looks: Option<Looks>,
}

/// Everyone the account has some relationship with, by kind.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Friends {
    pub friends: Vec<Friend>,
    pub incoming: Vec<Friend>,
    pub outgoing: Vec<Friend>,
    pub blocked: Vec<Friend>,
    /// Message requests waiting (not counting what Discord takes for spam).
    pub requests: usize,
}

pub fn friends(state: &State) -> Friends {
    let list = |kind| {
        state
            .relationships_of(kind)
            .into_iter()
            .map(|(_, user)| {
                let dot = state.dot_status(user.id);
                Friend {
                    id: user.id.to_string(),
                    name: state.display_name(None, user),
                    username: user.username.clone(),
                    avatar: cdn::user_avatar(user.id, user.avatar.as_deref(), FACE),
                    // As in the top bar: what they did before they left is over.
                    line: state.presence(user.id).filter(|_| dot != "offline").and_then(|presence| presence.status_line()).as_ref().map(status),
                    last_seen: last_seen(state, user.id),
                    looks: looks(state, None, user),
                    status: dot,
                }
            })
            .collect()
    };
    Friends {
        friends: list(Relationship::FRIEND),
        incoming: list(Relationship::INCOMING_REQUEST),
        outgoing: list(Relationship::OUTGOING_REQUEST),
        blocked: list(Relationship::BLOCKED),
        requests: state.message_requests(false).len(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageRequest {
    pub channel: String,
    pub name: String,
    pub avatar: Option<String>,
    pub spam: bool,
    /// What they wrote first, once it is in.
    pub text: Option<String>,
}

pub fn message_requests(state: &State, previews: &[(Snowflake, String)]) -> Vec<MessageRequest> {
    [false, true]
        .into_iter()
        .flat_map(|spam| state.message_requests(spam).into_iter().map(move |channel| (spam, channel)))
        .map(|(spam, channel): (bool, &Channel)| MessageRequest {
            channel: channel.id.to_string(),
            name: state.channel_title(channel),
            avatar: channel.dm_recipient().map(|user| cdn::user_avatar(user.id, user.avatar.as_deref(), FACE)),
            spam,
            text: previews.iter().find(|(id, _)| *id == channel.id).map(|(_, text)| text.clone()),
        })
        .collect()
}

/// The friends to pick from: to start a DM or a group, or to add to `group`.
/// `with` comes first and is there even when no friend.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Picking {
    pub title: Option<String>,
    /// How many are in already, the account included.
    pub members: usize,
    pub most: usize,
    pub friends: Vec<Friend>,
}

pub fn picking(state: &State, group: Option<Snowflake>, with: Option<Snowflake>) -> Picking {
    let channel = group.and_then(|id| state.channels.get(&id));
    let inside: Vec<Snowflake> =
        channel.and_then(|channel| channel.recipients.as_ref()).into_iter().flatten().map(|user| user.id).collect();
    let mut friends = friends(state).friends;
    friends.retain(|friend| !inside.iter().any(|id| id.to_string() == friend.id));
    if let Some(user) = with.and_then(|id| state.users.get(&id)) {
        let id = user.id.to_string();
        friends.retain(|friend| friend.id != id);
        friends.insert(
            0,
            Friend {
                id,
                name: state.display_name(None, user),
                username: user.username.clone(),
                avatar: cdn::user_avatar(user.id, user.avatar.as_deref(), FACE),
                status: state.dot_status(user.id),
                line: None,
                last_seen: None,
                looks: looks(state, None, user),
            },
        );
    }
    Picking {
        title: channel.map(|channel| state.channel_title(channel)),
        members: inside.len() + 1,
        most: kc_app::group_dm::MAX_GROUP_SIZE,
        friends,
    }
}

// -- profiles ----------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileLook {
    pub name: String,
    pub avatar: String,
    /// The avatar as large as Discord has it.
    pub full: String,
    pub banner: Option<String>,
    pub color: u32,
    pub bio: Vec<Span>,
    pub pronouns: String,
    pub theme: Option<Theme>,
    pub around: Option<String>,
    /// The numbers of its effect and its frame: see `Request::Product`.
    pub effect: Option<String>,
    pub frame: Option<String>,
    pub fancy: Option<Fancy>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Role {
    pub name: String,
    pub color: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Linked {
    pub service: String,
    pub name: String,
    pub url: Option<String>,
    pub verified: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Common {
    pub id: String,
    pub name: String,
    pub detail: Option<String>,
    pub icon: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub title: String,
    pub details: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub me: bool,
    pub bot: bool,
    pub username: String,
    pub global_name: String,
    /// Its own look in the server it was opened in; none elsewhere.
    pub server: Option<ProfileLook>,
    pub server_id: Option<String>,
    pub server_name: Option<String>,
    pub global: ProfileLook,
    pub tag: Option<Tag>,
    pub status: String,
    pub last_seen: Option<String>,
    pub line: Status,
    pub devices: Vec<String>,
    pub relation: Option<&'static str>,
    pub created: u64,
    pub joined: Option<u64>,
    pub friends_since: Option<u64>,
    pub roles: Vec<Role>,
    pub can_nick: bool,
    pub nick: Option<String>,
    pub friend_nick: Option<String>,
    pub note: Option<String>,
    pub activities: Vec<Activity>,
    pub connections: Vec<Linked>,
    /// In common; none until Discord has said.
    pub friends: Option<Vec<Common>>,
    pub servers: Option<Vec<Common>>,
    pub groups: Vec<Common>,
    /// A bot's app can be added.
    pub app: bool,
    /// Only from its own page.
    pub app_page: Option<String>,
}

/// The same picture at another size.
fn sized(url: &str, pixels: u32) -> String {
    match url.rsplit_once("?size=") {
        Some((path, _)) => format!("{path}?size={pixels}"),
        None => url.to_owned(),
    }
}

fn common(list: Vec<Mutual>) -> Vec<Common> {
    list.into_iter()
        .map(|mutual| Common {
            id: mutual.id.to_string(),
            name: mutual.name,
            detail: mutual.detail,
            icon: mutual.icon.map(|icon| sized(&icon, FACE)),
            status: mutual.status,
        })
        .collect()
}

/// `note` is none until it is in; `answer` is Discord's profile, once in.
pub fn profile(state: &State, model: &Model, note: Option<&str>, answer: Option<&serde_json::Value>) -> Profile {
    use kc_app::profile::View;
    let look = |look: &Look, view: View| {
        let names = Names { state, guild: model.guild, mentions: &[] };
        ProfileLook {
            name: model.shown_name(view),
            avatar: sized(&look.avatar, 256),
            full: sized(&look.avatar, 1024),
            banner: look.banner.as_deref().map(|banner| sized(banner, 1024)),
            color: look.color.unwrap_or_else(|| kc_app::profile::fallback_color(model.user_id)),
            bio: spans(&rich::parse(&look.bio), &names),
            pronouns: look.pronouns.clone(),
            theme: look.theme.map(looks::theme),
            around: look.around.map(looks::around),
            effect: look.effect.map(|sku| sku.to_string()),
            frame: look.frame.map(|sku| sku.to_string()),
            fancy: if view == View::Server { &model.server_name_style } else { &model.name_style }.as_ref().and_then(looks::fancy),
        }
    };
    let in_server = model.has_server_profile();
    let install = model.application.as_ref().and_then(kc_app::add_app::Install::from_profile);
    let here = install.as_ref().is_some_and(|install| install.guild.is_some() || install.user.is_some());
    let (friends, servers) = match answer.filter(|_| !model.is_me) {
        Some(answer) => {
            let (friends, servers) = kc_app::profile::mutuals(state, answer);
            (Some(common(friends)), Some(common(servers)))
        }
        None => (None, None),
    };
    Profile {
        id: model.user_id.to_string(),
        me: model.is_me,
        bot: model.bot,
        username: model.username.clone(),
        global_name: model.global_name.clone(),
        server: in_server.then(|| look(&model.server, View::Server)),
        server_id: model.guild.filter(|_| in_server).map(|guild| guild.to_string()),
        server_name: in_server.then(|| model.guild_name.clone()),
        global: look(&model.global, View::Global),
        tag: model.tag.clone().map(Tag::of),
        status: model.status.clone(),
        last_seen: model.last_seen.clone(),
        line: status(&StatusLine { emoji: model.status_emoji.clone(), text: model.status_text.clone() }),
        devices: if model.status == "offline" { Vec::new() } else { model.devices.clone() },
        relation: relation(model.relationship),
        created: model.created_ms,
        joined: model.joined_ms,
        friends_since: model.friends_since,
        roles: model.roles.iter().map(|(name, color)| Role { name: name.clone(), color: *color }).collect(),
        can_nick: model.can_server_nick,
        nick: model.server_nick.clone(),
        friend_nick: model.friend_nick.clone(),
        note: note.map(str::to_owned),
        activities: kc_app::profile::activities(state, model.user_id)
            .into_iter()
            .map(|(title, details)| Activity { title, details })
            .collect(),
        connections: model
            .connections
            .iter()
            .map(|connection: &Connection| Linked {
                service: connection.service(),
                name: connection.name.clone(),
                url: connection.url(),
                verified: connection.verified,
            })
            .collect(),
        friends,
        servers,
        groups: if model.is_me { Vec::new() } else { common(kc_app::profile::mutual_groups(state, model.user_id)) },
        app: here,
        app_page: install.filter(|_| !here).and_then(|install| install.custom_url),
    }
}

// -- the inbox ---------------------------------------------------------------

/// A message in the inbox: what it says, briefly.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Letter {
    pub id: String,
    pub name: String,
    pub color: Option<u32>,
    pub avatar: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub looks: Option<Looks>,
    pub millis: u64,
    pub text: Vec<Span>,
    /// It holds a picture, file, card or the like.
    pub attached: bool,
}

pub fn letter(state: &State, guild: Option<Snowflake>, message: &Message) -> Letter {
    let names = Names { state, guild, mentions: &message.mentions };
    let author = &message.author;
    Letter {
        id: message.id.to_string(),
        name: state.display_name(guild, author),
        color: guild.and_then(|guild| state.member_color(guild, author.id)),
        avatar: cdn::user_avatar(author.id, author.avatar.as_deref(), FACE),
        looks: looks(state, guild, author),
        millis: message.id.timestamp(),
        text: spans(&rich::parse(&message.content), &names),
        attached: !message.attachments.is_empty() || !message.embeds.is_empty(),
    }
}
