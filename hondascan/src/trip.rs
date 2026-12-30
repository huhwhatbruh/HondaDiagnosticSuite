//! Distance, fuel use, economy and driving statistics calculated from recorded vehicle data.
use crate::value::{jnum, jopt, round_to, Named, Val};
use serde_json::{json, Map, Value};

pub const GAP: f64 = 5.0;
pub const HIGH_RPM: f64 = 4500.0;
pub const AFR: f64 = 14.7;
pub const DENSITY: f64 = 0.745;
pub const L_PER_GAL: f64 = 3.785411784;
pub const KM_PER_MI: f64 = 1.609344;

#[derive(Default, Clone)]
pub struct Stat {
    pub n: u64,
    pub lo: f64,
    pub hi: f64,
    pub sum: f64,
}

impl Stat {
    pub fn add(&mut self, v: f64) {
        if self.n == 0 || v < self.lo {
            self.lo = v;
        }
        if self.n == 0 || v > self.hi {
            self.hi = v;
        }
        self.n += 1;
        self.sum += v;
    }

    pub fn out(&self, nd: usize) -> Value {
        if self.n == 0 {
            return Value::Null;
        }
        json!({"min": round_to(self.lo, nd), "mean": round_to(self.sum / self.n as f64, nd), "max": round_to(self.hi, nd)})
    }
}

#[derive(Default)]
struct Secs {
    engine: f64,
    idle: f64,
    moving: f64,
    high_rpm: f64,
    fuel_cut: f64,
    braking: f64,
}

#[derive(Default)]
struct Ttrip {
    first: Option<f64>,
    last: f64,
    used: f64,
}

/// One coherent sample at peak airflow. Torque can peak at a different time.
struct PowerPeak {
    hp: f64,
    air: f64,
    rpm: f64,
    kmh: f64,
    elapsed: f64,
}

// DSTODO is quantized in whole km. Only replace the speed integral between
// observed tick boundaries. Keep both fractional ends, even on a rolling start.
#[derive(Default)]
struct OdoSpan {
    previous: Option<(f64, f64, f64)>, // time, counter, integrated km
    first: Option<(f64, f64)>, // counter and integrated km at a tick
    last: Option<(f64, f64)>,
    invalid: bool,
}

impl OdoSpan {
    fn observe(&mut self, t: f64, counter: f64, km: f64) {
        if self.invalid || counter.fract() != 0.0 || counter < 0.0 { return }
        let Some((pt, old, before)) = self.previous.replace((t, counter, km)) else { return };
        if old == counter { return }
        if counter != old + 1.0 || t <= pt || t - pt > 3.0 || km < before {
            self.invalid = true;
            return;
        }
        let mid = (before + km) * 0.5;
        // Reject jumps and unit mismatches, including an odometer in miles.
        if self.last.is_some_and(|(_, prev)| !(0.85..=1.15).contains(&(mid - prev))) {
            self.invalid = true;
            return;
        }
        self.first.get_or_insert((counter, mid));
        self.last = Some((counter, mid));
    }

    fn distance(&self, km: f64) -> Option<f64> {
        let (start, left) = self.first?;
        let (end, right) = self.last?;
        let span = end - start;
        // Average out polling jitter over at least ten complete kilometres.
        if self.invalid || span < 10.0 || right > km || !(0.90..=1.10).contains(&((right - left) / span)) {
            return None;
        }
        Some(left + span + (km - right))
    }
}

