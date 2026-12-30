//! The colours of Nitro's names and profiles (`kc_app::nitro_colors`), as GTK
//! takes them.

pub(crate) use kc_app::nitro_colors::*;

pub(crate) fn rgba(color: Rgb) -> gtk::gdk::RGBA {
    gtk::gdk::RGBA::new(color[0], color[1], color[2], 1.0)
}
