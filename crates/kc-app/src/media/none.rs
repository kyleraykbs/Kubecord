//! No sound or video devices: everything that would open one says so, and
//! what cannot exist without one cannot be made.

/// What has no value: a capture that never starts.
#[derive(Clone, Copy, Debug)]
pub enum Never {}

#[derive(Debug)]
pub enum Error {
    /// The person closed the picker.
    Cancelled,
    Unavailable,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "cancelled",
            Self::Unavailable => "not available on this device yet",
        })
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
pub type PickerParent = Never;

pub mod audio {
    use kc_voice::VoiceHandle;

    use super::{Error, Never, Result, receive::ReceiveStats, share_audio::AudioShare};

    /// A call's microphone and speakers.
    pub struct VoiceAudio(Never);

    impl VoiceAudio {
        pub fn start(_voice: VoiceHandle, _on_speaking: impl Fn(bool) + Send + 'static) -> Result<Self> {
            Err(Error::Unavailable)
        }
        pub fn set_volume(&self, _user_id: u64, _volume: f32) {
            match self.0 {}
        }
        pub fn set_mic_enabled(&self, _enabled: bool) {
            match self.0 {}
        }
        pub fn set_deafened(&self, _deafened: bool) {
            match self.0 {}
        }
        pub fn push_remote(&self, _user_id: u64, _ssrc: u32, _sequence: u16, _timestamp: u32, _opus: &[u8]) {
            match self.0 {}
        }
        pub fn log_receive_trouble(&self) {
            match self.0 {}
        }
        pub fn remove_remote(&self, _user_id: u64) {
            match self.0 {}
        }
        pub fn receive_stats(&self) -> ReceiveStats {
            match self.0 {}
        }
    }

    /// The sound sent with a shared screen.
    pub struct ScreenAudio(Never);

    impl ScreenAudio {
        pub fn start(
            _voice: VoiceHandle,
            _bitrate: i32,
            _delay_ms: u64,
            _share: AudioShare,
            _gain: f32,
        ) -> Result<Self> {
            Err(Error::Unavailable)
        }
        pub fn set_gain(&self, _gain: f32) {
            match self.0 {}
        }
    }
}

pub mod receive {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ReceiveStats;
}

pub mod decode {
    /// Someone's video as it arrives. Nothing decodes it here.
    #[derive(Default)]
    pub struct VideoFeed;

    impl VideoFeed {
        pub fn push(&self, _frame: Vec<u8>, _keyframe: bool) {}
    }
}

pub mod delay {
    use std::time::Duration;

    /// Holds captured frames back for a stream's delay. No capture, no
    /// frames.
    pub struct DelayedSender<T>(std::marker::PhantomData<fn(T)>);

    impl<T> Clone for DelayedSender<T> {
        fn clone(&self) -> Self {
            Self(std::marker::PhantomData)
        }
    }

    impl<T: Send + 'static> DelayedSender<T> {
        pub fn start_with_limit_and_keep(
            _delay: Duration,
            _max_extra_latency: Option<Duration>,
            _keep: impl Fn(&T) -> bool + Send + 'static,
            _send: impl FnMut(T, u32) + Send + 'static,
        ) -> Self {
            Self(std::marker::PhantomData)
        }
        pub fn send(&self, _item: T, _frame_ms: u32) {}
    }
}

pub mod portal {
    use super::{Error, Never, PickerParent, Result};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ShareSources {
        ScreenOrWindow,
        Screen,
        Window,
    }

    pub struct ScreenCast(pub(super) Never);

    pub async fn request_sources(_parent: Option<&PickerParent>, _sources: ShareSources) -> Result<ScreenCast> {
        Err(Error::Unavailable)
    }

    #[derive(Clone, Debug)]
    pub struct CameraChoice {
        pub node_id: u32,
        pub name: String,
    }

    #[derive(Clone, Debug)]
    pub struct CameraAccess(Never);

    impl CameraAccess {
        pub fn select(&self, _node_id: u32) -> Option<CameraCast> {
            match self.0 {}
        }
    }

    pub struct CameraCast {
        pub name: String,
        pub(super) never: Never,
    }
}

pub mod share_audio {
    /// Where a stream's sound comes from.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum AudioShare {
        Desktop,
    }
}

pub mod thumbnail {
    pub fn keyframe_jpeg(_keyframe: &[u8]) -> super::Result<Vec<u8>> {
        Err(super::Error::Unavailable)
    }
}

/// The bitrate controller's words (kc-media's `adapt`, which needs no
/// GStreamer and can move here once a phone captures video).
pub mod adapt {
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Report {
        pub sent: u32,
        pub lost: u32,
        pub ceiling_kbps: u32,
        pub rtt_ms: Option<u32>,
    }

    #[derive(Clone, Debug)]
    pub struct Memory(super::Never);
}

pub mod video {
    use std::time::Duration;

    use super::adapt::{Memory, Report};
    use super::portal::{CameraCast, ScreenCast};
    use super::{Never, Result};

    pub struct EncodedFrame {
        pub data: Vec<u8>,
        pub duration_ms: u32,
    }

    /// Only the settings the sessions read.
    #[derive(Clone, Debug, Default)]
    pub struct VideoSettings {
        pub fps: u32,
        pub bitrate_kbps: u32,
        pub keyframe_secs: u32,
        pub drop_frames_after_ms: u32,
        pub retransmit_ms: u32,
        pub loss_keyframe_ms: u32,
        pub keyframe_gap_secs: u32,
        pub send_twice: bool,
    }

    /// Where a capture's frames go. No capture, no frames.
    #[derive(Clone, Default)]
    pub struct FrameTap;

    impl FrameTap {
        pub fn set(&self, _sink: impl FnMut(EncodedFrame) + Send + 'static) {}
        pub fn clear(&self) {}
        pub fn sink(&self) -> impl FnMut(EncodedFrame) + Send + 'static {
            |_| {}
        }
    }

    pub struct PreparedCapture {
        pub source: VideoSource,
        pub tap: FrameTap,
    }

    pub struct VideoSource(Never);

    impl VideoSource {
        pub fn screen(
            screen: ScreenCast,
            _settings: VideoSettings,
            _on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        ) -> Result<Self> {
            match screen.0 {}
        }
        pub fn camera_portal(
            camera: CameraCast,
            _settings: VideoSettings,
            _on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        ) -> Result<Self> {
            match camera.never {}
        }
        pub fn set_keyframe_gap(&self, _gap: Duration) {
            match self.0 {}
        }
        pub fn adapt(&self, _settings: &VideoSettings, _memory: Option<Memory>) {
            match self.0 {}
        }
        pub fn memory(&self) -> Option<Memory> {
            match self.0 {}
        }
        pub fn retune(&self, _settings: &VideoSettings) {
            match self.0 {}
        }
        pub fn adapted(&self) -> (Option<u32>, Option<u32>) {
            match self.0 {}
        }
        pub fn network_report(&self, _report: Report) {
            match self.0 {}
        }
        pub fn failed(&self) -> Option<String> {
            match self.0 {}
        }
        pub fn quiet_for(&self) -> Option<Duration> {
            match self.0 {}
        }
        pub fn force_keyframe(&self) {
            match self.0 {}
        }
    }

    /// Whether a captured frame is a keyframe. Nothing is captured.
    pub fn is_keyframe(_annexb: &[u8]) -> bool {
        false
    }
}
