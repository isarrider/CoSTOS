//! Measures the packed history (ARCHITECTURE 7.1): bytes per second and
//! query time on the recorded BX days (`tests/replay`, vbus2influx, about
//! one value every 5 s in 0.1 K steps), held per second as shadow mode
//! sees them; the same days with HAT-like noise (0.12 K RMS, then rounded
//! to 0.1 K as costosd hands values over); and a
//! smooth synthetic day.
//!
//! Run: `cargo run --release -p costos-web --example history_size`

#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    clippy::print_stdout,
    clippy::unwrap_used // a measuring tool: a missing file should stop it loudly
)]

use std::time::Instant;

use costos_web::history::{History, Sample, Window};

/// One recorded row: time, S1…S5, relay, pwm.
fn rows(text: &str) -> Vec<(i64, [f32; 5], u8)> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.starts_with("unix_s") && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            let t: i64 = f.first()?.parse().ok()?;
            let mut s = [0.0; 5];
            for (k, v) in s.iter_mut().enumerate() {
                *v = f.get(k + 1)?.parse().ok()?;
            }
            let pwm: f32 = f.get(7)?.parse().ok()?;
            Some((t, s, pwm.clamp(0.0, 100.0) as u8))
        })
        .collect()
}

/// A Gaussian-ish noise from a small deterministic generator.
struct Noise(u64);
impl Noise {
    fn next(&mut self) -> f32 {
        // Sum of 4 uniforms, scaled to unit variance.
        let mut acc = 0.0;
        for _ in 0..4 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            acc += (self.0 >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
        }
        acc * (12.0_f32 / 4.0).sqrt()
    }
}

fn sample(t_s: i64, s: [f32; 5], pwm: u8, noise: Option<&mut Noise>) -> Sample {
    let mut x = Sample::empty(t_s * 1000);
    let mut temps = s;
    if let Some(n) = noise {
        for v in &mut temps {
            // Noise, then rounded to 0.1 K as costosd hands it over.
            *v = ((*v + 0.12 * n.next()) * 10.0).round() / 10.0;
        }
    }
    for (slot, v) in x.temps.iter_mut().zip(temps) {
        *slot = v;
    }
    x.speed = pwm;
    x.requested = pwm;
    x.bx_speed = pwm;
    x.delta_t = temps[0] - temps[1];
    x.delta_t_status = if pwm > 0 { 2 } else { 0 };
    // Heat as CoSTOS computes it, roughly: flow × ΔT(S4 − S5).
    x.heat_w = if pwm > 0 {
        (temps[3] - temps[4]) * 40.0 * f32::from(pwm) / 100.0 * 4.0
    } else {
        f32::NAN
    };
    x
}

fn measure(name: &str, samples: impl Iterator<Item = Sample>) {
    let mut h = History::new(400 * 86_400);
    let mut n = 0_usize;
    for s in samples {
        h.push(s);
        n += 1;
    }
    let bytes = h.bytes();
    // Dump the blocks for trying general compressors on top.
    if let Ok(dir) = std::env::var("DUMP") {
        let _ = std::fs::create_dir_all(&dir);
        for (k, b) in h.packed_blocks().enumerate() {
            std::fs::write(
                format!(
                    "{dir}/{}-{k:05}.bin",
                    name.split_whitespace().next().unwrap_or("x")
                ),
                b,
            )
            .unwrap();
        }
    }
    let t = Instant::now();
    let q = h.query(Window {
        from_ms: None,
        to_ms: None,
        points: 720,
    });
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{name:<34} {n:>9} s  {:>6.2} B/s  {:>7.2} MB/day  (unpacked 64 B/s: {:>4.1}×)  query all → {} points in {ms:.0} ms",
        bytes as f64 / n as f64,
        bytes as f64 / n as f64 * 86_400.0 / 1e6,
        64.0 / (bytes as f64 / n as f64),
        q.t.len()
    );
}

fn main() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/replay");
    let mut days: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    days.sort();
    let all: Vec<Vec<(i64, [f32; 5], u8)>> = days
        .iter()
        .map(|p| rows(&std::fs::read_to_string(p).unwrap()))
        .collect();

    // Held per second, back to back: what shadow mode stores.
    let held = |noise: bool| {
        let mut out = Vec::new();
        let mut t_out = 1_764_000_000_i64;
        let mut n = Noise(7);
        for day in &all {
            for w in day.windows(2) {
                let (t0, s, pwm) = w[0];
                for _ in t0..w[1].0 {
                    out.push(sample(t_out, s, pwm, noise.then_some(&mut n)));
                    t_out += 1;
                }
            }
        }
        out
    };
    println!("{} recorded days", all.len());
    measure("recorded BX days (shadow mode)", held(false).into_iter());
    measure("same + 0.12 K noise (HAT-like)", held(true).into_iter());
    // Smooth: a sine day, like the simulator.
    measure(
        "smooth synthetic, 7 days",
        (0..7 * 86_400_i64).map(|k| {
            let d = (k as f32 / 86_400.0 * std::f32::consts::TAU).sin();
            sample(
                1_764_000_000 + k,
                [40.0 + 40.0 * d, 50.0, 55.0, 45.0 + 10.0 * d, 40.0],
                if d > 0.0 { 60 } else { 0 },
                None,
            )
        }),
    );
}
