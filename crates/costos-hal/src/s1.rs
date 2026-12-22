//! S1, the collector's Pt1000, through the HAT's discrete front end.
//!
//! **How the board measures** (HAT-development 4.2, `costos-pt1000`): a
//! comparator slices a 72 Hz RC ramp at the divider voltage; the Pi times
//! the pulses on GPIO 22. Four MOSFETs decide what sits in the divider:
//! the sensor or one of three references (1.0, 1.5, 2.0 kΩ, 0.1 %).
//! Measuring the references the same way as the sensor calibrates out
//! everything the circuit adds (tolerances, temperature drift, the
//! comparator's saturation voltage).
//!
//! **What this thread does**, forever, one window after another:
//!
//! ```text
//!   start:  1.0 kΩ → 1.5 kΩ → 2.0 kΩ                (first calibration)
//!   loop:   S1 → 1.0 kΩ → S1 → 1.5 kΩ → S1 → 2.0 kΩ → …
//!   each window: all selects off → the one on → settle 30 ms →
//!                edges for 0.35 s (≈ 25 periods) → decode
//! ```
//!
//! So S1 gets a fresh reading about every 0.8 s, and each reference is
//! re-measured every 2.4 s. Switching is break-before-make: never two
//! resistors in the divider at once.
//!
//! **Averaging** (ARCHITECTURE 5.1, measured with `costos-pt1000`'s
//! `s1_noise_split` example): the noise of a reading comes about half from
//! the sensor window and half from the calibration, since the references
//! are timed with the same interrupt jitter. So both are averaged:
//!
//! | What | Averaged over | Extra delay | Why that's harmless |
//! |---|---|---|---|
//! | the sensor's resistance (A) | the last 2 good sensor windows | ≈ 0.4 s | the collector moves a few K per minute at most |
//! | each reference's duty (D) | its last 4 measurements, none older than 10 s | ≈ 3.5 s on average | it only follows the board's temperature drift (minutes) |
//!
//! At 20 µs jitter that takes σ from 0.17 / 0.24 / 0.27 K to 0.10 / 0.14 /
//! 0.17 K at 25 / 100 / 200 °C; more references or windows gain little.
//! A failed window empties its average: the first reading after a fault
//! is a single window again, and a fault itself is never averaged away
//! (it is reported from the window that saw it).
//!
//! **Faults**: stuck high or above the range: open; stuck low or below:
//! short; both reported from the window that sees them. A window that
//! gives no usable value (too few clean periods after late interrupts,
//! interference, no calibration, an I/O error) is a **glitch**, not a
//! sensor fault: the last good reading is kept for up to `hold` (2 s, two
//! or three windows), and only then is `ReadError` reported. Without
//! that, the safety supervisor's "sensor fault = pump off" plus its 60 s
//! minimum off time would stop the pump for a minute on every glitch; at
//! 1 % late interrupts about one window in 40 fails that way. A reading
//! older than `stale_after` (the thread hangs) is [`SensorFault::Stale`].
//!
//! The statistics ([`S1Stats`]) are what the bring-up tool and the
//! metrics show: periods used and rejected (a rising rejection rate is the
//! first sign of a loaded system), the fitted saturation voltage (a slow
//! drift is temperature, a jump is a fault), the sensor's resistance.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use costos_core::{Celsius, Reading, SensorFault};
use costos_pt1000::cvd;
use costos_pt1000::edges::{self, EdgeConfig, EdgeError};
use costos_pt1000::ramp::{Calibration, ConvertError, Divider, RampNetwork};

use crate::io::S1Lines;

/// Index of the sensor in the select lines (then 1.0, 1.5, 2.0 kΩ).
const SENSOR: usize = 0;

