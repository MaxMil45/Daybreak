//! Turns stored records into findings a person can read. Every sentence states what was measured or
//! reported and never names a cause.

pub mod export;
pub mod hints;
pub mod history;
pub mod morning;
pub mod retest;
pub mod sample;

use case_engine::pairs::{Conditions, Observation};
use chrono::{DateTime, FixedOffset};
use serde::Serialize;
use store::Probe;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Evidence {
    #[serde(rename = "Measured")]
    Measured,
    #[serde(rename = "Reported by Windows")]
    Reported,
    #[serde(rename = "Needs another test")]
    NeedsAnotherTest,
    #[serde(rename = "Unavailable")]
    Unavailable,
}
impl Evidence {
    pub fn label(self) -> &'static str {
        match self {
            Self::Measured => "Measured",
            Self::Reported => "Reported by Windows",
            Self::NeedsAnotherTest => "Needs another test",
            Self::Unavailable => "Unavailable",
        }
    }
}

/// Places a menu can be opened on, other than a file. The first text is stored with a test.
pub const PLACES: [(&str, &str); 4] = [("folder", "Folder"), ("drive", "Windows drive"), ("folder-background", "Empty space in a folder"), ("desktop", "Desktop")];
pub fn place(fixture: &str) -> Option<&'static str> {
    PLACES.iter().find(|p| p.0 == fixture).map(|p| p.1)
}

pub fn total_us(p: &Probe) -> Option<f64> {
    (p.status == "completed").then_some(())?;
    Some(p.activation_us? + p.initialization_us? + p.construction_us?)
}

/// A timeout stays in the comparison as "at least this long". Crashes and errors have no duration.
pub fn observation(p: &Probe) -> Option<Observation> {
    match p.status.as_str() {
        "completed" => total_us(p).map(Observation::Value),
        "timed_out" => Some(Observation::AtLeast(p.deadline_ms as f64 * 1000.0)),
        _ => None,
    }
}

pub fn conditions(p: &Probe) -> Conditions {
    Conditions {
        handler_id: p.handler_id.clone(),
        handler_version: p.handler_version.clone(),
        arch: p.arch.clone(),
        fixture: p.fixture.clone(),
        flags: p.flags,
        worker_mode: p.worker_mode.clone(),
        on_ac: p.on_ac,
        network: p.network.clone(),
        os_build: p.os_build.clone(),
    }
}

pub fn local(ms: i64, offset_min: i32) -> DateTime<FixedOffset> {
    let zone = FixedOffset::east_opt(offset_min * 60).unwrap_or_else(|| FixedOffset::east_opt(0).expect("zero offset"));
    DateTime::from_timestamp_millis(ms).unwrap_or_default().with_timezone(&zone)
}
pub fn clock(ms: i64, offset_min: i32) -> String {
    local(ms, offset_min).format("%H:%M").to_string()
}
pub fn date(ms: i64, offset_min: i32) -> String {
    local(ms, offset_min).format("%a %d %b %Y").to_string()
}

/// `12`, `1.5` or `0.05`: no more digits than the reading supports.
pub fn num(v: f64) -> String {
    let digits = if v.abs() >= 100.0 { 0 } else if v.abs() >= 0.1 || v == 0.0 { 1 } else { 2 };
    let text = format!("{v:.digits$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text };
    if text == "-0" { "0".into() } else { text }
}
pub fn millis(us: f64) -> String {
    format!("{} ms", num(us / 1000.0))
}
pub fn describe(o: Observation) -> String {
    match o {
        Observation::Value(v) => millis(v),
        Observation::AtLeast(v) => format!("over {}", millis(v)),
    }
}
pub fn hours_text(ms: i64) -> String {
    let minutes = (ms as f64 / 60_000.0).round() as i64;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub fn phase_text(phase: Option<&str>) -> &'static str {
    match phase {
        Some("activation") => "while creating the handler",
        Some("initialization") => "during initialization",
        Some("menu_construction") => "while building the menu",
        _ => "before the handler started",
    }
}

/// One plain sentence for how a probe ended.
pub fn outcome_text(p: &Probe) -> String {
    let at = phase_text(p.phase.as_deref());
    match p.status.as_str() {
        "completed" => match p.items {
            Some(0) => "Completed. The handler added no entries here.".into(),
            Some(1) => "Completed with 1 menu entry.".into(),
            Some(n) => format!("Completed with {n} menu entries."),
            None => "Completed.".into(),
        },
        "failed" => format!("The handler returned error 0x{:08X} {at}.", p.code.unwrap_or_default()),
        "timed_out" => format!("Stopped after {} s {at}.", num(p.deadline_ms as f64 / 1000.0)),
        "crashed" => match p.code {
            Some(0) => format!("The worker was closed {at}."),
            Some(c) => format!("The worker crashed {at} (0x{c:08X})."),
            None => format!("The worker crashed {at}."),
        },
        "showed_window" => format!("Stopped because the handler opened a window {at}."),
        "cancelled" => "Cancelled.".into(),
        "slept_during_test" => "Discarded because the PC slept during the test.".into(),
        "refused" => "Not run because Daybreak has administrator rights. Start it normally.".into(),
        _ => "The test worker could not start.".into(),
    }
}
