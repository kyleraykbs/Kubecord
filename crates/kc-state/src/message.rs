use kc_core::Snowflake;
use serde::{Deserialize, Serialize};

use crate::user::User;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attachment {
    pub id: Snowflake,
    pub filename: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Alt text.
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub flags: u64,
    /// A voice message's length.
    #[serde(default)]
    pub duration_secs: Option<f64>,
    /// A voice message's loudness over time: base64 of up to 256 bytes.
    #[serde(default)]
    pub waveform: Option<String>,
}

impl Attachment {
    /// A recorded voice message (with its length and waveform), not just an
    /// audio file.
    pub fn is_voice_message(&self) -> bool {
        self.duration_secs.is_some() && self.waveform.is_some()
    }

    /// A voice message's waveform, each value 0-255.
    pub fn waveform_levels(&self) -> Vec<u8> {
        use base64::Engine as _;
        self.waveform
            .as_deref()
            .and_then(|waveform| base64::engine::general_purpose::STANDARD.decode(waveform).ok())
            .unwrap_or_default()
    }

    pub fn is_spoiler(&self) -> bool {
        self.filename.starts_with("SPOILER_") || self.flags & (1 << 3) != 0
    }

    fn content_type_is(&self, prefix: &str) -> bool {
        self.content_type
            .as_deref()
            .is_some_and(|kind| kind.starts_with(prefix))
    }

    pub fn is_image(&self) -> bool {
        self.content_type_is("image/") && self.width.is_some()
    }

    /// An animated-image attachment (`image/gif`): shown as a looping GIF
    /// rather than a still.
    pub fn is_gif(&self) -> bool {
        self.content_type_is("image/gif") || self.filename.to_lowercase().ends_with(".gif")
    }

    pub fn is_video(&self) -> bool {
        self.content_type_is("video/")
    }

