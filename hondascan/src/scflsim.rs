//! Strict, simulated CANCVT and PCM for the offline SCFL runner. The packet
//! layouts are from can_signal_parts, not recordings. Poll counts, ECU-side
//! interlocks and EEPROM commit timing are simulated, unconfirmed on a vehicle.

use crate::db::Database;
use crate::honda::{rx_id, tx_id, HondaCan};
use crate::scfl::{PromptHandler, ScflError, ScflOutcome, ScflPrompt, ScflRunner};
use crate::transport::can::{CaptureLog, VirtualBus};
use crate::transport::isotp::{DiagLink, IsoTpLink};
use crate::transport::RawCanAdapter;
use crate::uds::UdsClient;
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::JoinHandle;

pub const PCM: u32 = 0x10;
pub const CVT: u32 = 0x1e;
pub const VIN: &str = "JHMZE2000DA000000";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shifter {
    P,
    R,
    N,
    D,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Neutral,
    WaitD,
    Drive,
    Done,
    Failed(u8),
}

pub struct Model {
    pub gear: Shifter,
    pub brake: bool,
    pub speed: u8,
    pub rpm: u16,
    pub coolant_c: i16,
    pub accelerator: bool,
    pub cvt_dtcs: Vec<[u8; 4]>,
    pub pcm_dtcs: Vec<[u8; 4]>,
    pub learned: bool,
    pub fail_commit: bool,
    pub lose_start_reply: bool,
    pub reject_readback: bool,
    pub bad_vin: bool,
    pub fail_next_poll: Option<u8>,
    pub progress_polls: usize,
    pub requests: Vec<(u32, Vec<u8>)>,
    pub forbidden: Vec<Vec<u8>>,
    state: State,
    powered: bool,
    pending_store: bool,
    polls: usize,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            gear: Shifter::P,
            brake: true,
            speed: 0,
            rpm: 750,
            coolant_c: 90,
            accelerator: false,
            cvt_dtcs: vec![],
            pcm_dtcs: vec![],
            learned: false,
            fail_commit: false,
            lose_start_reply: false,
            reject_readback: false,
            bad_vin: false,
            fail_next_poll: None,
            progress_polls: 2,
            requests: vec![],
            forbidden: vec![],
            state: State::Idle,
            powered: true,
            pending_store: false,
            polls: 0,
        }
    }
}

impl Model {
    pub fn ignition_off(&mut self) {
        if self.powered {
            self.pending_store = self.state == State::Done && self.gear == Shifter::P;
            self.state = State::Idle;
            self.powered = false;
            self.rpm = 0;
        }
    }

    pub fn restart(&mut self) {
        if !self.powered {
            if self.pending_store {
                self.learned = !self.fail_commit;
            }
            self.pending_store = false;
            self.powered = true;
            self.rpm = 750;
        }
    }

    /// The operator actions in the successful simulated example.
    pub fn respond(&mut self, prompt: ScflPrompt) -> bool {
        match prompt {
            ScflPrompt::ShiftN | ScflPrompt::ShiftNAndConfirm => self.gear = Shifter::N,
            ScflPrompt::ShiftDReady => self.gear = Shifter::D,
            ScflPrompt::ShiftP => self.gear = Shifter::P,
            ScflPrompt::IgnitionOff => self.ignition_off(),
            ScflPrompt::IgnitionOnAndStartEngine => self.restart(),
            ScflPrompt::Conditions => return !self.accelerator,
            _ => {}
        }
        true
    }

    fn fault(&self) -> Option<u8> {
        if self.speed != 0 {
            return Some(10);
        }
        if !self.brake {
            return Some(11);
        }
        if self.accelerator {
            return Some(5);
        }
        if self.rpm < 300 {
            return Some(3);
        }
        if self.coolant_c > 105 {
            return Some(20);
        }
        if self.cvt_dtcs.iter().chain(&self.pcm_dtcs).any(|r| r[3] & 0xaf != 0) {
            return Some(32);
        }
        match self.state {
            State::Neutral if self.gear != Shifter::N => Some(26),
            State::Drive if self.gear != Shifter::D => Some(37),
            _ => None,
        }
    }

    fn advance(&mut self, did: u16) {
        if !matches!(self.state, State::Neutral | State::WaitD | State::Drive) {
            return;
        }
        if let Some(code) = self.fail_next_poll.take().or_else(|| self.fault()) {
            self.state = State::Failed(code);
        } else if self.state == State::WaitD && self.gear == Shifter::D {
            self.state = State::Drive;
            self.polls = 0;
        } else if did == 0x2340 {
            self.polls += 1;
            if self.polls >= self.progress_polls {
                self.state = match self.state {
                    State::Neutral => State::WaitD,
                    State::Drive => State::Done,
                    other => other,
                };
            }
        }
    }

