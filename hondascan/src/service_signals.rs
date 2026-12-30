//! Display-only groups from HDS can_signal_parts. A symbol alone is ambiguous.
//! This filter never expands the ECU's normal data list or authorizes a procedure.
pub fn selected(system: &str, did: u32, symbol: &str) -> bool {
    matches!(
        (system, did, symbol),
        ("CANFI", 0x2610 | 0x2620, "NE" | "VSP" | "TW")
            | ("CANFI", 0x2660, "IDLBLC" | "SCS")
            | ("CANFI", 0x2661, "IALSTAT" | "ATNP")
            | ("CANCVT", 0x2301 | 0x2311, "TW" | "VSP")
            | ("CANCVT", 0x2321 | 0x2331, "SCS")
            | ("CANCVT", 0x2340, "PBFBSS" | "PCLNMODE" | "PCLNERR")
            | ("CANSRS", 0x8000, "SRSEQPVAR8")
            | ("IDAS", 0xA830, "CAM_AIM_METHOD")
            | ("IDAS", 0xA80A, "AIMSTATRADAR2")
    )
}

pub fn context(system: &str) -> &'static str {
    match system {
        "CANFI" => "Idle air and throttle learning are separate. Neither verifies a reset or a throttle position check.",
        "CANCVT" => "Compare the learning state and error with the feedback flag after restart. A stage alone cannot verify storage.",
        "CANSRS" => "The equipment signal identifies SRS control when positive. It does not indicate deployment or verify a separate hood controller.",
        "IDAS" => "The camera method describes menu availability. Radar aiming status cannot confirm camera alignment.",
        _ => "",
    }
}
