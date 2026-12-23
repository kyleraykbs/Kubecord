//! Playing received voice: the buffering, decoding and mixing are
//! kc-audio's; here the mix goes to the sound device through GStreamer.

use std::sync::Arc;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSrcCallbacks;
pub use kc_audio::receive::{Buffering, MAX_USER_VOLUME, People, ReceiveStats, buffering, set_buffering};

use crate::error::{Error, Result};

const SAMPLE_RATE: u32 = 48_000;
/// Interleaved stereo samples in a 20 ms frame.
const FRAME_INTERLEAVED: usize = 960 * 2;

/// Plays a stream that is generated on demand. The sound device's own clock
/// decides when the next frame is needed, so playback cannot drift against it
/// the way a timer would.
pub(crate) struct Output {
    /// Keeps the sound on an output that is there.
    #[cfg(windows)]
    _watch: Option<crate::windows::endpoints::Watch>,
    pipeline: gst::Pipeline,
    /// Present while the playback carries the echo probe.
    _probe: Option<crate::processing::EchoProbeGuard>,
}

impl Output {
    pub(crate) fn start(next_frame: impl FnMut() -> Vec<i16> + Send + 'static) -> Result<Self> {
        Self::start_with(next_frame, false)
    }

    /// Plays a call. With `echo_probe`, the playback passes through the
    /// probe echo cancellation listens to (see [`crate::processing`]).
    pub(crate) fn start_with(
        mut next_frame: impl FnMut() -> Vec<i16> + Send + 'static,
        echo_probe: bool,
    ) -> Result<Self> {
        crate::init()?;

        // A short device buffer keeps the delay low; the jitter buffer, not
        // the sink, is what absorbs network timing.
        // The chosen output: an explicit env override, then the configured
        // device, then the default sink.
        let chosen = || {
            std::env::var("KUBECORD_PLAYBACK_DEVICE")
                .ok()
                .filter(|device| !device.is_empty())
                .or_else(crate::devices::output_device)
        };
        let configured = chosen();
        let sink = crate::elements::call_output(configured.as_deref());
        let probe = echo_probe && crate::processing::echo_probe_available();
        let probe_element = if probe {
            format!(
                "webrtcechoprobe name={} ! audioconvert ! ",
                crate::processing::ECHO_PROBE
            )
        } else {
            String::new()
        };
        let element = gst::parse::launch(&format!(
            "appsrc name=src format=time ! audioconvert ! audioresample ! {probe_element}{sink}"
        ))
        .map_err(|error| Error::Message(format!("playback pipeline: {error}")))?;
        let pipeline = element
            .downcast::<gst::Pipeline>()
            .map_err(|_| Error::Message("playback pipeline is not a pipeline".into()))?;
        let appsrc = pipeline
            .by_name("src")
            .and_then(|element| element.downcast::<gstreamer_app::AppSrc>().ok())
            .ok_or_else(|| Error::Message("playback appsrc missing".into()))?;

        let caps = gst::Caps::builder("audio/x-raw")
            .field("format", "S16LE")
            .field("rate", SAMPLE_RATE as i32)
            .field("channels", 2i32)
            .field("layout", "interleaved")
            .build();
        appsrc.set_caps(Some(&caps));
        // Hold at most one frame: the source asks again as soon as the sink
        // has taken it.
        appsrc.set_max_bytes(FRAME_INTERLEAVED as u64 * 2);

        let frame_duration = gst::ClockTime::from_mseconds(20);
        let mut frames: u64 = 0;
        appsrc.set_callbacks(
            AppSrcCallbacks::builder()
                .need_data(move |appsrc, _| {
                    let samples = next_frame();
                    let mut bytes = Vec::with_capacity(samples.len() * 2);
                    for sample in samples {
                        bytes.extend_from_slice(&sample.to_le_bytes());
                    }
                    let mut buffer = gst::Buffer::from_slice(bytes);
                    if let Some(buffer) = buffer.get_mut() {
                        buffer.set_pts(frame_duration * frames);
                        buffer.set_duration(frame_duration);
                    }
                    frames += 1;
                    let _ = appsrc.push_buffer(buffer);
                })
                .build(),
        );

        pipeline
            .set_state(gst::State::Playing)
            .map_err(|error| Error::Message(format!("playback state: {error}")))?;
        Ok(Self {
            #[cfg(windows)]
            _watch: crate::windows::endpoints::watch(
                &pipeline,
                crate::windows::endpoints::Direction::Output,
                chosen,
            ),
            pipeline,
            _probe: probe.then(crate::processing::EchoProbeGuard::new),
        })
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// The receiving half of a call: push packets in as they arrive, and the
/// mixed result plays on the default output.
pub struct RemoteAudio {
    people: Arc<People>,
    _output: Output,
}

impl RemoteAudio {
    pub fn start() -> Result<Self> {
        let people = Arc::new(People::default());
        let source = people.clone();
        let output = Output::start_with(
            move || {
                let frame = source.next_frame();
                // What echo cancellation listens for in the microphone.
                #[cfg(feature = "webrtc-apm")]
                crate::apm::render(&frame);
                frame
            },
            true,
        )?;
        Ok(Self {
            people,
            _output: output,
        })
    }
}

impl std::ops::Deref for RemoteAudio {
    type Target = People;

    fn deref(&self) -> &People {
        &self.people
    }
}
