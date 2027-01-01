#![cfg(windows)]
//! The rules behind every button. The webview can only name a workspace, a listed handler and a bundled file type.

pub mod capture;
pub mod pc;
pub mod standby;

use case_engine::schedule::{Action, Now, Phase, Stop};
use casebook::{export, history, morning, place, retest, sample, PLACES};
use menu_worker::discovery::{self, Handler};
use menu_worker::watchdog::{self, Status, WORKER_MODE};
use serde::{Deserialize, Serialize};
use standby::StandbyExit;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use store::{Added, Experiment, Probe, Store};

pub type Res<T> = Result<T, String>;
const DEADLINE: Duration = Duration::from_secs(10);
const MORNING_MS: i64 = 12 * 3_600_000;
/// Two notices this close together are about the same wake.
const SAME_WAKE_MS: i64 = 5_000;
const DATABASE: &str = "daybreak.db";
pub const FILES: [(&str, &str, &[u8]); 4] = [
    (".txt", "Text file", include_bytes!("../../../fixtures/files/sample.txt")),
    (".pdf", "PDF", include_bytes!("../../../fixtures/files/sample.pdf")),
    (".png", "PNG image", include_bytes!("../../../fixtures/files/sample.png")),
    (".zip", "ZIP archive", include_bytes!("../../../fixtures/files/sample.zip")),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Workspace {
    Real,
    Sample,
}

struct Armed {
    experiment: i64,
    handler: Handler,
    extension: String,
    phase: Phase,
    armed_ms: i64,
}

pub struct Session {
    real: Mutex<Store>,
    sample: Mutex<Store>,
    /// Held while a worker runs, so there is never more than one.
    running: Mutex<()>,
    cancel: AtomicBool,
    armed: Mutex<Option<Armed>>,
    last_resume: Mutex<Option<i64>>,
    /// The last wake read from the Windows log.
    last_standby_exit: Mutex<Option<i64>>,
    /// Held while Windows makes a report.
    capturing: Mutex<()>,
    data_dir: PathBuf,
    files: PathBuf,
    worker: PathBuf,
    started: Instant,
}

#[derive(Serialize)]
pub struct Capabilities {
    pub version: &'static str,
    pub elevated: bool,
    pub worker_ready: bool,
    pub has_battery: Option<bool>,
    pub modern_standby: Option<bool>,
    pub retention_days: i64,
    pub file_types: Vec<(&'static str, &'static str)>,
    pub changes: Vec<(&'static str, &'static str)>,
    pub armed: Option<ArmedView>,
    pub testing: bool,
}
#[derive(Serialize)]
pub struct ArmedView {
    pub experiment_id: i64,
    pub handler_name: String,
    pub phase: Phase,
}

#[derive(Serialize)]
pub struct Imported {
    #[serde(flatten)]
    pub added: Added,
    pub skipped: usize,
    pub warnings: Vec<String>,
    pub modern_standby: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ProbeRequest {
    pub handler_id: String,
    pub extension: String,
    /// Must repeat the handler id for anything other than the built-in test handler.
    pub consent: Option<String>,
    pub experiment_id: Option<i64>,
    pub role: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct NewExperiment {
    pub kind: String,
    pub changed: String,
    pub note: String,
    pub handler_id: Option<String>,
    pub extension: Option<String>,
    pub baseline_case: Option<i64>,
}

/// Why the stored data could not be opened.
#[derive(Debug)]
pub enum OpenError {
    /// The file is unreadable. `set_aside` keeps it and makes room for a new one.
    Damaged,
    Other(String),
}
impl From<store::Error> for OpenError {
    fn from(e: store::Error) -> Self {
        if e.is_damaged() { Self::Damaged } else { Self::Other(e.to_string()) }
    }
}

/// Renames a damaged database, and returns its new name. Nothing is deleted.
pub fn set_aside(data_dir: &Path) -> Res<String> {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H%M%S");
    let name = (1..)
        .map(|n| if n == 1 { format!("daybreak damaged {stamp}.db") } else { format!("daybreak damaged {stamp} {n}.db") })
        .find(|n| !data_dir.join(n).exists())
        .unwrap_or_default();
    let journal = |db: &str| data_dir.join(format!("{db}-journal"));
    // The journal goes first: left behind, SQLite would play it into the new database.
    let had_journal = journal(DATABASE).exists();
    let failed = |_| "The damaged file could not be renamed. Another program may be using it.".to_string();
    if had_journal {
        std::fs::rename(journal(DATABASE), journal(&name)).map_err(failed)?;
    }
    std::fs::rename(data_dir.join(DATABASE), data_dir.join(&name)).map_err(|e| {
        if had_journal {
            let _ = std::fs::rename(journal(&name), journal(DATABASE));
        }
        failed(e)
    })?;
    Ok(name)
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn now_utc() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn offset_min() -> i32 {
    chrono::Local::now().offset().local_minus_utc() / 60
}
fn stop_name(s: Stop) -> &'static str {
    match s {
        Stop::MissedWindow => "missed_window",
        Stop::DesktopLocked => "desktop_locked",
        Stop::WindowHidden => "window_hidden",
        Stop::SleptAgain => "slept_again",
        Stop::ClockChanged => "clock_changed",
        Stop::Cancelled => "cancelled",
        Stop::AppRestarted => "app_restarted",
        Stop::ProbeNotUsable => "probe_not_usable",
    }
}

impl Session {
    pub fn open(data_dir: &Path, worker: PathBuf) -> Result<Self, OpenError> {
        std::fs::create_dir_all(data_dir).map_err(|_| OpenError::Other("Daybreak could not create its data folder.".into()))?;
        capture::clean(data_dir);
        let mut real = Store::open(&data_dir.join(DATABASE))?;
        real.close_stale_tests()?;
        real.purge(now_utc())?;
        Ok(Self {
            real: Mutex::new(real),
            sample: Mutex::new(sample::store()?),
            running: Mutex::new(()),
            cancel: AtomicBool::new(false),
            armed: Mutex::new(None),
            last_resume: Mutex::new(None),
            last_standby_exit: Mutex::new(None),
            capturing: Mutex::new(()),
            data_dir: data_dir.to_owned(),
            files: data_dir.join("test-files"),
            worker,
            started: Instant::now(),
        })
    }

    fn store(&self, w: Workspace) -> MutexGuard<'_, Store> {
        locked(match w {
            Workspace::Real => &self.real,
            Workspace::Sample => &self.sample,
        })
    }

    pub fn capabilities(&self) -> Res<Capabilities> {
        Ok(Capabilities {
            version: env!("CARGO_PKG_VERSION"),
            elevated: menu_worker::system::is_elevated(),
            worker_ready: self.worker.exists() && self.worker.with_file_name("daybreak_test_handler.dll").exists(),
            has_battery: pc::has_battery(),
            modern_standby: pc::modern_standby(),
            retention_days: self.store(Workspace::Real).retention_days().map_err(text)?,
            file_types: FILES.iter().map(|f| (f.0, f.1)).chain(PLACES).collect(),
            changes: retest::CHANGES.iter().map(|c| (c.0, c.1)).collect(),
            armed: locked(&self.armed).as_ref().filter(|a| !a.phase.is_final()).map(|a| ArmedView { experiment_id: a.experiment, handler_name: a.handler.name.clone(), phase: a.phase }),
            testing: self.running.try_lock().is_err(),
        })
    }

    // ---- reading ----
    pub fn morning(&self, w: Workspace, case_id: Option<i64>) -> Res<Option<morning::Morning>> {
        morning::load(&self.store(w), case_id).map_err(text)
    }
    pub fn history(&self, w: Workspace) -> Res<history::History> {
        history::load(&self.store(w)).map_err(text)
    }
    pub fn experiments(&self, w: Workspace) -> Res<Vec<retest::ExperimentView>> {
        retest::list(&self.store(w), offset_min()).map_err(text)
    }
    pub fn compare_cases(&self, w: Workspace, a: i64, b: i64) -> Res<retest::CaseComparison> {
        retest::compare_cases(&self.store(w), a, b).map_err(text)?.ok_or_else(|| "One of these nights is no longer stored.".into())
    }
    pub fn compare_probes(&self, w: Workspace, a: i64, b: i64) -> Res<retest::PairsView> {
        retest::compare_probes(&self.store(w), a, b).map_err(text)?.map(|v| v.0).ok_or_else(|| "One of these tests is no longer stored.".into())
    }
    pub fn export(&self, w: Workspace, case_id: i64, activity_names: bool) -> Res<String> {
        let m = self.morning(w, Some(case_id))?.ok_or("This night is no longer stored.")?;
        Ok(export::markdown(&m, &export::Options { sample: w == Workspace::Sample, activity_names, private_words: &pc::private_words() }))
    }
    pub fn handlers(&self, extension: &str) -> Res<Vec<Handler>> {
        known_type(extension)?;
        Ok(discovery::list(extension))
    }

    // ---- changing real records ----
    pub fn import(&self, bytes: &[u8]) -> Res<Imported> {
        let report = sleep_import::parse(bytes).map_err(text)?;
        let added = self.store(Workspace::Real).add_report(&report, Some(now_utc())).map_err(text)?;
        Ok(Imported { added, skipped: report.skipped, warnings: report.warnings, modern_standby: report.modern_standby })
    }
    /// Has Windows make a report and imports it. `None` when the person said no to the Windows prompt.
    pub fn capture(&self, owner: isize) -> Res<Option<Imported>> {
        let Ok(_capturing) = self.capturing.try_lock() else { return Err("Windows is already making a report.".into()) };
        capture::report(&self.data_dir, owner)?.map(|bytes| self.import(&bytes)).transpose()
    }
    pub fn delete_case(&self, id: i64) -> Res<()> {
        let mut store = self.store(Workspace::Real);
        let (nights, probes) = (store.nights().map_err(text)?, store.probes().map_err(text)?);
        let night = nights.iter().find(|n| n.id == id).ok_or("This night is no longer stored.")?;
        let ids: Vec<i64> = morning::probes_for(night, &nights, &probes).iter().map(|p| p.id).collect();
        store.delete_night(id, &ids).map_err(text)
    }
    pub fn delete_probe(&self, id: i64) -> Res<()> {
        self.store(Workspace::Real).delete_probe(id).map_err(text)
    }
    pub fn delete_experiment(&self, id: i64) -> Res<()> {
        if locked(&self.armed).as_ref().is_some_and(|a| a.experiment == id) {
            self.disarm()?;
        }
        self.store(Workspace::Real).delete_experiment(id).map_err(text)
    }
    pub fn clear_all(&self) -> Res<()> {
        self.cancel_probe();
        // Wait for a running test, so its result cannot be written after everything was cleared.
        let _running = locked(&self.running);
        *locked(&self.armed) = None;
        self.store(Workspace::Real).clear_all().map_err(text)?;
        let _ = std::fs::remove_dir_all(&self.files);
        Ok(())
    }
    pub fn set_retention(&self, days: i64) -> Res<()> {
        self.store(Workspace::Real).set_retention(days, now_utc()).map_err(text)
    }

    pub fn create_experiment(&self, new: NewExperiment) -> Res<i64> {
        let mut e = Experiment {
            id: 0,
            created_utc: now_utc(),
            kind: new.kind,
            changed: new.changed,
            note: new.note.chars().filter(|c| !c.is_control()).take(200).collect(),
            handler_id: None,
            handler_name: None,
            fixture: None,
            baseline_case: None,
            state: "open".into(),
            reason: None,
        };
        if !retest::CHANGES.iter().any(|c| c.0 == e.changed) {
            return Err("Choose what you are changing.".into());
        }
        match e.kind.as_str() {
            "change" => {
                let extension = new.extension.unwrap_or_default();
                let handler = find(&new.handler_id.unwrap_or_default(), &extension)?;
                (e.handler_id, e.handler_name, e.fixture) = (Some(handler.id), Some(handler.name), Some(extension));
            }
            "night" => {
                let id = new.baseline_case.ok_or("Choose a night to compare with.")?;
                let nights = self.store(Workspace::Real).nights().map_err(text)?;
                let night = nights.iter().find(|n| n.id == id).ok_or("This night is no longer stored.")?;
                if case_engine::nights::unusable(night).is_some() {
                    return Err("This night has no usable drain figure, so later nights could not be compared with it.".into());
                }
                e.baseline_case = Some(id);
            }
            _ => return Err("Unknown kind of test.".into()),
        }
        self.store(Workspace::Real).add_experiment(&e).map_err(text)
    }

    // ---- menu tests ----
    pub fn cancel_probe(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn run_probe(&self, r: ProbeRequest) -> Res<morning::ProbeView> {
        let handler = find(&r.handler_id, &r.extension)?;
        check_consent(&handler, r.consent.as_deref())?;
        if let Some(id) = r.experiment_id {
            let experiments = self.store(Workspace::Real).experiments().map_err(text)?;
            let e = experiments.iter().find(|e| e.id == id && e.kind == "change").ok_or("This retest is no longer stored.")?;
            if e.handler_id.as_deref() != Some(&handler.id) || e.fixture.as_deref() != Some(&r.extension) || !matches!(r.role.as_deref(), Some("before" | "after")) {
                return Err("This run does not match the retest.".into());
            }
        }
        let last = *locked(&self.last_resume);
        let resume = last.filter(|r| (0..=MORNING_MS).contains(&(now_utc() - r)));
        let p = self.measure(&handler, &r.extension, resume, r.experiment_id, r.role.filter(|_| r.experiment_id.is_some()))?;
        Ok(morning::probe_view(&p, None))
    }

    fn measure(&self, handler: &Handler, extension: &str, resume_utc: Option<i64>, experiment_id: Option<i64>, role: Option<String>) -> Res<Probe> {
        let Ok(_running) = self.running.try_lock() else { return Err("Another menu test is still running.".into()) };
        self.cancel.store(false, Ordering::Relaxed);
        let file = self.target(extension)?;
        let flags = discovery::menu_flags(extension);
        let (started_utc, on_ac, network) = (now_utc(), pc::on_ac(), pc::network());
        let out = watchdog::run(
            &watchdog::Probe { worker: &self.worker, clsid: &handler.clsid, controlled: handler.controlled, file: &file, extension, flags, deadline: DEADLINE },
            &self.cancel,
        );
        let same = |a: &Option<bool>, b: Option<bool>| *a == b;
        let mut p = Probe {
            id: 0,
            started_utc,
            offset_min: offset_min(),
            resume_utc,
            handler_id: handler.id.clone(),
            handler_name: handler.name.clone(),
            handler_company: handler.company.clone(),
            handler_version: handler.version.clone(),
            controlled: handler.controlled,
            arch: handler.arch.clone(),
            fixture: extension.into(),
            flags,
            worker_mode: WORKER_MODE.into(),
            // A state that changed during the test is recorded as unknown, which makes the run unpairable.
            on_ac: on_ac.filter(|_| same(&on_ac, pc::on_ac())),
            network: network.clone().filter(|_| network == pc::network()),
            os_build: pc::os_build(),
            status: out.status.as_str().into(),
            phase: out.phase.filter(|_| out.status != Status::Completed).map(|p| p.as_str().into()),
            code: out.code,
            activation_us: out.activation_us,
            initialization_us: out.initialization_us,
            construction_us: out.construction_us,
            items: out.items,
            deadline_ms: out.deadline_ms as i64,
            experiment_id,
            role,
        };
        p.id = self.store(Workspace::Real).add_probe(&p).map_err(text)?;
        Ok(p)
    }

    /// What the menu is opened on: Daybreak's own file or folder, the Windows drive or the desktop.
    fn target(&self, extension: &str) -> Res<PathBuf> {
        match extension {
            "drive" => return Ok(format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())).into()),
            "desktop" => return Ok(PathBuf::new()), // the worker asks Windows for it
            "folder" | "folder-background" => {
                let path = self.files.join("Daybreak test folder");
                std::fs::create_dir_all(&path).map_err(|_| "Daybreak could not create its test folder.")?;
                return Ok(path);
            }
            _ => {}
        }
        // Rewritten before every run, in case a handler changed the last copy.
        let (_, _, bytes) = FILES.iter().find(|f| f.0 == extension).ok_or(UNKNOWN_TYPE)?;
        let path = self.files.join(format!("Daybreak test file{extension}"));
        std::fs::create_dir_all(&self.files).and_then(|_| std::fs::write(&path, bytes)).map_err(|_| "Daybreak could not write its test file.")?;
        Ok(path)
    }

    // ---- the pair after the next wake ----
    pub fn arm(&self, handler_id: &str, extension: &str, consent: Option<&str>) -> Res<i64> {
        let handler = find(handler_id, extension)?;
        check_consent(&handler, consent)?;
        if menu_worker::system::is_elevated() {
            return Err("Daybreak has administrator rights, so it will not run menu tests. Start it normally.".into());
        }
        let mut armed = locked(&self.armed);
        if armed.as_ref().is_some_and(|a| !a.phase.is_final()) {
            return Err("A test is already waiting for the next wake.".into());
        }
        let id = self
            .store(Workspace::Real)
            .add_experiment(&Experiment {
                id: 0,
                created_utc: now_utc(),
                kind: "resume_pair".into(),
                changed: "nothing".into(),
                note: String::new(),
                handler_id: Some(handler.id.clone()),
                handler_name: Some(handler.name.clone()),
                fixture: Some(extension.into()),
                baseline_case: None,
                state: "armed".into(),
                reason: None,
            })
            .map_err(text)?;
        *armed = Some(Armed { experiment: id, handler, extension: extension.into(), phase: Phase::Armed, armed_ms: now_utc() });
        Ok(id)
    }
    pub fn disarm(&self) -> Res<()> {
        let mut armed = locked(&self.armed);
        if let Some(a) = armed.as_mut() {
            if matches!(a.phase, Phase::Running { .. }) {
                self.cancel_probe();
            }
            a.phase.stop(Stop::Cancelled);
        }
        self.settle(&mut armed)
    }
    pub fn on_suspend(&self) {
        self.on_suspend_at(now_utc())
    }
    pub fn on_suspend_at(&self, wall_ms: i64) {
        // Windows can hold this message back until the PC is awake again. The log already described that sleep.
        if locked(&self.last_standby_exit).is_some_and(|exit| (0..=SAME_WAKE_MS).contains(&(wall_ms - exit))) {
            return;
        }
        *locked(&self.last_resume) = None;
        let mut armed = locked(&self.armed);
        if let Some(a) = armed.as_mut() {
            if matches!(a.phase, Phase::Running { .. }) {
                self.cancel_probe();
            }
            a.phase.on_suspend();
        }
        let _ = self.settle(&mut armed);
    }
    /// A Modern Standby session ended. Counts as a sleep and a wake, unless Windows already sent messages for them.
    pub fn on_standby_exit(&self, exit: StandbyExit) {
        self.on_standby_exit_at(exit, now_utc(), self.started.elapsed().as_millis() as i64)
    }
    pub fn on_standby_exit_at(&self, e: StandbyExit, wall_ms: i64, mono_ms: i64) {
        if !e.slept {
            return;
        }
        let exit = e.exit_ms.min(wall_ms);
        *locked(&self.last_standby_exit) = Some(exit);
        let previous = {
            let mut last = locked(&self.last_resume);
            if last.is_some_and(|r| exit <= r + SAME_WAKE_MS) {
                return;
            }
            last.replace(exit)
        };
        let mut armed = locked(&self.armed);
        // A late entry about a sleep from before the test was started says nothing about it.
        if let Some(a) = armed.as_mut().filter(|a| exit > a.armed_ms) {
            if matches!(a.phase, Phase::Running { .. }) {
                self.cancel_probe();
            }
            if previous.is_some_and(|r| e.entered_ms - r <= SAME_WAKE_MS) {
                a.phase.still_asleep();
            } else {
                a.phase.on_suspend();
            }
            a.phase.on_resume(exit, mono_ms - (wall_ms - exit));
        }
        let _ = self.settle(&mut armed);
    }
    pub fn on_resume(&self) {
        self.on_resume_at(now_utc(), self.started.elapsed().as_millis() as i64)
    }
    pub fn on_resume_at(&self, wall_ms: i64, mono_ms: i64) {
        locked(&self.last_resume).get_or_insert(wall_ms);
        if let Some(a) = locked(&self.armed).as_mut() {
            a.phase.on_resume(wall_ms, mono_ms);
        }
    }

    /// Called every second. Returns true when something the window shows has changed.
    pub fn tick(&self, visible: bool) -> bool {
        self.tick_at(Now { wall_ms: now_utc(), mono_ms: self.started.elapsed().as_millis() as i64, unlocked: pc::unlocked(), visible })
    }
    pub fn tick_at(&self, now: Now) -> bool {
        let mut armed = locked(&self.armed);
        let Some(a) = armed.as_mut() else { return false };
        let before = a.phase;
        if let Action::RunProbe { slot } = a.phase.on_tick(now) {
            let (experiment, handler, extension) = (a.experiment, a.handler.clone(), a.extension.clone());
            let resume = match a.phase {
                Phase::Running { resume_wall, .. } => Some(resume_wall),
                _ => None,
            };
            // Released while the worker runs, so sleep and cancel are still noticed.
            drop(armed);
            let done = self.measure(&handler, &extension, resume, Some(experiment), Some(retest::SLOT_ROLES[slot].into()));
            let usable = done.is_ok_and(|p| casebook::observation(&p).is_some());
            armed = locked(&self.armed);
            if let Some(a) = armed.as_mut().filter(|a| a.experiment == experiment) {
                a.phase.on_probe_done(usable);
            }
        }
        let changed = armed.as_ref().is_none_or(|a| a.phase != before);
        let _ = self.settle(&mut armed);
        changed
    }

    /// Writes a finished test to the database and forgets it.
    fn settle(&self, armed: &mut Option<Armed>) -> Res<()> {
        let Some(a) = armed.as_ref().filter(|a| a.phase.is_final()) else { return Ok(()) };
        let (state, reason) = match a.phase {
            Phase::Unpaired { reason } => ("unpaired", Some(stop_name(reason))),
            _ => ("complete", None),
        };
        self.store(Workspace::Real).set_experiment_state(a.experiment, state, reason).map_err(text)?;
        *armed = None;
        Ok(())
    }
}

const UNKNOWN_TYPE: &str = "Choose one of the listed places to right-click.";
fn known_type(extension: &str) -> Res<()> {
    let known = place(extension).is_some() || FILES.iter().any(|f| f.0 == extension);
    known.then_some(()).ok_or_else(|| UNKNOWN_TYPE.into())
}
/// Looks the handler up again each time, so only something Windows has registered right now can run.
fn find(id: &str, extension: &str) -> Res<Handler> {
    known_type(extension)?;
    let handler = discovery::list(extension).into_iter().find(|h| h.id == id).ok_or("This handler is not registered there.")?;
    match &handler.unsupported {
        Some(reason) => Err(reason.clone()),
        None => Ok(handler),
    }
}
fn check_consent(handler: &Handler, consent: Option<&str>) -> Res<()> {
    if handler.controlled || consent == Some(&handler.id) {
        Ok(())
    } else {
        Err("Confirm that you want to run this handler first.".into())
    }
}
