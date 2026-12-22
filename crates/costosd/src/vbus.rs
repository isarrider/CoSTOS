//! The `vbus2influx` backend: the BX Plus's own readings, for shadow mode.
//!
//! **Why.** In shadow mode (ARCHITECTURE 9, phase 1) the BX keeps
//! controlling the pump. CoSTOS runs the same control second on the BX's
//! sensor values and only *decides*; nothing is switched. It doesn't open
//! the VBus UART itself (only one program can, and vbus2influx already
//! does): it asks vbus2influx's HTTP endpoint for the latest values.
//!
//! **The endpoint.** `GET /` on vbus2influx's web server (port 11110 in the
//! reference installation) returns its latest `Measurements` as one JSON
//! object, for example
//!
//! ```json
//! {"time":"2026-11-29T19:30:01.123Z","temperature_01":12.3, …,
//!  "relay_01":100.0, …, "PWM_0_10V_A":34.0, "PWM_0_10V_B":0.0}
//! ```
//!
//! vbus2influx updates it about every 5 s (the recorded history has a
//! sample every 4.5–5.5 s). CoSTOS asks once per control second anyway,
//! so a new value is used as soon as it is there.
//!
//! **Mapping.** Which `temperature_NN` is which role is set with
//! `--vbus-sensors` (default `1,2,3,4,5`: S1 collector, S2 store bottom,
//! S3 store top, S4 flow, S5 return, as in installation.md). `0` means
//! "not configured" for S3–S5.
//!
//! **What counts as a fault** (every case gives the role a
//! [`SensorFault`], so the control and the supervisor treat it like a
//! broken sensor: no value, pump off where that matters):
//!
//! | Case | Fault | Why |
//! |---|---|---|
//! | HTTP error, timeout, not JSON | `ReadError` | vbus2influx down or restarting |
//! | `time` older than `--vbus-stale` (default 60 s) | `Stale` | VBus cable or BX gone, vbus2influx still serving its last value |
//! | `time` **unchanged** for longer than `--vbus-stale`, measured with the monotonic clock ([`Freshness`]) | `Stale` | the same, when the clock can't tell: after a step back (NTP corrects a wrong clock) a frozen value's `time` lies in the future, and by its age alone it would count as fresh until the clock caught up, possibly hours (found by the rehearsal of 22 Dec 2026, ARCHITECTURE 8.11). A `time` in the future that keeps changing is live data from a machine whose clock is ahead: accepted |
//! | **every** temperature exactly 0.0 | `Stale` | vbus2influx serves an all-zero placeholder until its first VBus packet; 0.0 °C would otherwise look like a real (cold) reading |
//! | value ≥ 800 °C / ≤ −800 °C | `OpenCircuit` / `ShortCircuit` | RESOL reports a broken sensor as 888.8 and a shorted one as −888.8 |
//! | field missing or not a number | `Missing` | mapping points at a field this vbus2influx version doesn't have |
//!
//! The BX's own pump state (`relay_01`) and speed (`PWM_0_10V_A`) are kept
//! as the [`Reference`] the shadow comparison checks CoSTOS against.

use costos_web::snapshot::EXTRA;
use std::time::{Duration, Instant};

use costos_core::{Celsius, Duty, Reading, SensorFault};
use costos_cycle::Readings;
use serde_json::Value;

use crate::backend::{Backend, RealTime, Reference, Tick};

/// Field numbers of S1..S5 in vbus2influx (`temperature_NN`); 0 = none.
pub type SensorMap = [u8; 5];

/// The reference installation: S1..S5 are `temperature_01`..`_05`.
pub const DEFAULT_MAP: SensorMap = [1, 2, 3, 4, 5];

/// Parses `--vbus-sensors`: five field numbers, `0` for "not configured"
/// (allowed for S3–S5 only; the control needs S1 and S2).
pub fn parse_map(s: &str) -> Result<SensorMap, String> {
    let parts: Vec<&str> = s.split(',').map(str::trim).collect();
    if parts.len() != 5 {
        return Err("--vbus-sensors: five numbers, S1..S5, e.g. 1,2,3,4,5".into());
    }
    let mut map = [0_u8; 5];
    for (slot, p) in map.iter_mut().zip(&parts) {
        *slot = p.parse().map_err(|e| format!("--vbus-sensors: {p}: {e}"))?;
        if *slot > 12 {
            return Err(format!(
                "--vbus-sensors: {p}: vbus2influx has temperature_01..12"
            ));
        }
    }
    if let [0, _, _, _, _] | [_, 0, _, _, _] = map {
        return Err("--vbus-sensors: S1 and S2 are required".into());
    }
    Ok(map)
}

