//! Live values of one system: polled back to back (one request in flight), kept outside the UI so QML only reads them.
//! It drops a group the car answered "out of range" (NRC 0x31), and is driven by `due`/`asked` (the model's tick) instead of a frame loop.
use crate::api::{num, LivePacket};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

const HISTORY: usize = 120;

pub struct Live {
    pub dids: Vec<u32>,
    pub vals: HashMap<(u32, usize), Value>,
    pub hist: HashMap<(u32, usize), VecDeque<f32>>,
    pub errors: HashMap<u32, String>,
    pub ms: u32,
    none: HashSet<u32>,
    asked_at: Option<Instant>,
    next: Instant,
}

impl Live {
    pub fn new(dids: Vec<u32>) -> Self {
        Live { dids, vals: HashMap::new(), hist: HashMap::new(), errors: HashMap::new(), ms: 0, none: HashSet::new(), asked_at: None, next: Instant::now() }
    }

    pub fn value(&self, did: u32, i: usize) -> Option<&Value> { self.vals.get(&(did, i)) }
    pub fn number(&self, did: u32, i: usize) -> Option<f64> { self.value(did, i).and_then(num) }
    pub fn history(&self, did: u32, i: usize) -> Option<&VecDeque<f32>> { self.hist.get(&(did, i)) }

    /// The groups to ask for now, or None while a request is in flight or the pause since the last one has not passed.
    /// `skip`: groups another poll of the same ECU already reads (the open system screen), not asked twice.
    pub fn due(&mut self, skip: &[u32]) -> Option<Vec<u32>> {
        let ask: Vec<u32> = self.dids.iter().copied().filter(|d| !self.none.contains(d) && !skip.contains(d)).collect();
        if self.asked_at.is_some() || ask.is_empty() || Instant::now() < self.next { return None; }
        self.asked_at = Some(Instant::now());
        Some(ask)
    }

    /// The answer to the request `due` started; `every` is the pause before the next one.
    pub fn answered(&mut self, r: Result<Value, String>, every: Duration) {
        let t0 = self.asked_at.take().unwrap_or_else(Instant::now);
        let now = Instant::now();
        self.next = now + every;
        match r {
            Ok(v) => match crate::api::parse(v) {
                Ok(p) => { self.ms = t0.elapsed().as_millis() as u32; self.take(p); }
                Err(e) => self.fail(&e.to_string()),
            },
            Err(e) => self.fail(&e),
        }
    }

    /// Feed a reply as if the car had answered (the screens' tests).
    #[cfg(test)]
    pub fn answered_for_test(&mut self, v: Value) { self.take(crate::api::parse(v).unwrap()); }

    /// A group that could not be read has no current value: the last one is dropped (it would show as live), the history stays.
    fn lose(&mut self, did: u32, why: String) {
        self.vals.retain(|(d, _), _| *d != did);
        self.errors.insert(did, why);
    }

    /// The whole request failed (backend stopped, adapter gone): every group asked for is lost, none is refused for good.
    fn fail(&mut self, why: &str) {
        for did in self.dids.clone() { self.lose(did, why.to_string()); }
    }

