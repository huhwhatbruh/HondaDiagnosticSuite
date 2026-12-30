//! Strict fake of the two HDS E-DPS (rear-differential electric AWD) adjustment procedures for `SimEcu::with_edps`:
//! G-sensor neutral learning (`G_SENSOR_LRN.TestMode`, `EDPS_APP.pseudo.txt` 1220-1237 -> `EDPS_COMMON.NeutralLearn`
//! 1326-1358) and rear-differential air purge (`AIR_BLEED.TestMode` 249-261 -> `sub_b2d` 164-192). Nothing here was
//! observed on a car; the rules are the decompiled HDS procedure transcribed into ECU behaviour:
//!
//! - Both routines require the extended session. G-sensor start is exactly `31 01 6F 08` (no options); air purge start
//!   is exactly `31 01 61 73 02` (HDS's option byte 2). A start while another runs is a request sequence error (0x24);
//!   HDS sends no stop for either routine, so control 2 is subFunctionNotSupported (0x12).
//! - Before a start the fake refuses with conditionsNotCorrect (0x22) when a DTC is stored, when any wheel-speed byte
//!   in DID 0x6112 bytes 22-29 is non-zero, or (air purge only) when `AHSNEN` (DID 0x6112 bytes 8-9) is 500 rpm or less.
//!   Those are the checks HDS's `sub_bc7`/`g_sensor_lrn.$CODE` make before entering the session.
//! - The monitor (`31 03 6F 08` / `31 03 61 73`) replies `71 03 <rid> <status> 00 00 00`. HDS checks buffer byte 2 after
//!   the comms server strips `71 03`, i.e. wire byte 4: 0 is success, 0x80 is failure, 0x7F (and, in HDS's loop, any
//!   other non-zero byte) keeps polling. `wait_s` is the delay before the final status; `fail_status` can be set to
//!   Some(0x80) to exercise HDS's failure path; any other non-zero value keeps being returned while the routine stays
//!   started, matching HDS's continue loop until a test timeout. On success the matching `AHSE2SPT` flag in DID 0x6110
//!   byte 9 sets: bit 0 (0x01) for G-sensor learning, bit 1 (0x02) for air purge (converter 549, 0 Incomplete /
//!   1 Complete). `flags` is synced into the DID by `SimEcu::sync_edps`.
use std::time::Instant;

const RID_LEARN: u16 = 0x6F08;
const RID_PURGE: u16 = 0x6173;
const FLAG_LEARN: u8 = 0x01;
const FLAG_PURGE: u8 = 0x02;
const PURGE_OPTION: u8 = 0x02;

pub struct EdpsSim {
    /// Seconds from the start request until the routine reports its final status; 0 finishes at once.
    pub wait_s: f64,
    /// The final status byte for the monitor once `wait_s` has elapsed (None: success, 0x00). Some(0x80) exercises
    /// HDS's failure status; another non-zero value leaves the routine started and repeats that status, as HDS keeps
    /// polling.
    pub fail_status: Option<u8>,
    flags: u8,
    started: Option<(u16, Instant)>,
}

impl EdpsSim {
    pub fn new(wait_s: f64) -> EdpsSim {
        EdpsSim { wait_s, fail_status: None, flags: 0, started: None }
    }

    /// The DID 0x6110 byte 9 AHSE2SPT bits: bit 0 G-sensor learning, bit 1 air purge (bit 2 AWD operation check is not
    /// modelled here).
    pub fn flags(&self) -> u8 {
        self.flags
    }

    /// Test setup: seed the AHSE2SPT bits (e.g. 0x01 when G-sensor learning already reads Complete).
    pub fn set_flags(&mut self, flags: u8) {
        self.flags = flags;
    }

    /// A RoutineControl request: the positive reply bytes or the negative response code.
    pub fn routine(
        &mut self,
        req: &[u8],
        extended: bool,
        has_fault: bool,
        wheels_stopped: bool,
        engine_running: bool,
    ) -> Result<Vec<u8>, u8> {
        if req.len() < 4 {
            return Err(0x13);
        }
        let control = req[1];
        let rid = (req[2] as u16) << 8 | req[3] as u16;
        if rid != RID_LEARN && rid != RID_PURGE {
            return Err(0x31);
        }
        if !extended {
            return Err(0x7F);
        }
        let purge = rid == RID_PURGE;
        match control {
            0x01 => {
                let want_len = if purge { 5 } else { 4 };
                if req.len() != want_len {
                    return Err(0x13); // G-sensor start has no options; air purge start has HDS's one option byte
                }
                if purge && req[4] != PURGE_OPTION {
                    return Err(0x13); // option byte HDS never sends
                }
                if has_fault || !wheels_stopped || (purge && !engine_running) {
                    return Err(0x22);
                }
                if self.started.is_some() {
                    return Err(0x24); // a second start while one is running
                }
                self.started = Some((rid, Instant::now()));
                Ok(vec![0x71, 0x01, req[2], req[3]])
            }
            0x03 => {
                if req.len() != 4 {
                    return Err(0x13); // HDS polls the status with no options
                }
                let Some((started_rid, t)) = self.started else { return Err(0x24) };
                if started_rid != rid {
                    return Err(0x24); // HDS polls only the routine it started
                }
                if t.elapsed().as_secs_f64() < self.wait_s {
                    return Ok(vec![0x71, 0x03, req[2], req[3], 0x7F, 0, 0, 0]);
                }
                let status = self.fail_status.unwrap_or(0);
                if status == 0 {
                    self.started = None;
                    self.flags |= if purge { FLAG_PURGE } else { FLAG_LEARN };
                } else if status == 0x80 {
                    self.started = None;
                }
                // Other non-zero statuses keep the routine started: HDS only stops on 0 or 0x80.
                Ok(vec![0x71, 0x03, req[2], req[3], status, 0, 0, 0])
            }
            _ => Err(0x12), // HDS sends only start and status; there is no stop
        }
    }
}
