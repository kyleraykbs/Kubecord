//! What a phone and the gateway tell each other: the phone's timers stop
//! while it sleeps and its network comes and goes, so it is told when the
//! gateway next has something to do ([`Pulse`]) and says when it woke, and
//! what became of the network. The desktop uses none of it, and then nothing
//! here changes what the gateway does.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Duration;

use tokio::sync::watch;

/// What the gateway is up to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pulse {
    /// Making a connection.
    Connecting,
    /// READY or RESUMED arrived.
    Up,
    /// The connection is gone; another follows.
    Down,
    /// It has to run again after this long.
    Due(Duration),
    /// Everything it started is done: it only waits now.
    Quiet,
}

type Hook = Box<dyn Fn(Pulse) + Send + Sync>;
static HOOK: OnceLock<Hook> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outside {
    online: bool,
    /// Counts the times the network became another one.
    network: u64,
    /// Counts the times the phone was woken for us.
    woken: u64,
    /// Counts the times someone came back to the app.
    back: u64,
}

static OUTSIDE: LazyLock<watch::Sender<Outside>> = LazyLock::new(|| {
    watch::Sender::new(Outside {
        online: true,
        network: 0,
        woken: 0,
        back: 0,
    })
});

/// Asks to be told every [`Pulse`]. Once; from any thread.
pub fn on_pulse(hook: impl Fn(Pulse) + Send + Sync + 'static) {
    let _ = HOOK.set(Box::new(hook));
}

/// The phone is awake: do what is due.
pub fn woke() {
    OUTSIDE.send_modify(|outside| outside.woken += 1);
}

/// Someone is at the app again: a long wait before the next attempt ends.
pub fn came_back() {
    OUTSIDE.send_modify(|outside| outside.back += 1);
}

/// Whether there is a network to use. Without one, no connection is tried.
pub fn set_online(online: bool) {
    OUTSIDE.send_if_modified(|outside| std::mem::replace(&mut outside.online, online) != online);
}

/// The network became another one, so the old connection may be dead.
pub fn network_changed() {
    OUTSIDE.send_modify(|outside| outside.network += 1);
}

/// Where one connection stands.
#[derive(Default)]
struct Each {
    due: Option<Moment>,
    quiet: bool,
    up: bool,
}

/// The connections there are (one per account), told of as if they were
/// one: the phone has one alarm, one wakelock and one state to show.
#[derive(Default)]
struct All(HashMap<u64, Each>);

impl All {
    /// What to say of `pulse` from connection `id`. With one connection,
    /// just that.
    fn merge(&mut self, id: u64, pulse: Pulse) -> Option<Pulse> {
        let each = self.0.entry(id).or_default();
        each.quiet = pulse == Pulse::Quiet;
        match pulse {
            Pulse::Due(wait) => each.due = Some(Moment::now() + wait),
            Pulse::Up => each.up = true,
            Pulse::Connecting | Pulse::Down => each.up = false,
            Pulse::Quiet => {}
        }
        match pulse {
            Pulse::Due(wait) => Some(Pulse::Due(self.first_but(id).map_or(wait, |other| other.min(wait)))),
            Pulse::Up => self.0.values().all(|each| each.up).then_some(pulse),
            Pulse::Quiet => self.0.values().all(|each| each.quiet).then_some(pulse),
            Pulse::Connecting | Pulse::Down => Some(pulse),
        }
    }

    /// How long until the first of the others has to run.
    fn first_but(&self, id: u64) -> Option<Duration> {
        self.0.iter().filter(|(other, _)| **other != id).filter_map(|(_, each)| each.due).min().map(Moment::until)
    }

    /// A connection is over for good: what holds for those left.
    fn forget(&mut self, id: u64) -> Vec<Pulse> {
        self.0.remove(&id);
        if self.0.is_empty() {
            return Vec::new();
        }
        let mut pulses: Vec<Pulse> = self.first_but(id).map(Pulse::Due).into_iter().collect();
        if self.0.values().all(|each| each.up) {
            pulses.push(Pulse::Up);
        }
        if self.0.values().all(|each| each.quiet) {
            pulses.push(Pulse::Quiet);
        }
        pulses
    }
}

static ALL: LazyLock<Mutex<All>> = LazyLock::new(Mutex::default);
static IDS: AtomicU64 = AtomicU64::new(0);

/// What happened outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum News {
    Woken,
    Network,
    Back,
}

