//! Picks a bitrate the connection carries without losing packets, from how
//! it treated the video so far.
//!
//! What the network does now says little about what it will do at a higher
//! rate, so the controller remembers. Where packets were lost is a *wall*:
//! it settles a little under it and stays. Going past the wall again is a
//! test, made only after a calm spell, and each failed test doubles the calm
//! the next one takes, up to a quarter of an hour. So a connection with a
//! limit is found out in a few tries rather than run into every half minute.
//! A wall that turns out to be gone (the test went well) is forgotten.
//!
//! Loss that does not ease as the bitrate comes down is the line's own
//! (poor Wi-Fi, a server that asks for much again), not ours: it is noted as
//! such instead of taking the picture all the way down for nothing. Such loss
//! is mostly so many packets a frame, not a share of them, so cutting makes
//! the share larger: how high it is says little, that it did not fall says all.

use std::collections::VecDeque;

/// Loss in one report (two seconds) that means trouble.
const TROUBLE: f64 = 0.02;
/// Loss below which a report counts as calm.
const CALM: f64 = 0.008;
/// Loss that calls for a larger cut at once.
const HEAVY: f64 = 0.10;
/// Loss that is beyond any line's own. (A queue that spills loses this much
/// only when a quarter more is sent than fits; the two cuts before a line is
/// blamed would have shown on that.)
const FLOOD: f64 = 0.20;
/// Cuts in a row that did not help before the line is blamed; more when much
/// is lost, which is as likely a rough minute of somebody else's making.
const CONVINCED: u32 = 2;
const CONVINCED_HEAVY: u32 = 4;
/// Reports of trouble at the floor before the line is blamed for them.
const PATIENCE: u32 = 15;
/// How far a line's own loss swings from one report to the next, as a factor.
const SWING: f64 = 1.5;
/// Calm reports after trouble before the bitrate moves up at all; more for
/// each recent trouble, to this many.
const SETTLE: u32 = 6;
const SETTLE_MOST: u32 = 30;
/// Calm reports between two steps up.
const STEP_EVERY: u32 = 4;
/// The same, and the step, while nothing was ever lost: there is no limit
/// known to be careful of.
const OPENING_EVERY: u32 = 2;
const OPENING_STEP: f64 = 1.15;
/// Calm reports before the first test of a wall (a minute), and the most
/// (16 minutes).
const FIRST_TEST: u32 = 30;
const LAST_TEST: u32 = 480;
/// Calm reports that make up for one trouble (twenty minutes).
const FORGIVEN_AFTER: u32 = 600;
/// How far under a wall it settles.
const UNDER_WALL: f64 = 0.88;
/// A round trip this much over the usual one (ms, and twice it) means
/// packets are queueing: the limit is near, before any is lost.
const QUEUEING_MS: u32 = 120;
/// About what one video packet carries, in kbit/s when sent once a report.
const KBPS_PER_PACKET: f64 = 4.6;

/// How the connection treated the video since the last report.
#[derive(Clone, Copy, Debug, Default)]
pub struct Report {
    /// Video packets sent, and asked for again.
    pub sent: u32,
    pub lost: u32,
    /// The receiver's own estimate of what fits (zero: unknown, or not to
    /// be followed).
    pub ceiling_kbps: u32,
    /// The last round trip to the server.
    pub rtt_ms: Option<u32>,
}

/// See the module.
#[derive(Clone, Debug)]
pub struct BitrateController {
    floor: u32,
    /// Enough for the picture at its full framerate; also where it starts.
    target: u32,
    top: u32,
    current: u32,
    memory: Memory,
}

