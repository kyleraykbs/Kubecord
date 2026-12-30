//! Logging: to the terminal, and to a log file that can be switched off or
//! made more detailed while the app runs (Settings → Debug).
//!
//! The file is `kubecord.log` in the cache directory. Each launch starts a
//! new one and keeps the previous as `kubecord.log.1`. It records what is
//! needed to see afterwards how a call went; a busy hour of calls is a few
//! hundred kilobytes. Detailed logging adds every media event and is far
//! larger, so what is kept has a limit, [`MAX_BYTES`]: past half of it the
//! file begins anew, the full half becoming `kubecord.log.0`. What is lost is
//! the oldest, never the newest, which is what somebody looks for after
//! something went wrong. (It used to stop at the limit: a run of a few days
//! had nothing of its last day.)

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use tracing::{Level, Metadata};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, filter, fmt};

/// The most one run's log takes, in its two parts, whatever is being logged.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;

static FILE_ENABLED: AtomicBool = AtomicBool::new(true);
static DETAILED: AtomicBool = AtomicBool::new(false);
static DIAGNOSTICS: AtomicBool = AtomicBool::new(false);
static WRITTEN: AtomicU64 = AtomicU64::new(0);
/// Of those, the ones in the file being written now.
static IN_FILE: AtomicU64 = AtomicU64::new(0);
static FILE: Mutex<Option<File>> = Mutex::new(None);

/// Whether to log performance diagnostics: the main-thread watchdogs and the
/// sidebar/member rebuild timings. Off by default; turned on in Advanced to
/// investigate a hitch. Checked before the warning is built, so it costs
/// nothing when off.
pub fn diagnostics() -> bool {
    DIAGNOSTICS.load(Ordering::Relaxed)
}

/// Turns the performance diagnostics on or off.
pub fn set_diagnostics(on: bool) {
    DIAGNOSTICS.store(on, Ordering::Relaxed);
}

/// Where the log file is.
pub fn path() -> Option<PathBuf> {
    Some(kc_core::paths::cache_dir().ok()?.join("kubecord.log"))
}

/// Puts this run's log and the one before into one file, to be sent to
/// somebody; the file. It lies in the cache folder: the clipboard only
/// names it, so it has to stay.
pub(crate) fn copy_to_share() -> std::io::Result<PathBuf> {
    let log = path().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    let end = if cfg!(windows) { "\r\n" } else { "\n" };
    let mut text = format!("--- the run before ---{end}").into_bytes();
    text.extend(std::fs::read(log.with_file_name("kubecord.log.1")).unwrap_or_default());
    text.extend(format!("{end}--- this run ---{end}").bytes());
    text.extend(std::fs::read(earlier_part(&log)).unwrap_or_default());
    text.extend(std::fs::read(&log)?);
    let copy = log.with_file_name("Kubecord log.txt");
    std::fs::write(&copy, text)?;
    let _ = kc_core::paths::restrict(&copy);
    Ok(copy)
}

/// A run whose log can be copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Run {
    This,
    Last,
}

/// The most of a log that is copied as text: more would hold up whatever it
/// is pasted into.
const MAX_TEXT: usize = 1024 * 1024;

/// The log of a run as text, and whether only its newest part is.
pub(crate) fn text_of(run: Run) -> std::io::Result<(String, bool)> {
    let log = path().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    text_in(&log, run)
}

fn text_in(log: &Path, run: Run) -> std::io::Result<(String, bool)> {
    let mut bytes = Vec::new();
    match run {
        Run::This => {
            bytes.extend(std::fs::read(earlier_part(log)).unwrap_or_default());
            bytes.extend(std::fs::read(log)?);
        }
        Run::Last => bytes.extend(std::fs::read(log.with_file_name("kubecord.log.1"))?),
    }
    if bytes.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "nothing was written"));
    }
    let cut = bytes.len() > MAX_TEXT;
    if cut {
        let from = bytes.len() - MAX_TEXT;
        // From the start of a line on.
        let line = bytes[from..].iter().position(|byte| *byte == b'\n').map_or(from, |at| from + at + 1);
        bytes.drain(..line);
    }
    // A zero would end the text for whoever pastes it.
    Ok((String::from_utf8_lossy(&bytes).replace('\0', ""), cut))
}

/// Bytes written to the log file since launch.
pub fn written() -> u64 {
    WRITTEN.load(Ordering::Relaxed)
}

