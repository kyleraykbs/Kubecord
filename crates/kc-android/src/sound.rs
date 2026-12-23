//! The JNI side of a call's sound: `io.github.kyleraykbs.kubecord.CallSound`,
//! whose recorder and player threads hand frames in and out.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use jni::JNIEnv;
use jni::objects::{JClass, JShortArray};
use jni::sys::jboolean;
use kc_audio::plug::{self, CAPTURE_SAMPLES, PLAY_SAMPLES, Plug};
use kc_audio::send::Outlet;

/// One frame of the microphone.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallSound_captured(
    env: JNIEnv,
    _: JClass,
    samples: JShortArray,
) {
    let mut frame = [0i16; CAPTURE_SAMPLES];
    if env.get_short_array_region(&samples, 0, &mut frame).is_ok() {
        plug::captured(&frame);
    }
}

/// Fills one frame to play.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallSound_play(env: JNIEnv, _: JClass, samples: JShortArray) {
    let mut frame = [0i16; PLAY_SAMPLES];
    plug::play(&mut frame);
    let _ = env.set_short_array_region(&samples, 0, &frame);
}

/// The recorder stopped for a while.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallSound_stopped(_: JNIEnv, _: JClass) {
    plug::capture_stopped();
}

/// A call with oneself, for the tests on a phone: what the microphone sends
/// comes back as someone else's voice, silent unless `heard`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallSound_loopback(_: JNIEnv, _: JClass, on: jboolean, heard: jboolean) {
    static CALL: OnceLock<Mutex<Option<Arc<Plug>>>> = OnceLock::new();
    let Ok(mut call) = CALL.get_or_init(Mutex::default).lock() else { return };
    *call = None;
    if on != 0 {
        let back = Arc::new(Mutex::new(Weak::new()));
        let outlet = Loopback {
            back: back.clone(),
            sequence: AtomicU32::new(0),
        };
        *call = Plug::new(outlet, |_| {}).ok();
        if let (Some(plug), Ok(mut back)) = (&*call, back.lock()) {
            plug.people.set_master_volume(if heard != 0 { 1.0 } else { 0.0 });
            *back = Arc::downgrade(plug);
        }
    }
}

struct Loopback {
    back: Arc<Mutex<Weak<Plug>>>,
    sequence: AtomicU32,
}

impl Outlet for Loopback {
    fn packet(&self, opus: Vec<u8>, _: u32) {
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        if let Some(plug) = self.back.lock().ok().and_then(|back| back.upgrade()) {
            plug.people.push(1, 1, sequence as u16, sequence.wrapping_mul(960), &opus);
        }
    }
    fn skip(&self, _: u32) {}
    fn end(&self, _: u32) {}
}
