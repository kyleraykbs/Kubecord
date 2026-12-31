//! Turning on the camera and going live: the popouts that ask first, and the
//! pieces they share with the settings panel (the preview box and the
//! quality controls).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_media::decode::VideoFeed;
use kc_media::portal::{CameraAccess, ShareSources};
use kc_media::share_audio::AudioApp;
use kc_media::video::{
    EncodedFrame, FrameTap, PreparedCapture, VideoSettings, VideoSource, is_keyframe,
};

use crate::live::LiveVideo;
use crate::session::{AccountId, CameraPurpose, Command};
use crate::number::{Number, NumberBox};
use crate::settings::{BITRATE, BITRATE_FLOOR, CAMERA_FORMATS, CapturePreferences, DROP_AFTER, FRAMERATE, KEYFRAME_GAP, LOSS_KEYFRAME_SPACING, RESOLUTIONS, RETRANSMIT_WINDOW, STREAM_DELAY, milliseconds, seconds};
use crate::shell::AppState;

/// What the share popup offers. The screen picker that follows has the
/// screens and the windows (Settings can narrow it to one kind).
const SOURCES: [&str; 2] = ["Screen or Window", "Camera"];
const CAMERA_SOURCE: u32 = 1;

const ONE_TIME_NOTE: &str = "For this time only. Settings → Voice &amp; Video changes them for good.";

// -- preview -----------------------------------------------------------------

/// A video box with a button over it. Running, it shows the capture encoded
/// and decoded again, so it looks the way viewers will see it.
pub(crate) struct Preview {
    picture: gtk::Picture,
    pub(crate) button: gtk::Button,
    idle_label: Cell<&'static str>,
    live: RefCell<Option<LiveVideo>>,
    source: RefCell<Option<VideoSource>>,
    /// Where a screen preview's frames go, so going live can take the
    /// running capture over instead of reconnecting to the screen.
    tap: RefCell<Option<FrameTap>>,
    /// Bumped by every start and stop, so a capture that finishes starting
    /// after its preview was stopped is thrown away.
    generation: Cell<u64>,
}

impl Preview {
    pub(crate) fn new(idle_label: &'static str, height: i32) -> (Rc<Self>, gtk::Overlay) {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        let button = gtk::Button::with_label(idle_label);
        button.add_css_class("pill");
        button.set_halign(gtk::Align::Center);
        button.set_valign(gtk::Align::Center);
        let frame = gtk::Overlay::new();
        frame.add_css_class("kc-preview");
        frame.set_overflow(gtk::Overflow::Hidden);
        frame.set_size_request(-1, height);
        frame.set_child(Some(&picture));
        frame.add_overlay(&button);
        let preview = Rc::new(Self {
            picture,
            button,
            idle_label: Cell::new(idle_label),
            live: RefCell::new(None),
            source: RefCell::new(None),
            tap: RefCell::new(None),
            generation: Cell::new(0),
        });
        (preview, frame)
    }

    pub(crate) fn running(&self) -> bool {
        self.live.borrow().is_some()
    }

    pub(crate) fn set_idle_label(&self, label: &'static str) {
        self.idle_label.set(label);
        if !self.running() {
            self.button.set_label(label);
        }
    }

    /// Starts showing a new feed; the capture is attached when it is up.
    fn begin(&self) -> Option<(Arc<VideoFeed>, u64)> {
        self.stop();
        let feed = Arc::new(VideoFeed::default());
        let live = LiveVideo::start(feed.clone())?;
        self.picture.set_paintable(Some(&live.paintable));
        *self.live.borrow_mut() = Some(live);
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.button.set_label("Stop Preview");
        self.button.set_valign(gtk::Align::End);
        self.button.set_margin_bottom(10);
        Some((feed, generation))
    }

    fn finish(
        &self,
        app: &Rc<AppState>,
        generation: u64,
        result: Result<VideoSource, String>,
        tap: Option<FrameTap>,
    ) {
        match result {
            // A stale capture is dropped here, which stops it.
            Ok(source) => {
                if self.generation.get() == generation && self.running() {
                    *self.source.borrow_mut() = Some(source);
                    *self.tap.borrow_mut() = tap;
                }
            }
            Err(error) => {
                if self.generation.get() == generation {
                    self.stop();
                }
                app.set_status(&format!("Preview: {error}"));
            }
        }
    }

    /// Takes a running screen preview's capture, still running, to go live
    /// with. Its frames are dropped until the stream points the tap at
    /// itself.
    pub(crate) fn take_capture(&self) -> Option<PreparedCapture> {
        let tap = self.tap.borrow_mut().take()?;
        let source = self.source.borrow_mut().take()?;
        tap.clear();
        Some(PreparedCapture { source, tap })
    }

    pub(crate) fn stop(&self) {
        self.generation.set(self.generation.get() + 1);
        self.tap.borrow_mut().take();
        self.source.borrow_mut().take();
        self.live.borrow_mut().take();
        self.picture.set_paintable(None::<&gtk::gdk::Paintable>);
        self.button.set_label(self.idle_label.get());
        self.button.set_valign(gtk::Align::Center);
        self.button.set_margin_bottom(0);
    }
}

/// Which camera a preview opens.
pub(crate) enum CameraPick {
    Node(u32),
    /// By name, falling back to the first camera.
    Named(String),
}

pub(crate) fn start_camera_preview(
    app: &Rc<AppState>,
    preview: &Rc<Preview>,
    access: Option<CameraAccess>,
    pick: CameraPick,
    settings: VideoSettings,
) {
    let Some((feed, generation)) = preview.begin() else {
        app.set_status("Video preview is unavailable");
        return;
    };
    let preview = preview.clone();
    spawn_local(
        app,
        async move {
            let access = match access {
                Some(access) => access,
                None => kc_media::portal::request_cameras()
                    .await
                    .map_err(|error| error.to_string())?
                    .ok_or_else(|| "no camera available".to_owned())?,
            };
            let camera = match pick {
                CameraPick::Node(node_id) => access.select(node_id),
                CameraPick::Named(name) => access
                    .cameras
                    .iter()
                    .find(|camera| camera.name == name)
                    .and_then(|camera| access.select(camera.node_id)),
            }
            .or_else(|| access.preferred())
            .ok_or_else(|| "no camera available".to_owned())?;
            VideoSource::camera_portal(camera, settings, preview_sink(feed))
                .map_err(|error| error.to_string())
        },
        move |app, result| preview.finish(app, generation, result, None),
    );
}

