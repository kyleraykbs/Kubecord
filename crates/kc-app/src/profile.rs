//! What a profile shows, whatever draws it: what the store knows at once
//! ([`model`]), then what Discord's profile answer adds ([`Model::apply`]).
//! In a server it has two looks, the server profile and the global one.

use serde_json::Value;

use kc_core::Snowflake;
use kc_http::{cdn, client::ProfileKind};
use kc_state::{ChannelType, Relationship, State, permissions};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Server,
    Global,
}

/// One of the two looks: the global profile, or the server's version.
#[derive(Clone, Default)]
pub struct Look {
    pub avatar: String,
    pub banner: Option<String>,
    pub color: Option<u32>,
    pub bio: String,
    pub pronouns: String,
    /// Its two colours (Nitro).
    pub theme: Option<[u32; 2]>,
    /// What is around the avatar.
    pub around: Option<kc_state::Decoration>,
    /// What plays over it and what is around it, by their number in the shop.
    pub effect: Option<Snowflake>,
    pub frame: Option<Snowflake>,
}

pub struct Model {
    pub user_id: Snowflake,
    pub guild: Option<Snowflake>,
    /// They are a member of `guild`, so it has a server profile for them.
    pub in_guild: bool,
    pub guild_name: String,
    pub guild_icon: Option<String>,
    pub username: String,
    /// The global display name: `global_name`, else the username.
    pub global_name: String,
    pub server_nick: Option<String>,
    pub friend_nick: Option<String>,
    pub status: String,
    /// The custom status, else the activity, else "Online" and the like.
    pub status_text: String,
    /// "Last seen 5 minutes ago", while they are offline.
    pub last_seen: Option<String>,
    /// The custom status's emoji, drawn ahead of `status_text`.
    pub status_emoji: Option<kc_state::StatusEmoji>,
    pub is_me: bool,
    pub bot: bool,
    pub relationship: Option<u8>,
    pub friends_since: Option<u64>,
    pub roles: Vec<(String, u32)>,
    pub created_ms: u64,
    pub joined_ms: Option<u64>,
    /// Whether we may set their nickname in this server.
    pub can_server_nick: bool,
    pub global: Look,
    pub server: Look,
    pub note: String,
    /// A bot's application, once the profile has said: how it can be added.
    pub application: Option<Value>,
    /// The kinds of client they are on now (`desktop`, `mobile`, `web`).
    pub devices: Vec<String>,
    /// Their linked accounts, once the profile has said.
    pub connections: Vec<Connection>,
    /// How their name is drawn, there and everywhere (Nitro).
    pub server_name_style: Option<kc_state::NameStyle>,
    pub name_style: Option<kc_state::NameStyle>,
    /// The server they show beside their name.
    pub tag: Option<kc_state::ServerTag>,
}

/// An account linked to their profile (`connected_accounts`).
#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub kind: String,
    pub id: String,
    pub name: String,
    pub verified: bool,
}

