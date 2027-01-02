use sleep_import::parse;
use store::*;

const HOUR: i64 = 36_000_000_000;
fn report(pc: &str, start: &str, hours: i64) -> sleep_import::Report {
    parse(
        format!(
            r#"<SleepStudy xmlns="{}"><ReportInformation><ScanTime>2026-03-10T09:00:00Z</ScanTime><LocalScanTime>2026-03-10T09:00:00</LocalScanTime></ReportInformation>
<SystemInformation><ComputerName>{pc}</ComputerName><OSBuild>26300.1</OSBuild></SystemInformation><ScenarioInstances>
<OsStateInstance Type="Sleep" LocalTimestamp="{start}" Duration="{}" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="48000" EntryFullCapacity="60000" ExitRemainingCapacity="45000" ExitFullCapacity="60000">
<TopBlockers><TopBlocker Name="C:\Users\alice\tool.exe" Type="App" SegmentActiveTimePercent="4" ActiveTime="{HOUR}"/></TopBlockers></OsStateInstance>
</ScenarioInstances></SleepStudy>"#,
            sleep_import::NAMESPACE,
            hours * HOUR
        )
        .as_bytes(),
    )
    .unwrap()
}
const NOW: i64 = 1_773_133_200_000; // 2026-03-10T09:00Z

fn probe(started: i64) -> Probe {
    Probe {
        id: 0, started_utc: started, offset_min: 0, resume_utc: None, handler_id: "controlled:1".into(), handler_name: "Steady".into(), handler_company: None,
        handler_version: Some("1".into()), controlled: true, arch: "x64".into(), fixture: ".txt".into(), flags: 0, worker_mode: "m".into(), on_ac: Some(true),
        network: Some("offline".into()), os_build: None, status: "completed".into(), phase: None, code: None, activation_us: Some(1.5), initialization_us: Some(2.0),
        construction_us: Some(3.0), items: Some(2), deadline_ms: 10_000, experiment_id: None, role: None,
    }
}

#[test]
fn round_trips_and_does_not_duplicate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.db");
    let first = {
        let mut s = Store::open(&path).unwrap();
        let a = s.add_report(&report("SECRET-PC", "2026-03-09T23:00:00", 8), Some(NOW)).unwrap();
        assert_eq!((a.added, a.already_known), (1, 0));
        let again = s.add_report(&report("SECRET-PC", "2026-03-09T23:00:00", 8), Some(NOW)).unwrap();
        assert_eq!((again.added, again.already_known, again.latest_case), (0, 1, a.latest_case));
        s.nights().unwrap()
    };
    let mut s = Store::open(&path).unwrap();
    let nights = s.nights().unwrap();
    assert_eq!(nights, first);
    assert_eq!(nights[0].intervals[0].activities[0].name, "tool.exe");
    let id = s.add_probe(&probe(NOW)).unwrap();
    assert_eq!(s.probes().unwrap(), [Probe { id, ..probe(NOW) }]);
    drop(s);
    let raw = std::fs::read(&path).unwrap();
    for secret in ["SECRET-PC", "alice", "Users"] {
        assert!(!raw.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} was written to disk");
    }
}

#[test]
fn the_longer_version_of_a_night_wins_and_keeps_its_id() {
    let mut s = Store::in_memory().unwrap();
    let cut = s.add_report(&report("A", "2026-03-10T03:00:00", 4), Some(NOW)).unwrap();
    let full = s.add_report(&report("A", "2026-03-09T23:00:00", 8), Some(NOW)).unwrap();
    assert_eq!(cut.latest_case, full.latest_case);
    assert_eq!(s.nights().unwrap().len(), 1);
    assert_eq!(s.nights().unwrap()[0].hours(), 8.0);
    s.add_report(&report("A", "2026-03-10T03:00:00", 4), Some(NOW)).unwrap();
    assert_eq!(s.nights().unwrap()[0].hours(), 8.0);
    s.add_report(&report("B", "2026-03-09T23:00:00", 8), Some(NOW)).unwrap();
    let nights = s.nights().unwrap();
    assert_eq!(nights.len(), 2);
    assert_ne!(nights[0].device, nights[1].device);
}

#[test]
fn retention_delete_and_clear() {
    let day = 86_400_000;
    let mut s = Store::in_memory().unwrap();
    let old = s.add_report(&report("A", "2026-01-09T23:00:00", 8), Some(NOW)).unwrap();
    assert_eq!((old.added, old.too_old), (0, 1));
    let id = s.add_report(&report("A", "2026-03-09T23:00:00", 8), Some(NOW)).unwrap().latest_case.unwrap();
    let (p1, _p2) = (s.add_probe(&probe(NOW)).unwrap(), s.add_probe(&probe(NOW - 10 * day)).unwrap());
    s.set_retention(7, NOW).unwrap();
    assert_eq!(s.probes().unwrap().len(), 1);
    assert!(s.set_retention(9999, NOW).is_err());
    s.delete_night(id, &[p1]).unwrap();
    assert!(s.nights().unwrap().is_empty() && s.probes().unwrap().is_empty());
    s.add_probe(&probe(NOW)).unwrap();
    s.clear_all().unwrap();
    assert!(s.probes().unwrap().is_empty());
    assert_eq!(s.retention_days().unwrap(), 7);
}

