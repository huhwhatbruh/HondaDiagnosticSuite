//! Display of values: display units, number formatting.
pub const MI: f64 = 1.0 / 1.609344;
pub const KW_PER_HP: f64 = 0.745699872;
pub const NM_PER_LBFT: f64 = 1.355817948;
pub const GAL: f64 = 3.785411784;
pub const PSI_PER_KPA: f64 = 0.145037738;

// All display models are built on the Qt thread. Worker replies retain source units.
thread_local! { static METRIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
pub fn metric() -> bool { METRIC.get() }
pub fn set_metric(value: bool) { METRIC.set(value); }

pub fn distance(km: f64) -> String {
    let (v, unit) = convert(km, "km");
    format!("{} {unit}", fmt(v))
}

pub fn economy(e: &crate::api::Economy) -> (f64, &'static str) {
    let (value, other, unit) = if metric() {
        (e.l_per_100km, e.mpg_us, "L/100 km")
    } else {
        (e.mpg_us, e.l_per_100km, "mpg")
    };
    // Older summaries can contain only one of the two readings.
    if value == 0.0 && other > 0.0 { (100.0 * MI * GAL / other, unit) } else { (value, unit) }
}

pub fn convert(v: f64, unit: &str) -> (f64, String) {
    if metric() {
        match unit {
            "hp" => return (v * KW_PER_HP, "kW".into()),
            "lb·ft" => return (v * NM_PER_LBFT, "N·m".into()),
            "N_m" => return (v, "N·m".into()),
            "kW" | "N·m" => return (v, unit.into()),
            "degC" | "°C" => return (v, "°C".into()),
            "degF" | "°F" => return ((v - 32.0) / 1.8, "°C".into()),
            "MPH" | "mph" => return (v / MI, "km/h".into()),
            "mile" | "mi" => return (v / MI, "km".into()),
            "Km" | "km" => return (v, "km".into()),
            "km/h" => return (v, "km/h".into()),
            "Litre" => return (v, "L".into()),
            "gal_us/sec" => return (v * GAL, "L/s".into()),
            "Inch" => return (v * 25.4, "mm".into()),
            "kPa" | "kPaG" => return (v / 100.0, "bar".into()),
            "MPa" => return (v * 10.0, "bar".into()),
            "bar" => return (v, "bar".into()),
            "psi" => return (v / (100.0 * PSI_PER_KPA), "bar".into()),
            "hPa" | "mBar" => return (v / 1000.0, "bar".into()),
            _ => {}
        }
    }
    match unit {
        "km/h" => (v * MI, "mph".into()),
        "degC" | "°C" => (v * 1.8 + 32.0, "°F".into()),
        "km" | "Km" => (v * MI, "mi".into()),
        "Litre" => (v / GAL, "gal".into()),
        "RPM" => (v, "rpm".into()),
        "degF" => (v, "°F".into()),
        // HDS's spellings of units that need no conversion, written the usual way (the value is untouched)
        "deg" => (v, "°".into()),
        "deg/s" => (v, "°/s".into()),
        "N_m" | "N·m" => (v / NM_PER_LBFT, "lb·ft".into()),
        "kW" => (v / KW_PER_HP, "hp".into()),
        "micros" => (v, "µs".into()),
        "Minute" => (v, "min".into()),
        "Hour" => (v, "h".into()),
        "TIMES" => (v, "times".into()),
        "mile" => (v, "mi".into()),
        "Inch" => (v, "in".into()),
        "MPH" => (v, "mph".into()),
        "Lux" => (v, "lx".into()),
        "kPa" | "kPaG" => (v * PSI_PER_KPA, "psi".into()),
        "MPa" => (v * 1000.0 * PSI_PER_KPA, "psi".into()),
        "bar" => (v * 100.0 * PSI_PER_KPA, "psi".into()),
        "hPa" | "mBar" => (v * 0.1 * PSI_PER_KPA, "psi".into()),
        "m/s2" => (v, "m/s²".into()),
        "l/min" => (v, "L/min".into()),
        "m3/h" => (v, "m³/h".into()),
        "mm3/s" => (v, "mm³/s".into()),
        "gal_us/sec" => (v, "gal/s".into()),
        "Kg" => (v, "kg".into()),
        u => (v, u.to_string()),
    }
}

/// 3 digits of precision, no more: whole numbers from 100 up, one decimal from 10, two below.
pub fn fmt(v: f64) -> String {
    if !v.is_finite() { return "—".into(); }
    let a = v.abs();
    let d = if a >= 100.0 || v.fract() == 0.0 { 0 } else if a >= 10.0 { 1 } else { 2 };
    let s = format!("{v:.d$}");
    let s = if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') { s[1..].to_string() } else { s };
    group(&s)
}

fn group(s: &str) -> String {
    let (int, frac) = s.split_once('.').map_or((s, ""), |(a, b)| (a, b));
    let neg = int.starts_with('-');
    let digits: Vec<char> = int.trim_start_matches('-').chars().collect();
    let mut out = String::new();
    for (i, c) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) { out.push(','); }
        out.push(*c);
    }
    format!("{}{}{}{}", if neg { "-" } else { "" }, out, if frac.is_empty() { "" } else { "." }, frac)
}

