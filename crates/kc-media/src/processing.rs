//! What happens to the microphone before it is sent: noise suppression,
//! echo cancellation and automatic gain (GStreamer's `webrtcdsp`, or `apm`;
//! then [`kc_audio::denoise`]'s neural networks), and the input sensitivity
//! gate that decides which frames are sent at all.
//!
//! Like the devices, the settings are process-global: the UI sets them and
//! the microphone capture follows them while it runs. A change to the
//! processing chain rebuilds the capture pipeline within a frame or two; a
//! change to the sensitivity applies to the next frame.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use gstreamer as gst;
pub use kc_audio::denoise::NoiseSuppression;
pub use kc_audio::gate::{FLOOR_DB, GateAction, HOLD_FRAMES, Sensitivity, VoiceGate, level_db, shown_threshold};
use parking_lot::RwLock;

/// How hard WebRTC's suppressor works.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum WebRtcLevel {
    Low,
    Moderate,
    High,
    VeryHigh,
}

/// The microphone settings that are not the device or the volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceProcessing {
    pub noise_suppression: NoiseSuppression,
    /// How much of the noise goes: 0 none, 1 all it can.
    pub noise_strength: f32,
    pub echo_cancellation: bool,
    pub auto_gain: bool,
    /// Let kubecord find the level of the room and send only what rises
    /// above it; when off, `threshold_db` decides.
    pub auto_sensitivity: bool,
    /// Frames quieter than this (dBFS, RMS) are not sent.
    pub threshold_db: f32,
}

impl Default for VoiceProcessing {
    fn default() -> Self {
        Self {
            noise_suppression: NoiseSuppression::Off,
            noise_strength: 1.0,
            echo_cancellation: false,
            auto_gain: false,
            auto_sensitivity: true,
            threshold_db: DEFAULT_THRESHOLD_DB,
        }
    }
}

/// The manual sensitivity's starting point: under normal speech, over a
/// quiet room.
pub const DEFAULT_THRESHOLD_DB: f32 = -50.0;

impl VoiceProcessing {
    /// Whether two settings need different capture pipelines.
    fn same_chain(&self, other: &Self) -> bool {
        // (The neural networks are not in the pipeline.)
        self.webrtc_level() == other.webrtc_level()
            && self.echo_cancellation == other.echo_cancellation
            && self.auto_gain == other.auto_gain
    }

    /// What WebRTC's suppressor has to do. It has four levels, no more.
    pub(crate) fn webrtc_level(&self) -> Option<WebRtcLevel> {
        let level = match self.noise_strength {
            none if none <= 0.0 => return None,
            low if low <= 0.25 => WebRtcLevel::Low,
            moderate if moderate <= 0.5 => WebRtcLevel::Moderate,
            high if high <= 0.75 => WebRtcLevel::High,
            _ => WebRtcLevel::VeryHigh,
        };
        match self.noise_suppression {
            NoiseSuppression::WebRtc => Some(level),
            // Any more takes from the voice what RNNoise knows it by.
            NoiseSuppression::RnNoise => Some(level.min(WebRtcLevel::High)),
            _ => None,
        }
    }

    pub fn sensitivity(&self) -> Sensitivity {
        if self.auto_sensitivity {
            Sensitivity::Automatic
        } else {
            Sensitivity::Manual(self.threshold_db)
        }
    }
}

