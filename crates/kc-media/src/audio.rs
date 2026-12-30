//! Voice audio: mic capture and Opus encode. Receiving is in [`crate::receive`].

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer_app::prelude::*;
use opus2::{Application, Channels, Decoder, Encoder};
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tracing::debug;

use crate::delay::DelayedSender;
use crate::error::{Error, Result};
use crate::processing::{CAPTURE_CAPS, GateAction, VoiceGate};
use crate::receive::{ReceiveStats, RemoteAudio};
use crate::share_audio::AudioShare;
#[cfg(target_os = "linux")]
use crate::share_audio::{Linker, VirtualOutput};
#[cfg(not(target_os = "linux"))]
pub use crate::share_audio::SharedSound;

use kc_voice::VoiceHandle;

const SAMPLE_RATE: u32 = 48_000;
const FRAME_SAMPLES: usize = 960; // 20 ms per channel
const FRAME_INTERLEAVED: usize = FRAME_SAMPLES * 2;
const MAX_OPUS_FRAME: usize = 5760;

/// Builds a capture pipeline's launch line; `true` asks for the
/// microphone processing, `false` for the plain microphone.
type LineBuilder = Box<dyn Fn(bool) -> String + Send>;

/// Captures the default input device as 48 kHz stereo S16, in 20 ms frames.
pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Whether the microphone processing is running (false while it is
    /// off, failed, or this is not a microphone).
    processed: Arc<AtomicBool>,
}

/// The microphone's launch line: the chosen device, then the processing
/// (see [`crate::processing`]) unless `processed` is false.
fn microphone_line(processed: bool) -> String {
    // The chosen microphone, or the system default.
    let source = crate::elements::microphone(crate::devices::input_device().as_deref());
    let chain = if processed {
        crate::processing::chain(
            &crate::processing::current(),
            crate::processing::probe_running(),
            &crate::processing::element_available,
        )
    } else {
        String::new()
    };
    // Which suppression really runs: what is installed decides too.
    tracing::info!(
        source = source.split_whitespace().next().unwrap_or_default(),
        chosen = ?crate::processing::current().noise_suppression,
        webrtcdsp = chain.contains("webrtcdsp"),
        "microphone"
    );
    format!(
        "{source} ! audioconvert ! audioresample ! {CAPTURE_CAPS}{chain} \
         ! appsink name=sink sync=false max-buffers=8 drop=true"
    )
}

impl Capture {
    /// Starts the microphone. It follows the processing settings and the
    /// chosen device while it runs, rebuilding its pipeline when they
    /// change.
    pub fn start(mut on_frame: impl FnMut(Vec<i16>) + Send + 'static) -> Result<Self> {
        let mut denoise = crate::denoise::Denoise::default();
        Self::start_rebuilding(Box::new(microphone_line), move |mut frame: Vec<i16>| {
            if mono() {
                to_middle(&mut frame);
            }
            // Echo, noise and gain, when Kubecord does them itself.
            #[cfg(feature = "webrtc-apm")]
            crate::apm::capture(&mut frame);
            // What Strong adds, after the echo is gone.
            denoise.capture(&mut frame);
            on_frame(frame)
        })
    }

    /// Starts the pipeline `line` makes, and makes it again whenever
    /// [`crate::processing::generation`] changes. If the processed
    /// pipeline cannot start or fails, it falls back to the plain one until
    /// the settings change again.
    fn start_rebuilding(
        line: LineBuilder,
        on_frame: impl FnMut(Vec<i16>) + Send + 'static,
    ) -> Result<Self> {
        let generation = crate::processing::generation();
        let (pipeline, processed) = match launch(&line(true), |_| {}) {
            Ok(pipeline) => (pipeline, true),
            Err(error) => {
                tracing::warn!(%error, "microphone processing could not start; capturing without it");
                (launch(&line(false), |_| {})?, false)
            }
        };
        let shown = Arc::new(AtomicBool::new(processed));
        Ok(Self::run(
            pipeline,
            Some(Rebuild {
                line,
                generation,
                processed,
                shown: shown.clone(),
                retry_at: None,
                retries: 0,
            }),
            shown,
            on_frame,
        ))
    }

    /// Whether the processed pipeline is the one running.
    pub fn is_processed(&self) -> bool {
        self.processed.load(Ordering::Relaxed)
    }

    /// Captures the default output's monitor, for Go Live system audio. The
    /// ScreenCast portal does not carry audio; this is the Linux equivalent of
    /// sharing desktop audio. It intentionally uses the PulseAudio/PipeWire
    /// monitor device rather than the default input.
    pub fn start_monitor(on_frame: impl FnMut(Vec<i16>) + Send + 'static) -> Result<Self> {
        let source = if cfg!(windows) {
            "wasapi2src loopback=true".to_owned()
        } else {
            let device = std::env::var("KUBECORD_MONITOR_DEVICE").unwrap_or_else(|_| "@DEFAULT_MONITOR@".into());
            format!("pulsesrc device=\"{device}\"")
        };
        let pipeline = format!(
            "{source} ! audioconvert ! audioresample \
             ! audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved \
             ! appsink name=sink sync=false max-buffers=8 drop=true"
        );
        Self::start_with_source(&pipeline, on_frame)
    }

