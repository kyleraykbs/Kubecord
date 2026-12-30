//! What a link is, judged by its address alone.

use std::sync::LazyLock;

use regex::Regex;

/// Whether `url` is served by a GIF provider (its videos are GIFs: short,
/// silent, meant to loop).
pub fn is_gif_host(url: &str) -> bool {
    let host = url
        .split("://")
        .nth(1)
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .unwrap_or("")
        .to_ascii_lowercase();
    ["klipy.com", "tenor.com", "giphy.com"]
        .iter()
        .any(|provider| host == *provider || host.ends_with(&format!(".{provider}")))
}

/// Whether two links name the same thing, ignoring the query string (Discord
/// signs attachment links with `?ex=..&is=..&hm=..`, drops that from an
/// embed's `url`, and may re-sign it) and which of Discord's two media hosts
/// serves it. Text with a link in it is not that link: what follows the link
/// would pass for its query string.
pub fn same_link(a: &str, b: &str) -> bool {
    if [a, b].iter().any(|link| link.contains(char::is_whitespace)) {
        return false;
    }
    let bare = |url: &str| {
        url.split(['?', '#']).next().unwrap_or(url).replacen(
            "//media.discordapp.net/",
            "//cdn.discordapp.com/",
            1,
        )
    };
    bare(a) == bare(b)
}

/// Invite codes from any `discord.gg/…` or `discord.com/invite/…` link in text.
pub fn invite_codes(content: &str) -> Vec<String> {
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
pub fn discord_media_links(content: &str) -> Vec<String> {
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

/// What a Discord media link points at, from its file extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkMedia {
    Gif,
    Image,
    Video,
}

pub fn link_media_kind(url: &str) -> Option<LinkMedia> {
    let path = url.split(['?', '#']).next()?.to_ascii_lowercase();
    let extension = path.rsplit_once('.')?.1;
    match extension {
        "gif" => Some(LinkMedia::Gif),
        "png" | "jpg" | "jpeg" | "webp" | "avif" => Some(LinkMedia::Image),
        "mp4" | "webm" | "mov" | "m4v" => Some(LinkMedia::Video),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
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
