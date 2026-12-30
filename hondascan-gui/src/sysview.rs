//! One system's live data as the System screen shows it: pinned gauges on top, then every signal grouped by data identifier,
//! searchable. Only open groups and pinned signals are read, so narrowing the view speeds up the update rate; one group starts
//! open (see `default_open`), not all of them: over an ELM adapter every extra group costs a bus exchange per update.
//! This is the state and decisions; QML only draws the JSON `to_json` makes.
#[path = "../../hondascan/src/service_signals.rs"]
mod service_signals;
use crate::api::{Catalog, Ecu, SignalDef};
use crate::format::{convert, display, state_off, state_on};
use crate::live::Live;
use crate::names::{explain, friendly};
use crate::ranges::{scale_for, tone_of, Tone};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;

pub type Key = (u32, usize);

/// What a figure the car cannot give while it stands still shows instead of a stale number.
pub const NOT_WHILE_STOPPED: &str = "not valid while stopped";

pub struct SysView {
    pub ecu: Ecu,
    pub cat: Arc<Catalog>,
    pub live: Live,
    query: String,
    reference: Vec<(Key, Value)>,
    opened: Option<HashSet<u32>>, // None: `default_open`
    running: bool,
    pins: Option<Vec<Key>>,       // None: the system's defaults
}

/// One live figure as QML draws it: the value and text in display units, its gauge scale and its tone (0 normal, 1 warn, 2 fault).
pub fn figure(sym: &str, unit: &str, raw: Option<&Value>) -> Value {
    let (text, shown) = display(raw, unit);
    let num = raw.and_then(crate::api::num);
    let scale = scale_for(sym, unit);
    let tone = match tone_of(scale.and_then(|s| s.2), num) { Tone::Data => 0, Tone::Warn => 1, Tone::Fault => 2 };
    json!({ "v": num.map(|x| convert(x, unit).0), "text": text, "unit": shown, "min": scale.map(|s| s.0), "max": scale.map(|s| s.1), "tone": tone })
}

/// What a sparkline can show: at most `SPARK_POINTS` readings (every n-th, the newest kept), to two decimals; its scale is its own, so
/// the unit does not matter.
const SPARK_POINTS: usize = 40;

fn thin(h: Option<&std::collections::VecDeque<f32>>) -> Vec<f64> {
    let Some(h) = h else { return Vec::new() };
    let step = h.len().div_ceil(SPARK_POINTS).max(1);
    let mut v: Vec<f64> = h.iter().rev().step_by(step).map(|x| (f64::from(*x) * 100.0).round() / 100.0).collect();
    v.reverse();
    v
}

/// Whether the car is standing: the vehicle speed signal reads 0.
pub fn is_stopped(cat: &Catalog, live: &Live) -> bool { cat.find("VSP").is_some_and(|(d, i, _)| live.number(d, i) == Some(0.0)) }

fn signal_note(system: &str, did: u32, symbol: &str, value: Option<f64>) -> Option<String> {
    service_signals::note(system, did, symbol, value).map(String::from).or_else(|| explain(symbol, value))
}

/// One signal as QML draws it (a row, a tile or a gauge): its figure, names, state, note, history.
pub fn signal_json(cat: &Catalog, live: &Live, did: u32, i: usize, stopped: bool, detail: bool) -> Value {
    let def = &cat.dids.iter().find(|d| d.did == did).map(|d| &d.signals[i]).expect("a signal of the catalog");
    let named = friendly(def);
    let raw = live.value(did, i);
    let hidden = stopped && def.invalid_stopped;
    let mut f = figure(&def.symbol, &def.unit, if hidden { None } else { raw });
    let state = raw.and_then(Value::as_str).map_or("", |s| if state_on(s) { "on" } else if state_off(s) { "off" } else { "" });
    let note = if hidden { Some(NOT_WHILE_STOPPED.to_string()) } else {
        let value = raw.and_then(crate::api::num);
        service_signals::condition(&cat.system, did, &def.symbol, &def.unit, value)
            .map(String::from).or_else(|| signal_note(&cat.system, did, &def.symbol, value))
    };
    let hist = thin(live.history(did, i));
    let o = f.as_object_mut().expect("an object");
    o.insert("did".into(), json!(did));
    o.insert("i".into(), json!(i));
    o.insert("symbol".into(), json!(def.symbol));
    o.insert("name".into(), json!(named.name));
    if detail {
        o.insert("about".into(), json!(named.about));
        o.insert("raw".into(), json!(named.raw));
    }
    o.insert("is_text".into(), json!(raw.is_some_and(Value::is_string)));
    o.insert("state".into(), json!(state));
    o.insert("note".into(), json!(note));
    o.insert("hidden".into(), json!(hidden));
    o.insert("hist".into(), json!(hist));
    f
}

