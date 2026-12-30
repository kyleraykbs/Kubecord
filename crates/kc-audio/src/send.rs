//! The microphone on its way out: gain, the input sensitivity gate, and Opus.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use kc_voice::VoiceHandle;
use opus2::{Application, Channels, Encoder};
use parking_lot::RwLock;
use tracing::debug;

use crate::error::{Error, Result};
use crate::gate::{GateAction, Sensitivity, VoiceGate, level_db, shown_threshold};

const SAMPLE_RATE: u32 = 48_000;
/// Milliseconds in one frame.
const FRAME_MS: u32 = 20;

/// How the microphone is sent: settings for a weak connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sending {
    /// Bitrate in kbps; 0 follows the voice channel's own, as Discord does.
    pub bitrate_kbps: u32,
    /// How much loss the encoder plans for, in percent: it puts that much
    /// recovery data in each packet, so listeners can rebuild packets that
    /// never arrive. 0 turns the recovery data off.
    pub loss_percent: u32,
    /// One channel, as a voice has it. Else left and right go out apart.
    pub mono: bool,
}

impl Sending {
    pub const DEFAULT: Self = Self {
        bitrate_kbps: 0,
        loss_percent: 10,
        mono: true,
    };
}

static SENDING: RwLock<Sending> = RwLock::new(Sending::DEFAULT);
/// The voice channel's bitrate, in bits per second.
static CHANNEL_BITRATE: AtomicU32 = AtomicU32::new(64_000);

/// Sets how the microphone is sent; a call follows from its next frame.
pub fn set_sending(sending: Sending) {
    *SENDING.write() = sending;
}

/// The bitrate of the voice channel being joined (bits per second).
pub fn set_channel_bitrate(bits: u32) {
    CHANNEL_BITRATE.store(bits, Ordering::Relaxed);
}

/// Whether the microphone goes out as one channel.
pub fn mono() -> bool {
    SENDING.read().mono
}

/// Both channels of interleaved stereo as what is in the middle of them.
pub fn to_middle(frame: &mut [i16]) {
    for pair in frame.as_chunks_mut::<2>().0 {
        let middle = ((i32::from(pair[0]) + i32::from(pair[1])) / 2) as i16;
        *pair = [middle; 2];
    }
}

/// Encodes the microphone as the settings have it, and follows them.
struct MicEncoder {
    inner: Encoder,
    mono: bool,
    /// The bitrate and loss it was set up for.
    applied: Option<(i32, i32)>,
}

impl MicEncoder {
    fn new(mono: bool) -> Result<Self> {
        // `Voip` favours speech. Who sends both channels may play music.
        let (channels, application) =
            if mono { (Channels::Mono, Application::Voip) } else { (Channels::Stereo, Application::Audio) };
        let inner = Encoder::new(SAMPLE_RATE, channels, application)
            .map_err(|error| Error(format!("opus encoder: {error}")))?;
        Ok(Self { inner, mono, applied: None })
    }

    /// Encodes a frame of interleaved stereo.
    fn encode(&mut self, frame: &[i16], mono: bool, (bits, loss): (i32, i32)) -> Result<Vec<u8>> {
        if self.mono != mono {
            *self = Self::new(mono)?;
        }
        if self.applied != Some((bits, loss)) {
            let _ = self.inner.set_bitrate(opus2::Bitrate::Bits(bits));
            let _ = self.inner.set_inband_fec(loss > 0);
            let _ = self.inner.set_packet_loss_perc(loss);
            tracing::info!(bits, loss, mono, "microphone encoder set");
            self.applied = Some((bits, loss));
        }
        let packet = if mono {
            let one: Vec<i16> = frame.as_chunks::<2>().0.iter().map(|pair| pair[0]).collect();
            self.inner.encode_vec(&one, 4000)
        } else {
            self.inner.encode_vec(frame, 4000)
        };
        packet.map_err(|error| Error(format!("opus encode: {error}")))
    }
}

/// The encoder settings now: bitrate (bits per second) and loss percent.
fn sending_now() -> (i32, i32) {
    let sending = *SENDING.read();
    let bits = match sending.bitrate_kbps {
        0 => CHANNEL_BITRATE.load(Ordering::Relaxed),
        kbps => kbps * 1000,
    };
    (bits.clamp(8_000, 384_000) as i32, sending.loss_percent.min(100) as i32)
}

/// Where the microphone's packets go: a call, or a test's loopback.
pub trait Outlet: Send {
    fn packet(&self, opus: Vec<u8>, ms: u32);
    /// Nothing is said for `ms`.
    fn skip(&self, ms: u32);
    /// What was being said is over.
    fn end(&self, ms: u32);
}

impl Outlet for VoiceHandle {
    fn packet(&self, opus: Vec<u8>, ms: u32) {
        self.send_audio(opus, ms);
    }
    fn skip(&self, ms: u32) {
        self.skip_audio(ms);
    }
    fn end(&self, ms: u32) {
        self.end_talk_burst(ms);
    }
}

/// What became of one microphone frame.
#[derive(Clone, Copy, Debug)]
pub struct Heard {
    pub level_db: f32,
    pub sent: bool,
    /// The level the gate needs right now.
    pub threshold_db: f32,
}

/// One call's microphone: takes 20 ms frames as they are captured.
pub struct Microphone {
    outlet: Box<dyn Outlet>,
    on_speaking: Box<dyn Fn(bool) + Send>,
    encoder: MicEncoder,
    enabled: Arc<AtomicBool>,
    gate: VoiceGate,
    /// Whether the local ring shows speech.
    speaking: bool,
    first: bool,
}

