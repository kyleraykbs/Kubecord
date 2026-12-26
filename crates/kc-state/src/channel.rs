use kc_core::Snowflake;
use serde::{Deserialize, Serialize};

use crate::user::User;

/// Channel types, including the ones Discord adds without warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelType {
    GuildText,
    Dm,
    GuildVoice,
    GroupDm,
    GuildCategory,
    GuildAnnouncement,
    AnnouncementThread,
    PublicThread,
    PrivateThread,
    GuildStageVoice,
    GuildDirectory,
    GuildForum,
    GuildMedia,
    /// What a server's new "space" is kept in: an entry of its own above the
    /// channels in Discord's client, not one of them, without messages.
    GuildSpace,
    /// An app's own channel, with messages like any other.
    GuildApp,
    Unknown(u8),
}

impl ChannelType {
    pub fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::GuildText,
            1 => Self::Dm,
            2 => Self::GuildVoice,
            3 => Self::GroupDm,
            4 => Self::GuildCategory,
            5 => Self::GuildAnnouncement,
            10 => Self::AnnouncementThread,
            11 => Self::PublicThread,
            12 => Self::PrivateThread,
            13 => Self::GuildStageVoice,
            14 => Self::GuildDirectory,
            15 => Self::GuildForum,
            16 => Self::GuildMedia,
            20 => Self::GuildSpace,
            21 => Self::GuildApp,
            other => Self::Unknown(other),
        }
    }

    pub const fn as_u8(self) -> u8 {
        match self {
            Self::GuildText => 0,
            Self::Dm => 1,
            Self::GuildVoice => 2,
            Self::GroupDm => 3,
            Self::GuildCategory => 4,
            Self::GuildAnnouncement => 5,
            Self::AnnouncementThread => 10,
            Self::PublicThread => 11,
            Self::PrivateThread => 12,
            Self::GuildStageVoice => 13,
            Self::GuildDirectory => 14,
            Self::GuildForum => 15,
            Self::GuildMedia => 16,
            Self::GuildSpace => 20,
            Self::GuildApp => 21,
            Self::Unknown(value) => value,
        }
    }

    /// Channels that can carry a text history.
    pub const fn is_text(self) -> bool {
        matches!(
            self,
            Self::GuildText
                | Self::Dm
                | Self::GroupDm
                | Self::GuildAnnouncement
                | Self::AnnouncementThread
                | Self::PublicThread
                | Self::PrivateThread
                | Self::GuildForum
                | Self::GuildMedia
                | Self::GuildApp
        )
    }

    /// Channels messages are written in: not a forum (its posts are threads),
    /// nor what is no channel to talk in at all.
    pub const fn holds_messages(self) -> bool {
        (self.is_text() || self.is_voice()) && !matches!(self, Self::GuildForum | Self::GuildMedia)
    }

    /// Whether it belongs in a server's channel list: not a space or a
    /// directory (Discord's client shows those elsewhere), nor a kind that
    /// is not known, which nothing here could open.
    pub const fn is_listed(self) -> bool {
        self.is_text() || self.is_voice() || self.is_category()
    }

    /// Channels that can be joined for voice/video.
    pub const fn is_voice(self) -> bool {
        matches!(
            self,
            Self::GuildVoice | Self::Dm | Self::GroupDm | Self::GuildStageVoice
        )
    }

    pub const fn is_thread(self) -> bool {
        matches!(
            self,
            Self::AnnouncementThread | Self::PublicThread | Self::PrivateThread
        )
    }

    /// Channels made of posts, each a thread.
    pub const fn is_forum(self) -> bool {
        matches!(self, Self::GuildForum | Self::GuildMedia)
    }

    pub const fn is_category(self) -> bool {
        matches!(self, Self::GuildCategory)
    }
}

impl Serialize for ChannelType {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.as_u8())
    }
}

impl<'de> Deserialize<'de> for ChannelType {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        u8::deserialize(deserializer).map(Self::from_u8)
    }
}

