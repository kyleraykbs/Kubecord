//! What the pointer carries in a drag, swinging from it: the card leans
//! into the movement, overshoots and settles, as if hung on a spring.
//! [`carry`] puts it on a drag; the [`Swing`] itself knows nothing of GTK.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

/// How far the card leans at most, in degrees.
const MOST_LEAN: f64 = 14.0;
/// Pointer speed (pixels a second) to lean (degrees), at strength 1.
const LEAN_PER_SPEED: f64 = 0.012;
/// The lean's spring: how hard it pulls back, and how soon it calms.
const PULL: f64 = 210.0;
const CALM: f64 = 11.0;
/// The same for the card's size as it is picked up.
const GROW_PULL: f64 = 420.0;
const GROW_CALM: f64 = 24.0;

/// The card's movement: advanced by [`Swing::step`] once a frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Swing {
    /// Degrees; positive leans clockwise.
    pub lean: f64,
    turning: f64,
    /// 1.0 is full size.
    pub size: f64,
    growing: f64,
    /// The pointer's sideways speed, evened out over a few frames.
    speed: f64,
    strength: f64,
}

impl Swing {
    pub fn new(strength: f64) -> Self {
        Self { lean: 0.0, turning: 0.0, size: 0.82, growing: 0.0, speed: 0.0, strength }
    }

    /// Moves on by `seconds`, in which the pointer went `across` pixels to
    /// the right.
    pub fn step(&mut self, across: f64, seconds: f64) {
        if seconds <= 0.0 {
            return;
        }
        // The pointer's own movement, over the frame it was made in.
        let blend = 1.0 - (-seconds / 0.045).exp();
        self.speed += (across / seconds - self.speed) * blend;
        let most = MOST_LEAN * self.strength.min(1.0);
        let towards = (self.speed * LEAN_PER_SPEED * self.strength).clamp(-most, most);
        // A late frame (a busy moment) is taken in small steps, so the
        // springs never fly apart; a very late one is let go.
        let mut left = seconds.min(0.1);
        while left > 0.0 {
            let slice = left.min(1.0 / 240.0);
            self.turning += ((towards - self.lean) * PULL - self.turning * CALM) * slice;
            self.lean += self.turning * slice;
            self.growing += ((1.0 - self.size) * GROW_PULL - self.growing * GROW_CALM) * slice;
            self.size += self.growing * slice;
            left -= slice;
        }
        self.lean = self.lean.clamp(-MOST_LEAN, MOST_LEAN);
    }

    /// Whether it has come to rest.
    pub fn still(&self) -> bool {
        self.lean.abs() < 0.05
            && self.turning.abs() < 0.5
            && (self.size - 1.0).abs() < 0.002
            && self.growing.abs() < 0.02
            && self.speed.abs() < 2.0
    }
}

mod imp {
    use super::*;

