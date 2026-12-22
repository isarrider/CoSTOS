//! Pt1000 resistance ↔ temperature (IEC 60751, Callendar–Van Dusen).
//!
//! ```text
//! R(t) = R0 · (1 + A·t + B·t²)                      for t ≥ 0 °C
//! R(t) = R0 · (1 + A·t + B·t² + C·(t − 100)·t³)     for t < 0 °C
//! A = 3.9083e−3, B = −5.775e−7, C = −4.183e−12, R0 = 1000 Ω
//! ```
//!
//! Above 0 °C the inverse is the closed-form root of the quadratic; below
//! 0 °C a few Newton steps from that start are exact to well under
//! 0.001 K over −50…0 °C.

/// Resistance at 0 °C.
pub const R0: f64 = 1000.0;
const A: f64 = 3.9083e-3;
const B: f64 = -5.775e-7;
const C: f64 = -4.183e-12;

/// Resistance of an ideal Pt1000 at `t` °C.
#[must_use]
pub fn resistance(t: f64) -> f64 {
    let base = 1.0 + A * t + B * t * t;
    if t >= 0.0 {
        R0 * base
    } else {
        R0 * (base + C * (t - 100.0) * t * t * t)
    }
}

/// Temperature of an ideal Pt1000 at `r` Ω (NaN for nonsense input).
#[must_use]
pub fn temperature(r: f64) -> f64 {
    // Root of R0·(1 + A·t + B·t²) = r.
    let disc = A * A - 4.0 * B * (1.0 - r / R0);
    let mut t = (-A + disc.sqrt()) / (2.0 * B);
    if r >= R0 {
        return t;
    }
    // Below 0 °C: Newton on the full equation, from the quadratic's root.
    for _ in 0..4 {
        let f = resistance(t) - r;
        t -= f / slope_below_zero(t);
    }
    t
}

/// dR/dt of the full equation below 0 °C, Ω/K: the derivative of
/// `R0·(1 + A·t + B·t² + C·(t − 100)·t³)` is
/// `R0·(A + 2B·t + C·(4t³ − 300t²))`. Newton converges even with a
/// rough slope (the C term is tiny), so the inverse alone can't show an
/// error here; the test checks it against a finite difference instead.
fn slope_below_zero(t: f64) -> f64 {
    R0 * (A + 2.0 * B * t + C * (4.0 * t * t * t - 300.0 * t * t))
}

/// Ω per K around `t` (3.85 at 0 °C): turns a resistance error into K.
#[must_use]
pub fn sensitivity(t: f64) -> f64 {
    (resistance(t + 0.5) - resistance(t - 0.5)).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_values() {
        // IEC 60751 table: 0 °C 1000.00, 100 °C 1385.06, −40 °C 842.71,
        // 200 °C 1758.56.
        for (t, r) in [
            (0.0, 1000.0),
            (100.0, 1385.06),
            (-40.0, 842.71),
            (200.0, 1758.56),
        ] {
            assert!(
                (resistance(t) - r).abs() < 0.01,
                "{t} °C: {}",
                resistance(t)
            );
        }
    }

    #[test]
    fn round_trip() {
        let mut t = -50.0;
        while t <= 250.0 {
            assert!((temperature(resistance(t)) - t).abs() < 1e-6, "{t}");
            t += 0.5;
        }
        assert!((sensitivity(0.0) - 3.908).abs() < 0.001);
    }

    /// The Newton slope is the true derivative of the below-zero equation
    /// (central difference, 1 mK step) over −50…−1 °C, to 1 ppm; a slope
    /// that is only roughly right would still converge, so `round_trip`
    /// can't catch it.
    #[test]
    fn newton_slope_is_the_derivative() {
        let mut t = -50.0;
        while t <= -1.0 {
            let h = 1e-3;
            let numeric = (resistance(t + h) - resistance(t - h)) / (2.0 * h);
            let exact = slope_below_zero(t);
            assert!(
                ((exact - numeric) / numeric).abs() < 1e-6,
                "{t} °C: {exact} vs {numeric}"
            );
            t += 0.5;
        }
        // The tolerance is tight enough to see the C term: at −50 °C it is
        // about 0.13 % of the slope, 1 300 times the 1 ppm allowed.
        let c_share = R0 * C * (4.0 * (-50.0_f64).powi(3) - 300.0 * 2500.0);
        assert!(
            (c_share / slope_below_zero(-50.0)).abs() > 1e-3,
            "{c_share}"
        );
    }
}
