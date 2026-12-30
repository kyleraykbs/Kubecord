//! The screens that run a server, as rows Kotlin draws without knowing what
//! they are about: a [`Place`] gives a [`Page`], and what is done on it
//! comes back with the row's id (`app/admin.rs`). The rules and wording are
//! the desktop's, from kc-app.

use kc_app::channel_settings::{BITRATES, SLOWMODES, Tri};
use kc_app::moderation::{BAN_HISTORY, TIMEOUTS};
use kc_app::server_order::FOLDER_COLORS;
use kc_app::server_settings::{self as rules, AFK_TIMEOUTS};
use kc_core::Snowflake;
use kc_http::{Ban, Invite, cdn};
use kc_state::permissions::{self, GROUPS};
use kc_state::time::unix_millis_now;
use kc_state::{Channel, ChannelType, GuildEntry, Overwrite, Role, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Members drawn at once, as on the desktop.
const MOST_MEMBERS: usize = 200;
const MOST_HEIRS: usize = 50;

/// Which screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(tag = "at", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Place {
    Server { server: Snowflake },
    Overview { server: Snowflake },
    Roles { server: Snowflake },
    Role { server: Snowflake, role: Snowflake },
    Members { server: Snowflake },
    Invites { server: Snowflake },
    Emoji { server: Snowflake },
    Stickers { server: Snowflake },
    /// A new one without `sticker`.
    Sticker { server: Snowflake, sticker: Option<Snowflake> },
    Soundboard { server: Snowflake },
    Sound { server: Snowflake, sound: Option<Snowflake> },
    Bans { server: Snowflake },
    Audit { server: Snowflake },
    Community { server: Snowflake },
    Owner { server: Snowflake },
    Heirs { server: Snowflake },
    Heir { server: Snowflake, user: Snowflake },
    DeleteServer { server: Snowflake },

    /// What may be done to someone.
    Member { server: Snowflake, user: Snowflake },
    MemberRoles { server: Snowflake, user: Snowflake },
    MoveTo { server: Snowflake, user: Snowflake },
    Timeout { server: Snowflake, user: Snowflake },
    Kick { server: Snowflake, user: Snowflake },
    Ban { server: Snowflake, user: Snowflake },
    /// What someone may do, and why.
    Allowed { server: Snowflake, user: Snowflake, channel: Option<Snowflake> },

    NewChannel { server: Snowflake, category: Option<Snowflake> },
    NewCategory { server: Snowflake },
    Channel { channel: Snowflake },
    Overwrites { channel: Snowflake },
    AddOverwrite { channel: Snowflake },
    Overwrite { channel: Snowflake, target: Snowflake },
    Hidden { channel: Snowflake },
    /// A server's channels, to drag into order.
    Order { server: Snowflake },

    Folder {
        #[serde(with = "as_text")]
        folder: i64,
    },
}

