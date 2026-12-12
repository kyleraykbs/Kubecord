//! The Animations setting (Settings → Theming → Motion): interface motion
//! on or off, never on where the system asks for none.

use std::cell::Cell;


thread_local! {
    /// The system's own animation setting, as it was before Kubecord
    /// changed it.
    static SYSTEM: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Turns interface motion on or off. GTK then also stops CSS transitions
/// and animations, so every effect follows it.
pub(crate) fn apply(wanted: bool) {
    if !gtk::is_initialized_main_thread() {
        return;
    }
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    let system = SYSTEM.get().unwrap_or_else(|| {
        let system = settings.is_gtk_enable_animations();
        SYSTEM.set(Some(system));
        system
    });
    let on = system && wanted;
    if settings.is_gtk_enable_animations() != on {
        settings.set_gtk_enable_animations(on);
    }
}
