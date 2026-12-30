//! Bi-directional (actuator) tests: the whitelist, the conditions and the UDS IOControlByIdentifier (0x2F) encoding.
//! Port of hondascan/actuator.py.
//!
//! STATUS: written against HDS's decompiled code and a strict fake ECU; never sent to a real car. Authorization and
//! conditions: only tests HDS itself defines, whitelisted per system and test,
//! `confirm: true` on every request, a time limit, control handed back at the end, on any error and on disconnect, only with
//! the car stationary and the conditions HDS checks, and a fake at least as strict as the ECU. Wire form
//! (actuators.py): `2F <id hi> <id lo> <option> [<value hi> <value lo>]`; option 3 = shortTermAdjustment with a
//! 16-bit value, option 0 = returnControlToECU. Tests that change stored data are not actuator tests and are not listed.
use crate::hexfmt::hex;
use crate::livedata::{Raw, Reading};
use std::collections::HashMap;
use std::fmt;

pub const IO_CONTROL: u8 = 0x2F;
pub const RETURN_CONTROL: u8 = 0x00;
pub const SHORT_TERM: u8 = 0x03;

#[derive(Debug, Clone, PartialEq)]
pub struct IoRefused(pub String);

impl fmt::Display for IoRefused {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for IoRefused {}

fn refuse<T>(s: String) -> Result<T, IoRefused> {
    Err(IoRefused(s))
}

/// What a condition reads from the live signals: raw equals a number, the value lies in a range, or the engine computer is
/// not refusing forced control.
#[derive(Debug, Clone, Copy)]
pub enum Check {
    Eq(&'static str, u64),
    AllEq(&'static [(&'static str, u64)]),
    Between(&'static str, f64, f64),
    NoSftRejection,
}

/// The SDARJC codes HDS stops a test for (PGM_FI_UTILS.SftRjctIgnoreList's switch, entry 0x362e); it ignores every other one.
pub fn sft_rejects(code: u64) -> bool {
    matches!(code, 1..=15 | 32 | 33 | 35..=38 | 63..=67 | 127)
}

impl Check {
    /// readings: {symbol: Reading}
    pub fn holds(&self, rs: &HashMap<String, Reading>) -> bool {
        let raw = |sym: &str| match rs.get(sym).and_then(|r| r.raw.as_ref()) {
            Some(Raw::One(b)) => b.as_u64(),
            _ => None,
        };
        match *self {
            Check::Eq(sym, want) => raw(sym) == Some(want),
            Check::AllEq(items) => items.iter().all(|&(sym, want)| raw(sym) == Some(want)),
            Check::Between(sym, lo, hi) => rs.get(sym).and_then(|r| r.value).is_some_and(|v| lo <= v && v <= hi),
            // A non-zero EXECMD means forced control is accepted and HDS does not look at the code. Either signal unread fails.
            Check::NoSftRejection => match (raw("EXECMD"), raw("SDARJC")) {
                (Some(command), Some(code)) => command != 0 || !sft_rejects(code),
                _ => false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Condition {
    pub name: &'static str,
    pub symbols: &'static [&'static str], // live signals (database symbols of the test's system) the check reads
    pub text: &'static str,                // what HDS checks, for the person
    pub check: Check,
}

macro_rules! meter_item_condition {
    ($n:literal, $sym:literal) => {
        Condition {
            name: concat!("meter_item", $n, "_enabled"),
            symbols: &[$sym],
            text: concat!("US smart-maintenance item ", $n, " offered (HDS's USM_Item menu: METER,", $sym, " = 1)"),
            check: Check::Eq($sym, 1),
        }
    };
}

// HDS's shared checks (PGM_FI_UTILS in the decompiled apps). EngNotRun: engine speed zero with the ignition on; ShiftCheck: the
// ATNP signal reads 1 (park/neutral), else HDS asks the person to put the car in park; BattVltgChk(lo, hi): battery in millivolts.
// The CVT checks are CVT_ISL's own (`sub_ab41`/`sub_aa62`, EAT_SOL_TST 4198-4268): on CAN it reads CVT,ATPP (not ATNP) and
// CVT,NEW (engine speed) instead of PGM-FI,NE.
pub const CONDITIONS: [Condition; 26] = [
    Condition { name: "not_rejected", symbols: &["EXECMD", "SDARJC"], text: "the engine computer is not refusing the test (HDS SftRejection: PGM-FI,EXECMD and SDARJC)", check: Check::NoSftRejection },
    Condition { name: "engine_off", symbols: &["NE"], text: "engine not running (HDS EngNotRun: engine speed 0, ignition on)", check: Check::Between("NE", 0.0, 0.0) },
    Condition { name: "stationary", symbols: &["VSP"], text: "vehicle speed 0", check: Check::Between("VSP", 0.0, 0.0) },
    Condition { name: "park", symbols: &["ATNP"], text: "transmission in park (HDS ShiftCheck: ATNP = 1)", check: Check::Eq("ATNP", 1) },
    Condition { name: "ac_off", symbols: &["ACS"], text: "air conditioner switch off (HDS checks PGM-FI,ACS = 0)", check: Check::Eq("ACS", 0) },
    Condition { name: "battery_10_5", symbols: &["VB"], text: "battery 10.5-20 V (HDS BattVltgChk 0x2904-0x4E20 mV)", check: Check::Between("VB", 10.5, 20.0) },
    Condition { name: "battery_10", symbols: &["VB"], text: "battery above 10 V (HDS CANABS_BRAKEPAD StartMsg: HONDA ABS,VB must exceed 0x2710 mV)", check: Check::Between("VB", 10.01, 20.0) }, // HDS refuses at 10.0 V or below, so 10.0 itself fails: 10.01 is the lowest reading the 0.1 V signal can show above it
    Condition { name: "battery_8", symbols: &["VB"], text: "battery 8-20 V (HDS BattVltgChk 0x1F40-0x4E20 mV)", check: Check::Between("VB", 8.0, 20.0) },
    Condition { name: "cvt_park", symbols: &["ATPP"], text: "transmission in park (HDS CVT_ISL sub_ab41: CVT,ATPP = 1)", check: Check::Eq("ATPP", 1) },
    Condition { name: "cvt_engine_off", symbols: &["NEW"], text: "engine not running (HDS CVT_ISL sub_aa62: CVT,NEW = 0)", check: Check::Between("NEW", 0.0, 0.0) },
    // CANEPS's own engine-speed signal: HDS STENDLEARN sub_53ce reads EPS,ZNE with qType 10 and waits until >= 0x7a120
    // (500 rpm in milli-rpm); converter 745 is 40 rpm per raw count (DID 0x480A byte 10). EPSSTANGCLR's notice states
    // "1. Stop the engine." so the same signal must read 0 rpm. Do not reuse PGM-FI,NE here: the EPS ECU answers its own
    // DID 0x480A on any vehicle whose CANEPS supports it.
    Condition { name: "eps_engine_running", symbols: &["ZNE"], text: "engine running at 500 rpm or more (HDS STENDLEARN sub_53ce: CANEPS,ZNE >= 0x7A120 milli-rpm = 500 rpm, DID 0x480A byte 10)", check: Check::Between("ZNE", 500.0, 10200.0) },
    Condition { name: "eps_engine_off", symbols: &["ZNE"], text: "engine not running (HDS EPSSTANGCLR notice: 1. Stop the engine; CANEPS,ZNE = 0 rpm, DID 0x480A byte 10)", check: Check::Between("ZNE", 0.0, 0.0) },
    // HDS's USM_Item menu (sub_7231, Meterapp 2264-2286) offers items 1-7 only when their enable bit reads 1; item A
    // is always offered and needs no condition. The car's DID 0x7068 byte 7 = 0xF8 sets items 1-5 (IT6EN 0x04,
    // IT7EN 0x02, IT8EN 0x01 and byte 8's IT9EN are clear).
    meter_item_condition!(1, "OUT_USS_IT1EN"),
    meter_item_condition!(2, "OUT_USS_IT2EN"),
    meter_item_condition!(3, "OUT_USS_IT3EN"),
    meter_item_condition!(4, "OUT_USS_IT4EN"),
    meter_item_condition!(5, "OUT_USS_IT5EN"),
    meter_item_condition!(6, "OUT_USS_IT6EN"),
    meter_item_condition!(7, "OUT_USS_IT7EN"),
    // Separate EPB unit `EPBBPM_596_12` (`EPB_app.pseudo.txt` 405-659): sub_1aca checks all four wheel speeds
    // (`CANEPB` DID 0x4104 bytes 8-11, symbols C_FL_VW/C_FR_VW/C_RL_VW/C_RR_VW) equal 0 and `EPB,BATV` (DID 0x4101 byte
    // 26, 0.1 V per count, converter 233) above 0x2710 mV; sub_1d27 loops on `EPB,SPBL` (DID 0x4101 byte 23, raw byte)
    // and offers the 0x4152 enter branch only at 0x55 and the 0x4153 leave branch only at 0x96.
    Condition { name: "epb_wheels_stopped", symbols: &["C_FL_VW", "C_FR_VW", "C_RL_VW", "C_RR_VW"], text: "all four wheel speeds 0 (HDS EPB pad mode sub_1aca and EPB sensor calibration sub_2981: EPB,C_FL_VW, C_FR_VW, C_RL_VW and C_RR_VW = 0)", check: Check::AllEq(&[("C_FL_VW", 0), ("C_FR_VW", 0), ("C_RL_VW", 0), ("C_RR_VW", 0)]) },
    Condition { name: "epb_battery_10", symbols: &["BATV"], text: "battery above 10 V (HDS EPB pad mode sub_1aca: EPB,BATV must exceed 0x2710 mV, DID 0x4101 byte 26)", check: Check::Between("BATV", 10.01, 20.0) },
    Condition { name: "epb_spbl_55", symbols: &["SPBL"], text: "separate EPB unit in state 0x55 for the enter routine (HDS EPB pad mode sub_1d27: EPB,SPBL = 0x55, DID 0x4101 byte 23)", check: Check::Eq("SPBL", 0x55) },
    Condition { name: "epb_spbl_96", symbols: &["SPBL"], text: "separate EPB unit in state 0x96 for the leave routine (HDS EPB pad mode sub_1d27: EPB,SPBL = 0x96, DID 0x4101 byte 23)", check: Check::Eq("SPBL", 0x96) },
    // E-DPS (`EDPS_APP.pseudo.txt`): EDPS_COMMON.StopVehicle checks E-DPS,AHSVW1..4 (DID 0x6112 bytes 22-29, symbol
    // AHSVW1..4, converter 565) all 0; AIR_BLEED's RunEngine checks E-DPS,AHSNEN (DID 0x6112 bytes 8-9, converter 555,
    // qType 10) > 0x7A120 milli-rpm = 500 rpm. G_SENSOR_LRN checks DTC and StopVehicle only (no engine condition).
    Condition { name: "edps_wheels_stopped", symbols: &["AHSVW1", "AHSVW2", "AHSVW3", "AHSVW4"], text: "all four wheel speeds 0 (HDS EDPS_COMMON.StopVehicle: E-DPS,AHSVW1, AHSVW2, AHSVW3 and AHSVW4 = 0, DID 0x6112 bytes 22-29)", check: Check::AllEq(&[("AHSVW1", 0), ("AHSVW2", 0), ("AHSVW3", 0), ("AHSVW4", 0)]) },
    Condition { name: "edps_engine_running", symbols: &["AHSNEN"], text: "engine running above 500 rpm (HDS AIR_BLEED RunEngine: E-DPS,AHSNEN > 0x7A120 milli-rpm = 500 rpm, DID 0x6112 bytes 8-9)", check: Check::Between("AHSNEN", 500.01, 10200.0) },
    // CANABS all-sensor calibration (`ABS.pseudo.txt` sub_1ec89): HDS waits while HONDA ABS,LFWSDAT is above 0;
    // hondascan is stricter and requires all four CANABS wheel-speed signals (DID 0x4004 bytes 8-11) to read 0.
    Condition { name: "abs_wheels_stopped", symbols: &["LFWSDAT", "RFWSDAT", "LRWSDAT", "RRWSDAT"], text: "all four wheel speeds 0 (HDS CANABS_ALLSENSOR sub_1ec89 waits while HONDA ABS,LFWSDAT is above 0; hondascan requires CANABS LFWSDAT, RFWSDAT, LRWSDAT and RRWSDAT = 0, DID 0x4004 bytes 8-11)", check: Check::AllEq(&[("LFWSDAT", 0), ("RFWSDAT", 0), ("LRWSDAT", 0), ("RRWSDAT", 0)]) },
];

pub fn condition(name: &str) -> Option<&'static Condition> {
    CONDITIONS.iter().find(|c| c.name == name)
}

#[derive(Debug, Clone, Copy)]
pub struct Test {
    pub key: &'static str,
    pub system: &'static str, // database system whose ECU is driven
    pub name: &'static str,
    pub did: u16,
    pub values: &'static [u16],        // the values HDS sends with option 3; nothing else is allowed
    pub conditions: &'static [&'static str], // names in CONDITIONS, all must hold at the start and at every refresh
    pub hold_s: f64,                   // time limit: control is handed back after this long
    pub source: &'static str,          // where HDS defines it
    pub state: &'static [&'static str], // live signals that show the effect (for the person; not a condition)
}

pub const TESTS: [Test; 4] = [
    Test {
        key: "radiator_fan", system: "CANFI", name: "Radiator fan", did: 0x013C, values: &[0, 1],
        conditions: &["engine_off", "park", "battery_10_5", "ac_off", "stationary", "not_rejected"], hold_s: 30.0,
        source: "PGMFI_INSP rad_fan_act (sub_290 loop, sub_616 checks): CM.IOControlByIdentifier(0x13C, 3, 0|1), release (0x13C, 0, 0)",
        state: &["FANH", "FANC", "DRFC"],
    },
    Test {
        key: "ac_clutch", system: "CANFI", name: "A/C compressor clutch", did: 0x014A, values: &[0, 1],
        conditions: &["engine_off", "park", "battery_8", "stationary", "not_rejected"], hold_s: 30.0,
        source: "PGMFI_INSP ac_comp_sw_act (sub_5925f loop, sub_59561 checks): CM.IOControlByIdentifier(0x14A, 3, 0|1), release (0x14A, 0, 0)",
        state: &["ACC"],
    },
    Test {
        key: "battery_fan", system: "CANFI", name: "12 V battery fan", did: 0x0163, values: &[0, 1],
        conditions: &["engine_off", "park", "battery_8", "stationary", "not_rejected"], hold_s: 30.0,
        source: "PGMFI_INSP batt_fan_test (batt_fan_test.$CODE loop, BATT_FAN_TEST.TestMode checks): CM.IOControlByIdentifier(0x163, 3, 1 - BFAN), release (0x163, 0, 0)",
        state: &["BFAN", "BFANR"],
    },
    // HDS has two entries for this solenoid, CLEVAP.PCSTest (PGMFI_INSP 13175-13252, gate sub_2144a(1) 12317-12383) and
    // CLEVAP.ELCMPCSTest (12041-12150, gate sub_20e30 12154-12229). Both send the same requests behind the same checks:
    // ShiftCheck, BattVltgChk(0x2904, 0x4E20), then a wait until PGM-FI,VSP reads 0. The ON button sends 1, OFF sends 0.
    Test {
        key: "purge_solenoid", system: "CANFI", name: "EVAP purge control solenoid", did: 0x0137, values: &[0, 1],
        conditions: &["engine_off", "park", "battery_10_5", "stationary", "not_rejected"], hold_s: 30.0,
        source: "PGMFI_INSP CLEVAP.PCSTest (loop 13199-13244, sub_2144a(1) checks): CM.IOControlByIdentifier(0x137, 3, 0|1), release (0x137, 0, 0)",
        state: &["DPCS"],
    },
];

pub fn test(key: &str) -> Option<&'static Test> {
    TESTS.iter().find(|t| t.key == key)
}

