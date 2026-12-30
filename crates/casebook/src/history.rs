//! Everything on record, grouped by resume.

use crate::morning::{probe_view, probes_for, power_text, ProbeView};
use crate::{clock, date, hours_text, num};
use case_engine::nights::{compare_night, unusable, NightVerdict};
use serde::Serialize;
use std::collections::BTreeSet;
use store::{Result, Store};

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub case_id: i64,
    pub date: String,
    pub window: String,
    pub length: String,
    pub power: &'static str,
    pub rate: Option<f64>,
    pub drop: Option<String>,
    /// `high_drain`, `menu_problem`, `no_figure`.
    pub tags: Vec<&'static str>,
    pub probes: Vec<ProbeView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct History {
    pub entries: Vec<Entry>,
    /// Menu tests with no imported night around them.
    pub loose: Vec<ProbeView>,
}

pub fn load(store: &Store) -> Result<History> {
    let (nights, probes) = (store.nights()?, store.probes()?);
    let mut linked = BTreeSet::new();
    let entries = nights
        .iter()
        .map(|n| {
            let own = probes_for(n, &nights, &probes);
            linked.extend(own.iter().map(|p| p.id));
            let rate = n.pct_per_hour().filter(|_| unusable(n).is_none());
            let mut tags = Vec::new();
            if compare_night(n, &nights).verdict == NightVerdict::AboveRange {
                tags.push("high_drain");
            }
            if own.iter().any(|p| p.status != "completed" && p.status != "cancelled") {
                tags.push("menu_problem");
            }
            if rate.is_none() {
                tags.push("no_figure");
            }
            Entry {
                case_id: n.id,
                date: date(n.resume_utc, n.offset_min),
                window: format!("{} – {}", clock(n.start_utc, n.intervals.first().map_or(n.offset_min, |i| i.offset_min)), clock(n.resume_utc, n.offset_min)),
                length: hours_text(n.duration_ms()),
                power: power_text(n.power_source),
                rate,
                drop: n.start_pct.zip(n.end_pct).map(|(a, b)| format!("{}% → {}%", num(a), num(b))),
                tags,
                probes: own.into_iter().map(|p| probe_view(p, Some(n))).collect(),
            }
        })
        .collect();
    Ok(History { entries, loose: probes.iter().filter(|p| !linked.contains(&p.id)).map(|p| probe_view(p, None)).collect() })
}