/// One permission overwrite of a guild channel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overwrite {
    pub id: Snowflake,
    /// 0 for a role, 1 for a member.
    #[serde(rename = "type", default)]
    pub kind: u8,
    #[serde(default, deserialize_with = "crate::serde_util::u64_string")]
    pub allow: u64,
    #[serde(default, deserialize_with = "crate::serde_util::u64_string")]
    pub deny: u64,
}

impl Overwrite {
    pub const ROLE: u8 = 0;
    pub const MEMBER: u8 = 1;
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ThreadMetadata {
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub locked: bool,
    /// Minutes without messages until it closes by itself.
    #[serde(default)]
    pub auto_archive_duration: Option<u32>,
    /// When it was last closed or opened (ISO 8601).
    #[serde(default)]
    pub archive_timestamp: Option<String>,
}

/// A tag of a forum, put on its posts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForumTag {
    pub id: Snowflake,
    #[serde(default)]
    pub name: String,
    /// Only those with Manage Threads may put it on a post.
    #[serde(default)]
    pub moderated: bool,
    #[serde(default)]
    pub emoji_id: Option<Snowflake>,
    #[serde(default)]
    pub emoji_name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Channel {
    pub id: Snowflake,
    #[serde(rename = "type")]
    pub kind: ChannelType,
    #[serde(default)]
    pub guild_id: Option<Snowflake>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub position: Option<i32>,
    #[serde(default)]
    pub parent_id: Option<Snowflake>,
    #[serde(default)]
    pub recipients: Option<Vec<User>>,
    #[serde(default)]
    pub last_message_id: Option<Snowflake>,
    #[serde(default)]
    pub nsfw: Option<bool>,
    /// DMs under the `DEDUPE_USER_OBJECTS` capability list recipient ids
    /// here; the reducer resolves them into `recipients`.
    #[serde(default)]
    pub recipient_ids: Option<Vec<Snowflake>>,
    #[serde(default, deserialize_with = "crate::serde_util::null_default")]
    pub permission_overwrites: Vec<Overwrite>,
    /// Group DM icon hash.
    #[serde(default)]
    pub icon: Option<String>,
    /// A DM from someone you haven't accepted yet.
    #[serde(default)]
    pub is_message_request: Option<bool>,
    #[serde(default)]
    pub is_message_request_timestamp: Option<String>,
    /// A message request Discord thinks is spam.
    #[serde(default)]
    pub is_spam: Option<bool>,
    /// Group DM owner, or the creator of a thread.
    #[serde(default)]
    pub owner_id: Option<Snowflake>,
    /// Slowmode, in seconds.
    #[serde(default)]
    pub rate_limit_per_user: Option<u32>,
    #[serde(default)]
    pub thread_metadata: Option<ThreadMetadata>,
    /// Voice channels: bits per second.
    #[serde(default)]
    pub bitrate: Option<u32>,
    /// Voice channels: most people at once; 0 is no limit.
    #[serde(default)]
    pub user_limit: Option<u32>,
    /// See [`Channel::RESOURCE`].
    #[serde(default, deserialize_with = "crate::serde_util::null_default")]
    pub flags: u64,
    /// Forums: the tags its posts can have.
    #[serde(default, deserialize_with = "crate::serde_util::null_default")]
    pub available_tags: Vec<ForumTag>,
    /// Posts: the tags put on it.
    #[serde(default, deserialize_with = "crate::serde_util::null_default")]
    pub applied_tags: Vec<Snowflake>,
    /// Forums: 0 newest activity first, 1 newest post first.
    #[serde(default)]
    pub default_sort_order: Option<u8>,
    /// Forums: `match_some` or `match_all` of the tags filtered by.
    #[serde(default)]
    pub default_tag_setting: Option<String>,
    /// Channels with threads: minutes until a new one closes by itself.
    #[serde(default)]
    pub default_auto_archive_duration: Option<u32>,
    /// Forums: what a new post's text starts with.
    #[serde(default)]
    pub template: Option<String>,
    /// Threads: messages in it, the first one of a thread aside.
    #[serde(default)]
    pub message_count: Option<u32>,
    /// Threads: about how many people are in it (Discord stops at 50).
    #[serde(default)]
    pub member_count: Option<u32>,
    /// Present on a thread the current user has joined.
    #[serde(default, skip_serializing)]
    pub member: Option<serde_json::Value>,
}

impl Channel {
    /// In [`Channel::flags`]: one of the pages of the server's guide.
    pub const RESOURCE: u64 = 1 << 7;
    /// In [`Channel::flags`]: a post kept at the top of its forum.
    pub const PINNED: u64 = 1 << 1;
    /// In [`Channel::flags`]: a forum whose posts need a tag.
    pub const REQUIRE_TAG: u64 = 1 << 4;

