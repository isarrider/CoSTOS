//! Settings → System: the control settings on the web interface
//! (ARCHITECTURE 7.1, 10.2 W5).
//!
//! **One table, generic code.** Every field of the control's part of the
//! settings document is described once in [`SECTIONS`]: where it is in
//! the document (`delta_t.on_k`), its label, its unit, the unit it is
//! shown in (an idle limit of 86 400 s reads better as 24 h), its range
//! for the browser, and a sentence on what it does. The page and the
//! form handling only walk that table, reading and writing the document
//! as JSON by path, so a field added to the document needs one line here
//! and nothing else.
//!
//! **What checks what.** The table's ranges are checked twice, by the
//! browser and here, so a message names the field in the page's own
//! words and units ("Run after standing still for: 0 to 720 h"). The
//! document's own
//! validation (`Settings::to_cycle_config`, the control's checks) runs
//! when the draft is saved and has the last word; its messages name the
//! field (`costos_config::cycle_message`).
//!
//! **Not here:** the installation and the probes (Settings → Installation
//! and Sensors, W2), S1's offset (Sensors).

use serde_json::{Map, Value};

use costos_config::Settings;

/// How a field is entered.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// A number. `factor`: document units per shown unit (3600 for a
    /// duration in seconds shown in hours); `int`: the document holds a
    /// whole number (seconds, percent), `max_int` its largest value.
    Num {
        /// The shown unit.
        unit: &'static str,
        /// Document units per shown unit.
        factor: f64,
        /// Smallest shown value.
        min: f64,
        /// Largest shown value.
        max: f64,
        /// The browser's step.
        step: &'static str,
        /// The document holds a whole number.
        int: bool,
    },
    /// A number that may be left empty (`null`: off).
    OptNum {
        /// The shown unit.
        unit: &'static str,
        /// Smallest value.
        min: f64,
        /// Largest value.
        max: f64,
    },
    /// A time of day, `HH:MM`.
    Time,
    /// A switch.
    Bool,
    /// Eleven numbers, comma-separated (the flow table).
    List {
        /// Their unit.
        unit: &'static str,
    },
    /// One of several variants (`kind` in the document), each with its
    /// own fields.
    Variant(&'static [Variant]),
}

/// One variant of a [`Kind::Variant`] field.
#[derive(Clone, Copy, Debug)]
pub struct Variant {
    /// Its `kind` in the document.
    pub kind: &'static str,
    /// How it is called on the page.
    pub label: &'static str,
    /// Its fields; their `path` is relative to the variant.
    pub fields: &'static [Field],
    /// What its fields show when it is not the one in use, so choosing it
    /// starts from sensible values (one per field).
    pub starts: &'static [&'static str],
}

/// One field.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// Where it is in the document.
    pub path: &'static str,
    /// Its label.
    pub label: &'static str,
    /// How it is entered.
    pub kind: Kind,
    /// What it does, in a sentence or two.
    pub help: &'static str,
}

/// A group of fields on the page.
#[derive(Clone, Copy, Debug)]
pub struct Section {
    /// The card's title.
    pub title: &'static str,
    /// A sentence above the fields.
    pub intro: &'static str,
    /// The fields.
    pub fields: &'static [Field],
    /// Folded away by default (the plausibility checks' many limits).
    pub advanced: bool,
}

const fn kelvin(min: f64, max: f64) -> Kind {
    Kind::Num {
        unit: "K",
        factor: 1.0,
        min,
        max,
        step: "0.1",
        int: false,
    }
}

const fn celsius(min: f64, max: f64) -> Kind {
    Kind::Num {
        unit: "°C",
        factor: 1.0,
        min,
        max,
        step: "0.5",
        int: false,
    }
}

const fn percent(min: f64, max: f64) -> Kind {
    Kind::Num {
        unit: "%",
        factor: 1.0,
        min,
        max,
        step: "1",
        int: true,
    }
}

/// A duration held in seconds, shown in `unit` (`s`, `min`, `h`, `days`).
const fn duration(unit: &'static str, factor: f64, max: f64) -> Kind {
    Kind::Num {
        unit,
        factor,
        min: 0.0,
        max,
        step: "any",
        int: true,
    }
}

/// A height or length, whole millimetres.
const fn mm(min: f64, max: f64) -> Kind {
    Kind::Num {
        unit: "mm",
        factor: 1.0,
        min,
        max,
        step: "1",
        int: true,
    }
}

