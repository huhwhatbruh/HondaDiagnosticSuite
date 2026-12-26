//! Decode one ECU's data-list replies from a recording's frames.log into a time series, with the database's converters.
//!
//! For looking at a drive after the fact (what the engine did when a misfire counter rose). Prints a row whenever a watched symbol
//! changes, then min/mean/max of each.
//!
//!   drive-series FRAMES.LOG [--system CANFI] [--address 0E] [SYMBOL ...]      (default symbols: NE ECT KNRTD KLAFAVE and the misfire counters)
use super::profile_from_capture::Reassembly;
use crate::db::Database;
use crate::livedata::LiveData;
use crate::transport::replay::parse_line;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

const MISFIRE: [&str; 3] = ["NMCYLOBS", "NMFACYL", "NMFBCYL"];
const DEFAULT: [&str; 4] = ["NE", "ECT", "KNRTD", "KLAFAVE"];

/// Python's `format(x, 'g')` (six significant digits).
pub fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    if !x.is_finite() {
        return if x.is_nan() { "nan".into() } else if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let e = format!("{:.5e}", x); // d.ddddde[-]x
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    if !(-4..6).contains(&exp) {
        let m = if mant.contains('.') { mant.trim_end_matches('0').trim_end_matches('.') } else { mant };
        return format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let decimals = (5 - exp).max(0) as usize;
    let s = format!("{x:.decimals$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// (time, payload) of one reassembled reply.
pub type TimedPayload = (f64, Vec<u8>);
/// Per symbol: (min, max, count, total).
type Stats = BTreeMap<String, (f64, f64, u64, f64)>;
/// A decoded series' working state: (symbol -> last value, the stats, the first timestamp, the last-printed row).
type SeriesState = (BTreeMap<String, f64>, Stats, Option<f64>, Option<BTreeMap<String, f64>>);

/// ISO-TP-reassembled (time, payload) from the ECU at `address` (the first frame's time), from `18DAF1<address>` lines tagged RX.
pub fn replies(text: &str, address: u32) -> Vec<TimedPayload> {
    let mut rx = Replies::new(address);
    text.lines().filter_map(|ln| rx.line(ln)).collect()
}

pub(crate) struct Replies {
    id: String,
    start: f64,
    partial: Reassembly,
}

impl Replies {
    pub(crate) fn new(address: u32) -> Self {
        Self { id: format!("18DAF1{address:02X}"), start: 0.0, partial: Reassembly::default() }
    }

    pub(crate) fn line(&mut self, line: &str) -> Option<TimedPayload> {
        let (t, ident, data, tx) = parse_line(line)?;
        if tx || !ident.eq_ignore_ascii_case(&self.id) || !t.is_finite() { return None; }
        if data.first()? >> 4 <= 1 { self.start = t; }
        self.partial.feed(&data).map(|payload| (self.start, payload))
    }
}

pub fn series(frames: &str, db: Arc<Database>, system: &str, address: u32, symbols: &[String]) -> std::io::Result<String> {
    let text = String::from_utf8_lossy(&std::fs::read(frames)?).into_owned();
    let live = LiveData::new(db);
    let want: Vec<&str> = if symbols.is_empty() { DEFAULT.to_vec() } else { symbols.iter().map(String::as_str).collect() };
    let listed: HashSet<i64> = live.dids(system, "DataList").into_iter().collect(); // the data list only: freeze-frame groups repeat symbols (ECT, NE)
    let (mut state, mut stats, mut t0, mut shown): SeriesState = (BTreeMap::new(), BTreeMap::new(), None, None);
    let mut out = String::new();
    for (t, p) in replies(&text, address) {
        if p.len() < 3 || p[0] != 0x62 || !listed.contains(&((p[1] as i64) << 8 | p[2] as i64)) {
            continue;
        }
        let t0v = *t0.get_or_insert(t);
        for s in live.signals(system, (p[1] as i64) << 8 | p[2] as i64).iter() {
            if want.contains(&s.symbol.as_str()) || (symbols.is_empty() && MISFIRE.iter().any(|m| s.symbol.starts_with(m))) {
                if let Some(v) = s.decode(&p[3..]).value {
                    state.insert(s.symbol.clone(), v);
                    let e = stats.entry(s.symbol.clone()).or_insert((v, v, 0, 0.0));
                    *e = (e.0.min(v), e.1.max(v), e.2 + 1, e.3 + v);
                }
            }
        }
        if !state.is_empty() && shown.as_ref() != Some(&state) {
            shown = Some(state.clone());
            let row: Vec<String> = state.iter().map(|(k, v)| format!("{k}={}", fmt_g(*v))).collect();
            let _ = writeln!(out, "{:8.1}  {}", t - t0v, row.join("  "));
        }
    }
    let _ = writeln!(out, "\nsymbol          min      mean       max   reads");
    for (k, (lo, hi, n, tot)) in &stats {
        let _ = writeln!(out, "{k:12} {:>8} {:9.3} {:>9} {n:7}", fmt_g(*lo), tot / *n as f64, fmt_g(*hi));
    }
    Ok(out)
}

/// Full-rate CANFI review. Read the capture once, without the simulator profile's
/// thinning or the history database's sample interval. Use live 2610 for power, 2660 for distance and 2662 for timing retard.
/// The repeated signals in freeze data 2620 describe another point in time.
pub fn review(frames: &str, db: Arc<Database>, address: u32) -> std::io::Result<String> {
    analyze(std::path::Path::new(frames), db, address, false).map(|r| r.0)
}

/// Save only the full-rate review. Original summaries, raw frames and History rows stay intact.
pub fn save_review(frames: &str, db: Arc<Database>, address: u32) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind, Write};
    let path = std::path::Path::new(frames);
    if path.file_name().is_none_or(|n| n != "frames.log") || !path.with_file_name("summary.json").is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "Select frames.log from a finished session."));
    }
    let before = path.metadata()?;
    let (text, mut review) = analyze(path, db, address, false)?;
    let after = path.metadata()?;
    if before.len() != after.len() || before.modified()? != after.modified()? {
        return Err(Error::new(ErrorKind::InvalidData, "The recording changed during review."));
    }
    review["version"] = serde_json::json!(1);
    review["bytes"] = serde_json::json!(after.len());
    review["modified"] = serde_json::json!(after.modified()?);
    review["markdown"] = serde_json::json!(text);
    let encoded = serde_json::to_vec(&review)?;
    let mut file = std::fs::File::create_new(path.with_file_name("drive-review.json"))?;
    file.write_all(&encoded)?;
    Ok(text)
}

