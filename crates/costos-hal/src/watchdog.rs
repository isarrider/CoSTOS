//! The heartbeat for the HAT's capacitor watchdog, and its self-test
//! (HAT-1wire 4.6, HAT-development D24, ARCHITECTURE 4.2).
//!
//! **The watchdog on the board** keeps the pump signal and the relay
//! supply enabled only while a heartbeat between about 0.5 Hz and 1 kHz
//! charges its capacitor; without one the outputs go off within about
//! 5–14 s. It only ever switches *off*.
//!
//! **[`Heartbeat`]** toggles GPIO 24 every 25 ms (20 Hz), from its own
//! thread, but only while the control loop has reported a successful
//! cycle ([`Heartbeat::cycle_ok`]) less than 1 s ago. So:
//!
//! | What fails | Heartbeat | Outputs |
//! |---|---|---|
//! | the whole process (crash, `panic = "abort"`) | stops | off within 5–14 s |
//! | the control loop hangs, the rest runs | stops after 1 s | off within 6–15 s |
//! | the heartbeat thread itself | stops | off |
//! | a program stuck in a fast loop toggling the pin | — | the board's filter ignores > 1 kHz |
//!
//! Hardware PWM must never drive the heartbeat: it keeps running when the
//! software hangs.
//!
//! **[`self_test`]**, at every start, before the pump is ever driven:
//! heartbeat on until the readback (GPIO 20) says "on"; heartbeat off,
//! measure how long the outputs take to switch off; heartbeat on again.
//! A timeout outside about 3–20 s raises an alarm (a drain resistor
//! changed, the capacitor dried out). The PWM stays at 0 % during the
//! test; the full test with the PWM high and the terminal watched is the
//! bring-up tool's (`costos-bringup watchdog`), on the bench.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::io::{Input, Output};

/// Settings of the heartbeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeartbeatConfig {
    /// Time between two toggles (25 ms = 20 Hz).
    pub toggle_every: Duration,
    /// The heartbeat stops when the last good cycle is older than this.
    pub max_age: Duration,
}

impl HeartbeatConfig {
    /// 20 Hz, stops 1 s after the last good cycle.
    pub const HAT: Self = Self {
        toggle_every: Duration::from_millis(25),
        max_age: Duration::from_secs(1),
    };
}

/// The running heartbeat. Dropping it stops the thread, leaving the line
/// low: the watchdog then switches the outputs off.
pub struct Heartbeat {
    last_ok: Arc<Mutex<Option<Instant>>>,
    paused: Arc<AtomicBool>,
    beating: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Heartbeat {
    /// Starts the heartbeat thread. It stays quiet until the first
    /// [`Self::cycle_ok`].
    pub fn start(mut line: Box<dyn Output>, cfg: HeartbeatConfig) -> std::io::Result<Self> {
        let last_ok = Arc::new(Mutex::new(None::<Instant>));
        let paused = Arc::new(AtomicBool::new(false));
        let beating = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (last_ok, paused, beating, stop) = (
                Arc::clone(&last_ok),
                Arc::clone(&paused),
                Arc::clone(&beating),
                Arc::clone(&stop),
            );
            thread::Builder::new()
                .name("costos-heartbeat".into())
                .spawn(move || {
                    let mut level = false;
                    while !stop.load(Ordering::Relaxed) {
                        let fresh = last_ok
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .is_some_and(|t| t.elapsed() <= cfg.max_age);
                        let beat = fresh && !paused.load(Ordering::Relaxed);
                        beating.store(beat, Ordering::Relaxed);
                        // Toggle while healthy; otherwise hold the line low.
                        level = beat && !level;
                        // A failed write is like a missed beat: the
                        // watchdog will notice if it lasts.
                        let _ = line.set(level);
                        thread::sleep(cfg.toggle_every);
                    }
                    let _ = line.set(false);
                })?
        };
        Ok(Self {
            last_ok,
            paused,
            beating,
            stop,
            thread: Some(thread),
        })
    }

    /// The control loop finished a cycle: sensors read, decision made,
    /// outputs written. Keeps the heartbeat going for `max_age`.
    pub fn cycle_ok(&self) {
        *self.last_ok.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }

    /// Stops (`true`) or resumes the heartbeat regardless of the cycles
    /// (self-test).
    pub fn pause(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// Whether the line is being toggled now.
    #[must_use]
    pub fn beating(&self) -> bool {
        self.beating.load(Ordering::Relaxed)
    }
}

impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Limits of the self-test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelfTestConfig {
    /// The watchdog must switch on within this after the heartbeat starts
    /// (the board: about 2 s).
    pub on_within: Duration,
    /// Shortest acceptable timeout (shorter: Linux stalls could trip it).
    pub min_timeout: Duration,
    /// Longest acceptable timeout (longer: it protects too late).
    pub max_timeout: Duration,
    /// How often the readback is looked at.
    pub poll: Duration,
}

impl SelfTestConfig {
    /// The board's limits: on within 5 s, timeout 3–20 s.
    pub const HAT: Self = Self {
        on_within: Duration::from_secs(5),
        min_timeout: Duration::from_secs(3),
        max_timeout: Duration::from_secs(20),
        poll: Duration::from_millis(50),
    };
}

/// What the self-test measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelfTestReport {
    /// From the first heartbeat to "on".
    pub came_on_after: Duration,
    /// From the last heartbeat to "off": the real timeout.
    pub timeout: Duration,
    /// Whether the timeout is within the limits.
    pub in_range: bool,
}

