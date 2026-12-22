//! `costos-config`: the CoSTOS settings document.
//!
//! **What it is.** All settings of one installation in one JSON document
//! ([`Settings`]), in plain units a person can read and edit: temperatures
//! in °C (`_c`), differences in K (`_k`), durations in seconds (`_s`),
//! times of day as `"HH:MM"`. The daemon converts it into the
//! [`costos_cycle::CycleConfig`] the control runs on, and only a document
//! that passes **every** check of the control crates is ever used
//! ([`Settings::to_cycle_config`]).
//!
//! **Why a document with revisions** ([`store`]). Every change, from the
//! web interface or by hand, is saved as a new numbered revision; nothing
//! is overwritten. That gives a history of who changed what when (with a
//! note), a one-click way back to an earlier revision, and protection
//! against a half-written file: each revision is written to a temporary
//! file, flushed to the SD card and only then renamed into place, so after
//! a power cut the directory holds either the old or the new revision,
//! never a torn one. If the newest revision should still be unreadable
//! (a dying SD card), the daemon falls back to the newest one that reads
//! and validates.
//!
//! **Strict on purpose.** Unknown fields are rejected (a typo such as
//! `"of_k"` must not silently fall back to a default), and every field
//! must be present: the daemon and the web interface always write the
//! whole document, so a missing field means the file was damaged or
//! edited wrongly, and that must be noticed, not papered over.
//!
//! **Two sets of defaults.**
//! - [`Settings::generic`]: the defaults of the control crates, for an
//!   unknown installation.
//! - [`Settings::reference`]: the reference installation as measured
//!   (ARCHITECTURE 8.1, 8.4, 11): ΔT 5 / 2 K like its BX, store maximum
//!   90 °C, the calibrated flow table and the S1 offset of +8 K.
//!
//! `std` crate (files, JSON); it is not part of the `no_std` set.

pub mod atomic;
pub mod diff;
pub mod display;
pub mod installation;
pub mod mail;
pub mod mqtt;
pub mod store;

use std::fmt;

use costos_core::anti_seize::AntiSeizeConfig;
use costos_core::delta_t::DeltaTConfig;
use costos_core::heat::{FlowSource, HeatConfig};
use costos_core::monitor::MonitorConfig;
use costos_core::solar::SolarConfig;
use costos_core::speed::{SpeedConfig, SpeedMode};
use costos_core::start_profile::StartProfile;
use costos_core::store_max::StoreMaxConfig;
use costos_core::{Celsius, Duty, Kelvin, PlausibleRange, Seconds, TimeOfDay};
use costos_cycle::{CycleConfig, CycleConfigError, Offsets};
use costos_safety::SafetyConfig;
use serde::{Deserialize, Serialize};

/// Version of the document format. Raised when a field changes meaning;
/// a document of another version is rejected rather than guessed at.
pub const FORMAT: u32 = 8;

/// The whole settings document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Must be [`FORMAT`].
    pub format: u32,
    /// Switch-on/off differences (ARCHITECTURE 6.2, ΔT control).
    pub delta_t: DeltaT,
    /// Store maximum.
    pub store_max: StoreMax,
    /// Speed control.
    pub speed: Speed,
    /// Anti-seize run and purge.
    pub anti_seize: AntiSeize,
    /// Safety supervisor (limits can only be lowered below the hard ones).
    pub safety: Safety,
    /// Plausibility checks.
    pub monitor: Monitor,
    /// Heat quantity and statistics.
    pub heat: Heat,
    /// The collector sensor's correction, K added to its readings
    /// (positive = it reads low). S2–S10 are 1-Wire probes; their offsets
    /// travel with each probe in `installation.onewire`.
    pub offsets: SensorOffsets,
    /// Use S4/S5 for the flow/return switch-off (like the reference BX).
    pub flow_return_switch_off: bool,
    /// The store, for its energy content (display and metrics only; the
    /// control doesn't use it).
    pub store: Store,
    /// Addresses, recording, PWM frequency and the 1-Wire probes
    /// ([`installation`]).
    pub installation: installation::Installation,
    /// Alarm mails ([`mail`], ARCHITECTURE 6.7); off by default.
    pub mail: mail::Mail,
    /// Values on an MQTT broker with Home Assistant discovery ([`mqtt`],
    /// ARCHITECTURE 6.4); off until switched on.
    pub mqtt: mqtt::Mqtt,
    /// How times are shown ([`display`]): CoSTOS works in UTC, people
    /// read their own zone.
    pub display: display::Display,
}

