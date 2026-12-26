//! Live video from a call: a decoder drawing into something GTK can show.

use std::sync::{Arc, Mutex};

use gstreamer as gst;
use gstreamer_video as gst_video;
use gstreamer::prelude::*;
use gtk::gdk;

use kc_media::decode::{VideoDecoder, VideoFeed};

/// Prepares a `gtk4paintablesink`, before it is used.
///
/// It takes pictures in plain memory: it offers decoders shared memory
/// (udmabuf) that a card can read from, and GTK's Vulkan renderer never lets
/// go of one such picture of each video.
///
/// And colours are shown as sent, as browsers do. GTK would convert them from
/// a television's brightness curve to a computer screen's, which washes
/// everything out: a grey of 128 was drawn as 140.
pub(crate) fn prepare_sink(sink: &gst::Element) {
    // Windows' sink offers other memory; untested there.
    if cfg!(not(target_os = "linux")) {
        return;
    }
    let Some(pad) = sink.static_pad("sink") else { return };
    // Pull: after the sink has answered.
    pad.add_probe(gst::PadProbeType::QUERY_DOWNSTREAM | gst::PadProbeType::PULL, |_, info| {
        if let Some(query) = info.query_mut()
            && let gst::QueryViewMut::Allocation(query) = query.view_mut()
        {
            while query.allocation_pools().next().is_some() {
                query.remove_nth_allocation_pool(0);
            }
            while query.allocation_params().next().is_some() {
                query.remove_nth_allocation_param(0);
            }
        }
        if let Some(query) = info.query_mut()
            && let gst::QueryViewMut::Caps(query) = query.view_mut()
            && let Some(caps) = query.result_owned()
        {
            query.set_result(&whole_blocks(caps));
        }
        gst::PadProbeReturn::Ok
    });
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
        let shown = info.event().and_then(|event| match event.view() {
            gst::EventView::Caps(caps) => as_sent(caps.caps()),
            _ => None,
        });
        if let (Some(caps), Some(event)) = (shown, info.event_mut()) {
            *event = gst::event::Caps::builder(&caps).seqnum(event.seqnum()).build();
        }
        gst::PadProbeReturn::Ok
    });
}

/// `caps` without odd sizes in formats that share a colour between pixels:
/// GTK 4.22 makes no picture of those, and the sink then shows nothing.
fn whole_blocks(mut caps: gst::Caps) -> gst::Caps {
    let shares = |format: &str| {
        format.parse::<gst_video::VideoFormat>().is_ok_and(|format| {
            let about = gst_video::VideoFormatInfo::from_format(format);
            about.w_sub().iter().chain(about.h_sub()).any(|&by| by > 0)
        })
    };
    let even = gst::Caps::builder("video/x-raw")
        .field("width", gst::IntRange::with_step(2, i32::MAX - 1, 2))
        .field("height", gst::IntRange::with_step(2, i32::MAX - 1, 2))
        .build();
    let mut all = gst::Caps::new_empty();
    for (structure, features) in caps.make_mut().iter_with_features() {
        let mut one = gst::Caps::new_empty();
        one.make_mut().append_structure_full(structure.to_owned(), Some(features.to_owned()));
        let formats: Vec<String> = match structure.value("format") {
            Ok(value) => value.get::<gst::List>().map_or_else(
                |_| value.get::<String>().into_iter().collect(),
                |list| list.iter().filter_map(|format| format.get().ok()).collect(),
            ),
            Err(_) => Vec::new(),
        };
        let (shared, own): (Vec<_>, Vec<_>) = formats.into_iter().partition(|format| shares(format));
        // On the graphics card any size will do.
        if shared.is_empty() || !features.is_equal(&gst::CapsFeatures::new([gst::CAPS_FEATURE_MEMORY_SYSTEM_MEMORY])) {
            all.merge(one);
            continue;
        }
        let of = |formats: Vec<String>| {
            let mut some = one.clone();
            some.make_mut().set("format", gst::List::new(formats));
            some
        };
        all.merge(of(shared).intersect(&even));
        if !own.is_empty() {
            all.merge(of(own));
        }
    }
    all
}

