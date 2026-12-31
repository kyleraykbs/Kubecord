//! Echo cancellation, noise suppression and automatic gain from WebRTC's
//! audio processing, called directly (the `webrtc-apm` feature).
//!
//! GStreamer's `webrtcdsp` wraps the same library, but lines the speakers'
//! sound up with the microphone through timestamps and a probe element,
//! and on a measured echo it cancelled nothing (see
//! `processing::tests::echo_is_cancelled`). Here Kubecord hands the library
//! exactly what it is about to play ([`render`], from the call's mixer)
//! and every microphone frame ([`capture`]) itself, and the library's own
//! delay estimation does the rest: the same simulated echo drops by about
//! 18 dB (`tests/webrtc_apm_echo.rs`).
//!
//! One processor serves the whole process, made when first needed and
//! reconfigured when the settings change. The microphone is one channel, or
//! two when it is sent in stereo; the call's mix is downmixed for the
//! canceller to listen to.

use std::sync::Arc;

use parking_lot::Mutex;
use webrtc_audio_processing::{Processor, config};

use crate::processing::{VoiceProcessing, WebRtcLevel};

const RATE: u32 = 48_000;
/// Samples per channel in the library's 10 ms frame.
const HALF: usize = 480;

struct Apm {
    /// `None` while the settings ask for nothing.
    processor: Option<Arc<Processor>>,
    /// The settings it was set up for: (noise, echo, gain, one channel).
    settings: (Option<WebRtcLevel>, bool, bool, bool),
    /// Kept across settings that ask for nothing, to be reused.
    spare: Option<Arc<Processor>>,
}

static APM: Mutex<Option<Apm>> = Mutex::new(None);

/// What the library is asked to do for `settings`: `None` when nothing.
fn config_for(settings: &VoiceProcessing, mono: bool) -> Option<config::Config> {
    // The neural networks come after it (`kc_audio::denoise`).
    let noise = settings.webrtc_level().map(|level| match level {
        WebRtcLevel::Low => config::NoiseSuppressionLevel::Low,
        WebRtcLevel::Moderate => config::NoiseSuppressionLevel::Moderate,
        WebRtcLevel::High => config::NoiseSuppressionLevel::High,
        WebRtcLevel::VeryHigh => config::NoiseSuppressionLevel::VeryHigh,
    });
    if !settings.echo_cancellation && noise.is_none() && !settings.auto_gain {
        return None;
    }
    Some(config::Config {
        pipeline: config::Pipeline { multi_channel_capture: !mono, ..Default::default() },
        high_pass_filter: Some(config::HighPassFilter::default()),
        echo_canceller: settings.echo_cancellation.then(config::EchoCanceller::default),
        noise_suppression: noise.map(|level| config::NoiseSuppression {
            level,
            ..Default::default()
        }),
        gain_controller: settings
            .auto_gain
            .then(|| config::GainController::GainController2(Default::default())),
        ..Default::default()
    })
}

/// The processor for the current settings, if they ask for any. Set up
/// again only when the settings that matter to it change.
fn processor() -> Option<Arc<Processor>> {
    let settings = crate::processing::current();
    let mono = kc_audio::send::mono();
    let key = (settings.webrtc_level(), settings.echo_cancellation, settings.auto_gain, mono);
    let mut apm = APM.lock();
    if let Some(current) = apm.as_ref()
        && current.settings == key
    {
        return current.processor.clone();
    }
    let spare = apm.take().and_then(|old| old.processor.or(old.spare));
    let processor = match config_for(&settings, mono) {
        None => None,
        Some(config) => {
            let processor = match spare.clone() {
                Some(processor) => Some(processor),
                None => match Processor::new(RATE) {
                    Ok(processor) => Some(Arc::new(processor)),
                    Err(error) => {
                        tracing::warn!(?error, "WebRTC audio processing could not start");
                        None
                    }
                },
            };
            if let Some(processor) = &processor {
                processor.set_config(config);
            }
            processor
        }
    };
    tracing::info!(
        echo = settings.echo_cancellation,
        noise = ?settings.noise_suppression,
        gain = settings.auto_gain,
        running = processor.is_some(),
        "WebRTC audio processing set up"
    );
    *apm = Some(Apm {
        processor: processor.clone(),
        settings: key,
        spare,
    });
    processor
}

