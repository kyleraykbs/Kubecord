//! The picture of a voice message's loudness that is sent with it.

/// Discord's waveforms have at most this many samples.
pub const WAVEFORM_SAMPLES: usize = 256;

/// Discord's waveform from loudness over time: at most
/// [`WAVEFORM_SAMPLES`] values (the loudest of each stretch), scaled so the
/// loudest is 255.
pub fn waveform(peaks: &[f32]) -> Vec<u8> {
    if peaks.is_empty() {
        return Vec::new();
    }
    let buckets = peaks.len().min(WAVEFORM_SAMPLES);
    let reduced: Vec<f32> = (0..buckets)
        .map(|bucket| {
            let start = bucket * peaks.len() / buckets;
            let end = ((bucket + 1) * peaks.len() / buckets).max(start + 1);
            peaks[start..end].iter().copied().fold(0.0, f32::max)
        })
        .collect();
    let loudest = reduced.iter().copied().fold(0.0, f32::max);
    reduced
        .into_iter()
        .map(|peak| {
            if loudest <= 0.0 {
                0
            } else {
                ((peak / loudest) * 255.0).round() as u8
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_keeps_the_loudest_of_each_stretch_scaled_to_255() {
        assert!(waveform(&[]).is_empty());
        assert_eq!(waveform(&[0.25, 0.5]), vec![128, 255]);
        let long: Vec<f32> = (0..1000).map(|i| if i == 999 { 1.0 } else { 0.5 }).collect();
        let reduced = waveform(&long);
        assert_eq!(reduced.len(), WAVEFORM_SAMPLES);
        assert_eq!(*reduced.last().unwrap(), 255);
        assert_eq!(reduced[0], 128);
    }
}
