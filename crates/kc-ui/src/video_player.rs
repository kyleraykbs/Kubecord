//! In-app playback of uploaded video attachments. Clicking a video opens a
//! separate, non-modal window (the main window stays usable) with our player
//! (`video_controls`): play/pause, a seek bar and volume. The file is downloaded into
//! the shared media cache first (so it reuses the on-disk cache and the download
//! queue), then played locally.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::glib;
use kc_core::Snowflake;
use gtk::prelude::*;
use libadwaita as adw;

use crate::shell::AppState;
use crate::widgets::{icon_button, open_uri};

impl AppState {
    /// Opens `url` (a direct video file) in its own player window, or brings an
    /// open player of it forward. `preview_url` is shown (as a still) while the
    /// video downloads.
    pub(crate) fn show_video(self: &Rc<Self>, url: &str, preview_url: &str) {
        let key = format!("video:{url}");
        if self.present_window(&key) {
            return;
        }

        let video = crate::video_controls::Player::new();
        video.set_hexpand(true);
        video.set_vexpand(true);

        // A spinner (over the poster) until the download finishes and playback
        // can start, so the window is not just black while it loads.
        let poster = gtk::Picture::new();
        poster.set_content_fit(gtk::ContentFit::Contain);
        self.images.set_picture(&poster, preview_url);
        let spinner = crate::widgets::loader(48);
        let loading = gtk::Overlay::new();
        loading.set_child(Some(&poster));
        loading.add_overlay(&spinner);

        // The player replaces the loading poster once the first bytes are in.
        let stack = gtk::Stack::new();
        stack.add_named(&loading, Some("loading"));
        stack.add_named(&video, Some("video"));
        stack.set_visible_child_name("loading");

        let header = adw::HeaderBar::new();
        let open = icon_button("web-browser-symbolic", "Open in Browser");
        let link = url.to_owned();
        let parent = self.window.clone();
        open.connect_clicked(move |_| open_uri(Some(parent.upcast_ref()), &link));
        header.pack_start(&open);
        let copy = icon_button("edit-copy-symbolic", "Copy Link");
        let link = url.to_owned();
        let app = self.clone();
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&link);
            app.tell("Link copied", 3);
        });
        header.pack_start(&copy);
        let save = icon_button("document-save-symbolic", "Save Video");
        let link = url.to_owned();
        let app = self.clone();
        save.connect_clicked(move |button| {
            if let Some(window) = button.root().and_downcast::<gtk::Window>() {
                app.save_media(&link, crate::media_menu::MediaType::Video, &window);
            }
        });
        header.pack_start(&save);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&stack));

        let size = (
            (f64::from(self.window.width()) * 0.7) as i32,
            (f64::from(self.window.height()) * 0.7) as i32,
        );
        let title = file_title(url);
        let (window, _) = self.aux_window(&key, &title, size, &view);
        fills_window(&video, &window, &view);
        window.present();

        // Download into the cache, then play the local file. GTK's media
        // backend (GStreamer) decodes it; we already rely on that backend for
        // inline GIF-style videos.
        let extension = media_extension(url);
        let weak_video = video.downgrade();
        let weak_stack = stack.downgrade();
        let app = self.clone();
        self.images.file(url, &extension, move |path| {
            let (Some(video), Some(stack)) = (weak_video.upgrade(), weak_stack.upgrade()) else {
                return;
            };
            match path {
                Some(path) => {
                    let app = app.clone();
                    crate::platform::when_media_ready(move || {
                        if let Err(error) = kc_media::init() {
                            return app.tell(&format!("Could not play that video: {error}"), 5);
                        }
                        let stream = glib::filename_to_uri(&path, None)
                            .ok()
                            .and_then(|uri| crate::media_stream::UriStream::new(&[uri.into()]));
                        let Some(media) = stream else {
                            return app.tell("This video cannot be played here.", 5);
                        };
                        video.set_media_stream(Some(&media));
                        media.play();
                        stack.set_visible_child_name("video");
                    });
                }
                None => app.tell("Could not load that video.", 5),
            }
        });
    }
}

/// What an inline video plays: a media file's address, or a page (YouTube
/// and the like) that yt-dlp turns into streams.
#[derive(Clone)]
pub(crate) enum InlineSource {
    Direct(String),
    Page(String),
}

