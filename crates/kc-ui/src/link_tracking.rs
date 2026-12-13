//! Remove Link Tracking (Settings → Features): before a message is sent or
//! edited, the tracking parameters (`utm_…`, `fbclid`, YouTube's `si`, …)
//! come out of the http(s) links in its text. Everything else stays byte
//! for byte as typed: code blocks and inline code are left alone, as is a
//! masked link's visible text, and a link loses nothing but those
//! parameters (its `?` too when none is left).

use std::sync::LazyLock;

use regex::Regex;

/// Parameters that only ever track, on any site.
const EVERYWHERE: &[&str] = &[
    "fbclid", "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "msclkid", "mc_cid", "mc_eid",
    "igshid", "igsh", "_hsenc", "_hsmi", "__hssc", "__hstc", "__hsfp", "hsctatracking", "yclid",
    "twclid", "ttclid", "li_fat_id", "mkt_tok", "spm", "_ga", "_gl", "oly_anon_id", "oly_enc_id",
    "vero_id", "wickedid", "rb_clickid", "s_cid",
];

/// Whether `host` is `domain` or one of its subdomains.
fn on(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
}

/// Whether the parameter `name=value` of a link to `host`/`path` only
/// tracks who shared it or where it was clicked.
fn tracks(host: &str, path: &str, name: &str, value: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if name.starts_with("utm_") || EVERYWHERE.contains(&name.as_str()) {
        return true;
    }
    let youtube = on(host, "youtube.com") || on(host, "youtu.be");
    let twitter = on(host, "x.com") || on(host, "twitter.com");
    match name.as_str() {
        // The share sheets' "who shared this" id.
        "si" => youtube || on(host, "spotify.com") || on(host, "soundcloud.com"),
        "feature" => youtube && matches!(value, "share" | "shared" | "youtu.be"),
        "ref_src" | "ref_url" => twitter,
        // On a post, `s` names the app it was shared from and `t` the
        // sharer; elsewhere on X they may mean something.
        "s" | "t" => twitter && path.contains("/status/"),
        _ => false,
    }
}

/// One link with its tracking parameters taken out, or `None` when it has
/// none (so an untouched link is never rewritten).
fn clean_link(url: &str) -> Option<String> {
    let (before_fragment, fragment) = match url.find('#') {
        Some(at) => url.split_at(at),
        None => (url, ""),
    };
    let (base, query) = before_fragment.split_once('?')?;
    let after_scheme = base.split_once("://").map_or(base, |(_, rest)| rest);
    let (authority, path) = match after_scheme.find('/') {
        Some(at) => after_scheme.split_at(at),
        None => (after_scheme, ""),
    };
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let host = host.trim_end_matches('.');

    let parts: Vec<&str> = query.split('&').collect();
    let kept: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            part.is_empty() || !tracks(host, path, name, value)
        })
        .collect();
    if kept.len() == parts.len() {
        return None;
    }
    let kept: Vec<&str> = kept.into_iter().filter(|part| !part.is_empty()).collect();
    let mut out = base.to_owned();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    out.push_str(fragment);
    Some(out)
}

/// The byte ranges of `text` that are code (```blocks``` and `inline`),
/// which are left exactly as written.
fn code_ranges(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'\\' {
            at += 2;
            continue;
        }
        if bytes[at] != b'`' {
            at += 1;
            continue;
        }
        let run = bytes[at..].iter().take_while(|byte| **byte == b'`').count();
        // A block is fenced by three; inline code by a run of one or two
        // closed by the same run.
        let fence = if run >= 3 { "```" } else { &"``"[..run] };
        let open_end = at + fence.len();
        let close = text[open_end..].find(fence).map(|found| open_end + found);
        match close {
            Some(close) if run >= 3 || close > open_end => {
                let end = close + fence.len();
                ranges.push((at, end));
                at = end;
            }
            _ => at += run,
        }
    }
    ranges
}