/// One connection loop's view of the outside.
pub(crate) struct Link {
    id: u64,
    outside: watch::Receiver<Outside>,
    seen: Outside,
}

impl Link {
    pub fn new() -> Self {
        let outside = OUTSIDE.subscribe();
        let seen = *outside.borrow();
        Self { id: IDS.fetch_add(1, Ordering::Relaxed), outside, seen }
    }

    pub fn tell(&self, pulse: Pulse) {
        let Some(hook) = HOOK.get() else { return };
        // Held while it is told, so two connections' news stay in order.
        let mut all = ALL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pulse) = all.merge(self.id, pulse) {
            hook(pulse);
        }
    }

    /// Waits for news. Safe to drop and call again.
    pub async fn news(&mut self) -> News {
        loop {
            let now = *self.outside.borrow_and_update();
            // One at a time: what else happened comes with the next call.
            if now.network != self.seen.network {
                self.seen.network = now.network;
                return News::Network;
            }
            if now.woken != self.seen.woken {
                self.seen.woken = now.woken;
                return News::Woken;
            }
            if now.back != self.seen.back {
                self.seen.back = now.back;
                return News::Back;
            }
            if self.outside.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    /// Waits until the network becomes another one.
    pub async fn another_network(&mut self) {
        while self.news().await != News::Network {}
    }

    /// Waits before another attempt. Another network or someone coming back
    /// to the app ends the wait, but not before a second is over, however
    /// often it happens. True when the network changed.
    pub async fn rest(&mut self, wait: Duration) -> bool {
        const LEAST: Duration = Duration::from_secs(1);
        let start = Moment::now();
        let mut until = wait;
        let mut changed = false;
        self.tell(Pulse::Due(wait));
        // A short wait is not worth going to sleep for.
        if wait > Duration::from_secs(5) {
            self.tell(Pulse::Quiet);
        }
        loop {
            let left = until.saturating_sub(start.elapsed());
            if left.is_zero() {
                return changed;
            }
            tokio::select! {
                () = tokio::time::sleep(left) => return changed,
                news = self.news() => if news != News::Woken {
                    changed |= news == News::Network;
                    until = until.min(LEAST);
                }
            }
        }
    }

    /// Waits for a network. True if there was none.
    pub async fn online(&mut self) -> bool {
        let waited = !self.outside.borrow().online;
        if waited {
            // Whatever was due has to wait for the network too.
            if let Ok(mut all) = ALL.lock()
                && let Some(each) = all.0.get_mut(&self.id)
            {
                each.due = None;
            }
            self.tell(Pulse::Quiet);
            if self.outside.wait_for(|outside| outside.online).await.is_err() {
                std::future::pending::<()>().await;
            }
        }
        // What led here is dealt with by the connection about to be made.
        self.seen = *self.outside.borrow();
        waited
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let mut all = ALL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let pulses = all.forget(self.id);
        if let Some(hook) = HOOK.get() {
            pulses.into_iter().for_each(hook);
        }
    }
}

/// A point in time on a clock that goes on while the machine sleeps
/// ([`std::time::Instant`]'s stands still then).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Moment(Duration);

impl Moment {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn now() -> Self {
        #[cfg(test)]
        if let Some(now) = tests::pretend_now() {
            return now;
        }
        let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: `time` is a valid place for the answer, and Linux has had
        // this clock since 2.6.39.
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &raw mut time) };
        Self(Duration::new(time.tv_sec as u64, time.tv_nsec as u32))
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub fn now() -> Self {
        #[cfg(test)]
        if let Some(now) = tests::pretend_now() {
            return now;
        }
        static START: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
        Self(START.elapsed())
    }

    pub fn elapsed(self) -> Duration {
        Self::now().0.saturating_sub(self.0)
    }

    pub fn until(self) -> Duration {
        self.0.saturating_sub(Self::now().0)
    }
}

impl std::ops::Add<Duration> for Moment {
    type Output = Self;
    fn add(self, more: Duration) -> Self {
        Self(self.0 + more)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static SLEPT: Cell<Option<(tokio::time::Instant, Duration)>> = const { Cell::new(None) };
    }

    /// Under tokio's stopped test clock: that clock, plus the time "asleep".
    pub(super) fn pretend_now() -> Option<Moment> {
        SLEPT.get().map(|(start, slept)| Moment(start.elapsed() + slept))
    }

