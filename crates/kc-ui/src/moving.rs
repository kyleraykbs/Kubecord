//! Moving pictures around people: avatars and banners that move, what is
//! drawn around an avatar, and the effects and frames of a profile.
//!
//! A [`Scene`] is a widget that draws such pictures over whatever it lies on.
//! Their frames are made on a thread of their own, a few ahead of the one
//! shown, and nothing else is kept: a scene out of view, or one nobody asks
//! to play, has no thread and no frames.

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use crate::images::ImageCache;

/// Frames made ahead of the one shown.
const AHEAD: usize = 2;
/// A picture's thread starts this long before its first frame is due.
const EARLY: Duration = Duration::from_millis(150);

struct Frame {
    texture: gdk::Texture,
    shown_for: Duration,
}

/// As browsers have it: a frame said to be shown for no time gets 100 ms.
fn shown_for(milliseconds: u32) -> Duration {
    Duration::from_millis(if milliseconds <= 10 { 100 } else { u64::from(milliseconds) })
}

/// Makes the frames of the picture in `file`, over and over. Ends when the
/// receiver is gone, or after the one frame of a still picture.
fn frames(file: PathBuf) -> async_channel::Receiver<Frame> {
    let (send, receive) = async_channel::bounded(AHEAD);
    let made = std::thread::Builder::new().name("kc-moving".to_owned()).spawn(move || {
        while let Some(many) = play_through(&file, &send) {
            if many < 2 || send.is_closed() {
                break;
            }
        }
    });
    if let Err(error) = made {
        tracing::warn!(%error, "no thread for a moving picture");
    }
    receive
}

/// Sends each frame once, and says how many there were.
fn play_through(file: &Path, send: &async_channel::Sender<Frame>) -> Option<usize> {
    let mut start = [0; 12];
    std::io::Read::read_exact(&mut File::open(file).ok()?, &mut start).ok()?;
    if &start[..4] == b"RIFF" {
        webp_frames(file, send)
    } else if &start[..4] == b"\x89PNG" {
        png_frames(file, send)
    } else {
        let texture = crate::images::decode_blocking(std::fs::read(file).ok()?)?;
        send.send_blocking(Frame { texture, shown_for: Duration::MAX }).ok()?;
        Some(1)
    }
}

