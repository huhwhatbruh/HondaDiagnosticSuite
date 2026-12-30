//! ECU identity: the ISO 14229-1 identification DIDs (ReadDataByIdentifier, read-only), and Honda's own ways in
//! (read_ecu_info). Port of hondascan/ident.py. On some CAN vehicles every F18x DID is refused by every module,
//! except the VIN F190 on the engine computer; the ECU ID (0x2600) and the meter's part number (F110) answer.
use crate::db::Database;
use crate::honda::HondaCan;
use crate::livedata::LiveData;
use crate::uds::{UdsClient, UdsError};
use rusqlite::params;
use serde_json::{json, Map, Value};

pub const IDENT_DIDS: [(u16, &str); 12] = [
    (0xF187, "part number"), (0xF188, "software number"), (0xF189, "software version"), (0xF18A, "supplier"),
    (0xF18B, "manufacture date"), (0xF18C, "serial number"), (0xF191, "hardware number"), (0xF192, "supplier hardware"),
    (0xF193, "supplier hardware version"), (0xF194, "supplier software"), (0xF195, "supplier software version"), (0xF197, "system name"),
];
pub const VIN_DID: u16 = 0xF190;

fn strip(data: &[u8]) -> &[u8] {
    let end = data.iter().rposition(|b| !matches!(b, 0x00 | 0xFF | b' ')).map_or(0, |p| p + 1);
    &data[..end]
}

/// `bytes.decode('ascii', 'replace')`
fn ascii_replace(b: &[u8]) -> String {
    b.iter().map(|x| if *x < 0x80 { *x as char } else { '\u{fffd}' }).collect()
}

pub fn text(data: &[u8]) -> String {
    let s = ascii_replace(strip(data));
    if !s.is_empty() && s.chars().all(|c| (' '..'\u{7f}').contains(&c)) {
        s
    } else {
        data.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
    }
}

pub fn vin_of(data: &[u8]) -> Option<String> {
    let v: String = ascii_replace(data).chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase();
    (v.chars().count() == 17 && !v.chars().any(|c| "IOQ".contains(c))).then_some(v)
}

/// A JDM Honda F190 chassis number (`[len, ASCII..., 0x00...]`, e.g. `0x0B` + `"GK3-1234567"` + zero padding).
/// Separate from `vin_of`, which stays strictly 17-character ISO 3779 for write/recovery safety gates.
pub fn chassis_of(data: &[u8]) -> Option<String> {
    let &len = data.first()?;
    let n = len as usize;
    if n == 0 || 1 + n > data.len() || !data[1 + n..].iter().all(|&b| b == 0x00) {
        return None;
    }
    let body = &data[1..1 + n];
    let dash = body.iter().position(|&b| b == b'-')?;
    let (prefix, serial) = (&body[..dash], &body[dash + 1..]);
    let ok_prefix = (2..=6).contains(&prefix.len())
        && prefix[0].is_ascii_uppercase()
        && prefix[1..].iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let ok_serial = (5..=8).contains(&serial.len()) && serial.iter().all(|b| b.is_ascii_digit());
    (ok_prefix && ok_serial).then(|| String::from_utf8(body.to_vec()).ok()).flatten()
}

