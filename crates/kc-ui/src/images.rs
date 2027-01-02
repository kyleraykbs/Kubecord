//! Asynchronous image loading for avatars, icons, emoji and media previews.
//!
//! Downloads and decoding run on the Tokio runtime; finished textures are
//! handed back to the GTK main loop. Images are cached in memory for the
//! session and on disk under the XDG cache directory.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gtk::gdk;
use gtk::prelude::*;
use libadwaita as adw;

/// How much of pictures (decoded) is kept in memory for showing again; the
/// least recently used go first. One on screen stays loaded all the same:
/// its widget holds it. By size: by number, 1500 of them could be over 1 GB.
const MEMORY_BYTES: usize = 96 * 1024 * 1024;
/// One that nothing shows is let go after this long without being asked for;
/// the copy on the disk brings it back.
const UNUSED_FOR: Duration = Duration::from_secs(3 * 60);
/// So many at once, to never hold a frame.
const LET_GO_AT_ONCE: usize = 200;
/// Disk cache entries untouched for this long are deleted at startup.
const DISK_MAX_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// A URL that failed is not requested again for this long. Media posted a
/// moment ago is sometimes not yet available from the proxy.
const RETRY_AFTER: Duration = Duration::from_secs(30);
/// How many media file downloads run at once. Requests beyond this queue and
/// start in request order, so the GIFs currently in view (built first) load
/// first instead of a whole grid racing and starving each other. Roughly the
/// number of tiles visible in the picker at a time.
const MAX_CONCURRENT_FILES: usize = 6;

type Callback = Box<dyn FnOnce(&gdk::Texture)>;
type FileCallback = Box<dyn FnOnce(Option<PathBuf>)>;

/// Things kept up to a total size, the least recently used dropped first.
pub(crate) struct Kept<T> {
    most: usize,
    size: usize,
    turn: u64,
    entries: HashMap<String, (T, usize, u64)>,
    /// The turns a while ago, to tell how old one is.
    turns: VecDeque<(Instant, u64)>,
}

impl<T: Clone> Kept<T> {
    pub(crate) fn new(most: usize) -> Self {
        Self { most, size: 0, turn: 0, entries: HashMap::new(), turns: VecDeque::new() }
    }

    pub(crate) fn get(&mut self, key: &str) -> Option<T> {
        self.turn += 1;
        let (value, _, used) = self.entries.get_mut(key)?;
        *used = self.turn;
        Some(value.clone())
    }

    /// Drops what was not asked for in `unused` before `now` and is not in
    /// use elsewhere, the oldest first, `most` at a time. Call it regularly:
    /// ages are told from the calls.
    pub(crate) fn drop_unused(&mut self, now: Instant, unused: Duration, most: usize, in_use: impl Fn(&T) -> bool) -> usize {
        self.turns.push_back((now, self.turn));
        let mut before = None;
        while let Some((at, turn)) = self.turns.front().copied()
            && now.duration_since(at) >= unused
        {
            before = Some((at, turn));
            self.turns.pop_front();
        }
        let Some((at, turn)) = before else { return 0 };
        // For what was too much this time.
        self.turns.push_front((at, turn));
        let mut old: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter(|(_, (value, _, used))| *used <= turn && !in_use(value))
            .map(|(key, (_, _, used))| (*used, key.clone()))
            .collect();
        old.sort_unstable();
        old.truncate(most);
        for (_, key) in &old {
            if let Some((_, size, _)) = self.entries.remove(key) {
                self.size -= size;
            }
        }
        old.len()
    }

    /// Keeps only the last used, up to this total size.
    pub(crate) fn trim(&mut self, most: usize) {
        let mut newest: Vec<(u64, String)> = self.entries.iter().map(|(key, (_, _, used))| (*used, key.clone())).collect();
        newest.sort_unstable_by(|a, b| b.cmp(a));
        let mut size = 0;
        for (_, key) in newest {
            let one = self.entries.get(&key).map_or(0, |(_, size, _)| *size);
            if size + one > most {
                self.entries.remove(&key);
                self.size -= one;
            } else {
                size += one;
            }
        }
    }

