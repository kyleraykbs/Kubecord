//! Reads the writing in favourite GIFs, so that a caption finds them.
//!
//! The files are those the picker shows. While it is open the ones further
//! down are loaded too, one after another, as scrolling down would. One is
//! read at a time, off the main thread and behind everything else the
//! computer does, once each (`gif_search` keeps what was read). Asked to hurry
//! ([`set_fast`]), it reads as many at once as there are cores;
//! still behind everything else, though that may be felt. Tesseract does the reading, a program of its
//! own; without it there are no captions, and all else works.
//!
//! A caption is mostly white with a black edge over a busy picture, which
//! Tesseract makes nothing of. So each frame is read twice: with only what
//! is white kept, as black on white, and as it is.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};

use gtk::glib;
use kc_http::Gif;
use kc_media::stills::Still;

/// Letters are read best about this wide a picture.
const WIDTH: u32 = 1000;
/// Frames of each GIF read: some change what they say.
const FRAMES: usize = 3;
/// As light as this in each colour is white.
const WHITE: u8 = 208;
/// Files on their way at once, at most.
const LOADS: usize = 6;
/// Between one GIF and the next.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(60);
/// The longest one reading may take.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

thread_local! {
    static WAITING: RefCell<VecDeque<(Gif, PathBuf)>> = const { RefCell::new(VecDeque::new()) };
    /// How many are being read.
    static READING: Cell<usize> = const { Cell::new(0) };
    /// Those whose file is on its way, that wait their turn or are being read.
    static TAKEN: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// Asked to hurry.
    static FAST: Cell<bool> = const { Cell::new(false) };
    /// Told whenever one was read or given up on.
    static WATCHER: RefCell<Option<Box<dyn Fn(&Gif)>>> = const { RefCell::new(None) };
    /// Those that could not be read since the start.
    static UNREADABLE: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// There is no Tesseract: not tried again until the next start.
    static CANNOT: Cell<bool> = const { Cell::new(false) };
    /// Asked to wait: nothing more is loaded or read.
    static PAUSED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn paused() -> bool {
    PAUSED.get()
}

/// Stops after those being read, or lets it go on: the picker then asks for
/// the next.
pub(crate) fn set_paused(paused: bool) {
    PAUSED.set(paused);
    if paused {
        forget_waiting();
    }
}

fn forget_waiting() {
    for (gif, _) in WAITING.take() {
        done_with(&gif);
    }
}

/// Forgets every caption read, and what could not be: all are read again.
pub(crate) fn clear() {
    forget_waiting();
    UNREADABLE.take();
    crate::gif_search::clear_captions();
}

pub(crate) fn fast() -> bool {
    FAST.get()
}

/// Reads many at once from now on, or one at a time again: the picker then
/// asks for more.
pub(crate) fn set_fast(fast: bool) {
    FAST.set(fast);
    start_reading();
}

/// How many are read at once.
fn at_once() -> usize {
    if !fast() {
        return 1;
    }
    std::thread::available_parallelism().map_or(4, usize::from).clamp(2, 64)
}

/// How many more files to ask for, so that nobody who reads is without.
pub(crate) fn wanted() -> usize {
    if paused() {
        return 0;
    }
    let (reading, waiting) = (READING.get(), WAITING.with_borrow(VecDeque::len));
    let taken = TAKEN.with_borrow(HashSet::len);
    let loading = taken.saturating_sub(reading + waiting);
    if fast() {
        (at_once() + LOADS).saturating_sub(taken).min(LOADS.saturating_sub(loading))
    } else {
        usize::from(loading + waiting == 0)
    }
}

/// Whether the file of `gif` is already asked for, or it is being read.
pub(crate) fn taken(gif: &Gif) -> bool {
    TAKEN.with_borrow(|taken| taken.contains(&crate::gif_search::key(gif)))
}

/// Notes that the file of `gif` is asked for. False if it was already.
pub(crate) fn take(gif: &Gif) -> bool {
    TAKEN.with_borrow_mut(|taken| taken.insert(crate::gif_search::key(gif)))
}

fn done_with(gif: &Gif) {
    TAKEN.with_borrow_mut(|taken| taken.remove(&crate::gif_search::key(gif)));
}

/// `told` hears of every GIF read from now on.
pub(crate) fn watch(told: impl Fn(&Gif) + 'static) {
    WATCHER.set(Some(Box::new(told)));
}

/// Whether `gif` is still to be read.
pub(crate) fn unread(gif: &Gif) -> bool {
    !CANNOT.get()
        && crate::gif_search::unread(gif)
        && !UNREADABLE.with_borrow(|given_up| given_up.contains(&crate::gif_search::key(gif)))
}

/// `gif` cannot be read, or not had at all: not waited for any more.
pub(crate) fn give_up(gif: &Gif) {
    done_with(gif);
    UNREADABLE.with_borrow_mut(|given_up| given_up.insert(crate::gif_search::key(gif)));
    tell(gif);
}

fn tell(gif: &Gif) {
    WATCHER.with_borrow(|watcher| {
        if let Some(watcher) = watcher {
            watcher(gif);
        }
    });
}

/// Reads the favourite `gif`, whose file is at `path`, when its turn comes.
/// It was taken before ([`take`]).
pub(crate) fn read_later(gif: &Gif, path: &Path) {
    if paused() || !unread(gif) {
        done_with(gif);
        return;
    }
    WAITING.with_borrow_mut(|waiting| waiting.push_back((gif.clone(), path.to_owned())));
    start_reading();
}

/// Has as many read as may be at once.
fn start_reading() {
    while READING.get() < at_once() && WAITING.with_borrow(|waiting| !waiting.is_empty()) {
        READING.set(READING.get() + 1);
        glib::spawn_future_local(async {
            // Fewer at once again: those too many end here.
            while READING.get() <= at_once() {
                let Some((gif, path)) = WAITING.with_borrow_mut(VecDeque::pop_front) else { break };
                read_one(&gif, path).await;
                if !fast() {
                    // Room for everything else in between.
                    glib::timeout_future(PAUSE).await;
                }
            }
            READING.set(READING.get() - 1);
        });
    }
}

async fn read_one(gif: &Gif, path: PathBuf) {
    // A thread of its own: the shared ones are few, and pictures need them.
    let (sender, result) = async_channel::bounded(1);
    let started = std::thread::Builder::new().name("gif-caption".to_owned()).spawn(move || {
        let _ = sender.send_blocking(read(&path));
    });
    let result = match started {
        Ok(_) => result.recv().await.ok(),
        Err(_) => None,
    };
    match result {
        Some(Ok(caption)) => {
            crate::gif_search::set_caption(gif, caption);
            done_with(gif);
            tell(gif);
        }
        Some(Err(Failed::NoReader)) => {
            tracing::info!("no Tesseract here: captions of GIFs are not read");
            CANNOT.set(true);
            forget_waiting();
            done_with(gif);
            tell(gif);
        }
        // Tried again after the next start.
        Some(Err(Failed::NotThis(error))) => {
            tracing::debug!(error, "a GIF's caption could not be read");
            give_up(gif);
        }
        None => give_up(gif),
    }
}

enum Failed {
    NoReader,
    NotThis(String),
}

static DECODING: Turns = Turns { taken: Mutex::new(0), free: Condvar::new() };

/// Lets half the cores' number in at once.
struct Turns {
    taken: Mutex<usize>,
    free: Condvar,
}

struct TurnTaken(&'static Turns);

impl Turns {
    fn turn(&'static self) -> TurnTaken {
        let most = std::thread::available_parallelism().map_or(1, |cores| usize::from(cores).div_ceil(2));
        let taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let mut taken = self.free.wait_while(taken, |taken| *taken >= most).unwrap_or_else(PoisonError::into_inner);
        *taken += 1;
        TurnTaken(self)
    }
}

impl Drop for TurnTaken {
    fn drop(&mut self) {
        *self.0.taken.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.free.notify_one();
    }
}

/// The words written in the GIF at `path`.
fn read(path: &Path) -> Result<String, Failed> {
    if !can_read() {
        return Err(Failed::NoReader);
    }
    // A GIF of one frame gives the video decoder none.
    // Unlike the reader, the decoder is no program of its own to put behind
    // all else, so only a few at once.
    let turn = DECODING.turn();
    let frames = match kc_media::stills::stills(path, WIDTH, FRAMES) {
        Ok(frames) => frames,
        Err(error) => vec![picture(path).ok_or_else(|| Failed::NotThis(error.to_string()))?],
    };
    drop(turn);
    let mut words: Vec<String> = Vec::new();
    for frame in &frames {
        for picture in [only_white(frame), Some(grey(frame))].into_iter().flatten() {
            for word in words_in(&recognize(frame.width, frame.height, &picture)?) {
                if !words.contains(&word) {
                    words.push(word);
                }
            }
        }
    }
    Ok(words.join(" "))
}

/// A picture that does not move, as wide as the frames of those that do.
fn picture(path: &Path) -> Option<Still> {
    let picture = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, WIDTH as i32, -1, true).ok()?;
    let (width, height) = (usize::try_from(picture.width()).ok()?, usize::try_from(picture.height()).ok()?);
    let (row, channels) = (picture.rowstride() as usize, picture.n_channels() as usize);
    let bytes = picture.read_pixel_bytes();
    let rgb: Vec<u8> = (0..height)
        .filter_map(|y| bytes.get(y * row..y * row + width * channels))
        .flat_map(|line| line.chunks_exact(channels).flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]))
        .collect();
    (channels >= 3 && rgb.len() == width * height * 3).then_some(Still { width, height, rgb })
}

