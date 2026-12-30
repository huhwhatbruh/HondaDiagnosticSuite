//! Read-only engine, temperature and acceleration readings for the Performance screen.
use crate::api::{Catalog, Ecu, LivePacket};
use crate::format::{MI, KW_PER_HP, NM_PER_LBFT};
use crate::live::Live;
use crate::sysview::figure;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

#[path = "../../hondascan/src/power.rs"]
mod power;

const SLACK_MPH: f64 = 2.0; // a run ends unfinished when the speed turns back by more than this
const GAP_COARSE_S: f64 = 0.4; // a run with a longer pause between two readings is marked
const GAP_LOST_S: f64 = 1.5; // with a longer one it is dropped
const LONGEST_S: f64 = 60.0; // nothing timed here takes longer: a cruise between the two speeds is not a run
const G_WINDOW_S: f64 = 0.6; // the span a g figure is taken over when it comes from the speed signal
const FPS_PER_MPH: f64 = 5280.0 / 3600.0;
const G_MPH_PER_S: f64 = 9.80665 / 0.44704; // 1 g in mph per second
const TRAIL: usize = 24;

#[derive(Clone, Copy)]
enum Goal { Speed(f64), Feet(f64), Stop }

struct Def { name: &'static str, from: f64, goal: Goal }

const RUNS: [Def; 7] = [
    Def { name: "0–30 mph", from: 0.0, goal: Goal::Speed(30.0) },
    Def { name: "0–60 mph", from: 0.0, goal: Goal::Speed(60.0) },
    Def { name: "30–50 mph", from: 30.0, goal: Goal::Speed(50.0) },
    Def { name: "50–70 mph", from: 50.0, goal: Goal::Speed(70.0) },
    Def { name: "⅛ mile", from: 0.0, goal: Goal::Feet(660.0) },
    Def { name: "¼ mile", from: 0.0, goal: Goal::Feet(1320.0) },
    Def { name: "60–0 mph", from: 60.0, goal: Goal::Stop },
];

// Timing and integration use mph and feet in both modes.
const METRIC_RUNS: [Def; RUNS.len()] = [
    Def { name: "0–50 km/h", from: 0.0, goal: Goal::Speed(50.0 * MI) },
    Def { name: "0–100 km/h", from: 0.0, goal: Goal::Speed(100.0 * MI) },
    Def { name: "50–80 km/h", from: 50.0 * MI, goal: Goal::Speed(80.0 * MI) },
    Def { name: "80–120 km/h", from: 80.0 * MI, goal: Goal::Speed(120.0 * MI) },
    Def { name: "200 m", from: 0.0, goal: Goal::Feet(200.0 / 0.3048) },
    Def { name: "400 m", from: 0.0, goal: Goal::Feet(400.0 / 0.3048) },
    Def { name: "100–0 km/h", from: 100.0 * MI, goal: Goal::Stop },
];

fn definitions() -> &'static [Def] {
    if crate::format::metric() { &METRIC_RUNS } else { &RUNS }
}

#[derive(Clone, Copy)]
struct Attempt { t0: f64, feet: f64, extreme: f64, gap: f64 }

#[derive(Clone, Copy, Debug)]
struct Done { secs: f64, mph: f64, feet: f64, gap: f64 }

#[derive(Default)]
struct Run { attempt: Option<Attempt>, last: Option<Done>, best: Option<Done> }

/// One reading of the speed: (seconds, mph).
type Point = (f64, f64);

/// When the speed passed `v`, between two readings.
fn crossing(a: Point, b: Point, v: f64) -> f64 {
    if b.1 == a.1 { return b.0; }
    a.0 + (b.0 - a.0) * ((v - a.1) / (b.1 - a.1)).clamp(0.0, 1.0)
}

fn feet_between(a: Point, b: Point) -> f64 { (a.1 + b.1) / 2.0 * FPS_PER_MPH * (b.0 - a.0) }

impl Run {
    fn step(&mut self, def: &Def, prev: Point, cur: Point) {
        let dt = cur.0 - prev.0;
        let down = matches!(def.goal, Goal::Stop);
        if self.attempt.is_none() {
            // a run starts on the reading that leaves its starting speed
            let left = if down { prev.1 >= def.from && cur.1 < def.from } else { prev.1 <= def.from && cur.1 > def.from };
            if left {
                // from a standstill the car left somewhere between the last zero and the first reading that moved
                let t0 = if def.from == 0.0 { (prev.0 + cur.0) / 2.0 } else { crossing(prev, cur, def.from) };
                self.attempt = Some(Attempt { t0, feet: 0.0, extreme: def.from, gap: 0.0 });
                self.advance(def, (t0, def.from), cur, dt);
            }
        } else {
            self.advance(def, prev, cur, dt);
        }
    }

