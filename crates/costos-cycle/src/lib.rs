//! `costos-cycle`: one control second of CoSTOS, in one place.
//!
//! Every second the daemon (`costosd`) and the simulation (`costos-sim`)
//! do the same thing. Before this crate they each had their own copy of
//! that order; now both call [`step`], so what the simulation tests is
//! exactly what will run on the Pi.
//!
//! ```text
//!  raw readings ─► offsets ─► plausible ranges ─► costos-core::solar (request)
//!                                                     │  (inhibit from last second: 0 %)
//!                                                     ▼
//!                                   costos-safety::supervise_solar_pump (output)
//!                                                     │
//!                       ┌─────────────────────────────┴───────────────┐
//!                       ▼                                             ▼
//!         costos-core::monitor (alarms, inhibit)        costos-core::heat (counters)
//! ```
//!
//! 1. **Gains and offsets** (ARCHITECTURE 10.2, SW4 and SW11): each
//!    sensor's reading is multiplied by its gain (a two-point calibration;
//!    1 without one) and shifted by its configured offset **before** anything looks at it, the
//!    supervisor included. In the reference installation S1 reads about
//!    8 K low (8.4); with the offset, the collector emergency stop acts on
//!    the corrected value.
//! 2. **Plausible ranges** (rule 18): collector-type sensors −40…250 °C,
//!    store sensors 0…110 °C; outside is a fault.
//! 3. **Control chain** (`costos-core::solar`): the requested duty.
//! 4. **Inhibit**: if the monitor asked for it in the previous second
//!    (repeated "no circulation"), the request becomes 0 % here, before the
//!    supervisor: a reduction, so it belongs in front of the supervisor,
//!    never behind it.
//! 5. **Supervisor** (`costos-safety`): the output, never above the request.
//! 6. **Monitor** and **heat counter** judge and count what the pump
//!    really did: the duty just decided, or, while CoSTOS only watches
//!    another controller (shadow mode), that controller's
//!    ([`CycleState::with_actual`]).
//!
//! `no_std` like `costos-core` and `costos-safety`, so it could run on a
//! microcontroller as well (6.1); the same rules apply.
#![cfg_attr(not(test), no_std)]
// No `unsafe` here, ever (ARCHITECTURE 6.1, "Rules for costos-core and
// costos-safety", rule 10). The workspace only denies it (one read-only
// system call in costosd needs it); `forbid` cannot be lifted by any
// `allow` further down.
#![forbid(unsafe_code)]

use costos_core::delta_t::FlowReturn;
use costos_core::heat::{self, Counters, HeatConfig, HeatState};
use costos_core::monitor::{self, Alarms, MonitorConfig, MonitorState};
use costos_core::solar::{self, SolarConfig, SolarOutput, SolarState};
use costos_core::{Duty, Kelvin, PlausibleRange, Reading, Seconds, TimeOfDay};
use costos_safety::{Interventions, SafetyConfig, SupervisorState};

/// The raw readings of the solar loop's sensors, as the hardware layer
/// delivers them (faults already detected there: open, short, stale, …).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Readings {
    /// S1 collector.
    pub collector: Reading,
    /// S2 store bottom.
    pub store_bottom: Reading,
    /// S3 store top, if configured.
    pub store_top: Option<Reading>,
    /// S4 solar flow at the store, if configured.
    pub flow: Option<Reading>,
    /// S5 solar return at the store, if configured.
    pub ret: Option<Reading>,
}

/// Offset added to each sensor's reading, in kelvin (positive = the sensor
/// reads low). Zero means no correction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offsets {
    /// S1.
    pub collector: Kelvin,
    /// S2.
    pub store_bottom: Kelvin,
    /// S3.
    pub store_top: Kelvin,
    /// S4.
    pub flow: Kelvin,
    /// S5.
    pub ret: Kelvin,
}

impl Offsets {
    /// No correction anywhere.
    pub const NONE: Self = Self {
        collector: Kelvin::from_const(0.0),
        store_bottom: Kelvin::from_const(0.0),
        store_top: Kelvin::from_const(0.0),
        flow: Kelvin::from_const(0.0),
        ret: Kelvin::from_const(0.0),
    };
}

/// Gain each 1-Wire probe's reading is multiplied by before its offset
/// (ARCHITECTURE 10.2, SW11): the slope of a two-point calibration, 1
/// without one. S1 has none: the HAT measures the Pt1000 against its own
/// reference resistors every few seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gains {
    /// S2.
    pub store_bottom: f32,
    /// S3.
    pub store_top: f32,
    /// S4.
    pub flow: f32,
    /// S5.
    pub ret: f32,
}

