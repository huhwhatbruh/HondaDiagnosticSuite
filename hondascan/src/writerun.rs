//! Running one write function (write.rs): VIN match, HDS's conditions, the old value, the session, the routine, the
//! proof and the guaranteed return to the default session.
//!
//! STATUS: tested against the strict fake ECUs only; never run on a real car. Procedures driven by write.rs's
//! descriptors:
//! - E-VTC (`EVTCLEARN.LearnSub`): check the codes, check the engine/park conditions, read the old value, enter session 3,
//!   start routine 0x0218, wait 10 s, read EVTCZPEND, and leave the session. HDS's normal path does not send the stop
//!   after a success; this runner matches that and sends `31 02 02 18 02` only when it aborts or the read-back does not
//!   confirm the learn.
//! - CVT_ISL (`sub_af69`/`sub_abf4`): check the CVT DTCs and conditions (`ATPP == 1`, `NEW == 0`), read
//!   SLPLMOD/SLPLERR, enter session 3, start routine 0x1148 (stage one) or 0x1149 (stage two part 1/2), then poll
//!   SLPLMOD every 100 ms for up to 8 s. HDS sends no stop for this procedure, so none is sent here. The
//!   ignition-cycle step between stages is prompted, not automated (write.rs).
//! - Meter US smart maintenance resets, items A and 1-7 (`sub_65f9`): no DTC or session checks. Item A has no
//!   condition (HDS always offers it); items 1-7 require their enable bit (`OUT_USS_ITnEN = 1`, read like HDS's
//!   USM_Item menu build). Read the item's old value in DID 0x7068, start its routine (0x7021 for item A,
//!   0x7022-0x7028 for items 1-7), then issue `31 03 70 2x` until the routine status is 0x7F no more; 0 is
//!   complete. There is no stop. The VIN comes from the PCM's F190 because the meter refuses F190 (the car answered
//!   `7F 22 31`). hondascan's 10 s timeout is a safety bound: HDS's loop has none.
//! - Brake pad enter/leave (`CANABS_BRAKEPAD`): battery/PPID gate, session 3, `31 01 40 CF|D0`, poll `31 03` status.
//! - Separate EPB unit brake pad exchange mode (`EPBBPM_596_12`): four-wheel speed 0, `EPB,BATV` > 10 V and the branch
//!   state `EPB,SPBL` (0x55 enter, 0x96 leave), session 3, `31 01 41 52|53`, poll `31 03` status every 500 ms; the
//!   enter branch also requires reply wire byte 7 = 0x0E (HDS's stripped buffer byte 5 = 14). No stop, no `10 01`.
//! - CANEPS: STENDLEARN (`STENDLEARN.Main`): DTC check, engine running (CANEPS ZNE >= 500 rpm), full DID 0x480A
//!   snapshot, session 3, 50 ms wait, start `31 01 48 F7` with seven options, sequential polls of ZEL_LEARNING_R,
//!   ZEL_LEARNING_L and ZWL_STATUS (each 200 ms pacing, 30 s window, with HDS's steering instructions), then the stop
//!   `31 02 48 F7` on both success and failure. EPSSTANGCLR (`EPSSTANGCLR.Main`): engine off and EPS DTC check, full
//!   DID 0x480A snapshot, prep `31 01 48 FB` (positive or NRC 0x22 accepted as HDS does), then the exact write
//!   `2E 48 FA 01 00 00` requiring the positive `6E 48 FA` acknowledgement; no session change and no stop.
//! - E-DPS: G-sensor neural learning (`G_SENSOR_LRN.TestMode`) and air purge (`AIR_BLEED.TestMode`): DTC check and
//!   four-wheel speed 0 (plus engine running above 500 rpm for air purge), session 3, `31 01 6F 08` (or
//!   `31 01 61 73 02` with HDS's option byte 2), poll `31 03 6F 08|61 73` every 100 ms: 0 is success, 0x80 is HDS's
//!   failure status and other non-zero bytes keep polling as HDS does. No stop; the ignition-cycle prompt is not
//!   automated. Old value: DID 0x6110 byte 9 (`AHSE2SPT` flags).
//! - CANABS/VSA all-sensor calibration (`CANABS_ALLSENSOR.TestMode`): all four wheel speeds 0 (`abs_wheels_stopped`),
//!   full DID 0x4005 snapshot, session 3, prep clear `31 01 40 C0 00` then monitor `31 03 40 C0` (an accepted clear
//!   start NRC 0x31 skips that monitor), then calibration `31 01 40 C1 00` and monitor `31 03 40 C1` every 100 ms.
//!   Status 0x7F is pending, 0 success, any other value failure; calibration failure with wire byte 5 nonzero sends
//!   one detail `31 03 40 C1` and decodes the HDS error bits. No stop; session 01 is restored as cleanup, and the
//!   ignition off/on prompt is not automated.
use crate::actuator::{condition, Condition};
use crate::actuatorrun::{ConditionFailed, Reader, RunError};
use crate::hexfmt::{hex, hex_spaced_upper};
use crate::honda::HondaCan;
use crate::ident::{vin_of, VIN_DID};
use crate::uds::UdsError;
use crate::write::{ErrorBits, PrepStage, Proof, Write, WritePolicy, ROUTINE_CONTROL};
use serde_json::{json, Value};
use std::fmt;
use std::time::{Duration, Instant};

/// Seconds between checks of the caller's cancel flag while waiting.
const CANCEL_STEP: f64 = 0.1;

/// One sequential DID proof field's observed state (EPS STENDLEARN).
#[derive(Debug, Clone)]
pub struct FieldState {
    pub name: &'static str,
    pub offset: usize,
    pub mask: u8,
    pub prompt: &'static str,
    pub old_value: Option<u8>,
    pub old_ok: bool,
    pub new_value: Option<u8>,
    pub ok: bool,
}

