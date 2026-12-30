//! Inline playback of GIF-style videos (Discord's `gifv` embeds, which
//! providers such as Tenor and Klipy serve as short MP4s): muted, looping,
//! and running only while visible in a focused window.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::{Rc, Weak};

use gstreamer as gst;
use gstreamer::prelude::*;
use gtk::gdk;
use gtk::prelude::*;

use crate::shell::AppState;

/// Loads what plays a GIF or a video, for a thread at the start: the first one
/// in a chat held the window for up to 0.9 s while it was read from the disk.
#[cfg(not(windows))]
pub(crate) fn warm() {
    if kc_media::init().is_err() {
        return;
    }
    const PARTS: [&str; 12] = [
        "playbin", "uridecodebin", "decodebin", "typefind", "filesrc", "qtdemux", "matroskademux", "h264parse",
        "avdec_h264", "videoconvert", "autoaudiosink", "gtk4paintablesink",
    ];
    for part in PARTS {
        // Only its plugin: an element of GTK's is made on GTK's thread.
        let _ = gst::ElementFactory::find(part).map(|part| part.load());
    }
}

/// A muted, looping playbin that renders into a `GdkPaintable`.
pub(crate) struct LoopingVideo {
    pipeline: gst::Bin,
    _watch: gst::bus::BusWatchGuard,
    playing: Rc<Cell<bool>>,
    /// Its first picture is there: it can be played and paused.
    ready: Rc<Cell<bool>>,
    failed: Rc<Cell<bool>>,
}

impl LoopingVideo {
    /// Builds a paused pipeline for a local video file. `on_ready` runs once,
    /// on the GTK thread, when the first frame has been decoded; until then
    /// the paintable is empty, so callers keep showing a still.
    pub(crate) fn new(
        path: &Path,
        on_ready: impl FnOnce(gdk::Paintable) + 'static,
    ) -> Option<Rc<Self>> {
        kc_media::init().ok()?;
        let sink = gst::ElementFactory::make("gtk4paintablesink")
            .build()
            .ok()?;
        crate::live::prepare_sink(&sink);
        let paintable = sink.property::<gdk::Paintable>("paintable");
        let uri = glib::filename_to_uri(path, None).ok()?;
        let pipeline = gst::ElementFactory::make("playbin")
            .property("uri", uri.as_str())
            .property("video-sink", &sink)
            .property("mute", true)
            .build()
            .ok()?
            .downcast::<gst::Bin>()
            .ok()?;
        // Video only: no audio decoding and no subtitle parsing. On the
        // processor: these are small, and with many in a chat each would hold
        // a decoder and pictures on the graphics card.
        pipeline.set_property_from_str("flags", "video+force-sw-decoders");
        kc_media::decode_safely(&pipeline);

        let failed = Rc::new(Cell::new(false));
        let weak = pipeline.downgrade();
        let mut on_ready = Some(on_ready);
        let failed_flag = failed.clone();
        let (ready, playing) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (is_ready, is_wanted) = (ready.clone(), playing.clone());
        let watch = pipeline
            .bus()?
            .add_watch_local(move |_, message| {
                let Some(pipeline) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                match message.view() {
                    gst::MessageView::AsyncDone(_) => {
                        if !is_ready.replace(true) && is_wanted.get() {
                            let _ = pipeline.set_state(gst::State::Playing);
                        }
                        if let Some(ready) = on_ready.take() {
                            tracing::debug!("gif first frame ready");
                            ready(paintable.clone());
                        }
                    }
                    gst::MessageView::Eos(_) => {
                        // Loop: back to the start without leaving PLAYING.
                        let _ = pipeline.seek_simple(
                            gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
                            gst::ClockTime::ZERO,
                        );
                    }
                    gst::MessageView::Error(error) => {
                        tracing::debug!(error = %error.error(), "gif playback failed");
                        failed_flag.set(true);
                        crate::media_stream::stop(pipeline);
                    }
                    _ => {}
                }
                glib::ControlFlow::Continue
            })
            .ok()?;

        // Preroll so the first frame is ready before the video is shown.
        pipeline.set_state(gst::State::Paused).ok()?;
        Some(Rc::new(Self {
            pipeline,
            _watch: watch,
            playing,
            ready,
            failed,
        }))
    }

