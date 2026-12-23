//! The size of text.

use gtk::pango;
use windows::Win32::UI::HiDpi::SystemParametersInfoForDpi;
use windows::Win32::UI::WindowsAndMessaging::{NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS};

/// Text in the interface is this many times Windows' own: GTK takes the font
/// of Windows' message boxes, 12 pixels at 100 %, made for the menus of
/// 2006. Everything else here (icons, avatars, spacing) is laid out around
/// text of about 15 pixels, GNOME's, and Discord's is 16.
const LARGER: f64 = 16.0 / 12.0;

/// Uses Windows' font at a size that goes with the rest. It is bigger where
/// Text Size in Windows' accessibility settings is, as Windows' own font is.
pub(crate) fn set_font() {
    let Some(settings) = gtk::Settings::default() else { return };
    let Some(pixels) = message_font_pixels() else {
        tracing::warn!("Windows did not tell the size of its font");
        return;
    };
    let mut font = pango::FontDescription::from_string(&settings.gtk_font_name().unwrap_or_default());
    // GTK writes the name of a font Pango cannot find as "(NULL)".
    if font.family().is_none_or(|family| family.is_empty() || family.contains("NULL")) {
        font.set_family("Segoe UI");
    }
    // In points, which are 1/72 inch at 96 DPI: the scale comes on top.
    let points = pixels * LARGER * 72.0 / 96.0;
    font.set_size((points * f64::from(pango::SCALE)).round() as i32);
    let name = font.to_str();
    tracing::info!(%name, windows_pixels = pixels, "font");
    settings.set_gtk_font_name(Some(&name));
}

/// The height of Windows' message font in pixels at 100 %.
fn message_font_pixels() -> Option<f64> {
    let mut metrics = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
    // SAFETY: a structure of the size it says, for 96 DPI.
    unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some((&raw mut metrics).cast()),
            0,
            96,
        )
    }
    .ok()?;
    // Negative: the height of the letters, without the room above.
    let pixels = f64::from(metrics.lfMessageFont.lfHeight.abs());
    (6.0..=72.0).contains(&pixels).then_some(pixels)
}