    fn advance(&mut self, def: &Def, a: Point, b: Point, dt: f64) {
        let Some(mut at) = self.attempt.take() else { return };
        at.gap = at.gap.max(dt);
        let down = matches!(def.goal, Goal::Stop);
        let turned = if down { b.1 > at.extreme + SLACK_MPH } else { b.1 < at.extreme - SLACK_MPH };
        if turned || b.0 - at.t0 > LONGEST_S { return; }
        let feet = at.feet + feet_between(a, b);
        let done = match def.goal {
            Goal::Speed(v) if b.1 >= v => {
                let t = crossing(a, b, v);
                Some(Done { secs: t - at.t0, mph: v, feet: at.feet + feet_between(a, (t, v)), gap: at.gap })
            }
            Goal::Feet(d) if feet >= d => {
                let f = (d - at.feet) / (feet - at.feet);
                Some(Done { secs: a.0 + f * (b.0 - a.0) - at.t0, mph: a.1 + f * (b.1 - a.1), feet: d, gap: at.gap })
            }
            Goal::Stop if b.1 <= 0.0 => {
                let t = (a.0 + b.0) / 2.0;
                Some(Done { secs: t - at.t0, mph: 0.0, feet: at.feet + feet_between(a, (t, 0.0)), gap: at.gap })
            }
            _ => None,
        };
        match done {
            Some(d) => {
                let better = self.best.is_none_or(|x| if down { d.feet < x.feet } else { d.secs < x.secs });
                self.last = Some(d);
                if better { self.best = Some(d); }
            }
            None => {
                at.feet = feet;
                at.extreme = if down { at.extreme.min(b.1) } else { at.extreme.max(b.1) };
                self.attempt = Some(at);
            }
        }
    }
}

fn done_text(def: &Def, d: Done) -> String {
    let rough = if d.gap > GAP_COARSE_S { " ~" } else { "" };
    match def.goal {
        Goal::Speed(_) => format!("{:.1} s{rough}", d.secs),
        Goal::Feet(_) if crate::format::metric() => format!("{:.1} s @ {:.0} km/h{rough}", d.secs, d.mph / MI),
        Goal::Stop if crate::format::metric() => format!("{:.0} m · {:.1} s{rough}", d.feet * 0.3048, d.secs),
        Goal::Feet(_) => format!("{:.1} s @ {:.0} mph{rough}", d.secs, d.mph),
        Goal::Stop => format!("{:.0} ft · {:.1} s{rough}", d.feet, d.secs),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role { Engine, Gsensor, Transmission }

impl Role {
    pub const ALL: [Role; 3] = [Role::Engine, Role::Gsensor, Role::Transmission];

    /// The HDS system types that serve this role.
    pub fn types(self) -> &'static [&'static str] {
        match self { Role::Engine => &["PGM-FI", "DIESEL"], Role::Gsensor => &["HONDA ABS"], Role::Transmission => &["CVT"] }
    }
    fn symbols(self) -> &'static [&'static str] {
        match self { Role::Engine => &["VSP", "NE", "GAIR", "ECT", "IAT"], Role::Gsensor => &["CGLAT", "CGLON"], Role::Transmission => &["TATF"] }
    }
    /// The pause between two reads: speed and g as fast as the app ticks, fluid temperature once a second.
    pub fn every(self) -> Duration {
        if self == Role::Transmission { Duration::from_secs(1) } else { Duration::ZERO }
    }
}

pub struct Poll { pub role: Role, pub ecu: Ecu, pub cat: Arc<Catalog>, pub live: Live }

impl Poll {
    pub fn new(role: Role, ecu: Ecu, cat: Arc<Catalog>) -> Poll {
        let mut dids: Vec<u32> = role.symbols().iter().filter_map(|s| cat.find(s).map(|f| f.0)).collect();
        dids.sort_unstable();
        dids.dedup();
        Poll { role, ecu, cat, live: Live::new(dids) }
    }
    fn number(&self, symbol: &str) -> Option<f64> {
        self.cat.find(symbol).and_then(|(did, i, _)| self.live.number(did, i))
    }
    fn figure(&self, symbol: &str) -> Option<Value> {
        self.cat.find(symbol).map(|(did, i, def)| figure(symbol, &def.unit, self.live.value(did, i)))
    }
}

