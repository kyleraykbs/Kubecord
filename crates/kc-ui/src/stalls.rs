//! What holds the window. Each turn of the main loop is timed; one over 50 ms
//! goes to the log with what was done in it (the marks and steps below), and
//! a hang while it still lasts, from a thread that watches. While a smooth
//! scroll glides, frames that come late are counted too.
//!
//! Work worth suspecting leaves a [`mark`] or runs as a [`step`].

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

/// How many different marks a turn keeps.
const KEPT: usize = 40;

/// Notes that `what` was done in this turn and how long it took.
pub(crate) fn mark(what: impl Into<Cow<'static, str>>, took: Option<Duration>) {
    let Some(took) = took else { return };
    let what = what.into();
    LOOP.with(|own| {
        let Ok(mut own) = own.try_borrow_mut() else { return };
        // Many short ones add up as well.
        if let Some((_, sum, times)) = own.done.iter_mut().find(|(known, ..)| *known == what) {
            *sum += took;
            *times += 1;
        } else if own.done.len() < KEPT {
            own.done.push((what, took, 1));
        }
    });
}

/// Whether a gap of `gap_us` between frames, where frames come every
/// `interval_us` (0: unknown, 60 Hz then), is a stall: three frames or
/// more, and at least 25 ms.
pub(crate) fn is_stall(gap_us: i64, interval_us: i64) -> bool {
    let interval = if interval_us > 0 { interval_us } else { 16_667 };
    gap_us >= 3 * interval && gap_us >= 25_000
}

/// A gap of `gap_us` between gliding frames, `interval_us` apart normally.
pub(crate) fn frame_gap(gap_us: i64, interval_us: i64) {
    if is_stall(gap_us, interval_us) {
        LOOP.with_borrow_mut(|own| own.minute.gaps.push(gap_us as f32 / 1000.0));
    }
}

// -- turns of the main loop ----------------------------------------------

/// A turn of the main loop this long is counted, and the longest are named.
const HELD: Duration = Duration::from_millis(50);
/// One this long is a hang, reported even while it lasts.
const HANG: Duration = Duration::from_millis(250);
/// From here on, where the program is goes to the log too.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const PLACE: Duration = Duration::from_millis(100);
/// How many turns are named in a minute.
const NAMED: u32 = 12;

