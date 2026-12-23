//! A call's sound where the app runs the recorder and the player itself (see
//! [`kc_audio::plug`]): the same encoder, gate and mixer as the desktop's.

pub mod audio {
    use std::sync::Arc;

    use kc_audio::plug::Plug;
    pub use kc_audio::send::{Sending, set_channel_bitrate, set_sending};
    use kc_voice::VoiceHandle;

    pub use super::super::none::ScreenAudio;
    use super::receive::ReceiveStats;

    /// A call's microphone and speakers.
    pub struct VoiceAudio(Arc<Plug>);

    impl VoiceAudio {
        pub fn start(voice: VoiceHandle, on_speaking: impl Fn(bool) + Send + 'static) -> kc_audio::Result<Self> {
            Plug::new(voice, on_speaking).map(Self)
        }
        pub fn set_volume(&self, user_id: u64, volume: f32) {
            self.0.people.set_volume(user_id, volume);
        }
        pub fn set_mic_enabled(&self, enabled: bool) {
            self.0.set_mic_enabled(enabled);
        }
        pub fn set_deafened(&self, deafened: bool) {
            self.0.set_deafened(deafened);
        }
        pub fn push_remote(&self, user_id: u64, ssrc: u32, sequence: u16, timestamp: u32, opus: &[u8]) {
            self.0.people.push(user_id, ssrc, sequence, timestamp, opus);
        }
        pub fn log_receive_trouble(&self) {
            self.0.people.log_trouble();
        }
        pub fn remove_remote(&self, user_id: u64) {
            self.0.people.remove(user_id);
        }
        pub fn receive_stats(&self) -> ReceiveStats {
            self.0.people.stats()
        }
    }
}

pub mod receive {
    pub use kc_audio::receive::{Buffering, ReceiveStats, set_buffering};
}
