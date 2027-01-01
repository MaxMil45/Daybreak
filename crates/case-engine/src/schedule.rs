//! State machine for the opt-in test at +60 s and +11 min after a resume.
//! It never wakes the PC, never retries a missed window and never runs behind a locked desktop.

use serde::{Deserialize, Serialize};

pub const OFFSETS_MS: [i64; 2] = [60_000, 11 * 60_000];
pub const WINDOW_MS: i64 = 15_000;
const CLOCK_TOLERANCE_MS: i64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    MissedWindow,
    DesktopLocked,
    WindowHidden,
    SleptAgain,
    ClockChanged,
    Cancelled,
    AppRestarted,
    ProbeNotUsable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Phase {
    /// Opted in; no sleep seen yet.
    Armed,
    Asleep,
    Waiting { slot: usize, resume_wall: i64, resume_mono: i64 },
    Running { slot: usize, resume_wall: i64, resume_mono: i64 },
    Complete { resume_wall: i64 },
    Unpaired { reason: Stop },
}

#[derive(Debug, Clone, Copy)]
pub struct Now {
    pub wall_ms: i64,
    /// Never goes backwards and ignores clock changes.
    pub mono_ms: i64,
    pub unlocked: bool,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    RunProbe { slot: usize },
}

impl Phase {
    pub fn is_final(self) -> bool {
        matches!(self, Self::Complete { .. } | Self::Unpaired { .. })
    }

    pub fn stop(&mut self, reason: Stop) {
        if !self.is_final() {
            *self = Self::Unpaired { reason };
        }
    }

    pub fn on_suspend(&mut self) {
        match self {
            Self::Armed => *self = Self::Asleep,
            Self::Waiting { .. } | Self::Running { .. } => self.stop(Stop::SleptAgain),
            _ => {}
        }
    }

    /// Windows woke for a moment and went straight back to sleep, so the wake it reported was not the real one.
    pub fn still_asleep(&mut self) {
        match self {
            Self::Armed | Self::Waiting { slot: 0, .. } => *self = Self::Asleep,
            _ => self.on_suspend(),
        }
    }

    /// Only a resume that follows a suspend this app saw counts as verified. Windows can send more than
    /// one resume notice for one wake; the first one sets the time.
    pub fn on_resume(&mut self, wall_ms: i64, mono_ms: i64) {
        if *self == Self::Asleep {
            *self = Self::Waiting { slot: 0, resume_wall: wall_ms, resume_mono: mono_ms };
        }
    }

    pub fn on_tick(&mut self, now: Now) -> Action {
        let Self::Waiting { slot, resume_wall, resume_mono } = *self else { return Action::None };
        let elapsed = now.mono_ms - resume_mono;
        if ((now.wall_ms - resume_wall) - elapsed).abs() > CLOCK_TOLERANCE_MS {
            self.stop(Stop::ClockChanged);
            return Action::None;
        }
        let target = OFFSETS_MS[slot];
        if elapsed < target {
            return Action::None;
        }
        if elapsed > target + WINDOW_MS {
            self.stop(if !now.unlocked { Stop::DesktopLocked } else if !now.visible { Stop::WindowHidden } else { Stop::MissedWindow });
            return Action::None;
        }
        if !now.unlocked || !now.visible {
            return Action::None; // still inside the window: the user may be signing in
        }
        *self = Self::Running { slot, resume_wall, resume_mono };
        Action::RunProbe { slot }
    }

    /// `usable` is true for completed probes and timeouts; anything else cannot form a pair.
    pub fn on_probe_done(&mut self, usable: bool) {
        let Self::Running { slot, resume_wall, resume_mono } = *self else { return };
        *self = if !usable {
            Self::Unpaired { reason: Stop::ProbeNotUsable }
        } else if slot + 1 < OFFSETS_MS.len() {
            Self::Waiting { slot: slot + 1, resume_wall, resume_mono }
        } else {
            Self::Complete { resume_wall }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(ms: i64) -> Now {
        Now { wall_ms: 1_000_000 + ms, mono_ms: ms, unlocked: true, visible: true }
    }
    fn resumed() -> Phase {
        let mut p = Phase::Armed;
        p.on_suspend();
        p.on_resume(1_000_000, 0);
        p
    }

    #[test]
    fn runs_both_probes_at_their_offsets() {
        let mut p = resumed();
        p.on_resume(1_005_000, 5_000); // second notice for the same wake
        assert_eq!(p.on_tick(at(59_999)), Action::None);
        assert_eq!(p.on_tick(at(60_200)), Action::RunProbe { slot: 0 });
        assert_eq!(p.on_tick(at(60_700)), Action::None);
        p.on_probe_done(true);
        assert_eq!(p.on_tick(at(120_000)), Action::None);
        assert_eq!(p.on_tick(at(660_100)), Action::RunProbe { slot: 1 });
        p.on_probe_done(true);
        assert_eq!(p, Phase::Complete { resume_wall: 1_000_000 });
    }

    #[test]
    fn a_resume_without_a_seen_suspend_does_not_count() {
        let mut p = Phase::Armed;
        p.on_resume(0, 0);
        assert_eq!(p, Phase::Armed);
    }

    #[test]
    fn delayed_unlock_runs_inside_the_window_and_is_unpaired_after_it() {
        let mut p = resumed();
        assert_eq!(p.on_tick(Now { unlocked: false, ..at(61_000) }), Action::None);
        assert_eq!(p.clone().on_tick(at(74_000)), Action::RunProbe { slot: 0 });
        p.on_tick(Now { unlocked: false, ..at(75_001) });
        assert_eq!(p, Phase::Unpaired { reason: Stop::DesktopLocked });
        let mut p = resumed();
        p.on_tick(Now { visible: false, ..at(76_000) });
        assert_eq!(p, Phase::Unpaired { reason: Stop::WindowHidden });
        let mut p = resumed();
        p.on_tick(at(76_000));
        assert_eq!(p, Phase::Unpaired { reason: Stop::MissedWindow });
    }

    #[test]
    fn new_sleep_clock_change_and_cancel_invalidate() {
        let mut p = resumed();
        p.on_suspend();
        assert_eq!(p, Phase::Unpaired { reason: Stop::SleptAgain });
        let mut p = resumed();
        p.on_tick(Now { wall_ms: 1_000_000 + 3_600_000, ..at(30_000) });
        assert_eq!(p, Phase::Unpaired { reason: Stop::ClockChanged });
        let mut p = resumed();
        p.on_tick(at(60_000));
        p.stop(Stop::Cancelled);
        p.on_probe_done(true); // the late result must not revive it
        assert_eq!(p, Phase::Unpaired { reason: Stop::Cancelled });
    }

    #[test]
    fn a_brief_wake_inside_one_sleep_moves_the_start() {
        let mut p = resumed();
        p.still_asleep();
        p.on_resume(1_500_000, 500_000);
        assert_eq!(p, Phase::Waiting { slot: 0, resume_wall: 1_500_000, resume_mono: 500_000 });
        p.on_tick(Now { wall_ms: 1_560_100, mono_ms: 560_100, unlocked: true, visible: true });
        p.still_asleep(); // a test was already running, so this pair is lost
        assert_eq!(p, Phase::Unpaired { reason: Stop::SleptAgain });
    }

    #[test]
    fn a_failed_probe_cannot_form_a_pair() {
        let mut p = resumed();
        p.on_tick(at(60_000));
        p.on_probe_done(false);
        assert_eq!(p, Phase::Unpaired { reason: Stop::ProbeNotUsable });
    }
}