pub struct WriteRun {
    pub address: u32,
    /// Where F190 is read. None: the same ECU as `address`. A meter/EPS target needs the PCM's VIN instead.
    pub vin_address: Option<u32>,
    pub write: Write,
    pub reader: Reader,
    /// HDS's fixed wait before a single read-back; tests shrink it with `set_timing` so they need not sleep.
    wait_s: f64,
    /// Pacing between read-back reads (0: a single read after `wait_s`); hondascan's chosen floor, not an HDS
    /// interval. HDS's own loops have no wait.
    poll_ms: u64,
    /// HDS's poll window, or hondascan's safety bound where HDS has none.
    timeout_s: f64,
    /// HDS's wait after entering the session and before the start (STENDLEARN: 50 ms).
    pre_wait_s: f64,
    /// Seconds between TesterPresent requests during a fixed wait; well inside the 5 s S3 timer.
    keepalive_s: f64,
    pub old: Option<Vec<u8>>,
    pub new: Option<Vec<u8>>,
    pub fields: Vec<FieldState>,
    pub ack: Option<Vec<u8>>,
    pub accepted_nrc: Option<u8>,
    pub errors: Vec<String>,
    handback_pending: bool,
}

impl WriteRun {
    pub fn new(address: u32, write: Write, reader: Reader) -> WriteRun {
        WriteRun {
            address,
            vin_address: None,
            write,
            reader,
            wait_s: write.wait_s,
            poll_ms: write.poll_ms,
            timeout_s: write.timeout_s,
            pre_wait_s: write.pre_wait_s,
            keepalive_s: 2.0,
            old: None,
            new: None,
            fields: vec![],
            ack: None,
            accepted_nrc: None,
            errors: vec![],
            handback_pending: false,
        }
    }

    /// Tests only: shrink HDS's waits so a test need not sleep.
    pub fn set_timing(&mut self, wait_s: f64, poll_ms: u64, timeout_s: f64) {
        (self.wait_s, self.poll_ms, self.timeout_s) = (wait_s, poll_ms, timeout_s);
        if let Some(p) = self.write.prep.as_mut() {
            (p.poll_ms, p.timeout_s) = (poll_ms, timeout_s);
        }
    }

    /// Tests only: shrink or restore the pre-start session wait.
    pub fn set_pre_wait(&mut self, secs: f64) {
        self.pre_wait_s = secs;
    }

    /// Tests only: a keepalive interval short enough for a fake whose S3 timer is shortened too.
    pub fn set_keepalive(&mut self, secs: f64) {
        self.keepalive_s = secs;
    }

    /// The database symbols the conditions read.
    pub fn symbols(write: &Write) -> std::collections::BTreeSet<String> {
        write.symbols()
    }

    pub fn failed(&self, hc: &mut HondaCan) -> Vec<String> {
        let readings = self.reader.read(hc.client(self.address));
        self.write.conditions.iter().filter_map(|n| condition(n)).filter(|c: &&Condition| !c.check.holds(&readings)).map(|c| c.text.to_string()).collect()
    }

    /// Run the write once. `vin` is the person's assertion of the car's VIN; the ECU's F190 answer must match it.
    /// `cancel` is polled during HDS's wait and poll loop (Ctrl-C at the command line; always false in tests).
    pub fn run(&mut self, hc: &mut HondaCan, vin: &str, confirm: bool, cancel: &dyn Fn() -> bool) -> Result<Value, RunError> {
        let mut no_prompt = |_: &str| {};
        self.run_with_prompt(hc, vin, confirm, cancel, &mut no_prompt)
    }

