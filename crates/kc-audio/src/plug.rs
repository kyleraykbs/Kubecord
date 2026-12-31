//! A call's sound for a platform that runs its own recorder and player (the
//! Android app): their threads hand in microphone frames and ask for what to
//! play, and whichever call is on gets them. Between calls frames go nowhere
//! and there is silence to play.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::{Mutex, RwLock};

use crate::denoise::{Denoise, NoiseSuppression};
use crate::error::Result;
use crate::gate::{GateAction, Sensitivity, VoiceGate, level_db, shown_threshold};
use crate::receive::People;
use crate::send::{Heard, Microphone, Outlet};

/// Samples in one 20 ms frame of the microphone: mono at 48 kHz.
pub const CAPTURE_SAMPLES: usize = 960;
/// Samples in one 20 ms frame to play: interleaved stereo at 48 kHz.
pub const PLAY_SAMPLES: usize = 1920;

/// The call the devices are connected to.
static CURRENT: RwLock<Weak<Plug>> = RwLock::new(Weak::new());

/// One call's sound. It takes over the devices when made, and lets go when
/// dropped.
pub struct Plug {
    pub people: People,
    microphone: Mutex<Microphone>,
    enabled: Arc<AtomicBool>,
}

impl Plug {
    pub fn new(outlet: impl Outlet + 'static, on_speaking: impl Fn(bool) + Send + 'static) -> Result<Arc<Self>> {
        let microphone = Microphone::new(outlet, on_speaking)?;
        let plug = Arc::new(Self {
            people: People::default(),
            enabled: microphone.enabled(),
            microphone: Mutex::new(microphone),
        });
        *CURRENT.write() = Arc::downgrade(&plug);
        Ok(plug)
    }

    pub fn set_mic_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    /// Deafen means no microphone and no playback; undeafen restores both.
    pub fn set_deafened(&self, deafened: bool) {
        self.set_mic_enabled(!deafened);
        self.people.set_master_volume(if deafened { 0.0 } else { 1.0 });
    }
}

impl Drop for Plug {
    fn drop(&mut self) {
        forget_noise();
    }
}

fn current() -> Option<Arc<Plug>> {
    CURRENT.read().upgrade()
}

/// How the microphone is cleaned, and what of it is sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cleaning {
    pub suppression: NoiseSuppression,
    /// How much of the noise goes: 0 none, 1 all it can.
    pub strength: f32,
    pub sensitivity: Sensitivity,
}

static CLEANING: RwLock<Cleaning> =
    RwLock::new(Cleaning { suppression: NoiseSuppression::Off, strength: 1.0, sensitivity: Sensitivity::Automatic });

/// Changes it; the next frame follows.
pub fn set_cleaning(cleaning: Cleaning) {
    *CLEANING.write() = cleaning;
}

/// The networks at work, while there is a call or a test.
static DENOISE: Mutex<Option<Denoise>> = Mutex::new(None);

/// Without a call or a test they only take up memory.
fn forget_noise() {
    if current().is_none() && TEST.lock().is_none() {
        *DENOISE.lock() = None;
    }
}

/// The last frame's level, until it is asked for.
static HEARD: Mutex<Option<Heard>> = Mutex::new(None);

/// The microphone's level since this was last asked; none without a new frame.
pub fn heard() -> Option<Heard> {
    HEARD.lock().take()
}

/// Frames kept of a test at most: 200 ms live, else three seconds.
const LIVE: usize = 10;
const SAID: usize = 150;

/// The microphone played back to who speaks.
struct Test {
    /// At once. Else, for a loudspeaker the microphone would hear, what was
    /// said for a while and then the next.
    live: bool,
    gate: VoiceGate,
    kept: VecDeque<Vec<i16>>,
    playing: bool,
}

static TEST: Mutex<Option<Test>> = Mutex::new(None);

/// Starts the microphone test, live or not, or ends it.
pub fn set_test(live: Option<bool>) {
    *TEST.lock() = live.map(|live| Test { live, gate: VoiceGate::default(), kept: VecDeque::new(), playing: live });
    forget_noise();
}

impl Test {
    /// Takes what a call would send of this frame; else silence.
    fn take(&mut self, mut frame: Vec<i16>, sensitivity: Sensitivity) -> Heard {
        crate::gain::apply_gain(&mut frame, crate::gain::input_gain());
        let level_db = level_db(&frame);
        let sent = self.gate.feed(level_db, sensitivity, true) == GateAction::Send;
        if !sent {
            frame.fill(0);
        }
        if self.live {
            if self.kept.len() >= LIVE {
                self.kept.pop_front();
            }
            self.kept.push_back(frame);
        } else if !self.playing {
            self.kept.push_back(frame);
            self.playing = self.kept.len() >= SAID;
        }
        Heard { level_db, sent, threshold_db: shown_threshold(&self.gate, sensitivity) }
    }

