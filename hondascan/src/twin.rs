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
//! each constant below cites its fit. `ReplayTrace` replays a recorded drive through the plant and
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

/// Meter-cluster odometer (`7022` `OUT_ODO`) at the start of the drive-home recording, km (measured:
/// bytes 6-8 of the recorded `227022` reply are 172,308).
pub const ODO_METER_START_KM: f64 = 172_308.0;
/// PCM-side distance counter (`2660` `DSTODO`) at the start of the same recording, km (measured:
/// bytes 43-45 are 277,417). It increments with driven km like `OUT_ODO`; the two bases differ on the car.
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
    /// rpm model `699 + 19.54*V + 11.39*V*TPS/100 + 377*a+ + 3.72*V^2/100`: pooled MAE 210 rpm, R2 0.880.
    /// The residual is the CVT ratio controller's hysteresis, which a static model cannot follow.
    pub const RPM_B: f64 = 699.0;
    pub const RPM_V: f64 = 19.54;
    pub const RPM_V_TPS: f64 = 11.39;
    pub const RPM_A: f64 = 377.0;
    pub const RPM_V2: f64 = 3.72;
    pub const RPM_MAX: f64 = 6600.0;
    /// Airflow, not fuel cut: `max(2.85, 1.17 - 0.37*rpmk + 1.40*rpmk^2 + 0.88*TPS + 2.76*a+)` (pooled
    /// quadratic fit MAE 2.57 g/s, R2 0.896; the floor is the measured warm idle 2.88 g/s).
    pub const MAF_B: f64 = 1.17;
    pub const MAF_RPMK: f64 = -0.37;
    pub const MAF_RPMK2: f64 = 1.40;
    pub const MAF_TPS: f64 = 0.88;
    pub const MAF_A: f64 = 2.76;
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
    /// The chain's raw temperature index (`2610` byte 12) is the same sensor on an inverse scale:
    /// `ta = 199 - 2.2*IAT` (pooled MAE 0.59, corr -0.999).
    pub const TA_B: f64 = 199.0;
    pub const TA_IAT: f64 = -2.2;
    /// Coolant thermostat plateau: hot ECT 84.2 + 0.02*TPS - 2.8*V/100 (n=11,118); tau 340 s fitted on the
    /// drive-home rise 73 -> 81 degC over 400 s.
    pub const ECT_TARGET: f64 = 84.5;
    pub const ECT_TAU_S: f64 = 340.0;
    /// ATF target ~92 degC (drive-home end 91, max 92; main profile max 93), tau ~600 s from 65 degC.
    pub const ATF_TARGET: f64 = 92.0;
    pub const ATF_TAU_S: f64 = 600.0;
    /// Intake air: `40.6 - 12.7*V/100` (pooled MAE 5.99 degC) — heat soak at rest, ram air at speed.
    pub const IAT_B: f64 = 40.6;
    pub const IAT_V: f64 = -12.7;
    /// Battery: `13.96 - 0.0017*TPS + 0.017*rpmk` (pooled MAE 0.16 V, sd 0.24-0.29).
    pub const VB_B: f64 = 13.93;
    pub const VB_RPMK: f64 = 0.017;
    /// Trims: KLAF mean 1.0095 sd 0.028; KLAFAVE 0.977 (drive-home) / 1.003 (main).
    pub const STFT_MEAN: f64 = 1.0095;
    pub const LTFT_MEAN: f64 = 0.99;
    /// Knock retard (`KNRTD`): present in ~90-99 % of loaded samples (pedal > 20 %), mean 9-10 deg, max 15.
    pub const KNOCK_MIN_TPS: f64 = 20.0;
    pub const KNOCK_MEAN: f64 = 9.5;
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
    pub fc: bool,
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

