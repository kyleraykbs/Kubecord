//! The sound and video a session uses, as this platform does them: the
//! microphone and speakers of a call, a camera, a shared screen, and the
//! video that arrives.
//!
//! The sessions use these types by these names and know nothing of what is
//! behind them, so a platform's backend is a module with the same names,
//! chosen at build time. With the `gstreamer` feature they are kc-media's.
//! Without it (Android) they are [`plugged`]: the app records, plays,
//! captures, encodes and decodes with the phone's own means. A desktop where
//! kc-media builds only needs the feature.

#[cfg(feature = "gstreamer")]
pub use kc_media::{Error, adapt, audio, decode, delay, portal, receive, share_audio, thumbnail, video};

/// The window a screen picker belongs to.
#[cfg(feature = "gstreamer")]
pub type PickerParent = kc_media::portal::PickerParent;

#[cfg(not(feature = "gstreamer"))]
mod plugged;
#[cfg(not(feature = "gstreamer"))]
pub use plugged::*;

/// The phone's camera, where the platform has no picker of its own to ask.
/// Which one looks is the phone's to choose.
#[cfg(not(feature = "gstreamer"))]
pub fn phone_camera() -> Option<portal::CameraAccess> {
    Some(portal::CameraAccess)
}

/// The screen the person already agreed to share, captured but not yet sent.
#[cfg(not(feature = "gstreamer"))]
pub fn phone_screen(settings: &video::VideoSettings) -> Result<video::PreparedCapture> {
    video::PreparedCapture::screen(settings)
}

// A desktop asks through its portals. Here so that what is built for phones
// also builds in a workspace whose desktop app turns `gstreamer` on.
#[cfg(feature = "gstreamer")]
pub fn phone_camera() -> Option<portal::CameraAccess> {
    None
}

#[cfg(feature = "gstreamer")]
pub fn phone_screen(_: &video::VideoSettings) -> Result<video::PreparedCapture, Error> {
    Err(Error::Cancelled)
}
