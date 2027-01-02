//! Interpret supplied observations only. No adapter, file access or write policy.
//! HDS API values and reassembled diagnostic payloads use separate input formats.
use crate::{livedata::LiveData, pat, service_demo, service_signals};
use serde_json::{json, Value};

type ResultText = Result<String, &'static str>;
const FORMAT: &str = "Check the input format and number of readings.";
const HEX: &str = "Use two hexadecimal digits per byte.";

// VEHICLE.sub_ad99 / sub_a2c0 and IDAS event history groups.
// Inputs are physical response IDs and UDS payloads, after ISO-TP reassembly.
fn reply(id: &str, did: &str, data: &[&str]) -> ResultText {
    let (name, hi, lo) =
        match (id, did) {
            ("18DAF130", "4800") => ("EPS", 0x48, 0),
            ("18DAF126", "6000") => ("TPMS", 0x60, 0),
            ("18DAF128", "4000") => ("ABS/VSA", 0x40, 0),
            ("18DAF1B0", "A860") => ("IDAS history", 0xa8, 0x60),
            ("18DAF1B0", "A861") => ("IDAS history", 0xa8, 0x61),
            _ => return Err(
                "Check the physical response ID and requested DID. Gateway replies are excluded.",
            ),
        };
    if data == ["silent"] {
        return Ok(format!(
            "{name} {did} · No reply recorded. Equipment presence is unknown."
        ));
    }
    // Only NRC 78 permits another reply to the same request.
    if data.contains(&"/") {
        let mut replies = data.split(|word| *word == "/");
        let last = replies.next_back().ok_or(FORMAT)?;
        let mut pending = 0;
        for part in replies {
            if bytes(part)? != [0x7f, 0x22, 0x78] {
                return Err("Only a pending read response may precede another reply.");
            }
            pending += 1;
        }
        if last == ["silent"] {
            return Ok(format!(
                "{name} {did} · {pending} pending. No final reply recorded."
            ));
        }
        return Ok(format!(
            "{pending} pending before last observation. {}",
            reply(id, did, last)?
        ));
    }
    let bytes = bytes(data)?;
    let status = match bytes.as_slice() {
        [0x62, h, l, payload @ ..] if (*h, *l) == (hi, lo) && !payload.is_empty() => {
            let note = if did == "4800" {
                " No EPS signal definitions for this group."
            } else {
                ""
            };
            format!("{} data bytes. Communication only.{note}", payload.len())
        }
        [0x7f, 0x22, 0x78] => "Response pending. No final result.".into(),
        [0x7f, 0x22, 0x22] => "Conditions not correct (NRC 22).".into(),
        [0x7f, 0x22, 0x31] => "Request out of range (NRC 31).".into(),
        [0x7f, 0x22, code] => format!("Negative response {code:02X}."),
        _ => {
            return Err(
                "Expected a matching read reply with data or a three-byte negative response.",
            )
        }
    };
    Ok(format!("{name} {did} · {status}"))
}

fn bytes(words: &[&str]) -> Result<Vec<u8>, &'static str> {
    words
        .iter()
        .map(|s| {
            if s.len() != 2 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(HEX);
            }
            u8::from_str_radix(s, 16).map_err(|_| HEX)
        })
        .collect()
}