fn texture(width: usize, height: usize, pixels: Vec<u8>) -> gdk::Texture {
    let channels = pixels.len() / (width * height).max(1);
    let format = if channels == 4 { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    gdk::MemoryTexture::new(width as i32, height as i32, format, &glib::Bytes::from_owned(pixels), width * channels).upcast()
}

fn webp_frames(file: &Path, send: &async_channel::Sender<Frame>) -> Option<usize> {
    let mut decoder = image_webp::WebPDecoder::new(BufReader::new(File::open(file).ok()?)).ok()?;
    let (width, height) = decoder.dimensions();
    let size = decoder.output_buffer_size()?;
    let moves = decoder.is_animated();
    let mut many = 0;
    loop {
        let mut pixels = vec![0; size];
        let time = if moves {
            match decoder.read_frame(&mut pixels) {
                Ok(time) => shown_for(time),
                Err(_) => break,
            }
        } else {
            decoder.read_image(&mut pixels).ok()?;
            Duration::MAX
        };
        many += 1;
        send.send_blocking(Frame { texture: texture(width as usize, height as usize, pixels), shown_for: time }).ok()?;
        if !moves {
            break;
        }
    }
    (many > 0).then_some(many)
}

fn png_frames(file: &Path, send: &async_channel::Sender<Frame>) -> Option<usize> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(file).ok()?));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = (reader.info().width as usize, reader.info().height as usize);
    let moves = reader.info().animation_control().is_some();
    let mut part = vec![0; reader.output_buffer_size()?];
    let mut canvas = vec![0; width.checked_mul(height)?.checked_mul(4)?];
    let mut many = 0;
    while let Ok(info) = reader.next_frame(&mut part) {
        let own = &part[..info.buffer_size()];
        let grey = info.color_type == png::ColorType::GrayscaleAlpha;
        let pixel = |at: usize| -> [u8; 4] {
            if grey {
                let (value, alpha) = (own[at * 2], own[at * 2 + 1]);
                [value, value, value, alpha]
            } else {
                [own[at * 4], own[at * 4 + 1], own[at * 4 + 2], own[at * 4 + 3]]
            }
        };
        let Some(control) = reader.info().frame_control().copied() else {
            if moves {
                // A picture for programs that cannot play the others.
                continue;
            }
            let pixels = (0..width * height).flat_map(pixel).collect();
            send.send_blocking(Frame { texture: texture(width, height, pixels), shown_for: Duration::MAX }).ok()?;
            return Some(1);
        };
        let (left, top) = (control.x_offset as usize, control.y_offset as usize);
        let (across, down) = (control.width as usize, control.height as usize);
        let before = (control.dispose_op == png::DisposeOp::Previous).then(|| canvas.clone());
        for y in 0..down {
            for x in 0..across {
                let to = ((top + y) * width + left + x) * 4;
                let under = canvas.get_mut(to..to + 4)?;
                let over = pixel(y * across + x);
                match (control.blend_op, over[3]) {
                    (png::BlendOp::Source, _) | (_, 255) => under.copy_from_slice(&over),
                    (_, 0) => {}
                    _ => blend(under, over),
                }
            }
        }
        many += 1;
        let time = u32::from(control.delay_num) * 1000 / u32::from(if control.delay_den == 0 { 100 } else { control.delay_den });
        send.send_blocking(Frame { texture: texture(width, height, canvas.clone()), shown_for: shown_for(time) }).ok()?;
        match (control.dispose_op, before) {
            (png::DisposeOp::Background, _) => {
                for y in top..top + down {
                    canvas.get_mut((y * width + left) * 4..(y * width + left + across) * 4)?.fill(0);
                }
            }
            (_, Some(before)) => canvas = before,
            _ => {}
        }
    }
    (many > 0).then_some(many)
}

/// Lays `over` on `under`; both have their colours whole.
fn blend(under: &mut [u8], over: [u8; 4]) {
    let (top, bottom) = (u32::from(over[3]), u32::from(under[3]));
    let rest = bottom * (255 - top) / 255;
    let alpha = top + rest;
    for (under, over) in under.iter_mut().zip(over).take(3) {
        *under = ((u32::from(over) * top + u32::from(*under) * rest) / alpha.max(1)) as u8;
    }
    under[3] = alpha as u8;
}

/// Where in the scene a picture goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Place {
    /// All of it, the picture cut to fit.
    Fill,
    /// All of it, cut to an avatar's shape.
    Face,
    /// Around it: this many times its size.
    Around(f32),
    /// As wide as it, from the top, moved by this much.
    Top { x: f32, y: f32 },
    /// A piece of a frame, which is wider than the scene by `beside` on each
    /// side and higher by `above` and `below`, for each unit of its width.
    Frame { piece: Piece, at: Anchor, only_tall: bool, beside: f32, above: f32, below: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    Staple,
    Rail,
    Border,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    Top,
    Middle,
    Bottom,
}