impl Connection {
    fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            kind: value["type"].as_str()?.to_owned(),
            id: value["id"].as_str().unwrap_or_default().to_owned(),
            name: value["name"].as_str()?.to_owned(),
            verified: value["verified"].as_bool().unwrap_or(false),
        })
    }

    /// The service's name, as Discord shows it.
    pub fn service(&self) -> String {
        match self.kind.as_str() {
            "amazon-music" => "Amazon Music".to_owned(),
            "battlenet" => "Battle.net".to_owned(),
            "letterboxd" => "Letterboxd".to_owned(),
            "samsung" => "Samsung Galaxy".to_owned(),
            "skype" => "Skype".to_owned(),
            "bluesky" => "Bluesky".to_owned(),
            "bungie" => "Bungie.net".to_owned(),
            "crunchyroll" => "Crunchyroll".to_owned(),
            "domain" => "Domain".to_owned(),
            "ebay" => "eBay".to_owned(),
            "epicgames" => "Epic Games".to_owned(),
            "facebook" => "Facebook".to_owned(),
            "github" => "GitHub".to_owned(),
            "instagram" => "Instagram".to_owned(),
            "leagueoflegends" => "League of Legends".to_owned(),
            "mastodon" => "Mastodon".to_owned(),
            "paypal" => "PayPal".to_owned(),
            "playstation" | "playstation-stg" => "PlayStation".to_owned(),
            "reddit" => "Reddit".to_owned(),
            "riotgames" => "Riot Games".to_owned(),
            "roblox" => "Roblox".to_owned(),
            "spotify" => "Spotify".to_owned(),
            "steam" => "Steam".to_owned(),
            "tiktok" => "TikTok".to_owned(),
            "twitch" => "Twitch".to_owned(),
            "twitter" => "X".to_owned(),
            "xbox" => "Xbox".to_owned(),
            "youtube" => "YouTube".to_owned(),
            other => {
                let mut name = other.to_owned();
                if let Some(first) = name.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                name
            }
        }
    }

    /// Their page on the service, where it has one Kubecord can name.
    pub fn url(&self) -> Option<String> {
        let name = &self.name;
        let id = &self.id;
        Some(match self.kind.as_str() {
            "github" => format!("https://github.com/{name}"),
            "twitch" => format!("https://www.twitch.tv/{name}"),
            "reddit" => format!("https://www.reddit.com/user/{name}"),
            "steam" => format!("https://steamcommunity.com/profiles/{id}"),
            "youtube" => format!("https://www.youtube.com/channel/{id}"),
            "spotify" => format!("https://open.spotify.com/user/{id}"),
            "twitter" => format!("https://x.com/{name}"),
            "bluesky" => format!("https://bsky.app/profile/{name}"),
            "tiktok" => format!("https://www.tiktok.com/@{name}"),
            "domain" => format!("https://{name}"),
            "mastodon" => {
                let (user, server) = name.trim_start_matches('@').split_once('@')?;
                format!("https://{server}/@{user}")
            }
            _ => return None,
        })
    }
}

impl Model {
    pub fn look(&self, view: View) -> &Look {
        match view {
            View::Server if self.has_server_profile() => &self.server,
            _ => &self.global,
        }
    }

    pub fn has_server_profile(&self) -> bool {
        self.guild.is_some() && self.in_guild
    }

    /// The name at the top of the card for `view`.
    pub fn shown_name(&self, view: View) -> String {
        let server = (view == View::Server)
            .then(|| self.server_nick.clone())
            .flatten();
        server
            .or_else(|| self.friend_nick.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.global_name.clone())
    }
}

pub struct Mutual {
    pub id: Snowflake,
    pub name: String,
    pub detail: Option<String>,
    pub icon: Option<String>,
    pub status: Option<String>,
}

