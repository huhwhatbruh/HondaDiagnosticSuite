//! Start Clutch Feedback Learn, offline only. ATM.umf ATFT.CANCVTMenu (300–305)
//! checks PBFBSS. EAT_SOL_TST.umf CVT_SCFL.TestMode (0x19a08, 10206–10300)
//! checks PCLNMODE and runs the sequence below. The runner accepts only the
//! dedicated simulation. It is deliberately absent from the production WRITES.
//!
//! CM.RoutineControl (1079–1120) maps (1, 0x1145, -1) to method 0x131,
//! zero option bytes. CM.EndComms (5085) terminates comms, with no explicit
//! diagnostic session change or stop in this procedure. Each run is one attempt.
//! On failure HDS offers a P/key cycle and retry (sub_19935). Never restart
//! automatically, even when a positive start reply was lost.

use crate::hexfmt::hex;
use crate::honda::HondaCan;
use crate::ident::vin_of;
use crate::scflsim::ScflSim;
use crate::uds::UdsError;
use crate::write::{OldValue, Proof, ReadBack, Write, WritePolicy};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const ROUTINE_ID: u16 = 0x1145;
pub const START_REQ: [u8; 4] = [0x31, 1, 0x11, 0x45];
pub const STATUS: u16 = 0x2340;
const STORED: ReadBack = ReadBack { did: STATUS, offset: 23, mask: 0x40, success: &[0x40], error: &[], error_offset: None };

/// Describes the one start request. The two-stage proof and live conditions
/// require ScflRun, so this spec must not be given to the generic write runner.
pub fn write_spec() -> Write {
    Write {
        system: "CANCVT",
        key: "start_clutch_feedback_learn",
        name: "Start Clutch Feedback Learn",
        start: &START_REQ,
        stop: None,
        monitor: None,
        session: None,
        end_session: false,
        old: OldValue { did: STATUS, offset: 23, len: 1, label: "PBFBSS" },
        old_allowed: &[],
        proof: Proof::Did(STORED),
        check_dtcs: true,
        vin_system: Some("CANFI"),
        wait_s: 1.0,
        poll_ms: 100,
        timeout_s: 200.0,
        conditions: &[],
        source: "EAT_SOL_TST.umf CVT_SCFL.TestMode (0x19a08), sub_194f2, sub_19246",
        read_back: "PCLNMODE 32 then 130, PBFBSS after ignition cycle",
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub neutral: Duration,
    pub shift_d: Duration,
    pub drive: Duration,
    pub restart: Duration,
    pub poll: Duration,
    pub shift_poll: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        // sub_194f2 has no delay. Pace its reads at 100 ms. The separate
        // cvt_scfl_74_18.$CODE loop waits 0x30d40 even after seeing D.
        Self {
            neutral: Duration::from_micros(0x3dfd240),
            shift_d: Duration::from_micros(0x55d4a80),
            drive: Duration::from_micros(0xbebc200),
            restart: Duration::from_micros(0xf4240),
            poll: Duration::from_millis(100),
            shift_poll: Duration::from_micros(0x30d40),
        }
    }
}

// sub_19246 switches on PCLNERR minus one. The first line of each English
// HDS explanation is CVCFB_16_01_03_CVT$A through CVCFB_26_01_03_CVT$A.
pub const ERRORS: &[(u8, &str)] = &[
    (1, "The ATF temperature is too low."),
    (3, "The engine speed is too low."),
    (4, "The engine speed is too high."),
    (5, "The throttle pedal was pressed."),
    (10, "The vehicle has moved."),
    (11, "The foot brake signal was interrupted."),
    (20, "The engine coolant temperature is too high."),
    (21, "The gear ratio was incorrect for learning."),
    (26, "The N position signal was interrupted."),
    (32, "A DTC of PGM-FI or CVT exists."),
    (37, "The D position signal was interrupted."),
];

pub fn pclnerr_text(code: u8) -> &'static str {
    ERRORS.iter().find(|(c, _)| *c == code).map_or("Learning was interrupted by one of the causes below.", |(_, text)| text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    Conditions,
    Relearn,
    Neutral,
    Drive,
    Park,
    Store,
    IgnitionOff,
    Restart,
}

