//! Stateful digital twin of a 2015 Accord 2.4 CVT (K24W1, A550 PCM), offline only.
//!
//! The twin combines two things the older profiles kept apart:
//! - the **measured car**: PCM at `0x0E` serving CANFI + CANCVT, SRS at `0x53`, meter at `0x60`, the identities,
//!   freeze-frame/readiness groups, DIDs answered or refused, and the recorded DTC records from
//!   `profiles/accord2015_gd101_j2534_drive_home.json.gz` when present (VIN in the profile is already the masked
//!   placeholder); and
//! - a **stateful plant** (`TwinState`): ignition, idle/cruise/acceleration/braking route, K24W1 rpm/airflow/fuel,
//!   CVT ratio and pulley speeds, thermal warm-up, battery, trims, ignition/knock/VTC, odometer/trip/engine-run
//!   counters. `TwinState::step` integrates it; the values written into the live DIDs are deterministic from it.
//!
//! Everything here is a model, not a new measurement: the layout/scaling of the bytes comes from `hondascan.db`
//! (`can_signal_parts`/`converters`), the identities/refusal map/DTC records from the recorded drive, and the
//! plant constants are labelled placeholders chosen for realistic behaviour. `TwinState::summary_json` names every
//! value so tests and the `hondascan-twin` console can inspect it. No ECU write or reflash service is implemented
//! in this module.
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

/// Odometer at the start of a twin session (km). Placeholder: the real car's odometer is not in the recordings.
pub const ODO_START_KM: f64 = 84_312.0;
/// Nominal fuel tank used for the level gauge (cc, 60 L).
pub const FUEL_TANK_CC: f64 = 60_000.0;
/// Engine run time at the start (s): the 2026-10-12 drive-home recording begins at `ERUNTM` 2,839.
pub const ENGINE_RUN_START_S: f64 = 2_839.0;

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

    /// `0x2321` byte 5 switch bits: ATPP 0x80, ATPR 0x40, ATPN 0x20, ATPD 0x10, ATPS 0x08.
    fn switch_bits(self) -> u8 {
        match self {
            Gear::Park => 0x80,
            Gear::Reverse => 0x40,
            Gear::Neutral => 0x20,
            Gear::Drive => 0x10,
            Gear::Sport => 0x08,
        }
    }

    /// `0x2321` byte 13 indicator bits: ATINDP 0x80, ATINDR 0x40, ATINDN 0x20, ATINDD 0x10, ATINDS 0x08.
    fn indicator_bits(self) -> u8 {
        match self {
            Gear::Park => 0x80,
            Gear::Reverse => 0x40,
            Gear::Neutral => 0x20,
            Gear::Drive => 0x10,
            Gear::Sport => 0x08,
        }
    }
}