    fn set_playing(&self, playing: bool) {
        if self.failed.get() || self.playing.replace(playing) == playing {
            return;
        }
        // Its sink is being started on another thread, which waits for this
        // one: see `media_stream::stop`. It plays once it is ready.
        if !self.ready.get() {
            return;
        }
        let state = if playing {
            gst::State::Playing
        } else {
            gst::State::Paused
        };
        tracing::debug!(playing, "gif playback state");
        let _ = self.pipeline.set_state(state);
    }
}

impl Drop for LoopingVideo {
    fn drop(&mut self) {
        crate::media_stream::stop(self.pipeline.clone());
    }
}

/// How far from the view a GIF is loaded, and let go again, in heights of the
/// view.
const LOAD_AWAY: f32 = 0.5;
const UNLOAD_AWAY: f32 = 1.5;
/// How many are loaded at most, those nearest the view. Each takes about 10 MB
/// and several threads, playing or not.
const MOST_LOADED: usize = 16;

/// A GIF that is a video, in a picture. Its video is there only near the view;
/// farther away the picture has the still again.
pub(crate) struct GifVideo {
    picture: glib::WeakRef<gtk::Picture>,
    path: std::path::PathBuf,
    still: RefCell<Option<gdk::Paintable>>,
    video: RefCell<Option<Rc<LoopingVideo>>>,
}

impl GifVideo {
    pub(crate) fn is_loaded(&self) -> bool {
        self.video.borrow().is_some()
    }

    fn load(self: &Rc<Self>, app: &Rc<AppState>) {
        let weak = Rc::downgrade(self);
        let video = LoopingVideo::new(&self.path, move |paintable| {
            if let Some(gif) = weak.upgrade()
                && let Some(picture) = gif.picture.upgrade()
            {
                gif.still.replace(picture.paintable());
                picture.set_paintable(Some(&paintable));
            }
        });
        if video.is_none() {
            // It will not play the next time either.
            tracing::debug!("gif playback unavailable; showing the still");
            app.players.borrow_mut().retain(|gif| !std::ptr::eq(gif.as_ptr(), Rc::as_ptr(self)));
        }
        self.video.replace(video);
    }

    fn unload(&self) {
        let Some(video) = self.video.take() else { return };
        if let Some(still) = self.still.take()
            && let Some(picture) = self.picture.upgrade()
        {
            picture.set_paintable(Some(&still));
        }
        drop(video);
    }
}

/// The same for a picture in a message: far from the view it shows nothing
/// (its place keeps its size), and it is loaded again on the way back.
const LOAD_PICTURE_AWAY: f32 = 1.5;
const UNLOAD_PICTURE_AWAY: f32 = 3.0;
/// How often those are looked at, and how many are loaded again each time.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_millis(100);
const PICTURES_AT_ONCE: usize = 4;

pub(crate) struct FarPicture {
    picture: glib::WeakRef<gtk::Picture>,
    load: Box<dyn Fn(&gtk::Picture)>,
    gone: Cell<bool>,
}

/// How far `widget` is from the view of the scrolled window it is in, in
/// heights of that view: 0 when some of it shows, `None` when it is not up.
fn screens_away(widget: &gtk::Widget) -> Option<f32> {
    if !widget.is_mapped() {
        return None;
    }
    let Some(scroller) = widget.ancestor(gtk::ScrolledWindow::static_type()) else {
        return Some(0.0);
    };
    let bounds = widget.compute_bounds(&scroller)?;
    let away = |start: f32, length: f32, view: f32| (start - view).max(-(start + length)).max(0.0) / view.max(1.0);
    let across = away(bounds.x(), bounds.width(), scroller.width() as f32);
    let down = away(bounds.y(), bounds.height(), scroller.height() as f32);
    let most = across.max(down);
    // Just touching the edge is not showing.
    Some(if most == 0.0 && !on_screen(widget) { f32::EPSILON } else { most })
}

