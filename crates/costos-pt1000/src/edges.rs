//! From GPIO edge timestamps to one duty cycle, robust against Linux.
//!
//! **The problem.** The Pi timestamps each edge of the comparator output
//! (Linux GPIO character device v2, kernel timestamps). Those timestamps
//! are taken in the interrupt, so they carry its latency: typically
//! 10–50 µs of jitter, occasionally milliseconds when the system is busy
//! (SD card, USB, network), and on the Pi 5 the GPIOs sit behind RP1 on
//! PCIe. With Rev D's ramp **1 K ≈ 29 µs** of high time at 72 Hz, so one
//! period alone is worth little; many periods and outlier rejection are
//! needed.
//!
//! **What this does with one window of edges** (the caller discards the
//! first two periods after switching a channel, for settling):
//!
//! 1. Pairs edges into whole periods, rising edge to rising edge, with the
//!    falling edge between (high time). Missing edges break a period;
//!    it is skipped, not guessed.
//! 2. Takes the median period and drops every period more than ±2 % away
//!    from it (a late interrupt stretches one period and shortens the next).
//! 3. Takes the median duty of the rest and drops duties further than
//!    `max(4 × MAD, 0.002)` from it (an edge delayed within a period).
//! 4. Averages what is left.
//!
//! The result says how many periods it used, so the caller can refuse a
//! window with too few, and how many it rejected, which is worth logging:
//! a rising rejection rate is the first sign of a loaded or noisy system.

/// One edge of the comparator output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    /// Kernel timestamp, ns (monotonic).
    pub t_ns: u64,
    /// Rising (low → high) or falling.
    pub rising: bool,
}

/// The duty cycle of one window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Duty {
    /// Mean fraction of the period the line was high.
    pub high_fraction: f64,
    /// Median period, s (about 13.8 ms on Rev D; a slow drift is normal).
    pub period_s: f64,
    /// Periods used.
    pub used: usize,
    /// Periods rejected as outliers.
    pub rejected: usize,
}

/// Why a window gives no duty cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeError {
    /// No edges at all: the comparator output is stuck (the caller reads
    /// the line level: high = sense above the ramp, an open sensor; low =
    /// a short).
    Stuck,
    /// Fewer than `min_periods` usable periods.
    TooFew,
    /// More than `max_rate` edges per second: interference, not a ramp.
    Noise,
}

/// Window decoding parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeConfig {
    /// Usable periods needed (Rev D at 72 Hz: 36 periods in 0.5 s).
    pub min_periods: usize,
    /// Edges per second above which the window is noise (72 Hz gives 144).
    pub max_rate: f64,
    /// Allowed deviation of a period from the median, fraction.
    pub period_tolerance: f64,
}

impl EdgeConfig {
    /// For Rev D: at least 20 periods, at most 400 edges/s, ±2 %.
    pub const REV_D: Self = Self {
        min_periods: 20,
        max_rate: 400.0,
        period_tolerance: 0.02,
    };
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        return f64::NAN;
    }
    let mid = n / 2;
    if n % 2 == 1 {
        v.get(mid).copied().unwrap_or(f64::NAN)
    } else {
        let a = v.get(mid.saturating_sub(1)).copied().unwrap_or(f64::NAN);
        let b = v.get(mid).copied().unwrap_or(f64::NAN);
        0.5 * (a + b)
    }
}