    /// Captures what is played into the output named `node_name` (its
    /// monitor), such as kubecord's own [`VirtualOutput`].
    pub fn start_monitor_of(
        node_name: &str,
        on_frame: impl FnMut(Vec<i16>) + Send + 'static,
    ) -> Result<Self> {
        let pipeline = format!(
            "pulsesrc device=\"{node_name}.monitor\" client-name=kubecord \
             ! audioconvert ! audioresample \
             ! audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved \
             ! appsink name=sink sync=false max-buffers=8 drop=true"
        );
        Self::start_with_source(&pipeline, on_frame)
    }

    pub(crate) fn start_with_source(
        source: &str,
        on_frame: impl FnMut(Vec<i16>) + Send + 'static,
    ) -> Result<Self> {
        Self::start_configured(source, on_frame, |_| {})
    }

    /// Starts `source`, letting `configure` set what a launch line cannot
    /// before it plays.
    pub(crate) fn start_configured(
        source: &str,
        on_frame: impl FnMut(Vec<i16>) + Send + 'static,
        configure: impl FnOnce(&gst::Pipeline),
    ) -> Result<Self> {
        let pipeline = launch(source, configure)?;
        Ok(Self::run(
            pipeline,
            None,
            Arc::new(AtomicBool::new(false)),
            on_frame,
        ))
    }

    fn run(
        running: Running,
        mut rebuild: Option<Rebuild>,
        processed: Arc<AtomicBool>,
        mut on_frame: impl FnMut(Vec<i16>) + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut running = running;
            let mut pending: Vec<i16> = Vec::with_capacity(FRAME_INTERLEAVED * 2);
            while !thread_stop.load(Ordering::Relaxed) {
                if let Some(rebuild) = &mut rebuild
                    && let Some(replacement) = rebuild.check(&running)
                {
                    running = replacement;
                    pending.clear();
                }
                let asked = Instant::now();
                let Some(sample) = running
                    .appsink
                    .try_pull_sample(gst::ClockTime::from_mseconds(20))
                else {
                    // One that has ended answers at once: without a pause
                    // this would go round as fast as the processor can.
                    std::thread::sleep(Duration::from_millis(20).saturating_sub(asked.elapsed()));
                    continue;
                };
                if let Some(rebuild) = &mut rebuild
                    && !running.stand_in
                {
                    rebuild.works();
                }
                let Some(buffer) = sample.buffer() else {
                    continue;
                };
                let Ok(map) = buffer.map_readable() else {
                    continue;
                };
                let bytes = map.as_slice();
                for chunk in bytes.as_chunks::<2>().0 {
                    pending.push(i16::from_le_bytes([chunk[0], chunk[1]]));
                }
                while pending.len() >= FRAME_INTERLEAVED {
                    let frame: Vec<i16> = pending.drain(..FRAME_INTERLEAVED).collect();
                    on_frame(frame);
                }
            }
            let _ = running.pipeline.set_state(gst::State::Null);
        });
        Self {
            stop,
            thread: Some(thread),
            processed,
        }
    }
}

/// A playing capture pipeline and its sink.
struct Running {
    /// Keeps a microphone on a device that is there.
    #[cfg(windows)]
    _watch: Option<crate::windows::endpoints::Watch>,
    pipeline: gst::Pipeline,
    appsink: gstreamer_app::AppSink,
    /// See [`stands_in`].
    stand_in: bool,
}

impl Running {
    /// Why it will give no more sound, if it has stopped: the device was
    /// taken out, or the sound server went away or was restarted.
    fn failure(&self) -> Option<String> {
        if let Some(message) = self
            .pipeline
            .bus()
            .and_then(|bus| bus.pop_filtered(&[gst::MessageType::Error]))
            && let gst::MessageView::Error(error) = message.view()
        {
            return Some(format!("{} ({:?})", error.error(), error.debug()));
        }
        if self.appsink.is_eos() {
            return Some("the sound ended".to_owned());
        }
        self.stand_in.then(|| "there is no microphone".to_owned())
    }
}

/// Whether `pipeline` records nothing real: without a sound server,
/// `autoaudiosrc` puts a silent test tone in the microphone's place and says
/// nothing of it.
fn stands_in(pipeline: &gst::Pipeline) -> bool {
    pipeline.iterate_recurse().into_iter().flatten().any(|element| {
        element.factory().is_some_and(|factory| factory.name() == "audiotestsrc")
            && element
                .parent()
                .and_then(|parent| parent.downcast::<gst::Element>().ok())
                .and_then(|parent| parent.factory())
                .is_some_and(|factory| factory.name() == "autoaudiosrc")
    })
}

