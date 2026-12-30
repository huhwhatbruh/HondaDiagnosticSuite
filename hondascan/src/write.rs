//! Writing functions: the whitelist, the wire form and the per-function conditions.
//!
//! STATUS: written against HDS's decompiled code and strict fake ECUs; never sent to a real car. Authorization and
//! conditions: only functions HDS itself defines, whitelisted per system and function,
//! `confirm: true` on every request plus a confirmation the person ticks, only when the expected VIN matches,
//! HDS's conditions, the old value read and stored first, every frame logged, and a fake at least as strict as the ECU.
//! A write is not an actuator test: the routine itself changes stored adaptation data.
//!
//! Entry 1: E-VTC learning, `EVTCLEARN.LearnSub` (PGMFI_INSP 20307-20350). HDS prompts an ignition off/on cycle
//! (`CM.IgnMonitor`, 20295-20296), enters session 3, sends `31 01 02 18 02` (RoutineControl start, routine 0x0218,
//! option 02), waits `DP.Wait(0x989680)` = 10 s (the same value is labelled `10s` in EAT_app 345-347), then reads
//! `PGM-FI,EVTCZPEND` and treats 1 as success. The signal is DID
//! 0x266C byte 37 bit 0x80 (`decoded/can_signal_parts.csv` row 6331). `LearnSub`'s normal caller passes 0, so HDS does
//! **not** send the stop request after a success; the stop bytes below are HDS's, sent by its `LearnSub(1)` path and by
//! hondascan when a run is aborted or the read-back does not confirm the learn.
//!
//! HDS lists this entry for the car's system: the PGM-FI Adjustment menu (`pgmfi.umf` `sub_13e1`, entry 0x13e1) adds
//! it only when `HUTILS.IsVehicleCan()` and both `find_data('PARAM_REC', ...)` lookups resolve, `PGM-FI,EVTCZPEND` and
//! `PGM-FI,HEVOPSTAT` (database lookups made after `CM.EndComms()`; `README.md`, "First write-function candidates").
//! Both signals are defined for CANFI system 35, the car's system, so the `system: "CANFI"` whitelist is
//! the equivalent gate. The car refuses `22 26 91` (HEVOPSTAT) with `7F 22 31`; the menu check does not read it, and
//! this learn reads only `22 26 6C`.
//!
//! Entry 2: CVT inclination-sensor initial learn, `CVT_ISL.InitialLearn` (`ATM.umf` entry `0x137d`, EAT_SOL_TST 4479-4485)
//! through `sub_af69(0)` and `sub_abf4` (4270-4380). The CAN path checks `CVT,ATPP == 1` and `CVT,NEW == 0` (engine speed,
//! DID 0x2301 bytes 7-8), enters session 3, and sends `31 01 11 48` (stage one, count 1) or `31 01 11 49` (stage two,
//! count 17 from SLPLMOD 0-3 and count 34 from SLPLMOD 16; `CM.RoutineControl(1, ..., -1)`, CM 523-543: no control bytes).
//! It then polls `CVT,SLPLMOD` (DID 0x2340 byte 29) for up to `0x7a1200` = 8 s; 2 and 18 are success, 3 and 19 are errors
//! and `sub_b3b7` reads `CVT,SLPLERR` (byte 30) for the code (4487-4528). HDS's loop has no explicit delay (it reads the DID
//! as fast as the ECU answers, 4336-4375); hondascan paces it at 100 ms -- a chosen floor, not an HDS interval -- inside
//! HDS's 8 s window. **HDS sends no RoutineControl stop in this procedure**, so `stop` is None and the runner never invents
//! one. HDS prompts an ignition off/on between stages (`CM.IgnMonitor`, 4411-4413, not automated here); stage two is exposed
//! as `cvt_isl_learn_two_1` (count 17, SLPLMOD 0-3 -> 18) and `cvt_isl_learn_two_2` (count 34 after ignition cycle,
//! SLPLMOD 16 -> 2). The menu gate is `ATFT.CANCVTMenu` (ATM.umf entry 0x137d), which adds `CVT_ISL.TestMode` when
//! `find_data('PARAM_REC','CVT,SLOPE0')` resolves; `SLOPE0` is CANCVT DID 0x2340 byte 23 bit 0x10, so HDS lists it for this car.
//!
//! Entry 3: meter US smart maintenance resets — item A and items 1-7 (`METERADJUST.TestMode`, Meterapp.umf 2419-2440, ->
//! `sub_796d` -> `MaintMinder` -> `sub_7231` (2207-2315) -> `Reset` -> `sub_65f9`, 1840-1866). HDS's procedure changes
//! no session, checks no DTCs and no engine/park conditions: it reads the item's old remaining value from DID 0x7068
//! (item A: bytes 10-11, `METER,OUT_USS_ITARDI`; item n: bytes 10+2n-11+2n, `METER,OUT_USS_ITnRDI`), sends `31 01 70 2x`
//! (RoutineControl start, routine 0x7021 for item A and 0x7022-0x7028 for items 1-7, no option bytes), then polls
//! `31 03 70 2x` (`CM.RoutineControlWithStatus(3, ...)`) until the status is not 0x7F; 0 is complete and anything
//! else is a failure. **HDS sends no RoutineControl stop in this procedure**, so `stop` is None and the runner never
//! invents one. The status layout: test.dll `FUN_1001393d` case 0x134 drops the CAN header and two payload bytes
//! (`test.dll` 0x1001393d case 0x134), so HDS's `sub_65f9` checks buffer byte 2; on the wire the positive reply is
//! `71 03 70 2x <status>` and the status is byte 4 — derived and verified by `tools/meterstatus.py`, which executes
//! HDS's own `sub_65f9` with mocked replies (`README.md`, "The meter maintenance reset"). The menu gate is
//! `METERADJUST.TestMode` needing `METER,FNC_USSM == 1` or `FNC_EUSM == 1`; the car's `22 7010` byte 11 = 0x80 gives
//! FNC_USSM = 1 (CST_USS_RDCALC is unsupported, `7F 22 31`, so `sub_796d` binds MaintMinder, not MaintMinder_Days).
//! Item A is always offered; items 1-7 only when their enable bit in 0x7068 byte 7/8 is set. The car's byte 7 = 0xF8
//! enables items 1-5 (IT1EN 0x80, IT2EN 0x40, IT3EN 0x20, IT4EN 0x10, IT5EN 0x08; IT6EN 0x04, IT7EN 0x02, IT8EN 0x01
//! and byte 8's IT9EN are clear). hondascan whitelists item A and all seven items `meter_maint_1`..`meter_maint_7`,
//! each gated by its enable-bit condition (`meter_item1_enabled`..`meter_item7_enabled`, the equivalent of HDS's
//! FastReader menu build, sub_7231 2264-2286), so items 6-7 are refused on this car while remaining available for
//! vehicles whose `0x7068` byte 7 enables them. The item texts are HDS's help screens (`4R_MET_USM_ITEM_1..7`): 1 rotate
//! tires and check tire inflation/condition, 2 air cleaner element + dust/pollen filter + drive belt, 3 transmission
//! fluid, 4 spark plugs + valve clearance + timing belt/water pump, 5 engine coolant, 6 rear differential fluid,
//! 7 brake fluid. Item 3's distance displays as "----" while `OUT_USS_IT3JDGMETH` (byte 9 bit 0x02) = 0 and
//! `FNC_MISSION` != 0 (sub_7231 2289-2299) — display only, the reset is the same procedure. The VIN gate reads the
//! PCM's F190 (`vin_system: Some("CANFI")`) because the meter refuses F190 (`7F 22 31`).
//!
//! Entry 4: CANEPS steering end position learning (`STENDLEARN.Main`, `EPS_APP.pseudo.txt` 1627-1665 -> `sub_580e` notice,
//! `sub_53ce` DTC check and `CANEPS,ZNE` >= 0x7A120 milli-rpm = 500 rpm, `sub_563d` session 3, 50 ms wait,
//! `CM.RoutineControl2WithStatus(1, 0x48F7, 7, {FF 11 11 11 11 11 11}, 8)`, `sub_5588` sequential polling of
//! `ZEL_LEARNING_R`, `ZEL_LEARNING_L` and `ZWL_STATUS` in DID 0x480A byte 21 with 200 ms pacing and a 30 s window each,
//! then stop `31 02 48 F7` with no options; `4R_STENDLEARN_03_01` says "The engine is NOT running." while the code
//! waits for `ZNE >= 500 rpm`, so hondascan requires engine running). The menu gate is `HUTILS.IsAnyPpidEnabled(0x480A, 1)`
//! and `EPS.PSSTART_09_01` exposes `STENDLEARN.Main`.
//!
//! Entry 5: CANEPS steering angle sensor value clear (`EPSSTANGCLR.Main`, `EPS_APP.pseudo.txt` 2649-2675 -> `sub_87d4`
//! prep `31 01 48 FB` in the default session, where HDS accepts the positive reply or status 212 (wire NRC 0x22
//! conditionsNotCorrect); then `sub_8654` `CM.WriteDataRecord(0x48FA, 3, {01 00 00}, 10)` -> `2E 48 FA 01 00 00` and
//! positive `6E 48 FA` acknowledgement; HDS's internal 219 failure maps to NRC 0x72 generalProgrammingFailure and
//! "Clear has failed."; no session change and no stop). The stated conditions are "1. Stop the engine." and "2. Ensure
//! no DTCs are stored in the EPS control unit."; hondascan enforces `CANEPS,ZNE = 0 rpm` and a DTC check, stores the full
//! DID 0x480A snapshot as backup, and reports that there is no readable learned-value field or automated ignition cycle.
//! `MA_EPS_CONTROL` is a control function, not a stored-value write, and is not whitelisted.
//!
//! Entry 6: separate electric-parking-brake unit brake pad exchange mode (`EPBBPM_596_12.Start`, `EPB_app.pseudo.txt`
//! 405-659). HDS enters session 3, checks all four wheel speeds 0 and `EPB,BATV` > 0x2710 mV (10 V), then loops on
//! `EPB,SPBL` (DID 0x4101 byte 23): at 0x55 it runs `31 01 41 52` (enter, polled every 500 ms until status 0 and buffer
//! byte 5 = 14, i.e. wire byte 7 = 0x0E), and at 0x96 it runs `31 01 41 53` (leave, status 0). HDS sends no stop and no
//! `10 01`; hondascan stores `SPBL` as the old value, gates each branch on its state plus the wheel/battery conditions,
//! and leaves the extended session to time out. Unconfirmed on a car: no vehicle in hand uses the separate unit.
//!
//! Entry 7/8: E-DPS (rear-differential electric AWD) G-sensor neutral learning (`G_SENSOR_LRN.TestMode`,
//! `EDPS_APP.pseudo.txt` 1220-1237 -> `sub_3d91` -> `EDPS_COMMON.NeutralLearn` 1326-1358) and air purge
//! (`AIR_BLEED.TestMode` 249-261 -> `sub_c35` -> `sub_b2d` 164-192). Both enter session 3, check stored DTCs and all
//! four wheel speeds 0 (`E-DPS,AHSVW1..4`, DID 0x6112 bytes 22-29); air purge also requires `E-DPS,AHSNEN` > 0x7A120
//! milli-rpm (500 rpm, DID 0x6112 bytes 8-9). G-sensor start is `31 01 6F 08` with no options; air purge start is
//! `31 01 61 73 02` (option byte 2). Both poll `31 03 6F 08|61 73` every 100 ms until status 0 (success) or 0x80
//! (failure; other non-zero bytes keep polling in HDS); HDS sends no stop and later prompts an ignition cycle, which
//! hondascan does not automate. The old value is the `AHSE2SPT` status byte (DID 0x6110 byte 9: bit 0 longitudinal
//! G sensor learning, bit 1 air purge for rear differential, converter 549 0=Incomplete/1=Complete). No vehicle capture
//! exists for E-DPS `0x6F08`/`0x6173`; the fake is the only ECU these have touched.
//!
//! Entry 9: separate electric-parking-brake unit sensor calibration (`EPBSCA_596_11.Start`, `EPB_app.pseudo.txt`
//! 857-925 -> `sub_2b02` session 3, `sub_2981` all four wheel speeds 0, `sub_28a2`). HDS sends `31 01 41 50` with no
//! options, polls `31 03 41 50` every 100 ms until the stripped status byte is not 0x7F, requires status 0, then
//! prompts an ignition off/on cycle (not automated) and ends comms. There is no stop and no `10 01`. hondascan stores
//! the full DID 0x4101 snapshot as the old value and leaves the extended session to time out. Unconfirmed on a car:
//! no vehicle in hand uses the separate unit.
//!
//! Entry 10: ABS/VSA all sensor calibration (`CANABS_ALLSENSOR.TestMode`, `ABS.umf` entry `0x1eeb0`,
//! `decompiled/ABS.pseudo.txt` 10400-10434). The menu gate is `HUTILS.IsAnyPpidEnabled(0x4005, 1)`; hondascan reads
//! DID 0x4005 as its stand-in and stores the full 56-byte snapshot. `sub_1edec` shows the start messages ("This
//! function calibrates all the sensors of this system. For details, refer to service manual.", "There are no DTCs(except
//! for Sensor calibration DTCs)", "Stop the vehicle", "Do you wish to continue?"), `sub_1edd8` enters session 3, and
//! `sub_1ec89` waits while `HONDA ABS,LFWSDAT` > 0 (DID 0x4004 byte 8; hondascan requires all four wheel speeds
//! `LFWSDAT`/`RFWSDAT`/`LRWSDAT`/`RRWSDAT` = 0, bytes 8-11). `sub_1ec6d` then runs `sub_1eb57(0x40c0)` (clear) and
//! `sub_1eb3b` runs `sub_1eb57(0x40c1)` (calibration). `sub_1eb57` calls
//! `CM.RoutineControl2WithStatus(1, id, 1, &l_e, 10)` with the zeroed buffer `&l_e`, so the wire form carries option
//! byte 0: `31 01 40 C0 00` and `31 01 40 C1 00` (executed under umfexec; the `l8_5 = 1` write is outside the copied
//! buffer). A clear start return code 214 (COMMS `sub_1aec` maps 214 -> NRC 0x31) is accepted and skips its monitor;
//! any other refused start fails (the calibration start accepts no NRC). A positive start polls `31 03 <id>` every
//! `DP.Wait(0x186a0)` = 100 ms until wire byte 4 is 0 (success) or another value other than 0x7F (failure); HDS sends
//! no stop. On calibration failure with wire byte 5 != 0, `sub_1e8b2` sends one more `31 03 40 C1` and reads wire byte
//! 5 for the bit messages (1 YAW Sensor Error, 2 Longitudinal Sensor Error, 4 Lateral Sensor Error, 8 Master Pressure
//! Sensor Error (Release the foot brake pedal), 16 Steering Sensor Error, 32 Vehicle Speed Detection) followed by
//! `ABSVSA_AlSEN_03_01_07` retry text. `sub_1ea92` prompts ignition off/on after the run (not automated); HDS ends its
//! comms without `10 01`, while hondascan restores session 01 after the run as cleanup (`end_session: true`). No
//! vehicle capture exists for CANABS 0x4004/0x4005/0x40C0/0x40C1; the strict fake is the only ECU these have touched.
//!
//! Not reproduced: HDS's ignition-off/on prompts and the comms re-open after them (`CM.IgnMonitor`/`CM.IgnCheck`);
//! hondascan keeps the link up. Whether either learn needs that cycle is unconfirmed. The meter, EPSSTANGCLR and
//! separate-EPB pad procedures have no such automated cycle.
//!
//! Measured on the car (not a write): `22 26 6C` answered 76 times across the two 2026-10 recordings, 54 data bytes,
//! byte 37 bit 0x80 = 0 every time (`README.md`, "Writing functions"), so the read-back path and the old-value
//! gate hold on this car. `22 23 40` answered 3 (ELM) + 5 (J2534) times with 36 data bytes, SLPLMOD = 0 and
//! SLPLERR = 0 every time; `22 23 21` returned ATPP 0 and 1, and `22 23 01` engine speeds 721-1336 rpm in the recorded
//! samples (the engine was running), so the CVT conditions gate correctly. The meter's reads are measured too:
//! `22 7010` byte 11 = 0x80 (FNC_USSM), and `22 7068` answered 54 data bytes (the database's packet size agrees) with
//! byte 7 = 0xF8 (items 1-5 enabled), bytes 10-11 = 0x003C (item A remaining distance 60, in all eight recordings),
//! 12-13 = 0x0C1E (item 1, decreasing 0x0C1E..0x0C13 across the drive), 14-15 = 0x17F9 (item 2), 16-17 = 0x0000
//! (item 3, whose display is "----" while IT3JDGMETH = 0), 18-19 = 0x73F9 (item 4) and 20-21 = 0x7FFF (item 5); the
//! meter refused `22 F1 90` with `7F 22 31`, so the PCM-VIN gate is the one the car accepts. None of these routines
//! has ever been sent to the car.
use crate::actuator::condition;
use crate::hexfmt::{hex, hex_spaced_upper};
use std::collections::BTreeSet;
use std::fmt;

