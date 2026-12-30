//! Draws a sample of everything the interface is made of as the program
//! starts, one after another, so that the graphics driver compiles its
//! shaders then and not when a channel, the inbox or Settings first opens:
//! each of those stood still for a tenth of a second or more.
//!
//! GTK compiles a shader at its first use, for each kind of thing (a box, a
//! rounded one, a shadow, text...), each clip around it, and once more for
//! drawing aside before the window. Drivers keep what they compiled, so this
//! is over in a moment but after the first start and after an update of the
//! driver. Only where it is slow a bar says what goes on.
//!
//! The samples are nearly transparent: what cannot be seen at all GTK does
//! not draw.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

/// Clips around a sample: none, a rectangle, a rounded one, two at once.
const CLIPS: usize = 4;
/// Straight to the window, and aside first (as what fades is).
const WAYS: usize = 2;
const KINDS: usize = 17;
const SAMPLES: usize = KINDS * CLIPS * WAYS;
/// A frame longer than this compiled something.
const SLOW: Duration = Duration::from_millis(9);
/// Samples a frame while nothing is slow.
const MOST_AT_ONCE: usize = 6;
/// Slow frames before the bar shows: one may be anything.
const SHOW_AFTER: u32 = 2;
/// The bar stays at least this long.
const SHOWN_LEAST: Duration = Duration::from_millis(900);

