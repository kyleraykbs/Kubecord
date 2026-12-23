//! Decoding on the graphics card what others share.
//!
//! The card's decoder is tried before it is used (see [`super::startup`]).
//! It runs in a pipeline of its own in front of the picture, so that one
//! that fails during a call is replaced by the processor's without touching
//! what the interface shows.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::decode::VideoFeed;
use crate::error::{Error, Result};

/// The processor's decoder, without the delay of frame threads.
const PROCESSOR: &str = "avdec_h264 thread-type=slice";
/// Frames kept to start over from.
const MOST_KEPT: usize = 600;
/// A decoder that is this many frames behind has stopped.
const TOO_FAR_BEHIND: u64 = 90;
const FRAME_WAIT: Duration = Duration::from_secs(3);

/// Set when the card's decoder failed in a call: not used again this run.
static FAILED: AtomicBool = AtomicBool::new(false);

/// The card's decoder, if it is known to work. Does not wait.
pub(crate) fn hardware() -> Option<String> {
    let works = super::startup::tried(super::startup::DECODER) == Some(true) && !FAILED.load(Ordering::Relaxed);
    works.then(|| chain(super::startup::DECODER))
}

/// Shows each frame at once: it waits for no later one.
fn chain(element: &str) -> String {
    format!("{element} compliance=flexible")
}

struct Running {
    pipeline: gst::Pipeline,
    source: gst_app::AppSrc,
}

/// A decoder that hands its pictures to `shown`.
pub(crate) struct Front {
    shared: Arc<Shared>,
}

struct Shared {
    feed: Arc<VideoFeed>,
    shown: gst_app::AppSrc,
    decoded: Arc<AtomicU64>,
    running: Mutex<Option<Running>>,
    kept: Mutex<VecDeque<gst::Buffer>>,
    given: AtomicU64,
    made: AtomicU64,
    /// The processor has taken over, or everything is over.
    settled: AtomicBool,
    replaced: AtomicBool,
    over: AtomicBool,
}

impl Front {
    pub(crate) fn start(
        feed: Arc<VideoFeed>,
        decoder: &str,
        shown: gst_app::AppSrc,
        decoded: Arc<AtomicU64>,
    ) -> Result<Self> {
        let shared = Arc::new(Shared {
            feed,
            shown,
            decoded,
            running: Mutex::new(None),
            kept: Mutex::new(VecDeque::new()),
            given: AtomicU64::new(0),
            made: AtomicU64::new(0),
            settled: AtomicBool::new(false),
            replaced: AtomicBool::new(false),
            over: AtomicBool::new(false),
        });
        let running = shared.launch(decoder)?;
        let source = running.source.clone();
        if let Ok(mut slot) = shared.running.lock() {
            *slot = Some(running);
        }
        let weak = Arc::downgrade(&shared);
        shared.feed.watch(move |buffer| {
            if let Some(shared) = weak.upgrade() {
                shared.given(buffer);
            }
        });
        shared.feed.attach(source);
        Ok(Self { shared })
    }
}

impl Drop for Front {
    fn drop(&mut self) {
        self.shared.over.store(true, Ordering::Relaxed);
        self.shared.settled.store(true, Ordering::Relaxed);
        self.shared.feed.detach();
        // Not on this thread: it draws the window, and a driver may hang.
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            if let Ok(mut running) = shared.running.lock()
                && let Some(running) = running.take()
            {
                let _ = running.pipeline.set_state(gst::State::Null);
            }
        });
    }
}