/// `caps` with the screen's own primaries and brightness curve, for video in
/// the usual range (not HDR). None if there is nothing to change.
fn as_sent(caps: &gst::CapsRef) -> Option<gst::Caps> {
    use gst_video::{VideoColorPrimaries, VideoColorimetry, VideoTransferFunction};
    let about = caps.structure(0)?;
    let colours = match about.get::<&str>("colorimetry") {
        Ok(colours) => colours.parse::<VideoColorimetry>().ok()?,
        // Not said: by the size, as GStreamer does. RGB needs nothing.
        Err(_) => {
            let format = about.get::<&str>("format").unwrap_or_default();
            if format != "DMA_DRM" && format.parse::<gst_video::VideoFormat>().is_ok_and(|format| gst_video::VideoFormatInfo::from_format(format).is_rgb()) {
                return None;
            }
            let large = about.get::<i32>("height").is_ok_and(|height| height > 576);
            if large { "bt709" } else { "bt601" }.parse().ok()?
        }
    };
    if matches!(colours.transfer(), VideoTransferFunction::Smpte2084 | VideoTransferFunction::AribStdB67) {
        return None;
    }
    let shown = VideoColorimetry::new(colours.range(), colours.matrix(), VideoTransferFunction::Srgb, VideoColorPrimaries::Bt709);
    let mut caps = caps.to_owned();
    caps.make_mut().set("colorimetry", shown.to_string());
    Some(caps)
}

/// `picture` with what it needs in front of it. On Linux GTK itself takes
/// what decoders make, from the graphics card or memory, and converts it
/// while drawing.
#[cfg(target_os = "linux")]
fn shown_through(picture: &gst::Element) -> Option<gst::Element> {
    prepare_sink(picture);
    Some(picture.clone())
}

#[cfg(not(target_os = "linux"))]
fn shown_through(picture: &gst::Element) -> Option<gst::Element> {
    let paintable = picture.property::<gdk::Paintable>("paintable");
    // With OpenGL the colour conversion runs on the GPU; without it, a
    // software converter sits in front of the picture.
    let has_gl = paintable.find_property("gl-context").is_some()
        && paintable
            .property::<Option<gdk::GLContext>>("gl-context")
            .is_some();
    tracing::debug!(has_gl, "starting live video");
    if has_gl {
        gst::ElementFactory::make("glsinkbin").property("sink", picture).build().ok()
    } else {
        let convert = gst::ElementFactory::make("videoconvert").build().ok()?;
        let bin = gst::Bin::new();
        bin.add_many([&convert, picture]).ok()?;
        convert.link(picture).ok()?;
        let pad = gst::GhostPad::with_target(&convert.static_pad("sink")?).ok()?;
        bin.add_pad(&pad).ok()?;
        Some(bin.upcast())
    }
}

/// One person's camera or stream being decoded for display.
pub(crate) struct LiveVideo {
    pub feed: Arc<VideoFeed>,
    pub paintable: gdk::Paintable,
    decoder: Arc<Mutex<Decoder>>,
}

/// Decoders start and stop on threads of their own: setting up the graphics
/// card or waiting for a driver would hold the window.
enum Decoder {
    Starting,
    Running(VideoDecoder),
    Failed,
    /// Not wanted any more.
    Over,
}

impl LiveVideo {
    /// Starts decoding `feed`. Must run on the GTK thread: the picture the
    /// decoder draws into belongs to it.
    pub(crate) fn start(feed: Arc<VideoFeed>) -> Option<Self> {
        crate::stalls::step("a video starts", || Self::start_now(feed))
    }