/// Single-pass desktop review on a dedicated worker. No data is written to the session.
pub fn compare(frames: &std::path::Path, db: Arc<Database>) -> std::io::Result<serde_json::Value> {
    use std::io::{Error, ErrorKind};
    let meta = frames.metadata()?;
    if !meta.is_file() || meta.len() > 256 * 1024 * 1024 {
        return Err(Error::new(ErrorKind::InvalidInput, "Choose a regular drive log up to 256 MiB."));
    }
    analyze(frames, db, crate::twin::ECU_ADDRESS, true).map(|r| r.1)
}

// 2322 is relayed through the powertrain controller. It is independent
// evidence of wheel data, never proof of a direct ABS diagnostic session.
#[derive(Debug, Clone)]
struct WheelOutlier {
    t: f64,
    vsp: u8,
    fl: u8,
    fr: u8,
    rl: u8,
    rr: u8,
    wheel: &'static str,
    delta: i16,
}

fn format_elapsed_tenths(rel: f64) -> (u64, f64) {
    let tenths = (rel.max(0.0) * 10.0).round() as u64;
    (tenths / 600, (tenths % 600) as f64 / 10.0)
}

#[derive(Default)]
struct WheelEvidence {
    moving: usize,
    consistent: usize,
    outlier_count: usize,
    outliers: Vec<WheelOutlier>,
}

