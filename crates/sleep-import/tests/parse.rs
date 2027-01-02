use sleep_import::*;

const HOUR: i64 = 36_000_000_000;

fn study(rows: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<SleepStudy xmlns="{NAMESPACE}">
<ReportInformation><ScanTime>2026-03-10T08:00:00Z</ScanTime><LocalScanTime>2026-03-10T09:00:00</LocalScanTime></ReportInformation>
<SystemInformation><ComputerName>SECRET-PC</ComputerName><OSBuild>26300.1</OSBuild><ConnectedStandby>1</ConnectedStandby></SystemInformation>
<ScenarioInstances>{rows}</ScenarioInstances></SleepStudy>"#
    )
}
fn row(element: &str, start: &str, hours: i64, extra: &str) -> String {
    format!(r#"<{element} LocalTimestamp="{start}" Duration="{}" {extra} />"#, hours * HOUR)
}

#[test]
fn reads_energy_time_and_low_power() {
    let r = parse(study(&row("OsStateInstance", "2026-03-09T23:00:00", 4,
        &format!(r#"Type="Sleep" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="50400" EntryFullCapacity="60000" ExitRemainingCapacity="49200" ExitFullCapacity="60000" LowPowerStateTime="{}""#, 3 * HOUR))).as_bytes()).unwrap();
    let i = &r.intervals[0];
    assert_eq!(i.duration_ms(), 4 * 3_600_000);
    assert_eq!(i.offset_min, 60);
    assert_eq!(chrono::DateTime::from_timestamp_millis(i.start_utc).unwrap().to_rfc3339(), "2026-03-09T22:00:00+00:00");
    assert_eq!((i.start_pct, i.end_pct, i.drop_mwh), (Some(84.0), Some(82.0), Some(1200.0)));
    assert_eq!(i.sw_low_power_pct, Some(75.0));
    assert_eq!(i.hw_low_power_pct, None);
    assert_eq!(r.offset_source, OffsetSource::Report);
}

#[test]
fn direction_of_discharge_comes_from_ac() {
    let extra = |ac: &str| format!(r#"Type="Sleep" {ac} Discharge="600" FullChargeCapacity="60000""#);
    let get = |ac: &str| parse(study(&row("RecentUsageInstance", "2026-03-09T23:00:00", 4, &extra(ac))).as_bytes()).unwrap().intervals[0].drop_mwh;
    assert_eq!(get(r#"Ac="0""#), Some(600.0));
    assert_eq!(get(r#"Ac="1""#), Some(-600.0));
    assert_eq!(get(""), None);
    assert_eq!(get(r#"Ac="-1""#), None);
}

#[test]
fn missing_and_swapped_battery_stay_unknown() {
    let r = parse(study(&row("OsStateInstance", "2026-03-09T23:00:00", 4, r#"Type="Sleep" Ac="0""#)).as_bytes()).unwrap();
    assert_eq!((r.intervals[0].start_pct, r.intervals[0].drop_mwh), (None, None));
    let r = parse(study(&row("OsStateInstance", "2026-03-09T23:00:00", 4,
        r#"Type="Sleep" Ac="0" BatteryCountChanged="1" EntryRemainingCapacity="50" EntryFullCapacity="60" ExitRemainingCapacity="40""#)).as_bytes()).unwrap();
    assert!(r.intervals[0].battery_changed);
    assert_eq!((r.intervals[0].start_pct, r.intervals[0].end_pct, r.intervals[0].drop_mwh), (None, None, None));
}

#[test]
fn per_row_utc_survives_a_dst_change() {
    // Europe/London, 2026-03-29: 01:00 GMT becomes 02:00 BST.
    let rows = format!(
        r#"<OsStateInstance Type="Sleep" TimeStamp="2026-03-28T23:00:00Z" LocalTimestamp="2026-03-28T23:00:00" Duration="{}"/>
           <OsStateInstance Type="Active" TimeStamp="2026-03-29T06:00:00Z" LocalTimestamp="2026-03-29T07:00:00" Duration="{HOUR}"/>"#, 7 * HOUR);
    let r = parse(study(&rows).as_bytes()).unwrap();
    assert_eq!(r.intervals[0].end_utc, r.intervals[1].start_utc);
    assert_eq!((r.intervals[0].offset_min, r.intervals[1].offset_min), (0, 60));
    assert_eq!(r.offset_source, OffsetSource::Session);
}

#[test]
fn session_utc_prevents_local_clock_skew_from_discarding_the_next_row() {
    // Both local readings are within the allowed tolerance. Reconstructing UTC
    // from them would create a two-second overlap and discard the awake row.
    let rows = row("OsStateInstance", "2026-03-09T23:00:01", 1,
                   r#"Type="Sleep" TimeStamp="2026-03-09T22:00:00Z""#)
        + &row("OsStateInstance", "2026-03-09T23:59:59", 1,
               r#"Type="Active" Timestamp="2026-03-09T23:00:00Z""#);
    let report = parse(study(&rows).as_bytes()).unwrap();
    assert_eq!(report.offset_source, OffsetSource::Session);
    assert_eq!(report.intervals.len(), 2);
    assert_eq!(report.intervals[0].end_utc, report.intervals[1].start_utc);
    assert_eq!(report.intervals[1].state, State::Awake);
}

#[test]
fn implausible_session_utc_still_falls_back_to_report_offset() {
    let rows = row("OsStateInstance", "2026-03-09T23:00:00", 1,
                   r#"Type="Sleep" TimeStamp="2026-03-08T22:00:00Z""#);
    let report = parse(study(&rows).as_bytes()).unwrap();
    assert_eq!(report.offset_source, OffsetSource::Report);
    let start = chrono::DateTime::from_timestamp_millis(report.intervals[0].start_utc).unwrap();
    assert_eq!(start.to_rfc3339(), "2026-03-09T22:00:00+00:00");
}

#[test]
fn duplicate_time_is_kept_once_and_keeps_activity() {
    let rows = row("OsStateInstance", "2026-03-09T23:00:00", 8, r#"Type="Sleep""#)
        + &format!(r#"<ScenarioInstance LocalTimestamp="2026-03-09T23:00:00" Duration="{}"><TopBlockers>
            <TopBlocker Name="USB\VID_1234&amp;PID_9\SERIAL123" Type="Device" SegmentActiveTimePercent="4" ActiveTime="{HOUR}"/>
            <TopBlocker Name="C:\Users\alice\tool.exe" Type="App" SegmentActiveTimePercent="invalid" ActiveTime="invalid"/>
          </TopBlockers></ScenarioInstance>"#, 8 * HOUR);
    let r = parse(study(&rows).as_bytes()).unwrap();
    assert_eq!(r.intervals.len(), 1);
    let a = &r.intervals[0].activities;
    assert_eq!(a[0].name, "USB device VID_1234&PID_9");
    assert_eq!((a[0].active_percent, a[0].active_ms), (Some(4.0), Some(3_600_000)));
    assert_eq!((a[1].name.as_str(), a[1].active_percent, a[1].active_ms), ("tool.exe", None, None));
}

#[test]
fn unknown_state_is_visible_not_guessed() {
    let r = parse(study(&row("OsStateInstance", "2026-03-09T23:00:00", 1, r#"Type="Mode veille""#)).as_bytes()).unwrap();
    assert_eq!(r.intervals[0].state, State::Unknown);
    assert!(r.warnings.iter().any(|w| w.contains("state name")));
}

#[test]
fn bad_input_is_refused_visibly() {
    let good = study(&row("OsStateInstance", "2026-03-09T23:00:00", 1, r#"Type="Sleep""#));
    assert_eq!(parse(b"").unwrap_err(), ImportError::Empty);
    assert_eq!(parse(b"<!DOCTYPE html><html></html>").unwrap_err(), ImportError::HtmlReport);
    assert!(matches!(parse(&good.as_bytes()[..good.len() / 2]).unwrap_err(), ImportError::Malformed(_)));
    assert!(matches!(parse(good.replace("sleepstudy/2012", "sleepstudy/2099").as_bytes()).unwrap_err(), ImportError::UnknownSchema(_)));
    assert!(matches!(parse(b"<BatteryReport xmlns='http://schemas.microsoft.com/battery/2012'/>").unwrap_err(), ImportError::UnknownSchema(_)));
    assert_eq!(parse(study("").as_bytes()).unwrap_err(), ImportError::NoSessions);
    assert_eq!(parse(&vec![b' '; MAX_BYTES + 1]).unwrap_err(), ImportError::TooLarge);
    let bomb = good.replace("<SleepStudy", r#"<!DOCTYPE x [<!ENTITY a SYSTEM "file:///c:/windows/win.ini">]><SleepStudy"#);
    assert_eq!(parse(bomb.as_bytes()).unwrap_err(), ImportError::DtdRejected);
}

#[test]
fn utf16_is_accepted_and_identity_is_never_serialized() {
    let text = study(&row("OsStateInstance", "2026-03-09T23:00:00", 1, r#"Type="Sleep""#)).replace("utf-8", "utf-16");
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let r = parse(&bytes).unwrap();
    assert_eq!(r.device_identity.as_deref(), Some("SECRET-PC"));
    assert!(!format!("{:?}", r.intervals).contains("SECRET"));
}

#[test]
fn subsecond_overlaps_never_overwrite_or_cross_neighbors() {
    let rows = concat!(
        r#"<OsStateInstance Type="Sleep" LocalTimestamp="2026-03-09T23:00:00" Duration="36000000000" Ac="0" EntryRemainingCapacity="50000" EntryFullCapacity="60000" ExitRemainingCapacity="49000" ExitFullCapacity="60000"/>"#,
        r#"<OsStateInstance Type="Active" LocalTimestamp="2026-03-10T00:00:00" Duration="36000000000"/>"#,
        r#"<ScenarioInstance Type="Sleep" LocalTimestamp="2026-03-09T23:00:00" Duration="5000000"/>"#,
        r#"<ScenarioInstance Type="Sleep" LocalTimestamp="2026-03-09T22:55:00" Duration="3005000000"/>"#,
    );
    let r = parse(study(rows).as_bytes()).unwrap();
    assert_eq!(r.intervals.len(), 3);
    // First row was trimmed at its end against the 23:00 OsStateInstance.
    assert_eq!(r.intervals[0].end_utc, r.intervals[1].start_utc);
    // The 23:00 OsStateInstance was not overwritten by the 500 ms ScenarioInstance.
    assert_eq!(r.intervals[1].source, "OsStateInstance");
    assert_eq!(r.intervals[1].drop_mwh, Some(1000.0));
    assert!(r.intervals.windows(2).all(|w| w[0].end_utc <= w[1].start_utc));
}

#[test]
fn relative_capacity_drops_mwh_and_warns() {
    let xml = study(&row("OsStateInstance", "2026-03-09T23:00:00", 2, r#"Type="Sleep" Ac="0" Discharge="10" FullChargeCapacity="100""#))
        .replace("</SystemInformation>", "<RelativeCapacity>1</RelativeCapacity></SystemInformation>");
    let r = parse(xml.as_bytes()).unwrap();
    assert!(r.relative_capacity);
    assert_eq!(r.intervals[0].drop_mwh, None);
    assert!(r.warnings.iter().any(|w| w.contains("relative units")));
}

#[test]
fn reads_os_state_record_drips_and_legacy_scenario_instance() {
    let rows = format!(
        r#"<ScenarioInstance LocalTimestamp="2026-03-09T23:00:00" Duration="{}" Ac="0" EntryRemainingCapacity="48000" FullChargeCapacity="60000" Discharge="1200">
            <OSStateRecords>
                <OSStateRecord Name="SW DRIPS Time" Value="{}"/>
                <OSStateRecord Name="HW DRIPS Time" Value="{}"/>
            </OSStateRecords>
        </ScenarioInstance>
        <OsStateInstance Type="Active" LocalTimestamp="2026-03-10T03:00:00" Duration="0"/>"#,
        4 * HOUR, 3 * HOUR, 2 * HOUR
    );
    let r = parse(study(&rows).as_bytes()).unwrap();
    assert_eq!(r.skipped, 0);
    assert_eq!(r.intervals.len(), 1);
    let i = &r.intervals[0];
    assert_eq!(i.state, State::Sleep);
    assert_eq!((i.start_pct, i.end_pct, i.drop_mwh), (Some(80.0), Some(78.0), Some(1200.0)));
    assert_eq!((i.sw_low_power_pct, i.hw_low_power_pct), (Some(75.0), Some(50.0)));
}

#[test]
fn accepts_utf16be_and_utf8_bom_and_cleans_paths() {
    let xml = study(&row("OsStateInstance", "2026-03-09T23:00:00", 1, r#"Type="Sleep""#));
    let mut utf8_bom = vec![0xef, 0xbb, 0xbf];
    utf8_bom.extend_from_slice(xml.as_bytes());
    assert_eq!(parse(&utf8_bom).unwrap().intervals.len(), 1);

    let mut utf16be = vec![0xfe, 0xff];
    utf16be.extend(xml.replace("utf-8", "utf-16").encode_utf16().flat_map(u16::to_be_bytes));
    assert_eq!(parse(&utf16be).unwrap().intervals.len(), 1);

    assert_eq!(clean_name(r"\Device\HarddiskVolume3\Windows\System32\svchost.exe"), "svchost.exe");
    assert_eq!(clean_name("a\nb\tc"), "a b c");
    assert_eq!(clean_name(&"x".repeat(120)).len(), 80);
}

#[test]
fn overlapping_winner_keeps_its_own_activities() {
    let rows = format!(
        r#"<OsStateInstance Type="Sleep" LocalTimestamp="2026-03-09T23:00:00" Duration="{}"><TopBlockers>
            <TopBlocker Name="Winner" Type="Device" SegmentActiveTimePercent="5"/>
        </TopBlockers></OsStateInstance>
        <ScenarioInstance Type="Sleep" LocalTimestamp="2026-03-09T23:00:00" Duration="{}"><TopBlockers>
            <TopBlocker Name="Loser" Type="Device" SegmentActiveTimePercent="1"/>
        </TopBlockers></ScenarioInstance>"#,
        4 * HOUR, 4 * HOUR
    );
    let r = parse(study(&rows).as_bytes()).unwrap();
    assert_eq!(r.intervals.len(), 1);
    assert_eq!(r.intervals[0].activities.len(), 1);
    assert_eq!(r.intervals[0].activities[0].name, "Winner");
}

#[test]
fn a_momentary_row_inside_a_night_does_not_shorten_it() {
    let rows = r#"<OsStateInstance Type="Active" LocalTimestamp="2026-03-09T23:30:00" Duration="10000000"/>"#.to_owned()
        + &row("ScenarioInstance", "2026-03-09T23:00:00", 8, r#"Type="Sleep" Ac="0" EntryRemainingCapacity="50000" EntryFullCapacity="60000" ExitRemainingCapacity="44000" ExitFullCapacity="60000""#);
    let r = parse(study(&rows).as_bytes()).unwrap();
    assert_eq!(r.intervals.len(), 1);
    assert_eq!((r.intervals[0].duration_ms(), r.intervals[0].drop_mwh), (8 * 3_600_000, Some(6000.0)));

    // The same momentary row at the very start only trims that second.
    let r = parse(study(&rows.replace("23:30:00", "23:00:00")).as_bytes()).unwrap();
    assert_eq!(r.intervals.len(), 2);
    assert_eq!(r.intervals[1].duration_ms(), 8 * 3_600_000 - 1_000);
    assert!(r.intervals.windows(2).all(|w| w[0].end_utc <= w[1].start_utc));
}

#[test]
fn battery_values_count_only_when_windows_says_the_battery_count_is_unchanged() {
    // Windows' own transform tests `$batteryCountChanged = 0`, so -1 hides the values too.
    let get = |v: &str| parse(study(&row("OsStateInstance", "2026-03-09T23:00:00", 4,
        &format!(r#"Type="Sleep" Ac="0" BatteryCountChanged="{v}" EntryRemainingCapacity="50400" EntryFullCapacity="60000""#))).as_bytes()).unwrap().intervals[0].start_pct;
    assert_eq!((get("0"), get("1"), get("-1")), (Some(84.0), None, None));
}

#[test]
fn the_most_active_items_survive_the_limit() {
    let many: String = (0..60).map(|i| format!(r#"<TopBlocker Name="Item {i}" Type="Activator" SegmentActiveTimePercent="{i}"/>"#)).collect();
    let rows = format!(r#"<OsStateInstance Type="Sleep" LocalTimestamp="2026-03-09T23:00:00" Duration="{HOUR}"><TopBlockers>{many}</TopBlockers></OsStateInstance>"#);
    let a = parse(study(&rows).as_bytes()).unwrap().intervals.remove(0).activities;
    assert_eq!((a.len(), a[0].name.as_str(), a[49].name.as_str()), (50, "Item 59", "Item 10"));
}

#[test]
fn names_keep_an_ordinary_hash_and_still_lose_serial_numbers() {
    assert_eq!(clean_name("C# Update Service"), "C# Update Service");
    assert_eq!(clean_name("Printer #2"), "Printer #2");
    for raw in [r"\?\USB#VID_1234&PID_9#SERIAL123#{a5dcbf10}", "USB#VID_1234&PID_9#SERIAL123", r"USB\VID_1234&PID_9\SERIAL123", "USB#VID_1234&PID_9#MY SERIAL"] {
        assert_eq!(clean_name(raw), "USB device VID_1234&PID_9");
    }
}

#[test]
fn strips_forward_slash_extended_and_unc_paths_without_breaking_labels() {
    assert_eq!(clean_name("C:/Users/Alice/AppData/sync.exe"), "sync.exe");
    assert_eq!(clean_name(r"\\?\C:\Users\Alice\sync.exe"), "sync.exe");
    assert_eq!(clean_name(r"\??\C:\Users\Alice\sync.exe"), "sync.exe");
    assert_eq!(clean_name(r"\\fileserver\users\alice\sync.exe"), "sync.exe");
    assert_eq!(clean_name(r"\\fileserver\share"), "Network share");
    assert_eq!(clean_name(r"\\fileserver\share\"), "Network share");
    assert_eq!(clean_name(r"\\fileserver\users\alice\"), "Network share");
    assert_eq!(clean_name(r"\\?\UNC\fileserver\users\alice\sync.exe"), "sync.exe");
    assert_eq!(clean_name(r"\??\unc\fileserver\share"), "Network share");
    assert_eq!(clean_name("C:/Users/Alice/"), "Unnamed");
    assert_eq!(clean_name("Audio/Video"), "Audio/Video");
}

#[test]
fn xml_booleans_are_case_insensitive() {
    let xml = study(&row("OsStateInstance", "2026-03-09T23:00:00", 2, r#"Type="Sleep" Ac="0" Discharge="600" FullChargeCapacity="60000""#))
        .replace("<ConnectedStandby>1</ConnectedStandby>", "<ConnectedStandby>False</ConnectedStandby>")
        .replace("</SystemInformation>", "<RelativeCapacity>FALSE</RelativeCapacity></SystemInformation>");
    let r = parse(xml.as_bytes()).unwrap();
    assert_eq!(r.modern_standby, Some(false));
    assert!(!r.relative_capacity);
    assert_eq!(r.intervals[0].drop_mwh, Some(600.0));
}