fn program() -> &'static str {
    // Beside the program on Windows; the package names it on Nix.
    static PROGRAM: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        if let Ok(named) = std::env::var("KUBECORD_TESSERACT") {
            return named;
        }
        std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("tesseract.exe")))
            .filter(|beside| cfg!(windows) && beside.exists())
            .map_or_else(|| "tesseract".to_owned(), |beside| beside.to_string_lossy().into_owned())
    });
    &PROGRAM
}

fn can_read() -> bool {
    static CAN: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        command().arg("--version").output().is_ok_and(|output| output.status.success())
    });
    *CAN
}

fn command() -> std::process::Command {
    let mut command = crate::platform::quiet_command(program()).into_std();
    // One core, whatever there are: nobody waits for this.
    // CREATE_NO_WINDOW and IDLE_PRIORITY_CLASS.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000 | 0x40);
    command.env("OMP_THREAD_LIMIT", "1").stderr(std::process::Stdio::null());
    command
}

/// Lets everything else on the computer go first.
#[cfg(target_os = "linux")]
fn behind_all_else(child: &std::process::Child) {
    // SAFETY: only changes how the process just started is scheduled.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, child.id(), 19);
        // Only where nothing else wants the core: it gives way at once.
        let none: libc::sched_param = std::mem::zeroed();
        libc::sched_setscheduler(child.id() as libc::pid_t, libc::SCHED_IDLE, &none);
    }
}