/// `text` with tracking parameters removed from its links (see the module
/// documentation). Returns the text unchanged when nothing tracks.
pub(crate) fn strip_tracking(text: &str) -> String {
    // A link ends before whitespace and `<`/`>`, and not on closing
    // punctuation (as Discord's own link rule reads it).
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)https?://[^\s<>]*[^\s<>.,:;"')\]]"#).expect("a valid link regex")
    });
    // A masked link's visible text: `[text](` followed by a link.
    static MASKED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\[([^\[\]\n]*)\]\(\s*<?https?://").expect("a valid masked link regex")
    });
    if !text.contains("://") {
        return text.to_owned();
    }
    let mut protected = code_ranges(text);
    protected.extend(
        MASKED
            .captures_iter(text)
            .filter_map(|caps| caps.get(1))
            .map(|label| (label.start(), label.end())),
    );
    // The end of the protected range `at` is in.
    let skip_to = |at: usize| {
        protected
            .iter()
            .filter(|(start, end)| (*start..*end).contains(&at))
            .map(|(_, end)| *end)
            .max()
    };

    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(found) = LINK.find_at(text, from) {
        // In code or a masked link's text: look again after it (a match
        // from a masked link's text can run on into its link).
        if let Some(end) = skip_to(found.start()) {
            from = end;
            continue;
        }
        // A link running into code stops where the code starts.
        let end = protected
            .iter()
            .filter(|(start, _)| *start > found.start() && *start < found.end())
            .map(|(start, _)| *start)
            .min()
            .unwrap_or(found.end());
        from = end;
        if let Some(clean) = clean_link(&text[found.start()..end]) {
            out.push_str(&text[copied..found.start()]);
            out.push_str(&clean);
            copied = end;
        }
    }
    if copied == 0 {
        return text.to_owned();
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::strip_tracking;

    #[test]
    fn utm_and_click_ids_go() {
        assert_eq!(
            strip_tracking("see https://example.com/a?utm_source=x&utm_medium=y&id=3&fbclid=abc"),
            "see https://example.com/a?id=3"
        );
        assert_eq!(strip_tracking("https://example.com/?gclid=1"), "https://example.com/");
        assert_eq!(
            strip_tracking("https://shop.example/p?UTM_Campaign=a&msclkid=b#reviews"),
            "https://shop.example/p#reviews"
        );
    }

    #[test]
    fn untouched_text_is_byte_identical() {
        for text in [
            "no links here",
            "https://example.com/a?b=1&&c=2",
            "https://example.com/watch?v=abc&si=keep",
            "a link https://example.com. And more",
            "",
        ] {
            assert_eq!(strip_tracking(text), text);
        }
    }

    #[test]
    fn site_specific_parameters() {
        assert_eq!(
            strip_tracking("https://youtu.be/dQw4w9WgXcQ?si=Abc123"),
            "https://youtu.be/dQw4w9WgXcQ"
        );
        assert_eq!(
            strip_tracking("https://www.youtube.com/watch?v=dQw4w9WgXcQ&feature=share&t=42"),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42"
        );
        assert_eq!(
            strip_tracking("https://www.youtube.com/watch?v=x&feature=related"),
            "https://www.youtube.com/watch?v=x&feature=related"
        );
        assert_eq!(
            strip_tracking("https://open.spotify.com/track/1?si=9f8e"),
            "https://open.spotify.com/track/1"
        );
        assert_eq!(
            strip_tracking("https://x.com/user/status/123?s=20&t=AbC"),
            "https://x.com/user/status/123"
        );
        assert_eq!(
            strip_tracking("https://twitter.com/user?ref_src=twsrc%5Etfw&t=keep"),
            "https://twitter.com/user?t=keep"
        );
        assert_eq!(
            strip_tracking("https://www.instagram.com/p/x/?igsh=abc"),
            "https://www.instagram.com/p/x/"
        );
    }

    #[test]
    fn punctuation_after_a_link_stays() {
        assert_eq!(
            strip_tracking("(look: https://example.com/?utm_source=a), then."),
            "(look: https://example.com/), then."
        );
        assert_eq!(
            strip_tracking("\"https://example.com/x?a=1&utm_term=b\"."),
            "\"https://example.com/x?a=1\"."
        );
    }

    #[test]
    fn code_is_left_alone() {
        let text = "`https://example.com/?utm_source=a` and\n```\nhttps://example.com/?fbclid=1\n```\nbut https://example.com/?fbclid=2";
        assert_eq!(
            strip_tracking(text),
            "`https://example.com/?utm_source=a` and\n```\nhttps://example.com/?fbclid=1\n```\nbut https://example.com/"
        );
        assert_eq!(
            strip_tracking("``https://example.com/?utm_source=a``"),
            "``https://example.com/?utm_source=a``"
        );
    }

    #[test]
    fn masked_links_keep_their_text() {
        assert_eq!(
            strip_tracking("[https://example.com/?utm_source=a](https://example.com/?utm_source=a)"),
            "[https://example.com/?utm_source=a](https://example.com/)"
        );
        assert_eq!(
            strip_tracking("[docs](<https://example.com/d?x=1&utm_medium=b>)"),
            "[docs](<https://example.com/d?x=1>)"
        );
    }

    #[test]
    fn angle_bracket_links_lose_only_the_query() {
        assert_eq!(
            strip_tracking("<https://example.com/a?utm_source=x>"),
            "<https://example.com/a>"
        );
    }

    #[test]
    fn several_links() {
        assert_eq!(
            strip_tracking("https://a.example/?fbclid=1 https://b.example/?q=2 https://c.example/?gclid=3"),
            "https://a.example/ https://b.example/?q=2 https://c.example/"
        );
    }
}