impl SysView {
    pub fn new(ecu: Ecu, cat: Arc<Catalog>, pins: Option<Vec<Key>>) -> Self {
        let live = Live::new(Vec::new());
        let mut v = SysView { ecu, cat, live, reference: Vec::new(), query: String::new(), opened: None, running: true, pins };
        v.sync_polled();
        v
    }

    fn default_pins(&self) -> Vec<Key> {
        let syms: &[&str] = if self.ecu.system_type == "CVT" { &["NDR", "NDN", "TATF", "RATIO"] } else { &["NE", "VSP", "ECT", "VB"] };
        syms.iter().filter_map(|s| self.cat.find(s).map(|f| (f.0, f.1))).collect()
    }

    pub fn pins(&self) -> Vec<Key> { self.pins.clone().unwrap_or_else(|| self.default_pins()) }

    fn needle(&self) -> String { self.query.trim().to_lowercase() }
    fn searching(&self) -> bool { self.needle().chars().count() >= 2 }

    // HDS can_signal_parts, scoped to the data groups used by each application.
    fn service_signal(&self, did: u32, symbol: &str) -> bool {
        service_signals::selected(&self.cat.system, did, symbol)
    }

    fn matches(&self, did: u32, s: &SignalDef) -> bool {
        if self.query == "@service" { return self.service_signal(did, &s.symbol); }
        let q = self.needle();
        q.is_empty() || s.symbol.to_lowercase().contains(&q) || s.description.to_lowercase().contains(&q)
            || friendly(s).name.to_lowercase().contains(&q) || format!("{did:04x}").contains(&q)
    }

    /// The groups with a signal that matches the search, each with its matching signals' positions.
    fn groups(&self) -> Vec<(u32, Vec<usize>)> {
        self.cat.dids.iter().filter_map(|d| {
            let v: Vec<usize> = d.signals.iter().enumerate().filter(|(_, s)| self.matches(d.did, s)).map(|(i, _)| i).collect();
            (!v.is_empty()).then_some((d.did, v))
        }).collect()
    }

    /// What is open until someone opens or closes a group: while searching, every group with a match (so the results are
    /// visible); otherwise the group of the system's first default gauge, which is polled for the gauge anyway (the first
    /// group in the list is usually the ECU's identification bytes).
    fn open_set(&self, groups: &[(u32, Vec<usize>)]) -> HashSet<u32> {
        if let Some(o) = &self.opened { return o.clone(); }
        if self.searching() { return groups.iter().map(|g| g.0).collect(); }
        self.default_pins().first().map(|k| k.0)
            .or_else(|| self.cat.dids.iter().find(|d| d.signals.len() > 1).map(|d| d.did)).into_iter().collect()
    }

    /// The groups to read now: the pinned signals' and the open groups' (none while paused).
    pub fn polled(&self) -> Vec<u32> {
        if !self.running { return Vec::new(); }
        let groups = self.groups();
        let open = self.open_set(&groups);
        let mut p: Vec<u32> = self.pins().iter().map(|k| k.0).chain(groups.iter().filter(|(d, _)| open.contains(d)).map(|g| g.0)).collect();
        p.sort_unstable();
        p.dedup();
        p
    }

    fn sync_polled(&mut self) {
        let next = self.polled();
        if self.query == "@service" {
            // Previously closed groups can still have historical values. A reference
            // may only use them after a new response, including after resume.
            self.live.vals.retain(|(d, _), _| !next.contains(d) || self.live.dids.contains(d));
        }
        self.live.dids = next;
    }

    // Keep source values in memory so a change of display units converts both columns.
    pub fn service_reference(&mut self, save: bool) {
        self.reference.clear();
        if !save || !self.running || self.query != "@service" { return; }
        let groups = self.groups();
        let open = self.open_set(&groups);
        for (d, indices) in groups {
            if !open.contains(&d) { continue; }
            for i in indices {
                if let Some(raw) = self.live.value(d, i).filter(|v| !v.is_null()) {
                    self.reference.push(((d, i), raw.clone()));
                }
            }
        }
    }