/// The store: its volume for the energy content, and its shape for the
/// overview's drawing (W6). Display and metrics only: the control never
/// uses any of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Store {
    /// Water volume, litres (50–5000).
    pub volume_l: f32,
    /// Content counts from this temperature (typically the cold water),
    /// °C (0–60).
    pub reference_c: f32,
    /// Height of the vessel, mm (500–3000), floor to top.
    pub height_mm: u32,
    /// Diameter without insulation, mm (300–2000).
    pub diameter_mm: u32,
    /// The solar coil's connections, mm above the floor: the fluid comes
    /// in at `top_mm` and leaves at `bottom_mm`.
    pub solar_coil: Coil,
    /// A second coil above it (a heat pump or boiler heating the store,
    /// S6/S7 at its connections), or none.
    pub heating_coil: HeatingCoil,
    /// S2's sleeve (store bottom), mm above the floor.
    pub s2_mm: u32,
    /// S3's sleeve (store top), mm above the floor.
    pub s3_mm: u32,
}

/// A coil's two connections, mm above the floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coil {
    /// The lower connection.
    pub bottom_mm: u32,
    /// The upper connection.
    pub top_mm: u32,
}

/// The second coil, if the store has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HeatingCoil {
    /// Only the solar coil: the heating circuit (S6–S8) is not drawn.
    None,
    /// In at `bottom_mm`, out at `top_mm` (heating water rises through
    /// it, the opposite of the solar coil).
    Coil {
        /// The lower connection (in), mm.
        bottom_mm: u32,
        /// The upper connection (out), mm.
        top_mm: u32,
    },
}

impl Default for Store {
    /// The reference store: TWL KER-2 800 (installation.md), counted from
    /// 20 °C: 1845 mm high, Ø 790 mm, solar coil 300–810 mm, heat-pump coil
    /// 1060–1380 mm, S2 at 560 mm and S3 at 1270 mm.
    fn default() -> Self {
        Self {
            volume_l: 800.0,
            reference_c: 20.0,
            height_mm: 1845,
            diameter_mm: 790,
            solar_coil: Coil {
                bottom_mm: 300,
                top_mm: 810,
            },
            heating_coil: HeatingCoil::Coil {
                bottom_mm: 1060,
                top_mm: 1380,
            },
            s2_mm: 560,
            s3_mm: 1270,
        }
    }
}

impl Store {
    /// Checks the store section: volume and reference temperature in
    /// their ranges, the shape plausible (every height inside the vessel,
    /// each coil's lower connection below its upper one, the heating coil
    /// above the solar coil, S2 below S3). The message names the field.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let bad = |m: String| Err(ConfigError::Store(m));
        if !(50.0..=5000.0).contains(&self.volume_l) {
            return Err(ConfigError::Value("store.volume_l"));
        }
        if !(0.0..=60.0).contains(&self.reference_c) {
            return Err(ConfigError::Value("store.reference_c"));
        }
        if !(500..=3000).contains(&self.height_mm) {
            return bad("store.height_mm: 500-3000 mm".into());
        }
        if !(300..=2000).contains(&self.diameter_mm) {
            return bad("store.diameter_mm: 300-2000 mm".into());
        }
        let h = self.height_mm;
        let inside = |name: &str, mm: u32| {
            if mm < h {
                Ok(())
            } else {
                Err(ConfigError::Store(format!(
                    "store.{name}: {mm} mm is not inside the {h} mm high store"
                )))
            }
        };
        let c = self.solar_coil;
        inside("solar_coil.top_mm", c.top_mm)?;
        if c.bottom_mm >= c.top_mm {
            return bad(
                "store.solar_coil: the lower connection must be below the upper one".into(),
            );
        }
        if let HeatingCoil::Coil { bottom_mm, top_mm } = self.heating_coil {
            inside("heating_coil.top_mm", top_mm)?;
            if bottom_mm >= top_mm {
                return bad(
                    "store.heating_coil: the lower connection must be below the upper one".into(),
                );
            }
            if bottom_mm < c.top_mm {
                return bad("store.heating_coil: must sit above the solar coil".into());
            }
        }
        inside("s2_mm", self.s2_mm)?;
        inside("s3_mm", self.s3_mm)?;
        if self.s2_mm >= self.s3_mm {
            return bad("store.s2_mm: S2 (store bottom) must sit below S3 (store top)".into());
        }
        Ok(())
    }

    /// kWh per K of the store's mean temperature (water, 4.18 MJ/m³K).
    #[must_use]
    pub fn kwh_per_k(&self) -> f64 {
        f64::from(self.volume_l) * 4.18 / 3600.0
    }

    /// Energy content above the reference temperature, kWh, from the mean
    /// of the store sensors (with only two sensors, S2 and S3, a coarse
    /// estimate; good for trends and losses, not for exact balances).
    #[must_use]
    pub fn content_kwh(&self, mean_c: f64) -> f64 {
        self.kwh_per_k() * (mean_c - f64::from(self.reference_c))
    }
}

/// ΔT control.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeltaT {
    /// Switch-on difference collector − store bottom.
    pub on_k: f32,
    /// Switch-off difference.
    pub off_k: f32,
    /// Minimum run time after a start.
    pub min_run_s: u64,
    /// Collector minimum, `null` = none.
    pub collector_min_c: Option<f32>,
}

/// Store maximum.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreMax {
    /// Store maximum (20–90 °C).
    pub max_c: f32,
    /// Loading resumes below `max_c − hysteresis_k`.
    pub hysteresis_k: f32,
}