/// Honda's wording is sometimes ALL CAPITALS: sentence-case those, keep short words and anything with a digit.
pub fn tidy(s: &str) -> String {
    if s.is_empty() || s != s.to_uppercase() || !s.chars().collect::<Vec<_>>().windows(4).any(|w| w.iter().all(|c| c.is_ascii_uppercase())) { return s.to_string(); }
    const KEEP: [&str; 6] = ["EVAP", "VTEC", "PGM-FI", "SRS", "VSA", "CAN"];
    let out: Vec<String> = s.split(' ').map(|w| {
        let bare = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
        if w.chars().count() < 4 || w.chars().any(|c| c.is_ascii_digit()) || KEEP.contains(&bare) { w.to_string() } else { w.to_lowercase() }
    }).collect();
    let o = out.join(" ");
    let mut c = o.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn starts_with_word(s: &str, prefixes: &[&str]) -> bool {
    let up = s.to_uppercase();
    prefixes.iter().any(|p| {
        up.strip_prefix(p).is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphabetic()))
    })
}

pub fn state_on(s: &str) -> bool {
    starts_with_word(s, &["ON", "YES", "OK", "OPEN", "ACTIVE", "ENGAGED", "READY", "NORMAL", "COMPLETE", "PASS"])
}
pub fn state_off(s: &str) -> bool {
    starts_with_word(s, &["OFF", "NO", "CLOSE", "CLOSED", "INACTIVE", "NOT", "---"])
}

pub fn clock(s: f64) -> String {
    if !s.is_finite() || s <= 0.0 { return "0:00".into(); }
    let total = s.min(u64::MAX as f64) as u64;
    let (h, m, sec) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m}:{sec:02}") }
}

/// A signal's value as text and unit.
pub fn display(v: Option<&serde_json::Value>, unit: &str) -> (String, String) {
    match v {
        None | Some(serde_json::Value::Null) => ("—".into(), String::new()),
        Some(serde_json::Value::String(s)) => (s.clone(), String::new()),
        Some(x) => x.as_f64().map_or(("—".into(), String::new()), |n| { let (c, u) = convert(n, unit); (fmt(c), u) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers() {
        assert_eq!(fmt(3829.4), "3,829");
        assert_eq!(fmt(18.0), "18");
        assert_eq!(fmt(7.5), "7.50");
        assert_eq!(fmt(95.26), "95.3");
        assert_eq!(fmt(-1234.0), "-1,234");
        assert_eq!(convert(100.0, "degC"), (212.0, "°F".to_string()));
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(convert(14.5, "deg"), (14.5, "°".to_string()));
        assert_eq!(convert(NM_PER_LBFT, "N_m"), (1.0, "lb·ft".to_string()));
        let (psi, u) = convert(235.0, "kPa");
        assert!((psi - 34.08).abs() < 0.01 && u == "psi", "a tire at 235 kPa is 34.1 psi");
        assert!((convert(1.0, "bar").0 - 14.504).abs() < 0.001 && (convert(1.0, "MPa").0 - 145.04).abs() < 0.01);
        assert_eq!(convert(5.0, "V"), (5.0, "V".to_string()), "units that are already written normally pass through");
        assert_eq!(clock(65.0), "1:05");
        assert_eq!(clock(-5.0), "0:00");
        assert_eq!(clock(f64::NAN), "0:00");
        assert_eq!(clock(f64::INFINITY), "0:00");
        assert_eq!(fmt(0.0), "0");
        assert_eq!(fmt(-0.0), "0");
        assert_eq!(fmt(-0.001), "0.00");
        assert_eq!(fmt(f64::NAN), "—");
        assert_eq!(fmt(f64::INFINITY), "—");
    }

    #[test]
    fn tidy_states_display_and_more_units() {
        assert_eq!(tidy("EVAP PURGE VALVE 1"), "EVAP purge valve 1");
        assert_eq!(tidy("CHECK VTEC, VALVE"), "Check VTEC, valve");
        assert_eq!(tidy("Mixed Case Text"), "Mixed Case Text");
        assert_eq!(tidy("OK"), "OK");
        assert_eq!(tidy(""), "");
        assert!(state_on("ACTIVE") && state_on("on") && state_on("NORMAL") && !state_on("OFF") && !state_on("ONBOARD"));
        assert!(state_off("INACTIVE") && state_off("---") && state_off("CLOSED") && !state_off("OPEN") && !state_off("NORMAL") && !state_off("NONE") && !state_off("NOISE"));
        assert_eq!(display(None, "degC"), ("—".into(), String::new()));
        assert_eq!(display(Some(&serde_json::json!("ON")), ""), ("ON".into(), String::new()));
        assert_eq!(display(Some(&serde_json::json!(100.0)), "degC"), ("212".into(), "°F".into()));
        assert_eq!(convert(10.0, "Km").1, "mi");
        assert_eq!(convert(1.0, "Litre").1, "gal");
        assert_eq!(convert(1000.0, "hPa").1, "psi");
        assert_eq!(convert(2.0, "m/s2").1, "m/s²");
        assert_eq!(convert(3.0, "gal_us/sec").1, "gal/s");
    }
}