    pub(crate) fn put(&mut self, key: &str, value: T, size: usize) {
        self.turn += 1;
        if let Some((_, old, _)) = self.entries.insert(key.to_owned(), (value, size, self.turn)) {
            self.size -= old;
        }
        self.size += size;
        if self.size <= self.most {
            return;
        }
        // A tenth more than needed, so not every picture after this one
        // sorts them again.
        let mut oldest: Vec<(u64, String)> =
            self.entries.iter().map(|(key, (_, _, used))| (*used, key.clone())).collect();
        oldest.sort_unstable();
        for (_, key) in oldest {
            if self.size <= self.most / 10 * 9 {
                break;
            }
            if let Some((_, size, _)) = self.entries.remove(&key) {
                self.size -= size;
            }
        }
    }
}

struct Inner {
    runtime: Arc<tokio::runtime::Runtime>,
    directory: Option<PathBuf>,
    memory: RefCell<Kept<gdk::Texture>>,
    waiting: RefCell<HashMap<String, Vec<Callback>>>,
    failed: RefCell<HashMap<String, Instant>>,
    /// Told when a picture came or did not, by URL (see `loader_over`).
    settled: RefCell<HashMap<String, Vec<Box<dyn FnOnce(bool)>>>>,
    /// Downloads to a file (for video playback) in flight, by URL.
    files_waiting: RefCell<HashMap<String, Vec<FileCallback>>>,
    /// File downloads not yet started, in request order (url, extension), and
    /// how many are currently running, so no more than [`MAX_CONCURRENT_FILES`]
    /// run at once and the earliest-requested start first.
    file_queue: RefCell<VecDeque<(String, String)>>,
    file_active: Cell<usize>,
    file_results: async_channel::Sender<(String, Option<PathBuf>)>,
    results: async_channel::Sender<(String, Option<gdk::Texture>)>,
}

/// Shared image cache. Cheap to clone; lives on the GTK main thread.
#[derive(Clone)]
pub struct ImageCache {
    inner: Rc<Inner>,
}

impl ImageCache {
    pub fn new(runtime: Arc<tokio::runtime::Runtime>) -> Self {
        let directory = kc_core::paths::cache_dir()
            .ok()
            .map(|dir| dir.join("images"))
            .filter(|dir| std::fs::create_dir_all(dir).is_ok());
        if let Some(directory) = directory.clone() {
            runtime.spawn_blocking(move || prune(&directory));
        }

        let (results, receiver) = async_channel::unbounded::<(String, Option<gdk::Texture>)>();
        let (file_results, file_receiver) = async_channel::unbounded::<(String, Option<PathBuf>)>();
        let inner = Rc::new(Inner {
            runtime,
            directory,
            memory: RefCell::new(Kept::new(MEMORY_BYTES)),
            waiting: RefCell::new(HashMap::new()),
            failed: RefCell::new(HashMap::new()),
            settled: RefCell::new(HashMap::new()),
            results,
            files_waiting: RefCell::new(HashMap::new()),
            file_queue: RefCell::new(VecDeque::new()),
            file_active: Cell::new(0),
            file_results,
        });

        let weak = Rc::downgrade(&inner);
        glib::MainContext::default().spawn_local(async move {
            while let Ok((url, path)) = file_receiver.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                let callbacks = inner
                    .files_waiting
                    .borrow_mut()
                    .remove(&url)
                    .unwrap_or_default();
                crate::stalls::step("a media file arrives", || {
                    for callback in callbacks {
                        callback(path.clone());
                    }
                });
                // Free the slot this download held and start the next queued one.
                inner
                    .file_active
                    .set(inner.file_active.get().saturating_sub(1));
                inner.pump_files();
            }
        });

