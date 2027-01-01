//! Turns report rows into sleep cases and compares one night with similar nights.

use crate::median;
use serde::{Deserialize, Serialize};
use sleep_import::{Interval, State};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const SESSION_DEFINITION: &str = "rest-run-1";
pub const SESSION_DEFINITION_TEXT: &str =
    "Screen-off, sleep and hibernate time, joined across gaps of up to 2 minutes and awake periods of up to 5 minutes. Runs under 10 minutes are ignored.";
const MAX_GAP_MS: i64 = 2 * 60_000;
const MAX_AWAKE_MS: i64 = 5 * 60_000;
const MIN_NIGHT_MS: i64 = 10 * 60_000;
const DAY_MS: i64 = 86_400_000;
/// Sleeps shorter than this are short sleeps and do not displace a recent main sleep by default.
pub const MAIN_SLEEP_MIN_MS: i64 = 3 * 3_600_000;
/// How far back from a short newest sleep a main sleep on the same device can still be preferred.
pub const MAIN_SLEEP_LOOKBACK_MS: i64 = DAY_MS;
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

/// True when a sleep is shorter than the main-sleep threshold (3 hours).
pub fn is_short_sleep(n: &Night) -> bool {
    n.duration_ms() < MAIN_SLEEP_MIN_MS
}