/// Opens the screen picker and previews the choice. The frames go through a
/// tap, so the capture can become the stream later.
pub(crate) fn start_screen_preview(
    app: &Rc<AppState>,
    preview: &Rc<Preview>,
    sources: ShareSources,
    settings: VideoSettings,
) {
    let Some((feed, generation)) = preview.begin() else {
        app.set_status("Video preview is unavailable");
        return;
    };
    let parent = app.window_identifier.borrow().clone();
    let preview = preview.clone();
    let tap = FrameTap::default();
    tap.set(preview_sink(feed));
    let capture_tap = tap.clone();
    spawn_local(
        app,
        async move {
            let portal = tokio::time::timeout(
                Duration::from_secs(120),
                kc_media::portal::request_sources(parent.as_deref(), sources),
            )
            .await
            .map_err(|_| "the screen picker timed out".to_owned())?
            .map_err(|error| error.to_string())?;
            VideoSource::screen(portal, settings, capture_tap.sink())
                .map_err(|error| error.to_string())
        },
        move |app, result| preview.finish(app, generation, result, Some(tap)),
    );
}

/// Encodes each captured frame and decodes it into the preview.
fn preview_sink(feed: Arc<VideoFeed>) -> impl FnMut(EncodedFrame) + Send + 'static {
    move |frame| {
        let keyframe = is_keyframe(&frame.data);
        feed.push(frame.data, keyframe);
    }
}

/// Runs `future` on the Tokio runtime, then `done` with its result on the GTK
/// thread. Unlike `AppState::spawn`, `done` may hold GTK objects.
pub(crate) fn spawn_local<T: Send + 'static>(
    app: &Rc<AppState>,
    future: impl std::future::Future<Output = T> + Send + 'static,
    done: impl FnOnce(&Rc<AppState>, T) + 'static,
) {
    let handle = app.runtime.spawn(future);
    let app = app.clone();
    let what = std::any::type_name_of_val(&done);
    glib::spawn_future_local(async move {
        if let Ok(result) = handle.await {
            crate::stalls::step(what, || done(&app, result));
        }
    });
}

// -- quality controls --------------------------------------------------------

/// Where the quality controls write: the saved preferences in Settings, a
/// one-time copy in the popouts.
pub(crate) type Apply = Rc<dyn Fn(&dyn Fn(&mut CapturePreferences))>;

pub(crate) struct QualityControls {
    pub rows: Vec<gtk::Widget>,
    pub advanced: Vec<adw::ActionRow>,
    /// Shows other preferences in the controls (after a reset).
    pub show: Rc<dyn Fn(&CapturePreferences)>,
}

/// What the quality controls are for, which decides the ones shown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QualityFor {
    /// Settings: everything.
    Settings,
    /// Turning the camera on.
    Camera,
    /// Going live with a screen, or a camera.
    Stream,
    /// The stream that is running: what can change while it does.
    Running,
}