#[test]
fn deleted_text_is_overwritten_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.db");
    let mut s = Store::open(&path).unwrap();
    let id = s.add_probe(&Probe { handler_name: "UNIQUEMARKER".into(), ..probe(NOW) }).unwrap();
    s.delete_probe(id).unwrap();
    drop(s);
    assert!(!std::fs::read(&path).unwrap().windows(12).any(|w| w == b"UNIQUEMARKER"));
}

#[test]
fn an_armed_test_does_not_survive_a_restart_and_newer_files_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.db");
    let mut s = Store::open(&path).unwrap();
    let e = Experiment { id: 0, created_utc: NOW, kind: "resume_pair".into(), changed: "".into(), note: "".into(), handler_id: None, handler_name: None, fixture: None, baseline_case: None, state: "armed".into(), reason: None };
    s.add_experiment(&e).unwrap();
    assert_eq!(s.close_stale_tests().unwrap(), 1);
    assert_eq!(s.experiments().unwrap()[0].reason.as_deref(), Some("app_restarted"));
    drop(s);
    rusqlite::Connection::open(&path).unwrap().pragma_update(None, "user_version", 99).unwrap();
    assert!(matches!(Store::open(&path), Err(Error::NewerSchema(99))));
}

#[test]
fn a_comparison_survives_when_short_nights_become_one() {
    let mut s = Store::in_memory().unwrap();
    let first = s.add_report(&report("A", "2026-03-09T22:00:00", 3), Some(NOW)).unwrap().latest_case.unwrap();
    let second = s.add_report(&report("A", "2026-03-10T03:00:00", 4), Some(NOW)).unwrap().latest_case.unwrap();
    assert_eq!(s.nights().unwrap().len(), 2);
    for night in [first, second] {
        let e = Experiment { id: 0, created_utc: NOW, kind: "night".into(), changed: "nothing".into(), note: "".into(), handler_id: None, handler_name: None, fixture: None, baseline_case: Some(night), state: "open".into(), reason: None };
        s.add_experiment(&e).unwrap();
    }
    s.add_report(&report("A", "2026-03-09T22:00:00", 9), Some(NOW)).unwrap();
    let nights = s.nights().unwrap();
    assert_eq!((nights.len(), nights[0].hours()), (1, 9.0));
    let pinned: Vec<_> = s.experiments().unwrap().iter().map(|e| e.baseline_case).collect();
    assert_eq!(pinned, [Some(nights[0].id); 2]);
}

#[test]
fn only_an_unreadable_file_counts_as_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.db");
    std::fs::write(&path, [7u8; 8192]).unwrap();
    assert!(Store::open(&path).err().unwrap().is_damaged());
    assert!(!Store::open(dir.path()).err().unwrap().is_damaged());
    assert!(!Error::NewerSchema(99).is_damaged());
}

fn multi_report(pc: &str, rows: &[(&str, i64)]) -> sleep_import::Report {
    const MIN: i64 = 600_000_000;
    let body: String = rows
        .iter()
        .map(|(start, mins)| {
            format!(
                r#"<OsStateInstance Type="Sleep" LocalTimestamp="{start}" Duration="{}" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="48000" EntryFullCapacity="60000" ExitRemainingCapacity="45000" ExitFullCapacity="60000"/>"#,
                mins * MIN
            )
        })
        .collect();
    parse(
        format!(
            r#"<SleepStudy xmlns="{}"><ReportInformation><ScanTime>2026-03-10T18:00:00Z</ScanTime><LocalScanTime>2026-03-10T18:00:00</LocalScanTime></ReportInformation>
<SystemInformation><ComputerName>{pc}</ComputerName><OSBuild>26300.1</OSBuild></SystemInformation><ScenarioInstances>{body}</ScenarioInstances></SleepStudy>"#,
            sleep_import::NAMESPACE
        )
        .as_bytes(),
    )
    .unwrap()
}