/// A video on its way from a message's content to what replaces it.
pub(crate) struct Leaving {
    video: crate::video_controls::Player,
    url: String,
    size: (i32, i32),
}

/// Takes the files playing in `row` out of it, before its content goes.
pub(crate) fn leave(row: &gtk::Widget) -> Vec<Leaving> {
    let playing = crate::rail::descendants(row).into_iter().filter_map(|widget| widget.downcast::<crate::video_controls::Player>().ok());
    let playing: Vec<_> = playing.filter(|video| video.has_css_class("kc-inline-video") && video.media_stream().is_some()).collect();
    let out = playing.into_iter().filter_map(|video| {
        let frame = video.parent().and_downcast::<gtk::Overlay>()?;
        let (url, size) = (crate::media_overlay::url_of(frame.upcast_ref())?, (frame.width(), frame.height()));
        frame.remove_overlay(&video);
        Some(Leaving { video, url, size })
    });
    out.collect()
}

impl AppState {
    /// Plays a video in its place in the chat, over its poster in `frame`.
    /// `cover` (the play badge) hides while it plays.
    pub(crate) fn play_inline(
        self: &Rc<Self>,
        frame: &gtk::Overlay,
        cover: Vec<gtk::Widget>,
        source: InlineSource,
        link: String,
    ) {
        if frame.has_css_class("kc-inline-playing") {
            return;
        }
        crate::web_video::stop();
        frame.add_css_class("kc-inline-playing");
        for widget in &cover {
            widget.set_visible(false);
        }
        let spinner = crate::widgets::loader(48);
        spinner.add_css_class("kc-loader-over");
        frame.add_overlay(&spinner);

        let restore = {
            let frame = frame.downgrade();
            let spinner = spinner.downgrade();
            let cover: Vec<glib::WeakRef<gtk::Widget>> = cover.iter().map(|w| w.downgrade()).collect();
            Rc::new(move || {
                if let (Some(frame), Some(spinner)) = (frame.upgrade(), spinner.upgrade()) {
                    frame.remove_overlay(&spinner);
                    frame.remove_css_class("kc-inline-playing");
                }
                for widget in cover.iter().filter_map(|w| w.upgrade()) {
                    widget.set_visible(true);
                }
            })
        };

        let start = {
            let app = self.clone();
            let frame = frame.downgrade();
            let spinner = spinner.downgrade();
            let cover = cover.clone();
            let restore = restore.clone();
            let link = link.clone();
            let page = matches!(source, InlineSource::Page(_));
            let start = move |uris: Vec<String>| {
                let one = (!page).then(|| uris.first().cloned()).flatten();
                let Some(frame) = frame.upgrade() else {
                    return;
                };
                let stream = match one {
                    Some(url) => crate::media_stream::UriStream::fetched(&app.runtime, &url),
                    None => crate::media_stream::UriStream::new(&uris),
                };
                let Some(stream) = stream else {
                    restore();
                    app.tell("This video cannot be played here.", 5);
                    return;
                };
                // Until its first picture is there, or will not come.
                let loaded = {
                    let (frame, spinner) = (frame.downgrade(), spinner.clone());
                    move |_: &crate::media_stream::UriStream| {
                        if let (Some(frame), Some(spinner)) = (frame.upgrade(), spinner.upgrade())
                            && spinner.parent().as_ref() == Some(frame.upcast_ref())
                        {
                            frame.remove_overlay(&spinner);
                        }
                    }
                };
                stream.connect_prepared_notify(loaded.clone());
                stream.connect_error_notify(loaded);
                app.show_inline_stream(&frame, cover.clone(), stream, link.clone(), page);
            };
            move |uris: Vec<String>| crate::platform::when_media_ready(move || start(uris))
        };

        match source {
            InlineSource::Direct(uri) => start(vec![uri]),
            InlineSource::Page(page) => {
                // Site streams go through the local proxy, which fetches them
                // as the site requires (closed ranges, its headers).
                let runtime = self.runtime.clone();
                let local = move |streams: &[crate::media_stream::SiteStream]| -> Vec<String> {
                    streams
                        .iter()
                        .filter_map(|stream| crate::media_proxy::local_uri(&runtime, &stream.url, stream.headers.clone()))
                        .collect()
                };
                if let Some(streams) = crate::media_stream::resolved(&page) {
                    start(local(&streams));
                    return;
                }
                let start = glib::thread_guard::ThreadGuard::new(start);
                let restore = glib::thread_guard::ThreadGuard::new(restore);
                let local = glib::thread_guard::ThreadGuard::new(local);
                let key = page.clone();
                self.spawn(crate::media_stream::resolve(page), move |app, result| {
                    use crate::media_stream::ResolveError;
                    match result {
                        Ok(streams) => {
                            crate::media_stream::remember(&key, &streams);
                            let uris = (local.get_ref())(&streams);
                            (start.into_inner())(uris);
                        }
                        Err(error) => {
                            (restore.get_ref())();
                            // Not the address: what you watch stays out of the log.
                            tracing::warn!(?error, "a website's video could not be played here");
                            let message = match error {
                                ResolveError::Missing if crate::web_video::WebVideo::of(&key, None, "").is_some() => {
                                    "This video only plays on its own site: opening it in your browser".to_owned()
                                }
                                ResolveError::Missing => {
                                    "Videos from websites play here with yt-dlp installed: opening it in your browser".to_owned()
                                }
                                ResolveError::Failed(reason) => format!("Could not play this here ({}): opening it in your browser", short_reason(&reason)),
                            };
                            app.tell(&message, 6);
                            open_uri(Some(app.window.upcast_ref()), &key);
                        }
                    }
                });
            }
        }
    }