/// Resolution, framerate, bitrate and so on, for `purpose`; plus the
/// advanced settings as separate rows.
pub(crate) fn quality_controls(
    initial: &CapturePreferences,
    purpose: QualityFor,
    apply: Apply,
) -> QualityControls {
    let resolution_names: Vec<&str> = RESOLUTIONS.iter().map(|(_, _, name)| *name).collect();
    let resolution = gtk::DropDown::from_strings(&resolution_names);
    let framerate = NumberBox::new(AUTO_FRAMERATE, None);
    // The range an automatic framerate moves in.
    let fps_min = NumberBox::new(FRAMERATE, None);
    let fps_max = NumberBox::new(FRAMERATE, None);
    let bitrate = NumberBox::new(BITRATE, None);
    // The range an automatic bitrate moves in; either end can be left to
    // kubecord.
    let bitrate_min = NumberBox::new(BITRATE_FLOOR, None);
    let bitrate_max = NumberBox::new(BITRATE, None);
    let fps_range = range_row(
        "Framerate Range",
        fps_min.widget(),
        fps_max.widget(),
"Lowest while packets are being lost, highest otherwise.",
    );
    let bitrate_range = range_row(
        "Bitrate Range",
        bitrate_min.widget(),
        bitrate_max.widget(),
"How far it may move. A highest set here overrides Discord's own limit.",
    );
    let priority = gtk::DropDown::from_strings(&ADAPT_PRIORITIES);
    let priority_row = setting_row("When the Connection Struggles", &priority);
    priority_row.set_subtitle(
"What to keep when both are automatic.",
    );
    priority_row.set_subtitle_lines(0);
    let delay = NumberBox::new(STREAM_DELAY, None);
    let cpu_encoder = gtk::Switch::new();
    let camera_format = gtk::DropDown::from_strings(&CAMERA_FORMATS);

    let retransmit = NumberBox::new(RETRANSMIT_WINDOW, None);
    let drop_late = NumberBox::new(DROP_AFTER, None);
    let loss_keyframes = NumberBox::new(LOSS_KEYFRAME_SPACING, None);
    let keyframe_gap = NumberBox::new(KEYFRAME_GAP, None);
    let send_twice = gtk::Switch::new();

    let show: Rc<dyn Fn(&CapturePreferences)> = {
        let resolution = resolution.clone();
        let framerate = framerate.clone();
        let bitrate = bitrate.clone();
        let (fps_min, fps_max) = (fps_min.clone(), fps_max.clone());
        let (bitrate_min, bitrate_max) = (bitrate_min.clone(), bitrate_max.clone());
        let (fps_range, bitrate_range) = (fps_range.clone(), bitrate_range.clone());
        let (priority, priority_row) = (priority.clone(), priority_row.clone());
        let delay = delay.clone();
        let cpu_encoder = cpu_encoder.clone();
        let camera_format = camera_format.clone();
        let retransmit = retransmit.clone();
        let drop_late = drop_late.clone();
        let loss_keyframes = loss_keyframes.clone();
        let keyframe_gap = keyframe_gap.clone();
        let send_twice = send_twice.clone();
        Rc::new(move |prefs: &CapturePreferences| {
            resolution.set_selected(
                RESOLUTIONS
                    .iter()
                    .position(|(width, height, _)| *width == prefs.width && *height == prefs.height)
                    .unwrap_or(1) as u32,
            );
            framerate.set((!prefs.fps_auto).then_some(prefs.fps.into()));
            fps_min.set(Some(prefs.fps_auto_min.into()));
            fps_max.set(Some(prefs.fps_auto_max.into()));
            bitrate.set(prefs.bitrate_kbps.map(f64::from));
            bitrate_min.set(prefs.auto_bitrate_min.map(f64::from));
            bitrate_max.set(prefs.auto_bitrate_max.map(f64::from));
            // The ranges only mean something on Automatic.
            fps_range.set_visible(prefs.fps_auto);
            bitrate_range.set_visible(prefs.bitrate_kbps.is_none());
            priority.set_selected(prefs.adapt_priority.min(2));
            priority_row.set_visible(prefs.fps_auto && prefs.bitrate_kbps.is_none());
            delay.set(Some(prefs.stream_delay_ms as f64 / 1000.0));
            cpu_encoder.set_active(prefs.cpu_encoder);
            camera_format.set_selected(prefs.camera_format.min(2));
            retransmit.set(Some(seconds(prefs.retransmit_ms)));
            drop_late.set(Some(prefs.drop_frames_after_ms.into()));
            loss_keyframes.set(Some(seconds(prefs.loss_keyframe_ms)));
            keyframe_gap.set(Some(prefs.keyframe_gap_secs.into()));
            send_twice.set_active(prefs.send_twice);
        })
    };
    // Show the starting values before the handlers exist, so they do not
    // write them back.
    show(initial);

    let target = apply.clone();
    resolution.connect_selected_notify(move |dropdown| {
        if let Some((width, height, _)) = RESOLUTIONS.get(dropdown.selected() as usize) {
            let (width, height) = (*width, *height);
            target(&move |prefs| {
                prefs.width = width;
                prefs.height = height;
            });
        }
    });
    // The priority only matters with both automatic.
    let both_automatic = {
        let (framerate, bitrate, priority_row) =
            (framerate.clone(), bitrate.clone(), priority_row.clone());
        move || priority_row.set_visible(framerate.value().is_none() && bitrate.value().is_none())
    };
    let target = apply.clone();
    let range = fps_range.clone();
    let update = both_automatic.clone();
    framerate.on_change(move |fps| {
        range.set_visible(fps.is_none());
        update();
        target(&move |prefs| {
            prefs.fps_auto = fps.is_none();
            if let Some(fps) = fps {
                prefs.fps = fps.round() as u32;
            }
        });
    });
    let target = apply.clone();
    fps_min.on_change(move |fps| target(&move |prefs| prefs.fps_auto_min = whole(fps).unwrap_or(prefs.fps_auto_min)));
    let target = apply.clone();
    fps_max.on_change(move |fps| target(&move |prefs| prefs.fps_auto_max = whole(fps).unwrap_or(prefs.fps_auto_max)));
    let target = apply.clone();
    let range = bitrate_range.clone();
    let update = both_automatic;
    bitrate.on_change(move |kbps| {
        range.set_visible(kbps.is_none());
        update();
        target(&move |prefs| prefs.bitrate_kbps = whole(kbps));
    });
    let target = apply.clone();
    bitrate_min.on_change(move |kbps| target(&move |prefs| prefs.auto_bitrate_min = whole(kbps)));
    let target = apply.clone();
    priority.connect_selected_notify(move |dropdown| {
        let chosen = dropdown.selected().min(2);
        target(&move |prefs| prefs.adapt_priority = chosen);
    });
    let target = apply.clone();
    bitrate_max.on_change(move |kbps| target(&move |prefs| prefs.auto_bitrate_max = whole(kbps)));
    let target = apply.clone();
    delay.on_change(move |time| target(&move |prefs| prefs.stream_delay_ms = milliseconds(time).into()));
    let target = apply.clone();
    cpu_encoder.connect_active_notify(move |switch| {
        let active = switch.is_active();
        target(&move |prefs| prefs.cpu_encoder = active);
    });
    let target = apply.clone();
    camera_format.connect_selected_notify(move |dropdown| {
        let format = dropdown.selected();
        target(&move |prefs| prefs.camera_format = format);
    });
    let target = apply.clone();
    retransmit.on_change(move |time| target(&move |prefs| prefs.retransmit_ms = milliseconds(time)));
    let target = apply.clone();
    drop_late.on_change(move |ms| target(&move |prefs| prefs.drop_frames_after_ms = whole(ms).unwrap_or(0)));
    let target = apply.clone();
    loss_keyframes.on_change(move |time| target(&move |prefs| prefs.loss_keyframe_ms = milliseconds(time)));
    let target = apply.clone();
    keyframe_gap.on_change(move |time| target(&move |prefs| prefs.keyframe_gap_secs = whole(time).unwrap_or(0)));
    let target = apply;
    send_twice.connect_active_notify(move |switch| {
        let active = switch.is_active();
        target(&move |prefs| prefs.send_twice = active);
    });
    // Each row says what the setting trades, and which way to move it.
    let guided = |title: &str, widget: &gtk::Widget, guide: &str| {
        let row = setting_row(title, widget);
        row.set_subtitle(guide);
        row.set_subtitle_lines(0);
        row
    };
    let mut rows: Vec<gtk::Widget> = vec![
        guided(
            "Resolution",
            resolution.upcast_ref(),
            "1080p needs about twice the upload of 720p.",
        )
        .upcast(),
        guided(
            "Framerate",
            framerate.widget().upcast_ref(),
            "60 fps needs about twice the upload of 30.",
        )
        .upcast(),
        fps_range.upcast(),
        guided(
            "Bitrate",
            bitrate.widget().upcast_ref(),
            "Automatic finds what your connection can carry.",
        )
        .upcast(),
        bitrate_range.upcast(),
        priority_row.upcast(),
    ];
    if matches!(purpose, QualityFor::Settings | QualityFor::Stream) {
        rows.push(
            guided(
                "Go Live Delay",
                delay.widget().upcast_ref(),
                "Evens out stutter, but makes freezes last longer.",
            )
            .upcast(),
        );
    }
    let encoder_row = setting_row("Use Software Encoder (x264)", &cpu_encoder);
    encoder_row.set_subtitle(
        "Off uses your graphics card: less processor time, larger full frames.",
    );
    encoder_row.set_subtitle_lines(0);
    encoder_row.set_activatable_widget(Some(&cpu_encoder));
    // The encoder is built with the capture.
    if purpose != QualityFor::Running {
        rows.push(encoder_row.upcast());
    }
    let format_row = setting_row("Camera Format", &camera_format);
    format_row.set_subtitle(
        "Automatic tries MJPEG first, then raw.",
    );
    format_row.set_subtitle_lines(0);
    if matches!(purpose, QualityFor::Settings | QualityFor::Camera) {
        rows.push(format_row.upcast());
    }

    let drop_row = guided(
        "Drop Late Frames After",
        drop_late.widget().upcast_ref(),
        "Skips frames that would arrive this late.",
    );
    let twice_row = setting_row("Send Packets Twice", &send_twice);
    twice_row.set_subtitle(
        "Hides lost packets, for twice the upload.",
    );
    twice_row.set_subtitle_lines(0);
    twice_row.set_activatable_widget(Some(&send_twice));
    let mut advanced = vec![
        guided(
            "Dropout Recovery Window",
            retransmit.widget().upcast_ref(),
            "How long lost packets can still be sent again.",
        ),
        guided(
            "Fastest Loss Recovery",
            loss_keyframes.widget().upcast_ref(),
            "Least time between full frames sent to repair loss.",
        ),
        guided(
            "Full Frame at Least",
            keyframe_gap.widget().upcast_ref(),
            "For viewers who stay frozen. Makes the picture pulse; best left off.",
        ),
        twice_row,
    ];
    if purpose != QualityFor::Running {
        advanced.push(drop_row);
    }
    for row in rows.iter().chain(advanced.iter().map(|row| row.upcast_ref())) {
        if let Some(titled) = row.downcast_ref::<adw::PreferencesRow>() {
            row.set_tooltip_text(setting_detail(&titled.title()));
        }
    }
    QualityControls {
        rows,
        advanced,
        show,
    }
}

