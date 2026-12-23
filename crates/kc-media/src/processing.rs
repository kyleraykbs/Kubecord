//! What happens to the microphone before it is sent: noise suppression,
//! echo cancellation and automatic gain (GStreamer's `webrtcdsp` and
//! `audiornnoise`), and the input sensitivity gate that decides which
//! frames are sent at all.
//!
//! Like the devices, the settings are process-global: the UI sets them and
//! the microphone capture follows them while it runs. A change to the
//! processing chain rebuilds the capture pipeline within a frame or two; a
//! change to the sensitivity applies to the next frame.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use gstreamer as gst;
use parking_lot::RwLock;

/// How strongly background noise is removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoiseSuppression {
    #[default]
    Off,
    /// WebRTC's suppressor (`webrtcdsp`): light, keeps the voice natural.
    Standard,
    /// WebRTC's suppressor at its strongest useful level, then RNNoise
    /// (`audiornnoise`), a small neural network, which also silences what
    /// it does not take for speech: keyboard and mouse clicks included.
    Strong,
}

/// The microphone settings that are not the device or the volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceProcessing {
    pub noise_suppression: NoiseSuppression,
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
/// The quietest level reported; digital silence reads as this.
pub const FLOOR_DB: f32 = -100.0;

impl VoiceProcessing {
    /// Whether two settings need different capture pipelines.
    fn same_chain(&self, other: &Self) -> bool {
        self.noise_suppression == other.noise_suppression
            && self.echo_cancellation == other.echo_cancellation
            && self.auto_gain == other.auto_gain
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

/// Whether the echo probe element can be made (gst-plugins-bad's webrtc
/// DSP plugin is installed).
pub(crate) fn echo_probe_available() -> bool {
    crate::init().is_ok() && gst::ElementFactory::find("webrtcechoprobe").is_some()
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
    let mut chain = String::new();
    let echo = processing.echo_cancellation && probe;
    // Strong suppression is RNNoise; where it is not installed (the Flatpak
    // runtime has no audiornnoise) WebRTC's own suppression stands in, rather
    // than none at all.
    let rnnoise = processing.noise_suppression == NoiseSuppression::Strong && available("audiornnoise");
    let webrtc_noise = processing.noise_suppression != NoiseSuppression::Off;
    // RNNoise alone lets some clicks through louder than Standard does.
    let level = if processing.noise_suppression == NoiseSuppression::Strong { "high" } else { "moderate" };
    // Built with WebRTC's processing called directly, Kubecord does echo,
    // the standard suppression and gain itself (`apm`): only RNNoise stays.
    let direct = cfg!(feature = "webrtc-apm");
    if direct {
        if rnnoise && available("webrtcdsp") {
            // Before RNNoise, so not left to `apm`, which comes after it.
            chain.push_str(&format!(
                " ! webrtcdsp echo-cancel=false noise-suppression=true noise-suppression-level={level} \
                 gain-control=false high-pass-filter=true ! audioconvert ! {CAPTURE_CAPS}"
            ));
        }
    } else if (echo || webrtc_noise || processing.auto_gain) && available("webrtcdsp") {
        chain.push_str(&format!(
            " ! webrtcdsp name=dsp probe={ECHO_PROBE} echo-cancel={echo} \
             noise-suppression={webrtc_noise} noise-suppression-level={level} gain-control={} \
             high-pass-filter=true \
             ! audioconvert ! {CAPTURE_CAPS}",
            processing.auto_gain
        ));
    } else if echo || webrtc_noise || processing.auto_gain {
        tracing::warn!("webrtcdsp is not installed; microphone processing is off");
    }
    if rnnoise {
        chain.push_str(&format!(
            " ! audioconvert ! audiornnoise voice-activity-threshold={SPEECH} ! audioconvert ! {CAPTURE_CAPS}"
        ));
    } else if processing.noise_suppression == NoiseSuppression::Strong {
        tracing::warn!("audiornnoise is not installed; using WebRTC noise suppression instead");
    }
    chain
}

/// How sure RNNoise must be that a frame is speech for Strong to let it
/// through. Measured with four voices: 116 of 117 clicks silenced, 1-5 % of
/// the speech frames lost, the most with a very quiet voice.
const SPEECH: f32 = 0.5;

pub(crate) fn element_available(name: &str) -> bool {
    gst::ElementFactory::find(name).is_some()
}

pub(crate) fn probe_running() -> bool {
    ECHO_PROBES.load(Ordering::Relaxed) > 0
}

// -- level and gate -------------------------------------------------------

/// The RMS level of interleaved samples in dBFS, at least [`FLOOR_DB`].
pub fn level_db(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return FLOOR_DB;
    }
    let energy: f64 = samples
        .iter()
        .map(|sample| f64::from(*sample) * f64::from(*sample))
        .sum();
    let rms = (energy / samples.len() as f64).sqrt() / 32_768.0;
    if rms <= 0.0 {
        return FLOOR_DB;
    }
    ((20.0 * rms.log10()) as f32).max(FLOOR_DB)
}

/// What decides whether the microphone is sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sensitivity {
    /// Above the room's own noise, as kubecord measures it.
    Automatic,
    /// At or above this level (dBFS).
    Manual(f32),
}

