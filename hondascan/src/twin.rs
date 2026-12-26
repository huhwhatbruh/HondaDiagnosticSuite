//! Stateful digital twin of a 2015 Accord 2.4 CVT (K24W1, A550 PCM), offline only.
//!
//! The twin combines two things the older profiles kept apart:
//! - the **measured car**: PCM at `0x0E` serving CANFI + CANCVT, SRS at `0x53`, meter at `0x60`, the identities,
//!   freeze-frame/readiness groups, DIDs answered or refused, and the recorded DTC records from
//!   `profiles/accord2015_gd101_j2534_drive_home.json.gz` when present (VIN in the profile is already the masked
//!   placeholder); and
//! - a **stateful plant** (`TwinState`): ignition, idle/cruise/acceleration/braking route or a replay of a recorded
//!   drive, K24W1 rpm/airflow/fuel, CVT speeds, thermal warm-up, battery, trims, ignition/knock/VTC, odometer/trip/
//!   engine-run counters. `TwinState::step` integrates it; the values written into the live DIDs are deterministic
//!   from it.
//!
//! **Where the numbers come from.** The layout/scaling of every byte comes from `hondascan.db`
//! (`can_signal_parts`/`converters`) cross-checked against the recorded frames; the identities/refusal map/DTC
//! records come from the recorded drive. Since 2026-12-23 the *plant constants* are fitted to the two recorded
//! drives of this car (`accord2015_gd101_j2534`, 6,958 clock samples and
//! `accord2015_gd101_j2534_drive_home`, 4,805; 11,763 pooled) by `hds-xref/analysis/twin-fit-2026-12-23/fit.py`;
//! RPM, non-cut airflow and retard were subsequently refitted on seven earlier drives.
//! `ReplayTrace` replays a recorded drive through the plant and
//! `replay_fidelity` scores the plant against the recording channel by channel — the README carries those
//! measured MAEs. The remaining unmodelled physics (cold-start idle bump, knock probability beyond load, VTC
//! duty detail, cat temperature) are labelled approximations where they appear.
//!
//! This module implements no ECU write service.
use crate::sim::{ram_image, Overlay, SimEcu, SimNode, Values, ECUID_5A0_A510, RAM_START};
use crate::simcapture;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The 2015 Accord PCM's physical address as measured on the car (0x0E, not the older scripted 0x10).
pub const ECU_ADDRESS: u32 = 0x0E;
/// Masked placeholder VIN used in committed profiles; a real VIN never belongs in source.
pub const DEFAULT_VIN: &str = "1HGCR2F3XFA000000";
/// Profile name in `sim.rs` and `sim:PROFILE` CLI syntax.
pub const TWIN_PROFILE: &str = "accord2015-twin";
const RECORDED_PROFILE: &str = "accord2015_gd101_j2534_drive_home";

/// Drive-home 7022 bytes 6..8 are whole miles (CAN_METER 7010 FNC_DISTUNIT).
pub const ODO_METER_START_MI: f64 = 172_308.0;
pub const ODO_METER_START_KM: f64 = ODO_METER_START_MI * crate::trip::KM_PER_MI;
/// VSP integral / DSTODO over aligned whole-km transitions. Across eight drives
/// the ratio was 0.9706..0.9764. This is specific to this simulated Accord.
const VSP_PER_ODO: f64 = 0.9745;
/// The independently reported 2660 PCM counter starts at 277,417 km.
pub const ODO_PCM_START_KM: f64 = 277_417.0;
/// Nominal fuel tank used for the level gauge (cc, 60 L; the recordings cannot separate tank size from gauge lag).
pub const FUEL_TANK_CC: f64 = 60_000.0;
/// Fuel level at the start of the drive-home recording (`2613` `FLI` byte 11 = 235 -> 92.2 %, `FLEVELF` 922).
pub const FUEL_PCT_START: f64 = 92.2;
/// `ERUNTM` at the start of the drive-home recording: the PCM had just restarted (measured: `2660` bytes 46-47
/// count 4 s at the first read and track wall time from there).
pub const ENGINE_RUN_START_S: f64 = 4.0;
/// Remaining oil life at the start of the recording (`2660` bytes 32-33 = 559 -> 55.9 %).
pub const OIL_LIFE_PCT: f64 = 55.9;

/// Fitted plant constants (pooled 11,763 clock samples of the two recorded drives;
/// `hds-xref/analysis/twin-fit-2026-12-23/fit.py`, 2026-12-23).
pub mod fit {
    /// Warm idle (`NE` at VSP<1, pedal<2 %, ECT>=70): 721.3 rpm, sd 10-18.
    pub const IDLE_RPM: f64 = 721.0;
    // Anisotropic-smoothed bilinear CVT shift-map surface fitted on 87,283
    // non-pull samples across 14 recorded drives (14-fold leave-one-drive-out
    // MAE: 122.9 -> 99.9 rpm; Sport/high 156.3 -> 103.4 rpm, Drive/low 115.0 ->
    // 99.1 rpm; x >= 45 deg 592.7 -> 445.0 rpm).
    // v is VSP in km/h; x is RELTHW degrees above the 3-degree closed stop.
    pub fn rpm(v: f64, x: f64, high: bool) -> f64 {
        const V_KNOTS: [f64; 11] = [0., 5., 12., 22., 35., 50., 68., 85., 102., 120., 140.];
        const X_KNOTS: [f64; 7] = [0., 3., 8., 15., 25., 45., 75.];
        const RPM_LOW: [[f64; 7]; 11] = [
            [ 721.0, 1345.8, 1391.5, 1556.3, 1662.1, 2094.2, 2348.6],
            [ 782.0, 1165.5, 1459.2, 1654.3, 1742.3, 2132.9, 2403.5],
            [ 992.1, 1330.4, 1553.5, 1791.1, 1877.4, 2215.4, 2516.8],
            [1067.2, 1278.6, 1480.9, 1823.5, 1983.9, 2291.9, 2695.1],
            [1210.7, 1265.4, 1462.4, 1820.6, 2022.5, 2448.1, 3051.3],
            [1274.6, 1292.1, 1491.2, 1843.7, 2078.6, 2729.6, 3690.8],
            [1263.3, 1277.4, 1494.9, 1834.4, 2067.0, 2681.2, 4114.8],
            [1463.0, 1467.1, 1523.6, 1903.9, 2080.7, 2793.1, 4196.5],
            [1782.6, 1812.9, 1812.9, 2059.9, 2183.8, 2970.2, 4085.4],
            [2137.4, 2257.4, 2257.4, 2308.3, 2428.5, 3066.4, 3947.3],
            [2402.3, 2568.6, 2568.6, 2568.6, 2619.2, 3291.2, 3956.5],
        ];
        const RPM_HIGH: [[f64; 7]; 11] = [
            [ 721.0, 1060.9, 1337.7, 1545.4, 1671.7, 2216.7, 2475.3],
            [ 862.8, 1201.9, 1463.5, 1654.3, 1765.7, 2278.2, 2531.2],
            [1126.2, 1480.1, 1672.1, 1836.1, 1936.2, 2395.7, 2642.0],
            [1300.8, 1707.7, 1889.3, 2041.4, 2143.7, 2562.3, 2807.4],
            [1637.9, 1943.5, 2080.0, 2216.9, 2333.0, 2768.4, 3083.6],
            [2143.8, 2202.1, 2237.9, 2354.4, 2461.1, 2997.6, 3464.8],
            [2486.9, 2528.2, 2528.2, 2555.3, 2609.4, 3148.1, 4034.0],
            [2772.3, 2847.5, 2847.5, 2847.5, 2847.5, 3379.8, 4283.3],
            [3038.5, 3117.8, 3117.8, 3117.8, 3117.8, 3552.5, 4239.1],
            [3308.5, 3510.3, 3510.3, 3510.3, 3510.3, 3842.6, 4355.6],
            [3482.1, 3660.9, 3660.9, 3660.9, 3660.9, 3913.4, 4345.8],
        ];
        // 2322 SFTMAPST families 70/78 follow a distinct higher-rpm curve.
        // These are observed map states, not a claim about selector position.
        let tab = if high { &RPM_HIGH } else { &RPM_LOW };
        let vc = v.clamp(V_KNOTS[0], V_KNOTS[V_KNOTS.len() - 1]);
        let xc = x.clamp(X_KNOTS[0], X_KNOTS[X_KNOTS.len() - 1]);
        let iv = V_KNOTS.partition_point(|k| *k < vc).clamp(1, V_KNOTS.len() - 1);
        let ix = X_KNOTS.partition_point(|k| *k < xc).clamp(1, X_KNOTS.len() - 1);
        let fv = (vc - V_KNOTS[iv - 1]) / (V_KNOTS[iv] - V_KNOTS[iv - 1]);
        let fx = (xc - X_KNOTS[ix - 1]) / (X_KNOTS[ix] - X_KNOTS[ix - 1]);
        let r0 = tab[iv - 1][ix - 1] + (tab[iv - 1][ix] - tab[iv - 1][ix - 1]) * fx;
        let r1 = tab[iv][ix - 1] + (tab[iv][ix] - tab[iv][ix - 1]) * fx;
        let extra = (v - V_KNOTS[V_KNOTS.len() - 1]).max(0.0) * 19.0;
        r0 + (r1 - r0) * fv + extra
    }

    // The flat cruise regression misses a sustained kickdown. Under full
    // demand the earlier drives show about 93 rpm per km/h, then a plateau
    // near 6000 rpm at 65 km/h with a much shallower rise. Blend partial load.
    pub fn pull_rpm(speed: f64, plate: f64, cruise: f64, rise: Option<f64>) -> f64 {
        let full = (93.0 * speed).clamp(2700.0, 6000.0) + 17.0 * (speed - 65.0).max(0.0);
        let demand = ((plate - 32.0) / 33.0).clamp(0.0, 1.0);
        // At the same open throttle some recorded pulls gain speed more
        // slowly and stay below the full-load curve. Use only VSP history.
        // The manual plant already commands tractive force from the pedal.
        let correction = rise.map_or(0.0, |dv| {
            let reference = 9.0 - (speed - 75.0) * 0.03; // km/h gained per second
            ((reference - dv) * 580.0).clamp(0.0, 1550.0)
        });
        cruise + demand * ((full - correction).max(2400.0) - cruise)
    }

    // Direct airflow plane (g/s) fitted on 72,782 non-cut 2610+2612 samples
    // across 14 drives (14-fold LOOCV MAE: 1.750 -> 1.672 g/s; WOT >=4500 rpm:
    // 8.47 -> 7.55 g/s; bias +0.016 g/s).
    pub fn airflow(rpmk: f64, x: f64) -> f64 {
        -0.7612 + 7.2914 * rpmk - 1.9647 * rpmk * rpmk
            + 0.9222 * x - 0.1512 * (x - 4.0).max(0.0) - 1.0689 * (x - 8.0).max(0.0)
            - 1.1376 * (x - 14.0).max(0.0) + 1.0114 * (x - 24.0).max(0.0) - 0.1643 * (x - 40.0).max(0.0)
            + 0.5521 * rpmk * x.min(8.0) + 0.9342 * rpmk * (x - 8.0).clamp(0.0, 16.0)
            + 0.2545 * rpmk * (x - 24.0).clamp(0.0, 50.0)
            - 0.1792 * rpmk * if x < 0.5 { 1.0 } else { 0.0 }
    }

    // Ignition advance (IGENAN, deg BTDC) from rpmk, cylinder filling (g/rev),
    // shift-map family, and closed-pedal coasting. Fitted on 88,173 frames
    // across 14 drives (14-fold LOOCV MAE: 4.86 -> 4.24 deg; bias 0.00 deg).
    pub fn spark_advance(rpmk: f64, gpr: f64, speed: f64, high: bool, closed: bool) -> f64 {
        let h = if high { 1.0 } else { 0.0 };
        let c = if closed { 1.0 } else { 0.0 };
        (7.8022 + 10.0268 * rpmk - 1.0933 * rpmk * rpmk
            + 21.4427 * gpr - 50.7771 * (gpr - 0.35).max(0.0)
            - 23.2837 * (gpr - 0.60).max(0.0) + 43.2655 * (gpr - 0.90).max(0.0)
            + 2.1632 * h - 6.3078 * h * gpr.min(0.5)
            - 12.4693 * c - 23.5702 * c * (speed / 40.0).min(1.0)
            + 7.9584 * c * (speed - 40.0).max(0.0) / 40.0)
            .clamp(-15.0, 55.0)
    }

    /// Rounded VTCCMD and IGENAN medians in APP bins above 18 km/h on seven earlier
    /// drives, split by the high byte of 2322 SFTMAPST. The held-out drive and the
    /// two bundled profiles were excluded. APP is pedal percent, not plate angle.
    pub fn cam_and_spark(speed: f64, pedal: f64, high: bool) -> (f64, f64) {
        const APP: [f64; 14] = [0., 2., 5., 8., 13., 16., 19., 22., 25., 32., 45., 55., 70., 90.];
        let (cam, spark) = if high {
            ([0., 0., 0., 6., 18., 25., 25., 16., 7., 5., 7., 11., 12., 10.],
             [40., 40., 39., 37., 32., 31., 27., 18., 13., 8., 8., 8., 9., 10.])
        } else {
            ([0., 6., 14., 17., 18., 18., 9., 3., 0., 0., 0., 0., 6., 12.],
             [24., 24., 26., 25., 22., 19., 14., 10., 8., 6., 5., 5., 8., 9.])
        };
        let i = APP.partition_point(|p| *p < pedal).clamp(1, APP.len() - 1);
        let f = ((pedal - APP[i - 1]) / (APP[i] - APP[i - 1])).clamp(0.0, 1.0);
        let interp = |a: &[f64; 14]| a[i - 1] + (a[i] - a[i - 1]) * f;
        // At released pedal, the rolling/coast regime is distinct from part throttle.
        let advance = if pedal >= 0.5 { interp(&spark) }
            else if speed < 2.0 { 8.0 }
            else if speed < 10.0 { 5.0 }
            else if speed < 25.0 { -2.0 }
            else if high { ((speed - 72.0) * 0.28).clamp(-10.0, 9.0) }
            else { -10.0 };
        (interp(&cam) * (speed / 8.0).min(1.0), advance)
    }

    /// Typical reported retard under load. This models a signal, not combustion events.
    pub fn retard(plate: f64) -> f64 {
        1.480 * (plate - 6.0).max(0.0) - 0.846 * (plate - 9.0).max(0.0)
            - 0.600 * (plate - 14.0).max(0.0) - 0.008 * (plate - 25.0).max(0.0)
    }

    pub const RPM_MAX: f64 = 6600.0;
    pub const MAF_IDLE_FLOOR: f64 = 2.85;
    /// Airflow during deceleration fuel cut: `0.23 + 2.688*rpmk` (pooled MAE 0.51 g/s, R2 0.717).
    pub const MAF_FC_B: f64 = 0.23;
    pub const MAF_FC_RPMK: f64 = 2.688;
    /// Manifold pressure `MAP = 22.65 + 9.53*rpmk - 2.72*rpmk^2 + 1.10*TPS + 11.1*a+` (pooled MAE 6.65 kPa;
    /// idle 28 kPa, cruise ~40, WOT ~90). `PBAENAN` (i16@48, x0.1 mmHg) is this same manifold pressure —
    /// the recorded frames correlate 0.9997 with `MAP` byte 15 and the converter is literally named
    /// `PBAENAN_MAP_for_CANFI`.
    pub const MAP_B: f64 = 22.65;
    pub const MAP_RPMK: f64 = 9.529;
    pub const MAP_RPMK2: f64 = -2.715;
    pub const MAP_TPS: f64 = 1.0989;
    pub const MAP_A: f64 = 11.10;
    /// Ignition (`IGENAN`, deg BTDC) fallback plane `14.27 + 7.72*rpmk - 0.265*MAP - 0.068*IAT`
    /// (pooled MAE 5.65 deg, n=10,114 warm non-cut samples; the measured retard is already inside it, so
    /// the plant does not subtract its knock model again). The exact ROM chain supersedes this when a
    /// flashed block is attached (hondaflash).
    pub const IG_B: f64 = 14.267;
    pub const IG_RPMK: f64 = 7.716;
    pub const IG_MAP: f64 = -0.265; // per kPa of manifold pressure
    pub const IG_IAT: f64 = -0.0681; // per degC
    /// Ignition during deceleration fuel cut (the PCM runs a different advance there):
    /// `-38.22 + 10.83*rpmk + 0.401*MAP + 0.031*IAT` (pooled MAE 3.15 deg, n=1,646 cut samples).
    pub const IG_FC_B: f64 = -38.224;
    pub const IG_FC_RPMK: f64 = 10.83;
    pub const IG_FC_MAP: f64 = 0.4011; // per kPa
    pub const IG_FC_IAT: f64 = 0.0309; // per degC
    /// The chain's raw temperature index (`2610` byte 12) is the IAT NTC thermistor voltage index
    /// (HDS `TA`, converter 2562). Two-parameter Beta voltage-divider fit over 88,218 frames across
    /// 14 drives: MAE 0.624 (max 2.1, bias -0.007) vs linear 199 - 2.2*IAT MAE 0.958 (max 3.6).
    pub fn ta_from_iat(iat_c: f64) -> f64 {
        let tk = (iat_c + 273.15).max(1.0);
        (255.0 / (1.0 + (-(-11.335149 + 3462.811 / tk)).exp())).clamp(0.0, 255.0)
    }
    /// Fallback outside temperature when no valid startup meter reading was recorded.
    pub const AMBIENT_C: f64 = 20.0;
    /// Battery: `13.96 - 0.0017*TPS + 0.017*rpmk` (pooled MAE 0.16 V, sd 0.24-0.29).
    pub const VB_B: f64 = 13.93;
    pub const VB_RPMK: f64 = 0.017;
    /// Trims across 12,005 `2611` frames (14 drives): KLAF mean 1.0161 (1.0095 keeps better
    /// 14-fold LODO MAE: 0.02483 vs 0.02550); KLAFAVE mean 1.0054 (LODO MAE 0.02599 -> 0.02359).
    pub const STFT_MEAN: f64 = 1.0095;
    pub const LTFT_MEAN: f64 = 1.0054;
    pub const KNOCK_MAX: f64 = 15.0;
    /// Vehicle-speed sensor pulses per km/h (`2322` `NVEL`/`NVABS` vs VSP: 40.33 +/- 1.45; `NVEL2` and
    /// `VLVEL2` sit at 0 on this FWD car, `NT` = `NE` within 1.2 %).
    pub const NVEL_PER_KMH: f64 = 40.33;
    /// Barometric pressure the PCM reports on `2610` byte 17 and `2301` `PA` (kPa).
    pub const BARO_KPA: f64 = 101.0;
}