/// What was learned about the connection. It outlives a change of settings
/// or of what is shared: the connection is the same.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    /// The bitrate packets were last lost at.
    wall: Option<u32>,
    /// Packets were lost in numbers at some point.
    tried: bool,
    /// Troubles not yet made up for by calm.
    strikes: u32,
    /// Calm reports since the last trouble, since the last step up, and
    /// toward forgiving a strike.
    calm: u32,
    since_step: u32,
    toward_forgiven: u32,
    /// Loss the line has whatever is sent, and the most that may be made of
    /// it.
    line_loss: f64,
    line_most: f64,
    /// The last cut: the loss that caused it and how many reports ago.
    cut: Option<(f64, u32)>,
    /// Where the latest spell of cuts began: the bitrate and the loss.
    descent: Option<(u32, f64)>,
    /// Cuts in a row that did not help.
    fruitless: u32,
    /// Reports of trouble since it came down to the floor.
    at_floor: u32,
    /// Recent round trips; the least is the unloaded one.
    rtts: VecDeque<u32>,
}

impl BitrateController {
    /// Between `floor_kbps` (zero: three tenths of the target) and
    /// `top_kbps`, starting at `target_kbps`.
    pub fn with_range(floor_kbps: u32, target_kbps: u32, top_kbps: u32) -> Self {
        let top = top_kbps.max(target_kbps);
        let floor = match floor_kbps {
            0 => (target_kbps * 3 / 10).max(300),
            floor => floor,
        };
        Self {
            target: target_kbps,
            floor: floor.min(target_kbps),
            top,
            current: target_kbps,
            memory: Memory::default(),
        }
    }

    /// Goes on with what another learned of the same connection: starts
    /// under the wall it found.
    pub fn remember(mut self, memory: Memory) -> Self {
        if let Some(wall) = memory.wall {
            self.current = self.current.min(under(wall)).max(self.floor);
        }
        self.memory = memory;
        self
    }

    pub fn memory(&self) -> &Memory {
        &self.memory
    }

    pub fn current(&self) -> u32 {
        self.current
    }

    /// Where it stands between the floor and enough for the full picture:
    /// 1 at that or above, 0 at the floor.
    pub fn level(&self) -> f64 {
        if self.target <= self.floor {
            return 1.0;
        }
        (f64::from(self.current.saturating_sub(self.floor)) / f64::from(self.target - self.floor))
            .min(1.0)
    }

    /// Takes one report; returns the new bitrate when it changes.
    pub fn report(&mut self, report: Report) -> Option<u32> {
        if report.sent < 50 {
            // Too little sent to judge by.
            return None;
        }
        let before = self.current;
        let loss = f64::from(report.lost) / f64::from(report.sent);
        let queueing = self.memory.queueing(report.rtt_ms);
        if let Some((_, ago)) = self.memory.cut.as_mut() {
            *ago += 1;
        }
        let line = self.memory.line_loss * SWING;
        if loss >= line + TROUBLE {
            self.trouble(loss);
        } else {
            if self.memory.line_loss > 0.0 {
                // It was judged by one report, so it settles, but not far up:
                // loss that grows as the bitrate does is not the line's.
                self.memory.line_loss =
                    (self.memory.line_loss * 0.95 + loss * 0.05).min(self.memory.line_most);
            }
            if loss < line + CALM && !queueing {
                // A still picture sends next to nothing, which shows
                // nothing about more.
                if f64::from(report.sent) * KBPS_PER_PACKET >= f64::from(self.current) * 0.4 {
                    self.calm();
                }
            } else {
                // Not trouble, but no sign of room either.
                self.memory.calm = self.memory.calm.saturating_sub(3);
                self.memory.since_step = 0;
            }
        }
        if report.ceiling_kbps > 0 {
            let ceiling = (report.ceiling_kbps * 95 / 100).max(self.floor);
            self.current = self.current.min(ceiling);
        }
        (self.current != before).then_some(self.current)
    }

