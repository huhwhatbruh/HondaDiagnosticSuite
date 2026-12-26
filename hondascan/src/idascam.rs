//! Offline model of IDAS_app.umf STATIC_AIM_CHEQUER.TestMode (0x1e38).
//! The runner accepts only the simulator. The ECU's behaviour is unconfirmed on a vehicle.
//! IDAS.AdjustmentMenu (0x9e6) selects this path for ECU-ID5 48 outside Japan.
//! sub_1d45 presents the setup conditions. Unlike dynamic aiming, there is no DTC gate.
//! No explicit session change or routine stop appears in this path. CM.EndComms (0x9209)
//! terminates the channel via COMMS.TerminateComms, separate from CM.StopAllActiveRoutines.
use crate::hexfmt::hex;
use crate::honda::HondaCan;
use crate::ident::{vin_of, VIN_DID};
use crate::uds::parse_dtc_records;
use crate::write::WritePolicy;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

const IDAS: u32 = 0xB0;
const PCM: u32 = 0x10;

// IDAS_app sub_1bce, sub_1a91 and static_aim_chequer.$CODE, in order of first use.
const INCOMPLETE: &[u8] = &[0x31, 1, 0xA8, 0x17, 0x30, 0];
const PREPARE: &[u8] = &[0x31, 1, 0xA8, 0x17, 0, 0x13];
const POLL: &[u8] = &[0x31, 3, 0xA8, 0x17, 0, 0];
const EXECUTE: &[u8] = &[0x31, 1, 0xA8, 0x17, 1, 1];
const ERROR: &[u8] = &[0x31, 3, 0xA8, 0x17, 0x10, 0];
pub(crate) const REQUESTS: &[&[u8]] = &[INCOMPLETE, PREPARE, POLL, EXECUTE, ERROR];

/// The destination check followed by sub_1d45's operator checks (Messages_ENG).
pub fn conditions_text() -> &'static [&'static str] {
    &[
        "Confirm the vehicle destination is outside Japan.",
        "Before continuing any further, you will need the special tool target aiming set.\nRefer to the Service Manual for details and the procedure.",
        "Stop the vehicle",
        "Ensure the parking brake is applied",
        "Ensure the headlights and DRLs are turned off",
        "Ensure the vehicle is not facing a direct source of light",
    ]
}

