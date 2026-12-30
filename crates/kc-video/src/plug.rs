//! Video for a platform that captures, encodes and decodes by itself (the
//! Android app). It hands in encoded frames and does what [`Phone`] is told;
//! arriving video waits in [`Incoming`] until its decoder asks for it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::adapt::{Memory, Report};
use crate::feed::VideoFeed;
use crate::frames::{EncodedFrame, is_keyframe};
use crate::keyframes::{self, KeyframeRequests};
use crate::settings::VideoSettings;
use crate::steer::Steering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Camera,
    Screen,
}

/// What an encoder makes: at most this size (turned when the picture is
/// upright), this framerate and this bitrate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub kbps: u32,
}

impl Picture {
    fn of(settings: &VideoSettings) -> Self {
        Self {
            width: settings.width,
            height: settings.height,
            fps: settings.fps.max(1),
            kbps: settings.bitrate_kbps,
        }
    }
}

/// The size of the picture shown for a stream before anyone watches it.
pub const STILL: (u32, u32) = (512, 288);

/// The platform's side. Called from any thread; none of it but `still` waits.
pub trait Phone: Send + Sync {
    fn start(&self, capture: u64, kind: Kind, picture: Picture);
    fn change(&self, capture: u64, picture: Picture);
    fn keyframe(&self, capture: u64);
    fn stop(&self, capture: u64);
    /// A keyframe as a JPEG picture of [`STILL`], whole, on black.
    fn still(&self, keyframe: &[u8]) -> Option<Vec<u8>>;
    /// Whether the sound of the shared screen is wanted.
    fn sound(&self, on: bool);
}

static PHONE: OnceLock<Box<dyn Phone>> = OnceLock::new();
static CAPTURES: Mutex<Option<HashMap<u64, Arc<Running>>>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Sets the platform's side, once for the process.
pub fn set_phone(phone: impl Phone + 'static) {
    let _ = PHONE.set(Box::new(phone));
}

pub fn phone() -> Option<&'static dyn Phone> {
    PHONE.get().map(Box::as_ref)
}

struct Running {
    on_frame: Mutex<Box<dyn FnMut(EncodedFrame) + Send>>,
    picture: Mutex<Picture>,
    keyframes: Arc<Mutex<KeyframeRequests>>,
    /// The longest without a keyframe (zero: no limit), and the last one.
    gap: Mutex<(Duration, Instant)>,
    last_frame: Mutex<Option<Instant>>,
    failure: Mutex<Option<String>>,
}

fn running(capture: u64) -> Option<Arc<Running>> {
    CAPTURES.lock().ok()?.as_ref()?.get(&capture).cloned()
}

/// Takes one frame from a capture's encoder (Annex-B; a keyframe with its
/// SPS and PPS).
pub fn encoded(capture: u64, frame: &[u8]) {
    let Some(running) = running(capture) else { return };
    let data = crate::h264::conform(frame);
    let now = Instant::now();
    if let Ok(mut gap) = running.gap.lock() {
        if is_keyframe(&data) {
            gap.1 = now;
        } else if !gap.0.is_zero() && now.duration_since(gap.1) >= gap.0 {
            gap.1 = now;
            request_keyframe(capture, &running);
        }
    }
    let fps = running.picture.lock().map_or(30, |picture| picture.fps);
    if let Ok(mut last) = running.last_frame.lock() {
        *last = Some(now);
    }
    if let Ok(mut on_frame) = running.on_frame.lock() {
        on_frame(EncodedFrame { data, duration_ms: 1000 / fps });
    }
}

/// A capture cannot go on.
pub fn failed(capture: u64, why: String) {
    if let Some(running) = running(capture)
        && let Ok(mut failure) = running.failure.lock()
    {
        tracing::warn!(why, "a capture failed");
        *failure = Some(why);
    }
}

fn request_keyframe(capture: u64, running: &Running) {
    keyframes::request(&running.keyframes, move || {
        if let Some(phone) = phone() {
            phone.keyframe(capture);
        }
    });
}

/// A camera or a screen the platform captures and encodes.
pub struct Capture {
    id: u64,
    running: Arc<Running>,
    steering: Mutex<Option<Steering>>,
}

impl Capture {
    /// None without a platform to capture anything.
    pub fn start(kind: Kind, settings: &VideoSettings, on_frame: impl FnMut(EncodedFrame) + Send + 'static) -> Option<Self> {
        let phone = phone()?;
        let picture = Picture::of(settings);
        let running = Arc::new(Running {
            on_frame: Mutex::new(Box::new(on_frame)),
            picture: Mutex::new(picture),
            keyframes: Arc::default(),
            gap: Mutex::new((Duration::ZERO, Instant::now())),
            last_frame: Mutex::new(None),
            failure: Mutex::new(None),
        });
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        CAPTURES.lock().ok()?.get_or_insert_default().insert(id, running.clone());
        phone.start(id, kind, picture);
        Some(Self { id, running, steering: Mutex::new(None) })
    }

