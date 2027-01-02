//! Parser for `powercfg /sleepstudy /xml` output.
//!
//! Element and attribute names, the namespace and the units follow the XSL transform that ships inside
//! Windows' own `energy.dll` (`IDR_XML_SLEEPSTUDY_TRANSFORM`): durations are 100 ns ticks, `Discharge` is an
//! unsigned amount whose direction comes from `Ac`, and energy fields only count when
//! `BatteryCountChanged` is 0.
//!
//! Rules: no DTDs, no external entities, no network, no repair of damaged files. A missing value stays
//! `None`; it is never turned into zero.

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use roxmltree::{Document, Node, ParsingOptions};
use serde::{Deserialize, Serialize};

pub const NAMESPACE: &str = "http://schemas.microsoft.com/sleepstudy/2012";
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_NODES: u32 = 2_000_000;
const MAX_INTERVALS: usize = 20_000;
const MAX_ACTIVITIES: usize = 50;
/// Overlaps up to this long are rounding, not two descriptions of the same time.
const ROUNDING_MS: i64 = 1_000;
const TICKS_PER_MS: f64 = 10_000.0;
const LONGEST_MS: i64 = 60 * 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", content = "detail", rename_all = "snake_case")]
pub enum ImportError {
    Empty,
    TooLarge,
    HtmlReport,
    Malformed(String),
    DtdRejected,
    UnknownSchema(String),
    NoSessions,
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "This file is empty."),
            Self::TooLarge => write!(f, "This file is larger than 32 MB, so Daybreak did not read it."),
            Self::HtmlReport => write!(f, "This is the web page version of the report. Daybreak needs the XML version: add /xml to the powercfg command."),
            Self::Malformed(at) => write!(f, "This file is damaged or cut short ({at}). Daybreak does not repair reports. Create a new one and try again."),
            Self::DtdRejected => write!(f, "This file declares a document type, which SleepStudy reports never do. Daybreak did not read it."),
            Self::UnknownSchema(found) => write!(f, "This is not a SleepStudy report Daybreak recognises (found {found})."),
            Self::NoSessions => write!(f, "The report is valid but contains no sessions Daybreak can read."),
        }
    }
}
impl std::error::Error for ImportError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Awake,
    ScreenOff,
    Sleep,
    Hibernate,
    Off,
    Unknown,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Awake => "awake",
            Self::ScreenOff => "screen_off",
            Self::Sleep => "sleep",
            Self::Hibernate => "hibernate",
            Self::Off => "off",
            Self::Unknown => "unknown",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "awake" => Self::Awake,
            "screen_off" => Self::ScreenOff,
            "sleep" => Self::Sleep,
            "hibernate" => Self::Hibernate,
            "off" => Self::Off,
            _ => Self::Unknown,
        }
    }
    pub fn is_rest(self) -> bool {
        matches!(self, Self::ScreenOff | Self::Sleep | Self::Hibernate)
    }
}

/// Something Windows listed as active. Its share is a share of time, never of energy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub name: String,
    pub kind: String,
    pub active_percent: Option<f64>,
    pub active_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Interval {
    pub start_utc: i64,
    pub end_utc: i64,
    pub offset_min: i32,
    pub state: State,
    /// Element the row came from, kept for the evidence drawer.
    pub source: String,
    pub on_ac: Option<bool>,
    pub start_pct: Option<f64>,
    pub end_pct: Option<f64>,
    /// Energy that left the battery. Negative when it gained charge. `None` when unknown or in relative units.
    pub drop_mwh: Option<f64>,
    pub battery_changed: bool,
    pub sw_low_power_pct: Option<f64>,
    pub hw_low_power_pct: Option<f64>,
    pub entry_reason: Option<String>,
    pub exit_reason: Option<String>,
    pub activities: Vec<Activity>,
}