    fn sleep_phone(time: Duration) {
        let (start, slept) = SLEPT.get().unwrap_or((tokio::time::Instant::now(), Duration::ZERO));
        SLEPT.set(Some((start, slept + time)));
    }

    /// A link of its own, so tests do not hear each other.
    fn link() -> (watch::Sender<Outside>, Link) {
        let seen = Outside { online: true, network: 0, woken: 0, back: 0 };
        let sender = watch::Sender::new(seen);
        let outside = sender.subscribe();
        (sender, Link { id: u64::MAX, outside, seen })
    }

    #[tokio::test(start_paused = true)]
    async fn several_connections_are_told_of_as_one() {
        sleep_phone(Duration::ZERO);
        let secs = Duration::from_secs;
        let mut all = All::default();
        // Alone, everything is passed on.
        for pulse in [Pulse::Connecting, Pulse::Up, Pulse::Due(secs(40)), Pulse::Quiet, Pulse::Down] {
            assert_eq!(all.merge(1, pulse), Some(pulse));
        }
        all.merge(1, Pulse::Up);
        all.merge(1, Pulse::Due(secs(40)));
        all.merge(1, Pulse::Quiet);
        // The second one keeps the phone awake until it is done too, and
        // the first beat due is the one it is woken for.
        assert_eq!(all.merge(2, Pulse::Connecting), Some(Pulse::Connecting));
        assert_eq!(all.merge(1, Pulse::Quiet), None);
        assert_eq!(all.merge(2, Pulse::Up), Some(Pulse::Up));
        assert_eq!(all.merge(2, Pulse::Due(secs(10))), Some(Pulse::Due(secs(10))));
        assert_eq!(all.merge(2, Pulse::Quiet), Some(Pulse::Quiet));
        assert_eq!(all.merge(1, Pulse::Due(secs(41))), Some(Pulse::Due(secs(10))));
        assert_eq!(all.merge(2, Pulse::Down), Some(Pulse::Down));
        assert_eq!(all.merge(1, Pulse::Up), None, "the other is not back yet");
        // One logged out: the other goes on.
        assert_eq!(all.forget(2), [Pulse::Due(secs(41)), Pulse::Up]);
        assert_eq!(all.forget(1), []);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_counts_the_time_asleep_once_woken() {
        sleep_phone(Duration::ZERO);
        let (outside, mut link) = link();
        let start = tokio::time::Instant::now();
        let wait = tokio::spawn(async move {
            SLEPT.set(Some((start, Duration::ZERO)));
            link.rest(Duration::from_secs(30)).await
        });
        tokio::time::sleep(Duration::from_secs(5)).await;
        sleep_phone(Duration::from_secs(60));
        outside.send_modify(|outside| outside.woken += 1);
        assert!(!wait.await.unwrap());
        assert_eq!(start.elapsed(), Duration::from_secs(5));
    }

    #[tokio::test(start_paused = true)]
    async fn another_network_shortens_the_wait_but_never_below_a_second() {
        sleep_phone(Duration::ZERO);
        let (outside, mut link) = link();
        let start = tokio::time::Instant::now();
        let rest = tokio::spawn(async move { link.rest(Duration::from_secs(30)).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        for _ in 0..5 {
            outside.send_modify(|outside| outside.network += 1);
            tokio::task::yield_now().await;
        }
        assert!(rest.await.unwrap());
        assert_eq!(start.elapsed(), Duration::from_secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn coming_back_to_the_app_ends_a_long_wait() {
        sleep_phone(Duration::ZERO);
        let (outside, mut link) = link();
        let start = tokio::time::Instant::now();
        let rest = tokio::spawn(async move { link.rest(Duration::from_secs(30)).await });
        tokio::time::sleep(Duration::from_secs(8)).await;
        outside.send_modify(|outside| outside.back += 1);
        assert!(!rest.await.unwrap(), "the network is the same, so the backoff goes on");
        assert_eq!(start.elapsed(), Duration::from_secs(8));
    }

    #[tokio::test(start_paused = true)]
    async fn no_attempt_without_a_network() {
        let (outside, mut link) = link();
        assert!(!link.online().await);
        outside.send_modify(|outside| outside.online = false);
        let start = tokio::time::Instant::now();
        let online = tokio::spawn(async move { link.online().await });
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert!(!online.is_finished());
        outside.send_modify(|outside| outside.online = true);
        assert!(online.await.unwrap());
        assert_eq!(start.elapsed(), Duration::from_secs(3600));
    }
}