    /// Waits for its first frame; what went wrong when none comes.
    pub fn wait_for_picture(&self, limit: Duration) -> Result<(), String> {
        let began = Instant::now();
        while self.quiet_for().is_none() {
            if let Some(failure) = self.failed() {
                return Err(failure);
            }
            if began.elapsed() > limit {
                return Err("it gave no picture".to_owned());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn change(&self, change: impl FnOnce(&mut Picture)) {
        let picture = {
            let Ok(mut picture) = self.running.picture.lock() else { return };
            let before = *picture;
            change(&mut picture);
            if *picture == before {
                return;
            }
            *picture
        };
        if let Some(phone) = phone() {
            phone.change(self.id, picture);
        }
    }

    pub fn set_keyframe_gap(&self, gap: Duration) {
        if let Ok(mut slot) = self.running.gap.lock() {
            slot.0 = gap;
        }
    }

    /// As the desktop's captures (kc-media's `VideoSource`). A phone's
    /// encoder takes a new bitrate without starting over.
    pub fn adapt(&self, settings: &VideoSettings, memory: Option<Memory>) {
        let Ok(mut slot) = self.steering.lock() else { return };
        let (steering, bitrate) = Steering::start(settings, memory, slot.take(), false);
        *slot = steering;
        if let Some(kbps) = bitrate {
            self.change(|picture| picture.kbps = kbps);
        }
    }

    pub fn memory(&self) -> Option<Memory> {
        self.steering.lock().ok()?.as_ref()?.memory()
    }

    pub fn retune(&self, settings: &VideoSettings) {
        self.change(|picture| *picture = Picture::of(settings));
        self.set_keyframe_gap(Duration::from_secs(u64::from(settings.keyframe_gap_secs)));
        self.adapt(settings, None);
        self.force_keyframe();
    }

    pub fn adapted(&self) -> (Option<u32>, Option<u32>) {
        self.steering.lock().ok().and_then(|slot| slot.as_ref().map(Steering::adapted)).unwrap_or_default()
    }

    pub fn network_report(&self, report: Report) {
        if let Ok(mut slot) = self.steering.lock()
            && let Some(steering) = slot.as_mut()
        {
            steering.report(
                report,
                |kbps| self.change(|picture| picture.kbps = kbps),
                |fps| {
                    self.change(|picture| picture.fps = fps);
                    true
                },
            );
        }
    }

    pub fn failed(&self) -> Option<String> {
        self.running.failure.lock().ok()?.clone()
    }

    /// How long since its last frame, once there was one.
    pub fn quiet_for(&self) -> Option<Duration> {
        self.running.last_frame.lock().ok()?.map(|last| last.elapsed())
    }

    pub fn force_keyframe(&self) {
        request_keyframe(self.id, &self.running);
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Ok(mut captures) = CAPTURES.lock()
            && let Some(captures) = captures.as_mut()
        {
            captures.remove(&self.id);
        }
        if let Some(phone) = phone() {
            phone.stop(self.id);
        }
    }
}

// -- arriving ----------------------------------------------------------------

/// Frames waiting for a decoder. More than this and it has stalled.
const WAITING_MOST: usize = 120;

#[derive(Default)]
struct Waiting {
    frames: VecDeque<Vec<u8>>,
    /// Frames were given up: only a keyframe helps.
    lost: bool,
    closed: bool,
}

/// Someone's video, numbered for the platform's decoder, which takes the
/// frames with [`next`]. Dropped, its decoder ends.
pub struct Incoming {
    pub id: u64,
    feed: Arc<VideoFeed>,
}

type Queue = Arc<(Mutex<Waiting>, Condvar)>;

static INCOMING: Mutex<Option<HashMap<u64, Queue>>> = Mutex::new(None);

impl Incoming {
    pub fn new(feed: Arc<VideoFeed>) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let queue = Queue::default();
        if let Ok(mut incoming) = INCOMING.lock() {
            incoming.get_or_insert_default().insert(id, queue.clone());
        }
        feed.attach(move |frame| {
            let (waiting, arrived) = &*queue;
            let Ok(mut waiting) = waiting.lock() else { return };
            let key = is_keyframe(&frame);
            if key {
                waiting.lost = false;
            }
            if waiting.frames.len() >= WAITING_MOST {
                waiting.frames.clear();
                waiting.lost = !key;
            }
            if !waiting.lost {
                waiting.frames.push_back(frame);
                arrived.notify_one();
            }
        });
        Self { id, feed }
    }

    pub fn is(&self, feed: &Arc<VideoFeed>) -> bool {
        Arc::ptr_eq(&self.feed, feed)
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        // Nothing keeps what still arrives.
        self.feed.attach(|_| {});
        let queue = INCOMING.lock().ok().and_then(|mut incoming| incoming.as_mut()?.remove(&self.id));
        if let Some(queue) = queue {
            if let Ok(mut waiting) = queue.0.lock() {
                waiting.closed = true;
            }
            queue.1.notify_all();
        }
    }
}

pub enum Next {
    Frame(Vec<u8>),
    /// None came in time.
    Nothing,
    Closed,
}

/// The next frame of someone's video, made fit for a decoder that is to show
/// it at once.
pub fn next(incoming: u64, limit: Duration) -> Next {
    let queue = INCOMING.lock().ok().and_then(|all| all.as_ref()?.get(&incoming).cloned());
    let Some(queue) = queue else { return Next::Closed };
    let Ok(waiting) = queue.0.lock() else { return Next::Closed };
    let Ok((mut waiting, _)) = queue.1.wait_timeout_while(waiting, limit, |waiting| waiting.frames.is_empty() && !waiting.closed) else {
        return Next::Closed;
    };
    if waiting.closed {
        return Next::Closed;
    }
    // An SPS that promises no reordering, or a decoder may hold frames back.
    waiting.frames.pop_front().map_or(Next::Nothing, |frame| Next::Frame(crate::h264::conform(&frame)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes down what it is told.
    struct Told(Arc<Mutex<Vec<String>>>);

    impl Phone for Told {
        fn start(&self, _: u64, kind: Kind, picture: Picture) {
            self.0.lock().unwrap().push(format!("start {kind:?} {}x{} {} {}", picture.width, picture.height, picture.fps, picture.kbps));
        }
        fn change(&self, _: u64, picture: Picture) {
            self.0.lock().unwrap().push(format!("change {} {}", picture.height, picture.kbps));
        }
        fn keyframe(&self, _: u64) {
            self.0.lock().unwrap().push("keyframe".to_owned());
        }
        fn stop(&self, _: u64) {
            self.0.lock().unwrap().push("stop".to_owned());
        }
        fn still(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
        fn sound(&self, _: bool) {}
    }

    const KEY: [u8; 6] = [0, 0, 0, 1, 0x65, 1];
    const DELTA: [u8; 6] = [0, 0, 0, 1, 0x41, 1];

    #[test]
    fn a_capture_is_steered_and_ends() {
        let told = Arc::new(Mutex::new(Vec::new()));
        set_phone(Told(told.clone()));
        let settings = VideoSettings { bitrate_kbps: 2000, ..VideoSettings::default() };
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = got.clone();
        let capture = Capture::start(Kind::Screen, &settings, move |frame| sink.lock().unwrap().push(frame.duration_ms)).unwrap();
        assert!(capture.wait_for_picture(Duration::ZERO).is_err());
        capture.adapt(&settings, None);
        encoded(capture.id, &KEY);
        assert!(capture.wait_for_picture(Duration::ZERO).is_ok());
        assert_eq!(*got.lock().unwrap(), [33]);

        // Loss brings the bitrate down; the network says nothing twice.
        capture.network_report(Report { sent: 1000, lost: 100, ..Report::default() });
        assert_eq!(capture.adapted().0, Some(1400));
        // What was learned stays through a change of quality.
        capture.retune(&VideoSettings { width: 640, height: 360, bitrate_kbps: 2000, ..settings });
        capture.force_keyframe();
        failed(capture.id, "gone".to_owned());
        assert_eq!(capture.failed().as_deref(), Some("gone"));
        let id = capture.id;
        drop(capture);
        encoded(id, &KEY);
        assert_eq!(got.lock().unwrap().len(), 1);
        let told = told.lock().unwrap();
        assert_eq!(told[..3], ["start Screen 1280x720 30 2000", "change 720 1400", "change 360 2000"]);
        assert!(told[3].starts_with("change 360 1"), "{told:?}");
        // The second request waits its turn.
        assert_eq!(told[4..], ["keyframe", "stop"]);
    }

    #[test]
    fn arriving_video_waits_for_its_decoder_and_ends_with_it() {
        let feed = Arc::new(VideoFeed::default());
        feed.push(KEY.to_vec(), true);
        feed.push(DELTA.to_vec(), false);
        let incoming = Incoming::new(feed.clone());
        let id = incoming.id;
        let take = || match next(id, Duration::ZERO) {
            Next::Frame(frame) => Some(frame[4] & 31),
            _ => None,
        };
        assert_eq!((take(), take(), take()), (Some(5), Some(1), None));
        // A stalled decoder: what piled up goes, and only a keyframe starts again.
        for _ in 0..=WAITING_MOST {
            feed.push(DELTA.to_vec(), false);
        }
        feed.push(DELTA.to_vec(), false);
        assert_eq!(take(), None);
        feed.push(KEY.to_vec(), true);
        assert_eq!(take(), Some(5));
        assert!(incoming.is(&feed));
        // Closing wakes the one waiting.
        let waiting = std::thread::spawn(move || matches!(next(id, Duration::from_secs(5)), Next::Closed));
        std::thread::sleep(Duration::from_millis(50));
        drop(incoming);
        assert!(waiting.join().unwrap());
        assert!(matches!(next(id, Duration::ZERO), Next::Closed));
    }
}
