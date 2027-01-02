//! Guards for the words on the QML screens: a phrase list
//! that must not appear in a string the person reads, and the numbers quoted in those strings checked against the
//! backend's own constants. Compiled only for tests: it guards screens, it is not one.
use std::fs;
use std::path::Path;

const QML: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/qml");
const BACKEND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../hondascan/src");

/// Words about where the data did not come from. A card says what it shows, not what it is not.
const STALE: &[&str] = &["not Honda", "Honda’s stored", "Honda's stored", "stored tables", "factory spec", "base map", "basemap", "not how the engine", "does not record"];

fn source(dir: &str, name: &str) -> String { fs::read_to_string(Path::new(dir).join(name)).unwrap_or_else(|e| panic!("{name}: {e}")) }

/// The banned phrases a line carries, matching either case: card text may shout.
fn banned(line: &str) -> Vec<&'static str> {
    STALE.iter().copied().filter(|b| line.to_lowercase().contains(&b.to_lowercase())).collect()
}

/// `pub const NAME: f64 = 2.0;` -> 2.0 (the backend's own text, at test time)
fn constant(file: &str, name: &str) -> f64 {
    let src = source(BACKEND, file);
    let line = src.lines().find(|l| l.contains(&format!("pub const {name}:"))).unwrap_or_else(|| panic!("{file} has no {name}"));
    line.split('=').nth(1).and_then(|v| v.split(';').next()).and_then(|v| v.trim().parse().ok()).unwrap_or_else(|| panic!("{name} does not parse: {line}"))
}

/// `readonly property real warnAt: 2    // note` -> 2.0
fn qml_number(src: &str, name: &str) -> f64 {
    let line = src.lines().find(|l| l.contains(&format!("property real {name}:"))).unwrap_or_else(|| panic!("Hero.qml has no {name}"));
    line.split(':').nth(1).and_then(|v| v.split("//").next()).and_then(|v| v.trim().parse().ok()).unwrap_or_else(|| panic!("{name} does not parse: {line}"))
}

#[test]
fn no_screen_text_carries_leftover_wording() {
    let mut hits = Vec::new();
    for entry in fs::read_dir(QML).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !name.ends_with(".qml") { continue; }
        for (n, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            if line.trim_start().starts_with("//") { continue; } // a comment is not on the card
            for bad in banned(line) { hits.push(format!("{name}:{}: “{bad}”", n + 1)); }
        }
    }
    // the words most cards now get from Rust (the part before each file's own tests: strings in tests describe cases, not cards)
    for name in [
        "actuator", "adapters", "backend", "baseline", "condition", "drive", "glance", "handback", "history",
        "kline", "live", "maintenance", "maps", "model", "names", "perf", "reference", "scannote",
        "selfcheck", "selftests", "systems", "sysview", "vehicle", "writes",
        "model/kline", "model/live", "model/maintenance", "model/ops", "model/perf", "model/screens",
    ] {
        let src = source(concat!(env!("CARGO_MANIFEST_DIR"), "/src"), &format!("{name}.rs"));
        let body = src.split("\n#[cfg(test)]\nmod tests").next().unwrap_or(&src);
        for (n, line) in body.lines().enumerate() {
            if line.trim_start().starts_with("//") || !line.contains('"') { continue; }
            for bad in banned(line) { hits.push(format!("{name}.rs:{}: “{bad}”", n + 1)); }
        }
    }
    assert!(hits.is_empty(), "wording about what the data is not, in a string the person reads (say what the card shows instead):\n{}", hits.join("\n"));
}

#[test]
fn the_knock_figure_marks_at_the_thresholds_the_backend_uses() {
    let hero = source(QML, "Hero.qml");
    assert_eq!(qml_number(&hero, "warnAt"), constant("alerts.rs", "KNOCK_WARN"), "Hero.qml warnAt must mirror KNOCK_WARN in hondascan/src/alerts.rs");
    assert_eq!(qml_number(&hero, "faultAt"), constant("alerts.rs", "KNOCK_FAULT"), "Hero.qml faultAt must mirror KNOCK_FAULT in hondascan/src/alerts.rs");
}

#[test]
fn the_drive_card_quotes_the_fuel_constants_and_the_economy_minimum_the_backend_uses() {
    let (afr, density) = (constant("trip.rs", "AFR"), constant("trip.rs", "DENSITY"));
    let drive = source(concat!(env!("CARGO_MANIFEST_DIR"), "/src"), "drive.rs");
    let drive = drive.split("#[cfg(test)]").next().unwrap_or("");
    assert!(drive.contains(&format!("airflow ÷ {afr} ÷ {density} g/cc")), "drive.rs fuel-flow note must quote AFR {afr} and density {density} (hondascan/src/trip.rs)");
    let trip = source(BACKEND, "trip.rs");
    assert!(trip.contains("km >= 0.1") && drive.contains("needs 100 m of driving")
        && drive.contains(&format!("needs about {:.0} ft of driving", 100.0 / 0.3048)), "the economy note and trip.rs `economy` must agree on the 0.1 km minimum");
}

