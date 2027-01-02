use case_engine::nights::NightVerdict;
use case_engine::pairs::PairVerdict;
use casebook::*;
use store::{Experiment, Probe, Store};

fn latest() -> morning::Morning {
    morning::load(&sample::store().unwrap(), None).unwrap().unwrap()
}

#[test]
fn the_sample_tells_the_designed_story() {
    let m = latest();
    assert_eq!((m.window.as_str(), m.length.as_str(), m.power), ("23:00 – 07:00", "8 h", "On battery"));
    assert_eq!(m.sleep.value, "−12 pts");
    assert_eq!(m.comparison.verdict, NightVerdict::AboveRange);
    assert_eq!((m.comparison.pct_per_hour, m.matches.len()), (Some(1.5), 5));
    assert!((m.comparison.median_pct_per_hour.unwrap() - 0.5).abs() < 1e-9);
    assert_eq!(m.excluded_nights.len(), 1);
    assert!(!m.excluded_nights[0].0.is_empty());
    assert_eq!(m.excluded_nights[0].1, "not on battery the whole time");
    assert_eq!(m.excluded_text, ["1 not on battery the whole time"]);
    assert_eq!(m.biggest_drop.as_deref(), Some("The largest drop was 10 pts between 03:00 and 07:00."));
    assert_eq!(m.menu.value, "840 ms");
    assert_eq!(m.menu.bars[1].text, "90 ms");
    assert_eq!(m.probes.iter().map(|p| p.since_resume_ms.unwrap() / 1000).collect::<Vec<_>>(), [60, 660]);
    assert_eq!(m.headline, "Two things stood out this morning.");
    let list = retest::list(&sample::store().unwrap(), 0).unwrap();
    let r = list[0].result.as_ref().unwrap();
    assert_eq!((r.summary.verdict, r.summary.pairs), (PairVerdict::NeedsAnotherTest, 2));
}

#[test]
fn nothing_claims_a_cause_or_adds_a_score() {
    let store = sample::store().unwrap();
    let nights = store.nights().unwrap();
    for n in &nights {
        let m = morning::load(&store, Some(n.id)).unwrap().unwrap();
        for a in m.intervals.iter().flat_map(|i| &i.activities) {
            let s = a.similar_text.to_lowercase();
            for word in ["unusual", "suspicious", "culprit", "caused"] {
                assert!(!s.contains(word), "{word}: {}", a.similar_text);
            }
        }
        let text = export::markdown(&m, &export::Options { sample: true, activity_names: true, private_words: &[] }).to_lowercase();
        for word in ["because of cloud", "due to", "responsible", "culprit", "health score", "suspect", "unusual", "suspicious"] {
            assert!(!text.contains(word), "{word}");
        }
    }
}

#[test]
fn a_charging_night_has_no_drain_figure_and_no_invented_menu_test() {
    let store = sample::store().unwrap();
    let night = store.nights().unwrap().into_iter().find(|n| n.power_source == case_engine::nights::PowerSource::Ac).unwrap();
    let m = morning::load(&store, Some(night.id)).unwrap().unwrap();
    assert_eq!((m.sleep.evidence, m.menu.evidence), (Evidence::Unavailable, Evidence::Unavailable));
    assert_eq!(m.comparison.pct_per_hour, None);
    assert!(m.menu.text.contains("cannot be reconstructed"));
}

fn run(id: i64, started: i64, role: &str, ms: f64) -> Probe {
    Probe {
        id, started_utc: started, offset_min: 0, resume_utc: None, handler_id: "h".into(), handler_name: "H".into(), handler_company: None, handler_version: Some("1".into()),
        controlled: false, arch: "x64".into(), fixture: ".txt".into(), flags: 0, worker_mode: "w".into(), on_ac: Some(true), network: Some("online".into()), os_build: Some("1".into()),
        status: "completed".into(), phase: None, code: None, activation_us: Some(0.0), initialization_us: Some(0.0), construction_us: Some(ms * 1000.0), items: Some(1),
        deadline_ms: 10_000, experiment_id: Some(1), role: Some(role.into()),
    }
}
fn change(kind: &str) -> Experiment {
    Experiment { id: 1, created_utc: 0, kind: "change".into(), changed: kind.into(), note: "".into(), handler_id: Some("h".into()), handler_name: None, fixture: None, baseline_case: None, state: "open".into(), reason: None }
}