static SETTINGS: RwLock<VoiceProcessing> = RwLock::new(VoiceProcessing {
    noise_suppression: NoiseSuppression::Off,
    noise_strength: 1.0,
    echo_cancellation: false,
    auto_gain: false,
    auto_sensitivity: true,
    threshold_db: DEFAULT_THRESHOLD_DB,
});
/// Bumped whenever the microphone pipeline must be rebuilt.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Sets the processing; a running microphone follows.
pub fn set(processing: VoiceProcessing) {
    let mut current = SETTINGS.write();
    if !current.same_chain(&processing) {
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
    *current = processing;
}

pub fn current() -> VoiceProcessing {
    *SETTINGS.read()
}

/// Changes whenever a running microphone capture should rebuild itself:
/// the processing chain or the input device changed, or echo cancellation
/// gained or lost the playback it listens to.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

pub(crate) fn rebuild() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

// -- echo probe -----------------------------------------------------------

/// The name of the `webrtcechoprobe` in call playback. Echo cancellation
/// needs to hear what the speakers play; `webrtcdsp` finds the probe by
/// name, in any pipeline of the process.
pub(crate) const ECHO_PROBE: &str = "kcechoprobe";
/// How many playback pipelines carry the probe right now.
static ECHO_PROBES: AtomicUsize = AtomicUsize::new(0);

/// Marks a playback pipeline with the echo probe for as long as it lives.
pub(crate) struct EchoProbeGuard;

impl EchoProbeGuard {
    pub(crate) fn new() -> Self {
        if ECHO_PROBES.fetch_add(1, Ordering::Relaxed) == 0 {
            // A microphone running without the probe can now cancel echo.
            rebuild();
        }
        Self
    }
}

impl Drop for EchoProbeGuard {
    fn drop(&mut self) {
        if ECHO_PROBES.fetch_sub(1, Ordering::Relaxed) == 1 {
            rebuild();
        }
    }
}

/// Whether playback should carry the echo probe, and can (gst-plugins-bad's
/// webrtc DSP plugin is installed).
///
/// Never with WebRTC's processing called directly (`apm`), which does not
/// listen to it. The plugin must not even be loaded then: it brings an older
/// version of the same library, whose calls end up in the newer one's
/// functions, with objects of another size. That crashed.
pub(crate) fn echo_probe_available() -> bool {
    !cfg!(feature = "webrtc-apm") && crate::init().is_ok() && gst::ElementFactory::find("webrtcechoprobe").is_some()
}

// -- pipeline -------------------------------------------------------------

/// The capture format every microphone frame has.
pub(crate) const CAPTURE_CAPS: &str =
    "audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved";

/// The launch line between the capture caps and the appsink: the
/// processing elements, or nothing. `probe` says whether a playback echo
/// probe exists; without one, echo cancellation is left out (webrtcdsp
/// refuses to start without its probe). Elements that are not installed
/// are left out too, with a warning.
pub(crate) fn chain(
    processing: &VoiceProcessing,
    probe: bool,
    available: &dyn Fn(&str) -> bool,
) -> String {
    // Built with WebRTC's processing called directly, Kubecord does all of
    // it itself (`apm`).
    if cfg!(feature = "webrtc-apm") {
        return String::new();
    }
    let echo = processing.echo_cancellation && probe;
    let level = processing.webrtc_level();
    let noise = level.is_some();
    if !(echo || noise || processing.auto_gain) {
        return String::new();
    }
    if !available("webrtcdsp") {
        tracing::warn!("webrtcdsp is not installed; microphone processing is off");
        return String::new();
    }
    let level = match level {
        Some(WebRtcLevel::Low) => "low",
        Some(WebRtcLevel::High) => "high",
        Some(WebRtcLevel::VeryHigh) => "very-high",
        Some(WebRtcLevel::Moderate) | None => "moderate",
    };
    format!(
        " ! webrtcdsp name=dsp probe={ECHO_PROBE} echo-cancel={echo} \
         noise-suppression={noise} noise-suppression-level={level} gain-control={} \
         high-pass-filter=true \
         ! audioconvert ! {CAPTURE_CAPS}",
        processing.auto_gain
    )
}

pub(crate) fn element_available(name: &str) -> bool {
    gst::ElementFactory::find(name).is_some()
}

pub(crate) fn probe_running() -> bool {
    ECHO_PROBES.load(Ordering::Relaxed) > 0
}

// -- meter ----------------------------------------------------------------

static METER_LEVEL: AtomicU32 = AtomicU32::new(0);
static METER_OPEN: AtomicBool = AtomicBool::new(false);
static METER_THRESHOLD: AtomicU32 = AtomicU32::new(0);
/// Milliseconds since [`METER_EPOCH`] of the last report, plus one (0:
/// never).
static METER_AT: AtomicU64 = AtomicU64::new(0);
static METER_EPOCH: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// The microphone's latest level, for the settings meter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputLevel {
    pub level_db: f32,
    /// Whether that frame was sent (or, in the mic test, played).
    pub open: bool,
    /// The level the gate needs right now.
    pub threshold_db: f32,
}