const fn plain(unit: &'static str, min: f64, max: f64, step: &'static str) -> Kind {
    Kind::Num {
        unit,
        factor: 1.0,
        min,
        max,
        step,
        int: false,
    }
}

const fn field(path: &'static str, label: &'static str, kind: Kind, help: &'static str) -> Field {
    Field {
        path,
        label,
        kind,
        help,
    }
}

/// The start profile's step, shared by two variants.
const RAMP_STEP: [Field; 1] = [field(
    "percent_per_second",
    "Ramp step",
    Kind::Num {
        unit: "% per s",
        factor: 1.0,
        min: 1.0,
        max: 100.0,
        step: "1",
        int: true,
    },
    "How fast the speed changes; 10 % per second takes the pump from standstill to full in 10 s.",
)];

/// Every control setting, by section (module docs).
pub const SECTIONS: &[Section] = &[
    Section {
        title: "When the pump runs (ΔT)",
        intro: "The pump runs while the collector is warmer than the store bottom by enough.",
        advanced: false,
        fields: &[
            field(
                "delta_t.on_k",
                "Switch on at",
                kelvin(0.5, 30.0),
                "Collector minus store bottom at which the pump starts.",
            ),
            field(
                "delta_t.off_k",
                "Switch off below",
                kelvin(0.0, 29.0),
                "It stops when the difference falls below this; must be below the switch-on value.",
            ),
            field(
                "delta_t.min_run_s",
                "Minimum run after a start",
                duration("s", 1.0, 3600.0),
                "Keeps a start from ending at once while the loop's cold content passes; 0 = none.",
            ),
            field(
                "flow_return_switch_off",
                "Use flow and return to switch off",
                Kind::Bool,
                "Like the RESOL controller: S4/S5 take part in the switch-off.",
            ),
            field(
                "delta_t.collector_min_c",
                "Collector at least",
                Kind::OptNum {
                    unit: "°C",
                    min: -20.0,
                    max: 100.0,
                },
                "Only start with the collector this warm; empty = no minimum.",
            ),
        ],
    },
    Section {
        title: "Store maximum",
        intro: "Loading stops when the store is full.",
        advanced: false,
        fields: &[
            field(
                "store_max.max_c",
                "Store maximum",
                celsius(20.0, 90.0),
                "Loading stops when the store bottom reaches this (20–90 °C).",
            ),
            field(
                "store_max.hysteresis_k",
                "Resume when cooler by",
                kelvin(0.5, 19.9),
                "Loading resumes below the maximum minus this.",
            ),
        ],
    },
    Section {
        title: "Pump speed",
        intro: "While it runs, the speed holds the collector a set ΔT above the store.",
        advanced: false,
        fields: &[
            field(
                "speed.setpoint_k",
                "ΔT the speed aims for",
                kelvin(0.5, 40.0),
                "Faster when the difference is above this, slower below.",
            ),
            field(
                "speed.min_percent",
                "Lowest speed",
                percent(1.0, 100.0),
                "The pump never runs slower than this (above 0 %: 0 % is off).",
            ),
            field(
                "speed.max_percent",
                "Highest speed",
                percent(1.0, 100.0),
                "And never faster than this.",
            ),
            field(
                "speed.mode",
                "Controller",
                Kind::Variant(&[
                    Variant {
                        kind: "pi",
                        label: "PI controller (smooth)",
                        starts: &["2", "0.02"],
                        fields: &[
                            field(
                                "kp",
                                "Proportional gain",
                                plain("% per K", 0.0, 50.0, "0.1"),
                                "Speed change per kelvin of difference from the aim.",
                            ),
                            field(
                                "ki",
                                "Integral gain",
                                plain("% per K·s", 0.0, 5.0, "0.001"),
                                "Speed change per kelvin and second, which removes a lasting difference.",
                            ),
                        ],
                    },
                    Variant {
                        kind: "steps",
                        label: "Steps (like the RESOL controller)",
                        // What the BX Plus does (ARCHITECTURE 8.1: 1 % steps, every 10-170 s,
                        // median 39 s); the same as `costos_core::speed::SpeedConfig::bx_like`.
                        starts: &["1", "30", "1"],
                        fields: &[
                            field(
                                "step_percent",
                                "Step",
                                percent(1.0, 100.0),
                                "Speed change per step; the RESOL changes 1 % at a time.",
                            ),
                            field(
                                "interval_s",
                                "Time between steps",
                                duration("s", 1.0, 600.0),
                                "At most one step this often (the control itself runs every second); the RESOL steps every 10-170 s, typically about 40 s.",
                            ),
                            field(
                                "band_k",
                                "Dead band",
                                kelvin(0.0, 10.0),
                                "No step while the difference is this close to the aim.",
                            ),
                        ],
                    },
                ]),
                "How the speed follows the difference. Both are worked out every second, in whole percent.",
            ),
            field(
                "speed.profile",
                "Start profile",
                Kind::Variant(&[
                    Variant {
                        kind: "kick",
                        label: "Kick: straight to full speed",
                        starts: &[],
                        fields: &[],
                    },
                    Variant {
                        kind: "ramp",
                        label: "Ramp: up in steps",
                        starts: &["10"],
                        fields: &RAMP_STEP,
                    },
                    Variant {
                        kind: "soft_kick",
                        label: "Kick at a start, ramp for later changes",
                        starts: &["10"],
                        fields: &RAMP_STEP,
                    },
                ]),
                "How the pump gets to a higher speed; also used by the anti-seize run.",
            ),
            field(
                "speed.kick_s",
                "Full speed after a start",
                duration("s", 1.0, 600.0),
                "Pushes the loop's cold content out before the speed control takes over.",
            ),
        ],
    },
    Section {
        title: "Anti-seize run and purge",
        intro: "A pump that stands still for long can seize; a full-speed run now and then also clears air.",
        advanced: false,
        fields: &[
            field(
                "anti_seize.idle_limit_s",
                "Run after standing still for",
                duration("h", 3600.0, 720.0),
                "Then a short run at the next start window.",
            ),
            field(
                "anti_seize.start",
                "Earliest start (UTC)",
                Kind::Time,
                "UTC, like every time in CoSTOS; around the sun's highest point (about 11:15 UTC in Munich, all year), when the collector is warm, it wastes no heat.",
            ),
            field(
                "anti_seize.window_s",
                "Start window",
                duration("min", 60.0, 1440.0),
                "How long after the earliest start it may still run; must end before midnight.",
            ),
            field(
                "anti_seize.run_s",
                "Run length",
                duration("s", 1.0, 600.0),
                "At full speed; 0 = no anti-seize runs.",
            ),
            field(
                "anti_seize.purge_interval_s",
                "Purge when no full speed for",
                duration("days", 86_400.0, 60.0),
                "Then the next start runs at full speed for the purge length.",
            ),
            field(
                "anti_seize.purge_s",
                "Purge length",
                duration("s", 1.0, 600.0),
                "0 = no purge.",
            ),
        ],
    },
    Section {
        title: "Emergency limits",
        intro: "The safety supervisor stops the pump above these, whatever the control wants. They can be lowered, never raised above the hard limits.",
        advanced: false,
        fields: &[
            field(
                "safety.collector_emergency_c",
                "Collector emergency stop",
                celsius(80.0, 130.0),
                "Above this the collector is in stagnation range; pumping would boil the loop (at most 130 °C).",
            ),
            field(
                "safety.store_emergency_c",
                "Store emergency stop",
                celsius(60.0, 95.0),
                "At most 95 °C.",
            ),
            field(
                "safety.restart_hysteresis_k",
                "Release when cooler by",
                kelvin(1.0, 50.0),
                "An emergency stop releases only this far below its limit.",
            ),
            field(
                "safety.min_off_s",
                "Minimum off time",
                duration("s", 1.0, 3600.0),
                "After any stop, before the next start.",
            ),
        ],
    },
    Section {
        title: "Plausibility checks",
        intro: "Alarms for a pump that runs without circulating, a ΔT that stays too high, and circulation at night. The defaults fit most installations.",
        advanced: true,
        fields: &[
            field(
                "monitor.sensor_clear_after_s",
                "Sensor alarm clears after",
                duration("s", 1.0, 3600.0),
                "A sensor must read plausibly this long.",
            ),
            field(
                "monitor.circulation_window_s",
                "No circulation: reaction within",
                duration("min", 60.0, 120.0),
                "After a start the loop must react within this.",
            ),
            field(
                "monitor.circulation_collector_drop_k",
                "… the collector drops by",
                kelvin(0.5, 30.0),
                "One of three signs that it circulates.",
            ),
            field(
                "monitor.circulation_flow_over_store_k",
                "… or the flow gets warmer than the store by",
                kelvin(0.5, 30.0),
                "",
            ),
            field(
                "monitor.circulation_flow_rise_k",
                "… or the flow warms by",
                kelvin(0.5, 30.0),
                "Catches weak starts.",
            ),
            field(
                "monitor.circulation_flow_over_return_k",
                "While running: flow above return by",
                kelvin(0.5, 30.0),
                "At least once per window, …",
            ),
            field(
                "monitor.circulation_collector_over_flow_k",
                "… while the collector is at most this above the flow",
                kelvin(0.5, 50.0),
                "Without S1's offset: a positive one is added to this limit by itself.",
            ),
            field(
                "monitor.circulation_failures_to_inhibit",
                "Failed starts before the pump is inhibited",
                Kind::Num {
                    unit: "",
                    factor: 1.0,
                    min: 1.0,
                    max: 20.0,
                    step: "1",
                    int: true,
                },
                "The inhibit then holds until acknowledged (Settings → Alarms).",
            ),
            field(
                "monitor.delta_t_high_k",
                "ΔT too high: above",
                kelvin(5.0, 100.0),
                "",
            ),
            field(
                "monitor.delta_t_high_for_s",
                "… for",
                duration("min", 60.0, 240.0),
                "",
            ),
            field(
                "monitor.delta_t_high_store_rise_k",
                "… unless the store bottom warms by",
                kelvin(0.1, 20.0),
                "",
            ),
            field(
                "monitor.night_window_s",
                "Night circulation: window",
                duration("min", 60.0, 240.0),
                "",
            ),
            field(
                "monitor.night_collector_rise_k",
                "… the collector warms by",
                kelvin(0.5, 30.0),
                "",
            ),
            field(
                "monitor.night_store_drop_k",
                "… and the store bottom cools by",
                kelvin(0.1, 10.0),
                "",
            ),
            field(
                "monitor.night_from",
                "Night from (UTC)",
                Kind::Time,
                "UTC, like every time in CoSTOS.",
            ),
            field(
                "monitor.night_to",
                "Night until (UTC)",
                Kind::Time,
                "The next morning, before the earliest sunrise of the year (about 03:12 UTC in Munich at midsummer): a collector warming in the sun must not look like night circulation.",
            ),
            field(
                "monitor.swapped_after_s",
                "Flow and return swapped: look after the pump has run",
                duration("min", 60.0, 120.0),
                "S4 colder than S5 while the loop carries heat means the two are fitted the wrong way round; at a start S5 reacts first, so only a run that has settled counts. 0 = check off.",
            ),
            field(
                "monitor.swapped_collector_over_store_k",
                "… with the collector warmer than the store bottom by",
                kelvin(1.0, 50.0),
                "",
            ),
            field(
                "monitor.swapped_margin_k",
                "… and the flow colder than the return by",
                kelvin(0.1, 20.0),
                "",
            ),
            field(
                "monitor.swapped_for_s",
                "… for",
                duration("min", 60.0, 120.0),
                "",
            ),
        ],
    },
    Section {
        title: "Heat quantity",
        intro: "For the heat counter and the statistics; the control doesn't use these.",
        advanced: true,
        fields: &[
            field(
                "heat.flow",
                "Flow",
                Kind::Variant(&[
                    Variant {
                        kind: "table",
                        label: "Measured at 0, 10, …, 100 % speed",
                        starts: &["0, 0.3, 0.34, 1.13, 1.44, 1.67, 1.8, 2.03, 2.3, 2.52, 2.66"],
                        fields: &[field(
                            "l_per_min",
                            "Flow at 0, 10, …, 100 %",
                            Kind::List { unit: "l/min" },
                            "Eleven values, comma-separated, rising.",
                        )],
                    },
                    Variant {
                        kind: "fixed",
                        label: "The same at every speed",
                        starts: &["2"],
                        fields: &[field(
                            "l_per_min",
                            "Flow",
                            plain("l/min", 0.1, 50.0, "0.01"),
                            "",
                        )],
                    },
                ]),
                "Where the flow for the heat quantity comes from.",
            ),
            field(
                "heat.glycol_percent",
                "Glycol share",
                plain("% by volume", 0.0, 60.0, "1"),
                "",
            ),
            field(
                "heat.pump_base_w",
                "Pump power at the lowest speed",
                plain("W", 0.0, 200.0, "0.5"),
                "",
            ),
            field(
                "heat.pump_extra_w",
                "Extra pump power at full speed",
                plain("W", 0.0, 500.0, "0.5"),
                "Grows with the speed squared.",
            ),
            field(
                "heat.collector_hot_c",
                "\"Collector hot\" counts above",
                celsius(40.0, 150.0),
                "",
            ),
        ],
    },
    Section {
        title: "Store",
        intro: "Its volume for the energy content, and its shape for the overview's drawing (W6). The control uses none of it. Heights in mm above the floor, as in the store's data sheet.",
        advanced: true,
        fields: &[
            field(
                "store.volume_l",
                "Volume",
                plain("l", 50.0, 5000.0, "10"),
                "",
            ),
            field(
                "store.reference_c",
                "Energy counted from",
                celsius(0.0, 60.0),
                "The temperature taken as \"empty\".",
            ),
            field(
                "store.height_mm",
                "Height",
                mm(500.0, 3000.0),
                "Floor to top (with a stand, from the floor it stands on).",
            ),
            field(
                "store.diameter_mm",
                "Diameter",
                mm(300.0, 2000.0),
                "Without insulation; the drawing keeps the proportions within limits.",
            ),
            field(
                "store.solar_coil.top_mm",
                "Solar coil: upper connection (in, from the collector)",
                mm(0.0, 2999.0),
                "",
            ),
            field(
                "store.solar_coil.bottom_mm",
                "Solar coil: lower connection (out, to the pump)",
                mm(0.0, 2999.0),
                "",
            ),
            field(
                "store.heating_coil",
                "Second coil",
                Kind::Variant(&[
                    Variant {
                        kind: "coil",
                        label: "A heating coil above the solar one (heat pump, boiler)",
                        // The reference store's (TWL KER-2 800).
                        starts: &["1060", "1380"],
                        fields: &[
                            field(
                                "bottom_mm",
                                "Lower connection (in)",
                                mm(0.0, 2999.0),
                                "S6 measures here.",
                            ),
                            field(
                                "top_mm",
                                "Upper connection (out)",
                                mm(0.0, 2999.0),
                                "S7 measures here, on the way to the house.",
                            ),
                        ],
                    },
                    Variant {
                        kind: "none",
                        label: "None",
                        starts: &[],
                        fields: &[],
                    },
                ]),
                "With a coil the overview draws the heating circuit (heat pump, house, S6-S8); without, only the solar side.",
            ),
            field(
                "store.s2_mm",
                "S2 (store bottom) sleeve",
                mm(0.0, 2999.0),
                "",
            ),
            field("store.s3_mm", "S3 (store top) sleeve", mm(0.0, 2999.0), ""),
        ],
    },
];