impl Shared {
    fn launch(self: &Arc<Self>, decoder: &str) -> Result<Running> {
        let failed = |error: &dyn std::fmt::Display| Error::Message(format!("video decoder {decoder}: {error}"));
        let pipeline = gst::parse::launch(&format!(
            "appsrc name=in is-live=true do-timestamp=true format=time \
             caps=video/x-h264,stream-format=byte-stream,alignment=au \
             ! h264parse ! {decoder} ! video/x-raw ! appsink name=out sync=false"
        ))
        .map_err(|error| failed(&error))?
        .downcast::<gst::Pipeline>()
        .map_err(|_| failed(&"not a pipeline"))?;
        let source = pipeline
            .by_name("in")
            .and_then(|element| element.downcast::<gst_app::AppSrc>().ok())
            .ok_or_else(|| failed(&"no source"))?;
        let sink = pipeline
            .by_name("out")
            .and_then(|element| element.downcast::<gst_app::AppSink>().ok())
            .ok_or_else(|| failed(&"no sink"))?;

        let weak = Arc::downgrade(self);
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let shared = weak.upgrade().ok_or(gst::FlowError::Eos)?;
                    shared.made.store(shared.given.load(Ordering::Relaxed), Ordering::Relaxed);
                    shared.decoded.fetch_add(1, Ordering::Relaxed);
                    let _ = shared.shown.push_sample(&sample);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        if let Some(bus) = pipeline.bus() {
            let weak = Arc::downgrade(self);
            bus.set_sync_handler(move |_, message| {
                if let gst::MessageView::Error(error) = message.view() {
                    let reason = format!("{} ({})", error.error(), error.debug().unwrap_or_default());
                    Self::give_up(&weak, reason);
                }
                gst::BusSyncReply::Drop
            });
        }
        if let Err(error) = pipeline.set_state(gst::State::Playing) {
            let _ = pipeline.set_state(gst::State::Null);
            return Err(failed(&error));
        }
        Ok(Running { pipeline, source })
    }

    /// A frame goes into the decoder.
    fn given(self: &Arc<Self>, buffer: &gst::Buffer) {
        // Kept until the processor has taken over: it needs them all.
        if self.replaced.load(Ordering::Relaxed) {
            return;
        }
        let keyframe = buffer.map_readable().is_ok_and(|frame| crate::video::is_keyframe(frame.as_slice()));
        if let Ok(mut kept) = self.kept.lock() {
            if keyframe || kept.len() >= MOST_KEPT {
                kept.clear();
            }
            if keyframe || !kept.is_empty() {
                kept.push_back(buffer.clone());
            }
        }
        let given = self.given.fetch_add(1, Ordering::Relaxed) + 1;
        if given.saturating_sub(self.made.load(Ordering::Relaxed)) > TOO_FAR_BEHIND && !self.settled.load(Ordering::Relaxed) {
            Self::give_up(&Arc::downgrade(self), format!("no picture for {TOO_FAR_BEHIND} frames"));
        }
    }

    /// What the processor starts over from: everything since the latest
    /// keyframe.
    fn again(&self) -> Vec<gst::Buffer> {
        self.replaced.store(true, Ordering::Relaxed);
        let kept = self.kept.lock().map(|mut kept| std::mem::take(&mut *kept)).unwrap_or_default();
        kept.into_iter()
            .map(|kept| {
                let mut buffer = kept.copy();
                if let Some(buffer) = buffer.get_mut() {
                    buffer.set_pts(None);
                    buffer.set_dts(None);
                }
                buffer
            })
            .collect()
    }

    /// Replaces the card's decoder by the processor's, once, from the
    /// latest keyframe on.
    fn give_up(weak: &Weak<Self>, reason: String) {
        let Some(shared) = weak.upgrade() else { return };
        if shared.settled.swap(true, Ordering::Relaxed) {
            if !shared.over.load(Ordering::Relaxed) {
                tracing::warn!(reason, "video decoder error");
            }
            return;
        }
        FAILED.store(true, Ordering::Relaxed);
        tracing::warn!(reason, "the graphics card's decoder failed; decoding on the processor");
        // This is the failing pipeline's own thread, which cannot stop it.
        std::thread::spawn(move || {
            let old = shared.running.lock().ok().and_then(|mut running| running.take());
            let result = shared.launch(PROCESSOR);
            match result {
                Ok(running) => {
                    let source = running.source.clone();
                    if let Ok(mut slot) = shared.running.lock() {
                        *slot = Some(running);
                    }
                    if !shared.over.load(Ordering::Relaxed) {
                        shared.feed.replace(source, || shared.again());
                    }
                }
                Err(error) => tracing::warn!(%error, "the processor's decoder did not start"),
            }
            // Last: with a hanging driver this never returns.
            if let Some(old) = old {
                let _ = old.pipeline.set_state(gst::State::Null);
            }
        });
    }
}

/// Decodes a moving test picture frame by frame; how long the first took,
/// or what is wrong with the decoder.
pub(super) fn trial(element: &str) -> std::result::Result<Duration, String> {
    trial_of(&chain(element))
}

