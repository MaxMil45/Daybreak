//! Exercises the whole back end with the built-in test handler and invented clock times.

use case_engine::schedule::Now;
use session::*;
use std::path::PathBuf;
use std::sync::Arc;

/// The worker is built by `cargo build --workspace`, next to this test's own profile folder.
fn worker() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe.ancestors().nth(2).unwrap().join("daybreak-worker.exe");
    assert!(path.exists(), "run `cargo build --workspace` first");
    path
}
fn open(dir: &tempfile::TempDir) -> Session {
    Session::open(dir.path(), worker()).unwrap()
}
fn request(id: &str) -> ProbeRequest {
    ProbeRequest { handler_id: id.into(), extension: ".txt".into(), consent: None, experiment_id: None, role: None }
}
const WALL: i64 = 1_900_000_000_000;
fn at(ms: i64) -> Now {
    Now { wall_ms: WALL + ms, mono_ms: ms, unlocked: true, visible: true }
}

#[test]
fn registered_handlers_need_consent_and_only_listed_things_can_run() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir);
    // Refused before any worker starts, so no installed handler is loaded here.
    if let Some(h) = s.handlers(".txt").unwrap().into_iter().find(|h| !h.controlled && h.unsupported.is_none()) {
        assert!(s.run_probe(request(&h.id)).unwrap_err().contains("Confirm"));
        assert!(s.run_probe(ProbeRequest { consent: Some("yes".into()), ..request(&h.id) }).unwrap_err().contains("Confirm"));
        assert!(s.arm(&h.id, ".txt", None).unwrap_err().contains("Confirm"));
    }
    assert!(s.run_probe(request("registered:00000000-0000-0000-0000-000000000000")).is_err());
    assert!(s.run_probe(ProbeRequest { extension: "..\\..\\x.exe".into(), ..request("controlled:1") }).is_err());
    assert!(s.handlers("\\").is_err());
    assert!(s.history(Workspace::Real).unwrap().loose.is_empty());
}

#[test]
fn a_manual_test_is_stored_apart_from_the_sample() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir);
    let p = s.run_probe(request("controlled:1")).unwrap();
    assert_eq!(p.probe.status, "completed");
    assert!(p.total_us.unwrap() >= 70_000.0);
    assert_eq!(p.since_resume_ms, None);
    assert_eq!(s.history(Workspace::Real).unwrap().loose.len(), 1);
    assert!(s.history(Workspace::Sample).unwrap().loose.is_empty());
    assert!(s.morning(Workspace::Real, None).unwrap().is_none());
    assert!(s.morning(Workspace::Sample, None).unwrap().is_some());
    s.clear_all().unwrap();
    assert!(s.history(Workspace::Real).unwrap().loose.is_empty());
    assert!(s.morning(Workspace::Sample, None).unwrap().is_some());
}

#[test]
fn a_wake_pair_runs_twice_and_is_stored_with_the_seen_resume() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir);
    s.arm("controlled:1", ".pdf", None).unwrap();
    assert!(s.arm("controlled:1", ".pdf", None).is_err());
    s.on_suspend();
    s.on_resume_at(WALL, 0);
    assert!(!s.tick_at(at(30_000)));
    assert!(s.tick_at(at(60_500)));
    assert!(!s.tick_at(at(300_000)));
    assert!(s.tick_at(at(660_500)));
    let e = &s.experiments(Workspace::Real).unwrap()[0];
    assert_eq!((e.experiment.state.as_str(), e.before.len(), e.after.len()), ("complete", 1, 1));
    assert_eq!(e.before[0].probe.resume_utc, Some(WALL));
    assert!(s.capabilities().unwrap().armed.is_none());
}

