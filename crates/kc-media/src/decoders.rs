//! Decoding on the graphics card what others share.
//!
//! The card's decoder is tried before it is used, in a process of its own: a
//! driver can hang or crash. It runs in a pipeline of its own in front of the
//! picture, so that one that fails during a call is replaced by the
//! processor's without touching what the interface shows.
//!
//! On Linux its pictures stay on the card (DMABuf) when the interface can
//! draw them from there.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use crate::decode::VideoFeed;
use crate::error::{Error, Result};

/// The processor's decoder, without the delay of frame threads (and see
/// [`crate::decode_safely`]).
const PROCESSOR: &str = "avdec_h264 thread-type=slice direct-rendering=false";
/// Frames kept to start over from.
const MOST_KEPT: usize = 600;
/// A decoder that is behind by more than this, and made nothing for
/// [`STOPPED`], hangs.
const BEHIND: u64 = 3;
const STOPPED: Duration = Duration::from_secs(1);
const FRAME_WAIT: Duration = Duration::from_secs(3);
/// After this many failures in calls the card is left alone for this run.
const MOST_FAILURES: u32 = 3;

static FAILURES: AtomicU32 = AtomicU32::new(0);

/// How to decode on the card.
#[derive(Clone, Debug)]
pub(crate) struct Choice {
    pub element: String,
    /// What it hands on: something the picture's sink takes.
    pub output: gst::Caps,
}

/// A decoder of the card that is known to work, for pictures that go to
/// something taking `shown`. Does not wait.
pub(crate) fn hardware(shown: &gst::Caps) -> Option<Choice> {
    if FAILURES.load(Ordering::Relaxed) >= MOST_FAILURES {
        return None;
    }
    let working = working();
    // One whose pictures need not leave the card, if there is any.
    let on_card = working.iter().find_map(|element| {
        let output = made_by(element)?.intersect(&dmabuf()).intersect(shown);
        (!output.is_empty()).then(|| Choice { element: element.clone(), output })
    });
    // Through main memory only where that pays. On Linux it does not: read
    // back from a Radeon, 1080p60 took half a core, against a third
    // without the card.
    on_card.or_else(|| {
        let element = working.into_iter().next().filter(|_| cfg!(windows))?;
        Some(Choice { element, output: gst::Caps::new_empty_simple("video/x-raw") })
    })
}

fn dmabuf() -> gst::Caps {
    gst::Caps::builder("video/x-raw").features(["memory:DMABuf"]).build()
}

/// What `element` can hand on.
fn made_by(element: &str) -> Option<gst::Caps> {
    let factory = gst::ElementFactory::find(element)?;
    let template = factory.static_pad_templates().into_iter().find(|pad| pad.direction() == gst::PadDirection::Src)?;
    Some(template.caps())
}

#[cfg(windows)]
fn working() -> Vec<String> {
    use crate::windows::startup::{DECODER, tried};
    if tried(DECODER) == Some(true) { vec![DECODER.to_owned()] } else { Vec::new() }
}

#[cfg(target_os = "linux")]
use linux::working;
#[cfg(target_os = "linux")]
pub use linux::{helper, try_later, use_only};

#[cfg(not(any(windows, target_os = "linux")))]
fn working() -> Vec<String> {
    Vec::new()
}

/// Trying the decoders on Linux: VA-API's (AMD, Intel), one per card. Not
/// NVIDIA's own, whose pictures would have to go through main memory.
#[cfg(target_os = "linux")]
mod linux {
    use std::process::{Command, Stdio};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use gstreamer as gst;
    use gstreamer::prelude::*;

    const ARGUMENT: &str = "--try-decoder";
    const TRIAL_LIMIT: Duration = Duration::from_secs(10);
    /// The window comes first.
    const START_WAIT: Duration = Duration::from_secs(2);

    static WORKING: Mutex<Vec<String>> = Mutex::new(Vec::new());

