//! What the web interface shows: one control second, as plain data.
//!
//! The daemon fills a [`Snapshot`] after every control second and hands it
//! to [`crate::Web::publish`]. The web side never touches the control
//! state itself: it only renders the latest snapshot. That keeps the
//! interface read-only by construction (slice 1, ARCHITECTURE 7.1) and
//! the control loop free of anything web-related. The same struct is the
//! JSON of `GET /api/status`.

use serde::Serialize;

/// Where the readings come from.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mode {
    /// The thermal model (`--sim`).
    Simulator {
        /// Simulated day of the run, from 0.
        day: u32,
    },
    /// Shadow mode: the BX Plus's readings, CoSTOS only decides.
    Shadow {
        /// vbus2influx endpoint.
        url: String,
    },
    /// CoSTOS's own sensors on the HAT (`--hat`, `--hat-sim`).
    Hat {
        /// The pump is driven (false: HAT + shadow, the BX controls).
        drive: bool,
        /// A simulated HAT.
        sim: bool,
    },
}

/// One sensor.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sensor {
    /// `S1` …
    pub label: &'static str,
    /// Its role (`collector`, `store bottom`, …).
    pub role: &'static str,
    /// °C, after the configured offset; `None` while faulty or not
    /// configured.
    pub celsius: Option<f32>,
    /// The fault, if any (`OpenCircuit`, `Stale`, …).
    pub fault: Option<String>,
    /// `false` if the sensor is not configured at all.
    pub configured: bool,
}

/// The solar pump.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pump {
    /// Applied duty, % (0 = off).
    pub percent: u8,
    /// What the control chain asked for before the supervisor, %.
    pub requested_percent: u8,
    /// Heat output into the store now, W.
    pub heat_w: Option<f32>,
}

/// The control functions' states, in words.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Control {
    /// Collector − store bottom, K.
    pub delta_t: Option<f32>,
    /// ΔT control status (`Running`, `Idle`, …).
    pub delta_t_status: String,
    /// Speed control status.
    pub speed_status: String,
    /// Anti-seize / purge status.
    pub anti_seize: String,
    /// The store maximum stops loading.
    pub store_max_reached: bool,
    /// Configured store maximum, °C.
    pub store_max_c: f32,
    /// Store content above its reference temperature, kWh (coarse, from
    /// S2 and S3).
    pub store_kwh: Option<f64>,
    /// Upper coil: S6 − S7, K (positive: the heat pump heats the store).
    pub upper_coil_dt: Option<f64>,
}

/// Counters since the start of the statistics.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Counters {
    /// Heat into the store, kWh.
    pub heat_kwh: f64,
    /// Pump running time, h.
    pub pump_hours: f64,
    /// Pump starts.
    pub starts: u64,
    /// Pump electricity, kWh.
    pub pump_kwh: f64,
    /// Hot-water draws (from S9/S10), if either is measured.
    pub hot_water: Option<HotWater>,
}

/// Hot-water draws, detected from S9/S10 (costosd `draw`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HotWater {
    /// A draw is in progress.
    pub drawing: bool,
    /// Draws finished today.
    pub draws_today: u32,
    /// Minutes drawn today (the running draw included).
    pub minutes_today: f64,
}

/// Shadow mode only: the BX's own decision and the agreement so far.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shadow {
    /// The BX's pump relay.
    pub bx_pump_on: Option<bool>,
    /// The BX's PWM speed, %.
    pub bx_percent: Option<u8>,
    /// Agreement today (on/off), %.
    pub agree_today_percent: f64,
    /// Differences today.
    pub differences_today: u64,
    /// This second: `BothOff`, `BothOn`, `OnlyCostos`, `OnlyBx`,
    /// `NoReference`.
    pub class: String,
}

/// Measured-only sensors: S6 … S10.
pub const EXTRA: usize = 5;

/// A 1-Wire probe on the HAT's buses, assigned or not, for the sensors
/// page (W2) and `/api/status`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Probe {
    /// ROM ID, `28-0123456789ab`.
    pub rom: String,
    /// The slot the running daemon reads it as (2 … 10), `None` if found
    /// but not assigned. A new assignment shows here after the restart
    /// that applies it.
    pub slot: Option<u8>,
    /// Its newest value, °C, as read (before its offset); `None` on a
    /// fault.
    pub celsius: Option<f32>,
    /// The fault, if any.
    pub fault: Option<String>,
    /// The clone check's verdict (`likely genuine`, `suspect`, `clone`,
    /// `not a DS18B20`); `None` until it has run.
    pub verdict: Option<String>,
    /// The clone family of Chris Petrich's survey, if recognised.
    pub family: Option<String>,
    /// The check's reasons.
    pub notes: Vec<String>,
    /// On a bus at the last scan (an assigned probe that isn't is
    /// missing).
    pub present: bool,
}

/// All temperatures of a second: S1 … S5 and the measured-only S6 … S10.
pub const TEMPS: usize = 5 + EXTRA;

