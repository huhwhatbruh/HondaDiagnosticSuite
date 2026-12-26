//! What gets read while the car is on, and how often. Port of hondascan/monitor.py: the backend runs one due task whenever
//! it is idle, so the app's own requests never wait behind more than one bus exchange.
//!
//! - watch list (WATCH): data groups worth a regular look, each at its own interval. A group the app has just read counts as
//!   read, so the live view and the monitor never fetch the same group twice.
//! - trouble codes of every system every DTC_EVERY seconds (a new code is reported at once, with its freeze data).
//! - a full snapshot (every data, freeze-data and OBD-status group of every system) at the start and every SNAPSHOT_EVERY
//!   seconds, one group per idle slot, or at least one every SNAPSHOT_SLOT seconds while the watch list is overdue (a slow
//!   adapter such as the XHorse M-VCI would otherwise keep the snapshot queue starved for the whole session).
//! - car off: after a failed read the next task is a quick presence check (TesterPresent, no retry, one P2), so the verdict
//!   does not wait behind slow reads. Each check asks the next address along, so one module that goes quiet on its own (an
//!   ACC-only unit) is not taken for the car. ABSENT_AFTER failures in a row end the session; then every WAKE_EVERY seconds
//!   the systems found are probed (TesterPresent), and when one answers a new session starts.
use crate::livedata::LiveData;
use crate::recorder::EcuInfo;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// HDS system type -> [(DID, seconds between reads)], in the order the Python dict lists them (ties go to the first).
pub fn watch(system_type: &str) -> &'static [(i64, f64)] {
    match system_type {
        // PGM-FI 0x2664 carries the brake switch BKSW; CVT 0x2322 the four wheel speeds (VLVABSFL..RR), both live on the 2015
        // Accord, whose ABS does not answer on the DLC (session 2026-10-12_091210).
        "PGM-FI" => &[(0x2610, 0.5), (0x2612, 0.5), (0x2660, 1.0), (0x2664, 0.5), (0x2611, 2.0), (0x2662, 2.0), (0x2694, 2.0), (0x2613, 30.0), (0x2663, 10.0), (0x266C, 30.0)],
        "DIESEL" => &[(0x2610, 0.5), (0x2612, 0.5)],
        "CVT" => &[(0x2301, 1.0), (0x2322, 0.5)], // shaft speeds, CVTF temperature; ratio, pressure, wheel speeds
        // CANEAT (the transmission) 0x2201 and 0x2220, and the ACM (active engine mount) 0x3014: once a second each.
        // They used to be only in the 10-minute snapshot, 11 reads in a 100-minute drive. Measured answer times on a car that has
        // them: EAT ~4 ms, ACM ~3 ms (PCM ~6 ms), so the three groups cost about 1 % of the bus. The slow answerers (FCM 130-250 ms,
        // SRS ~55 ms) stay out of this list on purpose: one read of them would hold the bus for the time of 20-40 PCM reads.
        "EAT" => &[(0x2201, 1.0), (0x2220, 1.0)],
        "ACM" => &[(0x3014, 1.0)],
        "HONDA ABS" => &[(0x4004, 0.5), (0x4005, 0.5), (0x4008, 300.0)],
        "METER" => &[(0x7022, 30.0), (0x7029, 30.0), (0x702A, 10.0), (0x702B, 5.0)],
        "TPMS" => &[(0x6001, 30.0)],
        _ => &[],
    }
}

pub const DTC_EVERY: f64 = 120.0;
pub const SNAPSHOT_EVERY: f64 = 600.0;
pub const SNAPSHOT_SLOT: f64 = 1.0; // slowest gap between snapshot groups while due watch/DTC reads keep the bus busy
pub const ABSENT_AFTER: u32 = 4;
pub const WAKE_EVERY: f64 = 5.0;
pub const SNAPSHOT_USAGES: [&str; 3] = ["DataList", "FreezeData", "OBD Status"];

/// One snapshot slot: ((address, system, did) for dedup, (the ECU, the did) to read).
type SnapJob = ((u32, String, i64), (EcuInfo, i64));

