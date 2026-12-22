//! The comparator-ramp front end (Gemini's Rev D, HAT-development 4.2):
//! from the duty cycle on the GPIO to a resistance.
//!
//! **The circuit.** All voltages are fractions of the analog rail
//! (+3V3_ANA = 1 here); every resistor ratio is ratiometric, so the rail
//! itself drops out.
//!
//! ```text
//!  Divider:  rail ── R_top (4.00 kΩ) ──┬── sense ── sensor path ── GND
//!                                      │            (Pt1000 + 50 Ω, or a
//!                                      │             reference resistor)
//!  Ramp:     U1B (LM393) relaxation oscillator: open-collector output
//!            `osc` pulled up by R111 to the rail, R106 charges C, the
//!            threshold node `th` (R107 to the rail, R108 to GND, R109
//!            from `osc`) gives the switching levels VL and VH.
//!  Slicer:   U1A compares sense with the ramp; its output (the GPIO) is
//!            high while the ramp is below sense.
//! ```
//!
//! **The ramp, exactly.** The network is linear apart from the comparator
//! output, so each half period is one exponential:
//!
//! - rising (output off): towards `v_hi` with `τ1` (the Thévenin
//!   equivalent seen by C), from VL to VH;
//! - falling (output on, at its saturation voltage `v_sat`): towards
//!   `v_sat` with `τ2 = R106·C`, from VH back to VL.
//!
//! The GPIO is high while the ramp is below the sense voltage `s`:
//!
//! ```text
//! high = τ1·ln((v_hi − VL)/(v_hi − s)) + τ2·ln((s − v_sat)/(VL − v_sat))
//! period = τ1·ln((v_hi − VL)/(v_hi − VH)) + τ2·ln((VH − v_sat)/(VL − v_sat))
//! ```
//!
//! The duty cycle `high/period` depends only on ratios (C cancels), and it
//! is **strongly non-linear** in the resistance: a straight line between
//! two references would be up to 22 K off. So the conversion inverts this
//! model by bisection instead.
//!
//! **What the self-test calibrates** ([`Calibration`]). Two things are not
//! known well enough from the parts list: `v_sat` (the LM393's output low
//! voltage, an absolute voltage that depends on the sink current and
//! temperature, and to which the result is very sensitive: 30 mV of `v_sat`
//! moves the reading by several K), and the 1 % tolerances of the ramp
//! network plus the comparators' input effects. Each measurement round
//! also measures known references in place of the sensor:
//!
//! | References | What is fitted | Residual (checked in the tests) |
//! |---|---|---|
//! | 2 (1 kΩ, 2 kΩ: Rev D as built) | a straight-line correction of the duty, `v_sat` stays nominal | ≤ 0.2 K on the ngspice circuit, but up to about 2.6 K over 1 % ramp-network tolerances and `v_sat` 0.03–0.2 V |
//! | 3 (1 kΩ, 1.5 kΩ, 2 kΩ) | `v_sat` and the straight-line correction | ≤ 0.02 K on the ngspice circuit; with exact references 0.00 K over the same tolerances, so only the references' own 0.1 % remain |
//!
//! Hence the recommendation of a third reference (HAT-development 4.2).

/// The ramp network's parts (Ω), as in the schematic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampNetwork {
    /// Threshold node to the rail.
    pub r107: f64,
    /// Threshold node to GND.
    pub r108: f64,
    /// Comparator output to the threshold node (hysteresis).
    pub r109: f64,
    /// Output pull-up to the rail.
    pub r111: f64,
    /// Output to the ramp capacitor.
    pub r106: f64,
}

impl RampNetwork {
    /// Gemini's Rev D values.
    pub const REV_D: Self = Self {
        r107: 390e3,
        r108: 100e3,
        r109: 150e3,
        r111: 4.7e3,
        r106: 390e3,
    };
}

/// The divider in front of the slicer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    /// Rail to the sense node (Rev D: 4 × 1.00 kΩ, 0.1 %).
    pub r_top: f64,
    /// In series with each sensor but **not** with the references (Rev D:
    /// 2 × 100 Ω parallel = 50 Ω, the current limiters). Subtracted from
    /// every sensor reading; forgetting it reads 13 K high.
    pub r_series: f64,
}

impl Divider {
    /// Gemini's Rev D values.
    pub const REV_D: Self = Self {
        r_top: 4000.0,
        r_series: 50.0,
    };