/// Decodes one window of edges (in time order).
pub fn decode(edges: &[Edge], cfg: &EdgeConfig) -> Result<Duty, EdgeError> {
    let (Some(first), Some(last)) = (edges.first(), edges.last()) else {
        return Err(EdgeError::Stuck);
    };
    #[allow(clippy::cast_precision_loss)]
    let span = last.t_ns.saturating_sub(first.t_ns) as f64 * 1e-9;
    #[allow(clippy::cast_precision_loss)]
    if span > 0.0 && edges.len() as f64 / span > cfg.max_rate {
        return Err(EdgeError::Noise);
    }

    // 1. Whole periods: rise, fall, rise.
    let mut periods: Vec<(f64, f64)> = Vec::new(); // (period s, high fraction)
    for w in edges.windows(3) {
        if let [a, b, c] = w
            && a.rising
            && !b.rising
            && c.rising
            && a.t_ns < b.t_ns
            && b.t_ns < c.t_ns
        {
            #[allow(clippy::cast_precision_loss)]
            let period = c.t_ns.saturating_sub(a.t_ns) as f64 * 1e-9;
            #[allow(clippy::cast_precision_loss)]
            let high = b.t_ns.saturating_sub(a.t_ns) as f64 * 1e-9;
            periods.push((period, high / period));
        }
    }
    let total = periods.len();
    if total == 0 {
        return Err(EdgeError::TooFew);
    }

    // 2. Periods near the median period.
    let med_p = median(&mut periods.iter().map(|p| p.0).collect::<Vec<_>>());
    periods.retain(|p| (p.0 - med_p).abs() <= cfg.period_tolerance * med_p);

    // 3. Duties near the median duty.
    let mut duties: Vec<f64> = periods.iter().map(|p| p.1).collect();
    let med_d = median(&mut duties);
    let mut dev: Vec<f64> = duties.iter().map(|d| (d - med_d).abs()).collect();
    let mad = median(&mut dev);
    let limit = (4.0 * mad).max(0.002);
    let kept: Vec<f64> = duties
        .into_iter()
        .filter(|d| (d - med_d).abs() <= limit)
        .collect();

    if kept.len() < cfg.min_periods {
        return Err(EdgeError::TooFew);
    }
    #[allow(clippy::cast_precision_loss)]
    let mean = kept.iter().sum::<f64>() / kept.len() as f64;
    Ok(Duty {
        high_fraction: mean,
        period_s: med_p,
        used: kept.len(),
        rejected: total.saturating_sub(kept.len()),
    })
}

/// Test and simulation helper: edges of an ideal comparator output with
/// a given high fraction and period, plus timestamp jitter and occasional
/// late interrupts, from a fixed seed (no random crate, repeatable).
pub mod synth {
    use super::Edge;

    /// A small deterministic generator (xorshift64*) and Gaussian noise.
    #[derive(Clone, Debug)]
    pub struct Noise(u64);

    impl Noise {
        /// From a seed (non-zero).
        #[must_use]
        pub const fn new(seed: u64) -> Self {
            Self(if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            })
        }

        /// Uniform in [0, 1).
        pub fn uniform(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            let x = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
            #[allow(clippy::cast_precision_loss)]
            let v = (x >> 11) as f64 / (1_u64 << 53) as f64;
            v
        }

        /// Standard normal (Box–Muller).
        pub fn gauss(&mut self) -> f64 {
            let u1 = self.uniform().max(1e-12);
            let u2 = self.uniform();
            (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
        }
    }

