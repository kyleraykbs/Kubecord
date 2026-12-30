//! What Nitro gives a person's looks: what is around their avatar, pictures
//! that move, and the colours, effect and frame of their profile. Each has
//! its switch in Settings → Nitro.
//!
//! What an effect or a frame is made of comes from Discord's shop, asked for
//! once when a profile with it opens, as the web client does.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::Decoration;
use libadwaita as adw;
use serde_json::Value;

use crate::moving::{Anchor, Layer, Piece, Place, Scene, Timing};
use crate::nitro_colors::{Rgb, rgba};
use crate::shell::AppState;

/// Discord draws a decoration this many times as large as the avatar.
const DECORATION: f32 = 1.2;
/// A product that could not be had is asked for again after this long.
const AGAIN: Duration = Duration::from_secs(600);

type Wanted = Box<dyn FnOnce(&Rc<AppState>, &Value)>;

/// A product of the shop: there, on its way, or not to be had at that time.
enum Product {
    Here(Rc<Value>),
    Coming(Vec<Wanted>),
    Missing(Instant),
}

thread_local! {
    static PRODUCTS: RefCell<HashMap<Snowflake, Product>> = RefCell::new(HashMap::new());
}

impl AppState {
    /// `avatar`, just made from `url`, with what is around it and what moves
    /// of it. It plays while the pointer is over what [`plays_over`] says,
    /// and while they talk; with `always`, as long as it is in view.
    pub(crate) fn wear(&self, avatar: &adw::Avatar, url: Option<&str>, around: Option<Decoration>, always: bool) -> gtk::Widget {
        let Some(scene) = self.worn(avatar.size(), url, around, always) else {
            return avatar.clone().upcast();
        };
        scene.lie_over(avatar);
        let worn = gtk::Overlay::new();
        worn.set_child(Some(avatar));
        worn.add_overlay(&scene);
        worn.set_clip_overlay(&scene, false);
        worn.set_halign(gtk::Align::Center);
        worn.set_valign(gtk::Align::Center);
        worn.upcast()
    }

    /// What lies over an avatar of `size`, if anything does.
    pub(crate) fn worn(&self, size: i32, url: Option<&str>, around: Option<Decoration>, always: bool) -> Option<Scene> {
        let prefs = self.capture.borrow();
        let pixels = (size * self.window.scale_factor()).max(16) as u32;
        let mut layers = Vec::new();
        if prefs.moving_avatars
            && let Some(moving) = url.and_then(|url| cdn::moving(url, pixels))
        {
            layers.push(Layer { moving: Some(moving), still: None, place: Place::Face, timing: None });
        }
        if prefs.avatar_decorations
            && let Some(around) = around
        {
            layers.push(Layer {
                moving: Some(cdn::shop_picture(around.sku_id, None, true)),
                still: Some(cdn::shop_picture(around.sku_id, None, false)),
                place: Place::Around(DECORATION),
                timing: None,
            });
        }
        (!layers.is_empty()).then(|| Scene::new(&self.images, layers, always))
    }

    /// What someone has around their avatar, for a row made just now.
    pub(crate) fn decoration_of(&self, guild: Option<Snowflake>, user: Snowflake) -> Option<Decoration> {
        self.with_session(|session| session.store.read(|state| state.decoration(guild, state.users.get(&user)?)))?
    }

    /// Hands the product with this number to `done`: at once when it is
    /// known, never when it cannot be had.
    fn shop_product(self: &Rc<Self>, sku: Snowflake, done: impl FnOnce(&Rc<Self>, &Value) + 'static) {
        let here = PRODUCTS.with_borrow(|products| match products.get(&sku) {
            Some(Product::Here(product)) => Some(product.clone()),
            _ => None,
        });
        if let Some(product) = here {
            return done(self, &product);
        }
        let ask = PRODUCTS.with_borrow_mut(|products| match products.get_mut(&sku) {
            Some(Product::Coming(waiting)) => {
                waiting.push(Box::new(done));
                false
            }
            Some(Product::Missing(since)) if since.elapsed() < AGAIN => false,
            _ => {
                products.insert(sku, Product::Coming(vec![Box::new(done)]));
                true
            }
        });
        let Some((_, http, _)) = self.active().filter(|_| ask) else { return };
        crate::video_setup::spawn_local(self, async move { http.shop_product(sku).await }, move |app, result| {
            let (product, waiting) = match result {
                Ok(product) => (Product::Here(Rc::new(product)), true),
                Err(error) => {
                    tracing::warn!(%error, %sku, "a product of the shop did not come");
                    (Product::Missing(Instant::now()), false)
                }
            };
            let here = if let Product::Here(product) = &product { Some(product.clone()) } else { None };
            let before = PRODUCTS.with_borrow_mut(|products| products.insert(sku, product));
            if let (Some(Product::Coming(all)), Some(here), true) = (before, here, waiting) {
                for one in all {
                    one(app, &here);
                }
            }
        });
    }

