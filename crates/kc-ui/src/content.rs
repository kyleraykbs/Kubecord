//! Widgets for what a message contains: formatted text with mentions and
//! custom emoji, attachments, embeds and stickers.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use gtk::prelude::*;
use libadwaita as adw;
use regex::Regex;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::message::{Embed, EmbedMedia};
use kc_state::{Attachment, State};

use crate::discord_emoji::Segment;
use crate::fitted::Fitted;
use crate::markdown::format_size;
use crate::rich::{self, Piece};
use crate::shell::AppState;
use crate::widgets::{first_icon, hex_color, icon_button, label, max_width, open_uri, status_dot};

thread_local! {
    /// Resolved invites by code (`None` = invalid/expired), so re-rendering a
    /// message with an invite link does not re-hit the API.
    static INVITE_CACHE: RefCell<HashMap<String, Option<ResolvedInvite>>> =
        RefCell::new(HashMap::new());
}

/// What an invite card shows, once resolved.
#[derive(Clone)]
struct ResolvedInvite {
    guild_id: Snowflake,
    name: String,
    icon: Option<String>,
    members: u32,
    online: u32,
}

/// What a media preview shows, and what clicking it does.
pub(crate) enum MediaKind {
    /// A still image; clicking opens the viewer.
    Image,
    /// A video with a poster frame. `file_url` is the directly-playable file
    /// (an uploaded attachment): clicking plays it in an in-app player. `None`
    /// for a webpage-backed video embed, which plays in the site's own player
    /// if `web` knows it, else by yt-dlp.
    Video {
        file_url: Option<String>,
        web: Option<crate::web_video::WebVideo>,
    },
    /// A GIF delivered as a short video (a `gifv` embed, Tenor/Giphy MP4),
    /// played inline, muted and looping, through GStreamer.
    Gif { video_url: String },
    /// A real animated `image/gif` attachment, animated frame by frame from
    /// the GIF bytes; clicking opens it in the viewer.
    AnimatedGif,
}

pub(crate) struct Media<'a> {
    /// The image shown, normally the proxy URL.
    pub still: &'a str,
    /// What clicking opens: the original image or the video's page.
    pub target: &'a str,
    pub width: u32,
    pub height: u32,
    /// In an embed's card, where media is smaller.
    pub in_card: bool,
    pub kind: MediaKind,
    pub spoiler: bool,
    pub description: Option<&'a str>,
    /// Set for a GIF that can be favourited: its media URL (the key Discord
    /// stores favourites under) and its `src`. `None` for plain images and
    /// videos, which the official client does not favourite.
    pub favorite: Option<FavoriteTarget<'a>>,
}

/// The identity of a GIF for favouriting: the URL used as Discord's map key
/// (and `src`), with its dimensions. The format (image vs video) is taken from
/// the `MediaKind`.
pub(crate) struct FavoriteTarget<'a> {
    pub url: &'a str,
    pub width: u32,
    pub height: u32,
}

const EMBED_MAX_WIDTH: i32 = 520;

/// The invite card's maximum width, so it does not stretch across the chat.
const INVITE_WIDTH: i32 = 432;

/// The largest a picture or video is shown in a message, as on Discord, and
/// in an embed's card, in the interface's pixels.
const MEDIA_MOST: (u32, u32) = (550, 350);
const CARD_MEDIA_MOST: (u32, u32) = (420, 300);
/// For the picture asked for; how large it is drawn follows the text's size
/// (`.kc-inline-emoji`).
const INLINE_EMOJI: i32 = 22;
const JUMBO_EMOJI: i32 = 48;

/// Resolves mention ids against the store while text is rendered.
pub(crate) struct StateResolver<'a> {
    pub state: &'a State,
    pub guild: Option<Snowflake>,
}

impl rich::Resolver for StateResolver<'_> {
    fn user(&self, id: Snowflake) -> Option<String> {
        let user = self.state.users.get(&id)?;
        Some(self.state.display_name(self.guild, user))
    }

    fn user_colour(&self, id: Snowflake) -> Option<u32> {
        self.state.member_color(self.guild?, id)
    }

    fn role(&self, id: Snowflake) -> Option<(String, u32)> {
        let role = self.state.role(self.guild?, id)?;
        Some((role.name.clone(), role.color))
    }

    fn channel(&self, id: Snowflake) -> Option<String> {
        Some(self.state.channels.get(&id)?.display_name())
    }

    fn timestamp(&self, unix: i64, format: char) -> String {
        let Ok(time) = glib::DateTime::from_unix_local(unix) else {
            return unix.to_string();
        };
        // The date part, and whether the time follows with seconds.
        let (date, clock) = match format {
            't' => (None, Some(false)),
            'T' => (None, Some(true)),
            'd' => (Some("%x"), None),
            'D' => (Some("%-d %B %Y"), None),
            'F' => (Some("%A, %-d %B %Y"), Some(false)),
            's' => (Some("%x"), Some(false)),
            'S' => (Some("%x"), Some(true)),
            'R' => return relative_time(unix),
            _ => (Some("%-d %B %Y"), Some(false)),
        };
        let date = date.map(|pattern| {
            time.format(pattern)
                .map(|text| text.trim().to_owned())
                .unwrap_or_default()
        });
        let clock = clock.map(|seconds| clock_of(&time, seconds));
        match (date, clock) {
            (Some(date), Some(clock)) => format!("{date} {clock}"),
            (Some(text), None) | (None, Some(text)) => text,
            (None, None) => unix.to_string(),
        }
    }
}

/// Times of day are shown on a 24-hour clock (`17:58`) instead of the
/// 12-hour default (`5:58 PM`). Set from the preferences.
static USE_24_HOUR: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_24_hour(enabled: bool) {
    USE_24_HOUR.store(enabled, Ordering::Relaxed);
}

/// `text` without the backslashes that keep a sign from being markdown:
/// Discord reads the titles of embeds as markdown too.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut signs = text.chars().peekable();
    while let Some(sign) = signs.next() {
        match signs.next_if(|next| sign == '\\' && next.is_ascii_punctuation()) {
            Some(kept) => out.push(kept),
            None => out.push(sign),
        }
    }
    out
}

/// A time of day as the clock setting shows it: `5:58 PM` or `17:58`
/// (with `seconds`, `5:58:07 PM` or `17:58:07`).
fn clock_text(hour: u32, minute: u32, second: Option<u32>, use_24_hour: bool) -> String {
    let seconds = second
        .map(|second| format!(":{second:02}"))
        .unwrap_or_default();
    if use_24_hour {
        format!("{hour:02}:{minute:02}{seconds}")
    } else {
        let suffix = if hour < 12 { "AM" } else { "PM" };
        let hour = (hour + 11) % 12 + 1;
        format!("{hour}:{minute:02}{seconds} {suffix}")
    }
}

/// The time of day of a local time, as the clock setting shows it.
pub(crate) fn clock_of(time: &glib::DateTime, seconds: bool) -> String {
    clock_text(
        time.hour() as u32,
        time.minute() as u32,
        seconds.then_some(time.second() as u32),
        USE_24_HOUR.load(Ordering::Relaxed),
    )
}

pub(crate) fn relative_time(unix: i64) -> String {
    let now = glib::DateTime::now_local().map_or(unix, |now| now.to_unix());
    let delta = unix - now;
    let (amount, unit) = match delta.abs() {
        seconds if seconds < 60 => (seconds, "second"),
        seconds if seconds < 3600 => (seconds / 60, "minute"),
        seconds if seconds < 86_400 => (seconds / 3600, "hour"),
        seconds if seconds < 2_592_000 => (seconds / 86_400, "day"),
        seconds if seconds < 31_536_000 => (seconds / 2_592_000, "month"),
        seconds => (seconds / 31_536_000, "year"),
    };
    let plural = if amount == 1 { "" } else { "s" };
    if delta < 0 {
        format!("{amount} {unit}{plural} ago")
    } else {
        format!("in {amount} {unit}{plural}")
    }
}

/// A message timestamp in local time: `2:03 PM` today, `Yesterday at
/// 2:03 PM`, otherwise the date and time (24-hour when so set).
pub(crate) fn format_time(iso: &str) -> String {
    let Some(time) = local_time(iso) else {
        return String::new();
    };
    let clock = clock_of(&time, false);
    let Ok(now) = glib::DateTime::now_local() else {
        return clock;
    };
    let day = |time: &glib::DateTime| (time.year(), time.day_of_year());
    if day(&time) == day(&now) {
        clock
    } else if now
        .add_days(-1)
        .is_ok_and(|yesterday| day(&yesterday) == day(&time))
    {
        format!("Yesterday at {clock}")
    } else {
        let date = time.format("%x").map(String::from).unwrap_or_default();
        format!("{date} {clock}")
    }
}

pub(crate) fn clock_time(iso: &str) -> String {
    local_time(iso)
        .map(|time| clock_of(&time, false))
        .unwrap_or_default()
}

/// `18 November 2026`, for the divider between days.
pub(crate) fn long_date(iso: &str) -> String {
    local_time(iso)
        .and_then(|time| time.format("%-d %B %Y").ok())
        .map(|text| text.trim().to_owned())
        .unwrap_or_default()
}

/// Invite codes from any `discord.gg/…` or `discord.com/invite/…` link in text.
fn invite_codes(content: &str) -> Vec<String> {
    static INVITE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:discord\.gg|discord(?:app)?\.com/invite)/([A-Za-z0-9-]+)")
            .expect("a valid invite regex")
    });
    INVITE
        .captures_iter(content)
        .filter_map(|caps| caps.get(1).map(|m| m.as_str().to_owned()))
        .collect()
}

/// Links in `content` to media hosted on Discord's CDN
/// (`cdn.discordapp.com` / `media.discordapp.net` attachments) that the client
/// can show itself. Discord does not always unfurl these (signed
/// `cdn.discordapp.com/attachments/...` links, as favourites taken from an
/// uploaded GIF hold, get no embed at all).
pub(crate) fn discord_media_links(content: &str) -> Vec<String> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"https://(?:cdn\.discordapp\.com|media\.discordapp\.net)/(?:ephemeral-)?attachments/[^\s<>]+",
        )
        .expect("a valid media link regex")
    });
    LINK.find_iter(content)
        .map(|m| m.as_str().to_owned())
        .filter(|url| link_media_kind(url).is_some())
        .collect()
}

