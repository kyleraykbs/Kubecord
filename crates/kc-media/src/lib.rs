//! GStreamer capture, codecs and rendering for kubecord.

pub mod audio;
pub mod decode;
mod denoise;
pub mod decoders;
pub mod delay;
pub mod devices;
mod elements;
pub mod error;
pub mod adapt;
pub mod lottie;
pub mod h264;
pub mod mjpeg;
#[cfg(target_os = "linux")]
pub mod portal;
#[cfg(windows)]
pub use windows::{diagnose, portal, startup};
pub mod processing;
pub mod receive;
#[cfg(target_os = "linux")]
pub mod share_audio;
#[cfg(windows)]
pub use windows::share_audio;
pub mod sound;
mod sources;
pub mod thumbnail;
#[cfg(feature = "webrtc-apm")]
mod apm;
pub mod video;
pub mod voice_message;

#[cfg(windows)]
mod windows;

pub use error::{Error, Result};

/// Initialises GStreamer once for the process.
pub fn init() -> Result<()> {
    #[cfg(windows)]
    return windows::startup::init();
    #[cfg(not(windows))]
    gstreamer::init().map_err(|error| Error::Message(format!("gstreamer init: {error}")))
}
