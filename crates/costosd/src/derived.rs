//! Values worked out from one control second for the metrics and the
//! overview: nothing here feeds back into the control.
//!
//! | Series (`costos_` + name) | How |
//! |---|---|
//! | `store_mean_celsius` | mean of S2 and S3 (both needed) |
//! | `upper_coil_delta_t` | S6 − S7, K: the heating water entering the upper coil minus leaving it. Positive: the heat pump heats the store; negative: the store pre-heats the heating water on its way to the house (installation.md) |
//! | `setting_delta_t_on_k`, `setting_delta_t_off_k`, `setting_speed_setpoint_k`, `setting_speed_min_percent`, `setting_store_max_celsius` | the settings in use, so the thresholds can be drawn as lines next to the values they act on |
//! | `settings_revision` | number of the settings revision in use; a step in it marks every settings change |
//! | `store_content_kwh` | store volume × 4.18 MJ/m³K × (mean − reference temperature), from the settings' `store` section (reference store: 800 l from 20 °C, 0.93 kWh per K). With two sensors a coarse estimate: good for trends and overnight losses, not for exact balances |

use costos_config::Store;
use costos_core::Reading;
use costos_cycle::{CycleConfig, CycleOutput};
use costos_web::snapshot::EXTRA;

/// The store's mean temperature and content, if S2 and S3 are valid.
#[must_use]
pub fn store(out: &CycleOutput, store: &Store) -> Option<(f64, f64)> {
    let r = &out.readings;
    match (r.store_bottom, r.store_top) {
        (Ok(b), Some(Ok(t))) => {
            let mean = (f64::from(b.get()) + f64::from(t.get())) / 2.0;
            Some((mean, store.content_kwh(mean)))
        }
        _ => None,
    }
}

/// S6 − S7, if both are valid: positive when the heating water gives heat
/// to the store in the upper coil.
#[must_use]
pub fn upper_coil_delta_t(extra: &[Option<Reading>; EXTRA]) -> Option<f64> {
    match extra {
        [Some(Ok(s6)), Some(Ok(s7)), ..] => Some(f64::from(s6.get()) - f64::from(s7.get())),
        _ => None,
    }
}

/// All derived series of this second, for [`crate::metrics::sample`].
#[must_use]
pub fn series(
    out: &CycleOutput,
    store_model: &Store,
    extra: &[Option<Reading>; EXTRA],
    config: &CycleConfig,
    revision: u64,
) -> Vec<(&'static str, f64)> {
    let mut v = Vec::new();
    let sol = &config.solar;
    v.push(("setting_delta_t_on_k", f64::from(sol.delta_t.on.get())));
    v.push(("setting_delta_t_off_k", f64::from(sol.delta_t.off.get())));
    v.push((
        "setting_speed_setpoint_k",
        f64::from(sol.speed.setpoint.get()),
    ));
    v.push((
        "setting_speed_min_percent",
        f64::from(sol.speed.min.percent()),
    ));
    v.push((
        "setting_store_max_celsius",
        f64::from(sol.store_max.max.get()),
    ));
    #[allow(clippy::cast_precision_loss)]
    v.push(("settings_revision", revision as f64));
    if let Some(d) = upper_coil_delta_t(extra) {
        v.push(("upper_coil_delta_t", d));
    }
    if let Some((mean, kwh)) = store(out, store_model) {
        v.push(("store_mean_celsius", mean));
        v.push(("store_content_kwh", kwh));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use costos_core::Celsius;

    fn out(bottom: f32, top: Option<f32>) -> CycleOutput {
        let cfg = costos_sim::Scenario::summer_day().cycle_config();
        let raw = costos_cycle::Readings {
            collector: Ok(Celsius::from_const(30.0)),
            store_bottom: Ok(Celsius::from_const(bottom)),
            store_top: top.map(|t| Ok(Celsius::from_const(t))),
            flow: None,
            ret: None,
        };
        costos_cycle::step(
            &cfg,
            costos_cycle::CycleState::default(),
            costos_core::Seconds::new(0),
            costos_core::TimeOfDay::MIDNIGHT,
            &raw,
        )
        .1
    }

    #[test]
    fn store_content() {
        let (mean, kwh) = store(&out(40.0, Some(60.0)), &Store::default()).unwrap();
        assert!((mean - 50.0).abs() < 1e-9);
        assert!((kwh - 27.87).abs() < 0.01);
        assert!(store(&out(40.0, None), &Store::default()).is_none());
        let cfg = costos_sim::Scenario::summer_day().cycle_config();
        let s = series(
            &out(40.0, Some(60.0)),
            &Store::default(),
            &[None; EXTRA],
            &cfg,
            7,
        );
        assert!(s.iter().any(|(n, _)| *n == "store_content_kwh"));
        assert!(
            s.iter()
                .any(|(n, v)| *n == "settings_revision" && (*v - 7.0).abs() < 1e-9)
        );
        assert!(
            s.iter()
                .any(|(n, v)| *n == "setting_delta_t_on_k" && (*v - 5.0).abs() < 1e-6)
        );
    }

    #[test]
    fn upper_coil() {
        let c = |v| Some(Ok(Celsius::from_const(v)));
        assert!(
            (upper_coil_delta_t(&[c(42.0), c(38.5), None, None, None]).unwrap() - 3.5).abs() < 1e-6
        );
        assert!(upper_coil_delta_t(&[c(42.0), None, c(30.0), None, None]).is_none());
    }
}
