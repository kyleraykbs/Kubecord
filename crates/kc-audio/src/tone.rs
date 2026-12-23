//! Short tones, for sounds that are made and not loaded.

/// A WAV file (48 kHz mono 16-bit) of the notes given as `(Hz, ms)`;
/// a frequency of 0 is a rest. Each note fades in and out over 5 ms so it
/// does not click. The built-in stand-in for a sound that could not be
/// downloaded.
pub fn tone_wav(notes: &[(f32, u32)], volume: f32) -> Vec<u8> {
    const RATE: u32 = 48_000;
    let fade = (RATE / 200) as usize;
    let mut samples: Vec<i16> = Vec::new();
    for &(frequency, millis) in notes {
        let count = (RATE as u64 * u64::from(millis) / 1000) as usize;
        for index in 0..count {
            let envelope = (index.min(count - 1 - index).min(fade) as f32) / fade as f32;
            let value = if frequency > 0.0 {
                let phase = index as f32 * frequency / RATE as f32;
                (phase * std::f32::consts::TAU).sin()
                    + 0.3 * (phase * 2.0 * std::f32::consts::TAU).sin()
            } else {
                0.0
            };
            samples.push((value / 1.3 * envelope * volume.clamp(0.0, 1.0) * 32_767.0) as i16);
        }
    }
    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}
