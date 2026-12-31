//! Noise suppression by neural networks: DeepFilterNet (`deep_filter`), RNNoise
//! (`nnnoiseless`), or RNNoise on what DeepFilterNet leaves.
//!
//! How strong they are is how much of the sound as it came is mixed back in
//! ([`left`]), the way DeepFilterNet does it itself.
//!
//! RNNoise is followed by a gate that goes by what it takes for speech.
//! GStreamer's `audiornnoise` can only switch a frame to silence when it is
//! not sure of speech, which cuts the ends of words and pops. This one
//! opens a little ahead of the speech (it hears it [`AHEAD`] before it is
//! sent), only for speech that lasts longer than a mouse click, and fades
//! out behind it.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use df::tract::{DfParams, DfTract, RuntimeParams};
use nnnoiseless::DenoiseState;

/// What removes background noise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoiseSuppression {
    #[default]
    Off,
    /// WebRTC's suppressor, or on Android the phone's own: light, keeps the
    /// voice natural. It is not in here.
    WebRtc,
    /// (On the desktop WebRTC's suppressor, then) RNNoise, a small neural network, and a gate
    /// that fades out what is not speech: keyboard and mouse clicks included.
    RnNoise,
    /// DeepFilterNet, a larger neural network.
    DeepFilter,
    /// DeepFilterNet, then RNNoise and its gate on what is left.
    Both,
}

impl NoiseSuppression {
    pub fn deep(self) -> bool {
        matches!(self, Self::DeepFilter | Self::Both)
    }

    pub fn rnnoise(self) -> bool {
        matches!(self, Self::RnNoise | Self::Both)
    }
}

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

/// How far the noise goes down at the strength just below all, in dB.
const DEEPEST: f32 = 40.0;

/// What stays of the noise at `strength`, 0 to 1, evenly to the ear.
fn left(strength: f32) -> f32 {
    if strength >= 1.0 { 0.0 } else { 10f32.powf(-DEEPEST * strength.max(0.0) / 20.0) }
}

/// One frame on its way through [`RnNoise`].
#[derive(Clone)]
struct Held {
    clean: [f32; FRAME],
    loud: f32,
    /// The same moment as it came.
    raw: [f32; FRAME],
}

impl Held {
    const NOTHING: Self = Self { clean: [0.0; FRAME], loud: 0.0, raw: [0.0; FRAME] };
}

