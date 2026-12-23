//! The graphics card's H.264 encoders. Which of them exist depends on the
//! card and its driver, and so do their settings, so each is tried on a
//! test picture before it gets a call: one that fails, or whose frames
//! Discord's encryption could not carry, is passed over for the next.

use std::sync::OnceLock;

use super::*;

/// Best first. The last is whatever encoder the card's driver registers
/// with Windows itself.
pub(crate) const HARDWARE: [&str; 4] = ["nvd3d11h264enc", "amfh264enc", "qsvh264enc", "mfh264enc"];

const TRIAL_WAIT: Duration = Duration::from_secs(4);

/// How an encoder is set up. Settings a card lacks are left out.
fn wanted(element: &str, settings: &VideoSettings) -> Vec<(&'static str, String)> {
    let distance = keyframe_distance(settings);
    let bitrate = ("bitrate", settings.bitrate_kbps.to_string());
    let slices = HARDWARE_SLICES.to_string();
    let mut wanted = match element {
        "nvd3d11h264enc" => vec![
            ("preset", "p4".to_owned()),
            ("tune", "ultra-low-latency".to_owned()),
            ("zerolatency", "true".to_owned()),
            ("rc-mode", "cbr".to_owned()),
            // -1 is a keyframe only when one is asked for.
            ("gop-size", if settings.keyframe_secs == 0 { "-1".to_owned() } else { distance.to_string() }),
            ("bframes", "0".to_owned()),
            ("aud", "false".to_owned()),
            ("num-slices", slices),
        ],
        "amfh264enc" => vec![
            ("usage", "ultra-low-latency".to_owned()),
            ("preset", "speed".to_owned()),
            ("rate-control", "cbr".to_owned()),
            ("gop-size", distance.min(1000).to_string()),
            ("b-frames", "0".to_owned()),
            ("aud", "false".to_owned()),
        ],
        "qsvh264enc" => vec![
            ("low-latency", "true".to_owned()),
            ("target-usage", "7".to_owned()),
            ("rate-control", "cbr".to_owned()),
            // The most its 16 bits hold, which it takes as "no end".
            ("gop-size", distance.min(65535).to_string()),
            ("b-frames", "0".to_owned()),
            ("ref-frames", "1".to_owned()),
            ("disable-hrd-conformance", "true".to_owned()),
            ("num-slice", slices),
        ],
        "mfh264enc" => vec![
            ("low-latency", "true".to_owned()),
            ("rc-mode", "cbr".to_owned()),
            ("quality-vs-speed", "0".to_owned()),
            ("gop-size", distance.to_string()),
            ("bframes", "0".to_owned()),
            ("ref", "1".to_owned()),
        ],
        _ => return Vec::new(),
    };
    wanted.push(bitrate);
    wanted
}

/// Sets the hardware encoder in `pipeline` up; does nothing with x264,
/// whose settings are in its launch line.
pub(super) fn configure(pipeline: &gst::Pipeline, settings: &VideoSettings) {
    let Some(encoder) = pipeline.by_name("enc") else {
        return;
    };
    let element = encoder.factory().map(|factory| factory.name().to_string()).unwrap_or_default();
    for (name, value) in wanted(&element, settings) {
        if let Err(reason) = set(&encoder, name, &value) {
            tracing::info!(element, setting = name, value, reason, "encoder setting left out");
        }
    }
}

fn set(encoder: &gst::Element, name: &str, value: &str) -> std::result::Result<(), &'static str> {
    let spec = encoder.find_property(name).ok_or("this card has no such setting")?;
    let mut value = glib::Value::deserialize(value, spec.value_type()).map_err(|_| "not a value it knows")?;
    // Numbers go into the setting's range: outside it they are refused.
    if let (Some(range), Ok(number)) = (spec.downcast_ref::<glib::ParamSpecInt>(), value.get::<i32>()) {
        value = number.clamp(range.minimum(), range.maximum()).to_value();
    } else if let (Some(range), Ok(number)) = (spec.downcast_ref::<glib::ParamSpecUInt>(), value.get::<u32>()) {
        value = number.clamp(range.minimum(), range.maximum()).to_value();
    }
    encoder.set_property_from_value(name, &value);
    Ok(())
}