    /// The effect of a profile: its opening, and what goes on after it.
    pub(crate) fn profile_effect(self: &Rc<Self>, sku: Snowflake, done: impl FnOnce(Scene) + 'static) {
        self.shop_product(sku, move |app, product| {
            if let Some(layers) = effect_layers(product, crate::motion::still()) {
                done(Scene::new(&app.images, layers, true));
            }
        });
    }

    /// The frame of a profile: what goes behind the card, and what before it.
    pub(crate) fn profile_frame(self: &Rc<Self>, sku: Snowflake, done: impl FnOnce(Scene, Scene) + 'static) {
        self.shop_product(sku, move |app, product| {
            if let Some((behind, before)) = frame_layers(sku, product) {
                done(Scene::new(&app.images, behind, true), Scene::new(&app.images, before, true));
            }
        });
    }
}

/// What `worn` plays, while the pointer is over `area`.
pub(crate) fn plays_over(worn: &impl IsA<gtk::Widget>, area: &impl IsA<gtk::Widget>) {
    let Some(scene) = scene_in(worn.upcast_ref()) else { return };
    let motion = gtk::EventControllerMotion::new();
    let (over, away) = (scene.downgrade(), scene.downgrade());
    motion.connect_enter(move |_, _, _| {
        if let Some(scene) = over.upgrade() {
            scene.set_hovered(true);
        }
    });
    motion.connect_leave(move |_| {
        if let Some(scene) = away.upgrade() {
            scene.set_hovered(false);
        }
    });
    area.add_controller(motion);
}

/// Plays what the avatar in `widget` has for as long as its owner talks.
pub(crate) fn talks(widget: &gtk::Widget, on: bool) {
    if let Some(scene) = scene_in(widget) {
        scene.set_talking(on);
    }
}

pub(crate) fn scene_in(widget: &gtk::Widget) -> Option<Scene> {
    if let Some(scene) = widget.downcast_ref::<Scene>() {
        return Some(scene.clone());
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        if let Some(scene) = scene_in(&widget) {
            return Some(scene);
        }
        child = widget.next_sibling();
    }
    None
}

fn milliseconds(value: &Value) -> Option<Duration> {
    value.as_f64().filter(|time| time.is_finite() && *time >= 0.0).map(|time| Duration::from_secs_f64(time / 1000.0))
}

/// Discord waits this long after the profile opened.
const FIRST: Duration = Duration::from_millis(500);

/// The pictures of an effect, the lowest first. `still` has the one picture
/// for people who want no motion.
fn effect_layers(product: &Value, still: bool) -> Option<Vec<Layer>> {
    let item = product["items"].as_array()?.iter().find(|item| item["effects"].is_array())?;
    if still {
        let picture = item["reducedMotionSrc"].as_str()?.to_owned();
        return Some(vec![Layer { moving: None, still: Some(picture), place: Place::Top { x: 0.0, y: 0.0 }, timing: None }]);
    }
    let mut parts: Vec<&Value> = item["effects"].as_array()?.iter().collect();
    parts.sort_by_key(|part| part["zIndex"].as_i64().unwrap_or(0));
    // The same one of the choices for every part, as they belong together.
    let choices = parts.iter().filter_map(|part| part["randomizedSources"].as_array().map(Vec::len)).filter(|many| *many > 0).min();
    let choice = choices.map_or(0, |many| glib::random_int_range(0, many as i32) as usize);
    let layers: Vec<Layer> = parts
        .into_iter()
        .filter_map(|part| {
            let source = part["randomizedSources"][choice]["src"].as_str().or_else(|| part["src"].as_str())?;
            let at = |side: &str| part["position"][side].as_f64().unwrap_or(0.0) as f32;
            let lasts = milliseconds(&part["duration"]).unwrap_or_default();
            let again = part["loop"].as_bool().unwrap_or(false).then(|| milliseconds(&part["loopDelay"]).unwrap_or_default());
            Some(Layer {
                moving: Some(source.to_owned()),
                still: None,
                place: Place::Top { x: at("x"), y: at("y") },
                timing: Some(Timing { start: FIRST + milliseconds(&part["start"]).unwrap_or_default(), lasts, again }),
            })
        })
        .filter(|layer| layer.timing.is_some_and(|timing| !timing.lasts.is_zero() || timing.again == Some(Duration::ZERO)))
        .collect();
    (!layers.is_empty()).then_some(layers)
}

