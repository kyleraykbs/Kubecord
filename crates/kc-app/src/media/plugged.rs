//! A call's sound and video where the app runs the recorder, the player, the
//! camera and the codecs itself (see [`kc_audio::plug`] and
//! [`kc_video::plug`]): the same gate, mixer, bitrate controller and pacing
//! as the desktop's. Before the app plugs in a camera and a screen, starting
//! one says there is none.

pub use kc_video::{adapt, delay};

/// What has no value: a screen picker of our own. The phone asks for the
/// screen itself, before a stream starts.
#[derive(Clone, Copy, Debug)]
pub enum Never {}

#[derive(Debug)]
pub enum Error {
    /// The person closed the picker.
    Cancelled,
    Unavailable,
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "cancelled",
            Self::Unavailable => "not available on this device",
            Self::Failed(why) => why,
        })
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
pub type PickerParent = Never;

pub mod audio {
    use std::sync::Arc;
    use std::time::Duration;

    use kc_audio::plug::{Plug, SharedPlug};
    use kc_audio::send::{StreamEncoder, StreamGain};
    pub use kc_audio::send::{Sending, set_channel_bitrate, set_sending};
    use kc_video::delay::DelayedSender;
    use kc_voice::VoiceHandle;

    use super::receive::ReceiveStats;
    use super::{Error, share_audio::AudioShare};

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

    /// The sound sent with a shared screen: what the phone's other apps play.
    pub struct ScreenAudio {
        _frames: SharedPlug,
        voice: VoiceHandle,
        gain: StreamGain,
    }

    impl ScreenAudio {
        pub fn start(voice: VoiceHandle, bitrate: u32, delay_ms: u64, _: AudioShare, gain: f32) -> super::Result<Self> {
            let phone = kc_video::plug::phone().ok_or(Error::Unavailable)?;
            let mut encoder = StreamEncoder::new(bitrate, gain).map_err(|error| Error::Failed(error.to_string()))?;
            let gain = encoder.gain();
            voice.set_speaking(2); // SOUNDSHARE
            let send = voice.clone();
            let delayed = DelayedSender::start(Duration::from_millis(delay_ms), move |packet, frame_ms| {
                send.send_soundshare_audio(packet, frame_ms)
            });
            let frames = SharedPlug::new(move |frame| {
                if let Some(packet) = encoder.encode(frame) {
                    delayed.send(packet, 20);
                }
            });
            phone.sound(true);
            Ok(Self { _frames: frames, voice, gain })
        }

        pub fn set_gain(&self, gain: f32) {
            self.gain.set(gain);
        }
    }

    impl Drop for ScreenAudio {
        fn drop(&mut self) {
            if let Some(phone) = kc_video::plug::phone() {
                phone.sound(false);
            }
            self.voice.set_speaking(0);
        }
    }
}

pub mod receive {
    pub use kc_audio::receive::{Buffering, ReceiveStats, set_buffering};
}

pub mod decode {
    pub use kc_video::feed::VideoFeed;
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

    /// The phone's camera. Which way it looks is the phone's to change,
    /// also while it runs.
    #[derive(Clone, Copy, Debug)]
    pub struct CameraAccess;

    impl CameraAccess {
        pub fn select(&self, _node_id: u32) -> Option<CameraCast> {
            Some(CameraCast { name: "camera".to_owned() })
        }
    }

    pub struct CameraCast {
        pub name: String,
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
    use super::Error;

    pub fn keyframe_jpeg(keyframe: &[u8]) -> super::Result<Vec<u8>> {
        kc_video::plug::phone()
            .ok_or(Error::Unavailable)?
            .still(keyframe)
            .ok_or_else(|| Error::Failed("the keyframe could not be decoded".to_owned()))
    }
}

pub mod video {
    use std::time::Duration;

    pub use kc_video::frames::{EncodedFrame, FrameTap, is_keyframe};
    use kc_video::plug::{Capture, Kind};
    pub use kc_video::settings::VideoSettings;

    use super::portal::{CameraCast, ScreenCast};
    use super::{Error, Result};

    /// The longest a camera may take to open.
    const CAMERA_LIMIT: Duration = Duration::from_secs(6);

    pub struct PreparedCapture {
        pub source: VideoSource,
        pub tap: FrameTap,
    }

    impl PreparedCapture {
        /// The screen the person just agreed to share. Its frames go nowhere
        /// until the stream takes them.
        pub fn screen(settings: &VideoSettings) -> Result<Self> {
            let tap = FrameTap::default();
            let source = Capture::start(Kind::Screen, settings, tap.sink()).ok_or(Error::Unavailable)?;
            Ok(Self { source: VideoSource(source), tap })
        }
    }

    /// A camera or screen being sent.
    pub struct VideoSource(Capture);

    impl VideoSource {
        pub fn screen(
            screen: ScreenCast,
            _settings: VideoSettings,
            _on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        ) -> Result<Self> {
            match screen.0 {}
        }

        pub fn camera_portal(
            _camera: CameraCast,
            settings: VideoSettings,
            on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        ) -> Result<Self> {
            let capture = Capture::start(Kind::Camera, &settings, on_frame).ok_or(Error::Unavailable)?;
            capture.wait_for_picture(CAMERA_LIMIT).map_err(Error::Failed)?;
            Ok(Self(capture))
        }

        pub fn adapted(&self) -> (Option<u32>, Option<u32>) {
            self.0.adapted()
        }
    }

    impl std::ops::Deref for VideoSource {
        type Target = Capture;

        fn deref(&self) -> &Capture {
            &self.0
        }
    }
}
