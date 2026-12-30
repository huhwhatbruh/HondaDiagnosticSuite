//! Read-only probe: what makes the 2015 Accord's ABS (0x28), EPS (0x30) and TPMS (0x26) answer on the DLC?
//!
//! README.md "ABS and EPS": physical 3E 00 / 10 03 / 22 4000 to them is silent, only 0x0E, 0x53 and 0x60 answer. This runs the
//! untried steps in order (the first is HDS's own all-ECU wakeup, `test.dll` FUN_10001432) and, after each, re-asks every address 0x00-0xFF (3E 00 on its own id) and listens passively, so any change
//! shows. Car on, engine running. Only requests inside the read-only allowlist are sent: 3E 00/80, 10 01/10 03 (default / extended
//! session — 10 01 undoes step 3's 10 03 before the DID reads), 22 <DID> (here C000/C010 to the gateways, 4000/4800/6000 to the
//! modules). Physical DID reads go through `adapter.link()` and `UdsClient`, so multi-frame replies are reassembled and flow control
//! is sent; `RawCanAdapter::broadcast` only collects single frames.
//!
//!   abs-probe gd101-j2534 [--extended-timing] [--log FILE]       (adapter spec as for `hondascan -a`)
use crate::honda::{rx_id, tx_id, FUNCTIONAL_ID, OBD_FUNCTIONAL_ID};
use crate::transport::can::{CanFrame, CaptureLog};
use crate::transport::isotp::DiagLink;
use crate::transport::{open_adapter, Adapter};
use crate::uds::{nrc_name, UdsClient, UdsError};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const TARGETS: [(u32, &str); 3] = [(0x28, "ABS/VSA"), (0x30, "EPS"), (0x26, "TPMS")];
pub const GATEWAYS: [u32; 2] = [0xEF, 0xEE];
const ALLOWED: [&[u8]; 9] = [
    &[0x3E, 0x00],
    &[0x3E, 0x80],
    &[0x10, 0x01],
    &[0x10, 0x03],
    &[0x22, 0xC0, 0x00],
    &[0x22, 0xC0, 0x10],
    &[0x22, 0x40, 0x00],
    &[0x22, 0x48, 0x00],
    &[0x22, 0x60, 0x00],
];

const STEP4_DID_RETRIES: u32 = 2;
const STEP4_WAKE: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timing {
    Standard,
    Extended,
}

impl Timing {
    // HDS test.dll FUN_10007358 and FUN_1001327a: use the longer ISO15765
    // first-response setting. Raw wake/sweep windows already exceed 350 ms.
    // UDS pending and ISO-TP consecutive-frame timers remain independent.
    fn physical(self, standard: f64) -> f64 {
        match self {
            Self::Standard => standard,
            Self::Extended => 1.75,
        }
    }
}

/// What a physical request got back, through the ISO-TP link (multi-frame replies reassembled).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOutcome {
    /// The complete positive response, e.g. `62 48 00 <data...>`.
    Positive(Vec<u8>),
    /// A negative response `7F <sid> <nrc>`.
    Negative(u8),
    /// No response within the timeout.
    Silent,
    /// The adapter or ISO-TP layer failed (not an ECU refusal or silence).
    Error(String),
}

impl ReadOutcome {
    pub fn report(&self) -> String {
        match self {
            ReadOutcome::Positive(rsp) => {
                let first: Vec<String> = rsp.iter().take(8).map(|b| format!("{b:02X}")).collect();
                let more = if rsp.len() > 8 { " ..." } else { "" };
                format!("ANSWERED ({} bytes: {}{})", rsp.len(), first.join(" "), more)
            }
            ReadOutcome::Negative(nrc) => {
                let name = nrc_name(*nrc);
                if name.is_empty() { format!("NRC 0x{nrc:02X}") } else { format!("NRC 0x{nrc:02X} ({name})") }
            }
            ReadOutcome::Silent => "silent".into(),
            ReadOutcome::Error(e) => format!("error: {e}"),
        }
    }
}

fn allow(payload: &[u8]) -> Result<(), String> {
    if ALLOWED.contains(&payload) {
        Ok(())
    } else {
        let hex: String = payload.iter().map(|b| format!("{b:02x}")).collect();
        Err(format!("payload {hex} is not on the probe allowlist"))
    }
}

