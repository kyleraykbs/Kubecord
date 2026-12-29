//! Videos of websites (YouTube, Twitch) in the site's own embedded
//! player, as Discord's client shows them: a small page of ours around the
//! player's frame, loaded only once play is clicked. What shows the page is
//! the system's web view in the thumbnail's place in the chat
//! (`web_video_chat.rs`). Where Windows cannot do that, a window with
//! WebView2 (`web_video_webview2.rs`).
//!
//! The site gets the address of the video and `https://discord.com/` as the
//! page it is on (YouTube plays nothing without one: its error 153), and
//! nothing else. The web view has a session of its own, kept in memory
//! only.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use crate::shell::AppState;
#[cfg(any(windows, feature = "activities"))]
use crate::site_stream::Report;
use crate::video_player::InlineSource;
use crate::widgets::open_uri;

#[cfg(any(windows, feature = "activities"))]
#[path = "web_video_chat.rs"]
mod chat;
#[cfg(all(not(windows), feature = "activities"))]
#[path = "web_video_webkit.rs"]
mod view;
#[cfg(windows)]
#[path = "web_video_picture.rs"]
mod view;
#[cfg(windows)]
#[path = "web_video_webview2.rs"]
mod window;
#[cfg(not(any(windows, feature = "activities")))]
mod chat {
    //! No web view in this build.
    use super::*;

    pub(super) fn play(_: &Rc<AppState>, _: &Place, _: &WebVideo, _: &str) -> bool {
        false
    }
    pub(crate) fn stop() {}
    pub(crate) struct Leaving;
    pub(crate) fn leave(_: &gtk::Widget) -> Option<Leaving> {
        None
    }
    pub(crate) fn enter(_: Leaving, _: &gtk::Widget) {}
}

#[cfg(any(windows, feature = "activities"))]
pub(crate) use chat::{demo_hover, demo_run};
pub(crate) use chat::{enter, leave};

/// Stops the video that plays, wherever it is.
pub(crate) fn stop() {
    chat::stop();
    #[cfg(windows)]
    window::stop();
}

/// The page the players are told they are on.
#[cfg(any(windows, feature = "activities"))]
const PAGE_ADDRESS: &str = "https://discord.com/";

const YOUTUBE: &str = "https://www.youtube.com";

/// A video in its site's embedded player.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WebVideo {
    /// The player's address.
    player: String,
    /// The site it is on, as `https://host`.
    origin: String,
    /// Made for phones: a tall picture.
    #[cfg_attr(not(any(windows, feature = "activities")), allow(dead_code))]
    tall: bool,
}

/// The parts of an http(s) address used here. `query` includes what is
/// after the `#`: YouTube takes a start time there too.
struct Address {
    host: String,
    path: String,
    query: Vec<(String, String)>,
}

fn address(url: &str) -> Option<Address> {
    let uri = glib::Uri::parse(url, glib::UriFlags::ENCODED).ok()?;
    if !matches!(uri.scheme().as_str(), "http" | "https") {
        return None;
    }
    let host = uri.host()?.to_ascii_lowercase();
    let query = [uri.query(), uri.fragment()]
        .into_iter()
        .flatten()
        .flat_map(|part| {
            part.split('&')
                .filter_map(|pair| pair.split_once('='))
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect::<Vec<_>>()
        })
        .collect();
    Some(Address { host, path: uri.path().to_string(), query })
}

impl Address {
    fn get(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    /// The start time in it, in seconds.
    fn start(&self) -> Option<u64> {
        ["t", "start", "time_continue"].iter().find_map(|name| seconds(self.get(name)?))
    }

    /// The YouTube video it is about.
    fn youtube(&self) -> Option<&str> {
        let host = self.host.strip_prefix("www.").unwrap_or(&self.host);
        let mut parts = self.path.split('/').filter(|part| !part.is_empty());
        let id = match host {
            "youtu.be" => parts.next(),
            "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => match parts.next()? {
                "watch" => self.get("v"),
                "shorts" | "embed" | "live" | "v" => parts.next(),
                _ => None,
            },
            _ => None,
        }?;
        plain(id).then_some(id)
    }
}