/// Settings of the S1 measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct S1Config {
    /// Edge window per measurement (72 Hz: 0.35 s ≈ 25 periods; the
    /// decoder needs 20).
    pub window: Duration,
    /// Wait after switching before the window (the board settles in well
    /// under 5 ms; Gemini planned 28 ms).
    pub settle: Duration,
    /// A reading older than this is stale.
    pub stale_after: Duration,
    /// A glitch (a window without a usable value) keeps the last good
    /// reading this long before `ReadError` is reported (shorter than
    /// `stale_after`).
    pub hold: Duration,
    /// A reference duty older than this isn't used for calibration.
    pub ref_max_age: Duration,
    /// The decoder's settings.
    pub edge: EdgeConfig,
    /// The ramp network (the board's values).
    pub network: RampNetwork,
    /// The divider (4 × 1.00 kΩ top, 50 Ω in series with the sensor).
    pub divider: Divider,
    /// The references, Ω, in select order 1..=3.
    pub refs: [f64; 3],
    /// Good sensor windows averaged per reading (1 = none).
    pub sensor_avg: usize,
    /// Measurements averaged per reference (1 = none).
    pub ref_avg: usize,
}

impl S1Config {
    /// The ordered board (`CoSTOS_HAT_RevB`, Rev D front end).
    pub const REV_B: Self = Self {
        window: Duration::from_millis(350),
        settle: Duration::from_millis(30),
        stale_after: Duration::from_secs(3),
        hold: Duration::from_secs(2),
        ref_max_age: Duration::from_secs(10),
        edge: EdgeConfig::REV_D,
        network: RampNetwork::REV_D,
        divider: Divider::REV_D,
        refs: [1000.0, 1500.0, 2000.0],
        sensor_avg: 2,
        ref_avg: 4,
    };
}

/// What the measurement has seen so far.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct S1Stats {
    /// Sensor windows measured.
    pub windows: u64,
    /// Windows that gave no reading (any fault).
    pub failed: u64,
    /// Periods used, all windows.
    pub periods_used: u64,
    /// Periods rejected as late interrupts, all windows.
    pub periods_rejected: u64,
    /// The newest calibration's saturation voltage (fraction of the rail).
    pub v_sat: Option<f64>,
    /// The newest sensor resistance (without the 50 Ω, averaged like the
    /// reading), Ω.
    pub ohms: Option<f64>,
    /// Calibrations that failed the self-test.
    pub selftest_failures: u64,
}

impl S1Stats {
    /// Rejected share of all periods (0 … 1).
    #[must_use]
    pub fn rejected_share(&self) -> f64 {
        let all = self.periods_used.saturating_add(self.periods_rejected);
        if all == 0 {
            0.0
        } else {
            #[allow(clippy::cast_precision_loss)]
            let r = self.periods_rejected as f64 / all as f64;
            r
        }
    }
}

#[derive(Default)]
struct State {
    reading: Option<(Reading, Instant)>,
    /// Per reference: its newest duties with their time, oldest first, at
    /// most `ref_avg`.
    refs: [VecDeque<(f64, Instant)>; 3],
    /// The newest good sensor resistances, oldest first, at most
    /// `sensor_avg`.
    sensor: VecDeque<f64>,
    stats: S1Stats,
}

/// Reports a sensor window's result. A glitch (`ReadError`) keeps a good
/// reading younger than `hold`; everything else replaces it at once.
fn report(s: &mut State, r: Reading, hold: Duration) {
    let keep = r == Err(SensorFault::ReadError)
        && matches!(s.reading, Some((Ok(_), at)) if at.elapsed() <= hold);
    if !keep {
        s.reading = Some((r, Instant::now()));
    }
}

/// Appends and keeps at most `n` (at least 1).
fn push_capped<T>(q: &mut VecDeque<T>, v: T, n: usize) {
    q.push_back(v);
    while q.len() > n.max(1) {
        q.pop_front();
    }
}

/// The mean of the values (`None` if there are none).
#[allow(clippy::cast_precision_loss)]
fn mean(v: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = v.fold((0.0, 0_usize), |(s, n), x| (s + x, n.saturating_add(1)));
    (n > 0).then(|| sum / n as f64)
}

fn lock(s: &Mutex<State>) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The running S1 measurement. Dropping it stops the thread and switches
/// every select off.
pub struct S1 {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<S1Lines>>,
    stale_after: Duration,
}

