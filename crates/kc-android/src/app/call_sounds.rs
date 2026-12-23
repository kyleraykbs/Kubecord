//! The sounds of the call: which is heard, and having Discord's files for
//! them here. Kotlin plays the file it is told of. What rings and what
//! arrives sound as set on the phone, not here.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kc_app::call_sounds::{self, CallPeople, CallSound, Manifest, Watched, Wishes};
use kc_app::sound_packs::MonthDay;
use kc_core::Snowflake;
use kc_state::State;
use serde_json::json;

use super::Shared;
use super::calls::Calls;

/// What could not be had is asked for again after this long at the soonest.
const RETRY: Duration = Duration::from_secs(10 * 60);
/// A season's sounds are fetched this many days before it.
const SEASON_AHEAD: i32 = 7;

#[derive(Default)]
pub(super) struct Sounds {
    /// Tests ask nothing of discord.com.
    pub(super) offline: bool,
    wishes: Wishes,
    /// The others in the call we are in.
    people: Option<CallPeople>,
    /// Who watches our stream, by its key.
    watched: Option<(String, Watched)>,
    manifest: Option<Manifest>,
    fetching: bool,
    asked: Option<Instant>,
}

impl Sounds {
    /// The file for `sound`; none when it is not wanted.
    pub(super) fn file(&mut self, sound: CallSound) -> Option<String> {
        if !self.wishes.wants(sound) {
            return None;
        }
        let dir = call_sounds::folder()?;
        self.load(&dir);
        let file = call_sounds::file(&dir, self.manifest.as_ref(), sound, &self.wishes, local_day(0))?;
        Some(file.to_string_lossy().into_owned())
    }

    fn load(&mut self, dir: &std::path::Path) {
        if self.manifest.is_none() {
            self.manifest = Manifest::load(dir);
        }
    }

    /// We joined, or were moved: who is there is known, without a sound each.
    pub(super) fn joined(&mut self, state: &State, guild: Option<Snowflake>, channel: Snowflake) {
        self.people = Some(CallPeople::look(state, guild, channel));
    }

    pub(super) fn left(&mut self) {
        (self.people, self.watched) = (None, None);
    }

    pub(super) fn someone(&mut self, state: &State) -> Option<CallSound> {
        self.people.as_mut()?.update(state)
    }

    pub(super) fn viewers(&mut self, state: &State, key: &str) -> Option<CallSound> {
        let before = self.watched.take_if(|(known, _)| known == key).map(|(_, watched)| watched);
        // Not ours, or it ended.
        let now = call_sounds::own_stream(state, key)?;
        let sound = call_sounds::watching_changed(before.as_ref(), &now);
        self.watched = Some((key.to_owned(), now));
        sound
    }
}

impl Shared {
    pub(super) fn hear(&self, calls: &mut Calls, sound: CallSound) {
        if let Some(file) = calls.sounds.file(sound) {
            self.say(json!({"type": "sound", "file": file}));
        }
    }

    pub(super) fn set_sounds(self: &Arc<Self>, wishes: Wishes) {
        let in_call = {
            let mut inner = self.lock();
            let sounds = &mut inner.calls.sounds;
            if sounds.wishes == wishes {
                return;
            }
            sounds.wishes = wishes;
            sounds.asked = None;
            sounds.people.is_some()
        };
        if in_call {
            self.fetch_sounds();
        }
    }

    /// Fetches what the call may play and is not here yet. Only from the
    /// first call on: who never calls downloads nothing.
    pub(super) fn fetch_sounds(self: &Arc<Self>) {
        let Some(dir) = call_sounds::folder() else { return };
        let wanted = {
            let mut inner = self.lock();
            let sounds = &mut inner.calls.sounds;
            sounds.load(&dir);
            let wanted = sounds.wishes.files(&[local_day(0), local_day(SEASON_AHEAD)]);
            if sounds.offline
                || sounds.fetching
                || sounds.asked.is_some_and(|asked| asked.elapsed() < RETRY)
                || call_sounds::complete(&dir, sounds.manifest.as_ref(), &wanted)
            {
                return;
            }
            (sounds.fetching, sounds.asked) = (true, Some(Instant::now()));
            wanted
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let found = call_sounds::ensure(PathBuf::from(&dir), wanted, false).await;
            let mut inner = shared.lock();
            let sounds = &mut inner.calls.sounds;
            sounds.fetching = false;
            match found {
                Ok((manifest, present, problems)) => {
                    tracing::info!(present, missing = problems.len(), "call sounds");
                    sounds.manifest = Some(manifest);
                }
                Err(error) => tracing::warn!(%error, "no call sounds from Discord"),
            }
        });
    }
}

/// The date `ahead` days from now where the phone is.
fn local_day(ahead: i32) -> MonthDay {
    let now = (kc_state::time::unix_millis_now() / 1000) as libc::time_t;
    // SAFETY: the pointers are to locals that live through the calls.
    let mut date: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut date) };
    date.tm_mday += ahead;
    date.tm_hour = 12;
    // Puts the day in its month.
    unsafe { libc::mktime(&mut date) };
    (date.tm_mon as u32 + 1, date.tm_mday as u32)
}