/// The pictures of a frame: those behind the card, and those before it.
fn frame_layers(sku: Snowflake, product: &Value) -> Option<(Vec<Layer>, Vec<Layer>)> {
    let item = product["items"].as_array()?.iter().find(|item| item["layers"].is_array())?;
    let number = |names: [&str; 2], usual: f64| names.iter().find_map(|name| item[*name].as_f64()).unwrap_or(usual) as f32;
    let width = number(["inner_width", "innerWidth"], 1200.0).max(1.0);
    let beside = number(["overflow_horizontal", "overflowHorizontal"], 56.0) / width;
    let above = number(["overflow_top", "overflowTop"], 304.0) / width;
    let below = number(["overflow_bottom", "overflowBottom"], 212.0) / width;
    let (mut behind, mut before) = (Vec::new(), Vec::new());
    for part in item["layers"].as_array()? {
        let (Some(id), Some(kind)) = (part["id"].as_str(), part["type"].as_str()) else { continue };
        let piece = match kind {
            "staple" => Piece::Staple,
            "rail" => Piece::Rail,
            "border" => Piece::Border,
            _ => continue,
        };
        let at = match part["anchor"].as_str() {
            Some("top") => Anchor::Top,
            Some("bottom") => Anchor::Bottom,
            _ => Anchor::Middle,
        };
        // The card ends with the window, so there is no room below it.
        if piece == Piece::Staple && at == Anchor::Bottom {
            continue;
        }
        let only_tall = part["responsive"].as_bool().unwrap_or(false);
        let layer = Layer {
            moving: None,
            still: Some(cdn::shop_picture(sku, Some(id), false)),
            place: Place::Frame { piece, at, only_tall, beside, above, below },
            timing: None,
        };
        if part["order"].as_str() == Some("back") { behind.push(layer) } else { before.push(layer) }
    }
    (!behind.is_empty() || !before.is_empty()).then_some((behind, before))
}

/// Styles for `widget` alone (what is in it inherits its colour and its
/// variables), to be loaded into what this returns.
#[allow(deprecated)]
pub(crate) fn own_styles(widget: &impl IsA<gtk::Widget>) -> gtk::CssProvider {
    let provider = gtk::CssProvider::new();
    widget.style_context().add_provider(&provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5);
    provider
}

// -- what a profile lies on ----------------------------------------------------

/// How far down the picture behind a profile reaches, and how much of it
/// shows at its top.
const FADED: f32 = 280.0;
const SHOWN: f32 = 0.3;