    pub struct Hanging {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) swing: Cell<Swing>,
        /// The pointer's place across the window, once known, and where it
        /// was at the last frame.
        pub(super) pointer: Rc<Cell<Option<f64>>>,
        pub(super) before: Cell<Option<f64>>,
        pub(super) frame: Cell<i64>,
    }

    impl Default for Hanging {
        fn default() -> Self {
            Self {
                child: RefCell::default(),
                swing: Cell::new(Swing::new(1.0)),
                pointer: Rc::default(),
                before: Cell::new(None),
                frame: Cell::new(0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Hanging {
        const NAME: &'static str = "KcHanging";
        type Type = super::Hanging;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Hanging {
        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Hanging {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (width, height) = self.obj().card_size();
            let (across, down) = room(width, height);
            let size = if orientation == gtk::Orientation::Horizontal {
                width + 2 * across
            } else {
                height + 2 * down
            };
            (size, size, -1, -1)
        }

        fn size_allocate(&self, _width: i32, _height: i32, _baseline: i32) {
            let (width, height) = self.obj().card_size();
            let (across, down) = room(width, height);
            if let Some(child) = &*self.child.borrow() {
                child.size_allocate(&gtk::Allocation::new(across, down, width, height), -1);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let child = self.child.borrow();
            let Some(child) = &*child else {
                return;
            };
            let (width, height) = self.obj().card_size();
            let (across, down) = room(width, height);
            let swing = self.swing.get();
            // Held, and so turned, at its middle.
            let held = graphene::Point::new(
                across as f32 + width as f32 / 2.0,
                down as f32 + height as f32 / 2.0,
            );
            let back = graphene::Point::new(-held.x(), -held.y());
            let size = swing.size as f32;
            let turned = gsk::Transform::new()
                .translate(&held)
                .rotate(swing.lean as f32)
                .scale(size, size)
                .translate(&back);
            snapshot.save();
            snapshot.transform(Some(&turned));
            self.obj().snapshot_child(child, snapshot);
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    pub struct Hanging(ObjectSubclass<imp::Hanging>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The room to leave around a card of this size for it to lean in, turning
/// about its middle.
fn room(width: i32, height: i32) -> (i32, i32) {
    let sine = MOST_LEAN.to_radians().sin();
    // It grows a touch past full size when picked up.
    let past = 0.06;
    (
        ((f64::from(height) * sine + f64::from(width) * past) / 2.0).ceil() as i32,
        ((f64::from(width) * sine + f64::from(height) * past) / 2.0).ceil() as i32,
    )
}

fn natural_size(widget: &gtk::Widget) -> (i32, i32) {
    let (_, width, _, _) = widget.measure(gtk::Orientation::Horizontal, -1);
    let (_, height, _, _) = widget.measure(gtk::Orientation::Vertical, width);
    (width, height)
}

impl Hanging {
    fn new(card: &gtk::Widget, strength: f64) -> Self {
        let hanging: Self = glib::Object::new();
        let imp = hanging.imp();
        card.set_parent(&hanging);
        imp.child.replace(Some(card.clone()));
        imp.swing.set(Swing::new(strength));
        hanging.add_tick_callback(|hanging, clock| {
            hanging.advance(clock.frame_time());
            glib::ControlFlow::Continue
        });
        hanging
    }

    fn card_size(&self) -> (i32, i32) {
        self.imp().child.borrow().as_ref().map_or((0, 0), natural_size)
    }

    /// One frame, at `now` (microseconds).
    fn advance(&self, now: i64) {
        let imp = self.imp();
        let last = imp.frame.replace(now);
        if last == 0 {
            return;
        }
        let pointer = imp.pointer.get();
        let across = match (pointer, imp.before.replace(pointer)) {
            (Some(pointer), Some(before)) => pointer - before,
            _ => 0.0,
        };
        let mut swing = imp.swing.get();
        // At rest it is not drawn again, so holding still costs nothing.
        if across == 0.0 && swing.still() {
            return;
        }
        swing.step(across, (now - last) as f64 / 1_000_000.0);
        imp.swing.set(swing);
        self.queue_draw();
    }
}

/// Puts `card` under the pointer for `drag`, swinging as set in Settings
/// (or simply following, with that or Animations off).
pub(crate) fn carry(source: &gtk::DragSource, drag: &gdk::Drag, card: &impl IsA<gtk::Widget>) {
    let icon = gtk::DragIcon::for_drag(drag);
    let strength = crate::motion::drag_wobble();
    let window = source.widget().and_then(|widget| widget.root());
    let (Some(strength), Some(window)) = (strength, window) else {
        let card = crate::interface_size::scaled(card);
        icon.set_child(Some(&card));
        let (width, height) = natural_size(&card);
        drag.set_hotspot(width / 2, height / 2);
        return;
    };
    let hanging = Hanging::new(card.upcast_ref(), strength);
    icon.set_child(Some(&crate::interface_size::scaled(&hanging)));
    let (width, height) = hanging.card_size();
    let (across, down) = room(width, height);
    let place = |side: i32| (f64::from(side) * crate::interface_size::scale()).round() as i32;
    drag.set_hotspot(place(across + width / 2), place(down + height / 2));

    // During a drag the window hears of the pointer only as a drop that
    // may come: listened to for as long as this drag lasts.
    let motion = gtk::DropControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let pointer = hanging.imp().pointer.clone();
    let entered = pointer.clone();
    motion.connect_enter(move |_, x, _| entered.set(Some(x)));
    let left = pointer.clone();
    motion.connect_leave(move |_| left.set(None));
    motion.connect_motion(move |_, x, _| pointer.set(Some(x)));
    window.add_controller(motion.clone());
    let (window, motion) = (window.downgrade(), RefCell::new(Some(motion)));
    let stop = move || {
        if let (Some(window), Some(motion)) = (window.upgrade(), motion.take()) {
            crate::widgets::remove_controller_later(&window, &motion);
        }
    };
    let stop = Rc::new(stop);
    let cancelled = stop.clone();
    drag.connect_cancel(move |_, _| cancelled());
    drag.connect_dnd_finished(move |_| stop());
}

/// Development aid (`KUBECORD_DEMO=wobble`): cards dragged back and forth
/// over `window` by nobody, since a drag cannot be made up.
pub(crate) fn demo(window: &gtk::Overlay, cards: Vec<gtk::Widget>) {
    for (at, card) in cards.into_iter().enumerate() {
        let hanging = Hanging::new(&card, 1.0);
        hanging.set_halign(gtk::Align::Start);
        hanging.set_valign(gtk::Align::Start);
        hanging.set_margin_top(100 + 190 * at as i32);
        hanging.set_margin_start(320);
        hanging.set_can_target(false);
        window.add_overlay(&hanging);
        let pointer = hanging.imp().pointer.clone();
        let start = Cell::new(0);
        hanging.add_tick_callback(move |_, clock| {
            let now = clock.frame_time();
            if start.get() == 0 {
                start.set(now);
            }
            let seconds = (now - start.get()) as f64 / 1_000_000.0;
            pointer.set(Some(260.0 * (seconds * 5.0 + at as f64 * 1.6).sin()));
            glib::ControlFlow::Continue
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 1.0 / 60.0;

    #[test]
    fn it_leans_with_the_pointer_then_swings_past_and_settles() {
        let mut swing = Swing::new(1.0);
        for _ in 0..20 {
            swing.step(15.0, FRAME);
        }
        assert!(swing.lean > 5.0, "{swing:?}");
        // The pointer stops: it swings past upright at least once...
        let mut least = f64::MAX;
        let mut frames = 0;
        while !swing.still() {
            swing.step(0.0, FRAME);
            least = least.min(swing.lean);
            frames += 1;
            assert!(frames < 90, "still swinging after 1.5 s: {swing:?}");
        }
        assert!(least < -0.5, "no wobble: {least}");
    }

    #[test]
    fn it_never_leans_past_its_room_even_on_late_frames() {
        for strength in [0.5, 1.0, 1.8] {
            let mut swing = Swing::new(strength);
            for step in 0..400 {
                let across = if step / 7 % 2 == 0 { 900.0 } else { -900.0 };
                swing.step(across, [FRAME, 0.25, 0.004][step % 3]);
                assert!(swing.lean.abs() <= MOST_LEAN && swing.lean.is_finite(), "{swing:?}");
                assert!((0.5..1.06).contains(&swing.size), "{swing:?}");
            }
        }
    }

    #[test]
    fn it_looks_the_same_at_any_refresh_rate() {
        let after = |rate: f64| {
            let mut swing = Swing::new(1.0);
            for _ in 0..(rate * 0.3) as usize {
                swing.step(600.0 / rate, 1.0 / rate);
            }
            swing.lean
        };
        assert!((after(60.0) - after(240.0)).abs() < 1.0, "{} {}", after(60.0), after(240.0));
    }

    #[test]
    fn a_leaning_card_stays_within_its_room() {
        for (width, height) in [(60, 56), (180, 64), (340, 64)] {
            let (across, down) = room(width, height);
            let (sine, cosine) = MOST_LEAN.to_radians().sin_cos();
            let (w, h) = (f64::from(width), f64::from(height));
            assert!(w * cosine + h * sine <= f64::from(width + 2 * across));
            assert!(w * sine + h * cosine <= f64::from(height + 2 * down));
        }
    }

    #[test]
    fn a_stronger_wobble_leans_further() {
        let lean = |strength| {
            let mut swing = Swing::new(strength);
            (0..15).for_each(|_| swing.step(6.0, FRAME));
            swing.lean
        };
        assert!(lean(0.5) < lean(1.0) && lean(1.0) < lean(1.8));
    }
}
