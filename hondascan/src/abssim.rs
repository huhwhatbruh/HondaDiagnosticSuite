//! Strict fake of the HDS ABS/VSA all-sensor calibration procedures for `SimEcu::with_abs_sensor`
//! (`CANABS_ALLSENSOR.TestMode`, `ABS.pseudo.txt` 10221-10434). Nothing here was observed on a car; the rules are the
//! decompiled HDS procedure transcribed into ECU behaviour:
//!
//! - Both routines require the extended session. The clear start is exactly `31 01 40 C0 00` and the calibration start
//!   is exactly `31 01 40 C1 00` (option byte 0; confirmed by executing `sub_1eb57` under `umfexec`). A wrong length or
//!   non-zero option is incorrectMessageLengthOrInvalidFormat (0x13); an unknown routine id is requestOutOfRange
//!   (0x31); control 2 (stop) or any other control is subFunctionNotSupported (0x12), because HDS sends no stop.
//! - Both starts require all four wheel speeds 0 (`CANABS` DID 0x4004 bytes 8-11, HDS `sub_1ec89`); a moving wheel is
//!   conditionsNotCorrect (0x22). A second start while one runs is a requestSequenceError (0x24). `clear_start_nrc` and
//!   `calib_start_nrc` make a start return a configured NRC instead (for HDS's accepted clear NRC 214 -> NRC 0x31).
//! - The monitor (`31 03 40 C0` / `31 03 40 C1`, no options) replies `71 03 <rid> <status> <error bits> 00 00`.
//!   HDS checks buffer byte 2 after the comms server strips `71 03`, i.e. wire byte 4: 0 is success, 0x7F is pending,
//!   and any other value is failure for the clear stage; for calibration any non-zero value other than 0x7F is failure
//!   and its wire byte 5 is the error-bit byte (`sub_1e8b2`). `wait_s` is the calibration delay and `clear_wait_s` the
//!   clear delay (the constructor sets both); `fail_status` and `clear_fail_status` replace each final status.
//! - On a calibration failure whose wire byte 5 is non-zero, HDS sends one more `31 03 40 C1` and decodes wire byte 5
//!   again (`sub_1e8b2`). The fake caches that one detail reply (`detail_error_bits` overrides its error-bit byte) and
//!   returns it to the next monitor request; after that, or after a success, a monitor with nothing running is a
//!   requestSequenceError (0x24). `detail_reply_nrc` makes the cached detail request return a configured NRC instead.
//! - A completed clear sets `cleared`; a completed calibration sets `calibrated` (test-visible flags only: no readable
//!   learned-value field is defined in the database). Neither HDS procedure has a stop.
use std::time::Instant;

const RID_CLEAR: u16 = 0x40C0;
const RID_CALIB: u16 = 0x40C1;
const PENDING: u8 = 0x7F;

pub struct AbsSensorSim {
    /// Seconds from the calibration start until its final status; 0 finishes at once.
    pub wait_s: f64,
    /// Seconds from the clear start until its final status; `new` sets it equal to `wait_s`.
    pub clear_wait_s: f64,
    /// Some(nrc): the clear start `31 01 40 C0 00` replies with that NRC (HDS accepts 0x31, mapping 214).
    pub clear_start_nrc: Option<u8>,
    /// Some(nrc): the calibration start `31 01 40 C1 00` replies with that NRC.
    pub calib_start_nrc: Option<u8>,
    /// Final clear status when not 0 (any non-zero, non-0x7F value fails HDS's clear stage).
    pub clear_fail_status: Option<u8>,
    /// Final calibration status when not 0 (e.g. Some(0x80)).
    pub fail_status: Option<u8>,
    /// Wire byte 5 of the first final calibration failure reply; non-zero makes HDS send the extra detail query.
    pub error_bits: u8,
    /// Wire byte 5 of the repeated detail reply when set; otherwise `error_bits` is repeated.
    pub detail_error_bits: Option<u8>,
    /// Some(nrc): the repeated detail request replies with that NRC instead of the cached failure reply.
    pub detail_reply_nrc: Option<u8>,
    cleared: bool,
    calibrated: bool,
    started: Option<(u16, Instant)>,
    detail: Option<(u16, Vec<u8>)>,
}

