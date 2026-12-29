//! Starting GStreamer without ever holding up the window.
//!
//! The first start loads every plugin to see what it offers, and some of
//! them talk to the graphics driver, which can hang. So plugins are read in
//! a process of its own ([`helper`]), with a limit for each: one that hangs
//! is stopped, tried once more and then left out. The program itself only
//! reads the list that comes out. Encoders and decoders are tried out the
//! same way before a call uses them.
//!
//! Until that is done [`init`] waits, except on the main thread, where it
//! fails at once: the interface asks [`pending`] first.

use std::collections::HashMap;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant, SystemTime};

use gstreamer as gst;
use gstreamer::prelude::*;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_TERMINATE, TerminateProcess};

use crate::error::{Error, Result};

/// How long one plugin may take to load. GStreamer tries it a second time.
const PLUGIN_LIMIT: Duration = Duration::from_secs(10);
/// How long reading all of them may take.
const SCAN_LIMIT: Duration = Duration::from_secs(240);
/// How long GStreamer may take to start in this process, which has the list.
const START_LIMIT: Duration = Duration::from_secs(20);
/// How long an encoder or decoder may be tried.
const TRIAL_LIMIT: Duration = Duration::from_secs(15);
/// What hung or failed is tried again after this long.
const TRY_AGAIN: Duration = Duration::from_secs(7 * 24 * 3600);

const ARGUMENT: &str = "--media-helper";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Reading every plugin takes seconds, just as the window opens for the
/// first time after an update: the window goes first.
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

/// The decoder for what others share, by the card (DXVA).
pub(crate) const DECODER: &str = "d3d11h264dec";

enum State {
    /// Nobody called [`start`]: tests and tools.
    Unmanaged,
    Starting,
    Ready,
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Unmanaged);
static CHANGED: Condvar = Condvar::new();
static BEGAN: OnceLock<Instant> = OnceLock::new();
static MAIN: OnceLock<ThreadId> = OnceLock::new();
static TRIALS: OnceLock<HashMap<String, std::result::Result<u64, String>>> = OnceLock::new();

fn set(state: State) {
    if let Ok(mut now) = STATE.lock() {
        *now = state;
    }
    CHANGED.notify_all();
}

/// Whether media is still starting, so that using it should wait.
pub fn pending() -> bool {
    STATE.lock().is_ok_and(|state| matches!(*state, State::Starting))
}

/// GStreamer, once it is there. Waits for it, except on the main thread.
pub(crate) fn init() -> Result<()> {
    let plain = || gst::init().map_err(|error| Error::Message(format!("gstreamer init: {error}")));
    let Ok(state) = STATE.lock() else { return plain() };
    let main = MAIN.get() == Some(&std::thread::current().id());
    if main && matches!(*state, State::Starting) {
        return Err(Error::Message("sound and video are still getting ready".into()));
    }
    let limit = SCAN_LIMIT + START_LIMIT;
    let Ok((state, _)) = CHANGED.wait_timeout_while(state, limit, |state| matches!(state, State::Starting)) else {
        return plain();
    };
    match &*state {
        State::Ready => Ok(()),
        State::Starting => Err(Error::Message("sound and video did not get ready".into())),
        State::Failed(reason) => Err(Error::Message(reason.clone())),
        State::Unmanaged => {
            drop(state);
            plain()
        }
    }
}

/// Where the packaged program keeps its plugins, and its lists of them.
struct Places {
    program: PathBuf,
    plugins: PathBuf,
    scanner: PathBuf,
    cache: PathBuf,
}

impl Places {
    /// None in a build that is not packaged: it uses what the developer
    /// has set.
    fn find() -> Option<Self> {
        let program = std::env::current_exe().ok()?;
        let root = program.parent()?.parent()?;
        let plugins = root.join("lib").join("gstreamer-1.0");
        let scanner = root.join("libexec").join("gstreamer-1.0").join("gst-plugin-scanner.exe");
        let cache = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("kubecord").join("cache");
        plugins.is_dir().then(|| Self {
            plugins,
            scanner,
            cache,
            program: program.clone(),
        })
    }