    /// Like `run`, with a callback for HDS's per-stage operator instructions (EPS STENDLEARN) called before that stage
    /// starts polling.
    pub fn run_with_prompt<F: FnMut(&str)>(&mut self, hc: &mut HondaCan, vin: &str, confirm: bool, cancel: &dyn Fn() -> bool, prompt: &mut F) -> Result<Value, RunError> {
        if self.handback_pending {
            return Err(RunError::Runtime("session hand-back unconfirmed, recover before another write".into()));
        }
        self.old = None;
        self.new = None;
        self.fields.clear();
        self.ack = None;
        self.accepted_nrc = None;
        self.errors.clear();
        if !confirm {
            return Err(RunError::Value("a write needs confirm: true".into()));
        }
        if !hc.capture.as_ref().is_some_and(|c| c.is_attached() && !c.capped()) {
            return Err(RunError::Value("a write needs a frame log (--log FILE): every frame must be recorded, and this capture is not attached to a file or already hit its cap".into()));
        }
        let vin = vin.trim().to_ascii_uppercase();
        if vin.is_empty() {
            return Err(RunError::Value("a write needs the car's VIN: pass --vin VIN (scan prints it)".into()));
        }
        let vin_address = self.vin_address.unwrap_or(self.address);
        for address in [vin_address, self.address] {
            if !hc.client(address).link.is_virtual_bus() {
                return Err(RunError::Value("writing functions require a virtual simulator bus".into()));
            }
        }
        let reported = hc.client(vin_address).read_did(VIN_DID)?;
        let reported = vin_of(&reported).ok_or_else(|| RunError::Value("the ECU did not return a VIN; refusing a write without the VIN match".into()))?;
        if reported != vin {
            return Err(RunError::Value(format!("VIN mismatch: the car reports {reported}, the command says {vin}")));
        }

        // HDS's evtclearn_8_13.$CODE: CM.ChkDtc() then PGM_FI_UTILS.ShiftCheck(); CVT_ISL sub_abf4:
        // CM.DisplayAllDtcs() == 0. The meter's sub_65f9 checks neither. hondascan reads every status group
        // (19 02 FF) and counts every record that is a fault: confirmed, pending, and failed since the last clear
        // (kind() "stored"), so at least as strict as HDS's two lists. A record with only the test-not-completed bits
        // (kind() "incomplete") is a self-test that has not run yet; Honda PCMs send dozens of them after every key
        // cycle (2014 Odyssey, 2018 Jazz), so counting them refused writes on cars with no trouble code.
        if self.write.check_dtcs {
            let (_, mut dtcs) = hc.client(self.address).read_dtcs(0xFF)?;
            dtcs.retain(|d| d.kind() != "incomplete");
            if !dtcs.is_empty() {
                let codes: Vec<String> = dtcs.iter().map(|d| d.code.clone()).collect();
                return Err(RunError::Condition(ConditionFailed(vec![format!("no DTCs stored (HDS CM.ChkDtc/DisplayAllDtcs): found {}", codes.join(", "))])));
            }
        }
        let failed = self.failed(hc);
        if !failed.is_empty() {
            return Err(RunError::Condition(ConditionFailed(failed)));
        }

        // The old value/snapshot first: HDS's own first check (count 0 for CVT_ISL) and the read-back both need it stored.
        let old = hc.client(self.address).read_did(self.write.old.did).map_err(|e| {
            RunError::Value(format!(
                "could not read DID {:04X} ({}) before the write: {e}. HDS reads it (or checks the vehicle's PPID for it) before it offers this function",
                self.write.old.did, self.write.old.label
            ))
        })?;
        self.old = Some(old.clone());
        if self.write.old.snapshot {
            if old.is_empty() {
                return Err(RunError::Value(format!("DID {:04X} ({}) returned no data before the write", self.write.old.did, self.write.old.label)));
            }
            if let Proof::Fields(fp) = self.write.proof {
                // Every sequential flag must start clear: a flag already reading 1 could not prove this learn set it.
                for f in fp.fields {
                    match f.reads(&old) {
                        None => return Err(RunError::Value(format!(
                            "DID {:04X} is {} bytes and does not contain field {} for {}",
                            self.write.old.did, old.len(), f.name, self.write.read_back
                        ))),
                        Some(true) if self.write.old_allowed.is_empty() => return Err(RunError::Value(format!(
                            "{} already reads 1 before the learn; the read-back could not prove it ran", f.name
                        ))),
                        _ => {}
                    }
                }
            }
        } else {
            let Some(old_value) = self.write.old_value(&old) else {
                return Err(RunError::Value(format!(
                    "DID {:04X} is {} bytes and has no {} byte(s) at {} for {}",
                    self.write.old.did, old.len(), self.write.old.len, self.write.old.offset, self.write.old.label
                )));
            };
            if matches!(self.write.proof, Proof::Did(_)) {
                if self.write.old_allowed.is_empty() {
                    if self.write.reads(&old) == Some(true) {
                        return Err(RunError::Value(format!("{} already reads 1 before the learn; the read-back could not prove it ran", self.write.read_back)));
                    }
                } else if !u8::try_from(old_value).is_ok_and(|v| self.write.old_allowed.contains(&v)) {
                    let allowed: Vec<String> = self.write.old_allowed.iter().map(u8::to_string).collect();
                    return Err(RunError::Value(format!(
                        "{} would not take HDS's first count here: HDS accepts {} and the car reads {old_value}",
                        self.write.read_back,
                        allowed.join("/")
                    )));
                }
            }
        }

        if let Some(p) = self.write.prep {
            hc.note(&format!("write {} ({}): prep start {}", self.write.key, self.write.name, hex(p.start)));
        }
        hc.note(&format!("write {} ({}): start {}", self.write.key, self.write.name, hex(self.write.start)));
        hc.client(self.address).routine = Some(WritePolicy::single(self.write));
        let r = self.exchange(hc, cancel, prompt);
        hc.client(self.address).routine = None;
        r
    }

    // Recheck after blocking reads and waits. Cleanup frames must still be allowed.
    fn check_stage(hc: &HondaCan, cancel: &dyn Fn() -> bool) -> Result<(), RunError> {
        if cancel() {
            return Err(RunError::Cancelled("cancelled before the next write stage".into()));
        }
        if !hc.capture.as_ref().is_some_and(|c| c.is_attached() && !c.capped()) {
            return Err(RunError::Runtime("frame logging stopped before the next write stage".into()));
        }
        Ok(())
    }

