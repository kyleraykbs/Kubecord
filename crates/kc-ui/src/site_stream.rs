//! A website's player as a `GtkMediaStream`, so the controls every other
//! video in Kubecord has (`video_controls`) work on it too: what they do is
//! asked of the site's player ([`Ask`]), and what that tells ([`Report`])
//! moves them. The picture is not here: the web view under the controls
//! shows it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use serde::Deserialize;

/// What is asked of the site's player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Play,
    Pause,
    /// To this second.
    Seek(f64),
    /// From 0 to 1.
    Volume(f64),
    Mute(bool),
}

/// What the site's player tells; only what changed is in it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct Report {
    /// YouTube's: -1 not started, 0 ended, 1 playing, 2 paused, 3 loading,
    /// 5 ready.
    pub state: Option<i64>,
    /// In seconds.
    pub at: Option<f64>,
    pub duration: Option<f64>,
    pub live: Option<bool>,
}

/// How long the player's word is not taken against what was just asked of
/// it: it may have been on its way already.
const SETTLES: Duration = Duration::from_millis(1200);
/// Where the player says it is counts again this long after a seek, even if
/// it is somewhere else.
const SEEKS_WITHIN: Duration = Duration::from_secs(4);
/// Seeks go out this far apart while the seek bar is dragged.
const SEEK_GAP: Duration = Duration::from_millis(200);
/// Playing, but the video has not moved for this long: the site shows
/// something else (an advert, a question), which must get the clicks.
const STUCK: Duration = Duration::from_millis(2500);

