//! Discord CDN URLs and unauthenticated media downloads.
//!
//! Nothing here sends the account token: media hosts (the Discord CDN, the
//! media proxy, and third-party embed hosts) must never see it.

use std::sync::LazyLock;
use std::time::Duration;

use kc_core::Snowflake;

use crate::error::{Error, Result};

pub const CDN_BASE: &str = "https://cdn.discordapp.com";
pub const MEDIA_BASE: &str = "https://media.discordapp.net";

/// Largest single download the client will buffer (attachments previews, GIFs).
const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;

/// How long a server may send nothing before it is given up. Never a limit
/// on the whole transfer: a big file on a slow line takes minutes, and a
/// video is read as fast as it plays, or not at all while it is paused.
const SILENCE: Duration = if cfg!(test) { Duration::from_millis(400) } else { Duration::from_secs(30) };

/// `step` of a transfer (the answer's head, its next bytes), given up when
/// nothing comes. wreq's own `read_timeout` will not do: it counts the time
/// between two reads as well, so a paused video would fail when it goes on.
async fn answered<T>(step: impl Future<Output = wreq::Result<T>>) -> Result<T> {
    match tokio::time::timeout(SILENCE, step).await {
        Ok(done) => Ok(done?),
        Err(_) => Err(Error::Other("the server stopped answering".to_owned())),
    }
}

static CLIENT: LazyLock<wreq::Client> = LazyLock::new(|| {
    crate::browser::client_builder()
        // Tests have servers of their own on this computer.
        .https_only(!cfg!(debug_assertions))
        // wreq follows no redirects unless told to (reqwest followed ten).
        // Media hosts redirect often: YouTube's video servers hand a request
        // to another server, embed images move. Nothing here carries
        // credentials, so following them is safe.
        .redirect(wreq::redirect::Policy::limited(10))
        .build()
        .expect("cdn client")
});

/// CDN sizes are powers of two between 16 and 4096.
fn cdn_size(pixels: u32) -> u32 {
    pixels.clamp(16, 4096).next_power_of_two()
}

/// An animated asset hash starts with `a_`.
pub fn is_animated_hash(hash: &str) -> bool {
    hash.starts_with("a_")
}

/// A user avatar, or the default avatar when the user has none.
pub fn user_avatar(user_id: Snowflake, avatar: Option<&str>, pixels: u32) -> String {
    match avatar {
        Some(hash) => format!(
            "{CDN_BASE}/avatars/{user_id}/{hash}.png?size={}",
            cdn_size(pixels)
        ),
        None => default_avatar(user_id),
    }
}

/// The picture at `url` (one of the addresses made here) as large as there
/// is, and whether it moves.
pub fn full_size(url: &str) -> (String, bool) {
    let Some((path, _)) = url.split_once("?size=") else {
        return (url.to_owned(), false);
    };
    let name = path.rsplit('/').next().unwrap_or_default();
    match path.strip_suffix(".png").filter(|_| is_animated_hash(name)) {
        Some(still) => (format!("{still}.gif?size=4096"), true),
        None => (format!("{path}?size=4096"), false),
    }
}

/// Default avatar for users on the new username system: `(id >> 22) % 6`.
pub fn default_avatar(user_id: Snowflake) -> String {
    format!("{CDN_BASE}/embed/avatars/{}.png", (user_id.get() >> 22) % 6)
}

/// A per-guild member avatar.
pub fn member_avatar(guild_id: Snowflake, user_id: Snowflake, hash: &str, pixels: u32) -> String {
    format!(
        "{CDN_BASE}/guilds/{guild_id}/users/{user_id}/avatars/{hash}.png?size={}",
        cdn_size(pixels)
    )
}

pub fn guild_icon(guild_id: Snowflake, hash: &str, pixels: u32) -> String {
    format!(
        "{CDN_BASE}/icons/{guild_id}/{hash}.png?size={}",
        cdn_size(pixels)
    )
}

/// An app's icon.
pub fn app_icon(app_id: Snowflake, hash: &str, pixels: u32) -> String {
    format!(
        "{CDN_BASE}/app-icons/{app_id}/{hash}.png?size={}",
        cdn_size(pixels)
    )
}

/// Group DM icon.
pub fn role_icon(role_id: Snowflake, hash: &str) -> String {
    format!("{CDN_BASE}/role-icons/{role_id}/{hash}.webp?size=40&quality=lossless")
}