pub struct RnNoise {
    network: Box<DenoiseState<'static>>,
    /// Cleaned frames not sent yet.
    held: VecDeque<Held>,
    /// The frame before: RNNoise gives each back one later.
    before: [f32; FRAME],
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

impl Default for RnNoise {
    fn default() -> Self {
        Self::new()
    }
}

impl RnNoise {
    pub fn new() -> Self {
        Self {
            network: DenoiseState::new(),
            held: std::iter::repeat_n(Held::NOTHING, AHEAD).collect(),
            before: [0.0; FRAME],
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
            index => self.held.get(index as usize).map_or(0.0, |held| held.loud),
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

    fn frame(&mut self, input: &[f32; FRAME], left: f32) -> [f32; FRAME] {
        let mut clean = [0.0; FRAME];
        let speech = self.network.process_frame(&mut clean, input);
        let goal = self.follow(speech);
        let raw = std::mem::replace(&mut self.before, *input);
        self.held.push_back(Held { clean, loud: loudness(&clean), raw });
        // Down before the click begins, and up only after it ended.
        let duck = self.click(0).min(self.click(1));
        let Held { clean: mut out, loud, raw } = self.held.pop_front().unwrap_or(Held::NOTHING);
        self.sent = [self.sent[1], loud];
        let steps = ((goal - self.gain) / FRAME as f32, (duck - self.duck) / FRAME as f32);
        for (sample, raw) in out.iter_mut().zip(raw) {
            self.gain += steps.0;
            self.duck += steps.1;
            *sample = *sample * self.gain * self.duck * (1.0 - left) + raw * left;
        }
        (self.gain, self.duck) = (goal, duck);
        out
    }

    /// Cleans interleaved stereo, whole 10 ms frames, in place. A
    /// microphone is one voice: both channels get the same.
    pub fn process(&mut self, samples: &mut [i16], left: f32) {
        for chunk in samples.chunks_exact_mut(FRAME * 2) {
            let mut mono = [0.0; FRAME];
            for (sample, pair) in mono.iter_mut().zip(chunk.chunks_exact(2)) {
                *sample = (f32::from(pair[0]) + f32::from(pair[1])) / 2.0;
            }
            let out = self.frame(&mono, left);
            for (sample, pair) in out.iter().zip(chunk.chunks_exact_mut(2)) {
                pair.fill(sample.clamp(-32_768.0, 32_767.0) as i16);
            }
        }
    }

    /// Cleans one side of interleaved stereo.
    fn process_side(&mut self, samples: &mut [i16], side: usize, left: f32) {
        for chunk in samples.chunks_exact_mut(FRAME * 2) {
            let mut one = [0.0; FRAME];
            for (sample, pair) in one.iter_mut().zip(chunk.chunks_exact(2)) {
                *sample = f32::from(pair[side]);
            }
            let out = self.frame(&one, left);
            for (sample, pair) in out.iter().zip(chunk.chunks_exact_mut(2)) {
                pair[side] = sample.clamp(-32_768.0, 32_767.0) as i16;
            }
        }
    }
}

/// DeepFilterNet for one or two channels. Its frame is RNNoise's.
struct Deep {
    network: DfTract,
    channels: usize,
    strength: f32,
    /// How long frames took of late, and how many were counted.
    took: Duration,
    frames: u32,
}

/// So many frames are measured together (two seconds).
const MEASURED: u32 = 200;
/// A frame may take this long at most, on average; it lasts 10 ms, and the
/// same thread encodes and sends it.
const SLOWEST: Duration = Duration::from_millis(7);

impl Deep {
    /// Takes a moment: the network is unpacked and prepared.
    pub fn new(channels: usize) -> Result<Self, String> {
        let network = DfTract::new(DfParams::default(), &RuntimeParams::default_with_ch(channels)).map_err(|error| format!("{error:#}"))?;
        if network.hop_size != FRAME {
            return Err(format!("its frames are {} samples", network.hop_size));
        }
        Ok(Self { network, channels, strength: 1.0, took: Duration::ZERO, frames: 0 })
    }

    /// Cleans interleaved stereo, whole 10 ms frames, in place. False once
    /// this computer turned out too slow for it.
    pub fn process(&mut self, samples: &mut [i16], strength: f32) -> bool {
        if self.strength != strength {
            self.strength = strength;
            // From 100 on there is no limit.
            self.network.set_atten_lim(if strength >= 1.0 { 100.0 } else { DEEPEST * strength });
        }
        let began = Instant::now();
        for chunk in samples.chunks_exact_mut(FRAME * 2) {
            let noisy = ndarray::Array2::from_shape_fn((self.channels, FRAME), |(side, at)| f32::from(chunk[at * 2 + side]) / 32_768.0);
            let mut clean = ndarray::Array2::zeros((self.channels, FRAME));
            if let Err(error) = self.network.process(noisy.view(), clean.view_mut()) {
                tracing::warn!(%error, "DeepFilterNet could not go on");
                return false;
            }
            for (at, pair) in chunk.chunks_exact_mut(2).enumerate() {
                for (side, sample) in pair.iter_mut().enumerate() {
                    *sample = (clean[(side.min(self.channels - 1), at)] * 32_768.0).clamp(-32_768.0, 32_767.0) as i16;
                }
            }
            self.frames += 1;
        }
        self.took += began.elapsed();
        if self.frames < MEASURED {
            return true;
        }
        let each = self.took / self.frames;
        (self.took, self.frames) = (Duration::ZERO, 0);
        if each > SLOWEST {
            tracing::warn!(?each, "DeepFilterNet is too slow on this computer");
        }
        each <= SLOWEST
    }
}

/// What a thread with a [`Deep`] says.
enum Said {
    Ready,
    Cleaned(Vec<i16>),
    /// It cleans no more.
    Over(String),
}

/// A thread with a [`Deep`] of its own, which cannot leave the thread it was
/// made on. It ends when this is dropped.
struct Worker {
    channels: usize,
    ready: bool,
    give: mpsc::Sender<(Vec<i16>, f32)>,
    said: mpsc::Receiver<Said>,
}

impl Worker {
    fn start(channels: usize) -> std::io::Result<Self> {
        let (give, given) = mpsc::channel::<(Vec<i16>, f32)>();
        let (say, said) = mpsc::channel();
        std::thread::Builder::new().name("deepfilter".into()).spawn(move || {
            // As the phone's recorder, which waits for it, or it is put on a
            // slow core and behind everything else.
            #[cfg(target_os = "android")]
            // SAFETY: only this thread's own priority changes.
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, -19);
            }
            let mut deep = match Deep::new(channels) {
                Ok(deep) => deep,
                Err(error) => {
                    let _ = say.send(Said::Over(error));
                    return;
                }
            };
            let _ = say.send(Said::Ready);
            while let Ok((mut samples, strength)) = given.recv() {
                let goes_on = deep.process(&mut samples, strength);
                if say.send(Said::Cleaned(samples)).is_err() {
                    return;
                }
                if !goes_on {
                    let _ = say.send(Said::Over("too slow, or failed".to_owned()));
                    return;
                }
            }
        })?;
        Ok(Self { channels, ready: false, give, said })
    }

