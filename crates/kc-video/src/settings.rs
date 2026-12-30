//! How video is captured, encoded and protected.

/// Encoder choice for a capture pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderPreference {
    /// Prefer VA-API and fall back to x264 if it cannot start.
    Auto,
    /// Force the software x264 encoder.
    Cpu,
}

/// Settings shared by camera and screen capture.
#[derive(Clone, Debug)]
pub struct VideoSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// Seconds between IDR keyframes.
    /// Zero sends keyframes only when asked for (a viewer's request, or
    /// lost packets), as WebRTC senders do.
    pub keyframe_secs: u32,
    /// Maximum extra delay before a captured frame is dropped instead of sent.
    /// `0` disables dropping.
    pub drop_frames_after_ms: u32,
    /// Drop old buffers in the capture pipeline instead of building latency.
    pub leaky_queue: bool,
    /// How long sent packets stay available for retransmission after a
    /// network dropout. `0` disables retransmission.
    pub retransmit_ms: u32,
    /// x264 preset; `zerolatency` tuning is always applied.
    pub preset: String,
    pub encoder: EncoderPreference,
    /// Which of a camera's formats to capture.
    pub camera_format: CameraFormat,
    /// Lower the bitrate while packets are being lost and bring it back
    /// when the connection is clean; `bitrate_kbps` is then the most used.
    pub adaptive_bitrate: bool,
    /// Least time between keyframes sent because packets were lost.
    pub loss_keyframe_ms: u32,
    /// Send a keyframe when none has gone out for this many seconds, so a
    /// viewer who lost packets on their own connection recovers without
    /// having to ask. Zero: only when asked or on loss.
    pub keyframe_gap_secs: u32,
    /// Send every video packet a second time, 20 ms later.
    pub send_twice: bool,
    /// The least an adapting bitrate goes down to, in kbit/s. Zero: three
    /// tenths of `bitrate_kbps`.
    pub bitrate_floor_kbps: u32,
    /// Keep an adapting bitrate under the receiver's bandwidth estimate.
    /// Off when the top of the range was set by hand: Discord's estimate
    /// for a stream sits near 4 Mbit/s whatever the connection carries.
    pub bitrate_follows_estimate: bool,
    /// Let the framerate follow the network too, between this and `fps`.
    /// Zero (or `fps` and above) keeps the framerate fixed.
    pub fps_floor: u32,
    /// With an adapting bitrate, the most it climbs to; `bitrate_kbps` is
    /// what it starts at. Zero: `bitrate_kbps`.
    pub bitrate_top_kbps: u32,
    /// With both adapting, which is kept longest.
    pub adapt_priority: AdaptPriority,
}

/// With the framerate adapting too, how readily it gives way when the
/// bitrate comes down. (The bitrate itself always follows the network: held
/// up, it would go on overloading the connection.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdaptPriority {
    /// In step with the bitrate.
    #[default]
    Balanced,
    /// Early: fewer frames, each one sharp.
    Bitrate,
    /// Late: motion stays smooth, the picture softens first.
    Framerate,
}

/// The format a camera is asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraFormat {
    /// MJPEG at the wanted size and framerate, else raw video.
    #[default]
    Auto,
    /// Compressed in the camera: full framerate at large sizes.
    Mjpeg,
    /// Uncompressed: no decoding, but most webcams slow down above 480p.
    Raw,
}

impl VideoSettings {
    /// Rough H.264 budget at 0.12 bits per pixel per frame, capped at 8 Mbps.
    pub fn automatic_bitrate_kbps(width: u32, height: u32, fps: u32) -> u32 {
        // About 2 Mbit/s for 720p30 and 4.4 for 1080p30. Discord's server
        // has estimated 4.2 Mbit/s of room for a stream; aiming above what
        // it will carry only gets packets dropped.
        let kbps = (width as f64 * height as f64 * fps as f64 * 0.07 / 1000.0) as u32;
        kbps.clamp(800, 6000)
    }
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 30,
            bitrate_kbps: Self::automatic_bitrate_kbps(1280, 720, 30),
            keyframe_secs: 0,
            drop_frames_after_ms: 250,
            leaky_queue: true,
            retransmit_ms: 2000,
            preset: "ultrafast".into(),
            encoder: EncoderPreference::Auto,
            camera_format: CameraFormat::Auto,
            adaptive_bitrate: true,
            loss_keyframe_ms: 1000,
            keyframe_gap_secs: 0,
            send_twice: false,
            bitrate_floor_kbps: 0,
            bitrate_follows_estimate: true,
            fps_floor: 0,
            bitrate_top_kbps: 0,
            adapt_priority: AdaptPriority::Balanced,
        }
    }
}