    /// Puts a playing stream over `frame`'s poster. `page`: `link` is a
    /// website's page, which opens in the browser if the video does not even
    /// start.
    fn show_inline_stream(
        self: &Rc<Self>,
        frame: &gtk::Overlay,
        cover: Vec<gtk::Widget>,
        stream: crate::media_stream::UriStream,
        link: String,
        page: bool,
    ) {
        let video = crate::video_controls::Player::new();
        video.set_media_stream(Some(&stream));
        self.seat_inline(frame, cover, &video, &link, (frame.width(), frame.height()));
        let app = Rc::downgrade(self);
        stream.connect_error_notify(move |stream| {
            let (Some(error), Some(app)) = (stream.error(), app.upgrade()) else { return };
            if page && stream.timestamp() == 0 {
                app.tell(&format!("Could not play this here ({}): opening it in your browser", error.message()), 6);
                return open_uri(Some(app.window.upcast_ref()), &link);
            }
            app.tell(&format!("Could not play the video: {}", error.message()), 6);
        });
        stream.play();
    }

    /// Puts `video`, playing or not, in its place in the chat: over the poster
    /// in `frame`, which is of `size`. With its controls come buttons that
    /// take it into the viewer and into a window, where it carries on.
    fn seat_inline(
        self: &Rc<Self>,
        frame: &gtk::Overlay,
        cover: Vec<gtk::Widget>,
        video: &crate::video_controls::Player,
        link: &str,
        size: (i32, i32),
    ) {
        frame.add_css_class("kc-inline-playing");
        for widget in &cover {
            widget.set_visible(false);
        }
        video.set_halign(gtk::Align::Fill);
        video.set_valign(gtk::Align::Fill);
        video.add_css_class("kc-inline-video");
        video.fit_controls(Some(size));
        frame.add_overlay(video);
        // The video holds the buttons: nothing of theirs may hold the video.
        let (seat, moving) = (frame.downgrade(), video.downgrade());
        let take = {
            let cover: Vec<glib::WeakRef<gtk::Widget>> = cover.iter().map(|widget| widget.downgrade()).collect();
            Rc::new(move || {
                let (frame, video) = (seat.upgrade()?, moving.upgrade()?);
                if video.parent().as_ref() != Some(frame.upcast_ref()) {
                    return None;
                }
                frame.remove_overlay(&video);
                frame.remove_css_class("kc-inline-playing");
                for widget in cover.iter().filter_map(|widget| widget.upgrade()) {
                    widget.set_visible(true);
                }
                Some((frame, video))
            })
        };

        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.add_css_class("kc-web-video-buttons");
        let button = |icon: &str, tip: &str| {
            let button = icon_button(icon, tip);
            button.add_css_class("circular");
            buttons.append(&button);
            button
        };
        if crate::media_overlay::is_item(frame.upcast_ref()) {
            let (app, take, link) = (Rc::downgrade(self), take.clone(), link.to_owned());
            button("system-search-symbolic", "View Larger").connect_clicked(move |_| {
                if let Some(app) = app.upgrade()
                    && let Some((frame, video)) = take()
                    && !app.open_media_overlay_with(frame.upcast_ref(), Some(video.clone()))
                {
                    app.pop_out_chat_video(video, &link);
                }
            });
        }
        let pop = {
            // The same widget moves, controls and all: a new one would set
            // its seek bar up afresh and seek the stream while doing it.
            let (app, take, link) = (Rc::downgrade(self), take.clone(), link.to_owned());
            move || {
                let (_, video) = take()?;
                app.upgrade()?.pop_out_chat_video(video.clone(), &link);
                Some(video)
            }
        };
        let out = pop.clone();
        button("window-new-symbolic", "Pop Out").connect_clicked(move |_| {
            out();
        });
        video.set_corner(Some(buttons.upcast_ref()));
        // Full screen: in its own window, which stays after.
        video.on_full_screen(move || {
            if let Some(video) = pop() {
                video.fill_screen();
            }
        });

        let Some(stream) = video.media_stream() else { return };
        // It failed: the poster is back.
        stream.connect_error_notify(move |stream| {
            if stream.error().is_some()
                && let Some((_, video)) = take()
            {
                video.set_media_stream(gtk::MediaStream::NONE);
            }
        });
        if let Some(stream) = stream.downcast_ref::<crate::media_stream::UriStream>() {
            let (over, ring) = (frame.downgrade(), RefCell::new(None::<gtk::Widget>));
            stream.connect_short(move |short| {
                let Some(frame) = over.upgrade() else { return };
                if let Some(ring) = ring.take() {
                    frame.remove_overlay(&ring);
                }
                if short && frame.has_css_class("kc-inline-playing") {
                    let loader = crate::widgets::loader(48);
                    loader.add_css_class("kc-loader-over");
                    loader.set_can_target(false);
                    frame.add_overlay(&loader);
                    ring.replace(Some(loader.upcast()));
                }
            });
        }
    }

