//! Strong noise suppression: RNNoise (`nnnoiseless`), a small neural
//! network, then a gate that follows what it takes for speech.
//!
//! GStreamer's `audiornnoise` can only switch a frame to silence when it is
//! not sure of speech, which cuts the ends of words and pops. This one
//! opens a little ahead of the speech (it hears it [`AHEAD`] before it is
//! sent), only for speech that lasts longer than a mouse click, and fades
//! out behind it.

use std::collections::VecDeque;

use nnnoiseless::DenoiseState;

/// RNNoise's frame: 10 ms at 48 kHz.
const FRAME: usize = DenoiseState::FRAME_SIZE;
/// Frames the sound is held back, so that the gate is open before the
/// start of the word that opens it.
const AHEAD: usize = 4;
/// How sure RNNoise is of speech for a frame to count toward opening.
const SURE: f32 = 0.6;
/// Below this, a frame is not speech at all.
const MAYBE: f32 = 0.2;
/// Sure frames, close together, that open the gate. A click has fewer.
const TO_OPEN: u32 = 3;
/// Frames at full level after the last that may be speech, then how many
/// the fade takes: quiet ends of words are often not recognised.
const HOLD: u32 = 12;
const FADE: f32 = 20.0;

pub(crate) struct Strong {
    network: Box<DenoiseState<'static>>,
    /// Cleaned frames not sent yet, each with its loudness.
    held: VecDeque<([f32; FRAME], f32)>,
    /// The loudness of the two frames sent last.
    sent: [f32; 2],
    open: bool,
    sure: u32,
    since_speech: u32,
    /// The gate's level, and the click remover's, at the end of the last
    /// frame.
    gain: f32,
    duck: f32,
}

/// How many times louder than what is around it a short burst has to be to
/// count as a click, and how much louder it may stay.
const BURST: f32 = 2.5;
const LEFT: f32 = 1.2;
/// Quieter than this around a burst counts as this (of 32768): about
/// -66 dB.
const QUIET: f32 = 16.0;

fn loudness(frame: &[f32; FRAME]) -> f32 {
    (frame.iter().map(|sample| sample * sample).sum::<f32>() / FRAME as f32).sqrt()
}

impl Strong {
    pub(crate) fn new() -> Self {
        Self {
            network: DenoiseState::new(),
            held: std::iter::repeat_n(([0.0; FRAME], 0.0), AHEAD).collect(),
            open: false,
            sure: 0,
            since_speech: 0,
            gain: 0.0,
            duck: 1.0,
            sent: [0.0; 2],
        }
    }

    /// The level for the held frame `at`: a burst of 20 ms or less with
    /// quiet on both sides of it is a click (or a mouse button let go), and
    /// goes down to what is around it. Speech lasts longer.
    fn click(&self, at: usize) -> f32 {
        let loud = |index: isize| match index {
            -2 | -1 => self.sent[(index + 2) as usize],
            index => self.held.get(index as usize).map_or(0.0, |(_, loud)| *loud),
        };
        let at = at as isize;
        let own = loud(at);
        // Either the first or the second frame of the burst.
        let around = [(at - 1, at + 2), (at - 2, at + 1), (at - 1, at + 1)]
            .map(|(before, after)| loud(before).max(loud(after)))
            .into_iter()
            .fold(f32::MAX, f32::min)
            .max(QUIET);
        if own > around * BURST { around * LEFT / own } else { 1.0 }
    }

    /// The level the sound should be going to, given how likely this
    /// newest frame is speech.
    fn follow(&mut self, speech: f32) -> f32 {
        if speech >= SURE {
            self.sure += 1;
        } else if speech < MAYBE {
            self.sure = 0;
        }
        if self.sure >= TO_OPEN {
            self.open = true;
        }
        if !self.open {
            return 0.0;
        }
        self.since_speech = if speech >= MAYBE { 0 } else { self.since_speech + 1 };
        // The newest frame is sent only AHEAD frames from now.
        let after = self.since_speech.saturating_sub(HOLD + AHEAD as u32) as f32;
        let level = (1.0 - after / FADE).max(0.0);
        if level == 0.0 {
            self.open = false;
            self.since_speech = 0;
        }
        // Even to the ear, and with no corner at the end.
        level * level
    }

