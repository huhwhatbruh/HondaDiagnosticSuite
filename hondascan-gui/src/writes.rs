//! Writing functions: the ones the backend offers for a system (hondascan write.rs, each cited to the HDS function that
//! defines it), the dialog that asks before every run, and the result notice. This changes stored data in the car's computer,
//! so it is deliberately heavier than a test: the car's VIN has to be known, the box has to be ticked, and the backend checks
//! HDS's own conditions and reads the old value before it writes anything. This module builds nothing for the backend unless
//! the VIN is known, the box was ticked and the function is one the backend offers for this system.
use crate::api::{Ecu, WriteFn, WriteResult};
use serde_json::{json, Value};

/// The write functions for this system (the database system name), in the backend's order.
pub fn for_system<'a>(writes: &'a [WriteFn], ecu: &Ecu) -> Vec<&'a WriteFn> {
    if ecu.system.is_empty() { return Vec::new(); }
    writes.iter().filter(|w| w.system == ecu.system).collect()
}

fn bit(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "1",
        Some(false) => "0",
        None => "?",
    }
}

/// A finished run's line for a notice.
pub fn result_text(r: &WriteResult) -> String {
    let read = if r.kind == "routine_status" {
        // The meter's proof is the routine status itself: HDS's pending value while the reset runs, the final status
        // byte when the poll ends (0 is complete; the runner reports anything else as a failure).
        let v = |v: Option<u32>| v.map_or_else(|| "?".to_string(), |x| format!("0x{x:02X}"));
        format!("routine status 0x{:02X} -> {}", r.pending.unwrap_or(0), v(r.new_value))
    } else if r.kind == "did_fields" {
        let fields: Vec<String> = r.fields.iter().map(|f| {
            let old = f.old_value.map_or_else(|| "?".to_string(), |x| format!("0x{x:02X}"));
            let new = f.new_value.map_or_else(|| "?".to_string(), |x| format!("0x{x:02X}"));
            format!("{} {old} -> {new} ({})", f.name, if f.ok { "ok" } else { "not confirmed" })
        }).collect();
        if fields.is_empty() { "no fields read".into() } else { fields.join(", ") }
    } else if r.kind == "write_ack" {
        // EPSSTANGCLR has no readable learned-value field: the positive 6E <DID> reply is the whole proof.
        match &r.ack {
            Some(a) if !a.is_empty() => format!("write acknowledgement {a}"),
            _ => "no write acknowledgement".into(),
        }
    } else if r.poll_ms > 0 {
        let n = |v: Option<u32>| v.map_or_else(|| "?".to_string(), |x| x.to_string());
        let label = if r.old_label.is_empty() { "read-back" } else { r.old_label.as_str() };
        format!("{label} {} -> {}", n(r.old_value), n(r.new_value))
    } else {
        format!("read-back {} -> {}", bit(r.old), bit(r.new))
    };
    if r.errors.is_empty() { read } else { format!("{read}; {}", r.errors.join("; ")) }
}

fn nrc_list(codes: &[u8]) -> String {
    codes.iter().map(|c| format!("NRC 0x{c:02X}")).collect::<Vec<_>>().join("/")
}

/// An optional HDS routine that runs before the main start (CANABS_ALLSENSOR clear before calibration), with its
/// monitor and any accepted start NRC that makes HDS skip that monitor.
fn prep_text(w: &WriteFn) -> String {
    if w.prep_start.is_empty() { return String::new(); }
    let mut s = format!("prep {}", w.prep_start);
    if !w.prep_monitor.is_empty() {
        s.push_str(&format!(" · prep monitor {}", w.prep_monitor));
    }
    if !w.prep_start_nrc.is_empty() {
        s.push_str(&format!(" ({} on the prep start skips its monitor)", nrc_list(&w.prep_start_nrc)));
    }
    s
}

