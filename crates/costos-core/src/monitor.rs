//! Plausibility checks of the solar loop ("function control",
//! ARCHITECTURE 6.2): alarms and notices that cost no hardware.
//!
//! The control functions decide what the pump does; this module watches
//! whether the loop *reacts* the way a working loop does, and reports when
//! it doesn't. It never switches anything on. One check can ask for the pump
//! to be **inhibited** (no circulation, repeated), which the daemon applies
//! as a reduction before the supervisor.
//!
//! | Check | Raised when | Typical cause | Default |
//! |---|---|---|---|
//! | Sensor fault | Any configured sensor has no valid value | Cable, connector, sensor, hung bus | Alarm at once; clears after 60 s valid |
//! | Store maximum | The store maximum is reached | Full store in summer | Notice |
//! | No circulation | **At a start:** within 10 min, neither has the collector cooled by 3 K below its start value, nor (with a flow sensor) has the flow got 2 K warmer than the store bottom or 3 K warmer than at the start. With both S4 and S5, "the flow" is the warmer of the two and "the return" the colder (see the swapped check below). **While running** (with flow and return sensors): in each further 10 min, there was no moment with the flow at least 2 K warmer than the return **and** the collector at most 10 K warmer than the flow | Dead or unpowered pump, stuck rotor, air lock, broken PWM line | Alarm; after 3 failed checks in a row the pump is inhibited until the alarm is acknowledged |
//! | ΔT too high | Running, ΔT above 50 K for 20 min, and the store bottom warmed by less than 1 K meanwhile | Air in the loop, closed valve, scaled coil, pump far too slow | Alarm |
//! | Night circulation | Pump off between 21:00 and 03:00 UTC, and within 30 min the collector warmed by 3 K while the store bottom cooled by 0.5 K | Faulty non-return valve (gravity circulation) | Alarm |
//! | Flow and return swapped | The pump has run for 10 min, the collector is at least 5 K warmer than the store bottom, and the flow (S4) stays at least 1 K colder than the return (S5) for 5 min | S4 and S5 fitted or wired the wrong way round | Alarm, nothing inhibited |
//!
//! **Why "no circulation" matters now.** The simulation tests (8.3) showed
//! that a pump that gets its signal but doesn't turn is otherwise only
//! caught by the collector emergency stop at 130 °C. This check sees it
//! within minutes of the start, from the temperatures alone: after a
//! start, cold fluid from the return pipe reaches the collector within a
//! few minutes and cools it, and the hot fluid from the collector reaches
//! the flow sensor at the store. If neither happens, nothing is moving.
//!
//! While the pump runs, the collector settles and no longer cools, so the
//! start criterion can't be repeated. Two things hold in a moving loop:
//! the flow is warmer than the return (heat goes into the store), and the
//! collector is only a little warmer than the flow (the fluid arrives
//! within minutes). When the pump stops turning, the flow-over-return
//! alone fades only slowly (both insulated pipes cool with a time constant
//! of over an hour, the simulation showed no alarm for over an hour), but
//! the collector runs away from the flow within minutes. So both must hold
//! together at some moment in every window.
//!
//! Checked against the recording (ARCHITECTURE 8.1): of 227 starts, 183
//! showed circulation within 10 minutes and 44 were shorter than 10
//! minutes (no verdict), **none would have raised the alarm**; in all 4,413
//! ten-minute windows during runs the running criterion held (the
//! collector was never more than 7.6 K above the flow for a whole window).
//! The other checks raised nothing either over the 147 days.
//!
//! **S1's offset.** These numbers are for S1 as measured. With an offset
//! the caller adds it to the 10 K (`costos-cycle`, `monitor_with_offset`,
//! 22 Dec 2026), so that the check keeps judging what the recording proved.
//!
//! **Weak starts (added 1 Dec 2026).** With the S1 offset of +8 K the
//! pump starts at a *real* ΔT of 5 K (the BX, deciding on the uncorrected
//! reading, started at about 13 K). On a warm store in the morning the
//! collector is then only 4–5 K above the store bottom, the pump runs at
//! its 30 % minimum, and the hot fluid needs over 7 minutes through the
//! 25 m pipe: the collector settles instead of cooling by 3 K, and the
//! flow never gets 2 K above the store. The simulation raised the alarm
//! (and would have inhibited the pump after three such starts) although
//! the loop circulated. What does show it is the flow sensor itself: it
//! warms steadily as the hot fluid arrives. So a start also counts as
//! circulating when the flow has warmed by 3 K since the start. In the
//! recording, of the 160 starts that ran 10 min or longer, 148 showed
//! that rise (median after 189 s, at the latest after 319 s); the other
//! 12 had a pre-warmed pipe and were already caught by the two original
//! criteria, so none of them gets the alarm. A dead pump moves no fluid,
//! and the flow sensor at the store doesn't warm.
//!
//! **Flow and return swapped (SW8, 14 Dec 2026).** At a start the return
//! sensor (S5) responds *first* (the coil's cold contents pass it), so a
//! start can't tell. Once the loop carries heat it can: after 10 min of
//! running with the collector at least 5 K above the store bottom, the
//! flow is always warmer than the return in the recording (S4 − S5 never
//! below +3.2 K over 399,677 such samples in 147 days). The check wants
//! the flow 1 K *below* the return for 5 min: on the real data it never
//! fires, on the same data with S4 and S5 exchanged it fires on the first
//! day with a real run, and on 109 of 132 days with one
//! (`tools/vbus/sw8_swapped.py`). The control stays safe with swapped
//! sensors (the flow/return switch-off then never holds the pump on, so it
//! stops on S1 − S2 alone), but the heat counter counts backwards, which is
//! why it is an alarm to fix the wiring, latched until acknowledged, and
//! inhibits nothing.