/// Field numbers of S6..S10 (measured only, for display); 0 = none.
pub type ExtraMap = [u8; EXTRA];

/// The reference installation: S6..S8 are `temperature_06`..`_08`
/// (heating circuit, installation.md). S9/S10 exist only with the HAT:
/// the BX's inputs 9/10 are open.
pub const DEFAULT_EXTRA: ExtraMap = [6, 7, 8, 0, 0];

/// The HAT's S6..S10, under the VBus channel numbers they would have:
/// the metric names `costos_temperature_06` … `_10` (SW14).
pub const HAT_EXTRA: ExtraMap = [6, 7, 8, 9, 10];

/// Parses `--vbus-extra`: three to five field numbers for S6..S8 (and
/// S9, S10), `0` for none; missing ones are none.
pub fn parse_extra_map(s: &str) -> Result<ExtraMap, String> {
    let parts: Vec<&str> = s.split(',').map(str::trim).collect();
    if !(3..=EXTRA).contains(&parts.len()) {
        return Err("--vbus-extra: three to five numbers, S6..S10, e.g. 6,7,8 (0 = none)".into());
    }
    let mut map = [0_u8; EXTRA];
    for (slot, p) in map.iter_mut().zip(&parts) {
        *slot = p.parse().map_err(|e| format!("--vbus-extra: {p}: {e}"))?;
        if *slot > 12 {
            return Err(format!(
                "--vbus-extra: {p}: vbus2influx has temperature_01..12"
            ));
        }
    }
    Ok(map)
}

/// S6..S10 from the same endpoint body (S9/S10 only if mapped). They are only shown, never used by
/// the control. If the whole answer was unusable (endpoint down, stale,
/// placeholder), they get the same fault as S1.
#[must_use]
pub fn parse_extra(
    body: Option<&str>,
    extra: ExtraMap,
    base: &Snapshot,
) -> [Option<Reading>; EXTRA] {
    let whole = matches!(
        base.readings.collector,
        Err(SensorFault::ReadError | SensorFault::Stale)
    ) && base.readings.collector == base.readings.store_bottom;
    let obj = body.and_then(|b| match serde_json::from_str::<Value>(b) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    });
    extra.map(|n| {
        if n == 0 {
            return None;
        }
        if whole {
            return Some(base.readings.collector);
        }
        Some(
            obj.as_ref()
                .map_or(Err(SensorFault::ReadError), |o| field(o, n)),
        )
    })
}

