//! Strict offline simulator for the Honda IMM3 immobilizer unit (DIAG-H module 0xD8). Test/bench only: no car or
//! adapter is opened here. It implements the fixed frames in `immobi.rs` at the wire level, with the unit's order
//! rules (comms, unlocked seed/key before a learning mode, key count 0..6, ignition-key learning, partial sets on
//! an interrupted mode) and the reply byte shape that `immobi::reply_value` / `seed_from_reply` decode.
//!
//! The reply byte layout is INFERRED: the simulator is what pins our decoder until a real HDS capture settles it.
//! The seed/key rules use `seedkey::calc_key_immobi_08` (type 6); the 01-07MY type 4 path is refused because its wire
//! frame is not decoded. A type 3 seed value 1 means "already unlocked" (as `immobirun::unlock` reads it).
use crate::diagh::{self, DiagHError, DiagHLink};
use crate::immobi::{self, Command, MODULE};
use crate::seedkey;
use std::collections::VecDeque;

/// A learning mode the unit can be in (command sub-bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// `D8 05 01 31 F1`, TXPCD code learning (rewrite).
    Rewrite,
    /// `D8 05 01 33 EF`, initial learning (all keys lost; clears the table first).
    Initial,
    /// `D8 05 01 40 E2`, additional learning (add one key).
    Additional,
}

