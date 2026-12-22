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
//! **[`Recheck`]**, the same test once a night while the daemon runs
//! (`costosd` decides when: pump off for a while, 00:00–03:00 UTC): stepped
//! once per control second instead of blocking, so the control loop keeps
//! running, and given up at once when the pump is needed.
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
    /// (rev B: 4.4 s, its real-time simulation; the heartbeat charges
    /// C18 through a diode pump until the Schmitt trigger U4B flips).
    pub on_within: Duration,
    /// Shortest acceptable timeout (shorter: Linux stalls could trip it).
    pub min_timeout: Duration,
    /// Longest acceptable timeout (longer: it protects too late).
    pub max_timeout: Duration,
    /// How often the readback is looked at.
    pub poll: Duration,
}

impl SelfTestConfig {
    /// The board's limits: on within 10 s (rev B: 4.4 s; 5 s, the limit
    /// until 11 Dec 2026, left too little room for C18's tolerance),
    /// timeout 3–20 s (rev B: 7.3 s since D33's R49/R50 470 kΩ).
    pub const HAT: Self = Self {
        on_within: Duration::from_secs(10),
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

/// The self-test while the daemon runs, one step per control second.
///
/// [`self_test`] blocks for 10–20 s, which is fine at the start but not
/// in the running control loop (`/healthz` would say "stalled", the
/// sensors would go unread). `Recheck` does the same three phases, driven
/// by [`Recheck::step`] once a second with the readback the cycle already
/// read:
///
/// | Phase | Heartbeat | Ends when | Then |
/// |---|---|---|---|
/// | idle | as the cycles say | [`Recheck::begin`] (watchdog on) | off |
/// | off | paused | the readback says "off" → timeout measured | back on |
/// | | | still on after 2 × `max_timeout` | [`SelfTestError::NeverOff`] |
/// | back on | resumed | the readback says "on" | report |
/// | | | not on within `on_within` | [`SelfTestError::NotBackOn`] |
///
/// The timeout is measured to the control second (±1 s), against 3–20 s
/// limits: precise enough to see a drain resistor or a capacitor drift;
/// the start's test measures to 50 ms. [`Recheck::abort`] resumes the
/// heartbeat at once (the pump is needed): the outputs are back about
/// 4–5 s later (rev B's on time).
#[derive(Debug)]
pub struct Recheck {
    cfg: SelfTestConfig,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Off {
        paused_at: Instant,
    },
    BackOn {
        resumed_at: Instant,
        timeout: Duration,
    },
}

/// What one [`Recheck::step`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecheckStep {
    /// No test running.
    Idle,
    /// Still running.
    Running,
    /// Finished: the same result as [`self_test`]'s.
    Done(Result<SelfTestReport, SelfTestError>),
}

impl Recheck {
    /// An idle re-test with these limits.
    #[must_use]
    pub const fn new(cfg: SelfTestConfig) -> Self {
        Self {
            cfg,
            phase: Phase::Idle,
        }
    }

