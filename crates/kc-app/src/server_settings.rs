//! Server Settings: the pages, their choices and wording, and the rules
//! for changing roles, for the desktop and the phone.

use serde_json::Value;

use kc_core::Snowflake;
use kc_state::time::iso_to_unix_millis;
use kc_state::{Role, State, permissions};

/// Inactive (AFK) timeouts Discord offers, in seconds.
pub const AFK_TIMEOUTS: &[(&str, u32)] = &[
    ("1 Minute", 60),
    ("5 Minutes", 300),
    ("15 Minutes", 900),
    ("30 Minutes", 1_800),
    ("1 Hour", 3_600),
];

/// The pages, in order, with the permission that shows each; `owner` is
/// the owner's only.
pub const PAGES: &[(&str, &str, u64)] = &[
    ("overview", "Overview", permissions::MANAGE_GUILD),
    ("roles", "Roles", permissions::MANAGE_ROLES),
    ("members", "Members", permissions::KICK_MEMBERS | permissions::BAN_MEMBERS | permissions::MODERATE_MEMBERS | permissions::MANAGE_ROLES | permissions::MANAGE_NICKNAMES),
    ("invites", "Invites", permissions::MANAGE_GUILD),
    ("emoji", "Emoji", permissions::MANAGE_GUILD_EXPRESSIONS | permissions::CREATE_GUILD_EXPRESSIONS),
    ("stickers", "Stickers", permissions::MANAGE_GUILD_EXPRESSIONS | permissions::CREATE_GUILD_EXPRESSIONS),
    ("soundboard", "Soundboard", permissions::MANAGE_GUILD_EXPRESSIONS | permissions::CREATE_GUILD_EXPRESSIONS),
    ("bans", "Bans", permissions::BAN_MEMBERS),
    ("audit", "Audit Log", permissions::VIEW_AUDIT_LOG),
    ("community", "Community", permissions::ADMINISTRATOR),
    ("owner", "Transfer & Delete", permissions::ADMINISTRATOR),
];

/// The pages the account may open.
pub fn pages(state: &State, guild: Snowflake) -> Vec<&'static (&'static str, &'static str, u64)> {
    let granted = state.guild_permissions(guild);
    let owner = state
        .guilds
        .get(&guild)
        .is_some_and(|server| server.owner_id.is_some() && server.owner_id == state.my_id());
    PAGES.iter().filter(|(id, _, needs)| granted & needs != 0 && (*id != "owner" || owner)).collect()
}

/// Whether the account sees Server Settings at all.
pub fn settings_permissions() -> u64 {
    PAGES.iter().fold(0, |all, page| all | page.2)
}

/// Positions to send to move the role at `index` of `ranked` (highest
/// first) one place up or down: the two roles swap places. Equal positions
/// (Discord allows them) are split so the order really changes.
pub fn swap_positions(
    ranked: &[Role],
    index: usize,
    up: bool,
) -> Option<Vec<(Snowflake, i32)>> {
    let other = if up { index.checked_sub(1)? } else { index + 1 };
    let (moving, neighbour) = (ranked.get(index)?, ranked.get(other)?);
    let (mut to, mut from) = (neighbour.position, moving.position);
    if to == from {
        if up {
            to += 1;
        } else {
            from += 1;
        }
    }
    Some(vec![(moving.id, to), (neighbour.id, from)])
}

/// "Expires in 3 hours", "Never expires", "Expired".
pub fn expiry_text(expires_at: Option<&str>, now_millis: u64) -> String {
    let Some(until) = expires_at.and_then(iso_to_unix_millis) else {
        return "Never expires".to_owned();
    };
    if until <= now_millis {
        return "Expired".to_owned();
    }
    let minutes = (until - now_millis) / 60_000;
    let (amount, unit) = if minutes >= 1_440 {
        (minutes / 1_440, "day")
    } else if minutes >= 60 {
        (minutes / 60, "hour")
    } else {
        (minutes.max(1), "minute")
    };
    let plural = if amount == 1 { "" } else { "s" };
    format!("Expires in {amount} {unit}{plural}")
}