    fn exchange<F: FnMut(&str)>(&mut self, hc: &mut HondaCan, cancel: &dyn Fn() -> bool, prompt: &mut F) -> Result<Value, RunError> {
        let addr = self.address;
        Self::check_stage(hc, cancel)?;
        let mut left_session = false;
        if let Some(session) = self.write.session {
            // Set before the request: the ECU may have entered the session even when its reply never arrived.
            left_session = session == 3;
            if let Err(e) = hc.client(addr).session(session) {
                self.stop(hc);
                self.leave(hc, left_session);
                return Err(self.ambiguous(hc, e));
            }
        }
        if self.pre_wait_s > 0.0 {
            match self.hold_for(hc, left_session, self.pre_wait_s, cancel) {
                Ok(true) => {}
                Ok(false) => {
                    self.stop(hc);
                    self.leave(hc, left_session);
                    return Err(RunError::Cancelled("cancelled during HDS's wait".into()));
                }
                Err(e) => {
                    self.stop(hc);
                    self.leave(hc, left_session);
                    return Err(e.into());
                }
            }
        }

        // A prep stage (CANABS_ALLSENSOR clear 0x40C0) runs before the main start: its positive start is followed by
        // its monitor until status 0; an accepted start NRC (HDS's 214 -> NRC 0x31) skips that monitor and continues.
        if let Some(p) = self.write.prep {
            if let Err(e) = Self::check_stage(hc, cancel) {
                self.leave(hc, left_session);
                return Err(e);
            }
            match hc.client(addr).routine_control(p.start) {
                Ok(_) => match self.poll_prep(hc, p, cancel) {
                    Ok(true) => {}
                    Ok(false) => {
                        self.leave(hc, left_session);
                        return Ok(self.status(false));
                    }
                    Err(e) => {
                        self.leave(hc, left_session);
                        return Err(e);
                    }
                },
                Err(UdsError::Negative { sid, nrc }) if sid == ROUTINE_CONTROL && p.start_nrc.contains(&nrc) => {
                    self.accepted_nrc = Some(nrc);
                    hc.note(&format!(
                        "write {}: prep start {} accepted NRC 0x{nrc:02X} {} (HDS treats this status as acceptable; the prep monitor is skipped)",
                        self.write.key, hex(p.start), crate::uds::nrc_name(nrc)
                    ));
                }
                Err(UdsError::Negative { sid, nrc }) if sid == ROUTINE_CONTROL => {
                    self.errors.push(format!(
                        "prep routine start {} failed: service 0x{sid:02X}: NRC 0x{nrc:02X} {} (HDS's clear stage failed; the next routine is not started)",
                        hex_spaced_upper(p.start), crate::uds::nrc_name(nrc)
                    ));
                    self.leave(hc, left_session);
                    return Ok(self.status(false));
                }
                Err(e) => {
                    self.leave(hc, left_session);
                    return Err(self.ambiguous(hc, e));
                }
            }
        }

        if let Err(e) = Self::check_stage(hc, cancel) {
            self.leave(hc, left_session);
            return Err(e);
        }
        match hc.client(addr).routine_control(self.write.start) {
            Ok(_) => {}
            Err(UdsError::Negative { sid, nrc }) if sid == ROUTINE_CONTROL && self.write.start_nrc.contains(&nrc) => {
                self.accepted_nrc = Some(nrc);
                hc.note(&format!(
                    "write {}: start {} accepted NRC 0x{nrc:02X} {} (HDS treats this status as acceptable)",
                    self.write.key, hex(self.write.start), crate::uds::nrc_name(nrc)
                ));
            }
            // HDS's calibration start failure path (sub_1eb57 -> sub_1e8b2): a refused 0x40C1 start is reported as a
            // failed procedure after one detail monitor query, not as a transport error.
            Err(UdsError::Negative { sid, nrc })
                if sid == ROUTINE_CONTROL
                    && self.write.monitor.is_some()
                    && self.write.status().and_then(|s| s.error_bits).is_some() =>
            {
                let status = self.write.status().unwrap();
                let bits = status.error_bits.unwrap();
                let monitor = self.write.monitor.unwrap();
                let rid = [self.write.start[2], self.write.start[3]];
                self.errors.push(format!(
                    "routine start {} failed: service 0x{sid:02X}: NRC 0x{nrc:02X} {} (HDS's calibration start failure; it queries 31 03 {:02X} {:02X} once for the sensor error details)",
                    hex_spaced_upper(self.write.start), crate::uds::nrc_name(nrc), rid[0], rid[1]
                ));
                self.report_error_bits(hc, monitor, rid, bits);
                self.leave(hc, left_session);
                return Ok(self.status(false));
            }
            Err(e) => {
                self.stop(hc); // the start may have reached the ECU even when its reply did not
                self.leave(hc, left_session);
                return Err(self.ambiguous(hc, e));
            }
        }

        if let Some(req) = self.write.write {
            if let Err(e) = Self::check_stage(hc, cancel) {
                self.stop(hc);
                self.leave(hc, left_session);
                return Err(e);
            }
            match hc.client(addr).write_did(req) {
                Ok(rsp) => {
                    self.ack = Some(rsp.clone());
                    if matches!(self.write.proof, Proof::WriteAck) {
                        self.new = Some(rsp);
                    }
                }
                Err(UdsError::Io(e)) => {
                    self.stop(hc);
                    self.leave(hc, left_session);
                    return Err(UdsError::Io(e).into());
                }
                Err(e @ (UdsError::NoResponse(_) | UdsError::Transport(_))) => {
                    self.stop(hc);
                    self.leave(hc, left_session);
                    return Err(self.ambiguous_write(hc, req, e));
                }
                Err(UdsError::Negative { sid, nrc }) => {
                    self.errors.push(format!(
                        "write {} {} failed: service 0x{sid:02X}: NRC 0x{nrc:02X} {} (HDS's write failure status 219 maps to NRC 0x72; HDS shows 'Clear has failed.')",
                        self.write.key, hex_spaced_upper(req), crate::uds::nrc_name(nrc)
                    ));
                    self.stop(hc);
                    self.leave(hc, left_session);
                    return Ok(self.status(false));
                }
                Err(e) => {
                    self.stop(hc);
                    self.leave(hc, left_session);
                    return Err(e.into());
                }
            }
        }

        let res: Result<bool, RunError> = match self.write.proof {
            Proof::WriteAck => Ok(true),
            Proof::Status(_) => self.poll_status(hc, cancel),
            Proof::Did(_) => {
                if self.poll_ms > 0 {
                    self.poll(hc, cancel)
                } else {
                    self.fixed_read(hc, left_session, cancel)
                }
            }
            Proof::Fields(_) => self.poll_fields(hc, cancel, prompt),
        };
        match res {
            Ok(ok) => {
                if !ok || self.write.stop_on_success {
                    self.stop(hc);
                }
                self.leave(hc, left_session);
                if !hc.capture.as_ref().is_some_and(|c| c.is_attached() && !c.capped()) {
                    self.errors.push("frame logging stopped during the write".into());
                }
                Ok(self.status(ok && self.errors.is_empty()))
            }
            Err(e) => {
                self.stop(hc);
                self.leave(hc, left_session);
                Err(e)
            }
        }
    }

