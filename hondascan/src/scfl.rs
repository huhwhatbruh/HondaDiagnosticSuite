//! Start Clutch Feedback Learn (`CVT_SCFL.TestMode` in `EAT_SOL_TST.umf`, entry `0x19a08`; menu entry
//! `ATFT.CANCVTMenu` in `ATM.umf`, entry `0x137d`) on CANCVT.
//!
//! Every request, DTC/condition gate, routine parameter, poll value, timeout, message and prompt point below is taken
//! from HDS's decompiled GRADE bytecode (line numbers refer to `*.pseudo.txt` decompilation output, cross-checked with
//! `Messages_ENG` via `hds_db` and `can_signal_parts`/`can_packets`/`tblPids` in hondascan.db):
//! - No session change, no SecurityAccess, no `2E` write-data, no DTC clear (`14`) and no routine stop (`31 02`) or monitor
//!   (`31 03`) anywhere in `TestMode` (`EAT_SOL_TST.pseudo.txt` 10206-10302). The only state-changing request is bare
//!   `31 01 11 45` from `CM.RoutineControl(1, 0x1145, -1)` (line 10232; `CM.pseudo.txt` 1079-1180: `l_8 == -1` sets data
//!   count 0 and `l_1e = 0x131`; `V.Download` in `test.dll` `FUN_100010e2` emits `0x31, 0x01`, 16-bit BE routine id and no
//!   option bytes). Positive reply `71 01 11 45`.
//! - Exit (`L19e3d`, line 10292) calls `CM.EndComms` (`CM.pseudo.txt` 5085-5105): `COMMS.TerminateComms` ->
//!   `COMMS.StopComms` and `COMMS.CloseConnection` (`comms.pseudo.txt` 531-542) — closes the comms channel, no `10 01`
//!   session request is issued by `TestMode`. hondascan therefore sends no `10 01` on exit (`session: None`,
//!   `end_session: false`).
//! - Verified offline against a strict simulated CVT ECU (`scflsim.rs`) over real ISO-TP and CAN frame capture. Car-side
//!   EEPROM commit timing and mid-learn abort triggers modelled in that fake are simulated models, unconfirmed on a vehicle.
use crate::hexfmt::hex;
use crate::honda::HondaCan;
use crate::ident::{vin_of, VIN_DID};
use crate::livedata::{LiveData, Signal};
use crate::transport::can::secs;
use crate::uds::UdsError;
use crate::write::{OldValue, Proof, ReadBack, Write, WritePolicy};
use serde_json::{json, Value};
use std::fmt;
use std::time::{Duration, Instant};

pub const ROUTINE_ID: u16 = 0x1145;
pub const START_REQ: [u8; 4] = [0x31, 0x01, 0x11, 0x45];
pub const WRITE_KEY: &str = "start_clutch_feedback_learn";
pub const SYSTEM: &str = "CANCVT";

/// DID holding `PBFBSS`/`PCLNMODE`/`PCLNERR` (`can_packets` 9024 = 0x2340, 36 data bytes; live `PARAM_REC` packet).
pub const STATE_DID: u16 = 0x2340;
/// Live DataList DID holding `ATPD`/`ATPN`/`ATPP`/`BRKSW` (`can_packets` 8993 = 0x2321, size 36, `can_packet_usage`
/// DataList; `0x2331` = 9009 is the `freeze_data = 1` FreezeData duplicate of these fields and is not what live `PARAM_REC` reads).
pub const SHIFT_DID: u16 = 0x2321;
/// Live DataList DID holding `TW`/`NEW`/`VSP` (`can_packets` 8961 = 0x2301, size 36, DataList; `0x2311` is FreezeData).
pub const ENGINE_DID: u16 = 0x2301;

pub const PBFBSS_OFFSET: usize = 23;
pub const PBFBSS_MASK: u8 = 0x40;
pub const PCLNMODE_OFFSET: usize = 24;
pub const PCLNERR_OFFSET: usize = 26;
pub const ATPD_OFFSET: usize = 5;
pub const ATPD_MASK: u8 = 0x10;
pub const ATPN_MASK: u8 = 0x20;
pub const ATPP_MASK: u8 = 0x80;
pub const BRKSW_OFFSET: usize = 25;
pub const BRKSW_MASK: u8 = 0x40;
pub const TW_OFFSET: usize = 20;
pub const NEW_OFFSET: usize = 7;
pub const VSP_OFFSET: usize = 4;

/// HDS microsecond timer constants (`TIMINGS.ElapsedTime` and `DP.Wait` count microseconds: `0x989680` = 10 s).
pub const STEP1_TIMEOUT_US: f64 = 0x3dfd240 as f64; // 65,000,000 us = 65 s (line 10233)
pub const D_WAIT_TIMEOUT_US: f64 = 0x55d4a80 as f64; // 90,000,000 us = 90 s (lines 9981, 9989)
pub const EXEC_TIMEOUT_US: f64 = 0xbebc200 as f64; // 200,000,000 us = 200 s (line 10248; screen text says "up to 3 minutes")
pub const POST_STORE_WAIT_US: f64 = 0xf4240 as f64; // 1,000,000 us = 1 s (line 10267, after EngineStart)
pub const ENGINE_START_MIN_MILLIRPM: f64 = 0x493e0 as f64; // l_4 = 0x493e0 = 300,000 (lines 10225-10226); RPM * 1000 = 300 rpm
pub const ENGINE_START_MIN_RPM: f64 = ENGINE_START_MIN_MILLIRPM / 1000.0;
pub const TW_MIN_C: f64 = 80.0; // sub_195fe `< 80` / `> 105` (lines 10116-10120, 10145-10148)
pub const TW_MAX_C: f64 = 105.0;
/// `VehicleStop` compares `CM.GetParamVal('CVT,VSP', 11)` (`qType` 11) against `0x186a0` = 100,000 (line 8401); `NewQuantityToEucValue`
/// (`EucMapping.dll`, `0x10002610`/`0x10002626`) scales km/h (`UnitType` 151) by 100,000, so HDS waits until VSP <= 1 km/h (with
/// `DP.Wait(0x186a0)` = 100 ms, line 8406). hondascan requires strictly 0 km/h on `CVT,VSP` (`can_signal_parts` converter `3412`,
/// 1 km/h/LSB) so the runner is at least as strict as HDS and matches the vehicle-moved abort (`PCLNERR` 10). Likewise RPM
/// (`UnitType` 100) is scaled by 1000 in `NewQuantityToEucValue` (`0x10002563`/`0x10002678`), so `0x493e0` = 300,000 = 300 rpm.
pub const VSP_STOP_MAX_KMH: f64 = 0.0;

pub const SOURCE: &str = concat!(
    "EAT_SOL_TST.umf CVT_SCFL.TestMode (entry 0x19a08, EAT_SOL_TST.pseudo.txt 10206-10302; menu ATFT.CANCVTMenu ATM.umf entry 0x137d, ATM.pseudo.txt 278, 300-307 when CVT,PBFBSS resolves; ",
    "PCLNMODE gate 10208/10297; CVT-only DTC gate CM.ChkDtc/ChkTempDtc on current CVT system g_19c 10213-10218, refuse->DisplayAllDtcs->EndComms 10286-10295, CM.pseudo.txt 5642-5704 (no clear-and-continue, no PGM-FI read at entry); ",
    "pre-start programmatic gates in HDS order: GetShiftToP ATPP==1 10219 (8568-8592), Conditions+SUPPLEMENT Enter 10220-10221 (10168-10186, 9226-9255), PBFBSS relearn question sub_199b5 10197-10204, ",
    "EngineStart CVT,NEW >= 0x493e0 milli-rpm = 300 rpm 10225-10226 (8456-8488, DP.Wait 0x30d40 = 200 ms), sub_195fe CVT,TW 80..105 C inclusive via qType 5 (degC, conv 3177 x-40) 10113-10166, ",
    "GetFootBrakeOn CVT,BRKSW==1 10228 (8491-8516), VehicleStop CVT,VSP 10229 (8393-8411, HDS <=1 km/h, hondascan strict 0 km/h), Actions FIRST STEP Enter then GetShiftToN ATPN==1 10230-10231 (8545-8566); ",
    "no programmatic accelerator or MAP check in code (CVCFB_03_01_08..12 are screen instructions only); CM.RoutineControl(1, 0x1145, -1) bare 31 01 11 45 10232 (CM.pseudo.txt 1079-1180, test.dll FUN_100010e2 0x131 -> 31 01 + BE rid, 0 data bytes); ",
    "sub_194f2 poll 10077-10111: PCLNMODE byte 24 target 32 (step 1, 10233, timeout 0x3dfd240 = 65 s) or 130 (step 2, 10248, timeout 0xbebc200 = 200 s), 132 (0x84) abort, ONLY those two values stop loop, no DP.Wait; ",
    "sub_19246 PCLNERR fresh read 10007 and switch 10009-10056: 11 specific codes (1,3,4,5,10,11,20,21,26,32,37) -> CVCFB_16..26_01_03/04 pairs + WRONG_COND, all other codes (2,6..9,12..19,22..25,27..31,33..36,0,>37) -> generic CVCFB_27_01_03..09 7-line screen; ",
    "step 2a cvt_scfl_74_18.$CODE 9967-10001: automatic CVT,ATPD==1 poll (no Enter, no brake check), DID 0x2321 byte 5 mask 0x10 (live freeze_data=0 signal 3387; 0x2331 is freeze_data=1), timeout 0x55d4a80 = 90 s, DP.Wait(0x30d40) = 0.2 s inside loop at 9997; ",
    "store 10262-10301: GetShiftToP ATPP==1 10262, Enter store CVCFB_15_01_02/03 10263, IgnMonitor IGN_OFF/IGN_ON 10264-10265 (IgnMonitor 4596-4605 -> IgnCheck 4607-4785: V.GetParameter on ECU ID every 0xc350 = 50 ms; OFF until read fails then V.StopComms 4762; ON until read succeeds; g_16==1 so no DiagSessionControl 4738; QuickMilOn no-op off PGM-FI), ",
    "EngineStart CVT,NEW >= 300 rpm 10266, DP.Wait(0xf4240) = 1 s after engine start 10267, PBFBSS 0x2340 byte 23 mask 0x40 == 1 10268 -> CVCFB_15_06_02 (10301) else CVCFB_15_07_02/03 (10271); ",
    "DIDs/offsets/masks/packet sizes from hondascan.db can_signal_parts/can_packets (CANCVT 0x2340 size 36: PBFBSS 23/0x40 conv 3333, PCLNMODE 24/0xFF, PCLNERR 26/0xFF; 0x2321 size 36: ATPD 5/0x10, ATPN 5/0x20, ATPP 5/0x80, BRKSW 25/0x40; 0x2301 size 36: TW 20/0xFF conv 3177 x-40 C, NEW 7..8 conv 345 1 RPM, VSP 4/0xFF conv 3412 km/h); ",
    "no stop 31 02, monitor 31 03, session 10 xx, security 27 or clear 14; CM.EndComms (CM.pseudo.txt 5085-5105) closes comms channel (comms.pseudo.txt 531-542) without 10 01; ",
    "PCLNERR strings resolved from Messages_ENG by mnemonic key via hds_db. Verified offline on a strict simulated CVT ECU; simulated car-side model unconfirmed on a vehicle."
);

