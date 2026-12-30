//! Where a stream's sound comes from on macOS. Core Audio records what
//! programs play, or everything but some of them (macOS 14.2 and later), so
//! nothing has to be routed. macOS asks once whether Kubecord may.

use std::ffi::{CStr, c_void};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSrc;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_audio::{
    AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart, AudioDeviceStop,
    AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice,
    AudioHardwareDestroyProcessTap, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, AudioObjectPropertySelector, CATapDescription, kAudioAggregateDeviceIsPrivateKey,
    kAudioAggregateDeviceNameKey, kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioProcessPropertyIsRunningOutput,
    kAudioProcessPropertyPID, kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey, kAudioTapPropertyFormat,
};
use objc2_core_audio_types::{AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSObject, NSString};

use crate::audio::Capture;
use crate::error::{Error, Result};

/// What the names of the devices made here begin with.
pub(super) const OWN_DEVICE: &str = "kubecord-stream-";

/// Where the stream's sound comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioShare {
    /// Everything but Kubecord itself.
    Desktop,
    /// One program's sound, by [`AudioApp::key`].
    Application { key: String },
    /// A patchbay's; there are none on macOS (not offered).
    Node,
}

/// A program with sound, as offered for [`AudioShare::Application`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioApp {
    /// Its name in lower case.
    pub key: String,
    pub name: String,
}

/// Whether one program's sound can be told from the rest.
pub fn tools_available() -> bool {
    true
}