/// Its priority is chosen as it starts ([`command`]).
#[cfg(not(target_os = "linux"))]
fn behind_all_else(_: &std::process::Child) {}

/// What Tesseract makes of a grey picture.
fn recognize(width: usize, height: usize, grey: &[u8]) -> Result<String, Failed> {
    use std::io::{Read, Write};
    let failed = |error: std::io::Error| Failed::NotThis(error.to_string());
    let mut child = command()
        .args(["stdin", "stdout", "-l", "eng", "--psm", "11"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(failed)?;
    behind_all_else(&child);
    let (mut input, output) = (child.stdin.take(), child.stdout.take());
    // Read beside: neither side then waits for the other for ever.
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        output.map(|mut output| output.read_to_end(&mut text));
        String::from_utf8_lossy(&text).into_owned()
    });
    if let Some(input) = &mut input {
        // It may end before it has read all, which its text tells of.
        let _ = input.write_all(format!("P5\n{width} {height}\n255\n").as_bytes()).and_then(|()| input.write_all(grey));
    }
    drop(input);
    let started = std::time::Instant::now();
    loop {
        match child.try_wait().map_err(failed)? {
            Some(_) => break,
            None if started.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failed::NotThis("took too long".to_owned()));
            }
            None => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
    reader.join().map_err(|_| Failed::NotThis("the reader ended".to_owned()))
}

/// What is white in `frame`, as black on white; `None` where that is next to
/// nothing or most of the picture.
fn only_white(frame: &Still) -> Option<Vec<u8>> {
    let mask: Vec<u8> = frame
        .rgb
        .chunks_exact(3)
        .map(|pixel| if pixel.iter().all(|colour| *colour >= WHITE) { 0 } else { 255 })
        .collect();
    let white = mask.iter().filter(|value| **value == 0).count();
    (white * 1000 > mask.len() && white * 2 < mask.len()).then_some(mask)
}

fn grey(frame: &Still) -> Vec<u8> {
    frame
        .rgb
        .chunks_exact(3)
        .map(|pixel| ((u32::from(pixel[0]) * 77 + u32::from(pixel[1]) * 151 + u32::from(pixel[2]) * 28) >> 8) as u8)
        .collect()
}

/// The words in what was read. A picture without any gives stray letters and
/// signs: only what is in the dictionary counts, and short words only beside
/// longer ones.
fn words_in(text: &str) -> Vec<String> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .map(|word| word.trim_matches(['\'', '’']).to_lowercase().replace('’', "'"))
        .filter(|word| word.chars().count() >= 2 && word.chars().all(|c| c.is_alphabetic() || c == '\''))
        .filter(|word| crate::spelling::is_known(word))
        .collect();
    if words.iter().any(|word| word.chars().count() >= 4) { words } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stray_letters_are_no_caption() {
        assert_eq!(words_in("WHEN THE CODE\n\nFINALLY WORKS"), ["when", "the", "code", "finally", "works"]);
        assert_eq!(words_in("{ have no idea what I’m doing"), ["have", "no", "idea", "what", "i'm", "doing"]);
        assert_eq!(words_in("o ¥ A & e, i) . s \" 2 W 4 is on"), Vec::<String>::new());
        assert_eq!(words_in("ﬁ@?@é ymMmmmmm FZZML"), Vec::<String>::new());
    }

    #[test]
    fn white_writing_is_kept_alone() {
        // Ten pixels: one white, the others not.
        let mut rgb = [200, 40, 250].repeat(9);
        rgb.extend([250, 240, 230]);
        let frame = Still { width: 10, height: 1, rgb };
        let mask = only_white(&frame).unwrap();
        assert_eq!(mask.iter().filter(|value| **value == 0).count(), 1);
        assert_eq!(mask[9], 0);
        let white = Still { width: 4, height: 1, rgb: vec![255; 12] };
        assert_eq!(only_white(&white), None);
        assert_eq!(grey(&white), [255; 4]);
    }
}
