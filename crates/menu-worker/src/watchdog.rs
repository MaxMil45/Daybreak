//! Runs one worker process, enforces the deadline and always cleans up.

use crate::protocol::{Event, Message, Phase, Request, MAX_LINE, MAX_LINES};
use crate::system;
use serde::Serialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
use windows_core::BOOL;

pub const WORKER_MODE: &str = "fresh-process-1";
const POLL: Duration = Duration::from_millis(20);
const RELEASE_GRACE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Completed,
    Failed,
    TimedOut,
    Crashed,
    ShowedWindow,
    Cancelled,
    SleptDuringTest,
    Refused,
    WorkerError,
}
impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Crashed => "crashed",
            Self::ShowedWindow => "showed_window",
            Self::Cancelled => "cancelled",
            Self::SleptDuringTest => "slept_during_test",
            Self::Refused => "refused",
            Self::WorkerError => "worker_error",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub status: Status,
    /// Phase that was running when the test stopped early.
    pub phase: Option<Phase>,
    pub code: Option<i32>,
    pub setup_us: Option<f64>,
    pub activation_us: Option<f64>,
    pub initialization_us: Option<f64>,
    pub construction_us: Option<f64>,
    pub items: Option<u32>,
    /// False when the handler had to be stopped while being released, after a valid measurement.
    pub released: bool,
    pub deadline_ms: u64,
}
impl Outcome {
    pub fn total_us(&self) -> Option<f64> {
        Some(self.activation_us? + self.initialization_us? + self.construction_us?)
    }
    fn new(deadline: Duration) -> Self {
        Self {
            status: Status::WorkerError,
            phase: None,
            code: None,
            setup_us: None,
            activation_us: None,
            initialization_us: None,
            construction_us: None,
            items: None,
            released: false,
            deadline_ms: deadline.as_millis() as u64,
        }
    }
}

/// Kills everything in it when dropped, including anything a handler started as a child process.
struct Job(HANDLE);
impl Job {
    fn new() -> windows_core::Result<Self> {
        unsafe {
            let job = Self(CreateJobObjectW(None, None)?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), std::mem::size_of_val(&limits) as u32)?;
            Ok(job)
        }
    }
    fn add(&self, child: &Child) -> windows_core::Result<()> {
        unsafe { AssignProcessToJobObject(self.0, HANDLE(child.as_raw_handle())) }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
            let _ = CloseHandle(self.0);
        }
    }
}

fn has_visible_window(pid: u32) -> bool {
    struct Search {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn visit(window: HWND, param: LPARAM) -> BOOL {
        let search = &mut *(param.0 as *mut Search);
        let mut owner = 0;
        GetWindowThreadProcessId(window, Some(&mut owner));
        if owner == search.pid && IsWindowVisible(window).as_bool() {
            search.found = true;
        }
        BOOL::from(!search.found)
    }
    let mut search = Search { pid, found: false };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&raw mut search as isize));
    }
    search.found
}

pub struct Probe<'a> {
    pub worker: &'a Path,
    pub clsid: &'a str,
    pub controlled: bool,
    pub file: &'a Path,
    pub extension: &'a str,
    pub flags: u32,
    pub deadline: Duration,
}

fn nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    // RandomState is seeded by the OS. This only has to be unguessable to a handler printing noise.
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