impl Prompt {
    /// Condensed from CVCFB_03, _04, _05, _10, _13 and _15. Drive is an
    /// instruction only. ATPD, not an Enter key, advances the second step.
    pub fn text(self) -> &'static str {
        match self {
            Self::Conditions => "Confirm idle learn complete, IMA charge above 50%, steady idle and MAP, accelerator released, electrical loads off, hood open and fan cooling the radiator. Hold the brake.",
            Self::Relearn => "Learning is already completed. Do you want to learn again?",
            Self::Neutral => "Keep the brake pedal pressed. Shift to N and confirm to start learning.",
            Self::Drive => "Keep the brake pedal pressed. Shift to D within 90 seconds.",
            Self::Park => "Shift to P.",
            Self::Store => "Learning finished correctly. Press [ENTER] to store the learning value in the EEPROM.",
            Self::IgnitionOff => "Turn the ignition off.",
            Self::Restart => "Turn the ignition on and start the engine.",
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Refused(String),
    Exchange(UdsError),
    Declined(Prompt),
    Cancelled,
    Timeout(Prompt),
    Interrupted { step: Prompt, code: u8 },
}

impl From<UdsError> for Error {
    fn from(e: UdsError) -> Self {
        Self::Exchange(e)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(s) => f.write_str(s),
            Self::Exchange(e) => write!(f, "{e}"),
            Self::Declined(p) => write!(f, "Declined {p:?}"),
            Self::Cancelled => f.write_str("Learning cancelled"),
            Self::Timeout(p) => write!(f, "{p:?} timed out"),
            Self::Interrupted { step, code } => write!(f, "{step:?} PCLNERR {code}: {}", pclnerr_text(*code)),
        }
    }
}
impl std::error::Error for Error {}

fn require(ok: bool, message: &str) -> Result<(), Error> {
    if ok {
        Ok(())
    } else {
        Err(Error::Refused(message.into()))
    }
}

fn check_log(hc: &HondaCan) -> Result<(), Error> {
    require(hc.capture.as_ref().is_some_and(|log| log.is_attached() && !log.capped()), "An active, uncapped frame log is required")
}