fn trial_of(decoder: &str) -> std::result::Result<Duration, String> {
    let frames = crate::decode::test_pattern(40, 20).map_err(|error| error.to_string())?;
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=in is-live=true do-timestamp=true format=time \
         caps=video/x-h264,stream-format=byte-stream,alignment=au \
         ! h264parse ! {decoder} ! video/x-raw ! videoconvert ! video/x-raw,format=GRAY8 ! appsink name=out sync=false"
    ))
    .map_err(|error| error.to_string())?
    .downcast::<gst::Pipeline>()
    .map_err(|_| "not a pipeline")?;
    let source = pipeline.by_name("in").and_then(|element| element.downcast::<gst_app::AppSrc>().ok()).ok_or("no source")?;
    let sink = pipeline.by_name("out").and_then(|element| element.downcast::<gst_app::AppSink>().ok()).ok_or("no sink")?;
    let result = (|| {
        let began = Instant::now();
        let reason = || crate::video::error_of(&pipeline);
        if pipeline.set_state(gst::State::Playing).is_err() {
            return Err(reason().unwrap_or_else(|| "it would not start".to_owned()));
        }
        let (mut first, mut out) = (None, 0);
        let count = frames.len();
        for (index, frame) in frames.into_iter().enumerate() {
            let _ = source.push_buffer(gst::Buffer::from_mut_slice(frame));
            // One frame may be held back, never more: that would be delay.
            while out < index {
                let wait = gst::ClockTime::from_mseconds(FRAME_WAIT.as_millis() as u64);
                let Some(sample) = sink.try_pull_sample(wait) else {
                    return Err(reason().unwrap_or_else(|| format!("it holds pictures back: {out} of {}", index + 1)));
                };
                out += 1;
                first.get_or_insert_with(|| began.elapsed());
                let map = sample.buffer().and_then(|buffer| buffer.map_readable().ok()).ok_or("an unreadable picture")?;
                let (dark, bright) = map.iter().fold((255, 0), |(low, high), &grey| (grey.min(low), grey.max(high)));
                // A white ball on black.
                if bright < 180 || dark > 60 {
                    return Err(format!("picture {out} is wrong (from {dark} to {bright})"));
                }
            }
        }
        if out + 1 < count {
            return Err(format!("only {out} of {count} pictures"));
        }
        first.ok_or_else(|| "no picture".to_owned())
    })();
    let _ = pipeline.set_state(gst::State::Null);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decoder_is_tried() {
        gst::init().unwrap();
        trial_of(PROCESSOR).unwrap();
        // One that keeps pictures back, and one that breaks.
        assert!(trial_of("identity drop-probability=1 ! avdec_h264").is_err());
        assert!(trial_of("identity error-after=3 ! avdec_h264").is_err());
        assert!(trial_of("nosuchdec").is_err());
    }

    fn shown_with(decoder: &str) -> (u64, bool) {
        gst::init().unwrap();
        let pipeline = gst::Pipeline::new();
        let shown = gst_app::AppSrc::builder().is_live(true).format(gst::Format::Time).build();
        let sink = gst::ElementFactory::make("fakesink").property("sync", false).build().unwrap();
        pipeline.add_many([shown.upcast_ref(), &sink]).unwrap();
        shown.link(&sink).unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let feed = Arc::new(VideoFeed::default());
        let decoded = Arc::new(AtomicU64::new(0));
        let front = Front::start(feed.clone(), decoder, shown, decoded.clone()).unwrap();
        for frame in crate::decode::test_pattern(60, 60).unwrap() {
            let keyframe = crate::video::is_keyframe(&frame);
            feed.push(frame, keyframe);
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(1500));
        let replaced = front.shared.settled.load(Ordering::Relaxed);
        drop(front);
        pipeline.set_state(gst::State::Null).unwrap();
        (decoded.load(Ordering::Relaxed), replaced)
    }

    #[test]
    fn a_decoder_that_breaks_is_replaced() {
        let (decoded, replaced) = shown_with(PROCESSOR);
        assert!(decoded >= 58 && !replaced, "{decoded} {replaced}");
        // Breaks after twenty frames; the sixty since the only keyframe
        // are all decoded again.
        let (decoded, replaced) = shown_with("identity error-after=20 ! avdec_h264 thread-type=slice");
        assert!(replaced && decoded >= 58, "{decoded} {replaced}");
        FAILED.store(false, Ordering::Relaxed);
    }
}
