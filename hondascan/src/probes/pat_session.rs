//! Read-only PAT (A/T, DIAG-H protocol row 133) probe over a serial K-line cable: sends HDS's row-133 wake-up,
//! reads INFO71 PPIDs (`45 05 71 <ppid> <sum>`) and/or INFO72 PPID+PSN+byte-count queries
//! (`45 07 72 <ppid> <psn> <bytes> <sum>`) and decodes the replies, then sends the row's stop message.
//! HDS configures PAT as ISO_K at 10400 baud (`VEHICLE.sub_1f94`); `--baud` overrides it for adapters/tests.
//! Only INFO71/INFO72 reads are sent: no clear, no mode change, no write or actuator request.
//!
//!   pat-session PORT [--ppid 00,21,B5,B6] [--info72 PPID:PSN:BYTES[,..]] [--all] [--baud 10400] [--cycles N]
//!               [--interval-ms MS] [--log FILE] [--json]
//!
//! Default PPIDs are the ECU ID 0x00, the observed ATF temperature packet 0x21 and EAT-P018's HDS-linked PPIDs 0xB5
//! and 0xB6. `--all` reads every PPID probed in GitHub issue #20; `--info72` reads the captured PPID+PSN form
//! (e.g. `--info72 00:00:05,01:00:05,17:00:05,18:00:16`); giving `--info72` alone skips the default INFO71 PPIDs.
//! `--cycles`/`--interval-ms` poll repeatedly (ATF temperature changes as the car warms). Never run on a car unless
//! the owner asks; tests use captured replies behind strict fakes.
use crate::db::Database;
use crate::diagh::{self, DiagHError, DiagHLink, HalfDuplexLink};
use crate::hexfmt::hex_spaced_upper;
use crate::ident::match_ecu;
use crate::pat::{
    decode_packet, info71_request, info72_request, pat_profile, PatClient, DEFAULT_PPIDS, INFOREAD, PROBED_PPIDS, ROW,
};
use crate::probes::diagh_session::LoggedLine;
use crate::transport::diagh_serial::SerialLine;
use serde_json::{json, Value};
use std::io::Write;
use std::time::Duration;

const PAT_BAUD: u32 = 10400;
const DEFAULT_INTERVAL_MS: u64 = 1000;

fn usage() -> String {
    format!(
        "usage: pat-session PORT [--ppid LIST] [--info72 PPID:PSN:BYTES[,..]] [--all] [--baud N] [--cycles N] [--interval-ms MS] [--log FILE] [--json]   (DIAG-H row {ROW} PAT; default PPIDs 00,21,B5,B6; default baud {PAT_BAUD})"
    )
}

fn parse_hex_byte(s: &str, what: &str) -> Result<u8, String> {
    let t = s.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    u8::from_str_radix(t, 16).map_err(|_| format!("{what} {s:?} is not a hex byte (e.g. 00,B5,B6)"))
}

fn parse_ppid(s: &str) -> Result<u8, String> {
    parse_hex_byte(s, "PPID")
}

/// Parse `--info72` as comma-separated `PPID:PSN:BYTES` (all hex bytes; BYTES 1..=255).
fn parse_info72(s: &str) -> Result<Vec<(u8, u8, u8)>, String> {
    let mut out = Vec::new();
    for part in s.split(',') {
        let fields: Vec<&str> = part.split(':').collect();
        if fields.len() != 3 {
            return Err(format!("--info72 entry {part:?} is not PPID:PSN:BYTES (e.g. 00:00:05)"));
        }
        let ppid = parse_hex_byte(fields[0], "INFO72 PPID")?;
        let psn = parse_hex_byte(fields[1], "INFO72 PSN")?;
        let num_bytes = parse_hex_byte(fields[2], "INFO72 BYTES")?;
        if num_bytes == 0 {
            return Err("--info72 BYTES must be 1..255".into());
        }
        let q = (ppid, psn, num_bytes);
        if !out.contains(&q) {
            out.push(q);
        }
    }
    if out.is_empty() {
        return Err("no query in --info72 list".into());
    }
    Ok(out)
}

