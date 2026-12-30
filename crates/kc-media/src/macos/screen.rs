//! macOS's own picker for a screen, a window or a program, and the pictures
//! of what was chosen (ScreenCaptureKit). What is chosen there may be
//! captured without the permission to record everything.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSrc;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, Message, define_class, msg_send};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSError, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCContentSharingPicker, SCContentSharingPickerConfiguration, SCContentSharingPickerMode,
    SCContentSharingPickerObserver, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamOutput,
    SCStreamOutputType,
};
use tokio::sync::oneshot;

use crate::error::{Error, Result};
use crate::sources::ShareSources;

/// What was chosen. While one is around, macOS lists Kubecord as sharing.
pub(crate) struct Chosen(Retained<SCContentFilter>);

// SAFETY: a filter is not changed once the picker has given it out, and
// ScreenCaptureKit takes it on any thread.
unsafe impl Send for Chosen {}
// SAFETY: as above.
unsafe impl Sync for Chosen {}

/// How many choices are in use: the picker is let go after the last.
static IN_USE: AtomicUsize = AtomicUsize::new(0);

impl Chosen {
    fn new(filter: &SCContentFilter) -> Self {
        IN_USE.fetch_add(1, Ordering::SeqCst);
        Self(filter.retain())
    }
}

impl Drop for Chosen {
    fn drop(&mut self) {
        IN_USE.fetch_sub(1, Ordering::SeqCst);
        DispatchQueue::main().exec_async(let_go);
    }
}

type Answer = std::result::Result<Chosen, Error>;

struct Asked(Mutex<Option<oneshot::Sender<Answer>>>);

impl Asked {
    fn answer(&self, answer: Answer) {
        if let Some(asked) = self.0.lock().ok().and_then(|mut asked| asked.take()) {
            let _ = asked.send(answer);
        }
        DispatchQueue::main().exec_async(|| {
            stop_asking();
            let_go();
        });
    }
}

define_class!(
    // SAFETY: NSObject has no demands on what derives from it, and this has
    // no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "KubecordPickerObserver"]
    #[ivars = Asked]
    struct Observer;

    unsafe impl NSObjectProtocol for Observer {}

    unsafe impl SCContentSharingPickerObserver for Observer {
        #[unsafe(method(contentSharingPicker:didCancelForStream:))]
        fn cancelled(&self, _picker: &SCContentSharingPicker, _stream: Option<&SCStream>) {
            self.ivars().answer(Err(Error::Cancelled));
        }

        #[unsafe(method(contentSharingPicker:didUpdateWithFilter:forStream:))]
        fn chosen(&self, _picker: &SCContentSharingPicker, filter: &SCContentFilter, _stream: Option<&SCStream>) {
            self.ivars().answer(Ok(Chosen::new(filter)));
        }

        #[unsafe(method(contentSharingPickerStartDidFailWithError:))]
        fn failed(&self, error: &NSError) {
            self.ivars().answer(Err(Error::Message(format!("the screen picker did not open: {}", error.localizedDescription()))));
        }
    }
);

thread_local! {
    /// The main thread's: who waits for the picker.
    static ASKING: RefCell<Option<Retained<Observer>>> = const { RefCell::new(None) };
}

/// On the main thread.
fn stop_asking() {
    if let Some(observer) = ASKING.take() {
        // SAFETY: on the main thread, with an observer that was added.
        unsafe { SCContentSharingPicker::sharedPicker().removeObserver(ProtocolObject::from_ref(&*observer)) };
    }
}

/// Lets the picker go once nothing needs it. On the main thread.
fn let_go() {
    if IN_USE.load(Ordering::SeqCst) == 0 && ASKING.with_borrow(Option::is_none) {
        // SAFETY: on the main thread.
        unsafe { SCContentSharingPicker::sharedPicker().setActive(false) };
    }
}