/// The hardware encoder that works here, found once.
pub(super) fn hardware() -> Option<&'static str> {
    static WORKING: OnceLock<Option<&'static str>> = OnceLock::new();
    *WORKING.get_or_init(|| {
        // Tried at the start, away from this process (see `startup`).
        if crate::windows::startup::tried_for_sure(HARDWARE[0]).is_some() {
            let working = HARDWARE
                .into_iter()
                .find(|element| crate::windows::startup::tried_for_sure(element) == Some(true));
            tracing::info!(encoder = working.unwrap_or("x264enc, on the processor"), "encoder chosen");
            return working;
        }
        let working = HARDWARE.into_iter().find(|element| match trial(element) {
            Ok(took) => {
                tracing::info!(element, first_frame_ms = took.as_millis(), "hardware encoder works");
                true
            }
            Err(reason) => {
                tracing::info!(element, reason, "hardware encoder not used");
                false
            }
        });
        if working.is_none() {
            tracing::info!("no hardware encoder; encoding on the processor");
        }
        working
    })
}

/// Encodes a moving test picture; how long the first frame took, or what
/// is wrong with the encoder.
pub(crate) fn trial(element: &str) -> std::result::Result<Duration, String> {
    there(element)?;
    let settings = VideoSettings::default();
    trial_of(element, &settings)
}

/// Whether this computer has `element`, or why it is of no use.
pub(crate) fn there(element: &str) -> std::result::Result<(), String> {
    let factory = gst::ElementFactory::find(element).ok_or("not on this computer")?;
    // Media Foundation's software encoder is no better than x264.
    if element == "mfh264enc" && !factory.metadata("klass").is_some_and(|class| class.contains("Hardware")) {
        return Err("only Windows' software encoder is there".to_owned());
    }
    Ok(())
}

pub(super) fn trial_of(encoder: &str, settings: &VideoSettings) -> std::result::Result<Duration, String> {
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc is-live=true pattern=ball ! video/x-raw,format=NV12,width={},height={},framerate={}/1 \
         ! {encoder} name=enc {PARSED} ! appsink name=sink sync=false",
        settings.width, settings.height, settings.fps
    ))
    .map_err(|error| error.to_string())?
    .downcast::<gst::Pipeline>()
    .map_err(|_| "not a pipeline")?;
    configure(&pipeline, settings);
    let sink = pipeline
        .by_name("sink")
        .and_then(|sink| sink.downcast::<gstreamer_app::AppSink>().ok())
        .ok_or("no sink")?;
    let result = judge(&pipeline, &sink);
    let _ = pipeline.set_state(gst::State::Null);
    result
}

fn judge(pipeline: &gst::Pipeline, sink: &gstreamer_app::AppSink) -> std::result::Result<Duration, String> {
    let started = Instant::now();
    if pipeline.set_state(gst::State::Playing).is_err() {
        return Err(error_of(pipeline).unwrap_or_else(|| "it would not start".to_owned()));
    }
    let mut first = None;
    let mut asked = false;
    for index in 0..30 {
        let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(TRIAL_WAIT.as_millis() as u64)) else {
            return Err(error_of(pipeline).unwrap_or_else(|| "no frame in 4 s".to_owned()));
        };
        first.get_or_insert_with(|| started.elapsed());
        let map = sample.buffer().and_then(|buffer| buffer.map_readable().ok()).ok_or("an unreadable frame")?;
        let frame = crate::h264::conform(map.as_slice());
        if index == 0 && !is_keyframe(&frame) {
            return Err("its first frame is no keyframe".to_owned());
        }
        if !kc_voice::dave::video_frame_fits(&frame) {
            return Err(format!("a frame of {} bytes cannot be encrypted", frame.len()));
        }
        if index == 5 {
            send_keyframe_request(pipeline);
        }
        asked |= index > 5 && is_keyframe(&frame);
        if asked {
            return Ok(first.unwrap_or_default());
        }
    }
    // Viewers who join or lose a packet would wait for good.
    Err("it makes no keyframe when asked".to_owned())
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
