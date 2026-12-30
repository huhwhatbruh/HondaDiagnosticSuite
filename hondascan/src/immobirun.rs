//! IMM3 immobilizer/key runner (`IMMOB3_app` 3rd/4th system, DIAG-H module 0xD8): VIN gate from the PCM `22 F1 90`,
//! old-value reads (`WorkingStatus`, `NumKeys`, `KeyType`), security seed/key (`UnlockImmobi`, one attempt, never
//! retried), HDS's learning-mode command and ignition/key prompt order, final status/count checks, frame log and
//! audit/pending trail.
//!
//! STATUS: offline only. Built against the decompiled HDS app and the strict `immobisim` fake; nothing here has been
//! sent to a car. The reply byte layouts for status/count/type and the seed type word are INFERRED and marked in
//! `immobi.rs`; a real-car capture can change them.
//!
//! Policy gates: confirm + a ticked confirmation (CLI `--yes`), the supplied VIN matched against the PCM's F190 before
//! any DIAG-H traffic, an owner-supplied password/PCM code (required input; HDS's local password check is not
//! implemented in this build, so the code is accepted as entered and labelled in the audit), HDS's status/key-count
//! conditions, old values stored first, every DIAG-H frame written to the frame log, and an audit attempt + pending
//! record written before the first DIAG-H frame and cleared on every exit path.
use crate::audit;
use crate::diagh::{self, DiagHError, DiagHLink};
use crate::hexfmt::{hex, hex_spaced_upper};
use crate::immobi::{self, Command};
use crate::seedkey;
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The PCM VIN DID the gate reads (`WriteRun`'s `VIN_DID`).
pub const VIN_DID: u16 = 0xF190;
/// DIAG-H reply wait: row 17 T4/T5 are 30/30 ms; 0.5 s is generous for the serial cable and immediate in the sim.
pub const REPLY_TIMEOUT_S: f64 = 0.5;
const WAKE_REPLY_S: f64 = 0.03;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImmobiKey {
    SysCheck,
    NumKeys,
    KeyType,
    AddKey,
    RewriteKeys,
    AllKeysLost,
}

impl ImmobiKey {
    pub fn id(self) -> &'static str {
        match self {
            ImmobiKey::SysCheck => "immobi_sys_check",
            ImmobiKey::NumKeys => "immobi_num_keys",
            ImmobiKey::KeyType => "immobi_key_type",
            ImmobiKey::AddKey => "immobi_add_key",
            ImmobiKey::RewriteKeys => "immobi_rewrite_keys",
            ImmobiKey::AllKeysLost => "immobi_all_keys_lost",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ImmobiKey::SysCheck => "System Check",
            ImmobiKey::NumKeys => "Number of Keys",
            ImmobiKey::KeyType => "Key Type",
            ImmobiKey::AddKey => "Add 1 Key",
            ImmobiKey::RewriteKeys => "Rewrite Keys",
            ImmobiKey::AllKeysLost => "All Keys Lost",
        }
    }

    pub fn hds_source(self) -> &'static str {
        match self {
            ImmobiKey::SysCheck => "IMMOB_3.SystemCheck 0x3f10",
            ImmobiKey::NumKeys => "IMMOB_3.NumKeys 0x26f3",
            ImmobiKey::KeyType => "IMMOB_3.KeyType 0x2518",
            ImmobiKey::AddKey => "KEYS.Add1Key 0x675d",
            ImmobiKey::RewriteKeys => "KEYS.RewriteKeys 0x6cc2",
            ImmobiKey::AllKeysLost => "KEYS.AllKeysLost 0x6a9b",
        }
    }

    pub fn read_only(self) -> bool {
        matches!(self, ImmobiKey::SysCheck | ImmobiKey::NumKeys | ImmobiKey::KeyType)
    }

    pub fn mode(self) -> Option<Command> {
        match self {
            ImmobiKey::AddKey => Some(Command::LearningAdditional),
            ImmobiKey::RewriteKeys => Some(Command::LearningRewrite),
            ImmobiKey::AllKeysLost => Some(Command::InitialLearning),
            _ => None,
        }
    }

    pub fn needs_count(self) -> bool {
        matches!(self, ImmobiKey::RewriteKeys | ImmobiKey::AllKeysLost)
    }

    pub fn allowed_status(self) -> &'static [u8] {
        match self {
            ImmobiKey::AddKey | ImmobiKey::RewriteKeys => &[1],
            ImmobiKey::AllKeysLost => &[1, 2, 4],
            _ => &[],
        }
    }

    pub fn all() -> [ImmobiKey; 6] {
        [ImmobiKey::SysCheck, ImmobiKey::NumKeys, ImmobiKey::KeyType, ImmobiKey::AddKey, ImmobiKey::RewriteKeys, ImmobiKey::AllKeysLost]
    }
}