/// Err only for an OS error from the bus; a refusal or silence skips the DID.
pub fn read_identity(client: &mut UdsClient) -> Result<Value, std::io::Error> {
    let mut out = Map::new();
    for (did, name) in IDENT_DIDS {
        match client.read_did(did) {
            Ok(d) => {
                out.insert(name.into(), json!(text(&d)));
            }
            Err(UdsError::Io(e)) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(Value::Object(out))
}

/// The first valid 17-char VIN and, if none is found, the first valid length-prefixed JDM chassis number from `F190`.
pub fn read_vin_and_chassis(hc: &mut HondaCan, addresses: &[u32]) -> Result<(Option<String>, Option<String>), std::io::Error> {
    let mut chassis = None;
    for a in addresses {
        match hc.client(*a).read_did(VIN_DID) {
            Ok(d) => {
                if let Some(v) = vin_of(&d) {
                    return Ok((Some(v), None));
                }
                if chassis.is_none() {
                    chassis = chassis_of(&d);
                }
            }
            Err(UdsError::Io(e)) => return Err(e),
            Err(_) => {}
        }
    }
    Ok((None, chassis))
}

/// The first valid VIN any of the ECUs at `addresses` reports.
pub fn read_vin(hc: &mut HondaCan, addresses: &[u32]) -> Result<Option<String>, std::io::Error> {
    Ok(read_vin_and_chassis(hc, addresses)?.0)
}

/// HDS's ECU ID: the system's ECUID1..n (or ECU-IDn, as IDAS names it) signals (one byte each) read from the car as hex,
/// in order, or None.
pub fn hex_id(db: &Database, system: &str, client: &mut UdsClient) -> Result<Option<String>, std::io::Error> {
    let rows: Vec<(i64, i64)> = db.query(
        "SELECT did, offset FROM can_signal_parts WHERE system=? AND (symbol LIKE '%ECUID%' OR symbol LIKE '%ECU-ID%') ORDER BY length(symbol), symbol, part", // ECUID2 before ECUID10 (the fuel-cell systems have 10)
        [system],
        |r| Ok((r.get(0)?, r.get(1)?)),
    );
    let Some(first) = rows.first() else { return Ok(None) };
    let data = match client.read_did(first.0 as u16) {
        Ok(d) => d,
        Err(UdsError::Io(e)) => return Err(e),
        Err(_) => return Ok(None),
    };
    // A prefix could be mistaken for a shorter ID. Require every defined byte,
    // including for systems such as IDAS that define only ECU-ID5.
    let mut id = String::with_capacity(rows.len() * 2);
    for &(did, offset) in &rows {
        if did != first.0 { return Ok(None); }
        let Some(byte) = data.get(offset as usize) else { return Ok(None) };
        id.push_str(&format!("{byte:02X}"));
    }
    Ok(Some(id))
}

/// The most specific HDS ECU entry (`ecus`, '*' = any one character) whose pattern fits `ecu_id`, as its name.
pub fn match_ecu(db: &Database, system: &str, ecu_id: &str) -> Option<String> {
    let id: Vec<char> = ecu_id.chars().collect();
    let mut best: Option<(usize, String)> = None;
    for (pattern, name) in db.query("SELECT id_pattern, name FROM ecus WHERE system=?", [system], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
        let p: Vec<char> = pattern.to_uppercase().chars().collect();
        if p.len() == id.len() && p.iter().zip(&id).all(|(p, c)| *p == '*' || p == c) {
            let wild = pattern.chars().filter(|c| *c == '*').count();
            if wild * 2 < pattern.chars().count() && best.as_ref().is_none_or(|b| wild < b.0) {
                best = Some((wild, name));
            }
        }
    }
    best.map(|b| b.1)
}

/// '78100T2FA710M1' -> '78100-T2F-A71 0M1': Honda's 5-3-3 layout, whatever follows kept after a space.
pub fn honda_part_number(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let alnum_up = |x: &char| x.is_ascii_digit() || x.is_ascii_uppercase();
    if c.len() >= 11 && c[..5].iter().all(|x| x.is_ascii_digit()) && c[5..].iter().all(alnum_up) {
        let (a, b, d, rest): (String, String, String, String) = (c[..5].iter().collect(), c[5..8].iter().collect(), c[8..11].iter().collect(), c[11..].iter().collect());
        format!("{a}-{b}-{d}{}", if rest.is_empty() { String::new() } else { format!(" {rest}") })
    } else {
        text.to_string()
    }
}

/// The text of a UNIT_PARTSNUM signal (the meter's F110), or None.
pub fn unit_part_number(db: &Database, system: &str, client: &mut UdsClient) -> Result<Option<String>, std::io::Error> {
    let rows: Vec<(i64, i64)> = db.query("SELECT did, offset FROM can_signal_parts WHERE system=? AND symbol='UNIT_PARTSNUM' ORDER BY part", [system], |r| Ok((r.get(0)?, r.get(1)?)));
    let Some(first) = rows.first() else { return Ok(None) };
    let data = match client.read_did(first.0 as u16) {
        Ok(d) => d,
        Err(UdsError::Io(e)) => return Err(e),
        Err(_) => return Ok(None),
    };
    let bytes: Vec<u8> = rows.iter().filter(|(_, o)| (*o as usize) < data.len()).map(|(_, o)| data[*o as usize]).collect();
    let s = ascii_replace(strip(&bytes));
    Ok((!s.is_empty() && s.chars().all(|c| !c.is_control())).then_some(s))
}

/// The symbol the database gives the maker byte of a module (SRS DID 8000); its converter ECUM_for_11SRS has the maker names as states.
const MAKER_SYMBOL: &str = "13ECUM";

/// The maker's name: the text of the MAKER_SYMBOL signal's state, read from the DID the database puts it on, or None.
pub fn ecu_maker(live: &LiveData, system: &str, client: &mut UdsClient) -> Result<Option<String>, std::io::Error> {
    let Some(did) = live.database().query_one("SELECT did FROM can_signal_parts WHERE system=? AND symbol=? LIMIT 1", params![system, MAKER_SYMBOL], |r| r.get::<_, i64>(0)) else { return Ok(None) };
    let data = match client.read_did(did as u16) {
        Ok(d) => d,
        Err(UdsError::Io(e)) => return Err(e),
        Err(_) => return Ok(None),
    };
    Ok(live.signals(system, did).iter().find(|s| s.symbol == MAKER_SYMBOL).and_then(|s| s.decode(&data).text))
}

/// What the module says about itself, in the ways HDS reads it (the standard F18x identification DIDs are refused by this
/// car's modules): the ECU ID and the HDS ECU entry it matches, a unit part number, and the maker when the database names it.
pub fn read_ecu_info(live: &LiveData, system: &str, client: &mut UdsClient) -> Result<Value, std::io::Error> {
    let db = live.database();
    let ecu_id = hex_id(db, system, client)?;
    let part = unit_part_number(db, system, client)?;
    let maker = ecu_maker(live, system, client)?;
    Ok(json!({
        "ecu_id": ecu_id,
        "ecu_model": ecu_id.as_deref().and_then(|i| match_ecu(db, system, i)),
        "part_number": part.as_deref().map(honda_part_number),
        "part_number_raw": part,
        "ecu_maker": maker,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vin_of_keeps_rejecting_jdm_chassis_numbers() {
        let mut raw = vec![0x0B];
        raw.extend_from_slice(b"GK3-1234567");
        raw.resize(21, 0x00);
        assert_eq!(vin_of(&raw), None);
        assert_eq!(vin_of(b"1HGCR2F3XFA000000").as_deref(), Some("1HGCR2F3XFA000000"));
        assert_eq!(vin_of(b"\x111HGCR2F3XFA000000\x00\x00").as_deref(), Some("1HGCR2F3XFA000000"));
    }

    #[test]
    fn chassis_of_accepts_only_length_prefixed_zero_padded_jdm_format() {
        let mut gk3 = vec![0x0B];
        gk3.extend_from_slice(b"GK3-1234567");
        gk3.resize(21, 0x00);
        assert_eq!(chassis_of(&gk3).as_deref(), Some("GK3-1234567"));

        let mut gp5 = vec![0x0B];
        gp5.extend_from_slice(b"GP5-1000001");
        assert_eq!(chassis_of(&gp5).as_deref(), Some("GP5-1000001"));

        // Rejected cases: empty, bad length, non-zero tail, standard VIN, missing hyphen, lowercase, bad serial length.
        assert_eq!(chassis_of(&[]), None);
        assert_eq!(chassis_of(&[0x00]), None);
        assert_eq!(chassis_of(&[0x0C, b'G', b'K', b'3', b'-', b'1', b'2', b'3', b'4', b'5', b'6', b'7']), None);
        let mut dirty_tail = gk3.clone();
        dirty_tail[20] = 0xFF;
        assert_eq!(chassis_of(&dirty_tail), None);
        assert_eq!(chassis_of(b"1HGCR2F3XFA000000"), None);
        assert_eq!(chassis_of(b"\x111HGCR2F3XFA000000"), None);
        assert_eq!(chassis_of(b"\x0BGK312345678"), None);
        assert_eq!(chassis_of(b"\x0Bgk3-1234567"), None);
        assert_eq!(chassis_of(b"\x08GK3-1234"), None);
        assert_eq!(chassis_of(b"\x0DGK3-123456789"), None);
    }
}