/// A framerate that can follow the network.
pub(crate) const AUTO_FRAMERATE: Number = FRAMERATE.or("Automatic", 30.0);

/// A number that is kept without its fraction.
pub(crate) fn whole(number: Option<f64>) -> Option<u32> {
    number.map(|number| number.round() as u32)
}

/// More about a setting than its row says, for its tooltip.
fn setting_detail(title: &str) -> Option<&'static str> {
    Some(match title {
        "Bitrate" => "It backs off when packets are lost, remembers where that happened and stays under it, and tries for more only after a calm spell. A fixed value is kept to whatever happens.",
        "Bitrate Range" => "It starts at what the picture needs. Automatic Highest is about 4 Mbps for a stream at most; Automatic Lowest is three tenths of where it starts.",
        "When the Connection Struggles" => "Sharp Picture gives up frames early, so each keeps its detail. Smooth Motion keeps the framerate and lets the picture soften first. Balanced lowers both together.",
        "Go Live Delay" => "The delay also holds back the full frame that repairs a freeze, so every such freeze lasts at least that long.",
        "Use Software Encoder (x264)" => "The graphics card's full frames are about three times as large, and it sends one at every change of bitrate, so an automatic bitrate changes less often with it.",
        "Send Packets Twice" => "Each packet goes out again 20 ms later. Use it when the connection drops packets but has room to spare.",
        "Fastest Loss Recovery" => "Shorter recovers sooner, but near a connection's limit full frames cause more loss. 1 s suits most.",
        "Full Frame at Least" => "A safety net for a viewer whose picture stays frozen until you turn your video off and on.",
        _ => return None,
    })
}

/// Where a stream's sound can come from, in the order of
/// `CapturePreferences::share_audio`.
const AUDIO_MODES: [&str; 4] = [
    "No Sound",
    "Desktop Audio",
    "One Application",
    "Patchbay Node",
];

/// What each of [`AUDIO_MODES`] does.
const AUDIO_MODE_HELP: [&str; 4] = [
    "The stream is silent.",
    "Everything you hear, except the call.",
    "Only the program chosen below.",
    "Connect anything to the \"kubecord Go Live\" output.",
];

/// The Shared Audio Boost slider's range, as a percentage of the captured
/// loudness. 100 % sends the sound unchanged; 500 % is a five-times boost.
const STREAM_AUDIO_BOOST_MIN: u32 = 100;
const STREAM_AUDIO_BOOST_MAX: u32 = 500;