pub(crate) use kc_app::links::{is_gif_host, same_link};

/// What a Discord media link points at, from its file extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkMedia {
    Gif,
    Image,
    Video,
}

pub(crate) fn link_media_kind(url: &str) -> Option<LinkMedia> {
    let path = url.split(['?', '#']).next()?.to_ascii_lowercase();
    let extension = path.rsplit_once('.')?.1;
    match extension {
        "gif" => Some(LinkMedia::Gif),
        "png" | "jpg" | "jpeg" | "webp" | "avif" => Some(LinkMedia::Image),
        "mp4" | "webm" | "mov" | "m4v" => Some(LinkMedia::Video),
        _ => None,
    }
}

/// "Est. Nov 2026" from a guild's creation time (encoded in its id).
fn established(guild_id: Snowflake) -> String {
    let seconds = (guild_id.timestamp() / 1000) as i64;
    glib::DateTime::from_unix_local(seconds)
        .ok()
        .and_then(|date| date.format("%b %Y").ok())
        .map(|when| format!("Est. {when}"))
        .unwrap_or_default()
}

/// A value that changes when the local calendar day does.
pub(crate) fn day_key(iso: &str) -> i32 {
    local_time(iso).map_or(0, |time| time.year() * 1000 + time.day_of_year())
}

/// Whole minutes from `start` to `end` (ISO 8601 times), if both read.
pub(crate) fn minutes_between(start: &str, end: &str) -> Option<i64> {
    let start = glib::DateTime::from_iso8601(start, None).ok()?;
    let end = glib::DateTime::from_iso8601(end, None).ok()?;
    Some(end.difference(&start).as_minutes())
}

/// "a few seconds", "1 minute", "2 hours".
pub(crate) fn call_length(minutes: i64) -> String {
    match minutes {
        ..1 => "a few seconds".to_owned(),
        1 => "a minute".to_owned(),
        2..60 => format!("{minutes} minutes"),
        60..120 => "an hour".to_owned(),
        _ => format!("{} hours", minutes / 60),
    }
}

fn local_time(iso: &str) -> Option<glib::DateTime> {
    glib::DateTime::from_iso8601(iso, None)
        .ok()?
        .to_local()
        .ok()
}

/// Display size for media of the given pixel dimensions.
/// Shows the first frame of the local video at `uri` (`file://…`) in
/// `picture`. The stream prerolls to it without playing; the frame is
/// kept as a still and the stream (with its decoder) let go.
fn local_video_poster(picture: &gtk::Picture, uri: &str) {
    let Some(path) = crate::images::local_path(uri).filter(|path| path.exists()) else {
        return;
    };
    let picture = picture.downgrade();
    crate::platform::when_media_ready(move || {
        if let Some(picture) = picture.upgrade()
            && kc_media::init().is_ok()
        {
            poster_of(&picture, &path);
        }
    });
}

pub(crate) fn poster_of(picture: &gtk::Picture, path: &std::path::Path) {
    // Not GTK's own media file: its decoders can end the program (see
    // `kc_media::decode_safely`).
    let Some(media) = glib::filename_to_uri(path, None)
        .ok()
        .and_then(|uri| crate::media_stream::UriStream::new(&[uri.into()]))
    else {
        return;
    };
    media.set_muted(true);
    // The media file keeps itself (through this handler) until a frame or
    // an error arrives; then the cycle is broken.
    let keep = Rc::new(std::cell::RefCell::new(Some(media.clone())));
    let target = picture.downgrade();
    let held = keep.clone();
    media.connect_invalidate_contents(move |media| {
        // Nothing is drawn before.
        if media.intrinsic_width() <= 0 || !media.is_prepared() {
            return;
        }
        if let Some(picture) = target.upgrade()
            && picture.paintable().is_none()
        {
            picture.set_paintable(Some(&media.current_image()));
        }
        let held = held.clone();
        glib::idle_add_local_once(move || drop(held.take()));
    });
    media.connect_error_notify(move |_| {
        let keep = keep.clone();
        glib::idle_add_local_once(move || drop(keep.take()));
    });
}

fn fit(width: u32, height: u32) -> (i32, i32) {
    fit_in(width, height, MEDIA_MOST)
}

/// The size of media in a box of `most`: never enlarged.
fn fit_in(width: u32, height: u32, most: (u32, u32)) -> (i32, i32) {
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = (f64::from(most.0) / width)
        .min(f64::from(most.1) / height)
        .min(1.0);
    (
        (width * scale).round().max(16.0) as i32,
        (height * scale).round().max(16.0) as i32,
    )
}

/// The size at which media covers a tile, at its own aspect and never
/// larger than it is.
fn cover(width: u32, height: u32, tile: (i32, i32)) -> (i32, i32) {
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = (f64::from(tile.0) / width).max(f64::from(tile.1) / height).min(1.0);
    ((width * scale).ceil().max(1.0) as i32, (height * scale).ceil().max(1.0) as i32)
}

/// Marks where a link starts and ends in markup put into a text view.
const LINK_OPEN: char = '\u{e000}';
const LINK_CLOSE: char = '\u{e001}';