    fn registry(&self) -> PathBuf {
        self.cache.join("gstreamer-registry.bin")
    }

    /// What the list was made for: another program, place or version needs
    /// a new one.
    fn stamp(&self) -> String {
        let about = std::fs::metadata(&self.program).ok();
        let changed = about
            .as_ref()
            .and_then(|about| about.modified().ok())
            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
        format!(
            "2 {} {} {}",
            about.map_or(0, |about| about.len()),
            changed.map_or(0, |time| time.as_secs()),
            self.program.display()
        )
    }
}

/// Keeps GStreamer to the plugins in Kubecord's own folder: settings that
/// another program left in the environment would replace them. Call it first
/// thing in `main`, before any thread exists.
pub fn prepare() {
    let _ = BEGAN.set(Instant::now());
    let Some(places) = Places::find() else { return };
    // SAFETY: no other thread exists yet, as promised above.
    unsafe {
        for name in ["GST_PLUGIN_PATH", "GST_PLUGIN_PATH_1_0", "GST_PLUGIN_SYSTEM_PATH"] {
            std::env::remove_var(name);
        }
        std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", &places.plugins);
        std::env::set_var("GST_PLUGIN_SCANNER_1_0", &places.scanner);
        std::env::set_var("GST_REGISTRY_1_0", places.registry());
        // The list is only read here; the helper makes it.
        std::env::set_var("GST_REGISTRY_UPDATE", "no");
    }
}

/// How long the program has been running.
pub fn running_for() -> Duration {
    BEGAN.get().map(Instant::elapsed).unwrap_or_default()
}

/// Lets every wait in this process end within a millisecond. Windows' own
/// step is 15.6 ms, about a whole frame at 60 a second: pictures and sound
/// would come unevenly. GTK asks for this only while something is animated.
fn exact_waits() {
    use windows::Win32::Media::timeBeginPeriod;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
    };
    // Windows 11 would go back to its own step while the window is covered or
    // minimized, with a call still going on.
    let keep = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    // SAFETY: plain calls; `keep` outlives the one it is passed to.
    let (kept, asked) = unsafe {
        let kept = SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            std::ptr::from_ref(&keep).cast(),
            size_of_val(&keep) as u32,
        );
        (kept.is_ok(), timeBeginPeriod(1))
    };
    let began = Instant::now();
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(1));
    }
    let five_waits_ms = began.elapsed().as_secs_f32() * 1000.0;
    tracing::info!(granted = asked == 0, kept_when_covered = kept, five_waits_ms, "waits of a millisecond");
}

/// Starts media on a thread of its own. Call it on the main thread.
pub fn start() {
    let _ = MAIN.set(std::thread::current().id());
    exact_waits();
    set(State::Starting);
    std::thread::spawn(|| {
        let places = Places::find();
        if let Some(places) = &places
            && let Err(reason) = read_plugins(places)
        {
            tracing::warn!(reason, "the media plugins could not be read; no sound or video until the next start");
            set(State::Failed(format!("the media plugins could not be read: {reason}")));
            return;
        }
        let (done, waiting) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let began = Instant::now();
            let result = gst::init()
                .map_err(|error| error.to_string())
                // Loaded now, not in the middle of a call.
                .map(|()| drop(gst::ElementFactory::make("d3d11screencapturesrc").build()))
                .map(|()| leave_out_d3d12());
            match result {
                Ok(()) => {
                    tracing::info!(
                        took_ms = began.elapsed().as_millis() as u64,
                        after_ms = running_for().as_millis() as u64,
                        "media is ready"
                    );
                    set(State::Ready);
                }
                Err(reason) => {
                    tracing::warn!(reason, "media could not start");
                    set(State::Failed(reason));
                }
            }
            let _ = done.send(());
        });
        if waiting.recv_timeout(START_LIMIT).is_err() {
            tracing::warn!("a media plugin hangs in this process; no sound or video unless it comes back");
            set(State::Failed("a media plugin hangs".into()));
            if waiting.recv().is_err() {
                return;
            }
        }
        let trials = places.as_ref().map(|places| try_all(places)).unwrap_or_default();
        let _ = TRIALS.set(trials);
        CHANGED.notify_all();
    });
}