/// What an audit log entry did, as a sentence after the actor's name.
/// `name_of` turns an id (user, role or channel) into a name.
pub fn describe_audit_entry(
    entry: &Value,
    name_of: &dyn Fn(&str) -> Option<String>,
) -> String {
    let target = entry["target_id"]
        .as_str()
        .map(|id| name_of(id).unwrap_or_else(|| id.to_owned()))
        .unwrap_or_default();
    let changed = |key: &str| {
        entry["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|change| change["key"] == key)
    };
    let named = |key: &str| {
        changed(key)
            .and_then(|change| {
                change["new_value"]
                    .as_str()
                    .or(change["old_value"].as_str())
            })
            .map(str::to_owned)
            .unwrap_or_else(|| target.clone())
    };
    let channel = || {
        entry
            .pointer("/options/channel_id")
            .and_then(Value::as_str)
            .map(|id| name_of(id).unwrap_or_else(|| id.to_owned()))
            .unwrap_or_default()
    };
    let text = match entry["action_type"].as_u64().unwrap_or(0) {
        1 => "updated the server".to_owned(),
        10 => format!("created channel {}", named("name")),
        11 => format!("updated channel {target}"),
        12 => format!("deleted channel {}", named("name")),
        13..=15 => format!("changed the permissions of channel {target}"),
        20 => format!("kicked {target}"),
        21 => "pruned inactive members".to_owned(),
        22 => format!("banned {target}"),
        23 => format!("unbanned {target}"),
        24 => {
            if let Some(change) = changed("communication_disabled_until") {
                if change["new_value"].is_null() {
                    format!("removed the timeout of {target}")
                } else {
                    format!("timed out {target}")
                }
            } else if changed("nick").is_some() {
                format!("changed the nickname of {target}")
            } else if changed("mute").is_some() {
                format!("changed the server mute of {target}")
            } else if changed("deaf").is_some() {
                format!("changed the server deafen of {target}")
            } else {
                format!("updated {target}")
            }
        }
        25 => {
            let roles = |key: &str| {
                changed(key)
                    .and_then(|change| change["new_value"].as_array())
                    .map(|roles| {
                        roles
                            .iter()
                            .filter_map(|role| role["name"].as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .filter(|names| !names.is_empty())
            };
            match (roles("$add"), roles("$remove")) {
                (Some(added), None) => format!("gave {target} {added}"),
                (None, Some(removed)) => format!("removed {removed} from {target}"),
                _ => format!("changed the roles of {target}"),
            }
        }
        26 => format!("moved members to {}", channel()),
        27 => "disconnected a member from voice".to_owned(),
        28 => format!("added the bot {target}"),
        30 => format!("created role {}", named("name")),
        31 => format!("updated role {target}"),
        32 => format!("deleted role {}", named("name")),
        40 => format!("created invite {}", named("code")),
        41 => format!("updated invite {}", named("code")),
        42 => format!("revoked invite {}", named("code")),
        50..=52 => "changed a webhook".to_owned(),
        60..=62 => "changed an emoji".to_owned(),
        72 => format!("deleted a message by {target} in {}", channel()),
        73 => format!("deleted messages in {target}"),
        74 => format!("pinned a message by {target}"),
        75 => format!("unpinned a message by {target}"),
        80..=82 => "changed an integration".to_owned(),
        83..=85 => "changed a stage".to_owned(),
        90..=92 => "changed a sticker".to_owned(),
        100..=102 => "changed an event".to_owned(),
        110..=112 => "changed a thread".to_owned(),
        other => format!("did something (action {other})"),
    };
    match entry["reason"].as_str().filter(|reason| !reason.is_empty()) {
        Some(reason) => format!("{text} — “{reason}”"),
        None => text,
    }
}

/// Discord's limits.
pub const EMOJI_BYTES: usize = 256 * 1024;
pub const STICKER_BYTES: usize = 512 * 1024;
pub const SOUND_BYTES: usize = 512 * 1024;

/// An emoji name Discord takes from a file name: letters, digits and
/// underscores, 2 to 32 of them.
pub fn emoji_name(file_name: &str) -> String {
    let stem = file_name.rsplit_once('.').map_or(file_name, |(stem, _)| stem);
    let mut name: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .take(32)
        .collect();
    while name.len() < 2 {
        name.push('_');
    }
    name
}

/// What Discord's Enable Community takes away from @everyone when asked.
pub const MODERATION: u64 = permissions::ADMINISTRATOR
    | permissions::KICK_MEMBERS
    | permissions::BAN_MEMBERS
    | permissions::MANAGE_CHANNELS
    | permissions::MANAGE_GUILD
    | permissions::MANAGE_ROLES
    | permissions::MANAGE_MESSAGES
    | permissions::MANAGE_WEBHOOKS
    | permissions::MANAGE_GUILD_EXPRESSIONS
    | permissions::MENTION_EVERYONE
    | permissions::MODERATE_MEMBERS;

/// How a server becomes a Community server.
#[derive(Clone, Copy, Debug)]
pub struct CommunitySetup {
    /// `None`: Discord makes a new channel.
    pub rules: Option<Snowflake>,
    pub updates: Option<Snowflake>,
    pub mentions_only: bool,
    pub strip_everyone: bool,
}

impl CommunitySetup {
    /// What a new server gets: new channels and Discord's recommendations.
    pub const RECOMMENDED: Self = Self {
        rules: None,
        updates: None,
        mentions_only: true,
        strip_everyone: true,
    };
}

/// The ways to answer we offer, in Discord's names, with what to call them.
pub const METHODS: [(&str, &str); 3] = [
    ("totp", "Authenticator Code"),
    ("backup", "Backup Code"),
    ("password", "Password"),
];

/// The methods we offer out of what Discord accepts (in our order).
pub fn mfa_methods(accepted: &[String]) -> Vec<(&'static str, &'static str)> {
    METHODS
        .iter()
        .copied()
        .filter(|(method, _)| accepted.iter().any(|accepted| accepted == method))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn role(id: u64, position: i32) -> Role {
        Role {
            id: Snowflake::new(id),
            position,
            ..Role::default()
        }
    }

    #[test]
    fn moving_a_role_swaps_it_with_its_neighbour() {
        let ranked = [role(1, 3), role(2, 2), role(3, 1)];
        assert_eq!(
            swap_positions(&ranked, 1, true),
            Some(vec![(Snowflake::new(2), 3), (Snowflake::new(1), 2)])
        );
        assert_eq!(
            swap_positions(&ranked, 1, false),
            Some(vec![(Snowflake::new(2), 1), (Snowflake::new(3), 2)])
        );
        assert_eq!(swap_positions(&ranked, 0, true), None);
        assert_eq!(swap_positions(&ranked, 2, false), None);
        // Tied positions still change the order.
        let tied = [role(1, 2), role(2, 2)];
        assert_eq!(
            swap_positions(&tied, 1, true),
            Some(vec![(Snowflake::new(2), 3), (Snowflake::new(1), 2)])
        );
    }

    #[test]
    fn invite_expiry_reads_naturally() {
        let now = iso_to_unix_millis("2026-11-19T12:00:00+00:00").unwrap();
        assert_eq!(expiry_text(None, now), "Never expires");
        assert_eq!(
            expiry_text(Some("2026-11-19T11:00:00+00:00"), now),
            "Expired"
        );
        assert_eq!(
            expiry_text(Some("2026-11-19T12:30:00+00:00"), now),
            "Expires in 30 minutes"
        );
        assert_eq!(
            expiry_text(Some("2026-11-19T13:00:00+00:00"), now),
            "Expires in 1 hour"
        );
        assert_eq!(
            expiry_text(Some("2026-11-26T12:00:00+00:00"), now),
            "Expires in 7 days"
        );
    }

    #[test]
    fn audit_entries_become_sentences() {
        let names = |id: &str| match id {
            "9" => Some("Ada".to_owned()),
            "5" => Some("#general".to_owned()),
            _ => None,
        };
        let kick = json!({"action_type": 20, "target_id": "9", "reason": "spam"});
        assert_eq!(describe_audit_entry(&kick, &names), "kicked Ada — “spam”");
        let timeout = json!({"action_type": 24, "target_id": "9", "changes": [
            {"key": "communication_disabled_until", "new_value": "2030-01-01T00:00:00+00:00"}]});
        assert_eq!(describe_audit_entry(&timeout, &names), "timed out Ada");
        let roles = json!({"action_type": 25, "target_id": "9", "changes": [
            {"key": "$add", "new_value": [{"id": "1", "name": "Mods"}]}]});
        assert_eq!(describe_audit_entry(&roles, &names), "gave Ada Mods");
        let deleted = json!({"action_type": 12, "target_id": "77", "changes": [
            {"key": "name", "old_value": "old-chat"}]});
        assert_eq!(
            describe_audit_entry(&deleted, &names),
            "deleted channel old-chat"
        );
        let message = json!({"action_type": 72, "target_id": "9", "options": {"channel_id": "5", "count": "1"}});
        assert_eq!(
            describe_audit_entry(&message, &names),
            "deleted a message by Ada in #general"
        );
        assert_eq!(
            describe_audit_entry(&json!({"action_type": 999}), &names),
            "did something (action 999)"
        );
    }

    #[test]
    fn every_page_needs_a_permission() {
        assert!(PAGES.iter().all(|page| page.2 != 0));
        assert_ne!(settings_permissions() & permissions::VIEW_AUDIT_LOG, 0);
    }

    #[test]
    fn emoji_names_come_from_file_names() {
        assert_eq!(emoji_name("party parrot.gif"), "party_parrot");
        assert_eq!(emoji_name("a.png"), "a_");
        assert_eq!(emoji_name("très-cool!.webp"), "tr_s_cool_");
        assert_eq!(emoji_name(&format!("{}.png", "x".repeat(40))).len(), 32);
    }

    #[test]
    fn only_methods_discord_accepts_are_mfa_methods() {
        let accepted = vec!["webauthn".to_owned(), "password".to_owned(), "totp".to_owned()];
        assert_eq!(mfa_methods(&accepted), vec![("totp", "Authenticator Code"), ("password", "Password")]);
        assert!(mfa_methods(&["webauthn".to_owned()]).is_empty());
    }

    #[test]
    fn moderation_permissions_are_what_enable_community_strips() {
        let everyone = permissions::VIEW_CHANNEL | permissions::SEND_MESSAGES | permissions::MENTION_EVERYONE | permissions::ADMINISTRATOR;
        assert_eq!(everyone & !MODERATION, permissions::VIEW_CHANNEL | permissions::SEND_MESSAGES);
    }
}
