//! The web view of a website's video on Windows: pictures of a WebView2
//! that is in no window (`platform/windows/web_capture.rs`), drawn by GTK
//! like anything else in the chat. A WebView2 of the usual kind is a window
//! of its own over the chat.
//!
//! Where that does not work, for whatever reason, the video opens in a
//! window instead ([`Heard::CannotShow`]) and the log says what failed.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

use super::chat::Heard;
use super::{PAGE_ADDRESS, Told, told};
use crate::platform::{Mouse, Page, Said, WebCapture, capture_is_safe, capture_went_well, web_view_installed};
use crate::web_picture::WebPicture;

/// WebView2 may take this long to start: the first time after a start of
/// Windows it is read from the disk.
const STARTS_WITHIN: Duration = Duration::from_secs(12);
/// And its first picture this long after.
const SHOWS_WITHIN: Duration = Duration::from_secs(5);
/// It plays, so there must be pictures within this.
const MOVES_WITHIN: Duration = Duration::from_secs(5);
/// Shown for this long, it will not end the program any more.
const FINE_AFTER: Duration = Duration::from_secs(10);

/// Development aid, for a Windows without WebView2 (Wine): `made-up` shows
/// pictures of our own as the video, `none` lets them stay away, `try` takes
/// the usual way to where it fails.
const PRETEND: &str = "KUBECORD_WEB_PICTURES";

thread_local! {
    /// It failed in this run: not tried again.
    static FAILED: Cell<bool> = const { Cell::new(false) };
    static SAFE: OnceCell<bool> = const { OnceCell::new() };
}

/// Whether a video can be tried in the chat.
pub(super) fn works() -> bool {
    if FAILED.get() || !(web_view_installed() || std::env::var_os(PRETEND).is_some()) {
        return false;
    }
    SAFE.with(|safe| {
        *safe.get_or_init(|| {
            let safe = capture_is_safe();
            if !safe {
                tracing::warn!("Kubecord ended twice while it showed a website's video in the chat; they open in a window");
            }
            safe
        })
    })
}

/// What makes the pictures.
enum Maker {
    Web(WebCapture),
    MadeUp(made_up::MadeUp),
}

impl Maker {
    fn run(&self, script: &str) {
        match self {
            Self::Web(web) => web.run(script),
            Self::MadeUp(made_up) => made_up.run(script),
        }
    }

    fn pictures(&self) -> u32 {
        match self {
            Self::Web(web) => web.pictures(),
            Self::MadeUp(made_up) => made_up.pictures(),
        }
    }

    fn end(&self) {
        match self {
            Self::Web(web) => web.end(),
            Self::MadeUp(made_up) => made_up.end(),
        }
    }
}

#[derive(Clone)]
pub(super) struct View(Rc<Inner>);

#[derive(Clone)]
pub(super) struct WeakView(Weak<Inner>);

struct Inner {
    picture: WebPicture,
    maker: Maker,
    heard: RefCell<Option<Rc<dyn Fn(Heard)>>>,
    began: Instant,
    /// When the view was there, and when its first picture.
    ready: Cell<Option<Instant>>,
    shows: Cell<Option<Instant>>,
    /// The page last said that the video runs, how many pictures there were
    /// when it began to, and when that was.
    runs: Cell<bool>,
    ran_from: Cell<Option<(u32, Instant)>>,
    over: Cell<bool>,
}

impl WeakView {
    pub(super) fn upgrade(&self) -> Option<View> {
        self.0.upgrade().map(View)
    }
}

impl View {
    /// The window it is in fills the screen when the page asks for it.
    pub(super) const FILLS_SCREEN: bool = false;