    pub(crate) fn working() -> Vec<String> {
        WORKING.lock().map(|working| working.clone()).unwrap_or_default()
    }

    /// Takes these decoders as working, for tests and measurements.
    #[doc(hidden)]
    pub fn use_only(elements: &[&str]) {
        super::FAILURES.store(0, super::Ordering::Relaxed);
        if let Ok(mut working) = WORKING.lock() {
            *working = elements.iter().map(|&element| element.to_owned()).collect();
        }
    }

    /// The decoders there are, the first card's first.
    fn there() -> Vec<String> {
        let factories = gst::ElementFactory::factories_with_type(gst::ElementFactoryType::DECODER, gst::Rank::NONE);
        let mut names: Vec<String> = factories
            .iter()
            .map(|factory| factory.name().to_string())
            .filter(|name| name.starts_with("va") && name.contains("h264") && name.ends_with("dec"))
            .collect();
        // `vah264dec` before `varenderD129h264dec`.
        names.sort_by_key(|name| (name.len(), name.clone()));
        names
    }

    /// Tries them on a thread of its own, each in a process of its own.
    pub fn try_later() {
        let _ = std::thread::Builder::new().name("try-decoders".into()).spawn(|| {
            std::thread::sleep(START_WAIT);
            if crate::init().is_err() {
                return;
            }
            for element in there() {
                match in_helper(&element) {
                    Ok(first_frame_ms) => {
                        tracing::info!(element, first_frame_ms, "the graphics card's decoder works");
                        if let Ok(mut working) = WORKING.lock() {
                            working.push(element);
                        }
                    }
                    Err(reason) => tracing::info!(element, reason, "the graphics card's decoder is not used"),
                }
            }
        });
    }

    fn in_helper(element: &str) -> Result<u64, String> {
        let program = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut child = Command::new(program)
            .args([ARGUMENT, element])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| error.to_string())?;
        let began = Instant::now();
        let ended = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if began.elapsed() < TRIAL_LIMIT => std::thread::sleep(Duration::from_millis(20)),
                Ok(None) => {
                    let _ = child.kill();
                    // One stuck in a driver may never end.
                    let _ = child.try_wait();
                    return Err("it hangs".to_owned());
                }
                Err(error) => return Err(error.to_string()),
            }
        };
        let said = child.stdout.take().and_then(|out| std::io::read_to_string(out).ok()).unwrap_or_default();
        match said.trim().split_once(' ') {
            Some(("ok", ms)) if ended.success() => ms.parse().map_err(|_| "an unreadable result".to_owned()),
            Some(("no", reason)) => Err(reason.to_owned()),
            _ => Err(format!("the trial ended early ({ended})")),
        }
    }

    /// Does a trial's work if this process was started for one. For `main`,
    /// before anything else.
    pub fn helper() -> bool {
        let mut arguments = std::env::args().skip(1);
        let (Some(ARGUMENT), Some(element)) = (arguments.next().as_deref(), arguments.next()) else {
            return false;
        };
        // Ends with the program that started it.
        // SAFETY: a plain call.
        unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) };
        let result = gst::init().map_err(|error| error.to_string()).and_then(|()| super::trial(&element));
        match result {
            Ok(took) => println!("ok {}", took.as_millis()),
            Err(reason) => println!("no {}", reason.replace('\n', " ")),
        }
        true
    }
}

/// Shows each frame at once: it waits for no later one.
pub(crate) fn chain(element: &str) -> String {
    let known = gst::ElementFactory::make(element).build().is_ok_and(|made| made.find_property("compliance").is_some());
    if known { format!("{element} compliance=flexible") } else { element.to_owned() }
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
    /// Where the pictures are shown.
    display: glib::WeakRef<gst::Pipeline>,
    display_failed: AtomicBool,
    decoded: Arc<AtomicU64>,
    running: Mutex<Option<Running>>,
    kept: Mutex<VecDeque<gst::Buffer>>,
    given: AtomicU64,
    made: AtomicU64,
    /// When the decoder last made a picture, or was given one to make.
    moved: Mutex<Instant>,
    /// The processor has taken over, or everything is over.
    settled: AtomicBool,
    replaced: AtomicBool,
    over: AtomicBool,
}