#[derive(Default)]
pub struct Trip {
    anchors: OdoSpan,
    airflow: crate::power::Airflow,
    peak: Option<PowerPeak>,
    peak_torque: Option<f64>,
    t0: Option<f64>,
    t_last: Option<f64>,
    km: f64,
    gaps: u64,
    secs: Secs,
    pub speed: Stat,
    pub rpm: Stat,
    pub ect: Stat,
    pub vb_run: Stat,
    pub vb_off: Stat,
    pub pmc: Stat,
    pub lat: Stat,
    prev: Option<(f64, f64, f64, bool)>, // (t, vsp, ne, fc) of the last engine sample
    ttrip: Ttrip,
    maf_g: f64,
    injected_air: Option<f64>, // same-sample airflow, zero when the injectors are off
    pub flow_lph: Option<f64>,
    odo: Vec<(&'static str, (f64, f64))>,
    meter_miles: bool,
    brake_on: bool,
    brake_src: Option<&'static str>,
    warm_start: Option<f64>,
    warm_at: Option<f64>,
    fc: bool,
    t_brake: Option<f64>,
    run_s: Option<f64>, // ERUNTM, the largest seen
}

impl Trip {
    pub fn new() -> Trip {
        Trip::default()
    }

    /// One engine data group. Speed and rpm come in one group, the fuel counter and fuel cut in another;
    /// each is taken from whichever read carries it.
    pub fn engine(&mut self, t: f64, v: &Named) {
        if let Some(x) = v.get("FC") {
            self.fc = x.is_text("ON");
        }
        if let Some(x) = v.get("BKSW") {
            self.brake(t, "engine", x.is_on());
        }
        let num = |k: &str| v.get(k).and_then(Val::num);
        let (ttrip, odo, gair, ect, vb) = (num("TTRIP"), num("DSTODO"), num("GAIR"), num("ECT"), num("VB"));
        if let Some(run) = num("ERUNTM") {
            if run < 65535.0 {
                self.run_s = Some(run.max(self.run_s.unwrap_or(0.0)));
            }
        }
        if let Some(c) = ttrip {
            self.counter(c);
        }
        if let Some(o) = odo {
            self.odo_add("engine", o);
            if let Some((pt, speed, _, _)) = self.prev {
                let dt = t - pt;
                if (0.0..=1.0).contains(&dt) {
                    self.anchors.observe(t, o, self.km + dt * speed / 3600.0);
                }
            }
        }
        let (Some(vsp), Some(ne)) = (num("VSP"), num("NE")) else { return };
        let start = *self.t0.get_or_insert(t);
        // Every primary engine poll counts, before the recorder downsamples history.
        // Never join a cached speed or RPM to airflow from a different packet.
        if let Some((air, hp)) = gair.and_then(|air| self.airflow.hp(vsp, ne, air, num("TOUT")).map(|hp| (air, hp))) {
            if self.peak.as_ref().is_none_or(|p| hp > p.hp) {
                self.peak = Some(PowerPeak { hp, air, rpm: ne, kmh: vsp, elapsed: t - start });
            }
            if let Some(torque) = crate::power::torque_lbft(hp, ne) {
                self.peak_torque = Some(self.peak_torque.unwrap_or_default().max(torque));
            }
        }
        // FC arrives on a slower group. Where TOUT is active, integrate the
        // two matched endpoints instead of applying an old FC flag to new airflow.
        let pulse = num("TOUT").filter(|ms| ms.is_finite() && *ms >= 0.0);
        let metered = self.airflow.injector_seen;
        let fc = if metered { pulse.map_or(self.fc, |ms| ms == 0.0) } else { self.fc };
        let air = gair.filter(|g| g.is_finite() && *g >= 0.0 && (!metered || pulse.is_some()))
            .map(|g| if fc || ne <= 0.0 { 0.0 } else { g });
        self.flow_lph = air.map(|g| fuel_flow_lph(g, false));
        if let Some((pt, pv, pne, pfc)) = self.prev {
            let dt = t - pt;
            if 0.0 < dt && dt <= GAP {
                self.km += (pv + vsp) / 2.0 * dt / 3600.0;
                if pne > 0.0 {
                    self.secs.engine += dt;
                    if pv < 1.0 { self.secs.idle += dt } else { self.secs.moving += dt }
                    self.secs.high_rpm += if pne > HIGH_RPM { dt } else { 0.0 };
                    self.secs.fuel_cut += if pfc { dt } else { 0.0 };
                }
                if metered {
                    if let (Some(before), Some(after)) = (self.injected_air, air) {
                        self.maf_g += (before + after) * 0.5 / AFR * dt;
                    }
                } else if let (Some(g), false) = (gair, pfc) {
                    self.maf_g += g / AFR * dt;
                }
            } else if dt > GAP {
                self.gaps += 1;
            }
        }
        self.injected_air = air;
        self.prev = Some((t, vsp, ne, fc));
        self.speed.add(vsp);
        // Key-off spin-down (stationary, fuel cut / zero injector pulse, below idle)
        // is the engine stopping, not a running minimum RPM or running voltage.
        let spin_down = ne < 550.0 && vsp < 1.0 && pulse.map_or(fc, |ms| ms == 0.0);
        if ne > 0.0 && !spin_down {
            self.rpm.add(ne);
        }
        if let Some(e) = ect {
            self.ect.add(e);
            let start = *self.warm_start.get_or_insert(e);
            if self.warm_at.is_none() && start < 60.0 && e >= 80.0 {
                self.warm_at = Some(t);
            }
        }
        if let Some(b) = vb {
            if ne > 0.0 && !spin_down { self.vb_run.add(b) } else { self.vb_off.add(b) }
        }
        self.t_last = Some(t);
    }