fn address(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// A property that is one plain value.
///
/// # Safety
///
/// The property is a `T`, and `T` may hold any bytes.
pub(super) unsafe fn value<T: Default>(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Option<T> {
    let (mut address, mut value, mut size) = (address(selector), T::default(), size_of::<T>() as u32);
    // SAFETY: no more than `size` is written.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut address),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    (status == 0 && size as usize == size_of::<T>()).then_some(value)
}

/// A program Core Audio knows.
struct Process {
    object: AudioObjectID,
    pid: i32,
}

fn processes() -> Vec<Process> {
    let (mut address, mut size) = (address(kAudioHardwarePropertyProcessObjectList), 0);
    let system = kAudioObjectSystemObject as AudioObjectID;
    // SAFETY: the list is as many ids as fit in the size asked for first.
    let objects = unsafe {
        let asked = AudioObjectGetPropertyDataSize(
            system,
            NonNull::from(&mut address),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
        );
        if asked != 0 || size == 0 {
            return Vec::new();
        }
        let mut objects = vec![0 as AudioObjectID; size as usize / size_of::<AudioObjectID>()];
        let Some(first) = NonNull::new(objects.as_mut_ptr()) else {
            return Vec::new();
        };
        let got = AudioObjectGetPropertyData(
            system,
            NonNull::from(&mut address),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            first.cast(),
        );
        if got != 0 {
            return Vec::new();
        }
        objects.truncate(size as usize / size_of::<AudioObjectID>());
        objects
    };
    objects
        .into_iter()
        .filter_map(|object| {
            // SAFETY: a process id.
            let pid = unsafe { value::<i32>(object, kAudioProcessPropertyPID) }?;
            Some(Process { object, pid })
        })
        .collect()
}

/// The process the user would name for `pid`: Safari for the one that plays
/// its pages' sound.
fn responsible_for(pid: i32) -> i32 {
    type Responsible = unsafe extern "C" fn(i32) -> i32;
    // SAFETY: looked up by name, as it is in no header; it takes and gives a
    // process id.
    let found = unsafe {
        let function = libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_get_pid_responsible_for_pid".as_ptr());
        (!function.is_null()).then(|| std::mem::transmute::<*mut c_void, Responsible>(function)(pid))
    };
    found.filter(|found| *found > 0).unwrap_or(pid)
}

fn path_of(pid: i32) -> Option<String> {
    let mut path = vec![0_u8; 4096];
    // SAFETY: writes no more than it is told.
    let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    path.truncate(usize::try_from(length).ok().filter(|length| *length > 0)?);
    String::from_utf8(path).ok()
}

/// `Google Chrome` for any program inside `Google Chrome.app`, and the file's
/// name for one outside of any app.
fn name_of(path: &str) -> Option<String> {
    let parts = || path.split('/').filter(|part| !part.is_empty());
    parts()
        .find_map(|part| part.strip_suffix(".app"))
        .or_else(|| parts().next_back())
        .map(str::to_owned)
}

fn app_of(pid: i32) -> Option<AudioApp> {
    let name = name_of(&path_of(responsible_for(pid))?)?;
    Some(AudioApp { key: name.to_lowercase(), name })
}

/// The programs that have sound open, without Kubecord.
pub fn applications() -> Result<Vec<AudioApp>> {
    let own = std::process::id() as i32;
    let mut apps: Vec<AudioApp> = processes()
        .into_iter()
        .filter(|process| process.pid != own)
        // SAFETY: a number, 0 or 1.
        .filter(|process| unsafe { value::<u32>(process.object, kAudioProcessPropertyIsRunningOutput) } == Some(1))
        .filter_map(|process| app_of(process.pid))
        .collect();
    apps.sort_by(|a, b| a.key.cmp(&b.key));
    apps.dedup_by(|a, b| a.key == b.key);
    Ok(apps)
}

/// What a tap records.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Heard {
    AllBut(Vec<AudioObjectID>),
    Only(Vec<AudioObjectID>),
}

/// What to record for `share` now; none while the program is not open.
fn heard(share: &AudioShare) -> Option<Heard> {
    let own = std::process::id() as i32;
    let of = |wanted: &dyn Fn(i32) -> bool| {
        let mut objects: Vec<_> =
            processes().into_iter().filter(|process| wanted(process.pid)).map(|process| process.object).collect();
        objects.sort_unstable();
        objects
    };
    match share {
        AudioShare::Desktop => Some(Heard::AllBut(of(&|pid| pid == own))),
        AudioShare::Application { key } => {
            let objects = of(&|pid| pid != own && app_of(pid).is_some_and(|app| app.key == *key));
            (!objects.is_empty()).then_some(Heard::Only(objects))
        }
        AudioShare::Node => None,
    }
}

fn checked(what: &str, status: i32) -> Result<()> {
    if status == 0 { Ok(()) } else { Err(Error::Message(format!("{what} failed ({status})"))) }
}

/// A tap and the device it is read through, which must outlive its reader.
#[derive(Default)]
struct Tap {
    tap: AudioObjectID,
    device: AudioObjectID,
    reader: AudioDeviceIOProcID,
    /// What the reader is given; freed after it is gone.
    target: Option<Box<AppSrc>>,
}

// SAFETY: ids and a function; Core Audio takes them on any thread.
unsafe impl Send for Tap {}

/// Called by Core Audio with what was played.
unsafe extern "C-unwind" fn read(
    _device: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _input_time: NonNull<AudioTimeStamp>,
    _output: NonNull<AudioBufferList>,
    _output_time: NonNull<AudioTimeStamp>,
    target: *mut c_void,
) -> i32 {
    // SAFETY: the list and the source are there for as long as this runs. The
    // tap is the device's only input, and its samples lie in one buffer.
    unsafe {
        let (list, source) = (input.as_ref(), &*target.cast::<AppSrc>());
        if list.mNumberBuffers >= 1 {
            let heard = &list.mBuffers[0];
            if !heard.mData.is_null() && heard.mDataByteSize > 0 {
                let bytes = std::slice::from_raw_parts(heard.mData.cast::<u8>(), heard.mDataByteSize as usize);
                let _ = source.push_buffer(gst::Buffer::from_slice(bytes.to_vec()));
            }
        }
    }
    0
}

fn key(key: &CStr) -> Retained<NSString> {
    NSString::from_str(&key.to_string_lossy())
}

/// Objective-C's own dictionary of `entries`.
fn dictionary(entries: &[(&CStr, &NSObject)]) -> Retained<NSDictionary<NSString, NSObject>> {
    let keys: Vec<_> = entries.iter().map(|(name, _)| key(name)).collect();
    let keys: Vec<&NSString> = keys.iter().map(|key| &**key).collect();
    let values: Vec<&NSObject> = entries.iter().map(|(_, value)| *value).collect();
    NSDictionary::from_slices(&keys, &values)
}

impl Tap {
    /// Starts recording `heard` into `source`.
    fn start(heard: &Heard, source: AppSrc) -> Result<Self> {
        // Whatever was made is taken down again when a step fails.
        let mut own = Self::default();
        let numbers = |objects: &[AudioObjectID]| {
            let numbers: Vec<_> = objects.iter().map(|object| NSNumber::new_u32(*object)).collect();
            NSArray::from_retained_slice(&numbers)
        };
        // SAFETY: the documented order: a tap, a device of its own around it
        // that nobody else sees, and a reader on that.
        unsafe {
            let description = match heard {
                Heard::AllBut(objects) => CATapDescription::initStereoGlobalTapButExcludeProcesses(
                    CATapDescription::alloc(),
                    &numbers(objects),
                ),
                Heard::Only(objects) => {
                    CATapDescription::initStereoMixdownOfProcesses(CATapDescription::alloc(), &numbers(objects))
                }
            };
            description.setPrivate(true);
            checked("recording what is played", AudioHardwareCreateProcessTap(Some(&description), &mut own.tap))?;
            let format = value::<Format>(own.tap, kAudioTapPropertyFormat)
                .ok_or_else(|| Error::Message("the sound's format is unknown".into()))?
                .0;
            source.set_caps(Some(
                &gst::Caps::builder("audio/x-raw")
                    .field("format", "F32LE")
                    .field("layout", "interleaved")
                    .field("rate", format.mSampleRate as i32)
                    .field("channels", format.mChannelsPerFrame as i32)
                    .build(),
            ));

            let tap_uid = description.UUID().UUIDString();
            let yes = NSNumber::new_bool(true);
            let sub_tap =
                dictionary(&[(kAudioSubTapUIDKey, &tap_uid), (kAudioSubTapDriftCompensationKey, &yes)]);
            let taps = NSArray::from_retained_slice(&[sub_tap]);
            let uid = NSString::from_str(&format!("{OWN_DEVICE}{tap_uid}"));
            let name = NSString::from_str("Kubecord stream");
            let device = dictionary(&[
                (kAudioAggregateDeviceUIDKey, &uid),
                (kAudioAggregateDeviceNameKey, &name),
                (kAudioAggregateDeviceIsPrivateKey, &yes),
                (kAudioAggregateDeviceTapAutoStartKey, &yes),
                (kAudioAggregateDeviceTapListKey, &taps),
            ]);
            // NSDictionary is CFDictionary.
            let device: &CFDictionary = &*Retained::as_ptr(&device).cast();
            checked("the recording device", AudioHardwareCreateAggregateDevice(device, NonNull::from(&mut own.device)))?;
            let target: *mut AppSrc = &mut **own.target.insert(Box::new(source));
            checked(
                "the recording device's reader",
                AudioDeviceCreateIOProcID(own.device, Some(read), target.cast(), NonNull::from(&mut own.reader)),
            )?;
            checked("starting to record", AudioDeviceStart(own.device, own.reader))?;
        }
        Ok(own)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: in the order they need each other; ids of 0 were not made.
        unsafe {
            if self.reader.is_some() {
                AudioDeviceStop(self.device, self.reader);
                AudioDeviceDestroyIOProcID(self.device, self.reader);
            }
            if self.device != 0 {
                AudioHardwareDestroyAggregateDevice(self.device);
            }
            if self.tap != 0 {
                AudioHardwareDestroyProcessTap(self.tap);
            }
        }
    }
}

struct Format(AudioStreamBasicDescription);

impl Default for Format {
    fn default() -> Self {
        // SAFETY: numbers only.
        Self(unsafe { std::mem::zeroed() })
    }
}

const LINE: &str = "appsrc name=src is-live=true do-timestamp=true format=time max-buffers=50 leaky-type=downstream \
     ! audioconvert ! audioresample \
     ! audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved \
     ! appsink name=sink sync=false max-buffers=8 drop=true";

/// What is recorded now. The tap goes first: its reader feeds the capture.
struct Recording {
    _tap: Tap,
    _capture: Capture,
}

fn record(heard: &Heard, deliver: impl FnMut(Vec<i16>) + Send + 'static) -> Result<Recording> {
    let mut source = None;
    let capture = Capture::start_configured(LINE, deliver, |pipeline| {
        source = pipeline.by_name("src").and_then(|source| source.downcast::<AppSrc>().ok());
    })?;
    let source = source.ok_or_else(|| Error::Message("sound appsrc missing".into()))?;
    Ok(Recording { _tap: Tap::start(heard, source)?, _capture: capture })
}

/// How often it is checked that the programs are still the same.
const FOLLOW: Duration = Duration::from_millis(1500);

/// Sound being recorded for a stream.
pub struct SharedSound {
    stop: Arc<AtomicBool>,
    follower: Option<std::thread::JoinHandle<()>>,
}

impl SharedSound {
    /// Starts capturing `share` in 20 ms stereo frames.
    pub fn start(share: &AudioShare, on_frame: impl FnMut(Vec<i16>) + Send + 'static) -> Result<Self> {
        if *share == AudioShare::Node {
            return Err(Error::Message("there is no patchbay on macOS".into()));
        }
        let on_frame = Arc::new(Mutex::new(on_frame));
        let deliver = move |frame| {
            if let Ok(mut on_frame) = on_frame.lock() {
                on_frame(frame);
            }
        };
        // The first is made here, so that a refusal is told.
        let mut now = heard(share);
        let mut recording = now.as_ref().map(|heard| record(heard, deliver.clone())).transpose()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, share) = (stop.clone(), share.clone());
        // Follows the program when it is closed and opened again, and leaves
        // Kubecord's own sound out from when it first plays.
        let follower = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                std::thread::park_timeout(FOLLOW);
                let next = heard(&share);
                if next == now || stopped.load(Ordering::Relaxed) {
                    continue;
                }
                drop(recording.take());
                if let Some(heard) = &next {
                    match record(heard, deliver.clone()) {
                        Ok(started) => recording = Some(started),
                        Err(error) => tracing::warn!(%error, "could not record the sound"),
                    }
                }
                now = next;
            }
        });
        Ok(Self { stop, follower: Some(follower) })
    }
}

impl Drop for SharedSound {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(follower) = self.follower.take() {
            follower.thread().unpark();
            let _ = follower.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_named_after_their_app() {
        let helper = "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper.app/Contents/MacOS/Helper";
        assert_eq!(name_of(helper).as_deref(), Some("Google Chrome"));
        assert_eq!(name_of("/usr/bin/afplay").as_deref(), Some("afplay"));
        assert_eq!(name_of(""), None);
    }
}