fn check_cancel(cancel: &dyn Fn() -> bool) -> Result<(), Error> {
    if cancel() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn wait(duration: Duration, cancel: &dyn Fn() -> bool) -> Result<(), Error> {
    let start = Instant::now();
    loop {
        check_cancel(cancel)?;
        let remaining = duration.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Ok(());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
}

pub struct ScflRun {
    pub address: u32,
    pub vin_address: Option<u32>,
    pub relearn: bool,
    pub timing: Timing,
}

impl ScflRun {
    pub fn new(address: u32) -> Self {
        Self { address, vin_address: None, relearn: false, timing: Timing::default() }
    }

    // can_packets: all three CANCVT packets carry exactly 36 data bytes.
    fn read(&self, hc: &mut HondaCan, did: u16) -> Result<[u8; 36], Error> {
        let data = hc.client(self.address).read_did(did)?;
        check_log(hc)?;
        data.try_into().map_err(|d: Vec<u8>| Error::Refused(format!("DID {did:04X} returned {} bytes, expected 36", d.len())))
    }

    fn check_conditions(&self, hc: &mut HondaCan, gear: u8) -> Result<(), Error> {
        // EAT_COMMON_00.EngineStart (8456) tests NEW >= 0x493e0
        // (rpm x 1000). sub_195fe accepts both endpoints. VehicleStop
        // (8393) uses index 11 > 0x186a0, whose scale is unconfirmed.
        // Enforce the stricter stationary screen condition, raw VSP zero.
        let engine = self.read(hc, 0x2301)?;
        require(u16::from_be_bytes([engine[7], engine[8]]) >= 300, "Engine must be running")?;
        require((120..=145).contains(&engine[20]), "Coolant must be 80–105 °C")?;
        require(engine[4] == 0, "Vehicle must be stationary")?;
        // GetFootBrakeOn, GetShiftToN/P (8491, 8545, 8568), can_signal_parts.
        let switches = self.read(hc, 0x2321)?;
        require(switches[25] & 0x40 != 0, "Hold the brake pedal")?;
        require(switches[5] & 0xf0 == gear, if gear == 0x80 { "Shift to P" } else { "Shift to N" })
    }

    fn check_dtcs(&self, hc: &mut HondaCan, address: u32) -> Result<(), Error> {
        // CM.ChkDtc/ChkTempDtc (5677/5642) read the current system.
        // CVCFB_25_01_03 names both systems. Check both explicitly, as
        // in WriteRun excluding only self-tests that have yet to run.
        let (_, records) = hc.client(address).read_dtcs(0xff)?;
        let codes: Vec<_> = records.into_iter().filter(|d| d.kind() != "incomplete").map(|d| d.code).collect();
        require(codes.is_empty(), &format!("ECU {address:02X} has DTCs {}", codes.join(", ")))
    }

    fn poll(&self, hc: &mut HondaCan, step: Prompt, cancel: &dyn Fn() -> bool) -> Result<(), Error> {
        let (target, limit) = match step {
            Prompt::Neutral => (32, self.timing.neutral),
            Prompt::Drive => (130, self.timing.drive),
            _ => unreachable!(),
        };
        let timer = Instant::now();
        loop {
            check_cancel(cancel)?;
            if timer.elapsed() > limit {
                return Err(Error::Timeout(step));
            }
            let status = self.read(hc, STATUS)?;
            if timer.elapsed() > limit {
                return Err(Error::Timeout(step));
            }
            match status[24] {
                n if n == target => return Ok(()),
                // HDS reads PCLNERR again. Keep the error from the same
                // packet as mode 132 so it cannot change between reads.
                132 => return Err(Error::Interrupted { step, code: status[26] }),
                _ => wait(self.timing.poll.min(limit.saturating_sub(timer.elapsed())), cancel)?,
            }
        }
    }

    pub fn run(
        &self,
        sim: &mut ScflSim,
        vin: &str,
        confirm: bool,
        mut prompt: impl FnMut(Prompt) -> bool,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Value, Error> {
        let hc = sim.scanner();
        let begin = Instant::now();
        let mut ask = |p| {
            check_cancel(cancel)?;
            if !prompt(p) {
                return Err(Error::Declined(p));
            }
            check_cancel(cancel)
        };
        require(confirm, "Learning requires confirmation")?;
        require(!hc.functional, "A physical target is required")?;
        check_log(hc)?;
        check_cancel(cancel)?;
        let vin = vin.trim().to_ascii_uppercase();
        require(!vin.is_empty(), "A VIN is required")?;
        let source = self.vin_address.unwrap_or(self.address);
        let reported = vin_of(&hc.client(source).read_did(0xf190)?);
        require(reported.as_deref() == Some(&vin), "VIN mismatch")?;
        self.check_dtcs(hc, self.address)?;
        if source != self.address {
            self.check_dtcs(hc, source)?;
        }
        require(self.read(hc, 0x2321)?[5] & 0xf0 == 0x80, "Shift to P")?;
        ask(Prompt::Conditions)?;
        let old = self.read(hc, STATUS)?;
        hc.note(&format!("SCFL old 2340 {}", hex(&old)));
        check_log(hc)?;
        let learned = STORED.reads(&old) == Some(true);
        if learned {
            let declined = if self.relearn {
                match ask(Prompt::Relearn) {
                    Ok(()) => false,
                    Err(Error::Declined(_)) => true,
                    Err(e) => return Err(e),
                }
            } else {
                true
            };
            if declined {
                return Ok(json!({"ok": false, "stored": false, "stage": "already_learned", "already_learned": true,
                    "old_raw": hex(&old), "pbfbss_before": true, "simulated": true, "message": "Learning is already completed."}));
            }
        }
        self.check_conditions(hc, 0x80)?;
        ask(Prompt::Neutral)?;
        self.check_conditions(hc, 0x20)?;
        check_cancel(cancel)?;
        check_log(hc)?;

        let client = hc.client(self.address);
        client.routine = Some(WritePolicy::single(write_spec()));
        let reply = client.routine_control(&START_REQ);
        client.routine = None;
        require(reply? == [0x71, 1, 0x11, 0x45], "Unexpected SCFL start response")?;
        check_log(hc)?;
        self.poll(hc, Prompt::Neutral, cancel)?;
        let d_timer = Instant::now();
        ask(Prompt::Drive)?;
        loop {
            check_cancel(cancel)?;
            if d_timer.elapsed() > self.timing.shift_d {
                return Err(Error::Timeout(Prompt::Drive));
            }
            let d = self.read(hc, 0x2321)?[5] & 0xf0 == 0x10;
            wait(self.timing.shift_poll, cancel)?;
            if d {
                break;
            }
        }
        self.poll(hc, Prompt::Drive, cancel)?;
        ask(Prompt::Park)?;
        require(self.read(hc, 0x2321)?[5] & 0xf0 == 0x80, "Shift to P")?;
        ask(Prompt::Store)?;
        // CM.IgnMonitor -> IgnCheck (4596) watches communication disappear
        // and return. The fake exposes actual power transitions. Never
        // infer ignition off from a transport timeout or an Enter key.
        ask(Prompt::IgnitionOff)?;
        require(!sim.ignition_on(), "Ignition still on")?;
        ask(Prompt::Restart)?;
        require(sim.ignition_on(), "Ignition still off")?;
        let hc = sim.scanner();
        let engine = self.read(hc, 0x2301)?;
        require(u16::from_be_bytes([engine[7], engine[8]]) >= 300, "Engine did not restart")?;
        wait(self.timing.restart, cancel)?;
        let new = self.read(hc, STATUS)?;
        let stored = STORED.reads(&new) == Some(true);
        hc.note(&format!("SCFL read-back 2340 {}", hex(&new)));
        check_log(hc)?;
        Ok(json!({
            "ok": stored, "stored": stored, "stage": "read_back", "simulated": true,
            "old_raw": hex(&old), "new_raw": hex(&new), "already_learned": learned,
            "pbfbss_before": learned, "pbfbss_after": stored, "pclnmode_before_store": 130,
            "pclnmode": new[24], "pclnerr": new[26], "elapsed_s": begin.elapsed().as_secs_f64(),
            "message": if stored { "Storing the learning value completed successfully." } else { "Storing the learning value has failed. Please do the Start Clutch Feedback Learn all over again." }
        }))
    }
}
