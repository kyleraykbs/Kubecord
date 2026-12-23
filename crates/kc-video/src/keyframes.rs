//! Keyframes asked for by viewers and by loss, spaced out.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The least time between forced keyframes. Viewers repeat their requests
/// while frozen, and a keyframe per request would flood the stream.
const KEYFRAME_SPACING: Duration = Duration::from_millis(750);

#[derive(Default)]
pub struct KeyframeRequests {
    last: Option<Instant>,
    /// A request is waiting for the spacing to pass.
    deferred: bool,
}

/// Asks the encoder for a keyframe, at most one per `KEYFRAME_SPACING`; a
/// request inside that time is not dropped but served when it ends.
pub fn request(keyframes: &Arc<Mutex<KeyframeRequests>>, send: impl FnOnce() + Send + 'static) {
    let wait = {
        let Ok(mut state) = keyframes.lock() else {
            return;
        };
        match state.last {
            Some(last) if last.elapsed() < KEYFRAME_SPACING => {
                if state.deferred {
                    return;
                }
                state.deferred = true;
                Some(KEYFRAME_SPACING - last.elapsed())
            }
            _ => {
                state.last = Some(Instant::now());
                None
            }
        }
    };
    match wait {
        None => send(),
        Some(wait) => {
            let keyframes = keyframes.clone();
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                if let Ok(mut state) = keyframes.lock() {
                    state.deferred = false;
                    state.last = Some(Instant::now());
                }
                send();
            });
        }
    }
}
