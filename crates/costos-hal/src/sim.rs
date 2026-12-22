//! A simulated HAT: the same [`HatLines`] as the real board, driven by
//! models instead of pins.
//!
//! Used by the tests of everything above [`crate::io`], by
//! `costos-bringup --sim` (the bench test can be rehearsed before the
//! boards arrive), and for development without a HAT.
//!
//! | Part | Model |
//! |---|---|
//! | S1 front end | `costos-pt1000`'s exact ramp model with the board's values (Rev D network, 4 × 1.00 kΩ top, 50 Ω in series with the sensor, 1.0/1.5/2.0 kΩ references), a saturation voltage of 0.035 (slightly off nominal on purpose, so the three-reference calibration has something to find), and the edges of its 72 Hz output with Gaussian interrupt jitter and occasional late interrupts. The select lines decide what sits in the divider: exactly one → that resistor; none or several → open (comparator stuck high), as on the board. A sensor of 0 Ω or ∞ gives a stuck output, low or high |
//! | Watchdog | On once the heartbeat has toggled for `wd_on_after` without a gap longer than `wd_off_after`; off again `wd_off_after` after the last toggle. The readback is low while on, as on the board |
//! | PWM | Remembers frequency and duty. The readback shows the PWM only while the watchdog is on (the board's chain is gated by it); otherwise it stays low |
//! | 1-Wire | A table ROM ID → value, missing, I/O error, or "85.0 °C once after power-up" |
//! | Relay | Remembers its state |
//!
//! `realtime: false` makes edge captures return at once (tests); with
//! `true` they take the window's time, like the hardware.

use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use costos_core::Duty;
use costos_pt1000::edges::{Edge, synth};
use costos_pt1000::ramp::{Divider, Ramp, RampNetwork};

use crate::io::{
    Capture, EdgeInput, HatLines, Input, OneWire, OneWireError, Output, PwmOut, S1Lines,
};

/// Settings of the simulation.
#[derive(Clone, Debug)]
pub struct SimParams {
    /// Resistance of the S1 sensor, Ω (1100 Ω ≈ 25.7 °C; `f64::INFINITY`
    /// = open, 0 = short).
    pub s1_ohms: f64,
    /// Interrupt jitter σ, s (the Pi 5's real value is what the bench test
    /// measures; 20 µs is the planning value of ARCHITECTURE 5.1).
    pub jitter_s: f64,
    /// Probability of a late interrupt per edge (0.2–2 ms extra).
    pub late_p: f64,
    /// The ramp network.
    pub network: RampNetwork,
    /// The comparator's saturation voltage, fraction of the rail.
    pub v_sat: f64,
    /// The divider.
    pub divider: Divider,
    /// The ramp's period, s (72 Hz).
    pub period_s: f64,
    /// Captures take real time.
    pub realtime: bool,
    /// Heartbeat time until the watchdog switches on.
    pub wd_on_after: Duration,
    /// Time without a heartbeat until it switches off.
    pub wd_off_after: Duration,
    /// Seed of the noise (repeatable runs).
    pub seed: u64,
}

impl Default for SimParams {
    fn default() -> Self {
        Self {
            s1_ohms: 1100.0,
            jitter_s: 20e-6,
            late_p: 0.01,
            network: RampNetwork::REV_D,
            v_sat: 0.035,
            divider: Divider::REV_D,
            period_s: 0.0138,
            realtime: true,
            // Rev B's watchdog (its real-time ngspice deck, 11 Dec 2026):
            // on 4.4 s after the heartbeat starts, off 7.3 s after it stops.
            wd_on_after: Duration::from_millis(4400),
            wd_off_after: Duration::from_millis(7300),
            seed: 1,
        }
    }
}

/// A fault in the simulated pump driver chain, for testing CoSTOS's
/// reaction (HAT-development 10, simulated in ngspice there).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PwmFault {
    /// Works.
    #[default]
    None,
    /// Q4 shorted: the terminal is high whenever the watchdog is on,
    /// whatever the PWM says (the watchdog switch Q5 still cuts it).
    HighWhileWatchdogOn,
    /// Q6 shorted: the terminal is high always, the watchdog can't stop it
    /// (until D33's switched driver supply is on the board).
    HighAlways,
}