    /// Puts videos taken out of `row` by [`leave`] into its new content,
    /// where they carry on; one that is not there any more stops.
    pub(crate) fn enter_inline(self: &Rc<Self>, videos: Vec<Leaving>, row: &gtk::Widget) {
        for Leaving { video, url, size } in videos {
            let frame = crate::rail::descendants(row)
                .into_iter()
                .filter(|widget| crate::media_overlay::shows(widget, &url))
                .filter_map(|widget| widget.downcast::<gtk::Overlay>().ok())
                .find(|frame| !frame.has_css_class("kc-inline-playing"));
            let Some(frame) = frame else {
                video.set_media_stream(gtk::MediaStream::NONE);
                continue;
            };
            let mut cover = Vec::new();
            let mut child = frame.first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                if widget.has_css_class("kc-play-badge") {
                    cover.push(widget);
                }
            }
            self.seat_inline(&frame, cover, &video, &url, size);
        }
    }

    /// A window for a video taken out of the chat, carrying on from where
    /// it was.
    pub(crate) fn pop_out_chat_video(self: &Rc<Self>, video: crate::video_controls::Player, link: &str) {
        video.set_hexpand(true);
        video.set_vexpand(true);
        video.remove_css_class("kc-inline-video");
        video.fit_controls(None);
        video.set_corner(None);
        let Some(stream) = video.media_stream() else {
            return;
        };

        let header = adw::HeaderBar::new();
        let open = icon_button("web-browser-symbolic", "Open in Browser");
        let target = link.to_owned();
        let parent = self.window.clone();
        open.connect_clicked(move |_| open_uri(Some(parent.upcast_ref()), &target));
        header.pack_start(&open);
        let copy = icon_button("edit-copy-symbolic", "Copy Link");
        let target = link.to_owned();
        let app = self.clone();
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&target);
            app.tell("Link copied", 3);
        });
        header.pack_start(&copy);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&video));
        let size = (
            (f64::from(self.window.width()) * 0.7) as i32,
            (f64::from(self.window.height()) * 0.7) as i32,
        );
        let key = format!("stream:{link}:{}", glib::monotonic_time());
        let title = if media_extension(link) == "mp4" && !link.contains(".mp4") { "Video".to_owned() } else { file_title(link) };
        let (window, _) = self.aux_window(&key, &title, size, &view);
        // Closing the window ends the video.
        let playing = stream.clone();
        fills_window(&video, &window, &view);
        window.connect_close_request(move |_| {
            playing.pause();
            glib::Propagation::Proceed
        });
        window.present();
        if !stream.is_playing() && !stream.is_ended() {
            stream.play();
        }
    }
}