/// Whether `id` can go into an address as it is.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// `90`, `90s`, `1m30s` or `1h2m3s` in seconds; nothing for no time at all.
fn seconds(text: &str) -> Option<u64> {
    let mut total = 0u64;
    let mut number: Option<u64> = None;
    for c in text.chars() {
        if let Some(digit) = c.to_digit(10) {
            number = Some(number.unwrap_or(0).checked_mul(10)?.checked_add(digit.into())?);
            continue;
        }
        let unit = match c.to_ascii_lowercase() {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        total = total.checked_add(number.take()?.checked_mul(unit)?)?;
    }
    total = total.checked_add(number.unwrap_or(0))?;
    (total > 0).then_some(total)
}

impl WebVideo {
    /// The player for a link's preview: `link` is the page, `video` the
    /// player Discord found on it, `text` the message (Discord's preview may
    /// leave the start time out of the link). Known sites only: the address
    /// comes from whatever page was linked.
    pub(crate) fn of(link: &str, video: Option<&str>, text: &str) -> Option<Self> {
        let page = address(link);
        let player = video.and_then(address);
        let either = [&page, &player];
        if let Some(id) = either.iter().find_map(|at| at.as_ref()?.youtube()) {
            let start = either.iter().find_map(|at| at.as_ref()?.start()).or_else(|| {
                text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')'))
                    .filter_map(address)
                    .find(|at| at.youtube() == Some(id))?
                    .start()
            });
            let start = start.map(|at| format!("&start={at}")).unwrap_or_default();
            return Some(Self {
                player: format!(
                    "https://www.youtube.com/embed/{id}?autoplay=1&playsinline=1&rel=0&enablejsapi=1&origin=https://discord.com{start}"
                ),
                origin: YOUTUBE.to_owned(),
                tall: either.iter().any(|at| at.as_ref().is_some_and(|at| at.path.starts_with("/shorts/"))),
            });
        }
        let player = player?;
        // What else is in the player's address says which video it is.
        let mut query: Vec<String> = player
            .query
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "autoplay" | "parent" | "auto_play" | "muted"))
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        match player.host.as_str() {
            // Twitch wants to be told the page's host.
            "player.twitch.tv" | "clips.twitch.tv" => {
                query.extend(["autoplay=true", "muted=false", "parent=discord.com"].map(str::to_owned));
            }
            _ => return None,
        }
        let safe = |text: &str| !text.contains(['"', '\'', '<', '>', '\\', ' ']);
        let (host, path, query) = (&player.host, &player.path, query.join("&"));
        (safe(path) && safe(&query)).then(|| Self {
            player: format!("https://{host}{path}?{query}"),
            origin: format!("https://{host}"),
            tall: false,
        })
    }

    /// Whether the site's player can be shown bare, with our controls.
    #[cfg(any(windows, feature = "activities"))]
    fn takes_controls(&self) -> bool {
        self.origin == YOUTUBE
    }

    /// The page around the player, which starts at second `from` if one is
    /// given. `bare`: without the site's own controls. The page tells what
    /// the player says: `info:<a Report>`, `title:<text>` and
    /// `error:<number>` (YouTube's).
    #[cfg(any(windows, feature = "activities"))]
    fn page(&self, bare: bool, from: Option<u64>) -> String {
        const PAGE: &str = r#"<!DOCTYPE html>
<meta charset="utf-8">
<meta name="referrer" content="strict-origin-when-cross-origin">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; frame-src %ORIGIN%; script-src 'unsafe-inline'; style-src 'unsafe-inline'">
<style>html, body { margin: 0; height: 100%; background: black; overflow: hidden }
iframe { display: block; border: 0; width: 100%; height: 100% }</style>
<iframe id="player" allow="autoplay; encrypted-media; fullscreen; picture-in-picture" allowfullscreen></iframe>
<script>
const frame = document.getElementById("player"), site = "%ORIGIN%";
const tell = (text) => window.webkit.messageHandlers.kubecord.postMessage(text);
const ask = (what) => frame.contentWindow.postMessage(JSON.stringify({ id: 1, channel: "widget", ...what }), site);
let title = "", answered = false;
addEventListener("message", (event) => {
  if (event.source !== frame.contentWindow || event.origin !== site) return;
  let said = event.data;
  try { if (typeof said === "string") said = JSON.parse(said); } catch { return; }
  if (!said) return;
  answered = true;
  const info = said.info;
  if (said.event === "onError") tell("error:" + (info?.errorCode ?? info));
  if (info?.videoData?.title && info.videoData.title !== title) tell("title:" + (title = info.videoData.title));
  if (!info || typeof info !== "object") return;
  const now = {}, number = (name, value) => { if (typeof value === "number" && isFinite(value)) now[name] = value; };
  number("state", info.playerState);
  number("at", info.currentTime);
  number("duration", info.duration ?? info.progressState?.duration);
  if (typeof info.videoData?.isLive === "boolean") now.live = info.videoData.isLive;
  if (Object.keys(now).length) tell("info:" + JSON.stringify(now));
});
if (site === "https://www.youtube.com") {
  const listen = setInterval(() => {
    if (answered) {
      clearInterval(listen);
      ask({ event: "command", func: "addEventListener", args: ["onError"] });
    } else ask({ event: "listening" });
  }, 250);
}
frame.src = "%PLAYER%";
</script>"#;
        let mut player = self.player.clone();
        if let Some(from) = from {
            if let Some(at) = player.find("&start=") {
                player.truncate(at);
            }
            player.push_str(&format!("&start={from}"));
        }
        if bare {
            player.push_str("&controls=0&disablekb=1&fs=0&iv_load_policy=3");
        }
        PAGE.replace("%ORIGIN%", &self.origin).replace("%PLAYER%", &player)
    }
}