/// How the pump gets to a higher speed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Profile {
    /// Straight to 100 %.
    Kick,
    /// Up in steps of `percent_per_second`.
    Ramp {
        /// Step per second, %.
        percent_per_second: u8,
    },
    /// Kick for the start, ramp for later changes.
    SoftKick {
        /// Step per second, %.
        percent_per_second: u8,
    },
}

impl Profile {
    fn to_core(self) -> StartProfile {
        match self {
            Self::Kick => StartProfile::Kick,
            Self::Ramp { percent_per_second } => StartProfile::Ramp { percent_per_second },
            Self::SoftKick { percent_per_second } => StartProfile::SoftKick { percent_per_second },
        }
    }

    fn from_core(p: StartProfile) -> Self {
        match p {
            StartProfile::Kick => Self::Kick,
            StartProfile::Ramp { percent_per_second } => Self::Ramp { percent_per_second },
            StartProfile::SoftKick { percent_per_second } => Self::SoftKick { percent_per_second },
        }
    }
}

/// How the speed follows the ΔT.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mode {
    /// PI controller on ΔT.
    Pi {
        /// Proportional gain, % per K.
        kp: f32,
        /// Integral gain, % per K·s.
        ki: f32,
    },
    /// BX-like steps.
    Steps {
        /// Step, %.
        step_percent: u8,
        /// Time between steps.
        interval_s: u64,
        /// Dead band around the setpoint.
        band_k: f32,
    },
}

/// Speed control.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speed {
    /// ΔT the speed control aims for.
    pub setpoint_k: f32,
    /// Lowest running speed, %.
    pub min_percent: u8,
    /// Highest speed, %.
    pub max_percent: u8,
    /// Controller.
    pub mode: Mode,
    /// Start profile of the pump.
    pub profile: Profile,
    /// Time at full speed after a start.
    pub kick_s: u64,
}

/// Anti-seize run and purge. A duration of 0 switches that part off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AntiSeize {
    /// Idle time after which the anti-seize run is due.
    pub idle_limit_s: u64,
    /// Earliest start, `"HH:MM"` local time.
    pub start: String,
    /// How long after `start` it may still start.
    pub window_s: u64,
    /// Length of the run at 100 %; 0 = off.
    pub run_s: u64,
    /// Time without 100 % after which the next start purges.
    pub purge_interval_s: u64,
    /// Length of the purge at 100 %; 0 = off.
    pub purge_s: u64,
}

/// Safety supervisor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Safety {
    /// Collector emergency stop (at most 130 °C).
    pub collector_emergency_c: f32,
    /// Store emergency stop (at most 95 °C).
    pub store_emergency_c: f32,
    /// Cooling needed before an emergency releases.
    pub restart_hysteresis_k: f32,
    /// Minimum off time after a stop.
    pub min_off_s: u64,
}

/// Plausibility checks (see `costos_core::monitor` for each one).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)] // one-to-one with `MonitorConfig`, documented there
pub struct Monitor {
    pub sensor_clear_after_s: u64,
    pub circulation_window_s: u64,
    pub circulation_collector_drop_k: f32,
    pub circulation_flow_over_store_k: f32,
    pub circulation_flow_rise_k: f32,
    pub circulation_flow_over_return_k: f32,
    pub circulation_collector_over_flow_k: f32,
    pub circulation_failures_to_inhibit: u8,
    pub delta_t_high_k: f32,
    pub delta_t_high_for_s: u64,
    pub delta_t_high_store_rise_k: f32,
    pub night_window_s: u64,
    pub night_collector_rise_k: f32,
    pub night_store_drop_k: f32,
    /// `"HH:MM"`.
    pub night_from: String,
    /// `"HH:MM"`.
    pub night_to: String,
    pub swapped_after_s: u64,
    pub swapped_collector_over_store_k: f32,
    pub swapped_margin_k: f32,
    pub swapped_for_s: u64,
}

/// Where the flow for the heat quantity comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Flow {
    /// The same flow at every speed, l/min.
    Fixed {
        /// l/min.
        l_per_min: f32,
    },
    /// Flow at 0, 10, …, 100 % (11 values), l/min.
    Table {
        /// l/min.
        l_per_min: [f32; 11],
    },
}

/// Heat quantity and statistics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heat {
    /// Flow source.
    pub flow: Flow,
    /// Glycol share, % by volume.
    pub glycol_percent: f32,
    /// Pump power at the lowest speed, W.
    pub pump_base_w: f32,
    /// Extra pump power at 100 % (grows with duty²), W.
    pub pump_extra_w: f32,
    /// "Collector hot" counts above this.
    pub collector_hot_c: f32,
}

/// The Pt1000's offset. The 1-Wire probes carry theirs in
/// `installation.onewire`, keyed by ROM ID, so a replacement probe never
/// inherits the old one's correction ([`installation`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensorOffsets {
    /// S1, the collector, K.
    pub collector_k: f32,
}

