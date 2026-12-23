//! What the screen-share picker offers, on every platform.

use std::sync::atomic::{AtomicU8, Ordering};

/// What the screen-share picker offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareSources {
    ScreenOrWindow = 0,
    Screen = 1,
    Window = 2,
}

static SHARE_SOURCES: AtomicU8 = AtomicU8::new(0);

/// Sets what the screen-share picker offers from now on.
pub fn set_share_sources(sources: ShareSources) {
    SHARE_SOURCES.store(sources as u8, Ordering::Relaxed);
}

impl ShareSources {
    /// The saved choice, as set by [`set_share_sources`].
    pub fn current() -> Self {
        Self::from_index(u32::from(SHARE_SOURCES.load(Ordering::Relaxed)))
    }

    pub fn from_index(index: u32) -> Self {
        match index {
            1 => Self::Screen,
            2 => Self::Window,
            _ => Self::ScreenOrWindow,
        }
    }
}