pub struct Probe {
    adapter: Arc<dyn Adapter>,
    pub baseline: BTreeSet<u32>,
}

impl Probe {
    pub fn new(adapter: Arc<dyn Adapter>) -> Probe {
        Probe { adapter, baseline: BTreeSet::new() }
    }

    /// Ask on `tx` and collect the single-frame answers on `rxs`. A payload off the allowlist is refused before anything is sent.
    pub fn ask(&self, tx: u32, rxs: &[u32], payload: &[u8], timeout: f64) -> Result<BTreeMap<u32, Option<f64>>, String> {
        allow(payload)?;
        self.adapter.broadcast(tx, rxs, payload, timeout).map_err(|e| e.to_string())
    }

    /// Send one physical request through `adapter.link(tx, rx)` and read the complete ISO-TP response. A payload off the
    /// allowlist is refused before a link is made or anything is sent.
    pub fn read(&self, tx: u32, rx: u32, payload: &[u8], timeout: f64) -> Result<ReadOutcome, String> {
        allow(payload)?;
        let link: Box<dyn DiagLink> = self.adapter.link(tx, rx);
        let mut client = UdsClient::new(link);
        client.retries = 0; // one probe request, no hidden retry
        match client.request(payload, Some(timeout), Some(0)) {
            Ok(rsp) => Ok(ReadOutcome::Positive(rsp)),
            Err(UdsError::Negative { nrc, .. }) => Ok(ReadOutcome::Negative(nrc)),
            Err(UdsError::NoResponse(_)) => Ok(ReadOutcome::Silent),
            Err(e) => Ok(ReadOutcome::Error(e.to_string())),
        }
    }

    /// Physical `22 <DID>` read on `tx`/`rx`, with the probe's allowlist checked before sending. Single attempt (no retry).
    pub fn read_did(&self, tx: u32, rx: u32, did: u16, timeout: f64) -> Result<ReadOutcome, String> {
        let payload = [0x22, (did >> 8) as u8, did as u8];
        self.read(tx, rx, &payload, timeout)
    }

    /// Wake all, restore the physical default session, then refresh S3 before each DID attempt.
    /// The wake and session requests are best effort, but link failures must surface immediately.
    /// Report each DID attempt separately and retry only silence.
    pub fn read_did_woken(&self, tx: u32, rx: u32, did: u16, timeout: f64, max_attempts: u32) -> Result<Vec<ReadOutcome>, String> {
        self.read_woken(tx, rx, did, timeout, max_attempts, Timing::Standard)
    }

    fn read_woken(&self, tx: u32, rx: u32, did: u16, timeout: f64, max_attempts: u32, timing: Timing) -> Result<Vec<ReadOutcome>, String> {
        let payload = [0x22, (did >> 8) as u8, did as u8];
        allow(&payload)?;
        allow(&[0x3E, 0x00])?;
        allow(&[0x10, 0x01])?;
        let all: Vec<u32> = (0..256).map(rx_id).collect();
        self.ask(FUNCTIONAL_ID, &all, &[0x3E, 0x00], STEP4_WAKE)?;
        let link: Box<dyn DiagLink> = self.adapter.link(tx, rx);
        let mut client = UdsClient::new(link);
        client.retries = 0;
        let wake = |client: &mut UdsClient, req: &[u8]| match client.request(req, Some(timing.physical(0.5)), Some(0)) {
            Ok(_) | Err(UdsError::Negative { .. } | UdsError::NoResponse(_)) => Ok(()),
            Err(e) => Err(format!("wake request {req:02X?} on {tx:08X}: {e}")),
        };
        wake(&mut client, &[0x10, 0x01])?;
        let mut out = Vec::new();
        for _ in 0..max_attempts.max(1) {
            wake(&mut client, &[0x3E, 0x00])?;
            let got = match client.request(&payload, Some(timeout), Some(0)) {
                Ok(rsp) => ReadOutcome::Positive(rsp),
                Err(UdsError::Negative { nrc, .. }) => ReadOutcome::Negative(nrc),
                Err(UdsError::NoResponse(_)) => ReadOutcome::Silent,
                Err(e) => ReadOutcome::Error(e.to_string()),
            };
            let again = got == ReadOutcome::Silent;
            out.push(got);
            if !again {
                break;
            }
        }
        Ok(out)
    }

