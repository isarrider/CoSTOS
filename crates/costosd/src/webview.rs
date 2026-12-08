//! From one control second to the web interface's [`Snapshot`].
//!
//! Kept apart from the loop so the mapping is one place and tested: the
//! web crate only sees plain data, never the control state.

use costos_core::{Celsius, Reading};
use costos_cycle::CycleOutput;
use costos_web::snapshot::{
    Control, Counters, EXTRA, HotWater, Mode, Pump, Sensor, Shadow, Snapshot,
};

use crate::backend::Reference;
use crate::shadow::{Class, Totals};

/// Everything besides the cycle output that the overview shows.
pub struct Context<'a> {
    /// `HH:MM:SS` of the control second.
    pub time: String,
    /// Simulator or shadow mode.
    pub mode: Mode,
    /// Configured store maximum, °C.
    pub store_max: Celsius,
    /// Settings revision and note.
    pub settings: &'a str,
    /// Metrics push state, if enabled.
    pub metrics: Option<String>,
    /// Shadow mode: the BX's decision this second and today's totals.
    pub shadow: Option<(Option<Reference>, &'a Totals)>,
    /// S6..S10, measured only.
    pub extra: [Option<Reading>; EXTRA],
    /// Store content above its reference temperature, kWh.
    pub store_kwh: Option<f64>,
    /// Upper coil S6 − S7, K.
    pub upper_coil_dt: Option<f64>,
    /// Hot-water draws (drawing now, draws today, minutes today), if S9
    /// or S10 is measured.
    pub hot_water: Option<(bool, u32, f64)>,
}

