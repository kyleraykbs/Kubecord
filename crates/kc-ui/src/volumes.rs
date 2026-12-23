//! Saves the volumes set for people (kc-app's [`kc_app::volumes`]) as the
//! sliders move.

use std::cell::Cell;
use std::time::Duration;

use gtk::glib;

pub(crate) use kc_app::volumes::*;

/// How long after the last slider movement the file is written.
const SAVE_DELAY: Duration = Duration::from_millis(600);

thread_local! {
    static SAVE_PENDING: Cell<bool> = const { Cell::new(false) };
}

impl crate::shell::AppState {
    /// Writes the volumes to disk a moment after the last change.
    pub(crate) fn save_volumes_soon(self: &std::rc::Rc<Self>) {
        if SAVE_PENDING.replace(true) {
            return;
        }
        let weak = std::rc::Rc::downgrade(self);
        glib::timeout_add_local_once(SAVE_DELAY, move || {
            SAVE_PENDING.set(false);
            let Some(app) = weak.upgrade() else {
                return;
            };
            let volumes = Volumes::from_maps(
                &app.user_volumes.borrow(),
                &app.stream_volumes.borrow(),
                &app.soundboard_volumes.borrow(),
            );
            if let Err(error) = volumes.save() {
                tracing::warn!("could not save volumes: {error}");
            }
        });
    }
}