/// One-shape drive cycle used when the plant runs autonomously (seconds). The car idles, pulls away, cruises,
/// brakes to idle, repeats at a higher speed and returns to idle; the next cycle starts from a stop.
pub const ROUTE_CYCLE_S: f64 = 242.0;
/// (duration s, speed at end km/h); speed is eased in/out inside each segment (smoothstep), starting from 0.
const ROUTE: [(f64, f64); 15] = [
    (10.0, 0.0),
    (15.0, 60.0),
    (35.0, 60.0),
    (10.0, 0.0),
    (12.0, 0.0),
    (15.0, 70.0),
    (30.0, 70.0),
    (12.0, 100.0),
    (35.0, 100.0),
    (15.0, 0.0),
    (10.0, 0.0),
    (13.0, 45.0),
    (10.0, 45.0),
    (12.0, 0.0),
    (8.0, 0.0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gear {
    Park,
    Reverse,
    Neutral,
    Drive,
    Sport,
}

impl Gear {
    pub fn parse(s: &str) -> Option<Gear> {
        match s.trim().to_ascii_uppercase().as_str() {
            "P" | "PARK" => Some(Gear::Park),
            "R" | "REVERSE" => Some(Gear::Reverse),
            "N" | "NEUTRAL" => Some(Gear::Neutral),
            "D" | "DRIVE" => Some(Gear::Drive),
            "S" | "SPORT" => Some(Gear::Sport),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Gear::Park => "P",
            Gear::Reverse => "R",
            Gear::Neutral => "N",
            Gear::Drive => "D",
            Gear::Sport => "S",
        }
    }

    /// `0x2321` byte 5 switch bits (db masks): ATPP 0x80, ATPR 0x40, ATPN 0x20, ATPD 0x10, ATPS 0x08.
    fn switch_bits(self) -> u8 {
        match self {
            Gear::Park => 0x80,
            Gear::Reverse => 0x40,
            Gear::Neutral => 0x20,
            Gear::Drive => 0x10,
            Gear::Sport => 0x08,
        }
    }

    /// `0x2321` byte 13 indicator bits (db masks): ATINDP 0x80, ATINDR 0x40, ATINDN 0x20, ATINDD 0x10, ATINDS 0x08.
    fn indicator_bits(self) -> u8 {
        self.switch_bits()
    }

    /// `0x2321` byte 9 direction bits (db masks): ATPFWD 0x80, ATPRVS 0x40; Park/Neutral carry neither
    /// (measured: byte 9 is 0x00 in the recorded Park frame and 0x80 in the S-drive frame; the 0xC0 sits
    /// at byte 8 as a frame constant).
    fn direction_bits(self) -> u8 {
        match self {
            Gear::Reverse => 0x40,
            Gear::Drive | Gear::Sport => 0x80,
            Gear::Park | Gear::Neutral => 0x00,
        }
    }
}

/// One recorded clock sample of a replayed drive, decoded with the database's converter scales.
#[derive(Clone, Debug)]
pub struct ReplaySample {
    /// Seconds since the first sample of the trace (the recording's own clock, rebased to 0).
    pub t: f64,
    /// `2610` `VSP` byte 18, km/h.
    pub vsp: f64,
    /// `2612` `RELTHW` u16@12 x0.005, throttle-plate deg.
    pub tps_deg: f64,
    /// `2610` `NE` u16@6 x0.25, rpm.
    pub rpm: f64,
    /// `2610` `GAIR` u16@34 x0.01, g/s.
    pub maf: f64,
    /// `2610` `MAP` byte 15, kPa (manifold).
    pub map: f64,
    /// `2610` `ECT` byte 11 - 40, degC.
    pub ect: f64,
    /// `2610` `IAT` byte 13 - 40, degC.
    pub iat: f64,
    /// `2610` byte 12, the chain's raw temperature index (unconverted).
    pub ta: f64,
    /// `2610` `IG` byte 21 x0.5-64, deg (low resolution).
    pub ig: f64,
    /// `2610` `IGENAN` i16@50 / 10, deg.
    pub igen: f64,
    /// `2610` `VB` byte 22 x0.1, V.
    pub vb: f64,
    /// `2610` `PBAENAN` i16@48 x0.1, mmHg (manifold pressure; converter `PBAENAN_MAP_for_CANFI`).
    pub pba: f64,
    /// `2660` `FC` byte 22 bit 3.
    pub fc: Option<bool>,
    /// CANFI 2610 TOUT converter 75 (4 microseconds per count).
    pub injector_ms: f64,
    /// Whether the throttle input had a neighbour inside the join window.
    pub throttle_observed: bool,
    /// 2612 APP and 2322 SFTMAPST are inputs to the fuel-cut and CVT models.
    pub pedal_pct: Option<f64>,
    pub shift_map: Option<u16>,
    /// Observed pulley ratio on matched high-demand or overrun groups only.
    /// Keep it separate from NE, NT and NDR, which must never drive the replay.
    pub pulley_ratio: Option<f64>,
    /// Optional recorded THICMD in degrees, aligned to the engine sample.
    /// This is ECU feedback for reconstruction, never a manual driver input.
    pub throttle_command: Option<f64>,
    /// Signed time offset of the matched 2322 reply relative to this 2610.
    pub ratio_offset_s: f64,
    /// `2611` `KLAF` byte 10 / 128.
    pub klaf: Option<f64>,
    /// `2611` `KLAFAVE` byte 11 / 128.
    pub klafave: Option<f64>,
    /// `2662` `VTCCMD` byte 29 x0.5-20, deg.
    pub vtccmd: Option<f64>,
    /// `2662` `KNRTD` byte 8 x0.5, deg.
    pub knock: Option<f64>,
    /// `2662` `VTCABSAENAN` i16@32 x0.1, deg.
    pub vtcabs: Option<f64>,
    /// `2301` `TATF` byte 26 - 40, degC.
    pub tatf: Option<f64>,
    /// `2660` `ERUNTM` u16@46, s.
    pub eruntm: Option<f64>,
}

/// A recorded drive decoded from a capture profile (`hondascan/profiles/*.json.gz`), ready to replay.
#[derive(Clone, Debug)]
pub struct ReplayTrace {
    pub name: String,
    pub seconds: f64,
    /// First valid CAN_METER 7028 displayed temperature within ten seconds of startup.
    pub ambient_c: Option<f64>,
    pub samples: Vec<ReplaySample>,
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for i in 0..s.len() / 2 {
        out.push(u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?);
    }
    Some(out)
}

type Rows = Vec<(f64, Vec<u8>)>;
const REPLAY_DIDS: [u16; 7] = [0x2610, 0x2611, 0x2612, 0x2660, 0x2662, 0x2301, 0x2322];

// Empirical on this Accord: 2322 RATIO is near floor(64 * NDR / NDN).
// Use the centre of the bin. Do not infer engine speed during converter slip
// at launch, from a stale group, from an unknown map, or across a speed jump.
fn matched_ratio(rows: &[(f64, Vec<u8>)], t: f64, speed: u8) -> Option<f64> {
    let p = nearest(rows, t, 0.20)?;
    if p.len() < 29 || speed < 25 || p[4].abs_diff(speed) > 3
        || !matches!(u16::from_be_bytes([p[23], p[24]]), 0x2940 | 0x2A40 | 0x7850 | 0x2040 | 0x7050)
        || !(25..=170).contains(&p[28])
    {
        return None;
    }
    let ratio = (f64::from(p[28]) + 0.5) / 64.0;
    let rpm = f64::from(speed) * fit::NVEL_PER_KMH * ratio;
    if !(fit::IDLE_RPM..=fit::RPM_MAX + 150.0).contains(&rpm) { return None; }
    // Interpolate only a bracketing pair in the same pull. A close direct
    // observation is preferable to smoothing a rapid pulley movement.
    if matches!(u16::from_be_bytes([p[23], p[24]]), 0x2940 | 0x2A40 | 0x7850) {
        let i = rows.partition_point(|(time, _)| *time < t);
        if let (Some((a, l)), Some((b, r))) = (i.checked_sub(1).and_then(|j| rows.get(j)), rows.get(i)) {
            let valid = |q: &[u8]| q.len() >= 29 && q[23..25] == p[23..25]
                && q[4].abs_diff(speed) <= 7 && (25..=170).contains(&q[28]);
            if t - a > 0.05 && b - t > 0.05 && b - a <= 0.6 && valid(l) && valid(r) {
                let bin = f64::from(l[28]) + (f64::from(r[28]) - f64::from(l[28])) * ((t - a) / (b - a));
                let aligned = (bin + 0.5) / 64.0;
                if (fit::IDLE_RPM..=fit::RPM_MAX + 150.0).contains(&(f64::from(speed) * fit::NVEL_PER_KMH * aligned)) {
                    return Some(aligned);
                }
            }
        }
    }
    Some(ratio)
}

fn nearest(rows: &[(f64, Vec<u8>)], t: f64, near_s: f64) -> Option<&[u8]> {
    nearest_timed(rows, t, near_s).map(|(_, row)| row)
}

fn nearest_timed(rows: &[(f64, Vec<u8>)], t: f64, near_s: f64) -> Option<(f64, &[u8])> {
    // Sorted once on input. A tie belongs to the earlier reply.
    let i = rows.partition_point(|(time, _)| *time < t);
    let prev = i.checked_sub(1).and_then(|j| rows.get(j));
    let next = rows.get(i);
    let (time, payload) = match (prev, next) {
        (Some(a), Some(b)) if t - a.0 <= b.0 - t => a,
        (_, Some(b)) => b,
        (a, None) => a?,
    };
    ((time - t).abs() <= near_s).then_some((*time, payload))
}

// 2612 can arrive just after the engine sample. Bring the command back to
// the engine clock only when both consecutive commands are valid and close.
fn command_at(rows: &[(f64, Vec<u8>)], t: f64) -> Option<f64> {
    let decode = |p: &[u8]| {
        let deg = u16::from_be_bytes(p.get(18..20)?.try_into().ok()?) as f64 * 0.005;
        (2.0..=11.0).contains(&deg).then_some(deg)
    };
    let (time, p) = nearest_timed(rows, t, 0.22)?;
    let current = decode(p)?;
    if time <= t { return Some(current); }
    let i = rows.partition_point(|(at, _)| *at < t);
    if let Some((previous, row)) = i.checked_sub(1).and_then(|j| rows.get(j)) {
        let span = time - previous;
        if span > 0.0 && span <= 0.6 {
            if let Some(start) = decode(row) {
                return Some(current + (start - current) * ((time - t) / span));
            }
        }
    }
    (time - t <= 0.05).then_some(current)
}

// CAN_METER 7028 OUT_OTTD, converter 2278 is signed 12-bit. OUT_OTUNIT
// (converter 2279) selects Celsius or Fahrenheit independently of distance units.
fn outside_c(reply: &[u8]) -> Option<f64> {
    let p = reply.strip_prefix(&[0x62, 0x70, 0x28])?;
    let raw = i16::from_be_bytes([*p.get(16)?, *p.get(17)?]);
    let value = ((raw << 4) >> 4) as f64;
    let c = if p[8] & 1 == 1 { (value - 32.0) / 1.8 } else { value };
    (-50.0..=60.0).contains(&c).then_some(c)
}

/// The CLI and desktop comparison collect the same live groups in one pass.
#[derive(Default)]
pub(crate) struct ReplayCapture {
    streams: BTreeMap<u16, Rows>,
    meter: Option<crate::probes::drive_series::Replies>,
    outside: Option<(f64, f64)>,
}

impl ReplayCapture {
    pub(crate) fn meter_line(&mut self, line: &str) {
        if self.outside.is_none() && (line.contains("18DAF160#") || line.contains("18daf160#")) {
            let meter = self.meter.get_or_insert_with(|| crate::probes::drive_series::Replies::new(0x60));
            if let Some((t, raw)) = meter.line(line) {
                self.outside = outside_c(&raw).map(|c| (t, c));
            }
        }
    }

    pub(crate) fn pcm(&mut self, t: f64, raw: &[u8]) {
        let [0x62, hi, lo, data @ ..] = raw else { return };
        let did = u16::from_be_bytes([*hi, *lo]);
        if REPLAY_DIDS.contains(&did) {
            self.streams.entry(did).or_default().push((t, data.to_vec()));
        }
    }

    pub(crate) fn finish(self) -> Result<ReplayTrace, String> {
        ReplayTrace::decode_streams(self.streams, "frames.log", self.outside)
    }
}

impl ReplayTrace {
    /// Decode a recorded profile by name from the profiles directory (see `simcapture::profiles_dir`).
    pub fn load(profile: &str) -> Result<ReplayTrace, String> {
        let path = simcapture::profiles_dir().join(format!("{profile}.json.gz"));
        Self::load_path(&path, profile)
    }

    /// Decode a recorded profile from an explicit path.
    pub fn load_path(path: &std::path::Path, name: &str) -> Result<ReplayTrace, String> {
        let f = std::fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        let mut text = String::new();
        flate2::read::GzDecoder::new(f).read_to_string(&mut text).map_err(|e| format!("gunzip: {e}"))?;
        let prof: Value = serde_json::from_str(&text).map_err(|e| format!("json: {e}"))?;
        let replies = prof.get("ecus").and_then(|e| e.get("0E")).and_then(|e| e.get("replies"))
            .ok_or("profile has no PCM replies")?;
        let mut streams = BTreeMap::<u16, Rows>::new();
        for did in REPLAY_DIDS {
            let Some(rows) = replies.get(format!("22{did:04X}")) else { continue };
            for row in rows.as_array().ok_or("bad profile sequence")? {
                let t = row[0].as_f64().ok_or("bad profile timestamp")?;
                let raw = row[1].as_str().and_then(unhex).ok_or("bad profile payload")?;
                if raw.first() == Some(&0x7f) { continue; }
                let [hi, lo] = did.to_be_bytes();
                let data = raw.strip_prefix(&[0x62, hi, lo]).ok_or("profile reply DID mismatch")?;
                streams.entry(did).or_default().push((t, data.to_vec()));
            }
        }
        let outside = prof["ecus"]["60"]["replies"]["227028"].as_array().and_then(|rows| {
            rows.iter().find_map(|row| Some((row[0].as_f64()?, outside_c(&unhex(row[1].as_str()?)?)?)))
        });
        Self::decode_streams(streams, name, outside)
    }

    /// Read complete PCM live groups and a single startup ambient reading from the meter.
    /// The trace contains neither identity DIDs nor a private file path.
    pub fn from_frames(mut reader: impl std::io::BufRead) -> Result<ReplayTrace, String> {
        let mut rx = crate::probes::drive_series::Replies::new(ECU_ADDRESS);
        let mut capture = ReplayCapture::default();
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 { break; }
            capture.meter_line(&line);
            if let Some((t, raw)) = rx.line(&line) { capture.pcm(t, &raw); }
        }
        capture.finish()
    }

    fn decode_streams(mut streams: BTreeMap<u16, Rows>, name: &str, outside: Option<(f64, f64)>) -> Result<ReplayTrace, String> {
        for (did, rows) in &streams {
            if !rows.is_sorted_by(|a, b| a.0 <= b.0) {
                return Err(format!("{did:04X} timestamps run backwards"));
            }
        }
        let clock = streams.remove(&0x2610).ok_or("no 2610 stream")?;
        let c2612 = streams.remove(&0x2612);
        let c2611 = streams.remove(&0x2611);
        let c2660 = streams.remove(&0x2660);
        let c2662 = streams.remove(&0x2662);
        let c2301 = streams.remove(&0x2301);
        let c2322 = streams.remove(&0x2322);
        let t0 = clock.first().ok_or("empty 2610 stream")?.0;
        let mut samples = Vec::with_capacity(clock.len());
        for (t, d) in &clock {
            if d.len() < 52 {
                return Err(format!("2610 payload too short: {} < 52", d.len()));
            }
            let u16at = |o: usize| u16::from_be_bytes([d[o], d[o + 1]]);
            let i16at = |o: usize| i16::from_be_bytes([d[o], d[o + 1]]);
            fn pick(rows: &Option<Rows>, t: f64, min: usize) -> Option<&[u8]> {
                rows.as_ref().and_then(|r| nearest(r, t, 0.6)).filter(|p| p.len() >= min)
            }
            let tps = pick(&c2612, *t, 14).map(|p| u16::from_be_bytes([p[12], p[13]]) as f64 * 0.005);
            let fc = pick(&c2660, *t, 23).map(|p| (p[22] >> 3) & 1 == 1);
            let (klaf, klafave) = match pick(&c2611, *t, 12).map(|p| (p[10], p[11])) {
                Some((a, b)) => (Some(a as f64 / 128.0), Some(b as f64 / 128.0)),
                None => (None, None),
            };
            let vtccmd = pick(&c2662, *t, 33).map(|p| p[29] as f64 * 0.5 - 20.0);
            let knock = pick(&c2662, *t, 9).map(|p| p[8] as f64 * 0.5);
            let vtcabs = pick(&c2662, *t, 34).map(|p| i16::from_be_bytes([p[32], p[33]]) as f64 * 0.1);
            let tatf = pick(&c2301, *t, 27).map(|p| p[26] as f64 - 40.0);
            let eruntm = pick(&c2660, *t, 48).map(|p| u16::from_be_bytes([p[46], p[47]]) as f64);
            samples.push(ReplaySample {
                t: t - t0,
                vsp: d[18] as f64,
                tps_deg: tps.unwrap_or(0.0),
                rpm: u16at(6) as f64 * 0.25,
                maf: u16at(34) as f64 * 0.01,
                map: d[15] as f64,
                ect: d[11] as f64 - 40.0,
                iat: d[13] as f64 - 40.0,
                ta: d[12] as f64,
                ig: d[21] as f64 * 0.5 - 64.0,
                igen: i16at(50) as f64 / 10.0,
                vb: d[22] as f64 * 0.1,
                pba: i16at(48) as f64 * 0.1,
                fc,
                injector_ms: u16at(24) as f64 * 0.004,
                throttle_observed: tps.is_some(),
                pedal_pct: pick(&c2612, *t, 10).map(|p| u16::from_be_bytes([p[8], p[9]]) as f64 * 0.005),
                pulley_ratio: c2322.as_ref().and_then(|rows| matched_ratio(rows, *t, d[18])),
                throttle_command: c2612.as_ref().and_then(|rows| command_at(rows, *t)),
                ratio_offset_s: c2322.as_ref().and_then(|rows| nearest_timed(rows, *t, 0.20)).map_or(0.0, |(at, _)| at - t),
                shift_map: pick(&c2322, *t, 25).map(|p| u16::from_be_bytes([p[23], p[24]])),
                klaf,
                klafave,
                vtccmd,
                knock,
                vtcabs,
                tatf,
                eruntm,
            });
        }
        if samples.len() < 2 {
            return Err("profile has fewer than two 2610 samples".into());
        }
        let seconds = samples.last().unwrap().t;
        if seconds <= 0.0 || !seconds.is_finite() { return Err("invalid 2610 clock span".into()); }
        let ambient_c = outside.filter(|(t, _)| (t - t0).abs() <= 10.0).map(|(_, c)| c);
        Ok(ReplayTrace { name: name.to_string(), seconds, ambient_c, samples })
    }
}

// The same throttle opening can produce a kickdown or a slower climb.
// Update once per recorded speed sample so the result does not depend on
// how finely the plant subdivides time. No shaft speed or RPM input.
#[derive(Clone, Debug, Default)]
struct PullHistory {
    slow: f64,
    fast: f64,
    opening: f64,
    ready: bool,
    curve: Option<PullCurve>,
    // The throttle group can arrive more often than the shift map. Remember
    // its crossing without inventing a map for any unobserved sample.
    wide_entry: Option<PullCurve>,
    stopped_at: Option<f64>,
    closed_at: Option<f64>,
    // Last high-throttle model target, independent of the measured pulley and ECU command.
    last_open: Option<(f64, f64)>,
    last_sport: bool,
}

fn pull_map(map: Option<u16>) -> bool {
    matches!(map, Some(0x2940 | 0x2A40 | 0x7850))
}

fn ramp(x: f64, low: f64, high: f64) -> f64 {
    ((x - low) / (high - low)).clamp(0., 1.)
}

// Empirical high-load schedules for replay. Fix the branch at tip-in so
// quantized speed steps cannot switch between two trajectories mid-pull.
// Time in seconds, speed in km/h, plate in degrees, rise in units of 9 km/h/s.
#[derive(Clone, Debug)]
struct PullCurve {
    started: f64,
    entry: f64,
    previous_plate: f64,
    fast_rise: f64,
    slow_rise: f64,
    kickdown: f64,
    gradual: f64,
    closed_stab: f64,
}

impl PullCurve {
    fn new(t: f64, speed: f64, plate: f64, history: &PullHistory) -> Self {
        let slow = history.slow / 9.;
        // Fast acceleration before the plate finishes opening distinguishes
        // a kickdown from a gradual climb at the same final throttle angle.
        let demand = slow - 2. * (history.opening - 0.8);
        let rolling = ramp(demand, 0.54, 0.66) * ramp(slow, 0.3, 0.5)
            * (1. - ramp(history.opening, 0.95, 1.));
        let accelerating = ramp(slow, 0.90, 1.10) * (1. - ramp(plate, 74., 80.));
        let rolling = rolling.max(accelerating) * ramp(speed, 38., 41.);
        // A rolling start at 30 km/h can stay on a much taller ratio.
        let launch = if history.stopped_at.is_some_and(|stop| (0.0..=4.0).contains(&(t - stop))) {
            1. - ramp(speed, 30., 36.)
        } else { 0. };
        let gradual = ramp(history.opening, 0.92, 1.) * ramp(plate, 74., 81.) * ramp(slow, 0.22, 0.34);
        // In Drive, a quick stab within ~0.95 s of closed throttle initially
        // loads against the tall coast overdrive ratio (~35 rpm per km/h).
        let closed_stab = match history.closed_at {
            Some(closed) if (0.0..=0.95).contains(&(t - closed)) => {
                (1. - ramp(t - closed, 0.70, 0.95))
                    * (1. - ramp(history.fast / 9., 0.15, 0.35))
                    * ramp(speed, 35., 45.)
            }
            _ => 0.,
        };
        Self {
            started: t, entry: speed, previous_plate: plate,
            fast_rise: history.fast / 9., slow_rise: slow,
            kickdown: rolling.max(launch), gradual, closed_stab,
        }
    }

    fn target(&self, t: f64, speed: f64, sport: bool) -> f64 {
        let dt = (t - self.started).max(0.);
        let transient = (-dt / 0.4).exp();
        let v0 = self.entry;
        let prev = self.previous_plate;
        // Gradual pulls gain about 50 rpm per km/h. Their initial ratio
        // depends on the road speed and throttle just before the map change.
        let boost = (1. - ramp(self.slow_rise, 0.1, 0.65)).max(ramp(prev, 75., 79.) * ramp(v0, 48., 60.)
            * ramp(self.slow_rise, 0.60, 0.75));
        let climb = 4350. + 50. * (speed - 60.) - 38. * (v0 - 40.).max(0.)
            + 760. * ramp(v0, 40., 60.) * boost;
        // Kickdown holds a short ratio up to the plateau. Sport keeps
        // climbing faster once the pulleys start changing ratio.
        let short_ratio = 95. + 9. * (1. - ramp(v0, 30., 45.));
        let plateau = 6035. + (if sport { 17. } else { 5. }) * (speed - 65.).max(0.);
        let kick = (speed * short_ratio).min(plateau).max(2700.)
            - 800. * ramp(v0, 40., 55.) * (1. - ramp(self.slow_rise, 0.8, 1.)) * transient;
        let mut rpm = climb + self.kickdown * (kick - climb);
        // Allow time for a downshift when entering from closed throttle.
        let build = 1300. + 3200. * dt + 1650. * ramp(prev, 5., 60.);
        let lag = (1. - ramp(self.fast_rise, 0.15, 0.55))
            .max((1. - ramp(prev, 45., 57.)) * (1. - ramp(self.fast_rise, 0.55, 0.95)));
        rpm -= lag * (rpm - build).max(0.);

        // A pull starting at highway speed has a taller initial ratio.
        // Use entry speed here, so a launch crossing 90 retains its plateau.
        let high = ramp(v0, 100., 120.);
        let delay = 1120. * high * (1. - ramp(self.fast_rise, 0.10, 0.34))
            + 520. * (1. - ramp(prev, 25., 65.));
        let gain = speed - v0;
        let sustained = 850. * ramp(self.slow_rise, 0.20, 0.40) + 20. * (gain - 6.).max(0.);
        let highway = 1750. + 30. * v0.min(110.) + 60. * gain + high * sustained - delay * transient;
        // An already open throttle on a steady highway climb does not
        // command the same downshift as a sudden tip-in.
        let tall = 360. + 30. * v0 + 85. * gain;
        let highway = highway - self.gradual * (highway - tall).max(0.);
        rpm += ramp(v0, 67., 92.) * (highway - rpm);
        // When the car is already building speed under gradually increasing
        // throttle, the CVT can stay in a tall ratio as the pull map engages.
        let rising = if sport { ramp(self.slow_rise, 0.28, 0.44) } else { ramp(self.slow_rise, 0.23, 0.29) };
        let rolling = ramp(v0, 75., 79.) * (1. - ramp(v0, 96., 102.))
            * ramp(prev, 66., 71.) * rising * (1. - ramp(self.slow_rise, 0.5, 0.65));
        let held = if sport { 40. * v0 + 90. * gain } else { 46. * v0 + 65. * gain };
        rpm -= rolling * (rpm - held).max(0.);
        // A sudden Sport downshift continues to build as the car accelerates.
        if sport {
            rpm += 350. * ramp(v0, 80., 95.) * (1. - ramp(v0, 95., 110.))
                * ramp(gain, 0., 7.) * (1. - ramp(prev, 30., 65.));
        }
        if !sport && self.closed_stab > 0. {
            let coast_ramp = 35. * v0 + 3200. * dt;
            rpm -= self.closed_stab * (rpm - coast_ramp).max(0.);
        }
        rpm.clamp(fit::IDLE_RPM, fit::RPM_MAX)
    }
}

impl PullHistory {
    fn reset(sample: &ReplaySample) -> Self {
        Self {
            opening: ramp(sample.tps_deg, 3., 75.),
            stopped_at: (sample.vsp <= 2.).then_some(sample.t),
            closed_at: (sample.throttle_observed && (0.0..=10.0).contains(&sample.tps_deg)).then_some(sample.t),
            ..Self::default()
        }
    }

    fn observe(&mut self, previous: &ReplaySample, current: &ReplaySample) {
        let dt = current.t - previous.t;
        if dt <= 0.0 || dt > 0.6 || !previous.throttle_observed || !current.throttle_observed
            || previous.tps_deg <= 0.0 || current.tps_deg <= 0.0
        {
            // Only the fact of a recent stop can survive a short missed
            // poll. All throttle, shift and derivative state expires here.
            let stop = self.stopped_at.filter(|_| dt > 0. && dt <= 1.);
            *self = Self::reset(current);
            self.stopped_at = self.stopped_at.or(stop);
            return;
        }
        if current.vsp <= 2. { self.stopped_at = Some(current.t); }
        if current.tps_deg <= 10. { self.closed_at = Some(current.t); }
        let rise = (current.vsp - previous.vsp) / dt;
        self.slow += (rise - self.slow) * (1.0 - (-dt / 1.4).exp());
        self.fast += (rise - self.fast) * (1.0 - (-dt / 0.55).exp());
        let open = ((current.tps_deg - 3.0) / 72.0).clamp(0.0, 1.0);
        self.opening += (open - self.opening) * (1.0 - (-dt / 0.45).exp());
        self.ready = true;
        if current.tps_deg < 75. {
            self.wide_entry = None;
        } else if previous.tps_deg < 75. {
            self.wide_entry = Some(PullCurve::new(current.t, current.vsp, previous.tps_deg, self));
        }
        if self.last_open.is_some_and(|(at, _)| current.t - at > 2.75) {
            self.last_open = None;
        }
        if !pull_map(current.shift_map) {
            self.curve = None;
            // Keep a release in progress across missing map reports only.
            if current.shift_map.is_some() || open >= 0.85 { self.last_open = None; }
            return;
        }
        if previous.shift_map != current.shift_map {
            // Drive can change between 2940 and 2A40 as the pedal is
            // released. Only keep the release tail within the same range.
            if self.last_sport != (current.shift_map == Some(0x7850)) {
                self.last_open = None;
            }
            // Use a continuous wide-open throttle history only when the
            // preceding map was missing. A known map change starts a new pull.
            self.curve = self.wide_entry.as_ref()
                .filter(|curve| previous.shift_map.is_none() && current.t - curve.started <= 6.)
                .cloned()
                .or_else(|| Some(PullCurve::new(current.t, current.vsp, previous.tps_deg, self)));
        }
        if open >= 0.85 {
            self.last_sport = current.shift_map == Some(0x7850);
            self.last_open = self.curve.as_ref().filter(|c| c.entry >= 25.).map(|c| {
                (current.t, c.target(current.t, current.vsp, current.shift_map == Some(0x7850)))
            });
        }
    }

    fn driver_rpm(&self, sample: &ReplaySample, age: f64, rpm: f64) -> f64 {
        let estimate = rpm + self.adjustment(sample, age, rpm);
        let Some(curve) = &self.curve else { return estimate; };
        if age > 0.6 || !pull_map(sample.shift_map) || !sample.throttle_observed
            || !(15.0..=160.0).contains(&sample.vsp) { return estimate; }
        let open = ramp(sample.tps_deg, 3., 75.);
        let elapsed = (sample.t - curve.started).max(0.);
        let onset = ramp(curve.entry, 65., 95.) * (1. - ramp(curve.fast_rise, 0.12, 0.50));
        let weight = ramp(curve.entry, 14., 20.) * ramp(open, 0.62, 0.90)
            * (1. - 0.5 * onset * (-elapsed / 0.4).exp());
        let target = curve.target(sample.t, sample.vsp, sample.shift_map == Some(0x7850));
        let mut result = estimate + weight * (target - estimate);
        // The pulleys unwind after lift-off. Anchor to the last predicted
        // open-throttle target once, never to the recorded or assisted rpm.
        if let Some((at, last)) = self.last_open.filter(|_| open < 0.85) {
            let dt = sample.t - at;
            // Sport holds the short ratio longer after high-speed lift-off.
            // A full lift in Drive can unwind all the way to cruising rpm.
            let fall_rate = if self.last_sport {
                2000. - 1600. * ramp(sample.vsp, 125., 135.)
            } else { 2000. };
            let drop = fall_rate * (dt - 0.40).max(0.) * (1. - ramp(open, 0.18, 0.60));
            let floor = if self.last_sport { 30. } else { 16. };
            let unwind = (last - drop).max(floor * sample.vsp);
            let hold = 0.85 * (1. - ramp(dt, 1.05, 1.50)) * ramp(last, 2400., 3400.);
            let hold = if !self.last_sport && open < 0.18 {
                hold.max((1. - ramp(dt, 2.25, 2.75)) * ramp(last, 4500., 5500.))
            } else { hold };
            result += hold * (unwind - result);
        }
        result.clamp(fit::IDLE_RPM, fit::RPM_MAX)
    }

    // THICMD is the ECU's idle throttle target. It tracks engine operation
    // even under load. Report this fitted reconstruction separately from the
    // speed/throttle model, which does not see the command or pulley ratio.
    fn command_rpm(&self, sample: &ReplaySample, age: f64) -> Option<f64> {
        if !self.ready || age > 0.22 || !sample.throttle_observed || !pull_map(sample.shift_map)
            || !(25.0..=160.0).contains(&sample.vsp) { return None; }
        let h = sample.throttle_command.filter(|v| (2.0..=11.0).contains(v))?;
        let open = ((sample.tps_deg - 3.0) / 72.0).clamp(0.0, 1.0);
        let rpm = 873.26 + 432.99 * h + 91.91 * (h - 3.5).max(0.) + 179.51 * (h - 5.8).max(0.)
            - 282.95 * (h - 7.5).max(0.) - 286.55 * (h - 9.).max(0.) + 919.67 * (h - 10.).max(0.)
            + 92.67 * sample.vsp / 75. - 362.68 * open + 570.33 * self.opening;
        Some(rpm.clamp(fit::IDLE_RPM, fit::RPM_MAX))
    }

    fn adjustment(&self, sample: &ReplaySample, age: f64, rpm: f64) -> f64 {
        if !self.ready || age > 0.6 || rpm >= 6100.0 || !(25.0..=160.0).contains(&sample.vsp)
            || !matches!(sample.shift_map, Some(0x2940 | 0x2A40 | 0x7850))
        {
            return 0.0;
        }
        // Ridge fit on 364 pull samples. Speed in units of 75 km/h,
        // acceleration in units of 9 km/h/s. Keep the existing launch
        // curve and taper the blend before its high-speed plateau.
        let x = sample.vsp / 75.0;
        let sport = if sample.shift_map == Some(0x7850) { 1.0 } else { 0.0 };
        let open = ((sample.tps_deg - 3.0) / 72.0).clamp(0.0, 1.0);
        let estimate = -517.76 + 2192.97 * x + 557.27 * x.min(0.85) + 138.96 * sport
            + 1481.53 * self.slow / 9.0 + 324.68 * self.fast / 9.0 - 533.99 * open + 1816.45 * self.opening;
        let delta = estimate.clamp(fit::IDLE_RPM, fit::RPM_MAX) - rpm;
        let end = if delta > 0.0 { 6100.0 } else { 5500.0 };
        delta * 0.5 * ((end - rpm) / 800.0).clamp(0.0, 1.0)
    }
}

/// Replay driver: feeds a recorded drive's speed/pedal into the plant as the "driver input".
#[derive(Clone, Debug)]
pub struct ReplayDriver {
    pub trace: ReplayTrace,
    cursor: usize,
    pull: PullHistory,
}

impl ReplayDriver {
    fn ratio_at(&self, t: f64) -> Option<f64> {
        let cur = &self.trace.samples[self.cursor];
        let ratio = cur.pulley_ratio?;
        let age = (t - cur.t).max(0.0);
        if let Some(next) = self.trace.samples.get(self.cursor + 1) {
            let span = next.t - cur.t;
            if let Some(end) = next.pulley_ratio.filter(|_| span > 0.0 && span <= 0.6 && next.shift_map == cur.shift_map) {
                return Some(ratio + (end - ratio) * (age / span).min(1.0));
            }
        }
        (age - cur.ratio_offset_s <= 0.20 + 1e-8).then_some(ratio)
    }

    /// (speed km/h, throttle %) at plant time `t`, linear between the surrounding recorded samples; the last
    /// sample holds forever, and the third return turns true once the trace is exhausted.
    pub fn at(&mut self, t: f64) -> (f64, f64, bool) {
        let s = &self.trace.samples;
        while self.cursor + 1 < s.len() && s[self.cursor + 1].t <= t + 1e-8 {
            self.pull.observe(&s[self.cursor], &s[self.cursor + 1]);
            self.cursor += 1;
        }
        let ended = t >= s[s.len() - 1].t;
        let cur = &s[self.cursor];
        let (v0, p0) = (cur.vsp, (cur.tps_deg - 3.0) / 0.72);
        let Some(next) = s.get(self.cursor + 1) else {
            return (v0, p0.clamp(0.0, 100.0), ended);
        };
        let span = (next.t - cur.t).max(1e-9);
        let x = ((t - cur.t) / span).clamp(0.0, 1.0);
        let v = v0 + (next.vsp - v0) * x;
        let p1 = (next.tps_deg - 3.0) / 0.72;
        let p = p0 + (p1 - p0) * x;
        (v, p.clamp(0.0, 100.0), ended)
    }
}

/// The live vehicle state: physical channels (SI-ish, rounded only when encoded) and driver/route inputs.
#[derive(Clone, Debug)]
pub struct TwinState {
    /// Monotonic simulated time since reset (s).
    pub t: f64,
    /// Autonomous route on (default), a recorded-drive replay, or manual driver inputs.
    pub auto_route: bool,
    /// Ignition on / engine running (no separate starter model; off stops the engine and drops rpm to 0).
    pub ignition: bool,
    pub gear: Gear,
    /// Driver/route accelerator pedal, 0..100 %.
    pub throttle: f64,
    /// Driver/route brake pedal, 0..100 %.
    pub brake: f64,
    /// Vehicle speed, km/h.
    pub speed_kmh: f64,
    /// Engine speed, rpm.
    pub rpm: f64,
    /// Engine coolant temperature, degC.
    pub coolant_c: f64,
    /// CVT fluid temperature, degC.
    pub atf_c: f64,
    /// Intake air temperature, degC.
    pub iat_c: f64,
    /// The chain's raw temperature index (`2610` byte 12), a slow filter over ~2*IAT+24.
    pub ta_index: f64,
    /// Barometric pressure, kPa (measured 101 kPa in both drives; no altitude model).
    pub baro_kpa: f64,
    /// Fuel tank level, % (starts at the recorded 92.2 %).
    pub fuel_pct: f64,
    /// Fuel burned since reset, cc.
    pub fuel_used_cc: f64,
    /// Odometer (meter cluster `OUT_ODO`), km.
    pub odo_km: f64,
    /// Trip distance since reset, km.
    pub trip_km: f64,
    /// PCM engine run time (`ERUNTM`), s.
    pub engine_run_s: f64,
    /// Mass airflow, g/s (fitted pumping model; during fuel cut the measured pumping airflow).
    pub maf_g_s: f64,
    /// Short-term fuel trim multiplier (measured mean 1.0095, sd 0.028).
    pub stft: f64,
    /// Long-term fuel trim multiplier.
    pub ltft: f64,
    /// Spark advance reported on `IG`/`IGENAN` (before/after the modelled knock retard), deg.
    pub ignition_deg: f64,
    /// Knock retard currently reported (`KNRTD`), deg.
    pub knock_deg: f64,
    /// Intake cam actual angle (`VTCABSA`/`EXVTCABSAEA`), deg.
    pub vtc_deg: f64,
    /// Intake cam commanded angle (`VTCCMD`/`EXVTCCMDEA`), deg.
    pub vtc_cmd_deg: f64,
    /// Deceleration fuel cut active.
    pub fuel_cut: bool,
    /// Battery voltage, V.
    pub battery_v: f64,
    /// Longitudinal acceleration, g.
    pub accel_g: f64,
    /// Lateral acceleration (simple steering model), g.
    pub lateral_g: f64,
    /// Steering wheel angle, deg (simple sinusoidal model while moving).
    pub steering_deg: f64,
    /// CVT pulley ratio (input/output), unitless.
    pub cvt_ratio: f64,
    /// If true, an ECU overlay advances the state from wall-clock elapsed time when read (live simulation).
    pub use_wall: bool,
    /// When set, the plant follows a recorded drive instead of the route or manual inputs.
    pub replay: Option<ReplayDriver>,
    // Parallel estimate for the same inputs with recorded pulley ratio withheld.
    unassisted_rpm: f64,
    replay_rise: f64,
    last_accel_mps2: f64,
    last_speed_kmh: f64,
}

impl Default for TwinState {
    fn default() -> Self {
        TwinState {
            t: 0.0,
            auto_route: true,
            ignition: true,
            gear: Gear::Drive,
            throttle: 0.0,
            brake: 0.0,
            speed_kmh: 0.0,
            rpm: 824.0,
            coolant_c: 73.0,
            atf_c: 65.0,
            iat_c: 56.0,
            ta_index: 78.0,
            baro_kpa: fit::BARO_KPA,
            fuel_pct: FUEL_PCT_START,
            fuel_used_cc: 0.0,
            odo_km: ODO_METER_START_KM,
            trip_km: 0.0,
            engine_run_s: ENGINE_RUN_START_S,
            maf_g_s: 2.9,
            stft: fit::STFT_MEAN,
            ltft: fit::LTFT_MEAN,
            ignition_deg: 8.0,
            knock_deg: 0.0,
            vtc_deg: 0.0,
            vtc_cmd_deg: 0.0,
            fuel_cut: false,
            battery_v: 14.0,
            accel_g: 0.0,
            lateral_g: 0.0,
            steering_deg: 0.0,
            cvt_ratio: 169.0 / 64.0,
            unassisted_rpm: 824.0,
            replay_rise: 0.0,
            use_wall: true,
            replay: None,
            last_accel_mps2: 0.0,
            last_speed_kmh: 0.0,
        }
    }
}

/// Shared handle used by simulated ECU overlays, tests and the `hondascan-twin` console.
pub type TwinHandle = Arc<Mutex<TwinState>>;

/// Make the default twin (autonomous warm-up/drive cycle, wall clock enabled for live reads).
pub fn new_twin() -> TwinHandle {
    Arc::new(Mutex::new(TwinState::default()))
}

/// The route at time `t`: (speed km/h, acceleration m/s^2, throttle %, brake %).
pub fn route_at(t: f64) -> (f64, f64, f64, f64) {
    let mut t = t.rem_euclid(ROUTE_CYCLE_S);
    let mut v0 = 0.0f64;
    for (dur, v1) in ROUTE {
        if t < dur {
            let x = t / dur;
            let s = x * x * (3.0 - 2.0 * x);
            let v = v0 + (v1 - v0) * s;
            let dv = (v1 - v0) / 3.6;
            let accel = dv * 6.0 * x * (1.0 - x) / dur;
            let (throttle, brake) = if accel < -0.05 {
                (0.0, (-accel * 18.0 + 4.0).clamp(0.0, 100.0))
            } else if accel > 0.02 {
                ((8.0 + accel * 22.0 + v * 0.06).clamp(0.0, 90.0), 0.0)
            } else if v > 0.5 {
                ((4.0 + v * 0.06).clamp(0.0, 25.0), 0.0)
            } else {
                (0.0, if v > 0.0 { 10.0 } else { 0.0 })
            };
            return (v.clamp(0.0, 180.0), accel, throttle, brake);
        }
        t -= dur;
        v0 = v1;
    }
    (0.0, 0.0, 0.0, 0.0)
}

fn drag_force(v_ms: f64) -> f64 {
    // 0.5 * rho * Cd * A with rho 1.2 kg/m^3, Cd 0.28, A 2.2 m^2
    0.5 * 1.2 * 0.28 * 2.2 * v_ms * v_ms
}

const MASS_KG: f64 = 1520.0;
const ROLLING_N: f64 = 150.0;

impl TwinState {
    pub fn new() -> TwinState {
        TwinState::default()
    }

    /// Re-enable the autonomous drive cycle from the current time.
    pub fn set_auto(&mut self, on: bool) {
        self.auto_route = on;
        if on {
            self.replay = None;
        }
    }

    /// Manual accelerator (leaves the autonomous route and any replay).
    pub fn set_throttle(&mut self, pct: f64) {
        self.auto_route = false;
        self.replay = None;
        self.throttle = pct.clamp(0.0, 100.0);
    }

    /// Manual brake (leaves the autonomous route and any replay).
    pub fn set_brake(&mut self, pct: f64) {
        self.auto_route = false;
        self.replay = None;
        self.brake = pct.clamp(0.0, 100.0);
    }

    /// Manual gear selection (leaves the autonomous route and any replay).
    pub fn set_gear(&mut self, gear: Gear) {
        self.auto_route = false;
        self.replay = None;
        self.gear = gear;
    }

    /// Ignition/engine on or off. Off drops throttle to zero and, if the car stops later, rpm follows.
    pub fn set_ignition(&mut self, on: bool) {
        self.ignition = on;
        if !on {
            self.throttle = 0.0;
            self.fuel_cut = false;
        }
    }

    /// Replay speed, throttle, pedal and shift-map inputs. Reset to the recorded starting conditions.
    /// Rebase the plant clock so the replay starts at t = 0.
    pub fn set_replay(&mut self, mut trace: ReplayTrace) {
        let t0 = trace.samples[0].t;
        for s in &mut trace.samples {
            s.t -= t0;
        }
        // A second replay must start from the same state, even after manual driving.
        let wall = self.use_wall;
        *self = Self::new();
        self.use_wall = wall;
        let first = &trace.samples[0];
        self.speed_kmh = first.vsp;
        // One startup frame had zero-filled ECT and IAT with the engine stopped.
        // Seed only from valid data at startup. Preserve all observations for scoring.
        let temperatures = trace.samples.iter().take_while(|r| r.t <= 3.0)
            .find(|r| !(r.ect == -40.0 && r.iat == -40.0 && r.rpm == 0.0)).unwrap_or(first);
        self.coolant_c = temperatures.ect;
        self.iat_c = temperatures.iat;
        self.atf_c = first.tatf.unwrap_or(self.atf_c);
        self.ta_index = first.ta;
        self.engine_run_s = first.eruntm.unwrap_or(ENGINE_RUN_START_S);
        self.rpm = first.rpm;
        self.unassisted_rpm = first.rpm;
        self.throttle = ((first.tps_deg - 3.0) / 0.72).clamp(0.0, 100.0);
        let pull = PullHistory::reset(first);
        self.replay = Some(ReplayDriver { trace, cursor: 0, pull });
        self.auto_route = false;
        self.ignition = true;
        self.gear = Gear::Drive;
        self.t = 0.0;
    }

    /// Stop/resume wall-clock advancement of the state when ECUs are read.
    pub fn use_wall(&mut self, on: bool) {
        self.use_wall = on;
    }

    /// Advance the plant by `dt` seconds in at most 50 ms sub-steps, so fuel/distance integration is stable.
    pub fn advance(&mut self, dt: f64) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let mut left = dt.min(3600.0);
        while left > 1e-9 {
            let step = left.min(0.05);
            self.step(step);
            left -= step;
        }
    }

    /// Advance by wall-clock elapsed seconds when `use_wall` is on; never rewinds.
    pub fn advance_to_wall(&mut self, elapsed: f64) {
        if self.use_wall && elapsed.is_finite() && elapsed > self.t {
            self.advance((elapsed - self.t).min(60.0));
            self.t = self.t.max(elapsed);
        }
    }

    fn engine_load(&self) -> f64 {
        (self.throttle / 100.0 * 0.9 + self.last_accel_mps2.max(0.0) * 0.12).clamp(0.06, 1.0)
    }

    /// Manifold absolute pressure from the ideal-gas volumetric relation
    /// (fitted on 88,201 recorded 2610 frames across 14 drives; 14-fold LOOCV
    /// MAE 2.67 kPa vs 8.56 kPa for the previous RPM/TPS polynomial).
    pub fn indicated_map_kpa(&self) -> f64 {
        if !self.ignition || self.rpm < 100.0 {
            return self.baro_kpa;
        }
        let rpmk = self.rpm / 1000.0;
        let gpr = self.maf_g_s * 60.0 / self.rpm;
        let t_scale = (self.iat_c + 273.15) / 293.15;
        (7.6999 + 18.5468 * gpr + 2.2694 * rpmk - 0.8204 * rpmk * rpmk + 55.6442 * gpr * t_scale)
            .clamp(10.0, 105.0)
    }

    /// Fitted spark-advance plane (deg BTDC) at the current operating point — the fallback when no flashed
    /// block is attached. Pooled MAE 5.65 deg warm / 3.15 deg in fuel cut against the recording's IGENAN.
    pub fn fitted_ignition_deg(&self) -> f64 {
        let rpmk = self.rpm / 1000.0;
        let map = self.indicated_map_kpa();
        if self.fuel_cut {
            fit::IG_FC_B + fit::IG_FC_RPMK * rpmk + fit::IG_FC_MAP * map + fit::IG_FC_IAT * self.iat_c
        } else {
            fit::IG_B + fit::IG_RPMK * rpmk + fit::IG_MAP * map + fit::IG_IAT * self.iat_c
        }
    }

    fn step(&mut self, dt: f64) {
        self.t += dt;
        let old_speed = self.speed_kmh;
        let old_v = old_speed / 3.6;
        let dt = dt.max(1e-9);

        if self.ignition && self.auto_route {
            let (v, a, throttle, brake) = route_at(self.t);
            self.speed_kmh = v;
            self.throttle = throttle;
            self.brake = brake;
            self.gear = Gear::Drive;
            self.last_accel_mps2 = a;
        } else if let Some(driver) = self.replay.as_mut() {
            // Follow the recorded driver inputs. The RPM model below also accepts a matched pulley ratio.
            let (v, pedal, _ended) = driver.at(self.t);
            self.speed_kmh = v;
            self.throttle = pedal;
            self.brake = 0.0;
            self.gear = Gear::Drive;
            self.last_accel_mps2 = if dt > 1e-6 { (v / 3.6 - old_v) / dt } else { 0.0 };
        } else {
            let mut v = old_v;
            if self.ignition {
                let load = self.throttle / 100.0;
                // Tractive force limited by a 4000 N launch/torque ceiling and ~120 kW at speed.
                let max_force = 4000.0f64.min(120_000.0 / v.max(2.0));
                let drive = match self.gear {
                    Gear::Drive | Gear::Sport => load * max_force,
                    Gear::Reverse => -load * 2500.0,
                    Gear::Park | Gear::Neutral => 0.0,
                };
                let braking = (self.brake / 100.0 * 8.0 * MASS_KG) * v.signum();
                let resist = drag_force(v) * v.signum() + ROLLING_N * v.signum();
                let a = (drive - braking - resist) / MASS_KG;
                v += a * dt;
                if v.abs() < 0.02 || (old_v == 0.0 && drive == 0.0) {
                    v = 0.0;
                }
                // Brake/rolling cannot pull the car backwards through zero.
                if old_v >= 0.0 && v < 0.0 && self.gear != Gear::Reverse {
                    v = 0.0;
                }
                if old_v <= 0.0 && v > 0.0 && self.gear == Gear::Reverse {
                    v = 0.0;
                }
                self.speed_kmh = (v * 3.6).clamp(-40.0, 220.0);
                self.last_accel_mps2 = if dt > 1e-6 { (v - old_v) / dt } else { 0.0 };
            } else {
                // Engine off: only brakes and rolling resistance, never forward drive.
                let v_abs = v.abs();
                let decel = (self.brake / 100.0 * 8.0 + 0.15).max(0.0) + 0.37 * v_abs * v_abs / MASS_KG;
                let new_abs = (v_abs - decel * dt).max(0.0);
                let new_v = new_abs * v.signum();
                self.speed_kmh = (new_v * 3.6).clamp(-40.0, 220.0);
                self.last_accel_mps2 = (new_v - old_v) / dt;
                self.throttle = 0.0;
                self.brake = self.brake.clamp(0.0, 100.0);
            }
        }
        let speed = self.speed_kmh.abs();
        let accel = self.last_accel_mps2;

        let plate_delta = self.throttle * 0.72;
        let inputs = self.replay.as_ref().map(|d| &d.trace.samples[d.cursor]);
        let pedal = inputs.and_then(|r| r.pedal_pct);
        let map_word = inputs.filter(|r| self.t - r.t <= 0.6).and_then(|r| r.shift_map);
        let shift = map_word.map(|map| map >> 8);
        let loaded = map_word.map_or(matches!(self.gear, Gear::Drive | Gear::Sport) && self.throttle >= 75.0,
            |word| matches!(word, 0x2940 | 0x2A40 | 0x7850));
        let ratio = self.replay.as_ref().and_then(|d| d.ratio_at(self.t));
        let rise = self.replay.as_ref().map(|d| {
            // Low-pass the derivative of whole-km/h VSP over about 0.8 s.
            // Never carry the last pull across a gap in the recorded driver.
            let cur = &d.trace.samples[d.cursor];
            if self.t - cur.t > 0.6 {
                self.replay_rise = 0.0;
            } else {
                self.replay_rise += (accel * 3.6 - self.replay_rise) * (dt / 0.8).min(1.0);
            }
            self.replay_rise
        });
        let high = shift.map_or(self.gear == Gear::Sport, |m| matches!(m, 0x70 | 0x78));
        let rpm_target = if self.ignition {
            let idle = fit::IDLE_RPM + 120.0 * (1.0 - (self.coolant_c / 80.0).clamp(0.0, 1.0));
            let cruise = fit::rpm(speed, plate_delta, high);
            let target = if loaded {
                let pull = fit::pull_rpm(speed, plate_delta, cruise, rise);
                // In manual simulation, vary the pulley ratio to hold the Drive
                // plateau. The 2940 pulls reached about 6100 rpm at 65–85 km/h,
                // while 7850 kept climbing. Recorded maps retain their own curve.
                if self.replay.is_none() && self.gear == Gear::Drive { pull.min(6100.0) } else { pull }
            } else {
                cruise
            };
            target.clamp(idle, fit::RPM_MAX)
        } else {
            0.0
        };
        // Engine speed falls more slowly as the pulleys unwind after a pull.
        let follow = |rpm: f64| {
            if !self.ignition { return 0.0; }
            let rate = if rpm > 3500.0 && rpm_target < rpm { 1.2 } else { 4.0 };
            rpm + (rpm_target - rpm) * (dt * rate).min(1.0)
        };
        self.unassisted_rpm = follow(self.unassisted_rpm);
        if let Some(driver) = &self.replay {
            // Keep the independent lag state running during assisted samples.
            // A missing ratio must not feed the last measured ratio back in.
            self.rpm = if let Some(r) = ratio.filter(|_| self.ignition) {
                (speed * fit::NVEL_PER_KMH * r).clamp(fit::IDLE_RPM, fit::RPM_MAX)
            } else if self.ignition {
                let sample = &driver.trace.samples[driver.cursor];
                let age = self.t - sample.t;
                driver.pull.command_rpm(sample, age)
                    .unwrap_or_else(|| driver.pull.driver_rpm(sample, age, self.unassisted_rpm))
            } else {
                0.0
            };
        } else {
            self.rpm = follow(self.rpm);
        }

        // Use the observed pedal release and coast map when available. The
        // autonomous/manual plant has only the simulated pedal and acceleration.
        self.fuel_cut = self.ignition && match (shift, pedal) {
            (Some(map), Some(pedal)) => matches!(map, 0x20 | 0x70) && pedal < 0.5 && speed > 25.0,
            _ => self.throttle < 1.0 && speed > 5.0 && accel < -0.8,
        };
        let rpmk = self.rpm / 1000.0;
        let air_g_s = if !self.ignition {
            0.0
        } else if self.fuel_cut {
            fit::MAF_FC_B + fit::MAF_FC_RPMK * rpmk
        } else {
            let flow = fit::airflow(rpmk, plate_delta).max(fit::MAF_IDLE_FLOOR);
            // Full-load samples cluster near 1.30 g/rev. Avoid extrapolating
            // the cruise airflow plane past the observed cylinder filling.
            if loaded && plate_delta > 32.0 { flow.min(21.8 * rpmk) } else { flow }
        };
        self.maf_g_s = air_g_s;
        // lambda ~1 at the measured trims (KLAF 1.0095, KLAFAVE ~0.99); gasoline 0.745 g/cc.
        let fuel_g_s = if !self.ignition || self.fuel_cut { 0.0 } else { air_g_s / 14.7 * self.stft * self.ltft };
        self.fuel_used_cc += fuel_g_s / 0.745 * dt;
        self.fuel_pct = (FUEL_PCT_START - self.fuel_used_cc / FUEL_TANK_CC * 100.0).clamp(0.0, 100.0);

        let avg_speed = (old_speed.abs() + speed) / 2.0;
        let km = avg_speed * dt / (3600.0 * VSP_PER_ODO);
        self.odo_km += km;
        self.trip_km += km;
        if self.ignition {
            self.engine_run_s += dt;
        }

        // Thermal targets fitted to seven recorded drives. Only the initial
        // temperatures, outside air, speed, throttle and shift map are inputs.
        let ambient = self.replay.as_ref().and_then(|r| r.trace.ambient_c).unwrap_or(fit::AMBIENT_C);
        if self.ignition {
            let moving = (speed / 30.0).min(1.0);
            let demand = (plate_delta / 24.0).min(1.0);
            let high_map = if high { 1.0 } else { 0.0 };
            let ect_target = 85.0 - 3.7 * (speed / 55.0).min(1.0);
            let idle_tau = if self.coolant_c < 60.0 { 1200.0 } else { 525.0 };
            let rate = 1.0 / idle_tau + moving / 170.0 + demand / 78.0;
            self.coolant_c += (ect_target - self.coolant_c) * (dt * rate).min(1.0);

            // Oil warms through coolant exchange and drivetrain load. Airflow
            // cools the intake sooner than the fluid, especially after idle.
            let coolant = (self.coolant_c - 80.0) / 40.0;
            let air = (ambient - 20.0) / 10.0;
            let atf_target = 84.90 + 34.92 * coolant - 19.70 * moving + 0.1123 * speed
                + 7.17 * high_map + 22.53 * demand + 5.86 * air;
            let atf_rate = (1.0 + 0.7 * (moving + high_map)) / 1100.0;
            self.atf_c += (atf_target.max(ambient) - self.atf_c) * (dt * atf_rate).min(1.0);
            let iat_target = 37.29 + 12.26 * coolant - 10.48 * moving - 0.0358 * speed
                + 0.36 * high_map + 1.33 * demand + 7.43 * air;
            self.iat_c += (iat_target.max(ambient) - self.iat_c) * (dt * (1.0 / 200.0 + moving / 110.0)).min(1.0);
        } else {
            self.coolant_c += (ambient - self.coolant_c) * (dt / 900.0).min(1.0);
            self.atf_c += (ambient - self.atf_c) * (dt / 900.0).min(1.0);
            self.iat_c += (ambient - self.iat_c) * (dt / 120.0).min(1.0);
        }
        self.coolant_c = self.coolant_c.clamp(-40.0, 130.0);
        self.atf_c = self.atf_c.clamp(-40.0, 150.0);
        self.iat_c = self.iat_c.clamp(-40.0, 100.0);
        self.ta_index = fit::ta_from_iat(self.iat_c);

        let ripple = 0.02 * (self.t * 0.7).sin();
        self.stft = fit::STFT_MEAN + 0.02 * (self.t * 2.0 * PI / 6.0).sin() + 0.008 * (self.t * 0.9).sin();
        self.ltft = fit::LTFT_MEAN + 0.013 * (self.t * 2.0 * PI / 90.0).sin();

        self.battery_v = if self.ignition {
            (fit::VB_B + fit::VB_RPMK * rpmk - 0.0017 * self.throttle + ripple).clamp(13.2, 14.8)
        } else {
            (12.45 + 0.15 * (1.0 - (self.t * 0.001).min(1.0))).clamp(11.8, 12.8)
        };

        self.knock_deg = if self.ignition && !self.fuel_cut && (900.0..=fit::RPM_MAX).contains(&self.rpm) {
            // Plate angle alone overstates retard at light cruise. Median KNRTD
            // was 0 degrees at 0.4-0.5 g/rev, 0.5 at 0.5-0.6 and 6 at 0.6-0.7.
            let grams_per_rev = self.maf_g_s * 60.0 / self.rpm;
            let weight = ((grams_per_rev - 0.54) / 0.11).clamp(0.0, 1.0);
            (fit::retard(3.0 + plate_delta) * weight).clamp(0.0, fit::KNOCK_MAX)
        } else { 0.0 };
        // The measured spark response already includes retard. Never subtract KNRTD again.
        let (command, _spark) = fit::cam_and_spark(speed, pedal.unwrap_or(self.throttle), high);
        self.ignition_deg = if self.ignition && self.rpm > 100.0 {
            let gpr = self.maf_g_s * 60.0 / self.rpm;
            let closed = pedal.unwrap_or(self.throttle) < 0.5;
            fit::spark_advance(rpmk, gpr, speed, high, closed)
        } else {
            self.fitted_ignition_deg().clamp(-10.0, 60.0)
        };
        self.vtc_cmd_deg = if self.ignition { command } else { 0.0 };
        // First-order cam response, about a quarter second behind the demand.
        self.vtc_deg += (self.vtc_cmd_deg - self.vtc_deg) * (dt * 4.0).min(1.0);

        self.accel_g = accel / 9.80665;
        let steer_amp = 9.0 * (speed / 60.0).clamp(0.0, 1.0);
        self.steering_deg = steer_amp * (self.t * 0.13).sin();
        let yaw_gain = (speed / 3.6).powi(2) * (self.steering_deg.to_radians() / 2.8) / 9.80665;
        self.lateral_g = yaw_gain.clamp(-1.2, 1.2);

        let wheel_pulse = speed * fit::NVEL_PER_KMH;
        self.cvt_ratio = if wheel_pulse > 1.0 && self.rpm > 1.0 {
            (self.rpm / wheel_pulse).clamp(0.35, 170.0 / 64.0)
        } else {
            169.0 / 64.0
        };
        self.last_speed_kmh = self.speed_kmh;
    }

    /// A compact JSON view of the plant (also the output of the `state` console op).
    pub fn summary_json(&self) -> Value {
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        json!({
            "t": r(self.t),
            "auto_route": self.auto_route,
            "replaying": self.replay.is_some(),
            "ignition": self.ignition,
            "gear": self.gear.label(),
            "speed_kmh": r(self.speed_kmh),
            "rpm": r(self.rpm),
            "throttle_pct": r(self.throttle),
            "brake_pct": r(self.brake),
            "coolant_c": r(self.coolant_c),
            "atf_c": r(self.atf_c),
            "iat_c": r(self.iat_c),
            "ta_index": r(self.ta_index),
            "baro_kpa": r(self.baro_kpa),
            "fuel_pct": r(self.fuel_pct),
            "fuel_used_cc": r(self.fuel_used_cc),
            "odo_km": r(self.odo_km),
            "meter_mi": (self.odo_km / crate::trip::KM_PER_MI).floor(),
            "dstodo_km": r(ODO_PCM_START_KM + self.trip_km),
            "trip_km": r(self.trip_km),
            "engine_run_s": r(self.engine_run_s),
            "maf_g_s": r(self.maf_g_s),
            "stft": r(self.stft),
            "ltft": r(self.ltft),
            "ignition_deg": r(self.ignition_deg),
            "knock_deg": r(self.knock_deg),
            "vtc_deg": r(self.vtc_deg),
            "vtc_cmd_deg": r(self.vtc_cmd_deg),
            "fuel_cut": self.fuel_cut,
            "battery_v": r(self.battery_v),
            "accel_g": r(self.accel_g),
            "lateral_g": r(self.lateral_g),
            "steering_deg": r(self.steering_deg),
            "cvt_ratio": r(self.cvt_ratio),
        })
    }

    /// Raw overlay writes for one DID, using the database's signal layouts and converter scales.
    pub fn values(&self, did: u16) -> Values {
        let mut m: Values = BTreeMap::new();
        let mut put = |off: usize, bytes: Vec<u8>| {
            m.insert((did, off), bytes);
        };
        let u = |v: f64, n: usize| -> Vec<u8> {
            let max = if n >= 8 { u64::MAX as f64 } else { ((1u64 << (8 * n)) - 1) as f64 };
            let x = v.round().clamp(0.0, max) as u64;
            x.to_be_bytes()[8 - n..].to_vec()
        };
        let i = |v: f64| -> Vec<u8> { (v.round().clamp(-32768.0, 32767.0) as i16).to_be_bytes().to_vec() };
        let speed = self.speed_kmh.abs();
        let load = self.engine_load();
        let map = self.indicated_map_kpa();
        match did {
            0x2610 => {
                put(6, u(self.rpm / 0.25, 2)); // NE, 0.25 rpm/bit
                put(8, u(self.throttle * 2.55, 1)); // ABSTH, raw*100/255
                put(11, u(self.coolant_c + 40.0, 1)); // ECT, raw-40
                put(12, u(self.ta_index, 1)); // the chain's raw temperature index (measured 78..138)
                put(13, u(self.iat_c + 40.0, 1)); // IAT, raw-40
                put(15, u(map, 1)); // MAP kPa
                put(17, u(self.baro_kpa, 1)); // BARO kPa
                put(18, u(speed, 1)); // VSP km/h
                put(21, u((self.ignition_deg + 64.0) / 0.5, 1)); // IG raw*0.5-64
                put(22, u(self.battery_v / 0.1, 1)); // VB raw*0.1 V
                put(23, u((self.battery_v - 12.0).clamp(0.0, 2.4) * 40.0, 1)); // ACGF approx %
                // TOUT, converter 75 (4 us/count). Fitted on 77,455 positive
                // 2610 frames across 14 drives (14-fold LOOCV MAE 0.169 ms,
                // bias +0.002 ms). Zero on decel fuel cut / engine off.
                let pulse = if self.ignition && !self.fuel_cut && self.rpm > 100.0 {
                    let gpr = self.maf_g_s * 60.0 / self.rpm;
                    let ms = (1.0709 + 2.4719 * gpr - 0.0980 * (self.rpm / 1000.0)).max(0.0);
                    ms / 0.004
                } else { 0.0 };
                put(24, u(pulse, 2));
                put(34, u(self.maf_g_s / 0.01, 2)); // GAIR 0.01 g/s
                // PBAENAN is manifold pressure, not baro (converter PBAENAN_MAP_for_CANFI; measured frames
                // track MAP byte 15 with correlation 0.9997): raw = kPa * 7.50062 * 10.
                put(48, i(map * 75.0062));
                put(50, i(self.ignition_deg * 10.0)); // IGENAN i16 /10 deg
            }
            0x2611 => {
                put(8, u(1.0 / 0.0000305, 2)); // LAMBDA ~1.0 (closed loop)
                put(10, u(self.stft * 128.0, 1)); // KLAF raw/128
                put(11, u(self.ltft * 128.0, 1)); // KLAFAVE raw/128
            }
            0x2612 => {
                let app = self.replay.as_ref().and_then(|d| d.trace.samples[d.cursor].pedal_pct).unwrap_or(self.throttle);
                put(8, u(app / 0.005, 2)); // APP %
                put(12, u((3.0 + self.throttle * 0.72) / 0.005, 2)); // RELTHW throttle angle deg
                put(14, u((3.0 + self.throttle * 0.75) / 0.005, 2)); // THO
                // VTEC engaged at 4752..6555 rpm with mean pedal 64 % in the recordings (max 4960 rpm with
                // the indicator off).
                put(23, vec![if self.rpm > 4900.0 && self.throttle > 50.0 { 0x80 } else { 0x00 }]); // VTECIND
                put(24, u((self.vtc_deg + 20.0) / 0.5, 1)); // VTCANGL raw*0.5-20
                put(29, u((1.5 + load * 12.0) / 0.004, 2)); // TOUTA injector ms, raw*0.004 s
            }
            0x2613 => {
                put(11, u(self.fuel_pct * 2.55, 1)); // FLI raw*100/255
                put(12, u(self.fuel_pct / 0.1, 2)); // FLEVELF raw*0.1 %
            }
            0x2660 => {
                // byte 22 flag bits (db masks + recorded values): VTCACT 0x01, IDLING 0x02, IDLBLC 0x04,
                // FC 0x08, FCDEC 0x10 (the recorded cut frames carry FC and FCDEC together).
                let mut flags = 0u8;
                if self.fuel_cut {
                    flags |= 0x08 | 0x10;
                }
                let idling = self.ignition && self.rpm < 1000.0 && speed < 2.0;
                if idling {
                    flags |= 0x02;
                }
                if idling && self.coolant_c < 80.0 {
                    flags |= 0x04;
                }
                if self.vtc_deg > 0.5 || self.vtc_cmd_deg > 0.5 {
                    flags |= 0x01;
                }
                put(6, vec![0x00]); // MILSTAT: healthy twin, no MIL (recorded 0x00 in all 1,926 frames)
                put(22, vec![flags]);
                put(32, u(OIL_LIFE_PCT / 0.1, 2)); // ROLF raw*0.1 % (recorded 559)
                put(43, u((ODO_PCM_START_KM + self.trip_km).floor(), 3)); // DSTODO km (recorded base 277,417)
                put(46, u(self.engine_run_s.min(65535.0), 2)); // ERUNTM s (recorded 4 -> 1969)
                put(52, u(0.0, 2)); // TTRIP: the car holds this at 0 in both recorded drives
            }
            0x2662 => {
                put(7, u(4.0 / 0.234, 1)); // KNADV placeholder
                put(8, u(self.knock_deg / 0.5, 1)); // KNRTD raw*0.5 deg
                put(29, u((self.vtc_cmd_deg + 20.0) / 0.5, 1)); // VTCCMD raw*0.5-20
                put(30, u((self.vtc_deg + 20.0) / 0.5, 1)); // VTCABSA raw*0.5-20
                put(32, u(self.vtc_deg / 0.1, 2)); // VTCABSAENAN raw*0.1 deg
                let cat = 620.0 + load * 140.0;
                put(12, u((cat + 40.0) / 0.1, 2)); // TCAT raw*0.1-40 degC (approximation)
            }
            0x2663 => {
                put(6, u(0.0, 2)); // CMFIRE
                for cyl in 0..6 {
                    put(34 + 2 * cyl, u(0.0, 2)); // NMFACYL1..6 = 0: healthy twin
                    put(20 + 2 * cyl, u(0.0, 2)); // NMFBCYL1..6
                }
                put(46, u(0.0, 2)); // NTDCA
                put(32, u(0.0, 2)); // NTDCB
            }
            0x266C => {
                put(37, vec![0]); // EVTCZPEND clear
                put(39, vec![if self.vtc_deg > 0.5 { 0x80 } else { 0x00 }]); // EXVTCACT
                put(41, u(self.vtc_deg / 0.2, 1)); // EXVTCABSAEA raw*0.2 deg
                put(42, u(self.vtc_cmd_deg / 0.2, 1)); // EXVTCCMDEA raw*0.2 deg
                put(43, u(0.0, 1)); // EXVTCZP
                put(34, u(0.0, 2)); // QPGCF
            }
            0x2301 => {
                put(0, vec![0x9E, 0x7F, 0xFF, 0x60]); // frame constants (recorded)
                put(4, u(speed, 1)); // VSP
                put(6, u(0.0, 1)); // VLNDN
                put(7, u(self.rpm, 2)); // NEW raw rpm (converter 1RPM_CANCVT)
                put(9, u(speed * fit::NVEL_PER_KMH * self.cvt_ratio, 2)); // NDR, zero at rest even with engine idling
                put(11, u(speed * fit::NVEL_PER_KMH, 2)); // NDN: output-shaft pulses = NVEL (measured 1.000)
                put(13, u(6.0 + self.throttle * 0.9, 1)); // RELTH raw (measured 6 parked, ~33 moving)
                let pedal = self.replay.as_ref().and_then(|d| d.trace.samples[d.cursor].pedal_pct).unwrap_or(self.throttle);
                put(16, u(pedal.clamp(0.0, 100.0) * 2.0, 1)); // APSAT, 200 at full pedal
                put(20, u(self.coolant_c + 40.0, 1)); // TW raw-40
                put(22, u(map.clamp(0.0, 255.0), 1)); // PB kPa (manifold; recorded 24 idle / 101 WOT-ish PA)
                put(24, u(self.baro_kpa, 1)); // PA kPa
                put(26, u(self.atf_c + 40.0, 1)); // TATF raw-40
                put(27, u(self.battery_v / 0.1, 1)); // VB raw*0.1
                put(30, u(self.iat_c + 40.0, 1)); // TA raw-40
                // Electric oil pump actual/command were zero throughout the recordings.
                put(31, u(0.0, 2)); // NEOP
                put(33, u(0.0, 2)); // NEOPCMD
            }
            0x2321 => {
                // Gear-status frame. Constants bytes 0-4/8/12 are the recorded frame's fixed prefix; the gear
                // bits follow the db masks and the two recorded frames (Park t=4.6, S-drive t=601).
                put(0, vec![0xFC, 0xF0, 0xFC, 0x00, 0xFC]);
                put(5, vec![self.gear.switch_bits()]);
                put(7, vec![0x00]); // ECON/SPORT switches off
                put(8, vec![0xC0]); // recorded constant
                put(9, vec![self.gear.direction_bits()]);
                put(12, vec![0xFE]); // recorded constant (all-indicator segment test bit)
                put(13, vec![self.gear.indicator_bits()]);
                put(15, vec![0x00]);
                put(21, vec![0x00]);
                put(23, vec![if speed > 2.0 { 0xC0 } else { 0x80 }]); // MIND (+LEDA while moving)
                put(25, vec![if self.brake > 1.0 { 0xC0 } else { 0x00 }]); // SCS|BRKSW
            }
            0x2322 => {
                put(0, vec![0xBE, 0x7F, 0x7F, 0xF8]); // frame constants (recorded)
                put(4, u(speed, 1)); // VLVEL1
                put(5, vec![0x00]); // VLVEL2 sits at 0 on this FWD car (recorded)
                put(6, u(speed, 1)); // VLVABS
                put(7, u(speed, 1)); // VLVABSRL
                put(8, u(speed, 1)); // VLVABSRR
                put(9, u(speed * fit::NVEL_PER_KMH, 2)); // NVEL1: 40.33 pulses per km/h (measured)
                put(11, u(0.0, 2)); // NVEL2 = 0 (recorded)
                put(13, u(self.rpm, 2)); // NT = NE within 1.2 % (measured)
                put(15, u(speed * fit::NVEL_PER_KMH, 2)); // NVABS = NVEL (recorded ratio 1.000)
                let line = 250.0 + 1850.0 * load;
                put(18, u(line, 2)); // PDN kPa (recorded 218..2105, mean 753; approximation)
                put(21, u(speed, 1)); // VLVABSFL
                put(22, u(speed, 1)); // VLVABSFR
                let sft: u16 = if speed < 1.0 {
                    0x3000 // stopped
                } else if self.fuel_cut || (self.auto_route && self.throttle < 1.0 && self.brake > 1.0) {
                    0x2000 // foot off / coasting
                } else if matches!(self.gear, Gear::Drive | Gear::Sport) && self.throttle >= 75.0 {
                    if self.gear == Gear::Sport { 0x7850 } else { 0x2940 }
                } else if self.last_accel_mps2 > 0.15 {
                    0x2900 // accelerating
                } else {
                    0x2000
                };
                let sft = self.replay.as_ref().and_then(|d| d.trace.samples[d.cursor].shift_map).unwrap_or(sft);
                put(23, sft.to_be_bytes().to_vec());
                put(25, vec![0x00]); // NETGST (recorded 0x00 dominant while moving)
                put(26, u(60.0 + 90.0 * load, 1)); // ETR raw (recorded mean 100.6 moving; approximation)
                put(27, vec![0x00]); // DRATIO state (recorded 0x00 dominant while moving)
                put(28, u((self.cvt_ratio * 64.0).floor(), 1)); // RATIO, inferred scale on this Accord
                put(30, vec![0x00]); // DTV (recorded 0x00)
                put(32, vec![0x11 | if self.fuel_cut { 0x08 } else { 0x00 }]); // DECFC on the recorded base
                put(33, vec![0x00]); // LONACAD
                put(34, u(0.0, 2)); // SLOPE (recorded 0 throughout)
            }
            0x2340 => {
                put(29, vec![0]); // SLPLMOD unchanged healthy 0
                put(30, vec![0]); // SLPLERR
            }
            0x7022 => {
                put(6, u((self.odo_km / crate::trip::KM_PER_MI).floor(), 3)); // OUT_ODO whole miles
                put(10, u(speed, 1)); // OUT_SPEED_K
                put(11, u(speed * 0.621371, 1)); // OUT_SPEED_M
            }
            _ => {}
        }
        m
    }
}

