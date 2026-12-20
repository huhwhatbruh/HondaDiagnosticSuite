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
    assert!(trip.contains("km >= 0.1") && drive.contains("needs 0.1 km of driving"), "the economy note and trip.rs `economy` must agree on the 0.1 km minimum");
}

#[test]
fn the_maps_card_names_the_warm_engine_threshold_the_backend_uses() {
    let warm = constant("maps.rs", "WARM");
    let both = format!("({warm:.0} °C, {:.0} °F)", warm * 9.0 / 5.0 + 32.0);
    let maps = crate::maps::maps_json(Some(&crate::api::Maps::default()), "LAMBDA");
    let text = maps["empty"].as_str().expect("an empty fuel map says why");
    assert!(text.contains(&both), "the maps card must say {both}, the warm-engine limit in hondascan/src/maps.rs: {text}");
}

#[test]
fn the_condition_card_quotes_the_gate_the_backend_uses() {
    let (warm, hot) = (constant("condition.rs", "WARM_ECT"), constant("condition.rs", "HOT_ECT"));
    let cruise = constant("condition.rs", "CRUISE_KMH");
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