pub fn encode(did: u16, option: u8, value: Option<u32>) -> Result<Vec<u8>, IoRefused> {
    match option {
        SHORT_TERM => match value {
            Some(v) if v <= 0xFFFF => Ok(vec![IO_CONTROL, (did >> 8) as u8, (did & 0xFF) as u8, option, (v >> 8) as u8, (v & 0xFF) as u8]),
            _ => refuse("shortTermAdjustment needs a 16-bit value".into()),
        },
        RETURN_CONTROL => Ok(vec![IO_CONTROL, (did >> 8) as u8, (did & 0xFF) as u8, option]),
        _ => refuse(format!("IO control option {option} is not used by HDS for these tests")),
    }
}

/// (did, option, value or None) of a 0x2F request, or IoRefused.
pub fn decode(req: &[u8]) -> Result<(u16, u8, Option<u16>), IoRefused> {
    if req.len() < 4 || req[0] != IO_CONTROL {
        return refuse("not an IOControlByIdentifier request".into());
    }
    let (did, option) = ((req[1] as u16) << 8 | req[2] as u16, req[3]);
    if option == RETURN_CONTROL && req.len() == 4 {
        return Ok((did, option, None));
    }
    if option == SHORT_TERM && req.len() == 6 {
        return Ok((did, option, Some((req[4] as u16) << 8 | req[5] as u16)));
    }
    refuse(format!("malformed IO control request {}", hex(req)))
}

/// What a client may send as 0x2F: the whitelisted data identifiers, option 3 with a whitelisted value, option 0.
#[derive(Debug, Clone)]
pub struct IoPolicy {
    tests: Vec<Test>,
}

impl Default for IoPolicy {
    fn default() -> Self {
        IoPolicy { tests: TESTS.to_vec() }
    }
}

impl IoPolicy {
    /// The policy for exactly one whitelisted test: the run arms the client with it alone.
    pub fn single(test: Test) -> IoPolicy {
        IoPolicy { tests: vec![test] }
    }

    pub fn check(&self, req: &[u8]) -> Result<(), IoRefused> {
        let (did, option, value) = decode(req)?;
        let Some(test) = self.tests.iter().find(|t| t.did == did) else {
            return refuse(format!("0x{did:04X} is not an HDS-defined actuator test in the whitelist"));
        };
        if option == SHORT_TERM && !value.is_some_and(|v| test.values.contains(&v)) {
            let vals: Vec<String> = test.values.iter().map(u16::to_string).collect();
            let shown = value.map_or("None".to_string(), |v| v.to_string());
            return refuse(format!("{}: value {shown} is not one HDS sends ({})", test.key, vals.join(", ")));
        }
        Ok(())
    }
}