pub const ROUTINE_CONTROL: u8 = 0x31;
pub const WRITE_DID: u8 = 0x2E;

#[derive(Debug, Clone, PartialEq)]
pub struct WriteRefused(pub String);

impl fmt::Display for WriteRefused {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for WriteRefused {}

fn refuse<T>(s: String) -> Result<T, WriteRefused> {
    Err(WriteRefused(s))
}

/// The value read and stored before the write, in the DID HDS reads it from. `len` is 1 for a bit/byte field, 2 for a
/// big-endian word (the meter's remaining distance). When `snapshot` is true the whole DID payload is stored instead and
/// `offset`/`len` are unused.
#[derive(Debug, Clone, Copy)]
pub struct OldValue {
    pub did: u16,
    pub offset: usize,
    pub len: usize,
    pub label: &'static str,
    pub snapshot: bool,
}

/// How HDS proves a write ran: one field of a DID, and the values it reads as success and as a reported error.
#[derive(Debug, Clone, Copy)]
pub struct ReadBack {
    pub did: u16,
    pub offset: usize, // byte in the DID's data
    pub mask: u8,      // bit(s) in that byte
    pub success: &'static [u8], // values (after the mask) HDS treats as success
    pub error: &'static [u8],   // values HDS treats as a reported error (empty: none)
    pub error_offset: Option<usize>, // a second field in the same DID with the error code
}

impl ReadBack {
    pub fn value(&self, data: &[u8]) -> Option<u8> {
        data.get(self.offset).map(|b| b & self.mask)
    }

    pub fn reads(&self, data: &[u8]) -> Option<bool> {
        self.value(data).map(|v| self.success.contains(&v))
    }

    pub fn is_error(&self, data: &[u8]) -> bool {
        self.value(data).is_some_and(|v| self.error.contains(&v))
    }

