//! Tells the session when Windows suspends and when a person wakes the PC.
//!
//! Two sources: the suspend messages, and the Windows log for Modern Standby PCs, where desktop programs may get no message.

use session::Session;
use std::ffi::c_void;
use std::sync::{Arc, OnceLock};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Power::{PowerRegisterSuspendResumeNotification, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS};
use windows::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND};

static SESSION: OnceLock<Arc<Session>> = OnceLock::new();

unsafe extern "system" fn changed(_context: *const c_void, event: u32, _setting: *const c_void) -> u32 {
    if let Some(session) = SESSION.get() {
        match event {
            PBT_APMSUSPEND => session.on_suspend(),
            // Sent when the wake came from a person. Maintenance wakes only send the "automatic" event.
            PBT_APMRESUMESUSPEND => session.on_resume(),
            _ => {}
        }
    }
    0
}

/// Returns false when neither source works; wake tests are then unavailable.
pub fn watch(session: Arc<Session>) -> bool {
    let logged = session.clone();
    let log = session::pc::modern_standby() == Some(true) && session::standby::subscribe(false, move |exit| logged.on_standby_exit(exit));
    messages(session) || log
}

fn messages(session: Arc<Session>) -> bool {
    let _ = SESSION.set(session);
    // Both live as long as the process.
    let parameters = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(changed), Context: std::ptr::null_mut() }));
    let mut registration = std::ptr::null_mut();
    unsafe { PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK, HANDLE((&raw mut *parameters).cast()), &mut registration) }.is_ok()
}