#[test]
fn only_the_declared_change_may_differ() {
    let mut runs: Vec<Probe> = (0..3).map(|i| run(i, i, "before", 500.0)).chain((3..6).map(|i| run(i, i, "after", 100.0))).collect();
    runs[3..].iter_mut().for_each(|p| p.handler_version = Some("2".into()));
    let ok = retest::change_pairs(&change("handler_update"), &runs);
    assert_eq!(ok.summary.verdict, PairVerdict::DifferenceObserved);
    assert_eq!(ok.text, "The before test was slower in all 3 pairs, median paired difference +400 ms.");
    let undeclared = retest::change_pairs(&change("settings"), &runs);
    assert_eq!(undeclared.summary.verdict, PairVerdict::NotComparable);
    assert_eq!(undeclared.excluded.len(), 3);
    // A mixed half is not averaged together.
    runs[4].handler_version = Some("3".into());
    assert_eq!(retest::change_pairs(&change("handler_update"), &runs).summary.pairs, 2);
}

#[test]
fn a_timeout_stays_in_the_pairs_and_a_crash_does_not() {
    let mut runs: Vec<Probe> = (0..3).map(|i| run(i, i, "before", 500.0)).chain((3..6).map(|i| run(i, i, "after", 100.0))).collect();
    runs[0] = Probe { status: "timed_out".into(), construction_us: None, phase: Some("menu_construction".into()), ..runs[0].clone() };
    let v = retest::change_pairs(&change("nothing"), &runs);
    assert_eq!((v.summary.pairs, v.summary.censored), (3, 1));
    assert_eq!(v.pairs[0].difference, "at least +9900 ms");
    runs[0].status = "crashed".into();
    let v = retest::change_pairs(&change("nothing"), &runs);
    assert_eq!((v.summary.pairs, v.excluded.len()), (2, 1));
}

#[test]
fn a_test_is_linked_by_time_and_never_to_two_nights() {
    let mut store = Store::in_memory().unwrap();
    store.add_report(&sleep_import::parse(sample::XML).unwrap(), None).unwrap();
    let nights = store.nights().unwrap();
    let base = Probe { experiment_id: None, role: None, ..run(0, nights[1].resume_utc + 3_600_000, "", 50.0) };
    let far = Probe { started_utc: nights[0].resume_utc + 20 * 3_600_000, ..base.clone() };
    let wrong_resume = Probe { resume_utc: Some(nights[0].resume_utc + 3_600_000), started_utc: nights[0].resume_utc + 3_700_000, ..base.clone() };
    for p in [&base, &far, &wrong_resume] {
        store.add_probe(p).unwrap();
    }
    let h = history::load(&store).unwrap();
    assert_eq!((h.entries[0].probes.len(), h.entries[1].probes.len(), h.loose.len()), (0, 1, 2));
    assert!(!h.entries[1].probes[0].resume_verified);
}

#[test]
fn export_removes_seeded_identities() {
    let mut m = latest();
    m.intervals[0].activities[0].activity.name = "C:\\Users\\Alice Example\\secret\\sync.exe".into();
    m.intervals[1].activities[0].activity.name = "ALICE EXAMPLE's headphones | <script>".into();
    m.intervals[0].entry_reason = Some("DESKTOP-A1B2C3 asked".into());
    m.probes[0].probe.handler_name = "Tool on desktop-a1b2c3".into();
    m.probes[1].probe.handler_name = "D:\\Work\\Alice Example\\menu.dll".into();
    m.probes[0].probe.handler_id = "registered:11111111-2222".into();
    let words = ["Alice Example".to_owned(), "DESKTOP-A1B2C3".to_owned()];
    for names in [false, true] {
        let text = export::markdown(&m, &export::Options { sample: false, activity_names: names, private_words: &words });
        let lower = text.to_lowercase();
        for secret in ["alice", "desktop-a1b2c3", "\\users", "c:\\", "d:\\", "secret", "11111111", "<script>", "sample-pc"] {
            assert!(!lower.contains(secret), "{secret} leaked:\n{text}");
        }
        assert_eq!(text.contains("sync.exe"), names);
        assert!(text.contains("menu.dll"));
    }
    let sample = export::markdown(&latest(), &export::Options { sample: true, activity_names: false, private_words: &[] });
    assert!(sample.contains("**Sample data.**"));
    assert!(sample.contains("Median drain: 0.5 percentage points per hour."));
    assert!(sample.contains("within 30 days"));
    assert!(sample.contains("| 07:01 | 60 s (seen by Daybreak) | Cloud Box (fictional) | 4.2 (sample) | .pdf | 40 ms | 100 ms | 700 ms | 840 ms |"), "{sample}");
}

