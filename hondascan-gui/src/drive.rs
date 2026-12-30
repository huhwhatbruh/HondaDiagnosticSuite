//! This drive: distance, fuel and economy. Every number comes from hondascan.trip (the backend's `status`), shown in display units.
use crate::api::Status;
use crate::format::{clock, fmt, convert, economy, metric};
use serde_json::{json, Value};

/// The card as QML draws it: `{note, message, stats: [{label, text, unit, hint}]}`; no stats while there is no drive to show.
pub fn drive_json(status: Option<&Status>) -> Value {
    let trip = status.filter(|s| s.recording).and_then(|s| s.trip.as_ref()).filter(|t| t.duration_s > 0.0);
    let Some((s, t)) = status.zip(trip) else {
        let asleep = status.is_some_and(|s| s.asleep);
        let message = if asleep { "The car is off. The last drive is saved in History." } else { "Starts with the first engine readings." };
        return json!({ "note": "", "message": message, "stats": [] });
    };
    let idle = if t.times_s.engine > 0.0 && t.times_s.engine.is_finite() && t.times_s.idle.is_finite() {
        (t.times_s.idle / t.times_s.engine * 100.0).clamp(0.0, 100.0).round() + 0.0
    } else {
        0.0
    };
    let fuel = t.fuel.engine_counter_l.or(t.fuel.maf_estimate_l);
    let (distance, distance_unit) = convert(t.distance_km, "km");
    let volume = |l| format!("{:.2}", convert(l, "Litre").0);
    let economy = t.fuel.economy.as_ref().map(economy);
    let dash = || "—".to_string();
    let stat = |label: &str, text: String, unit: &str, hint: &str| json!({ "label": label, "text": text, "unit": unit, "hint": hint });
    let unit_if = |known: bool, unit: &'static str| if known { unit } else { "" };
    let (engine_label, engine_s, engine_hint) = match t.engine_run_s {
        Some(s) => ("PCM Eng Run Time", s, "ERUNTM counter (keeps counting during idle-stop)"),
        None => ("Engine time", t.times_s.engine, "time with engine running (RPM > 0)"),
    };
    json!({
        "note": format!("Recording {} · saved per VIN", clock(t.duration_s)),
        "message": "",
        "stats": [
            stat("Distance", fmt(distance), &distance_unit, "Integrated speed, adjusted over reliable whole-kilometre odometer intervals when available"),
            stat(engine_label, clock(engine_s), "", engine_hint),
            stat("Fuel used", fuel.map_or_else(dash, volume), unit_if(fuel.is_some(), if metric() { "L" } else { "gal" }),
                 "the engine's own fuel counter, else estimated from airflow"),
            stat("Economy", economy.map_or_else(dash, |(v, _)| format!("{v:.1}")), economy.map_or("", |(_, u)| u),
                 if metric() { "needs 100 m of driving" } else { "needs about 328 ft of driving" }),
            stat("Fuel flow now", s.fuel_flow_lph.map_or_else(dash, volume), unit_if(s.fuel_flow_lph.is_some(), if metric() { "L/h" } else { "gal/h" }),
                 "airflow ÷ 14.7 ÷ 0.745 g/cc; zero during fuel cut"),
            stat("Idle", format!("{idle}"), "%", "engine running, car standing"),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Economy, Fuel, Times, Trip};

    fn driving(trip: Trip) -> Status { Status { recording: true, trip: Some(trip), ..Default::default() } }

    #[test]
    fn a_drive_is_shown_in_us_units_and_what_is_unknown_is_a_dash() {
        let s = driving(Trip { duration_s: 125.0, distance_km: 10.0, times_s: Times { engine: 100.0, idle: 25.0 },
            fuel: Fuel { engine_counter_l: Some(3.785411784), ..Default::default() }, ..Default::default() });
        let j = drive_json(Some(&s));
        let stats = j["stats"].as_array().unwrap();
        let get = |l: &str| stats.iter().find(|x| x["label"] == l).unwrap();
        assert_eq!((get("Distance")["text"].as_str(), get("Distance")["unit"].as_str()), (Some("6.21"), Some("mi")));
        assert_eq!((get("Fuel used")["text"].as_str(), get("Fuel used")["unit"].as_str()), (Some("1.00"), Some("gal")));
        assert_eq!((get("Economy")["text"].as_str(), get("Economy")["unit"].as_str()), (Some("—"), Some("")), "no economy yet: a dash and no unit");
        assert_eq!(get("Idle")["text"], "25");
        assert_eq!(j["note"], "Recording 2:05 · saved per VIN");
    }

    #[test]
    fn the_fuel_counter_wins_over_the_airflow_estimate_and_economy_has_its_unit() {
        let both = driving(Trip { duration_s: 1.0, fuel: Fuel { engine_counter_l: Some(3.785411784), maf_estimate_l: Some(7.570823568),
            economy: Some(Economy { mpg_us: 31.46, l_per_100km: 7.48, ..Default::default() }) }, ..Default::default() });
        let j = drive_json(Some(&both));
        assert_eq!(j["stats"][2]["text"], "1.00", "the engine's own counter, not the estimate");
        assert_eq!((j["stats"][3]["text"].as_str(), j["stats"][3]["unit"].as_str()), (Some("31.5"), Some("mpg")));
        crate::format::set_metric(true);
        let metric = drive_json(Some(&both));
        assert_eq!(metric["stats"][2]["text"], "3.79");
        assert_eq!(metric["stats"][3]["text"], "7.5");
        assert_eq!(metric["stats"][3]["unit"], "L/100 km");
        crate::format::set_metric(false);
    }

    #[test]
    fn without_a_drive_it_says_why() {
        assert_eq!(drive_json(None)["message"], "Starts with the first engine readings.");
        let asleep = Status { asleep: true, ..Default::default() };
        assert_eq!(drive_json(Some(&asleep))["message"], "The car is off. The last drive is saved in History.");
        assert!(drive_json(Some(&asleep))["stats"].as_array().unwrap().is_empty());
    }

    #[test]
    fn engine_time_labels_eruntm_separately_from_rpm_running_time() {
        let pcm = driving(Trip { duration_s: 10.0, engine_run_s: Some(125.0), times_s: Times { engine: 60.0, idle: 0.0 }, ..Default::default() });
        let j = drive_json(Some(&pcm));
        assert_eq!(j["stats"][1]["label"], "PCM Eng Run Time");
        assert_eq!(j["stats"][1]["text"], "2:05");
        assert!(j["stats"][1]["hint"].as_str().unwrap().contains("idle-stop"));

        let fallback = driving(Trip { duration_s: 10.0, engine_run_s: None, times_s: Times { engine: 60.0, idle: 0.0 }, ..Default::default() });
        let j = drive_json(Some(&fallback));
        assert_eq!(j["stats"][1]["label"], "Engine time");
        assert_eq!(j["stats"][1]["text"], "1:00");
        assert_eq!(j["stats"][1]["hint"], "time with engine running (RPM > 0)");
    }

    #[test]
    fn idle_percentage_is_clamped_and_handles_non_finite_values() {
        let over = driving(Trip { duration_s: 10.0, times_s: Times { engine: 10.0, idle: 15.0 }, ..Default::default() });
        assert_eq!(drive_json(Some(&over))["stats"][5]["text"], "100");
        let neg = driving(Trip { duration_s: 10.0, times_s: Times { engine: 10.0, idle: -0.001 }, ..Default::default() });
        assert_eq!(drive_json(Some(&neg))["stats"][5]["text"], "0");
        let nan = driving(Trip { duration_s: 10.0, times_s: Times { engine: 10.0, idle: f64::NAN }, ..Default::default() });
        assert_eq!(drive_json(Some(&nan))["stats"][5]["text"], "0");
    }
}