    pub fn is_archived(&self) -> bool {
        self.thread_metadata.as_ref().is_some_and(|metadata| metadata.archived)
    }

    pub fn is_locked(&self) -> bool {
        self.thread_metadata.as_ref().is_some_and(|metadata| metadata.locked)
    }

    /// How long a new thread here stays open without messages, in minutes:
    /// the channel's own, or the web client's three days.
    pub fn new_thread_duration(&self) -> u32 {
        self.default_auto_archive_duration.unwrap_or(4320)
    }

    /// Discord no longer tells user accounts the names of channels they
    /// cannot view: they come with this name instead.
    pub const WITHHELD_NAME: &'static str = "___hidden___";

    /// Whether Discord withheld this channel's name (one the account cannot
    /// view).
    pub fn name_withheld(&self) -> bool {
        self.name.as_deref() == Some(Self::WITHHELD_NAME)
    }

    pub fn display_name(&self) -> String {
        match (&self.name, &self.recipients) {
            (Some(_), _) if self.name_withheld() => "Hidden Channel".to_owned(),
            (Some(name), _) => name.clone(),
            (None, Some(recipients)) if recipients.len() == 1 => {
                recipients[0].display_name().to_owned()
            }
            (None, Some(recipients)) => recipients
                .iter()
                .map(User::display_name)
                .collect::<Vec<_>>()
                .join(", "),
            (None, None) => self.id.to_string(),
        }
    }

    /// A pending message request (spam or not).
    pub fn is_request(&self) -> bool {
        self.is_private() && self.is_message_request == Some(true)
    }

    pub fn is_private(&self) -> bool {
        matches!(self.kind, ChannelType::Dm | ChannelType::GroupDm)
    }

    /// The other party of a one-to-one DM.
    pub fn dm_recipient(&self) -> Option<&User> {
        match (self.kind, self.recipients.as_deref()) {
            (ChannelType::Dm, Some([user])) => Some(user),
            _ => None,
        }
    }

    /// Sort key: categories and channels interleave by Discord's `position`.
    pub fn sort_key(&self) -> (i32, u64) {
        (self.position.unwrap_or(0), self.id.get())
    }
}

#[cfg(test)]
mod withheld_tests {
    use super::*;

    /// Discord sends channels the account cannot view named "___hidden___".
    #[test]
    fn a_withheld_name_shows_as_hidden_channel() {
        let hidden: Channel = serde_json::from_value(serde_json::json!({
            "id": "1", "type": 0, "guild_id": "5", "name": "___hidden___"
        }))
        .unwrap();
        assert!(hidden.name_withheld());
        assert_eq!(hidden.display_name(), "Hidden Channel");
        let open: Channel = serde_json::from_value(serde_json::json!({
            "id": "2", "type": 0, "guild_id": "5", "name": "general"
        }))
        .unwrap();
        assert!(!open.name_withheld());
        assert_eq!(open.display_name(), "general");
    }
}
