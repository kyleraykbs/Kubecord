//! Camera and screen capture to H.264 Annex-B access units.

use crate::adapt::{BitrateController, Memory, Report};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer_app::prelude::*;
use tracing::debug;

use crate::error::{Error, Result};

/// One H.264 access unit and its duration.
pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub duration_ms: u32,
}

/// Where a running capture sends its encoded frames. It can be pointed
/// somewhere else while the capture runs, so a preview becomes a stream
/// without restarting: reconnecting to a screen-cast node is not reliable,
/// as some portals remove the node when its first consumer leaves.
#[derive(Clone, Default)]
pub struct FrameTap(Arc<Mutex<Option<FrameSink>>>);

type FrameSink = Box<dyn FnMut(EncodedFrame) + Send>;

impl FrameTap {
    /// Sends frames to `sink` from now on.
    pub fn set(&self, sink: impl FnMut(EncodedFrame) + Send + 'static) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(Box::new(sink));
        }
    }

    /// Drops frames until the next [`FrameTap::set`].
    pub fn clear(&self) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = None;
        }
    }

    /// The callback to hand the capture.
    pub fn sink(&self) -> impl FnMut(EncodedFrame) + Send + 'static {
        let tap = self.clone();
        move |frame| {
            if let Ok(mut slot) = tap.0.lock()
                && let Some(sink) = slot.as_mut()
            {
                sink(frame);
            }
        }
    }
}

/// A capture that is already running, with the tap its frames go through.
pub struct PreparedCapture {
    pub source: VideoSource,
    pub tap: FrameTap,
}

pub struct VideoSource {
    pipeline: gst::Pipeline,
    stop: Arc<AtomicBool>,
    /// Set once the pipeline has produced an encoded frame.
    produced: Arc<AtomicBool>,
    /// The pipeline's latest error, as read off its bus by the capture
    /// thread.
    failure: Arc<Mutex<Option<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    _portal: Option<crate::portal::ScreenCast>,
    _camera: Option<crate::portal::CameraCast>,
    keyframes: Arc<Mutex<KeyframeRequests>>,
    /// The longest the stream goes without a keyframe, in milliseconds
    /// (zero: no limit). The capture thread asks for one when it passes.
    keyframe_gap_ms: Arc<AtomicU32>,
    /// Present when the bitrate or framerate adapts to the network.
    adaptation: Mutex<Option<Adaptation>>,
    /// The time each frame stands for, which follows the framerate.
    frame_ms: Arc<AtomicU32>,
    /// Renegotiation is being kept from the source (see
    /// `hold_source_format`).
    source_held: AtomicBool,
    /// When the capture began, and how long after that its latest frame
    /// came (in milliseconds; zero before the first).
    started: Instant,
    last_frame_ms: Arc<std::sync::atomic::AtomicU64>,
}

/// The least time between forced keyframes. Viewers repeat their requests
/// while frozen, and a keyframe per request would flood the stream.
const KEYFRAME_SPACING: Duration = Duration::from_millis(750);

#[derive(Default)]
struct KeyframeRequests {
    last: Option<Instant>,
    /// A request is waiting for the spacing to pass.
    deferred: bool,
}

/// Logs the format a capture's picture arrives in and the one it is
/// encoded in, including the colour range: what to look at when a picture
/// comes out lighter or darker than it went in.
fn log_formats(pipeline: &gst::Pipeline) {
    let (captured, encoded) = capture_formats(pipeline);
    tracing::info!(captured, encoded, "capture formats");
}

/// A picture format as `I420 1280x720 colorimetry bt709`, the
/// colorimetry being what GStreamer takes it to be: caps often leave it
/// out, and then a default for the format and size applies. The range is
/// its first field: 1 full (0–255), 2 limited (16–235).
fn describe_video_caps(caps: &gst::CapsRef) -> String {
    match gstreamer_video::VideoInfo::from_caps(caps) {
        Ok(info) => format!(
            "{} {}x{} colorimetry {}",
            info.format().to_str(),
            info.width(),
            info.height(),
            info.colorimetry()
        ),
        Err(_) => caps.to_string(),
    }
}

/// The format entering the colour conversion, and the one the encoder
/// receives.
fn capture_formats(pipeline: &gst::Pipeline) -> (String, String) {
    let caps_at = |factory: &str, pad: &str| {
        pipeline
            .iterate_recurse()
            .into_iter()
            .flatten()
            .find(|element| {
                element
                    .factory()
                    .is_some_and(|found| found.name() == factory)
            })
            .and_then(|element| element.static_pad(pad))
            .and_then(|pad| pad.current_caps())
            .map(|caps| describe_video_caps(&caps))
            .unwrap_or_else(|| "unknown".to_owned())
    };
    let encoder = pipeline
        .by_name("enc")
        .and_then(|encoder| encoder.static_pad("sink"))
        .and_then(|pad| pad.current_caps())
        .map(|caps| describe_video_caps(&caps))
        .unwrap_or_else(|| "unknown".to_owned());
    (caps_at("videoconvert", "sink"), encoder)
}

/// Asks the encoder for a keyframe, at most one per `KEYFRAME_SPACING`; a
/// request inside that time is not dropped but served when it ends.
fn request_keyframe(pipeline: &gst::Pipeline, keyframes: &Arc<Mutex<KeyframeRequests>>) {
    let wait = {
        let Ok(mut state) = keyframes.lock() else {
            return;
        };
        match state.last {
            Some(last) if last.elapsed() < KEYFRAME_SPACING => {
                if state.deferred {
                    return;
                }
                state.deferred = true;
                Some(KEYFRAME_SPACING - last.elapsed())
            }
            _ => {
                state.last = Some(Instant::now());
                None
            }
        }
    };
    match wait {
        None => send_keyframe_request(pipeline),
        Some(wait) => {
            let pipeline = pipeline.downgrade();
            let keyframes = keyframes.clone();
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                if let Ok(mut state) = keyframes.lock() {
                    state.deferred = false;
                    state.last = Some(Instant::now());
                }
                if let Some(pipeline) = pipeline.upgrade() {
                    send_keyframe_request(&pipeline);
                }
            });
        }
    }
}

/// Sends the force-key-unit event up the pipeline to the encoder.
/// `all_headers` re-sends SPS/PPS with the IDR so a viewer that lost the
/// stream headers can decode again. A bin routes an upstream event to its
/// sinks, which forward it to the encoder; sending on the appsink's own pad
/// is the fallback.
fn send_keyframe_request(pipeline: &gst::Pipeline) {
    let build_event = || {
        gstreamer_video::UpstreamForceKeyUnitEvent::builder()
            .all_headers(true)
            .build()
    };
    if pipeline.send_event(build_event()) {
        tracing::info!("forced encoder keyframe");
        return;
    }
    if let Some(sink) = pipeline.by_name("sink")
        && let Some(pad) = sink.static_pad("sink")
        && pad.send_event(build_event())
    {
        tracing::info!("forced encoder keyframe (pad fallback)");
        return;
    }
    tracing::warn!("could not send force-key-unit event upstream");
}

/// Encoder choice for a capture pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderPreference {
    /// Prefer VA-API and fall back to x264 if it cannot start.
    Auto,
    /// Force the software x264 encoder.
    Cpu,
}

/// Settings shared by camera and screen capture.
#[derive(Clone, Debug)]
pub struct VideoSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// Seconds between IDR keyframes.
    /// Zero sends keyframes only when asked for (a viewer's request, or
    /// lost packets), as WebRTC senders do.
    pub keyframe_secs: u32,
    /// Maximum extra delay before a captured frame is dropped instead of sent.
    /// `0` disables dropping.
    pub drop_frames_after_ms: u32,
    /// Drop old buffers in the capture pipeline instead of building latency.
    pub leaky_queue: bool,
    /// How long sent packets stay available for retransmission after a
    /// network dropout. `0` disables retransmission.
    pub retransmit_ms: u32,
    /// x264 preset; `zerolatency` tuning is always applied.
    pub preset: String,
    pub encoder: EncoderPreference,
    /// Which of a camera's formats to capture.
    pub camera_format: CameraFormat,
    /// Lower the bitrate while packets are being lost and bring it back
    /// when the connection is clean; `bitrate_kbps` is then the most used.
    pub adaptive_bitrate: bool,
    /// Least time between keyframes sent because packets were lost.
    pub loss_keyframe_ms: u32,
    /// Send a keyframe when none has gone out for this many seconds, so a
    /// viewer who lost packets on their own connection recovers without
    /// having to ask. Zero: only when asked or on loss.
    pub keyframe_gap_secs: u32,
    /// Send every video packet a second time, 20 ms later.
    pub send_twice: bool,
    /// The least an adapting bitrate goes down to, in kbit/s. Zero: three
    /// tenths of `bitrate_kbps`.
    pub bitrate_floor_kbps: u32,
    /// Keep an adapting bitrate under the receiver's bandwidth estimate.
    /// Off when the top of the range was set by hand: Discord's estimate
    /// for a stream sits near 4 Mbit/s whatever the connection carries.
    pub bitrate_follows_estimate: bool,
    /// Let the framerate follow the network too, between this and `fps`.
    /// Zero (or `fps` and above) keeps the framerate fixed.
    pub fps_floor: u32,
    /// With an adapting bitrate, the most it climbs to; `bitrate_kbps` is
    /// what it starts at. Zero: `bitrate_kbps`.
    pub bitrate_top_kbps: u32,
    /// With both adapting, which is kept longest.
    pub adapt_priority: AdaptPriority,
}

/// With the framerate adapting too, how readily it gives way when the
/// bitrate comes down. (The bitrate itself always follows the network: held
/// up, it would go on overloading the connection.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdaptPriority {
    /// In step with the bitrate.
    #[default]
    Balanced,
    /// Early: fewer frames, each one sharp.
    Bitrate,
    /// Late: motion stays smooth, the picture softens first.
    Framerate,
}

/// Where the framerate stands in its range (1 at the top, 0 at the bottom)
/// for the bitrate's `level` in its own.
pub fn framerate_level(level: f64, priority: AdaptPriority) -> f64 {
    let level = level.clamp(0.0, 1.0);
    match priority {
        AdaptPriority::Balanced => level,
        AdaptPriority::Bitrate => ((level - 0.5) * 2.0).max(0.0),
        AdaptPriority::Framerate => (level * 2.0).min(1.0),
    }
}

