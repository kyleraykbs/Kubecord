//! What a member may do in a server or a channel, and why: from the roles
//! and overwrites the store has, asking Discord nothing. Also what is known
//! of a channel the account may not view.

use kc_core::Snowflake;
use kc_state::permissions::{self, Decision, Override, Reason, Source, VIEW_CHANNEL};
use kc_state::{Channel, ChannelType, Overwrite, State};

/// One permission's row.
pub struct Row {
    pub name: &'static str,
    pub description: &'static str,
    pub allowed: bool,
    pub why: String,
}

/// What the dialog shows, read from the store at once.
pub struct View {
    pub who: String,
    pub place: String,
    /// The owner or an administrator: every permission, whatever else.
    pub note: Option<String>,
    pub groups: Vec<(&'static str, Vec<Row>)>,
}

/// Reads everything the dialog shows. `None` when the server is unknown.
pub fn view(state: &State, guild_id: Snowflake, user: Snowflake, channel: Option<Snowflake>) -> Option<View> {
    let guild = state.guilds.get(&guild_id)?;
    let channel: Option<&Channel> = channel.and_then(|id| state.channels.get(&id));
    // A thread has its parent's overwrites.
    let source = channel.map(|channel| {
        if channel.kind.is_thread() {
            channel
                .parent_id
                .and_then(|parent| state.channels.get(&parent))
                .unwrap_or(channel)
        } else {
            channel
        }
    });
    let roles: Vec<Snowflake> = state
        .member(guild_id, user)
        .map(|member| member.roles.clone())
        .unwrap_or_default();
    let who = state
        .users
        .get(&user)
        .map(|person| state.display_name(Some(guild_id), person))
        .unwrap_or_else(|| user.to_string());
    let place = match channel {
        Some(channel) if channel.kind.is_category() => {
            format!("the {} category", channel.display_name())
        }
        // Discord withholds the names of channels you can't view.
        Some(channel) if channel.name_withheld() => "a hidden channel".to_owned(),
        Some(channel) => format!("#{}", channel.display_name()),
        None => guild.name.clone(),
    };
    let names = Names { state, guild_id, who: &who };
    let note = permissions::override_of(guild, user, &roles).map(|reason| match reason {
        Override::Owner => format!("{who} owns the server, so has every permission."),
        Override::Administrator(from) => format!(
            "{who} is an administrator (from {}), so has every permission, whatever the channels' overwrites say.",
            from.iter().map(|role| names.role(*role)).collect::<Vec<_>>().join(", ")
        ),
    });
    let overwrites = source.map(|source| source.permission_overwrites.as_slice());
    let mut groups = Vec::new();
    for (title, list) in permissions::GROUPS {
        let rows: Vec<Row> = list
            .iter()
            .filter(|info| channel.is_none() || info.in_channels)
            .map(|info| {
                let decision = permissions::explain(guild, overwrites, user, &roles, info.bit);
                Row {
                    name: info.name,
                    description: info.description,
                    allowed: decision.allowed,
                    why: if note.is_some() {
                        String::new()
                    } else {
                        names.why(&decision)
                    },
                }
            })
            .collect();
        if !rows.is_empty() {
            groups.push((*title, rows));
        }
    }
    // Without View Channel nothing else here can be used.
    let note = match (&note, channel) {
        (None, Some(_)) if !permissions::explain(guild, overwrites, user, &roles, permissions::VIEW_CHANNEL).allowed => {
            Some(format!("{who} can't view this channel, so none of the rest can be used here."))
        }
        // Discord has not sent their membership: only @everyone counts.
        (None, _) if state.member(guild_id, user).is_none() => Some(format!(
            "{who}'s roles here are not known yet, so this counts only what @everyone may do."
        )),
        _ => note,
    };
    Some(View { who, place, note, groups })
}

/// Why `user` has, or lacks, one permission, in words (see [`Names::why`]).
pub fn why(state: &State, guild_id: Snowflake, who: &str, decision: &Decision) -> String {
    Names { state, guild_id, who }.why(decision)
}

/// Names the roles and overwrites in the reasons.
struct Names<'a> {
    state: &'a State,
    guild_id: Snowflake,
    who: &'a str,
}

