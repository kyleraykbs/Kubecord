//! Makes a running capture follow the network: its bitrate, its framerate, or
//! both.

use std::time::{Duration, Instant};

use crate::adapt::{BitrateController, Memory, Report};
use crate::settings::{AdaptPriority, VideoSettings};

/// Where the framerate stands in its range (1 at the top, 0 at the bottom)
/// for the bitrate's `level` in its own.
pub fn framerate_level(level: f64, priority: AdaptPriority) -> f64 {
    let level = level.clamp(0.0, 1.0);
    match priority {
        AdaptPriority::Balanced => level,
        AdaptPriority::Bitrate => ((level - 0.5) * 2.0).max(0.0),
        AdaptPriority::Framerate => (level * 2.0).min(1.0),
    }
}

/// Framerates an adapting capture moves between, besides the ends of its
/// own range.
const FRAMERATE_STEPS: [u32; 8] = [5, 10, 15, 20, 24, 30, 45, 60];
/// The least time between changes of framerate: each one restarts the
/// encoder's stream with a keyframe.
const FRAMERATE_CHANGE_SPACING: Duration = Duration::from_secs(10);
/// The least time between changes of a hardware encoder's bitrate. x264
/// takes a new bitrate in its stride; `vah264enc` starts its stream over
/// with a keyframe, and its keyframes are large (a third of a second of
/// bitrate), so steps are gathered up rather than taken one by one.
const HARDWARE_BITRATE_SPACING: Duration = Duration::from_secs(10);
/// The same when it comes down: packets are being lost meanwhile.
const HARDWARE_CUT_SPACING: Duration = Duration::from_secs(3);

/// Whether a change last made at `changed` may be followed by another.
fn spaced(changed: Option<Instant>, spacing: Duration) -> bool {
    changed.is_none_or(|changed| changed.elapsed() >= spacing)
}

/// The framerate for a `level` of the connection (1 good, 0 at its worst)
/// within `min..=max`: the highest step not above that share of the range.
pub fn framerate_for(level: f64, min: u32, max: u32) -> u32 {
    if min >= max {
        return max;
    }
    let wanted = f64::from(min) + level.clamp(0.0, 1.0) * f64::from(max - min);
    FRAMERATE_STEPS
        .iter()
        .copied()
        .chain([min, max])
        .filter(|step| (min..=max).contains(step) && f64::from(*step) <= wanted + 0.5)
        .max()
        .unwrap_or(min)
}

/// What a running capture adapts to the network, and where it stands.
pub struct Steering {
    controller: BitrateController,
    /// The encoder's bitrate follows the controller. (With a fixed bitrate
    /// the controller still runs, to steer the framerate.)
    bitrate: bool,
    follows_estimate: bool,
    /// The framerate's range, when it adapts: lowest, highest.
    fps: Option<(u32, u32)>,
    current_fps: u32,
    fps_changed: Option<Instant>,
    /// With both adapting, which gives way first.
    priority: AdaptPriority,
    /// The bitrate the encoder was last given.
    applied_kbps: u32,
    bitrate_changed: Option<Instant>,
    /// The encoder starts afresh at every change of bitrate, so they are
    /// spaced out.
    hardware: bool,
}

impl Steering {
    /// Lets the capture follow the network as `settings` ask: the bitrate
    /// (when it is automatic), the framerate (when it has a range), both
    /// or neither. `memory` is what an earlier capture learned of the
    /// connection; what `before`, this one's own, did is kept otherwise.
    /// None when neither adapts. Also the bitrate to give the encoder now,
    /// when that is not what `settings` say.
    pub fn start(
        settings: &VideoSettings,
        memory: Option<Memory>,
        before: Option<Self>,
        hardware: bool,
    ) -> (Option<Self>, Option<u32>) {
        let fps = (settings.fps_floor > 0 && settings.fps_floor < settings.fps)
            .then_some((settings.fps_floor, settings.fps));
        let controller = if settings.adaptive_bitrate {
            BitrateController::with_range(
                settings.bitrate_floor_kbps,
                settings.bitrate_kbps,
                settings.bitrate_top_kbps,
            )
        } else {
            // A fixed bitrate: the controller only steers the framerate,
            // in units of its own.
            BitrateController::with_range(300, 1000, 1000)
        };
        let controller = match memory.or_else(|| before.as_ref().filter(|before| before.bitrate).map(|before| before.controller.memory().clone())) {
            Some(memory) if settings.adaptive_bitrate => controller.remember(memory),
            _ => controller,
        };
        let applied_kbps = if settings.adaptive_bitrate {
            controller.current()
        } else {
            settings.bitrate_kbps
        };
        let set = (applied_kbps != settings.bitrate_kbps || before.is_some()).then_some(applied_kbps);
        let steering = (settings.adaptive_bitrate || fps.is_some()).then(|| Self {
            controller,
            bitrate: settings.adaptive_bitrate,
            follows_estimate: settings.bitrate_follows_estimate,
            fps,
            current_fps: settings.fps,
            fps_changed: None,
            priority: settings.adapt_priority,
            applied_kbps,
            bitrate_changed: None,
            hardware,
        });
        (steering, set)
    }

