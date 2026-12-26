//! Airflow estimates shared by the recorder and the Performance screen.
//! Inputs must come from one engine response. CANFI 2610 carries NE, VSP, GAIR
//! and TOUT together (can_signal_parts). FC on 2660 can lag a throttle change.

/// Approximate crank hp per g/s of air. This is not a calibrated torque model.
const HP_PER_GS: f64 = 1.25;
const MIN_POWER_GS: f64 = 4.0;

#[derive(Default, Clone, Copy)]
pub struct Airflow {
    // Some ECUs and simulated profiles leave unsupported fields zero-filled.
    // Treat a zero pulse as fuel cut only after observing a working injector signal.
    pub(crate) injector_seen: bool,
}

impl Airflow {
    pub fn hp(&mut self, kmh: f64, rpm: f64, air: f64, injector_ms: Option<f64>) -> Option<f64> {
        if let Some(ms) = injector_ms {
            if !ms.is_finite() || ms < 0.0 { return None; }
            self.injector_seen |= ms > 0.0;
        }
        if self.injector_seen && injector_ms.is_none_or(|ms| ms <= 0.0) { return None; }
        if !(kmh.is_finite() && kmh > 0.0 && rpm.is_finite() && rpm > 0.0 && air.is_finite() && air > MIN_POWER_GS) {
            return None;
        }
        Some(air * HP_PER_GS)
    }
}

pub fn torque_lbft(hp: f64, rpm: f64) -> Option<f64> {
    (rpm >= 1000.0 && rpm.is_finite()).then(|| hp * 5252.0 / rpm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_pulse_filters_overrun_when_the_signal_is_live() {
        let mut a = Airflow::default();
        assert_eq!(a.hp(0.0, 800.0, 4.14, Some(1.0)), None);
        assert_eq!(a.hp(116.0, 3674.0, 11.27, Some(0.0)), None);
        assert_eq!(a.hp(116.0, 3674.0, 11.27, None), None);
        assert_eq!(a.hp(76.0, 6127.0, 139.43, Some(4.0)), Some(139.43 * 1.25));
        assert_eq!(a.hp(76.0, 6127.0, f64::NAN, Some(4.0)), None);
        assert_eq!(torque_lbft(20.0, 800.0), None);
    }

    #[test]
    fn unpopulated_injector_fields_keep_the_airflow_fallback() {
        for pulse in [None, Some(0.0)] {
            let mut a = Airflow::default();
            assert_eq!(a.hp(50.0, 2500.0, 2.5, pulse), None);
            assert_eq!(a.hp(60.0, 2500.0, 15.0, pulse), Some(18.75));
        }
    }
}
