//! Pump 1: duty → PWM on GPIO 18, and the readback check on GPIO 6
//! (HAT-1wire 4.1, ARCHITECTURE 6.2 "PWM output check").
//!
//! The board's driver chain is non-inverting: PWM high → terminal high.
//! It is gated by the watchdog: without a heartbeat the terminal is pulled
//! to 0 V (= stop for a PWM2 pump) whatever the PWM does. The readback
//! sees what really leaves the terminal, so [`Pump::check`] compares it
//! with what was commanded:
//!
//! | Commanded | Expected at the terminal |
//! |---|---|
//! | 0 % | low, no edges |
//! | 100 % | high, no edges |
//! | between | pulses, duty within ±3 % of the command |
//!
//! Each check captures 30 ms, or 10 periods if that is longer (100 ms
//! at 100 Hz; 15 periods at the default 500 Hz). A mismatch can mean
//! a broken transistor in the chain, a dead voltage doubler (the readback
//! then never reads high), or the watchdog having switched off; the
//! caller decides what to raise after a few in a row.

use std::time::Duration;

use costos_core::Duty;
use costos_pt1000::edges::{self, EdgeConfig, EdgeError};

use crate::io::{Capture, EdgeInput, PwmOut};

/// PWM frequency by default, Hz: the RESOL uses 512 Hz, and every listed
/// pump accepts it (ARCHITECTURE "PWM frequency: settable per output").
pub const DEFAULT_FREQ_HZ: u32 = 500;

/// The frequencies CoSTOS accepts, Hz.
///
/// The top is the pumps' own limit (Grundfos UPM3: 4000 Hz). The HAT's
/// edges allow about 6.9 kHz since D25 (R9 100 Ω into the SMBJ13A, edge
/// rule rise/fall ≤ T/500), so the board is not what limits it; bring-up
/// measures the real edges. Higher is **not** better: the pump only reads
/// the duty, more edges per second radiate more from the cable, the
/// readback gets less exact (below), and some Wilo variants only accept
/// up to 1000 Hz.
pub const FREQ_RANGE_HZ: std::ops::RangeInclusive<u32> = 100..=4000;

/// The readback window and decoding for a frequency.
///
/// - **Window:** 30 ms, or 10 periods if longer. A fixed 30 ms held only
///   3 periods at 100 Hz, fewer than the 5 the decoder needs, so every
///   check at the bottom of the range failed.
/// - **Period tolerance:** ±5 %, or ±150 µs if that is wider. The edge
///   timestamps carry Linux interrupt jitter (σ about 20 µs assumed, to be
///   measured at bring-up). A period has two such edges, so its own error
///   is about 28 µs; ±5 % of a 250 µs period (4 kHz) is only ±12.5 µs,
///   which threw most periods away. Simulated with 20 / 40 µs jitter and
///   2000 checks each (`readback_holds_across_the_range` below and a
///   one-off sweep): 100–1000 Hz 0 % failed checks either way; 4000 Hz
///   0 % / 3 % (with ±5 % only: 0.35 % / 39 %).
fn readback_config(freq_hz: u32) -> (Duration, EdgeConfig) {
    let f = f64::from(freq_hz.max(1));
    let window = Duration::from_secs_f64((10.0 / f).max(0.030));
    let cfg = EdgeConfig {
        min_periods: 5,
        max_rate: 4.0 * f,
        period_tolerance: (150e-6 * f).max(0.05),
    };
    (window, cfg)
}

/// Judges one capture against the commanded percentage.
fn judge(cap: &Capture, pct: u8, cfg: &EdgeConfig) -> (Option<f64>, bool) {
    let measured = match edges::decode(&cap.edges, cfg) {
        Ok(d) => Some(d.high_fraction),
        Err(EdgeError::Stuck) => Some(if cap.level_high { 1.0 } else { 0.0 }),
        Err(_) => None,
    };
    let ok = match (pct, measured) {
        (0, Some(m)) => m < 0.01,
        (100, Some(m)) => m > 0.99,
        (_, Some(m)) => (m - f64::from(pct) / 100.0).abs() <= 0.03,
        (_, None) => false,
    };
    (measured, ok)
}

/// The result of one readback check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PwmCheck {
    /// What was commanded.
    pub commanded: Duty,
    /// The duty measured at the terminal (0 or 1 for a steady level).
    pub measured: Option<f64>,
    /// Whether it matches.
    pub ok: bool,
}

/// Pump 1.
pub struct Pump {
    pwm: Box<dyn PwmOut>,
    readback: Box<dyn EdgeInput>,
    freq_hz: u32,
    duty: Duty,
}