/// The polls run only while the screen is open.
#[derive(Default)]
pub struct Perf {
    pub polls: Vec<Poll>,
    runs: [Run; RUNS.len()],
    alternate_runs: [Run; RUNS.len()],
    speeds: VecDeque<Point>, // the last two seconds of speed readings: the rate, and g from speed
    lat: Option<f64>,
    lon: Option<f64>,
    sensor: bool, // the g figures come from the ABS accelerometers
    trail: VecDeque<(f64, f64)>,
    peak_accel: f64,
    peak_brake: f64,
    peak_lat: f64,
    session: Option<u32>,
    local_peaks_only: bool,
    airflow: power::Airflow,
    current_hp: Option<f64>,
    peak_hp: f64,
    peak_torque: f64,
}

impl Perf {
    // Keep completed times with their original targets. Never interpolate across a switch.
    pub fn units_changed(&mut self) {
        for run in &mut self.runs { run.attempt = None; }
        std::mem::swap(&mut self.runs, &mut self.alternate_runs);
        self.speeds.clear();
    }

    /// Reset times and peaks while keeping the active polls.
    pub fn reset(&mut self) {
        let polls = std::mem::take(&mut self.polls);
        *self = Perf { polls, session: self.session, airflow: self.airflow, local_peaks_only: true, ..Perf::default() };
    }

    /// Include readings taken while this page was closed. Reset only clears the display,
    /// so subsequent status replies must not reintroduce the pre-reset drive peak.
    pub fn recorded(&mut self, status: &crate::api::Status) {
        let Some(id) = status.session else { return };
        if self.session.is_some_and(|prev| prev != id) {
            self.reset();
            self.airflow = Default::default();
            self.local_peaks_only = false;
        }
        self.session = Some(id);
        if let Some(p) = status.trip.as_ref().and_then(|t| t.power_estimate.as_ref()) {
            self.airflow.injector_seen |= p.injector_seen;
            if self.local_peaks_only { return; }
            self.peak_hp = self.peak_hp.max(p.peak_hp);
            self.peak_torque = self.peak_torque.max(p.peak_torque_lbft.unwrap_or_default());
        }
    }

    pub fn poll(&mut self, role: Role) -> Option<&mut Poll> { self.polls.iter_mut().find(|p| p.role == role) }

    /// The backend's reply to one poll's `live` request.
    pub fn answered(&mut self, role: Role, r: Result<Value, String>) {
        let packet = r.as_ref().ok().and_then(|v| crate::api::parse::<LivePacket>(v.clone()).ok());
        if role == Role::Engine { self.current_hp = None; }
        let Some(p) = self.poll(role) else { return };
        p.live.answered(r, role.every());
        let Some(packet) = packet else {
            if role == Role::Gsensor { self.drop_sensor(); }
            return;
        };
        // Performance polls its own groups together. Missing groups cannot supply
        // a current gauge or accelerometer sample from an earlier reply.
        p.live.vals.retain(|(did, _), _| packet.dids.iter().any(|d| d.did == *did));
        let t = packet.t;
        match role {
            Role::Engine => {
                // Live retains earlier values for other groups. A peak requires one fresh packet.
                let Some((did, idx, _)) = p.cat.find("VSP") else { return };
                let Some(values) = packet.dids.iter().find(|d| d.did == did && d.error.is_none()).and_then(|d| d.values.as_ref()) else { return };
                let Some(kmh) = values.get(idx).and_then(Value::as_f64) else { return };
                let number = |symbol| {
                    let (group, i, _) = p.cat.find(symbol)?;
                    if group != did { return None; }
                    values.get(i)?.as_f64()
                };
                let (rpm, air, pulse) = (number("NE"), number("GAIR"), number("TOUT"));
                self.speed(t, kmh * MI);
                if let (Some(rpm), Some(air)) = (rpm, air) {
                    self.current_hp = self.airflow.hp(kmh, rpm, air, pulse);
                    if let Some(hp) = self.current_hp { self.power(hp, Some(rpm)); }
                }
            }
            Role::Gsensor => {
                let (lat, lon) = (p.number("CGLAT"), p.number("CGLON"));
                if lon.is_some() {
                    self.sensor = true;
                    self.g(lat, lon);
                } else { self.drop_sensor(); }
            }
            Role::Transmission => {}
        }
    }

