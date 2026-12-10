//! A picture over the channel's upload limit: the "too large" prompt,
//! Auto Compress (picks a size and JPEG quality itself) and Compress (the
//! person picks both and sees the resulting file size before uploading).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk::gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::shell::AppState;

/// JPEG qualities Auto Compress tries, best first, with how much each one
/// costs in its score (in the same units as `resolution_value`).
const QUALITIES: [(u8, f64); 6] = [(92, 0.0), (85, -0.2), (78, -0.5), (70, -1.0), (60, -1.6), (50, -2.4)];
/// Past this longest side, more pixels are not worth any quality: Discord
/// shows pictures smaller than this, and a viewer opening it full size
/// rarely notices.
const RESOLUTION_CAP: u32 = 2560;
/// Auto Compress never goes below this longest side.
const SMALLEST_SIDE: u32 = 320;
/// Longest sides offered in the Compress dialog (those under the
/// picture's own).
const SIDES: [u32; 8] = [3840, 2560, 1920, 1600, 1280, 1024, 800, 640];
/// The quality the Compress dialog starts at.
const DEFAULT_QUALITY: u8 = 85;

/// A decoded picture, ready to be scaled and encoded on any thread.
pub(crate) struct Source {
    pixels: glib::Bytes,
    width: i32,
    height: i32,
    rowstride: i32,
    alpha: bool,
}

impl Source {
    /// Decodes `bytes` (anything GdkPixbuf reads, or WebP), turned upright
    /// as its EXIF orientation says. `None` for files that are not pictures.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Source> {
        if let Some(source) = Self::decode_webp(bytes) {
            return Some(source);
        }
        let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from(bytes));
        let pixbuf = Pixbuf::from_stream(&stream, gtk::gio::Cancellable::NONE).ok()?;
        let pixbuf = pixbuf.apply_embedded_orientation().unwrap_or(pixbuf);
        Some(Source {
            pixels: pixbuf.read_pixel_bytes(),
            width: pixbuf.width(),
            height: pixbuf.height(),
            rowstride: pixbuf.rowstride(),
            alpha: pixbuf.has_alpha(),
        })
    }

    fn decode_webp(bytes: &[u8]) -> Option<Source> {
        if !(bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP") {
            return None;
        }
        let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
        let (width, height) = decoder.dimensions();
        let mut pixels = vec![0; decoder.output_buffer_size()?];
        decoder.read_image(&mut pixels).ok()?;
        let alpha = decoder.has_alpha();
        let channels = if alpha { 4 } else { 3 };
        Some(Source {
            pixels: glib::Bytes::from_owned(pixels),
            width: i32::try_from(width).ok()?,
            height: i32::try_from(height).ok()?,
            rowstride: i32::try_from(width as usize * channels).ok()?,
            alpha,
        })
    }

    /// The picture as a pixbuf.
    pub(crate) fn pixbuf(&self) -> Pixbuf {
        Pixbuf::from_bytes(
            &self.pixels,
            Colorspace::Rgb,
            self.alpha,
            8,
            self.width,
            self.height,
            self.rowstride,
        )
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }

    fn longest_side(&self) -> u32 {
        self.width.max(self.height) as u32
    }

    /// The picture's size when its longest side is `side`.
    fn dimensions(&self, side: u32) -> (i32, i32) {
        let side = side.min(self.longest_side()).max(1);
        let scale = f64::from(side) / f64::from(self.longest_side());
        let scaled = |length: i32| ((f64::from(length) * scale).round() as i32).max(1);
        (scaled(self.width), scaled(self.height))
    }

    /// A JPEG of the picture with its longest side `side`, at `quality`
    /// (1-100). Transparency is flattened onto white.
    pub(crate) fn encode(&self, side: u32, quality: u8) -> Option<Encoded> {
        let pixbuf = Pixbuf::from_bytes(
            &self.pixels,
            Colorspace::Rgb,
            self.alpha,
            8,
            self.width,
            self.height,
            self.rowstride,
        );
        let (width, height) = self.dimensions(side);
        let scaled = if self.alpha {
            pixbuf.composite_color_simple(width, height, InterpType::Bilinear, 255, 64, 0xffff_ffff, 0xffff_ffff)?
        } else if (width, height) == (self.width, self.height) {
            pixbuf
        } else {
            pixbuf.scale_simple(width, height, InterpType::Bilinear)?
        };
        let quality = quality.clamp(1, 100).to_string();
        let bytes = scaled.save_to_bufferv("jpeg", &[("quality", quality.as_str())]).ok()?;
        Some(Encoded {
            bytes,
            width: width as u32,
            height: height as u32,
        })
    }
}

