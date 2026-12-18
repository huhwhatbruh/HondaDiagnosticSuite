//! Honda 3rd/4th-generation immobilizer (HDS `IMMOB3_app`, `immobi_comms`): the fixed DIAG-H command set for the
//! immobilizer unit at module address 0xD8 (HDS protocol row 17, 9600 baud, DLC pin 14).
//!
//! STATUS: wire framing only. Nothing here has run on a car or an ECU, and nothing in this module is reachable from a
//! CLI, RPC or the GUI. The request bytes are HDS's own (`IMMOB3_app` SPEC strings and `immobi_comms.LearningMode` /
//! `GetImmobiSeed` / `SetImm08Key`, cited at each frame); the reply *data* layout behind the DIAG-H framing is only
//! partly resolved (`immobi_comms.GetImmobiSeed` parses length/type 3, 4 or 6; the status/key-count parse sits in
//! `sub_4235`'s caller), so `exchange` returns the reply `(command, data)` as it came and no status or key-count
//! decode is guessed here.
//!
//! There is deliberately no byte-blob sender: `Command` is the closed set below, and `frame` can only build one of
//! those. The learning/security commands exist as builders for the runner and its strict simulator; their execution
//! policy (HDS password/PCM code, confirm, VIN, old-value read, old-key count, ignition prompts, audit) is not built
//! yet, and `DiagHClient::request` refuses 0xD8 generically (see `diagh.rs`).
use crate::diagh::{self, DiagHError, DiagHLink};

/// The immobilizer unit's DIAG-H module address (`CB_IMMOBI`, protocol rows 17/156).
pub const MODULE: u8 = 0xD8;

/// The fixed D8 commands HDS's `IMMOB3_app` sends (each is `[0xD8, len, 0x01, sub, (args), checksum]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// `IMMOB_3.SystemCheck` / `KEYS.WorkStatus1`: `D8 05 01 01 21`.
    WorkingStatus,
    /// `IMMOB_3.NumKeys` / `KEYS.Read_Num_Of_Keys`: `D8 05 01 02 20` (the reply is N+1 for N keys).
    NumKeys,
    /// `IMMOB_3.KeyType`: `D8 05 01 03 1F` (3 or 4 = TYPE2, else TYPE1).
    KeyType,
    /// `KEYS.Add1Key` → `IMMOBI_COMMS.LearningMode(1)`: `D8 05 01 40 E2` (additional learning).
    LearningAdditional,
    /// `KEYS.RewriteKeys` → `IMMOBI_COMMS.LearningMode(0)`: `D8 05 01 31 F1` (TXPCD code learning).
    LearningRewrite,
    /// `KEYS.AllKeysLost` → `IMMOBI_COMMS.LearningMode(2)`: `D8 05 01 33 EF` (initial learning; erases key codes).
    InitialLearning,
    /// `KEYS.Cancellation` → `IMMOBI_COMMS.CancelImmobi(1)`: `D8 05 01 35 ED`.
    Cancel,
    /// `IMMOBI_COMMS.GetImmobiSeed`: `D8 05 01 A1 81` (immobilizer security seed request).
    Seed,
    /// `IMMOBI_COMMS.SetImm08Key`: `D8 09 01 A3 k0 k1 k2 k3 CS` (the 4-byte 08MY+ key). NOTE: the 01-07MY
    /// `SetKey(1, key)` path is `V.SetParameter(channel, 0x1a2, key, 0, -1, 9)`; its wire frame is not decoded here,
    /// so do not use this 4-byte frame for a type-4 seed. The key bytes are not checked here.
    SendKey([u8; 4]),
}

impl Command {
    /// True for the three read-only queries (working status, number of keys, key type).
    pub fn is_read_only(self) -> bool {
        matches!(self, Command::WorkingStatus | Command::NumKeys | Command::KeyType)
    }

    /// The DIAG-H data bytes after the module address and length (`0x01, sub` plus any arguments).
    pub fn data(self) -> Vec<u8> {
        match self {
            Command::WorkingStatus => vec![0x01, 0x01],
            Command::NumKeys => vec![0x01, 0x02],
            Command::KeyType => vec![0x01, 0x03],
            Command::LearningAdditional => vec![0x01, 0x40],
            Command::LearningRewrite => vec![0x01, 0x31],
            Command::InitialLearning => vec![0x01, 0x33],
            Command::Cancel => vec![0x01, 0x35],
            Command::Seed => vec![0x01, 0xA1],
            Command::SendKey(k) => vec![0x01, 0xA3, k[0], k[1], k[2], k[3]],
        }
    }

    /// The complete DIAG-H message, checksum included.
    pub fn frame(self) -> Result<Vec<u8>, DiagHError> {
        diagh::build(MODULE, &self.data())
    }
}

/// Send one of the fixed commands and return the reply's `(command, data)` after DIAG-H framing/checksum checks.
/// Never retries: a rejected security key must not be sent twice (the same rule as the UDS security path).
pub fn exchange<L: DiagHLink>(link: &mut L, cmd: Command, timeout: f64) -> Result<(u8, Vec<u8>), DiagHError> {
    link.send(&cmd.frame()?)?;
    match link.recv(timeout)? {
        None => Err(DiagHError::NoResponse(format!("no reply to immobilizer command 0x{:02X}", cmd.data()[1]))),
        Some(r) => diagh::parse(&r),
    }
}

