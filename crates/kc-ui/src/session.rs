//! The per-account sessions, which every platform shares (kc-app), and how
//! this interface has work done on its own thread.

use std::rc::Rc;

pub use kc_app::session::*;

use crate::shell::AppState;

/// An event that runs `work` on the GTK thread with the application state.
pub(crate) fn ui_task(work: impl FnOnce(&Rc<AppState>) + Send + 'static) -> UiEvent {
    UiEvent::Run(Box::new(move |app| {
        if let Some(app) = app.downcast_ref::<Rc<AppState>>() {
            work(app);
        }
    }))
}
