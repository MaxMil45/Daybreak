//! Drives the real worker process against the bundled test handler. No registered shell handler is loaded.

use menu_worker::discovery::{controlled_clsid, menu_flags};
use menu_worker::protocol::Phase;
use menu_worker::watchdog::{run, Outcome, Probe, Status};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const WORKER: &str = env!("CARGO_BIN_EXE_daybreak-worker");
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let worker = Path::new(WORKER);
    assert!(worker.with_file_name("daybreak_test_handler.dll").exists(), "run `cargo build --workspace` first");
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}
fn target_file() -> PathBuf {
    let path = std::env::temp_dir().join("daybreak-worker-test.txt");
    std::fs::write(&path, "Daybreak test file").unwrap();
    path
}
fn probe_with(clsid: &str, controlled: bool, deadline_ms: u64, cancel: &AtomicBool) -> Outcome {
    run(&Probe { worker: Path::new(WORKER), clsid, controlled, file: &target_file(), extension: ".txt", flags: 0, deadline: Duration::from_millis(deadline_ms) }, cancel)
}
fn probe(mode: u8, deadline_ms: u64) -> Outcome {
    probe_with(&controlled_clsid(mode), true, deadline_ms, &AtomicBool::new(false))
}
fn ms(v: Option<f64>) -> f64 {
    v.expect("phase was not measured") / 1000.0
}
fn workers_alive() -> usize {
    let out = std::process::Command::new("tasklist").args(["/FI", "IMAGENAME eq daybreak-worker.exe", "/NH"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).matches("daybreak-worker").count()
}

#[test]
#[ignore = "manual controlled timing trial; run twice on each PC"]
fn alternating_controlled_timings() {
    let _guard = serial();
    let mut fast = Vec::new();
    let mut slow = Vec::new();
    let mut timeouts = 0;
    let mut failures = 0;
    let mut reversed = 0;
    for pair in 0..6 {
        let order = if pair % 2 == 0 { [1, 2] } else { [2, 1] };
        let mut values = [None; 2];
        for mode in order {
            let result = probe(mode, 5000);
            match (&result.status, result.total_us()) {
                (Status::Completed, Some(us)) => {
                    let ms = us / 1000.0;
                    values[mode as usize - 1] = Some(ms);
                    if mode == 1 { fast.push(ms); } else { slow.push(ms); }
                }
                (Status::TimedOut, _) => timeouts += 1,
                _ => failures += 1,
            }
        }
        println!("pair {} order {order:?} fast/slow ms {values:?}", pair + 1);
        if let [Some(a), Some(b)] = values {
            if a >= b { reversed += 1; }
        }
    }
    for (label, values) in [("fast", &mut fast), ("slow", &mut slow)] {
        values.sort_by(f64::total_cmp);
        let n = values.len();
        if n > 0 {
            let median = (values[(n - 1) / 2] + values[n / 2]) / 2.0;
            println!("{label} n={n} median={median:.2} ms range={:.2}..{:.2} ms", values[0], values[n - 1]);
        }
    }
    println!("timeouts={timeouts} failures={failures} reversed_or_tied={reversed}");
    assert_eq!((fast.len(), slow.len()), (6, 6), "incomplete trial");
    assert!(fast[5] < slow[0], "unclear separation between the controls");
}

#[test]
#[ignore = "manual calibration with controlled delays bracketing 20 ms"]
fn near_threshold_timings() {
    let _guard = serial();
    for (mode, nominal) in [(13, 15), (14, 25)] {
        let mut differences = Vec::new();
        for pair in 0..6 {
            let order = if pair % 2 == 0 { [12, mode] } else { [mode, 12] };
            let mut delta = 0.0;
            for control in order {
                let result = probe(control, 5000);
                assert_eq!(result.status, Status::Completed, "{result:?}");
                delta += ms(result.total_us()) * if control == 12 { -1.0 } else { 1.0 };
            }
            differences.push(delta);
        }
        differences.sort_by(f64::total_cmp);
        let median = (differences[2] + differences[3]) / 2.0;
        let wrong = differences.iter().filter(|d| (**d >= 20.0) != (nominal >= 20)).count();
        println!("nominal={nominal} ms median={median:.2} range={:.2}..{:.2} wrong_side={wrong}/6",
            differences[0], differences[5]);
        assert_eq!(wrong, 0, "a {nominal} ms difference landed on the wrong side of 20 ms: {differences:?}");
    }
}

#[test]
fn known_delays_land_in_the_right_phase() {
    let _guard = serial();
    let steady = probe(1, 5000);
    assert_eq!((&steady.status, steady.items, steady.released), (&Status::Completed, Some(2), true), "{steady:?}");
    // Sleeps are lower bounds. The upper bound is loose because the PC may be busy.
    assert!((10.0..500.0).contains(&ms(steady.activation_us)), "{steady:?}");
    assert!((20.0..500.0).contains(&ms(steady.initialization_us)), "{steady:?}");
    assert!((40.0..500.0).contains(&ms(steady.construction_us)), "{steady:?}");

    let build = probe(2, 5000);
    assert!((700.0..1200.0).contains(&ms(build.construction_us)), "{build:?}");
    assert!(ms(build.initialization_us) < 300.0, "{build:?}");
    let init = probe(3, 5000);
    assert!((300.0..800.0).contains(&ms(init.initialization_us)), "{init:?}");
    assert!(ms(init.construction_us) < 300.0, "{init:?}");
}

#[test]
fn failure_crash_and_early_exit_are_told_apart() {
    let _guard = serial();
    let failed = probe(4, 5000);
    assert_eq!((failed.status, failed.phase, failed.code), (Status::Failed, Some(Phase::Initialization), Some(0x80004005u32 as i32)));
    assert!(failed.activation_us.is_some() && failed.construction_us.is_none());
    let crashed = probe(5, 5000);
    assert_eq!((crashed.status, crashed.phase, crashed.code), (Status::Crashed, Some(Phase::MenuConstruction), Some(0xC0000005u32 as i32)));
    let exited = probe(11, 5000);
    assert_eq!((exited.status, exited.phase, exited.code), (Status::Crashed, Some(Phase::MenuConstruction), Some(0)));
    assert_eq!(workers_alive(), 0);
}

#[test]
fn a_hang_is_stopped_at_the_deadline_and_leaves_nothing_running() {
    let _guard = serial();
    let start = Instant::now();
    let hung = probe(6, 800);
    assert_eq!((&hung.status, hung.phase), (&Status::TimedOut, Some(Phase::MenuConstruction)));
    assert_eq!(hung.total_us(), None, "a timeout must not look like a measurement");
    assert!(start.elapsed() >= Duration::from_millis(800) && start.elapsed() < Duration::from_secs(5));
    assert_eq!(workers_alive(), 0);
    assert_eq!(probe(1, 5000).status, Status::Completed);
}

#[test]
fn a_hang_after_the_measurement_keeps_the_measurement() {
    let _guard = serial();
    let out = probe(10, 5000);
    assert_eq!((&out.status, out.released, out.items), (&Status::Completed, false, Some(2)), "{out:?}");
    assert!(out.total_us().is_some());
    assert_eq!(workers_alive(), 0);
}

#[test]
fn cancel_stops_a_running_probe() {
    let _guard = serial();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        flag.store(true, Ordering::Relaxed);
    });
    let start = Instant::now();
    let out = probe_with(&controlled_clsid(6), true, 20_000, &cancel);
    timer.join().unwrap();
    assert_eq!(out.status, Status::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(4));
    assert_eq!(workers_alive(), 0);
}