impl Interval {
    pub fn duration_ms(&self) -> i64 {
        self.end_utc - self.start_utc
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OffsetSource {
    Session,
    Report,
    ThisPc,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub os_build: Option<String>,
    pub modern_standby: Option<bool>,
    pub relative_capacity: bool,
    pub offset_source: OffsetSource,
    /// Oldest first, overlap-free.
    pub intervals: Vec<Interval>,
    pub skipped: usize,
    pub warnings: Vec<String>,
    /// Identifying text (computer name and model). Callers hash it and drop it; it is never serialized.
    #[serde(skip)]
    pub device_identity: Option<String>,
}

fn decode(data: &[u8]) -> Result<String, ImportError> {
    let bad = || ImportError::Malformed("unreadable text encoding".into());
    if data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]) {
        let little = data[0] == 0xff;
        let body = &data[2..];
        if body.len() % 2 != 0 {
            return Err(bad());
        }
        let units: Vec<u16> = body
            .chunks_exact(2)
            .map(|c| if little { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        return String::from_utf16(&units).map_err(|_| bad());
    }
    let body = data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(data);
    std::str::from_utf8(body).map(str::to_owned).map_err(|_| bad())
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute(name).map(str::trim).filter(|v| !v.is_empty())
}
fn number(node: Node, name: &str) -> Option<f64> {
    attr(node, name)?.parse::<f64>().ok().filter(|v| v.is_finite())
}
fn flag(node: Node, name: &str) -> Option<bool> {
    match attr(node, name)?.to_ascii_lowercase().as_str() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None, // -1 means "not applicable" in Windows' transform
    }
}
fn child_text(node: Node, name: &str) -> Option<String> {
    node.children()
        .find(|c| c.tag_name().name() == name)
        .and_then(|c| c.text())
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
}

fn naive(text: &str) -> Option<NaiveDateTime> {
    let body = text.trim().trim_end_matches('Z');
    NaiveDateTime::parse_from_str(body, "%Y-%m-%dT%H:%M:%S%.f").ok()
}

/// Whole minutes between a local and a UTC reading, if it is a plausible time zone.
fn offset_between(local: NaiveDateTime, utc: NaiveDateTime) -> Option<i32> {
    let seconds = (local - utc).num_seconds();
    let minutes = (seconds as f64 / 60.0).round() as i32;
    ((seconds - i64::from(minutes) * 60).abs() <= 2 && minutes % 15 == 0 && minutes.abs() <= 14 * 60).then_some(minutes)
}

fn state_of(kind: &str, element: &str) -> State {
    let key: String = kind.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_lowercase();
    match key.as_str() {
        "active" | "screenon" => State::Awake,
        "screenoff" => State::ScreenOff,
        "sleep" | "standby" | "connectedstandby" | "modernstandby" | "disconnectedstandby" => State::Sleep,
        "hibernate" | "hibernation" | "hybridshutdown" => State::Hibernate,
        "shutdown" | "bugcheck" | "abnormalshutdown" => State::Off,
        // Older reports only list standby sessions here and leave the type out.
        "" if element == "ScenarioInstance" => State::Sleep,
        _ => State::Unknown,
    }
}

/// Device interface paths use `#` where instance ids use `\`. An ordinary name such as "C# tool" does not count.
fn hash_path(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    text.contains('#') && (["VID_", "VEN_", "DEV_", "#{"].iter().any(|m| upper.contains(m)) || (text.matches('#').count() > 1 && !text.contains(' ')))
}

/// Readable text without control characters or the parts of a device path that can hold a serial number.
pub fn clean_name(raw: &str) -> String {
    let text = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let mut text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let device_drive = text.strip_prefix("\\\\?\\").or_else(|| text.strip_prefix("\\??\\")).unwrap_or(&text);
    // Windows also writes \\server\share as \\?\UNC\server\share.
    let long_unc = device_drive.len() < text.len() && device_drive.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("UNC\\"));
    let unc = long_unc || (text.starts_with("\\\\") && !text.starts_with("\\\\?\\") && !text.starts_with("\\\\.\\"));
    let bytes = device_drive.as_bytes();
    let drive_path = bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/');
    if unc {
        // A UNC path (\\server\share\...) can leak a host or share name: keep only a trailing file name.
        let parts: Vec<&str> = if long_unc { &device_drive[4..] } else { &text }.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
        text = if parts.len() >= 3 && !text.ends_with(['\\', '/']) { (*parts.last().unwrap()).to_owned() } else { "Network share".into() };
    } else if drive_path || text.to_ascii_lowercase().starts_with("\\device\\harddisk") {
        // A program path can contain a user name: keep the file name only.
        text = device_drive.rsplit(['\\', '/']).next().unwrap_or_default().to_owned();
    } else if text.contains('\\') || hash_path(&text) {
        let parts: Vec<&str> = text.split(['\\', '#']).filter(|p| !matches!(*p, "" | "?" | "." | "??")).collect();
        text = match parts.as_slice() {
            [bus, device, ..] => format!("{bus} device {device}"),
            [only] => (*only).to_owned(),
            [] => String::new(),
        };
    }
    let text: String = text.chars().take(80).collect();
    if text.is_empty() { "Unnamed".into() } else { text }
}