/// One dedicated `PCLNERR` entry in `sub_19246` (`EAT_SOL_TST.pseudo.txt` 10003-10056): the `switch (l_0 - 1)` case has
/// two message lines (`_03_` and `_04_`) shown by `EAT_COMMON_00.Actions(title, WRONG_COND$A, l_4, l_8, ...)` (line 10071).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PclnerrEntry {
    pub code: u8,
    pub key_line1: &'static str,
    pub key_line2: &'static str,
    pub line1: &'static str,
    pub line2: &'static str,
}

/// The 11 codes with dedicated messages (`case 0` -> code 1, `case 2` -> 3, `case 3` -> 4, `case 4` -> 5, `case 9` -> 10,
/// `case 10` -> 11, `case 19` -> 20, `case 20` -> 21, `case 25` -> 26, `case 31` -> 32, `case 36` -> 37). The switch has
/// 37 explicit case labels covering every value `1..=37`; the other 26 explicit labels (`1` -> code 2, `5..=8` -> 6..9,
/// `11..=18` -> 12..19, `21..=24` -> 22..25, `26..=30` -> 27..31, `32..=35` -> 33..36; line 10014) and `default`
/// (`code == 0` or `code > 37`) all take the generic branch `l8_c = 0` (lines 10015-10016).
pub const PCLNERR_TABLE: &[PclnerrEntry] = &[
    PclnerrEntry { code: 1, key_line1: "CVCFB_16_01_03_CVT$A", key_line2: "CVCFB_16_01_04_CVT$A", line1: "The ATF temperature is too low.", line2: "Please raise the ATF temperature.[Stall speed test in \"D\" is effective]" },
    PclnerrEntry { code: 3, key_line1: "CVCFB_17_01_03_CVT$A", key_line2: "CVCFB_17_01_04_CVT$A", line1: "The engine speed is too low.", line2: "Please set the engine idling speed correctly." },
    PclnerrEntry { code: 4, key_line1: "CVCFB_18_01_03_CVT$A", key_line2: "CVCFB_18_01_04_CVT$A", line1: "The engine speed is too high.", line2: "Please set the engine idling speed correctly." },
    PclnerrEntry { code: 5, key_line1: "CVCFB_19_01_03_CVT$A", key_line2: "CVCFB_19_01_04_CVT$A", line1: "The throttle pedal was pressed.", line2: "Please do not press the throttle during learning." },
    PclnerrEntry { code: 10, key_line1: "CVCFB_20_01_03_CVT$A", key_line2: "CVCFB_20_01_04_CVT$A", line1: "The vehicle has moved.", line2: "Please keep the vehicle stationary during learning." },
    PclnerrEntry { code: 11, key_line1: "CVCFB_21_01_03_CVT$A", key_line2: "CVCFB_21_01_04_CVT$A", line1: "The foot brake signal was interrupted.", line2: "Please keep the brake pedal pressed during learning." },
    PclnerrEntry { code: 20, key_line1: "CVCFB_22_01_03_CVT$A", key_line2: "CVCFB_22_01_04_CVT$A", line1: "The engine coolant temperature is too high.", line2: "Please cool the engine down." },
    PclnerrEntry { code: 21, key_line1: "CVCFB_23_01_03_CVT$A", key_line2: "CVCFB_23_01_04_CVT$A", line1: "The gear ratio was incorrect for learning.", line2: "Please stop the vehicle, keep the brake pedal pressed, move the shift lever to D position and wait for 5 seconds." },
    PclnerrEntry { code: 26, key_line1: "CVCFB_24_01_03_CVT$A", key_line2: "CVCFB_24_01_04_CVT$A", line1: "The N position signal was interrupted.", line2: "Please do not move the shift lever during learning." },
    PclnerrEntry { code: 32, key_line1: "CVCFB_25_01_03_CVT$A", key_line2: "CVCFB_25_01_04_CVT$A", line1: "A DTC of PGM-FI or CVT exists.", line2: "FEEDBACK LEARN is not available when DTCs are logged." },
    PclnerrEntry { code: 37, key_line1: "CVCFB_26_01_03_CVT$A", key_line2: "CVCFB_26_01_04_CVT$A", line1: "The D position signal was interrupted.", line2: "Please do not move the shift lever during learning." },
];

pub const WRONG_COND_TEXT: &str = "WRONG CONDITION"; // WRONG_COND$A
pub const SCREEN_TITLE: &str = " Start Clutch Feedback Learn"; // CVMIME_01_03_04_CVT$Menu (leading space is in Messages_ENG)
/// Exact `START_ENG$app` `Messages_ENG` string; `\\n` is stored literally by the HDS message table.
pub const ENGINE_START_TEXT: &str = "Please start the engine \\n \\n \\n \\n \\n Note:PHEV,FHEV and RLX Hybrid vehicles must be put into maintenance mode for the engine to run. Refer to the service manual for detailed instructions.";
/// `ELAPSED_TIME$app`, shown as the label above the `sub_194f2` bargraph.
pub const ELAPSED_TIME_TEXT: &str = "Elapsed Time";

/// The generic `sub_19246` lines (`CVCFB_27_01_03` .. `CVCFB_27_01_09`), shown for the 26 non-specific codes in `1..=37`
/// and for `default` (code 0 or > 37).
pub const PCLNERR_GENERIC_LINES: [&str; 7] = [
    "Learning was interrupted by one of the causes below.",
    "The interruption was demanded by the PGM-FI system.",
    "The fluctuation of the MAP sensor value was too large.",
    "Please do the Idle Learn Procedure when the engine speed is unstable.",
    "Please cool the radiator with an electric fan if the radiator fan runs during learning.",
    "The function may have timed out.",
    "If the IMA battery level indicator displays less than 50% on the vehicle with the IMA system, start the engine, and hold it between 3,500rpm and 4,000 rpm without load (in Park) until the IMA battery level indicator indicates 50% or more..",
];

pub const TIMEOUT_LINES: [&str; 2] = ["This function has timed out.", "Press [ENTER]."]; // CVCFB_35_01_02/03 (lines 10241, 10256, 10278)
pub const STORE_OK_LINES: [&str; 1] = ["Storing the learning value completed successfully."]; // CVCFB_15_06_02 (line 10301)
pub const STORE_FAIL_LINES: [&str; 2] = [
    "Storing the learning value has failed.",
    "Please do the Start Clutch Feedback Learn all over again.",
]; // CVCFB_15_07_02/03 (line 10271); HDS then asks CVCFB_30_01_02 ("Do you wish to retry learning now?")
pub const RETRY_QUESTION: &str = "Do you wish to retry learning now?"; // CVCFB_30_01_02 (lines 10192, 10272)

pub fn routine_start() -> &'static [u8] {
    &START_REQ
}

/// `(line1, line2)` exact `Messages_ENG` strings for one of the 11 dedicated `PCLNERR` codes, else `None`.
pub fn pclnerr_lines(code: u8) -> Option<(&'static str, &'static str)> {
    PCLNERR_TABLE.iter().find(|e| e.code == code).map(|e| (e.line1, e.line2))
}

/// hondascan's text for a `PCLNERR` code: for the 11 dedicated codes, both exact HDS lines joined by a space; for any
/// other code (HDS's generic/default branch), hondascan-labelled `"Unknown PCLNERR code N"` (HDS's generic screen text
/// itself is returned by `pclnerr_screen_lines`).
pub fn pclnerr_text(code: u8) -> String {
    match pclnerr_lines(code) {
        Some((l1, l2)) => format!("{l1} {l2}"),
        None => format!("Unknown PCLNERR code {code}"),
    }
}