impl WheelEvidence {
    fn observe(&mut self, t: f64, p: &[u8]) {
        // CANCVT VLVEL1, VLVABSRL/RR/FL/FR on the recorded Accord.
        if p.len() < 23 || !(20..=250).contains(&p[4]) { return; }
        let (fl, fr, rl, rr) = (p[21], p[22], p[7], p[8]);
        // A missing wheel contributes to neither the agreement ratio nor the outlier count.
        let speeds = [fl, fr, rl, rr];
        if speeds.iter().any(|&w| w > 250) { return; }
        self.moving += 1;
        if speeds.iter().all(|&w| w.abs_diff(p[4]) <= 3) {
            self.consistent += 1;
        }
        let vals = [("FL", fl), ("FR", fr), ("RL", rl), ("RR", rr)];
        let mut worst: Option<(&'static str, i16)> = None;
        for (idx, (name, w)) in vals.iter().enumerate() {
            let mut others = [0u8; 3];
            let mut k = 0;
            for (j, (_, ow)) in vals.iter().enumerate() {
                if j != idx { others[k] = *ow; k += 1; }
            }
            others.sort_unstable();
            let med = others[1] as i16;
            let delta = *w as i16 - med;
            if delta.abs() >= 4 && worst.is_none_or(|(_, d)| delta.abs() > d.abs()) {
                worst = Some((name, delta));
            }
        }
        if let Some((wheel, delta)) = worst {
            self.outlier_count += 1;
            self.outliers.push(WheelOutlier { t, vsp: p[4], fl, fr, rl, rr, wheel, delta });
            if self.outliers.len() > 64 {
                self.outliers.sort_by_key(|a| std::cmp::Reverse(a.delta.abs()));
                self.outliers.truncate(20);
            }
        }
    }

    fn top_outliers(&self) -> Vec<WheelOutlier> {
        let mut v = self.outliers.clone();
        v.sort_by_key(|a| std::cmp::Reverse(a.delta.abs()));
        v.truncate(20);
        v
    }
}

fn analyze(frames: &std::path::Path, db: Arc<Database>, address: u32, compare: bool) -> std::io::Result<(String, serde_json::Value)> {
    use serde_json::json;
    let mut capture = compare.then(crate::twin::ReplayCapture::default);
    let mut wheels = WheelEvidence::default();
    let mut chassis = [("ABS", "18DA28F1", "18DAF128", 0usize, 0usize, 0usize),
                       ("EPS", "18DA30F1", "18DAF130", 0usize, 0usize, 0usize)];
    use crate::power::{torque_lbft, Airflow};
    use crate::trip::{Trip, GAP, KM_PER_MI};
    use crate::value::{Named, Val};
    use std::io::{BufRead, BufReader, Error, ErrorKind};
    let live = LiveData::new(db);
    let signals = live.signals("CANFI", 0x2610);
    let signal = |name: &str| signals.iter().find(|s| s.symbol == name)
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, format!("CANFI 2610 lacks {name}")));
    let (speed, rpm, air, injector) = (signal("VSP")?, signal("NE")?, signal("GAIR")?, signal("TOUT")?);
    let mut input = BufReader::new(std::fs::File::open(frames)?);
    let mut line = String::new();
    let mut rx = Replies::new(address);
    let mut estimator = Airflow::default();
    let odo = live.signals("CANFI", 0x2660);
    let odo = odo.iter().find(|s| s.symbol == "DSTODO");
    let knock = live.signals("CANFI", 0x2662);
    let knock = knock.iter().find(|s| s.symbol == "KNRTD");
    let mut trip = Trip::new();
    let mut alerts = crate::alerts::Alerts::new();
    let (mut retard_samples, mut max_retard, mut alerted) = (0, 0.0_f64, false);
    let (mut first, mut last) = (None, None::<f64>);
    let (mut samples, mut eligible, mut zero_pulse) = (0, 0, 0);
    let mut longest = 0.0_f64;
    let (mut peak, mut torque) = (None::<(f64, f64, f64, f64, f64)>, None::<(f64, f64, f64)>);
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 { break; }
        if let Some(c) = &mut capture {
            c.meter_line(&line);
            if line.split_once('#').is_some_and(|(head, _)| {
                head.get(head.len().saturating_sub(8)..).is_some_and(|id| chassis.iter().any(|(_, req, resp, ..)|
                    id.eq_ignore_ascii_case(req) || id.eq_ignore_ascii_case(resp)))
            }) {
                if let Some((_, id, bytes, tx)) = parse_line(&line) {
                    for (_, req, resp, asked, received, presence) in &mut chassis {
                        if tx && id.eq_ignore_ascii_case(req) && bytes.first().is_some_and(|b| b >> 4 <= 1) {
                            *asked += 1;
                            if bytes.starts_with(&[2, 0x3e, 0]) { *presence += 1; }
                        } else if !tx && id.eq_ignore_ascii_case(resp) {
                            *received += 1;
                        }
                    }
                }
            }
        }
        let Some((t, p)) = rx.line(&line) else { continue };
        if let Some(c) = &mut capture { c.pcm(t, &p); }
        if let Some(data) = p.strip_prefix(&[0x62, 0x23, 0x22]) {
            if address == crate::twin::ECU_ADDRESS { wheels.observe(t, data); }
            continue;
        }
        if let Some(data) = p.strip_prefix(&[0x62, 0x26, 0x60]) {
            if let Some(km) = odo.and_then(|s| s.decode(data).value) {
                trip.engine(t, &Named::from([("DSTODO".into(), Val::Num(km))]));
            }
            continue;
        }
        if let Some(data) = p.strip_prefix(&[0x62, 0x26, 0x62]) {
            if let Some(deg) = knock.and_then(|s| s.decode(data).value) {
                alerts.feed(t, &Named::from([("KNRTD".into(), Val::Num(deg))]));
                alerted |= alerts.active(t).iter().any(|a| a.id == "knock");
                max_retard = max_retard.max(deg);
                retard_samples += 1;
            }
            continue;
        }
        let Some(data) = p.strip_prefix(&[0x62, 0x26, 0x10]) else { continue };
        let (Some(v), Some(ne), Some(g), Some(ms)) = (speed.decode(data).value, rpm.decode(data).value,
            air.decode(data).value, injector.decode(data).value) else { continue };
        let elapsed = t - *first.get_or_insert(t);
        if let Some(prev) = last {
            let dt = t - prev;
            if dt < 0.0 {
                return Err(Error::new(ErrorKind::InvalidData, "engine capture timestamps run backwards"));
            }
            longest = longest.max(dt);
        }
        let row = Named::from([("VSP".into(), Val::Num(v)), ("NE".into(), Val::Num(ne)),
            ("GAIR".into(), Val::Num(g)), ("TOUT".into(), Val::Num(ms))]);
        trip.engine(t, &row);
        alerts.feed(t, &row);
        alerted |= alerts.active(t).iter().any(|a| a.id == "knock");
        last = Some(t);
        samples += 1;
        if ms == 0.0 && estimator.injector_seen && Airflow::default().hp(v, ne, g, None).is_some() { zero_pulse += 1; }
        let Some(hp) = estimator.hp(v, ne, g, Some(ms)) else { continue };
        eligible += 1;
        if peak.is_none_or(|p| hp > p.0) { peak = Some((hp, ne, v, g, elapsed)); }
        if let Some(lbft) = torque_lbft(hp, ne) {
            if torque.is_none_or(|p| lbft > p.0) { torque = Some((lbft, ne, elapsed)); }
        }
    }
    let (Some(start), Some(end)) = (first, last) else {
        return Err(Error::new(ErrorKind::InvalidData, format!("no complete CANFI 2610 replies at {address:02X}")));
    };
    let stamp = |t: f64| {
        let deci = (t * 10.0).round() as u64;
        format!("{}:{:02}.{}", deci / 600, deci / 10 % 60, deci % 10)
    };
    let mut out = String::from("## Drive review from the original frames\n\n");
    if let Some((hp, ne, v, g, t)) = peak {
        let _ = writeln!(out, "- Estimated peak power {hp:.1} hp at {ne:.0} rpm and {:.1} mph ({v:.0} km/h), {g:.2} g/s airflow, {} into the recording", v / KM_PER_MI, stamp(t));
    } else {
        out.push_str("- No qualifying power readings\n");
    }
    if let Some((lbft, ne, t)) = torque {
        let _ = writeln!(out, "- Estimated peak torque {lbft:.1} lb·ft at {ne:.0} rpm, {} into the recording", stamp(t));
    }
    let _ = writeln!(out, "- Engine readings {samples} over {} from the first engine reply, {eligible} used for power", stamp(end - start));
    let _ = writeln!(out, "- {zero_pulse} additional readings excluded because injector pulse width was zero");
    let summary = trip.summary();
    let gaps = &summary["gaps"];
    let km = summary["distance_km"].as_f64().unwrap_or_default();
    let distance = summary["speed_integral_km"].as_f64().unwrap_or(km);
    if summary["speed_integral_km"].is_number() {
        let _ = writeln!(out, "- Estimated distance {:.2} mi ({km:.3} km) using complete odometer intervals and speed at both ends", km / KM_PER_MI);
    }
    if estimator.injector_seen && gaps == 0 {
        let fuel = &summary["fuel"];
        if let (Some(litres), Some(mpg)) = (fuel["maf_estimate_l"].as_f64(), fuel["economy"]["mpg_us"].as_f64()) {
            let _ = writeln!(out, "- Estimated fuel {litres:.3} L and {mpg:.1} US mpg from airflow and injector activity");
        }
    }
    if wheels.moving > 0 {
        let _ = writeln!(out, "- All four PCM wheel speeds were within 3 km/h of output speed in {}/{} groups at 20 km/h or above. This does not establish direct ABS access.", wheels.consistent, wheels.moving);
    }
    if retard_samples > 0 {
        let result = if alerted { "triggered" } else { "did not trigger" };
        let _ = writeln!(out, "- Knock retard peaked at {max_retard:.1}° in {retard_samples} KNRTD readings. Replaying engine load and KNRTD {result} the live knock alert.");
    }
    let _ = writeln!(out, "- Speed integral {:.2} mi ({distance:.3} km), longest interval {longest:.3} s, {gaps} gaps over {GAP} s excluded", distance / KM_PER_MI);
    let top_outliers = wheels.top_outliers();
    if wheels.outlier_count > 0 {
        let _ = writeln!(out, "- Wheel-speed outliers (single wheel >= 4 km/h from other three): {} moving event(s) across {} groups",
            wheels.outlier_count, wheels.moving);
        for o in top_outliers.iter().take(5) {
            let rel = first.map_or(0.0, |t0| (o.t - t0).max(0.0));
            let (mins, secs) = format_elapsed_tenths(rel);
            let _ = writeln!(out, "  - {mins}:{secs:04.1} into recording: {} {:+} km/h (VSP {}, FL {} FR {} RL {} RR {})",
                o.wheel, o.delta, o.vsp, o.fl, o.fr, o.rl, o.rr);
        }
    }
    out.push_str("\nPower is estimated from intake airflow. Torque uses engine speed from the same reply. The two peaks can occur at different times.\n");
    let Some(capture) = capture else {
        return Ok((out, json!({"trip": summary, "injector_seen": estimator.injector_seen, "samples": samples})));
    };
    let trace = capture.finish().map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
    if !trace.samples.iter().any(|r| r.shift_map.is_some() && r.throttle_observed) {
        return Err(Error::new(ErrorKind::InvalidData, "The Accord comparison needs recorded throttle and CVT shift-map readings."));
    }
    let mut report = super::comparison::charts(&trace);
    let mut notes = vec![];
    let mut mileage = if summary["speed_integral_km"].is_number() {
        format!("Trip estimate  {:.2} mi from odometer intervals and speed   ·   Speed alone  {:.2} mi", km / KM_PER_MI, distance / KM_PER_MI)
    } else {
        format!("Speed integral  {:.2} mi", distance / KM_PER_MI)
    };
    if let Some(model) = report["model_distance_km"].as_f64() {
        mileage.push_str(&format!("   ·   Simulated  {:.2} mi", model / KM_PER_MI));
    } else {
        mileage.push_str(&format!("   ·   {gaps} gaps over {GAP} s excluded"));
    }
    if let Some(mpg) = summary["fuel"]["economy"]["mpg_us"].as_f64().filter(|_| estimator.injector_seen && gaps == 0) {
        mileage.push_str(&format!("   ·   Est. {mpg:.1} mpg"));
    }
    notes.push(mileage);
    if retard_samples > 0 {
        let outcome = if alerted { "Live alert triggered on replay" } else { "No live alert on replay" };
        notes.push(format!("Peak retard  {max_retard:.1}°   ·   {retard_samples} recorded readings   ·   {outcome}"));
    }
    report["chassis"] = json!(chassis.iter().map(|(name, _, _, requests, replies, presence)| {
        json!({"name":name, "direct_requests":requests, "tester_present":presence, "response_frames":replies})
    }).collect::<Vec<_>>());
    let checks: Vec<_> = chassis.iter().map(|(name, _, _, asks, rx, presence)| match (*asks, *rx) {
        (0, 0) => format!("{name}   No direct request recorded"),
        (_, 0) if asks == presence => format!("{name}   Presence check only, no reply"),
        (1, 0) => format!("{name}   One direct request, no reply"),
        (_, 0) => format!("{name}   {asks} direct requests, no reply"),
        _ => format!("{name}   {rx} response frames"),
    }).collect();
    notes.push(checks.join("     ·     "));
    report["wheel_speeds"] = json!({
        "moving_groups": wheels.moving,
        "all_four_within_3_kmh": wheels.consistent,
        "outlier_count": wheels.outlier_count,
        "outliers": top_outliers.iter().map(|o| {
            let rel = first.map_or(0.0, |t0| (o.t - t0).max(0.0));
            json!({"elapsed_s": rel, "wheel": o.wheel, "delta_kmh": o.delta,
                   "vsp": o.vsp, "fl": o.fl, "fr": o.fr, "rl": o.rl, "rr": o.rr})
        }).collect::<Vec<_>>(),
    });
    if wheels.moving > 0 {
        let mut msg = format!("PCM wheel speeds   All four within 3 km/h of output speed in {}/{} groups above 19 km/h.",
            wheels.consistent, wheels.moving);
        if wheels.outlier_count > 0 {
            msg.push_str(&format!(" {} single-wheel outlier(s) >= 4 km/h.", wheels.outlier_count));
        }
        notes.push(msg);
    }
    if let Some(n) = report["ratio_samples"].as_u64().filter(|&n| n > 0) {
        notes.push(format!("CVT replay   Recorded pulley ratio used for {n} of {samples} readings."));
    }
    if let (Some(n), Some(mae), Some(base)) = (report["channels"]["pull_rpm"]["n"].as_u64(),
        report["channels"]["pull_rpm"]["mae"].as_f64(), report["channels"]["pull_rpm_without_ratio"]["mae"].as_f64()) {
        notes.push(format!("High load   {n} readings   ·   Mean error {mae:.0} rpm on replay"));
        if let Some(driver) = report["channels"]["pull_rpm_driver_only"]["mae"].as_f64() {
            let count = report["command_samples"].as_u64().unwrap_or(0);
            if count > 0 {
                notes.push(format!("Without pulley ratio   {base:.0} rpm mean error using throttle commands on {count} readings"));
            }
            let stats = &report["channels"]["pull_rpm_driver_only"];
            if let (Some(p95), Some(max)) = (stats["p95_abs"].as_f64(), stats["max_abs"].as_f64()) {
                notes.push(format!("Speed, throttle and shift map only   Mean {driver:.0} rpm   ·   95th percentile {p95:.0} rpm   ·   Worst {max:.0} rpm"));
            }
        }
    }
    let coverage = trace.samples.iter().filter(|r| r.shift_map.is_some() && r.throttle_observed).count();
    if coverage < trace.samples.len() {
        notes.push(format!("Throttle and CVT inputs matched {coverage} of {samples} readings. Other intervals use model defaults."));
    }
    report["notes"] = json!(notes);
    report["trip"] = summary;
    report["knock"] = json!({"samples":retard_samples,"peak":(retard_samples > 0).then_some(max_retard),
        "alerted":(retard_samples > 0).then_some(alerted)});
    Ok((out, report))
}

