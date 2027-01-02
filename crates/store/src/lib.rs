//! Local storage for nights, menu tests and experiments.

use case_engine::nights::{build_nights, main_sleep, Night, PowerSource};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sleep_import::{Activity, Interval, Report, State};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

pub const SCHEMA_VERSION: i64 = 1;
pub const RETENTION_CHOICES: [i64; 3] = [7, 30, 90];
const DEFAULT_RETENTION: i64 = 30;
const DAY_MS: i64 = 86_400_000;

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Db(rusqlite::Error),
    NewerSchema(i64),
    Invalid(&'static str),
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // SQLite messages can quote paths, so only the code is shown.
            Self::Db(e) => write!(f, "The local database reported a problem ({}).", e.sqlite_error_code().map_or("no code".into(), |c| format!("{c:?}"))),
            Self::NewerSchema(v) => write!(f, "This data was saved by a newer version of Daybreak (format {v}). Update Daybreak to open it."),
            Self::Invalid(m) => f.write_str(m),
        }
    }
}
impl std::error::Error for Error {}
impl Error {
    /// True when the file itself is unreadable, rather than busy, full or from a newer version.
    pub fn is_damaged(&self) -> bool {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
        matches!(self, Self::Db(e) if matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)))
    }
}

/// One run of the menu worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    pub id: i64,
    pub started_utc: i64,
    pub offset_min: i32,
    /// Set only when Daybreak itself saw Windows resume.
    pub resume_utc: Option<i64>,
    pub handler_id: String,
    pub handler_name: String,
    pub handler_company: Option<String>,
    pub handler_version: Option<String>,
    pub controlled: bool,
    pub arch: String,
    pub fixture: String,
    pub flags: u32,
    pub worker_mode: String,
    pub on_ac: Option<bool>,
    pub network: Option<String>,
    pub os_build: Option<String>,
    pub status: String,
    pub phase: Option<String>,
    pub code: Option<i32>,
    pub activation_us: Option<f64>,
    pub initialization_us: Option<f64>,
    pub construction_us: Option<f64>,
    pub items: Option<u32>,
    pub deadline_ms: i64,
    pub experiment_id: Option<i64>,
    pub role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Experiment {
    pub id: i64,
    pub created_utc: i64,
    /// `change`, `resume_pair` or `night`.
    pub kind: String,
    /// The one condition the user changes, or empty.
    pub changed: String,
    pub note: String,
    pub handler_id: Option<String>,
    pub handler_name: Option<String>,
    pub fixture: Option<String>,
    pub baseline_case: Option<i64>,
    /// `open`, `armed`, `complete`, `unpaired` or `closed`.
    pub state: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Added {
    pub nights_found: usize,
    pub added: usize,
    pub already_known: usize,
    pub too_old: usize,
    pub latest_case: Option<i64>,
}

pub struct Store {
    db: Connection,
}

const SCHEMA: &str = "
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE night(
  id INTEGER PRIMARY KEY AUTOINCREMENT, device TEXT NOT NULL, start_utc INTEGER NOT NULL, resume_utc INTEGER NOT NULL,
  offset_min INTEGER NOT NULL, power_source TEXT NOT NULL, power_mode TEXT NOT NULL, start_pct REAL, end_pct REAL, drop_mwh REAL,
  battery_changed INTEGER NOT NULL, os_build TEXT, session_definition TEXT NOT NULL, algorithm INTEGER NOT NULL, source TEXT NOT NULL,
  UNIQUE(device, start_utc, resume_utc)) STRICT;
CREATE INDEX night_resume ON night(resume_utc);
CREATE TABLE interval(
  id INTEGER PRIMARY KEY, night_id INTEGER NOT NULL REFERENCES night(id) ON DELETE CASCADE, start_utc INTEGER NOT NULL, end_utc INTEGER NOT NULL,
  offset_min INTEGER NOT NULL, state TEXT NOT NULL, source TEXT NOT NULL, on_ac INTEGER, start_pct REAL, end_pct REAL, drop_mwh REAL,
  battery_changed INTEGER NOT NULL, sw_low_power_pct REAL, hw_low_power_pct REAL, entry_reason TEXT, exit_reason TEXT) STRICT;
CREATE INDEX interval_night ON interval(night_id);
CREATE TABLE activity(
  interval_id INTEGER NOT NULL REFERENCES interval(id) ON DELETE CASCADE, name TEXT NOT NULL, kind TEXT NOT NULL, active_percent REAL, active_ms INTEGER) STRICT;
CREATE INDEX activity_interval ON activity(interval_id);
CREATE TABLE experiment(
  id INTEGER PRIMARY KEY AUTOINCREMENT, created_utc INTEGER NOT NULL, kind TEXT NOT NULL, changed TEXT NOT NULL, note TEXT NOT NULL, handler_id TEXT,
  handler_name TEXT, fixture TEXT, baseline_case INTEGER REFERENCES night(id) ON DELETE CASCADE, state TEXT NOT NULL, reason TEXT) STRICT;
CREATE TABLE probe(
  id INTEGER PRIMARY KEY AUTOINCREMENT, started_utc INTEGER NOT NULL, offset_min INTEGER NOT NULL, resume_utc INTEGER, handler_id TEXT NOT NULL,
  handler_name TEXT NOT NULL, handler_company TEXT, handler_version TEXT, controlled INTEGER NOT NULL, arch TEXT NOT NULL, fixture TEXT NOT NULL,
  flags INTEGER NOT NULL, worker_mode TEXT NOT NULL, on_ac INTEGER, network TEXT, os_build TEXT, status TEXT NOT NULL, phase TEXT, code INTEGER,
  activation_us REAL, initialization_us REAL, construction_us REAL, items INTEGER, deadline_ms INTEGER NOT NULL,
  experiment_id INTEGER REFERENCES experiment(id) ON DELETE SET NULL, role TEXT) STRICT;
CREATE INDEX probe_started ON probe(started_utc);
";

fn device_id(salt: &str, identity: Option<&str>, unknown: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt);
    match identity {
        Some(name) => h.update(name),
        // Reports that do not say which PC they came from never match each other.
        None => h.update(unknown),
    }
    h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?)
    }
    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut db: Connection) -> Result<Self> {
        // secure_delete overwrites removed rows, and a rollback journal leaves no long-lived side file.
        db.execute_batch("PRAGMA secure_delete=ON; PRAGMA foreign_keys=ON;")?;
        db.query_row("PRAGMA journal_mode=DELETE", [], |_| Ok(()))?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(Error::NewerSchema(version));
        }
        if version == 0 {
            let tx = db.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.execute("INSERT INTO meta VALUES('salt', hex(randomblob(16)))", [])?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(Self { db })
    }

    fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db.query_row("SELECT value FROM meta WHERE key=?", [key], |r| r.get(0)).optional()?)
    }

    pub fn retention_days(&self) -> Result<i64> {
        Ok(self.meta("retention")?.and_then(|v| v.parse().ok()).filter(|d| RETENTION_CHOICES.contains(d)).unwrap_or(DEFAULT_RETENTION))
    }
    pub fn set_retention(&mut self, days: i64, now_utc: i64) -> Result<()> {
        if !RETENTION_CHOICES.contains(&days) {
            return Err(Error::Invalid("Choose 7, 30 or 90 days."));
        }
        self.db.execute("INSERT INTO meta VALUES('retention', ?1) ON CONFLICT(key) DO UPDATE SET value=?1", [days.to_string()])?;
        self.purge(now_utc)
    }
    pub fn purge(&mut self, now_utc: i64) -> Result<()> {
        let limit = now_utc - self.retention_days()? * DAY_MS;
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM night WHERE resume_utc < ?", [limit])?;
        tx.execute("DELETE FROM probe WHERE started_utc < ?", [limit])?;
        tx.execute("DELETE FROM experiment WHERE created_utc < ?1 AND id NOT IN (SELECT experiment_id FROM probe WHERE experiment_id IS NOT NULL)", [limit])?;
        tx.commit()?;
        Ok(())
    }

    /// Stores the nights found in a report. `now_utc` is `None` for sample data, which has no retention.
    pub fn add_report(&mut self, report: &Report, now_utc: Option<i64>) -> Result<Added> {
        let salt = self.meta("salt")?.unwrap_or_default();
        let limit = match now_utc {
            Some(now) => now - self.retention_days()? * DAY_MS,
            None => i64::MIN,
        };
        let unknown: String = self.db.query_row("SELECT hex(randomblob(8))", [], |r| r.get(0))?;
        let device = device_id(&salt, report.device_identity.as_deref(), &unknown);
        let nights = build_nights(&report.intervals, &device, report.os_build.as_deref());
        let mut out = Added { nights_found: nights.len(), ..Added::default() };
        let mut report_ids = BTreeSet::new();
        let tx = self.db.transaction()?;
        for night in &nights {
            if night.resume_utc < limit {
                out.too_old += 1;
                continue;
            }
            // A report can start in the middle of a night. The longest version of the same night wins.
            let overlapping: Vec<(i64, i64)> = tx
                .prepare_cached("SELECT id, resume_utc - start_utc FROM night WHERE device=?1 AND start_utc < ?3 AND resume_utc > ?2")?
                .query_map(params![device, night.start_utc, night.resume_utc], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            if let Some((id, _)) = overlapping.iter().find(|(_, length)| *length >= night.duration_ms()) {
                out.already_known += 1;
                report_ids.insert(*id);
                continue;
            }
            // Reuse the id so experiments pinned to this night stay pinned.
            let keep = overlapping.first().map(|(id, _)| *id);
            for (id, _) in overlapping.iter().skip(1) {
                // These are parts of the same night, so a retest pinned to one of them moves to the night that stays.
                tx.execute("UPDATE experiment SET baseline_case=?1 WHERE baseline_case=?2", params![keep, id])?;
                tx.execute("DELETE FROM night WHERE id=?", [id])?;
                report_ids.remove(id);
            }
            report_ids.insert(insert_night(&tx, night, keep)?);
            out.added += 1;
        }
        // Re-read surviving rows so main_sleep sees final stored durations and never returns a deleted id.
        let mut stored = Vec::with_capacity(report_ids.len());
        let mut fetch = tx.prepare_cached("SELECT * FROM night WHERE id=?")?;
        for id in report_ids {
            if let Some(night) = fetch.query_row([id], read_night).optional()? {
                stored.push(night);
            }
        }
        drop(fetch);
        out.latest_case = main_sleep(&stored).map(|n| n.id);
        tx.commit()?;
        Ok(out)
    }

    /// Newest first, with intervals.
    pub fn nights(&self) -> Result<Vec<Night>> {
        let mut nights: Vec<Night> = self
            .db
            .prepare_cached("SELECT * FROM night ORDER BY resume_utc DESC, id DESC")?
            .query_map([], read_night)?
            .collect::<rusqlite::Result<_>>()?;
        if nights.is_empty() {
            return Ok(nights);
        }
        let night_pos: HashMap<i64, usize> = nights.iter().enumerate().map(|(idx, n)| (n.id, idx)).collect();
        let mut interval_pos: HashMap<i64, (usize, usize)> = HashMap::new();
        {
            let mut stmt = self.db.prepare_cached("SELECT * FROM interval ORDER BY night_id, start_utc, id")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>("night_id")?, read_interval(r)?)))?;
            for row in rows {
                let (night_id, (interval_id, interval)) = row?;
                if let Some(&ni) = night_pos.get(&night_id) {
                    let ii = nights[ni].intervals.len();
                    nights[ni].intervals.push(interval);
                    interval_pos.insert(interval_id, (ni, ii));
                }
            }
        }
        if !interval_pos.is_empty() {
            let mut stmt = self.db.prepare_cached("SELECT interval_id, name, kind, active_percent, active_ms FROM activity ORDER BY interval_id, rowid")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    Activity { name: r.get(1)?, kind: r.get(2)?, active_percent: r.get(3)?, active_ms: r.get(4)? },
                ))
            })?;
            for row in rows {
                let (interval_id, activity) = row?;
                if let Some(&(ni, ii)) = interval_pos.get(&interval_id) {
                    nights[ni].intervals[ii].activities.push(activity);
                }
            }
        }
        Ok(nights)
    }

    /// Newest first.
    pub fn probes(&self) -> Result<Vec<Probe>> {
        Ok(self.db.prepare_cached("SELECT * FROM probe ORDER BY started_utc DESC, id DESC")?.query_map([], read_probe)?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn add_probe(&mut self, p: &Probe) -> Result<i64> {
        self.db.execute(
            "INSERT INTO probe(started_utc,offset_min,resume_utc,handler_id,handler_name,handler_company,handler_version,controlled,arch,fixture,flags,worker_mode,
             on_ac,network,os_build,status,phase,code,activation_us,initialization_us,construction_us,items,deadline_ms,experiment_id,role)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                p.started_utc, p.offset_min, p.resume_utc, p.handler_id, p.handler_name, p.handler_company, p.handler_version, p.controlled, p.arch, p.fixture,
                p.flags, p.worker_mode, p.on_ac, p.network, p.os_build, p.status, p.phase, p.code, p.activation_us, p.initialization_us, p.construction_us,
                p.items, p.deadline_ms, p.experiment_id, p.role
            ],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn experiments(&self) -> Result<Vec<Experiment>> {
        let read = |r: &Row| {
            Ok(Experiment {
                id: r.get("id")?,
                created_utc: r.get("created_utc")?,
                kind: r.get("kind")?,
                changed: r.get("changed")?,
                note: r.get("note")?,
                handler_id: r.get("handler_id")?,
                handler_name: r.get("handler_name")?,
                fixture: r.get("fixture")?,
                baseline_case: r.get("baseline_case")?,
                state: r.get("state")?,
                reason: r.get("reason")?,
            })
        };
        Ok(self.db.prepare_cached("SELECT * FROM experiment ORDER BY created_utc DESC, id DESC")?.query_map([], read)?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn add_experiment(&mut self, e: &Experiment) -> Result<i64> {
        self.db.execute(
            "INSERT INTO experiment(created_utc,kind,changed,note,handler_id,handler_name,fixture,baseline_case,state,reason) VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![e.created_utc, e.kind, e.changed, e.note, e.handler_id, e.handler_name, e.fixture, e.baseline_case, e.state, e.reason],
        )?;
        Ok(self.db.last_insert_rowid())
    }
    pub fn set_experiment_state(&mut self, id: i64, state: &str, reason: Option<&str>) -> Result<()> {
        self.db.execute("UPDATE experiment SET state=?2, reason=?3 WHERE id=?1", params![id, state, reason])?;
        Ok(())
    }
    /// A sleep test cannot survive an app restart: Daybreak did not see what happened in between.
    pub fn close_stale_tests(&mut self) -> Result<usize> {
        Ok(self.db.execute("UPDATE experiment SET state='unpaired', reason='app_restarted' WHERE state='armed'", [])?)
    }

    pub fn delete_night(&mut self, id: i64, probe_ids: &[i64]) -> Result<()> {
        let tx = self.db.transaction()?;
        for probe in probe_ids {
            tx.execute("DELETE FROM probe WHERE id=?", [probe])?;
        }
        tx.execute("DELETE FROM night WHERE id=?", [id])?;
        tx.commit()?;
        Ok(())
    }
    pub fn delete_probe(&mut self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM probe WHERE id=?", [id])?;
        Ok(())
    }
    pub fn delete_experiment(&mut self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM experiment WHERE id=?", [id])?;
        Ok(())
    }
    /// Removes every record and the salt, so ids from before cannot be matched with ids from after.
    pub fn clear_all(&mut self) -> Result<()> {
        self.db.execute_batch(
            "BEGIN; DELETE FROM probe; DELETE FROM experiment; DELETE FROM night; DELETE FROM sqlite_sequence;
             UPDATE meta SET value=hex(randomblob(16)) WHERE key='salt'; COMMIT; VACUUM;",
        )?;
        Ok(())
    }
}

fn insert_night(db: &Connection, n: &Night, keep: Option<i64>) -> Result<i64> {
    if let Some(id) = keep {
        db.execute("DELETE FROM interval WHERE night_id=?", [id])?;
    }
    db.execute(
        "INSERT INTO night VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
         ON CONFLICT(id) DO UPDATE SET start_utc=?3,resume_utc=?4,offset_min=?5,power_source=?6,power_mode=?7,start_pct=?8,end_pct=?9,drop_mwh=?10,
           battery_changed=?11,os_build=?12,session_definition=?13,algorithm=?14,source=?15",
        params![
            keep, n.device, n.start_utc, n.resume_utc, n.offset_min, n.power_source.as_str(), n.power_mode, n.start_pct, n.end_pct, n.drop_mwh,
            n.battery_changed, n.os_build, n.session_definition, case_engine::ALGORITHM_VERSION, "sleepstudy-xml"
        ],
    )?;
    let id = keep.unwrap_or_else(|| db.last_insert_rowid());
    for i in &n.intervals {
        db.prepare_cached("INSERT INTO interval VALUES(NULL,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?.execute(params![
            id, i.start_utc, i.end_utc, i.offset_min, i.state.as_str(), i.source, i.on_ac, i.start_pct, i.end_pct, i.drop_mwh, i.battery_changed,
            i.sw_low_power_pct, i.hw_low_power_pct, i.entry_reason, i.exit_reason
        ])?;
        let interval_id = db.last_insert_rowid();
        for a in &i.activities {
            db.prepare_cached("INSERT INTO activity VALUES(?,?,?,?,?)")?.execute(params![interval_id, a.name, a.kind, a.active_percent, a.active_ms])?;
        }
    }
    Ok(id)
}

fn read_night(r: &Row) -> rusqlite::Result<Night> {
    Ok(Night {
        id: r.get("id")?,
        device: r.get("device")?,
        start_utc: r.get("start_utc")?,
        resume_utc: r.get("resume_utc")?,
        offset_min: r.get("offset_min")?,
        power_source: PowerSource::parse(&r.get::<_, String>("power_source")?),
        power_mode: r.get("power_mode")?,
        start_pct: r.get("start_pct")?,
        end_pct: r.get("end_pct")?,
        drop_mwh: r.get("drop_mwh")?,
        battery_changed: r.get("battery_changed")?,
        os_build: r.get("os_build")?,
        session_definition: r.get("session_definition")?,
        intervals: vec![],
    })
}
fn read_interval(r: &Row) -> rusqlite::Result<(i64, Interval)> {
    Ok((
        r.get("id")?,
        Interval {
            start_utc: r.get("start_utc")?,
            end_utc: r.get("end_utc")?,
            offset_min: r.get("offset_min")?,
            state: State::parse(&r.get::<_, String>("state")?),
            source: r.get("source")?,
            on_ac: r.get("on_ac")?,
            start_pct: r.get("start_pct")?,
            end_pct: r.get("end_pct")?,
            drop_mwh: r.get("drop_mwh")?,
            battery_changed: r.get("battery_changed")?,
            sw_low_power_pct: r.get("sw_low_power_pct")?,
            hw_low_power_pct: r.get("hw_low_power_pct")?,
            entry_reason: r.get("entry_reason")?,
            exit_reason: r.get("exit_reason")?,
            activities: vec![],
        },
    ))
}
fn read_probe(r: &Row) -> rusqlite::Result<Probe> {
    Ok(Probe {
        id: r.get("id")?,
        started_utc: r.get("started_utc")?,
        offset_min: r.get("offset_min")?,
        resume_utc: r.get("resume_utc")?,
        handler_id: r.get("handler_id")?,
        handler_name: r.get("handler_name")?,
        handler_company: r.get("handler_company")?,
        handler_version: r.get("handler_version")?,
        controlled: r.get("controlled")?,
        arch: r.get("arch")?,
        fixture: r.get("fixture")?,
        flags: r.get("flags")?,
        worker_mode: r.get("worker_mode")?,
        on_ac: r.get("on_ac")?,
        network: r.get("network")?,
        os_build: r.get("os_build")?,
        status: r.get("status")?,
        phase: r.get("phase")?,
        code: r.get("code")?,
        activation_us: r.get("activation_us")?,
        initialization_us: r.get("initialization_us")?,
        construction_us: r.get("construction_us")?,
        items: r.get("items")?,
        deadline_ms: r.get("deadline_ms")?,
        experiment_id: r.get("experiment_id")?,
        role: r.get("role")?,
    })
}
