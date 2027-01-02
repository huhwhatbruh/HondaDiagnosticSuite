//! Offline examples of individual HDS decisions. No adapter, write policy or ECU input.
//! The cases are synthetic. A result describes only the decision under study.
use serde_json::{json, Value};

fn example(name: &str, sample: &str, result: &str) -> Value {
    json!({"name": name, "sample": sample, "result": result})
}

// FICLEAR.sub_2000, ShiftCheck, sub_1ed4 and CheckParam. Require measured
// park and stop conditions even where HDS can display a manual prompt.
pub(super) fn reset(accepted: bool, park: Option<bool>, rpm: u32, speed: u32) -> &'static str {
    if !accepted {
        "Stopped at the data loss warning."
    } else if park != Some(true) {
        "Park or neutral is unconfirmed."
    } else if rpm != 0 || speed != 0 {
        "The engine and vehicle must both be stopped."
    } else {
        "Sample checks passed. Reset would also clear diagnostic data. Reset remains disabled."
    }
}

// PGM_FI_UTILS.EngNotRun, ShiftCheck and PGMFI_INSP.sub_5560e.
// The failure screen can read speed again after the three ignition checks.
pub(super) fn throttle(speeds: &[u32], park: bool) -> &'static str {
    if !speeds.iter().take(4).any(|&rpm| rpm == 0) {
        "Engine stop was never confirmed within the retry limit."
    } else if !park {
        "The shift check stopped the procedure."
    } else {
        "Engine and shift checks passed. The information screen alone cannot verify a saved value."
    }
}

// EAT_SOL_TST.CVT_SCFL.TestMode and sub_194f2. Elapsed seconds are relative to each stage.
pub(super) fn clutch(stages: &[(u8, u32)], after_restart: Option<bool>) -> &'static str {
    let mut phase = 0;
    for &(mode, elapsed) in stages {
        let Some(&(target, limit)) = [(32, 65), (130, 200)].get(phase) else {
            return "Unexpected sample after the second stage.";
        };
        if elapsed > limit {
            return "The stage timed out. A late result cannot complete it.";
        }
        if mode == 132 {
            return "Learning stopped. HDS reads the feedback error code again.";
        }
        if mode == target {
            phase += 1;
        }
    }
    match (phase, after_restart) {
        (2, Some(true)) => "The simulated CVT reported learning complete after restart.",
        (2, Some(false)) => "Both stages finished, but the stored flag remained incomplete.",
        (2, None) => "The stored flag still needs a reading after restart.",
        _ => "The learning sequence is incomplete.",
    }
}

// IDAS_app.sub_1bce / sub_1a91 and sub_2481 / dynamic_aim.$CODE.
// These are HDS result buffers, not raw vehicle replies.
pub(super) fn camera(dynamic: bool, prep: &[u8], finish: &[u8]) -> &'static str {
    let (offset, ready, complete) = if dynamic { (6, 1, 3) } else { (5, 128, 163) };
    if prep.len() != 10 || finish.len() != 10 {
        return "Incomplete aiming status buffer.";
    }
    if prep[offset] != ready {
        return "Preparation did not reach the required state.";
    }
    if finish[offset] != complete {
        return "The final state does not confirm completion.";
    }
    "The sample reached the expected state. Physical alignment remains unverified."
}

// Pop_Up_Hood.PUH_MAIN.Sect_670_01. A failed read ends the check.
pub(super) fn hood(first: Option<u8>, second: Option<u8>) -> &'static str {
    match if first == Some(0) { second } else { first } {
        None => "Read failed. Hood status is unknown.",
        Some(0) => "Both status values are zero. HDS skips the data upload.",
        Some(_) => {
            "HDS selects the data upload. The scanner keeps direct hood communication disabled."
        }
    }
}

fn checked(name: &str, line: &str) -> Value {
    match super::service_check::inspect(line) {
        Ok(result) => example(name, line, &result),
        Err(message) => example(name, line, message),
    }
}

fn editable(name: &str, line: &str) -> Value {
    let mut case = checked(name, line);
    case["input"] = json!(line);
    case
}