#[cfg(test)]
mod tests {
    use super::{WheelEvidence, format_elapsed_tenths};

    #[test]
    fn wheel_evidence_requires_a_complete_moving_group_and_all_four_wheels() {
        let mut w = WheelEvidence::default();
        let mut p = [0u8; 36];
        w.observe(0.0, &p);
        for i in [4, 7, 8, 21, 22] { p[i] = 51; }
        w.observe(1.0, &p[..22]);
        p[21] = 54;
        w.observe(2.0, &p);
        p[7] = 0;
        w.observe(3.0, &p);
        p[4] = 255;
        w.observe(4.0, &p);
        assert_eq!((w.moving, w.consistent), (2, 1));
        assert_eq!(w.outlier_count, 1);
        assert_eq!(w.outliers[0].wheel, "RL");
        assert_eq!(w.outliers[0].delta, -51);
        // Single-wheel -9 km/h splash drag (matches sid=203 at 18:35.9).
        p[4] = 75; p[21] = 70; p[22] = 79; p[7] = 79; p[8] = 79;
        w.observe(5.0, &p);
        assert_eq!(w.outlier_count, 2);
        assert_eq!(w.outliers[1].wheel, "FL");
        assert_eq!(w.outliers[1].delta, -9);
        // Unavailable 0xFF wheel sentinel must not fire as a bogus +176 km/h outlier.
        p[4] = 75; p[21] = 255; p[22] = 75; p[7] = 75; p[8] = 75;
        w.observe(6.0, &p);
        assert_eq!(w.outlier_count, 2);
        assert_eq!((w.moving, w.consistent), (3, 1), "an unavailable wheel is not a measured disagreement");
        for i in [4, 7, 8, 21, 22] { p[i] = 250; }
        p[8] = 251;
        w.observe(7.0, &p);
        assert_eq!((w.moving, w.consistent), (3, 1), "an unavailable wheel cannot confirm agreement either");
        // Rounded tenths carry cleanly across minute boundaries (never 0:60.0).
        assert_eq!(format_elapsed_tenths(59.96), (1, 0.0));
        assert_eq!(format_elapsed_tenths(125.44), (2, 5.4));
    }
}