/// Run in the page: pauses the video.
#[cfg(any(windows, feature = "activities"))]
const PAUSE: &str = r#"ask({ event: "command", func: "pauseVideo", args: [] })"#;

/// What the page told.
#[cfg(any(windows, feature = "activities"))]
#[derive(Debug, PartialEq)]
enum Told {
    /// Where the player is and what it does.
    Info(Report),
    Title(String),
    /// The site will not play it here.
    Refused,
    /// Something else is wrong; the player says so itself.
    Error,
}

#[cfg(any(windows, feature = "activities"))]
fn told(text: &str) -> Option<Told> {
    // Development aid (`STATS` in web_video_webkit.rs).
    if let Some(stats) = text.strip_prefix("stats:") {
        eprintln!("demo: player {stats}");
        return None;
    }
    if let Some(code) = text.strip_prefix("error:") {
        tracing::info!(code, "the video's player reported an error");
        // Not to be embedded (101, 150), or not on this page (153).
        return Some(if matches!(code, "101" | "150" | "153") { Told::Refused } else { Told::Error });
    }
    if let Some(title) = text.strip_prefix("title:") {
        return Some(Told::Title(title.to_owned()));
    }
    serde_json::from_str(text.strip_prefix("info:")?).ok().map(Told::Info)
}

/// Where a video was clicked in the chat.
#[derive(Clone)]
pub(crate) struct Place {
    pub frame: glib::WeakRef<gtk::Overlay>,
    /// What hides while it plays.
    pub cover: Vec<glib::WeakRef<gtk::Widget>>,
}

impl Place {
    #[cfg(any(windows, feature = "activities"))]
    fn set_playing(&self, playing: bool) {
        if let Some(frame) = self.frame.upgrade() {
            if playing {
                frame.add_css_class("kc-inline-playing");
            } else {
                frame.remove_css_class("kc-inline-playing");
            }
        }
        for widget in self.cover.iter().filter_map(|widget| widget.upgrade()) {
            widget.set_visible(!playing);
        }
    }
}

impl AppState {
    /// Plays a website's video; another one playing stops. Without a web
    /// view it goes on to yt-dlp, and from there to the browser.
    pub(crate) fn play_web_video(self: &Rc<Self>, place: Place, video: &WebVideo, link: String) {
        #[cfg(windows)]
        let in_chat = view::works() && {
            window::stop();
            chat::play(self, &place, video, &link)
        };
        #[cfg(not(windows))]
        let in_chat = chat::play(self, &place, video, &link);
        if !in_chat {
            self.play_beside_chat(&place, video, &link, None);
        }
    }

    /// Where the chat cannot show it: in a window with the site's player,
    /// from second `from`, or without one.
    fn play_beside_chat(self: &Rc<Self>, place: &Place, video: &WebVideo, link: &str, from: Option<u64>) {
        #[cfg(windows)]
        let shown = window::play(self, place, video, link, from);
        #[cfg(not(windows))]
        let shown = {
            let _ = (video, from);
            false
        };
        if !shown {
            self.play_without_web_view(place, link.to_owned());
        }
    }

