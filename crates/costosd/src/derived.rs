//! Values worked out from one control second for the metrics and the
//! overview: nothing here feeds back into the control.
//!
//! | Series (`costos_` + name) | How |
//! |---|---|
//! | `store_mean_celsius` | mean of S2 and S3 (both needed) |
//! | `store_content_kwh` | store volume × 4.18 MJ/m³K × (mean − reference temperature), from the settings' `store` section (reference store: 800 l from 20 °C, 0.93 kWh per K). With two sensors a coarse estimate: good for trends and overnight losses, not for exact balances |

use costos_config::Store;
use costos_cycle::CycleOutput;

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

/// All derived series of this second, for [`crate::metrics::sample`].
#[must_use]
pub fn series(out: &CycleOutput, store_model: &Store) -> Vec<(&'static str, f64)> {
    let mut v = Vec::new();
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
        let s = series(&out(40.0, Some(60.0)), &Store::default());
        assert!(s.iter().any(|(n, _)| *n == "store_content_kwh"));
    }
}