/// static_aim_chequer.$CODE (0x18d0), tblMnemonics → Messages_ENG.
pub fn error_text(code: u8) -> &'static str {
    match code {
        0 => "Normal",
        1 => "Multi purpose camera unit function failure.",
        2 => {
            "The position of three targets are not correct which is prescribed distance, height, or distance between the targets are not equal."
        }
        3 => "Multi purpose camera unit mounting angle/position not correct.",
        4 => "The center target cannot be detected.",
        5 => "The left target cannot be detected.",
        6 => "The right target cannot be detected.",
        7 => "The quantity of lights to a target is insufficient.",
        8 => "The quantity of lights to a target is excess.",
        9 => "Multi purpose camera unit temperature out of range",
        10 => "Illumination too Inhomogeneous",
        11 => "Visual Contact Disturbed",
        12 => "System Not In Rest State",
        13 => "Camera Intrinsic Data Error",
        _ => "Other Error",
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PollState(pub u8);

impl PollState {
    pub fn busy(&self) -> bool {
        self.0 & 0x60 == 0x40
    }
}

/// Decode the complete UDS reply. Executing test.dll FUN_1001393d and FUN_1000a882
/// through vsyscall.dll 0x100015f0 (Unicorn) leaves the RID first for 0x131/132/134.
/// CM.RoutineControl2WithStatus (CM.pseudo.txt 547–567) copies that buffer from byte 0.
/// IDAS_app.pseudo.txt 446–464 and 502–520 use l8_7 relative to &l_2 and l8_8
/// relative to &l_3 respectively. Both read buffer[5], hence wire[7]. The separate
/// error query (366–375) uses l8_4 relative to &l_0, hence wire[6].
pub fn parse_poll_reply(rsp: &[u8]) -> Result<PollState, String> {
    match rsp {
        [0x71, 3, 0xA8, 0x17, _, _, _, state, ..] => Ok(PollState(*state)),
        _ => Err(format!("invalid IDAS aiming state reply {}", hex(rsp))),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdasPrompt {
    /// COMMON_IDAS.IgnOffOn (0x4db3) calls CM.IgnMonNoExit twice, checking OFF then ON
    /// via CM.IgnCheck. The offline callback supplies completion of both observations.
    IgnitionOffOn,
}

#[derive(Clone, Copy)]
pub struct Timing {
    pub interval: Duration,
    pub stage_timeout: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            interval: Duration::from_micros(0x7a120), // DP.Wait, 500 ms
            stage_timeout: Duration::from_secs(300),  // scanner safety bound, HDS has no outer timeout
        }
    }
}

#[derive(Default)]
pub struct IdasCamRun {
    pub timing: Timing,
}

fn check_capture(hc: &HondaCan) -> Result<(), String> {
    let attached = hc.adapter.bus().and_then(|b| b.log());
    if hc.capture.as_ref().is_some_and(|log| log.is_attached() && !log.capped() && attached.is_some_and(|active| Arc::ptr_eq(log, &active))) {
        Ok(())
    } else {
        Err("IDAS aiming requires an active frame log on the simulator bus".into())
    }
}

fn check_cancel(cancel: &dyn Fn() -> bool) -> Result<(), String> {
    if cancel() {
        Err("IDAS camera aiming cancelled".into())
    } else {
        Ok(())
    }
}

fn wait(delay: Duration, cancel: &dyn Fn() -> bool) -> Result<(), String> {
    let start = Instant::now();
    while let Some(left) = delay.checked_sub(start.elapsed()) {
        check_cancel(cancel)?;
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
    check_cancel(cancel)
}

/// Arm only for a single transaction. The policy is disarmed before any callback, wait or error return.
fn request(hc: &mut HondaCan, req: &[u8]) -> Result<Vec<u8>, String> {
    check_capture(hc)?;
    let client = hc.client(IDAS);
    client.routine = Some(WritePolicy::idas_camera());
    let result = client.routine_control(req);
    client.routine = None;
    check_capture(hc)?;
    // UdsClient verifies the positive SID, control and RID. HDS ignores optional
    // status data on starts. Fail closed on a rejected or unanswered start.
    result.map_err(|e| format!("IDAS {}: {e}", hex(req)))
}

impl IdasCamRun {
    /// Run a single pass. A terminal ECU failure is reported with ok=false. Refusal,
    /// cancellation and transport errors return Err. Acknowledgement covers conditions_text().
    pub fn run(
        &self,
        hc: &mut HondaCan,
        vin: &str,
        confirm: bool,
        conditions_acknowledged: bool,
        cancel: &dyn Fn() -> bool,
        prompt: &mut dyn FnMut(IdasPrompt) -> bool,
    ) -> Result<Value, String> {
        if hc.adapter.sim().is_none() || hc.functional || hc.client(IDAS).functional {
            return Err("IDAS camera aiming requires a physically addressed simulator".into());
        }
        if !confirm || !conditions_acknowledged {
            return Err("confirm the write and acknowledge the IDAS camera setup conditions".into());
        }
        check_cancel(cancel)?;
        check_capture(hc)?;
        let vin = vin.trim().to_ascii_uppercase();
        if vin.is_empty() {
            return Err("IDAS aiming requires a VIN".into());
        }
        let reported = hc.client(PCM).read_did(VIN_DID).map_err(|e| e.to_string())?;
        if vin_of(&reported).as_ref() != Some(&vin) {
            return Err("VIN mismatch or invalid PCM VIN".into());
        }
        let old = hc.client(IDAS).read_did(0xA800).map_err(|e| e.to_string())?;
        if old.get(4) != Some(&0x30) {
            return Err("chequerboard aiming requires IDAS ECU-ID5 0x30".into());
        }
        let dtcs = hc.client(IDAS).request(&[0x19, 2, 0xFF], Some(1.0), None).map_err(|e| e.to_string())?;
        if dtcs.len() < 3 || !(dtcs.len() - 3).is_multiple_of(4) {
            return Err("malformed IDAS trouble code record".into());
        }
        let codes: Vec<_> = parse_dtc_records(&dtcs[3..]).iter().map(|d| format!("{}-{:02X}", d.code, d.failure_type)).collect();
        hc.note(&format!("IDAS chequerboard before: A800 {}, DTCs {} {codes:?}", hex(&old), hex(&dtcs)));
        check_cancel(cancel)?;
        request(hc, INCOMPLETE)?;
        wait(self.timing.interval, cancel)?;
        let mut steps = vec![];
        let prep = self.stage(hc, PREPARE, "preparation", &mut steps, cancel)?;
        let (stage, expected, reply) = if prep == Ok(PollState(0x80)) {
            ("execution", 0xA3, self.stage(hc, EXECUTE, "execution", &mut steps, cancel)?)
        } else {
            ("preparation", 0x80, prep)
        };

        // HDS treats a failed monitor as a failure, asks for the error and prompts
        // for ignition even if the error query itself fails. Never retry a start.
        let ok = reply == Ok(PollState(expected));
        let error = if ok {
            Ok(None)
        } else {
            request(hc, ERROR).and_then(|r| r.get(6).copied().map(Some).ok_or_else(|| format!("invalid IDAS error reply {}", hex(&r))))
        };
        check_cancel(cancel)?;
        if !prompt(IdasPrompt::IgnitionOffOn) {
            return Err("IDAS ignition cycle not acknowledged".into());
        }
        check_cancel(cancel)?;
        reply?;
        let error = error?;
        check_capture(hc)?;
        Ok(json!({
            "ok": ok, "stage": stage, "steps": steps, "old": hex(&old),
            "pre_dtcs": codes, "pre_dtcs_raw": hex(&dtcs), "simulated": true,
            "error_code": error, "error_text": error.map(error_text),
            "ignition_cycle_requested": true
        }))
    }

    // Only monitor failures take the HDS error-query path. Cancellation, timeout and
    // rejected starts must terminate immediately, without transmitting another request.
    fn stage(
        &self,
        hc: &mut HondaCan,
        start: &[u8],
        stage: &str,
        steps: &mut Vec<Value>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Result<PollState, String>, String> {
        check_cancel(cancel)?;
        request(hc, start)?;
        let started = Instant::now();
        let timeout = self.timing.stage_timeout;
        loop {
            wait(self.timing.interval.min(timeout.saturating_sub(started.elapsed())), cancel)?;
            if started.elapsed() >= timeout {
                return Err(format!("IDAS {stage} timed out"));
            }
            let reply = request(hc, POLL).and_then(|r| parse_poll_reply(&r));
            check_cancel(cancel)?;
            if started.elapsed() >= timeout {
                return Err(format!("IDAS {stage} timed out"));
            }
            if let Ok(state) = &reply {
                steps.push(json!({"stage": stage, "state": state.0}));
                if state.busy() {
                    continue;
                }
            }
            return Ok(reply);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::can::{CanBus, VirtualBus};
    use crate::transport::isotp::IsoTpLink;
    use crate::uds::{UdsClient, UdsError};

    #[test]
    fn camera_policy_rejects_near_misses_before_transmission() {
        let bus = VirtualBus::new();
        let spy = bus.endpoint(None);
        spy.listen(1);
        let mut client = UdsClient::new(Box::new(IsoTpLink::new(Arc::new(bus.endpoint(None)), 1, 2)));
        let policy = WritePolicy::idas_camera();
        for req in REQUESTS {
            policy.check(req).unwrap();
        }
        client.routine = Some(policy);
        for req in [
            &[0x31u8, 1, 0xA8, 0x17, 0x10, 0][..],
            &[0x31, 3, 0xA8, 0x17, 0, 1],
            &[0x31, 2, 0xA8, 0x17],
            &[0x31, 3, 0xA8, 0x17],
            &[0x31, 1, 0xA8, 0x18, 1, 1],
            &[0x31, 0x81, 0xA8, 0x17, 1, 1],
            &[0x31, 1, 0xA8, 0x17, 1, 1, 0],
            &[0x31, 1, 0x11, 0x48],
        ] {
            assert!(matches!(client.routine_control(req), Err(UdsError::NotAllowed(_))), "{req:?}");
        }
        assert!(spy.recv_raw(0.0).is_none());
    }
}