/// Framerates an adapting capture moves between, besides the ends of its
/// own range.
const FRAMERATE_STEPS: [u32; 8] = [5, 10, 15, 20, 24, 30, 45, 60];
/// The least time between changes of framerate: each one restarts the
/// encoder's stream with a keyframe.
const FRAMERATE_CHANGE_SPACING: Duration = Duration::from_secs(10);
/// The least time between changes of a hardware encoder's bitrate. x264
/// takes a new bitrate in its stride; `vah264enc` starts its stream over
/// with a keyframe, and its keyframes are large (a third of a second of
/// bitrate), so steps are gathered up rather than taken one by one.
const HARDWARE_BITRATE_SPACING: Duration = Duration::from_secs(10);
/// The same when it comes down: packets are being lost meanwhile.
const HARDWARE_CUT_SPACING: Duration = Duration::from_secs(3);

/// Whether a change last made at `changed` may be followed by another.
fn spaced(changed: Option<Instant>, spacing: Duration) -> bool {
    changed.is_none_or(|changed| changed.elapsed() >= spacing)
}

/// The framerate for a `level` of the connection (1 good, 0 at its worst)
/// within `min..=max`: the highest step not above that share of the range.
pub fn framerate_for(level: f64, min: u32, max: u32) -> u32 {
    if min >= max {
        return max;
    }
    let wanted = f64::from(min) + level.clamp(0.0, 1.0) * f64::from(max - min);
    FRAMERATE_STEPS
        .iter()
        .copied()
        .chain([min, max])
        .filter(|step| (min..=max).contains(step) && f64::from(*step) <= wanted + 0.5)
        .max()
        .unwrap_or(min)
}

/// What a running capture adapts to the network, and where it stands.
struct Adaptation {
    controller: BitrateController,
    /// The encoder's bitrate follows the controller. (With a fixed bitrate
    /// the controller still runs, to steer the framerate.)
    bitrate: bool,
    follows_estimate: bool,
    /// The framerate's range, when it adapts: lowest, highest.
    fps: Option<(u32, u32)>,
    current_fps: u32,
    fps_changed: Option<Instant>,
    /// With both adapting, which gives way first.
    priority: AdaptPriority,
    /// The bitrate the encoder was last given.
    applied_kbps: u32,
    bitrate_changed: Option<Instant>,
    /// The encoder starts afresh at every change of bitrate, so they are
    /// spaced out.
    hardware: bool,
}

/// The format a camera is asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraFormat {
    /// MJPEG at the wanted size and framerate, else raw video.
    #[default]
    Auto,
    /// Compressed in the camera: full framerate at large sizes.
    Mjpeg,
    /// Uncompressed: no decoding, but most webcams slow down above 480p.
    Raw,
}

impl VideoSettings {
    /// Rough H.264 budget at 0.12 bits per pixel per frame, capped at 8 Mbps.
    pub fn automatic_bitrate_kbps(width: u32, height: u32, fps: u32) -> u32 {
        // About 2 Mbit/s for 720p30 and 4.4 for 1080p30. Discord's server
        // has estimated 4.2 Mbit/s of room for a stream; aiming above what
        // it will carry only gets packets dropped.
        let kbps = (width as f64 * height as f64 * fps as f64 * 0.07 / 1000.0) as u32;
        kbps.clamp(800, 6000)
    }
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 30,
            bitrate_kbps: Self::automatic_bitrate_kbps(1280, 720, 30),
            keyframe_secs: 0,
            drop_frames_after_ms: 250,
            leaky_queue: true,
            retransmit_ms: 2000,
            preset: "ultrafast".into(),
            encoder: EncoderPreference::Auto,
            camera_format: CameraFormat::Auto,
            adaptive_bitrate: true,
            loss_keyframe_ms: 1000,
            keyframe_gap_secs: 0,
            send_twice: false,
            bitrate_floor_kbps: 0,
            bitrate_follows_estimate: true,
            fps_floor: 0,
            bitrate_top_kbps: 0,
            adapt_priority: AdaptPriority::Balanced,
        }
    }
}

/// True when an Annex-B access unit contains an IDR or SPS NAL.
pub fn is_keyframe(annexb: &[u8]) -> bool {
    let mut index = 0;
    while index + 3 <= annexb.len() {
        if annexb[index] == 0 && annexb[index + 1] == 0 && annexb[index + 2] == 1 {
            if let Some(kind) = annexb.get(index + 3).map(|byte| byte & 0x1F)
                && (kind == 5 || kind == 7)
            {
                return true;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    false
}

fn encoder_element() -> &'static str {
    // Prefer hardware when the plugin is present; x264enc is the reliable
    // software path. The element is resolved once per pipeline startup.
    "x264enc"
}

/// Frames between scheduled keyframes. "Only when asked" is an hour: the
/// encoders have no setting for never.
fn keyframe_distance(settings: &VideoSettings) -> u32 {
    match settings.keyframe_secs {
        0 => settings.fps.max(1) * 3600,
        seconds => settings.fps.max(1) * seconds,
    }
}

/// The graphics card's encoder; Apple's own chip's on a Mac.
const HARDWARE_ENCODER: &str = if cfg!(target_os = "macos") { "vtenc_h264_hw" } else { "vah264enc" };

fn hardware_available() -> bool {
    crate::init().is_ok() && gst::ElementFactory::find(HARDWARE_ENCODER).is_some()
}

/// What the profile of `encoder`'s frames is called on the way out. Apple's
/// encoder makes the same frames as the others, without marking them as
/// constrained.
fn profile_of(encoder: &str) -> &'static str {
    if encoder.starts_with("vtenc") { "baseline" } else { "constrained-baseline" }
}

/// The most frames `vah264enc` takes between keyframes. Asked for more, it
/// refuses the setting and falls back to a keyframe every second.
const HARDWARE_KEYFRAME_DISTANCE: u32 = 1024;

/// Slices in a hardware-encoded frame. It was 32 once, which no frame
/// survived: see [`kc_voice::dave::MAX_VIDEO_SLICES`].
const HARDWARE_SLICES: usize = 4;

/// Threads for x264, which with `tune=zerolatency` cuts every frame into
/// one slice per thread: as many as there are processors, but no more
/// than a frame may have slices.
fn x264_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |count| count.get())
        .min(kc_voice::dave::MAX_VIDEO_SLICES)
}

fn encoder_chain(settings: &VideoSettings, hardware: bool) -> String {
    if hardware && cfg!(target_os = "macos") {
        format!(
            "vtenc_h264_hw name=enc bitrate={bitrate} max-keyframe-interval={keyint} realtime=true allow-frame-reordering=false rate-control=cbr ! capsfilter caps=video/x-h264,profile=baseline",
            bitrate = settings.bitrate_kbps,
            keyint = keyframe_distance(settings),
        )
    } else if hardware {
        format!(
            "vah264enc name=enc bitrate={bitrate} key-int-max={keyint} b-frames=0 rate-control=cbr target-usage=7 num-slices={HARDWARE_SLICES}",
            bitrate = settings.bitrate_kbps,
            keyint = keyframe_distance(settings).min(HARDWARE_KEYFRAME_DISTANCE),
        )
    } else {
        format!(
            // x264enc's default 600 ms VBV lets a single IDR take 0.6 s of
            // bitrate (150 KB at 2.5 Mbit/s, ~130 RTP packets). Bound any one
            // frame to 150 ms of bitrate so keyframes stay small enough to
            // pace out within a few frame intervals.
            "{encoder} name=enc tune=zerolatency speed-preset={preset} threads={threads} bitrate={bitrate} vbv-buf-capacity=150 key-int-max={keyint} bframes=0",
            encoder = encoder_element(),
            threads = x264_threads(),
            preset = settings.preset,
            bitrate = settings.bitrate_kbps,
            keyint = keyframe_distance(settings),
        )
    }
}

fn queue_properties(settings: &VideoSettings) -> &'static str {
    if settings.leaky_queue {
        " leaky=downstream"
    } else {
        ""
    }
}

fn pipeline_downstream(settings: &VideoSettings, hardware: bool) -> String {
    let format = if hardware { "NV12" } else { "I420" };
    pipeline_downstream_with(settings, format, &encoder_chain(settings, hardware))
}

fn pipeline_downstream_with(settings: &VideoSettings, format: &str, encoder: &str) -> String {
    format!(
        // Leave the source format unconstrained. Forcing I420 on pipewiresrc
        // itself fails its output-format setup (-22); videoconvert performs
        // the chroma conversion before the encoder.
        "capsfilter caps=video/x-raw ! queue max-size-buffers=8 max-size-time=0 max-size-bytes=0{leaky} \
         ! videoconvert ! videoscale ! videorate name=pace skip-to-first=true \
         ! capsfilter name=rate caps=video/x-raw,format={format},width={width},height={height},framerate={fps}/1,colorimetry={colorimetry} \
         ! {encoder} \
         ! h264parse config-interval=-1 \
         ! capsfilter caps=video/x-h264,profile={profile},stream-format=byte-stream,alignment=au \
         ! appsink name=sink sync=false max-buffers=8 drop=true",
        width = settings.width,
        height = settings.height,
        fps = settings.fps,
        colorimetry = limited_range(settings.height),
        profile = profile_of(encoder),
        leaky = queue_properties(settings),
    )
}

/// The colorimetry video is encoded in: limited ("TV") range. Cameras that
/// send MJPEG deliver full range (0-255); encoded as is, decoders that
/// assume limited range, Discord's among them, stretch it and crush the
/// shadows, so the picture looks darker to viewers.
fn limited_range(height: u32) -> &'static str {
    if height >= 720 { "bt709" } else { "bt601" }
}

/// Counts of what the MJPEG check did to a camera's frames.
#[derive(Default)]
struct MjpegStats {
    checked: u64,
    damaged: u64,
    /// Damaged frames among the latest `MJPEG_WINDOW`.
    recent: std::collections::VecDeque<bool>,
    /// The check rejected so much that it is more likely wrong about this
    /// camera than the camera is broken; it has been switched off.
    distrusted: bool,
}

const MJPEG_WINDOW: usize = 60;

