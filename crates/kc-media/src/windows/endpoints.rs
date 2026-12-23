//! Which microphone and output a call uses while devices come and go.
//!
//! PulseAudio and PipeWire move a running stream when its device goes away.
//! Windows does that only for the default device, so a call that uses a
//! chosen one is watched here: it plays on the default while the chosen
//! device is missing, and goes back to it when it returns.

use std::sync::mpsc;
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eCommunications,
    eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, STGM_READ,
};
use windows::core::HSTRING;

/// How often the devices are looked at.
const EVERY: Duration = Duration::from_millis(500);
/// The name of the element that is watched, in a launch line.
pub(crate) const WATCHED: &str = "device";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Microphone,
    Output,
}

/// COM on this thread, for as long as it lives.
struct Com(bool);

impl Com {
    fn new() -> Self {
        // SAFETY: matched by the CoUninitialize below when it succeeded.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: undoes the call in `new`, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// The endpoint's own id: device lists give the path of its interface,
/// `\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{…}#{…}`.
fn endpoint_id(device: &str) -> &str {
    match device.split_once("MMDEVAPI#") {
        Some((_, rest)) => rest.split('#').next().unwrap_or(rest),
        None => device,
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    // SAFETY: COM runs on this thread (see the callers).
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// The name people know `device` by.
fn name_of(device: &IMMDevice) -> Option<String> {
    // SAFETY: COM calls on a live device; the value is freed by its owner.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        Some(store.GetValue(&PKEY_Device_FriendlyName).ok()?.to_string())
    }
}

/// Whether `device` is plugged in and switched on.
fn is_there(devices: &IMMDeviceEnumerator, device: &str) -> bool {
    // SAFETY: COM calls with a string that outlives them.
    unsafe {
        devices
            .GetDevice(&HSTRING::from(endpoint_id(device)))
            .and_then(|device| device.GetState())
            .is_ok_and(|state| state == DEVICE_STATE_ACTIVE)
    }
}

/// `device` if a call can use it now, else none: the default.
pub(crate) fn usable(device: Option<&str>) -> Option<&str> {
    let device = device?;
    let _com = Com::new();
    match enumerator() {
        Ok(devices) => is_there(&devices, device).then_some(device),
        // Not knowing is no reason to ignore the choice.
        Err(_) => Some(device),
    }
}

/// The name of what is used: `device`, or the default.
fn used_name(devices: &IMMDeviceEnumerator, direction: Direction, device: Option<&str>) -> String {
    let flow: EDataFlow = match direction {
        Direction::Microphone => eCapture,
        Direction::Output => eRender,
    };
    // SAFETY: as in `is_there`.
    let found = unsafe {
        match device {
            Some(device) => devices.GetDevice(&HSTRING::from(endpoint_id(device))),
            None => devices
                .GetDefaultAudioEndpoint(flow, eConsole)
                .or_else(|_| devices.GetDefaultAudioEndpoint(flow, eCommunications)),
        }
    };
    match found {
        Ok(device) => name_of(&device).unwrap_or_else(|| "unnamed".to_owned()),
        Err(error) => format!("none ({error})"),
    }
}

/// Keeps a pipeline's device right until it is dropped.
pub(crate) struct Watch {
    // Dropping the sender ends the thread.
    _stop: mpsc::Sender<()>,
}

/// Watches the element named [`WATCHED`] in `pipeline`. `chosen` is asked
/// again and again, so a change in Settings applies during a call.
pub(crate) fn watch(
    pipeline: &gst::Pipeline,
    direction: Direction,
    chosen: impl Fn() -> Option<String> + Send + 'static,
) -> Option<Watch> {
    let element = pipeline.by_name(WATCHED)?;
    if let Some(bus) = pipeline.bus() {
        // With `continue-on-error`, failures arrive as warnings.
        bus.set_sync_handler(move |_, message| {
            if let gst::MessageView::Warning(warning) = message.view() {
                tracing::warn!(?direction, error = %warning.error(), debug = ?warning.debug(), "a sound device failed");
            }
            gst::BusSyncReply::Pass
        });
    }
    let element = element.downgrade();
    let (stop, stopped) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _com = Com::new();
        let devices = match enumerator() {
            Ok(devices) => devices,
            Err(error) => {
                tracing::warn!(%error, ?direction, "sound devices cannot be watched");
                return;
            }
        };
        let mut said = None;
        loop {
            let Some(element) = element.upgrade() else { return };
            let chosen = chosen();
            let wanted = chosen.clone().filter(|device| is_there(&devices, device));
            // Switches while it plays; the element does it on its own thread.
            if element.property::<Option<String>>("device") != wanted {
                element.set_property("device", &wanted);
            }
            drop(element);
            let state = (chosen, wanted);
            if said.as_ref() != Some(&state) {
                tracing::info!(
                    ?direction,
                    device = %used_name(&devices, direction, state.1.as_deref()),
                    chosen = state.1.is_some(),
                    chosen_is_missing = state.0.is_some() && state.1.is_none(),
                    "sound device in use"
                );
                said = Some(state);
            }
            if stopped.recv_timeout(EVERY) != Err(mpsc::RecvTimeoutError::Timeout) {
                return;
            }
        }
    });
    Some(Watch { _stop: stop })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interface_path_leads_to_the_endpoint() {
        let path = r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{aa-bb}#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
        assert_eq!(endpoint_id(path), "{0.0.0.00000000}.{aa-bb}");
        assert_eq!(endpoint_id("{0.0.1.00000000}.{cc}"), "{0.0.1.00000000}.{cc}");
    }

    #[test]
    fn a_missing_device_means_the_default() {
        assert_eq!(usable(None), None);
        assert_eq!(usable(Some(r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{gone}#{x}")), None);
    }

    /// Plays silence, so it needs outputs that may be used for tests:
    /// `KUBECORD_TEST_OUTPUTS=1`, on a sound server of its own.
    #[test]
    fn a_call_follows_the_chosen_output() {
        use std::sync::{Arc, Mutex};
        if std::env::var_os("KUBECORD_TEST_OUTPUTS").is_none() {
            return;
        }
        gst::init().unwrap();
        let outputs = crate::devices::outputs();
        assert!(outputs.len() >= 2, "{outputs:?}");
        let chosen = Arc::new(Mutex::new(Some("{0.0.0.00000000}.{gone}".to_owned())));
        let line = format!(
            "audiotestsrc wave=silence is-live=true ! audioconvert ! audioresample ! {}",
            crate::elements::call_output(chosen.lock().unwrap().as_deref())
        );
        let pipeline = gst::parse::launch(&line).unwrap().downcast::<gst::Pipeline>().unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let asked = chosen.clone();
        let _watch = watch(&pipeline, Direction::Output, move || asked.lock().unwrap().clone()).unwrap();
        let element = pipeline.by_name(WATCHED).unwrap();
        let used = || element.property::<Option<String>>("device");
        let position = || pipeline.query_position::<gst::ClockTime>().unwrap_or_default();
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(used(), None);
        for output in &outputs[..2] {
            *chosen.lock().unwrap() = Some(output.name.clone());
            std::thread::sleep(Duration::from_millis(1500));
            assert_eq!(used().as_ref(), Some(&output.name));
            let before = position();
            std::thread::sleep(Duration::from_millis(500));
            assert!(position() > before, "stopped on {}", output.label);
        }
        *chosen.lock().unwrap() = None;
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(used(), None);
        pipeline.set_state(gst::State::Null).unwrap();
    }
}