    /// Whether the frame was cleaned; an error is the end of it. Preparing
    /// takes a moment, in which the frame stays as it is.
    fn clean(&mut self, samples: &mut [i16], strength: f32) -> Result<bool, String> {
        let gone = |_| "its thread ended".to_owned();
        if !self.ready {
            match self.said.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return Ok(false),
                Ok(Said::Ready) => self.ready = true,
                Ok(Said::Over(error)) => return Err(error),
                _ => return Err("its thread ended".to_owned()),
            }
        }
        self.give.send((samples.to_vec(), strength)).map_err(|_| "its thread ended".to_owned())?;
        match self.said.recv().map_err(gone)? {
            Said::Cleaned(clean) => {
                samples.copy_from_slice(&clean);
                Ok(true)
            }
            Said::Over(error) => Err(error),
            Said::Ready => Ok(false),
        }
    }
}

/// DeepFilterNet is prepared beside the microphone, which goes on with
/// RNNoise until it is there.
#[derive(Default)]
enum Preparing {
    #[default]
    Not,
    Here(Worker),
    /// Not on this computer.
    Failed,
}

impl Preparing {
    /// Whether the frame was cleaned.
    fn clean(&mut self, samples: &mut [i16], strength: f32, channels: usize) -> bool {
        if matches!(self, Self::Not) || matches!(self, Self::Here(worker) if worker.channels != channels) {
            *self = Worker::start(channels).map_or(Self::Failed, Self::Here);
        }
        let Self::Here(worker) = self else { return false };
        worker.clean(samples, strength).unwrap_or_else(|error| {
            tracing::warn!(error, "DeepFilterNet stopped; RNNoise goes on alone");
            *self = Self::Failed;
            false
        })
    }

    #[cfg(test)]
    fn is_ready(&self) -> bool {
        matches!(self, Self::Here(worker) if worker.ready)
    }
}

/// The networks of one microphone capture, there while they are chosen.
#[derive(Default)]
pub struct Denoise {
    deep: Preparing,
    /// One for both channels, or for each its own in stereo.
    rnnoise: Vec<RnNoise>,
}