/// On the main thread.
fn ask(sources: ShareSources, asked: oneshot::Sender<Answer>) {
    // One that was left unanswered is off.
    stop_asking();
    let window = SCContentSharingPickerMode::SingleWindow | SCContentSharingPickerMode::SingleApplication;
    let screen = SCContentSharingPickerMode::SingleDisplay;
    let observer = Observer::alloc().set_ivars(Asked(Mutex::new(Some(asked))));
    // SAFETY: NSObject's `init`, and the picker on the main thread.
    unsafe {
        let observer: Retained<Observer> = msg_send![super(observer), init];
        let picker = SCContentSharingPicker::sharedPicker();
        let wanted = SCContentSharingPickerConfiguration::new();
        wanted.setAllowedPickerModes(match sources {
            ShareSources::Screen => screen,
            ShareSources::Window => window,
            ShareSources::ScreenOrWindow => window | screen,
        });
        wanted.setAllowsChangingSelectedContent(false);
        picker.setDefaultConfiguration(&wanted);
        picker.addObserver(ProtocolObject::from_ref(&*observer));
        ASKING.set(Some(observer));
        picker.setActive(true);
        picker.present();
    }
}

/// Shows the picker and waits for the choice.
pub(crate) async fn choose(sources: ShareSources) -> Result<Chosen> {
    let (asked, answer) = oneshot::channel();
    DispatchQueue::main().exec_async(move || ask(sources, asked));
    // Gone without an answer: asked again somewhere else.
    answer.await.unwrap_or(Err(Error::Cancelled))
}

/// Where the pictures go.
struct Sink {
    source: AppSrc,
    size: (usize, usize),
    /// The latest, sent again while nothing changes on the screen.
    latest: Mutex<Option<(gst::Buffer, Instant)>>,
    stopped: AtomicBool,
}

impl Sink {
    fn push(&self, buffer: gst::Buffer) {
        if let Ok(mut latest) = self.latest.lock() {
            *latest = Some((buffer.copy(), Instant::now()));
        }
        let _ = self.source.push_buffer(buffer);
    }

    fn fail(&self, reason: &str) {
        if !self.stopped.load(Ordering::Relaxed) {
            gst::element_error!(self.source, gst::ResourceError::Read, ("{reason}"));
        }
    }
}

/// NV12 rows padded to four bytes, as GStreamer lays them out.
fn stride(width: usize) -> usize {
    width.next_multiple_of(4)
}

/// Copies `rows` rows of `width` bytes, leaving out the padding they have.
///
/// # Safety
///
/// `from` holds `rows` rows of `from_stride` bytes, `width` at most.
unsafe fn copy_rows(to: &mut [u8], to_stride: usize, from: *const u8, from_stride: usize, width: usize, rows: usize) {
    for (row, line) in to.chunks_mut(to_stride).take(rows).enumerate() {
        // SAFETY: within what the caller vouches for.
        line[..width].copy_from_slice(unsafe { std::slice::from_raw_parts(from.add(row * from_stride), width) });
    }
}

/// A copy of the picture; none if it is not NV12 of `size`.
fn picture(pixels: &CVPixelBuffer, (width, height): (usize, usize)) -> Option<gst::Buffer> {
    if CVPixelBufferGetPlaneCount(pixels) != 2
        || CVPixelBufferGetWidth(pixels) != width
        || CVPixelBufferGetHeight(pixels) != height
    {
        return None;
    }
    let to_stride = stride(width);
    let mut data = vec![0; to_stride * height * 3 / 2];
    // SAFETY: locked while it is read, and unlocked the same way.
    unsafe {
        if CVPixelBufferLockBaseAddress(pixels, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let (bright, colour) = data.split_at_mut(to_stride * height);
        for (plane, to, rows) in [(0, bright, height), (1, colour, height / 2)] {
            let from = CVPixelBufferGetBaseAddressOfPlane(pixels, plane).cast::<u8>().cast_const();
            let from_stride = CVPixelBufferGetBytesPerRowOfPlane(pixels, plane);
            if !from.is_null() && from_stride >= width {
                copy_rows(to, to_stride, from, from_stride, width, rows);
            }
        }
        CVPixelBufferUnlockBaseAddress(pixels, CVPixelBufferLockFlags::ReadOnly);
    }
    Some(gst::Buffer::from_mut_slice(data))
}

define_class!(
    // SAFETY: NSObject has no demands on what derives from it, and this has
    // no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "KubecordScreenOutput"]
    #[ivars = Arc<Sink>]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind != SCStreamOutputType::Screen {
                return;
            }
            // Without a picture when nothing changed.
            // SAFETY: a sample as ScreenCaptureKit gives it out.
            let Some(pixels) = (unsafe { sample.image_buffer() }) else {
                return;
            };
            if let Some(buffer) = picture(&pixels, self.ivars().size) {
                self.ivars().push(buffer);
            }
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _stream: &SCStream, error: &NSError) {
            self.ivars().fail(&format!("macOS stopped the sharing: {}", error.localizedDescription()));
        }
    }
);