    pub fn error_code(&self, data: &[u8]) -> Option<u8> {
        self.error_offset.and_then(|o| data.get(o).copied())
    }
}

/// HDS's routine-result monitor (`CM.RoutineControlWithStatus(3, ...)` / `RoutineControl2WithStatus(3, ...)`): the
/// status byte in the reply. The meter's `sub_65f9` keeps polling while it reads 0x7F, treats 0 as complete and treats
/// anything else as a failure. `failure` names an explicit failure status when HDS stops only on that one and keeps
/// polling on every other non-zero byte (EDPS_COMMON.NeutralLearn/AirPurge stop on 0x80 and keep polling otherwise);
/// None means any status other than pending/success is a failure. `tail` lists additional `(wire_byte, expected)`
/// checks HDS makes after a success status (the separate EPB enter branch's buffer byte 5 = wire byte 7 = 14); empty
/// when HDS reads only the status.
/// HDS's error-bit byte in a routine-result monitor reply (`sub_1e8b2`, CANABS_ALLSENSOR calibration): when the final
/// status fails and the byte at `wire_byte` is non-zero, HDS sends one more monitor request and displays each set bit's
/// message plus the retry text.
#[derive(Debug, Clone, Copy)]
pub struct ErrorBits {
    pub wire_byte: usize, // byte in the wire reply (after `71 03 <rid>`: status is byte 4, error bits byte 5)
    pub bits: &'static [(u8, &'static str)], // (mask, HDS message) in HDS's display order
    pub retry: &'static str,
}

/// The CANABS_ALLSENSOR calibration error bits (`ABS.pseudo.txt` sub_1e8b2, 10221-10253; messages from tblMnemonics
/// ABSVSA_AlSEN_03_01_01..07 via Messages_ENG).
pub const ABS_SENSOR_ERROR_BITS: ErrorBits = ErrorBits {
    wire_byte: 5,
    bits: &[
        (0x20, "Vehicle Speed Detection"),
        (0x10, "Steering Sensor Error"),
        (0x08, "Master Pressure Sensor Error (Release the foot brake pedal)"),
        (0x04, "Lateral Sensor Error"),
        (0x02, "Longitudinal Sensor Error"),
        (0x01, "YAW Sensor Error"),
    ],
    retry: "Retry the sensor calibration.\nIf this error occurs again, reassemble the repaired part and retry sensor calibration.",
};

#[derive(Debug, Clone, Copy)]
pub struct RoutineStatus {
    pub pending: u8,
    pub success: u8,
    pub failure: Option<u8>,
    pub tail: &'static [(usize, u8)],
    /// When set, a final failure status with a non-zero byte here triggers HDS's one-request error-bit detail read
    /// (`sub_1e8b2`: `31 03 40 C1`) and decodes those bits into the result errors.
    pub error_bits: Option<ErrorBits>,
}

/// One field of a multi-field DID proof (EPS STENDLEARN's three sequential flags), with HDS's status-screen prompt.
#[derive(Debug, Clone, Copy)]
pub struct ProofField {
    pub name: &'static str,
    pub offset: usize,
    pub mask: u8,
    pub success: &'static [u8], // values (after the mask) HDS reads as done
    pub prompt: &'static str,   // HDS's status-screen instruction shown while waiting for this field
}

impl ProofField {
    pub fn value(&self, data: &[u8]) -> Option<u8> {
        data.get(self.offset).map(|b| b & self.mask)
    }

