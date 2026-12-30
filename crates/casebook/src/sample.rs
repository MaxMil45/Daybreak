//! The fictional investigation. It goes through the real importer and the real calculations, and lives in
//! its own in-memory database so it can never mix with real records.

use crate::retest::SLOT_ROLES;
use store::{Experiment, Probe, Result, Store};

pub const XML: &[u8] = include_bytes!("../../../fixtures/sample-sleepstudy.xml");
pub const HANDLER_ID: &str = "sample:cloud-box";
const DAY_MS: i64 = 86_400_000;

pub fn store() -> Result<Store> {
    let mut store = Store::in_memory()?;
    let report = sleep_import::parse(XML).map_err(|_| store::Error::Invalid("The built-in sample could not be read."))?;
    store.add_report(&report, None)?;
    let resume = store.nights()?.first().map_or(0, |n| n.resume_utc);
    // Two mornings only, so the sample shows what "Needs another test" means.
    for (days_ago, runs) in [(1, [(46.0, 118.0, 641.0), (11.0, 22.0, 63.0)]), (0, [(40.0, 100.0, 700.0), (10.0, 20.0, 60.0)])] {
        let resume = resume - days_ago * DAY_MS;
        let experiment = store.add_experiment(&Experiment {
            id: 0,
            created_utc: resume - 9 * 3_600_000,
            kind: "resume_pair".into(),
            changed: String::new(),
            note: String::new(),
            handler_id: Some(HANDLER_ID.into()),
            handler_name: Some("Cloud Box (fictional)".into()),
            fixture: Some(".pdf".into()),
            baseline_case: None,
            state: "complete".into(),
            reason: None,
        })?;
        for (slot, (a, i, c)) in runs.into_iter().enumerate() {
            store.add_probe(&Probe {
                id: 0,
                started_utc: resume + [60_400, 660_700][slot],
                offset_min: 0,
                resume_utc: Some(resume),
                handler_id: HANDLER_ID.into(),
                handler_name: "Cloud Box (fictional)".into(),
                handler_company: Some("Fictional vendor".into()),
                handler_version: Some("4.2 (sample)".into()),
                controlled: false,
                arch: "x64".into(),
                fixture: ".pdf".into(),
                flags: 0,
                worker_mode: "sample".into(),
                on_ac: Some(false),
                network: Some("online".into()),
                os_build: Some("26200.1 (sample)".into()),
                status: "completed".into(),
                phase: None,
                code: None,
                activation_us: Some(a * 1000.0),
                initialization_us: Some(i * 1000.0),
                construction_us: Some(c * 1000.0),
                items: Some(3),
                deadline_ms: 10_000,
                experiment_id: Some(experiment),
                role: Some(SLOT_ROLES[slot].into()),
            })?;
        }
    }
    Ok(store)
}
