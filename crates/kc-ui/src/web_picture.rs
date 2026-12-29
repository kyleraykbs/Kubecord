//! Pictures that something outside GTK makes (on Windows the web view of a
//! website's video), shown as a widget of their own.
//!
//! [`copy`] runs on a thread of its own and takes them from a [`Source`].
//! It always holds on to the newest, but brings it into memory only once
//! GTK has drawn the one before: a chat that is scrolled away or a window
//! that is minimized costs next to nothing. The last picture is never the
//! one left out, so a paused video shows where it stopped.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene};

/// A picture nobody has drawn is replaced this often, so that not a very old
/// one shows first.
const STALE: Duration = Duration::from_millis(500);
/// A new size is passed on once it stays for this long.
const SETTLED: Duration = Duration::from_millis(120);
/// The most pixels asked for (2560x1440). GTK hands each picture to the
/// graphics card within the window's own thread.
const MOST_PIXELS: f64 = 2560.0 * 1440.0;

/// How large the pictures should be, in pixels, and how many of them one of
/// the interface's is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

impl Size {
    fn of((width, height): (i32, i32), scale: f64) -> Self {
        let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let scale = scale.min((MOST_PIXELS / (width * height)).sqrt());
        let pixels = |side: f64| (side * scale).round().max(1.0) as u32;
        Self { width: pixels(width), height: pixels(height), scale }
    }
}

glib::wrapper! {
    pub struct WebPicture(ObjectSubclass<imp::WebPicture>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct WebPicture {
        pub shown: RefCell<Option<gdk::Texture>>,
        pub feed: RefCell<Option<Feed>>,
        pub resized: RefCell<Option<Box<dyn Fn(Size)>>>,
        /// The size last passed on.
        pub size: Cell<Option<Size>>,
        pub later: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WebPicture {
        const NAME: &'static str = "KcWebPicture";
        type Type = super::WebPicture;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for WebPicture {
        fn dispose(&self) {
            if let Some(later) = self.later.take() {
                later.remove();
            }
        }
    }

    impl WidgetImpl for WebPicture {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            // As large as it is given: never its picture's own size.
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            self.obj().size_changed();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            snapshot.append_color(&gdk::RGBA::BLACK, &graphene::Rect::new(0.0, 0.0, width, height));
            if let Some(shown) = &*self.shown.borrow() {
                // Just after a new size the picture still has the old one.
                let fit = (width / shown.width() as f32).min(height / shown.height() as f32);
                let (across, down) = (shown.width() as f32 * fit, shown.height() as f32 * fit);
                let place = graphene::Rect::new((width - across) / 2.0, (height - down) / 2.0, across, down);
                snapshot.append_texture(shown, &place);
            }
            if let Some(feed) = &*self.feed.borrow() {
                feed.drawn();
            }
            // Moved to a screen of another scale.
            widget.size_changed();
        }
    }
}

impl WebPicture {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Where its pictures go in. `drawn` runs, on the window's thread, each
    /// time one was drawn and another is welcome.
    pub(crate) fn feed(&self, drawn: impl Fn() + Send + Sync + 'static) -> Feed {
        let feed = Feed(Arc::new(Shared {
            picture: self.downgrade().into(),
            next: Mutex::new(None),
            waits: AtomicBool::new(false),
            drawn: Box::new(drawn),
        }));
        *self.imp().feed.borrow_mut() = Some(feed.clone());
        feed
    }

    /// `resized` hears how large the pictures should be: at once, and
    /// whenever that has changed and settled.
    pub(crate) fn connect_resized(&self, resized: impl Fn(Size) + 'static) {
        *self.imp().resized.borrow_mut() = Some(Box::new(resized));
        self.imp().size.set(None);
        self.size_changed();
    }

    fn wanted(&self) -> Option<Size> {
        let scale = self.native()?.surface()?.scale() * crate::interface_size::scale();
        (self.width() > 0 && self.height() > 0).then(|| Size::of((self.width(), self.height()), scale))
    }

    fn size_changed(&self) {
        let imp = self.imp();
        let Some(wanted) = self.wanted().filter(|wanted| imp.size.get() != Some(*wanted)) else { return };
        if imp.size.get().is_none() {
            return self.pass_on(wanted);
        }
        if imp.later.borrow().is_some() {
            return;
        }
        let weak = self.downgrade();
        let (last, since) = (Cell::new(wanted), Cell::new(Instant::now()));
        *imp.later.borrow_mut() = Some(glib::timeout_add_local(Duration::from_millis(40), move || {
            let Some(picture) = weak.upgrade() else { return glib::ControlFlow::Break };
            if let Some(now) = picture.wanted()
                && last.replace(now) != now
            {
                since.set(Instant::now());
            }
            if since.get().elapsed() < SETTLED {
                return glib::ControlFlow::Continue;
            }
            picture.imp().later.take();
            picture.pass_on(last.get());
            glib::ControlFlow::Break
        }));
    }

    fn pass_on(&self, size: Size) {
        if let Some(resized) = &*self.imp().resized.borrow()
            && self.imp().size.replace(Some(size)) != Some(size)
        {
            resized(size);
        }
    }

    /// A place in the widget as one in the pictures asked for.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn pixel_at(&self, x: f64, y: f64) -> (i32, i32) {
        let Some(size) = self.imp().size.get() else { return (0, 0) };
        let along = |at: f64, own: i32, pixels: u32| (at * f64::from(pixels) / f64::from(own.max(1))).round() as i32;
        (along(x, self.width(), size.width), along(y, self.height(), size.height))
    }
}

/// Hands pictures from any thread to a [`WebPicture`].
#[derive(Clone)]
pub struct Feed(Arc<Shared>);

struct Shared {
    picture: glib::SendWeakRef<WebPicture>,
    /// On its way to the widget.
    next: Mutex<Option<gdk::Texture>>,
    /// One is there that has not been drawn.
    waits: AtomicBool,
    drawn: Box<dyn Fn() + Send + Sync>,
}

impl Feed {
    /// Whether the last picture was drawn (or there was none).
    fn wants(&self) -> bool {
        !self.0.waits.load(Ordering::Acquire)
    }

    /// Shows `picture`, in place of any that was not drawn yet.
    fn put(&self, picture: gdk::Texture) {
        self.0.waits.store(true, Ordering::Release);
        let before = self.0.next.lock().unwrap_or_else(PoisonError::into_inner).replace(picture);
        if before.is_some() {
            return;
        }
        let shared = self.0.clone();
        // Before frames: it is for the very next one.
        glib::idle_add_full(glib::Priority::DEFAULT, move || {
            let next = shared.next.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let (Some(widget), Some(next)) = (shared.picture.upgrade(), next) {
                widget.imp().shown.replace(Some(next));
                widget.queue_draw();
            }
            glib::ControlFlow::Break
        });
    }

    fn drawn(&self) {
        // Not for one that is still on its way.
        let on_its_way = self.0.next.lock().unwrap_or_else(PoisonError::into_inner).is_some();
        if !on_its_way && self.0.waits.swap(false, Ordering::AcqRel) {
            (self.0.drawn)();
        }
    }
}

/// What makes the pictures.
pub(crate) trait Source {
    type Error;
    /// Holds on to the newest picture made since the last time, if any.
    fn newest(&mut self) -> Result<bool, Self::Error>;
    /// The picture held, in memory (see [`picture`]).
    fn read(&mut self) -> Result<(gdk::Texture, bool), Self::Error>;
    /// The pictures get another size.
    fn resize(&mut self, width: u32, height: u32) -> Result<(), Self::Error>;
}

pub(crate) enum Event {
    /// There are new pictures.
    Arrived,
    /// The widget has drawn the last one.
    Drawn,
    Size(u32, u32),
    End,
}

/// What came through, for the log.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Counts {
    pub arrived: u32,
    pub copied: u32,
    /// Of the last picture.
    pub size: (i32, i32),
    /// It has one colour only.
    pub plain: bool,
    pub copy: Duration,
    pub longest_copy: Duration,
    pub all_copies: Duration,
}

