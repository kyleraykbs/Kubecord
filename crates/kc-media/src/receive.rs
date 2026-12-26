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

/// What the thread that brings a failed playback back is told.
#[cfg(not(windows))]
enum Playback {
    Failed(String),
    Over,
}

/// Starts `pipeline` again whenever it fails: the output was taken away or
/// the sound server restarted. Without it nobody was heard again until the
/// call was joined anew. (On Windows the output watch does this.)
#[cfg(not(windows))]
fn keep_playing(pipeline: &gst::Pipeline, frames: Arc<std::sync::atomic::AtomicU64>) -> std::sync::mpsc::Sender<Playback> {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(bus) = pipeline.bus() {
        let tx = tx.clone();
        bus.set_sync_handler(move |_, message| {
            if let gst::MessageView::Error(error) = message.view() {
                let _ = tx.send(Playback::Failed(format!("{} ({:?})", error.error(), error.debug())));
            }
            // Nothing else reads this bus.
            gst::BusSyncReply::Drop
        });
    }
    let pipeline = pipeline.downgrade();
    std::thread::spawn(move || {
        while let Ok(Playback::Failed(error)) = rx.recv() {
            tracing::warn!(error, "playback failed; trying again until it works");
            let mut delay = Duration::from_millis(500);
            loop {
                // Pausing also lets a failure's further messages come in.
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_secs(5));
                loop {
                    match rx.try_recv() {
                        Ok(Playback::Over) => return,
                        Ok(Playback::Failed(_)) => {}
                        Err(_) => break,
                    }
                }
                let Some(pipeline) = pipeline.upgrade() else {
                    return;
                };
                let _ = pipeline.set_state(gst::State::Null);
                // The clock starts over with the pipeline, and so must the
                // times on the sound, or it would wait to be played.
                frames.store(0, std::sync::atomic::Ordering::Relaxed);
                if pipeline.set_state(gst::State::Playing).is_err() {
                    continue;
                }
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(Playback::Failed(_)) => {}
                    Ok(Playback::Over) | Err(RecvTimeoutError::Disconnected) => {
                        // Ended while it was being started again here.
                        let _ = pipeline.set_state(gst::State::Null);
                        return;
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                }
            }
            tracing::info!("playback works again");
        }
    });
    tx
}

/// Plays a stream that is generated on demand. The sound device's own clock
/// decides when the next frame is needed, so playback cannot drift against it
/// the way a timer would.
pub(crate) struct Output {
    /// Keeps the sound on an output that is there.
    #[cfg(windows)]
    _watch: Option<crate::windows::endpoints::Watch>,
    pipeline: gst::Pipeline,
    /// Tells the thread that brings a failed playback back to stop.
    #[cfg(not(windows))]
    failed: std::sync::mpsc::Sender<Playback>,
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
        let frames = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let counted = frames.clone();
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
                        let frames = counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        buffer.set_pts(frame_duration * frames);
                        buffer.set_duration(frame_duration);
                    }
                    let _ = appsrc.push_buffer(buffer);
                })
                .build(),
        );

        #[cfg(not(windows))]
        let failed = keep_playing(&pipeline, frames);
        if let Err(error) = pipeline.set_state(gst::State::Playing) {
            #[cfg(not(windows))]
            let _ = failed.send(Playback::Over);
            let _ = pipeline.set_state(gst::State::Null);
            return Err(Error::Message(format!("playback state: {error}")));
        }
        Ok(Self {
            #[cfg(not(windows))]
            failed,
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
        #[cfg(not(windows))]
        let _ = self.failed.send(Playback::Over);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a sound server of its own, which it stops and starts again:
    /// `scripts/with-own-sound cargo test -p kc-media sound_server -- --ignored`.
    #[test]
    #[ignore]
    fn playback_comes_back_after_the_sound_server_restarts() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::time::{Duration, Instant};

        let restart = std::env::var("KUBECORD_TEST_RESTART_SOUND").expect("the command that restarts the server");
        let asked = Arc::new(AtomicU32::new(0));
        let counted = asked.clone();
        let _output = Output::start(move || {
            counted.fetch_add(1, Ordering::Relaxed);
            vec![0; FRAME_INTERLEAVED]
        })
        .unwrap();
        let mic = Arc::new(AtomicU32::new(0));
        let heard = mic.clone();
        let _capture = crate::audio::Capture::start(move |_| {
            heard.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();
        let both_run = |what: &str| {
            let started = Instant::now();
            loop {
                let before = (asked.load(Ordering::Relaxed), mic.load(Ordering::Relaxed));
                std::thread::sleep(Duration::from_secs(1));
                let after = (asked.load(Ordering::Relaxed), mic.load(Ordering::Relaxed));
                println!("{what}: frames played {}, recorded {}", after.0 - before.0, after.1 - before.1);
                if after.0 - before.0 > 25 && after.1 - before.1 > 25 {
                    return;
                }
                assert!(started.elapsed() < Duration::from_secs(20), "{what}: no sound");
            }
        };
        both_run("at first");
        assert!(std::process::Command::new("sh").args(["-c", &restart]).status().unwrap().success());
        both_run("after the restart");
    }
}