#[test]
fn a_window_empty_menu_and_forged_output_are_handled() {
    let _guard = serial();
    let window = probe(8, 5000);
    assert_eq!((window.status, window.phase), (Status::ShowedWindow, Some(Phase::Initialization)));
    let empty = probe(7, 5000);
    assert_eq!((empty.status, empty.items), (Status::Completed, Some(0)));
    let noisy = probe(9, 5000);
    assert_eq!((noisy.status, noisy.items), (Status::Completed, Some(2)), "handler output must not reach the watchdog");
    assert_eq!(workers_alive(), 0);
}

#[test]
fn an_unregistered_class_fails_in_activation() {
    let _guard = serial();
    let out = probe_with("{DA1B4EA0-0000-4000-8000-0000000000FE}", false, 5000, &AtomicBool::new(false));
    assert_eq!((out.status, out.phase, out.code), (Status::Failed, Some(Phase::Activation), Some(0x80040154u32 as i32)));
}

#[test]
fn a_missing_worker_is_reported() {
    let out = run(
        &Probe { worker: Path::new("C:\\does-not-exist\\daybreak-worker.exe"), clsid: "", controlled: true, file: &target_file(), extension: ".txt", flags: 0, deadline: Duration::from_secs(1) },
        &AtomicBool::new(false),
    );
    assert_eq!(out.status, Status::WorkerError);
}

#[test]
fn places_other_than_files_can_be_right_clicked() {
    let _guard = serial();
    let folder = std::env::temp_dir();
    let drive = PathBuf::from(format!("{}\\", std::env::var("SystemDrive").unwrap()));
    for (place, path) in [("folder", folder.as_path()), ("drive", &drive), ("folder-background", &folder), ("desktop", Path::new(""))] {
        let out = run(
            &Probe { worker: Path::new(WORKER), clsid: &controlled_clsid(1), controlled: true, file: path, extension: place, flags: menu_flags(place), deadline: Duration::from_secs(5) },
            &AtomicBool::new(false),
        );
        assert_eq!((&out.status, out.items), (&Status::Completed, Some(2)), "{place}: {out:?}");
    }
    // A folder that is gone is a fault in the test, never blamed on the handler.
    let gone = folder.join("daybreak-missing-folder");
    let out = run(
        &Probe { worker: Path::new(WORKER), clsid: &controlled_clsid(1), controlled: true, file: &gone, extension: "folder-background", flags: 0, deadline: Duration::from_secs(5) },
        &AtomicBool::new(false),
    );
    assert_eq!(out.status, Status::WorkerError, "{out:?}");
}
