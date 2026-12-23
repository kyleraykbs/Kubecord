//! Capturing a screen, a window or a camera on Windows.

use std::sync::Arc;

use super::*;
use crate::elements::quoted;

#[path = "encoders.rs"]
mod encoders;

pub(crate) use encoders::{HARDWARE as HARDWARE_ENCODERS, error_of, there, trial as try_encoder};

/// From the encoder to the frames that are sent.
const PARSED: &str = "! h264parse config-interval=-1 \
     ! capsfilter caps=video/x-h264,profile=constrained-baseline,stream-format=byte-stream,alignment=au";

/// How long a capture gets to show its first picture.
const CAPTURE_WAIT: Duration = Duration::from_secs(3);

/// The least a screen is grabbed at. The source cannot change its rate once
/// it runs and the stream's framerate can, up to the 60 most streams stay in.
const GRAB_FPS: u32 = 60;

/// A way to grab the screen.
#[derive(Clone, Debug)]
struct Grab {
    /// For the log.
    name: &'static str,
    source: String,
    /// Scaled and converted by the graphics card.
    on_card: bool,
}

const ON_CARD: &str = "video/x-raw(memory:D3D11Memory)";

impl Grab {
    /// Up to raw video of the wanted rate; the picture stays where it is.
    fn paced(&self, settings: &VideoSettings) -> String {
        let memory = if self.on_card { ON_CARD } else { "video/x-raw" };
        format!(
            "{source} ! capsfilter caps=\"{memory},framerate={grab}/1\" \
             ! videorate name=pace skip-to-first=true \
             ! capsfilter name=rate caps=\"{memory},framerate={fps}/1\"",
            source = self.source,
            grab = settings.fps.max(GRAB_FPS),
            fps = settings.fps,
        )
    }

    /// Up to a picture an encoder takes.
    fn converted(&self, settings: &VideoSettings) -> String {
        let size = format!("format=NV12,width={},height={}", settings.width, settings.height);
        let convert = if self.on_card {
            format!(
                "d3d11convert add-borders=true ! capsfilter name=size caps=\"{ON_CARD},{size}\" ! d3d11download"
            )
        } else {
            format!("videoconvert ! videoscale add-borders=true ! capsfilter name=size caps=\"video/x-raw,{size}\"")
        };
        format!(
            "{paced} ! queue max-size-buffers=4{leaky} ! {convert}",
            paced = self.paced(settings),
            leaky = queue_properties(settings),
        )
    }

    fn description(&self, settings: &VideoSettings, encoder: &str) -> String {
        format!(
            "{} ! {encoder} {PARSED} ! appsink name=sink sync=false max-buffers=8 drop=true",
            self.converted(settings)
        )
    }

    /// Whether a converted picture comes out, and if not, why. A card may
    /// grab the screen and still not convert it.
    fn probe(&self, settings: &VideoSettings) -> std::result::Result<Duration, String> {
        let pipeline = gst::parse::launch(&format!(
            "{} ! appsink name=sink sync=false max-buffers=1 drop=true",
            self.converted(settings)
        ))
        .map_err(|error| error.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "not a pipeline")?;
        let sink = pipeline
            .by_name("sink")
            .and_then(|sink| sink.downcast::<gstreamer_app::AppSink>().ok())
            .ok_or("no sink")?;
        let started = Instant::now();
        let shown = pipeline.set_state(gst::State::Playing).is_ok()
            && sink
                .try_pull_sample(gst::ClockTime::from_mseconds(CAPTURE_WAIT.as_millis() as u64))
                .is_some();
        let result = if shown {
            Ok(started.elapsed())
        } else {
            Err(encoders::error_of(&pipeline).unwrap_or_else(|| "no picture in 3 s".to_owned()))
        };
        let _ = pipeline.set_state(gst::State::Null);
        result
    }
}

