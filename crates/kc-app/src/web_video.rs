//! Videos of websites (YouTube, Vimeo, Twitch) in the site's own embedded
//! player, as Discord's client shows them: a small page of ours around the
//! player's frame, loaded only once play is tapped, by whatever web view the
//! platform has.
//!
//! The site gets the address of the video and `https://discord.com/` as the
//! page it is on (YouTube plays nothing without one: its error 153), and
//! nothing else.
//!
//! The phone uses this. kc-ui's `web_video.rs` has the same rules of its own
//! (they were being changed when this was written): a fix to either belongs
//! in both until that one uses this.

use serde::{Deserialize, Serialize};
use url::Url;

/// The page the players are told they are on.
pub const PAGE_ADDRESS: &str = "https://discord.com/";

/// A video in its site's embedded player.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebVideo {
    /// The player's address.
    pub player: String,
    /// The site the player is on, as `https://host`.
    pub origin: String,
    /// Made for phones: a tall picture.
    #[serde(default)]
    pub tall: bool,
}

/// The parts of an http(s) address used here. `query` includes what is
/// after the `#`: YouTube takes a start time there too.
struct Address {
    host: String,
    path: String,
    query: Vec<(String, String)>,
}

fn address(url: &str) -> Option<Address> {
    // No link has these as they are: one that does is out to break the page.
    if url.contains(['"', '\'', '<', '>', '\\', ' ']) {
        return None;
    }
    let url = Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let query = [url.query(), url.fragment()]
        .into_iter()
        .flatten()
        .flat_map(|part| part.split('&'))
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    Some(Address { host: url.host_str()?.to_ascii_lowercase(), path: url.path().to_owned(), query })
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
    pub fn of(link: &str, video: Option<&str>, text: &str) -> Option<Self> {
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
                origin: "https://www.youtube.com".to_owned(),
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
            "player.vimeo.com" => query.push("autoplay=1".to_owned()),
            // Twitch wants to be told the page's host.
            "player.twitch.tv" | "clips.twitch.tv" => {
                query.extend(["autoplay=true", "muted=false", "parent=discord.com"].map(str::to_owned));
            }
            _ => return None,
        }
        let (host, path, query) = (&player.host, &player.path, query.join("&"));
        Some(Self {
            player: format!("https://{host}{path}?{query}"),
            origin: format!("https://{host}"),
            tall: false,
        })
    }

    /// What people call the site.
    pub fn site(&self) -> &'static str {
        match self.origin.as_str() {
            "https://www.youtube.com" => "YouTube",
            "https://player.vimeo.com" => "Vimeo",
            _ => "Twitch",
        }
    }

    /// The page around the player. It tells what the player says by calling
    /// `tell`, a function in JavaScript that takes a text: `state:<number>
    /// <seconds>`, `title:<text>` and `error:<number>` (YouTube's). `pause()`
    /// in it pauses the video, on YouTube and Vimeo.
    pub fn page(&self, tell: &str) -> String {
        const PAGE: &str = r#"<!DOCTYPE html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="strict-origin-when-cross-origin">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; frame-src %ORIGIN%; script-src 'unsafe-inline'; style-src 'unsafe-inline'">
<style>html, body { margin: 0; height: 100%; background: black; overflow: hidden }
iframe { display: block; border: 0; width: 100%; height: 100% }</style>
<iframe id="player" allow="autoplay; encrypted-media; fullscreen; picture-in-picture" allowfullscreen></iframe>
<script>
const frame = document.getElementById("player"), site = "%ORIGIN%";
const tell = %TELL%;
const post = (what) => frame.contentWindow.postMessage(JSON.stringify(what), site);
const ask = (what) => post({ id: 1, channel: "widget", ...what });
function pause() {
  if (site === "https://www.youtube.com") ask({ event: "command", func: "pauseVideo", args: [] });
  if (site === "https://player.vimeo.com") post({ method: "pause" });
}
let at = 0, title = "", answered = false;
addEventListener("message", (event) => {
  if (event.source !== frame.contentWindow || event.origin !== site) return;
  let said = event.data;
  try { if (typeof said === "string") said = JSON.parse(said); } catch { return; }
  if (!said) return;
  answered = true;
  const info = said.info;
  if (said.event === "onError") tell("error:" + (info?.errorCode ?? info));
  if (info?.videoData?.title && info.videoData.title !== title) tell("title:" + (title = info.videoData.title));
  if (typeof info?.currentTime === "number") at = info.currentTime;
  if (typeof info?.playerState === "number") tell("state:" + info.playerState + " " + at.toFixed(1));
});
if (site === "https://www.youtube.com") {
  const listen = setInterval(() => {
    if (answered) {
      clearInterval(listen);
      ask({ event: "command", func: "addEventListener", args: ["onError"] });
    } else ask({ event: "listening" });
  }, 250);
} else frame.addEventListener("load", () => tell("state:-1 0"));
frame.src = "%PLAYER%";
</script>"#;
        PAGE.replace("%ORIGIN%", &self.origin).replace("%PLAYER%", &self.player).replace("%TELL%", tell)
    }
}