/// A compressed picture.
pub(crate) struct Encoded {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// How much a longest side is worth: twice its log₂, so halving the pixel
/// count costs 1. Pixels past `RESOLUTION_CAP` are worth nothing more.
fn resolution_value(side: u32) -> f64 {
    2.0 * f64::from(side.min(RESOLUTION_CAP)).log2()
}

/// Auto Compress: the JPEG that fits `limit` bytes and gives up the least,
/// weighing a smaller picture against a lower quality. `None` when not even
/// the smallest, lowest-quality one fits.
pub(crate) fn auto_compress(source: &Source, limit: usize) -> Option<Encoded> {
    let mut best: Option<(f64, Encoded)> = None;
    for (quality, cost) in QUALITIES {
        // Nothing at this quality or below can beat what we have.
        let ceiling = resolution_value(source.longest_side()) + cost;
        if best.as_ref().is_some_and(|(score, _)| *score >= ceiling) {
            break;
        }
        let Some((side, encoded)) = largest_that_fits(source, quality, limit) else {
            continue;
        };
        let score = resolution_value(side) + cost;
        if best.as_ref().is_none_or(|(best_score, _)| score > *best_score) {
            best = Some((score, encoded));
        }
    }
    best.map(|(_, encoded)| encoded)
}

/// The largest longest side (within a few percent) at which `quality` fits
/// `limit`, and that encoding. A JPEG's size grows about with its pixel
/// count, so each guess scales the side by the square root of how far off
/// the last was; once one fits, a few halvings close the gap to the
/// smallest side that did not.
fn largest_that_fits(source: &Source, quality: u8, limit: usize) -> Option<(u32, Encoded)> {
    let smallest = SMALLEST_SIDE.min(source.longest_side());
    let mut side = source.longest_side();
    let mut too_big = None;
    let mut fit = None;
    for _ in 0..6 {
        let encoded = source.encode(side, quality)?;
        let length = encoded.bytes.len();
        if length <= limit {
            fit = Some((side, encoded));
            break;
        }
        too_big = Some(side);
        if side <= smallest {
            return None;
        }
        let ratio = (limit as f64 / length as f64).sqrt() * 0.96;
        side = ((f64::from(side) * ratio) as u32).clamp(smallest, side - 1);
    }
    let (mut low, mut encoded) = fit?;
    let Some(mut high) = too_big else {
        return Some((low, encoded));
    };
    for _ in 0..4 {
        if high - low <= (high / 40).max(1) {
            break;
        }
        let middle = low + (high - low) / 2;
        let attempt = source.encode(middle, quality)?;
        if attempt.bytes.len() <= limit {
            (low, encoded) = (middle, attempt);
        } else {
            high = middle;
        }
    }
    Some((low, encoded))
}

/// `name` with a `.jpg` extension in place of its own.
pub(crate) fn jpeg_name(name: &str) -> String {
    let stem = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    };
    format!("{stem}.jpg")
}

fn size(bytes: usize) -> String {
    crate::markdown::format_size(bytes as u64)
}