/// HDS's key-count encoding on the `D8 05 01 02` reply value: N+1 for N keys (2..=7 -> 1..=6), anything else is
/// "no keys registered" (HDS `IMMOB_3.NumKeys`). Kept next to the wire types until a real car reply fixes the raw
/// reply layout; it takes the decoded value, not raw bytes.
pub fn keys_from_raw(raw: u8) -> Option<u8> {
    if (2..=7).contains(&raw) { Some(raw - 1) } else { None }
}

/// HDS's key-type encoding on the `D8 05 01 03` reply value: 3 or 4 is `TYPE2`, otherwise `TYPE1`
/// (`IMMOB_3.KeyType`, 448-458).
pub fn key_type(raw: u8) -> &'static str {
    if raw == 3 || raw == 4 { "TYPE2" } else { "TYPE1" }
}

/// Working status values from `IMMOB_3.SystemCheck` (union of the app's maps, spec §5.2). Anything not listed
/// is shown as an unknown code rather than guessed.
pub fn status_text(status: u8) -> &'static str {
    match status {
        1 => "normal",
        2 => "use a registered key",
        4 => "all-keys-lost precheck accepted",
        6 => "B-2 (ECM/PCM communication format)",
        7 => "C-1 (IMOES unit not registered)",
        8 => "C-2 (IMOES/immobilizer communication format)",
        9 => "E-1 (immobilizer initial registration/key not completed)",
        10 => "E-2 (ECM/PCM)",
        11 => "E-3 (MPCS/MICU/IMOES)",
        12 => "E-4 (immobilizer unit)",
        13 => "E-5 (MPCS/MICU/IMOES)",
        14 => "E-6 (EX c,d code)",
        33 => "D-1 (S-net short)",
        34 => "D-2 (no comms IMOES/immobilizer)",
        35 => "D-3 (no comms ECM/PCM/immobilizer)",
        49 => "F-1 (registration/special mode)",
        50 => "F-2 (registration/special mode)",
        51 => "F-3 (registration/special mode)",
        52 => "F-4 (registration/special mode)",
        53 => "F-5 (registration/special mode)",
        54 => "F-6 (registration/special mode)",
        _ => "unknown status code",
    }
}

/// One parsed `GetImmobiSeed` reply: the length/type word (`3`, `4` or `6`) and the 32-bit seed the vendor code
/// assembles (one byte for type 3, hi/lo for type 4, four bytes for type 6). The reply byte layout is INFERRED
/// (spec §5.2): after the DIAG-H framing the decoder expects the echoed `[0x01, 0xA1]` header, then the type as a
/// little-endian `u16`, then the seed bytes big-endian. The strict simulator emits this shape; a real-car capture
/// has not fixed the layout yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImmobiSeed {
    pub kind: u16,
    pub seed: u32,
}

fn check_reply_header(cmd: Command, data: &[u8]) -> Result<(), DiagHError> {
    let want = cmd.data();
    if data.len() < 2 || data[..2] != want[..2] {
        return Err(DiagHError::Error(format!(
            "immobilizer reply {} does not echo command 0x{:02X} 0x{:02X}",
            crate::hexfmt::hex(data),
            want[0],
            want[1]
        )));
    }
    Ok(())
}

/// Decode the single value byte of a status/count/type/ack reply: data must be exactly `[0x01, sub, value]`.
/// Layout INFERRED (the echoed header plus one value byte); strict simulator shape, not yet a car capture.
pub fn reply_value(cmd: Command, data: &[u8]) -> Result<u8, DiagHError> {
    check_reply_header(cmd, data)?;
    if data.len() != 3 {
        return Err(DiagHError::Error(format!(
            "immobilizer reply to 0x{:02X} has {} data bytes, expected 3 (01 sub value)",
            cmd.data()[1],
            data.len()
        )));
    }
    Ok(data[2])
}

/// Learning-mode / SetImm08Key acknowledgements: the value byte is 0 for OK, anything else is a refusal.
pub fn reply_ok(cmd: Command, data: &[u8]) -> Result<(), DiagHError> {
    let v = reply_value(cmd, data)?;
    if v == 0 {
        Ok(())
    } else {
        Err(DiagHError::Error(format!(
            "immobilizer refused command 0x{:02X} with status 0x{v:02X}",
            cmd.data()[1]
        )))
    }
}

/// Parse a `Seed` reply (`GetImmobiSeed`, `IMMOBI_COMMS` 0x4eae): echoed `01 A1`, little-endian kind word (3/4/6),
/// then the seed bytes (`kind 3`: 1 byte, `kind 4`: 2 bytes hi/lo, `kind 6`: 4 bytes b0..b3). Anything else is an
/// error, never a guessed seed.
pub fn seed_from_reply(data: &[u8]) -> Result<ImmobiSeed, DiagHError> {
    check_reply_header(Command::Seed, data)?;
    let rest = &data[2..];
    if rest.len() < 2 {
        return Err(DiagHError::Error("immobilizer seed reply has no type word".into()));
    }
    let kind = u16::from_le_bytes([rest[0], rest[1]]);
    let s = &rest[2..];
    let seed = match kind {
        3 if s.len() == 1 => s[0] as u32,
        4 if s.len() == 2 => ((s[0] as u32) << 8) | s[1] as u32,
        6 if s.len() == 4 => u32::from_be_bytes([s[0], s[1], s[2], s[3]]),
        3 | 4 | 6 => {
            return Err(DiagHError::Error(format!(
                "immobilizer seed reply type {kind} has {} seed bytes",
                s.len()
            )));
        }
        other => return Err(DiagHError::Error(format!("undefined immobilizer seed reply type {other}"))),
    };
    Ok(ImmobiSeed { kind, seed })
}
