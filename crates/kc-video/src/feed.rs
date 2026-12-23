//! Received H.264 on its way to a decoder.
//!
//! Frames arrive on the network thread before anything exists to show them:
//! the picture a decoder draws into belongs to the interface, which builds it
//! on its own thread a moment later. A [`VideoFeed`] bridges the two. The
//! network side pushes frames into it from the first one on; the interface
//! attaches a decoder when it is ready, and the frames that arrived in
//! between (from the latest keyframe) go to it first.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Frames kept while no decoder is attached. More than this without a
/// keyframe and the backlog is not worth decoding.
const MAX_PENDING_FRAMES: usize = 600;

type Decoder = Box<dyn FnMut(Vec<u8>) + Send>;

#[derive(Default)]
struct Feed {
    decoder: Option<Decoder>,
    /// Frames since the latest keyframe, kept until a decoder attaches.
    pending: Vec<Vec<u8>>,
}

/// Where received video frames go. Cheap to share between threads.
#[derive(Default)]
pub struct VideoFeed {
    feed: Mutex<Feed>,
    pushed: AtomicU64,
    bytes: AtomicU64,
    keyframes: AtomicU64,
    /// The value of `pushed` at the latest keyframe.
    keyframe_at: AtomicU64,
}

/// What has gone into a feed so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedStats {
    pub frames: u64,
    pub bytes: u64,
    pub keyframes: u64,
    /// Frames since the latest keyframe.
    pub since_keyframe: u64,
}

impl VideoFeed {
    /// Takes one complete Annex-B frame. `keyframe` marks a frame that
    /// decodes without the ones before it.
    pub fn push(&self, frame: Vec<u8>, keyframe: bool) {
        let count = self.pushed.fetch_add(1, Ordering::Relaxed) + 1;
        self.bytes.fetch_add(frame.len() as u64, Ordering::Relaxed);
        if keyframe {
            self.keyframes.fetch_add(1, Ordering::Relaxed);
            self.keyframe_at.store(count, Ordering::Relaxed);
        }
        let Ok(mut feed) = self.feed.lock() else {
            return;
        };
        match &mut feed.decoder {
            Some(decoder) => decoder(frame),
            None => {
                if keyframe || feed.pending.len() >= MAX_PENDING_FRAMES {
                    feed.pending.clear();
                }
                // Without a keyframe to start from there is nothing to keep.
                if keyframe || !feed.pending.is_empty() {
                    feed.pending.push(frame);
                }
            }
        }
    }

    /// Frames pushed so far.
    pub fn pushed(&self) -> u64 {
        self.pushed.load(Ordering::Relaxed)
    }

    pub fn stats(&self) -> FeedStats {
        let frames = self.pushed.load(Ordering::Relaxed);
        FeedStats {
            frames,
            bytes: self.bytes.load(Ordering::Relaxed),
            keyframes: self.keyframes.load(Ordering::Relaxed),
            since_keyframe: frames.saturating_sub(self.keyframe_at.load(Ordering::Relaxed)),
        }
    }

    /// Hands `decoder` the frames kept so far, and every one from now on.
    pub fn attach(&self, mut decoder: impl FnMut(Vec<u8>) + Send + 'static) {
        let Ok(mut feed) = self.feed.lock() else {
            return;
        };
        for frame in feed.pending.drain(..) {
            decoder(frame);
        }
        feed.decoder = Some(Box::new(decoder));
    }

    /// Puts `decoder` in the place of the one attached, once `before` has
    /// run; no frame goes to either in between.
    pub fn replace(&self, decoder: impl FnMut(Vec<u8>) + Send + 'static, before: impl FnOnce()) {
        if let Ok(mut feed) = self.feed.lock() {
            before();
            feed.decoder = Some(Box::new(decoder));
        }
    }

    pub fn detach(&self) {
        if let Ok(mut feed) = self.feed.lock() {
            feed.decoder = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_before_a_decoder_are_kept_from_the_latest_keyframe() {
        let feed = VideoFeed::default();
        // Nothing to start from yet.
        feed.push(vec![1], false);
        assert!(feed.feed.lock().unwrap().pending.is_empty());
        feed.push(vec![2], true);
        feed.push(vec![3], false);
        feed.push(vec![4], true);
        feed.push(vec![5], false);
        assert_eq!(feed.feed.lock().unwrap().pending, vec![vec![4], vec![5]]);
        assert_eq!(feed.pushed(), 5);
    }
}