/// The value at `path` (`a.b.c`).
fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, k| v.get(k))
}

/// Sets `path` in `v`, making objects on the way.
fn set_at(v: &mut Value, path: &str, x: Value) {
    let mut cur = v;
    let mut keys = path.split('.').peekable();
    while let Some(k) = keys.next() {
        if !cur.is_object() {
            *cur = Value::Object(Map::new());
        }
        let Value::Object(m) = cur else { return };
        if keys.peek().is_none() {
            m.insert(k.to_owned(), x);
            return;
        }
        cur = m.entry(k.to_owned()).or_insert(Value::Object(Map::new()));
    }
}

/// A number as the form shows it: no trailing zeros, f32 decimals as
/// written (0.3, not 0.30000001…).
fn num_text(x: f64) -> String {
    #[allow(clippy::cast_possible_truncation)] // shown with f32 precision
    let s = format!("{}", x as f32);
    s
}

/// What a field shows for the value `v` at its path.
#[must_use]
pub fn shown(f: &Field, v: Option<&Value>) -> String {
    match (f.kind, v) {
        (Kind::Num { factor, .. }, Some(Value::Number(n))) => {
            num_text(n.as_f64().unwrap_or(0.0) / factor)
        }
        (Kind::OptNum { .. }, Some(Value::Number(n))) => num_text(n.as_f64().unwrap_or(0.0)),
        (Kind::Time, Some(Value::String(t))) => t.clone(),
        (Kind::Bool, Some(Value::Bool(b))) => {
            if *b {
                "on".into()
            } else {
                String::new()
            }
        }
        (Kind::List { .. }, Some(Value::Array(a))) => a
            .iter()
            .map(|x| num_text(x.as_f64().unwrap_or(0.0)))
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// A form value read as a number (`0,5` too), or a message naming the
/// field.
fn number(text: &str, label: &str) -> Result<f64, String> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{label}: \"{}\" is not a number", text.trim()))
}

