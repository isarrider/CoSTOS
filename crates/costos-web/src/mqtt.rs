//! MQTT for Settings → Integrations and the daemon's publisher
//! (ARCHITECTURE 6.4): the form, a connection test, and the messages.
//!
//! **What is here, what is in `costosd`.** The daemon's thread
//! (`costosd` `mqtt.rs`) keeps the connection and sends; everything it
//! sends is built here, as pure functions of a [`Snapshot`], so it is
//! tested without a broker: [`state`], [`discovery`], [`trigger`].
//!
//! **Topics** (`<t>` = `mqtt.topic`, default `costos`; `<p>` = the
//! discovery prefix, default `homeassistant`; `<id>` = the client id):
//!
//! | Topic | Payload | Retained |
//! |---|---|---|
//! | `<t>/status` | `online`; `offline` as the last will (the broker sends it when CoSTOS goes away without saying goodbye) and at a clean stop | yes |
//! | `<t>/state` | one JSON object with every value ([`state`]) | yes, so Home Assistant has the values right after its own restart |
//! | `<p>/<component>/<id>/<key>/config` | one Home Assistant entity each ([`discovery`]); empty for a sensor that isn't configured, which removes an entity made before | yes |
//!
//! **Read only:** nothing is subscribed to (the module docs of
//! `costos_config::mqtt`).
//!
//! **The connection test** ([`test_connection`]) speaks just enough MQTT
//! 3.1.1 to ask the broker: CONNECT with the user and password, read the
//! CONNACK, DISCONNECT. Its answer says what went wrong in words (wrong
//! password, not authorized, no broker at that address), so this crate
//! needs no MQTT library.

use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::time::Duration;

use costos_config::mqtt::Mqtt;
use serde_json::{Map, Value, json};

use crate::Snapshot;
use crate::snapshot::STORE_MAX_NOTICE;

/// What Settings → Integrations posts for MQTT (every field a string, as
/// a browser sends it; checkboxes present only when ticked).
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct MqttForm {
    /// The session's form token.
    #[serde(default)]
    pub csrf: String,
    /// Checkbox.
    #[serde(default)]
    pub enabled: Option<String>,
    /// Broker host.
    #[serde(default)]
    pub host: String,
    /// Port.
    #[serde(default)]
    pub port: String,
    /// Login.
    #[serde(default)]
    pub user: String,
    /// Client id.
    #[serde(default)]
    pub client_id: String,
    /// Base topic.
    #[serde(default)]
    pub topic: String,
    /// Checkbox.
    #[serde(default)]
    pub discovery: Option<String>,
    /// Discovery prefix.
    #[serde(default)]
    pub discovery_prefix: String,
    /// Seconds between state messages.
    #[serde(default)]
    pub every_s: String,
}

fn ticked(b: bool) -> Option<String> {
    b.then(|| "on".to_owned())
}

/// The form for a section.
#[must_use]
pub fn form_of(m: &Mqtt) -> MqttForm {
    MqttForm {
        csrf: String::new(),
        enabled: ticked(m.enabled),
        host: m.host.clone(),
        port: m.port.to_string(),
        user: m.user.clone(),
        client_id: m.client_id.clone(),
        topic: m.topic.clone(),
        discovery: ticked(m.discovery),
        discovery_prefix: m.discovery_prefix.clone(),
        every_s: m.every_s.to_string(),
    }
}

/// The posted form as a section; the numbers checked here, the rest by
/// `Mqtt::validate` when the draft is saved.
///
/// # Errors
///
/// A number that isn't one.
pub fn mqtt_from(f: &MqttForm) -> Result<Mqtt, String> {
    let port = f
        .port
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("Port: \"{}\" is not 1-65535", f.port.trim()))?;
    let every_s = f
        .every_s
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("Every: \"{}\" is not a number of seconds", f.every_s.trim()))?;
    Ok(Mqtt {
        enabled: f.enabled.is_some(),
        host: f.host.trim().to_owned(),
        port,
        user: f.user.trim().to_owned(),
        client_id: f.client_id.trim().to_owned(),
        topic: f.topic.trim().trim_matches('/').to_owned(),
        discovery: f.discovery.is_some(),
        discovery_prefix: f.discovery_prefix.trim().trim_matches('/').to_owned(),
        every_s,
    })
}

// --- the messages -------------------------------------------------------

/// `<t>/status`.
#[must_use]
pub fn status_topic(m: &Mqtt) -> String {
    format!("{}/status", m.topic)
}