/// Keeps the program chosen for one-program sound, for this stream and
/// the next.
fn remember_program(
    app: &Rc<AppState>,
    prefs: &Rc<RefCell<CapturePreferences>>,
    chosen: &AudioApp,
) {
    // A program listed while silent carries a note in its name.
    let name = chosen
        .name
        .strip_suffix(" (no sound right now)")
        .unwrap_or(&chosen.name)
        .to_owned();
    let key = chosen.key.clone();
    {
        let mut prefs = prefs.borrow_mut();
        prefs.share_audio_app = Some(key.clone());
        prefs.share_audio_app_name = Some(name.clone());
    }
    app.update_prefs(move |prefs| {
        prefs.share_audio_app = Some(key.clone());
        prefs.share_audio_app_name = Some(name.clone());
    });
}

pub(crate) fn setting_row(title: &str, widget: &impl IsA<gtk::Widget>) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).build();
    widget.set_valign(gtk::Align::Center);
    row.add_suffix(widget);
    row
}

/// What gives way first when both bitrate and framerate are automatic, in
/// the order of `CapturePreferences::adapt_priority`.
const ADAPT_PRIORITIES: [&str; 3] = ["Balanced", "Sharp Picture", "Smooth Motion"];

/// A setting with a low and a high end, chosen side by side
/// under its title and explanation.
fn range_row(
    title: &str,
    lowest: &gtk::SpinButton,
    highest: &gtk::SpinButton,
    guide: &str,
) -> adw::PreferencesRow {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    column.set_margin_top(8);
    column.set_margin_bottom(10);
    column.set_margin_start(12);
    column.set_margin_end(12);
    let heading = gtk::Label::new(Some(title));
    heading.set_xalign(0.0);
    column.append(&heading);
    let explanation = gtk::Label::new(Some(guide));
    explanation.set_xalign(0.0);
    explanation.set_wrap(true);
    explanation.add_css_class("dim-label");
    explanation.add_css_class("caption");
    column.append(&explanation);
    let ends = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    ends.set_homogeneous(true);
    ends.set_margin_top(6);
    for (name, number) in [("Lowest", lowest), ("Highest", highest)] {
        let end = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let label = gtk::Label::new(Some(name));
        label.set_xalign(0.0);
        label.add_css_class("caption");
        end.append(&label);
        number.set_hexpand(true);
        end.append(number);
        ends.append(&end);
    }
    column.append(&ends);
    let row = adw::PreferencesRow::new();
    row.set_title(title);
    row.set_activatable(false);
    row.set_child(Some(&column));
    row
}

pub(crate) fn string_dropdown(names: &[String]) -> gtk::DropDown {
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    gtk::DropDown::from_strings(&refs)
}

// -- the popouts -------------------------------------------------------------

/// The parts both popouts share.
struct Popout {
    dialog: adw::Dialog,
    page: gtk::Box,
    action: gtk::Button,
}

fn popout(title: &str, action: &str) -> Popout {
    let dialog = adw::Dialog::new();
    dialog.set_title(title);
    dialog.set_content_width(640);
    dialog.set_content_height(680);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    page.set_margin_top(6);
    page.set_margin_bottom(16);
    page.set_margin_start(18);
    page.set_margin_end(18);
    let scroll = gtk::ScrolledWindow::new();
    crate::smooth_scroll::attach(&scroll);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&page));
    crate::settings_panel::dev_scroll(&scroll);

    let action = gtk::Button::with_label(action);
    action.add_css_class("suggested-action");
    action.add_css_class("pill");
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    footer.set_halign(gtk::Align::End);
    footer.set_margin_top(10);
    footer.set_margin_bottom(12);
    footer.set_margin_end(18);
    footer.append(&action);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&scroll));
    view.add_bottom_bar(&footer);
    view.set_bottom_bar_style(adw::ToolbarStyle::Raised);
    dialog.set_child(Some(&view));
    Popout {
        dialog,
        page,
        action,
    }
}

/// The quality controls in two expanders, the one-time note, and a way to
/// Settings.
fn one_time_settings(
    app: &Rc<AppState>,
    dialog: &adw::Dialog,
    controls: QualityControls,
    title: &str,
    expanded: bool,
) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let group = adw::PreferencesGroup::new();
    let quality = adw::ExpanderRow::new();
    quality.set_title(title);
    quality.set_expanded(expanded);
    for row in &controls.rows {
        quality.add_row(row);
    }
    group.add(&quality);
    let advanced = adw::ExpanderRow::new();
    advanced.set_title("Advanced");
    advanced.set_subtitle("Recovery from lost packets");
    for row in &controls.advanced {
        advanced.add_row(row);
    }
    group.add(&advanced);
    column.append(&group);

    let note = gtk::Label::new(None);
    note.set_markup(ONE_TIME_NOTE);
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("dim-label");
    note.add_css_class("caption");
    let open = gtk::Button::with_label("Open Settings");
    open.add_css_class("flat");
    open.set_halign(gtk::Align::Start);
    let app = app.clone();
    let parent = dialog.clone();
    open.connect_clicked(move |_| {
        parent.close();
        app.show_settings_page("voice");
    });
    column.append(&note);
    column.append(&open);
    column
}

fn caption(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("heading");
    label
}