/// One field's form value (`name` in the form, `label` for messages) as
/// a document value. `None`: leave the document's value (a field the
/// form didn't send).
fn parse(f: &Field, text: Option<&str>, label: &str) -> Result<Option<Value>, String> {
    match f.kind {
        Kind::Bool => Ok(Some(Value::Bool(text.is_some()))),
        _ if text.is_none() => Ok(None),
        Kind::Num {
            unit,
            factor,
            min,
            max,
            int,
            ..
        } => {
            let shown = number(text.unwrap_or(""), label)?;
            // Small tolerance: 0.1 h is 360 s, not 359.99999.
            if shown < min - 1e-9 || shown > max + 1e-9 {
                return Err(format!(
                    "{label}: {} to {} {unit}",
                    num_text(min),
                    num_text(max)
                ));
            }
            let x = shown * factor;
            if int {
                // A duration shown in minutes or hours is rounded to whole
                // seconds; a count or percent must be whole as entered.
                if factor <= 1.0 && (x.round() - x).abs() > 1e-6 {
                    return Err(format!("{label}: a whole number"));
                }
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // checked ≥ 0
                let n = x.round() as u64;
                Ok(Some(Value::from(n)))
            } else {
                Ok(Some(Value::from(x)))
            }
        }
        Kind::OptNum { .. } => {
            let t = text.unwrap_or("").trim();
            if t.is_empty() {
                Ok(Some(Value::Null))
            } else {
                let x = number(t, label)?;
                if let Kind::OptNum { unit, min, max } = f.kind
                    && (x < min || x > max)
                {
                    return Err(format!(
                        "{label}: {} to {} {unit}, or empty",
                        num_text(min),
                        num_text(max)
                    ));
                }
                Ok(Some(Value::from(x)))
            }
        }
        Kind::Time => {
            let t = text.unwrap_or("").trim();
            // HH:MM, 00:00 to 23:59 (a browser's time input sends this).
            let ok = t.split_once(':').is_some_and(|(h, m)| {
                h.len() == 2
                    && m.len() == 2
                    && h.parse::<u8>().is_ok_and(|h| h < 24)
                    && m.parse::<u8>().is_ok_and(|m| m < 60)
            });
            if ok {
                Ok(Some(Value::from(t)))
            } else {
                Err(format!("{label}: a time like 12:00"))
            }
        }
        Kind::List { .. } => {
            let xs: Result<Vec<Value>, String> = text
                .unwrap_or("")
                .split([',', ';', ' '])
                .filter(|p| !p.trim().is_empty())
                .map(|p| number(p, label).map(Value::from))
                .collect();
            let xs = xs?;
            if xs.len() != 11 {
                return Err(format!(
                    "{label}: eleven values (0, 10, …, 100 %), got {}",
                    xs.len()
                ));
            }
            Ok(Some(Value::Array(xs)))
        }
        Kind::Variant(_) => Ok(None),
    }
}