    /// Sense voltage (fraction of the rail) for a total path resistance.
    #[must_use]
    pub fn sense(&self, r_path: f64) -> f64 {
        r_path / (self.r_top + r_path)
    }
}

/// The ramp, as derived from the network for one `v_sat`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp {
    /// Lower switching level.
    pub vl: f64,
    /// Upper switching level.
    pub vh: f64,
    /// Rising target and time constant (relative: only ratios matter).
    pub v_hi: f64,
    /// See [`Self::v_hi`].
    pub tau1: f64,
    /// Falling target (the comparator's saturation voltage) and τ.
    pub v_sat: f64,
    /// See [`Self::v_sat`].
    pub tau2: f64,
}

impl Ramp {
    /// Solves the network for the levels and time constants. `v_sat` is a
    /// fraction of the rail (nominal 0.03 ≈ 0.1 V at 3.3 V).
    #[must_use]
    pub fn new(n: &RampNetwork, v_sat: f64) -> Self {
        // Output off: nodes `osc` and `th` with the ramp as a source `vr`.
        //   osc: (1−osc)/R111 + (th−osc)/R109 + (vr−osc)/R106 = 0
        //   th:  (1−th)/R107 − th/R108 + (osc−th)/R109 = 0
        let high = |vr: f64| {
            let a11 = 1.0 / n.r111 + 1.0 / n.r109 + 1.0 / n.r106;
            let a12 = -1.0 / n.r109;
            let b1 = 1.0 / n.r111 + vr / n.r106;
            let a21 = a12;
            let a22 = 1.0 / n.r107 + 1.0 / n.r108 + 1.0 / n.r109;
            let b2 = 1.0 / n.r107;
            let det = a11 * a22 - a12 * a21;
            let osc = (b1 * a22 - a12 * b2) / det;
            let th = (a11 * b2 - a21 * b1) / det;
            (osc, th)
        };
        // Thévenin seen by the capacitor while rising: the charging
        // current is linear in vr.
        let i_at = |vr: f64| (high(vr).0 - vr) / n.r106;
        let (i0, i1) = (i_at(0.0), i_at(1.0));
        let g = i0 - i1;
        let v_hi = i0 / g;
        // VH: where the ramp meets the (ramp-dependent) threshold.
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            let m = 0.5 * (lo + hi);
            if m < high(m).1 {
                lo = m;
            } else {
                hi = m;
            }
        }
        let vh = 0.5 * (lo + hi);
        // Output on: `osc` held at v_sat; the threshold is fixed.
        let vl = (1.0 / n.r107 + v_sat / n.r109) / (1.0 / n.r107 + 1.0 / n.r108 + 1.0 / n.r109);
        Self {
            vl,
            vh,
            v_hi,
            tau1: 1.0 / g,
            v_sat,
            tau2: n.r106,
        }
    }

    /// Fraction of the period the GPIO is high for sense voltage `s`
    /// (clamped to the ramp's range: 0 below VL, 1 above VH).
    #[must_use]
    pub fn high_fraction(&self, s: f64) -> f64 {
        let s = s.clamp(self.vl, self.vh);
        let rise = self.tau1 * ((self.v_hi - self.vl) / (self.v_hi - s)).ln();
        let fall = self.tau2 * ((s - self.v_sat) / (self.vl - self.v_sat)).ln();
        let period = self.tau1 * ((self.v_hi - self.vl) / (self.v_hi - self.vh)).ln()
            + self.tau2 * ((self.vh - self.v_sat) / (self.vl - self.v_sat)).ln();
        (rise + fall) / period
    }
}

/// Why a duty cycle gives no resistance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertError {
    /// The references don't make a usable calibration (equal duties,
    /// reversed order, no fit): the self-test failed.
    SelfTest,
    /// Duty above what 3 kΩ would give: open sensor (or far too hot).
    AboveRange,
    /// Duty below the bottom of the ramp (about 670 Ω on Rev D): shorted
    /// sensor.
    BelowRange,
}

/// A calibration from one round of reference measurements.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    ramp: Ramp,
    divider: Divider,
    /// `model = a · measured + b` (duty fractions).
    a: f64,
    b: f64,
}