#[test]
fn numbers_are_short_and_signed_correctly() {
    assert_eq!([num(12.0), num(1.5), num(0.5), num(0.046), num(-0.0), num(840.4), num(100.0)], ["12", "1.5", "0.5", "0.05", "0", "840", "100"]);
}

#[test]
fn export_escapes_markdown_and_ignores_short_private_words() {
    let mut m = latest();
    m.intervals[0].activities[0].activity.name = "Mod|A `b` *c* _d_ [e] #f !g <h> &i".into();
    let words = ["in".to_owned(), "a".to_owned(), "".to_owned()];
    let text = export::markdown(&m, &export::Options { sample: true, activity_names: true, private_words: &words });
    assert!(!text.contains("[removed]"));
    assert!(text.contains(r"Mod\|A \`b\` \*c\* \_d\_ \[e\] \#f \!g &lt;h&gt; &amp;i"), "{text}");
}

#[test]
fn export_redacts_private_words_containing_markdown_chars_and_includes_low_power_columns() {
    let mut m = latest();
    m.os_build = Some("build_alice_pc".into());
    m.intervals[0].sw_low_power_pct = Some(96.5);
    m.intervals[0].hw_low_power_pct = None;
    m.intervals[0].activities[0].activity.name = "Tool_by_alice_smith".into();
    m.probes[0].probe.handler_name = "Helper_bob_jones".into();
    let words = ["alice".to_owned(), "alice_smith".to_owned(), "alice_pc".to_owned(), "bob_jones".to_owned()];
    let text = export::markdown(&m, &export::Options { sample: false, activity_names: true, private_words: &words });
    let lower = text.to_lowercase();
    for secret in ["alice", "bob_jones", "bob\\_jones"] {
        assert!(!lower.contains(secret), "{secret} leaked:\n{text}");
    }
    assert!(text.contains(r"Tool\_by\_\[removed\]"), "{text}");
    assert!(text.contains("| From | To | State | Battery start | Battery end | Energy used | Low power (SW) | Low power (HW) |"), "{text}");
    assert!(text.contains("| 96.5% | not reported |"), "{text}");
}

#[test]
fn night_retest_notes_when_windows_build_changed() {
    let mut s = Store::in_memory().unwrap();
    let build_xml = |pc: &str, build: &str, start: &str| {
        format!(
            r#"<SleepStudy xmlns="{}"><SystemInformation><ComputerName>{pc}</ComputerName><OSBuild>{build}</OSBuild></SystemInformation><ScenarioInstances>
<OsStateInstance Type="Sleep" TimeStamp="{start}Z" LocalTimestamp="{start}" Duration="288000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="48000" EntryFullCapacity="60000" ExitRemainingCapacity="45000" ExitFullCapacity="60000"/>
</ScenarioInstances></SleepStudy>"#,
            sleep_import::NAMESPACE
        )
    };
    let n1 = s.add_report(&sleep_import::parse(build_xml("A", "26200.1", "2026-03-01T23:00:00").as_bytes()).unwrap(), None).unwrap().latest_case.unwrap();
    s.add_report(&sleep_import::parse(build_xml("A", "26200.1", "2026-03-02T23:00:00").as_bytes()).unwrap(), None).unwrap();
    s.add_report(&sleep_import::parse(build_xml("A", "26300.5", "2026-03-03T23:00:00").as_bytes()).unwrap(), None).unwrap();
    s.add_experiment(&Experiment {
        id: 0, created_utc: 0, kind: "night".into(), changed: "windows_update".into(), note: String::new(),
        handler_id: None, handler_name: None, fixture: None, baseline_case: Some(n1), state: "open".into(), reason: None,
    }).unwrap();
    let view = retest::list(&s, 0).unwrap();
    let texts: Vec<&str> = view[0].nights.iter().map(|n| n.text.as_str()).collect();
    assert!(texts.iter().any(|t| t.contains("Windows build changed (26200.1 → 26300.5)")), "{texts:?}");
    assert!(texts.iter().any(|t| !t.contains("Windows build changed")), "{texts:?}");
}

#[test]
fn non_sample_export_omits_sample_banner_and_keeps_cohort_summary() {
    let text = export::markdown(&latest(), &export::Options { sample: false, activity_names: false, private_words: &[] });
    assert!(!text.contains("**Sample data.**"));
    assert!(text.contains("Median drain: 0.5 percentage points per hour."));
    assert!(text.contains("within 30 days"));
}