    pub fn reads(&self, data: &[u8]) -> Option<bool> {
        self.value(data).map(|v| self.success.contains(&v))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FieldsProof {
    pub did: u16,
    pub fields: &'static [ProofField],
}

/// How a write is proved to have run.
#[derive(Debug, Clone, Copy)]
pub enum Proof {
    Did(ReadBack),
    Status(RoutineStatus),
    Fields(FieldsProof),
    /// A positive `6E <did16>` acknowledgement to the exact WriteDataByIdentifier step (EPSSTANGCLR has no readable
    /// learned-value field or read-back).
    WriteAck,
}

/// A routine HDS runs before the main write (CANABS_ALLSENSOR clear `0x40C0` before calibration `0x40C1`): the exact
/// start and monitor requests, accepted start NRCs that make HDS skip this stage's monitor, and no stop. It uses the
/// write's `poll_ms`/`timeout_s`. The stage's status proof is pending 0x7F, success 0, any other final status failure.
#[derive(Debug, Clone, Copy)]
pub struct PrepStage {
    pub start: &'static [u8],
    pub monitor: &'static [u8],
    /// Negative response codes on `start` HDS treats as acceptable (CANABS clear accepts 214 -> NRC 0x31 and skips
    /// the monitor, treating the clear stage as complete).
    pub start_nrc: &'static [u8],
    /// Pacing and window for the prep monitor (CANABS_ALLSENSOR: 100 ms and hondascan's 60 s bound).
    pub poll_ms: u64,
    pub timeout_s: f64,
}

/// One HDS write function: the exact requests, the read-back that proves it ran, and HDS's own conditions.
#[derive(Debug, Clone, Copy)]
pub struct Write {
    pub key: &'static str,
    pub system: &'static str,
    pub name: &'static str,
    /// Optional routine run first with its own start/monitor and accepted start NRCs (CANABS_ALLSENSOR clear).
    pub prep: Option<PrepStage>,
    pub start: &'static [u8],        // the exact RoutineControl start request
    pub stop: Option<&'static [u8]>, // the exact RoutineControl stop request, when HDS sends one
    pub monitor: Option<&'static [u8]>, // HDS's routine-result monitor request, when the proof is a status byte
    /// Exact WriteDataByIdentifier request sent after `start`, when the procedure writes a data record (EPSSTANGCLR).
    pub write: Option<&'static [u8]>,
    /// Negative response codes on `start` HDS treats as acceptable (EPSSTANGCLR prep accepts 212 -> NRC 0x22).
    pub start_nrc: &'static [u8],
    pub old: OldValue,               // the value/snapshot read and stored before anything is sent
    pub proof: Proof,
    /// Values accepted before the write, as HDS's own first check accepts them. Empty: refuse when the read-back
    /// already shows success (HDS's E-VTC path has no such check; the refusal proves the read-back can change).
    pub old_allowed: &'static [u8],
    pub wait_s: f64,   // HDS's fixed wait before a single read-back (0 when HDS polls at once)
    pub poll_ms: u64,  // pacing between reads (0: a single read after wait_s); hondascan's floor, not an HDS interval
    pub timeout_s: f64, // HDS's poll window when poll_ms is non-zero; hondascan's safety bound where HDS has none
    /// Seconds to wait after entering `session` and before `start` (HDS STENDLEARN's DP.Wait(0xc350) = 50 ms).
    pub pre_wait_s: f64,
    pub conditions: &'static [&'static str], // names in actuator::CONDITIONS, all must hold (empty: HDS checks none)
    pub session: Option<u8>,           // session HDS enters before the routine; None: HDS does not change session
    /// Send `10 01` after the run. False where HDS only ends its comms and lets the ECU's S3 timer drop the session (pad mode: a
    /// mode tied to the extended session must not be cancelled by us).
    pub end_session: bool,
    /// Send `stop` after a successful proof too (HDS STENDLEARN sends 31 02 48 F7 on completion; E-VTC does not).
    pub stop_on_success: bool,
    pub check_dtcs: bool,              // whether HDS checks stored DTCs before this function
    pub vin_system: Option<&'static str>, // read F190 from this system instead (meter does not answer F190)
    pub source: &'static str,          // where HDS defines it
    pub read_back: &'static str,       // what the read-back is, for the person
}

/// The source note both pad-mode writes share; `$entry` is the Enter_Start/Leave_Start function and `$id` its routine.
macro_rules! pad_source {
    ($entry:expr, $id:expr) => {
        concat!(
            "CANABS_BRAKEPAD.TestMode (ABS.umf, entry 0x1f574; decompiled/ABS.pseudo.txt 10436-10450) -> SelectMode sub_1f5c0 (10453-10498: offered only when HUTILS.IsAnyPpidEnabled(0x4009); PPID 0x4009 is CANABS DID 0x4009, the integrated-EPB data block: ACLB, ACRB, ESS, BATV_L, BATV_R, CPS1, CPS2 in pids rows 5299-5311, can_signal_parts) -> ",
            $entry,
            " -> StartMsg sub_1f730 (10497-10552: CM.DiagSessionControl(3), then HONDA ABS,VB must exceed 0x2710 = 10 V) -> ModeChange sub_1f99a (10554-10600: CM.RoutineControl2WithStatus(1, ", $id, ", 0, &buf, 6), then (3, ...) until buffer byte 2 is not 0x7F; the start refused or status 0x80 is HDS's failure screen). HDS reads no old value; hondascan reads DID 0x4009 first as its stand-in for the PPID 0x4009 gate and stores it (UNCONFIRMED that a car's PPID configuration and a live read of that DID agree; a car whose ABS refuses it is refused here and the error says why). HDS ends its comms without a session change, so end_session is false. HDS fails only on 0x80, hondascan requires 0 as the meter writes do (stricter; the success value is unconfirmed on a car)"
        )
    };
}

/// What the two pad-mode writes (`epb_pad_enter`, `epb_pad_leave`) have in common; each sets its own key, name, routine and texts.
const PAD_MODE: Write = Write {
    key: "",
    system: "CANABS",
    name: "",
    prep: None,
    start: &[],
    stop: None,
    monitor: None,
    write: None,
    start_nrc: &[],
    old: OldValue { did: 0x4009, offset: 15, len: 1, label: "ABS,ACLB (left parking-brake apply counter)", snapshot: false },
    proof: Proof::Status(RoutineStatus { pending: 0x7F, success: 0, failure: None, tail: &[], error_bits: None }),
    old_allowed: &[],
    wait_s: 0.0,
    poll_ms: 500,
    timeout_s: 60.0,
    pre_wait_s: 0.0,
    conditions: &["battery_10"],
    session: Some(3),
    end_session: false,
    stop_on_success: false,
    check_dtcs: false,
    vin_system: Some("CANFI"),
    source: "",
    read_back: "",
};

/// Shared fields for the separate-EPB pad exchange mode (`epb_sep_pad_enter`, `epb_sep_pad_leave`).
const SEP_EPB_PAD: Write = Write {
    key: "",
    system: "CANEPB",
    name: "",
    prep: None,
    start: &[],
    stop: None,
    monitor: None,
    write: None,
    start_nrc: &[],
    old: OldValue { did: 0x4101, offset: 23, len: 1, label: "EPB,SPBL (parking-brake state)", snapshot: false },
    proof: Proof::Status(RoutineStatus { pending: 0x7F, success: 0, failure: None, tail: &[], error_bits: None }),
    old_allowed: &[],
    wait_s: 0.0,
    poll_ms: 500,
    timeout_s: 60.0,
    pre_wait_s: 0.0,
    conditions: &["epb_wheels_stopped", "epb_battery_10"],
    session: Some(3),
    end_session: false,
    stop_on_success: false,
    check_dtcs: false,
    vin_system: Some("CANFI"),
    source: "",
    read_back: "",
};

/// Source citation for both separate-EPB pad writes; `$detail` adds the branch's exact branch text.
macro_rules! sep_epb_source {
    ($detail:expr) => {
        concat!(
            "EPBBPM_596_12.Start (EPB_app.pseudo.txt 405-422, entry 0x1a36) -> sub_213e start message/question (661-676) -> sub_1ab6 CM.DiagSessionControl(3) (424-427) -> sub_1aca wheel-speed check CM.FastReader over EPB,C_FL_VW/C_FR_VW/C_RL_VW/C_RR_VW all 0 and EPB,BATV > 0x2710 mV (429-527) -> sub_1d27 (529-659): loops reading EPB,SPBL and waits for 0x55 (85) or 0x96 (150); ",
            $detail,
            ". HDS sends no RoutineControl stop and no 10 01: it ends its comms and lets the extended session time out, so end_session is false. Status layout: test.dll FUN_1001393d case 0x134 strips 71 03 before CM sees the reply, so buffer byte 2 is wire byte 4 and buffer byte 5 is wire byte 7 (the same strip verified by tools/meterstatus.py). The VIN gate reads CANFI's F190 because CANEPB has no F190 packet; no car in hand uses the separate unit and the success values are unconfirmed"
        )
    };
}

/// Shared citation template for the CVT_ISL initial-learn procedures (`ATM.umf` entry `0x137d`, `EAT_SOL_TST.pseudo.txt`).
macro_rules! cvt_isl_source {
    ($stage:expr) => {
        concat!(
            "CVT_ISL.InitialLearn (ATM.umf entry 0x137d, EAT_SOL_TST 4479-4485) -> sub_af69(0) (4382-4465) -> sub_abf4 (4270-4380): CM.DisplayAllDtcs == 0 (4274), sub_ab41 CVT,ATPP == 1 (4235-4268), sub_aa62 CVT,NEW == 0 (4198-4233), CM.DiagSessionControl(3) (4282), ",
            $stage,
            "; no stop anywhere in the procedure; polls CVT,SLPLMOD up to 0x7a1200 = 8 s (4336-4375; the loop itself has no wait, hondascan paces it at 100 ms), success 2/18, error 3/19 then sub_b3b7 reads CVT,SLPLERR (4487-4528); menu: ATFT.CANCVTMenu (ATM.umf entry 0x137d, 323-331) adds CVT_ISL.TestMode when find_data('PARAM_REC','CVT,SLOPE0') resolves; SLOPE0 is CANCVT DID 0x2340 byte 23 bit 0x10"
        )
    };
}

/// Shared fields for the CVT inclination-sensor initial-learn writes (`cvt_isl_learn`, `cvt_isl_learn_two_1`, `cvt_isl_learn_two_2`).
const CVT_ISL: Write = Write {
    key: "",
    system: "CANCVT",
    name: "",
    prep: None,
    start: &[],
    stop: None,
    monitor: None,
    write: None,
    start_nrc: &[],
    old: OldValue { did: 0x2340, offset: 29, len: 1, label: "CVT,SLPLMOD", snapshot: false },
    proof: Proof::Did(ReadBack { did: 0x2340, offset: 29, mask: 0xFF, success: &[2, 18], error: &[3, 19], error_offset: Some(30) }),
    old_allowed: &[0, 1, 2, 3],
    wait_s: 0.0,
    poll_ms: 100,
    timeout_s: 8.0,
    pre_wait_s: 0.0,
    conditions: &["cvt_park", "cvt_engine_off"],
    session: Some(3),
    end_session: true,
    stop_on_success: false,
    check_dtcs: true,
    vin_system: None,
    source: "",
    read_back: "CVT,SLPLMOD = 2 or 18 (success), 3 or 19 (error) at DID 0x2340 byte 29; error code CVT,SLPLERR at byte 30 (can_signal_parts.csv rows 3639-3640)",
};

/// Shared fields for the meter US smart-maintenance resets (`meter_maint_a`, `meter_maint_1`..`meter_maint_7`).
const METER_MAINT: Write = Write {
    key: "",
    system: "CAN_METER",
    name: "",
    prep: None,
    start: &[],
    stop: None,
    monitor: None,
    write: None,
    start_nrc: &[],
    old: OldValue { did: 0x7068, offset: 10, len: 2, label: "", snapshot: false },
    proof: Proof::Status(RoutineStatus { pending: 0x7F, success: 0, failure: None, tail: &[], error_bits: None }),
    old_allowed: &[],
    wait_s: 0.0,
    poll_ms: 100,
    timeout_s: 10.0,
    pre_wait_s: 0.0,
    conditions: &[],
    session: None,
    end_session: true,
    stop_on_success: false,
    check_dtcs: false,
    vin_system: Some("CANFI"),
    source: "",
    read_back: "",
};

/// Construct one US smart-maintenance item reset (`meter_maint_1`..`meter_maint_7`, `Meterapp.umf` `sub_7231`, 2215-2249).
macro_rules! meter_item {
    ($n:literal, $rid_lo:literal, $rid_hex:literal, $wire_lo:literal, $off:literal, $bytes:literal, $lines:literal, $short:literal, $help:literal, $note:literal, $rec_note:literal) => {
        Write {
            key: concat!("meter_maint_", $n),
            name: concat!("US smart maintenance reset (item ", $n, ": ", $short, ")"),
        prep: None,
            start: &[ROUTINE_CONTROL, 0x01, 0x70, $rid_lo],
            monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x70, $rid_lo]),
            old: OldValue {
                did: 0x7068,
                offset: $off,
                len: 2,
                label: concat!("METER,OUT_USS_IT", $n, "RDI (item ", $n, " remaining distance)"),
                snapshot: false,
            },
            conditions: &[concat!("meter_item", $n, "_enabled")],
            source: concat!(
                "USM_Item (Meterapp.umf sub_7231, 2207-2315) binds item ", $n, " to routine ", $rid_hex,
                " with old value METER,OUT_USS_IT", $n, "RDI (item ", $n, "'s record, lines ", $lines,
                ") and offers it only when its enable bit reads 1: the CM.FastReader loop over OUT_USS_IT1EN..IT7EN (2264-2286) sets each record's enable = value == 1, so the write's condition meter_item", $n,
                "_enabled is that gate. The reset is item A's procedure (see meter_maint_a): METERADJUST.Reset (0x6667, 1867-1887) -> sub_65f9 (0x65f9, 1840-1866), CM.RoutineControl(1, g_370, -1) then CM.RoutineControlWithStatus(3, g_370, -1, &l_2, 6) until the status is not 0x7F; 0 is complete and anything else fails; no stop, no session change, no DTC/engine/park check. ",
                $note, "Item text: HDS help screen 4R_MET_USM_ITEM_", $n, ", '", $help, "'"
            ),
            read_back: concat!(
                "routine ", $rid_hex, " status: 0x7F while running, 0 when HDS calls it complete (wire 71 03 70 ",
                $wire_lo, " <status>); old value METER,OUT_USS_IT", $n, "RDI in DID 0x7068 bytes ", $bytes,
                " (", $rec_note, ")"
            ),
            ..METER_MAINT
        }
    };
}