    fn drop_sensor(&mut self) {
        if self.sensor {
            self.sensor = false;
            self.g(None, None);
            self.trail.clear();
        }
    }

    fn speed(&mut self, t: f64, mph: f64) {
        let cur = (t, mph);
        if let Some(&prev) = self.speeds.back() {
            if t <= prev.0 { return; }
            if t - prev.0 > GAP_LOST_S {
                for run in &mut self.runs { run.attempt = None; }
                self.speeds.clear();
                if !self.sensor {
                    self.g(None, None);
                    self.trail.clear();
                }
            } else {
                for (run, def) in self.runs.iter_mut().zip(definitions()) { run.step(def, prev, cur); }
            }
        }
        self.speeds.push_back(cur);
        while self.speeds.front().is_some_and(|p| t - p.0 > 2.0) { self.speeds.pop_front(); }
        if !self.sensor {
            let from = self.speeds.iter().rev().find(|p| t - p.0 >= G_WINDOW_S).copied();
            if let Some((t0, v0)) = from { self.g(None, Some((mph - v0) / (t - t0) / G_MPH_PER_S)); }
        }
    }

    fn g(&mut self, lat: Option<f64>, lon: Option<f64>) {
        (self.lat, self.lon) = (lat, lon);
        let Some(lon) = lon else { return };
        self.peak_accel = self.peak_accel.max(lon);
        self.peak_brake = self.peak_brake.max(-lon) + 0.0; // never "-0.00"
        self.peak_lat = self.peak_lat.max(lat.unwrap_or(0.0).abs());
        self.trail.push_back((lat.unwrap_or(0.0), lon));
        if self.trail.len() > TRAIL { self.trail.pop_front(); }
    }

    fn power(&mut self, hp: f64, rpm: Option<f64>) {
        self.peak_hp = self.peak_hp.max(hp);
        if let Some(torque) = rpm.and_then(|r| power::torque_lbft(hp, r)) { self.peak_torque = self.peak_torque.max(torque); }
    }

    /// Reads of the speed per second over the last two seconds.
    fn rate(&self) -> f64 {
        match (self.speeds.front(), self.speeds.back()) {
            (Some(a), Some(b)) if b.0 > a.0 => (self.speeds.len() - 1) as f64 / (b.0 - a.0),
            _ => 0.0,
        }
    }