/// How long the picture may stay the same before it is sent again, so that
/// the stream goes on.
const REPEAT: Duration = Duration::from_secs(1);

/// A capture that runs.
pub(crate) struct Capture {
    stream: Retained<SCStream>,
    sink: Arc<Sink>,
    _output: Retained<Output>,
    _queue: DispatchRetained<DispatchQueue>,
    repeater: Option<std::thread::JoinHandle<()>>,
}

// SAFETY: a stream may be started and stopped on any thread; the output is
// only held.
unsafe impl Send for Capture {}
// SAFETY: as above; nothing is done through a shared reference.
unsafe impl Sync for Capture {}

impl Capture {
    /// Captures what was chosen into `source`, scaled into `size` with its
    /// shape kept.
    pub(crate) fn start(chosen: &Chosen, source: AppSrc, (width, height): (u32, u32), fps: u32) -> Result<Self> {
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "NV12")
            .field("width", width as i32)
            .field("height", height as i32)
            .field("framerate", gst::Fraction::new(0, 1))
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
            .field("colorimetry", "bt709")
            .build();
        source.set_caps(Some(&caps));
        let sink = Arc::new(Sink {
            source,
            size: (width as usize, height as usize),
            latest: Mutex::new(None),
            stopped: AtomicBool::new(false),
        });
        let queue = DispatchQueue::new("io.github.kyleraykbs.Kubecord.screen", None);
        let output = Output::alloc().set_ivars(sink.clone());
        // SAFETY: NSObject's `init`, and a stream set up before it starts.
        let (stream, output) = unsafe {
            let output: Retained<Output> = msg_send![super(output), init];
            let settings = SCStreamConfiguration::new();
            settings.setWidth(width as usize);
            settings.setHeight(height as usize);
            settings.setMinimumFrameInterval(CMTime::new(1, fps.max(1) as i32));
            // NV12 in video range ("420v"), what the encoders take.
            settings.setPixelFormat(u32::from_be_bytes(*b"420v"));
            settings.setColorMatrix(objc2_core_graphics::kCGDisplayStreamYCbCrMatrix_ITU_R_709_2);
            settings.setScalesToFit(true);
            settings.setPreservesAspectRatio(true);
            settings.setShowsCursor(true);
            settings.setQueueDepth(5);
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &chosen.0,
                &settings,
                Some(ProtocolObject::from_ref(&*output)),
            );
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|error| Error::Message(format!("screen capture: {}", error.localizedDescription())))?;
            let started = sink.clone();
            let started = RcBlock::new(move |error: *mut NSError| {
                // SAFETY: an error or null.
                if let Some(error) = error.as_ref() {
                    started.fail(&format!("the screen could not be captured: {}", error.localizedDescription()));
                }
            });
            stream.startCaptureWithCompletionHandler(Some(&started));
            (stream, output)
        };
        let repeated = sink.clone();
        let repeater = std::thread::Builder::new()
            .name("kc-screen-repeat".to_owned())
            .spawn(move || {
                while !repeated.stopped.load(Ordering::Relaxed) {
                    std::thread::park_timeout(REPEAT / 4);
                    let due = repeated.latest.lock().ok().and_then(|latest| {
                        latest.as_ref().filter(|(_, at)| at.elapsed() >= REPEAT).map(|(buffer, _)| buffer.copy())
                    });
                    if let Some(buffer) = due {
                        repeated.push(buffer);
                    }
                }
            })
            .ok();
        Ok(Self { stream, sink, _output: output, _queue: queue, repeater })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.sink.stopped.store(true, Ordering::Relaxed);
        // SAFETY: a stream that was started; one that has stopped by itself
        // only says so.
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
        if let Some(repeater) = self.repeater.take() {
            repeater.thread().unpark();
            let _ = repeater.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_lose_their_padding() {
        let from = [1, 2, 3, 9, 9, 4, 5, 6, 9, 9];
        let mut to = [0; 8];
        // SAFETY: two rows of five bytes.
        unsafe { copy_rows(&mut to, 4, from.as_ptr(), 5, 3, 2) };
        assert_eq!(to, [1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!((stride(1280), stride(854)), (1280, 856));
    }
}
