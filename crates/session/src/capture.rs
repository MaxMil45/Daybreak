//! Asks Windows for its sleep report. Only Windows' own `powercfg` gets administrator rights, never Daybreak,
//! and only after the person agrees in the Windows prompt.

use crate::Res;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HWND, WAIT_OBJECT_0};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NO_CONSOLE, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows_core::{HRESULT, HSTRING, PCWSTR};

/// The most Windows keeps.
pub const DAYS: u32 = 28;
const LIMIT: Duration = Duration::from_secs(300);

fn system32() -> PathBuf {
    let mut buffer = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    PathBuf::from(String::from_utf16_lossy(&buffer[..n.min(buffer.len())]))
}
fn arguments(output: &Path) -> String {
    format!("/sleepstudy /output \"{}\" /xml /duration {DAYS}", output.display())
}

/// Runs a program without a window and waits for it. `None` when the person said no to the Windows prompt.
/// `owner` is the window the prompt belongs to, or 0.
fn run(program: &Path, arguments: &str, elevated: bool, owner: isize, limit: Duration) -> Res<Option<u32>> {
    let (program, arguments) = (HSTRING::from(program.as_os_str()), HSTRING::from(arguments));
    let verb = HSTRING::from(if elevated { "runas" } else { "open" });
    // Without NO_UI a missing program shows an error box and then looks like a refusal. The permission prompt still shows.
    // The shell wants a thread of its own kind, so this never changes the caller's.
    let work = move || unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_NO_CONSOLE | SEE_MASK_FLAG_NO_UI,
            hwnd: HWND(owner as *mut _),
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(program.as_ptr()),
            lpParameters: PCWSTR(arguments.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        let started = ShellExecuteExW(&mut info);
        let result = match started {
            Err(e) if e.code() == HRESULT::from(ERROR_CANCELLED) => Ok(None),
            Err(_) => Err("Windows did not start its report tool.".to_string()),
            Ok(()) if info.hProcess.is_invalid() => Err("Windows did not start its report tool.".into()),
            Ok(()) => {
                let mut code = 0;
                let ended = WaitForSingleObject(info.hProcess, limit.as_millis() as u32) == WAIT_OBJECT_0;
                let read = GetExitCodeProcess(info.hProcess, &mut code).is_ok();
                let _ = CloseHandle(info.hProcess);
                if ended && read { Ok(Some(code)) } else { Err("Windows is taking too long to make the report. Try again later.".into()) }
            }
        };
        if com.is_ok() {
            CoUninitialize();
        }
        result
    };
    std::thread::spawn(work).join().unwrap_or_else(|_| Err("Windows did not start its report tool.".into()))
}

fn read(path: &Path) -> Res<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(sleep_import::MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| "Windows finished, but left no report Daybreak can read.")?;
    Ok(bytes)
}

/// The report Windows made, or `None` when the person said no. The file is deleted once it has been read.
pub fn report(data_dir: &Path, owner: isize) -> Res<Option<Vec<u8>>> {
    std::fs::create_dir_all(data_dir).map_err(|_| "Daybreak could not use its data folder.")?;
    let path = data_dir.join(format!("sleep-report-{}-{}.xml", std::process::id(), crate::now_utc()));
    let result = match run(&system32().join("powercfg.exe"), &arguments(&path), true, owner, LIMIT) {
        Ok(Some(0)) => read(&path).map(Some),
        Ok(Some(_)) => Err("Windows could not make the report. This can happen when the PC has no Modern Standby or has not slept yet.".into()),
        Ok(None) => Ok(None),
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(&path);
    result
}

/// Removes a report left behind when Daybreak was closed while Windows was still writing it.
pub fn clean(data_dir: &Path) {
    for entry in std::fs::read_dir(data_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("sleep-report-") && name.ends_with(".xml") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_asks_for_every_day_windows_keeps() {
        assert!(system32().join("powercfg.exe").is_file());
        assert_eq!(arguments(Path::new("C:\\a b\\r.xml")), "/sleepstudy /output \"C:\\a b\\r.xml\" /xml /duration 28");
    }

    // Everything but the administrator prompt, which needs a person.
    #[test]
    fn a_program_is_waited_for_and_its_exit_code_is_read() {
        let cmd = system32().join("cmd.exe");
        assert_eq!(run(&cmd, "/c exit 5", false, 0, Duration::from_secs(20)), Ok(Some(5)));
        assert!(run(&system32().join("daybreak-missing.exe"), "", false, 0, Duration::from_secs(20)).is_err());
        assert!(run(&cmd, "/c ping -n 4 127.0.0.1", false, 0, Duration::from_millis(200)).unwrap_err().contains("too long"));
    }

    #[test]
    fn only_leftover_reports_are_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["sleep-report-1-2.xml", "daybreak.db", "sleepstudy.xml"] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        clean(dir.path());
        assert!(!dir.path().join("sleep-report-1-2.xml").exists());
        assert!(dir.path().join("daybreak.db").exists() && dir.path().join("sleepstudy.xml").exists());
        assert!(read(&dir.path().join("none.xml")).is_err());
    }
}