impl Denoise {
    /// Cleans a frame of interleaved stereo as is chosen, as one channel or
    /// each side by itself; what was learned is forgotten when a network no
    /// longer is.
    pub fn clean(&mut self, samples: &mut [i16], chosen: NoiseSuppression, strength: f32, channels: usize) {
        let mut deep = false;
        if chosen.deep() {
            deep = self.deep.clean(samples, strength, channels);
        } else {
            self.deep = Preparing::Not;
        }
        // It stands in for the other, too.
        if chosen.rnnoise() || (chosen.deep() && !deep) {
            if self.rnnoise.len() != channels {
                self.rnnoise = (0..channels).map(|_| RnNoise::new()).collect();
            }
            let left = left(strength);
            match &mut self.rnnoise[..] {
                [one] => one.process(samples, left),
                sides => {
                    for (side, one) in sides.iter_mut().enumerate() {
                        one.process_side(samples, side, left);
                    }
                }
            }
        } else {
            self.rnnoise.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The levels the gate goes through for a voice as sure as `speech`.
    fn levels(speech: &[f32]) -> Vec<f32> {
        let mut rnnoise = RnNoise::new();
        speech.iter().map(|speech| rnnoise.follow(*speech)).collect()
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

    /// Hiss of about -36 dB, the same each time.
    fn hiss(frames: usize) -> Vec<i16> {
        let mut seed = 1u32;
        (0..frames * FRAME)
            .flat_map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [((seed >> 16) as i32 - 32_768) as i16 / 36; 2]
            })
            .collect()
    }

    fn level(samples: &[i16]) -> f32 {
        let sum: f64 = samples.iter().map(|sample| f64::from(*sample).powi(2)).sum();
        10.0 * (sum / samples.len() as f64 / 32_768f64.powi(2)).max(1e-12).log10() as f32
    }

    /// How much quieter the hiss gets, over the last half of two seconds.
    fn quieter(mut run: impl FnMut(&mut [i16])) -> f32 {
        let mut samples = hiss(200);
        let before = level(&samples);
        for frame in samples.chunks_mut(FRAME * 4) {
            run(frame);
        }
        before - level(&samples[FRAME * 200..])
    }

    #[test]
    fn the_strength_is_how_much_of_the_noise_goes() {
        let mut deep = Deep::new(1).unwrap();
        let by_deep = [1.0, 0.5, 0.0].map(|strength| {
            quieter(|frame| {
                deep.process(frame, strength);
            })
        });
        let by_rnnoise = [1.0, 0.5, 0.0].map(|strength| {
            let mut rnnoise = RnNoise::new();
            quieter(|frame| rnnoise.process(frame, left(strength)))
        });
        for [all, half, none] in [by_deep, by_rnnoise] {
            assert!(all > 28.0, "all: {all} dB");
            assert!((half - 20.0).abs() < 3.0, "half: {half} dB");
            assert!(none.abs() < 0.5, "none: {none} dB");
        }
    }

    /// What RNNoise mixes back in is the same moment: with another, the two
    /// would cancel each other here and there.
    #[test]
    fn what_is_mixed_back_is_not_late() {
        let mut network = DenoiseState::new();
        let tone: Vec<f32> = (0..FRAME * 60).map(|n| (n as f32 * 0.05).sin() * 6000.0 * (n as f32 * 0.0007).sin()).collect();
        let mut out = vec![0.0; tone.len()];
        for (from, to) in tone.chunks(FRAME).zip(out.chunks_mut(FRAME)) {
            network.process_frame(to, from);
        }
        let alike = |late: usize| -> f32 { out[FRAME * 5..].iter().zip(&tone[FRAME * 5 - late..]).map(|(one, other)| one * other).sum() };
        let best = (0..FRAME * 3).max_by(|a, b| alike(*a).total_cmp(&alike(*b))).unwrap();
        assert!(best.abs_diff(FRAME) < 12, "{best} samples late");
    }

    #[test]
    fn it_is_prepared_beside_the_microphone_and_both_run() {
        use super::NoiseSuppression as By;
        let mut denoise = Denoise::default();
        let mut frame = hiss(2);
        denoise.clean(&mut frame, By::Both, 1.0, 2);
        assert!(!denoise.deep.is_ready() && denoise.rnnoise.len() == 2);
        let until = Instant::now() + Duration::from_secs(60);
        while !denoise.deep.is_ready() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
            denoise.clean(&mut hiss(2), By::Both, 1.0, 2);
        }
        assert!(denoise.deep.is_ready());
        denoise.clean(&mut frame, By::DeepFilter, 1.0, 2);
        assert!(denoise.rnnoise.is_empty());
        assert!(denoise.deep.is_ready());
        denoise.clean(&mut frame, By::RnNoise, 1.0, 1);
        assert!(matches!(denoise.deep, Preparing::Not) && denoise.rnnoise.len() == 1);
        denoise.clean(&mut frame, By::Off, 1.0, 1);
        assert!(denoise.rnnoise.is_empty());
    }

    /// For measuring: `KC_DENOISE=in.raw:out.raw:both:0.8,…` (S16LE, 48 kHz,
    /// stereo; `rnnoise`, `deep` or `both`, and the strength).
    #[test]
    #[ignore = "a tool: cleans the files in KC_DENOISE"]
    fn clean_a_file() {
        for job in std::env::var("KC_DENOISE").unwrap().split(',') {
            let [from, to, which, strength] = job.split(':').collect::<Vec<_>>()[..] else { panic!("{job}") };
            let strength: f32 = strength.parse().unwrap();
            let mut samples: Vec<i16> =
                std::fs::read(from).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            let began = Instant::now();
            let mut deep = (which != "rnnoise").then(|| Deep::new(1).unwrap());
            let ready = began.elapsed();
            let mut rnnoise = (which != "deep").then(RnNoise::new);
            for frame in samples.chunks_mut(FRAME * 4) {
                if let Some(deep) = &mut deep {
                    deep.process(frame, strength);
                }
                if let Some(rnnoise) = &mut rnnoise {
                    rnnoise.process(frame, left(strength));
                }
            }
            let each = (began.elapsed() - ready) / (samples.len() / FRAME / 2) as u32;
            eprintln!("{which} {strength}: ready in {ready:?}, {each:?} for each 10 ms");
            std::fs::write(to, samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        }
    }
}
