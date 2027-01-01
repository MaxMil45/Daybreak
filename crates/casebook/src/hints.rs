//! What a person could look at next for something Windows listed as active during sleep.
//!
//! The list says how long an item was active, not what it cost. These are places to look, never causes.

use sleep_import::Activity;

/// Microsoft's own report starts to colour an item at this share of the time.
const WORTH_A_LOOK_PCT: f64 = 5.0;

pub fn check(a: &Activity) -> &'static str {
    if a.active_percent.is_some_and(|p| p < WORTH_A_LOOK_PCT) {
        return "Active for under 5% of the time. Look at longer items first.";
    }
    let name = a.name.to_ascii_lowercase();
    match a.kind.to_ascii_lowercase().as_str() {
        "fx device" | "device" => "See whether the PC maker or Windows Update has a newer driver for this device.",
        "activator" if name == "bi" || name.contains("background") || name.contains("broker") => {
            "This is how Windows runs background tasks for apps. In Settings › Apps, limit background use for apps you do not need overnight."
        }
        "activator" => "If you know this program, close it or stop it running in the background for one night, then compare.",
        "networking" => "Turn on airplane mode for one night, then compare.",
        "processor" => "Close the programs you usually leave open for one night, then compare.",
        "pdc phase" => "This is Windows going into or out of sleep. There is no setting to change.",
        "soc subsystem" | "pep pre-veto" => "This is part of the PC’s own hardware. See whether the PC maker has newer firmware or chipset drivers.",
        _ => "Daybreak has no advice for this type.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(name: &str, kind: &str, active_percent: Option<f64>) -> Activity {
        Activity { name: name.into(), kind: kind.into(), active_percent, active_ms: None }
    }

    #[test]
    fn each_type_windows_uses_has_advice_that_names_no_cause() {
        let kinds = ["Fx Device", "Device", "Activator", "Networking", "Processor", "PDC Phase", "SoC Subsystem", "PEP Pre-Veto"];
        for kind in kinds {
            let text = check(&item("x", kind, Some(12.0)));
            assert!(!text.contains("no advice"), "{kind}");
            for word in ["caused", "because", "drain", "fault", "due to"] {
                assert!(!text.contains(word), "{kind}: {word}");
            }
        }
        assert!(check(&item("x", "Other", None)).contains("no advice"));
    }

    #[test]
    fn short_activity_is_not_worth_chasing_but_an_unknown_share_is() {
        assert!(check(&item("x", "Fx Device", Some(4.9))).contains("under 5%"));
        assert!(check(&item("x", "Fx Device", Some(5.0))).contains("driver"));
        assert!(check(&item("x", "Fx Device", None)).contains("driver"));
        assert!(check(&item("BI", "Activator", Some(20.0))).contains("background tasks"));
        assert!(check(&item("Cloud Box", "Activator", Some(20.0))).contains("this program"));
    }
}
