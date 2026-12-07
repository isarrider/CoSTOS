//! Where the S1 noise comes from, and what averaging buys.
//!
//! Runs the S1 reader's real window sequence (`costos-hal` s1.rs: the three
//! references first, then `S, 1.0k, S, 1.5k, S, 2.0k, …`, 350 ms = 25
//! periods per window), each window decoded from synthetic edges with
//! interrupt jitter and 1 % late interrupts, as on the simulated HAT.
//! Every sensor window is converted with the calibration from the newest
//! three reference duties. Prints the noise (σ of the readings) and the
//! bias at 25 / 100 / 200 °C for:
//!
//! | Row | Sensor windows | Reference windows | Reading |
//! |---|---|---|---|
//! | as built | noisy | noisy | one window |
//! | perfect refs | noisy | no jitter | one window |
//! | perfect sensor | no jitter | noisy | one window |
//! | A | noisy | noisy | mean resistance of the last two sensor windows |
//! | A + D2 | noisy | each the mean of its last 2 measurements | as A |
//! | A + D4, A + D8 | noisy | each the mean of its last 4 / 8 measurements | as A |
//! | D8 alone | noisy | the mean of its last 8 | one window |
//!
//! "perfect refs" vs "perfect sensor" splits the noise into the part from
//! the sensor windows and the part the calibration adds (they add as
//! squares: σ² ≈ σ_sensor² + σ_cal²).
//!
//! ```text
//! cargo run --release -p costos-pt1000 --example s1_noise_split [jitter_us]
//! ```

// A measuring tool on fixed arrays: indexing and plain arithmetic are
// fine here, as in the other examples.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    clippy::print_stdout
)]

use std::collections::VecDeque;

use costos_pt1000::cvd;
use costos_pt1000::edges::synth::{Noise, edges};
use costos_pt1000::edges::{EdgeConfig, decode};
use costos_pt1000::ramp::{Calibration, Divider, Ramp, RampNetwork};

/// Ramp period of the board, s.
const PERIOD_S: f64 = 0.0138;
/// Periods in a 350 ms window.
const PERIODS: usize = 25;
/// The references, Ω.
const REFS: [f64; 3] = [1000.0, 1500.0, 2000.0];

/// One configuration of the experiment.
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    sensor_jitter: bool,
    ref_jitter: bool,
    /// Sensor windows averaged per reading.
    sensor_avg: usize,
    /// Measurements averaged per reference.
    ref_avg: usize,
}

const CASES: [Case; 8] = [
    Case {
        name: "as built",
        sensor_jitter: true,
        ref_jitter: true,
        sensor_avg: 1,
        ref_avg: 1,
    },
    Case {
        name: "perfect refs",
        sensor_jitter: true,
        ref_jitter: false,
        sensor_avg: 1,
        ref_avg: 1,
    },
    Case {
        name: "perfect sensor",
        sensor_jitter: false,
        ref_jitter: true,
        sensor_avg: 1,
        ref_avg: 1,
    },
    Case {
        name: "A: 2 sensor windows",
        sensor_jitter: true,
        ref_jitter: true,
        sensor_avg: 2,
        ref_avg: 1,
    },
    Case {
        name: "A + D2: refs over 2",
        sensor_jitter: true,
        ref_jitter: true,
        sensor_avg: 2,
        ref_avg: 2,
    },
    Case {
        name: "A + D4: refs over 4",
        sensor_jitter: true,
        ref_jitter: true,
        sensor_avg: 2,
        ref_avg: 4,
    },
    Case {
        name: "A + D8: refs over 8",
        sensor_jitter: true,
        ref_jitter: true,
        sensor_avg: 2,
        ref_avg: 8,
    },
    Case {
        name: "D8 alone",
        sensor_jitter: true,
        ref_jitter: true,
        sensor_avg: 1,
        ref_avg: 8,
    },
];

/// Mean of a queue (never empty where it's used).
fn mean(q: &VecDeque<f64>) -> f64 {
    q.iter().sum::<f64>() / q.len().max(1) as f64
}

/// σ and bias of the readings against the true temperature, K.
fn run(case: Case, t_true: f64, jitter_s: f64, readings: usize) -> (f64, f64) {
    let truth = Ramp::new(&RampNetwork::REV_D, 0.035);
    let d = Divider::REV_D;
    let cfg = EdgeConfig::REV_D;
    let mut noise = Noise::new(4711);
    let r_sensor = cvd::resistance(t_true) + d.r_series;
    // One window on a path; `None` when the decoder rejects it.
    let window = |r_path: f64, jitter: bool, noise: &mut Noise| {
        let e = edges(
            truth.high_fraction(d.sense(r_path)),
            PERIOD_S,
            PERIODS,
            if jitter { jitter_s } else { 0.0 },
            if jitter { 0.01 } else { 0.0 },
            noise,
        );
        decode(&e, &cfg).ok().map(|x| x.high_fraction)
    };
    let mut refs: [VecDeque<f64>; 3] = Default::default();
    let mut sensor: VecDeque<f64> = VecDeque::new();
    let mut temps = Vec::with_capacity(readings);
    // The first calibration: 3, 2, 1.
    for i in [2_usize, 1, 0] {
        if let Some(h) = window(REFS[i], case.ref_jitter, &mut noise) {
            refs[i].push_back(h);
        }
    }
    let cycle = [None, Some(0_usize), None, Some(1), None, Some(2)];
    let mut k = 0;
    while temps.len() < readings {
        match cycle[k % cycle.len()] {
            Some(i) => {
                if let Some(h) = window(REFS[i], case.ref_jitter, &mut noise) {
                    refs[i].push_back(h);
                    while refs[i].len() > case.ref_avg {
                        refs[i].pop_front();
                    }
                }
            }
            None => {
                let pairs: Vec<(f64, f64)> =
                    REFS.iter().zip(&refs).map(|(&o, q)| (o, mean(q))).collect();
                let Ok(cal) = Calibration::fit(&RampNetwork::REV_D, d, &pairs) else {
                    k += 1;
                    continue;
                };
                if let Some(ohms) = window(r_sensor, case.sensor_jitter, &mut noise)
                    .and_then(|h| cal.sensor_ohms(h).ok())
                {
                    sensor.push_back(ohms);
                    while sensor.len() > case.sensor_avg {
                        sensor.pop_front();
                    }
                    // Only full averages count (the first reading of a run
                    // would be a single window).
                    if sensor.len() == case.sensor_avg {
                        temps.push(cvd::temperature(mean(&sensor)));
                    }
                }
            }
        }
        k += 1;
    }
    let n = temps.len() as f64;
    let m = temps.iter().sum::<f64>() / n;
    let sd = (temps.iter().map(|t| (t - m).powi(2)).sum::<f64>() / n).sqrt();
    (sd, m - t_true)
}

fn main() {
    let jitter_us: f64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(20.0);
    println!("interrupt jitter σ = {jitter_us} µs, 1 % late interrupts, 2000 readings each\n");
    println!("| Case | σ 25 °C | σ 100 °C | σ 200 °C | bias 200 °C |");
    println!("|---|---|---|---|---|");
    for case in CASES {
        let r: Vec<(f64, f64)> = [25.0, 100.0, 200.0]
            .iter()
            .map(|&t| run(case, t, jitter_us * 1e-6, 2000))
            .collect();
        println!(
            "| {} | {:.3} K | {:.3} K | {:.3} K | {:+.3} K |",
            case.name, r[0].0, r[1].0, r[2].0, r[2].1
        );
    }
}