impl S1 {
    /// Starts the measurement thread on the S1 lines.
    pub fn start(lines: S1Lines, cfg: S1Config) -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (state, stop) = (Arc::clone(&state), Arc::clone(&stop));
            thread::Builder::new()
                .name("costos-s1".into())
                .spawn(move || run(lines, &cfg, &state, &stop))?
        };
        Ok(Self {
            state,
            stop,
            thread: Some(thread),
            stale_after: cfg.stale_after,
        })
    }

    /// The newest reading, or [`SensorFault::Stale`] if there is none
    /// younger than `stale_after` (also before the first one).
    pub fn reading(&self) -> Reading {
        match lock(&self.state).reading {
            Some((r, at)) if at.elapsed() <= self.stale_after => r,
            _ => Err(SensorFault::Stale),
        }
    }

    /// The statistics so far.
    #[must_use]
    pub fn stats(&self) -> S1Stats {
        lock(&self.state).stats
    }

    /// Stops the thread and hands the lines back (selects off).
    pub fn stop(mut self) -> Option<S1Lines> {
        self.stop_thread()
    }

    fn stop_thread(&mut self) -> Option<S1Lines> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().and_then(|t| t.join().ok())
    }
}

impl Drop for S1 {
    fn drop(&mut self) {
        let _ = self.stop_thread();
    }
}

/// Selects exactly one resistor: all off first (break before make).
fn select(lines: &mut S1Lines, which: usize) -> std::io::Result<()> {
    for line in &mut lines.select {
        line.set(false)?;
    }
    if let Some(line) = lines.select.get_mut(which) {
        line.set(true)?;
    }
    Ok(())
}

/// One window on `which`: the captured edges and level.
fn window(
    lines: &mut S1Lines,
    which: usize,
    cfg: &S1Config,
) -> std::io::Result<crate::io::Capture> {
    select(lines, which)?;
    thread::sleep(cfg.settle);
    lines.duty.capture(cfg.window)
}

fn run(mut lines: S1Lines, cfg: &S1Config, state: &Mutex<State>, stop: &AtomicBool) -> S1Lines {
    // First the three references, then sensor and one reference in turn.
    let mut steps: Vec<usize> = vec![1, 2, 3];
    let cycle = [SENSOR, 1, SENSOR, 2, SENSOR, 3];
    let mut k = 0_usize;
    while !stop.load(Ordering::Relaxed) {
        let which = if let Some(first) = steps.pop() {
            // `pop` takes them from the back: 3, 2, 1; order doesn't matter.
            first
        } else {
            let w = cycle
                .get(k.checked_rem(cycle.len()).unwrap_or(0))
                .copied()
                .unwrap_or(SENSOR);
            k = k.wrapping_add(1);
            w
        };
        let cap = window(&mut lines, which, cfg);
        let mut s = lock(state);
        match cap {
            Err(_) if which == SENSOR => {
                report(&mut s, Err(SensorFault::ReadError), cfg.hold);
                s.sensor.clear();
                s.stats.windows = s.stats.windows.saturating_add(1);
                s.stats.failed = s.stats.failed.saturating_add(1);
            }
            // A reference window without a usable duty is skipped: its
            // older measurements stay until `ref_max_age`. Emptying the
            // average here would leave the next sensor windows without a
            // calibration for 2.4 s, longer than the glitch hold. A
            // reference that stays unreadable ages out within 10 s and
            // the calibration fails then.
            Err(_) => {}
            Ok(cap) if which == SENSOR => sensor_window(&mut s, &cap, cfg),
            Ok(cap) => {
                let duty = edges::decode(&cap.edges, &cfg.edge).ok();
                if let Some(d) = duty {
                    s.stats.periods_used = s.stats.periods_used.saturating_add(d.used as u64);
                    s.stats.periods_rejected =
                        s.stats.periods_rejected.saturating_add(d.rejected as u64);
                }
                if let (Some(r), Some(d)) = (s.refs.get_mut(which.saturating_sub(1)), duty) {
                    push_capped(r, (d.high_fraction, Instant::now()), cfg.ref_avg);
                }
            }
        }
    }
    // Leave the divider open.
    for line in &mut lines.select {
        let _ = line.set(false);
    }
    lines
}

/// The calibration from each reference's averaged duty (only
/// measurements younger than `ref_max_age`; all three must have one).
fn calibration(s: &State, cfg: &S1Config) -> Result<Calibration, SensorFault> {
    let mut refs = Vec::with_capacity(3);
    for (q, ohms) in s.refs.iter().zip(cfg.refs) {
        let duty = mean(
            q.iter()
                .filter(|(_, at)| at.elapsed() <= cfg.ref_max_age)
                .map(|&(d, _)| d),
        )
        .ok_or(SensorFault::ReadError)?;
        refs.push((ohms, duty));
    }
    Calibration::fit(&cfg.network, cfg.divider, &refs).map_err(|_| SensorFault::ReadError)
}

