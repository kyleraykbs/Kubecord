//! A video sent in a chat, fetched once into a temporary file while it
//! plays. GStreamer reads it from [`crate::media_proxy`], anywhere and as
//! often as it likes; Discord's server is read from front to back.
//!
//! The players of browsers do this too. Without it, a file whose sound lies
//! far from its picture (a fragmented MP4 of a capture card: 40 MB of
//! picture, then the sound to it) had GStreamer jump back and forth, asking
//! the server for the same megabytes over and over, and a connection slower
//! than the video made a slide show of it.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

/// What is fetched and kept as one.
const BLOCK: u64 = 256 * 1024;
/// How far ahead of what was read is fetched.
const AHEAD: u64 = 128 * 1024 * 1024;
/// A read this many blocks before the front waits for it; one further off
/// gets a request of its own, for [`JUMP`] blocks.
const NEAR: u64 = 8;
const JUMP: u64 = 4;
/// Nothing was read of what came from front to back for this long: the video
/// was moved to somewhere else, and that goes on from there.
const LEFT: Duration = Duration::from_millis(1000);
/// How often in a row a request may fail before the video has.
const TRIES: u32 = 12;

#[derive(Clone, Copy, PartialEq)]
enum Held {
    No,
    /// From front to back.
    Front,
    /// By a request of its own.
    Jump,
}

struct State {
    file: File,
    total: Option<u64>,
    content_type: Option<String>,
    held: Vec<Held>,
    /// The next block from front to back, and how often it was moved.
    front: u64,
    moves: u64,
    /// The furthest read of those, and when there was one.
    read: u64,
    read_at: Instant,
    /// Blocks on their way by a request of their own.
    coming: Vec<u64>,
    fetched: u64,
    failed: bool,
    closed: bool,
}

pub(crate) struct VideoCache {
    url: String,
    path: PathBuf,
    state: Mutex<State>,
    changed: Notify,
}

impl VideoCache {
    /// Begins to fetch `url`.
    pub(crate) fn start(runtime: &tokio::runtime::Runtime, url: &str, name: &str) -> std::io::Result<Arc<Self>> {
        remove_old();
        let path = std::env::temp_dir().join(format!("{PREFIX}{name}"));
        let file = File::options().read(true).write(true).create_new(true).open(&path)?;
        let cache = Arc::new(Self {
            url: url.to_owned(),
            path,
            state: Mutex::new(State {
                file,
                total: None,
                content_type: None,
                held: Vec::new(),
                front: 0,
                moves: 0,
                read: 0,
                read_at: Instant::now(),
                coming: Vec::new(),
                fetched: 0,
                failed: false,
                closed: false,
            }),
            changed: Notify::new(),
        });
        let fetching = cache.clone();
        runtime.spawn(async move {
            // Closed, it is let go in the middle of whatever it waits for.
            tokio::select! {
                () = fetching.closed() => {}
                () = fetching.fetch_front() => {}
            }
        });
        Ok(cache)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Nobody plays it any more.
    pub(crate) fn close(&self) {
        self.state().closed = true;
        self.changed.notify_waiters();
    }

    async fn closed(&self) {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if self.state().closed {
                return;
            }
            changed.await;
        }
    }

