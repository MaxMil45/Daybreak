//! Modern Standby wakes, read from the Windows System log.
//!
//! Windows does not promise desktop programs a suspend message on Modern Standby PCs. It does log the end of every
//! standby session, and that log is readable without administrator rights.

use std::ffi::c_void;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, WIN32_ERROR};
use windows::Win32::System::EventLog::{
    EvtRender, EvtRenderEventXml, EvtSubscribe, EvtSubscribeActionDeliver, EvtSubscribeStartAtOldestRecord, EvtSubscribeToFutureEvents,
    EVT_HANDLE, EVT_SUBSCRIBE_NOTIFY_ACTION,
};
use windows_core::{w, HRESULT};

/// Kernel-Power 507: "The system is exiting Modern Standby".
const QUERY: windows_core::PCWSTR = w!("*[System[Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=507]]");
/// Windows also logs standby sessions of a fraction of a second when the screen goes off and on again.
const MIN_SLEEP_MS: i64 = 1_000;
/// Used only when Windows does not say how long the sleep part lasted.
const MIN_SESSION_MS: i64 = 60_000;

/// One finished Modern Standby session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StandbyExit {
    pub entered_ms: i64,
    pub exit_ms: i64,
    /// False when the screen was off but the PC never went to sleep.
    pub slept: bool,
}

pub fn parse(xml: &str) -> Option<StandbyExit> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let data = |name: &str| doc.descendants().find(|n| n.tag_name().name() == "Data" && n.attribute("Name") == Some(name)).and_then(|n| n.text());
    let ms = |name: &str| data(name).and_then(|t| t.parse::<i64>().ok()).map(|us| us / 1_000);
    let time = doc.descendants().find(|n| n.tag_name().name() == "TimeCreated")?.attribute("SystemTime")?;
    let exit_ms = chrono::DateTime::parse_from_rfc3339(time).ok()?.timestamp_millis();
    let duration = ms("DurationInUs")?.max(0);
    let slept = match (data("SleepEntered"), ms("SleepDurationInUs")) {
        (Some("false"), _) => false,
        (_, Some(sleep)) => sleep >= MIN_SLEEP_MS,
        _ => duration >= MIN_SESSION_MS,
    };
    Some(StandbyExit { entered_ms: exit_ms - duration, exit_ms, slept })
}

type Callback = Box<dyn Fn(StandbyExit) + Send + Sync>;

unsafe fn render(event: EVT_HANDLE) -> Option<String> {
    let (mut used, mut properties) = (0u32, 0u32);
    let size = EvtRender(None, event, EvtRenderEventXml.0, 0, None, &mut used, &mut properties);
    if size.err()?.code() != HRESULT::from(ERROR_INSUFFICIENT_BUFFER) || used > 1 << 20 {
        return None;
    }
    let mut buffer = vec![0u16; used as usize / 2 + 1];
    EvtRender(None, event, EvtRenderEventXml.0, buffer.len() as u32 * 2, Some(buffer.as_mut_ptr().cast()), &mut used, &mut properties).ok()?;
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

unsafe extern "system" fn delivered(action: EVT_SUBSCRIBE_NOTIFY_ACTION, context: *const c_void, event: EVT_HANDLE) -> u32 {
    if action == EvtSubscribeActionDeliver {
        if let Some(exit) = render(event).as_deref().and_then(parse) {
            (*context.cast::<Callback>())(exit);
        }
    }
    WIN32_ERROR(0).0
}

/// Calls back for each standby session that ends, for as long as the process lives. `past` also replays those already logged.
/// Returns false when Windows refuses.
pub fn subscribe(past: bool, callback: impl Fn(StandbyExit) + Send + Sync + 'static) -> bool {
    let context: *mut Callback = Box::into_raw(Box::new(Box::new(callback)));
    let start = if past { EvtSubscribeStartAtOldestRecord } else { EvtSubscribeToFutureEvents };
    match unsafe { EvtSubscribe(None, None, w!("System"), QUERY, None, Some(context.cast()), Some(delivered), start.0) } {
        Ok(_) => true, // never closed, so the callback stays valid
        Err(_) => {
            drop(unsafe { Box::from_raw(context) });
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(data: &str) -> String {
        format!(
            "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><EventID>507</EventID><TimeCreated SystemTime='2027-01-01T13:04:44.4175526Z'/></System><EventData>{data}</EventData></Event>"
        )
    }

    #[test]
    fn only_a_session_that_reached_sleep_counts() {
        let exit = parse(&event("<Data Name='DurationInUs'>4744000110</Data><Data Name='SleepEntered'>true</Data><Data Name='SleepDurationInUs'>4738986743</Data>")).unwrap();
        assert_eq!((exit.exit_ms, exit.exit_ms - exit.entered_ms, exit.slept), (1_798_808_684_417, 4_744_000, true));
        for awake in [
            "<Data Name='DurationInUs'>579825</Data><Data Name='SleepEntered'>false</Data><Data Name='SleepDurationInUs'>0</Data>",
            "<Data Name='DurationInUs'>401606063</Data><Data Name='SleepEntered'>false</Data><Data Name='SleepDurationInUs'>0</Data>",
            "<Data Name='DurationInUs'>418390</Data><Data Name='SleepEntered'>true</Data><Data Name='SleepDurationInUs'>97418</Data>",
            "<Data Name='DurationInUs'>30000000</Data>",
        ] {
            assert!(!parse(&event(awake)).unwrap().slept, "{awake}");
        }
        // Older versions of Windows log only the length.
        assert!(parse(&event("<Data Name='DurationInUs'>90000000</Data>")).unwrap().slept);
        assert_eq!(parse(&event("")), None);
        assert_eq!(parse("not xml"), None);
    }

    #[test]
    fn windows_lets_an_ordinary_user_subscribe() {
        let (send, seen) = std::sync::mpsc::channel();
        let send = std::sync::Mutex::new(send);
        assert!(subscribe(true, move |e| {
            let _ = send.lock().unwrap().send(e);
        }));
        // A PC without Modern Standby has none. Every one that does arrive must make sense.
        while let Ok(e) = seen.recv_timeout(std::time::Duration::from_secs(2)) {
            assert!(e.entered_ms <= e.exit_ms && e.exit_ms > 1_500_000_000_000, "{e:?}");
            println!("{e:?}");
        }
    }
}