fn sensor_window(s: &mut State, cap: &crate::io::Capture, cfg: &S1Config) {
    s.stats.windows = s.stats.windows.saturating_add(1);
    let result = (|| {
        let cal = calibration(s, cfg).inspect_err(|_| {
            s.stats.selftest_failures = s.stats.selftest_failures.saturating_add(1);
        })?;
        s.stats.v_sat = Some(cal.v_sat());
        let duty = match edges::decode(&cap.edges, &cfg.edge) {
            Ok(d) => d,
            Err(EdgeError::Stuck) => {
                return Err(if cap.level_high {
                    SensorFault::OpenCircuit
                } else {
                    SensorFault::ShortCircuit
                });
            }
            Err(EdgeError::TooFew | EdgeError::Noise) => return Err(SensorFault::ReadError),
        };
        s.stats.periods_used = s.stats.periods_used.saturating_add(duty.used as u64);
        s.stats.periods_rejected = s
            .stats
            .periods_rejected
            .saturating_add(duty.rejected as u64);
        let ohms = cal.sensor_ohms(duty.high_fraction).map_err(|e| match e {
            ConvertError::AboveRange => SensorFault::OpenCircuit,
            ConvertError::BelowRange => SensorFault::ShortCircuit,
            ConvertError::SelfTest => SensorFault::ReadError,
        })?;
        // Average with the previous good window(s) (A).
        push_capped(&mut s.sensor, ohms, cfg.sensor_avg);
        let ohms = mean(s.sensor.iter().copied()).unwrap_or(ohms);
        s.stats.ohms = Some(ohms);
        #[allow(clippy::cast_possible_truncation)]
        Celsius::new(cvd::temperature(ohms) as f32).ok_or(SensorFault::ReadError)
    })();
    if result.is_err() {
        s.stats.failed = s.stats.failed.saturating_add(1);
        // The next good window starts a new average.
        s.sensor.clear();
    }
    report(s, result, cfg.hold);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::sim::{SimHat, SimParams};

    fn wait_for(s1: &S1, pred: impl Fn(&Reading) -> bool) -> Reading {
        let t0 = Instant::now();
        loop {
            let r = s1.reading();
            if pred(&r) || t0.elapsed() > Duration::from_secs(10) {
                return r;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn fast_cfg() -> S1Config {
        S1Config {
            settle: Duration::ZERO,
            ..S1Config::REV_B
        }
    }

    /// 1100 Ω (25.68 °C), 20 µs jitter, 1 % late interrupts, and the
    /// comparator's saturation voltage off nominal: within 0.3 K.
    #[test]
    fn reads_the_resistor() {
        let (_hat, lines) = SimHat::new(SimParams {
            realtime: false,
            ..SimParams::default()
        });
        let s1 = S1::start(lines.s1, fast_cfg()).unwrap();
        let expect = cvd::temperature(1100.0);
        let r = wait_for(&s1, Result::is_ok);
        let c = f64::from(r.unwrap().get());
        assert!((c - expect).abs() < 0.3, "{c} vs {expect}");
        let st = s1.stats();
        assert!(st.v_sat.is_some_and(|v| (v - 0.035).abs() < 0.01), "{st:?}");
        assert!(st.ohms.is_some_and(|o| (o - 1100.0).abs() < 2.0), "{st:?}");
    }

    /// The whole range: 0 °C, 60 °C, 150 °C, 250 °C.
    #[test]
    fn range() {
        let (hat, lines) = SimHat::new(SimParams {
            realtime: false,
            jitter_s: 5e-6,
            late_p: 0.0,
            ..SimParams::default()
        });
        let s1 = S1::start(lines.s1, fast_cfg()).unwrap();
        for t in [0.0, 60.0, 150.0, 250.0] {
            hat.set_s1_ohms(cvd::resistance(t));
            // Wait for a reading taken after the change.
            thread::sleep(Duration::from_millis(30));
            let r = wait_for(&s1, |r| {
                r.as_ref()
                    .is_ok_and(|c| (f64::from(c.get()) - t).abs() < 0.3)
            });
            assert!(r.is_ok(), "{t}: {r:?}");
        }
    }

    /// A jitter-free window on a path of `ohms` (sensor: + 50 Ω).
    fn clean_window(cfg: &S1Config, path_ohms: f64) -> crate::io::Capture {
        use costos_pt1000::edges::synth;
        use costos_pt1000::ramp::Ramp;
        let hf = Ramp::new(&cfg.network, 0.035).high_fraction(cfg.divider.sense(path_ohms));
        let edges = synth::edges(hf, 0.0138, 25, 0.0, 0.0, &mut synth::Noise::new(1));
        let level_high = edges.last().is_some_and(|e| e.rising);
        crate::io::Capture { edges, level_high }
    }

    /// A state with exact, fresh reference duties.
    fn calibrated(cfg: &S1Config) -> State {
        let mut st = State::default();
        for (q, ohms) in st.refs.iter_mut().zip(cfg.refs) {
            let cap = clean_window(cfg, ohms);
            let d = edges::decode(&cap.edges, &cfg.edge).unwrap();
            q.push_back((d.high_fraction, Instant::now()));
        }
        st
    }

    fn celsius(st: &State) -> f32 {
        st.reading.unwrap().0.unwrap().get()
    }

    #[test]
    fn helpers() {
        let mut q = VecDeque::new();
        for v in 1..=5 {
            push_capped(&mut q, v, 2);
        }
        assert_eq!(q, [4, 5]);
        push_capped(&mut q, 6, 0);
        assert_eq!(q, [6], "at least one is kept");
        assert_eq!(mean([1.0, 2.0, 6.0].into_iter()), Some(3.0));
        assert_eq!(mean(std::iter::empty()), None);
    }

    /// A: two sensor windows are averaged; a fault empties the average, so
    /// the first reading after it is not mixed with the one before.
    #[test]
    fn sensor_average_and_reset_after_a_fault() {
        let cfg = S1Config::REV_B;
        let mut st = calibrated(&cfg);
        let t = |ohms: f64| cvd::temperature(ohms) as f32;
        sensor_window(&mut st, &clean_window(&cfg, 1100.0 + 50.0), &cfg);
        assert!((celsius(&st) - t(1100.0)).abs() < 0.05, "{}", celsius(&st));
        sensor_window(&mut st, &clean_window(&cfg, 1385.1 + 50.0), &cfg);
        let mixed = t((1100.0 + 1385.1) / 2.0);
        assert!(
            (celsius(&st) - mixed).abs() < 0.05,
            "{} vs {mixed}",
            celsius(&st)
        );
        // Open: a fault from that window, not an average.
        let open = crate::io::Capture {
            edges: Vec::new(),
            level_high: true,
        };
        sensor_window(&mut st, &open, &cfg);
        assert_eq!(st.reading.unwrap().0, Err(SensorFault::OpenCircuit));
        assert!(st.sensor.is_empty());
        sensor_window(&mut st, &clean_window(&cfg, 1385.1 + 50.0), &cfg);
        assert!((celsius(&st) - 100.0).abs() < 0.05, "{}", celsius(&st));
    }

    /// A window without a usable value keeps a good reading younger than
    /// `hold`; once the good reading is older, `ReadError` is reported.
    #[test]
    fn a_glitch_holds_the_last_reading() {
        let cfg = S1Config::REV_B;
        let mut st = calibrated(&cfg);
        sensor_window(&mut st, &clean_window(&cfg, 1385.1 + 50.0), &cfg);
        let good = st.reading.unwrap().0;
        // Too few periods: the late interrupts ate them.
        let mut short = clean_window(&cfg, 1385.1 + 50.0);
        short.edges.truncate(12);
        sensor_window(&mut st, &short, &cfg);
        assert_eq!(st.reading.unwrap().0, good, "held");
        assert_eq!(st.stats.failed, 1, "but counted");
        // The good reading is older than `hold`: now it's a fault.
        let old = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        st.reading = Some((good, old));
        sensor_window(&mut st, &short, &cfg);
        assert_eq!(st.reading.unwrap().0, Err(SensorFault::ReadError));
    }

    /// D: each reference is averaged over its fresh measurements; one
    /// older than `ref_max_age` no longer counts, and none at all means no
    /// calibration.
    #[test]
    fn reference_average_drops_old_measurements() {
        let cfg = S1Config::REV_B;
        let mut st = calibrated(&cfg);
        let old = Instant::now().checked_sub(Duration::from_secs(20)).unwrap();
        // A badly wrong but old duty on the 1.5 kΩ reference: ignored.
        st.refs[1].push_front((0.9, old));
        sensor_window(&mut st, &clean_window(&cfg, 1385.1 + 50.0), &cfg);
        assert!((celsius(&st) - 100.0).abs() < 0.05, "{}", celsius(&st));
        // Only old measurements left on that reference: no calibration.
        // A glitch, so the good reading is held at first, then reported.
        st.refs[1].retain(|&(_, at)| at == old);
        let good = st.reading.unwrap().0;
        sensor_window(&mut st, &clean_window(&cfg, 1385.1 + 50.0), &cfg);
        assert_eq!(st.reading.unwrap().0, good);
        assert_eq!(st.stats.selftest_failures, 1);
        st.reading = Some((good, old));
        sensor_window(&mut st, &clean_window(&cfg, 1385.1 + 50.0), &cfg);
        assert_eq!(st.reading.unwrap().0, Err(SensorFault::ReadError));
    }

    /// A real step on the simulated HAT: the reading follows within a few
    /// sensor windows despite the averaging.
    #[test]
    fn follows_a_step() {
        let (hat, lines) = SimHat::new(SimParams {
            realtime: false,
            ..SimParams::default()
        });
        let s1 = S1::start(lines.s1, fast_cfg()).unwrap();
        let near = |t: f32| move |r: &Reading| r.is_ok_and(|c| (c.get() - t).abs() < 0.5);
        assert!(near(25.68)(&wait_for(&s1, near(25.68))));
        hat.set_s1_ohms(1385.1);
        assert!(near(100.0)(&wait_for(&s1, near(100.0))));
    }

    /// Open and shorted sensor are faults, never a temperature.
    #[test]
    fn open_and_short() {
        let (hat, lines) = SimHat::new(SimParams {
            realtime: false,
            ..SimParams::default()
        });
        let s1 = S1::start(lines.s1, fast_cfg()).unwrap();
        hat.set_s1_ohms(f64::INFINITY);
        assert_eq!(
            wait_for(&s1, |r| *r == Err(SensorFault::OpenCircuit)),
            Err(SensorFault::OpenCircuit)
        );
        hat.set_s1_ohms(0.0);
        assert_eq!(
            wait_for(&s1, |r| *r == Err(SensorFault::ShortCircuit)),
            Err(SensorFault::ShortCircuit)
        );
    }

    /// Never two resistors in the divider; stopping leaves it open.
    #[test]
    fn one_select_at_a_time_and_open_after_stop() {
        let (hat, lines) = SimHat::new(SimParams {
            realtime: false,
            ..SimParams::default()
        });
        let s1 = S1::start(lines.s1, fast_cfg()).unwrap();
        for _ in 0..2000 {
            let on = hat.selects().iter().filter(|b| **b).count();
            assert!(on <= 1, "{:?}", hat.selects());
        }
        let _ = s1.stop();
        assert_eq!(hat.selects(), [false; 4]);
    }

    /// The rejected share is rejected / (used + rejected), 0 before any.
    #[test]
    fn rejected_share() {
        assert!(S1Stats::default().rejected_share().abs() < 1e-12);
        let s = S1Stats {
            periods_used: 30,
            periods_rejected: 10,
            ..S1Stats::default()
        };
        assert!((s.rejected_share() - 0.25).abs() < 1e-12);
    }

    /// What [`FaultyDuty`] does, shared with the test.
    #[derive(Default)]
    struct Faults {
        /// Captures fail while the sensor is selected.
        sensor: AtomicBool,
        /// Captures fail while a reference is selected.
        references: AtomicBool,
        /// Captures wait while set (a hung line).
        hang: AtomicBool,
        captures: std::sync::atomic::AtomicUsize,
    }

    /// The simulated comparator line with faults injected per select.
    struct FaultyDuty {
        inner: Box<dyn crate::io::EdgeInput>,
        hat: SimHat,
        faults: Arc<Faults>,
    }

    impl crate::io::EdgeInput for FaultyDuty {
        fn capture(&mut self, window: Duration) -> std::io::Result<crate::io::Capture> {
            self.faults.captures.fetch_add(1, Ordering::Relaxed);
            while self.faults.hang.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(2));
            }
            let sensor = self.hat.selects()[SENSOR];
            let fail = if sensor {
                self.faults.sensor.load(Ordering::Relaxed)
            } else {
                self.faults.references.load(Ordering::Relaxed)
            };
            if fail {
                return Err(std::io::Error::other("injected"));
            }
            self.inner.capture(window)
        }
    }

    /// S1 on the fast simulation with a faulty comparator line; short
    /// stale and hold times so the test is quick.
    fn faulty_s1() -> (S1, Arc<Faults>) {
        // No jitter and no late interrupts: every window decodes, so any
        // failure counted is an injected one.
        let (hat, mut lines) = SimHat::new(SimParams {
            realtime: false,
            jitter_s: 0.0,
            late_p: 0.0,
            ..SimParams::default()
        });
        let faults = Arc::new(Faults::default());
        let inner = std::mem::replace(
            &mut lines.s1.duty,
            Box::new(FaultyDuty {
                inner: Box::new(NoLine),
                hat: hat.clone(),
                faults: Arc::clone(&faults),
            }),
        );
        lines.s1.duty = Box::new(FaultyDuty {
            inner,
            hat,
            faults: Arc::clone(&faults),
        });
        let cfg = S1Config {
            stale_after: Duration::from_millis(200),
            hold: Duration::from_millis(100),
            ..fast_cfg()
        };
        (S1::start(lines.s1, cfg).unwrap(), faults)
    }

    /// A placeholder line (never captured from).
    struct NoLine;
    impl crate::io::EdgeInput for NoLine {
        fn capture(&mut self, _window: Duration) -> std::io::Result<crate::io::Capture> {
            Err(std::io::Error::other("unused"))
        }
    }

    /// A failed capture of the sensor window is a read error (after the
    /// hold) and counted; failed captures of the references are skipped
    /// (their older measurements stay), not reported as a sensor fault.
    #[test]
    fn capture_errors_by_window() {
        let (s1, faults) = faulty_s1();
        assert!(wait_for(&s1, Result::is_ok).is_ok());
        // Sensor windows fail before the first calibration, so compare
        // the count before and after.
        let failed_before = s1.stats().failed;
        faults.references.store(true, Ordering::Relaxed);
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(400) {
            assert!(
                s1.reading().is_ok(),
                "reference errors aren't a sensor fault"
            );
            thread::sleep(Duration::from_millis(3));
        }
        assert_eq!(s1.stats().failed, failed_before);
        faults.references.store(false, Ordering::Relaxed);
        faults.sensor.store(true, Ordering::Relaxed);
        assert_eq!(
            wait_for(&s1, |r| *r == Err(SensorFault::ReadError)),
            Err(SensorFault::ReadError)
        );
        assert!(s1.stats().failed > failed_before);
    }

    /// A hung line leaves no fresh reading: stale after `stale_after`.
    #[test]
    fn a_hung_line_goes_stale() {
        let (s1, faults) = faulty_s1();
        assert!(wait_for(&s1, Result::is_ok).is_ok());
        faults.hang.store(true, Ordering::Relaxed);
        thread::sleep(Duration::from_millis(350));
        assert_eq!(s1.reading(), Err(SensorFault::Stale));
        faults.hang.store(false, Ordering::Relaxed);
    }

    /// `stop` hands the lines back; dropping stops the thread too.
    #[test]
    fn stop_returns_the_lines_and_drop_stops() {
        let (s1, _) = faulty_s1();
        assert!(s1.stop().is_some());
        let (s1, faults) = faulty_s1();
        assert!(wait_for(&s1, Result::is_ok).is_ok());
        drop(s1);
        let before = faults.captures.load(Ordering::Relaxed);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(faults.captures.load(Ordering::Relaxed), before);
    }

    /// No reading at all for longer than `stale_after`: stale.
    #[test]
    fn stale_before_the_first_reading() {
        let (_hat, lines) = SimHat::new(SimParams::default()); // realtime: slow
        let s1 = S1::start(lines.s1, S1Config::REV_B).unwrap();
        assert_eq!(s1.reading(), Err(SensorFault::Stale));
    }
}
