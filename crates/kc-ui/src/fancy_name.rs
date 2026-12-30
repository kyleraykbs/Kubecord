//! A name with one of Nitro's effects, moving as it does on Discord. For the
//! profile, where it is large; lists and the chat draw their names as
//! letters of several colours (`name_extras.rs`), which costs nothing.

use std::cell::{Cell, RefCell};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk, pango};
use kc_state::NameStyle;

use crate::nitro_colors::{Rgb, from_hsl, rgb, rgba, to_hsl};

glib::wrapper! {
    pub struct FancyName(ObjectSubclass<imp::FancyName>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// A letter on its own, and where it stands.
struct Letter {
    layout: pango::Layout,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FancyName {
        /// The name, and the markup around it that gives it its font.
        pub(super) name: RefCell<String>,
        pub(super) font: RefCell<Option<(String, String)>>,
        pub(super) effect: Cell<u32>,
        pub(super) colors: RefCell<Vec<Rgb>>,
        pub(super) layout: RefCell<Option<pango::Layout>>,
        pub(super) letters: RefCell<Vec<Letter>>,
        /// Which fonts there were when it was given its room.
        pub(super) fonts: Cell<u32>,
        pub(super) began: Cell<Option<i64>>,
        /// What is drawn now, to draw only what changed.
        pub(super) pose: Cell<Pose>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FancyName {
        const NAME: &'static str = "KcFancyName";
        type Type = super::FancyName;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for FancyName {}

    impl WidgetImpl for FancyName {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, other: i32) -> (i32, i32, i32, i32) {
            let layout = self.obj().make_layout();
            if orientation == gtk::Orientation::Horizontal {
                // Rounded up, and a pixel for the space after the last letter,
                // which Pango counts only when it looks whether a line fits:
                // else the name goes onto a second line nobody left room for.
                let width = (layout.size().0 + pango::SCALE - 1) / pango::SCALE + 1;
                return (0, width, -1, -1);
            }
            if other > 0 {
                layout.set_width(other * pango::SCALE);
            }
            let height = layout.pixel_size().1;
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            let layout = self.obj().make_layout();
            layout.set_width(width * pango::SCALE);
            self.fonts.set(self.obj().pango_context().serial());
            self.layout.replace(Some(layout));
            self.letters.borrow_mut().clear();
        }

        fn map(&self) {
            self.parent_map();
            self.began.set(None);
            self.obj().add_tick_callback(|name, clock| {
                if !name.is_mapped() || crate::motion::still() {
                    return glib::ControlFlow::Break;
                }
                let imp = name.imp();
                let now = clock.frame_time();
                let began = imp.began.get().unwrap_or(now);
                imp.began.set(Some(began));
                let pose = Pose::at(imp.effect.get(), (now - began) as f32 / 1_000_000.0);
                if imp.pose.replace(pose) != pose {
                    name.queue_draw();
                }
                if matches!(imp.effect.get(), NameStyle::NEON | NameStyle::TOON | NameStyle::POP | NameStyle::PRISM | NameStyle::GUMMY) {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.letters.borrow_mut().clear();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            // Other fonts since it was given its room: it may need more.
            if self.fonts.get() != self.obj().pango_context().serial() {
                let weak = self.obj().downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(name) = weak.upgrade() {
                        name.queue_resize();
                    }
                });
            }
            self.obj().draw(snapshot);
        }
    }
}

/// How far along the parts of an effect are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pose {
    time: f32,
    /// How far the colours have moved, from 0 to 1.
    slid: f32,
    /// The name and what lies under it, moved down, in its own height.
    down: [f32; 2],
    dimmed: bool,
}

/// The value at `at` between points that each ease into the next.
fn between(points: &[(f32, f32)], at: f32) -> f32 {
    for two in points.windows(2) {
        let ((from, one), (to, other)) = (two[0], two[1]);
        if at <= to {
            let along = ((at - from) / (to - from).max(f32::EPSILON)).clamp(0.0, 1.0);
            return one + (other - one) * along * along * (3.0 - 2.0 * along);
        }
    }
    points.last().map_or(0.0, |(_, last)| *last)
}

impl Pose {
    fn at(effect: u32, time: f32) -> Self {
        // Every effect takes four seconds and rests in the second half.
        let along = (time / 4.0).fract();
        match effect {
            NameStyle::PRISM => Self { slid: (time / 2.0).fract(), ..Self::default() },
            NameStyle::TOON => Self { slid: between(&[(0.05, 0.0), (0.55, 1.0)], along), ..Self::default() },
            NameStyle::POP => Self {
                slid: between(&[(0.0, 0.0), (0.5, 1.0)], along),
                down: [
                    between(&[(0.0, 0.0), (0.18, -0.05), (0.35, 0.08), (0.5, 0.0)], along),
                    between(&[(0.0, 0.08), (0.18, 0.13), (0.35, 0.0), (0.5, 0.08)], along),
                ],
                ..Self::default()
            },
            NameStyle::NEON => Self { dimmed: [0.16, 0.22, 0.28].iter().any(|at| (along - at).abs() < 0.01), ..Self::default() },
            // All letters have settled a while before the four seconds are up.
            NameStyle::GUMMY => Self { time: if along < 0.8 { along } else { 0.0 }, ..Self::default() },
            _ => Self::default(),
        }
    }
}

/// How wide and high a letter of a gummy name is, `along` its four seconds.
fn squished(along: f32) -> (f32, f32) {
    let points = |values: [f32; 6]| {
        let times = [0.0, 0.07, 0.14, 0.21, 0.28, 0.35];
        between(&std::array::from_fn::<_, 6, _>(|n| (times[n], values[n])), along)
    };
    (points([1.0, 1.28, 0.82, 1.1, 0.96, 1.0]), points([1.0, 0.72, 1.18, 0.9, 1.04, 1.0]))
}

/// The shades of a colour that an effect uses.
struct Shades {
    main: Rgb,
    light: [Rgb; 2],
    darkest: Rgb,
    toon: Rgb,
    neon: Rgb,
    flicker: Rgb,
}

impl Shades {
    fn of(main: Rgb) -> Self {
        let [hue, full, light] = to_hsl(main);
        let with = |full: f32, light: f32| from_hsl([hue, full.min(1.0), light.min(1.0)]);
        Self {
            main,
            light: [with(full, light * 1.2), with(full, light * 1.6)],
            darkest: with(full, light * 0.2),
            toon: with(full, (light * 0.4).max(0.12)),
            neon: with(full * 1.2, (light + 0.1).min(0.6)),
            flicker: with(full * (full * 1.1 + 0.1), 0.85),
        }
    }
}

const WHITE: Rgb = [1.0; 3];

fn stops(colors: impl IntoIterator<Item = (f32, Rgb)>) -> Vec<gsk::ColorStop> {
    colors.into_iter().map(|(at, color)| gsk::ColorStop::new(at, rgba(color))).collect()
}

impl FancyName {
    /// `name` in the way of `style`; `font` is what comes before and after
    /// it in markup.
    pub(crate) fn new(name: &str, style: &NameStyle, font: (String, String), dark: bool) -> Self {
        let this: Self = glib::Object::new();
        this.set_halign(gtk::Align::Start);
        this.set_can_target(true);
        let imp = this.imp();
        imp.name.replace(name.to_owned());
        imp.font.replace(Some(font));
        imp.effect.set(style.effect_id);
        let least = if matches!(style.effect_id, NameStyle::GRADIENT | NameStyle::GLOW | NameStyle::PRISM) { 2.5 } else { 3.0 };
        imp.colors.replace(style.colors.iter().map(|color| rgb(crate::nitro_colors::readable(*color, dark, least))).collect());
        imp.pose.set(Pose::at(style.effect_id, 0.0));
        this.update_property(&[gtk::accessible::Property::Label(name)]);
        this
    }

    fn layout_of(&self, text: &str) -> pango::Layout {
        let layout = self.create_pango_layout(None);
        let text = glib::markup_escape_text(text);
        match &*self.imp().font.borrow() {
            Some((before, after)) => layout.set_markup(&format!("{before}{text}{after}")),
            None => layout.set_markup(&text),
        }
        layout
    }

    fn make_layout(&self) -> pango::Layout {
        let layout = self.layout_of(&self.imp().name.borrow());
        layout.set_wrap(pango::WrapMode::WordChar);
        layout
    }

    /// The size of its letters, in pixels.
    fn letter_size(&self) -> f32 {
        let font = self.pango_context().font_description().unwrap_or_default();
        let size = font.size() as f32 / pango::SCALE as f32;
        if font.is_size_absolute() { size } else { size * 96.0 / 72.0 }
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let imp = self.imp();
        let layout = imp.layout.borrow();
        let (Some(layout), colors) = (layout.as_ref(), imp.colors.borrow()) else { return };
        let Some(first) = colors.first().copied() else {
            snapshot.append_layout(layout, &self.color());
            return;
        };
        let (width, height) = layout.pixel_size();
        let (width, height) = (width.max(1) as f32, height.max(1) as f32);
        let (size, pose) = (self.letter_size(), imp.pose.get());
        let place = graphene::Rect::new(0.0, 0.0, width, height);
        let point = graphene::Point::new;
        // Colours that show only where the letters are.
        let letters_of = |fill: &dyn Fn()| {
            snapshot.push_mask(gsk::MaskMode::Alpha);
            snapshot.append_layout(layout, &gdk::RGBA::WHITE);
            snapshot.pop();
            fill();
            snapshot.pop();
        };
        let outline = |color: Rgb, thick: f32| {
            let path = gsk::PathBuilder::new();
            path.add_layout(layout);
            let stroke = gsk::Stroke::new(thick);
            stroke.set_line_join(gsk::LineJoin::Round);
            snapshot.append_stroke(&path.to_path(), &stroke, &rgba(color));
        };
        let moved = |down: f32, draw: &dyn Fn()| {
            snapshot.save();
            snapshot.translate(&point(0.0, down));
            draw();
            snapshot.restore();
        };
        let shades = Shades::of(first);
        match imp.effect.get() {
            NameStyle::GRADIENT | NameStyle::GLOW => {
                let last = (colors.len() - 1).max(1) as f32;
                let colors = stops(colors.iter().enumerate().map(|(n, color)| (0.1 + 0.8 * n as f32 / last, *color)));
                // From corner to corner, across the other two.
                let (across, down) = (height, width);
                let length = across.hypot(down);
                let half = width * height / length;
                let (x, y) = (across / length * half, down / length * half);
                let (middle, centre) = (width / 2.0, height / 2.0);
                letters_of(&|| {
                    snapshot.append_linear_gradient(&place, &point(middle - x, centre - y), &point(middle + x, centre + y), &colors);
                });
            }
            NameStyle::PRISM => {
                let count = colors.len() as f32;
                let round = colors.iter().chain(colors.first()).enumerate().map(|(n, color)| (n as f32 / count, *color));
                let colors = stops(round);
                let digit = self.layout_of("0").pixel_size().0 as f32;
                let cycle = (imp.name.borrow().chars().count() as f32 * digit).max(38.0);
                let start = -pose.slid * cycle;
                letters_of(&|| {
                    snapshot.append_repeating_linear_gradient(&place, &point(start, 0.0), &point(start + cycle, 0.0), &colors);
                });
            }
            NameStyle::NEON => {
                snapshot.push_blur(f64::from(4.0 + 0.12 * size));
                snapshot.append_layout(layout, &rgba(shades.main));
                snapshot.pop();
                outline(shades.neon, 1.0 + 0.04 * size);
                snapshot.append_layout(layout, &rgba(if pose.dimmed { shades.flicker } else { WHITE }));
            }
            NameStyle::TOON => {
                outline(shades.toon, 1.6 + 0.04 * size);
                let [light, lighter] = shades.light;
                let main = shades.main;
                let colors = stops([
                    (0.0, WHITE),
                    (0.08, lighter),
                    (0.15, light),
                    (0.25, main),
                    (0.45, lighter),
                    (0.55, main),
                    (0.75, WHITE),
                    (0.83, lighter),
                    (0.9, light),
                    (1.0, main),
                ]);
                let top = -pose.slid * 3.0 * height;
                letters_of(&|| {
                    snapshot.append_linear_gradient(&place, &point(0.0, top), &point(0.0, top + 4.0 * height), &colors);
                });
            }
            NameStyle::POP => {
                let (light, main) = (shades.light[0], shades.main);
                let colors = stops([(0.0, light), (0.06, light), (0.2, main), (0.5, main), (0.56, light), (0.7, main), (1.0, main)]);
                let (left, top) = (-(1.0 - pose.slid) * width, -pose.slid * height);
                moved(pose.down[1] * size, &|| {
                    letters_of(&|| {
                        snapshot.append_linear_gradient(&place, &point(left + 2.0 * width, top), &point(left, top + 2.0 * height), &colors);
                    });
                });
                moved(pose.down[0] * size, &|| {
                    outline(shades.darkest, 1.2 + 0.04 * size);
                    snapshot.append_layout(layout, &rgba(WHITE));
                });
            }
            NameStyle::GUMMY => {
                if imp.letters.borrow().is_empty() {
                    let name = imp.name.borrow();
                    let made = name.char_indices().filter(|(_, letter)| !letter.is_whitespace()).map(|(at, letter)| {
                        let own = self.layout_of(&letter.to_string());
                        let place = layout.index_to_pos(at as i32);
                        let (width, height) = own.pixel_size();
                        let unit = pango::SCALE as f32;
                        Letter { layout: own, x: place.x() as f32 / unit, y: place.y() as f32 / unit, width: width as f32, height: height as f32 }
                    });
                    let made: Vec<Letter> = made.collect();
                    imp.letters.replace(made);
                }
                for (n, letter) in imp.letters.borrow().iter().enumerate() {
                    // Each a twentieth of a second after the one before.
                    let (wide, high) = squished((pose.time - n as f32 * 0.0125).max(0.0));
                    let (x, y) = (letter.x + letter.width / 2.0, letter.y + letter.height / 2.0);
                    snapshot.save();
                    snapshot.translate(&point(x, y));
                    snapshot.scale(wide, high);
                    snapshot.translate(&point(-letter.width / 2.0, -letter.height / 2.0));
                    snapshot.append_layout(&letter.layout, &rgba(colors[n % colors.len()]));
                    snapshot.restore();
                }
            }
            _ => snapshot.append_layout(layout, &rgba(first)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name with all the room it asks for stays on one line, whatever its
    /// letters are and however much space its font has between them.
    #[gtk::test]
    fn a_name_with_its_room_is_on_one_line() {
        if !gtk::is_initialized() {
            return;
        }
        let style = NameStyle { font_id: 3, effect_id: NameStyle::GRADIENT, colors: vec![0x5bcefa, 0xb080ff] };
        for spacing in [0, 117, 235, 353, 471] {
            for n in 0..121 {
                let around = (format!("<span letter_spacing=\"{spacing}\">"), "</span>".to_owned());
                let name = FancyName::new(&if n == 120 { "★ | rodeo".to_owned() } else { format!("★ | na{}", "i1w".repeat(n % 7) + &n.to_string()) }, &style, around, true);
                let width = name.measure(gtk::Orientation::Horizontal, -1).1;
                let (_, wide, ..) = name.measure(gtk::Orientation::Vertical, 2000);
                let (_, given, ..) = name.measure(gtk::Orientation::Vertical, width);
                assert_eq!(given, wide, "{} with {spacing}", name.imp().name.borrow());
            }
        }
    }

    #[test]
    fn effects_start_and_end_at_rest() {
        assert_eq!(squished(0.0), (1.0, 1.0));
        assert_eq!(squished(0.9), (1.0, 1.0));
        assert!(squished(0.07).0 > 1.2);
        for effect in [NameStyle::NEON, NameStyle::TOON, NameStyle::POP, NameStyle::GUMMY] {
            assert_eq!(Pose::at(effect, 0.0).down[0], 0.0);
            assert_eq!(Pose::at(effect, 3.3), Pose::at(effect, 3.8), "{effect}");
        }
        assert_eq!(Pose::at(NameStyle::PRISM, 1.0).slid, 0.5);
        assert!(Pose::at(NameStyle::NEON, 4.0 * 0.16).dimmed);
    }
}