    pub fn brakes(&mut self, t: f64, v: &Named) {
        if let Some(x) = v.get("BLSSTS") {
            self.brake(t, "abs", x.is_on());
        }
        let num = |k: &str| v.get(k).and_then(Val::num);
        if let (Some(p), true) = (num("PMC"), self.brake_on) {
            self.pmc.add(p);
        }
        if let Some(lat) = num("CGLAT") {
            self.lat.add(lat.abs());
        }
    }

    pub fn meter(&mut self, _t: f64, v: &Named) {
        if let Some(Val::Text(u)) = v.get("FNC_DISTUNIT") {
            if u.eq_ignore_ascii_case("mile") || u.eq_ignore_ascii_case("km") {
                self.meter_miles = u.eq_ignore_ascii_case("mile");
            }
        }
        if let Some(o) = v.get("OUT_ODO").and_then(Val::num) {
            self.odo_add("meter", o);
        }
    }

    fn brake(&mut self, t: f64, src: &'static str, on: bool) {
        if self.brake_src.is_some_and(|s| s != src) {
            return; // one switch only: two sources would interleave
        }
        self.brake_src = Some(src);
        if let (true, Some(tb)) = (self.brake_on, self.t_brake) {
            if 0.0 < t - tb && t - tb <= GAP {
                self.secs.braking += t - tb;
            }
        }
        self.brake_on = on;
        self.t_brake = Some(t);
    }

    fn counter(&mut self, cc: f64) {
        let tt = &mut self.ttrip;
        match tt.first {
            None => tt.first = Some(cc),
            Some(_) if cc >= tt.last => tt.used += cc - tt.last,
            Some(_) => tt.used += cc, // counter reset (new driving cycle)
        }
        tt.last = cc;
    }

    fn odo_add(&mut self, src: &'static str, km: f64) {
        match self.odo.iter_mut().find(|(s, _)| *s == src) {
            Some((_, (_, hi))) => *hi = km,
            None => self.odo.push((src, (km, km))),
        }
    }

    fn odo_km(&self) -> Value {
        let mut m = Map::new();
        for (k, (lo, hi)) in &self.odo {
            let mut d = hi - lo;
            if self.meter_miles && *k == "meter" {
                d = round_to(d * KM_PER_MI, 1);
            }
            m.insert((*k).into(), jnum(d));
        }
        Value::Object(m)
    }