use crate::sensor::{Reading, SensorFault};
use crate::temperature::{Celsius, Kelvin};
use crate::time::{Seconds, TimeOfDay};

/// Settings of the checks. A duration of zero switches that check off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorConfig {
    /// A sensor alarm clears after the sensor has been valid this long.
    pub sensor_clear_after: Seconds,
    /// No circulation: time after a start within which the loop must react.
    pub circulation_window: Seconds,
    /// No circulation: the collector must drop this much below its start value.
    pub circulation_collector_drop: Kelvin,
    /// No circulation: or the flow must get this much warmer than the store bottom.
    pub circulation_flow_over_store: Kelvin,
    /// No circulation: or the flow must have warmed this much since the
    /// start. Added 1 Dec 2026 for weak starts (see the module docs).
    pub circulation_flow_rise: Kelvin,
    /// No circulation while running: the flow must get this much warmer
    /// than the return at least once per window ...
    pub circulation_flow_over_return: Kelvin,
    /// ... at a moment when the collector is at most this much warmer than
    /// the flow.
    pub circulation_collector_over_flow: Kelvin,
    /// No circulation: failed starts in a row before the pump is inhibited.
    pub circulation_failures_to_inhibit: u8,
    /// ΔT too high: threshold.
    pub delta_t_high: Kelvin,
    /// ΔT too high: how long above it.
    pub delta_t_high_for: Seconds,
    /// ΔT too high: the store bottom warming that clears the suspicion.
    pub delta_t_high_store_rise: Kelvin,
    /// Night circulation: window length.
    pub night_window: Seconds,
    /// Night circulation: collector warming within the window.
    pub night_collector_rise: Kelvin,
    /// Night circulation: store bottom cooling within the window.
    pub night_store_drop: Kelvin,
    /// Night circulation: start of the night (UTC, like every time in
    /// CoSTOS).
    pub night_from: TimeOfDay,
    /// Night circulation: end of the night (UTC, next morning).
    pub night_to: TimeOfDay,
    /// Flow and return swapped: run time before the check looks (0 =
    /// check off).
    pub swapped_after: Seconds,
    /// … only while the collector is at least this much warmer than the
    /// store bottom (the loop carries heat) …
    pub swapped_collector_over_store: Kelvin,
    /// … and the flow is at least this much colder than the return …
    pub swapped_margin: Kelvin,
    /// … for this long without a break.
    pub swapped_for: Seconds,
}

impl MonitorConfig {
    /// The defaults of the table in the module documentation.
    pub const DEFAULT: Self = Self {
        sensor_clear_after: Seconds::new(60),
        circulation_window: Seconds::new(600),
        circulation_collector_drop: Kelvin::from_const(3.0),
        circulation_flow_over_store: Kelvin::from_const(2.0),
        circulation_flow_rise: Kelvin::from_const(3.0),
        circulation_flow_over_return: Kelvin::from_const(2.0),
        circulation_collector_over_flow: Kelvin::from_const(10.0),
        circulation_failures_to_inhibit: 3,
        delta_t_high: Kelvin::from_const(50.0),
        delta_t_high_for: Seconds::new(1200),
        delta_t_high_store_rise: Kelvin::from_const(1.0),
        night_window: Seconds::new(1800),
        night_collector_rise: Kelvin::from_const(3.0),
        night_store_drop: Kelvin::from_const(0.5),
        // 21:00-03:00 UTC: dark all year in central Europe. The end is
        // what matters: the earliest sunrise in Munich, around midsummer,
        // is about 03:12 UTC (05:12 CEST); a collector warming in the sun
        // after that must not look like night circulation. (22:00-04:00
        // CET in winter, 23:00-05:00 CEST in summer.)
        night_from: match TimeOfDay::from_hm(21, 0) {
            Some(t) => t,
            None => TimeOfDay::MIDNIGHT,
        },
        night_to: match TimeOfDay::from_hm(3, 0) {
            Some(t) => t,
            None => TimeOfDay::MIDNIGHT,
        },
        swapped_after: Seconds::new(600),
        swapped_collector_over_store: Kelvin::from_const(5.0),
        swapped_margin: Kelvin::from_const(1.0),
        swapped_for: Seconds::new(300),
    };
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What the checks see in one cycle. Called **after** the supervisor, with
/// the duty that was actually applied: the checks judge what the pump did,
/// not what was asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorInputs<'a> {
    /// Monotonic seconds.
    pub now: Seconds,
    /// Local time of day.
    pub time_of_day: TimeOfDay,
    /// Whether the pump output was above 0 % this cycle.
    pub pump_on: bool,
    /// Collector (S1).
    pub collector: Reading,
    /// Store bottom (S2).
    pub store_bottom: Reading,
    /// Solar flow at the store (S4), if configured.
    pub flow: Option<Reading>,
    /// Solar return at the store (S5), if configured.
    pub ret: Option<Reading>,
    /// The ΔT the control used, if known.
    pub delta_t: Option<Kelvin>,
    /// Whether the store maximum blocked loading this cycle.
    pub store_max_reached: bool,
    /// Every configured sensor's reading, for the sensor alarm.
    pub sensors: &'a [Reading],
}

