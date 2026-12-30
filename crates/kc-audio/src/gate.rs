//! The microphone's level, and the input sensitivity gate that decides which
//! of its frames are sent.

/// The quietest level reported; digital silence reads as this.
pub const FLOOR_DB: f32 = -100.0;

/// The RMS level of interleaved samples in dBFS, at least [`FLOOR_DB`].
pub fn level_db(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return FLOOR_DB;
    }
    let energy: f64 = samples
        .iter()
        .map(|sample| f64::from(*sample) * f64::from(*sample))
        .sum();
    let rms = (energy / samples.len() as f64).sqrt() / 32_768.0;
    if rms <= 0.0 {
        return FLOOR_DB;
    }
    ((20.0 * rms.log10()) as f32).max(FLOOR_DB)
}

/// What decides whether the microphone is sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sensitivity {
    /// Above the room's own noise, as kubecord measures it.
    Automatic,
    /// At or above this level (dBFS).
    Manual(f32),
}

/// How long the gate stays open after the last loud frame, in 20 ms
/// frames: 400 ms, so the ends of words and short pauses are not cut.
pub const HOLD_FRAMES: u32 = 20;
/// In automatic mode, how far above the room's noise speech must be.
const AUTO_MARGIN_DB: f32 = 12.0;
/// In automatic mode, nothing quieter than this counts as speech.
const AUTO_MIN_DB: f32 = -60.0;
/// The measured noise level rises this much per quiet frame (1.5 dB a
/// second), so a louder room is learned slowly and speech is not mistaken
/// for it.
const NOISE_RISE_DB: f32 = 0.03;

/// What to do with one microphone frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateAction {
    /// Send it.
    Send,
    /// Hold it back; nothing was being sent.
    Skip,
    /// Hold it back, and end the speech that was being sent.
    EndSpeech,
}

/// The input sensitivity gate. It opens on the first frame loud enough
/// and closes [`HOLD_FRAMES`] after the last one.
#[derive(Clone, Debug)]
pub struct VoiceGate {
    open: bool,
    hold: u32,
    /// The room's noise level (automatic mode).
    noise_db: f32,
}

impl Default for VoiceGate {
    /// Starts open, as a call starts with speaking announced: the first
    /// quiet stretch then ends it properly.
    fn default() -> Self {
        Self {
            open: true,
            hold: HOLD_FRAMES,
            noise_db: AUTO_MIN_DB - AUTO_MARGIN_DB,
        }
    }
}

impl VoiceGate {
    /// Whether frames are being sent.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The level automatic mode currently needs, in dBFS.
    pub fn automatic_threshold(&self) -> f32 {
        (self.noise_db + AUTO_MARGIN_DB).max(AUTO_MIN_DB)
    }

    /// Whether a frame at `level` counts as speech.
    fn loud(&mut self, level: f32, sensitivity: Sensitivity) -> bool {
        match sensitivity {
            Sensitivity::Manual(threshold) => level >= threshold,
            Sensitivity::Automatic => {
                let loud = level >= self.automatic_threshold();
                // The room is the quietest it has been lately: drop to a
                // quieter level at once, rise slowly. Speech has pauses at
                // the room's level, so it cannot pull this up for long.
                if level < self.noise_db {
                    self.noise_db = level.max(FLOOR_DB);
                } else {
                    self.noise_db = (self.noise_db + NOISE_RISE_DB).min(level);
                }
                loud
            }
        }
    }

    /// Feeds one frame's level; `enabled` is false while muted.
    pub fn feed(&mut self, level: f32, sensitivity: Sensitivity, enabled: bool) -> GateAction {
        let loud = self.loud(level, sensitivity);
        if !enabled {
            self.hold = 0;
            return self.close();
        }
        if loud {
            self.open = true;
            self.hold = HOLD_FRAMES;
            return GateAction::Send;
        }
        if self.open && self.hold > 0 {
            self.hold -= 1;
            return GateAction::Send;
        }
        self.close()
    }

    fn close(&mut self) -> GateAction {
        if std::mem::replace(&mut self.open, false) {
            GateAction::EndSpeech
        } else {
            GateAction::Skip
        }
    }
}