/// Parses `line`, lets `configure` adjust it, and starts it.
fn launch(line: &str, configure: impl FnOnce(&gst::Pipeline)) -> Result<Running> {
    crate::init()?;
    let element = gst::parse::launch(line)
        .map_err(|error| Error::Message(format!("capture pipeline: {error}")))?;
    let pipeline = element
        .downcast::<gst::Pipeline>()
        .map_err(|_| Error::Message("capture pipeline is not a pipeline".into()))?;
    configure(&pipeline);
    let appsink = pipeline
        .by_name("sink")
        .and_then(|element| element.downcast::<gstreamer_app::AppSink>().ok())
        .ok_or_else(|| Error::Message("capture appsink missing".into()))?;
    appsink.set_sync(false);
    appsink.set_drop(true);
    if let Err(error) = pipeline.set_state(gst::State::Playing) {
        let _ = pipeline.set_state(gst::State::Null);
        return Err(Error::Message(format!("capture state: {error}")));
    }
    Ok(Running {
        #[cfg(windows)]
        _watch: crate::windows::endpoints::watch(
            &pipeline,
            crate::windows::endpoints::Direction::Microphone,
            crate::devices::input_device,
        ),
        stand_in: stands_in(&pipeline),
        pipeline,
        appsink,
    })
}

/// How a microphone capture remakes itself when its settings change, or its
/// device goes away.
struct Rebuild {
    line: LineBuilder,
    /// The settings generation the running pipeline was made for.
    generation: u64,
    /// Whether it runs with the processing (false after a failure).
    processed: bool,
    /// The same, for [`Capture::is_processed`].
    shown: Arc<AtomicBool>,
    /// When a pipeline that failed is made again, and how many times it has
    /// been without any sound coming.
    retry_at: Option<Instant>,
    retries: u32,
}

/// The longest wait before a failed microphone is tried again.
const CAPTURE_RETRY_MOST: Duration = Duration::from_secs(5);

impl Rebuild {
    /// Sound arrives.
    fn works(&mut self) {
        self.retries = 0;
    }

    /// A new pipeline if the settings changed or the running one failed;
    /// the old one is stopped first.
    fn check(&mut self, running: &Running) -> Option<Running> {
        let generation = crate::processing::generation();
        let changed = generation != self.generation;
        if !changed && self.retry_at.is_none() {
            let error = running.failure()?;
            if self.processed && self.retries == 0 {
                // The processing is the first suspect: at once without it.
                tracing::warn!(error, "microphone failed; capturing without processing");
                self.retries = 1;
                return self.replace(running, false);
            }
            // The device or the sound server, then. It may come back, so it
            // is tried again for as long as the call lasts: this used to be
            // the end of the microphone until the call was joined again.
            let delay = Duration::from_secs(1 << self.retries.min(3)).min(CAPTURE_RETRY_MOST);
            self.retries += 1;
            if self.retries <= 2 {
                tracing::warn!(error, "microphone failed; trying again until it works");
            }
            let _ = running.pipeline.set_state(gst::State::Null);
            self.retry_at = Some(Instant::now() + delay);
        }
        if !changed && self.retry_at.is_some_and(|at| Instant::now() < at) {
            return None;
        }
        self.generation = generation;
        self.retry_at = None;
        self.replace(running, true)
    }