/// Exact body lines HDS shows on screen in `sub_19246` (lines 10058-10075): `WRONG CONDITION` followed by either the
/// code's two dedicated lines (11 codes) or the seven generic interruption lines (all other codes).
pub fn pclnerr_screen_lines(code: u8) -> Vec<&'static str> {
    let mut v = vec![WRONG_COND_TEXT];
    match pclnerr_lines(code) {
        Some((l1, l2)) => {
            v.push(l1);
            v.push(l2);
        }
        None => v.extend(PCLNERR_GENERIC_LINES),
    }
    v
}

/// Durations in seconds. HDS values are exact microsecond constants divided by 1e6; hondascan's added pacing/safety
/// fields are labelled explicitly so they are never confused with HDS timeouts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    /// `0x3dfd240` us = 65 s (`EAT_SOL_TST.pseudo.txt` line 10233).
    pub step1_timeout_s: f64,
    /// `0x55d4a80` us = 90 s (`cvt_scfl_74_18` lines 9981, 9989).
    pub d_wait_timeout_s: f64,
    /// `0xbebc200` us = 200 s (line 10248; HDS bargraph text `CVCFB_14_01_03` says "up to 3 minutes", timer is 200 s).
    pub exec_timeout_s: f64,
    /// `0xf4240` us = 1 s `DP.Wait` after engine start and before reading `PBFBSS` (line 10267).
    pub post_store_wait_s: f64,
    /// Pace between `PCLNMODE` reads. HDS's `sub_194f2` loop has NO `DP.Wait` (lines 10090-10109); hondascan uses a
    /// 100 ms pace floor to bound bus load (same convention as `write.rs` `CVT_ISL`).
    pub poll_interval_s: f64,
    /// Pace between `ATPD` polls in step 2a: HDS's own `DP.Wait(0x30d40)` = 200,000 us = 0.2 s inside that loop (line 9997).
    pub d_poll_interval_s: f64,
    /// Pace for HDS's condition loops that call `DP.Wait(0x30d40)` = 0.2 s (`EngineStart` line 8485, `GetFootBrakeOn`
    /// line 8512, `GetShiftToN` line 8562, `GetShiftToP` line 8589). `sub_195fe` (TW loop) has no `DP.Wait` and is paced
    /// by hondascan at this same interval.
    pub condition_poll_s: f64,
    /// Pace for `VehicleStop` loop: HDS's `DP.Wait(0x186a0)` = 100,000 us = 0.1 s (line 8406).
    pub vsp_poll_s: f64,
    /// hondascan's safety bound (NOT an HDS constant) for HDS's `while` condition loops, which in HDS have NO timeout
    /// (`EngineStart` 8484, `sub_195fe` 10145, `GetFootBrakeOn` 8511, `VehicleStop` 8405, `GetShiftToN` 8561,
    /// `GetShiftToP` 8588 all loop until the condition holds). When this expires, the runner refuses with
    /// `ScflError::PreconditionFailed` listing every condition still unmet.
    pub precondition_timeout_s: f64,
}

impl Timing {
    pub fn hds() -> Self {
        Timing {
            step1_timeout_s: STEP1_TIMEOUT_US / 1e6,
            d_wait_timeout_s: D_WAIT_TIMEOUT_US / 1e6,
            exec_timeout_s: EXEC_TIMEOUT_US / 1e6,
            post_store_wait_s: POST_STORE_WAIT_US / 1e6,
            poll_interval_s: 0.1,
            d_poll_interval_s: 0x30d40 as f64 / 1e6,
            condition_poll_s: 0x30d40 as f64 / 1e6,
            vsp_poll_s: 0x186a0 as f64 / 1e6,
            precondition_timeout_s: 30.0,
        }
    }

    /// Scale every duration for offline tests (tests shrink this to run in milliseconds without touching defaults).
    pub fn scale_for_test(&mut self, scale: f64) {
        self.step1_timeout_s *= scale;
        self.d_wait_timeout_s *= scale;
        self.exec_timeout_s *= scale;
        self.post_store_wait_s *= scale;
        self.poll_interval_s *= scale;
        self.d_poll_interval_s *= scale;
        self.condition_poll_s *= scale;
        self.vsp_poll_s *= scale;
        self.precondition_timeout_s *= scale;
    }
}

impl Default for Timing {
    fn default() -> Self {
        Self::hds()
    }
}

const CONDITIONS_LINES: &[&str] = &[
    "CONDITIONS",                                   // CVCFB_03_01_02
    "Stop the vehicle.",                            // CVCFB_03_01_03
    "Press the brake pedal.",                       // CVCFB_03_01_04
    "Start the engine.",                            // CVCFB_03_01_05
    "Keep the engine idling.",                      // CVCFB_03_01_06
    "Keep the engine coolant temperature between 80 and 105.", // CVCFB_03_01_07 (%s -> 80, 105, lines 10126-10127, 10170-10179)
    "Do not press the accelerator pedal.",          // CVCFB_03_01_08 (screen instruction only, not a programmatic check)
    "The MAP sensor value must be steady.",         // CVCFB_03_01_09 (screen instruction only)
    "Ensure no DTCs are logged.",                   // CVCFB_03_01_10
    "Turn off all electrical devices.",             // CVCFB_03_01_11 (screen instruction only)
    "The ECM/PCM needs to complete the idle learn procedure. On completion the IMA battery level indicator on the gauge should read above 50%.", // CVCFB_03_01_12
    "SUPPLEMENT",                                   // CVCFB_04_01_02 (line 10221)
    "To prevent the radiator fan from running and putting load on the electrical system, first open the hood.", // CVCFB_04_01_03
    "Then place an electric fan so that it blows air through the radiator.", // CVCFB_04_01_04
];

/// User-facing prompt points, in HDS's exact order. Unit variants keep callback matching trivial; `messages()` returns
/// the exact `Messages_ENG` text for each point (`%s` temperature bounds `80` and `105` substituted with their decimal
/// values). HDS modal Enter screens and `Question` screens map to `true` = Enter/Yes, `false` = decline/Exit; non-modal
/// progress/instruction screens (`0x30000000` bargraph screens) are notified once before HDS's automatic signal polling
/// and `false` means the user exited/cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScflPrompt {
    /// `GetShiftToP` (line 10219, or 10262 before store): emitted only when `CVT,ATPP` is not already 1 (HDS skips screen when `ATPP == 1`).
    ShiftP,
    /// `sub_197de` CONDITIONS modal Enter screen (line 10220; always shown).
    Conditions,
    /// `Actions` SUPPLEMENT modal Enter screen (line 10221; always shown right after CONDITIONS).
    Supplement,
    /// `sub_199b5` `Question` (lines 10197-10204): only when `PBFBSS` already reads 1. Yes (`true`) = learn again.
    RelearnConfirm,
    /// `EAT_COMMON_00.EngineStart` (line 10226): emitted only when `CVT,NEW` < 300 rpm (`l_4 = 0x493e0` milli-rpm).
    EngineStart,
    /// `sub_195fe` bargraph loop (line 10227): emitted only when `CVT,TW` is `< 80` or `> 105` °C.
    CoolantTemp,
    /// `EAT_COMMON_00.GetFootBrakeOn` (line 10228): emitted only when `CVT,BRKSW` is not 1.
    FootBrake,
    /// `EAT_COMMON_00.VehicleStop` (line 10229): emitted only when `CVT,VSP` is not 0 km/h (hondascan strict bound).
    VehicleStop,
    /// HDS `Actions` `FIRST STEP` modal Enter screen (line 10230; always shown). Runner then runs HDS's `GetShiftToN`
    /// (`ATPN == 1`, line 10231) live poll before sending `31 01 11 45`.
    ShiftNAndConfirm,
    /// `EAT_COMMON_00.GetShiftToN` screen `ShiftToNeutral$A` (line 10231): emitted only when `CVT,ATPN` is not 1.
    ShiftN,
    /// Informational notification of HDS's step 1 progress bargraph `CVCFB_12_01_02/03` (`sub_194f2` first call, after start).
    ExecutingStep1,
    /// `cvt_scfl_74_18.$CODE` live bargraph `SECOND STEP` screen (non-modal `0x30000000`, no Enter in HDS; line 10247).
    /// Notified once; runner then polls `ATPD` automatically until `1` or `d_wait_timeout_s`.
    ShiftDReady,
    /// Informational notification of HDS's step 2 execution bargraph `CVCFB_14_01_02/03` (`sub_194f2` second call, line 10248).
    ExecutingStep2,
    /// Store `Actions` modal Enter screen (`CVCFB_15_01_02/03`, line 10263): `'Press [ENTER] to store the learning value in the EEPROM.'`.
    StoreConfirm,
    /// `CM.IgnMonitor` `IGN_OFF` (line 10264). Test/UI handler performs the key off; runner checks callback result.
    IgnitionOff,
    /// `CM.IgnMonitor` `IGN_ON` (line 10265) followed immediately by HDS `EngineStart` (`START_ENG$app` screen if needed,
    /// line 10266). Runner then verifies `CVT,NEW` >= 300 rpm from live DID reads and waits `post_store_wait_s` (line 10267).
    IgnitionOnAndStartEngine,
}