/// How long the gate stays open after the last loud frame, in 20 ms
/// frames: 400 ms, so the ends of words and short pauses are not cut.
pub const HOLD_FRAMES: u32 = 20;
/// In automatic mode, how far above the room's noise speech must be.
const AUTO_MARGIN_DB: f32 = 12.0;
/// In automatic mode, nothing quieter than this counts as speech.
const AUTO_MIN_DB: f32 = -60.0;
/// The measured noise level rises this much per quiet frame (1.5 dB a
/// second), so a louder room is learned slowly and speech is not mistaken
/// for it.
const NOISE_RISE_DB: f32 = 0.03;

/// What to do with one microphone frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateAction {
    /// Send it.
    Send,
    /// Hold it back; nothing was being sent.
    Skip,
    /// Hold it back, and end the speech that was being sent.
    EndSpeech,
}

/// The input sensitivity gate. It opens on the first frame loud enough
/// and closes [`HOLD_FRAMES`] after the last one.
#[derive(Clone, Debug)]
pub struct VoiceGate {
    open: bool,
    hold: u32,
    /// The room's noise level (automatic mode).
    noise_db: f32,
}

impl Default for VoiceGate {
    /// Starts open, as a call starts with speaking announced: the first
    /// quiet stretch then ends it properly.
    fn default() -> Self {
        Self {
            open: true,
            hold: HOLD_FRAMES,
            noise_db: AUTO_MIN_DB - AUTO_MARGIN_DB,
        }
    }
}

impl VoiceGate {
    /// Whether frames are being sent.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The level automatic mode currently needs, in dBFS.
    pub fn automatic_threshold(&self) -> f32 {
        (self.noise_db + AUTO_MARGIN_DB).max(AUTO_MIN_DB)
    }

    /// Whether a frame at `level` counts as speech.
    fn loud(&mut self, level: f32, sensitivity: Sensitivity) -> bool {
        match sensitivity {
            Sensitivity::Manual(threshold) => level >= threshold,
            Sensitivity::Automatic => {
                let loud = level >= self.automatic_threshold();
                // The room is the quietest it has been lately: drop to a
                // quieter level at once, rise slowly. Speech has pauses at
                // the room's level, so it cannot pull this up for long.
                if level < self.noise_db {
                    self.noise_db = level.max(FLOOR_DB);
                } else {
                    self.noise_db = (self.noise_db + NOISE_RISE_DB).min(level);
                }
                loud
            }
        }
    }

    /// Feeds one frame's level; `enabled` is false while muted.
    pub fn feed(&mut self, level: f32, sensitivity: Sensitivity, enabled: bool) -> GateAction {
        let loud = self.loud(level, sensitivity);
        if !enabled {
            self.hold = 0;
            return self.close();
        }
        if loud {
            self.open = true;
            self.hold = HOLD_FRAMES;
            return GateAction::Send;
        }
        if self.open && self.hold > 0 {
            self.hold -= 1;
            return GateAction::Send;
        }
        self.close()
    }