    fn replace(&mut self, running: &Running, mut processed: bool) -> Option<Running> {
        let _ = running.pipeline.set_state(gst::State::Null);
        let replacement = launch(&(self.line)(processed), |_| {}).or_else(|error| {
            tracing::warn!(%error, "microphone processing could not start; capturing without it");
            processed = false;
            launch(&(self.line)(false), |_| {})
        });
        match replacement {
            Ok(replacement) => {
                if !replacement.stand_in {
                    tracing::info!(processed, "microphone pipeline rebuilt");
                }
                self.processed = processed;
                self.shown.store(processed, Ordering::Relaxed);
                Some(replacement)
            }
            Err(error) => {
                // Keep what ran before rather than going silent; if that
                // does not run either, it is tried again.
                tracing::warn!(%error, "microphone pipeline could not be rebuilt");
                if running.pipeline.set_state(gst::State::Playing).is_err() {
                    self.retries += 1;
                    self.retry_at = Some(Instant::now() + CAPTURE_RETRY_MOST);
                }
                None
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // The capture thread stops its pipeline on the way out.
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Sound captured for a stream. Everything goes through a virtual output
/// of kubecord's own (`kubecord Go Live`), recorded from its monitor:
/// kubecord connects other programs into it, or a patchbay does.
#[cfg(target_os = "linux")]
pub struct SharedSound {
    // Dropped in this order: stop connecting, stop recording, then remove
    // the output.
    _linker: Option<Linker>,
    _capture: Capture,
    _output: Option<VirtualOutput>,
}

#[cfg(target_os = "linux")]
impl SharedSound {
    /// Starts capturing `share` in 20 ms stereo frames.
    pub fn start(
        share: &AudioShare,
        on_frame: impl FnMut(Vec<i16>) + Send + 'static,
    ) -> Result<Self> {
        if !crate::share_audio::tools_available() {
            return match share {
                // Desktop sound can still come from the default output's
                // monitor, kubecord's own sound included.
                AudioShare::Desktop => {
                    tracing::warn!(
                        "pw-cli, pw-dump or pw-link missing; sharing everything the default output plays"
                    );
                    Ok(Self {
                        _linker: None,
                        _capture: Capture::start_monitor(on_frame)?,
                        _output: None,
                    })
                }
                _ => Err(Error::Message(
                    "this needs PipeWire's pw-cli, pw-dump and pw-link".into(),
                )),
            };
        }
        let name = match share {
            // The same name every time, so a patchbay remembers it.
            AudioShare::Node => crate::share_audio::NODE_NAME.to_owned(),
            // A name of its own, so the linker finds this output and not
            // another kubecord's.
            _ => format!(
                "{}-{}-{}",
                crate::share_audio::NODE_NAME,
                std::process::id(),
                CAPTURE_COUNT.fetch_add(1, Ordering::Relaxed)
            ),
        };
        let output = VirtualOutput::create(&name)?;
        let capture = Capture::start_monitor_of(&name, on_frame)?;
        let linker = match share {
            AudioShare::Node => None,
            share => Some(Linker::start(name, share.clone())),
        };
        tracing::info!(?share, "sharing sound with the stream");
        Ok(Self {
            _linker: linker,
            _capture: capture,
            _output: Some(output),
        })
    }
}

/// Numbers each stream sound capture, for unique node names.
#[cfg(target_os = "linux")]
static CAPTURE_COUNT: AtomicU32 = AtomicU32::new(0);

/// System-audio capture for a Go Live stream connection. The stream's audio
/// SSRC is separate from the parent voice connection; Discord expects this on
/// the stream connection with the SOUNDSHARE speaking flag.
pub struct ScreenAudio {
    _sound: SharedSound,
    voice: VoiceHandle,
    /// Linear multiplier applied to each outgoing frame (`f32` bits), so
    /// viewers can be made to hear the shared sound louder without touching
    /// the user's own output. Read in the capture callback, so a change
    /// takes effect on the next frame. `1.0` leaves the sound unchanged.
    gain: Arc<AtomicU32>,
}

impl ScreenAudio {
    pub fn start(
        voice: VoiceHandle,
        bitrate: u32,
        delay_ms: u64,
        share: AudioShare,
        gain: f32,
    ) -> Result<Self> {
        let encoder = Arc::new(Mutex::new(
            Encoder::new(SAMPLE_RATE, Channels::Stereo, Application::Audio)
                .map_err(|error| Error::Message(format!("opus encoder: {error}")))?,
        ));
        if let Some(mut encoder) = encoder.try_lock() {
            let _ = encoder.set_bitrate(opus2::Bitrate::Bits(bitrate as i32));
            let _ = encoder.set_inband_fec(false);
        }

        voice.set_speaking(2); // SOUNDSHARE
        let send_voice = voice.clone();
        let delayed = DelayedSender::start(
            std::time::Duration::from_millis(delay_ms),
            move |packet, frame_ms| send_voice.send_soundshare_audio(packet, frame_ms),
        );
        let gain = Arc::new(AtomicU32::new(gain.max(0.0).to_bits()));
        let frame_gain = gain.clone();
        let on_frame = move |mut frame: Vec<i16>| {
            // Scale the viewers' copy only; this capture is a separate
            // monitor tap, so the user's own playback is untouched.
            crate::devices::apply_gain(
                &mut frame,
                f32::from_bits(frame_gain.load(Ordering::Relaxed)),
            );
            let mut encoder = encoder.lock();
            match encoder.encode_vec(&frame, 4000) {
                Ok(packet) => delayed.send(packet, 20),
                Err(error) => debug!(%error, "screen audio encode failed"),
            }
        };
        let sound = match SharedSound::start(&share, on_frame) {
            Ok(sound) => sound,
            Err(error) => {
                voice.set_speaking(0);
                return Err(error);
            }
        };
        Ok(Self {
            _sound: sound,
            voice,
            gain,
        })
    }

    /// Sets the outgoing gain (a linear multiplier, `1.0` = unchanged) while
    /// streaming. It applies to the next frame, without restarting.
    pub fn set_gain(&self, gain: f32) {
        self.gain.store(gain.max(0.0).to_bits(), Ordering::Relaxed);
    }
}

impl Drop for ScreenAudio {
    fn drop(&mut self) {
        self.voice.set_speaking(0);
    }
}

/// Owns the local audio path for one voice connection: the microphone on its
/// way out, and everyone else on their way in.
pub struct VoiceAudio {
    remote: RemoteAudio,
    mic_enabled: Arc<AtomicBool>,
    _capture: Capture,
}

/// How the microphone is sent: settings for a weak connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sending {
    /// Bitrate in kbps; 0 follows the voice channel's own, as Discord does.
    pub bitrate_kbps: u32,
    /// How much loss the encoder plans for, in percent: it puts that much
    /// recovery data in each packet, so listeners can rebuild packets that
    /// never arrive. 0 turns the recovery data off.
    pub loss_percent: u32,
    /// One channel, as a voice has it. Else left and right go out apart.
    pub mono: bool,
}

impl Sending {
    pub const DEFAULT: Self = Self {
        bitrate_kbps: 0,
        loss_percent: 10,
        mono: true,
    };
}

static SENDING: parking_lot::RwLock<Sending> = parking_lot::RwLock::new(Sending::DEFAULT);
/// The voice channel's bitrate, in bits per second.
static CHANNEL_BITRATE: AtomicU32 = AtomicU32::new(64_000);

/// Sets how the microphone is sent; a call follows from its next frame.
pub fn set_sending(sending: Sending) {
    *SENDING.write() = sending;
}

/// The bitrate of the voice channel being joined (bits per second).
pub fn set_channel_bitrate(bits: u32) {
    CHANNEL_BITRATE.store(bits, Ordering::Relaxed);
}

/// Whether the microphone goes out as one channel.
pub(crate) fn mono() -> bool {
    SENDING.read().mono
}

/// Both channels of interleaved stereo as what is in the middle of them.
fn to_middle(frame: &mut [i16]) {
    for pair in frame.as_chunks_mut::<2>().0 {
        let middle = ((i32::from(pair[0]) + i32::from(pair[1])) / 2) as i16;
        *pair = [middle; 2];
    }
}

/// Encodes the microphone as the settings have it, and follows them.
struct MicEncoder {
    inner: Encoder,
    mono: bool,
    /// The bitrate and loss it was set up for.
    applied: Option<(i32, i32)>,
}

impl MicEncoder {
    fn new(mono: bool) -> Result<Self> {
        // `Voip` favours speech. Who sends both channels may play music.
        let (channels, application) =
            if mono { (Channels::Mono, Application::Voip) } else { (Channels::Stereo, Application::Audio) };
        let inner = Encoder::new(SAMPLE_RATE, channels, application)
            .map_err(|error| Error::Message(format!("opus encoder: {error}")))?;
        Ok(Self { inner, mono, applied: None })
    }

    /// Encodes a frame of interleaved stereo.
    fn encode(&mut self, frame: &[i16], mono: bool, (bits, loss): (i32, i32)) -> Result<Vec<u8>> {
        if self.mono != mono {
            *self = Self::new(mono)?;
        }
        if self.applied != Some((bits, loss)) {
            let _ = self.inner.set_bitrate(opus2::Bitrate::Bits(bits));
            let _ = self.inner.set_inband_fec(loss > 0);
            let _ = self.inner.set_packet_loss_perc(loss);
            tracing::info!(bits, loss, mono, "microphone encoder set");
            self.applied = Some((bits, loss));
        }
        let packet = if mono {
            let one: Vec<i16> = frame.as_chunks::<2>().0.iter().map(|pair| pair[0]).collect();
            self.inner.encode_vec(&one, 4000)
        } else {
            self.inner.encode_vec(frame, 4000)
        };
        packet.map_err(|error| Error::Message(format!("opus encode: {error}")))
    }
}

/// The encoder settings now: bitrate (bits per second) and loss percent.
fn sending_now() -> (i32, i32) {
    let sending = *SENDING.read();
    let bits = match sending.bitrate_kbps {
        0 => CHANNEL_BITRATE.load(Ordering::Relaxed),
        kbps => kbps * 1000,
    };
    (bits.clamp(8_000, 384_000) as i32, sending.loss_percent.min(100) as i32)
}

impl VoiceAudio {
    /// `on_speaking` is called, from the capture thread, when the local user
    /// starts or stops speaking.
    pub fn start(voice: VoiceHandle, on_speaking: impl Fn(bool) + Send + 'static) -> Result<Self> {
        let remote = RemoteAudio::start()?;
        // Set from the Sending settings on the first frame, and again when
        // they change.
        let mut encoder = MicEncoder::new(mono())?;

        let mic_enabled = Arc::new(AtomicBool::new(true));
        let capture_enabled = mic_enabled.clone();
        let first_packet = Arc::new(AtomicBool::new(true));
        let mut gate = VoiceGate::default();
        // Whether the local ring shows speech.
        let mut speaking = false;
        let capture = Capture::start(move |mut frame| {
            crate::devices::apply_gain(&mut frame, crate::devices::input_gain());
            // The input sensitivity decides which frames go out. A pause
            // ends with silence frames and the speaking flag off, as the
            // official clients do; the next loud frame turns it on again.
            let level = crate::processing::level_db(&frame);
            let sensitivity = crate::processing::current().sensitivity();
            let enabled = capture_enabled.load(Ordering::Relaxed);
            let action = gate.feed(level, sensitivity, enabled);
            crate::processing::report_level(
                level,
                action == GateAction::Send,
                crate::processing::shown_threshold(&gate, sensitivity),
            );
            match action {
                GateAction::Send => {}
                GateAction::Skip => {
                    voice.skip_audio(20);
                    return;
                }
                GateAction::EndSpeech => {
                    voice.end_talk_burst(20);
                    if std::mem::take(&mut speaking) {
                        on_speaking(false);
                    }
                    return;
                }
            }
            if !std::mem::replace(&mut speaking, true) {
                on_speaking(true);
            }
            match encoder.encode(&frame, mono(), sending_now()) {
                Ok(packet) => {
                    if first_packet.swap(false, Ordering::Relaxed) {
                        tracing::info!(bytes = packet.len(), "first microphone opus frame");
                    }
                    voice.send_audio(packet, 20)
                }
                Err(error) => debug!(%error, "opus encode failed"),
            }
        })?;

        Ok(Self {
            remote,
            mic_enabled,
            _capture: capture,
        })
    }

    pub fn set_volume(&self, user_id: u64, volume: f32) {
        self.remote.set_volume(user_id, volume);
    }

    pub fn set_master_volume(&self, volume: f32) {
        self.remote.set_master_volume(volume);
    }

    pub fn set_mic_enabled(&self, enabled: bool) {
        self.mic_enabled.store(enabled, Ordering::Relaxed);
    }

    /// Deafen means no microphone and no playback; undeafen restores the
    /// playback.
    pub fn set_deafened(&self, deafened: bool) {
        // The microphone may be muted besides: hearing again does not open it
        // (see `set_mic_enabled`).
        if deafened {
            self.mic_enabled.store(false, Ordering::Relaxed);
        }
        self.set_master_volume(if deafened { 0.0 } else { 1.0 });
    }

    /// Queues one Opus packet received from a participant.
    pub fn push_remote(&self, user_id: u64, ssrc: u32, sequence: u16, timestamp: u32, opus: &[u8]) {
        self.remote.push(user_id, ssrc, sequence, timestamp, opus);
    }

    /// Logs the remote streams that had trouble since the last call.
    pub fn log_receive_trouble(&self) {
        self.remote.log_trouble();
    }

    /// Forgets a participant who left the call.
    pub fn remove_remote(&self, user_id: u64) {
        self.remote.remove(user_id);
    }

    /// What has happened to received packets so far.
    pub fn receive_stats(&self) -> ReceiveStats {
        self.remote.stats()
    }
}

/// Frames of microphone audio queued for the mic test's playback; more and
/// the loopback lags, so the oldest are dropped.
const MIC_TEST_QUEUE: usize = 4;

/// The settings' mic test: plays the microphone back on the chosen output,
/// with the configured volumes, and reports how loud it is.
pub struct MicTest {
    _capture: Capture,
    _output: crate::receive::Output,
    peak: Arc<AtomicU32>,
}

impl MicTest {
    pub fn start() -> Result<Self> {
        let queue = Arc::new(Mutex::new(VecDeque::<Vec<i16>>::new()));
        let peak = Arc::new(AtomicU32::new(0));
        let captured = queue.clone();
        let level = peak.clone();
        let mut gate = VoiceGate::default();
        let capture = Capture::start(move |mut frame| {
            crate::devices::apply_gain(&mut frame, crate::devices::input_gain());
            let loudest = frame.iter().map(|sample| sample.unsigned_abs()).max();
            level.fetch_max(u32::from(loudest.unwrap_or(0)), Ordering::Relaxed);
            // Play back what a call would send: below the input
            // sensitivity, silence.
            let db = crate::processing::level_db(&frame);
            let sensitivity = crate::processing::current().sensitivity();
            let action = gate.feed(db, sensitivity, true);
            crate::processing::report_level(
                db,
                action == GateAction::Send,
                crate::processing::shown_threshold(&gate, sensitivity),
            );
            if action != GateAction::Send {
                frame.fill(0);
            }
            let mut queue = captured.lock();
            if queue.len() >= MIC_TEST_QUEUE {
                queue.pop_front();
            }
            queue.push_back(frame);
        })?;
        let output = crate::receive::Output::start(move || {
            let mut frame = queue
                .lock()
                .pop_front()
                .unwrap_or_else(|| vec![0; FRAME_INTERLEAVED]);
            crate::devices::apply_gain(&mut frame, crate::devices::output_gain());
            frame
        })?;
        Ok(Self {
            _capture: capture,
            _output: output,
            peak,
        })
    }

    /// The loudest sample since the last call, from 0.0 to 1.0.
    pub fn take_peak(&self) -> f32 {
        self.peak.swap(0, Ordering::Relaxed) as f32 / 32_768.0
    }
}

/// Starts the microphone path on its own, for codec smoke tests.
pub fn capture_frames(on_frame: impl FnMut(Vec<i16>) + Send + 'static) -> Result<Capture> {
    Capture::start(on_frame)
}

/// Sends 20 ms Opus frames to a fresh encoder; useful for tests and tools.
pub struct OpusEncoder {
    inner: Encoder,
}

impl OpusEncoder {
    pub fn new() -> Result<Self> {
        let mut inner = Encoder::new(SAMPLE_RATE, Channels::Stereo, Application::Voip)
            .map_err(|error| Error::Message(format!("opus encoder: {error}")))?;
        let _ = inner.set_bitrate(opus2::Bitrate::Bits(64_000));
        Ok(Self { inner })
    }

    pub fn encode(&mut self, samples: &[i16]) -> Result<Vec<u8>> {
        self.inner
            .encode_vec(samples, 4000)
            .map_err(|error| Error::Message(format!("opus encode: {error}")))
    }
}

/// Decodes one Opus packet to interleaved stereo S16.
pub fn decode_opus(packet: &[u8]) -> Result<Vec<i16>> {
    let stereo = !packet.is_empty() && (packet[0] >> 2) & 1 == 1;
    let mut decoder = Decoder::new(
        SAMPLE_RATE,
        if stereo {
            Channels::Stereo
        } else {
            Channels::Mono
        },
    )
    .map_err(|error| Error::Message(format!("opus decoder: {error}")))?;
    let mut pcm = vec![0i16; MAX_OPUS_FRAME * 2];
    let samples = decoder
        .decode(packet, &mut pcm, false)
        .map_err(|error| Error::Message(format!("opus decode: {error}")))?;
    if stereo {
        Ok(pcm[..samples * 2].to_vec())
    } else {
        let mut stereo_pcm = Vec::with_capacity(samples * 2);
        for sample in &pcm[..samples] {
            stereo_pcm.push(*sample);
            stereo_pcm.push(*sample);
        }
        Ok(stereo_pcm)
    }
}

/// Creates a channel of decoded frames; used by the UI for level meters.
pub fn frame_channel() -> (
    mpsc::UnboundedSender<Vec<i16>>,
    mpsc::UnboundedReceiver<Vec<i16>>,
) {
    mpsc::unbounded_channel()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_pipeline_delivers_20ms_frames() {
        let (tx, rx) = std::sync::mpsc::channel();
        let _capture = Capture::start_with_source(
            "audiotestsrc num-buffers=200 ! audioconvert ! audioresample \
             ! audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved \
             ! appsink name=sink sync=false",
            move |frame| {
                let _ = tx.send(frame.len());
            },
        )
        .unwrap();
        let first = rx
            .recv_timeout(std::time::Duration::from_secs(300))
            .expect("capture produced no frames");
        assert_eq!(first, FRAME_INTERLEAVED);
    }

    /// A headset pulled out, a sound server restarted: the capture ends three
    /// times before it stays.
    #[test]
    fn a_microphone_that_goes_away_is_picked_up_again() {
        let launches = Arc::new(AtomicU32::new(0));
        let counted = launches.clone();
        let line: LineBuilder = Box::new(move |_| {
            // The processed one, the plain one, and the first retry end.
            let count = if counted.fetch_add(1, Ordering::Relaxed) < 3 { 20 } else { -1 };
            format!(
                "audiotestsrc is-live=true num-buffers={count} ! audioconvert ! audioresample \
                 ! {CAPTURE_CAPS} ! appsink name=sink sync=false"
            )
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let _capture = Capture::start_rebuilding(line, move |frame| {
            let _ = tx.send(frame.len());
        })
        .unwrap();
        // Twenty buffers are under half a second of sound; this many frames
        // only come from the microphone that stayed.
        for heard in 0..150 {
            rx.recv_timeout(Duration::from_secs(300))
                .unwrap_or_else(|_| panic!("silent after {heard} frames"));
        }
        // (More if another test changed the processing settings meanwhile.)
        assert!(launches.load(Ordering::Relaxed) >= 4);
    }

    /// A microphone made of a test tone, with `processing` applied the
    /// way the real microphone applies it.
    fn tone_line(
        processing: std::sync::Arc<Mutex<crate::processing::VoiceProcessing>>,
    ) -> LineBuilder {
        Box::new(move |processed| {
            let chain = if processed {
                crate::processing::chain(
                    &processing.lock(),
                    crate::processing::probe_running(),
                    &crate::processing::element_available,
                )
            } else {
                String::new()
            };
            format!(
                "audiotestsrc is-live=true wave=sine freq=440 volume=0.3 \
                 ! audioconvert ! audioresample ! {CAPTURE_CAPS}{chain} \
                 ! appsink name=sink sync=false"
            )
        })
    }

    /// Frames and the loudest frame level seen in `window`.
    /// Frames received (and the loudest one) over `window`, or longer, up
    /// to five minutes, until [`ENOUGH`] frames came: a machine busy building (the
    /// Nix build runs these tests beside everything else) processes audio
    /// slower than real time, and a fixed window failed there.
    fn collect(
        rx: &std::sync::mpsc::Receiver<Vec<i16>>,
        window: std::time::Duration,
    ) -> (usize, f32) {
        let started = std::time::Instant::now();
        let deadline = started + window.max(std::time::Duration::from_secs(300));
        let mut frames = 0;
        let mut loudest = crate::processing::FLOOR_DB;
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            if frames >= ENOUGH && started.elapsed() >= window {
                break;
            }
            let Ok(frame) = rx.recv_timeout(left) else {
                break;
            };
            assert_eq!(frame.len(), FRAME_INTERLEAVED);
            frames += 1;
            loudest = loudest.max(crate::processing::level_db(&frame));
        }
        (frames, loudest)
    }

    /// Frames a working capture delivers in the tests' window (20 ms each).
    const ENOUGH: usize = 40;

    #[test]
    fn microphone_processing_passes_audio_and_follows_changes() {
        use crate::processing::{NoiseSuppression, VoiceProcessing};
        gst::init().unwrap();
        // With the library called directly the plugin must stay unloaded
        // (`echo_probe_available`).
        let plugin = !cfg!(feature = "webrtc-apm");
        for element in ["webrtcdsp", "webrtcechoprobe"] {
            assert!(
                !plugin || crate::processing::element_available(element),
                "{element} is missing from the GStreamer plugin path"
            );
        }
        // A call's playback, with the probe echo cancellation listens to.
        let probe = if plugin { format!("! webrtcechoprobe name={}", crate::processing::ECHO_PROBE) } else { String::new() };
        let playback = gst::parse::launch(&format!(
            "audiotestsrc is-live=true wave=ticks volume=0.2 ! audioconvert {probe} ! fakesink sync=true"
        ))
        .unwrap();
        playback.set_state(gst::State::Playing).unwrap();
        let _probe = crate::processing::EchoProbeGuard::new();

        let settings = std::sync::Arc::new(Mutex::new(VoiceProcessing::default()));
        let (tx, rx) = std::sync::mpsc::channel();
        let capture = Capture::start_rebuilding(tone_line(settings.clone()), move |frame| {
            let _ = tx.send(frame);
        })
        .unwrap();
        let (frames, loudest) = collect(&rx, std::time::Duration::from_millis(1500));
        assert!(frames >= 40, "plain: {frames} frames");
        assert!(loudest > -20.0, "plain: {loudest} dB");

        let variants = [
            VoiceProcessing {
                noise_suppression: NoiseSuppression::Standard,
                ..VoiceProcessing::default()
            },
            VoiceProcessing {
                noise_suppression: NoiseSuppression::Strong,
                ..VoiceProcessing::default()
            },
            VoiceProcessing {
                auto_gain: true,
                ..VoiceProcessing::default()
            },
            VoiceProcessing {
                echo_cancellation: true,
                noise_suppression: NoiseSuppression::Standard,
                auto_gain: true,
                ..VoiceProcessing::default()
            },
            VoiceProcessing::default(),
        ];
        for variant in variants {
            *settings.lock() = variant;
            crate::processing::rebuild();
            // The rebuild happens within a frame; skip what came before.
            std::thread::sleep(std::time::Duration::from_millis(200));
            while rx.try_recv().is_ok() {}
            let (frames, _) = collect(&rx, std::time::Duration::from_millis(1500));
            assert!(frames >= 40, "{variant:?}: {frames} frames");
            // Not a silent fallback to the plain microphone.
            assert!(capture.is_processed(), "{variant:?} fell back");
        }
        // Back to plain: the tone is as loud as at the start.
        let (_, loudest) = collect(&rx, std::time::Duration::from_millis(500));
        assert!(loudest > -20.0, "plain again: {loudest} dB");
        drop(capture);
        playback.set_state(gst::State::Null).unwrap();
    }

    /// The microphone hears something on its left side alone.
    #[test]
    fn a_microphone_is_sent_as_one_channel_or_as_two() {
        let left: Vec<i16> = (0..FRAME_INTERLEAVED)
            .map(|n| if n % 2 == 0 { ((n as f32 * 0.03).sin() * 12_000.0) as i16 } else { 0 })
            .collect();
        let mut encoder = MicEncoder::new(true).unwrap();
        // The switch is turned while it runs, and back.
        for mono in [true, false, true] {
            let mut decoder = Decoder::new(SAMPLE_RATE, Channels::Stereo).unwrap();
            let mut heard = vec![0i16; FRAME_INTERLEAVED];
            for _ in 0..10 {
                let mut frame = left.clone();
                if mono {
                    to_middle(&mut frame);
                }
                let packet = encoder.encode(&frame, mono, (64_000, 10)).unwrap();
                assert_eq!((packet[0] >> 2) & 1 == 1, !mono, "the packet says so itself");
                decoder.decode(&packet, &mut heard, false).unwrap();
            }
            let level = |side: usize| crate::processing::level_db(&heard.iter().skip(side).step_by(2).copied().collect::<Vec<_>>());
            assert!(level(0) > -20.0, "mono {mono}: {}", level(0));
            if mono {
                assert!((level(0) - level(1)).abs() < 0.5, "the same on both sides");
            } else {
                assert!(level(0) - level(1) > 20.0, "left {} right {}", level(0), level(1));
            }
        }
    }

    #[test]
    fn opus_roundtrip_keeps_frame_size() {
        let mut encoder = OpusEncoder::new().unwrap();
        let mut pcm = vec![0i16; FRAME_INTERLEAVED];
        for (index, sample) in pcm.iter_mut().enumerate() {
            let phase = index as f32 / SAMPLE_RATE as f32;
            *sample = ((phase * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
        }
        let packet = encoder.encode(&pcm).unwrap();
        assert!(!packet.is_empty());
        let decoded = decode_opus(&packet).unwrap();
        assert!(decoded.len() >= FRAME_INTERLEAVED / 2);
        assert!(decoded.iter().any(|sample| *sample != 0));
    }
}