/// What the page told.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Told {
    /// The player is there.
    State,
    Title(String),
    /// The site will not play it here.
    Refused,
    /// Something else is wrong; the player says so itself.
    Error,
}

pub fn told(text: &str) -> Option<Told> {
    if let Some(code) = text.strip_prefix("error:") {
        // Not to be embedded (101, 150), or not on this page (153).
        return Some(if matches!(code, "101" | "150" | "153") { Told::Refused } else { Told::Error });
    }
    if let Some(title) = text.strip_prefix("title:") {
        return Some(Told::Title(title.to_owned()));
    }
    text.starts_with("state:").then_some(Told::State)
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
        let vimeo = WebVideo::of("https://vimeo.com/76979871", Some("https://player.vimeo.com/video/76979871?h=8272103f6e&autoplay=0"), "");
        assert_eq!(vimeo.unwrap().player, "https://player.vimeo.com/video/76979871?h=8272103f6e&autoplay=1");
        let twitch = WebVideo::of("https://twitch.tv/x", Some("https://player.twitch.tv/?channel=x&player=facebook&autoplay=true&parent=meta.tag"), "");
        assert_eq!(
            twitch.unwrap().player,
            "https://player.twitch.tv/?channel=x&player=facebook&autoplay=true&muted=false&parent=discord.com"
        );
        // Any page can name a player: only known ones are loaded.
        assert_eq!(WebVideo::of("https://example.org/", Some("https://example.org/player"), ""), None);
        assert_eq!(WebVideo::of("https://example.org/", Some("https://player.vimeo.com/video/1?a=\"x"), ""), None);
    }

    #[test]
    fn what_the_player_says_is_understood() {
        assert_eq!(told("error:150"), Some(Told::Refused));
        assert_eq!(told("error:153"), Some(Told::Refused));
        assert_eq!(told("error:100"), Some(Told::Error));
        assert_eq!(told("state:1 3.5"), Some(Told::State));
        assert_eq!(told("title:a:b"), Some(Told::Title("a:b".to_owned())));
        assert_eq!(told("hello"), None);
    }

    #[test]
    fn the_page_loads_only_the_site() {
        let video = WebVideo::of("https://youtu.be/aqz-KE-bpKQ", None, "").unwrap();
        let page = video.page("(text) => app.tell(text)");
        assert!(page.contains("frame-src https://www.youtube.com;") && page.contains(&format!("frame.src = \"{}\";", video.player)));
        assert!(page.contains("const tell = (text) => app.tell(text);") && !page.contains("%ORIGIN%") && !page.contains("%TELL%"), "{page}");
        assert_eq!(video.site(), "YouTube");
    }
}