pub(crate) fn report_level(level_db: f32, open: bool, threshold_db: f32) {
    METER_LEVEL.store(level_db.to_bits(), Ordering::Relaxed);
    METER_OPEN.store(open, Ordering::Relaxed);
    METER_THRESHOLD.store(threshold_db.to_bits(), Ordering::Relaxed);
    METER_AT.store(
        METER_EPOCH.elapsed().as_millis() as u64 + 1,
        Ordering::Relaxed,
    );
}

/// The microphone's level if a call or the mic test reported one in the
/// last half second.
pub fn input_level() -> Option<InputLevel> {
    let at = METER_AT.load(Ordering::Relaxed);
    if at == 0 || (METER_EPOCH.elapsed().as_millis() as u64 + 1).saturating_sub(at) > 500 {
        return None;
    }
    Some(InputLevel {
        level_db: f32::from_bits(METER_LEVEL.load(Ordering::Relaxed)),
        open: METER_OPEN.load(Ordering::Relaxed),
        threshold_db: f32::from_bits(METER_THRESHOLD.load(Ordering::Relaxed)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The level of three seconds of steady white noise after `chain`, in
    /// dBFS, over its last second (suppressors take a moment to learn).
    #[cfg(not(feature = "webrtc-apm"))]
    fn noise_after(chain: &str) -> f32 {
        use gstreamer::prelude::*;
        gst::init().unwrap();
        let line = format!(
            "audiotestsrc wave=white-noise volume=0.03 num-buffers=300 samplesperbuffer=480 \
             ! audioconvert ! audioresample ! {CAPTURE_CAPS}{chain} \
             ! appsink name=sink sync=false"
        );
        let pipeline = gst::parse::launch(&line).unwrap().downcast::<gst::Pipeline>().unwrap();
        let sink = pipeline
            .by_name("sink")
            .unwrap()
            .downcast::<gstreamer_app::AppSink>()
            .unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let mut samples: Vec<i16> = Vec::new();
        while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(120)) {
            let buffer = sample.buffer().unwrap();
            let map = buffer.map_readable().unwrap();
            samples.extend(map.as_slice().as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
        }
        pipeline.set_state(gst::State::Null).unwrap();
        let last_second = 48_000 * 2;
        level_db(&samples[samples.len().saturating_sub(last_second)..])
    }

    /// The peak level after `chain` of each of 13 mouse clicks (bursts of
    /// noise a few ms long) in a quiet room, the quietest first.
    fn clicks_after(chain: &str, strong: bool) -> Vec<f32> {
        use gstreamer::prelude::*;
        gst::init().unwrap();
        let line = format!(
            "appsrc name=source format=time caps=\"audio/x-raw,format=S16LE,rate=48000,channels=1,layout=interleaved\" \
             ! audioconvert ! audioresample ! {CAPTURE_CAPS}{chain} ! appsink name=sink sync=false"
        );
        let pipeline = gst::parse::launch(&line).unwrap().downcast::<gst::Pipeline>().unwrap();
        let source = pipeline.by_name("source").unwrap().downcast::<gstreamer_app::AppSrc>().unwrap();
        let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let mut seed = 1u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as f32 / 32_768.0 - 1.0
        };
        // 6 s; from 2 s on, a click each 0.3 s.
        for frame in 0..600u64 {
            let bytes: Vec<u8> = (0..480)
                .flat_map(|at| {
                    let click = if frame >= 200 && frame % 30 == 0 { 0.3 * (-(at as f32) / 100.0).exp() } else { 0.0 };
                    ((noise() * (0.002 + click) * 32_767.0) as i16).to_le_bytes()
                })
                .collect();
            let mut buffer = gst::Buffer::from_slice(bytes);
            buffer.get_mut().unwrap().set_pts(gst::ClockTime::from_mseconds(frame * 10));
            buffer.get_mut().unwrap().set_duration(gst::ClockTime::from_mseconds(10));
            source.push_buffer(buffer).unwrap();
        }
        source.end_of_stream().unwrap();
        let mut samples: Vec<i16> = Vec::new();
        while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(120)) {
            let map = sample.buffer().unwrap().map_readable().unwrap();
            samples.extend(map.as_slice().as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
        }
        pipeline.set_state(gst::State::Null).unwrap();
        assert!(samples.len() > 48_000 * 2 * 5, "only {} samples came out", samples.len());
        if strong {
            #[cfg(feature = "webrtc-apm")]
            crate::apm::process_all(
                &VoiceProcessing { noise_suppression: NoiseSuppression::RnNoise, ..VoiceProcessing::default() },
                &mut samples,
            );
            kc_audio::denoise::RnNoise::new().process(&mut samples, 0.0);
        }
        // Two channels; each click with what follows it until the next.
        let mut peaks: Vec<f32> = samples[48_000 * 2 * 2..]
            .chunks(14_400 * 2)
            .take(13)
            .map(|click| click.iter().map(|sample| sample.unsigned_abs()).max().unwrap_or(0))
            .map(|peak| (20.0 * (f32::from(peak) / 32_768.0).max(1e-5).log10()).max(FLOOR_DB))
            .collect();
        peaks.sort_by(f32::total_cmp);
        peaks
    }

    /// Mouse clicks between words: Strong let some through nearly as loud
    /// as they came, louder than Standard did.
    #[test]
    fn strong_suppression_silences_clicks() {
        gst::init().unwrap();
        // The library called directly comes in `clicks_after`: never both.
        let line = if cfg!(feature = "webrtc-apm") {
            String::new()
        } else {
            format!(
                " ! webrtcdsp echo-cancel=false noise-suppression=true noise-suppression-level=high \
                 gain-control=false high-pass-filter=true ! audioconvert ! {CAPTURE_CAPS}"
            )
        };
        let (plain, after) = (clicks_after("", false), clicks_after(&line, true));
        println!("clicks: {plain:.0?} dB -> {after:.0?} dB");
        assert!(plain[0] > -20.0, "the clicks are there: {plain:?}");
        // One may slip through, but quieter.
        let silenced = after.iter().filter(|peak| **peak < -60.0).count();
        assert!(silenced + 2 >= after.len(), "only {silenced} silenced: {after:?} ({line})");
        assert!(after.iter().all(|peak| *peak < -18.0), "too loud: {after:?} ({line})");
    }

    /// Measures what each suppression does to steady noise. Run by hand
    /// (`cargo test -p kc-media noise_is_suppressed -- --ignored --nocapture`).
    #[test]
    #[cfg(not(feature = "webrtc-apm"))]
    #[ignore = "measures the GStreamer plugins; run by hand"]
    fn noise_is_suppressed() {
        let installed = |name: &str| element_available(name);
        let plain = noise_after("");
        for strength in [NoiseSuppression::WebRtc, NoiseSuppression::RnNoise] {
            let processing = VoiceProcessing { noise_suppression: strength, ..VoiceProcessing::default() };
            let line = chain(&processing, false, &installed);
            let after = noise_after(&line);
            println!("{strength:?}: {plain:.1} dB -> {after:.1} dB ({line})");
            assert!(after < plain - 6.0, "{strength:?} took {plain:.1} dB only to {after:.1} dB");
        }
    }

    /// The far end's sound played through the probe, heard again by the
    /// "microphone" 40 ms later and quieter (the speakers), with or without
    /// echo cancellation: its level over the last second.
    ///
    /// As of GStreamer 1.26.11 this measures no cancellation at all (also
    /// with delay-agnostic, extended-filter, mono, or the echo as loud as
    /// the original); see agents/NOTES.md.
    #[cfg(not(feature = "webrtc-apm"))]
    fn echo_after(cancel: bool) -> f32 {
        use gstreamer::prelude::*;
        gst::init().unwrap();
        let line = format!(
            "audiotestsrc is-live=true wave=pink-noise volume=0.2 num-buffers=400 samplesperbuffer=480 \
             ! audioconvert ! audioresample ! {CAPTURE_CAPS} ! tee name=t \
             t. ! queue ! webrtcechoprobe name={ECHO_PROBE} ! fakesink sync=true \
             t. ! queue min-threshold-time=40000000 max-size-time=0 max-size-buffers=0 max-size-bytes=0 \
                ! volume volume=0.3 ! identity ts-offset=40000000 \
                ! webrtcdsp probe={ECHO_PROBE} echo-cancel={cancel} noise-suppression=false \
                  gain-control=false high-pass-filter=true \
                ! audioconvert ! {CAPTURE_CAPS} ! appsink name=sink sync=false",
        );
        let pipeline = gst::parse::launch(&line).unwrap().downcast::<gst::Pipeline>().unwrap();
        let sink = pipeline
            .by_name("sink")
            .unwrap()
            .downcast::<gstreamer_app::AppSink>()
            .unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let mut samples: Vec<i16> = Vec::new();
        while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(120)) {
            let buffer = sample.buffer().unwrap();
            let map = buffer.map_readable().unwrap();
            samples.extend(map.as_slice().as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
        }
        pipeline.set_state(gst::State::Null).unwrap();
        level_db(&samples[samples.len().saturating_sub(48_000 * 2)..])
    }

    /// Measures echo cancellation on a simulated echo. Run by hand
    /// (`cargo test -p kc-media echo_is_cancelled -- --ignored --nocapture`).
    #[test]
    #[cfg(not(feature = "webrtc-apm"))]
    #[ignore = "measures the GStreamer plugins in real time; run by hand"]
    fn echo_is_cancelled() {
        let heard = echo_after(false);
        let cancelled = echo_after(true);
        println!("echo: {heard:.1} dB -> {cancelled:.1} dB");
        assert!(cancelled < heard - 10.0, "echo only went from {heard:.1} to {cancelled:.1} dB");
    }

    #[test]
    #[cfg(feature = "webrtc-apm")]
    fn with_direct_processing_gstreamer_has_none_of_it() {
        for noise_suppression in [NoiseSuppression::WebRtc, NoiseSuppression::RnNoise] {
            let processing = VoiceProcessing { noise_suppression, echo_cancellation: true, auto_gain: true, ..VoiceProcessing::default() };
            assert_eq!(chain(&processing, true, &|_: &str| true), "", "{processing:?}");
        }
        assert!(!echo_probe_available(), "the probe's library must not be loaded beside ours");
    }

    #[test]
    #[cfg(not(feature = "webrtc-apm"))]
    fn chain_holds_only_what_is_asked_for_and_installed() {
        let everything = |_: &str| true;
        let off = VoiceProcessing::default();
        assert_eq!(chain(&off, true, &everything), "");

        let standard = VoiceProcessing {
            noise_suppression: NoiseSuppression::WebRtc,
            ..off
        };
        let line = chain(&standard, true, &everything);
        assert!(line.contains("webrtcdsp"));
        assert!(line.contains("noise-suppression=true"));
        assert!(line.contains("echo-cancel=false"));

        // Echo cancellation needs a playback probe to listen to.
        let echo = VoiceProcessing {
            echo_cancellation: true,
            ..off
        };
        assert!(chain(&echo, true, &everything).contains("echo-cancel=true"));
        assert_eq!(chain(&echo, false, &everything), "");

        let strong = VoiceProcessing {
            noise_suppression: NoiseSuppression::RnNoise,
            auto_gain: true,
            ..off
        };
        let line = chain(&strong, false, &everything);
        assert!(line.contains("gain-control=true"));
        assert!(line.contains("noise-suppression=true") && line.contains("level=high"));

        // Missing plugins are left out rather than failing the capture.
        assert_eq!(chain(&strong, false, &|_: &str| false), "");
    }

    #[test]
    fn only_chain_changes_rebuild_the_capture() {
        let saved = current();
        let before = generation();
        set(VoiceProcessing {
            threshold_db: -30.0,
            auto_sensitivity: false,
            ..current()
        });
        assert_eq!(generation(), before);
        set(VoiceProcessing {
            auto_gain: !current().auto_gain,
            ..current()
        });
        assert!(generation() > before);
        set(saved);
    }
}