    /// HDS's fixed wait then one DID read (E-VTC: 10 s then EVTCZPEND).
    fn fixed_read(&mut self, hc: &mut HondaCan, left_session: bool, cancel: &dyn Fn() -> bool) -> Result<bool, RunError> {
        match self.hold_for(hc, left_session, self.wait_s, cancel) {
            Ok(true) => {}
            Ok(false) => return Err(RunError::Cancelled("cancelled during HDS's wait".into())),
            Err(e) => return Err(e.into()),
        }
        let d = hc.client(self.address).read_did(self.write.old.did)?;
        let ok = self.write.reads(&d).unwrap_or(false);
        self.new = Some(d);
        Ok(ok)
    }

    /// HDS's DID poll-loop shape (`sub_abf4`, 4336-4375): read SLPLMOD immediately, then at hondascan's `poll_ms` pace
    /// until success, a reported error, the timeout, or the caller cancels. HDS's loop has no explicit wait. A read
    /// that the ECU refuses is retried (HDS does not treat it as success); a bus error propagates.
    fn poll(&mut self, hc: &mut HondaCan, cancel: &dyn Fn() -> bool) -> Result<bool, RunError> {
        let deadline = Instant::now() + Duration::from_secs_f64(self.timeout_s.max(0.0));
        let mut last: Option<u8> = None;
        let mut last_err: Option<String> = None;
        loop {
            if cancel() {
                return Err(RunError::Cancelled("cancelled during the read-back poll".into()));
            }
            match hc.client(self.address).read_did(self.write.old.did) {
                Ok(d) => {
                    let value = self.write.value(&d);
                    self.new = Some(d.clone());
                    if self.write.reads(&d) == Some(true) {
                        return Ok(true);
                    }
                    if self.write.is_error(&d) {
                        let code = self.write.error_code(&d);
                        self.errors.push(match code {
                            Some(c) => format!("{} = {value:?} (HDS error status), SLPLERR = {c}", self.write.old.label),
                            None => format!("{} = {value:?} (HDS error status)", self.write.old.label),
                        });
                        return Ok(false);
                    }
                    last = value;
                }
                Err(UdsError::Io(e)) => return Err(RunError::Uds(UdsError::Io(e))),
                Err(e) => last_err = Some(e.to_string()),
            }
            let now = Instant::now();
            if now >= deadline {
                let mut what = match last {
                    Some(v) => format!("{} stayed {v}", self.write.old.label),
                    None => format!("{} was never read", self.write.old.label),
                };
                if let Some(e) = &last_err {
                    what.push_str(&format!(" ({e})"));
                }
                self.errors.push(format!("{what} for {} s; HDS calls that a timeout", crate::journal::py(&json!(self.timeout_s)).trim_end_matches(".0")));
                return Ok(false);
            }
            let left = deadline.saturating_duration_since(now);
            if !sleep(left.min(Duration::from_millis(self.poll_ms.max(1))), cancel) {
                return Err(RunError::Cancelled("cancelled during the read-back poll".into()));
            }
        }
    }

    /// Sequential multi-field DID proof (EPS STENDLEARN): for each field in order, notify the operator with HDS's
    /// status-screen prompt, then poll the DID immediately and every `poll_ms` until that field reads success or
    /// `timeout_s` elapses. HDS's `sub_5588` uses a 30 s timer and 200 ms `DP.Wait` per field.
    fn poll_fields<F: FnMut(&str)>(&mut self, hc: &mut HondaCan, cancel: &dyn Fn() -> bool, prompt: &mut F) -> Result<bool, RunError> {
        let Proof::Fields(fp) = self.write.proof else { return Err(RunError::Value("a field proof needs Proof::Fields".into())) };
        for f in fp.fields {
            prompt(f.prompt);
            let old_value = self.old.as_ref().and_then(|d| f.value(d));
            let old_ok = old_value.is_some_and(|v| f.success.contains(&v));
            self.fields.push(FieldState { name: f.name, offset: f.offset, mask: f.mask, prompt: f.prompt, old_value, old_ok, new_value: None, ok: false });
            let idx = self.fields.len() - 1;
            let deadline = Instant::now() + Duration::from_secs_f64(self.timeout_s.max(0.0));
            let mut last: Option<u8> = None;
            let mut last_err: Option<String> = None;
            loop {
                if cancel() {
                    return Err(RunError::Cancelled("cancelled during the read-back poll".into()));
                }
                match hc.client(self.address).read_did(fp.did) {
                    Ok(d) => {
                        let value = f.value(&d);
                        self.new = Some(d.clone());
                        if let Some(v) = value {
                            self.fields[idx].new_value = Some(v);
                            last = Some(v);
                        }
                        if f.reads(&d) == Some(true) {
                            self.fields[idx].ok = true;
                            break;
                        }
                    }
                    Err(UdsError::Io(e)) => return Err(RunError::Uds(UdsError::Io(e))),
                    Err(e) => last_err = Some(e.to_string()),
                }
                let now = Instant::now();
                if now >= deadline {
                    let mut what = match last {
                        Some(v) => format!("{} stayed 0x{v:02X}", f.name),
                        None => format!("{} was never read", f.name),
                    };
                    if let Some(e) = &last_err {
                        what.push_str(&format!(" ({e})"));
                    }
                    self.errors.push(format!(
                        "{what} for {} s; HDS's sub_5588 timeout ends the wait",
                        crate::journal::py(&json!(self.timeout_s)).trim_end_matches(".0")
                    ));
                    return Ok(false);
                }
                let left = deadline.saturating_duration_since(now);
                if !sleep(left.min(Duration::from_millis(self.poll_ms.max(1))), cancel) {
                    return Err(RunError::Cancelled("cancelled during the read-back poll".into()));
                }
            }
        }
        Ok(true)
    }

