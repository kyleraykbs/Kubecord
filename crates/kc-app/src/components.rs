//! Message components (apps' buttons, menus and layouts): their types, and
//! what a menu of people, roles or channels offers.

use kc_core::Snowflake;
use kc_state::{Attachment, State};
use serde_json::Value;

/// Component types.
pub mod kind {
    pub const ACTION_ROW: u64 = 1;
    pub const BUTTON: u64 = 2;
    pub const STRING_SELECT: u64 = 3;
    pub const USER_SELECT: u64 = 5;
    pub const ROLE_SELECT: u64 = 6;
    pub const MENTIONABLE_SELECT: u64 = 7;
    pub const CHANNEL_SELECT: u64 = 8;
    pub const SECTION: u64 = 9;
    pub const TEXT_DISPLAY: u64 = 10;
    pub const THUMBNAIL: u64 = 11;
    pub const MEDIA_GALLERY: u64 = 12;
    pub const FILE: u64 = 13;
    pub const SEPARATOR: u64 = 14;
    pub const CONTAINER: u64 = 17;
}

/// Reads an unfurled media item as an attachment, to show it the way
/// attachments are shown.
pub fn media_attachment(media: &Value, name: Option<&str>) -> Option<Attachment> {
    let url = media["url"].as_str()?;
    let filename = name
        .map(str::to_owned)
        .or_else(|| url.split('?').next()?.rsplit('/').next().map(str::to_owned))
        .unwrap_or_else(|| "file".to_owned());
    serde_json::from_value(serde_json::json!({
        "id": "0",
        "filename": filename,
        "url": url,
        "proxy_url": media["proxy_url"].as_str().unwrap_or(url),
        "content_type": media["content_type"],
        "width": media["width"],
        "height": media["height"],
        "size": media["size"].as_u64().unwrap_or(0),
    }))
    .ok()
}

/// The choices of a user, role, mentionable or channel select menu here.
pub fn select_choices(
    component_type: u64,
    guild: Option<Snowflake>,
    state: &State,
) -> Vec<(String, String, String, Value, bool)> {
    let mut choices = Vec::new();
    if matches!(component_type, kind::USER_SELECT | kind::MENTIONABLE_SELECT)
        && let Some(guild) = guild
    {
        let mut users: Vec<&kc_state::User> = state
            .guild_members
            .get(&guild)
            .into_iter()
            .flatten()
            .filter_map(|id| state.users.get(id))
            .collect();
        users.sort_by_key(|user| user.username.to_lowercase());
        for user in users {
            choices.push((
                state.display_name(Some(guild), user),
                user.id.to_string(),
                user.username.clone(),
                Value::Null,
                false,
            ));
        }
    }
    if matches!(component_type, kind::ROLE_SELECT | kind::MENTIONABLE_SELECT)
        && let Some(guild) = guild.and_then(|id| state.guilds.get(&id))
    {
        for role in &guild.roles {
            choices.push((format!("@{}", role.name), role.id.to_string(), String::new(), Value::Null, false));
        }
    }
    if component_type == kind::CHANNEL_SELECT
        && let Some(guild) = guild
    {
        for section in state.channel_tree(guild) {
            for channel in section.channels {
                choices.push((
                    format!("#{}", channel.display_name()),
                    channel.id.to_string(),
                    String::new(),
                    Value::Null,
                    false,
                ));
            }
        }
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gallery_media_reads_as_an_attachment() {
        let media = serde_json::json!({
            "url": "https://cdn.discordapp.com/attachments/1/2/cat.png?ex=1",
            "proxy_url": "https://media.discordapp.net/attachments/1/2/cat.png",
            "width": 640, "height": 480, "content_type": "image/png"
        });
        let attachment = media_attachment(&media, None).unwrap();
        assert_eq!(attachment.filename, "cat.png");
        assert!(attachment.is_image());
        assert_eq!(attachment.width, Some(640));
    }
}