    pub fn summary(&self) -> Value {
        let anchored = self.anchors.distance(self.km).filter(|_| self.gaps == 0);
        let km = anchored.unwrap_or(self.km);
        let fuel_l = Some(self.ttrip.used / 1000.0).filter(|x| *x != 0.0); // 0: counter absent or stuck
        let est_l = Some(self.maf_g).filter(|x| *x != 0.0).map(|g| g / DENSITY / 1000.0);
        let s = &self.secs;
        let mut out = json!({
            "duration_s": self.t0.map_or(json!(0), |t0| jnum(round_to(self.t_last.unwrap_or(t0) - t0, 1))),
            "power_estimate": self.peak.as_ref().map(|p| json!({
                "peak_hp": p.hp, "peak_torque_lbft": self.peak_torque, "injector_seen": self.airflow.injector_seen,
                "air_gs": p.air, "rpm": p.rpm, "speed_kmh": p.kmh, "elapsed_s": round_to(p.elapsed, 2)
            })),
            "distance_km": round_to(km, 3), "odometer_km": self.odo_km(),
            "gaps": self.gaps,
            "times_s": {"engine": round_to(s.engine, 1), "idle": round_to(s.idle, 1), "moving": round_to(s.moving, 1),
                        "high_rpm": round_to(s.high_rpm, 1), "fuel_cut": round_to(s.fuel_cut, 1), "braking": round_to(s.braking, 1)},
            "engine_run_s": jopt(self.run_s),
            "fuel": {"engine_counter_l": jopt(fuel_l.map(|l| round_to(l, 3))),
                     "maf_estimate_l": jopt(est_l.filter(|x| *x != 0.0).map(|l| round_to(l, 3))),
                     "economy": economy(km, fuel_l.or(est_l)),
                     "economy_source": if fuel_l.is_some() { json!("engine counter (TTRIP)") }
                                       else if est_l.is_some() { json!("MAF estimate") } else { Value::Null }},
            "speed_kmh": self.speed.out(1), "rpm": self.rpm.out(0), "coolant_c": self.ect.out(1),
            "warmup_s": self.warm_at.map_or(Value::Null, |w| jnum(round_to(w - self.t0.unwrap_or(w), 1))),
            "battery_v": {"engine_running": self.vb_run.out(2), "engine_off": self.vb_off.out(2)},
            "brake_pressure_bar": self.pmc.out(1), "lateral_g": self.lat.out(2),
        });
        if anchored.is_some() {
            out["speed_integral_km"] = json!(round_to(self.km, 3));
        }
        out
    }
}

pub fn economy(km: f64, litres: Option<f64>) -> Value {
    match litres {
        Some(l) if l != 0.0 && km >= 0.1 => json!({
            "km_per_l": round_to(km / l, 2), "l_per_100km": round_to(l / km * 100.0, 2),
            "mpg_us": round_to((km / KM_PER_MI) / (l / L_PER_GAL), 1)}),
        _ => Value::Null,
    }
}

/// Instantaneous fuel flow from MAF (estimate): g/s of air / AFR / density -> litres per hour.
pub fn fuel_flow_lph(gair: f64, fuel_cut: bool) -> f64 {
    if fuel_cut { 0.0 } else { gair / AFR / DENSITY * 3.6 }
}

#[cfg(test)]
mod power_tests {
    use super::*;
    use crate::value::named_from_json;

    #[test]
    fn odometer_uses_only_complete_intervals_and_keeps_speed_for_both_ends() {
        let mut trip = Trip::new();
        let driving = named_from_json(&json!({"VSP": 70.2, "NE": 1800, "GAIR": 10}));
        for i in 0..=550 {
            trip.engine(i as f64, &driving);
            trip.engine(i as f64, &named_from_json(&json!({"DSTODO": 1000 + (i + 25) / 50})));
            if i == 500 { assert!(trip.summary()["speed_integral_km"].is_null()); }
        }
        let s = trip.summary();
        assert_eq!(s["speed_integral_km"], 10.725);
        assert_eq!(s["distance_km"], 10.975);
        assert_eq!(s["fuel"]["economy"], economy(10.975, Some(trip.maf_g / DENSITY / 1000.0)));
        trip.engine(551.0, &named_from_json(&json!({"DSTODO": 1})));
        assert_eq!(trip.summary()["distance_km"], 10.725);
    }

