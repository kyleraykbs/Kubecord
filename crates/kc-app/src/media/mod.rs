//! The sound and video a session uses, as this platform does them: the
//! microphone and speakers of a call, a camera, a shared screen, and the
//! video that arrives.
//!
//! The sessions use these types by these names and know nothing of what is
//! behind them, so a platform's backend is a module with the same names,
//! chosen at build time. With the `gstreamer` feature they are kc-media's.
//! Without it (Android) calls have their sound through [`plugged`], and
//! [`none`] stands in for the rest: no cameras, screens or video. A desktop
//! where kc-media builds only needs the feature.

#[cfg(feature = "gstreamer")]
pub use kc_media::{Error, adapt, audio, decode, delay, portal, receive, share_audio, thumbnail, video};

/// The window a screen picker belongs to.
#[cfg(feature = "gstreamer")]
pub type PickerParent = kc_media::portal::PickerParent;

#[cfg(not(feature = "gstreamer"))]
mod none;
#[cfg(not(feature = "gstreamer"))]
mod plugged;
#[cfg(not(feature = "gstreamer"))]
pub use none::*;
#[cfg(not(feature = "gstreamer"))]
pub use plugged::{audio, receive};
