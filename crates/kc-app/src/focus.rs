//! Whether the interface is in front, as it last said.

use std::sync::atomic::{AtomicBool, Ordering};

static WINDOW_FOCUSED: AtomicBool = AtomicBool::new(true);

/// Whether one of the app's windows had the focus when last checked.
pub fn window_focused() -> bool {
    WINDOW_FOCUSED.load(Ordering::Relaxed)
}

/// Notes the focus; returns what it was before.
pub fn set_window_focused(focused: bool) -> bool {
    WINDOW_FOCUSED.swap(focused, Ordering::Relaxed)
}