/// The posted form applied to `base`: every field of [`SECTIONS`] read
/// from its form name (the field's path; a variant's fields as
/// `path.kind.field`), checked as a number, time or list here, then the
/// whole document checked by its own validation when the draft is saved.
pub fn apply(fields: &[(String, String)], base: &Settings) -> Result<Settings, String> {
    let get = |k: &str| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let mut v = serde_json::to_value(base).map_err(|e| e.to_string())?;
    for sec in SECTIONS {
        for f in sec.fields {
            if let Kind::Variant(variants) = f.kind {
                let Some(kind) = get(&format!("{}.kind", f.path)) else {
                    continue;
                };
                let var = variants
                    .iter()
                    .find(|x| x.kind == kind)
                    .ok_or_else(|| format!("{}: unknown choice \"{kind}\"", f.label))?;
                // Only the chosen variant's fields go into the document.
                let mut obj = Value::Object(Map::new());
                set_at(&mut obj, "kind", Value::from(kind));
                for sub in var.fields {
                    let name = variant_name(f, kind, sub);
                    let label = format!("{}: {}", f.label, sub.label);
                    match parse(sub, get(&name), &label)? {
                        Some(x) => set_at(&mut obj, sub.path, x),
                        None => return Err(format!("{label}: missing")),
                    }
                }
                set_at(&mut v, f.path, obj);
            } else if let Some(x) = parse(f, get(f.path), f.label)? {
                set_at(&mut v, f.path, x);
            }
        }
    }
    serde_json::from_value(v).map_err(|e| format!("not a usable document: {e}"))
}