    #[test]
    fn meter_odometer_uses_the_distance_unit() {
        let mut miles = Trip::new();
        miles.meter(0.0, &named_from_json(&json!({"FNC_DISTUNIT": "mile", "OUT_ODO": 173401})));
        miles.meter(1.0, &named_from_json(&json!({"OUT_ODO": 173440})));
        assert_eq!(miles.summary()["odometer_km"]["meter"], 62.8);
        // The database converter spells the metric state `Km`.
        let mut km = Trip::new();
        km.meter(0.0, &named_from_json(&json!({"FNC_DISTUNIT": "Km", "OUT_ODO": 160000})));
        km.meter(1.0, &named_from_json(&json!({"OUT_ODO": 160039})));
        assert_eq!(km.summary()["odometer_km"]["meter"], 39.0);
    }

    #[test]
    fn fuel_integrates_paired_endpoints_and_does_not_bridge_missing_pulses_or_gaps() {
        let mut trip = Trip::new();
        let sample = |ms: Option<f64>| named_from_json(&json!({"VSP":50,"NE":2000,"GAIR":14.7,"TOUT":ms}));
        trip.engine(0.0, &sample(Some(2.0)));
        trip.engine(1.0, &sample(Some(0.0)));
        assert_eq!(trip.flow_lph, Some(0.0));
        assert!((trip.maf_g - 0.5).abs() < 1e-9);
        trip.engine(2.0, &sample(None));
        assert_eq!(trip.flow_lph, None);
        trip.engine(3.0, &sample(Some(2.0)));
        trip.engine(10.0, &sample(Some(2.0)));
        assert_eq!(trip.gaps, 1);
        assert!((trip.maf_g - 0.5).abs() < 1e-9);
    }

    #[test]
    fn fresh_injector_pulse_takes_precedence_over_an_older_fuel_cut_flag() {
        let mut trip = Trip::new();
        let sample = |kmh, rpm, air, pulse| named_from_json(&json!({
            "VSP": kmh, "NE": rpm, "GAIR": air, "TOUT": pulse,
        }));
        trip.engine(0.0, &sample(0, 800, 4.14, 1.0));
        trip.engine(0.1, &named_from_json(&json!({"FC":"OFF"})));
        trip.engine(0.2, &sample(116, 3674, 11.27, 0.0));
        assert!(trip.summary()["power_estimate"].is_null());
        trip.engine(0.3, &named_from_json(&json!({"FC":"ON"})));
        trip.engine(0.4, &sample(76, 6127, 139.43, 4.0));
        let s = trip.summary();
        assert_eq!(s["power_estimate"]["peak_hp"], 139.43 * 1.25);
        assert_eq!(s["power_estimate"]["injector_seen"], true);
    }

    #[test]
    fn key_off_spin_down_does_not_pollute_min_rpm_or_running_voltage() {
        let mut trip = Trip::new();
        let sample = |kmh, rpm, pulse, vb| named_from_json(&json!({
            "VSP": kmh, "NE": rpm, "TOUT": pulse, "VB": vb,
        }));
        trip.engine(0.0, &sample(0, 734, 1.8, 14.0));
        trip.engine(0.3, &sample(0, 535, 0.0, 12.4));
        trip.engine(0.6, &sample(0, 344, 0.0, 12.5));
        trip.engine(0.9, &sample(0, 0, 0.0, 12.6));
        let s = trip.summary();
        assert_eq!(s["rpm"]["min"], 734.0);
        assert_eq!(s["battery_v"]["engine_running"]["min"], 14.0);
        assert_eq!(s["battery_v"]["engine_off"]["min"], 12.4);
        // Real fueled dip at idle still counts.
        trip.engine(1.2, &sample(0, 480, 1.8, 13.1));
        assert_eq!(trip.summary()["rpm"]["min"], 480.0);
    }
}
