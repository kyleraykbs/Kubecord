//! The screens and windows there are to share.

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DISPLAY_DEVICEW, DeleteDC,
    DeleteObject, EnumDisplayDevicesW, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW, HALFTONE, HBITMAP, HDC,
    HGDIOBJ, HMONITOR, MONITORINFO, MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, MONITORINFOF_PRIMARY, PW_RENDERFULLCONTENT, WS_EX_TOOLWINDOW,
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
pub fn screens() -> Vec<Surface> {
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
pub fn windows() -> Vec<Surface> {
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

/// A small picture of a surface: BGRx, row after row without gaps.
pub struct Thumbnail {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}

/// A bitmap that can be drawn into and read.
struct Canvas {
    context: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *const u8,
    width: i32,
    height: i32,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: the first row is the top one.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: `bits` is filled in for as long as the bitmap lives, and
        // everything made here is undone in `drop`.
        unsafe {
            let context = CreateCompatibleDC(None);
            if context.is_invalid() {
                return None;
            }
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(context);
                return None;
            };
            let before = SelectObject(context, bitmap.into());
            Some(Self {
                context,
                bitmap,
                before,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    /// Copies an area of `from`, shrunk to fill this.
    fn shrink(&self, from: HDC, x: i32, y: i32, width: i32, height: i32) -> bool {
        // SAFETY: both contexts are alive.
        unsafe {
            SetStretchBltMode(self.context, HALFTONE);
            StretchBlt(self.context, 0, 0, self.width, self.height, Some(from), x, y, width, height, SRCCOPY).as_bool()
        }
    }

    fn pixels(&self) -> Vec<u8> {
        // SAFETY: 32 bits a pixel, so rows have no gaps; drawing is flushed
        // before it is read.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, (self.width * self.height * 4) as usize).to_vec()
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: made in `new`, and nothing else has them.
        unsafe {
            SelectObject(self.context, self.before);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.context);
        }
    }
}

/// `width`×`height` made to fit into `most`, its shape kept.
fn fitted(width: i32, height: i32, most: (i32, i32)) -> (i32, i32) {
    let scale = (f64::from(most.0) / f64::from(width)).min(f64::from(most.1) / f64::from(height)).min(1.0);
    let side = |length: i32| ((f64::from(length) * scale).round() as i32).max(1);
    (side(width), side(height))
}

/// A picture of `surface` as it looks now, no larger than `most`. `None`
/// when it is gone or will not be drawn. A program that has hung can keep
/// this waiting: not for the interface's thread.
pub fn thumbnail(surface: &Surface, most: (i32, i32)) -> Option<Thumbnail> {
    let handle = surface.handle as usize as *mut core::ffi::c_void;
    // SAFETY: a window or screen that is gone makes these fail, no more.
    let area = unsafe {
        if surface.window {
            let mut area = RECT::default();
            GetWindowRect(HWND(handle), &mut area).ok()?;
            area
        } else {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(HMONITOR(handle), &mut info).ok().ok()?;
            info.rcMonitor
        }
    };
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if width <= 0 || height <= 0 {
        return None;
    }
    let (small_width, small_height) = fitted(width, height, most);
    let small = Canvas::new(small_width, small_height)?;
    let drawn = if surface.window {
        // The window draws itself, so what covers it does not show.
        let full = Canvas::new(width, height)?;
        // SAFETY: as above.
        let printed = unsafe { PrintWindow(HWND(handle), full.context, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)) };
        printed.as_bool() && small.shrink(full.context, 0, 0, width, height)
    } else {
        // SAFETY: the screen's context is given back.
        unsafe {
            let screen = GetDC(None);
            let drawn = small.shrink(screen, area.left, area.top, width, height);
            ReleaseDC(None, screen);
            drawn
        }
    };
    drawn.then(|| Thumbnail {
        width: small_width,
        height: small_height,
        pixels: small.pixels(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_keep_their_shape() {
        assert_eq!(fitted(1920, 1080, (240, 135)), (240, 135));
        assert_eq!(fitted(1080, 1920, (240, 135)), (76, 135));
        assert_eq!(fitted(100, 50, (240, 135)), (100, 50));
        assert_eq!(fitted(4000, 2, (240, 135)), (240, 1));
    }

    fn wine() -> bool {
        use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        // SAFETY: ntdll is always loaded; the function is only looked for.
        unsafe {
            GetModuleHandleW(windows::core::w!("ntdll.dll"))
                .is_ok_and(|ntdll| GetProcAddress(ntdll, windows::core::s!("wine_get_version")).is_some())
        }
    }

    #[test]
    fn a_screen_has_a_picture_and_a_closed_window_none() {
        for screen in screens() {
            let picture = thumbnail(&screen, (240, 135));
            if picture.is_none() && wine() {
                eprintln!("no picture of the screen: {}", windows::core::Error::from_thread());
                continue;
            }
            let picture = picture.unwrap();
            assert_eq!(picture.pixels.len(), (picture.width * picture.height * 4) as usize);
        }
        let gone = Surface {
            window: true,
            handle: 0,
            name: String::new(),
        };
        assert!(thumbnail(&gone, (240, 135)).is_none());
    }

    #[test]
    fn a_picture_is_shrunk_with_its_colours() {
        use windows::Win32::Foundation::COLORREF;
        use windows::Win32::Graphics::Gdi::{CreateSolidBrush, FillRect};
        let full = Canvas::new(400, 200).unwrap();
        // The left half is red, the right half blue.
        for (left, colour) in [(0, 0x0000ff), (200, 0xff0000)] {
            let half = RECT {
                left,
                top: 0,
                right: left + 200,
                bottom: 200,
            };
            // SAFETY: the brush outlives its use; the context is `full`'s.
            unsafe {
                let brush = CreateSolidBrush(COLORREF(colour));
                FillRect(full.context, &half, brush);
                let _ = DeleteObject(brush.into());
            }
        }
        let small = Canvas::new(100, 50).unwrap();
        assert!(small.shrink(full.context, 0, 0, 400, 200));
        let pixels = small.pixels();
        let at = |x: usize, y: usize| &pixels[(y * 100 + x) * 4..][..3];
        assert_eq!((at(10, 0), at(90, 49)), (&[0, 0, 255][..], &[255, 0, 0][..]));
    }

    #[test]
    fn a_window_is_drawn() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WS_POPUP, WS_VISIBLE,
        };
        // A plain white box (SS_WHITERECT).
        // SAFETY: a window of a class Windows always has, destroyed below.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                windows::core::w!("STATIC"),
                windows::core::w!("test"),
                WINDOW_STYLE(6) | WS_POPUP | WS_VISIBLE,
                0,
                0,
                300,
                150,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let surface = Surface {
            window: true,
            handle: window.0 as u64,
            name: String::new(),
        };
        let picture = thumbnail(&surface, (100, 100)).unwrap();
        // SAFETY: made above, on this thread.
        let _ = unsafe { DestroyWindow(window) };
        assert_eq!((picture.width, picture.height), (100, 50));
        let middle = (25 * 100 + 50) * 4;
        assert_eq!(&picture.pixels[middle..middle + 3], &[255; 3]);
    }
}