pub const WRITES: [Write; 22] = [
    Write {
        key: "evtc_learn",
        system: "CANFI",
        name: "E-VTC learning",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x02, 0x18, 0x02],
        stop: Some(&[ROUTINE_CONTROL, 0x02, 0x02, 0x18, 0x02]),
        monitor: None,
        write: None,
        start_nrc: &[],
        old: OldValue { did: 0x266C, offset: 37, len: 1, label: "PGM-FI,EVTCZPEND", snapshot: false },
        proof: Proof::Did(ReadBack { did: 0x266C, offset: 37, mask: 0x80, success: &[0x80], error: &[], error_offset: None }),
        old_allowed: &[],
        wait_s: 10.0,
        poll_ms: 0,
        timeout_s: 10.0,
        pre_wait_s: 0.0,
        conditions: &["engine_off", "park"],
        session: Some(3),
        end_session: true,
        stop_on_success: false,
        check_dtcs: true,
        vin_system: None,
        source: "EVTCLEARN.LearnSub (PGMFI_INSP 20307-20350): CM.IgnMonitor ignition-off/on prompts (20295-20296), CM.DiagSessionControl(3), CM.RoutineControl2WithStatus(1, 0x218, 1, &{2}, 1), DP.Wait(0x989680) = 10 s, then PGM-FI,EVTCZPEND == 1; the stop is only in LearnSub's l8_0 path; evtclearn_8_13.$CODE (20265-20296): CM.ChkDtc (0xa1e5) and PGM_FI_UTILS.ShiftCheck (0x589d): EngNotRun (0x56ec, PGM-FI,NE == 0) + ATNP == 1; menu: pgmfi.umf sub_13e1 (entry 0x13e1, seed-key decompile) adds E-VTC only when IsVehicleCan() and both PARAM_REC lookups PGM-FI,EVTCZPEND and PGM-FI,HEVOPSTAT resolve (database lookups after CM.EndComms); both are defined for CANFI system 35, the car's system",
        read_back: "PGM-FI,EVTCZPEND = 1, DID 0x266C byte 37 bit 0x80 (can_signal_parts.csv row 6331)",
    },
    Write {
        key: "cvt_isl_learn",
        name: "CVT inclination-sensor initial learn (stage one)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x11, 0x48],
        source: cvt_isl_source!("CM.RoutineControl(1, 0x1148, -1) for count 1 (4308-4310; no control bytes, CM 523-543); sub_b50c/cvt_isl_74_20.$CODE (4030-4121, 4530-4622) accepts SLPLMOD 0/1/2/3 at count 0; HDS then prompts ignition off/on and advances to count 2 (4411-4413, not automated)"),
        ..CVT_ISL
    },
    Write {
        key: "cvt_isl_learn_two_1",
        name: "CVT inclination-sensor initial learn (stage two, part 1/2)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x11, 0x49],
        source: cvt_isl_source!("CM.RoutineControl(1, 0x1149, -1) for count 17, first of two stages (4306, 4394; no control bytes, CM 523-543); sub_b50c/cvt_isl_74_20.$CODE (4030-4121, 4530-4622) accepts SLPLMOD 0/1/2/3 at count 0; after success HDS prompts ignition off/on (4411-4413, not automated) which commits SLPLMOD = 16 at count 18 before part 2/2 (count 34)"),
        ..CVT_ISL
    },
    Write {
        key: "cvt_isl_learn_two_2",
        name: "CVT inclination-sensor initial learn (stage two, part 2/2)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x11, 0x49],
        old_allowed: &[16],
        source: cvt_isl_source!("CM.RoutineControl(1, 0x1149, -1) for count 34, second of two stages after ignition off/on (4306, 4454; no control bytes, CM 523-543); sub_b50c/cvt_isl_74_20.$CODE (4030-4121, 4530-4622) requires SLPLMOD == 16 at count 18; after success HDS prompts ignition off/on (4411-4413, not automated) which commits SLPLMOD = 0 at count 35"),
        ..CVT_ISL
    },
    Write {
        key: "meter_maint_a",
        name: "US smart maintenance reset (item A)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x70, 0x21],
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x70, 0x21]),
        old: OldValue { did: 0x7068, offset: 10, len: 2, label: "METER,OUT_USS_ITARDI (item A remaining distance)", snapshot: false },
        source: "METERADJUST.TestMode (Meterapp.umf 0x7ad1, lines 2419-2440) -> sub_796d (2382-2417) -> METERADJUST.MaintMinder (0x77b0, 2341-2358) -> sub_7231 (2207-2315; item A routine 0x7021 at line 2212) -> METERADJUST.Reset (0x6667, 1867-1887) -> sub_65f9 (0x65f9, 1840-1866): CM.RoutineControl(1, g_370, -1) then CM.RoutineControlWithStatus(3, g_370, -1, &l_2, 6) until the status is not 0x7F; 0 is complete and anything else fails. No RoutineControl stop, no session change and no DTC/engine/park check in this procedure. Status layout: test.dll FUN_1001393d case 0x134 drops the CAN header and 2 payload bytes, so CM sees 70 21 <status> and sub_65f9 checks byte 2; on the wire the positive reply is 71 03 70 21 <status>. Executed by tools/meterstatus.py. Menu gate: METERADJUST.TestMode needs METER,FNC_USSM == 1 or FNC_EUSM == 1 (2419-2425); 22 7010 byte 11 = 0x80 gives FNC_USSM = 1, FNC_EUSM = 0. CST_USS_RDCALC (0x70A9 byte 11 bit 0x80) is unsupported (7F 22 31), so sub_796d binds MaintMinder, not MaintMinder_Days. Item A is always offered; items 1-7 are offered only when their enable bit in 0x7068 byte 7 is set (byte 7 = 0xF8 enables 1-5 and leaves 6-7 clear).",
        read_back: "routine 0x7021 status: 0x7F while running, 0 when HDS calls it complete (wire 71 03 70 21 <status>); old value METER,OUT_USS_ITARDI in DID 0x7068 bytes 10-11 (item A remaining distance; the car read 0x003C = 60 in all eight recordings)",
        ..METER_MAINT
    },
    meter_item!(1, 0x22, "0x7022", "22", 12, "12-13", "2215-2219", "tire rotation", "Rotate tires, and check tire inflation and condition.", "The car's DID 0x7068 byte 7 = 0xF8 enables items 1-5. ", "the car read 0x0C1E = 3102 in the recording"),
    meter_item!(2, 0x23, "0x7023", "23", 14, "14-15", "2220-2224", "air cleaner, pollen filter, drive belt", "Replace air cleaner element. Replace the dust and pollen filter. Inspect drive belt.", "The car's 0x7068 byte 7 = 0xF8 enables items 1-5. ", "the car read 0x17F9 = 6137 in the recording"),
    meter_item!(3, 0x24, "0x7024", "24", 16, "16-17", "2225-2229", "transmission fluid", "Replace transmission fluid.", "The car's 0x7068 byte 7 = 0xF8 enables items 1-5. Display note: while OUT_USS_IT3JDGMETH (byte 9 bit 0x02) = 0 and FNC_MISSION != 0, sub_7231 displays the item's distance as '----' (2289-2299) — display only, the reset is the same procedure; the car's byte 9 = 0x00 and its mission is the CVT, so HDS shows the dash. ", "the car read 0x0000 — item 3 is not judged by distance while IT3JDGMETH = 0"),
    meter_item!(4, 0x25, "0x7025", "25", 18, "18-19", "2230-2234", "spark plugs, valve clearance, timing belt", "Replace spark plugs. Inspect the valve clearance (cold). Replace timing belt and inspect water pump.", "The car's 0x7068 byte 7 = 0xF8 enables items 1-5. ", "the car read 0x73F9 = 29689 in the recording"),
    meter_item!(5, 0x26, "0x7026", "26", 20, "20-21", "2235-2239", "engine coolant", "Replace engine coolant.", "The car's 0x7068 byte 7 = 0xF8 enables items 1-5. ", "the car read 0x7FFF = 32767 in the recording"),
    meter_item!(6, 0x27, "0x7027", "27", 22, "22-23", "2240-2244", "rear differential fluid", "Replace rear differential fluid", "The car's 0x7068 byte 7 = 0xF8 leaves OUT_USS_IT6EN (bit 0x04) clear so this car does not offer item 6; can_signal_parts.csv rows 9715, 9718-9719. ", "can_signal_parts.csv rows 9718-9719; the car read 0x0000 with IT6EN = 0"),
    meter_item!(7, 0x28, "0x7028", "28", 24, "24-25", "2245-2249", "brake fluid", "Replace brake fluid", "The car's 0x7068 byte 7 = 0xF8 leaves OUT_USS_IT7EN (bit 0x02) clear so this car does not offer item 7; can_signal_parts.csv rows 9720, 9723-9724. ", "can_signal_parts.csv rows 9723-9724; the car read 0x0000 with IT7EN = 0"),

    Write {
        key: "epb_pad_enter",
        name: "Brake pad maintenance mode: enter (integrated electric parking brake)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x40, 0xCF],
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x40, 0xCF]),
        source: pad_source!("Enter_Start sub_1fbc7 (10615-10622: g_bEnter = 1, routine 0x40CF)", "0xCF"),
        read_back: "routine 0x40CF status: 0x7F while running, 0 when complete (wire 71 03 40 CF <status>); the caliper motors retract so the pads can be changed; DID 0x4009 byte 15 stored before the start",
        ..PAD_MODE
    },
    Write {
        key: "epb_pad_leave",
        name: "Brake pad maintenance mode: leave (integrated electric parking brake)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x40, 0xD0],
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x40, 0xD0]),
        source: pad_source!("Leave_Start sub_1fbf1 (10624-10631: g_bEnter = 0, routine 0x40D0)", "0xD0"),
        read_back: "routine 0x40D0 status: 0x7F while running, 0 when complete (wire 71 03 40 D0 <status>); the calipers return to normal operation; DID 0x4009 byte 15 stored before the start",
        ..PAD_MODE
    },
    Write {
        key: "eps_stendlearn",
        system: "CANEPS",
        name: "Steering end position learning",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x48, 0xF7, 0xFF, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11],
        stop: Some(&[ROUTINE_CONTROL, 0x02, 0x48, 0xF7]),
        monitor: None,
        write: None,
        start_nrc: &[],
        old: OldValue { did: 0x480A, offset: 0, len: 0, label: "CANEPS DID 0x480A snapshot (ZNE, ZEL_LEARNING_L/R, ZWL_STATUS)", snapshot: true },
        proof: Proof::Fields(FieldsProof {
            did: 0x480A,
            fields: &[
                ProofField { name: "ZEL_LEARNING_R", offset: 21, mask: 0x02, success: &[0x02], prompt: "Steer to the right full lock position and keep applying mild rotational force for 5 to 10 seconds. Then steer to the left." },
                ProofField { name: "ZEL_LEARNING_L", offset: 21, mask: 0x01, success: &[0x01], prompt: "Steer to the left full lock position and keep applying mild rotational force for 5 to 10 seconds. Then steer to the center." },
                ProofField { name: "ZWL_STATUS", offset: 21, mask: 0x40, success: &[0x40], prompt: "Steer to the centre position and hold in the centre position." },
            ],
        }),
        old_allowed: &[],
        wait_s: 0.0,
        poll_ms: 200,
        timeout_s: 30.0,
        pre_wait_s: 0.05,
        conditions: &["eps_engine_running"],
        session: Some(3),
        end_session: true,
        stop_on_success: true,
        check_dtcs: true,
        vin_system: Some("CANFI"),
        source: "STENDLEARN.Main (EPS_APP.pseudo.txt 1627-1665, entry 0x58e3) -> sub_580e notice/question (1614-1626), sub_53ce DTC check + CANEPS,ZNE >= 0x7a120 milli-rpm = 500 rpm with DP.Wait(0x3d090) = 250 ms (1489-1531), sub_563d (1558-1613): DiagSessionControl(3), DP.Wait(0xc350) = 50 ms, CM.RoutineControl2WithStatus(1, 0x48f7, 7, {FF 11 11 11 11 11 11}, 8), then sub_5588 sequentially on ZEL_LEARNING_R (4R_STENDLEARN_05_01), ZEL_LEARNING_L (06_01), ZWL_STATUS (07_01), each 30 s timer 0x1c9c380 with DP.Wait(0x30d40) = 200 ms (1532-1557), then CM.RoutineControl2WithStatus(2, 0x48f7, 0, ..., 8) sends the stop with no options; menu gate HUTILS.IsAnyPpidEnabled(0x480A, 1); PSSTART_09_01 (1850-1871) exposes STENDLEARN.Main, EPSSTANGCLR.Main and MA_EPS_CONTROL.Main, sub_6ff9 (2012+) is the Adjustment menu, sub_73b2 (2087+) recognises CANEPS. Signals: did 0x480A 56 bytes, ZNE byte 10 converter 745 (40 rpm/count), byte 21 masks ZEL_LEARNING_L 0x01, ZEL_LEARNING_R 0x02, ZWL_STATUS 0x40 (can_signal_parts rows 5507-5517); 4R_STENDLEARN_03_01 text says 'The engine is NOT running.' while the code waits for ZNE >= 500 rpm, so hondascan enforces engine running at 500 rpm or more",
        read_back: "ZEL_LEARNING_R, ZEL_LEARNING_L and ZWL_STATUS all read 1 sequentially in DID 0x480A byte 21 (masks 0x02, 0x01, 0x40) with HDS's steering instructions, 200 ms pacing and 30 s window per field; old DID 0x480A snapshot stored before the start; HDS's stop 31 02 48 F7 is sent on completion and on failure/cancel",
    },
    Write {
        key: "eps_stangclr",
        system: "CANEPS",
        name: "EPS steering angle sensor value clear",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x48, 0xFB],
        stop: None,
        monitor: None,
        write: Some(&[WRITE_DID, 0x48, 0xFA, 0x01, 0x00, 0x00]),
        start_nrc: &[0x22],
        old: OldValue { did: 0x480A, offset: 0, len: 0, label: "CANEPS DID 0x480A snapshot (ZNE, ZEL_LEARNING_L/R, ZWL_STATUS)", snapshot: true },
        proof: Proof::WriteAck,
        old_allowed: &[],
        wait_s: 0.0,
        poll_ms: 0,
        timeout_s: 0.0,
        pre_wait_s: 0.0,
        conditions: &["eps_engine_off"],
        session: None,
        end_session: false,
        stop_on_success: false,
        check_dtcs: true,
        vin_system: Some("CANFI"),
        source: "EPSSTANGCLR.Main (EPS_APP.pseudo.txt 2649-2675, entry 0x8959) -> sub_87d4 preparation (2611-2648: notice 4R_SASCLR_001_01..06 and question, then CM.RoutineControl2WithStatus(1, 0x48fb, -1, ...); accepts return 0 or 212, and sub_1aec maps 212 to NRC 0x22 conditionsNotCorrect), then sub_8654 (2562-2610): CM.WriteDataRecord(0x48fa, 3, {01 00 00}, 10) -> COMMS.VDownload method 0x12e -> 2E 48 FA 01 00 00 (CM.WriteDataRecord 1036-1077; positive reply 6E 48 FA); VDownload failure 219 maps via sub_1aec to NRC 0x72 generalProgrammingFailure and HDS shows 'Clear has failed.'; no session change, no RoutineControl stop, no read-back field, and the ignition off/on prompt after success is not automated. HDS's stated conditions are '1. Stop the engine.' and '2. Ensure no DTCs are stored in the EPS control unit.'; hondascan enforces them with CANEPS,ZNE = 0 rpm (DID 0x480A byte 10 converter 745) and a DTC check, stores the full DID 0x480A snapshot and requires the positive 6E 48 FA acknowledgement; menu: EPS.PSSTART_09_01 (1850-1871) lists EPSSTANGCLR.Main; MA_EPS_CONTROL.Main is a separate control function and is not whitelisted as a stored-value write",
        read_back: "positive WriteDataByIdentifier acknowledgement 6E 48 FA for 2E 48 FA 01 00 00 after prep 31 01 48 FB is accepted as positive or NRC 0x22 (HDS status 212); no readable learned-value field or read-back exists; old DID 0x480A snapshot stored before the start; ignition off/on after success is not automated",
    },
    Write {
        key: "epb_sep_pad_enter",
        name: "Separate EPB pad exchange mode: enter (parking brake unit)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x41, 0x52],
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x41, 0x52]),
        conditions: &["epb_wheels_stopped", "epb_battery_10", "epb_spbl_55"],
        source: sep_epb_source!("when 0x55 it shows the enter confirmation and sends CM.RoutineControl2WithStatus(1, 0x4152, -1, &buf, 10), then polls (3, 0x4152, -1) every 0x7a120 = 500 ms until buffer byte 2 is not 0x7F; it requires buffer byte 2 == 0 and buffer byte 5 == 14 (wire byte 7 = 0x0E), then loops back to the SPBL read"),
        read_back: "routine 0x4152 status: 0x7F while pending, 0 when complete, plus wire byte 7 = 0x0E (HDS buffer byte 5 == 14), polled every 500 ms for up to hondascan's 60 s bound; old value EPB,SPBL in DID 0x4101 byte 23 (0x55 before enter, the fake changes it to 0x96 after success)",
        proof: Proof::Status(RoutineStatus { pending: 0x7F, success: 0, failure: None, tail: &[(7, 0x0E)], error_bits: None }),
        ..SEP_EPB_PAD
    },
    Write {
        key: "epb_sep_pad_leave",
        name: "Separate EPB pad exchange mode: leave (parking brake unit)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x41, 0x53],
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x41, 0x53]),
        conditions: &["epb_wheels_stopped", "epb_battery_10", "epb_spbl_96"],
        source: sep_epb_source!("when 0x96 it shows the leave question/confirmation and sends CM.RoutineControl2WithStatus(1, 0x4153, -1, &buf, 10), then polls (3, 0x4153, -1) every 0x7a120 = 500 ms until buffer byte 2 is not 0x7F; it requires buffer byte 2 == 0 (buffer byte 5 is not checked on this branch), then loops back to the SPBL read"),
        read_back: "routine 0x4153 status: 0x7F while pending, 0 when complete (wire 71 03 41 53 <status>), polled every 500 ms for up to hondascan's 60 s bound; old value EPB,SPBL in DID 0x4101 byte 23 (0x96 before leave, the fake changes it to 0x55 after success)",
        ..SEP_EPB_PAD
    },
    Write {
        key: "epb_sep_sensor_calibrate",
        name: "Separate EPB sensor calibration (parking brake unit)",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x41, 0x50],
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x41, 0x50]),
        old: OldValue { did: 0x4101, offset: 0, len: 0, label: "CANEPB DID 0x4101 snapshot (SPBL, BATV, counters, switch)", snapshot: true },
        proof: Proof::Status(RoutineStatus { pending: 0x7F, success: 0, failure: None, tail: &[], error_bits: None }),
        conditions: &["epb_wheels_stopped"],
        poll_ms: 100,
        source: "EPBSCA_596_11.Start (EPB_app.pseudo.txt 857-874, entry 0x2bcd; EPB.CANMenu 944-973 lists it for the CAN EPB unit) -> sub_27de start message/question (722-733) -> sub_2b02 CM.DiagSessionControl(3) (838-841) -> sub_2981 (843-906: CM.FastReader over EPB,C_FL_VW/C_FR_VW/C_RL_VW/C_RR_VW, all four must read 0, DID 0x4104 bytes 8-11) -> sub_28a2 (741-776): CM.RoutineControl2WithStatus(1, 0x4150, -1, &buf, 10) = 31 01 41 50 with no options, then CM.RoutineControl2WithStatus(3, 0x4150, -1, &buf, 10) = 31 03 41 50 every DP.Wait(0x186a0) = 100 ms until buffer byte 2 (wire byte 4 after the 71 03 strip) is not 0x7F; status must be 0; on success COMMS.ClearCMData(system, 0xc00137, 0xffffff); failure shows sub_26f5 error screens; no stop request. sub_2b16 prompts an ignition off/on cycle (not automated) and EPBSCA_596_11.Start calls CM.EndComms with no 10 01, so end_session is false. HDS reads no old value; hondascan stores the full DID 0x4101 snapshot and refuses when the unit does not answer it. The VIN gate reads CANFI's F190 because CANEPB has no F190 packet; no vehicle capture exists and no car in hand uses the separate unit",
        read_back: "routine 0x4150 status: 0x7F while pending, 0 when complete (wire 71 03 41 50 <status>), polled every 100 ms for up to hondascan's 60 s bound; old value is the full DID 0x4101 snapshot stored before the start; no stop request, no 10 01 and no automated ignition-cycle prompt",
        session: Some(3),
        ..SEP_EPB_PAD
    },
    Write {
        key: "edps_g_sensor_learn",
        system: "E-DPS",
        name: "E-DPS longitudinal G sensor neutral learning",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x6F, 0x08],
        stop: None,
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x6F, 0x08]),
        write: None,
        start_nrc: &[],
        old: OldValue { did: 0x6110, offset: 9, len: 1, label: "E-DPS,AHSE2SPT (byte 9 flags: bit 0 longitudinal G sensor learning, bit 1 air purge, bit 2 AWD operation check)", snapshot: false },
        proof: Proof::Status(RoutineStatus { pending: 0x7F, success: 0, failure: Some(0x80), tail: &[], error_bits: None }),
        old_allowed: &[],
        wait_s: 0.0,
        poll_ms: 100,
        timeout_s: 60.0,
        pre_wait_s: 0.0,
        conditions: &["edps_wheels_stopped"],
        session: Some(3),
        end_session: true,
        stop_on_success: false,
        check_dtcs: true,
        vin_system: Some("CANFI"),
        source: "G_SENSOR_LRN.TestMode (EDPS_APP.pseudo.txt 1220-1237, entry 0x3e46) -> sub_3dd1 StartMsg InitCondList (1203-1213) -> sub_3d91 ExecuteFn (1190-1200) -> sub_3d73 CM.DiagSessionControl(3) (1184-1188) -> g_sensor_lrn.$CODE (1173-1183: EDPS_COMMON.DtcCheck + StopVehicle, 1621-1631 and 1666-1727: CM.ChkDtc and E-DPS,AHSVW1/AHSVW2/AHSVW3/AHSVW4 all 0) -> EDPS_COMMON.NeutralLearn (1326-1358): CM.RoutineControl(1, 0x6f08, -1) = 31 01 6F 08, then CM.RoutineControl2WithStatus(3, 0x6f08, -1, &l_5, 10) = 31 03 6F 08 every DP.Wait(0x186a0) = 100 ms until status buffer byte 2 (wire byte 4) is 0 (success; l8_4=1) or 0x80 (failure); other non-zero statuses keep polling; no stop; IgnOffOn prompt (not automated); CM.EndComms. Menu: EDPS.AdjustMenu (2227-2253) always lists G_SENSOR_LRN.TestMode; can_address_map 0x25 E-DPS comms_ok & did:6110=ok. Signals: DID 0x6110 byte 9 AHSE2FIRST masks 0x07 and AHSE2SPT_bit0/1/2 converter 549 0=Incomplete/1=Complete (can_signal_parts rows 9638-9641); DID 0x6112 bytes 22-29 AHSVW1-4 converter 565; E-DPS has no F190 packet, so the VIN gate reads CANFI's F190 like the meter and EPS",
        read_back: "routine 0x6F08 status: 0x7F while pending, 0 complete, 0x80 failure (wire 71 03 6F 08 <status>), polled every 100 ms for up to hondascan's 60 s bound; old value E-DPS DID 0x6110 byte 9 AHSE2SPT flags (bit 0 longitudinal G sensor learning: 0 Incomplete, 1 Complete; bit 1 air purge; bit 2 AWD operation check); no stop request and no automated ignition-cycle prompt",
    },
    Write {
        key: "edps_air_bleed",
        system: "E-DPS",
        name: "E-DPS rear differential air purge",
        prep: None,
        start: &[ROUTINE_CONTROL, 0x01, 0x61, 0x73, 0x02],
        stop: None,
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x61, 0x73]),
        write: None,
        start_nrc: &[],
        old: OldValue { did: 0x6110, offset: 9, len: 1, label: "E-DPS,AHSE2SPT (byte 9 flags: bit 1 air purge for rear differential, bit 0 longitudinal G sensor learning, bit 2 AWD operation check)", snapshot: false },
        proof: Proof::Status(RoutineStatus { pending: 0x7F, success: 0, failure: Some(0x80), tail: &[], error_bits: None }),
        old_allowed: &[],
        wait_s: 0.0,
        poll_ms: 100,
        timeout_s: 60.0,
        pre_wait_s: 0.0,
        conditions: &["edps_wheels_stopped", "edps_engine_running"],
        session: Some(3),
        end_session: true,
        stop_on_success: false,
        check_dtcs: true,
        vin_system: Some("CANFI"),
        source: "AIR_BLEED.TestMode (EDPS_APP.pseudo.txt 249-261, entry 0xd12) -> sub_c6f StartMsg InitCondList (227-241) -> sub_c35 ExecuteFn (214-225) -> sub_c17 CM.DiagSessionControl(3) (208-212) -> sub_bc7 (194-206: EDPS_COMMON.DtcCheck + StopVehicle + RunEngine, 1621-1631, 1632-1664 and 1666-1727: CM.ChkDtc, E-DPS,AHSVW1..4 = 0, E-DPS,AHSNEN > 0x7a120 milli-rpm = 500 rpm) -> sub_b2d (164-192): CM.RoutineControl2WithStatus(1, 0x6173, 2, &l_1, 10) = 31 01 61 73 02, then CM.RoutineControl2WithStatus(3, 0x6173, -1, &l_1, 10) = 31 03 61 73 every DP.Wait(0x186a0) = 100 ms until status 0 (success) or 0x80 (failure); other non-zero statuses keep polling; no stop; IgnOffOn prompt (not automated); CM.EndComms. Menu: EDPS.AdjustMenu (2243-2247) always lists AIR_BLEED.TestMode; can_address_map 0x25 E-DPS comms_ok & did:6110=ok. Signals: DID 0x6110 byte 9 AHSE2SPT_bit1 converter 549 0=Incomplete/1=Complete (can_signal_parts rows 9638-9641); DID 0x6112 bytes 22-29 AHSVW1-4 converter 565 and bytes 8-9 AHSNEN converter 555; E-DPS has no F190 packet, so the VIN gate reads CANFI's F190 like the meter and EPS",
        read_back: "routine 0x6173 status: 0x7F while pending, 0 complete, 0x80 failure (wire 71 03 61 73 <status>), polled every 100 ms for up to hondascan's 60 s bound; old value E-DPS DID 0x6110 byte 9 AHSE2SPT flags (bit 1 air purge: 0 Incomplete, 1 Complete; bit 0 G sensor learning; bit 2 AWD operation check); start includes HDS's option byte 0x02; no stop request and no automated ignition-cycle prompt",
    },
    Write {
        key: "abs_sensor_calibrate",
        system: "CANABS",
        name: "ABS/VSA all sensor calibration",
        prep: Some(PrepStage {
            start: &[ROUTINE_CONTROL, 0x01, 0x40, 0xC0, 0x00],
            monitor: &[ROUTINE_CONTROL, 0x03, 0x40, 0xC0],
            start_nrc: &[0x31],
            poll_ms: 100,
            timeout_s: 60.0,
        }),
        start: &[ROUTINE_CONTROL, 0x01, 0x40, 0xC1, 0x00],
        stop: None,
        monitor: Some(&[ROUTINE_CONTROL, 0x03, 0x40, 0xC1]),
        write: None,
        start_nrc: &[],
        old: OldValue { did: 0x4005, offset: 0, len: 0, label: "CANABS DID 0x4005 snapshot (stand-in for HDS's PPID 0x4005 gate)", snapshot: true },
        proof: Proof::Status(RoutineStatus { pending: 0x7F, success: 0, failure: None, tail: &[], error_bits: Some(ABS_SENSOR_ERROR_BITS) }),
        old_allowed: &[],
        wait_s: 0.0,
        poll_ms: 100,
        timeout_s: 60.0,
        pre_wait_s: 0.0,
        conditions: &["abs_wheels_stopped"],
        session: Some(3),
        end_session: true,
        stop_on_success: false,
        check_dtcs: false,
        vin_system: Some("CANFI"),
        source: "CANABS_ALLSENSOR.TestMode (ABS.umf entry 0x1eeb0; decompiled/ABS.pseudo.txt 10400-10434): menu gate HUTILS.IsAnyPpidEnabled(0x4005, 1); hondascan reads DID 0x4005 (56-byte packet) as the stand-in and stores its full snapshot (UNCONFIRMED that the PPID configuration and a live 0x4005 read agree; a car refusing it is refused here with the reason). Start messages via tblMnemonics/Messages_ENG: 'This function calibrates all the sensors of this system. For details, refer to service manual.', 'There are no DTCs(except for Sensor calibration DTCs)', 'Stop the vehicle', 'Do you wish to continue?'; progress 'Sensor Calibration is in progress. Please wait.'; success 'This operation has been successful.'; failure 'This operation has failed. Please try again'. sub_1edd8 CM.DiagSessionControl(3); sub_1ec89 waits while HONDA ABS,LFWSDAT (DID 0x4004 byte 8) > 0, hondascan requires LFWSDAT/RFWSDAT/LRWSDAT/RRWSDAT all 0 (DID 0x4004 bytes 8-11); sub_1ec6d -> sub_1eb57(0x40c0) clear; sub_1eb3b -> sub_1eb57(0x40c1) calibration. sub_1eb57 CM.RoutineControl2WithStatus(1, id, 1, &l_e, 10): &l_e is zeroed so the wire sends option byte 0 (confirmed by executing sub_1eb57 under umfexec): 31 01 40 C0 00 and 31 01 40 C1 00; monitor CM.RoutineControl2WithStatus(3, id, -1, ...) = 31 03 40 C0|C1 with no options, every DP.Wait(0x186a0) = 100 ms, status buffer byte 2 (wire byte 4 after the 71 03 strip) 0 = success, 0x7F = pending, other = failure. Clear start return 214 (COMMS sub_1aec: 214 -> NRC 0x31) is accepted and skips its monitor; clear start 212 -> NRC 0x22 and any other NRC fail, calibration accepts no NRC. On calibration failure with wire byte 5 != 0, sub_1e8b2 sends one more 31 03 40 C1 and reads wire byte 5 for error bits 1 YAW Sensor Error / 2 Longitudinal Sensor Error / 4 Lateral Sensor Error / 8 Master Pressure Sensor Error (Release the foot brake pedal) / 16 Steering Sensor Error / 32 Vehicle Speed Detection plus ABSVSA_AlSEN_03_01_07 retry text. HDS sends no stop; sub_1ea92 prompts ignition off/on (not automated) and CM.EndComms sends no 10 01 (hondascan restores session 01 as cleanup, end_session true). No car capture exists for CANABS 0x4005/0x40C0/0x40C1; the fake is the only ECU these have touched",
        read_back: "routine 31 03 40 C1 status: 0x7F while pending, 0 when complete (wire 71 03 40 C1 <status>), polled every 100 ms for up to hondascan's 60 s bound; clear 0x40C0 runs first unless its start returns NRC 0x31 (accepted, monitor skipped); on calibration failure error bits at wire byte 5 are decoded (HDS sub_1e8b2 queries once more) with the HDS retry message; old value is the full 56-byte DID 0x4005 snapshot stored before the start; no stop request and no automated ignition-cycle prompt",
    },
];