/// The picture in a server's tag.
pub fn tag_badge(guild_id: Snowflake, hash: &str) -> String {
    format!("{CDN_BASE}/clan-badges/{guild_id}/{hash}.png?size=32")
}

pub fn channel_icon(channel_id: Snowflake, hash: &str, pixels: u32) -> String {
    format!(
        "{CDN_BASE}/channel-icons/{channel_id}/{hash}.png?size={}",
        cdn_size(pixels)
    )
}

pub fn guild_banner(guild_id: Snowflake, hash: &str, pixels: u32) -> String {
    format!(
        "{CDN_BASE}/banners/{guild_id}/{hash}.png?size={}",
        cdn_size(pixels)
    )
}

pub fn user_banner(user_id: Snowflake, hash: &str, pixels: u32) -> String {
    format!(
        "{CDN_BASE}/banners/{user_id}/{hash}.png?size={}",
        cdn_size(pixels)
    )
}

/// A member's server-specific profile banner.
pub fn member_banner(guild_id: Snowflake, user_id: Snowflake, hash: &str, pixels: u32) -> String {
    format!(
        "{CDN_BASE}/guilds/{guild_id}/users/{user_id}/banners/{hash}.png?size={}",
        cdn_size(pixels)
    )
}

/// The sizes the web client asks for: the first with `pixels` in it.
fn web_size(pixels: u32) -> u32 {
    const SIZES: [u32; 29] = [
        16, 20, 22, 24, 28, 32, 40, 44, 48, 56, 60, 64, 80, 96, 100, 128, 160, 240, 256, 300, 320, 480, 512, 600, 640, 1024,
        1280, 1536, 2048,
    ];
    SIZES.into_iter().find(|size| pixels <= *size).unwrap_or(2048)
}

/// The moving picture behind `still` (one of the addresses made here), if it
/// has one: an animated WebP, as the web client asks for.
pub fn moving(still: &str, pixels: u32) -> Option<String> {
    let path = still.split_once("?size=")?.0.strip_suffix(".png")?;
    let hash = path.rsplit('/').next()?;
    is_animated_hash(hash).then(|| format!("{path}.webp?size={}&animated=true", web_size(pixels)))
}

/// The same picture, asked for in another size.
pub fn in_size(url: &str, pixels: u32) -> String {
    match url.split_once("?size=") {
        Some((picture, _)) => format!("{picture}?size={}", web_size(pixels)),
        None => url.to_owned(),
    }
}

/// A picture of a product of Discord's shop: an avatar's decoration, or
/// with `part` a piece of a profile's frame.
pub fn shop_picture(sku: Snowflake, part: Option<&str>, moves: bool) -> String {
    let part = part.map(|part| format!("{part}/")).unwrap_or_default();
    format!("{CDN_BASE}/media/v1/collectibles-shop/{sku}/{part}{}", if moves { "animated" } else { "static" })
}

/// A custom emoji. `animated` selects the GIF; otherwise a static PNG.
pub fn emoji(emoji_id: Snowflake, animated: bool, pixels: u32) -> String {
    let extension = if animated { "gif" } else { "png" };
    format!(
        "{CDN_BASE}/emojis/{emoji_id}.{extension}?size={}",
        cdn_size(pixels)
    )
}

/// A sticker image. Format types: 1 PNG, 2 APNG, 3 Lottie (JSON, not an
/// image), 4 GIF. GIF stickers are only served from the media proxy.
pub fn sticker(sticker_id: Snowflake, format_type: u8) -> Option<String> {
    match format_type {
        1 | 2 => Some(format!("{MEDIA_BASE}/stickers/{sticker_id}.png?size=160")),
        4 => Some(format!("{MEDIA_BASE}/stickers/{sticker_id}.gif?size=160")),
        _ => None,
    }
}

/// Asks the media proxy for a downscaled copy of an attachment or embed image.
/// Only meaningful for `media.discordapp.net` URLs; others are returned as is.
pub fn resized(proxy_url: &str, width: u32, height: u32) -> String {
    if !proxy_url.starts_with(MEDIA_BASE) {
        return proxy_url.to_owned();
    }
    let separator = if proxy_url.contains('?') { '&' } else { '?' };
    format!("{proxy_url}{separator}width={width}&height={height}")
}