impl Mode {
    fn command(self) -> Command {
        match self {
            Mode::Rewrite => Command::LearningRewrite,
            Mode::Initial => Command::InitialLearning,
            Mode::Additional => Command::LearningAdditional,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImmobiSim {
    pub model: &'static str,
    /// Working status returned while no learning mode is active.
    pub status: u8,
    /// Raw key-type value from `D8 05 01 03` (3/4 = TYPE2, else TYPE1).
    pub type_raw: u8,
    /// Registered transponder ids (0..=6). The reply value is `len + 1`.
    pub keys: Vec<u8>,
    /// Configured seed kind (3, 4 or 6) and seed value for `D8 05 01 A1`.
    pub seed_kind: u16,
    pub seed: u32,
    /// Count required for Rewrite/Initial before `ignition_on_same()` completes the mode; Additional derives
    /// old keys + 1. `None` means the simulator refuses mode commands that need it.
    pub expected_count: Option<u8>,
    pub unlocked: bool,
    pub seed_sent: Option<u32>,
    pub mode: Option<Mode>,
    pub bad_keys: u32,
    pub max_bad_keys: u32,
    pub locked_out: bool,
    pub last_learned: Vec<u8>,
    /// Force `SendKey` to be rejected (test the one-attempt/no-retry rule without changing the real key math).
    pub reject_key: bool,
    /// Drop the next `WorkingStatus` reply (lost frame after learning); the flag clears itself.
    pub drop_status_once: bool,
    pub drop_next_tx: bool,
    tx: VecDeque<Vec<u8>>,
    keys_before_mode: Vec<u8>,
}

impl ImmobiSim {
    pub fn new(status: u8, keys: &[u8], type_raw: u8) -> ImmobiSim {
        ImmobiSim {
            model: "imm3-sim",
            status,
            type_raw,
            keys: keys.to_vec(),
            seed_kind: 6,
            seed: 0x1234_8001,
            expected_count: None,
            unlocked: false,
            seed_sent: None,
            mode: None,
            bad_keys: 0,
            max_bad_keys: 3,
            locked_out: false,
            last_learned: Vec::new(),
            reject_key: false,
            drop_status_once: false,
            drop_next_tx: false,
            tx: VecDeque::new(),
            keys_before_mode: Vec::new(),
        }
    }

    pub fn with_seed(mut self, kind: u16, seed: u32) -> Self {
        self.seed_kind = kind;
        self.seed = seed;
        self
    }

    pub fn with_expected_count(mut self, n: u8) -> Self {
        self.expected_count = Some(n);
        self
    }

    pub fn with_max_bad_keys(mut self, n: u32) -> Self {
        self.max_bad_keys = n;
        self
    }

    fn queue(&mut self, cmd: Command, data: &[u8]) {
        let mut body = vec![cmd.data()[0], cmd.data()[1]];
        body.extend_from_slice(data);
        let msg = diagh::build(MODULE, &body).expect("sim reply length fits");
        self.tx.push_back(msg);
    }

    fn reply_value(&mut self, cmd: Command, value: u8) {
        self.queue(cmd, &[value]);
    }

    fn reply_seed(&mut self, kind: u16, seed: u32) {
        let mut p = vec![kind as u8, (kind >> 8) as u8];
        match kind {
            3 => p.push(seed as u8),
            4 => p.extend_from_slice(&((seed & 0xffff) as u16).to_be_bytes()),
            6 => p.extend_from_slice(&seed.to_be_bytes()),
            _ => {}
        }
        self.queue(Command::Seed, &p);
    }

    fn status_now(&self) -> u8 {
        if self.mode.is_some() {
            // The unit reports a registration/special status while learning (49..54: F-1..F-6);
            // never "normal" until the mode completes.
            49
        } else {
            self.status
        }
    }

    /// Ignition ON with transponder `id`. In a learning mode the key is learned (Additional keeps old keys;
    /// Rewrite/Initial were cleared at mode entry); outside a mode it only records that the car saw a key.
    /// Fails when the mode's expected count is already reached, a key repeats, or more than 6 would be stored.
    pub fn ignition_on_with_key(&mut self, id: u8) -> Result<(), String> {
        if self.mode.is_none() {
            return Ok(());
        }
        if self.keys.contains(&id) || self.last_learned.contains(&id) {
            return Err(format!("transponder {id:#04x} is already registered"));
        }
        if self.keys.len() >= 6 {
            return Err("6 keys are already registered".into());
        }
        if let Some(n) = self.expected_count {
            if self.keys.len() >= n as usize {
                return Err(format!("learning already has its expected {n} key(s)"));
            }
        }
        self.keys.push(id);
        self.last_learned.push(id);
        Ok(())
    }

    /// Ignition ON without changing the key. Once the expected count is registered this completes the learning
    /// mode and makes the unit normal; before that it fails, like the unit's timeout/wrong-key path.
    pub fn ignition_on_same(&mut self) -> Result<(), String> {
        let Some(mode) = self.mode else { return Ok(()) };
        let want = match mode {
            Mode::Additional => (self.keys_before_mode.len() + 1) as u8,
            Mode::Rewrite | Mode::Initial => self.expected_count.ok_or("simulator has no expected count")?,
        };
        if self.keys.len() != want as usize {
            return Err(format!(
                "learning has {} key(s), expected {want}: mode stays active (partial set)",
                self.keys.len()
            ));
        }
        self.mode = None;
        self.status = 1;
        self.unlocked = false;
        self.seed_sent = None;
        self.expected_count = None;
        Ok(())
    }

    /// Drop the next queued reply (simulates a lost frame / link drop).
    pub fn drop_next_reply(&mut self) {
        self.drop_next_tx = true;
    }

    fn handle(&mut self, message: &[u8]) -> Result<(), DiagHError> {
        let (command, data) = diagh::parse(message)?;
        if command != MODULE {
            // Other modules (0xDA Smart Entry, 0xD9 RC starter) are ignored by the immobilizer unit.
            return Ok(());
        }
        // Stop communication is HDS's row-17 stop `D8 04 0F 15` (`diagh::profile(17)`): data is the single byte 0F.
        if data == [0x0F] {
            return Ok(());
        }
        if data.first() != Some(&0x01) {
            return Err(DiagHError::Error(format!("sim: unexpected immobilizer service {data:02X?}")));
        }
        match data.get(1).copied() {
            Some(0x00) => {
                if data.len() != 2 {
                    return Err(DiagHError::Error("sim: keep-awake has extra bytes".into()));
                }
                Ok(())
            }
            Some(0x01) => {
                if data.len() != 2 {
                    return Err(DiagHError::Error("sim: working-status has extra bytes".into()));
                }
                if self.drop_status_once {
                    self.drop_status_once = false;
                    return Ok(());
                }
                let v = self.status_now();
                self.reply_value(Command::WorkingStatus, v);
                Ok(())
            }
            Some(0x02) => {
                if data.len() != 2 {
                    return Err(DiagHError::Error("sim: key-count has extra bytes".into()));
                }
                let raw = (self.keys.len() + 1) as u8;
                self.reply_value(Command::NumKeys, raw);
                Ok(())
            }
            Some(0x03) => {
                if data.len() != 2 {
                    return Err(DiagHError::Error("sim: key-type has extra bytes".into()));
                }
                let v = self.type_raw;
                self.reply_value(Command::KeyType, v);
                Ok(())
            }
            Some(0xA1) => {
                if data.len() != 2 {
                    return Err(DiagHError::Error("sim: seed has extra bytes".into()));
                }
                if self.locked_out {
                    self.reply_seed(3, 15);
                    return Ok(());
                }
                let (kind, seed) = (self.seed_kind, self.seed);
                if !matches!(kind, 3 | 4 | 6) {
                    return Err(DiagHError::Error("sim: seed_kind must be 3, 4 or 6".into()));
                }
                if kind == 3 && seed == 1 {
                    // Type 3 seed 1 is the HDS "already unlocked" answer: the runner sends no SetKey for it.
                    self.seed_sent = None;
                    self.unlocked = true;
                } else {
                    self.seed_sent = Some(seed);
                }
                self.reply_seed(kind, seed);
                Ok(())
            }
            Some(0xA3) => {
                if data.len() != 6 {
                    return Err(DiagHError::Error("sim: send-key must be 01 A3 k0 k1 k2 k3".into()));
                }
                if self.locked_out {
                    self.reply_value(Command::SendKey([0; 4]), 1);
                    return Ok(());
                }
                let Some(seed) = self.seed_sent else {
                    self.reply_value(Command::SendKey([0; 4]), 1);
                    return Ok(());
                };
                let got = [data[2], data[3], data[4], data[5]];
                let ok = !self.reject_key && match self.seed_kind {
                    6 => seedkey::calc_key_immobi_08(seed).is_some_and(|k| k == got),
                    _ => false, // type 3 uses the no-key branch; type 4 SetKey wire frame is not decoded
                };
                if ok {
                    self.unlocked = true;
                    self.seed_sent = None;
                    self.bad_keys = 0;
                    self.reply_value(Command::SendKey([0; 4]), 0);
                } else {
                    self.bad_keys += 1;
                    if self.bad_keys >= self.max_bad_keys {
                        self.locked_out = true;
                    }
                    self.seed_sent = None;
                    self.reply_value(Command::SendKey([0; 4]), 1);
                }
                Ok(())
            }
            Some(0x40) | Some(0x31) | Some(0x33) => {
                if data.len() != 2 {
                    return Err(DiagHError::Error("sim: learning-mode has extra bytes".into()));
                }
                let mode = match data[1] {
                    0x40 => Mode::Additional,
                    0x31 => Mode::Rewrite,
                    0x33 => Mode::Initial,
                    _ => unreachable!(),
                };
                let cmd = mode.command();
                if !self.unlocked {
                    self.reply_value(cmd, 1);
                    return Ok(());
                }
                if self.mode.is_some() {
                    self.reply_value(cmd, 2); // already in a mode
                    return Ok(());
                }
                match mode {
                    Mode::Additional => {
                        if self.keys.is_empty() || self.keys.len() >= 6 {
                            self.reply_value(cmd, 3);
                            return Ok(());
                        }
                    }
                    Mode::Rewrite => {
                        if self.keys.is_empty() {
                            self.reply_value(cmd, 3);
                            return Ok(());
                        }
                        if self.expected_count.is_none() {
                            self.reply_value(cmd, 3);
                            return Ok(());
                        }
                    }
                    Mode::Initial => {
                        if self.expected_count.is_none() {
                            self.reply_value(cmd, 3);
                            return Ok(());
                        }
                    }
                }
                self.keys_before_mode = self.keys.clone();
                self.last_learned.clear();
                if matches!(mode, Mode::Rewrite | Mode::Initial) {
                    self.keys.clear();
                }
                self.mode = Some(mode);
                self.reply_value(cmd, 0);
                Ok(())
            }
            Some(0x35) => {
                if data.len() != 2 {
                    return Err(DiagHError::Error("sim: cancel has extra bytes".into()));
                }
                if !self.unlocked {
                    self.reply_value(Command::Cancel, 1);
                    return Ok(());
                }
                // Cancellation leaves learned-so-far keys in place; it only ends the mode.
                self.mode = None;
                self.unlocked = false;
                self.seed_sent = None;
                self.reply_value(Command::Cancel, 0);
                Ok(())
            }
            Some(other) => Err(DiagHError::Error(format!("sim: unknown immobilizer subcommand 0x{other:02X}"))),
            None => Err(DiagHError::Error("sim: empty immobilizer frame".into())),
        }
    }
}

impl DiagHLink for ImmobiSim {
    fn send(&mut self, message: &[u8]) -> Result<(), DiagHError> {
        // A wrong module address or a frame not addressed to 0xD8 is ignored, but a bad DIAG-H frame is rejected.
        if message.len() < 3 {
            return Err(DiagHError::Error("sim: incomplete frame".into()));
        }
        if message[0] == immobi::MODULE && message[1] as usize != message.len() {
            return Err(DiagHError::Error("sim: length byte does not match message".into()));
        }
        if message.iter().fold(0u32, |a, b| a + *b as u32) & 0xFF != 0 {
            return Err(DiagHError::Error("sim: bad DIAG-H checksum".into()));
        }
        if message[0] == immobi::MODULE {
            self.handle(message)?;
        }
        Ok(())
    }

    fn recv(&mut self, _timeout: f64) -> Result<Option<Vec<u8>>, DiagHError> {
        if self.drop_next_tx {
            self.drop_next_tx = false;
            self.tx.clear();
            return Ok(None);
        }
        Ok(self.tx.pop_front())
    }
}

use std::{cell::RefCell, rc::Rc};

/// Concrete in-memory transport shared with the simulated ignition prompts.
/// No caller-supplied link or adapter can forward the simulated frames.
pub struct SharedSim {
    pub sim: Rc<RefCell<ImmobiSim>>,
    pub sent: Rc<RefCell<Vec<Vec<u8>>>>,
}

impl DiagHLink for SharedSim {
    fn send(&mut self, m: &[u8]) -> Result<(), DiagHError> {
        self.sent.borrow_mut().push(m.to_vec());
        self.sim.borrow_mut().send(m)
    }
    fn recv(&mut self, timeout: f64) -> Result<Option<Vec<u8>>, DiagHError> {
        self.sim.borrow_mut().recv(timeout)
    }
}
