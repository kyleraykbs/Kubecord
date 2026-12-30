//! Video in the chat, played where it is: a `GtkMediaStream` over a
//! GStreamer pipeline, so GTK's own video widget gives it play/pause, a
//! seek bar and volume. It takes one URI (a file, or a stream with sound),
//! or a video URI and an audio URI played together, which is how sites
//! such as YouTube serve anything above 360p.
//!
//! [`resolve`] turns a video page (YouTube, and the many other sites
//! yt-dlp knows) into those URIs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

glib::wrapper! {
    pub struct UriStream(ObjectSubclass<imp::UriStream>)
        @extends gtk::MediaStream,
        @implements gdk::Paintable;
}

/// Names of the elements the stream looks up again.
const VOLUME: &str = "kc-volume";
const PICTURES: &str = "kc-pictures";

/// How often it is looked whether enough has come; the time shown moves
/// every other time.
const LOOK: Duration = Duration::from_millis(125);
/// A video that ran out goes on with this much of it more, and no sooner
/// than after [`HOLD_FOR`]: not for a moment, only to stop again.
const GO_ON_WITH: Duration = Duration::from_secs(3);
const HOLD_FOR: Duration = Duration::from_millis(700);

impl UriStream {
    /// A stream of `uris` (one, or a video and an audio one), loading at
    /// once; play it with `MediaStreamExt::play`. `None` when GStreamer
    /// lacks the elements it needs.
    pub fn new(uris: &[String]) -> Option<Self> {
        let stream: Self = glib::Object::new();
        *stream.imp().uris.borrow_mut() = uris.to_vec();
        stream.imp().build(&stream)?;
        Some(stream)
    }

    /// The video sent in a chat at `url`: fetched into a file while it plays.
    pub fn fetched(runtime: &tokio::runtime::Runtime, url: &str) -> Option<Self> {
        let Some(kept) = url.starts_with("http").then(|| crate::media_proxy::keep(runtime, url)).flatten() else {
            return Self::new(&[url.to_owned()]);
        };
        let stream: Self = glib::Object::new();
        *stream.imp().uris.borrow_mut() = vec![kept.uri.clone()];
        stream.imp().kept.replace(Some(kept));
        stream.imp().build(&stream)?;
        Some(stream)
    }

    /// Hears when the video has to wait for more of it, and when it goes on.
    pub fn connect_short(&self, tell: impl Fn(bool) + 'static) {
        self.imp().on_short.borrow_mut().push(Box::new(tell));
    }

    /// How many times louder than the stream's own volume, which GTK keeps
    /// within 1.
    pub fn boost(&self) -> f64 {
        self.imp().audio.lock().unwrap().boost
    }

    pub fn set_boost(&self, boost: f64) {
        self.imp().audio.lock().unwrap().boost = boost;
        self.imp().hear();
    }
}

mod imp {
    use super::*;

    #[derive(Clone, Copy)]
    pub struct Level {
        pub muted: bool,
        pub volume: f64,
        pub boost: f64,
    }

    impl Default for Level {
        fn default() -> Self {
            Self { muted: false, volume: 0.0, boost: 1.0 }
        }
    }

    #[derive(Default)]
    pub struct UriStream {
        pub pipeline: RefCell<Option<gst::Pipeline>>,
        /// Counted off already.
        pub gone: Cell<bool>,
        pub paintable: RefCell<Option<gdk::Paintable>>,
        pub watch: RefCell<Option<gst::bus::BusWatchGuard>>,
        pub ticker: RefCell<Option<glib::SourceId>>,
        pub prepared: Cell<bool>,
        pub seeking: Cell<bool>,
        /// Applied to the audio branch when it appears.
        pub audio: Arc<Mutex<Level>>,
        pub has_audio: Arc<Mutex<bool>>,
        pub has_video: Arc<Mutex<bool>>,
        pub uris: RefCell<Vec<String>>,
        /// The file it is fetched into, for one sent in a chat.
        pub kept: RefCell<Option<crate::media_proxy::KeptVideo>>,
        /// Held until enough has come: since when, and how much had come.
        pub short: Cell<Option<(Instant, u64)>>,
        /// In how many looks in a row there was no picture to show next.
        pub starved: Cell<u32>,
        pub on_short: RefCell<Vec<Box<dyn Fn(bool)>>>,
        /// The graphics card's decoder failed: the processor decodes.
        pub on_processor: Cell<bool>,
        /// Where to go on, once the processor has taken over.
        pub go_on_at: Cell<Option<gst::ClockTime>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for UriStream {
        const NAME: &'static str = "KcUriStream";
        type Type = super::UriStream;
        type ParentType = gtk::MediaStream;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for UriStream {
        fn constructed(&self) {
            self.parent_constructed();
            super::LIVE.with(|live| live.set(live.get() + 1));
            self.audio.lock().unwrap().volume = 1.0;
        }

        fn dispose(&self) {
            if !self.gone.replace(true) {
                super::LIVE.with(|live| live.set(live.get() - 1));
            }
            if let Some(ticker) = self.ticker.take() {
                ticker.remove();
            }
            self.watch.take();
            // First: a source waiting for what does not come is let go.
            self.kept.take();
            if let Some(pipeline) = self.pipeline.take() {
                super::stop(pipeline);
            }
        }
    }

    impl PaintableImpl for UriStream {
        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            // The sink paints black until it has a picture: nothing is drawn
            // then, and the still the video lies on shows.
            if !self.prepared.get() {
                return;
            }
            if let Some(paintable) = self.paintable.borrow().as_ref() {
                paintable.snapshot(snapshot, width, height);
            }
        }

        fn intrinsic_width(&self) -> i32 {
            self.paintable.borrow().as_ref().map_or(0, |p| p.intrinsic_width())
        }

        fn intrinsic_height(&self) -> i32 {
            self.paintable.borrow().as_ref().map_or(0, |p| p.intrinsic_height())
        }

        fn intrinsic_aspect_ratio(&self) -> f64 {
            self.paintable.borrow().as_ref().map_or(0.0, |p| p.intrinsic_aspect_ratio())
        }
    }