/// A still frame of a video on the media proxy, at `width` x `height`, as
/// the web client asks for a video attachment's poster:
/// `{proxy_url}format=webp&width=W&height=H` (the proxy URL Discord hands out
/// already ends in `&`). Anything not on the proxy is returned as is.
pub fn video_poster(proxy_url: &str, width: u32, height: u32) -> String {
    if !proxy_url.starts_with(MEDIA_BASE) {
        return proxy_url.to_owned();
    }
    let separator = match proxy_url.chars().last() {
        Some('?' | '&') => "",
        _ if proxy_url.contains('?') => "&",
        _ => "?",
    };
    format!("{proxy_url}{separator}format=webp&width={width}&height={height}")
}

/// Downloads a media URL without credentials.
pub async fn fetch(url: &str) -> Result<Vec<u8>> {
    fetch_up_to(&CLIENT, url, MAX_DOWNLOAD_BYTES).await
}

/// The largest file saved on request (a video, say).
const MAX_SAVE_BYTES: usize = 1024 * 1024 * 1024;

/// Downloads a media URL to save it: like [`fetch`], with room for videos.
pub async fn fetch_to_save(url: &str) -> Result<Vec<u8>> {
    fetch_up_to(&CLIENT, url, MAX_SAVE_BYTES).await
}

/// [`fetch_to_save`], written to `path` as it arrives rather than held in
/// memory (a phone has little).
pub async fn save(url: &str, path: &std::path::Path) -> Result<()> {
    use futures_util::StreamExt as _;
    use std::io::Write as _;
    let response = answered(CLIENT.get(url).send()).await?.error_for_status()?;
    let disk = |error: std::io::Error| Error::Other(error.to_string());
    let mut file = std::fs::File::create(path).map_err(disk)?;
    let mut total = 0;
    let mut body = Box::pin(response.bytes_stream());
    while let Some(piece) = answered(async { body.next().await.transpose() }).await? {
        total += piece.len();
        if total > MAX_SAVE_BYTES {
            return Err(Error::TooLarge);
        }
        file.write_all(&piece).map_err(disk)?;
    }
    Ok(())
}

async fn fetch_up_to(client: &wreq::Client, url: &str, most: usize) -> Result<Vec<u8>> {
    use futures_util::StreamExt as _;
    let response = answered(client.get(url).send()).await?.error_for_status()?;
    let length = response.content_length().unwrap_or(0) as usize;
    if length > most {
        return Err(Error::TooLarge);
    }
    // Not all of `length` ahead: it is only what the server says.
    let mut bytes = Vec::with_capacity(length.min(MAX_DOWNLOAD_BYTES));
    let mut body = Box::pin(response.bytes_stream());
    while let Some(more) = answered(async { body.next().await.transpose() }).await? {
        // Not every server says how long the file is.
        if bytes.len() + more.len() > most {
            return Err(Error::TooLarge);
        }
        bytes.extend_from_slice(&more);
    }
    Ok(bytes)
}

/// Warms up an Activity's host before it launches, as the web client does
/// alongside the proxy ticket (capture `14-activities`): a `no-cors` fetch of
/// `https://{app}.discordsays.com/.discord/prewarm` from the discord.com
/// page, so `referer: https://discord.com/`, cross-site, no credentials.
/// The answer is not needed.
pub async fn activity_prewarm(application_id: Snowflake) -> Result<()> {
    use kc_core::super_properties as identity;
    let request = CLIENT
        .get(format!("https://{application_id}.discordsays.com/.discord/prewarm"))
        .orig_headers(crate::browser::fetch_order())
        .header("accept", "*/*")
        .header("accept-language", crate::browser::ACCEPT_LANGUAGE)
        .header("priority", "u=1, i")
        .header("referer", "https://discord.com/")
        .header("sec-ch-ua", identity::sec_ch_ua())
        .header("sec-ch-ua-mobile", "?0")
        .header("sec-ch-ua-platform", "\"Windows\"")
        .header("sec-fetch-dest", "empty")
        .header("sec-fetch-mode", "no-cors")
        .header("sec-fetch-site", "cross-site");
    answered(request.send()).await?;
    Ok(())
}

/// One bounded piece (`start..=end`) of a media file, read as it arrives.
/// For hosts that refuse to send a whole file in one response (YouTube's
/// video servers answer anything but a closed byte range with 403).
pub struct RangePiece {
    /// The whole file's length, from `Content-Range`.
    pub total: Option<u64>,
    pub content_type: Option<String>,
    body: Body,
}

type Body = std::pin::Pin<Box<dyn futures_util::Stream<Item = wreq::Result<Vec<u8>>> + Send>>;

impl RangePiece {
    /// The next bytes of the piece, or `None` at its end.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>> {
        use futures_util::StreamExt as _;
        answered(async { self.body.next().await.transpose() }).await
    }
}