#[test]
fn import_prefers_main_sleep_over_short_nap_including_reimport_and_merges() {
    let mut s = Store::in_memory().unwrap();
    // Main sleep (8 h) + short nap (20 min) in one report -> latest_case is the main sleep.
    let rep = multi_report("A", &[("2026-03-09T23:00:00", 8 * 60), ("2026-03-10T13:00:00", 20)]);
    let a = s.add_report(&rep, Some(NOW)).unwrap();
    let nights = s.nights().unwrap();
    let main_id = nights.iter().find(|n| n.hours() >= 3.0).unwrap().id;
    let nap_id = nights.iter().find(|n| n.hours() < 3.0).unwrap().id;
    assert_eq!(a.latest_case, Some(main_id));
    assert_ne!(main_id, nap_id);

    // Re-importing the same report (both already stored) still picks the main sleep.
    let again = s.add_report(&rep, Some(NOW)).unwrap();
    assert_eq!((again.added, again.already_known, again.latest_case), (0, 2, Some(main_id)));

    // Overlapping rows that merge and delete an earlier row still yield a surviving main_sleep id.
    let mut s2 = Store::in_memory().unwrap();
    let _p1 = s2.add_report(&multi_report("A", &[("2026-03-09T22:00:00", 3 * 60)]), Some(NOW)).unwrap();
    let _p2 = s2.add_report(&multi_report("A", &[("2026-03-10T03:00:00", 4 * 60)]), Some(NOW)).unwrap();
    let merged = s2.add_report(&multi_report("A", &[("2026-03-09T22:00:00", 9 * 60), ("2026-03-10T13:00:00", 20)]), Some(NOW)).unwrap();
    let stored_ids: Vec<i64> = s2.nights().unwrap().iter().map(|n| n.id).collect();
    assert!(stored_ids.contains(&merged.latest_case.unwrap()));
    let picked = s2.nights().unwrap().into_iter().find(|n| n.id == merged.latest_case.unwrap()).unwrap();
    assert_eq!(picked.hours(), 9.0);

    // Too-old main sleep is excluded from selection, so a fresh nap wins.
    let mut s3 = Store::in_memory().unwrap();
    let old_plus_nap = multi_report("A", &[("2026-01-01T23:00:00", 8 * 60), ("2026-03-10T13:00:00", 20)]);
    let res = s3.add_report(&old_plus_nap, Some(NOW)).unwrap();
    assert_eq!((res.too_old, res.added), (1, 1));
    assert_eq!(res.latest_case, Some(s3.nights().unwrap()[0].id));

    // Only short sleeps -> picks the newest short sleep.
    let mut s4 = Store::in_memory().unwrap();
    let shorts = s4.add_report(&multi_report("A", &[("2026-03-10T10:00:00", 15), ("2026-03-10T13:00:00", 25)]), Some(NOW)).unwrap();
    assert_eq!(shorts.latest_case, Some(s4.nights().unwrap()[0].id));
}

#[test]
fn nights_loads_empty_and_multi_interval_data_in_order() {
    let empty = Store::in_memory().unwrap();
    assert!(empty.nights().unwrap().is_empty());

    let mut s = Store::in_memory().unwrap();
    let xml = format!(
        r#"<SleepStudy xmlns="{}"><SystemInformation><ComputerName>A</ComputerName><OSBuild>26300.1</OSBuild></SystemInformation><ScenarioInstances>
<OsStateInstance Type="Sleep" TimeStamp="2026-03-08T23:00:00Z" LocalTimestamp="2026-03-08T23:00:00" Duration="144000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="50000" EntryFullCapacity="60000" ExitRemainingCapacity="49000" ExitFullCapacity="60000"><TopBlockers>
  <TopBlocker Name="First" Type="Device" SegmentActiveTimePercent="5" ActiveTime="100000000"/>
  <TopBlocker Name="Second" Type="Activator" SegmentActiveTimePercent="2" ActiveTime="50000000"/>
</TopBlockers></OsStateInstance>
<OsStateInstance Type="Sleep" TimeStamp="2026-03-09T03:00:00Z" LocalTimestamp="2026-03-09T03:00:00" Duration="144000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="49000" EntryFullCapacity="60000" ExitRemainingCapacity="48000" ExitFullCapacity="60000"/>
<OsStateInstance Type="Sleep" TimeStamp="2026-03-09T23:00:00Z" LocalTimestamp="2026-03-09T23:00:00" Duration="144000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="48000" EntryFullCapacity="60000" ExitRemainingCapacity="47000" ExitFullCapacity="60000"><TopBlockers>
  <TopBlocker Name="Latest" Type="Device" SegmentActiveTimePercent="8" ActiveTime="200000000"/>
</TopBlockers></OsStateInstance>
</ScenarioInstances></SleepStudy>"#,
        sleep_import::NAMESPACE
    );
    s.add_report(&parse(xml.as_bytes()).unwrap(), Some(NOW)).unwrap();
    let nights = s.nights().unwrap();
    assert_eq!(nights.len(), 2);
    // Newest night first; intervals oldest first; activities in saved order.
    assert!(nights[0].resume_utc > nights[1].resume_utc);
    assert_eq!(nights[0].intervals.len(), 1);
    assert_eq!(nights[0].intervals[0].activities[0].name, "Latest");
    assert_eq!(nights[1].intervals.len(), 2);
    assert!(nights[1].intervals[0].start_utc < nights[1].intervals[1].start_utc);
    let act_names: Vec<&str> = nights[1].intervals[0].activities.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(act_names, ["First", "Second"]);
    assert!(nights[1].intervals[1].activities.is_empty());
}