pub fn examples() -> Value {
    let mut prep = [0; 10];
    let mut finish = [0; 10];
    prep[5] = 128;
    finish[5] = 163;
    prep[6] = 1;
    finish[6] = 127;
    // Synthetic inputs use HDS can_packets sizes. Never reuse vehicle payloads.
    let mut samples: Vec<Value> = [
        ("IDAS", "A8 30", 3), ("CANFI", "26 10", 54), ("CANFI", "26 60", 54), ("CANFI", "26 61", 54),
        ("CANCVT", "23 01", 36), ("CANCVT", "23 21", 36), ("CANCVT", "23 40", 36), ("CANSRS", "80 00", 64),
        ("IDAS", "A8 0A", 10), ("IDAS", "A8 00", 8), ("IDAS", "A8 52", 11),
        ("CANFI", "26 12", 54), ("CANSRS", "80 08", 32), ("CANSRS", "80 04", 56),
    ].into_iter().map(|(system, did, size)| {
        let input = format!("packet {system} 62 {did}{}", " 00".repeat(size));
        json!({"name":format!("{system} {}",did.replace(' ', "")), "input":input,
            "sample":"Synthetic zero bytes. Replace them with a complete reassembled reply.",
            "result":super::service_signals::context(system)})
    }).collect();
    samples.push(json!({"name":"IDAS frames","input":"packet IDAS 18DAF1B0#100B62A800000000 18DAF1B0#210030000000",
        "sample":"Synthetic A800 response in two ISO-TP frames.", "result":"ECU-ID5 is the fifth data byte. This example contains 48."}));
    samples.push(json!({"name":"Camera temperature","input":"packet IDAS 18DAF1B0#037F2278 18DAF1B0#0662A830000014 / 18DAF1B0#0662A8300000FB",
        "sample":"Synthetic pending reply followed by A830 and a second reading.", "result":"CAM_TEMP uses signed degrees Celsius. The sample changes from 20 to −5."}));
    let cvt = |error| {
        let mut data = [0; 39];
        data[..3].copy_from_slice(&[0x62, 0x23, 0x40]);
        data[26..30].copy_from_slice(&[0x40, 132, 33, error]);
        crate::hexfmt::hex_spaced_upper(&data)
    };
    samples.push(json!({"name":"CVT follow-up","input":format!("packet CANCVT {} / {}", cvt(0), cvt(48)),
        "sample":"Synthetic paired 2340 readings with mode 132.", "result":"The feedback flag was already set. The second reading shows the follow-up error."}));
    let shaft = crate::pat::PatReply { ppid: 0x12, payload: vec![0; 20] }.frame().expect("fixed INFO71 sample");
    json!([
        {"title":"ECM/PCM reset","format":"reset · simulated warning accepted or declined, shift position, rpm, km/h","input":"reset declined P 0 0","cases":[
            example("Declined", "Data loss warning declined", reset(false, Some(true), 0, 0)),
            example("Missing signal", "Park or neutral signal unavailable", reset(true, None, 0, 0)),
            example("Engine running", "Park selected, 800 rpm", reset(true, Some(true), 800, 0)),
            example("Stopped", "Warning accepted, Park selected, zero engine and vehicle speed", reset(true, Some(true), 0, 0))]},
        {"title":"Throttle position","format":"throttle · shift position and up to four rpm readings, ending at the first zero","input":"throttle P 800 0","cases":[
            example("Late stop", "800 rpm initially and after three ignition checks. The failure screen reads 0 rpm.", throttle(&[800,800,800,800,0], true)),
            example("In gear", "Engine stopped, drive selected", throttle(&[0], false)),
            example("Stopped", "800 rpm initially, then 0 rpm in Park", throttle(&[800,0], true))]},
        {"title":"CVT learning","format":"cvt · TW in °C, mode and elapsed seconds for each stage, then PBFBSS after restart (0, 1 or ?). For an abort use cvt abort 132 and a fresh decimal error code or ?.","input":"cvt 90 32 65 130 200 ?","cases":[
            editable("Abort reason", "cvt abort 132 10"),
            example("Abort", "PCLNMODE 32 then 132", clutch(&[(32,10),(132,5)], None)),
            example("Late reply", "PCLNMODE 32 after 66 seconds", clutch(&[(32,66)], None)),
            example("Incomplete", "Modes 32 and 130, PBFBSS incomplete after restart", clutch(&[(32,65),(130,200)], Some(false))),
            example("Stored", "Modes 32 and 130, PBFBSS complete after restart", clutch(&[(32,65),(130,200)], Some(true)))]},
        {"title":"Camera aiming","format":"camera · static or dynamic, then up to 20 HDS internal DTC words in hex. For camera states, enter two ten-byte HDS status buffers separated by /. Exclude raw UDS bytes.","input":"camera dynamic 540060AA","cases":[
            editable("Static buffers", "camera states static 00 00 00 00 00 80 7F 00 00 00 / 00 00 00 00 00 A3 7F 00 00 00"),
            editable("Dynamic buffers", "camera states dynamic 00 00 00 00 00 7F 01 00 00 00 / 00 00 00 00 00 7F 03 00 00 00"),
            example("Static", "Chequerboard states 128 then 163", camera(false, &prep, &finish)),
            example("Dynamic", "Dynamic states 1 then 127", camera(true, &prep, &finish)),
            example("Short reply", "Only six status bytes available", camera(true, &prep, &finish[..6]))]},
        {"title":"Pop-up hood","format":"hood · up to 16 decimal preparation values. Use ? for a failed read. For hood status, supply a second value only after a valid zero.","input":"hood ? 3 0","cases":[
            editable("Upload decision", "hood status 0 1"),
            example("Read failed", "First status unavailable", hood(None, Some(1))),
            example("Both zero", "Both status readings returned zero", hood(Some(0), Some(0))),
            example("Second active", "First status zero, second status nonzero", hood(Some(0), Some(1)))]},
        {"title":"Element A/T","format":"pat · complete INFO71 reply, including length and checksum. Separate hex bytes with spaces. Paste a cycle with | between frames or compare B6 / E1. Use > between up to eight 12, 21, B5 or B6 frames of the same group.","input":"pat 05 05 71 10 75","cases":[
            editable("Shaft speeds", &format!("pat {}", crate::hexfmt::hex_spaced_upper(&shaft))),
            editable("ATF sample", "pat 05 0F 71 21 14 13 14 14 14 14 00 00 A0 38 0B"),
            checked("Empty", "pat 05 05 71 10 75"),
            checked("Bad sum", "pat 05 05 71 10 74"),
            checked("Truncated", "pat 05 25 71 B5 00")]},
        {"title":"Wake replies","format":"wake · up to 49 hex responder addresses, empty for no replies or failed for an unsuccessful collection","input":"wake 0E 30 53 60 D9","cases":[
            checked("Fit pattern", "wake 0E 30 53 60 D9"),
            checked("Empty", "wake empty"),
            checked("Failed", "wake failed")]},
        {"title":"CAN replies","format":"reply · expected response ID, requested DID and reassembled UDS bytes or silent. Use 18DAF1 with 30/4800, 26/6000, 28/4000 or B0/A860 or A861. Use / after each pending reply.","input":"reply 18DAF1B0 A860 7F 22 22","cases":[
            checked("Pending", "reply 18DAF128 4000 7F 22 78 / 7F 22 31"),
            checked("ABS", "reply 18DAF128 4000 silent"),
            checked("TPMS", "reply 18DAF126 6000 silent"),
            checked("IDAS", "reply 18DAF1B0 A860 7F 22 22")]},
        {"title":"Service packets","format":"packet · system and complete 62 reply in hex or ordered ID#DATA response frames. Use / between two replies for the same group to compare readings.",
         "input":"packet IDAS 62 A8 30 00 00 00 / 62 A8 30 00 01 00","cases":samples}
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_late_samples_cannot_confirm_completion() {
        assert!(reset(true, Some(true), 0, 1).contains("stopped"));
        assert!(throttle(&[], true).contains("never"));
        assert!(clutch(&[(32, 65), (130, 201)], Some(true)).contains("timed out"));
        assert!(clutch(&[(130, 1)], Some(true)).contains("incomplete"));
        assert!(clutch(&[(32, 65), (130, 200)], None).contains("restart"));
        assert!(hood(Some(0), None).contains("unknown"));
        assert_eq!(hood(Some(1), None), hood(Some(0), Some(1)));
        let mut ready = [0; 10];
        ready[6] = 1;
        let mut done = [0; 10];
        done[6] = 3;
        assert!(camera(true, &ready, &done).contains("expected state"));
        assert!(camera(false, &ready, &done).contains("Preparation"));
    }
}