impl Gains {
    /// No correction anywhere.
    pub const NONE: Self = Self {
        store_bottom: 1.0,
        store_top: 1.0,
        flow: 1.0,
        ret: 1.0,
    };
    /// The smallest and largest gain accepted: ±10 % is 10 K at 100 °C,
    /// far more than any probe worth using is off; beyond it is a mistake.
    pub const RANGE: core::ops::RangeInclusive<f32> = 0.9..=1.1;
}

/// Everything one cycle needs to know.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CycleConfig {
    /// Control functions.
    pub solar: SolarConfig,
    /// Safety supervisor.
    pub safety: SafetyConfig,
    /// Plausibility checks.
    pub monitor: MonitorConfig,
    /// Heat quantity and statistics.
    pub heat: HeatConfig,
    /// Sensor corrections.
    pub offsets: Offsets,
    /// Sensor scales (two-point calibration).
    pub gains: Gains,
    /// Use flow and return for the flow/return switch-off (as the
    /// reference BX does).
    pub flow_return_switch_off: bool,
    /// Plausible ranges: collector-type sensors (S1, S4, S5).
    pub collector_range: PlausibleRange,
    /// Plausible ranges: store sensors (S2, S3).
    pub store_range: PlausibleRange,
}

/// Why a [`CycleConfig`] is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CycleConfigError {
    /// See [`solar::SolarConfigError`].
    Solar(solar::SolarConfigError),
    /// See [`costos_safety::SafetyConfigError`].
    Safety(costos_safety::SafetyConfigError),
    /// An offset is larger than 20 K: more than any sensor should be off,
    /// most likely a typing error.
    OffsetTooLarge,
    /// A gain outside [`Gains::RANGE`] (or not a number).
    GainOutOfRange,
}

impl CycleConfig {
    /// Checks everything that can be checked.
    pub fn validate(&self) -> Result<(), CycleConfigError> {
        self.solar.validate().map_err(CycleConfigError::Solar)?;
        self.safety.validate().map_err(CycleConfigError::Safety)?;
        let g = self.gains;
        for k in [g.store_bottom, g.store_top, g.flow, g.ret] {
            // NaN is in no range, so it is refused too.
            if !Gains::RANGE.contains(&k) {
                return Err(CycleConfigError::GainOutOfRange);
            }
        }
        let o = self.offsets;
        for k in [o.collector, o.store_bottom, o.store_top, o.flow, o.ret] {
            // NaN counts as too large: it can never be a correction.
            if k.get().is_nan() || k.get().abs() > 20.0 {
                return Err(CycleConfigError::OffsetTooLarge);
            }
        }
        Ok(())
    }
}

/// The part of [`CycleState`] that the daemon saves next to the counters
/// (milestone M2): see [`costos_core::monitor::Latched`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Latched {
    /// The monitor's latched alarms and failure count.
    pub alarms: costos_core::monitor::Latched,
    /// Whether the pump is inhibited (repeated no circulation).
    pub inhibit: bool,
}

impl Latched {
    /// Whether anything is latched.
    #[must_use]
    pub const fn any(&self) -> bool {
        self.inhibit || self.alarms.any()
    }
}

/// State of all parts, carried from one second to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CycleState {
    solar: SolarState,
    supervisor: SupervisorState,
    monitor: MonitorState,
    heat: HeatState,
    inhibit: bool,
    /// The hardware has switched the pump output off for good (the HAT's
    /// trip, `costosd` `hat.rs`): the control asks for 0 % like with the
    /// inhibit, so the web page, the metrics and the counters show what
    /// really reaches the pump. Not saved: a restart tests the board again.
    output_off: bool,
    /// Manual mode (`costosd` `manual.rs`, ARCHITECTURE 7.1): the duty a
    /// user set, which replaces the control chain's request. It goes
    /// through the safety supervisor like any request, so the emergency
    /// limits, a sensor fault and the minimum off time still stop the
    /// pump; the inhibit and the hardware trip still hold it at 0 %.
    /// Not saved: a restart is automatic again.
    manual: Option<Duty>,
    /// What the pump really does while **another controller drives it**
    /// (shadow mode: the BX's relay and PWM); `None` when CoSTOS drives
    /// it. The function checks and the heat counter look at the loop's
    /// temperatures, and those answer to the real pump, not to CoSTOS's
    /// wish. Judged by its wish, CoSTOS raised "no circulation" on 6 of 7
    /// recorded days (it starts minutes before the BX, with the S1
    /// offset; nothing circulates yet, rightly) and on two of them
    /// inhibited itself, which ends any comparison (the rehearsal of
    /// 22 Dec 2026, ARCHITECTURE 8.11). Never touches the decision.
    actual: Option<Duty>,
}