fn activities(node: Node) -> Vec<Activity> {
    let mut found: Vec<Activity> = node
        .descendants()
        .filter(|n| n.tag_name().name() == "TopBlocker")
        .map(|n| Activity {
            name: clean_name(attr(n, "Name").unwrap_or("Unnamed")),
            kind: clean_name(attr(n, "Type").unwrap_or("Not stated")),
            active_percent: number(n, "SegmentActiveTimePercent").filter(|p| (0.0..=100.5).contains(p)),
            active_ms: number(n, "ActiveTime").filter(|t| *t >= 0.0).map(|t| (t / TICKS_PER_MS) as i64),
        })
        .collect();
    found.sort_by(|a, b| b.active_percent.unwrap_or(-1.0).total_cmp(&a.active_percent.unwrap_or(-1.0)).then(b.active_ms.cmp(&a.active_ms)));
    // Limit after sorting, so the most active items are the ones kept.
    found.truncate(MAX_ACTIVITIES);
    found
}

fn percent(remaining: Option<f64>, full: Option<f64>) -> Option<f64> {
    let (r, f) = (remaining?, full?);
    // Windows' transform treats a remaining capacity of 0 as "no value".
    let p = 100.0 * r / f;
    (r > 0.0 && f > 0.0 && p <= 110.0).then(|| p.min(100.0))
}

fn read_interval(node: Node, report_offset: Option<i32>, relative: bool) -> Option<(Interval, OffsetSource)> {
    let element = node.tag_name().name();
    let local = naive(attr(node, "LocalTimestamp")?)?;
    let utc = attr(node, "TimeStamp").or_else(|| attr(node, "Timestamp")).and_then(naive);
    // Keep a validated UTC reading exact. The two clocks can differ by a
    // second or two, enough to make adjacent sessions appear to overlap.
    let (start_utc, offset_min, source) = match utc.and_then(|u| offset_between(local, u).map(|o| (u, o))) {
        Some((u, offset)) => (u.and_utc().timestamp_millis(), offset, OffsetSource::Session),
        None => {
            let (offset, source) = match report_offset {
                Some(o) => (o, OffsetSource::Report),
                None => {
                    let here: DateTime<Local> = Local.from_local_datetime(&local).earliest()?;
                    (here.offset().local_minus_utc() / 60, OffsetSource::ThisPc)
                }
            };
            (local.and_utc().timestamp_millis() - i64::from(offset) * 60_000, offset, source)
        }
    };
    let duration_ms = (number(node, "Duration")? / TICKS_PER_MS).round() as i64;
    if !(0..=LONGEST_MS).contains(&duration_ms) {
        return None;
    }

    // Windows' transform shows battery values only when this is exactly 0, so -1 hides them as well.
    let battery_changed = number(node, "BatteryCountChanged").is_some_and(|v| v != 0.0);
    let on_ac = flag(node, "Ac");
    let full_entry = number(node, "EntryFullCapacity").or_else(|| number(node, "FullChargeCapacity"));
    let full_exit = number(node, "ExitFullCapacity").or(full_entry);
    let entry = number(node, "EntryRemainingCapacity");
    let exit = number(node, "ExitRemainingCapacity");
    let reported = number(node, "Discharge").filter(|d| *d > 0.0);
    let direction = match on_ac {
        Some(false) => Some(1.0),
        Some(true) => Some(-1.0),
        None => None,
    };
    let (mut start_pct, mut end_pct, mut drop) = (percent(entry, full_entry), percent(exit, full_exit), None);
    match (start_pct, end_pct) {
        (Some(_), Some(_)) => drop = Some(entry? - exit?),
        _ => {
            drop = reported.zip(direction).map(|(d, sign)| d * sign).or(drop);
            if let (Some(_), None, Some(d)) = (start_pct, end_pct, drop) {
                end_pct = percent(entry.map(|e| e - d), full_entry);
            }
        }
    }
    if battery_changed {
        (start_pct, end_pct, drop) = (None, None, None);
    }
    let low_power = |name: &str| {
        let record = || {
            let wanted = if name == "LowPowerStateTime" { "SW DRIPS Time" } else { "HW DRIPS Time" };
            node.descendants()
                .find(|n| n.tag_name().name() == "OSStateRecord" && attr(*n, "Name") == Some(wanted))
                .and_then(|n| number(n, "Value"))
        };
        let ticks = number(node, name).or_else(record)?;
        let p = 100.0 * ticks / TICKS_PER_MS / duration_ms as f64;
        (duration_ms > 0 && (0.0..=101.0).contains(&p)).then(|| p.min(100.0))
    };
    Some((
        Interval {
            start_utc,
            end_utc: start_utc + duration_ms,
            offset_min,
            state: state_of(attr(node, "Type").unwrap_or(""), element),
            source: element.to_owned(),
            on_ac,
            start_pct,
            end_pct,
            drop_mwh: drop.filter(|_| !relative),
            battery_changed,
            sw_low_power_pct: low_power("LowPowerStateTime"),
            hw_low_power_pct: low_power("HwLowPowerStateTime"),
            entry_reason: attr(node, "EntryReason").map(clean_name),
            exit_reason: attr(node, "ExitReason").map(clean_name),
            activities: activities(node),
        },
        source,
    ))
}