/// Starts fetching bytes `start..=end` of `url` with these request
/// headers (a site's own, as yt-dlp reports them). No credentials.
pub async fn fetch_range(url: &str, headers: &[(String, String)], start: u64, end: u64) -> Result<RangePiece> {
    fetch_range_with(&CLIENT, url, headers, start, Some(end)).await
}

/// Starts fetching `url` from byte `start` on, as a browser's player does.
pub async fn fetch_onward(url: &str, start: u64) -> Result<RangePiece> {
    fetch_range_with(&CLIENT, url, &[], start, None).await
}

async fn fetch_range_with(
    client: &wreq::Client,
    url: &str,
    headers: &[(String, String)],
    start: u64,
    end: Option<u64>,
) -> Result<RangePiece> {
    let end = end.map(|end| end.to_string()).unwrap_or_default();
    let mut request = client.get(url).header("range", format!("bytes={start}-{end}"));
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let response = answered(request.send()).await?.error_for_status()?;
    // Anything else (a redirect not followed, say) has no bytes of the file.
    let status = response.status().as_u16();
    if status == 200 && start > 0 {
        return Err(Error::Other("the site sent the whole video instead of a part".to_owned()));
    }
    if status != 200 && status != 206 {
        return Err(Error::Other(format!("the site answered {} instead of the video", response.status())));
    }
    let header = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok()).map(str::to_owned);
    let total = header("content-range")
        .and_then(|range| range.rsplit('/').next().and_then(|total| total.trim().parse().ok()))
        .or_else(|| (response.status().as_u16() == 200).then(|| response.content_length()).flatten());
    let content_type = header("content-type");
    use futures_util::StreamExt as _;
    let body: Body = Box::pin(response.bytes_stream().map(|piece| piece.map(|bytes| bytes.to_vec())));
    Ok(RangePiece { total, content_type, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_at_its_full_size() {
        let id = Snowflake::new(5);
        let still = full_size(&user_avatar(id, Some("abc"), 160));
        assert_eq!(still, (format!("{CDN_BASE}/avatars/5/abc.png?size=4096"), false));
        let moving = full_size(&member_avatar(Snowflake::new(7), id, "a_bc", 160));
        assert_eq!(moving, (format!("{CDN_BASE}/guilds/7/users/5/avatars/a_bc.gif?size=4096"), true));
        // The default ones have one size.
        assert_eq!(full_size(&default_avatar(id)), (default_avatar(id), false));
    }
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    /// A server for one request: ten bytes in each of `pieces`, a quarter
    /// of [`SILENCE`] apart, then silence with the connection open (so a
    /// `length` longer than what it sends is a server that stopped).
    async fn slow_server(pieces: usize, length: Option<usize>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0; 4096]).await;
            let length = length.map_or_else(String::new, |length| format!("content-length: {length}\r\n"));
            let head = format!("HTTP/1.1 200 OK\r\n{length}connection: close\r\n\r\n");
            socket.write_all(head.as_bytes()).await.unwrap();
            for _ in 0..pieces {
                tokio::time::sleep(SILENCE / 4).await;
                if socket.write_all(&[7; 10]).await.is_err() {
                    return;
                }
            }
            tokio::time::sleep(SILENCE * 20).await;
        });
        url
    }

    fn client() -> wreq::Client {
        crate::browser::client_builder().build().unwrap()
    }

    /// Runs `check` until nothing held this program up on the way: a slow
    /// computer can hold the server here for as long as [`SILENCE`], and is
    /// then rightly taken for silent. Where that is so every time there is
    /// nothing to learn from it.
    async fn undisturbed<T>(check: impl AsyncFn() -> T) -> Option<T> {
        for _ in 0..20 {
            let late = std::cell::Cell::new(false);
            let watch = async {
                loop {
                    let began = std::time::Instant::now();
                    tokio::time::sleep(SILENCE / 16).await;
                    late.set(late.get() || began.elapsed() > SILENCE / 4);
                }
            };
            let result = tokio::select! {
                result = check() => result,
                () = watch => unreachable!(),
            };
            if !late.get() {
                return Some(result);
            }
        }
        eprintln!("too busy a computer to tell a silent server");
        None
    }

    #[tokio::test]
    async fn a_long_download_is_no_silence_but_a_stopped_one_is() {
        // Twice as long as a server may be silent.
        let whole = undisturbed(async || {
            let url = slow_server(8, Some(80)).await;
            fetch_up_to(&client(), &url, 1000).await.map(|bytes| bytes.len())
        });
        assert!(whole.await.is_none_or(|got| got.is_ok_and(|length| length == 80)));
        let url = slow_server(2, Some(80)).await;
        assert!(fetch_up_to(&client(), &url, 1000).await.is_err());
    }

    #[tokio::test]
    async fn a_download_of_unknown_length_stops_at_the_limit() {
        // Its end would never come.
        let stopped = undisturbed(async || {
            let url = slow_server(6, None).await;
            fetch_up_to(&client(), &url, 40).await.map(|bytes| bytes.len())
        });
        assert!(matches!(stopped.await, None | Some(Err(Error::TooLarge))));
    }

    /// The player takes a video as fast as it shows it.
    #[tokio::test]
    async fn a_paused_video_goes_on() {
        let read = undisturbed(async || {
            let url = slow_server(4, Some(40)).await;
            let mut piece = fetch_range_with(&client(), &url, &[], 0, Some(39)).await?;
            let mut read = piece.next().await?.map_or(0, |bytes| bytes.len());
            tokio::time::sleep(SILENCE * 2).await;
            while let Some(bytes) = piece.next().await? {
                read += bytes.len();
            }
            Ok::<_, Error>(read)
        });
        assert!(read.await.is_none_or(|read| read.is_ok_and(|read| read == 40)));
    }

    #[test]
    fn avatar_sizes_round_up_to_a_power_of_two() {
        let id = Snowflake::new(80351110224678912);
        assert_eq!(
            user_avatar(id, Some("abc"), 40),
            "https://cdn.discordapp.com/avatars/80351110224678912/abc.png?size=64"
        );
    }

    #[test]
    fn what_moves_has_an_address_for_it() {
        let id = Snowflake::new(7);
        assert_eq!(
            moving(&user_banner(id, "a_12", 600), 800).as_deref(),
            Some("https://cdn.discordapp.com/banners/7/a_12.webp?size=1024&animated=true")
        );
        assert_eq!(moving(&user_avatar(id, Some("12"), 80), 80), None);
        assert_eq!(moving(&user_avatar(id, None, 80), 80), None);
        assert_eq!(shop_picture(id, Some("x"), false), "https://cdn.discordapp.com/media/v1/collectibles-shop/7/x/static");
    }

    #[test]
    fn missing_avatar_uses_the_default_set() {
        let id = Snowflake::new(80351110224678912);
        let url = user_avatar(id, None, 40);
        assert!(url.starts_with("https://cdn.discordapp.com/embed/avatars/"));
        assert!(url.ends_with(".png"));
    }

    #[test]
    fn animated_emoji_use_gif() {
        let id = Snowflake::new(1);
        assert!(emoji(id, true, 48).contains("/emojis/1.gif?size=64"));
        assert!(emoji(id, false, 48).contains("/emojis/1.png?size=64"));
    }

    #[test]
    fn resize_only_touches_the_media_proxy() {
        assert_eq!(
            resized(
                "https://media.discordapp.net/attachments/1/2/a.png",
                400,
                300
            ),
            "https://media.discordapp.net/attachments/1/2/a.png?width=400&height=300"
        );
        assert_eq!(
            resized("https://example.com/a.png", 400, 300),
            "https://example.com/a.png"
        );
    }

    #[test]
    fn a_video_poster_is_asked_for_as_the_web_client_does() {
        // Capture 07-search: `…mp4?ex=…&is=…&hm=…&format=webp&width=550&height=309`.
        assert_eq!(
            video_poster(
                "https://media.discordapp.net/attachments/1/2/a.mp4?ex=1&is=2&hm=3&",
                550,
                309
            ),
            "https://media.discordapp.net/attachments/1/2/a.mp4?ex=1&is=2&hm=3&format=webp&width=550&height=309"
        );
        assert_eq!(
            video_poster(
                "https://media.discordapp.net/attachments/1/2/a.mp4",
                550,
                309
            ),
            "https://media.discordapp.net/attachments/1/2/a.mp4?format=webp&width=550&height=309"
        );
        assert_eq!(
            video_poster(
                "https://media.discordapp.net/attachments/1/2/a.mp4?ex=1",
                550,
                309
            ),
            "https://media.discordapp.net/attachments/1/2/a.mp4?ex=1&format=webp&width=550&height=309"
        );
        assert_eq!(
            video_poster("file:///logs/a.mp4", 550, 309),
            "file:///logs/a.mp4"
        );
    }
}