impl Microphone {
    /// `on_speaking` is called, from the capture thread, when the local user
    /// starts or stops speaking.
    pub fn new(outlet: impl Outlet + 'static, on_speaking: impl Fn(bool) + Send + 'static) -> Result<Self> {
        Ok(Self {
            outlet: Box::new(outlet),
            on_speaking: Box::new(on_speaking),
            encoder: MicEncoder::new(mono())?,
            enabled: Arc::new(AtomicBool::new(true)),
            gate: VoiceGate::default(),
            speaking: false,
            first: true,
        })
    }

    /// The switch that mutes it.
    pub fn enabled(&self) -> Arc<AtomicBool> {
        self.enabled.clone()
    }

    /// Sends one frame (20 ms of interleaved stereo at 48 kHz) if it is loud
    /// enough. A pause ends with silence frames and the speaking flag off,
    /// as the official clients do; the next loud frame turns it on again.
    pub fn frame(&mut self, mut frame: Vec<i16>, sensitivity: Sensitivity) -> Heard {
        crate::gain::apply_gain(&mut frame, crate::gain::input_gain());
        let level = level_db(&frame);
        let action = self.gate.feed(level, sensitivity, self.enabled.load(Ordering::Relaxed));
        let heard = Heard {
            level_db: level,
            sent: action == GateAction::Send,
            threshold_db: shown_threshold(&self.gate, sensitivity),
        };
        match action {
            GateAction::Send => {}
            GateAction::Skip => {
                self.outlet.skip(FRAME_MS);
                return heard;
            }
            GateAction::EndSpeech => {
                self.outlet.end(FRAME_MS);
                if std::mem::take(&mut self.speaking) {
                    (self.on_speaking)(false);
                }
                return heard;
            }
        }
        if !std::mem::replace(&mut self.speaking, true) {
            (self.on_speaking)(true);
        }
        match self.encoder.encode(&frame, mono(), sending_now()) {
            Ok(packet) => {
                if std::mem::take(&mut self.first) {
                    tracing::info!(bytes = packet.len(), "first microphone opus frame");
                }
                self.outlet.packet(packet, FRAME_MS);
            }
            Err(error) => debug!(%error, "opus encode failed"),
        }
        heard
    }
}

/// The sound sent with a shared screen: gain and Opus, in stereo.
pub struct StreamEncoder {
    encoder: Encoder,
    gain: Arc<AtomicU32>,
}

/// How loud viewers hear a shared screen; changes the next frame.
#[derive(Clone)]
pub struct StreamGain(Arc<AtomicU32>);

impl StreamGain {
    /// A linear multiplier, `1.0` = unchanged.
    pub fn set(&self, gain: f32) {
        self.0.store(gain.max(0.0).to_bits(), Ordering::Relaxed);
    }
}

impl StreamEncoder {
    pub fn new(bitrate: u32, gain: f32) -> Result<Self> {
        let mut encoder = Encoder::new(SAMPLE_RATE, Channels::Stereo, Application::Audio)
            .map_err(|error| Error(format!("opus encoder: {error}")))?;
        let _ = encoder.set_bitrate(opus2::Bitrate::Bits(bitrate as i32));
        let _ = encoder.set_inband_fec(false);
        Ok(Self { encoder, gain: Arc::new(AtomicU32::new(gain.max(0.0).to_bits())) })
    }

    pub fn gain(&self) -> StreamGain {
        StreamGain(self.gain.clone())
    }

    /// One frame (20 ms of interleaved stereo at 48 kHz) as a packet.
    pub fn encode(&mut self, frame: &mut [i16]) -> Option<Vec<u8>> {
        crate::gain::apply_gain(frame, f32::from_bits(self.gain.load(Ordering::Relaxed)));
        self.encoder
            .encode_vec(frame, 4000)
            .inspect_err(|error| debug!(%error, "screen audio encode failed"))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus2::Decoder;

    const FRAME_INTERLEAVED: usize = 1920;

    /// The microphone hears something on its left side alone.
    #[test]
    fn a_microphone_is_sent_as_one_channel_or_as_two() {
        let left: Vec<i16> = (0..FRAME_INTERLEAVED)
            .map(|n| if n % 2 == 0 { ((n as f32 * 0.03).sin() * 12_000.0) as i16 } else { 0 })
            .collect();
        let mut encoder = MicEncoder::new(true).unwrap();
        // The switch is turned while it runs, and back.
        for mono in [true, false, true] {
            let mut decoder = Decoder::new(SAMPLE_RATE, Channels::Stereo).unwrap();
            let mut heard = vec![0i16; FRAME_INTERLEAVED];
            for _ in 0..10 {
                let mut frame = left.clone();
                if mono {
                    to_middle(&mut frame);
                }
                let packet = encoder.encode(&frame, mono, (64_000, 10)).unwrap();
                assert_eq!((packet[0] >> 2) & 1 == 1, !mono, "the packet says so itself");
                decoder.decode(&packet, &mut heard, false).unwrap();
            }
            let level = |side: usize| crate::gate::level_db(&heard.iter().skip(side).step_by(2).copied().collect::<Vec<_>>());
            assert!(level(0) > -20.0, "mono {mono}: {}", level(0));
            if mono {
                assert!((level(0) - level(1)).abs() < 0.5, "the same on both sides");
            } else {
                assert!(level(0) - level(1) > 20.0, "left {} right {}", level(0), level(1));
            }
        }
    }
}