/// Windows can describe the same time in more than one element. Prefer OS-state rows, then scenario rows,
/// then recent-usage rows, and move activity lists over from any row that is dropped.
fn remove_overlaps(mut all: Vec<Interval>) -> (Vec<Interval>, usize) {
    let rank = |i: &Interval| match i.source.as_str() {
        "OsStateInstance" => 0,
        "ScenarioInstance" => 1,
        _ => 2,
    };
    all.sort_by_key(|i| (rank(i), i.start_utc));
    let mut kept: std::collections::BTreeMap<i64, Interval> = Default::default();
    let mut dropped = 0;
    for item in all {
        // `kept` never overlaps itself, so walking back from the item's end finds every overlap.
        let hits: Vec<(i64, i64)> = kept
            .range(..item.end_utc)
            .rev()
            .take_while(|(_, k)| k.end_utc > item.start_utc)
            .map(|(key, k)| (*key, k.end_utc.min(item.end_utc) - k.start_utc.max(item.start_utc)))
            .collect();
        if hits.iter().map(|h| h.1).sum::<i64>() <= ROUNDING_MS {
            let mut item = item;
            let (from, to) = (item.start_utc, item.end_utc);
            for (key, _) in hits {
                let (start, end) = (kept[&key].start_utc, kept[&key].end_utc);
                if start > from && end < to {
                    // A momentary row inside a long one. Cutting the long row here would keep its whole battery
                    // drop over part of its time, so the momentary row gives way instead.
                    if let Some(inner) = kept.remove(&key) {
                        dropped += 1;
                        if item.activities.is_empty() {
                            item.activities = inner.activities;
                        }
                    }
                    continue;
                }
                // Rounding at an edge: trim it, so rows never collide or overwrite a higher-ranked one.
                if start <= from {
                    item.start_utc = item.start_utc.max(end);
                }
                if end >= to {
                    item.end_utc = item.end_utc.min(start);
                }
            }
            if item.start_utc < item.end_utc {
                kept.insert(item.start_utc, item);
            } else {
                dropped += 1;
            }
            continue;
        }
        dropped += 1;
        if let Some((key, _)) = hits.iter().filter(|h| kept[&h.0].state != State::Awake).max_by_key(|h| h.1) {
            if let Some(target) = kept.get_mut(key).filter(|t| t.activities.is_empty()) {
                target.activities = item.activities;
            }
        }
    }
    (kept.into_values().collect(), dropped)
}

