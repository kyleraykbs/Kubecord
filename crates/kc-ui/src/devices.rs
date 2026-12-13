//! Where the account is logged in (Settings → Features → New Device
//! Alerts → Logged-In Devices), and alerts for devices not seen before.

use std::rc::Rc;

use crate::shell::AppState;

impl AppState {
    /// The list of logged-in devices.
    pub(crate) fn show_devices(self: &Rc<Self>) {
        self.set_status("The device list is not ready yet");
    }
}