#[test]
fn the_maps_card_names_the_warm_engine_threshold_the_backend_uses() {
    let warm = constant("maps.rs", "WARM");
    for (metric, expected) in [(true, format!("{warm:.0} °C")), (false, format!("{:.0} °F", warm * 1.8 + 32.0))] {
        crate::format::set_metric(metric);
        let maps = crate::maps::maps_json(Some(&crate::api::Maps::default()), "LAMBDA");
        assert!(maps["empty"].as_str().unwrap().contains(&format!("({expected})")));
    }
}

#[test]
fn the_condition_card_quotes_the_gate_the_backend_uses() {
    let (warm, hot) = (constant("condition.rs", "WARM_ECT"), constant("condition.rs", "HOT_ECT"));
    let cruise = constant("condition.rs", "CRUISE_KMH");
    let metric = crate::condition::METRIC_GATE;
    assert!(metric.contains(&format!("({warm} to {hot} °C)")));
    assert!(metric.contains(&format!("from {cruise} km/h")));
    let line = crate::condition::GATE_LINE;
    let f = crate::condition::f_of_c;
    assert!(line.contains(&format!("({:.0} to {:.0} °F)", f(warm), f(hot))), "the gate line must give {warm} and {hot} degC in °F: {line}");
    assert!(line.contains(&format!("from {:.0} mph", cruise * crate::condition::MPH_PER_KMH)), "the gate line must give {cruise} km/h in mph: {line}");
    let src = source(BACKEND, "condition.rs");
    assert!(src.contains("pub const IDLE_RPM: (f64, f64) = (500.0, 1000.0);") && line.contains("500 to 1000 rpm"), "idle range must agree with condition.rs");
}

#[test]
fn the_checker_catches_a_banned_phrase() {
    assert!(banned("This is not Honda's stored data").contains(&"Honda's stored"), "the checker must catch a banned phrase");
    assert!(banned("Say what the card shows.").is_empty(), "an ordinary sentence passes");
}

#[test]
fn the_drive_card_names_eruntm_for_engine_time() {
    let drive = source(concat!(env!("CARGO_MANIFEST_DIR"), "/src"), "drive.rs");
    let body = drive.split("\n#[cfg(test)]\nmod tests").next().unwrap_or(&drive);
    assert!(body.contains("PCM Eng Run Time") && body.contains("ERUNTM"), "drive.rs Engine time label/hint must name PCM Eng Run Time / ERUNTM to match hondascan/src/journal.rs");
}

#[test]
fn the_share_card_says_how_often_a_report_goes_out_as_the_backend_does() {
    let per_day = constant("share.rs", "MAX_PER_DAY");
    assert_eq!(per_day, 5.0, "ShareDialog.qml says at most five a day; change its wording with MAX_PER_DAY in hondascan/src/share.rs");
    let share = source(QML, "ShareDialog.qml");
    assert!(share.contains("only when there is something new, at most five a day"), "ShareDialog.qml must say how often reports go out");
    assert!(share.contains("hondascan share off"), "ShareDialog.qml must say how to turn sharing off (hondascan share off)");
    assert!(!share.to_lowercase().contains("sidebar"), "ShareDialog.qml must not claim the sharing toggle is in the sidebar");
}

#[test]
fn the_hero_and_ranges_match_backend_thresholds() {
    let min_rpm = constant("maps.rs", "MIN_RPM");
    assert!(source(QML, "Hero.qml").contains(&format!("engine.NE.v > {min_rpm:.0}")), "Hero.qml running threshold must match MIN_RPM in hondascan/src/maps.rs");

    let (vb_low, vb_high) = (constant("alerts.rs", "VB_LOW"), constant("alerts.rs", "VB_HIGH"));
    let (ect_warn, ect_fault) = (constant("alerts.rs", "ECT_WARN"), constant("alerts.rs", "ECT_FAULT"));
    let ranges = source(concat!(env!("CARGO_MANIFEST_DIR"), "/src"), "ranges.rs");
    assert!(ranges.contains(&format!("({vb_low:.1}, Tone::Fault)")) && ranges.contains(&format!("({vb_high:.1}, Tone::Warn)")),
        "ranges.rs VB thresholds must match VB_LOW={vb_low} / VB_HIGH={vb_high} in hondascan/src/alerts.rs");
    assert!(ranges.contains(&format!("({ect_warn:.1}, Tone::Data)")) && ranges.contains(&format!("({ect_fault:.1}, Tone::Warn)")),
        "ranges.rs ECT thresholds must match ECT_WARN={ect_warn} / ECT_FAULT={ect_fault} in hondascan/src/alerts.rs");
}