/// The ways to grab `surface`, best first.
fn grabs(surface: &crate::portal::Surface) -> Vec<Grab> {
    let common = "do-timestamp=true show-cursor=true";
    // Windows Graphics Capture sees windows that others cover. It needs
    // Windows 10 1903, and the source has its settings only there.
    let graphics_capture = gst::ElementFactory::make("d3d11screencapturesrc")
        .build()
        .is_ok_and(|source| source.find_property("window-handle").is_some());
    let handle = surface.handle;
    let mut sources = Vec::new();
    if !surface.window {
        // Desktop duplication draws no border around the screen.
        sources.push((
            "desktop duplication",
            format!("d3d11screencapturesrc name=src {common} monitor-handle={handle}"),
        ));
    }
    if graphics_capture {
        let target = if surface.window { "window-handle" } else { "monitor-handle" };
        sources.push((
            "Windows Graphics Capture",
            format!("d3d11screencapturesrc name=src {common} capture-api=wgc show-border=false {target}={handle}"),
        ));
    }
    sources
        .into_iter()
        .flat_map(|(name, source)| {
            [true, false].map(|on_card| Grab {
                name,
                source: source.clone(),
                on_card,
            })
        })
        .collect()
}

/// The encoders to try, best first.
fn encoder_choices(settings: &VideoSettings) -> Vec<String> {
    let hardware = (settings.encoder == EncoderPreference::Auto)
        .then(encoders::hardware)
        .flatten()
        .map(|element| format!("{element} name=enc"));
    hardware.into_iter().chain([encoder_chain(settings, false)]).collect()
}

fn element_of(chain: &str) -> &str {
    chain.split_whitespace().next().unwrap_or(chain)
}

impl VideoSource {
    /// Captures the chosen screen or window.
    pub fn screen(
        screen: crate::portal::ScreenCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        crate::init()?;
        let kind = if screen.surface.window { "window" } else { "screen" };
        let grabs = grabs(&screen.surface);
        if grabs.is_empty() {
            return Err(Error::Message("sharing one window needs Windows 10 version 1903 or newer".into()));
        }
        let mut problem = String::new();
        let grab = grabs.into_iter().find(|grab| match grab.probe(&settings) {
            Ok(took) => {
                tracing::info!(
                    kind,
                    capture = grab.name,
                    on_card = grab.on_card,
                    first_picture_ms = took.as_millis(),
                    "screen capture works"
                );
                true
            }
            Err(reason) => {
                tracing::warn!(kind, capture = grab.name, on_card = grab.on_card, reason, "screen capture failed");
                problem = reason;
                false
            }
        });
        let grab = grab.ok_or_else(|| Error::Message(format!("the {kind} could not be captured: {problem}")))?;
        let lines = encoder_choices(&settings)
            .into_iter()
            .map(|encoder| (element_of(&encoder).to_owned(), grab.description(&settings, &encoder)))
            .collect();
        let mut started = Self::start_first(lines, &settings, on_frame)?;
        started._portal = Some(screen);
        Ok(started)
    }

    /// Starts the first of `lines` (each with its encoder's name) that
    /// delivers a frame.
    fn start_first(
        lines: Vec<(String, String)>,
        settings: &VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        let on_frame = Arc::new(std::sync::Mutex::new(on_frame));
        let mut problem = None;
        for (encoder, line) in lines {
            let on_frame = on_frame.clone();
            let deliver = move |frame| {
                if let Ok(mut on_frame) = on_frame.lock() {
                    on_frame(frame);
                }
            };
            let started = Self::start_pipeline_with(&line, 1000 / settings.fps.max(1), deliver, |pipeline| {
                encoders::configure(pipeline, settings);
                Ok(())
            })
            .map_err(StartFailure::Refused)
            .and_then(|source| source.wait_for_first_frame(CAPTURE_WAIT).map(|()| source));
            let error = match started {
                Ok(source) => {
                    tracing::info!(
                        encoder,
                        width = settings.width,
                        height = settings.height,
                        fps = settings.fps,
                        kbps = settings.bitrate_kbps,
                        "capture running"
                    );
                    return Ok(source);
                }
                Err(StartFailure::Refused(error)) => error,
                Err(StartFailure::Silent) => Error::Message("no frame in 3 s".into()),
            };
            tracing::warn!(encoder, %error, "capture did not start with this encoder");
            problem = Some(error);
        }
        Err(problem.unwrap_or_else(|| Error::Message("no encoder".into())))
    }