impl AppState {
    /// `name` is over the channel's upload limit: offer to leave it out or,
    /// for a still picture, to compress it.
    pub(crate) fn prompt_too_large(self: &Rc<Self>, name: String, bytes: Vec<u8>) {
        let limit = self.upload_limit();
        let picture = crate::composer::is_picture(&name, &bytes)
            && !(crate::animation::is_gif(&bytes) && crate::animation::decode(&bytes).is_some());
        let mut body = format!(
            "{name} is {}, over the {} you can upload in this channel.",
            size(bytes.len()),
            size(limit)
        );
        if picture {
            body.push_str(" It can be compressed to fit.");
        } else if crate::animation::is_gif(&bytes) {
            body.push_str(" Animated GIFs cannot be compressed here.");
        }
        let dialog = adw::AlertDialog::new(Some("File Too Large"), Some(&body));
        if !picture {
            dialog.add_responses(&[("close", "OK")]);
            dialog.set_close_response("close");
            dialog.present(Some(&self.window));
            return;
        }
        dialog.add_responses(&[("cancel", "Cancel Upload"), ("compress", "Compress…"), ("auto", "Auto Compress")]);
        dialog.set_response_appearance("auto", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("auto"));
        dialog.set_close_response("cancel");
        let bytes = Arc::new(bytes);
        let app = self.clone();
        dialog.connect_response(None, move |_, response| match response {
            "auto" => app.auto_compress_upload(name.clone(), bytes.clone()),
            "compress" => app.show_compress_dialog(name.clone(), bytes.clone()),
            _ => {}
        });
        dialog.present(Some(&self.window));
    }

