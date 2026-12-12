//! Echo cancellation from WebRTC's audio processing called directly (the
//! `webrtc-apm` feature): the far end's sound, heard again by the
//! "microphone" 40 ms later and quieter, should all but vanish.
#![cfg(feature = "webrtc-apm")]

use webrtc_audio_processing::{Processor, config};

const RATE: u32 = 48_000;
const FRAME: usize = 480;

/// Noise from a small generator, lightly smoothed (speech-like spectrum).
fn noise(frames: usize) -> Vec<f32> {
    let mut state: u32 = 0x1234_5678;
    let mut last = 0.0f32;
    (0..frames * FRAME)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
            last = 0.7 * last + 0.3 * white;
            last * 0.5
        })
        .collect()
}

fn rms_db(samples: &[f32]) -> f32 {
    let energy: f32 = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    10.0 * energy.max(1e-12).log10()
}

/// The echo left over the last second of five, with or without cancelling.
fn leftover(cancel: bool) -> f32 {
    let frames = 500;
    let far = noise(frames);
    let delay = RATE as usize * 40 / 1000;
    let processor = Processor::new(RATE).unwrap();
    processor.set_config(config::Config {
        echo_canceller: cancel.then(config::EchoCanceller::default),
        ..Default::default()
    });
    let mut out = Vec::new();
    for index in 0..frames {
        let span = index * FRAME..(index + 1) * FRAME;
        let mut render = far[span.clone()].to_vec();
        processor.process_render_frame([&mut render[..]]).unwrap();
        let mut capture: Vec<f32> = span
            .map(|at| if at >= delay { far[at - delay] * 0.3 } else { 0.0 })
            .collect();
        processor.process_capture_frame([&mut capture[..]]).unwrap();
        out.extend_from_slice(&capture);
    }
    rms_db(&out[out.len() - RATE as usize..])
}

#[test]
fn echo_is_cancelled() {
    let heard = leftover(false);
    let cancelled = leftover(true);
    println!("echo: {heard:.1} dB -> {cancelled:.1} dB");
    assert!(cancelled < heard - 12.0, "only {heard:.1} -> {cancelled:.1} dB");
}
