//! The member list of a server's channel or a group DM.

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{ChannelType, MemberListItem, State};

/// Rows drawn before the list is cut off; the server sends 200 at a time.
pub const MAX_MEMBER_ROWS: usize = 3000;

/// A heading, or someone.
#[derive(Clone, PartialEq)]
pub enum MemberRow {
    Header(String),
    Member {
        id: Snowflake,
        name: String,
        avatar: String,
        color: Option<u32>,
        status: String,
        summary: Option<kc_state::StatusLine>,
        bot: bool,
    },
}

pub struct MemberList {
    pub rows: Vec<MemberRow>,
    /// All the server's members and those online, once Discord has said.
    pub counts: Option<(u32, u32)>,
}

/// The people of `channel` in their groups, avatars at `pixels`; none for a
/// one-to-one DM.
pub fn list(state: &State, channel: Snowflake, pixels: u32) -> Option<MemberList> {
    let channel = state.channels.get(&channel)?;
    let member = |id: Snowflake, guild: Option<Snowflake>| -> Option<MemberRow> {
        let user = state.users.get(&id)?;
        Some(MemberRow::Member {
            id,
            name: state.display_name(guild, user),
            avatar: cdn::user_avatar(id, user.avatar.as_deref(), pixels),
            color: guild.and_then(|guild| state.member_color(guild, id)),
            status: state.dot_status(id),
            summary: state.presence(id).and_then(|presence| presence.status_line()),
            bot: user.bot == Some(true),
        })
    };

    if channel.kind == ChannelType::GroupDm {
        let mut rows = vec![MemberRow::Header("MEMBERS".to_owned())];
        let mut ids: Vec<Snowflake> = channel
            .recipients
            .iter()
            .flatten()
            .map(|user| user.id)
            .collect();
        ids.extend(state.my_id());
        rows.extend(ids.into_iter().filter_map(|id| member(id, None)));
        return Some(MemberList { rows, counts: None });
    }
    let guild_id = channel.guild_id?;
    let Some(list) = state.member_list_for(guild_id, channel.id) else {
        // Nothing synced yet: show the members we happen to know.
        let mut rows = vec![MemberRow::Header("MEMBERS".to_owned())];
        rows.extend(
            state
                .guild_member_users(guild_id)
                .into_iter()
                .take(MAX_MEMBER_ROWS)
                .filter_map(|user| member(user.id, Some(guild_id))),
        );
        return Some(MemberList { rows, counts: None });
    };
    // Someone who moved may still be known at the old place too, in rows not
    // subscribed to now.
    let mut seen = std::collections::HashSet::new();
    let rows = list
        .rows()
        .take(MAX_MEMBER_ROWS)
        .filter(|item| !matches!(item, MemberListItem::Member { user_id } if !seen.insert(*user_id)))
        .filter_map(|item| match item {
            MemberListItem::Group { id, count } => {
                let count = list.group_counts.get(id).copied().unwrap_or(*count);
                let name = match id.as_str() {
                    "online" => "Online".to_owned(),
                    "offline" => "Offline".to_owned(),
                    role => role
                        .parse()
                        .ok()
                        .and_then(|role| state.role(guild_id, role))
                        .map_or_else(|| "Members".to_owned(), |role| role.name.clone()),
                };
                Some(MemberRow::Header(format!(
                    "{} — {count}",
                    name.to_uppercase()
                )))
            }
            MemberListItem::Member { user_id } => member(*user_id, Some(guild_id)),
        })
        .collect();
    Some(MemberList { rows, counts: Some((list.member_count, list.online_count)) })
}