#[test]
fn a_small_rise_is_shown_as_a_rise() {
    let nights = sample::store().unwrap().nights().unwrap();
    let mut night = nights[0].clone();
    night.end_pct = night.start_pct.map(|p| p + 0.4);
    let m = morning::build(&night, &nights, &[]);
    assert_eq!(m.sleep.value, "+0.4 pts");
    assert!(m.sleep.text.contains("small rise") && !m.sleep.text.contains("slower"), "{}", m.sleep.text);
    assert!(m.summary.starts_with("The reported battery level rose slightly."), "{}", m.summary);
}

#[test]
fn low_power_shares_are_not_mixed_and_long_activity_gets_advice() {
    let mut nights = sample::store().unwrap().nights().unwrap();
    (nights[0].intervals[0].sw_low_power_pct, nights[0].intervals[0].hw_low_power_pct) = (Some(90.0), None);
    let m = morning::build(&nights[0], &nights, &[]);
    assert_eq!((m.intervals[0].sw_low_power_pct, m.intervals[0].hw_low_power_pct), (Some(90.0), None));
    let long: Vec<_> = m.intervals.iter().flat_map(|i| &i.activities).filter(|a| a.activity.active_percent.is_some_and(|p| p >= 5.0)).collect();
    assert!(!long.is_empty() && long.iter().all(|a| a.check.contains("driver") || a.check.contains("program")), "{long:?}");
}

#[test]
fn a_menu_test_on_a_place_names_the_place() {
    let store = sample::store().unwrap();
    let (nights, mut probes) = (store.nights().unwrap(), store.probes().unwrap());
    probes.iter_mut().for_each(|p| p.fixture = "folder-background".into());
    let m = morning::build(&nights[0], &nights, &probes);
    assert!(m.menu.text.contains("classic empty space in a folder menu test"), "{}", m.menu.text);
    let text = export::markdown(&m, &export::Options { sample: true, activity_names: false, private_words: &[] });
    assert!(text.contains("| Empty space in a folder |") && !text.contains("folder-background"));
}

#[test]
fn sample_activities_report_similar_nights_and_export_gates_them() {
    let m = latest();
    let acts: Vec<_> = m.intervals.iter().flat_map(|i| &i.activities).collect();
    assert_eq!(acts[0].similar_text, "Listed on 5 of 5, whole-night median 2.5%");
    assert_eq!(acts[1].similar_text, "Listed on 5 of 5, whole-night median 2.5%");
    assert_eq!(acts[2].similar_text, "Listed on 5 of 5, whole-night median 0.5%");

    let with_names = export::markdown(&m, &export::Options { sample: true, activity_names: true, private_words: &[] });
    assert!(with_names.contains("Listed on 5 of 5, whole-night median 2.5%"), "{with_names}");
    assert!(with_names.contains("Listed on 5 of 5, whole-night median 0.5%"), "{with_names}");
    assert!(with_names.contains("Windows lists only its top items"));

    let without_names = export::markdown(&m, &export::Options { sample: true, activity_names: false, private_words: &[] });
    assert!(!without_names.contains("Listed on 5 of 5"), "{without_names}");

    // Zero matches -> "No similar nights".
    let nights = sample::store().unwrap().nights().unwrap();
    let solo = morning::build(&nights[0], std::slice::from_ref(&nights[0]), &[]);
    assert!(solo.intervals.iter().flat_map(|i| &i.activities).all(|a| a.similar_text == "No similar nights"));

    // Missing shares on all matches -> "Listed on 5 of 5" with no median.
    let mut no_shares = nights.clone();
    for n in no_shares.iter_mut().skip(1) {
        for i in &mut n.intervals {
            for a in &mut i.activities {
                a.active_percent = None;
            }
        }
    }
    let m2 = morning::build(&no_shares[0], &no_shares, &[]);
    assert!(m2.intervals.iter().flat_map(|i| &i.activities).all(|a| a.similar_text == "Listed on 5 of 5"));
}