/// Switches the log file on or off, and its detail up or down, from now on.
pub fn configure(to_file: bool, detailed: bool) {
    FILE_ENABLED.store(to_file, Ordering::Relaxed);
    if DETAILED.swap(detailed, Ordering::Relaxed) != detailed {
        tracing::callsite::rebuild_interest_cache();
    }
}

/// What the file records: the app's own messages at info and above, with
/// its media and voice code at debug when detailed; other libraries'
/// warnings.
fn file_wants(metadata: &Metadata<'_>) -> bool {
    if !FILE_ENABLED.load(Ordering::Relaxed) {
        return false;
    }
    let target = metadata.target();
    let ours = target.starts_with("kc_") || target.starts_with("kubecord");
    let level = *metadata.level();
    if !ours {
        return level <= Level::WARN;
    }
    if level <= Level::INFO {
        return true;
    }
    level == Level::DEBUG
        && DETAILED.load(Ordering::Relaxed)
        && (target.starts_with("kc_voice")
            || target.starts_with("kc_media")
            || target.starts_with("kc_app::session")
            // GIF playback: what was decoded, and when a player starts, stops
            // or waits (off screen, or the window unfocused).
            || target.starts_with("kc_ui::animation")
            || target.starts_with("kc_ui::images"))
}

/// A line without what only its owner should see, since the log is there to
/// be sent to somebody: their Windows user name (it is in the path of
/// every file of theirs), account name and email address, the query of web
/// addresses, and anything that could be a token.
#[cfg_attr(not(any(windows, all(target_os = "linux", target_env = "gnu"), test)), allow(dead_code))]
fn cleaned(line: &[u8]) -> Vec<u8> {
    use regex::{Captures, Regex};
    use std::sync::LazyLock;
    static HOME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)([\\/]users[\\/]+)[^\\/"'\r\n]+"#).expect("a pattern"));
    static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\buser="[^"]*""#).expect("a pattern"));
    static EMAIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\w.+-]+@[\w-]+(\.[\w-]+)+").expect("a pattern"));
    static QUERY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)(\b[a-z]+://[^\s?"')]+)\?[^\s"')]+"#).expect("a pattern"));
    static LONG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9_.+=-]{32,}").expect("a pattern"));
    static USER: LazyLock<Option<Regex>> = LazyLock::new(|| {
        let name = std::env::var("USERNAME").ok().filter(|name| name.chars().count() >= 3)?;
        Regex::new(&format!(r"(?i)\b{}\b", regex::escape(&name))).ok()
    });
    let text = String::from_utf8_lossy(line);
    let text = HOME.replace_all(&text, "$1(user)");
    let text = ACCOUNT.replace_all(&text, r#"user="(account)""#);
    let text = EMAIL.replace_all(&text, "(email)");
    let text = QUERY.replace_all(&text, "$1?(left out)");
    // Tokens mix capitals, small letters and digits; names of things do not.
    let text = LONG.replace_all(&text, |found: &Captures| {
        let found = &found[0];
        let has = |kind: fn(&char) -> bool| found.chars().any(|letter| kind(&letter));
        if has(char::is_ascii_uppercase) && has(char::is_ascii_lowercase) && has(char::is_ascii_digit) {
            "(left out)".to_owned()
        } else {
            found.to_owned()
        }
    });
    match USER.as_ref() {
        Some(name) => name.replace_all(&text, "(user)").into_owned().into_bytes(),
        None => text.into_owned().into_bytes(),
    }
}

/// The same file on the desktop.
#[cfg(windows)]
pub(crate) fn copy_to_desktop() -> std::io::Result<PathBuf> {
    let desktop = gtk::glib::user_special_dir(gtk::glib::UserDirectory::Desktop)
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    let copy = desktop.join("Kubecord log.txt");
    std::fs::copy(copy_to_share()?, &copy)?;
    Ok(copy)
}

/// Writes a line that a library printed, at once and without what only the
/// owner should see. Never waits for another thread's line.
#[cfg(any(windows, all(target_os = "linux", target_env = "gnu")))]
pub(crate) fn write_foreign(line: &str) {
    if !FILE_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    write_at_once(&[b"  library: ", &cleaned(line.as_bytes())[..], b"\n"].concat());
}