        let weak = Rc::downgrade(&inner);
        glib::MainContext::default().spawn_local(async move {
            while let Ok((url, texture)) = receiver.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                if let Some(texture) = &texture {
                    LOADED.with_borrow_mut(|loaded| {
                        if loaded.len() % 256 == 255 {
                            loaded.retain(|texture| texture.upgrade().is_some());
                        }
                        loaded.push(texture.downgrade());
                    });
                }
                // Tests and demos can hold an image back, as a slow network
                // would.
                let delay = DELIVERY_DELAY.get().map_or(0, |delay| delay(&url));
                if delay > 0 {
                    let weak = Rc::downgrade(&inner);
                    glib::timeout_add_local_once(std::time::Duration::from_millis(u64::from(delay)), move || {
                        if let Some(inner) = weak.upgrade() {
                            inner.deliver(url, texture);
                        }
                    });
                    continue;
                }
                inner.deliver(url, texture);
            }
        });

        Self { inner }
    }

    /// How many pictures are kept for showing again, and their bytes.
    pub(crate) fn kept(&self) -> (usize, usize) {
        let memory = self.inner.memory.borrow();
        (memory.entries.len(), memory.size)
    }

    /// Lets go of pictures nothing showed or asked for in a while.
    pub(crate) fn let_go_of_unused(&self) -> usize {
        // One held elsewhere too is shown: dropped here, it would be loaded
        // a second time beside itself.
        self.inner.memory.borrow_mut().drop_unused(Instant::now(), UNUSED_FOR, LET_GO_AT_ONCE, |texture| texture.ref_count() > 1)
    }

    /// Lets go of the pictures used longest ago, down to a third.
    pub(crate) fn trim(&self) {
        self.inner.memory.borrow_mut().trim(MEMORY_BYTES / 3);
    }

    /// For demos: `url` is `texture`, without asking anyone.
    pub(crate) fn show_at_once(&self, url: &str, texture: &gdk::Texture) {
        self.inner.remember(url, texture);
    }

    /// Calls `callback` with the image at `url`, immediately when cached.
    /// A URL that failed is retried only after [`RETRY_AFTER`].
    pub fn load(&self, url: &str, callback: impl FnOnce(&gdk::Texture) + 'static) {
        let kept = self.inner.memory.borrow_mut().get(url);
        if let Some(texture) = kept {
            callback(&texture);
            return;
        }
        if self
            .inner
            .failed
            .borrow()
            .get(url)
            .is_some_and(|failed| failed.elapsed() < RETRY_AFTER)
        {
            return;
        }
        let first = {
            let mut waiting = self.inner.waiting.borrow_mut();
            let entry = waiting.entry(url.to_owned()).or_default();
            entry.push(Box::new(callback));
            entry.len() == 1
        };
        if !first {
            return;
        }

        let url = url.to_owned();
        let path = self
            .inner
            .directory
            .as_ref()
            .map(|dir| dir.join(cache_name(&url)));
        let results = self.inner.results.clone();
        self.inner.runtime.spawn(async move {
            let texture = fetch_texture(&url, path).await;
            let _ = results.send((url, texture)).await;
        });
    }

    /// Downloads `url` into the disk cache and calls `done` with the local
    /// path, or `None` when the download failed. Used for media that is
    /// played rather than decoded (GIF-style videos).
    pub fn file(&self, url: &str, extension: &str, done: impl FnOnce(Option<PathBuf>) + 'static) {
        if let Some(local) = stand_in(url).or_else(|| local_path(url)) {
            done(local.exists().then_some(local));
            return;
        }
        if self.inner.directory.is_none() {
            done(None);
            return;
        }
        let first = {
            let mut waiting = self.inner.files_waiting.borrow_mut();
            let entry = waiting.entry(url.to_owned()).or_default();
            entry.push(Box::new(done));
            entry.len() == 1
        };
        // A second request for the same URL just waits on the first.
        if !first {
            return;
        }
        // Queue in request order and start it if a slot is free.
        self.inner
            .file_queue
            .borrow_mut()
            .push_back((url.to_owned(), extension.to_owned()));
        self.inner.pump_files();
    }

    /// A round avatar that shows initials until the image arrives.
    pub fn avatar(&self, size: i32, name: &str, url: Option<&str>) -> adw::Avatar {
        let avatar = adw::Avatar::new(size, Some(name), true);
        if let Some(url) = url {
            self.set_avatar(&avatar, url);
        }
        avatar
    }

    pub fn set_avatar(&self, avatar: &adw::Avatar, url: &str) {
        self.set_avatar_up_to(avatar, url, avatar.size());
    }

    /// The same for one that may grow up to `most`.
    pub(crate) fn set_avatar_up_to(&self, avatar: &adw::Avatar, url: &str, most: i32) {
        let weak = avatar.downgrade();
        self.load(&crate::sharp::sharp(url, most), move |texture| {
            if let Some(avatar) = weak.upgrade() {
                avatar.set_custom_image(Some(&crate::sharp::Sharp::new(texture, most)));
            }
        });
    }

    /// Fills `picture` once the image is available.
    pub fn set_picture(&self, picture: &gtk::Picture, url: &str) {
        let weak = picture.downgrade();
        self.load(url, move |texture| {
            if let Some(picture) = weak.upgrade() {
                picture.set_paintable(Some(texture));
            }
        });
    }

    /// Fills `picture` with the image at `url`, animating it if the bytes are
    /// an animated GIF (a `gtk::Picture` driven frame by frame; see
    /// `animation`), otherwise showing a still texture. The player is owned by
    /// the picture, so it stops and frees its frames when the picture is gone.
    /// Use for media that may be a real animated GIF (attachments, picker
    /// previews, the viewer); `set_picture` stays the still-only path.
    pub(crate) fn set_animated_picture(&self, picture: &gtk::Picture, url: &str) {
        let weak = picture.downgrade();
        let debug_url = url.to_owned();
        // Downloaded to the disk cache under a `.gif` name (reuses dedup and
        // the on-disk cache), then read on a worker thread: the disk can take
        // a while. Only an animation's frames have to be made here.
        self.file(url, "gif", move |path| {
            let Some(path) = path else {
                tracing::debug!(url = %debug_url, "animated picture: download failed");
                return;
            };
            glib::spawn_future_local(async move {
                let read = gtk::gio::spawn_blocking(move || {
                    let bytes = std::fs::read(&path).ok()?;
                    Some(if crate::animation::is_gif(&bytes) { Err(bytes) } else { Ok(decode_blocking(bytes)) })
                });
                let Ok(Some(read)) = read.await else {
                    tracing::debug!(url = %debug_url, "animated picture: read failed");
                    return;
                };
                let Some(picture) = weak.upgrade() else {
                    return;
                };
                crate::stalls::step("an animated picture arrives", || {
                    let still = match read {
                        // Multi-frame GIF: the player drives the picture and
                        // holds itself alive for the picture's lifetime (see
                        // `attach`). A single frame returns None, shown as a
                        // still.
                        Err(bytes) => match crate::animation::decode(&bytes) {
                            Some(animation) => {
                                crate::animation::GifPlayer::attach(&picture, &animation);
                                return;
                            }
                            None => decode_blocking(bytes),
                        },
                        Ok(texture) => texture,
                    };
                    if let Some(texture) = still {
                        picture.set_paintable(Some(&texture));
                    }
                });
            });
        });
    }

    /// Shows a loader over `picture`, in the middle of `overlay`, until it
    /// shows something or none of `urls`, which it was just asked to load,
    /// can be had. It takes no room of its own.
    pub(crate) fn loader_over(&self, overlay: &gtk::Overlay, picture: &gtk::Picture, urls: &[&str], size: i32) {
        /// A file that came is still to be read; one that cannot be read
        /// says nothing.
        const READ_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);
        if picture.paintable().is_some() {
            return;
        }
        let pictures: Vec<&str> = urls.iter().copied().filter(|url| self.inner.waiting.borrow().contains_key(*url)).collect();
        let files: Vec<&str> = urls.iter().copied().filter(|url| self.inner.files_waiting.borrow().contains_key(*url)).collect();
        let left = Rc::new(Cell::new(pictures.len() + files.len()));
        if left.get() == 0 {
            return;
        }
        let loader = crate::widgets::loader(size);
        loader.set_can_target(false);
        overlay.add_overlay(&loader);
        let gone = {
            let (overlay, loader) = (overlay.downgrade(), loader.downgrade());
            move || {
                if let (Some(overlay), Some(loader)) = (overlay.upgrade(), loader.upgrade())
                    && loader.parent().is_some()
                {
                    overlay.remove_overlay(&loader);
                }
            }
        };
        let shown = gone.clone();
        picture.connect_paintable_notify(move |_| shown());
        let any = Rc::new(Cell::new(false));
        let settled = move |came: bool| {
            left.set(left.get() - 1);
            any.set(any.get() || came);
            if left.get() > 0 {
                return;
            }
            if any.get() {
                glib::timeout_add_local_once(READ_WITHIN, gone.clone());
            } else {
                gone();
            }
        };
        for url in pictures {
            self.inner.settled.borrow_mut().entry(url.to_owned()).or_default().push(Box::new(settled.clone()));
        }
        for url in files {
            if let Some(waiting) = self.inner.files_waiting.borrow_mut().get_mut(url) {
                let settled = settled.clone();
                waiting.push(Box::new(move |path| settled(path.is_some())));
            }
        }
    }

    /// Fills `image` (icon-sized, e.g. an inline emoji) once available.
    pub fn set_image(&self, image: &gtk::Image, url: &str) {
        let weak = image.downgrade();
        let url = match image.pixel_size() {
            size if size > 0 => crate::sharp::sharp(url, size),
            _ => url.to_owned(),
        };
        self.load(&url, move |texture| {
            if let Some(image) = weak.upgrade() {
                image.set_paintable(Some(texture));
            }
        });
    }
}

