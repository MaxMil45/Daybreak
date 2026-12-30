//! Facts recorded with a test. No network, user or device names.

use windows::Win32::NetworkManagement::IpHelper::GetNetworkConnectivityHint;
use windows::Win32::Networking::WinSock::{
    NetworkConnectivityLevelHintConstrainedInternetAccess, NetworkConnectivityLevelHintInternetAccess, NetworkConnectivityLevelHintLocalAccess,
    NetworkConnectivityLevelHintNone, NL_NETWORK_CONNECTIVITY_HINT,
};
use windows::Win32::System::Power::{GetPwrCapabilities, GetSystemPowerStatus, SYSTEM_POWER_CAPABILITIES, SYSTEM_POWER_STATUS};
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, UOI_NAME};

fn power() -> Option<SYSTEM_POWER_STATUS> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    Some(s)
}
pub fn on_ac() -> Option<bool> {
    match power()?.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
/// `None` when Windows does not know.
pub fn has_battery() -> Option<bool> {
    match power()?.BatteryFlag {
        255 => None,
        f => Some(f & 128 == 0),
    }
}

/// Whether this PC has Modern Standby. Asks Windows directly, so the display language does not matter.
pub fn modern_standby() -> Option<bool> {
    let mut c = SYSTEM_POWER_CAPABILITIES::default();
    unsafe { GetPwrCapabilities(&mut c) }.then_some(c.AoAc)
}

pub fn network() -> Option<String> {
    let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
    if unsafe { GetNetworkConnectivityHint(&mut hint) }.is_err() {
        return None;
    }
    let level = hint.ConnectivityLevel;
    let text = if level == NetworkConnectivityLevelHintInternetAccess {
        "online"
    } else if level == NetworkConnectivityLevelHintConstrainedInternetAccess {
        "limited"
    } else if level == NetworkConnectivityLevelHintLocalAccess {
        "local only"
    } else if level == NetworkConnectivityLevelHintNone {
        "offline"
    } else {
        return None;
    };
    Some(text.into())
}

pub fn os_build() -> Option<String> {
    let key = windows_registry::LOCAL_MACHINE.open("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion").ok()?;
    Some(format!("{}.{}", key.get_string("CurrentBuildNumber").ok()?, key.get_u32("UBR").ok()?))
}

/// True only when the normal desktop is receiving input. A locked PC shows a different desktop.
pub fn unlocked() -> bool {
    unsafe {
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else { return false };
        let mut name = [0u16; 64];
        let read = GetUserObjectInformationW(windows::Win32::Foundation::HANDLE(desktop.0), UOI_NAME, Some(name.as_mut_ptr().cast()), 128, None).is_ok();
        let _ = CloseDesktop(desktop);
        read && String::from_utf16_lossy(&name).trim_end_matches('\0').eq_ignore_ascii_case("Default")
    }
}

/// Names that must never appear in an exported file.
pub fn private_words() -> Vec<String> {
    let mut words: Vec<String> = ["USERNAME", "COMPUTERNAME", "USERDOMAIN"].iter().filter_map(|k| std::env::var(k).ok()).collect();
    if let Some(home) = std::env::var_os("USERPROFILE") {
        words.extend(std::path::Path::new(&home).file_name().map(|n| n.to_string_lossy().into_owned()));
    }
    words.retain(|w| w.chars().count() >= 3);
    words.sort_by_key(|w| std::cmp::Reverse(w.len()));
    words.dedup();
    words
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_says_whether_this_pc_has_modern_standby() {
        assert!(super::modern_standby().is_some());
    }
}
