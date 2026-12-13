//! The HAT backend (`--hat`, `--hat-sim`): CoSTOS's own sensors and pump
//! output, through `costos-hal` (ARCHITECTURE 10.1 M4).
//!
//! | Part | From | Into the control |
//! |---|---|---|
//! | S1 collector | Pt1000 front end (ramp + comparator, references every few seconds); **in HAT + shadow the BX's S1** via vbus2influx | `collector` |
//! | S2 store bottom | 1-Wire bus A | `store_bottom` (required) |
//! | S3–S5 | 1-Wire bus A | `store_top`, `flow`, `ret` (each optional) |
//! | S6–S8 heating | 1-Wire bus B | measured only: web interface, history, metrics `costos_temperature_06` … `_08` |
//! | S9, S10 cold/hot water | 1-Wire bus B | measured only, the same way: `costos_temperature_09` / `_10` (SW14) |
//! | Pump 1 | hardware PWM, GPIO 18 (500 Hz) | the duty |
//! | Watchdog | heartbeat GPIO 24, readback GPIO 20 | heartbeat only while cycles succeed |
//!
//! **Two ways to run it:**
//!
//! | Mode | Flag | Pump | Heartbeat | Counters/alarms file | Use |
//! |---|---|---|---|---|---|
//! | HAT drives | `--hat` | driven | while the control loop runs | `counters.json` | after the changeover (BX disconnected from the pump) |
//! | HAT + shadow | `--hat --shadow URL` | **not driven** (0 %) | stopped after the self-test: outputs off | `counters-shadow.json` | own S2–S10, the BX's S1 and decision (vbus2influx), before the changeover |
//!
//! Why S1 from the BX in HAT + shadow: the changeover switch carries the
//! S1 cable (D31, ARCHITECTURE 9). Before the changeover the collector
//! sensor is wired to the BX, so the HAT's S1 terminal is open and its S1
//! reader isn't started at all.
//!
//! `--hat-sim` is the same with a simulated HAT (S1 at 1100 Ω, fixed 1-Wire
//! values): it tests the whole path from the GPIO layer up, on any machine.
//!
//! **The 1-Wire map** (which ROM ID is S2…S10) comes from the settings'
//! `installation.onewire` (assigned on the web interface's sensors page,
//! W2), or from `--onewire S2=28-…,S3=…` for bring-up until W4. A map
//! without S2 is allowed: the store bottom then reads "missing", which
//! holds the pump off (a sensor fault always does) until a probe is
//! assigned. `costos-bringup onewire` lists the ROM IDs found on the
//! buses.
//!
//! **First readings**: the start waits (at most 5 s) until S1 and S2 have
//! a reading. S1's first one takes about 1.5 s (three reference windows,
//! then a sensor window); without the wait the first control second would
//! see "S1 stale", latch the sensor alarm and hold the pump off.
//!
//! **Watchdog self-test** at the start (about 2 + 5…14 + 2 s): measures the
//! real timeout; a failed or out-of-range test is logged and reported in
//! the metrics (`costos_watchdog_selftest_ok 0`). The daemon still runs:
//! without a working watchdog the pump either can't run at all (it never
//! switches on) or runs unprotected by the hardware (never off), and the
//! alarm makes either visible.
//!
//! **Nightly re-test** (`Recheck`, the same test while running): the
//! start's test only catches a watchdog that broke since the last restart,
//! which can be months. With the pump permanently powered (D15) the
//! watchdog is the only hardware path that stops it, so it is tested again
//! once a night ([`retest_due`]): pump at 0 % for at least 10 minutes,
//! between 02:00 and 05:00, the last test at least 20 h ago; or, should
//! the night never fit (clock wrong, pump running), after 48 h at the next
//! 10 quiet minutes. Stepped once per control second, so the loop keeps
//! running; when the control wants the pump during a test, the test is
//! given up at once (the outputs are back about 4–5 s later, rev B) and tried again
//! after the next 10 quiet minutes. Not in HAT + shadow (nothing driven)
//! nor with `--no-watchdog-test`.
//!
//! **The trip** (P1, HAT-development 10.2): when the board shows that
//! the pump signal is not what CoSTOS commands in a way that can start or
//! keep a pump running, CoSTOS stops the heartbeat **for good**, so the
//! watchdog switches the outputs off (5–14 s), and says so in the log and
//! on every web page. Only a restart lifts it; the start's self-test and
//! the readback then check again, so a fault that is still there trips
//! again within seconds. Trips on:
//!
//! | Seen | For | Typical fault | Why a trip helps |
//! |---|---|---|---|
//! | the terminal high while 0 % is commanded | 5 s | Q4 shorted (simulated: full speed at 0 %) | the watchdog's Q5 cuts the signal |
//! | the readback never matches the command | 10 s | a dead driver part, the doubler | the pump would run weakly or erratically |
//! | the watchdog test failed (start or night) | at once | never off, never on, readback unreadable | the output can't be trusted |
//!
//! Not a trip: a timeout outside 3–20 s (the watchdog still works: a
//! banner), and the "night circulation" alarm (gravity circulation through
//! a weak check valve looks the same as a running pump; the pump inhibit
//! already handles the alarms that need it). Q6 shorted or R36 open (the
//! terminal held high where the watchdog can't reach) need D33 on the
//! board to be stopped and its threshold readback to be seen.
//!
//! **Stopping** (SIGTERM, an error): the backend is dropped, the PWM set to
//! 0 % and the heartbeat line left low, so the watchdog switches the
//! outputs off within 5–14 s even if the PWM write failed.

use costos_web::snapshot::EXTRA;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use costos_core::{Duty, Reading, SensorFault};
use costos_cycle::Readings;
use costos_hal::io::{HatLines, Input, Output};
use costos_hal::onewire::{self, OneWireConfig, OneWireReader, Slot};
use costos_hal::pump::{Pump, PwmCheck};
use costos_hal::s1::{S1, S1Config};
use costos_hal::sim::{SimHat, SimParams, SimSensor};
use costos_hal::watchdog::{
    self, Heartbeat, HeartbeatConfig, Recheck, RecheckStep, SelfTestConfig, SelfTestError,
    SelfTestReport,
};

use crate::backend::{Backend, RealTime, Reference, Tick};
use crate::vbus::Vbus2Influx;

/// The real HAT or a simulated one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HatKind {
    /// GPIO, PWM and 1-Wire of this Raspberry Pi.
    Real,
    /// `costos_hal::sim`.
    Sim,
}

