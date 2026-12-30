//! Turns report rows into sleep cases and compares one night with similar nights.

use crate::median;
use serde::{Deserialize, Serialize};
use sleep_import::{Interval, State};
use std::collections::BTreeMap;

pub const SESSION_DEFINITION: &str = "rest-run-1";
pub const SESSION_DEFINITION_TEXT: &str =
    "Screen-off, sleep and hibernate time, joined across gaps of up to 2 minutes and awake periods of up to 5 minutes. Runs under 10 minutes are ignored.";
const MAX_GAP_MS: i64 = 2 * 60_000;
const MAX_AWAKE_MS: i64 = 5 * 60_000;
const MIN_NIGHT_MS: i64 = 10 * 60_000;
const DAY_MS: i64 = 86_400_000;
pub const MATCH_WINDOW_DAYS: i64 = 30;
pub const MIN_MATCHES: usize = 5;
const DURATION_TOLERANCE: f64 = 0.25;
/// A standby drain above this is more likely a bad reading than a real night.
const MAX_PCT_PER_HOUR: f64 = 60.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerSource {
    Battery,
    Ac,
    Mixed,
    Unknown,
}
impl PowerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Battery => "battery",
            Self::Ac => "ac",
            Self::Mixed => "mixed",
            Self::Unknown => "unknown",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "battery" => Self::Battery,
            "ac" => Self::Ac,
            "mixed" => Self::Mixed,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Night {
    pub id: i64,
    pub device: String,
    pub start_utc: i64,
    /// End of the last resting interval: the resume boundary of the case.
    pub resume_utc: i64,
    pub offset_min: i32,
    pub power_source: PowerSource,
    /// `sleep`, `hibernate` or `sleep+hibernate`.
    pub power_mode: String,
    pub start_pct: Option<f64>,
    pub end_pct: Option<f64>,
    pub drop_mwh: Option<f64>,
    pub battery_changed: bool,
    pub os_build: Option<String>,
    pub session_definition: String,
    pub intervals: Vec<Interval>,
}

impl Night {
    pub fn duration_ms(&self) -> i64 {
        self.resume_utc - self.start_utc
    }
    pub fn hours(&self) -> f64 {
        self.duration_ms() as f64 / 3_600_000.0
    }
    pub fn drop_pct(&self) -> Option<f64> {
        Some(self.start_pct? - self.end_pct?)
    }
    pub fn pct_per_hour(&self) -> Option<f64> {
        self.drop_pct().map(|d| d / self.hours())
    }
}

/// Groups intervals into nights. `id` is 0 until the store assigns one.
pub fn build_nights(intervals: &[Interval], device: &str, os_build: Option<&str>) -> Vec<Night> {
    let mut nights = Vec::new();
    let mut run: Vec<Interval> = Vec::new();
    let mut close = |run: &mut Vec<Interval>, next: Option<&Interval>| {
        while run.last().is_some_and(|i| !i.state.is_rest()) {
            run.pop();
        }
        let rows = std::mem::take(run);
        nights.extend(finish(rows, next, device, os_build));
    };
    for (index, item) in intervals.iter().enumerate() {
        let gap_ok = run.last().is_none_or(|p| item.start_utc - p.end_utc <= MAX_GAP_MS);
        if !gap_ok {
            close(&mut run, None);
        }
        if item.state.is_rest() {
            run.push(item.clone());
        } else if !run.is_empty() {
            let short_awake = item.state == State::Awake && item.duration_ms() <= MAX_AWAKE_MS;
            let resumes = intervals.get(index + 1).is_some_and(|n| n.state.is_rest() && n.start_utc - item.end_utc <= MAX_GAP_MS);
            if short_awake && resumes {
                run.push(item.clone());
            } else {
                let after = (item.state == State::Awake).then_some(item);
                close(&mut run, after);
            }
        }
    }
    close(&mut run, None);
    nights
}