/// What the card says HDS does after the start: a fixed wait, a poll window, HDS's routine-status monitor,
/// sequential fields, or a data-record write.
fn when(w: &WriteFn) -> String {
    let main = if !w.monitor.is_empty() {
        format!("sends {} · then polls {} for up to {:.0} s", w.start, w.monitor, w.timeout_s)
    } else if !w.fields.is_empty() {
        let names: Vec<&str> = w.fields.iter().map(|f| f.name.as_str()).collect();
        format!("sends {} · polls {} sequentially for up to {:.0} s each", w.start, names.join(", "), w.timeout_s)
    } else if !w.write.is_empty() {
        format!("sends {} · then {} · requires the positive acknowledgement", w.start, w.write)
    } else if w.poll_ms > 0 {
        format!("sends {} · polls every {} ms for up to {:.0} s", w.start, w.poll_ms, w.timeout_s)
    } else {
        format!("sends {} · waits {:.0} s", w.start, w.wait_s)
    };
    if w.prep_start.is_empty() { main } else { format!("sends {} · then {main}", prep_text(w)) }
}

/// The VIN as the dialog needs it: known, or not (an empty or "UNKNOWN" VIN is not known).
fn known(vin: Option<&str>) -> Option<&str> { vin.filter(|v| !v.is_empty() && *v != "UNKNOWN") }

/// The Writes tab: each function with its timing, conditions, read-back and source, and the run dialog's words.
pub fn writes_json(ecu: &Ecu, writes: &[WriteFn], vin: Option<&str>) -> Value {
    let vin = known(vin);
    let list: Vec<Value> = for_system(writes, ecu).iter().map(|w| {
        let main_sends = if w.kind == "routine_status" {
            format!("{} · monitor {}", w.start, w.monitor)
        } else if w.kind == "did_fields" {
            let fields: Vec<String> = w.fields.iter().map(|f| format!("{} byte {} mask 0x{}", f.name, f.byte, f.mask)).collect();
            format!("{} (read-back DID 0x{:04X} fields {}{})", w.start, w.did, fields.join(", "),
                if w.write.is_empty() { String::new() } else { format!(" · then {}", w.write) })
        } else if w.kind == "write_ack" {
            format!("{} · then {} (requires the positive 6E acknowledgement)", w.start, w.write)
        } else if w.snapshot {
            format!("{} (full DID 0x{:04X} snapshot stored; read-back DID 0x{:04X} byte {}, mask 0x{:02X})", w.start, w.did, w.did, w.byte, w.mask)
        } else {
            format!("{} (read-back DID 0x{:04X} byte {}, mask 0x{:02X})", w.start, w.did, w.byte, w.mask)
        };
        let sends = if w.prep_start.is_empty() {
            format!("Sends: {main_sends}")
        } else {
            format!("Sends: {} · then {}", prep_text(w), main_sends)
        };
        let stop_note = if w.kind == "write_ack" {
            "HDS sends no stop and defines no readable learned-value field; the positive acknowledgement is the proof, and the old DID snapshot is stored before the write."
        } else if w.stop.is_empty() {
            "HDS sends no stop for this one; it polls the read-back until the routine reports done."
        } else if w.stop_on_success {
            "HDS sends the stop on completion and on failure."
        } else {
            ""
        };
        let mut notes = vec![format!("Reads back: {}", w.read_back)];
        if !w.prep_start.is_empty() {
            let mut note = format!("HDS runs the prep routine {} first (monitor {}", w.prep_start, w.prep_monitor);
            if !w.prep_start_nrc.is_empty() {
                note.push_str(&format!("; {} on its start skips that monitor", nrc_list(&w.prep_start_nrc)));
            }
            note.push_str(").");
            notes.push(note);
        }
        if !stop_note.is_empty() {
            notes.push(match (w.kind.as_str(), w.stop.is_empty(), w.stop_on_success) {
                ("write_ack", _, _) => stop_note.to_string(),
                (_, true, _) => stop_note.to_string(),
                (_, false, true) => format!("HDS sends the stop {} on completion and on failure.", w.stop),
                _ => stop_note.to_string(),
            });
        }
        for (i, p) in w.prompts.iter().enumerate() {
            notes.push(format!("Stage {} instruction from HDS: {p}", i + 1));
        }
        json!({
            "key": w.key, "name": w.name, "when": when(w),
            "no_stop": if w.stop.is_empty() { "HDS sends no stop" } else { "" },
            "conditions": w.conditions, "read_back": format!("Read-back: {}", w.read_back), "source": format!("HDS: {}", w.source),
            "can_run": vin.is_some(),
            "dialog": {
                "title": format!("Run “{}”?", w.name),
                "body": format!("This sends a routine or data-record write HDS itself uses to the car's computer ({}); it changes stored \
                    adaptation data. It has been tested against a fake ECU only and has never run on a car, so treat the outcome as unproven \
                    until the read-back or acknowledgement says otherwise.", ecu.display),
                "sends": sends,
                "reads_back": format!("Reads back: {}", w.read_back),
                "stop_note": stop_note,
                "prompts": w.prompts,
                "notes": notes,
                "conditions_lead": "The conditions are checked from live data before anything is sent:",
                "vin_line": match vin {
                    Some(v) => format!("The car's VIN is {v}; a mismatch refuses before anything is sent."),
                    None => "The VIN was not read: run a scan first. Without it the backend will refuse.".into(),
                },
            },
        })
    }).collect();
    json!({
        "writes": list,
        "none": "No write functions are offered for this module. Only functions HDS itself defines are ever listed.",
        "intro": "These change data stored in the car's computer (adaptation values). Each one asks first, checks the conditions HDS's own \
            function checks, reads the old value and only then sends the routine the car's computer already knows. Nothing here has run on a car yet.",
        "tick": "I understand this writes stored data to the car, the car is parked with the ignition on, and I accept that this \
            function has never been run on a car",
        "vin_known": vin.is_some(),
    })
}

