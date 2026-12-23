//! Encoded frames, and where a running capture sends them.

use std::sync::{Arc, Mutex};

/// One H.264 access unit and its duration.
pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub duration_ms: u32,
}

/// Where a running capture sends its encoded frames. It can be pointed
/// somewhere else while the capture runs, so a preview becomes a stream
/// without restarting: reconnecting to a screen-cast node is not reliable,
/// as some portals remove the node when its first consumer leaves.
#[derive(Clone, Default)]
pub struct FrameTap(Arc<Mutex<Option<FrameSink>>>);

type FrameSink = Box<dyn FnMut(EncodedFrame) + Send>;

impl FrameTap {
    /// Sends frames to `sink` from now on.
    pub fn set(&self, sink: impl FnMut(EncodedFrame) + Send + 'static) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(Box::new(sink));
        }
    }

    /// Drops frames until the next [`FrameTap::set`].
    pub fn clear(&self) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = None;
        }
    }

    /// The callback to hand the capture.
    pub fn sink(&self) -> impl FnMut(EncodedFrame) + Send + 'static {
        let tap = self.clone();
        move |frame| {
            if let Ok(mut slot) = tap.0.lock()
                && let Some(sink) = slot.as_mut()
            {
                sink(frame);
            }
        }
    }
}

/// True when an Annex-B access unit contains an IDR or SPS NAL.
pub fn is_keyframe(annexb: &[u8]) -> bool {
    let mut index = 0;
    while index + 3 <= annexb.len() {
        if annexb[index] == 0 && annexb[index + 1] == 0 && annexb[index + 2] == 1 {
            if let Some(kind) = annexb.get(index + 3).map(|byte| byte & 0x1F)
                && (kind == 5 || kind == 7)
            {
                return true;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_tap_can_be_redirected_while_running() {
        let frame = || EncodedFrame {
            data: vec![0, 0, 0, 1],
            duration_ms: 33,
        };
        let tap = FrameTap::default();
        let mut capture = tap.sink();
        let preview = Arc::new(Mutex::new(0));
        let stream = Arc::new(Mutex::new(0));

        let seen = preview.clone();
        tap.set(move |_| *seen.lock().unwrap() += 1);
        capture(frame());
        // Handed over: nothing goes anywhere until the stream takes it.
        tap.clear();
        capture(frame());
        let seen = stream.clone();
        tap.set(move |_| *seen.lock().unwrap() += 1);
        capture(frame());
        capture(frame());

        assert_eq!(*preview.lock().unwrap(), 1);
        assert_eq!(*stream.lock().unwrap(), 2);
    }
}