    fn start_now(feed: Arc<VideoFeed>) -> Option<Self> {
        if let Err(error) = kc_media::init() {
            tracing::warn!(%error, "gstreamer unavailable for live video");
            return None;
        }
        let picture = gst::ElementFactory::make("gtk4paintablesink")
            // Show each frame when it arrives rather than on a clock.
            .property("sync", false)
            .build()
            .ok()?;
        let paintable = picture.property::<gdk::Paintable>("paintable");
        let sink = shown_through(&picture)?;
        let decoder = Arc::new(Mutex::new(Decoder::Starting));
        let (slot, into) = (decoder.clone(), feed.clone());
        let start = move || {
            let started = match VideoDecoder::start(into, &sink) {
                Ok(started) => Decoder::Running(started),
                Err(error) => {
                    tracing::warn!(%error, "could not start live video decoder");
                    Decoder::Failed
                }
            };
            let mut slot = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            // Closed meanwhile: it stops here.
            let unwanted = if matches!(*slot, Decoder::Over) { Some(started) } else { *slot = started; None };
            drop(slot);
            drop(unwanted);
        };
        std::thread::Builder::new().name("kc-video-start".to_owned()).spawn(start).ok()?;
        Some(Self { feed, paintable, decoder })
    }

    fn with_decoder<T>(&self, read: impl FnOnce(&VideoDecoder) -> T) -> Option<T> {
        match &*self.decoder.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) {
            Decoder::Running(decoder) => Some(read(decoder)),
            _ => None,
        }
    }

    fn decoded(&self) -> u64 {
        self.with_decoder(VideoDecoder::decoded).unwrap_or(0)
    }

    /// What has arrived for this video, and how many frames were shown.
    pub(crate) fn stats(&self) -> (kc_media::decode::FeedStats, u64) {
        (self.feed.stats(), self.decoded())
    }

    /// Whether the graphics card decodes it.
    #[cfg(test)]
    fn on_card(&self) -> bool {
        self.with_decoder(VideoDecoder::on_card).unwrap_or(false)
    }

    /// Frames received and frames decoded so far.
    pub(crate) fn progress(&self) -> (u64, u64) {
        (self.feed.pushed(), self.decoded())
    }
}

