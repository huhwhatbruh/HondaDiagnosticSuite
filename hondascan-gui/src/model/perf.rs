//! The model side of the Performance screen (perf.rs): which systems it reads, and when.
use super::*;
use crate::perf::{Poll, Role};

impl qobject::AppModel {
    pub(super) fn publish_perf(mut self: Pin<&mut Self>) {
        let v = q(&self.rust().perf_state.view());
        self.as_mut().set_perf(v);
    }

    pub fn perf_open(mut self: Pin<&mut Self>, on: bool) {
        self.as_mut().rust_mut().perf_on = on;
        self.start_perf();
    }

    pub fn perf_reset(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().perf_state.reset();
        self.publish_perf();
    }

    /// Start the screen's reads over (or stop them when it is not the one showing): after it is opened, a scan, a new session.
    pub(super) fn start_perf(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().perf_state.polls.clear();
        if self.rust().perf_on {
            for role in Role::ALL {
                let Some(e) = self.perf_ecu(role) else { continue };
                if !self.rust().catalogs.contains_key(&e.system) {
                    let sys = e.system.clone();
                    self.rpc("catalog", json!({ "system": sys }), move |m, r| m.on_catalog(e, r));
                }
            }
        }
        self.add_perf_polls();
    }

    /// Add the reads whose system's catalog is here.
    pub(super) fn add_perf_polls(mut self: Pin<&mut Self>) {
        if self.rust().perf_on {
            for role in Role::ALL {
                let Some(e) = self.perf_ecu(role) else { continue };
                let Some(cat) = self.rust().catalogs.get(&e.system).cloned() else { continue };
                if self.as_mut().rust_mut().perf_state.poll(role).is_none() {
                    self.as_mut().rust_mut().perf_state.polls.push(Poll::new(role, e, cat));
                }
            }
        }
        self.publish_perf();
    }

    fn perf_ecu(&self, role: Role) -> Option<Ecu> {
        self.rust().ecu_list.iter().find(|e| role.types().contains(&e.system_type.as_str()) && !e.system.is_empty()).cloned()
    }

    pub(super) fn poll_perf(mut self: Pin<&mut Self>) {
        for role in Role::ALL {
            let ask = self.as_mut().rust_mut().perf_state.poll(role).and_then(|p| p.live.due(&[]).map(|d| (p.ecu.clone(), d)));
            if let Some((e, dids)) = ask {
                self.rpc("live", json!({ "address": e.address, "system": e.system, "dids": dids }), move |mut m, r| {
                    if *m.link() != 2 { return; }
                    m.as_mut().rust_mut().perf_state.answered(role, r);
                    m.publish_perf();
                });
            }
        }
    }
}
