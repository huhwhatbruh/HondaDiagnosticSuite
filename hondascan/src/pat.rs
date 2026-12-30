//! Honda PAT (A/T) K-line protocol: DIAG-H protocol row 133 and the INFO71 requests captured from a 2003 Element
//! AWD 4AT (GitHub issue #20, A/T ID 28 03 01 01 00 = EAT-P018 `28030*0100`).
//!
//! Framing is Honda DIAG-H (`diagh.rs`; HDS `protocol_properties.csv` row 133): INFO71 request
//! `45 05 71 <ppid> <sum>` -> `05 <len> 71 <ppid> <payload...> <sum>`, and INFO72 request
//! `45 07 72 <ppid> <psn> <num_bytes> <sum>` -> `05 <len> 72 <ppid> <psn> <payload...> <sum>`
//! (`CB_INFOREAD = 0x45`; HDS `vhonda_commands.htm`: INFO71 reads all parameters of a packet by PPID, INFO72 the
//! specified parameters by PPID + PSN and a byte count; the INFO72 frame is captured in the issue #20 initial trace,
//! e.g. `45 07 72 00 00 05 3D` -> `05 0B 72 00 00 28 03 01 01 00 51`). Length = total bytes and all bytes sum to
//! 0 mod 256. Empty payloads (`05 05 71 <ppid> <sum>`, `05 06 72 <ppid> <psn> <sum>`) are valid replies. HDS's PAT
//! setup (`VEHICLE.sub_1f94`) uses physical layer ISO_K at 10400 baud; `transport/diagh_serial.rs` opens explicit
//! bauds for this path.
//!
//! Signal sources:
//! - EAT-P018 (`28030*0100`, HDS ECU row 12083): 29 signals on PPIDs `0xB5` and `0xB6` only (`tblEcuSignalXRef`,
//!   `tblSignal`, `tblPids` rows 37955..38020). `0xC5` is not linked to EAT-P018.
//! - PPID `0x21`: HDS PAT table rows 37412..37424 (same layout as EAT-P022 `0x21`). Not in EAT-P018's HDS signal
//!   list, but Element captures offsets 8/9 (`TATF` voltage, `TFT` degC) track ATF temperature on a smooth NTC-like
//!   curve: 16/29/30/31/44/49/59/61/67/68/69 degC -> 3.14/2.53/2.49/2.47/1.90/1.71/1.37/1.29-1.31/1.16/1.14/1.12 V
//!   (59 degC is HC39, 61 degC HC38, 68/69 degC HC37, 44 degC HC35); other fields remain unverified on EAT-P018.
//! - PPID `0x71`: rows 37569..37581 have the same layout, but its 13 signal rows are linked to no ECU and the Element
//!   payload stayed byte-identical across every session and thermal state (`5B 57` at offsets 8/9). It is NOT
//!   labelled ATF temperature here; all fields are unverified.
//! - PPIDs `0xE2`/`0xE0`: HDS PAT tables rows 38145..38155 / 38124..38136, linked to no ECU (unverified layouts).
//! - PPIDs `0x22`/`0x72`/`0x25`/`0x75` and `0x60`/`0x61`: HDS PAT tables linked to no EAT-P018 ECU; HC24/HC23
//!   (2026-12-18) got valid empty replies on all six. PPID `0x62` returned the same 20-byte payload three times while
//!   parked, matching the prior P0420 freeze frame (RPM/speed/MAP/TPS), so it is consistent with a stored snapshot,
//!   not live data (origin unverified). All 22 `0x62` signals are HDS `freeze=1` duplicates shared with `0x60`/`0x61`
//!   (`0x12` uses the `freeze=0` twins) and `tblHipSignal` maps 38 freeze=1 PAT signals (20 of 0x62's); no direct
//!   P0420/freeze-blocks/snapshot-data table link exists.
//! - PPID `0x12`: HDS PAT table rows 37379..37403 (22 signals, same 20-byte shape as 0x62; linked to EAT-P022/EAT-P023
//!   in `tblEcuSignalXRef`, not EAT-P018). HC30/HC31/HC31.1/HC32 (2026-12-19, stationary Park on the Element EAT-P018)
//!   returned dynamic 20-byte payloads; big-endian 16-bit `NEW`/`Nc`/`NM` at offsets 14/16/18 (HDS converter 2070)
//!   tracked idle engine/mainshaft RPM (HC32 means 934/871 A/C off, 808/749 A/C on; Pearson 0.9976/0.9897) while `Nc`
//!   and 0x21 VSP stayed 0. HC35's KOEO raw payload decodes ECT 68 degC and zero RPM words; across 30 samples
//!   (HC28/HC30/HC31/HC35/HC37/HC39) `NEB <= NEW < NEB + 50 RPM` (20 nonzero, 10 zero), matching NEB as the 50-RPM
//!   coarse engine speed byte and NEW as the 16-bit fine value. Still marked unverified on EAT-P018 until an
//!   independent reference.
//! - PPIDs `0x10`/`0x11` (EAT-P022/EAT-P023-linked twins of `0x60`/`0x61`, using converter 2562 `*5/255` on voltage
//!   fields instead of 2563 `*5/256`): valid empty replies in the Element captures; decoded unverified.
//! - PPIDs `0x23`/`0x73`: `0x21`/`0x71` with `LC` (`A/T T.C.C. SOL VLV.`, offset 7 bit 0x20) instead of `SHE`
//!   (`0x23` linked to EAT-P022/P023, `0x73` freeze=1 unlinked); valid empty replies in the Element captures; decoded
//!   unverified.
//! - PPIDs `0xE1`/`0xB7`: `0xE1` (rows 38137..38144, unlinked) has 7 linked DFT monitor fields (unlinked duplicate
//!   `QLSDETRN` row 38140 omitted); HC38 (KOEO) and HC39 (warm idle) returned the same 10-byte shape `00*8 XX XX`,
//!   all seven mapped fields zero, with unmapped offsets 8/9 equal to B6 offsets 5/6 (`ODOMTR_B`) in the paired
//!   captures (bytes masked in the public CSV). `0xB7` (rows 38021..38053, linked to EAT-P044/P100/P101, not
//!   EAT-P018) has 3 linked ATFP motor fields (`TQEOPCNT`/`TQEOPOUT`/`NEOPOUT`); its 30 unlinked `ST-#` rows are
//!   omitted and HC38 returned a valid empty reply.
//! - PPIDs `0xB1`..`0xB4` (rows 37678..37954, 72/75/88/42 = 277 `ST-#...` rows): zero `tblSignalPidXref`,
//!   `tblEcuSignalXRef` or converter links (44 `ST-#` rows exist in `tblSignal` with no PID or ECU link); kept raw-only.
//! - PPID `0x20` (EAT-P022/P023-linked twin of `0x70`): HC35 (KOEO Park) and HC37 (warm idle, Park) both returned
//!   valid empty replies. `0x24`, `0xB0` and `0xC0` also returned valid empty replies in HC37 (KOEO Park); all are
//!   decoded unverified and not supported on EAT-P018.
//! - PPIDs `0x70`/`0x74`/`0xFE`/`0xFF`: HDS PAT tables linked to no ECU; HC30/HC31.1 (2026-12-19) probed all four and
//!   got valid empty replies. `0x70` includes LCA (T/C clutch solenoid); `0xFF` is a freeze-data-style record with
//!   DRVNC/DRVNM speeds (km/h) and DRLC/DRSH solenoids, `0xFE` is a DTC record header. The `0xFE`/`0xFF` tables hold
//!   43 signals; 42 of them (all except `0xFF` offset 0 `DRINT`, the sampling interval) are the symbols of PAT's two
//!   `tblSnapshotPacket` rows 337/338 (`0000`/`0001`, size byte 0; 5 + 37 symbols). PVT has separate snapshot rows
//!   424/425 (4 + 27 symbols, some shared names but a different set) and its own 0xFE/0xFF pid block
//!   42539..42571, not copies of these; decoded unverified.
//!
//! Read only: this module builds only INFO71 and INFO72 requests. It never sends `CB_CLEAR = 0x41`,
//! `CB_CHANGE_MODEC = 0x23` or `CB_ACQUIRE_INFO_A = 0x7D`, and no write/actuator command exists here.

use crate::diagh::{self, DiagHError, DiagHLink};
use crate::hexfmt::hex_spaced_upper;

/// HDS protocol row for PAT (A/T), see `diagh::PROFILES`.
pub const ROW: u32 = 133;
/// HDS `CB_INFOREAD` for row 133 (also the keep-awake message byte).
pub const INFOREAD: u8 = 0x45;
/// INFO71 sub-opcode inside an INFOREAD request (all parameters of a PPID packet).
pub const INFO71: u8 = 0x71;
/// INFO72 sub-opcode inside an INFOREAD request (parameters of a PPID packet by PSN, with a byte count).
pub const INFO72: u8 = 0x72;
/// Command byte observed in every positive PAT reply (`05 0A 71 00 ...`).
pub const POSITIVE: u8 = 0x05;
/// Default PPIDs: the ECU ID, the 0x21 packet whose offsets 8/9 tracked ATF temperature in the Element captures, and
/// the two PPIDs linked to EAT-P018 (`tblEcuSignalXRef` row 12083).
pub const DEFAULT_PPIDS: &[u8] = &[0x00, 0x21, 0xB5, 0xB6];
/// Every PPID probed via INFO71 in GitHub issue #20 (catalogued EAT-P018 plus the observed extras and valid empty
/// replies; the initial trace also probed 0x01 and 0x11 empty, and 0x17/0x18 through INFO72; HC23/HC24 probed
/// 0x60/0x61 and 0x22/0x72/0x25/0x75 empty and returned 0x62's stored snapshot; HC30/HC31.1/HC32 probed
/// 0x70/0xFF/0x12/0x74/0xFE/0x21/0xB5/0x62, HC35 probed 0x20 empty (KOEO Park), HC37 probed 0x20 empty at warm
/// idle and 0x24/0xB0/0xC0 empty (KOEO Park), HC38 probed 0xB7 empty and 0xE1's 10-byte reply, and HC39 repeated
/// 0x21 and 0xE1 at warm idle).
pub const PROBED_PPIDS: &[u8] = &[
    0x00, 0x01, 0x10, 0x11, 0x12, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x33, 0x60, 0x61, 0x62, 0x70, 0x71, 0x72, 0x73,
    0x74, 0x75, 0xB0, 0xB5, 0xB6, 0xB7, 0xC0, 0xC5, 0xE0, 0xE1, 0xE2, 0xFE, 0xFF,
];

/// HDS converter ids used by the PAT tables (`converters.csv`), kept explicit so tests can match the decoded tables.
pub const CONV_BOOL: u16 = 3319; // state table: 0 OFF, 1/2/4/8/16/32/64/128/255 ON
pub const CONV_CURRENT: u16 = 2458; // RAWDATA * 0.005 A
pub const CONV_SPEED: u16 = 2447; // RAWDATA km/h
pub const CONV_TATF: u16 = CONV_VOLT_5_255; // ATF sensor voltage: formula RAWDATA * 5 / 255, stored f32 coefficient 0.019600000232458115
pub const CONV_VOLT_5_255: u16 = 2562; // RAWDATA * 5 / 255 V (TATF; also TW/PB in PAT 0x12)
pub const CONV_TFT: u16 = 2577; // RAWDATA - 40 degC
pub const CONV_IDENTITY: u16 = 2451; // RAWDATA (shift map, etc.)
pub const CONV_ODOMTR: u16 = 2139; // ODOMTR for EAT, RAWDATA Km
pub const CONV_PERCENT: u16 = 2446; // RAWDATA %
pub const CONV_HALF_PERCENT: u16 = 2511; // RAWDATA * 0.5 %
pub const CONV_RPM_50: u16 = 2566; // RAWDATA * 50 RPM
pub const CONV_RPM_RAW: u16 = 2070; // NEW for EAT: multi-byte raw RPM (two parts combined)
pub const CONV_VOLT_5_256: u16 = 2563; // RAWDATA * 5 / 256 V (stored coefficient 0.019500000402331352)
pub const CONV_PA_V: u16 = 2342; // PFI_PA: stored coefficient 0.019600000232458115 V
pub const CONV_BARO_KPA: u16 = 2336; // PFI_BARO: raw kPa
pub const CONV_MAP_KPA: u16 = 2444; // RAWDATA kPa
pub const CONV_SOLTAGE: u16 = 2493; // RAWDATA * 0.10 V (stored 0.10000000149011612)
pub const CONV_HALF_DEG: u16 = 2512; // RAWDATA * 0.5 deg
pub const CONV_PERCENT_255: u16 = 2531; // RAWDATA * 100 / 255 % (stored 0.3921000063419342)
pub const CONV_DEG_255: u16 = 2572; // RAWDATA * 90 / 255 deg (stored 0.3528999984264374)
pub const CONV_SHIFT_STATE: u16 = 1833; // JU state table: P/N, 1st..5th, Undefined, R
pub const CONV_TYPE_P: u16 = 3326; // Type P state table: OPEN, SHORT
pub const CONV_OFF_ON: u16 = 2164; // OFF_ON_CNV state table: 0 OFF, 1 ON
pub const CONV_ODOMTR_RAW: u16 = 2592; // RAWDATA(H) * 256 + RAWDATA(L) (DRODO)
pub const CONV_PERCENT_240: u16 = 2623; // RAWDATA * 100 / 240 (stored 0.41666001081466675)
pub const CONV_EAT_KGF: u16 = 2610; // RAWDATA*0.05_for_EAT (stored 0.05000000074505806 kgf/cm2)
pub const CONV_NEOPOUT_EAT: u16 = 2064; // NEOPUT_EAT (stored 20.0; converters.csv out_unit 100 = RPM)
pub const CONV_TQEOP_EAT: u16 = 3260; // TQEOP_EAT (stored 0.004999999888241291 N_m)