impl Drop for LiveVideo {
    fn drop(&mut self) {
        let mut slot = self.decoder.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Decoder::Running(decoder) = std::mem::replace(&mut *slot, Decoder::Over) {
            let stop = move || drop(decoder);
            let _ = std::thread::Builder::new().name("kc-video-stop".to_owned()).spawn(stop);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use gtk::prelude::*;

    use super::*;

    /// The frames of what `source` (a launch line) makes, as Discord sends
    /// them.
    fn frames(source: &str) -> Vec<Vec<u8>> {
        kc_media::init().unwrap();
        let pipeline = gst::parse::launch(&format!(
            "{source} ! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au \
             ! fakesink name=out sync=false signal-handoffs=true"
        ))
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let made: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let into = made.clone();
        pipeline.by_name("out").unwrap().connect("handoff", false, move |values| {
            let buffer = values[1].get::<gst::Buffer>().unwrap();
            into.lock().unwrap().push(buffer.map_readable().unwrap().to_vec());
            None
        });
        pipeline.set_state(gst::State::Playing).unwrap();
        let ended = pipeline
            .bus()
            .unwrap()
            .timed_pop_filtered(gst::ClockTime::from_seconds(120), &[gst::MessageType::Eos, gst::MessageType::Error]);
        assert!(matches!(ended.unwrap().view(), gst::MessageView::Eos(_)));
        pipeline.set_state(gst::State::Null).unwrap();
        std::mem::take(&mut made.lock().unwrap())
    }

    fn bars(width: u32, height: u32, count: u32) -> Vec<Vec<u8>> {
        let matrix = if height >= 720 { "bt709" } else { "bt601" };
        frames(&format!(
            "videotestsrc num-buffers={count} pattern=smpte \
             ! video/x-raw,format=I420,width={width},height={height},framerate=30/1,colorimetry={matrix} \
             ! x264enc tune=zerolatency speed-preset=veryfast bitrate=8000 key-int-max=30 \
             ! video/x-h264,profile=constrained-baseline"
        ))
    }

    fn turn(for_ms: u64) {
        let until = Instant::now() + Duration::from_millis(for_ms);
        while Instant::now() < until {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn window(child: &gtk::Picture, width: i32, height: i32) -> gtk::Window {
        let window = gtk::Window::builder().default_width(width).default_height(height).child(child).build();
        window.present();
        turn(300);
        window
    }

    /// The pixels `video` shows, as RGBA.
    fn seen(video: &LiveVideo, window: &gtk::Window) -> (i32, i32, Vec<u8>) {
        let (width, height) = (video.paintable.intrinsic_width(), video.paintable.intrinsic_height());
        let snapshot = gtk::Snapshot::new();
        video.paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        let node = snapshot.to_node().expect("a picture");
        let area = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
        let texture = window.renderer().unwrap().render_texture(node, Some(&area));
        let mut download = gdk::TextureDownloader::new(&texture);
        download.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = download.download_bytes();
        assert_eq!(stride, width as usize * 4);
        (width, height, bytes.to_vec())
    }

    fn known_decoders() -> Vec<String> {
        std::env::var("KC_DECODERS").map(|names| names.split(',').map(str::to_owned).collect()).unwrap_or_default()
    }

    /// Colours in between come out as they went in, whatever the size of the
    /// video: nothing is adapted to another kind of screen.
    #[gtk::test]
    fn colours_are_shown_as_sent() {
        if !gtk::is_initialized() {
            return;
        }
        kc_media::decoders::use_only(&known_decoders().iter().map(String::as_str).collect::<Vec<_>>());
        let picture = gtk::Picture::new();
        let window = window(&picture, 640, 360);
        for (width, height, matrix) in [(640, 360, "bt601"), (1280, 720, "bt709")] {
            for colour in [[0x80, 0x80, 0x80], [0x30, 0x30, 0x30], [0x40, 0x60, 0x90], [0xc0, 0x50, 0x40]] {
                let [red, green, blue] = colour;
                let stream = frames(&format!(
                    "videotestsrc num-buffers=3 pattern=solid-color foreground-color=0xff{red:02x}{green:02x}{blue:02x} \
                     ! video/x-raw,format=I420,width={width},height={height},framerate=30/1,colorimetry={matrix} \
                     ! x264enc tune=zerolatency bitrate=8000 ! video/x-h264,profile=constrained-baseline"
                ));
                let feed = Arc::new(VideoFeed::default());
                let video = LiveVideo::start(feed.clone()).unwrap();
                picture.set_paintable(Some(&video.paintable));
                for frame in &stream {
                    feed.push(frame.clone(), kc_media::video::is_keyframe(frame));
                }
                let began = Instant::now();
                while video.paintable.intrinsic_width() != width && began.elapsed() < Duration::from_secs(20) {
                    turn(20);
                }
                turn(300);
                let (_, _, pixels) = seen(&video, &window);
                let at = pixels.len() / 8 * 4 + width as usize * 2;
                let got = &pixels[at..at + 3];
                assert!(got.iter().zip(colour).all(|(got, sent): (&u8, u8)| got.abs_diff(sent) < 6), "{matrix} {colour:02x?} {got:02x?}");
            }
        }
        kc_media::decoders::use_only(&[]);
    }

    /// Each decoder of KC_DECODERS shows what the processor's does, through
    /// size changes in one stream: `KC_RENDERER=gl KC_DECODERS=vah264dec
    /// cargo test -p kc-ui live:: -- --ignored`.
    #[gtk::test]
    #[ignore = "needs a graphics card"]
    fn the_card_shows_the_same_picture() {
        let picture = gtk::Picture::new();
        let window = window(&picture, 640, 360);
        let sizes = [(1280, 720), (1920, 1080), (854, 480), (606, 1080), (1366, 768), (322, 182), (2560, 1440), (640, 360)];
        let streams: Vec<_> = sizes.iter().map(|&(width, height)| bars(width, height, 6)).collect();
        let show = |decoder: &[&str]| {
            kc_media::decoders::use_only(decoder);
            let feed = Arc::new(VideoFeed::default());
            let video = LiveVideo::start(feed.clone()).unwrap();
            picture.set_paintable(Some(&video.paintable));
            let mut pictures = Vec::new();
            for stream in &streams {
                for frame in stream {
                    feed.push(frame.clone(), kc_media::video::is_keyframe(frame));
                    turn(20);
                }
                turn(200);
                pictures.push(seen(&video, &window));
            }
            assert_eq!(video.progress().0, video.progress().1, "{decoder:?}: every frame at once");
            (pictures, video.on_card())
        };
        let (expected, _) = show(&[]);
        // The processor's are the bars, in their colours.
        let colours = [[255, 255, 255], [255, 255, 0], [0, 255, 255], [0, 255, 0], [255, 0, 255], [255, 0, 0], [0, 0, 255]];
        for (width, height, pixels) in &expected {
            for (bar, colour) in colours.iter().enumerate() {
                let start = ((height / 4 * width + width * (2 * bar as i32 + 1) / 14) * 4) as usize;
                let seen = &pixels[start..start + 3];
                assert!(seen.iter().zip(colour).all(|(seen, right): (&u8, &u8)| seen.abs_diff(*right) < 8), "{width}x{height} {bar}: {seen:?}");
            }
        }
        for decoder in known_decoders() {
            let (got, on_card) = show(&[&decoder]);
            assert!(on_card, "{decoder} fell back");
            for ((size, expected), got) in sizes.iter().zip(&expected).zip(&got) {
                assert_eq!((expected.0, expected.1), (size.0 as i32, size.1 as i32));
                assert_eq!((got.0, got.1), (expected.0, expected.1), "{decoder}");
                let off = |range: std::ops::Range<usize>| {
                    let far: Vec<u8> =
                        expected.2[range.clone()].iter().zip(&got.2[range]).map(|(a, b)| a.abs_diff(*b)).collect();
                    let mean = far.iter().map(|&far| f64::from(far)).sum::<f64>() / far.len() as f64;
                    (mean, far.iter().filter(|&&far| far > 24).count() as f64 / far.len() as f64)
                };
                let row = size.0 as usize * 4;
                let (whole, last_rows) = (off(0..expected.2.len()), off(expected.2.len() - 2 * row..expected.2.len()));
                eprintln!("{decoder} {size:?}: off by {whole:?}, last rows {last_rows:?}");
                assert!(whole.0 < 2.0 && whole.1 < 0.02, "{decoder} {size:?} {whole:?}");
                assert!(last_rows.0 < 3.0 && last_rows.1 < 0.03, "{decoder} {size:?} {last_rows:?}");
            }
        }
        kc_media::decoders::use_only(&[]);
    }

    /// Nothing of a video stays when it ends: pipelines, decoders, pictures.
    #[gtk::test]
    #[ignore = "a measurement; KC_DECODERS needs a graphics card"]
    fn an_ended_video_leaves_nothing() {
        let picture = gtk::Picture::new();
        let _window = window(&picture, 640, 360);
        let decoders = known_decoders();
        kc_media::decoders::use_only(&decoders.iter().map(String::as_str).collect::<Vec<_>>());
        let stream = bars(1920, 1080, 10);
        let resident = || {
            let pages = std::fs::read_to_string("/proc/self/statm").unwrap();
            pages.split(' ').nth(1).unwrap().parse::<f64>().unwrap() * 4096.0 / 1048576.0
        };
        let held = || (resident(), std::fs::read_dir("/proc/self/fd").unwrap().count(), std::fs::read_dir("/proc/self/task").unwrap().count());
        let mut seen = Vec::new();
        for round in 0..40 {
            let feed = Arc::new(VideoFeed::default());
            let video = LiveVideo::start(feed.clone()).unwrap();
            assert_eq!(video.on_card(), !decoders.is_empty());
            picture.set_paintable(Some(&video.paintable));
            for frame in &stream {
                feed.push(frame.clone(), kc_media::video::is_keyframe(frame));
                turn(10);
            }
            picture.set_paintable(None::<&gdk::Paintable>);
            drop(video);
            turn(100);
            if round % 10 == 9 {
                seen.push(held());
                println!("after {}: {:.0} MB, {} files, {} threads", round + 1, seen.last().unwrap().0, seen.last().unwrap().1, seen.last().unwrap().2);
            }
        }
        let (early, late) = (seen[1], seen[3]);
        assert!(late.0 < early.0 + 40.0 && late.1 <= early.1 + 10 && late.2 <= early.2 + 4, "{seen:?}");
    }

    /// What showing KC_BENCH (an H.264 file, played at 60 a second) costs.
    #[gtk::test]
    #[ignore = "a measurement"]
    fn cost_of_a_stream() {
        let all = frames(&format!("filesrc location={}", std::env::var("KC_BENCH").unwrap()));
        let decoders = known_decoders();
        kc_media::decoders::use_only(&decoders.iter().map(String::as_str).collect::<Vec<_>>());
        let picture = gtk::Picture::new();
        let window = window(&picture, 1600, 900);
        eprintln!("drawing with {}", window.renderer().unwrap().type_());
        let feed = Arc::new(VideoFeed::default());
        let began = Instant::now();
        let video = LiveVideo::start(feed.clone()).unwrap();
        let started_ms = began.elapsed().as_secs_f32() * 1000.0;
        picture.set_paintable(Some(&video.paintable));
        // When each frame went in: the picture shown is the one last decoded.
        let pushed: Arc<Mutex<Vec<Instant>>> = Arc::default();
        let delays: Rc<RefCell<Vec<f32>>> = Rc::default();
        let (last, into) = (pushed.clone(), delays.clone());
        let decoded = loop {
            if let Some(counter) = video.with_decoder(VideoDecoder::counter) {
                break counter;
            }
            turn(5);
        };
        video.paintable.connect_invalidate_contents(move |_| {
            let made = decoded.load(std::sync::atomic::Ordering::Relaxed) as usize;
            if let Some(at) = made.checked_sub(1).and_then(|last_made| last.lock().unwrap().get(last_made).copied()) {
                into.borrow_mut().push(at.elapsed().as_secs_f32() * 1000.0);
            }
        });
        use crate::player::tests::used;
        let into = feed.clone();
        let pusher = std::thread::spawn(move || {
            let began = Instant::now();
            for (index, frame) in all.into_iter().enumerate() {
                let due = Duration::from_micros(index as u64 * 16_667);
                std::thread::sleep(due.saturating_sub(began.elapsed()));
                let keyframe = kc_media::video::is_keyframe(&frame);
                pushed.lock().unwrap().push(Instant::now());
                into.push(frame, keyframe);
            }
        });
        let ran = Instant::now();
        let mut first = None;
        let mut from = None;
        while !pusher.is_finished() {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_micros(300));
            if first.is_none() && !delays.borrow().is_empty() {
                first = Some(ran.elapsed().as_secs_f32() * 1000.0);
            }
            if from.is_none() && ran.elapsed() > Duration::from_secs(2) {
                from = Some((used(), Instant::now()));
            }
        }
        let (before, at) = from.unwrap();
        let percent = (used() - before) / at.elapsed().as_secs_f64() * 100.0;
        let mut delays = delays.borrow().clone();
        let shown = delays.len();
        delays.sort_by(f32::total_cmp);
        println!(
            "{decoders:?} on_card={} processor={percent:.1}% start={started_ms:.1}ms first={first:.1?}ms \
             delay median={:.2} p95={:.2} worst={:.2} ms shown={shown} stats={:?}",
            video.on_card(),
            delays[shown / 2],
            delays[shown * 95 / 100],
            delays[shown - 1],
            video.progress(),
        );
    }
}