/// Payload after the 3-byte `62 DID` header of every positive reply to one `22 xxxx` request.
fn stream(ecus: &Value, ecu: &str, did: u16) -> Option<Vec<(f64, Vec<u8>)>> {
    let rows = ecus.get(ecu)?.get("replies")?.get(format!("22{did:04X}"))?.as_array()?;
    let mut out = Vec::new();
    for row in rows {
        let (t, hex) = row.as_array()?.first().and_then(Value::as_f64)
            .zip(row.as_array()?.get(1).and_then(Value::as_str))?;
        let raw = unhex(hex)?;
        if raw.len() >= 3 && raw[0] == 0x62 {
            out.push((t, raw[3..].to_vec()));
        }
    }
    Some(out).filter(|s| !s.is_empty())
}

fn nearest<'a>(rows: &'a [(f64, Vec<u8>)], t: f64, near_s: f64) -> Option<&'a [u8]> {
    let mut best: Option<(f64, &'a [u8])> = None;
    for (tt, p) in rows {
        let d = (tt - t).abs();
        if d > near_s {
            continue;
        }
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, p));
        }
    }
    best.map(|(_, p)| p)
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
        let ecus = prof.get("ecus").and_then(Value::as_object).ok_or("profile has no ecus")?;
        let clock = stream(&Value::Object(ecus.clone()), "0E", 0x2610).ok_or("profile has no 2610 stream")?;
        let c2612 = stream(&Value::Object(ecus.clone()), "0E", 0x2612);
        let c2611 = stream(&Value::Object(ecus.clone()), "0E", 0x2611);
        let c2660 = stream(&Value::Object(ecus.clone()), "0E", 0x2660);
        let c2662 = stream(&Value::Object(ecus.clone()), "0E", 0x2662);
        let c2301 = stream(&Value::Object(ecus.clone()), "0E", 0x2301);
        let seconds = prof.get("seconds").and_then(Value::as_f64).unwrap_or(0.0);
        let mut samples = Vec::with_capacity(clock.len());
        let mut last_t = f64::NEG_INFINITY;
        for (t, d) in &clock {
            if *t < last_t {
                return Err("2610 timestamps are not non-decreasing".into());
            }
            last_t = *t;
            if d.len() < 52 {
                return Err(format!("2610 payload too short: {} < 52", d.len()));
            }
            let u16at = |o: usize| u16::from_be_bytes([d[o], d[o + 1]]);
            let i16at = |o: usize| i16::from_be_bytes([d[o], d[o + 1]]);
            fn pick(rows: &Option<Vec<(f64, Vec<u8>)>>, t: f64, min: usize) -> Option<&[u8]> {
                rows.as_ref().and_then(|r| nearest(r, t, 0.6)).filter(|p| p.len() >= min)
            }
            let tps = pick(&c2612, *t, 25).map(|p| u16::from_be_bytes([p[12], p[13]]) as f64 * 0.005);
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
            let t0 = samples.first().map(|s: &ReplaySample| s.t).unwrap_or(*t);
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
                fc: fc.unwrap_or(false),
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
        Ok(ReplayTrace { name: name.to_string(), seconds, samples })
    }
}

/// Replay driver: feeds a recorded drive's speed/pedal into the plant as the "driver input".
#[derive(Clone, Debug)]
pub struct ReplayDriver {
    pub trace: ReplayTrace,
    cursor: usize,
}