fn finish(rows: Vec<Interval>, next: Option<&Interval>, device: &str, os_build: Option<&str>) -> Option<Night> {
    let (first, last) = (rows.first()?, rows.last()?);
    let has = |s: State| rows.iter().any(|r| r.state == s);
    if last.end_utc - first.start_utc < MIN_NIGHT_MS || !(has(State::Sleep) || has(State::Hibernate)) {
        return None;
    }
    let ac: Vec<Option<bool>> = rows.iter().map(|r| r.on_ac).collect();
    let power_source = if ac.iter().any(Option::is_none) {
        PowerSource::Unknown
    } else if ac.iter().all(|a| *a == Some(false)) {
        PowerSource::Battery
    } else if ac.iter().all(|a| *a == Some(true)) {
        PowerSource::Ac
    } else {
        PowerSource::Mixed
    };
    let battery_changed = rows.iter().any(|r| r.battery_changed);
    let (start_pct, end_pct) = if battery_changed {
        (None, None)
    } else {
        // Some rows only state the entry level; the next row starts where this one ended.
        (first.start_pct, last.end_pct.or_else(|| next.filter(|n| !n.battery_changed).and_then(|n| n.start_pct)))
    };
    // Only a complete set of row energies adds up to a night. A partial sum would understate it.
    let drop_mwh = rows.iter().map(|r| r.drop_mwh).sum::<Option<f64>>().filter(|_| !battery_changed);
    Some(Night {
        id: 0,
        device: device.to_owned(),
        start_utc: first.start_utc,
        resume_utc: last.end_utc,
        offset_min: last.offset_min,
        power_source,
        power_mode: match (has(State::Sleep), has(State::Hibernate)) {
            (true, true) => "sleep+hibernate",
            (false, true) => "hibernate",
            _ => "sleep",
        }
        .into(),
        start_pct,
        end_pct,
        drop_mwh,
        battery_changed,
        os_build: os_build.map(str::to_owned),
        session_definition: SESSION_DEFINITION.into(),
        intervals: rows,
    })
}