pub fn write(key: &str) -> Option<&'static Write> {
    WRITES.iter().find(|w| w.key == key)
}

impl Write {
    /// All proof fields when the proof is sequential multi-field DID proof.
    pub fn fields(&self) -> Option<&'static [ProofField]> {
        match self.proof {
            Proof::Fields(fp) => Some(fp.fields),
            _ => None,
        }
    }

    /// HDS's per-stage operator prompts, in order.
    pub fn prompts(&self) -> Vec<&'static str> {
        self.fields().map(|fs| fs.iter().map(|f| f.prompt).collect()).unwrap_or_default()
    }

    /// The frames that carry the write itself (the prep start when present, start, plus the optional
    /// WriteDataByIdentifier step).
    pub fn request_frames(&self) -> Vec<&'static [u8]> {
        let mut v = vec![];
        if let Some(p) = self.prep {
            v.push(p.start);
        }
        v.push(self.start);
        if let Some(w) = self.write {
            v.push(w);
        }
        v
    }

    /// The exact write frames for the audit trail, joined with "; " when there are more than one.
    pub fn request_text(&self) -> String {
        self.request_frames().into_iter().map(hex_spaced_upper).collect::<Vec<_>>().join("; ")
    }

    /// Whether this write's DID read-back is satisfied, or None when the proof is a routine status/write ack or the data
    /// is short. For a multi-field proof every field must read success.
    pub fn reads(&self, data: &[u8]) -> Option<bool> {
        match self.proof {
            Proof::Did(r) => r.reads(data),
            Proof::Status(_) | Proof::WriteAck => None,
            Proof::Fields(fp) => {
                let mut all = true;
                for f in fp.fields {
                    match f.reads(data) {
                        Some(true) => {}
                        Some(false) => all = false,
                        None => return None,
                    }
                }
                Some(all)
            }
        }
    }

    /// The read-back field after the mask, or None when the proof is not a single DID field or the data is short.
    pub fn value(&self, data: &[u8]) -> Option<u8> {
        match self.proof {
            Proof::Did(r) => r.value(data),
            Proof::Status(_) | Proof::Fields(_) | Proof::WriteAck => None,
        }
    }

    /// True when the DID read-back is one of HDS's error values.
    pub fn is_error(&self, data: &[u8]) -> bool {
        match self.proof {
            Proof::Did(r) => r.is_error(data),
            Proof::Status(_) | Proof::Fields(_) | Proof::WriteAck => false,
        }
    }

    /// The error code in the same DID, when HDS defines one.
    pub fn error_code(&self, data: &[u8]) -> Option<u8> {
        match self.proof {
            Proof::Did(r) => r.error_code(data),
            Proof::Status(_) | Proof::Fields(_) | Proof::WriteAck => None,
        }
    }

    /// The routine status HDS reads, when this write is proved by one.
    pub fn status(&self) -> Option<RoutineStatus> {
        match self.proof {
            Proof::Status(s) => Some(s),
            Proof::Did(_) | Proof::Fields(_) | Proof::WriteAck => None,
        }
    }

    /// "did" for a read-back field, "routine_status" for a monitored routine result, "did_fields" for sequential fields,
    /// "write_ack" for a WriteDataByIdentifier acknowledgement.
    pub fn kind(&self) -> &'static str {
        match self.proof {
            Proof::Did(_) => "did",
            Proof::Status(_) => "routine_status",
            Proof::Fields(_) => "did_fields",
            Proof::WriteAck => "write_ack",
        }
    }

    /// The read-back mask, or 0xFFFF for a two-byte old value, 0xFF for a routine status, the OR of the field masks for
    /// a multi-field proof and 0 when there is no read-back mask (write acknowledgement).
    pub fn mask(&self) -> u32 {
        match self.proof {
            Proof::Did(r) => r.mask as u32,
            Proof::Status(_) => 0xFF,
            Proof::Fields(fp) => fp.fields.iter().fold(0, |m, f| m | f.mask as u32),
            Proof::WriteAck => 0,
        }
    }

    /// The old value as a number: one byte as read, or a two-byte big-endian word. None when the DID is too short or the
    /// write stores a whole-DID snapshot instead of a field.
    pub fn old_value(&self, data: &[u8]) -> Option<u32> {
        if self.old.snapshot {
            return None;
        }
        let end = self.old.offset.checked_add(self.old.len)?;
        let bytes = data.get(self.old.offset..end)?;
        Some(match bytes.len() {
            1 => bytes[0] as u32,
            2 => u16::from_be_bytes([bytes[0], bytes[1]]) as u32,
            _ => return None,
        })
    }

    /// The live signals the conditions read.
    pub fn symbols(&self) -> BTreeSet<String> {
        self.conditions.iter().filter_map(|n| condition(n)).flat_map(|c| c.symbols.iter().map(|x| x.to_string())).collect()
    }
}