    /// `periods` periods starting with a rising edge. Each edge is delayed
    /// by |N(0, jitter_s)| (interrupt latency only ever delays), and with
    /// probability `late_p` by a further 0.2–2 ms.
    #[must_use]
    pub fn edges(
        high_fraction: f64,
        period_s: f64,
        periods: usize,
        jitter_s: f64,
        late_p: f64,
        noise: &mut Noise,
    ) -> Vec<Edge> {
        let mut out = Vec::with_capacity(periods.saturating_mul(2).saturating_add(1));
        let mut push = |t: f64, rising: bool, noise: &mut Noise| {
            let mut delay = (noise.gauss() * jitter_s).abs();
            if noise.uniform() < late_p {
                delay += 0.2e-3 + 1.8e-3 * noise.uniform();
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let t_ns = ((t + delay) * 1e9) as u64;
            out.push(Edge { t_ns, rising });
        };
        for k in 0..periods {
            #[allow(clippy::cast_precision_loss)]
            let t0 = 1.0 + k as f64 * period_s;
            push(t0, true, noise);
            push(t0 + high_fraction * period_s, false, noise);
        }
        #[allow(clippy::cast_precision_loss)]
        push(1.0 + periods as f64 * period_s, true, noise);
        // A delayed edge can overtake the next one; the kernel delivers
        // them in order of their timestamps.
        out.sort_by_key(|e| e.t_ns);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Noise, edges};
    use super::*;

    #[test]
    fn exact_without_jitter() {
        let e = edges(0.3, 0.0138, 36, 0.0, 0.0, &mut Noise::new(1));
        let d = decode(&e, &EdgeConfig::REV_D).unwrap();
        assert!((d.high_fraction - 0.3).abs() < 1e-6);
        assert!((d.period_s - 0.0138).abs() < 1e-7);
        assert_eq!((d.used, d.rejected), (36, 0));
    }

    /// Late interrupts are rejected instead of averaged in.
    #[test]
    fn rejects_late_interrupts() {
        let mut n = Noise::new(7);
        let e = edges(0.3, 0.0138, 72, 20e-6, 0.05, &mut n);
        let d = decode(&e, &EdgeConfig::REV_D).unwrap();
        assert!(d.rejected > 0);
        // 1 K ≈ 29 µs / 13.8 ms ≈ 0.0021 of duty.
        assert!((d.high_fraction - 0.3).abs() < 0.0021 * 0.5, "{d:?}");
    }

    #[test]
    fn errors() {
        assert_eq!(decode(&[], &EdgeConfig::REV_D), Err(EdgeError::Stuck));
        let e = edges(0.3, 0.0138, 5, 0.0, 0.0, &mut Noise::new(1));
        assert_eq!(decode(&e, &EdgeConfig::REV_D), Err(EdgeError::TooFew));
        // 10 kHz interference.
        let e = edges(0.5, 0.0001, 200, 0.0, 0.0, &mut Noise::new(1));
        assert_eq!(decode(&e, &EdgeConfig::REV_D), Err(EdgeError::Noise));
    }

    /// Ideal edges (no jitter) for a list of `(period s, high fraction)`,
    /// back to back from t = 1 s, ending with a rising edge.
    fn ideal(periods: &[(f64, f64)]) -> Vec<Edge> {
        let mut out = Vec::new();
        let mut t = 1.0_f64;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ns = |t: f64| (t * 1e9).round() as u64;
        for &(p, h) in periods {
            out.push(Edge {
                t_ns: ns(t),
                rising: true,
            });
            out.push(Edge {
                t_ns: ns(t + h * p),
                rising: false,
            });
            t += p;
        }
        out.push(Edge {
            t_ns: ns(t),
            rising: true,
        });
        out
    }

    /// The median of an odd count is the middle value, of an even count
    /// the mean of the two middle ones (step 2 and 3 of the module docs).
    #[test]
    fn median_odd_and_even() {
        assert!((median(&mut [3.0, 1.0, 2.0]) - 2.0).abs() < 1e-12);
        assert!((median(&mut [4.0, 1.0, 3.0, 2.0]) - 2.5).abs() < 1e-12);
        assert!((median(&mut [7.0]) - 7.0).abs() < 1e-12);
        assert!((median(&mut [2.0, 1.0]) - 1.5).abs() < 1e-12);
        assert!(median(&mut []).is_nan());
    }

    /// Exactly `min_periods` usable periods are enough; one fewer is not.
    #[test]
    fn min_periods_is_inclusive() {
        let cfg = EdgeConfig::REV_D;
        let e = ideal(&vec![(0.0138, 0.3); cfg.min_periods]);
        assert_eq!(decode(&e, &cfg).unwrap().used, cfg.min_periods);
        let e = ideal(&vec![(0.0138, 0.3); cfg.min_periods - 1]);
        assert_eq!(decode(&e, &cfg), Err(EdgeError::TooFew));
    }

    /// The noise limit is "more than `max_rate` edges per second": a
    /// window exactly at the limit is still decoded, and a single edge
    /// (no span to divide by) is too few periods, not noise.
    #[test]
    fn noise_limit_is_exclusive_and_needs_a_span() {
        // 41 edges (20 periods) spanning 0.1 s: 410 edges/s.
        let cfg = EdgeConfig {
            max_rate: 410.0,
            ..EdgeConfig::REV_D
        };
        let e = ideal(&vec![(0.005, 0.3); 20]);
        assert!(decode(&e, &cfg).is_ok());
        let tighter = EdgeConfig {
            max_rate: 409.0,
            ..cfg
        };
        assert_eq!(decode(&e, &tighter), Err(EdgeError::Noise));
        let one = [Edge {
            t_ns: 1,
            rising: true,
        }];
        assert_eq!(decode(&one, &EdgeConfig::REV_D), Err(EdgeError::TooFew));
    }

    /// A period whose edges carry the same timestamp (rise and fall
    /// together, or fall and the next rise) is no measurement: it is
    /// skipped, not counted and then rejected.
    #[test]
    fn coincident_edges_are_not_a_period() {
        // A zero high time in the middle, then a full one (fall = rise).
        let mut p = vec![(0.0138, 0.3); 30];
        p[10] = (0.0138, 0.0);
        p[20] = (0.0138, 1.0);
        let d = decode(&ideal(&p), &EdgeConfig::REV_D).unwrap();
        // Periods 10 and 20 are skipped: 28 used, none rejected.
        assert_eq!((d.used, d.rejected), (28, 0), "{d:?}");
        assert!((d.high_fraction - 0.3).abs() < 1e-9);
    }

    /// A period 5 % longer than the rest (a late interrupt) is dropped by
    /// the ±2 % rule even when its duty looks normal; one 1 % longer is
    /// kept.
    #[test]
    fn period_tolerance_rejects_stretched_periods() {
        let mut p = vec![(0.0138, 0.3); 30];
        p[15] = (0.0138 * 1.05, 0.3);
        let d = decode(&ideal(&p), &EdgeConfig::REV_D).unwrap();
        assert_eq!((d.used, d.rejected), (29, 1), "{d:?}");
        p[15] = (0.0138 * 1.01, 0.3);
        let d = decode(&ideal(&p), &EdgeConfig::REV_D).unwrap();
        assert_eq!((d.used, d.rejected), (30, 0), "{d:?}");
    }

    /// The generator is xorshift64* (Vigna): the first values for seed 1
    /// as computed independently (Python, 64-bit wrapping arithmetic), so
    /// the simulations stay repeatable across changes.
    #[test]
    fn noise_is_xorshift64_star() {
        let mut n = Noise::new(1);
        for want in [
            0.280_835_050_050_359_47,
            0.671_137_253_026_676_4,
            0.725_846_145_283_366_8,
        ] {
            assert!((n.uniform() - want).abs() < 1e-15);
        }
    }

    /// Uniform in [0, 1) with mean ½ and variance 1/12; the Gaussian has
    /// mean 0 and standard deviation 1 (100 000 draws).
    #[test]
    fn noise_distributions() {
        let mut n = Noise::new(3);
        let k = 100_000;
        let (mut s, mut s2) = (0.0, 0.0);
        for _ in 0..k {
            let u = n.uniform();
            assert!((0.0..1.0).contains(&u));
            s += u;
            s2 += u * u;
        }
        let kf = f64::from(k);
        assert!((s / kf - 0.5).abs() < 0.005);
        assert!((s2 / kf - (s / kf).powi(2) - 1.0 / 12.0).abs() < 0.002);
        let (mut g, mut g2) = (0.0, 0.0);
        for _ in 0..k {
            let x = n.gauss();
            g += x;
            g2 += x * x;
        }
        assert!((g / kf).abs() < 0.02);
        assert!((g2 / kf - 1.0).abs() < 0.02);
    }

    /// The jitter only ever delays (interrupt latency), by |N(0, σ)| with
    /// mean σ·√(2/π); late interrupts add 0.2–2 ms on top.
    #[test]
    fn synthetic_delays() {
        let period = 0.0138;
        let delays = |jitter: f64, late: f64| -> Vec<f64> {
            let e = edges(0.3, period, 2000, jitter, late, &mut Noise::new(5));
            // Without delays, rising edges sit at 1 s + k·period; with
            // these delays (< period) each stays in its own slot.
            e.iter()
                .filter(|x| x.rising)
                .enumerate()
                .map(|(k, x)| {
                    #[allow(clippy::cast_precision_loss)]
                    let ideal = 1.0 + k as f64 * period;
                    #[allow(clippy::cast_precision_loss)]
                    let t = x.t_ns as f64 * 1e-9;
                    t - ideal
                })
                .collect()
        };
        let d = delays(20e-6, 0.0);
        assert!(d.iter().all(|&x| x > -1e-9 && x < 120e-6), "only delays");
        #[allow(clippy::cast_precision_loss)]
        let mean = d.iter().sum::<f64>() / d.len() as f64;
        let want = 20e-6 * (2.0 / std::f64::consts::PI).sqrt();
        assert!((mean - want).abs() < 1.5e-6, "{mean} vs {want}");
        let d = delays(0.0, 1.0);
        assert!(
            d.iter()
                .all(|&x| (0.2e-3 - 1e-9..2.0e-3 + 1e-9).contains(&x))
        );
        #[allow(clippy::cast_precision_loss)]
        let mean = d.iter().sum::<f64>() / d.len() as f64;
        assert!((mean - 1.1e-3).abs() < 0.05e-3, "{mean}");
    }
}
