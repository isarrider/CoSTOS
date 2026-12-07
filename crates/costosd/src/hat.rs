//! The HAT backend (`--hat`, `--hat-sim`): CoSTOS's own sensors and pump
//! output, through `costos-hal` (ARCHITECTURE 10.1 M4).
//!
//! | Part | From | Into the control |
//! |---|---|---|
//! | S1 collector | Pt1000 front end (ramp + comparator, references every few seconds) | `collector` |
//! | S2 store bottom | 1-Wire bus A | `store_bottom` (required) |
//! | S3–S5 | 1-Wire bus A | `store_top`, `flow`, `ret` (each optional) |
//! | S6–S8 | 1-Wire bus B | measured only: web interface, metrics |
//! | S9, S10 cold/hot water | 1-Wire bus B | measured only: metrics `costos_temperature_09` / `_10` (the names SW14 plans) |
//! | Pump 1 | hardware PWM, GPIO 18 (500 Hz) | the duty |
//! | Watchdog | heartbeat GPIO 24, readback GPIO 20 | heartbeat only while cycles succeed |
//!
//! **Two ways to run it:**
//!
//! | Mode | Flag | Pump | Heartbeat | Counters/alarms file | Use |
//! |---|---|---|---|---|---|
//! | HAT drives | `--hat` | driven | while the control loop runs | `counters.json` | after the changeover (BX disconnected from the pump) |
//! | HAT + shadow | `--hat --shadow URL` | **not driven** (0 %) | stopped after the self-test: outputs off | `counters-shadow.json` | own sensors, the BX's decision as reference (vbus2influx), before the changeover |
//!
//! `--hat-sim` is the same with a simulated HAT (S1 at 1100 Ω, fixed 1-Wire
//! values): it tests the whole path from the GPIO layer up, on any machine.
//!
//! **The 1-Wire map** (which ROM ID is S2…S10) comes from `--onewire
//! S2=28-…,S3=…` or the state directory's `hat.json`:
//!
//! ```json
//! { "onewire": { "S2": "28-0123456789ab", "S3": "28-…" } }
//! ```
//!
//! `costos-bringup onewire` lists the ROM IDs found on the buses.
//!
//! **Watchdog self-test** at the start (about 2 + 5…14 + 2 s): measures the
//! real timeout; a failed or out-of-range test is logged and reported in
//! the metrics (`costos_watchdog_selftest_ok 0`). The daemon still runs:
//! without a working watchdog the pump either can't run at all (it never
//! switches on) or runs unprotected by the hardware (never off), and the
//! alarm makes either visible.
//!
//! **Stopping** (SIGTERM, an error): the backend is dropped, the PWM set to
//! 0 % and the heartbeat line left low, so the watchdog switches the
//! outputs off within 5–14 s even if the PWM write failed.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use costos_core::{Duty, Reading, SensorFault};
use costos_cycle::Readings;
use costos_hal::io::{HatLines, Input, Output};
use costos_hal::onewire::{self, OneWireConfig, OneWireReader, Slot};
use costos_hal::pump::{Pump, PwmCheck};
use costos_hal::s1::{S1, S1Config};
use costos_hal::sim::{SimHat, SimParams, SimSensor};
use costos_hal::watchdog::{
    self, Heartbeat, HeartbeatConfig, SelfTestConfig, SelfTestError, SelfTestReport,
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

/// Consecutive PWM readback mismatches before it is logged.
const PWM_MISMATCH_LOG: u32 = 5;

/// The 1-Wire map: `--onewire` if given, else `hat.json` in the state
/// directory. S2 must be in it (the control can't run without the store
/// bottom).
pub fn load_map(state_dir: &Path, cli: Option<&str>) -> Result<BTreeMap<Slot, String>, String> {
    let text = if let Some(t) = cli {
        t.to_owned()
    } else {
        let path = state_dir.join("hat.json");
        let body = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "{}: {e} (give the 1-Wire map with --onewire S2=28-…,S3=… or in that file; \
                 `costos-bringup onewire` lists the sensors)",
                path.display()
            )
        })?;
        map_from_json(&body).map_err(|e| format!("{}: {e}", path.display()))?
    };
    let map = onewire::parse_map(&text)?;
    if !map.contains_key(&2) {
        return Err("the 1-Wire map has no S2 (store bottom); the control needs it".into());
    }
    Ok(map)
}