/// `<t>/state`.
#[must_use]
pub fn state_topic(m: &Mqtt) -> String {
    format!("{}/state", m.topic)
}

/// A number rounded to `d` decimals for the JSON (`null` for none or a
/// non-finite value).
fn num(v: Option<f64>, d: i32) -> Value {
    v.filter(|x| x.is_finite()).map_or(Value::Null, |x| {
        let f = 10_f64.powi(d);
        json!((x * f).round() / f)
    })
}

/// The state message: every value of the second, as one JSON object.
/// Keys are stable (Home Assistant's value templates name them):
/// `s1` … `s10` (°C, `null` while faulty or not configured), `pump_percent`,
/// `requested_percent`, `pump_on`, `delta_t`, `heat_w`, `store_kwh`,
/// `heat_kwh`, `pump_hours`, `pump_starts`, `pump_kwh`, `alarm` (any
/// alarm), `alarms` (their words), `inhibit`, `intervention`,
/// `interventions`, `latched`, `mode`, `time`.
#[must_use]
pub fn state(s: &Snapshot) -> String {
    let mut o = Map::new();
    for (i, sensor) in s.sensors.iter().chain(s.extra.iter()).enumerate() {
        o.insert(
            format!("s{}", i.saturating_add(1)),
            num(sensor.celsius.map(f64::from), 1),
        );
    }
    o.insert("pump_percent".into(), json!(s.pump.percent));
    o.insert("requested_percent".into(), json!(s.pump.requested_percent));
    o.insert("pump_on".into(), json!(s.pump.percent > 0));
    o.insert("delta_t".into(), num(s.control.delta_t.map(f64::from), 1));
    // 0 W while the pump is off (no gaps in Home Assistant's graph); null
    // only while it runs and the output can't be computed (a sensor).
    let heat = if s.pump.percent == 0 {
        Some(s.pump.heat_w.map_or(0.0, f64::from))
    } else {
        s.pump.heat_w.map(f64::from)
    };
    o.insert("heat_w".into(), num(heat, 0));
    o.insert("store_kwh".into(), num(s.control.store_kwh, 2));
    o.insert("heat_kwh".into(), num(Some(s.counters.heat_kwh), 2));
    o.insert("pump_hours".into(), num(Some(s.counters.pump_hours), 2));
    o.insert("pump_starts".into(), json!(s.counters.starts));
    o.insert("pump_kwh".into(), num(Some(s.counters.pump_kwh), 3));
    // The store-maximum notice is no alarm (the store is simply full on a
    // sunny afternoon): `alarm` and `alarms` leave it out, so an alarm
    // automation in Home Assistant doesn't fire every sunny day; it has
    // its own `store_max` (found writing the Home Assistant example).
    let real: Vec<&str> = s
        .alarms
        .iter()
        .map(String::as_str)
        .filter(|a| *a != STORE_MAX_NOTICE)
        .collect();
    o.insert("alarm".into(), json!(!real.is_empty()));
    o.insert("alarms".into(), json!(real.join(", ")));
    o.insert("store_max".into(), json!(s.control.store_max_reached));
    o.insert("inhibit".into(), json!(s.inhibit));
    o.insert("intervention".into(), json!(!s.interventions.is_empty()));
    o.insert("interventions".into(), json!(s.interventions.join(", ")));
    o.insert("latched".into(), json!(s.latched));
    // Manual mode's duty, % (0 = held off), or null when automatic.
    o.insert("manual".into(), json!(s.manual.as_ref().map(|m| m.percent)));
    o.insert(
        "mode".into(),
        json!(match &s.mode {
            crate::snapshot::Mode::Simulator { .. } => "simulator",
            crate::snapshot::Mode::Shadow { .. } => "shadow",
            crate::snapshot::Mode::Hat { drive: true, .. } => "hat",
            crate::snapshot::Mode::Hat { drive: false, .. } => "hat beside the BX",
        }),
    );
    // ISO 8601 in UTC (2026-12-22T00:14:05Z): machines convert themselves.
    o.insert("time".into(), json!(crate::timefmt::iso(s.t_ms)));
    Value::Object(o).to_string()
}

/// What [`trigger`] compares: pump running, alarms, inhibit,
/// interventions, manual duty.
pub type Trigger = (bool, Vec<String>, bool, Vec<String>, Option<u8>);

