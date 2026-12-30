//! What the phone's screens draw, made from the store: plain data, sent to
//! Kotlin as JSON. Ids are strings (they do not fit a JSON number), lengths
//! are in dp, pictures' addresses are for the screen's own pixels.

use kc_app::emoji_usage::{self, Used};
use kc_app::{greeting, links};
use kc_app::rich::{self, Mention, Piece};
use kc_app::session::{History, Session};
use kc_app::web_video::WebVideo;
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{permissions, Channel, ChannelType, GuildEntry, Message, SendState, State};
use serde::Serialize;

pub mod cards;
pub mod parts;
pub mod share;
pub mod threads;

/// Icons are asked for at this many pixels, enough for 48 dp on any phone.
const ICON: u32 = 128;
/// Messages from one person this close together share a header.
const GROUP_WINDOW_MS: u64 = 7 * 60 * 1000;
/// The tallest a picture on its own gets.
const TALLEST: f64 = 380.0;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub unread: bool,
    pub mentions: u32,
}

/// A server (`servers` holds it alone) or a folder of them.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RailItem {
    pub folder: Option<String>,
    pub name: Option<String>,
    pub color: Option<u32>,
    pub servers: Vec<Server>,
}

pub fn servers(state: &State) -> Vec<RailItem> {
    let server = |id: Snowflake| {
        let guild = state.guild(id)?;
        let (unread, mentions) = state.guild_unread(id);
        Some(Server {
            id: id.to_string(),
            name: match guild.name.as_str() {
                "" => "Unavailable server".to_owned(),
                name => name.to_owned(),
            },
            icon: guild.icon.as_deref().map(|hash| cdn::guild_icon(id, hash, ICON)),
            unread,
            mentions,
        })
    };
    state
        .guild_entries()
        .into_iter()
        .filter_map(|entry| match entry {
            GuildEntry::Guild(id) => Some(RailItem {
                folder: None,
                name: None,
                color: None,
                servers: vec![server(id)?],
            }),
            GuildEntry::Folder { id, name, color, guild_ids } => Some(RailItem {
                folder: Some(id.to_string()),
                name,
                color,
                servers: guild_ids.into_iter().filter_map(server).collect(),
            }),
        })
        .collect()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelRow {
    pub id: String,
    pub name: String,
    /// `text`, `announcement`, `thread`, `voice`, `stage` or `forum`.
    pub kind: &'static str,
    /// Whether it opens in the chat (or as a list of posts).
    pub opens: bool,
    /// The account may not view it.
    pub hidden: bool,
    pub unread: bool,
    pub mentions: u32,
    pub muted: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub id: Option<String>,
    pub name: Option<String>,
    pub channels: Vec<ChannelRow>,
}

fn kind_name(kind: ChannelType) -> &'static str {
    match kind {
        ChannelType::GuildAnnouncement => "announcement",
        ChannelType::GuildVoice => "voice",
        ChannelType::GuildStageVoice => "stage",
        ChannelType::GuildForum | ChannelType::GuildMedia => "forum",
        kind if kind.is_thread() => "thread",
        _ => "text",
    }
}

/// Whether the phone can show a channel: text channels, forums, threads and
/// DMs.
pub fn opens(kind: ChannelType) -> bool {
    kind.holds_messages() && !kind.is_voice() || kind.is_forum()
}

