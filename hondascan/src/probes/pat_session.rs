//! Read-only PAT (A/T, DIAG-H protocol row 133) probe over a serial K-line cable: sends HDS's row-133 wake-up,
//! reads INFO71 PPIDs (`45 05 71 <ppid> <sum>`) and/or INFO72 PPID+PSN+byte-count queries
//! (`45 07 72 <ppid> <psn> <bytes> <sum>`) and decodes the replies, then sends the row's stop message.
//! HDS configures PAT as ISO_K at 10400 baud (`VEHICLE.sub_1f94`); `--baud` overrides it for adapters/tests.
//! `--iso9141-init` performs ISO 9141-2's 5-baud slow init at 0x33 first (serial break; Linux and Windows, macOS
//! refuses) and skips HDS's row-133 wake blob, for dumb VAG KKL cables that need the slow init before direct
//! `45 05 71`/`45 07 72` requests (the sequence in GitHub issue #20's VAG KKL trace). Only HDS row-133 wake/stop and
//! INFO71/INFO72 read frames are sent: no clear, no mode change, no write or actuator request.
//!
//!   pat-session PORT [--ppid 00,21,B5,B6] [--info72 PPID:PSN:BYTES[,..]] [--all] [--iso9141-init] [--baud 10400]
//!               [--cycles N] [--interval-ms MS] [--log FILE] [--json]
//!
//! Default PPIDs are the ECU ID 0x00, the 0x21 packet whose offsets 8/9 tracked ATF temperature, and EAT-P018's
//! HDS-linked PPIDs 0xB5 and 0xB6. `--all` reads every PPID probed in GitHub issue #20; `--info72` reads the captured PPID+PSN form
//! (e.g. `--info72 00:00:05,01:00:05,17:00:05,18:00:16`); giving `--info72` alone skips the default INFO71 PPIDs.
//! `--iso9141-init` replaces the row-133 wake blob with the 5-baud handshake (0x33 -> 55 08 08 -> F7 -> CC) and then
//! reads directly; it is refused on macOS. `--cycles`/`--interval-ms` poll repeatedly (ATF temperature
//! changes as the car warms). Never run on a car unless the owner asks; tests use captured replies behind strict fakes.
use crate::db::Database;
use crate::diagh::{self, DiagHError, DiagHLink, HalfDuplexLink};
use crate::hexfmt::hex_spaced_upper;
use crate::ident::match_ecu;
use crate::pat::{
    decode_packet, info71_request, info72_request, pat_profile, PatClient, DEFAULT_PPIDS, INFOREAD, PROBED_PPIDS, ROW,
};
use crate::probes::diagh_session::LoggedLine;
use crate::transport::diagh_serial::{SerialLine, SlowInit};
use serde_json::{json, Value};
use std::io::Write;
use std::time::Duration;

const PAT_BAUD: u32 = 10400;
const DEFAULT_INTERVAL_MS: u64 = 1000;