/// Everything else vbus2influx delivers, raw: every numeric
/// `temperature_NN`, `irradiation_NN`, `flow_rate_NN` and `pressure_NN`
/// that isn't one of CoSTOS's own sensors (`used`), so the metrics can
/// carry all of vbus2influx's series under `costos_` too. On the
/// reference installation these are the BX's unused inputs (999.9 for an
/// open temperature input, full scale on the open irradiation input, 0
/// flow and pressure); they are mirrored as they are, not interpreted.
/// Nothing while the answer is unusable (down, stale, placeholder).
#[must_use]
pub fn parse_passthrough(body: Option<&str>, used: &[u8], base: &Snapshot) -> Vec<(String, f64)> {
    let whole = matches!(
        base.readings.collector,
        Err(SensorFault::ReadError | SensorFault::Stale)
    ) && base.readings.collector == base.readings.store_bottom;
    let Some(Ok(Value::Object(obj))) = (!whole)
        .then(|| body.map(serde_json::from_str::<Value>))
        .flatten()
    else {
        return Vec::new();
    };
    let mut out: Vec<(String, f64)> = obj
        .iter()
        .filter(|(k, _)| {
            ["temperature_", "irradiation_", "flow_rate_", "pressure_"]
                .iter()
                .any(|p| k.starts_with(p))
        })
        .filter(|(k, _)| {
            k.strip_prefix("temperature_")
                .and_then(|n| n.parse::<u8>().ok())
                .is_none_or(|n| !used.contains(&n))
        })
        .filter_map(|(k, v)| v.as_f64().map(|x| (k.clone(), x)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The `time` field of an endpoint body: when vbus2influx read the data.
#[must_use]
pub fn data_time(body: &str) -> Option<jiff::Timestamp> {
    let v: Value = serde_json::from_str(body).ok()?;
    v.get("time")?.as_str()?.parse().ok()
}

/// Age of the data in an endpoint body, seconds (negative if its clock is
/// ahead of this one).
#[must_use]
pub fn data_age(body: &str, now: jiff::Timestamp) -> Option<f64> {
    Some(now.duration_since(data_time(body)?).as_secs_f64())
}

/// One answer of the endpoint, already turned into readings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapshot {
    /// S1..S5 (S3..S5 `None` when not configured).
    pub readings: Readings,
    /// What the BX did with these values, if the fields are there.
    pub reference: Option<Reference>,
}

/// A RESOL temperature as a reading (888.8 = open, −888.8 = short).
fn resol_reading(v: f64) -> Reading {
    if v >= 800.0 {
        return Err(SensorFault::OpenCircuit);
    }
    if v <= -800.0 {
        return Err(SensorFault::ShortCircuit);
    }
    #[allow(clippy::cast_possible_truncation)]
    Celsius::new(v as f32).ok_or(SensorFault::ReadError)
}

/// The reading of one role from the JSON object.
fn field(obj: &serde_json::Map<String, Value>, number: u8) -> Reading {
    obj.get(&format!("temperature_{number:02}"))
        .and_then(Value::as_f64)
        .map_or(Err(SensorFault::Missing), resol_reading)
}

/// Every role with the same fault (endpoint down, data stale, …).
fn all(fault: SensorFault, map: SensorMap) -> Readings {
    let [_, _, top, flow, ret] = map;
    let opt = |n: u8| (n != 0).then_some(Err(fault));
    Readings {
        collector: Err(fault),
        store_bottom: Err(fault),
        store_top: opt(top),
        flow: opt(flow),
        ret: opt(ret),
    }
}

/// Turns one endpoint body into a [`Snapshot`]. `now` is the current time;
/// `stale` the oldest `time` still accepted. Pure, so it is tested without
/// a server.
pub fn parse(body: &str, map: SensorMap, now: jiff::Timestamp, stale: Duration) -> Snapshot {
    let fail = |f| Snapshot {
        readings: all(f, map),
        reference: None,
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(body) else {
        return fail(SensorFault::ReadError);
    };

    // Age of the data: vbus2influx stamps each measurement when it read it.
    let time = obj
        .get("time")
        .and_then(Value::as_str)
        .and_then(|t| t.parse::<jiff::Timestamp>().ok());
    let Some(time) = time else {
        return fail(SensorFault::ReadError);
    };
    let age = now.duration_since(time);
    let stale_limit = jiff::SignedDuration::try_from(stale).unwrap_or(jiff::SignedDuration::MAX);
    if age > stale_limit {
        return fail(SensorFault::Stale);
    }

    // The all-zero placeholder before vbus2influx's first VBus packet.
    let temps = (1..=12).filter_map(|n| obj.get(&format!("temperature_{n:02}")));
    let mut any = false;
    let mut all_zero = true;
    for v in temps {
        any = true;
        if v.as_f64() != Some(0.0) {
            all_zero = false;
        }
    }
    if any && all_zero {
        return fail(SensorFault::Stale);
    }

    let [s1, s2, s3, s4, s5] = map;
    let opt = |n: u8| (n != 0).then(|| field(&obj, n));
    let readings = Readings {
        collector: field(&obj, s1),
        store_bottom: field(&obj, s2),
        store_top: opt(s3),
        flow: opt(s4),
        ret: opt(s5),
    };
    let reference = match (
        obj.get("relay_01").and_then(Value::as_f64),
        obj.get("PWM_0_10V_A").and_then(Value::as_f64),
    ) {
        (Some(relay), Some(pwm)) => Some(Reference {
            pump_on: relay > 0.0,
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            speed_percent: pwm.clamp(0.0, 100.0).round() as u8,
        }),
        _ => None,
    };
    Snapshot {
        readings,
        reference,
    }
}

/// How long the endpoint has been serving the same `time`, by the
/// monotonic clock, which no clock correction can move (see the fault
/// table in the module docs).
#[derive(Clone, Copy, Debug, Default)]
pub struct Freshness {
    /// The newest `time` seen and when it first appeared.
    last: Option<(jiff::Timestamp, Instant)>,
}

impl Freshness {
    /// Notes the `time` of an answer received at `now`; returns for how
    /// long it has been the same. Any change counts as new data, also a
    /// jump back: that is vbus2influx after a clock correction.
    pub fn unchanged_for(&mut self, time: jiff::Timestamp, now: Instant) -> Duration {
        match self.last {
            Some((t, since)) if t == time => now.saturating_duration_since(since),
            _ => {
                self.last = Some((time, now));
                Duration::ZERO
            }
        }
    }
}

/// Shadow-mode backend: real time, readings from vbus2influx, outputs
/// only recorded.
pub struct Vbus2Influx {
    url: String,
    map: SensorMap,
    stale: Duration,
    clock: RealTime,
    agent: ureq::Agent,
    last: Option<Reference>,
    extra: ExtraMap,
    extra_last: [Option<Reading>; EXTRA],
    passthrough_last: Vec<(String, f64)>,
    age_last: Option<f64>,
    duty: Duty,
    failures: u64,
    fresh: Freshness,
}

impl Vbus2Influx {
    /// `url` e.g. `http://localhost:11110/`. The time of day (for the
    /// anti-seize window and the night check) is UTC, as everywhere.
    #[must_use]
    pub fn new(url: String, map: SensorMap, extra: ExtraMap, stale: Duration) -> Self {
        // Short timeout: a hanging request must not stall the control second.
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(800)))
            .build()
            .into();
        Self {
            url,
            map,
            stale,
            clock: RealTime::new(),
            agent,
            last: None,
            extra,
            extra_last: [None; EXTRA],
            passthrough_last: Vec::new(),
            age_last: None,
            duty: Duty::OFF,
            failures: 0,
            fresh: Freshness::default(),
        }
    }

    fn fetch(&mut self) -> Option<String> {
        let mut resp = self.agent.get(&self.url).call().ok()?;
        resp.body_mut().read_to_string().ok()
    }
}

impl Backend for Vbus2Influx {
    fn tick(&mut self) -> Tick {
        self.clock.tick()
    }

    fn read(&mut self) -> Readings {
        let body = self.fetch();
        // Served unchanged for too long: stale, whatever the clocks say.
        let frozen = body
            .as_deref()
            .and_then(data_time)
            .is_some_and(|t| self.fresh.unchanged_for(t, Instant::now()) > self.stale);
        let snap = match &body {
            Some(_) if frozen => Snapshot {
                readings: all(SensorFault::Stale, self.map),
                reference: None,
            },
            Some(body) => parse(body, self.map, jiff::Timestamp::now(), self.stale),
            None => Snapshot {
                readings: all(SensorFault::ReadError, self.map),
                reference: None,
            },
        };
        self.extra_last = parse_extra(body.as_deref(), self.extra, &snap);
        self.age_last = body
            .as_deref()
            .and_then(|b| data_age(b, jiff::Timestamp::now()));
        let used: Vec<u8> = self
            .map
            .iter()
            .chain(self.extra.iter())
            .copied()
            .filter(|&n| n != 0)
            .collect();
        self.passthrough_last = parse_passthrough(body.as_deref(), &used, &snap);
        if snap.reference.is_none() {
            self.failures = self.failures.saturating_add(1);
        }
        self.last = snap.reference;
        snap.readings
    }

    fn apply(&mut self, duty: Duty) {
        // Shadow mode: nothing is switched; the decision is only kept.
        self.duty = duty;
    }

    fn reference(&self) -> Option<Reference> {
        self.last
    }

    fn extra(&self) -> [Option<Reading>; EXTRA] {
        self.extra_last
    }

    fn passthrough(&self) -> &[(String, f64)] {
        &self.passthrough_last
    }

    fn lateness(&self) -> Option<Duration> {
        Some(self.clock.lateness())
    }

    fn health(&self) -> Vec<(&'static str, f64)> {
        #[allow(clippy::cast_precision_loss)]
        let mut v = vec![("vbus_unusable_seconds_total", self.failures as f64)];
        if let Some(a) = self.age_last {
            v.push(("vbus_data_age_seconds", a));
        }
        v
    }

    fn status(&self) -> String {
        format!(
            "vbus2influx: {} ({} seconds without usable data)",
            self.url, self.failures
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

    const NOW: &str = "2026-11-29T12:00:00Z";

    fn now() -> jiff::Timestamp {
        NOW.parse().unwrap()
    }

    fn body(time: &str, t1: f64, relay: f64, pwm: f64) -> String {
        format!(
            r#"{{"time":"{time}","temperature_01":{t1},"temperature_02":40.5,
            "temperature_03":45.0,"temperature_04":38.0,"temperature_05":30.0,
            "temperature_06":0.0,"temperature_07":0.0,"temperature_08":0.0,
            "temperature_09":0.0,"irradiation_10":0.0,"temperature_11":0.0,
            "temperature_12":0.0,"relay_01":{relay},"PWM_0_10V_A":{pwm},
            "PWM_0_10V_B":0.0}}"#
        )
    }

    fn c(r: Reading) -> f32 {
        r.unwrap().get()
    }

    /// The same `time` ages by the monotonic clock; any other `time`, also
    /// an earlier one, starts again.
    #[test]
    fn freshness_ignores_the_clock() {
        let mut f = Freshness::default();
        let t0 = Instant::now();
        let at = |s: u64| t0.checked_add(Duration::from_secs(s)).unwrap();
        let ahead: jiff::Timestamp = "2026-11-29T13:00:00Z".parse().unwrap();
        assert_eq!(f.unchanged_for(ahead, at(0)), Duration::ZERO);
        assert_eq!(f.unchanged_for(ahead, at(61)), Duration::from_secs(61));
        assert_eq!(f.unchanged_for(now(), at(62)), Duration::ZERO);
        assert_eq!(f.unchanged_for(now(), at(65)), Duration::from_secs(3));
    }

    /// Through the backend: a frozen value stamped an hour ahead (the
    /// clock was corrected back) is good at first and stale after the
    /// limit; one that changes stays good.
    #[test]
    fn a_frozen_value_from_the_future_goes_stale() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let future = |s: i64| {
            let t = jiff::Timestamp::now()
                .checked_add(jiff::SignedDuration::from_secs(3600 + s))
                .unwrap();
            t.to_string()
        };
        // Answers 1 and 2 the same `time`, answer 3 another one.
        let first = future(0);
        let times = [first.clone(), first, future(5)];
        let server = std::thread::spawn(move || {
            for time in times {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0_u8; 2048];
                let _ = s.read(&mut buf).unwrap();
                let b = body(&time, 60.0, 100.0, 34.0);
                write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                )
                .unwrap();
            }
        });
        let mut v = Vbus2Influx::new(url, DEFAULT_MAP, DEFAULT_EXTRA, Duration::from_millis(50));
        assert!((c(v.read().collector) - 60.0).abs() < 1e-3);
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(v.read().collector, Err(SensorFault::Stale));
        assert_eq!(v.reference(), None);
        assert!((c(v.read().collector) - 60.0).abs() < 1e-3);
        server.join().unwrap();
    }

    #[test]
    fn maps_fields_and_reference() {
        let s = parse(
            &body("2026-11-29T11:59:57.5Z", 55.0, 100.0, 34.0),
            DEFAULT_MAP,
            now(),
            Duration::from_secs(60),
        );
        assert!((c(s.readings.collector) - 55.0).abs() < 1e-4);
        assert!((c(s.readings.store_bottom) - 40.5).abs() < 1e-4);
        assert!((c(s.readings.ret.unwrap()) - 30.0).abs() < 1e-4);
        assert_eq!(
            s.reference,
            Some(Reference {
                pump_on: true,
                speed_percent: 34
            })
        );
    }

    /// RUSTSEC-2026-0650: a hostile answer nesting deeply through
    /// serde_json's `RawValue` marker overflowed the stack before
    /// serde_json 1.0.157 (it is compiled in, axum enables `raw_value`):
    /// the daemon aborted. Now it is an unreadable answer like any other:
    /// every sensor faulty, the pump off. Found by `cargo deny` (8.9);
    /// the payload is the advisory's own.
    #[test]
    fn deeply_nested_raw_value_is_an_error_not_a_crash() {
        let mut nested = "1".to_string();
        for _ in 0..400 {
            let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
                .replace('\\', "\\u005c")
                .replace('"', "\\u0022");
            nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
        }
        let s = parse(&nested, DEFAULT_MAP, now(), Duration::from_secs(60));
        assert!(s.readings.collector.is_err());
        assert!(s.readings.store_bottom.is_err());
        assert_eq!(s.reference, None);
    }

    #[test]
    fn faults() {
        let st = Duration::from_secs(60);
        // Stale.
        let s = parse(
            &body("2026-11-29T11:58:00Z", 55.0, 0.0, 0.0),
            DEFAULT_MAP,
            now(),
            st,
        );
        assert_eq!(s.readings.collector, Err(SensorFault::Stale));
        // RESOL open / short codes.
        let s = parse(&body(NOW, 888.8, 0.0, 0.0), DEFAULT_MAP, now(), st);
        assert_eq!(s.readings.collector, Err(SensorFault::OpenCircuit));
        let s = parse(&body(NOW, -888.8, 0.0, 0.0), DEFAULT_MAP, now(), st);
        assert_eq!(s.readings.collector, Err(SensorFault::ShortCircuit));
        // Not JSON.
        let s = parse("<html>", DEFAULT_MAP, now(), st);
        assert_eq!(s.readings.store_bottom, Err(SensorFault::ReadError));
        // A field that isn't there.
        let s = parse(&body(NOW, 55.0, 0.0, 0.0), [1, 2, 0, 0, 13], now(), st);
        assert_eq!(s.readings.ret, Some(Err(SensorFault::Missing)));
        assert_eq!(s.readings.store_top, None);
    }

    /// vbus2influx's placeholder before its first packet: all zero, but a
    /// current time. Must not be taken for 0 °C everywhere.
    #[test]
    fn all_zero_placeholder_is_stale() {
        let mut b = body(NOW, 0.0, 0.0, 0.0);
        b = b
            .replace("40.5", "0.0")
            .replace("45.0", "0.0")
            .replace("38.0", "0.0")
            .replace("30.0", "0.0");
        let s = parse(&b, DEFAULT_MAP, now(), Duration::from_secs(60));
        assert_eq!(s.readings.collector, Err(SensorFault::Stale));
        assert_eq!(s.reference, None);
    }

    #[test]
    fn extra_sensors() {
        let st = Duration::from_secs(60);
        let b = body(NOW, 55.0, 0.0, 0.0)
            .replace(r#""temperature_07":0.0"#, r#""temperature_07":38.5"#);
        let base = parse(&b, DEFAULT_MAP, now(), st);
        let e = parse_extra(Some(&b), DEFAULT_EXTRA, &base);
        assert!((c(e[1].unwrap()) - 38.5).abs() < 1e-4);
        let e = parse_extra(Some(&b), [6, 0, 13, 0, 0], &base);
        assert_eq!((e[1], e[2]), (None, Some(Err(SensorFault::Missing))));
        // Whole answer stale: S6..S8 stale too.
        let old = body("2026-11-29T11:00:00Z", 55.0, 0.0, 0.0);
        let base = parse(&old, DEFAULT_MAP, now(), st);
        let e = parse_extra(Some(&old), DEFAULT_EXTRA, &base);
        assert_eq!(e[0], Some(Err(SensorFault::Stale)));
        assert_eq!(parse_extra_map("6,7,8").unwrap(), DEFAULT_EXTRA);
        assert!(parse_extra_map("6,7").is_err());
        // S9/S10 optional; more than five is an error.
        assert_eq!(parse_extra_map("6,7,8,9,10").unwrap(), HAT_EXTRA);
        assert_eq!(parse_extra_map("6,0,8,11").unwrap(), [6, 0, 8, 11, 0]);
        assert!(parse_extra_map("1,2,3,4,5,6").is_err());
    }

    #[test]
    fn passthrough_of_the_unused_inputs() {
        let st = Duration::from_secs(60);
        let b = body(NOW, 55.0, 0.0, 0.0)
            .replace(r#""temperature_09":0.0"#, r#""temperature_09":999.9"#);
        let base = parse(&b, DEFAULT_MAP, now(), st);
        let p = parse_passthrough(Some(&b), &[1, 2, 3, 4, 5, 6, 7, 8], &base);
        let names: Vec<&str> = p.iter().map(|(k, _)| k.as_str()).collect();
        assert!(names.contains(&"temperature_09"));
        assert!(names.contains(&"irradiation_10"));
        assert!(
            !names.contains(&"temperature_01"),
            "own sensors are not mirrored"
        );
        assert!(
            !names
                .iter()
                .any(|n| n.starts_with("relay") || n.starts_with("PWM"))
        );
        assert!(
            p.iter()
                .any(|(k, v)| k == "temperature_09" && (*v - 999.9).abs() < 1e-9)
        );
        // Stale answer: nothing.
        let old = body("2026-11-29T11:00:00Z", 55.0, 0.0, 0.0);
        let base = parse(&old, DEFAULT_MAP, now(), st);
        assert!(parse_passthrough(Some(&old), &[1], &base).is_empty());
    }

    #[test]
    fn age() {
        let a = data_age(&body("2026-11-29T11:59:50Z", 1.0, 0.0, 0.0), now()).unwrap();
        assert!((a - 10.0).abs() < 1e-9);
        assert!(data_age("{}", now()).is_none());
    }

    #[test]
    fn sensor_map() {
        assert_eq!(parse_map("1,2,3,4,5").unwrap(), DEFAULT_MAP);
        assert_eq!(parse_map("1, 2, 0, 0, 0").unwrap(), [1, 2, 0, 0, 0]);
        assert!(parse_map("0,2,3,4,5").is_err());
        assert!(parse_map("1,2,3").is_err());
        assert!(parse_map("1,2,3,4,13").is_err());
    }

    /// Against a real (tiny) HTTP server: request, timeout handling, body.
    #[test]
    fn reads_from_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let now = jiff::Timestamp::now().to_string();
        let payload = body(&now, 61.5, 0.0, 0.0);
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
        let mut b = Vbus2Influx::new(
            format!("http://{addr}/"),
            DEFAULT_MAP,
            DEFAULT_EXTRA,
            Duration::from_secs(60),
        );
        let r = b.read();
        server.join().unwrap();
        assert!((c(r.collector) - 61.5).abs() < 1e-4);
        assert_eq!(
            b.reference(),
            Some(Reference {
                pump_on: false,
                speed_percent: 0
            })
        );
        // Nobody listening any more: a read error, not a hang.
        let r = b.read();
        assert_eq!(r.collector, Err(SensorFault::ReadError));
    }

    /// Fuzzing (`costos-fuzz`): vbus2influx's answer is outside input. A
    /// reading must be a sensor fault or a finite temperature, never NaN
    /// or infinite (1e308 as f32 is infinite: it must become a fault, not
    /// a value the checks downstream have to be trusted to catch); the
    /// reference speed a whole percent; the extras and passthrough must
    /// cope with the same body.
    #[test]
    fn fuzz_endpoint_body() {
        let seed = body("2026-11-29T11:59:57.5Z", 55.0, 100.0, 34.0);
        let off = body("2026-11-29T11:59:30Z", 12.5, 0.0, 0.0);
        costos_fuzz::run(
            "vbus_body",
            &[seed.as_bytes(), off.as_bytes()],
            20_000,
            |b| {
                let text = String::from_utf8_lossy(b);
                let s = parse(&text, DEFAULT_MAP, now(), Duration::from_secs(60));
                let r = &s.readings;
                let all = [
                    Some(r.collector),
                    Some(r.store_bottom),
                    r.store_top,
                    r.flow,
                    r.ret,
                ];
                for c in all.into_iter().flatten().flatten() {
                    assert!(c.get().is_finite(), "reading {c:?} from {text}");
                }
                if let Some(refr) = s.reference {
                    assert!(refr.speed_percent <= 100, "speed {refr:?}");
                }
                for x in parse_extra(Some(&text), DEFAULT_EXTRA, &s)
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    assert!(x.get().is_finite(), "extra {x:?}");
                }
                let _ = parse_passthrough(Some(&text), &[1, 2, 3, 4, 5], &s);
                r.collector.is_ok()
            },
        );
    }
}