impl Inner {
    /// Hands a loaded image to everyone waiting for it.
    fn deliver(&self, url: String, texture: Option<gdk::Texture>) {
        let callbacks = self.waiting.borrow_mut().remove(&url).unwrap_or_default();
        let settled = self.settled.borrow_mut().remove(&url).unwrap_or_default();
        let came = texture.is_some();
        match texture {
            Some(texture) => {
                let started = Instant::now();
                self.remember(&url, &texture);
                let count = callbacks.len();
                crate::stalls::step("a picture arrives", || {
                    for callback in callbacks {
                        callback(&texture);
                    }
                });
                crate::stalls::mark(
                    format!("image {}x{} shown in {count} place(s)", texture.width(), texture.height()),
                    Some(started.elapsed()),
                );
            }
            None => {
                self.failed.borrow_mut().insert(url, Instant::now());
            }
        }
        for tell in settled {
            tell(came);
        }
    }

    /// Starts queued file downloads up to the concurrency limit, in the order
    /// they were requested.
    fn pump_files(&self) {
        let Some(directory) = self.directory.clone() else {
            return;
        };
        while self.file_active.get() < MAX_CONCURRENT_FILES {
            let Some((url, extension)) = self.file_queue.borrow_mut().pop_front() else {
                break;
            };
            self.file_active.set(self.file_active.get() + 1);
            let path = directory.join(format!("{}.{extension}", cache_name(&url)));
            let results = self.file_results.clone();
            self.runtime.spawn(async move {
                let ready = if let Some(file) = stand_in(&url) {
                    Some(file)
                } else if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                    Some(path)
                } else {
                    match kc_http::cdn::fetch(&url).await {
                        // Write under a temporary name so a half-written file is
                        // never mistaken for a complete one.
                        Ok(bytes) => {
                            let partial = path.with_extension("part");
                            let written = tokio::fs::write(&partial, &bytes).await.is_ok()
                                && tokio::fs::rename(&partial, &path).await.is_ok();
                            written.then_some(path)
                        }
                        Err(error) => {
                            tracing::debug!(%error, url, "media download failed");
                            None
                        }
                    }
                };
                let _ = results.send((url, ready)).await;
            });
        }
    }

    fn remember(&self, url: &str, texture: &gdk::Texture) {
        let size = texture.width().max(0) as usize * texture.height().max(0) as usize * 4;
        self.memory.borrow_mut().put(url, texture.clone(), size);
    }
}

