//! The morning report: two independent findings about one resume.

use crate::{clock, conditions, date, describe, hints, hours_text, millis, num, observation, outcome_text, place, total_us, Evidence};
use case_engine::nights::{activity_history, activity_key, compare_night, main_sleep, ActivityHistory, Exclusion, Night, NightComparison, NightVerdict, PowerSource};
use case_engine::pairs::differences;
use serde::Serialize;
use sleep_import::State;
use store::{Probe, Result, Store};

const LINK_TOLERANCE_MS: i64 = 5 * 60_000;
/// A menu test this long after waking still belongs to the morning; its real elapsed time is always shown.
const MORNING_MS: i64 = 12 * 3_600_000;

#[derive(Debug, Clone, Serialize)]
pub struct ProbeView {
    #[serde(flatten)]
    pub probe: Probe,
    pub total_us: Option<f64>,
    pub time: String,
    pub outcome: String,
    /// `None` when the resume time is not known.
    pub since_resume_ms: Option<i64>,
    /// True when Daybreak saw the resume itself; false when the time comes from the imported report.
    pub resume_verified: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Bar {
    pub label: String,
    pub text: String,
    pub value: f64,
    pub comparison: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub evidence: Evidence,
    pub value: String,
    pub text: String,
    pub bars: Vec<Bar>,
    pub next_step: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityView {
    #[serde(flatten)]
    pub activity: sleep_import::Activity,
    /// How often this item appeared on the matching nights, and its whole-night median share.
    pub similar_text: String,
    /// What a person could look at next. Advice, not a finding.
    pub check: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct IntervalView {
    pub from: String,
    pub to: String,
    pub hours: f64,
    pub length: String,
    pub state: State,
    pub on_ac: Option<bool>,
    pub start_pct: Option<f64>,
    pub end_pct: Option<f64>,
    pub drop_pct: Option<f64>,
    pub drop_mwh: Option<f64>,
    /// Share of the time in the deepest idle state, as software and as the hardware saw it. Windows reports both.
    pub sw_low_power_pct: Option<f64>,
    pub hw_low_power_pct: Option<f64>,
    pub source: String,
    pub entry_reason: Option<String>,
    pub exit_reason: Option<String>,
    pub activities: Vec<ActivityView>,
    /// Minutes not covered by the report before this row.
    pub gap_before_min: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Morning {
    pub case_id: i64,
    pub date: String,
    pub window: String,
    pub power: &'static str,
    pub power_mode: String,
    pub length: String,
    pub headline: String,
    pub summary: String,
    pub sleep: Finding,
    pub menu: Finding,
    pub comparison: NightComparison,
    pub excluded_nights: Vec<(String, String)>,
    pub excluded_text: Vec<String>,
    pub matches: Vec<MatchView>,
    pub start_pct: Option<f64>,
    pub end_pct: Option<f64>,
    pub drop_mwh: Option<f64>,
    pub biggest_drop: Option<String>,
    pub intervals: Vec<IntervalView>,
    pub probes: Vec<ProbeView>,
    pub os_build: Option<String>,
    pub newer_short_sleep: Option<String>,
    pub newer: Option<i64>,
    pub older: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MatchView {
    pub id: i64,
    pub date: String,
    pub hours: f64,
    pub pct_per_hour: f64,
    pub os_differs: bool,
}

pub fn power_text(p: PowerSource) -> &'static str {
    match p {
        PowerSource::Battery => "On battery",
        PowerSource::Ac => "Plugged in",
        PowerSource::Mixed => "Battery and charger",
        PowerSource::Unknown => "Power source not stated",
    }
}

fn exclusion_text(e: Exclusion) -> &'static str {
    match e {
        Exclusion::OtherDevice => "from another PC",
        Exclusion::OutsideWindow => "outside the previous 30 days",
        Exclusion::NotBatteryOnly => "not on battery the whole time",
        Exclusion::OtherPowerMode => "different sleep mode",
        Exclusion::OtherSessionDefinition => "stored with older rules",
        Exclusion::MissingEndpoints => "missing a battery level",
        Exclusion::BatteryChanged => "battery added or removed",
        Exclusion::Implausible => "implausible battery reading",
        Exclusion::DurationDiffers => "length differs by more than 25%",
    }
}

/// Probes that belong to a night: taken after its resume and before the next night begins.
pub fn probes_for<'a>(night: &Night, nights: &[Night], probes: &'a [Probe]) -> Vec<&'a Probe> {
    let next = nights.iter().filter(|n| n.device == night.device && n.start_utc >= night.resume_utc).map(|n| n.start_utc).min().unwrap_or(i64::MAX);
    let resumes: Vec<(i64, i64)> = nights.iter().map(|n| (n.id, n.resume_utc)).collect();
    let mut found: Vec<&Probe> = probes
        .iter()
        .filter(|p| match p.resume_utc {
            Some(r) => case_engine::nights::link_resume(&resumes, r, LINK_TOLERANCE_MS) == Some(night.id),
            // Without a verified resume, only an unambiguous night on record may claim the test.
            None => {
                let after = p.started_utc - night.resume_utc;
                let covering = nights.iter().filter(|n| (0..=MORNING_MS).contains(&(p.started_utc - n.resume_utc)) && n.device != night.device).count();
                (0..=MORNING_MS).contains(&after) && p.started_utc < next && covering == 0
            }
        })
        .collect();
    found.sort_by_key(|p| (p.started_utc, p.id));
    found
}

pub fn probe_view(p: &Probe, night: Option<&Night>) -> ProbeView {
    let resume = p.resume_utc.or(night.map(|n| n.resume_utc));
    ProbeView {
        total_us: total_us(p),
        time: clock(p.started_utc, p.offset_min),
        outcome: outcome_text(p),
        since_resume_ms: resume.map(|r| p.started_utc - r),
        resume_verified: p.resume_utc.is_some(),
        probe: p.clone(),
    }
}

fn sleep_finding(n: &Night, c: &NightComparison) -> Finding {
    let missing = |value: &str, text: &str, next: &str| Finding { evidence: Evidence::Unavailable, value: value.into(), text: text.into(), bars: vec![], next_step: next.into() };
    if c.verdict == NightVerdict::Unavailable {
        return match c.unavailable_reason {
            Some(Exclusion::NotBatteryOnly) => match n.power_source {
                PowerSource::Unknown => missing("No drain figure", "The report does not say whether this PC was plugged in.", "Import a newer report after a night on battery."),
                _ => missing("Charging", "The PC was plugged in for some or all of this time, so there is no battery drain to compare.", "Leave the PC unplugged for one night, then import a new report."),
            },
            Some(Exclusion::BatteryChanged) => missing("No drain figure", "A battery was added or removed during this time.", "Compare a night with the same battery fitted throughout."),
            Some(Exclusion::Implausible) => missing("Reading rejected", "The battery levels in the report are not plausible for a night on battery.", "Check another night before drawing a conclusion."),
            _ => missing("No drain figure", "The report has no battery level at the start or end of this time.", "Import a report from a PC whose battery reports its level."),
        };
    }
    let (from, to) = (n.start_pct.unwrap_or_default(), n.end_pct.unwrap_or_default());
    let rate = c.pct_per_hour.unwrap_or_default();
    let mut bars = vec![Bar { label: "This night".into(), text: format!("{} pts/h", num(rate)), value: rate, comparison: false }];
    if let Some(m) = c.median_pct_per_hour {
        bars.push(Bar { label: format!("{} similar nights · median", c.matches.len()), text: format!("{} pts/h", num(m)), value: m, comparison: true });
    }
    let endpoints = format!("Battery went from {}% to {}% in {}.", num(from), num(to), hours_text(n.duration_ms()));
    let range = c.min_pct_per_hour.zip(c.max_pct_per_hour).map(|(a, b)| format!("{} to {} pts/h", num(a), num(b))).unwrap_or_default();
    let (text, next) = match c.verdict {
        _ if to > from => (format!("{endpoints} Windows reported a small rise, so there is no drain to look into."), "Nothing to test here. Batteries sometimes correct their own reading."),
        NightVerdict::AboveRange => (format!("{endpoints} That is faster than every similar night ({range})."), "Check another unplugged night with the same power settings."),
        NightVerdict::BelowRange => (format!("{endpoints} That is slower than every similar night ({range})."), "Nothing to test unless you changed something and want to confirm it."),
        NightVerdict::WithinRange => (format!("{endpoints} That is within the range of similar nights ({range})."), "Nothing to test here. Import again if a later morning surprises you."),
        NightVerdict::BelowResolution => ("The reported battery level did not change. The report cannot show a smaller drop, so this is not proof of zero drain.".into(), "Compare a longer night on battery."),
        _ => (
            format!("{endpoints} {} of {} similar nights found, so there is no comparison yet.", c.matches.len(), c.needed),
            "Import more reports. Similar means the same PC, on battery, within 25% of this length, in the previous 30 days.",
        ),
    };
    let evidence = if c.verdict == NightVerdict::TooFewMatches { Evidence::NeedsAnotherTest } else { Evidence::Reported };
    let value = if c.verdict == NightVerdict::BelowResolution { "No visible change".into() } else { format!("{}{} pts", if to > from { "+" } else { "−" }, num((from - to).abs())) };
    Finding { evidence, value, text, bars, next_step: next.into() }
}

fn menu_finding(probes: &[ProbeView]) -> Finding {
    let Some(first) = probes.iter().find(|p| observation(&p.probe).is_some()).or(probes.first()) else {
        return Finding {
            evidence: Evidence::Unavailable,
            value: "Not tested".into(),
            text: "There is no menu test from this morning. A past right-click cannot be reconstructed.".into(),
            bars: vec![],
            next_step: "Test a handler now, or set up a test for the next wake.".into(),
        };
    };
    let name = &first.probe.handler_name;
    let Some(seen) = observation(&first.probe) else {
        return Finding { evidence: Evidence::Unavailable, value: "No timing".into(), text: format!("{name}: {}", first.outcome), bars: vec![], next_step: "Run the test again, or choose another handler.".into() };
    };
    // Compare only with a later run under the same conditions.
    let later = probes.iter().rev().find(|p| p.probe.id != first.probe.id && p.probe.started_utc > first.probe.started_utc && observation(&p.probe).is_some() && differences(&conditions(&first.probe), &conditions(&p.probe)).is_empty());
    let bar = |p: &ProbeView, comparison| {
        let o = observation(&p.probe).expect("checked above");
        let value = match o {
            case_engine::pairs::Observation::Value(v) | case_engine::pairs::Observation::AtLeast(v) => v,
        };
        Bar { label: format!("{} · fresh worker", p.time), text: describe(o), value, comparison }
    };
    let mut bars = vec![bar(first, false)];
    let target = place(&first.probe.fixture).map_or_else(|| first.probe.fixture.trim_start_matches('.').to_uppercase(), str::to_lowercase);
    let mut text = format!("{name} · classic {target} menu test.");
    if let Some(l) = later {
        bars.push(bar(l, true));
    } else {
        text += " No later run under the same conditions yet.";
    }
    let slowest = [("creating the handler", first.probe.activation_us), ("initialization", first.probe.initialization_us), ("building the menu", first.probe.construction_us)]
        .into_iter()
        .filter_map(|(n, v)| Some((n, v?)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    if let (Some((phase, us)), true) = (slowest, first.total_us.is_some()) {
        text += &format!(" The longest part was {phase}, {}.", millis(us));
    } else {
        text += &format!(" {}", first.outcome);
    }
    Finding {
        evidence: Evidence::Measured,
        value: describe(seen),
        text,
        bars,
        next_step: "One morning is an observation. Three matching pairs are needed to say whether it repeats.".into(),
    }
}

fn headline(sleep: &NightComparison, menu: &Finding, probes: &[ProbeView]) -> (String, String) {
    let drain = match sleep.verdict {
        _ if sleep.pct_per_hour.is_some_and(|r| r < 0.0) => "The reported battery level rose slightly.".into(),
        NightVerdict::AboveRange => {
            let ratio = sleep.pct_per_hour.zip(sleep.median_pct_per_hour).filter(|(_, m)| *m > 0.0).map(|(r, m)| r / m);
            match ratio {
                Some(x) if x >= 1.5 => format!("Battery drained {} times as fast as the median of similar nights.", num(x)),
                _ => "Battery drained faster than on similar nights.".into(),
            }
        }
        NightVerdict::BelowRange => "Battery drained more slowly than on similar nights.".into(),
        NightVerdict::WithinRange => "Battery drain was in the usual range.".into(),
        NightVerdict::BelowResolution => "The reported battery level did not change.".into(),
        NightVerdict::TooFewMatches => "There are not enough similar nights to compare battery drain.".into(),
        NightVerdict::Unavailable => "Battery drain could not be compared.".into(),
    };
    let difference = match menu.bars.as_slice() {
        [a, b] => Some(a.value - b.value),
        _ => None,
    };
    let slower = difference.is_some_and(|d| d >= case_engine::pairs::MIN_DIFFERENCE_US);
    let menu_text = match (probes.is_empty(), menu.evidence, difference) {
        (true, ..) => "No menu test was run this morning.",
        (_, Evidence::Unavailable, _) => "The menu test produced no timing.",
        _ if slower => "One menu handler took longer in the earlier test than in the later one.",
        (_, _, Some(_)) => "The menu test did not get faster later on.",
        _ => "One menu test was recorded.",
    };
    let title = match (sleep.verdict == NightVerdict::AboveRange, slower) {
        (true, true) => "Two things stood out this morning.",
        (true, false) => "Battery drain stood out this morning.",
        (false, true) => "One menu test stood out this morning.",
        _ if matches!(sleep.verdict, NightVerdict::Unavailable | NightVerdict::TooFewMatches) && probes.is_empty() => "Not enough to compare yet.",
        _ => "Nothing stood out in what was measured.",
    };
    (title.into(), format!("{drain} {menu_text}"))
}

fn similar_text(h: Option<&ActivityHistory>, similar: usize) -> String {
    if similar == 0 {
        return "No similar nights".into();
    }
    let Some(h) = h else {
        return format!("Listed on 0 of {similar}");
    };
    match h.median_pct {
        Some(m) if h.shares_known == h.listed => format!("Listed on {} of {}, whole-night median {}%", h.listed, h.similar, num(m)),
        Some(m) => format!("Listed on {} of {}, whole-night median {}% (from {})", h.listed, h.similar, num(m), h.shares_known),
        None => format!("Listed on {} of {}", h.listed, h.similar),
    }
}

fn newer_short_sleep_note(night: &Night, nights: &[Night]) -> Option<String> {
    let chosen = if nights.iter().all(|n| n.device == night.device) {
        main_sleep(nights).map(|n| n.id)
    } else {
        let same: Vec<Night> = nights.iter().filter(|n| n.device == night.device).cloned().collect();
        main_sleep(&same).map(|n| n.id)
    };
    if chosen != Some(night.id) {
        return None;
    }
    let later: Vec<&Night> = nights.iter().filter(|n| n.device == night.device && n.resume_utc > night.resume_utc).collect();
    let newest = later.iter().copied().max_by_key(|n| (n.resume_utc, n.id))?;
    Some(if later.len() == 1 {
        format!("A shorter sleep of {} came after this one.", hours_text(newest.duration_ms()))
    } else {
        format!("{} shorter sleeps came after this one (the latest was {}).", later.len(), hours_text(newest.duration_ms()))
    })
}

pub fn build(night: &Night, nights: &[Night], probes: &[Probe]) -> Morning {
    let comparison = compare_night(night, nights);
    let recurring = activity_history(night, &comparison, nights);
    let similar = comparison.matches.len();
    let probes: Vec<ProbeView> = probes_for(night, nights, probes).into_iter().map(|p| probe_view(p, Some(night))).collect();
    let sleep = sleep_finding(night, &comparison);
    let menu = menu_finding(&probes);
    let (headline, summary) = headline(&comparison, &menu, &probes);
    let mut previous_end = night.start_utc;
    let intervals: Vec<IntervalView> = night
        .intervals
        .iter()
        .map(|i| {
            let gap = (i.start_utc - previous_end).max(0) / 60_000;
            previous_end = i.end_utc;
            IntervalView {
                from: clock(i.start_utc, i.offset_min),
                to: clock(i.end_utc, i.offset_min),
                hours: i.duration_ms() as f64 / 3_600_000.0,
                length: hours_text(i.duration_ms()),
                state: i.state,
                on_ac: i.on_ac,
                start_pct: i.start_pct,
                end_pct: i.end_pct,
                drop_pct: i.start_pct.zip(i.end_pct).map(|(a, b)| a - b),
                drop_mwh: i.drop_mwh,
                sw_low_power_pct: i.sw_low_power_pct,
                hw_low_power_pct: i.hw_low_power_pct,
                source: i.source.clone(),
                entry_reason: i.entry_reason.clone(),
                exit_reason: i.exit_reason.clone(),
                activities: i
                    .activities
                    .iter()
                    .map(|a| {
                        let key = activity_key(&a.name, &a.kind);
                        ActivityView { similar_text: similar_text(recurring.get(&key), similar), check: hints::check(a), activity: a.clone() }
                    })
                    .collect(),
                gap_before_min: gap,
            }
        })
        .collect();
    let biggest_drop = (intervals.len() > 1 && comparison.pct_per_hour.is_some())
        .then(|| intervals.iter().filter(|i| i.drop_pct.is_some_and(|d| d > 0.0)).max_by(|a, b| a.drop_pct.unwrap_or(0.0).total_cmp(&b.drop_pct.unwrap_or(0.0))))
        .flatten()
        .map(|i| format!("The largest drop was {} pts between {} and {}.", num(i.drop_pct.unwrap_or(0.0)), i.from, i.to));
    let position = nights.iter().position(|n| n.id == night.id);
    Morning {
        case_id: night.id,
        date: date(night.resume_utc, night.offset_min),
        window: format!("{} – {}", clock(night.start_utc, night.intervals.first().map_or(night.offset_min, |i| i.offset_min)), clock(night.resume_utc, night.offset_min)),
        power: power_text(night.power_source),
        power_mode: night.power_mode.clone(),
        length: hours_text(night.duration_ms()),
        headline,
        summary,
        sleep,
        menu,
        excluded_nights: nights.iter().filter(|n| n.id != night.id).filter_map(|n| {
            let reason = case_engine::nights::exclusion(night, n)?;
            Some((date(n.resume_utc, n.offset_min), exclusion_text(reason).to_owned()))
        }).collect(),
        excluded_text: comparison.excluded.iter().map(|(e, n)| format!("{n} {}", exclusion_text(*e))).collect(),
        matches: comparison.matches.iter().map(|m| MatchView { id: m.id, date: date(m.resume_utc, m.offset_min), hours: m.hours, pct_per_hour: m.pct_per_hour, os_differs: m.os_differs }).collect(),
        comparison,
        start_pct: night.start_pct,
        end_pct: night.end_pct,
        drop_mwh: night.drop_mwh,
        biggest_drop,
        intervals,
        probes,
        os_build: night.os_build.clone(),
        newer_short_sleep: newer_short_sleep_note(night, nights),
        // `nights` is newest first.
        newer: position.and_then(|p| p.checked_sub(1)).map(|p| nights[p].id),
        older: position.and_then(|p| nights.get(p + 1)).map(|n| n.id),
    }
}

/// The report for one case, or for the default main sleep when `case_id` is `None`.
pub fn load(store: &Store, case_id: Option<i64>) -> Result<Option<Morning>> {
    let nights = store.nights()?;
    let night = match case_id {
        Some(id) => nights.iter().find(|n| n.id == id),
        None => main_sleep(&nights),
    };
    let Some(night) = night else { return Ok(None) };
    Ok(Some(build(night, &nights, &store.probes()?)))
}