    /// Parse a routine-status reply (`71 03 <rid_hi> <rid_lo> <status> ...`) and return the stripped status byte
    /// (buffer byte 2, wire byte 4). The same shape serves the meter, pad, separate-EPB, E-DPS, CANABS clear and
    /// CANABS calibration routines; HDS's comms server strips `71 03` before its own handler sees the reply.
    fn status_value(&self, rsp: &[u8], rid: [u8; 2]) -> Result<u8, RunError> {
        if rsp.len() < 5 || rsp[0] != 0x71 || rsp[1] != 0x03 || rsp.get(2..4) != Some(&rid[..]) {
            return Err(RunError::Uds(UdsError::Other(format!(
                "routine status reply is not 71 03 {:02X} {:02X} <status>: {}",
                rid[0], rid[1], hex(rsp)
            ))));
        }
        Ok(rsp[4])
    }

    /// HDS's clear/prep stage (`CANABS_ALLSENSOR` `sub_1eb57(0x40c0)`): poll `31 03 <rid>` every `poll_ms` until wire
    /// byte 4 is 0 (success) or any value other than 0x7F (failure, HDS shows Wrong condition and skips calibration).
    fn poll_prep(&mut self, hc: &mut HondaCan, p: PrepStage, cancel: &dyn Fn() -> bool) -> Result<bool, RunError> {
        let rid_bytes = p.start.get(2..4).ok_or_else(|| RunError::Value("the prep stage start request is too short".into()))?;
        let rid = [rid_bytes[0], rid_bytes[1]];
        let deadline = Instant::now() + Duration::from_secs_f64(p.timeout_s.max(0.0));
        loop {
            if cancel() {
                return Err(RunError::Cancelled("cancelled during the routine-status poll".into()));
            }
            match hc.client(self.address).routine_control(p.monitor) {
                Ok(rsp) => {
                    let value = self.status_value(&rsp, rid)?;
                    self.new = Some(vec![value]);
                    if value == 0 {
                        return Ok(true);
                    }
                    if value != 0x7F {
                        self.errors.push(format!(
                            "prep routine 0x{:02X}{:02X} status 0x{value:02X} (HDS treats any value other than 0x7F or 0x00 on the clear stage as failure and does not start the next routine)",
                            rid[0], rid[1]
                        ));
                        return Ok(false);
                    }
                }
                Err(UdsError::Io(e)) => return Err(RunError::Uds(UdsError::Io(e))),
                Err(e) => {
                    self.errors.push(format!("prep routine status request: {e}"));
                    return Ok(false);
                }
            }
            let now = Instant::now();
            if now >= deadline {
                let secs = crate::journal::py(&json!(p.timeout_s));
                let bound = secs.trim_end_matches(".0");
                self.errors.push(format!(
                    "prep routine 0x{:02X}{:02X} status stayed 0x7F for {bound} s (hondascan safety bound; HDS's status loop has no timeout)",
                    rid[0], rid[1]
                ));
                return Ok(false);
            }
            let left = deadline.saturating_duration_since(now);
            if !sleep(left.min(Duration::from_millis(p.poll_ms.max(1))), cancel) {
                return Err(RunError::Cancelled("cancelled during the routine-status poll".into()));
            }
        }
    }

    /// HDS's one-request sensor-error detail read (`CANABS_ALLSENSOR` `sub_1e8b2`): after a calibration failure whose
    /// first final reply carried a non-zero error-bit byte, HDS sends `31 03 40 C1` once more and reads buffer byte 3
    /// (wire byte 5) for the bit messages, then shows the retry text. A failed detail request still shows that text.
    fn report_error_bits(&mut self, hc: &mut HondaCan, monitor: &[u8], rid: [u8; 2], bits: ErrorBits) {
        match hc.client(self.address).routine_control(monitor) {
            Ok(rsp) if rsp.len() >= 5 && rsp[0] == 0x71 && rsp[1] == 0x03 && rsp.get(2..4) == Some(&rid[..]) => {
                let error_byte = rsp.get(bits.wire_byte).copied().unwrap_or(0);
                for &(mask, text) in bits.bits {
                    if error_byte & mask != 0 {
                        self.errors.push(text.to_string());
                    }
                }
            }
            Ok(rsp) => self.errors.push(format!(
                "sensor error detail reply is not 71 03 {:02X} {:02X} <status> <error bits>: {}",
                rid[0], rid[1], hex(&rsp)
            )),
            Err(e) => self.errors.push(format!("sensor error detail request {}: {e}", hex_spaced_upper(monitor))),
        }
        self.errors.push(bits.retry.to_string());
    }