/// Why the self-test failed outright.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfTestError {
    /// The readback never said "on": no heartbeat reaches the board, the
    /// watchdog part is broken, or the readback is.
    NeverOn,
    /// It never switched off within twice the maximum: a part keeps it on
    /// (JP1 closed?). The outputs are not protected.
    NeverOff,
    /// It switched off but not on again.
    NotBackOn,
    /// The readback line can't be read.
    Readback,
}

/// The self-test. The caller holds the PWM at 0 % meanwhile. Takes about
/// 2 s + the timeout + 2 s on the board.
pub fn self_test(
    hb: &Heartbeat,
    readback: &mut dyn Input,
    cfg: SelfTestConfig,
) -> Result<SelfTestReport, SelfTestError> {
    // Readback low = on.
    let mut on = |rb: &mut dyn Input| {
        rb.get()
            .map(|high| !high)
            .map_err(|_| SelfTestError::Readback)
    };
    let wait = |rb: &mut dyn Input,
                want_on: bool,
                limit: Duration,
                feed: bool,
                on: &mut dyn FnMut(&mut dyn Input) -> Result<bool, SelfTestError>|
     -> Result<Option<Duration>, SelfTestError> {
        let t0 = Instant::now();
        while t0.elapsed() <= limit {
            if feed {
                hb.cycle_ok();
            }
            if on(rb)? == want_on {
                return Ok(Some(t0.elapsed()));
            }
            thread::sleep(cfg.poll);
        }
        Ok(None)
    };
    hb.pause(false);
    let came_on_after =
        wait(readback, true, cfg.on_within, true, &mut on)?.ok_or(SelfTestError::NeverOn)?;
    hb.pause(true);
    let timeout = wait(
        readback,
        false,
        cfg.max_timeout.saturating_mul(2),
        false,
        &mut on,
    )?
    .ok_or(SelfTestError::NeverOff);
    hb.pause(false);
    let timeout = timeout?;
    wait(readback, true, cfg.on_within, true, &mut on)?.ok_or(SelfTestError::NotBackOn)?;
    Ok(SelfTestReport {
        came_on_after,
        timeout,
        in_range: (cfg.min_timeout..=cfg.max_timeout).contains(&timeout),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::sim::{SimHat, SimParams};

    fn sim(on: u64, off: u64) -> (SimHat, crate::io::HatLines) {
        SimHat::new(SimParams {
            realtime: false,
            wd_on_after: Duration::from_millis(on),
            wd_off_after: Duration::from_millis(off),
            ..SimParams::default()
        })
    }

    const FAST: HeartbeatConfig = HeartbeatConfig {
        toggle_every: Duration::from_millis(5),
        max_age: Duration::from_millis(100),
    };

    /// Beats only while cycles keep coming; then the watchdog drops.
    #[test]
    fn beats_only_while_cycles_succeed() {
        let (hat, lines) = sim(30, 60);
        let hb = Heartbeat::start(lines.heartbeat, FAST).unwrap();
        thread::sleep(Duration::from_millis(50));
        assert!(
            !hb.beating() && !hat.watchdog_on(),
            "quiet before the first cycle"
        );
        for _ in 0..20 {
            hb.cycle_ok();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(hb.beating() && hat.watchdog_on());
        // The loop hangs: after max_age the heartbeat stops, after the
        // off time the outputs.
        thread::sleep(Duration::from_millis(250));
        assert!(!hb.beating() && !hat.watchdog_on());
    }

    /// The self-test measures the timeout and restores the heartbeat.
    #[test]
    fn self_test_measures_the_timeout() {
        let (hat, mut lines) = sim(30, 200);
        let hb = Heartbeat::start(lines.heartbeat, FAST).unwrap();
        let cfg = SelfTestConfig {
            on_within: Duration::from_millis(500),
            min_timeout: Duration::from_millis(100),
            max_timeout: Duration::from_millis(400),
            poll: Duration::from_millis(5),
        };
        let r = self_test(&hb, lines.wd_readback.as_mut(), cfg).unwrap();
        assert!(r.in_range, "{r:?}");
        assert!(
            r.timeout >= Duration::from_millis(190) && r.timeout <= Duration::from_millis(300),
            "{r:?}"
        );
        assert!(hat.watchdog_on(), "back on after the test");
    }

    /// A watchdog that never switches on is reported, not ignored.
    #[test]
    fn never_on() {
        // Needs 10 s of heartbeat: never within the 100 ms allowed.
        let (_hat, mut lines) = sim(10_000, 200);
        let hb = Heartbeat::start(lines.heartbeat, FAST).unwrap();
        let cfg = SelfTestConfig {
            on_within: Duration::from_millis(100),
            ..SelfTestConfig::HAT
        };
        assert_eq!(
            self_test(&hb, lines.wd_readback.as_mut(), cfg),
            Err(SelfTestError::NeverOn)
        );
    }

    /// A timeout outside the limits is measured and flagged.
    #[test]
    fn out_of_range() {
        let (_hat, mut lines) = sim(20, 50);
        let hb = Heartbeat::start(lines.heartbeat, FAST).unwrap();
        let cfg = SelfTestConfig {
            on_within: Duration::from_millis(500),
            min_timeout: Duration::from_millis(150),
            max_timeout: Duration::from_millis(400),
            poll: Duration::from_millis(5),
        };
        let r = self_test(&hb, lines.wd_readback.as_mut(), cfg).unwrap();
        assert!(!r.in_range, "{r:?}");
    }
}