    /// Captures the chosen camera, in the best format it delivers.
    pub fn camera_portal(
        camera: crate::portal::CameraCast,
        settings: VideoSettings,
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        crate::init()?;
        let device = camera
            .device_path
            .as_deref()
            .map(|path| format!(" device-path={}", quoted(path)))
            .unwrap_or_default();
        let on_frame = Arc::new(std::sync::Mutex::new(on_frame));
        let inputs = camera_inputs(&settings);
        let encoders = encoder_choices(&settings);
        let last = inputs.len() - 1;
        let mut problem = None;
        let mut silent = false;
        for (index, input) in inputs.iter().enumerate() {
            // A camera that took a format and delivered nothing is then
            // taken as it comes, so a dead one costs the wait only once.
            if silent && index < last {
                continue;
            }
            for encoder in &encoders {
                let element = element_of(encoder);
                let format = if element == encoder_element() { "I420" } else { "NV12" };
                let line = format!(
                    "mfvideosrc name=src do-timestamp=true{device} ! {input}{} ! {}",
                    through_rgb(&settings),
                    pipeline_downstream_with(&settings, format, encoder)
                );
                let on_frame = on_frame.clone();
                let deliver = move |frame| {
                    if let Ok(mut on_frame) = on_frame.lock() {
                        on_frame(frame);
                    }
                };
                let started = Self::start_pipeline_with(&line, 1000 / settings.fps.max(1), deliver, |pipeline| {
                    guard_mjpeg(pipeline);
                    encoders::configure(pipeline, &settings);
                    Ok(())
                })
                .map_err(StartFailure::Refused)
                .and_then(|source| source.wait_for_first_frame(CAMERA_FORMAT_WAIT).map(|()| source));
                match started {
                    Ok(mut source) => {
                        tracing::info!(input, encoder = element, "camera running");
                        source._camera = Some(camera);
                        return Ok(source);
                    }
                    Err(StartFailure::Refused(error)) => {
                        tracing::info!(input, encoder = element, %error, "camera format refused");
                        problem = Some(error);
                    }
                    Err(StartFailure::Silent) => {
                        tracing::warn!(input, encoder = element, "the camera took the format but sent nothing");
                        silent = true;
                        problem = Some(Error::Message("the camera sends no picture; another program may be using it".into()));
                        break;
                    }
                }
            }
        }
        Err(problem.unwrap_or_else(|| Error::Message("the camera could not be opened".into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The trial accepts an encoder known to work, and says what is wrong
    /// with one that is not there.
    #[test]
    fn encoders_are_tried_before_they_are_used() {
        gst::init().unwrap();
        let settings = VideoSettings::default();
        let x264 = encoder_chain(&settings, false).replace(" name=enc", "");
        encoders::trial_of(&x264, &settings).unwrap();
        assert!(encoders::trial("nosuchenc").is_err());
        assert!(encoder_choices(&settings).last().unwrap().starts_with("x264enc"));
    }

    /// The whole line for a screen, with a moving test picture in place of
    /// the screen. The card's half needs Direct3D shaders, which Wine lacks:
    /// there it must be turned down, so that the processor's half is used.
    #[test]
    fn a_picture_is_scaled_encoded_and_changed_while_running() {
        gst::init().unwrap();
        let test = "videotestsrc is-live=true pattern=ball ! video/x-raw,format=BGRA";
        let settings = VideoSettings {
            width: 640,
            height: 360,
            adaptive_bitrate: false,
            ..VideoSettings::default()
        };
        let ways = [(true, format!("{test} ! d3d11upload")), (false, test.to_owned())];
        for (on_card, source) in ways {
            let grab = Grab {
                name: "test",
                source,
                on_card,
            };
            if let Err(reason) = grab.probe(&settings) {
                assert!(on_card, "the processor cannot convert: {reason}");
                eprintln!("the card does not convert here: {reason}");
                continue;
            }
            let frames = Arc::new(Mutex::new(Vec::new()));
            let seen = frames.clone();
            let line = grab.description(&settings, &encoder_chain(&settings, false));
            let source = VideoSource::start_first(
                vec![("x264enc".to_owned(), line)],
                &settings,
                move |frame: EncodedFrame| seen.lock().unwrap().push(frame.data),
            )
            .unwrap();
            source.retune(&VideoSettings {
                width: 1280,
                height: 720,
                fps: 15,
                ..settings.clone()
            });
            let before = frames.lock().unwrap().len();
            std::thread::sleep(Duration::from_secs(2));
            let after = frames.lock().unwrap().len();
            assert!(source.failed().is_none(), "{:?}", source.failed());
            assert!(after > before + 10, "{} frames after the change", after - before);
        }
    }
}