/// Keeps videos from being given to Direct3D 12's decoders: on a real PC
/// they lost the graphics card in the middle of one. Direct3D 11's take over.
fn leave_out_d3d12() {
    let decoders = gst::ElementFactory::factories_with_type(gst::ElementFactoryType::DECODER, gst::Rank::MARGINAL);
    for decoder in decoders.iter().filter(|decoder| decoder.name().starts_with("d3d12")) {
        decoder.set_rank(gst::Rank::NONE);
    }
}

// -- reading the plugins ----------------------------------------------------

/// Makes the list of plugins if there is none that fits.
fn read_plugins(places: &Places) -> std::result::Result<(), String> {
    let stamp = places.stamp();
    let stamp_file = places.cache.join("gstreamer-registry.txt");
    let known = std::fs::read_to_string(&stamp_file).unwrap_or_default();
    let mut lines = known.lines();
    let fits = lines.next() == Some(&stamp) && places.registry().is_file();
    let skipped: Vec<&str> = lines.collect();
    if fits && (skipped.is_empty() || !is_old(&stamp_file)) {
        for plugin in skipped {
            tracing::warn!(plugin, "a media plugin is left out: it hung or crashed when it was read");
        }
        return Ok(());
    }
    tracing::info!("reading the media plugins, as after every update");
    let _ = std::fs::create_dir_all(&places.cache);
    // Lists a start that was cut short did not get to use.
    for left in std::fs::read_dir(&places.cache).into_iter().flatten().flatten() {
        let name = left.file_name().to_string_lossy().into_owned();
        let number = name.strip_prefix("gstreamer-registry.").unwrap_or_default();
        if !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit()) {
            let _ = std::fs::remove_file(left.path());
        }
    }
    let new = places.cache.join(format!("gstreamer-registry.{}", std::process::id()));
    let began = Instant::now();
    let result = run_helper(&places.program, &["scan", &new.to_string_lossy()], SCAN_LIMIT);
    let made = result.and_then(|said| {
        if !new.is_file() {
            return Err("no list was written".to_owned());
        }
        std::fs::rename(&new, places.registry()).map_err(|error| error.to_string())?;
        Ok(said)
    });
    let _ = std::fs::remove_file(&new);
    let said = made?;
    let mut remembered = stamp;
    for line in said.lines() {
        if let Some(plugin) = line.strip_prefix("skipped ") {
            tracing::warn!(plugin, "a media plugin is left out: it hung or crashed when it was read");
            remembered = format!("{remembered}\n{plugin}");
        } else if let Some(plugin) = line.strip_prefix("stopped ") {
            tracing::warn!(plugin, after = ?PLUGIN_LIMIT, "a media plugin hung and was stopped");
        }
    }
    let _ = std::fs::write(&stamp_file, remembered);
    tracing::info!(took_ms = began.elapsed().as_millis() as u64, "the media plugins are read");
    Ok(())
}

fn is_old(file: &Path) -> bool {
    std::fs::metadata(file)
        .and_then(|about| about.modified())
        .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > TRY_AGAIN))
}

/// Runs this program as a helper; what it said, or why it said nothing. It
/// is stopped when `limit` is over.
fn run_helper(program: &Path, task: &[&str], limit: Duration) -> std::result::Result<String, String> {
    let mut command = Command::new(program);
    command
        .arg(ARGUMENT)
        .args(task)
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(|error| format!("the helper did not start: {error}"))?;
    // It ends with this function, and with this program if that is closed.
    let _job = Job::with(HANDLE(child.as_raw_handle()));
    let began = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if began.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                // What it started ends with it (see `end_together`).
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("it hung and was stopped after {} s", limit.as_secs()));
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    if !status.success() {
        return Err(format!("the helper crashed ({status})"));
    }
    // A few lines: they fit the pipe, so it never waited for us to read.
    let mut said = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut said);
    }
    Ok(said)
}