/// Picks the sleep to show by default: the newest sleep, unless it is shorter than
/// `MAIN_SLEEP_MIN_MS` and a sleep of at least `MAIN_SLEEP_MIN_MS` on the same device ended
/// within the previous `MAIN_SLEEP_LOOKBACK_MS`.
pub fn main_sleep(nights: &[Night]) -> Option<&Night> {
    let newest = nights.iter().max_by_key(|n| (n.resume_utc, n.id))?;
    if !is_short_sleep(newest) {
        return Some(newest);
    }
    nights
        .iter()
        .filter(|n| {
            n.device == newest.device
                && !is_short_sleep(n)
                && n.resume_utc <= newest.resume_utc
                && newest.resume_utc - n.resume_utc <= MAIN_SLEEP_LOOKBACK_MS
        })
        .max_by_key(|n| (n.resume_utc, n.id))
        .or(Some(newest))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActivityHistory {
    pub listed: usize,
    pub similar: usize,
    pub shares_known: usize,
    pub median_pct: Option<f64>,
}

/// Case-insensitive key matching an activity by both name and type.
pub fn activity_key(name: &str, kind: &str) -> (String, String) {
    (name.to_lowercase(), kind.to_lowercase())
}

/// Counts how many nights in `comparison.matches` listed each activity on `target`, and the median
/// whole-night share across those nights where it can be worked out.
///
/// Combining shares within one night: for each matched night, an item's whole-night share is the
/// duration-weighted sum of its reported interval shares divided by the night's total covered
/// interval duration (`sum(min(interval_pct, 100) * interval_ms) / sum(all_interval_ms)`). Intervals
/// where the item is not listed contribute 0 to the numerator while their duration stays in the
/// denominator, keeping the whole-night figure independent of how Windows splits a night into
/// intervals. If any listed occurrence of the item on a night lacks `active_percent`, or the night
/// has no positive interval duration, the night is still counted once in `listed` but omitted from
/// the median share so missing data is never turned into 0.
pub fn activity_history(target: &Night, comparison: &NightComparison, nights: &[Night]) -> HashMap<(String, String), ActivityHistory> {
    let similar = comparison.matches.len();
    let target_keys: HashSet<(String, String)> = target
        .intervals
        .iter()
        .flat_map(|i| i.activities.iter().map(|a| activity_key(&a.name, &a.kind)))
        .collect();
    if target_keys.is_empty() || similar == 0 {
        return target_keys
            .into_iter()
            .map(|k| (k, ActivityHistory { listed: 0, similar, shares_known: 0, median_pct: None }))
            .collect();
    }

    let match_ids: HashSet<i64> = comparison.matches.iter().map(|m| m.id).collect();
    let mut acc: HashMap<(String, String), (usize, Vec<f64>)> = HashMap::with_capacity(target_keys.len());

    for other in nights.iter().filter(|n| match_ids.contains(&n.id)) {
        let total_ms: i64 = other.intervals.iter().map(|i| i.duration_ms().max(0)).sum();
        let mut night_totals: HashMap<(String, String), Option<f64>> = HashMap::new();
        for interval in &other.intervals {
            let dur = interval.duration_ms().max(0) as f64;
            let mut interval_totals: HashMap<(String, String), Option<f64>> = HashMap::new();
            for a in &interval.activities {
                let key = activity_key(&a.name, &a.kind);
                if !target_keys.contains(&key) {
                    continue;
                }
                interval_totals
                    .entry(key)
                    .and_modify(|sum| *sum = sum.zip(a.active_percent).map(|(s, p)| s + p))
                    .or_insert(a.active_percent);
            }
            for (key, pct) in interval_totals {
                let weighted = pct.map(|p| p.min(100.0) * dur);
                night_totals
                    .entry(key)
                    .and_modify(|w| *w = w.zip(weighted).map(|(a, b)| a + b))
                    .or_insert(weighted);
            }
        }
        for (key, weighted) in night_totals {
            let entry = acc.entry(key).or_default();
            entry.0 += 1;
            if total_ms > 0 {
                if let Some(w) = weighted {
                    entry.1.push(w / total_ms as f64);
                }
            }
        }
    }

    target_keys
        .into_iter()
        .map(|key| {
            let (listed, shares) = acc.remove(&key).unwrap_or_default();
            let shares_known = shares.len();
            let median_pct = median(&shares);
            (key, ActivityHistory { listed, similar, shares_known, median_pct })
        })
        .collect()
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

    fn sleep_at(id: i64, device: &str, start_ms: i64, dur_ms: i64) -> Night {
        let interval = Interval {
            start_utc: start_ms,
            end_utc: start_ms + dur_ms,
            offset_min: 0,
            state: State::Sleep,
            source: "OsStateInstance".into(),
            on_ac: Some(false),
            start_pct: Some(80.0),
            end_pct: Some(76.0),
            drop_mwh: Some(2400.0),
            battery_changed: false,
            sw_low_power_pct: None,
            hw_low_power_pct: None,
            entry_reason: None,
            exit_reason: None,
            activities: vec![],
        };
        let mut n = build_nights(&[interval], device, Some("1")).remove(0);
        n.id = id;
        n
    }

    #[test]
    fn main_sleep_prefers_recent_main_sleep_over_short_nap_with_exact_boundaries() {
        assert_eq!(main_sleep(&[]), None);

        // Only short sleeps: keep the newest short sleep.
        let s1 = sleep_at(1, "A", 0, 20 * 60_000);
        let s2 = sleep_at(2, "A", 2 * H, 30 * 60_000);
        assert_eq!(main_sleep(&[s1.clone(), s2.clone()]).map(|n| n.id), Some(2));
        assert_eq!(main_sleep(&[s2, s1]).map(|n| n.id), Some(2));

        // Exactly 3 h counts as a main sleep (both as newest and as fallback).
        let main_8h = sleep_at(10, "A", 0, 8 * H); // ends at 8h
        let exact_3h = sleep_at(11, "A", 12 * H, MAIN_SLEEP_MIN_MS); // ends at 15h
        assert_eq!(main_sleep(&[main_8h.clone(), exact_3h.clone()]).map(|n| n.id), Some(11));

        // Exactly 24 h lookback from newest nap end to 3 h sleep end counts.
        let nap_at_24h = sleep_at(12, "A", 15 * H + MAIN_SLEEP_LOOKBACK_MS - 20 * 60_000, 20 * 60_000);
        assert_eq!(nap_at_24h.resume_utc - exact_3h.resume_utc, MAIN_SLEEP_LOOKBACK_MS);
        assert_eq!(main_sleep(&[main_8h.clone(), exact_3h.clone(), nap_at_24h]).map(|n| n.id), Some(11));

        // 1 ms beyond 24 h does not qualify: keep the newest short sleep.
        let nap_past_24h = sleep_at(13, "A", 15 * H + MAIN_SLEEP_LOOKBACK_MS - 20 * 60_000 + 1, 20 * 60_000);
        assert_eq!(main_sleep(&[main_8h.clone(), exact_3h.clone(), nap_past_24h]).map(|n| n.id), Some(13));

        // Other device does not qualify.
        let nap_other_pc = sleep_at(14, "B", 16 * H, 20 * 60_000);
        assert_eq!(main_sleep(&[main_8h.clone(), exact_3h.clone(), nap_other_pc]).map(|n| n.id), Some(14));

        // Multiple naps after a main sleep still prefer the main sleep.
        let nap1 = sleep_at(15, "A", 16 * H, 15 * 60_000);
        let nap2 = sleep_at(16, "A", 19 * H, 25 * 60_000);
        assert_eq!(main_sleep(&[nap2, main_8h, exact_3h, nap1]).map(|n| n.id), Some(11));
    }

    fn act(name: &str, kind: &str, pct: Option<f64>) -> sleep_import::Activity {
        sleep_import::Activity { name: name.into(), kind: kind.into(), active_percent: pct, active_ms: None }
    }

    #[test]
    fn activity_history_weights_intervals_matches_case_and_type_and_respects_missing_shares() {
        let mut target = night(99, 10, 8.0, 12.0);
        target.intervals[0].activities = vec![
            act("WiFi", "Device", Some(20.0)),
            act("WiFi", "Activator", Some(5.0)),
            act("Unseen", "Device", Some(8.0)),
        ];

        // Zero matches.
        let empty = compare_night(&target, &[]);
        let h0 = activity_history(&target, &empty, &[]);
        assert_eq!(h0[&activity_key("WiFi", "Device")], ActivityHistory { listed: 0, similar: 0, shares_known: 0, median_pct: None });

        // Night 1: two unequal intervals (1 h at 20%, 7 h at 4%) -> weighted (20*1 + 4*7)/8 = 6% (not average 12% or sum 24%).
        // Also has ("wifi", "device") in different case and ("WiFi", "Activator") missing share.
        let mut i1a = row(24.0, 1.0, State::Sleep, 80.0, 79.0);
        i1a.activities = vec![act("wifi", "DEVICE", Some(20.0))];
        let mut i1b = row(25.0, 7.0, State::Sleep, 79.0, 76.0);
        i1b.activities = vec![act("WIFI", "device", Some(4.0)), act("WiFi", "Activator", None)];
        let mut n1 = build_nights(&[i1a, i1b], "A", Some("1")).remove(0);
        n1.id = 1;

        // Night 2: two 4 h intervals, WiFi listed only in second at 10% -> whole-night share = (10*4)/8 = 5.0%.
        let i2a = row(48.0, 4.0, State::Sleep, 80.0, 78.0);
        let mut i2b = row(52.0, 4.0, State::Sleep, 78.0, 76.0);
        i2b.activities = vec![act("WiFi", "Device", Some(10.0))];
        let mut n2 = build_nights(&[i2a, i2b], "A", Some("1")).remove(0);
        n2.id = 2;

        // Night 3: WiFi listed in two intervals, second has missing share -> counted as listed, omitted from median.
        let mut i3a = row(72.0, 4.0, State::Sleep, 80.0, 78.0);
        i3a.activities = vec![act("WiFi", "Device", Some(12.0))];
        let mut i3b = row(76.0, 4.0, State::Sleep, 78.0, 76.0);
        i3b.activities = vec![act("WiFi", "Device", None)];
        let mut n3 = build_nights(&[i3a, i3b], "A", Some("1")).remove(0);
        n3.id = 3;

        // Night 4: stored with older session_definition -> excluded from matches and ignored here.
        let mut n4 = night(4, 5, 8.0, 4.0);
        n4.session_definition = "old-def".into();
        n4.intervals[0].activities = vec![act("Unseen", "Device", Some(50.0))];

        let all = [n1, n2, n3, n4];
        let cmp = compare_night(&target, &all);
        assert_eq!(cmp.matches.len(), 3);
        let hist = activity_history(&target, &cmp, &all);

        let wifi_dev = &hist[&activity_key("WiFi", "Device")];
        assert_eq!((wifi_dev.listed, wifi_dev.similar, wifi_dev.shares_known), (3, 3, 2));
        // Median of [6.0, 5.0] = 5.5.
        assert!((wifi_dev.median_pct.unwrap() - 5.5).abs() < 1e-9, "{wifi_dev:?}");

        // Same name, different type: counted only on n1, with missing share -> no median.
        assert_eq!(hist[&activity_key("WiFi", "Activator")], ActivityHistory { listed: 1, similar: 3, shares_known: 0, median_pct: None });

        // Unseen on all matching nights (n4 was excluded for older session_definition).
        assert_eq!(hist[&activity_key("Unseen", "Device")], ActivityHistory { listed: 0, similar: 3, shares_known: 0, median_pct: None });
    }
}
