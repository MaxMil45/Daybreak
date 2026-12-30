//! Small read-only facts about this process and PC.

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Unknown counts as elevated, so a failed check refuses to run handlers.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return true;
        }
        let mut info = TOKEN_ELEVATION::default();
        let mut size = 0;
        let ok = GetTokenInformation(token, TokenElevation, Some((&raw mut info).cast()), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut size);
        let _ = CloseHandle(token);
        ok.is_err() || info.TokenIsElevated != 0
    }
}

/// Time in ms the PC has spent suspended since boot, as far as Windows accounts for it.
pub fn suspended_ms() -> i64 {
    use windows::Win32::System::WindowsProgramming::{QueryInterruptTime, QueryUnbiasedInterruptTime};
    let all;
    let mut awake = 0u64;
    unsafe {
        all = QueryInterruptTime();
        let _ = QueryUnbiasedInterruptTime(&mut awake);
    }
    (all.saturating_sub(awake) / 10_000) as i64
}