/// Active alarms and notices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Alarms {
    /// A sensor has no valid value: index into `MonitorInputs::sensors` of
    /// the first one, and its fault. Stays set until all sensors have been
    /// valid for `sensor_clear_after`.
    pub sensor: Option<(usize, SensorFault)>,
    /// Notice: the store maximum is reached.
    pub store_max: bool,
    /// The loop didn't react to the last pump start.
    pub no_circulation: bool,
    /// ΔT stayed far too high while the store didn't warm.
    pub delta_t_too_high: bool,
    /// Gravity circulation at night.
    pub night_circulation: bool,
    /// S4 and S5 look swapped.
    pub flow_return_swapped: bool,
}

impl Alarms {
    /// Any alarm (notices don't count).
    #[must_use]
    pub const fn any_alarm(&self) -> bool {
        self.sensor.is_some()
            || self.no_circulation
            || self.delta_t_too_high
            || self.night_circulation
            || self.flow_return_swapped
    }
}

/// The latched part of the monitor: what must survive a restart of the
/// daemon (milestone M2).
///
/// These alarms stay until the user acknowledges them; the pump inhibit
/// follows from `circulation_failures`. If a restart forgot them, a dead
/// pump would get three fresh starts after every reboot (or every
/// `docker restart`), and the alarm would silently disappear. The
/// timing state (the current run, the windows) is *not* part of it: it
/// starts fresh, like the control, because the time in between is
/// unknown.
///
/// The sensor alarm is not latched either: it clears by itself once the
/// sensors are valid, and the first cycle after a restart sees them anew.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Latched {
    /// Failed circulation checks in a row (the inhibit counts these).
    pub circulation_failures: u8,
    /// The no-circulation alarm.
    pub no_circulation: bool,
    /// The ΔT-too-high alarm.
    pub delta_t_too_high: bool,
    /// The night-circulation alarm.
    pub night_circulation: bool,
    /// The flow-and-return-swapped alarm.
    pub flow_return_swapped: bool,
}

impl Latched {
    /// Whether anything is latched (an alarm or a failure count).
    #[must_use]
    pub const fn any(&self) -> bool {
        self.circulation_failures > 0
            || self.no_circulation
            || self.delta_t_too_high
            || self.night_circulation
            || self.flow_return_swapped
    }
}

/// A temperature taken at a time, for "has it changed since".
#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Mark {
    at: Seconds,
    value: f32,
}

/// State carried between cycles. `Default` = nothing seen yet.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct MonitorState {
    /// Last sensor fault and when all sensors were last seen faulty.
    sensor: Option<(usize, SensorFault)>,
    sensor_bad_at: Seconds,
    /// Current run: start time and collector at the start.
    run_start: Option<Mark>,
    /// Current run: the flow at the start, if it had a value.
    run_flow_start: Option<f32>,
    /// Whether the current run already showed circulation (or got its verdict).
    run_judged: bool,
    /// While running: start of the current window, and whether it showed
    /// flow over return.
    window_start: Seconds,
    window_seen: bool,
    /// Failed starts in a row.
    circulation_failures: u8,
    no_circulation: bool,
    /// ΔT too high: since when above, and the store bottom then.
    high_since: Option<Mark>,
    delta_t_too_high: bool,
    /// Night circulation: start of the current window (collector, store).
    night_mark: Option<(Mark, f32)>,
    night_circulation: bool,
    /// Flow and return swapped: since when the pump runs, since when the
    /// flow has been below the return, and the alarm.
    on_since: Option<Seconds>,
    swapped_since: Option<Seconds>,
    flow_return_swapped: bool,
}

impl MonitorState {
    /// The latched alarms and the failure count, for saving.
    #[must_use]
    pub const fn latched(&self) -> Latched {
        Latched {
            circulation_failures: self.circulation_failures,
            no_circulation: self.no_circulation,
            delta_t_too_high: self.delta_t_too_high,
            night_circulation: self.night_circulation,
            flow_return_swapped: self.flow_return_swapped,
        }
    }

    /// Puts saved latched alarms back after a restart; everything else
    /// keeps its value (for a fresh state: nothing seen yet).
    #[must_use]
    pub const fn with_latched(self, l: Latched) -> Self {
        Self {
            circulation_failures: l.circulation_failures,
            no_circulation: l.no_circulation,
            delta_t_too_high: l.delta_t_too_high,
            night_circulation: l.night_circulation,
            flow_return_swapped: l.flow_return_swapped,
            ..self
        }
    }

    /// Clears the latched alarms (acknowledged by the user): no circulation,
    /// ΔT too high, night circulation, flow and return swapped, and the
    /// inhibit with them. The
    /// sensor alarm clears by itself once the sensors are valid.
    #[must_use]
    pub fn acknowledge(self) -> Self {
        Self {
            circulation_failures: 0,
            no_circulation: false,
            delta_t_too_high: false,
            night_circulation: false,
            flow_return_swapped: false,
            swapped_since: None,
            ..self
        }
    }
}

/// Whether `t` lies in the night window `from`..`to`, which wraps midnight
/// when `from` > `to`.
fn in_window(t: TimeOfDay, from: TimeOfDay, to: TimeOfDay) -> bool {
    if from <= to {
        t >= from && t < to
    } else {
        t >= from || t < to
    }
}