/// Text buffers do not take `<a>`: each anchor becomes a span (underlined
/// for web links) bracketed by [`LINK_OPEN`]/[`LINK_CLOSE`], and its target
/// is returned in order.
fn mark_anchors(markup: &str) -> (String, Vec<String>) {
    let markup = markup.replace([LINK_OPEN, LINK_CLOSE], "");
    let mut out = String::with_capacity(markup.len());
    let mut uris = Vec::new();
    let mut rest = markup.as_str();
    while let Some(start) = rest.find("<a href=\"") {
        out.push_str(&rest[..start]);
        let after = &rest[start + "<a href=\"".len()..];
        let Some(end) = after.find("\">") else {
            rest = "";
            break;
        };
        let uri = unescape_markup(&after[..end]);
        out.push_str(if uri.starts_with("http") {
            "<span underline=\"single\">"
        } else {
            "<span>"
        });
        out.push(LINK_OPEN);
        uris.push(uri);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    (out.replace("</a>", &format!("{LINK_CLOSE}</span>")), uris)
}

fn unescape_markup(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The links in a text view, as tags over their text.
type Links = RefCell<Vec<(gtk::TextTag, String)>>;

const LINKS_KEY: &str = "kc-text-links";

/// The link at a place in a text view made by [`AppState::emoji_text`].
pub(crate) fn text_link_at(view: &gtk::TextView, x: f64, y: f64) -> Option<String> {
    // SAFETY: always stored as `Rc<Links>` under this key.
    let links = unsafe { view.data::<Rc<Links>>(LINKS_KEY).map(|links| links.as_ref().clone()) }?;
    link_at(view.downcast_ref()?, &links, x, y)
}

/// Appends `markup` to `buffer`, its links tagged and listed in `links`.
fn insert_linked_markup(buffer: &gtk::TextBuffer, markup: &str, links: &Links) {
    let (markup, uris) = mark_anchors(markup);
    let start = buffer.end_iter().offset();
    buffer.insert_markup(&mut buffer.end_iter(), &markup);
    if uris.is_empty() {
        return;
    }
    let text = buffer.text(&buffer.iter_at_offset(start), &buffer.end_iter(), true);
    // Where the markers are, and the ranges they bound once removed.
    let mut markers = Vec::new();
    let mut open = Vec::new();
    let mut ranges = Vec::new();
    let mut opened = 0;
    for (index, c) in text.chars().enumerate() {
        let index = index as i32;
        if c == LINK_OPEN {
            open.push((opened, index - markers.len() as i32));
            opened += 1;
            markers.push(index);
        } else if c == LINK_CLOSE {
            if let Some((nth, from)) = open.pop() {
                ranges.push((nth, from, index - markers.len() as i32));
            }
            markers.push(index);
        }
    }
    for &index in markers.iter().rev() {
        let at = start + index;
        buffer.delete(
            &mut buffer.iter_at_offset(at),
            &mut buffer.iter_at_offset(at + 1),
        );
    }
    for (nth, from, to) in ranges {
        let Some(uri) = uris.get(nth) else {
            continue;
        };
        let Some(tag) = buffer.create_tag(None, &[]) else {
            continue;
        };
        if uri.starts_with("http") {
            tag.set_foreground_rgba(Some(&adw::StyleManager::default().accent_color_rgba()));
        }
        buffer.apply_tag(
            &tag,
            &buffer.iter_at_offset(start + from),
            &buffer.iter_at_offset(start + to),
        );
        links.borrow_mut().push((tag, uri.clone()));
    }
}

/// The link under a point of a text view, if any.
fn link_at(view: &gtk::TextView, links: &Links, x: f64, y: f64) -> Option<String> {
    let (x, y) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
    let iter = view.iter_at_location(x, y)?;
    let links = links.borrow();
    iter.tags().iter().find_map(|tag| {
        links
            .iter()
            .find(|(link, _)| link == tag)
            .map(|(_, uri)| uri.clone())
    })
}

/// A message split at its code blocks.
enum CodeSegment {
    Prose(Vec<Piece>),
    Code { code: String, language: Option<String> },
}

/// The message as prose and code blocks in order, or `None` when it has no
/// code block (or a spoilered one, which stays inline to stay hidden).
fn split_code_blocks(pieces: &[Piece]) -> Option<Vec<CodeSegment>> {
    let is_block = |piece: &Piece| matches!(piece, Piece::Text { style, .. } if style.code_block);
    if !pieces.iter().any(is_block)
        || pieces.iter().any(|piece| matches!(piece, Piece::Text { style, .. } if style.code_block && style.spoiler))
    {
        return None;
    }
    let mut segments = Vec::new();
    let mut prose: Vec<Piece> = Vec::new();
    let flush = |prose: &mut Vec<Piece>, segments: &mut Vec<CodeSegment>| {
        let mut taken = std::mem::take(prose);
        // The line breaks around a block belong to the block's layout (and
        // can be spread over pieces, some left empty).
        while let Some(Piece::Text { text, .. }) = taken.first_mut() {
            *text = text.trim_start_matches('\n').to_owned();
            if !text.is_empty() {
                break;
            }
            taken.remove(0);
        }
        while let Some(Piece::Text { text, .. }) = taken.last_mut() {
            *text = text.trim_end_matches('\n').to_owned();
            if !text.is_empty() {
                break;
            }
            taken.pop();
        }
        let blank = taken.iter().all(|piece| matches!(piece, Piece::Text { text, .. } if text.trim().is_empty()));
        if !blank {
            segments.push(CodeSegment::Prose(taken));
        }
    };
    for piece in pieces {
        match piece {
            Piece::Text { text, style } if style.code_block => {
                flush(&mut prose, &mut segments);
                segments.push(CodeSegment::Code { code: text.clone(), language: style.language.clone() });
            }
            other => prose.push(other.clone()),
        }
    }
    flush(&mut prose, &mut segments);
    Some(segments)
}

/// Tells long text that it is never narrower than a few letters. To find out,
/// GTK lays all of it out with a line break wherever one can be: that took
/// 1.3 of the 1.5 ms of a message of three lines. Short text keeps its own
/// width, which cards and fields are made to fit.
pub(crate) fn wrap_cheaply(text: &gtk::Label) {
    const LEAST: i32 = 10;
    if text.text().lines().any(|line| line.chars().nth(3 * LEAST as usize).is_some()) {
        text.set_width_chars(LEAST);
    }
}

/// A fenced code block: monospace on a darker block, highlighted for its
/// language (about 200 known; others show plain), the language named above.
fn code_block(code: &str, language: Option<&str>) -> gtk::Widget {
    let block = gtk::Box::new(gtk::Orientation::Vertical, 2);
    block.add_css_class("kc-codeblock");
    let dark = adw::StyleManager::default().is_dark();
    // A language whose rules are not compiled yet would hold the window
    // while they are: shown plain now, coloured in from a worker thread.
    let known = language.is_some_and(|language| crate::code::syntax_for(language).is_some());
    let later = known && language.is_some_and(|language| !crate::code::ready(language));
    let highlighted = match language {
        Some(language) if !later => crate::code::highlight(code, language, dark),
        _ => None,
    };
    if let Some(language) = language.filter(|_| highlighted.is_some() || later) {
        let tag = gtk::Label::new(Some(language));
        tag.add_css_class("kc-code-language");
        tag.set_xalign(0.0);
        block.append(&tag);
    }
    let text = gtk::Label::new(None);
    // Part of the message's text, for selecting across messages.
    text.add_css_class("kc-message-text");
    text.add_css_class("kc-code-text");
    text.set_xalign(0.0);
    text.set_wrap(true);
    text.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    text.set_selectable(true);
    match highlighted {
        Some(markup) => text.set_markup(&markup),
        None => text.set_text(code),
    }
    wrap_cheaply(&text);
    if later && let Some(language) = language {
        let (code, language, label) = (code.to_owned(), language.to_owned(), text.downgrade());
        glib::MainContext::default().spawn_local(async move {
            let markup = gtk::gio::spawn_blocking(move || crate::code::highlight(&code, &language, dark)).await;
            if let (Ok(Some(markup)), Some(label)) = (markup, label.upgrade()) {
                label.set_markup(&markup);
            }
        });
    }
    block.append(&text);
    block.upcast()
}

/// Whether any (non-code) text in `pieces` has an emoji drawn in Discord's art.
fn has_discord_emoji(pieces: &[Piece]) -> bool {
    crate::discord_emoji::active()
        && pieces.iter().any(|piece| {
            matches!(piece, Piece::Text { text, style }
                if !style.code && !style.code_block && crate::discord_emoji::contains_emoji(text))
        })
}

impl AppState {
    /// Formatted message text. Returns `None` for empty content.
    pub(crate) fn text_widget(
        self: &Rc<Self>,
        content: &str,
        guild: Option<Snowflake>,
        state: &State,
    ) -> Option<gtk::Widget> {
        if content.trim().is_empty() {
            return None;
        }
        let pieces = rich::parse(content);
        let resolver = StateResolver { state, guild };

        if rich::is_emoji_only(&pieces) {
            return Some(self.jumbo_emoji(&pieces));
        }
        // Code blocks are blocks of their own between the prose.
        if let Some(segments) = split_code_blocks(&pieces) {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
            for segment in segments {
                let widget = match segment {
                    CodeSegment::Prose(pieces) => self.prose_widget(pieces, guild, &resolver),
                    CodeSegment::Code { code, language } => code_block(&code, language.as_deref()),
                };
                column.append(&widget);
            }
            return Some(column.upcast());
        }
        Some(self.prose_widget(pieces, guild, &resolver))
    }

    /// Formatted text without code blocks: a label, or a text view when it
    /// has emoji drawn as images.
    fn prose_widget(
        self: &Rc<Self>,
        pieces: Vec<Piece>,
        guild: Option<Snowflake>,
        resolver: &StateResolver,
    ) -> gtk::Widget {
        if rich::has_custom_emoji(&pieces) || has_discord_emoji(&pieces) {
            return self.emoji_text(pieces, guild, resolver);
        }

        let text = gtk::Label::new(None);
        // The message's text, for selecting across messages.
        text.add_css_class("kc-message-text");
        text.set_xalign(0.0);
        text.set_wrap(true);
        text.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        text.set_selectable(true);
        text.set_markup(&rich::to_markup(&pieces, resolver, false));
        wrap_cheaply(&text);
        let app = self.clone();
        text.connect_activate_link(move |text, uri| {
            if uri == "kubecord://spoiler" {
                // Reveal: render again with spoilers shown.
                if let Some(markup) = app.with_session(|session| {
                    session.store.read(|state| {
                        rich::to_markup(&pieces, &StateResolver { state, guild }, true)
                    })
                }) {
                    text.set_markup(&markup);
                }
            } else {
                app.activate_link(uri, text.upcast_ref());
            }
            glib::Propagation::Stop
        });
        text.upcast()
    }

    /// Handles a link clicked in message text.
    pub(crate) fn activate_link(self: &Rc<Self>, uri: &str, anchor: &gtk::Widget) {
        if let Some(id) = uri
            .strip_prefix("kubecord://user/")
            .and_then(|id| id.parse::<Snowflake>().ok())
        {
            self.show_profile(id, anchor);
        } else if let Some(id) = uri
            .strip_prefix("kubecord://channel/")
            .and_then(|id| id.parse::<Snowflake>().ok())
        {
            let channel = self.with_session(|session| {
                session.store.read(|state| state.channels.get(&id).cloned())
            });
            if let Some(channel) = channel.flatten() {
                self.open_channel(channel);
            }
        } else if uri.starts_with("http://") || uri.starts_with("https://") {
            open_uri(Some(self.window.upcast_ref()), uri);
        }
    }

    /// A message made only of emoji is shown large.
    fn jumbo_emoji(self: &Rc<Self>, pieces: &[Piece]) -> gtk::Widget {
        let wrap = adw::WrapBox::new();
        wrap.set_child_spacing(4);
        wrap.set_line_spacing(4);
        for piece in pieces {
            match piece {
                Piece::Emoji { id, name, .. } => {
                    let image = gtk::Image::new();
                    image.set_pixel_size(JUMBO_EMOJI);
                    image.set_tooltip_text(Some(&format!(":{name}:")));
                    self.images
                        .set_image(&image, &cdn::emoji(*id, false, JUMBO_EMOJI as u32 * 2));
                    wrap.append(&image);
                }
                Piece::Text { text, .. } => {
                    for segment in crate::discord_emoji::split(text) {
                        let text = match segment {
                            Segment::Emoji(emoji) => {
                                if let Some(image) =
                                    crate::discord_emoji::image(&emoji, JUMBO_EMOJI)
                                {
                                    wrap.append(&image);
                                    continue;
                                }
                                emoji
                            }
                            Segment::Text(text) => text,
                        };
                        let text = text.trim();
                        if !text.is_empty() {
                            let emoji = gtk::Label::new(Some(text));
                            emoji.add_css_class("kc-jumbo");
                            emoji.set_selectable(true);
                            wrap.append(&emoji);
                        }
                    }
                }
                _ => {}
            }
        }
        wrap.upcast()
    }

    /// Text with emoji images inline (custom ones, and Unicode ones in
    /// Discord's art). Labels cannot embed widgets, so this uses a read-only
    /// text view with the images at child anchors; links stay clickable, and
    /// spoilers stay hidden until clicked.
    fn emoji_text(
        self: &Rc<Self>,
        pieces: Vec<Piece>,
        guild: Option<Snowflake>,
        resolver: &StateResolver,
    ) -> gtk::Widget {
        let view = crate::rich_text::RichText::new();
        view.set_editable(false);
        view.set_cursor_visible(false);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.add_css_class("kc-rich");
        view.add_css_class("kc-message-text");
        let links: Rc<Links> = Rc::default();
        let pieces = Rc::new(pieces);
        let emoji_texts: Rc<EmojiTexts> = Rc::default();
        self.fill_emoji_text(view.upcast_ref(), &pieces, resolver, false, &links, &emoji_texts);
        // For copying a selection across messages, which reaches this view.
        EMOJI_TEXTS.with_borrow_mut(|views| {
            views.retain(|(view, _)| view.upgrade().is_some());
            views.push((view.upcast_ref::<gtk::TextView>().downgrade(), emoji_texts.clone()));
        });
        // SAFETY: see `text_link_at`.
        unsafe { view.set_data(LINKS_KEY, links.clone()) };
        // Copying gives each emoji image as text (the emoji, or `:name:`),
        // not the blank a text view gives an embedded widget.
        let texts = emoji_texts.clone();
        view.connect_copy_clipboard(move |view| {
            view.stop_signal_emission_by_name("copy-clipboard");
            let buffer = view.buffer();
            if let Some((start, end)) = buffer.selection_bounds() {
                view.clipboard().set_text(&text_with_emoji(&start, &end, &texts));
            }
        });

        let click = gtk::GestureClick::new();
        click.set_button(gtk::gdk::BUTTON_PRIMARY);
        let app = self.clone();
        let target = links.clone();
        click.connect_released(move |gesture, _, x, y| {
            let Some(view) = gesture.widget().and_downcast::<gtk::TextView>() else {
                return;
            };
            // A drag selecting text is not a click on a link.
            if view.buffer().has_selection() {
                return;
            }
            let Some(uri) = link_at(&view, &target, x, y) else {
                return;
            };
            if uri == "kubecord://spoiler" {
                app.with_session(|session| {
                    session.store.read(|state| {
                        let resolver = StateResolver { state, guild };
                        app.fill_emoji_text(&view, &pieces, &resolver, true, &target, &emoji_texts);
                    })
                });
            } else {
                app.activate_link(&uri, view.upcast_ref());
            }
        });
        view.add_controller(click);

        let motion = gtk::EventControllerMotion::new();
        let hover = links.clone();
        motion.connect_motion(move |motion, x, y| {
            let Some(view) = motion.widget().and_downcast::<gtk::TextView>() else {
                return;
            };
            let over = link_at(&view, &hover, x, y).is_some();
            view.set_cursor_from_name(Some(if over { "pointer" } else { "text" }));
        });
        view.add_controller(motion);
        view.upcast()
    }

    /// (Re)fills an [`AppState::emoji_text`] view.
    fn fill_emoji_text(
        self: &Rc<Self>,
        view: &gtk::TextView,
        pieces: &[Piece],
        resolver: &StateResolver,
        revealed: bool,
        links: &Links,
        emoji_texts: &EmojiTexts,
    ) {
        // The pictures shown before go with their text.
        view.buffer().set_text("");
        emoji_texts.borrow_mut().clear();
        links.borrow_mut().clear();
        // Put together before the view has it: in a view, each piece that
        // came had the whole text laid out again, over a millisecond in all.
        let buffer = gtk::TextBuffer::new(None);
        let images = RefCell::new(Vec::new());

        let mut run: Vec<Piece> = Vec::new();
        let flush = |run: &mut Vec<Piece>| {
            if !run.is_empty() {
                insert_linked_markup(&buffer, &rich::to_markup(run, resolver, revealed), links);
                run.clear();
            }
        };
        let place = |run: &mut Vec<Piece>, image: &gtk::Image, text: String| {
            flush(run);
            // As large as the line is high (from the style), not taller.
            image.set_pixel_size(-1);
            image.add_css_class("kc-inline-emoji");
            let anchor = buffer.create_child_anchor(&mut buffer.end_iter());
            images.borrow_mut().push((image.clone(), anchor.clone()));
            emoji_texts.borrow_mut().push((anchor, text));
        };
        for piece in pieces {
            match piece {
                Piece::Emoji { id, name, .. } => {
                    let image = gtk::Image::new();
                    image.set_tooltip_text(Some(&format!(":{name}:")));
                    self.images
                        .set_image(&image, &crate::sharp::sharp(&cdn::emoji(*id, false, 48), INLINE_EMOJI));
                    place(&mut run, &image, format!(":{name}:"));
                }
                // Code keeps its characters; a hidden spoiler keeps its
                // emoji under the cover too.
                Piece::Text { text, style }
                    if !style.code && !style.code_block && (revealed || !style.spoiler) =>
                {
                    for segment in crate::discord_emoji::split(text) {
                        match segment {
                            Segment::Emoji(emoji) => {
                                match crate::discord_emoji::image(&emoji, INLINE_EMOJI) {
                                    Some(image) => place(&mut run, &image, emoji.clone()),
                                    None => run.push(Piece::Text {
                                        text: emoji,
                                        style: style.clone(),
                                    }),
                                }
                            }
                            Segment::Text(text) => run.push(Piece::Text {
                                text,
                                style: style.clone(),
                            }),
                        }
                    }
                }
                other => run.push(other.clone()),
            }
        }
        flush(&mut run);
        view.set_buffer(Some(&buffer));
        for (image, anchor) in images.into_inner() {
            view.add_child_at_anchor(&image, &anchor);
        }
    }

    /// A message's attachments, in order. Two or more pictures and videos
    /// share one mosaic, where the first of them would be.
    pub(crate) fn attachment_widgets(self: &Rc<Self>, attachments: &[Attachment]) -> Vec<gtk::Widget> {
        let size = |attachment: &Attachment| {
            let visual = !attachment.is_voice_message() && (attachment.is_image() || attachment.is_video());
            visual.then_some(attachment.width.zip(attachment.height)).flatten()
        };
        let sizes: Vec<(u32, u32)> = attachments.iter().filter_map(size).collect();
        if sizes.len() < 2 {
            return attachments.iter().map(|attachment| self.attachment_widget(attachment)).collect();
        }
        let (places, _) = kc_state::mosaic::arrange(&sizes, crate::mosaic::WIDTH);
        let mut places = places.into_iter();
        let mut tiles = Vec::with_capacity(sizes.len());
        let mut widgets = Vec::new();
        let mut at = None;
        for attachment in attachments {
            if let (Some(size), Some(place)) = (size(attachment), size(attachment).and_then(|_| places.next())) {
                at.get_or_insert(widgets.len());
                tiles.push((self.attachment_tile(attachment, Some((place.width, place.height))), size));
            } else {
                widgets.push(self.attachment_widget(attachment));
            }
        }
        let mosaic = max_width(&crate::mosaic::Mosaic::new(tiles), crate::mosaic::WIDTH);
        widgets.insert(at.unwrap_or(0), mosaic.upcast());
        widgets
    }

    /// An image, video poster, audio or file card for one attachment.
    pub(crate) fn attachment_widget(self: &Rc<Self>, attachment: &Attachment) -> gtk::Widget {
        self.attachment_tile(attachment, None)
    }

    /// [`Self::attachment_widget`], or with `tile` (its usual size there)
    /// a picture that fills its place in a mosaic.
    fn attachment_tile(self: &Rc<Self>, attachment: &Attachment, tile: Option<(i32, i32)>) -> gtk::Widget {
        if attachment.is_voice_message() {
            return self.voice_message_widget(attachment);
        }
        let visual = attachment.is_image() || attachment.is_video();
        if let (true, Some(width), Some(height)) = (visual, attachment.width, attachment.height) {
            let still = if attachment.proxy_url.is_empty() {
                &attachment.url
            } else {
                &attachment.proxy_url
            };
            return self.media_preview(Media {
                still,
                target: &attachment.url,
                width,
                height,
                in_card: false,
                kind: if attachment.is_video() {
                    // Play the original file (not the transcoded proxy) in-app.
                    let file_url = if attachment.url.is_empty() {
                        attachment.proxy_url.clone()
                    } else {
                        attachment.url.clone()
                    };
                    MediaKind::Video {
                        file_url: Some(file_url),
                        web: None,
                    }
                } else if attachment.is_gif() {
                    MediaKind::AnimatedGif
                } else {
                    MediaKind::Image
                },
                spoiler: attachment.is_spoiler(),
                description: attachment.description.as_deref(),
                // Only a real GIF attachment can be favourited.
                favorite: attachment.is_gif().then_some(FavoriteTarget {
                    url: &attachment.url,
                    width,
                    height,
                }),
            }, tile);
        }

        let card = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        card.add_css_class("kc-file");
        card.set_halign(gtk::Align::Start);
        let icon = gtk::Image::from_icon_name(if attachment.is_audio() {
            "audio-x-generic-symbolic"
        } else {
            "text-x-generic-symbolic"
        });
        icon.set_pixel_size(28);
        icon.set_valign(gtk::Align::Center);
        card.append(&icon);

        // Filename and size, left-aligned, taking the slack so the download
        // button is pushed to the right edge of the card.
        let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        text.set_halign(gtk::Align::Start);
        text.set_valign(gtk::Align::Center);
        text.set_hexpand(true);
        let name = gtk::LinkButton::with_label(&attachment.url, &attachment.filename);
        name.set_halign(gtk::Align::Start);
        name.add_css_class("flat");
        if let Some(label) = name.child().and_downcast::<gtk::Label>() {
            label.set_xalign(0.0);
        }
        text.append(&name);
        let size = label(&format_size(attachment.size), &["caption", "dim-label"]);
        size.set_halign(gtk::Align::Start);
        size.set_xalign(0.0);
        text.append(&size);
        card.append(&text);

        // A text file can be read here; its name is a link like any other's.
        if crate::text_pieces::is_text(&attachment.filename, attachment.content_type.as_deref()) {
            let view = icon_button(first_icon(&["zoom-in-symbolic", "system-search-symbolic", "edit-find-symbolic"]), "View");
            view.add_css_class("kc-view-text");
            view.set_valign(gtk::Align::Center);
            let (app, file) = (Rc::downgrade(self), attachment.clone());
            view.connect_clicked(move |_| {
                if let Some(app) = app.upgrade() {
                    app.open_text_file(&file);
                }
            });
            card.append(&view);
        }

        // A Download button saves the file wherever the user chooses.
        let download = icon_button(
            first_icon(&["folder-download-symbolic", "document-save-symbolic"]),
            "Download",
        );
        download.add_css_class("kc-download");
        download.set_valign(gtk::Align::Center);
        let app = self.clone();
        let url = if attachment.url.is_empty() {
            attachment.proxy_url.clone()
        } else {
            attachment.url.clone()
        };
        let filename = attachment.filename.clone();
        download.connect_clicked(move |_| {
            app.download_attachment(&url, &filename);
        });
        card.append(&download);
        if attachment.is_audio() {
            // Its player goes below, in the same card.
            card.remove_css_class("kc-file");
            let whole = gtk::Box::new(gtk::Orientation::Vertical, 4);
            whole.add_css_class("kc-file");
            whole.set_halign(gtk::Align::Start);
            card.set_halign(gtk::Align::Fill);
            whole.append(&card);
            whole.append(&self.audio_player(attachment));
            return whole.upcast();
        }
        card.upcast()
    }

    /// Opens a save dialog for an attachment and, once a destination is
    /// chosen, downloads the file there (reusing the cache download helper),
    /// reporting success or failure in the status line.
    pub(crate) fn download_attachment(self: &Rc<Self>, url: &str, filename: &str) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Save Attachment");
        dialog.set_initial_name(Some(filename));
        let app = self.clone();
        let url = url.to_owned();
        let filename = filename.to_owned();
        crate::file_picker::save(&dialog, Some(&self.window),
            move |result| {
                let Ok(destination) = result else {
                    // The user cancelled the dialog.
                    return;
                };
                // The file extension lets the cache helper name its copy; it
                // does not affect the saved file.
                let extension = filename
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_owned())
                    .unwrap_or_else(|| "bin".to_owned());
                let app = app.clone();
                let name = filename.clone();
                let images = app.images.clone();
                images.file(&url, &extension, move |path| {
                    let Some(path) = path else {
                        app.set_status(&format!("Could not download {name}"));
                        return;
                    };
                    // Copy the cached download to the chosen destination.
                    let source = gtk::gio::File::for_path(&path);
                    match source.copy(
                        &destination,
                        gtk::gio::FileCopyFlags::OVERWRITE,
                        gtk::gio::Cancellable::NONE,
                        None,
                    ) {
                        Ok(()) => app.set_status(&format!("Saved {name}")),
                        Err(error) => app.set_status(&format!("Could not save {name}: {error}")),
                    }
                });
            },
        );
    }

    /// Invite cards for any `discord.gg/…` links in `content`. Discord does not
    /// embed invites server-side for user clients, so the client resolves them.
    /// `place` is the message they are under (reported when one is joined).
    pub(crate) fn invite_cards(
        self: &Rc<Self>,
        content: &str,
        place: Option<kc_http::client::InviteFrom<'static>>,
    ) -> Vec<gtk::Widget> {
        let mut seen = std::collections::HashSet::new();
        invite_codes(content)
            .into_iter()
            .filter(|code| seen.insert(code.clone()))
            .map(|code| self.invite_card(&code, place))
            .collect()
    }

    /// One invite card: fills from cache, or shows a spinner while it resolves.
    fn invite_card(self: &Rc<Self>, code: &str, place: Option<kc_http::client::InviteFrom<'static>>) -> gtk::Widget {
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 8);
        frame.add_css_class("kc-invite");

        if let Some(cached) = INVITE_CACHE.with_borrow(|cache| cache.get(code).cloned()) {
            self.fill_invite_card(&frame, code, cached.as_ref(), place);
            return max_width(&frame, INVITE_WIDTH).upcast();
        }

        let spinner = crate::widgets::loader(24);
        spinner.set_margin_top(12);
        spinner.set_margin_bottom(12);
        frame.append(&spinner);

        let Some((_, http, _)) = self.active() else {
            return max_width(&frame, INVITE_WIDTH).upcast();
        };
        let code = code.to_owned();
        let request_code = code.clone();
        let frame_weak = frame.downgrade();
        crate::video_setup::spawn_local(
            self,
            async move { http.resolve_invite(&request_code).await.map_err(|_| ()) },
            move |app, result| {
                let resolved = result.ok().map(|invite| ResolvedInvite {
                    guild_id: invite.guild.as_ref().map(|g| g.id).unwrap_or_default(),
                    name: invite
                        .guild
                        .as_ref()
                        .and_then(|g| g.name.clone())
                        .unwrap_or_else(|| "Unknown Server".to_owned()),
                    icon: invite.guild.as_ref().and_then(|g| g.icon.clone()),
                    members: invite.approximate_member_count,
                    online: invite.approximate_presence_count,
                });
                INVITE_CACHE.with_borrow_mut(|cache| {
                    cache.insert(code.clone(), resolved.clone());
                });
                if let Some(frame) = frame_weak.upgrade() {
                    while let Some(child) = frame.first_child() {
                        frame.remove(&child);
                    }
                    app.fill_invite_card(&frame, &code, resolved.as_ref(), place);
                }
            },
        );
        max_width(&frame, INVITE_WIDTH).upcast()
    }

    /// Populates (or, on `None`, marks invalid) an invite card frame.
    fn fill_invite_card(
        self: &Rc<Self>,
        frame: &gtk::Box,
        code: &str,
        info: Option<&ResolvedInvite>,
        place: Option<kc_http::client::InviteFrom<'static>>,
    ) {
        let Some(info) = info else {
            frame.append(&label("Invalid or expired invite", &["dim-label"]));
            return;
        };

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let icon = info
            .icon
            .as_ref()
            .map(|hash| cdn::guild_icon(info.guild_id, hash, 96));
        row.append(&self.images.avatar(48, &info.name, icon.as_deref()));

        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_valign(gtk::Align::Center);
        text.append(&label(&info.name, &["heading"]));
        let counts = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        // The status dots default to bottom-aligned; centre them with the text.
        let online_dot = status_dot("online");
        online_dot.set_valign(gtk::Align::Center);
        counts.append(&online_dot);
        counts.append(&label(
            &format!("{} Online", info.online),
            &["caption", "dim-label"],
        ));
        let offline_dot = status_dot("offline");
        offline_dot.set_valign(gtk::Align::Center);
        counts.append(&offline_dot);
        counts.append(&label(
            &format!("{} Members", info.members),
            &["caption", "dim-label"],
        ));
        text.append(&counts);
        let est = established(info.guild_id);
        if !est.is_empty() {
            text.append(&label(&est, &["caption", "dim-label"]));
        }
        row.append(&text);
        frame.append(&row);

        // "Go to Server" when already a member, else "Join".
        let member = self
            .with_session(|session| {
                session
                    .store
                    .read(|state| state.guilds.contains_key(&info.guild_id))
            })
            .unwrap_or(false);
        let button = gtk::Button::with_label(if member { "Go to Server" } else { "Join" });
        button.add_css_class("suggested-action");
        button.set_hexpand(true);
        let app = self.clone();
        let guild_id = info.guild_id;
        let code = code.to_owned();
        button.connect_clicked(move |_| {
            if member {
                app.select_guild(guild_id);
            } else if let Some(place) = place {
                // The card already looked the invite up: accepted straight
                // away, saying it came from this card, as the web client does.
                app.join_server_from_card(&code, place);
            } else {
                app.join_server(&code);
            }
        });
        frame.append(&button);
    }

    /// Shows a Discord-hosted media link Discord did not unfurl: a GIF
    /// animates, an image shows, a video gets a play card. The size is not
    /// known until the image arrives, so the picture takes its fitted size
    /// from the first frame.
    pub(crate) fn link_media_widget(self: &Rc<Self>, url: &str) -> Option<gtk::Widget> {
        let kind = link_media_kind(url)?;
        if kind == LinkMedia::Video {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.add_css_class("kc-file");
            row.set_halign(gtk::Align::Start);
            let play = gtk::Button::from_icon_name("media-playback-start-symbolic");
            play.add_css_class("circular");
            play.set_valign(gtk::Align::Center);
            play.set_tooltip_text(Some("Play"));
            let name = url
                .split(['?', '#'])
                .next()
                .and_then(|path| path.rsplit('/').next())
                .unwrap_or("Video")
                .to_owned();
            row.append(&play);
            row.append(&label(&name, &[]));
            let links = crate::media_menu::MediaLinks {
                link: url.to_owned(),
                file: Some(url.to_owned()),
                kind: crate::media_menu::MediaType::Video,
            };
            crate::media_overlay::mark_item(
                &row,
                crate::media_overlay::MediaItem {
                    kind: crate::media_overlay::ItemKind::Video,
                    url: url.to_owned(),
                    preview: String::new(),
                    size: None,
                    links: links.clone(),
                    hidden: None,
                },
            );
            let app = self.clone();
            let target = url.to_owned();
            let frame = row.downgrade();
            play.connect_clicked(move |_| {
                let opened = app.media_in_window()
                    && frame.upgrade().is_some_and(|frame| app.open_media_overlay(frame.upcast_ref()));
                if !opened {
                    app.show_video(&target, "");
                }
            });
            self.attach_media_menu(&row, links);
            return Some(row.upcast());
        }

        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.add_css_class("kc-media");
        picture.set_overflow(gtk::Overflow::Hidden);
        // Take the fitted size once, from the first frame (a GIF swaps the
        // paintable every frame; resizing each time would be wasted work).
        let sized = Rc::new(std::cell::Cell::new(false));
        let overlay = gtk::Overlay::new();
        // A place of some size until then.
        let place = Fitted::new(&overlay, (160, 160));
        let frame = place.downgrade();
        picture.connect_paintable_notify(move |picture| {
            if sized.get() {
                return;
            }
            if let Some(paintable) = picture.paintable() {
                let (width, height) = (paintable.intrinsic_width(), paintable.intrinsic_height());
                if width > 0 && height > 0 {
                    sized.set(true);
                    if let Some(frame) = frame.upgrade() {
                        frame.set_size(fit(width as u32, height as u32));
                    }
                }
            }
        });
        if kind == LinkMedia::Gif {
            self.images.set_animated_picture(&picture, url);
        } else {
            self.images.set_picture(&picture, url);
        }

        overlay.set_child(Some(&picture));
        self.images.loader_over(&overlay, &picture, &[url], 32);
        if kind == LinkMedia::Gif {
            let tag = gtk::Label::new(Some("GIF"));
            tag.add_css_class("kc-media-tag");
            tag.set_halign(gtk::Align::Start);
            tag.set_valign(gtk::Align::Start);
            tag.set_margin_start(6);
            tag.set_margin_top(6);
            tag.set_can_target(false);
            overlay.add_overlay(&tag);
        }
        let links = crate::media_menu::MediaLinks {
            link: url.to_owned(),
            file: Some(url.to_owned()),
            kind: if kind == LinkMedia::Gif {
                crate::media_menu::MediaType::Gif
            } else {
                crate::media_menu::MediaType::Image
            },
        };
        crate::media_overlay::mark_item(
            &overlay,
            crate::media_overlay::MediaItem {
                kind: if kind == LinkMedia::Gif {
                    crate::media_overlay::ItemKind::AnimatedGif
                } else {
                    crate::media_overlay::ItemKind::Image
                },
                url: url.to_owned(),
                preview: url.to_owned(),
                size: None,
                links: links.clone(),
                hidden: None,
            },
        );
        let click = gtk::GestureClick::new();
        let app = self.clone();
        let target = url.to_owned();
        let frame = overlay.downgrade();
        click.connect_released(move |_, _, _, _| {
            let opened = app.media_in_window()
                && frame.upgrade().is_some_and(|frame| app.open_media_overlay(frame.upcast_ref()));
            if !opened {
                app.show_image(&target, &target);
            }
        });
        picture.add_controller(click);
        picture.set_cursor_from_name(Some("pointer"));
        self.attach_media_menu(&picture, links);
        Some(place.upcast())
    }

    /// A preview of an image, video or GIF, sized to keep its aspect; or,
    /// with `tile`, one that fills a mosaic's tile of about that size.
    fn media_preview(self: &Rc<Self>, media: Media, tile: Option<(i32, i32)>) -> gtk::Widget {
        let (display_width, display_height) = match tile {
            Some(tile) => cover(media.width, media.height, tile),
            None if media.in_card => fit_in(media.width, media.height, CARD_MEDIA_MOST),
            None => fit(media.width, media.height),
        };
        let scale = crate::interface_size::picture_scale(&self.window);
        let (pixel_width, pixel_height) =
            (display_width as u32 * scale, display_height as u32 * scale);
        // A video file's poster is a still frame the media proxy renders on
        // request; a webpage video's is its thumbnail image.
        let video_file = matches!(media.kind, MediaKind::Video { file_url: Some(_), .. });
        let url = if video_file {
            cdn::video_poster(media.still, pixel_width, pixel_height)
        } else {
            cdn::resized(media.still, pixel_width, pixel_height)
        };

        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Cover);
        // A video's still may be of any shape; its player fills the frame.
        if tile.is_none() && !matches!(media.kind, MediaKind::Video { .. }) {
            crate::fitted::show_whole(&picture, (display_width, display_height));
        }
        picture.add_css_class("kc-media");
        picture.set_overflow(gtk::Overflow::Hidden);
        if let Some(description) = media.description.filter(|text| !text.is_empty()) {
            picture.set_alternative_text(Some(description));
            picture.set_tooltip_text(Some(description));
        }

        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&picture));
        // Hidden while the video plays in place.
        let mut cover: Vec<gtk::Widget> = Vec::new();
        // Marks over the media (play badge, GIF tag, favourite star), kept
        // out of sight while a spoiler covers it.
        let mut marks: Vec<gtk::Widget> = Vec::new();
        match &media.kind {
            MediaKind::Video { .. } => {
                // A round badge in the middle of the frame.
                let badge = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                badge.add_css_class("kc-play-badge");
                badge.set_halign(gtk::Align::Center);
                badge.set_valign(gtk::Align::Center);
                badge.set_can_target(false);
                // Drawn, centred on the badge (see `play_glyph`).
                let play = crate::play_glyph::new(56);
                play.set_hexpand(true);
                play.set_vexpand(true);
                badge.append(&play);
                overlay.add_overlay(&badge);
                overlay.add_css_class("kc-video-frame");
                if matches!(media.kind, MediaKind::Video { web: Some(_), .. }) {
                    // How the video finds its place again when the message is
                    // drawn anew.
                    overlay.set_widget_name(media.target);
                }
                cover.push(badge.clone().upcast());
                marks.push(badge.upcast());
            }
            MediaKind::Gif { .. } | MediaKind::AnimatedGif => {
                let tag = gtk::Label::new(Some("GIF"));
                tag.add_css_class("kc-media-tag");
                tag.set_halign(gtk::Align::Start);
                tag.set_valign(gtk::Align::Start);
                tag.set_margin_start(6);
                tag.set_margin_top(6);
                tag.set_can_target(false);
                overlay.add_overlay(&tag);
                marks.push(tag.upcast());
            }
            MediaKind::Image => {}
        }

        // A favourite star over a GIF, revealed on hover like the picker tiles.
        if let Some(target) = &media.favorite {
            let format = match &media.kind {
                MediaKind::Gif { .. } => kc_http::FAVORITE_GIF_FORMAT_VIDEO,
                _ => kc_http::FAVORITE_GIF_FORMAT_IMAGE,
            };
            let gif = kc_http::Gif {
                id: String::new(),
                url: target.url.to_owned(),
                src: target.url.to_owned(),
                gif_src: target.url.to_owned(),
                preview: String::new(),
                width: target.width,
                height: target.height,
                video: format == kc_http::FAVORITE_GIF_FORMAT_VIDEO,
            };
            let star = self.gif_star(&gif);
            overlay.add_overlay(&star);
            marks.push(star.upcast());
        }

        // Loading (and, for GIFs, playing) starts when a spoiler is revealed.
        let gif_video = match &media.kind {
            MediaKind::Gif { video_url } => Some(video_url.clone()),
            _ => None,
        };
        let animated = matches!(media.kind, MediaKind::AnimatedGif);
        // The resized media proxy can hand back a still (often WebP) frame for a
        // GIF, which cannot animate. So animate from the original file, which is
        // a true animated GIF; fall back to the (resized) still otherwise.
        let animate_url = if animated && !media.target.is_empty() {
            media.target.to_owned()
        } else {
            url.clone()
        };
        let start = {
            let app = self.clone();
            let picture = picture.clone();
            let still = url.clone();
            let animate_url = animate_url.clone();
            let around = overlay.downgrade();
            move || {
                if animated {
                    // Animate from the original GIF, exactly like the picker tiles
                    // (which do animate). A single-frame GIF shows as a still.
                    let (images, url) = (app.images.clone(), animate_url.clone());
                    app.load_near(&picture, move |picture| images.set_animated_picture(picture, &url));
                } else if gif_video.is_some() {
                    // The still is only a placeholder: when the video (often
                    // cached) is quicker, the still must not cover it, which
                    // left the GIF frozen until clicked.
                    let weak = picture.downgrade();
                    app.images.load(&still, move |texture| {
                        if let Some(picture) = weak.upgrade()
                            && picture.paintable().is_none()
                        {
                            picture.set_paintable(Some(texture));
                        }
                    });
                } else if video_file && still.starts_with("file://") {
                    // A kept copy of a deleted message's video: no proxy
                    // to render a poster, so take the file's first frame.
                    local_video_poster(&picture, &still);
                } else {
                    let (images, url) = (app.images.clone(), still.clone());
                    app.load_near(&picture, move |picture| images.set_picture(picture, &url));
                }
                if let Some(video_url) = &gif_video {
                    app.play_gif(&picture, video_url);
                }
                if let Some(around) = around.upgrade() {
                    let urls = [if animated { &animate_url } else { &still }, gif_video.as_deref().unwrap_or_default()];
                    app.images.loader_over(&around, &picture, &urls, 32);
                }
            }
        };

        let hidden = Rc::new(std::cell::Cell::new(media.spoiler));
        if media.spoiler {
            // The marks would show through the cover.
            for widget in &marks {
                widget.set_visible(false);
            }
            let marks: Vec<_> = marks.iter().map(|widget| widget.downgrade()).collect();
            let cover = gtk::Label::new(Some("SPOILER"));
            cover.add_css_class("osd");
            cover.add_css_class("heading");
            cover.add_css_class("kc-spoiler-cover");
            if tile.is_some() {
                cover.set_ellipsize(gtk::pango::EllipsizeMode::End);
            }
            cover.set_halign(gtk::Align::Fill);
            cover.set_valign(gtk::Align::Fill);
            overlay.add_overlay(&cover);
            // Not loaded until revealed (a picture being drawn of the chat
            // does not wait for it).
            picture.add_css_class("kc-unrevealed");
            let hidden = hidden.clone();
            let shown = picture.downgrade();
            let click = gtk::GestureClick::new();
            click.connect_released(move |gesture, _, _, _| {
                if hidden.replace(false) {
                    if let Some(picture) = shown.upgrade() {
                        picture.remove_css_class("kc-unrevealed");
                    }
                    for mark in marks.iter().filter_map(|mark| mark.upgrade()) {
                        mark.set_visible(true);
                    }
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    if let Some(cover) = gesture.widget() {
                        cover.set_visible(false);
                    }
                    start();
                }
            });
            cover.add_controller(click);
        } else {
            start();
        }

        // What a click does: open the in-app image viewer (images and real
        // GIFs, which it animates), play a video in place, or -- for an inline
        // `gifv`, an MP4 the viewer cannot animate -- nothing (it keeps playing
        // inline instead).
        enum OnClick {
            Nothing,
            Viewer(String),
            /// Play in place: a video file, or a page yt-dlp can read.
            Inline(crate::video_player::InlineSource),
            /// Play in the site's own player.
            Web(crate::web_video::WebVideo),
        }
        let action = match &media.kind {
            // A real GIF opens animated in the viewer, pointed at the original
            // GIF file (the resized proxy can be a still) rather than a page.
            MediaKind::AnimatedGif => OnClick::Viewer(animate_url.clone()),
            MediaKind::Image => OnClick::Viewer(media.target.to_owned()),
            MediaKind::Video {
                file_url: Some(file), ..
            } => OnClick::Inline(crate::video_player::InlineSource::Direct(file.clone())),
            MediaKind::Video { web: Some(web), .. } => OnClick::Web(web.clone()),
            MediaKind::Video { file_url: None, web: None } => {
                OnClick::Inline(crate::video_player::InlineSource::Page(media.target.to_owned()))
            }
            MediaKind::Gif { .. } => OnClick::Nothing,
        };
        // Right-click: open, copy the link or picture, save the file.
        {
            use crate::media_menu::{MediaLinks, MediaType};
            let links = match &media.kind {
                MediaKind::Image => MediaLinks {
                    link: media.target.to_owned(),
                    file: Some(media.target.to_owned()),
                    kind: MediaType::Image,
                },
                MediaKind::AnimatedGif => MediaLinks {
                    link: media.target.to_owned(),
                    file: Some(animate_url.clone()),
                    kind: MediaType::Gif,
                },
                MediaKind::Video { file_url, .. } => MediaLinks {
                    link: media.target.to_owned(),
                    file: file_url.clone(),
                    kind: MediaType::Video,
                },
                // A GIF made of a video (Tenor, Klipy, gifv): saved as one.
                MediaKind::Gif { video_url } => MediaLinks {
                    link: media.target.to_owned(),
                    file: Some(video_url.clone()),
                    kind: MediaType::Video,
                },
            };
            // What the in-window viewer opens (a page's video plays in
            // place instead).
            use crate::media_overlay::{ItemKind, MediaItem};
            let item = match &media.kind {
                MediaKind::Image => Some((ItemKind::Image, media.target.to_owned())),
                MediaKind::AnimatedGif => Some((ItemKind::AnimatedGif, animate_url.clone())),
                MediaKind::Gif { video_url } => Some((ItemKind::GifVideo, video_url.clone())),
                MediaKind::Video { file_url: Some(file), .. } => Some((ItemKind::Video, file.clone())),
                MediaKind::Video { file_url: None, .. } => None,
            };
            if let Some((kind, target)) = item {
                // A video's still is its poster only when the media proxy
                // made one (else it is the video file itself).
                let preview = if video_file && url == media.still { String::new() } else { url.clone() };
                crate::media_overlay::mark_item(
                    &overlay,
                    MediaItem {
                        kind,
                        url: target,
                        preview,
                        size: Some((media.width, media.height)),
                        links: links.clone(),
                        hidden: media.spoiler.then(|| hidden.clone()),
                    },
                );
            }
            self.attach_media_menu(&picture, links);
        }
        let in_window = overlay.has_css_class("kc-media-frame");
        if in_window || !matches!(action, OnClick::Nothing) {
            let click = gtk::GestureClick::new();
            let app = self.clone();
            let preview_url = url.clone();
            let frame = overlay.downgrade();
            let link = media.target.to_owned();
            click.connect_released(move |_, _, _, _| {
                if hidden.get() {
                    return;
                }
                // Over the window, as on Discord, when so set. A video plays
                // where it is, and its buttons take it there; only a small
                // tile of a mosaic has no room for the controls.
                let video = matches!(action, OnClick::Inline(_));
                let small = tile.is_some_and(|(width, height)| width < 260 || height < 150);
                if in_window
                    && (if video { small } else { app.media_in_window() })
                    && let Some(frame) = frame.upgrade()
                    && app.open_media_overlay(frame.upcast_ref())
                {
                    return;
                }
                match &action {
                    OnClick::Viewer(target) => app.show_image(target, &preview_url),
                    OnClick::Inline(source) => {
                        if let Some(frame) = frame.upgrade() {
                            app.play_inline(&frame, cover.clone(), source.clone(), link.clone());
                        }
                    }
                    OnClick::Web(video) => {
                        if let Some(frame) = frame.upgrade() {
                            let place = crate::web_video::Place {
                                frame: frame.downgrade(),
                                cover: cover.iter().map(|widget| widget.downgrade()).collect(),
                            };
                            app.play_web_video(place, video, link.clone());
                        }
                    }
                    OnClick::Nothing => {}
                }
            });
            picture.add_controller(click);
            picture.set_cursor_from_name(Some("pointer"));
        }

        if tile.is_some() {
            return overlay.upcast();
        }
        Fitted::new(&overlay, (display_width, display_height)).upcast()
    }

    /// Downloads a GIF's video and, once its first frame is decoded, shows it
    /// in place of the still.
    pub(crate) fn play_gif(self: &Rc<Self>, picture: &gtk::Picture, video_url: &str) {
        let app = Rc::downgrade(self);
        let target = picture.downgrade();
        self.images.file(video_url, "mp4", move |path| {
            let (Some(app), Some(picture), Some(path)) = (app.upgrade(), target.upgrade(), path)
            else {
                return;
            };
            let (app, picture) = (Rc::downgrade(&app), picture.downgrade());
            crate::platform::when_media_ready(move || {
                let (Some(app), Some(picture)) = (app.upgrade(), picture.upgrade()) else {
                    return;
                };
                app.register_gif(&picture, path);
            });
        });
    }

    /// A link preview or rich embed of a message with `text`.
    pub(crate) fn embed_widget(
        self: &Rc<Self>,
        embed: &Embed,
        text: &str,
        guild: Option<Snowflake>,
        state: &State,
    ) -> Option<gtk::Widget> {
        if !embed.components.is_empty() {
            return self.embed_components(embed, guild, state);
        }
        let kind = embed.kind.as_deref().unwrap_or("rich");
        let media_of = |media: &Option<EmbedMedia>| -> Option<(String, u32, u32)> {
            let media = media.as_ref()?;
            let url = media.proxy_url.clone().or_else(|| media.url.clone())?;
            Some((url, media.width.unwrap_or(400), media.height.unwrap_or(300)))
        };

        // Bare media links render as the media alone, like the official client.
        if matches!(kind, "image" | "gifv") {
            let (url, width, height) =
                media_of(&embed.thumbnail).or_else(|| media_of(&embed.image))?;
            // A posted link to a .gif (e.g. sent from the GIF picker's
            // favourites) arrives as an `image` embed whose proxy thumbnail is a
            // still. Animate it from the original GIF, like an attachment.
            let animated_original = (kind == "image")
                .then(|| {
                    [&embed.thumbnail, &embed.image]
                        .into_iter()
                        .flatten()
                        .find(|media| media.is_animated_gif())
                        .and_then(|media| media.url.clone())
                })
                .flatten();
            let target = animated_original
                .clone()
                .or_else(|| embed.url.clone())
                .unwrap_or_else(|| url.clone());
            // A gifv is a short looping video with a still thumbnail.
            let video = (kind == "gifv")
                .then(|| media_of(&embed.video))
                .flatten()
                .map(|(video_url, _, _)| video_url);
            // A gifv or animated GIF can be favourited, keyed by its original
            // (non-proxy) media URL -- the same key Discord's own client and the
            // picker use. Fall back to the video/image/thumbnail original, else
            // the proxy url.
            let favorite = (kind == "gifv" || animated_original.is_some()).then(|| {
                let original = embed
                    .video
                    .as_ref()
                    .and_then(|media| media.url.clone())
                    .or_else(|| embed.image.as_ref().and_then(|media| media.url.clone()))
                    .or_else(|| embed.thumbnail.as_ref().and_then(|media| media.url.clone()))
                    .unwrap_or_else(|| url.clone());
                (original, width, height)
            });
            return Some(
                self.media_preview(Media {
                    still: &url,
                    target: &target,
                    width,
                    height,
                    in_card: false,
                    kind: match video {
                        Some(video_url) => MediaKind::Gif { video_url },
                        None if animated_original.is_some() => MediaKind::AnimatedGif,
                        None => MediaKind::Image,
                    },
                    spoiler: false,
                    description: None,
                    favorite: favorite
                        .as_ref()
                        .map(|(url, width, height)| FavoriteTarget {
                            url,
                            width: *width,
                            height: *height,
                        }),
                }, None),
            );
        }

        // A bare link to a video file arrives as a `video` embed carrying only
        // the video (no title, thumbnail or image): show the video, not an
        // empty card. From a GIF host it is a GIF -- play it inline, muted
        // and looping; anything else gets a play button for the player.
        if kind == "video"
            && embed.title.is_none()
            && embed.description.is_none()
            && embed.thumbnail.is_none()
            && embed.image.is_none()
            && let Some(video) = &embed.video
            && let Some(source) = video.url.clone().or_else(|| video.proxy_url.clone())
        {
            let (width, height) = (video.width.unwrap_or(400), video.height.unwrap_or(300));
            let gif = is_gif_host(&source);
            // Discord sends no still with it, but makes one when asked, of a
            // file of its own.
            let still = [&video.proxy_url, &video.url]
                .into_iter()
                .flatten()
                .map(|url| url.replacen("https://cdn.discordapp.com/", &format!("{}/", cdn::MEDIA_BASE), 1))
                .find(|url| !gif && url.starts_with(cdn::MEDIA_BASE))
                .unwrap_or_default();
            return Some(self.media_preview(Media {
                still: &still,
                target: &source,
                width,
                height,
                in_card: false,
                kind: if gif {
                    MediaKind::Gif {
                        video_url: source.clone(),
                    }
                } else {
                    MediaKind::Video {
                        file_url: Some(source.clone()),
                        web: None,
                    }
                },
                spoiler: false,
                description: None,
                favorite: gif.then_some(FavoriteTarget {
                    url: &source,
                    width,
                    height,
                }),
            }, None));
        }

        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card.add_css_class("kc-embed");
        if let Some(color) = embed.color.filter(|color| *color != 0) {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&format!(
                "box.kc-embed {{ border-left-color: {}; }}",
                hex_color(color)
            ));
            #[allow(deprecated)]
            card.style_context()
                .add_provider(&provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }

        let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
        body.set_hexpand(true);
        if let Some(provider) = embed
            .provider
            .as_ref()
            .and_then(|provider| provider.name.as_deref())
        {
            body.append(&label(provider, &["caption", "dim-label"]));
        }
        if let Some(author) = &embed.author {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            if let Some(icon) = author
                .proxy_icon_url
                .as_deref()
                .or(author.icon_url.as_deref())
            {
                row.append(&self.images.avatar(20, &author.name, Some(icon)));
            }
            row.append(&label(&author.name, &["caption-heading"]));
            body.append(&row);
        }
        if let Some(title) = embed.title.as_deref().filter(|title| !title.is_empty()) {
            let heading = gtk::Label::new(None);
            heading.set_xalign(0.0);
            heading.set_wrap(true);
            heading.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            let escaped = glib::markup_escape_text(&unescaped(title));
            match embed.url.as_deref() {
                Some(url) => heading.set_markup(&format!(
                    "<a href=\"{}\"><b>{escaped}</b></a>",
                    glib::markup_escape_text(url)
                )),
                None => heading.set_markup(&format!("<b>{escaped}</b>")),
            }
            let app = self.clone();
            heading.connect_activate_link(move |heading, uri| {
                app.activate_link(uri, heading.upcast_ref());
                glib::Propagation::Stop
            });
            body.append(&heading);
        }
        if let Some(description) = embed.description.as_deref()
            && let Some(text) = self.text_widget(description, guild, state)
        {
            body.append(&text);
        }
        for field in &embed.fields {
            let name = label(&unescaped(&field.name), &["caption-heading"]);
            name.set_margin_top(4);
            body.append(&name);
            if let Some(value) = self.text_widget(&field.value, guild, state) {
                body.append(&value);
            }
        }

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.append(&body);
        let large_thumbnail = matches!(kind, "video" | "article") || embed.image.is_some();
        if !large_thumbnail && let Some((url, width, height)) = media_of(&embed.thumbnail) {
            let side = 80.0 / f64::from(width.max(height).max(1));
            let (thumb_width, thumb_height) = (
                (f64::from(width) * side) as i32,
                (f64::from(height) * side) as i32,
            );
            let picture = gtk::Picture::new();
            picture.set_can_shrink(true);
            let around = gtk::Overlay::new();
            around.set_child(Some(&picture));
            let place = Fitted::new(&around, (thumb_width.max(16), thumb_height.max(16)));
            place.set_valign(gtk::Align::Start);
            picture.add_css_class("kc-media");
            picture.set_overflow(gtk::Overflow::Hidden);
            let small = cdn::resized(&url, 160, 160);
            self.images.set_picture(&picture, &small);
            self.images.loader_over(&around, &picture, &[&small], 20);
            row.append(&place);
        }
        card.append(&row);

        let big = media_of(&embed.image).or_else(|| {
            large_thumbnail
                .then(|| media_of(&embed.thumbnail))
                .flatten()
        });
        if let Some((url, width, height)) = big {
            let target = match kind {
                "video" => embed.url.clone().unwrap_or_else(|| url.clone()),
                _ => embed
                    .image
                    .as_ref()
                    .and_then(|image| image.url.clone())
                    .unwrap_or_else(|| url.clone()),
            };
            let preview = self.media_preview(Media {
                still: &url,
                target: &target,
                width,
                height,
                in_card: true,
                kind: if kind == "video" {
                    // Its target is a page, not a media file.
                    let player = embed.video.as_ref().and_then(|video| video.url.as_deref());
                    MediaKind::Video {
                        file_url: None,
                        web: crate::web_video::WebVideo::of(&target, player, text),
                    }
                } else {
                    MediaKind::Image
                },
                spoiler: false,
                description: None,
                favorite: None,
            }, None);
            preview.set_margin_top(4);
            card.append(&preview);
        }

        if let Some(footer) = &embed.footer {
            let mut text = footer.text.clone();
            if let Some(timestamp) = embed.timestamp.as_deref() {
                let time = format_time(timestamp);
                if !time.is_empty() {
                    text = if text.is_empty() {
                        time
                    } else {
                        format!("{text} • {time}")
                    };
                }
            }
            let footer_label = label(&text, &["caption", "dim-label"]);
            footer_label.set_margin_top(4);
            card.append(&footer_label);
        }

        // Nothing to show (e.g. an embed type with no renderable parts).
        card.first_child()?;
        Some(max_width(&card, EMBED_MAX_WIDTH).upcast())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_lose_the_backslashes_of_markdown() {
        assert_eq!(super::unescaped(r"Im sick\(irl\) of \_it\_"), "Im sick(irl) of _it_");
        assert_eq!(super::unescaped(r"C:\Users \\ \"), r"C:\Users \ \");
    }

    #[test]
    fn media_fits_inside_the_preview_box() {
        assert_eq!(fit(4000, 3000), (467, 350));
        assert_eq!(fit(1024, 1024), (350, 350));
        assert_eq!(fit(1100, 100), (550, 50));
        // Never enlarged.
        assert_eq!(fit(100, 50), (100, 50));
        assert_eq!(fit_in(1024, 1024, CARD_MEDIA_MOST), (300, 300));
    }

    #[test]
    fn anchors_become_marked_spans() {
        let (markup, uris) = mark_anchors(
            "a <a href=\"https://x.y/?a=1&amp;b=2\">link</a> b <a href=\"kubecord://user/1\">@x</a>",
        );
        assert_eq!(
            markup,
            "a <span underline=\"single\">\u{e000}link\u{e001}</span> b <span>\u{e000}@x\u{e001}</span>"
        );
        assert_eq!(uris, ["https://x.y/?a=1&b=2", "kubecord://user/1"]);
        assert_eq!(mark_anchors("plain <b>bold</b>").0, "plain <b>bold</b>");
        // Markers typed into a message cannot fake a link.
        assert_eq!(mark_anchors("x\u{e000}y").0, "xy");
    }

    #[test]
    fn clock_is_twelve_hour_unless_asked() {
        assert_eq!(clock_text(17, 58, None, false), "5:58 PM");
        assert_eq!(clock_text(0, 5, None, false), "12:05 AM");
        assert_eq!(clock_text(12, 0, None, false), "12:00 PM");
        assert_eq!(clock_text(9, 7, Some(3), false), "9:07:03 AM");
        assert_eq!(clock_text(17, 58, None, true), "17:58");
        assert_eq!(clock_text(0, 5, Some(9), true), "00:05:09");
    }

    #[test]
    fn discord_timestamps_follow_the_clock_setting() {
        let state = State::default();
        let resolver = StateResolver {
            state: &state,
            guild: None,
        };
        let unix = 1_700_000_000;
        let local = glib::DateTime::from_unix_local(unix).unwrap();
        let (hour, minute) = (local.hour() as u32, local.minute() as u32);
        use rich::Resolver;
        set_24_hour(false);
        assert_eq!(
            resolver.timestamp(unix, 't'),
            clock_text(hour, minute, None, false)
        );
        assert!(
            resolver
                .timestamp(unix, 'f')
                .ends_with(&clock_text(hour, minute, None, false))
        );
        set_24_hour(true);
        assert_eq!(
            resolver.timestamp(unix, 't'),
            clock_text(hour, minute, None, true)
        );
        set_24_hour(false);
    }
}

#[cfg(test)]
mod link_media_tests {
    use super::*;

    #[test]
    fn discord_media_links_are_found_and_classified() {
        let text = "look https://cdn.discordapp.com/attachments/1/2/wumpus.gif?ex=6b&is=6b&hm=ab and \
                    https://media.discordapp.net/attachments/3/4/a.PNG plus https://example.com/x.gif \
                    and https://cdn.discordapp.com/attachments/5/6/notes.txt";
        let links = discord_media_links(text);
        assert_eq!(links.len(), 2, "{links:?}");
        assert_eq!(link_media_kind(&links[0]), Some(LinkMedia::Gif));
        assert_eq!(link_media_kind(&links[1]), Some(LinkMedia::Image));
        assert_eq!(
            link_media_kind("https://cdn.discordapp.com/attachments/1/2/clip.mp4?ex=1"),
            Some(LinkMedia::Video)
        );
        assert!(is_gif_host("https://static.klipy.com/ii/a/d1/60/x.mp4"));
        assert!(is_gif_host("https://media.tenor.com/x.webm"));
        assert!(!is_gif_host("https://example.com/klipy.com/x.mp4"));
        assert!(!is_gif_host("https://notklipy.com/x.mp4"));
        // An embed's url has no signature, and may use the other media host.
        assert!(same_link(
            "https://cdn.discordapp.com/attachments/1/2/w.gif?ex=1&is=2&hm=3",
            "https://media.discordapp.net/attachments/1/2/w.gif"
        ));
        assert!(!same_link(
            "https://cdn.discordapp.com/attachments/1/2/a.mp4",
            "https://cdn.discordapp.com/attachments/1/2/a.mp4?ex=1&hm=2&\n\nwords after it"
        ));
        assert!(!same_link(
            "https://cdn.discordapp.com/attachments/1/2/w.gif",
            "https://cdn.discordapp.com/attachments/1/9/w.gif"
        ));
    }
}

/// The text each emoji image in an emoji text view stands for: the emoji
/// itself, or `:name:` for a custom one.
pub(crate) type EmojiTexts = RefCell<Vec<(gtk::TextChildAnchor, String)>>;

thread_local! {
    /// Each emoji text view's emoji texts, for copying across messages.
    static EMOJI_TEXTS: RefCell<Vec<(glib::WeakRef<gtk::TextView>, Rc<EmojiTexts>)>> = const { RefCell::new(Vec::new()) };
}

/// The text of `view` from `start` to `end`, emoji included.
pub(crate) fn view_text(view: &gtk::TextView, start: &gtk::TextIter, end: &gtk::TextIter) -> String {
    let texts = EMOJI_TEXTS.with_borrow(|views| {
        views
            .iter()
            .find(|(known, _)| known.upgrade().as_ref() == Some(view))
            .map(|(_, texts)| texts.clone())
    });
    match texts {
        Some(texts) => text_with_emoji(start, end, &texts),
        None => view.buffer().slice(start, end, false).to_string(),
    }
}

/// The text from `start` to `end`, each emoji image given as its text.
pub(crate) fn text_with_emoji(start: &gtk::TextIter, end: &gtk::TextIter, texts: &EmojiTexts) -> String {
    let texts = texts.borrow();
    let mut out = String::new();
    let mut at = *start;
    while at < *end {
        match at.child_anchor() {
            Some(anchor) => {
                if let Some((_, text)) = texts.iter().find(|(known, _)| *known == anchor) {
                    out.push_str(text);
                }
            }
            None => out.push(at.char()),
        }
        if !at.forward_char() {
            break;
        }
    }
    out
}

#[cfg(test)]
mod emoji_copy_tests {
    use super::*;

    // On GTK's shared test thread, like the other tests that need GTK.
    #[gtk::test]
    fn copied_text_gives_each_emoji_image_its_text() {
        // Without a display (a sandboxed build) GTK does not start: skip.
        if !gtk::is_initialized() {
            return;
        }
        let buffer = gtk::TextBuffer::new(None);
        let texts: EmojiTexts = RefCell::default();
        buffer.insert(&mut buffer.end_iter(), "nice ");
        let thumbs = buffer.create_child_anchor(&mut buffer.end_iter());
        texts.borrow_mut().push((thumbs, "👍🏽".to_owned()));
        buffer.insert(&mut buffer.end_iter(), " and ");
        let blob = buffer.create_child_anchor(&mut buffer.end_iter());
        texts.borrow_mut().push((blob, ":blob:".to_owned()));
        buffer.insert(&mut buffer.end_iter(), "!");
        let (start, end) = buffer.bounds();
        assert_eq!(text_with_emoji(&start, &end, &texts), "nice 👍🏽 and :blob:!");
        // Part of it: from inside "and" (each image counts as one position).
        let from = buffer.iter_at_offset(8);
        assert_eq!(text_with_emoji(&from, &end, &texts), "nd :blob:!");
    }
}