/// (control sub-function, routine id, option record) of a RoutineControl request.
pub fn decode(req: &[u8]) -> Result<(u8, u16, &[u8]), WriteRefused> {
    if req.len() < 4 || req[0] != ROUTINE_CONTROL {
        return refuse(format!("not a RoutineControl request: {}", hex(req)));
    }
    if req[1] & 0x80 != 0 {
        return refuse("suppress-positive-response is not used by HDS's write functions".into());
    }
    Ok((req[1], u16::from_be_bytes([req[2], req[3]]), &req[4..]))
}

/// (did, data) of a WriteDataByIdentifier request.
pub fn decode_write(req: &[u8]) -> Result<(u16, &[u8]), WriteRefused> {
    if req.len() < 3 || req[0] != WRITE_DID {
        return refuse(format!("not a WriteDataByIdentifier request: {}", hex(req)));
    }
    Ok((u16::from_be_bytes([req[1], req[2]]), &req[3..]))
}

/// The exact RoutineControl and WriteDataByIdentifier requests for one runner, or the ordinary write list by default.
#[derive(Debug, Clone)]
pub struct WritePolicy {
    writes: Vec<Write>,
    exact: &'static [&'static [u8]],
}

impl Default for WritePolicy {
    fn default() -> Self {
        WritePolicy { writes: WRITES.to_vec(), exact: &[] }
    }
}