    fn packet(&mut self, did: u16) -> Option<[u8; 36]> {
        self.advance(did);
        let mut data = [0; 36];
        match did {
            0x2301 | 0x2311 => {
                data[4] = self.speed;
                data[7..9].copy_from_slice(&self.rpm.to_be_bytes());
                data[20] = u8::try_from(self.coolant_c.checked_add(40)?).ok()?;
            }
            0x2321 | 0x2331 => {
                data[5] = match self.gear {
                    Shifter::P => 0x80,
                    Shifter::R => 0x40,
                    Shifter::N => 0x20,
                    Shifter::D => 0x10,
                };
                data[25] = if self.brake { 0x40 } else { 0 };
            }
            0x2340 => {
                if self.reject_readback {
                    return None;
                }
                data[23] = if self.learned { 0x52 } else { 0x12 };
                data[24] = match self.state {
                    State::Idle => 0,
                    State::Neutral => 1,
                    State::WaitD | State::Drive => 32,
                    State::Done => 130,
                    State::Failed(code) => {
                        data[26] = code;
                        132
                    }
                };
            }
            _ => return None,
        }
        Some(data)
    }

    fn reply(&mut self, addr: u32, req: &[u8]) -> Option<Vec<u8>> {
        self.requests.push((addr, req.to_vec()));
        if !self.powered {
            return None;
        }
        let mut reply = vec![];
        match (addr, req) {
            (PCM, [0x22, 0xf1, 0x90]) => {
                reply.extend([0x62, 0xf1, 0x90]);
                if self.bad_vin {
                    reply.extend(b"SHORT");
                } else {
                    reply.extend(VIN.as_bytes());
                }
            }
            (CVT, [0x22, hi, lo]) => {
                let Some(data) = self.packet(u16::from_be_bytes([*hi, *lo])) else {
                    return Some(vec![0x7f, 0x22, 0x31]);
                };
                reply.extend([0x62, *hi, *lo]);
                reply.extend(data);
            }
            (_, [0x22, ..]) => return Some(vec![0x7f, 0x22, 0x31]),
            (_, [0x19, 2, mask]) => {
                reply.extend([0x59, 2, 0xff]);
                let dtcs = if addr == CVT { &self.cvt_dtcs } else { &self.pcm_dtcs };
                for record in dtcs.iter().filter(|r| r[3] & mask != 0) {
                    reply.extend(record);
                }
            }
            (CVT, [0x31, 1, 0x11, 0x45]) => {
                if self.state != State::Idle || self.gear != Shifter::N || self.coolant_c < 80 || self.fault().is_some() {
                    return Some(vec![0x7f, 0x31, 0x22]);
                }
                self.state = State::Neutral;
                self.polls = 0;
                if self.lose_start_reply {
                    return None;
                }
                reply.extend([0x71, 1, 0x11, 0x45]);
            }
            (_, [sid, ..]) => {
                self.forbidden.push(req.to_vec());
                reply.extend([0x7f, *sid, 0x31]);
            }
            _ => return None,
        }
        Some(reply)
    }
}

/// Owns the scanner and its two physical ISO-TP endpoints. The adapter cannot
/// be replaced by a hardware adapter through the public API.
pub struct ScflSim {
    hc: HondaCan,
    pub model: Arc<Mutex<Model>>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl ScflSim {
    pub fn new(db: Arc<Database>, log: Option<Arc<CaptureLog>>) -> Self {
        let bus = VirtualBus::new();
        let adapter = Arc::new(RawCanAdapter::new(Arc::new(bus.endpoint(log.clone())), "SCFL simulation"));
        let mut hc = HondaCan::new(adapter, db, false);
        hc.capture = log;
        let model = Arc::new(Mutex::new(Model::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = vec![];
        for addr in [PCM, CVT] {
            let mut link = IsoTpLink::new(Arc::new(bus.endpoint(None)), rx_id(addr), tx_id(addr));
            let model = model.clone();
            let stop = stop.clone();
            threads.push(std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Ok(Some(req)) = link.recv(0.02) else { continue };
                    let reply = model.lock().unwrap().reply(addr, &req);
                    if let Some(data) = reply {
                        let _ = link.send(&data);
                    }
                }
            }));
        }
        Self { hc, model, stop, threads }
    }

    pub fn scanner(&mut self) -> &mut HondaCan {
        &mut self.hc
    }
    pub fn client(&mut self, address: u32) -> &mut UdsClient {
        self.hc.client(address)
    }
    /// Run one `ScflRunner` attempt against this simulated car (the only backend the tests use).
    pub fn run(&mut self, runner: &mut ScflRunner, vin: &str, prompt: &mut dyn PromptHandler, cancel: &dyn Fn() -> bool) -> Result<ScflOutcome, ScflError> {
        runner.run(&mut self.hc, vin, prompt, cancel)
    }
}

impl Drop for ScflSim {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for h in self.threads.drain(..) {
            let _ = h.join();
        }
    }
}

/// Run the complete simulated procedure with HDS time limits and capture.
pub fn demo(db: Arc<Database>, log: Arc<CaptureLog>) -> Result<Value, String> {
    let mut sim = ScflSim::new(db, Some(log));
    let model = sim.model.clone();
    let mut run = ScflRunner::new(CVT);
    run.vin_address = Some(PCM);
    run.confirm = true;
    let mut handler = |_hc: &mut HondaCan, p: ScflPrompt| {
        let mut m = model.lock().unwrap();
        m.respond(p)
    };
    let out = sim.run(&mut run, VIN, &mut handler, &|| false).map_err(|e| e.to_string())?;
    Ok(out.to_json())
}