// DIAG-H row 133, EAT-P018 ECU row 12083. Payload sizes from the Element
// INFO71 captures. Never reinterpret the static 71 packet as temperature.
fn element(words: &[&str]) -> ResultText {
    // Only compare complete observations from the same supplied batch.
    if words.contains(&"|") {
        let mut output = Vec::new();
        let mut seen = Vec::new();
        for part in words.split(|s| *s == "|") {
            let packet = pat::parse_info71_reply(&bytes(part)?, None)
                .map_err(|_| "Each group needs a complete INFO71 reply.")?;
            if seen.contains(&packet.ppid) {
                return Err("Use one frame per group from a single cycle.");
            }
            seen.push(packet.ppid);
            output.push(element(part)?);
        }
        return Ok(output.join("\n"));
    }
    if words.iter().filter(|w| **w == ">").count() > 1 {
        let frames: Vec<_> = words.split(|w| *w == ">").collect();
        if frames.len() > 8 {
            return Err("Use at most eight successive Element replies.");
        }
        let mut result = Vec::new();
        for (index, pair) in frames.windows(2).enumerate() {
            let parts = [pair[0], &[">"], pair[1]].concat();
            result.push(format!(
                "Samples {} → {}\n{}",
                index + 1,
                index + 2,
                element(&parts)?
            ));
        }
        return Ok(result.join("\n"));
    }
    if let Some(i) = words.iter().position(|s| *s == ">") {
        let (before, after) = (&words[..i], &words[i + 1..]);
        let first = pat::parse_info71_reply(&bytes(before)?, None).map_err(|_| FORMAT)?;
        let second =
            pat::parse_info71_reply(&bytes(after)?, Some(first.ppid)).map_err(|_| FORMAT)?;
        if !matches!(first.ppid, 0x12 | 0x21 | 0xb5 | 0xb6)
            || first.payload.len() != second.payload.len()
            || first.payload.is_empty()
        {
            return Err("Compare two complete readings of the same 12, 21, B5 or B6 group.");
        }
        let mut report = format!("Before · {}\nAfter · {}", element(before)?, element(after)?);
        // EAT-P018 row 12083 links only B5/B6 fields. Ignore unrelated bits.
        if matches!(first.ppid, 0xb5 | 0xb6) {
            let a = pat::decode_packet(first.ppid, &first.payload);
            let b = pat::decode_packet(second.ppid, &second.payload);
            let mut changed = 0;
            for old in &a.fields {
                let new = b.field(old.symbol).ok_or(FORMAT)?;
                if old.raw != new.raw {
                    report.push_str(&format!(
                        "\n{} · {} → {}",
                        old.symbol,
                        old.display(),
                        new.display()
                    ));
                    changed += 1;
                }
            }
            if changed == 0 {
                report.push_str("\nNo mapped field changed.");
            }
        }
        return Ok(report);
    }
    // Compare paired observations without attributing an odometer to E1.
    if let Some(i) = words.iter().position(|s| *s == "/") {
        let b6 = pat::parse_info71_reply(&bytes(&words[..i])?, Some(0xb6))
            .map_err(|_| "Expected a complete B6 frame before /")?;
        let e1 = pat::parse_info71_reply(&bytes(&words[i + 1..])?, Some(0xe1))
            .map_err(|_| "Expected a complete E1 frame after /")?;
        if b6.payload.len() != 32 || e1.payload.len() != 10 {
            return Err(FORMAT);
        }
        let comparison = if b6.payload[5..7] == e1.payload[8..10] {
            "match"
        } else {
            "differ"
        };
        return Ok(format!(
            "B6 bytes 5–6 and E1 bytes 8–9 {comparison}. E1 mileage remains unverified."
        ));
    }
    let frame = bytes(words)?;
    let r = pat::parse_info71_reply(&frame, None)
        .map_err(|_| "Invalid INFO71 frame, length or checksum.")?;
    let p = pat::decode_packet(r.ppid, &r.payload);
    match (r.ppid, r.payload.len()) {
        (0x00, 5) => Ok(format!("A/T ID {}", p.ecu_id().ok_or(FORMAT)?)),
        (0x21, 10) => Ok(format!(
            "ATF {:.0} °C · sensor {:.3} V · VSP {:.0} km/h (unverified on EAT-P018). Observed thermal relationship on EAT-P018.",
            p.atf_temperature_c().ok_or(FORMAT)?,
            p.atf_voltage_v().ok_or(FORMAT)?,
            p.vehicle_speed_kmh().ok_or(FORMAT)?
        )),
        (0xb5, 32) => Ok(format!(
            "{} · Third pressure switch {}. Engaged gear is unverified.",
            p.gear().ok_or(FORMAT)?.display(),
            if p.third_pressure_switch().ok_or(FORMAT)? {
                "on"
            } else {
                "off"
            }
        )),
        (0xb6, 32) => Ok(format!(
            "Distance since battery connection · {}. Not total mileage.",
            p.field("ODOMTR_B").ok_or(FORMAT)?.display()
        )),
        (0x62, 20) => Ok(format!(
            "Possible stored snapshot. Source unverified. {}",
            p.transmission_summary().ok_or(FORMAT)?
        )),
        (0x12, 20) => Ok(format!(
            "Unverified transmission layout. {}",
            p.transmission_summary().ok_or(FORMAT)?
        )),
        (0xe1, 10) => Ok("E1 offsets 8 and 9 have no verified mileage definition.".into()),
        (_, 0) => Ok("Valid empty INFO71 reply. No readings.".into()),
        _ => Err("Unsupported PAT group or unexpected payload size."),
    }
}