    /// Compresses the picture to fit on its own, with a spinner (and a
    /// Cancel) while it works, then attaches it.
    fn auto_compress_upload(self: &Rc<Self>, name: String, bytes: Arc<Vec<u8>>) {
        let limit = self.upload_limit();
        let dialog = adw::Dialog::new();
        dialog.set_title("Compressing");
        dialog.set_can_close(true);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.set_margin_top(24);
        content.set_margin_bottom(24);
        content.set_margin_start(24);
        content.set_margin_end(24);
        let spinner = adw::Spinner::new();
        spinner.set_size_request(32, 32);
        content.append(&spinner);
        let text = gtk::Label::new(Some(&format!("Fitting {name} under {}…", size(limit))));
        text.set_wrap(true);
        text.set_max_width_chars(36);
        content.append(&text);
        let cancel = gtk::Button::with_label("Cancel");
        cancel.add_css_class("pill");
        cancel.set_halign(gtk::Align::Center);
        let closer = dialog.clone();
        cancel.connect_clicked(move |_| {
            closer.close();
        });
        content.append(&cancel);
        dialog.set_child(Some(&content));
        dialog.present(Some(&self.window));

        let cancelled = Rc::new(Cell::new(false));
        let flag = cancelled.clone();
        dialog.connect_closed(move |_| flag.set(true));

        let original = bytes.len();
        let shown = glib::SendWeakRef::from(dialog.downgrade());
        let cancelled = glib::thread_guard::ThreadGuard::new(cancelled);
        self.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    let source = Source::decode(&bytes)?;
                    auto_compress(&source, limit)
                })
                .await
                .ok()
                .flatten()
            },
            move |app, result| {
                if cancelled.get_ref().get() {
                    return;
                }
                if let Some(dialog) = shown.upgrade() {
                    dialog.close();
                }
                match result {
                    Some(encoded) => {
                        app.set_status(&format!(
                            "Compressed {name}: {} → {} ({}×{})",
                            size(original),
                            size(encoded.bytes.len()),
                            encoded.width,
                            encoded.height
                        ));
                        app.add_upload(jpeg_name(&name), encoded.bytes);
                    }
                    None => app.set_status(&format!("Could not compress {name} under {}", size(limit))),
                }
            },
        );
    }

    /// The Compress dialog: a resolution and a quality, the file size they
    /// make, and Upload once that fits the channel's limit.
    fn show_compress_dialog(self: &Rc<Self>, name: String, bytes: Arc<Vec<u8>>) {
        let dialog = adw::Dialog::new();
        dialog.set_title("Compress");
        dialog.set_content_width(480);

        let page = adw::PreferencesPage::new();
        let group = adw::PreferencesGroup::new();
        group.set_title(&glib::markup_escape_text(&name));
        group.set_description(Some(&format!("Originally {}", size(bytes.len()))));
        let original = bytes.len();
        page.add(&group);

        let resolution = adw::ComboRow::new();
        resolution.set_title("Resolution");
        resolution.set_sensitive(false);
        group.add(&resolution);

        let quality_row = adw::ActionRow::new();
        quality_row.set_title("Quality");
        quality_row.set_subtitle("Lower compresses more");
        let quality = gtk::Scale::with_range(gtk::Orientation::Horizontal, 10.0, 100.0, 1.0);
        quality.set_value(f64::from(DEFAULT_QUALITY));
        quality.set_draw_value(true);
        quality.set_value_pos(gtk::PositionType::Left);
        quality.set_digits(0);
        quality.set_hexpand(true);
        quality.set_size_request(180, -1);
        quality.set_valign(gtk::Align::Center);
        quality.set_sensitive(false);
        quality.set_format_value_func(|_, value| format!("{value:.0}%"));
        quality_row.add_suffix(&quality);
        group.add(&quality_row);

        let result_row = adw::ActionRow::new();
        result_row.set_title("File Size");
        let spinner = adw::Spinner::new();
        result_row.add_suffix(&spinner);
        let result = gtk::Label::new(Some("Reading the picture…"));
        result.add_css_class("numeric");
        result.set_wrap(true);
        result.set_max_width_chars(22);
        result.set_justify(gtk::Justification::Right);
        result.set_xalign(1.0);
        result_row.add_suffix(&result);
        group.add(&result_row);

        let cancel = gtk::Button::with_label("Cancel");
        let upload = gtk::Button::with_label("Upload");
        upload.add_css_class("suggested-action");
        upload.set_sensitive(false);
        let header = adw::HeaderBar::new();
        header.set_show_start_title_buttons(false);
        header.set_show_end_title_buttons(false);
        header.pack_start(&cancel);
        header.pack_end(&upload);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&page));
        dialog.set_child(Some(&view));
        let closer = dialog.clone();
        cancel.connect_clicked(move |_| {
            closer.close();
        });
        dialog.present(Some(&self.window));

        let state = Rc::new(CompressState {
            source: RefCell::new(None),
            sides: RefCell::new(Vec::new()),
            generation: Cell::new(0),
            ready: RefCell::new(None),
            debounce: RefCell::new(None),
        });
        let ui = CompressUi {
            group: group.clone(),
            resolution: resolution.clone(),
            quality: quality.clone(),
            spinner: spinner.clone(),
            result: result.clone(),
            upload: upload.clone(),
        };

        // A finished size check is for the settings it was made with; once
        // anything changes, Upload waits for the next.
        let recompute = {
            let app = self.clone();
            let state = state.clone();
            let ui = ui.clone();
            Rc::new(move || app.compute_compressed_size(&state, &ui))
        };
        let run = recompute.clone();
        resolution.connect_selected_notify(move |_| run());
        // The slider measures once it settles (on release, or a moment
        // after the last key press), not on every step of a drag.
        let settle = state.clone();
        let run = recompute.clone();
        let pending = ui.clone();
        quality.connect_value_changed(move |_| {
            settle.generation.set(settle.generation.get() + 1);
            *settle.ready.borrow_mut() = None;
            pending.upload.set_sensitive(false);
            if let Some(source) = settle.debounce.take() {
                source.remove();
            }
            let run = run.clone();
            let clear = settle.clone();
            let id = glib::timeout_add_local_once(Duration::from_millis(350), move || {
                clear.debounce.take();
                run();
            });
            *settle.debounce.borrow_mut() = Some(id);
        });
        let stop = state.clone();
        dialog.connect_closed(move |_| {
            stop.generation.set(stop.generation.get() + 1);
            if let Some(source) = stop.debounce.take() {
                source.remove();
            }
        });

        let app = self.clone();
        let chosen = state.clone();
        let closer = dialog.clone();
        upload.connect_clicked(move |_| {
            let Some(encoded) = chosen.ready.borrow_mut().take() else {
                return;
            };
            closer.close();
            app.add_upload(jpeg_name(&name), encoded.bytes);
        });

        // Decode once, then offer the sizes under the picture's own.
        let shown = glib::SendWeakRef::from(dialog.downgrade());
        let state = glib::thread_guard::ThreadGuard::new((state, ui, recompute));
        self.spawn(
            async move {
                tokio::task::spawn_blocking(move || Source::decode(&bytes))
                    .await
                    .ok()
                    .flatten()
            },
            move |_, source| {
                if shown.upgrade().is_none() {
                    return;
                }
                let (state, ui, recompute) = state.into_inner();
                let Some(source) = source else {
                    ui.spinner.set_visible(false);
                    ui.result.set_text("This picture could not be read");
                    return;
                };
                let (width, height) = source.size();
                let mut sides = vec![source.longest_side()];
                sides.extend(SIDES.iter().copied().filter(|side| *side < source.longest_side()));
                let labels: Vec<String> = sides
                    .iter()
                    .map(|side| {
                        let (w, h) = source.dimensions(*side);
                        format!("{w} × {h}")
                    })
                    .collect();
                ui.group.set_description(Some(&format!("Originally {width} × {height}, {}", size(original))));
                let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                *state.sides.borrow_mut() = sides;
                *state.source.borrow_mut() = Some(Arc::new(source));
                ui.resolution.set_model(Some(&gtk::StringList::new(&labels)));
                ui.resolution.set_sensitive(true);
                ui.quality.set_sensitive(true);
                // Setting the model already asked for a size if it moved
                // the selection; ask again to be sure.
                recompute();
            },
        );
    }

    /// Encodes the picture at the dialog's settings away from the main
    /// thread and shows the size; Upload turns on only when it fits.
    fn compute_compressed_size(self: &Rc<Self>, state: &Rc<CompressState>, ui: &CompressUi) {
        let generation = state.generation.get() + 1;
        state.generation.set(generation);
        *state.ready.borrow_mut() = None;
        ui.upload.set_sensitive(false);
        let Some(source) = state.source.borrow().clone() else {
            return;
        };
        let Some(side) = state.sides.borrow().get(ui.resolution.selected() as usize).copied() else {
            return;
        };
        let quality = ui.quality.value().round() as u8;
        ui.spinner.set_visible(true);
        ui.result.set_text("Measuring…");
        ui.result.remove_css_class("error");
        ui.result.remove_css_class("success");

        let guarded = glib::thread_guard::ThreadGuard::new((state.clone(), ui.clone()));
        self.spawn(
            async move {
                tokio::task::spawn_blocking(move || source.encode(side, quality))
                    .await
                    .ok()
                    .flatten()
            },
            move |app, encoded| {
                let (state, ui) = guarded.into_inner();
                if state.generation.get() != generation {
                    return;
                }
                ui.spinner.set_visible(false);
                let Some(encoded) = encoded else {
                    ui.result.set_text("Could not compress it");
                    ui.result.add_css_class("error");
                    return;
                };
                // The channel may have changed since the dialog opened.
                let limit = app.upload_limit();
                let length = encoded.bytes.len();
                if length <= limit {
                    ui.result.set_text(&format!("{} of {}", size(length), size(limit)));
                    ui.result.add_css_class("success");
                    ui.upload.set_sensitive(true);
                    *state.ready.borrow_mut() = Some(encoded);
                } else {
                    ui.result.set_text(&format!("{}, over {}", size(length), size(limit)));
                    ui.result.add_css_class("error");
                }
            },
        );
    }
}