/// A signal definition from HDS's PAT tables: one signal, its parts (offset, mask) in big-endian order, converter and unit.
#[derive(Debug, Clone, Copy)]
pub struct PatSignalDef {
    pub ppid: u8,
    pub symbol: &'static str,
    pub description: &'static str,
    pub parts: &'static [(usize, u32)],
    pub converter: Option<u16>,
    pub unit: &'static str,
}

/// EAT-P018 (`28030*0100`, ECU row 12083) 29 signals on B5/B6. Sources: `tblEcuSignalXRef` row 12083 ->
/// `tblSignalPidXref` -> `tblPids` rows 37955..38020; converters from `tblSignalConverterXref`. The B5 table has 58
/// pid rows (58 signals), but only these 22 B5 signals link to EAT-P018; the other 36 link other EAT ECUs and are
/// omitted. B6 has 8 pid rows / 7 signals (`ODOMTR_B` is two bytes), all linked to EAT-P018.
pub const EAT_P018_SIGNALS: &[PatSignalDef] = &[
    // 0xB5: switches, indicators, shift map
    PatSignalDef { ppid: 0xB5, symbol: "ATPN_B", description: "A/T N SWITCH", parts: &[(0, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATP2_B", description: "A/T 2 SWITCH", parts: &[(0, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATP1_B", description: "A/T 1 SWITCH", parts: &[(0, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATPFWD_B", description: "FORWARD SWITCH", parts: &[(1, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATPP_B", description: "A/T P SWITCH", parts: &[(1, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATPRVS_B", description: "REVERSE SWITCH", parts: &[(1, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATPD_B", description: "A/T D SWITCH", parts: &[(1, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ODSW_B", description: "O/D SWITCH", parts: &[(2, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "MAPS_B", description: "SHIFT MAP NUMBER", parts: &[(4, 0xFF)], converter: Some(CONV_IDENTITY), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "SLC_B", description: "SHIFT LOCK SOL", parts: &[(5, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ACC_B", description: "A/C Clutch", parts: &[(5, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATINDP_B", description: "P INDICATOR", parts: &[(6, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATINDR_B", description: "R INDICATOR", parts: &[(6, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATINDN_B", description: "N INDICATOR", parts: &[(6, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATIND2_B", description: "2 INDICATOR", parts: &[(6, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATIND1_B", description: "1 INDICATOR", parts: &[(6, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "CRSSGB_B", description: "CRUISE CONTROL", parts: &[(7, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "CRSSGC_B", description: "DOWNSHIFT REQUEST 1", parts: &[(7, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "CRSSGD_B", description: "DOWNSHIFT REQUEST 2", parts: &[(7, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "OP3SW_B", description: "3rd PRESSURE SWITCH", parts: &[(8, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "ATINDD_B", description: "D INDICATOR", parts: &[(9, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB5, symbol: "AINDOD_B", description: "OD INDICATOR", parts: &[(9, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    // 0xB6: DFT/shift/function control; ODOMTR_B is a big-endian 16-bit count
    PatSignalDef { ppid: 0xB6, symbol: "DFTMON_B", description: "DFT MONITOR", parts: &[(0, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xB6, symbol: "DFTERR_B", description: "DFT ERROR CODE", parts: &[(1, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xB6, symbol: "DFTRLT_B", description: "DFT RESULT", parts: &[(2, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xB6, symbol: "SFCMAT_B", description: "SFT CTRL MODE", parts: &[(3, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xB6, symbol: "SFTERR_B", description: "SFT ERROR CODE", parts: &[(4, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xB6, symbol: "ODOMTR_B", description: "DISTANCE TRAVELED SINCE BATTERY CONNECTED", parts: &[(5, 0xFF), (6, 0xFF)], converter: Some(CONV_ODOMTR), unit: "Km" },
    PatSignalDef { ppid: 0xB6, symbol: "FCCMAT_B", description: "FUNCTION CTRL", parts: &[(7, 0xFF)], converter: None, unit: "" },
];

/// PPID 0x21 layout from HDS PAT `tblPids` rows 37412..37424 (0x71 rows 37569..37581 have the same layout).
pub const PAT_21_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x21, symbol: "ICMDA", description: "A/T C.P.C. SOL VLV. A COMMAND", parts: &[(0, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x21, symbol: "IACTA", description: "A/T C.P.C. SOL VLV. A ACTUAL", parts: &[(1, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x21, symbol: "ICMDB", description: "A/T C.P.C. SOL VLV. B COMMAND", parts: &[(2, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x21, symbol: "IACTB", description: "A/T C.P.C. SOL VLV. B ACTUAL", parts: &[(3, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x21, symbol: "ICMDC", description: "A/T C.P.C. SOL VLV. C COMMAND", parts: &[(4, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x21, symbol: "IACTC", description: "A/T C.P.C. SOL VLV. C ACTUAL", parts: &[(5, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x21, symbol: "VSP", description: "VEHICLE SPEED", parts: &[(6, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x21, symbol: "SHA", description: "A/T SHIFT SOL VLV. A", parts: &[(7, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x21, symbol: "SHB", description: "A/T SHIFT SOL VLV. B", parts: &[(7, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x21, symbol: "SHC", description: "A/T SHIFT SOL VLV. C", parts: &[(7, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x21, symbol: "SHE", description: "A/T SHIFT SOL VLV. E", parts: &[(7, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x21, symbol: "TATF", description: "ATF TEMP SENSOR", parts: &[(8, 0xFF)], converter: Some(CONV_TATF), unit: "V" },
    PatSignalDef { ppid: 0x21, symbol: "TFT", description: "ATF TEMP SENSOR", parts: &[(9, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
];

/// PPID 0x22 (and the same layout at 0x72) from HDS PAT `tblPids` rows 37425..37438 / 37582..37595: 0x21 plus SHD.
pub const PAT_22_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x22, symbol: "ICMDA", description: "A/T C.P.C. SOL VLV. A COMMAND", parts: &[(0, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x22, symbol: "IACTA", description: "A/T C.P.C. SOL VLV. A ACTUAL", parts: &[(1, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x22, symbol: "ICMDB", description: "A/T C.P.C. SOL VLV. B COMMAND", parts: &[(2, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x22, symbol: "IACTB", description: "A/T C.P.C. SOL VLV. B ACTUAL", parts: &[(3, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x22, symbol: "ICMDC", description: "A/T C.P.C. SOL VLV. C COMMAND", parts: &[(4, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x22, symbol: "IACTC", description: "A/T C.P.C. SOL VLV. C ACTUAL", parts: &[(5, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x22, symbol: "VSP", description: "VEHICLE SPEED", parts: &[(6, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x22, symbol: "SHA", description: "A/T SHIFT SOL VLV. A", parts: &[(7, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x22, symbol: "SHB", description: "A/T SHIFT SOL VLV. B", parts: &[(7, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x22, symbol: "SHC", description: "A/T SHIFT SOL VLV. C", parts: &[(7, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x22, symbol: "SHD", description: "A/T SHIFT SOL VLV. D", parts: &[(7, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x22, symbol: "SHE", description: "A/T SHIFT SOL VLV. E", parts: &[(7, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x22, symbol: "TATF", description: "ATF TEMP SENSOR", parts: &[(8, 0xFF)], converter: Some(CONV_TATF), unit: "V" },
    PatSignalDef { ppid: 0x22, symbol: "TFT", description: "ATF TEMP SENSOR", parts: &[(9, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
];

/// PPID 0x25 (and the same layout at 0x75) from HDS PAT `tblPids` rows 37476..37488 / 37618..37630: 0x22 without SHE.
pub const PAT_25_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x25, symbol: "ICMDA", description: "A/T C.P.C. SOL VLV. A COMMAND", parts: &[(0, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x25, symbol: "IACTA", description: "A/T C.P.C. SOL VLV. A ACTUAL", parts: &[(1, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x25, symbol: "ICMDB", description: "A/T C.P.C. SOL VLV. B COMMAND", parts: &[(2, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x25, symbol: "IACTB", description: "A/T C.P.C. SOL VLV. B ACTUAL", parts: &[(3, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x25, symbol: "ICMDC", description: "A/T C.P.C. SOL VLV. C COMMAND", parts: &[(4, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x25, symbol: "IACTC", description: "A/T C.P.C. SOL VLV. C ACTUAL", parts: &[(5, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x25, symbol: "VSP", description: "VEHICLE SPEED", parts: &[(6, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x25, symbol: "SHA", description: "A/T SHIFT SOL VLV. A", parts: &[(7, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x25, symbol: "SHB", description: "A/T SHIFT SOL VLV. B", parts: &[(7, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x25, symbol: "SHC", description: "A/T SHIFT SOL VLV. C", parts: &[(7, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x25, symbol: "SHD", description: "A/T SHIFT SOL VLV. D", parts: &[(7, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x25, symbol: "TATF", description: "ATF TEMP SENSOR", parts: &[(8, 0xFF)], converter: Some(CONV_TATF), unit: "V" },
    PatSignalDef { ppid: 0x25, symbol: "TFT", description: "ATF TEMP SENSOR", parts: &[(9, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
];

/// PPID 0x10 layout from HDS PAT `tblPids` rows 37332..37350 (19 signals; linked to EAT-P022/EAT-P023 ECUs, not
/// EAT-P018): twin shape of 0x60 with `TH`/`TW`/`PB` using converter 2562 (`*5/255`) rather than 0x60's 2563
/// (`*5/256`). Element capture returned a valid empty reply (`05 05 71 10 75`); decoded unverified.
pub const PAT_10_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x10, symbol: "NEB", description: "ENGINE SPEED", parts: &[(0, 0xFF)], converter: Some(CONV_RPM_50), unit: "RPM" },
    PatSignalDef { ppid: 0x10, symbol: "VNC", description: "COUNTERSHAFT SPEED", parts: &[(1, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x10, symbol: "VNM", description: "MAINSHAFT SPEED", parts: &[(2, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x10, symbol: "TH", description: "TP Sensor", parts: &[(3, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
    PatSignalDef { ppid: 0x10, symbol: "THDEG", description: "TP Sensor", parts: &[(4, 0xFF)], converter: Some(CONV_HALF_DEG), unit: "deg" },
    PatSignalDef { ppid: 0x10, symbol: "TW", description: "ECT SENSOR", parts: &[(5, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
    PatSignalDef { ppid: 0x10, symbol: "ECT", description: "ECT SENSOR", parts: &[(6, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
    PatSignalDef { ppid: 0x10, symbol: "VBSOL", description: "SOL SUPPLY", parts: &[(7, 0xFF)], converter: Some(CONV_SOLTAGE), unit: "V" },
    PatSignalDef { ppid: 0x10, symbol: "SO", description: "SHIFT CONTROL", parts: &[(8, 0xFF)], converter: Some(CONV_SHIFT_STATE), unit: "" },
    PatSignalDef { ppid: 0x10, symbol: "ATNP", description: "PNP Switch", parts: &[(9, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x10, symbol: "ATPR", description: "A/T R Switch", parts: &[(9, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x10, symbol: "ATPDRV", description: "DRIVE POSITION", parts: &[(9, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x10, symbol: "SCS", description: "SCS", parts: &[(9, 0x08)], converter: Some(CONV_TYPE_P), unit: "" },
    PatSignalDef { ppid: 0x10, symbol: "BKSW", description: "Brake Switch", parts: &[(9, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x10, symbol: "DIND", description: "D4/D5/D INDICATOR", parts: &[(9, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x10, symbol: "PB", description: "MAP Sensor", parts: &[(10, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
    PatSignalDef { ppid: 0x10, symbol: "MAP", description: "MAP Sensor", parts: &[(11, 0xFF)], converter: Some(CONV_MAP_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x10, symbol: "PA", description: "Baro Sensor", parts: &[(12, 0xFF)], converter: Some(CONV_PA_V), unit: "V" },
    PatSignalDef { ppid: 0x10, symbol: "BARO", description: "Baro Sensor", parts: &[(13, 0xFF)], converter: Some(CONV_BARO_KPA), unit: "kPa" },
];

/// PPID 0x11 layout from HDS PAT `tblPids` rows 37351..37378 (25 signals from 28 pid rows; linked to EAT-P022/EAT-P023
/// ECUs, not EAT-P018): twin shape of 0x61 with `TW`/`PB`/`APS1AD`/`APS2AD` using converter 2562 (`*5/255`) rather
/// than 0x61's 2563 (`*5/256`). Element capture returned a valid empty reply (`05 05 71 11 74`); decoded unverified.
pub const PAT_11_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x11, symbol: "NEB", description: "ENGINE SPEED", parts: &[(0, 0xFF)], converter: Some(CONV_RPM_50), unit: "RPM" },
    PatSignalDef { ppid: 0x11, symbol: "VNC", description: "COUNTERSHAFT SPEED", parts: &[(1, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x11, symbol: "VNM", description: "MAINSHAFT SPEED", parts: &[(2, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x11, symbol: "ABSTH", description: "TP Sensor", parts: &[(3, 0xFF)], converter: Some(CONV_PERCENT_255), unit: "%" },
    PatSignalDef { ppid: 0x11, symbol: "RELTH", description: "RELATIVE TP SENSOR", parts: &[(4, 0xFF)], converter: Some(CONV_DEG_255), unit: "deg" },
    PatSignalDef { ppid: 0x11, symbol: "TW", description: "ECT SENSOR", parts: &[(5, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
    PatSignalDef { ppid: 0x11, symbol: "ECT", description: "ECT SENSOR", parts: &[(6, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
    PatSignalDef { ppid: 0x11, symbol: "VBSOL", description: "SOL SUPPLY", parts: &[(7, 0xFF)], converter: Some(CONV_SOLTAGE), unit: "V" },
    PatSignalDef { ppid: 0x11, symbol: "SO", description: "SHIFT CONTROL", parts: &[(8, 0xFF)], converter: Some(CONV_SHIFT_STATE), unit: "" },
    PatSignalDef { ppid: 0x11, symbol: "ATNP", description: "PNP Switch", parts: &[(9, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x11, symbol: "ATPR", description: "A/T R Switch", parts: &[(9, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x11, symbol: "ATPDRV", description: "DRIVE POSITION", parts: &[(9, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x11, symbol: "SCS", description: "SCS", parts: &[(9, 0x08)], converter: Some(CONV_TYPE_P), unit: "" },
    PatSignalDef { ppid: 0x11, symbol: "BKSW", description: "Brake Switch", parts: &[(9, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x11, symbol: "DIND", description: "D4/D5/D INDICATOR", parts: &[(9, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x11, symbol: "PB", description: "MAP Sensor", parts: &[(10, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
    PatSignalDef { ppid: 0x11, symbol: "MAP", description: "MAP Sensor", parts: &[(11, 0xFF)], converter: Some(CONV_MAP_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x11, symbol: "PA", description: "Baro Sensor", parts: &[(12, 0xFF)], converter: Some(CONV_PA_V), unit: "V" },
    PatSignalDef { ppid: 0x11, symbol: "BARO", description: "Baro Sensor", parts: &[(13, 0xFF)], converter: Some(CONV_BARO_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x11, symbol: "NEW", description: "ENGINE SPEED2", parts: &[(14, 0xFF), (15, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x11, symbol: "Nc", description: "COUNTERSHAFT SPEED (rpm)", parts: &[(16, 0xFF), (17, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x11, symbol: "NM", description: "MAINSHAFT SPEED (rpm)", parts: &[(18, 0xFF), (19, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x11, symbol: "APS", description: "APP SENSOR", parts: &[(20, 0xFF)], converter: Some(CONV_HALF_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0x11, symbol: "APS1AD", description: "APP SENSOR A (V)", parts: &[(21, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
    PatSignalDef { ppid: 0x11, symbol: "APS2AD", description: "APP SENSOR B (V)", parts: &[(22, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
];

/// PPID 0x23 (and the freeze=1 twin at 0x73) from HDS PAT `tblPids` rows 37439..37451 / 37596..37608: 0x21 with
/// `LC` (`A/T T.C.C. SOL VLV.`, offset 7 bit 0x20) instead of `SHE`. `0x23` is linked to EAT-P022/EAT-P023, `0x73`
/// to no ECU. Element captures returned valid empty replies (`05 05 71 23 62` / `05 05 71 73 12`).
pub const PAT_23_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x23, symbol: "ICMDA", description: "A/T C.P.C. SOL VLV. A COMMAND", parts: &[(0, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x23, symbol: "IACTA", description: "A/T C.P.C. SOL VLV. A ACTUAL", parts: &[(1, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x23, symbol: "ICMDB", description: "A/T C.P.C. SOL VLV. B COMMAND", parts: &[(2, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x23, symbol: "IACTB", description: "A/T C.P.C. SOL VLV. B ACTUAL", parts: &[(3, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x23, symbol: "ICMDC", description: "A/T C.P.C. SOL VLV. C COMMAND", parts: &[(4, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x23, symbol: "IACTC", description: "A/T C.P.C. SOL VLV. C ACTUAL", parts: &[(5, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x23, symbol: "VSP", description: "VEHICLE SPEED", parts: &[(6, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x23, symbol: "SHA", description: "A/T SHIFT SOL VLV. A", parts: &[(7, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x23, symbol: "SHB", description: "A/T SHIFT SOL VLV. B", parts: &[(7, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x23, symbol: "SHC", description: "A/T SHIFT SOL VLV. C", parts: &[(7, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x23, symbol: "LC", description: "A/T T.C.C. SOL VLV.", parts: &[(7, 0x20)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x23, symbol: "TATF", description: "ATF TEMP SENSOR", parts: &[(8, 0xFF)], converter: Some(CONV_TATF), unit: "V" },
    PatSignalDef { ppid: 0x23, symbol: "TFT", description: "ATF TEMP SENSOR", parts: &[(9, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
];

/// PPID 0x12 layout from HDS PAT `tblPids` rows 37379..37403 (22 signals; linked to EAT-P022/EAT-P023 ECUs, not
/// EAT-P018): the same 20-byte shape as 0x62 with separate signal rows. `TW`/`PB` use converter 2562 (RAWDATA * 5 /
/// 255) where 0x62's duplicate signals use 2563 (* 5 / 256); `NEW`/`Nc`/`NM` combine their two bytes big-endian with
/// converter 2070 (`NEW for EAT`). HC30/HC31/HC31.1/HC32 (2026-12-19) got dynamic 20-byte payloads on EAT-P018.
pub const PAT_12_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x12, symbol: "NEB", description: "ENGINE SPEED", parts: &[(0, 0xFF)], converter: Some(CONV_RPM_50), unit: "RPM" },
    PatSignalDef { ppid: 0x12, symbol: "VNC", description: "COUNTERSHAFT SPEED", parts: &[(1, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x12, symbol: "VNM", description: "MAINSHAFT SPEED", parts: &[(2, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x12, symbol: "ABSTH", description: "TP Sensor", parts: &[(3, 0xFF)], converter: Some(CONV_PERCENT_255), unit: "%" },
    PatSignalDef { ppid: 0x12, symbol: "RELTH", description: "RELATIVE TP SENSOR", parts: &[(4, 0xFF)], converter: Some(CONV_DEG_255), unit: "deg" },
    PatSignalDef { ppid: 0x12, symbol: "TW", description: "ECT SENSOR", parts: &[(5, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
    PatSignalDef { ppid: 0x12, symbol: "ECT", description: "ECT SENSOR", parts: &[(6, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
    PatSignalDef { ppid: 0x12, symbol: "VBSOL", description: "SOL SUPPLY", parts: &[(7, 0xFF)], converter: Some(CONV_SOLTAGE), unit: "V" },
    PatSignalDef { ppid: 0x12, symbol: "SO", description: "SHIFT CONTROL", parts: &[(8, 0xFF)], converter: Some(CONV_SHIFT_STATE), unit: "" },
    PatSignalDef { ppid: 0x12, symbol: "ATNP", description: "PNP Switch", parts: &[(9, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x12, symbol: "ATPR", description: "A/T R Switch", parts: &[(9, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x12, symbol: "ATPDRV", description: "DRIVE POSITION", parts: &[(9, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x12, symbol: "SCS", description: "SCS", parts: &[(9, 0x08)], converter: Some(CONV_TYPE_P), unit: "" },
    PatSignalDef { ppid: 0x12, symbol: "BKSW", description: "Brake Switch", parts: &[(9, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x12, symbol: "DIND", description: "D4/D5/D INDICATOR", parts: &[(9, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x12, symbol: "PB", description: "MAP Sensor", parts: &[(10, 0xFF)], converter: Some(CONV_VOLT_5_255), unit: "V" },
    PatSignalDef { ppid: 0x12, symbol: "MAP", description: "MAP Sensor", parts: &[(11, 0xFF)], converter: Some(CONV_MAP_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x12, symbol: "PA", description: "Baro Sensor", parts: &[(12, 0xFF)], converter: Some(CONV_PA_V), unit: "V" },
    PatSignalDef { ppid: 0x12, symbol: "BARO", description: "Baro Sensor", parts: &[(13, 0xFF)], converter: Some(CONV_BARO_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x12, symbol: "NEW", description: "ENGINE SPEED2", parts: &[(14, 0xFF), (15, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x12, symbol: "Nc", description: "COUNTERSHAFT SPEED (rpm)", parts: &[(16, 0xFF), (17, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x12, symbol: "NM", description: "MAINSHAFT SPEED (rpm)", parts: &[(18, 0xFF), (19, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
];

/// PPID 0x24 layout from HDS PAT `tblPids` rows 37452..37475 (`freeze=0`, linked to EAT-P022/EAT-P023, not EAT-P018):
/// the nine signal-linked fields (C.P.C. solenoid currents, VSP, SHA/SHB). The table also has 15 overlapping or
/// unlinked rows (`IACTDR`, `IACTCPC` x2, `IACTDN`, `SHA` at offset 3, `SHO/P`, `VEL(H)/(L)`, `VLVEL`, `VLVABS`,
/// `VLVABRSL`, `VLVABSRR`, `PDNAD`, `PDN(H)/(L)`) with no `tblSignal` links, so they are omitted; decoded unverified.
pub const PAT_24_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x24, symbol: "ICMDA", description: "A/T C.P.C. SOL VLV. A COMMAND", parts: &[(0, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x24, symbol: "IACTA", description: "A/T C.P.C. SOL VLV. A ACTUAL", parts: &[(1, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x24, symbol: "ICMDB", description: "A/T C.P.C. SOL VLV. B COMMAND", parts: &[(2, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x24, symbol: "IACTB", description: "A/T C.P.C. SOL VLV. B ACTUAL", parts: &[(3, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x24, symbol: "ICMDC", description: "A/T C.P.C. SOL VLV. C COMMAND", parts: &[(4, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x24, symbol: "IACTC", description: "A/T C.P.C. SOL VLV. C ACTUAL", parts: &[(5, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x24, symbol: "VSP", description: "VEHICLE SPEED", parts: &[(6, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x24, symbol: "SHA", description: "A/T SHIFT SOL VLV. A", parts: &[(7, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x24, symbol: "SHB", description: "A/T SHIFT SOL VLV. B", parts: &[(7, 0x02)], converter: Some(CONV_BOOL), unit: "" },
];

/// PPID 0x60 layout from HDS PAT `tblPids` rows 37489..37507 (`freeze=1` unlinked duplicate of the `freeze=0`
/// EAT-P022/EAT-P023-linked `0x10` table; not linked to EAT-P018).
/// Carries the transmission-speed candidates VNC (output/countershaft, km/h) and VNM (input/mainshaft, km/h), shift
/// control SO and drive/neutral/reverse positions ATPDRV/ATNP/ATPR.
pub const PAT_60_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x60, symbol: "NEB", description: "ENGINE SPEED", parts: &[(0, 0xFF)], converter: Some(CONV_RPM_50), unit: "RPM" },
    PatSignalDef { ppid: 0x60, symbol: "VNC", description: "COUNTERSHAFT SPEED", parts: &[(1, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x60, symbol: "VNM", description: "MAINSHAFT SPEED", parts: &[(2, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x60, symbol: "TH", description: "TP Sensor", parts: &[(3, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0x60, symbol: "THDEG", description: "TP Sensor", parts: &[(4, 0xFF)], converter: Some(CONV_HALF_DEG), unit: "deg" },
    PatSignalDef { ppid: 0x60, symbol: "TW", description: "ECT SENSOR", parts: &[(5, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0x60, symbol: "ECT", description: "ECT SENSOR", parts: &[(6, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
    PatSignalDef { ppid: 0x60, symbol: "VBSOL", description: "SOL SUPPLY", parts: &[(7, 0xFF)], converter: Some(CONV_SOLTAGE), unit: "V" },
    PatSignalDef { ppid: 0x60, symbol: "SO", description: "SHIFT CONTROL", parts: &[(8, 0xFF)], converter: Some(CONV_SHIFT_STATE), unit: "" },
    PatSignalDef { ppid: 0x60, symbol: "ATNP", description: "PNP Switch", parts: &[(9, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x60, symbol: "ATPR", description: "A/T R Switch", parts: &[(9, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x60, symbol: "ATPDRV", description: "DRIVE POSITION", parts: &[(9, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x60, symbol: "SCS", description: "SCS", parts: &[(9, 0x08)], converter: Some(CONV_TYPE_P), unit: "" },
    PatSignalDef { ppid: 0x60, symbol: "BKSW", description: "Brake Switch", parts: &[(9, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x60, symbol: "DIND", description: "D4/D5/D INDICATOR", parts: &[(9, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x60, symbol: "PB", description: "MAP Sensor", parts: &[(10, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0x60, symbol: "MAP", description: "MAP Sensor", parts: &[(11, 0xFF)], converter: Some(CONV_MAP_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x60, symbol: "PA", description: "Baro Sensor", parts: &[(12, 0xFF)], converter: Some(CONV_PA_V), unit: "V" },
    PatSignalDef { ppid: 0x60, symbol: "BARO", description: "Baro Sensor", parts: &[(13, 0xFF)], converter: Some(CONV_BARO_KPA), unit: "kPa" },
];

/// PPID 0x61 layout from HDS PAT `tblPids` rows 37508..37535 (`freeze=1` unlinked duplicate of `freeze=0` `0x11`):
/// replaces `0x60`'s `TH`/`THDEG` with `ABSTH`/`RELTH` and adds two-byte `NEW`/`Nc`/`NM` speeds and `APS`/`APS1AD`/`APS2AD`.
pub const PAT_61_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x61, symbol: "NEB", description: "ENGINE SPEED", parts: &[(0, 0xFF)], converter: Some(CONV_RPM_50), unit: "RPM" },
    PatSignalDef { ppid: 0x61, symbol: "VNC", description: "COUNTERSHAFT SPEED", parts: &[(1, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x61, symbol: "VNM", description: "MAINSHAFT SPEED", parts: &[(2, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x61, symbol: "ABSTH", description: "TP Sensor", parts: &[(3, 0xFF)], converter: Some(CONV_PERCENT_255), unit: "%" },
    PatSignalDef { ppid: 0x61, symbol: "RELTH", description: "RELATIVE TP SENSOR", parts: &[(4, 0xFF)], converter: Some(CONV_DEG_255), unit: "deg" },
    PatSignalDef { ppid: 0x61, symbol: "TW", description: "ECT SENSOR", parts: &[(5, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0x61, symbol: "ECT", description: "ECT SENSOR", parts: &[(6, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
    PatSignalDef { ppid: 0x61, symbol: "VBSOL", description: "SOL SUPPLY", parts: &[(7, 0xFF)], converter: Some(CONV_SOLTAGE), unit: "V" },
    PatSignalDef { ppid: 0x61, symbol: "SO", description: "SHIFT CONTROL", parts: &[(8, 0xFF)], converter: Some(CONV_SHIFT_STATE), unit: "" },
    PatSignalDef { ppid: 0x61, symbol: "ATNP", description: "PNP Switch", parts: &[(9, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x61, symbol: "ATPR", description: "A/T R Switch", parts: &[(9, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x61, symbol: "ATPDRV", description: "DRIVE POSITION", parts: &[(9, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x61, symbol: "SCS", description: "SCS", parts: &[(9, 0x08)], converter: Some(CONV_TYPE_P), unit: "" },
    PatSignalDef { ppid: 0x61, symbol: "BKSW", description: "Brake Switch", parts: &[(9, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x61, symbol: "DIND", description: "D4/D5/D INDICATOR", parts: &[(9, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x61, symbol: "PB", description: "MAP Sensor", parts: &[(10, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0x61, symbol: "MAP", description: "MAP Sensor", parts: &[(11, 0xFF)], converter: Some(CONV_MAP_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x61, symbol: "PA", description: "Baro Sensor", parts: &[(12, 0xFF)], converter: Some(CONV_PA_V), unit: "V" },
    PatSignalDef { ppid: 0x61, symbol: "BARO", description: "Baro Sensor", parts: &[(13, 0xFF)], converter: Some(CONV_BARO_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x61, symbol: "NEW", description: "ENGINE SPEED2", parts: &[(14, 0xFF), (15, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x61, symbol: "Nc", description: "COUNTERSHAFT SPEED (rpm)", parts: &[(16, 0xFF), (17, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x61, symbol: "NM", description: "MAINSHAFT SPEED (rpm)", parts: &[(18, 0xFF), (19, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x61, symbol: "APS", description: "APP SENSOR", parts: &[(20, 0xFF)], converter: Some(CONV_HALF_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0x61, symbol: "APS1AD", description: "APP SENSOR A (V)", parts: &[(21, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0x61, symbol: "APS2AD", description: "APP SENSOR B (V)", parts: &[(22, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
];

/// PPID 0x62 layout from HDS PAT `tblPids` rows 37536..37560 (`freeze=1` unlinked duplicate of `freeze=0` `0x12`):
/// `0x61` without `APS`/`APS1AD`/`APS2AD`.
pub const PAT_62_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x62, symbol: "NEB", description: "ENGINE SPEED", parts: &[(0, 0xFF)], converter: Some(CONV_RPM_50), unit: "RPM" },
    PatSignalDef { ppid: 0x62, symbol: "VNC", description: "COUNTERSHAFT SPEED", parts: &[(1, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x62, symbol: "VNM", description: "MAINSHAFT SPEED", parts: &[(2, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x62, symbol: "ABSTH", description: "TP Sensor", parts: &[(3, 0xFF)], converter: Some(CONV_PERCENT_255), unit: "%" },
    PatSignalDef { ppid: 0x62, symbol: "RELTH", description: "RELATIVE TP SENSOR", parts: &[(4, 0xFF)], converter: Some(CONV_DEG_255), unit: "deg" },
    PatSignalDef { ppid: 0x62, symbol: "TW", description: "ECT SENSOR", parts: &[(5, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0x62, symbol: "ECT", description: "ECT SENSOR", parts: &[(6, 0xFF)], converter: Some(CONV_TFT), unit: "degC" },
    PatSignalDef { ppid: 0x62, symbol: "VBSOL", description: "SOL SUPPLY", parts: &[(7, 0xFF)], converter: Some(CONV_SOLTAGE), unit: "V" },
    PatSignalDef { ppid: 0x62, symbol: "SO", description: "SHIFT CONTROL", parts: &[(8, 0xFF)], converter: Some(CONV_SHIFT_STATE), unit: "" },
    PatSignalDef { ppid: 0x62, symbol: "ATNP", description: "PNP Switch", parts: &[(9, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x62, symbol: "ATPR", description: "A/T R Switch", parts: &[(9, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x62, symbol: "ATPDRV", description: "DRIVE POSITION", parts: &[(9, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x62, symbol: "SCS", description: "SCS", parts: &[(9, 0x08)], converter: Some(CONV_TYPE_P), unit: "" },
    PatSignalDef { ppid: 0x62, symbol: "BKSW", description: "Brake Switch", parts: &[(9, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x62, symbol: "DIND", description: "D4/D5/D INDICATOR", parts: &[(9, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x62, symbol: "PB", description: "MAP Sensor", parts: &[(10, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0x62, symbol: "MAP", description: "MAP Sensor", parts: &[(11, 0xFF)], converter: Some(CONV_MAP_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x62, symbol: "PA", description: "Baro Sensor", parts: &[(12, 0xFF)], converter: Some(CONV_PA_V), unit: "V" },
    PatSignalDef { ppid: 0x62, symbol: "BARO", description: "Baro Sensor", parts: &[(13, 0xFF)], converter: Some(CONV_BARO_KPA), unit: "kPa" },
    PatSignalDef { ppid: 0x62, symbol: "NEW", description: "ENGINE SPEED2", parts: &[(14, 0xFF), (15, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x62, symbol: "Nc", description: "COUNTERSHAFT SPEED (rpm)", parts: &[(16, 0xFF), (17, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
    PatSignalDef { ppid: 0x62, symbol: "NM", description: "MAINSHAFT SPEED (rpm)", parts: &[(18, 0xFF), (19, 0xFF)], converter: Some(CONV_RPM_RAW), unit: "RPM" },
];

/// PPID 0x70 layout from HDS PAT `tblPids` rows 37561..37568 (`freeze=1` unlinked duplicate of `freeze=0` `0x20`):
/// CPC solenoid currents, VSP and shift solenoids SHA/SHB plus LCA (`A/T T.C.C. SOL VLV.`, torque converter clutch solenoid).
pub const PAT_70_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x70, symbol: "ICMDA", description: "A/T C.P.C. SOL VLV. A COMMAND", parts: &[(0, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x70, symbol: "IACTA", description: "A/T C.P.C. SOL VLV. A ACTUAL", parts: &[(1, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x70, symbol: "ICMDB", description: "A/T C.P.C. SOL VLV. B COMMAND", parts: &[(2, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x70, symbol: "IACTB", description: "A/T C.P.C. SOL VLV. B ACTUAL", parts: &[(3, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x70, symbol: "VSP", description: "VEHICLE SPEED", parts: &[(4, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x70, symbol: "SHA", description: "A/T SHIFT SOL VLV. A", parts: &[(5, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x70, symbol: "SHB", description: "A/T SHIFT SOL VLV. B", parts: &[(5, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x70, symbol: "LCA", description: "A/T T.C.C. SOL VLV.", parts: &[(5, 0x20)], converter: Some(CONV_BOOL), unit: "" },
];

/// PPID 0x74 layout from HDS PAT `tblPids` rows 37609..37617 (`freeze=1`, linked to no ECU): 0x70 plus ICMDC/IACTC,
/// VSP at offset 6 and SHA/SHB at offset 7; no direct shaft-speed or lock-up field.
pub const PAT_74_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0x74, symbol: "ICMDA", description: "A/T C.P.C. SOL VLV. A COMMAND", parts: &[(0, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x74, symbol: "IACTA", description: "A/T C.P.C. SOL VLV. A ACTUAL", parts: &[(1, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x74, symbol: "ICMDB", description: "A/T C.P.C. SOL VLV. B COMMAND", parts: &[(2, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x74, symbol: "IACTB", description: "A/T C.P.C. SOL VLV. B ACTUAL", parts: &[(3, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x74, symbol: "ICMDC", description: "A/T C.P.C. SOL VLV. C COMMAND", parts: &[(4, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x74, symbol: "IACTC", description: "A/T C.P.C. SOL VLV. C ACTUAL", parts: &[(5, 0xFF)], converter: Some(CONV_CURRENT), unit: "A" },
    PatSignalDef { ppid: 0x74, symbol: "VSP", description: "VEHICLE SPEED", parts: &[(6, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0x74, symbol: "SHA", description: "A/T SHIFT SOL VLV. A", parts: &[(7, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0x74, symbol: "SHB", description: "A/T SHIFT SOL VLV. B", parts: &[(7, 0x02)], converter: Some(CONV_BOOL), unit: "" },
];

/// PPID 0xB0 layout from HDS PAT `tblPids` rows 37631..37677 (47 fields: shift/gear/OD/snow/LED/indicator
/// switches, MAPS at offset 4, SLC/ACC at offset 5, pressure switches at offset 8; linked to many older EAT ECUs but
/// not EAT-P018; not probed yet).
pub const PAT_B0_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0xB0, symbol: "ATPNP", description: "A/T NP SWITCH", parts: &[(0, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPR_A", description: "ATPR_A", parts: &[(0, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPN", description: "A/T N SWITCH", parts: &[(0, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPD5", description: "A/T D5 SWITCH", parts: &[(0, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPD4", description: "A/T D4 SWITCH", parts: &[(0, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPD3", description: "A/T D3 SWITCH", parts: &[(0, 0x20)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATP2", description: "A/T 2 SWITCH", parts: &[(0, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATP1", description: "A/T 1 SWITCH", parts: &[(0, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPFWD", description: "FORWARD SWITCH", parts: &[(1, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPP", description: "A/T P SWITCH", parts: &[(1, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPRVS", description: "REVERSE SWITCH", parts: &[(1, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATPD", description: "A/T D SWITCH", parts: &[(1, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ODSW", description: "O/D SWITCH", parts: &[(2, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "D3SW", description: "D3 SWITCH", parts: &[(2, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "LHSW", description: "LOW (1st) HOLD SWITCH", parts: &[(2, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "SNOWSW", description: "SNOW MODE SWITCH", parts: &[(2, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ODIND", description: "O/D OFF INDICATOR", parts: &[(2, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "D3IND", description: "D3 INDICATOR", parts: &[(2, 0x20)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "LHIND", description: "LOW (1st) HOLD INDICATOR", parts: &[(2, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "SNOWIND", description: "SNOW MODE INDICATOR", parts: &[(2, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "SMODE", description: "SS MODE SWITCH", parts: &[(3, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "SUP", description: "UPSHIFT SWITCH", parts: &[(3, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "SDN", description: "DOWNSHIFT SWITCH", parts: &[(3, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "LEDA", description: "LEDA", parts: &[(3, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "LEDB", description: "LEDB", parts: &[(3, 0x20)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "LEDC", description: "LEDC", parts: &[(3, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "MIND", description: "MANUAL MODE INDICATOR", parts: &[(3, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "MAPS", description: "SHIFT MAP NUMBER", parts: &[(4, 0xFF)], converter: Some(CONV_IDENTITY), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "SLC", description: "SHIFT LOCK SOL", parts: &[(5, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ACC", description: "A/C Clutch", parts: &[(5, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDP", description: "P INDICATOR", parts: &[(6, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDR", description: "R INDICATOR", parts: &[(6, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDN", description: "N INDICATOR", parts: &[(6, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDD5", description: "D5 INDICATOR", parts: &[(6, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDD4", description: "D4 INDICATOR", parts: &[(6, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDD3", description: "D3 INDICATOR", parts: &[(6, 0x20)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATIND2", description: "2 INDICATOR", parts: &[(6, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATIND1", description: "1 INDICATOR", parts: &[(6, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "CRSSIGB", description: "CRUISE CONTROL", parts: &[(7, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "CRSSIGC", description: "DOWNSHIFT REQUEST 1", parts: &[(7, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "CRSSIGD", description: "DOWNSHIFT REQUEST 2", parts: &[(7, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "OP2SW", description: "2nd PRESSURE SWITCH", parts: &[(8, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "OP3SW", description: "3rd PRESSURE SWITCH", parts: &[(8, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "OP4SW", description: "4th PRESSURE SWITCH", parts: &[(8, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDD", description: "D INDICATOR", parts: &[(9, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDOD", description: "OD INDICATOR", parts: &[(9, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xB0, symbol: "ATINDD3M", description: "D3 INDICATOR", parts: &[(9, 0x20)], converter: Some(CONV_BOOL), unit: "" },
];

/// PPID 0xB7 layout from HDS PAT `tblPids` rows 38021..38053 (3 linked signals; linked to EAT-P044/EAT-P100/EAT-P101,
/// not EAT-P018; not probed yet): ATFP motor torque command/actual (`TQEOPCNT`/`TQEOPOUT`, converter 3260) and speed
/// (`NEOPOUT`, converter 2064; `signals.csv` has `<no units>` while `converters.csv` row 2064 `out_unit=100` is `RPM`,
/// `tblUnit[33]`). The 30 trailing `ST-#110-8`..`ST-#118-1` rows have no `tblSignal` links and are omitted.
pub const PAT_B7_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0xB7, symbol: "TQEOPCNT", description: "ATFP MOTOR TORQUE COMMAND", parts: &[(0, 0xFF)], converter: Some(CONV_TQEOP_EAT), unit: "N_m" },
    PatSignalDef { ppid: 0xB7, symbol: "TQEOPOUT", description: "ATFP MOTOR TORQUE ACTUAL", parts: &[(1, 0xFF)], converter: Some(CONV_TQEOP_EAT), unit: "N_m" },
    PatSignalDef { ppid: 0xB7, symbol: "NEOPOUT", description: "ATFP MOTOR SPEED", parts: &[(2, 0xFF)], converter: Some(CONV_NEOPOUT_EAT), unit: "RPM" },
];

/// PPID 0xC0 layout from HDS PAT `tblPids` rows 38054..38084 (`freeze=1`, 31 switch/indicator fields, including SLC/ACC
/// at offset 4 and pressure switches at offset 5; linked to no ECU; not probed yet).
pub const PAT_C0_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0xC0, symbol: "ATPNP", description: "A/T NP SWITCH", parts: &[(0, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATPN", description: "A/T N SWITCH", parts: &[(0, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATPD5", description: "A/T D5 SWITCH", parts: &[(0, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATPD4", description: "A/T D4 SWITCH", parts: &[(0, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATPD3", description: "A/T D3 SWITCH", parts: &[(0, 0x20)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATP2", description: "A/T 2 SWITCH", parts: &[(0, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATP1", description: "A/T 1 SWITCH", parts: &[(0, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATPFWD", description: "FORWARD SWITCH", parts: &[(1, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATPP", description: "A/T P SWITCH", parts: &[(1, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATPRVS", description: "REVERSE SWITCH", parts: &[(1, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ATPD", description: "A/T D SWITCH", parts: &[(1, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ODSW", description: "O/D SWITCH", parts: &[(2, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "D3SW", description: "D3 SWITCH", parts: &[(2, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "LHSW", description: "LOW (1st) HOLD SWITCH", parts: &[(2, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "SNOWSW", description: "SNOW MODE SWITCH", parts: &[(2, 0x08)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ODIND", description: "O/D OFF INDICATOR", parts: &[(2, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "D3IND", description: "D3 INDICATOR", parts: &[(2, 0x20)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "LHIND", description: "LOW (1st) HOLD INDICATOR", parts: &[(2, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "SNOWIND", description: "SNOW MODE INDICATOR", parts: &[(2, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "SMODE", description: "SS MODE SWITCH", parts: &[(3, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "SUP", description: "UPSHIFT SWITCH", parts: &[(3, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "SDN", description: "DOWNSHIFT SWITCH", parts: &[(3, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "LEDA", description: "LEDA", parts: &[(3, 0x10)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "LEDB", description: "LEDB", parts: &[(3, 0x20)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "LEDC", description: "LEDC", parts: &[(3, 0x40)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "MIND", description: "MANUAL MODE INDICATOR", parts: &[(3, 0x80)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "SLC", description: "SHIFT LOCK SOL", parts: &[(4, 0x01)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "ACC", description: "A/C Clutch", parts: &[(4, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "OP2SW", description: "2nd PRESSURE SWITCH", parts: &[(5, 0x02)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "OP3SW", description: "3rd PRESSURE SWITCH", parts: &[(5, 0x04)], converter: Some(CONV_BOOL), unit: "" },
    PatSignalDef { ppid: 0xC0, symbol: "OP4SW", description: "4th PRESSURE SWITCH", parts: &[(5, 0x08)], converter: Some(CONV_BOOL), unit: "" },
];


/// PPID 0xFE layout from HDS PAT `tblPids` rows 38156..38161 (linked to no ECU): DTC record header fields. With the
/// `0xFF` rows these 0xFE/0xFF tables hold 43 signals; 42 of them (all except `0xFF` offset 0 `DRINT` sampling
/// interval) are the symbols of PAT's `tblSnapshotPacket` rows 337/338 (`0000`/`0001`, size byte 0; 5 + 37 symbols),
/// so they look like snapshot/freeze-data packet definitions rather than live EAT-P018 PPIDs. PVT has its own
/// separate snapshot rows 424/425 (some shared names, different sets) and its own 0xFE/0xFF pid block
/// 42539..42571, not copies of these. The two odometer pid rows DRODOH/DRODOL share the DRODO signal and combine
/// big-endian (converter 2592).
pub const PAT_FE_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0xFE, symbol: "DRPCD1", description: "HONDA DTC : MAIN CODE", parts: &[(0, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xFE, symbol: "DRPCD2", description: "HONDA DTC : SUB CODE", parts: &[(1, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xFE, symbol: "DRODO", description: "Distance Traveled Since Battery Connected", parts: &[(7, 0xFF), (8, 0xFF)], converter: Some(CONV_ODOMTR_RAW), unit: "Km" },
    PatSignalDef { ppid: 0xFE, symbol: "DRMAPS", description: "SHIFT MAP NUMBER", parts: &[(11, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xFE, symbol: "DRTWAD", description: "ECT SENSOR", parts: &[(12, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
];

/// PPID 0xFF layout from HDS PAT `tblPids` rows 38162..38204 (linked to no ECU): a 15-byte freeze-data-style record
/// with countershaft/mainshaft speeds DRVNC/DRVNM (km/h), engine speed DRNEB, gear ratio DRGR (high/low bytes at 8/9,
/// no converter), ETR DRETR, T/C clutch solenoid DRLC, shift solenoids DRSH-A..E, DRSHIFTLOCK, switches and sensors.
/// With the `0xFE` rows these 0xFE/0xFF tables hold 43 signals; the 42 symbols of PAT's `tblSnapshotPacket` rows
/// 337/338 (`0000`/`0001`, size byte 0; 5 + 37 symbols) are all of them except offset 0 `DRINT` (SAMPLING INTERVAL).
/// PVT has its own separate snapshot rows 424/425 (some shared names, different sets) and its own 0xFE/0xFF pid
/// block 42539..42571, not copies of these, so the block looks like snapshot/freeze-data packet definitions rather
/// than live EAT-P018 PPIDs. Four extra pids rows
/// at offsets 1/2/4/5 (QLSDFTON/QLSDFTOF/QLSDETRF/DFTERRCD) have no signal link and overlap, so they are not decoded
/// here.
pub const PAT_FF_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0xFF, symbol: "DRINT", description: "SAMPLING INTERVAL", parts: &[(0, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0xFF, symbol: "DRVNC", description: "COUNTERSHAFT SPEED", parts: &[(1, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0xFF, symbol: "DRVNM", description: "MAINSHAFT SPEED", parts: &[(2, 0xFF)], converter: Some(CONV_SPEED), unit: "km/h" },
    PatSignalDef { ppid: 0xFF, symbol: "DRTH", description: "TP Sensor", parts: &[(3, 0xFF)], converter: Some(CONV_PERCENT_240), unit: "%" },
    PatSignalDef { ppid: 0xFF, symbol: "DRNEB", description: "ENGINE SPEED", parts: &[(4, 0xFF)], converter: Some(CONV_RPM_50), unit: "RPM" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATP1", description: "A/T 1 SWITCH", parts: &[(5, 0x01)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATP2", description: "A/T 2 SWITCH", parts: &[(5, 0x02)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATPD3", description: "A/T D3 SWITCH", parts: &[(5, 0x04)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATPD4", description: "A/T D4 SWITCH", parts: &[(5, 0x08)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATPD", description: "A/T D SWITCH", parts: &[(5, 0x10)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATPN", description: "A/T N SWITCH", parts: &[(5, 0x20)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATPR", description: "A/T R Switch", parts: &[(5, 0x40)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATPP", description: "A/T P SWITCH", parts: &[(5, 0x80)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATPFWD", description: "FORWARD SWITCH", parts: &[(6, 0x01)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRTMODE", description: "SS MODE SWITCH", parts: &[(6, 0x02)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSDN", description: "DOWNSHIFT SWITCH", parts: &[(6, 0x04)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSUP", description: "UPSHIFT SWITCH", parts: &[(6, 0x08)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATPRVS", description: "REVERSE SWITCH", parts: &[(6, 0x10)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSNOWSW", description: "SNOW MODE SWITCH", parts: &[(6, 0x20)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRLHSW", description: "LOW (1st) HOLD SWITCH", parts: &[(6, 0x40)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRVBSL", description: "SOL SUPPLY", parts: &[(7, 0xFF)], converter: Some(CONV_SOLTAGE), unit: "V" },
    PatSignalDef { ppid: 0xFF, symbol: "DRGR", description: "GEAR RATIO", parts: &[(8, 0xFF), (9, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRETR", description: "ETR", parts: &[(10, 0xFF)], converter: Some(CONV_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0xFF, symbol: "DRLC", description: "A/T T.C.C. SOL VLV.", parts: &[(11, 0x01)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSH-A", description: "A/T SHIFT SOL VLV. A", parts: &[(11, 0x02)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSH-B", description: "A/T SHIFT SOL VLV. B", parts: &[(11, 0x04)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSH-C", description: "A/T SHIFT SOL VLV. C", parts: &[(11, 0x08)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSH-D", description: "A/T SHIFT SOL VLV. D", parts: &[(11, 0x10)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSH-E", description: "A/T SHIFT SOL VLV. E", parts: &[(11, 0x20)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRSHIFTLOCK", description: "SHIFT LOCK SOL", parts: &[(11, 0x80)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DROP2", description: "2nd PRESSURE SWITCH", parts: &[(12, 0x01)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DROP3", description: "3rd PRESSURE SWITCH", parts: &[(12, 0x02)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DROP4", description: "4th PRESSURE SWITCH", parts: &[(12, 0x04)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRBSIS", description: "Brake Switch", parts: &[(12, 0x08)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRATF", description: "A/T TEMP INDICATOR", parts: &[(12, 0x40)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRD-IND", description: "D INDICATOR", parts: &[(12, 0x80)], converter: Some(CONV_OFF_ON), unit: "" },
    PatSignalDef { ppid: 0xFF, symbol: "DRTATF", description: "ATF TEMP SENSOR", parts: &[(13, 0xFF)], converter: Some(CONV_VOLT_5_256), unit: "V" },
    PatSignalDef { ppid: 0xFF, symbol: "DRAP", description: "APP SENSOR", parts: &[(14, 0x40)], converter: Some(CONV_PERCENT_240), unit: "%" },
];

/// PPID 0xE2 layout from HDS PAT `tblPids` rows 38145..38155 (linked to no ECU in `tblEcuSignalXRef`).
pub const PAT_E2_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0xE2, symbol: "ETR_B", description: "ETR", parts: &[(0, 0xFF)], converter: Some(CONV_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0xE2, symbol: "ECL_B", description: "ECL_B", parts: &[(1, 0xFF)], converter: Some(CONV_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0xE2, symbol: "THP_B", description: "THP_B", parts: &[(2, 0xFF)], converter: Some(CONV_HALF_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0xE2, symbol: "LCFNMT_B", description: "LCFNMT_B", parts: &[(3, 0x01)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE2, symbol: "SHFCKI_B", description: "SHFCKI_B", parts: &[(3, 0x02)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE2, symbol: "NPS1JF_B", description: "NPS1JF_B", parts: &[(3, 0x04)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE2, symbol: "OK70B_B", description: "OK70B_B", parts: &[(4, 0x01)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE2, symbol: "OKAT40_B", description: "OKAT40_B", parts: &[(4, 0x02)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE2, symbol: "RNP1JF_B", description: "RNP1JF_B", parts: &[(5, 0x01)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE2, symbol: "GRATIO_B", description: "AT GEAR RATIO", parts: &[(6, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE2, symbol: "APAT_B", description: "APAT_B", parts: &[(7, 0xFF)], converter: None, unit: "" },
];

/// PPID 0xE0 layout from HDS PAT `tblPids` rows 38124..38136 (12 signal-linked fields; only used if a non-empty payload
/// is ever seen). Row 38135 (`HJSPNSTP`, offset 8 bit `0x01`) has no `tblSignal` link and overlaps `FCCOMAT`, so it is
/// omitted.
pub const PAT_E0_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0xE0, symbol: "ETR", description: "ETR", parts: &[(0, 0xFF)], converter: Some(CONV_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0xE0, symbol: "ECL", description: "ECL", parts: &[(1, 0xFF)], converter: Some(CONV_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0xE0, symbol: "THP", description: "THP", parts: &[(2, 0xFF)], converter: Some(CONV_HALF_PERCENT), unit: "%" },
    PatSignalDef { ppid: 0xE0, symbol: "SFTCOMAT", description: "SFTCOMAT", parts: &[(3, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE0, symbol: "LCFUNCMOT", description: "LCFUNCMOT", parts: &[(4, 0x01)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE0, symbol: "SHFCHKI", description: "SHFCHKI", parts: &[(4, 0x02)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE0, symbol: "NOPOS1JF", description: "NOPOS1JF", parts: &[(4, 0x04)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE0, symbol: "OK70B", description: "OK70B", parts: &[(5, 0x01)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE0, symbol: "OKAT40", description: "OKAT40", parts: &[(5, 0x02)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE0, symbol: "RNOP1JF", description: "RNOP1JF", parts: &[(6, 0x01)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE0, symbol: "GRATIO", description: "AT GEAR RATIO", parts: &[(7, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE0, symbol: "FCCOMAT", description: "FCCOMAT", parts: &[(8, 0xFF)], converter: None, unit: "" },
];

/// PPID 0xE1 layout from HDS PAT `tblPids` rows 38137..38144 (7 linked signals, linked to no ECU): DFT monitor
/// status/pressure/error/result bytes. Row 38140 (`QLSDETRN` duplicate) has no `tblSignalPidXref` link and is omitted.
/// HC38/HC39 returned 10 bytes with these seven fields zero and unmapped bytes 8/9 equal to B6 `ODOMTR_B` (masked in
/// the public CSV).
pub const PAT_E1_SIGNALS: &[PatSignalDef] = &[
    PatSignalDef { ppid: 0xE1, symbol: "DFTMON", description: "DFTMON", parts: &[(0, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE1, symbol: "QLSDFTON", description: "QLSDFTON", parts: &[(1, 0xFF)], converter: Some(CONV_EAT_KGF), unit: "kgf/cm2" },
    PatSignalDef { ppid: 0xE1, symbol: "QLSDFTOF", description: "QLSDFTOF", parts: &[(2, 0xFF)], converter: Some(CONV_EAT_KGF), unit: "kgf/cm2" },
    PatSignalDef { ppid: 0xE1, symbol: "QLSDETRN", description: "QLSDETRN", parts: &[(3, 0xFF)], converter: Some(CONV_EAT_KGF), unit: "kgf/cm2" },
    PatSignalDef { ppid: 0xE1, symbol: "QLSDETRF", description: "QLSDETRF", parts: &[(4, 0xFF)], converter: Some(CONV_EAT_KGF), unit: "kgf/cm2" },
    PatSignalDef { ppid: 0xE1, symbol: "DFTERRCD", description: "DFTERRCD", parts: &[(5, 0xFF)], converter: None, unit: "" },
    PatSignalDef { ppid: 0xE1, symbol: "DFTRSLT", description: "DFTRSLT", parts: &[(6, 0xFF)], converter: None, unit: "" },
];

/// Build the read-only INFO71 request for `ppid`: `45 05 71 <ppid> <checksum>`.
pub fn info71_request(ppid: u8) -> Vec<u8> {
    diagh::build(INFOREAD, &[INFO71, ppid]).expect("a five-byte PAT request always fits a DIAG-H frame")
}

/// Build the read-only INFO72 request `45 07 72 <ppid> <psn> <num_bytes> <checksum>`.
pub fn info72_request(ppid: u8, psn: u8, num_bytes: u8) -> Vec<u8> {
    diagh::build(INFOREAD, &[INFO72, ppid, psn, num_bytes]).expect("a seven-byte PAT request always fits a DIAG-H frame")
}

/// One positive PAT INFO71 reply after framing and header checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatReply {
    pub ppid: u8,
    pub payload: Vec<u8>,
}

impl PatReply {
    /// The reply as it appeared on the line (`05 <len> 71 <ppid> <payload> <sum>`).
    pub fn frame(&self) -> Result<Vec<u8>, DiagHError> {
        let mut data = vec![INFO71, self.ppid];
        data.extend_from_slice(&self.payload);
        diagh::build(POSITIVE, &data)
    }
}

/// Parse one PAT INFO71 reply. Rejects bad framing/checksums, any command other than observed positive `0x05`,
/// a non-INFO71 reply, and (when `expected_ppid` is given) a reply for another PPID. Empty payloads are valid.
pub fn parse_info71_reply(msg: &[u8], expected_ppid: Option<u8>) -> Result<PatReply, DiagHError> {
    let (command, data) = diagh::parse(msg)?;
    if command != POSITIVE {
        return Err(DiagHError::Error(format!(
            "PAT reply command 0x{command:02X} is not the observed positive reply 0x{POSITIVE:02X}: {}",
            hex_spaced_upper(msg)
        )));
    }
    if data.len() < 2 || data[0] != INFO71 {
        return Err(DiagHError::Error(format!(
            "not a PAT INFO71 reply (expected data 71 <ppid> ...): {}",
            hex_spaced_upper(msg)
        )));
    }
    let ppid = data[1];
    if let Some(want) = expected_ppid {
        if ppid != want {
            return Err(DiagHError::Error(format!(
                "PAT reply is for PPID 0x{ppid:02X}, expected 0x{want:02X}: {}",
                hex_spaced_upper(msg)
            )));
        }
    }
    Ok(PatReply { ppid, payload: data[2..].to_vec() })
}

/// One positive PAT INFO72 reply after framing and header checks. The reply echoes the requested PPID and PSN, then
/// carries the requested bytes (`num_bytes` in the request; empty payloads are valid replies).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pat72Reply {
    pub ppid: u8,
    pub psn: u8,
    pub payload: Vec<u8>,
}

impl Pat72Reply {
    /// The reply as it appeared on the line (`05 <len> 72 <ppid> <psn> <payload...> <sum>`).
    pub fn frame(&self) -> Result<Vec<u8>, DiagHError> {
        let mut data = vec![INFO72, self.ppid, self.psn];
        data.extend_from_slice(&self.payload);
        diagh::build(POSITIVE, &data)
    }

    /// The ECU ID as upper-case hex digits when this is the PPID 0x00 / PSN 0x00 reply that starts with the 5-byte
    /// A/T ID (`28 03 01 01 00` on the issue #20 car; the initial trace's `72 00 00 05` and `72 00 00 16` both do).
    pub fn ecu_id(&self) -> Option<String> {
        if self.ppid != 0x00 || self.psn != 0x00 || self.payload.len() < 5 {
            return None;
        }
        Some(self.payload[..5].iter().map(|b| format!("{b:02X}")).collect())
    }
}

/// Parse one PAT INFO72 reply. Rejects bad framing/checksums, any command other than observed positive `0x05`, a
/// non-INFO72 reply, and (when `expected` is given) a reply for another PPID/PSN pair. Empty payloads are valid.
pub fn parse_info72_reply(msg: &[u8], expected: Option<(u8, u8)>) -> Result<Pat72Reply, DiagHError> {
    let (command, data) = diagh::parse(msg)?;
    if command != POSITIVE {
        return Err(DiagHError::Error(format!(
            "PAT INFO72 reply command 0x{command:02X} is not the observed positive reply 0x{POSITIVE:02X}: {}",
            hex_spaced_upper(msg)
        )));
    }
    if data.len() < 3 || data[0] != INFO72 {
        return Err(DiagHError::Error(format!(
            "not a PAT INFO72 reply (expected data 72 <ppid> <psn> ...): {}",
            hex_spaced_upper(msg)
        )));
    }
    let (ppid, psn) = (data[1], data[2]);
    if let Some((want_ppid, want_psn)) = expected {
        if ppid != want_ppid || psn != want_psn {
            return Err(DiagHError::Error(format!(
                "PAT INFO72 reply is for PPID 0x{ppid:02X} PSN 0x{psn:02X}, expected PPID 0x{want_ppid:02X} PSN 0x{want_psn:02X}: {}",
                hex_spaced_upper(msg)
            )));
        }
    }
    Ok(Pat72Reply { ppid, psn, payload: data[3..].to_vec() })
}

pub fn pat_profile() -> &'static diagh::Profile {
    diagh::profile(ROW).expect("PAT profile row 133 is listed in diagh::PROFILES")
}

/// Read-only PAT client over a DIAG-H link: wake, INFO71 reads by PPID, stop. It never builds clear or write frames.
pub struct PatClient<L: DiagHLink> {
    pub link: L,
    pub p2: f64,
}

impl<L: DiagHLink> PatClient<L> {
    pub fn new(link: L) -> PatClient<L> {
        PatClient { link, p2: 0.5 }
    }

    /// Send HDS row 133's five wake-up messages; returns every reply it receives (test doubles may answer only PAT).
    pub fn wake(&mut self) -> Result<Vec<(u8, Vec<u8>)>, DiagHError> {
        let p = pat_profile();
        let mut out = vec![];
        for m in diagh::split(p.wake)? {
            self.link.send(&m)?;
            if let Some(r) = self.link.recv(self.p2)? {
                out.push(diagh::parse(&r)?);
            }
        }
        Ok(out)
    }

    /// Send `45 05 71 <ppid> <sum>` and parse the reply. Echo-only silence is `DiagHError::NoResponse`.
    pub fn read_ppid(&mut self, ppid: u8, timeout: Option<f64>) -> Result<PatReply, DiagHError> {
        let req = info71_request(ppid);
        self.link.send(&req)?;
        match self.link.recv(timeout.filter(|t| *t != 0.0).unwrap_or(self.p2))? {
            None => Err(DiagHError::NoResponse(format!("no PAT reply to PPID 0x{ppid:02X}"))),
            Some(r) => parse_info71_reply(&r, Some(ppid)),
        }
    }

    /// Send `45 07 72 <ppid> <psn> <num_bytes> <sum>` and parse the reply. Echo-only silence is
    /// `DiagHError::NoResponse`.
    pub fn read_ppid_psn(&mut self, ppid: u8, psn: u8, num_bytes: u8, timeout: Option<f64>) -> Result<Pat72Reply, DiagHError> {
        let req = info72_request(ppid, psn, num_bytes);
        self.link.send(&req)?;
        match self.link.recv(timeout.filter(|t| *t != 0.0).unwrap_or(self.p2))? {
            None => Err(DiagHError::NoResponse(format!("no PAT reply to INFO72 PPID 0x{ppid:02X} PSN 0x{psn:02X}"))),
            Some(r) => parse_info72_reply(&r, Some((ppid, psn))),
        }
    }

    /// Send HDS row 133's keep-awake (`45 05 71 00 45`, the same read as PPID 0x00) and require a PAT reply.
    pub fn keep_awake(&mut self) -> Result<(), DiagHError> {
        let p = pat_profile();
        self.link.send(p.keep_awake)?;
        match self.link.recv(self.p2)? {
            Some(r) => {
                diagh::parse(&r)?;
                Ok(())
            }
            None => Err(DiagHError::NoResponse("no PAT reply to keep-awake".into())),
        }
    }

    /// Send HDS row 133's stop message (`2E 04 F1 DD`) and wait for any reply, ignoring its contents.
    pub fn stop(&mut self) -> Result<(), DiagHError> {
        let p = pat_profile();
        self.link.send(p.stop)?;
        let _ = self.link.recv(self.p2)?;
        Ok(())
    }
}

/// How far a decoded PAT field or packet is established.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatConfidence {
    /// PPID 0x00, the ECU ID.
    Identify,
    /// Linked to EAT-P018 (`28030*0100`) by HDS `tblEcuSignalXRef`.
    HdsLinked,
    /// HDS PAT layout not linked to EAT-P018, but the field tracks ATF temperature in the Element thermal captures.
    ThermalObserved,
    /// HDS table or captured bytes without an EAT-P018/independent confirmation: do not use as a verified vehicle value.
    Unverified,
    /// The ECU returned a valid empty INFO71 reply.
    Empty,
    /// No HDS PAT table for this PPID; payload shown raw only.
    Unknown,
}

impl PatConfidence {
    pub fn as_str(self) -> &'static str {
        match self {
            PatConfidence::Identify => "identify",
            PatConfidence::HdsLinked => "hds_eat_p018",
            PatConfidence::ThermalObserved => "observed_thermal",
            PatConfidence::Unverified => "unverified",
            PatConfidence::Empty => "empty",
            PatConfidence::Unknown => "unknown",
        }
    }
}

/// One decoded field of a PAT payload.
#[derive(Debug, Clone, PartialEq)]
pub struct PatField {
    pub ppid: u8,
    pub offset: usize,
    pub mask: u32,
    pub symbol: &'static str,
    pub description: &'static str,
    pub raw: Option<u64>,
    pub value: Option<f64>,
    pub text: Option<&'static str>,
    pub unit: &'static str,
    pub confidence: PatConfidence,
    pub error: Option<&'static str>,
}

impl PatField {
    pub fn display(&self) -> String {
        if let Some(e) = self.error {
            return e.to_string();
        }
        if let Some(t) = self.text {
            return t.to_string();
        }
        let Some(v) = self.value else { return "---".into() };
        let s = if v.fract() == 0.0 {
            format!("{v:.0}")
        } else {
            format!("{v:.3}").trim_end_matches('0').trim_end_matches('.').to_string()
        };
        if self.unit.is_empty() || self.unit == "<no units>" {
            s
        } else {
            format!("{s} {}", self.unit)
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "offset": self.offset,
            "mask": format!("0x{:02X}", self.mask),
            "symbol": self.symbol,
            "description": self.description,
            "raw": self.raw,
            "value": self.value,
            "text": self.text,
            "unit": self.unit,
            "confidence": self.confidence.as_str(),
            "display": self.display(),
            "error": self.error,
        })
    }
}

/// The six selector positions EAT-P018 names on PPID 0xB5: gear, position switch, position indicator.
const EAT_P018_GEARS: &[(&str, &str, &str)] = &[
    ("P", "ATPP_B", "ATINDP_B"),
    ("R", "ATPRVS_B", "ATINDR_B"),
    ("N", "ATPN_B", "ATINDN_B"),
    ("D", "ATPD_B", "ATINDD_B"),
    ("2", "ATP2_B", "ATIND2_B"),
    ("1", "ATP1_B", "ATIND1_B"),
];

/// Derived selector view of EAT-P018 PPID 0xB5. The bits are HDS-linked (`tblEcuSignalXRef` row 12083); the P/R/N/D/2/1
/// switch and indicator names define the mapping, and the issue #20 Element selector sweep (8 sessions, two samples
/// per position, P -> R -> N -> D -> D with O/D OFF -> 2 -> 1 -> P) matched all 16 B5 replies. `od_indicator_on` is the
/// HDS `AINDOD_B` (O/D indicator) bit, set in the two D-OFF samples. This is the selector position, not proof of the
/// actually engaged gear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatGear {
    pub selector_switches_on: Vec<&'static str>,
    pub selector_indicators_on: Vec<&'static str>,
    pub selector: Option<&'static str>,
    pub indicator: Option<&'static str>,
    pub agrees: bool,
    pub od_indicator_on: Option<bool>,
}

impl PatGear {
    pub fn display(&self) -> String {
        let sw = if self.selector_switches_on.is_empty() {
            "none".to_string()
        } else {
            self.selector_switches_on.join(", ")
        };
        let ind = if self.selector_indicators_on.is_empty() {
            "none".to_string()
        } else {
            self.selector_indicators_on.join(", ")
        };
        let od = if self.od_indicator_on == Some(true) { "; O/D indicator AINDOD_B ON" } else { "" };
        match (self.selector, self.indicator) {
            (Some(s), Some(i)) if s == i => format!("{s} (selector switch {sw} ON, {s} indicator {ind} ON{od})"),
            (Some(s), Some(i)) => format!("{s}? (selector switch {sw} ON, indicator {i} {ind} ON{od})"),
            (Some(s), None) => format!("{s}? (selector switch {sw} ON, no single selector indicator ON: {ind}{od})"),
            (None, _) => format!("unclear (selector switches ON: {sw}; indicators ON: {ind}{od})"),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "selector": self.selector,
            "indicator": self.indicator,
            "agrees": self.agrees,
            "selector_switches_on": self.selector_switches_on,
            "selector_indicators_on": self.selector_indicators_on,
            "od_indicator_on": self.od_indicator_on,
            "note": "derived from HDS EAT-P018 P/R/N/D/2/1 switch and indicator names; selector sweep captured on the issue #20 Element (D with O/D OFF sets AINDOD_B)",
        })
    }
}

/// Decoded view of one PAT PPID reply.
#[derive(Debug, Clone, PartialEq)]
pub struct PatPacket {
    pub ppid: u8,
    pub payload: Vec<u8>,
    pub confidence: PatConfidence,
    pub note: &'static str,
    pub fields: Vec<PatField>,
}

impl PatPacket {
    pub fn field(&self, symbol: &str) -> Option<&PatField> {
        self.fields.iter().find(|f| f.symbol == symbol)
    }

    /// The ECU ID as upper-case hex digits for PPID 0x00 (e.g. `2803010100`), else None.
    pub fn ecu_id(&self) -> Option<String> {
        if self.ppid != 0x00 || self.payload.len() != 5 {
            return None;
        }
        Some(self.payload.iter().map(|b| format!("{b:02X}")).collect())
    }

    /// ATF temperature only for PPID 0x21, whose offset 9 tracked temperature in the Element thermal captures.
    /// PPID 0x71 stays static and deliberately returns None.
    pub fn atf_temperature_c(&self) -> Option<f64> {
        (self.ppid == 0x21)
            .then(|| self.field("TFT"))
            .flatten()
            .filter(|f| f.confidence == PatConfidence::ThermalObserved)
            .and_then(|f| f.value)
    }

    /// ATF sensor voltage only for PPID 0x21 (offset 8), matching `atf_temperature_c`.
    pub fn atf_voltage_v(&self) -> Option<f64> {
        (self.ppid == 0x21)
            .then(|| self.field("TATF"))
            .flatten()
            .filter(|f| f.confidence == PatConfidence::ThermalObserved)
            .and_then(|f| f.value)
    }

    /// PPID 0x21's HDS-table VSP field (offset 6, km/h). Its layout is shared with EAT-P022 and unverified on
    /// EAT-P018; VSP and 0x12's VNC/VNM/Nc stayed 0 in every issue #20 capture (all stationary), so there is no
    /// moving-car check of this field yet.
    pub fn vehicle_speed_kmh(&self) -> Option<f64> {
        (self.ppid == 0x21).then(|| self.field("VSP")).flatten().and_then(|f| f.value)
    }

    /// One-line summary of the unverified 0x10..=0x12 and 0x60..=0x62 transmission fields when present: VNC/VNM km/h
    /// speeds, two-byte Nc/NM RPM speeds, shift state SO and drive position ATPDRV.
    pub fn transmission_summary(&self) -> Option<String> {
        if !matches!(self.ppid, 0x10..=0x12 | 0x60..=0x62) || self.confidence != PatConfidence::Unverified {
            return None;
        }
        let mut parts = Vec::new();
        for (sym, label) in [("VNC", "VNC countershaft"), ("VNM", "VNM mainshaft")] {
            if let Some(v) = self.field(sym).and_then(|f| f.value) {
                parts.push(format!("{label} {v:.0} km/h"));
            }
        }
        for (sym, label) in [("Nc", "Nc countershaft"), ("NM", "NM mainshaft")] {
            if let Some(v) = self.field(sym).and_then(|f| f.value) {
                parts.push(format!("{label} {v:.0} RPM"));
            }
        }
        if let Some(f) = self.field("SO") {
            parts.push(format!("SO shift {}", f.display()));
        }
        if let Some(f) = self.field("ATPDRV") {
            parts.push(format!("ATPDRV {}", f.display()));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    fn b5_switch(&self, symbol: &str) -> Option<bool> {
        if self.ppid != 0xB5 || self.confidence != PatConfidence::HdsLinked {
            return None;
        }
        match self.field(symbol).filter(|f| f.error.is_none())?.text {
            Some("ON") => Some(true),
            Some("OFF") => Some(false),
            _ => None,
        }
    }

    /// HDS EAT-P018 OP3SW_B. This switch alone does not identify the engaged gear.
    pub fn third_pressure_switch(&self) -> Option<bool> {
        self.b5_switch("OP3SW_B")
    }

    /// Derived P/R/N/D/2/1 selector state for EAT-P018 PPID 0xB5 when all selector switch/indicator fields decoded.
    pub fn gear(&self) -> Option<PatGear> {
        if self.ppid != 0xB5 || self.confidence != PatConfidence::HdsLinked {
            return None;
        }
        let on = |sym| self.b5_switch(sym);
        let mut switches_on = Vec::new();
        let mut indicators_on = Vec::new();
        for &(_, sw, ind) in EAT_P018_GEARS {
            if on(sw)? {
                switches_on.push(sw);
            }
            if on(ind)? {
                indicators_on.push(ind);
            }
        }
        let gear_for = |sym: &str| EAT_P018_GEARS.iter().find(|g| g.1 == sym || g.2 == sym).map(|g| g.0);
        let selector = (switches_on.len() == 1).then(|| gear_for(switches_on[0])).flatten();
        let indicator = (indicators_on.len() == 1).then(|| gear_for(indicators_on[0])).flatten();
        let od_indicator_on = on("AINDOD_B");
        Some(PatGear {
            agrees: selector.is_some() && selector == indicator,
            selector,
            indicator,
            selector_switches_on: switches_on,
            selector_indicators_on: indicators_on,
            od_indicator_on,
        })
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "ppid": format!("0x{:02X}", self.ppid),
            "payload_hex": hex_spaced_upper(&self.payload),
            "payload_len": self.payload.len(),
            "confidence": self.confidence.as_str(),
            "note": self.note,
            "ecu_id": self.ecu_id(),
            "atf_temperature_c": self.atf_temperature_c(),
            "atf_voltage_v": self.atf_voltage_v(),
            "vehicle_speed_kmh": self.vehicle_speed_kmh(),
            "transmission_summary": self.transmission_summary(),
            "third_pressure_switch": self.third_pressure_switch(),
            "gear": self.gear().map(|g| g.to_json()),
            "fields": self.fields.iter().map(PatField::to_json).collect::<Vec<_>>(),
        })
    }
}

fn convert(converter: Option<u16>, raw: u64) -> (Option<f64>, Option<&'static str>) {
    let x = raw as f64;
    match converter {
        Some(CONV_BOOL) => {
            let text = match raw {
                0 => Some("OFF"),
                1 | 2 | 4 | 8 | 16 | 32 | 64 | 128 | 255 => Some("ON"),
                _ => None,
            };
            (Some(x), text)
        }
        Some(CONV_CURRENT) => (Some(x * 0.004999999888241291), None),
        Some(CONV_SPEED) => (Some(x), None),
        Some(CONV_TATF) => (Some(x * 0.019600000232458115), None),
        Some(CONV_TFT) => (Some(x - 40.0), None),
        Some(CONV_IDENTITY) | Some(CONV_ODOMTR) | Some(CONV_PERCENT) | Some(CONV_ODOMTR_RAW) => (Some(x), None),
        Some(CONV_HALF_PERCENT) => (Some(x * 0.5), None),
        Some(CONV_RPM_50) => (Some(x * 50.0), None),
        Some(CONV_RPM_RAW) => (Some(x), None),
        Some(CONV_VOLT_5_256) => (Some(x * 0.019500000402331352), None),
        Some(CONV_PA_V) => (Some(x * 0.019600000232458115), None),
        Some(CONV_BARO_KPA) | Some(CONV_MAP_KPA) => (Some(x), None),
        Some(CONV_SOLTAGE) => (Some(x * 0.10000000149011612), None),
        Some(CONV_HALF_DEG) => (Some(x * 0.5), None),
        Some(CONV_PERCENT_255) => (Some(x * 0.3921000063419342), None),
        Some(CONV_DEG_255) => (Some(x * 0.3528999984264374), None),
        Some(CONV_SHIFT_STATE) => {
            let text = match raw {
                0 => Some("P/N"),
                1 => Some("1st"),
                2 => Some("2nd"),
                3 => Some("3rd"),
                4 => Some("4th"),
                5 => Some("5th"),
                6..=14 => Some("Undefined"),
                15 => Some("R"),
                _ => None,
            };
            (Some(x), text)
        }
        Some(CONV_TYPE_P) => {
            let text = match raw {
                0 => Some("OPEN"),
                1 | 2 | 4 | 8 | 16 | 32 | 64 | 128 | 255 => Some("SHORT"),
                _ => None,
            };
            (Some(x), text)
        }
        Some(CONV_OFF_ON) => {
            let text = match raw {
                0 => Some("OFF"),
                1 => Some("ON"),
                _ => None,
            };
            (Some(x), text)
        }
        Some(CONV_PERCENT_240) => (Some(x * 0.41666001081466675), None),
        Some(CONV_EAT_KGF) => (Some(x * 0.05000000074505806), None),
        Some(CONV_NEOPOUT_EAT) => (Some(x * 20.0), None),
        Some(CONV_TQEOP_EAT) => (Some(x * 0.004999999888241291), None),
        Some(_) => (None, None),
        None => (Some(x), None),
    }
}

fn decode_field(def: &PatSignalDef, ppid: u8, payload: &[u8], confidence: PatConfidence) -> PatField {
    let (mut raw, mut ok) = (0u64, true);
    for &(off, mask) in def.parts {
        let Some(&b) = payload.get(off) else {
            ok = false;
            break;
        };
        let shift = if mask != 0 { mask.trailing_zeros() } else { 0 };
        let part = ((b as u32 & mask) >> shift) as u64;
        raw = (raw << mask.count_ones()) | part;
    }
    if !ok {
        return PatField {
            ppid,
            offset: def.parts.first().map_or(0, |p| p.0),
            mask: def.parts.first().map_or(0, |p| p.1),
            symbol: def.symbol,
            description: def.description,
            raw: None,
            value: None,
            text: None,
            unit: def.unit,
            confidence,
            error: Some("payload too short"),
        };
    }
    let (value, text) = convert(def.converter, raw);
    PatField {
        ppid,
        offset: def.parts.first().map_or(0, |p| p.0),
        mask: def.parts.first().map_or(0, |p| p.1),
        symbol: def.symbol,
        description: def.description,
        raw: Some(raw),
        value,
        text,
        unit: def.unit,
        confidence,
        error: None,
    }
}

/// Decode one PAT PPID payload into its HDS-named fields, keeping each field's confidence and packet note honest.
pub fn decode_packet(ppid: u8, payload: &[u8]) -> PatPacket {
    if payload.is_empty() {
        let note = if ppid == 0x00 {
            "PAT replied with an empty payload; no ECU ID was returned."
        } else {
            "Valid empty PAT INFO71 reply (05 05 71 <ppid> <sum>): the ECU answered with no payload; support in other conditions is unknown."
        };
        return PatPacket { ppid, payload: vec![], confidence: PatConfidence::Empty, note, fields: vec![] };
    }
    let (confidence, note, defs): (PatConfidence, &'static str, &[PatSignalDef]) = match ppid {
        0x00 if payload.len() != 5 => (
            PatConfidence::Unverified,
            "Unexpected INFO71 identity length. HDS PAT tblAppSystemEcuId rows 489..493 define five bytes. Raw payload only.",
            &[],
        ),
        0x00 => (
            PatConfidence::Identify,
            "PAT ECU ID from INFO71 PPID 0x00 (HDS keep-awake 45 05 71 00 45; tblAppSystemEcuId rows 489..493 map system 133 to tblPids 37327..37331 ECUID1..5 at offsets 0..4); match the 5-byte ID against HDS PAT ECU patterns (28030*0100 = EAT-P018).",
            &[],
        ),
        0xB0 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xB0 layout (rows 37631..37677, 47 fields: shift/gear/OD/snow/LED/indicator switches, MAPS at offset 4, SLC/ACC at offset 5, pressure switches at offset 8) is linked to many older EAT ECUs but not EAT-P018. HC37 (2026-12-23, KOEO Park) probed it and got a valid empty reply (05 05 71 B0 D5); decoded fields are unverified.",
            PAT_B0_SIGNALS,
        ),
        0xB7 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xB7 layout (rows 38021..38053, 3 linked signals: TQEOPCNT/TQEOPOUT ATFP motor torque, NEOPOUT speed) is linked to EAT-P044/EAT-P100/EAT-P101, not EAT-P018; 30 trailing ST-#110-8..ST-#118-1 rows have no tblSignal links and are omitted. HC38 (2026-12-23, KOEO Park) probed it and got a valid empty reply (05 05 71 B7 CE); decoded fields are unverified.",
            PAT_B7_SIGNALS,
        ),
        0xB1..=0xB4 => (
            PatConfidence::Unknown,
            "HDS PAT tblPids rows 37678..37954 (0xB1..0xB4: 72/75/88/42 = 277 ST-#... rows) have zero tblSignalPidXref, tblEcuSignalXRef or converter links (44 ST-# rows in tblSignal have no PID or ECU link); raw payload only.",
            &[],
        ),
        0xC0 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xC0 layout (rows 38054..38084, freeze=1, 31 switch/indicator fields: MAPS-less/indicator variant with SLC/ACC at offset 4 and pressure switches at offset 5) is linked to no ECU. HC37 (2026-12-23, KOEO Park) probed it and got a valid empty reply (05 05 71 C0 C5); decoded fields are unverified.",
            PAT_C0_SIGNALS,
        ),
        0xB5 | 0xB6 => (
            PatConfidence::HdsLinked,
            "HDS EAT-P018 (28030*0100, tblEcuSignalXRef ECU row 12083) maps 29 signals on PPIDs B5/B6 only (22 of B5's 58 table signals and all 7 B6 signals; the other 36 B5 signals link other EAT ECUs and are omitted); C5 is not linked to EAT-P018.",
            EAT_P018_SIGNALS,
        ),
        0x21 => (
            PatConfidence::ThermalObserved,
            "HDS PAT tblPids 0x21 layout (freeze=0, shared with EAT-P022, not linked to EAT-P018 by tblEcuSignalXRef). On the Element captures TATF/TFT (offsets 8/9) track ATF temperature on a smooth NTC-like curve: 16/29/30/31/44/49/59/61/67/68/69 degC -> 3.14/2.53/2.49/2.47/1.90/1.71/1.37/1.29-1.31/1.16/1.14/1.12 V (44 degC HC35, 59 HC39, 61 HC38, 67/68/69 HC37 and earlier thermal captures); other fields remain unverified on EAT-P018.",
            PAT_21_SIGNALS,
        ),
        0x71 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x71 is the freeze=1 unlinked duplicate of freeze=0 0x21; its signal rows are linked to no ECU and the Element payload stayed byte-identical across every session and thermal state (offsets 8/9 = 5B 57). It is NOT verified ATF temperature; treat every field as unverified.",
            PAT_21_SIGNALS,
        ),
        0x22 | 0x72 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x22/0x72 layout (0x21 plus SHD; 0x22 is freeze=0 linked to other ECUs, 0x72 is the freeze=1 unlinked duplicate) is linked to no EAT-P018 ECU. HC24 (2026-12-18, parked, ignition on, engine off) probed both and got valid empty replies (05 05 71 22 63 / 05 05 71 72 13); decoded fields are unverified.",
            PAT_22_SIGNALS,
        ),
        0x25 | 0x75 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x25/0x75 layout (0x22 without SHE; 0x25 is freeze=0 linked to other ECUs, 0x75 is the freeze=1 unlinked duplicate) is linked to no EAT-P018 ECU. HC24 (2026-12-18, parked, ignition on, engine off) probed both and got valid empty replies (05 05 71 25 60 / 05 05 71 75 10); decoded fields are unverified.",
            PAT_25_SIGNALS,
        ),
        0x24 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x24 layout (rows 37452..37475, freeze=0, linked to EAT-P022/EAT-P023, not EAT-P018) has nine signal-linked fields: C.P.C. solenoid currents, VSP (km/h) at offset 6 and SHA/SHB at offset 7 bits 0x01/0x02. 15 other rows overlap or link no signal (IACTDR/IACTCPC x2/IACTDN/SHA at offset 3/SHO/P/VEL(H)/(L)/VLVEL/VLVABS/VLVABRSL/VLVABSRR/PDNAD/PDN(H)/(L)) and are omitted. HC37 (2026-12-23, KOEO Park) probed it and got a valid empty reply (05 05 71 24 61); decoded fields are unverified.",
            PAT_24_SIGNALS,
        ),
        0x20 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x20 layout (rows 37404..37411, freeze=0, 8 fields; linked to EAT-P022/EAT-P023, not EAT-P018) is the linked twin of freeze=1 unlinked 0x70: C.P.C. solenoid currents, VSP (km/h) at offset 4, shift solenoids SHA/SHB and LCA (A/T T.C.C. solenoid, offset 5 bit 0x20). HC35 (2026-12-19, KOEO Park) and HC37 (2026-12-23, warm idle, Park) probed it and got a valid empty reply both times (05 05 71 20 65). Decoded fields are unverified.",
            PAT_70_SIGNALS,
        ),
        0x12 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x12 layout (rows 37379..37403, 20 bytes, same shape as 0x62; linked to EAT-P022/EAT-P023 ECUs, not EAT-P018). HC30/HC31/HC31.1/HC32 (2026-12-19, stationary Park) returned dynamic 20-byte payloads; big-endian NEW/Nc/NM at offsets 14/16/18 decode as engine/mainshaft RPM (HC32 means 934/871 A/C off, 808/749 A/C on, Pearson 0.9976/0.9897) while Nc and 0x21 VSP stayed 0. HC35 KOEO raw payload decodes ECT 68 degC and zero RPM words; HC37 (warm idle + three KOEO) and HC39 (two warm-idle samples) add six 0x12 replies; across 30 samples (HC28/HC30/HC31/HC35/HC37/HC39) NEB <= NEW < NEB + 50 RPM (20 nonzero, 10 zero), matching NEB 50-RPM coarse and NEW 16-bit fine engine speed. Unverified on EAT-P018 until an independent reference.",
            PAT_12_SIGNALS,
        ),
        0x60 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x60 layout (freeze=1 unlinked duplicate of freeze=0 EAT-P022/EAT-P023-linked 0x10; not linked to EAT-P018) carries transmission speeds VNC/VNM (km/h), shift control SO and positions ATPDRV/ATNP/ATPR. HC23 (2026-12-18, parked) probed it and got a valid empty reply (05 05 71 60 25); decoded fields are unverified.",
            PAT_60_SIGNALS,
        ),
        0x61 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x61 layout (freeze=1 unlinked duplicate of freeze=0 EAT-P022/EAT-P023-linked 0x11; not linked to EAT-P018) replaces 0x60's TH/THDEG with ABSTH/RELTH and adds two-byte NEW/Nc/NM speeds and APS/APS1AD/APS2AD. HC23 (2026-12-18, parked) probed it and got a valid empty reply (05 05 71 61 24); decoded fields are unverified.",
            PAT_61_SIGNALS,
        ),
        0x62 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x62 layout (same shape as the EAT-P022/EAT-P023-linked 0x12 table, but its own signal rows link to no ECU; not linked to EAT-P018). All 22 0x62 signals are the freeze=1 duplicate rows shared with 0x60/0x61 (0x12 uses the freeze=0 twins); no freeze=1 PAT signal links to an ECU, and tblHipSignal groups 38 of them (20 of 0x62's 22, not ABSTH/RELTH). HC23/HC24 (2026-12-18, parked, ignition on, engine off) returned the same 20-byte payload three times in two sessions ~4 min apart (28 22 22 2B 15 21 7E 7F 02 44 49 2F 8B 5E 07 E0 04 92 07 05); it matches the prior P0420 freeze frame (RPM 2016, 34 km/h, MAP 47 kPa, TPS 16.86%, ECT 86 vs 87 degC) while live B5 reported Park, so it is consistent with a stored snapshot, not live data; there is no direct HDS table link to P0420/tblFreezeDataBlks/tblSnapshotPacketData and data origin and field layout are unverified.",
            PAT_62_SIGNALS,
        ),
        0x70 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x70 layout (rows 37561..37568, freeze=1 unlinked duplicate of freeze=0 0x20) has C.P.C. solenoid currents, VSP (km/h), shift solenoids SHA/SHB and LCA (A/T T.C.C. solenoid, offset 5 bit 0x20); its signal rows link to no ECU. HC30 (2026-12-19, engine off/idle A/C off/on, stationary Park) probed it under all three conditions and got valid empty replies. Decoded fields are unverified.",
            PAT_70_SIGNALS,
        ),
        0x74 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x74 layout (rows 37609..37617, freeze=1) has C.P.C. solenoid currents, VSP (km/h) and shift solenoids SHA/SHB (no direct shaft-speed or lock-up field); its signal rows link to no ECU. HC31.1 (2026-12-19, KOEO Park) probed it and got a valid empty reply. Decoded fields are unverified.",
            PAT_74_SIGNALS,
        ),
        0xFE => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xFE layout (rows 38156..38161) is a DTC record header (DRPCD1/DRPCD2 main/sub code, DRODO distance, DRMAPS shift map, DRTWAD ECT sensor voltage), not a live shaft-speed/lock-up packet; its signal rows link to no ECU and, with the 0xFF rows, hold 43 signals of which 42 (all except 0xFF offset 0 DRINT sampling interval) are the symbols of PAT's tblSnapshotPacket rows 337/338 (5 + 37 symbols; PVT has its own separate snapshot rows 424/425 and 0xFE/0xFF pid block 42539..42571), so they look like snapshot/freeze-data packet definitions rather than live EAT-P018 PPIDs. HC31.1 (2026-12-19, KOEO Park) probed it and got a valid empty reply. Decoded fields are unverified.",
            PAT_FE_SIGNALS,
        ),
        0xFF => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xFF layout (rows 38162..38204, 15-byte record) is a freeze-data-style record: DRVNC/DRVNM countershaft/mainshaft speed (km/h), DRNEB RPM, DRTH/DRETR %, DRGR, DRLC (A/T T.C.C. solenoid), DRSH-A..E, DRSHIFTLOCK, switches, DRTATF and DRAP; four extra pids rows at offsets 1/2/4/5 (QLSDFTON/QLSDFTOF/QLSDETRF/DFTERRCD) have no signal link and overlap, so they are omitted. Its signal rows link to no ECU and, with the 0xFE rows, hold 43 signals; the 42 symbols of PAT's tblSnapshotPacket rows 337/338 (5 + 37) are all of them except offset 0 DRINT sampling interval (PVT has its own separate snapshot rows 424/425 and 0xFE/0xFF pid block 42539..42571), so they look like snapshot/freeze-data packet definitions rather than live EAT-P018 PPIDs. HC30 (2026-12-19, engine off/idle A/C off/on, stationary Park) probed it under all three conditions and got valid empty replies. Decoded fields are unverified.",
            PAT_FF_SIGNALS,
        ),
        0xE2 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xE2 layout exists but no ECU links to its signal rows; fields are unverified (ECL_B=199% is outside 0-100% and GRATIO_B=0xFF=255 has no converter/state table).",
            PAT_E2_SIGNALS,
        ),
        0xE0 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xE0 layout exists (12 signal-linked fields; unlinked overlapping row 38135 HJSPNSTP omitted) but no ECU links to its signal rows; fields are unverified.",
            PAT_E0_SIGNALS,
        ),
        0xE1 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xE1 layout (rows 38137..38144, 7 linked signals: DFTMON, QLSDFTON/QLSDFTOF/QLSDETRN/QLSDETRF in kgf/cm2, DFTERRCD, DFTRSLT; unlinked duplicate row 38140 QLSDETRN omitted) is linked to no ECU. HC38 (KOEO Park) and HC39 (warm idle Park) returned a 10-byte payload: all seven mapped fields are zero, and unmapped bytes 8/9 equal B6 bytes 5/6 (ODOMTR_B) in the paired captures (masked in the public CSV); decoded fields are unverified.",
            PAT_E1_SIGNALS,
        ),
        0xC5 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0xC5 has no EAT-P018 ECU link, offset 5 bit 0x02 collides between ACC_B and OP2SW_B, and the captured bytes conflict with Park; raw payload only, unverified.",
            &[],
        ),
        0x23 | 0x73 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x23/0x73 layout (rows 37439..37451 / 37596..37608, freeze=0/freeze=1: 0x21 plus LC at offset 7 bit 0x20 instead of SHE; 0x23 linked to EAT-P022/EAT-P023, 0x73 freeze=1 unlinked). Element captures returned valid empty replies (05 05 71 23 62 / 05 05 71 73 12); decoded fields are unverified.",
            PAT_23_SIGNALS,
        ),
        0x10 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x10 layout (rows 37332..37350, freeze=0, 19 signals; linked to EAT-P022/EAT-P023, not EAT-P018; freeze=1 unlinked twin is 0x60) is the twin shape of 0x60 using converter 2562 (*5/255) on TH/TW/PB. Element capture returned a valid empty reply (05 05 71 10 75); decoded fields are unverified.",
            PAT_10_SIGNALS,
        ),
        0x11 => (
            PatConfidence::Unverified,
            "HDS PAT tblPids 0x11 layout (rows 37351..37378, freeze=0, 25 signals; linked to EAT-P022/EAT-P023, not EAT-P018; freeze=1 unlinked twin is 0x61) is the twin shape of 0x61 using converter 2562 (*5/255) on TW/PB/APS1AD/APS2AD. Element capture returned a valid empty reply (05 05 71 11 74); decoded fields are unverified.",
            PAT_11_SIGNALS,
        ),
        0x33 => (
            PatConfidence::Unknown,
            "No PAT tblPids rows exist for PPID 0x33; raw payload only.",
            &[],
        ),
        _ => (
            PatConfidence::Unknown,
            "No decoded HDS PAT tblPids layout for this PPID; raw payload only.",
            &[],
        ),
    };
    // Shared HDS layouts (0x71 uses 0x21's rows; 0x72 uses 0x22's; 0x73 uses 0x23's; 0x75 uses 0x25's; 0x20 uses
    // 0x70's shape): filter by the table's own PPID and keep the requested PPID on fields.
    let def_ppid = match ppid {
        0x20 => 0x70,
        0x71 => 0x21,
        0x72 => 0x22,
        0x73 => 0x23,
        0x75 => 0x25,
        _ => ppid,
    };
    let fields = defs
        .iter()
        .filter(|d| d.ppid == def_ppid)
        .map(|d| {
            let c = if ppid == 0x21 && (d.symbol == "TATF" || d.symbol == "TFT") {
                PatConfidence::ThermalObserved
            } else if confidence == PatConfidence::ThermalObserved {
                PatConfidence::Unverified
            } else {
                confidence
            };
            decode_field(d, ppid, payload, c)
        })
        .collect();
    PatPacket { ppid, payload: payload.to_vec(), confidence, note, fields }
}
