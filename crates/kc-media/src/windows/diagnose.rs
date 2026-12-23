//! What the log says about this computer, so that one run tells why a
//! microphone, screen or encoder did not work.

use std::collections::HashSet;
use std::sync::{Mutex, Once};

use gstreamer as gst;
use gstreamer::prelude::*;
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIDevice, IDXGIFactory1};
use windows::core::Interface;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

/// GStreamer's parts whose errors are kept, by the start of their name:
/// devices, capture and encoders, nothing that handles what is in a chat.
const PARTS: [&str; 12] = [
    "d3d11", "d3d12", "mf", "mediafoundation", "wasapi", "nvenc", "nvenco", "nvh264", "amf", "qsv", "webrtcdsp",
    "webrtcechoprobe",
];

/// The build that can record all sound but one program's.
const PROCESS_LOOPBACK_BUILD: u32 = 19041;

/// Writes it down, once, on a thread of its own.
pub fn log_computer() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new().name("diagnose".into()).spawn(report);
    });
}

fn build() -> u32 {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `version` knows its size.
    let _ = unsafe { RtlGetVersion(&mut version) };
    version.dwBuildNumber
}

/// The graphics cards and the version of their drivers.
pub(crate) fn cards_and_drivers() -> Vec<String> {
    // SAFETY: plain calls on objects owned here.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return Vec::new();
        };
        (0..)
            .map_while(|index| factory.EnumAdapters1(index).ok())
            .filter_map(|adapter| Some((adapter.GetDesc1().ok()?, adapter)))
            .filter(|(card, _)| card.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
            .map(|(card, adapter)| {
                let end = card.Description.iter().position(|unit| *unit == 0).unwrap_or(card.Description.len());
                let name = String::from_utf16_lossy(&card.Description[..end]);
                match adapter.CheckInterfaceSupport(&IDXGIDevice::IID) {
                    Ok(version) => {
                        let part = |index: u32| (version >> (index * 16)) & 0xffff;
                        format!("{name} (driver {}.{}.{}.{})", part(3), part(2), part(1), part(0))
                    }
                    Err(_) => name,
                }
            })
            .collect()
    }
}

fn report() {
    if crate::init().is_err() {
        return;
    }
    keep_errors();
    let build = build();
    tracing::info!(build, cards = ?cards_and_drivers(), gstreamer = %gst::version_string(), "this computer");
    let there = |element: &str| gst::ElementFactory::find(element).is_some();
    let window_capture = gst::ElementFactory::make("d3d11screencapturesrc")
        .build()
        .is_ok_and(|source| source.find_property("window-handle").is_some());
    tracing::info!(
        screen = there("d3d11screencapturesrc"),
        window = window_capture,
        camera = there("mfvideosrc"),
        sound = there("wasapi2src") && there("wasapi2sink"),
        program_sound = build >= PROCESS_LOOPBACK_BUILD,
        echo_and_noise = there("webrtcdsp"),
        "what can be captured"
    );
    tracing::info!(
        nvenc = there("nvd3d11h264enc"),
        amf = there("amfh264enc"),
        quick_sync = there("qsvh264enc"),
        media_foundation = there("mfh264enc"),
        x264 = there("x264enc"),
        "encoders there are"
    );
    tracing::info!(
        microphones = crate::devices::inputs().len(),
        outputs = crate::devices::outputs().len(),
        "sound devices"
    );
}

/// Has GStreamer's own errors about devices written to our log, each once.
fn keep_errors() {
    let seen = Mutex::new(HashSet::new());
    gst::log::remove_default_log_function();
    gst::log::set_active(true);
    gst::log::set_default_threshold(gst::DebugLevel::Error);
    gst::log::add_log_function(move |category, level, _, function, line, _, message| {
        if level != gst::DebugLevel::Error || !PARTS.iter().any(|part| category.name().starts_with(part)) {
            return;
        }
        let place = format!("{function}:{line}");
        if seen.lock().is_ok_and(|mut seen| seen.insert(place.clone())) {
            let message = message.get().map(|text| text.to_string()).unwrap_or_default();
            tracing::warn!(part = category.name(), place, message, "media error");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_windows_has_a_version() {
        assert!(build() > 7600);
    }
}