    /// The whole length and kind, once the server has said. `None` if it
    /// does not.
    pub(crate) async fn about(&self) -> Option<(u64, Option<String>)> {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let state = self.state();
                if let Some(total) = state.total {
                    return Some((total, state.content_type.clone()));
                }
                if state.failed || state.closed {
                    return None;
                }
            }
            changed.await;
        }
    }

    /// The bytes from `at` on, as many as are kept together, once they are
    /// here. `None` when they will not come.
    pub(crate) async fn read(self: &Arc<Self>, at: u64) -> Option<Vec<u8>> {
        let block = at / BLOCK;
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut state = self.state();
                let state = &mut *state;
                let total = state.total?;
                if state.closed || at >= total {
                    return None;
                }
                let held = state.held[block as usize];
                if held != Held::No {
                    if held == Held::Front {
                        (state.read, state.read_at) = (block, Instant::now());
                    }
                    let end = ((block + 1) * BLOCK).min(total);
                    let mut bytes = vec![0; (end - at) as usize];
                    state.file.seek(SeekFrom::Start(at)).ok()?;
                    state.file.read_exact(&mut bytes).ok()?;
                    return Some(bytes);
                }
                if state.failed {
                    return None;
                }
                if (state.front..state.front + NEAR).contains(&block) {
                    // On its way.
                    (state.read, state.read_at) = (block, Instant::now());
                } else if !state.coming.contains(&block) {
                    if state.read_at.elapsed() > LEFT {
                        state.front = block;
                        state.moves += 1;
                        (state.read, state.read_at) = (block, Instant::now());
                        self.changed.notify_waiters();
                        continue;
                    }
                    let end = (block + JUMP).min(state.held.len() as u64);
                    let wanted: Vec<u64> = (block..end).take_while(|&n| state.held[n as usize] == Held::No && !state.coming.contains(&n)).collect();
                    state.coming.extend(&wanted);
                    tokio::spawn(self.clone().fetch_jump(wanted, total));
                }
            }
            changed.await;
        }
    }

    fn keep(&self, block: u64, bytes: &[u8], how: Held) -> std::io::Result<()> {
        let mut state = self.state();
        state.file.seek(SeekFrom::Start(block * BLOCK))?;
        state.file.write_all(bytes)?;
        state.held[block as usize] = how;
        state.fetched += bytes.len() as u64;
        drop(state);
        self.changed.notify_waiters();
        Ok(())
    }

    /// Fetches `blocks`, which follow one another.
    async fn fetch_jump(self: Arc<Self>, blocks: Vec<u64>, total: u64) {
        let (Some(&first), Some(&last)) = (blocks.first(), blocks.last()) else { return };
        let got = async {
            let mut piece = kc_http::cdn::fetch_onward(&self.url, first * BLOCK).await?;
            let wanted = (((last + 1) * BLOCK).min(total) - first * BLOCK) as usize;
            let mut bytes = Vec::with_capacity(wanted);
            while bytes.len() < wanted
                && let Some(more) = piece.next().await?
            {
                bytes.extend(more);
            }
            bytes.truncate(wanted);
            Ok::<_, kc_http::Error>(bytes)
        };
        let got = tokio::select! {
            () = self.closed() => return,
            got = got => got,
        };
        match got {
            Ok(bytes) => {
                for (block, bytes) in blocks.iter().zip(bytes.chunks(BLOCK as usize)) {
                    if bytes.len() as u64 == (total - block * BLOCK).min(BLOCK) {
                        let _ = self.keep(*block, bytes, Held::Jump);
                    }
                }
            }
            // Who waits for it asks again.
            Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
        self.state().coming.retain(|block| !blocks.contains(block));
        self.changed.notify_waiters();
    }

    async fn fetch_front(&self) {
        let mut failures = 0;
        loop {
            // Where to go on, once there is something to fetch.
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let next = {
                let mut state = self.state();
                if state.closed {
                    return;
                }
                while state.held.get(state.front as usize).is_some_and(|held| *held != Held::No) {
                    state.front += 1;
                }
                let whole = state.total.is_some() && state.front >= state.held.len() as u64;
                (!whole && state.front * BLOCK <= state.read * BLOCK + AHEAD).then_some((state.front, state.moves, state.total))
            };
            let Some((first, moves, total)) = next else {
                changed.await;
                continue;
            };
            match self.fetch_from(first, moves, total, &mut failures).await {
                Ok(()) => {}
                Err(error) => {
                    failures += 1;
                    if failures >= TRIES {
                        tracing::warn!(%error, "a video could not be fetched");
                        self.state().failed = true;
                        self.changed.notify_waiters();
                        return;
                    }
                    tracing::info!(%error, failures, "fetching a video goes on in a moment");
                    tokio::time::sleep(Duration::from_millis(100 << failures.min(6))).await;
                }
            }
        }
    }

    /// One request, until its end, a block that is here, or another place.
    async fn fetch_from(&self, first: u64, moves: u64, total: Option<u64>, failures: &mut u32) -> Result<(), String> {
        let mut piece = kc_http::cdn::fetch_onward(&self.url, first * BLOCK).await.map_err(|error| error.to_string())?;
        let total = match total.or(piece.total) {
            Some(total) if total > 0 => total,
            _ => return Err("the server did not say how long it is".to_owned()),
        };
        {
            let mut state = self.state();
            if state.total.is_none() {
                state.total = Some(total);
                state.content_type = piece.content_type.clone();
                state.held = vec![Held::No; total.div_ceil(BLOCK) as usize];
                drop(state);
                self.changed.notify_waiters();
            }
        }
        let (mut block, mut bytes) = (first, Vec::with_capacity(BLOCK as usize));
        while let Some(more) = piece.next().await.map_err(|error| error.to_string())? {
            bytes.extend(more);
            loop {
                let length = (total - block * BLOCK).min(BLOCK) as usize;
                if bytes.len() < length {
                    break;
                }
                self.keep(block, &bytes[..length], Held::Front).map_err(|error| error.to_string())?;
                bytes.drain(..length);
                *failures = 0;
                block += 1;
                let mut state = self.state();
                if state.moves != moves {
                    return Ok(());
                }
                state.front = block;
                if state.closed || state.held.get(block as usize).is_none_or(|held| *held != Held::No) {
                    return Ok(());
                }
            }
            // Far enough ahead: the rest waits in the connection.
            loop {
                let changed = self.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                {
                    let state = self.state();
                    if state.closed || state.moves != moves {
                        return Ok(());
                    }
                    if block * BLOCK <= state.read * BLOCK + AHEAD {
                        break;
                    }
                }
                changed.await;
            }
        }
        Err("the connection ended early".to_owned())
    }

    /// How many bytes have come, of how many, and whether there is nothing
    /// more to wait for.
    pub(crate) fn progress(&self) -> (u64, Option<u64>, bool) {
        let state = self.state();
        let full = state.total.is_some_and(|_| state.front >= state.held.len() as u64) || state.front * BLOCK > state.read * BLOCK + AHEAD;
        (state.fetched, state.total, full || state.failed)
    }
}