glib::wrapper! {
    /// Two colours that go over into each other, and a faded picture on them.
    pub struct Backdrop(ObjectSubclass<imp::Backdrop>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The colours, how far down the first stays, and where the second is
/// reached (the end, for none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shade {
    pub colors: [Rgb; 2],
    pub from: f32,
    pub to: Option<f32>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Backdrop {
        pub(super) shade: Cell<Option<Shade>>,
        pub(super) picture: RefCell<Option<gdk::Texture>>,
        pub(super) corners: Cell<f32>,
        /// Which picture is wanted, by its address.
        pub(super) wanted: RefCell<Option<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Backdrop {
        const NAME: &'static str = "KcBackdrop";
        type Type = super::Backdrop;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Backdrop {}

    impl WidgetImpl for Backdrop {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let (width, height) = (self.obj().width() as f32, self.obj().height() as f32);
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            let all = graphene::Rect::new(0.0, 0.0, width, height);
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(all, self.corners.get()));
            if let Some(Shade { colors, from, to }) = self.shade.get() {
                let to = to.unwrap_or(height).max(from + 1.0);
                let stops = [gsk::ColorStop::new(0.0, rgba(colors[0])), gsk::ColorStop::new(1.0, rgba(colors[1]))];
                let point = graphene::Point::new;
                snapshot.append_linear_gradient(&all, &point(0.0, from), &point(0.0, to), &stops);
            }
            if let Some(picture) = &*self.picture.borrow() {
                let place = graphene::Rect::new(0.0, 0.0, width, FADED);
                snapshot.append_scaled_texture(picture, gsk::ScalingFilter::Linear, &place);
            }
            snapshot.pop();
        }
    }
}

impl Backdrop {
    pub(crate) fn new(corners: f32) -> Self {
        let backdrop: Self = glib::Object::new();
        backdrop.imp().corners.set(corners);
        backdrop.set_can_target(false);
        backdrop
    }

    /// Whether a picture is drawn, for tests.
    pub(crate) fn has_picture(&self) -> bool {
        self.imp().picture.borrow().is_some()
    }

    pub(crate) fn set_shade(&self, shade: Option<Shade>) {
        if self.imp().shade.replace(shade) != shade {
            self.queue_draw();
        }
    }

    /// Fades the picture at `url` into the top. It is prepared once, on
    /// another thread, and drawn as it is after that.
    pub(crate) fn set_picture(&self, images: &crate::images::ImageCache, url: Option<&str>) {
        let imp = self.imp();
        if imp.wanted.borrow().as_deref() == url {
            return;
        }
        imp.wanted.replace(url.map(str::to_owned));
        if imp.picture.take().is_some() {
            self.queue_draw();
        }
        let Some(url) = url else { return };
        let (weak, own) = (self.downgrade(), url.to_owned());
        images.load(url, move |texture| {
            let texture = texture.clone();
            glib::spawn_future_local(async move {
                let Some(width) = weak.upgrade().map(|backdrop| backdrop.width().max(640)) else { return };
                let Ok(Some(picture)) = gtk::gio::spawn_blocking(move || faded(&texture, width as f32)).await else { return };
                let Some(backdrop) = weak.upgrade() else { return };
                if backdrop.imp().wanted.borrow().as_deref() == Some(&own) {
                    backdrop.imp().picture.replace(Some(picture));
                    backdrop.queue_draw();
                }
            });
        });
    }
}

/// `texture` as Discord has it behind a profile `width` wide: half its
/// colour, more and more blurred and see-through towards [`FADED`].
fn faded(texture: &gdk::Texture, width: f32) -> Option<gdk::Texture> {
    const ACROSS: usize = 640;
    let scale = width / ACROSS as f32;
    let down = (FADED / scale) as usize;
    let (own_width, own_height) = (texture.width() as usize, texture.height() as usize);
    let mut download = gdk::TextureDownloader::new(texture);
    download.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = download.download_bytes();
    let step = own_width as f32 / ACROSS as f32;
    let mut sharp = vec![[0.0f32; 3]; ACROSS * down];
    for y in 0..down {
        let from_y = ((y as f32 + 0.5) * step) as usize;
        if from_y >= own_height {
            break;
        }
        for x in 0..ACROSS {
            let from_x = (((x as f32 + 0.5) * step) as usize).min(own_width - 1);
            let at = from_y * stride + from_x * 4;
            let part = bytes.get(at..at + 3)?;
            sharp[y * ACROSS + x] = [f32::from(part[0]), f32::from(part[1]), f32::from(part[2])];
        }
    }
    // Three times a plain mean is close to the blur of a style sheet.
    let around = ((15.0 / scale) as usize).max(1);
    let mut soft = sharp.clone();
    for _ in 0..3 {
        soft = mean(&soft, ACROSS, down, around, false);
        soft = mean(&soft, ACROSS, down, around, true);
    }
    let mut pixels = Vec::with_capacity(ACROSS * down * 4);
    for y in 0..down {
        let along = y as f32 / down as f32;
        let end = if ((y as f32 + 0.5) * step) as usize >= own_height { 0.0 } else { 1.0 };
        let (blurred, shown) = (0.5 + 0.5 * along, SHOWN * (1.0 - along) * end);
        for x in 0..ACROSS {
            let (one, other) = (sharp[y * ACROSS + x], soft[y * ACROSS + x]);
            let color: [f32; 3] = std::array::from_fn(|n| one[n] * (1.0 - blurred) + other[n] * blurred);
            let grey = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
            pixels.extend(color.map(|part| ((part + grey) / 2.0) as u8));
            pixels.push((shown * 255.0) as u8);
        }
    }
    let bytes = glib::Bytes::from_owned(pixels);
    Some(gdk::MemoryTexture::new(ACROSS as i32, down as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, ACROSS * 4).upcast())
}

/// Every pixel as the mean of those up to `around` from it, along one side.
fn mean(from: &[[f32; 3]], width: usize, height: usize, around: usize, downwards: bool) -> Vec<[f32; 3]> {
    let (lines, length) = if downwards { (width, height) } else { (height, width) };
    let at = |line: usize, n: usize| if downwards { n * width + line } else { line * width + n };
    let mut to = vec![[0.0; 3]; from.len()];
    for line in 0..lines {
        let end = |n: isize| from[at(line, n.clamp(0, length as isize - 1) as usize)];
        let around = around as isize;
        let mut sum = [0.0f32; 3];
        for n in -around..=around {
            let one = end(n);
            sum = std::array::from_fn(|part| sum[part] + one[part]);
        }
        for n in 0..length {
            to[at(line, n)] = sum.map(|part| part / (2 * around + 1) as f32);
            let (gone, new) = (end(n as isize - around), end(n as isize + around + 1));
            sum = std::array::from_fn(|part| sum[part] - gone[part] + new[part]);
        }
    }
    to
}

/// For demos: this product is known, without asking anyone.
pub(crate) fn know(sku: Snowflake, product: Value) {
    PRODUCTS.with_borrow_mut(|products| products.insert(sku, Product::Here(Rc::new(product))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_effect_opens_once_and_then_goes_on() {
        let product = json!({"items": [{"type": 1, "reducedMotionSrc": "still", "effects": [
            {"src": "idle", "loop": true, "loopDelay": 0, "duration": 4000, "start": 3000, "position": {"x": 0, "y": 0}, "zIndex": 101},
            {"src": "intro", "loop": false, "loopDelay": 0, "duration": 3000, "start": 0, "position": {"x": 0, "y": -5}, "zIndex": 100},
            {"src": "never", "loop": false, "duration": 0, "start": 0},
        ]}]});
        let layers = effect_layers(&product, false).unwrap();
        let names: Vec<_> = layers.iter().filter_map(|layer| layer.moving.as_deref()).collect();
        assert_eq!(names, ["intro", "idle"]);
        assert_eq!(layers[0].place, Place::Top { x: 0.0, y: -5.0 });
        let time = Duration::from_millis;
        assert_eq!(layers[0].timing, Some(Timing { start: time(500), lasts: time(3000), again: None }));
        assert_eq!(layers[1].timing, Some(Timing { start: time(3500), lasts: time(4000), again: Some(Duration::ZERO) }));
        let still = effect_layers(&product, true).unwrap();
        assert!(still.len() == 1 && still[0].moving.is_none());
        assert_eq!(effect_layers(&json!({"items": []}), false), None);
    }

    #[test]
    fn a_frame_has_a_part_behind_the_card_and_one_before_it() {
        let product = json!({"items": [{"type": 3, "inner_width": 1200, "overflow_top": 300, "overflow_horizontal": 60, "layers": [
            {"id": "1", "type": "staple", "order": "front", "anchor": "top", "responsive": false},
            {"id": "2", "type": "staple", "order": "front", "anchor": "bottom", "responsive": false},
            {"id": "3", "type": "border", "order": "back", "anchor": "center"},
            {"id": "4", "type": "something new", "order": "back"},
        ]}]});
        let (behind, before) = frame_layers(Snowflake::new(9), &product).unwrap();
        assert_eq!((behind.len(), before.len()), (1, 1));
        assert_eq!(before[0].still.as_deref(), Some("https://cdn.discordapp.com/media/v1/collectibles-shop/9/1/static"));
        let Place::Frame { above, beside, .. } = before[0].place else { panic!() };
        assert_eq!((above, beside), (0.25, 0.05));
    }

    #[test]
    fn the_picture_behind_fades_out() {
        let white = glib::Bytes::from_owned(vec![255u8; 100 * 60 * 4]);
        let texture = gdk::MemoryTexture::new(100, 60, gdk::MemoryFormat::R8g8b8a8, &white, 400).upcast();
        let made = faded(&texture, 640.0).unwrap();
        assert_eq!((made.width(), made.height()), (640, 280));
        let mut download = gdk::TextureDownloader::new(&made);
        download.set_format(gdk::MemoryFormat::R8g8b8a8);
        let bytes = download.download_bytes().0;
        let alpha = |y: usize| bytes[(y * 640 + 320) * 4 + 3];
        assert_eq!((alpha(0), alpha(279)), (76, 0));
        assert!(alpha(140) < 40 && bytes[320 * 4] > 250);
    }
}
