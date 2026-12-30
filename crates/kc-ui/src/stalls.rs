//! What holds the window. Each turn of the main loop is timed; one over 50 ms
//! goes to the log with what was done in it (the marks and steps below), and
//! a hang while it still lasts, from a thread that watches. While a smooth
//! scroll glides, frames that come late are counted too.
//!
//! Work worth suspecting leaves a [`mark`] or runs as a [`step`]; what none of
//! them covers is told as `unnamed`, and `after` says what the user did in that
//! turn. `cpu_ms` far below `ms` means the window waited rather than worked:
//! `page_ins` then counts the pieces of memory (of the program, its libraries or
//! what it keeps) that had to come back from the disk or from swap first.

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
        own.covered.add(Instant::now(), took);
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

/// The parts of a turn that some mark or step stands for: one within another
/// counts once.
#[derive(Default)]
struct Covered(Vec<(Instant, Instant)>);

impl Covered {
    /// What took `took` until `end`. They come in the order they end.
    fn add(&mut self, end: Instant, took: Duration) {
        let mut start = end.checked_sub(took).unwrap_or(end);
        while let Some((other, _)) = self.0.pop_if(|(_, until)| *until > start) {
            start = start.min(other);
        }
        // Not without end in a turn of very many.
        if self.0.len() < 1000 {
            self.0.push((start, end));
        }
    }

    fn sum(&self) -> Duration {
        self.0.iter().map(|(start, end)| *end - *start).sum()
    }
}

/// What the main thread has used since it began.
#[derive(Clone, Copy, Default)]
struct Used {
    cpu: Duration,
    page_ins: u64,
}

impl Used {
    #[cfg(target_os = "linux")]
    fn now() -> Option<Self> {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
        // SAFETY: fills the structure it is given.
        let usage = unsafe {
            if libc::getrusage(libc::RUSAGE_THREAD, usage.as_mut_ptr()) != 0 {
                return None;
            }
            usage.assume_init()
        };
        let time = |time: libc::timeval| Duration::from_secs(time.tv_sec as u64) + Duration::from_micros(time.tv_usec as u64);
        Some(Self { cpu: time(usage.ru_utime) + time(usage.ru_stime), page_ins: usage.ru_majflt as u64 })
    }

    #[cfg(not(target_os = "linux"))]
    fn now() -> Option<Self> {
        None
    }

    fn since(self, before: Self) -> Self {
        Self { cpu: self.cpu.saturating_sub(before.cpu), page_ins: self.page_ins.saturating_sub(before.page_ins) }
    }
}

#[derive(Default)]
struct Loop {
    /// What was done in this turn, and how long it took.
    done: Vec<Done>,
    covered: Covered,
    /// What the user did that this turn answers.
    input: Option<&'static str>,
    /// What was used until the end of the last turn: nothing is while waiting.
    used: Used,
    minute: Minute,
    /// Every turn over [`COLLECTED`], for the demo that asks for them.
    collected: Option<Vec<(f32, String)>>,
}

thread_local! {
    static LOOP: RefCell<Loop> = RefCell::default();
}

/// A frame of a 120 Hz screen.
const COLLECTED: Duration = Duration::from_micros(8_333);