/// What makes a state message go out at once instead of at the next
/// `every_s`: the pump starting or stopping, an alarm, the inhibit or an
/// intervention coming or going, manual mode starting, changing or
/// ending. Compare two seconds' values.
#[must_use]
pub fn trigger(s: &Snapshot) -> Trigger {
    (
        s.pump.percent > 0,
        s.alarms.clone(),
        s.inhibit,
        s.interventions.clone(),
        s.manual.as_ref().map(|m| m.percent),
    )
}

/// One Home Assistant entity.
struct Entity {
    /// `sensor` or `binary_sensor`.
    component: &'static str,
    /// The key in the state message, also the entity's id part.
    key: String,
    /// Its name in Home Assistant (shown after the device's name).
    name: String,
    /// Extra fields of the config (unit, classes, …).
    extra: Value,
    /// `false`: publish an empty config, which removes the entity.
    present: bool,
}

/// The entities for this snapshot: the configured sensors, the pump, the
/// heat, the counters, the alarms.
fn entities(s: &Snapshot) -> Vec<Entity> {
    let temp = json!({
        "device_class": "temperature",
        "unit_of_measurement": "°C",
        "state_class": "measurement",
        "suggested_display_precision": 1,
    });
    let mut v: Vec<Entity> = s
        .sensors
        .iter()
        .chain(s.extra.iter())
        .enumerate()
        .map(|(i, sensor)| Entity {
            component: "sensor",
            key: format!("s{}", i.saturating_add(1)),
            name: format!("{} {}", sensor.label, sensor.role),
            extra: temp.clone(),
            present: sensor.configured,
        })
        .collect();
    let sensor = |key: &str, name: &str, extra: Value| Entity {
        component: "sensor",
        key: key.into(),
        name: name.into(),
        extra,
        present: true,
    };
    // The state carries JSON booleans; the template turns them into
    // Home Assistant's own ON/OFF (its default payloads), which doesn't
    // depend on how a `true` would be rendered as text.
    let binary = |key: &str, name: &str, class: &str| Entity {
        component: "binary_sensor",
        key: key.into(),
        name: name.into(),
        extra: json!({
            "device_class": class,
            "value_template": format!("{{{{ 'ON' if value_json.{key} else 'OFF' }}}}"),
        }),
        present: true,
    };
    v.push(sensor(
        "pump_percent",
        "Pump speed",
        json!({"unit_of_measurement": "%", "state_class": "measurement", "icon": "mdi:pump"}),
    ));
    v.push(sensor(
        "delta_t",
        "ΔT collector - store",
        json!({"unit_of_measurement": "K", "state_class": "measurement", "suggested_display_precision": 1}),
    ));
    v.push(sensor(
        "heat_w",
        "Heat output",
        json!({"device_class": "power", "unit_of_measurement": "W", "state_class": "measurement"}),
    ));
    v.push(sensor(
        "store_kwh",
        "Store content",
        json!({"device_class": "energy_storage", "unit_of_measurement": "kWh", "state_class": "measurement"}),
    ));
    v.push(sensor(
        "heat_kwh",
        "Heat into the store",
        json!({"device_class": "energy", "unit_of_measurement": "kWh", "state_class": "total_increasing"}),
    ));
    v.push(sensor(
        "pump_kwh",
        "Pump electricity",
        json!({"device_class": "energy", "unit_of_measurement": "kWh", "state_class": "total_increasing"}),
    ));
    v.push(sensor(
        "pump_hours",
        "Pump running time",
        json!({"device_class": "duration", "unit_of_measurement": "h", "state_class": "total_increasing", "entity_category": "diagnostic"}),
    ));
    v.push(sensor(
        "pump_starts",
        "Pump starts",
        json!({"state_class": "total_increasing", "icon": "mdi:counter", "entity_category": "diagnostic"}),
    ));
    v.push(sensor(
        "alarms",
        "Alarms",
        json!({"icon": "mdi:alert", "entity_category": "diagnostic"}),
    ));
    v.push(binary("pump_on", "Pump", "running"));
    v.push(binary("alarm", "Alarm", "problem"));
    v.push(binary("inhibit", "Pump inhibited", "problem"));
    v.push(binary("intervention", "Safety intervention", "problem"));
    // The store is full: loading stops until it cools (no problem).
    v.push(binary("store_max", "Store maximum reached", "heat"));
    // On while someone runs the pump by hand (no device class: neither a
    // problem nor running).
    v.push(Entity {
        component: "binary_sensor",
        key: "manual".into(),
        name: "Manual mode".into(),
        extra: json!({
            "value_template": "{{ 'ON' if value_json.manual is not none else 'OFF' }}",
            "icon": "mdi:hand-back-right",
        }),
        present: true,
    });
    v
}

