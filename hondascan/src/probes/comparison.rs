//! Bounded display data for an offline comparison. The error statistics use every
//! paired sample. The chart keeps both traces at the same instants, preserving
//! extrema and the largest residual in each time interval.
use crate::trip::{GAP, KM_PER_MI};
use crate::twin::{ReplayTrace, score_trace};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const SIGNALS: [(&str, &str, &str, usize); 11] = [
    ("rpm", "Engine speed", "rpm", 0),
    ("pull_rpm_driver_only", "High load · driver inputs", "rpm", 0),
    ("knock_deg", "Knock retard", "°", 2),
    ("maf", "Airflow", "g/s", 2),
    ("map_kpa", "Manifold pressure", "kPa", 1),
    ("injector_ms", "Injection", "ms", 2),
    ("tatf_c", "CVT fluid", "°C", 1),
    ("ect_c", "Coolant", "°C", 1),
    ("iat_c", "Intake air", "°C", 1),
    ("igenan_deg", "Ignition", "°", 1),
    ("vtc_deg", "Cam angle", "°", 1),
];

#[derive(Clone, Copy)]
struct Pair { index: usize, recorded: f64, model: f64, segment: usize }

impl Pair {
    fn error(self) -> f64 { (self.recorded - self.model).abs() }
}

fn dec(v: f64) -> f64 { (v * 100.0).round() / 100.0 }

fn plot(trace: &ReplayTrace, rows: &[Pair], meta: (&str, &str, &str, usize), mae: &Value) -> Value {
    let bucket = |p: Pair| ((trace.samples[p.index].t / trace.seconds) * 160.0) as usize;
    let mut chosen = Vec::new();
    for group in rows.chunk_by(|a, b| bucket(*a) == bucket(*b)) {
        let mut picks = [group[0]; 5];
        for &p in group {
            if p.recorded > picks[0].recorded { picks[0] = p; }
            if p.recorded < picks[1].recorded { picks[1] = p; }
            if p.model > picks[2].model { picks[2] = p; }
            if p.model < picks[3].model { picks[3] = p; }
            if p.error() > picks[4].error() { picks[4] = p; }
        }
        picks.sort_by_key(|p| p.index);
        chosen.extend(picks);
    }
    chosen.push(rows[0]);
    chosen.push(*rows.last().unwrap());
    chosen.sort_by_key(|p| p.index);
    chosen.dedup_by_key(|p| p.index);
    let (mut peak, mut worst) = (0, 0);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let temp = meta.2 == "°C";
    let display = |v: f64| if temp { v * 1.8 + 32.0 } else { v };
    let mut points = Vec::with_capacity(chosen.len());
    for (i, &p) in chosen.iter().enumerate() {
        if p.recorded > chosen[peak].recorded { peak = i; }
        if p.error() > chosen[worst].error() { worst = i; }
        lo = lo.min(p.recorded).min(p.model);
        hi = hi.max(p.recorded).max(p.model);
        let r = &trace.samples[p.index];
        let gap = i > 0 && p.segment != chosen[i - 1].segment;
        points.push(json!([r.t, dec(display(p.recorded)), dec(display(p.model)), gap, dec(r.vsp / KM_PER_MI), r.rpm.round(),
            (r.rpm > 400.0).then(|| dec(r.maf * 60.0 / r.rpm))]));
    }
    let (key, name, unit, digits) = meta;
    let unit = if temp { "°F" } else { unit };
    let mae = mae.as_f64().unwrap_or_default() * if temp { 1.8 } else { 1.0 };
    json!({ "key": key, "name": name, "unit": unit, "digits": digits, "mae": mae, "count": rows.len(),
        "peak": peak, "worst": worst, "lo": display(lo), "hi": display(hi), "points": points })
}