impl Drop for VideoCache {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

const PREFIX: &str = "kubecord-video-";

/// Files a crash left behind.
fn remove_old() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for entry in entries.flatten() {
        let old = || entry.metadata().ok()?.modified().ok()?.elapsed().ok().map(|age| age > Duration::from_secs(24 * 60 * 60));
        if entry.file_name().to_string_lossy().starts_with(PREFIX) && old().unwrap_or(false) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    fn byte(at: u64) -> u8 {
        (at / 1000 + at) as u8
    }

    /// Serves `total` bytes from anywhere, and hangs up after `cut` of them
    /// each time. Notes where each request began.
    async fn server(total: u64, cut: u64, asked: Arc<Mutex<Vec<u64>>>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/v.mp4", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let asked = asked.clone();
                tokio::spawn(async move {
                    let mut head = [0; 8192];
                    let read = socket.read(&mut head).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&head[..read]).to_lowercase();
                    let from: u64 = head.split("range: bytes=").nth(1).and_then(|rest| rest.split('-').next()?.parse().ok()).unwrap_or(0);
                    asked.lock().unwrap().push(from);
                    let answer = format!("HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{total}\r\n\r\n", total - from, total - 1);
                    let _ = socket.write_all(answer.as_bytes()).await;
                    let bytes: Vec<u8> = (from..total.min(from + cut)).map(byte).collect();
                    let _ = socket.write_all(&bytes).await;
                });
            }
        });
        address
    }

    fn check(total: u64, cut: u64, places: &[u64]) -> Vec<u64> {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let asked = Arc::<Mutex<Vec<u64>>>::default();
        let url = runtime.block_on(server(total, cut, asked.clone()));
        let name = format!("test-{}-{total}-{cut}", std::process::id());
        let cache = VideoCache::start(&runtime, &url, &name).unwrap();
        runtime.block_on(async {
            let known = tokio::time::timeout(Duration::from_secs(60), cache.about()).await.expect("the server's answer");
            assert_eq!(known, Some((total, Some("video/mp4".to_owned()))));
            for &place in places {
                let got = tokio::time::timeout(Duration::from_secs(60), cache.read(place)).await.expect("a part").expect("bytes");
                assert!(!got.is_empty() && got.iter().zip(place..).all(|(got, at)| *got == byte(at)), "at {place}");
            }
        });
        let path = cache.path.clone();
        cache.close();
        drop(cache);
        drop(runtime);
        assert!(!path.exists(), "its file is gone");
        asked.lock().unwrap().clone()
    }

    #[test]
    fn it_is_read_from_anywhere() {
        let total = 9_000_001;
        check(total, u64::MAX / 2, &[0, 300_000, total - 1, 8_000_000, 5, 4_000_000]);
    }

    #[test]
    fn a_lost_connection_is_made_anew_where_it_was() {
        let every: Vec<u64> = (0..12).map(|n| n * BLOCK).collect();
        let asked = check(12 * BLOCK, 3 * BLOCK + 10, &every);
        assert!(asked.contains(&(3 * BLOCK)) && asked.iter().filter(|from| **from == 0).count() == 1, "{asked:?}");
    }
}