/// The discovery messages: `(topic, payload)`, every one retained. An
/// empty payload removes an entity (a sensor that isn't configured). Off
/// in the settings: none (what was published before stays until removed
/// in Home Assistant or by switching discovery on and the sensor off).
#[must_use]
pub fn discovery(m: &Mqtt, s: &Snapshot, version: &str) -> Vec<(String, String)> {
    if !m.discovery {
        return Vec::new();
    }
    let device = json!({
        "identifiers": [format!("costos_{}", m.client_id)],
        "name": "CoSTOS",
        "manufacturer": "CoSTOS (github.com/isarrider/CoSTOS)",
        "model": "Solar thermal controller",
        "sw_version": version,
    });
    entities(s)
        .into_iter()
        .map(|e| {
            let topic = format!(
                "{}/{}/{}/{}/config",
                m.discovery_prefix, e.component, m.client_id, e.key
            );
            if !e.present {
                return (topic, String::new());
            }
            let mut c = json!({
                "name": e.name,
                "unique_id": format!("{}_{}", m.client_id, e.key),
                // The entity id to suggest (sensor.costos_s1, …); Home
                // Assistant replaced `object_id` by this in 2025.10.
                "default_entity_id": format!("{}.costos_{}", e.component, e.key),
                "state_topic": state_topic(m),
                "value_template": format!("{{{{ value_json.{} }}}}", e.key),
                "availability_topic": status_topic(m),
                "payload_available": "online",
                "payload_not_available": "offline",
                "device": device,
            });
            if let (Some(c), Some(extra)) = (c.as_object_mut(), e.extra.as_object()) {
                for (k, v) in extra {
                    c.insert(k.clone(), v.clone());
                }
            }
            (topic, c.to_string())
        })
        .collect()
}

// --- the connection test -------------------------------------------------

/// MQTT's variable-length "remaining length".
fn remaining_length(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = u8::try_from(n % 128).unwrap_or(0);
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

/// A UTF-8 string field: 2-byte length, the bytes.
fn field(s: &str, out: &mut Vec<u8>) {
    let b = s.as_bytes();
    let n = u16::try_from(b.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(b.get(..usize::from(n)).unwrap_or(b));
}

/// An MQTT 3.1.1 CONNECT packet (clean session, keep-alive 30 s).
#[must_use]
pub fn connect_packet(client_id: &str, user: &str, password: Option<&str>) -> Vec<u8> {
    let mut body = Vec::new();
    field("MQTT", &mut body);
    body.push(4); // protocol level 3.1.1
    let mut flags = 0x02_u8; // clean session
    if !user.is_empty() {
        flags |= 0x80;
        if password.is_some() {
            flags |= 0x40;
        }
    }
    body.push(flags);
    body.extend_from_slice(&30_u16.to_be_bytes());
    field(client_id, &mut body);
    if !user.is_empty() {
        field(user, &mut body);
        if let Some(p) = password {
            field(p, &mut body);
        }
    }
    let mut out = vec![0x10];
    remaining_length(body.len(), &mut out);
    out.extend_from_slice(&body);
    out
}

/// What a CONNACK return code means, in words.
#[must_use]
pub fn connack_words(code: u8) -> &'static str {
    match code {
        0 => "accepted",
        1 => "refused: the broker doesn't speak MQTT 3.1.1",
        2 => "refused: the client id is not allowed (change it, or another device uses it)",
        3 => "refused: the broker is unavailable",
        4 => "refused: wrong user name or password",
        5 => "refused: not authorized (the user may not connect)",
        _ => "refused: an unknown reason",
    }
}

/// Connects once with the section's values and `password` (`-test`
/// appended to the client id, so a running CoSTOS isn't thrown off the
/// broker), reads the answer and disconnects.
///
/// # Errors
///
/// The broker can't be reached, or refuses (the words say why).
pub fn test_connection(
    m: &Mqtt,
    password: Option<&str>,
    timeout: Duration,
) -> Result<String, String> {
    if m.host.trim().is_empty() {
        return Err("no broker set".into());
    }
    let addr = (m.host.as_str(), m.port)
        .to_socket_addrs()
        .map_err(|e| format!("{}: {e}", m.host))?
        .next()
        .ok_or_else(|| format!("{}: no address", m.host))?;
    let mut s = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("{}:{}: {e}", m.host, m.port))?;
    s.set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let id: String = format!("{}-test", m.client_id).chars().take(23).collect();
    s.write_all(&connect_packet(&id, &m.user, password))
        .map_err(|e| format!("sending: {e}"))?;
    let mut ack = [0_u8; 4];
    s.read_exact(&mut ack).map_err(|e| {
        format!("no answer from the broker: {e} (is it an MQTT broker, without TLS?)")
    })?;
    if ack.first() != Some(&0x20) || ack.get(1) != Some(&2) {
        return Err("the answer is not MQTT (is it an MQTT broker, without TLS?)".into());
    }
    let code = ack.get(3).copied().unwrap_or(0xff);
    // DISCONNECT, politely; its failure changes nothing.
    let _ = s.write_all(&[0xe0, 0]);
    if code == 0 {
        Ok(format!("{}:{} accepted the login", m.host, m.port))
    } else {
        Err(format!("{}:{} {}", m.host, m.port, connack_words(code)))
    }
}