/// Gives the video its window's keys, and the full screen.
/// Demo `video-ends`: a video is over once its channel is left or its viewer
/// is closed, also while it loads, and clicks upon clicks start one.
impl AppState {
    pub(crate) fn demo_video_ends(self: &Rc<Self>, store: &kc_state::Store) {
        const WITH: u64 = 7_900_001;
        const WITHOUT: u64 = 7_900_002;
        let app = self.clone();
        let store = store.clone();
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(std::time::Duration::from_millis(ms));
            let window = app.window.clone();
            // It ends whatever is wrong: a test waits for it.
            let over = move |how: &str| {
                eprintln!("video-ends: {how}");
                window.close();
            };
            let file = std::env::temp_dir().join(format!("kc-video-ends-{}.mkv", std::process::id()));
            let at = file.display().to_string().replace('\\', "/");
            let made = gtk::gio::spawn_blocking({
                let at = at.clone();
                move || {
                    use gstreamer as gst;
                    use gstreamer::prelude::*;
                    kc_media::init().ok()?;
                    let made = gst::parse::launch(&format!(
                        "matroskamux name=m ! filesink location=\"{at}\" \
                         videotestsrc num-buffers=600 ! video/x-raw,format=I420,width=160,height=90,framerate=30/1 ! jpegenc ! queue ! m. \
                         audiotestsrc num-buffers=870 wave=silence ! audio/x-raw,rate=44100,channels=1 ! queue ! m."
                    ))
                    .ok()?;
                    made.set_state(gst::State::Playing).ok()?;
                    let end = made.bus()?.timed_pop_filtered(gst::ClockTime::from_seconds(60), &[gst::MessageType::Eos]);
                    made.set_state(gst::State::Null).ok()?;
                    end.map(|_| ())
                }
            })
            .await;
            if !matches!(made, Ok(Some(()))) {
                return over("FAULT: no video was made");
            }
            let uri = format!("file://{at}");
            for channel in [WITH, WITHOUT] {
                store.apply(
                    "CHANNEL_CREATE",
                    &serde_json::json!({"id": channel.to_string(), "type": 0, "guild_id": crate::demo::GUILD.to_string(), "name": format!("c{channel}"), "position": 90}),
                );
                let mut message = serde_json::json!({"id": ((channel * 100) << 22).to_string(), "channel_id": channel.to_string(), "content": "here",
                    "timestamp": "2026-12-12T19:08:00+00:00", "author": {"id": "2", "username": "ada"}});
                if channel == WITH {
                    message["attachments"] = serde_json::json!([{"id": "7900009", "filename": "v.mp4", "size": 900_000, "url": uri, "proxy_url": "",
                        "content_type": "video/mp4", "width": 640, "height": 360}]);
                }
                store.load_history(Snowflake::new(channel), serde_json::from_value(message).into_iter().collect());
                app.with_session_mut(|session| session.fetched.insert(Snowflake::new(channel)));
            }
            let open = |id: u64| {
                if let Some(channel) = store.read(|state| state.channels.get(&Snowflake::new(id)).cloned()) {
                    app.open_channel(channel);
                }
            };
            let frame = || {
                crate::rail::descendants(app.window.upcast_ref())
                    .into_iter()
                    .filter_map(|widget| widget.downcast::<gtk::Overlay>().ok())
                    .find(|frame| frame.has_css_class("kc-video-frame"))
            };
            let live = crate::media_stream::live;
            // However slow the computer is: the rest first shows what comes
            // too much, then it takes the time it takes.
            let settled = |rest, right| async move {
                wait(rest).await;
                crate::steady::until(|| live() == right).await;
            };
            let mut faults = 0;
            let mut say = |what: &str, got: usize, right: usize| {
                let fault = if got == right { "ok" } else { "FAULT" };
                faults += usize::from(got != right);
                eprintln!("video-ends: {fault}: {what}: {got} players, {right} expected");
            };
            wait(1500).await;
            // Left while it plays, and right after the click.
            for (what, plays_for) in [("playing", 1500u64), ("just clicked", 0), ("playing again", 1500)] {
                open(WITH);
                crate::steady::until(|| frame().is_some()).await;
                wait(300).await;
                let Some(frame) = frame() else { return over("FAULT: no video in the chat") };
                for _ in 0..5 {
                    app.play_inline(&frame, Vec::new(), InlineSource::Direct(uri.clone()), uri.clone());
                }
                drop(frame);
                if plays_for > 0 {
                    settled(plays_for, 1).await;
                    say(&format!("{what}, five clicks"), live(), 1);
                }
                open(WITHOUT);
                settled(2500, 0).await;
                say(&format!("channel left, {what}"), live(), 0);
            }
            // The viewer, closed while it loads and while it plays.
            for shown_for in [0u64, 60, 1500] {
                open(WITH);
                crate::steady::until(|| frame().is_some()).await;
                wait(300).await;
                let Some(frame) = frame() else { return over("FAULT: no video in the chat") };
                if !app.open_media_overlay(frame.upcast_ref()) {
                    return over("FAULT: no viewer");
                }
                drop(frame);
                wait(shown_for).await;
                if shown_for > 1000 {
                    settled(0, 1).await;
                    say("in the viewer", live(), 1);
                }
                crate::media_overlay::close_open();
                settled(2500, 0).await;
                say(&format!("viewer closed after {shown_for} ms"), live(), 0);
                open(WITHOUT);
                wait(600).await;
            }
            let _ = std::fs::remove_file(&file);
            eprintln!("video-ends: {faults} faults: {}", if faults == 0 { "PASS" } else { "FAULT" });
            app.window.close();
        });
    }
}

