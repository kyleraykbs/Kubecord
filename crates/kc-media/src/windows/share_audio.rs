//! Where a stream's sound comes from on Windows. Windows records what a
//! program plays, or everything but that program (Windows 10 2004 and
//! later), so nothing has to be routed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::sessions::{playing, processes, root_of};
use crate::audio::Capture;
use crate::error::{Error, Result};

/// Where the stream's sound comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioShare {
    /// Everything but Kubecord itself.
    Desktop,
    /// One program's sound, by [`AudioApp::key`].
    Application { key: String },
    /// A patchbay's; there are none on Windows (not offered).
    Node,
}

/// A program with sound, as offered for [`AudioShare::Application`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioApp {
    /// Its file name.
    pub key: String,
    pub name: String,
}

/// Whether one program's sound can be told from the rest.
pub fn tools_available() -> bool {
    true
}

/// The programs that have sound open, without Kubecord.
pub fn applications() -> Result<Vec<AudioApp>> {
    let all = processes();
    let own = std::process::id();
    let mut apps: Vec<AudioApp> = playing()
        .map_err(|error| Error::Message(format!("could not list programs with sound: {error}")))?
        .into_iter()
        .filter(|process| *process != own)
        .filter_map(|process| all.get(&process))
        .map(|process| AudioApp {
            key: process.file.to_lowercase(),
            name: name_of(&process.file),
        })
        .collect();
    apps.sort_by(|a, b| a.key.cmp(&b.key));
    apps.dedup_by(|a, b| a.key == b.key);
    Ok(apps)
}

/// `Firefox` from `firefox.exe`.
fn name_of(file: &str) -> String {
    let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// The process to record for the program `key`: one that has sound, or any.
fn process_of(key: &str) -> Option<u32> {
    let all = processes();
    let is_it = |process: &u32| all.get(process).is_some_and(|process| process.file.eq_ignore_ascii_case(key));
    let process = playing()
        .unwrap_or_default()
        .into_iter()
        .find(is_it)
        .or_else(|| all.keys().copied().find(is_it))?;
    Some(root_of(process, &all))
}

fn line(mode: &str, process: u32) -> String {
    format!(
        "wasapi2src loopback=true loopback-mode={mode} loopback-target-pid={process} \
         ! audioconvert ! audioresample \
         ! audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved \
         ! appsink name=sink sync=false max-buffers=8 drop=true"
    )
}

/// How often it is checked that the program is still the same process.
const FOLLOW: Duration = Duration::from_millis(1500);

/// Sound being recorded for a stream.
pub struct SharedSound {
    stop: Arc<AtomicBool>,
    follower: Option<std::thread::JoinHandle<()>>,
    _capture: Option<Capture>,
}

impl SharedSound {
    /// Starts capturing `share` in 20 ms stereo frames.
    pub fn start(share: &AudioShare, on_frame: impl FnMut(Vec<i16>) + Send + 'static) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let on_frame = Arc::new(Mutex::new(on_frame));
        let deliver = move |frame| {
            if let Ok(mut on_frame) = on_frame.lock() {
                on_frame(frame);
            }
        };
        match share {
            AudioShare::Desktop => {
                let capture = Capture::start_with_source(&line("exclude-process-tree", std::process::id()), deliver)?;
                Ok(Self {
                    stop,
                    follower: None,
                    _capture: Some(capture),
                })
            }
            AudioShare::Application { key } => {
                let key = key.clone();
                let stopped = stop.clone();
                // Follows the program when it is closed and opened again.
                let follower = std::thread::spawn(move || {
                    let mut current: Option<(u32, Capture)> = None;
                    while !stopped.load(Ordering::Relaxed) {
                        let process = process_of(&key);
                        if process != current.as_ref().map(|(process, _)| *process) {
                            current = None;
                            if let Some(process) = process {
                                match Capture::start_with_source(&line("include-process-tree", process), deliver.clone())
                                {
                                    Ok(capture) => current = Some((process, capture)),
                                    Err(error) => tracing::warn!(%error, "could not record the program's sound"),
                                }
                            }
                        }
                        std::thread::park_timeout(FOLLOW);
                    }
                });
                Ok(Self {
                    stop,
                    follower: Some(follower),
                    _capture: None,
                })
            }
            AudioShare::Node => Err(Error::Message("there is no patchbay on Windows".into())),
        }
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
    fn programs_are_named_after_their_file() {
        assert_eq!(name_of("firefox.exe"), "Firefox");
        assert_eq!(name_of("Spotify.exe"), "Spotify");
        assert_eq!(name_of(""), "");
    }
}