impl CycleState {
    /// A fresh start (the supervisor starts latched, ARCHITECTURE 4.2),
    /// continuing from saved counters.
    #[must_use]
    pub fn start(counters: Counters) -> Self {
        Self {
            solar: SolarState::default(),
            supervisor: SupervisorState::default(),
            monitor: MonitorState::default(),
            heat: HeatState::from_counters(counters),
            inhibit: false,
            output_off: false,
            manual: None,
            actual: None,
        }
    }

    /// The speed control's inner level, % (diagnostics: the PI
    /// controller's integral part, or the current step speed).
    #[must_use]
    pub const fn speed_level(&self) -> f32 {
        self.solar.speed_level()
    }

    /// The counters, for saving.
    #[must_use]
    pub const fn counters(&self) -> Counters {
        self.heat.counters
    }

    /// The counters of a restored backup (Settings → Backup): everything
    /// else carries on as it is, so a running pump isn't disturbed.
    #[must_use]
    pub const fn with_counters(self, counters: Counters) -> Self {
        Self {
            heat: HeatState::from_counters(counters),
            ..self
        }
    }

    /// A restart of the daemon: control and supervisor start fresh (the
    /// supervisor latched, 4.2), while the alarms, the inhibit and the
    /// counters are kept, as the daemon persists them.
    #[must_use]
    pub fn restart(self) -> Self {
        Self {
            solar: SolarState::default(),
            supervisor: SupervisorState::default(),
            ..self
        }
    }

    /// What must survive a restart besides the counters (milestone M2):
    /// the latched alarms with the failure count, and the pump inhibit.
    #[must_use]
    pub const fn latched(&self) -> Latched {
        Latched {
            alarms: self.monitor.latched(),
            inhibit: self.inhibit,
        }
    }

    /// Puts saved latched alarms and the inhibit back, on a fresh start:
    /// the inhibit holds from the very first second, so a restart never
    /// gives a pump that did not circulate a new start.
    #[must_use]
    pub const fn with_latched(self, l: Latched) -> Self {
        Self {
            monitor: self.monitor.with_latched(l.alarms),
            inhibit: l.inhibit,
            ..self
        }
    }

    /// Whether the hardware holds the pump output off (see the field);
    /// set by the daemon before each step from its backend.
    #[must_use]
    pub const fn with_output_off(self, off: bool) -> Self {
        Self {
            output_off: off,
            ..self
        }
    }

    /// Manual mode: `Some(duty)` replaces the control's request (see the
    /// field), `None` is automatic. Set by the daemon before each step.
    #[must_use]
    pub const fn with_manual(self, manual: Option<Duty>) -> Self {
        Self { manual, ..self }
    }

    /// Shadow mode: the duty the pump really runs at, set by the other
    /// controller (see the field); `None` when CoSTOS drives the pump.
    /// Set by the daemon before each step.
    #[must_use]
    pub const fn with_actual(self, actual: Option<Duty>) -> Self {
        Self { actual, ..self }
    }

    /// The user acknowledged the alarms: clears the latched ones and the
    /// inhibit.
    #[must_use]
    pub fn acknowledge(self) -> Self {
        Self {
            monitor: self.monitor.acknowledge(),
            inhibit: false,
            ..self
        }
    }
}

impl Default for CycleState {
    fn default() -> Self {
        Self::start(Counters::default())
    }
}

/// The function checks' settings, with "the collector at most 10 K
/// above the flow" widened by S1's offset.
///
/// That limit is a margin between *measured* temperatures, proven on the
/// 147 recorded days with S1 as the sensor reported it (never more than
/// 7.6 K in a working loop). An offset of +8 K on S1 moves the collector's reading by 8 K and would eat most of
/// the 10 K: on two of seven normal recorded days a slowly running pump
/// then raised "no circulation", and on one of them CoSTOS inhibited itself
/// (found by the shadow-mode rehearsal, 22 Dec 2026). Widened by the same
/// 8 K, the check sees exactly what the proof saw.
///
/// Only a positive offset widens. A negative one makes the limit
/// harder to exceed, which can't raise a false alarm, and tightening it
/// could.
///
/// The other checks stay as they are. Most look at how one sensor changes,
/// where an offset cancels out. The two that compare S1 with the store mean
/// the ΔT the control works with: ΔT too high, and "at least 5 K above the
/// store" of the swapped check. Widening the latter was tried and blinds
/// it: with +8 K the control holds a measured S1 − S2 of about 2 K, so the
/// check would never look (`swapped_flow_and_return_raise_their_alarm` in
/// costos-sim failed).
fn monitor_with_offset(monitor: MonitorConfig, collector: Kelvin) -> MonitorConfig {
    let offset = collector.get().max(0.0);
    // The sum of two valid differences; if it were ever out of range, the
    // setting stays as it is.
    let limit = monitor.circulation_collector_over_flow;
    MonitorConfig {
        circulation_collector_over_flow: Kelvin::new(limit.get() + offset).unwrap_or(limit),
        ..monitor
    }
}

