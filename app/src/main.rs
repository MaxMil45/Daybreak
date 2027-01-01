#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod power;

use casebook::{history::History, morning::{Morning, ProbeView}, retest::{CaseComparison, ExperimentView, PairsView}};
use menu_worker::discovery::Handler;
use session::{Capabilities, Imported, NewExperiment, OpenError, ProbeRequest, Res, Session, Workspace};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

type S<'a> = State<'a, Arc<Session>>;
struct WakeTests(bool);

#[derive(serde::Serialize)]
struct Status {
    #[serde(flatten)]
    session: Capabilities,
    wake_tests: bool,
}

#[tauri::command(async)]
fn capabilities(s: S, wake: State<WakeTests>) -> Res<Status> {
    Ok(Status { session: s.capabilities()?, wake_tests: wake.0 })
}
/// The page sends the bytes of a file the user picked. The path never reaches Daybreak.
#[tauri::command(async)]
fn import_report(s: S, request: tauri::ipc::Request) -> Res<Imported> {
    match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => s.import(bytes),
        _ => Err("The report could not be read.".into()),
    }
}
/// Windows asks for permission first. `null` means the person said no.
#[tauri::command(async)]
fn capture_report(s: S, window: tauri::WebviewWindow) -> Res<Option<Imported>> {
    s.capture(window.hwnd().map_or(0, |h| h.0 as isize))
}
#[tauri::command(async)]
fn morning(s: S, workspace: Workspace, case_id: Option<i64>) -> Res<Option<Morning>> {
    s.morning(workspace, case_id)
}
#[tauri::command(async)]
fn history(s: S, workspace: Workspace) -> Res<History> {
    s.history(workspace)
}
#[tauri::command(async)]
fn experiments(s: S, workspace: Workspace) -> Res<Vec<ExperimentView>> {
    s.experiments(workspace)
}
#[tauri::command(async)]
fn compare_cases(s: S, workspace: Workspace, a: i64, b: i64) -> Res<CaseComparison> {
    s.compare_cases(workspace, a, b)
}
#[tauri::command(async)]
fn compare_probes(s: S, workspace: Workspace, a: i64, b: i64) -> Res<PairsView> {
    s.compare_probes(workspace, a, b)
}
#[tauri::command(async)]
fn list_handlers(s: S, extension: String) -> Res<Vec<Handler>> {
    s.handlers(&extension)
}
#[tauri::command(async)]
fn run_probe(s: S, request: ProbeRequest) -> Res<ProbeView> {
    s.run_probe(request)
}
#[tauri::command(async)]
fn cancel_probe(s: S) {
    s.cancel_probe()
}
#[tauri::command(async)]
fn create_experiment(s: S, experiment: NewExperiment) -> Res<i64> {
    s.create_experiment(experiment)
}
#[tauri::command(async)]
fn arm_wake_test(s: S, wake: State<WakeTests>, handler_id: String, extension: String, consent: Option<String>) -> Res<i64> {
    if !wake.0 {
        return Err("Windows did not let Daybreak watch for sleep, so wake tests are unavailable.".into());
    }
    s.arm(&handler_id, &extension, consent.as_deref())
}
#[tauri::command(async)]
fn disarm_wake_test(s: S) -> Res<()> {
    s.disarm()
}
#[tauri::command(async)]
fn delete_case(s: S, id: i64) -> Res<()> {
    s.delete_case(id)
}
#[tauri::command(async)]
fn delete_probe(s: S, id: i64) -> Res<()> {
    s.delete_probe(id)
}
#[tauri::command(async)]
fn delete_experiment(s: S, id: i64) -> Res<()> {
    s.delete_experiment(id)
}
#[tauri::command(async)]
fn clear_all(s: S) -> Res<()> {
    s.clear_all()
}
#[tauri::command(async)]
fn set_retention(s: S, days: i64) -> Res<()> {
    s.set_retention(days)
}
#[tauri::command(async)]
fn export_preview(s: S, workspace: Workspace, case_id: i64, activity_names: bool) -> Res<String> {
    s.export(workspace, case_id, activity_names)
}
/// Builds the text again instead of accepting it from the page, so only the sanitized report can be saved.
#[tauri::command(async)]
fn save_export(app: AppHandle, s: S, workspace: Workspace, case_id: i64, activity_names: bool) -> Res<bool> {
    let text = s.export(workspace, case_id, activity_names)?;
    let name = if workspace == Workspace::Sample { "Daybreak sample report.md" } else { "Daybreak report.md" };
    let Some(path) = app.dialog().file().add_filter("Markdown", &["md"]).set_file_name(name).blocking_save_file() else { return Ok(false) };
    let path = path.into_path().map_err(|_| "That location cannot be used.")?;
    std::fs::write(path, text).map_err(|_| "The report could not be saved there.")?;
    Ok(true)
}

/// Offers a way past a damaged file. The choice is the user's, and the old file is kept.
fn open_data(app: &AppHandle, dir: &Path) -> Option<Session> {
    let show = |message: String| app.dialog().message(message).title("Daybreak cannot open its data").kind(MessageDialogKind::Error);
    match Session::open(dir, worker_path()) {
        Ok(s) => return Some(s),
        Err(OpenError::Other(message)) => {
            show(message).blocking_show();
            return None;
        }
        Err(OpenError::Damaged) => {}
    }
    let question = "The file with your saved nights and tests is damaged, so Daybreak cannot read it.\n\n\
        Daybreak can start again with an empty history. The damaged file is renamed and kept, not deleted.";
    let buttons = MessageDialogButtons::OkCancelCustom("Keep it and start again".into(), "Close".into());
    if !show(question.into()).buttons(buttons).blocking_show() {
        return None;
    }
    let opened = session::set_aside(dir).and_then(|_| {
        Session::open(dir, worker_path()).map_err(|e| match e {
            OpenError::Other(message) => message,
            OpenError::Damaged => "The new file could not be read either. The disk may have a problem.".into(),
        })
    });
    opened.map_err(|message| show(message).blocking_show()).ok()
}

fn worker_path() -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_file_name("daybreak-worker.exe")
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            capabilities, import_report, capture_report, morning, history, experiments, compare_cases, compare_probes, list_handlers, run_probe, cancel_probe,
            create_experiment, arm_wake_test, disarm_wake_test, delete_case, delete_probe, delete_experiment, clear_all, set_retention, export_preview, save_export
        ])
        .setup(|app| {
            let dir = match std::env::var_os("DAYBREAK_DATA_DIR") {
                Some(dir) => dir.into(),
                None => app.path().app_local_data_dir()?,
            };
            let Some(session) = open_data(app.handle(), &dir) else { std::process::exit(1) };
            let session = Arc::new(session);
            app.manage(session.clone());
            app.manage(WakeTests(power::watch(session.clone())));
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let visible = handle.get_webview_window("main").is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(true));
                if session.tick(visible) {
                    let _ = handle.emit("changed", ());
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|_, _| {}),
        Err(e) => eprintln!("Daybreak could not start: {e}"),
    }
}