/// Whether `widget` intersects the viewport of the scrolled window it is in.
/// Widgets outside any scrolled window count as visible while mapped.
pub(crate) fn on_screen(widget: &gtk::Widget) -> bool {
    if !widget.is_mapped() {
        return false;
    }
    let Some(scroller) = widget.ancestor(gtk::ScrolledWindow::static_type()) else {
        return true;
    };
    let Some(bounds) = widget.compute_bounds(&scroller) else {
        return false;
    };
    bounds.y() + bounds.height() > 0.0
        && bounds.y() < scroller.height() as f32
        && bounds.x() + bounds.width() > 0.0
        && bounds.x() < scroller.width() as f32
}

impl AppState {
    /// Plays the video at `path` in `picture` while that is on screen. It is
    /// loaded only near there (see [`GifVideo`]).
    pub(crate) fn register_gif(self: &Rc<Self>, picture: &gtk::Picture, path: std::path::PathBuf) {
        let gif = Rc::new(GifVideo {
            picture: picture.downgrade(),
            path,
            still: RefCell::default(),
            video: RefCell::default(),
        });
        self.players.borrow_mut().push(Rc::downgrade(&gif));
        // The picture owns it: gone with it.
        picture.connect_unrealize(move |_| gif.unload());
        let app = Rc::downgrade(self);
        picture.connect_map(move |_| queue_update(&app));
        let app = Rc::downgrade(self);
        picture.connect_unmap(move |_| queue_update(&app));
        self.watch_scroller(picture.upcast_ref());
        self.queue_players_update();
    }

    /// Fills `picture` with `load`, now and whenever it comes near the view
    /// again after it was let go of.
    pub(crate) fn load_near(self: &Rc<Self>, picture: &gtk::Picture, load: impl Fn(&gtk::Picture) + 'static) {
        load(picture);
        let far = Rc::new(FarPicture { picture: picture.downgrade(), load: Box::new(load), gone: Cell::new(false) });
        self.far_pictures.borrow_mut().push(Rc::downgrade(&far));
        let app = Rc::downgrade(self);
        picture.connect_map(move |picture| {
            if let Some(app) = app.upgrade() {
                app.watch_scroller(picture.upcast_ref());
            }
        });
        // The picture owns it: gone with it.
        picture.connect_destroy(move |_| {
            let _ = &far;
        });
    }

    /// For the demo `wander`: how many views away each picture of a message
    /// is, `-` for one let go of, `?` for one that shows nothing though it
    /// was not.
    pub(crate) fn far_pictures_line(&self) -> String {
        let pictures = self.far_pictures.borrow();
        let each = pictures.iter().filter_map(std::rc::Weak::upgrade).filter_map(|far| {
            let picture = far.picture.upgrade()?;
            let mark = if far.gone.get() { "-" } else if picture.paintable().is_none() { "?" } else { "" };
            Some(screens_away(picture.upcast_ref()).map_or_else(|| format!("{mark}unmapped"), |away| format!("{mark}{away:.1}")))
        });
        each.collect::<Vec<_>>().join(" ")
    }

