//! Offline examples of individual HDS decisions. No adapter, write policy or ECU input.
//! The cases are synthetic. A result describes only the decision under study.
use serde_json::{json, Value};

fn example(name: &str, sample: &str, result: &str) -> Value {
    json!({"name": name, "sample": sample, "result": result})
}

// FICLEAR.sub_2000, ShiftCheck, sub_1ed4 and CheckParam. Require measured
// park and stop conditions even where HDS can display a manual prompt.
fn reset(accepted: bool, park: Option<bool>, rpm: u32, speed: u32) -> &'static str {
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
fn throttle(speeds: &[u32], park: bool) -> &'static str {
    if !speeds.iter().take(4).any(|&rpm| rpm == 0) {
        "Engine stop was never confirmed within the retry limit."
    } else if !park {
        "The shift check stopped the procedure."
    } else {
        "Engine and shift checks passed. The information screen alone cannot verify a saved value."
    }
}

// EAT_SOL_TST.CVT_SCFL.TestMode and sub_194f2. Elapsed seconds are relative to each stage.
fn clutch(stages: &[(u8, u32)], after_restart: Option<bool>) -> &'static str {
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
fn camera(dynamic: bool, prep: &[u8], finish: &[u8]) -> &'static str {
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
fn hood(first: Option<u8>, second: Option<u8>) -> &'static str {
    match if first == Some(0) { second } else { first } {
        None => "Read failed. Hood status is unknown.",
        Some(0) => "Both status values are zero. HDS skips the data upload.",
        Some(_) => {
            "HDS selects the data upload. The scanner keeps direct hood communication disabled."
        }
    }
}

pub fn examples() -> Value {
    let mut prep = [0; 10];
    let mut finish = [0; 10];
    prep[5] = 128;
    finish[5] = 163;
    prep[6] = 1;
    finish[6] = 127;
    json!([
        {"title":"ECM/PCM reset","cases":[
            example("Declined", "Data loss warning declined", reset(false, Some(true), 0, 0)),
            example("Missing signal", "Park or neutral signal unavailable", reset(true, None, 0, 0)),
            example("Engine running", "Park selected, 800 rpm", reset(true, Some(true), 800, 0)),
            example("Stopped", "Warning accepted, Park selected, zero engine and vehicle speed", reset(true, Some(true), 0, 0))]},
        {"title":"Throttle position","cases":[
            example("Late stop", "800 rpm initially and after three ignition checks. The failure screen reads 0 rpm.", throttle(&[800,800,800,800,0], true)),
            example("In gear", "Engine stopped, drive selected", throttle(&[0], false)),
            example("Stopped", "800 rpm initially, then 0 rpm in Park", throttle(&[800,0], true))]},
        {"title":"CVT learning","cases":[
            example("Abort", "PCLNMODE 32 then 132", clutch(&[(32,10),(132,5)], None)),
            example("Late reply", "PCLNMODE 32 after 66 seconds", clutch(&[(32,66)], None)),
            example("Incomplete", "Modes 32 and 130, PBFBSS incomplete after restart", clutch(&[(32,65),(130,200)], Some(false))),
            example("Stored", "Modes 32 and 130, PBFBSS complete after restart", clutch(&[(32,65),(130,200)], Some(true)))]},
        {"title":"Camera aiming","cases":[
            example("Static", "Chequerboard states 128 then 163", camera(false, &prep, &finish)),
            example("Dynamic", "Dynamic states 1 then 127", camera(true, &prep, &finish)),
            example("Short reply", "Only six status bytes available", camera(true, &prep, &finish[..6]))]},
        {"title":"Pop-up hood","cases":[
            example("Read failed", "First status unavailable", hood(None, Some(1))),
            example("Both zero", "Both status readings returned zero", hood(Some(0), Some(0))),
            example("Second active", "First status zero, second status nonzero", hood(Some(0), Some(1)))]}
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
