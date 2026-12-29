//! What a link to media is, judged by its address alone.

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