impl ReplayDriver {
    /// (speed km/h, pedal %) at plant time `t`, linear between the surrounding recorded samples; the last
    /// sample holds forever, and the second return turns true once the trace is exhausted.
    pub fn at(&mut self, t: f64) -> (f64, f64, bool) {
        let s = &self.trace.samples;
        while self.cursor + 1 < s.len() && s[self.cursor + 1].t <= t {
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
            cvt_ratio: 2.4,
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

    /// Follow a recorded drive: speed and pedal come from the trace, every derived channel from the plant.
    /// The plant clock is rebased so the replay starts at t = 0.
    pub fn set_replay(&mut self, mut trace: ReplayTrace) {
        let t0 = trace.samples[0].t;
        for s in &mut trace.samples {
            s.t -= t0;
        }
        self.replay = Some(ReplayDriver { trace, cursor: 0 });
        self.auto_route = false;
        self.ignition = true;
        self.gear = Gear::Drive;
        self.t = 0.0;
        self.speed_kmh = 0.0;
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

    /// Manifold absolute pressure from the fitted pumping model (kPa): measured idle MAP 27.8 kPa at baro 101.
    pub fn indicated_map_kpa(&self) -> f64 {
        let rpmk = self.rpm / 1000.0;
        (fit::MAP_B + fit::MAP_RPMK * rpmk + fit::MAP_RPMK2 * rpmk * rpmk
            + fit::MAP_TPS * self.throttle + fit::MAP_A * self.last_accel_mps2.max(0.0))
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
            // The recorded drive is the driver: speed and pedal from the trace, everything else from the plant.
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
        let load = if self.ignition { self.engine_load() } else { 0.0 };

        let rpm_target = if self.ignition {
            // Fitted rpm shape: idle floor + speed + pedal interaction + launch demand (fit.py).
            let idle = fit::IDLE_RPM + 120.0 * (1.0 - (self.coolant_c / 80.0).clamp(0.0, 1.0));
            let v = speed;
            let target = fit::RPM_B + fit::RPM_V * v + fit::RPM_V_TPS * v * self.throttle / 100.0
                + fit::RPM_A * accel.max(0.0) + fit::RPM_V2 * v * v / 100.0;
            target.clamp(idle, fit::RPM_MAX)
        } else {
            0.0
        };
        let rpm_alpha = (dt * 4.0).min(1.0);
        self.rpm += (rpm_target - self.rpm) * rpm_alpha;
        if !self.ignition {
            self.rpm = 0.0;
        }

        // Deceleration fuel cut: closed pedal, rolling, cold-cat exempt. The recorded cut samples sit at
        // pedal <= 25.7 plate-deg and decel <= -0.3 g (fit.py).
        self.fuel_cut = self.ignition && self.throttle < 28.0 && speed > 5.0 && accel < -0.8;
        let rpmk = self.rpm / 1000.0;
        let air_g_s = if !self.ignition {
            0.0
        } else if self.fuel_cut {
            fit::MAF_FC_B + fit::MAF_FC_RPMK * rpmk
        } else {
            (fit::MAF_B + fit::MAF_RPMK * rpmk + fit::MAF_RPMK2 * rpmk * rpmk
                + fit::MAF_TPS * self.throttle + fit::MAF_A * accel.max(0.0))
                .max(fit::MAF_IDLE_FLOOR)
        };
        self.maf_g_s = air_g_s;
        // lambda ~1 at the measured trims (KLAF 1.0095, KLAFAVE ~0.99); gasoline 0.745 g/cc.
        let fuel_g_s = if !self.ignition || self.fuel_cut { 0.0 } else { air_g_s / 14.7 * self.stft * self.ltft };
        self.fuel_used_cc += fuel_g_s / 0.745 * dt;
        self.fuel_pct = (FUEL_PCT_START - self.fuel_used_cc / FUEL_TANK_CC * 100.0).clamp(0.0, 100.0);

        let avg_speed = (old_speed.abs() + speed) / 2.0;
        let km = avg_speed * dt / 3600.0;
        self.odo_km += km;
        self.trip_km += km;
        if self.ignition {
            self.engine_run_s += dt;
        }

        // Thermal state: fitted thermostat plateau 84.5 degC (tau 340 s), ATF to ~92 degC (tau 600 s),
        // intake air 40.6 - 12.7*V/100. The chain's raw temperature index filters 2*IAT+24 slowly.
        let ambient = 20.0;
        if self.ignition {
            let ect_target = fit::ECT_TARGET + (load * 2.0).min(2.0);
            self.coolant_c += (ect_target - self.coolant_c) * (dt / fit::ECT_TAU_S).min(1.0);
            let atf_target = fit::ATF_TARGET + (load * 4.0).min(4.0);
            self.atf_c += (atf_target - self.atf_c) * (dt / fit::ATF_TAU_S).min(1.0);
            let iat_target = ambient + (fit::IAT_B - ambient + fit::IAT_V * speed / 100.0).max(0.0) + load * 4.0;
            self.iat_c += (iat_target - self.iat_c) * (dt / 16.0).min(1.0);
            self.ta_index = (fit::TA_B + fit::TA_IAT * self.iat_c).clamp(0.0, 255.0);
        } else {
            self.coolant_c += (ambient - self.coolant_c) * (dt / 900.0).min(1.0);
            self.atf_c += (ambient - self.atf_c) * (dt / 900.0).min(1.0);
            self.iat_c += (ambient - self.iat_c) * (dt / 120.0).min(1.0);
        }
        self.coolant_c = self.coolant_c.clamp(-40.0, 130.0);
        self.atf_c = self.atf_c.clamp(-40.0, 150.0);
        self.iat_c = self.iat_c.clamp(-40.0, 100.0);

        let ripple = 0.02 * (self.t * 0.7).sin();
        self.stft = fit::STFT_MEAN + 0.02 * (self.t * 2.0 * PI / 6.0).sin() + 0.008 * (self.t * 0.9).sin();
        self.ltft = fit::LTFT_MEAN + 0.013 * (self.t * 2.0 * PI / 90.0).sin();

        self.battery_v = if self.ignition {
            (fit::VB_B + fit::VB_RPMK * rpmk - 0.0017 * self.throttle + ripple).clamp(13.2, 14.8)
        } else {
            (12.45 + 0.15 * (1.0 - (self.t * 0.001).min(1.0))).clamp(11.8, 12.8)
        };

        // Knock retard: measured in ~90-99 % of samples with pedal > 20 %, mean 9-10 deg, max 15; it decays
        // after the pedal lifts (approximation: the real retard accumulator's decay is not in the DIDs).
        let loaded = self.throttle > fit::KNOCK_MIN_TPS && (900.0..=5800.0).contains(&self.rpm);
        let knock_target = if self.ignition && loaded {
            (fit::KNOCK_MEAN + 2.5 * (self.t * 1.3).sin() + 1.5 * (self.t * 3.7).sin()).clamp(0.0, fit::KNOCK_MAX)
        } else {
            (self.knock_deg - 4.0 * dt).max(0.0)
        };
        self.knock_deg = knock_target;
        // The fitted plane already carries the measured retard, so KNRTD is reported on its own channel.
        self.ignition_deg = self.fitted_ignition_deg().clamp(-10.0, 60.0);

        let vtc_cmd = if self.ignition && (load > 0.2 || speed > 15.0) {
            (10.0 + 25.0 * load).clamp(0.0, 50.0)
        } else {
            0.0
        };
        self.vtc_cmd_deg = vtc_cmd;
        let vtc_target = (vtc_cmd - (load * 4.0).min(6.0)).clamp(0.0, 50.0);
        self.vtc_deg += (vtc_target - self.vtc_deg) * (dt * 1.5).min(1.0);

        self.accel_g = accel / 9.80665;
        let steer_amp = 9.0 * (speed / 60.0).clamp(0.0, 1.0);
        self.steering_deg = steer_amp * (self.t * 0.13).sin();
        let yaw_gain = (speed / 3.6).powi(2) * (self.steering_deg.to_radians() / 2.8) / 9.80665;
        self.lateral_g = yaw_gain.clamp(-1.2, 1.2);

        let wheel_pulse = speed * fit::NVEL_PER_KMH;
        self.cvt_ratio = if wheel_pulse > 1.0 && self.rpm > 1.0 {
            (self.rpm / wheel_pulse).clamp(0.35, 2.6)
        } else {
            2.4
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
                put(8, u(self.throttle / 0.005, 2)); // APP %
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
                put(43, u(ODO_PCM_START_KM + self.trip_km, 3)); // DSTODO km (recorded base 277,417)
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
                put(9, u(self.rpm, 2)); // NDR: tracks NE (measured ratio 1.016)
                put(11, u(speed * fit::NVEL_PER_KMH, 2)); // NDN: output-shaft pulses = NVEL (measured 1.000)
                put(13, u(6.0 + self.throttle * 0.9, 1)); // RELTH raw (measured 6 parked, ~33 moving)
                put(16, u(self.throttle * 2.55, 1)); // APSAT
                put(20, u(self.coolant_c + 40.0, 1)); // TW raw-40
                put(22, u(map.clamp(0.0, 255.0), 1)); // PB kPa (manifold; recorded 24 idle / 101 WOT-ish PA)
                put(24, u(self.baro_kpa, 1)); // PA kPa
                put(26, u(self.atf_c + 40.0, 1)); // TATF raw-40
                put(27, u(self.battery_v / 0.1, 1)); // VB raw*0.1
                put(30, u(self.iat_c + 40.0, 1)); // TA raw-40
                put(31, u(self.rpm, 2)); // NEOP rpm
                put(33, u(self.rpm, 2)); // NEOPCMD rpm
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
                } else if self.last_accel_mps2 > 0.15 {
                    0x2900 // accelerating
                } else {
                    0x2000
                };
                put(23, sft.to_be_bytes().to_vec());
                put(25, vec![0x00]); // NETGST (recorded 0x00 dominant while moving)
                put(26, u(60.0 + 90.0 * load, 1)); // ETR raw (recorded mean 100.6 moving; approximation)
                put(27, vec![0x00]); // DRATIO state (recorded 0x00 dominant while moving)
                put(28, vec![0x30]); // RATIO state (recorded dominant moving value)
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
                put(6, u(self.odo_km, 3)); // OUT_ODO km (recorded base 172,308)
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
    let mut s = TwinState::new();
    s.use_wall(false);
    let first = &trace.samples[0];
    s.coolant_c = first.ect;
    s.iat_c = first.iat;
    s.atf_c = first.tatf.unwrap_or(fit::ATF_TARGET - 20.0);
    s.ta_index = first.ta;
    s.engine_run_s = first.eruntm.unwrap_or(ENGINE_RUN_START_S);
    s.rpm = first.rpm;
    s.set_replay(trace.clone());
    let mut acc: BTreeMap<&'static str, (f64, f64, u64)> = BTreeMap::new(); // sum_abs, sum, n
    let mut fc_total = 0u64;
    let mut fc_agree = 0u64;
    let bump = |k: &'static str, plant: f64, rec: f64, acc: &mut BTreeMap<&'static str, (f64, f64, u64)>| {
        let e = acc.entry(k).or_insert((0.0, 0.0, 0));
        e.0 += (plant - rec).abs();
        e.1 += plant - rec;
        e.2 += 1;
    };
    for (idx, rec) in trace.samples.iter().enumerate() {
        let target = rec.t;
        let dt = target - s.t;
        if dt > 0.0 {
            s.advance(dt);
        } else if idx == 0 {
            s.advance(0.05);
        }
        let v = s.values(0x2610);
        let u16at = |off: usize| u16::from_be_bytes([v[&(0x2610, off)][0], v[&(0x2610, off)][1]]) as f64;
        let i16at = |off: usize| i16::from_be_bytes([v[&(0x2610, off)][0], v[&(0x2610, off)][1]]) as f64;
        bump("rpm", u16at(6) * 0.25, rec.rpm, &mut acc);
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
        if let Some(b) = v60.get(&(0x2660, 22)) {
            let plant_fc = b[0] & 0x08 != 0;
            fc_total += 1;
            if plant_fc == rec.fc {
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
    json!({
        "trace": trace.name,
        "seconds": trace.seconds,
        "samples": trace.samples.len(),
        "channels": channels,
        "fuel_cut_agreement": if fc_total > 0 { (fc_agree as f64 / fc_total as f64 * 1000.0).round() / 10.0 } else { 0.0 },
        "label": "model-vs-recording fidelity of the twin plant; not a measurement of the car",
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
}