    impl MediaStreamImpl for UriStream {
        fn play(&self) -> bool {
            let Some(pipeline) = self.pipeline.borrow().clone() else {
                return false;
            };
            // Not loaded yet: `message` starts it. Set playing now, the sink
            // may start before it knows the pipeline's time; the first
            // picture then looks days late, the decoder skips all the others
            // and the video is over at once.
            if !self.prepared.get() {
                return true;
            }
            // Played again after the end: from the start. The pipeline is
            // still at its end (GTK only marks the stream ended), and set
            // playing there it would end again at once.
            let obj = self.obj();
            if obj.is_ended() {
                let replay = pipeline.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, gst::ClockTime::ZERO);
                tracing::debug!(ok = replay.is_ok(), "video replay");
                obj.update(0);
            }
            // Goes on by itself.
            if self.short.get().is_some() {
                return true;
            }
            pipeline.set_state(gst::State::Playing).is_ok()
        }

        fn pause(&self) {
            // It does not play before that, and its sink may be starting: see
            // `stop` for what comes of waiting for it here.
            if !self.prepared.get() {
                return;
            }
            if let Some(pipeline) = self.pipeline.borrow().as_ref() {
                let _ = pipeline.set_state(gst::State::Paused);
            }
        }

        fn seek(&self, timestamp: i64) {
            let Some(pipeline) = self.pipeline.borrow().clone() else {
                self.obj().seek_failed();
                return;
            };
            self.seeking.set(true);
            let target = gst::ClockTime::from_useconds(timestamp.max(0) as u64);
            let result = pipeline.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, target);
            tracing::info!(?target, ok = result.is_ok(), "video seek");
            if result.is_err() {
                self.seeking.set(false);
                self.obj().seek_failed();
            }
        }