fn number<T: std::str::FromStr>(s: &str) -> Result<T, &'static str> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(FORMAT);
    }
    s.parse().map_err(|_| FORMAT)
}

// COMMON_IDAS.DTCCheck (0x4fd7). HDS internal words only, never UDS DTC bytes.
fn camera(method: &str, codes: &[&str]) -> ResultText {
    if !matches!(method, "static" | "dynamic") || !(1..=20).contains(&codes.len()) {
        return Err(FORMAT);
    }
    let mut blocked = false;
    for code in codes {
        if code.len() != 8 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(FORMAT);
        }
        blocked |= matches!(code.to_ascii_uppercase().as_str(), "490000F0" | "510000F0")
            || (method == "dynamic" && code.eq_ignore_ascii_case("540060AA"));
    }
    Ok(if blocked {
        "HDS blocks this aiming method for the supplied codes."
    } else {
        "No listed blocker in this sample. Setup and physical alignment remain unverified."
    }
    .into())
}

// VEHICLE.sub_ad99 requests at most 49 response addresses. An unsuccessful
// upload skips fallback entirely. This reproduces the menu decision only.
fn wake(words: &[&str]) -> ResultText {
    let addresses = match words {
        ["failed"] => {
            return Ok("Wake collection failed. HDS skips the missing-address checks.".into())
        }
        ["empty"] => Vec::new(),
        values if (1..=49).contains(&values.len()) => bytes(values)?,
        _ => return Err(FORMAT),
    };
    let missing = [
        (0x30, "30 EPS"),
        (0x26, "26 TPMS"),
        (0xd8, "D8 AVAS"),
        (0x28, "28 ABS/VSA"),
    ]
    .into_iter()
    .filter_map(|(addr, name)| (!addresses.contains(&addr)).then_some(name))
    .collect::<Vec<_>>();
    if missing.is_empty() {
        Ok("All four addresses responded. Wake replies do not establish data availability.".into())
    } else {
        Ok(format!(
            "HDS fallback order · {}. Missing replies cannot establish equipment absence.",
            missing.join(", ")
        ))
    }
}

