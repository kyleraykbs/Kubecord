//! A small HTTP server on 127.0.0.1 that hands GStreamer a site's video
//! the way the site wants it fetched. YouTube's video servers answer only
//! closed byte ranges (a plain GET, or `bytes=0-`, gets 403), and some
//! sites want particular headers; GStreamer's HTTP source does neither.
//! So GStreamer reads `http://127.0.0.1:PORT/<token>`, and this fetches
//! the real address in bounded pieces with the site's headers, answering
//! GStreamer's own ranges (seeking) as it goes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// How much is asked of the site per request. YouTube refuses ranges much
/// over 2 MiB (3 MiB gets 403; measured 2026-11).
const PIECE: u64 = 2 * 1024 * 1024;

struct Target {
    url: String,
    headers: Vec<(String, String)>,
    /// Learned from the first answer.
    total: Option<u64>,
    content_type: Option<String>,
}

struct Proxy {
    port: u16,
    targets: Arc<Mutex<HashMap<String, Target>>>,
}

static PROXY: OnceLock<Option<Proxy>> = OnceLock::new();

/// A local address GStreamer can read `url` from, fetched with `headers`.
/// `None` when the server could not start.
pub fn local_uri(runtime: &tokio::runtime::Runtime, url: &str, headers: Vec<(String, String)>) -> Option<String> {
    let proxy = PROXY
        .get_or_init(|| {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
            listener.set_nonblocking(true).ok()?;
            let port = listener.local_addr().ok()?.port();
            let targets: Arc<Mutex<HashMap<String, Target>>> = Arc::default();
            let served = targets.clone();
            let _guard = runtime.enter();
            let listener = TcpListener::from_std(listener).ok()?;
            runtime.spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let targets = served.clone();
                    tokio::spawn(async move {
                        if let Err(error) = serve(socket, targets).await {
                            tracing::debug!(%error, "media proxy connection ended");
                        }
                    });
                }
            });
            tracing::info!(port, "media proxy listening");
            Some(Proxy { port, targets })
        })
        .as_ref()?;
    let token = token();
    proxy.targets.lock().ok()?.insert(
        token.clone(),
        Target {
            url: url.to_owned(),
            headers,
            total: None,
            content_type: None,
        },
    );
    Some(format!("http://127.0.0.1:{}/{token}", proxy.port))
}

/// An unguessable path, so other programs on the machine cannot use the
/// server to fetch addresses.
fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for _ in 0..2 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        out.push_str(&format!("{:016x}", hasher.finish()));
    }
    out
}

/// The byte range a request asks for: `bytes=START-` or `bytes=START-END`.
fn requested_range(request: &str) -> Option<(u64, Option<u64>)> {
    let value = request
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim().eq_ignore_ascii_case("range").then(|| value.trim().to_owned())
        })?;
    let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
    Some((start.trim().parse().ok()?, end.trim().parse().ok()))
}

async fn serve(mut socket: TcpStream, targets: Arc<Mutex<HashMap<String, Target>>>) -> std::io::Result<()> {
    // The request head (GStreamer sends a small one).
    let mut head = Vec::new();
    let mut buffer = [0u8; 4096];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = socket.read(&mut buffer).await?;
        if read == 0 || head.len() > 64 * 1024 {
            return Ok(());
        }
        head.extend_from_slice(&buffer[..read]);
    }
    let request = String::from_utf8_lossy(&head).into_owned();
    let mut first = request.lines().next().unwrap_or_default().split_whitespace();
    let (method, path) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
    let token = path.trim_start_matches('/');
    let known = targets
        .lock()
        .ok()
        .and_then(|targets| targets.get(token).map(|t| (t.url.clone(), t.headers.clone(), t.total, t.content_type.clone())));
    let Some((url, headers, mut total, mut content_type)) = known else {
        socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(());
    };
    let range = requested_range(&request);
    let start = range.map_or(0, |(start, _)| start);
    tracing::debug!(?range, known_total = ?total, "media proxy request");

    // The first piece also tells the whole length. A range past the end is
    // refused by some sites (YouTube: 403), so a piece stops at the end
    // once that is known.
    let mut first_end = start + PIECE - 1;
    if let Some(total) = total {
        if start >= total {
            let answer = format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            socket.write_all(answer.as_bytes()).await?;
            return Ok(());
        }
        first_end = first_end.min(total - 1);
    }
    if let Some((_, Some(end))) = range {
        first_end = first_end.min(end.max(start));
    }
    let mut piece = match kc_http::cdn::fetch_range(&url, &headers, start, first_end).await {
        Ok(piece) => piece,
        Err(error) => {
            tracing::warn!(%error, "media proxy: the site refused the video");
            socket.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            return Ok(());
        }
    };
    if total.is_none() {
        total = piece.total;
        content_type = piece.content_type.clone();
        if let Ok(mut targets) = targets.lock()
            && let Some(target) = targets.get_mut(token)
        {
            target.total = total;
            target.content_type = content_type.clone();
        }
    }
    let Some(total) = total else {
        tracing::warn!("media proxy: the site did not say how long the video is");
        socket.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(());
    };
    if start >= total {
        let answer = format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        socket.write_all(answer.as_bytes()).await?;
        return Ok(());
    }
    let end = range.and_then(|(_, end)| end).unwrap_or(total - 1).min(total - 1);
    let length = end - start + 1;
    let kind = content_type.unwrap_or_else(|| "application/octet-stream".to_owned());
    let status = if range.is_some() { "206 Partial Content" } else { "200 OK" };
    let mut answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n"
    );
    if range.is_some() {
        answer.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
    }
    answer.push_str("\r\n");
    socket.write_all(answer.as_bytes()).await?;
    if method.eq_ignore_ascii_case("HEAD") {
        return Ok(());
    }

    // Piece after piece until the range is sent or GStreamer hangs up (it
    // does on a seek, and asks again from the new place).
    let mut sent: u64 = 0;
    let mut next_start = start;
    loop {
        while let Some(bytes) = piece.next().await.map_err(std::io::Error::other)? {
            let room = (length - sent) as usize;
            let bytes = &bytes[..bytes.len().min(room)];
            socket.write_all(bytes).await?;
            sent += bytes.len() as u64;
            if sent >= length {
                return Ok(());
            }
        }
        next_start = next_start.saturating_add(PIECE);
        if next_start > end {
            return Ok(());
        }
        let piece_end = (next_start + PIECE - 1).min(end);
        piece = kc_http::cdn::fetch_range(&url, &headers, next_start, piece_end)
            .await
            .map_err(std::io::Error::other)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_read_from_the_request() {
        let request = "GET /x HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=100-\r\n\r\n";
        assert_eq!(requested_range(request), Some((100, None)));
        assert_eq!(requested_range("GET / HTTP/1.1\r\nrange: bytes=5-9\r\n\r\n"), Some((5, Some(9))));
        assert_eq!(requested_range("GET / HTTP/1.1\r\n\r\n"), None);
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(token(), token());
        assert_eq!(token().len(), 32);
    }
}
