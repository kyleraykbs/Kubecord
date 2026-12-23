//! What GStreamer does not do for us on Windows: listing windows, screens
//! and programs with sound.

pub mod diagnose;
pub(crate) mod endpoints;
pub mod portal;
pub(crate) mod sessions;
pub mod share_audio;
pub mod startup;
pub(crate) mod surfaces;