    fn take(&mut self, p: LivePacket) {
        for d in p.dids {
            if let Some(e) = d.error {
                if d.nrc == Some(0x31) { self.none.insert(d.did); }
                self.lose(d.did, e);
                continue;
            }
            self.errors.remove(&d.did);
            // Group indices are contiguous. Drop only the old tail when a new
            // reply is shorter, retaining the trace and unrelated groups.
            let values = d.values.unwrap_or_default();
            let mut end = values.len();
            while self.vals.remove(&(d.did, end)).is_some() { end += 1; }
            for (i, v) in values.into_iter().enumerate() {
                if let Some(x) = num(&v) {
                    let h = self.hist.entry((d.did, i)).or_default();
                    h.push_back(x as f32);
                    if h.len() > HISTORY { h.pop_front(); }
                }
                self.vals.insert((d.did, i), v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn packet(v: Value) -> LivePacket { crate::api::parse(v).unwrap() }

    #[test]
    fn short_replies_drop_missing_values_without_losing_history_or_other_groups() {
        let mut live = Live::new(vec![0xA800, 0xA830]);
        live.take(packet(json!({"dids": [
            {"did": 0xA800, "values": [48]}, {"did": 0xA830, "values": [0, 1, 2]}
        ]})));
        live.take(packet(json!({"dids": [{"did": 0xA830, "values": [7]}]})));
        assert_eq!(live.number(0xA830, 0), Some(7.0));
        assert_eq!(live.number(0xA830, 1), None);
        assert_eq!(live.number(0xA830, 2), None);
        assert_eq!(live.history(0xA830, 1).unwrap().len(), 1);
        live.take(packet(json!({"dids": [{"did": 0xA830, "values": null}]})));
        assert_eq!(live.value(0xA830, 0), None);
        assert_eq!(live.number(0xA800, 0), Some(48.0));
    }

    #[test]
    fn values_errors_and_refused_groups() {
        let mut l = Live::new(vec![0x2610, 0x2694]);
        l.take(packet(json!({"t": 1.0, "dids": [
            {"did": 0x2610, "values": [800, "ON", null]},
            {"did": 0x2694, "error": "service 0x22: NRC 0x31 requestOutOfRange", "nrc": 0x31}]})));
        assert_eq!(l.number(0x2610, 0), Some(800.0));
        assert_eq!(l.value(0x2610, 1), Some(&json!("ON")));
        assert!(l.history(0x2610, 1).is_none(), "text has no history");
        assert!(l.errors.contains_key(&0x2694) && l.none.contains(&0x2694), "a refused group is not asked again");
        l.take(packet(json!({"dids": [{"did": 0x2610, "values": [900, "ON"]}]})));
        l.take(packet(json!({"dids": [{"did": 0x2610, "error": "no response"}]})));
        assert!(l.value(0x2610, 0).is_none() && l.history(0x2610, 0).is_some(), "a failed read leaves no stale value, only the history");
        l.take(packet(json!({"dids": [{"did": 0x2610, "values": [900]}]})));
        l.fail("backend stopped");
        assert!(l.value(0x2610, 0).is_none() && l.errors[&0x2610] == "backend stopped" && !l.none.contains(&0x2610));
        l.take(packet(json!({"dids": [{"did": 0x2610, "values": [900]}]})));
        for i in 0..(HISTORY + 5) { l.take(packet(json!({"dids": [{"did": 0x2610, "values": [i]}]}))); }
        assert_eq!(l.history(0x2610, 0).unwrap().len(), HISTORY);
        assert_eq!(l.history(0x2610, 0).unwrap().back(), Some(&((HISTORY + 4) as f32)));
    }

    #[test]
    fn one_request_in_flight_and_a_pause_between() {
        let mut l = Live::new(vec![0x2610]);
        assert_eq!(l.due(&[]), Some(vec![0x2610]));
        assert_eq!(l.due(&[]), None, "the first is still in flight");
        l.answered(Ok(json!({"dids": [{"did": 0x2610, "values": [1]}]})), Duration::from_secs(60));
        assert_eq!(l.due(&[]), None, "the pause has not passed");
        l.answered(Err("late".into()), Duration::ZERO);
        l.next = Instant::now();
        assert_eq!(l.due(&[]), Some(vec![0x2610]));
    }

    #[test]
    fn malformed_ok_reply_fails_instead_of_keeping_stale_values() {
        let mut l = Live::new(vec![0x2610]);
        l.answered(Ok(json!({"dids": [{"did": 0x2610, "values": [800]}]})), Duration::ZERO);
        assert_eq!(l.number(0x2610, 0), Some(800.0));
        l.answered(Ok(json!({"dids": "not-an-array"})), Duration::ZERO);
        assert!(l.value(0x2610, 0).is_none());
        assert!(l.errors.contains_key(&0x2610));
    }

    #[test]
    fn groups_another_poll_reads_are_skipped_and_all_skipped_asks_nothing() {
        let mut l = Live::new(vec![0x2610, 0x2612]);
        assert_eq!(l.due(&[0x2610]), Some(vec![0x2612]));
        let mut l = Live::new(vec![0x2610]);
        assert_eq!(l.due(&[0x2610]), None);
        assert_eq!(l.due(&[]), Some(vec![0x2610]), "nothing was put in flight by the skipped ask");
    }
}