    /// Addresses answering 3E 00 on their own id.
    pub fn sweep(&self, timeout: f64) -> Result<BTreeSet<u32>, String> {
        let pairs: Vec<(u32, u32)> = (0..256).map(|x| (tx_id(x), rx_id(x))).collect();
        Ok(self.adapter.probe(&pairs, &[0x3E, 0x00], timeout).map_err(|e| e.to_string())?.into_iter().map(|rx| rx & 0xFF).collect())
    }

    pub fn listen(&self, seconds: f64) -> BTreeMap<u32, u32> {
        let mut seen = BTreeMap::new();
        let Some(bus) = self.adapter.bus() else { return seen };
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        while let Some(f) = bus.recv(end.saturating_duration_since(Instant::now()).as_secs_f64()) {
            *seen.entry(f.can_id).or_insert(0) += 1;
        }
        seen
    }

    fn report(&self, out: &mut dyn Write, step: &str) -> Result<BTreeSet<u32>, String> {
        let now = self.sweep(1.0)?;
        let new: Vec<&u32> = now.iter().filter(|x| !self.baseline.contains(x)).collect();
        let hex = |v: &mut dyn Iterator<Item = &u32>| v.map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ");
        let _ = writeln!(out, "  -> answering: {}   new: {}", hex(&mut now.iter()), if new.is_empty() { "none".to_string() } else { hex(&mut new.iter().copied()) });
        for (t, name) in TARGETS {
            if now.contains(&t) && !self.baseline.contains(&t) {
                let _ = writeln!(out, "  *** {name} 0x{t:02X} ANSWERS after: {step}");
            }
        }
        Ok(now)
    }
}

pub fn run(spec: &str, log: Option<&str>, out: &mut dyn Write) -> Result<i32, String> {
    Timing::Standard.run(spec, log, out)
}

pub fn run_with_adapter(adapter: Arc<dyn Adapter>, out: &mut dyn Write) -> Result<i32, String> {
    Timing::Standard.run_with_adapter(adapter, out)
}

impl Timing {
    pub fn run(self, spec: &str, log: Option<&str>, out: &mut dyn Write) -> Result<i32, String> {
        let log = match log {
            Some(p) => Some(Arc::new(CaptureLog::at(std::path::Path::new(p)).map_err(|e| e.to_string())?)),
            None => None,
        };
        let adapter = open_adapter(spec, log).map_err(|e| e.to_string())?;
        self.run_with_adapter(adapter, out)
    }

    pub fn run_with_adapter(self, adapter: Arc<dyn Adapter>, out: &mut dyn Write) -> Result<i32, String> {
        let mut p = Probe::new(adapter.clone());
        let r = steps(&mut p, &adapter, self, out);
        adapter.close();
        r
    }
}