/// A simulated 1-Wire sensor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimSensor {
    /// Reads this many m°C.
    Value(i32),
    /// Reads 85 000 m°C once (power-on value), then this.
    PowerOnThen(i32),
    /// Not on the bus.
    Missing,
    /// The kernel reports an I/O error.
    IoError,
}

/// The simulation's state, shared by all handles.
struct World {
    p: SimParams,
    start: Instant,
    selects: [bool; 4],
    noise: synth::Noise,
    hb_level: bool,
    hb_first: Option<Instant>,
    hb_last: Option<Instant>,
    pwm: (u32, Duty),
    pwm_fault: PwmFault,
    relay: bool,
    onewire: BTreeMap<String, SimSensor>,
    conversions: u64,
}

impl World {
    fn now_ns(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    fn watchdog_on(&self) -> bool {
        match (self.hb_first, self.hb_last) {
            (Some(first), Some(last)) => {
                last.elapsed() < self.p.wd_off_after && first.elapsed() >= self.p.wd_on_after
            }
            _ => false,
        }
    }

    /// The resistance in the divider for the current selects, Ω.
    fn path_ohms(&self) -> f64 {
        let on: Vec<usize> = (0..4)
            .filter(|&i| self.selects.get(i).copied().unwrap_or(false))
            .collect();
        match on.as_slice() {
            [0] => self.p.s1_ohms + self.p.divider.r_series,
            [1] => 1000.0,
            [2] => 1500.0,
            [3] => 2000.0,
            // None or several: the board's divider is then open or
            // undefined; model it as open, which the decoder must reject.
            _ => f64::INFINITY,
        }
    }
}

/// Edges of a rectangular signal with `high_fraction` over `window`,
/// shifted to start `now_ns`, or a stuck level.
fn pulses(
    high_fraction: f64,
    period_s: f64,
    window: Duration,
    jitter_s: f64,
    late_p: f64,
    noise: &mut synth::Noise,
    now_ns: u64,
) -> Capture {
    if high_fraction <= 0.002 {
        return Capture {
            edges: Vec::new(),
            level_high: false,
        };
    }
    if high_fraction >= 0.998 {
        return Capture {
            edges: Vec::new(),
            level_high: true,
        };
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let periods = (window.as_secs_f64() / period_s).floor().max(0.0) as usize;
    // `synth::edges` starts at t = 1 s; move it to now.
    let edges = synth::edges(high_fraction, period_s, periods, jitter_s, late_p, noise)
        .into_iter()
        .map(|e| Edge {
            t_ns: e.t_ns.saturating_sub(1_000_000_000).saturating_add(now_ns),
            rising: e.rising,
        })
        .collect::<Vec<_>>();
    let level_high = edges.last().is_some_and(|e| e.rising);
    Capture { edges, level_high }
}

/// The simulated HAT: knobs for the test or the bring-up rehearsal. The
/// lines themselves are in the [`HatLines`] returned by [`SimHat::new`].
#[derive(Clone)]
pub struct SimHat {
    world: Arc<Mutex<World>>,
}

fn lock(w: &Mutex<World>) -> MutexGuard<'_, World> {
    w.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SimHat {
    /// A simulated HAT and its lines.
    #[must_use]
    pub fn new(p: SimParams) -> (Self, HatLines) {
        let world = Arc::new(Mutex::new(World {
            noise: synth::Noise::new(p.seed),
            p,
            start: Instant::now(),
            selects: [false; 4],
            hb_level: false,
            hb_first: None,
            hb_last: None,
            pwm: (500, Duty::OFF),
            pwm_fault: PwmFault::None,
            relay: false,
            onewire: BTreeMap::new(),
            conversions: 0,
        }));
        let sel = |i: usize| -> Box<dyn Output> {
            Box::new(SelectLine {
                world: Arc::clone(&world),
                index: i,
            })
        };
        let lines = HatLines {
            s1: S1Lines {
                select: [sel(0), sel(1), sel(2), sel(3)],
                duty: Box::new(DutyLine {
                    world: Arc::clone(&world),
                }),
            },
            heartbeat: Box::new(HeartbeatLine {
                world: Arc::clone(&world),
            }),
            wd_readback: Box::new(WdReadback {
                world: Arc::clone(&world),
            }),
            pwm: Box::new(SimPwm {
                world: Arc::clone(&world),
            }),
            pwm_readback: Box::new(PwmReadback {
                world: Arc::clone(&world),
            }),
            relay: Box::new(RelayLine {
                world: Arc::clone(&world),
            }),
            onewire: Box::new(SimOneWire {
                world: Arc::clone(&world),
            }),
        };
        (Self { world }, lines)
    }

    /// Puts another resistance in place of the S1 sensor, Ω.
    pub fn set_s1_ohms(&self, ohms: f64) {
        lock(&self.world).p.s1_ohms = ohms;
    }

    /// Breaks the pump driver chain (see [`PwmFault`]).
    pub fn set_pwm_fault(&self, f: PwmFault) {
        lock(&self.world).pwm_fault = f;
    }

    /// Sets the interrupt jitter σ, s.
    pub fn set_jitter(&self, jitter_s: f64) {
        lock(&self.world).p.jitter_s = jitter_s;
    }

    /// Adds or changes a 1-Wire sensor.
    pub fn set_onewire(&self, rom: &str, sensor: SimSensor) {
        lock(&self.world).onewire.insert(rom.to_owned(), sensor);
    }

    /// The select lines now: sensor, 1.0, 1.5, 2.0 kΩ.
    #[must_use]
    pub fn selects(&self) -> [bool; 4] {
        lock(&self.world).selects
    }

    /// Whether the watchdog enables the outputs now.
    #[must_use]
    pub fn watchdog_on(&self) -> bool {
        lock(&self.world).watchdog_on()
    }

    /// Frequency and duty last set.
    #[must_use]
    pub fn pwm(&self) -> (u32, Duty) {
        lock(&self.world).pwm
    }

    /// The relay's state.
    #[must_use]
    pub fn relay(&self) -> bool {
        lock(&self.world).relay
    }

    /// How many bulk conversions were started.
    #[must_use]
    pub fn conversions(&self) -> u64 {
        lock(&self.world).conversions
    }
}

struct SelectLine {
    world: Arc<Mutex<World>>,
    index: usize,
}

impl Output for SelectLine {
    fn set(&mut self, high: bool) -> io::Result<()> {
        let mut w = lock(&self.world);
        if let Some(s) = w.selects.get_mut(self.index) {
            *s = high;
        }
        Ok(())
    }
}

struct DutyLine {
    world: Arc<Mutex<World>>,
}

impl EdgeInput for DutyLine {
    fn capture(&mut self, window: Duration) -> io::Result<Capture> {
        let (cap, realtime) = {
            let mut w = lock(&self.world);
            let path = w.path_ohms();
            let ramp = Ramp::new(&w.p.network, w.p.v_sat);
            let hf = if path.is_finite() {
                ramp.high_fraction(w.p.divider.sense(path))
            } else {
                1.0
            };
            let now = w.now_ns();
            let (period, jitter, late) = (w.p.period_s, w.p.jitter_s, w.p.late_p);
            let cap = pulses(hf, period, window, jitter, late, &mut w.noise, now);
            (cap, w.p.realtime)
        };
        if realtime {
            thread::sleep(window);
        }
        Ok(cap)
    }
}

struct HeartbeatLine {
    world: Arc<Mutex<World>>,
}

impl Output for HeartbeatLine {
    fn set(&mut self, high: bool) -> io::Result<()> {
        let mut w = lock(&self.world);
        if high != w.hb_level {
            // A toggle. A gap longer than the off time starts a new run.
            let now = Instant::now();
            let fresh = w.hb_last.is_none_or(|t| t.elapsed() >= w.p.wd_off_after);
            if fresh {
                w.hb_first = Some(now);
            }
            w.hb_last = Some(now);
            w.hb_level = high;
        }
        Ok(())
    }
}

struct WdReadback {
    world: Arc<Mutex<World>>,
}

impl Input for WdReadback {
    fn get(&mut self) -> io::Result<bool> {
        // Low while the watchdog is on.
        Ok(!lock(&self.world).watchdog_on())
    }
}

struct SimPwm {
    world: Arc<Mutex<World>>,
}

impl PwmOut for SimPwm {
    fn set(&mut self, freq_hz: u32, duty: Duty) -> io::Result<()> {
        if freq_hz == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "frequency 0"));
        }
        lock(&self.world).pwm = (freq_hz, duty);
        Ok(())
    }
}