impl AppState {
    /// "Ready to video chat?": an optional preview, the camera, and one-time
    /// quality settings. Nothing is sent until Turn On Camera.
    pub(crate) fn show_camera_popup(self: &Rc<Self>, account: AccountId, access: CameraAccess) {
        let Popout {
            dialog,
            page,
            action,
        } = popout("Ready to video chat?", "Turn On Camera");
        let prefs = Rc::new(RefCell::new(self.capture.borrow().clone()));
        let (preview, frame) = Preview::new("Preview", 230);
        page.append(&frame);

        let names: Vec<String> = access
            .cameras
            .iter()
            .map(|camera| camera.name.clone())
            .collect();
        let cameras = string_dropdown(&names);
        let saved = prefs.borrow().camera.clone();
        cameras.set_selected(names.iter().position(|name| *name == saved).unwrap_or(0) as u32);
        page.append(&caption("Camera"));
        page.append(&cameras);

        let always = gtk::CheckButton::with_label("Always preview video");
        always.set_active(prefs.borrow().always_preview);
        page.append(&always);

        // Starts (or restarts) the preview with the current choices.
        let start: Rc<dyn Fn()> = {
            let app = self.clone();
            let preview = preview.clone();
            let access = access.clone();
            let cameras = cameras.clone();
            let prefs = prefs.clone();
            Rc::new(move || {
                let Some(camera) = access.cameras.get(cameras.selected() as usize) else {
                    return;
                };
                let settings = prefs.borrow().video_settings();
                start_camera_preview(
                    &app,
                    &preview,
                    Some(access.clone()),
                    CameraPick::Node(camera.node_id),
                    settings,
                );
            })
        };
        let restart = {
            let preview = preview.clone();
            let start = start.clone();
            move || {
                if preview.running() {
                    start();
                }
            }
        };

        let apply: Apply = {
            let prefs = prefs.clone();
            let restart = restart.clone();
            Rc::new(move |change| {
                change(&mut prefs.borrow_mut());
                restart();
            })
        };
        let controls = quality_controls(&prefs.borrow().clone(), QualityFor::Camera, apply);
        page.append(&one_time_settings(
            self,
            &dialog,
            controls,
            "Video Quality",
            false,
        ));

        let target = preview.clone();
        let begin = start.clone();
        preview.button.connect_clicked(move |_| {
            if target.running() {
                target.stop();
            } else {
                begin();
            }
        });
        let again = restart.clone();
        cameras.connect_selected_notify(move |_| again());
        let app = self.clone();
        let begin = start.clone();
        always.connect_toggled(move |check| {
            let active = check.is_active();
            app.update_prefs(|prefs| prefs.always_preview = active);
            if active {
                begin();
            }
        });

        let committed = Rc::new(Cell::new(false));
        let app = self.clone();
        let parent = dialog.clone();
        let done = committed.clone();
        let target = preview.clone();
        action.connect_clicked(move |_| {
            let Some(camera) = access.cameras.get(cameras.selected() as usize) else {
                return;
            };
            done.set(true);
            // Release the camera before the call opens it.
            target.stop();
            let settings = prefs.borrow().video_settings();
            let _ = app.cmd_tx.try_send(Command::SetCameraDevice {
                account,
                access: access.clone(),
                node_id: camera.node_id,
                settings,
            });
            app.set_status("Turning on camera…");
            parent.close();
        });

        let app = self.clone();
        let target = preview.clone();
        dialog.connect_closed(move |_| {
            target.stop();
            if !committed.get() {
                app.reset_camera_ui(CameraPurpose::Camera);
            }
        });
        dialog.present(Some(&self.window));
        if self.capture.borrow().always_preview {
            start();
        }
    }