    fn trouble(&mut self, loss: f64) {
        let memory = &mut self.memory;
        memory.tried = true;
        memory.calm = 0;
        memory.since_step = 0;
        memory.toward_forgiven = 0;
        if let Some((earlier, ago)) = memory.cut {
            // What was sent before the cut took hold is still being asked
            // for: the same trouble, unless it is getting worse.
            if ago <= 1 && loss < earlier * 1.5 && loss < HEAVY {
                return;
            }
            // At the floor there is nothing left to cut, so what tells is
            // whether coming down there helped at all.
            let unhelped = if self.current > self.floor {
                ago <= 4 && loss > earlier * 0.7
            } else {
                memory.descent.is_some_and(|(from, lost)| {
                    f64::from(from) >= f64::from(self.floor) * 1.5 && loss > lost * 0.7
                })
            };
            memory.fruitless = if unhelped { memory.fruitless + 1 } else { 0 };
        }
        memory.at_floor = if self.current > self.floor { 0 } else { memory.at_floor + 1 };
        if memory.at_floor >= PATIENCE {
            // As low as it goes for a while now, and still losing: staying
            // there gains nothing. If more is lost further up, it is back
            // here soon.
            memory.fruitless = CONVINCED_HEAVY;
        }
        let convinced = if loss < HEAVY { CONVINCED } else { CONVINCED_HEAVY };
        if memory.fruitless >= convinced && loss < FLOOD {
            // Cut after cut, and as much lost as before: it is the line.
            memory.line_loss = loss;
            memory.line_most = loss * 1.25;
            memory.wall = None;
            memory.strikes = 0;
            memory.fruitless = 0;
            memory.at_floor = 0;
            memory.cut = None;
            return;
        }
        // The same spell of trouble going on is one strike.
        if memory.cut.is_none_or(|(_, ago)| ago > 4) {
            memory.strikes = (memory.strikes + 1).min(8);
            if self.current > self.floor {
                memory.descent = Some((self.current, loss));
            }
        }
        memory.wall = Some(self.current);
        memory.cut = Some((loss, 0));
        let kept = if loss >= HEAVY { 0.7 } else { 0.85 };
        self.current = ((f64::from(self.current) * kept) as u32).max(self.floor);
    }

    fn calm(&mut self) {
        let memory = &mut self.memory;
        memory.calm += 1;
        memory.since_step += 1;
        memory.toward_forgiven += 1;
        if memory.toward_forgiven >= FORGIVEN_AFTER {
            memory.toward_forgiven = 0;
            memory.strikes = memory.strikes.saturating_sub(1);
        }
        let settled = memory.strikes == 0 || memory.calm >= (SETTLE * memory.strikes).min(SETTLE_MOST);
        if !settled || memory.since_step < if memory.tried { STEP_EVERY } else { OPENING_EVERY } || self.current >= self.top {
            return;
        }
        let (limit, step) = match memory.wall {
            Some(wall) if self.current < under(wall) => (under(wall), 1.08),
            Some(_) => {
                let wait = (FIRST_TEST << memory.strikes.saturating_sub(1).min(4)).min(LAST_TEST);
                if memory.calm < wait {
                    return;
                }
                // Gently: a test should cost a few packets, not a freeze.
                (self.top, 1.04)
            }
            None if !memory.tried => (self.top, OPENING_STEP),
            None => (self.top, 1.08),
        };
        memory.since_step = 0;
        let next = (f64::from(self.current) * step) as u32;
        self.current = next.max(self.current + 1).min(limit).min(self.top);
        if memory.wall.is_some_and(|wall| f64::from(self.current) > f64::from(wall) * 1.1) {
            // Well past it and calm: it is not there any more.
            memory.wall = None;
            memory.strikes = memory.strikes.saturating_sub(1);
        }
    }
}

fn under(wall: u32) -> u32 {
    (f64::from(wall) * UNDER_WALL) as u32
}