pub(crate) fn inspect(line: &str) -> ResultText {
    if line.len() > 1024 || !line.is_ascii() {
        return Err(FORMAT);
    }
    let words: Vec<_> = line.split_ascii_whitespace().collect();
    let result = match words.as_slice() {
        ["wake", responders @ ..] => return wake(responders),
        ["pat", frame @ ..] if (5..=255).contains(&frame.len()) => return element(frame),
        ["reply", id, did, data @ ..] if !data.is_empty() => {
            return reply(&id.to_ascii_uppercase(), &did.to_ascii_uppercase(), data)
        }
        // IDAS_app static and dynamic paths consume distinct 10-byte API buffers.
        ["camera", "states", method, data @ ..]
            if matches!(*method, "static" | "dynamic") && data.len() == 21 && data[10] == "/" =>
        {
            service_demo::camera(
                *method == "dynamic",
                &bytes(&data[..10])?,
                &bytes(&data[11..])?,
            )
        }
        // PUH_MAIN.Sect_670_01 reads offset 40 only after a valid zero at 32.
        ["hood", "status", "?"] => service_demo::hood(None, None),
        ["hood", "status", "0", second] => {
            let b = if *second == "?" {
                None
            } else {
                Some(number(second)?)
            };
            service_demo::hood(Some(0), b)
        }
        ["hood", "status", first] => {
            let a = number(first)?;
            if a == 0 {
                return Err("Supply the second status or ? after zero.");
            }
            service_demo::hood(Some(a), None)
        }
        // EAT_SOL_TST.sub_19246 uses a fresh error read after mode 132.
        ["cvt", "abort", "132", "?"] => "Learning stopped. The fresh error reading is unavailable.",
        ["cvt", "abort", "132", code] => {
            let code: u8 = number(code)?;
            return Ok(format!(
                "Learning stopped · PCLNERR {code} · {}",
                crate::scfl::pclnerr_text(code)
            ));
        }
        ["camera", method, codes @ ..] => return camera(method, codes),
        ["reset", notice, shift, rpm, speed] if matches!(*notice, "accepted" | "declined") => {
            let park = match *shift {
                "P" | "N" => Some(true),
                "unknown" => None,
                "D" | "R" => Some(false),
                _ => return Err(FORMAT),
            };
            service_demo::reset(*notice == "accepted", park, number(rpm)?, number(speed)?)
        }
        ["throttle", shift, rpms @ ..]
            if (1..=4).contains(&rpms.len()) && matches!(*shift, "P" | "N" | "D" | "R") =>
        {
            let speeds: Vec<u32> = rpms.iter().map(|s| number(s)).collect::<Result<_, _>>()?;
            if speeds[..speeds.len() - 1].contains(&0) {
                return Err("Stop the sample sequence at the first zero RPM reading.");
            }
            if speeds.len() < 4 && !speeds.contains(&0) {
                "No zero RPM reading yet. The engine stop check is incomplete."
            } else {
                service_demo::throttle(&speeds, matches!(*shift, "P" | "N"))
            }
        }
        // EAT_SOL_TST.sub_195fe and sub_194f2. Each timer restarts at the phase boundary.
        ["cvt", temp, first, seconds, second, elapsed, flag] => {
            let tw: u8 = number(temp)?;
            let stages = [
                (number(first)?, number(seconds)?),
                (number(second)?, number(elapsed)?),
            ];
            let stored = match *flag {
                "1" => Some(true),
                "0" => Some(false),
                "?" => None,
                _ => return Err(FORMAT),
            };
            if !(80..=105).contains(&tw) {
                "CVT TW is outside the HDS range of 80–105 °C."
            } else if stages[0].0 != 32 && stages[0].0 != 132 && stages[0].1 <= 65 {
                "The first sample did not reach mode 32. The second stage cannot be evaluated."
            } else {
                service_demo::clutch(&stages, stored)
            }
        }
        // PUH_UTILITIES.Preparation retries failed reads and value 3. Do not
        // carry that rule into PUH_MAIN.Sect_670_01, which uses a different test.
        ["hood", samples @ ..] if (1..=16).contains(&samples.len()) => {
            let mut outcome = None;
            for sample in samples {
                if outcome.is_some() {
                    return Err("Unexpected reading after preparation ended.");
                }
                if *sample == "?" {
                    continue;
                }
                outcome = match number::<u8>(sample)? {
                    3 => None,
                    0 => Some("Preparation returned zero. Hood operation and deployment status remain unknown."),
                    _ => Some("HDS stops preparation on this nonzero value."),
                };
            }
            outcome.unwrap_or("Only failed or busy readings. Preparation remains unresolved.")
        }
        _ => return Err(FORMAT),
    };
    Ok(result.into())
}

// One physical response in compact capture notation. Require a single source,
// ordered ISO-TP fragments and exact completion before decoding any signal.
fn service_payload(system: &str, words: &[&str]) -> Result<(Option<u32>, Vec<u8>), &'static str> {
    if !words.iter().any(|w| w.contains('#')) {
        return Ok((None, bytes(words)?));
    }
    const BAD: &str =
        "Use one complete ordered response from the selected ECU. Omit requests and flow control.";
    let mut rx = crate::probes::profile_from_capture::Reassembly::default();
    let mut source = None;
    let mut started = false;
    for (i, word) in words.iter().enumerate() {
        let (id, data) = word.split_once('#').ok_or(BAD)?;
        if id.len() != 8
            || data.is_empty()
            || data.len() > 16
            || data.len() % 2 != 0
            || !id
                .bytes()
                .chain(data.bytes())
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(BAD);
        }
        let addr = u32::from_str_radix(id, 16).map_err(|_| BAD)?;
        if !matches!(
            (system, addr),
            ("CANFI", 0x18daf10e | 0x18daf110)
                | ("CANCVT", 0x18daf10e | 0x18daf11e)
                | ("CANSRS", 0x18daf153)
                | ("IDAS", 0x18daf1b0)
        ) || *source.get_or_insert(addr) != addr
        {
            return Err(BAD);
        }
        let frame = (0..data.len())
            .step_by(2)
            .map(|j| u8::from_str_radix(&data[j..j + 2], 16).map_err(|_| BAD))
            .collect::<Result<Vec<_>, _>>()?;
        // A pending response to ReadDataByIdentifier may precede the data.
        // The address is pinned above, including for every pending frame.
        if !started && frame.starts_with(&[3, 0x7f, 0x22, 0x78]) {
            continue;
        }
        if (!started && frame[0] >> 4 > 1) || (started && frame[0] >> 4 != 2) {
            return Err(BAD);
        }
        started = true;
        if let Some(payload) = rx.feed(&frame) {
            if i + 1 != words.len() {
                return Err(BAD);
            }
            return Ok((source, payload));
        }
    }
    Err(BAD)
}

