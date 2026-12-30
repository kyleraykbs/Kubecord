//! How loud the microphone and everyone else are, over the whole call.

use std::sync::atomic::{AtomicU32, Ordering};

static INPUT_GAIN: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static OUTPUT_GAIN: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

/// Sets the microphone volume, from 0.0 to 2.0. It applies at once, also to
/// a call in progress.
pub fn set_input_gain(gain: f32) {
    INPUT_GAIN.store(gain.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
}

/// Sets the speaker volume, from 0.0 to 2.0. It applies at once.
pub fn set_output_gain(gain: f32) {
    OUTPUT_GAIN.store(gain.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
}

pub fn input_gain() -> f32 {
    f32::from_bits(INPUT_GAIN.load(Ordering::Relaxed))
}

pub fn output_gain() -> f32 {
    f32::from_bits(OUTPUT_GAIN.load(Ordering::Relaxed))
}

/// Scales samples in place, saturating instead of wrapping.
pub fn apply_gain(samples: &mut [i16], gain: f32) {
    if (gain - 1.0).abs() < f32::EPSILON {
        return;
    }
    for sample in samples {
        *sample =
            (f32::from(*sample) * gain).clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_scales_and_saturates() {
        let mut samples = [1000i16, -1000, 30_000, -30_000];
        apply_gain(&mut samples, 2.0);
        assert_eq!(samples, [2000, -2000, i16::MAX, i16::MIN]);
        apply_gain(&mut samples, 0.0);
        assert_eq!(samples, [0; 4]);
    }

    #[test]
    fn unity_gain_leaves_samples_unchanged() {
        let original = [0i16, 1, -1, 1234, -1234, i16::MAX, i16::MIN];
        let mut samples = original;
        apply_gain(&mut samples, 1.0);
        assert_eq!(samples, original);
    }

    #[test]
    fn large_boost_clips_to_the_rails_not_wraps() {
        // A big multiplier must saturate, never overflow/wrap a positive
        // sample to a negative one (or vice versa).
        let mut samples = [100i16, -100, 20_000, -20_000];
        apply_gain(&mut samples, 500.0);
        assert_eq!(samples, [i16::MAX, i16::MIN, i16::MAX, i16::MIN]);
    }
}
