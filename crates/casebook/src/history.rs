//! Everything on record, grouped by resume.

use crate::morning::{probe_view, probes_for, power_text, ProbeView};
use crate::{clock, date, hours_text, num};
use case_engine::nights::{compare_night, is_short_sleep, unusable, NightVerdict};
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
    /// `high_drain`, `menu_problem`, `no_figure`, `short_sleep`.
    pub tags: Vec<&'static str>,
    pub probes: Vec<ProbeView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrendPoint {
    pub case_id: i64,
    pub resume_utc: i64,
    pub date: String,
    pub rate: f64,
    pub high_drain: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct History {
    pub entries: Vec<Entry>,
    /// Menu tests with no imported night around them.
    pub loose: Vec<ProbeView>,
    /// Oldest to newest: sleeps of 3 hours or longer with a usable drain figure, for the newest sleep's PC only.
    pub trend: Vec<TrendPoint>,
    /// True when stored sleeps come from more than one PC, so `trend` covers only the newest sleep's PC.
    pub trend_other_pcs: bool,
}

pub fn load(store: &Store) -> Result<History> {
    let (nights, probes) = (store.nights()?, store.probes()?);
    let newest_device = nights.first().map(|n| n.device.as_str());
    let trend_other_pcs = newest_device.is_some_and(|d| nights.iter().any(|n| n.device != d));
    let mut linked = BTreeSet::new();
    let mut trend = Vec::new();
    let entries = nights
        .iter()
        .map(|n| {
            let own = probes_for(n, &nights, &probes);
            linked.extend(own.iter().map(|p| p.id));
            let rate = n.pct_per_hour().filter(|_| unusable(n).is_none());
            let short = is_short_sleep(n);
            let high_drain = compare_night(n, &nights).verdict == NightVerdict::AboveRange;
            let mut tags = Vec::new();
            if high_drain {
                tags.push("high_drain");
            }
            if own.iter().any(|p| p.status != "completed" && p.status != "cancelled") {
                tags.push("menu_problem");
            }
            if rate.is_none() {
                tags.push("no_figure");
            }
            if short {
                tags.push("short_sleep");
            }
            let day = date(n.resume_utc, n.offset_min);
            if let (Some(r), false, true) = (rate, short, newest_device == Some(n.device.as_str())) {
                trend.push(TrendPoint { case_id: n.id, resume_utc: n.resume_utc, date: day.clone(), rate: r, high_drain });
            }
            Entry {
                case_id: n.id,
                date: day,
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
    // `nights` is newest first; `trend` is oldest to newest.
    trend.reverse();
    Ok(History {
        entries,
        loose: probes.iter().filter(|p| !linked.contains(&p.id)).map(|p| probe_view(p, None)).collect(),
        trend,
        trend_other_pcs,
    })
}