    /// HDS's meter status loop (`sub_65f9`): `CM.RoutineControlWithStatus(3, rid, -1, &l_2, 6)` until the status is
    /// not 0x7F. HDS stops on any error and sends no stop; this does the same. The reply is the full ISO 14229 reply
    /// `71 03 <rid_hi> <rid_lo> <status>`; the status is byte 4 (the comms server strips `71 03` before HDS's own
    /// check, which is byte 2 of the six-byte buffer). HDS's loop has no timeout; hondascan bounds it. A status proof
    /// can also list wire bytes HDS checks after success (separate EPB enter: buffer byte 5 -> wire byte 7 = 14), an
    /// explicit failure status where HDS keeps polling on other non-zero bytes (E-DPS 0x80), and optional error-bit
    /// messages read with one more monitor request after failure (CANABS calibration `sub_1e8b2`).
    fn poll_status(&mut self, hc: &mut HondaCan, cancel: &dyn Fn() -> bool) -> Result<bool, RunError> {
        let monitor = self.write.monitor.ok_or_else(|| RunError::Value("a routine-status write needs a monitor request".into()))?;
        let status = self.write.status().ok_or_else(|| RunError::Value("a routine-status write needs a status proof".into()))?;
        let rid = [self.write.start[2], self.write.start[3]];
        let deadline = Instant::now() + Duration::from_secs_f64(self.timeout_s.max(0.0));
        let mut last = status.pending;
        loop {
            if cancel() {
                return Err(RunError::Cancelled("cancelled during the routine-status poll".into()));
            }
            match hc.client(self.address).routine_control(monitor) {
                Ok(rsp) => {
                    let value = self.status_value(&rsp, rid)?;
                    self.new = Some(vec![value]);
                    if value == status.success {
                        for &(idx, want) in status.tail {
                            match rsp.get(idx) {
                                Some(&got) if got == want => {}
                                Some(&got) => {
                                    self.errors.push(format!(
                                        "routine status 0x{value:02X} but reply wire byte {idx} is 0x{got:02X}; HDS requires 0x{want:02X} (buffer byte {} of the stripped reply)",
                                        idx.saturating_sub(2)
                                    ));
                                    return Ok(false);
                                }
                                None => {
                                    self.errors.push(format!(
                                        "routine status 0x{value:02X} but the reply has only {} byte(s); HDS requires wire byte {idx} = 0x{want:02X}",
                                        rsp.len()
                                    ));
                                    return Ok(false);
                                }
                            }
                        }
                        return Ok(true);
                    }
                    if value != status.pending {
                        let failed = match status.failure {
                            Some(fail) if value == fail => {
                                self.errors.push(format!(
                                    "routine status 0x{value:02X} (HDS's failure status; the routine did not complete)"
                                ));
                                true
                            }
                            Some(_) => false, // HDS keeps polling on any other non-zero byte
                            None => {
                                self.errors.push(format!(
                                    "routine status 0x{value:02X} (HDS treats any value other than 0x{:02X} or 0x{:02X} as failure)",
                                    status.pending, status.success
                                ));
                                true
                            }
                        };
                        if failed {
                            if let Some(bits) = status.error_bits {
                                let error_byte = rsp.get(bits.wire_byte).copied().unwrap_or(0);
                                if error_byte != 0 {
                                    self.report_error_bits(hc, monitor, rid, bits);
                                }
                            }
                            return Ok(false);
                        }
                        last = value;
                    }
                }
                Err(UdsError::Io(e)) => return Err(RunError::Uds(UdsError::Io(e))),
                Err(e) => {
                    self.errors.push(format!("routine status request: {e}"));
                    return Ok(false);
                }
            }
            let now = Instant::now();
            if now >= deadline {
                let secs = crate::journal::py(&json!(self.timeout_s));
                let bound = secs.trim_end_matches(".0");
                if last == status.pending {
                    self.errors.push(format!(
                        "routine status stayed 0x{:02X} for {bound} s (hondascan safety bound; HDS's status loop has no timeout)",
                        status.pending
                    ));
                } else {
                    self.errors.push(format!(
                        "routine status stayed pending (last 0x{last:02X}) for {bound} s (hondascan safety bound; HDS's status loop has no timeout)"
                    ));
                }
                return Ok(false);
            }
            let left = deadline.saturating_duration_since(now);
            if !sleep(left.min(Duration::from_millis(self.poll_ms.max(1))), cancel) {
                return Err(RunError::Cancelled("cancelled during the routine-status poll".into()));
            }
        }
    }