impl ScflPrompt {
    pub fn name(self) -> &'static str {
        match self {
            ScflPrompt::ShiftP => "shift_p",
            ScflPrompt::Conditions => "conditions",
            ScflPrompt::Supplement => "supplement",
            ScflPrompt::RelearnConfirm => "relearn_confirm",
            ScflPrompt::EngineStart => "engine_start",
            ScflPrompt::CoolantTemp => "coolant_temp",
            ScflPrompt::FootBrake => "foot_brake",
            ScflPrompt::VehicleStop => "vehicle_stop",
            ScflPrompt::ShiftNAndConfirm => "shift_n_and_confirm",
            ScflPrompt::ShiftN => "shift_n",
            ScflPrompt::ExecutingStep1 => "executing_step1",
            ScflPrompt::ShiftDReady => "shift_d_ready",
            ScflPrompt::ExecutingStep2 => "executing_step2",
            ScflPrompt::StoreConfirm => "store_confirm",
            ScflPrompt::IgnitionOff => "ignition_off",
            ScflPrompt::IgnitionOnAndStartEngine => "ignition_on_and_start_engine",
        }
    }

    pub fn messages(self) -> Vec<&'static str> {
        match self {
            ScflPrompt::ShiftP => vec!["Shift to \"P\" position."], // F_SelectPark$app
            ScflPrompt::Conditions => CONDITIONS_LINES[..CONDITIONS_LINES.len() - 3].to_vec(),
            ScflPrompt::Supplement => CONDITIONS_LINES[CONDITIONS_LINES.len() - 3..].to_vec(),
            ScflPrompt::RelearnConfirm => vec!["Learning is already completed.", "Do you want to learn again?"], // CVCFB_05_01_02/03
            ScflPrompt::EngineStart => vec![ENGINE_START_TEXT], // START_ENG$app
            ScflPrompt::CoolantTemp => vec![
                WRONG_COND_TEXT, // EAT_COMMON_19_EAT$A (line 10129)
                "Please wait until the engine coolant temperature is between 80 and 105.", // CVCFB_08_01_03 formatted with 80, 105 (line 10127)
                "Engine coolant temperature", // CVT_COMMON_24_CVT$A (line 10133)
            ],
            ScflPrompt::FootBrake => vec!["Press and hold the brake pedal during learning."], // CVCFB_07_01_02
            ScflPrompt::VehicleStop => vec!["Stop the vehicle"], // StopVehicle$A (line 8403)
            ScflPrompt::ShiftNAndConfirm => vec![
                "FIRST STEP", // CVCFB_10_01_02
                "Keep the brake pedal pressed.", // CVCFB_10_01_03
                "Shift to N position.", // CVCFB_10_01_04
                "Press [ENTER] to start the first step of the learning procedure.", // CVCFB_10_01_05
            ],
            ScflPrompt::ShiftN => vec!["Shift to neutral"], // ShiftToNeutral$A (line 8558)
            ScflPrompt::ExecutingStep1 => vec![
                "Now executing the first step of the learning procedure.", // CVCFB_12_01_02 (line 10233)
                "This step may take up to 65 seconds.", // CVCFB_12_01_03
                ELAPSED_TIME_TEXT, // ELAPSED_TIME$app shown by sub_194f2 above the bargraph
            ],
            ScflPrompt::ShiftDReady => vec![
                "SECOND STEP", // CVCFB_13_01_02
                "Keep the brake pedal pressed.", // CVCFB_13_01_03
                "Shift to D position.", // CVCFB_13_01_04
                "NOTE: Execute this operation within 90 seconds.", // CVCFB_13_01_05 (lines 9971-9977)
            ],
            ScflPrompt::ExecutingStep2 => vec![
                "Now executing the second step of the learning procedure.", // CVCFB_14_01_02 (line 10248)
                "This step may take up to 3 minutes.", // CVCFB_14_01_03 (actual timer 200 s = 0xbebc200 us)
                ELAPSED_TIME_TEXT, // ELAPSED_TIME$app shown by sub_194f2 above the bargraph
            ],
            ScflPrompt::StoreConfirm => vec![
                "Learning finished correctly.", // CVCFB_15_01_02
                "Press [ENTER] to store the learning value in the EEPROM.", // CVCFB_15_01_03 (line 10263)
            ],
            ScflPrompt::IgnitionOff => vec!["Turn the ignition switch off"], // IGN_OFF (line 10264)
            ScflPrompt::IgnitionOnAndStartEngine => vec![
                "Turn the ignition switch on", // IGN_ON (line 10265)
                ENGINE_START_TEXT, // START_ENG$app shown by EngineStart if the engine is not running (line 10266)
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScflStage {
    Entry,
    Step1N,
    Step2WaitD,
    Step2Execute,
    Store,
    Done,
}

impl ScflStage {
    pub fn as_str(self) -> &'static str {
        match self {
            ScflStage::Entry => "entry",
            ScflStage::Step1N => "step1_n",
            ScflStage::Step2WaitD => "step2_wait_d",
            ScflStage::Step2Execute => "step2_execute",
            ScflStage::Store => "store",
            ScflStage::Done => "done",
        }
    }
}

/// Programmatic, distinguishable non-`Ok` procedure outcomes (guard-rail refusals are `Err(ScflError)` instead).
#[derive(Debug, Clone, PartialEq)]
pub enum ScflFailure {
    /// `PBFBSS` already 1 and user/runner opted not to learn again (`sub_199b5` returns 1 -> `goto L19e3d` -> `CM.EndComms`,
    /// lines 10198-10203, 10222-10223, 10292-10293). Clean HDS exit, no routine start sent.
    AlreadyLearnedDeclined,
    /// A prompt callback returned `false` (user pressed Exit / answered No on an Enter action).
    Declined(ScflPrompt),
    /// Caller's `cancel` closure returned `true`.
    Cancelled,
    /// `PCLNMODE` read `132` (`0x84`); `code` is from HDS's fresh `PCLNERR` read (`sub_19246` line 10007). `text` is
    /// `pclnerr_text(code)`, `screen_lines` are HDS's exact `sub_19246` lines, `known` is whether the code is one of the 11.
    Pclnerr {
        code: u8,
        text: String,
        screen_lines: Vec<String>,
        known: bool,
        step: ScflStage,
    },
    /// HDS's timer window expired (`sub_194f2` return 1 or `cvt_scfl_74_18` return 0); `PCLNERR` is not read on timeout in HDS.
    Timeout { step: ScflStage, timeout_s: f64 },
    /// After the key cycle, engine start (`NEW` >= 300 rpm) and 1 s `DP.Wait`, `PBFBSS` still read 0 (line 10268 failed).
    StoreFailed { lines: Vec<String> },
}

impl ScflFailure {
    /// hondascan summary prose (kept separate from `ScflOutcome::messages`, which holds exact HDS screen lines only).
    pub fn summary(&self) -> String {
        match self {
            ScflFailure::AlreadyLearnedDeclined => "Learning is already completed (PBFBSS = 1); user did not confirm learning again, routine was not started".into(),
            ScflFailure::Declined(p) => format!("user declined/cancelled at prompt {}", p.name()),
            ScflFailure::Cancelled => "cancelled by caller; no stop routine is sent by HDS for Start Clutch Feedback Learn".into(),
            ScflFailure::Pclnerr { code, text, known, step, .. } => {
                if *known {
                    format!("learning aborted in {} with PCLNMODE=132, PCLNERR={code}: {text}", step.as_str())
                } else {
                    format!("learning aborted in {} with PCLNMODE=132, {text} (HDS shows generic interruption screen)", step.as_str())
                }
            }
            ScflFailure::Timeout { step, timeout_s } => format!("timed out in {} after {timeout_s:.3} s (HDS timeout window)", step.as_str()),
            ScflFailure::StoreFailed { .. } => format!("{} {}", STORE_FAIL_LINES[0], STORE_FAIL_LINES[1]),
        }
    }
}

impl fmt::Display for ScflFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary())
    }
}

#[derive(Debug, Clone)]
pub struct ScflOutcome {
    /// True only when the learn ran to `PCLNMODE == 130` and the post-key-cycle `PBFBSS` read was 1 (HDS's own store check).
    pub ok: bool,
    pub stored: bool,
    pub already_learned: bool,
    pub stage: ScflStage,
    pub failure: Option<ScflFailure>,
    /// Full `0x2340` DID payload read before the routine start.
    pub old_raw: Option<Vec<u8>>,
    /// Full `0x2340` DID payload of the last read (post-store `PBFBSS` check when store ran, else last stage/error read).
    pub new_raw: Option<Vec<u8>>,
    pub pbfbss_before: Option<bool>,
    pub pbfbss_after: Option<bool>,
    /// Last `PCLNMODE` observed in the step 1 / step 2 execution progress loops (`130` after successful second step;
    /// not overwritten by the post-key-cycle packet).
    pub pclnmode: Option<u8>,
    /// Fresh `PCLNERR` byte read when `PCLNMODE == 132` (`sub_19246`); `None` on timeout, cancel or clean success.
    pub pclnerr: Option<u8>,
    pub prompts_seen: Vec<ScflPrompt>,
    /// Exact HDS `Messages_ENG` lines for the outcome screen (empty where HDS exits without a message screen).
    pub messages: Vec<String>,
    pub elapsed_s: f64,
}