fn usage() -> String {
    format!(
        "usage: pat-session PORT [--ppid LIST] [--info72 PPID:PSN:BYTES[,..]] [--all] [--iso9141-init] [--baud N] [--cycles N] [--interval-ms MS] [--log FILE] [--json] [-h|--help]   (DIAG-H row {ROW} PAT; default PPIDs 00,21,B5,B6; default baud {PAT_BAUD})"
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
        } else if ppid == 0x00 && psn == 0x00 && payload.len() >= 5 {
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
    slow_init: Option<SlowInit>,
}

fn drive<L: DiagHLink, W: Write>(
    mut client: PatClient<L>,
    opts: DriveOpts,
    db: Option<&Database>,
    out: &mut W,
) -> Result<(), String> {
    let DriveOpts { ppids, info72, baud, repeat, as_json, slow_init } = opts;
    let Repeat { cycles, interval_ms } = repeat;
    let p = pat_profile();
    if !as_json {
        if let Some(init) = &slow_init {
            let _ = writeln!(
                out,
                "row {ROW} PAT ({baud} baud 8N1): ISO 9141-2 slow init address 0x{:02X}, key bytes {:02X} {:02X} (echo {}), ready 0x{:02X}; skipping row-133 wake-up",
                init.address,
                init.kb1,
                init.kb2,
                init.echo_bytes,
                init.ready_byte()
            );
        } else {
            let wake = diagh::split(p.wake).map_err(|e| e.to_string())?;
            let _ = writeln!(out, "row {ROW} PAT ({baud} baud 8N1): wake-up");
            for m in &wake {
                let _ = writeln!(out, "  TX {}", hex_spaced_upper(m));
            }
        }
    }
    let wake_replies = if slow_init.is_some() {
        Vec::new()
    } else {
        match client.wake() {
            Ok(r) => r,
            Err(e) => {
                let _ = client.stop();
                return Err(e.to_string());
            }
        }
    };
    let wake_rx: Vec<String> = wake_replies
        .iter()
        .filter_map(|(cmd, data)| diagh::build(*cmd, data).ok())
        .map(|m| hex_spaced_upper(&m))
        .collect();
    if !as_json && slow_init.is_none() {
        if wake_rx.is_empty() {
            let _ = writeln!(out, "  no wake reply");
        } else {
            for r in &wake_rx {
                let _ = writeln!(out, "  RX {r}");
            }
        }
    }

    let mut readings = Vec::new();
    let mut cycle_reviews = Vec::new();
    let mut comparisons = Vec::new();
    let mut previous = std::collections::HashMap::new();
    for cycle in 0..cycles {
        let first_reading = readings.len();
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
                            "  Gear selector: {} [derived from HDS EAT-P018 switch/indicator names; selector sweep captured on the issue #20 Element]",
                            gear.display()
                        );
                    }
                    if let Some(on) = packet.third_pressure_switch() {
                        let state = if on { "ON" } else { "OFF" };
                        let _ = writeln!(out, "  Third pressure switch (OP3SW_B): {state} [shift behavior unverified]");
                    }
                    if let Some(summary) = packet.transmission_summary() {
                        let origin = match ppid {
                            0x62 => "HDS 0x60/0x61/0x62 layout; unverified on EAT-P018, and the issue #20 0x62 payload matched a stored P0420 freeze frame",
                            0x10 | 0x11 => "HDS PAT 0x10/0x11 layout (linked to EAT-P022/EAT-P023 in tblEcuSignalXRef); unverified on EAT-P018, where Element captures returned valid empty replies",
                            0x12 => "HDS PAT 0x12 layout (linked to EAT-P022/EAT-P023 in tblEcuSignalXRef); unverified on EAT-P018, where HC30-HC32 and HC35 returned dynamic 20-byte payloads",
                            _ => "HDS 0x60/0x61/0x62 layout; unverified on EAT-P018",
                        };
                        let _ = writeln!(out, "  Transmission: {summary} [{origin}]");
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
        // Separate comparisons use only adjacent cycles and a single validated
        // reply per PPID. Never fill gaps in the current cycle's own summary.
        let mut current = std::collections::HashMap::new();
        for ppid in [0x12, 0x21, 0xb5, 0xb6] {
            let mut matches = readings[first_reading..].iter().filter(|r| r.service == "info71" && r.ppid == ppid);
            let Some(frame) = matches.next().and_then(|r| r.rx.as_ref()) else { continue };
            if matches.next().is_some() { continue; }
            if let Some(before) = previous.get(&ppid) {
                let input = format!("pat {before} > {frame}");
                if let Ok(summary) = crate::service_check::inspect(&input) {
                    if as_json {
                        comparisons.push(json!({"from":cycle-1, "to":cycle, "ppid":format!("0x{ppid:02X}"),
                            "summary":summary, "service_check":input}));
                    } else {
                        let _ = writeln!(out, "PPID {ppid:02X} · cycles {cycle} → {}\n{summary}", cycle + 1);
                    }
                }
            }
            current.insert(ppid, frame.clone());
        }
        previous = current;
        let frames = readings[first_reading..].iter()
            .filter(|r| r.service == "info71" && matches!(r.ppid, 0x00 | 0x21 | 0xb5 | 0xb6 | 0x12 | 0x62 | 0xe1))
            .filter_map(|r| r.rx.as_deref()).collect::<Vec<_>>();
        if !frames.is_empty() {
            let input = format!("pat {}", frames.join(" | "));
            if let Ok(summary) = crate::service_check::inspect(&input) {
                if as_json {
                    cycle_reviews.push(json!({"cycle": cycle, "summary": summary, "service_check": input}));
                } else {
                    let _ = writeln!(out, "Offline review input: {input}");
                }
            }
        }
        if cycle + 1 < cycles && interval_ms > 0 {
            std::thread::sleep(Duration::from_millis(interval_ms));
            // Keep the module awake between polls. Only the HDS wake blob is re-sent when it goes unanswered:
            // after --iso9141-init that blob is not a valid slow-init replacement and could disturb the VAG KKL.
            if client.keep_awake().is_err() && slow_init.is_none() {
                let _ = client.wake();
            }
        }
    }

    let stop_tx = hex_spaced_upper(p.stop);
    if !as_json {
        let _ = writeln!(out, "TX {stop_tx}");
    }
    let stop_err = client.stop().err().map(|e| e.to_string());
    if !as_json {
        if let Some(ref err) = stop_err {
            eprintln!("warning: stop failed: {err}");
        }
    }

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
        let wake_tx: Vec<String> = if slow_init.is_some() {
            Vec::new()
        } else {
            diagh::split(p.wake)
                .map_err(|e| e.to_string())?
                .iter()
                .map(|m| hex_spaced_upper(m))
                .collect()
        };
        let slow_init_doc = slow_init.as_ref().map(|init| {
            json!({
                "address": format!("0x{:02X}", init.address),
                "kb1": format!("0x{:02X}", init.kb1),
                "kb2": format!("0x{:02X}", init.kb2),
                "echo_bytes": init.echo_bytes,
                "ready": format!("0x{:02X}", init.ready_byte()),
                "skipped_wake_blob": true,
            })
        });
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
        let mut doc = json!({
            "row": ROW,
            "system": "PAT",
            "protocol": "Honda DIAG-H",
            "inforead": format!("0x{INFOREAD:02X}"),
            "baud": baud,
            "cycles": cycles,
            "interval_ms": interval_ms,
            "wake": { "tx": wake_tx, "replies": wake_rx },
            "iso9141_init": slow_init_doc,
            "info72_requests": info72_doc,
            "readings": arr,
            "cycle_reviews": cycle_reviews,
            "cycle_comparisons": comparisons,
            "stop_tx": stop_tx,
        });
        if let Some(ref err) = stop_err {
            doc["stop_error"] = json!(err);
        }
        writeln!(out, "{}", serde_json::to_string_pretty(&doc).unwrap()).map_err(|e| e.to_string())?;
    }
    match stop_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