#[test]
fn maps_condition_and_maintenance_match_backend_constants() {
    let maps = source(concat!(env!("CARGO_MANIFEST_DIR"), "/src"), "maps.rs");
    let cyl_gap = constant("maps.rs", "CYL_GAP");
    let knock_flag = constant("maps.rs", "KNOCK_FLAG");
    let trim_flag = constant("maps.rs", "TRIM_FLAG");
    assert!(maps.contains(&format!("const KNOCK: f64 = {cyl_gap};")), "maps.rs KNOCK must match CYL_GAP={cyl_gap}");
    assert!(maps.contains(&format!("const KNOCK_MEAN: f64 = {knock_flag:.1};")), "maps.rs KNOCK_MEAN must match KNOCK_FLAG={knock_flag}");
    assert!(maps.contains(&format!("> {trim_flag}")), "maps.rs trim check must match TRIM_FLAG={trim_flag}");

    let min_sessions = constant("mapbaseline.rs", "MIN_SESSIONS");
    assert!(source(concat!(env!("CARGO_MANIFEST_DIR"), "/src"), "condition.rs")
        .contains(&format!("unwrap_or({min_sessions:.0})")), "condition.rs fallback must match MIN_SESSIONS={min_sessions}");

    let maint_backend = source(BACKEND, "maintenance.rs");
    assert!(maint_backend.contains("NOTE_MAX: usize = 2000;"), "NOTE_MAX changed in hondascan/src/maintenance.rs");
    assert!(source(concat!(env!("CARGO_MANIFEST_DIR"), "/src"), "maintenance.rs").contains("note.chars().count() > 2000"),
        "maintenance.rs note length check must match NOTE_MAX");
    assert!(source(QML, "MarkerDialog.qml").contains("/ 2000"), "MarkerDialog.qml counter must match NOTE_MAX");
}

#[test]
fn metric_display_agrees_with_the_controls_and_source_measurements() {
    use crate::format::{convert, set_metric};
    let sidebar = source(QML, "Sidebar.qml");
    assert!(sidebar.contains("Imperial") && sidebar.contains("Metric") && sidebar.contains("chooseMetric"));
    set_metric(true);
    for unit in ["°C", "degC"] {
        assert_eq!(convert(100.0, unit), (100.0, "°C".into()));
    }
    let tire = crate::sysview::figure("TIRE", "kPa", Some(&serde_json::json!(235)));
    assert_eq!(tire["text"], "2.35");
    assert!(tire["max"].is_null());
    assert_eq!(convert(100.0, "hp").1, "kW");
    assert_eq!(convert(235.0, "kPa"), (2.35, "bar".into()));
    assert_eq!(convert(0.1, "MPa"), (1.0, "bar".into()));
    assert_eq!(convert(100.0, "km/h"), (100.0, "km/h".into()));
    let hot = crate::sysview::figure("ECT", "degC", Some(&serde_json::json!(118)));
    assert_eq!(hot["unit"], "°C");
    assert_eq!(hot["max"], 140.0);
    assert_eq!(hot["tone"], 2);
    let card = crate::condition::card_json(Some(&serde_json::json!({
        "findings": [{"saw": "99 kPa, range 60-110 kPa"}]
    })), None);
    assert_eq!(card["findings"][0]["saw"], "0.99 bar, range 0.60-1.10 bar");
    assert_eq!(card["gate"], crate::condition::METRIC_GATE);
    let pressure = crate::sysview::figure("MAP", "kPa", Some(&serde_json::json!(95)));
    assert_eq!(pressure["max"], 1.2);
    assert_eq!(pressure["text"], "0.95");
    assert_eq!(crate::maintenance::check_marker("oil", "Filter", "10,000").unwrap().mileage_km, Some(10000.0));
    set_metric(false);
    assert!(crate::ranges::scale_for("TIRE", "kPa").is_none());
    assert_eq!(convert(100.0, "°C"), (212.0, "°F".into()));
    assert_eq!(convert(100.0, "degC"), (212.0, "°F".into()));
}