impl Pump {
    /// The pump output; starts at 0 %.
    pub fn new(
        mut pwm: Box<dyn PwmOut>,
        readback: Box<dyn EdgeInput>,
        freq_hz: u32,
    ) -> std::io::Result<Self> {
        pwm.set(freq_hz, Duty::OFF)?;
        Ok(Self {
            pwm,
            readback,
            freq_hz,
            duty: Duty::OFF,
        })
    }

    /// Writes a duty.
    pub fn apply(&mut self, duty: Duty) -> std::io::Result<()> {
        self.pwm.set(self.freq_hz, duty)?;
        self.duty = duty;
        Ok(())
    }

    /// The duty last written.
    #[must_use]
    pub const fn duty(&self) -> Duty {
        self.duty
    }

    /// Compares the terminal with the command (30 ms, or 10 periods).
    pub fn check(&mut self) -> std::io::Result<PwmCheck> {
        let (window, cfg) = readback_config(self.freq_hz);
        let cap = self.readback.capture(window)?;
        let (measured, ok) = judge(&cap, self.duty.percent(), &cfg);
        Ok(PwmCheck {
            commanded: self.duty,
            measured,
            ok,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::sim::{SimHat, SimParams};
    use crate::watchdog::{Heartbeat, HeartbeatConfig};
    use std::thread;

    #[test]
    fn readback_follows_the_command_while_the_watchdog_is_on() {
        let (hat, lines) = SimHat::new(SimParams {
            realtime: false,
            wd_on_after: Duration::from_millis(20),
            wd_off_after: Duration::from_millis(60),
            ..SimParams::default()
        });
        let mut pump = Pump::new(lines.pwm, lines.pwm_readback, DEFAULT_FREQ_HZ).unwrap();
        // Watchdog off: 0 % checks out, 40 % does not (the chain holds 0 V).
        assert!(pump.check().unwrap().ok);
        pump.apply(Duty::new(40).unwrap()).unwrap();
        assert!(!pump.check().unwrap().ok);
        // Watchdog on: 40 %, 100 %, 0 % all check out.
        let hb = Heartbeat::start(
            lines.heartbeat,
            HeartbeatConfig {
                toggle_every: Duration::from_millis(5),
                max_age: Duration::from_secs(5),
            },
        )
        .unwrap();
        for _ in 0..10 {
            hb.cycle_ok();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(hat.watchdog_on());
        let c = pump.check().unwrap();
        assert!(c.ok, "{c:?}");
        assert!(c.measured.is_some_and(|m| (m - 0.4).abs() < 0.01));
        pump.apply(Duty::FULL).unwrap();
        assert!(pump.check().unwrap().ok);
        pump.apply(Duty::OFF).unwrap();
        assert!(pump.check().unwrap().ok);
        assert_eq!(hat.pwm(), (DEFAULT_FREQ_HZ, Duty::OFF));
    }

    /// The readback window and tolerances as documented on
    /// `readback_config`: 30 ms or 10 periods, ±5 % or ±150 µs, 5 periods
    /// at least, four edges per period at most.
    #[test]
    fn readback_config_values() {
        let (w, c) = readback_config(100);
        assert_eq!(w, Duration::from_millis(100));
        assert!((c.period_tolerance - 0.05).abs() < 1e-12);
        assert!((c.max_rate - 400.0).abs() < 1e-9);
        assert_eq!(c.min_periods, 5);
        let (w, c) = readback_config(1000);
        assert_eq!(w, Duration::from_millis(30));
        assert!((c.period_tolerance - 0.15).abs() < 1e-12);
        let (_, c) = readback_config(4000);
        // ±150 µs of a 250 µs period.
        assert!((c.period_tolerance - 0.6).abs() < 1e-12);
    }

    /// The readback at the bottom, the default and the top of the range,
    /// with 20 µs interrupt jitter and an occasional late interrupt:
    /// every check passes (see `readback_config`).
    #[test]
    fn readback_holds_across_the_range() {
        use costos_pt1000::edges::synth;
        let mut noise = synth::Noise::new(7);
        for f in [
            *FREQ_RANGE_HZ.start(),
            DEFAULT_FREQ_HZ,
            1000,
            *FREQ_RANGE_HZ.end(),
        ] {
            let (window, cfg) = readback_config(f);
            let period = 1.0 / f64::from(f);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let periods = (window.as_secs_f64() / period).floor() as usize;
            assert!(periods >= 10, "{f} Hz: {periods} periods");
            for _ in 0..300 {
                let cap = Capture {
                    edges: synth::edges(0.4, period, periods, 20e-6, 0.001, &mut noise),
                    level_high: false,
                };
                let (m, ok) = judge(&cap, 40, &cfg);
                assert!(ok, "{f} Hz: measured {m:?}");
            }
        }
    }
}