/// One cycle of the checks. Returns the new state, the active alarms, and
/// whether the pump must be **inhibited** (repeated no circulation), which
/// the daemon applies as "requested 0 %" in the next cycle, before the
/// supervisor.
#[must_use]
pub fn step(
    config: &MonitorConfig,
    state: MonitorState,
    inputs: &MonitorInputs<'_>,
) -> (MonitorState, Alarms, bool) {
    let mut s = state;
    let now = inputs.now;

    // --- Sensor fault: raised at once, cleared after a quiet time. -------
    let first_fault = inputs
        .sensors
        .iter()
        .enumerate()
        .find_map(|(i, r)| r.err().map(|f| (i, f)));
    if let Some(f) = first_fault {
        s.sensor = Some(f);
        s.sensor_bad_at = now;
    } else if s.sensor.is_some()
        && now.saturating_since(s.sensor_bad_at) >= config.sensor_clear_after
    {
        s.sensor = None;
    }

    let collector = inputs.collector.ok().map(Celsius::get);
    let store = inputs.store_bottom.ok().map(Celsius::get);
    let flow = inputs.flow.and_then(|r| r.ok()).map(Celsius::get);
    let ret = inputs.ret.and_then(|r| r.ok()).map(Celsius::get);
    // The circulation checks look at the warmer and the colder of S4 and
    // S5, not at which is which: with the two swapped (SW8, below) the
    // loop still circulates, and judging it by the labels would raise "no
    // circulation" and inhibit a working pump after three starts (the
    // simulation showed exactly that). Which way round they are is the
    // swapped check's question. In a working loop the flow is the warmer
    // one once heat arrives, so nothing changes for correctly fitted
    // sensors; a dead pump warms neither.
    let (hot, cold) = match (flow, ret) {
        (Some(f), Some(r)) => (Some(f.max(r)), Some(f.min(r))),
        (f, r) => (f, r),
    };

    // --- No circulation. -------------------------------------------------
    if config.circulation_window > Seconds::ZERO {
        if inputs.pump_on {
            if s.run_start.is_none() {
                // A start: remember the collector, judge this run later.
                s.run_start = collector.map(|value| Mark { at: now, value });
                s.run_flow_start = hot;
                s.run_judged = false;
            }
            if let (Some(start), false) = (s.run_start, s.run_judged) {
                let cooled = collector
                    .is_some_and(|c| c <= start.value - config.circulation_collector_drop.get());
                let flow_now = hot;
                let flow_warm = match (flow_now, store) {
                    (Some(f), Some(st)) => f >= st + config.circulation_flow_over_store.get(),
                    _ => false,
                };
                // The hot fluid arriving at the store warms the flow
                // sensor, even when it can't get 2 K above a warm store.
                let flow_rose = match (flow_now, s.run_flow_start) {
                    (Some(f), Some(f0)) => f >= f0 + config.circulation_flow_rise.get(),
                    _ => false,
                };
                if cooled || flow_warm || flow_rose {
                    // The loop reacts: this start is fine, the streak ends.
                    s.run_judged = true;
                    s.circulation_failures = 0;
                    s.window_start = now;
                    s.window_seen = false;
                } else if now.saturating_since(start.at) >= config.circulation_window {
                    s.run_judged = true;
                    s.circulation_failures = s.circulation_failures.saturating_add(1);
                    s.no_circulation = true;
                    s.window_start = now;
                    s.window_seen = false;
                }
            } else if s.run_judged {
                // While running, with flow and return sensors: flow over
                // return at least once per window.
                if let (Some(f), Some(r)) = (flow.and(hot), ret.and(cold)) {
                    let collector_close = collector
                        .is_some_and(|c| c - f <= config.circulation_collector_over_flow.get());
                    if f - r >= config.circulation_flow_over_return.get() && collector_close {
                        s.window_seen = true;
                    }
                    if now.saturating_since(s.window_start) >= config.circulation_window {
                        if s.window_seen {
                            s.circulation_failures = 0;
                        } else {
                            s.circulation_failures = s.circulation_failures.saturating_add(1);
                            s.no_circulation = true;
                        }
                        s.window_start = now;
                        s.window_seen = false;
                    }
                }
            }
        } else {
            // Pump off: the next "on" is a new start. A run shorter than
            // the window (anti-seize, a short cloud gap) gets no verdict.
            s.run_start = None;
            s.run_flow_start = None;
            s.run_judged = false;
        }
    }
    let inhibit = config.circulation_failures_to_inhibit > 0
        && s.circulation_failures >= config.circulation_failures_to_inhibit;

    // --- ΔT too high. ----------------------------------------------------
    if config.delta_t_high_for > Seconds::ZERO {
        match (inputs.pump_on, inputs.delta_t, store) {
            (true, Some(dt), Some(st)) if dt.get() > config.delta_t_high.get() => {
                let since = *s.high_since.get_or_insert(Mark { at: now, value: st });
                if now.saturating_since(since.at) >= config.delta_t_high_for {
                    if st - since.value < config.delta_t_high_store_rise.get() {
                        s.delta_t_too_high = true;
                    }
                    // Start a new observation window either way.
                    s.high_since = Some(Mark { at: now, value: st });
                }
            }
            _ => s.high_since = None,
        }
    }

    // --- Night circulation. ----------------------------------------------
    if config.night_window > Seconds::ZERO {
        let night = in_window(inputs.time_of_day, config.night_from, config.night_to);
        match (night && !inputs.pump_on, collector, store) {
            (true, Some(c), Some(st)) => {
                let (mark, store0) = *s.night_mark.get_or_insert((Mark { at: now, value: c }, st));
                if c - mark.value >= config.night_collector_rise.get()
                    && store0 - st >= config.night_store_drop.get()
                {
                    s.night_circulation = true;
                }
                if now.saturating_since(mark.at) >= config.night_window {
                    s.night_mark = Some((Mark { at: now, value: c }, st));
                }
            }
            _ => s.night_mark = None,
        }
    }

    // --- Flow and return swapped (SW8). -----------------------------------
    if config.swapped_after > Seconds::ZERO {
        if inputs.pump_on {
            let since = *s.on_since.get_or_insert(now);
            // Only a loop that carries heat can show it: running long
            // enough, the collector clearly above the store.
            let looks_swapped = now.saturating_since(since) >= config.swapped_after
                && match (collector, store, flow, ret) {
                    (Some(c), Some(st), Some(f), Some(r)) => {
                        c - st >= config.swapped_collector_over_store.get()
                            && f <= r - config.swapped_margin.get()
                    }
                    _ => false,
                };
            if looks_swapped {
                let from = *s.swapped_since.get_or_insert(now);
                if now.saturating_since(from) >= config.swapped_for {
                    s.flow_return_swapped = true;
                }
            } else {
                s.swapped_since = None;
            }
        } else {
            s.on_since = None;
            s.swapped_since = None;
        }
    }

    let alarms = Alarms {
        sensor: s.sensor,
        store_max: inputs.store_max_reached,
        no_circulation: s.no_circulation,
        delta_t_too_high: s.delta_t_too_high,
        night_circulation: s.night_circulation,
        flow_return_swapped: s.flow_return_swapped,
    };
    (s, alarms, inhibit)
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn c(v: f32) -> Reading {
        Ok(Celsius::from_const(v))
    }

    fn base(t: u64, on: bool, col: f32, store: f32) -> MonitorInputs<'static> {
        MonitorInputs {
            now: Seconds::new(t),
            time_of_day: TimeOfDay::from_hm(12, 0).unwrap(),
            pump_on: on,
            collector: c(col),
            store_bottom: c(store),
            flow: None,
            ret: None,
            delta_t: Some(Kelvin::from_const(col - store)),
            store_max_reached: false,
            sensors: &[],
        }
    }

    /// A sensor fault raises the alarm in the same cycle and clears 60 s
    /// after the last fault.
    #[test]
    fn sensor_alarm_at_once_clears_later() {
        let cfg = MonitorConfig::DEFAULT;
        let bad = [c(40.0), Err(SensorFault::OpenCircuit)];
        let good = [c(40.0), c(41.0)];
        let mut i = base(0, false, 30.0, 40.0);
        i.sensors = &bad;
        let (s, a, _) = step(&cfg, MonitorState::default(), &i);
        assert_eq!(a.sensor, Some((1, SensorFault::OpenCircuit)));
        assert!(a.any_alarm());
        i.sensors = &good;
        i.now = Seconds::new(59);
        let (s, a, _) = step(&cfg, s, &i);
        assert!(a.sensor.is_some());
        i.now = Seconds::new(60);
        let (_, a, _) = step(&cfg, s, &i);
        assert_eq!(a.sensor, None);
    }

    /// A working start: the collector cools by 3 K within the window, no
    /// alarm.
    #[test]
    fn circulation_seen_when_the_collector_cools() {
        let cfg = MonitorConfig::DEFAULT;
        let mut s = MonitorState::default();
        for t in 0..900 {
            // Collector drops from 60 to 55 °C over the first 4 minutes.
            let col = if t < 240 {
                60.0 - t as f32 / 48.0
            } else {
                55.0
            };
            let (ns, a, inhibit) = step(&cfg, s, &base(t, true, col, 45.0));
            s = ns;
            assert!(!a.no_circulation && !inhibit);
        }
    }

    /// Or the flow gets warmer than the store bottom (flow sensor).
    #[test]
    fn circulation_seen_at_the_flow_sensor() {
        let cfg = MonitorConfig::DEFAULT;
        let mut s = MonitorState::default();
        for t in 0..900 {
            let mut i = base(t, true, 60.0, 45.0);
            i.flow = Some(c(if t > 200 { 50.0 } else { 20.0 }));
            let (ns, a, _) = step(&cfg, s, &i);
            s = ns;
            assert!(!a.no_circulation);
        }
    }

    /// A weak start on a warm store: the collector settles 2 K above the
    /// store instead of cooling by 3 K, the flow never gets 2 K above the
    /// store, but it warms from 40.8 to 45.5 °C as the hot fluid arrives
    /// (the daemon's simulator, 1 Dec 2026). That is circulation.
    #[test]
    fn circulation_seen_when_the_flow_warms() {
        let cfg = MonitorConfig::DEFAULT;
        let mut s = MonitorState::default();
        for t in 0..900_u64 {
            #[allow(clippy::cast_precision_loss)]
            let x = (t as f32 / 600.0).min(1.0);
            let mut i = base(t, true, 50.4 - 1.9 * x, 46.2);
            i.flow = Some(c(40.8 + 4.7 * x));
            let (ns, a, _) = step(&cfg, s, &i);
            s = ns;
            assert!(!a.no_circulation, "alarm at {t} s");
        }
        // Without the new criterion the same start would fail.
        let old = MonitorConfig {
            circulation_flow_rise: Kelvin::from_const(100.0),
            ..cfg
        };
        let mut s = MonitorState::default();
        let mut alarm = false;
        for t in 0..900_u64 {
            #[allow(clippy::cast_precision_loss)]
            let x = (t as f32 / 600.0).min(1.0);
            let mut i = base(t, true, 50.4 - 1.9 * x, 46.2);
            i.flow = Some(c(40.8 + 4.7 * x));
            let (ns, a, _) = step(&old, s, &i);
            s = ns;
            alarm |= a.no_circulation;
        }
        assert!(alarm);
    }

    /// The latched part survives a save and restore unchanged, and the
    /// acknowledgement clears it.
    #[test]
    fn latched_round_trip() {
        let all = Latched {
            circulation_failures: 3,
            no_circulation: true,
            delta_t_too_high: true,
            night_circulation: true,
            flow_return_swapped: true,
        };
        // Every field on its own too: a field that with_latched forgot, or
        // that any() ignored, shows up here (mutation testing found both
        // untested, 8.5).
        let one = [
            Latched {
                circulation_failures: 1,
                ..Latched::default()
            },
            Latched {
                no_circulation: true,
                ..Latched::default()
            },
            Latched {
                delta_t_too_high: true,
                ..Latched::default()
            },
            Latched {
                night_circulation: true,
                ..Latched::default()
            },
            Latched {
                flow_return_swapped: true,
                ..Latched::default()
            },
        ];
        for l in core::iter::once(all).chain(one) {
            let s = MonitorState::default().with_latched(l);
            assert_eq!(s.latched(), l, "survives a restart: {l:?}");
            assert!(l.any(), "{l:?}");
            // Acknowledging clears all of it.
            assert_eq!(s.acknowledge().latched(), Latched::default());
        }
        assert!(!Latched::default().any());
    }

    /// SW8: a loop carrying heat (collector 15 K above the store) with
    /// the flow 3 K colder than the return raises "flow and return
    /// swapped" after 10 min running plus 5 min of it, not before, and
    /// never at a start or with the sensors the right way round. It
    /// inhibits nothing.
    #[test]
    fn flow_and_return_swapped() {
        let cfg = MonitorConfig::DEFAULT;
        let run = |flow: f32, ret: f32, col: f32| {
            let mut s = MonitorState::default();
            let mut first = None;
            for t in 0..1200 {
                let mut i = base(t, true, col, 45.0);
                i.flow = Some(c(flow));
                i.ret = Some(c(ret));
                let (n, a, inhibit) = step(&cfg, s, &i);
                assert!(!inhibit);
                s = n;
                if a.flow_return_swapped && first.is_none() {
                    first = Some(t);
                }
            }
            first
        };
        // Swapped: S4 47, S5 50. Looked at from 600 s, held for 300 s.
        assert_eq!(run(47.0, 50.0, 60.0), Some(900));
        // The right way round: never.
        assert_eq!(run(50.0, 47.0, 60.0), None);
        // A loop that carries no heat (collector only 3 K up): no verdict.
        assert_eq!(run(47.0, 50.0, 48.0), None);
        // Only 0.5 K colder: inside the margin.
        assert_eq!(run(49.5, 50.0, 60.0), None);
        // A break in the condition starts the 5 min again, and a stop
        // starts the 10 min again.
        let mut s = MonitorState::default();
        for t in 0..1000 {
            let mut i = base(t, t % 400 != 0 || t < 600, 60.0, 45.0);
            i.flow = Some(c(47.0));
            i.ret = Some(c(50.0));
            let (n, a, _) = step(&cfg, s, &i);
            s = n;
            assert!(!a.flow_return_swapped, "at {t}");
        }
    }

    /// A restored failure count keeps the inhibit: with three failures
    /// saved, the very first cycle after the restart inhibits the pump
    /// and shows the alarm, without three new failed starts.
    #[test]
    fn restored_failures_inhibit_at_once() {
        let cfg = MonitorConfig::default();
        let s = MonitorState::default().with_latched(Latched {
            circulation_failures: 3,
            no_circulation: true,
            ..Latched::default()
        });
        let (_, a, inhibit) = step(&cfg, s, &base(0, false, 20.0, 40.0));
        assert!(inhibit);
        assert!(a.no_circulation);
    }

    /// A stuck pump: the collector keeps rising, the flow stays cold. The
    /// alarm comes 10 minutes after the first start (and stays, latched);
    /// the third failed start in a row inhibits the pump, until the alarm
    /// is acknowledged.
    #[test]
    fn no_circulation_alarm_and_inhibit() {
        let cfg = MonitorConfig::DEFAULT;
        let mut s = MonitorState::default();
        let mut t = 0;
        for run in 1..=3 {
            let mut alarm_at = None;
            let mut inhibit_at = None;
            for k in 0..700 {
                let mut i = base(t, true, 60.0 + k as f32 / 60.0, 45.0);
                i.flow = Some(c(20.0));
                let (ns, a, inhibit) = step(&cfg, s, &i);
                s = ns;
                if a.no_circulation && alarm_at.is_none() {
                    alarm_at = Some(k);
                }
                if inhibit && inhibit_at.is_none() {
                    inhibit_at = Some(k);
                }
                t += 1;
            }
            if run == 1 {
                assert_eq!(alarm_at, Some(600));
            }
            assert_eq!(
                inhibit_at,
                if run == 3 { Some(600) } else { None },
                "run {run}"
            );
            // Pump off for a while between the starts.
            for _ in 0..120 {
                let (ns, _, _) = step(&cfg, s, &base(t, false, 60.0, 45.0));
                s = ns;
                t += 1;
            }
        }
        let s = s.acknowledge();
        let (_, a, inhibit) = step(&cfg, s, &base(t, false, 60.0, 45.0));
        assert!(!a.no_circulation && !inhibit);
    }

    /// While running, flow over return must show up once per window: a
    /// pump that stops turning mid-run is found within two windows.
    #[test]
    fn no_circulation_while_running() {
        let cfg = MonitorConfig::DEFAULT;
        let mut s = MonitorState::default();
        let mut first_alarm = None;
        for t in 0..3600 {
            // Circulating for 20 minutes (collector 55 °C, flow 8 K over
            // return), then stuck: the collector runs away, the pipes keep
            // their difference for a long time.
            let col = if t < 1200 {
                55.0
            } else {
                55.0 + (t - 1200) as f32 / 60.0
            };
            let mut i = base(t, true, col, 45.0);
            let (f, r) = (54.0, 46.0);
            i.flow = Some(c(f));
            i.ret = Some(c(r));
            let (ns, a, _) = step(&cfg, s, &i);
            s = ns;
            if a.no_circulation && first_alarm.is_none() {
                first_alarm = Some(t);
            }
        }
        let at = first_alarm.expect("no alarm");
        assert!((1200..=2400).contains(&at), "{at}");
    }

    /// A short run (anti-seize, 10 s) gets no verdict.
    #[test]
    fn short_runs_are_not_judged() {
        let cfg = MonitorConfig::DEFAULT;
        let mut s = MonitorState::default();
        for t in 0..10 {
            let (ns, _, _) = step(&cfg, s, &base(t, true, 20.0, 40.0));
            s = ns;
        }
        let (_, a, _) = step(&cfg, s, &base(10, false, 20.0, 40.0));
        assert!(!a.no_circulation);
    }

    /// ΔT of 60 K for 20 minutes with a store that doesn't warm: alarm.
    /// The same with a store warming by 2 K: no alarm.
    #[test]
    fn delta_t_too_high() {
        let cfg = MonitorConfig::DEFAULT;
        let mut s = MonitorState::default();
        let mut last = Alarms::default();
        for t in 0..1300 {
            let (ns, a, _) = step(&cfg, s, &base(t, true, 100.0, 40.0));
            s = ns;
            last = a;
        }
        assert!(last.delta_t_too_high);
        let mut s = MonitorState::default();
        for t in 0..1300 {
            let st = 40.0 + t as f32 / 600.0;
            let (ns, a, _) = step(&cfg, s, &base(t, true, st + 60.0, st));
            s = ns;
            last = a;
        }
        assert!(!last.delta_t_too_high);
    }

    /// At night with the pump off, a collector warming by 4 K while the
    /// store bottom cools by 1 K is gravity circulation; the same in the
    /// daytime is just the sun.
    #[test]
    fn night_circulation() {
        let cfg = MonitorConfig::DEFAULT;
        let run = |hour: u32| {
            let mut s = MonitorState::default();
            let mut last = Alarms::default();
            for k in 0..1800_u64 {
                let mut i = base(k, false, 10.0 + k as f32 / 450.0, 50.0 - k as f32 / 1800.0);
                i.time_of_day = TimeOfDay::from_hm(hour, 0).unwrap();
                let (ns, a, _) = step(&cfg, s, &i);
                s = ns;
                last = a;
            }
            last.night_circulation
        };
        assert!(run(2));
        assert!(!run(12));
    }

    /// The night window wraps midnight.
    #[test]
    fn night_window_wraps() {
        let from = TimeOfDay::from_hm(23, 0).unwrap();
        let to = TimeOfDay::from_hm(5, 0).unwrap();
        assert!(in_window(TimeOfDay::from_hm(23, 30).unwrap(), from, to));
        assert!(in_window(TimeOfDay::from_hm(2, 0).unwrap(), from, to));
        assert!(!in_window(TimeOfDay::from_hm(12, 0).unwrap(), from, to));
    }

    /// Every alarm counts on its own; the store-maximum notice doesn't.
    #[test]
    fn any_alarm_flag_by_flag() {
        let none = Alarms::default();
        assert!(!none.any_alarm());
        let notice = Alarms {
            store_max: true,
            ..none
        };
        assert!(!notice.any_alarm(), "a notice, not an alarm");
        for a in [
            Alarms {
                sensor: Some((0, SensorFault::OpenCircuit)),
                ..none
            },
            Alarms {
                no_circulation: true,
                ..none
            },
            Alarms {
                delta_t_too_high: true,
                ..none
            },
            Alarms {
                night_circulation: true,
                ..none
            },
            Alarms {
                flow_return_swapped: true,
                ..none
            },
        ] {
            assert!(a.any_alarm(), "{a:?}");
        }
    }

    /// Acknowledging clears the latched alarms and the swapped check's
    /// timer, and nothing else: a run in progress keeps being judged.
    #[test]
    fn acknowledge_clears_only_the_latched_part() {
        let mut s = MonitorState::default().with_latched(Latched {
            circulation_failures: 2,
            no_circulation: true,
            delta_t_too_high: true,
            night_circulation: true,
            flow_return_swapped: true,
        });
        s.swapped_since = Some(Seconds::new(5));
        s.run_start = Some(Mark {
            at: Seconds::new(1),
            value: 60.0,
        });
        s.window_start = Seconds::new(7);
        let a = s.acknowledge();
        assert_eq!(a.latched(), Latched::default());
        assert_eq!(a.swapped_since, None, "the swapped check starts over");
        assert_eq!(a.run_start, s.run_start, "the current run is kept");
        assert_eq!(a.window_start, Seconds::new(7));
    }

    /// The night window: `from` inclusive, `to` exclusive, wrapping or
    /// not; `from == to` is an empty window.
    #[test]
    fn night_window_edges() {
        let t = |h, m| TimeOfDay::from_hm(h, m).unwrap();
        // Not wrapping: 08:00-17:00.
        assert!(in_window(t(8, 0), t(8, 0), t(17, 0)));
        assert!(in_window(t(16, 59), t(8, 0), t(17, 0)));
        assert!(!in_window(t(17, 0), t(8, 0), t(17, 0)));
        assert!(!in_window(t(7, 59), t(8, 0), t(17, 0)));
        assert!(!in_window(t(23, 0), t(8, 0), t(17, 0)));
        // Wrapping: 23:00-05:00.
        assert!(in_window(t(23, 0), t(23, 0), t(5, 0)));
        assert!(in_window(t(0, 0), t(23, 0), t(5, 0)));
        assert!(in_window(t(4, 59), t(23, 0), t(5, 0)));
        assert!(!in_window(t(5, 0), t(23, 0), t(5, 0)));
        assert!(!in_window(t(22, 59), t(23, 0), t(5, 0)));
        // Empty.
        assert!(!in_window(t(9, 0), t(9, 0), t(9, 0)));
    }

    /// A check whose time is 0 is switched off: whatever happens, it never
    /// fires. Two hours of a dead pump (collector 100 °C, store 40 °C,
    /// flow colder than return, nothing moving), then a night with the
    /// pump off and the collector jumping while the store drops.
    #[test]
    fn switched_off_checks_never_fire() {
        let cfg = MonitorConfig {
            circulation_window: Seconds::ZERO,
            delta_t_high_for: Seconds::ZERO,
            night_window: Seconds::ZERO,
            swapped_after: Seconds::ZERO,
            ..MonitorConfig::DEFAULT
        };
        let mut s = MonitorState::default();
        for t in 0..7200 {
            let mut i = base(t, true, 100.0, 40.0);
            i.flow = Some(c(40.0));
            i.ret = Some(c(45.0));
            let (ns, a, inhibit) = step(&cfg, s, &i);
            s = ns;
            assert!(!a.any_alarm() && !inhibit, "second {t}: {a:?}");
        }
        for k in 0..600_u64 {
            // Every other second 5 K up on the roof and 1 K down in the
            // store: more than a night check needs, in one second.
            let up = k % 2 == 1;
            let (col, st) = if up { (15.0, 59.0) } else { (10.0, 60.0) };
            let mut i = base(7200 + k, false, col, st);
            i.time_of_day = TimeOfDay::from_hm(2, 0).unwrap();
            let (ns, a, _) = step(&cfg, s, &i);
            s = ns;
            assert!(!a.night_circulation, "second {k}");
        }
    }

    /// "Inhibit after 0 failures" means never: the alarm still comes,
    /// the pump is not held off.
    #[test]
    fn inhibit_after_zero_means_never() {
        let cfg = MonitorConfig {
            circulation_failures_to_inhibit: 0,
            ..MonitorConfig::DEFAULT
        };
        let mut s = MonitorState::default();
        let mut alarm = false;
        // Five dead starts of 15 minutes each.
        for t in 0..5 * 1800_u64 {
            let on = t % 1800 < 900;
            let (ns, a, inhibit) = step(&cfg, s, &base(t, on, 60.0, 40.0));
            s = ns;
            alarm |= a.no_circulation;
            assert!(!inhibit, "second {t}");
        }
        assert!(alarm, "the alarm itself still comes");
        assert!(s.circulation_failures >= 3);
    }

    /// While running, a flow only 1 K over the return (below the 2 K) is
    /// no circulation, however warm both pipes are.
    #[test]
    fn small_flow_over_return_is_no_circulation() {
        let cfg = MonitorConfig::DEFAULT;
        let mut s = MonitorState::default();
        let mut alarm = false;
        for t in 0..1800 {
            // The start is judged fine (the flow warms by 3 K), then the
            // pipes stay 1 K apart at 50/49 °C.
            let mut i = base(t, true, 55.0, 45.0);
            let f = if t < 60 { 46.0 } else { 50.0 };
            i.flow = Some(c(f));
            i.ret = Some(c(49.0));
            let (ns, a, _) = step(&cfg, s, &i);
            s = ns;
            alarm |= a.no_circulation;
        }
        assert!(alarm);
    }

    /// ΔT too high: "more than 50 K" and "the store warms by less than
    /// 1 K", both exclusive. Exactly 50 K never alarms; exactly 1 K of
    /// store rise doesn't either.
    #[test]
    fn delta_t_too_high_edges() {
        let cfg = MonitorConfig::DEFAULT;
        let run = |dt: f32, rise: f32| {
            let mut s = MonitorState::default();
            let mut alarm = false;
            for t in 0..1300_u64 {
                let st = if t < 1200 { 40.0 } else { 40.0 + rise };
                let mut i = base(t, true, st + dt, st);
                i.delta_t = Some(Kelvin::from_const(dt));
                let (ns, a, _) = step(&cfg, s, &i);
                s = ns;
                alarm |= a.delta_t_too_high;
            }
            alarm
        };
        assert!(!run(50.0, 0.0), "exactly 50 K is not more than 50 K");
        assert!(run(50.5, 0.0));
        assert!(!run(60.0, 1.0), "exactly 1 K of rise is enough");
        assert!(run(60.0, 0.5));
    }

    /// Night circulation needs both: the collector up by 3 K *and* the
    /// store down by 0.5 K (each inclusive). One of them alone is the
    /// weather or a hot-water draw.
    #[test]
    fn night_circulation_needs_both() {
        let cfg = MonitorConfig::DEFAULT;
        let run = |rise: f32, drop: f32| {
            let mut s = MonitorState::default();
            let mut alarm = false;
            for k in 0..900_u64 {
                let f = k as f32 / 600.0;
                let f = if f > 1.0 { 1.0 } else { f };
                let mut i = base(k, false, 10.0 + rise * f, 50.0 - drop * f);
                i.time_of_day = TimeOfDay::from_hm(2, 0).unwrap();
                let (ns, a, _) = step(&cfg, s, &i);
                s = ns;
                alarm |= a.night_circulation;
            }
            alarm
        };
        assert!(run(3.0, 0.5), "both, exactly at the limits");
        assert!(!run(3.0, 0.0), "the collector alone");
        assert!(!run(0.0, 0.5), "the store alone");
        assert!(!run(2.5, 0.5), "the collector short of 3 K");
        assert!(!run(3.0, 0.25), "the store short of 0.5 K");
    }
}