/// The page's label for a document path, for the review (`speed.mode.kp`
/// → "Controller: Proportional gain"). `None` for a path not on this
/// page (installation, probes) or a variant's `kind`.
#[must_use]
pub fn label_of(path: &str) -> Option<String> {
    SECTIONS.iter().flat_map(|s| s.fields).find_map(|f| {
        if f.path == path {
            return Some(f.label.to_owned());
        }
        let Kind::Variant(vars) = f.kind else {
            return None;
        };
        let rest = path.strip_prefix(f.path)?.strip_prefix('.')?;
        if rest == "kind" {
            return Some(f.label.to_owned());
        }
        vars.iter()
            .flat_map(|v| v.fields)
            .find(|sub| sub.path == rest)
            .map(|sub| format!("{}: {}", f.label, sub.label))
    })
}

/// The form name of a variant's field: `speed.mode.steps.band_k`.
#[must_use]
pub fn variant_name(f: &Field, kind: &str, sub: &Field) -> String {
    format!("{}.{}.{}", f.path, kind, sub.path)
}

/// `s` as the page's form: one `(name, text)` per field, in the page's
/// units; for a variant its `kind` and the fields of every variant (the
/// one in use from the document, the others from their `starts`); a
/// switch only when on, as a browser posts it.
#[must_use]
pub fn form_of(s: &Settings) -> Vec<(String, String)> {
    let v = serde_json::to_value(s).unwrap_or(Value::Null);
    let mut out = Vec::new();
    for sec in SECTIONS {
        for f in sec.fields {
            match f.kind {
                Kind::Variant(vars) => {
                    let kind = at(&v, &format!("{}.kind", f.path))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    out.push((format!("{}.kind", f.path), kind.to_owned()));
                    for var in vars {
                        for (i, sub) in var.fields.iter().enumerate() {
                            let t = if var.kind == kind {
                                shown(sub, at(&v, &format!("{}.{}", f.path, sub.path)))
                            } else {
                                var.starts.get(i).copied().unwrap_or_default().to_owned()
                            };
                            out.push((variant_name(f, var.kind, sub), t));
                        }
                    }
                }
                Kind::Bool => {
                    if at(&v, f.path) == Some(&Value::Bool(true)) {
                        out.push((f.path.to_owned(), "on".into()));
                    }
                }
                _ => out.push((f.path.to_owned(), shown(f, at(&v, f.path)))),
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Every path in the table exists in the document (a renamed field
    /// fails here, not on the page).
    #[test]
    fn labels_for_the_review() {
        assert_eq!(label_of("delta_t.on_k").as_deref(), Some("Switch on at"));
        assert_eq!(
            label_of("speed.mode.kp").as_deref(),
            Some("Controller: Proportional gain")
        );
        assert_eq!(label_of("speed.mode.kind").as_deref(), Some("Controller"));
        assert_eq!(label_of("installation.pwm_hz"), None);
    }

    /// Every variant has one start value per field.
    #[test]
    fn variants_have_their_starts() {
        for sec in SECTIONS {
            for f in sec.fields {
                if let Kind::Variant(vars) = f.kind {
                    for v in vars {
                        assert_eq!(v.fields.len(), v.starts.len(), "{} {}", f.path, v.kind);
                    }
                }
            }
        }
    }

    #[test]
    fn every_field_is_in_the_document() {
        let v = serde_json::to_value(Settings::reference()).unwrap();
        for sec in SECTIONS {
            for f in sec.fields {
                assert!(
                    at(&v, f.path).is_some(),
                    "{} is not in the document",
                    f.path
                );
            }
        }
    }

    /// Every control field of the document has a place on the page
    /// (offsets and the installation have their own pages).
    #[test]
    fn every_document_field_is_on_the_page() {
        let v = serde_json::to_value(Settings::reference()).unwrap();
        let mut paths = Vec::new();
        fn leaves(v: &Value, p: &str, out: &mut Vec<String>) {
            match v {
                Value::Object(m) if !m.contains_key("kind") => {
                    for (k, x) in m {
                        leaves(
                            x,
                            &if p.is_empty() {
                                k.clone()
                            } else {
                                format!("{p}.{k}")
                            },
                            out,
                        );
                    }
                }
                _ => out.push(p.to_owned()),
            }
        }
        leaves(&v, "", &mut paths);
        let on_page: Vec<&str> = SECTIONS
            .iter()
            .flat_map(|s| s.fields.iter().map(|f| f.path))
            .collect();
        for p in paths {
            let elsewhere = p == "format"
                || p.starts_with("installation.")
                || p.starts_with("offsets.")
                || p.starts_with("mail.")
                || p.starts_with("mqtt.")
                || p.starts_with("display.");
            assert!(
                elsewhere || on_page.contains(&p.as_str()),
                "{p} has no field on the page"
            );
        }
    }

    /// The reference posted back unchanged gives the reference.
    #[test]
    fn round_trip() {
        let r = Settings::reference();
        assert_eq!(apply(&form_of(&r), &r).unwrap(), r);
    }

    /// Shown units: 86 400 s as 24 h, 604 800 s as 7 days; edits come back
    /// in the document's units; a variant switch keeps only its fields.
    #[test]
    fn units_and_variants() {
        let r = Settings::reference();
        let f = form_of(&r);
        let get = |k: &str| f.iter().find(|(n, _)| n == k).unwrap().1.clone();
        assert_eq!(get("anti_seize.idle_limit_s"), "24");
        assert_eq!(get("anti_seize.purge_interval_s"), "7");
        assert_eq!(get("anti_seize.window_s"), "60");
        let mut f2 = f.clone();
        let set = |f: &mut Vec<(String, String)>, k: &str, v: &str| {
            f.iter_mut().find(|(n, _)| n == k).unwrap().1 = v.into();
        };
        set(&mut f2, "anti_seize.idle_limit_s", "48");
        set(&mut f2, "delta_t.collector_min_c", "");
        set(&mut f2, "speed.mode.kind", "steps");
        set(&mut f2, "speed.mode.steps.step_percent", "10");
        set(&mut f2, "speed.mode.steps.interval_s", "30");
        set(&mut f2, "speed.mode.steps.band_k", "1,5");
        let s = apply(&f2, &r).unwrap();
        assert_eq!(s.anti_seize.idle_limit_s, 172_800);
        assert_eq!(s.delta_t.collector_min_c, None);
        assert_eq!(
            s.speed.mode,
            costos_config::Mode::Steps {
                step_percent: 10,
                interval_s: 30,
                band_k: 1.5
            }
        );
        // And the document's own check still has the last word.
        set(&mut f2, "delta_t.off_k", "9");
        let bad = apply(&f2, &r).unwrap();
        assert!(
            bad.to_cycle_config()
                .unwrap_err()
                .to_string()
                .contains("switch-off ΔT")
        );
    }

    #[test]
    fn bad_input_names_the_field() {
        let r = Settings::reference();
        let mut f = form_of(&r);
        let set = |f: &mut Vec<(String, String)>, k: &str, v: &str| {
            f.iter_mut().find(|(n, _)| n == k).unwrap().1 = v.into();
        };
        set(&mut f, "anti_seize.start", "25:00");
        assert!(apply(&f, &r).unwrap_err().contains("Earliest start"));
        let mut f = form_of(&r);
        set(&mut f, "heat.flow.table.l_per_min", "0, 1, 2");
        assert!(apply(&f, &r).unwrap_err().contains("eleven values"));
        let mut f = form_of(&r);
        set(&mut f, "speed.kick_s", "-3");
        assert!(
            apply(&f, &r)
                .unwrap_err()
                .contains("Full speed after a start")
        );
        let mut f = form_of(&r);
        set(&mut f, "delta_t.on_k", "warm");
        assert!(apply(&f, &r).unwrap_err().contains("Switch on at"));
    }
}