/// The live vehicle state: physical channels (SI-ish, rounded only when encoded) and driver/route inputs.
#[derive(Clone, Debug)]
pub struct TwinState {
    /// Monotonic simulated time since reset (s).
    pub t: f64,
    /// Autonomous route on (default) or manual driver inputs.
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
    /// Barometric pressure, kPa (sea-level placeholder; no altitude model).
    pub baro_kpa: f64,
    /// Fuel tank level, % (starts at 62 %, a placeholder).
    pub fuel_pct: f64,
    /// Fuel burned since reset, cc.
    pub fuel_used_cc: f64,
    /// Odometer, km.
    pub odo_km: f64,
    /// Trip distance since reset, km.
    pub trip_km: f64,
    /// PCM engine run time (`ERUNTM`), s.
    pub engine_run_s: f64,
    /// Mass airflow, g/s (estimated from fuel flow at lambda 1).
    pub maf_g_s: f64,
    /// Short-term fuel trim multiplier (1.0 = stoichiometric feedback centre).
    pub stft: f64,
    /// Long-term fuel trim multiplier.
    pub ltft: f64,
    /// Spark advance reported on `IG` (before/after the modelled knock retard), deg.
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
            rpm: 760.0,
            coolant_c: 20.0,
            atf_c: 20.0,
            iat_c: 20.0,
            baro_kpa: 101.0,
            fuel_pct: 62.0,
            fuel_used_cc: 0.0,
            odo_km: ODO_START_KM,
            trip_km: 0.0,
            engine_run_s: ENGINE_RUN_START_S,
            maf_g_s: 2.2,
            stft: 1.0,
            ltft: 1.02,
            ignition_deg: 12.0,
            knock_deg: 0.0,
            vtc_deg: 0.0,
            vtc_cmd_deg: 0.0,
            fuel_cut: false,
            battery_v: 14.1,
            accel_g: 0.0,
            lateral_g: 0.0,
            steering_deg: 0.0,
            cvt_ratio: 2.4,
            use_wall: true,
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
    }

    /// Manual accelerator (leaves the autonomous route).
    pub fn set_throttle(&mut self, pct: f64) {
        self.auto_route = false;
        self.throttle = pct.clamp(0.0, 100.0);
    }

    /// Manual brake (leaves the autonomous route).
    pub fn set_brake(&mut self, pct: f64) {
        self.auto_route = false;
        self.brake = pct.clamp(0.0, 100.0);
    }

    /// Manual gear selection (leaves the autonomous route).
    pub fn set_gear(&mut self, gear: Gear) {
        self.auto_route = false;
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

    /// Manifold absolute pressure implied by the load model (kPa).
    pub fn indicated_map_kpa(&self) -> f64 {
        (self.baro_kpa * (0.25 + 0.75 * self.engine_load())).clamp(15.0, 250.0)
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
            let idle = 760.0 + 120.0 * (1.0 - (self.coolant_c / 80.0).clamp(0.0, 1.0));
            let gain = 15.0 + self.throttle * 0.24; // CVT lets the engine rev higher under more pedal
            (idle + speed * gain + self.throttle * 4.0 + accel.max(0.0) * 420.0).clamp(idle, 6500.0)
        } else {
            0.0
        };
        let rpm_alpha = (dt * 4.0).min(1.0);
        self.rpm += (rpm_target - self.rpm) * rpm_alpha;
        if !self.ignition {
            self.rpm = 0.0;
        }

        self.fuel_cut = self.ignition && self.throttle < 1.0 && speed > 15.0 && accel < -0.05;
        let v_ms = speed / 3.6;
        let force = (MASS_KG * accel.max(0.0) + drag_force(v_ms) + if speed > 0.2 { ROLLING_N } else { 0.0 }).max(0.0);
        let wheel_kw = force * v_ms / 1000.0;
        let engine_kw = if self.ignition { wheel_kw.max(0.0) / 0.88 + 0.35 } else { 0.0 };
        // ~250 g/kWh at the crank, plus idle fuel; decel fuel cut leaves airflow only.
        let fuel_g_s = if !self.ignition || self.fuel_cut { 0.0 } else { 0.10 + engine_kw * 0.085 };
        let air_g_s = if !self.ignition {
            0.0
        } else if self.fuel_cut {
            1.2 + self.rpm * 0.0007
        } else {
            (fuel_g_s * 14.7).max(1.0)
        };
        self.maf_g_s = air_g_s;
        self.fuel_used_cc += fuel_g_s / 0.745 * dt; // gasoline 0.745 g/cc
        self.fuel_pct = (62.0 - self.fuel_used_cc / FUEL_TANK_CC * 100.0).clamp(0.0, 100.0);

        let avg_speed = (old_speed.abs() + speed) / 2.0;
        let km = avg_speed * dt / 3600.0;
        self.odo_km += km;
        self.trip_km += km;
        if self.ignition {
            self.engine_run_s += dt;
        }

        // Thermal state (lumped first-order models; warm-up time constants are generic, not measured).
        let ambient = 20.0;
        if self.ignition {
            let target = 88.5 + (load * 6.0).min(5.0);
            self.coolant_c += (target - self.coolant_c) * (dt / 38.0).min(1.0);
            let atf_target = 42.0 + load * 32.0 + (speed * 0.08).min(10.0);
            self.atf_c += (atf_target - self.atf_c) * (dt / 95.0).min(1.0);
            let iat_target = ambient + if speed < 15.0 { 17.0 } else { 7.0 } + load * 7.0;
            self.iat_c += (iat_target - self.iat_c) * (dt / 16.0).min(1.0);
        } else {
            self.coolant_c += (ambient - self.coolant_c) * (dt / 900.0).min(1.0);
            self.atf_c += (ambient - self.atf_c) * (dt / 900.0).min(1.0);
            self.iat_c += (ambient - self.iat_c) * (dt / 120.0).min(1.0);
        }
        self.coolant_c = self.coolant_c.clamp(-40.0, 130.0);
        self.atf_c = self.atf_c.clamp(-40.0, 150.0);
        self.iat_c = self.iat_c.clamp(-40.0, 100.0);

        let ripple = 0.04 * (self.t * 0.7).sin();
        self.stft = 1.0 + 0.025 * (self.t * 2.0 * PI / 6.0).sin();
        self.ltft = 1.02 + 0.008 * (self.t * 2.0 * PI / 47.0).sin();

        self.battery_v = if self.ignition {
            (14.15 - 0.45 * load + ripple).clamp(13.2, 14.8)
        } else {
            (12.45 + 0.15 * (1.0 - (self.t * 0.001).min(1.0))).clamp(11.8, 12.8)
        };

        // Spark advance and knock: advance falls with load; knock retard rises under load mid-rpm.
        let base = (9.0 + 17.0 * (1.0 - load) + (self.rpm / 1000.0) * 2.0).clamp(-5.0, 45.0);
        let knock = if self.ignition && load > 0.42 && (1500.0..=4800.0).contains(&self.rpm) {
            ((load - 0.42) * 15.0 * (0.65 + 0.35 * (self.t * 1.7).sin().abs())).clamp(0.0, 8.0)
        } else {
            0.0
        };
        self.knock_deg = knock;
        self.ignition_deg = base - knock;

        let vtc_cmd = if self.ignition && load > 0.25 && speed > 8.0 {
            8.0 + 32.0 * load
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

        let wheel_rpm = speed * 8.13; // ~2.05 m tire circumference
        self.cvt_ratio = if wheel_rpm > 1.0 && self.rpm > 1.0 {
            (self.rpm / (wheel_rpm * 4.4)).clamp(0.35, 2.6)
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
            "ignition": self.ignition,
            "gear": self.gear.label(),
            "speed_kmh": r(self.speed_kmh),
            "rpm": r(self.rpm),
            "throttle_pct": r(self.throttle),
            "brake_pct": r(self.brake),
            "coolant_c": r(self.coolant_c),
            "atf_c": r(self.atf_c),
            "iat_c": r(self.iat_c),
            "baro_kpa": r(self.baro_kpa),
            "fuel_pct": r(self.fuel_pct),
            "fuel_used_cc": r(self.fuel_used_cc),
            "odo_km": r(self.odo_km),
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
        let speed = self.speed_kmh.abs();
        let load = self.engine_load();
        match did {
            0x2610 => {
                put(6, u(self.rpm / 0.25, 2)); // NE, 0.25 rpm/bit
                put(8, u(self.throttle * 2.55, 1)); // ABSTH, raw*100/255
                put(11, u(self.coolant_c + 40.0, 1)); // ECT, raw-40
                put(13, u(self.iat_c + 40.0, 1)); // IAT, raw-40
                let map = (self.baro_kpa * (0.25 + 0.75 * load)).clamp(15.0, 250.0);
                put(15, u(map, 1)); // MAP kPa
                put(17, u(self.baro_kpa, 1)); // BARO kPa
                put(18, u(speed, 1)); // VSP km/h
                put(21, u((self.ignition_deg + 64.0) / 0.5, 1)); // IG raw*0.5-64
                put(22, u(self.battery_v / 0.1, 1)); // VB raw*0.1 V
                put(23, u((self.battery_v - 12.0).clamp(0.0, 2.4) * 40.0, 1)); // ACGF approx %
                put(34, u(self.maf_g_s / 0.01, 2)); // GAIR 0.01 g/s
                put(48, u(self.baro_kpa * 7.50062 / 0.1, 2)); // PBAENAN raw*0.1 mmHg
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
                put(23, vec![if self.rpm > 5000.0 && load > 0.55 { 0x80 } else { 0x00 }]); // VTECIND
                put(24, u((self.vtc_deg + 20.0) / 0.5, 1)); // VTCANGL raw*0.5-20
                put(29, u((1.5 + load * 12.0) / 0.004, 2)); // TOUTA injector ms, raw*0.004 s
            }
            0x2613 => {
                put(11, u(self.fuel_pct * 2.55, 1)); // FLI raw*100/255
                put(12, u(self.fuel_pct / 0.1, 2)); // FLEVELF raw*0.1 %
            }
            0x2660 => {
                let mut flags = 0u8;
                if self.fuel_cut { flags |= 0x08; }
                if self.ignition && self.rpm < 1000.0 && speed < 2.0 { flags |= 0x02; } // IDLING
                if self.vtc_deg > 0.5 || self.vtc_cmd_deg > 0.5 { flags |= 0x01; } // VTCACT
                put(6, vec![0x00]); // MILSTAT: healthy twin, no MIL
                put(22, vec![flags]); // FC 0x08, IDLING 0x02, VTCACT 0x01
                put(32, u(72.0 / 0.1, 2)); // ROLF 72 % oil life placeholder
                put(43, u(self.odo_km, 3)); // DSTODO km
                put(46, u(self.engine_run_s.min(65535.0), 2)); // ERUNTM s
                put(52, u((self.fuel_used_cc / 0.1).min(65535.0), 2)); // TTRIP scaled as in simdrive
            }
            0x2662 => {
                put(7, u(4.0 / 0.234, 1)); // KNADV placeholder
                put(8, u(self.knock_deg / 0.5, 1)); // KNRTD raw*0.5 deg
                put(29, u((self.vtc_cmd_deg + 20.0) / 0.5, 1)); // VTCCMD raw*0.5-20
                put(30, u((self.vtc_deg + 20.0) / 0.5, 1)); // VTCABSA raw*0.5-20
                put(32, u(self.vtc_deg / 0.1, 2)); // VTCABSAENAN raw*0.1 deg
                let cat = 620.0 + load * 140.0;
                put(12, u((cat + 40.0) / 0.1, 2)); // TCAT raw*0.1-40 degC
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
                put(4, u(speed, 1)); // VSP
                put(6, u(speed, 1)); // VLNDN
                put(7, u(self.rpm, 2)); // NEW rpm
                put(9, u(self.rpm, 2)); // NDR
                put(11, u(speed * 8.13 * 4.4, 2)); // NDN derived
                put(13, u(self.throttle * 2.55, 1)); // RELTH raw*100/255
                put(16, u(self.throttle * 2.55, 1)); // APSAT %
                put(20, u(self.coolant_c + 40.0, 1)); // TW raw-40
                put(22, u((self.baro_kpa * (0.25 + 0.75 * load)).clamp(0.0, 255.0), 1)); // PB kPa
                put(24, u(self.baro_kpa, 1)); // PA kPa
                put(26, u(self.atf_c + 40.0, 1)); // TATF raw-40
                put(27, u(self.battery_v / 0.1, 1)); // VB raw*0.1
                put(30, u(self.iat_c + 40.0, 1)); // TA raw-40
                put(31, u(self.rpm, 2)); // NEOP rpm
                put(33, u(self.rpm, 2)); // NEOPCMD rpm
            }
            0x2321 => {
                put(5, vec![self.gear.switch_bits()]); // gear switch bits
                put(7, vec![0x00]); // ECON/SPORT switches off
                put(9, vec![0x80 | if matches!(self.gear, Gear::Reverse) { 0x40 } else { 0 } | if matches!(self.gear, Gear::Park) { 0x08 } else { 0 }]);
                put(13, vec![self.gear.indicator_bits() | 0x02]); // shift indicator all segments
                put(15, vec![0x00]);
                put(21, vec![0x00]);
                put(23, vec![if matches!(self.gear, Gear::Sport) { 0x80 } else { 0 }]);
                let mut sw = 0x04; // IG1 switch on
                if self.brake > 1.0 || (self.auto_route && self.brake > 0.0) { sw |= 0x40; } // BRKSW
                put(25, vec![sw]);
            }
            0x2322 => {
                put(4, u(speed, 1)); // VLVEL1
                put(5, u(speed, 1)); // VLVEL2
                put(6, u(speed, 1)); // VLVABS
                put(7, u(speed, 1)); // VLVABSRL
                put(8, u(speed, 1)); // VLVABSRR
                let wheel_rpm = (speed * 8.13).min(65535.0);
                put(9, u(wheel_rpm, 2)); // NVEL1
                put(11, u(wheel_rpm, 2)); // NVEL2
                put(13, u(self.rpm * 0.7, 2)); // NT turbine speed placeholder
                put(15, u(wheel_rpm * 4.4, 2)); // NVABS
                put(17, u(3.0 + load * 1.6, 1)); // PDNAD V placeholder
                put(19, u(450.0 + load * 350.0, 2)); // PDN kPa placeholder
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
                put(26, u(self.throttle * 2.55, 1)); // ETR %
                put(27, u(self.cvt_ratio * 100.0, 1)); // DRATIO derived
                put(28, u(self.cvt_ratio * 100.0, 1)); // RATIO derived
                put(30, u(speed, 1)); // DTV placeholder
                put(32, vec![if self.fuel_cut { 0x08 } else { 0x00 }]); // DECFC
                put(34, u(0.0, 1)); // SLOPE
                put(35, u(0.0, 1));
            }
            0x2340 => {
                put(29, vec![0]); // SLPLMOD unchanged healthy 0
                put(30, vec![0]); // SLPLERR
            }
            0x7022 => {
                put(6, u(self.odo_km, 3)); // OUT_ODO km
                put(10, u(speed, 1)); // OUT_SPEED_K
                put(11, u(speed * 0.621371, 1)); // OUT_SPEED_M
            }
            _ => {}
        }
        m
    }
}

/// One recorded ECU's static snapshot extracted from a profile file.
#[derive(Default)]
struct SnapEcu {
    dids: BTreeMap<u16, Vec<u8>>,
    refused: BTreeMap<u16, u8>,
    dtcs: Vec<[u8; 4]>,
    availability: Option<u8>,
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

/// Populate an existing `SimEcu` (also a flashing simulator's wrapped ECU) with the live Accord PCM DIDs and overlay.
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
        assert!(s.rpm > 700.0 && s.rpm < 4500.0, "rpm {}", s.rpm);
        assert!(s.coolant_c > 25.0 && s.coolant_c < 100.0, "ect {}", s.coolant_c);
        assert!(s.trip_km > 1.0 && s.odo_km > ODO_START_KM, "trip {} odo {}", s.trip_km, s.odo_km);
        assert!(s.fuel_used_cc > 0.0 && s.fuel_pct < 62.0);
        assert!(s.engine_run_s > ENGINE_RUN_START_S + 139.0);
        assert!(s.battery_v > 13.0 && s.battery_v < 15.0);
        assert!(s.cvt_ratio > 0.3 && s.cvt_ratio < 2.7);
        assert!(s.knock_deg >= 0.0 && s.knock_deg <= 8.0);
        assert!(s.ignition_deg > -20.0 && s.ignition_deg < 50.0);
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
    }
}