        fn update_audio(&self, muted: bool, volume: f64) {
            {
                let mut audio = self.audio.lock().unwrap();
                (audio.muted, audio.volume) = (muted, volume);
            }
            self.hear();
        }
    }

    impl UriStream {
        /// Has the audio branch, if there is one, play as loud as `audio`.
        pub fn hear(&self) {
            let level = *self.audio.lock().unwrap();
            if let Some(element) = self.pipeline.borrow().as_ref().and_then(|p| p.by_name(VOLUME)) {
                element.set_property("mute", level.muted);
                element.set_property("volume", level.volume * level.boost);
            }
        }

        pub fn build(&self, obj: &super::UriStream) -> Option<()> {
            kc_media::init().ok()?;
            let pipeline = gst::Pipeline::new();
            kc_media::decode_safely(pipeline.upcast_ref());
            let sink = gst::ElementFactory::make("gtk4paintablesink").build().ok()?;
            crate::live::prepare_sink(&sink);
            let paintable = sink.property::<gdk::Paintable>("paintable");
            // The picture and its size follow the sink's.
            let weak = obj.downgrade();
            paintable.connect_invalidate_contents(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.invalidate_contents();
                }
            });
            let weak = obj.downgrade();
            paintable.connect_invalidate_size(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.invalidate_size();
                }
            });
            *self.paintable.borrow_mut() = Some(paintable);

            for uri in self.uris.borrow().iter().take(2) {
                // `download`: an HTTP stream is buffered into a file the
                // demuxer can read anywhere in, so YouTube's fragmented MP4
                // can be seeked (fed as a plain stream, it cannot). Not on
                // Windows: GStreamer writes to that file right after reading
                // from it, which its C library refuses ("Error while writing
                // to download file"), and nothing plays. Uploaded videos can
                // be seeked without; YouTube has a web view there.
                let decode = gst::ElementFactory::make("uridecodebin")
                    .property("uri", uri)
                    .property("download", uri.starts_with("http") && !cfg!(windows) && self.kept.borrow().is_none())
                    .property("force-sw-decoders", self.on_processor.get())
                    // Only a window of it is kept (not the whole video).
                    .property("ring-buffer-max-size", 64u64 * 1024 * 1024)
                    .build()
                    .ok()?;
                // A lost connection is made anew where it was, over about a
                // minute. As it comes, all tries are used up at once, and the
                // video ends with "Internal data stream error".
                // A file being fetched has no limit to how long a part of it
                // takes (15 s are the source's own): it tries again itself.
                let kept = self.kept.borrow().is_some();
                decode.connect("source-setup", false, move |values| {
                    let source = values.get(1)?.get::<gst::Element>().ok()?;
                    if kept && source.has_property("timeout") {
                        source.set_property("timeout", 0u32);
                        return None;
                    }
                    if source.has_property("retry-backoff-factor") {
                        source.set_property("retries", 12i32);
                        source.set_property("retry-backoff-factor", 0.1f64);
                        source.set_property("retry-backoff-max", 8.0f64);
                    }
                    None
                });
                pipeline.add(&decode).ok()?;
                let pipeline_weak = pipeline.downgrade();
                let sink = sink.clone();
                let audio = self.audio.clone();
                let has_audio = self.has_audio.clone();
                let has_video = self.has_video.clone();
                // Each stream found gets its branch as it appears (a sink
                // waiting for a stream that never comes would hold the
                // pipeline from starting).
                decode.connect_pad_added(move |_, pad| {
                    let Some(pipeline) = pipeline_weak.upgrade() else {
                        return;
                    };
                    let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
                    let kind = caps.structure(0).map(|s| s.name().to_string()).unwrap_or_default();
                    let linked = if kind.starts_with("video/") && !std::mem::replace(&mut *has_video.lock().unwrap(), true) {
                        let ready = gst::ElementFactory::make("queue").name(PICTURES).build().ok();
                        link_chain(&pipeline, pad, vec![ready, make("videoconvert"), Some(sink.clone())])
                    } else if kind.starts_with("audio/") && !std::mem::replace(&mut *has_audio.lock().unwrap(), true) {
                        let Level { muted, volume, boost } = *audio.lock().unwrap();
                        let level = gst::ElementFactory::make("volume")
                            .name(VOLUME)
                            .property("mute", muted)
                            .property("volume", volume * boost)
                            .build()
                            .ok();
                        let out = heard_on();
                        match (level, out) {
                            (Some(level), Some(out)) => link_chain(
                                &pipeline,
                                pad,
                                vec![
                                    make("queue"),
                                    make("audioconvert"),
                                    make("audioresample"),
                                    Some(level),
                                    Some(out),
                                ],
                            ),
                            _ => false,
                        }
                    } else {
                        // A second picture or sound, or subtitles: discarded,
                        // but at the pace of the rest. The pipeline's time is
                        // that of its furthest sink: let go at once, the other
                        // sound tracks of a recording had the bar at the end
                        // while the picture went on.
                        let nothing = gst::ElementFactory::make("fakesink").property("sync", true).build().ok();
                        link_branch(&pipeline, pad, &[], nothing)
                    };
                    if !linked {
                        tracing::warn!(kind, "could not play a stream of this video");
                    }
                });
            }

            let weak = obj.downgrade();
            let watch = pipeline
                .bus()?
                .add_watch_local(move |_, message| {
                    let Some(obj) = weak.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    obj.imp().message(&obj, message);
                    glib::ControlFlow::Continue
                })
                .ok()?;
            *self.watch.borrow_mut() = Some(watch);

            // The position, for the seek bar, while the stream lives.
            let weak = obj.downgrade();
            let shown = Cell::new(false);
            let ticker = glib::timeout_add_local(LOOK, move || {
                let Some(obj) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let imp = obj.imp();
                imp.wait_for_more(&obj);
                if imp.prepared.get() && !imp.seeking.get() && obj.is_playing() && imp.short.get().is_none() && !shown.replace(!shown.get()) {
                    let position = imp.pipeline.borrow().as_ref().and_then(|p| p.query_position::<gst::ClockTime>());
                    if let Some(position) = position {
                        obj.update(position.useconds() as i64);
                    }
                }
                glib::ControlFlow::Continue
            });
            *self.ticker.borrow_mut() = Some(ticker);

            pipeline.set_state(gst::State::Paused).ok()?;
            *self.pipeline.borrow_mut() = Some(pipeline);
            Some(())
        }

        fn message(&self, obj: &super::UriStream, message: &gst::Message) {
            match message.view() {
                gst::MessageView::AsyncDone(_) => {
                    if let Some(position) = self.go_on_at.take()
                        && let Some(pipeline) = self.pipeline.borrow().as_ref()
                    {
                        let _ = pipeline.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, position);
                        if obj.is_playing() {
                            let _ = pipeline.set_state(gst::State::Playing);
                        }
                        if self.prepared.get() {
                            return;
                        }
                    }
                    let duration = self
                        .pipeline
                        .borrow()
                        .as_ref()
                        .and_then(|p| p.query_duration::<gst::ClockTime>());
                    if !self.prepared.replace(true) {
                        obj.stream_prepared(
                            *self.has_audio.lock().unwrap(),
                            *self.has_video.lock().unwrap(),
                            duration.is_some(),
                            duration.map_or(0, |d| d.useconds() as i64),
                        );
                        obj.invalidate_contents();
                        if obj.is_playing()
                            && self.short.get().is_none()
                            && let Some(pipeline) = self.pipeline.borrow().clone()
                        {
                            let _ = pipeline.set_state(gst::State::Playing);
                        }
                    } else if self.seeking.replace(false) {
                        obj.seek_success();
                        let position = self.pipeline.borrow().as_ref().and_then(|p| p.query_position::<gst::ClockTime>());
                        if let Some(position) = position {
                            obj.update(position.useconds() as i64);
                        }
                    }
                }
                gst::MessageView::Eos(_) => obj.stream_ended(),
                gst::MessageView::Error(error) if self.try_processor(obj) => {
                    tracing::warn!(error = %error.error(), debug = ?error.debug(), "the graphics card's decoder failed; playing on the processor");
                }
                gst::MessageView::Error(error) => {
                    tracing::warn!(error = %error.error(), debug = ?error.debug(), "video playback failed");
                    if let Some(pipeline) = self.pipeline.borrow().as_ref() {
                        super::stop(pipeline.clone());
                    }
                    obj.set_error(error.error());
                }
                _ => {}
            }
        }
    }

    impl UriStream {
        /// Holds a video whose next picture has not come yet, until there is
        /// enough to go on for a while, as browsers do. Without this each
        /// picture was shown as it came: a slide show.
        fn wait_for_more(&self, obj: &super::UriStream) {
            let kept = self.kept.borrow();
            let (Some(kept), Some(pipeline)) = (kept.as_ref(), self.pipeline.borrow().clone()) else { return };
            let (fetched, total, no_more) = kept.cache.progress();
            if let Some((since, had)) = self.short.get() {
                // As much as it uses in the time given here, at least.
                let seconds = obj.duration() as f64 / 1_000_000.0;
                let a_second = total.map_or(0.0, |total| total as f64) / seconds.max(1.0);
                let enough = (fetched - had) as f64 >= a_second * GO_ON_WITH.as_secs_f64();
                if (enough && since.elapsed() >= HOLD_FOR) || no_more {
                    self.short.set(None);
                    self.starved.set(0);
                    if obj.is_playing() {
                        let _ = pipeline.set_state(gst::State::Playing);
                    }
                    self.tell_short(false);
                    tracing::info!(waited_ms = since.elapsed().as_millis() as u64, fetched_mb = fetched >> 20, "the video goes on");
                }
                return;
            }
            let empty = pipeline.by_name(PICTURES).is_some_and(|queue| queue.property::<u32>("current-level-buffers") == 0);
            if !self.prepared.get() || self.seeking.get() || !obj.is_playing() || obj.is_ended() || no_more || !empty {
                self.starved.set(0);
                return;
            }
            self.starved.set(self.starved.get() + 1);
            if self.starved.get() >= 2 {
                self.short.set(Some((Instant::now(), fetched)));
                let _ = pipeline.set_state(gst::State::Paused);
                self.tell_short(true);
                tracing::info!(fetched_mb = fetched >> 20, of_mb = total.unwrap_or(0) >> 20, "the video waits for more to come");
            }
        }

        fn tell_short(&self, short: bool) {
            for tell in self.on_short.borrow().iter() {
                tell(short);
            }
        }

        /// Starts over with the processor's decoders from where the video is,
        /// if the graphics card's were in use.
        fn try_processor(&self, obj: &super::UriStream) -> bool {
            let Some(old) = self.pipeline.borrow().clone() else {
                return false;
            };
            if self.on_processor.get() || !decodes_on_card(&old) {
                return false;
            }
            self.on_processor.set(true);
            let position = if self.prepared.get() { gst::ClockTime::from_useconds(obj.timestamp().max(0) as u64) } else { gst::ClockTime::ZERO };
            self.go_on_at.set(Some(position));
            if let Some(ticker) = self.ticker.take() {
                ticker.remove();
            }
            // This runs from the old watch, which must outlive the call.
            let watch = self.watch.take();
            glib::idle_add_local_once(move || drop(watch));
            // Not on this thread: a driver in trouble may hang.
            std::thread::spawn(move || {
                super::stop(old);
            });
            *self.has_audio.lock().unwrap() = false;
            *self.has_video.lock().unwrap() = false;
            self.build(obj).is_some()
        }
    }

    fn decodes_on_card(pipeline: &gst::Pipeline) -> bool {
        pipeline.iterate_recurse().into_iter().flatten().any(|element| {
            element.factory().is_some_and(|factory| {
                let class = factory.metadata("klass").unwrap_or_default();
                class.contains("Decoder") && class.contains("Hardware")
            })
        })
    }

    fn make(name: &str) -> Option<gst::Element> {
        gst::ElementFactory::make(name).build().ok()
    }

    /// Links `pad` through new elements `names` into `sink`.
    fn link_branch(pipeline: &gst::Pipeline, pad: &gst::Pad, names: &[&str], sink: Option<gst::Element>) -> bool {
        let mut chain: Vec<Option<gst::Element>> = names.iter().map(|name| make(name)).collect();
        chain.push(sink);
        link_chain(pipeline, pad, chain)
    }

    fn link_chain(pipeline: &gst::Pipeline, pad: &gst::Pad, chain: Vec<Option<gst::Element>>) -> bool {
        let Some(chain) = chain.into_iter().collect::<Option<Vec<_>>>() else {
            return false;
        };
        if pipeline.add_many(&chain).is_err() || gst::Element::link_many(&chain).is_err() {
            return false;
        }
        for element in &chain {
            let _ = element.sync_state_with_parent();
        }
        let Some(first) = chain.first().and_then(|element| element.static_pad("sink")) else {
            return false;
        };
        pad.link(&first).is_ok()
    }
}