    /// The screen shows only a message until an engine is available.
    pub fn view(&self) -> Value {
        let Some(engine) = self.polls.iter().find(|p| p.role == Role::Engine) else {
            return json!({ "message": "Needs the engine computer: connect to a car on CAN and scan." });
        };
        let live = engine.number("VSP").is_some();
        let dash = || "—".to_string();
        let dial = |sym: &str, max: f64| {
            let mut f = engine.figure(sym).unwrap_or_else(|| json!({ "text": "—" }));
            (f["min"], f["max"]) = (json!(0.0), json!(max));
            if let Some(v) = f["v"].as_f64() { f["text"] = json!(format!("{v:.0}")); }
            f
        };
        let stat = |label: &str, text: String, unit: &str, hint: &str, tone: &Value| json!({ "label": label, "text": text, "unit": unit, "hint": hint, "tone": tone });
        let whole = |v: Option<f64>| v.map_or_else(dash, |v| format!("{v:.0}"));
        let heat = |label: &str, f: Option<Value>, hint: &str| {
            let f = f.unwrap_or_else(|| json!({ "text": "—", "unit": "", "tone": 0 }));
            stat(label, f["text"].as_str().unwrap_or("—").into(), f["unit"].as_str().unwrap_or(""), hint, &f["tone"])
        };
        let peak = |v: f64| (v > 0.0).then_some(v);
        let by_air = "while moving under load, estimated from the engine's airflow";
        let (power, pu, torque, tu, top) = if crate::format::metric() {
            (KW_PER_HP, "kW", NM_PER_LBFT, "N·m", 220.0)
        } else { (1.0, "hp", 1.0, "lb·ft", 140.0) };
        let mut stats = vec![
            stat("Power now", whole(self.current_hp.filter(|_| live).map(|v| v * power)), pu, by_air, &json!(0)),
            stat("Peak power", whole(peak(self.peak_hp * power)), pu, by_air, &json!(0)),
            stat("Peak torque", whole(peak(self.peak_torque * torque)), tu, "from the power estimate and engine speed", &json!(0)),
            heat("Coolant", engine.figure("ECT"), "engine coolant temperature"),
            heat("Intake air", engine.figure("IAT"), "intake air temperature"),
        ];
        if let Some(t) = self.polls.iter().find(|p| p.role == Role::Transmission) {
            stats.push(heat("CVT fluid", t.figure("TATF"), "transmission fluid temperature"));
        }
        let signed = |v: Option<f64>| v.filter(|_| live || self.sensor);
        let mut peaks = format!("Peak {:.2} g accelerating · {:.2} g braking", self.peak_accel, self.peak_brake);
        if self.sensor { peaks.push_str(&format!(" · {:.2} g cornering", self.peak_lat)); }
        let runs: Vec<Value> = self.runs.iter().zip(definitions()).map(|(r, def)| {
            let now = r.attempt.zip(self.speeds.back()).map(|(a, p)| format!("{:.1} s", (p.0 - a.t0).max(0.0)));
            json!({
                "name": def.name,
                "running": now.is_some(),
                "last": now.or_else(|| r.last.map(|d| done_text(def, d))).unwrap_or_else(dash),
                "best": r.best.map_or_else(dash, |d| done_text(def, d)),
            })
        }).collect();
        let rate = self.rate();
        json!({
            "message": "",
            "note": if live && rate > 0.0 { format!("{rate:.0} speed readings a second") } else { "Waiting for the car".to_string() },
            "speed": dial("VSP", top),
            "rpm": dial("NE", 8000.0),
            "g": {
                "lat": signed(self.lat), "lon": signed(self.lon),
                "source": if self.sensor { "ABS accelerometers" } else { "From the speed signal" },
                "peaks": peaks,
                "trail": self.trail.iter().map(|(x, y)| json!([x, y])).collect::<Vec<_>>(),
            },
            "stats": stats,
            "runs": runs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{DidDef, SignalDef};

    const STEP: f64 = 0.05;

    /// Feed a speed profile given as (seconds, mph at the end) segments, read every `STEP` seconds.
    fn drive(p: &mut Perf, t: &mut f64, v: &mut f64, segments: &[(f64, f64)]) {
        for &(secs, to) in segments {
            let (from, n) = (*v, (secs / STEP).round() as usize);
            for i in 1..=n {
                *t += STEP;
                *v = from + (to - from) * i as f64 / n as f64;
                p.speed(*t, *v);
            }
        }
    }

    fn run<'a>(p: &'a Perf, name: &str) -> &'a Run { &p.runs[RUNS.iter().position(|d| d.name == name).unwrap()] }

    #[test]
    fn a_launch_is_timed_against_the_known_acceleration() {
        // 10 mph/s from a standstill: 30 mph at 3 s, 60 at 6 s; 660 ft is passed while holding 80 mph
        let mut p = Perf::default();
        let (mut t, mut v) = (0.0, 0.0);
        drive(&mut p, &mut t, &mut v, &[(1.0, 0.0), (8.0, 80.0), (10.0, 80.0)]);
        near(run(&p, "0–30 mph").best.unwrap().secs, 3.0, STEP);
        near(run(&p, "0–60 mph").best.unwrap().secs, 6.0, STEP);
        near(run(&p, "30–50 mph").best.unwrap().secs, 2.0, 0.001);
        near(run(&p, "50–70 mph").best.unwrap().secs, 2.0, 0.001);
        // 8 s to 80 mph covers 80/2 * 22/15 * 8 = 469.33 ft; the rest at 117.33 ft/s
        let eighth = run(&p, "⅛ mile").best.unwrap();
        near(eighth.secs, 8.0 + (660.0 - 469.333) / 117.333, STEP);
        near(eighth.mph, 80.0, 0.001);
        assert!(run(&p, "¼ mile").best.is_some() && run(&p, "60–0 mph").best.is_none());
    }

    #[test]
    fn braking_is_the_distance_from_sixty_to_a_stop_and_the_shortest_is_kept() {
        let mut p = Perf::default();
        let (mut t, mut v) = (0.0, 70.0);
        // 20 mph/s from 60: 3 s, 132 ft; then a gentle stop from 70, which must not replace it
        drive(&mut p, &mut t, &mut v, &[(1.0, 70.0), (3.5, 0.0), (1.0, 0.0), (7.0, 70.0), (14.0, 0.0), (1.0, 0.0)]);
        let r = run(&p, "60–0 mph");
        near(r.best.unwrap().feet, 132.0, 2.0);
        near(r.best.unwrap().secs, 3.0, STEP);
        near(r.last.unwrap().feet, 528.0, 5.0);
    }

    #[test]
    fn lifting_off_ends_a_run_unfinished_and_a_stop_arms_it_again() {
        let mut p = Perf::default();
        let (mut t, mut v) = (0.0, 0.0);
        drive(&mut p, &mut t, &mut v, &[(1.0, 0.0), (2.0, 20.0), (1.0, 10.0), (2.0, 40.0)]);
        assert!(run(&p, "0–30 mph").last.is_none(), "the speed fell 10 mph on the way");
        drive(&mut p, &mut t, &mut v, &[(2.0, 0.0), (1.0, 0.0), (4.0, 40.0)]);
        near(run(&p, "0–30 mph").last.unwrap().secs, 3.0, STEP);
    }

    #[test]
    fn a_pause_in_the_readings_marks_a_run_and_a_long_one_drops_it() {
        let mut p = Perf::default();
        p.speed(0.0, 0.0);
        for (t, v) in [(0.1, 4.0), (1.0, 16.0), (1.1, 20.0), (2.0, 31.0)] { p.speed(t, v); }
        let r = run(&p, "0–30 mph").last.unwrap();
        assert!(done_text(&RUNS[0], r).ends_with('~'), "{}", done_text(&RUNS[0], r));
        let mut p = Perf::default();
        for (t, v) in [(0.0, 0.0), (0.1, 4.0), (5.0, 31.0), (5.1, 32.0)] { p.speed(t, v); }
        assert!(run(&p, "0–30 mph").last.is_none() && run(&p, "0–30 mph").attempt.is_none());
    }


    #[test]
    fn switching_units_separates_results_and_cancels_attempts() {
        let mut p = Perf::default();
        let (mut t, mut v) = (0.0, 0.0);
        drive(&mut p, &mut t, &mut v, &[(1.0, 0.0), (4.0, 40.0)]);
        assert!(p.runs[1].attempt.is_some());
        crate::format::set_metric(true);
        p.units_changed();
        assert!(p.speeds.is_empty() && p.runs[0].last.is_none());
        drive(&mut p, &mut t, &mut v, &[(2.0, 0.0), (12.0, 120.0 * MI), (10.0, 120.0 * MI), (6.0, 0.0)]);
        near(p.runs[1].last.unwrap().secs, 10.0, STEP);
        near(p.runs[5].last.unwrap().secs, 18.0, STEP);
        assert!(done_text(&definitions()[5], p.runs[5].last.unwrap()).contains("120 km/h"));
        assert!(done_text(&definitions()[6], p.runs[6].last.unwrap()).contains("69 m"));
        crate::format::set_metric(false);
        p.units_changed();
        assert!(p.runs[0].last.is_some() && p.runs[1].attempt.is_none());
    }

    fn near(a: f64, b: f64, tol: f64) { assert!((a - b).abs() <= tol, "{a} is not within {tol} of {b}"); }

    #[test]
    fn interrupted_acceleration_readings_clear_the_display_but_keep_peaks() {
        let mut p = Perf::default();
        p.speed(0.0, 0.0);
        p.speed(1.0, 10.0);
        assert!(p.lon.is_some());
        let peak = p.peak_accel;
        p.speed(4.0, 10.0);
        assert!(p.lon.is_none() && p.trail.is_empty());
        assert_eq!(p.peak_accel, peak);
        p.sensor = true;
        p.g(Some(0.3), Some(0.1));
        p.drop_sensor();
        assert!(!p.sensor && p.lat.is_none() && p.lon.is_none() && p.trail.is_empty());
        assert_eq!(p.peak_lat, 0.3);
    }

    #[test]
    fn g_comes_from_the_speed_until_the_sensors_answer() {
        let mut p = Perf::default();
        let (mut t, mut v) = (0.0, 0.0);
        // 11.18 mph/s is half a g
        drive(&mut p, &mut t, &mut v, &[(3.0, 33.55)]);
        near(p.lon.unwrap(), 0.5, 0.01);
        near(p.peak_accel, 0.5, 0.01);
        assert!(p.lat.is_none());
        p.sensor = true;
        p.g(Some(-0.4), Some(-0.9));
        near(p.peak_brake, 0.9, 1e-9);
        near(p.peak_lat, 0.4, 1e-9);
        drive(&mut p, &mut t, &mut v, &[(1.0, 60.0)]);
        near(p.lon.unwrap(), -0.9, 1e-9);
    }

    #[test]
    fn omitted_groups_do_not_replay_acceleration_or_speed() {
        let (ecu, cat) = engine();
        let abs = Catalog { dids: vec![DidDef { did: 0x4005, signals: vec![
            SignalDef { symbol: "CGLON".into(), ..Default::default() }
        ] }], ..Default::default() };
        let mut p = Perf::default();
        p.polls.push(Poll::new(Role::Engine, ecu.clone(), cat));
        p.polls.push(Poll::new(Role::Gsensor, ecu, Arc::new(abs)));
        p.answered(Role::Engine, Ok(json!({"t": 1, "dids": [{"did": 0x2610, "values": [2000, 40]}]})));
        p.answered(Role::Gsensor, Ok(json!({"t": 1, "dids": [{"did": 0x4005, "values": [0.4]}]})));
        assert!(p.sensor);
        for role in [Role::Engine, Role::Gsensor] {
            p.answered(role, Ok(json!({"t": 2, "dids": []})));
        }
        assert_eq!(p.view()["speed"]["text"], "—");
        assert!(!p.sensor && p.trail.is_empty());
        assert_eq!(p.peak_accel, 0.4);
    }

    fn engine() -> (Ecu, Arc<Catalog>) {
        let sig = |symbol: &str, unit: &str| SignalDef { symbol: symbol.into(), unit: unit.into(), ..Default::default() };
        let cat = Catalog { system: "CANFI".into(), dids: vec![DidDef { did: 0x2610, signals: vec![
            sig("NE", "RPM"), sig("VSP", "km/h"), sig("GAIR", "g/s"), sig("ECT", "degC"), sig("IAT", "degC")] }], ..Default::default() };
        (Ecu { address: 16, system_type: "PGM-FI".into(), system: "CANFI".into(), ..Default::default() }, Arc::new(cat))
    }

    #[test]
    fn replies_feed_the_screen_in_us_units() {
        let mut p = Perf::default();
        assert!(p.view()["message"].as_str().unwrap().contains("engine computer"));
        let (ecu, cat) = engine();
        p.polls.push(Poll::new(Role::Engine, ecu, cat));
        assert_eq!(p.poll(Role::Engine).unwrap().live.dids, vec![0x2610]);
        assert_eq!(p.view()["note"], "Waiting for the car");
        for i in 0..5 {
            p.answered(Role::Engine, Ok(json!({"t": 10.0 + i as f64 * 0.1, "dids": [{"did": 0x2610, "values": [4000, 100, 80.0, 90, 25]}]})));
        }
        let v = p.view();
        assert_eq!((v["speed"]["text"].as_str(), v["speed"]["unit"].as_str(), v["rpm"]["text"].as_str()), (Some("62"), Some("mph"), Some("4000")));
        assert_eq!((v["stats"][0]["text"].as_str(), v["stats"][1]["text"].as_str(), v["stats"][2]["text"].as_str()), (Some("100"), Some("100"), Some("131")));
        assert_eq!((v["stats"][3]["text"].as_str(), v["stats"][3]["unit"].as_str()), (Some("194"), Some("°F")));
        assert_eq!(v["note"], "10 speed readings a second");
        crate::format::set_metric(true);
        let metric = p.view();
        assert_eq!(metric["speed"]["text"], "100");
        assert_eq!(metric["speed"]["unit"], "km/h");
        assert_eq!(metric["stats"][0]["unit"], "kW");
        assert_eq!(metric["stats"][2]["unit"], "N·m");
        assert_eq!(metric["runs"][1]["name"], "0–100 km/h");
        assert_eq!(metric["stats"][0]["text"], "75");
        assert_eq!(metric["stats"][2]["text"], "178");
        assert_eq!(metric["stats"][3]["text"], "90");
        crate::format::set_metric(false);
        p.answered(Role::Engine, Err("backend stopped".into()));
        assert_eq!(p.view()["speed"]["text"], "—", "no stale speed");
        p.reset();
        assert!(p.polls.len() == 1 && p.peak_hp == 0.0 && p.speeds.is_empty());
    }

    #[test]
    fn opening_late_includes_recorded_peaks_and_reset_sticks_until_next_session() {
        let status = |id, hp| serde_json::from_value(json!({"session":id, "trip":{"power_estimate":{
            "peak_hp":hp, "peak_torque_lbft":181.21, "injector_seen":true}}})).unwrap();
        let mut p = Perf::default();
        p.recorded(&status(1, 174.29));
        assert!(p.airflow.injector_seen);
        let (ecu, cat) = engine();
        p.polls.push(Poll::new(Role::Engine, ecu, cat));
        assert_eq!(p.view()["stats"][1]["text"], "174");
        assert_eq!(p.view()["stats"][2]["text"], "181");
        p.reset();
        p.recorded(&status(1, 174.29));
        assert_eq!(p.view()["stats"][1]["text"], "—");
        p.power(20.0, Some(2000.0));
        p.recorded(&status(1, 174.29));
        assert_eq!(p.view()["stats"][1]["text"], "20");
        p.recorded(&status(2, 15.0));
        assert_eq!(p.view()["stats"][1]["text"], "15");
    }

    #[test]
    fn overrun_and_truncated_packets_cannot_reuse_old_power() {
        let (ecu, mut cat) = engine();
        Arc::make_mut(&mut cat).dids[0].signals.push(SignalDef { symbol: "TOUT".into(), ..Default::default() });
        let mut p = Perf::default();
        p.polls.push(Poll::new(Role::Engine, ecu, cat));
        for (t, values, now) in [
            (0, json!([800,0,4.14,90,25,1]), "—"),
            (1, json!([3674,116,11.27,90,25,0]), "—"),
            (2, json!([6127,76,139.43,90,25,4]), "174"),
            (3, json!([1100,72]), "—"),
        ] {
            p.answered(Role::Engine, Ok(json!({"t":t,"dids":[{"did":0x2610,"values":values}]})));
            assert_eq!(p.view()["stats"][0]["text"], now);
            if t == 1 { assert_eq!(p.peak_hp, 0.0); }
        }
        assert_eq!(p.view()["stats"][1]["text"], "174");
        assert_eq!(p.view()["stats"][2]["text"], "149");
    }

    #[test]
    fn idle_and_overrun_airflow_do_not_show_or_latch_power() {
        let (ecu, cat) = engine();
        let mut p = Perf::default();
        p.polls.push(Poll::new(Role::Engine, ecu, cat));
        let feed = |p: &mut Perf, t: f64, rpm: f64, kmh: f64, air: f64| {
            p.answered(Role::Engine, Ok(json!({"t": t, "dids": [{"did": 0x2610, "values": [rpm, kmh, air, 90, 25]}]})));
        };
        // parked at idle: the engine breathes about 4.14 g/s, which is not a 5 hp power pull
        feed(&mut p, 0.0, 800.0, 0.0, 4.14);
        let v = p.view();
        assert_eq!((v["stats"][0]["text"].as_str(), v["stats"][1]["text"].as_str(), v["stats"][2]["text"].as_str()), (Some("—"), Some("—"), Some("—")));
        assert_eq!((p.peak_hp, p.peak_torque), (0.0, 0.0));
        // coasting at 50 km/h with the throttle closed: 2.5 g/s is engine braking, not power
        feed(&mut p, 0.1, 2500.0, 50.0, 2.5);
        let v = p.view();
        assert_eq!((v["stats"][0]["text"].as_str(), v["stats"][1]["text"].as_str(), v["stats"][2]["text"].as_str()), (Some("—"), Some("—"), Some("—")));
        // pulling under load: 15 g/s is 18.75 hp, 39 lb-ft at 2500 rpm
        feed(&mut p, 0.2, 2500.0, 60.0, 15.0);
        let v = p.view();
        assert_eq!((v["stats"][0]["text"].as_str(), v["stats"][1]["text"].as_str(), v["stats"][2]["text"].as_str()), (Some("19"), Some("19"), Some("39")));
        // back to idle and coasting: the peaks stay and Power now goes back to a dash
        feed(&mut p, 0.3, 800.0, 0.0, 4.14);
        feed(&mut p, 0.4, 2500.0, 60.0, 2.5);
        let v = p.view();
        assert_eq!((v["stats"][0]["text"].as_str(), v["stats"][1]["text"].as_str(), v["stats"][2]["text"].as_str()), (Some("—"), Some("19"), Some("39")));
        assert_eq!((p.peak_hp, p.peak_torque), (15.0 * 1.25, 15.0 * 1.25 * 5252.0 / 2500.0));
    }
}