/// The gate's threshold to show for `sensitivity`.
pub fn shown_threshold(gate: &VoiceGate, sensitivity: Sensitivity) -> f32 {
    match sensitivity {
        Sensitivity::Manual(threshold) => threshold,
        Sensitivity::Automatic => gate.automatic_threshold(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amplitude: i16) -> Vec<i16> {
        (0..1920)
            .map(|index| {
                if index % 2 == 0 {
                    amplitude
                } else {
                    -amplitude
                }
            })
            .collect()
    }

    #[test]
    fn levels_are_rms_in_dbfs() {
        assert_eq!(level_db(&[0; 1920]), FLOOR_DB);
        assert!((level_db(&tone(32_767)) - 0.0).abs() < 0.01);
        assert!((level_db(&tone(3277)) + 20.0).abs() < 0.05);
        assert!((level_db(&tone(328)) + 40.0).abs() < 0.1);
    }

    #[test]
    fn manual_gate_opens_at_once_and_holds_through_word_endings() {
        let mut gate = VoiceGate::default();
        let manual = Sensitivity::Manual(-40.0);
        // It starts open and closes after the hold.
        for _ in 0..HOLD_FRAMES {
            assert_eq!(gate.feed(-70.0, manual, true), GateAction::Send);
        }
        assert_eq!(gate.feed(-70.0, manual, true), GateAction::EndSpeech);
        assert_eq!(gate.feed(-70.0, manual, true), GateAction::Skip);
        // Speech opens it on its first frame.
        assert_eq!(gate.feed(-30.0, manual, true), GateAction::Send);
        assert!(gate.is_open());
        // A pause shorter than the hold keeps it open.
        for _ in 0..HOLD_FRAMES - 1 {
            assert_eq!(gate.feed(-55.0, manual, true), GateAction::Send);
        }
        assert_eq!(gate.feed(-35.0, manual, true), GateAction::Send);
        for _ in 0..HOLD_FRAMES {
            assert_eq!(gate.feed(-55.0, manual, true), GateAction::Send);
        }
        assert_eq!(gate.feed(-55.0, manual, true), GateAction::EndSpeech);
        // Exactly at the threshold counts as speech.
        assert_eq!(gate.feed(-40.0, manual, true), GateAction::Send);
    }

    #[test]
    fn muting_ends_speech_at_once() {
        let mut gate = VoiceGate::default();
        let manual = Sensitivity::Manual(-40.0);
        assert_eq!(gate.feed(-20.0, manual, true), GateAction::Send);
        assert_eq!(gate.feed(-20.0, manual, false), GateAction::EndSpeech);
        assert_eq!(gate.feed(-20.0, manual, false), GateAction::Skip);
        // Unmuted while talking: sent again straight away.
        assert_eq!(gate.feed(-20.0, manual, true), GateAction::Send);
    }

    #[test]
    fn automatic_gate_learns_the_room() {
        let mut gate = VoiceGate::default();
        let auto = Sensitivity::Automatic;
        // A noisy room at -45 dB: after a while the noise alone is not
        // sent.
        let mut last = GateAction::Send;
        for _ in 0..2000 {
            last = gate.feed(-45.0, auto, true);
        }
        assert_eq!(last, GateAction::Skip);
        assert!((gate.automatic_threshold() - (-33.0)).abs() < 0.5);
        // Speech well above it is sent.
        assert_eq!(gate.feed(-20.0, auto, true), GateAction::Send);
        // A quieter room is learned at once.
        for _ in 0..HOLD_FRAMES + 1 {
            gate.feed(-80.0, auto, true);
        }
        assert_eq!(gate.automatic_threshold(), AUTO_MIN_DB);
        // Low-level hiss under the minimum never opens it.
        assert_eq!(gate.feed(-65.0, auto, true), GateAction::Skip);
        // Ten seconds of unbroken speech raise the estimate a little, and
        // the next pause puts it back.
        for _ in 0..500 {
            assert_eq!(gate.feed(-20.0, auto, true), GateAction::Send);
        }
        assert!(gate.automatic_threshold() < -50.0);
        gate.feed(-80.0, auto, true);
        assert_eq!(gate.automatic_threshold(), AUTO_MIN_DB);
    }
}