/// How long a site's stream addresses are trusted (they expire after some
/// hours).
const RESOLVED_FOR: Duration = Duration::from_secs(60 * 60);

/// One stream of a video page: its address and the headers the site wants
/// with it.
#[derive(Clone, Debug, PartialEq)]
pub struct SiteStream {
    pub url: String,
    pub headers: Vec<(String, String)>,
}

thread_local! {
    /// How many streams there are.
    static LIVE: Cell<usize> = const { Cell::new(0) };
}

/// What a video is heard on.
fn heard_on() -> Option<gst::Element> {
    // Tests listen to nothing, at the usual pace.
    if std::env::var_os("KUBECORD_TEST_SILENT").is_some() {
        return gst::ElementFactory::make("fakesink").property("sync", true).build().ok();
    }
    // Without a sound card, or when it is taken away, the picture goes on: the
    // video waited for the sound for ever.
    #[cfg(windows)]
    if let Ok(sink) = gst::ElementFactory::make("wasapi2sink").property("continue-on-error", true).build() {
        return Some(sink);
    }
    gst::ElementFactory::make("autoaudiosink").build().ok()
}

/// Stops `pipeline` for good, on a thread of its own.
///
/// Never on the main thread: a video closed while it starts has its picture's
/// sink being started by a thread of GStreamer's, which holds the sink's lock
/// and waits for the main thread to make what it draws on. The main thread,
/// stopping the sink, waited for that lock: the window froze for good.
///
/// And one of its parts may refuse, when it was being put in or started at
/// that moment (one in 800 on a busy computer): all of it stayed as it was
/// then, with nobody left to stop it.
pub(crate) fn stop(pipeline: impl IsA<gst::Bin>) {
    let pipeline = pipeline.upcast::<gst::Bin>();
    std::thread::spawn(move || {
        let stopped = |pipeline: &gst::Bin| pipeline.set_state(gst::State::Null).is_ok() && pipeline.current_state() == gst::State::Null;
        let mut tries = 0;
        while !stopped(&pipeline) {
            if tries == 0 {
                tracing::warn!(state = ?pipeline.current_state(), "a closed video did not stop; trying again");
            }
            tries += 1;
            if tries > 100 {
                tracing::error!(state = ?pipeline.current_state(), "a closed video does not stop");
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            // Each part by itself too: one that refuses holds back the rest.
            for part in pipeline.iterate_recurse().into_iter().flatten() {
                let _ = part.set_state(gst::State::Null);
            }
        }
        // What it drew on belongs to the main thread.
        glib::MainContext::default().invoke(move || drop(pipeline));
    });
}

/// How many videos have a player, playing or not.
pub(crate) fn live() -> usize {
    LIVE.get()
}

thread_local! {
    static RESOLVED: RefCell<HashMap<String, (Instant, Vec<SiteStream>)>> = RefCell::new(HashMap::new());
}

/// Streams already found for `page` this hour.
pub fn resolved(page: &str) -> Option<Vec<SiteStream>> {
    RESOLVED.with_borrow(|cache| {
        cache
            .get(page)
            .filter(|(at, _)| at.elapsed() < RESOLVED_FOR)
            .map(|(_, streams)| streams.clone())
    })
}

pub fn remember(page: &str, streams: &[SiteStream]) {
    RESOLVED.with_borrow_mut(|cache| {
        cache.insert(page.to_owned(), (Instant::now(), streams.to_vec()));
    });
}

/// Why a page could not be turned into streams.
#[derive(Debug)]
pub enum ResolveError {
    /// yt-dlp is not installed.
    Missing,
    Failed(String),
}

/// What yt-dlp picks: H.264 video up to 1080p with AAC sound (two
/// streams), else any video up to 1080p with sound, else the best single
/// file with both.
const FORMAT: &str = "bv*[height<=1080][vcodec^=avc1]+ba[acodec^=mp4a]/bv*[height<=1080]+ba/b[height<=1080]/b";

/// Asks yt-dlp for the streams of a video page.
pub async fn resolve(page: String) -> Result<Vec<SiteStream>, ResolveError> {
    let run = crate::platform::quiet_command("yt-dlp")
        .args(["--no-warnings", "--no-playlist", "--dump-json", "--format", FORMAT, "--", &page])
        .kill_on_drop(true)
        .output();
    let output = match tokio::time::timeout(Duration::from_secs(45), run).await {
        Err(_) => return Err(ResolveError::Failed("yt-dlp took too long".into())),
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => return Err(ResolveError::Missing),
        Ok(Err(error)) => return Err(ResolveError::Failed(error.to_string())),
        Ok(Ok(output)) => output,
    };
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let reason = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("yt-dlp failed");
        return Err(ResolveError::Failed(reason.trim().trim_start_matches("ERROR: ").to_owned()));
    }
    let info: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| ResolveError::Failed(error.to_string()))?;
    let streams = streams_of(&info);
    if streams.is_empty() {
        return Err(ResolveError::Failed("no playable stream".into()));
    }
    Ok(streams)
}