#[test]
fn sidebar_selects_both_display_modes() {
    crate::qmltest::run("units", r#"
pragma Singleton
import QtQuick
QtObject {
    property bool metric: false
    property bool scanning: false
    property bool reduceMotion: true
    property string theme: "night"
    property string ecus: "[]"
    property string dtcs: "{}"
    property string kline: "{}"
    function chooseMetric(value) { metric = value }
}
"#, r#"
import QtQuick
import QtTest
import com.hondascan.app
Item {
    width: 240; height: 680
    Sidebar { id: sidebar; anchors.fill: parent }
    TestCase {
        name: "DisplayUnits"; when: windowShown
        function test_switch() {
            const units = findChild(sidebar, "displayUnits")
            compare(units.current, "imperial")
            mouseClick(units, units.width * 0.75, units.height / 2)
            compare(units.current, "metric")
            mouseClick(units, units.width * 0.25, units.height / 2)
            compare(units.current, "imperial")
        }
    }
}
"#);
}

#[test]
fn performance_shows_live_readings_and_resets_peaks() {
    let screen = source(QML, "PerfView.qml");
    assert!(screen.contains("Timed runs") && screen.contains("root.runs"));
    for (symbol, label) in [("IALSTAT", "Idle air learning status"), ("IDLBLC", "Idle throttle position learning"),
                            ("PBFBSS", "Start clutch feedback learning"), ("AIMSTATRADAR2", "Radar aiming status")] {
        let signal = crate::api::SignalDef { symbol: symbol.into(), ..Default::default() };
        assert_eq!(crate::names::friendly(&signal).name, label);
    }
    crate::qmltest::run("peaks", r#"
pragma Singleton
import QtQuick
QtObject {
    property bool reduceMotion: true
    property string theme: "night"
    property int resets: 0
    property string perf: JSON.stringify({message: "", note: "Live", speed: {}, rpm: {}, g: {trail: [], peaks: "", source: ""}, stats: []})
    function perfReset() { resets++ }
}
"#, r#"
import QtQuick
import QtTest
import com.hondascan.app
Item {
    width: 900; height: 680
    PerfView { id: view; width: parent.width }
    TestCase {
        name: "Performance"; when: windowShown
        function test_peaks() {
            const reset = findChild(view, "resetPeaks")
            verify(reset.visible)
            compare(reset.text, "Reset times and peaks")
            mouseClick(reset)
            compare(AppModel.resets, 1)
            AppModel.perf = JSON.stringify({message: "Waiting"})
            verify(!reset.visible)
        }
    }
}
"#);
}

#[test]
fn eps_compound_write_cards_describe_the_backend_proof_and_conditions() {
    let backend = source(BACKEND, "write.rs");
    assert!(backend.contains("start: &[ROUTINE_CONTROL, 0x01, 0x48, 0xF7, 0xFF, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11]"), "STENDLEARN start frame");
    assert!(backend.contains("stop: Some(&[ROUTINE_CONTROL, 0x02, 0x48, 0xF7])"), "STENDLEARN stop frame");
    assert!(backend.contains("write: Some(&[WRITE_DID, 0x48, 0xFA, 0x01, 0x00, 0x00])"), "EPSSTANGCLR write frame");
    assert!(backend.contains("conditions: &[\"eps_engine_running\"]") && backend.contains("conditions: &[\"eps_engine_off\"]"), "EPS conditions");
    let actuator = source(BACKEND, "actuator.rs");
    assert!(actuator.contains("Check::Between(\"ZNE\", 500.0, 10200.0)"), "STENDLEARN 500 rpm condition");
    assert!(actuator.contains("Check::Between(\"ZNE\", 0.0, 0.0)"), "EPSSTANGCLR engine-off condition");

    let ecu = crate::api::Ecu { address: 0x30, system: "CANEPS".into(), display: "EPS".into(), ..Default::default() };
    let writes = [
        crate::api::WriteFn { key: "eps_stendlearn".into(), system: "CANEPS".into(), name: "Steering end position learning".into(),
            start: "31 01 48 F7 FF 11 11 11 11 11 11".into(), stop: "31 02 48 F7".into(), kind: "did_fields".into(),
            did: 0x480A, timeout_s: 30.0, poll_ms: 200, stop_on_success: true, snapshot: true,
            fields: vec![crate::api::WriteField { name: "ZEL_LEARNING_R".into(), byte: 21, mask: "02".into(), prompt: "Steer right full lock.".into() }],
            prompts: vec!["Steer right full lock.".into()],
            conditions: vec!["engine running at 500 rpm or more (HDS STENDLEARN sub_53ce: CANEPS,ZNE >= 0x7A120 milli-rpm = 500 rpm, DID 0x480A byte 10)".into()],
            read_back: "ZEL_LEARNING_R, ZEL_LEARNING_L and ZWL_STATUS all read 1 sequentially in DID 0x480A byte 21".into(), ..Default::default() },
        crate::api::WriteFn { key: "eps_stangclr".into(), system: "CANEPS".into(), name: "EPS steering angle sensor value clear".into(),
            start: "31 01 48 FB".into(), write: "2E 48 FA 01 00 00".into(), kind: "write_ack".into(), did: 0x480A, snapshot: true,
            conditions: vec!["engine not running (HDS EPSSTANGCLR notice: 1. Stop the engine; CANEPS,ZNE = 0 rpm, DID 0x480A byte 10)".into()],
            read_back: "positive WriteDataByIdentifier acknowledgement 6E 48 FA for 2E 48 FA 01 00 00; no readable learned-value field or read-back exists".into(),
            ..Default::default() },
    ];
    let v = crate::writes::writes_json(&ecu, &writes, Some("1HGCR2F3XFA000000"));
    let learn = &v["writes"][0];
    assert!(learn["when"].as_str().unwrap().contains("polls ZEL_LEARNING_R sequentially for up to 30 s each"), "{learn}");
    assert!(learn["dialog"]["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("Stage 1 instruction from HDS: Steer right full lock.")), "{learn}");
    let clr = &v["writes"][1];
    assert_eq!(clr["dialog"]["sends"], "Sends: 31 01 48 FB · then 2E 48 FA 01 00 00 (requires the positive 6E acknowledgement)");
    assert!(clr["dialog"]["stop_note"].as_str().unwrap().contains("no readable learned-value field"), "the dialog must not promise a readable field: {clr}");
    let ok = crate::api::WriteResult { kind: "write_ack".into(), ack: Some("6E 48 FA".into()), ..Default::default() };
    assert_eq!(crate::writes::result_text(&ok), "write acknowledgement 6E 48 FA");
    let failed = crate::api::WriteResult { kind: "write_ack".into(), errors: vec!["Clear has failed.".into()], ..Default::default() };
    assert!(crate::writes::result_text(&failed).starts_with("no write acknowledgement;"), "{failed:?}");
}

#[test]
fn separate_epb_pad_write_cards_describe_the_status_tail_and_conditions() {
    let backend = source(BACKEND, "write.rs");
    assert!(backend.contains("start: &[ROUTINE_CONTROL, 0x01, 0x41, 0x52]"), "separate EPB enter start frame");
    assert!(backend.contains("start: &[ROUTINE_CONTROL, 0x01, 0x41, 0x53]"), "separate EPB leave start frame");
    assert!(backend.contains("tail: &[(7, 0x0E)]"), "separate EPB enter reply tail check");
    assert!(backend.contains("conditions: &[\"epb_wheels_stopped\", \"epb_battery_10\", \"epb_spbl_55\"]"), "enter conditions");
    assert!(backend.contains("conditions: &[\"epb_wheels_stopped\", \"epb_battery_10\", \"epb_spbl_96\"]"), "leave conditions");
    let actuator = source(BACKEND, "actuator.rs");
    assert!(actuator.contains("Check::AllEq(&[(\"C_FL_VW\", 0), (\"C_FR_VW\", 0), (\"C_RL_VW\", 0), (\"C_RR_VW\", 0)])"), "four wheel speeds 0");
    assert!(actuator.contains("Check::Between(\"BATV\", 10.01, 20.0)"), "battery above 10 V");
    assert!(actuator.contains("Check::Eq(\"SPBL\", 0x55)") && actuator.contains("Check::Eq(\"SPBL\", 0x96)"), "SPBL branch states");

    let ecu = crate::api::Ecu { address: 0x29, system: "CANEPB".into(), display: "EPB".into(), ..Default::default() };
    let ent = crate::api::WriteFn {
        key: "epb_sep_pad_enter".into(), system: "CANEPB".into(), name: "Separate EPB pad exchange mode: enter (parking brake unit)".into(),
        start: "31 01 41 52".into(), monitor: "31 03 41 52".into(), kind: "routine_status".into(), timeout_s: 60.0, poll_ms: 500,
        conditions: vec![
            "all four wheel speeds 0 (HDS EPB pad mode sub_1aca: EPB,C_FL_VW, C_FR_VW, C_RL_VW and C_RR_VW = 0)".into(),
            "battery above 10 V (HDS EPB pad mode sub_1aca: EPB,BATV must exceed 0x2710 mV, DID 0x4101 byte 26)".into(),
            "separate EPB unit in state 0x55 for the enter routine (HDS EPB pad mode sub_1d27: EPB,SPBL = 0x55, DID 0x4101 byte 23)".into(),
        ],
        read_back: "routine 0x4152 status: 0x7F while pending, 0 when complete, plus wire byte 7 = 0x0E (HDS buffer byte 5 == 14), polled every 500 ms".into(),
        ..Default::default()
    };
    let v = crate::writes::writes_json(&ecu, &[ent], Some("1HGCR2F3XFA000000"));
    let card = &v["writes"][0];
    assert_eq!(card["when"], "sends 31 01 41 52 · then polls 31 03 41 52 for up to 60 s");
    assert_eq!(card["no_stop"], "HDS sends no stop");
    assert_eq!(card["conditions"].as_array().unwrap().len(), 3);
    let note = card["dialog"]["stop_note"].as_str().unwrap();
    assert!(note.contains("HDS sends no stop for this one"), "the dialog must not promise a stop: {card}");
    assert!(card["dialog"]["reads_back"].as_str().unwrap().contains("wire byte 7 = 0x0E"), "the dialog must show the tail check: {card}");
    let ok = crate::api::WriteResult { kind: "routine_status".into(), pending: Some(0x7F), old_value: Some(0x55), new_value: Some(0), ..Default::default() };
    assert_eq!(crate::writes::result_text(&ok), "routine status 0x7F -> 0x00");
}

#[test]
fn separate_epb_calibration_write_card_describes_snapshot_and_velocity_gate() {
    let backend = source(BACKEND, "write.rs");
    assert!(backend.contains("key: \"epb_sep_sensor_calibrate\""), "calibration key");
    assert!(backend.contains("start: &[ROUTINE_CONTROL, 0x01, 0x41, 0x50]"), "calibration start frame");
    assert!(backend.contains("conditions: &[\"epb_wheels_stopped\"]"), "calibration condition");
    assert!(backend.contains("label: \"CANEPB DID 0x4101 snapshot (SPBL, BATV, counters, switch)\", snapshot: true"), "calibration snapshot");
    let ecu = crate::api::Ecu { address: 0x29, system: "CANEPB".into(), display: "EPB".into(), ..Default::default() };
    let cal = crate::api::WriteFn {
        key: "epb_sep_sensor_calibrate".into(), system: "CANEPB".into(), name: "Separate EPB sensor calibration (parking brake unit)".into(),
        start: "31 01 41 50".into(), monitor: "31 03 41 50".into(), kind: "routine_status".into(), timeout_s: 60.0, poll_ms: 100,
        snapshot: true, old_label: "CANEPB DID 0x4101 snapshot (SPBL, BATV, counters, switch)".into(),
        conditions: vec!["all four wheel speeds 0 (HDS EPB pad mode sub_1aca and EPB sensor calibration sub_2981: EPB,C_FL_VW, C_FR_VW, C_RL_VW and C_RR_VW = 0)".into()],
        read_back: "routine 0x4150 status: 0x7F while pending, 0 when complete (wire 71 03 41 50 <status>), polled every 100 ms for up to hondascan's 60 s bound; old value is the full DID 0x4101 snapshot stored before the start; no stop request, no 10 01 and no automated ignition-cycle prompt".into(),
        ..Default::default()
    };
    let v = crate::writes::writes_json(&ecu, &[cal], Some("1HGCR2F3XFA000000"));
    let card = &v["writes"][0];
    assert_eq!(card["when"], "sends 31 01 41 50 · then polls 31 03 41 50 for up to 60 s");
    assert_eq!(card["no_stop"], "HDS sends no stop");
    assert_eq!(card["conditions"].as_array().unwrap().len(), 1);
    assert!(card["dialog"]["reads_back"].as_str().unwrap().contains("full DID 0x4101 snapshot"), "the dialog must show the snapshot backup: {card}");
    let ok = crate::api::WriteResult { kind: "routine_status".into(), pending: Some(0x7F), old_snapshot: Some("00".repeat(56)), new_value: Some(0), ..Default::default() };
    assert_eq!(crate::writes::result_text(&ok), "routine status 0x7F -> 0x00");
}

#[test]
fn edps_write_cards_describe_the_failure_status_and_conditions() {
    let backend = source(BACKEND, "write.rs");
    assert!(backend.contains("start: &[ROUTINE_CONTROL, 0x01, 0x6F, 0x08]"), "E-DPS G sensor learn start frame");
    assert!(backend.contains("start: &[ROUTINE_CONTROL, 0x01, 0x61, 0x73, 0x02]"), "E-DPS air purge start frame with option 2");
    assert!(backend.contains("failure: Some(0x80)"), "E-DPS failure status");
    assert!(backend.contains("conditions: &[\"edps_wheels_stopped\"]"), "G sensor conditions");
    assert!(backend.contains("conditions: &[\"edps_wheels_stopped\", \"edps_engine_running\"]"), "air purge conditions");
    let actuator = source(BACKEND, "actuator.rs");
    assert!(actuator.contains("Check::AllEq(&[(\"AHSVW1\", 0), (\"AHSVW2\", 0), (\"AHSVW3\", 0), (\"AHSVW4\", 0)])"), "four wheel speeds 0");
    assert!(actuator.contains("Check::Between(\"AHSNEN\", 500.01, 10200.0)"), "air purge engine speed condition");

    let ecu = crate::api::Ecu { address: 0x25, system: "E-DPS".into(), display: "E-DPS".into(), ..Default::default() };
    let air = crate::api::WriteFn {
        key: "edps_air_bleed".into(), system: "E-DPS".into(), name: "E-DPS rear differential air purge".into(),
        start: "31 01 61 73 02".into(), monitor: "31 03 61 73".into(), kind: "routine_status".into(), timeout_s: 60.0, poll_ms: 100,
        conditions: vec![
            "all four wheel speeds 0 (HDS EDPS_COMMON.StopVehicle: E-DPS,AHSVW1, AHSVW2, AHSVW3 and AHSVW4 = 0, DID 0x6112 bytes 22-29)".into(),
            "engine running above 500 rpm (HDS AIR_BLEED RunEngine: E-DPS,AHSNEN > 0x7A120 milli-rpm = 500 rpm, DID 0x6112 bytes 8-9)".into(),
        ],
        read_back: "routine 0x6173 status: 0x7F while pending, 0 complete, 0x80 failure (wire 71 03 61 73 <status>), polled every 100 ms for up to hondascan's 60 s bound".into(),
        ..Default::default()
    };
    let v = crate::writes::writes_json(&ecu, &[air], Some("1HGCR2F3XFA000000"));
    let card = &v["writes"][0];
    assert_eq!(card["when"], "sends 31 01 61 73 02 · then polls 31 03 61 73 for up to 60 s");
    assert_eq!(card["no_stop"], "HDS sends no stop");
    assert_eq!(card["conditions"].as_array().unwrap().len(), 2);
    assert!(card["dialog"]["stop_note"].as_str().unwrap().contains("HDS sends no stop for this one"), "the dialog must not promise a stop: {card}");
    assert!(card["dialog"]["reads_back"].as_str().unwrap().contains("0x80 failure"), "the dialog must show the failure status: {card}");
    let ok = crate::api::WriteResult { kind: "routine_status".into(), pending: Some(0x7F), old_value: Some(0), new_value: Some(0), ..Default::default() };
    assert_eq!(crate::writes::result_text(&ok), "routine status 0x7F -> 0x00");
    let failed = crate::api::WriteResult { kind: "routine_status".into(), pending: Some(0x7F), new_value: Some(0x80),
        errors: vec!["routine status 0x80 (HDS's failure status; the routine did not complete)".into()], ..Default::default() };
    assert!(crate::writes::result_text(&failed).starts_with("routine status 0x7F -> 0x80; "), "{failed:?}");
}

#[test]
fn abs_sensor_calibration_write_card_describes_prep_stage_and_error_bits() {
    let backend = source(BACKEND, "write.rs");
    assert!(backend.contains("start: &[ROUTINE_CONTROL, 0x01, 0x40, 0xC0, 0x00]"), "CANABS clear prep start frame");
    assert!(backend.contains("start: &[ROUTINE_CONTROL, 0x01, 0x40, 0xC1, 0x00]"), "CANABS calibration start frame with option 0");
    assert!(backend.contains("conditions: &[\"abs_wheels_stopped\"]"), "CANABS calibration condition");
    assert!(backend.contains("error_bits: Some(ABS_SENSOR_ERROR_BITS)"), "CANABS error-bit decoder");
    assert!(backend.contains("start_nrc: &[0x31]"), "HDS's accepted clear start NRC");
    let actuator = source(BACKEND, "actuator.rs");
    assert!(actuator.contains("Check::AllEq(&[(\"LFWSDAT\", 0), (\"RFWSDAT\", 0), (\"LRWSDAT\", 0), (\"RRWSDAT\", 0)])"), "four CANABS wheel speeds 0");
    assert!(actuator.contains("Condition { name: \"abs_wheels_stopped\""), "CANABS condition name");

    let ecu = crate::api::Ecu { address: 0x28, system: "CANABS".into(), display: "ABS/VSA".into(), ..Default::default() };
    let cal = crate::api::WriteFn {
        key: "abs_sensor_calibrate".into(), system: "CANABS".into(), name: "ABS/VSA all sensor calibration".into(),
        start: "31 01 40 C1 00".into(), monitor: "31 03 40 C1".into(), kind: "routine_status".into(), timeout_s: 60.0, poll_ms: 100,
        prep_start: "31 01 40 C0 00".into(), prep_monitor: "31 03 40 C0".into(), prep_start_nrc: vec![0x31],
        conditions: vec!["all four wheel speeds 0 (HDS CANABS_ALLSENSOR sub_1ec89 waits while HONDA ABS,LFWSDAT is above 0; hondascan requires CANABS LFWSDAT, RFWSDAT, LRWSDAT and RRWSDAT = 0, DID 0x4004 bytes 8-11)".into()],
        read_back: "routine 31 03 40 C1 status: 0x7F while pending, 0 when complete (wire 71 03 40 C1 <status>), polled every 100 ms for up to hondascan's 60 s bound; clear 0x40C0 runs first unless its start returns NRC 0x31 (accepted, monitor skipped); on calibration failure error bits at wire byte 5 are decoded (HDS sub_1e8b2 queries once more) with the HDS retry message; old value is the full 56-byte DID 0x4005 snapshot stored before the start; no stop request and no automated ignition-cycle prompt".into(),
        ..Default::default()
    };
    let v = crate::writes::writes_json(&ecu, &[cal], Some("1HGCR2F3XFA000000"));
    let card = &v["writes"][0];
    assert_eq!(
        card["when"],
        "sends prep 31 01 40 C0 00 · prep monitor 31 03 40 C0 (NRC 0x31 on the prep start skips its monitor) · then sends 31 01 40 C1 00 · then polls 31 03 40 C1 for up to 60 s"
    );
    assert_eq!(
        card["dialog"]["sends"],
        "Sends: prep 31 01 40 C0 00 · prep monitor 31 03 40 C0 (NRC 0x31 on the prep start skips its monitor) · then 31 01 40 C1 00 · monitor 31 03 40 C1"
    );
    assert_eq!(card["no_stop"], "HDS sends no stop");
    assert!(card["dialog"]["reads_back"].as_str().unwrap().contains("full 56-byte DID 0x4005 snapshot"), "{card}");
    assert!(card["dialog"]["reads_back"].as_str().unwrap().contains("error bits at wire byte 5"), "{card}");
    let notes = card["dialog"]["notes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect::<Vec<_>>();
    assert!(notes.iter().any(|n| n.contains("HDS runs the prep routine 31 01 40 C0 00 first") && n.contains("NRC 0x31 on its start skips that monitor")), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("HDS sends no stop for this one")), "{notes:?}");
    let ok = crate::api::WriteResult { kind: "routine_status".into(), pending: Some(0x7F), old_snapshot: Some("00".repeat(56)), new_value: Some(0), ..Default::default() };
    assert_eq!(crate::writes::result_text(&ok), "routine status 0x7F -> 0x00");
    let failed = crate::api::WriteResult { kind: "routine_status".into(), pending: Some(0x7F), new_value: Some(0x80),
        errors: vec!["Vehicle Speed Detection".into(), "Retry the sensor calibration.\nIf this error occurs again, reassemble the repaired part and retry sensor calibration.".into()], ..Default::default() };
    assert!(crate::writes::result_text(&failed).contains("Vehicle Speed Detection") && crate::writes::result_text(&failed).contains("Retry the sensor calibration."), "{failed:?}");
}

#[test]
fn service_examples_switch_cases_and_reset_selection_offline() {
    let examples = source(QML, "ServiceExamples.qml");
    assert!(examples.contains("Simulated readings only") && !examples.contains("AppModel."));
    assert!(source(QML, "LivePanel.qml").contains("Show service signals"));
    crate::qmltest::run("service_examples", r#"
pragma Singleton
import QtQuick
QtObject { property bool reduceMotion: true; property string theme: "night" }
"#, r#"
import QtQuick
import QtTest
import com.hondascan.app
Item {
    width: 360; height: 620
    ServiceExamples {
        id: panel; width: parent.width
        onCheck: (line, token) => showResult(token, "Checked " + line)
        groups: [{title:"CVT learning", input:"cvt 90 32 10 130 200 ?", format:"Mode and elapsed seconds", cases:[{name:"Abort",result:"Stopped"},{name:"Stored",result:"Read back"}]},
                 {title:"Camera aiming", input:"camera dynamic 540060AA", format:"HDS internal words", cases:[{name:"Short reply",result:"Incomplete"},{name:"States",input:"camera states static",result:"Buffers"}]},
                 {title:"Service packets", input:"packet IDAS 62 A8 30 00 00 00", cases:[{name:"IDAS A830",input:"packet IDAS 62 A8 30 00 00 00"}]},
                 {title:"Element A/T", input:"pat 05 19 71 12 00", cases:[{name:"Shaft speeds",input:"pat 05 19 71 12 00"}]}]
    }
    TestCase {
        name: "ServiceExamples"; when: windowShown
        function test_cases() {
            mouseClick(findChild(panel, "examplesToggle"))
            compare(panel.expanded, true)
            waitForRendering(panel)
            const input = findChild(panel, "offlineReadings")
            compare(input.text, "cvt 90 32 10 130 200 ?")
            mouseClick(findChild(panel, "checkReadings"))
            compare(panel.answer, "Checked " + input.text)
            const old = panel.revision
            input.text = "cvt 88"
            panel.showResult(old, "Late")
            compare(panel.answer, "")
            mouseClick(findChild(panel, "serviceCase1"))
            compare(findChild(panel, "exampleResult").text, "Read back")
            mouseClick(findChild(panel, "serviceGroup1"))
            compare(findChild(panel, "exampleResult").text, "Incomplete")
            compare(input.text, "camera dynamic 540060AA")
            verify(!findChild(panel, "comparePacket").visible)
            compare(findChild(panel, "readingsFormat").text, "HDS internal words")
            mouseClick(findChild(panel, "serviceCase1"))
            compare(input.text, "camera states static")
            verify(!findChild(panel, "comparePacket").visible)
            input.text = "hood 3"
            mouseClick(findChild(panel, "checkReadings"))
            verify(panel.answer.includes("selected sample format"))
            verify(input.width <= panel.width)
            verify(findChild(panel, "checkReadings").implicitWidth < input.width)
            verify(panel.implicitHeight < 620)
            mouseClick(findChild(panel, "serviceGroup2"))
            const pair = findChild(panel, "comparePacket")
            waitForRendering(panel)
            verify(pair.enabled)
            verify(pair.visible && pair.implicitWidth < input.width)
            mouseClick(pair)
            compare(input.text, "packet IDAS 62 A8 30 00 00 00 / 62 A8 30 00 00 00")
            verify(!pair.enabled)
            mouseClick(findChild(panel, "checkReadings"))
            compare(panel.answer, "Checked " + input.text)
            mouseClick(findChild(panel, "serviceGroup3"))
            const append = findChild(panel, "appendPat")
            waitForRendering(panel)
            verify(append.visible && append.enabled && append.implicitWidth < input.width)
            mouseClick(append)
            compare(input.text, "pat 05 19 71 12 00 > 05 19 71 12 00")
        }
    }
}
"#);
}


#[test]
fn service_and_chassis_readings_wrap_and_distinguish_availability() {
    for (file, name) in [("HistoryView.qml", "recordedService"), ("LivePanel.qml", "serviceSummary"), ("LivePanel.qml", "serviceComparison"), ("Health.qml", "chassisDetail")] {
        let qml = source(QML, file);
        let row = qml.split_once(&format!("objectName: \"{name}\"")).unwrap().1.split('}').next().unwrap();
        for rule in ["width: parent.width", "wrapMode: Text.WordWrap", "textFormat: Text.PlainText", "pixelSize: Theme.t14"] {
            assert!(row.contains(rule), "{file} {rule}");
        }
    }
    let service = source(QML, "ServiceExamples.qml");
    assert!(service.contains("Check supplied readings offline"));
    assert!(service.contains("Restore sample"));
    assert!(service.contains("Add Element sample"));
    assert!(source(QML, "HistoryView.qml").contains("Recorded service readings"));
    for label in ["Set reference", "Clear reference", "Reference → current"] {
        assert!(source(QML, "LivePanel.qml").contains(label));
    }
}