/// What the store knows about a user, before the profile request. `guild`
/// is the server being looked at.
pub fn model(state: &State, guild: Option<Snowflake>, user_id: Snowflake) -> Option<Model> {
    let user = state.users.get(&user_id)?;
    let me = state.my_id();
    let member = guild.and_then(|guild| state.member(guild, user_id));
    let guild_info = guild.and_then(|guild| state.guilds.get(&guild));
    let mut roles: Vec<&kc_state::Role> = member
        .map(|member| {
            member
                .roles
                .iter()
                .filter_map(|role| state.role(guild?, *role))
                .collect()
        })
        .unwrap_or_default();
    roles.sort_by_key(|role| std::cmp::Reverse(role.position));
    let relationship = state.relationships.get(&user_id);
    let global_avatar = cdn::user_avatar(user_id, user.avatar.as_deref(), 160);
    let server_avatar = match (guild, member.and_then(|member| member.avatar.as_deref())) {
        (Some(guild), Some(hash)) => cdn::member_avatar(guild, user_id, hash, 160),
        _ => global_avatar.clone(),
    };
    let can_server_nick = match (guild_info, me) {
        (Some(guild_info), Some(me)) => {
            let my_roles = state
                .member(guild_info.id, me)
                .map(|member| member.roles.clone())
                .unwrap_or_default();
            let perms = permissions::base(guild_info, me, &my_roles);
            let top = |roles: &[Snowflake]| {
                roles
                    .iter()
                    .filter_map(|role| state.role(guild_info.id, *role))
                    .map(|role| role.position)
                    .max()
                    .unwrap_or(0)
            };
            if guild_info.owner_id == Some(me) || perms & permissions::ADMINISTRATOR != 0 {
                true
            } else if me == user_id {
                perms & (permissions::CHANGE_NICKNAME | permissions::MANAGE_NICKNAMES) != 0
            } else {
                perms & permissions::MANAGE_NICKNAMES != 0
                    && guild_info.owner_id != Some(user_id)
                    && top(&my_roles)
                        > top(member.map(|member| member.roles.as_slice()).unwrap_or(&[]))
            }
        }
        _ => false,
    };
    // Your own custom status lives in your settings; anyone else's in
    // their presence.
    let status_line = if me == Some(user_id) {
        state
            .custom_status
            .as_ref()
            .map(kc_state::CustomStatus::line)
            .filter(|line| line.emoji.is_some() || !line.text.is_empty())
    } else {
        state
            .presence(user_id)
            .and_then(|presence| presence.status_line())
    };
    Some(Model {
        user_id,
        guild,
        in_guild: member.is_some(),
        guild_name: guild_info
            .map(|guild| guild.name.clone())
            .unwrap_or_default(),
        guild_icon: guild_info.and_then(|guild| {
            guild
                .icon
                .as_deref()
                .map(|hash| cdn::guild_icon(guild.id, hash, 32))
        }),
        username: user.username.clone(),
        global_name: user.display_name().to_owned(),
        server_nick: member.and_then(|member| member.nick.clone()),
        friend_nick: relationship.and_then(|relationship| relationship.nickname.clone()),
        status: state.dot_status(user_id),
        last_seen: state.last_seen(user_id).map(|at| kc_state::last_seen_words(at, kc_state::time::unix_millis_now())),
        status_text: status_line
            .as_ref()
            .map(|line| line.text.clone())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| status_label(&state.dot_status(user_id)).to_owned()),
        status_emoji: status_line.and_then(|line| line.emoji),
        is_me: me == Some(user_id),
        bot: user.bot == Some(true),
        relationship: relationship.map(|relationship| relationship.kind),
        friends_since: relationship
            .filter(|relationship| relationship.kind == Relationship::FRIEND)
            .and_then(|relationship| relationship.since.as_deref())
            .and_then(kc_state::time::iso_to_unix_millis),
        roles: roles
            .into_iter()
            .map(|role| (role.name.clone(), role.color))
            .collect(),
        created_ms: user_id.timestamp(),
        joined_ms: member
            .and_then(|member| member.joined_at.as_deref())
            .and_then(kc_state::time::iso_to_unix_millis),
        can_server_nick,
        global: Look {
            avatar: global_avatar,
            around: state.decoration(None, user),
            ..Look::default()
        },
        server: Look {
            avatar: server_avatar,
            around: state.decoration(guild, user),
            ..Look::default()
        },
        note: String::new(),
        application: None,
        devices: state.devices_of(user_id),
        connections: Vec::new(),
        server_name_style: state.name_style(guild, user).cloned(),
        name_style: state.name_style(None, user).cloned(),
        tag: user.server_tag(),
    })
}

