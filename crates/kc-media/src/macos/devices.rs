//! The microphones and speakers, as macOS lists them. GStreamer's provider
//! opens each device to look at it, which asks for the microphone as Kubecord
//! starts and waits until that is answered.

use std::ptr::NonNull;

use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID, AudioObjectPropertyAddress,
    AudioObjectPropertyScope, AudioObjectPropertySelector, kAudioDevicePropertyDeviceUID, kAudioDevicePropertyIsHidden,
    kAudioDevicePropertyStreams, kAudioHardwarePropertyDevices, kAudioObjectPropertyElementMain, kAudioObjectPropertyName,
    kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeInput, kAudioObjectPropertyScopeOutput,
    kAudioObjectSystemObject,
};
use objc2_core_foundation::{CFRetained, CFString};

use super::share_audio::{OWN_DEVICE, value};
use crate::devices::AudioDevice;

pub(crate) fn inputs() -> Vec<AudioDevice> {
    with_streams(kAudioObjectPropertyScopeInput)
}

pub(crate) fn outputs() -> Vec<AudioDevice> {
    with_streams(kAudioObjectPropertyScopeOutput)
}

fn with_streams(scope: AudioObjectPropertyScope) -> Vec<AudioDevice> {
    ids(kAudioObjectSystemObject as AudioObjectID, kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal)
        .into_iter()
        .filter(|&device| !ids(device, kAudioDevicePropertyStreams, scope).is_empty())
        // SAFETY: a number.
        .filter(|&device| unsafe { value::<u32>(device, kAudioDevicePropertyIsHidden) } != Some(1))
        .filter_map(|device| {
            let name = text(device, kAudioDevicePropertyDeviceUID)?;
            let label = text(device, kAudioObjectPropertyName).unwrap_or_else(|| name.clone());
            (!name.starts_with(OWN_DEVICE)).then_some(AudioDevice { name, label })
        })
        .collect()
}

fn text(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Option<String> {
    // SAFETY: the address of a string, which is ours to let go.
    unsafe {
        let string = value::<usize>(object, selector)?;
        Some(CFRetained::from_raw(NonNull::new(string as *mut CFString)?).to_string())
    }
}

fn ids(object: AudioObjectID, selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> Vec<AudioObjectID> {
    let mut address = AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain };
    let mut size = 0;
    // SAFETY: as many ids are written as fit in the size asked for first.
    unsafe {
        let asked = AudioObjectGetPropertyDataSize(object, NonNull::from(&mut address), 0, std::ptr::null(), NonNull::from(&mut size));
        let mut found = vec![0 as AudioObjectID; size as usize / size_of::<AudioObjectID>()];
        let Some(first) = NonNull::new(found.as_mut_ptr()).filter(|_| asked == 0 && !found.is_empty()) else {
            return Vec::new();
        };
        let got = AudioObjectGetPropertyData(object, NonNull::from(&mut address), 0, std::ptr::null(), NonNull::from(&mut size), first.cast());
        if got != 0 {
            return Vec::new();
        }
        found.truncate(size as usize / size_of::<AudioObjectID>());
        found
    }
}