    fn close(&mut self) -> GateAction {
        if std::mem::replace(&mut self.open, false) {
            GateAction::EndSpeech
        } else {
            GateAction::Skip
        }
    }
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

/// The gate's threshold to show for `sensitivity`.
pub(crate) fn shown_threshold(gate: &VoiceGate, sensitivity: Sensitivity) -> f32 {
    match sensitivity {
        Sensitivity::Manual(threshold) => threshold,
        Sensitivity::Automatic => gate.automatic_threshold(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amplitude: i16) -> Vec<i16> {
        (0..1920)
            .map(|index| {
                if index % 2 == 0 {
                    amplitude
                } else {
                    -amplitude
                }
            })
            .collect()
    }

    #[test]
    fn levels_are_rms_in_dbfs() {
        assert_eq!(level_db(&[0; 1920]), FLOOR_DB);
        assert!((level_db(&tone(32_767)) - 0.0).abs() < 0.01);
        assert!((level_db(&tone(3277)) + 20.0).abs() < 0.05);
        assert!((level_db(&tone(328)) + 40.0).abs() < 0.1);
    }

    #[test]
    fn manual_gate_opens_at_once_and_holds_through_word_endings() {
        let mut gate = VoiceGate::default();
        let manual = Sensitivity::Manual(-40.0);
        // It starts open and closes after the hold.
        for _ in 0..HOLD_FRAMES {
            assert_eq!(gate.feed(-70.0, manual, true), GateAction::Send);
        }
        assert_eq!(gate.feed(-70.0, manual, true), GateAction::EndSpeech);
        assert_eq!(gate.feed(-70.0, manual, true), GateAction::Skip);
        // Speech opens it on its first frame.
        assert_eq!(gate.feed(-30.0, manual, true), GateAction::Send);
        assert!(gate.is_open());
        // A pause shorter than the hold keeps it open.
        for _ in 0..HOLD_FRAMES - 1 {
            assert_eq!(gate.feed(-55.0, manual, true), GateAction::Send);
        }
        assert_eq!(gate.feed(-35.0, manual, true), GateAction::Send);
        for _ in 0..HOLD_FRAMES {
            assert_eq!(gate.feed(-55.0, manual, true), GateAction::Send);
        }
        assert_eq!(gate.feed(-55.0, manual, true), GateAction::EndSpeech);
        // Exactly at the threshold counts as speech.
        assert_eq!(gate.feed(-40.0, manual, true), GateAction::Send);
    }

    #[test]
    fn muting_ends_speech_at_once() {
        let mut gate = VoiceGate::default();
        let manual = Sensitivity::Manual(-40.0);
        assert_eq!(gate.feed(-20.0, manual, true), GateAction::Send);
        assert_eq!(gate.feed(-20.0, manual, false), GateAction::EndSpeech);
        assert_eq!(gate.feed(-20.0, manual, false), GateAction::Skip);
        // Unmuted while talking: sent again straight away.
        assert_eq!(gate.feed(-20.0, manual, true), GateAction::Send);
    }

    #[test]
    fn automatic_gate_learns_the_room() {
        let mut gate = VoiceGate::default();
        let auto = Sensitivity::Automatic;
        // A noisy room at -45 dB: after a while the noise alone is not
        // sent.
        let mut last = GateAction::Send;
        for _ in 0..2000 {
            last = gate.feed(-45.0, auto, true);
        }
        assert_eq!(last, GateAction::Skip);
        assert!((gate.automatic_threshold() - (-33.0)).abs() < 0.5);
        // Speech well above it is sent.
        assert_eq!(gate.feed(-20.0, auto, true), GateAction::Send);
        // A quieter room is learned at once.
        for _ in 0..HOLD_FRAMES + 1 {
            gate.feed(-80.0, auto, true);
        }
        assert_eq!(gate.automatic_threshold(), AUTO_MIN_DB);
        // Low-level hiss under the minimum never opens it.
        assert_eq!(gate.feed(-65.0, auto, true), GateAction::Skip);
        // Ten seconds of unbroken speech raise the estimate a little, and
        // the next pause puts it back.
        for _ in 0..500 {
            assert_eq!(gate.feed(-20.0, auto, true), GateAction::Send);
        }
        assert!(gate.automatic_threshold() < -50.0);
        gate.feed(-80.0, auto, true);
        assert_eq!(gate.automatic_threshold(), AUTO_MIN_DB);
    }

    /// The level of three seconds of steady white noise after `chain`, in
    /// dBFS, over its last second (suppressors take a moment to learn).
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
        while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(5)) {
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
    fn clicks_after(chain: &str) -> Vec<f32> {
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
        while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(5)) {
            let map = sample.buffer().unwrap().map_readable().unwrap();
            samples.extend(map.as_slice().as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
        }
        pipeline.set_state(gst::State::Null).unwrap();
        assert!(samples.len() > 48_000 * 2 * 5, "only {} samples came out", samples.len());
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
        let strong = VoiceProcessing { noise_suppression: NoiseSuppression::Strong, ..VoiceProcessing::default() };
        let line = chain(&strong, false, &element_available);
        let (plain, after) = (clicks_after(""), clicks_after(&line));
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
    #[ignore = "measures the GStreamer plugins; run by hand"]
    fn noise_is_suppressed() {
        let installed = |name: &str| element_available(name);
        let plain = noise_after("");
        for strength in [NoiseSuppression::Standard, NoiseSuppression::Strong] {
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
        while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(5)) {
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
    #[ignore = "measures the GStreamer plugins in real time; run by hand"]
    fn echo_is_cancelled() {
        let heard = echo_after(false);
        let cancelled = echo_after(true);
        println!("echo: {heard:.1} dB -> {cancelled:.1} dB");
        assert!(cancelled < heard - 10.0, "echo only went from {heard:.1} to {cancelled:.1} dB");
    }

    #[test]
    #[cfg(feature = "webrtc-apm")]
    fn with_direct_processing_only_strong_suppression_stays_in_gstreamer() {
        let everything = |_: &str| true;
        for processing in [
            VoiceProcessing { echo_cancellation: true, ..VoiceProcessing::default() },
            VoiceProcessing { noise_suppression: NoiseSuppression::Standard, ..VoiceProcessing::default() },
            VoiceProcessing { auto_gain: true, ..VoiceProcessing::default() },
        ] {
            assert_eq!(chain(&processing, true, &everything), "", "{processing:?}");
        }
        let strong = VoiceProcessing {
            noise_suppression: NoiseSuppression::Strong,
            ..VoiceProcessing::default()
        };
        let line = chain(&strong, true, &everything);
        let (first, then) = (line.find("webrtcdsp"), line.find("audiornnoise"));
        assert!(first.is_some() && first < then, "{line}");
        // The probe belongs to echo cancellation, done elsewhere.
        assert!(!line.contains("probe=") && line.contains("echo-cancel=false"), "{line}");
    }

    #[test]
    #[cfg(not(feature = "webrtc-apm"))]
    fn chain_holds_only_what_is_asked_for_and_installed() {
        let everything = |_: &str| true;
        let off = VoiceProcessing::default();
        assert_eq!(chain(&off, true, &everything), "");

        let standard = VoiceProcessing {
            noise_suppression: NoiseSuppression::Standard,
            ..off
        };
        let line = chain(&standard, true, &everything);
        assert!(line.contains("webrtcdsp"));
        assert!(line.contains("noise-suppression=true"));
        assert!(line.contains("echo-cancel=false"));
        assert!(!line.contains("audiornnoise"));

        // Echo cancellation needs a playback probe to listen to.
        let echo = VoiceProcessing {
            echo_cancellation: true,
            ..off
        };
        assert!(chain(&echo, true, &everything).contains("echo-cancel=true"));
        assert_eq!(chain(&echo, false, &everything), "");

        let strong = VoiceProcessing {
            noise_suppression: NoiseSuppression::Strong,
            auto_gain: true,
            ..off
        };
        let line = chain(&strong, false, &everything);
        assert!(line.contains("audiornnoise"));
        assert!(line.contains("gain-control=true"));
        assert!(line.contains("noise-suppression=true") && line.contains("level=high"));

        // Missing plugins are left out rather than failing the capture.
        assert_eq!(chain(&strong, false, &|_: &str| false), "");
    }

    #[test]
    #[cfg(not(feature = "webrtc-apm"))]
    fn strong_suppression_falls_back_to_webrtc_without_rnnoise() {
        let strong = VoiceProcessing {
            noise_suppression: NoiseSuppression::Strong,
            ..VoiceProcessing::default()
        };
        let line = chain(&strong, false, &|name: &str| name != "audiornnoise");
        assert!(line.contains("noise-suppression=true"));
        assert!(!line.contains("audiornnoise"));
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
