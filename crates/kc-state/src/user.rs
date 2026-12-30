use std::fmt;

use kc_core::Snowflake;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: Snowflake,
    pub username: String,
    #[serde(default)]
    pub discriminator: Option<String>,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub bot: Option<bool>,
    #[serde(default)]
    pub system: Option<bool>,
    /// 0 none, 1 Nitro Classic, 2 Nitro, 3 Nitro Basic. Only sent for the
    /// current user and in profiles.
    #[serde(default)]
    pub premium_type: Option<u8>,
    /// Account details, only sent for the current user.
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub mfa_enabled: Option<bool>,
    /// The server whose tag they wear.
    #[serde(default, deserialize_with = "crate::serde_util::if_readable")]
    pub primary_guild: Option<Box<PrimaryGuild>>,
    /// The font of their name (Nitro).
    #[serde(default, deserialize_with = "crate::serde_util::if_readable")]
    pub display_name_styles: Option<NameStyle>,
}

/// The server someone shows beside their name, with its short tag.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimaryGuild {
    #[serde(default)]
    pub identity_guild_id: Option<Snowflake>,
    /// `null` once the server changed its tag, until they agree to it.
    #[serde(default)]
    pub identity_enabled: Option<bool>,
    #[serde(default)]
    pub tag: Option<String>,
    /// The hash of the picture in the tag.
    #[serde(default)]
    pub badge: Option<String>,
}

/// How someone's name is drawn. Its colours and effect are left out: in a
/// server Discord uses the role's colour in their place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameStyle {
    pub font_id: u32,
}

/// A tag to show beside a name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerTag {
    pub guild: Snowflake,
    pub tag: String,
    pub badge: Option<String>,
}

impl User {
    /// Whether the account can use custom emoji from other guilds and
    /// animated emoji.
    pub fn has_nitro(&self) -> bool {
        matches!(self.premium_type, Some(1..=3))
    }
}

impl User {
    /// The tag they wear, if they do.
    pub fn server_tag(&self) -> Option<ServerTag> {
        let worn = self.primary_guild.as_deref().filter(|worn| worn.identity_enabled == Some(true))?;
        Some(ServerTag {
            guild: worn.identity_guild_id?,
            tag: worn.tag.clone().filter(|tag| !tag.is_empty())?,
            badge: worn.badge.clone(),
        })
    }

    /// What Discord shows next to a message: the global display name when
    /// present, otherwise the unique username.
    pub fn display_name(&self) -> &str {
        self.global_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.username)
    }

    /// Avatar URL, or `None` when the user keeps the default avatar.
    pub fn avatar_url(&self, size: u32) -> Option<String> {
        let hash = self.avatar.as_deref()?;
        let ext = if hash.starts_with("a_") { "gif" } else { "png" };
        Some(format!(
            "https://cdn.discordapp.com/avatars/{}/{hash}.{ext}?size={size}",
            self.id
        ))
    }
}

impl fmt::Display for User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}