// HDS can_packets.size excludes the positive response SID and DID.
// Decode only service symbols, with the same converters as live monitoring.
pub(crate) fn review(line: &str, live: &LiveData) -> ResultText {
    if line.len() > 1024 || !line.is_ascii() {
        return Err(FORMAT);
    }
    let mut words = line.split_ascii_whitespace();
    if words.next() != Some("packet") {
        return inspect(line);
    }
    let system = words.next().ok_or(FORMAT)?;
    if service_signals::context(system).is_empty() {
        return Err(FORMAT);
    }
    let data: Vec<_> = words.collect();
    let mut parts = data.split(|word| *word == "/");
    let (source, first) = service_payload(system, parts.next().ok_or(FORMAT)?)?;
    let [0x62, hi, lo, payload @ ..] = first.as_slice() else {
        return Err(FORMAT);
    };
    let did = i64::from(u16::from_be_bytes([*hi, *lo]));
    let size: i64 = live
        .database()
        .query_one(
            "SELECT size FROM can_packets WHERE system=? AND did=?",
            rusqlite::params![system, did],
            |r| r.get(0),
        )
        .ok_or(FORMAT)?;
    if payload.len() as i64 != size {
        return Err("Expected one complete HDS data group without padding.");
    }
    let second = match parts.next() {
        None => None,
        Some(words) => {
            let (other, payload) = service_payload(system, words)?;
            if source != other {
                return Err("Compare replies from the same source and format.");
            }
            Some(payload)
        }
    };
    if parts.next().is_some()
        || second
            .as_ref()
            .is_some_and(|v| v.len() != first.len() || !v.starts_with(&first[..3]))
    {
        return Err("Compare two complete replies for the same DID.");
    }
    let mut rows = Vec::new();
    for signal in live
        .signals(system, did)
        .iter()
        .filter(|s| service_signals::selected(system, did as u32, &s.symbol))
    {
        let describe = |data: &[u8]| {
            let reading = signal.decode(data);
            let mut text = reading.display();
            if let Some(note) =
                service_signals::note(system, did as u32, &signal.symbol, reading.value).or_else(
                    || {
                        service_signals::condition(
                            system,
                            did as u32,
                            &signal.symbol,
                            &reading.unit,
                            reading.value,
                        )
                    },
                )
            {
                text.push_str(" · ");
                text.push_str(note);
            }
            text
        };
        let mut row = format!("{} · {}", signal.symbol, describe(payload));
        if let Some(v) = &second {
            row.push_str(&format!(" → {}", describe(&v[3..])));
        }
        rows.push(row);
    }
    // HDS can_signal_parts CANCVT 2340, EAT_SOL_TST CVT_SCFL.
    // The second sample is user-supplied. It does not prove an ignition cycle.
    if let ("CANCVT", 0x2340, Some(next)) = (system, did, &second) {
        let after = &next[3..];
        if payload[23] & after[23] & 0x40 != 0 {
            rows.push("PBFBSS was already set. These readings cannot establish a new save.".into());
        }
        if payload[24] == 132 {
            rows.push(format!(
                "Abort follow-up · PCLNERMD {} · PCLNERR {}. A later error value cannot reverse the recorded abort.",
                after[25], after[26]
            ));
        }
    }
    if rows.is_empty() {
        return Err("No service readings for this group.");
    }
    Ok(format!(
        "{system} {did:04X}\n{}\n{}",
        rows.join("\n"),
        service_signals::context(system)
    ))
}