/// Links a time to a night only when exactly one resume is close enough.
pub fn link_resume(nights: &[(i64, i64)], observed_utc: i64, tolerance_ms: i64) -> Option<i64> {
    let mut near = nights.iter().filter(|(_, r)| (r - observed_utc).abs() <= tolerance_ms);
    match (near.next(), near.next()) {
        (Some((id, _)), None) => Some(*id),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Exclusion {
    OtherDevice,
    OutsideWindow,
    NotBatteryOnly,
    OtherPowerMode,
    OtherSessionDefinition,
    MissingEndpoints,
    BatteryChanged,
    Implausible,
    DurationDiffers,
}

/// Why a night cannot be measured at all, regardless of what it is compared with.
pub fn unusable(n: &Night) -> Option<Exclusion> {
    if n.power_source != PowerSource::Battery {
        return Some(Exclusion::NotBatteryOnly);
    }
    if n.battery_changed {
        return Some(Exclusion::BatteryChanged);
    }
    let Some(rate) = n.pct_per_hour() else { return Some(Exclusion::MissingEndpoints) };
    // On battery the level cannot rise; allow half a point for rounding.
    (n.drop_pct()? < -0.5 || rate > MAX_PCT_PER_HOUR).then_some(Exclusion::Implausible)
}

pub fn exclusion(target: &Night, other: &Night) -> Option<Exclusion> {
    if other.device != target.device {
        return Some(Exclusion::OtherDevice);
    }
    let age = target.resume_utc - other.resume_utc;
    if age <= 0 || age > MATCH_WINDOW_DAYS * DAY_MS {
        return Some(Exclusion::OutsideWindow);
    }
    if other.session_definition != target.session_definition {
        return Some(Exclusion::OtherSessionDefinition);
    }
    if let Some(reason) = unusable(other) {
        return Some(reason);
    }
    if other.power_mode != target.power_mode {
        return Some(Exclusion::OtherPowerMode);
    }
    let ratio = other.duration_ms() as f64 / target.duration_ms() as f64;
    ((ratio - 1.0).abs() > DURATION_TOLERANCE).then_some(Exclusion::DurationDiffers)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Match {
    pub id: i64,
    pub resume_utc: i64,
    pub offset_min: i32,
    pub hours: f64,
    pub pct_per_hour: f64,
    pub os_differs: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NightVerdict {
    /// Outside the range of every matching night. This is a description, not a cause.
    AboveRange,
    BelowRange,
    WithinRange,
    /// Fewer than five matches.
    TooFewMatches,
    /// The battery level did not move at the report's resolution. That is not proof of zero drain.
    BelowResolution,
    /// This night itself cannot be measured.
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct NightComparison {
    pub verdict: NightVerdict,
    pub unavailable_reason: Option<Exclusion>,
    pub pct_per_hour: Option<f64>,
    pub mwh_per_hour: Option<f64>,
    pub median_pct_per_hour: Option<f64>,
    pub min_pct_per_hour: Option<f64>,
    pub max_pct_per_hour: Option<f64>,
    pub matches: Vec<Match>,
    pub excluded: BTreeMap<Exclusion, usize>,
    pub needed: usize,
}

pub fn compare_night(target: &Night, others: &[Night]) -> NightComparison {
    let own_problem = unusable(target);
    let rate = target.pct_per_hour().filter(|_| own_problem.is_none());
    let mut matches = Vec::new();
    let mut excluded = BTreeMap::new();
    for other in others.iter().filter(|o| o.id != target.id) {
        match exclusion(target, other) {
            Some(reason) => *excluded.entry(reason).or_insert(0) += 1,
            None => matches.push(Match {
                id: other.id,
                resume_utc: other.resume_utc,
                offset_min: other.offset_min,
                hours: other.hours(),
                pct_per_hour: other.pct_per_hour().unwrap_or_default(),
                os_differs: other.os_build != target.os_build,
            }),
        }
    }
    matches.sort_by_key(|m| std::cmp::Reverse(m.resume_utc));
    let rates: Vec<f64> = matches.iter().map(|m| m.pct_per_hour).collect();
    let enough = rates.len() >= MIN_MATCHES;
    let min = rates.iter().copied().reduce(f64::min).filter(|_| enough);
    let max = rates.iter().copied().reduce(f64::max).filter(|_| enough);
    let verdict = match (rate, min, max) {
        (None, ..) => NightVerdict::Unavailable,
        (Some(_), ..) if target.drop_pct().is_some_and(|d| d.abs() < 1e-9) => NightVerdict::BelowResolution,
        (Some(r), Some(lo), Some(hi)) => {
            if r > hi {
                NightVerdict::AboveRange
            } else if r < lo {
                NightVerdict::BelowRange
            } else {
                NightVerdict::WithinRange
            }
        }
        _ => NightVerdict::TooFewMatches,
    };
    NightComparison {
        verdict,
        unavailable_reason: own_problem,
        pct_per_hour: rate,
        mwh_per_hour: target.drop_mwh.filter(|_| rate.is_some()).map(|m| m / target.hours()),
        median_pct_per_hour: median(&rates).filter(|_| enough),
        min_pct_per_hour: min,
        max_pct_per_hour: max,
        matches,
        excluded,
        needed: MIN_MATCHES,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const H: i64 = 3_600_000;

    fn row(start_h: f64, hours: f64, state: State, from: f64, to: f64) -> Interval {
        let start = (start_h * H as f64) as i64;
        Interval {
            start_utc: start,
            end_utc: start + (hours * H as f64) as i64,
            offset_min: 0,
            state,
            source: "OsStateInstance".into(),
            on_ac: Some(false),
            start_pct: Some(from),
            end_pct: Some(to),
            drop_mwh: Some((from - to) * 600.0),
            battery_changed: false,
            sw_low_power_pct: None,
            hw_low_power_pct: None,
            entry_reason: None,
            exit_reason: None,
            activities: vec![],
        }
    }
    fn night(id: i64, day: i64, hours: f64, drop: f64) -> Night {
        let mut n = build_nights(&[row(day as f64 * 24.0, hours, State::Sleep, 80.0, 80.0 - drop)], "A", Some("1")).remove(0);
        n.id = id;
        n
    }
    fn history(count: i64) -> Vec<Night> {
        (0..count).map(|i| night(i + 1, i, 8.0, 3.0 + i as f64 * 0.5)).collect()
    }

    #[test]
    fn joins_screen_off_sleep_and_short_wakes_but_not_long_ones() {
        let rows = [
            row(0.0, 0.5, State::ScreenOff, 84.0, 84.0),
            row(0.5, 3.5, State::Sleep, 84.0, 82.0),
            row(4.0, 0.05, State::Awake, 82.0, 82.0),
            row(4.05, 3.95, State::Sleep, 82.0, 72.0),
            row(8.0, 2.0, State::Awake, 72.0, 60.0),
            row(10.0, 1.0, State::Sleep, 60.0, 59.0),
        ];
        let nights = build_nights(&rows, "A", None);
        assert_eq!(nights.len(), 2);
        assert_eq!(nights[0].intervals.len(), 4);
        assert_eq!((nights[0].start_pct, nights[0].end_pct), (Some(84.0), Some(72.0)));
        assert_eq!(nights[0].resume_utc, 8 * H);
        assert!((nights[0].pct_per_hour().unwrap() - 1.5).abs() < 1e-9);
        assert!((nights[0].drop_mwh.unwrap() - 7200.0).abs() < 1e-6);
    }

    #[test]
    fn partial_energy_is_not_summed_and_screen_off_alone_is_not_a_night() {
        let mut second = row(4.0, 4.0, State::Sleep, 82.0, 72.0);
        second.drop_mwh = None;
        let n = build_nights(&[row(0.0, 4.0, State::Sleep, 84.0, 82.0), second], "A", None);
        assert_eq!(n[0].drop_mwh, None);
        assert!(build_nights(&[row(0.0, 4.0, State::ScreenOff, 84.0, 82.0)], "A", None).is_empty());
        assert!(build_nights(&[row(0.0, 0.1, State::Sleep, 84.0, 82.0)], "A", None).is_empty());
    }

    #[test]
    fn missing_exit_level_uses_the_next_row_only_when_contiguous() {
        let mut a = row(0.0, 8.0, State::Sleep, 84.0, 0.0);
        a.end_pct = None;
        let near = build_nights(&[a.clone(), row(8.0, 1.0, State::Awake, 72.0, 70.0)], "A", None);
        assert_eq!(near[0].end_pct, Some(72.0));
        let far = build_nights(&[a, row(9.0, 1.0, State::Awake, 72.0, 70.0)], "A", None);
        assert_eq!(far[0].end_pct, None);
    }

    #[test]
    fn median_needs_five_matches() {
        let target = night(99, 10, 8.0, 12.0);
        let four = compare_night(&target, &history(4));
        assert_eq!((four.verdict, four.median_pct_per_hour, four.matches.len()), (NightVerdict::TooFewMatches, None, 4));
        let five = compare_night(&target, &history(5));
        assert_eq!(five.verdict, NightVerdict::AboveRange);
        assert_eq!(five.median_pct_per_hour, Some(0.5));
        assert_eq!(five.pct_per_hour, Some(1.5));
    }

    #[test]
    fn unsuitable_nights_are_excluded_with_a_reason() {
        let target = night(99, 40, 8.0, 12.0);
        let mut charging = night(1, 39, 8.0, 4.0);
        charging.power_source = PowerSource::Mixed;
        let mut other_pc = night(2, 39, 8.0, 4.0);
        other_pc.device = "B".into();
        let mut blank = night(3, 39, 8.0, 4.0);
        blank.end_pct = None;
        let mut rising = night(4, 39, 8.0, -5.0);
        rising.power_source = PowerSource::Battery;
        let mut hib = night(5, 39, 8.0, 4.0);
        hib.power_mode = "hibernate".into();
        let all = [charging, other_pc, blank, rising, hib, night(6, 39, 5.9, 4.0), night(7, 39, 6.0, 4.0), night(8, 1, 8.0, 4.0), night(9, 41, 8.0, 4.0)];
        let c = compare_night(&target, &all);
        assert_eq!(c.matches.iter().map(|m| m.id).collect::<Vec<_>>(), [7]);
        for (reason, count) in [
            (Exclusion::NotBatteryOnly, 1),
            (Exclusion::OtherDevice, 1),
            (Exclusion::MissingEndpoints, 1),
            (Exclusion::Implausible, 1),
            (Exclusion::OtherPowerMode, 1),
            (Exclusion::DurationDiffers, 1),
            (Exclusion::OutsideWindow, 2),
        ] {
            assert_eq!(c.excluded.get(&reason), Some(&count), "{reason:?}");
        }
    }

    #[test]
    fn unchanged_level_is_below_resolution_and_os_changes_are_flagged() {
        let mut h = history(5);
        h[0].os_build = Some("2".into());
        let c = compare_night(&night(99, 10, 8.0, 0.0), &h);
        assert_eq!(c.verdict, NightVerdict::BelowResolution);
        assert_eq!(c.matches.iter().filter(|m| m.os_differs).count(), 1);
    }

    #[test]
    fn links_only_an_unambiguous_resume() {
        assert_eq!(link_resume(&[(1, 0), (2, 10 * H)], 60_000, 300_000), Some(1));
        assert_eq!(link_resume(&[(1, 0), (2, 120_000)], 60_000, 300_000), None);
        assert_eq!(link_resume(&[(1, 0)], H, 300_000), None);
    }
}