impl Memory {
    fn queueing(&mut self, rtt: Option<u32>) -> bool {
        let Some(rtt) = rtt else {
            return false;
        };
        if self.rtts.len() == 60 {
            self.rtts.pop_front();
        }
        self.rtts.push_back(rtt);
        let usual = self.rtts.iter().copied().min().unwrap_or(rtt);
        rtt > usual * 2 && rtt > usual + QUEUEING_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lossy(lost: u32) -> Report {
        Report { sent: 1000, lost, ..Report::default() }
    }

    /// A link that carries `capacity(report)` kbit/s, give or take a tenth
    /// as it drifts. Over that its queue spills: a burst of loss, 6% at
    /// least. It loses `line` of everything besides. Returns the reports in which video was
    /// lost in numbers, and the bitrate at each report.
    fn drive(
        controller: &mut BitrateController,
        reports: u32,
        line: f64,
        capacity: impl Fn(u32) -> u32,
    ) -> (Vec<u32>, Vec<u32>) {
        let (mut spikes, mut rates) = (Vec::new(), Vec::new());
        for at in 0..reports {
            let rate = f64::from(controller.current());
            let sent = (rate / KBPS_PER_PACKET) as u32;
            let drift = 1.0 + 0.1 * (f64::from(at) / 23.0).sin() * (f64::from(at) / 7.0).cos();
            let over = match (rate - f64::from(capacity(at)) * drift) / rate {
                over if over > 0.0 => over.max(0.06),
                _ => 0.0,
            };
            let lost = (f64::from(sent) * (over + line)) as u32;
            if over >= TROUBLE {
                spikes.push(at);
            }
            controller.report(Report { sent, lost, ..Report::default() });
            rates.push(controller.current());
        }
        (spikes, rates)
    }

    fn average(rates: &[u32]) -> u32 {
        (rates.iter().map(|rate| u64::from(*rate)).sum::<u64>() / rates.len() as u64) as u32
    }

    #[test]
    fn a_limit_is_found_and_then_left_alone() {
        // An hour on a line that carries 3 Mbit/s, asked for up to 10.
        let mut controller = BitrateController::with_range(500, 4000, 10_000);
        let (spikes, rates) = drive(&mut controller, 1800, 0.0, |_| 3000);
        println!("spikes at {spikes:?}, average {} kbit/s", average(&rates[60..]));
        // (The controller before this one: 187, half of them in the second
        // half hour.)
        assert!(spikes.len() <= 10, "{spikes:?}");
        assert!(spikes.iter().filter(|at| **at > 900).count() <= 3, "{spikes:?}");
        assert!(average(&rates[60..]) > 2400, "{}", average(&rates[60..]));
    }

    #[test]
    fn the_limit_is_tested_less_and_less() {
        let mut controller = BitrateController::with_range(500, 4000, 10_000);
        let (spikes, _) = drive(&mut controller, 1800, 0.0, |_| 3000);
        // Not each gap longer than the last (the line drifts), but far
        // fewer in the second half hour.
        let early = spikes.iter().filter(|at| **at < 900).count();
        assert!((spikes.len() - early) * 2 <= early, "{spikes:?}");
        // None within a minute of the last, once it knows the limit.
        let known = &spikes[2..];
        assert!(known.windows(2).all(|pair| pair[1] - pair[0] >= FIRST_TEST), "{spikes:?}");
    }

    #[test]
    fn a_connection_that_recovers_is_used_again() {
        // Two bad minutes in the middle.
        let mut controller = BitrateController::with_range(500, 4000, 6000);
        let (_, rates) = drive(&mut controller, 1200, 0.0, |at| if (60..120).contains(&at) { 1200 } else { 8000 });
        assert!(rates[119] <= 1400, "{}", rates[119]);
        assert_eq!(*rates.last().unwrap(), 6000);
        // Not in a hurry: nothing past the wall within a minute of it.
        assert!(rates[140] < 1500, "{}", rates[140]);
    }

    #[test]
    fn a_line_that_always_loses_some_keeps_its_picture() {
        // 4% lost whatever is sent: cutting does not help.
        let mut controller = BitrateController::with_range(500, 4000, 4000);
        let (_, rates) = drive(&mut controller, 300, 0.04, |_| 20_000);
        assert!(*rates.last().unwrap() > 3500, "{:?}", rates.last());
        assert!(rates.iter().min().unwrap() > &2000);
    }

    #[test]
    fn packets_asked_for_again_at_every_frame_leave_the_framerate_alone() {
        // From a real Go Live of four hours: one packet of every other frame
        // asked for again and repaired at once, whatever was sent, from a
        // line that carried a camera beside it without losing anything. It
        // was taken for a bad line and shown at the lowest framerate allowed
        // nearly all the time. Packets a frame and the share of frames hit
        // go up and down as they did there.
        let mut controller = BitrateController::with_range(300, 1000, 1000);
        let mut levels = Vec::new();
        for at in 0..3600u32 {
            let per_frame = 5 + (at / 40) % 8;
            let hit = 0.45 + 0.25 * (f64::from(at) / 9.0).sin();
            let report = Report { sent: 40 * per_frame, lost: (40.0 * hit) as u32, ..Report::default() };
            controller.report(report);
            levels.push(controller.level());
        }
        let settled = &levels[300..];
        let average = settled.iter().sum::<f64>() / settled.len() as f64;
        println!("average level {average:.2}");
        assert!(average > 0.8, "{average}");
    }

    #[test]
    fn a_lossy_line_with_a_limit_still_has_its_limit_found() {
        let mut controller = BitrateController::with_range(500, 4000, 10_000);
        let (spikes, rates) = drive(&mut controller, 1800, 0.05, |_| 3000);
        println!("{} spikes, average {} kbit/s", spikes.len(), average(&rates[60..]));
        assert!(spikes.len() <= 40, "{spikes:?}");
        assert!(average(&rates[60..]) > 1800, "{}", average(&rates[60..]));
        // Far too little room: down to the floor, and there to stay.
        let mut starved = BitrateController::with_range(500, 4000, 10_000);
        let (_, rates) = drive(&mut starved, 600, 0.0, |_| 400);
        assert!(average(&rates[60..]) < 650, "{}", average(&rates[60..]));
    }

    #[test]
    fn one_burst_costs_little_and_a_flood_takes_it_to_the_floor() {
        let mut controller = BitrateController::with_range(1200, 4000, 4000);
        assert_eq!(controller.report(lossy(5)), None);
        assert_eq!(controller.report(lossy(25)), Some(3400));
        // The rest of the same burst.
        assert_eq!(controller.report(lossy(30)), None);
        for _ in 0..30 {
            controller.report(lossy(200));
        }
        assert_eq!((controller.current(), controller.level()), (1200, 0.0));
        // Too little sent says nothing.
        assert_eq!(controller.report(Report { sent: 10, lost: 10, ..Report::default() }), None);
    }

    #[test]
    fn a_growing_round_trip_or_a_still_picture_is_no_reason_to_climb() {
        let mut slow = BitrateController::with_range(500, 2000, 8000);
        slow.report(Report { rtt_ms: Some(30), ..lossy(0) });
        for _ in 0..50 {
            assert_eq!(slow.report(Report { rtt_ms: Some(400), ..lossy(0) }), None);
        }
        let mut still = BitrateController::with_range(500, 2000, 8000);
        for _ in 0..50 {
            assert_eq!(still.report(Report { sent: 60, ..Report::default() }), None);
        }
        let mut free = BitrateController::with_range(500, 2000, 4000);
        for _ in 0..100 {
            free.report(Report { rtt_ms: Some(30), ..lossy(0) });
        }
        assert_eq!(free.current(), 4000);
    }

    #[test]
    fn the_receivers_estimate_caps_it_and_the_range_is_kept_to() {
        let mut controller = BitrateController::with_range(0, 4000, 4000);
        assert_eq!(controller.report(Report { ceiling_kbps: 3000, ..lossy(0) }), Some(2850));
        // A floor above the target is the target.
        assert_eq!(BitrateController::with_range(5000, 1000, 1000).current(), 1000);
    }

    #[test]
    fn what_was_learned_carries_over() {
        let mut first = BitrateController::with_range(500, 4000, 10_000);
        drive(&mut first, 300, 0.0, |_| 3000);
        let mut second = BitrateController::with_range(500, 6000, 10_000).remember(first.memory().clone());
        assert!(second.current() < 3000, "{}", second.current());
        let (spikes, _) = drive(&mut second, 60, 0.0, |_| 3000);
        assert!(spikes.len() <= 1, "{spikes:?}");
    }
}
