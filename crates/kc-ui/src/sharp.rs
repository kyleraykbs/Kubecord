//! Pictures as sharp as the screen can show them. Each is asked for in as many
//! pixels as its place on the screen has, as Discord's own client does; one
//! made smaller or bigger to fit is soft, and on a screen at 300 % twice the
//! size was not enough.

use std::cell::Cell;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

thread_local! {
    /// The scale of the screen with the biggest; none: to be looked up.
    static SCREENS: Cell<Option<f64>> = const { Cell::new(None) };
}

/// Pixels of the screen for each of the interface's. With screens of several
/// scales the biggest: a window may be moved there.
fn scale() -> f64 {
    let screens = SCREENS.get().unwrap_or_else(|| {
        let most = gdk::Display::default().map_or(1.0, |display| {
            let monitors = display.monitors();
            thread_local!(static WATCHED: Cell<bool> = const { Cell::new(false) });
            if !WATCHED.replace(true) {
                monitors.connect_items_changed(|_, _, _, _| SCREENS.set(None));
            }
            let scales = monitors.iter::<gdk::Monitor>().flatten().map(|monitor| {
                monitor.connect_scale_notify(|_| SCREENS.set(None));
                monitor.scale()
            });
            scales.fold(1.0, f64::max)
        });
        SCREENS.set(Some(most));
        most
    });
    screens * crate::interface_size::scale()
}

/// How many pixels of the screen `size` is.
pub(crate) fn pixels(size: i32) -> u32 {
    (f64::from(size.max(1)) * scale() - 1e-6).ceil() as u32
}

/// The address of a picture of Discord's in the size it has on the screen,
/// shown `size` big. Others stay as they are.
pub(crate) fn sharp(url: &str, size: i32) -> String {
    in_pixels(url, pixels(size))
}

fn in_pixels(url: &str, pixels: u32) -> String {
    // (More after the size is a picture asked for in its own way.)
    match url.split_once("?size=") {
        Some((_, size)) if size.bytes().all(|c| c.is_ascii_digit()) => kc_http::cdn::in_size(url, pixels),
        _ => url.to_owned(),
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Sharp {
        pub(super) texture: std::cell::OnceCell<gdk::Texture>,
        pub(super) size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sharp {
        const NAME: &'static str = "KcSharp";
        type Type = super::Sharp;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for Sharp {}

    impl PaintableImpl for Sharp {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE | gdk::PaintableFlags::STATIC_CONTENTS
        }

        fn intrinsic_width(&self) -> i32 {
            self.size.get()
        }

        fn intrinsic_height(&self) -> i32 {
            self.size.get()
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let (Some(texture), Some(snapshot)) = (self.texture.get(), snapshot.downcast_ref::<gtk::Snapshot>()) else {
                return;
            };
            let (wide, high) = (f64::from(texture.width()), f64::from(texture.height()));
            // All of the square, the middle of one that is not.
            let by = (width / wide).max(height / high);
            let (w, h) = (wide * by, high * by);
            let place = graphene::Rect::new(((width - w) / 2.0) as f32, ((height - h) / 2.0) as f32, w as f32, h as f32);
            let cut = texture.width() != texture.height();
            if cut {
                snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32));
            }
            snapshot.append_scaled_texture(texture, filter(by * scale()), &place);
            if cut {
                snapshot.pop();
            }
        }
    }
}

/// How a picture is drawn `by` as big as it is. Close to its own size, or
/// bigger, straight; much smaller, letters in it would break up.
fn filter(by: f64) -> gsk::ScalingFilter {
    if by < 0.5 { gsk::ScalingFilter::Trilinear } else { gsk::ScalingFilter::Linear }
}

glib::wrapper! {
    /// A texture for an avatar. Given the texture itself, libadwaita draws
    /// one with fewer pixels than the screen has as hard squares, and any
    /// other blurred a little.
    pub struct Sharp(ObjectSubclass<imp::Sharp>) @implements gdk::Paintable;
}

impl Sharp {
    pub(crate) fn new(texture: &gdk::Texture, size: i32) -> Self {
        let sharp: Self = glib::Object::new();
        let _ = sharp.imp().texture.set(texture.clone());
        sharp.imp().size.set(size);
        sharp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_asked_for_as_big_as_they_are_shown() {
        let icon = "https://cdn.discordapp.com/icons/1/abc.png?size=128";
        // A server's icon is 48 wide.
        for (percent, size) in [(100, 48), (125, 60), (150, 80), (200, 96), (300, 160)] {
            let asked = in_pixels(icon, 48 * percent / 100);
            assert!(asked.ends_with(&format!(".png?size={size}")), "{percent} %: {asked}");
        }
        for other in ["https://cdn.discordapp.com/role-icons/1/a.webp?size=40&quality=lossless", "https://cdn.discordapp.com/embed/avatars/1.png", "file:///a.png"] {
            assert_eq!(in_pixels(other, 96), other);
        }
    }

    #[test]
    fn only_much_bigger_ones_are_averaged() {
        assert_eq!(filter(1.0), gsk::ScalingFilter::Linear);
        assert_eq!(filter(1.25), gsk::ScalingFilter::Linear, "not as squares");
        assert_eq!(filter(0.9), gsk::ScalingFilter::Linear);
        assert_eq!(filter(0.3), gsk::ScalingFilter::Trilinear);
    }
}