/// A 20 ms interleaved stereo frame of the call, as it is about to play:
/// what echo cancellation listens for in the microphone.
pub(crate) fn render(frame: &[i16]) {
    let Some(processor) = processor() else {
        return;
    };
    if !crate::processing::current().echo_cancellation {
        return;
    }
    for half in frame.as_chunks::<{ HALF * 2 }>().0 {
        let mut mono: Vec<f32> = half
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[left, right]| (f32::from(*left) + f32::from(*right)) / 65_536.0)
            .collect();
        if let Err(error) = processor.analyze_render_frame([&mut mono[..]]) {
            tracing::debug!(?error, "echo reference rejected");
        }
    }
}

/// Processes a 20 ms interleaved stereo microphone frame in place.
pub(crate) fn capture(frame: &mut [i16]) {
    if let Some(processor) = processor() {
        process(&processor, frame, kc_audio::send::mono());
    }
}

fn process(processor: &Processor, frame: &mut [i16], mono: bool) {
    for half in frame.as_chunks_mut::<{ HALF * 2 }>().0 {
        let side = |side: usize| -> Vec<f32> { half.iter().skip(side).step_by(2).map(|sample| f32::from(*sample) / 32_768.0).collect() };
        let mut sides = if mono { vec![side(0)] } else { vec![side(0), side(1)] };
        if let Err(error) = processor.process_capture_frame(sides.iter_mut()) {
            tracing::debug!(?error, "microphone frame not processed");
            continue;
        }
        let whole = |sample: f32| (sample * 32_768.0).clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
        let (left, right) = (&sides[0], sides.last().unwrap_or(&sides[0]));
        for (pair, (left, right)) in half.as_chunks_mut::<2>().0.iter_mut().zip(left.iter().zip(right)) {
            *pair = [whole(*left), whole(*right)];
        }
    }
}

/// Puts `samples` through a processor of their own, set up for `settings`.
#[cfg(test)]
pub(crate) fn process_all(settings: &VoiceProcessing, samples: &mut [i16]) {
    let processor = Processor::new(RATE).unwrap();
    processor.set_config(config_for(settings, true).unwrap());
    process(&processor, samples, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processing::NoiseSuppression;

    #[test]
    fn left_and_right_stay_apart_in_stereo() {
        let settings = VoiceProcessing {
            auto_gain: false,
            noise_suppression: NoiseSuppression::WebRtc,
            echo_cancellation: true,
            ..VoiceProcessing::default()
        };
        // Speech-like bursts on the left, nothing on the right.
        let mut samples: Vec<i16> = (0..RATE as usize * 2)
            .map(|n| {
                let time = (n / 2) as f32 / RATE as f32;
                let burst = (time * 3.0 * std::f32::consts::TAU).sin().max(0.0);
                if n % 2 == 0 { ((time * 300.0 * std::f32::consts::TAU).sin() * burst * 12_000.0) as i16 } else { 0 }
            })
            .collect();
        let processor = Processor::new(RATE).unwrap();
        processor.set_config(config_for(&settings, false).unwrap());
        process(&processor, &mut samples, false);
        let level = |side: usize| crate::processing::level_db(&samples.iter().skip(side).step_by(2).copied().collect::<Vec<_>>());
        assert!(level(0) > -40.0 && level(0) - level(1) > 20.0, "left {} right {}", level(0), level(1));
    }

    #[test]
    fn only_what_is_asked_for_is_configured() {
        let off = VoiceProcessing::default();
        assert!(config_for(&off, true).is_none());
        let echo = VoiceProcessing {
            echo_cancellation: true,
            ..VoiceProcessing::default()
        };
        let config = config_for(&echo, true).unwrap();
        assert!(config.echo_canceller.is_some());
        assert!(config.noise_suppression.is_none());
        assert!(config.gain_controller.is_none());
        let standard = VoiceProcessing {
            noise_suppression: NoiseSuppression::WebRtc,
            ..VoiceProcessing::default()
        };
        assert!(config_for(&standard, true).unwrap().noise_suppression.is_some());
    }
}
