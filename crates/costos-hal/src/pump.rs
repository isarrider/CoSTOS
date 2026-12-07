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
//! Each check captures 30 ms (15 periods at 500 Hz). A mismatch can mean
//! a broken transistor in the chain, a dead voltage doubler (the readback
//! then never reads high), or the watchdog having switched off; the
//! caller decides what to raise after a few in a row.

use std::time::Duration;

use costos_core::Duty;
use costos_pt1000::edges::{self, EdgeConfig, EdgeError};

use crate::io::{EdgeInput, PwmOut};

/// PWM frequency, Hz (the board works from 100 to 1000 Hz).
pub const DEFAULT_FREQ_HZ: u32 = 500;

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

    /// Compares the terminal with the command (30 ms).
    pub fn check(&mut self) -> std::io::Result<PwmCheck> {
        let cap = self.readback.capture(Duration::from_millis(30))?;
        let pct = self.duty.percent();
        let cfg = EdgeConfig {
            min_periods: 5,
            max_rate: 4.0 * f64::from(self.freq_hz.max(1)),
            period_tolerance: 0.05,
        };
        let measured = match edges::decode(&cap.edges, &cfg) {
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
}