/// What one second decided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CycleOutput {
    /// The duty to apply to the pump.
    pub duty: Duty,
    /// What was asked of the supervisor: the control's request, the
    /// manual duty, or 0 % while inhibited or tripped. `duty` is never
    /// higher.
    pub requested: Duty,
    /// The corrected, range-checked readings the decision used.
    pub readings: Readings,
    /// The control chain's result (request, ΔT, statuses).
    pub solar: SolarOutput,
    /// What the supervisor did.
    pub interventions: Interventions,
    /// Alarms and notices.
    pub alarms: Alarms,
    /// Whether the pump is inhibited from the next second on.
    pub inhibit: bool,
    /// The counters after this second.
    pub counters: Counters,
    /// Heat output into the store this second, W (`None` with the pump
    /// off or without flow and return).
    pub heat_power_w: Option<f32>,
}

/// A reading times `gain`, plus `offset`, checked against `range`.
fn correct(reading: Reading, gain: f32, offset: Kelvin, range: PlausibleRange) -> Reading {
    let shifted = match reading {
        // A correction that would leave the representable range is a
        // fault of its own kind: out of range.
        Ok(t) => t
            .scaled(gain)
            .and_then(|t| t.plus(offset))
            .ok_or(costos_core::SensorFault::OutOfRange),
        Err(f) => Err(f),
    };
    range.check(shifted)
}