/// What the Compress dialog keeps between size checks.
struct CompressState {
    source: RefCell<Option<Arc<Source>>>,
    /// The longest side of each resolution offered, in the list's order.
    sides: RefCell<Vec<u32>>,
    /// Bumped on every change, so a check for older settings is ignored.
    generation: Cell<u64>,
    /// The last check's picture, when it fits.
    ready: RefCell<Option<Encoded>>,
    debounce: RefCell<Option<glib::SourceId>>,
}

#[derive(Clone)]
struct CompressUi {
    group: adw::PreferencesGroup,
    resolution: adw::ComboRow,
    quality: gtk::Scale,
    spinner: adw::Spinner,
    result: gtk::Label,
    upload: gtk::Button,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A noisy picture (so JPEG cannot squeeze it to nothing).
    fn noisy(width: i32, height: i32) -> Source {
        let mut pixels = Vec::with_capacity((width * height * 3) as usize);
        let mut seed: u32 = 12345;
        for _ in 0..width * height * 3 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            pixels.push((seed >> 16) as u8);
        }
        Source {
            pixels: glib::Bytes::from_owned(pixels),
            width,
            height,
            rowstride: width * 3,
            alpha: false,
        }
    }

    #[test]
    fn auto_compress_fits_the_limit() {
        let source = noisy(1200, 800);
        let full = source.encode(1200, 92).expect("encodes").bytes.len();
        let limit = full / 5;
        let encoded = auto_compress(&source, limit).expect("fits");
        assert!(encoded.bytes.len() <= limit, "{} > {limit}", encoded.bytes.len());
        assert!(encoded.width <= 1200 && encoded.height <= 800);
        // The shape is kept.
        let ratio = f64::from(encoded.width) / f64::from(encoded.height);
        assert!((ratio - 1.5).abs() < 0.02, "{ratio}");
    }

    #[test]
    fn auto_compress_keeps_full_size_when_it_already_fits() {
        let source = noisy(400, 300);
        let best = source.encode(400, 92).expect("encodes").bytes.len();
        let encoded = auto_compress(&source, best).expect("fits");
        assert_eq!((encoded.width, encoded.height), (400, 300));
        assert_eq!(encoded.bytes.len(), best);
    }

    #[test]
    fn auto_compress_trades_pixels_past_the_cap_before_quality() {
        // Pixels past the cap are free to give up, so a picture larger
        // than the cap that fits at the cap keeps the best quality.
        let source = noisy(3000, 200);
        let at_cap = source.encode(RESOLUTION_CAP, 92).expect("encodes").bytes.len();
        let encoded = auto_compress(&source, at_cap).expect("fits");
        assert!(encoded.width >= RESOLUTION_CAP * 9 / 10, "{}", encoded.width);
        let at_92 = source.encode(encoded.width, 92).expect("encodes").bytes.len();
        assert_eq!(encoded.bytes.len(), at_92, "kept quality 92");
    }

    #[test]
    fn auto_compress_gives_up_when_nothing_fits() {
        assert!(auto_compress(&noisy(400, 300), 200).is_none());
    }

    #[test]
    fn transparent_pictures_encode() {
        let source = Source {
            pixels: glib::Bytes::from_owned(vec![0u8; 8 * 8 * 4]),
            width: 8,
            height: 8,
            rowstride: 32,
            alpha: true,
        };
        let encoded = source.encode(4, 80).expect("encodes");
        assert_eq!((encoded.width, encoded.height), (4, 4));
        assert!(encoded.bytes.starts_with(&[0xff, 0xd8]));
    }

    #[test]
    fn names_become_jpeg() {
        assert_eq!(jpeg_name("photo.png"), "photo.jpg");
        assert_eq!(jpeg_name("a.b.webp"), "a.b.jpg");
        assert_eq!(jpeg_name("noext"), "noext.jpg");
        assert_eq!(jpeg_name(".hidden"), ".hidden.jpg");
    }

    #[test]
    fn resolution_stops_counting_past_the_cap() {
        assert_eq!(resolution_value(4000), resolution_value(RESOLUTION_CAP));
        assert!(resolution_value(1280) < resolution_value(2560));
    }
}