#[test]
fn a_second_sleep_or_restart_leaves_the_pair_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir);
    s.arm("controlled:1", ".pdf", None).unwrap();
    s.on_suspend();
    s.on_resume_at(WALL, 0);
    s.tick_at(at(60_500));
    s.on_suspend();
    assert_eq!(s.experiments(Workspace::Real).unwrap()[0].experiment.reason.as_deref(), Some("slept_again"));
    s.arm("controlled:1", ".pdf", None).unwrap();
    drop(s);
    assert_eq!(open(&dir).experiments(Workspace::Real).unwrap()[0].experiment.reason.as_deref(), Some("app_restarted"));
}

#[test]
fn cancelling_a_hanging_wake_test_stops_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = Arc::new(open(&dir));
    s.arm("controlled:6", ".txt", None).unwrap();
    s.on_suspend();
    s.on_resume_at(WALL, 0);
    let other = s.clone();
    let tick = std::thread::spawn(move || other.tick_at(at(60_500)));
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert!(s.capabilities().unwrap().testing);
    assert!(s.run_probe(request("controlled:1")).unwrap_err().contains("still running"));
    s.disarm().unwrap();
    assert!(tick.join().unwrap());
    let e = &s.experiments(Workspace::Real).unwrap()[0];
    assert_eq!((e.experiment.reason.as_deref(), e.before[0].probe.status.as_str()), (Some("cancelled"), "cancelled"));
}

#[test]
fn a_change_retest_collects_matching_runs() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir);
    let new = |kind: &str, changed: &str| NewExperiment { kind: kind.into(), changed: changed.into(), note: "n".into(), handler_id: Some("controlled:1".into()), extension: Some(".txt".into()), baseline_case: None };
    assert!(s.create_experiment(new("change", "bogus")).is_err());
    assert!(s.create_experiment(new("night", "nothing")).is_err());
    let id = s.create_experiment(new("change", "nothing")).unwrap();
    for role in ["before", "after"] {
        for _ in 0..3 {
            s.run_probe(ProbeRequest { experiment_id: Some(id), role: Some(role.into()), ..request("controlled:1") }).unwrap();
        }
    }
    assert!(s.run_probe(ProbeRequest { experiment_id: Some(id), role: Some("before".into()), ..request("controlled:2") }).is_err());
    let e = &s.experiments(Workspace::Real).unwrap()[0];
    let r = e.result.as_ref().unwrap();
    assert_eq!((r.summary.pairs, e.before.len(), e.after.len()), (3, 3, 3), "{:?}", r.excluded);
}

#[test]
fn import_delete_and_export_work_on_real_records() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir);
    assert!(s.import(b"<html>").is_err());
    let start = chrono::Utc::now().naive_utc() - chrono::Duration::hours(9);
    let xml = format!(
        r#"<SleepStudy xmlns="{}"><SystemInformation><ComputerName>HIDDEN-PC</ComputerName></SystemInformation><ScenarioInstances><OsStateInstance Type="Sleep" TimeStamp="{t}Z" LocalTimestamp="{t}" Duration="288000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="48000" EntryFullCapacity="60000" ExitRemainingCapacity="45000" ExitFullCapacity="60000"/></ScenarioInstances></SleepStudy>"#,
        sleep_import::NAMESPACE,
        t = start.format("%Y-%m-%dT%H:%M:%S")
    );
    let id = s.import(xml.as_bytes()).unwrap().added.latest_case.unwrap();
    s.run_probe(request("controlled:1")).unwrap();
    let m = s.morning(Workspace::Real, None).unwrap().unwrap();
    assert_eq!((m.sleep.value.as_str(), m.probes.len()), ("−5 pts", 1));
    let text = s.export(Workspace::Real, id, true).unwrap();
    assert!(!text.contains("HIDDEN-PC") && !text.contains("Sample data"));
    for word in pc::private_words() {
        assert!(!text.to_lowercase().contains(&word.to_lowercase()), "a private name leaked");
    }
    s.delete_case(id).unwrap();
    assert!(s.morning(Workspace::Real, None).unwrap().is_none());
    assert!(s.history(Workspace::Real).unwrap().loose.is_empty());
}
