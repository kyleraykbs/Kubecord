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
#[cfg(target_os = "macos")]
pub use macos::{portal, share_audio};
pub mod processing;
pub mod receive;
#[cfg(target_os = "linux")]
pub mod share_audio;
#[cfg(windows)]
pub use windows::share_audio;
pub mod sound;
mod sources;
pub mod stills;
pub mod thumbnail;
#[cfg(feature = "webrtc-apm")]
mod apm;
pub mod video;
pub mod voice_message;

#[cfg(windows)]
mod windows;
#[cfg(target_os = "macos")]
mod macos;

pub use error::{Error, Result};

/// Initialises GStreamer once for the process.
pub fn init() -> Result<()> {
    #[cfg(windows)]
    return windows::startup::init();
    #[cfg(not(windows))]
    gstreamer::init().map_err(|error| Error::Message(format!("gstreamer init: {error}")))
}

/// Keeps FFmpeg's decoders in `bin`, now and later, from decoding straight
/// into buffers of the element after them. Such a buffer can turn up with the
/// size a video is stored in (432x240 for one of 426x240), and gst-libav then
/// ends the whole program ("video meta uses ..."). Decoders made by name set
/// `direct-rendering` themselves.
pub fn decode_safely(bin: &gstreamer::Bin) {
    use gstreamer::prelude::*;
    bin.connect_deep_element_added(|_, _, element| {
        if element.find_property("direct-rendering").is_some() {
            element.set_property("direct-rendering", false);
        }
    });
}

/// How long something may take before it counts as stuck: `secs` for a person
/// waiting, and far longer in tests, which may run on a slow computer.
pub(crate) const fn patience(secs: u64) -> std::time::Duration {
    std::time::Duration::from_secs(if cfg!(test) { 120 } else { secs })
}

/// In tests: waits until `what` holds, however long a slow computer takes.
/// False if it never does.
#[cfg(test)]
pub(crate) fn until(mut what: impl FnMut() -> bool) -> bool {
    let began = std::time::Instant::now();
    while began.elapsed() < std::time::Duration::from_secs(300) {
        if what() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    what()
}
