//! The connection Discord sees: Chrome's, not Rust's.
//!
//! Every client here is built on wreq, which speaks TLS through BoringSSL
//! (the library Chrome uses) and is set up with wreq-util's Chrome profile:
//! the TLS ClientHello (ciphers, extensions and their shuffling, GREASE,
//! key shares, ML-DSA signature algorithms, trust anchor IDs) and the HTTP/2
//! connection (settings, window sizes, pseudo-header order, priority) are
//! Chrome's. A rustls client is easy to tell apart from any browser.
//!
//! Only the connection comes from the profile: the request headers are
//! Kubecord's own ([`crate::client::browser_headers`]), which follow the
//! Chrome version in the user agent.

/// The newest Chrome whose connection wreq-util describes. Chrome 152 added
/// signature-algorithm GREASE and the trust anchors extension, and 154 sorts
/// the anchors; nothing later is known to change the connection, so it
/// stands for the Chrome version in the user agent too.
pub const CONNECTION_PROFILE: wreq_util::Profile = wreq_util::Profile::Chrome154;

/// Chrome's connection, without the profile's default headers (requests
/// carry their own).
pub fn emulation() -> wreq_util::Emulation {
    wreq_util::Emulation::builder()
        .profile(CONNECTION_PROFILE)
        .platform(wreq_util::Platform::Windows)
        .headers(false)
        .build()
}

/// The order Chrome 158 sends a page's `fetch()` headers in over HTTP/2,
/// after the pseudo-headers. Chrome reorders them itself (not the order the
/// page added them), the same way for every request and every Chrome
/// process: this list was read from Chrome's own wire traffic for each
/// header combination Kubecord sends (`tools/wirecheck`, 2026-12-02).
/// `cookie` is sent as one header field per cookie, as Chrome does.
pub const CHROME_FETCH_ORDER: &[&str] = &[
    "content-length",
    "x-captcha-rqtoken",
    "sec-ch-ua-platform",
    "authorization",
    "x-installation-id",
    "x-debug-options",
    "sec-ch-ua",
    "sec-ch-ua-mobile",
    "x-discord-timezone",
    "x-captcha-key",
    "x-context-properties",
    "x-super-properties",
    "x-audit-log-reason",
    "x-captcha-session-id",
    "x-discord-locale",
    "user-agent",
    "content-type",
    "x-fingerprint",
    "accept",
    "origin",
    "sec-fetch-site",
    "sec-fetch-mode",
    "sec-fetch-dest",
    "referer",
    "accept-encoding",
    "accept-language",
    "cookie",
    "priority",
];

/// [`CHROME_FETCH_ORDER`] as wreq applies it to a request: the fallback
/// for a set of headers [`crate::chrome_order`] doesn't have.
pub fn fetch_order() -> wreq::header::OrigHeaderMap {
    let mut order = wreq::header::OrigHeaderMap::with_capacity(CHROME_FETCH_ORDER.len());
    for name in CHROME_FETCH_ORDER {
        order.insert(*name);
    }
    order
}

/// The order Chrome sends exactly these headers in, from the table read off
/// Chrome's own traffic ([`crate::chrome_order`]): `content-length`, then
/// the set in Chrome's order for it, then the headers Chrome always puts
/// last. A set the table lacks falls back to [`CHROME_FETCH_ORDER`].
pub fn chrome_order(headers: &wreq::header::HeaderMap) -> wreq::header::OrigHeaderMap {
    use crate::chrome_order::{ORDERS, SUFFIX};
    let mut names: Vec<&str> = headers
        .keys()
        .map(|name| name.as_str())
        .filter(|name| *name != "content-length" && !SUFFIX.contains(name))
        .collect();
    names.sort_unstable();
    names.dedup();
    let Some((_, core)) = ORDERS.iter().find(|(set, _)| *set == names.as_slice()) else {
        tracing::debug!(?names, "no Chrome header order for this set; using the general one");
        return fetch_order();
    };
    let mut order = wreq::header::OrigHeaderMap::with_capacity(core.len() + SUFFIX.len() + 1);
    order.insert("content-length");
    for name in core.iter().chain(SUFFIX) {
        order.insert(*name);
    }
    order
}

