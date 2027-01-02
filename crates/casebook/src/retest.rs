//! Repeat tests: pairs across mornings, before/after a change, and one probe against another.

use crate::morning::{probe_view, ProbeView};
use crate::{conditions, describe, millis, observation, Evidence};
use case_engine::nights::{compare_night, unusable, Night};
use case_engine::pairs::{differences, summarize, Observation, PairSummary, PairVerdict};
use serde::Serialize;
use std::collections::BTreeSet;
use store::{Experiment, Probe, Result, Store};

pub const SLOT_ROLES: [&str; 2] = ["after_60s", "after_11min"];

/// What the user says they change between the two halves, and the condition that may differ because of it.
pub const CHANGES: [(&str, &str, Option<&str>); 6] = [
    ("handler_update", "Updated or reinstalled the handler", Some("handler version")),
    ("power", "Changed the power source", Some("power source")),
    ("network", "Changed the network state", Some("network state")),
    ("windows_update", "Installed a Windows update", Some("Windows build")),
    ("settings", "Changed a setting in Windows or the app", None),
    ("nothing", "Nothing, checking whether it repeats", None),
];

#[derive(Debug, Clone, Serialize)]
pub struct PairView {
    pub first: ProbeView,
    pub second: ProbeView,
    pub difference: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PairsView {
    pub evidence: Evidence,
    pub text: String,
    pub pairs: Vec<PairView>,
    pub summary: PairSummary,
    /// Runs or pairs left out, with the reason.
    pub excluded: Vec<String>,
}

fn difference_text(a: Observation, b: Observation) -> String {
    match (a, b) {
        (Observation::Value(x), Observation::Value(y)) => {
            let d = x - y;
            format!("{}{}", if d > 0.0 { "+" } else if d < 0.0 { "−" } else { "" }, millis(d.abs()))
        }
        (Observation::AtLeast(x), Observation::Value(y)) => format!("at least +{}", millis(x - y)),
        (Observation::Value(x), Observation::AtLeast(y)) => format!("at least −{}", millis(y - x)),
        _ => "unknown, both timed out".into(),
    }
}

fn median_text(s: &PairSummary) -> String {
    let signed = |v: f64| format!("{}{}", if v > 0.0 { "+" } else if v < 0.0 { "−" } else { "" }, millis(v.abs()));
    match (s.median_low_us, s.median_high_us) {
        (Some(a), Some(b)) if (a - b).abs() < 1.0 => format!("median paired difference {}", signed(a)),
        (Some(a), Some(b)) => format!("median paired difference between {} and {}", signed(a), signed(b)),
        (Some(a), None) => format!("median paired difference at least {}", signed(a)),
        (None, Some(b)) => format!("median paired difference at most {}", signed(b)),
        _ => "median paired difference unknown because of timeouts".into(),
    }
}

fn view(pairs: Vec<(&Probe, &Probe)>, excluded: Vec<String>, first: &str, second: &str) -> PairsView {
    let seen: Vec<(Observation, Observation)> = pairs.iter().filter_map(|(a, b)| Some((observation(a)?, observation(b)?))).collect();
    let summary = summarize(&seen);
    let text = match summary.verdict {
        PairVerdict::NotComparable => "No comparable pairs yet.".into(),
        PairVerdict::NeedsAnotherTest => format!("{} of {} comparable pairs. This is an observation, not a repeatable result yet.", summary.pairs, summary.needed),
        PairVerdict::DifferenceObserved => {
            let slower = summary.median_low_us.is_some_and(|v| v > 0.0);
            format!("The {} test was slower in all {} pairs, {}.", if slower { first } else { second }, summary.pairs, median_text(&summary))
        }
        PairVerdict::NoClearDifference => format!("No clear difference across {} pairs, {}.", summary.pairs, median_text(&summary)),
    };
    let evidence = match summary.verdict {
        PairVerdict::NotComparable => Evidence::Unavailable,
        PairVerdict::NeedsAnotherTest => Evidence::NeedsAnotherTest,
        _ => Evidence::Measured,
    };
    let pairs = pairs
        .into_iter()
        .filter_map(|(a, b)| Some(PairView { difference: difference_text(observation(a)?, observation(b)?), first: probe_view(a, None), second: probe_view(b, None) }))
        .collect();
    PairsView { evidence, text, pairs, summary, excluded }
}

/// Wake pairs for the conditions of the most recent complete pair, across every morning on record.
pub fn wake_pairs(probes: &[Probe], handler_id: &str) -> PairsView {
    let ids: BTreeSet<i64> = probes.iter().filter(|p| p.handler_id == handler_id).filter_map(|p| p.experiment_id).collect();
    let mut complete: Vec<(&Probe, &Probe)> = Vec::new();
    let mut excluded = Vec::new();
    for id in ids.into_iter().rev() {
        let find = |role: &str| probes.iter().find(|p| p.experiment_id == Some(id) && p.role.as_deref() == Some(role));
        let (a, b) = (find(SLOT_ROLES[0]), find(SLOT_ROLES[1]));
        let Some(any) = a.or(b) else { continue };
        let day = crate::date(any.started_utc, any.offset_min);
        match (a, b) {
            (Some(a), Some(b)) if observation(a).is_some() && observation(b).is_some() => {
                let within = differences(&conditions(a), &conditions(b));
                let across = complete.first().map(|(x, _)| differences(&conditions(x), &conditions(a))).unwrap_or_default();
                if !within.is_empty() {
                    excluded.push(format!("{day}: {} changed between the two tests", within.join(", ")));
                } else if !across.is_empty() {
                    excluded.push(format!("{day}: different {}", across.join(", ")));
                } else {
                    complete.push((a, b));
                }
            }
            _ => excluded.push(format!("{day}: only one usable test")),
        }
    }
    view(complete, excluded, "first", "later")
}

/// Pairs the nth run before a change with the nth run after it.
pub fn change_pairs(experiment: &Experiment, probes: &[Probe]) -> PairsView {
    let allowed = CHANGES.iter().find(|c| c.0 == experiment.changed).and_then(|c| c.2);
    let mut excluded = Vec::new();
    let mut half = |role: &str, reference: Option<&Probe>| {
        let mut runs: Vec<&Probe> = probes.iter().filter(|p| p.experiment_id == Some(experiment.id) && p.role.as_deref() == Some(role)).collect();
        runs.sort_by_key(|p| (p.started_utc, p.id));
        let mut anchor = None;
        runs.retain(|p| {
            if observation(p).is_none() {
                excluded.push(format!("One {role} run: {}", crate::outcome_text(p)));
                return false;
            }
            // Within a half everything must match. Between halves only the declared change may differ.
            let mut wrong = anchor.map(|a: &Probe| differences(&conditions(a), &conditions(p))).unwrap_or_default();
            if let Some(r) = reference {
                wrong.extend(differences(&conditions(r), &conditions(p)).into_iter().filter(|d| Some(*d) != allowed));
            }
            wrong.sort_unstable();
            wrong.dedup();
            if wrong.is_empty() {
                anchor.get_or_insert(*p);
                true
            } else {
                excluded.push(format!("One {role} run: different {}", wrong.join(", ")));
                false
            }
        });
        runs
    };
    let before = half("before", None);
    let after = half("after", before.first().copied());
    view(before.into_iter().zip(after).collect(), excluded, "before", "after")
}

pub fn compare_probes(store: &Store, a: i64, b: i64) -> Result<Option<(PairsView, Vec<&'static str>)>> {
    let probes = store.probes()?;
    let (Some(a), Some(b)) = (probes.iter().find(|p| p.id == a), probes.iter().find(|p| p.id == b)) else { return Ok(None) };
    let different = differences(&conditions(a), &conditions(b));
    let pairs = if different.is_empty() { vec![(a, b)] } else { vec![] };
    let excluded = if different.is_empty() { vec![] } else { vec![format!("Different {}", different.join(", "))] };
    Ok(Some((view(pairs, excluded, "first", "second"), different)))
}

#[derive(Debug, Clone, Serialize)]
pub struct NightCheck {
    pub case_id: i64,
    pub date: String,
    pub text: String,
    pub comparable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExperimentView {
    #[serde(flatten)]
    pub experiment: Experiment,
    pub created: String,
    pub changed_text: String,
    pub before: Vec<ProbeView>,
    pub after: Vec<ProbeView>,
    pub result: Option<PairsView>,
    pub baseline: Option<String>,
    pub nights: Vec<NightCheck>,
}

fn night_summary(n: &Night) -> String {
    let rate = n.pct_per_hour().filter(|_| unusable(n).is_none()).map_or("no drain figure".into(), |r| format!("{} pts/h", crate::num(r)));
    format!("{} · {} · {rate}", crate::date(n.resume_utc, n.offset_min), crate::hours_text(n.duration_ms()))
}

pub fn list(store: &Store, offset_min: i32) -> Result<Vec<ExperimentView>> {
    let (nights, probes) = (store.nights()?, store.probes()?);
    Ok(store
        .experiments()?
        .into_iter()
        .map(|e| {
            let role = |r: &str| {
                let mut v: Vec<ProbeView> = probes.iter().filter(|p| p.experiment_id == Some(e.id) && p.role.as_deref() == Some(r)).map(|p| probe_view(p, None)).collect();
                v.reverse();
                v
            };
            let (first, second) = if e.kind == "resume_pair" { (SLOT_ROLES[0], SLOT_ROLES[1]) } else { ("before", "after") };
            let baseline = e.baseline_case.and_then(|id| nights.iter().find(|n| n.id == id));
            let later = baseline.map_or(vec![], |base| {
                nights
                    .iter()
                    .filter(|n| n.start_utc >= base.resume_utc)
                    .map(|n| {
                        let c = compare_night(n, std::slice::from_ref(base));
                        let comparable = c.matches.len() == 1 && c.pct_per_hour.is_some();
                        let build_note = match (&base.os_build, &n.os_build) {
                            (Some(a), Some(b)) if a != b => format!(" · Windows build changed ({a} → {b})"),
                            (None, Some(_)) | (Some(_), None) => " · Windows build not reported on both nights".into(),
                            _ => String::new(),
                        };
                        let text = if comparable {
                            format!("{} pts/h, compared with {} on the first night{build_note}", crate::num(c.pct_per_hour.unwrap_or_default()), crate::num(base.pct_per_hour().unwrap_or_default()))
                        } else {
                            format!("Not comparable: power, sleep mode, length or date differ, or a battery level is missing{build_note}")
                        };
                        NightCheck { case_id: n.id, date: crate::date(n.resume_utc, n.offset_min), text, comparable }
                    })
                    .collect()
            });
            ExperimentView {
                created: crate::date(e.created_utc, offset_min),
                changed_text: CHANGES.iter().find(|c| c.0 == e.changed).map_or(String::new(), |c| c.1.into()),
                before: role(first),
                after: role(second),
                result: match e.kind.as_str() {
                    "change" => Some(change_pairs(&e, &probes)),
                    "resume_pair" => e.handler_id.as_deref().map(|h| wake_pairs(&probes, h)),
                    _ => None,
                },
                baseline: baseline.map(night_summary),
                nights: later,
                experiment: e,
            }
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct CaseComparison {
    pub a: crate::morning::Morning,
    pub b: crate::morning::Morning,
    pub differences: Vec<&'static str>,
    pub text: String,
}

pub fn compare_cases(store: &Store, a: i64, b: i64) -> Result<Option<CaseComparison>> {
    let (nights, probes) = (store.nights()?, store.probes()?);
    let find = |id| nights.iter().find(|n| n.id == id);
    let (Some(x), Some(y)) = (find(a), find(b)) else { return Ok(None) };
    let mut different = Vec::new();
    let mut check = |same: bool, name| {
        if !same {
            different.push(name)
        }
    };
    check(x.device == y.device, "PC");
    check(x.power_source == y.power_source, "power source");
    check(x.power_mode == y.power_mode, "sleep mode");
    check((x.hours() / y.hours() - 1.0).abs() <= 0.25 && (y.hours() / x.hours() - 1.0).abs() <= 0.25, "length");
    check(x.os_build == y.os_build, "Windows build");
    let rates = (unusable(x).is_none() && unusable(y).is_none()).then(|| (x.pct_per_hour(), y.pct_per_hour()));
    let text = match rates {
        Some((Some(p), Some(q))) if different.is_empty() => {
            let d = p - q;
            if d.abs() < 0.05 { "Drain was about the same on both nights. Two nights cannot show a pattern.".into() } else { format!("Drain differed by {} pts/h between the two nights. Two nights cannot show a pattern.", crate::num(d.abs())) }
        }
        Some((Some(_), Some(_))) => format!("These nights are not directly comparable: different {}.", different.join(", ")),
        _ => "At least one of these nights has no usable drain figure.".into(),
    };
    Ok(Some(CaseComparison { a: crate::morning::build(x, &nights, &probes), b: crate::morning::build(y, &nights, &probes), differences: different, text }))
}

pub fn observation_text(p: &Probe) -> Option<String> {
    observation(p).map(describe)
}