/// The chosen formats in yt-dlp's description of a video: each of
/// `requested_formats` when it picked a video and a sound, else the one.
fn streams_of(info: &serde_json::Value) -> Vec<SiteStream> {
    let stream = |format: &serde_json::Value| {
        let url = format["url"].as_str()?.to_owned();
        if !url.starts_with("http") {
            return None;
        }
        let headers = format["http_headers"]
            .as_object()
            .map(|headers| {
                headers
                    .iter()
                    .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        Some(SiteStream { url, headers })
    };
    match info["requested_formats"].as_array() {
        Some(formats) => formats.iter().filter_map(stream).collect(),
        None => stream(info).into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twenty videos in the chat, one after the other, leave nothing.
    #[cfg(target_os = "linux")]
    #[gtk::test]
    #[ignore = "a measurement"]
    fn ended_videos_leave_nothing() {
        use crate::player::tests::held;
        kc_media::init().unwrap();
        let file = std::env::temp_dir().join(format!("kc-videos-{}.mp4", std::process::id()));
        let made = gst::parse::launch(&format!(
            "videotestsrc num-buffers=60 pattern=ball ! video/x-raw,format=I420,width=1280,height=720,framerate=30/1 ! x264enc \
             ! h264parse ! mp4mux ! filesink location={}",
            file.display()
        ))
        .unwrap();
        made.set_state(gst::State::Playing).unwrap();
        made.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(60), &[gst::MessageType::Eos]).unwrap();
        made.set_state(gst::State::Null).unwrap();
        let picture = gtk::Picture::new();
        let window = gtk::Window::builder().default_width(640).default_height(360).child(&picture).build();
        window.present();
        let turn = |for_ms: u64| {
            let began = Instant::now();
            while began.elapsed() < Duration::from_millis(for_ms) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_micros(500));
            }
        };
        let mut seen = Vec::new();
        for on_processor in [false, true] {
            for round in 0..20 {
                let stream: UriStream = glib::Object::new();
                stream.imp().on_processor.set(on_processor);
                *stream.imp().uris.borrow_mut() = vec![glib::filename_to_uri(&file, None).unwrap().into()];
                stream.imp().build(&stream).unwrap();
                picture.set_paintable(Some(&stream));
                stream.play();
                for _ in 0..20 {
                    turn(300);
                    if stream.timestamp() > 0 {
                        break;
                    }
                }
                assert!(stream.intrinsic_width() == 1280 && stream.timestamp() > 0);
                picture.set_paintable(None::<&gdk::Paintable>);
                drop(stream);
                turn(50);
                if round == 4 || round == 19 {
                    seen.push(held());
                    println!("on the processor {on_processor}, after {}: {:?}", round + 1, held());
                }
            }
        }
        let _ = std::fs::remove_file(file);
        for (early, late) in [(seen[0], seen[1]), (seen[2], seen[3])] {
            assert!(late.0 < early.0 + 30.0 && late.1 <= early.1 + 3 && late.2 <= early.2 + 3, "{seen:?}");
        }
    }

    /// A video whose decoder on the graphics card fails goes on from where
    /// it was. Needs a card with one (VA-API).
    #[cfg(target_os = "linux")]
    #[gtk::test]
    #[ignore = "needs a graphics card"]
    fn a_video_goes_on_when_the_card_fails() {
        kc_media::init().unwrap();
        let file = std::env::temp_dir().join(format!("kc-card-fails-{}.mp4", std::process::id()));
        let made = gst::parse::launch(&format!(
            "videotestsrc num-buffers=300 ! video/x-raw,format=I420,width=640,height=360,framerate=30/1 ! x264enc key-int-max=15 \
             ! h264parse ! mp4mux ! filesink location={}",
            file.display()
        ))
        .unwrap();
        made.set_state(gst::State::Playing).unwrap();
        made.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(60), &[gst::MessageType::Eos]).unwrap();
        made.set_state(gst::State::Null).unwrap();

        let turn = |what: &str, until: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !until() {
                assert!(began.elapsed() < Duration::from_secs(10), "{what}: it stopped");
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let stream = UriStream::new(&[glib::filename_to_uri(&file, None).unwrap().into()]).unwrap();
        stream.play();
        turn("before", &|| stream.timestamp() > 2_000_000);
        let pipeline = stream.imp().pipeline.borrow().clone().unwrap();
        let names: Vec<_> = pipeline.iterate_recurse().into_iter().flatten().map(|element| element.name()).collect();
        assert!(names.iter().any(|name| name.starts_with("va")), "not on the card: {names:?}");
        pipeline
            .post_message(gst::message::Error::builder(gst::CoreError::Failed, "the card was lost").src(&pipeline).build())
            .unwrap();
        let before = stream.timestamp();
        turn("taking over", &|| stream.imp().on_processor.get());
        assert_ne!(stream.imp().pipeline.borrow().as_ref(), Some(&pipeline));
        turn("going on", &|| stream.timestamp() > before + 1_500_000);
        assert!(stream.error().is_none() && stream.is_playing() && stream.intrinsic_width() == 640);
        // Near where it was, not from the start.
        let position = stream.imp().pipeline.borrow().as_ref().unwrap().query_position::<gst::ClockTime>().unwrap();
        assert!(position.useconds() as i64 > before + 1_000_000, "{position}");
        turn("ending", &|| stream.is_ended());
        let _ = std::fs::remove_file(file);
    }

    /// A recording with more than one sound track, as OBS makes: the time
    /// shown is that of the picture, not of a track nobody hears.
    #[gtk::test]
    fn the_time_shown_is_that_of_the_picture() {
        // The Nix build has no display.
        if !gtk::is_initialized() {
            return;
        }
        kc_media::init().unwrap();
        let file = std::env::temp_dir().join(format!("kc-tracks-{}.mkv", std::process::id()));
        let made = gst::parse::launch(&format!(
            "matroskamux name=m ! filesink location=\"{}\" \
             videotestsrc num-buffers=240 ! video/x-raw,format=I420,width=160,height=90,framerate=30/1 ! jpegenc ! queue ! m. \
             audiotestsrc num-buffers=345 wave=silence ! audio/x-raw,rate=44100,channels=1 ! queue ! m. \
             audiotestsrc num-buffers=345 wave=silence ! audio/x-raw,rate=44100,channels=1 ! queue ! m. \
             audiotestsrc num-buffers=345 wave=silence ! audio/x-raw,rate=44100,channels=1 ! queue ! m.",
            file.display().to_string().replace('\\', "/")
        ))
        .unwrap();
        made.set_state(gst::State::Playing).unwrap();
        made.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(60), &[gst::MessageType::Eos]).unwrap();
        made.set_state(gst::State::Null).unwrap();

        let stream = UriStream::new(&[glib::filename_to_uri(&file, None).unwrap().into()]).unwrap();
        // However late a slow computer starts it, the time shown can never be
        // past the time since it was asked to play.
        let began = Instant::now();
        stream.play();
        let (mut ahead, mut shown) = (0, 0);
        while (shown <= 500_000 || began.elapsed() < Duration::from_secs(2)) && began.elapsed() < Duration::from_secs(300) {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
            shown = stream.timestamp();
            ahead = ahead.max(shown - began.elapsed().as_micros() as i64);
        }
        drop(stream);
        let _ = std::fs::remove_file(file);
        assert!(shown > 500_000 && ahead < 200_000, "it shows {shown} µs; it was {ahead} µs ahead");
    }

    /// Closed while it still loads, or while it plays, a video is gone: it
    /// neither starts later nor goes on unseen, and nothing more is fetched.
    #[gtk::test]
    fn a_closed_video_is_over() {
        // No display (the sandboxed build): no player to make.
        if !gtk::is_initialized() {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        // A server that takes the request and says nothing.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v.mp4", listener.local_addr().unwrap());
        for _ in 0..3 {
            let player = crate::video_controls::Player::new();
            let stream = UriStream::fetched(&runtime, &url).unwrap();
            player.set_media_stream(Some(&stream));
            stream.play();
            let (pipeline, cache) = (stream.imp().pipeline.borrow().clone().unwrap(), stream.imp().kept.borrow().as_ref().map(|kept| Arc::downgrade(&kept.cache)).unwrap());
            for _ in 0..50 {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(2));
            }
            let weak = stream.downgrade();
            drop(stream);
            player.set_media_stream(gtk::MediaStream::NONE);
            let began = Instant::now();
            // One that does not stop at once is told again (`stop`).
            let over = || weak.upgrade().is_none() && cache.upgrade().is_none() && pipeline.current_state() == gst::State::Null;
            while !over() && began.elapsed() < Duration::from_secs(60) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(2));
            }
            eprintln!("closed, and gone after {} ms", began.elapsed().as_millis());
            assert!(weak.upgrade().is_none(), "the stream is kept");
            assert!(cache.upgrade().is_none(), "it is still fetched");
            assert_eq!(pipeline.current_state(), gst::State::Null);
        }
    }

    /// Plays `KC_VIDEO_URL` for `KC_VIDEO_SECS` and says how it went:
    /// pictures shown in each two seconds, and when it waited.
    #[gtk::test]
    #[ignore = "plays an address"]
    fn a_video_from_an_address() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let seconds: u64 = std::env::var("KC_VIDEO_SECS").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
        let stream = UriStream::fetched(&runtime, &std::env::var("KC_VIDEO_URL").unwrap()).unwrap();
        let began = Instant::now();
        let shown = std::rc::Rc::new(Cell::new(0));
        let count = shown.clone();
        stream.connect_invalidate_contents(move |_| count.set(count.get() + 1));
        stream.connect_prepared_notify(move |_| eprintln!("{:.1} s: first picture", began.elapsed().as_secs_f64()));
        let waits = std::rc::Rc::new(Cell::new(0));
        let all = waits.clone();
        stream.connect_short(move |short| {
            all.set(all.get() + i32::from(short));
            eprintln!("{:.1} s: {}", began.elapsed().as_secs_f64(), if short { "waits" } else { "goes on" });
        });
        stream.connect_error_notify(move |stream| eprintln!("{:.1} s: ERROR {:?}", began.elapsed().as_secs_f64(), stream.error()));
        stream.play();
        let (mut each, mut last, mut next) = (Vec::new(), 0, 2);
        while began.elapsed() < Duration::from_secs(seconds) && !stream.is_ended() && stream.error().is_none() {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
            if began.elapsed() >= Duration::from_secs(next) {
                each.push(shown.get() - last);
                (last, next) = (shown.get(), next + 2);
            }
        }
        eprintln!("{:.1} s: over, ended {}, at {:.1} s of {:.1}; {} pictures, every 2 s {each:?}; {} waits", began.elapsed().as_secs_f64(),
            stream.is_ended(), stream.timestamp() as f64 / 1e6, stream.duration() as f64 / 1e6, shown.get(), waits.get());
        assert!(shown.get() > 0 && stream.error().is_none());
    }

    #[test]
    fn picked_formats_come_with_their_headers() {
        let info = serde_json::json!({
            "url": "ignored-when-two",
            "requested_formats": [
                {"url": "https://v.example/video", "http_headers": {"User-Agent": "UA"}},
                {"url": "https://v.example/audio", "http_headers": {}}
            ]
        });
        let streams = streams_of(&info);
        assert_eq!(streams.len(), 2);
        assert_eq!(streams[0].headers, vec![("User-Agent".to_owned(), "UA".to_owned())]);
        let single = serde_json::json!({"url": "https://v.example/both"});
        assert_eq!(streams_of(&single), vec![SiteStream { url: "https://v.example/both".into(), headers: vec![] }]);
    }
}