    pub(super) fn new() -> Self {
        let picture = WebPicture::new();
        let (tell, said) = async_channel::unbounded();
        let pretend = std::env::var(PRETEND).unwrap_or_default();
        let maker = if matches!(pretend.as_str(), "made-up" | "none") {
            Maker::MadeUp(made_up::MadeUp::start(&picture, tell, pretend == "none"))
        } else {
            let page = Page {
                // Everything asked of discord.com: the view never talks to
                // Discord.
                answered: "https://discord.com/*",
                address: PAGE_ADDRESS,
                folder: "videos-in-chat",
            };
            // The page's threads never wait for the window.
            let tell = Arc::new(move |what| _ = tell.try_send(what));
            Maker::Web(WebCapture::start(page, |drawn| picture.feed(drawn), tell))
        };
        let view = Self(Rc::new(Inner {
            picture,
            maker,
            heard: RefCell::new(None),
            began: Instant::now(),
            ready: Cell::new(None),
            shows: Cell::new(None),
            runs: Cell::new(false),
            ran_from: Cell::new(None),
            over: Cell::new(false),
        }));
        let weak = view.downgrade();
        view.0.picture.connect_resized(move |size| match weak.upgrade().as_ref().map(|view| &view.0.maker) {
            Some(Maker::Web(web)) => web.resize(size),
            Some(Maker::MadeUp(made_up)) => made_up.resize(size),
            None => {}
        });
        view.take_pointer();
        let weak = view.downgrade();
        glib::spawn_future_local(async move {
            while let Ok(said) = said.recv().await {
                let Some(view) = weak.upgrade() else { break };
                view.said(said);
            }
        });
        let weak = view.downgrade();
        glib::timeout_add_local(Duration::from_millis(500), move || match weak.upgrade() {
            Some(view) if !view.0.over.get() => {
                view.watch();
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
        view
    }

    pub(super) fn downgrade(&self) -> WeakView {
        WeakView(Rc::downgrade(&self.0))
    }

    pub(super) fn widget(&self) -> &gtk::Widget {
        self.0.picture.upcast_ref()
    }

    pub(super) fn load(&self, page: String) {
        if let Maker::Web(web) = &self.0.maker {
            web.load(page);
        }
    }

    /// Runs `script` in the page.
    pub(super) fn run(&self, script: &str) {
        self.0.maker.run(script);
    }

    /// Ends the page and what runs it.
    pub(super) fn end(&self) {
        self.0.over.set(true);
        self.0.maker.end();
    }

    /// The window left the full screen by itself (Escape): so must the page.
    pub(super) fn leave_full_screen(&self) {
        self.run("if (document.fullscreenElement) document.exitFullscreen()");
    }

    pub(super) fn connect(&self, heard: impl Fn(Heard) + 'static) {
        *self.0.heard.borrow_mut() = Some(Rc::new(heard));
    }

    fn tell(&self, what: Heard) {
        let heard = self.0.heard.borrow().clone();
        if let Some(heard) = heard.filter(|_| !self.0.over.get()) {
            heard(what);
        }
    }

    fn said(&self, said: Said) {
        let inner = &self.0;
        if inner.over.get() {
            return;
        }
        match said {
            Said::Ready => {
                inner.ready.set(Some(Instant::now()));
                tracing::info!(after_ms = inner.began.elapsed().as_millis() as u64, "the web view for the chat is there");
            }
            Said::Shows => inner.shows.set(Some(Instant::now())),
            Said::Message(text) => {
                self.note_running(&text);
                self.tell(Heard::Message(text));
            }
            Said::Link(link) => self.tell(Heard::Link(link)),
            Said::FullScreen(full) => self.tell(Heard::FullScreen(full)),
            Said::Cursor(cursor) => inner.picture.set_cursor_from_name(match cursor {
                32649 => Some("pointer"), // IDC_HAND
                32513 => Some("text"),    // IDC_IBEAM
                _ => None,
            }),
            Said::Ended if inner.shows.get().is_some() => self.tell(Heard::Ended),
            Said::Ended => self.give_up("running the page", 0, "it ended before the first picture"),
            Said::Failed(failure) => self.give_up(failure.step, failure.code, &failure.error),
        }
    }

    /// Whether the page says that the video runs.
    fn note_running(&self, text: &str) {
        if !text.starts_with("info:") {
            return;
        }
        let Some(Told::Info(report)) = told(text) else { return };
        if let Some(state) = report.state {
            let runs = state == 1;
            if self.0.runs.replace(runs) != runs {
                self.0.ran_from.set(runs.then(|| (self.0.maker.pictures(), Instant::now())));
            }
        }
    }

    /// Whether what has to come by now has come.
    fn watch(&self) {
        let inner = &self.0;
        if let Some(shows) = inner.shows.get() {
            let long = shows.elapsed();
            if (FINE_AFTER..FINE_AFTER + Duration::from_secs(1)).contains(&long) {
                capture_went_well();
            }
            if let Some((before, since)) = inner.ran_from.get()
                && since.elapsed() > MOVES_WITHIN
            {
                inner.ran_from.set(None);
                if inner.maker.pictures() == before {
                    self.give_up("pictures of the running video", 0, "none came");
                }
            }
            return;
        }
        let late = match inner.ready.get() {
            Some(ready) => ready.elapsed() > SHOWS_WITHIN,
            None => inner.began.elapsed() > STARTS_WITHIN,
        };
        if late {
            let step = match &inner.maker {
                Maker::Web(web) => web.step(),
                Maker::MadeUp(_) => "made up",
            };
            self.give_up(step, 0, "it took too long");
        }
    }

    fn give_up(&self, step: &str, code: i32, error: &str) {
        let after_ms = self.0.began.elapsed().as_millis() as u64;
        let code = format!("0x{:08X}", code as u32);
        tracing::warn!(step, code, error, after_ms, "a website's video cannot be shown in the chat; it opens in a window");
        // One that stood still while it played may do better next time.
        if self.0.shows.get().is_none() {
            FAILED.set(true);
        }
        self.tell(Heard::CannotShow);
    }

    /// The page gets the pointer while it is the page's (an advert, a
    /// question, the site's own controls). The wheel is the chat's, and the
    /// keys are our controls'.
    fn take_pointer(&self) {
        let picture = &self.0.picture;
        let send = {
            let weak = self.downgrade();
            move |what: Mouse, x: f64, y: f64| {
                if let Some(view) = weak.upgrade()
                    && let Maker::Web(web) = &view.0.maker
                {
                    web.mouse(what, view.0.picture.pixel_at(x, y));
                }
            }
        };
        let motion = gtk::EventControllerMotion::new();
        let moved = send.clone();
        motion.connect_enter(move |_, x, y| moved(Mouse::Move, x, y));
        let moved = send.clone();
        motion.connect_motion(move |_, x, y| moved(Mouse::Move, x, y));
        let left = send.clone();
        motion.connect_leave(move |_| left(Mouse::Leave, 0.0, 0.0));
        picture.add_controller(motion);

        let click = gtk::GestureClick::new();
        let pressed = send.clone();
        click.connect_pressed(move |_, _, x, y| {
            pressed(Mouse::Move, x, y);
            pressed(Mouse::Down, x, y);
        });
        let released = send.clone();
        click.connect_released(move |_, _, x, y| released(Mouse::Up, x, y));
        // It moved far off, or became a drag of the corner's: not a click.
        let far = send.clone();
        click.connect_unpaired_release(move |_, x, y, _, _| far(Mouse::Up, x, y));
        click.connect_cancel(move |_, _| {
            send(Mouse::Up, -1.0, -1.0);
            send(Mouse::Leave, 0.0, 0.0);
        });
        picture.add_controller(click);
    }
}

mod made_up {
    //! A video of our own in place of the web view's (`KUBECORD_WEB_PICTURES`).
    //! It answers our controls as YouTube's player does.

    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use crate::platform::Said;
    use crate::web_picture::{self, Event, Size, Source, WebPicture};

    const FRAME: Duration = Duration::from_millis(16);
    const LENGTH: f64 = 60.0;

    /// Where the video is: at this second since then; stopped without a time.
    type Clock = Arc<Mutex<(f64, Option<Instant>)>>;

    fn now(clock: &Clock) -> (f64, bool) {
        let (at, since) = *clock.lock().unwrap_or_else(PoisonError::into_inner);
        let at = (at + since.map_or(0.0, |since| since.elapsed().as_secs_f64())).min(LENGTH);
        (at, since.is_some())
    }

    pub(super) struct MadeUp {
        events: Sender<Event>,
        clock: Clock,
        over: Arc<AtomicBool>,
        pictures: Arc<AtomicU32>,
    }

    impl MadeUp {
        pub(super) fn start(picture: &WebPicture, tell: async_channel::Sender<Said>, none: bool) -> Self {
            let (events, waiting) = channel();
            let drawn = events.clone();
            let feed = picture.feed(move || _ = drawn.send(Event::Drawn));
            let clock: Clock = Arc::new(Mutex::new((0.0, Some(Instant::now()))));
            let (over, pictures) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
            let (time, count, shows) = (clock.clone(), pictures.clone(), tell.clone());
            std::thread::spawn(move || {
                let mut source = Bars { clock: time, size: (640, 360) };
                let copied = web_picture::copy(&mut source, &waiting, &feed, |counts| {
                    count.store(counts.arrived, Ordering::Relaxed);
                    if counts.copied == 1 {
                        let _ = shows.try_send(Said::Shows);
                    }
                    if counts.copied % 120 == 0 {
                        eprintln!("demo: made-up pictures {counts:?}");
                    }
                });
                eprintln!("demo: made-up pictures ended {copied:?}");
            });
            let (time, ended, arrives) = (clock.clone(), over.clone(), events.clone());
            std::thread::spawn(move || {
                let _ = tell.try_send(Said::Ready);
                let mut frame = 0u32;
                while !ended.load(Ordering::Relaxed) {
                    std::thread::sleep(FRAME);
                    let (at, runs) = now(&time);
                    if runs && !none {
                        let _ = arrives.send(Event::Arrived);
                    }
                    frame += 1;
                    if frame.is_multiple_of(15) {
                        let state = if at >= LENGTH { 0 } else if runs { 1 } else { 2 };
                        let said = format!(r#"info:{{"state":{state},"at":{at:.2},"duration":{LENGTH},"live":false}}"#);
                        let _ = tell.try_send(Said::Message(said));
                    }
                }
            });
            Self { events, clock, over, pictures }
        }

        pub(super) fn run(&self, script: &str) {
            let (at, runs) = now(&self.clock);
            let place = match script {
                _ if script.contains("pauseVideo") => (at, None),
                _ if script.contains("playVideo") => (at, Some(Instant::now())),
                _ if script.contains("seekTo") => {
                    let to = script.split_once("args: [").and_then(|(_, rest)| rest.split(',').next()?.parse().ok());
                    (to.unwrap_or(at), runs.then(Instant::now))
                }
                _ => return,
            };
            *self.clock.lock().unwrap_or_else(PoisonError::into_inner) = place;
            let _ = self.events.send(Event::Arrived);
        }

        pub(super) fn resize(&self, size: Size) {
            eprintln!("demo: made-up pictures get {size:?}");
            let _ = self.events.send(Event::Size(size.width, size.height));
        }

        pub(super) fn pictures(&self) -> u32 {
            self.pictures.load(Ordering::Relaxed)
        }

        pub(super) fn end(&self) {
            self.over.store(true, Ordering::Relaxed);
            let _ = self.events.send(Event::End);
        }
    }

    /// Bars of colour with a white line that moves once across in ten
    /// seconds, and a border: what is cut off or stretched shows.
    struct Bars {
        clock: Clock,
        size: (u32, u32),
    }

    impl Source for Bars {
        type Error = &'static str;

        fn newest(&mut self) -> Result<bool, Self::Error> {
            Ok(true)
        }

        fn read(&mut self) -> Result<(gtk::gdk::Texture, bool), Self::Error> {
            const COLOURS: [[u8; 4]; 6] = [
                [40, 40, 200, 255],
                [30, 140, 230, 255],
                [50, 200, 220, 255],
                [80, 170, 60, 255],
                [190, 110, 40, 255],
                [160, 60, 140, 255],
            ];
            let (width, height) = (self.size.0 as usize, self.size.1 as usize);
            let line = ((now(&self.clock).0 / 10.0).fract() * width as f64) as usize;
            let mut row = Vec::with_capacity(width * 4);
            for x in 0..width {
                let white = x.abs_diff(line) < 4 || x < 3 || x + 3 >= width;
                row.extend(if white { [255; 4] } else { COLOURS[x * COLOURS.len() / width] });
            }
            let mut pixels = row.repeat(height);
            let edge = (width * 4 * 3).min(pixels.len());
            let end = pixels.len() - edge;
            pixels[..edge].fill(255);
            pixels[end..].fill(255);
            web_picture::picture(&pixels, width * 4, self.size.0, self.size.1).ok_or("no picture")
        }

        fn resize(&mut self, width: u32, height: u32) -> Result<(), Self::Error> {
            self.size = (width, height);
            Ok(())
        }
    }
}