pub(super) fn charts(trace: &ReplayTrace) -> Value {
    let mut series: BTreeMap<_, Vec<Pair>> = SIGNALS.iter().map(|s| (s.0, vec![])).collect();
    let mut report = score_trace(trace, |index, key, model, recorded| {
        let Some(rows) = series.get_mut(key) else { return };
        // A brief return to normal load separates pulls even if the recording
        // itself has no time gap. Never connect those points across cruise.
        let segment = rows.last().map_or(0, |prev| {
            let dt = trace.samples[index].t - trace.samples[prev.index].t;
            let separate_pull = key == "pull_rpm_driver_only" && (index != prev.index + 1 || dt > 0.6);
            prev.segment + usize::from(dt > GAP || separate_pull)
        });
        rows.push(Pair { index, recorded, model, segment });
    });
    let mut plots = vec![];
    for meta in SIGNALS {
        let rows = &series[meta.0];
        if rows.len() >= 2 {
            plots.push(plot(trace, rows, meta, &report["channels"][meta.0]["mae"]));
        }
    }
    report["plots"] = Value::Array(plots);
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_chart_separates_short_cruises_and_matches_unassisted_errors() {
        let mut capture = crate::twin::ReplayCapture::default();
        for i in 0..10u8 {
            let mut engine = vec![0; 52];
            engine[18] = 40 + 2 * i;
            engine[6..8].copy_from_slice(&(if i == 7 { 24800u16 } else { 12000u16 }).to_be_bytes());
            let mut plate = vec![0; 14];
            plate[12..14].copy_from_slice(&16200u16.to_be_bytes());
            let mut cvt = vec![0; 36];
            cvt[4] = engine[18];
            cvt[23..25].copy_from_slice(&(if i == 0 || i == 5 { 0x2900u16 } else { 0x2940u16 }).to_be_bytes());
            cvt[28] = 112;
            for (lo, hi, payload) in [(0x10, 0x26, engine), (0x12, 0x26, plate), (0x22, 0x23, cvt)] {
                capture.pcm(f64::from(i) * 0.25, &[&[0x62, hi, lo][..], &payload].concat());
            }
        }
        let mut trace = capture.finish().unwrap();
        let report = charts(&trace);
        let key = "pull_rpm_driver_only";
        let plot = &report["plots"][1];
        assert_eq!(plot["key"], key);
        assert_eq!(plot["count"], 8);
        let points = plot["points"].as_array().unwrap();
        assert_eq!(points.iter().filter(|p| p[3] == true).count(), 1);
        let stats = &report["channels"][key];
        let worst = &points[plot["worst"].as_u64().unwrap() as usize];
        assert_eq!(worst[0], stats["worst_time_s"]);
        let mut errors: Vec<_> = points.iter().map(|p| (p[1].as_f64().unwrap() - p[2].as_f64().unwrap()).abs()).collect();
        errors.sort_by(f64::total_cmp);
        assert_eq!(stats["max_abs"], errors[7]);
        let p95 = errors[6] * 0.35 + errors[7] * 0.65;
        assert!((stats["p95_abs"].as_f64().unwrap() - p95).abs() < 0.001);
        for row in &mut trace.samples { row.pulley_ratio = None; row.throttle_command = None; }
        assert_eq!(charts(&trace)["plots"][1], *plot);
        for row in &mut trace.samples { row.shift_map = None; }
        assert!(charts(&trace)["plots"].as_array().unwrap().iter().all(|p| p["key"] != key));
    }

    #[test]
    fn display_preserves_pairs_outliers_and_capture_gaps() {
        // A real profile supplies the clock when present. All channel observations below are synthetic.
        let profile = "accord2015_gd101_j2534_drive_home";
        if !crate::simcapture::profiles_dir().join(format!("{profile}.json.gz")).exists() { return; }
        let trace = ReplayTrace::load(profile).unwrap();
        let rows: Vec<_> = (0..trace.samples.len()).map(|index| Pair {
            index, recorded: if index == 250 { 91.0 } else { 10.0 },
            model: if index == 610 { 110.0 } else { 9.0 }, segment: usize::from(index >= 500),
        }).collect();
        let p = plot(&trace, &rows, SIGNALS[0], &json!(1.0));
        let points = p["points"].as_array().unwrap();
        assert!(points.len() <= 807);
        assert_eq!(points[p["peak"].as_u64().unwrap() as usize][1], 91.0);
        assert_eq!(points[p["worst"].as_u64().unwrap() as usize][2], 110.0);
        assert_eq!(points.iter().filter(|r| r[3] == true).count(), 1);
        assert!(points.windows(2).all(|p| p[0][0].as_f64() <= p[1][0].as_f64()));
    }
}