    /// Whether a test is running (the outputs are or will be off).
    #[must_use]
    pub fn running(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// Starts a test: pauses the heartbeat. The caller makes sure the
    /// pump is at 0 % and the watchdog is on now.
    pub fn begin(&mut self, hb: &Heartbeat, now: Instant) {
        hb.pause(true);
        self.phase = Phase::Off { paused_at: now };
    }

    /// Gives the test up and resumes the heartbeat.
    pub fn abort(&mut self, hb: &Heartbeat) {
        if self.running() {
            hb.pause(false);
        }
        self.phase = Phase::Idle;
    }

    /// One control second: `wd_on` is the readback this second (`None`:
    /// it couldn't be read).
    pub fn step(&mut self, hb: &Heartbeat, now: Instant, wd_on: Option<bool>) -> RecheckStep {
        let done = |phase: &mut Phase, r| {
            hb.pause(false);
            *phase = Phase::Idle;
            RecheckStep::Done(r)
        };
        match self.phase {
            Phase::Idle => RecheckStep::Idle,
            Phase::Off { paused_at } => {
                let elapsed = now.saturating_duration_since(paused_at);
                match wd_on {
                    None => done(&mut self.phase, Err(SelfTestError::Readback)),
                    Some(false) => {
                        hb.pause(false);
                        self.phase = Phase::BackOn {
                            resumed_at: now,
                            timeout: elapsed,
                        };
                        RecheckStep::Running
                    }
                    Some(true) if elapsed > self.cfg.max_timeout.saturating_mul(2) => {
                        done(&mut self.phase, Err(SelfTestError::NeverOff))
                    }
                    Some(true) => RecheckStep::Running,
                }
            }
            Phase::BackOn {
                resumed_at,
                timeout,
            } => {
                let elapsed = now.saturating_duration_since(resumed_at);
                match wd_on {
                    None => done(&mut self.phase, Err(SelfTestError::Readback)),
                    Some(true) => done(
                        &mut self.phase,
                        Ok(SelfTestReport {
                            came_on_after: elapsed,
                            timeout,
                            in_range: (self.cfg.min_timeout..=self.cfg.max_timeout)
                                .contains(&timeout),
                        }),
                    ),
                    Some(false) if elapsed > self.cfg.on_within => {
                        done(&mut self.phase, Err(SelfTestError::NotBackOn))
                    }
                    Some(false) => RecheckStep::Running,
                }
            }
        }
    }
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

    /// The heartbeat line as the test sees it: every level written.
    struct Recorder(Arc<std::sync::Mutex<Vec<bool>>>);
    impl crate::io::Output for Recorder {
        fn set(&mut self, high: bool) -> std::io::Result<()> {
            self.0.lock().unwrap().push(high);
            Ok(())
        }
    }

    /// Dropping the heartbeat stops its thread and leaves the line low:
    /// nothing is written afterwards (the watchdog then drops the
    /// outputs, as after a crash).
    #[test]
    fn drop_stops_the_heartbeat_low() {
        let levels = Arc::new(std::sync::Mutex::new(Vec::new()));
        let hb = Heartbeat::start(Box::new(Recorder(Arc::clone(&levels))), FAST).unwrap();
        for _ in 0..10 {
            hb.cycle_ok();
            thread::sleep(Duration::from_millis(5));
        }
        drop(hb);
        let n = levels.lock().unwrap().len();
        assert_eq!(levels.lock().unwrap().last(), Some(&false));
        thread::sleep(Duration::from_millis(30));
        assert_eq!(levels.lock().unwrap().len(), n, "nothing after the drop");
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

    /// The stepped re-test: the readback as a control loop sees it, one
    /// value per "second"; the heartbeat paused and resumed as it goes.
    #[test]
    fn recheck_steps_through_the_phases() {
        let (_hat, lines) = sim(30, 60);
        let hb = Heartbeat::start(lines.heartbeat, FAST).unwrap();
        let mut r = Recheck::new(SelfTestConfig::HAT);
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(r.step(&hb, at(0), Some(true)), RecheckStep::Idle);
        r.begin(&hb, at(0));
        assert!(r.running());
        // Paused: nothing beats even though cycles keep coming.
        hb.cycle_ok();
        thread::sleep(Duration::from_millis(30));
        assert!(!hb.beating());
        for s in 1..=8 {
            assert_eq!(r.step(&hb, at(s), Some(true)), RecheckStep::Running);
        }
        // Off after 9 s: back on.
        assert_eq!(r.step(&hb, at(9), Some(false)), RecheckStep::Running);
        hb.cycle_ok();
        thread::sleep(Duration::from_millis(30));
        assert!(hb.beating(), "resumed for the back-on phase");
        assert_eq!(r.step(&hb, at(10), Some(false)), RecheckStep::Running);
        let RecheckStep::Done(Ok(rep)) = r.step(&hb, at(11), Some(true)) else {
            panic!("not done");
        };
        assert_eq!(rep.timeout, Duration::from_secs(9));
        assert_eq!(rep.came_on_after, Duration::from_secs(2));
        assert!(rep.in_range && !r.running());
    }

    /// The re-test's failures, and an abort resumes at once.
    #[test]
    fn recheck_failures_and_abort() {
        let (_hat, lines) = sim(30, 60);
        let hb = Heartbeat::start(lines.heartbeat, FAST).unwrap();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut r = Recheck::new(SelfTestConfig::HAT);
        // Never off within 2 × 20 s.
        r.begin(&hb, at(0));
        assert_eq!(r.step(&hb, at(40), Some(true)), RecheckStep::Running);
        assert_eq!(
            r.step(&hb, at(41), Some(true)),
            RecheckStep::Done(Err(SelfTestError::NeverOff))
        );
        // Off too soon (2 s): measured, out of range.
        r.begin(&hb, at(50));
        r.step(&hb, at(52), Some(false));
        let RecheckStep::Done(Ok(rep)) = r.step(&hb, at(53), Some(true)) else {
            panic!()
        };
        assert!(!rep.in_range);
        // Not back on within 10 s (`on_within`).
        r.begin(&hb, at(60));
        r.step(&hb, at(70), Some(false));
        assert_eq!(r.step(&hb, at(80), Some(false)), RecheckStep::Running);
        assert_eq!(
            r.step(&hb, at(81), Some(false)),
            RecheckStep::Done(Err(SelfTestError::NotBackOn))
        );
        // The readback fails.
        r.begin(&hb, at(90));
        assert_eq!(
            r.step(&hb, at(91), None),
            RecheckStep::Done(Err(SelfTestError::Readback))
        );
        // Abort: idle, heartbeat resumed.
        r.begin(&hb, at(100));
        r.abort(&hb);
        assert!(!r.running());
        hb.cycle_ok();
        thread::sleep(Duration::from_millis(30));
        assert!(hb.beating());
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