/// Bisection for an increasing or decreasing `f` with a sign change.
fn bisect(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> f64) -> Option<f64> {
    let mut f_lo = f(lo);
    if !(f_lo.is_finite() && f(hi).is_finite()) || (f_lo > 0.0) == (f(hi) > 0.0) {
        return None;
    }
    for _ in 0..80 {
        let m = 0.5 * (lo + hi);
        let fm = f(m);
        if (fm > 0.0) == (f_lo > 0.0) {
            lo = m;
            f_lo = fm;
        } else {
            hi = m;
        }
    }
    Some(0.5 * (lo + hi))
}

/// Nominal `v_sat` (fraction of the rail), used with two references.
pub const V_SAT_NOMINAL: f64 = 0.03;

impl Calibration {
    /// From the measured high fractions of the references: `refs` are
    /// `(resistance Ω, measured high fraction)`, sorted by resistance.
    /// Two references: straight-line correction with nominal `v_sat`.
    /// Three: `v_sat` fitted as well (the middle one decides it).
    pub fn fit(
        network: &RampNetwork,
        divider: Divider,
        refs: &[(f64, f64)],
    ) -> Result<Self, ConvertError> {
        let line = |ramp: &Ramp, lo: (f64, f64), hi: (f64, f64)| {
            let m_lo = ramp.high_fraction(divider.sense(lo.0));
            let m_hi = ramp.high_fraction(divider.sense(hi.0));
            let d = hi.1 - lo.1;
            if d.abs() < 1e-6 {
                return None;
            }
            let a = (m_hi - m_lo) / d;
            Some((a, m_lo - a * lo.1))
        };
        let make = |v_sat: f64, lo, hi| {
            let ramp = Ramp::new(network, v_sat);
            line(&ramp, lo, hi).map(|(a, b)| Self {
                ramp,
                divider,
                a,
                b,
            })
        };
        let cal = match *refs {
            [lo, hi] => make(V_SAT_NOMINAL, lo, hi),
            [lo, mid, hi] => {
                // v_sat such that the middle reference also comes out right.
                let miss = |v: f64| {
                    make(v, lo, hi).map_or(f64::NAN, |c| {
                        c.a * mid.1 + c.b - c.ramp.high_fraction(divider.sense(mid.0))
                    })
                };
                bisect(0.0, 0.12, miss).and_then(|v| make(v, lo, hi))
            }
            _ => None,
        };
        // A gain far from 1 means the references don't fit this circuit.
        cal.filter(|c| c.a > 0.8 && c.a < 1.25 && c.b.abs() < 0.2)
            .ok_or(ConvertError::SelfTest)
    }

    /// The fitted saturation voltage (fraction of the rail); a slow drift
    /// is normal (temperature), a jump points at a fault.
    #[must_use]
    pub const fn v_sat(&self) -> f64 {
        self.ramp.v_sat
    }

    /// Total path resistance for a measured high fraction (references are
    /// measured this way; for a sensor use [`Self::sensor_ohms`]).
    pub fn path_ohms(&self, measured: f64) -> Result<f64, ConvertError> {
        // A line that (almost) never or always goes high is no reading,
        // whatever the correction would make of it.
        if measured.is_nan() || measured < 0.005 {
            return Err(ConvertError::BelowRange);
        }
        if measured > 0.995 {
            return Err(ConvertError::AboveRange);
        }
        let target = self.a * measured + self.b;
        let model = |r: f64| self.ramp.high_fraction(self.divider.sense(r)) - target;
        // The search range: from just above the resistance whose sense
        // voltage meets the bottom of the ramp (Rev D: about 670 Ω,
        // −85 °C) up to 3 kΩ (about 550 °C), or the top of the ramp if
        // lower. Outside it the duty saturates and says nothing.
        let r_at = |v: f64| self.divider.r_top * v / (1.0 - v);
        let lo = r_at(self.ramp.vl) * 1.001;
        let hi = (r_at(self.ramp.vh) * 0.999).min(3000.0);
        // The high fraction rises with resistance.
        if model(lo) > 0.0 {
            return Err(ConvertError::BelowRange);
        }
        if model(hi) < 0.0 {
            return Err(ConvertError::AboveRange);
        }
        bisect(lo, hi, model).ok_or(ConvertError::SelfTest)
    }