impl ScflOutcome {
    pub fn to_json(&self) -> Value {
        let failure = self.failure.as_ref().map(|f| match f {
            ScflFailure::AlreadyLearnedDeclined => json!({ "kind": "already_learned_declined" }),
            ScflFailure::Declined(p) => json!({ "kind": "declined", "prompt": p.name(), "messages": p.messages() }),
            ScflFailure::Cancelled => json!({ "kind": "cancelled" }),
            ScflFailure::Pclnerr { code, text, screen_lines, known, step } => json!({
                "kind": "pclnerr", "code": code, "text": text, "screen_lines": screen_lines, "known": known, "step": step.as_str(),
            }),
            ScflFailure::Timeout { step, timeout_s } => json!({ "kind": "timeout", "step": step.as_str(), "timeout_s": timeout_s }),
            ScflFailure::StoreFailed { lines } => json!({ "kind": "store_failed", "lines": lines }),
        });
        let pclnerr_text = self.pclnerr.map(pclnerr_text);
        json!({
            "ok": self.ok,
            "stored": self.stored,
            "already_learned": self.already_learned,
            "stage": self.stage.as_str(),
            "failure_kind": self.failure.as_ref().map(|f| match f {
                ScflFailure::AlreadyLearnedDeclined => "already_learned_declined",
                ScflFailure::Declined(_) => "declined",
                ScflFailure::Cancelled => "cancelled",
                ScflFailure::Pclnerr { .. } => "pclnerr",
                ScflFailure::Timeout { .. } => "timeout",
                ScflFailure::StoreFailed { .. } => "store_failed",
            }),
            "failure_summary": self.failure.as_ref().map(ScflFailure::summary),
            "failure": failure,
            "old_raw_hex": self.old_raw.as_deref().map(hex),
            "new_raw_hex": self.new_raw.as_deref().map(hex),
            "old_raw": self.old_raw,
            "new_raw": self.new_raw,
            "pbfbss_before": self.pbfbss_before,
            "pbfbss_after": self.pbfbss_after,
            "pclnmode": self.pclnmode,
            "pclnerr": self.pclnerr,
            "pclnerr_text": pclnerr_text,
            "messages": self.messages,
            "prompts": self.prompts_seen.iter().map(|p| p.name()).collect::<Vec<_>>(),
            "elapsed_s": self.elapsed_s,
            "routine_id": ROUTINE_ID,
            "start_request_hex": hex(&START_REQ),
            "source": SOURCE,
            "verification": "Verified offline over ISO-TP against a strict simulated CVT ECU model with frame capture; simulated car-side model unconfirmed on a vehicle",
        })
    }
}

#[derive(Debug)]
pub enum ScflError {
    SimulatorRequired,
    NotConfirmed,
    CaptureRequired,
    FunctionalAddressing,
    EmptyVin,
    VinUnreadable,
    VinMismatch { expected: String, reported: String },
    /// HDS `OptionNotAvailable`: `PARAM_REC` for `CVT,PCLNMODE` (line 10208) or `CVT,PBFBSS` (menu gate) or another
    /// signal HDS reads does not resolve in this database's `can_signal_parts` on CANCVT.
    OptionNotAvailable,
    /// CVT DTC gate (`CM.ChkDtc` on CVT `g_19c`) refused; `codes` lists every non-incomplete DTC code, `details` adds status/kind.
    DtcFound { codes: Vec<String>, details: Vec<String> },
    /// HDS's condition wait did not complete within hondascan's `precondition_timeout_s`; entries contain HDS's exact
    /// condition instruction text plus a hondascan note with the timeout.
    PreconditionFailed(Vec<String>),
    ShortDid { did: u16, expected: usize, got: usize },
    SignalDecode { did: u16, symbol: String, detail: String },
    Uds(UdsError),
}

impl fmt::Display for ScflError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScflError::SimulatorRequired => write!(f, "Start Clutch Feedback Learn requires a virtual simulator bus"),
            ScflError::NotConfirmed => write!(f, "Start Clutch Feedback Learn requires confirm: true"),
            ScflError::CaptureRequired => write!(f, "Start Clutch Feedback Learn requires a frame log attached to a file and below its cap (every frame must be recorded)"),
            ScflError::FunctionalAddressing => write!(f, "refusing Start Clutch Feedback Learn on functional addressing (hc.functional is true); routines must go to CVT's physical address"),
            ScflError::EmptyVin => write!(f, "Start Clutch Feedback Learn requires the car's non-empty VIN"),
            ScflError::VinUnreadable => write!(f, "VIN source ECU F190 reply is not a valid 17-character VIN; refusing without a verified VIN match"),
            ScflError::VinMismatch { expected, reported } => write!(f, "VIN mismatch: the VIN source ECU reports {reported}, caller expected {expected}"),
            ScflError::OptionNotAvailable => write!(f, "This option is not available for this vehicle (HDS PARAM_REC gate: CVT,PCLNMODE / CVT,PBFBSS or required CANCVT signal missing from can_signal_parts)"),
            ScflError::DtcFound { codes, details } => write!(f, "no DTCs stored on CVT (HDS CM.ChkDtc/CM.ChkTempDtc): found {} [{}]", codes.join(", "), details.join("; ")),
            ScflError::PreconditionFailed(msgs) => write!(f, "conditions for Start Clutch Feedback Learn not met: {}", msgs.join(" | ")),
            ScflError::ShortDid { did, expected, got } => write!(f, "DID 0x{did:04X} reply is {got} bytes, need at least {expected} bytes"),
            ScflError::SignalDecode { did, symbol, detail } => write!(f, "could not decode signal {symbol} from DID 0x{did:04X}: {detail}"),
            ScflError::Uds(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ScflError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ScflError::Uds(e) => Some(e),
            _ => None,
        }
    }
}

impl From<UdsError> for ScflError {
    fn from(e: UdsError) -> Self {
        ScflError::Uds(e)
    }
}

/// Prompt callback trait; also implemented for any `FnMut(&mut HondaCan, ScflPrompt) -> bool` closure.
pub trait PromptHandler {
    fn on_prompt(&mut self, hc: &mut HondaCan, prompt: ScflPrompt) -> bool;
}

impl<F: FnMut(&mut HondaCan, ScflPrompt) -> bool> PromptHandler for F {
    fn on_prompt(&mut self, hc: &mut HondaCan, prompt: ScflPrompt) -> bool {
        self(hc, prompt)
    }
}

/// `Write` descriptor for whitelisting exactly `31 01 11 45` on `CANCVT`. `stop` and `monitor` are `None` (HDS never sends
/// `31 02` or `31 03` in `TestMode`), `session` is `None`, `end_session` is `false` (HDS `CM.EndComms` closes the channel
/// without `10 01`). The runner checks HDS's conditions and multi-stage proof itself; the `Write` fields document them.
pub fn write_spec() -> Write {
    Write {
        key: WRITE_KEY,
        system: SYSTEM,
        name: "Start Clutch Feedback Learn",
        prep: None,
        start: &START_REQ,
        stop: None,
        monitor: None,
        write: None,
        start_nrc: &[],
        old: OldValue { did: STATE_DID, offset: PBFBSS_OFFSET, len: 1, label: "CVT,PBFBSS byte (DID 0x2340 byte 23; stored bit mask 0x40)", snapshot: false },
        proof: Proof::Did(ReadBack { did: STATE_DID, offset: PBFBSS_OFFSET, mask: PBFBSS_MASK, success: &[PBFBSS_MASK], error: &[], error_offset: None }),
        old_allowed: &[],
        wait_s: 0.0,
        poll_ms: 100,
        timeout_s: 65.0, // representative stage window; custom runner Timing carries exact 65 s / 90 s / 200 s windows
        pre_wait_s: 0.0,
        conditions: &[], // HDS's programmatic conditions read directly via LiveData/DIDs in scfl.rs (not actuator::CONDITIONS)
        session: None,
        end_session: false,
        stop_on_success: false,
        check_dtcs: true,
        vin_system: Some("CANFI"), // F190 is a PCM DID; CANCVT can_packets has no F190. vin_address selects the PCM ECU address.
        source: SOURCE,
        read_back: "CVT,PBFBSS == 1 (DID 0x2340 byte 23 mask 0x40) after P, Enter-to-store, ignition OFF, ignition ON, engine start (CVT,NEW >= 300 rpm) and 1 s DP.Wait; progress in CVT,PCLNMODE byte 24 (32, 130; 132 -> PCLNERR byte 26)",
    }
}

pub struct ScflRunner {
    /// CVT ECU diagnostic address (`hc.client(address)` -> `0x18DA<address>F1` physical).
    pub address: u32,
    /// Where F190 is read (PCM address). `None` defaults to `self.address` (same pattern as `WriteRun`).
    pub vin_address: Option<u32>,
    /// Must be `true` (guard rail 1).
    pub confirm: bool,
    /// Explicit opt-in to learn again when `PBFBSS` already reads 1. HDS's `RelearnConfirm` prompt must ALSO return `true`;
    /// otherwise the runner exits cleanly with `already_learned: true` and never sends `31 01` (mirrors `sub_199b5`).
    pub relearn: bool,
    pub timing: Timing,
}