    /// Where the stream's sound comes from: a choice of none, all desktop
    /// sound, one program, or a node for a patchbay. With one program, a
    /// list of programs that have sound and a button to look again. The
    /// choice is kept for next time.
    pub(crate) fn stream_audio_controls(
        self: &Rc<Self>,
        account: AccountId,
        prefs: Rc<RefCell<CapturePreferences>>,
    ) -> gtk::Box {
        let group = gtk::Box::new(gtk::Orientation::Vertical, 6);
        // A stream that is running takes each choice at once.
        let changed: Rc<dyn Fn()> = {
            let app = Rc::downgrade(self);
            let prefs = prefs.clone();
            Rc::new(move || {
                if let Some(app) = app.upgrade() {
                    app.stream_audio_changed(account, &prefs.borrow());
                }
            })
        };
        group.append(&caption("Stream Audio"));
        let saved_gain = prefs.borrow().stream_audio_gain;
        // There are no patchbays on Windows.
        let modes = &AUDIO_MODES[..if cfg!(windows) { 3 } else { 4 }];
        let modes: Vec<String> = modes.iter().map(|name| (*name).to_owned()).collect();
        let mode = string_dropdown(&modes);
        mode.set_selected(prefs.borrow().share_audio.min(modes.len() as u32 - 1));
        group.append(&mode);
        let help = gtk::Label::new(Some(AUDIO_MODE_HELP[mode.selected() as usize]));
        help.set_xalign(0.0);
        help.set_wrap(true);
        help.add_css_class("dim-label");
        help.add_css_class("caption");
        group.append(&help);

        // The program, for one-program sound.
        let program = gtk::Box::new(gtk::Orientation::Vertical, 6);
        program.set_margin_top(6);
        program.append(&caption("Application"));
        let picker = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let list = gtk::DropDown::from_strings(&["Looking…"]);
        list.set_hexpand(true);
        list.set_sensitive(false);
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        refresh.set_tooltip_text(Some("Look again for programs with sound"));
        picker.append(&list);
        picker.append(&refresh);
        program.append(&picker);
        program.set_visible(mode.selected() == 2);
        group.append(&program);

        // The programs in the list, in its order.
        let shown: Rc<RefCell<Vec<AudioApp>>> = Rc::default();
        // Set while the list is being refilled, which also selects.
        let filling = Rc::new(Cell::new(false));

        let fill: Rc<dyn Fn()> = {
            let app = self.clone();
            let list = list.clone();
            let shown = shown.clone();
            let filling = filling.clone();
            let prefs = prefs.clone();
            let changed = changed.clone();
            Rc::new(move || {
                let changed = changed.clone();
                list.set_sensitive(false);
                let list = list.clone();
                let shown = shown.clone();
                let filling = filling.clone();
                let prefs = prefs.clone();
                spawn_local(
                    &app,
                    async {
                        tokio::task::spawn_blocking(kc_media::share_audio::applications)
                            .await
                            .unwrap_or_else(|error| {
                                Err(kc_media::error::Error::Message(error.to_string()))
                            })
                    },
                    move |app, found| {
                        let (mut apps, problem) = match found {
                            Ok(apps) => (apps, None),
                            Err(error) => (Vec::new(), Some(error.to_string())),
                        };
                        // The program chosen before stays choosable while it
                        // has no sound open; it is connected once it does.
                        let (saved, saved_name) = {
                            let prefs = prefs.borrow();
                            (
                                prefs.share_audio_app.clone(),
                                prefs.share_audio_app_name.clone(),
                            )
                        };
                        if let Some(key) = &saved
                            && !apps.iter().any(|candidate| &candidate.key == key)
                        {
                            apps.insert(
                                0,
                                AudioApp {
                                    key: key.clone(),
                                    name: format!(
                                        "{} (no sound right now)",
                                        saved_name.unwrap_or_else(|| key.clone())
                                    ),
                                },
                            );
                        }
                        filling.set(true);
                        if apps.is_empty() {
                            let text = match &problem {
                                Some(_) => "Could not list programs",
                                None => "No programs have sound open",
                            };
                            list.set_model(Some(&gtk::StringList::new(&[text])));
                            list.set_tooltip_text(problem.as_deref());
                        } else {
                            let names: Vec<&str> = apps
                                .iter()
                                .map(|candidate| candidate.name.as_str())
                                .collect();
                            list.set_model(Some(&gtk::StringList::new(&names)));
                            list.set_tooltip_text(None);
                            let index = saved
                                .and_then(|key| {
                                    apps.iter().position(|candidate| candidate.key == key)
                                })
                                .unwrap_or(0);
                            list.set_selected(index as u32);
                            list.set_sensitive(true);
                        }
                        filling.set(false);
                        if let Some(problem) = problem {
                            tracing::warn!(%problem, "could not list programs with sound");
                        }
                        let first = apps.get(list.selected() as usize).cloned();
                        *shown.borrow_mut() = apps;
                        // With nothing chosen before, the first one is.
                        if prefs.borrow().share_audio_app.is_none()
                            && let Some(first) = first
                        {
                            remember_program(app, &prefs, &first);
                            changed();
                        }
                    },
                );
            })
        };

        {
            let app = self.clone();
            let shown = shown.clone();
            let prefs = prefs.clone();
            let changed = changed.clone();
            list.connect_selected_notify(move |list| {
                if filling.get() {
                    return;
                }
                if let Some(chosen) = shown.borrow().get(list.selected() as usize) {
                    remember_program(&app, &prefs, chosen);
                    changed();
                }
            });
        }
        {
            let fill = fill.clone();
            refresh.connect_clicked(move |_| fill());
        }
        {
            let app = self.clone();
            let program = program.clone();
            let fill = fill.clone();
            let listed = Cell::new(false);
            mode.connect_selected_notify(move |row| {
                let chosen = row.selected();
                help.set_label(AUDIO_MODE_HELP[chosen as usize]);
                prefs.borrow_mut().share_audio = chosen;
                app.update_prefs(|prefs| prefs.share_audio = chosen);
                changed();
                program.set_visible(chosen == 2);
                if chosen == 2 && !listed.replace(true) {
                    fill();
                }
            });
        }
        if mode.selected() == 2 {
            fill();
        }

        // Boost on the user's own outgoing stream sound. 100 % sends it as
        // captured; higher makes only viewers hear it louder.
        let boost_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        boost_box.set_margin_top(10);
        boost_box.append(&caption("Shared Audio Boost"));
        let boost = gtk::Scale::with_range(
            gtk::Orientation::Horizontal,
            f64::from(STREAM_AUDIO_BOOST_MIN),
            f64::from(STREAM_AUDIO_BOOST_MAX),
            5.0,
        );
        let start_percent = (f64::from(saved_gain) * 100.0).clamp(
            f64::from(STREAM_AUDIO_BOOST_MIN),
            f64::from(STREAM_AUDIO_BOOST_MAX),
        );
        boost.set_value(start_percent);
                boost.set_draw_value(true);
        boost.set_value_pos(gtk::PositionType::Right);
        boost.add_css_class("kc-setting-slider");
        boost.set_format_value_func(|_, value| format!("{value:.0}%"));
        boost.set_hexpand(true);
        boost_box.append(&boost);
        let boost_help = gtk::Label::new(Some(
            "Louder for viewers only. Too much distorts.",
        ));
        boost_help.set_xalign(0.0);
        boost_help.set_wrap(true);
        boost_help.add_css_class("dim-label");
        boost_help.add_css_class("caption");
        boost_box.append(&boost_help);
        group.append(&boost_box);
        {
            let app = self.clone();
            boost.connect_value_changed(move |scale| {
                let gain = (scale.value() / 100.0) as f32;
                // Persist for the next stream, and apply live to one running.
                app.update_prefs(|prefs| prefs.stream_audio_gain = gain);
                let _ = app
                    .cmd_tx
                    .try_send(Command::SetStreamAudioGain { account, gain });
            });
        }

        group
    }

