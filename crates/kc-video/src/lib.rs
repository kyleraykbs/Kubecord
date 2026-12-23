//! Video between a capture and the network, and back to a decoder: what every
//! platform does with it, whatever it captures, encodes and decodes with.

pub mod adapt;
pub mod delay;
pub mod feed;
pub mod frames;
pub mod h264;
pub mod keyframes;
pub mod plug;
pub mod settings;
pub mod steer;
