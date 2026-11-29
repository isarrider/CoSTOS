//! `costos-pt1000`: Pt1000 measurement for the discrete HAT front end.
//!
//! Gemini's board (HAT-development 4.2, D26–D29) measures each Pt1000
//! without an ADC: the sensor sits in a divider, a comparator slices a
//! 72 Hz RC ramp at the divider voltage, and the Pi times the comparator's
//! pulses on a GPIO. In each measurement round known reference resistors
//! are switched in place of the sensor and measured the same way. This
//! crate turns those pulse timestamps into °C:
//!
//! ```text
//!  GPIO edge timestamps ──► edges::decode ──► duty (high fraction)
//!                                                   │
//!  references' duties ──► ramp::Calibration::fit ──►│ ramp model inverted
//!                                                   ▼
//!                              resistance − 50 Ω series ──► cvd ──► °C
//! ```
//!
//! - [`edges`]: whole periods from the timestamps, outliers (late
//!   interrupts) rejected, mean duty.
//! - [`ramp`]: the exact model of the ramp and divider, the self-test
//!   calibration (two or three references), and its inversion.
//! - [`cvd`]: Callendar–Van Dusen, resistance ↔ temperature.
//! - [`measure`]: one sensor reading as a `costos_core::Reading`, with the
//!   faults mapped (stuck high or out of range above: open; below: short;
//!   failed self-test, too few periods, interference: read error).
//!
//! **Checked in the tests against Gemini's own ngspice netlist** (TI LM393
//! model): with three references the conversion is within 0.03 K over
//! −20…250 °C, with the two references of Rev D within 0.25 K on the
//! nominal circuit but up to several K over the ramp network's 1 %
//! tolerances; hence the third reference recommended in HAT-development
//! 4.2. The effect of Linux timestamp jitter is in the `jitter` example
//! and ARCHITECTURE 5.1.
//!
//! `std` (it needs `ln`); it runs in the Linux hardware layer, not in the
//! `no_std` control crates.

pub mod cvd;
pub mod edges;
pub mod ramp;

use costos_core::{Celsius, Reading, SensorFault};

use crate::edges::{Edge, EdgeConfig, EdgeError};
use crate::ramp::{Calibration, ConvertError};

/// What the line showed when there were no edges at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Stayed high: sense above the whole ramp (open sensor).
    High,
    /// Stayed low: sense below the whole ramp (shorted sensor).
    Low,
}

/// One sensor: edges of its window (and the line level, for a stuck
/// output) through a round's calibration to a reading.
pub fn measure(cal: &Calibration, edges: &[Edge], level: Level, cfg: &EdgeConfig) -> Reading {
    let duty = match edges::decode(edges, cfg) {
        Ok(d) => d,
        Err(EdgeError::Stuck) => {
            return Err(match level {
                Level::High => SensorFault::OpenCircuit,
                Level::Low => SensorFault::ShortCircuit,
            });
        }
        Err(EdgeError::TooFew | EdgeError::Noise) => return Err(SensorFault::ReadError),
    };
    let ohms = cal.sensor_ohms(duty.high_fraction).map_err(|e| match e {
        ConvertError::AboveRange => SensorFault::OpenCircuit,
        ConvertError::BelowRange => SensorFault::ShortCircuit,
        ConvertError::SelfTest => SensorFault::ReadError,
    })?;
    #[allow(clippy::cast_possible_truncation)]
    Celsius::new(cvd::temperature(ohms) as f32).ok_or(SensorFault::ReadError)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edges::synth::{Noise, edges};
    use crate::ramp::{Divider, Ramp, RampNetwork};

    /// End to end: a "true" circuit (ramp network 1 % off, v_sat 0.035),
    /// references and sensor measured through jittered edges (20 µs, 3 %
    /// late interrupts), three references, 72 periods each (1 s).
    #[test]
    fn end_to_end_with_jitter() {
        let truth = Ramp::new(
            &RampNetwork {
                r107: 390e3 * 1.01,
                r108: 100e3 * 0.99,
                ..RampNetwork::REV_D
            },
            0.035,
        );
        let d = Divider::REV_D;
        let mut noise = Noise::new(42);
        let cfg = EdgeConfig::REV_D;
        let window = |r_path: f64, noise: &mut Noise| {
            edges(
                truth.high_fraction(d.sense(r_path)),
                0.0138,
                72,
                20e-6,
                0.03,
                noise,
            )
        };
        let refs: Vec<(f64, f64)> = [1000.0, 1500.0, 2000.0]
            .iter()
            .map(|&r| {
                (
                    r,
                    edges::decode(&window(r, &mut noise), &cfg)
                        .unwrap()
                        .high_fraction,
                )
            })
            .collect();
        let cal = Calibration::fit(&RampNetwork::REV_D, d, &refs).unwrap();
        for t in [0.0, 40.0, 90.0, 130.0] {
            let r = cvd::resistance(t) + d.r_series;
            let got = measure(&cal, &window(r, &mut noise), Level::Low, &cfg).unwrap();
            assert!(
                (f64::from(got.get()) - t).abs() < 0.4,
                "{t} °C: {}",
                got.get()
            );
        }
    }

    #[test]
    fn faults_map_to_sensor_faults() {
        let ramp = Ramp::new(&RampNetwork::REV_D, 0.03);
        let d = Divider::REV_D;
        let refs = [
            (1000.0, ramp.high_fraction(d.sense(1000.0))),
            (2000.0, ramp.high_fraction(d.sense(2000.0))),
        ];
        let cal = Calibration::fit(&RampNetwork::REV_D, d, &refs).unwrap();
        let cfg = EdgeConfig::REV_D;
        assert_eq!(
            measure(&cal, &[], Level::High, &cfg),
            Err(SensorFault::OpenCircuit)
        );
        assert_eq!(
            measure(&cal, &[], Level::Low, &cfg),
            Err(SensorFault::ShortCircuit)
        );
        let few = edges(0.3, 0.0138, 3, 0.0, 0.0, &mut Noise::new(1));
        assert_eq!(
            measure(&cal, &few, Level::Low, &cfg),
            Err(SensorFault::ReadError)
        );
    }
}