    fn next(&mut self) -> Option<Vec<i16>> {
        if !self.playing {
            return None;
        }
        let frame = self.kept.pop_front();
        self.playing = self.live || !self.kept.is_empty();
        frame
    }
}

/// Takes one frame of the microphone ([`CAPTURE_SAMPLES`]).
pub fn captured(mono: &[i16]) {
    if mono.len() != CAPTURE_SAMPLES {
        return;
    }
    let plug = current();
    let testing = TEST.lock().is_some();
    if plug.is_none() && !testing {
        return;
    }
    // Sent as the desktop sends it: the same on both channels.
    let mut stereo: Vec<i16> = mono.iter().flat_map(|sample| [*sample, *sample]).collect();
    let cleaning = *CLEANING.read();
    // Muted, there is nothing to clean.
    if testing || plug.as_ref().is_some_and(|plug| plug.enabled.load(Ordering::Relaxed)) {
        let mut denoise = DENOISE.lock();
        denoise.get_or_insert_default().clean(&mut stereo, cleaning.suppression, cleaning.strength, 1);
    }
    let tested = TEST.lock().as_mut().map(|test| test.take(stereo.clone(), cleaning.sensitivity));
    let sent = plug.map(|plug| plug.microphone.lock().frame(stereo, cleaning.sensitivity));
    *HEARD.lock() = tested.or(sent);
}

/// Fills one frame to play ([`PLAY_SAMPLES`]): silence without a call.
pub fn play(stereo: &mut [i16]) {
    match current() {
        Some(plug) if stereo.len() == PLAY_SAMPLES => stereo.copy_from_slice(&plug.people.next_frame()),
        _ => stereo.fill(0),
    }
    let tested = TEST.lock().as_mut().and_then(Test::next);
    for (sample, own) in stereo.iter_mut().zip(tested.into_iter().flatten()) {
        *sample = sample.saturating_add(own);
    }
}

/// The recorder stops for a while (a phone call): what was being said ends,
/// rather than hanging in the air until it is back.
pub fn capture_stopped() {
    if let Some(plug) = current() {
        let enabled = plug.enabled.swap(false, Ordering::Relaxed);
        plug.microphone.lock().frame(vec![0; PLAY_SAMPLES], Sensitivity::Automatic);
        plug.enabled.store(enabled, Ordering::Relaxed);
    }
    forget_noise();
}

/// Where a shared screen's sound goes, while one is shared.
static SHARED: Mutex<Option<(u64, SharedFrames)>> = Mutex::new(None);
static SHARES: AtomicU64 = AtomicU64::new(0);

type SharedFrames = Box<dyn FnMut(&mut [i16]) + Send>;

/// Takes a shared screen's sound, until dropped.
pub struct SharedPlug(u64);

impl SharedPlug {
    pub fn new(on_frame: impl FnMut(&mut [i16]) + Send + 'static) -> Self {
        let id = SHARES.fetch_add(1, Ordering::Relaxed);
        *SHARED.lock() = Some((id, Box::new(on_frame)));
        Self(id)
    }
}

impl Drop for SharedPlug {
    fn drop(&mut self) {
        SHARED.lock().take_if(|(id, _)| *id == self.0);
    }
}

