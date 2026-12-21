//! From one control second to the web interface's [`Snapshot`].
//!
//! Kept apart from the loop so the mapping is one place and tested: the
//! web crate only sees plain data, never the control state.

use costos_core::{Celsius, Reading};
use costos_cycle::CycleOutput;
use costos_web::snapshot::{
    Control, Counters, EXTRA, HotWater, Mode, Pump, Sensor, Shadow, Snapshot,
};

use std::path::Path;
use std::time::Duration;

use crate::backend::Reference;
use crate::shadow::{Class, Totals};
use crate::{clock, metrics};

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
    /// The daemon's own problems ([`problems`]).
    pub problems: Vec<String>,
    /// The 1-Wire probes (`Backend::probes`), for the sensors page.
    pub probes: Vec<costos_web::snapshot::Probe>,
    /// Latched alarms or the inhibit, which a user can acknowledge.
    pub latched: bool,
    /// The metric samples wait for the clock.
    pub clock_waiting: bool,
    /// The store's volume and shape, from the settings in use (W6).
    pub store: &'a costos_config::Store,
    /// Manual mode, while active (`manual.rs`).
    pub manual: Option<costos_web::snapshot::Manual>,
}

/// A duration in words a person reads at a glance: "45 s", "7 min",
/// "2 h 13 min", "3 d 4 h".
pub fn human(d: Duration) -> String {
    let m = d.as_secs() / 60;
    let (days, hours, mins) = (m / 1440, (m / 60) % 24, m % 60);
    if m == 0 {
        format!("{} s", d.as_secs())
    } else if days > 0 {
        format!("{days} d {hours} h")
    } else if hours > 0 {
        format!("{hours} h {mins} min")
    } else {
        format!("{mins} min")
    }
}

/// About this much a day of compressed samples takes (`crate::buffer`:
/// 1.14 MB measured), for "room for about N more days".
pub const COMPRESSED_PER_DAY: f64 = 1.2 * 1024.0 * 1024.0;