fn fills_window(video: &crate::video_controls::Player, window: &adw::Window, view: &adw::ToolbarView) {
    // Black around a picture of another shape than the window's.
    video.add_css_class("kc-video-alone");
    let (shown, bars) = (video.downgrade(), view.downgrade());
    window.connect_fullscreened_notify(move |window| {
        if let (Some(video), Some(bars)) = (shown.upgrade(), bars.upgrade()) {
            bars.set_reveal_top_bars(!window.is_fullscreen());
            video.show_full_screen(window.is_fullscreen());
        }
    });
    let filled = window.downgrade();
    video.on_full_screen(move || {
        if let Some(window) = filled.upgrade() {
            window.set_fullscreened(!window.is_fullscreen());
        }
    });
    video.take_keys_of(window);
}

/// The first sentence of what yt-dlp says is wrong, without the site and
/// video it says it about: `[youtube] abc: Private video. Sign in …`.
fn short_reason(reason: &str) -> &str {
    let said = reason.strip_prefix('[').and_then(|rest| rest.split_once("] ")).map_or(reason, |(_, said)| said);
    let said = match said.split_once(": ") {
        Some((id, said)) if !id.contains(' ') => said,
        _ => said,
    };
    said.split_once(". ").map_or(said, |(first, _)| first).trim_end_matches('.')
}

/// A short window title from a media URL: its file name, or "Video".
fn file_title(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    match path.rsplit('/').next() {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => "Video".to_owned(),
    }
}

/// The file extension to cache a video URL under (so the player can tell the
/// format), defaulting to `mp4`.
fn media_extension(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, ext))
            if !ext.is_empty()
                && ext.len() <= 5
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            ext.to_ascii_lowercase()
        }
        _ => "mp4".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_the_file_name() {
        assert_eq!(file_title("https://cdn.example.com/a/b/clip.mp4?x=1"), "clip.mp4");
        assert_eq!(file_title("https://cdn.example.com/"), "Video");
    }

    #[test]
    fn what_went_wrong_is_one_sentence() {
        let said = "[youtube] aqz-KE-bpKQ: Sign in to confirm you’re not a bot. This helps protect our community. Use --cookies";
        assert_eq!(short_reason(said), "Sign in to confirm you’re not a bot");
        assert_eq!(short_reason("yt-dlp took too long"), "yt-dlp took too long");
        assert_eq!(short_reason("[generic] Unsupported URL: https://example.org/a.b"), "Unsupported URL: https://example.org/a.b");
    }

    #[test]
    fn extension_defaults_to_mp4() {
        assert_eq!(media_extension("https://x/y/clip.webm?token=abc"), "webm");
        assert_eq!(media_extension("https://x/y/clip.MOV"), "mov");
        assert_eq!(media_extension("https://x/y/noext"), "mp4");
        assert_eq!(media_extension("https://x/y.long.weirdname"), "mp4");
    }
}
