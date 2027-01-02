//! Display-only groups from HDS can_signal_parts. A symbol alone is ambiguous.
//! This filter never expands the ECU's normal data list or authorizes a procedure.
pub fn selected(system: &str, did: u32, symbol: &str) -> bool {
    matches!(
        (system, did, symbol),
        ("CANFI", 0x2610 | 0x2620, "NE" | "VSP" | "TW" | "ABSTH")
            | ("CANFI", 0x2612 | 0x2622, "TH-1" | "TH-2" | "RELTHW" | "THICMD")
            | ("CANFI", 0x2660, "IDLBLC" | "IDLING" | "SCS")
            | ("CANFI", 0x2661, "IALSTAT" | "TRGIDL" | "ATNP")
            | ("CANCVT", 0x2301 | 0x2311, "TW" | "VSP" | "NEW")
            | ("CANCVT", 0x2321 | 0x2331, "SCS" | "ATPP" | "ATPN" | "ATPD" | "BRKSW")
            | ("CANCVT", 0x2340, "PBFBSS" | "PCLNMODE" | "PCLNERR" | "PCLNERMD")
            | ("CANSRS", 0x8000, "SRSEQPVAR8")
            | ("CANSRS", 0x8004, "PUHWLSTATUS" | "PUHLPCSSTATUS" | "PUHCPCSSTATUS" | "PUHRPCSSTATUS" | "PUHLCPCSSTATUS" | "PUHRCPCSSTATUS")
            | ("CANSRS", 0x8008, "PUHNLDTCT" | "PUHNLWARN" | "PUHNRDTCT" | "PUHNRWARN"
                | "TCSTATLC" | "TCSTATLP" | "TCSTATRC" | "TCSTATRP")
            | ("IDAS", 0xA800, "ECU-ID5")
            | ("IDAS", 0xA852, "Direction")
            | ("IDAS", 0xA830, "CAM_AIM_METHOD" | "CAM_TEMP")
            | ("IDAS", 0xA80A, "AIMSTATRADAR2")
    )
}

pub fn context(system: &str) -> &'static str {
    match system {
        "CANFI" => "Idle air and throttle learning are separate. Neither verifies a reset or a throttle position check.",
        "CANCVT" => "Compare the learning state and error with the feedback flag after restart. A stage alone cannot verify storage.",
        "CANSRS" => "A positive equipment signal selects SRS. Hood fault counters cannot establish deployment or identify a separate controller.",
        "IDAS" => "The camera method describes menu availability. Radar direction and status cannot confirm camera alignment.",
        _ => "",
    }
}

// HDS Pop_Up_Hood.umf sub_14cf, IDAS_app.umf AdjustmentMenu (0x9e6)
// and EAT_SOL_TST.umf CVT_SCFL.TestMode sub_194f2. These are display
// interpretations only. Never infer equipment from a missing byte.
pub fn note(system: &str, did: u32, symbol: &str, value: Option<f64>) -> Option<&'static str> {
    let byte = value.filter(|v| (0.0..=255.0).contains(v) && v.fract() == 0.0)? as u8;
    let note = match (system, did, symbol, byte) {
        ("CANSRS", 0x8000, "SRSEQPVAR8", 1..) => "SRS controls the pop-up hood. Check SRS trouble codes.",
        ("IDAS", 0xA830, "CAM_AIM_METHOD", 1..) => "HDS lists dynamic camera aiming for this method.",
        ("CANCVT", 0x2340, "PCLNMODE", 32) => "First learning step reached",
        ("CANCVT", 0x2340, "PCLNMODE", 130) => "Second learning step reached",
        ("CANCVT", 0x2340, "PCLNMODE", 132) => "Learning stopped. Check the feedback learning error code.",
        _ => return None,
    };
    Some(note)
}

// HDS FICLEAR.CheckParam and EAT_SOL_TST.CVT_SCFL.TestMode.
// Report individual blockers only. No combination grants permission.
pub fn condition(system: &str, did: u32, symbol: &str, unit: &str, value: Option<f64>) -> Option<&'static str> {
    let x = value.filter(|x| x.is_finite())?;
    match (system, did, symbol, unit) {
        ("CANFI", 0x2610 | 0x2620, "NE", "RPM") if x > 0.0 =>
            Some("Engine speed is above zero. Reset and throttle checks require engine stop."),
        ("CANFI", 0x2610 | 0x2620, "VSP", "km/h") if x > 0.0 =>
            Some("Vehicle speed is above zero. Reset requires a stationary vehicle."),
        ("CANCVT", 0x2301 | 0x2311, "TW", "degC" | "°C") if !(80.0..=105.0).contains(&x) =>
            Some("Coolant temperature is outside the HDS learning range of 80–105 °C."),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conditions_require_the_hds_group_and_native_units() {
        for (value, blocked) in [(79.0, true), (80.0, false), (105.0, false), (106.0, true)] {
            assert_eq!(condition("CANCVT", 0x2301, "TW", "degC", Some(value)).is_some(), blocked);
        }
        assert!(condition("CANCVT", 0x2301, "TW", "V", Some(1.0)).is_none());
        assert!(condition("CANFI", 0x2610, "TW", "degC", Some(1.0)).is_none());
        assert!(condition("CANFI", 0x2610, "NE", "RPM", None).is_none());
        assert!(condition("CANFI", 0x2610, "NE", "RPM", Some(800.0)).is_some());
        assert!(condition("CANFI", 0x2620, "VSP", "km/h", Some(1.0)).is_some());
    }
}