/// Ids go over as text, as the interface's numbers are not wide enough.
mod as_text {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(id: &i64, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(id)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<i64, D::Error> {
        String::deserialize(from)?.parse().map_err(D::Error::custom)
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub title: String,
    pub detail: Option<String>,
    /// What the search field says; none without one.
    pub search: Option<&'static str>,
    /// A button beside the title.
    pub add: Option<Row>,
    /// The rows are filled in and sent together with this button.
    pub submit: Option<Submit>,
    /// Rows are dragged into order.
    pub order: bool,
    pub loading: bool,
    pub sections: Vec<Section>,
    /// Counts drawings, so a control Discord refused goes back.
    pub drawn: u64,
}

#[derive(Debug, Serialize)]
pub struct Submit {
    pub yes: String,
    pub danger: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Section {
    pub title: Option<String>,
    pub text: Option<String>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// Says something, or opens another place.
    #[default]
    Plain,
    Button,
    Switch,
    /// One of `choices`; the value is its place among them.
    Choice,
    Text,
    Number,
    Color,
    /// Deny, inherit, allow: -1, 0, 1.
    Tri,
    /// A file to pick: `most` is `image`, `emoji`, `sticker` or `sound`.
    File,
}

#[derive(Debug, Serialize)]
pub struct Ask {
    pub title: String,
    pub text: String,
    pub yes: &'static str,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub picture: Option<String>,
    /// Shows the title's letters while there is no picture.
    pub face: bool,
    /// A role's colour; 0 is none.
    pub dot: Option<u32>,
    pub value: Value,
    pub choices: Vec<String>,
    pub colors: Vec<u32>,
    pub hint: Option<&'static str>,
    pub files: Option<&'static str>,
    /// The longest text, or the largest number.
    pub most: Option<u32>,
    /// Must be filled in (a switch: on) before the form is sent.
    pub needed: bool,
    /// Must be typed exactly.
    pub exactly: Option<String>,
    pub off: bool,
    pub danger: bool,
    pub ask: Option<Ask>,
    pub open: Option<Place>,
    /// `open` slides up from the bottom.
    pub sheet: bool,
    /// Text copied by tapping.
    pub copy: Option<String>,
    /// When it happened, for the phone's clock to say.
    pub at: Option<u64>,
    /// An allowed (or denied) permission.
    pub allowed: Option<bool>,
    /// What else can be done, behind its button.
    pub acts: Vec<Row>,
}

impl Row {
    fn new(kind: Kind, id: impl Into<String>, title: impl Into<String>) -> Self {
        Self { kind, id: id.into(), title: title.into(), ..Self::default() }
    }

    fn plain(title: impl Into<String>) -> Self {
        Self::new(Kind::Plain, "", title)
    }

    fn open(title: impl Into<String>, place: Place) -> Self {
        Self { open: Some(place), ..Self::plain(title) }
    }

    fn sheet(title: impl Into<String>, place: Place) -> Self {
        Self { sheet: true, ..Self::open(title, place) }
    }

    fn button(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::new(Kind::Button, id, title)
    }

    fn switch(id: impl Into<String>, title: impl Into<String>, on: bool) -> Self {
        Self { value: json!(on), ..Self::new(Kind::Switch, id, title) }
    }

    fn text(id: impl Into<String>, title: impl Into<String>, now: &str, most: u32) -> Self {
        Self { value: json!(now), most: Some(most), ..Self::new(Kind::Text, id, title) }
    }

    fn choice(id: impl Into<String>, title: impl Into<String>, choices: Vec<String>, at: usize) -> Self {
        Self { value: json!(at), choices, ..Self::new(Kind::Choice, id, title) }
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        self.detail = (!detail.is_empty()).then_some(detail);
        self
    }

    fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    fn needed(mut self) -> Self {
        self.needed = true;
        self
    }

    fn ask(mut self, title: impl Into<String>, text: impl Into<String>, yes: &'static str) -> Self {
        self.ask = Some(Ask { title: title.into(), text: text.into(), yes });
        self
    }

    fn person(name: String, picture: String) -> Self {
        Self { picture: Some(picture), face: true, ..Self::plain(name) }
    }
}

impl Page {
    fn new(title: impl Into<String>) -> Self {
        Self { title: title.into(), ..Self::default() }
    }

    fn say(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    fn rows(mut self, rows: Vec<Row>) -> Self {
        self.sections.push(Section { rows, ..Section::default() });
        self
    }

    fn section(mut self, title: impl Into<String>, rows: Vec<Row>) -> Self {
        self.sections.push(Section { title: Some(title.into()), text: None, rows });
        self
    }

    fn told(mut self, text: impl Into<String>) -> Self {
        if let Some(section) = self.sections.last_mut() {
            section.text = Some(text.into());
        }
        self
    }

    fn submit(mut self, yes: impl Into<String>, danger: bool) -> Self {
        self.submit = Some(Submit { yes: yes.into(), danger });
        self
    }
}

/// What the store does not have: what was asked of Discord for the open
/// screens, and changes sent but not yet confirmed.
#[derive(Default)]
pub struct Held {
    pub bans: Option<Result<Vec<Ban>, String>>,
    pub invites: Option<Result<Vec<Invite>, String>>,
    pub audit: Option<Result<Value, String>>,
    /// The role being edited, as last sent.
    pub role: Option<Role>,
    /// A member's roles, as last sent.
    pub roles: Option<(Snowflake, Snowflake, Vec<Snowflake>)>,
    /// A channel's overwrite, as last sent: channel, then the overwrite.
    pub overwrite: Option<(Snowflake, Overwrite)>,
}

fn names<T>(list: &[(&str, T)]) -> Vec<String> {
    list.iter().map(|(name, _)| (*name).to_owned()).collect()
}

fn count(number: usize, what: &str) -> String {
    format!("{number} {what}{}", if number == 1 { "" } else { "s" })
}

fn member_name(state: &State, server: Snowflake, user: Snowflake) -> String {
    state.users.get(&user).map_or_else(|| user.to_string(), |known| state.display_name(Some(server), known))
}

fn face(state: &State, user: Snowflake) -> String {
    cdn::user_avatar(user, state.users.get(&user).and_then(|user| user.avatar.as_deref()), 64)
}

/// A server's channels of a kind, in the sidebar's order.
pub fn of_kind(state: &State, server: Snowflake, kind: ChannelType) -> Vec<(Snowflake, String)> {
    let mut channels: Vec<&Channel> = state
        .channels
        .values()
        .filter(|channel| channel.guild_id == Some(server) && channel.kind == kind)
        .collect();
    channels.sort_by_key(|channel| channel.sort_key());
    channels.into_iter().map(|channel| (channel.id, channel.display_name())).collect()
}

/// A channel to choose: `first` stands for none.
fn channel_choice(id: &str, title: &str, first: Option<&str>, mark: &str, from: &[(Snowflake, String)], now: Option<Snowflake>) -> Row {
    let mut choices: Vec<String> = first.map(str::to_owned).into_iter().collect();
    choices.extend(from.iter().map(|(_, name)| format!("{mark}{name}")));
    let at = now.and_then(|now| from.iter().position(|(id, _)| *id == now));
    let mut row = Row::choice(id, title, choices, at.map_or(0, |at| at + usize::from(first.is_some())));
    if first.is_none() && at.is_none() {
        row.value = Value::Null;
    }
    row
}

/// Draws a place; none when what it is about is gone.
pub fn page(state: &State, held: &Held, place: Place, query: &str) -> Option<Page> {
    let page = match place {
        Place::Server { server } => {
            let pages = rules::pages(state, server);
            let row = |(id, title, _): &(&str, &str, u64)| {
                Row::open(*title, match *id {
                    "overview" => Place::Overview { server },
                    "roles" => Place::Roles { server },
                    "members" => Place::Members { server },
                    "invites" => Place::Invites { server },
                    "emoji" => Place::Emoji { server },
                    "stickers" => Place::Stickers { server },
                    "soundboard" => Place::Soundboard { server },
                    "bans" => Place::Bans { server },
                    "audit" => Place::Audit { server },
                    "community" => Place::Community { server },
                    _ => Place::Owner { server },
                })
            };
            Page::new("Server Settings").say(state.guilds.get(&server)?.name.clone()).rows(pages.into_iter().map(row).collect())
        }
        Place::Overview { server } => overview(state, server)?,
        Place::Roles { server } => roles(state, server),
        Place::Role { server, role } => role_page(state, held, server, role)?,
        Place::Members { server } => members(state, server, query),
        Place::Invites { server } => invites(held, server),
        Place::Emoji { server } => emoji(state, server)?,
        Place::Stickers { server } => stickers(state, server)?,
        Place::Sticker { server, sticker } => {
            let now = match sticker {
                Some(id) => Some(state.guilds.get(&server)?.stickers.iter().find(|sticker| sticker.id == id)?),
                None => None,
            };
            let text = |read: fn(&kc_state::Sticker) -> &String| now.map_or("", |sticker| read(sticker).as_str());
            let mut rows = vec![
                Row::text("name", "Name", text(|sticker| &sticker.name), 30).needed(),
                Row { hint: Some("😄 or smile"), ..Row::text("tags", "Related Emoji", text(|sticker| &sticker.tags), 200).needed() },
                Row::text("description", "Description", text(|sticker| &sticker.description), 100),
            ];
            if now.is_none() {
                rows.insert(0, Row { files: Some("sticker"), ..Row::new(Kind::File, "file", "File").needed() });
            }
            let (title, yes) = if now.is_some() { ("Edit Sticker", "Save") } else { ("Upload Sticker", "Upload") };
            Page::new(title).rows(rows).submit(yes, false)
        }
        Place::Soundboard { server } => sounds(state, server)?,
        Place::Sound { server, sound } => {
            let now = match sound {
                Some(id) => Some(state.guilds.get(&server)?.soundboard_sounds.iter().find(|sound| sound.sound_id == id)?),
                None => None,
            };
            let volume = now.map_or(100.0, |sound| (sound.volume * 100.0).round());
            let mut rows = vec![
                Row::text("name", "Name", now.map_or("", |sound| &sound.name), 32).needed(),
                Row::text("emoji", "Emoji", now.and_then(|sound| sound.emoji_name.as_deref()).unwrap_or(""), 8),
                Row { value: json!(volume as u32), most: Some(100), ..Row::new(Kind::Number, "volume", "Volume (%)") },
            ];
            if now.is_none() {
                rows.insert(0, Row { files: Some("sound"), ..Row::new(Kind::File, "file", "File").needed() });
            }
            let (title, yes) = if now.is_some() { ("Edit Sound", "Save") } else { ("Upload Sound", "Upload") };
            Page::new(title).rows(rows).submit(yes, false)
        }
        Place::Bans { .. } => bans(held, query),
        Place::Audit { server } => audit(state, held, server),
        Place::Community { server } => community(state, server)?,
        Place::Owner { server } => Page::new("Transfer & Delete").say("Only the owner can do these, and they can't be undone.").rows(vec![
            Row::open("Transfer Ownership", Place::Heirs { server })
                .detail("Give this server to another member. You stay a member, without the owner's powers."),
            Row::sheet("Delete Server", Place::DeleteServer { server })
                .detail("Every channel, message, role and emoji goes, for everyone, for good.")
                .danger(),
        ]),
        Place::Heirs { server } => {
            let me = state.my_id();
            let rows: Vec<Row> = state
                .guild_member_users(server)
                .into_iter()
                .filter(|user| Some(user.id) != me && !user.bot.unwrap_or(false))
                .map(|user| (user.id, state.display_name(Some(server), &user)))
                .filter(|(_, name)| name.to_lowercase().contains(&query.to_lowercase()))
                .take(MOST_HEIRS)
                .map(|(id, name)| Row {
                    open: Some(Place::Heir { server, user: id }),
                    sheet: true,
                    ..Row::person(name, face(state, id))
                })
                .collect();
            let none = if query.is_empty() { "Search for a member" } else { "No one by that name" };
            Page { search: Some("Search members"), ..Page::new("Transfer Ownership") }.rows(or_none(rows, none))
        }
        Place::Heir { server, user } => {
            let name = member_name(state, server, user);
            let mut rows = vec![Row::switch("agree", format!("I understand the server will belong to {name}"), false).needed()];
            if needs_code(state) {
                rows.push(Row { hint: Some("The code Discord emailed you"), ..Row::text("code", "Code", "", 32).needed() });
                rows.push(Row::button("send", "Email Me the Code"));
            }
            Page::new(format!("Give the Server to {name}?"))
                .say(format!(
                    "{name} becomes the owner, with every power over it, including deleting it. You can't take this back yourself."
                ))
                .rows(rows)
                .submit("Transfer Ownership", true)
        }
        Place::DeleteServer { server } => {
            let name = state.guilds.get(&server)?.name.clone();
            Page::new(format!("Delete {name}?"))
                .say("This can't be undone. Type the server's name to confirm.")
                .rows(vec![Row { exactly: Some(name.trim().to_owned()), ..Row::text("name", name.clone(), "", 100).needed() }])
                .submit("Delete Server", true)
        }

        Place::Member { server, user } => member(state, server, user),
        Place::MemberRoles { server, user } => {
            let has = match &held.roles {
                Some((of, who, roles)) if (*of, *who) == (server, user) => roles.clone(),
                _ => state.member(server, user).map(|member| member.roles.clone()).unwrap_or_default(),
            };
            let rows = state
                .assignable_roles(server)
                .into_iter()
                .map(|role| Row { dot: Some(role.color), ..Row::switch(role.id.to_string(), role.name, has.contains(&role.id)) })
                .collect();
            Page::new(format!("Roles of {}", member_name(state, server, user)))
                .say("Only roles below your highest role can be given or removed.")
                .rows(or_none(rows, "No roles you can assign"))
        }
        Place::MoveTo { server, user } => {
            let now = state.voice_states.get(&(Some(server), user)).and_then(|voice| voice.channel_id);
            let rows = state
                .move_targets(server)
                .into_iter()
                .filter(|(channel, _)| Some(*channel) != now)
                .map(|(channel, name)| Row::button(channel.to_string(), name))
                .collect();
            Page::new(format!("Move {}", member_name(state, server, user))).rows(or_none(rows, "No other voice channel"))
        }
        Place::Timeout { server, user } => Page::new(format!("Time Out {}", member_name(state, server, user)))
            .say("Members in timeout cannot send messages, react, join voice or speak until it ends.")
            .rows(vec![Row::choice("length", "Duration", names(TIMEOUTS), 0), reason("Reason")])
            .submit("Time Out", true),
        Place::Kick { server, user } => {
            let name = member_name(state, server, user);
            Page::new(format!("Kick {name}"))
                .say(format!(
                    "Are you sure you want to kick {name} from the server? They will be able to rejoin with a new invite."
                ))
                .rows(vec![reason("Reason for Kick")])
                .submit("Kick", true)
        }
        Place::Ban { server, user } => {
            let name = member_name(state, server, user);
            Page::new(format!("Ban {name}"))
                .say(format!("Are you sure you want to ban {name}? They will be removed and cannot rejoin until unbanned."))
                .rows(vec![Row::choice("history", "Delete Message History", names(BAN_HISTORY), 0), reason("Reason for Ban")])
                .submit("Ban", true)
        }
        Place::Allowed { server, user, channel } => {
            let view = kc_app::permissions::view(state, server, user, channel)?;
            let mut page = Page::new("Permissions").say(format!("{} in {}", view.who, view.place));
            if let Some(note) = view.note {
                page = page.rows(vec![]).told(note);
            }
            for (title, rows) in view.groups {
                page = page.section(
                    title,
                    rows.into_iter().map(|row| Row { allowed: Some(row.allowed), ..Row::plain(row.name).detail(row.why) }).collect(),
                );
            }
            page
        }

        Place::NewChannel { server, category } => {
            let community = state.guilds.get(&server)?.is_community();
            let mut kinds = vec!["Text".to_owned(), "Voice".to_owned()];
            if community {
                kinds.push("Stage".to_owned());
            }
            let categories = of_kind(state, server, ChannelType::GuildCategory);
            let page = Page::new("Create Channel")
                .rows(vec![
                    Row::choice("kind", "Channel Type", kinds, 0),
                    channel_choice("category", "Category", Some("No Category"), "", &categories, category),
                    Row { hint: Some("new-channel"), ..Row::text("name", "Channel Name", "", 100).needed() },
                ])
                .submit("Create", false);
            if community { page } else { page.told("Stage channels need a Community server.") }
        }
        Place::NewCategory { .. } => Page::new("Create Category")
            .rows(vec![Row { hint: Some("New Category"), ..Row::text("name", "Category Name", "", 100).needed() }])
            .submit("Create", false),
        Place::Channel { channel } => channel_page(state, channel)?,
        Place::Overwrites { channel } => overwrites(state, held, channel)?,
        Place::AddOverwrite { channel } => {
            let known = state.channels.get(&channel)?;
            let server = known.guild_id?;
            let rows = state
                .roles_by_rank(server)
                .into_iter()
                .filter(|role| role.id != server && !known.permission_overwrites.iter().any(|own| own.id == role.id))
                .map(|role| Row { dot: Some(role.color), ..Row::open(role.name, Place::Overwrite { channel, target: role.id }) })
                .collect();
            Page::new("Add a Role").rows(or_none(rows, "Every role is listed already"))
        }
        Place::Overwrite { channel, target } => overwrite(state, held, channel, target)?,
        Place::Hidden { channel } => hidden(state, channel)?,
        Place::Order { server } => Page { order: true, ..Page::new("Channel Order") }.say("Hold a channel or category and drag it.").rows(order(state, server)),
        Place::Folder { folder } => {
            let (name, color) = state.guild_entries().into_iter().find_map(|entry| match entry {
                GuildEntry::Folder { id, name, color, .. } if id == folder => Some((name, color)),
                _ => None,
            })?;
            let color = color.filter(|color| *color != 0).unwrap_or(FOLDER_COLORS[0]);
            Page::new("Folder").rows(vec![
                Row { hint: Some("Folder name"), ..Row::text("name", "Name", name.as_deref().unwrap_or(""), 32) },
                Row { value: json!(color), colors: FOLDER_COLORS.to_vec(), ..Row::new(Kind::Color, "color", "Color") },
                Row::button("read", "Mark Folder as Read"),
                Row::button("ungroup", "Ungroup Folder"),
            ])
        }
    };
    Some(page)
}

/// An account with an email and no two-factor confirms giving a server away
/// with a code Discord emails.
pub fn needs_code(state: &State) -> bool {
    state.me.as_ref().is_some_and(|me| me.mfa_enabled != Some(true) && me.email.is_some())
}

fn reason(title: &str) -> Row {
    Row { hint: Some("Optional (audit log)"), ..Row::text("reason", title, "", 512) }
}

fn or_none(rows: Vec<Row>, none: &str) -> Vec<Row> {
    if rows.is_empty() { vec![Row { off: true, ..Row::plain(none) }] } else { rows }
}

fn loaded<T>(page: Page, what: &str, list: &Option<Result<T, String>>, rows: impl FnOnce(&T) -> Vec<Row>) -> Page {
    match list {
        None => Page { loading: true, ..page },
        Some(Ok(list)) => page.rows(rows(list)),
        Some(Err(error)) => page.rows(or_none(vec![], &format!("Could not load {what}: {error}"))),
    }
}

fn overview(state: &State, server: Snowflake) -> Option<Page> {
    let guild = state.guilds.get(&server)?;
    let voice = of_kind(state, server, ChannelType::GuildVoice);
    let text = of_kind(state, server, ChannelType::GuildText);
    let mut icon = Row {
        picture: guild.icon.as_deref().map(|hash| cdn::guild_icon(server, hash, 128)),
        face: true,
        files: Some("image"),
        ..Row::new(Kind::File, "icon", "Server Icon").detail("At least 512×512 is best. PNG, JPEG, GIF or WebP.")
    };
    if guild.icon.is_some() {
        icon.acts.push(Row::button("noIcon", "Remove Icon").danger());
    }
    let timeout = AFK_TIMEOUTS.iter().position(|(_, seconds)| Some(*seconds) == guild.afk_timeout).unwrap_or(1);
    Some(
        Page::new("Overview")
            .rows(vec![
                icon,
                Row::text("name", "Server Name", &guild.name, 100).needed(),
                Row::text("description", "Description", guild.description.as_deref().unwrap_or(""), 300),
            ])
            .section("Inactive Channel", vec![
                channel_choice("afkChannel", "Inactive Channel", Some("No Inactive Channel"), "", &voice, guild.afk_channel_id),
                Row::choice("afkTimeout", "Inactive Timeout", names(AFK_TIMEOUTS), timeout),
            ])
            .told("Members idle in voice longer than the timeout are moved here and muted.")
            .section("Messages and Notifications", vec![
                channel_choice("system", "System Messages Channel", Some("No System Messages"), "#", &text, guild.system_channel_id),
                Row::choice(
                    "notifications",
                    "Default Notifications",
                    vec!["All Messages".to_owned(), "Only @mentions".to_owned()],
                    usize::from(guild.default_message_notifications.unwrap_or(0).min(1)),
                ),
            ])
            .told("Where Discord posts welcome and boost messages, and what members who have not chosen their own notification settings get."),
    )
}

fn roles(state: &State, server: Snowflake) -> Page {
    let ranked = state.roles_by_rank(server);
    let manageable: Vec<bool> = ranked.iter().map(|role| state.can_manage_role(server, role)).collect();
    // Only between two roles below the account's own.
    let swaps = |index: usize, other: Option<usize>| {
        other.is_some_and(|other| {
            ranked.get(other).is_some_and(|role| role.id != server) && manageable[index] && manageable[other]
        })
    };
    let rows = ranked
        .iter()
        .enumerate()
        .map(|(index, role)| {
            let mut details = Vec::new();
            if role.managed {
                details.push("Managed by an integration".to_owned());
            }
            if role.id == server {
                details.push("Default permissions for everyone".to_owned());
            } else {
                let known = state
                    .members
                    .iter()
                    .filter(|((of, _), member)| *of == server && member.roles.contains(&role.id))
                    .count();
                details.push(count(known, "known member"));
            }
            if !manageable[index] {
                details.push("Above your highest role".to_owned());
            }
            let mut row = Row { dot: Some(role.color), ..Row::plain(role.name.clone()).detail(details.join(" · ")) };
            if manageable[index] {
                row.open = Some(Place::Role { server, role: role.id });
            } else {
                row.off = true;
            }
            if role.id != server {
                if swaps(index, index.checked_sub(1)) {
                    row.acts.push(Row::button(format!("up:{}", role.id), "Move Up"));
                }
                if swaps(index, Some(index + 1)) {
                    row.acts.push(Row::button(format!("down:{}", role.id), "Move Down"));
                }
            }
            row
        })
        .collect();
    Page { add: Some(Row::button("create", "Create Role")), ..Page::new("Roles") }
        .say(
            "Members get the permissions of all their roles. Roles higher in the list win where they differ; you can only edit, assign and move roles below your highest role.",
        )
        .rows(rows)
}

fn role_page(state: &State, held: &Held, server: Snowflake, id: Snowflake) -> Option<Page> {
    let known = state.role(server, id)?;
    let role = held.role.as_ref().filter(|role| role.id == id).unwrap_or(known);
    let mine = state.guild_permissions(server);
    let mut page = Page::new(role.name.clone());
    if id != server {
        page = page.section("Display", vec![
            Row::text("name", "Role Name", &role.name, 100).needed(),
            Row {
                value: json!(role.color),
                colors: ROLE_COLORS.to_vec(),
                ..Row::new(Kind::Color, "color", "Role Color").detail("Members use the color of their highest colored role.")
            },
            Row::switch("hoist", "Display Separately", role.hoist)
                .detail("Show members with this role in their own group in the member list."),
            Row::switch("mentionable", "Allow Anyone to @mention This Role", role.mentionable)
                .detail("Members without Mention Everyone can still ping it."),
        ]);
    }
    for (title, group) in GROUPS {
        page = page.section(
            *title,
            group
                .iter()
                .map(|info| Row {
                    // Discord refuses to grant what you do not have yourself.
                    off: mine & info.bit == 0,
                    ..Row::switch(format!("bit:{}", info.bit), info.name, role.permissions & info.bit != 0).detail(info.description)
                })
                .collect(),
        );
    }
    if id != server {
        page = page.rows(vec![Row::button("delete", "Delete Role").danger().ask(
            format!("Delete {}", role.name),
            "Are you sure you want to delete this role? This cannot be undone.",
            "Delete Role",
        )]);
    }
    Some(page)
}

/// The colours Discord offers for roles, none first; any other can be typed.
const ROLE_COLORS: [u32; 21] = [
    0, 0x1abc9c, 0x2ecc71, 0x3498db, 0x9b59b6, 0xe91e63, 0xf1c40f, 0xe67e22, 0xe74c3c, 0x95a5a6, 0x607d8b, 0x11806a, 0x1f8b4c,
    0x206694, 0x71368a, 0xad1457, 0xc27c0e, 0xa84300, 0x992d22, 0x979c9f, 0x546e7a,
];

fn members(state: &State, server: Snowflake, query: &str) -> Page {
    let query = query.to_lowercase();
    let ranked = state.roles_by_rank(server);
    let now = unix_millis_now();
    let mut found: Vec<(Snowflake, String, String)> = state
        .guild_member_users(server)
        .into_iter()
        .map(|user| (user.id, state.display_name(Some(server), &user), user.username))
        .filter(|(_, name, username)| {
            query.is_empty() || name.to_lowercase().contains(&query) || username.to_lowercase().contains(&query)
        })
        .collect();
    found.sort_by_key(|(_, name, _)| name.to_lowercase());
    found.truncate(MOST_MEMBERS);
    let rows = found
        .into_iter()
        .map(|(id, name, username)| {
            let member = state.member(server, id);
            let mut facts: Vec<String> = Vec::new();
            if member.is_some_and(|member| member.timed_out_at(now)) {
                facts.push("Timed out".to_owned());
            }
            let has: Vec<&str> = ranked
                .iter()
                .filter(|role| member.is_some_and(|member| member.roles.contains(&role.id)))
                .map(|role| role.name.as_str())
                .collect();
            if !has.is_empty() {
                facts.push(has.join(", "));
            }
            if facts.is_empty() {
                facts.push(username);
            }
            Row { open: Some(Place::Member { server, user: id }), sheet: true, ..Row::person(name, face(state, id)).detail(facts.join(" · ")) }
        })
        .collect();
    Page { search: Some("Search members"), ..Page::new("Members") }
        .say("Members Kubecord knows about. Search to ask Discord for more.")
        .rows(or_none(rows, "No members found"))
}

fn member(state: &State, server: Snowflake, user: Snowflake) -> Page {
    let can = state.member_actions(server, user, unix_millis_now());
    let name = member_name(state, server, user);
    let mut page = Page::new(name.clone());
    let mut voice = Vec::new();
    if can.in_voice && can.server_mute {
        voice.push(Row::switch("mute", "Server Mute", can.muted));
    }
    if can.in_voice && can.server_deafen {
        voice.push(Row::switch("deafen", "Server Deafen", can.deafened));
    }
    if can.in_voice && can.move_member {
        voice.push(Row::sheet("Move To…", Place::MoveTo { server, user }));
        voice.push(Row::button("disconnect", "Disconnect").danger());
    }
    if !voice.is_empty() {
        page = page.section("Voice", voice);
    }
    let mut rows = vec![Row::button("profile", "Profile")];
    if can.nickname {
        let nick = state.member(server, user).and_then(|member| member.nick.as_deref()).unwrap_or("");
        rows.push(Row::text("nickname", "Change Nickname", nick, 32));
    }
    if can.roles {
        rows.push(Row::open("Roles", Place::MemberRoles { server, user }));
    }
    rows.push(Row::open("Permissions", Place::Allowed { server, user, channel: None }));
    if can.timeout && can.timed_out {
        rows.push(Row::button("untimeout", "Remove Timeout"));
    } else if can.timeout {
        rows.push(Row::sheet(format!("Time Out {name}"), Place::Timeout { server, user }).danger());
    }
    if can.kick {
        rows.push(Row::sheet(format!("Kick {name}"), Place::Kick { server, user }).danger());
    }
    if can.ban {
        rows.push(Row::sheet(format!("Ban {name}"), Place::Ban { server, user }).danger());
    }
    page.rows(rows)
}

fn invites(held: &Held, server: Snowflake) -> Page {
    let page = Page { add: Some(Row::button(format!("invite:{server}"), "Create Invite")), ..Page::new("Invites") };
    let now = unix_millis_now();
    loaded(page, "invites", &held.invites, |invites| {
        let rows = invites
            .iter()
            .map(|invite| {
                let inviter = invite.inviter.as_ref().map_or("Unknown", |user| user.display_name());
                let channel = invite.channel.as_ref().and_then(|channel| channel.name.as_deref()).map(|name| format!("#{name}"));
                let uses = if invite.max_uses == 0 {
                    format!("{} uses", invite.uses)
                } else {
                    format!("{}/{} uses", invite.uses, invite.max_uses)
                };
                let facts = [Some(inviter.to_owned()), channel, Some(uses), Some(rules::expiry_text(invite.expires_at.as_deref(), now))];
                Row {
                    copy: Some(kc_app::invites::link(&invite.code)),
                    acts: vec![Row::button(format!("revoke:{}", invite.code), "Revoke").danger()],
                    ..Row::plain(invite.code.clone()).detail(facts.into_iter().flatten().collect::<Vec<_>>().join(" · "))
                }
            })
            .collect();
        or_none(rows, "No invites")
    })
}

fn emoji(state: &State, server: Snowflake) -> Option<Page> {
    let all = &state.guilds.get(&server)?.emojis;
    let mut page = Page {
        add: Some(Row { files: Some("emoji"), ..Row::new(Kind::File, "upload", "Upload Emoji") }),
        ..Page::new("Emoji")
    }
    .say("PNG, JPEG, GIF or WebP, up to 256 KB. A name is made from the file's and can be changed after.");
    for (title, animated) in [("Emoji", false), ("Animated Emoji", true)] {
        let rows: Vec<Row> = all
            .iter()
            .filter(|emoji| emoji.animated == animated)
            .map(|emoji| {
                let shown = format!(":{}:", emoji.name);
                Row {
                    picture: Some(cdn::emoji(emoji.id, emoji.animated, 64)),
                    detail: (!emoji.available).then(|| "Unavailable (the server lost the boost level for it)".to_owned()),
                    acts: vec![
                        Row::text(format!("rename:{}", emoji.id), "Rename", &emoji.name, 32).needed(),
                        Row::button(format!("delete:{}", emoji.id), "Delete").danger().ask(
                            "Delete Emoji?",
                            format!("{shown} will be gone from the server for everyone."),
                            "Delete",
                        ),
                    ],
                    ..Row::plain(shown)
                }
            })
            .collect();
        page = page.section(format!("{title} — {}", rows.len()), or_none(rows, "None yet"));
    }
    Some(page)
}

fn stickers(state: &State, server: Snowflake) -> Option<Page> {
    let rows = state
        .guilds
        .get(&server)?
        .stickers
        .iter()
        .map(|sticker| {
            let facts: Vec<&str> = [sticker.tags.as_str(), &sticker.description].into_iter().filter(|fact| !fact.is_empty()).collect();
            Row {
                picture: cdn::sticker(sticker.id, sticker.format_type),
                face: true,
                open: Some(Place::Sticker { server, sticker: Some(sticker.id) }),
                sheet: true,
                acts: vec![Row::button(format!("delete:{}", sticker.id), "Delete").danger().ask(
                    "Delete Sticker?",
                    format!("{} will be gone from the server for everyone.", sticker.name),
                    "Delete",
                )],
                ..Row::plain(sticker.name.clone()).detail(facts.join(" · "))
            }
        })
        .collect();
    Some(
        Page { add: Some(Row::sheet("Upload Sticker", Place::Sticker { server, sticker: None })), ..Page::new("Stickers") }
            .say("PNG, APNG, GIF or Lottie JSON, 320 × 320 and up to 512 KB.")
            .rows(or_none(rows, "No stickers yet")),
    )
}

fn sounds(state: &State, server: Snowflake) -> Option<Page> {
    let rows = state
        .guilds
        .get(&server)?
        .soundboard_sounds
        .iter()
        .map(|sound| {
            let title = format!("{} {}", sound.emoji_name.as_deref().unwrap_or(""), sound.name);
            Row {
                open: Some(Place::Sound { server, sound: Some(sound.sound_id) }),
                sheet: true,
                acts: vec![Row::button(format!("delete:{}", sound.sound_id), "Delete").danger().ask(
                    "Delete Sound?",
                    format!("{} will be gone from the soundboard.", sound.name),
                    "Delete",
                )],
                ..Row::plain(title.trim()).detail(format!("Volume {}%", (sound.volume * 100.0).round()))
            }
        })
        .collect();
    Some(
        Page { add: Some(Row::sheet("Upload Sound", Place::Sound { server, sound: None })), ..Page::new("Soundboard") }
            .say("MP3 or OGG, up to 512 KB and 5.2 seconds. Members with Use Soundboard can play them in voice channels.")
            .rows(or_none(rows, "No sounds yet")),
    )
}

fn bans(held: &Held, query: &str) -> Page {
    let query = query.to_lowercase();
    let page = Page { search: Some("Search bans by username or id"), ..Page::new("Bans") };
    loaded(page, "bans", &held.bans, |bans| {
        let rows = bans
            .iter()
            .filter(|ban| {
                query.is_empty()
                    || ban.user.username.to_lowercase().contains(&query)
                    || ban.user.display_name().to_lowercase().contains(&query)
                    || ban.user.id.to_string() == query
            })
            .map(|ban| {
                let name = ban.user.display_name().to_owned();
                Row {
                    acts: vec![Row::button(format!("unban:{}", ban.user.id), "Revoke Ban").ask(
                        format!("Revoke the Ban of {name}"),
                        "They will be able to join again with an invite.",
                        "Revoke Ban",
                    )],
                    ..Row::person(name, cdn::user_avatar(ban.user.id, ban.user.avatar.as_deref(), 64))
                        .detail(format!("{} · {}", ban.user.username, ban.reason.as_deref().unwrap_or("No reason given")))
                }
            })
            .collect();
        or_none(rows, if query.is_empty() { "No bans" } else { "No bans match" })
    })
}

fn audit(state: &State, held: &Held, server: Snowflake) -> Page {
    let page = Page { add: Some(Row::button("refresh", "Refresh")), ..Page::new("Audit Log") }.say("The last 50 changes.");
    loaded(page, "the audit log", &held.audit, |log| {
        let users: Vec<kc_state::User> =
            log["users"].as_array().into_iter().flatten().filter_map(|user| serde_json::from_value(user.clone()).ok()).collect();
        let user = |id: &str| users.iter().find(|user| user.id.to_string() == id);
        let name_of = |id: &str| -> Option<String> {
            if let Some(user) = user(id) {
                return Some(user.display_name().to_owned());
            }
            let id: Snowflake = id.parse().ok()?;
            if let Some(role) = state.role(server, id) {
                return Some(role.name.clone());
            }
            state.channels.get(&id).map(|channel| format!("#{}", channel.display_name()))
        };
        let rows = log["audit_log_entries"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                let by = entry["user_id"].as_str();
                let actor = by.and_then(name_of).unwrap_or_else(|| "Someone".to_owned());
                Row {
                    picture: by.and_then(user).map(|user| cdn::user_avatar(user.id, user.avatar.as_deref(), 64)),
                    face: true,
                    at: entry["id"].as_str().and_then(|id| id.parse::<Snowflake>().ok()).map(Snowflake::timestamp),
                    ..Row::plain(format!("{actor} {}", rules::describe_audit_entry(entry, &name_of)))
                }
            })
            .collect();
        or_none(rows, "Nothing has been logged yet")
    })
}

fn community(state: &State, server: Snowflake) -> Option<Page> {
    let guild = state.guilds.get(&server)?;
    let text = of_kind(state, server, ChannelType::GuildText);
    if guild.is_community() {
        return Some(
            Page::new("Community")
                .say(
                    "This is a Community server: it can have stage and announcement channels, a welcome screen, member screening and Server Insights.",
                )
                .rows(vec![
                    channel_choice("rules", "Rules Channel", None, "#", &text, guild.rules_channel_id),
                    channel_choice("updates", "Community Updates Channel", None, "#", &text, guild.public_updates_channel_id),
                    Row::button("disable", "Disable Community").danger().ask(
                        "Disable Community?",
                        "Stage and announcement channels, the welcome screen, member screening and Discovery stop working. Your channels and settings stay.",
                        "Disable Community",
                    ),
                ]),
        );
    }
    let create = Some("Create One for Me");
    Some(
        Page::new("Community")
            .say(
                "Community servers get stage and announcement channels, a welcome screen, member screening and Server Insights. Turning it on also sets the verification level to at least Low (a verified email) and scans everyone's media for explicit content, as Discord requires.",
            )
            .rows(vec![
                channel_choice("rules", "Rules Channel", create, "#", &text, None).detail("Where your rules and guidelines live"),
                channel_choice("updates", "Community Updates Channel", create, "#", &text, None)
                    .detail("Where Discord sends notices for moderators"),
                Row::switch("mentionsOnly", "Notify Members of Mentions Only", true).detail("The default for new members (recommended)"),
                Row::switch("strip", "Remove Moderation Permissions from @everyone", true)
                    .detail("Administrator, kick, ban, manage, @everyone mentions… (recommended)"),
            ])
            .submit("Enable Community", false),
    )
}

/// The bitrates to choose from, with the channel's own if it is another (a
/// boosted server's).
pub fn bitrates(now: u32) -> Vec<(String, u32)> {
    let mut choices: Vec<(String, u32)> = BITRATES.iter().map(|(name, bits)| ((*name).to_owned(), *bits)).collect();
    if !choices.iter().any(|(_, bits)| *bits == now) {
        choices.push((format!("{} kbps", now / 1000), now));
        choices.sort_by_key(|(_, bits)| *bits);
    }
    choices
}

/// What a text channel's settings are for: it has a topic, and its name is
/// lower case.
pub fn is_text(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::GuildText | ChannelType::GuildAnnouncement | ChannelType::GuildForum)
}

fn channel_page(state: &State, id: Snowflake) -> Option<Page> {
    let channel = state.channels.get(&id)?;
    let category = channel.kind.is_category();
    let text = is_text(channel.kind);
    let voice = matches!(channel.kind, ChannelType::GuildVoice | ChannelType::GuildStageVoice);
    let what = if category { "Category" } else { "Channel" };
    let mut rows = vec![Row::text("name", format!("{what} Name"), channel.name.as_deref().unwrap_or(""), 100).needed()];
    if text {
        rows.push(Row::text("topic", "Channel Topic", channel.topic.as_deref().unwrap_or(""), 1024));
    }
    if text || voice {
        let now = channel.rate_limit_per_user.unwrap_or(0);
        let at = SLOWMODES.iter().position(|(_, seconds)| *seconds == now).unwrap_or(0);
        rows.push(Row::choice("slowmode", "Slowmode", names(SLOWMODES), at).detail("How long members wait between messages"));
        rows.push(
            Row::switch("nsfw", "Age-Restricted Channel", channel.nsfw.unwrap_or(false))
                .detail("Members must confirm they are over the legal age to see it."),
        );
    }
    let mut page = Page::new(format!("Edit {}", channel.display_name())).rows(rows);
    if voice {
        let now = channel.bitrate.unwrap_or(64_000);
        let choices = bitrates(now);
        let at = choices.iter().position(|(_, bits)| *bits == now).unwrap_or(0);
        page = page
            .section("Voice", vec![
                Row::choice("bitrate", "Bitrate", choices.into_iter().map(|(name, _)| name).collect(), at),
                Row {
                    value: json!(channel.user_limit.unwrap_or(0)),
                    most: Some(99),
                    ..Row::new(Kind::Number, "limit", "User Limit").detail("0 is no limit.")
                },
            ])
            .told("Bitrates above 64 kbps only help listeners on good connections.");
    }
    let mut last = Vec::new();
    if state.can(id, permissions::MANAGE_ROLES) {
        last.push(Row::open("Permissions", Place::Overwrites { channel: id }));
    }
    last.push(delete_channel(channel));
    Some(page.rows(last))
}

fn delete_channel(channel: &Channel) -> Row {
    let category = channel.kind.is_category();
    let title = if category { "Delete Category" } else { "Delete Channel" };
    Row::button("delete", title).danger().ask(
        title,
        format!(
            "Are you sure you want to delete {}? This cannot be undone.{}",
            channel.display_name(),
            if category { " Its channels stay, without a category." } else { "" }
        ),
        title,
    )
}

fn overwrites(state: &State, held: &Held, id: Snowflake) -> Option<Page> {
    let channel = state.channels.get(&id)?;
    let server = channel.guild_id?;
    let sent = held.overwrite.as_ref().filter(|(of, _)| *of == id).map(|(_, own)| own.id);
    let own = &channel.permission_overwrites;
    let mut rows: Vec<Row> = state
        .roles_by_rank(server)
        .into_iter()
        .filter(|role| role.id == server || Some(role.id) == sent || own.iter().any(|own| own.id == role.id))
        .map(|role| {
            let target = role.id;
            let mut row = Row { dot: Some(role.color), ..Row::open(role.name, Place::Overwrite { channel: id, target }) };
            if target != server {
                row.acts.push(Row::button(format!("remove:{target}"), "Remove This Overwrite").danger());
            }
            row
        })
        .collect();
    rows.extend(own.iter().filter(|own| own.kind == Overwrite::MEMBER).map(|own| Row {
        open: Some(Place::Overwrite { channel: id, target: own.id }),
        acts: vec![Row::button(format!("remove:{}", own.id), "Remove This Overwrite").danger()],
        ..Row::person(member_name(state, server, own.id), face(state, own.id))
    }));
    Some(
        Page {
            add: Some(Row::open("Add a Role", Place::AddOverwrite { channel: id })),
            ..Page::new(format!("Permissions — {}", channel.display_name()))
        }
        .say(
            "Overwrites change what a role or member may do in this channel only. Inherit uses the server permissions; deny wins over allow for the same target.",
        )
        .rows(rows),
    )
}

/// The overwrite of `target` as last sent, else as the store has it, else
/// an empty one.
pub fn own_overwrite(state: &State, held: &Held, channel: Snowflake, target: Snowflake) -> Overwrite {
    if let Some((_, own)) = held.overwrite.as_ref().filter(|(of, own)| *of == channel && own.id == target) {
        return own.clone();
    }
    state
        .channels
        .get(&channel)
        .and_then(|channel| channel.permission_overwrites.iter().find(|own| own.id == target))
        .cloned()
        .unwrap_or(Overwrite { id: target, kind: Overwrite::ROLE, allow: 0, deny: 0 })
}

fn overwrite(state: &State, held: &Held, id: Snowflake, target: Snowflake) -> Option<Page> {
    let channel = state.channels.get(&id)?;
    let server = channel.guild_id?;
    let own = own_overwrite(state, held, id, target);
    let name = match state.role(server, target) {
        Some(role) => role.name.clone(),
        None => format!("@{}", member_name(state, server, target)),
    };
    let mine = state.permissions_in(id);
    let mut page = Page::new(name).say(format!("In {}", channel.display_name()));
    for (title, group) in GROUPS {
        let rows: Vec<Row> = group
            .iter()
            .filter(|info| info.in_channels)
            .map(|info| Row {
                value: json!(match Tri::of(own.allow, own.deny, info.bit) {
                    Tri::Deny => -1,
                    Tri::Inherit => 0,
                    Tri::Allow => 1,
                }),
                // Discord refuses to allow or deny what you lack here.
                off: mine & info.bit == 0,
                ..Row::new(Kind::Tri, format!("bit:{}", info.bit), info.name).detail(info.description)
            })
            .collect();
        if !rows.is_empty() {
            page = page.section(title.replace(" Server", ""), rows);
        }
    }
    Some(page)
}

fn hidden(state: &State, channel: Snowflake) -> Option<Page> {
    let known = kc_app::permissions::hidden(state, channel, state.my_id()?)?;
    let fact = |title: &str, value: &str| Row::plain(title).detail(value);
    let mut about = vec![fact("Type", known.kind)];
    if let Some(category) = &known.category {
        about.push(fact("Category", category));
    }
    about.push(fact("Topic", known.topic.as_deref().filter(|topic| !topic.is_empty()).unwrap_or("No topic")));
    if known.nsfw {
        about.push(fact("Age-Restricted", "Yes"));
    }
    if known.slowmode > 0 {
        about.push(fact("Slowmode", &format!("{} s between messages", known.slowmode)));
    }
    about.push(fact("Why You Can't View It", &known.why));
    let people = |list: Vec<kc_app::permissions::Viewer>| {
        let rows = list
            .into_iter()
            .map(|viewer| Row { face: viewer.color.is_none(), dot: viewer.color, picture: viewer.avatar, ..Row::plain(viewer.name) })
            .collect();
        or_none(rows, "No one named")
    };
    let title = if known.withheld { known.name.clone() } else { format!("#{}", known.name) };
    Some(
        Page::new(title)
            .say(if known.withheld {
                "You can't view this channel. Discord no longer tells apps the names or topics of channels you can't view, only that they exist, where they sit and who can see them."
            } else {
                "You can't view this channel, so its messages are not shown."
            })
            .rows(about)
            .section("Who Can View It", people(known.allowed))
            .told("Allowed by the channel's own settings. Administrators and the owner always can.")
            .section("Who Can't", people(known.denied))
            .told("Denied by the channel's own settings."),
    )
}

fn order(state: &State, server: Snowflake) -> Vec<Row> {
    let mut rows = Vec::new();
    // The categories `channel_tree` leaves out are empty.
    let mut categories = of_kind(state, server, ChannelType::GuildCategory);
    for section in state.channel_tree_with_hidden(server, true) {
        if let Some(category) = &section.category {
            // Empty ones before it.
            while let Some(at) = categories.iter().position(|(id, _)| *id == category.id) {
                rows.extend(categories.drain(..=at).map(|(id, name)| Row::new(Kind::Plain, format!("category:{id}"), name)));
            }
        }
        rows.extend(
            section
                .channels
                .iter()
                .filter(|channel| !channel.kind.is_thread())
                .map(|channel| Row::new(Kind::Plain, format!("channel:{}", channel.id), state.channel_title(channel))),
        );
    }
    rows.extend(categories.into_iter().map(|(id, name)| Row::new(Kind::Plain, format!("category:{id}"), name)));
    rows
}