/// One control second. See the crate documentation for the order.
#[must_use]
pub fn step(
    config: &CycleConfig,
    state: CycleState,
    now: Seconds,
    time_of_day: TimeOfDay,
    raw: &Readings,
) -> (CycleState, CycleOutput) {
    let (o, g) = (config.offsets, config.gains);
    let (cr, sr) = (config.collector_range, config.store_range);
    let r = Readings {
        collector: correct(raw.collector, 1.0, o.collector, cr),
        store_bottom: correct(raw.store_bottom, g.store_bottom, o.store_bottom, sr),
        store_top: raw
            .store_top
            .map(|x| correct(x, g.store_top, o.store_top, sr)),
        flow: raw.flow.map(|x| correct(x, g.flow, o.flow, cr)),
        ret: raw.ret.map(|x| correct(x, g.ret, o.ret, cr)),
    };

    let flow_return = match (config.flow_return_switch_off, r.flow, r.ret) {
        (true, Some(flow), Some(ret)) => Some(FlowReturn { flow, ret }),
        _ => None,
    };
    let inputs = solar::SolarInputs {
        now,
        time_of_day,
        collector: r.collector,
        store_bottom: r.store_bottom,
        store_max_sensor: None,
        flow_return,
    };
    let (solar_state, solar_out) = solar::step(&config.solar, state.solar, &inputs);

    // The request to the supervisor: off while inhibited or tripped
    // (whatever manual mode says), else the manual duty, else the
    // control's. The control chain keeps running in manual mode, so its
    // statuses stay current and automatic takes over seamlessly.
    let requested = if state.inhibit || state.output_off {
        Duty::OFF
    } else if let Some(m) = state.manual {
        m
    } else {
        solar_out.requested
    };
    let sup_in = costos_safety::SolarInputs {
        now,
        requested,
        collector: r.collector,
        store_bottom: r.store_bottom,
        store_top: r.store_top,
    };
    let (supervisor, duty, interventions) =
        costos_safety::supervise_solar_pump(&config.safety, state.supervisor, &sup_in);

    // What really moves the fluid: our own duty, or the other
    // controller's in shadow mode.
    let pump = state.actual.unwrap_or(duty);

    // Every configured sensor, for the sensor alarm.
    let mut all = [Ok(costos_core::Celsius::from_const(0.0)); 5];
    let mut n = 0_usize;
    for x in [
        Some(r.collector),
        Some(r.store_bottom),
        r.store_top,
        r.flow,
        r.ret,
    ]
    .into_iter()
    .flatten()
    {
        if let Some(slot) = all.get_mut(n) {
            *slot = x;
            n = n.saturating_add(1);
        }
    }
    let sensors = all.get(..n).unwrap_or(&[]);
    let mon_in = monitor::MonitorInputs {
        now,
        time_of_day,
        pump_on: !pump.is_off(),
        collector: r.collector,
        store_bottom: r.store_bottom,
        flow: r.flow,
        ret: r.ret,
        delta_t: solar_out.delta_t.delta_t,
        // Only a real "reached": a store sensor without a value also
        // blocks loading, but that is the sensor alarm's to report, not
        // a full store (found running the container with vbus2influx
        // gone: the event said "store maximum reached").
        store_max_reached: matches!(
            solar_out.store_max,
            costos_core::store_max::StoreMaxStatus::Reached
        ),
        sensors,
    };
    let limits = monitor_with_offset(config.monitor, config.offsets.collector);
    let (monitor, alarms, inhibit) = monitor::step(&limits, state.monitor, &mon_in);
    let heat = heat::step(&config.heat, state.heat, pump, r.collector, r.flow, r.ret);

    (
        CycleState {
            solar: solar_state,
            supervisor,
            monitor,
            heat,
            inhibit,
            output_off: state.output_off,
            manual: state.manual,
            actual: state.actual,
        },
        CycleOutput {
            duty,
            requested,
            readings: r,
            solar: solar_out,
            interventions,
            alarms,
            inhibit,
            counters: heat.counters,
            heat_power_w: heat::power_w(&config.heat, pump, r.flow, r.ret),
        },
    )
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use costos_core::Celsius;

    /// S1's offset widens the collector-over-flow limit; a negative offset and every other setting leave them alone.
    #[test]
    fn offset_widens_the_circulation_limit() {
        let d = MonitorConfig::DEFAULT;
        let up = monitor_with_offset(d, Kelvin::from_const(8.0));
        assert_eq!(
            up,
            MonitorConfig {
                circulation_collector_over_flow: Kelvin::from_const(18.0),
                ..d
            }
        );
        assert_eq!(monitor_with_offset(d, Kelvin::from_const(0.0)), d);
        assert_eq!(monitor_with_offset(d, Kelvin::from_const(-8.0)), d);
    }

    fn c(v: f32) -> Reading {
        Ok(Celsius::from_const(v))
    }

    fn config() -> CycleConfig {
        CycleConfig {
            solar: SolarConfig::DEFAULT,
            safety: SafetyConfig::DEFAULT,
            monitor: MonitorConfig::DEFAULT,
            heat: HeatConfig::REFERENCE,
            offsets: Offsets::NONE,
            gains: Gains::NONE,
            flow_return_switch_off: true,
            collector_range: PlausibleRange::COLLECTOR,
            store_range: PlausibleRange::STORE,
        }
    }

    fn readings(col: f32) -> Readings {
        Readings {
            collector: c(col),
            store_bottom: c(40.0),
            store_top: Some(c(45.0)),
            flow: Some(c(38.0)),
            ret: Some(c(38.0)),
        }
    }

    /// A store sensor without a value blocks loading (pump off) and
    /// raises the sensor alarm, but not the "store maximum reached"
    /// notice: the store isn't known to be full.
    #[test]
    fn a_store_sensor_fault_is_not_a_full_store() {
        let cfg = config();
        let mut r = readings(70.0);
        r.store_bottom = Err(costos_core::SensorFault::OpenCircuit);
        let mut s = CycleState::start(Counters::default());
        for t in 0..120 {
            let (ns, o) = step(&cfg, s, Seconds::new(t), TimeOfDay::MIDNIGHT, &r);
            s = ns;
            assert!(o.duty.is_off(), "second {t}");
            assert!(!o.alarms.store_max, "second {t}: no store-maximum notice");
            assert!(
                o.alarms.sensor.is_some(),
                "second {t}: the sensor alarm instead"
            );
        }
    }

    #[test]
    fn default_config_is_valid() {
        assert_eq!(config().validate(), Ok(()));
        let mut bad = config();
        bad.offsets.collector = Kelvin::from_const(25.0);
        assert_eq!(bad.validate(), Err(CycleConfigError::OffsetTooLarge));
    }

    /// Gain first, then offset: a probe reading 0.4 in ice water and 98.0
    /// at 98.6 °C has gain 98.6 / 97.6 and offset −0.4·gain, and must then
    /// read both exactly. Each of the four probes uses its own gain; the
    /// range is the limit, inclusive.
    #[test]
    fn gain_then_offset() {
        let c = |v: f32| Ok(costos_core::Celsius::new(v).unwrap());
        let gain = 98.6 / 97.6;
        let off = Kelvin::new(-0.4 * gain).unwrap();
        let near = |r: Reading, want: f32| (r.unwrap().get() - want).abs() < 1e-3;
        assert!(near(correct(c(0.4), gain, off, PlausibleRange::STORE), 0.0));
        assert!(near(
            correct(c(98.0), gain, off, PlausibleRange::STORE),
            98.6
        ));

        let mut cfg = config();
        cfg.gains = Gains {
            store_bottom: 1.01,
            store_top: 1.02,
            flow: 1.03,
            ret: 1.04,
        };
        cfg.validate().unwrap();
        let raw = Readings {
            collector: c(50.0),
            store_bottom: c(50.0),
            store_top: Some(c(50.0)),
            flow: Some(c(50.0)),
            ret: Some(c(50.0)),
        };
        let (_, o) = step(
            &cfg,
            CycleState::start(Counters::default()),
            Seconds::new(0),
            TimeOfDay::MIDNIGHT,
            &raw,
        );
        assert!(near(o.readings.collector, 50.0), "S1 has no gain");
        assert!(near(o.readings.store_bottom, 50.5));
        assert!(near(o.readings.store_top.unwrap(), 51.0));
        assert!(near(o.readings.flow.unwrap(), 51.5));
        assert!(near(o.readings.ret.unwrap(), 52.0));

        for (g, ok) in [
            (0.9, true),
            (1.1, true),
            (0.89, false),
            (1.11, false),
            (f32::NAN, false),
        ] {
            for i in 0..4 {
                let mut c = config();
                let slot = match i {
                    0 => &mut c.gains.store_bottom,
                    1 => &mut c.gains.store_top,
                    2 => &mut c.gains.flow,
                    _ => &mut c.gains.ret,
                };
                *slot = g;
                assert_eq!(c.validate().is_ok(), ok, "{g} at {i}");
            }
        }
    }

    /// The offset is applied before the supervisor: a collector reading
    /// 125 °C with an 8 K offset is 133 °C, above the 130 °C emergency
    /// limit, so the pump stays off.
    #[test]
    fn offset_reaches_the_supervisor() {
        let mut cfg = config();
        let mut s = CycleState::default();
        for t in 0..30 {
            let (ns, o) = step(
                &cfg,
                s,
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(125.0),
            );
            s = ns;
            assert!(!o.interventions.collector_emergency || o.duty.is_off());
        }
        cfg.offsets.collector = Kelvin::from_const(8.0);
        let (_, o) = step(
            &cfg,
            s,
            Seconds::new(30),
            TimeOfDay::MIDNIGHT,
            &readings(125.0),
        );
        assert!(o.interventions.collector_emergency);
        assert!(o.duty.is_off());
        let t = o.readings.collector.unwrap().get();
        assert!((t - 133.0).abs() < 1e-3);
    }

    /// A warm collector over a cool store: after the start the pump runs,
    /// and the counters count it.
    #[test]
    fn runs_and_counts() {
        let cfg = config();
        let mut s = CycleState::default();
        let mut last = None;
        for t in 0..200 {
            let (ns, o) = step(
                &cfg,
                s,
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(60.0),
            );
            s = ns;
            last = Some(o);
        }
        let o = last.unwrap();
        assert!(!o.duty.is_off());
        assert!(o.counters.pump_seconds > 100);
        assert_eq!(s.counters(), o.counters);
    }

    /// A saved inhibit holds from the very first second after a restart:
    /// a warm collector over a cool store would start the pump, but the
    /// pump stays off and the alarm is shown, until acknowledged.
    /// The hardware holds the output off: 0 % whatever the sun, no
    /// start counted, nothing latched or saved; lifted, the pump runs.
    /// Runs `secs` seconds from `t0` with `manual`, returning the state
    /// and the duties.
    fn run_manual(
        mut s: CycleState,
        t0: u64,
        secs: u64,
        manual: Option<Duty>,
        col: f32,
    ) -> (CycleState, Vec<Duty>) {
        let cfg = config();
        let mut duties = Vec::new();
        for t in t0..t0 + secs {
            let (ns, o) = step(
                &cfg,
                s.with_manual(manual),
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(col),
            );
            assert!(
                o.duty.percent() <= o.requested.percent(),
                "never above the request"
            );
            s = ns;
            duties.push(o.duty);
        }
        (s, duties)
    }

    /// Manual ON with a cold collector (the control wants nothing): the
    /// pump runs at the manual duty once the supervisor's start-up
    /// latch and minimum off time allow; back to automatic, it stops.
    #[test]
    fn manual_runs_the_pump_the_control_would_not() {
        let s = CycleState::start(Counters::default());
        let (s, auto) = run_manual(s, 0, 120, None, 30.0);
        assert!(
            auto.iter().all(|d| d.is_off()),
            "cold collector: automatic is off"
        );
        let forty = Duty::new(40).unwrap();
        let (s, man) = run_manual(s, 120, 600, Some(forty), 30.0);
        assert_eq!(man.last(), Some(&forty));
        assert!(man.iter().all(|d| d.is_off() || *d == forty));
        let (_, back) = run_manual(s, 720, 30, None, 30.0);
        assert!(back.last().unwrap().is_off(), "automatic again: off");
    }

    /// Manual OFF in full sun: off; the request reported is 0 %.
    #[test]
    fn manual_off_holds_the_pump_off() {
        let s = CycleState::start(Counters::default());
        let (_, d) = run_manual(s, 0, 600, Some(Duty::OFF), 70.0);
        assert!(d.iter().all(|d| d.is_off()));
    }

    /// The supervisor still applies: manual ON with the collector above
    /// the emergency limit stays off.
    #[test]
    fn manual_cannot_pass_the_collector_emergency() {
        let s = CycleState::start(Counters::default());
        let (_, d) = run_manual(s, 0, 600, Some(Duty::FULL), 140.0);
        assert!(d.iter().all(|d| d.is_off()), "steam risk: off");
    }

    /// The trip and the inhibit win over manual mode.
    #[test]
    fn manual_cannot_pass_the_trip() {
        let cfg = config();
        let mut s = CycleState::start(Counters::default());
        for t in 0..600 {
            let (ns, o) = step(
                &cfg,
                s.with_manual(Some(Duty::FULL)).with_output_off(true),
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(30.0),
            );
            s = ns;
            assert!(o.duty.is_off() && o.requested.is_off(), "second {t}");
        }
    }

    /// Manual mode isn't saved with the latched state: a restart (the
    /// daemon builds a fresh state) is automatic.
    #[test]
    fn manual_is_not_saved() {
        let s = CycleState::start(Counters::default()).with_manual(Some(Duty::FULL));
        let fresh = CycleState::start(s.counters()).with_latched(s.latched());
        assert_eq!(fresh.manual, None);
    }

    /// Shadow mode: CoSTOS wants the pump on for an hour, the other
    /// controller leaves it off, and so nothing circulates: no alarm, no
    /// inhibit, nothing counted. CoSTOS driving the same temperatures
    /// (its pump doesn't turn) must still raise it.
    #[test]
    fn checks_and_counters_follow_the_real_pump() {
        let cfg = config();
        let run = |actual: Option<Duty>| {
            let mut s = CycleState::start(Counters::default());
            let mut wanted = 0_u32;
            let mut alarm = false;
            for t in 0..3600 {
                let mut r = readings(60.0);
                // Cold pipes: the loop stands still.
                r.flow = Some(Ok(costos_core::Celsius::new(25.0).unwrap()));
                r.ret = Some(Ok(costos_core::Celsius::new(25.0).unwrap()));
                let (ns, o) = step(
                    &cfg,
                    s.with_actual(actual),
                    Seconds::new(t),
                    TimeOfDay::MIDNIGHT,
                    &r,
                );
                s = ns;
                wanted += u32::from(!o.duty.is_off());
                alarm |= o.alarms.no_circulation;
            }
            (wanted, alarm, s.counters())
        };
        let (wanted, alarm, counters) = run(Some(Duty::OFF));
        assert!(wanted > 3000, "the decision is untouched: {wanted} s");
        assert!(!alarm);
        assert_eq!((counters.starts, counters.pump_seconds), (0, 0));
        let (_, alarm, counters) = run(None);
        assert!(alarm, "driving a pump that doesn't turn");
        assert!(counters.starts >= 1);
    }

    /// Shadow mode's heat is the real one: the flow of the speed the
    /// other controller set, not of the one CoSTOS would have chosen.
    #[test]
    fn heat_uses_the_real_speed() {
        let cfg = config();
        let mut r = readings(60.0);
        r.flow = Some(Ok(costos_core::Celsius::new(50.0).unwrap()));
        r.ret = Some(Ok(costos_core::Celsius::new(40.0).unwrap()));
        let power = |actual| {
            let (_, o) = step(
                &cfg,
                CycleState::start(Counters::default()).with_actual(actual),
                Seconds::new(0),
                TimeOfDay::MIDNIGHT,
                &r,
            );
            o.heat_power_w
        };
        assert_eq!(power(Some(Duty::OFF)), None);
        let (slow, fast) = (
            power(Duty::new(30)).unwrap(),
            power(Duty::new(100)).unwrap(),
        );
        assert!(slow > 0.0 && fast > slow, "{slow} {fast}");
        assert_eq!(
            power(Duty::new(30)),
            heat::power_w(&cfg.heat, Duty::new(30).unwrap(), r.flow, r.ret)
        );
    }

    #[test]
    fn output_off_holds_the_pump_at_zero() {
        let cfg = config();
        let mut s = CycleState::start(Counters::default());
        for t in 0..200 {
            let (ns, o) = step(
                &cfg,
                s.with_output_off(true),
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(60.0),
            );
            s = ns;
            assert!(o.duty.is_off(), "second {t}");
        }
        assert_eq!(s.counters().starts, 0);
        assert!(!s.latched().any(), "not saved: a restart tests again");
        let mut ran = false;
        for t in 200..400 {
            let (ns, o) = step(
                &cfg,
                s.with_output_off(false),
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(60.0),
            );
            s = ns;
            ran |= !o.duty.is_off();
        }
        assert!(ran);
    }

    #[test]
    fn latched_inhibit_survives_a_restart() {
        let cfg = config();
        let saved = Latched {
            alarms: costos_core::monitor::Latched {
                circulation_failures: 3,
                no_circulation: true,
                ..costos_core::monitor::Latched::default()
            },
            inhibit: true,
        };
        let mut s = CycleState::start(Counters::default()).with_latched(saved);
        assert_eq!(s.latched(), saved);
        for t in 0..200 {
            let (ns, o) = step(
                &cfg,
                s,
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(60.0),
            );
            s = ns;
            assert!(o.duty.is_off(), "second {t}");
            assert!(o.alarms.no_circulation && o.inhibit);
        }
        // Acknowledged: nothing latched, and the pump may start again.
        s = s.acknowledge();
        assert!(!s.latched().any());
        let mut ran = false;
        for t in 200..400 {
            let (ns, o) = step(
                &cfg,
                s,
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(60.0),
            );
            s = ns;
            ran |= !o.duty.is_off();
        }
        assert!(ran);
    }

    /// Saved counters survive a restart.
    #[test]
    fn counters_continue_after_a_restart() {
        let counters = Counters {
            heat_wh: 1234,
            ..Counters::default()
        };
        let s = CycleState::start(counters);
        assert_eq!(s.counters().heat_wh, 1234);
    }

    /// A state with something in every part: running, counters, a
    /// latched alarm with the inhibit.
    fn busy() -> CycleState {
        let cfg = config();
        let counters = Counters {
            heat_wh: 1234,
            starts: 7,
            ..Counters::default()
        };
        let mut s = CycleState::start(counters);
        for t in 0..300 {
            let (ns, _) = step(
                &cfg,
                s,
                Seconds::new(t),
                TimeOfDay::MIDNIGHT,
                &readings(70.0),
            );
            s = ns;
        }
        s.with_latched(Latched {
            alarms: costos_core::monitor::Latched {
                no_circulation: true,
                ..costos_core::monitor::Latched::default()
            },
            inhibit: true,
        })
    }

    /// A restart: control and supervisor fresh (the supervisor latched
    /// again, 4.2); alarms, inhibit and counters kept.
    #[test]
    fn restart_keeps_only_what_is_persisted() {
        let s = busy();
        assert_ne!(s.solar, SolarState::default(), "the test state runs");
        let r = s.restart();
        assert_eq!(r.solar, SolarState::default());
        assert_eq!(r.supervisor, SupervisorState::default());
        assert_eq!(r.latched(), s.latched());
        assert_eq!(r.counters(), s.counters());
    }

    /// Acknowledging clears the alarms and the inhibit, nothing else.
    #[test]
    fn acknowledge_keeps_the_rest() {
        let s = busy();
        let a = s.acknowledge();
        assert!(!a.latched().any());
        assert_eq!(a.counters(), s.counters());
        assert_eq!(a.solar, s.solar, "a running pump isn't disturbed");
    }

    /// A restored backup's counters replace the counters, nothing else.
    #[test]
    fn with_counters_replaces_the_counters() {
        let s = busy();
        let c = Counters {
            heat_wh: 99_999,
            pump_seconds: 42,
            ..Counters::default()
        };
        let r = s.with_counters(c);
        assert_eq!(r.counters(), c);
        assert_eq!(r.latched(), s.latched());
        assert_eq!(r.solar, s.solar);
    }

    /// The latched part counts as "anything" with the inhibit alone, an
    /// alarm alone, or both.
    #[test]
    fn latched_any() {
        let none = Latched::default();
        assert!(!none.any());
        assert!(
            Latched {
                inhibit: true,
                ..none
            }
            .any()
        );
        let alarm = costos_core::monitor::Latched {
            delta_t_too_high: true,
            ..costos_core::monitor::Latched::default()
        };
        assert!(
            Latched {
                alarms: alarm,
                ..none
            }
            .any()
        );
    }

    /// Offsets: "at most ±20 K", inclusive.
    #[test]
    fn offset_limit_is_inclusive() {
        let mut c = config();
        c.offsets.collector = Kelvin::from_const(20.0);
        assert_eq!(c.validate(), Ok(()));
        c.offsets.collector = Kelvin::from_const(-20.0);
        assert_eq!(c.validate(), Ok(()));
        c.offsets.collector = Kelvin::from_const(20.5);
        assert_eq!(c.validate(), Err(CycleConfigError::OffsetTooLarge));
    }

    /// The speed level comes from the speed control: within the speed
    /// range while the pump runs.
    #[test]
    fn speed_level_while_running() {
        let s = busy();
        let l = s.speed_level();
        assert!((30.0..=100.0).contains(&l), "{l}");
    }
}