impl Front {
    pub(crate) fn start(
        feed: Arc<VideoFeed>,
        decoder: &str,
        output: &gst::Caps,
        shown: gst_app::AppSrc,
        display: &gst::Pipeline,
        decoded: Arc<AtomicU64>,
    ) -> Result<Self> {
        let shared = Arc::new(Shared {
            feed,
            shown,
            display: display.downgrade(),
            display_failed: AtomicBool::new(false),
            decoded,
            running: Mutex::new(None),
            kept: Mutex::new(VecDeque::new()),
            given: AtomicU64::new(0),
            made: AtomicU64::new(0),
            moved: Mutex::new(Instant::now()),
            settled: AtomicBool::new(false),
            replaced: AtomicBool::new(false),
            over: AtomicBool::new(false),
        });
        let running = shared.launch(decoder, output)?;
        let source = running.source.clone();
        if let Ok(mut slot) = shared.running.lock() {
            *slot = Some(running);
        }
        if let Some(bus) = display.bus() {
            let weak = Arc::downgrade(&shared);
            bus.set_sync_handler(move |_, message| {
                if let gst::MessageView::Error(error) = message.view()
                    && let Some(shared) = weak.upgrade()
                {
                    shared.display_failed.store(true, Ordering::Relaxed);
                    let reason = format!("showing: {} ({})", error.error(), error.debug().unwrap_or_default());
                    Shared::give_up(&weak, reason);
                }
                gst::BusSyncReply::Drop
            });
        }
        let weak = Arc::downgrade(&shared);
        shared.feed.attach(move |frame| {
            let buffer = gst::Buffer::from_mut_slice(frame);
            if let Some(shared) = weak.upgrade() {
                shared.given(&buffer);
            }
            let _ = source.push_buffer(buffer);
        });
        Ok(Self { shared })
    }

    pub(crate) fn on_card(&self) -> bool {
        !self.shared.settled.load(Ordering::Relaxed)
    }
}

impl Drop for Front {
    fn drop(&mut self) {
        self.shared.over.store(true, Ordering::Relaxed);
        self.shared.settled.store(true, Ordering::Relaxed);
        self.shared.feed.detach();
        // Not on this thread: it draws the window, and a driver may hang.
        let shared = self.shared.clone();
        std::thread::spawn(move || shared.stop());
    }
}

impl Shared {
    fn stop(&self) {
        let running = self.running.lock().ok().and_then(|mut running| running.take());
        if let Some(running) = running {
            let _ = running.pipeline.set_state(gst::State::Null);
        }
    }