impl Names<'_> {
    fn role(&self, id: Snowflake) -> String {
        role_name(self.state, self.guild_id, id)
    }

    fn source(&self, source: Source) -> String {
        match source {
            Source::Role(id) => self.role(id),
            Source::EveryoneOverwrite => "the channel's setting for @everyone".to_owned(),
            Source::RoleOverwrite(id) => format!("the channel's setting for {}", self.role(id)),
            Source::MemberOverwrite => format!("the channel's setting for {}", self.who),
        }
    }

    /// "Granted by @Mod, @everyone", "Denied by the channel's setting for
    /// @everyone; over @Member", "No role grants it".
    fn why(&self, decision: &Decision) -> String {
        let (decisive, overruled): (Vec<&Reason>, Vec<&Reason>) =
            decision.reasons.iter().partition(|reason| reason.decisive);
        if decisive.is_empty() {
            return "No role grants it".to_owned();
        }
        let verb = if decision.allowed {
            if decisive.iter().all(|reason| matches!(reason.source, Source::Role(_))) {
                "Granted by"
            } else {
                "Allowed by"
            }
        } else {
            "Denied by"
        };
        let list = |reasons: &[&Reason]| {
            reasons
                .iter()
                .map(|reason| match reason.source {
                    // Beside a channel's settings, say which is the role.
                    Source::Role(id) if !overruled.is_empty() => format!("the {} role", self.role(id)),
                    source => self.source(source),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut text = format!("{verb} {}", list(&decisive));
        if !overruled.is_empty() {
            text.push_str(&format!("; overrides {}", list(&overruled)));
        }
        text
    }
}

/// A role's name with its `@`, `@everyone` for the server's own.
pub fn role_name(state: &State, guild_id: Snowflake, id: Snowflake) -> String {
    if id == guild_id {
        return "@everyone".to_owned();
    }
    state
        .guilds
        .get(&guild_id)
        .and_then(|guild| guild.roles.iter().find(|role| role.id == id))
        .map(|role| format!("@{}", role.name))
        .unwrap_or_else(|| "a deleted role".to_owned())
}

/// Someone, or a role, with a say in who views the channel.
pub struct Viewer {
    pub name: String,
    /// A role's colour (zero for none); `None` for a member.
    pub color: Option<u32>,
    pub avatar: Option<String>,
}

/// What the panel shows, read from the store at once.
pub struct Hidden {
    pub name: String,
    /// Discord withheld its name (and topic): it says only that it exists.
    pub withheld: bool,
    pub kind: &'static str,
    pub category: Option<String>,
    pub topic: Option<String>,
    pub nsfw: bool,
    pub slowmode: u32,
    /// Why the account cannot view it.
    pub why: String,
    pub allowed: Vec<Viewer>,
    pub denied: Vec<Viewer>,
}

pub fn hidden(state: &State, channel_id: Snowflake, me: Snowflake) -> Option<Hidden> {
    let channel = state.channels.get(&channel_id)?;
    let guild_id = channel.guild_id?;
    let guild = state.guilds.get(&guild_id)?;
    let roles: Vec<Snowflake> = state
        .member(guild_id, me)
        .map(|member| member.roles.clone())
        .unwrap_or_default();
    let decision = permissions::explain(guild, Some(&channel.permission_overwrites), me, &roles, VIEW_CHANNEL);
    let viewer = |overwrite: &Overwrite| -> Viewer {
        if overwrite.kind == Overwrite::MEMBER {
            let user = state.users.get(&overwrite.id);
            Viewer {
                name: user
                    .map(|user| state.display_name(Some(guild_id), user))
                    .unwrap_or_else(|| format!("Someone ({})", overwrite.id)),
                color: None,
                avatar: user.map(|user| kc_http::cdn::user_avatar(user.id, user.avatar.as_deref(), 56)),
            }
        } else {
            Viewer {
                name: role_name(state, guild_id, overwrite.id),
                color: Some(
                    guild
                        .roles
                        .iter()
                        .find(|role| role.id == overwrite.id)
                        .map_or(0, |role| role.color),
                ),
                avatar: None,
            }
        }
    };
    let pick = |bits: fn(&Overwrite) -> u64| -> Vec<Viewer> {
        let mut list: Vec<&Overwrite> = channel
            .permission_overwrites
            .iter()
            .filter(|overwrite| bits(overwrite) & VIEW_CHANNEL != 0)
            .collect();
        // Roles first, as Discord lists them, then members.
        list.sort_by_key(|overwrite| overwrite.kind);
        list.into_iter().map(viewer).collect()
    };
    Some(Hidden {
        name: channel.display_name(),
        withheld: channel.name_withheld(),
        kind: kind_name(channel),
        category: channel
            .parent_id
            .and_then(|parent| state.channels.get(&parent))
            .map(Channel::display_name),
        topic: channel.topic.clone(),
        nsfw: channel.nsfw.unwrap_or(false),
        slowmode: channel.rate_limit_per_user.unwrap_or(0),
        why: why(state, guild_id, "you", &decision),
        allowed: pick(|overwrite| overwrite.allow),
        denied: pick(|overwrite| overwrite.deny),
    })
}

fn kind_name(channel: &Channel) -> &'static str {
    match channel.kind {
        ChannelType::GuildText => "Text channel",
        ChannelType::GuildVoice => "Voice channel",
        ChannelType::GuildAnnouncement => "Announcement channel",
        ChannelType::GuildStageVoice => "Stage channel",
        ChannelType::GuildForum => "Forum channel",
        ChannelType::GuildMedia => "Media channel",
        ChannelType::GuildDirectory => "Directory channel",
        ChannelType::GuildCategory => "Category",
        _ => "Channel",
    }
}