/// Replay a recorded drive through a fresh plant and score the plant's live channels against the recording.
///
/// The plant follows the recorded speed/pedal as driver input (like the autonomous route), integrates its fitted
/// models, and at every recorded clock sample the plant's own `values()` encodings are decoded with the same
/// converter scales and compared with the recorded frame. Every number returned is a property of this model on
/// this recording — not a measurement of the car.
pub fn replay_fidelity(trace: &ReplayTrace) -> Value {
    score_trace(trace, |_, _, _, _| {})
}

pub(crate) fn score_trace(trace: &ReplayTrace, mut observe: impl FnMut(usize, &'static str, f64, f64)) -> Value {
    let mut s = TwinState::new();
    s.use_wall(false);
    s.set_replay(trace.clone());
    let mut acc: BTreeMap<&'static str, (f64, f64, u64)> = BTreeMap::new(); // sum_abs, sum, n
    let mut peak = None::<(f64, Value)>;
    let mut pull_errors = Vec::new();
    let mut ratio_count = 0usize;
    let mut command_count = 0usize;
    let mut fc_total = 0u64;
    let mut injection_agree = 0u64;
    let mut speed_integral = 0.0;
    let mut gaps = 0u64;
    let mut fc_agree = 0u64;
    for (idx, rec) in trace.samples.iter().enumerate() {
        let mut bump = |k: &'static str, plant: f64, rec: f64, acc: &mut BTreeMap<&'static str, (f64, f64, u64)>| {
            observe(idx, k, plant, rec);
            let e = acc.entry(k).or_insert((0.0, 0.0, 0));
            e.0 += (plant - rec).abs();
            e.1 += plant - rec;
            e.2 += 1;
        };
        let target = rec.t - trace.samples[0].t;
        if idx > 0 {
            let prev = &trace.samples[idx - 1];
            let span = rec.t - prev.t;
            if span > crate::trip::GAP {
                gaps += 1;
            } else {
                speed_integral += (prev.vsp + rec.vsp) * span / 7200.0;
            }
        }
        let dt = target - s.t;
        if dt > 0.0 {
            s.advance(dt);
        } else if idx == 0 {
            // Evaluate the starting conditions without consuming the next sample.
            s.step(0.0);
        }
        let v = s.values(0x2610);
        let u16at = |off: usize| u16::from_be_bytes([v[&(0x2610, off)][0], v[&(0x2610, off)][1]]) as f64;
        let i16at = |off: usize| i16::from_be_bytes([v[&(0x2610, off)][0], v[&(0x2610, off)][1]]) as f64;
        let pulse = u16at(24) * 0.004;
        bump("injector_ms", pulse, rec.injector_ms, &mut acc);
        injection_agree += u64::from((pulse > 0.0) == (rec.injector_ms > 0.0));
        let rpm = u16at(6) * 0.25;
        let driver = s.replay.as_ref().unwrap();
        let history = &driver.pull;
        // set_replay rebases the clock. Evaluate the very same input as the plant,
        // including for traces that began at a nonzero timestamp.
        let input = &driver.trace.samples[idx];
        let quantize = |n: f64| (n * 4.0).round() * 0.25;
        let independent = quantize(history.driver_rpm(input, s.t - target, s.unassisted_rpm));
        let command = history.command_rpm(rec, s.t - target);
        command_count += usize::from(command.is_some());
        let no_ratio = command.map_or(independent, quantize);
        let assisted = rec.pulley_ratio.is_some();
        ratio_count += usize::from(assisted);
        bump("rpm", rpm, rec.rpm, &mut acc);
        bump("rpm_without_ratio", no_ratio, rec.rpm, &mut acc);
        bump("rpm_driver_only", independent, rec.rpm, &mut acc);
        if pull_map(rec.shift_map) {
            bump("pull_rpm", rpm, rec.rpm, &mut acc);
            bump("pull_rpm_without_ratio", no_ratio, rec.rpm, &mut acc);
            bump("pull_rpm_driver_only", independent, rec.rpm, &mut acc);
            pull_errors.push(((independent - rec.rpm).abs(), target));
        }
        if peak.as_ref().is_none_or(|(best, _)| rec.rpm > *best) {
            peak = Some((rec.rpm, json!({"time_s": rec.t, "recorded": rec.rpm, "model": rpm,
                "without_ratio": no_ratio, "driver_only": independent, "ratio_assisted": assisted, "command_available": command.is_some()})));
        }
        bump("maf", u16at(34) * 0.01, rec.maf, &mut acc);
        bump("map_kpa", v[&(0x2610, 15)][0] as f64, rec.map, &mut acc);
        bump("ect_c", v[&(0x2610, 11)][0] as f64 - 40.0, rec.ect, &mut acc);
        bump("iat_c", v[&(0x2610, 13)][0] as f64 - 40.0, rec.iat, &mut acc);
        bump("ta_index", v[&(0x2610, 12)][0] as f64, rec.ta, &mut acc);
        bump("ig_deg", v[&(0x2610, 21)][0] as f64 * 0.5 - 64.0, rec.ig, &mut acc);
        bump("igenan_deg", i16at(50) / 10.0, rec.igen, &mut acc);
        bump("pba_mmhg", i16at(48) * 0.1, rec.pba, &mut acc);
        bump("vb", v[&(0x2610, 22)][0] as f64 * 0.1, rec.vb, &mut acc);
        let v11 = s.values(0x2611);
        if let (Some(klaf), Some(k)) = (rec.klaf, v11.get(&(0x2611, 10))) {
            bump("klaf", k[0] as f64 / 128.0, klaf, &mut acc);
        }
        if let (Some(k), Some(b)) = (rec.klafave, v11.get(&(0x2611, 11))) {
            bump("klafave", b[0] as f64 / 128.0, k, &mut acc);
        }
        let v12 = s.values(0x2612);
        if let Some(b) = v12.get(&(0x2612, 24)) {
            if let Some(va) = rec.vtcabs {
                bump("vtc_deg", b[0] as f64 * 0.5 - 20.0, va, &mut acc);
            }
        }
        let v62 = s.values(0x2662);
        if let (Some(k), Some(b)) = (rec.knock, v62.get(&(0x2662, 8))) {
            bump("knock_deg", b[0] as f64 * 0.5, k, &mut acc);
        }
        if let (Some(cmd), Some(b)) = (rec.vtccmd, v62.get(&(0x2662, 29))) {
            bump("vtccmd_deg", b[0] as f64 * 0.5 - 20.0, cmd, &mut acc);
        }
        let v60 = s.values(0x2660);
        if let (Some(fc), Some(b)) = (rec.fc, v60.get(&(0x2660, 22))) {
            let plant_fc = b[0] & 0x08 != 0;
            fc_total += 1;
            if plant_fc == fc {
                fc_agree += 1;
            }
        }
        let v01 = s.values(0x2301);
        if let (Some(tf), Some(b)) = (rec.tatf, v01.get(&(0x2301, 26))) {
            bump("tatf_c", b[0] as f64 - 40.0, tf, &mut acc);
        }
    }
    let mut channels = serde_json::Map::new();
    for (k, (sum_abs, sum, n)) in acc {
        if n == 0 {
            continue;
        }
        channels.insert(
            k.to_string(),
            json!({"n": n, "mae": (sum_abs / n as f64 * 1000.0).round() / 1000.0,
                   "bias": (sum / n as f64 * 1000.0).round() / 1000.0}),
        );
    }
    if !pull_errors.is_empty() {
        // Use every high-load observation, before any chart downsampling.
        // Interpolate the 95th percentile between adjacent order statistics.
        pull_errors.sort_by(|a, b| a.0.total_cmp(&b.0));
        let position = (pull_errors.len() - 1) as f64 * 0.95;
        let low = pull_errors[position.floor() as usize].0;
        let high = pull_errors[position.ceil() as usize].0;
        let p95 = low + (high - low) * position.fract();
        let &(max, at) = pull_errors.last().unwrap();
        let channel = &mut channels["pull_rpm_driver_only"];
        channel["p95_abs"] = json!((p95 * 1000.).round() / 1000.);
        channel["max_abs"] = json!(max);
        channel["worst_time_s"] = json!(at);
    }
    let mut inputs = vec!["VSP", "RELTHW", "APP", "SFTMAPST"];
    if ratio_count > 0 { inputs.push("RATIO"); }
    if command_count > 0 { inputs.push("THICMD"); }
    json!({
        "trace": trace.name,
        "seconds": trace.seconds,
        "samples": trace.samples.len(),
        "channels": channels,
        "throttle_samples": trace.samples.iter().filter(|s| s.throttle_observed).count(),
        "shift_map_samples": trace.samples.iter().filter(|s| s.shift_map.is_some()).count(),
        "fuel_cut_samples": fc_total,
        "fuel_cut_agreement": (fc_total > 0).then(|| (fc_agree as f64 / fc_total as f64 * 1000.0).round() / 10.0),
        "injection_agreement_pct": (injection_agree as f64 / trace.samples.len() as f64 * 1000.0).round() / 10.0,
        "speed_integral_km": (speed_integral * 1000.0).round() / 1000.0,
        "gaps_over_5s": gaps,
        "model_distance_km": (gaps == 0).then(|| (s.trip_km * 1000.0).round() / 1000.0),
        "initial_outside_c": trace.ambient_c,
        "rpm_peak": peak.map(|(_, p)| p),
        "ratio_samples": ratio_count,
        "command_samples": command_count,
        "inputs": inputs,
        "label": "Model errors against the recording, using recorded driver and CVT inputs where available",
    })
}

/// Populate an existing `SimEcu` with the live Accord PCM DIDs and overlay.
/// `vin` overrides the recorded masked placeholder when a caller needs a specific identity.
pub fn populate_pcm(ecu: &mut SimEcu, twin: &TwinHandle, vin: Option<&str>) {
    ecu.system = "CANFI".into();
    ecu.also = vec!["CANCVT".into()];
    let snap = load_snapshot().and_then(|mut s| s.remove(&(ECU_ADDRESS as u8)));
    if let Some(snap) = snap {
        for (did, data) in snap.dids {
            ecu.dids.insert(did, data);
        }
        ecu.refuse_dids = snap.refused;
        ecu.dtcs = snap.dtcs;
        if let Some(a) = snap.availability {
            ecu.dtc_availability = a;
        }
    }
    // Identities and dynamic DID shapes needed even when the recorded profile is absent.
    ecu.dids.entry(0x2600).or_insert_with(|| [&ECUID_5A0_A510[..], &[0xEE, 0x0E, 0, 0, 0]].concat());
    ecu.dids.insert(0xF190, vin.unwrap_or(DEFAULT_VIN).as_bytes().to_vec());
    for (did, size) in [
        (0x2610u16, 54usize), (0x2611, 54), (0x2612, 54), (0x2613, 54), (0x2660, 54), (0x2662, 54),
        (0x2663, 54), (0x266C, 54), (0x2301, 36), (0x2321, 36), (0x2322, 36), (0x2340, 36),
    ] {
        ecu.dids.entry(did).or_insert_with(|| vec![0u8; size]);
    }
    // The car's measured SecurityAccess and permanent 0x23 gate: answer 27 01/02 with the ROM key, refuse 23.
    ecu.preserve_existing_dids = true;
    ecu.memory.get_or_insert_with(|| BTreeMap::from([(RAM_START, ram_image())]));
    ecu.mem_formats = vec![0x14];
    ecu.mem_security = true;
    ecu.pcm_lock = true;
    ecu.unlocked = false;
    ecu.twin = Some(twin.clone());
    ecu.overlay = Some(twin_overlay(twin, Instant::now()));
}

fn populate_other(ecu: &mut SimEcu, snap: Option<SnapEcu>, twin: &TwinHandle) {
    if let Some(snap) = snap {
        for (did, data) in snap.dids {
            ecu.dids.insert(did, data);
        }
        ecu.refuse_dids = snap.refused;
        ecu.dtcs = snap.dtcs;
        if let Some(a) = snap.availability {
            ecu.dtc_availability = a;
        }
    }
    ecu.twin = Some(twin.clone());
    ecu.preserve_existing_dids = true;
    ecu.overlay = Some(twin_overlay(twin, Instant::now()));
}

/// One recorded ECU's static snapshot extracted from a profile file.
#[derive(Default)]
struct SnapEcu {
    dids: BTreeMap<u16, Vec<u8>>,
    refused: BTreeMap<u16, u8>,
    dtcs: Vec<[u8; 4]>,
    availability: Option<u8>,
}

fn load_snapshot() -> Option<BTreeMap<u8, SnapEcu>> {
    let path = simcapture::profiles_dir().join(format!("{RECORDED_PROFILE}.json.gz"));
    let f = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    flate2::read::GzDecoder::new(f).read_to_string(&mut text).ok()?;
    let prof: Value = serde_json::from_str(&text).ok()?;
    let ecus = prof.get("ecus")?.as_object()?;
    let mut out = BTreeMap::new();
    for (addr, e) in ecus {
        let addr = u8::from_str_radix(addr, 16).ok()?;
        let mut snap = SnapEcu::default();
        for (req, answers) in e.get("replies")?.as_object()? {
            let Some(hex) = answers.as_array().and_then(|a| a.first()).and_then(|p| p.get(1)).and_then(Value::as_str) else { continue };
            let Some(reply) = unhex(hex) else { continue };
            if let Some(rest) = req.strip_prefix("22") {
                let Some(did) = u16::from_str_radix(rest, 16).ok() else { continue };
                match reply.as_slice() {
                    [0x62, hi, lo, data @ ..] if u16::from_be_bytes([*hi, *lo]) == did => {
                        snap.dids.insert(did, data.to_vec());
                    }
                    [0x7F, 0x22, nrc, ..] => {
                        snap.refused.insert(did, *nrc);
                    }
                    _ => {}
                }
            } else if req == "1902FF" {
                if let Some((avail, dtcs)) = parse_dtc_records(&reply) {
                    snap.availability = Some(avail);
                    snap.dtcs = dtcs;
                }
            }
        }
        out.insert(addr, snap);
    }
    Some(out)
}

fn parse_dtc_records(reply: &[u8]) -> Option<(u8, Vec<[u8; 4]>)> {
    if reply.len() < 3 || reply[0] != 0x59 || reply[1] != 0x02 {
        return None;
    }
    let avail = reply[2];
    let mut out = vec![];
    let (records, _) = reply[3..].as_chunks::<4>();
    for c in records {
        out.push(*c);
    }
    Some((avail, out))
}

fn twin_overlay(twin: &TwinHandle, t0: Instant) -> Overlay {
    let h = twin.clone();
    Arc::new(move |did| {
        let mut g = h.lock().unwrap();
        if g.use_wall {
            g.advance_to_wall(t0.elapsed().as_secs_f64());
        }
        g.values(did)
    })
}

/// Build the three ECUs the 2015 Accord's DLC reaches: PCM 0x0E (CANFI+CANCVT), SRS 0x53, meter 0x60.
pub fn nodes() -> Vec<SimNode> {
    let twin = new_twin();
    let mut snap = load_snapshot().unwrap_or_default();
    let mut pcm = SimEcu::new(ECU_ADDRESS, "CANFI", &[], &[]);
    populate_pcm(&mut pcm, &twin, None);
    let mut srs = SimEcu::new(0x53, "CANSRS", &[], &[]);
    populate_other(&mut srs, snap.remove(&0x53), &twin);
    let mut meter = SimEcu::new(0x60, "CAN_METER", &[], &[]);
    populate_other(&mut meter, snap.remove(&0x60), &twin);
    meter.dids.entry(0x7022).or_insert_with(|| vec![0u8; 54]);
    vec![
        SimNode::Scripted(Box::new(pcm)),
        SimNode::Scripted(Box::new(srs)),
        SimNode::Scripted(Box::new(meter)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_replay_distinguishes_measured_ratio_from_unassisted_rpm() {
        let mut c = ReplayCapture::default();
        for n in 0..=10 {
            let t = f64::from(n) * 0.3;
            let mut engine = vec![0; 52];
            engine[18] = 50 + n as u8 * 3;
            let mut pedal = vec![0; 14];
            pedal[12..14].copy_from_slice(&16600_u16.to_be_bytes()); // 83 degrees
            let mut cvt = vec![0; 36];
            cvt[4] = engine[18];
            cvt[23..25].copy_from_slice(&0x7850_u16.to_be_bytes());
            cvt[28] = 115;
            for (did, row) in [(0x2610, engine), (0x2612, pedal), (0x2322, cvt)] {
                c.streams.entry(did).or_default().push((t, row));
            }
        }
        let mut trace = c.finish().unwrap();
        trace.samples[10].rpm = 6500.0;
        let r = replay_fidelity(&trace);
        let peak = &r["rpm_peak"];
        assert_eq!(r["ratio_samples"], 11);
        assert_eq!(r["channels"]["pull_rpm"]["n"], 11);
        let rpm = peak["model"].as_f64().unwrap();
        assert!((rpm - 80.0 * fit::NVEL_PER_KMH * 115.5 / 64.0).abs() < 0.2);
        // Neither the logged engine speed nor the pulley speeds drive this estimate.
        trace.samples[10].rpm = 5000.0;
        assert_eq!(replay_fidelity(&trace)["rpm_peak"]["model"], rpm);
        for row in &mut trace.samples { row.pulley_ratio = None; }
        let unassisted = replay_fidelity(&trace);
        assert_eq!(unassisted["ratio_samples"], 0);
        assert_eq!(unassisted["rpm_peak"]["model"], peak["without_ratio"]);
        let predicted = peak["without_ratio"].as_f64().unwrap();
        assert!((6100.0..6300.0).contains(&predicted));
        assert!(fit::pull_rpm(80.0, 72.0, 4100.0, Some(6.0)) < predicted - 1000.0);
        for row in &mut trace.samples { row.shift_map = Some(0x7800); }
        assert!(replay_fidelity(&trace)["rpm_peak"]["model"].as_f64().unwrap() < 5000.0);
    }

    #[test]
    fn pull_history_is_causal_resets_at_gaps_and_preserves_the_plateau() {
        let mut capture = ReplayCapture::default();
        for n in 0..3 {
            let mut engine = vec![0; 52];
            engine[18] = 55 + 2 * n;
            let mut plate = vec![0; 14];
            plate[12..14].copy_from_slice(&16600_u16.to_be_bytes());
            let mut cvt = vec![0; 36];
            cvt[23..25].copy_from_slice(&0x2940_u16.to_be_bytes());
            for (did, row) in [(0x2610, engine), (0x2612, plate), (0x2322, cvt)] {
                capture.streams.entry(did).or_default().push((f64::from(n) * 0.3, row));
            }
        }
        let trace = capture.finish().unwrap();
        let mut row = trace.samples[1].clone();
        let mut history = PullHistory::reset(&trace.samples[0]);
        assert_eq!(history.adjustment(&row, 0.0, 3800.0), 0.0);
        history.observe(&trace.samples[0], &row);
        let delta = history.adjustment(&row, 0.0, 3800.0);
        assert!(delta.abs() > 1.0);
        assert_eq!(history.adjustment(&row, 0.0, 6150.0), 0.0);
        assert_eq!(history.adjustment(&row, 0.7, 3800.0), 0.0);
        row.rpm = 6400.0;
        row.pulley_ratio = Some(2.5);
        assert_eq!(history.adjustment(&row, 0.0, 3800.0), delta);
        row.shift_map = Some(0x7800);
        assert_eq!(history.adjustment(&row, 0.0, 3800.0), 0.0);
        row.shift_map = Some(0x2940);
        row.t += 2.0;
        history.observe(&trace.samples[0], &row);
        assert_eq!(history.adjustment(&row, 0.0, 3800.0), 0.0);
    }

    #[test]
    fn command_assistance_is_separate_from_driver_and_pulley_estimates() {
        let mut capture = ReplayCapture::default();
        for i in 0..=10u8 {
            let mut engine = vec![0; 52];
            engine[18] = 46 + 2 * i;
            engine[6..8].copy_from_slice(&(12000 + u16::from(i) * 400).to_be_bytes());
            let mut pedal = vec![0; 20];
            pedal[12..14].copy_from_slice(&16600u16.to_be_bytes());
            pedal[18..20].copy_from_slice(&1300u16.to_be_bytes());
            let mut cvt = vec![0; 36];
            cvt[4] = engine[18];
            cvt[23..25].copy_from_slice(&(if i < 5 { 0x2900u16 } else { 0x2940u16 }).to_be_bytes());
            cvt[28] = 112;
            for (did, row) in [(0x2610, engine), (0x2612, pedal), (0x2322, cvt)] {
                capture.streams.entry(did).or_default().push((f64::from(i) * 0.25, row));
            }
        }
        let mut trace = capture.finish().unwrap();
        let original = replay_fidelity(&trace);
        assert_eq!(original["command_samples"], 6);
        assert_eq!(original["ratio_samples"], 6);
        let peak = &original["rpm_peak"];
        assert_ne!(peak["model"], peak["without_ratio"]);
        assert_ne!(peak["without_ratio"], peak["driver_only"]);
        // Drop both assists while the pull is in progress. Even during the
        // transition the replay must agree with the independent prediction.
        let mut partial = trace.clone();
        for r in &mut partial.samples[8..] {
            r.pulley_ratio = None;
            r.throttle_command = None;
        }
        assert_eq!(replay_fidelity(&partial)["rpm_peak"]["model"], peak["driver_only"]);
        for r in &mut trace.samples { r.pulley_ratio = None; }
        let command = replay_fidelity(&trace);
        assert_eq!(command["channels"]["pull_rpm"], original["channels"]["pull_rpm_without_ratio"]);
        for r in &mut trace.samples { r.throttle_command = None; }
        let pure = replay_fidelity(&trace);
        assert_eq!(pure["command_samples"], 0);
        for key in ["n", "mae", "bias"] {
            assert_eq!(pure["channels"]["pull_rpm"][key], original["channels"]["pull_rpm_driver_only"][key]);
        }
        let mut shifted = trace.clone();
        for row in &mut shifted.samples { row.t += 100.; }
        assert_eq!(replay_fidelity(&shifted)["channels"]["pull_rpm_driver_only"], pure["channels"]["pull_rpm_driver_only"]);
        assert_eq!(pure["rpm_peak"]["model"], peak["driver_only"]);
        for r in trace.samples.iter_mut().skip(1) { r.rpm += 600.; }
        assert_eq!(replay_fidelity(&trace)["rpm_peak"]["model"], peak["driver_only"]);
    }

    #[test]
    fn command_alignment_refuses_stale_short_and_sentinel_payloads() {
        let command = |raw: u16| {
            let mut p = vec![0; 20];
            p[18..].copy_from_slice(&raw.to_be_bytes());
            p
        };
        let rows = [(0.0, command(1200)), (0.4, command(1600))];
        assert_eq!(command_at(&rows, 0.30), Some(7.5));
        assert_eq!(command_at(&rows, 0.70), None);
        assert_eq!(command_at(&rows[1..], 0.3), None);
        for p in [vec![0; 19], command(0), command(0xffff)] {
            assert_eq!(command_at(&[(0., p)], 0.), None);
        }
    }

    #[test]
    fn a_gradual_climb_is_distinct_from_a_kickdown_and_a_highway_pull() {
        let gradual = PullHistory { slow: 4.5, fast: 7., opening: 0.93, ..Default::default() };
        let quick = PullHistory { slow: 7.2, fast: 9., opening: 0.78, ..Default::default() };
        let climb = PullCurve::new(0., 40., 65., &gradual);
        let kick = PullCurve::new(0., 41., 65., &quick);
        let low_roll = PullCurve::new(0., 36., 65., &quick);
        assert!((4850.0..5000.0).contains(&climb.target(3., 70., false)));
        assert!((5950.0..6100.0).contains(&kick.target(3., 70., false)));
        assert!(low_roll.target(3., 70., false) < 5400.);
        assert!(kick.target(5., 90., true) > kick.target(5., 90., false) + 250.);
        let highway = PullCurve::new(0., 100., 68., &gradual);
        assert!(highway.target(1., 110., false) < kick.target(7., 110., false) - 600.);
        let coast = PullCurve::new(0., 54., 3., &PullHistory::default());
        assert!(coast.target(0., 54., false) < 1600.);
        assert!(coast.target(1., 58., false) > 4000.);
        assert_eq!(kick.target(10., 135., true), fit::RPM_MAX);
        let stopped = PullHistory { stopped_at: Some(1.), ..gradual.clone() };
        let launch = PullCurve::new(4., 29., 60., &stopped);
        let rolling = PullCurve::new(4., 29., 60., &gradual);
        assert!(launch.target(7., 60., false) > rolling.target(7., 60., false) + 1000.);
        let expired = PullCurve::new(7., 29., 60., &stopped);
        assert_eq!(expired.target(10., 60., false), rolling.target(7., 60., false));
        // Drive-mode fast stab from closed throttle initially loads against
        // the tall coast overdrive ratio (~35 rpm per km/h); Sport holds shorter.
        let closed = PullHistory { slow: 0.5, fast: 0.5, opening: 0.62, closed_at: Some(9.5), ..Default::default() };
        let stab = PullCurve::new(10., 60., 59., &closed);
        assert!((2050.0..2150.0).contains(&stab.target(10., 60., false)));
        assert!(stab.target(10.5, 60., false) > stab.target(10., 60., false) + 1500.);
        assert!(stab.target(10., 60., true) > stab.target(10., 60., false) + 700.);
        let open_long = PullCurve::new(11., 60., 59., &closed);
        assert!(open_long.target(11., 60., false) > stab.target(10., 60., false) + 700.);
    }

    #[test]
    fn rolling_sport_climb_keeps_a_taller_ratio_than_a_sudden_downshift() {
        let rising = PullHistory { slow: 4.2, fast: 5.3, opening: 0.88, ..Default::default() };
        let gentle = PullCurve::new(0., 85., 72., &rising);
        let sudden = PullCurve::new(0., 85., 25., &rising);
        assert!((3300.0..3500.0).contains(&gentle.target(0., 85., true)));
        assert!(gentle.target(2., 95., true) < sudden.target(2., 95., true) - 400.);
        assert!(gentle.target(2., 95., true) > gentle.target(0., 85., true));
    }

    #[test]
    fn missing_shift_polls_preserve_only_continuous_throttle_evidence() {
        let mut capture = ReplayCapture::default();
        for i in 0..=6u8 {
            let mut engine = vec![0; 52];
            engine[18] = 40 + i * 3;
            let mut plate = vec![0; 14];
            plate[12..14].copy_from_slice(&(if i == 0 { 10000u16 } else { 16600u16 }).to_be_bytes());
            for (did, data) in [(0x2610, engine), (0x2612, plate)] {
                capture.streams.entry(did).or_default().push((f64::from(i) * 0.3, data));
            }
        }
        let mut rows = capture.finish().unwrap().samples;
        rows[0].shift_map = Some(0x2900);
        rows[4].shift_map = Some(0x2940);
        rows[6].shift_map = Some(0x7850);
        let mut state = PullHistory::reset(&rows[0]);
        for pair in rows[..=3].windows(2) { state.observe(&pair[0], &pair[1]); }
        assert!(state.curve.is_none());
        assert_eq!(state.driver_rpm(&rows[3], 0., 2300.), 2300.);
        state.observe(&rows[3], &rows[4]);
        assert_eq!(state.curve.as_ref().unwrap().entry, rows[1].vsp);
        let mut released = rows[5].clone();
        released.tps_deg = 10.;
        state.observe(&rows[4], &released);
        state.observe(&released, &rows[6]);
        assert_eq!(state.curve.as_ref().unwrap().entry, rows[6].vsp);
        let mut stale = rows[6].clone();
        stale.t += 2.;
        state.observe(&rows[6], &stale);
        assert!(state.wide_entry.is_none() && state.last_open.is_none());
    }

    #[test]
    fn lift_uses_only_predicted_history_and_expires_after_a_gap_or_range_change() {
        let mut capture = ReplayCapture::default();
        for i in 0..=8u8 {
            let mut engine = vec![0; 52];
            engine[18] = 42 + i * 3;
            let mut plate = vec![0; 14];
            plate[12..14].copy_from_slice(&(if i < 6 { 16200u16 } else { 1200u16 }).to_be_bytes());
            let mut cvt = vec![0; 36];
            let map = match i { 0 => 0x2900u16, 1..=5 => 0x2940, 6..=7 => 0x2A40, _ => 0x7850 };
            cvt[23..25].copy_from_slice(&map.to_be_bytes());
            for (did, row) in [(0x2610, engine), (0x2612, plate), (0x2322, cvt)] {
                capture.streams.entry(did).or_default().push((f64::from(i) * 0.30, row));
            }
        }
        let trace = capture.finish().unwrap();
        let rows = &trace.samples;
        let mut history = PullHistory::reset(&rows[0]);
        for pair in rows[..=6].windows(2) { history.observe(&pair[0], &pair[1]); }
        let (_, last) = history.last_open.unwrap();
        let held = history.driver_rpm(&rows[6], 0., 2200.);
        assert!(held > last - 500.);
        assert_eq!(history.driver_rpm(&rows[6], 0.61, 2200.), 2200.);
        let mut missed = rows[7].clone();
        missed.shift_map = None;
        let mut delayed = history.clone();
        delayed.observe(&rows[6], &missed);
        assert_eq!(delayed.driver_rpm(&missed, 0., 2200.), 2200.);
        let mut resumed = rows[8].clone();
        resumed.shift_map = rows[6].shift_map;
        delayed.observe(&missed, &resumed);
        assert_eq!(delayed.last_open, history.last_open);
        assert!(delayed.driver_rpm(&resumed, 0., 2200.) > 2500.);
        delayed.observe(&resumed, &rows[8]);
        assert!(delayed.last_open.is_none());
        let mut changed = rows[6].clone();
        changed.rpm = 6550.;
        changed.pulley_ratio = Some(2.3);
        changed.throttle_command = Some(10.);
        assert_eq!(history.driver_rpm(&changed, 0., 2200.), held);
        history.observe(&rows[6], &rows[7]);
        assert!(history.driver_rpm(&rows[7], 0., 2200.) < held - 250.);
        let mut gap = rows[7].clone();
        gap.t += 1.0;
        let mut reset = history.clone();
        reset.observe(&rows[7], &gap);
        assert!(reset.curve.is_none() && reset.last_open.is_none());
        let mut missing = rows[7].clone();
        missing.throttle_observed = false;
        reset = history.clone();
        reset.observe(&rows[6], &missing);
        assert!(reset.curve.is_none() && reset.last_open.is_none());
        history.observe(&rows[7], &rows[8]);
        assert!(history.last_open.is_none());
    }

    #[test]
    fn ratio_alignment_stays_within_one_shift_map() {
        let packet = |map: u16, bin: u8| {
            let mut p = vec![0; 29];
            p[4] = 70;
            p[23..25].copy_from_slice(&map.to_be_bytes());
            p[28] = bin;
            p
        };
        let mut rows = [(0., packet(0x2940, 110)), (0.4, packet(0x2940, 94))];
        assert_eq!(matched_ratio(&rows, 0.125, 70), Some(105.5 / 64.));
        assert_eq!(matched_ratio(&rows, 0.02, 70), Some(110.5 / 64.));
        rows[1].1 = packet(0x7850, 94);
        assert_eq!(matched_ratio(&rows, 0.125, 70), Some(110.5 / 64.));
    }

    #[test]
    fn ratio_requires_a_fresh_matching_cvt_group() {
        let mut p = vec![0; 29];
        p[4] = 60;
        p[23..25].copy_from_slice(&0x2940_u16.to_be_bytes());
        p[28] = 140;
        let mut rows = vec![(1.0, p)];
        assert!(matched_ratio(&rows, 1.1, 60).is_some());
        assert!(matched_ratio(&rows, 1.21, 60).is_none());
        assert!(matched_ratio(&rows, 1.0, 67).is_none());
        rows[0].1[4] = 10;
        assert!(matched_ratio(&rows, 1.0, 10).is_none());
        rows[0].1[4] = 60;
        rows[0].1[24] = 0;
        assert!(matched_ratio(&rows, 1.0, 60).is_none());
        rows[0].1[24] = 0x40;
        rows[0].1[28] = 255;
        assert!(matched_ratio(&rows, 1.0, 60).is_none());
        rows[0].1.truncate(28);
        assert!(matched_ratio(&rows, 1.0, 60).is_none());
    }

    #[test]
    fn full_pedal_uses_a_variable_ratio_and_releases_without_replay() {
        for (gear, word) in [(Gear::Drive, 0x2940u16), (Gear::Sport, 0x7850u16)] {
            let mut s = TwinState::new();
            s.use_wall(false);
            s.set_gear(gear);
            assert_eq!(s.values(0x2322)[&(0x2322, 28)], [169]);
            assert_eq!(s.values(0x2301)[&(0x2301, 9)], [0, 0]);
            s.set_throttle(100.0);
            let mut ratios = vec![];
            for _ in 0..120 {
                s.advance(0.1);
                assert!(s.rpm <= fit::RPM_MAX);
                if (70.0..=95.0).contains(&s.speed_kmh) {
                    assert!(s.rpm >= 5700.0);
                    let v = s.values(0x2322);
                    assert_eq!(v[&(0x2322, 23)], word.to_be_bytes());
                    ratios.push(v[&(0x2322, 28)][0]);
                }
            }
            assert!(ratios.first() > ratios.last());
            assert!(s.speed_kmh > 100.0);
            if gear == Gear::Drive {
                assert!((6050.0..=6100.0).contains(&s.rpm), "Drive plateau {}", s.rpm);
            } else {
                assert!(s.rpm > 6400.0, "Sport curve {}", s.rpm);
            }
            let v = s.values(0x2301);
            assert_eq!(v[&(0x2301, 16)], [200]);
            assert_eq!(v[&(0x2301, 31)], [0, 0]);
            assert_eq!(v[&(0x2301, 33)], [0, 0]);
            let before = s.rpm;
            s.set_throttle(0.0);
            s.advance(0.1);
            assert!(s.rpm < before && s.rpm > before * 0.8);
            s.advance(3.0);
            assert!(s.rpm < 4000.0);
        }
    }

    #[test]
    fn startup_ambient_uses_the_meter_unit_and_signed_temperature() {
        let mut frame = [0u8; 21];
        frame[..3].copy_from_slice(&[0x62, 0x70, 0x28]);
        frame[19..].copy_from_slice(&[0x0f, 0xfb]);
        assert_eq!(outside_c(&frame), Some(-5.0));
        frame[11] = 1;
        frame[19..].copy_from_slice(&[0, 68]);
        assert_eq!(outside_c(&frame), Some(20.0));
        assert_eq!(outside_c(&frame[..20]), None);
        frame[2] = 0x29;
        assert_eq!(outside_c(&frame), None);
    }

    #[test]
    fn cam_curve_resolves_the_two_shift_maps_and_release() {
        assert_eq!(fit::cam_and_spark(60.0, 0.0, false), (0.0, -10.0));
        assert_eq!(fit::cam_and_spark(0.0, 0.0, true), (0.0, 8.0));
        assert_eq!(fit::cam_and_spark(60.0, 16.0, false), (18.0, 19.0));
        assert_eq!(fit::cam_and_spark(60.0, 16.0, true), (25.0, 31.0));
        assert_eq!(fit::cam_and_spark(60.0, 17.5, false), (13.5, 16.5));
        assert_eq!(fit::cam_and_spark(60.0, 100.0, true), (10.0, 10.0));
    }

    #[test]
    fn route_is_continuous_over_the_cycle() {
        assert_eq!(route_at(0.0).0, 0.0);
        assert!((route_at(ROUTE_CYCLE_S - 1e-6).0).abs() < 0.01);
        assert!((route_at(ROUTE_CYCLE_S + 1.0).0 - route_at(1.0).0).abs() < 1e-6);
        let mut prev = 0.0;
        for i in 0..(ROUTE_CYCLE_S as usize * 10) {
            let t = i as f64 / 10.0;
            let (v, a, _, _) = route_at(t);
            assert!(v.is_finite() && a.is_finite() && v >= 0.0, "t={t} v={v} a={a}");
            if t > 0.2 && t < ROUTE_CYCLE_S - 0.2 {
                assert!((v - prev).abs() < 6.0, "speed jumped at {t}: {prev} -> {v}");
            }
            prev = v;
        }
    }

    #[test]
    fn plant_reports_physical_ranges_and_accumulates_distance_and_fuel() {
        let mut s = TwinState::new();
        s.use_wall(false);
        s.advance(140.0);
        assert!(s.rpm > 700.0 && s.rpm < 5000.0, "rpm {}", s.rpm);
        assert!(s.coolant_c > 70.0 && s.coolant_c < 100.0, "ect {}", s.coolant_c);
        assert!(s.trip_km > 1.0 && s.odo_km > ODO_METER_START_KM, "trip {} odo {}", s.trip_km, s.odo_km);
        assert!(s.fuel_used_cc > 0.0 && s.fuel_pct < FUEL_PCT_START);
        assert!(s.engine_run_s > ENGINE_RUN_START_S + 139.0);
        assert!(s.battery_v > 13.0 && s.battery_v < 15.0);
        assert!(s.cvt_ratio > 0.3 && s.cvt_ratio < 2.7);
        assert!(s.knock_deg >= 0.0 && s.knock_deg <= fit::KNOCK_MAX);
        assert!(s.ignition_deg > -20.0 && s.ignition_deg < 60.0);
        assert!((s.accel_g).abs() < 5.0);
    }

    #[test]
    fn manual_throttle_and_brake_move_and_stop_the_car() {
        let mut s = TwinState::new();
        s.use_wall(false);
        s.set_gear(Gear::Drive);
        s.set_throttle(50.0);
        s.advance(5.0);
        assert!(s.speed_kmh > 10.0, "speed {}", s.speed_kmh);
        s.set_throttle(0.0);
        s.set_brake(80.0);
        s.advance(8.0);
        assert!(s.speed_kmh < 0.5, "speed {}", s.speed_kmh);
        s.set_gear(Gear::Park);
        s.set_ignition(false);
        s.advance(1.0);
        assert_eq!(s.rpm, 0.0);
    }

    #[test]
    fn did_overlay_writes_db_layout_offsets_only() {
        let mut s = TwinState::new();
        s.use_wall(false);
        s.advance(22.0);
        let v = s.values(0x2610);
        let rpm = u16::from_be_bytes([v[&(0x2610, 6)][0], v[&(0x2610, 6)][1]]) as f64 * 0.25;
        assert!((rpm - s.rpm).abs() < 0.6);
        let speed = v[&(0x2610, 18)][0] as f64;
        assert!((speed - s.speed_kmh.abs()).abs() < 1.1);
        let cvt = s.values(0x2322);
        assert_eq!(cvt[&(0x2322, 4)][0], speed as u8);
        assert_eq!(s.values(0x9999).len(), 0);
        // PBAENAN is manifold pressure (i16, correlated 0.9997 with MAP byte 15 in the recording). MAP
        // byte 15 is rounded to whole kPa, so allow half a kPa of rounding (3.75 mmHg).
        let pba = i16::from_be_bytes([v[&(0x2610, 48)][0], v[&(0x2610, 48)][1]]) as f64 * 0.1;
        let map = v[&(0x2610, 15)][0] as f64;
        assert!((pba - map * 7.50062).abs() < 3.8, "pba {pba} vs map {map}");
        // IGENAN mirrors the ignition channel.
        let igen = i16::from_be_bytes([v[&(0x2610, 50)][0], v[&(0x2610, 50)][1]]) as f64 / 10.0;
        assert!((igen - s.ignition_deg).abs() < 0.2);
        // The 2321 frame constants match the recorded frames even without a snapshot.
        let g = s.values(0x2321);
        assert_eq!(&g[&(0x2321, 0)][..], &[0xFC, 0xF0, 0xFC, 0x00, 0xFC]);
        assert_eq!(g[&(0x2321, 12)][0], 0xFE);
        assert_eq!(g[&(0x2321, 13)][0], 0x10); // D indicator
        assert_eq!(g[&(0x2321, 9)][0], 0x80); // ATPFWD
    }

    #[test]
    fn ta_follows_ntc_curve_including_key_off() {
        assert!((fit::ta_from_iat(12.0) - 175.0).abs() < 2.0);
        assert!((fit::ta_from_iat(30.0) - 133.0).abs() < 2.0);
        assert!((fit::ta_from_iat(57.0) - 76.0).abs() < 2.0);
        assert!(fit::ta_from_iat(-40.0) > fit::ta_from_iat(12.0));
        assert!(fit::ta_from_iat(100.0) < fit::ta_from_iat(57.0));
        assert!((0.0..=255.0).contains(&fit::ta_from_iat(-40.0)));
        assert!((0.0..=255.0).contains(&fit::ta_from_iat(100.0)));
        let mut s = TwinState::new();
        s.use_wall(false);
        s.iat_c = 60.0;
        s.ta_index = fit::ta_from_iat(60.0);
        s.set_ignition(false);
        s.advance(120.0);
        assert!(s.iat_c < 50.0);
        assert!((s.ta_index - fit::ta_from_iat(s.iat_c)).abs() < 1e-9);
    }
}