/// Accept the full key (`immobi_add_key`) or the short form (`add_key`).
pub fn key_by_id(s: &str) -> Option<ImmobiKey> {
    let norm = s.trim().to_ascii_lowercase();
    ImmobiKey::all().into_iter().find(|k| {
        let id = k.id();
        norm == id || Some(norm.as_str()) == id.strip_prefix("immobi_")
    })
}

/// One prompt the runner shows the person; HDS's physical ignition/key steps are represented, not skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    TurnOff { why: &'static str, timeout_s: u32 },
    TurnOn { key: KeyPrompt, why: &'static str, timeout_s: u32 },
    ImmLightOff { timeout_s: u32 },
    Info(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPrompt {
    Original,
    New,
    Same,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptAnswer {
    Ok,
    No,
    Cancel,
}

/// Sleep/ask seam: the CLI waits and reads Enter; tests record waits/prompts and drive the simulator's ignition.
pub trait Prompter {
    fn wait(&mut self, seconds: u32) -> Result<(), String>;
    fn ask(&mut self, prompt: Prompt) -> Result<PromptAnswer, String>;
}

#[derive(Debug, Clone)]
pub struct Request {
    pub key: ImmobiKey,
    pub vin: String,
    pub confirm: bool,
    pub code: Option<String>,
    pub num_keys: Option<u8>,
    pub audit_root: Option<PathBuf>,
    pub frame_log: Option<PathBuf>,
    /// True when the link is the offline `ImmobiSim` (CLI `--port sim`), so the result note does not claim nothing was sent.
    pub sim: bool,
}

impl Request {
    pub fn new(key: ImmobiKey) -> Request {
        Request { key, vin: String::new(), confirm: false, code: None, num_keys: None, audit_root: None, frame_log: None, sim: false }
    }
}

struct Log {
    file: Option<std::fs::File>,
}

impl Log {
    fn open(path: Option<&Path>, required: bool) -> Result<Log, String> {
        match path {
            Some(p) => {
                if let Some(dir) = p.parent() {
                    if !dir.as_os_str().is_empty() {
                        std::fs::create_dir_all(dir).map_err(|e| format!("could not create the log directory {}: {e}", dir.display()))?;
                    }
                }
                let f = OpenOptions::new().create(true).append(true).open(p).map_err(|e| format!("could not open the frame log {}: {e}", p.display()))?;
                Ok(Log { file: Some(f) })
            }
            None if required => Err("a write needs a frame log (--log FILE): every DIAG-H frame must be recorded".into()),
            None => Ok(Log { file: None }),
        }
    }

    fn line(&mut self, direction: &str, bytes: &[u8]) -> Result<(), String> {
        if let Some(f) = self.file.as_mut() {
            writeln!(f, "DIAGH {direction} {}", hex(bytes)).and_then(|_| f.flush())
                .map_err(|e| format!("immobilizer frame log failed: {e}"))?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Ctx {
    old: Option<Value>,
    new: Option<Value>,
    mode_sent: bool,
    opened: bool,
}

struct PendingHook<'a> {
    root: &'a Path,
    pending: &'a mut Value,
}

impl PendingHook<'_> {
    fn save_old(&mut self, old: &Value) -> Result<(), String> {
        self.pending["old"] = old.clone();
        audit::write_pending(self.root, self.pending).map_err(|e| format!("the pending record could not be updated with the old values: {e}"))
    }
}

fn d_err(e: DiagHError) -> String {
    e.to_string()
}

fn send<L: DiagHLink>(link: &mut L, log: &mut Log, message: &[u8]) -> Result<(), String> {
    log.line("TX", message)?;
    link.send(message).map_err(d_err)
}

fn recv<L: DiagHLink>(link: &mut L, log: &mut Log, timeout: f64) -> Result<Option<Vec<u8>>, String> {
    let r = link.recv(timeout).map_err(d_err)?;
    if let Some(m) = r.as_ref() {
        log.line("RX", m)?;
    }
    Ok(r)
}

/// `[ESTABLISH]`: HDS row 17 wake (`FE 04 B1 4D`) then keep-awake (`D8 05 01 00 22`), every byte logged.
fn establish<L: DiagHLink>(link: &mut L, log: &mut Log) -> Result<(), String> {
    let p = diagh::profile(17).ok_or("DIAG-H row 17 is missing")?;
    for m in diagh::split(p.wake).map_err(d_err)? {
        send(link, log, &m)?;
        if let Some(r) = recv(link, log, WAKE_REPLY_S)? {
            diagh::parse(&r).map_err(d_err)?;
        }
    }
    send(link, log, p.keep_awake)?;
    if let Some(r) = recv(link, log, WAKE_REPLY_S)? {
        diagh::parse(&r).map_err(d_err)?;
    }
    Ok(())
}

fn stop_comms<L: DiagHLink>(link: &mut L, log: &mut Log) -> Result<(), String> {
    if let Some(p) = diagh::profile(17) {
        if !p.stop.is_empty() {
            send(link, log, p.stop)?;
            recv(link, log, WAKE_REPLY_S)?;
            return Ok(());
        }
    }
    Err("missing immobilizer stop definition".into())
}

fn exchange<L: DiagHLink>(link: &mut L, log: &mut Log, cmd: Command) -> Result<(u8, Vec<u8>), String> {
    let frame = cmd.frame().map_err(d_err)?;
    send(link, log, &frame)?;
    match recv(link, log, REPLY_TIMEOUT_S)? {
        None => Err(format!("no reply to immobilizer command 0x{:02X}", cmd.data()[1])),
        Some(r) => {
            let (module, data) = diagh::parse(&r).map_err(d_err)?;
            if module != immobi::MODULE {
                return Err(format!("DIAG-H reply came from module 0x{module:02X}, not the immobilizer 0x{:02X}", immobi::MODULE));
            }
            Ok((module, data))
        }
    }
}

fn ask_u8<L: DiagHLink>(link: &mut L, log: &mut Log, cmd: Command) -> Result<u8, String> {
    let (_c, data) = exchange(link, log, cmd)?;
    immobi::reply_value(cmd, &data).map_err(d_err)
}

fn ask_ok<L: DiagHLink>(link: &mut L, log: &mut Log, cmd: Command) -> Result<(), String> {
    let (_c, data) = exchange(link, log, cmd)?;
    immobi::reply_ok(cmd, &data).map_err(d_err)
}

fn ask(prompter: &mut dyn Prompter, prompt: Prompt) -> Result<(), String> {
    match prompter.ask(prompt.clone())? {
        PromptAnswer::Ok => Ok(()),
        PromptAnswer::No => Err(format!("answered no to: {prompt:?}")),
        PromptAnswer::Cancel => Err("cancelled".into()),
    }
}

fn off(p: &mut dyn Prompter, why: &'static str) -> Result<(), String> {
    ask(p, Prompt::TurnOff { why, timeout_s: 17 })
}

fn on(p: &mut dyn Prompter, key: KeyPrompt, why: &'static str) -> Result<(), String> {
    ask(p, Prompt::TurnOn { key, why, timeout_s: 20 })
}

fn read_status<L: DiagHLink>(link: &mut L, log: &mut Log, p: &mut dyn Prompter) -> Result<u8, String> {
    p.wait(4)?;
    ask_u8(link, log, Command::WorkingStatus)
}

fn read_keys_raw<L: DiagHLink>(link: &mut L, log: &mut Log, p: &mut dyn Prompter) -> Result<u8, String> {
    p.wait(4)?;
    ask_u8(link, log, Command::NumKeys)
}

fn read_key_type_raw<L: DiagHLink>(link: &mut L, log: &mut Log, p: &mut dyn Prompter) -> Result<u8, String> {
    p.wait(4)?;
    ask_u8(link, log, Command::KeyType)
}

/// `UnlockImmobi` (0x24e3): one seed request, key only for the 08MY+ type 6 (or the type 3 "already unlocked"
/// values); type 4 is refused because its `SetKey` frame is not decoded. Never retries a rejected key.
fn unlock<L: DiagHLink>(link: &mut L, log: &mut Log, p: &mut dyn Prompter) -> Result<(), String> {
    p.wait(2)?;
    let (_c, data) = exchange(link, log, Command::Seed)?;
    let seed = immobi::seed_from_reply(&data).map_err(d_err)?;
    match seed.kind {
        3 => match seed.seed {
            1 => Ok(()),
            15 => Err("Immobi Seed request failed (type 3 seed 15)".into()),
            other => Err(format!("type 3 seed {other} is not the unlocked value (1) or failure (15); refusing")),
        },
        4 => Err("01-07MY type 4 immobilizer seed: SetKey wire frame is not decoded; refusing rather than guessing".into()),
        6 => {
            let key = seedkey::calc_key_immobi_08(seed.seed)
                .ok_or_else(|| format!("CalcImm08Key has no row for seed {:#010x}", seed.seed))?;
            let sent = Command::SendKey(key);
            ask_ok(link, log, sent).map_err(|e| format!("immobilizer rejected the security key (not retried): {e}"))
        }
        other => Err(format!("seed reply type {other} is not defined")),
    }
}

fn read_only_body<L: DiagHLink>(key: ImmobiKey, link: &mut L, log: &mut Log, p: &mut dyn Prompter, ctx: &mut Ctx) -> Result<Value, String> {
    establish(link, log)?;
    ctx.opened = true;
    let out = match key {
        ImmobiKey::SysCheck => {
            let v = read_status(link, log, p)?;
            json!({"key": key.id(), "status": v, "status_text": immobi::status_text(v)})
        }
        ImmobiKey::NumKeys => {
            let raw = read_keys_raw(link, log, p)?;
            json!({"key": key.id(), "keys_raw": raw, "keys": immobi::keys_from_raw(raw)})
        }
        ImmobiKey::KeyType => {
            let raw = read_key_type_raw(link, log, p)?;
            json!({"key": key.id(), "key_type_raw": raw, "key_type": immobi::key_type(raw)})
        }
        _ => unreachable!(),
    };
    Ok(out)
}

fn write_body<L: DiagHLink>(
    req: &Request,
    link: &mut L,
    log: &mut Log,
    p: &mut dyn Prompter,
    ctx: &mut Ctx,
    old_hook: &mut PendingHook,
) -> Result<Value, String> {
    let key = req.key;
    let count = match req.num_keys {
        Some(n) if (1..=6).contains(&n) => n,
        Some(n) => return Err(format!("key count must be 1..6, got {n}")),
        None if key.needs_count() => return Err(format!("{} needs the number of keys to register (1..6)", key.id())),
        None => 0,
    };
    let code = req.code.as_deref().map(str::trim).unwrap_or("");
    if code.len() < 4 {
        return Err("this function needs the owner's Honda password/PCM code (at least 4 characters)".into());
    }

    establish(link, log)?;
    ctx.opened = true;
    let status = read_status(link, log, p)?;
    let keys_raw = read_keys_raw(link, log, p)?;
    let type_raw = read_key_type_raw(link, log, p)?;
    let old_keys = immobi::keys_from_raw(keys_raw);
    let old = json!({
        "status": status,
        "status_text": immobi::status_text(status),
        "keys_raw": keys_raw,
        "keys": old_keys,
        "key_type_raw": type_raw,
        "key_type": immobi::key_type(type_raw),
    });
    old_hook.save_old(&old)?;
    ctx.old = Some(old);

    if !key.allowed_status().contains(&status) {
        return Err(format!(
            "working status is {status} ({}), not {} for {}",
            immobi::status_text(status),
            if key == ImmobiKey::AllKeysLost { "1, 2 or 4" } else { "1" },
            key.label()
        ));
    }
    match key {
        ImmobiKey::AddKey => match old_keys {
            Some(n) if (1..=5).contains(&n) => {}
            Some(n) => return Err(format!("Add 1 Key needs 1..5 registered keys (raw 2..6); this unit has {n} (raw {keys_raw})")),
            None => return Err(format!("Add 1 Key: no original key registered (raw {keys_raw}); use All Keys Lost instead")),
        },
        ImmobiKey::RewriteKeys => match old_keys {
            Some(0) | None => return Err(format!("Rewrite Keys needs an original key (raw {keys_raw}); none is registered")),
            Some(_) => {}
        },
        ImmobiKey::AllKeysLost => {}
        _ => unreachable!(),
    }

    if key != ImmobiKey::AllKeysLost {
        off(p, "turn the ignition OFF, then ON with the ORIGINAL key")?;
        on(p, KeyPrompt::Original, "turn the ignition ON with the ORIGINAL key")?;
        establish(link, log)?;
        let status2 = read_status(link, log, p)?;
        if status2 != 1 {
            return Err(format!("working status after the original-key cycle is {status2} ({}), expected 1", immobi::status_text(status2)));
        }
    }

    unlock(link, log, p)?;
    let mode = key.mode().ok_or("write function has no learning mode")?;
    p.wait(2)?;
    ctx.mode_sent = true;
    ask_ok(link, log, mode)?;

    let expected;
    match key {
        ImmobiKey::AddKey => {
            expected = old_keys.ok_or("Add 1 Key had no old key count")? + 1;
            p.wait(3)?;
            off(p, "turn the ignition OFF")?;
            on(p, KeyPrompt::New, "turn the ignition ON with the NEW key")?;
            p.wait(3)?;
            off(p, "turn the ignition OFF")?;
            on(p, KeyPrompt::Same, "turn the ignition ON without changing key")?;
            off(p, "cycle the ignition OFF")?;
            on(p, KeyPrompt::Same, "turn the ignition ON without changing key")?;
            p.wait(10)?;
            ask(p, Prompt::ImmLightOff { timeout_s: 10 })?;
            off(p, "turn the ignition OFF")?;
            on(p, KeyPrompt::Original, "turn the ignition ON with the ORIGINAL key")?;
            establish(link, log)?;
        }
        ImmobiKey::RewriteKeys => {
            expected = count;
            for i in 1..=count {
                p.wait(3)?;
                off(p, "turn the ignition OFF")?;
                let why = if i == count { "turn the ignition ON with the LAST key" } else { "turn the ignition ON with the next key" };
                on(p, KeyPrompt::New, why)?;
            }
            p.wait(3)?;
            off(p, "turn the ignition OFF")?;
            on(p, KeyPrompt::Same, "turn the ignition ON without changing key")?;
            p.wait(10)?;
            ask(p, Prompt::ImmLightOff { timeout_s: 10 })?;
        }
        ImmobiKey::AllKeysLost => {
            expected = count;
            for _ in 1..=count {
                p.wait(3)?;
                off(p, "turn the ignition OFF")?;
                on(p, KeyPrompt::New, "turn the ignition ON with the next NEW key")?;
            }
            p.wait(3)?;
            off(p, "turn the ignition OFF")?;
            on(p, KeyPrompt::Same, "turn the ignition ON without changing key")?;
            off(p, "cycle the ignition OFF")?;
            on(p, KeyPrompt::Same, "turn the ignition ON without changing key")?;
        }
        _ => unreachable!(),
    }

    let status_new = read_status(link, log, p)?;
    if status_new != 1 {
        return Err(format!("working status after learning is {status_new} ({}), expected 1; the key set may be partially changed", immobi::status_text(status_new)));
    }
    p.wait(2)?;
    let keys_raw_new = ask_u8(link, log, Command::NumKeys)?;
    let keys_new = immobi::keys_from_raw(keys_raw_new);
    if keys_new != Some(expected) {
        return Err(format!(
            "registered key count after learning is {keys_new:?} (raw {keys_raw_new}), expected {expected}; the key set may be partially changed"
        ));
    }
    ctx.new = Some(json!({"status": status_new, "keys_raw": keys_raw_new, "keys": keys_new, "expected_keys": expected}));

    for text in ["registration complete", "turn the ignition OFF and check all keys", "turn the ignition ON to finish"] {
        ask(p, Prompt::Info(text))?;
    }
    Ok(json!({
        "ok": true,
        "key": key.id(),
        "name": key.label(),
        "source": key.hds_source(),
        "system": "IMM3",
        "address": 0xD8,
        "old": ctx.old,
        "new": ctx.new,
        "password_gate": "simulated input only, no password verification",
        "note": "offline simulator run; nothing was sent to a car",
    }))
}

fn record_result(root: &Path, req: &Request, ctx: &Ctx, ok: bool, outcome: &str, error: Option<&str>) -> Result<(), String> {
    let frame_log = req.frame_log.as_ref().map(|p| p.to_string_lossy().into_owned());
    let mut record = audit::record("result");
    record["action"] = json!("immobi_write");
    record["simulated"] = json!(true);
    record["vin"] = json!(req.vin.trim().to_ascii_uppercase());
    record["system"] = json!("IMM3");
    record["address"] = json!(0xD8);
    record["key"] = json!(req.key.id());
    record["name"] = json!(req.key.label());
    record["source"] = json!(req.key.hds_source());
    record["frame_log"] = json!(frame_log);
    record["ok"] = json!(ok);
    record["outcome"] = json!(outcome);
    record["old"] = ctx.old.clone().unwrap_or(Value::Null);
    record["new"] = ctx.new.clone().unwrap_or(Value::Null);
    record["password_gate"] = json!("owner-supplied code; local HDS check not implemented");
    record["errors"] = json!(error.into_iter().collect::<Vec<_>>());

    audit::append(root, &record).map_err(|e| format!("the immobilizer result could not be recorded: {e}"))
}

/// Recover an immobilizer write left pending by a killed process: send HDS's Cancellation (`0x35`) once after the
/// row-17 wake, then the row-17 stop, append an interrupted result + hand-back audit record, and remove the pending
/// record when the Cancellation is answered. The caller must check the car's VIN against `pending["vin"]` first.
pub fn recover_pending(root: &Path, link: &mut crate::immobisim::SharedSim, reported_vin: &str, confirmed: bool) -> Result<Value, String> {
    let pending = audit::read_pending(root).ok_or("no pending operation to recover")?;
    if pending.get("kind").and_then(Value::as_str) != Some("immobi") {
        return Err("the pending operation is not an immobilizer write".into());
    }
    if !confirmed || pending["schema"] != audit::SCHEMA || pending["simulated"] != true || pending["system"] != "IMM3" || pending["address"] != 0xD8 {
        return Err("only an explicitly confirmed simulated IMM3 record can be recovered here".into());
    }
    if reported_vin.trim().is_empty() || !pending["vin"].as_str().is_some_and(|vin| vin.trim().eq_ignore_ascii_case(reported_vin.trim())) {
        return Err("VIN mismatch during simulator recovery".into());
    }
    let frame_log = pending.get("frame_log").and_then(Value::as_str).map(PathBuf::from);
    let mut log = Log::open(frame_log.as_deref(), true)?;
    establish(link, &mut log)?;
    let cancel = exchange(link, &mut log, Command::Cancel);
    stop_comms(link, &mut log)?;
    let actions = json!([
        hex_spaced_upper(&Command::Cancel.frame().map_err(d_err)?),
        diagh::profile(17).map(|p| hex_spaced_upper(p.stop)).unwrap_or_default(),
    ]);
    if let Err(e) = cancel {
        let mut hb = audit::record("handback");
        hb["trigger"] = json!("immobi_recover");
        hb["pending"] = pending.clone();
        hb["ok"] = json!(false);
        hb["actions"] = actions;
        hb["errors"] = json!([e]);
        let _ = audit::append(root, &hb);
        return Err(format!("Cancellation got no reply ({e}); row-17 stop sent, the pending record was kept"));
    }
    let mut result = audit::record("result");
    result["simulated"] = json!(true);
    result["action"] = json!("immobi_write");
    for k in ["vin", "system", "address", "key", "name", "source", "frame_log", "old"] {
        result[k] = pending.get(k).cloned().unwrap_or(Value::Null);
    }
    result["ok"] = json!(false);
    result["outcome"] = json!("interrupted");
    result["new"] = Value::Null;
    result["errors"] = json!([]);
    result["detail"] = json!("interrupted immobilizer write; Cancellation and row-17 stop sent during recovery");
    if let Err(e) = audit::append(root, &result) {
        return Err(format!("recovery sent Cancellation and stop but could not record the result: {e}"));
    }
    let mut hb = audit::record("handback");
    hb["trigger"] = json!("immobi_recover");
    hb["pending"] = pending.clone();
    hb["ok"] = json!(true);
    hb["actions"] = actions;
    hb["errors"] = json!([]);
    if let Err(e) = audit::append(root, &hb) {
        return Err(format!("recovered, but the hand-back record could not be written: {e}"));
    }
    audit::clear_pending(root).map_err(|e| format!("the pending record could not be removed: {e}"))?;
    Ok(json!({"recovered": true, "handed_back": true, "pending": pending}))
}

/// Run one immobilizer/key function. `read_vin` is called for writes and must return the PCM's `22 F1 90` VIN; it
/// must not touch the DIAG-H line (the CLI passes a CAN closure). Read-only functions skip the VIN/audit gates.
pub fn run<L: DiagHLink + 'static, P: Prompter, V: FnMut() -> Result<String, String>>(
    req: &Request,
    link: &mut L,
    prompter: &mut P,
    mut read_vin: V,
) -> Result<Value, String> {
    let key = req.key;
    if key.read_only() {
        let mut log = Log::open(req.frame_log.as_deref(), false)?;
        let mut ctx = Ctx::default();
        let out = read_only_body(key, link, &mut log, prompter, &mut ctx);
        if ctx.opened {
            stop_comms(link, &mut log)?;
        }
        return out;
    }

    if !req.sim || !(link as &dyn std::any::Any).is::<crate::immobisim::SharedSim>() {
        return Err("immobilizer writes require the offline simulator".into());
    }
    if !req.confirm {
        return Err("an immobilizer write needs confirm: true".into());
    }
    let vin = req.vin.trim().to_ascii_uppercase();
    if vin.is_empty() {
        return Err("an immobilizer write needs the car's VIN (--vin VIN)".into());
    }
    let reported = read_vin()?;
    let reported = reported.trim().to_ascii_uppercase();
    if reported.is_empty() || reported != vin {
        return Err(format!("VIN mismatch: the PCM reports {reported:?}, the request says {vin}; nothing was sent"));
    }
    let root = req.audit_root.clone().ok_or("an immobilizer write needs an audit directory")?;
    if audit::read_pending(&root).is_some() {
        return Err("a pending operation is already recorded; recover it first".into());
    }
    let mut log = Log::open(req.frame_log.as_deref(), true)?;
    let frame_log = req.frame_log.as_ref().map(|p| p.to_string_lossy().into_owned());

    let mut attempt = audit::record("attempt");
    attempt["action"] = json!("immobi_write");
    attempt["vin"] = json!(vin);
    attempt["system"] = json!("IMM3");
    attempt["address"] = json!(0xD8);
    attempt["key"] = json!(key.id());
    attempt["name"] = json!(key.label());
    attempt["source"] = json!(key.hds_source());
    attempt["simulated"] = json!(true);
    attempt["frame_log"] = json!(frame_log);
    attempt["old_value"] = Value::Null;
    if let Err(e) = audit::append(&root, &attempt) {
        return Err(format!("the audit record could not be written, so nothing was sent: {e}"));
    }
    let mut pending = json!({
        "schema": audit::SCHEMA,
        "at": crate::transport::can::now(),
        "pid": std::process::id(),
        "kind": "immobi",
        "simulated": true,
        "vin": vin,
        "address": 0xD8,
        "system": "IMM3",
        "key": key.id(),
        "name": key.label(),
        "source": key.hds_source(),
        "frame_log": frame_log,
        "num_keys": req.num_keys,
    });
    if let Err(e) = audit::write_pending(&root, &pending) {
        let message = format!("the pending record could not be written, so nothing was sent: {e}");
        let ctx = Ctx::default();
        record_result(&root, req, &ctx, false, "refused", Some(&message))?;
        return Err(message);
    }

    let mut ctx = Ctx::default();
    let result = {
        let mut hook = PendingHook { root: &root, pending: &mut pending };
        write_body(req, link, &mut log, prompter, &mut ctx, &mut hook)
    };
    // On any failure after the learning mode was sent, try HDS's Cancellation command before the row-17 stop so a
    // half-finished key registration does not leave the unit waiting in learning mode.
    let cancellation_confirmed = result.is_ok() || !ctx.mode_sent || exchange(link, &mut log, Command::Cancel).is_ok();
    if ctx.opened {
        stop_comms(link, &mut log)?;
    }
    let result = match result {
        Ok(v) => {
            record_result(&root, req, &ctx, true, "completed", None)?;
            Ok(v)
        }
        Err(e) => {
            let message = if ctx.mode_sent {
                format!("{e}; the key set may be partially changed (learning mode was sent)")
            } else {
                e
            };
            record_result(&root, req, &ctx, false, "failed", Some(&message))?;
            Err(message)
        }
    };
    if !cancellation_confirmed {
        return Err(format!("{}; cancellation unconfirmed, simulator recovery is pending", result.unwrap_err()));
    }
    if let Err(e) = audit::clear_pending(&root) {
        return Err(format!("the simulator pending record could not be removed: {e}"));
    }
    result
}