static PRETENDED: std::sync::Mutex<std::collections::BTreeMap<String, PathBuf>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// For demos: what is at `url` is this file.
pub(crate) fn pretend(url: &str, file: PathBuf) {
    if let Ok(mut all) = PRETENDED.lock() {
        all.insert(url.to_owned(), file);
    }
}

/// Dev aid: `KUBECORD_STAND_IN=<path of a picture>` is what every custom
/// emoji and sticker looks like, with nothing asked of Discord.
fn stand_in(url: &str) -> Option<PathBuf> {
    if let Some(file) = PRETENDED.lock().ok()?.get(url) {
        return Some(file.clone());
    }
    static FILE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let file = FILE.get_or_init(|| std::env::var_os("KUBECORD_STAND_IN").map(PathBuf::from)).as_ref()?;
    (url.contains("/emojis/") || url.contains("/stickers/")).then(|| file.clone())
}

thread_local! {
    /// Every picture that was loaded, to count those still there.
    static LOADED: RefCell<Vec<gdk::glib::WeakRef<gdk::Texture>>> = const { RefCell::new(Vec::new()) };
}

/// How many loaded pictures are in memory, whoever holds them.
pub(crate) fn live() -> usize {
    LOADED.with_borrow_mut(|loaded| {
        loaded.retain(|texture| texture.upgrade().is_some());
        loaded.len()
    })
}