pub(crate) fn response(line: &str, live: &LiveData) -> Value {
    match review(line, live) {
        Ok(result) => json!({"result":result, "valid":true}),
        Err(message) => json!({"result":message, "valid":false}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_decisions_are_bounded_and_separate() {
        for (line, expected) in [
            ("reset declined P 0 0", "warning"),
            ("reset accepted P 0 1", "stopped"),
            ("reset accepted unknown 0 0", "unconfirmed"),
            ("throttle P 900 800 700 0", "cannot verify"),
            ("throttle D 0", "shift"),
            ("cvt 79 32 1 130 1 1", "outside"),
            ("cvt 80 32 65 130 200 1", "complete after restart"),
            ("cvt 105 32 65 132 201 1", "timed out"),
            ("cvt 106 32 65 130 200 1", "outside"),
            ("cvt 90 130 1 32 1 1", "cannot be evaluated"),
            ("camera static 540060aa", "No listed"),
            ("camera dynamic 540060aa", "blocks"),
            ("camera static 990060aa 490000f0", "blocks"),
            ("hood ? 3 3", "unresolved"),
            ("hood ? 3 0", "unknown"),
            ("hood 255", "stops"),
        ] {
            assert!(inspect(line).unwrap().contains(expected), "{line}");
        }
        for bad in [
            "hood 0 1",
            "hood 256",
            "throttle P 0 0",
            "throttle P 1 2 3 4 0",
            "camera dynamic 540060",
            "reset accepted P 0 -1",
            "cvt 90 32 1 130 1 2",
            "hood ３",
        ] {
            assert!(inspect(bad).is_err(), "{bad}");
        }
        assert!(inspect(&format!("camera static {}", "510000F0 ".repeat(21))).is_err());
        assert!(inspect(&"a".repeat(1025)).is_err());
    }

    #[test]
    fn receive_only_capture_input_rejects_mixed_and_incomplete_exchanges() {
        let a = "18DAF1B0#100B62A800000000";
        let b = "18DAF1B0#210030000000";
        let decode = |words: &[&str]| service_payload("IDAS", words);
        assert_eq!(
            decode(&[a, b]).unwrap().1,
            [98, 168, 0, 0, 0, 0, 0, 48, 0, 0, 0]
        );
        assert_eq!(
            decode(&["18DAF1B0#0662A83000010055"]).unwrap().1,
            [98, 168, 48, 0, 1, 0]
        );
        let pending = "18DAF1B0#037F227855555555";
        assert_eq!(decode(&[pending, pending, a, b]), decode(&[a, b]));
        for bad in [
            vec![pending],
            vec![pending, b],
            vec![a, pending, b],
            vec!["18DAF153#037F2278", a, b],
            vec!["18DAF1B0#037F3178", a, b],
            vec!["18DAF1B0#037F2231", a, b],
            vec![a],
            vec![b],
            vec![a, b, b],
            vec![a, a, b],
            vec![a, "18DAF1B0#220030000000"],
            vec![a, "18DAF153#210030000000"],
            vec!["18DAB0F1#0322A830"],
            vec!["18DAF1B0#0662A83000"],
        ] {
            assert!(decode(&bad).is_err());
        }
    }

    #[test]
    fn offline_status_inputs_follow_the_selected_branch() {
        assert!(inspect("hood status 0 3").unwrap().contains("selects"));
        assert!(inspect("hood status 0 ?").unwrap().contains("unknown"));
        assert!(inspect("hood status 0 0").unwrap().contains("skips"));
        assert!(inspect("cvt abort 132 10")
            .unwrap()
            .contains("vehicle has moved"));
        for invalid in [
            "hood status 0",
            "hood status 1 0",
            "hood status ? 0",
            "cvt abort 130 10",
            "cvt abort 132 256",
            "camera states dynamic 01 / 03",
        ] {
            assert!(inspect(invalid).is_err(), "{invalid}");
        }
        let data = "00 00 00 00 00 80 7F 00 00 00 / 00 00 00 00 00 A3 7F 00 00 00";
        assert!(inspect(&format!("camera states static {data}"))
            .unwrap()
            .contains("expected state"));
        assert!(inspect(&format!("camera states dynamic {data}"))
            .unwrap()
            .contains("Preparation"));
    }

    #[test]
    fn paired_pat_reads_compare_only_checked_data() {
        let frame = |ppid: u8, size: usize, i: usize, value: u8| {
            let mut data = vec![0; size + 2];
            data[0] = 0x71;
            data[1] = ppid;
            data[i + 2] = value;
            crate::hexfmt::hex_spaced_upper(&crate::diagh::build(5, &data).unwrap())
        };
        let speed = frame(0x12, 20, 17, 10);
        let pair = inspect(&format!("pat {speed} > {speed}")).unwrap();
        assert!(pair.contains("Unverified") && pair.contains("Nc countershaft"));
        assert!(inspect(&format!("pat {speed} > {}", frame(0x12, 19, 0, 0))).is_err());
        let b6 = frame(0xb6, 32, 6, 10);
        let b5 = frame(0xb5, 32, 1, 2);
        let mut changed = vec![0x71, 0xb5];
        changed.resize(34, 0);
        changed[3] = 2;
        changed[10] = 4;
        let switch = crate::hexfmt::hex_spaced_upper(&crate::diagh::build(5, &changed).unwrap());
        assert!(inspect(&format!("pat {b5} > {switch}"))
            .unwrap()
            .contains("OP3SW_B ·"));
        assert!(inspect(&format!("pat {b6} > {b6}"))
            .unwrap()
            .contains("No mapped field changed"));
        let temp = frame(0x21, 10, 0, 50);
        assert!(inspect(&format!("pat {temp} > {temp}"))
            .unwrap()
            .contains("After · ATF"));
        assert!(inspect(&format!("pat {temp} > {temp} > {temp}"))
            .unwrap()
            .contains("Samples 2 → 3"));
        assert!(inspect(&format!("pat {temp} > {temp} > {b6}")).is_err());
        assert!(inspect(&format!("pat {temp} > {b6}")).is_err());
        assert!(inspect(&format!("pat {temp} > 05 05 71 21 00")).is_err());
        for (size, byte, expected) in [(10, 10, "match"), (10, 11, "differ"), (9, 10, "")] {
            let e1 = frame(0xe1, size, 8, 0);
            let e1 = if size == 10 {
                frame(0xe1, size, 9, byte)
            } else {
                e1
            };
            let actual = inspect(&format!("pat {b6} / {e1}"));
            if size == 10 {
                assert!(actual.unwrap().contains(expected));
            } else {
                assert!(actual.is_err());
            }
            assert!(inspect(&format!("pat {e1} / {b6}")).is_err());
        }
        assert!(inspect(&format!("pat {}", frame(0x62, 20, 1, 0)))
            .unwrap()
            .contains("snapshot"));
        assert!(inspect(&format!("pat {}", frame(0x71, 10, 1, 0))).is_err());
    }

    #[test]
    fn wake_upload_failure_is_distinct_from_no_responders() {
        assert!(inspect("wake failed").unwrap().contains("skips"));
        assert!(inspect("wake empty")
            .unwrap()
            .contains("30 EPS, 26 TPMS, D8 AVAS, 28 ABS/VSA"));
        assert!(inspect("wake 0E 30 53 60 D9")
            .unwrap()
            .contains("26 TPMS, D8 AVAS, 28 ABS/VSA"));
        assert!(inspect("wake 30 26 D8 28").unwrap().contains("All four"));
        assert!(inspect(&format!("wake {}", "30 ".repeat(50))).is_err());
    }

    #[test]
    fn read_evidence_is_specific_to_the_requested_group() {
        let eps = format!("reply 18daf130 4800 62 48 00 {}", "00 ".repeat(56));
        assert!(inspect(&eps).unwrap().contains("56 data bytes"));
        for (line, expected) in [
            ("reply 18DAF1B0 A861 7f 22 22", "Conditions"),
            ("reply 18DAF126 6000 7F 22 78", "pending"),
            ("reply 18DAF128 4000 7F 22 31", "out of range"),
        ] {
            assert!(inspect(line).unwrap().contains(expected));
        }
        for bad in [
            "reply 18DAF1EF 4000 62 40 00 01",
            "reply 18DAF128 4000 62 60 00 01",
            "reply 18DAF126 6000 62 60 00",
            "reply 18DAF1B0 A860 7F 22 22 00",
            "pat 05 05 71 10 +5",
        ] {
            assert!(inspect(bad).is_err(), "{bad}");
        }
    }
}