/// Drops damaged MJPEG frames before they reach the decoder (see
/// [`crate::mjpeg`]); the previous picture then stays up for a frame.
fn guard_mjpeg(pipeline: &gst::Pipeline) {
    let Some(pad) = pipeline
        .by_name("mjpeg")
        .and_then(|decoder| decoder.static_pad("sink"))
    else {
        return;
    };
    let stats = Mutex::new(MjpegStats::default());
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        let Some(buffer) = info.buffer() else {
            return gst::PadProbeReturn::Ok;
        };
        let Ok(mut stats) = stats.lock() else {
            return gst::PadProbeReturn::Ok;
        };
        if stats.distrusted {
            return gst::PadProbeReturn::Ok;
        }
        let Ok(map) = buffer.map_readable() else {
            return gst::PadProbeReturn::Ok;
        };
        let verdict = crate::mjpeg::check(map.as_slice());
        let damaged = matches!(verdict, crate::mjpeg::Verdict::Damaged(_));
        if stats.checked == 0 {
            // Says whether this camera's frames can be checked at all.
            tracing::info!(?verdict, bytes = map.len(), "first camera MJPEG frame");
        }
        stats.checked += 1;
        stats.recent.push_back(damaged);
        if stats.recent.len() > MJPEG_WINDOW {
            stats.recent.pop_front();
        }
        if !damaged {
            return gst::PadProbeReturn::Ok;
        }
        stats.damaged += 1;
        let recent = stats.recent.iter().filter(|damaged| **damaged).count();
        if stats.recent.len() == MJPEG_WINDOW && recent > MJPEG_WINDOW / 2 {
            stats.distrusted = true;
            tracing::warn!(
                ?verdict,
                "most camera frames fail the MJPEG check; passing them unchecked"
            );
            return gst::PadProbeReturn::Ok;
        }
        tracing::info!(
            ?verdict,
            bytes = map.len(),
            damaged = stats.damaged,
            checked = stats.checked,
            "dropped a damaged camera frame"
        );
        gst::PadProbeReturn::Drop
    });
}

/// A camera pipeline; `source` ends in raw video.
fn camera_description(source: &str, settings: &VideoSettings, hardware: bool) -> String {
    format!(
        "{source}{} ! {}",
        through_rgb(settings),
        pipeline_downstream(settings, hardware)
    )
}

/// videoconvert (seen in 1.28.8) leaves full range as it is when only the
/// range differs, as between a decoded MJPEG and bt601. From RGB it gets it
/// right. Scaled first, so little is converted; bt709 needs none of this.
fn through_rgb(settings: &VideoSettings) -> String {
    let (width, height) = (settings.width, settings.height);
    match limited_range(height) {
        "bt601" => format!(
            " ! videoconvert ! videoscale ! capsfilter caps=video/x-raw,format=BGRx,width={width},height={height}"
        ),
        _ => String::new(),
    }
}

fn pipeline_description(source: &str, settings: &VideoSettings, hardware: bool) -> String {
    format!("{source} ! {}", pipeline_downstream(settings, hardware))
}

#[cfg(any(target_os = "linux", test))]
fn screen_description(settings: &VideoSettings, hardware: bool) -> String {
    screen_description_from(
        "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
        settings,
        hardware,
    )
}

/// A screen's pipeline; `source` captures it.
fn screen_description_from(source: &str, settings: &VideoSettings, hardware: bool) -> String {
    let encoder = encoder_chain(settings, hardware);
    format!(
        "{source} \
         ! videorate name=pace skip-to-first=true \
         ! capsfilter name=rate caps=video/x-raw,framerate={fps}/1 \
         ! queue max-size-buffers=8{leaky} \
         ! videoconvert \
         ! videoscale \
         ! capsfilter name=size caps=video/x-raw,format={format},width={width},height={height} \
         ! {encoder} \
         ! h264parse config-interval=-1 \
         ! capsfilter caps=video/x-h264,profile={profile},stream-format=byte-stream,alignment=au \
         ! appsink name=sink sync=false max-buffers=8 drop=true",
        fps = settings.fps,
        width = settings.width,
        height = settings.height,
        format = if hardware { "NV12" } else { "I420" },
        profile = profile_of(&encoder),
        leaky = queue_properties(settings),
    )
}

/// What to ask a camera for, best first. Webcams deliver their full
/// framerate only as MJPEG above small sizes (a C920 gives raw 720p at
/// 10 fps but MJPEG 720p at 30), so MJPEG at the wanted size and rate comes
/// first; plain raw video, whatever the camera prefers, is the last resort.
/// Each entry is the pipeline between the source and the scaler.
fn camera_inputs(settings: &VideoSettings) -> Vec<String> {
    let (width, height, fps) = (settings.width, settings.height, settings.fps);
    let mjpeg = [
        format!(
            "capsfilter caps=\"image/jpeg,width={width},height={height},framerate={fps}/1\" ! jpegdec name=mjpeg"
        ),
        format!(
            "capsfilter caps=\"image/jpeg,width=[{width},4096],height=[{height},4096],framerate={fps}/1\" ! jpegdec name=mjpeg"
        ),
        format!(
            "capsfilter caps=\"image/jpeg,width={width},height={height}\" ! jpegdec name=mjpeg"
        ),
    ];
    let raw = [
        format!("capsfilter caps=\"video/x-raw,width={width},height={height},framerate={fps}/1\""),
        format!(
            "capsfilter caps=\"video/x-raw,width=[640,4096],height=[360,4096],framerate={fps}/1\""
        ),
        "capsfilter caps=video/x-raw".to_owned(),
    ];
    match settings.camera_format {
        CameraFormat::Auto => mjpeg.into_iter().chain(raw).collect(),
        // Any MJPEG the camera has before giving up on the choice.
        CameraFormat::Mjpeg => mjpeg
            .into_iter()
            .chain(["capsfilter caps=image/jpeg ! jpegdec name=mjpeg".to_owned()])
            .collect(),
        CameraFormat::Raw => raw.into(),
    }
}

/// How long a format the camera accepted gets to produce its first frame. A
/// format the camera lacks is refused at once, so silence means a camera
/// that is slow to start (some take ten seconds), not a wrong format.
const CAMERA_FORMAT_WAIT: Duration = Duration::from_secs(15);

/// Why a camera format was not kept.
enum StartFailure {
    /// The pipeline would not start, or reported an error.
    Refused(Error),
    /// It started but no frame came in time.
    Silent,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug)]
enum PipeWireProperty {
    Path,
    TargetObject,
}

/// Loads GStreamer and the PipeWire source plugin on the caller's thread.
/// Doing this lazily from a Tokio worker inside the GTK app deadlocked while
/// the plugin registry was loading; camera pipelines use v4l2 and were not
/// affected.
pub fn preload_pipewire() -> Result<()> {
    crate::init()?;
    let source = if cfg!(windows) { "d3d11screencapturesrc" } else { "pipewiresrc" };
    gst::ElementFactory::make(source)
        .build()
        .map_err(|error| Error::Message(format!("{source} plugin: {error}")))?;
    Ok(())
}

fn encoder_descriptions(settings: &VideoSettings, make: impl Fn(bool) -> String) -> Vec<String> {
    let mut descriptions = Vec::new();
    if settings.encoder == EncoderPreference::Auto && hardware_available() {
        descriptions.push(make(true));
    }
    descriptions.push(make(false));
    descriptions
}

