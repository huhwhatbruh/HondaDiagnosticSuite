//! `hondascan-twin`: drive the stateful 2015 Accord digital twin without a car.
//!
//! JSON lines on stdin, one JSON reply per line on stdout (the same plant `sim:accord2015-twin` serves on the
//! simulated CAN bus). Time only moves when a `step` command says so, so scenarios are deterministic:
//!
//!   {"op":"state"}                          -> {"ok":true,"state":{speed_kmh,rpm,coolant_c,...}}
//!   {"op":"step","seconds":1.0}             -> advance the plant (bounded sub-steps), then the state
//!   {"op":"auto","on":true|false}           -> autonomous route on/off
//!   {"op":"ignition","on":true|false}       -> engine on/off
//!   {"op":"throttle","pct":30.0}            -> manual accelerator (leaves the autonomous route)
//!   {"op":"brake","pct":80.0}               -> manual brake (leaves the autonomous route)
//!   {"op":"gear","gear":"D"}                -> P/R/N/D/S
//!   {"op":"drive","throttle":30,"brake":0,"gear":"D"}
//!   {"op":"values","did":"2610"}            -> raw overlay writes the twin answers for that DID
//!   {"op":"replay","profile":"accord2015_gd101_j2534_drive_home"}
//!                                            -> follow a recorded drive instead of the route
//!   {"op":"fidelity","frames":"frames.log"} -> score a local recording directly (also works with replay)
//!   {"op":"fidelity"}                        -> replay that drive through a fresh plant and score the
//!                                               plant's channels against the recording (per-channel MAE)
//!   {"op":"reset"}                          -> back to the initial stopped, engine-running twin
//!   {"op":"quit"}                           -> {"ok":true} and exits
//!
//! Every field is a modelled/derived simulation value (see `src/twin.rs`); this binary opens no adapter.
use hondascan::twin::{new_twin, replay_fidelity, Gear, ReplayTrace, TwinState};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const USAGE: &str = "usage: hondascan-twin [--help]\nJSON lines on stdin/stdout; see the doc comment in src/bin/hondascan-twin.rs";

fn number(v: &Value, key: &str, default: Option<f64>) -> Result<f64, String> {
    match v.get(key) {
        Some(x) => x.as_f64().filter(|f| f.is_finite()).ok_or_else(|| format!("{key} must be a finite number")),
        None => default.ok_or_else(|| format!("{key} is required")),
    }
}

fn bool_of(v: &Value, key: &str) -> Result<bool, String> {
    v.get(key).and_then(Value::as_bool).ok_or_else(|| format!("{key} must be true or false"))
}

fn recording(v: &Value) -> Result<ReplayTrace, String> {
    if let Some(frames) = v.get("frames") {
        if v.get("profile").is_some() { return Err("choose frames or profile".into()); }
        let path = frames.as_str().ok_or("frames must be a file path")?;
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        return ReplayTrace::from_frames(std::io::BufReader::new(file));
    }
    match v.get("profile") {
        Some(p) => ReplayTrace::load(p.as_str().ok_or("profile must be a string")?),
        None => ReplayTrace::load("accord2015_gd101_j2534_drive_home"),
    }
}

fn answer(v: &Value, st: &mut TwinState) -> Result<(Value, bool), String> {
    let op = v.get("op").and_then(Value::as_str).ok_or("op must be a string")?;
    match op {
        "state" => Ok((json!({"ok": true, "state": st.summary_json()}), false)),
        "step" => {
            let seconds = number(v, "seconds", Some(1.0))?;
            if !(0.0..=3600.0).contains(&seconds) {
                return Err("seconds must be in 0..=3600".into());
            }
            st.advance(seconds);
            Ok((json!({"ok": true, "state": st.summary_json()}), false))
        }
        "auto" => {
            st.set_auto(bool_of(v, "on")?);
            Ok((json!({"ok": true, "state": st.summary_json()}), false))
        }
        "ignition" => {
            st.set_ignition(bool_of(v, "on")?);
            Ok((json!({"ok": true, "state": st.summary_json()}), false))
        }
        "throttle" => {
            st.set_throttle(number(v, "pct", None)?);
            Ok((json!({"ok": true, "state": st.summary_json()}), false))
        }
        "brake" => {
            st.set_brake(number(v, "pct", None)?);
            Ok((json!({"ok": true, "state": st.summary_json()}), false))
        }
        "gear" => {
            let g = v.get("gear").and_then(Value::as_str).and_then(Gear::parse).ok_or("gear must be one of P, R, N, D, S")?;
            st.set_gear(g);
            Ok((json!({"ok": true, "state": st.summary_json()}), false))
        }
        "drive" => {
            if let Some(x) = v.get("throttle") {
                st.set_throttle(x.as_f64().filter(|f| f.is_finite()).ok_or("throttle must be a finite number")?);
            }
            if let Some(x) = v.get("brake") {
                st.set_brake(x.as_f64().filter(|f| f.is_finite()).ok_or("brake must be a finite number")?);
            }
            if let Some(g) = v.get("gear") {
                let g = g.as_str().and_then(Gear::parse).ok_or("gear must be one of P, R, N, D, S")?;
                st.set_gear(g);
            }
            Ok((json!({"ok": true, "state": st.summary_json()}), false))
        }
        "values" => {
            let did = match v.get("did") {
                Some(Value::Number(n)) => n
                    .as_u64()
                    .and_then(|x| u16::try_from(x).ok())
                    .ok_or("did number must be an integer 0..65535")?,
                Some(Value::String(s)) => {
                    let hex = s.trim();
                    let hex = hex.strip_prefix("0x").or_else(|| hex.strip_prefix("0X")).unwrap_or(hex);
                    u16::from_str_radix(hex, 16).map_err(|_| "did must be hex like \"2610\"")?
                }
                _ => return Err("did must be a hex string like \"2610\" or a number".into()),
            };
            let vals: serde_json::Map<String, Value> = st
                .values(did)
                .into_iter()
                .map(|((_, off), bytes)| (off.to_string(), Value::String(bytes.iter().map(|b| format!("{b:02x}")).collect())))
                .collect();
            Ok((json!({"ok": true, "did": format!("{did:04X}"), "values": vals}), false))
        }
        "replay" => {
            let trace = recording(v)?;
            st.set_replay(trace);
            Ok((json!({"ok": true, "replaying": true, "state": st.summary_json()}), false))
        }
        "fidelity" => {
            let trace = recording(v)?;
            Ok((json!({"ok": true, "report": replay_fidelity(&trace)}), false))
        }
        "reset" => {
            *st = TwinState::new();
            st.use_wall(false);
            Ok((json!({"ok": true, "state": st.summary_json()}), false))
        }
        "quit" => Ok((json!({"ok": true}), true)),
        other => Err(format!("unknown op {other:?}")),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return;
    }
    if !args.is_empty() {
        eprintln!("hondascan-twin: unknown argument {:?}\n{USAGE}", args[0]);
        std::process::exit(2);
    }
    let twin = new_twin();
    {
        let mut st = twin.lock().unwrap();
        st.use_wall(false);
    }
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    for line in stdin.lock().lines().map_while(Result::ok) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (reply, quit) = match serde_json::from_str::<Value>(line) {
            Ok(v) => match answer(&v, &mut twin.lock().unwrap()) {
                Ok((r, q)) => (r, q),
                Err(e) => (json!({"ok": false, "error": e}), false),
            },
            Err(e) => (json!({"ok": false, "error": format!("invalid JSON: {e}")}), false),
        };
        let _ = writeln!(out, "{reply}");
        let _ = out.flush();
        if quit {
            break;
        }
    }
}