    /// The Go Live popout: what to share, an optional preview, and one-time
    /// stream settings. A previewed screen goes live without asking again.
    pub(crate) fn show_share_popup(self: &Rc<Self>, account: AccountId) {
        let Popout {
            dialog,
            page,
            action,
        } = popout("Share Your Screen", "Go Live");
        let prefs = Rc::new(RefCell::new(self.capture.borrow().clone()));
        let (preview, frame) = Preview::new("Choose & Preview", 230);
        page.append(&frame);

        let screens = ShareSources::from_index(self.capture.borrow().share_source);
        let source = gtk::DropDown::from_strings(&SOURCES);
        page.append(&caption("Share"));
        page.append(&source);

        // Cameras, listed when Camera is first chosen.
        let camera_list = gtk::DropDown::from_strings(&["Loading cameras…"]);
        camera_list.set_visible(false);
        page.append(&camera_list);
        let camera_access: Rc<RefCell<Option<CameraAccess>>> = Rc::new(RefCell::new(None));

        page.append(&self.stream_audio_controls(account, prefs.clone()));

        let selected_camera = {
            let access = camera_access.clone();
            let list = camera_list.clone();
            move || -> Option<(CameraAccess, u32)> {
                let access = access.borrow().clone()?;
                let node_id = access.cameras.get(list.selected() as usize)?.node_id;
                Some((access, node_id))
            }
        };

        // Starts the preview: the camera, or the screen picker.
        let start: Rc<dyn Fn()> = {
            let app = self.clone();
            let preview = preview.clone();
            let source = source.clone();
            let prefs = prefs.clone();
            let selected_camera = selected_camera.clone();
            Rc::new(move || {
                let settings = prefs.borrow().video_settings();
                if source.selected() == CAMERA_SOURCE {
                    let Some((access, node_id)) = selected_camera() else {
                        return;
                    };
                    start_camera_preview(
                        &app,
                        &preview,
                        Some(access),
                        CameraPick::Node(node_id),
                        settings,
                    );
                } else {
                    start_screen_preview(
                        &app,
                        &preview,
                        screens,
                        settings,
                    );
                }
            })
        };
        // A quality change restarts a camera preview. A screen preview stops
        // instead: its capture cannot be reopened without the picker, and it
        // must not go live with the old settings.
        let restart = {
            let preview = preview.clone();
            let start = start.clone();
            let source = source.clone();
            move || {
                if !preview.running() {
                    return;
                }
                if source.selected() == CAMERA_SOURCE {
                    start();
                } else {
                    preview.stop();
                }
            }
        };
        let apply: Apply = {
            let prefs = prefs.clone();
            let restart = restart.clone();
            Rc::new(move |change| {
                change(&mut prefs.borrow_mut());
                restart();
            })
        };
        let controls = quality_controls(&prefs.borrow().clone(), QualityFor::Stream, apply);
        page.append(&one_time_settings(
            self,
            &dialog,
            controls,
            "Stream Quality",
            true,
        ));

        let target = preview.clone();
        let begin = start.clone();
        preview.button.connect_clicked(move |_| {
            if target.running() {
                target.stop();
            } else {
                begin();
            }
        });

        let app = self.clone();
        let target = preview.clone();
        let list = camera_list.clone();
        let access_slot = camera_access.clone();
        source.connect_selected_notify(move |source| {
            // A different kind of source means a new pick.
            target.stop();
            let camera = source.selected() == CAMERA_SOURCE;
            list.set_visible(camera);
            target.set_idle_label(if camera {
                "Preview"
            } else {
                "Choose & Preview"
            });
            if camera && access_slot.borrow().is_none() {
                let list = list.clone();
                let access_slot = access_slot.clone();
                spawn_local(
                    &app,
                    kc_media::portal::request_cameras(),
                    move |app, result| {
                        let access = match result {
                            Ok(Some(access)) if !access.cameras.is_empty() => access,
                            Ok(_) => {
                                list.set_model(Some(&gtk::StringList::new(&[
                                    "No camera available",
                                ])));
                                return;
                            }
                            Err(error) => {
                                list.set_model(Some(&gtk::StringList::new(&[
                                    "No camera available",
                                ])));
                                app.set_status(&format!("Camera: {error}"));
                                return;
                            }
                        };
                        let names: Vec<&str> = access
                            .cameras
                            .iter()
                            .map(|camera| camera.name.as_str())
                            .collect();
                        list.set_model(Some(&gtk::StringList::new(&names)));
                        let saved = app.capture.borrow().camera.clone();
                        list.set_selected(
                            access
                                .cameras
                                .iter()
                                .position(|camera| camera.name == saved)
                                .unwrap_or(0) as u32,
                        );
                        *access_slot.borrow_mut() = Some(access);
                    },
                );
            }
        });
        let target = preview.clone();
        camera_list.connect_selected_notify(move |_| target.stop());

        let committed = Rc::new(Cell::new(false));
        let app = self.clone();
        let parent = dialog.clone();
        let done = committed.clone();
        let target = preview.clone();
        action.connect_clicked(move |_| {
            let settings = prefs.borrow().video_settings();
            let delay_ms = prefs.borrow().stream_delay_ms;
            let audio = prefs.borrow().audio_share();
            let stream_audio_gain = prefs.borrow().stream_audio_gain;
            if prefs.borrow().share_audio == 2 && audio.is_none() {
                app.set_status("Choose the program to share sound from");
                return;
            }
            // Carries the saved boost to the runtime so the stream starts at
            // it, even if the slider was not touched this time. Queued before
            // the start command, so it is read when the capture begins.
            let _ = app.cmd_tx.try_send(Command::SetStreamAudioGain {
                account,
                gain: stream_audio_gain,
            });
            if source.selected() == CAMERA_SOURCE {
                let Some((access, node_id)) = selected_camera() else {
                    app.set_status("No camera available");
                    return;
                };
                target.stop();
                let _ = app.cmd_tx.try_send(Command::StartStreamCamera {
                    account,
                    access,
                    node_id,
                    settings,
                    delay_ms,
                    audio,
                });
                app.set_status("Starting camera stream…");
            } else {
                // Go live with the capture being previewed, if there is one;
                // otherwise the session opens the picker.
                let capture = target.take_capture().map(Box::new);
                target.stop();
                let parent = app.window_identifier.borrow().clone();
                let _ = app.cmd_tx.try_send(Command::StartStream {
                    account,
                    parent,
                    settings,
                    delay_ms,
                    sources: screens,
                    capture,
                    audio,
                });
                app.set_status("Starting screen share…");
            }
            *app.live_stream.borrow_mut() = Some(crate::share_menu::LiveStream {
                account,
                prefs: prefs.borrow().clone(),
                camera: source.selected() == CAMERA_SOURCE,
            });
            done.set(true);
            parent.close();
        });

        let app = self.clone();
        dialog.connect_closed(move |_| {
            preview.stop();
            if !committed.get() {
                app.reset_stream_ui();
            }
        });
        dialog.present(Some(&self.window));
    }
}