pub fn parse(data: &[u8]) -> Result<Report, ImportError> {
    if data.len() > MAX_BYTES {
        return Err(ImportError::TooLarge);
    }
    let text = decode(data)?;
    if text.trim_matches(['\0', ' ', '\r', '\n', '\t']).is_empty() {
        return Err(ImportError::Empty);
    }
    let head: String = text.chars().take(2048).collect::<String>().to_ascii_lowercase();
    if head.contains("<html") || head.contains("<!doctype html") {
        return Err(ImportError::HtmlReport);
    }
    let options = ParsingOptions { allow_dtd: false, nodes_limit: MAX_NODES, ..Default::default() };
    let doc = Document::parse_with_options(&text, options).map_err(|e| match e {
        roxmltree::Error::DtdDetected => ImportError::DtdRejected,
        other => ImportError::Malformed(format!("line {}", other.pos().row)),
    })?;
    let root = doc.root_element();
    let name = root.tag_name();
    if name.name() != "SleepStudy" || name.namespace() != Some(NAMESPACE) {
        let label: String = name.name().chars().take(40).collect();
        let ns: String = name.namespace().unwrap_or("no namespace").chars().take(80).collect();
        return Err(ImportError::UnknownSchema(format!("{label}, {ns}")));
    }

    let section = |n: &str| root.children().find(|c| c.tag_name().name() == n);
    let system = section("SystemInformation");
    let info = section("ReportInformation");
    let report_offset = info.and_then(|i| {
        let utc = naive(&child_text(i, "ScanTime")?)?;
        let local = naive(&child_text(i, "LocalScanTime").or_else(|| child_text(i, "ScanTimeLocal"))?)?;
        offset_between(local, utc)
    });
    let relative = root
        .descendants()
        .filter(|n| n.tag_name().name() == "RelativeCapacity")
        .any(|n| n.text().is_some_and(|t| {
            let v = t.trim();
            !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false")
        }));

    let mut warnings = Vec::new();
    let (mut rows, mut skipped, mut unknown) = (Vec::new(), 0usize, 0usize);
    let mut offset_source = OffsetSource::Session;
    for node in section("ScenarioInstances").iter().flat_map(|s| s.children()).filter(|n| n.is_element()) {
        if !matches!(node.tag_name().name(), "ScenarioInstance" | "OsStateInstance" | "RecentUsageInstance") {
            unknown += 1;
            continue;
        }
        if rows.len() >= MAX_INTERVALS {
            warnings.push(format!("Only the first {MAX_INTERVALS} rows were read."));
            break;
        }
        match read_interval(node, report_offset, relative) {
            Some((row, _)) if row.duration_ms() == 0 => {}
            Some((row, source)) => {
                if source == OffsetSource::ThisPc || (source == OffsetSource::Report && offset_source == OffsetSource::Session) {
                    offset_source = source;
                }
                rows.push(row);
            }
            None => skipped += 1,
        }
    }
    if rows.is_empty() {
        return Err(ImportError::NoSessions);
    }
    let unknown_states = rows.iter().filter(|r| r.state == State::Unknown).count();
    let (intervals, overlapped) = remove_overlaps(rows);

    if skipped > 0 {
        warnings.push(format!("{skipped} row(s) had no usable time or duration and were left out."));
    }
    if unknown > 0 {
        warnings.push(format!("{unknown} element(s) of a kind Daybreak does not know were left out."));
    }
    if unknown_states > 0 {
        warnings.push(format!("{unknown_states} row(s) use a state name Daybreak does not know. They are shown as unknown and end a sleep session."));
    }
    if overlapped > 0 {
        warnings.push(format!("{overlapped} row(s) repeated a time already covered by a more detailed row."));
    }
    if relative {
        warnings.push("The battery reports relative units, so energy in mWh is unavailable.".into());
    }
    match offset_source {
        OffsetSource::Session => {}
        OffsetSource::Report => warnings.push("Some rows have no UTC time. Their offset is taken from the report, so times across a clock change may be an hour out.".into()),
        OffsetSource::ThisPc => warnings.push("The report does not state its time zone. Daybreak assumed this PC's time zone.".into()),
    }
    let device_identity = system.map(|s| {
        ["ComputerName", "SystemManufacturer", "SystemProductName"]
            .iter()
            .filter_map(|k| child_text(s, k))
            .collect::<Vec<_>>()
            .join("|")
    });
    Ok(Report {
        os_build: system.and_then(|s| child_text(s, "OSBuild")).map(|b| clean_name(&b)),
        modern_standby: system.and_then(|s| child_text(s, "ConnectedStandby")).map(|v| v != "0" && !v.eq_ignore_ascii_case("false")),
        relative_capacity: relative,
        offset_source,
        intervals,
        skipped,
        warnings,
        device_identity: device_identity.filter(|d| !d.is_empty()),
    })
}