glib::wrapper! {
    pub struct SiteStream(ObjectSubclass<imp::SiteStream>)
        @extends gtk::MediaStream,
        @implements gdk::Paintable;
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SiteStream {
        pub ask: RefCell<Option<Rc<dyn Fn(Ask)>>>,
        /// What the stream does now is what the player told: not asked of it
        /// in turn.
        pub following: Cell<bool>,
        /// When playing or pausing was last asked.
        pub asked: Cell<Option<Instant>>,
        /// Where a seek went, and when.
        pub aimed: Cell<Option<(f64, Instant)>>,
        pub seek_sent: Cell<Option<Instant>>,
        pub seek_later: RefCell<Option<glib::SourceId>>,
        pub last_at: Cell<Option<f64>>,
        /// When the video last moved on by itself.
        pub moved: Cell<Option<Instant>>,
        pub duration: Cell<f64>,
        pub live: Cell<bool>,
        pub heard: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SiteStream {
        const NAME: &'static str = "KcSiteStream";
        type Type = super::SiteStream;
        type ParentType = gtk::MediaStream;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for SiteStream {
        fn dispose(&self) {
            if let Some(later) = self.seek_later.take() {
                later.remove();
            }
        }
    }

    impl PaintableImpl for SiteStream {
        fn snapshot(&self, _: &gdk::Snapshot, _: f64, _: f64) {}
    }

    impl MediaStreamImpl for SiteStream {
        fn play(&self) -> bool {
            if !self.following.get() {
                self.asked.set(Some(Instant::now()));
                self.ask(Ask::Play);
            }
            // It has a moment to get going before it counts as stuck.
            if self.moved.get().is_some() {
                self.moved.set(Some(Instant::now()));
            }
            true
        }

        fn pause(&self) {
            if !self.following.get() {
                self.asked.set(Some(Instant::now()));
                self.ask(Ask::Pause);
            }
        }

        fn seek(&self, timestamp: i64) {
            let obj = self.obj();
            let to = timestamp.max(0) as f64 / 1e6;
            self.aimed.set(Some((to, Instant::now())));
            self.last_at.set(None);
            obj.seek_success();
            obj.update(timestamp.max(0));
            // Dragging the seek bar asks for many places; the last counts.
            let wait = self.seek_sent.get().map_or(Duration::ZERO, |sent| SEEK_GAP.saturating_sub(sent.elapsed()));
            if wait.is_zero() {
                self.send_seek();
            } else if self.seek_later.borrow().is_none() {
                let weak = obj.downgrade();
                *self.seek_later.borrow_mut() = Some(glib::timeout_add_local_once(wait, move || {
                    if let Some(obj) = weak.upgrade() {
                        obj.imp().seek_later.take();
                        obj.imp().send_seek();
                    }
                }));
            }
        }

        fn update_audio(&self, muted: bool, volume: f64) {
            self.ask(Ask::Volume(volume));
            self.ask(Ask::Mute(muted));
        }
    }

    impl SiteStream {
        pub fn ask(&self, what: Ask) {
            let ask = self.ask.borrow().clone();
            if let Some(ask) = ask {
                ask(what);
            }
        }

        fn send_seek(&self) {
            if let Some((to, _)) = self.aimed.get() {
                self.seek_sent.set(Some(Instant::now()));
                self.ask(Ask::Seek(to));
            }
        }

        /// Whether the player may still be answering what was asked before.
        pub fn settling(&self) -> bool {
            self.asked.get().is_some_and(|asked| asked.elapsed() < SETTLES)
        }
    }
}

impl SiteStream {
    /// The stream of a player that starts by itself.
    pub(crate) fn new(ask: impl Fn(Ask) + 'static) -> Self {
        let stream: Self = glib::Object::new();
        stream.follow(|stream| stream.play());
        *stream.imp().ask.borrow_mut() = Some(Rc::new(ask));
        stream
    }

    fn follow(&self, what: impl FnOnce(&Self)) {
        let before = self.imp().following.replace(true);
        what(self);
        self.imp().following.set(before);
    }

    /// Asks for the volume again: a player only hears once it has loaded.
    fn send_audio(&self) {
        self.imp().ask(Ask::Volume(self.volume()));
        self.imp().ask(Ask::Mute(self.is_muted()));
    }

    /// The site's player told something.
    pub(crate) fn told(&self, report: &Report) {
        let imp = self.imp();
        if !imp.heard.replace(true) {
            self.send_audio();
        }
        if let Some(live) = report.live {
            imp.live.set(live);
        }
        if let Some(duration) = report.duration.filter(|duration| *duration > 0.0) {
            let changed = (duration - imp.duration.get()).abs() > 1.0;
            // A live stream's length grows all the time.
            if !self.is_prepared() || (changed && !imp.live.get()) {
                imp.duration.set(duration);
                if self.is_prepared() {
                    self.stream_unprepared();
                }
                let (seekable, length) = if imp.live.get() { (false, 0) } else { (true, (duration * 1e6) as i64) };
                self.stream_prepared(true, true, seekable, length);
            }
        }
        if let Some(at) = report.at.filter(|at| at.is_finite() && *at >= 0.0) {
            self.told_place(at);
        }
        match report.state {
            Some(0) if self.is_prepared() && !self.is_ended() => self.stream_ended(),
            Some(1) => {
                self.send_audio();
                if !self.is_playing() && !imp.settling() {
                    self.follow(|stream| stream.play());
                }
            }
            Some(2) if self.is_playing() && !imp.settling() => self.follow(|stream| stream.pause()),
            _ => {}
        }
    }

    fn told_place(&self, at: f64) {
        let imp = self.imp();
        if let Some((to, when)) = imp.aimed.get() {
            // Still from before the seek: the bar must not jump back.
            if (at - to).abs() > 1.5 && when.elapsed() < SEEKS_WITHIN {
                return;
            }
            imp.aimed.set(None);
        }
        let last = imp.last_at.replace(Some(at));
        if last.is_some_and(|last| at > last + 0.01) {
            imp.moved.set(Some(Instant::now()));
        }
        if !self.is_ended() {
            self.update((at * 1e6) as i64);
        }
    }

    /// Whether the video itself has begun: before that the site may show an
    /// advert or a question.
    pub(crate) fn began(&self) -> bool {
        self.imp().moved.get().is_some()
    }

    /// Whether what the site shows is the video, whose clicks are the
    /// controls'. Anything else is between you and the site.
    pub(crate) fn is_ours(&self) -> bool {
        let Some(moved) = self.imp().moved.get() else {
            return false;
        };
        !self.is_playing() || self.is_ended() || moved.elapsed() < STUCK
    }

    #[cfg(test)]
    fn is_live(&self) -> bool {
        self.imp().live.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream() -> (SiteStream, Rc<RefCell<Vec<Ask>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = asked.clone();
        let stream = SiteStream::new(move |ask| log.borrow_mut().push(ask));
        (stream, asked)
    }

    fn at(at: f64) -> Report {
        Report { at: Some(at), ..Report::default() }
    }

    fn state(state: i64) -> Report {
        Report { state: Some(state), ..Report::default() }
    }

    fn started() -> (SiteStream, Rc<RefCell<Vec<Ask>>>) {
        let (stream, asked) = stream();
        stream.told(&Report { state: Some(1), at: Some(0.0), duration: Some(60.0), live: Some(false) });
        stream.told(&at(0.3));
        asked.borrow_mut().clear();
        (stream, asked)
    }

    #[gtk::test]
    fn the_players_word_moves_the_controls() {
        if !gtk::is_initialized() {
            return;
        }
        let (stream, asked) = stream();
        assert!(stream.is_playing() && !stream.is_prepared() && !stream.began());
        assert!(asked.borrow().is_empty(), "it starts by itself");
        stream.set_volume(0.4);
        asked.borrow_mut().clear();
        stream.told(&Report { state: Some(3), at: Some(0.0), duration: Some(60.0), live: Some(false) });
        assert!(asked.borrow().contains(&Ask::Volume(0.4)), "told once it can hear");
        assert_eq!((stream.duration(), stream.is_seekable()), (60_000_000, true));
        assert!(!stream.is_ours(), "nothing has played yet: an advert may be showing");
        stream.told(&at(0.3));
        assert!(stream.began() && stream.is_ours());
        assert_eq!(stream.timestamp(), 300_000);
        // Paused and played by the site itself (its own keys): followed, not
        // asked again.
        asked.borrow_mut().clear();
        stream.told(&state(2));
        assert!(!stream.is_playing());
        assert!(!asked.borrow().contains(&Ask::Pause));
        stream.told(&state(0));
        assert!(stream.is_ended());
    }

    #[gtk::test]
    fn a_late_word_does_not_undo_a_click() {
        if !gtk::is_initialized() {
            return;
        }
        let (stream, asked) = started();
        stream.pause();
        assert_eq!(*asked.borrow(), [Ask::Pause]);
        stream.told(&state(1));
        assert!(!stream.is_playing(), "it was on its way before the click");
    }

    #[gtk::test]
    fn the_seek_bar_does_not_jump_back() {
        if !gtk::is_initialized() {
            return;
        }
        let (stream, asked) = started();
        for to in [10, 20, 30] {
            stream.seek(to * 1_000_000);
        }
        assert_eq!(*asked.borrow(), [Ask::Seek(10.0)], "dragging does not ask for every place");
        stream.told(&at(0.6));
        assert_eq!(stream.timestamp(), 30_000_000);
        let began = Instant::now();
        while began.elapsed() < SEEK_GAP + Duration::from_millis(150) {
            glib::MainContext::default().iteration(false);
        }
        assert_eq!(asked.borrow().last(), Some(&Ask::Seek(30.0)), "the last place counts");
        stream.told(&at(30.2));
        assert_eq!(stream.timestamp(), 30_200_000);
    }

    #[gtk::test]
    fn an_advert_gets_the_clicks() {
        if !gtk::is_initialized() {
            return;
        }
        let (stream, _) = started();
        assert!(stream.is_ours());
        stream.imp().moved.set(Instant::now().checked_sub(STUCK));
        stream.told(&at(0.3));
        assert!(!stream.is_ours(), "playing without moving");
        stream.told(&at(0.6));
        assert!(stream.is_ours());
        stream.pause();
        stream.imp().moved.set(Instant::now().checked_sub(STUCK));
        assert!(stream.is_ours(), "paused, it is still the video");
    }

    #[gtk::test]
    fn a_live_stream_has_no_length() {
        if !gtk::is_initialized() {
            return;
        }
        let (stream, _) = stream();
        stream.told(&Report { state: Some(1), at: Some(5000.0), duration: Some(5001.0), live: Some(true) });
        assert!(stream.is_live() && !stream.is_seekable());
        assert_eq!(stream.duration(), 0);
    }
}