impl ScflRunner {
    pub fn new(address: u32) -> Self {
        ScflRunner { address, vin_address: None, confirm: false, relearn: false, timing: Timing::hds() }
    }

    /// Run ONE attempt of HDS's Start Clutch Feedback Learn. Guard-rail refusals made before the start (confirm, capture,
    /// functional address, VIN, option gate, CVT DTCs, precondition timeout) return `Err(ScflError)`; UDS/read and
    /// post-start precondition errors also propagate as `Err`. User declines, `PCLNERR` aborts, stage timeouts and
    /// `PBFBSS` store failure return `Ok(ScflOutcome)` with `ok == false` and a typed `ScflFailure`. HDS offers a
    /// key-cycle + retry `Question` (`sub_19935`, lines 10188-10195) on failure/timeout; a hondascan run performs one
    /// attempt per call rather than looping on its own, never sends `31 02` and never auto-prompts a failure key cycle.
    pub fn run(&mut self, hc: &mut HondaCan, vin: &str, prompt: &mut dyn PromptHandler, cancel: &dyn Fn() -> bool) -> Result<ScflOutcome, ScflError> {
        if !self.confirm {
            return Err(ScflError::NotConfirmed);
        }
        if hc.functional {
            return Err(ScflError::FunctionalAddressing);
        }
        if !hc.capture.as_ref().is_some_and(|c| c.is_attached() && !c.capped()) {
            return Err(ScflError::CaptureRequired);
        }
        let expected_vin = vin.trim().to_ascii_uppercase();
        if expected_vin.is_empty() {
            return Err(ScflError::EmptyVin);
        }
        // VIN gate first: the ONLY bus traffic allowed before it passes is F190 on vin_address.
        let vin_address = self.vin_address.unwrap_or(self.address);
        for address in [self.address, vin_address] {
            let client = hc.client(address);
            if client.functional { return Err(ScflError::FunctionalAddressing); }
            if !client.link.is_virtual_bus() { return Err(ScflError::SimulatorRequired); }
        }
        let vin_data = hc.client(vin_address).read_did(VIN_DID)?;
        let reported = vin_of(&vin_data).ok_or(ScflError::VinUnreadable)?;
        if reported != expected_vin {
            hc.note(&format!("start clutch feedback learn refused: VIN mismatch ({reported} != {expected_vin})"));
            return Err(ScflError::VinMismatch { expected: expected_vin, reported });
        }

        let ld = LiveData::new(hc.db.clone());
        let signals = SigSet::load(&ld)?;

        // DTC gate: HDS TestMode calls CM.ChkDtc() and (only if ChkDtc != 0) CM.ChkTempDtc() on g_19c (lines 10213-10218).
        // g_19c is the CVT system launched from ATFT.CANCVTMenu; CM.ChkDtc (CM.pseudo.txt 5677-5704) only calls
        // COMMS.ReadDTCs(g_19c, 3, ...) (plus mode 6 for PGM-FI/PAT/PVT/DIESEL/Drive Train, which CVT is not), and
        // CM.ChkTempDtc (5642-5673) also calls ReadDTCs(g_19c, 3, ...) on CVT, checks mode 6 only for those systems,
        // and returns `l_0 == 0` (always 1 on CVT since mode 6 is not read). So HDS's entry DTC gate only refuses on CVT
        // DTCs (not PGM-FI separately), and on DTCs found breaks to "TEST STOPPED" /
        // "The following DTCs have been found" + CM.DisplayAllDtcs + CM.EndComms (lines 10286-10295): it refuses and exits,
        // never asking to clear codes inside TestMode. hondascan sends 19 02 FF on the CVT address and excludes only
        // kind() == "incomplete" records (test-not-completed bits only, not faults — same rule as writerun.rs lines 110-123).
        // `14` clear is never armed (`allow_clear` stays untouched) or sent.
        let (_, mut dtcs) = hc.client(self.address).read_dtcs(0xFF)?;
        dtcs.retain(|d| d.kind() != "incomplete");
        if !dtcs.is_empty() {
            let codes: Vec<String> = dtcs.iter().map(|d| d.code.clone()).collect();
            let details: Vec<String> = dtcs.iter().map(|d| format!("{} status 0x{:02X} {} ftype {}", d.code, d.status, d.kind(), d.failure_type)).collect();
            hc.note(&format!("start clutch feedback learn refused: CVT DTCs {}", codes.join(", ")));
            return Err(ScflError::DtcFound { codes, details });
        }

        let mut ctx = RunCtx {
            address: self.address,
            relearn: self.relearn,
            timing: self.timing,
            sig: signals,
            t0: Instant::now(),
            hc,
            prompt,
            cancel,
            out: ScflOutcome {
                ok: false,
                stored: false,
                already_learned: false,
                stage: ScflStage::Entry,
                failure: None,
                old_raw: None,
                new_raw: None,
                pbfbss_before: None,
                pbfbss_after: None,
                pclnmode: None,
                pclnerr: None,
                prompts_seen: Vec::new(),
                messages: Vec::new(),
                elapsed_s: 0.0,
            },
        };

        if ctx.pre_start()? == Flow::Stop {
            return Ok(ctx.into_outcome());
        }

        // Arm WritePolicy strictly around the single `31 01 11 45` send inside `execute()` (and disarm defensively on exit),
        // so no prompt callback or later polling/store step runs with a write policy armed.
        // Prompts can take time. Recheck capture and addressing before arming the single start.
        if ctx.hc.functional || ctx.hc.client(ctx.address).functional {
            return Err(ScflError::FunctionalAddressing);
        }
        if !ctx.hc.capture.as_ref().is_some_and(|c| c.is_attached() && !c.capped()) {
            return Err(ScflError::CaptureRequired);
        }
        let r = ctx.execute();
        ctx.hc.client(ctx.address).routine = None;
        ctx.hc.note("start clutch feedback learn: HDS EndComms sends no 31 02 stop and no 10 01 session request");
        match r {
            Ok(()) => Ok(ctx.into_outcome()),
            Err(e) => Err(e),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Continue,
    Stop,
}

struct SigSet {
    pbfbss: Signal,
    pclnmode: Signal,
    pclnerr: Signal,
    atpd: Signal,
    atpn: Signal,
    atpp: Signal,
    brksw: Signal,
    new: Signal,
    tw: Signal,
    vsp: Signal,
}

impl SigSet {
    fn load(ld: &LiveData) -> Result<Self, ScflError> {
        Ok(SigSet {
            pbfbss: get_sig(ld, STATE_DID, "PBFBSS")?,
            pclnmode: get_sig(ld, STATE_DID, "PCLNMODE")?,
            pclnerr: get_sig(ld, STATE_DID, "PCLNERR")?,
            atpd: get_sig(ld, SHIFT_DID, "ATPD")?,
            atpn: get_sig(ld, SHIFT_DID, "ATPN")?,
            atpp: get_sig(ld, SHIFT_DID, "ATPP")?,
            brksw: get_sig(ld, SHIFT_DID, "BRKSW")?,
            new: get_sig(ld, ENGINE_DID, "NEW")?,
            tw: get_sig(ld, ENGINE_DID, "TW")?,
            vsp: get_sig(ld, ENGINE_DID, "VSP")?,
        })
    }
}

fn get_sig(ld: &LiveData, did: u16, symbol: &str) -> Result<Signal, ScflError> {
    ld.signals(SYSTEM, did as i64).iter().find(|s| s.symbol == symbol).cloned().ok_or(ScflError::OptionNotAvailable)
}

fn short_did(sig: &Signal, data: &[u8]) -> ScflError {
    let expected = sig.parts.iter().map(|(o, _)| o + 1).max().unwrap_or(0);
    ScflError::ShortDid { did: sig.did as u16, expected, got: data.len() }
}

/// Masked, bit-shifted value via HDS's own `Signal` (`(byte & mask) >> trailing_zeros`): `0`/`1` for bit fields — the
/// exact value `COMMS.GetParameter` returns (`(l_8 & mask) / lowest_bit`, comms.pseudo.txt 1468-1473) and HDS compares to 1.
fn norm1(sig: &Signal, data: &[u8]) -> Result<u8, ScflError> {
    sig.raw_parts(data).and_then(|p| p.first().copied()).ok_or_else(|| short_did(sig, data))
}

fn phys1(sig: &Signal, data: &[u8]) -> Result<f64, ScflError> {
    let r = sig.decode(data);
    match r.value.filter(|v| v.is_finite()) {
        Some(v) if r.error.is_empty() => Ok(v),
        _ => {
            let detail = if r.error.is_empty() { "converter produced no numeric value".to_string() } else { r.error };
            Err(ScflError::SignalDecode { did: sig.did as u16, symbol: sig.symbol.clone(), detail })
        }
    }
}

/// Sleep `d` checking `cancel` every 50 ms or less; returns `false` immediately when cancelled.
fn sleep_cancel(d: Duration, cancel: &dyn Fn() -> bool) -> bool {
    let end = Instant::now() + d;
    loop {
        if cancel() {
            return false;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

struct RunCtx<'a, 'c> {
    address: u32,
    relearn: bool,
    timing: Timing,
    sig: SigSet,
    t0: Instant,
    hc: &'a mut HondaCan,
    prompt: &'a mut dyn PromptHandler,
    cancel: &'c dyn Fn() -> bool,
    out: ScflOutcome,
}

impl<'a, 'c> RunCtx<'a, 'c> {
    fn into_outcome(mut self) -> ScflOutcome {
        self.out.elapsed_s = self.t0.elapsed().as_secs_f64();
        self.out
    }

    fn stop(&mut self, f: ScflFailure) -> Flow {
        self.out.ok = false;
        self.out.stored = false;
        self.out.messages = match &f {
            ScflFailure::AlreadyLearnedDeclined => ScflPrompt::RelearnConfirm.messages().iter().map(|s| s.to_string()).collect(),
            ScflFailure::Declined(p) => p.messages().iter().map(|s| s.to_string()).collect(),
            ScflFailure::Cancelled => Vec::new(),
            ScflFailure::Pclnerr { screen_lines, .. } => screen_lines.to_vec(),
            ScflFailure::Timeout { .. } => TIMEOUT_LINES.iter().map(|s| s.to_string()).collect(),
            ScflFailure::StoreFailed { lines } => lines.to_vec(),
        };
        self.out.failure = Some(f);
        Flow::Stop
    }

    fn ask(&mut self, p: ScflPrompt) -> bool {
        self.out.prompts_seen.push(p);
        self.prompt.on_prompt(self.hc, p)
    }

    fn read_shift(&mut self) -> Result<Vec<u8>, ScflError> {
        Ok(self.hc.client(self.address).read_did(SHIFT_DID)?)
    }

    fn read_engine(&mut self) -> Result<Vec<u8>, ScflError> {
        Ok(self.hc.client(self.address).read_did(ENGINE_DID)?)
    }

    fn read_state(&mut self) -> Result<Vec<u8>, ScflError> {
        let d = self.hc.client(self.address).read_did(STATE_DID)?;
        self.out.new_raw = Some(d.clone());
        Ok(d)
    }

    /// HDS's `while (cond != met)` condition loop with its screen prompt. `always_prompt` is true for HDS's unconditional
    /// `DP.DisplayScreen(0)` Enter screens and false for `GetParamVal`-guarded condition screens (HDS only displays those
    /// when `GetParamVal` fails the condition). Polls real DIDs until `check` holds (`Flow::Continue`), prompt declines
    /// or caller cancels (`Flow::Stop` with typed failure), or `precondition_timeout_s` elapses (`Err(PreconditionFailed)`).
    fn cond_wait<F>(&mut self, p: ScflPrompt, always_prompt: bool, fail_lines: &[&str], poll_s: f64, mut check: F) -> Result<Flow, ScflError>
    where
        F: FnMut(&mut Self) -> Result<bool, ScflError>,
    {
        if (self.cancel)() {
            return Ok(self.stop(ScflFailure::Cancelled));
        }
        if always_prompt || !check(self)? {
            if !self.ask(p) {
                return Ok(self.stop(ScflFailure::Declined(p)));
            }
            let end = Instant::now() + secs(self.timing.precondition_timeout_s.max(0.0));
            loop {
                if (self.cancel)() {
                    return Ok(self.stop(ScflFailure::Cancelled));
                }
                if check(self)? {
                    return Ok(Flow::Continue);
                }
                let now = Instant::now();
                if now >= end {
                    let mut lines: Vec<String> = fail_lines.iter().map(|s| s.to_string()).collect();
                    lines.push(format!("condition still unmet after {:.3} s hondascan precondition_timeout_s safety bound (HDS loops have no timeout)", self.timing.precondition_timeout_s));
                    self.hc.note(&format!("start clutch feedback learn precondition refused: {}", lines.join(" ")));
                    return Err(ScflError::PreconditionFailed(lines));
                }
                let left = end.saturating_duration_since(now).as_secs_f64();
                let wait = left.min(poll_s.max(0.0005));
                if !sleep_cancel(secs(wait), self.cancel) {
                    return Ok(self.stop(ScflFailure::Cancelled));
                }
            }
        }
        Ok(Flow::Continue)
    }

    /// Pre-routine HDS steps in exact `TestMode` order (lines 10219-10231), all BEFORE arming `WritePolicy`.
    fn pre_start(&mut self) -> Result<Flow, ScflError> {
        // 10219: EAT_COMMON_00.GetShiftToP -> CVT,ATPP == 1 (loop lines 8584-8590, DP.Wait 0x30d40).
        let f = self.cond_wait(ScflPrompt::ShiftP, false, &["Shift to \"P\" position."], self.timing.condition_poll_s, |s| {
            let d = s.read_shift()?;
            Ok(norm1(&s.sig.atpp, &d)? == 1)
        })?;
        if f == Flow::Stop {
            return Ok(Flow::Stop);
        }
        // 10220: sub_197de CONDITIONS modal Enter screen; 10221: SUPPLEMENT Actions modal Enter screen (both unconditional).
        if !self.ask(ScflPrompt::Conditions) {
            return Ok(self.stop(ScflFailure::Declined(ScflPrompt::Conditions)));
        }
        if !self.ask(ScflPrompt::Supplement) {
            return Ok(self.stop(ScflFailure::Declined(ScflPrompt::Supplement)));
        }
        // 10222 -> sub_199b5 (lines 10198): PBFBSS read; store old 0x2340 and PBFBSS before anything stateful.
        let old = self.read_state()?;
        let before = norm1(&self.sig.pbfbss, &old)? == 1;
        self.out.old_raw = Some(old.clone());
        self.out.pbfbss_before = Some(before);
        self.hc.note(&format!("start clutch feedback learn: PBFBSS before = {} (DID 0x2340 byte 23 mask 0x40), old 0x2340 recorded", u8::from(before)));
        if before {
            // sub_199b5 asks 'Learning is already completed.' / 'Do you want to learn again?' (CVCFB_05_01_02/03).
            // `sub_199b5` returns 0 (learn again) only when Question is Yes; returns 1 -> `goto L19e3d` (EndComms, exit) on No.
            let yes = self.ask(ScflPrompt::RelearnConfirm);
            if !yes || !self.relearn {
                self.out.already_learned = true;
                self.out.pbfbss_after = Some(true);
                self.hc.note("start clutch feedback learn: PBFBSS already 1 and relearn not confirmed; clean exit without 31 01 (sub_199b5)");
                return Ok(self.stop(ScflFailure::AlreadyLearnedDeclined));
            }
        }

        // 10225-10226: l_4 = 0x493e0 (300,000 milli-rpm = 300 rpm); EAT_COMMON_00.EngineStart polls CVT,NEW >= l_4 (8480-8487).
        let f = self.cond_wait(ScflPrompt::EngineStart, false, &["Start the engine."], self.timing.condition_poll_s, |s| {
            let d = s.read_engine()?;
            Ok(phys1(&s.sig.new, &d)? >= ENGINE_START_MIN_RPM)
        })?;
        if f == Flow::Stop {
            return Ok(Flow::Stop);
        }

        // 10227: sub_195fe CVT,TW (qType 5 = degC, converter 3177 x-40): pass when 80 <= TW <= 105 (`< 80` or `> 105` loops, lines 10116-10120, 10145-10148).
        let f = self.cond_wait(
            ScflPrompt::CoolantTemp,
            false,
            &["Please wait until the engine coolant temperature is between 80 and 105."],
            self.timing.condition_poll_s,
            |s| {
                let d = s.read_engine()?;
                let tw = phys1(&s.sig.tw, &d)?;
                Ok((TW_MIN_C..=TW_MAX_C).contains(&tw))
            },
        )?;
        if f == Flow::Stop {
            return Ok(Flow::Stop);
        }

        // 10228: GetFootBrakeOn -> on vehicle CAN reads CVT,BRKSW (`GetParamVal != 1` loops, lines 8498, 8507-8513).
        let f = self.cond_wait(ScflPrompt::FootBrake, false, &["Press and hold the brake pedal during learning."], self.timing.condition_poll_s, |s| {
            let d = s.read_shift()?;
            Ok(norm1(&s.sig.brksw, &d)? == 1)
        })?;
        if f == Flow::Stop {
            return Ok(Flow::Stop);
        }

        // 10229: VehicleStop -> CVT,VSP (lines 8393-8411); hondascan requires strict 0 km/h (see VSP_STOP_MAX_KMH doc).
        let f = self.cond_wait(ScflPrompt::VehicleStop, false, &["Stop the vehicle"], self.timing.vsp_poll_s, |s| {
            let d = s.read_engine()?;
            Ok(phys1(&s.sig.vsp, &d)? <= VSP_STOP_MAX_KMH)
        })?;
        if f == Flow::Stop {
            return Ok(Flow::Stop);
        }

        // 10230: Actions FIRST STEP modal Enter screen (CVCFB_10_01_02..05) comes BEFORE GetShiftToN in HDS (10230 then 10231).
        if !self.ask(ScflPrompt::ShiftNAndConfirm) {
            return Ok(self.stop(ScflFailure::Declined(ScflPrompt::ShiftNAndConfirm)));
        }
        // 10231: GetShiftToN -> live CVT,ATPN == 1 check/loop after Enter (lines 8557-8564, DP.Wait 0x30d40 = 0.2 s).
        self.cond_wait(ScflPrompt::ShiftN, false, &["Shift to neutral"], self.timing.condition_poll_s, |s| {
            let d = s.read_shift()?;
            Ok(norm1(&s.sig.atpn, &d)? == 1)
        })
    }

    fn execute(&mut self) -> Result<(), ScflError> {
        // 10232: CM.RoutineControl(1, 0x1145, -1) — bare 31 01 11 45, whitelisted by WritePolicy strictly around this
        // one call (0 retries in uds.rs 357-360; disarmed before any subsequent prompt, poll or store step).
        let rsp = {
            let client = self.hc.client(self.address);
            client.routine = Some(WritePolicy::single(write_spec()));
            let res = client.routine_control(&START_REQ);
            client.routine = None;
            res?
        };
        self.hc.note(&format!("start clutch feedback learn: routine start 31 01 11 45 accepted ({})", hex(&rsp)));
        self.out.stage = ScflStage::Step1N;

        // 10233: sub_194f2('CVCFB_12_01_02', 'CVCFB_12_01_03', 0x3dfd240, 32, 132).
        // Screen is non-modal progress bargraph; notify once before polling (non-blocking on human input in HDS).
        if !self.ask(ScflPrompt::ExecutingStep1) {
            self.stop(ScflFailure::Declined(ScflPrompt::ExecutingStep1));
            return Ok(());
        }
        match self.poll_mode(32, self.timing.step1_timeout_s, ScflStage::Step1N)? {
            Flow::Stop => return Ok(()),
            Flow::Continue => {}
        }

        // 10247: cvt_scfl_74_18.$CODE() — step 2a: poll CVT,ATPD == 1 automatically (no Enter, 90 s window, 0.2 s DP.Wait).
        self.out.stage = ScflStage::Step2WaitD;
        if !self.ask(ScflPrompt::ShiftDReady) {
            self.stop(ScflFailure::Declined(ScflPrompt::ShiftDReady));
            return Ok(());
        }
        let d_start = Instant::now(); // TIMINGS.StartTimer after screen display (line 9983)
        loop {
            if (self.cancel)() {
                self.stop(ScflFailure::Cancelled);
                return Ok(());
            }
            // HDS captures ElapsedTime before reading ATPD and tests it only when ATPD != 1 (lines 9987-9992).
            let elapsed = d_start.elapsed().as_secs_f64();
            let d = self.read_shift()?;
            let ready = norm1(&self.sig.atpd, &d)? == 1;
            let timed_out = !ready && elapsed > self.timing.d_wait_timeout_s;
            // DP.Wait(0x30d40) is at the bottom of every iteration, including the one that exits (line 9997).
            if !sleep_cancel(secs(self.timing.d_poll_interval_s), self.cancel) {
                self.stop(ScflFailure::Cancelled);
                return Ok(());
            }
            if ready {
                break;
            }
            if timed_out {
                // TestMode 10277-10278: shows CVCFB_35_01_02 ('This function has timed out.') and CVCFB_35_01_03 ('Press [ENTER].').
                self.stop(ScflFailure::Timeout { step: ScflStage::Step2WaitD, timeout_s: self.timing.d_wait_timeout_s });
                return Ok(());
            }
        }

        // 10248: sub_194f2('CVCFB_14_01_02', 'CVCFB_14_01_03', 0xbebc200, 130, 132) — 200 s window, target 130, abort 132.
        self.out.stage = ScflStage::Step2Execute;
        if !self.ask(ScflPrompt::ExecutingStep2) {
            self.stop(ScflFailure::Declined(ScflPrompt::ExecutingStep2));
            return Ok(());
        }
        // No initial delay after seeing D before first PCLNMODE read: sub_194f2 reads GetParamVal at top of loop (line 10091).
        if self.poll_mode(130, self.timing.exec_timeout_s, ScflStage::Step2Execute)? == Flow::Stop {
            return Ok(());
        }

        // 10262-10301: store sequence.
        self.out.stage = ScflStage::Store;
        // 10262: GetShiftToP -> CVT,ATPP == 1 programmatically verified BEFORE ignition OFF prompt/key cycle.
        if self.cond_wait(ScflPrompt::ShiftP, false, &["Shift to \"P\" position."], self.timing.condition_poll_s, |s| {
            let d = s.read_shift()?;
            Ok(norm1(&s.sig.atpp, &d)? == 1)
        })? == Flow::Stop
        {
            return Ok(());
        }
        // 10263: Actions ('Learning finished correctly.', 'Press [ENTER] to store the learning value in the EEPROM.') — Enter.
        if !self.ask(ScflPrompt::StoreConfirm) {
            self.stop(ScflFailure::Declined(ScflPrompt::StoreConfirm));
            return Ok(());
        }
        // 10264: CM.IgnMonitor(IGN_OFF). Handler performs the key off; runner checks callback result.
        if !self.ask(ScflPrompt::IgnitionOff) {
            self.stop(ScflFailure::Declined(ScflPrompt::IgnitionOff));
            return Ok(());
        }
        // 10265: CM.IgnMonitor(IGN_ON), then 10266 EngineStart (CVT,NEW >= 300 rpm checked live below).
        if !self.ask(ScflPrompt::IgnitionOnAndStartEngine) {
            self.stop(ScflFailure::Declined(ScflPrompt::IgnitionOnAndStartEngine));
            return Ok(());
        }
        if self.cond_wait(ScflPrompt::EngineStart, false, &["Start the engine."], self.timing.condition_poll_s, |s| {
            let d = s.read_engine()?;
            Ok(phys1(&s.sig.new, &d)? >= ENGINE_START_MIN_RPM)
        })? == Flow::Stop
        {
            return Ok(());
        }
        // 10267: DP.Wait(0xf4240) = 1 s AFTER engine start confirmed and BEFORE reading PBFBSS (interruptible on cancel).
        if !sleep_cancel(secs(self.timing.post_store_wait_s), self.cancel) {
            self.stop(ScflFailure::Cancelled);
            return Ok(());
        }
        // 10268: PBFBSS == 1? Fresh DID 0x2340 read via real UDS; read failure propagates (`?`) and is never treated as success.
        let d = self.read_state()?;
        let stored = norm1(&self.sig.pbfbss, &d)? == 1;
        self.out.pbfbss_after = Some(stored);
        if stored {
            self.out.ok = true;
            self.out.stored = true;
            self.out.stage = ScflStage::Done;
            self.out.failure = None;
            self.out.messages = STORE_OK_LINES.iter().map(|s| s.to_string()).collect();
            self.hc.note(&format!("start clutch feedback learn: stored, PBFBSS bit 0x{:02X} set after key cycle (final 0x2340 = {})", PBFBSS_MASK, hex(&d)));
        } else {
            self.hc.note(&format!("start clutch feedback learn: store failed, PBFBSS still 0 after key cycle (final 0x2340 = {})", hex(&d)));
            self.stop(ScflFailure::StoreFailed { lines: STORE_FAIL_LINES.iter().map(|s| s.to_string()).collect() });
        }
        Ok(())
    }

    /// `sub_194f2` (lines 10077-10111): tight poll of `CVT,PCLNMODE` (hondascan paces by `poll_interval_s`, HDS has no
    /// `DP.Wait` — documented). Only `target` (32 or 130) and `132` stop the loop; every other value continues polling.
    /// Timeout is strict `ElapsedTime > l_8` checked AFTER the `PCLNMODE` read (lines 10091-10105).
    fn poll_mode(&mut self, target: u8, timeout_s: f64, stage: ScflStage) -> Result<Flow, ScflError> {
        let start = Instant::now(); // TIMINGS.StartTimer(&l_18) line 10079
        loop {
            if (self.cancel)() {
                return Ok(self.stop(ScflFailure::Cancelled));
            }
            let d = self.read_state()?; // line 10091: CM.GetParamVal('CVT,PCLNMODE', 0)
            let mode = norm1(&self.sig.pclnmode, &d)?;
            self.out.pclnmode = Some(mode);
            // HDS checks the elapsed timer AFTER deciding from the value (lines 10092-10108): a late reply is a
            // timeout even when it carried the target or 132 (the timeout branch does not read PCLNERR).
            if start.elapsed().as_secs_f64() > timeout_s {
                // l_20 > l_8 -> l8_24 = 1 (timeout, lines 10103-10108). HDS shows timeout screen, does NOT read PCLNERR.
                return Ok(self.stop(ScflFailure::Timeout { step: stage, timeout_s }));
            }
            if mode == target {
                // l_1c == l_c -> l8_24 = 2 (success, case 2 in TestMode, lines 10099-10101).
                return Ok(Flow::Continue);
            }
            if mode == 132 {
                // l_1c == l_10 (132) -> l8_24 = 0 -> sub_19246() which issues a FRESH GetParamVal('CVT,PCLNERR', 0) (line 10007).
                let err_raw = self.read_state()?;
                let code = norm1(&self.sig.pclnerr, &err_raw)?;
                self.out.pclnerr = Some(code);
                self.hc.note(&format!("start clutch feedback learn: PCLNMODE=132 in {}, fresh PCLNERR={code} (DID 0x2340 = {})", stage.as_str(), hex(&err_raw)));
                let known = pclnerr_lines(code).is_some();
                let screen_lines: Vec<String> = pclnerr_screen_lines(code).into_iter().map(str::to_string).collect();
                let f = ScflFailure::Pclnerr { code, text: pclnerr_text(code), screen_lines, known, step: stage };
                return Ok(self.stop(f));
            }
            if !sleep_cancel(secs(self.timing.poll_interval_s), self.cancel) {
                return Ok(self.stop(ScflFailure::Cancelled));
            }
        }
    }
}
