//! The sound elements of each platform: PulseAudio's on Linux (which
//! PipeWire serves too), WASAPI's on Windows, Core Audio's on macOS.

#[cfg(any(test, not(any(windows, target_os = "macos"))))]
use gstreamer as gst;

/// `value` in quotes, for a launch line.
pub(crate) fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// ` unique-id=…` for Core Audio's elements: the name that stays the same when
/// a device is taken out and put back.
#[cfg(target_os = "macos")]
fn named(device: Option<&str>) -> String {
    device.map(|device| format!(" unique-id={}", quoted(device))).unwrap_or_default()
}

/// Records from the chosen microphone, or the default one.
#[cfg(target_os = "macos")]
pub(crate) fn microphone(device: Option<&str>) -> String {
    format!("osxaudiosrc{}", named(device))
}

/// Plays a call to `device`, or the default output, with little delay.
#[cfg(target_os = "macos")]
pub(crate) fn call_output(device: Option<&str>) -> String {
    format!("osxaudiosink buffer-time=60000 latency-time=10000{}", named(device))
}

/// Records from the chosen microphone, or the default one.
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn microphone(device: Option<&str>) -> String {
    match device {
        Some(device) => format!("pulsesrc device={} client-name=kubecord", quoted(device)),
        None => "autoaudiosrc".to_owned(),
    }
}

/// Records from the chosen microphone, or the default one.
#[cfg(windows)]
pub(crate) fn microphone(device: Option<&str>) -> String {
    let element = format!("wasapi2src name={} low-latency=true continue-on-error=true", crate::windows::endpoints::WATCHED);
    match crate::windows::endpoints::usable(device) {
        Some(device) => format!("{element} device={}", quoted(device)),
        None => element,
    }
}

/// Plays a call to `device`, or the default output, with little delay.
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn call_output(device: Option<&str>) -> String {
    match device {
        Some(device) => format!("pulsesink device={} buffer-time=60000 latency-time=10000", quoted(device)),
        None if gst::ElementFactory::find("pulsesink").is_some() => {
            "pulsesink buffer-time=60000 latency-time=10000".to_owned()
        }
        None => "autoaudiosink".to_owned(),
    }
}

/// Plays a call to `device`, or the default output, with little delay.
#[cfg(windows)]
pub(crate) fn call_output(device: Option<&str>) -> String {
    let device = crate::windows::endpoints::usable(device)
        .map(|device| format!(" device={}", quoted(device)))
        .unwrap_or_default();
    format!(
        "wasapi2sink name={} low-latency=true continue-on-error=true buffer-time=60000{device}",
        crate::windows::endpoints::WATCHED
    )
}

/// The element sounds and music play on.
pub(crate) const OUTPUT: &str = if cfg!(windows) {
    "wasapi2sink"
} else if cfg!(target_os = "macos") {
    "osxaudiosink"
} else {
    "pulsesink"
};

/// What the elements above call the device to use.
pub(crate) const DEVICE: &str = if cfg!(target_os = "macos") { "unique-id" } else { "device" };

/// What lists the devices the elements above can open.
pub(crate) const DEVICE_PROVIDER: &str = if cfg!(windows) {
    "wasapi2deviceprovider"
} else if cfg!(target_os = "macos") {
    "osxaudiodeviceprovider"
} else {
    "pulsedeviceprovider"
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names_survive_a_launch_line() {
        assert_eq!(quoted("alsa_input.usb"), "\"alsa_input.usb\"");
        assert_eq!(quoted(r"\\?\SWD#MMDEVAPI#{0.0}"), r#""\\\\?\\SWD#MMDEVAPI#{0.0}""#);
        gst::init().unwrap();
        let name = r#"\\?\a "b""#;
        let element = gst::parse::launch(&format!("filesrc location={}", quoted(name))).unwrap();
        use gst::prelude::*;
        assert_eq!(element.property::<Option<String>>("location").as_deref(), Some(name));
    }
}