pub fn run<W: Write>(args: &[String], out: &mut W) -> Result<(), String> {
    let (mut port, mut ppids, mut info72, mut all, mut baud, mut cycles, mut interval_ms, mut log_path, mut as_json, mut iso9141_init) =
        (None::<String>, None::<Vec<u8>>, None::<Vec<(u8, u8, u8)>>, false, PAT_BAUD, 1usize, DEFAULT_INTERVAL_MS, None::<String>, false, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                writeln!(out, "{}", usage()).map_err(|e| e.to_string())?;
                return Ok(());
            }
            "--json" => as_json = true,
            "--all" => all = true,
            "--iso9141-init" => iso9141_init = true,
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
    let make = |path: &str| SerialLine::open_baud(path, baud).map_err(|e| format!("cannot open {path} at {baud} baud: {e}"));
    let mut line = make(&port)?;
    let slow_init = if iso9141_init {
        Some(line.iso9141_slow_init().map_err(|e| format!("ISO 9141-2 slow init failed: {e}"))?)
    } else {
        None
    };
    let opts = DriveOpts { ppids: &ppids, info72: &info72, baud, repeat, as_json, slow_init };
    match log_path {
        None => drive(PatClient::new(HalfDuplexLink::new(line, true)), opts, db.as_ref(), out),
        Some(path) => {
            let mut file = std::fs::File::create(&path).map_err(|e| format!("cannot create {path}: {e}"))?;
            if let Some(init) = &opts.slow_init {
                let _ = writeln!(
                    file,
                    "0.0000 INIT 5BAUD 33 (ISO 9141-2 slow init; RX 55 {:02X} {:02X}; TX {:02X} ~KB2; RX {:02X} ready, {} echo bytes ignored)",
                    init.kb1,
                    init.kb2,
                    !init.kb2,
                    init.ready_byte(),
                    init.echo_bytes
                );
                let _ = file.flush();
            }
            drive(PatClient::new(HalfDuplexLink::new(LoggedLine::new(line, file), true)), opts, db.as_ref(), out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    struct FakeLink {
        sent: Rc<RefCell<Vec<Vec<u8>>>>,
        replies: VecDeque<Vec<u8>>,
    }

    impl DiagHLink for FakeLink {
        fn send(&mut self, message: &[u8]) -> Result<(), DiagHError> {
            self.sent.borrow_mut().push(message.to_vec());
            Ok(())
        }
        fn recv(&mut self, _timeout: f64) -> Result<Option<Vec<u8>>, DiagHError> {
            Ok(self.replies.pop_front())
        }
    }

    fn fake_slow_link() -> (Rc<RefCell<Vec<Vec<u8>>>>, FakeLink) {
        let mut replies = VecDeque::new();
        replies.push_back(hex_bytes("05 0A 71 00 28 03 01 01 00 53"));
        let sent = Rc::new(RefCell::new(vec![]));
        (sent.clone(), FakeLink { sent, replies })
    }

    fn hex_bytes(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
    }

    fn opts(slow_init: Option<SlowInit>, as_json: bool) -> DriveOpts<'static> {
        DriveOpts {
            ppids: &[0x00],
            info72: &[],
            baud: PAT_BAUD,
            repeat: Repeat { cycles: 1, interval_ms: 0 },
            as_json,
            slow_init,
        }
    }

    #[test]
    fn slow_init_mode_skips_the_wake_blob_and_reports_the_handshake() {
        let init = SlowInit { address: 0x33, kb1: 0x08, kb2: 0x08, echo_bytes: 1 };
        let (_sent, link) = fake_slow_link();
        let mut out = vec![];
        drive(PatClient::new(link), opts(Some(init.clone()), false), None, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("ISO 9141-2 slow init address 0x33, key bytes 08 08 (echo 1), ready 0xCC; skipping row-133 wake-up"), "{text}");
        assert!(text.contains("ECU ID 2803010100"), "{text}");

        let (_sent, link) = fake_slow_link();
        let mut out = vec![];
        drive(PatClient::new(link), opts(Some(init), true), None, &mut out).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["iso9141_init"]["address"], "0x33");
        assert_eq!(v["iso9141_init"]["kb1"], "0x08");
        assert_eq!(v["iso9141_init"]["kb2"], "0x08");
        assert_eq!(v["iso9141_init"]["echo_bytes"], 1);
        assert_eq!(v["iso9141_init"]["ready"], "0xCC");
        assert_eq!(v["iso9141_init"]["skipped_wake_blob"], true);
        assert_eq!(v["wake"]["tx"].as_array().unwrap().len(), 0, "the HDS wake blob is skipped after slow init");
        assert_eq!(v["readings"][0]["packet"]["ecu_id"], "2803010100");
    }

    #[test]
    fn slow_init_mode_sends_only_reads_and_stop_after_the_handshake() {
        let init = SlowInit { address: 0x33, kb1: 0x08, kb2: 0x08, echo_bytes: 0 };
        let id_reply = hex_bytes("05 0A 71 00 28 03 01 01 00 53");
        let sent = Rc::new(RefCell::new(vec![]));
        // Two cycles: the first read answers, keep-awake gets no reply (the old code re-sent HDS's wake blob here),
        // then the second read answers.
        let link = FakeLink { sent: sent.clone(), replies: VecDeque::from(vec![id_reply.clone(), id_reply]) };
        let o = DriveOpts {
            ppids: &[0x00],
            info72: &[],
            baud: PAT_BAUD,
            repeat: Repeat { cycles: 2, interval_ms: 1 },
            as_json: false,
            slow_init: Some(init),
        };
        let mut out = vec![];
        drive(PatClient::new(link), o, None, &mut out).unwrap();
        let sent = sent.borrow();
        assert_eq!(sent[0], info71_request(0x00), "first frame after slow init is the INFO71 read, not a wake blob");
        assert_eq!(sent[1], pat_profile().keep_awake.to_vec());
        assert_eq!(sent[2], info71_request(0x00), "second cycle reads after the unanswered keep-awake");
        assert_eq!(sent.last().unwrap(), &pat_profile().stop.to_vec());
        for frame in sent.iter() {
            assert!(frame[0] == 0x45 || frame == &pat_profile().stop.to_vec(), "unexpected frame after slow init: {frame:02X?}");
        }
    }

    #[test]
    fn stop_error_does_not_drop_readings_or_json_output() {
        struct FailStopLink {
            replies: VecDeque<Vec<u8>>,
            stop: Vec<u8>,
        }
        impl DiagHLink for FailStopLink {
            fn send(&mut self, message: &[u8]) -> Result<(), DiagHError> {
                if message == self.stop.as_slice() {
                    return Err(DiagHError::Error("cable unplugged".into()));
                }
                Ok(())
            }
            fn recv(&mut self, _timeout: f64) -> Result<Option<Vec<u8>>, DiagHError> {
                Ok(self.replies.pop_front())
            }
        }

        let init = SlowInit { address: 0x33, kb1: 0x08, kb2: 0x08, echo_bytes: 0 };
        let id_reply = hex_bytes("05 0A 71 00 28 03 01 01 00 53");
        let link = FailStopLink { replies: VecDeque::from(vec![id_reply.clone()]), stop: pat_profile().stop.to_vec() };
        let mut out = vec![];
        let err = drive(PatClient::new(link), opts(Some(init.clone()), true), None, &mut out).unwrap_err();
        assert!(err.contains("cable unplugged"), "{err}");
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["readings"][0]["packet"]["ecu_id"], "2803010100");
        assert!(v["stop_error"].as_str().unwrap().contains("cable unplugged"), "{v}");

        let link = FailStopLink { replies: VecDeque::from(vec![id_reply]), stop: pat_profile().stop.to_vec() };
        let mut out = vec![];
        let err = drive(PatClient::new(link), opts(Some(init), false), None, &mut out).unwrap_err();
        assert!(err.contains("cable unplugged"), "{err}");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("ECU ID 2803010100"), "{text}");
    }
}