    fn update_pictures(self: &Rc<Self>) {
        if self.far_pictures.borrow().is_empty() || self.pictures_looked_at.replace(true) {
            return;
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(LOOK_EVERY, move || {
            let Some(app) = app.upgrade() else { return };
            app.pictures_looked_at.set(false);
            let mut back = Vec::new();
            app.far_pictures.borrow_mut().retain(|far| {
                let Some(far) = far.upgrade() else { return false };
                let Some(picture) = far.picture.upgrade() else { return false };
                // Not up (another page shows): as it is.
                let Some(away) = screens_away(picture.upcast_ref()) else { return true };
                if far.gone.get() {
                    if away <= LOAD_PICTURE_AWAY {
                        back.push((away, far, picture));
                    }
                } else if away > UNLOAD_PICTURE_AWAY && picture.paintable().is_some() {
                    far.gone.set(true);
                    crate::animation::let_go(&picture);
                    picture.set_paintable(gdk::Paintable::NONE);
                }
                true
            });
            back.sort_by(|a, b| a.0.total_cmp(&b.0));
            if back.len() > PICTURES_AT_ONCE {
                app.queue_players_update();
            }
            for (_, far, picture) in back.into_iter().take(PICTURES_AT_ONCE) {
                far.gone.set(false);
                (far.load)(&picture);
            }
        });
    }

    /// Re-checks which players are on screen whenever the scrolled window
    /// holding `widget` scrolls (the GIF picker's grid, not only the chat):
    /// a GIF scrolled into view starts, one scrolled away stops.
    fn watch_scroller(self: &Rc<Self>, widget: &gtk::Widget) {
        let Some(scroller) = widget
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
        else {
            return;
        };
        // Once per scroller.
        if scroller.has_css_class("kc-watched-players") {
            return;
        }
        scroller.add_css_class("kc-watched-players");
        for adjustment in [scroller.vadjustment(), scroller.hadjustment()] {
            let app = Rc::downgrade(self);
            adjustment.connect_value_changed(move |_| queue_update(&app));
            let app = Rc::downgrade(self);
            adjustment.connect_changed(move |_| queue_update(&app));
        }
    }

    /// Re-evaluates which players should run, on the next idle.
    pub(crate) fn queue_players_update(self: &Rc<Self>) {
        queue_update(&Rc::downgrade(self));
    }

    fn update_players(self: &Rc<Self>) {
        // Unfocused windows pause looping videos too, unless the setting keeps
        // GIF-style media running.
        let active = crate::animation::app_focused() || crate::animation::animate_unfocused();
        self.update_pictures();
        let mut gifs: Vec<(f32, Rc<GifVideo>)> = Vec::new();
        self.players.borrow_mut().retain(|gif| {
            let Some(gif) = gif.upgrade() else { return false };
            let Some(picture) = gif.picture.upgrade() else { return false };
            gifs.push((screens_away(picture.upcast_ref()).unwrap_or(f32::MAX), gif));
            true
        });
        gifs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut room, mut started) = (MOST_LOADED, false);
        for (away, gif) in &gifs {
            let loaded = gif.video.borrow().is_some();
            // Loaded a little before it is seen, and kept a little longer, so
            // scrolling to and fro does not load it over and over.
            if room == 0 || *away > if loaded { UNLOAD_AWAY } else { LOAD_AWAY } {
                gif.unload();
                continue;
            }
            room -= 1;
            if !loaded {
                // One a frame.
                if started {
                    self.queue_players_update();
                    break;
                }
                gif.load(self);
                started = true;
            }
            if let Some(video) = &*gif.video.borrow() {
                video.set_playing(active && *away <= 0.0);
            }
        }
    }
}