    /// HDS's fixed wait, with a TesterPresent every `keepalive_s` while the extended session is open: a session left silent
    /// for longer than its S3 timer (5 s in ISO 14229; the fake enforces it) falls back to the default session, and an
    /// ECU may abort a routine that needs the extended one. hondascan's addition: no HDS source says how HDS holds the
    /// session through this wait (its comms server is not decoded). False when cancelled; a bus error propagates, a
    /// refused or unanswered TesterPresent is only recorded (the read-back then shows whether the routine survived).
    fn hold_for(&mut self, hc: &mut HondaCan, in_session: bool, seconds: f64, cancel: &dyn Fn() -> bool) -> Result<bool, UdsError> {
        let end = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(true);
            }
            let step = if in_session { left.min(Duration::from_secs_f64(self.keepalive_s)) } else { left };
            if !sleep(step, cancel) {
                return Ok(false);
            }
            if in_session && Instant::now() < end {
                match hc.client(self.address).tester_present(Some(0)) {
                    Err(UdsError::Io(e)) => return Err(UdsError::Io(e)),
                    Err(e) => self.errors.push(format!("tester present: {e}")),
                    Ok(_) => {}
                }
            }
        }
    }

    /// A start whose reply never arrived may still have run. After the stop and the return to session 1, read the proof DID
    /// once and say what the car shows, in the error and in the frame log, so the person knows whether to run it again.
    /// Refusals (a negative reply) are not ambiguous and pass through unchanged.
    fn ambiguous(&mut self, hc: &mut HondaCan, e: UdsError) -> RunError {
        if !matches!(e, UdsError::NoResponse(_) | UdsError::Transport(_)) {
            return e.into();
        }
        let shows = match hc.client(self.address).read_did(self.write.old.did) {
            Ok(d) => {
                let before = self.old.clone();
                let text = match self.write.proof {
                    Proof::Fields(fp) => {
                        let now: Vec<String> = fp.fields.iter().map(|f| format!("{} = {:?}", f.name, f.value(&d))).collect();
                        let old: Vec<String> = fp.fields.iter().map(|f| format!("{} = {:?}", f.name, before.as_ref().and_then(|o| f.value(o)))).collect();
                        format!("DID {:04X} shows {} (before the start: {})", self.write.old.did, now.join(", "), old.join(", "))
                    }
                    _ => {
                        let now = self.write.value(&d);
                        let old = before.as_ref().and_then(|o| self.write.value(o));
                        format!("DID {:04X} shows {} = {now:?} (before the start: {old:?})", self.write.old.did, self.write.old.label)
                    }
                };
                self.new = Some(d);
                text
            }
            Err(r) => format!("DID {:04X} could not be read back ({r})", self.write.old.did),
        };
        let msg = format!(
            "{e}; the request may have reached the ECU. Afterwards {shows}. Check the car and frame log before running {} again",
            self.write.key
        );
        hc.note(&format!("write {}: outcome unknown. {msg}", self.write.key));
        RunError::Unconfirmed(msg)
    }

    /// A WriteDataByIdentifier whose reply never arrived may have reached the ECU; there is no read-back field to prove
    /// the outcome, so report it as unknown and say what the old snapshot still shows.
    fn ambiguous_write(&mut self, hc: &mut HondaCan, req: &[u8], e: UdsError) -> RunError {
        let shows = match hc.client(self.address).read_did(self.write.old.did) {
            Ok(d) => {
                let n = d.len();
                self.new = Some(d);
                format!("DID {:04X} snapshot shows {n} bytes (before the start: {} bytes; no readable learned-value field exists)", self.write.old.did, self.old.as_ref().map_or(0, Vec::len))
            }
            Err(r) => format!("DID {:04X} could not be read back ({r})", self.write.old.did),
        };
        let msg = format!(
            "{e}; the write {} may have reached the ECU (HDS's procedure has no read-back field). Afterwards {shows}. \
             Check the car before running {} again",
            hex_spaced_upper(req), self.write.key
        );
        hc.note(&format!("write {}: outcome unknown. {msg}", self.write.key));
        RunError::Unconfirmed(msg)
    }

    fn stop(&mut self, hc: &mut HondaCan) {
        let Some(stop) = self.write.stop else { return }; // HDS's CVT_ISL/meter/pad and EPSSTANGCLR procedures send no stop
        if let Err(e) = hc.client(self.address).routine_control(stop) {
            self.errors.push(format!("stop routine: {e}"));
        }
    }

    fn leave(&mut self, hc: &mut HondaCan, left_session: bool) {
        if !left_session || !self.write.end_session {
            return;
        }
        if let Err(e) = hc.client(self.address).session(0x01) {
            self.handback_pending = true;
            self.errors.push(format!("session 01: {e}. Hand-back unconfirmed, recover before another write."));
        }
    }

    pub fn status(&self, ok: bool) -> Value {
        let old_value = self.old.as_ref().and_then(|d| self.write.old_value(d));
        let (old_bit, new_bit) = match self.write.proof {
            Proof::Did(_) | Proof::Fields(_) => (
                self.old.as_ref().and_then(|d| self.write.reads(d)),
                self.new.as_ref().and_then(|d| self.write.reads(d)),
            ),
            Proof::Status(_) | Proof::WriteAck => (None, None),
        };
        let new_value = match self.write.proof {
            Proof::Did(_) => self.new.as_ref().and_then(|d| self.write.value(d)).map(u32::from),
            Proof::Status(_) => self.new.as_ref().and_then(|d| d.first().copied()).map(u32::from),
            Proof::Fields(_) | Proof::WriteAck => None,
        };
        let error_value = match self.write.proof {
            Proof::Did(_) => self.new.as_ref().filter(|d| self.write.is_error(d)).and_then(|d| self.write.error_code(d)).map(u32::from),
            Proof::Status(_) if !ok => new_value,
            Proof::Status(_) | Proof::Fields(_) | Proof::WriteAck => None,
        };
        let fields: Vec<Value> = self.fields.iter().map(|f| json!({
            "name": f.name,
            "byte": f.offset,
            "mask": format!("{:02X}", f.mask),
            "prompt": f.prompt,
            "old": f.old_ok,
            "new": f.ok,
            "old_value": f.old_value,
            "new_value": f.new_value,
            "ok": f.ok,
        })).collect();
        let new_snapshot = matches!(self.write.proof, Proof::Did(_) | Proof::Fields(_)).then(|| self.new.as_ref().map(|b| hex(b))).flatten();
        json!({
            "write": self.write.key,
            "name": self.write.name,
            "system": self.write.system,
            "kind": self.write.kind(),
            "ok": ok,
            "handback_pending": self.handback_pending,
            "did": format!("{:04X}", self.write.old.did),
            "byte": self.write.old.offset,
            "mask": format!("{:02X}", self.write.mask()),
            "old": old_bit,
            "new": new_bit,
            "old_value": old_value,
            "new_value": new_value,
            "pending": self.write.status().map(|s| s.pending),
            "old_label": self.write.old.label,
            "error_value": error_value,
            "poll_ms": self.poll_ms,
            "timeout_s": self.timeout_s,
            "conditions": self.write.conditions,
            "read_back": self.write.read_back,
            "session": self.write.session,
            "check_dtcs": self.write.check_dtcs,
            "source": self.write.source,
            "errors": self.errors,
            "old_snapshot": self.old.as_ref().map(|d| hex(d)),
            "new_snapshot": new_snapshot,
            "fields": fields,
            "ack": self.ack.as_ref().map(|r| hex_spaced_upper(r)),
            "accepted_nrc": self.accepted_nrc,
            "write_request": self.write.write.map(hex_spaced_upper),
        })
    }
}

/// Sleep `d`, polling `cancel` every 0.1 s or less. False when cancelled.
fn sleep(d: Duration, cancel: &dyn Fn() -> bool) -> bool {
    let end = Instant::now() + d;
    loop {
        if cancel() {
            return false;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_secs_f64(CANCEL_STEP)));
    }
}

impl fmt::Debug for WriteRun {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("WriteRun")
            .field("address", &self.address)
            .field("vin_address", &self.vin_address)
            .field("write", &self.write.key)
            .field("wait_s", &self.wait_s)
            .field("poll_ms", &self.poll_ms)
            .field("timeout_s", &self.timeout_s)
            .field("pre_wait_s", &self.pre_wait_s)
            .finish()
    }
}