struct PwmReadback {
    world: Arc<Mutex<World>>,
}

impl EdgeInput for PwmReadback {
    fn capture(&mut self, window: Duration) -> io::Result<Capture> {
        let (cap, realtime) = {
            let mut w = lock(&self.world);
            let (f, duty) = w.pwm;
            let hf = match (w.pwm_fault, w.watchdog_on()) {
                (PwmFault::HighAlways, _) | (PwmFault::HighWhileWatchdogOn, true) => 1.0,
                (_, true) => f64::from(duty.percent()) / 100.0,
                (_, false) => 0.0,
            };
            let now = w.now_ns();
            let cap = pulses(
                hf,
                1.0 / f64::from(f.max(1)),
                window,
                0.0,
                0.0,
                &mut w.noise,
                now,
            );
            (cap, w.p.realtime)
        };
        if realtime {
            thread::sleep(window);
        }
        Ok(cap)
    }
}

struct RelayLine {
    world: Arc<Mutex<World>>,
}

impl Output for RelayLine {
    fn set(&mut self, high: bool) -> io::Result<()> {
        lock(&self.world).relay = high;
        Ok(())
    }
}

struct SimOneWire {
    world: Arc<Mutex<World>>,
}

impl OneWire for SimOneWire {
    fn devices(&mut self) -> io::Result<Vec<String>> {
        Ok(lock(&self.world)
            .onewire
            .iter()
            .filter(|(_, s)| **s != SimSensor::Missing)
            .map(|(k, _)| k.clone())
            .collect())
    }