/// Sends `request` with its headers in Chrome's order for the set it ends
/// up with (headers are added in several places, so the order is chosen
/// here, last).
pub async fn send(request: wreq::RequestBuilder) -> Result<wreq::Response, wreq::Error> {
    let (client, request) = request.build_split();
    let request = request?;
    let order = chrome_order(request.headers());
    wreq::RequestBuilder::from_parts(client, request)
        .orig_headers(order)
        .send()
        .await
}

/// What Chrome sends as `accept-language` with an en-US locale.
pub const ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";

/// Chrome's HTTP/2 connection, as the profile describes it, except for the
/// priority on each request's HEADERS frame. The profile gives every
/// request weight 256, which Chrome uses for a page navigation; a page's
/// `fetch()` gets weight 220 (sent as 219). Chrome makes each request depend
/// on the last still-open request of the same or higher priority; this
/// HTTP/2 library can only depend on stream 0, which is what Chrome sends
/// whenever no other request is in flight.
fn http2_options() -> wreq::http2::Http2Options {
    use wreq::http2::{Http2Options, PseudoId, PseudoOrder, SettingId, SettingsOrder, StreamDependency, StreamId};
    Http2Options::builder()
        .initial_window_size(6_291_456)
        .initial_connection_window_size(15_728_640)
        .max_header_list_size(262_144)
        .header_table_size(65_536)
        .enable_push(false)
        .headers_stream_dependency(StreamDependency::new(StreamId::zero(), 219, true))
        .headers_pseudo_order(
            PseudoOrder::builder()
                .extend([PseudoId::Method, PseudoId::Authority, PseudoId::Scheme, PseudoId::Path])
                .build(),
        )
        .settings_order(
            SettingsOrder::builder()
                .extend([
                    SettingId::HeaderTableSize,
                    SettingId::EnablePush,
                    SettingId::MaxConcurrentStreams,
                    SettingId::InitialWindowSize,
                    SettingId::MaxFrameSize,
                    SettingId::MaxHeaderListSize,
                    SettingId::EnableConnectProtocol,
                    SettingId::NoRfc7540Priorities,
                ])
                .build(),
        )
        .build()
}

/// What Chrome accepts, in its words (wreq's own default is worded and
/// ordered differently).
pub const ACCEPT_ENCODING: &str = "gzip, deflate, br, zstd";

/// A client builder with Chrome's connection, user agent and
/// `accept-encoding`. Responses are still decompressed: the decoder reads
/// the response's `content-encoding`, whoever set the request's header.
pub fn client_builder() -> wreq::ClientBuilder {
    let mut headers = wreq::header::HeaderMap::new();
    headers.insert(
        wreq::header::ACCEPT_ENCODING,
        wreq::header::HeaderValue::from_static(ACCEPT_ENCODING),
    );
    let builder = wreq::Client::builder()
        .emulation(emulation())
        .http2_options(http2_options())
        .user_agent(kc_core::super_properties::user_agent())
        .default_headers(headers);
    match keylog_path() {
        Some(path) => builder.tls_keylog(wreq::tls::keylog::KeyLog::from_file(path)),
        None => builder,
    }
}

/// Where to write TLS session keys, from `KUBECORD_KEYLOG`, so a packet
/// capture of Kubecord can be decrypted and compared with Chrome's
/// (`tools/wirecheck`). Off unless set: the keys decrypt everything sent,
/// the token included. `SSLKEYLOGFILE` is deliberately not read, so a
/// variable left set for another program never makes Kubecord log keys.
fn keylog_path() -> Option<std::path::PathBuf> {
    std::env::var_os("KUBECORD_KEYLOG")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
}