/// The daemon's own problems, as the banners at the top of the web
/// interface say them (ARCHITECTURE 6.5):
///
/// | Problem | From | Why someone has to act |
/// |---|---|---|
/// | Clock not synchronized | held for [`clock::WARN_AFTER`] (`held_for`) | the metrics are held until it is; nothing reaches VictoriaMetrics |
/// | VictoriaMetrics unreachable | every request failed for [`metrics::UNREACHABLE_WARN`] | the samples wait in memory; at the limit the oldest are dropped |
///
/// `clock_set_file` is where to confirm a clock set by hand, as costosd
/// sees it; `in_docker`: that path is inside the container (`/data/…`),
/// so the hint points at the mounted directory on the host too.
#[must_use]
pub fn problems(
    held_for: Option<Duration>,
    clock_set_file: Option<&Path>,
    in_docker: bool,
    health: Option<&metrics::Health>,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(d) = held_for.filter(|d| *d >= clock::WARN_AFTER) {
        let held = health.map_or(0, |h| h.held);
        out.push(format!(
            "Clock not synchronized for {}: the metrics are held ({held} samples) and go to \
             VictoriaMetrics with the right times as soon as it is. Check the NTP daemon on the \
             Pi (chronyc tracking; timedatectl only where D-Bus is installed). Or set the clock by hand \
             (date -s \"YYYY-MM-DD HH:MM:SS\") and then confirm it on the web interface \
             (Settings -> Clock), or create the file {}.",
            human(d),
            clock_set_file.map_or_else(
                || clock::CLOCK_SET_FILE.to_owned(),
                |p| if in_docker {
                    format!(
                        "{} in the container, that is clock-set in the state directory mounted there",
                        p.display()
                    )
                } else {
                    p.display().to_string()
                }
            ),
        ));
    }
    if let Some(h) = health {
        if let Some(d) = h.failing_for.filter(|d| *d >= metrics::UNREACHABLE_WARN) {
            #[allow(clippy::cast_precision_loss)]
            let (mb, max_mb, room_days) = (
                h.bytes as f64 / (1024.0 * 1024.0),
                h.max_bytes as f64 / (1024.0 * 1024.0),
                h.max_bytes.saturating_sub(h.bytes) as f64 / COMPRESSED_PER_DAY,
            );
            out.push(format!(
                "VictoriaMetrics unreachable for {}{}: {} samples wait in memory ({mb:.1} MB of \
                 {max_mb:.0} MB, room for about {room_days:.0} more days), nothing is lost until \
                 then. Check the metrics address (Settings -> Installation) and that VictoriaMetrics runs \
                 (v1.114.0 or later).",
                human(d),
                h.last_error
                    .as_ref()
                    .map_or_else(String::new, |e| format!(" ({e})")),
                h.waiting,
            ));
        }
    }
    out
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
        (a.store_max, costos_web::snapshot::STORE_MAX_NOTICE),
        (a.no_circulation, "no circulation"),
        (a.delta_t_too_high, "ΔT too high"),
        (a.night_circulation, "circulation at night"),
        (
            a.flow_return_swapped,
            "flow and return sensors swapped? (S4 colder than S5 while the loop carries heat)",
        ),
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
            // What the supervisor was asked for: the control's request,
            // manual mode's duty, or 0 % while inhibited or tripped.
            requested_percent: out.requested.percent(),
            heat_w: out.heat_power_w.map(f32::round),
        },
        control: Control {
            delta_t: out.solar.delta_t.delta_t.map(|k| tenth(k.get())),
            delta_t_status: format!("{:?}", out.solar.delta_t.status),
            speed_status: format!("{:?}", out.solar.speed),
            anti_seize: format!("{:?}", out.solar.anti_seize),
            // Only a real "reached" (a store sensor fault has its own
            // alarm; see costos-cycle).
            store_max_reached: matches!(
                out.solar.store_max,
                costos_core::store_max::StoreMaxStatus::Reached
            ),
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
        problems: ctx.problems,
        probes: ctx.probes,
        latched: ctx.latched,
        clock_waiting: ctx.clock_waiting,
        store: ctx.store.clone(),
        manual: ctx.manual,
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
                problems: vec!["Clock not synchronized".into()],
                probes: Vec::new(),
                latched: false,
                clock_waiting: false,
                store: &costos_config::Store::default(),
                manual: None,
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
        assert_eq!(s.problems, ["Clock not synchronized"]);
    }

    /// The banners: none while all is well or still young; the clock after
    /// its warning time, with where to confirm a hand-set clock;
    /// VictoriaMetrics after a day, with the room left.
    #[test]
    fn problems_in_words() {
        let mb = 1024 * 1024;
        let health = |failing: Option<u64>| metrics::Health {
            failing_for: failing.map(Duration::from_secs),
            waiting: 97_200,
            held: 4_000,
            bytes: 12 * mb,
            max_bytes: 512 * mb,
            last_error: Some("connection refused".into()),
            dropped: 0,
        };
        assert!(problems(None, None, false, Some(&health(None))).is_empty());
        assert!(
            problems(
                Some(Duration::from_secs(60)),
                None,
                false,
                Some(&health(Some(3600)))
            )
            .is_empty(),
            "a minute of holding and an hour of failing are normal"
        );
        let file = Path::new("/data/clock-set");
        let p = problems(
            Some(Duration::from_secs(2 * 3600 + 13 * 60)),
            Some(file),
            false,
            Some(&health(Some(27 * 3600))),
        );
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].starts_with(
            "Clock not synchronized for 2 h 13 min: the metrics are held (4000 samples)"
        ));
        assert!(p[0].contains("create the file /data/clock-set"));
        assert!(p[1].starts_with(
            "VictoriaMetrics unreachable for 1 d 3 h (connection refused): 97200 samples"
        ));
        assert!(p[1].contains("12.0 MB of 512 MB, room for about 417 more days"));
        assert_eq!(human(Duration::from_secs(420)), "7 min");
        assert_eq!(human(Duration::from_secs(25)), "25 s");
        let docker = problems(Some(clock::WARN_AFTER), Some(file), true, None);
        assert!(
            docker[0].contains("/data/clock-set in the container"),
            "{docker:?}"
        );
    }
}