/// Brings pictures from `source` to `feed` until told to end. `count` hears
/// of each one that was copied.
pub(crate) fn copy<S: Source>(
    source: &mut S,
    events: &Receiver<Event>,
    feed: &Feed,
    mut count: impl FnMut(&Counts),
) -> Result<(), S::Error> {
    let mut counts = Counts::default();
    let mut fresh = false;
    let mut copied: Option<Instant> = None;
    loop {
        let first = if fresh {
            match events.recv_timeout(STALE) {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else {
            match events.recv() {
                Ok(event) => Some(event),
                Err(_) => return Ok(()),
            }
        };
        let (mut arrived, mut size) = (false, None);
        for event in first.into_iter().chain(events.try_iter()) {
            match event {
                Event::Arrived => arrived = true,
                Event::Drawn => {}
                Event::Size(width, height) => size = Some((width, height)),
                Event::End => return Ok(()),
            }
        }
        if arrived && source.newest()? {
            counts.arrived += 1;
            fresh = true;
        }
        if let Some((width, height)) = size {
            source.resize(width, height)?;
        }
        if fresh && (feed.wants() || copied.is_none_or(|at| at.elapsed() >= STALE)) {
            let began = Instant::now();
            let (picture, plain) = source.read()?;
            counts.copy = began.elapsed();
            counts.longest_copy = counts.longest_copy.max(counts.copy);
            counts.all_copies += counts.copy;
            counts.copied += 1;
            counts.size = (picture.width(), picture.height());
            counts.plain = plain;
            feed.put(picture);
            fresh = false;
            copied = Some(began);
            count(&counts);
        }
    }
}

/// A picture of BGRA pixels, `stride` bytes from row to row, and whether it
/// has one colour only. Nothing if `pixels` is too short for it.
pub(crate) fn picture(pixels: &[u8], stride: usize, width: u32, height: u32) -> Option<(gdk::Texture, bool)> {
    let (row, rows) = (width as usize * 4, height as usize);
    if row == 0 || rows == 0 || stride < row || pixels.len() < stride * (rows - 1) + row {
        return None;
    }
    let mut own = Vec::with_capacity(row * rows);
    for line in pixels.chunks(stride).take(rows) {
        own.extend_from_slice(&line[..row]);
    }
    let samples = own.len() / 4;
    let first = &own[..3];
    let plain = (0..samples).step_by((samples / 997).max(1)).all(|at| own[at * 4..][..3] == *first);
    let bytes = glib::Bytes::from_owned(own);
    let format = gdk::MemoryFormat::B8g8r8a8Premultiplied;
    Some((gdk::MemoryTexture::new(width as i32, height as i32, format, &bytes, row).upcast(), plain))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Sender, channel};

    use super::*;

    /// Pictures of one colour whose blue is their number.
    #[derive(Default)]
    struct MadeUp {
        made: Arc<Mutex<Vec<u8>>>,
        held: u8,
        size: (u32, u32),
        read: Arc<Mutex<Vec<u8>>>,
        broken: Arc<AtomicBool>,
    }

    impl Source for MadeUp {
        type Error = &'static str;

        fn newest(&mut self) -> Result<bool, Self::Error> {
            if self.broken.load(Ordering::Relaxed) {
                return Err("broken");
            }
            let last = self.made.lock().unwrap().drain(..).next_back();
            self.held = last.unwrap_or(self.held);
            Ok(last.is_some())
        }

        fn read(&mut self) -> Result<(gdk::Texture, bool), Self::Error> {
            self.read.lock().unwrap().push(self.held);
            let (width, height) = self.size;
            // Rows longer than the picture, as a graphics card has them.
            let stride = width as usize * 4 + 64;
            let pixels = [self.held, 0, 200, 255].repeat(stride / 4 * height as usize);
            picture(&pixels, stride, width, height).ok_or("no picture")
        }

        fn resize(&mut self, width: u32, height: u32) -> Result<(), Self::Error> {
            self.size = (width, height);
            Ok(())
        }
    }

    struct Playing {
        window: gtk::Window,
        picture: WebPicture,
        events: Sender<Event>,
        made: Arc<Mutex<Vec<u8>>>,
        read: Arc<Mutex<Vec<u8>>>,
        broken: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<Result<(), &'static str>>>,
    }

    impl Playing {
        fn new() -> Self {
            let picture = WebPicture::new();
            // Sized by itself: not every window follows a new default size.
            picture.set_halign(gtk::Align::Start);
            picture.set_valign(gtk::Align::Start);
            picture.set_size_request(160, 90);
            let window = gtk::Window::builder().default_width(320).default_height(180).child(&picture).build();
            window.present();
            let (events, waiting) = channel();
            let told = events.clone();
            let feed = picture.feed(move || _ = told.send(Event::Drawn));
            let sized = events.clone();
            picture.connect_resized(move |size| _ = sized.send(Event::Size(size.width, size.height)));
            let mut source = MadeUp { size: (32, 18), ..MadeUp::default() };
            let (made, read, broken) = (source.made.clone(), source.read.clone(), source.broken.clone());
            let thread = std::thread::spawn(move || copy(&mut source, &waiting, &feed, |_| {}));
            let playing = Self { window, picture, events, made, read, broken, thread: Some(thread) };
            wait(|| playing.picture.imp().size.get().is_some());
            playing
        }

        fn make(&self, number: u8) {
            self.made.lock().unwrap().push(number);
            self.events.send(Event::Arrived).unwrap();
        }

        /// The number of the picture on show.
        fn shown(&self) -> Option<u8> {
            let shown = self.picture.imp().shown.borrow();
            let mut pixels = gdk::TextureDownloader::new(shown.as_ref()?);
            pixels.set_format(gdk::MemoryFormat::B8g8r8a8Premultiplied);
            Some(pixels.download_bytes().0[0])
        }

        fn end(mut self) -> Result<(), &'static str> {
            let _ = self.events.send(Event::End);
            let ended = self.thread.take().unwrap().join().unwrap();
            self.window.destroy();
            ended
        }
    }

    fn wait(until: impl Fn() -> bool) -> bool {
        let ticking = glib::timeout_add_local(Duration::from_millis(5), || glib::ControlFlow::Continue);
        let began = Instant::now();
        while !until() && began.elapsed() < Duration::from_secs(120) {
            glib::MainContext::default().iteration(true);
        }
        ticking.remove();
        until()
    }

    fn run_for(time: Duration) {
        let began = Instant::now();
        wait(|| began.elapsed() > time);
    }

    #[gtk::test]
    fn pictures_come_in_order_and_the_last_one_stays() {
        if !gtk::is_initialized() {
            return;
        }
        let playing = Playing::new();
        for number in 1..=60 {
            playing.make(number);
            run_for(Duration::from_millis(4));
            // A slow computer may skip some, but not all of them.
            if number % 10 == 0 {
                assert!(wait(|| playing.shown() == Some(number)), "{number}: {:?}", playing.shown());
            }
        }
        assert!(wait(|| playing.shown() == Some(60)), "{:?}", playing.shown());
        let read = playing.read.lock().unwrap().clone();
        assert!(read.is_sorted(), "{read:?}");
        assert!(read.len() > 5, "{read:?}");
        assert_eq!(playing.end(), Ok(()));
    }

    #[gtk::test]
    fn pictures_nobody_sees_are_not_copied() {
        if !gtk::is_initialized() {
            return;
        }
        let playing = Playing::new();
        // As under the still, or in a chat scrolled away: not drawn.
        playing.picture.set_opacity(0.0);
        crate::steady::run(100);
        let began = Instant::now();
        for number in 1..=100 {
            playing.make(number);
            run_for(Duration::from_millis(10));
        }
        wait(|| !playing.read.lock().unwrap().is_empty());
        let most = 3 + (began.elapsed().as_millis() / STALE.as_millis()) as usize;
        let read = playing.read.lock().unwrap().len();
        assert!((1..=most).contains(&read), "{read}, at most {most}");
        playing.picture.set_opacity(1.0);
        assert!(wait(|| playing.shown() == Some(100)), "{:?}", playing.shown());
        assert_eq!(playing.end(), Ok(()));
    }

    #[gtk::test]
    fn another_size_is_asked_for_once_it_settles() {
        if !gtk::is_initialized() {
            return;
        }
        let playing = Playing::new();
        playing.make(1);
        assert!(wait(|| playing.shown() == Some(1)));
        let before = playing.picture.imp().size.get().unwrap();
        playing.picture.set_size_request(200, 100);
        assert!(wait(|| playing.picture.imp().size.get() != Some(before)));
        let size = playing.picture.imp().size.get().unwrap();
        playing.make(2);
        assert!(wait(|| playing.shown() == Some(2)));
        let shown = playing.picture.imp().shown.borrow().clone().unwrap();
        assert_eq!((shown.width() as u32, shown.height() as u32), (size.width, size.height));
        assert_eq!(playing.picture.pixel_at(f64::from(playing.picture.width()), 0.0), (size.width as i32, 0));
        assert_eq!(playing.end(), Ok(()));
    }

    #[gtk::test]
    fn it_ends_when_told_when_broken_and_without_its_widget() {
        if !gtk::is_initialized() {
            return;
        }
        assert_eq!(Playing::new().end(), Ok(()));
        let playing = Playing::new();
        playing.broken.store(true, Ordering::Relaxed);
        playing.make(1);
        wait(|| playing.thread.as_ref().is_some_and(|thread| thread.is_finished()));
        assert_eq!(playing.end(), Err("broken"));
        // Pictures that still come after the widget has gone.
        let mut playing = Playing::new();
        playing.window.destroy();
        playing.picture = WebPicture::new();
        playing.make(1);
        run_for(Duration::from_millis(50));
        assert_eq!(playing.end(), Ok(()));
    }

    #[test]
    fn full_screens_are_asked_for_smaller() {
        assert_eq!(Size::of((420, 236), 1.5), Size { width: 630, height: 354, scale: 1.5 });
        let full = Size::of((2560, 1440), 1.5);
        assert_eq!((full.width, full.height), (2560, 1440));
        assert_eq!(Size::of((0, 10), 0.0), Size { width: 1, height: 10, scale: 1.0 });
    }

    #[test]
    fn short_or_empty_pictures_are_none() {
        assert!(picture(&[0; 15], 8, 2, 2).is_none());
        assert!(picture(&[], 0, 0, 0).is_none());
        assert!(picture(&[0; 16], 4, 2, 2).is_none());
        // The last row may end at the picture's edge.
        assert!(picture(&[7; 20], 12, 2, 2).is_some_and(|(_, plain)| plain));
        assert!(picture(&[0, 0, 0, 0, 9, 0, 0, 0], 8, 2, 1).is_some_and(|(_, plain)| !plain));
    }
}
