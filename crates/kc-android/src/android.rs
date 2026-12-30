//! The JNI entry points of `io.github.kyleraykbs.kubecord.Core`.

use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;

use jni::objects::{JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jbyteArray, jlong, jstring};
use jni::{JNIEnv, JavaVM};

use crate::app::App;

static APP: OnceLock<App> = OnceLock::new();

/// Starts the core: `config` is `{"files", "cache", "timezone"}`, `listener`
/// has `onEvent(String)`, called from any thread. Later calls do nothing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_Core_start(
    mut env: JNIEnv,
    _: JClass,
    config: JString,
    listener: JObject,
) {
    if APP.get().is_some() {
        return;
    }
    let started = (|| -> jni::errors::Result<()> {
        let config: String = env.get_string(&config)?.into();
        let vm = env.get_java_vm()?;
        let listener = env.new_global_ref(listener)?;
        let cache = serde_json::from_str::<serde_json::Value>(&config).ok().and_then(|config| Some(config["cache"].as_str()?.to_owned()));
        start_logging(cache.as_deref());
        let app = App::start(&config, move |event| {
            if tell(&vm, listener.as_obj(), event).is_err() {
                tracing::warn!("an event did not reach the interface");
            }
        });
        let _ = APP.set(app);
        Ok(())
    })();
    if let Err(error) = started {
        let _ = env.throw_new("java/lang/IllegalStateException", error.to_string());
    }
}

fn tell(vm: &JavaVM, listener: &JObject, event: &str) -> jni::errors::Result<()> {
    let mut env = vm.attach_current_thread()?;
    let text = env.new_string(event)?;
    let result = env.call_method(listener, "onEvent", "(Ljava/lang/String;)V", &[JValue::Object(&text)]);
    if env.exception_check()? {
        env.exception_clear()?;
    }
    result.map(|_| ())
}

/// One request, answered at once ([`App::call`]). `null` on a failure.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_Core_call(
    mut env: JNIEnv,
    _: JObject,
    request: JString,
) -> jstring {
    let answer = (|| {
        let request: String = env.get_string(&request).ok()?.into();
        let app = APP.get()?;
        let answer = catch_unwind(AssertUnwindSafe(|| app.call(&request))).ok()?;
        env.new_string(answer).ok()
    })();
    answer.map_or(std::ptr::null_mut(), |text| text.into_raw())
}

/// A picture's bytes, downloaded as the desktop downloads them. Blocks: call
/// it off the main thread. `null` on a failure.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_Core_media(
    mut env: JNIEnv,
    _: JClass,
    url: JString,
) -> jbyteArray {
    let bytes = (|| {
        let url: String = env.get_string(&url).ok()?.into();
        let app = APP.get()?;
        let bytes = catch_unwind(AssertUnwindSafe(|| app.media(&url))).ok()??;
        env.byte_array_from_slice(&bytes).ok()
    })();
    bytes.map_or(std::ptr::null_mut(), |array| array.into_raw())
}

/// Downloads a file to a path ([`App::save`]). Blocks. False on a failure.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_Core_save(
    mut env: JNIEnv,
    _: JClass,
    url: JString,
    path: JString,
) -> jboolean {
    let saved = (|| {
        let url: String = env.get_string(&url).ok()?.into();
        let path: String = env.get_string(&path).ok()?.into();
        let app = APP.get()?;
        catch_unwind(AssertUnwindSafe(|| app.save(&url, &path))).ok()
    })();
    jboolean::from(saved == Some(true))
}

/// Part of a video ([`App::media_part`]). Blocks. `null` on a failure.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_kyleraykbs_kubecord_Core_mediaPart(
    mut env: JNIEnv,
    _: JClass,
    url: JString,
    start: jlong,
    end: jlong,
) -> jbyteArray {
    let bytes = (|| {
        let url: String = env.get_string(&url).ok()?.into();
        let (start, end) = (u64::try_from(start).ok()?, u64::try_from(end).ok()?);
        let app = APP.get().filter(|_| start <= end)?;
        let bytes = catch_unwind(AssertUnwindSafe(|| app.media_part(&url, start, end))).ok()??;
        env.byte_array_from_slice(&bytes).ok()
    })();
    bytes.map_or(std::ptr::null_mut(), |array| array.into_raw())
}

/// Warnings go to logcat under the tag `kubecord`; what happens, to the log
/// file in `cache`.
fn start_logging(cache: Option<&str>) {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::{EnvFilter, Layer, fmt};

    if let Some(cache) = cache {
        crate::logging::begin(std::path::Path::new(cache));
    }
    const FILE: &str = "warn,kubecord=info,kc_app=info,kc_core=info,kc_http=info,kc_gateway=info,kc_voice=info,kc_audio=info,kc_video=info,kc_state=info";
    let logcat = fmt::layer().with_ansi(false).without_time().with_writer(|| Logcat).with_filter(EnvFilter::new("warn"));
    let file = fmt::layer().with_ansi(false).with_writer(|| crate::logging::Writer).with_filter(EnvFilter::new(FILE));
    let _ = tracing_subscriber::registry().with(logcat).with(file).try_init();
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        tracing::error!(place = panic.location().map(ToString::to_string), "a part of the program failed: {}", panic.payload_as_str().unwrap_or("no reason given"));
        usual(panic);
    }));
}

struct Logcat;

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(priority: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
}

impl Write for Logcat {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let line = String::from_utf8_lossy(bytes).trim_end().replace('\0', "");
        if let Ok(line) = std::ffi::CString::new(line) {
            const WARN: i32 = 5;
            // SAFETY: both strings are NUL-terminated and outlive the call.
            unsafe { __android_log_write(WARN, c"kubecord".as_ptr(), line.as_ptr()) };
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