/// The turns over [`COLLECTED`] since the last call; collected from the first
/// on.
pub(crate) fn collected() -> Vec<(f32, String)> {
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

#[cfg(windows)]
fn step_name(step: usize) -> &'static str {
    let steps = STEPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    step.checked_sub(1).and_then(|step| steps.get(step)).map_or("something unnamed", |what| short(what))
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
/// between two of those is a turn. On macOS GTK has a function of its own
/// there, so this is called once GTK is up, and hands on to that one:
/// otherwise all of its waiting would count as a hang.
pub(crate) fn watch() {
    use glib::ffi::{GPollFD, GPollFunc, g_main_context_default, g_main_context_get_poll_func, g_main_context_set_poll_func, g_poll};

    static WAITS: OnceLock<GPollFunc> = OnceLock::new();

    unsafe extern "C" fn poll(fds: *mut GPollFD, count: u32, timeout: i32) -> i32 {
        end_turn();
        // SAFETY: what GLib calls it with otherwise.
        let ready = unsafe {
            match WAITS.get().copied().flatten() {
                Some(waits) => waits(fds, count, timeout),
                None => g_poll(fds, count, timeout),
            }
        };
        TURN.store(began().elapsed().as_millis() as u64, Ordering::Relaxed);
        ready
    }

    began();
    // SAFETY: the default context is this thread's; the functions live on.
    if WAITS.set(unsafe { g_main_context_get_poll_func(g_main_context_default()) }).is_err() {
        return;
    }
    // SAFETY: as above.
    unsafe { g_main_context_set_poll_func(g_main_context_default(), Some(poll)) };
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let main = crate::stuck::Thread::this();
    #[cfg(windows)]
    crate::platform::watch_slow_moments(|| {
        let turn = TURN.load(Ordering::Relaxed);
        let lasted = (began().elapsed().as_millis() as u64).saturating_sub(turn);
        let step = STEP.load(Ordering::Relaxed);
        (turn != 0).then(|| (Duration::from_millis(lasted), step_name(step)))
    });
    let watching = std::thread::Builder::new().name("kc-watchdog".to_owned()).spawn(move || {
        let mut told = 0;
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let (mut placed, mut minute, mut places) = ((0, 0), Instant::now(), 0);
        loop {
            let slept = Instant::now();
            std::thread::sleep(Duration::from_millis(100));
            // This thread held up too: the whole computer is busy.
            let late_ms = slept.elapsed().as_millis() as u64 - 100;
            let turn = TURN.load(Ordering::Relaxed);
            if turn == 0 {
                continue;
            }
            let ms = (began().elapsed().as_millis() as u64).saturating_sub(turn);
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            // Again when it has lasted twice as long: a hang of a second is
            // seldom one thing.
            if ms >= if placed.0 == turn { placed.1 * 2 } else { PLACE.as_millis() as u64 } {
                placed = (turn, ms);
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
            if ms >= HANG.as_millis() as u64 && turn != told && TURN.load(Ordering::Relaxed) == turn {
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
    let main = main.clone().upcast::<gtk::Window>();
    note_input(&main);
    let main = main.downgrade();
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
            note_input(&window);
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

/// Notes what the user does in `window`, for the turn that answers it: most
/// slow answers to a click are in handlers nobody thought of giving a name.
fn note_input(window: &gtk::Window) {
    use gtk::gdk::EventType;
    let controller = gtk::EventControllerLegacy::new();
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    controller.connect_event(|_, event| {
        let what = match event.event_type() {
            EventType::ButtonPress | EventType::ButtonRelease => "a click",
            EventType::KeyPress | EventType::KeyRelease => "a key",
            EventType::Scroll => "a scroll",
            EventType::MotionNotify | EventType::EnterNotify | EventType::LeaveNotify => "the pointer moving",
            EventType::FocusChange => "the focus changing",
            _ => "other input",
        };
        LOOP.with(|own| {
            if let Ok(mut own) = own.try_borrow_mut()
                && !matches!(own.input, Some("a click" | "a key"))
            {
                own.input = Some(what);
            }
        });
        glib::Propagation::Proceed
    });
    window.add_controller(controller);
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
        let now = Used::now().unwrap_or_default();
        let used = now.since(std::mem::replace(&mut self.used, now));
        if took >= HELD {
            self.minute.turns.push(took.as_secs_f32() * 1000.0);
            if self.minute.named < NAMED || took >= HANG {
                self.minute.named += 1;
                tracing::info!(
                    ms = took.as_millis() as u64,
                    cpu_ms = cfg!(target_os = "linux").then_some(used.cpu.as_millis() as u64),
                    page_ins = cfg!(target_os = "linux").then_some(used.page_ins),
                    by = named(&self.done, took.saturating_sub(self.covered.sum())),
                    after = self.input,
                    "the window was held"
                );
            }
        }
        if let Some(all) = self.collected.as_mut().filter(|_| took >= COLLECTED) {
            let mut by = named(&self.done, took.saturating_sub(self.covered.sum()));
            // Kept from running, by a lock, the disk, the card or others.
            let waited = took.saturating_sub(used.cpu);
            if cfg!(target_os = "linux") && waited >= Duration::from_millis(4) {
                by.push_str(&format!("; {} ms of it waiting", waited.as_millis()));
            }
            // Dev aid: when it was, for a profiler's samples.
            if std::env::var_os("KUBECORD_TURN_TIMES").is_some() {
                let end = glib::monotonic_time();
                eprintln!("turn: {} {end} {by}", end - took.as_micros() as i64);
            }
            all.push((took.as_secs_f32() * 1000.0, by));
        }
        self.done.clear();
        self.covered.0.clear();
        self.input = None;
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

/// The longest of what was done, at most six, and what is left without a
/// name: "paint 31 in 2, layout 12, unnamed 20".
fn named(done: &[Done], rest: Duration) -> String {
    let mut longest: Vec<&Done> = done.iter().filter(|(_, took, _)| took.as_millis() > 0).collect();
    longest.sort_by_key(|(_, took, _)| std::cmp::Reverse(*took));
    let mut parts: Vec<String> = longest
        .iter()
        .take(6)
        .map(|(what, took, times)| {
            let times = if *times > 1 { format!(" in {times}") } else { String::new() };
            format!("{} {}{times}", short(what), took.as_millis())
        })
        .collect();
    if parts.is_empty() {
        return "something unnamed".to_owned();
    }
    if rest >= Duration::from_millis(10) {
        parts.push(format!("unnamed {}", rest.as_millis()));
    }
    parts.join(", ")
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
        assert_eq!(named(&done, ms(3)), "paint 31 in 2, layout 12");
        assert_eq!(named(&done, ms(20)), "paint 31 in 2, layout 12, unnamed 20");
        assert_eq!(named(&[], ms(60)), "something unnamed");
        assert_eq!(short("kc_ui::chat::<impl kc_ui::shell::AppState>::load_older::{{closure}}::{{closure}}"), "load_older");
    }

    #[test]
    fn a_step_within_another_counts_once() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let mut covered = Covered::default();
        // "messages" of 40 ms, with 10 ms of "rows" and 5 ms of "old rows" in it.
        covered.add(start + ms(20), ms(10));
        covered.add(start + ms(30), ms(5));
        covered.add(start + ms(45), ms(40));
        assert_eq!(covered.sum(), ms(40));
        // And one after it.
        covered.add(start + ms(70), ms(20));
        assert_eq!(covered.sum(), ms(60));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn waiting_is_told_from_working() {
        let before = Used::now().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let slept = Used::now().unwrap();
        // However slow the machine, work is counted sooner or later.
        while slept.since(before).cpu + Duration::from_millis(5) > Used::now().unwrap().since(before).cpu {
            std::hint::black_box((0..1000).sum::<u64>());
        }
    }

    #[gtk::test]
    fn a_long_turn_is_noticed() {
        watch();
        glib::timeout_add_local_once(Duration::from_millis(5), || {
            step("a test", || std::thread::sleep(Duration::from_millis(80)));
        });
        // No upper bound: the turn takes longer on a busy computer.
        let noticed = || LOOP.with_borrow(|own| own.minute.turns.iter().any(|&ms| ms >= 78.0));
        assert!(crate::steady::run_until(noticed), "{:?}", LOOP.with_borrow(|own| own.minute.turns.clone()));
    }
}