    fn comparison(&self, open: &HashSet<u32>) -> String {
        if !self.running { return String::new(); }
        let mut rows = Vec::new();
        for &((d, i), ref before) in &self.reference {
            if !open.contains(&d) { continue; }
            let Some(group) = self.cat.dids.iter().find(|g| g.did == d) else { continue };
            let def = &group.signals[i];
            let render = |raw: &Value| {
                let (value, unit) = display(Some(raw), &def.unit);
                format!("{value} {unit}").trim_end().to_string()
            };
            let after = self.live.value(d, i).filter(|v| !v.is_null()).map(render).unwrap_or_else(|| "unavailable".into());
            rows.push(format!("{d:04X} {} · {} → {after}", def.symbol, render(before)));
        }
        rows.join("\n")
    }

    pub fn set_query(&mut self, q: &str) {
        if q != self.query { self.reference.clear(); }
        if q == "@service" || self.query == "@service" { self.opened = None; }
        self.query = q.to_string();
        self.sync_polled();
    }
    pub fn set_running(&mut self, on: bool) { self.running = on; self.sync_polled(); }

    /// Open a closed group or close an open one.
    pub fn toggle_group(&mut self, did: u32) {
        let groups = self.groups();
        let mut open = self.open_set(&groups);
        if !open.remove(&did) { open.insert(did); }
        self.opened = Some(open);
        self.sync_polled();
    }

    /// "Open all" opens every group shown; "Close all" closes them.
    pub fn open_all(&mut self, on: bool) {
        self.opened = Some(if on { self.groups().iter().map(|g| g.0).collect() } else { HashSet::new() });
        self.sync_polled();
    }

    /// Pin a signal as a gauge, or unpin it; returns the pins to remember.
    pub fn toggle_pin(&mut self, k: Key) -> Vec<Key> {
        let mut pins = self.pins();
        match pins.iter().position(|p| *p == k) { Some(i) => { pins.remove(i); } None => pins.push(k) }
        self.pins = Some(pins.clone());
        self.sync_polled();
        pins
    }

    fn stopped(&self) -> bool { is_stopped(&self.cat, &self.live) }

    fn signal(&self, did: u32, i: usize, stopped: bool) -> Value { signal_json(&self.cat, &self.live, did, i, stopped, false) }

    /// Everything the screen shows in one piece (the tests read it; the app publishes `layout_json` and `live_json` apart).
    #[cfg(test)]
    pub fn to_json(&self) -> Value {
        let stopped = self.stopped();
        self.tree(&|d, i| self.signal(d, i, stopped), true)
    }

    /// The screen's structure without a reading in it: it changes only when a group opens or closes, a pin comes or goes, the
    /// search or the pause changes, so QML keeps its rows between updates. Each signal is `{did, i, name, pinned}`; `live_json` has the rest.
    pub fn layout_json(&self) -> Value {
        let pins = self.pins();
        self.tree(&|did, i| {
            let def = &self.cat.dids.iter().find(|d| d.did == did).expect("a group of the catalog").signals[i];
            json!({ "did": did, "i": i, "name": friendly(def).name, "pinned": pins.contains(&(did, i)) })
        }, false)
    }

    /// What changes with every update: the rate, each group's read error and, by `"did:i"`, every shown signal as `signal_json` has it.
    pub fn live_json(&self) -> Value {
        let stopped = self.stopped();
        let groups = self.groups();
        let open = self.open_set(&groups);
        let mut sig = serde_json::Map::new();
        let shown = groups.iter().filter(|(d, _)| open.contains(d)).flat_map(|(d, idx)| idx.iter().map(move |i| (*d, *i)));
        for (d, i) in self.pins().into_iter().filter(|k| self.has(*k)).chain(shown) {
            sig.insert(format!("{d}:{i}"), self.signal(d, i, stopped));
        }
        let err: serde_json::Map<String, Value> = self.live.errors.iter().map(|(d, e)| (d.to_string(), json!(e))).collect();
        let mut available = 0;
        let service = if self.query == "@service" {
            let mut shown = 0;
            for (did, indices) in &groups {
                if !open.contains(did) { continue; }
                shown += indices.len();
                available += indices.iter().filter(|&&i| self.live.value(*did, i).is_some_and(|v| !v.is_null())).count();
            }
            let status = if !self.running { "Paused".into() }
                else if shown == 0 { "Open a group to see readings".into() }
                else { format!("{available} of {shown} service readings available") };
            format!("{status} · {}", service_signals::context(&self.cat.system))
        } else { String::new() };
        json!({ "ms": self.live.ms, "err": err, "sig": sig, "service": service,
            "canReference": self.running && available > 0, "hasReference": !self.reference.is_empty(), "comparison": self.comparison(&open) })
    }