async fn fetch_texture(url: &str, path: Option<PathBuf>) -> Option<gdk::Texture> {
    if let Some(file) = stand_in(url) {
        return decode(tokio::fs::read(file).await.ok()?).await;
    }
    // A copy kept on disk (the message log's media): read it in place.
    if let Some(local) = local_path(url) {
        return decode(tokio::fs::read(local).await.ok()?).await;
    }
    if let Some(path) = &path
        && let Ok(bytes) = tokio::fs::read(path).await
    {
        if let Some(texture) = decode(bytes).await {
            return Some(texture);
        }
        // A cached file that no longer decodes (truncated, or written by an
        // older build that kept error pages) is replaced by a fresh copy.
        let _ = tokio::fs::remove_file(path).await;
    }
    let bytes = match kc_http::cdn::fetch(url).await {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::debug!(%error, url, "image download failed");
            return None;
        }
    };
    let texture = decode(bytes.clone()).await;
    match (&texture, &path) {
        (Some(_), Some(path)) => {
            let _ = tokio::fs::write(path, &bytes).await;
        }
        (None, _) => tracing::debug!(url, "image could not be decoded"),
        _ => {}
    }
    texture
}

/// Decodes on the blocking pool: a large image takes long enough to stall
/// the runtime's workers.
async fn decode(bytes: Vec<u8>) -> Option<gdk::Texture> {
    tokio::task::spawn_blocking(move || decode_blocking(bytes))
        .await
        .ok()
        .flatten()
}

/// GDK reads PNG, JPEG and TIFF itself and everything else through
/// GdkPixbuf, whose WebP loader is a separate package most systems lack.
/// Discord and its GIF providers serve WebP for previews and video posters,
/// so WebP is decoded here instead.
pub(crate) fn decode_blocking(bytes: Vec<u8>) -> Option<gdk::Texture> {
    if is_webp(&bytes) {
        return decode_webp(&bytes);
    }
    gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()
}

fn is_webp(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP"
}

/// The first frame of a still or animated WebP.
fn decode_webp(bytes: &[u8]) -> Option<gdk::Texture> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let (width, height) = decoder.dimensions();
    let mut pixels = vec![0; decoder.output_buffer_size()?];
    decoder.read_image(&mut pixels).ok()?;
    let (format, channels) = if decoder.has_alpha() {
        (gdk::MemoryFormat::R8g8b8a8, 4)
    } else {
        (gdk::MemoryFormat::R8g8b8, 3)
    };
    let texture = gdk::MemoryTexture::new(
        i32::try_from(width).ok()?,
        i32::try_from(height).ok()?,
        format,
        &glib::Bytes::from_owned(pixels),
        width as usize * channels,
    );
    Some(texture.upcast())
}

