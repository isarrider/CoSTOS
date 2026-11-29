//! How much Linux timestamp jitter costs in kelvin.
//!
//! For each jitter level and window length: 200 rounds of three
//! references and one sensor at 60 °C, every window decoded from
//! synthetic edges (interrupt latency |N(0, σ)| on every edge, plus 3 %
//! late interrupts of 0.2–2 ms), calibrated and converted as on the Pi.
//! Prints the RMS and the worst error.
//!
//! ```text
//! cargo run --release -p costos-pt1000 --example jitter
//! ```

use costos_pt1000::cvd;
use costos_pt1000::edges::synth::{Noise, edges};
use costos_pt1000::edges::{EdgeConfig, decode};
use costos_pt1000::ramp::{Calibration, Divider, Ramp, RampNetwork};
use costos_pt1000::{Level, measure};

fn main() {
    let truth = Ramp::new(&RampNetwork::REV_D, 0.03);
    let d = Divider::REV_D;
    let cfg = EdgeConfig::REV_D;
    let t_true = 60.0;
    println!("| jitter σ | window | RMS error | worst error |");
    println!("|---|---|---|---|");
    for sigma_us in [5.0, 20.0, 50.0, 100.0] {
        for periods in [36_usize, 72] {
            let mut noise = Noise::new(12_345);
            let mut sum2 = 0.0;
            let mut worst: f64 = 0.0;
            let rounds = 200;
            let win = |r: f64, noise: &mut Noise| {
                edges(
                    truth.high_fraction(d.sense(r)),
                    0.0138,
                    periods,
                    sigma_us * 1e-6,
                    0.03,
                    noise,
                )
            };
            for _ in 0..rounds {
                let refs: Vec<(f64, f64)> = [1000.0, 1500.0, 2000.0]
                    .iter()
                    .map(|&r| {
                        (
                            r,
                            decode(&win(r, &mut noise), &cfg).map_or(f64::NAN, |x| x.high_fraction),
                        )
                    })
                    .collect();
                let Ok(cal) = Calibration::fit(&RampNetwork::REV_D, d, &refs) else {
                    continue;
                };
                let r = cvd::resistance(t_true) + d.r_series;
                if let Ok(c) = measure(&cal, &win(r, &mut noise), Level::Low, &cfg) {
                    let e = f64::from(c.get()) - t_true;
                    sum2 += e * e;
                    worst = worst.max(e.abs());
                }
            }
            println!(
                "| {sigma_us} µs | {periods} periods ({:.1} s) | {:.2} K | {:.2} K |",
                periods as f64 * 0.0138,
                (sum2 / f64::from(rounds)).sqrt(),
                worst
            );
        }
    }
}