/// `{"onewire": {"S2": "28-…"}}` → `S2=28-…`.
fn map_from_json(body: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let obj = v
        .get("onewire")
        .and_then(serde_json::Value::as_object)
        .ok_or("no \"onewire\" object")?;
    let mut parts = Vec::new();
    for (slot, rom) in obj {
        let rom = rom
            .as_str()
            .ok_or_else(|| format!("{slot}: the ROM ID must be a string"))?;
        parts.push(format!("{slot}={rom}"));
    }
    Ok(parts.join(","))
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
    s1: S1,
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
    /// The last readback check, and since when the duty is unchanged.
    pwm_last: Option<PwmCheck>,
    steady: u32,
    pwm_mismatch_run: u32,
    pwm_mismatches: u64,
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
        let s1 = S1::start(s1, S1Config::REV_B).map_err(err("S1"))?;
        eprintln!(
            "HAT: 1-Wire map {}",
            map.iter()
                .map(|(s, r)| format!("S{s}={r}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let w1 = OneWireReader::start(onewire, map, OneWireConfig::HAT).map_err(err("1-Wire"))?;

        let selftest = o.watchdog_test.then(|| {
            eprintln!("watchdog self-test (about 10-20 s, the PWM stays at 0 %)...");
            let r = watchdog::self_test(&hb, wd_readback.as_mut(), SelfTestConfig::HAT);
            match &r {
                Ok(rep) if rep.in_range => eprintln!(
                    "watchdog: ok, on after {:.1} s, off {:.1} s after the last heartbeat",
                    rep.came_on_after.as_secs_f64(),
                    rep.timeout.as_secs_f64()
                ),
                Ok(rep) => eprintln!(
                    "watchdog: ALARM, timeout {:.1} s outside 3-20 s (drain resistor, \
                     capacitor? HAT-1wire 4.6)",
                    rep.timeout.as_secs_f64()
                ),
                Err(e) => eprintln!("watchdog: ALARM, self-test failed: {e:?}"),
            }
            r
        });
        if !o.drive {
            // Shadow: nothing is driven; without a heartbeat the watchdog
            // holds the pump terminal at 0 V as well.
            hb.pause(true);
        }
        Ok(Self {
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
            pwm_last: None,
            steady: 0,
            pwm_mismatch_run: 0,
            pwm_mismatches: 0,
            pwm_errors: 0,
            _sim: sim,
            kind: o.kind,
        })
    }

    /// The readback check, once the duty has been unchanged for a second
    /// (the hardware PWM takes the new value at the next period).
    fn check_pwm(&mut self) {
        if self.steady < 1 {
            return;
        }
        match self.pump.check() {
            Ok(c) => {
                if c.ok {
                    self.pwm_mismatch_run = 0;
                } else {
                    self.pwm_mismatches = self.pwm_mismatches.saturating_add(1);
                    self.pwm_mismatch_run = self.pwm_mismatch_run.saturating_add(1);
                    if self.pwm_mismatch_run == PWM_MISMATCH_LOG {
                        eprintln!(
                            "PWM readback: commanded {} %, measured {:?} for {} s \
                             (driver chain, voltage doubler or watchdog? HAT-1wire 4.1)",
                            c.commanded.percent(),
                            c.measured.map(|m| (m * 1000.0).round() / 10.0),
                            PWM_MISMATCH_LOG
                        );
                    }
                }
                self.pwm_last = Some(c);
            }
            Err(e) => {
                self.pwm_errors = self.pwm_errors.saturating_add(1);
                eprintln!("PWM readback: {e}");
            }
        }
    }
}

impl Backend for Hat {
    fn tick(&mut self) -> Tick {
        self.clock.tick()
    }

    fn read(&mut self) -> Readings {
        if let Some(v) = self.reference.as_mut() {
            // Only for the BX's decision and passthrough: CoSTOS uses its
            // own sensors.
            let _ = v.read();
            // The BX's inputs 9 and 10 are open (999.9); S9/S10 come from
            // the HAT under the same series names (SW14).
            self.passthrough = v
                .passthrough()
                .iter()
                .filter(|(k, _)| k != "temperature_09" && k != "temperature_10")
                .cloned()
                .collect();
        }
        self.wd_on = self.watchdog_on();
        Readings {
            collector: self.s1.reading(),
            store_bottom: self.w1.reading(2).unwrap_or(Err(SensorFault::Missing)),
            store_top: self.w1.reading(3),
            flow: self.w1.reading(4),
            ret: self.w1.reading(5),
        }
    }

    fn apply(&mut self, duty: Duty) {
        if !self.drive {
            return;
        }
        if duty == self.pump.duty() {
            self.steady = self.steady.saturating_add(1);
        } else {
            self.steady = 0;
        }
        match self.pump.apply(duty) {
            // The cycle got all the way to the output: keep the watchdog
            // fed. A failed write starves it (off within 6-15 s).
            Ok(()) => self.hb.cycle_ok(),
            Err(e) => {
                self.pwm_errors = self.pwm_errors.saturating_add(1);
                eprintln!("PWM: {e}");
            }
        }
        self.check_pwm();
    }

    fn status(&self) -> String {
        let s = self.s1.stats();
        let (rounds, bulk) = self.w1.rounds();
        format!(
            "HAT{}: S1 {} (v_sat {}, {:.1} % rejected), 1-Wire {} rounds{}, watchdog {}, pump {}",
            if self.kind == HatKind::Sim {
                " (sim)"
            } else {
                ""
            },
            s.ohms.map_or_else(|| "-".into(), |o| format!("{o:.1} Ω")),
            s.v_sat.map_or_else(|| "-".into(), |v| format!("{v:.4}")),
            s.rejected_share() * 100.0,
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

    fn extra(&self) -> [Option<Reading>; 3] {
        [self.w1.reading(6), self.w1.reading(7), self.w1.reading(8)]
    }

    fn passthrough(&self) -> &[(String, f64)] {
        &self.passthrough
    }

    fn lateness(&self) -> Option<Duration> {
        Some(self.clock.lateness())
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
        v.push(("heartbeat_beating", b(self.hb.beating())));
        // Whether the outputs are enabled now (GPIO 20). Expected: 1 while
        // driving, 0 in HAT + shadow.
        if let Some(on) = self.wd_on {
            v.push(("watchdog_on", b(on)));
        }
        // S1.
        let s = self.s1.stats();
        if let Some(o) = s.ohms {
            v.push(("s1_ohms", o));
        }
        if let Some(x) = s.v_sat {
            v.push(("s1_vsat", x));
        }
        v.push(("s1_rejected_share", s.rejected_share()));
        v.push(("s1_failed_windows_total", s.failed as f64));
        v.push(("s1_selftest_failures_total", s.selftest_failures as f64));
        // 1-Wire.
        for (slot, st) in self.w1.stats() {
            let name = usize::from(slot)
                .checked_sub(2)
                .and_then(|i| FAULT_SERIES.get(i));
            if let Some(n) = name {
                v.push((n, st.faults as f64));
            }
        }
        for (slot, name) in [(9, "temperature_09"), (10, "temperature_10")] {
            if let Some(Ok(c)) = self.w1.reading(slot) {
                v.push((name, f64::from(c.get())));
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
    fn map_from_the_cli_or_the_file() {
        let dir = std::env::temp_dir().join(format!("costosd-hat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The file is missing: the error says how to give the map.
        assert!(load_map(&dir, None).unwrap_err().contains("--onewire"));
        std::fs::write(
            dir.join("hat.json"),
            r#"{"onewire": {"S2": "28-0123456789ab", "S9": "28-0123456789ac"}}"#,
        )
        .unwrap();
        let m = load_map(&dir, None).unwrap();
        assert_eq!(m.get(&2).map(String::as_str), Some("28-0123456789ab"));
        assert_eq!(m.len(), 2);
        // The command line wins.
        let m = load_map(&dir, Some("S2=28-aaaaaaaaaaaa")).unwrap();
        assert_eq!(m.len(), 1);
        // Without S2 the control can't run.
        assert!(load_map(&dir, Some("S3=28-aaaaaaaaaaaa")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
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
        // Let both readers finish a round (S1: refs + a sensor window ≈ 1.6 s;
        // 1-Wire: one conversion).
        std::thread::sleep(Duration::from_millis(2500));
        let r = hat.read();
        let s1 = r.collector.unwrap().get();
        assert!((s1 - 25.7).abs() < 0.5, "S1 {s1}");
        assert!((r.store_bottom.unwrap().get() - 45.0).abs() < 0.01);
        assert!(r.flow.is_some() && r.ret.is_some());
        assert!(hat.extra().iter().all(|x| matches!(x, Some(Ok(_)))));
        // Drive for 3 s: the heartbeat starts, the watchdog comes on after
        // 2 s, the readback then matches.
        for _ in 0..30 {
            hat.apply(Duty::new(40).unwrap());
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(hat.watchdog_on(), Some(true));
        assert!(hat.pwm_last.is_some_and(|c| c.ok), "{:?}", hat.pwm_last);
        let h = hat.health();
        assert!(
            h.iter()
                .any(|&(n, x)| n == "temperature_09" && (x - 12.0).abs() < 1e-6)
        );
        assert!(hat.status().contains("(sim)"));
    }
}