/// Stable file name for a URL (FNV-1a, so it survives toolchain upgrades).
/// The file a `file://` URL names (any query a resize added is dropped).
pub(crate) fn local_path(url: &str) -> Option<PathBuf> {
    let path = url.strip_prefix("file://")?;
    Some(PathBuf::from(path.split('?').next().unwrap_or(path)))
}

fn cache_name(url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn prune(directory: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > DISK_MAX_AGE);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_used_goes_after_a_while() {
        let mut kept = super::Kept::new(1000);
        let (start, minute) = (std::time::Instant::now(), std::time::Duration::from_secs(60));
        for n in 0..5 {
            kept.put(&n.to_string(), n, 10);
        }
        let pass = |kept: &mut super::Kept<i32>, minutes: u32| kept.drop_unused(start + minute * minutes, minute * 3, 2, |n| *n == 0);
        assert_eq!((pass(&mut kept, 0), pass(&mut kept, 2)), (0, 0));
        // Asked for again since: stays. 0 is in use: stays.
        assert_eq!(kept.get("4"), Some(4));
        assert_eq!((pass(&mut kept, 3), pass(&mut kept, 4)), (2, 1));
        assert_eq!((kept.get("0"), kept.get("1"), kept.get("3"), kept.get("4")), (Some(0), None, None, Some(4)));
        assert_eq!(kept.size, 20);
        // Used at the fourth minute: gone after the seventh.
        assert_eq!((pass(&mut kept, 5), pass(&mut kept, 9)), (0, 1));
    }

    #[test]
    fn pictures_are_kept_by_size_the_least_used_going_first() {
        let mut kept = Kept::new(100);
        for key in ["a", "b", "c"] {
            kept.put(key, key, 30);
        }
        assert_eq!(kept.get("a"), Some("a"));
        kept.put("d", "d", 30);
        // Over the limit: the oldest goes, not the one just used.
        assert_eq!((kept.get("b"), kept.get("a"), kept.get("d")), (None, Some("a"), Some("d")));
        assert_eq!(kept.size, 90);
        // The same one again counts once; one too big for it all is not kept.
        kept.put("d", "d", 30);
        assert_eq!(kept.size, 90);
        kept.put("huge", "huge", 500);
        assert_eq!((kept.size, kept.entries.len()), (0, 0));
    }

    /// Encodes a small RGBA image so the test does not depend on a fixture.
    fn sample_webp() -> Vec<u8> {
        let pixels: Vec<u8> = [
            [255, 0, 0, 255],
            [0, 255, 0, 128],
            [0, 0, 255, 255],
            [9, 9, 9, 0],
        ]
        .concat();
        let mut out = Vec::new();
        image_webp::WebPEncoder::new(&mut out)
            .encode(&pixels, 2, 2, image_webp::ColorType::Rgba8)
            .expect("encode");
        out
    }

    #[test]
    fn webp_is_recognised_and_decoded() {
        let webp = sample_webp();
        assert!(is_webp(&webp));
        assert!(!is_webp(b"\x89PNG\r\n\x1a\n...."));
        let texture = decode_webp(&webp).expect("webp decodes");
        assert_eq!((texture.width(), texture.height()), (2, 2));
        assert!(decode_webp(b"RIFF\0\0\0\0WEBPgarbage").is_none());
    }

    #[test]
    fn cache_names_are_stable_and_distinct() {
        assert_eq!(cache_name("a"), cache_name("a"));
        assert_ne!(cache_name("a"), cache_name("b"));
        assert_eq!(cache_name("a").len(), 16);
    }
}

/// How long to hold back an image, by its URL (ms).
type DelayFor = fn(&str) -> u32;

thread_local! {
    /// For tests and demos: how long to hold back each image (ms) once it
    /// has loaded.
    static DELIVERY_DELAY: std::cell::Cell<Option<DelayFor>> = const { std::cell::Cell::new(None) };
}

/// Holds back each loaded image by `delay(url)` ms (tests and demos only).
pub(crate) fn set_delivery_delay(delay: Option<DelayFor>) {
    DELIVERY_DELAY.set(delay);
}