/// One control second for the interface.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    /// The control second, Unix milliseconds (UTC; the pages show it in
    /// the zone the display settings ask for, `timefmt`).
    pub t_ms: i64,
    /// Simulator or shadow mode.
    pub mode: Mode,
    /// S1 collector, S2 store bottom, S3 store top, S4 flow, S5 return.
    pub sensors: [Sensor; 5],
    /// Measured only: S6 heat pump → store, S7 store → house, S8 house
    /// return, S9 cold water in, S10 hot water out (not configured where
    /// there are none: the simulator; S9/S10 only with the HAT).
    pub extra: [Sensor; EXTRA],
    /// The pump.
    pub pump: Pump,
    /// Control states.
    pub control: Control,
    /// Active safety interventions (supervisor), in words; empty = none.
    pub interventions: Vec<String>,
    /// Active alarms, in words; empty = none.
    pub alarms: Vec<String>,
    /// The monitor inhibits the pump (repeated "no circulation").
    pub inhibit: bool,
    /// The counters.
    pub counters: Counters,
    /// Shadow mode only.
    pub shadow: Option<Shadow>,
    /// Settings in use: revision and note.
    pub settings: String,
    /// Metrics push state, if enabled.
    pub metrics: Option<String>,
    /// Problems of the daemon itself that need someone to act (the clock
    /// not synchronized, VictoriaMetrics unreachable for a day), in words;
    /// shown as large banners above everything else. Empty = none.
    pub problems: Vec<String>,
    /// The 1-Wire probes (HAT only; empty otherwise).
    pub probes: Vec<Probe>,
    /// Something is latched that a user can acknowledge (no circulation,
    /// ΔT too high, night circulation, the inhibit; W3). Sensor faults
    /// clear by themselves and don't count.
    pub latched: bool,
    /// The metric samples are held until the clock is confirmed or
    /// synchronized (W3: the clock page offers the confirmation).
    pub clock_waiting: bool,
    /// The store's volume and shape from the settings in use, for the
    /// overview's drawing (W6; `crate::diagram`).
    pub store: costos_config::Store,
    /// Manual mode, while active (ARCHITECTURE 7.1); `None`: automatic.
    pub manual: Option<Manual>,
}

/// The text of the store-maximum notice in [`Snapshot::alarms`]: listed
/// with the alarms on the overview, but no alarm (MQTT leaves it out of
/// `alarm`, the mails of "Cleared:"). One constant, so the daemon and the
/// web side can't drift apart.
pub const STORE_MAX_NOTICE: &str = "store maximum reached";

/// Manual mode as the daemon runs it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Manual {
    /// The duty set, % (0 = held off).
    pub percent: u8,
    /// When it ends by itself, Unix milliseconds (UTC; shown in the
    /// display zone).
    pub until_ms: i64,
    /// Seconds left.
    pub remaining_s: u64,
    /// Who set it.
    pub by: String,
}

impl Snapshot {
    /// A plausible example (for tests and before the first second).
    #[must_use]
    pub fn example() -> Self {
        let s = |label, role, c: Option<f32>| Sensor {
            label,
            role,
            celsius: c,
            fault: None,
            configured: true,
        };
        Self {
            // 2026-07-10 10:00:00 UTC (12:00 in Munich, summer time).
            t_ms: 1_783_677_600_000,
            mode: Mode::Simulator { day: 0 },
            sensors: [
                s("S1", "collector", Some(68.4)),
                s("S2", "store bottom", Some(41.2)),
                s("S3", "store top", Some(55.0)),
                s("S4", "flow", Some(58.1)),
                s("S5", "return", Some(39.6)),
            ],
            extra: [
                s("S6", "to store", Some(35.2)),
                s("S7", "to house", Some(38.9)),
                s("S8", "house return", Some(29.4)),
                s("S9", "cold water", Some(11.8)),
                s("S10", "hot water", Some(48.3)),
            ],
            pump: Pump {
                percent: 42,
                requested_percent: 42,
                heat_w: Some(2480.0),
            },
            control: Control {
                delta_t: Some(27.2),
                delta_t_status: "Running".into(),
                speed_status: "Controlling".into(),
                anti_seize: "Pass".into(),
                store_max_reached: false,
                store_max_c: 90.0,
                store_kwh: Some(9.4),
                upper_coil_dt: Some(-3.7),
            },
            interventions: Vec::new(),
            alarms: Vec::new(),
            inhibit: false,
            counters: Counters {
                heat_kwh: 1234.5,
                pump_hours: 812.3,
                starts: 2051,
                pump_kwh: 21.4,
                hot_water: Some(HotWater {
                    drawing: false,
                    draws_today: 3,
                    minutes_today: 7.5,
                }),
            },
            shadow: None,
            settings: "revision 1 (first start: reference installation)".into(),
            metrics: None,
            problems: Vec::new(),
            probes: Vec::new(),
            latched: false,
            clock_waiting: false,
            store: costos_config::Store::default(),
            manual: None,
        }
    }
}