/// The channels the account lists; `open`, those it has open, always. With
/// `hidden`, also those it did not pick in Browse Channels or may not view.
pub fn channels(state: &State, guild: Snowflake, hidden: bool, open: &[Snowflake]) -> Vec<Section> {
    let sections = if hidden { state.channel_tree_with_hidden(guild, true) } else { state.channel_list(guild, open) };
    sections
        .into_iter()
        .map(|section| Section {
            id: section.category.as_ref().map(|category| category.id.to_string()),
            name: section.category.and_then(|category| category.name),
            channels: section
                .channels
                .iter()
                .map(|channel| ChannelRow {
                    id: channel.id.to_string(),
                    name: state.channel_title(channel),
                    kind: kind_name(channel.kind),
                    opens: opens(channel.kind),
                    hidden: hidden && !channel.kind.is_thread() && !state.can(channel.id, permissions::VIEW_CHANNEL),
                    unread: state.unread(channel.id),
                    mentions: state.mention_count(channel.id),
                    muted: state.is_muted(channel.id),
                })
                .collect(),
        })
        .collect()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DmRow {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    /// The other person's status (`online-mobile`: on a phone only); none
    /// for a group.
    pub status: Option<String>,
    /// Their custom status, or what they are doing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<crate::people::Status>,
    /// A group's size, everyone in it counted.
    pub people: Option<usize>,
    pub unread: bool,
    pub mentions: u32,
    /// The other person; none for a group.
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub looks: Option<crate::looks::Looks>,
    pub pinned: bool,
    pub muted: bool,
    /// When that ends (Unix ms), if it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted_until: Option<u64>,
}

/// The DMs: those in `pins` first, in that order, then the most recent.
pub fn dms(state: &State, pins: &[Snowflake]) -> Vec<DmRow> {
    let mut channels = state.dm_channels();
    // Stable: the others keep their order.
    channels.sort_by_key(|channel| pins.iter().position(|pin| *pin == channel.id).unwrap_or(pins.len()));
    channels
        .into_iter()
        .map(|channel| {
            let person = channel.dm_recipient();
            DmRow {
                id: channel.id.to_string(),
                name: state.channel_title(channel),
                avatar: match person {
                    Some(user) => Some(cdn::user_avatar(user.id, user.avatar.as_deref(), ICON)),
                    None => channel.icon.as_deref().map(|hash| cdn::channel_icon(channel.id, hash, ICON)),
                },
                status: person.map(|user| state.dot_status(user.id)),
                line: person.and_then(|user| crate::people::line(state, user.id)),
                people: person
                    .is_none()
                    .then(|| channel.recipients.as_ref().map_or(0, Vec::len) + 1),
                unread: state.unread(channel.id),
                mentions: state.mention_count(channel.id),
                user: person.map(|user| user.id.to_string()),
                looks: person.and_then(|user| crate::looks::looks(state, None, user)),
                pinned: pins.contains(&channel.id),
                muted: state.is_muted(channel.id),
                muted_until: state
                    .mute_of(None, Some(channel.id))
                    .and_then(|mute| kc_state::time::iso_to_unix_millis(mute.end_time.as_deref()?)),
            }
        })
        .collect()
}

/// A run of text in one style, a custom emoji or a moment in time.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub text: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub style: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// A mention, in this colour (0: the usual one).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mention: Option<u32>,
    /// A custom emoji's picture; `text` is its `:name:`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    /// Seconds since 1970, to show in the phone's own format (`format` is
    /// Discord's letter for it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<char>,
    /// A code block's language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// The bits of [`Span::style`]; Kotlin's `SpanStyleBits` are the same.
pub mod style {
    pub const BOLD: u32 = 1;
    pub const ITALIC: u32 = 1 << 1;
    pub const UNDERLINE: u32 = 1 << 2;
    pub const STRIKE: u32 = 1 << 3;
    pub const CODE: u32 = 1 << 4;
    pub const CODE_BLOCK: u32 = 1 << 5;
    pub const SPOILER: u32 = 1 << 6;
    pub const QUOTE: u32 = 1 << 7;
    pub const SUBTEXT: u32 = 1 << 8;
    /// Two bits: 1 to 3 for `#` to `###`.
    pub const HEADING_SHIFT: u32 = 9;
}

fn style_bits(from: &rich::Style) -> u32 {
    let bit = |on: bool, bit: u32| if on { bit } else { 0 };
    bit(from.bold, style::BOLD)
        | bit(from.italic, style::ITALIC)
        | bit(from.underline, style::UNDERLINE)
        | bit(from.strike, style::STRIKE)
        | bit(from.code, style::CODE)
        | bit(from.code_block, style::CODE_BLOCK)
        | bit(from.spoiler, style::SPOILER)
        | bit(from.quote, style::QUOTE)
        | bit(from.subtext, style::SUBTEXT)
        | (u32::from(from.heading.min(3)) << style::HEADING_SHIFT)
}

/// Names for the ids in a message, as seen in `guild` (or a DM).
pub(crate) struct Names<'a> {
    pub state: &'a State,
    pub guild: Option<Snowflake>,
    /// People the message mentions, who may not be in the store.
    pub mentions: &'a [kc_state::User],
}

impl rich::Resolver for Names<'_> {
    fn user(&self, id: Snowflake) -> Option<String> {
        self.state
            .users
            .get(&id)
            .or_else(|| self.mentions.iter().find(|user| user.id == id))
            .map(|user| self.state.display_name(self.guild, user))
    }

    fn role(&self, id: Snowflake) -> Option<(String, u32)> {
        let role = self.state.role(self.guild?, id)?;
        Some((role.name.clone(), role.color))
    }

    fn channel(&self, id: Snowflake) -> Option<String> {
        self.state.channels.get(&id).map(|channel| self.state.channel_title(channel))
    }

    /// Only in previews, where the exact time matters little.
    fn timestamp(&self, _unix: i64, _format: char) -> String {
        "a date".to_owned()
    }
}

pub(crate) fn spans(pieces: &[Piece], names: &Names) -> Vec<Span> {
    use rich::Resolver;
    pieces
        .iter()
        .map(|piece| match piece {
            Piece::Text { text, style } => Span {
                text: text.clone(),
                style: style_bits(style),
                link: style.link.clone(),
                language: style.language.clone().filter(|_| style.code_block),
                ..Span::default()
            },
            Piece::Mention { mention, style } => Span {
                text: rich::mention_label(mention, names),
                style: style_bits(style),
                mention: Some(match mention {
                    Mention::Role(id) => names.role(*id).map_or(0, |(_, color)| color),
                    _ => 0,
                }),
                ..Span::default()
            },
            Piece::Emoji { id, name, animated } => Span {
                text: format!(":{name}:"),
                emoji: Some(cdn::emoji(*id, *animated, 96)),
                ..Span::default()
            },
            Piece::Timestamp { unix, format, style } => Span {
                style: style_bits(style),
                time: Some(*unix),
                format: Some(*format),
                ..Span::default()
            },
        })
        .collect()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// The picture at the tile's size.
    pub url: String,
    /// The whole picture (or video), to open.
    pub full: String,
    /// A video, not one that is a GIF.
    pub video: bool,
    /// The video's file, to play here.
    pub play: Option<String>,
    /// Without one: the site's own player. With neither, `full` is opened.
    pub web: Option<WebVideo>,
    /// The moving picture `url` is a still of.
    pub moving: Option<String>,
    /// The silent, looping video `url` is a still of: most GIFs.
    pub clip: Option<String>,
    pub spoiler: bool,
    pub alt: Option<String>,
}

