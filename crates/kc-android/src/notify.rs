//! What the phone's notifications say. Whether a message notifies is
//! [`kc_state::notify::decide`]'s to say, as on the desktop: nothing here
//! asks whether another device is in use, so the phone always hears of it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use kc_app::rich;
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::notify::{NotifyPrefs, NotifyReason, decide};
use kc_state::{Channel, Message, State};
use serde::Serialize;

use crate::view::Names;

/// Avatars and icons, in pixels.
const PICTURE: u32 = 128;
/// The longest text shown.
const TEXT_CHARS: usize = 500;

/// A conversation, as its notification names it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub channel: String,
    /// `dm`, `mention` or `server`.
    pub kind: &'static str,
    /// The person, the group's name, or `#channel, server`.
    pub title: String,
    /// More than one person can write here.
    pub group: bool,
    pub picture: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sender {
    pub id: String,
    pub name: String,
    pub avatar: String,
}

/// What Kotlin is told, by `type`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Notice {
    Message {
        #[serde(flatten)]
        place: Place,
        message: String,
        sender: Sender,
        text: String,
        millis: i64,
    },
    /// Messages that arrived while there was no connection: how many, but
    /// not what they say.
    Missed {
        #[serde(flatten)]
        place: Place,
        text: String,
        millis: i64,
    },
    /// Read up to this message, here or on another device.
    Read { channel: String, up_to: String },
    Deleted { channel: String, message: String },
    /// A reply that did not go out.
    Unsent { channel: String, text: String },
}

fn place(state: &State, channel: &Channel, mention: bool) -> Place {
    let guild = channel.guild_id.and_then(|id| state.guilds.get(&id));
    let title = state.channel_title(channel);
    let person = channel.dm_recipient();
    let (kind, title, picture) = match channel.guild_id {
        None => (
            "dm",
            title,
            match person {
                Some(user) => Some(cdn::user_avatar(user.id, user.avatar.as_deref(), PICTURE)),
                None => channel.icon.as_deref().map(|hash| cdn::channel_icon(channel.id, hash, PICTURE)),
            },
        ),
        Some(id) => (
            if mention { "mention" } else { "server" },
            match guild {
                Some(guild) => format!("#{title}, {}", guild.name),
                None => format!("#{title}"),
            },
            guild.and_then(|guild| guild.icon.as_deref()).map(|hash| cdn::guild_icon(id, hash, PICTURE)),
        ),
    };
    Place {
        channel: channel.id.to_string(),
        kind,
        title,
        group: person.is_none(),
        picture,
    }
}

/// The notification for a message that just arrived, if it should notify.
/// `viewing`: its chat is on this phone's screen.
pub fn message(state: &State, channel: Snowflake, id: Snowflake, viewing: bool) -> Option<Notice> {
    let message = state.messages.get(&channel)?.get(id)?;
    let channel = state.channels.get(&channel)?;
    // Message requests wait quietly.
    if channel.is_request() {
        return None;
    }
    let reason = decide(&state.message_facts(message, viewing), &NotifyPrefs::default())?;
    Some(Notice::Message {
        place: place(state, channel, reason.is_mention()),
        message: id.to_string(),
        sender: Sender {
            id: message.author.id.to_string(),
            name: state.display_name(channel.guild_id, &message.author),
            avatar: cdn::user_avatar(message.author.id, message.author.avatar.as_deref(), PICTURE),
        },
        text: text(state, channel, message, reason),
        millis: id.timestamp() as i64,
    })
}

fn text(state: &State, channel: &Channel, message: &Message, reason: NotifyReason) -> String {
    let names = Names {
        state,
        guild: channel.guild_id,
        mentions: &message.mentions,
    };
    let text = rich::to_plain(&rich::parse(&message.content), &names, false);
    match text.trim() {
        "" => reason.without_text(message, true).to_owned(),
        text if text.chars().count() > TEXT_CHARS => text.chars().take(TEXT_CHARS).chain(['…']).collect(),
        text => text.to_owned(),
    }
}

/// What came in after `seen` without a connection to say so.
pub fn missed(state: &State, seen: Snowflake) -> Vec<Notice> {
    state
        .read_states
        .iter()
        .filter(|(_, read)| read.mention_count > 0)
        .filter_map(|(id, read)| {
            let channel = state.channels.get(id)?;
            let newest = channel.last_message_id.filter(|newest| *newest > seen)?;
            if channel.is_request() {
                return None;
            }
            decide(&state.missed_facts(*id), &NotifyPrefs::default())?;
            let what = match (channel.is_private(), read.mention_count) {
                (true, 1) => "New message",
                (true, _) => "new messages",
                (false, 1) => "Mentioned you",
                (false, _) => "new mentions",
            };
            Some(Notice::Missed {
                place: place(state, channel, true),
                text: match read.mention_count {
                    1 => what.to_owned(),
                    count => format!("{count} {what}"),
                },
                millis: newest.timestamp() as i64,
            })
        })
        .collect()
}

/// The newest message this phone knew of, kept across restarts, so what
/// came in meanwhile is told once and what was there before never is.
#[derive(Debug, Default)]
pub struct Seen {
    file: PathBuf,
    newest: Option<Snowflake>,
    saved: Option<Instant>,
}

impl Seen {
    /// Messages alone are not written down more often than this.
    const APART: Duration = Duration::from_secs(60);

    pub fn load(file: PathBuf) -> Self {
        let newest = std::fs::read_to_string(&file).ok().and_then(|text| text.trim().parse().ok());
        Self {
            file,
            newest,
            saved: None,
        }
    }

    pub fn newest(&self) -> Option<Snowflake> {
        self.newest
    }

    pub fn note(&mut self, message: Snowflake, now: bool) {
        if self.newest >= Some(message) {
            return;
        }
        self.newest = Some(message);
        if now || self.saved.is_none_or(|saved| saved.elapsed() >= Self::APART) {
            self.save();
        }
    }

    pub fn save(&mut self) {
        let Some(newest) = self.newest.filter(|_| !self.file.as_os_str().is_empty()) else { return };
        let _ = self.file.parent().map(std::fs::create_dir_all);
        if let Err(error) = std::fs::write(&self.file, newest.to_string()) {
            tracing::warn!(%error, "could not write down the newest message seen");
        }
        self.saved = Some(Instant::now());
    }

    /// Forgets it, with the account.
    pub fn forget(&mut self) {
        if !self.file.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.file);
        }
        self.newest = None;
    }
}