/// What, how long in all, how many times.
type Done = (Cow<'static, str>, Duration, u32);

#[derive(Default)]
struct Minute {
    since: Option<Instant>,
    turns: Vec<f32>,
    gaps: Vec<f32>,
    named: u32,
}

#[derive(Default)]
struct Loop {
    /// What was done in this turn, and how long it took.
    done: Vec<Done>,
    minute: Minute,
    /// Every turn over 16 ms, for the demo that asks for them.
    collected: Option<Vec<f32>>,
}

thread_local! {
    static LOOP: RefCell<Loop> = RefCell::default();
}

/// The turns over 16 ms since the last call; collected from the first on.
pub(crate) fn collected() -> Vec<f32> {
    LOOP.with_borrow_mut(|own| own.collected.replace(Vec::new()).unwrap_or_default())
}

/// When this turn of the main loop began, in ms since [`began`]; 0 while it
/// waits for something to do.
static TURN: AtomicU64 = AtomicU64::new(0);
/// What the main thread does now: an index into [`STEPS`], plus one.
static STEP: AtomicUsize = AtomicUsize::new(0);
static STEPS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn began() -> Instant {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    *BEGAN.get_or_init(|| Instant::now() - Duration::from_millis(1))
}

/// What the main thread does from here on; none: nothing with a name.
pub(crate) fn phase(what: Option<&'static str>) {
    STEP.store(what.map_or(0, index_of), Ordering::Relaxed);
}

fn index_of(what: &'static str) -> usize {
    let mut steps = STEPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    steps.iter().position(|known| *known == what).unwrap_or_else(|| {
        steps.push(what);
        steps.len() - 1
    }) + 1
}

/// Does `work`, which a hang during it is put down to. `what` never holds
/// contents or names.
pub(crate) fn step<T>(what: &'static str, work: impl FnOnce() -> T) -> T {
    let outer = STEP.swap(index_of(what), Ordering::Relaxed);
    let started = Instant::now();
    let result = work();
    STEP.store(outer, Ordering::Relaxed);
    mark(what, Some(started.elapsed()));
    result
}

/// Waits until the window had the chance to draw.
pub(crate) async fn after_a_frame() {
    // Just after GDK_PRIORITY_REDRAW.
    let after = glib::Priority::from(125);
    glib::SourceFuture::new(move |sender| {
        let mut sender = Some(sender);
        glib::idle_source_new(None, after, move || {
            if let Some(sender) = sender.take() {
                let _ = sender.send(());
            }
            glib::ControlFlow::Break
        })
    })
    .await;
}

/// Times each turn of the main loop from here on: GLib asks the system for
/// something to do through a function that can be replaced, and what lies
/// between two of those is a turn.
pub(crate) fn watch() {
    use glib::ffi::{GPollFD, g_main_context_default, g_main_context_set_poll_func, g_poll};

    unsafe extern "C" fn poll(fds: *mut GPollFD, count: u32, timeout: i32) -> i32 {
        end_turn();
        // SAFETY: what GLib calls it with otherwise.
        let ready = unsafe { g_poll(fds, count, timeout) };
        TURN.store(began().elapsed().as_millis() as u64, Ordering::Relaxed);
        ready
    }

    began();
    // SAFETY: the default context is this thread's; the function lives on.
    unsafe { g_main_context_set_poll_func(g_main_context_default(), Some(poll)) };
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let main = crate::stuck::Thread::this();
    let watching = std::thread::Builder::new().name("kc-watchdog".to_owned()).spawn(move || {
        let mut told = 0;
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let (mut placed, mut minute, mut places) = (0, Instant::now(), 0);
        loop {
            let slept = Instant::now();
            std::thread::sleep(Duration::from_millis(100));
            // This thread held up too: the whole computer is busy.
            let late_ms = slept.elapsed().as_millis() as u64 - 100;
            let turn = TURN.load(Ordering::Relaxed);
            if turn == 0 || turn == told {
                continue;
            }
            let ms = (began().elapsed().as_millis() as u64).saturating_sub(turn);
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            if ms >= PLACE.as_millis() as u64 && turn != placed {
                placed = turn;
                if minute.elapsed() >= Duration::from_secs(60) {
                    (minute, places) = (Instant::now(), 0);
                }
                places += 1;
                let place = (places <= NAMED).then(|| main.place()).flatten();
                // Still the same turn: it was not over in between.
                if let Some(place) = place.filter(|_| TURN.load(Ordering::Relaxed) == turn) {
                    tracing::info!(ms, place, "the window is held here");
                }
            }
            if ms >= HANG.as_millis() as u64 && TURN.load(Ordering::Relaxed) == turn {
                told = turn;
                let step = STEP.load(Ordering::Relaxed);
                let steps = STEPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let what = step.checked_sub(1).and_then(|step| steps.get(step)).map_or("something unnamed", |what| short(what));
                tracing::warn!(ms, what, late_ms, "the window hangs");
            }
        }
    });
    if let Err(error) = watching {
        tracing::warn!(%error, "no watchdog");
    }
}

/// Times the frames of every window but `main`, whose chat does its own.
pub(crate) fn watch_windows(main: &impl IsA<gtk::Window>) {
    let main = main.clone().upcast::<gtk::Window>().downgrade();
    let seen: std::rc::Rc<RefCell<Vec<glib::WeakRef<gtk::Window>>>> = std::rc::Rc::default();
    let look = move || {
        let mut seen = seen.borrow_mut();
        seen.retain(|window| window.upgrade().is_some());
        let windows = gtk::Window::toplevels();
        let windows: Vec<gtk::Window> = (0..windows.n_items()).filter_map(|index| windows.item(index)?.downcast().ok()).collect();
        for window in windows {
            if main.upgrade().as_ref() == Some(&window) || seen.iter().any(|known| known.upgrade().as_ref() == Some(&window)) {
                continue;
            }
            seen.push(window.downgrade());
            if window.is_realized() {
                time_frames(&window);
            }
            window.connect_realize(time_frames);
        }
    };
    // Later: a window is in the list before it is all made.
    let look = std::rc::Rc::new(look);
    gtk::Window::toplevels().connect_items_changed(move |_, _, _, _| {
        let look = look.clone();
        glib::idle_add_local_full(glib::Priority::HIGH, move || {
            look();
            glib::ControlFlow::Break
        });
    });
}

fn time_frames(window: &gtk::Window) {
    let Some(clock) = window.frame_clock() else { return };
    let since = std::rc::Rc::new(std::cell::Cell::new(None::<Instant>));
    let began = since.clone();
    clock.connect_before_paint(move |_| {
        phase(Some("another window's layout"));
        began.set(Some(Instant::now()));
    });
    let laid_out = since.clone();
    clock.connect_layout(move |_| {
        if let Some(since) = laid_out.replace(Some(Instant::now())) {
            mark("another window's layout", Some(since.elapsed()));
        }
        phase(Some("another window's paint"));
    });
    clock.connect_after_paint(move |_| {
        if let Some(since) = since.take() {
            mark("another window's paint", Some(since.elapsed()));
        }
        phase(None);
    });
}

fn end_turn() {
    let turn = TURN.swap(0, Ordering::Relaxed);
    if turn == 0 {
        return;
    }
    let took = began().elapsed().saturating_sub(Duration::from_millis(turn));
    // Not in the middle of itself, in a loop within the loop.
    LOOP.with(|own| {
        if let Ok(mut own) = own.try_borrow_mut() {
            own.end_turn(took);
        }
    });
}

impl Loop {
    fn end_turn(&mut self, took: Duration) {
        if took >= HELD {
            self.minute.turns.push(took.as_secs_f32() * 1000.0);
            if self.minute.named < NAMED || took >= HANG {
                self.minute.named += 1;
                tracing::info!(ms = took.as_millis() as u64, by = named(&self.done), "the window was held");
            }
        }
        if let Some(all) = self.collected.as_mut().filter(|_| took >= Duration::from_millis(16)) {
            all.push(took.as_secs_f32() * 1000.0);
        }
        self.done.clear();
        let since = *self.minute.since.get_or_insert_with(Instant::now);
        if since.elapsed() >= Duration::from_secs(60) {
            if !(self.minute.turns.is_empty() && self.minute.gaps.is_empty()) {
                let worst = |all: &[f32]| all.iter().copied().fold(0.0, f32::max).round();
                tracing::info!(
                    turns = self.minute.turns.len(),
                    worst_ms = worst(&self.minute.turns),
                    scrolling_gaps = self.minute.gaps.len(),
                    worst_gap_ms = worst(&self.minute.gaps),
                    "held for over 50 ms in the last minute"
                );
            }
            self.minute = Minute { since: Some(Instant::now()), ..Minute::default() };
        }
    }
}

/// The end of a closure's path: `load_older` for
/// `kc_ui::chat::<impl …>::load_older::{{closure}}`.
fn short(what: &str) -> &str {
    let what = what.trim_end_matches("::{{closure}}");
    what.rsplit("::").next().unwrap_or(what)
}

/// The longest of what was done, at most six: "paint 31 in 2, layout 12".
fn named(done: &[Done]) -> String {
    let mut longest: Vec<&Done> = done.iter().filter(|(_, took, _)| took.as_millis() > 0).collect();
    longest.sort_by_key(|(_, took, _)| std::cmp::Reverse(*took));
    let parts: Vec<String> = longest
        .iter()
        .take(6)
        .map(|(what, took, times)| {
            let times = if *times > 1 { format!(" in {times}") } else { String::new() };
            format!("{} {}{times}", short(what), took.as_millis())
        })
        .collect();
    if parts.is_empty() { "something unnamed".to_owned() } else { parts.join(", ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stall_is_three_frames_and_25_ms() {
        // 144 Hz: 7 ms frames. A dropped frame or two is not reported.
        assert!(!is_stall(14_000, 6_944));
        assert!(!is_stall(21_000, 6_944));
        assert!(is_stall(30_000, 6_944));
        // 60 Hz: three frames is 50 ms.
        assert!(!is_stall(40_000, 16_667));
        assert!(is_stall(50_001, 16_667));
        // Unknown rate: as 60 Hz.
        assert!(is_stall(60_000, 0));
    }

    #[test]
    fn a_turn_is_put_down_to_what_took_longest() {
        let ms = Duration::from_millis;
        let done = [(Cow::from("layout"), ms(12), 1), (Cow::from("paint"), ms(31), 2), (Cow::from("quick"), ms(0), 1)];
        assert_eq!(named(&done), "paint 31 in 2, layout 12");
        assert_eq!(named(&[]), "something unnamed");
        assert_eq!(short("kc_ui::chat::<impl kc_ui::shell::AppState>::load_older::{{closure}}::{{closure}}"), "load_older");
    }

    #[gtk::test]
    fn a_long_turn_is_noticed() {
        watch();
        glib::timeout_add_local_once(Duration::from_millis(5), || {
            step("a test", || std::thread::sleep(Duration::from_millis(80)));
        });
        let until = Instant::now() + Duration::from_millis(400);
        glib::timeout_add_local_once(Duration::from_millis(420), || {});
        while Instant::now() < until {
            glib::MainContext::default().iteration(true);
        }
        let turns = LOOP.with_borrow(|own| own.minute.turns.clone());
        assert!(turns.iter().any(|&ms| (78.0..200.0).contains(&ms)), "{turns:?}");
    }
}