fn queue_update(app: &Weak<AppState>) {
    let Some(app) = app.upgrade() else {
        return;
    };
    if app.players_update_queued.replace(true) {
        return;
    }
    // Positions mean something only once layout has run, and GTK applies a new
    // widget's allocation -- or a scroll -- only at the next frame's layout. A
    // plain idle can run before that frame and measure stale positions (a GIF
    // just sent, still below the bottom until the list scrolls to it), leaving
    // it paused until a scroll asked again. So wait for the next frame and
    // measure on the idle after it (that frame's layout runs first). The
    // "queued" flag clears when the frame arrives, not when the measuring
    // runs: a scroll requested after this frame's layout gets its own frame
    // instead of being folded into a measurement that cannot see it yet. A
    // window that is not mapped draws no frames, so it is measured on an idle.
    let weak = Rc::downgrade(&app);
    let run = move || {
        if let Some(app) = weak.upgrade() {
            app.update_players();
        }
    };
    if app.window.is_mapped() {
        let weak = Rc::downgrade(&app);
        let on_frame = run.clone();
        app.window.add_tick_callback(move |_, _| {
            if let Some(app) = weak.upgrade() {
                app.players_update_queued.set(false);
            }
            glib::idle_add_local_once(on_frame.clone());
            glib::ControlFlow::Break
        });
        // A window that draws no frame (minimised, hidden) would otherwise
        // leave this queued for good, and no GIF would start again.
        let weak = Rc::downgrade(&app);
        glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            if let Some(app) = weak.upgrade()
                && app.players_update_queued.replace(false)
            {
                run();
            }
        });
    } else {
        let weak = Rc::downgrade(&app);
        glib::idle_add_local_once(move || {
            if let Some(app) = weak.upgrade() {
                app.players_update_queued.set(false);
            }
            run();
        });
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[gtk::test]
    fn a_gif_video_plays_on_the_processor() {
        // No display (the sandboxed build): nothing to play into.
        if !gtk::is_initialized() {
            return;
        }
        kc_media::init().unwrap();
        let file = std::env::temp_dir().join(format!("kc-gif-video-{}.mp4", std::process::id()));
        let made = gst::parse::launch(&format!(
            "videotestsrc num-buffers=20 ! video/x-raw,format=I420,width=320,height=180,framerate=30/1 ! x264enc \
             ! h264parse ! mp4mux ! filesink location={}",
            file.display()
        ))
        .unwrap();
        made.set_state(gst::State::Playing).unwrap();
        made.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(60), &[gst::MessageType::Eos]).unwrap();
        made.set_state(gst::State::Null).unwrap();
        let play = || {
            let shown = Rc::new(Cell::new(0));
            let into = shown.clone();
            let video = LoopingVideo::new(&file, move |paintable| into.set(paintable.intrinsic_width())).unwrap();
            let began = Instant::now();
            while shown.get() == 0 && began.elapsed() < Duration::from_secs(10) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(shown.get(), 320);
            video
        };
        // The first sets up OpenGL, which has buffers of its own.
        drop(play());
        let before = held().1;
        let video = play();
        let elements = video.pipeline.downcast_ref::<gst::Bin>().unwrap().iterate_recurse();
        let elements: Vec<_> = elements.into_iter().flatten().collect();
        let names: Vec<_> = elements.iter().map(|element| element.name()).collect();
        assert!(names.iter().any(|name| name.starts_with("avdec_h264")), "{names:?}");
        let mut decoders = elements.iter().filter(|element| element.find_property("direct-rendering").is_some());
        assert!(decoders.all(|decoder| !decoder.property::<bool>("direct-rendering")), "this can end the program");
        // In plain memory (see `prepare_sink`).
        assert!(held().1 <= before, "{} {before}", held().1);
        // And the still of a video about to be sent.
        let still = gtk::Picture::new();
        crate::content::poster_of(&still, &file);
        let began = Instant::now();
        while still.paintable().is_none() && began.elapsed() < Duration::from_secs(10) {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(still.paintable().map(|still| still.intrinsic_width()), Some(320));
        let _ = std::fs::remove_file(file);
    }

    /// GTK 4.22 takes no odd size in formats that share colours, so such a
    /// GIF comes in another one.
    #[gtk::test]
    fn a_gif_of_an_odd_size_is_shown() {
        if !gtk::is_initialized() {
            return;
        }
        kc_media::init().unwrap();
        for (width, height, whole) in [(248, 241, false), (249, 240, false), (426, 240, true)] {
            let sink = gst::ElementFactory::make("gtk4paintablesink").build().unwrap();
            crate::live::prepare_sink(&sink);
            let line = gst::parse::launch(&format!(
                "videotestsrc num-buffers=2 pattern=red ! video/x-raw,format=I420,width={width},height={height} ! videoconvert name=last"
            ))
            .unwrap()
            .downcast::<gst::Pipeline>()
            .unwrap();
            line.add(&sink).unwrap();
            line.by_name("last").unwrap().link(&sink).unwrap();
            line.set_state(gst::State::Paused).unwrap();
            let paintable = sink.property::<gdk::Paintable>("paintable");
            let began = Instant::now();
            while paintable.intrinsic_width() == 0 && began.elapsed() < Duration::from_secs(10) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!((paintable.intrinsic_width(), paintable.intrinsic_height()), (width, height));
            let caps = sink.static_pad("sink").unwrap().current_caps().unwrap();
            let format = caps.structure(0).unwrap().get::<String>("format").unwrap();
            assert_eq!(format == "I420", whole, "{format} for {width}x{height}");
            line.set_state(gst::State::Null).unwrap();
        }
    }

    /// What this process holds: resident memory (MB), DMABufs, fences.
    pub(crate) fn held() -> (f64, usize, usize) {
        let pages = std::fs::read_to_string("/proc/self/statm").unwrap();
        let resident = pages.split(' ').nth(1).unwrap().parse::<f64>().unwrap() * 4096.0 / 1048576.0;
        let targets: Vec<String> = std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .flatten()
            .filter_map(|file| Some(std::fs::read_link(file.path()).ok()?.display().to_string()))
            .collect();
        let count = |name: &str| targets.iter().filter(|target| target.contains(name)).count();
        (resident, count("/dmabuf"), count("sync_file"))
    }

    /// Processor time this process has used, in seconds.
    pub(crate) fn used() -> f64 {
        // SAFETY: an all-zero rusage is valid, and the call fills it.
        let usage = unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_SELF, &mut usage);
            usage
        };
        let time = |time: libc::timeval| time.tv_sec as f64 + time.tv_usec as f64 / 1e6;
        time(usage.ru_utime) + time(usage.ru_stime)
    }

    /// Plays the clip `KC_CLIP` in a grid for `KC_SECONDS`, looping, pausing
    /// and starting anew: `KC_RENDERER=gl KC_CLIP=... cargo test -p kc-ui
    /// a_clip_over_and_over -- --ignored --nocapture`.
    #[gtk::test]
    #[ignore = "needs a clip"]
    fn a_clip_over_and_over() {
        kc_media::init().unwrap();
        let file = std::path::PathBuf::from(std::env::var("KC_CLIP").unwrap());
        let seconds = std::env::var("KC_SECONDS").ok().and_then(|text| text.parse().ok()).unwrap_or(30);
        // Thrown away before they are ready, as in a list that flies by.
        let rush = std::env::var_os("KC_RUSH").is_some();
        let grid = gtk::Grid::new();
        let window = gtk::Window::builder().default_width(1300).default_height(800).child(&grid).build();
        let pictures: Vec<gtk::Picture> = (0..18)
            .map(|at| {
                let picture = gtk::Picture::new();
                picture.set_size_request(200, 120);
                grid.attach(&picture, at % 6, at / 6, 1, 1);
                picture
            })
            .collect();
        window.present();
        let began = Instant::now();
        let mut videos: Vec<Option<Rc<LoopingVideo>>> = (0..18).map(|_| None).collect();
        let (mut loops, mut starts, mut random) = (0, 0, 7_u32);
        while began.elapsed() < Duration::from_secs(seconds) {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = (random >> 8) as usize % 18;
            match (&videos[at], if rush && random & 0x30_0000 != 0 { 0 } else { (random >> 16) % 12 }) {
                (None, _) | (_, 0) => {
                    videos[at] = None;
                    let target = pictures[at].clone();
                    videos[at] = LoopingVideo::new(&file, move |paintable| target.set_paintable(Some(&paintable)));
                    starts += 1;
                }
                (Some(video), 1) => video.set_playing(false),
                (Some(video), 2..7) => video.set_playing(true),
                (Some(video), _) => {
                    // To just before its end, so that it loops by itself.
                    if let Some(length) = video.pipeline.query_duration::<gst::ClockTime>() {
                        let near = length.saturating_sub(gst::ClockTime::from_mseconds(u64::from(random >> 20) % 400));
                        let _ = video.pipeline.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, near);
                        loops += 1;
                    }
                }
            }
            let until = Instant::now() + Duration::from_millis(u64::from(random >> 24) % if rush { 9 } else { 60 });
            while Instant::now() < until {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_micros(500));
            }
        }
        println!("{starts} starts, {loops} loops, drawn with {}", window.renderer().unwrap().type_());
        assert!(videos.iter().any(Option::is_some) && videos.iter().flatten().all(|video| !video.failed.get()));
    }

    #[gtk::test]
    #[ignore = "a measurement"]
    fn ended_gifs_leave_nothing() {
        kc_media::init().unwrap();
        let file = std::env::temp_dir().join(format!("kc-gifs-{}.mp4", std::process::id()));
        let made = gst::parse::launch(&format!(
            "videotestsrc num-buffers=60 pattern=ball ! video/x-raw,format=I420,width=498,height=280,framerate=30/1 ! x264enc \
             ! h264parse ! mp4mux ! filesink location={}",
            file.display()
        ))
        .unwrap();
        made.set_state(gst::State::Playing).unwrap();
        made.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(60), &[gst::MessageType::Eos]).unwrap();
        made.set_state(gst::State::Null).unwrap();
        let picture = gtk::Picture::new();
        let window = gtk::Window::builder().default_width(640).default_height(360).child(&picture).build();
        window.present();
        let turn = |for_ms: u64, until: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !until() && began.elapsed() < Duration::from_millis(for_ms) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_micros(500));
            }
        };
        turn(300, &|| false);
        println!("drawing with {}", window.renderer().unwrap().type_());
        let mut first_ms = Vec::new();
        let mut seen = vec![held()];
        for round in 1..=100 {
            let ready = Rc::new(Cell::new(false));
            let (into, target) = (ready.clone(), picture.clone());
            let began = Instant::now();
            let video = LoopingVideo::new(&file, move |paintable| {
                target.set_paintable(Some(&paintable));
                into.set(true);
            })
            .unwrap();
            turn(5000, &|| ready.get());
            assert!(ready.get());
            first_ms.push(began.elapsed().as_secs_f32() * 1000.0);
            if round == 100 {
                // What playing one costs, over and over.
                video.set_playing(true);
                let (before, from) = (used(), Instant::now());
                turn(4000, &|| false);
                println!("playing one takes {:.1} % of a core", (used() - before) / from.elapsed().as_secs_f64() * 100.0);
            }
            video.set_playing(true);
            turn(120, &|| false);
            picture.set_paintable(None::<&gdk::Paintable>);
            drop(video);
            turn(20, &|| false);
            if round % 25 == 0 {
                seen.push(held());
                let (memory, dmabufs, fences) = held();
                println!("after {round}: {memory:.0} MB, {dmabufs} DMABufs, {fences} fences");
            }
        }
        first_ms.sort_by(f32::total_cmp);
        println!("first picture: median {:.1} ms, p95 {:.1} ms", first_ms[50], first_ms[95]);
        let _ = std::fs::remove_file(file);
        let (early, late) = (seen[1], seen[4]);
        assert!(late.0 < early.0 + 30.0 && late.1 <= early.1 + 3 && late.2 <= early.2 + 3, "{seen:?}");
    }
}