impl WritePolicy {
    /// The policy for exactly one whitelisted write: the runner arms the client with it alone.
    pub fn single(write: Write) -> WritePolicy {
        WritePolicy { writes: vec![write], exact: &[] }
    }

    /// Multiple distinct starts and monitors on the same RID. Keep this separate from the general write list.
    pub(crate) fn idas_camera() -> WritePolicy {
        WritePolicy { writes: Vec::new(), exact: crate::idascam::REQUESTS }
    }

    pub fn check(&self, req: &[u8]) -> Result<(), WriteRefused> {
        if self.exact.contains(&req) {
            return Ok(());
        }
        if req.first() == Some(&WRITE_DID) {
            let (did, data) = decode_write(req)?;
            if self.writes.iter().any(|w| w.write == Some(req)) {
                return Ok(());
            }
            if let Some(w) = self.writes.iter().find(|w| w.write.is_some_and(|r| r.get(1..3) == Some(&req[1..3]))) {
                return refuse(format!("write DID 0x{did:04X} with {} data byte(s) is not HDS's request {}", data.len(), hex(w.write.unwrap())));
            }
            return refuse(format!("write DID 0x{did:04X} is not an HDS-defined write in the whitelist"));
        }
        let (control, rid, data) = decode(req)?;
        if self.writes.iter().any(|w| {
            req == w.start
                || w.stop == Some(req)
                || w.monitor == Some(req)
                || w.prep.is_some_and(|p| req == p.start || req == p.monitor)
        }) {
            return Ok(());
        }
        let Some(w) = self.writes.iter().find(|w| {
            w.start.get(2..4) == Some(&req[2..4]) || w.prep.is_some_and(|p| p.start.get(2..4) == Some(&req[2..4]))
        }) else {
            return refuse(format!("routine 0x{rid:04X} is not an HDS-defined write in the whitelist"));
        };
        let prep = w.prep.filter(|p| p.start.get(2..4) == Some(&req[2..4]));
        let (allowed, stop_note) = if let Some(p) = prep {
            let allowed = if control & 0x7F == 0x01 {
                Some(p.start)
            } else if control & 0x7F == 0x03 {
                Some(p.monitor)
            } else {
                None
            };
            (allowed, if control & 0x7F == 0x02 { "no stop for this write" } else { "no such control" })
        } else {
            let allowed = if control & 0x7F == 0x01 {
                Some(w.start)
            } else if control & 0x7F == 0x02 {
                w.stop
            } else if control & 0x7F == 0x03 {
                w.monitor
            } else {
                None
            };
            (allowed, if control & 0x7F == 0x02 { "no stop for this write" } else { "no such control" })
        };
        let Some(allowed) = allowed else {
            return refuse(format!(
                "routine 0x{rid:04X} control 0x{control:02X} with {} option byte(s) is not HDS's request (HDS sends {stop_note})",
                data.len(),
            ));
        };
        refuse(format!("routine 0x{rid:04X} control 0x{control:02X} with {} option byte(s) is not HDS's request {}", data.len(), hex(allowed)))
    }
}