    /// What was learned of the connection, for the capture after this one.
    pub fn memory(&self) -> Option<Memory> {
        self.bitrate.then(|| self.controller.memory().clone())
    }

    /// The bitrate it aims for (when the bitrate adapts) and its framerate
    /// (when that does).
    pub fn adapted(&self) -> (Option<u32>, Option<u32>) {
        (self.bitrate.then_some(self.applied_kbps), self.fps.map(|_| self.current_fps))
    }

    /// How the network treated the video lately (see [`crate::adapt`]),
    /// and what to change about it: `set_framerate` says whether it could.
    pub fn report(&mut self, mut report: Report, set_bitrate: impl FnOnce(u32), set_framerate: impl FnOnce(u32) -> bool) {
        if !self.follows_estimate {
            report.ceiling_kbps = 0;
        }
        self.controller.report(report);
        let kbps = self.controller.current();
        let spacing = match (self.hardware, kbps < self.applied_kbps) {
            (false, _) => Duration::ZERO,
            (true, true) => HARDWARE_CUT_SPACING,
            (true, false) => HARDWARE_BITRATE_SPACING,
        };
        if self.bitrate && kbps != self.applied_kbps && spaced(self.bitrate_changed, spacing) {
            tracing::info!(
                from_kbps = self.applied_kbps,
                to_kbps = kbps,
                ?report,
                memory = ?self.controller.memory(),
                "video bitrate adapted"
            );
            self.applied_kbps = kbps;
            self.bitrate_changed = Some(Instant::now());
            set_bitrate(kbps);
        }
        let Some((min, max)) = self.fps else {
            return;
        };
        // A priority only means something when both adapt.
        let priority = if self.bitrate { self.priority } else { AdaptPriority::Balanced };
        let wanted = framerate_for(framerate_level(self.controller.level(), priority), min, max);
        if wanted != self.current_fps
            && spaced(self.fps_changed, FRAMERATE_CHANGE_SPACING)
            && set_framerate(wanted)
        {
            tracing::info!(
                from_fps = self.current_fps,
                to_fps = wanted,
                "video framerate adapted"
            );
            self.current_fps = wanted;
            self.fps_changed = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_framerate_follows_the_level_in_steps_within_its_range() {
        assert_eq!(framerate_for(1.0, 15, 30), 30);
        assert_eq!(framerate_for(0.0, 15, 30), 15);
        // Halfway between 15 and 30 is 22.5: the step below it.
        assert_eq!(framerate_for(0.5, 15, 30), 20);
        assert_eq!(framerate_for(0.7, 15, 30), 24);
        // The ends of the range count even when they are not steps.
        assert_eq!(framerate_for(0.0, 12, 50), 12);
        assert_eq!(framerate_for(1.0, 12, 50), 50);
        // No range, no change.
        assert_eq!(framerate_for(0.2, 30, 30), 30);
    }

    #[test]
    fn a_priority_decides_how_soon_the_framerate_gives_way() {
        use AdaptPriority::*;
        for priority in [Balanced, Bitrate, Framerate] {
            assert_eq!(framerate_level(1.0, priority), 1.0);
            assert_eq!(framerate_level(0.0, priority), 0.0);
        }
        assert_eq!(framerate_level(0.75, Balanced), 0.75);
        assert_eq!(framerate_level(0.75, Bitrate), 0.5);
        assert_eq!(framerate_level(0.75, Framerate), 1.0);
        assert_eq!(framerate_level(0.25, Bitrate), 0.0);
        assert_eq!(framerate_level(0.25, Framerate), 0.5);
    }
}
