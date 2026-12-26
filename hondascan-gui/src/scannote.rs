//! What the scan result says about the drive about to be recorded: a simulated car, or systems every CAN Honda has that
//! did not answer. Both are shown as toasts the person has time to read; the backend's `missing` / `simulated` come from
//! `hondascan/src/preflight.rs`.
use crate::api::ScanResult;

pub struct Note { pub title: String, pub body: String }

pub fn simulated(s: &ScanResult) -> Option<Note> {
    s.simulated.then(|| Note {
        title: "Simulated car".into(),
        body: "Every reading here is made up and is filed under a made-up VIN. To record your car, pick its adapter and connect.".into(),
    })
}

pub fn missing(s: &ScanResult) -> Option<Note> {
    if s.missing.is_empty() { return None; }
    let names: Vec<&str> = s.missing.iter().map(|m| m.name.as_str()).collect();
    let list = match names.as_slice() {
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => unreachable!(),
    };
    let mut all_silent = true;
    let details = s.missing.iter().map(|m| {
        let check = s.chassis_checks.iter().find(|c| c.address == m.address);
        let reason = match check.map(|c| c.status.as_str()) {
            Some("no_response") if check.is_some_and(|c| c.ping_reply) => "answered the ping but gave no data reply".into(),
            None | Some("no_response") => return format!("{} gave no reply.", m.name),
            Some("negative") => match check.and_then(|c| c.nrc) {
                Some(code) => format!("refused the read (NRC 0x{code:02X})"),
                None => "refused the read".into(),
            },
            Some("empty") => "returned no data".into(),
            Some("transport_error") => "had an incomplete transfer".into(),
            _ => "could not be read".into(),
        };
        all_silent = false;
        format!("{} {reason}.", m.name)
    }).collect::<Vec<_>>();
    Some(Note {
        title: if all_silent { format!("{list} did not answer") } else { format!("{list} data unavailable") },
        body: if all_silent {
            "This scan has no readings or fault status for the listed systems. Check the ignition and adapter before rescanning.".into()
        } else {
            details.join(" ")
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MissingSystem;

    fn scan(simulated: bool, missing: &[&str]) -> ScanResult {
        ScanResult { simulated, missing: missing.iter().map(|n| MissingSystem { address: 0x28, name: n.to_string() }).collect(), ..Default::default() }
    }

    #[test]
    fn a_simulated_scan_is_called_simulated_and_a_real_one_is_not() {
        assert!(simulated(&scan(true, &[])).is_some_and(|n| n.title == "Simulated car"));
        assert!(simulated(&scan(false, &[])).is_none());
    }

    #[test]
    fn scan_summary_distinguishes_refusal_from_silence_and_failed_transfers() {
        let s: ScanResult = serde_json::from_value(serde_json::json!({
            "missing":[{"address":40,"name":"ABS/VSA"},{"address":48,"name":"EPS"}],
            "chassis_checks":[{"address":40,"status":"negative","nrc":49},{"address":48,"status":"no_response"}]
        })).unwrap();
        let note = missing(&s).unwrap();
        assert_eq!(note.title, "ABS/VSA and EPS data unavailable");
        assert_eq!(note.body, "ABS/VSA refused the read (NRC 0x31). EPS gave no reply.");
        let mut s = s;
        s.chassis_checks[0].status = "transport_error".into();
        s.chassis_checks[1].status = "empty".into();
        assert_eq!(missing(&s).unwrap().body, "ABS/VSA had an incomplete transfer. EPS returned no data.");
        s.chassis_checks[0].status = "no_response".into();
        s.chassis_checks[0].ping_reply = true;
        s.chassis_checks[1].status = "no_response".into();
        assert_eq!(missing(&s).unwrap().body, "ABS/VSA answered the ping but gave no data reply. EPS gave no reply.");
        s.chassis_checks.clear();
        assert_eq!(missing(&s).unwrap().title, "ABS/VSA and EPS did not answer");
    }

    #[test]
    fn the_silent_systems_are_named() {
        assert!(missing(&scan(false, &[])).is_none());
        assert_eq!(missing(&scan(false, &["ABS/VSA"])).unwrap().title, "ABS/VSA did not answer");
        assert_eq!(missing(&scan(false, &["ABS/VSA", "EPS"])).unwrap().title, "ABS/VSA and EPS did not answer");
        assert_eq!(missing(&scan(false, &["ABS/VSA", "EPS", "SRS"])).unwrap().title, "ABS/VSA, EPS and SRS did not answer");
    }
}

#[cfg(test)]
#[test]
fn coverage_stays_visible_after_the_scan_notice_expires() {
    crate::qmltest::run("coverage", r#"
pragma Singleton
import QtQuick
QtObject {
    property bool scanning: false
    property bool reduceMotion: true
    property string theme: ""
    property string ecus: '[{"key":"pcm","name":"Engine"}]'
    property string dtcs: '{"pcm":{"dtcs":[]}}'
    property string engine: '{"NE":{"v":850}}'
    property string status: "{}"
    property string maintenance: "{}"
    property string freezeInfo: "{}"
    property string condition: "{}"
    function markerCheck(kind, note, miles) { return "" }
    property string health: "{}"
}
"#, r#"
import QtQuick
import QtTest
import com.hondascan.app
Item {
    width: 1000; height: 800
    Hero { id: hero; width: parent.width }
    CodesList { id: codes; width: parent.width }
    Health { id: healthCard; width: parent.width }
    TestCase {
        name: "ScanCoverage"; when: windowShown
        function test_coverage() {
            const state = { systems: [{ key: "pcm", name: "Engine" }], unavailable: ["ABS/VSA", "EPS"] }
            AppModel.health = JSON.stringify(state)
            compare(hero.words[0], "Partial scan")
            verify(hero.words[1].includes("ABS/VSA") && hero.words[1].includes("EPS"))
            compare(hero.mark, "warn")
            compare(codes.headline, "Partial scan")
            compare(healthCard.totalText, "Partial scan")
            verify(healthCard.note.includes("EPS"))
            state.faults = 1
            AppModel.health = JSON.stringify(state)
            AppModel.dtcs = JSON.stringify({pcm: {dtcs: [{kind:"confirmed", full:"P0300", text:"Misfire"}]}})
            compare(hero.mark, "fault")
            compare(codes.headline, "1 code")
            compare(healthCard.totalText, "1 confirmed fault")
            verify(healthCard.note.includes("EPS"))
            AppModel.dtcs = '{"pcm":{"dtcs":[]}}'
            AppModel.health = JSON.stringify({systems: state.systems, unavailable: []})
            compare(hero.mark, "ok")
            compare(codes.headline, "All clear")
            compare(healthCard.totalText, "All clear")
            AppModel.ecus = "[]"
            AppModel.health = "{}"
            compare(hero.mark, "warn")
            compare(codes.headline, "No systems found")
            compare(healthCard.totalText, "No systems found")
        }
    }
}
"#);
}