/// Opens a WebSocket (the gateway's, a voice server's) the way a page on
/// discord.com does in Chrome: Chrome's TLS, HTTP/1.1 (Chrome's WebSockets
/// do not use HTTP/2 here), and Chrome's handshake headers in its order and
/// capitalisation. Cloudflare refuses (403) a handshake with lowercase
/// header names.
pub async fn websocket(url: &str) -> Result<wreq::ws::WebSocket, wreq::Error> {
    let client = client_builder().build()?;
    let mut order = wreq::header::OrigHeaderMap::new();
    for name in [
        "Host",
        "Connection",
        "Pragma",
        "Cache-Control",
        "User-Agent",
        "Upgrade",
        "Origin",
        "Sec-WebSocket-Version",
        "Accept-Encoding",
        "Accept-Language",
        "Sec-WebSocket-Key",
        "Sec-WebSocket-Extensions",
    ] {
        order.insert(name);
    }
    client
        .websocket(url)
        .version(wreq::Version::HTTP_11)
        .orig_headers(order)
        .header("pragma", "no-cache")
        .header("cache-control", "no-cache")
        .header("origin", "https://discord.com")
        .header("accept-language", ACCEPT_LANGUAGE)
        // Chrome offers per-message compression. Discord declines it (its
        // gateway compresses with zlib-stream), so nothing arrives deflated.
        .header("sec-websocket-extensions", "permessage-deflate; client_max_window_bits")
        .send()
        .await?
        .into_websocket()
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use wreq::header::{HeaderMap, HeaderValue};

    fn order_of(names: &[&str]) -> Vec<String> {
        let mut headers = HeaderMap::new();
        for name in names {
            headers.insert(
                wreq::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_static("x"),
            );
        }
        let order = chrome_order(&headers);
        (&order).into_iter().map(|(name, _)| name.as_str().to_owned()).collect()
    }

    const BASE: &[&str] = &[
        "user-agent", "accept", "accept-language", "priority", "referer", "sec-ch-ua",
        "sec-ch-ua-mobile", "sec-ch-ua-platform", "sec-fetch-dest", "sec-fetch-mode",
        "sec-fetch-site", "x-discord-locale", "x-discord-timezone", "x-super-properties",
        "x-debug-options", "x-installation-id", "authorization",
    ];

    #[test]
    fn a_plain_request_is_in_chromes_order() {
        // Chrome 158 on the wire (tools/wirecheck), GET with a token.
        let order = order_of(BASE);
        let sent: Vec<&str> = order.iter().map(String::as_str).filter(|n| BASE.contains(n)).collect();
        assert_eq!(
            sent,
            [
                "sec-ch-ua-platform", "authorization", "x-installation-id", "x-debug-options",
                "sec-ch-ua", "sec-ch-ua-mobile", "x-discord-timezone", "x-super-properties",
                "x-discord-locale", "user-agent", "accept", "sec-fetch-site", "sec-fetch-mode",
                "sec-fetch-dest", "referer", "accept-language", "priority",
            ]
        );
        assert_eq!(order[0], "content-length");
    }

    #[test]
    fn the_order_depends_on_the_whole_set() {
        // Chrome put x-discord-original-md5 before x-super-properties with
        // x-context-properties present, and after it without.
        let mut with_context = BASE.to_vec();
        with_context.extend(["content-type", "x-context-properties", "x-discord-original-md5"]);
        let mut without = BASE.to_vec();
        without.extend(["content-type", "x-discord-original-md5"]);
        let position = |order: &[String], name: &str| order.iter().position(|n| n == name).unwrap();
        let a = order_of(&with_context);
        let b = order_of(&without);
        assert!(position(&a, "x-discord-original-md5") < position(&a, "x-super-properties"));
        assert!(position(&b, "x-discord-original-md5") > position(&b, "x-super-properties"));
    }

    #[test]
    fn every_header_set_kubecord_sends_is_in_the_table() {
        let optional = ["content-type", "x-context-properties", "x-audit-log-reason", "x-discord-original-md5"];
        for mask in 0..(1 << optional.len()) {
            for install in [true, false] {
                let mut names: Vec<&str> =
                    BASE.iter().copied().filter(|n| install || *n != "x-installation-id").collect();
                names.extend(optional.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, n)| *n));
                let mut sorted: Vec<&str> = names
                    .iter()
                    .copied()
                    .filter(|n| *n != "content-length" && !crate::chrome_order::SUFFIX.contains(n))
                    .collect();
                sorted.sort_unstable();
                assert!(
                    crate::chrome_order::ORDERS.iter().any(|(set, _)| *set == sorted.as_slice()),
                    "missing {sorted:?}"
                );
            }
        }
    }
}