/// Takes one frame of what the other apps play (interleaved stereo,
/// [`PLAY_SAMPLES`]).
pub fn shared(stereo: &mut [i16]) {
    if stereo.len() == PLAY_SAMPLES
        && let Some((_, on_frame)) = SHARED.lock().as_mut()
    {
        on_frame(stereo);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Weak;
    use std::sync::atomic::AtomicU32;

    use super::*;

    /// Plays the microphone back as someone else's voice.
    struct Loopback {
        to: Arc<Mutex<Weak<Plug>>>,
        sequence: AtomicU32,
        ended: Arc<AtomicU32>,
    }

    impl Outlet for Loopback {
        fn packet(&self, opus: Vec<u8>, _: u32) {
            let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
            if let Some(plug) = self.to.lock().upgrade() {
                plug.people.push(7, 1, sequence as u16, sequence * 960, &opus);
            }
        }
        fn skip(&self, _: u32) {}
        fn end(&self, _: u32) {
            self.ended.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn tone(frame: usize) -> Vec<i16> {
        (0..CAPTURE_SAMPLES)
            .map(|index| {
                let time = (frame * CAPTURE_SAMPLES + index) as f32 / 48_000.0;
                ((time * 440.0 * std::f32::consts::TAU).sin() * 9000.0) as i16
            })
            .collect()
    }

    fn level(frame: usize) -> f32 {
        captured(&tone(frame));
        let mut out = vec![1; PLAY_SAMPLES];
        play(&mut out);
        crate::gate::level_db(&out)
    }

    /// One test, as the devices' call is one for the process.
    #[test]
    fn the_devices_follow_the_call() {
        let mut out = vec![5; PLAY_SAMPLES];
        captured(&tone(0));
        play(&mut out);
        assert!(out.iter().all(|sample| *sample == 0), "silence without a call");

        let to = Arc::new(Mutex::new(Weak::new()));
        let ended = Arc::new(AtomicU32::new(0));
        let speaking = Arc::new(AtomicBool::new(false));
        let ring = speaking.clone();
        let outlet = Loopback { to: to.clone(), sequence: AtomicU32::new(0), ended: ended.clone() };
        let plug = Plug::new(outlet, move |on| ring.store(on, Ordering::Relaxed)).unwrap();
        *to.lock() = Arc::downgrade(&plug);

        let heard = (0..50).map(level).fold(-100.0, f32::max);
        assert!(heard > -20.0, "the tone comes back: {heard} dB");
        assert!(speaking.load(Ordering::Relaxed));

        // The volume of one person, then deafened, then back.
        plug.people.set_volume(7, 0.1);
        let quiet = (50..60).map(level).fold(-100.0, f32::max);
        assert!(quiet < heard - 15.0, "{quiet} dB");
        plug.people.set_volume(7, 1.0);
        plug.set_deafened(true);
        assert_eq!(level(60), -100.0);
        assert_eq!(ended.load(Ordering::Relaxed), 1, "the talk burst ends");
        assert!(!speaking.load(Ordering::Relaxed));
        plug.set_deafened(false);
        assert!((61..80).map(level).fold(-100.0, f32::max) > -20.0);

        // The recorder stops: speech ends, and the mute switch is as it was.
        capture_stopped();
        assert_eq!(ended.load(Ordering::Relaxed), 2);
        assert!(plug.enabled.load(Ordering::Relaxed));

        // Quieter than what is asked for: not sent.
        let above = |sensitivity| Cleaning { suppression: NoiseSuppression::Off, strength: 1.0, sensitivity };
        set_cleaning(above(Sensitivity::Manual(-5.0)));
        assert_eq!((80..120).map(level).last(), Some(-100.0));
        assert!(super::heard().is_some_and(|heard| !heard.sent && heard.level_db > -20.0 && heard.threshold_db == -5.0));
        assert!(super::heard().is_none(), "once");
        // Everything is, even silence.
        set_cleaning(above(Sensitivity::Manual(crate::gate::FLOOR_DB)));
        captured(&[0; CAPTURE_SAMPLES]);
        assert!(super::heard().unwrap().sent);
        set_cleaning(above(Sensitivity::Automatic));

        drop(plug);
        assert_eq!(level(120), -100.0, "nothing after the call");
        assert!(DENOISE.lock().is_none());

        // The test needs no call.
        set_test(Some(true));
        assert!((0..5).map(level).fold(-100.0, f32::max) > -20.0);
        // Not live: nothing until enough was said, then that and no more.
        set_test(Some(false));
        let heard_back: Vec<f32> = (0..SAID * 2 + 20).map(level).collect();
        assert!(heard_back[..SAID - 1].iter().all(|level| *level == -100.0));
        assert!(heard_back[SAID + 5] > -20.0 && heard_back[SAID * 2 - 5] > -20.0);
        assert_eq!(heard_back[SAID * 2 + 5], -100.0);
        set_test(None);
        assert_eq!(level(0), -100.0);
        assert!(DENOISE.lock().is_none());
    }

    #[test]
    fn a_shared_screens_sound_ends_with_the_share() {
        let heard = Arc::new(AtomicU32::new(0));
        let count = heard.clone();
        let first = SharedPlug::new(|_| {});
        let second = SharedPlug::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        // The old one going late does not take the new one with it.
        drop(first);
        shared(&mut [0; PLAY_SAMPLES]);
        shared(&mut [0; 7]);
        drop(second);
        shared(&mut [0; PLAY_SAMPLES]);
        assert_eq!(heard.load(Ordering::Relaxed), 1);
    }
}