fn steps(p: &mut Probe, adapter: &Arc<dyn Adapter>, timing: Timing, out: &mut dyn Write) -> Result<i32, String> {
    let did_timeout = timing.physical(1.0);
    let seconds = format!("{did_timeout:?}");
    if timing == Timing::Extended {
        writeln!(out, "Extended timing: {seconds} s for the first physical response in steps 2 and 4.").map_err(|e| e.to_string())?;
    }
    let hexs = |s: &BTreeSet<u32>| s.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ");
    let _ = writeln!(out, "0. baseline sweep (3E 00 on each address)");
    p.baseline = p.sweep(1.0)?;
    let _ = writeln!(out, "  answering: {}", hexs(&p.baseline));
    if p.baseline.is_empty() {
        let _ = writeln!(out, "  nothing answers: car off or adapter not connected. Stop.");
        return Ok(1);
    }
    let bus = adapter.bus().ok_or("this adapter has no raw CAN bus")?;
    let _ = writeln!(out, "1a. HDS's all-ECU wakeup: functional 3E 00 on {FUNCTIONAL_ID:08X}, every 18DAF1xx answer collected, then sweep");
    let all: Vec<u32> = (0..256).map(rx_id).collect();
    let got = p.ask(FUNCTIONAL_ID, &all, &[0x3E, 0x00], 1.0)?;
    let _ = writeln!(out, "  answered: {}", if got.is_empty() { "none".to_string() } else { got.keys().map(|rx| format!("{:02X}", rx & 0xFF)).collect::<Vec<_>>().join(" ") });
    p.report(out, &format!("3E 00 on {FUNCTIONAL_ID:08X}"))?;
    for (fid, name) in [(FUNCTIONAL_ID, "HDS functional"), (OBD_FUNCTIONAL_ID, "OBD functional")] {
        let _ = writeln!(out, "1. functional 3E 80 x10 on {fid:08X} ({name}), 0.3 s apart, then sweep");
        for _ in 0..10 {
            bus.send(&CanFrame::new(fid, vec![2, 0x3E, 0x80, 0x55, 0x55, 0x55, 0x55, 0x55])).map_err(|e| e.to_string())?;
            std::thread::sleep(Duration::from_millis(300));
        }
        p.report(out, &format!("3E 80 on {fid:08X}"))?;
    }
    let _ = writeln!(out, "2. 22 C000 / 22 C010 to the gateways 0xEF / 0xEE (their own ids)");
    for g in GATEWAYS {
        for did in [0xC000u16, 0xC010] {
            let got = p.read_did(tx_id(g), rx_id(g), did, timing.physical(0.5))?;
            let _ = writeln!(out, "  0x{g:02X} 22 {did:04X}: {}", got.report());
        }
    }
    p.report(out, "gateway reads")?;
    for (fid, name) in [(FUNCTIONAL_ID, "HDS functional"), (OBD_FUNCTIONAL_ID, "OBD functional")] {
        let _ = writeln!(out, "3. functional 10 03 on {fid:08X} ({name}), then sweep");
        let all: Vec<u32> = (0..256).map(rx_id).collect();
        let got = p.ask(fid, &all, &[0x10, 0x03], 1.0)?;
        let _ = writeln!(out, "  answered: {}", if got.is_empty() { "none".to_string() } else { got.keys().map(|rx| format!("{:02X}", rx & 0xFF)).collect::<Vec<_>>().join(" ") });
        p.report(out, &format!("10 03 on {fid:08X}"))?;
    }
    let max_attempts = STEP4_DID_RETRIES + 1;
    let _ = writeln!(
        out,
        "4. physical reads of the target DIDs: first functional 10 01 on {FUNCTIONAL_ID:08X} and {OBD_FUNCTIONAL_ID:08X} (default session after step 3's 10 03), then per target functional 3E 00 on {FUNCTIONAL_ID:08X}, physical 10 01 once and 3E 00 before each 22 <DID> attempt (up to {max_attempts} attempts, {seconds} s timeout per 22; only silent retried, NRC/error not retried)"
    );
    for fid in [FUNCTIONAL_ID, OBD_FUNCTIONAL_ID] {
        let got = p.ask(fid, &all, &[0x10, 0x01], 1.0)?;
        let _ = writeln!(out, "  10 01 on {fid:08X} answered: {}", if got.is_empty() { "none".to_string() } else { got.keys().map(|rx| format!("{:02X}", rx & 0xFF)).collect::<Vec<_>>().join(" ") });
    }
    for (t, did) in [(0x28u32, 0x4000u16), (0x30, 0x4800), (0x26, 0x6000)] {
        let attempts = p.read_woken(tx_id(t), rx_id(t), did, did_timeout, max_attempts, timing)?;
        let Some(last) = attempts.last() else { continue };
        let name = TARGETS.iter().find(|x| x.0 == t).map_or("", |x| x.1);
        let _ = writeln!(out, "  0x{t:02X} ({name}) 22 {did:04X}: {} [attempt {} of {max_attempts}, {seconds} s timeout]", last.report(), attempts.len());
        if attempts.len() > 1 {
            let all_attempts: Vec<String> = attempts.iter().map(|a| a.report()).collect();
            let _ = writeln!(out, "    all attempts: {}", all_attempts.join(", "));
        }
    }
    let _ = writeln!(out, "5. passive listen, 5 s");
    let seen = p.listen(5.0);
    let _ = writeln!(out, "  frames: {}", if seen.is_empty() { "none".to_string() } else { seen.iter().map(|(i, n)| format!("{i:08X} x{n}")).collect::<Vec<_>>().join(", ") });
    Ok(0)
}