/// Where a picture of `picture` goes in a scene of `width` by `height`, how
/// often it is repeated downwards, and whether it is cut to the scene's height.
fn placed(place: Place, width: f32, height: f32, picture: (f32, f32)) -> Option<(graphene::Rect, usize, bool)> {
    let (own_width, own_height) = (picture.0.max(1.0), picture.1.max(1.0));
    let whole = |rect| Some((rect, 1, false));
    match place {
        Place::Fill | Place::Face => {
            let scale = (width / own_width).max(height / own_height);
            let (across, down) = (own_width * scale, own_height * scale);
            whole(graphene::Rect::new((width - across) / 2.0, (height - down) / 2.0, across, down))
        }
        Place::Around(times) => {
            let side = width.min(height) * times;
            whole(graphene::Rect::new((width - side) / 2.0, (height - side) / 2.0, side, side))
        }
        Place::Top { x, y } => whole(graphene::Rect::new(x, y, width, own_height * width / own_width)),
        Place::Frame { piece, at, only_tall, beside, above, below } => {
            // Discord leaves these out where they would meet in the middle.
            if only_tall && width / height.max(1.0) >= 300.0 / 480.0 {
                return None;
            }
            let across = width * (1.0 + 2.0 * beside);
            let down = own_height * across / own_width;
            let left = -width * beside;
            let top = match (piece, at) {
                (Piece::Border, _) => 0.0,
                (Piece::Staple, Anchor::Top) => -width * above,
                (Piece::Staple, Anchor::Bottom) => height + width * below - down,
                (_, Anchor::Top) => 0.0,
                (_, Anchor::Middle) => (height - down) / 2.0,
                (_, Anchor::Bottom) => height - down,
            };
            let times = if piece == Piece::Border { (height / down.max(1.0)).ceil().max(1.0) as usize } else { 1 };
            Some((graphene::Rect::new(left, top, across, down), times, piece != Piece::Staple))
        }
    }
}

/// When a picture of an effect plays. Without one it plays all the time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Timing {
    pub start: Duration,
    pub lasts: Duration,
    /// Plays again and again, with this long between.
    pub again: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layer {
    /// What moves, if it does.
    pub moving: Option<String>,
    /// Shown while that does not play.
    pub still: Option<String>,
    pub place: Place,
    pub timing: Option<Timing>,
}

#[derive(Default)]
struct Shown {
    now: Option<gdk::Texture>,
    still: Option<gdk::Texture>,
}

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
}

/// How many scenes there are, for tests.
pub(crate) fn live() -> usize {
    LIVE.get()
}