/// Rounded to 0.1, the precision shown and sent everywhere (see
/// `metrics::decimals`): what the web page, `/api/status` and the history
/// get. The control works with the unrounded value.
fn tenth(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn sensor(label: &'static str, role: &'static str, r: Option<Reading>) -> Sensor {
    match r {
        None => Sensor {
            label,
            role,
            celsius: None,
            fault: None,
            configured: false,
        },
        Some(Ok(c)) => Sensor {
            label,
            role,
            celsius: Some(tenth(c.get())),
            fault: None,
            configured: true,
        },
        Some(Err(f)) => Sensor {
            label,
            role,
            celsius: None,
            fault: Some(format!("{f:?}")),
            configured: true,
        },
    }
}

/// The snapshot of one control second.
#[must_use]
pub fn snapshot(out: &CycleOutput, ctx: Context<'_>) -> Snapshot {
    let r = &out.readings;
    let i = out.interventions;
    let mut interventions = Vec::new();
    for (on, text) in [
        (i.collector_emergency, "collector emergency stop"),
        (i.store_emergency, "store emergency stop"),
        (i.min_off_time, "minimum off time"),
        (i.sensor_unknown, "sensor fault: pump held off"),
    ] {
        if on {
            interventions.push(text.to_owned());
        }
    }
    let a = out.alarms;
    let mut alarms = Vec::new();
    if let Some((i, fault)) = a.sensor {
        // The index counts the configured sensors only, in the order
        // costos-cycle lists them (S1, S2, then S3..S5 where configured).
        let r = &out.readings;
        let names: Vec<&str> = [
            ("S1", true),
            ("S2", true),
            ("S3", r.store_top.is_some()),
            ("S4", r.flow.is_some()),
            ("S5", r.ret.is_some()),
        ]
        .into_iter()
        .filter_map(|(n, configured)| configured.then_some(n))
        .collect();
        let name = names.get(i).copied().unwrap_or("a sensor");
        alarms.push(format!("sensor fault: {name} {fault:?}"));
    }
    for (on, text) in [
        (a.store_max, "store maximum reached"),
        (a.no_circulation, "no circulation"),
        (a.delta_t_too_high, "ΔT too high"),
        (a.night_circulation, "circulation at night"),
    ] {
        if on {
            alarms.push(text.to_owned());
        }
    }
    let c = out.counters;
    #[allow(clippy::cast_precision_loss)]
    let counters = Counters {
        heat_kwh: c.heat_wh as f64 / 1000.0,
        pump_hours: c.pump_seconds as f64 / 3600.0,
        starts: c.starts,
        pump_kwh: c.pump_wh as f64 / 1000.0,
        hot_water: ctx.hot_water.map(|(drawing, n, min)| HotWater {
            drawing,
            draws_today: n,
            minutes_today: (min * 10.0).round() / 10.0,
        }),
    };
    let shadow = ctx.shadow.map(|(bx, day)| Shadow {
        bx_pump_on: bx.map(|b| b.pump_on),
        bx_percent: bx.map(|b| b.speed_percent),
        agree_today_percent: (day.agree_percent() * 10.0).round() / 10.0,
        differences_today: day.episodes,
        class: format!("{:?}", Class::of(out.duty.percent() > 0, bx)),
    });
    Snapshot {
        time: ctx.time,
        mode: ctx.mode,
        sensors: [
            sensor("S1", "collector", Some(r.collector)),
            sensor("S2", "store bottom", Some(r.store_bottom)),
            sensor("S3", "store top", r.store_top),
            sensor("S4", "flow", r.flow),
            sensor("S5", "return", r.ret),
        ],
        extra: {
            let [e6, e7, e8, e9, e10] = ctx.extra;
            [
                sensor("S6", "to store", e6),
                sensor("S7", "to house", e7),
                sensor("S8", "house return", e8),
                sensor("S9", "cold water", e9),
                sensor("S10", "hot water", e10),
            ]
        },
        pump: Pump {
            percent: out.duty.percent(),
            requested_percent: out.solar.requested.percent(),
            heat_w: out.heat_power_w.map(f32::round),
        },
        control: Control {
            delta_t: out.solar.delta_t.delta_t.map(|k| tenth(k.get())),
            delta_t_status: format!("{:?}", out.solar.delta_t.status),
            speed_status: format!("{:?}", out.solar.speed),
            anti_seize: format!("{:?}", out.solar.anti_seize),
            store_max_reached: !out.solar.store_max.allows_loading(),
            store_max_c: ctx.store_max.get(),
            store_kwh: ctx.store_kwh.map(|k| (k * 100.0).round() / 100.0),
            upper_coil_dt: ctx.upper_coil_dt.map(|k| (k * 10.0).round() / 10.0),
        },
        interventions,
        alarms,
        inhibit: out.inhibit,
        counters,
        shadow,
        settings: ctx.settings.to_owned(),
        metrics: ctx.metrics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_a_control_second() {
        let cfg = costos_sim::Scenario::summer_day().cycle_config();
        let raw = costos_cycle::Readings {
            collector: Ok(Celsius::from_const(60.0)),
            store_bottom: Ok(Celsius::from_const(40.0)),
            store_top: Some(Ok(Celsius::from_const(45.0))),
            flow: Some(Err(costos_core::SensorFault::Stale)),
            ret: None,
        };
        let (_, out) = costos_cycle::step(
            &cfg,
            costos_cycle::CycleState::default(),
            costos_core::Seconds::new(0),
            costos_core::TimeOfDay::MIDNIGHT,
            &raw,
        );
        let day = Totals::default();
        let s = snapshot(
            &out,
            Context {
                time: "00:00:00".into(),
                mode: Mode::Shadow {
                    url: "http://x/".into(),
                },
                store_max: Celsius::from_const(90.0),
                settings: "revision 1",
                metrics: None,
                shadow: Some((None, &day)),
                extra: [Some(Ok(Celsius::from_const(35.0))), None, None, None, None],
                store_kwh: Some(12.3),
                upper_coil_dt: None,
                hot_water: Some((true, 2, 5.25)),
            },
        );
        assert_eq!(s.sensors[0].celsius, Some(60.0));
        assert_eq!(s.sensors[3].fault.as_deref(), Some("Stale"));
        assert!(!s.sensors[4].configured);
        // Named by its sensor, not the index into the configured ones.
        assert!(
            s.alarms.iter().any(|a| a == "sensor fault: S4 Stale"),
            "{:?}",
            s.alarms
        );
        assert_eq!(s.shadow.unwrap().class, "NoReference");
        assert_eq!(s.extra[0].celsius, Some(35.0));
        assert!(!s.extra[1].configured);
        let hw = s.counters.hot_water.unwrap();
        assert!(hw.drawing && hw.draws_today == 2 && (hw.minutes_today - 5.3).abs() < 1e-9);
    }
}