fn parse_ppids(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for part in s.split(',') {
        if part.trim().is_empty() {
            return Err(format!("empty PPID in {s:?}"));
        }
        let p = parse_ppid(part)?;
        if !out.contains(&p) {
            out.push(p);
        }
    }
    if out.is_empty() {
        return Err("no PPID in --ppid list".into());
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct Repeat {
    cycles: usize,
    interval_ms: u64,
}

/// Raw payload of an INFO72 reply, kept separate from INFO71's decoded `PatPacket`.
struct Info72Data {
    payload: Vec<u8>,
    ecu_id: Option<String>,
    note: &'static str,
}

impl Info72Data {
    fn from_reply(ppid: u8, psn: u8, payload: Vec<u8>, ecu_id: Option<String>) -> Info72Data {
        let note = if payload.is_empty() {
            "Valid empty PAT INFO72 reply (05 06 72 <ppid> <psn> <sum>): the ECU answered with no payload for this PPID/PSN; support in other conditions is unknown."
        } else if ppid == 0x00 && psn == 0x00 {
            "PAT INFO72 PPID 0x00 PSN 0x00 payload starts with the 5-byte A/T ID; any bytes after it are raw/unverified."
        } else {
            "Raw PAT INFO72 payload; no HDS signal layout is mapped for this PPID/PSN."
        };
        Info72Data { payload, ecu_id, note }
    }

    fn to_json(&self) -> Value {
        json!({
            "payload_hex": hex_spaced_upper(&self.payload),
            "payload_len": self.payload.len(),
            "ecu_id": self.ecu_id,
            "note": self.note,
        })
    }
}

/// One parsed request/reply exchange, for text or JSON output.
struct Reading {
    cycle: usize,
    service: &'static str,
    ppid: u8,
    psn: Option<u8>,
    requested_bytes: Option<u8>,
    tx: String,
    rx: Option<String>,
    status: &'static str,
    packet: Option<crate::pat::PatPacket>,
    info72: Option<Info72Data>,
    ecu_model: Option<String>,
    error: Option<String>,
}

struct DriveOpts<'a> {
    ppids: &'a [u8],
    info72: &'a [(u8, u8, u8)],
    baud: u32,
    repeat: Repeat,
    as_json: bool,
}

fn drive<L: DiagHLink, W: Write>(
    mut client: PatClient<L>,
    opts: DriveOpts,
    db: Option<&Database>,
    out: &mut W,
) -> Result<(), String> {
    let DriveOpts { ppids, info72, baud, repeat, as_json } = opts;
    let Repeat { cycles, interval_ms } = repeat;
    let p = pat_profile();
    if !as_json {
        let wake = diagh::split(p.wake).map_err(|e| e.to_string())?;
        let _ = writeln!(out, "row {ROW} PAT ({baud} baud 8N1): wake-up");
        for m in &wake {
            let _ = writeln!(out, "  TX {}", hex_spaced_upper(m));
        }
    }
    let wake_replies = match client.wake() {
        Ok(r) => r,
        Err(e) => {
            let _ = client.stop();
            return Err(e.to_string());
        }
    };
    let wake_rx: Vec<String> = wake_replies
        .iter()
        .filter_map(|(cmd, data)| diagh::build(*cmd, data).ok())
        .map(|m| hex_spaced_upper(&m))
        .collect();
    if !as_json {
        if wake_rx.is_empty() {
            let _ = writeln!(out, "  no wake reply");
        } else {
            for r in &wake_rx {
                let _ = writeln!(out, "  RX {r}");
            }
        }
    }

    let mut readings = Vec::new();
    for cycle in 0..cycles {
        if !as_json && cycles > 1 {
            let _ = writeln!(out, "cycle {} / {cycles}", cycle + 1);
        }
        for &ppid in ppids {
            let tx = hex_spaced_upper(&info71_request(ppid));
            let reading = match client.read_ppid(ppid, Some(client.p2)) {
                Ok(reply) => {
                    let rx = reply.frame().map(|m| hex_spaced_upper(&m)).unwrap_or_else(|_| hex_spaced_upper(&[]));
                    let packet = decode_packet(ppid, &reply.payload);
                    let ecu_model = packet
                        .ecu_id()
                        .as_deref()
                        .and_then(|id| db.and_then(|db| match_ecu(db, "PAT", id)));
                    Reading {
                        cycle,
                        service: "info71",
                        ppid,
                        psn: None,
                        requested_bytes: None,
                        tx,
                        rx: Some(rx),
                        status: "ok",
                        packet: Some(packet),
                        info72: None,
                        ecu_model,
                        error: None,
                    }
                }
                Err(DiagHError::NoResponse(_)) => Reading {
                    cycle,
                    service: "info71",
                    ppid,
                    psn: None,
                    requested_bytes: None,
                    tx,
                    rx: None,
                    status: "no_reply",
                    packet: None,
                    info72: None,
                    ecu_model: None,
                    error: None,
                },
                Err(e) => {
                    let _ = client.stop();
                    return Err(format!("PPID 0x{ppid:02X}: {e}"));
                }
            };
            if !as_json {
                let _ = writeln!(out, "TX {}", reading.tx);
                match &reading.rx {
                    Some(rx) => {
                        let _ = writeln!(out, "RX {rx}");
                    }
                    None => {
                        let _ = writeln!(out, "PPID 0x{:02X}: no reply (echo only or silent)", reading.ppid);
                        readings.push(reading);
                        continue;
                    }
                }
                let packet = reading.packet.as_ref().expect("an ok reading has a packet");
                if packet.confidence == crate::pat::PatConfidence::Empty {
                    let _ = writeln!(out, "PPID 0x{:02X} [{}]: {}", ppid, packet.confidence.as_str(), packet.note);
                } else {
                    let _ = writeln!(
                        out,
                        "PPID 0x{:02X} [{}] payload ({} bytes): {}",
                        ppid,
                        packet.confidence.as_str(),
                        packet.payload.len(),
                        hex_spaced_upper(&packet.payload),
                    );
                    if let Some(id) = packet.ecu_id() {
                        match &reading.ecu_model {
                            Some(name) => {
                                let _ = writeln!(out, "  ECU ID {id} = {name}");
                            }
                            None => {
                                let _ = writeln!(out, "  ECU ID {id}");
                            }
                        }
                    }
                    let _ = writeln!(out, "  note: {}", packet.note);
                    if let (Some(v), Some(c)) = (packet.atf_voltage_v(), packet.atf_temperature_c()) {
                        let _ = writeln!(out, "  ATF temperature: {c:.0} degC (sensor {v:.3} V) [PPID 0x21 observed thermal fields; no independent thermometer]");
                    }
                    if let Some(v) = packet.vehicle_speed_kmh() {
                        let _ = writeln!(out, "  Vehicle speed: {v:.0} km/h [PPID 0x21 VSP field; unverified on EAT-P018]");
                    }
                    if let Some(gear) = packet.gear() {
                        let _ = writeln!(
                            out,
                            "  Gear selector: {} [derived from HDS EAT-P018 switch/indicator names; selector sweep not yet captured]",
                            gear.display()
                        );
                    }
                    if let Some(summary) = packet.transmission_summary() {
                        let _ = writeln!(out, "  Transmission: {summary} [HDS 0x60/0x61/0x62 layout; unverified on EAT-P018]");
                    }
                    for f in &packet.fields {
                        let _ = writeln!(
                            out,
                            "  {} ({}): {} [{}]",
                            f.symbol,
                            f.description,
                            f.display(),
                            f.confidence.as_str()
                        );
                    }
                }
            }
            readings.push(reading);
        }
        for &(ppid, psn, num_bytes) in info72 {
            let tx = hex_spaced_upper(&info72_request(ppid, psn, num_bytes));
            let reading = match client.read_ppid_psn(ppid, psn, num_bytes, Some(client.p2)) {
                Ok(reply) => {
                    let rx = reply.frame().map(|m| hex_spaced_upper(&m)).unwrap_or_else(|_| hex_spaced_upper(&[]));
                    let id = reply.ecu_id();
                    let ecu_model = id.as_deref().and_then(|id| db.and_then(|db| match_ecu(db, "PAT", id)));
                    Reading {
                        cycle,
                        service: "info72",
                        ppid,
                        psn: Some(psn),
                        requested_bytes: Some(num_bytes),
                        tx,
                        rx: Some(rx),
                        status: "ok",
                        packet: None,
                        info72: Some(Info72Data::from_reply(ppid, psn, reply.payload, id)),
                        ecu_model,
                        error: None,
                    }
                }
                Err(DiagHError::NoResponse(_)) => Reading {
                    cycle,
                    service: "info72",
                    ppid,
                    psn: Some(psn),
                    requested_bytes: Some(num_bytes),
                    tx,
                    rx: None,
                    status: "no_reply",
                    packet: None,
                    info72: None,
                    ecu_model: None,
                    error: None,
                },
                Err(e) => {
                    let _ = client.stop();
                    return Err(format!("INFO72 PPID 0x{ppid:02X} PSN 0x{psn:02X}: {e}"));
                }
            };
            if !as_json {
                let _ = writeln!(out, "TX {}", reading.tx);
                match &reading.rx {
                    Some(rx) => {
                        let _ = writeln!(out, "RX {rx}");
                    }
                    None => {
                        let _ = writeln!(
                            out,
                            "INFO72 PPID 0x{:02X} PSN 0x{:02X} (requested {} bytes): no reply (echo only or silent)",
                            ppid, psn, num_bytes
                        );
                        readings.push(reading);
                        continue;
                    }
                }
                let data = reading.info72.as_ref().expect("an ok INFO72 reading has data");
                if data.payload.is_empty() {
                    let _ = writeln!(out, "INFO72 PPID 0x{ppid:02X} PSN 0x{psn:02X} (requested {num_bytes} bytes) [empty]: {}", data.note);
                } else {
                    let _ = writeln!(
                        out,
                        "INFO72 PPID 0x{ppid:02X} PSN 0x{psn:02X} (requested {num_bytes} bytes) payload ({} bytes): {}",
                        data.payload.len(),
                        hex_spaced_upper(&data.payload),
                    );
                    if let Some(id) = &data.ecu_id {
                        match &reading.ecu_model {
                            Some(name) => {
                                let _ = writeln!(out, "  ECU ID {id} = {name}");
                            }
                            None => {
                                let _ = writeln!(out, "  ECU ID {id}");
                            }
                        }
                    }
                    let _ = writeln!(out, "  note: {}", data.note);
                }
            }
            readings.push(reading);
        }
        if cycle + 1 < cycles && interval_ms > 0 {
            std::thread::sleep(Duration::from_millis(interval_ms));
            // Keep the module awake between polls; if it slept, re-send the wake blob once.
            if client.keep_awake().is_err() {
                let _ = client.wake();
            }
        }
    }

    let stop_tx = hex_spaced_upper(p.stop);
    if !as_json {
        let _ = writeln!(out, "TX {stop_tx}");
    }
    client.stop().map_err(|e| e.to_string())?;

    if as_json {
        let arr: Vec<Value> = readings
            .iter()
            .map(|r| {
                let data = r.info72.as_ref().map(Info72Data::to_json);
                let psn_json = if r.service == "info72" { json!(format!("0x{:02X}", r.psn.unwrap_or(0))) } else { json!(null) };
                json!({
                    "cycle": r.cycle,
                    "service": r.service,
                    "ppid": format!("0x{:02X}", r.ppid),
                    "psn": psn_json,
                    "requested_bytes": r.requested_bytes,
                    "tx": r.tx,
                    "rx": r.rx,
                    "status": r.status,
                    "packet": r.packet.as_ref().map(|p| p.to_json()),
                    "info72": data,
                    "ecu_model": r.ecu_model,
                    "error": r.error,
                })
            })
            .collect();
        let wake_tx: Vec<String> = diagh::split(p.wake)
            .map_err(|e| e.to_string())?
            .iter()
            .map(|m| hex_spaced_upper(m))
            .collect();
        let info72_doc: Vec<Value> = info72
            .iter()
            .map(|&(ppid, psn, num_bytes)| {
                json!({
                    "ppid": format!("0x{ppid:02X}"),
                    "psn": format!("0x{psn:02X}"),
                    "num_bytes": num_bytes,
                    "tx": hex_spaced_upper(&info72_request(ppid, psn, num_bytes)),
                })
            })
            .collect();
        let doc = json!({
            "row": ROW,
            "system": "PAT",
            "protocol": "Honda DIAG-H",
            "inforead": format!("0x{INFOREAD:02X}"),
            "baud": baud,
            "cycles": cycles,
            "interval_ms": interval_ms,
            "wake": { "tx": wake_tx, "replies": wake_rx },
            "info72_requests": info72_doc,
            "readings": arr,
            "stop_tx": stop_tx,
        });
        writeln!(out, "{}", serde_json::to_string_pretty(&doc).unwrap()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn run<W: Write>(args: &[String], out: &mut W) -> Result<(), String> {
    let (mut port, mut ppids, mut info72, mut all, mut baud, mut cycles, mut interval_ms, mut log_path, mut as_json) =
        (None::<String>, None::<Vec<u8>>, None::<Vec<(u8, u8, u8)>>, false, PAT_BAUD, 1usize, DEFAULT_INTERVAL_MS, None::<String>, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--all" => all = true,
            "--ppid" => {
                let v = args.get(i + 1).ok_or_else(usage)?;
                ppids = Some(parse_ppids(v)?);
                i += 1;
            }
            "--info72" => {
                let v = args.get(i + 1).ok_or_else(usage)?;
                info72 = Some(parse_info72(v)?);
                i += 1;
            }
            "--baud" => {
                let v = args.get(i + 1).ok_or_else(usage)?;
                baud = v.parse::<u32>().map_err(|_| format!("--baud {v:?} is not a number"))?;
                i += 1;
            }
            "--cycles" => {
                let v = args.get(i + 1).ok_or_else(usage)?;
                cycles = v.parse::<usize>().map_err(|_| format!("--cycles {v:?} is not a number"))?;
                if cycles == 0 {
                    return Err("--cycles must be at least 1".into());
                }
                i += 1;
            }
            "--interval-ms" => {
                let v = args.get(i + 1).ok_or_else(usage)?;
                interval_ms = v.parse::<u64>().map_err(|_| format!("--interval-ms {v:?} is not a number"))?;
                i += 1;
            }
            "--log" => {
                let v = args.get(i + 1).ok_or_else(usage)?;
                log_path = Some(v.clone());
                i += 1;
            }
            a if a.starts_with("--") => return Err(usage()),
            a => {
                if port.is_some() {
                    return Err(usage());
                }
                port = Some(a.to_string());
            }
        }
        i += 1;
    }
    let port = port.ok_or_else(usage)?;
    if all && ppids.is_some() {
        return Err("--all and --ppid cannot be combined".into());
    }
    let info72 = info72.unwrap_or_default();
    let ppids = match ppids {
        Some(v) => v,
        None if all => PROBED_PPIDS.to_vec(),
        None if !info72.is_empty() => Vec::new(),
        None => DEFAULT_PPIDS.to_vec(),
    };
    let db = Database::open(None).ok();
    let repeat = Repeat { cycles, interval_ms };
    let opts = DriveOpts { ppids: &ppids, info72: &info72, baud, repeat, as_json };
    let make = |path: &str| SerialLine::open_baud(path, baud).map_err(|e| format!("cannot open {path} at {baud} baud: {e}"));
    match log_path {
        None => {
            let line = make(&port)?;
            drive(PatClient::new(HalfDuplexLink::new(line, true)), opts, db.as_ref(), out)
        }
        Some(path) => {
            let line = make(&port)?;
            let file = std::fs::File::create(&path).map_err(|e| format!("cannot create {path}: {e}"))?;
            drive(PatClient::new(HalfDuplexLink::new(LoggedLine::new(line, file), true)), opts, db.as_ref(), out)
        }
    }
}
