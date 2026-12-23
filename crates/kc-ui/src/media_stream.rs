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

impl UriStream {
    /// A stream of `uris` (one, or a video and an audio one), loading at
    /// once; play it with `MediaStreamExt::play`. `None` when GStreamer
    /// lacks the elements it needs.
    pub fn new(uris: &[String]) -> Option<Self> {
        let stream: Self = glib::Object::new();
        stream.imp().build(&stream, uris)?;
        Some(stream)
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct UriStream {
        pub pipeline: RefCell<Option<gst::Pipeline>>,
        pub paintable: RefCell<Option<gdk::Paintable>>,
        pub watch: RefCell<Option<gst::bus::BusWatchGuard>>,
        pub ticker: RefCell<Option<glib::SourceId>>,
        pub prepared: Cell<bool>,
        pub seeking: Cell<bool>,
        /// Muted, volume: applied to the audio branch when it appears.
        pub audio: Arc<Mutex<(bool, f64)>>,
        pub has_audio: Arc<Mutex<bool>>,
        pub has_video: Arc<Mutex<bool>>,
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
            *self.audio.lock().unwrap() = (false, 1.0);
        }

        fn dispose(&self) {
            if let Some(ticker) = self.ticker.take() {
                ticker.remove();
            }
            self.watch.take();
            if let Some(pipeline) = self.pipeline.take() {
                let _ = pipeline.set_state(gst::State::Null);
            }
        }
    }

    impl PaintableImpl for UriStream {
        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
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
            // Played again after the end: from the start. The pipeline is
            // still at its end (GTK only marks the stream ended), and set
            // playing there it would end again at once.
            let obj = self.obj();
            if obj.is_ended() {
                let replay = pipeline.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, gst::ClockTime::ZERO);
                tracing::debug!(ok = replay.is_ok(), "video replay");
                obj.update(0);
            }
            pipeline.set_state(gst::State::Playing).is_ok()
        }

        fn pause(&self) {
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
            *self.audio.lock().unwrap() = (muted, volume);
            if let Some(element) = self.pipeline.borrow().as_ref().and_then(|p| p.by_name(VOLUME)) {
                element.set_property("mute", muted);
                element.set_property("volume", volume);
            }
        }
    }

    impl UriStream {
        pub fn build(&self, obj: &super::UriStream, uris: &[String]) -> Option<()> {
            kc_media::init().ok()?;
            let pipeline = gst::Pipeline::new();
            let sink = gst::ElementFactory::make("gtk4paintablesink").build().ok()?;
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

            for uri in uris.iter().take(2) {
                // `download`: an HTTP stream is buffered into a file the
                // demuxer can read anywhere in, so YouTube's fragmented MP4
                // can be seeked (fed as a plain stream, it cannot).
                let decode = gst::ElementFactory::make("uridecodebin")
                    .property("uri", uri)
                    .property("download", uri.starts_with("http"))
                    // Only a window of it is kept (not the whole video).
                    .property("ring-buffer-max-size", 64u64 * 1024 * 1024)
                    .build()
                    .ok()?;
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
                        link_branch(&pipeline, pad, &["queue", "videoconvert"], Some(sink.clone()))
                    } else if kind.starts_with("audio/") && !std::mem::replace(&mut *has_audio.lock().unwrap(), true) {
                        let (muted, volume) = *audio.lock().unwrap();
                        let level = gst::ElementFactory::make("volume")
                            .name(VOLUME)
                            .property("mute", muted)
                            .property("volume", volume)
                            .build()
                            .ok();
                        let out = gst::ElementFactory::make("autoaudiosink").build().ok();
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
                        // A second picture or sound, or subtitles: discarded.
                        link_branch(&pipeline, pad, &[], gst::ElementFactory::make("fakesink").build().ok())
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
            let ticker = glib::timeout_add_local(Duration::from_millis(250), move || {
                let Some(obj) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let imp = obj.imp();
                if imp.prepared.get() && !imp.seeking.get() && obj.is_playing() {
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
                    } else if self.seeking.replace(false) {
                        obj.seek_success();
                        let position = self.pipeline.borrow().as_ref().and_then(|p| p.query_position::<gst::ClockTime>());
                        if let Some(position) = position {
                            obj.update(position.useconds() as i64);
                        }
                    }
                }
                gst::MessageView::Eos(_) => obj.stream_ended(),
                gst::MessageView::Error(error) => {
                    tracing::warn!(error = %error.error(), debug = ?error.debug(), "video playback failed");
                    if let Some(pipeline) = self.pipeline.borrow().as_ref() {
                        let _ = pipeline.set_state(gst::State::Null);
                    }
                    obj.set_error(error.error());
                }
                _ => {}
            }
        }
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
