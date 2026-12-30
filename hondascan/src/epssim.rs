//! Strict fake of the two HDS CANEPS adjustment procedures for `SimEcu::with_eps`: STENDLEARN (steering end position
//! learning) and EPSSTANGCLR (steering angle sensor value clear). Nothing here was observed on a car; the rules are the
//! decompiled HDS procedure transcribed into ECU behaviour:
//!
//! - STENDLEARN start is `31 01 48 F7` with seven option bytes `FF 11 11 11 11 11 11`, extended session only, engine
//!   running (`ZNE` >= 500 rpm), no DTCs; stop is `31 02 48 F7` with no options and is required before another start.
//!   The three flags in DID 0x480A byte 21 appear in HDS's order: `ZEL_LEARNING_R` (0x02), `ZEL_LEARNING_L` (0x01),
//!   `ZWL_STATUS` (0x40). `wait_s` is the gap between consecutive flags (0 completes all three at once); `fail_stage`
//!   leaves the selected flag (0 = R, 1 = L, 2 = ZWL) and the later ones clear so a timeout path can be exercised.
//! - EPSSTANGCLR prep is `31 01 48 FB` with no options in the default session. HDS accepts either the positive reply or
//!   NRC 0x22 (internal status 212); `prep_reply_nrc = Some(0x22)` exercises that accepted-NRC path. The write is
//!   exactly `2E 48 FA 01 00 00` after prep, engine off and no DTCs, requires the positive `6E 48 FA` acknowledgement,
//!   and `write_reply_nrc = Some(0x72)` exercises HDS's internal-219 failure mapping. There is no stop and no readable
//!   learned-value field; `cleared` records the state for tests only.
use std::time::Instant;

const RID_LEARN: u16 = 0x48F7;
const RID_ANGLE_CLEAR_PREP: u16 = 0x48FB;
const DID_ANGLE_CLEAR: u16 = 0x48FA;
const LEARN_OPTIONS: [u8; 7] = [0xFF, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11];
const FLAGS: [u8; 3] = [0x02, 0x01, 0x40];

pub struct EpsSim {
    /// Seconds between consecutive learning flags; 0 makes all three ready at once.
    pub wait_s: f64,
    /// 0/1/2: that learning stage never becomes 1 (and later stages stay 0).
    pub fail_stage: Option<usize>,
    /// Some(nrc): the EPSSTANGCLR prep replies with that NRC. `0x22` is the code HDS accepts (status 212).
    pub prep_reply_nrc: Option<u8>,
    /// Some(nrc): the 0x2E write replies with that NRC (e.g. `0x72` for HDS internal status 219).
    pub write_reply_nrc: Option<u8>,
    /// Test-visible result of `2E 48 FA 01 00 00`.
    pub cleared: bool,
    /// Whether the current EPSSTANGCLR prep was accepted (positive or accepted NRC 0x22).
    pub prep_seen: bool,
    learned: u8,
    started: Option<Instant>,
}

impl EpsSim {
    pub fn new(wait_s: f64) -> EpsSim {
        EpsSim {
            wait_s,
            fail_stage: None,
            prep_reply_nrc: None,
            write_reply_nrc: None,
            cleared: false,
            prep_seen: false,
            learned: 0,
            started: None,
        }
    }

    fn advance(&mut self) {
        let Some(t) = self.started else { return };
        let elapsed = t.elapsed().as_secs_f64();
        for (i, flag) in FLAGS.iter().enumerate() {
            if self.fail_stage == Some(i) {
                break;
            }
            if elapsed >= self.wait_s * (i + 1) as f64 {
                self.learned |= *flag;
            }
        }
    }

    /// The current DID 0x480A byte 21 learning bits.
    pub fn state(&mut self) -> u8 {
        self.advance();
        self.learned
    }

    /// Test setup: seed the byte-21 learning bits (e.g. 0x02 when a flag already reads 1 before the learn).
    pub fn set_learned(&mut self, bits: u8) {
        self.learned = bits;
    }

    /// A RoutineControl request: (reply bytes) or the negative response code.
    pub fn routine(&mut self, req: &[u8], extended: bool, zne_raw: Option<u8>, has_fault: bool) -> Result<Vec<u8>, u8> {
        if req.len() < 4 {
            return Err(0x13);
        }
        let control = req[1];
        let rid = (req[2] as u16) << 8 | req[3] as u16;
        match rid {
            RID_LEARN => {
                if !extended {
                    return Err(0x7F);
                }
                match control {
                    0x01 => {
                        if req.len() != 4 + LEARN_OPTIONS.len() || req[4..] != LEARN_OPTIONS {
                            return Err(0x13);
                        }
                        if has_fault {
                            return Err(0x22);
                        }
                        if u32::from(zne_raw.unwrap_or(0)) * 40 < 500 {
                            return Err(0x22);
                        }
                        if self.started.is_some() {
                            return Err(0x24);
                        }
                        self.started = Some(Instant::now());
                        self.learned = 0;
                        Ok(vec![0x71, 0x01, 0x48, 0xF7])
                    }
                    0x02 => {
                        if req.len() != 4 {
                            return Err(0x13); // HDS sends the stop with no options
                        }
                        if self.started.is_none() {
                            return Err(0x24);
                        }
                        self.advance();
                        self.started = None;
                        Ok(vec![0x71, 0x02, 0x48, 0xF7])
                    }
                    _ => Err(0x12),
                }
            }
            RID_ANGLE_CLEAR_PREP => match control {
                0x01 => {
                    if req.len() != 4 {
                        return Err(0x13);
                    }
                    if let Some(nrc) = self.prep_reply_nrc {
                        self.prep_seen = nrc == 0x22;
                        return Err(nrc);
                    }
                    if has_fault || zne_raw != Some(0) {
                        self.prep_seen = true; // HDS treats NRC 0x22 from the prep as acceptable and sends the write
                        return Err(0x22);
                    }
                    self.prep_seen = true;
                    Ok(vec![0x71, 0x01, 0x48, 0xFB])
                }
                _ => Err(0x12), // HDS sends only the start in EPSSTANGCLR; no stop/status/other control
            },
            _ => Err(0x31),
        }
    }

    /// A WriteDataByIdentifier request: the positive reply bytes or a negative response code.
    pub fn write_did(&mut self, req: &[u8], zne_raw: Option<u8>, has_fault: bool) -> Result<Vec<u8>, u8> {
        if req.len() < 3 || req[0] != 0x2E {
            return Err(0x13);
        }
        let did = (req[1] as u16) << 8 | req[2] as u16;
        if did != DID_ANGLE_CLEAR {
            return Err(0x31);
        }
        if req.len() != 6 {
            return Err(0x13);
        }
        if req[3..] != [0x01, 0x00, 0x00] {
            return Err(0x31);
        }
        if !self.prep_seen {
            return Err(0x24); // the HDS procedure sends the prep routine before the write
        }
        if has_fault || zne_raw != Some(0) {
            return Err(0x22);
        }
        if let Some(nrc) = self.write_reply_nrc {
            return Err(nrc);
        }
        self.cleared = true;
        self.prep_seen = false;
        Ok(vec![0x6E, 0x48, 0xFA])
    }
}