    fn launch(self: &Arc<Self>, decoder: &str, output: &gst::Caps) -> Result<Running> {
        let failed = |error: &dyn std::fmt::Display| Error::Message(format!("video decoder {decoder}: {error}"));
        let pipeline = gst::parse::launch(&format!(
            "appsrc name=in is-live=true do-timestamp=true format=time \
             caps=video/x-h264,stream-format=byte-stream,alignment=au \
             ! h264parse ! {decoder} ! appsink name=out sync=false"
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
        sink.set_caps(Some(output));

        if decoder != PROCESSOR
            && let Some(pad) = source.static_pad("src")
        {
            pad.add_probe(gst::PadProbeType::BUFFER, |_, info| {
                let roomy = info
                    .buffer()
                    .and_then(|buffer| buffer.map_readable().ok())
                    .and_then(|frame| crate::h264::with_room(frame.as_slice()));
                if let (Some(roomy), Some(old)) = (roomy, info.buffer_mut()) {
                    let mut new = gst::Buffer::from_mut_slice(roomy);
                    let about = gst::BufferCopyFlags::FLAGS | gst::BufferCopyFlags::TIMESTAMPS;
                    let _ = old.copy_into(new.make_mut(), about, ..);
                    *old = new;
                }
                gst::PadProbeReturn::Ok
            });
        }

        let weak = Arc::downgrade(self);
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let shared = weak.upgrade().ok_or(gst::FlowError::Eos)?;
                    shared.moved();
                    shared.made.store(shared.given.load(Ordering::Relaxed), Ordering::Relaxed);
                    shared.decoded.fetch_add(1, Ordering::Relaxed);
                    let _ = shared.shown.push_sample(&sample);
                    Ok(gst::FlowSuccess::Ok)
                })
                // Pictures with padding are fine: none has to be copied to
                // take it off.
                .propose_allocation(|_, query| {
                    query.add_allocation_meta::<gst_video::VideoMeta>(None);
                    true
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
        let behind = given.saturating_sub(self.made.load(Ordering::Relaxed));
        if behind <= 1 {
            self.moved();
        }
        let stopped = || self.moved.lock().is_ok_and(|moved| moved.elapsed() > STOPPED);
        if behind > BEHIND && !self.settled.load(Ordering::Relaxed) && stopped() {
            Self::give_up(&Arc::downgrade(self), format!("no picture for {behind} frames"));
        }
    }

    fn moved(&self) {
        if let Ok(mut moved) = self.moved.lock() {
            *moved = Instant::now();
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
        FAILURES.fetch_add(1, Ordering::Relaxed);
        tracing::warn!(reason, "the graphics card's decoder failed; decoding on the processor");
        // This is the failing pipeline's own thread, which cannot stop it.
        std::thread::spawn(move || {
            let old = shared.running.lock().ok().and_then(|mut running| running.take());
            // A display that failed takes pictures again after a restart.
            if shared.display_failed.load(Ordering::Relaxed)
                && let Some(display) = shared.display.upgrade()
            {
                let _ = display.set_state(gst::State::Ready);
                let _ = display.set_state(gst::State::Playing);
            }
            let result = shared.launch(PROCESSOR, &gst::Caps::new_empty_simple("video/x-raw"));
            match result {
                Ok(running) => {
                    let source = running.source.clone();
                    if let Ok(mut slot) = shared.running.lock() {
                        *slot = Some(running);
                    }
                    if shared.over.load(Ordering::Relaxed) {
                        // The video ended meanwhile, and what ended it may
                        // have come before this decoder was there to stop.
                        shared.stop();
                    } else {
                        let first = source.clone();
                        let decoder = move |frame| {
                            let _ = source.push_buffer(gst::Buffer::from_mut_slice(frame));
                        };
                        shared.feed.replace(decoder, || {
                            for buffer in shared.again() {
                                let _ = first.push_buffer(buffer);
                            }
                        });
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
pub(crate) fn trial(element: &str) -> std::result::Result<Duration, String> {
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
        let reason = || error_of(&pipeline);
        if pipeline.set_state(gst::State::Playing).is_err() {
            return Err(reason().unwrap_or_else(|| "it would not start".to_owned()));
        }
        let (mut first, mut out) = (None, 0);
        let count = frames.len();
        for (index, frame) in frames.into_iter().enumerate() {
            let frame = crate::h264::with_room(&frame).unwrap_or(frame);
            let _ = source.push_buffer(gst::Buffer::from_mut_slice(frame));
            // Each picture before the next frame goes in: anything else would
            // be delay.
            while out <= index {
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
        if out < count {
            return Err(format!("only {out} of {count} pictures"));
        }
        first.ok_or_else(|| "no picture".to_owned())
    })();
    let _ = pipeline.set_state(gst::State::Null);
    result
}

/// The error `pipeline` reported, if it did.
pub(crate) fn error_of(pipeline: &gst::Pipeline) -> Option<String> {
    let message = pipeline
        .bus()?
        .timed_pop_filtered(gst::ClockTime::from_mseconds(200), &[gst::MessageType::Error])?;
    match message.view() {
        gst::MessageView::Error(error) => Some(format!("{} ({})", error.error(), error.debug().unwrap_or_default())),
        _ => None,
    }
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

    fn raw() -> gst::Caps {
        gst::Caps::new_empty_simple("video/x-raw")
    }

    /// Shows sixty frames, one every `step_ms`, through `decoder` and
    /// `display`: how many were decoded and shown, and whether the processor
    /// took over. Waited for until `enough`, as a busy machine takes longer.
    fn shown_with(decoder: &str, display: &str, step_ms: u64, enough: impl Fn(u64, u64, bool) -> bool) -> (u64, u64, bool) {
        gst::init().unwrap();
        let pipeline = gst::parse::launch(&format!("appsrc name=in is-live=true format=time ! {display} ! fakesink name=out sync=false"))
            .unwrap()
            .downcast::<gst::Pipeline>()
            .unwrap();
        let shown = pipeline.by_name("in").unwrap().downcast::<gst_app::AppSrc>().unwrap();
        let count = Arc::new(AtomicU64::new(0));
        let into = count.clone();
        pipeline.by_name("out").unwrap().static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            into.fetch_add(1, Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        pipeline.set_state(gst::State::Playing).unwrap();
        let feed = Arc::new(VideoFeed::default());
        let decoded = Arc::new(AtomicU64::new(0));
        let front = Front::start(feed.clone(), decoder, &raw(), shown, &pipeline, decoded.clone()).unwrap();
        for frame in crate::decode::test_pattern(60, 60).unwrap() {
            let keyframe = crate::video::is_keyframe(&frame);
            feed.push(frame, keyframe);
            std::thread::sleep(Duration::from_millis(step_ms));
        }
        std::thread::sleep(Duration::from_millis(1500));
        let began = Instant::now();
        while !enough(decoded.load(Ordering::Relaxed), count.load(Ordering::Relaxed), !front.on_card())
            && began.elapsed() < Duration::from_secs(300)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let replaced = !front.on_card();
        drop(front);
        pipeline.set_state(gst::State::Null).unwrap();
        FAILURES.store(0, Ordering::Relaxed);
        (decoded.load(Ordering::Relaxed), count.load(Ordering::Relaxed), replaced)
    }

    #[test]
    fn a_decoder_that_breaks_is_replaced() {
        let (decoded, shown, replaced) = shown_with(PROCESSOR, "identity", 10, |decoded, shown, _| decoded >= 60 && shown >= 55);
        assert!(decoded == 60 && shown >= 55 && !replaced, "{decoded} {shown} {replaced}");
        // Breaks after twenty frames; the sixty since the only keyframe
        // are all decoded again.
        let (decoded, _, replaced) = shown_with("identity error-after=20 ! avdec_h264 thread-type=slice", "identity", 10, |decoded, _, replaced| {
            replaced && decoded >= 60
        });
        assert!(replaced && decoded >= 60, "{decoded} {replaced}");
    }

    #[test]
    fn a_decoder_that_hangs_is_replaced_within_a_second_or_so() {
        let (decoded, shown, replaced) = shown_with("avdec_h264 ! valve drop=true", "identity", 30, |decoded, shown, replaced| {
            replaced && decoded >= 60 && shown > 5
        });
        assert!(replaced && decoded >= 60 && shown > 5, "{decoded} {shown} {replaced}");
    }

    #[test]
    fn a_display_that_refuses_the_card_s_pictures_goes_on_with_the_processor_s() {
        let (_, shown, replaced) = shown_with(PROCESSOR, "identity error-after=20", 20, |_, shown, replaced| replaced && shown > 25);
        assert!(replaced && shown > 25, "{shown} {replaced}");
    }
}