/// The custom status and activities, as (heading, details) pairs.
pub fn activities(state: &State, user_id: Snowflake) -> Vec<(String, String)> {
    let Some(presence) = state.presence(user_id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(custom) = presence.custom_status() {
        out.push(("Custom Status".to_owned(), custom));
    }
    for activity in &presence.activities {
        let kind = activity["type"].as_u64().unwrap_or(0);
        if kind == 4 {
            continue;
        }
        let Some(name) = activity["name"].as_str() else {
            continue;
        };
        let verb = match kind {
            1 => "Streaming",
            2 => "Listening to",
            3 => "Watching",
            5 => "Competing in",
            _ => "Playing",
        };
        let details = [activity["details"].as_str(), activity["state"].as_str()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n");
        out.push((format!("{verb} {name}"), details));
    }
    out
}

impl Model {
    /// How the web client asks for this profile from where it was opened;
    /// `user_bar` is the account's own from the user bar.
    pub fn kind(&self, user_bar: bool) -> ProfileKind {
        match (self.is_me, user_bar) {
            (true, true) => ProfileKind::AccountPopout,
            (true, false) => ProfileKind::SelfPopout { guild: self.guild },
            (false, _) => ProfileKind::Popout { guild: self.guild, bot: self.bot },
        }
    }

    /// Takes banners, colours, bios, pronouns and the note from the profile
    /// response.
    pub fn apply(&mut self, data: &Value) {
        let user_id = self.user_id;
        let global = Look {
            avatar: self.global.avatar.clone(),
            banner: text_at(data, "/user_profile/banner")
                .or_else(|| text_at(data, "/user/banner"))
                .map(|hash| cdn::user_banner(user_id, hash, 600)),
            color: color_at(data, "/user_profile")
                .or_else(|| number_at(data, "/user/accent_color")),
            bio: text_at(data, "/user_profile/bio")
                .or_else(|| text_at(data, "/user/bio"))
                .unwrap_or("")
                .to_owned(),
            pronouns: text_at(data, "/user_profile/pronouns")
                .unwrap_or("")
                .to_owned(),
            theme: theme_at(data, "/user_profile"),
            around: worn_at(data, "/user").or(self.global.around),
            effect: collected(data, "/user_profile", EFFECT),
            frame: collected(data, "/user_profile", FRAME),
        };
        if let Some(guild) = self.guild {
            self.server = Look {
                avatar: text_at(data, "/guild_member/avatar")
                    .map(|hash| cdn::member_avatar(guild, user_id, hash, 160))
                    .unwrap_or_else(|| self.server.avatar.clone()),
                banner: text_at(data, "/guild_member_profile/banner")
                    .or_else(|| text_at(data, "/guild_member/banner"))
                    .map(|hash| cdn::member_banner(guild, user_id, hash, 600))
                    .or_else(|| global.banner.clone()),
                color: color_at(data, "/guild_member_profile").or(global.color),
                bio: text_at(data, "/guild_member_profile/bio")
                    .map(str::to_owned)
                    .unwrap_or_else(|| global.bio.clone()),
                pronouns: text_at(data, "/guild_member_profile/pronouns")
                    .map(str::to_owned)
                    .unwrap_or_else(|| global.pronouns.clone()),
                theme: theme_at(data, "/guild_member_profile").or(global.theme),
                around: worn_at(data, "/guild_member").or(global.around),
                effect: collected(data, "/guild_member_profile", EFFECT).or(global.effect),
                frame: collected(data, "/guild_member_profile", FRAME).or(global.frame),
            };
            if data
                .get("guild_member")
                .is_some_and(|member| !member.is_null())
            {
                self.in_guild = true;
            }
            if let Some(nick) = text_at(data, "/guild_member/nick") {
                self.server_nick = Some(nick.to_owned());
            }
            if let Some(joined) = text_at(data, "/guild_member/joined_at")
                .and_then(kc_state::time::iso_to_unix_millis)
            {
                self.joined_ms = Some(joined);
            }
        } else {
            self.server = global.clone();
        }
        self.global = global;
        if self.bot {
            self.application = data.get("application").filter(|application| !application.is_null()).cloned();
        }
        self.connections = data["connected_accounts"]
            .as_array()
            .map(|accounts| accounts.iter().filter_map(Connection::from_value).collect())
            .unwrap_or_default();
        if let Some(note) = text_at(data, "/notes/note").or_else(|| text_at(data, "/note/note"))
        {
            self.note = note.to_owned();
        }
    }
}

/// The friends and servers in common, from the profile response.
pub fn mutuals(state: &State, data: &Value) -> (Vec<Mutual>, Vec<Mutual>) {
    let friends = data["mutual_friends"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|user| {
                    let id = user["id"].as_str()?.parse::<Snowflake>().ok()?;
                    let name = user["global_name"]
                        .as_str()
                        .filter(|name| !name.is_empty())
                        .or_else(|| user["username"].as_str())?
                        .to_owned();
                    Some(Mutual {
                        id,
                        name,
                        detail: state.presence(id).and_then(|presence| presence.summary()),
                        icon: Some(cdn::user_avatar(id, user["avatar"].as_str(), 80)),
                        status: Some(state.dot_status(id)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let servers = data["mutual_guilds"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|entry| {
                    let id = entry["id"].as_str()?.parse::<Snowflake>().ok()?;
                    let guild = state.guilds.get(&id)?;
                    Some(Mutual {
                        id,
                        name: guild.name.clone(),
                        detail: entry["nick"]
                            .as_str()
                            .map(|nick| format!("Nickname: {nick}")),
                        icon: guild.icon.as_deref().map(|hash| cdn::guild_icon(id, hash, 80)),
                        status: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (friends, servers)
}

/// The group DMs in the store that `user` is in, most recent first.
pub fn mutual_groups(state: &State, user: Snowflake) -> Vec<Mutual> {
    state
        .dm_channels()
        .into_iter()
        .filter(|channel| channel.kind == ChannelType::GroupDm)
        .filter(|channel| {
            channel.recipients.as_ref().is_some_and(|people| people.iter().any(|person| person.id == user))
        })
        .map(|channel| {
            // The recipients leave out the account itself.
            let members = channel.recipients.as_ref().map_or(0, Vec::len) + 1;
            Mutual {
                id: channel.id,
                name: state.channel_title(channel),
                detail: Some(format!("{members} Members")),
                icon: channel.icon.as_deref().map(|hash| cdn::channel_icon(channel.id, hash, 80)),
                status: None,
            }
        })
        .collect()
}

/// A status in words.
pub fn status_label(status: &str) -> &'static str {
    match status {
        "online" => "Online",
        "online-mobile" => "Online on Mobile",
        "idle" => "Idle",
        "dnd" => "Do Not Disturb",
        "invisible" => "Invisible",
        _ => "Offline",
    }
}

fn text_at<'a>(data: &'a Value, pointer: &str) -> Option<&'a str> {
    data.pointer(pointer)?
        .as_str()
        .filter(|text| !text.is_empty())
}

fn number_at(data: &Value, pointer: &str) -> Option<u32> {
    data.pointer(pointer)?
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
}

/// A profile's banner colour: the first theme colour, else the accent.
fn color_at(data: &Value, profile: &str) -> Option<u32> {
    number_at(data, &format!("{profile}/theme_colors/0"))
        .or_else(|| number_at(data, &format!("{profile}/accent_color")))
}

/// A colour's red, green and blue, each 0 to 1.
pub fn rgb(color: u32) -> (f64, f64, f64) {
    (
        f64::from((color >> 16) & 0xff) / 255.0,
        f64::from((color >> 8) & 0xff) / 255.0,
        f64::from(color & 0xff) / 255.0,
    )
}

/// Both colours of a profile's theme.
fn theme_at(data: &Value, profile: &str) -> Option<[u32; 2]> {
    let color = |n: u32| number_at(data, &format!("{profile}/theme_colors/{n}"));
    Some([color(0)?, color(1)?])
}

/// What is around the avatar of a user or a member.
fn worn_at(data: &Value, whose: &str) -> Option<kc_state::Decoration> {
    let sku_id = text_at(data, &format!("{whose}/avatar_decoration_data/sku_id"))?.parse().ok()?;
    Some(kc_state::Decoration { sku_id })
}

/// The kinds of things from the shop on a profile.
const EFFECT: u64 = 1;
const FRAME: u64 = 3;

fn collected(data: &Value, profile: &str, kind: u64) -> Option<Snowflake> {
    let all = data.pointer(&format!("{profile}/collectibles"))?.as_array()?;
    all.iter().find(|one| one["type"].as_u64() == Some(kind))?["sku_id"].as_str()?.parse().ok()
}

/// A muted colour picked from the user id, for profiles without a banner
/// or colour of their own.
pub fn fallback_color(user_id: Snowflake) -> u32 {
    const PALETTE: [u32; 6] = [0x3b4a6b, 0x4a3b6b, 0x3b6b5a, 0x6b4a3b, 0x5a3b4a, 0x3b5a6b];
    PALETTE[(user_id.0 % PALETTE.len() as u64) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn server_profile_falls_back_to_the_global_one() {
        let data = json!({
            "user": { "banner": "abc", "accent_color": 0x112233 },
            "user_profile": { "bio": "global bio", "pronouns": "she/her", "theme_colors": [0x445566, 1] },
            "guild_member_profile": { "bio": "", "pronouns": "they/them" },
            "guild_member": { "nick": "Nick" }
        });
        assert_eq!(text_at(&data, "/guild_member_profile/bio"), None);
        assert_eq!(text_at(&data, "/user_profile/bio"), Some("global bio"));
        let github = Connection::from_value(&json!({"type": "github", "id": "1", "name": "octo", "verified": true})).unwrap();
        assert_eq!((github.service(), github.url().as_deref()), ("GitHub".to_owned(), Some("https://github.com/octo")));
        let mastodon = Connection::from_value(&json!({"type": "mastodon", "id": "2", "name": "@kyle@example.social"})).unwrap();
        assert_eq!(mastodon.url().as_deref(), Some("https://example.social/@kyle"));
        let unknown = Connection::from_value(&json!({"type": "newthing", "id": "3", "name": "x"})).unwrap();
        assert_eq!((unknown.service(), unknown.url()), ("Newthing".to_owned(), None));
        assert_eq!(color_at(&data, "/user_profile"), Some(0x445566));
        assert_eq!(color_at(&data, "/guild_member_profile"), None);
        assert_eq!(number_at(&data, "/user/accent_color"), Some(0x112233));
        assert_eq!(rgb(0xff8000), (1.0, 128.0 / 255.0, 0.0));
    }
}