/// One system: an address can hold several (0x10: PGM-FI and EVPS), each with its own codes and data.
pub fn key(e: &EcuInfo) -> (u32, String) {
    (e.address, e.system.clone())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Task {
    Dtc(EcuInfo),
    Watch(EcuInfo, i64),
    Snapshot(EcuInfo, i64),
    Probe(EcuInfo),
    Wake,
}

pub struct Monitor {
    live: Arc<LiveData>,
    pub ecus: Vec<EcuInfo>,
    last: HashMap<(u32, i64), f64>,           // (address, did) -> time read
    tried: HashSet<(u32, i64)>,               // (address, did) asked at least once since the scan, answered or not
    pub unsupported: HashSet<(u32, i64)>,     // the car answered NRC 0x31 (no such group): not asked again this session
    pub denied: HashSet<(u32, i64)>,          // the car answered NRC 0x33 (securityAccessDenied): not asked again this session
    addresses: Vec<u32>,
    dtc_due: HashMap<(u32, String), f64>,
    pub snap_queue: Vec<(EcuInfo, i64)>,
    snap_due: f64,
    snap_next: f64, // earliest forced snapshot slot while a watch/DTC task is due now
    fails: u32,
    failed_at: Option<u32>,
    pub asleep: bool,
    wake_due: f64,
    /// seconds between trouble-code reads, and between wake-up probes (tests shorten them, as the Python tests do)
    pub dtc_every: f64,
    pub wake_every: f64,
}

impl Monitor {
    pub fn new(live: Arc<LiveData>) -> Monitor {
        let mut m = Monitor {
            live, ecus: vec![], last: HashMap::new(), tried: HashSet::new(), unsupported: HashSet::new(), denied: HashSet::new(), addresses: vec![], dtc_due: HashMap::new(),
            snap_queue: vec![], snap_due: 0.0, snap_next: 0.0, fails: 0, failed_at: None, asleep: false, wake_due: 0.0, dtc_every: DTC_EVERY, wake_every: WAKE_EVERY,
        };
        m.reset(&[], 0.0);
        m
    }

    pub fn reset(&mut self, ecus: &[EcuInfo], now: f64) {
        self.ecus = ecus.iter().filter(|e| !e.system.is_empty()).cloned().collect();
        self.last.clear();
        self.tried.clear();
        self.unsupported.clear();
        self.denied.clear();
        let mut a: Vec<u32> = self.ecus.iter().map(|e| e.address).collect();
        a.sort();
        a.dedup();
        self.addresses = a;
        self.dtc_due = self.ecus.iter().map(|e| (key(e), now)).collect();
        self.snap_queue = vec![];
        self.snap_due = now;
        self.snap_next = now;
        self.fails = 0;
        self.failed_at = None;
        self.asleep = false;
        self.wake_due = 0.0;
    }

    /// The session-cached refusal NRC for a DID this car already rejected (`0x31` or `0x33`), if any.
    pub fn refusal_nrc(&self, address: u32, did: i64) -> Option<u8> {
        if self.unsupported.contains(&(address, did)) {
            Some(0x31)
        } else if self.denied.contains(&(address, did)) {
            Some(0x33)
        } else {
            None
        }
    }

    /// True if the car already refused this DID with NRC 0x31 or 0x33 this session.
    pub fn is_skipped(&self, address: u32, did: i64) -> bool {
        self.refusal_nrc(address, did).is_some()
    }

    /// Every read, by anyone: refreshes the schedule and tracks whether the car still answers.
    pub fn seen(&mut self, address: i64, did: i64, t: f64, ok: bool) {
        if address >= 0 {
            self.tried.insert((address as u32, did));
        }
        if ok {
            if address >= 0 {
                self.last.insert((address as u32, did), t);
            }
            self.fails = 0;
        } else {
            if self.fails == 0 {
                self.failed_at = (address >= 0).then_some(address as u32);
            }
            self.fails += 1;
        }
    }

    /// A multi-request read batch was delivered at `t`: every group it answered counts as read then, not when its own
    /// exchange finished. On a slow adapter the first group of a 4-group batch can be older than its watch interval by
    /// the time the app receives the batch, so the monitor used to read it again at once, just before the app's next
    /// batch asked for it again (issue 21's back-to-back duplicate pairs).
    pub fn delivery(&mut self, address: u32, dids: &[i64], t: f64) {
        for did in dids {
            self.last.insert((address, *did), t);
        }
    }

    /// Is a watch group still waiting for its first read (answered or not) since the scan? The identity reads of the modules
    /// wait for these (service.rs): at engine start the first PCM groups hold the cranking dip of the battery, and the identity
    /// reads of the slow modules (FCM 130-250 ms and SRS ~55 ms per read, 14 reads each) took 0.8-3.5 s before them. An
    /// attempt counts, so a group that never answers does not hold the identity back for ever.
    pub fn first_round_pending(&self) -> bool {
        self.watch_items().iter().any(|(e, did, _)| !self.tried.contains(&(e.address, *did)))
    }

    pub fn car_gone(&self) -> bool {
        self.fails >= ABSENT_AFTER
    }

    fn watch_items(&self) -> Vec<(EcuInfo, i64, f64)> {
        let mut out = vec![];
        for e in &self.ecus {
            let served: HashSet<i64> = self.live.dids(&e.system, "DataList").into_iter().collect();
            for &(did, every) in watch(&e.system_type) {
                if served.contains(&did) && !self.is_skipped(e.address, did) && !self.live.signals(&e.system, did).is_empty() {
                    out.push((e.clone(), did, every));
                }
            }
        }
        out
    }

    /// (due time, task) of the most urgent job.
    pub fn next_task(&mut self, now: f64) -> (Option<f64>, Option<Task>) {
        self.next_task_avoiding(now, &HashSet::new())
    }

    /// Like `next_task`, but skips watch/snapshot jobs for the groups in `avoid` (the app's next queued live request is about
    /// to read them; reading them now too would put the same request on the bus twice back to back).
    pub fn next_task_avoiding(&mut self, now: f64, avoid: &HashSet<(u32, i64)>) -> (Option<f64>, Option<Task>) {
        if self.asleep {
            return (Some(self.wake_due), Some(Task::Wake));
        }
        if self.fails != 0 && !self.ecus.is_empty() {
            return (Some(now), Some(Task::Probe(self.probe_target())));
        }
        let mut due: Vec<(f64, Task)> = self.ecus.iter().map(|e| (self.dtc_due.get(&key(e)).copied().unwrap_or(0.0), Task::Dtc(e.clone()))).collect();
        for (e, did, every) in self.watch_items() {
            if avoid.contains(&(e.address, did)) {
                continue;
            }
            let t = self.last.get(&(e.address, did)).map_or(0.0, |l| l + every); // never read: due at once, whatever the clock says
            due.push((t, Task::Watch(e, did)));
        }
        let mut best: (Option<f64>, Option<Task>) = (None, None);
        for (t, task) in due {
            if best.0.is_none_or(|b| t < b) {
                best = (Some(t), Some(task));
            }
        }
        if self.snap_queue.is_empty() && now >= self.snap_due {
            let mut queue: Vec<SnapJob> = vec![];
            for e in &self.ecus {
                for u in SNAPSHOT_USAGES {
                    for d in self.live.dids(&e.system, u) {
                        if self.live.signals(&e.system, d).is_empty() || self.is_skipped(e.address, d) {
                            continue;
                        }
                        let k = (e.address, e.system.clone(), d);
                        match queue.iter_mut().find(|(x, _)| *x == k) {
                            Some(slot) => slot.1 = (e.clone(), d),
                            None => queue.push((k, (e.clone(), d))),
                        }
                    }
                }
            }
            self.snap_queue = queue.into_iter().map(|(_, v)| v).collect();
            self.snap_due = now + SNAPSHOT_EVERY;
            self.snap_next = now + SNAPSHOT_SLOT;
        }
        if let Some((e, did)) = self.snap_queue.first() {
            if !avoid.contains(&(e.address, *did)) && (best.0.is_none_or(|b| b > now) || now >= self.snap_next) {
                // idle time goes to the snapshot, one group per slot; anything due now still goes first, except that a
                // watch list that is always overdue (slow adapter) yields one slot every SNAPSHOT_SLOT for snapshots
                return (Some(now), Some(Task::Snapshot(e.clone(), *did)));
            }
        }
        best
    }

    /// The address after the one that failed first, then the next: each check asks a different module.
    fn probe_target(&self) -> EcuInfo {
        let a = &self.addresses;
        let start = self.failed_at.and_then(|f| a.iter().position(|x| *x == f)).map_or(-1, |p| p as i64);
        let addr = a[((start + self.fails as i64).rem_euclid(a.len() as i64)) as usize];
        self.ecus.iter().find(|e| e.address == addr).cloned().unwrap()
    }

    pub fn done(&mut self, task: &Task, now: f64) {
        match task {
            Task::Dtc(e) => {
                self.dtc_due.insert(key(e), now + self.dtc_every);
            }
            Task::Snapshot(e, d) => {
                if let Some(p) = self.snap_queue.iter().position(|(x, y)| x == e && y == d) {
                    self.snap_queue.remove(p);
                }
                self.snap_next = now + SNAPSHOT_SLOT;
            }
            Task::Wake => self.wake_due = now + self.wake_every,
            _ => {}
        }
    }

    pub fn sleep(&mut self, now: f64) {
        self.asleep = true;
        self.wake_due = now + self.wake_every;
        self.snap_queue = vec![];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nrc_0x33_denied_dids_are_skipped_for_the_session_and_reset_on_scan() {
        let db = Arc::new(crate::db::Database::open(None).unwrap());
        let live = Arc::new(LiveData::new(db));
        let mut m = Monitor::new(live);
        let ecu = EcuInfo::new(0x0E, "PGM-FI", "CANFI", "PGM-FI", "");
        m.reset(&[ecu], 0.0);
        assert_eq!(m.refusal_nrc(0x0E, 0x2682), None);
        m.denied.insert((0x0E, 0x2682));
        m.unsupported.insert((0x0E, 0x2614));
        assert_eq!(m.refusal_nrc(0x0E, 0x2682), Some(0x33));
        assert_eq!(m.refusal_nrc(0x0E, 0x2614), Some(0x31));
        assert!(m.is_skipped(0x0E, 0x2682));
        // Next snapshot queue must omit both 0x2682 (0x33) and 0x2614 (0x31)
        m.snap_queue.clear();
        m.snap_due = 0.0;
        let _ = m.next_task(10.0);
        assert!(!m.snap_queue.iter().any(|(_, d)| *d == 0x2682), "0x2682 should be skipped after NRC 0x33");
        assert!(!m.snap_queue.iter().any(|(_, d)| *d == 0x2614), "0x2614 should be skipped after NRC 0x31");
        // Fresh scan clears session refusal cache
        m.reset(&[], 20.0);
        assert_eq!(m.refusal_nrc(0x0E, 0x2682), None);
        assert_eq!(m.refusal_nrc(0x0E, 0x2614), None);
    }
}