#[test]
fn morning_prefers_main_sleep_and_explains_newer_short_sleeps_only_when_true() {
    let empty = Store::in_memory().unwrap();
    assert!(morning::load(&empty, None).unwrap().is_none());
    let empty_hist = history::load(&empty).unwrap();
    assert!(empty_hist.entries.is_empty() && empty_hist.trend.is_empty() && !empty_hist.trend_other_pcs);

    // Sample report plus a 20-minute nap after the last night.
    let nap = r#"<OsStateInstance Type="Sleep" TimeStamp="2026-03-10T13:00:00Z" LocalTimestamp="2026-03-10T13:00:00" Duration="12000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="42000" EntryFullCapacity="60000" ExitRemainingCapacity="41700" ExitFullCapacity="60000"/>"#;
    let xml = std::str::from_utf8(sample::XML).unwrap().replace("</ScenarioInstances>", &format!("{nap}</ScenarioInstances>"));
    let mut s = Store::in_memory().unwrap();
    let added = s.add_report(&sleep_import::parse(xml.as_bytes()).unwrap(), None).unwrap();

    let default_m = morning::load(&s, None).unwrap().unwrap();
    assert_eq!(Some(default_m.case_id), added.latest_case);
    assert_eq!(default_m.window, "23:00 – 07:00");
    assert_eq!(default_m.newer_short_sleep.as_deref(), Some("A shorter sleep of 20 min came after this one."));
    // Next night still steps to the nap; navigating there or to an older night never shows the line.
    let nap_id = default_m.newer.unwrap();
    let nap_m = morning::load(&s, Some(nap_id)).unwrap().unwrap();
    assert_eq!(nap_m.length, "20 min");
    assert_eq!(nap_m.newer_short_sleep, None);
    let older_m = morning::load(&s, default_m.older).unwrap().unwrap();
    assert_eq!(older_m.newer_short_sleep, None);

    // History tags the nap as short_sleep and omits it from trend.
    let h = history::load(&s).unwrap();
    assert!(h.entries[0].tags.contains(&"short_sleep"));
    assert!(!h.entries[1].tags.contains(&"short_sleep"));
    assert_eq!(h.trend.len(), 6);
    assert!(h.trend.windows(2).all(|w| w[0].resume_utc < w[1].resume_utc));
    assert!(h.trend.last().unwrap().high_drain);
    assert!(!h.trend_other_pcs);

    // A second shorter nap updates the note to plural.
    let nap2 = r#"<OsStateInstance Type="Sleep" TimeStamp="2026-03-10T16:00:00Z" LocalTimestamp="2026-03-10T16:00:00" Duration="21000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="41700" EntryFullCapacity="60000" ExitRemainingCapacity="41400" ExitFullCapacity="60000"/>"#;
    let xml2 = std::str::from_utf8(sample::XML).unwrap().replace("</ScenarioInstances>", &format!("{nap}{nap2}</ScenarioInstances>"));
    s.add_report(&sleep_import::parse(xml2.as_bytes()).unwrap(), None).unwrap();
    let m_two = morning::load(&s, None).unwrap().unwrap();
    assert_eq!(m_two.newer_short_sleep.as_deref(), Some("2 shorter sleeps came after this one (the latest was 35 min)."));
}

#[test]
fn history_trend_keeps_latest_pc_only_and_handles_exact_3h_and_small_rise() {
    let mut s = Store::in_memory().unwrap();
    s.add_report(&sleep_import::parse(sample::XML).unwrap(), None).unwrap();
    // Newer PC with two sleeps: exactly 3 h (with a small battery rise of 0.3 pts) and 4 h.
    let other_pc = format!(
        r#"<SleepStudy xmlns="{}"><SystemInformation><ComputerName>OTHER-PC</ComputerName></SystemInformation><ScenarioInstances>
<OsStateInstance Type="Sleep" TimeStamp="2026-03-11T00:00:00Z" LocalTimestamp="2026-03-11T00:00:00" Duration="108000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="48000" EntryFullCapacity="60000" ExitRemainingCapacity="48180" ExitFullCapacity="60000"/>
<OsStateInstance Type="Sleep" TimeStamp="2026-03-12T00:00:00Z" LocalTimestamp="2026-03-12T00:00:00" Duration="144000000000" Ac="0" BatteryCountChanged="0" EntryRemainingCapacity="48000" EntryFullCapacity="60000" ExitRemainingCapacity="45600" ExitFullCapacity="60000"/>
</ScenarioInstances></SleepStudy>"#,
        sleep_import::NAMESPACE
    );
    s.add_report(&sleep_import::parse(other_pc.as_bytes()).unwrap(), None).unwrap();
    let h = history::load(&s).unwrap();
    assert!(h.trend_other_pcs);
    assert_eq!(h.trend.len(), 2);
    // Exactly 3 h is not tagged short_sleep and stays in the trend even with a small negative rate.
    assert!(!h.entries[1].tags.contains(&"short_sleep"));
    assert!(h.trend[0].rate < 0.0 && h.trend[1].rate > 0.0);
}