/// Blocks until the worker is gone. Never returns while the worker or its children are alive.
pub fn run(probe: &Probe, cancel: &AtomicBool) -> Outcome {
    let mut out = Outcome::new(probe.deadline);
    if system::is_elevated() {
        out.status = Status::Refused;
        return out;
    }
    let slept_before = system::suspended_ms();
    let nonce = nonce();
    let request = Request {
        nonce: nonce.clone(),
        clsid: probe.clsid.into(),
        controlled: probe.controlled,
        file: probe.file.to_string_lossy().into_owned(),
        extension: probe.extension.into(),
        flags: probe.flags,
    };
    let Ok(job) = Job::new() else { return out };
    let mut command = Command::new(probe.worker);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0);
    if let Some(dir) = probe.worker.parent() {
        command.current_dir(dir);
    }
    let Ok(mut child) = command.spawn() else { return out };
    if job.add(&child).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return out;
    }
    let pid = child.id();
    let (sender, events) = channel::<Event>();
    let reader = child.stdout.take().map(|pipe| {
        std::thread::spawn(move || {
            let mut lines = BufReader::new(pipe);
            for _ in 0..MAX_LINES {
                let mut line = Vec::new();
                match lines.by_ref().take(MAX_LINE as u64).read_until(b'\n', &mut line) {
                    Ok(n) if n > 0 => {}
                    _ => break,
                }
                match serde_json::from_slice::<Message>(&line) {
                    Ok(m) if m.nonce == nonce => {
                        if sender.send(m.event).is_err() {
                            break;
                        }
                    }
                    _ => break, // not our protocol: stop listening
                }
            }
        })
    });
    let mut line = serde_json::to_vec(&request).unwrap_or_default();
    line.push(b'\n');
    let sent = child.stdin.take().is_some_and(|mut pipe| pipe.write_all(&line).is_ok());

    if sent {
        supervise(&mut out, &events, pid, probe.deadline, cancel);
    }
    // A worker that ends by itself closes the pipe just before it exits; give it a moment so the real
    // exit code is recorded, then remove whatever is left.
    let settle = Instant::now();
    let mut exit = child.try_wait().ok().flatten();
    while exit.is_none() && matches!(out.status, Status::Crashed | Status::WorkerError) && settle.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
        exit = child.try_wait().ok().flatten();
    }
    drop(job);
    let _ = child.kill();
    let _ = child.wait();
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    if out.status == Status::Crashed {
        out.code = exit.and_then(|e| e.code());
    }
    if system::suspended_ms() - slept_before > 500 && out.status != Status::Cancelled {
        out.status = Status::SleptDuringTest;
    }
    out
}

fn supervise(out: &mut Outcome, events: &std::sync::mpsc::Receiver<Event>, pid: u32, deadline: Duration, cancel: &AtomicBool) {
    // Setup gets its own allowance so a slow process start is not blamed on the handler.
    let mut limit = Instant::now() + deadline.max(Duration::from_secs(10));
    let mut last_window_check = Instant::now();
    loop {
        match events.recv_timeout(POLL) {
            Ok(Event::Begin { phase }) => {
                out.phase = Some(phase);
                match phase {
                    Phase::Activation => limit = Instant::now() + deadline,
                    Phase::Release => limit = Instant::now() + RELEASE_GRACE,
                    _ => {}
                }
            }
            Ok(Event::End { phase, us }) => {
                let us = us.max(0.0);
                match phase {
                    Phase::Setup => out.setup_us = Some(us),
                    Phase::Activation => out.activation_us = Some(us),
                    Phase::Initialization => out.initialization_us = Some(us),
                    Phase::MenuConstruction => out.construction_us = Some(us),
                    Phase::Release => {}
                }
            }
            Ok(Event::Failed { phase, hresult }) => {
                out.phase = Some(phase);
                out.code = Some(hresult);
                out.status = if phase == Phase::Setup { Status::WorkerError } else { Status::Failed };
                return;
            }
            Ok(Event::Refused) => {
                out.status = Status::Refused;
                return;
            }
            Ok(Event::Done { items }) => {
                // Only a full set of phases is a measurement.
                if out.total_us().is_some() {
                    out.status = Status::Completed;
                    out.items = Some(items);
                }
            }
            Ok(Event::Released) => {
                out.released = true;
                out.phase = None;
                return;
            }
            Err(RecvTimeoutError::Disconnected) => {
                if out.status != Status::Completed && !matches!(out.phase, None | Some(Phase::Setup)) {
                    out.status = Status::Crashed;
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if out.status != Status::Completed {
            if cancel.load(Ordering::Relaxed) {
                out.status = Status::Cancelled;
                return;
            }
            if last_window_check.elapsed() > Duration::from_millis(100) {
                last_window_check = Instant::now();
                if has_visible_window(pid) {
                    out.status = Status::ShowedWindow;
                    return;
                }
            }
        }
        if Instant::now() > limit {
            if out.status != Status::Completed {
                out.status = if matches!(out.phase, None | Some(Phase::Setup)) { Status::WorkerError } else { Status::TimedOut };
            }
            return;
        }
    }
}