    fn play_without_web_view(self: &Rc<Self>, place: &Place, link: String) {
        match place.frame.upgrade() {
            Some(frame) => {
                let cover = place.cover.iter().filter_map(|widget| widget.upgrade()).collect();
                self.play_inline(&frame, cover, InlineSource::Page(link.clone()), link);
            }
            None => open_uri(Some(self.window.upcast_ref()), &link),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(link: &str) -> Option<String> {
        WebVideo::of(link, None, "").map(|video| video.player)
    }

    #[test]
    fn youtube_links_of_every_kind_are_known() {
        for link in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://youtube.com/watch?feature=share&v=aqz-KE-bpKQ",
            "https://m.youtube.com/watch?v=aqz-KE-bpKQ&list=PL1",
            "https://music.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://youtu.be/aqz-KE-bpKQ?si=abc",
            "https://www.youtube.com/shorts/aqz-KE-bpKQ",
            "https://www.youtube.com/live/aqz-KE-bpKQ?feature=share",
            "https://www.youtube.com/embed/aqz-KE-bpKQ",
        ] {
            let player = player(link).unwrap_or_else(|| panic!("{link}"));
            assert!(player.starts_with("https://www.youtube.com/embed/aqz-KE-bpKQ?autoplay=1&"), "{player}");
            assert!(!player.contains("start="), "{player}");
            assert_eq!(WebVideo::of(link, None, "").unwrap().tall, link.contains("/shorts/"));
        }
        for link in [
            "https://www.youtube.com/@somebody",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/watch?v=\"><script>",
            "https://notyoutube.com/watch?v=aqz-KE-bpKQ",
            "https://youtube.com.example.org/watch?v=aqz-KE-bpKQ",
            "javascript:alert(1)",
            "",
        ] {
            assert_eq!(player(link), None, "{link}");
        }
    }

    #[test]
    fn start_times_are_kept() {
        for (link, start) in [
            ("https://youtu.be/aqz-KE-bpKQ?t=90", 90),
            ("https://youtu.be/aqz-KE-bpKQ?t=90s", 90),
            ("https://www.youtube.com/watch?v=aqz-KE-bpKQ&t=1h2m3s", 3723),
            ("https://www.youtube.com/watch?v=aqz-KE-bpKQ#t=1m5", 65),
            ("https://www.youtube.com/embed/aqz-KE-bpKQ?start=12", 12),
        ] {
            assert!(player(link).unwrap().ends_with(&format!("&start={start}")), "{link}");
        }
        assert_eq!(seconds("0"), None);
        assert_eq!(seconds("m"), None);
        assert_eq!(seconds("abc"), None);
        assert_eq!(seconds("99999999999999999999999h"), None);
    }

    #[test]
    fn the_start_time_may_be_in_the_message_or_the_player() {
        let link = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
        let text = "see (https://youtu.be/other?t=5) and <https://youtu.be/aqz-KE-bpKQ?t=42>";
        assert!(WebVideo::of(link, None, text).unwrap().player.ends_with("&start=42"));
        let embed = Some("https://www.youtube.com/embed/aqz-KE-bpKQ?start=7");
        assert!(WebVideo::of(link, embed, text).unwrap().player.ends_with("&start=7"));
    }

    #[test]
    fn other_sites_play_in_their_own_player() {
        let twitch = WebVideo::of("https://twitch.tv/x", Some("https://player.twitch.tv/?channel=x&player=facebook&autoplay=true&parent=meta.tag"), "");
        assert_eq!(
            twitch.unwrap().player,
            "https://player.twitch.tv/?channel=x&player=facebook&autoplay=true&muted=false&parent=discord.com"
        );
        // Any page can name a player: only known ones are loaded.
        assert_eq!(WebVideo::of("https://example.org/", Some("https://example.org/player"), ""), None);
        assert_eq!(WebVideo::of("https://example.org/", Some("https://player.twitch.tv/?a=\"x"), ""), None);
    }

    #[cfg(any(windows, feature = "activities"))]
    #[test]
    fn youtube_is_shown_bare_from_where_it_was() {
        let video = WebVideo::of("https://youtu.be/aqz-KE-bpKQ?t=90", None, "").unwrap();
        assert!(video.takes_controls());
        let page = video.page(true, None);
        assert!(page.contains("&start=90&controls=0&disablekb=1"), "{page}");
        let page = video.page(false, Some(200));
        assert!(page.contains("&start=200\"") && !page.contains("controls=0") && !page.contains("start=90"), "{page}");
        let twitch = WebVideo::of("https://twitch.tv/x", Some("https://player.twitch.tv/?channel=x"), "").unwrap();
        assert!(!twitch.takes_controls());
    }

    #[cfg(any(windows, feature = "activities"))]
    #[test]
    fn what_the_player_says_is_understood() {
        assert_eq!(told("error:150"), Some(Told::Refused));
        assert_eq!(told("error:153"), Some(Told::Refused));
        assert_eq!(told("error:100"), Some(Told::Error));
        let info = Report { state: Some(1), at: Some(3.5), ..Report::default() };
        assert_eq!(told(r#"info:{"state":1,"at":3.5}"#), Some(Told::Info(info)));
        assert_eq!(told("info:nonsense"), None);
        assert_eq!(told("title:a:b"), Some(Told::Title("a:b".to_owned())));
        assert_eq!(told("hello"), None);
    }
}