const SIDE: f32 = 12.0;
/// Clear of the window's round corners: near one, everything is drawn with
/// the shaders for a rounded clip, and the plain ones are not compiled.
const FROM_CORNER: i32 = 32;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ShaderSamples {
        /// The samples drawn now: the first, and how many.
        pub(super) now: Cell<(usize, usize)>,
        pub(super) texture: RefCell<Option<gdk::Texture>>,
        pub(super) faded: RefCell<Option<gdk::Texture>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ShaderSamples {
        const NAME: &'static str = "KcShaderSamples";
        type Type = super::ShaderSamples;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for ShaderSamples {}

    impl WidgetImpl for ShaderSamples {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (SIDE as i32, SIDE as i32, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let (first, count) = self.now.get();
            for sample in first..(first + count).min(SAMPLES) {
                self.sample(snapshot, sample);
            }
        }
    }

    impl ShaderSamples {
        fn sample(&self, snapshot: &gtk::Snapshot, sample: usize) {
            let (kind, clip, aside) = (sample / (CLIPS * WAYS), sample / WAYS % CLIPS, sample % WAYS == 1);
            let all = graphene::Rect::new(0.0, 0.0, SIDE, SIDE);
            let inner = graphene::Rect::new(1.5, 1.5, SIDE - 3.0, SIDE - 3.0);
            if aside {
                snapshot.push_opacity(0.5);
                // Two things, one over the other: else each is faded by itself,
                // without going aside.
                snapshot.append_color(&faint(), &all);
            }
            let clips = match clip {
                1 => {
                    snapshot.push_clip(&inner);
                    1
                }
                2 => {
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(inner, 4.0));
                    1
                }
                3 => {
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(all, 4.0));
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(graphene::Rect::new(3.0, 2.0, 7.0, 12.0), 3.0));
                    2
                }
                _ => 0,
            };
            self.thing(snapshot, kind, &all);
            for _ in 0..clips {
                snapshot.pop();
            }
            if aside {
                snapshot.pop();
            }
        }

        fn thing(&self, snapshot: &gtk::Snapshot, kind: usize, all: &graphene::Rect) {
            let rounded = gsk::RoundedRect::from_rect(*all, 5.0);
            let texture = self.texture.borrow();
            let Some(texture) = texture.as_ref() else { return };
            let picture = |snapshot: &gtk::Snapshot, by: gsk::ScalingFilter| {
                snapshot.push_opacity(0.02);
                snapshot.append_scaled_texture(texture, by, all);
                snapshot.pop();
            };
            match kind {
                0 => snapshot.append_color(&faint(), all),
                1 => {
                    snapshot.push_rounded_clip(&rounded);
                    snapshot.append_color(&faint(), all);
                    snapshot.pop();
                }
                2 => snapshot.append_border(&rounded, &[1.0; 4], &[faint(); 4]),
                3 => snapshot.append_outset_shadow(&rounded, &faint(), 0.0, 1.0, 1.0, 4.0),
                4 => snapshot.append_inset_shadow(&rounded, &faint(), 0.0, 1.0, 1.0, 2.0),
                5 => snapshot.append_linear_gradient(
                    all,
                    &graphene::Point::new(0.0, 0.0),
                    &graphene::Point::new(SIDE, SIDE),
                    &[gsk::ColorStop::new(0.0, faint()), gsk::ColorStop::new(1.0, fainter())],
                ),
                6 => {
                    let layout = self.obj().create_pango_layout(Some("a"));
                    snapshot.append_layout(&layout, &faint());
                }
                7 => picture(snapshot, gsk::ScalingFilter::Linear),
                8 => picture(snapshot, gsk::ScalingFilter::Trilinear),
                9 => {
                    snapshot.push_cross_fade(0.5);
                    picture(snapshot, gsk::ScalingFilter::Linear);
                    snapshot.pop();
                    snapshot.append_color(&faint(), all);
                    snapshot.pop();
                }
                10 => {
                    snapshot.push_mask(gsk::MaskMode::Alpha);
                    picture(snapshot, gsk::ScalingFilter::Linear);
                    snapshot.pop();
                    snapshot.append_color(&faint(), all);
                    snapshot.pop();
                }
                11 => {
                    snapshot.push_blur(3.0);
                    picture(snapshot, gsk::ScalingFilter::Linear);
                    snapshot.pop();
                }
                // What profiles with Nitro are made of besides.
                12 | 13 => {
                    let stops = [gsk::ColorStop::new(0.0, faint()), gsk::ColorStop::new(0.5, fainter()), gsk::ColorStop::new(1.0, faint())];
                    let (from, to) = (graphene::Point::new(0.0, 0.0), graphene::Point::new(SIDE / 2.0, 0.0));
                    snapshot.push_mask(gsk::MaskMode::Alpha);
                    let layout = self.obj().create_pango_layout(Some("a"));
                    snapshot.append_layout(&layout, &gdk::RGBA::WHITE);
                    snapshot.pop();
                    if kind == 12 {
                        snapshot.append_linear_gradient(all, &from, &to, &stops);
                    } else {
                        snapshot.append_repeating_linear_gradient(all, &from, &to, &stops);
                    }
                    snapshot.pop();
                }
                14 => {
                    let path = gsk::PathBuilder::new();
                    path.add_layout(&self.obj().create_pango_layout(Some("a")));
                    snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(1.5), &faint());
                }
                15 => {
                    snapshot.push_blur(3.0);
                    let layout = self.obj().create_pango_layout(Some("a"));
                    snapshot.append_layout(&layout, &faint());
                    snapshot.pop();
                }
                // A picture as it is: not faded, but hardly there itself.
                _ => {
                    if let Some(faded) = &*self.faded.borrow() {
                        snapshot.append_scaled_texture(faded, gsk::ScalingFilter::Trilinear, all);
                    }
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct ShaderSamples(ObjectSubclass<imp::ShaderSamples>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn faint() -> gdk::RGBA {
    gdk::RGBA::new(0.5, 0.5, 0.5, 0.012)
}

fn fainter() -> gdk::RGBA {
    gdk::RGBA::new(0.4, 0.4, 0.5, 0.008)
}

/// A small picture with some see-through in it.
fn texture(alpha: impl Fn(usize) -> u8) -> gdk::Texture {
    const PIXELS: usize = 32;
    let bytes: Vec<u8> = (0..PIXELS * PIXELS).flat_map(|at| [128, 128, 128, alpha(at)]).collect();
    gdk::MemoryTexture::new(
        PIXELS as i32,
        PIXELS as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(bytes),
        PIXELS * 4,
    )
    .upcast()
}

/// Goes through the samples over `page`, a few each frame, from the window's
/// first frame on.
pub(crate) fn begin(page: &gtk::Overlay) {
    let samples: ShaderSamples = glib::Object::new();
    samples.imp().texture.replace(Some(texture(|at| (at % 200) as u8 + 50)));
    samples.imp().faded.replace(Some(texture(|at| (at % 3) as u8 + 1)));
    samples.set_halign(gtk::Align::Start);
    samples.set_valign(gtk::Align::End);
    samples.set_margin_start(FROM_CORNER);
    samples.set_margin_bottom(FROM_CORNER);
    samples.set_can_target(false);
    page.add_overlay(&samples);

    let progress = gtk::ProgressBar::new();
    progress.set_valign(gtk::Align::Center);
    progress.set_size_request(160, -1);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("kc-shader-bar");
    row.append(&crate::widgets::label("Compiling shaders…", &[]));
    row.append(&progress);
    let bar = gtk::Revealer::new();
    bar.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    bar.set_halign(gtk::Align::Center);
    bar.set_valign(gtk::Align::Start);
    bar.set_can_target(false);
    bar.set_child(Some(&row));
    page.add_overlay(&bar);

    let page = page.downgrade();
    let begun = Cell::new(false);
    samples.connect_map(move |samples| {
        if begun.replace(true) {
            return;
        }
        let (Some(clock), Some(page)) = (samples.frame_clock(), page.upgrade()) else { return };
        run(samples, &clock, &page, &bar, &progress);
    });
}

fn run(samples: &ShaderSamples, clock: &gdk::FrameClock, page: &gtk::Overlay, bar: &gtk::Revealer, progress: &gtk::ProgressBar) {
    let began = Instant::now();
    let painting = Rc::new(Cell::new(None::<Instant>));
    let slow = Rc::new(Cell::new(0u32));
    let longest = Rc::new(Cell::new(Duration::ZERO));
    // What a frame's drawing took, from the end of its layout.
    let started = painting.clone();
    let layout = clock.connect_layout(move |_| started.set(Some(Instant::now())));
    let (started, count, most) = (painting, slow.clone(), longest.clone());
    let done = clock.connect_after_paint(move |_| {
        if let Some(took) = started.take().map(|at| at.elapsed()) {
            if took > SLOW {
                count.set(count.get() + 1);
            }
            most.set(most.get().max(took));
        }
    });
    let handlers = RefCell::new(Some((layout, done)));
    let (page, bar, progress) = (page.clone(), bar.clone(), progress.clone());
    // The window's own first frame compiles what it needs itself.
    let state = Cell::new((0u32, 0usize, 1usize, 0u32));
    let shown = Cell::new(None::<Instant>);
    samples.add_tick_callback(move |samples, clock| {
        let (frames, next, at_once, seen) = state.get();
        if frames < 2 {
            state.set((frames + 1, 0, 1, slow.get()));
            return glib::ControlFlow::Continue;
        }
        let at_once = if slow.get() > seen { 1 } else { (at_once + 1).min(MOST_AT_ONCE) };
        if next >= SAMPLES {
            // Its last ones are drawn: nothing more to do each frame.
            samples.imp().now.set((SAMPLES, 0));
            if shown.get().is_some_and(|at| at.elapsed() < SHOWN_LEAST) {
                return glib::ControlFlow::Continue;
            }
            if let Some((layout, done)) = handlers.borrow_mut().take() {
                clock.disconnect(layout);
                clock.disconnect(done);
            }
            tracing::info!(
                took_ms = began.elapsed().as_millis() as u64,
                slow_frames = slow.get(),
                longest_ms = longest.get().as_millis() as u64,
                "the shaders are ready"
            );
            bar.set_reveal_child(false);
            let (page, bar, samples) = (page.clone(), bar.clone(), samples.clone());
            glib::timeout_add_local_once(Duration::from_millis(600), move || {
                page.remove_overlay(&bar);
                page.remove_overlay(&samples);
            });
            return glib::ControlFlow::Break;
        }
        if shown.get().is_none() && slow.get() >= SHOW_AFTER {
            shown.set(Some(Instant::now()));
            bar.set_reveal_child(true);
        }
        samples.imp().now.set((next, at_once));
        let next = next + at_once;
        state.set((frames, next, at_once, slow.get()));
        progress.set_fraction((next as f64 / SAMPLES as f64).min(1.0));
        samples.queue_draw();
        glib::ControlFlow::Continue
    });
}