/// Why a settings document can't be used. Names the field, so the web
/// interface and the log can say exactly what is wrong.
#[derive(Clone, Debug, PartialEq)]
pub enum ConfigError {
    /// `format` is not [`FORMAT`].
    Format(u32),
    /// A number is not a valid value (NaN, infinite, out of the physical
    /// range, duty above 100 %, …).
    Value(&'static str),
    /// A time of day is not `"HH:MM"`.
    TimeOfDay(&'static str),
    /// The control crates rejected the combination.
    Cycle(CycleConfigError),
    /// The installation section is not usable; the text names the field
    /// and, for a probe, its ROM ID.
    Installation(String),
    /// The store section's shape is not plausible; the text names the
    /// field.
    Store(String),
    /// The mail section is not usable; the text names the field.
    Mail(String),
    /// The MQTT section is not usable; the text names the field.
    Mqtt(String),
    /// The display section is not usable (an unknown time zone).
    Display(String),
}

/// What the control's own check says, in words a settings page can show
/// (each names the fields to look at). One arm per variant, so a new
/// variant fails to compile here until it has its sentence.
#[must_use]
pub const fn cycle_message(e: CycleConfigError) -> &'static str {
    use costos_core::anti_seize::AntiSeizeConfigError as A;
    use costos_core::delta_t::DeltaTConfigError as D;
    use costos_core::solar::SolarConfigError as S;
    use costos_core::speed::SpeedConfigError as P;
    use costos_core::start_profile::StartProfileError as R;
    use costos_core::store_max::StoreMaxConfigError as M;
    use costos_safety::SafetyConfigError as F;
    match e {
        CycleConfigError::Solar(S::DeltaT(D::OnNotPositive)) => {
            "delta_t.on_k: the switch-on ΔT must be above 0 K"
        }
        CycleConfigError::Solar(S::DeltaT(D::OffNotBelowOn)) => {
            "delta_t.off_k: the switch-off ΔT must be below the switch-on ΔT"
        }
        CycleConfigError::Solar(S::StoreMax(M::MaxOutOfRange)) => {
            "store_max.max_c: the store maximum must be 20-90 °C"
        }
        CycleConfigError::Solar(S::StoreMax(M::HysteresisOutOfRange)) => {
            "store_max.hysteresis_k: above 0 K and below 20 K"
        }
        CycleConfigError::Solar(S::Speed(P::SetpointNotPositive)) => {
            "speed.setpoint_k: the ΔT the speed aims for must be above 0 K"
        }
        CycleConfigError::Solar(S::Speed(P::BadRange)) => {
            "speed.min_percent / max_percent: the lowest speed must be above 0 % and not above the highest"
        }
        CycleConfigError::Solar(S::Speed(P::BadGain)) => {
            "speed.mode: the PI gains must be 0 or more"
        }
        CycleConfigError::Solar(S::Speed(P::BadSteps)) => {
            "speed.mode: steps of 1-100 %, an interval above 0 s and a band of 0 K or more"
        }
        CycleConfigError::Solar(S::AntiSeize(A::WindowEmpty)) => {
            "anti_seize.window_s: the start window must be longer than 0"
        }
        CycleConfigError::Solar(S::AntiSeize(A::WindowCrossesMidnight)) => {
            "anti_seize.start / window_s: the start window must end before midnight"
        }
        CycleConfigError::Solar(
            S::AntiSeize(A::Profile(R::StepOutOfRange)) | S::Speed(P::Profile(R::StepOutOfRange)),
        ) => "speed.profile: a ramp of 1-100 % per second",
        CycleConfigError::Solar(S::ProfileMismatch) => {
            "speed.profile: the speed control and the anti-seize run must use the same start profile"
        }
        CycleConfigError::Safety(F::CollectorAboveHardLimit) => {
            "safety.collector_emergency_c: at most 130 °C"
        }
        CycleConfigError::Safety(F::StoreAboveHardLimit) => {
            "safety.store_emergency_c: at most 95 °C"
        }
        CycleConfigError::Safety(F::HysteresisNotPositive) => {
            "safety.restart_hysteresis_k: must be above 0 K"
        }
        CycleConfigError::OffsetTooLarge => "an offset is larger than ±20 K",
        CycleConfigError::GainOutOfRange => "a gain is outside 0.9 to 1.1",
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(v) => write!(f, "document format {v}, this program reads {FORMAT}"),
            Self::Value(field) => write!(f, "{field}: not a valid value"),
            Self::TimeOfDay(field) => write!(f, "{field}: expected \"HH:MM\""),
            Self::Cycle(e) => f.write_str(cycle_message(*e)),
            Self::Installation(msg)
            | Self::Store(msg)
            | Self::Mail(msg)
            | Self::Mqtt(msg)
            | Self::Display(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ConfigError {}

fn kelvin(v: f32, field: &'static str) -> Result<Kelvin, ConfigError> {
    Kelvin::new(v).ok_or(ConfigError::Value(field))
}

fn celsius(v: f32, field: &'static str) -> Result<Celsius, ConfigError> {
    Celsius::new(v).ok_or(ConfigError::Value(field))
}

fn duty(v: u8, field: &'static str) -> Result<Duty, ConfigError> {
    Duty::new(v).ok_or(ConfigError::Value(field))
}

fn finite(v: f32, field: &'static str) -> Result<f32, ConfigError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(ConfigError::Value(field))
    }
}

/// `"HH:MM"` → [`TimeOfDay`]. Exactly two digits each, 00:00–23:59.
fn parse_time(s: &str, field: &'static str) -> Result<TimeOfDay, ConfigError> {
    let err = ConfigError::TimeOfDay(field);
    let (h, m) = s.split_once(':').ok_or_else(|| err.clone())?;
    if h.len() != 2 || m.len() != 2 {
        return Err(err);
    }
    let h: u32 = h.parse().map_err(|_| err.clone())?;
    let m: u32 = m.parse().map_err(|_| err.clone())?;
    TimeOfDay::from_hm(h, m).ok_or(err)
}

/// [`TimeOfDay`] → `"HH:MM"` (seconds are dropped; settings never use them).
fn format_time(t: TimeOfDay) -> String {
    let minutes = t.get() / 60;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

impl Settings {
    /// The defaults of the control crates, for an unknown installation:
    /// no sensor offsets, no flow/return switch-off.
    #[must_use]
    pub fn generic() -> Self {
        Self::from_cycle_config(&CycleConfig {
            solar: SolarConfig::DEFAULT,
            safety: SafetyConfig::DEFAULT,
            monitor: MonitorConfig::DEFAULT,
            heat: HeatConfig::REFERENCE,
            offsets: Offsets::NONE,
            gains: costos_cycle::Gains::NONE,
            flow_return_switch_off: false,
            collector_range: PlausibleRange::COLLECTOR,
            store_range: PlausibleRange::STORE,
        })
    }

    /// The reference installation (installation.md, ARCHITECTURE 8.1, 8.4,
    /// 11): ΔT 5 / 2 K without minimum run time as on its BX, flow/return
    /// switch-off on, store maximum 90 °C, the calibrated flow table, and
    /// S1 corrected by +8 K (the sensor sits inside the insulation and
    /// reads about 8 K low; with the correction the collector emergency
    /// stop acts at a real 130 °C).
    #[must_use]
    pub fn reference() -> Self {
        let mut s = Self::generic();
        s.delta_t.on_k = 5.0;
        s.delta_t.off_k = 2.0;
        s.delta_t.min_run_s = 0;
        s.store_max.max_c = 90.0;
        s.offsets.collector_k = 8.0;
        s.flow_return_switch_off = true;
        s.display = display::Display::reference();
        s
    }

    /// The document describing an existing configuration.
    #[must_use]
    pub fn from_cycle_config(c: &CycleConfig) -> Self {
        let d = c.solar.delta_t;
        let sm = c.solar.store_max;
        let sp = c.solar.speed;
        let a = c.solar.anti_seize;
        let m = c.monitor;
        let h = c.heat;
        Self {
            format: FORMAT,
            delta_t: DeltaT {
                on_k: d.on.get(),
                off_k: d.off.get(),
                min_run_s: d.min_run.get(),
                collector_min_c: d.collector_min.map(Celsius::get),
            },
            store_max: StoreMax {
                max_c: sm.max.get(),
                hysteresis_k: sm.hysteresis.get(),
            },
            speed: Speed {
                setpoint_k: sp.setpoint.get(),
                min_percent: sp.min.percent(),
                max_percent: sp.max.percent(),
                mode: match sp.mode {
                    SpeedMode::Pi { kp, ki } => Mode::Pi { kp, ki },
                    SpeedMode::Steps {
                        step,
                        interval,
                        band,
                    } => Mode::Steps {
                        step_percent: step,
                        interval_s: interval.get(),
                        band_k: band.get(),
                    },
                },
                profile: Profile::from_core(sp.profile),
                kick_s: sp.kick.get(),
            },
            anti_seize: AntiSeize {
                idle_limit_s: a.idle_limit.get(),
                start: format_time(a.start),
                window_s: a.window.get(),
                run_s: a.run.get(),
                purge_interval_s: a.purge_interval.get(),
                purge_s: a.purge.get(),
            },
            safety: Safety {
                collector_emergency_c: c.safety.collector_emergency.get(),
                store_emergency_c: c.safety.store_emergency.get(),
                restart_hysteresis_k: c.safety.restart_hysteresis.get(),
                min_off_s: c.safety.min_off.get(),
            },
            monitor: Monitor {
                sensor_clear_after_s: m.sensor_clear_after.get(),
                circulation_window_s: m.circulation_window.get(),
                circulation_collector_drop_k: m.circulation_collector_drop.get(),
                circulation_flow_over_store_k: m.circulation_flow_over_store.get(),
                circulation_flow_rise_k: m.circulation_flow_rise.get(),
                circulation_flow_over_return_k: m.circulation_flow_over_return.get(),
                circulation_collector_over_flow_k: m.circulation_collector_over_flow.get(),
                circulation_failures_to_inhibit: m.circulation_failures_to_inhibit,
                delta_t_high_k: m.delta_t_high.get(),
                delta_t_high_for_s: m.delta_t_high_for.get(),
                delta_t_high_store_rise_k: m.delta_t_high_store_rise.get(),
                night_window_s: m.night_window.get(),
                night_collector_rise_k: m.night_collector_rise.get(),
                night_store_drop_k: m.night_store_drop.get(),
                night_from: format_time(m.night_from),
                night_to: format_time(m.night_to),
                swapped_after_s: m.swapped_after.get(),
                swapped_collector_over_store_k: m.swapped_collector_over_store.get(),
                swapped_margin_k: m.swapped_margin.get(),
                swapped_for_s: m.swapped_for.get(),
            },
            heat: Heat {
                flow: match h.flow {
                    FlowSource::Fixed(l_per_min) => Flow::Fixed { l_per_min },
                    FlowSource::Table(l_per_min) => Flow::Table { l_per_min },
                },
                glycol_percent: h.glycol_percent,
                pump_base_w: h.pump_power.0,
                pump_extra_w: h.pump_power.1,
                collector_hot_c: h.collector_hot.get(),
            },
            // S2-S5's offsets belong to probes, which a control config
            // doesn't know: a document made from one has no probes yet.
            offsets: SensorOffsets {
                collector_k: c.offsets.collector.get(),
            },
            flow_return_switch_off: c.flow_return_switch_off,
            store: Store::default(),
            installation: installation::Installation::default(),
            mail: mail::Mail::default(),
            mqtt: mqtt::Mqtt::default(),
            display: display::Display::default(),
        }
    }

    /// Converts and validates: every value is checked on its own (finite,
    /// physical range), then the whole configuration by the control crates'
    /// own `validate` (the same checks the daemon relies on). Only an `Ok`
    /// here is ever handed to the control.
    pub fn to_cycle_config(&self) -> Result<CycleConfig, ConfigError> {
        if self.format != FORMAT {
            return Err(ConfigError::Format(self.format));
        }
        self.installation.validate()?;
        self.mail.validate()?;
        self.mqtt.validate()?;
        self.display.validate()?;
        self.store.validate()?;
        let d = &self.delta_t;
        let delta_t = DeltaTConfig {
            on: kelvin(d.on_k, "delta_t.on_k")?,
            off: kelvin(d.off_k, "delta_t.off_k")?,
            min_run: Seconds::new(d.min_run_s),
            collector_min: d
                .collector_min_c
                .map(|v| celsius(v, "delta_t.collector_min_c"))
                .transpose()?,
        };
        let store_max = StoreMaxConfig {
            max: celsius(self.store_max.max_c, "store_max.max_c")?,
            hysteresis: kelvin(self.store_max.hysteresis_k, "store_max.hysteresis_k")?,
        };
        let sp = &self.speed;
        let profile = sp.profile.to_core();
        let speed = SpeedConfig {
            setpoint: kelvin(sp.setpoint_k, "speed.setpoint_k")?,
            min: duty(sp.min_percent, "speed.min_percent")?,
            max: duty(sp.max_percent, "speed.max_percent")?,
            mode: match sp.mode {
                Mode::Pi { kp, ki } => SpeedMode::Pi {
                    kp: finite(kp, "speed.mode.kp")?,
                    ki: finite(ki, "speed.mode.ki")?,
                },
                Mode::Steps {
                    step_percent,
                    interval_s,
                    band_k,
                } => SpeedMode::Steps {
                    step: step_percent,
                    interval: Seconds::new(interval_s),
                    band: kelvin(band_k, "speed.mode.band_k")?,
                },
            },
            profile,
            kick: Seconds::new(sp.kick_s),
        };
        let a = &self.anti_seize;
        let anti_seize = AntiSeizeConfig {
            idle_limit: Seconds::new(a.idle_limit_s),
            start: parse_time(&a.start, "anti_seize.start")?,
            window: Seconds::new(a.window_s),
            run: Seconds::new(a.run_s),
            purge_interval: Seconds::new(a.purge_interval_s),
            purge: Seconds::new(a.purge_s),
            // One pump, one start profile: anti-seize uses the speed
            // control's (solar.rs checks they match).
            profile,
        };
        let s = &self.safety;
        let safety = SafetyConfig {
            collector_emergency: celsius(s.collector_emergency_c, "safety.collector_emergency_c")?,
            store_emergency: celsius(s.store_emergency_c, "safety.store_emergency_c")?,
            restart_hysteresis: kelvin(s.restart_hysteresis_k, "safety.restart_hysteresis_k")?,
            min_off: Seconds::new(s.min_off_s),
        };
        let m = &self.monitor;
        let monitor = MonitorConfig {
            sensor_clear_after: Seconds::new(m.sensor_clear_after_s),
            circulation_window: Seconds::new(m.circulation_window_s),
            circulation_collector_drop: kelvin(
                m.circulation_collector_drop_k,
                "monitor.circulation_collector_drop_k",
            )?,
            circulation_flow_over_store: kelvin(
                m.circulation_flow_over_store_k,
                "monitor.circulation_flow_over_store_k",
            )?,
            circulation_flow_rise: kelvin(
                m.circulation_flow_rise_k,
                "monitor.circulation_flow_rise_k",
            )?,
            circulation_flow_over_return: kelvin(
                m.circulation_flow_over_return_k,
                "monitor.circulation_flow_over_return_k",
            )?,
            circulation_collector_over_flow: kelvin(
                m.circulation_collector_over_flow_k,
                "monitor.circulation_collector_over_flow_k",
            )?,
            circulation_failures_to_inhibit: m.circulation_failures_to_inhibit,
            delta_t_high: kelvin(m.delta_t_high_k, "monitor.delta_t_high_k")?,
            delta_t_high_for: Seconds::new(m.delta_t_high_for_s),
            delta_t_high_store_rise: kelvin(
                m.delta_t_high_store_rise_k,
                "monitor.delta_t_high_store_rise_k",
            )?,
            night_window: Seconds::new(m.night_window_s),
            night_collector_rise: kelvin(
                m.night_collector_rise_k,
                "monitor.night_collector_rise_k",
            )?,
            night_store_drop: kelvin(m.night_store_drop_k, "monitor.night_store_drop_k")?,
            night_from: parse_time(&m.night_from, "monitor.night_from")?,
            night_to: parse_time(&m.night_to, "monitor.night_to")?,
            swapped_after: Seconds::new(m.swapped_after_s),
            swapped_collector_over_store: kelvin(
                m.swapped_collector_over_store_k,
                "monitor.swapped_collector_over_store_k",
            )?,
            swapped_margin: kelvin(m.swapped_margin_k, "monitor.swapped_margin_k")?,
            swapped_for: Seconds::new(m.swapped_for_s),
        };
        let h = &self.heat;
        let flow = match &h.flow {
            Flow::Fixed { l_per_min } => {
                if !(l_per_min.is_finite() && *l_per_min >= 0.0) {
                    return Err(ConfigError::Value("heat.flow.l_per_min"));
                }
                FlowSource::Fixed(*l_per_min)
            }
            Flow::Table { l_per_min } => {
                if !l_per_min.iter().all(|v| v.is_finite() && *v >= 0.0) {
                    return Err(ConfigError::Value("heat.flow.l_per_min"));
                }
                FlowSource::Table(*l_per_min)
            }
        };
        let heat = HeatConfig {
            flow,
            glycol_percent: finite(h.glycol_percent, "heat.glycol_percent")?,
            pump_power: (
                finite(h.pump_base_w, "heat.pump_base_w")?,
                finite(h.pump_extra_w, "heat.pump_extra_w")?,
            ),
            collector_hot: celsius(h.collector_hot_c, "heat.collector_hot_c")?,
        };
        // S1 from its own field, S2-S5 from whichever probe holds the
        // slot (0 K without one). The probes' offsets are already checked
        // by `installation.validate` (finite, at most ±20 K).
        let i = &self.installation;
        let probe = |slot: u8, field| kelvin(i.slot_offset_k(slot), field);
        let offsets = Offsets {
            collector: kelvin(self.offsets.collector_k, "offsets.collector_k")?,
            store_bottom: probe(2, "installation.onewire (S2 offset)")?,
            store_top: probe(3, "installation.onewire (S3 offset)")?,
            flow: probe(4, "installation.onewire (S4 offset)")?,
            ret: probe(5, "installation.onewire (S5 offset)")?,
        };
        // Checked by `installation.validate` as well (0.9 to 1.1).
        let gains = costos_cycle::Gains {
            store_bottom: i.slot_gain(2),
            store_top: i.slot_gain(3),
            flow: i.slot_gain(4),
            ret: i.slot_gain(5),
        };
        let config = CycleConfig {
            solar: SolarConfig {
                delta_t,
                store_max,
                speed,
                anti_seize,
            },
            safety,
            monitor,
            heat,
            offsets,
            gains,
            flow_return_switch_off: self.flow_return_switch_off,
            collector_range: PlausibleRange::COLLECTOR,
            store_range: PlausibleRange::STORE,
        };
        config.validate().map_err(ConfigError::Cycle)?;
        Ok(config)
    }

    /// Reads a document from JSON. Structure only; call
    /// [`Self::to_cycle_config`] to validate the values.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// The document as pretty JSON (stable field order, for diffs).
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_default_sets_are_valid() {
        Settings::generic().to_cycle_config().unwrap();
        let c = Settings::reference().to_cycle_config().unwrap();
        assert!((c.offsets.collector.get() - 8.0).abs() < 1e-6);
        assert!((c.solar.store_max.max.get() - 90.0).abs() < 1e-6);
        assert!(c.flow_return_switch_off);
    }

    /// JSON → settings → config → settings gives the same document.
    #[test]
    fn round_trip() {
        let s = Settings::reference();
        let text = s.to_json().unwrap();
        let back = Settings::from_json(&text).unwrap();
        assert_eq!(back, s);
        let again = Settings::from_cycle_config(&back.to_cycle_config().unwrap());
        // The display section isn't part of the control's configuration
        // (it changes nothing CoSTOS does), so it comes back as the
        // default; everything else must survive.
        let again = Settings {
            display: s.display.clone(),
            ..again
        };
        assert_eq!(again, s);
    }

    /// Every field is required, the newer ones too: CoSTOS has never been
    /// deployed, so there are no older documents to accept.
    #[test]
    fn newer_fields_are_required_too() {
        let text = Settings::reference().to_json().unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["monitor"]
            .as_object_mut()
            .unwrap()
            .remove("circulation_flow_rise_k");
        assert!(serde_json::from_value::<Settings>(v).is_err());
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v.as_object_mut().unwrap().remove("store");
        assert!(serde_json::from_value::<Settings>(v).is_err());
    }

    /// The store's shape: the reference passes, each implausible height
    /// is named.
    #[test]
    fn store_shape() {
        let ok = Store::default();
        ok.validate().unwrap();
        let named = |f: &dyn Fn(&mut Store), word: &str| {
            let mut st = Store::default();
            f(&mut st);
            let e = st.validate().unwrap_err().to_string();
            assert!(e.contains(word), "{word}: {e}");
        };
        named(&|s| s.height_mm = 400, "store.height_mm");
        named(&|s| s.diameter_mm = 5000, "store.diameter_mm");
        named(&|s| s.solar_coil.top_mm = 2000, "solar_coil.top_mm");
        named(&|s| s.solar_coil.bottom_mm = 900, "store.solar_coil");
        named(
            &|s| {
                s.heating_coil = HeatingCoil::Coil {
                    bottom_mm: 700,
                    top_mm: 1000,
                }
            },
            "above the solar coil",
        );
        named(&|s| s.s2_mm = 1300, "S2");
        named(&|s| s.s3_mm = 1900, "store.s3_mm");
        let none = Store {
            heating_coil: HeatingCoil::None,
            ..Store::default()
        };
        none.validate().unwrap();
    }

    #[test]
    fn store_content() {
        let st = Store::default();
        assert!((st.kwh_per_k() - 0.9289).abs() < 1e-4);
        assert!((st.content_kwh(50.0) - 27.87).abs() < 0.01);
        let mut s = Settings::reference();
        s.store.volume_l = 10.0;
        assert_eq!(
            s.to_cycle_config(),
            Err(ConfigError::Value("store.volume_l"))
        );
    }

    #[test]
    fn typos_and_missing_fields_are_rejected() {
        let text = Settings::reference().to_json().unwrap();
        let typo = text.replace("\"off_k\"", "\"of_k\"");
        assert!(Settings::from_json(&typo).is_err());
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["delta_t"].as_object_mut().unwrap().remove("on_k");
        assert!(serde_json::from_value::<Settings>(v).is_err());
    }

    #[test]
    fn values_are_checked() {
        let mut s = Settings::reference();
        s.store_max.max_c = 95.0; // above the 90 °C the control allows
        assert!(matches!(s.to_cycle_config(), Err(ConfigError::Cycle(_))));

        let mut s = Settings::reference();
        s.safety.collector_emergency_c = 140.0; // above the hard limit
        assert!(matches!(s.to_cycle_config(), Err(ConfigError::Cycle(_))));

        let mut s = Settings::reference();
        s.speed.min_percent = 120;
        assert_eq!(
            s.to_cycle_config(),
            Err(ConfigError::Value("speed.min_percent"))
        );

        let mut s = Settings::reference();
        s.anti_seize.start = "12h".into();
        assert_eq!(
            s.to_cycle_config(),
            Err(ConfigError::TimeOfDay("anti_seize.start"))
        );

        let mut s = Settings::reference();
        s.format = FORMAT + 1;
        assert_eq!(s.to_cycle_config(), Err(ConfigError::Format(FORMAT + 1)));
    }

    /// `reference.json` next to this crate is the reference document as
    /// shipped and shown in the docs; it must match the code. To update it
    /// after a deliberate change: `COSTOS_BLESS=1 cargo test -p costos-config`.
    #[test]
    fn reference_json_is_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/reference.json");
        let mut want = Settings::reference().to_json().unwrap();
        want.push('\n');
        if std::env::var_os("COSTOS_BLESS").is_some() {
            std::fs::write(path, &want).unwrap();
        }
        let have = std::fs::read_to_string(path).unwrap();
        assert_eq!(have, want, "reference.json is out of date");
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("05:30", "t").unwrap().get(), 5 * 3600 + 30 * 60);
        assert!(parse_time("5:30", "t").is_err());
        assert!(parse_time("24:00", "t").is_err());
        assert_eq!(format_time(parse_time("23:59", "t").unwrap()), "23:59");
    }
}