    /// The Pt1000's own resistance: path minus the series resistance.
    pub fn sensor_ohms(&self, measured: f64) -> Result<f64, ConvertError> {
        self.path_ohms(measured).map(|r| r - self.divider.r_series)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cvd;

    /// ngspice with Gemini's netlist (TI LM393 model, 1 µs step): total
    /// sensor-path resistance → fraction of the period the GPIO is high.
    /// The sensor path includes the 50 Ω; 1000/1500/2000 play the
    /// references.
    const SPICE: [(f64, f64); 14] = [
        (972.0, 1.0 - 0.775_079_8),
        (1000.0, 1.0 - 0.757_376_3),
        (1050.0, 1.0 - 0.727_109_3),
        (1150.0, 1.0 - 0.671_148_0),
        (1250.0, 1.0 - 0.620_332_5),
        (1350.0, 1.0 - 0.573_782_7),
        (1435.1, 1.0 - 0.537_024_8),
        (1500.0, 1.0 - 0.510_534_3),
        (1550.0, 1.0 - 0.490_954_1),
        (1650.0, 1.0 - 0.453_745_7),
        (1750.0, 1.0 - 0.418_853_7),
        (1850.0, 1.0 - 0.386_019_7),
        (1950.0, 1.0 - 0.354_996_9),
        (2000.0, 1.0 - 0.340_100_9),
    ];

    fn spice(r: f64) -> f64 {
        SPICE.iter().find(|(x, _)| (*x - r).abs() < 1e-6).unwrap().1
    }

    /// Worst error in K over the ngspice points (sensor = path − 50 Ω).
    fn worst_k(cal: &Calibration) -> f64 {
        SPICE
            .iter()
            .filter(|(r, _)| ![1000.0, 1500.0, 2000.0].contains(r))
            .map(|&(r, d)| {
                let got = cal.sensor_ohms(d).unwrap();
                let want = r - 50.0;
                (got - want).abs() / cvd::sensitivity(cvd::temperature(want))
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn three_references_match_the_real_circuit() {
        let refs = [
            (1000.0, spice(1000.0)),
            (1500.0, spice(1500.0)),
            (2000.0, spice(2000.0)),
        ];
        let cal = Calibration::fit(&RampNetwork::REV_D, Divider::REV_D, &refs).unwrap();
        let w = worst_k(&cal);
        assert!(w < 0.03, "worst {w} K");
        // The fitted saturation voltage is plausible (about 90 mV).
        assert!((0.02..0.04).contains(&cal.v_sat()), "{}", cal.v_sat());
    }

    #[test]
    fn two_references_are_close_on_the_nominal_circuit() {
        let refs = [(1000.0, spice(1000.0)), (2000.0, spice(2000.0))];
        let cal = Calibration::fit(&RampNetwork::REV_D, Divider::REV_D, &refs).unwrap();
        let w = worst_k(&cal);
        assert!(w < 0.25, "worst {w} K");
    }

    /// Ramp network at its 1 % corners and v_sat 0.01–0.06 of the rail
    /// (0.03–0.2 V): with three exact references the model fits every
    /// corner; with two it does not.
    #[test]
    fn tolerance_corners() {
        let nominal = RampNetwork::REV_D;
        let mut worst2: f64 = 0.0;
        let mut worst3: f64 = 0.0;
        for k in 0..32_u32 {
            let s = |bit: u32| if k & (1 << bit) == 0 { 0.99 } else { 1.01 };
            let n = RampNetwork {
                r107: nominal.r107 * s(0),
                r108: nominal.r108 * s(1),
                r109: nominal.r109 * s(2),
                r111: nominal.r111 * s(3),
                r106: nominal.r106 * s(4),
            };
            for v_sat in [0.01, 0.03, 0.06] {
                let truth = Ramp::new(&n, v_sat);
                let d = Divider::REV_D;
                let meas = |r: f64| truth.high_fraction(d.sense(r));
                let c2 = Calibration::fit(
                    &nominal,
                    d,
                    &[(1000.0, meas(1000.0)), (2000.0, meas(2000.0))],
                )
                .unwrap();
                let c3 = Calibration::fit(
                    &nominal,
                    d,
                    &[
                        (1000.0, meas(1000.0)),
                        (1500.0, meas(1500.0)),
                        (2000.0, meas(2000.0)),
                    ],
                )
                .unwrap();
                for t in [-20.0, 0.0, 40.0, 80.0, 120.0, 200.0] {
                    let r = cvd::resistance(t);
                    let k_of = |c: &Calibration| {
                        cvd::temperature(c.sensor_ohms(meas(r + 50.0)).unwrap()) - t
                    };
                    worst2 = worst2.max(k_of(&c2).abs());
                    worst3 = worst3.max(k_of(&c3).abs());
                }
            }
        }
        assert!(worst3 < 0.01, "three references: {worst3} K");
        assert!(worst2 > 1.0, "two references should not cope: {worst2} K");
    }

    #[test]
    fn faults() {
        let refs = [(1000.0, spice(1000.0)), (2000.0, spice(2000.0))];
        let cal = Calibration::fit(&RampNetwork::REV_D, Divider::REV_D, &refs).unwrap();
        // Open sensor: sense at the top of the ramp, GPIO high all the time.
        assert_eq!(cal.sensor_ohms(1.0), Err(ConvertError::AboveRange));
        assert_eq!(cal.sensor_ohms(0.0), Err(ConvertError::BelowRange));
        // References that make no sense: the self-test fails.
        assert_eq!(
            Calibration::fit(
                &RampNetwork::REV_D,
                Divider::REV_D,
                &[(1000.0, 0.3), (2000.0, 0.3)]
            ),
            Err(ConvertError::SelfTest)
        );
        assert_eq!(
            Calibration::fit(
                &RampNetwork::REV_D,
                Divider::REV_D,
                &[(1000.0, 0.66), (2000.0, 0.24)]
            ),
            Err(ConvertError::SelfTest)
        );
    }

    /// The ramp model on its own, without a calibration: the duty is 0 at
    /// the bottom of the ramp and 1 at the top, and between them it
    /// follows the ngspice circuit to within 0.02 of duty at the nominal
    /// `v_sat`. (The calibrated tests can't show an error that only
    /// shifts or scales the duty: the straight-line correction absorbs
    /// it. Over the range it still matters, as the 22 K curvature does.)
    #[test]
    fn the_ramp_model_alone_follows_the_circuit() {
        let ramp = Ramp::new(&RampNetwork::REV_D, V_SAT_NOMINAL);
        assert!(ramp.high_fraction(ramp.vl).abs() < 1e-12);
        assert!((ramp.high_fraction(ramp.vh) - 1.0).abs() < 1e-12);
        let d = Divider::REV_D;
        for &(r, duty) in &SPICE {
            let model = ramp.high_fraction(d.sense(r));
            assert!((model - duty).abs() < 0.02, "{r} Ω: {model} vs {duty}");
        }
        // Half of the period is rising, half falling, in the proportion
        // of the two exponentials: the duty at mid-ramp is neither end.
        let mid = ramp.high_fraction(0.5 * (ramp.vl + ramp.vh));
        assert!((0.3..0.7).contains(&mid), "{mid}");
    }

    /// Bisection needs a sign change; a function that is zero at the
    /// lower end counts as rising from there (the root is found), one
    /// that is zero only at the upper end does not, and a non-finite end
    /// gives up.
    #[test]
    fn bisect_edges() {
        let r = bisect(0.0, 1.0, |x| x - 0.25).unwrap();
        assert!((r - 0.25).abs() < 1e-12);
        assert!(bisect(0.0, 1.0, |x| x + 1.0).is_none());
        assert!(bisect(0.0, 1.0, |x| 0.25 - x).is_some());
        let at_lo = bisect(0.0, 1.0, |x| x).unwrap();
        assert!(at_lo.abs() < 1e-12);
        assert!(bisect(-1.0, 0.0, |x| x).is_none());
        assert!(bisect(0.0, 1.0, |x| if x > 0.5 { f64::NAN } else { x - 0.25 }).is_none());
        // A sign change to +∞ at the upper end is still no bracket.
        assert!(
            bisect(0.0, 1.0, |x| if x > 0.99 {
                f64::INFINITY
            } else {
                x - 0.25
            })
            .is_none()
        );
    }

    /// The self-test accepts a gain of 0.8…1.25 and an offset under 0.2:
    /// references measured with a gain or an offset outside that are
    /// refused, inside it accepted.
    #[test]
    fn self_test_limits_gain_and_offset() {
        let ramp = Ramp::new(&RampNetwork::REV_D, V_SAT_NOMINAL);
        let d = Divider::REV_D;
        let fit = |gain: f64, offset: f64| {
            // measured = (model − offset) / gain, so the fit finds a =
            // gain and b = offset.
            let m = |r: f64| (ramp.high_fraction(d.sense(r)) - offset) / gain;
            Calibration::fit(
                &RampNetwork::REV_D,
                d,
                &[(1000.0, m(1000.0)), (2000.0, m(2000.0))],
            )
        };
        assert!(fit(1.0, 0.0).is_ok());
        assert!(fit(0.85, 0.0).is_ok());
        assert!(fit(1.2, 0.0).is_ok());
        assert!(fit(1.0, 0.15).is_ok());
        assert!(fit(1.0, -0.15).is_ok());
        assert_eq!(fit(0.75, 0.0), Err(ConvertError::SelfTest));
        assert_eq!(fit(1.3, 0.0), Err(ConvertError::SelfTest));
        assert_eq!(fit(1.0, 0.25), Err(ConvertError::SelfTest));
        assert_eq!(fit(1.0, -0.25), Err(ConvertError::SelfTest));
        // Gain fine, offset too big, and the reverse: each alone refuses.
        assert_eq!(fit(0.7, 0.1), Err(ConvertError::SelfTest));
        assert_eq!(fit(1.1, 0.3), Err(ConvertError::SelfTest));
    }

    /// Past the ends of the ramp after the correction: a duty that maps
    /// below the bottom is a short, above 3 kΩ an open sensor, even when
    /// the raw duty is inside 0.005…0.995 (and a raw duty past those
    /// limits is refused whatever the correction).
    #[test]
    fn range_ends_after_the_correction() {
        let ramp = Ramp::new(&RampNetwork::REV_D, V_SAT_NOMINAL);
        let d = Divider::REV_D;
        // An offset of 0.05: measured = model + 0.05.
        let m = |r: f64| ramp.high_fraction(d.sense(r)) + 0.05;
        let cal = Calibration::fit(
            &RampNetwork::REV_D,
            d,
            &[(1000.0, m(1000.0)), (2000.0, m(2000.0))],
        )
        .unwrap();
        assert_eq!(cal.path_ohms(0.02), Err(ConvertError::BelowRange));
        assert_eq!(cal.path_ohms(0.99), Err(ConvertError::AboveRange));
        assert_eq!(cal.path_ohms(0.999), Err(ConvertError::AboveRange));
        assert_eq!(cal.path_ohms(0.001), Err(ConvertError::BelowRange));
        assert_eq!(cal.path_ohms(f64::NAN), Err(ConvertError::BelowRange));
        let r = cal.path_ohms(m(1500.0)).unwrap();
        assert!((r - 1500.0).abs() < 0.01, "{r}");
    }

    /// The raw limits hold on their own: with a gain of 0.85 a raw duty of
    /// 0.99 still maps inside the ramp (to about 0.84, below the 0.90 that
    /// 3 kΩ gives) and converts, but 0.996 is refused as an open sensor
    /// although the corrected value would convert too: a line high for
    /// 99.6 % of the period is no reading.
    #[test]
    fn raw_duty_limits_hold_whatever_the_correction() {
        let ramp = Ramp::new(&RampNetwork::REV_D, V_SAT_NOMINAL);
        let d = Divider::REV_D;
        let m = |r: f64| ramp.high_fraction(d.sense(r)) / 0.85;
        let cal = Calibration::fit(
            &RampNetwork::REV_D,
            d,
            &[(1000.0, m(1000.0)), (2000.0, m(2000.0))],
        )
        .unwrap();
        assert!(cal.path_ohms(0.99).is_ok());
        assert_eq!(cal.path_ohms(0.996), Err(ConvertError::AboveRange));
    }

    /// Forgetting the 50 Ω would read about 13 K high.
    #[test]
    fn series_resistance_matters() {
        let refs = [(1000.0, spice(1000.0)), (2000.0, spice(2000.0))];
        let cal = Calibration::fit(&RampNetwork::REV_D, Divider::REV_D, &refs).unwrap();
        let d = spice(1050.0); // a 1000 Ω sensor, 0 °C
        let right = cvd::temperature(cal.sensor_ohms(d).unwrap());
        let wrong = cvd::temperature(cal.path_ohms(d).unwrap());
        assert!(right.abs() < 0.25, "{right}");
        assert!((wrong - right - 12.8).abs() < 0.5, "{wrong}");
    }
}