    fn frame(&mut self, input: &[f32; FRAME]) -> [f32; FRAME] {
        let mut clean = [0.0; FRAME];
        let speech = self.network.process_frame(&mut clean, input);
        let goal = self.follow(speech);
        self.held.push_back((clean, loudness(&clean)));
        // Down before the click begins, and up only after it ended.
        let duck = self.click(0).min(self.click(1));
        let (mut out, loud) = self.held.pop_front().unwrap_or(([0.0; FRAME], 0.0));
        self.sent = [self.sent[1], loud];
        let steps = ((goal - self.gain) / FRAME as f32, (duck - self.duck) / FRAME as f32);
        for sample in &mut out {
            self.gain += steps.0;
            self.duck += steps.1;
            *sample *= self.gain * self.duck;
        }
        (self.gain, self.duck) = (goal, duck);
        out
    }

    /// Cleans interleaved stereo, whole 10 ms frames, in place. A
    /// microphone is one voice: both channels get the same.
    pub(crate) fn process(&mut self, samples: &mut [i16]) {
        for chunk in samples.chunks_exact_mut(FRAME * 2) {
            let mut mono = [0.0; FRAME];
            for (sample, pair) in mono.iter_mut().zip(chunk.chunks_exact(2)) {
                *sample = (f32::from(pair[0]) + f32::from(pair[1])) / 2.0;
            }
            let out = self.frame(&mono);
            for (sample, pair) in out.iter().zip(chunk.chunks_exact_mut(2)) {
                pair.fill(sample.clamp(-32_768.0, 32_767.0) as i16);
            }
        }
    }

    /// Cleans one side of interleaved stereo.
    fn process_side(&mut self, samples: &mut [i16], side: usize) {
        for chunk in samples.chunks_exact_mut(FRAME * 2) {
            let mut one = [0.0; FRAME];
            for (sample, pair) in one.iter_mut().zip(chunk.chunks_exact(2)) {
                *sample = f32::from(pair[side]);
            }
            let out = self.frame(&one);
            for (sample, pair) in out.iter().zip(chunk.chunks_exact_mut(2)) {
                pair[side] = sample.clamp(-32_768.0, 32_767.0) as i16;
            }
        }
    }
}

/// The Strong suppression of one microphone capture, there while it is
/// chosen: one for both channels, or for each its own in stereo.
#[derive(Default)]
pub(crate) struct Denoise(Vec<Strong>);

impl Denoise {
    /// Cleans a frame if Strong is chosen; what was learned is forgotten
    /// when it is not.
    pub(crate) fn capture(&mut self, samples: &mut [i16]) {
        use crate::processing::{NoiseSuppression, current};
        if current().noise_suppression == NoiseSuppression::Strong {
            let channels = if kc_audio::send::mono() { 1 } else { 2 };
            if self.0.len() != channels {
                self.0 = (0..channels).map(|_| Strong::new()).collect();
            }
            match &mut self.0[..] {
                [one] => one.process(samples),
                sides => {
                    for (side, one) in sides.iter_mut().enumerate() {
                        one.process_side(samples, side);
                    }
                }
            }
        } else {
            self.0.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The levels the gate goes through for a voice as sure as `speech`.
    fn levels(speech: &[f32]) -> Vec<f32> {
        let mut strong = Strong::new();
        speech.iter().map(|speech| strong.follow(*speech)).collect()
    }

    #[test]
    fn a_click_does_not_open_the_gate_and_a_word_does() {
        let quiet = [0.0; 20];
        let click = [&quiet[..], &[0.9, 0.9], &quiet].concat();
        assert!(levels(&click).iter().all(|level| *level == 0.0));
        let word = [&quiet[..], &[0.9; 10], &quiet].concat();
        assert_eq!(levels(&word)[25], 1.0);
        // Open before the word is sent: it comes out AHEAD frames later.
        assert!(levels(&word)[20 + AHEAD - 1] == 1.0);
    }

    #[test]
    fn the_end_of_a_word_is_held_then_fades_without_a_jump() {
        let word = [&[0.9; 10][..], &[0.0; 60]].concat();
        let after = &levels(&word)[10..];
        assert!(after[..HOLD as usize + AHEAD].iter().all(|level| *level == 1.0));
        assert!(after.windows(2).all(|pair| pair[1] <= pair[0] && pair[0] - pair[1] < 0.11), "{after:?}");
        assert_eq!(after.last(), Some(&0.0));
    }

    /// For measuring: `KC_DENOISE=in.raw:out.raw` (S16LE, 48 kHz, stereo).
    #[test]
    #[ignore = "a tool: cleans the file in KC_DENOISE"]
    fn clean_a_file() {
        for job in std::env::var("KC_DENOISE").unwrap().split(',') {
            let (from, to) = job.split_once(':').unwrap();
            let mut samples: Vec<i16> =
                std::fs::read(from).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            Strong::new().process(&mut samples);
            std::fs::write(to, samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        }
    }
}