impl AbsSensorSim {
    pub fn new(wait_s: f64) -> AbsSensorSim {
        AbsSensorSim {
            wait_s,
            clear_wait_s: wait_s,
            clear_start_nrc: None,
            calib_start_nrc: None,
            clear_fail_status: None,
            fail_status: None,
            error_bits: 0,
            detail_error_bits: None,
            detail_reply_nrc: None,
            cleared: false,
            calibrated: false,
            started: None,
            detail: None,
        }
    }

    /// Whether the clear routine has completed with status 0 since the fake started.
    pub fn cleared(&self) -> bool {
        self.cleared
    }

    /// Whether the calibration routine has completed with status 0 since the fake started.
    pub fn calibrated(&self) -> bool {
        self.calibrated
    }

    /// Test setup: clear or preseed the clear-completed flag.
    pub fn set_cleared(&mut self, cleared: bool) {
        self.cleared = cleared;
    }

    /// Test setup: clear or preseed the calibration-completed flag.
    pub fn set_calibrated(&mut self, calibrated: bool) {
        self.calibrated = calibrated;
    }

    /// A RoutineControl request: the positive reply bytes or the negative response code.
    /// `wheels_stopped` is all four CANABS DID 0x4004 bytes 8-11 zero.
    pub fn routine(&mut self, req: &[u8], extended: bool, wheels_stopped: bool) -> Result<Vec<u8>, u8> {
        if req.len() < 4 {
            return Err(0x13);
        }
        if req[0] != 0x31 {
            return Err(0x11);
        }
        let control = req[1];
        let rid = (req[2] as u16) << 8 | req[3] as u16;
        if rid != RID_CLEAR && rid != RID_CALIB {
            return Err(0x31);
        }
        match control {
            0x01 => {
                if req.len() != 5 {
                    return Err(0x13); // HDS sends exactly one option byte
                }
                if req[4] != 0x00 {
                    return Err(0x13); // option byte 0 only
                }
            }
            0x03 => {
                if req.len() != 4 {
                    return Err(0x13); // HDS polls the status with no options
                }
            }
            0x02 => return Err(0x12), // HDS sends no stop
            _ => return Err(0x12),
        }
        if !extended {
            return Err(0x7F);
        }
        match control {
            0x01 => {
                if !wheels_stopped {
                    return Err(0x22);
                }
                if self.started.is_some() {
                    return Err(0x24); // a second start while one runs
                }
                self.detail = None;
                let nrc = if rid == RID_CLEAR { self.clear_start_nrc } else { self.calib_start_nrc };
                if let Some(nrc) = nrc {
                    return Err(nrc);
                }
                self.started = Some((rid, Instant::now()));
                Ok(vec![0x71, 0x01, req[2], req[3]])
            }
            0x03 => {
                if let Some((detail_rid, reply)) = self.detail.take() {
                    if detail_rid == rid {
                        if let Some(nrc) = self.detail_reply_nrc.take() {
                            return Err(nrc);
                        }
                        return Ok(reply);
                    }
                    self.detail = Some((detail_rid, reply));
                }
                let Some((started_rid, t)) = self.started else { return Err(0x24) };
                if started_rid != rid {
                    return Err(0x24); // HDS polls only the routine it started
                }
                let wait = if rid == RID_CLEAR { self.clear_wait_s } else { self.wait_s };
                if t.elapsed().as_secs_f64() < wait {
                    return Ok(vec![0x71, 0x03, req[2], req[3], PENDING, 0, 0, 0]);
                }
                self.started = None;
                if rid == RID_CLEAR {
                    let status = self.clear_fail_status.unwrap_or(0);
                    if status == 0 {
                        self.cleared = true;
                    }
                    Ok(vec![0x71, 0x03, req[2], req[3], status, 0, 0, 0])
                } else {
                    let status = self.fail_status.unwrap_or(0);
                    if status == 0 {
                        self.calibrated = true;
                        Ok(vec![0x71, 0x03, req[2], req[3], 0, 0, 0, 0])
                    } else {
                        let bits = self.error_bits;
                        let reply = vec![0x71, 0x03, req[2], req[3], status, bits, 0, 0];
                        if bits != 0 {
                            let detail_bits = self.detail_error_bits.unwrap_or(bits);
                            self.detail = Some((rid, vec![0x71, 0x03, req[2], req[3], status, detail_bits, 0, 0]));
                        }
                        Ok(reply)
                    }
                }
            }
            _ => Err(0x12),
        }
    }
}