/// The request that runs a write, or why it is not built: the VIN the scan read (the backend re-reads the ECU's VIN and refuses a
/// mismatch), the ticked box, and a function the backend offers for this system. The backend refuses without `confirm: true`,
/// checks HDS's conditions, keeps the old value and logs every frame.
pub fn run_params(ecu: &Ecu, writes: &[WriteFn], key: &str, vin: Option<&str>, ticked: bool) -> Result<Value, String> {
    if !ticked { return Err("The box was not ticked: nothing was sent.".into()); }
    let Some(vin) = known(vin) else { return Err("The VIN was not read: run a scan first. Nothing was sent.".into()) };
    let w = for_system(writes, ecu).into_iter().find(|w| w.key == key).ok_or("This system has no such function: nothing was sent.")?;
    Ok(json!({ "address": ecu.address, "key": w.key, "vin": vin, "confirm": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(key: &str, system: &str) -> WriteFn { WriteFn { key: key.into(), system: system.into(), ..Default::default() } }
    fn pcm() -> Ecu { Ecu { address: 0x0E, system: "CANFI".into(), display: "PGM-FI".into(), ..Default::default() } }

    #[test]
    fn only_the_writes_of_this_system_are_listed() {
        let all = [w("evtc_learn", "CANFI"), w("ckp_learn", "CANFI"), w("abs_something", "CANABS")];
        let keys: Vec<&str> = for_system(&all, &pcm()).iter().map(|w| w.key.as_str()).collect();
        assert_eq!(keys, ["evtc_learn", "ckp_learn"]);
        assert!(for_system(&all, &Ecu::default()).is_empty(), "a module without a database system has no writes");
    }

    #[test]
    fn the_result_line_names_the_read_back_and_any_problems() {
        let r = WriteResult { old: Some(false), new: Some(true), ..Default::default() };
        assert_eq!(result_text(&r), "read-back 0 -> 1");
        let r = WriteResult { old: Some(false), new: Some(false), errors: vec!["stop routine: no response".into()], ..Default::default() };
        assert_eq!(result_text(&r), "read-back 0 -> 0; stop routine: no response");
    }

    #[test]
    fn a_polling_write_names_its_status_code() {
        let r = WriteResult { old_label: "SLPLMOD".into(), old_value: Some(0), new_value: Some(2), poll_ms: 100, ..Default::default() };
        assert_eq!(result_text(&r), "SLPLMOD 0 -> 2");
        let r = WriteResult { old_label: "CUSTOM".into(), old_value: Some(0), new_value: Some(3), error_value: Some(1), poll_ms: 100,
            errors: vec!["routine reported an error".into()], ..Default::default() };
        assert_eq!(result_text(&r), "CUSTOM 0 -> 3; routine reported an error");
        let r = WriteResult { old_value: Some(0), new_value: Some(1), poll_ms: 100, ..Default::default() };
        assert_eq!(result_text(&r), "read-back 0 -> 1");
    }

    #[test]
    fn a_routine_status_write_names_the_status_byte() {
        // The meter's proof is the routine status: HDS's pending value 0x7F while the reset runs, 0 when complete.
        let r = WriteResult { kind: "routine_status".into(), pending: Some(0x7F), new_value: Some(0), ..Default::default() };
        assert_eq!(result_text(&r), "routine status 0x7F -> 0x00");
        let r = WriteResult { kind: "routine_status".into(), pending: Some(0x7F), new_value: Some(5), error_value: Some(5),
            errors: vec!["routine status 0x05 (HDS treats any value other than 0x7F or 0x00 as failure)".into()], ..Default::default() };
        assert_eq!(result_text(&r), "routine status 0x7F -> 0x05; routine status 0x05 (HDS treats any value other than 0x7F or 0x00 as failure)");
    }

    #[test]
    fn the_card_says_which_timing_hds_uses() {
        let mut f = w("evtc_learn", "CANFI");
        f.start = "31 01 02 18 02".into();
        f.wait_s = 2.0;
        assert_eq!(when(&f), "sends 31 01 02 18 02 · waits 2 s");
        f.poll_ms = 100;
        f.timeout_s = 8.0;
        assert_eq!(when(&f), "sends 31 01 02 18 02 · polls every 100 ms for up to 8 s");
    }

    #[test]
    fn nothing_is_built_for_the_backend_without_the_vin_the_tick_and_a_function_of_this_system() {
        let all = [w("evtc_learn", "CANFI"), w("abs_something", "CANABS")];
        let vin = Some("1HGCR2F3XFA000000");
        assert!(run_params(&pcm(), &all, "evtc_learn", vin, false).is_err(), "unticked: nothing is sent");
        for bad in [None, Some(""), Some("UNKNOWN")] { assert!(run_params(&pcm(), &all, "evtc_learn", bad, true).is_err(), "no known VIN, no write: {bad:?}"); }
        assert!(run_params(&pcm(), &all, "abs_something", vin, true).is_err(), "a function of another system is not run from this one");
        assert!(run_params(&pcm(), &all, "nope", vin, true).is_err());
        let p = run_params(&pcm(), &all, "evtc_learn", vin, true).unwrap();
        assert_eq!(p, json!({ "address": 14, "key": "evtc_learn", "vin": "1HGCR2F3XFA000000", "confirm": true }), "confirm is always true in what is sent");
    }

    #[test]
    fn the_run_button_waits_for_a_known_vin_and_the_dialog_says_which_state_it_is_in() {
        let all = [WriteFn { name: "E-VTC learn".into(), start: "31 01 02 18 02".into(), kind: "routine_status".into(), monitor: "22 7F00".into(),
            timeout_s: 8.0, ..w("evtc_learn", "CANFI") }];
        let no_vin = writes_json(&pcm(), &all, None);
        assert_eq!((no_vin["writes"][0]["can_run"].as_bool(), no_vin["vin_known"].as_bool()), (Some(false), Some(false)));
        assert!(no_vin["writes"][0]["dialog"]["vin_line"].as_str().unwrap().starts_with("The VIN was not read"));
        let with = writes_json(&pcm(), &all, Some("1HGCR2F3XFA000000"));
        assert_eq!(with["writes"][0]["can_run"], true);
        assert_eq!(with["writes"][0]["dialog"]["sends"], "Sends: 31 01 02 18 02 · monitor 22 7F00");
        assert_eq!(with["writes"][0]["no_stop"], "HDS sends no stop");
        assert_eq!(with["writes"][0]["when"], "sends 31 01 02 18 02 · then polls 22 7F00 for up to 8 s");
    }

    #[test]
    fn cvt_stage_two_and_meter_items_six_and_seven_render_their_cards_and_results() {
        let cvt = Ecu { address: 0x18, system: "CANCVT".into(), display: "CVT".into(), ..Default::default() };
        let meter = Ecu { address: 0x60, system: "CAN_METER".into(), display: "Gauge Assembly".into(), ..Default::default() };
        let all = [
            WriteFn { name: "CVT inclination-sensor learn (stage two, count 17)".into(), start: "31 01 11 49".into(),
                kind: "did".into(), did: 0x2340, byte: 29, mask: 0xFF, poll_ms: 100, timeout_s: 8.0,
                read_back: "CVT,SLPLMOD = 2 or 18 (success)".into(), source: "CVT_ISL".into(), ..w("cvt_isl_learn_two_1", "CANCVT") },
            WriteFn { name: "CVT inclination-sensor learn (stage two, count 34)".into(), start: "31 01 11 49".into(),
                kind: "did".into(), did: 0x2340, byte: 29, mask: 0xFF, poll_ms: 100, timeout_s: 8.0,
                read_back: "CVT,SLPLMOD = 2 or 18 (success)".into(), source: "CVT_ISL".into(), ..w("cvt_isl_learn_two_2", "CANCVT") },
            WriteFn { name: "US smart maintenance reset (item 6)".into(), start: "31 01 70 27".into(),
                kind: "routine_status".into(), monitor: "31 03 70 27".into(), poll_ms: 100, timeout_s: 10.0,
                read_back: "routine 0x7027 status".into(), source: "USM_Item".into(), ..w("meter_maint_6", "CAN_METER") },
            WriteFn { name: "US smart maintenance reset (item 7)".into(), start: "31 01 70 28".into(),
                kind: "routine_status".into(), monitor: "31 03 70 28".into(), poll_ms: 100, timeout_s: 10.0,
                read_back: "routine 0x7028 status".into(), source: "USM_Item".into(), ..w("meter_maint_7", "CAN_METER") },
        ];
        let vin = Some("1HGCR2F3XFA000000");

        let cvt_v = writes_json(&cvt, &all, vin);
        assert_eq!(cvt_v["writes"].as_array().unwrap().len(), 2);
        assert_eq!(cvt_v["writes"][0]["key"], "cvt_isl_learn_two_1");
        assert_eq!(cvt_v["writes"][1]["key"], "cvt_isl_learn_two_2");
        assert_eq!(cvt_v["writes"][0]["when"], "sends 31 01 11 49 · polls every 100 ms for up to 8 s");
        assert_eq!(cvt_v["writes"][0]["no_stop"], "HDS sends no stop");
        assert_eq!(cvt_v["writes"][0]["dialog"]["sends"], "Sends: 31 01 11 49 (read-back DID 0x2340 byte 29, mask 0xFF)");
        assert_eq!(cvt_v["writes"][0]["can_run"], true);

        let meter_v = writes_json(&meter, &all, vin);
        assert_eq!(meter_v["writes"].as_array().unwrap().len(), 2);
        assert_eq!(meter_v["writes"][0]["key"], "meter_maint_6");
        assert_eq!(meter_v["writes"][1]["key"], "meter_maint_7");
        assert_eq!(meter_v["writes"][0]["when"], "sends 31 01 70 27 · then polls 31 03 70 27 for up to 10 s");
        assert_eq!(meter_v["writes"][1]["dialog"]["sends"], "Sends: 31 01 70 28 · monitor 31 03 70 28");
        assert_eq!(meter_v["writes"][0]["no_stop"], "HDS sends no stop");
        assert_eq!(meter_v["writes"][0]["can_run"], true);
    }

    #[test]
    fn compound_eps_results_name_fields_and_the_positive_acknowledgement() {
        let fields = vec![
            crate::api::WriteResultField { name: "ZEL_LEARNING_R".into(), byte: 21, mask: "02".into(), old: Some(false), new: Some(true), old_value: Some(0), new_value: Some(2), ok: true, ..Default::default() },
            crate::api::WriteResultField { name: "ZEL_LEARNING_L".into(), byte: 21, mask: "01".into(), old: Some(false), new: Some(false), old_value: Some(0), new_value: None, ok: false, ..Default::default() },
        ];
        let r = WriteResult { kind: "did_fields".into(), fields, errors: vec!["ZEL_LEARNING_L timed out".into()], ..Default::default() };
        assert_eq!(result_text(&r), "ZEL_LEARNING_R 0x00 -> 0x02 (ok), ZEL_LEARNING_L 0x00 -> ? (not confirmed); ZEL_LEARNING_L timed out");
        let r = WriteResult { kind: "write_ack".into(), ack: Some("6E 48 FA".into()), ..Default::default() };
        assert_eq!(result_text(&r), "write acknowledgement 6E 48 FA");
        let r = WriteResult { kind: "write_ack".into(), errors: vec!["service 0x2E: NRC 0x72 generalProgrammingFailure".into()], ..Default::default() };
        assert_eq!(result_text(&r), "no write acknowledgement; service 0x2E: NRC 0x72 generalProgrammingFailure");
    }

    #[test]
    fn compound_eps_cards_show_hds_prompts_stop_and_acknowledgement() {
        let eps = Ecu { address: 0x30, system: "CANEPS".into(), display: "EPS".into(), ..Default::default() };
        let all = [
            WriteFn { key: "eps_stendlearn".into(), system: "CANEPS".into(), name: "Steering end position learning".into(),
                start: "31 01 48 F7 FF 11 11 11 11 11 11".into(), stop: "31 02 48 F7".into(), kind: "did_fields".into(),
                did: 0x480A, timeout_s: 30.0, poll_ms: 200, stop_on_success: true, snapshot: true,
                fields: vec![
                    crate::api::WriteField { name: "ZEL_LEARNING_R".into(), byte: 21, mask: "02".into(), prompt: "Steer right full lock.".into() },
                    crate::api::WriteField { name: "ZEL_LEARNING_L".into(), byte: 21, mask: "01".into(), prompt: "Steer left full lock.".into() },
                    crate::api::WriteField { name: "ZWL_STATUS".into(), byte: 21, mask: "40".into(), prompt: "Hold centre.".into() },
                ],
                prompts: vec!["Steer right full lock.".into(), "Steer left full lock.".into(), "Hold centre.".into()],
                read_back: "ZEL_LEARNING_R, ZEL_LEARNING_L and ZWL_STATUS all read 1 sequentially in DID 0x480A byte 21".into(),
                ..w("eps_stendlearn", "CANEPS") },
            WriteFn { key: "eps_stangclr".into(), system: "CANEPS".into(), name: "EPS steering angle sensor value clear".into(),
                start: "31 01 48 FB".into(), write: "2E 48 FA 01 00 00".into(), kind: "write_ack".into(), did: 0x480A, snapshot: true,
                read_back: "positive WriteDataByIdentifier acknowledgement 6E 48 FA".into(),
                ..w("eps_stangclr", "CANEPS") },
        ];
        let v = writes_json(&eps, &all, Some("1HGCR2F3XFA000000"));
        let learn = &v["writes"][0];
        assert!(learn["when"].as_str().unwrap().contains("polls ZEL_LEARNING_R, ZEL_LEARNING_L, ZWL_STATUS sequentially for up to 30 s each"), "{learn}");
        assert!(learn["dialog"]["sends"].as_str().unwrap().contains("read-back DID 0x480A fields ZEL_LEARNING_R byte 21 mask 0x02"), "{learn}");
        let notes = learn["dialog"]["notes"].as_array().unwrap();
        assert!(notes.iter().any(|n| n.as_str().unwrap() == "HDS sends the stop 31 02 48 F7 on completion and on failure."), "{notes:?}");
        assert!(notes.iter().any(|n| n.as_str().unwrap() == "Stage 1 instruction from HDS: Steer right full lock."), "{notes:?}");
        let clr = &v["writes"][1];
        assert_eq!(clr["when"], "sends 31 01 48 FB · then 2E 48 FA 01 00 00 · requires the positive acknowledgement");
        assert_eq!(clr["dialog"]["sends"], "Sends: 31 01 48 FB · then 2E 48 FA 01 00 00 (requires the positive 6E acknowledgement)");
        assert!(clr["dialog"]["stop_note"].as_str().unwrap().contains("no readable learned-value field"), "{clr}");
        assert!(clr["dialog"]["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("old DID snapshot is stored")), "{clr}");
    }
}
