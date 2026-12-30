//! Strict fake of the separate electric-parking-brake unit's HDS procedures for `SimEcu::with_epb_pad`
//! (`EPB_app.pseudo.txt`): brake pad exchange mode (`EPBBPM_596_12.Start`, 405-659): `0x4152` enters the mode when
//! `CANEPB` DID 0x4101 byte 23 (`SPBL`) reads 0x55, and `0x4153` leaves it when `SPBL` reads 0x96; and sensor
//! calibration (`EPBSCA_596_11.Start`, 857-925 -> `sub_28a2`, 741-776): `0x4150` starts calibration. Nothing here was
//! observed on a car; the rules are the decompiled HDS procedure transcribed into ECU behaviour:
//!
//! - The extended session is required; the start requests are exactly `31 01 41 52`, `31 01 41 53` and
//!   `31 01 41 50` with no option bytes. All three require all four wheel speeds 0 (`CANEPB` DID 0x4104 bytes 8-11,
//!   HDS `sub_1aca`/`sub_2981`); a moving wheel is a conditions-not-correct refusal. The pad routines are allowed only
//!   in their `SPBL` state (0x55 enter, 0x96 leave); anything else is a conditions-not-correct refusal. A second start
//!   while one runs is a request sequence error, and HDS sends no stop or other control.
//! - The monitor (`31 03 41 52` / `31 03 41 53` / `31 03 41 50`) replies `71 03 <rid> <status> 00 00 <tail>` (enter) or
//!   `71 03 <rid> <status> 00 00 00` (leave, calibration). `sub_1d27`/`sub_28a2` check buffer byte 2 after the comms
//!   server strips `71 03`, i.e. wire byte 4, exactly as the meter status; they keep polling while 0x7F, then require
//!   status 0. For the enter branch HDS also requires buffer byte 5 == 14, i.e. wire byte 7, which is the `<tail>`
//!   byte here (default 0x0E; `enter_tail` can be changed to exercise a bad tail). `fail_status` can replace the final
//!   status (e.g. 0x80).
//! - A completed enter changes `SPBL` from 0x55 to 0x96, and a completed leave changes it back to 0x55, matching the
//!   menu loop's two branches. A completed calibration sets `calibrated`; no readable calibration field was found in
//!   the database, so that flag is only test-visible. None of the procedures has a stop or `10 01`; the session is
//!   left to time out as HDS does.
use std::time::Instant;

const RID_CAL: u16 = 0x4150;
const RID_ENTER: u16 = 0x4152;
const RID_LEAVE: u16 = 0x4153;
const SPBL_ENTER: u8 = 0x55;
const SPBL_LEAVE: u8 = 0x96;

pub struct EpbPadSim {
    /// Seconds from the start request until the routine reports its final status; 0 finishes at once.
    pub wait_s: f64,
    /// The final status byte for the monitor once `wait_s` has elapsed (None: success, 0x00). Setting e.g. Some(0x80)
    /// exercises HDS's failure status.
    pub fail_status: Option<u8>,
    /// Wire byte 7 of the enter monitor reply; HDS requires its stripped buffer byte 5 to be 14 (0x0E).
    pub enter_tail: u8,
    calibrated: bool,
    started: Option<(u16, Instant)>,
}

impl EpbPadSim {
    pub fn new(wait_s: f64) -> EpbPadSim {
        EpbPadSim { wait_s, fail_status: None, enter_tail: 14, calibrated: false, started: None }
    }

    /// Whether the sensor calibration routine has completed successfully since the fake started.
    pub fn calibrated(&self) -> bool {
        self.calibrated
    }

    /// Test setup: clear or preseed the calibration-completed flag.
    pub fn set_calibrated(&mut self, calibrated: bool) {
        self.calibrated = calibrated;
    }

    /// A RoutineControl request: the positive reply and an optional new `SPBL` value, or the negative response code.
    /// `spbl` is the current DID 0x4101 byte 23 value; `wheels_stopped` is all four DID 0x4104 bytes 8-11 zero.
    pub fn routine(&mut self, req: &[u8], extended: bool, spbl: u8, wheels_stopped: bool, battery_tenths: Option<u8>) -> Result<(Vec<u8>, Option<u8>), u8> {
        if req.len() < 4 {
            return Err(0x13);
        }
        let control = req[1];
        let rid = (req[2] as u16) << 8 | req[3] as u16;
        if rid != RID_CAL && rid != RID_ENTER && rid != RID_LEAVE {
            return Err(0x31);
        }
        if req.len() != 4 {
            return Err(0x13); // HDS sends no option bytes for these routines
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
                    return Err(0x24);
                }
                // EPBBPM_596_12 sub_1aca requires BATV above 10 V. The
                // sensor calibration uses sub_2981 without this pad-mode gate.
                if rid != RID_CAL && !matches!(battery_tenths, Some(101..=200)) {
                    return Err(0x22);
                }
                let ready = if rid == RID_ENTER {
                    spbl == SPBL_ENTER
                } else if rid == RID_LEAVE {
                    spbl == SPBL_LEAVE
                } else {
                    true
                };
                if !ready {
                    return Err(0x22);
                }
                self.started = Some((rid, Instant::now()));
                Ok((vec![0x71, 0x01, req[2], req[3]], None))
            }
            0x03 => {
                let Some((started_rid, t)) = self.started else { return Err(0x24) };
                if started_rid != rid {
                    return Err(0x24); // HDS polls only the routine it started
                }
                let elapsed = t.elapsed().as_secs_f64();
                if elapsed < self.wait_s {
                    return Ok((vec![0x71, 0x03, req[2], req[3], 0x7F, 0, 0, 0], None));
                }
                let status = self.fail_status.unwrap_or(0);
                self.started = None;
                if rid == RID_ENTER {
                    let tail = if status == 0 { self.enter_tail } else { 0 };
                    let next = (status == 0).then_some(SPBL_LEAVE);
                    Ok((vec![0x71, 0x03, req[2], req[3], status, 0, 0, tail], next))
                } else if rid == RID_LEAVE {
                    let next = (status == 0).then_some(SPBL_ENTER);
                    Ok((vec![0x71, 0x03, req[2], req[3], status, 0, 0, 0], next))
                } else {
                    if status == 0 {
                        self.calibrated = true;
                    }
                    Ok((vec![0x71, 0x03, req[2], req[3], status, 0, 0, 0], None))
                }
            }
            _ => Err(0x12), // HDS sends only start and monitor; there is no stop
        }
    }
}