/// Writes to the log without waiting for another thread's line for long:
/// that thread may be the one that failed.
#[cfg(any(windows, all(target_os = "linux", target_env = "gnu")))]
pub(crate) fn write_at_once(line: &[u8]) {
    if !FILE_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    for _ in 0..20 {
        if let Ok(mut file) = FILE.try_lock() {
            append(&mut file, line);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Where the first half of a long run's log went.
fn earlier_part(log: &Path) -> PathBuf {
    log.with_file_name("kubecord.log.0")
}

/// Writes to the open log, beginning it anew when it is full.
fn append(file: &mut Option<File>, bytes: &[u8]) {
    let Some(open) = file.as_mut() else {
        return;
    };
    let _ = open.write_all(bytes);
    WRITTEN.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    let size = IN_FILE.fetch_add(bytes.len() as u64, Ordering::Relaxed) + bytes.len() as u64;
    if size >= MAX_BYTES / 2
        && let Some(path) = path()
    {
        IN_FILE.store(0, Ordering::Relaxed);
        begin_anew(file, &path);
    }
}

/// Sets the full log at `path` aside and starts an empty one there. If that
/// cannot be done, the full one is emptied: the limit holds either way.
fn begin_anew(file: &mut Option<File>, path: &Path) {
    // Closed first: Windows does not rename a file that is open.
    drop(file.take());
    let _ = std::fs::rename(path, earlier_part(path));
    *file = File::create(path).ok();
    let _ = kc_core::paths::restrict(path);
    if let Some(file) = file.as_mut() {
        let _ = file.write_all(b"(what came before this is in kubecord.log.0)\n");
    }
}

/// Makes the log of the run before `previous`: both its parts, in order.
fn keep_previous(log: &Path, previous: &Path) {
    let earlier = earlier_part(log);
    let joined = std::fs::OpenOptions::new()
        .append(true)
        .open(&earlier)
        .and_then(|mut earlier| std::io::copy(&mut File::open(log)?, &mut earlier));
    let whole = if joined.is_ok() { &*earlier } else { log };
    let _ = std::fs::rename(whole, previous);
    let _ = std::fs::remove_file(&earlier);
}

/// Writes to the log file, within its size limit.
struct FileWriter;

impl Write for FileWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if FILE_ENABLED.load(Ordering::Relaxed)
            && let Ok(mut file) = FILE.lock()
        {
            #[cfg(windows)]
            let bytes = &cleaned(bytes)[..];
            append(&mut file, bytes);
        }
        // Always "written": logging must never fail the caller.
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for FileWriter {
    type Writer = FileWriter;

    fn make_writer(&'a self) -> Self::Writer {
        FileWriter
    }
}

fn open_file() -> Option<File> {
    let path = path()?;
    let dir = path.parent()?;
    kc_core::paths::ensure_dir(dir).ok()?;
    keep_previous(&path, &dir.join("kubecord.log.1"));
    let file = File::create(&path).ok()?;
    IN_FILE.store(0, Ordering::Relaxed);
    let _ = kc_core::paths::restrict(&path);
    Some(file)
}

/// Sets logging up for the process. `RUST_LOG`, when set, decides what both
/// the terminal and the file record instead.
pub fn init() {
    let prefs = crate::settings::CapturePreferences::load();
    FILE_ENABLED.store(prefs.log_to_file, Ordering::Relaxed);
    DETAILED.store(prefs.log_detailed, Ordering::Relaxed);
    // The file is opened even when logging to it is off, so it can be
    // switched on without a restart; an unused one stays empty.
    if let Ok(mut file) = FILE.lock() {
        *file = open_file();
    }

    #[cfg(any(windows, all(target_os = "linux", target_env = "gnu")))]
    crate::library_messages::follow();
    #[cfg(windows)]
    crate::platform::record_crashes();
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        tracing::error!(place = panic.location().map(ToString::to_string), "a part of the program failed: {}", panic.payload_as_str().unwrap_or("no reason given"));
        usual(panic);
    }));

    let from_env = || EnvFilter::try_from_default_env().ok();
    let terminal = fmt::layer().with_filter(
        from_env()
            .unwrap_or_else(|| "kubecord=info,kc_core=info,kc_http=info,kc_gateway=info".into()),
    );
    let file = fmt::layer().with_ansi(false).with_writer(FileWriter);
    match from_env() {
        Some(filter) => tracing_subscriber::registry()
            .with(terminal)
            .with(file.with_filter(filter))
            .init(),
        None => tracing_subscriber::registry()
            .with(terminal)
            .with(file.with_filter(filter::dynamic_filter_fn(|metadata, _| {
                file_wants(metadata)
            })))
            .init(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_of_each_run_is_copied_as_text() {
        let folder = std::env::temp_dir().join(format!("kc-log-text-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let log = folder.join("kubecord.log");
        assert!(text_in(&log, Run::Last).is_err());
        std::fs::write(&log, "now\n").unwrap();
        std::fs::write(folder.join("kubecord.log.1"), "before\n").unwrap();
        assert_eq!(text_in(&log, Run::This).unwrap(), ("now\n".to_owned(), false));
        assert_eq!(text_in(&log, Run::Last).unwrap(), ("before\n".to_owned(), false));
        // A long run's first half comes first.
        std::fs::write(folder.join("kubecord.log.0"), "earlier\n").unwrap();
        assert_eq!(text_in(&log, Run::This).unwrap().0, "earlier\nnow\n");
        // Of a very long one, the newest, in whole lines.
        std::fs::write(&log, "a line of a log\n".repeat(100_000)).unwrap();
        let (text, cut) = text_in(&log, Run::This).unwrap();
        assert!(cut && text.len() <= MAX_TEXT && text.starts_with("a line") && text.ends_with("log\n"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_full_log_keeps_its_newest_lines() {
        let dir = std::env::temp_dir().join(format!("kubecord-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kubecord.log");
        let mut file = File::create(&path).ok();
        for part in ["first", "second", "third"] {
            file.as_mut().unwrap().write_all(part.as_bytes()).unwrap();
            begin_anew(&mut file, &path);
        }
        file.as_mut().unwrap().write_all(b"fourth").unwrap();
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        // Two parts are all there ever are, and they are the latest two.
        assert!(read(&earlier_part(&path)).ends_with("third"));
        assert!(read(&path).ends_with("fourth"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        // The next launch keeps both as one, and starts with neither.
        let previous = dir.join("kubecord.log.1");
        keep_previous(&path, &previous);
        let kept = read(&previous);
        assert!(kept.contains("third") && kept.ends_with("fourth"), "{kept}");
        assert!(!earlier_part(&path).exists());
        // A short run has one part.
        std::fs::write(&path, "short").unwrap();
        keep_previous(&path, &previous);
        assert_eq!(read(&previous), "short");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_log_can_be_sent_to_somebody() {
        let clean = |line: &str| String::from_utf8(cleaned(line.as_bytes())).unwrap();
        for path in [
            r"C:\Users\Jane Doe\AppData\x.log",
            r"c:\\Users\\Jane Doe\\AppData\\x.log",
            "file:///C:/Users/Jane%20Doe/x.log",
        ] {
            let said = clean(&format!("could not open {path}: denied"));
            assert!(!said.contains("Jane") && said.contains("x.log: denied"), "{said}");
        }
        // Made up, in the shape of the real ones.
        let token = ["MTIzNDU2Nzg5MDEyMzQ1Njc4", "GabcDe", "abcdefghijklmnopqrstuvwxyz0123456789AB"].join(".");
        assert!(!clean(&format!("token={token} end")).contains("abcdef"));
        assert_eq!(
            clean("GET https://a.example/b.png?ex=1&hm=2 failed"),
            "GET https://a.example/b.png?(left out) failed"
        );
        assert_eq!(clean(r#"gateway ready user="jane.d""#), r#"gateway ready user="(account)""#);
        assert_eq!(clean("mail jane.d@mail.example now"), "mail (email) now");
        // What helps stays.
        let useful = "INFO kc_media::windows::startup: a media plugin hung and was stopped plugin=\"amfcodec\" after=10s";
        assert_eq!(clean(useful), useful);
        let device = r"\\?\SWD#MMDEVAPI#{0.0.1.00000000}.{e6327cad-dcec-4949-ae8a-991e976a79d2}";
        assert_eq!(clean(device), device);
    }
}

#[cfg(all(test, not(windows)))]
mod share_tests {
    use gtk::prelude::*;

    #[gtk::test]
    fn a_copied_file_is_offered_as_a_file() {
        let files = gtk::gdk::FileList::from_array(&[gtk::gio::File::for_path("/tmp/a log.txt")]);
        let offered = gtk::gdk::ContentProvider::for_value(&files.to_value())
            .formats()
            .union_serialize_mime_types();
        assert!(offered.contain_mime_type("text/uri-list"), "{offered}");
    }
}