/// How the backend is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HatOptions {
    /// Real or simulated.
    pub kind: HatKind,
    /// Which ROM ID is S2…S10 (ignored by the simulation, which makes its
    /// own).
    pub onewire: BTreeMap<Slot, String>,
    /// PWM frequency, Hz.
    pub pwm_hz: u32,
    /// Drive the pump (false with `--shadow`).
    pub drive: bool,
    /// Run the watchdog self-test at the start.
    pub watchdog_test: bool,
}

/// Static metric names per 1-Wire slot (S2…S10), since health series take
/// `&'static str`.
const FAULT_SERIES: [&str; 9] = [
    "onewire_faults_s2_total",
    "onewire_faults_s3_total",
    "onewire_faults_s4_total",
    "onewire_faults_s5_total",
    "onewire_faults_s6_total",
    "onewire_faults_s7_total",
    "onewire_faults_s8_total",
    "onewire_faults_s9_total",
    "onewire_faults_s10_total",
];

/// How long the start waits for the first S1 and S2 readings.
const FIRST_READINGS: Duration = Duration::from_secs(5);

/// Waits until S1 (if the HAT measures it) and S2 are no longer stale, at
/// most `limit`. A real fault (open, missing) also ends the wait: that's
/// for the control to see. Logs what it waited for.
fn wait_for_first_readings(s1: Option<&S1>, w1: &OneWireReader, limit: Duration) {
    let t0 = std::time::Instant::now();
    let stale = |r: Option<Reading>| r == Some(Err(SensorFault::Stale));
    loop {
        let s1_waiting = s1.is_some_and(|s| s.reading() == Err(SensorFault::Stale));
        let s2_waiting = stale(w1.reading(2));
        if !s1_waiting && !s2_waiting {
            eprintln!(
                "HAT: first readings after {:.1} s",
                t0.elapsed().as_secs_f64()
            );
            return;
        }
        if t0.elapsed() >= limit {
            log_warn!(
                "HAT: no first reading of{}{} after {:.0} s; the control will see the fault",
                if s1_waiting { " S1" } else { "" },
                if s2_waiting { " S2" } else { "" },
                limit.as_secs_f64()
            );
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Consecutive PWM readback mismatches before it is logged.
const PWM_MISMATCH_LOG: u32 = 5;
/// Seconds of "terminal high while 0 % is commanded" before the trip.
const TRIP_HIGH_AT_ZERO: u32 = 5;
/// Seconds of a readback that never matches before the trip. Longer than
/// the 0 % case: at 4 kHz with a slow Pi, single checks may fail (pump.rs).
const TRIP_NO_MATCH: u32 = 10;
/// A measured duty above this at 0 % counts as "high" (a few stray edges
/// don't).
const HIGH_AT_ZERO: f64 = 0.05;

/// The nightly re-test's window, local time of day in seconds: 02:00–05:00.
/// Nothing runs then (no sun), and it is far from the morning start.
const RETEST_WINDOW: std::ops::Range<u32> = 2 * 3600..5 * 3600;
/// The pump must have been at 0 % this long before a re-test.
const RETEST_PUMP_OFF: Duration = Duration::from_secs(10 * 60);
/// At most one re-test a night: at least this long since the last test.
const RETEST_EVERY: Duration = Duration::from_secs(20 * 3600);
/// Overdue: test at the next quiet 10 minutes whatever the time.
const RETEST_OVERDUE: Duration = Duration::from_secs(48 * 3600);
/// After a re-test was given up, the outputs need about 4–5 s to come back
/// (rev B's watchdog switches on 4.4 s after the heartbeat resumes);
/// the PWM readback isn't checked meanwhile.
const RETEST_SETTLE: Duration = Duration::from_secs(8);

/// Whether the nightly re-test is due (see the module docs).
///
/// - `since_test`: since the last test (the start's, or the start itself
///   if it was skipped);
/// - `pump_off_for`: how long the pump has been at 0 % (`None`: running);
/// - `tod`: local time of day, s.
fn retest_due(since_test: Duration, pump_off_for: Option<Duration>, tod: u32) -> bool {
    let quiet = pump_off_for.is_some_and(|d| d >= RETEST_PUMP_OFF);
    let night = RETEST_WINDOW.contains(&tod) && since_test >= RETEST_EVERY;
    quiet && (night || since_test >= RETEST_OVERDUE)
}

/// The readback says "off" while driving, outside a test, this long:
/// a banner (the pump can't run). Longer than a test's back-on phase.
const WD_OFF_BANNER: Duration = Duration::from_secs(20);
/// No test for this long while the nightly test is on: a banner. The
/// catch-up after 48 h failed for another day.
const RETEST_BANNER: Duration = Duration::from_secs(72 * 3600);

/// The watchdog's banners for the web page (pure, tested below).
///
/// - `selftest`, `when`: the last test's result and "at the start" /
///   "last night";
/// - `off_for`: how long the readback has said "off" while driving,
///   outside a test;
/// - `untested_for`: since the last test, when the nightly test is on.
///
/// Each banner says what it means for the pump and what to check, with
/// the place in the docs; it stays until the next test passes.
fn watchdog_problems(
    selftest: Option<&Result<SelfTestReport, SelfTestError>>,
    when: &str,
    off_for: Option<Duration>,
    untested_for: Option<Duration>,
) -> Vec<String> {
    const SEE: &str = "(HAT-1wire 4.6; bring-up \"watchdog\" repeats the test)";
    let mut out = Vec::new();
    match selftest {
        Some(Err(SelfTestError::NeverOff)) => out.push(format!(
            "Watchdog: the test {when} found it never switches off. If CoSTOS hangs, nothing \
             stops the pump in hardware. Check that jumper JP1 (bench tests) is open, then \
             restart CoSTOS to test again {SEE}."
        )),
        Some(Err(SelfTestError::NeverOn)) => out.push(format!(
            "Watchdog: the test {when} never saw it switch on, so the pump gets no signal and \
             can't run. Check the heartbeat (GPIO 24) and the WD LED, then restart CoSTOS {SEE}."
        )),
        Some(Err(SelfTestError::NotBackOn)) => out.push(format!(
            "Watchdog: after the test {when} it didn't switch on again, so the pump can't run. \
             Restart CoSTOS; if it repeats, the board needs checking {SEE}."
        )),
        Some(Err(SelfTestError::Readback)) => out.push(format!(
            "Watchdog: the test {when} couldn't read its state (GPIO 20), so it isn't known \
             whether the hardware can stop the pump. Restart CoSTOS {SEE}."
        )),
        Some(Ok(rep)) if !rep.in_range => out.push(format!(
            "Watchdog: the test {when} measured a switch-off time of {:.0} s, outside 3-20 s. \
             It still works, but a part is drifting or failing (drain resistors R49/R50, \
             capacitor C18); have the board checked {SEE}.",
            rep.timeout.as_secs_f64()
        )),
        _ => {}
    }
    if let Some(d) = off_for.filter(|d| *d >= WD_OFF_BANNER) {
        out.push(format!(
            "Watchdog off for {} while CoSTOS is running: the pump gets no signal and can't \
             run. The heartbeat doesn't reach the board, or a control second keeps failing \
             (see the log) {SEE}.",
            crate::webview::human(d)
        ));
    }
    if let Some(d) = untested_for.filter(|d| *d >= RETEST_BANNER) {
        out.push(format!(
            "Watchdog not tested for {}: the nightly test needs the pump at 0 % for 10 \
             minutes. Nothing is wrong yet; a restart of CoSTOS tests it at once.",
            crate::webview::human(d)
        ));
    }
    out
}

/// Logs a self-test's result (`what`: "self-test" at the start,
/// "nightly test").
fn log_selftest(what: &str, r: &Result<SelfTestReport, SelfTestError>) {
    match r {
        Ok(rep) if rep.in_range => eprintln!(
            "watchdog: {what} ok, on after {:.1} s, off {:.1} s after the last heartbeat",
            rep.came_on_after.as_secs_f64(),
            rep.timeout.as_secs_f64()
        ),
        Ok(rep) => log_err!(
            "watchdog: ALARM, {what}: timeout {:.1} s outside 3-20 s (drain resistor, \
             capacitor? HAT-1wire 4.6)",
            rep.timeout.as_secs_f64()
        ),
        Err(e) => log_err!("watchdog: ALARM, {what} failed: {e:?}"),
    }
}

/// The 1-Wire map: `--onewire` if given (bring-up, until W4), else the
/// settings' assigned probes (`Installation::slot_map`, already
/// validated: ROM IDs, S2-S10, each slot once). Without S2 the map is
/// still used: the pump stays off ("store bottom missing") until a probe
/// is assigned, and a warning says where to do that.
pub fn onewire_map(
    cli: Option<&str>,
    settings: &BTreeMap<u8, String>,
) -> Result<BTreeMap<Slot, String>, String> {
    let map = match cli {
        Some(text) => onewire::parse_map(text)?,
        None => settings.clone(),
    };
    if !map.contains_key(&2) {
        log_warn!(
            "1-Wire: no probe is assigned to S2 (store bottom): the pump stays off until one is \
             (web interface: Settings -> Sensors)"
        );
    }
    Ok(map)
}

/// The simulated HAT's 1-Wire sensors: S2…S10 with plausible values, m°C.
const SIM_VALUES: [(Slot, i32); 9] = [
    (2, 45_000),
    (3, 55_000),
    (4, 50_000),
    (5, 40_000),
    (6, 52_000),
    (7, 47_000),
    (8, 42_000),
    (9, 12_000),
    (10, 48_000),
];

/// A made-up ROM ID for a simulated slot.
fn sim_rom(slot: Slot) -> String {
    format!("28-0000000000{slot:02x}")
}

/// The HAT as backend.
pub struct Hat {
    clock: RealTime,
    /// `None` in HAT + shadow (S1 is wired to the BX until the changeover).
    s1: Option<S1>,
    w1: OneWireReader,
    hb: Heartbeat,
    pump: Pump,
    wd_readback: Box<dyn Input>,
    /// The readback this second: `Some(true)` = outputs enabled.
    wd_on: Option<bool>,
    /// Held low (nothing uses relay 1 yet); kept so the line stays ours.
    _relay: Box<dyn Output>,
    drive: bool,
    /// HAT + shadow: the BX's decision from vbus2influx.
    reference: Option<Vbus2Influx>,
    /// Its passthrough without the channels the HAT measures itself.
    passthrough: Vec<(String, f64)>,
    selftest: Option<Result<SelfTestReport, SelfTestError>>,
    /// The nightly re-test (module docs), and whether it is enabled.
    recheck: Recheck,
    retest: bool,
    /// The last test (or the start, if it was skipped); tests so far.
    last_test: Instant,
    tests: u64,
    /// "at the start" or "last night": which test `selftest` is from.
    selftest_when: &'static str,
    /// Since when the readback says "off" while driving outside a test.
    wd_off_since: Option<Instant>,
    /// Since when the pump is at 0 % (`None`: running).
    pump_off_since: Option<Instant>,
    /// Local time of day of this second, s (from `tick`).
    tod: u32,
    /// No PWM readback check before this (a re-test was just given up).
    settle_until: Option<Instant>,
    /// The last readback check, and since when the duty is unchanged.
    pwm_last: Option<PwmCheck>,
    steady: u32,
    pwm_mismatch_run: u32,
    /// Consecutive checks with the terminal high at 0 %.
    pwm_high_at_zero_run: u32,
    pwm_mismatches: u64,
    /// Why the outputs were switched off for good (the trip, module
    /// docs); `None`: not tripped.
    tripped: Option<String>,
    pwm_errors: u64,
    /// Keeps the simulation's knobs (unused for now: fixed values).
    _sim: Option<SimHat>,
    kind: HatKind,
}

impl Hat {
    /// Opens the lines, starts the readers and the heartbeat, runs the
    /// watchdog self-test.
    pub fn start(
        o: &HatOptions,
        reference: Option<Vbus2Influx>,
        zone: jiff::tz::TimeZone,
    ) -> Result<Self, String> {
        Self::start_with(o, reference, zone, costos_hal::sim::PwmFault::None)
    }

    /// [`Hat::start`] with a fault in the simulated driver chain from the
    /// first moment (tests of the trip at the start; ignored for the real
    /// HAT).
    fn start_with(
        o: &HatOptions,
        reference: Option<Vbus2Influx>,
        zone: jiff::tz::TimeZone,
        sim_fault: costos_hal::sim::PwmFault,
    ) -> Result<Self, String> {
        let (lines, map, sim) = match o.kind {
            HatKind::Real => {
                let cfg =
                    costos_hal::linux::LinuxConfig::detect().map_err(|e| format!("HAT: {e}"))?;
                eprintln!(
                    "HAT: PWM {} channel {}, 1-Wire {}",
                    cfg.pwm_chip.display(),
                    cfg.pwm_channel,
                    cfg.w1_devices.display()
                );
                let lines = costos_hal::linux::open(&cfg).map_err(|e| format!("HAT: {e}"))?;
                (lines, o.onewire.clone(), None)
            }
            HatKind::Sim => {
                let (hat, lines) = SimHat::new(SimParams::default());
                hat.set_pwm_fault(sim_fault);
                let map: BTreeMap<Slot, String> =
                    SIM_VALUES.iter().map(|&(s, _)| (s, sim_rom(s))).collect();
                for (s, v) in SIM_VALUES {
                    hat.set_onewire(&sim_rom(s), SimSensor::Value(v));
                }
                (lines, map, Some(hat))
            }
        };
        let HatLines {
            s1,
            heartbeat,
            mut wd_readback,
            pwm,
            pwm_readback,
            mut relay,
            onewire,
        } = lines;
        fn err(what: &'static str) -> impl Fn(std::io::Error) -> String {
            move |e| format!("HAT {what}: {e}")
        }
        relay.set(false).map_err(err("relay"))?;
        // PWM at 0 % before anything can switch the watchdog on.
        let pump = Pump::new(pwm, pwm_readback, o.pwm_hz).map_err(err("PWM"))?;
        let hb = Heartbeat::start(heartbeat, HeartbeatConfig::HAT).map_err(err("heartbeat"))?;
        let s1 = if o.drive {
            Some(S1::start(s1, S1Config::REV_B).map_err(err("S1"))?)
        } else {
            eprintln!(
                "HAT + shadow: S1 from the BX (its sensor is wired there until the changeover)"
            );
            // The select lines are released; config.txt holds them low.
            drop(s1);
            None
        };
        eprintln!(
            "HAT: 1-Wire map {}",
            map.iter()
                .map(|(s, r)| format!("S{s}={r}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let w1_count = map.len();
        let w1 = OneWireReader::start(onewire, map, OneWireConfig::HAT).map_err(err("1-Wire"))?;

        wait_for_first_readings(s1.as_ref(), &w1, FIRST_READINGS);
        if let Some(why) = w1.bulk_problem() {
            log_warn!(
                "HAT: 1-Wire without the bulk conversion ({why}): each sensor converts on its \
                 own, a round of {} sensors takes about {:.1} s. The trigger belongs to root: \
                 run costosd as root, as packaging/costosd.service does (docs/bring-up.md 5)",
                w1_count,
                f64::from(u32::try_from(w1_count).unwrap_or(u32::MAX)) * 0.75
            );
        }

        let selftest = o.watchdog_test.then(|| {
            eprintln!("watchdog self-test (about 10-20 s, the PWM stays at 0 %)...");
            let r = watchdog::self_test(&hb, wd_readback.as_mut(), SelfTestConfig::HAT);
            log_selftest("self-test", &r);
            r
        });
        if !o.drive {
            // Shadow: nothing is driven; without a heartbeat the watchdog
            // holds the pump terminal at 0 V as well.
            hb.pause(true);
        }
        let mut hat = Self {
            clock: RealTime::new(zone),
            s1,
            w1,
            hb,
            pump,
            wd_readback,
            wd_on: None,
            _relay: relay,
            drive: o.drive,
            reference,
            passthrough: Vec::new(),
            selftest,
            recheck: Recheck::new(SelfTestConfig::HAT),
            retest: o.watchdog_test && o.drive,
            last_test: Instant::now(),
            tests: u64::from(selftest.is_some()),
            pump_off_since: None,
            selftest_when: "at the start",
            wd_off_since: None,
            tod: 0,
            settle_until: None,
            pwm_last: None,
            steady: 0,
            pwm_mismatch_run: 0,
            pwm_high_at_zero_run: 0,
            tripped: None,
            pwm_mismatches: 0,
            pwm_errors: 0,
            _sim: sim,
            kind: o.kind,
        };
        // A failed self-test at the start: the outputs can't be trusted.
        if hat.drive
            && let Some(Err(e)) = &hat.selftest
        {
            hat.trip(format!(
                "the watchdog self-test at the start failed ({e:?})"
            ));
        }
        // Right after the self-test the watchdog is on again and the PWM
        // at 0 %: one readback now catches a terminal stuck high (Q4 or
        // Q6 shorted) right after it comes on (4.4 s on rev B), instead of 5 s
        // after the control loop has begun. Only a clear high (more than
        // half the window) trips this early; the loop's 5-second rule
        // covers the rest.
        if hat.drive && hat.tripped.is_none() && hat.selftest.is_some() {
            hat.wd_on = hat.watchdog_on();
            match hat.pump.check() {
                Ok(c) if c.measured.is_some_and(|m| m > 0.5) => hat.trip(
                    "the pump terminal is high right after the watchdog self-test, with 0 % \
                     commanded (a shorted driver transistor, Q4 or Q6?)"
                        .into(),
                ),
                Ok(_) => {}
                Err(e) => log_err!("PWM readback: {e}"),
            }
        }
        Ok(hat)
    }

    /// Switches the outputs off for good (the trip, module docs): the
    /// heartbeat stops and stays stopped, so the watchdog takes the pump
    /// signal to 0 V within 5-14 s whatever the driver chain does before
    /// it (Q5); the PWM goes to 0 % as well. Logged once, shown as a
    /// banner; only a restart lifts it.
    fn trip(&mut self, why: String) {
        if self.tripped.is_some() {
            return;
        }
        // A running nightly test resumes the heartbeat when given up:
        // give it up first, then pause for good.
        self.recheck.abort(&self.hb);
        self.hb.pause(true);
        if let Err(e) = self.pump.apply(Duty::OFF) {
            log_err!("PWM: {e}");
        }
        log_err!(
            "ALARM: pump output switched off for good: {why}. The watchdog holds the pump \
             signal at 0 V until CoSTOS is restarted (HAT-development 10)"
        );
        self.tripped = Some(why);
    }

    /// The readback check, once the duty has been unchanged for a second
    /// (the hardware PWM takes the new value at the next period).
    fn check_pwm(&mut self) {
        if self.steady < 1 {
            return;
        }
        match self.pump.check() {
            Ok(c) => {
                let high_at_zero =
                    c.commanded == Duty::OFF && c.measured.is_some_and(|m| m > HIGH_AT_ZERO);
                if high_at_zero {
                    self.pwm_high_at_zero_run = self.pwm_high_at_zero_run.saturating_add(1);
                } else {
                    self.pwm_high_at_zero_run = 0;
                }
                // A mismatch only counts towards the trip while the
                // watchdog says "on": before it comes on (2 s after the
                // first heartbeat) the terminal is low by design. Being
                // high at 0 % counts either way.
                if !c.ok {
                    self.pwm_mismatches = self.pwm_mismatches.saturating_add(1);
                }
                if c.ok || self.wd_on != Some(true) {
                    self.pwm_mismatch_run = 0;
                } else {
                    self.pwm_mismatch_run = self.pwm_mismatch_run.saturating_add(1);
                    if self.pwm_mismatch_run == PWM_MISMATCH_LOG {
                        log_err!(
                            "PWM readback: commanded {} %, measured {:?} for {} s \
                             (driver chain, voltage doubler or watchdog? HAT-1wire 4.1)",
                            c.commanded.percent(),
                            c.measured.map(|m| (m * 1000.0).round() / 10.0),
                            PWM_MISMATCH_LOG
                        );
                    }
                }
                self.pwm_last = Some(c);
                if self.pwm_high_at_zero_run >= TRIP_HIGH_AT_ZERO {
                    self.trip(format!(
                        "the pump terminal is high although 0 % is commanded (for {TRIP_HIGH_AT_ZERO} s; \
                         a shorted driver transistor, Q4?)"
                    ));
                } else if self.pwm_mismatch_run >= TRIP_NO_MATCH {
                    self.trip(format!(
                        "the pump terminal hasn't matched the command for {TRIP_NO_MATCH} s \
                         (commanded {} %, measured {:?})",
                        c.commanded.percent(),
                        c.measured.map(|m| (m * 1000.0).round() / 10.0)
                    ));
                }
            }
            Err(e) => {
                self.pwm_errors = self.pwm_errors.saturating_add(1);
                log_err!("PWM readback: {e}");
            }
        }
    }
}

impl Backend for Hat {
    fn tick(&mut self) -> Tick {
        let t = self.clock.tick();
        self.tod = t.time_of_day.get();
        t
    }

    fn read(&mut self) -> Readings {
        let mut bx_s1 = Err(SensorFault::Missing);
        if let Some(v) = self.reference.as_mut() {
            // The BX's decision, its passthrough and its S1; CoSTOS uses
            // its own S2-S10.
            bx_s1 = v.read().collector;
            // The BX's inputs 9 and 10 are open (999.9); S9/S10 come from
            // the HAT as extra sensors under the same series names (SW14).
            self.passthrough = v
                .passthrough()
                .iter()
                .filter(|(k, _)| k != "temperature_09" && k != "temperature_10")
                .cloned()
                .collect();
        }
        self.wd_on = self.watchdog_on();
        Readings {
            collector: self.s1.as_ref().map_or(bx_s1, S1::reading),
            store_bottom: self.w1.reading(2).unwrap_or(Err(SensorFault::Missing)),
            store_top: self.w1.reading(3),
            flow: self.w1.reading(4),
            ret: self.w1.reading(5),
        }
    }

    fn apply(&mut self, duty: Duty) {
        self.apply_at(duty, Instant::now());
    }

    fn status(&self) -> String {
        let (rounds, bulk) = self.w1.rounds();
        let s1 = self.s1.as_ref().map_or_else(
            || "from the BX".into(),
            |s1| {
                let s = s1.stats();
                format!(
                    "{} (v_sat {}, {:.1} % rejected)",
                    s.ohms.map_or_else(|| "-".into(), |o| format!("{o:.1} Ω")),
                    s.v_sat.map_or_else(|| "-".into(), |v| format!("{v:.4}")),
                    s.rejected_share() * 100.0
                )
            },
        );
        format!(
            "HAT{}: S1 {s1}, 1-Wire {} rounds{}, watchdog {}, pump {}",
            if self.kind == HatKind::Sim {
                " (sim)"
            } else {
                ""
            },
            rounds,
            if bulk == Some(false) {
                " (no bulk read)"
            } else {
                ""
            },
            match &self.selftest {
                None => "not tested".into(),
                Some(Ok(r)) => format!("timeout {:.1} s", r.timeout.as_secs_f64()),
                Some(Err(e)) => format!("FAILED {e:?}"),
            },
            if self.drive {
                "driven"
            } else {
                "not driven (shadow)"
            }
        )
    }

    fn reference(&self) -> Option<Reference> {
        self.reference.as_ref().and_then(Backend::reference)
    }

    fn extra(&self) -> [Option<Reading>; EXTRA] {
        // Slots 6..=10 (S6..S10).
        std::array::from_fn(|i| {
            u8::try_from(i)
                .ok()
                .and_then(|i| i.checked_add(6))
                .and_then(|slot| self.w1.reading(slot))
        })
    }

    fn passthrough(&self) -> &[(String, f64)] {
        &self.passthrough
    }

    fn lateness(&self) -> Option<Duration> {
        Some(self.clock.lateness())
    }

    fn output_off(&self) -> bool {
        self.tripped.is_some()
    }

    fn probes(&self) -> Vec<costos_web::snapshot::Probe> {
        self.w1
            .probes()
            .into_iter()
            .map(|p| {
                let (celsius, fault) = match p.reading {
                    Some(Ok(c)) => (Some(c.get()), None),
                    Some(Err(f)) => (None, Some(format!("{f:?}"))),
                    None => (None, None),
                };
                costos_web::snapshot::Probe {
                    rom: p.rom,
                    slot: p.slot,
                    celsius,
                    fault,
                    verdict: p.check.as_ref().map(|c| c.verdict.to_string()),
                    family: p.check.as_ref().and_then(|c| c.family.map(str::to_owned)),
                    notes: p.check.map(|c| c.notes).unwrap_or_default(),
                    present: p.present,
                }
            })
            .collect()
    }

    fn problems(&self) -> Vec<String> {
        let now = Instant::now();
        let mut out = Vec::new();
        if let Some(why) = &self.tripped {
            out.push(format!(
                "Pump output switched off by CoSTOS: {why}. The watchdog holds the pump \
                 signal at 0 V, so no solar heat until it is fixed. Check the board \
                 (HAT-development 10), then restart CoSTOS (docker restart costos): it tests \
                 again and trips again within seconds if the fault is still there."
            ));
        }
        // Tripped, the watchdog is off on purpose: no "off while running"
        // or "not tested" banner on top.
        let tripped = self.tripped.is_some();
        out.extend(watchdog_problems(
            self.selftest.as_ref(),
            self.selftest_when,
            self.wd_off_since
                .filter(|_| !tripped)
                .map(|t| now.saturating_duration_since(t)),
            (self.retest && !tripped).then(|| now.saturating_duration_since(self.last_test)),
        ));
        out
    }

    #[allow(clippy::cast_precision_loss)]
    fn health(&self) -> Vec<(&'static str, f64)> {
        let b = |x: bool| if x { 1.0 } else { 0.0 };
        let mut v = Vec::with_capacity(32);
        // Watchdog.
        if let Some(t) = &self.selftest {
            v.push((
                "watchdog_selftest_ok",
                b(t.as_ref().is_ok_and(|r| r.in_range)),
            ));
            if let Ok(r) = t {
                v.push(("watchdog_timeout_seconds", r.timeout.as_secs_f64()));
            }
        }
        // Tests so far (the start's and the nightly ones) and how old the
        // last one is: an age far above a day means the re-test never
        // finds a quiet moment.
        v.push(("watchdog_selftests_total", self.tests as f64));
        v.push((
            "watchdog_selftest_age_seconds",
            self.last_test.elapsed().as_secs_f64(),
        ));
        v.push(("watchdog_retest_running", b(self.recheck.running())));
        // 1 once the outputs are switched off for good (the trip).
        v.push(("pwm_trip", b(self.tripped.is_some())));
        v.push(("heartbeat_beating", b(self.hb.beating())));
        // Whether the outputs are enabled now (GPIO 20). Expected: 1 while
        // driving, 0 in HAT + shadow.
        if let Some(on) = self.wd_on {
            v.push(("watchdog_on", b(on)));
        }
        // S1 (only when the HAT measures it).
        if let Some(s1) = &self.s1 {
            let s = s1.stats();
            if let Some(o) = s.ohms {
                v.push(("s1_ohms", o));
            }
            if let Some(x) = s.v_sat {
                v.push(("s1_vsat", x));
            }
            v.push(("s1_rejected_share", s.rejected_share()));
            v.push(("s1_failed_windows_total", s.failed as f64));
            v.push(("s1_selftest_failures_total", s.selftest_failures as f64));
        }
        // 1-Wire.
        for (slot, st) in self.w1.stats() {
            let name = usize::from(slot)
                .checked_sub(2)
                .and_then(|i| FAULT_SERIES.get(i));
            if let Some(n) = name {
                v.push((n, st.faults as f64));
            }
        }
        // Pump output.
        if let Some(c) = &self.pwm_last {
            v.push(("pwm_readback_ok", b(c.ok)));
            if let Some(m) = c.measured {
                v.push(("pwm_readback_percent", m * 100.0));
            }
        }
        v.push(("pwm_mismatches_total", self.pwm_mismatches as f64));
        v.push(("pwm_errors_total", self.pwm_errors as f64));
        if let Some(r) = &self.reference {
            v.extend(r.health());
        }
        v
    }
}

impl Hat {
    /// [`Backend::apply`] at a given instant (tests move it forward to
    /// make the re-test due; `Instant` can't go back before the boot).
    fn apply_at(&mut self, duty: Duty, now: Instant) {
        if !self.drive {
            return;
        }
        if self.tripped.is_some() {
            // Tripped: 0 % and no heartbeat, whatever the control asks;
            // no tests, no readback checks (the watchdog holds it off).
            if self.pump.duty() != Duty::OFF
                && let Err(e) = self.pump.apply(Duty::OFF)
            {
                log_err!("PWM: {e}");
            }
            return;
        }
        // The control wants the pump during a re-test: give the test up
        // at once; the watchdog is back on about 4–5 s later (rev B).
        if self.recheck.running() && duty != Duty::OFF {
            self.recheck.abort(&self.hb);
            self.settle_until = now.checked_add(RETEST_SETTLE);
            log_notice!("watchdog: nightly test given up, the pump is needed");
        }
        if duty == Duty::OFF {
            self.pump_off_since.get_or_insert(now);
        } else {
            self.pump_off_since = None;
        }
        if duty == self.pump.duty() {
            self.steady = self.steady.saturating_add(1);
        } else {
            self.steady = 0;
        }
        match self.pump.apply(duty) {
            // The cycle got all the way to the output: keep the watchdog
            // fed. A failed write starves it (off within 6-15 s). During a
            // re-test the heartbeat is paused regardless.
            Ok(()) => self.hb.cycle_ok(),
            Err(e) => {
                self.pwm_errors = self.pwm_errors.saturating_add(1);
                log_err!("PWM: {e}");
            }
        }
        self.step_retest(now);
        // The readback "off" while driving, outside a test and its settle
        // time: the pump can't run (a banner after 20 s).
        let settling_now = self.settle_until.is_some_and(|t| now < t);
        if self.wd_on == Some(false) && !self.recheck.running() && !settling_now {
            self.wd_off_since.get_or_insert(now);
        } else {
            self.wd_off_since = None;
        }
        let settling = self.settle_until.is_some_and(|t| now < t);
        if !self.recheck.running() && !settling {
            self.check_pwm();
        }
    }

    /// The nightly re-test: one step of a running test, or a new one when
    /// it is due. Runs after the PWM write, with the readback `read` took
    /// at the start of this second.
    fn step_retest(&mut self, now: Instant) {
        if let RecheckStep::Done(r) = self.recheck.step(&self.hb, now, self.wd_on) {
            log_selftest("nightly test", &r);
            if let Err(e) = &r {
                self.trip(format!("the nightly watchdog test failed ({e:?})"));
            }
            self.selftest = Some(r);
            self.selftest_when = "last night";
            self.last_test = now;
            self.tests = self.tests.saturating_add(1);
            return;
        }
        if !self.retest || self.recheck.running() || self.wd_on != Some(true) {
            return;
        }
        let since = now.saturating_duration_since(self.last_test);
        let off_for = self
            .pump_off_since
            .map(|t| now.saturating_duration_since(t));
        if retest_due(since, off_for, self.tod) {
            eprintln!("watchdog: nightly test (about 10-20 s, the pump stays at 0 %)...");
            self.recheck.begin(&self.hb, now);
        }
    }

    /// Whether the watchdog's readback says "on" now.
    fn watchdog_on(&mut self) -> Option<bool> {
        self.wd_readback.get().ok().map(|high| !high)
    }
}

impl Drop for Hat {
    fn drop(&mut self) {
        // Pump off at once; the heartbeat stops when `hb` is dropped right
        // after, so the watchdog switches off as well.
        let _ = self.pump.apply(Duty::OFF);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn map_from_the_settings_or_the_cli() {
        let settings: BTreeMap<u8, String> = [
            (2, "28-0123456789ab".to_owned()),
            (9, "28-0123456789ac".to_owned()),
        ]
        .into();
        let m = onewire_map(None, &settings).unwrap();
        assert_eq!(m.get(&2).map(String::as_str), Some("28-0123456789ab"));
        assert_eq!(m.len(), 2);
        // The command line wins (bring-up, until W4), and is checked.
        let m = onewire_map(Some("S2=28-aaaaaaaaaaaa"), &settings).unwrap();
        assert_eq!(m.len(), 1);
        assert!(onewire_map(Some("S1=28-aaaaaaaaaaaa"), &settings).is_err());
        // Without S2 the daemon still starts (the pump stays off until a
        // probe is assigned), so the sensors page can be used.
        assert!(onewire_map(None, &BTreeMap::new()).unwrap().is_empty());
    }

    /// The watchdog banners: one per failure, the drift, "off while
    /// running" after 20 s, "not tested" after 3 days; none when fine.
    #[test]
    fn watchdog_banners() {
        let s = Duration::from_secs;
        let ok = |t: u64, in_range| SelfTestReport {
            came_on_after: s(2),
            timeout: s(t),
            in_range,
        };
        assert!(
            watchdog_problems(Some(&Ok(ok(9, true))), "at the start", None, Some(s(3600)))
                .is_empty()
        );
        assert!(watchdog_problems(None, "at the start", Some(s(19)), None).is_empty());
        for (e, word) in [
            (SelfTestError::NeverOff, "JP1"),
            (SelfTestError::NeverOn, "can't run"),
            (SelfTestError::NotBackOn, "can't run"),
            (SelfTestError::Readback, "GPIO 20"),
        ] {
            let p = watchdog_problems(Some(&Err(e)), "last night", None, None);
            assert_eq!(p.len(), 1);
            assert!(p[0].contains(word) && p[0].contains("last night"), "{p:?}");
        }
        let p = watchdog_problems(Some(&Ok(ok(25, false))), "last night", None, None);
        assert!(p[0].contains("25 s") && p[0].contains("R49"), "{p:?}");
        let p = watchdog_problems(None, "at the start", Some(s(20)), Some(s(72 * 3600)));
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].contains("Watchdog off for") && p[1].contains("not tested for"));
    }

    /// The trip: Q4 shorted (the terminal high while the watchdog is on)
    /// is seen at 0 % within 5 s, the heartbeat stops for good, the
    /// watchdog switches off, the banner says why; the control can't
    /// start the pump again.
    #[test]
    fn trip_on_high_at_zero() {
        let mut hat = Hat::start(
            &HatOptions {
                kind: HatKind::Sim,
                onewire: BTreeMap::new(),
                pwm_hz: 500,
                drive: true,
                watchdog_test: false,
            },
            None,
            jiff::tz::TimeZone::UTC,
        )
        .unwrap();
        // Normal at 0 % for 6 s: the watchdog comes on (4.4 s), no trip.
        for _ in 0..60 {
            hat.wd_on = hat.watchdog_on();
            hat.apply(Duty::OFF);
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(hat.watchdog_on(), Some(true));
        assert!(hat.tripped.is_none());
        // Q4 shorts.
        hat._sim
            .as_ref()
            .unwrap()
            .set_pwm_fault(costos_hal::sim::PwmFault::HighWhileWatchdogOn);
        for _ in 0..(TRIP_HIGH_AT_ZERO + 2) {
            hat.wd_on = hat.watchdog_on();
            hat.apply(Duty::OFF);
        }
        let why = hat.tripped.clone().expect("tripped");
        assert!(why.contains("0 %"), "{why}");
        assert!(hat.problems()[0].contains("switched off by CoSTOS"));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!hat.hb.beating(), "heartbeat stopped for good");
        // The control asks for the pump: nothing changes.
        hat.apply(Duty::new(60).unwrap());
        assert_eq!(hat.pump.duty(), Duty::OFF);
        assert!(hat.health().contains(&("pwm_trip", 1.0)));
    }

    /// Q4 shorted from the start: caught by the readback right after the
    /// self-test, before the control loop's first second; the control is
    /// held at 0 % from then on (`output_off`).
    #[test]
    fn trip_right_after_the_self_test() {
        let hat = Hat::start_with(
            &HatOptions {
                kind: HatKind::Sim,
                onewire: BTreeMap::new(),
                pwm_hz: 500,
                drive: true,
                watchdog_test: true,
            },
            None,
            jiff::tz::TimeZone::UTC,
            costos_hal::sim::PwmFault::HighWhileWatchdogOn,
        )
        .unwrap();
        let why = hat.tripped.clone().expect("tripped at the start");
        assert!(why.contains("right after"), "{why}");
        assert!(hat.output_off());
    }

    /// A readback that never matches trips after 10 s; a healthy board at
    /// 40 % doesn't.
    #[test]
    fn trip_on_no_match() {
        let mut hat = Hat::start(
            &HatOptions {
                kind: HatKind::Sim,
                onewire: BTreeMap::new(),
                pwm_hz: 500,
                drive: true,
                watchdog_test: false,
            },
            None,
            jiff::tz::TimeZone::UTC,
        )
        .unwrap();
        for _ in 0..60 {
            hat.wd_on = hat.watchdog_on();
            hat.apply(Duty::new(40).unwrap());
            std::thread::sleep(Duration::from_millis(100));
        }
        for _ in 0..15 {
            hat.wd_on = hat.watchdog_on();
            hat.apply(Duty::new(40).unwrap());
        }
        assert!(hat.tripped.is_none(), "healthy: {:?}", hat.tripped);
        // Q6 shorts: the terminal is high at 40 % (measured 100 %).
        hat._sim
            .as_ref()
            .unwrap()
            .set_pwm_fault(costos_hal::sim::PwmFault::HighAlways);
        for _ in 0..(TRIP_NO_MATCH - 1) {
            hat.apply(Duty::new(40).unwrap());
        }
        assert!(hat.tripped.is_none(), "not before 10 s");
        hat.apply(Duty::new(40).unwrap());
        assert!(hat.tripped.as_ref().is_some_and(|w| w.contains("matched")));
    }

    /// When the nightly re-test is due.
    #[test]
    fn retest_schedule() {
        let h = |n: u64| Duration::from_secs(n * 3600);
        let m = |n: u64| Duration::from_secs(n * 60);
        let three = 3 * 3600;
        let noon = 12 * 3600;
        // The normal case: 03:00, pump off for 10 min, last test 21 h ago.
        assert!(retest_due(h(21), Some(m(10)), three));
        // Not yet: pump off for 9 minutes, or running.
        assert!(!retest_due(h(21), Some(m(9)), three));
        assert!(!retest_due(h(21), None, three));
        // Not twice a night.
        assert!(!retest_due(h(1), Some(m(60)), three));
        // Outside the window: wait for the night...
        assert!(!retest_due(h(30), Some(m(60)), noon));
        assert!(!retest_due(h(30), Some(m(60)), 5 * 3600));
        assert!(retest_due(h(30), Some(m(60)), 2 * 3600));
        // ...unless it is overdue (clock wrong, pump always running).
        assert!(retest_due(h(48), Some(m(10)), noon));
    }

    /// A running re-test on the simulated HAT is given up as soon as the
    /// pump is needed, and the outputs come back.
    #[test]
    fn retest_gives_way_to_the_pump() {
        let mut hat = Hat::start(
            &HatOptions {
                kind: HatKind::Sim,
                onewire: BTreeMap::new(),
                pwm_hz: 500,
                drive: true,
                watchdog_test: true,
            },
            None,
            jiff::tz::TimeZone::UTC,
        )
        .unwrap();
        assert!(
            hat.selftest.as_ref().is_some_and(|r| r.is_ok()),
            "{:?}",
            hat.selftest
        );
        assert_eq!(hat.tests, 1);
        // Make it due: the pump off from now, and "now" 49 h later.
        let start = Instant::now();
        let later = || Instant::now() + Duration::from_secs(49 * 3600);
        hat.pump_off_since = Some(start);
        hat.wd_on = hat.watchdog_on();
        hat.apply_at(Duty::OFF, later());
        assert!(hat.recheck.running(), "began");
        // The control wants the pump: given up, heartbeat back.
        hat.apply_at(Duty::new(40).unwrap(), later());
        assert!(!hat.recheck.running());
        for _ in 0..60 {
            hat.wd_on = hat.watchdog_on();
            hat.apply_at(Duty::new(40).unwrap(), later());
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(hat.watchdog_on(), Some(true));
        assert_eq!(hat.tests, 1, "a given-up test doesn't count");
    }

    /// A whole nightly test on the simulated HAT (its watchdog switches
    /// off 7.3 s after the last heartbeat, like rev B): the
    /// control "seconds" come every 200 ms, the pump stays off, and the
    /// test ends with a timeout in range and the outputs back on. Takes
    /// about 15 s plus the start's self-test.
    #[test]
    fn nightly_test_on_the_simulated_hat() {
        let mut hat = Hat::start(
            &HatOptions {
                kind: HatKind::Sim,
                onewire: BTreeMap::new(),
                pwm_hz: 500,
                drive: true,
                watchdog_test: true,
            },
            None,
            jiff::tz::TimeZone::UTC,
        )
        .unwrap();
        assert_eq!(hat.tests, 1, "the start's test");
        let start = Instant::now();
        let later = || Instant::now() + Duration::from_secs(49 * 3600);
        hat.pump_off_since = Some(start);
        let mut began = false;
        while start.elapsed() < Duration::from_secs(30) && hat.tests < 2 {
            let _ = hat.read();
            hat.apply_at(Duty::OFF, later());
            began |= hat.recheck.running();
            std::thread::sleep(Duration::from_millis(200));
        }
        assert!(began && hat.tests == 2, "finished within 30 s");
        let rep = hat.selftest.unwrap().unwrap();
        assert!(rep.in_range, "{rep:?}");
        assert!((6.0..=9.0).contains(&rep.timeout.as_secs_f64()), "{rep:?}");
        assert_eq!(hat.watchdog_on(), Some(true), "back on");
        // Not again right away: the last test is now.
        let _ = hat.read();
        hat.apply_at(Duty::OFF, later());
        assert!(!hat.recheck.running());
    }

    /// The simulated HAT end to end: sensors arrive, the pump is driven
    /// and the watchdog follows the cycles.
    #[test]
    fn simulated_hat_end_to_end() {
        let mut hat = Hat::start(
            &HatOptions {
                kind: HatKind::Sim,
                onewire: BTreeMap::new(),
                pwm_hz: 500,
                drive: true,
                watchdog_test: false,
            },
            None,
            jiff::tz::TimeZone::UTC,
        )
        .unwrap();
        // `start` waited for the first readings: valid at once.
        let r = hat.read();
        let s1 = r.collector.unwrap().get();
        assert!((s1 - 25.7).abs() < 0.5, "S1 {s1}");
        assert!((r.store_bottom.unwrap().get() - 45.0).abs() < 0.01);
        assert!(r.flow.is_some() && r.ret.is_some());
        assert!(hat.extra().iter().all(|x| matches!(x, Some(Ok(_)))));
        // Drive for 6 s: the heartbeat starts, the watchdog comes on after
        // 4.4 s (rev B), the readback then matches.
        for _ in 0..60 {
            hat.apply(Duty::new(40).unwrap());
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(hat.watchdog_on(), Some(true));
        assert!(hat.pwm_last.is_some_and(|c| c.ok), "{:?}", hat.pwm_last);
        // S9 cold water among the extra sensors (slot index 3).
        let e = hat.extra();
        assert!(
            matches!(e[3], Some(Ok(c)) if (c.get() - 12.0).abs() < 1e-4),
            "{e:?}"
        );
        assert!(hat.status().contains("(sim)"));
    }

    /// HAT + shadow against a tiny vbus2influx: S1 and the decision from
    /// the BX, S2 from the HAT, the BX's open input 9 not passed through,
    /// nothing driven.
    #[test]
    fn hat_with_shadow() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload = format!(
            r#"{{"time":"{}","temperature_01":61.5,"temperature_02":40.0,"temperature_09":999.9,"temperature_11":20.5,"relay_01":100,"PWM_0_10V_A":55}}"#,
            jiff::Timestamp::now()
        );
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0_u8; 1024];
            let _ = s.read(&mut buf).unwrap();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            s.write_all(resp.as_bytes()).unwrap();
        });
        let reference = Vbus2Influx::new(
            format!("http://{addr}/"),
            crate::vbus::DEFAULT_MAP,
            crate::vbus::DEFAULT_EXTRA,
            Duration::from_secs(60),
            jiff::tz::TimeZone::UTC,
        );
        let mut hat = Hat::start(
            &HatOptions {
                kind: HatKind::Sim,
                onewire: BTreeMap::new(),
                pwm_hz: 500,
                drive: false,
                watchdog_test: false,
            },
            Some(reference),
            jiff::tz::TimeZone::UTC,
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        let r = hat.read();
        server.join().unwrap();
        assert!(
            (r.collector.unwrap().get() - 61.5).abs() < 1e-4,
            "the BX's S1"
        );
        assert!(
            (r.store_bottom.unwrap().get() - 45.0).abs() < 0.01,
            "the HAT's S2"
        );
        assert_eq!(
            hat.reference(),
            Some(Reference {
                pump_on: true,
                speed_percent: 55
            })
        );
        let names: Vec<&str> = hat.passthrough().iter().map(|(k, _)| k.as_str()).collect();
        assert!(names.contains(&"temperature_11") && !names.contains(&"temperature_09"));
        // Nothing driven, no heartbeat: the watchdog stays off.
        hat.apply(Duty::new(40).unwrap());
        assert_eq!(hat._sim.as_ref().unwrap().pwm().1, Duty::OFF);
        assert_eq!(hat.watchdog_on(), Some(false));
        assert!(hat.status().contains("S1 from the BX"));
    }
}
