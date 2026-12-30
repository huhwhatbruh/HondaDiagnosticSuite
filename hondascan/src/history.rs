//! What the store knows about a car, shaped for front ends and for vehicle.md. Port of hondascan/history.py.
use crate::journal::render_vehicle;
use crate::store::Store;
use serde_json::{json, Map, Value};

pub const TRENDS: [(&str, &str); 8] = [
    ("CANFI", "VB"), ("CANFI", "ECT"), ("CANFI", "KLAFAVE"), ("CANFI", "ROLF"),
    ("CAN_TPMS", "FLAIR"), ("CAN_TPMS", "FRAIR"), ("CAN_TPMS", "RLAIR"), ("CAN_TPMS", "RRAIR"),
];

/// Tiny optional review index. Invalidated by changes to the source recording.
fn reviewed(folder: &std::path::Path) -> Option<Value> {
    let file = folder.join("drive-review.json");
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 { return None; }
    let review: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let raw = folder.join("frames.log").metadata().ok()?;
    (review["version"] == 1 && review["bytes"] == raw.len()
        && review["modified"] == json!(raw.modified().ok()?) && review["samples"].as_u64()? > 1
        && review["trip"]["gaps"] == 0 && review["trip"]["distance_km"].as_f64()? > 0.0
        && review["markdown"].as_str()?.starts_with("## Drive review from the original frames\n"))
        .then_some(review)
}

pub fn vehicle(store: &Store, vin: &str) -> Value {
    let mut sessions = store.sessions(vin, 200);
    for s in sessions.iter_mut() {
        // the list view needs the headline numbers, not every event
        let sm = s.get("summary").cloned().unwrap_or(Value::Null);
        let mut slim = Map::new();
        for k in ["duration_s", "trip", "codes", "notes", "reads"] {
            slim.insert(k.into(), sm.get(k).cloned().unwrap_or(Value::Null));
        }
        // Overlay only verified drive metrics. Other trip data stays as originally recorded.
        if let Some(review) = s["dir"].as_str().and_then(|d| reviewed(std::path::Path::new(d))) {
            let corrected = &review["trip"];
            if let Some(trip) = slim.get_mut("trip").filter(|v| v.is_object()) {
                if corrected["speed_integral_km"].is_number() {
                    trip["distance_km"] = corrected["distance_km"].clone();
                    trip["speed_integral_km"] = corrected["speed_integral_km"].clone();
                }
                if review["injector_seen"] == true && trip["fuel"]["engine_counter_l"].is_null()
                    && trip["distance_km"] == corrected["distance_km"] && corrected["fuel"]["economy"]["mpg_us"].is_number() {
                    trip["fuel"] = corrected["fuel"].clone();
                }
                if corrected["power_estimate"].is_object() {
                    trip["power_estimate"] = corrected["power_estimate"].clone();
                }
            }
        }
        s["summary"] = Value::Object(slim);
    }
    json!({"vin": vin, "sessions": sessions, "codes": store.dtc_history(vin), "trends": trends(store, vin), "calibration": calibration(store, vin)})
}

/// Each module's identity over the car's life: one entry per run of sessions that reported the same ECU ID and part number,
/// oldest first, with the session range. Two entries for one module mean its software, or the module itself, changed.
pub fn calibration(store: &Store, vin: &str) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for r in store.identities(vin) {
        let module = |e: &Value| e["address"] == r["address"] && e["system"] == r["system"];
        // compare with the newest entry of the same module, not the last one written: modules interleave
        match out.iter_mut().rev().find(|e| module(e)) {
            Some(e) if e["ecu_id"] == r["ecu_id"] && e["part_number"] == r["part_number"] => {
                e["last_session"] = r["session"].clone();
                e["last_seen"] = r["started"].clone();
                e["sessions"] = json!(e["sessions"].as_i64().unwrap_or(0) + 1);
            }
            _ => out.push(json!({"address": r["address"], "system": r["system"], "ecu_id": r["ecu_id"], "ecu_model": r["ecu_model"], "part_number": r["part_number"],
                                 "first_session": r["session"], "last_session": r["session"], "sessions": 1, "first_seen": r["started"], "last_seen": r["started"]})),
        }
    }
    out
}

pub fn trends(store: &Store, vin: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for (sy, sym) in TRENDS {
        let rows = store.trend(vin, sy, sym, 100);
        if !rows.is_empty() {
            out.insert(format!("{sy}.{sym}"), Value::Array(rows));
        }
    }
    out
}

pub fn session_detail(store: &Store, sid: i64) -> Result<Value, String> {
    let dir = store.session_dir(sid).ok_or_else(|| format!("no session {sid}"))?;
    let folder = std::path::Path::new(&dir);
    let mut md = std::fs::read_to_string(folder.join("summary.md")).unwrap_or_default();
    // An optional, offline drive-series review. Never parse a large capture on the live RPC thread.
    let review = folder.join("drive-review.md");
    if review.metadata().is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024) {
        if let Ok(text) = std::fs::read_to_string(review) {
            if text.starts_with("## Drive review from the original frames\n") {
                md = format!("{}\n\n{md}", text.trim_end());
            }
        }
    }
    let can_compare = folder.join("frames.log").metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
        && folder.join("summary.json").is_file();
    if !md.starts_with("## Drive review from the original frames\n") {
        if let Some(review) = reviewed(folder) {
            let text = review["markdown"].as_str().unwrap_or_default().trim_end();
            md = format!("{text}\n\n## Original session summary\n\n{md}");
        }
    }
    Ok(json!({"id": sid, "folder": dir, "summary_md": md, "can_compare": can_compare, "service_readings": store.service_readings(sid).unwrap_or_default()}))
}

/// vehicle.md from every session (no limit), so the totals of older sessions are complete.
pub fn write_vehicle(store: &Store, vin: &str) -> std::io::Result<()> {
    let md = render_vehicle(vin, &store.sessions(vin, -1), &store.dtc_history(vin), &trends(store, vin));
    std::fs::write(store.root.join("vehicles").join(vin).join("vehicle.md"), md)
}
