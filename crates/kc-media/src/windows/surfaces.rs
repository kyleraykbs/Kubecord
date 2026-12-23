//! The screens and windows there are to share.

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    MONITORINFOF_PRIMARY, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PCWSTR};

/// A screen (by its `HMONITOR`) or a window (by its `HWND`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Surface {
    pub window: bool,
    pub handle: u64,
    pub name: String,
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|unit| *unit == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// The screens, the main one first.
pub(crate) fn screens() -> Vec<Surface> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the vector below, for as long as this runs.
        unsafe { &mut *(found.0 as *mut Vec<HMONITOR>) }.push(monitor);
        true.into()
    }
    let mut monitors: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only runs inside this call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut monitors as isize)) };
    let mut screens: Vec<(bool, Surface)> = monitors
        .into_iter()
        .filter_map(|monitor| {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            // SAFETY: MONITORINFOEXW starts with a MONITORINFO, and its size
            // says which of the two it is.
            unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) }.ok().ok()?;
            let area = info.monitorInfo.rcMonitor;
            let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // The monitor's own name ("DELL U2720Q"), where it has one.
            // SAFETY: `szDevice` is NUL-terminated and `device` knows its size.
            let named = unsafe { EnumDisplayDevicesW(PCWSTR(info.szDevice.as_ptr()), 0, &mut device, 0) }.as_bool();
            let name = Some(text(&device.DeviceString)).filter(|name| named && !name.is_empty());
            let size = format!("{}×{}", area.right - area.left, area.bottom - area.top);
            Some((
                primary,
                Surface {
                    window: false,
                    handle: monitor.0 as u64,
                    name: format!("{} ({size})", name.unwrap_or_else(|| "Screen".to_owned())),
                },
            ))
        })
        .collect();
    screens.sort_by_key(|(primary, _)| !primary);
    let many = screens.len() > 1;
    screens
        .into_iter()
        .enumerate()
        .map(|(index, (_, mut screen))| {
            if many {
                screen.name = format!("Screen {}: {}", index + 1, screen.name);
            }
            screen
        })
        .collect()
}

/// The windows a person would recognise as such, front to back, without
/// Kubecord's own.
pub(crate) fn windows() -> Vec<Surface> {
    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the vector below, for as long as this runs.
        let found = unsafe { &mut *(found.0 as *mut Vec<Surface>) };
        if let Some(surface) = describe(window) {
            found.push(surface);
        }
        true.into()
    }
    let mut found: Vec<Surface> = Vec::new();
    // SAFETY: the callback only runs inside this call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    found
}

fn describe(window: HWND) -> Option<Surface> {
    // SAFETY: all of these take any window handle, also one just closed.
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        if GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
            return None;
        }
        // Store apps in the background and other desktops' windows count as
        // visible but are "cloaked".
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32);
        if cloaked != 0 {
            return None;
        }
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        if process == std::process::id() {
            return None;
        }
        let mut title = [0u16; 512];
        let length = GetWindowTextW(window, &mut title);
        let name = text(&title[..length.max(0) as usize]);
        if name.trim().is_empty() || name == "Program Manager" {
            return None;
        }
        Some(Surface {
            window: true,
            handle: window.0 as u64,
            name,
        })
    }
}