    fn start_conversion(&mut self) -> io::Result<bool> {
        let mut w = lock(&self.world);
        w.conversions = w.conversions.saturating_add(1);
        Ok(true)
    }

    fn read_millicelsius(&mut self, rom: &str) -> Result<i32, OneWireError> {
        let mut w = lock(&self.world);
        match w.onewire.get(rom).copied() {
            None | Some(SimSensor::Missing) => Err(OneWireError::Missing),
            Some(SimSensor::IoError) => Err(OneWireError::Io("CRC".into())),
            Some(SimSensor::Value(v)) => Ok(v),
            Some(SimSensor::PowerOnThen(v)) => {
                w.onewire.insert(rom.to_owned(), SimSensor::Value(v));
                Ok(85_000)
            }
        }
    }

    /// A genuine part's scratchpad for the sensor's value (`crate::ds18b20`
    /// module docs): the clone check then judges the simulated sensors by
    /// their ROM IDs alone.
    fn scratchpad(&mut self, rom: &str) -> Result<[u8; 9], OneWireError> {
        let mc = match lock(&self.world).onewire.get(rom).copied() {
            None | Some(SimSensor::Missing) => return Err(OneWireError::Missing),
            Some(SimSensor::IoError) => return Err(OneWireError::Io("CRC".into())),
            Some(SimSensor::Value(v) | SimSensor::PowerOnThen(v)) => v,
        };
        // 1/16 K steps, two's complement, little endian.
        let raw = i16::try_from(mc.saturating_mul(16) / 1000).unwrap_or(0);
        let [lsb, msb] = raw.to_le_bytes();
        // Genuine family A1: byte 6 = 0x10 minus the low nibble of byte 0.
        let r6 = 0x10_u8.wrapping_sub(lsb & 0x0F);
        let data = [lsb, msb, 0x4b, 0x46, 0x7f, 0xff, r6, 0x10];
        let mut out = [0_u8; 9];
        for (o, d) in out.iter_mut().zip(data) {
            *o = d;
        }
        if let Some(c) = out.last_mut() {
            *c = crate::ds18b20::crc8(&data);
        }
        Ok(out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use costos_pt1000::edges::{EdgeConfig, decode};

    fn fast() -> SimParams {
        SimParams {
            realtime: false,
            jitter_s: 0.0,
            late_p: 0.0,
            ..SimParams::default()
        }
    }

    /// The selects decide what the comparator sees; none selected is open.
    #[test]
    fn selects_choose_the_path() {
        let (hat, mut lines) = SimHat::new(fast());
        let w = Duration::from_millis(400);
        // Nothing selected: stuck high.
        let c = lines.s1.duty.capture(w).unwrap();
        assert!(c.edges.is_empty() && c.level_high);
        // 1.0 kΩ and 2.0 kΩ: pulses, the larger resistance higher duty.
        lines.s1.select[1].set(true).unwrap();
        let lo = decode(&lines.s1.duty.capture(w).unwrap().edges, &EdgeConfig::REV_D).unwrap();
        lines.s1.select[1].set(false).unwrap();
        lines.s1.select[3].set(true).unwrap();
        let hi = decode(&lines.s1.duty.capture(w).unwrap().edges, &EdgeConfig::REV_D).unwrap();
        assert!(hi.high_fraction > lo.high_fraction, "{lo:?} {hi:?}");
        assert_eq!(hat.selects(), [false, false, false, true]);
        // Two at once: treated as open.
        lines.s1.select[0].set(true).unwrap();
        assert!(lines.s1.duty.capture(w).unwrap().level_high);
    }

    /// A shorted sensor gives a stuck-low comparator, an open one stuck high.
    #[test]
    fn short_and_open() {
        let (hat, mut lines) = SimHat::new(fast());
        lines.s1.select[0].set(true).unwrap();
        hat.set_s1_ohms(0.0);
        let c = lines.s1.duty.capture(Duration::from_millis(300)).unwrap();
        assert!(c.edges.is_empty() && !c.level_high);
        hat.set_s1_ohms(f64::INFINITY);
        let c = lines.s1.duty.capture(Duration::from_millis(300)).unwrap();
        assert!(c.edges.is_empty() && c.level_high);
    }

    /// The watchdog: on after a run of heartbeats, off after a gap; the
    /// PWM readback follows the watchdog.
    #[test]
    fn watchdog_and_readback() {
        let (hat, mut lines) = SimHat::new(SimParams {
            wd_on_after: Duration::from_millis(60),
            wd_off_after: Duration::from_millis(80),
            ..fast()
        });
        lines.pwm.set(500, Duty::new(50).unwrap()).unwrap();
        assert!(lines.wd_readback.get().unwrap(), "off: readback high");
        let c = lines
            .pwm_readback
            .capture(Duration::from_millis(20))
            .unwrap();
        assert!(
            c.edges.is_empty() && !c.level_high,
            "no PWM without watchdog"
        );
        let mut level = false;
        for _ in 0..10 {
            level = !level;
            lines.heartbeat.set(level).unwrap();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(hat.watchdog_on());
        assert!(!lines.wd_readback.get().unwrap(), "on: readback low");
        let c = lines
            .pwm_readback
            .capture(Duration::from_millis(20))
            .unwrap();
        assert!(c.edges.len() >= 10, "PWM passes: {}", c.edges.len());
        thread::sleep(Duration::from_millis(120));
        assert!(!hat.watchdog_on());
    }

    #[test]
    fn onewire_table() {
        let (hat, mut lines) = SimHat::new(fast());
        hat.set_onewire("28-a", SimSensor::Value(21_500));
        hat.set_onewire("28-b", SimSensor::PowerOnThen(40_000));
        hat.set_onewire("28-c", SimSensor::Missing);
        assert_eq!(lines.onewire.devices().unwrap(), vec!["28-a", "28-b"]);
        assert!(lines.onewire.start_conversion().unwrap());
        assert_eq!(lines.onewire.read_millicelsius("28-a"), Ok(21_500));
        assert_eq!(lines.onewire.read_millicelsius("28-b"), Ok(85_000));
        assert_eq!(lines.onewire.read_millicelsius("28-b"), Ok(40_000));
        assert_eq!(
            lines.onewire.read_millicelsius("28-c"),
            Err(OneWireError::Missing)
        );
        assert_eq!(hat.conversions(), 1);
    }

    /// The knobs the bring-up rehearsal turns: the relay line shows on
    /// the hat, a shorted Q6 drives the PWM terminal without the
    /// watchdog, the jitter knob reaches the comparator's edges, and edge
    /// times run on from the start of the simulation.
    #[test]
    fn knobs() {
        let (hat, mut lines) = SimHat::new(fast());
        assert!(!hat.relay());
        lines.relay.set(true).unwrap();
        assert!(hat.relay());
        lines.relay.set(false).unwrap();
        assert!(!hat.relay());

        lines.pwm.set(500, Duty::new(30).unwrap()).unwrap();
        hat.set_pwm_fault(PwmFault::HighAlways);
        let c = lines
            .pwm_readback
            .capture(Duration::from_millis(20))
            .unwrap();
        assert!(
            c.edges.is_empty() && c.level_high,
            "Q6 shorted: always high"
        );

        lines.s1.select[1].set(true).unwrap();
        let w = Duration::from_millis(400);
        let exact = decode(&lines.s1.duty.capture(w).unwrap().edges, &EdgeConfig::REV_D).unwrap();
        assert_eq!(exact.rejected, 0);
        hat.set_jitter(50e-6);
        let noisy = lines.s1.duty.capture(w).unwrap();
        let d = decode(&noisy.edges, &EdgeConfig::REV_D).unwrap();
        assert!(
            (d.high_fraction - exact.high_fraction).abs() > 1e-4 || d.rejected > 0,
            "jitter reaches the edges: {exact:?} {d:?}"
        );

        let first = lines.s1.duty.capture(w).unwrap().edges[0].t_ns;
        thread::sleep(Duration::from_millis(20));
        let later = lines.s1.duty.capture(w).unwrap().edges[0].t_ns;
        assert!(first > 0 && later >= first + 15_000_000, "{first} {later}");
    }

    /// The simulated sensors' scratchpad is a genuine part's: the clone
    /// check judges them by their ROM IDs alone.
    #[test]
    fn scratchpad_like_a_genuine_part() {
        let (hat, mut lines) = SimHat::new(fast());
        hat.set_onewire("28-0000072a9c2b", SimSensor::Value(23_125));
        hat.set_onewire("28-3c01d6070cff", SimSensor::Value(-10_500));
        let sp = lines.onewire.scratchpad("28-0000072a9c2b").unwrap();
        assert_eq!(&sp[..2], &[0x72, 0x01], "23.125 °C");
        let c = crate::ds18b20::check("28-0000072a9c2b", Some(&sp));
        assert_eq!(c.verdict, crate::ds18b20::Verdict::LikelyGenuine, "{c:?}");
        let sp = lines.onewire.scratchpad("28-3c01d6070cff").unwrap();
        assert_eq!(
            crate::ds18b20::check("28-3c01d6070cff", Some(&sp)).verdict,
            crate::ds18b20::Verdict::Clone,
            "by its ROM"
        );
        assert_eq!(
            lines.onewire.scratchpad("28-aaaaaaaaaaaa"),
            Err(OneWireError::Missing)
        );
    }
}
