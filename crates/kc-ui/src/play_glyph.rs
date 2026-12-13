//! The play triangle on videos, drawn rather than taken from the icon
//! theme: themes place their triangle differently in its square (some
//! well left of centre), so no fixed nudge centres all of them. Drawn here,
//! its centre of mass sits exactly on the badge's centre, which is where a
//! triangle looks centred.

use gtk::cairo;
use gtk::prelude::*;

/// The triangle's height as a share of the glyph's square.
const HEIGHT: f64 = 0.42;

/// The corners of a right-pointing triangle in a `width` × `height` box:
/// equilateral-ish (its width √3/2 of its height), its centroid on the
/// box's centre.
pub(crate) fn corners(width: f64, height: f64) -> [(f64, f64); 3] {
    let side = width.min(height) * HEIGHT;
    let depth = side * 3f64.sqrt() / 2.0;
    let (cx, cy) = (width / 2.0, height / 2.0);
    // A triangle's centroid is a third of the way from its flat side to
    // its point: the flat side sits a third of the depth left of centre.
    let left = cx - depth / 3.0;
    let right = cx + 2.0 * depth / 3.0;
    [(left, cy - side / 2.0), (left, cy + side / 2.0), (right, cy)]
}

/// Paints the triangle in `color`, its corners slightly rounded.
pub(crate) fn paint(cairo: &cairo::Context, width: f64, height: f64, color: (f64, f64, f64, f64)) {
    let [a, b, c] = corners(width, height);
    cairo.set_source_rgba(color.0, color.1, color.2, color.3);
    cairo.move_to(a.0, a.1);
    cairo.line_to(b.0, b.1);
    cairo.line_to(c.0, c.1);
    cairo.close_path();
    cairo.set_line_join(cairo::LineJoin::Round);
    cairo.set_line_width((width.min(height) * 0.04).max(1.0));
    let _ = cairo.fill_preserve();
    let _ = cairo.stroke();
}

/// The glyph as a widget, `size` square, in the widget's CSS colour.
pub(crate) fn new(size: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(size);
    area.set_content_height(size);
    area.add_css_class("kc-play-glyph");
    area.set_draw_func(|area, cairo, width, height| {
        let ink = area.color();
        paint(
            cairo,
            f64::from(width),
            f64::from(height),
            (f64::from(ink.red()), f64::from(ink.green()), f64::from(ink.blue()), f64::from(ink.alpha())),
        );
    });
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_centroid_is_the_centre() {
        for (width, height) in [(56.0, 56.0), (24.0, 24.0), (80.0, 40.0)] {
            let points = corners(width, height);
            let cx = points.iter().map(|point| point.0).sum::<f64>() / 3.0;
            let cy = points.iter().map(|point| point.1).sum::<f64>() / 3.0;
            assert!((cx - width / 2.0).abs() < 1e-9 && (cy - height / 2.0).abs() < 1e-9, "{points:?}");
        }
    }

    #[test]
    fn it_points_right_and_fits() {
        let [a, b, c] = corners(56.0, 56.0);
        assert_eq!(a.0, b.0, "flat side upright");
        assert!(c.0 > a.0, "points right");
        for (x, y) in [a, b, c] {
            assert!((0.0..=56.0).contains(&x) && (0.0..=56.0).contains(&y));
        }
    }

    /// The bug: the play triangle sat left of its circle's centre. Painted
    /// for real, its ink's centre of mass is on the centre.
    #[test]
    fn the_painted_triangle_is_centred() {
        let size = 56;
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, size, size).unwrap();
        {
            let cairo = cairo::Context::new(&surface).unwrap();
            paint(&cairo, f64::from(size), f64::from(size), (1.0, 1.0, 1.0, 1.0));
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        let (mut sum, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for y in 0..size as usize {
            for x in 0..size as usize {
                let alpha = f64::from(data[y * stride + x * 4 + 3]) / 255.0;
                sum += alpha;
                sx += alpha * (x as f64 + 0.5);
                sy += alpha * (y as f64 + 0.5);
            }
        }
        let (cx, cy) = (sx / sum, sy / sum);
        let centre = f64::from(size) / 2.0;
        assert!((cx - centre).abs() < 0.5 && (cy - centre).abs() < 0.5, "ink centred at {cx:.2},{cy:.2}");
    }
}