    fn has(&self, (did, i): Key) -> bool { self.cat.dids.iter().any(|g| g.did == did && i < g.signals.len()) }

    /// The tree both forms share; `sig` makes one signal's entry, `dynamic` puts in what moves with every update (the rate, read errors).
    fn tree(&self, sig: &dyn Fn(u32, usize) -> Value, dynamic: bool) -> Value {
        let groups = self.groups();
        let open = self.open_set(&groups);
        let pins: Vec<Value> = self.pins().into_iter().filter(|k| self.has(*k)).map(|(d, i)| sig(d, i)).collect();
        let shown: Vec<Value> = groups.iter().map(|(did, idx)| {
            let is_open = open.contains(did);
            let mut g = json!({ "did": did, "hex": format!("0x{did:04X}"), "count": idx.len(), "open": is_open,
                    "signals": if is_open { idx.iter().map(|i| sig(*did, *i)).collect::<Vec<_>>() } else { Vec::new() } });
            if dynamic { g["error"] = json!(self.live.errors.get(did)); }
            g
        }).collect();
        let polled = self.polled();
        let service = self.cat.dids.iter().any(|d| d.signals.iter().any(|s| self.service_signal(d.did, &s.symbol)));
        let mut v = json!({ "service": service, "key": self.ecu.key(), "query": self.query, "running": self.running, "polled": polled.len(),
                "total": self.cat.dids.iter().map(|d| d.signals.len()).sum::<usize>(), "any_open": groups.iter().any(|g| open.contains(&g.0)),
                "pins": pins, "groups": shown });
        if dynamic { v["ms"] = json!(self.live.ms); }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::DidDef;

    fn sig(s: &str, unit: &str) -> SignalDef { SignalDef { symbol: s.into(), description: s.into(), unit: unit.into(), ..Default::default() } }
    fn view() -> SysView {
        let cat = Catalog { dids: vec![
            DidDef { did: 0x2600, signals: vec![sig("ECUID1", ""), sig("ECUID2", "")] },
            DidDef { did: 0x2610, signals: vec![sig("ECT", "degC"), sig("NE", "RPM"), sig("IAT", "degC")] },
            DidDef { did: 0x2620, signals: vec![sig("VB", "V"), sig("MAP", "kPa")] },
        ], ..Default::default() };
        SysView::new(Ecu { address: 0x0E, system: "CANFI".into(), system_type: "PGM-FI".into(), ..Default::default() }, Arc::new(cat), None)
    }

    #[test]
    fn it_starts_with_the_default_gauges_and_only_their_group_open() {
        let v = view();
        assert_eq!(v.pins(), vec![(0x2610, 1), (0x2610, 0), (0x2620, 0)], "NE, ECT, VB (this catalog has no VSP)");
        assert_eq!(v.polled(), vec![0x2610, 0x2620], "the pins' groups; the id bytes group is not read");
        assert_eq!(v.live.dids, v.polled());
    }

    #[test]
    fn opening_a_group_reads_it_and_closing_stops_reading_it() {
        let mut v = view();
        v.toggle_group(0x2600);
        assert!(v.polled().contains(&0x2600));
        v.toggle_group(0x2600);
        assert!(!v.polled().contains(&0x2600));
        v.open_all(false);
        assert_eq!(v.polled(), vec![0x2610, 0x2620], "pins are always read");
        v.open_all(true);
        assert_eq!(v.polled().len(), 3);
    }

    #[test]
    fn a_search_of_two_letters_or_more_opens_the_groups_with_a_match() {
        let mut v = view();
        v.set_query("map");
        let j = v.to_json();
        let groups = j["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 1, "only the group with a match is listed");
        assert_eq!((groups[0]["did"].as_u64(), groups[0]["open"].as_bool()), (Some(0x2620), Some(true)));
        assert_eq!(groups[0]["signals"].as_array().unwrap().len(), 1, "and only the matching signal");
        // one letter still narrows the list, but opens nothing by itself: the default group stays the only one open
        v.set_query("m");
        let j = v.to_json();
        let open: Vec<(u64, bool)> = j["groups"].as_array().unwrap().iter().map(|g| (g["did"].as_u64().unwrap(), g["open"].as_bool().unwrap())).collect();
        assert_eq!(open, vec![(0x2610, true), (0x2620, false)]);
    }

    #[test]
    fn pause_reads_nothing_and_pins_come_and_go() {
        let mut v = view();
        v.set_running(false);
        assert!(v.polled().is_empty() && v.live.dids.is_empty());
        v.set_running(true);
        let pins = v.toggle_pin((0x2610, 2));
        assert!(pins.contains(&(0x2610, 2)) && v.to_json()["pins"].as_array().unwrap().len() == 4);
        let pinned_of = |v: &SysView| {
            let l = v.layout_json();
            l["groups"].as_array().unwrap().iter().find(|g| g["did"] == 0x2610).unwrap()["signals"][2]["pinned"].as_bool()
        };
        assert_eq!(pinned_of(&v), Some(true));
        v.toggle_pin((0x2610, 2));
        assert_eq!(v.pins().len(), 3);
        assert_eq!(pinned_of(&v), Some(false));
    }

    #[test]
    fn a_figure_not_valid_while_stopped_shows_a_note_not_a_number() {
        let cat = Catalog { dids: vec![DidDef { did: 1, signals: vec![
            sig("VSP", "km/h"), SignalDef { invalid_stopped: true, ..sig("ABC", "V") }] }], ..Default::default() };
        let mut v = SysView::new(Ecu::default(), Arc::new(cat), Some(vec![]));
        v.live.answered_for_test(json!({"dids": [{"did": 1, "values": [0, 5]}]}));
        let j = v.to_json();
        let s = &j["groups"][0]["signals"][1];
        assert_eq!((s["hidden"].as_bool(), s["text"].as_str(), s["note"].as_str()), (Some(true), Some("—"), Some(NOT_WHILE_STOPPED)));
    }

    #[test]
    fn equipment_and_learning_notes_require_the_matching_source_and_value() {
        let note = |system, did, symbol, value| signal_note(system, did, symbol, Some(value));
        assert!(note("CANSRS", 0x8000, "SRSEQPVAR8", 1.0).unwrap().contains("SRS controls"));
        assert!(note("IDAS", 0xA830, "CAM_AIM_METHOD", 1.0).unwrap().contains("dynamic"));
        for value in [-1.0, 0.0, 0.5, 256.0, f64::NAN] {
            assert_eq!(note("CANSRS", 0x8000, "SRSEQPVAR8", value), None);
            assert_eq!(note("IDAS", 0xA830, "CAM_AIM_METHOD", value), None);
        }
        assert_eq!(signal_note("CANSRS", 0x8000, "SRSEQPVAR8", None), None);
        assert_eq!(note("IDAS", 0xA852, "CAM_AIM_METHOD", 1.0), None);
        assert_eq!(note("IHCC", 0xA830, "CAM_AIM_METHOD", 1.0), None);
        for (value, label) in [(32.0, "First"), (130.0, "Second"), (132.0, "stopped")] {
            assert!(note("CANCVT", 0x2340, "PCLNMODE", value).unwrap().contains(label));
        }
        assert_eq!(note("CANCVT", 0x2340, "PCLNMODE", 131.0), None);
        assert_eq!(note("CANFI", 0x2340, "PCLNMODE", 32.0), None);
        assert!(note("CANCVT", 0x2321, "SFTMAPST", 12288.0).unwrap().contains("0x3000"));
    }

    #[test]
    fn a_figure_is_in_us_units_with_its_scale_and_tone() {
        let hot = figure("ECT", "degC", Some(&json!(118.0)));
        assert_eq!((hot["text"].as_str(), hot["unit"].as_str(), hot["tone"].as_i64()), (Some("244"), Some("°F"), Some(2)), "118 C is overheating");
        assert_eq!(figure("ECT", "degC", Some(&json!(90.0)))["tone"], 0);
        let none = figure("NE", "RPM", None);
        assert!(none["v"].is_null() && none["text"] == "—", "no reading is a dash, not zero");
    }


    #[test]
    fn every_group_open_with_full_history_stays_a_few_hundred_kilobytes() {
        let dids: Vec<DidDef> = (0..20).map(|g| DidDef { did: 0x2600 + g, signals: (0..38).map(|i| sig(&format!("SIG{g}_{i}"), "degC")).collect() }).collect();
        let cat = Catalog { dids, ..Default::default() };
        let mut v = SysView::new(Ecu::default(), Arc::new(cat), None);
        v.open_all(true);
        for k in 0..130 {
            let vals: Vec<Value> = (0..20).map(|g| json!({"did": 0x2600 + g, "values": (0..38).map(|i| 20.0 + f64::from(k) * 0.37 + f64::from(i) * 1.1).collect::<Vec<_>>()})).collect();
            v.live.answered_for_test(json!({"dids": vals}));
        }
        let j = v.to_json();
        let n = j.to_string().len();
        // 1.78 MB per update (five a second) before the rows dropped their explanations and the history was thinned to what a sparkline shows
        assert!(n < 450_000, "759 signals open with 120 readings each came to {n} bytes");
        let row = &j["groups"][0]["signals"][0];
        assert!(row.get("about").is_none() && row.get("raw").is_none(), "a row shows neither, so it does not carry them");
        let hist = row["hist"].as_array().unwrap();
        assert!(hist.len() <= SPARK_POINTS && hist.len() > SPARK_POINTS / 2, "{} points", hist.len());
        assert_eq!(hist.last().unwrap().as_f64(), Some(67.73), "the newest reading is kept, to two decimals");
    }

    #[test]
    fn a_short_history_is_kept_whole_and_a_missing_one_is_empty() {
        let h: std::collections::VecDeque<f32> = [1.0_f32, 2.5, 3.0].into_iter().collect();
        assert_eq!(thin(Some(&h)), vec![1.0, 2.5, 3.0]);
        assert!(thin(None).is_empty());
    }
}

#[test]
fn service_filter_scopes_signals_and_preserves_pause_and_pins() {
    use crate::api::DidDef;
    let cat = Catalog {
        system: "CANCVT".into(),
        dids: [0x2340, 0x2350].into_iter().map(|did| DidDef {
            did, signals: ["PCLNMODE", "PBFBSS", "OTHER"].into_iter()
                .map(|symbol| SignalDef { symbol: symbol.into(), ..Default::default() }).collect()
        }).collect(), ..Default::default()
    };
    let mut v = SysView::new(Ecu::default(), Arc::new(cat), Some(vec![(0x2350, 2)]));
    v.set_running(false);
    v.set_query("@service");
    assert!(v.polled().is_empty());
    assert_eq!(v.groups(), vec![(0x2340, vec![0, 1])]);
    v.set_running(true);
    assert_eq!(v.polled(), [0x2340, 0x2350]);
    assert_eq!(v.layout_json()["service"], true);
    v.live.answered_for_test(json!({"dids":[{"did":0x2340,"values":[32,"Incomplete",1]}]}));
    assert!(v.live_json()["service"].as_str().unwrap().contains("2 of 2"));
    v.toggle_group(0x2340);
    v.toggle_group(0x2340);
    assert_eq!(v.live_json()["canReference"], false);
    v.live.answered_for_test(json!({"dids":[{"did":0x2340,"values":[32,"Incomplete",1]}]}));
    v.service_reference(true);
    assert_eq!(v.polled(), [0x2340, 0x2350]);
    v.live.answered_for_test(json!({"dids":[{"did":0x2340,"values":[130,"Complete",1]}]}));
    let view = v.live_json();
    let text = view["comparison"].as_str().unwrap();
    assert!(text.contains("32 → 130") && text.contains("Incomplete → Complete") && !text.contains("OTHER"), "{text}");
    v.live.answered_for_test(json!({"dids":[{"did":0x2340,"error":"refused","nrc":49}]}));
    assert!(v.live_json()["service"].as_str().unwrap().contains("0 of 2"));
    assert!(v.live_json()["comparison"].as_str().unwrap().contains("32 → unavailable"));
    v.set_running(false);
    assert!(v.live_json()["service"].as_str().unwrap().starts_with("Paused"));
    v.set_query("");
    assert_eq!(v.groups().len(), 2);
    assert_eq!(v.live_json()["hasReference"], false);
}