    pub fn is_audio(&self) -> bool {
        // Some clients upload without saying what it is.
        self.content_type_is("audio/")
            || self.content_type.is_none()
                && self.filename.rsplit_once('.').is_some_and(|(_, extension)| {
                    ["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac"].contains(&extension.to_lowercase().as_str())
                })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub inline: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EmbedMedia {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// The media type, e.g. `image/gif` (sent for image embeds).
    #[serde(default)]
    pub content_type: Option<String>,
    /// Discord's embed media flags; [`EmbedMedia::FLAG_ANIMATED`] marks an
    /// animated image.
    #[serde(default)]
    pub flags: u64,
}

impl EmbedMedia {
    /// `IS_ANIMATED`: the image is animated (a GIF, or an animated WebP).
    pub const FLAG_ANIMATED: u64 = 1 << 5;

    /// Whether this is an animated GIF, judged by its content type, the
    /// animated flag, or a `.gif` path on its original URL.
    pub fn is_animated_gif(&self) -> bool {
        let gif_path = self.url.as_deref().is_some_and(|url| {
            url.split(['?', '#'])
                .next()
                .is_some_and(|path| path.to_ascii_lowercase().ends_with(".gif"))
        });
        self.content_type.as_deref() == Some("image/gif")
            || gif_path
            || (self.flags & Self::FLAG_ANIMATED != 0
                && self.content_type.as_deref().is_none_or(|kind| kind == "image/gif"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmbedAuthor {
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub proxy_icon_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmbedFooter {
    pub text: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub proxy_icon_url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EmbedProvider {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Embed {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
    #[serde(default)]
    pub fields: Vec<EmbedField>,
    #[serde(default)]
    pub image: Option<EmbedMedia>,
    #[serde(default)]
    pub thumbnail: Option<EmbedMedia>,
    #[serde(default)]
    pub author: Option<EmbedAuthor>,
    #[serde(default)]
    pub footer: Option<EmbedFooter>,
    /// `rich`, `image`, `video`, `gifv`, `article`, `link`, `components`, ...
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub video: Option<EmbedMedia>,
    #[serde(default)]
    pub provider: Option<EmbedProvider>,
    #[serde(default)]
    pub timestamp: Option<String>,
    /// A `components` embed is made of these alone; see [`Embed::parts`].
    #[serde(default)]
    pub components: Vec<serde_json::Value>,
}

impl Embed {
    /// The components to draw. A link's preview has no app to answer, so
    /// what would ask one is left out. Pictures come through Discord, not
    /// from the site itself.
    pub fn parts(&self) -> Vec<serde_json::Value> {
        self.components.iter().filter_map(part).collect()
    }
}

fn part(component: &serde_json::Value) -> Option<serde_json::Value> {
    let through_discord = |media: &mut serde_json::Value| {
        if let Some(proxy) = media["proxy_url"].as_str().map(str::to_owned) {
            media["url"] = proxy.into();
        }
    };
    let mut part = component.clone();
    match component["type"].as_u64()? {
        // A button: only one that opens a page.
        2 if component["style"].as_u64() != Some(5) => return None,
        // Menus and text fields.
        3..=8 => return None,
        _ => {}
    }
    if let Some(inner) = component["components"].as_array() {
        let kept: Vec<_> = inner.iter().filter_map(self::part).collect();
        if kept.is_empty() && !inner.is_empty() {
            return None;
        }
        part["components"] = kept.into();
    }
    if component["accessory"].is_object() {
        part["accessory"] = self::part(&component["accessory"]).unwrap_or_default();
    }
    for media in ["media", "file"] {
        if part[media].is_object() {
            through_discord(&mut part[media]);
        }
    }
    for item in part["items"].as_array_mut().into_iter().flatten() {
        through_discord(&mut item["media"]);
    }
    Some(part)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReactionEmoji {
    #[serde(default)]
    pub id: Option<Snowflake>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub animated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reaction {
    /// Normal and super (burst) reactions together.
    pub count: u32,
    #[serde(default)]
    pub me: bool,
    pub emoji: ReactionEmoji,
    /// The count split into normal and super reactions, when Discord sent
    /// it (kept up to date by the gateway events).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_details: Option<ReactionCountDetails>,
}

impl Reaction {
    /// Only super reactions: who reacted is asked for as `type=1`.
    pub fn burst_only(&self) -> bool {
        self.count_details
            .is_some_and(|details| details.normal == 0 && details.burst > 0)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReactionCountDetails {
    #[serde(default)]
    pub burst: u32,
    #[serde(default)]
    pub normal: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MessageReference {
    #[serde(default)]
    pub message_id: Option<Snowflake>,
    #[serde(default)]
    pub channel_id: Option<Snowflake>,
    #[serde(default)]
    pub guild_id: Option<Snowflake>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub id: Snowflake,
    pub channel_id: Snowflake,
    #[serde(default)]
    pub guild_id: Option<Snowflake>,
    pub author: User,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub edited_timestamp: Option<String>,
    #[serde(default)]
    pub tts: bool,
    #[serde(default)]
    pub mention_everyone: bool,
    #[serde(default)]
    pub mentions: Vec<User>,
    #[serde(default)]
    pub mention_roles: Vec<Snowflake>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub embeds: Vec<Embed>,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(rename = "type", default)]
    pub kind: u8,
    #[serde(default)]
    pub message_reference: Option<MessageReference>,
    #[serde(default)]
    pub referenced_message: Option<Box<Message>>,
    /// The thread started from it, as a page of history tells it. The store
    /// moves it to the channels: see [`crate::State::load_history`].
    #[serde(default, skip_serializing)]
    pub thread: Option<Box<crate::Channel>>,
    #[serde(default)]
    pub sticker_items: Vec<StickerItem>,
    #[serde(default)]
    pub flags: u64,
    #[serde(default)]
    pub webhook_id: Option<Snowflake>,
    /// Echo of the nonce the client sent, used to match a pending message.
    #[serde(default)]
    pub nonce: Option<serde_json::Value>,
    /// Forwarded messages carry their content here.
    #[serde(default)]
    pub message_snapshots: Vec<MessageSnapshot>,
    /// Bot buttons, select menus and (with [`Message::FLAG_COMPONENTS_V2`])
    /// layout, as Discord sends them; the interface reads them as it draws.
    #[serde(default)]
    pub components: Vec<serde_json::Value>,
    /// The app that sent this in answer to an interaction.
    #[serde(default)]
    pub application_id: Option<Snowflake>,
    /// The command (or button) this message answers, and who used it.
    #[serde(default)]
    pub interaction_metadata: Option<MessageInteraction>,
    /// The older form of `interaction_metadata`, which names the command.
    #[serde(default)]
    pub interaction: Option<MessageInteraction>,
    /// For a call message: who joined, and when it ended.
    #[serde(default)]
    pub call: Option<MessageCall>,
    /// A poll the message carries.
    #[serde(default)]
    pub poll: Option<Poll>,
    /// The app behind an Activity invitation (`activity_instance`), as
    /// Discord embeds it in the message.
    #[serde(default)]
    pub application: Option<MessageApplication>,
    /// An Activity started from this message (an app's launch command):
    /// the official client shows it as a "Game Invitation" card.
    #[serde(default)]
    pub activity_instance: Option<ActivityInstanceRef>,
    /// Deleted on Discord, and shown from the message log.
    #[serde(skip)]
    pub deleted: bool,
    /// Earlier versions of the text, oldest first, from the message log.
    #[serde(skip)]
    pub edits: Vec<MessageEdit>,
    /// Local send progress for a message shown before Discord confirms it.
    /// Never sent by Discord; always [`SendState::Sent`] for its messages.
    #[serde(skip)]
    pub send_state: SendState,
}

/// The app a message names (`application`): enough to draw its card.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageApplication {
    pub id: Snowflake,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
}

/// The Activity instance a message started (`i-<launch>-<location>`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActivityInstanceRef {
    pub id: String,
}

/// An earlier version of a message's text, kept by the message log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageEdit {
    pub content: String,
    /// When this version was written (the message's time, or an earlier
    /// edit's).
    pub at: String,
}

/// A poll's question or one of its answers: text, an emoji, or both.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PollMedia {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub emoji: Option<ReactionEmoji>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PollAnswer {
    pub answer_id: u32,
    #[serde(default)]
    pub poll_media: PollMedia,
}

/// One answer's votes, and whether this account is among them.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PollCount {
    pub id: u32,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub me_voted: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PollResults {
    /// The poll has ended and these are the final counts.
    #[serde(default)]
    pub is_finalized: bool,
    #[serde(default)]
    pub answer_counts: Vec<PollCount>,
}

/// A poll on a message.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Poll {
    #[serde(default)]
    pub question: PollMedia,
    #[serde(default)]
    pub answers: Vec<PollAnswer>,
    /// When voting ends (ISO 8601); none for a poll that never ends.
    #[serde(default)]
    pub expiry: Option<String>,
    #[serde(default)]
    pub allow_multiselect: bool,
    #[serde(default)]
    pub layout_type: u8,
    #[serde(default)]
    pub results: Option<PollResults>,
}

impl Poll {
    /// An answer's votes.
    pub fn count(&self, answer: u32) -> u32 {
        self.results
            .as_ref()
            .and_then(|results| results.answer_counts.iter().find(|count| count.id == answer))
            .map_or(0, |count| count.count)
    }

    /// Whether this account voted for an answer.
    pub fn voted(&self, answer: u32) -> bool {
        self.results
            .as_ref()
            .and_then(|results| results.answer_counts.iter().find(|count| count.id == answer))
            .is_some_and(|count| count.me_voted)
    }

    /// Whether this account has voted at all.
    pub fn has_voted(&self) -> bool {
        self.answers.iter().any(|answer| self.voted(answer.answer_id))
    }

    /// All votes, counting each answer's (a voter of several answers counts
    /// once for each).
    pub fn total(&self) -> u32 {
        self.answers.iter().map(|answer| self.count(answer.answer_id)).sum()
    }

    pub fn is_finalized(&self) -> bool {
        self.results.as_ref().is_some_and(|results| results.is_finalized)
    }

    /// Ended: finalized, or past its expiry at `now_ms`.
    pub fn is_closed(&self, now_ms: u64) -> bool {
        self.is_finalized()
            || self
                .expiry
                .as_deref()
                .and_then(crate::time::iso_to_unix_millis)
                .is_some_and(|end| end <= now_ms)
    }

    /// A vote for `answer` added (or taken back), by this account or not.
    pub fn apply_vote(&mut self, answer: u32, added: bool, mine: bool) {
        let results = self.results.get_or_insert_with(PollResults::default);
        let index = match results.answer_counts.iter().position(|count| count.id == answer) {
            Some(index) => index,
            None => {
                results.answer_counts.push(PollCount { id: answer, ..PollCount::default() });
                results.answer_counts.len() - 1
            }
        };
        let count = &mut results.answer_counts[index];
        if mine {
            // Our own vote may already be counted (shown before Discord's
            // echo arrives).
            if count.me_voted == added {
                return;
            }
            count.me_voted = added;
        }
        count.count = if added { count.count + 1 } else { count.count.saturating_sub(1) };
    }
}

/// A DM call a message records.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MessageCall {
    #[serde(default)]
    pub participants: Vec<Snowflake>,
    /// Unset while the call is still going.
    #[serde(default)]
    pub ended_timestamp: Option<String>,
}

/// What a bot's message answers: an interaction, and who started it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MessageInteraction {
    #[serde(default)]
    pub id: Option<Snowflake>,
    /// 2 = a command, 3 = a button or menu, 5 = a submitted form.
    #[serde(rename = "type", default)]
    pub kind: u8,
    /// The command as typed, subcommands included (`"music play"`).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub user: Option<crate::User>,
}

/// Where a message the user just sent is in its journey to Discord.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SendState {
    /// Confirmed by Discord (every message it sends us).
    #[default]
    Sent,
    /// Shown optimistically; the send request is in flight.
    Sending,
    /// The send request failed; the user can retry or discard it.
    Failed,
}

/// A sticker reference on a message.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StickerItem {
    pub id: Snowflake,
    #[serde(default)]
    pub name: String,
    /// 1 PNG, 2 APNG, 3 Lottie, 4 GIF.
    #[serde(default)]
    pub format_type: u8,
}

/// The copied content of a forwarded message.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SnapshotMessage {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub embeds: Vec<Embed>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MessageSnapshot {
    #[serde(default)]
    pub message: SnapshotMessage,
}

impl Message {
    /// Reads a message as Discord sent it. One with something in it that is
    /// not as expected comes without that part: a card of a new kind must
    /// not make the message vanish.
    pub fn read(value: &serde_json::Value) -> serde_json::Result<Self> {
        let error = match Self::deserialize(value) {
            Ok(message) => return Ok(message),
            Err(error) => error,
        };
        tracing::warn!(id = %value["id"], kind = %value["type"], %error, "a message is not as expected");
        let mut readable = serde_json::json!({
            "id": value["id"],
            "channel_id": value["channel_id"],
            "type": value["type"].as_u64().unwrap_or(0).min(255),
            "author": {
                "id": value["author"]["id"],
                "username": value["author"]["username"].as_str().unwrap_or("Unknown"),
            },
        });
        let plain = Self::deserialize(&readable)?;
        for (key, part) in value.as_object().into_iter().flatten() {
            let before = readable[key].clone();
            readable[key] = part.clone();
            if Self::deserialize(&readable).is_err() {
                readable[key] = before;
                if readable[key].is_null()
                    && let Some(readable) = readable.as_object_mut()
                {
                    readable.remove(key);
                }
            }
        }
        Ok(Self::deserialize(&readable).unwrap_or(plain))
    }

    /// A message shown optimistically, before Discord confirms it. `nonce`
    /// is echoed back by the gateway, matching this to its confirmation.
    pub fn pending(
        id: Snowflake,
        channel_id: Snowflake,
        author: User,
        content: String,
        nonce: String,
    ) -> Self {
        Message {
            id,
            channel_id,
            guild_id: None,
            author,
            content,
            timestamp: crate::time::now_iso(),
            edited_timestamp: None,
            tts: false,
            mention_everyone: false,
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            attachments: Vec::new(),
            embeds: Vec::new(),
            reactions: Vec::new(),
            pinned: false,
            kind: Self::DEFAULT,
            message_reference: None,
            referenced_message: None,
            thread: None,
            sticker_items: Vec::new(),
            flags: 0,
            webhook_id: None,
            nonce: Some(serde_json::Value::String(nonce)),
            message_snapshots: Vec::new(),
            components: Vec::new(),
            application_id: None,
            interaction_metadata: None,
            interaction: None,
            call: None,
            poll: None,
            application: None,
            activity_instance: None,
            deleted: false,
            edits: Vec::new(),
            send_state: SendState::Sending,
        }
    }

    /// Someone started a thread (its id is in the message's reference), and
    /// the message a thread was started from, first in the thread.
    pub const THREAD_CREATED: u8 = 18;
    pub const THREAD_STARTER: u8 = 21;
    /// Discord message type 19 is a reply.
    pub const REPLY: u8 = 19;
    pub const CHAT_INPUT_COMMAND: u8 = 20;
    pub const CONTEXT_MENU_COMMAND: u8 = 23;
    pub const FLAG_SUPPRESS_EMBEDS: u64 = 1 << 2;
    /// Only the user who used the command sees it.
    pub const FLAG_EPHEMERAL: u64 = 1 << 6;
    /// A thread was started from it.
    pub const FLAG_HAS_THREAD: u64 = 1 << 5;
    /// The app is still working on its answer ("is thinking…").
    pub const FLAG_LOADING: u64 = 1 << 7;
    /// A voice message: one Ogg Opus attachment and no text.
    pub const FLAG_VOICE_MESSAGE: u64 = 1 << 13;
    /// Laid out with components alone (text, sections, containers...).
    pub const FLAG_COMPONENTS_V2: u64 = 1 << 15;

    /// The command this message answers (`/music play`), and who used it.
    pub fn command_used(&self) -> Option<(String, Option<&crate::User>)> {
        let interaction = self.interaction.as_ref().or(self.interaction_metadata.as_ref())?;
        let name = self
            .interaction
            .as_ref()
            .and_then(|old| old.name.clone())
            .or_else(|| interaction.name.clone())?;
        let user = self
            .interaction_metadata
            .as_ref()
            .and_then(|meta| meta.user.as_ref())
            .or(interaction.user.as_ref());
        Some((name, user))
    }
    pub const DEFAULT: u8 = 0;

    pub fn is_reply(&self) -> bool {
        self.kind == Self::REPLY || self.message_reference.is_some()
    }

    pub fn is_system(&self) -> bool {
        !matches!(
            self.kind,
            Self::DEFAULT | Self::REPLY | Self::CHAT_INPUT_COMMAND | Self::CONTEXT_MENU_COMMAND
        )
    }
}

#[cfg(test)]
mod tests {
    use super::EmbedMedia;

    /// An app's /launch answer carries the app and the instance it started
    /// (capture `03-navigation`, Putt Party).
    #[test]
    fn a_launch_answer_reads_its_app_and_instance() {
        let message: super::Message = serde_json::from_value(serde_json::json!({
            "id": "10", "channel_id": "2", "type": 20,
            "author": {"id": "945737671223947305", "username": "Putt Party", "bot": true},
            "application": {"id": "945737671223947305", "name": "Putt Party",
                "icon": "12ee915c2f75d7f2c7d551819534f158", "type": null},
            "activity_instance": {"id": "i-1577643101483311255-pc-2"}
        }))
        .unwrap();
        let app = message.application.unwrap();
        assert_eq!((app.id.get(), app.name.as_str()), (945_737_671_223_947_305, "Putt Party"));
        assert_eq!(app.icon.as_deref(), Some("12ee915c2f75d7f2c7d551819534f158"));
        assert_eq!(message.activity_instance.unwrap().id, "i-1577643101483311255-pc-2");
    }

    fn media(url: &str, content_type: Option<&str>, flags: u64) -> EmbedMedia {
        EmbedMedia {
            url: Some(url.to_owned()),
            content_type: content_type.map(str::to_owned),
            flags,
            ..EmbedMedia::default()
        }
    }

    #[test]
    fn linked_gifs_are_recognised_as_animated() {
        // By path (signed CDN query ignored), content type, or animated flag.
        assert!(media("https://cdn.discordapp.com/a/b/x.GIF?ex=1&hm=2", None, 0).is_animated_gif());
        assert!(media("https://example.com/img", Some("image/gif"), 0).is_animated_gif());
        assert!(media("https://example.com/img", None, EmbedMedia::FLAG_ANIMATED).is_animated_gif());
        // A still, or an animated WebP, is not a GIF.
        assert!(!media("https://example.com/a.png", Some("image/png"), 0).is_animated_gif());
        assert!(
            !media("https://example.com/a.webp", Some("image/webp"), EmbedMedia::FLAG_ANIMATED)
                .is_animated_gif()
        );
    }

    #[test]
    fn a_preview_made_of_components_keeps_what_works_without_an_app() {
        let embed: super::Embed = serde_json::from_value(serde_json::json!({"type": "components", "url": "https://example.org",
            "components": [{"type": 17, "accent_color": 1, "components": [
                {"type": 10, "content": "# A title"},
                {"type": 12, "items": [{"media": {"url": "https://example.org/a.gif", "proxy_url": "https://media.discordapp.net/a.gif"}}]},
                {"type": 1, "components": [{"type": 2, "style": 5, "url": "https://example.org"}, {"type": 2, "style": 1, "custom_id": "x"}]},
                {"type": 1, "components": [{"type": 3, "custom_id": "y"}]}]}]})).unwrap();
        let parts = embed.parts();
        let inside = parts[0]["components"].as_array().unwrap();
        assert_eq!(inside.len(), 3, "the row with only a menu is gone");
        assert_eq!(inside[1]["items"][0]["media"]["url"], "https://media.discordapp.net/a.gif");
        assert_eq!(inside[2]["components"].as_array().unwrap().len(), 1, "only the link button");
    }
}
