//! A call's sound between the sound devices and the network, the same on every
//! platform: the microphone's gate and encoder ([`send`]), and everyone
//! else's buffering, decoding and mixing ([`receive`]). It opens no device:
//! kc-media plugs it into GStreamer, the Android app into the phone's own
//! recorder and player.

pub mod denoise;
pub mod error;
pub mod gain;
pub mod gate;
pub mod plug;
pub mod receive;
pub mod send;
pub mod tone;
pub mod waveform;

pub use error::{Error, Result};