// -- the helper's side ------------------------------------------------------

/// Does the helper's work if this process was started as one. For `main`,
/// after [`prepare`].
pub fn helper() -> bool {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let [ARGUMENT, task @ ..] = arguments.as_slice() else {
        return false;
    };
    end_together();
    match task {
        ["scan", list] => scan(list),
        ["try", element] => {
            let result = match gst::init() {
                Ok(()) if *element == DECODER => crate::decoders::trial(element),
                Ok(()) => crate::video::try_encoder(element),
                Err(error) => Err(error.to_string()),
            };
            match result {
                Ok(took) => println!("ok {}", took.as_millis()),
                Err(reason) => println!("no {}", reason.replace(['\r', '\n'], " ")),
            }
        }
        _ => {}
    }
    true
}

/// Ends every process started from here when this one ends, however it does.
fn end_together() {
    // SAFETY: this process's own handle. The job is never closed: Windows
    // does it when this process ends.
    if let Some(job) = Job::with(unsafe { GetCurrentProcess() }) {
        std::mem::forget(job);
    }
}

/// Processes that end when this is dropped.
struct Job(HANDLE);

impl Job {
    /// `process` and what it starts from now on.
    fn with(process: HANDLE) -> Option<Self> {
        // SAFETY: `limits` outlives the call and its size is given; the
        // handles are live.
        unsafe {
            let job = Self(CreateJobObjectW(None, None).ok()?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
            .ok()?;
            AssignProcessToJobObject(job.0, process).ok()?;
            Some(job)
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle made in `with`.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Reads all plugins and writes them to `list`, stopping the scanner whenever one
/// plugin takes too long: GStreamer then goes on without it.
fn scan(list: &str) {
    let now = Arc::new(Mutex::new((Instant::now(), String::new())));
    let seen = now.clone();
    gst::log::remove_default_log_function();
    // SAFETY: there are no other threads yet.
    unsafe {
        std::env::set_var("GST_DEBUG", "GST_PLUGIN_LOADING:5");
        std::env::set_var("GST_REGISTRY_1_0", list);
        std::env::remove_var("GST_REGISTRY_UPDATE");
    }
    gst::log::add_log_function(move |_, _, _, _, _, _, message| {
        let Ok(mut now) = seen.lock() else { return };
        now.0 = Instant::now();
        let message = message.get();
        if let Some((_, file)) = message.as_ref().and_then(|text| text.split_once("Synchronously loading plugin file ")) {
            now.1 = name_of(file);
        }
    });
    let stopped = Arc::new(Mutex::new(Vec::new()));
    let noted = stopped.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let Ok(mut now) = now.lock() else { return };
            if now.0.elapsed() > PLUGIN_LIMIT {
                if let Ok(mut noted) = noted.lock() {
                    noted.push(now.1.clone());
                }
                stop_children();
                now.0 = Instant::now();
            }
        }
    });
    if gst::init().is_err() {
        std::process::exit(1);
    }
    for plugin in stopped.lock().map(|names| names.clone()).unwrap_or_default() {
        println!("stopped {plugin}");
    }
    for plugin in gst::Registry::get().plugins() {
        if plugin.plugin_flags().contains(gst::PluginFlags::BLACKLISTED) {
            println!("skipped {}", plugin.filename().map(|file| name_of(&file.to_string_lossy())).unwrap_or_default());
        }
    }
}

fn name_of(file: &str) -> String {
    let file = file.trim().rsplit(['/', '\\']).next().unwrap_or(file);
    file.trim_start_matches("libgst").trim_end_matches(".dll").to_owned()
}

/// Stops the processes this one started: only GStreamer's scanner is.
fn stop_children() {
    let me = std::process::id();
    for (id, _) in super::sessions::processes().into_iter().filter(|(_, process)| process.parent == me) {
        // SAFETY: a child of ours; GStreamer holds a handle to it, so its
        // number cannot have been given to another.
        unsafe {
            if let Ok(child) = OpenProcess(PROCESS_TERMINATE, false, id) {
                let _ = TerminateProcess(child, 1);
                let _ = CloseHandle(child);
            }
        }
    }
}

// -- trying encoders and decoders -------------------------------------------

/// Tries what the graphics card offers, each in a process of its own. The
/// results are kept until Kubecord or a graphics driver changes.
fn try_all(places: &Places) -> HashMap<String, std::result::Result<u64, String>> {
    let file = places.cache.join("media-trials.txt");
    let key = format!("{} | {}", places.stamp(), super::diagnose::cards_and_drivers().join(", "));
    let known = std::fs::read_to_string(&file).unwrap_or_default();
    let mut lines = known.lines();
    let kept = lines.next() == Some(&key) && !is_old(&file);
    let mut results = HashMap::new();
    if kept {
        for (element, said) in lines.filter_map(|line| line.split_once(' ')) {
            results.insert(element.to_owned(), result_of(said));
        }
    }
    let mut text = key;
    for element in std::iter::once(DECODER).chain(crate::video::HARDWARE_ENCODERS) {
        let result = match results.remove(element) {
            Some(result) => result,
            None => match crate::video::there(element) {
                Ok(()) => run_helper(&places.program, &["try", element], TRIAL_LIMIT)
                    .and_then(|said| result_of(said.trim())),
                Err(reason) => Err(reason),
            },
        };
        let what = if element == DECODER { "decoder" } else { "encoder" };
        match &result {
            Ok(ms) => {
                tracing::info!(what, element, first_frame_ms = ms, kept, "the graphics card's works");
                text.push_str(&format!("\n{element} ok {ms}"));
            }
            Err(reason) => {
                tracing::info!(what, element, reason, kept, "the graphics card's is not used");
                text.push_str(&format!("\n{element} no {reason}"));
            }
        }
        results.insert(element.to_owned(), result);
    }
    let _ = std::fs::write(&file, text);
    results
}

fn result_of(said: &str) -> std::result::Result<u64, String> {
    match said.split_once(' ') {
        Some(("ok", ms)) => ms.parse().map_err(|_| "an unreadable result".to_owned()),
        Some(("no", reason)) => Err(reason.to_owned()),
        _ => Err("no result".to_owned()),
    }
}

/// Whether the trial of `element` went well; none while it is not known.
pub(crate) fn tried(element: &str) -> Option<bool> {
    Some(TRIALS.get()?.get(element).is_some_and(|result| result.is_ok()))
}

/// The same, after waiting for the trials. None without them: tests and
/// tools, which try for themselves.
pub(crate) fn tried_for_sure(element: &str) -> Option<bool> {
    if STATE.lock().is_ok_and(|state| matches!(*state, State::Unmanaged)) || Places::find().is_none() {
        return None;
    }
    let until = Instant::now() + TRIAL_LIMIT * (crate::video::HARDWARE_ENCODERS.len() as u32 + 1);
    while TRIALS.get().is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    Some(tried(element).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_are_named_by_their_file() {
        assert_eq!(name_of(r"C:\a b\lib\gstreamer-1.0\libgstamfcodec.dll"), "amfcodec");
        assert_eq!(name_of("libgstd3d11.dll\r"), "d3d11");
    }

    #[test]
    fn a_helper_that_hangs_is_stopped() {
        let ping = Path::new(r"C:\windows\system32\ping.exe");
        if !ping.is_file() {
            return;
        }
        // Any program that outlives its limit will do; this one refuses the
        // arguments or runs on.
        let began = Instant::now();
        let _ = run_helper(ping, &["-t", "127.0.0.1"], Duration::from_secs(1));
        // Left alone it would never end.
        assert!(began.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn results_are_read_back() {
        assert_eq!(result_of("ok 41"), Ok(41));
        assert_eq!(result_of("no not on this computer"), Err("not on this computer".to_owned()));
        assert!(result_of("").is_err());
    }
}