/// A tiny broker for the tests: answers each CONNECT with the given
/// return code and records what it was sent (the raw CONNECT bytes).
#[doc(hidden)]
pub mod fake_broker {
    use std::io::Read as _;
    use std::io::Write as _;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Starts it; returns the port and the CONNECT packets it got.
    #[must_use]
    pub fn start(code: u8) -> (u16, Arc<Mutex<Vec<Vec<u8>>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("bind: {e}"));
        let port = l.local_addr().map_or(0, |a| a.port());
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = Arc::clone(&got);
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { return };
                let mut buf = [0_u8; 512];
                let n = c.read(&mut buf).unwrap_or(0);
                g.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(buf.get(..n).unwrap_or(&[]).to_vec());
                let _ = c.write_all(&[0x20, 2, 0, code]);
                let _ = c.read(&mut buf);
            }
        });
        (port, got)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn cfg() -> Mqtt {
        Mqtt {
            enabled: true,
            host: "127.0.0.1".into(),
            ..Mqtt::default()
        }
    }

    /// The state message has every key Home Assistant's templates name,
    /// values rounded, `null` for a missing reading.
    #[test]
    fn state_message() {
        let mut s = Snapshot::example();
        s.sensors[1].celsius = None;
        let v: Value = serde_json::from_str(&state(&s)).unwrap();
        for k in [
            "s1",
            "s10",
            "pump_percent",
            "requested_percent",
            "pump_on",
            "delta_t",
            "heat_w",
            "store_kwh",
            "heat_kwh",
            "pump_hours",
            "pump_starts",
            "pump_kwh",
            "alarm",
            "alarms",
            "store_max",
            "inhibit",
            "intervention",
            "interventions",
            "latched",
            "manual",
            "mode",
            "time",
        ] {
            assert!(v.get(k).is_some(), "{k} missing");
        }
        assert!(v["s2"].is_null());
        assert!(v["s1"].is_f64() || v["s1"].is_i64());
        assert_eq!(v["pump_on"], json!(s.pump.percent > 0));
        let mut off = Snapshot::example();
        off.pump.percent = 0;
        off.pump.heat_w = None;
        let v: Value = serde_json::from_str(&state(&off)).unwrap();
        assert_eq!(v["heat_w"], json!(0.0), "0 W while the pump is off");

        // The store-maximum notice is no alarm, but has its own value.
        let mut full = Snapshot::example();
        full.alarms = vec![STORE_MAX_NOTICE.into()];
        full.control.store_max_reached = true;
        let v: Value = serde_json::from_str(&state(&full)).unwrap();
        assert_eq!(v["alarm"], json!(false));
        assert_eq!(v["alarms"], json!(""));
        assert_eq!(v["store_max"], json!(true));
        full.alarms.push("no circulation".into());
        let v: Value = serde_json::from_str(&state(&full)).unwrap();
        assert_eq!(v["alarm"], json!(true));
        assert_eq!(v["alarms"], json!("no circulation"));
    }

    /// Discovery: one entity per value with a unique id, the state and
    /// availability topics, the device; an empty config for a sensor that
    /// isn't configured; nothing with discovery off; every value template
    /// names a key of the state message.
    #[test]
    fn discovery_messages() {
        let mut s = Snapshot::example();
        s.extra[4].configured = false;
        let m = cfg();
        let d = discovery(&m, &s, "0.1.0");
        let state_keys: Value = serde_json::from_str(&state(&s)).unwrap();
        let mut ids = std::collections::HashSet::new();
        for (topic, payload) in &d {
            assert!(
                topic.starts_with("homeassistant/") && topic.ends_with("/config"),
                "{topic}"
            );
            if topic.contains("/s10/") {
                assert!(payload.is_empty(), "S10 isn't configured: removed");
                continue;
            }
            let c: Value = serde_json::from_str(payload).unwrap();
            assert!(
                ids.insert(c["unique_id"].as_str().unwrap().to_owned()),
                "unique ids"
            );
            assert_eq!(c["state_topic"], "costos/state");
            assert_eq!(c["availability_topic"], "costos/status");
            assert_eq!(c["device"]["identifiers"][0], "costos_costos");
            let tpl = c["value_template"].as_str().unwrap();
            let key = tpl
                .split("value_json.")
                .nth(1)
                .unwrap()
                .split([' ', '}'])
                .next()
                .unwrap();
            assert!(state_keys.get(key).is_some(), "{key} not in the state");
            assert!(
                c["default_entity_id"]
                    .as_str()
                    .unwrap()
                    .ends_with(&format!(".costos_{key}"))
            );
            if topic.contains("/binary_sensor/") {
                assert!(
                    tpl.contains("'ON' if") && tpl.contains("else 'OFF'"),
                    "{tpl}"
                );
            }
        }
        assert!(
            d.iter()
                .any(|(t, _)| t == "homeassistant/sensor/costos/s1/config")
        );
        assert!(
            d.iter()
                .any(|(t, _)| t == "homeassistant/binary_sensor/costos/pump_on/config")
        );
        let energy: Value =
            serde_json::from_str(&d.iter().find(|(t, _)| t.contains("/heat_kwh/")).unwrap().1)
                .unwrap();
        assert_eq!(energy["state_class"], "total_increasing");
        assert!(
            discovery(
                &Mqtt {
                    discovery: false,
                    ..cfg()
                },
                &s,
                "x"
            )
            .is_empty()
        );
    }

    /// The form round trip and its number checks.
    #[test]
    fn form() {
        let m = Mqtt {
            user: "costos".into(),
            topic: "home/costos".into(),
            ..cfg()
        };
        assert_eq!(mqtt_from(&form_of(&m)).unwrap(), m);
        let mut f = form_of(&m);
        f.port = "x".into();
        assert!(mqtt_from(&f).unwrap_err().contains("Port"));
        f = form_of(&m);
        f.topic = "/home/costos/".into();
        assert_eq!(
            mqtt_from(&f).unwrap().topic,
            "home/costos",
            "slashes trimmed"
        );
    }

    /// The connection test against a broker that accepts, one that
    /// refuses the password, and nothing: the words say which. The
    /// CONNECT carries the user and password, and a client id of its own.
    #[test]
    fn connection_test() {
        let (port, got) = fake_broker::start(0);
        let m = Mqtt {
            port,
            user: "ha".into(),
            ..cfg()
        };
        let ok = test_connection(&m, Some("pw"), Duration::from_secs(2)).unwrap();
        assert!(ok.contains("accepted"), "{ok}");
        let packet = got.lock().unwrap()[0].clone();
        assert_eq!(packet[0], 0x10);
        let text = String::from_utf8_lossy(&packet);
        assert!(
            text.contains("costos-test") && text.contains("ha") && text.contains("pw"),
            "{text}"
        );
        let (port, _) = fake_broker::start(4);
        let e = test_connection(
            &Mqtt { port, ..m.clone() },
            Some("bad"),
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(e.contains("wrong user name or password"), "{e}");
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let e =
            test_connection(&Mqtt { port: free, ..m }, None, Duration::from_secs(2)).unwrap_err();
        assert!(e.contains("127.0.0.1"), "{e}");
    }

    /// The CONNECT packet's length encoding for a long password (over
    /// 127 bytes needs two length bytes).
    #[test]
    fn long_connect() {
        let p = connect_packet("costos", "u", Some(&"x".repeat(200)));
        assert_eq!(p[0], 0x10);
        assert!(p[1] & 0x80 != 0, "two length bytes");
        let len = usize::from(p[1] & 0x7f) + 128 * usize::from(p[2]);
        assert_eq!(len, p.len() - 3);
    }
}