impl Picture {
    /// A still of `size`, shrunk (never grown) to fit `most` dp.
    fn small(url: &str, size: (u32, u32), most: (f64, f64), screen: Screen) -> Self {
        let (width, height) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
        let scale = (most.0 / width).min(most.1 / height).min(1.0);
        let (width, height) = (((width * scale) as i32).max(24), ((height * scale) as i32).max(24));
        let (across, down) = cover(size, kc_state::mosaic::Tile { x: 0, y: 0, width, height }, screen);
        Self {
            x: 0,
            y: 0,
            width,
            height,
            url: cdn::resized(url, across, down),
            full: url.to_owned(),
            video: false,
            play: None,
            web: None,
            moving: None,
            clip: None,
            spoiler: false,
            alt: None,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub name: String,
    /// Sound, or a video of unknown size: played here.
    pub plays: bool,
    /// Text, to be read here.
    pub reads: bool,
    pub size: u64,
    pub url: String,
    /// A recorded voice message.
    pub voice: Option<cards::Voice>,
}

/// Whether a file is one to read, by its name or by what Discord says it is
/// (the desktop's `text_pieces.rs`, whose languages are named here).
fn is_text(name: &str, content_type: Option<&str>) -> bool {
    const ENDINGS: &[&str] = &[
        "txt", "text", "log", "md", "markdown", "csv", "tsv", "ini", "cfg", "conf", "config", "env", "lock", "srt", "vtt", "ass", "lrc",
        "nfo", "properties", "service", "desktop", "rules", "gitignore", "gitattributes", "editorconfig", "asc", "pem", "crt", "pub", "org",
        "rst", "adoc", "tex", "bib", "svg", "vdf", "acf", "reg", "inf", "url", "m3u", "m3u8", "cue", "sub", "glsl", "vert", "frag", "hlsl",
        "wgsl", "ipynb", "geojson", "ndjson", "jsonl", "har", "plist", "qml", "ui", "json", "xml", "yaml", "yml", "toml", "html", "htm",
        "css", "scss", "js", "mjs", "jsx", "ts", "mts", "tsx", "py", "rs", "c", "h", "cc", "cpp", "hpp", "cs", "java", "kt", "kts", "go",
        "swift", "rb", "php", "lua", "pl", "sh", "bash", "zsh", "fish", "bat", "cmd", "ps1", "sql", "nix", "zig", "dart", "scala", "r",
        "hs", "ex", "exs", "erl", "clj", "vue", "svelte", "gradle", "cmake", "diff", "patch",
    ];
    let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_lowercase()).unwrap_or_default();
    let kind = content_type.unwrap_or_default().to_lowercase();
    // A program in TypeScript is told to be an MPEG stream; and SVG is XML.
    if ["image/", "video/", "audio/", "font/"].iter().any(|media| kind.starts_with(media)) && !["ts", "mts", "svg", "m3u", "m3u8"].contains(&ending.as_str()) {
        return false;
    }
    ENDINGS.contains(&ending.as_str()) || kind.starts_with("text/")
}

impl File {
    fn of(file: &kc_state::Attachment) -> Self {
        Self {
            name: file.filename.clone(),
            plays: file.is_audio() || (file.is_video() && !file.filename.to_lowercase().ends_with(".ts")),
            reads: is_text(&file.filename, file.content_type.as_deref()),
            size: file.size,
            url: file.url.clone(),
            voice: file.is_voice_message().then(|| cards::Voice {
                seconds: file.duration_secs.unwrap_or(0.0),
                levels: file.waveform_levels(),
            }),
        }
    }
}

/// Whether a file is shown as a picture (or a video's still).
fn is_shown(file: &kc_state::Attachment) -> bool {
    (file.is_image() || file.is_video()) && file.width.is_some() && file.height.is_some()
}

#[derive(Debug, Serialize)]
pub struct Field {
    pub name: String,
    pub text: Vec<Span>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub color: Option<u32>,
    pub site: Option<String>,
    pub author: Option<String>,
    pub author_icon: Option<String>,
    pub title: Option<String>,
    pub url: Option<String>,
    pub text: Vec<Span>,
    pub fields: Vec<Field>,
    /// A small picture beside the text, or a large one below it.
    pub thumbnail: Option<Picture>,
    pub picture: Option<Picture>,
    pub footer: Option<String>,
    /// When what it shows happened, after the footer.
    pub millis: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sticker {
    pub name: String,
    pub url: Option<String>,
    /// `picture`, `apng` or `lottie`: how it is played.
    pub kind: &'static str,
}

impl Sticker {
    pub(crate) fn new(id: Snowflake, format: u8, name: &str) -> Self {
        let kind = match format {
            2 => "apng",
            greeting::LOTTIE => "lottie",
            _ => "picture",
        };
        let url = match format {
            greeting::LOTTIE => Some(format!("https://cdn.discordapp.com/stickers/{id}.json")),
            format => cdn::sticker(id, format),
        };
        Self { name: name.to_owned(), url, kind }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReactionChip {
    pub text: String,
    pub emoji: Option<String>,
    /// What to react with to add to it: `name:id`, or the character.
    pub key: String,
    pub count: u32,
    pub mine: bool,
    /// Only super reactions.
    pub burst: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    /// The message replied to, while it exists.
    pub id: Option<String>,
    pub name: String,
    pub text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageRow {
    pub id: String,
    /// The same before and after Discord confirms a sent message, so its row
    /// stays one row.
    pub key: String,
    /// Who wrote it, where that is someone with a profile.
    pub user: Option<String>,
    pub name: String,
    pub color: Option<u32>,
    pub avatar: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub looks: Option<crate::looks::Looks>,
    pub bot: bool,
    pub millis: u64,
    /// Follows the message above it without a header of its own.
    pub continued: bool,
    /// A line Discord wrote (someone joined, a call, ...).
    pub system: Option<String>,
    pub reply: Option<Reply>,
    pub text: Vec<Span>,
    /// Nothing but emoji: drawn large.
    pub jumbo: bool,
    pub edited: bool,
    pub pictures: Vec<Picture>,
    pub pictures_height: i32,
    pub files: Vec<File>,
    pub cards: Vec<Card>,
    pub stickers: Vec<Sticker>,
    pub poll: Option<parts::PollView>,
    /// An app's buttons, menus and layout.
    pub parts: Vec<parts::Part>,
    /// What it shows was written elsewhere.
    pub forwarded: bool,
    pub pinned: bool,
    /// An app is still working on its answer.
    pub thinking: bool,
    /// Only this account sees it, and Discord keeps no copy.
    pub ephemeral: bool,
    /// The thread it leads to.
    pub thread: Option<String>,
    /// Has link previews this account may take off.
    pub removable: bool,
    /// It holds only something the phone has no drawing for.
    pub unsupported: bool,
    pub reactions: Vec<ReactionChip>,
    /// `sent`, `sending` or `failed`.
    pub sent: &'static str,
    pub nonce: Option<String>,
    pub mentions_me: bool,
    pub mine: bool,
    /// The text to edit, of a message that can be.
    pub raw: Option<String>,
    /// The text as Discord has it.
    pub source: String,
    #[serde(flatten)]
    pub extras: cards::Extras,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub private: bool,
    pub topic: Option<String>,
    pub can_send: bool,
    pub can_attach: bool,
    pub can_react: bool,
    /// Whether others' messages can be deleted too.
    pub can_manage: bool,
    /// It has a list of threads, and whether one can be started here.
    pub threads: bool,
    pub can_thread: bool,
    /// It is a thread or a post itself.
    pub thread: Option<threads::ThreadState>,
    /// The largest file that can be sent here, in bytes.
    pub upload_limit: u64,
    pub loading: bool,
    /// Its messages could not be fetched, and whether because the account
    /// may not read them.
    pub failed: bool,
    pub refused: bool,
    /// What was written before may not be read.
    pub no_history: bool,
    pub reached_top: bool,
    /// Whether anything was loaded yet: an empty channel differs from one
    /// whose messages are on their way.
    pub loaded: bool,
    pub messages: Vec<MessageRow>,
}

/// The oldest message Discord has of those loaded.
pub fn oldest<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Option<Snowflake> {
    messages.into_iter().find(|message| message.send_state == SendState::Sent).map(|message| message.id)
}

/// Whether nothing is older than `oldest`. A channel whose far end was let go
/// of since is not at its top any more.
pub fn at_top(history: &History, oldest: Option<Snowflake>) -> bool {
    history.reached_top && history.top.is_none_or(|top| oldest.is_none_or(|oldest| oldest <= top))
}

/// The open channel, for a message column `width` dp wide on a screen of
/// `scale` pixels per dp.
pub fn chat(session: &Session, channel: &Channel, width: i32, scale: f32) -> Chat {
    let history = session.history.get(&channel.id).copied().unwrap_or_default();
    session.store.read(|state| {
        let messages = state.messages.get(&channel.id).map(|buffer| buffer.messages());
        let screen = Screen::new(width, scale);
        let list = messages.unwrap_or_default();
        let granted = state.permissions_in(channel.id);
        Chat {
            id: channel.id.to_string(),
            title: state.channel_title(channel),
            private: channel.is_private(),
            topic: channel.topic.clone().filter(|topic| !topic.trim().is_empty()),
            can_send: channel.is_private() || state.can_send(channel.id),
            can_attach: channel.is_private()
                || state.can_send(channel.id) && granted & permissions::ATTACH_FILES != 0,
            can_react: channel.is_private() || granted & permissions::ADD_REACTIONS != 0,
            can_manage: !channel.is_private() && granted & permissions::MANAGE_MESSAGES != 0,
            threads: threads::has_threads(channel.kind),
            can_thread: state.can_start_thread(channel.id),
            thread: threads::thread(state, channel),
            upload_limit: upload_limit(session, state, channel),
            loading: history.loading,
            failed: history.failed && list.is_empty(),
            refused: history.refused,
            no_history: !channel.is_private() && granted & permissions::READ_MESSAGE_HISTORY == 0,
            reached_top: at_top(&history, oldest(list)),
            loaded: messages.is_some() && !history.loading || !list.is_empty(),
            messages: list
                .iter()
                .enumerate()
                .map(|(index, message)| {
                    let above = index.checked_sub(1).map(|index| &list[index]);
                    row(state, channel.guild_id, message, above, screen)
                })
                .collect(),
        }
    })
}

/// The account's own limit, or the server's when that is higher.
fn upload_limit(session: &Session, state: &State, channel: &Channel) -> u64 {
    const MIB: u64 = 1024 * 1024;
    let own = match session.user.as_ref().and_then(|user| user.premium_type) {
        Some(2) => 500 * MIB,
        Some(1 | 3) => 50 * MIB,
        _ => 10 * MIB,
    };
    let server = channel.guild_id.and_then(|guild| state.guilds.get(&guild)).map(|guild| guild.boost_upload_limit());
    own.max(server.unwrap_or(0))
}

/// Emoji to choose from, under a heading.
#[derive(Debug, Serialize)]
pub struct EmojiGroup {
    pub name: String,
    pub emojis: Vec<EmojiChoice>,
}

#[derive(Debug, Serialize)]
pub struct EmojiChoice {
    /// What to react with.
    pub key: String,
    /// What it is found by.
    pub name: String,
    /// A server emoji's picture.
    pub url: Option<String>,
    /// What it is in a message, where that is not the key.
    pub raw: Option<String>,
}

impl EmojiChoice {
    fn server(emoji: &kc_state::Emoji) -> Self {
        Self {
            key: format!("{}:{}", emoji.name, emoji.id),
            name: emoji.name.clone(),
            url: Some(cdn::emoji(emoji.id, false, 64)),
            raw: Some(emoji.mention()),
        }
    }

    fn standard(emoji: &emojis::Emoji) -> Self {
        Self {
            key: emoji.as_str().to_owned(),
            name: std::iter::once(emoji.name()).chain(emoji.shortcodes()).collect::<Vec<_>>().join(" "),
            url: None,
            raw: None,
        }
    }
}

/// Emoji shown as frequently used, as on the desktop.
const FREQUENT: usize = 20;

/// The servers' emoji usable in the open channel, then the standard ones.
pub fn emojis(session: &Session) -> Vec<EmojiGroup> {
    let guild = session.selected_guild.filter(|_| !session.dm_mode);
    let nitro = session.user.as_ref().is_some_and(|user| user.has_nitro());
    let mut groups: Vec<EmojiGroup> = session.store.read(|state| {
        state
            .sendable_emojis(guild, nitro)
            .into_iter()
            .map(|(guild, emojis)| EmojiGroup {
                name: guild.name.clone(),
                emojis: emojis.into_iter().map(EmojiChoice::server).collect(),
            })
            .filter(|group| !group.emojis.is_empty())
            .collect()
    });
    groups.extend(emojis::Group::iter().map(|group| EmojiGroup {
        name: match group {
            emojis::Group::SmileysAndEmotion => "Smileys",
            emojis::Group::PeopleAndBody => "People",
            emojis::Group::AnimalsAndNature => "Nature",
            emojis::Group::FoodAndDrink => "Food",
            emojis::Group::TravelAndPlaces => "Travel",
            emojis::Group::Activities => "Activities",
            emojis::Group::Objects => "Objects",
            emojis::Group::Symbols => "Symbols",
            emojis::Group::Flags => "Flags",
        }
        .to_owned(),
        emojis: group
            .emojis()
            .filter(|emoji| {
                emoji.skin_tone().is_none_or(|tone| tone == emojis::SkinTone::Default)
                    && emoji.unicode_version() <= emojis::UnicodeVersion::new(15, 1)
            })
            .map(EmojiChoice::standard)
            .collect(),
    }));
    let used: Vec<EmojiChoice> = session.store.read(|state| {
        let usable = state.sendable_emojis(guild, nitro);
        emoji_usage::most_used()
            .into_iter()
            .filter_map(|used| match used {
                Used::Standard(emoji) => emojis::get(&emoji).map(EmojiChoice::standard),
                Used::Custom(id) => {
                    usable.iter().flat_map(|(_, emojis)| emojis).find(|emoji| emoji.id == id).map(|emoji| EmojiChoice::server(emoji))
                }
            })
            .take(FREQUENT)
            .collect()
    });
    if !used.is_empty() {
        groups.insert(0, EmojiGroup { name: "Frequently Used".to_owned(), emojis: used });
    }
    groups
}

#[derive(Clone, Copy)]
struct Screen {
    width: i32,
    scale: f32,
}

impl Screen {
    fn new(width: i32, scale: f32) -> Self {
        Self { width: width.max(120), scale: scale.clamp(1.0, 4.0) }
    }

    fn pixels(self, dp: i32) -> u32 {
        (dp.max(1) as f32 * self.scale).round() as u32
    }
}

fn continues(above: &Message, message: &Message) -> bool {
    above.author.id == message.author.id
        && above.webhook_id == message.webhook_id
        && !above.is_system()
        && !message.is_system()
        && message.kind == Message::DEFAULT
        && message.message_reference.is_none()
        && message.id.timestamp().saturating_sub(above.id.timestamp()) < GROUP_WINDOW_MS
}

fn row(state: &State, guild: Option<Snowflake>, message: &Message, above: Option<&Message>, screen: Screen) -> MessageRow {
    // It says nothing itself: the message is shown again, to read only.
    if message.kind == Message::THREAD_STARTER
        && let Some(started) = message.referenced_message.as_deref().filter(|started| started.kind != Message::THREAD_STARTER)
    {
        let id = message.id.to_string();
        return MessageRow {
            key: id.clone(),
            id,
            raw: None,
            pinned: false,
            thread: None,
            removable: false,
            reactions: Vec::new(),
            parts: Vec::new(),
            poll: None,
            ..row(state, guild, started, None, screen)
        };
    }
    let names = Names { state, guild, mentions: &message.mentions };
    // A forwarded message's content is in its snapshot.
    let forwarded = message.message_snapshots.first().map(|snapshot| &snapshot.message);
    let content = match forwarded {
        Some(snapshot) if message.content.is_empty() => snapshot.content.as_str(),
        _ => message.content.as_str(),
    };
    let attachments: Vec<&kc_state::Attachment> = message
        .attachments
        .iter()
        .chain(forwarded.into_iter().flat_map(|snapshot| &snapshot.attachments))
        .collect();
    let pieces = rich::parse(content);
    let (shown, listed): (Vec<&kc_state::Attachment>, Vec<_>) = attachments.iter().partition(|file| is_shown(file));
    let (pictures, pictures_height) = mosaic(&shown, screen);
    let embeds = message.embeds.iter().chain(forwarded.into_iter().flat_map(|snapshot| &snapshot.embeds));
    let poll = parts::poll(message);
    let mut app_parts = parts::components(message, state, guild, &names, screen);
    if message.flags & Message::FLAG_SUPPRESS_EMBEDS == 0 {
        // Previews of links that are made of components.
        for embed in message.embeds.iter().filter(|embed| !embed.components.is_empty()) {
            app_parts.extend(parts::embed(embed, state, guild, &names, screen));
        }
    }
    let thinking = message.flags & Message::FLAG_LOADING != 0 && content.is_empty();
    let me = state.my_id();
    let nonce = message.nonce.as_ref().and_then(|nonce| nonce.as_str()).map(str::to_owned);
    let name = state.display_name(guild, &message.author);
    MessageRow {
        id: message.id.to_string(),
        key: nonce.clone().filter(|_| me == Some(message.author.id)).unwrap_or_else(|| message.id.to_string()),
        user: message.webhook_id.is_none().then(|| message.author.id.to_string()),
        color: guild.and_then(|guild| state.member_color(guild, message.author.id)),
        avatar: cdn::user_avatar(message.author.id, message.author.avatar.as_deref(), ICON),
        looks: if message.webhook_id.is_none() { crate::looks::looks(state, guild, &message.author) } else { None },
        bot: message.author.bot == Some(true) || message.webhook_id.is_some(),
        millis: kc_state::time::iso_to_unix_millis(&message.timestamp).unwrap_or(0),
        continued: above.is_some_and(|above| continues(above, message)),
        system: (message.is_system()).then(|| system_text(message, &name)),
        reply: message.is_reply().then(|| match &message.referenced_message {
            Some(to) => Reply {
                id: Some(to.id.to_string()),
                name: state.display_name(guild, &to.author),
                text: preview(to, &Names { state, guild, mentions: &to.mentions }),
            },
            None => Reply { id: None, name: String::new(), text: "The original message was deleted".to_owned() },
        }),
        text: if only_a_media_link(message, screen) || cards::only_unshown_media(message) { Vec::new() } else { spans(&pieces, &names) },
        jumbo: rich::is_emoji_only(&pieces),
        edited: message.edited_timestamp.is_some(),
        pictures,
        pictures_height,
        files: listed.into_iter().map(File::of).collect(),
        cards: if message.flags & Message::FLAG_SUPPRESS_EMBEDS != 0 {
            Vec::new()
        } else {
            embeds.filter_map(|embed| card(embed, content, &names, screen)).collect()
        },
        stickers: message
            .sticker_items
            .iter()
            .map(|sticker| Sticker::new(sticker.id, sticker.format_type, &sticker.name))
            .collect(),
        forwarded: forwarded.is_some(),
        pinned: message.pinned,
        ephemeral: message.flags & Message::FLAG_EPHEMERAL != 0,
        thread: threads::thread_of(state, message),
        removable: !message.embeds.is_empty()
            && message.flags & Message::FLAG_SUPPRESS_EMBEDS == 0
            && (me == Some(message.author.id)
                || state.permissions_in(message.channel_id) & permissions::MANAGE_MESSAGES != 0),
        unsupported: !message.is_system()
            && !thinking
            && poll.is_none()
            && app_parts.is_empty()
            && content.trim().is_empty()
            && attachments.is_empty()
            && forwarded.is_none_or(|snapshot| snapshot.embeds.is_empty())
            && message.embeds.is_empty()
            && message.sticker_items.is_empty()
            && message.activity_instance.is_none(),
        poll,
        parts: app_parts,
        thinking,
        reactions: message
            .reactions
            .iter()
            .filter(|reaction| reaction.count > 0)
            .map(|reaction| ReactionChip {
                key: match (reaction.emoji.id, reaction.emoji.name.as_deref().unwrap_or_default()) {
                    (Some(id), name) => format!("{name}:{id}"),
                    (None, name) => name.to_owned(),
                },
                text: reaction.emoji.name.clone().unwrap_or_default(),
                emoji: reaction.emoji.id.map(|id| cdn::emoji(id, reaction.emoji.animated, 48)),
                count: reaction.count,
                mine: reaction.me,
                burst: reaction.burst_only(),
            })
            .collect(),
        sent: match message.send_state {
            SendState::Sent => "sent",
            SendState::Sending => "sending",
            SendState::Failed => "failed",
        },
        nonce,
        mentions_me: me != Some(message.author.id)
            && (message.mention_everyone || message.mentions.iter().any(|user| Some(user.id) == me)),
        mine: me == Some(message.author.id),
        raw: (me == Some(message.author.id)
            && !message.deleted
            && matches!(message.kind, Message::DEFAULT | Message::REPLY)
            && message.message_snapshots.is_empty())
        .then(|| message.content.clone()),
        source: content.to_owned(),
        extras: cards::Extras::of(state, guild, message, &names),
        name,
    }
}

/// One line of a message, for the reply above another.
fn preview(message: &Message, names: &Names) -> String {
    let text = rich::to_plain(&rich::parse(&message.content), names, false);
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.as_str() {
        "" if !message.attachments.is_empty() => "Attachment".to_owned(),
        "" => "Message".to_owned(),
        line => line.chars().take(120).collect(),
    }
}

/// The pictures of one message, laid out as on the desktop, and the height
/// of the whole.
fn mosaic(files: &[&kc_state::Attachment], screen: Screen) -> (Vec<Picture>, i32) {
    let sizes: Vec<(u32, u32)> =
        files.iter().map(|file| (file.width.unwrap_or(1), file.height.unwrap_or(1))).collect();
    let (tiles, height) = match sizes.as_slice() {
        [size] => {
            let (width, height) = fit(*size, screen);
            (vec![kc_state::mosaic::Tile { x: 0, y: 0, width, height }], height)
        }
        sizes => kc_state::mosaic::arrange(sizes, screen.width),
    };
    let pictures = files
        .iter()
        .zip(tiles)
        .map(|(file, tile)| {
            let source = if file.proxy_url.is_empty() { &file.url } else { &file.proxy_url };
            let (width, height) = cover((file.width.unwrap_or(1), file.height.unwrap_or(1)), tile, screen);
            let video = file.is_video();
            Picture {
                x: tile.x,
                y: tile.y,
                width: tile.width,
                height: tile.height,
                url: if video {
                    cdn::video_poster(source, width, height)
                } else {
                    cdn::resized(source, width, height)
                },
                full: file.url.clone(),
                video,
                play: video.then(|| file.url.clone()),
                web: None,
                moving: (!video && file.is_gif()).then(|| file.url.clone()),
                clip: None,
                spoiler: file.is_spoiler(),
                alt: file.description.clone(),
            }
        })
        .collect();
    (pictures, height)
}

/// The size a lone picture is shown at: its own, shrunk to fit.
fn fit((width, height): (u32, u32), screen: Screen) -> (i32, i32) {
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = (f64::from(screen.width) / width).min(TALLEST / height).min(1.0);
    (((width * scale).round() as i32).max(48), ((height * scale).round() as i32).max(48))
}

/// The pixels to ask for so a picture covers its tile, in its own shape and
/// never larger than it is.
fn cover((width, height): (u32, u32), tile: kc_state::mosaic::Tile, screen: Screen) -> (u32, u32) {
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = (f64::from(screen.pixels(tile.width)) / width)
        .max(f64::from(screen.pixels(tile.height)) / height)
        .min(1.0);
    (((width * scale).round() as u32).max(1), ((height * scale).round() as u32).max(1))
}

/// `text`: what the message says.
fn card(embed: &kc_state::Embed, text: &str, names: &Names, screen: Screen) -> Option<Card> {
    if !embed.components.is_empty() {
        return None;
    }
    let kind = embed.kind.as_deref();
    let inner = Screen { width: screen.width - 28, ..screen };
    if let Some(picture) = lone_video(embed, inner) {
        return Some(Card::only(picture));
    }
    // A small thumbnail goes beside the text, unless it is what the card is
    // about.
    let large = matches!(kind, Some("video" | "article" | "image" | "gifv")) || embed.image.is_some();
    let thumbnail = embed.thumbnail.as_ref().filter(|_| !large).and_then(|media| {
        let source = media.proxy_url.as_ref().or(media.url.as_ref())?;
        Some(Picture::small(source, (media.width.unwrap_or(400), media.height.unwrap_or(300)), (80.0, 80.0), inner))
    });
    let media = embed.image.as_ref().or(embed.thumbnail.as_ref().filter(|_| large));
    // The proxy's thumbnail of a GIF is a still.
    let moving = [&embed.thumbnail, &embed.image]
        .into_iter()
        .flatten()
        .find(|media| media.is_animated_gif())
        .and_then(|media| media.url.clone())
        .filter(|_| kind != Some("gifv"));
    let clip = embed
        .video
        .as_ref()
        .filter(|_| kind == Some("gifv"))
        .and_then(|video| video.proxy_url.clone().or_else(|| video.url.clone()));
    // Its picture opens the video: the site's own player for the sites we know,
    // a file where Discord found one (`proxy_url` is only given to those).
    let page = embed.url.as_deref().unwrap_or_default();
    let video = embed.video.as_ref().filter(|_| clip.is_none());
    let web = video.and_then(|video| WebVideo::of(page, video.url.as_deref(), text));
    let play = video.filter(|_| web.is_none()).and_then(|video| video.proxy_url.clone());
    let picture = media.and_then(|media| {
        let size = (media.width?, media.height?);
        let source = media.proxy_url.as_ref().or(media.url.as_ref())?;
        let (width, height) = fit(size, inner);
        let tile = kc_state::mosaic::Tile { x: 0, y: 0, width, height };
        let (across, down) = cover(size, tile, inner);
        Some(Picture {
            x: 0,
            y: 0,
            width,
            height,
            url: cdn::resized(source, across, down),
            // A video opens its page; a picture is shown here.
            full: if video.is_some() {
                embed.url.clone().or_else(|| media.url.clone())?
            } else {
                source.clone()
            },
            video: video.is_some(),
            play,
            web,
            moving,
            clip,
            spoiler: false,
            alt: None,
        })
    });
    // A link straight to a picture or GIF is only the picture.
    let bare = matches!(kind, Some("image" | "gifv"));
    let formatted = |text: &str| spans(&rich::parse(text), names);
    let card = Card {
        color: embed.color.filter(|color| *color != 0),
        site: embed.provider.as_ref().and_then(|provider| provider.name.clone()).filter(|_| !bare),
        author: embed.author.as_ref().map(|author| author.name.clone()),
        author_icon: embed.author.as_ref().and_then(|author| author.proxy_icon_url.clone().or_else(|| author.icon_url.clone())),
        title: embed.title.clone().filter(|title| !bare && !title.is_empty()),
        url: embed.url.clone(),
        text: embed.description.as_deref().filter(|_| !bare).map(formatted).unwrap_or_default(),
        fields: embed.fields.iter().map(|field| Field { name: field.name.clone(), text: formatted(&field.value) }).collect(),
        thumbnail,
        picture,
        footer: embed.footer.as_ref().map(|footer| footer.text.clone()),
        millis: embed.timestamp.as_deref().filter(|_| !bare).and_then(kc_state::time::iso_to_unix_millis),
    };
    let empty = card.picture.is_none() && card.thumbnail.is_none() && card.site.is_none() && card.footer.is_none() && card.title.is_none() && card.text.is_empty()
        && card.fields.is_empty() && card.author.is_none();
    (!empty).then_some(card)
}

impl Card {
    fn only(picture: Picture) -> Self {
        Self {
            color: None,
            site: None,
            author: None,
            author_icon: None,
            title: None,
            url: None,
            text: Vec::new(),
            fields: Vec::new(),
            thumbnail: None,
            picture: Some(picture),
            footer: None,
            millis: None,
        }
    }
}

/// A bare link to a video file: an embed with only the video in it. From a
/// GIF site it is a GIF.
fn lone_video(embed: &kc_state::Embed, screen: Screen) -> Option<Picture> {
    if embed.kind.as_deref() != Some("video")
        || embed.title.is_some()
        || embed.description.is_some()
        || embed.thumbnail.is_some()
        || embed.image.is_some()
    {
        return None;
    }
    let video = embed.video.as_ref()?;
    let source = video.url.as_ref().or(video.proxy_url.as_ref())?;
    let gif = links::is_gif_host(source);
    let (width, height) = fit((video.width.unwrap_or(400), video.height.unwrap_or(300)), screen);
    let tile = kc_state::mosaic::Tile { x: 0, y: 0, width, height };
    let (across, down) = cover((video.width.unwrap_or(400), video.height.unwrap_or(300)), tile, screen);
    // Discord sends no still with a linked upload, but makes one when asked.
    let poster = [&video.proxy_url, &video.url]
        .into_iter()
        .flatten()
        .map(|url| url.replacen("https://cdn.discordapp.com/", &format!("{}/", cdn::MEDIA_BASE), 1))
        .find(|url| url.starts_with(cdn::MEDIA_BASE));
    Some(Picture {
        x: 0,
        y: 0,
        width,
        height,
        url: poster.map(|url| cdn::video_poster(&url, across, down)).unwrap_or_default(),
        full: source.clone(),
        video: !gif,
        play: (!gif).then(|| source.clone()),
        web: None,
        moving: None,
        clip: gif.then(|| source.clone()),
        spoiler: false,
        alt: None,
    })
}

/// Whether the message is only a link to the picture or GIF shown under it:
/// then the link is left out, as in Discord.
fn only_a_media_link(message: &Message, screen: Screen) -> bool {
    let [embed] = message.embeds.as_slice() else { return false };
    message.flags & Message::FLAG_SUPPRESS_EMBEDS == 0
        && ((matches!(embed.kind.as_deref(), Some("image" | "gifv"))
            && [&embed.image, &embed.thumbnail].into_iter().flatten().any(|media| media.width.is_some() && media.height.is_some()))
            || lone_video(embed, screen).is_some())
        && embed.url.as_deref().is_some_and(|url| links::same_link(url, message.content.trim()))
}

/// The lines Discord writes itself, worded as on the desktop.
fn system_text(message: &Message, name: &str) -> String {
    let target = message.mentions.first().map(|user| user.display_name());
    match message.kind {
        1 => match target {
            Some(target) => format!("{name} added {target} to the group."),
            None => format!("{name} added someone to the group."),
        },
        2 => match target.filter(|_| message.mentions[0].id != message.author.id) {
            Some(target) => format!("{name} removed {target} from the group."),
            None => format!("{name} left the group."),
        },
        3 => format!("{name} started a call."),
        4 => format!("{name} changed the channel name: {}", message.content),
        5 => format!("{name} changed the channel icon."),
        6 => format!("{name} pinned a message to this channel."),
        7 => format!("{name} joined the server."),
        8..=11 => format!("{name} boosted the server!"),
        12 => format!("{name} added {} to this channel.", message.content),
        Message::THREAD_STARTER => format!("{name} started this thread from a message that is gone."),
        Message::THREAD_CREATED => format!("{name} started a thread: {}", message.content),
        46 => "A poll has ended.".to_owned(),
        _ if message.content.is_empty() => format!("{name} did something this app cannot show yet."),
        _ => message.content.clone(),
    }
}

/// "A is typing…", "A and B are typing…".
pub fn typing_text(names: &[String]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => format!("{last} is typing…"),
        Some((last, rest)) => format!("{} and {last} are typing…", rest.join(", ")),
    }
}

#[cfg(test)]
mod file_tests {
    #[test]
    fn text_files_are_told_from_others() {
        assert!(super::is_text("message.txt", None) && super::is_text("main.ts", Some("video/mp2t")) && super::is_text("x", Some("text/plain")));
        assert!(!super::is_text("a.zip", None) && !super::is_text("photo.txt", Some("image/png")));
    }
}