impl VideoSource {
    fn start_pipeline_with(
        description: &str,
        frame_ms: u32,
        mut on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        configure: impl Fn(&gst::Pipeline) -> Result<()>,
    ) -> Result<Self> {
        crate::init()?;
        let element = gst::parse::launch(description)
            .map_err(|error| Error::Message(format!("video pipeline: {error}")))?;
        let pipeline = element
            .downcast::<gst::Pipeline>()
            .map_err(|_| Error::Message("video pipeline is not a pipeline".into()))?;
        configure(&pipeline)?;
        let appsink = pipeline
            .by_name("sink")
            .and_then(|element| element.downcast::<gstreamer_app::AppSink>().ok())
            .ok_or_else(|| Error::Message("video appsink missing".into()))?;
        appsink.set_sync(false);
        appsink.set_drop(true);
        if let Err(error) = pipeline.set_state(gst::State::Playing) {
            let detail = pipeline
                .bus()
                .and_then(|bus| {
                    bus.timed_pop_filtered(
                        gst::ClockTime::from_mseconds(500),
                        &[gst::MessageType::Error],
                    )
                })
                .and_then(|message| match message.view() {
                    gst::MessageView::Error(error) => Some(format!(
                        "{}: {}",
                        error.error(),
                        error.debug().unwrap_or_default()
                    )),
                    _ => None,
                })
                .unwrap_or_default();
            let _ = pipeline.set_state(gst::State::Null);
            return Err(Error::Message(format!("video state: {error} {detail}")));
        }

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let produced = Arc::new(AtomicBool::new(false));
        let thread_produced = produced.clone();
        let failure = Arc::new(Mutex::new(None));
        let thread_failure = failure.clone();
        let bus = pipeline.bus();
        let started = Instant::now();
        let mut silence_reported = false;
        let keyframes: Arc<Mutex<KeyframeRequests>> = Arc::default();
        let keyframe_gap_ms = Arc::new(AtomicU32::new(0));
        let (thread_keyframes, thread_gap) = (keyframes.clone(), keyframe_gap_ms.clone());
        let thread_pipeline = pipeline.downgrade();
        let frame_ms = Arc::new(AtomicU32::new(frame_ms));
        let thread_frame_ms = frame_ms.clone();
        let last_frame_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let thread_last_frame = last_frame_ms.clone();
        let thread = std::thread::spawn(move || {
            let mut last_arrival: Option<Instant> = None;
            // When a keyframe last came out of the encoder, or was last
            // asked for because none had.
            let mut last_keyframe = Instant::now();
            while !thread_stop.load(Ordering::Relaxed) {
                // Errors are otherwise invisible: a pipeline that fails after
                // starting just stops delivering.
                while let Some(message) = bus.as_ref().and_then(|bus| {
                    bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Warning])
                }) {
                    match message.view() {
                        gst::MessageView::Error(error) => {
                            let text =
                                format!("{}: {}", error.error(), error.debug().unwrap_or_default());
                            tracing::warn!(error = %text, "capture pipeline error");
                            if let Ok(mut failure) = thread_failure.lock() {
                                *failure = Some(text);
                            }
                        }
                        gst::MessageView::Warning(warning) => tracing::warn!(
                            warning = %warning.error(),
                            detail = warning.debug().unwrap_or_default().as_str(),
                            "capture pipeline warning"
                        ),
                        _ => {}
                    }
                }
                if !silence_reported
                    && !thread_produced.load(Ordering::Relaxed)
                    && started.elapsed() > Duration::from_secs(4)
                {
                    silence_reported = true;
                    tracing::warn!("capture pipeline has produced no frame in 4 s");
                }
                let Some(sample) = appsink.try_pull_sample(gst::ClockTime::from_mseconds(100))
                else {
                    if last_arrival.is_some_and(|last| last.elapsed() > Duration::from_millis(100))
                    {
                        tracing::debug!(
                            silent_ms = last_arrival.unwrap().elapsed().as_millis(),
                            "video capture starved"
                        );
                        last_arrival = Some(Instant::now());
                    }
                    continue;
                };
                let Some(buffer) = sample.buffer() else {
                    continue;
                };
                let Ok(map) = buffer.map_readable() else {
                    continue;
                };
                if !map.as_slice().is_empty() {
                    let now = Instant::now();
                    let frame_ms = thread_frame_ms.load(Ordering::Relaxed);
                    thread_last_frame.store(
                        (now.duration_since(started).as_millis() as u64).max(1),
                        Ordering::Relaxed,
                    );
                    if let Some(last) = last_arrival {
                        let gap = now.saturating_duration_since(last);
                        if gap > Duration::from_millis(frame_ms as u64 * 2) {
                            tracing::debug!(
                                gap_ms = gap.as_millis(),
                                bytes = map.as_slice().len(),
                                "video encoder frame gap"
                            );
                        }
                    }
                    last_arrival = Some(now);
                    if !thread_produced.swap(true, Ordering::Relaxed)
                        && let Some(pipeline) = thread_pipeline.upgrade()
                    {
                        log_formats(&pipeline);
                    }
                    let gap = u64::from(thread_gap.load(Ordering::Relaxed));
                    if is_keyframe(map.as_slice()) {
                        last_keyframe = now;
                    } else if gap > 0
                        && now.duration_since(last_keyframe) >= Duration::from_millis(gap)
                        && let Some(pipeline) = thread_pipeline.upgrade()
                    {
                        tracing::info!(
                            quiet_ms = now.duration_since(last_keyframe).as_millis(),
                            "no keyframe for a while; sending one"
                        );
                        last_keyframe = now;
                        request_keyframe(&pipeline, &thread_keyframes);
                    }
                    on_frame(EncodedFrame {
                        data: crate::h264::conform(map.as_slice()),
                        duration_ms: frame_ms,
                    });
                }
            }
        });

        Ok(Self {
            pipeline,
            stop,
            produced,
            failure,
            thread: Some(thread),
            _portal: None,
            _camera: None,
            keyframes,
            keyframe_gap_ms,
            adaptation: Mutex::new(None),
            frame_ms,
            source_held: AtomicBool::new(false),
            started,
            last_frame_ms,
        })
    }

    /// Waits until the pipeline has produced a frame; an error from the
    /// pipeline, or `timeout` passing first, fails.
    fn wait_for_first_frame(&self, timeout: Duration) -> std::result::Result<(), StartFailure> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.produced.load(Ordering::Relaxed) {
                return Ok(());
            }
            if let Some(error) = self.failure.lock().ok().and_then(|failure| failure.clone()) {
                return Err(StartFailure::Refused(Error::Message(error)));
            }
            if Instant::now() >= deadline {
                return Err(StartFailure::Silent);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn start_with_fallback(
        descriptions: Vec<String>,
        frame_ms: u32,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        configure: impl Fn(&gst::Pipeline) -> Result<()>,
    ) -> Result<Self> {
        let callback = Arc::new(std::sync::Mutex::new(on_frame));
        let mut last_error = None;
        for description in descriptions {
            let callback = callback.clone();
            let callback = move |frame| {
                if let Ok(mut callback) = callback.lock() {
                    callback(frame);
                }
            };
            match Self::start_pipeline_with(&description, frame_ms, callback, &configure) {
                Ok(source) => return Ok(source),
                Err(error) => {
                    tracing::debug!(%error, "capture pipeline attempt failed");
                    last_error = Some(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| Error::Message("no capture pipeline variant".into())))
    }

    /// Has a keyframe sent whenever none has gone out for `gap` (zero: only
    /// when asked for). Any keyframe counts, whatever caused it.
    pub fn set_keyframe_gap(&self, gap: Duration) {
        self.keyframe_gap_ms.store(
            gap.as_millis().min(u128::from(u32::MAX)) as u32,
            Ordering::Relaxed,
        );
    }

    /// Lets the capture follow the network as `settings` ask: the bitrate
    /// (when it is automatic), the framerate (when it has a range), both
    /// or neither. `memory` is what an earlier capture learned of the
    /// connection; this one's own is kept otherwise.
    pub fn adapt(&self, settings: &VideoSettings, memory: Option<Memory>) {
        let fps = (settings.fps_floor > 0 && settings.fps_floor < settings.fps)
            .then_some((settings.fps_floor, settings.fps));
        let controller = if settings.adaptive_bitrate {
            BitrateController::with_range(
                settings.bitrate_floor_kbps,
                settings.bitrate_kbps,
                settings.bitrate_top_kbps,
            )
        } else {
            // A fixed bitrate: the controller only steers the framerate,
            // in units of its own.
            BitrateController::with_range(300, 1000, 1000)
        };
        let Ok(mut slot) = self.adaptation.lock() else {
            return;
        };
        let controller = match memory.or_else(|| slot.as_ref().filter(|before| before.bitrate).map(|before| before.controller.memory().clone())) {
            Some(memory) if settings.adaptive_bitrate => controller.remember(memory),
            _ => controller,
        };
        let applied_kbps = if settings.adaptive_bitrate {
            controller.current()
        } else {
            settings.bitrate_kbps
        };
        if applied_kbps != settings.bitrate_kbps || slot.is_some() {
            self.set_bitrate(applied_kbps);
        }
        *slot = (settings.adaptive_bitrate || fps.is_some()).then(|| Adaptation {
            controller,
            bitrate: settings.adaptive_bitrate,
            follows_estimate: settings.bitrate_follows_estimate,
            fps,
            current_fps: settings.fps,
            fps_changed: None,
            priority: settings.adapt_priority,
            applied_kbps,
            bitrate_changed: None,
            hardware: self.encodes_in_hardware(),
        });
    }

    /// What was learned of the connection, for the capture after this one.
    pub fn memory(&self) -> Option<Memory> {
        let slot = self.adaptation.lock().ok()?;
        slot.as_ref().filter(|adaptation| adaptation.bitrate).map(|adaptation| adaptation.controller.memory().clone())
    }

    /// Changes the picture's size, framerate and bitrate, and how they
    /// adapt, while the capture runs. (The encoder and a camera's size stay
    /// as they were built.)
    pub fn retune(&self, settings: &VideoSettings) {
        self.set_size(settings.width, settings.height);
        self.set_framerate(settings.fps);
        self.set_bitrate(settings.bitrate_kbps);
        self.set_keyframe_gap(Duration::from_secs(u64::from(settings.keyframe_gap_secs)));
        self.adapt(settings, None);
        self.force_keyframe();
    }

    /// Changes the size a screen is sent in: the scaler ahead of the
    /// encoder is renegotiated.
    fn set_size(&self, width: u32, height: u32) {
        let Some(size) = self.pipeline.by_name("size") else {
            return;
        };
        self.hold_source_format();
        let mut caps = size.property::<gst::Caps>("caps");
        for structure in caps.make_mut().iter_mut() {
            structure.set("width", width as i32);
            structure.set("height", height as i32);
        }
        size.set_property("caps", &caps);
    }

    /// Where an adapting capture stands: the bitrate it aims for (when
    /// the bitrate adapts) and its framerate (when that does).
    pub fn adapted(&self) -> (Option<u32>, Option<u32>) {
        match self.adaptation.lock().ok().as_deref() {
            Some(Some(adaptation)) => (
                adaptation.bitrate.then_some(adaptation.applied_kbps),
                adaptation.fps.map(|_| adaptation.current_fps),
            ),
            _ => (None, None),
        }
    }

    /// How the network treated the video lately (see [`crate::adapt`]);
    /// changes the encoder's bitrate and the framerate when that calls for
    /// it. Does nothing unless the capture adapts.
    pub fn network_report(&self, mut report: Report) {
        let Ok(mut slot) = self.adaptation.lock() else {
            return;
        };
        let Some(adaptation) = slot.as_mut() else {
            return;
        };
        if !adaptation.follows_estimate {
            report.ceiling_kbps = 0;
        }
        adaptation.controller.report(report);
        let kbps = adaptation.controller.current();
        let spacing = match (adaptation.hardware, kbps < adaptation.applied_kbps) {
            (false, _) => Duration::ZERO,
            (true, true) => HARDWARE_CUT_SPACING,
            (true, false) => HARDWARE_BITRATE_SPACING,
        };
        if adaptation.bitrate && kbps != adaptation.applied_kbps && spaced(adaptation.bitrate_changed, spacing) {
            tracing::info!(
                from_kbps = adaptation.applied_kbps,
                to_kbps = kbps,
                ?report,
                memory = ?adaptation.controller.memory(),
                "video bitrate adapted"
            );
            adaptation.applied_kbps = kbps;
            adaptation.bitrate_changed = Some(Instant::now());
            self.set_bitrate(kbps);
        }
        let Some((min, max)) = adaptation.fps else {
            return;
        };
        // A priority only means something when both adapt.
        let priority = if adaptation.bitrate { adaptation.priority } else { AdaptPriority::Balanced };
        let wanted = framerate_for(framerate_level(adaptation.controller.level(), priority), min, max);
        if wanted != adaptation.current_fps
            && spaced(adaptation.fps_changed, FRAMERATE_CHANGE_SPACING)
            && self.set_framerate(wanted)
        {
            tracing::info!(
                from_fps = adaptation.current_fps,
                to_fps = wanted,
                "video framerate adapted"
            );
            adaptation.current_fps = wanted;
            adaptation.fps_changed = Some(Instant::now());
        }
    }

    /// The error the capture pipeline reported, if it has failed.
    pub fn failed(&self) -> Option<String> {
        self.failure.lock().ok().and_then(|failure| failure.clone())
    }

    /// How long since the capture last produced a frame, once it has
    /// produced one. A healthy capture is never quiet for long: a still
    /// screen is resent every second.
    pub fn quiet_for(&self) -> Option<Duration> {
        match self.last_frame_ms.load(Ordering::Relaxed) {
            0 => None,
            millis => Some(
                self.started
                    .elapsed()
                    .saturating_sub(Duration::from_millis(millis)),
            ),
        }
    }

    /// Keeps a change of framerate from reaching the capture's source. New
    /// caps make GStreamer ask everything upstream to renegotiate, and a
    /// PipeWire source answers by dropping its stream and connecting again,
    /// which ends a screencast for good (the compositor sees the capture
    /// stop). The frame-rate limiter takes any rate coming in, so nothing
    /// before it has to change: the request is dropped at its input.
    fn hold_source_format(&self) {
        if self.source_held.swap(true, Ordering::Relaxed) {
            return;
        }
        let Some(pad) = self
            .pipeline
            .by_name("pace")
            .and_then(|pace| pace.static_pad("sink"))
        else {
            return;
        };
        pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, |_, info| {
            match info.event() {
                Some(event) if event.type_() == gst::EventType::Reconfigure => {
                    gst::PadProbeReturn::Drop
                }
                _ => gst::PadProbeReturn::Ok,
            }
        });
    }

    /// Changes the framerate while the capture runs: the frame-rate limit
    /// ahead of the encoder is renegotiated, which makes the encoder start
    /// afresh with a keyframe.
    fn set_framerate(&self, fps: u32) -> bool {
        let Some(limit) = self.pipeline.by_name("rate") else {
            return false;
        };
        self.hold_source_format();
        let mut caps = limit.property::<gst::Caps>("caps");
        for structure in caps.make_mut().iter_mut() {
            structure.set("framerate", gst::Fraction::new(fps as i32, 1));
        }
        limit.set_property("caps", &caps);
        self.frame_ms.store(1000 / fps.max(1), Ordering::Relaxed);
        true
    }

    /// True when the graphics card's encoder is the one running.
    fn encodes_in_hardware(&self) -> bool {
        self.pipeline
            .by_name("enc")
            .and_then(|encoder| encoder.factory())
            .is_some_and(|factory| factory.name() != encoder_element())
    }

    /// Changes the encoder's bitrate while it runs.
    fn set_bitrate(&self, kbps: u32) {
        if let Some(encoder) = self.pipeline.by_name("enc")
            && encoder.find_property("bitrate").is_some()
        {
            encoder.set_property("bitrate", kbps);
        }
    }

    /// Asks the encoder for a keyframe: a viewer cannot decode (PLI/FIR), or
    /// packets were lost on the way. At most one goes out per
    /// `KEYFRAME_SPACING`; a request inside that time is not dropped but
    /// served when it ends, so a loss just after a keyframe is still
    /// repaired without waiting for the next scheduled one.
    pub fn force_keyframe(&self) {
        request_keyframe(&self.pipeline, &self.keyframes);
    }

    /// Opens a V4L2 camera, or the first available one when `device` is None.
    pub fn camera(
        device: Option<String>,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        let device = device.unwrap_or_else(|| "/dev/video0".into());
        let source = format!("v4l2src device={device}");
        let descriptions = encoder_descriptions(&settings, |hardware| {
            pipeline_description(&source, &settings, hardware)
        });
        Self::start_with_fallback(descriptions, 1000 / settings.fps.max(1), on_frame, |_| {
            Ok(())
        })
    }

    /// Captures a PipeWire node, as returned by the desktop portal.
    pub fn pipewire(
        node_id: u32,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        let source = format!("pipewiresrc path={node_id} do-timestamp=true");
        let descriptions = encoder_descriptions(&settings, |hardware| {
            pipeline_description(&source, &settings, hardware)
        });
        Self::start_with_fallback(descriptions, 1000 / settings.fps.max(1), on_frame, |_| {
            Ok(())
        })
    }

    /// Captures the desktop stream selected through the XDG portal.
    #[cfg(target_os = "linux")]
    pub fn screen(
        portal: crate::portal::ScreenCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        Self::from_screen_portal(portal, settings, on_frame)
    }

    /// Captures a camera selected through the XDG camera portal.
    #[cfg(target_os = "linux")]
    pub fn camera_portal(
        camera: crate::portal::CameraCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        if let Some(device) = camera.device_path.clone() {
            return Self::camera(Some(device), settings, on_frame);
        }
        let node_id = camera.node_id;
        let fd = camera.fd();
        let mut targets = vec![vec![(PipeWireProperty::Path, node_id.to_string())]];
        if !camera.node_name.is_empty() {
            targets.push(vec![(
                PipeWireProperty::TargetObject,
                camera.node_name.clone(),
            )]);
        }
        if !camera.serial.is_empty() {
            targets.push(vec![(
                PipeWireProperty::TargetObject,
                camera.serial.clone(),
            )]);
        }
        let mut source = Self::from_pipewire(node_id, fd, true, &settings, targets, on_frame)?;
        // The portal owns the PipeWire fd; keep it alive with the pipeline.
        source._camera = Some(camera);
        Ok(source)
    }

    #[cfg(target_os = "linux")]
    fn from_screen_portal(
        portal: crate::portal::ScreenCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        crate::init()?;
        tracing::debug!(
            node_id = portal.node_id,
            fd = portal.fd(),
            "screen capture source starting"
        );
        if gst::ElementFactory::find("pipewiresrc").is_none() {
            return Err(Error::Message(
                "pipewiresrc plugin unavailable; start kubecord from `nix develop` or the packaged Nix build"
                    .into(),
            ));
        }
        let fd = portal.fd();
        let node_id = portal.node_id;
        let descriptions = encoder_descriptions(&settings, |hardware| {
            screen_description(&settings, hardware)
        });
        tracing::debug!("screen capture parsing pipeline");
        let mut source = Self::start_with_fallback(
            descriptions,
            1000 / settings.fps.max(1),
            on_frame,
            move |pipeline| {
                let element = pipeline
                    .by_name("src")
                    .ok_or_else(|| Error::Message("pipewiresrc element missing".into()))?;
                // Only these two. This source is temperamental: with stream
                // properties added (node.dont-fallback, node.dont-reconnect)
                // it started and never delivered a frame.
                element.set_property("fd", fd);
                element.set_property("path", node_id.to_string());
                Ok(())
            },
        )?;
        tracing::debug!("screen capture pipeline started");
        source._portal = Some(portal);
        Ok(source)
    }

    #[cfg(target_os = "linux")]
    fn from_pipewire(
        node_id: u32,
        fd: std::os::fd::RawFd,
        use_fd: bool,
        settings: &VideoSettings,
        targets: Vec<Vec<(PipeWireProperty, String)>>,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        let on_frame = Arc::new(std::sync::Mutex::new(on_frame));
        // Set properties on the element directly. Passing fd/path through
        // gst_parse_launch failed state setup on the camera; the gtk4
        // paintable example sets fd and path as properties.
        let inputs = camera_inputs(settings);
        let last_input = inputs.len() - 1;
        let mut last_error = None;
        // A format the camera lacks is refused at once; one it accepts but
        // never delivers costs the whole wait. After that the camera is
        // taken as it comes, so a dead camera holds the start up only once.
        let mut silent = 0;
        for (index, input) in inputs.iter().enumerate() {
            if silent >= 1 && index < last_input {
                continue;
            }
            let source = format!("pipewiresrc name=src do-timestamp=true ! {input}");
            for properties in &targets {
                let properties = properties.clone();
                let callback = on_frame.clone();
                let callback = move |frame| {
                    if let Ok(mut callback) = callback.lock() {
                        callback(frame);
                    }
                };
                let properties_for_log = properties.clone();
                let configure = move |pipeline: &gst::Pipeline| -> Result<()> {
                    let element = pipeline
                        .by_name("src")
                        .ok_or_else(|| Error::Message("pipewiresrc element missing".into()))?;
                    if use_fd {
                        element.set_property("fd", fd);
                    }
                    for (property, value) in &properties {
                        match property {
                            PipeWireProperty::Path => element.set_property("path", value),
                            PipeWireProperty::TargetObject => {
                                element.set_property("target-object", value)
                            }
                        }
                    }
                    guard_mjpeg(pipeline);
                    Ok(())
                };
                let descriptions = encoder_descriptions(settings, |hardware| {
                    camera_description(&source, settings, hardware)
                });
                let started = Self::start_with_fallback(
                    descriptions,
                    1000 / settings.fps.max(1),
                    callback,
                    configure,
                )
                .map_err(StartFailure::Refused)
                .and_then(|video_source| {
                    // The last resort is taken as it comes; the others must
                    // show they deliver before they are kept.
                    if index < last_input {
                        video_source.wait_for_first_frame(CAMERA_FORMAT_WAIT)?;
                    }
                    Ok(video_source)
                });
                let started = match started {
                    Ok(video_source) => Ok(video_source),
                    Err(StartFailure::Refused(error)) => Err(error),
                    Err(StartFailure::Silent) => {
                        // The other ways of naming the node would be just as
                        // silent with this format.
                        silent += 1;
                        tracing::debug!(node_id, input, "camera format produced no frame in time");
                        last_error = Some(Error::Message("no frame in time".into()));
                        break;
                    }
                };
                match started {
                    Ok(video_source) => {
                        tracing::info!(
                            ?properties_for_log,
                            node_id,
                            input,
                            "pipewire capture source selected"
                        );
                        return Ok(video_source);
                    }
                    Err(error) => {
                        tracing::debug!(
                            ?properties_for_log,
                            node_id,
                            input,
                            %error,
                            "pipewire capture variant failed"
                        );
                        last_error = Some(error);
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| Error::Message("no pipewire source variant".into())))
    }
}

#[cfg(target_os = "macos")]
impl VideoSource {
    /// Captures the chosen screen or window.
    pub fn screen(
        mut screen: crate::portal::ScreenCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        // The capture's rate stays and the stream's can change, up to the 60
        // most streams stay in.
        const GRAB_FPS: u32 = 60;
        let descriptions = encoder_descriptions(&settings, |hardware| {
            screen_description_from(
                "appsrc name=src is-live=true do-timestamp=true format=time max-buffers=3 leaky-type=downstream",
                &settings,
                hardware,
            )
        });
        let size = (settings.width, settings.height);
        let capture = Mutex::new(None);
        let mut source = Self::start_with_fallback(descriptions, 1000 / settings.fps.max(1), on_frame, |pipeline| {
            let into = pipeline
                .by_name("src")
                .and_then(|source| source.downcast::<gstreamer_app::AppSrc>().ok())
                .ok_or_else(|| Error::Message("screen appsrc missing".into()))?;
            let started = crate::macos::screen::Capture::start(&screen.chosen, into, size, settings.fps.max(GRAB_FPS))?;
            if let Ok(mut capture) = capture.lock() {
                *capture = Some(started);
            }
            Ok(())
        })?;
        screen.capture = capture.into_inner().ok().flatten();
        source._portal = Some(screen);
        Ok(source)
    }

    /// Captures a camera. The first time, macOS asks whether Kubecord may.
    pub fn camera_portal(
        camera: crate::portal::CameraCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        let on_frame = Arc::new(std::sync::Mutex::new(on_frame));
        // AVFoundation gives raw video whatever the camera itself sends.
        let raw = VideoSettings { camera_format: CameraFormat::Raw, ..settings.clone() };
        let mut last_error = None;
        for input in camera_inputs(&raw) {
            let source = format!("avfvideosrc device-index={} do-timestamp=true ! {input}", camera.node_id);
            let callback = on_frame.clone();
            let callback = move |frame| {
                if let Ok(mut callback) = callback.lock() {
                    callback(frame);
                }
            };
            let descriptions =
                encoder_descriptions(&settings, |hardware| camera_description(&source, &settings, hardware));
            let started = Self::start_with_fallback(descriptions, 1000 / settings.fps.max(1), callback, |_| Ok(()))
                .map_err(StartFailure::Refused)
                .and_then(|video| video.wait_for_first_frame(CAMERA_FORMAT_WAIT).map(|()| video));
            match started {
                Ok(mut video) => {
                    tracing::info!(input, "camera format selected");
                    video._camera = Some(camera);
                    return Ok(video);
                }
                Err(StartFailure::Refused(error)) => {
                    tracing::debug!(input, %error, "camera format refused");
                    last_error = Some(error);
                }
                // Another format would be as silent: no permission, most
                // likely.
                Err(StartFailure::Silent) => {
                    return Err(Error::Message(
                        "The camera sent no picture. Check that Kubecord may use it in System Settings → Privacy & Security → Camera.".into(),
                    ));
                }
            }
        }
        Err(last_error.unwrap_or_else(|| Error::Message("no camera format worked".into())))
    }
}

#[cfg(windows)]
#[path = "windows/video.rs"]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{HARDWARE_ENCODERS, there, try_encoder};

impl Drop for VideoSource {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Decodes H.264 Annex-B into RGBA frames for the UI.
pub struct VideoDecoder {
    pipeline: gst::Pipeline,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

pub struct DecodedFrame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

impl VideoDecoder {
    pub fn start(mut on_frame: impl FnMut(DecodedFrame) + Send + 'static) -> Result<Self> {
        crate::init()?;
        let element = gst::parse::launch(
            "appsrc name=src is-live=true format=time do-timestamp=true \
             ! h264parse ! avdec_h264 ! videoconvert \
             ! video/x-raw,format=RGBA \
             ! appsink name=sink sync=false max-buffers=2 drop=true",
        )
        .map_err(|error| Error::Message(format!("decode pipeline: {error}")))?;
        let pipeline = element
            .downcast::<gst::Pipeline>()
            .map_err(|_| Error::Message("decode pipeline is not a pipeline".into()))?;
        let appsink = pipeline
            .by_name("sink")
            .and_then(|element| element.downcast::<gstreamer_app::AppSink>().ok())
            .ok_or_else(|| Error::Message("decode appsink missing".into()))?;
        pipeline
            .set_state(gst::State::Playing)
            .map_err(|error| Error::Message(format!("decode state: {error}")))?;

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut last_arrival: Option<Instant> = None;
            while !thread_stop.load(Ordering::Relaxed) {
                let Some(sample) = appsink.try_pull_sample(gst::ClockTime::from_mseconds(100))
                else {
                    if last_arrival.is_some_and(|last| last.elapsed() > Duration::from_millis(100))
                    {
                        tracing::debug!(
                            silent_ms = last_arrival.unwrap().elapsed().as_millis(),
                            "video capture starved"
                        );
                        last_arrival = Some(Instant::now());
                    }
                    continue;
                };
                let Some(caps) = sample.caps() else {
                    continue;
                };
                let Some(structure) = caps.structure(0) else {
                    continue;
                };
                let Ok(width) = structure.get::<i32>("width") else {
                    continue;
                };
                let Ok(height) = structure.get::<i32>("height") else {
                    continue;
                };
                let Some(buffer) = sample.buffer() else {
                    continue;
                };
                let Ok(map) = buffer.map_readable() else {
                    continue;
                };
                on_frame(DecodedFrame {
                    rgba: map.as_slice().to_vec(),
                    width: width as u32,
                    height: height as u32,
                    stride: width as u32 * 4,
                });
            }
        });

        Ok(Self {
            pipeline,
            stop,
            thread: Some(thread),
        })
    }

    pub fn push(&self, frame: &[u8]) -> Result<()> {
        let appsrc = self
            .pipeline
            .by_name("src")
            .and_then(|element| element.downcast::<gstreamer_app::AppSrc>().ok())
            .ok_or_else(|| Error::Message("decode appsrc missing".into()))?;
        let caps = gst::Caps::builder("video/x-h264")
            .field("stream-format", "byte-stream")
            .field("alignment", "au")
            .build();
        appsrc.set_caps(Some(&caps));
        appsrc.set_format(gst::Format::Time);
        let buffer = gst::Buffer::from_slice(frame.to_vec());
        if let Err(error) = appsrc.push_buffer(buffer) {
            debug!(%error, "video decode push");
        }
        Ok(())
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_range_video_is_converted_to_limited_range() {
        // Full range (what MJPEG decodes to) has black at 0 and white at
        // 255; the limited range decoders expect, at 16 and 235. Made from
        // RGB: videotestsrc draws limited range whatever its caps say.
        gst::init().unwrap();
        for height in [360, 480, 720] {
            let settings = VideoSettings {
                width: height * 16 / 9 / 2 * 2,
                height,
                ..VideoSettings::default()
            };
            for (pattern, full, limited) in [("black", 0, 16), ("white", 255, 235)] {
                let luma = |after: &str| {
                    let pipeline = gst::parse::launch(&format!(
                        "videotestsrc num-buffers=1 pattern={pattern} \
                         ! video/x-raw,format=RGB,width=1280,height=720 ! videoconvert \
                         ! video/x-raw,format=I420,colorimetry=1:4:0:0{after} \
                         ! appsink name=sink sync=false"
                    ))
                    .unwrap()
                    .downcast::<gst::Pipeline>()
                    .unwrap();
                    let sink = pipeline
                        .by_name("sink")
                        .unwrap()
                        .downcast::<gstreamer_app::AppSink>()
                        .unwrap();
                    pipeline.set_state(gst::State::Playing).unwrap();
                    let sample = sink.pull_sample().unwrap();
                    let map = sample.buffer().unwrap().map_readable().unwrap();
                    // The middle: scaling may leave borders.
                    let middle =
                        (settings.width * settings.height / 2 + settings.width / 2) as usize;
                    let luma = i32::from(map.as_slice()[middle]);
                    drop(map);
                    pipeline.set_state(gst::State::Null).unwrap();
                    luma
                };
                assert_eq!(luma(""), full);
                let sent = luma(&format!(
                    "{} ! videoconvert ! videoscale \
                     ! video/x-raw,format=I420,width={},height={height},colorimetry={}",
                    through_rgb(&settings),
                    settings.width,
                    limited_range(height)
                ));
                // Between two standards it rounds a little.
                assert!((sent - limited).abs() <= 2, "{height} {pattern}: {sent}");
            }
        }
    }

    /// The screen pipeline with a test picture in place of the screen
    /// produces frames, with keyframes scheduled and on demand.
    #[test]
    fn the_screen_pipeline_produces_frames() {
        gst::init().unwrap();
        for keyframe_secs in [2, 0] {
            let settings = VideoSettings {
                keyframe_secs,
                encoder: EncoderPreference::Cpu,
                ..VideoSettings::default()
            };
            let description = screen_description(&settings, false).replace(
                "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
                "videotestsrc is-live=true name=src",
            );
            assert!(description.contains("videotestsrc"), "{description}");
            let (tx, rx) = std::sync::mpsc::channel();
            let source = VideoSource::start_pipeline_with(
                &description,
                33,
                move |frame: EncodedFrame| {
                    let _ = tx.send(frame.data.len());
                },
                |_| Ok(()),
            )
            .unwrap();
            let first = rx.recv_timeout(Duration::from_secs(300));
            drop(source);
            assert!(
                first.is_ok(),
                "no frame with keyframe_secs={keyframe_secs}: {description}"
            );
        }
    }

    /// With nobody asking, a keyframe still goes out when none has for the
    /// set time; with no such time set, only the first frame is one.
    #[test]
    fn a_keyframe_is_sent_when_none_has_been_for_a_while() {
        gst::init().unwrap();
        let settings = VideoSettings {
            encoder: EncoderPreference::Cpu,
            ..VideoSettings::default()
        };
        let description = screen_description(&settings, false).replace(
            "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
            "videotestsrc is-live=true name=src",
        );
        let count = |gap: Duration| {
            let keyframes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counted = keyframes.clone();
            let source = VideoSource::start_pipeline_with(
                &description,
                33,
                move |frame: EncodedFrame| {
                    if is_keyframe(&frame.data) {
                        counted.fetch_add(1, Ordering::Relaxed);
                    }
                },
                |_| Ok(()),
            )
            .unwrap();
            source.set_keyframe_gap(gap);
            let began = Instant::now();
            let wanted = if gap.is_zero() { 1 } else { 4 };
            crate::until(|| keyframes.load(Ordering::Relaxed) >= wanted);
            // And no more than that come.
            std::thread::sleep(Duration::from_millis(3600).saturating_sub(began.elapsed()));
            drop(source);
            (keyframes.load(Ordering::Relaxed), began.elapsed().as_secs() as usize)
        };
        assert_eq!(count(Duration::ZERO).0, 1);
        let (with_gap, seconds) = count(Duration::from_secs(1));
        assert!((4..=seconds + 2).contains(&with_gap), "expected one a second, got {with_gap} in {seconds} s");
    }

    /// What a screen picture arrives as and what is encoded, colour range
    /// included, can be read from a running capture.
    #[test]
    fn capture_formats_are_reported() {
        gst::init().unwrap();
        let settings = VideoSettings {
            encoder: EncoderPreference::Cpu,
            ..VideoSettings::default()
        };
        let description = screen_description(&settings, false).replace(
            "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
            "videotestsrc is-live=true name=src ! video/x-raw,format=BGRx",
        );
        let source =
            VideoSource::start_pipeline_with(&description, 33, |_: EncodedFrame| {}, |_| Ok(()))
                .unwrap();
        // Known once pictures flow, which takes a while on a busy computer.
        let mut formats = capture_formats(&source.pipeline);
        for _ in 0..3000 {
            if formats.0 != "unknown" && formats.1 != "unknown" {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            formats = capture_formats(&source.pipeline);
        }
        let (captured, encoded) = formats;
        drop(source);
        assert!(captured.starts_with("BGRx"), "{captured}");
        // A screen is sent in limited range, which is what decoders assume.
        assert_eq!(encoded, "I420 1280x720 colorimetry bt709");
        println!("captured: {captured}\nencoded: {encoded}");
    }

    #[test]
    fn the_framerate_follows_the_level_in_steps_within_its_range() {
        assert_eq!(framerate_for(1.0, 15, 30), 30);
        assert_eq!(framerate_for(0.0, 15, 30), 15);
        // Halfway between 15 and 30 is 22.5: the step below it.
        assert_eq!(framerate_for(0.5, 15, 30), 20);
        assert_eq!(framerate_for(0.7, 15, 30), 24);
        // The ends of the range count even when they are not steps.
        assert_eq!(framerate_for(0.0, 12, 50), 12);
        assert_eq!(framerate_for(1.0, 12, 50), 50);
        // No range, no change.
        assert_eq!(framerate_for(0.2, 30, 30), 30);
    }

    #[test]
    fn a_priority_decides_how_soon_the_framerate_gives_way() {
        use AdaptPriority::*;
        for priority in [Balanced, Bitrate, Framerate] {
            assert_eq!(framerate_level(1.0, priority), 1.0);
            assert_eq!(framerate_level(0.0, priority), 0.0);
        }
        assert_eq!(framerate_level(0.75, Balanced), 0.75);
        assert_eq!(framerate_level(0.75, Bitrate), 0.5);
        assert_eq!(framerate_level(0.75, Framerate), 1.0);
        assert_eq!(framerate_level(0.25, Bitrate), 0.0);
        assert_eq!(framerate_level(0.25, Framerate), 0.5);
    }

    /// How far apart in ms the frames of a running capture are meant to be
    /// shown: their own times, which are the same however slowly a busy
    /// computer makes them (and leaves some out, hence the least).
    struct Apart(Arc<Mutex<Vec<u64>>>);

    impl Apart {
        fn of(source: &VideoSource) -> Self {
            let times = Arc::new(Mutex::new(Vec::new()));
            let seen = times.clone();
            let pad = source.pipeline.by_name("sink").unwrap().static_pad("sink").unwrap();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(at) = info.buffer().and_then(|buffer| buffer.pts()) {
                    seen.lock().unwrap().push(at.mseconds());
                }
                gst::PadProbeReturn::Ok
            });
            Self(times)
        }

        /// Of the next thirty frames.
        fn next(&self) -> u64 {
            self.0.lock().unwrap().clear();
            assert!(crate::until(|| self.0.lock().unwrap().len() > 30), "the frames stopped");
            self.0.lock().unwrap().windows(2).map(|pair| pair[1].saturating_sub(pair[0])).min().unwrap()
        }
    }

    impl Apart {
        /// Of thirty frames once they are `wanted` apart: those made before a
        /// change come first, and a slow computer has many of them waiting.
        fn settled(&self, wanted: std::ops::RangeInclusive<u64>) -> u64 {
            let mut apart = 0;
            crate::until(|| {
                apart = self.next();
                wanted.contains(&apart)
            });
            apart
        }
    }

    /// The framerate of a running capture drops and comes back as the
    /// network reports go, and frames keep coming throughout.
    #[test]
    fn the_framerate_adapts_while_encoding() {
        gst::init().unwrap();
        framerate_adapts(false);
        // The hardware encoder too, where there is one.
        if gst::ElementFactory::find("vah264enc").is_some() {
            framerate_adapts(true);
        }
    }

    fn framerate_adapts(hardware: bool) {
        let settings = VideoSettings {
            encoder: EncoderPreference::Cpu,
            fps: 30,
            fps_floor: 10,
            adaptive_bitrate: false,
            ..VideoSettings::default()
        };
        let description = screen_description(&settings, hardware).replace(
            "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
            "videotestsrc is-live=true name=src",
        );
        let frames = Arc::new(Mutex::new(Vec::<u32>::new()));
        let seen = frames.clone();
        let source = VideoSource::start_pipeline_with(
            &description,
            33,
            move |frame: EncodedFrame| seen.lock().unwrap().push(frame.duration_ms),
            |_| Ok(()),
        )
        .unwrap();
        source.adapt(&settings, None);
        let apart = Apart::of(&source);
        let said = |ms: u32| crate::until(|| frames.lock().unwrap().last() == Some(&ms));
        let (full_said, full) = (said(33), apart.settled(31..=36));
        // Heavy loss: the first report takes it two steps down, to 20. More
        // reports change nothing yet: changes are spaced out, since each
        // one costs a keyframe.
        for _ in 0..30 {
            source.network_report(Report { sent: 1000, lost: 100, ..Report::default() });
        }
        let (low_said, low) = (said(50), apart.settled(46..=54));
        drop(source);
        assert!(
            full_said && (31..=36).contains(&full),
            "expected 30 fps, got a frame every {full} ms (hardware: {hardware})"
        );
        assert!(
            low_said && (46..=54).contains(&low),
            "expected 20 fps, got a frame every {low} ms (hardware: {hardware})"
        );
    }

    /// Size, framerate and bitrate change while the capture runs, and the
    /// frames keep coming, the next a whole one at the new size.
    #[test]
    fn a_running_capture_takes_new_settings() {
        gst::init().unwrap();
        for hardware in [false, true] {
            if hardware && gst::ElementFactory::find("vah264enc").is_none() {
                continue;
            }
            let settings = VideoSettings {
                encoder: EncoderPreference::Cpu,
                width: 1280,
                height: 720,
                fps: 30,
                ..VideoSettings::default()
            };
            let description = screen_description(&settings, hardware).replace(
                "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
                "videotestsrc is-live=true name=src",
            );
            let frames = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
            let seen = frames.clone();
            let source = VideoSource::start_pipeline_with(
                &description,
                33,
                move |frame: EncodedFrame| seen.lock().unwrap().push(frame.data),
                |_| Ok(()),
            )
            .unwrap();
            source.adapt(&settings, None);
            let apart = Apart::of(&source);
            assert!(crate::until(|| frames.lock().unwrap().len() > 10));
            source.retune(&VideoSettings {
                width: 854,
                height: 480,
                fps: 15,
                bitrate_kbps: 1000,
                ..settings
            });
            let size = || {
                let caps = source.pipeline.by_name("sink")?.static_pad("sink")?.current_caps()?;
                let encoded = caps.structure(0)?;
                Some((encoded.get::<i32>("width").ok()?, encoded.get::<i32>("height").ok()?))
            };
            crate::until(|| size() == Some((854, 480)));
            let size = size();
            // Past those made at the old framerate.
            apart.settled(62..=71);
            frames.lock().unwrap().clear();
            source.force_keyframe();
            let apart = apart.next();
            let failure = source.failed();
            drop(source);
            let frames = frames.lock().unwrap();
            assert!(failure.is_none(), "{failure:?} (hardware: {hardware})");
            assert!(
                (62..=71).contains(&apart),
                "expected 15 fps, got a frame every {apart} ms (hardware: {hardware})"
            );
            assert_eq!(size, Some((854, 480)), "hardware: {hardware}");
            assert!(frames.iter().any(|frame| is_keyframe(frame)));
        }
    }

    /// What either encoder sends is what a receiver keeps: no SPS it would
    /// edit (which breaks end-to-end encryption), no filler, and keyframes
    /// only when asked for.
    #[test]
    fn what_is_sent_needs_no_editing_by_receivers() {
        gst::init().unwrap();
        // A small picture that hardly changes, and a large busy one.
        for (width, height, pattern) in [
            (1280, 720, "ball"),
            (1920, 1080, "zone-plate kx2=20 ky2=20 kt=3"),
        ] {
            sends_clean_frames(false, width, height, pattern);
            if gst::ElementFactory::find("vah264enc").is_some() {
                sends_clean_frames(true, width, height, pattern);
            }
        }
    }

    fn sends_clean_frames(hardware: bool, width: u32, height: u32, pattern: &str) {
        let settings = VideoSettings {
            width,
            height,
            fps: 30,
            bitrate_kbps: 8000,
            keyframe_secs: 0,
            adaptive_bitrate: false,
            ..VideoSettings::default()
        };
        let description = screen_description(&settings, hardware).replace(
            "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
            &format!("videotestsrc is-live=true pattern={pattern} name=src"),
        );
        let frames = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let seen = frames.clone();
        let source = VideoSource::start_pipeline_with(
            &description,
            33,
            move |frame: EncodedFrame| seen.lock().unwrap().push(frame.data),
            |_| Ok(()),
        )
        .unwrap();
        let keyframes = |frames: &[Vec<u8>]| frames.iter().filter(|f| is_keyframe(f)).count();
        // At least `secs`, and longer until `more` frames came: a busy
        // machine encodes fewer of them a second.
        let run = |secs, more: usize| {
            let wanted = frames.lock().unwrap().len() + more;
            let began = Instant::now();
            std::thread::sleep(Duration::from_secs(secs));
            while frames.lock().unwrap().len() < wanted && began.elapsed() < Duration::from_secs(300) {
                std::thread::sleep(Duration::from_millis(20));
            }
            frames.lock().unwrap().clone()
        };
        let before = run(3, 61);
        source.force_keyframe();
        let asked = run(1, 20);
        source.set_bitrate(settings.bitrate_kbps / 2);
        let after = run(2, 40);
        drop(source);

        assert!(
            before.len() > 60,
            "{} frames (hardware: {hardware})",
            before.len()
        );
        for frame in &after {
            // More slices than this and the frame cannot be encrypted, so
            // it is never sent.
            let slices = kc_voice::rtp::split_nalus(frame)
                .iter()
                .filter(|unit| matches!(unit[0] & 0x1F, 1 | 5))
                .count();
            assert!(
                slices <= kc_voice::dave::MAX_VIDEO_SLICES,
                "{slices} slices in a {height}p frame (hardware: {hardware})"
            );
            assert!(
                kc_voice::dave::video_frame_fits(frame),
                "a {height}p frame of {} bytes cannot be encrypted (hardware: {hardware})",
                frame.len()
            );
            for unit in kc_voice::rtp::split_nalus(frame) {
                let kind = unit[0] & 0x1F;
                assert_ne!(kind, 12, "filler was sent (hardware: {hardware})");
                assert!(
                    kind != 7 || !crate::h264::receivers_rewrite(unit),
                    "receivers would edit this SPS (hardware: {hardware})"
                );
            }
        }
        // One to start with and no more until one is asked for.
        assert_eq!(keyframes(&before), 1, "hardware: {hardware}");
        assert_eq!(keyframes(&asked), 2, "hardware: {hardware}");
        // A new bitrate costs the hardware encoder a keyframe and x264 none,
        // which is why the hardware encoder's changes are spaced out.
        assert_eq!(keyframes(&after) - 2, usize::from(hardware));
    }

    /// Loss report after loss report, x264 follows each with a lower
    /// bitrate; the hardware encoder takes the first and holds, as every
    /// change costs it a keyframe.
    #[test]
    fn a_hardware_encoder_changes_bitrate_less_often() {
        gst::init().unwrap();
        let steps = |hardware: bool| {
            let settings = VideoSettings {
                fps: 30,
                bitrate_kbps: 4000,
                adaptive_bitrate: true,
                ..VideoSettings::default()
            };
            let description = screen_description(&settings, hardware).replace(
                "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
                "videotestsrc is-live=true name=src",
            );
            let source = VideoSource::start_pipeline_with(
                &description,
                33,
                |_: EncodedFrame| {},
                |_| Ok(()),
            )
            .unwrap();
            source.adapt(&settings, None);
            let mut seen = vec![4000];
            for _ in 0..3 {
                source.network_report(Report { sent: 1000, lost: 100, ..Report::default() });
                let kbps = source.adapted().0.unwrap();
                if seen.last() != Some(&kbps) {
                    seen.push(kbps);
                }
            }
            seen.len() - 1
        };
        assert_eq!(steps(false), 3);
        if gst::ElementFactory::find("vah264enc").is_some() {
            assert_eq!(steps(true), 1);
        }
    }

    /// A real PipeWire capture (of a throwaway test source, never a screen
    /// or camera) keeps running through a change of framerate. Needs a
    /// PipeWire session, so it only runs when asked for:
    /// `cargo test -p kc-media pipewire_capture -- --ignored`.
    #[test]
    #[ignore]
    fn pipewire_capture_survives_a_framerate_change() {
        gst::init().unwrap();
        // The test source, as a child process stopped by its own handle.
        let mut provider = std::process::Command::new("gst-launch-1.0")
            .args([
                "-q",
                "videotestsrc",
                "is-live=true",
                "!",
                "video/x-raw,format=BGRx,width=640,height=360,framerate=30/1",
                "!",
                "pipewiresink",
                "mode=provide",
                "stream-properties=props,node.name=kubecord-test-video,media.class=Video/Source",
            ])
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let dump = std::process::Command::new("pw-dump").output().unwrap();
        let graph: serde_json::Value = serde_json::from_slice(&dump.stdout).unwrap();
        let node = graph
            .as_array()
            .unwrap()
            .iter()
            .find(|object| object["info"]["props"]["node.name"] == "kubecord-test-video")
            .and_then(|object| object["id"].as_u64());
        let outcome = node.map(|node| {
            let settings = VideoSettings {
                encoder: EncoderPreference::Cpu,
                width: 640,
                height: 360,
                fps: 30,
                fps_floor: 10,
                adaptive_bitrate: false,
                ..VideoSettings::default()
            };
            let description = screen_description(&settings, false).replace(
                "pipewiresrc name=src",
                &format!("pipewiresrc name=src path={node}"),
            );
            let frames = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let seen = frames.clone();
            let source = VideoSource::start_pipeline_with(
                &description,
                33,
                move |_: EncodedFrame| {
                    seen.fetch_add(1, Ordering::Relaxed);
                },
                |_| Ok(()),
            )
            .unwrap();
            source.adapt(&settings, None);
            std::thread::sleep(Duration::from_secs(2));
            let before = frames.swap(0, Ordering::Relaxed);
            source.network_report(Report { sent: 1000, lost: 100, ..Report::default() });
            std::thread::sleep(Duration::from_millis(1000));
            frames.store(0, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(2));
            let after = frames.load(Ordering::Relaxed);
            // And through new settings: smaller, slower.
            source.retune(&VideoSettings { width: 320, height: 180, fps: 15, ..settings });
            std::thread::sleep(Duration::from_millis(1000));
            frames.store(0, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(2));
            let retuned = frames.load(Ordering::Relaxed);
            println!("frames in 2 s at the new settings (15 fps): {retuned}");
            let failure = source.failure.lock().unwrap().clone();
            drop(source);
            assert!((24..=36).contains(&retuned), "{retuned} frames, {failure:?}");
            (before, after, failure)
        });
        let _ = provider.kill();
        let _ = provider.wait();
        let (before, after, failure) = outcome.expect("the test source did not appear");
        println!("frames in 2 s before the change: {before}, after: {after}, error: {failure:?}");
        // About 60 at 30, then about 40 after heavy loss (20).
        assert!(
            (52..=64).contains(&before),
            "capture never ran at its full rate: {before}"
        );
        assert!(
            after > 30,
            "capture died at the change: {after} frames, {failure:?}"
        );
    }

    /// A capture that stops producing frames can be told from one that
    /// has not started and one that is running.
    #[test]
    fn a_capture_gone_quiet_is_noticed() {
        gst::init().unwrap();
        let settings = VideoSettings {
            encoder: EncoderPreference::Cpu,
            ..VideoSettings::default()
        };
        // Thirty frames, then nothing more.
        let description = screen_description(&settings, false).replace(
            "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
            "videotestsrc is-live=true num-buffers=30 name=src",
        );
        let source =
            VideoSource::start_pipeline_with(&description, 33, |_: EncodedFrame| {}, |_| Ok(()))
                .unwrap();
        assert_eq!(source.quiet_for(), None);
        // Starting takes longer on a busy computer.
        let until = Instant::now() + Duration::from_secs(300);
        let wait = |quiet: &dyn Fn(Duration) -> bool| {
            while !source.quiet_for().is_some_and(quiet) {
                assert!(Instant::now() < until, "{:?}", source.quiet_for());
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&|quiet| quiet < Duration::from_millis(300));
        // The thirty frames take a second.
        wait(&|quiet| quiet > Duration::from_millis(1200));
    }

    /// The encoder's bitrate can be changed while it runs.
    #[test]
    fn the_bitrate_changes_while_encoding() {
        gst::init().unwrap();
        let settings = VideoSettings {
            encoder: EncoderPreference::Cpu,
            bitrate_kbps: 3000,
            ..VideoSettings::default()
        };
        // Noise does not compress, so the output follows the bitrate.
        let description = screen_description(&settings, false).replace(
            "pipewiresrc name=src do-timestamp=true keepalive-time=1000 resend-last=true",
            "videotestsrc is-live=true pattern=snow name=src",
        );
        // Bytes and frames so far.
        let sent = Arc::new(Mutex::new((0usize, 0usize)));
        let counted = sent.clone();
        let source = VideoSource::start_pipeline_with(
            &description,
            33,
            move |frame: EncodedFrame| {
                let mut sent = counted.lock().unwrap();
                *sent = (sent.0 + frame.data.len(), sent.1 + 1);
            },
            |_| Ok(()),
        )
        .unwrap();
        // The bitrate at the full framerate: a busy machine encodes fewer
        // frames a second, each still of its size.
        let pass = |least: Duration, frames: usize| {
            let (from, began) = (*sent.lock().unwrap(), Instant::now());
            loop {
                std::thread::sleep(Duration::from_millis(20));
                let now = *sent.lock().unwrap();
                let passed = (now.0 - from.0, now.1 - from.1);
                if (began.elapsed() >= least && passed.1 >= frames) || began.elapsed() > Duration::from_secs(300) {
                    return passed;
                }
            }
        };
        let measure = |seconds: u64| {
            pass(Duration::from_millis(700), 20);
            let (bytes, frames) = pass(Duration::from_secs(seconds), 40);
            bytes * 8 / 1000 * settings.fps as usize / frames.max(1)
        };
        let high = measure(2);
        source.set_bitrate(600);
        let low = measure(2);
        drop(source);
        assert!(high > 2000, "expected about 3000 kbit/s, got {high}");
        assert!(
            low < 1000,
            "expected about 600 kbit/s after the change, got {low}"
        );
    }

    #[test]
    fn camera_formats_are_tried_best_first() {
        let mut settings = VideoSettings::default();
        let auto = camera_inputs(&settings);
        assert!(auto[0].contains("image/jpeg,width=1280,height=720,framerate=30/1"));
        assert_eq!(auto.last().unwrap(), "capsfilter caps=video/x-raw");
        settings.camera_format = CameraFormat::Mjpeg;
        assert!(
            camera_inputs(&settings)
                .iter()
                .all(|input| input.contains("image/jpeg"))
        );
        settings.camera_format = CameraFormat::Raw;
        assert!(
            camera_inputs(&settings)
                .iter()
                .all(|input| input.contains("video/x-raw"))
        );
    }

    #[test]
    fn a_frame_tap_can_be_redirected_while_running() {
        let frame = || EncodedFrame {
            data: vec![0, 0, 0, 1],
            duration_ms: 33,
        };
        let tap = FrameTap::default();
        let mut capture = tap.sink();
        let preview = Arc::new(Mutex::new(0));
        let stream = Arc::new(Mutex::new(0));

        let seen = preview.clone();
        tap.set(move |_| *seen.lock().unwrap() += 1);
        capture(frame());
        // Handed over: nothing goes anywhere until the stream takes it.
        tap.clear();
        capture(frame());
        let seen = stream.clone();
        tap.set(move |_| *seen.lock().unwrap() += 1);
        capture(frame());
        capture(frame());

        assert_eq!(*preview.lock().unwrap(), 1);
        assert_eq!(*stream.lock().unwrap(), 2);
    }

    #[test]
    fn required_elements_are_installed() {
        gst::init().unwrap();
        for name in [
            "videotestsrc",
            "x264enc",
            "h264parse",
            "avdec_h264",
            "appsink",
        ] {
            assert!(
                gst::ElementFactory::find(name).is_some(),
                "missing gstreamer element {name}"
            );
        }
    }

    #[test]
    fn encodes_a_test_pattern() {
        gst::init().unwrap();
        let element = gst::parse::launch(
            "videotestsrc num-buffers=5 \
             ! video/x-raw,width=320,height=240,framerate=30/1 \
             ! videoconvert ! videoscale ! videorate skip-to-first=true \
             ! video/x-raw,format=I420,width=320,height=240,framerate=30/1 \
             ! x264enc tune=zerolatency speed-preset=ultrafast bitrate=500 key-int-max=30 bframes=0 \
             ! h264parse config-interval=-1 \
             ! video/x-h264,stream-format=byte-stream,alignment=au \
             ! appsink name=sink sync=false",
        )
        .unwrap();
        let pipeline = element.downcast::<gst::Pipeline>().unwrap();
        let appsink = pipeline
            .by_name("sink")
            .and_then(|element| element.downcast::<gstreamer_app::AppSink>().ok())
            .unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();

        let mut frames = 0;
        while frames < 5 {
            let Some(sample) = appsink.try_pull_sample(gst::ClockTime::from_seconds(2)) else {
                break;
            };
            if let Some(buffer) = sample.buffer()
                && let Ok(map) = buffer.map_readable()
            {
                assert!(!map.as_slice().is_empty());
                frames += 1;
            }
        }
        pipeline.set_state(gst::State::Null).unwrap();
        assert_eq!(frames, 5);
    }

    #[test]
    fn gtk4_paintable_sink_is_present_when_plugin_is_installed() {
        gst::init().unwrap();
        // Provided by gst-plugins-rs; the UI uses it for video tiles.
        let _ = gst::ElementFactory::find("gtk4paintablesink");
    }
}
