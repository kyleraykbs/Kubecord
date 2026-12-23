//! The JNI side of a call's video: `io.github.kyleraykbs.kubecord.CallVideo`,
//! which captures, encodes and decodes, and hands H.264 in and out.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jni::objects::{GlobalRef, JByteArray, JClass, JIntArray, JObject, JShortArray, JString, JValue};
use jni::sys::{jboolean, jbyteArray, jint, jlong};
use jni::{JNIEnv, JavaVM};
use kc_app::media::video::VideoSettings;
use kc_audio::plug::PLAY_SAMPLES;
use kc_video::feed::VideoFeed;
use kc_video::frames::is_keyframe;
use kc_video::h264::picture_size;
use kc_video::plug::{self, Capture, Incoming, Kind, Next, Phone, Picture};

/// `CallVideo.Phone`, called from the sessions' threads.
struct Listener {
    vm: JavaVM,
    object: GlobalRef,
}

impl Listener {
    fn tell(&self, method: &str, signature: &str, arguments: &[JValue]) {
        let told = (|| -> jni::errors::Result<()> {
            let mut env = self.vm.attach_current_thread()?;
            let result = env.call_method(self.object.as_obj(), method, signature, arguments);
            if env.exception_check()? {
                env.exception_describe()?;
                env.exception_clear()?;
            }
            result.map(|_| ())
        })();
        if let Err(error) = told {
            tracing::warn!(method, %error, "the phone's video side failed");
        }
    }

    fn picture(&self, method: &str, capture: u64, screen: bool, picture: Picture) {
        let number = |value: u32| JValue::Int(value as jint);
        self.tell(
            method,
            "(JZIIII)V",
            &[
                JValue::Long(capture as jlong),
                JValue::Bool(u8::from(screen)),
                number(picture.width),
                number(picture.height),
                number(picture.fps),
                number(picture.kbps),
            ],
        );
    }
}

impl Phone for Listener {
    fn start(&self, capture: u64, kind: Kind, picture: Picture) {
        self.picture("start", capture, kind == Kind::Screen, picture);
    }

    fn change(&self, capture: u64, picture: Picture) {
        self.picture("change", capture, false, picture);
    }

    fn keyframe(&self, capture: u64) {
        self.tell("keyframe", "(J)V", &[JValue::Long(capture as jlong)]);
    }

    fn stop(&self, capture: u64) {
        self.tell("stop", "(J)V", &[JValue::Long(capture as jlong)]);
    }

    fn still(&self, keyframe: &[u8]) -> Option<Vec<u8>> {
        let mut env = self.vm.attach_current_thread().ok()?;
        let (width, height) = picture_size(keyframe)?;
        let bytes = env.byte_array_from_slice(keyframe).ok()?;
        let arguments = [JValue::Object(&bytes), JValue::Int(width as jint), JValue::Int(height as jint)];
        let answer = env.call_method(self.object.as_obj(), "still", "([BII)[B", &arguments);
        if env.exception_check().ok()? {
            env.exception_clear().ok()?;
            return None;
        }
        let answer = answer.and_then(|answer| answer.l()).ok().filter(|answer| !answer.is_null())?;
        env.convert_byte_array(JByteArray::from(answer)).ok()
    }

    fn sound(&self, on: bool) {
        self.tell("sound", "(Z)V", &[JValue::Bool(u8::from(on))]);
    }
}

/// Plugs the phone's camera, screen and codecs in, once.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallVideo_attach(env: JNIEnv, _: JClass, phone: JObject) {
    if let (Ok(vm), Ok(object)) = (env.get_java_vm(), env.new_global_ref(phone)) {
        plug::set_phone(Listener { vm, object });
    }
}

/// One frame of a capture's encoder.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallVideo_encoded(env: JNIEnv, _: JClass, capture: jlong, frame: JByteArray) {
    if let Ok(frame) = env.convert_byte_array(&frame) {
        plug::encoded(capture as u64, &frame);
    }
}

/// A capture cannot start or go on.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallVideo_failed(mut env: JNIEnv, _: JClass, capture: jlong, why: JString) {
    if let Ok(why) = env.get_string(&why) {
        plug::failed(capture as u64, why.into());
    }
}

/// 20 ms of what the shared apps play.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallVideo_heard(env: JNIEnv, _: JClass, samples: JShortArray) {
    let mut frame = [0i16; PLAY_SAMPLES];
    if env.get_short_array_region(&samples, 0, &mut frame).is_ok() {
        kc_audio::plug::shared(&mut frame);
    }
}

/// The next frame of an arriving video, waiting for it a while. `about`
/// gets whether the video is over, whether this is a keyframe, and a
/// keyframe's width and height. `null` when none came.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallVideo_next(
    env: JNIEnv,
    _: JClass,
    video: jlong,
    millis: jint,
    about: JIntArray,
) -> jbyteArray {
    let tell = |over: bool, key: bool, (width, height): (u32, u32)| {
        let _ = env.set_int_array_region(&about, 0, &[jint::from(over), jint::from(key), width as jint, height as jint]);
    };
    match plug::next(video as u64, Duration::from_millis(millis.max(0) as u64)) {
        Next::Frame(frame) => {
            let key = is_keyframe(&frame);
            tell(false, key, if key { picture_size(&frame) } else { None }.unwrap_or_default());
            env.byte_array_from_slice(&frame).map_or(std::ptr::null_mut(), |array| array.into_raw())
        }
        next => {
            tell(matches!(next, Next::Closed), false, (0, 0));
            std::ptr::null_mut()
        }
    }
}

/// For the tests on a phone: a capture whose frames come back as someone's
/// video, which is the number returned. Off: 0.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_CallVideo_loopback(
    _: JNIEnv,
    _: JClass,
    on: jboolean,
    screen: jboolean,
    height: jint,
    fps: jint,
) -> jlong {
    static RUNNING: Mutex<Option<(Capture, Incoming)>> = Mutex::new(None);
    let Ok(mut running) = RUNNING.lock() else { return 0 };
    *running = None;
    if on != 0 {
        let settings = VideoSettings {
            width: height as u32 * 16 / 9,
            height: height as u32,
            fps: fps as u32,
            ..VideoSettings::default()
        };
        let feed = Arc::new(VideoFeed::default());
        let incoming = Incoming::new(feed.clone());
        let kind = if screen != 0 { Kind::Screen } else { Kind::Camera };
        let capture = Capture::start(kind, &settings, move |frame| {
            let key = is_keyframe(&frame.data);
            feed.push(frame.data, key);
        });
        *running = capture.map(|capture| (capture, incoming));
    }
    running.as_ref().map_or(0, |(_, incoming)| incoming.id as jlong)
}