glib::wrapper! {
    pub struct Scene(ObjectSubclass<imp::Scene>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Scene {
        pub(super) images: RefCell<Option<ImageCache>>,
        pub(super) layers: RefCell<Vec<(Layer, Shown)>>,
        /// Plays whenever it is in view, else only when asked to.
        pub(super) always: Cell<bool>,
        pub(super) hovered: Cell<bool>,
        pub(super) talking: Cell<bool>,
        /// The avatar it lies on, whose picture goes while this one moves.
        pub(super) over: glib::WeakRef<libadwaita::Avatar>,
        pub(super) playing: RefCell<Vec<glib::JoinHandle<()>>>,
    }

    impl Drop for Scene {
        fn drop(&mut self) {
            LIVE.set(LIVE.get().saturating_sub(1));
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Scene {
        const NAME: &'static str = "KcScene";
        type Type = super::Scene;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Scene {
        fn constructed(&self) {
            self.parent_constructed();
            LIVE.set(LIVE.get() + 1);
        }

        fn dispose(&self) {
            self.obj().stop();
        }
    }

    impl WidgetImpl for Scene {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn map(&self) {
            self.parent_map();
            self.obj().update();
        }

        fn unmap(&self) {
            self.parent_unmap();
            // Being moved to another place is not the end of it.
            let weak = self.obj().downgrade();
            glib::idle_add_local_once(move || {
                if let Some(scene) = weak.upgrade() {
                    scene.update();
                }
            });
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            let all = graphene::Rect::new(0.0, 0.0, width, height);
            for (layer, shown) in &*self.layers.borrow() {
                let Some(texture) = shown.now.as_ref().or(shown.still.as_ref()) else { continue };
                let size = (texture.width() as f32, texture.height() as f32);
                let Some((place, times, cut)) = placed(layer.place, width, height, size) else { continue };
                let clipped = match layer.place {
                    Place::Fill => {
                        snapshot.push_clip(&all);
                        true
                    }
                    Place::Face => {
                        let round = if crate::theme::square_icons() { 0.24 } else { 0.5 };
                        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(all, width.min(height) * round));
                        true
                    }
                    _ if cut => {
                        snapshot.push_clip(&graphene::Rect::new(place.x(), 0.0, place.width(), height));
                        true
                    }
                    _ => false,
                };
                for n in 0..times {
                    // Pieces that repeat meet on whole pixels, else a line shows.
                    let edge = |n: usize| {
                        let at = place.y() + n as f32 * place.height();
                        if times > 1 { at.round() } else { at }
                    };
                    let at = graphene::Rect::new(place.x(), edge(n), place.width(), edge(n + 1) - edge(n));
                    snapshot.append_scaled_texture(texture, gsk::ScalingFilter::Trilinear, &at);
                }
                if clipped {
                    snapshot.pop();
                }
            }
        }
    }
}

impl Scene {
    /// Draws `layers`, the first at the bottom. `always` plays them for as
    /// long as they are in view, else while hovered or talking.
    pub(crate) fn new(images: &ImageCache, layers: Vec<Layer>, always: bool) -> Self {
        let scene: Self = glib::Object::new();
        scene.set_can_target(false);
        scene.set_can_focus(false);
        let imp = scene.imp();
        imp.always.set(always);
        imp.images.replace(Some(images.clone()));
        let stills: Vec<Option<String>> = layers.iter().map(|layer| layer.still.clone()).collect();
        imp.layers.replace(layers.into_iter().map(|layer| (layer, Shown::default())).collect());
        for (n, url) in stills.into_iter().enumerate() {
            let Some(url) = url else { continue };
            let weak = scene.downgrade();
            images.load(&url, move |texture| {
                if let Some(scene) = weak.upgrade() {
                    if let Some((_, shown)) = scene.imp().layers.borrow_mut().get_mut(n) {
                        shown.still = Some(texture.clone());
                    }
                    scene.queue_draw();
                }
            });
        }
        scene
    }

    /// Says which avatar it lies on.
    pub(crate) fn lie_over(&self, avatar: &libadwaita::Avatar) {
        self.imp().over.set(Some(avatar));
    }

    /// What moves may be see-through: the still picture under it would show.
    /// Only the picture goes, the ring around the avatar is the avatar's own.
    fn hide_what_is_under(&self) {
        let Some(avatar) = self.imp().over.upgrade() else { return };
        let moves = self.imp().layers.borrow().iter().any(|(layer, shown)| layer.place == Place::Face && shown.now.is_some());
        let mut child = avatar.first_child();
        while let Some(part) = child {
            part.set_opacity(if moves { 0.0 } else { 1.0 });
            child = part.next_sibling();
        }
    }

    pub(crate) fn set_hovered(&self, on: bool) {
        self.imp().hovered.set(on);
        self.update();
    }

    pub(crate) fn set_talking(&self, on: bool) {
        self.imp().talking.set(on);
        self.update();
    }

    /// Whether something that moves is drawn now, for tests.
    pub(crate) fn moves_now(&self) -> bool {
        self.imp().layers.borrow().iter().any(|(_, shown)| shown.now.is_some())
    }

    fn update(&self) {
        let imp = self.imp();
        let asked = imp.always.get() || imp.hovered.get() || imp.talking.get();
        if self.is_mapped() && asked && !crate::motion::still() {
            self.start();
        } else {
            self.stop();
        }
    }

    fn stop(&self) {
        let playing = self.imp().playing.take();
        if playing.is_empty() {
            return;
        }
        for one in playing {
            one.abort();
        }
        for (_, shown) in &mut *self.imp().layers.borrow_mut() {
            shown.now = None;
        }
        self.hide_what_is_under();
        self.queue_draw();
    }

    fn start(&self) {
        let imp = self.imp();
        if !imp.playing.borrow().is_empty() {
            return;
        }
        let layers: Vec<(usize, Layer)> =
            imp.layers.borrow().iter().enumerate().filter(|(_, (layer, _))| layer.moving.is_some()).map(|(n, (layer, _))| (n, layer.clone())).collect();
        let Some(images) = imp.images.borrow().clone().filter(|_| !layers.is_empty()) else { return };
        let weak = self.downgrade();
        let all = glib::spawn_future_local(async move {
            // All are asked for at once, and none starts before all are here.
            let coming: Vec<_> = layers
                .into_iter()
                .filter_map(|(n, layer)| {
                    let (send, receive) = async_channel::bounded(1);
                    images.file(layer.moving.as_deref()?, "moving", move |path| {
                        let _ = send.try_send(path);
                    });
                    Some((n, layer, receive))
                })
                .collect();
            let mut here = Vec::new();
            for (n, layer, receive) in coming {
                if let Ok(Some(path)) = receive.recv().await {
                    here.push((n, layer, path));
                }
            }
            let Some(scene) = weak.upgrade() else { return };
            let began = Instant::now();
            for (n, layer, path) in here {
                let one = glib::spawn_future_local(play(scene.downgrade(), n, layer.timing, path, began));
                scene.imp().playing.borrow_mut().push(one);
            }
        });
        imp.playing.borrow_mut().push(all);
    }

    fn show(&self, n: usize, texture: Option<gdk::Texture>) {
        if let Some((_, shown)) = self.imp().layers.borrow_mut().get_mut(n) {
            shown.now = texture;
        }
        self.hide_what_is_under();
        self.queue_draw();
    }
}

/// Nothing plays in a window nobody is at, as with GIFs.
async fn while_away() {
    while !(crate::animation::window_focused() || crate::animation::animate_unfocused()) {
        glib::timeout_future(Duration::from_millis(250)).await;
    }
}

async fn until(at: Instant) {
    let left = at.saturating_duration_since(Instant::now());
    if !left.is_zero() {
        glib::timeout_future(left).await;
    }
}

async fn play(scene: glib::WeakRef<Scene>, n: usize, timing: Option<Timing>, file: PathBuf, began: Instant) {
    let mut start = began + timing.map_or(Duration::ZERO, |timing| timing.start);
    loop {
        until(start.checked_sub(EARLY).unwrap_or(start)).await;
        while_away().await;
        let frames = frames(file.clone());
        until(start).await;
        // Without a pause between, one that loops just goes on.
        let end = timing.filter(|timing| timing.again.is_none_or(|pause| !pause.is_zero())).map(|timing| start + timing.lasts);
        let mut due = Instant::now();
        loop {
            let next = frames.recv();
            let Ok(frame) = (match end {
                Some(end) => match glib::future_with_timeout(end.saturating_duration_since(Instant::now()), next).await {
                    Ok(frame) => frame,
                    Err(_) => break,
                },
                None => next.await,
            }) else {
                // Only one frame: it stays.
                if let Some(end) = end {
                    until(end).await;
                    break;
                }
                return;
            };
            until(end.map_or(due, |end| due.min(end))).await;
            if end.is_some_and(|end| Instant::now() >= end) {
                break;
            }
            while_away().await;
            let Some(scene) = scene.upgrade() else { return };
            scene.show(n, Some(frame.texture));
            // Behind by more than a frame or two: not made up for.
            let now = Instant::now();
            due = if now.saturating_duration_since(due) > Duration::from_millis(100) { now } else { due };
            due += frame.shown_for.min(Duration::from_secs(3600));
        }
        drop(frames);
        let Some(scene) = scene.upgrade() else { return };
        scene.show(n, None);
        let Some(pause) = timing.and_then(|timing| timing.again) else { return };
        start = (start + timing.map_or(Duration::ZERO, |timing| timing.lasts) + pause).max(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(texture: &gdk::Texture) -> Vec<u8> {
        let mut download = gdk::TextureDownloader::new(texture);
        download.set_format(gdk::MemoryFormat::R8g8b8a8);
        download.download_bytes().0.to_vec()
    }

    /// An animated PNG of 2 by 1: red; then the right half green over it;
    /// then nothing over the left half, which was cleared.
    fn sample() -> PathBuf {
        let file = std::env::temp_dir().join(format!("kc-moving-{}.png", std::process::id()));
        let mut encoder = png::Encoder::new(File::create(&file).unwrap(), 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_animated(3, 0).unwrap();
        encoder.set_frame_delay(5, 100).unwrap();
        encoder.set_blend_op(png::BlendOp::Over).unwrap();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[255, 0, 0, 255, 255, 0, 0, 255]).unwrap();
        writer.set_frame_dimension(1, 1).unwrap();
        writer.set_frame_position(1, 0).unwrap();
        writer.set_dispose_op(png::DisposeOp::Background).unwrap();
        writer.write_image_data(&[0, 255, 0, 255]).unwrap();
        writer.set_frame_position(0, 0).unwrap();
        writer.set_dispose_op(png::DisposeOp::None).unwrap();
        writer.write_image_data(&[0, 0, 255, 0]).unwrap();
        writer.finish().unwrap();
        file
    }

    #[test]
    fn an_animated_png_plays_over_and_over_until_nobody_looks() {
        let file = sample();
        let frames = frames(file.clone());
        let red = [255, 0, 0, 255];
        for _ in 0..2 {
            let all: Vec<Frame> = (0..3).map(|_| frames.recv_blocking().unwrap()).collect();
            assert!(all.iter().all(|frame| frame.shown_for == Duration::from_millis(50)));
            assert_eq!(rgba(&all[0].texture), [red, red].concat());
            assert_eq!(rgba(&all[1].texture), [red, [0, 255, 0, 255]].concat());
            assert_eq!(rgba(&all[2].texture), [red, [0; 4]].concat());
        }
        drop(frames);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn half_see_through_is_mixed() {
        let mut under = [0, 0, 0, 255];
        blend(&mut under, [255, 255, 255, 128]);
        assert_eq!(under, [128, 128, 128, 255]);
        let mut under = [9, 9, 9, 0];
        blend(&mut under, [200, 100, 50, 128]);
        assert_eq!(under, [200, 100, 50, 128]);
    }

    #[test]
    fn pictures_go_where_discord_has_them() {
        let rect = |place, picture| placed(place, 400.0, 800.0, picture).unwrap();
        // An effect: as wide as the card, from its top.
        let (at, _, _) = rect(Place::Top { x: 0.0, y: 10.0 }, (450.0, 900.0));
        assert_eq!((at.x(), at.y(), at.width(), at.height()), (0.0, 10.0, 400.0, 800.0));
        // An avatar's decoration: a fifth larger than it.
        let (at, _, _) = placed(Place::Around(1.2), 40.0, 40.0, (288.0, 288.0)).unwrap();
        assert_eq!((at.x(), at.width()), (-4.0, 48.0));
        // A frame of 1200 with 56 beside and 304 above, on a card of 400.
        let frame = |piece, at, only_tall| Place::Frame { piece, at, only_tall, beside: 56.0 / 1200.0, above: 304.0 / 1200.0, below: 0.0 };
        let (at, times, cut) = rect(frame(Piece::Staple, Anchor::Top, false), (1312.0, 1020.0));
        assert_eq!((at.x().round(), at.y().round(), at.width().round(), at.height().round()), (-19.0, -101.0, 437.0, 340.0));
        assert!((times, cut) == (1, false));
        assert_eq!(rect(frame(Piece::Border, Anchor::Middle, false), (1312.0, 1312.0)).1, 2);
        assert!(placed(frame(Piece::Rail, Anchor::Top, true), 400.0, 500.0, (1312.0, 100.0)).is_none());
    }
}
