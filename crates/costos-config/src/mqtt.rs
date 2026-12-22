//! The MQTT section of the settings document (ARCHITECTURE 6.8): CoSTOS's
//! values on an MQTT broker, with Home Assistant discovery.
//!
//! **Off by default, and only when switched on.** A new installation
//! connects to nothing: MQTT starts only after someone enters a broker on
//! Settings → Integrations and ticks `enabled`, through the usual draft,
//! review and apply. The reference installation doesn't use it.
//!
//! **Read only.** CoSTOS publishes; it subscribes to nothing and takes no
//! commands over MQTT. Manual mode, when it comes, stays on the web page
//! with its login (ARCHITECTURE 7.5); a write path over MQTT would be a
//! separate option, also off by default.
//!
//! **The password is not here.** Like the mail password it lives in its
//! own file, [`PASSWORD_FILE`] in the state directory, readable by its
//! owner only, never in a revision.
//!
//! **Applies live.** The daemon's MQTT thread takes a new revision's
//! section from the next second on: it disconnects, and connects again
//! with the new values if still enabled.

use serde::{Deserialize, Serialize};

use crate::ConfigError;

/// The file in the state directory that holds the broker password.
pub const PASSWORD_FILE: &str = "mqtt-password";

/// The most a pasted CA may hold, bytes (a certificate is 1–2 kB).
const MAX_CA: usize = 32 * 1024;

/// The MQTT section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mqtt {
    /// Publish at all.
    pub enabled: bool,
    /// The broker, a host name or address (`homeassistant.local`,
    /// `192.168.1.10`).
    pub host: String,
    /// Its port (usually 1883 without TLS, 8883 with it).
    pub port: u16,
    /// Encrypt the connection and check the broker's certificate. There is
    /// deliberately no "accept any certificate": it would hand the
    /// password to whoever answers.
    pub tls: bool,
    /// The CA certificate(s) the broker's certificate must be signed by,
    /// PEM; empty: the public CAs. Not a secret, so it is in the document
    /// (revisions, backup), unlike the password.
    pub ca: String,
    /// User name for the broker; empty = no login.
    pub user: String,
    /// The client id CoSTOS connects with (letters, digits, `-`, `_`, at
    /// most 23 characters: the limit every MQTT 3.1.1 broker accepts).
    pub client_id: String,
    /// The base topic: values go to `<topic>/state`, the availability to
    /// `<topic>/status` (`online` / `offline`).
    pub topic: String,
    /// Publish Home Assistant discovery messages, so every value shows up
    /// there as an entity of one "CoSTOS" device without any YAML.
    pub discovery: bool,
    /// Home Assistant's discovery prefix (its default: `homeassistant`).
    pub discovery_prefix: String,
    /// Seconds between two state messages (1-3600). A change of the pump
    /// or an alarm is published at once regardless.
    pub every_s: u32,
}

impl Default for Mqtt {
    /// Off, with the usual port and Home Assistant's defaults, so
    /// switching it on only needs the broker's address.
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: 1883,
            tls: false,
            ca: String::new(),
            user: String::new(),
            client_id: "costos".into(),
            topic: "costos".into(),
            discovery: true,
            discovery_prefix: "homeassistant".into(),
            every_s: 10,
        }
    }
}

/// A topic CoSTOS may publish under: not empty, no wildcards (`+`, `#`),
/// no leading or trailing `/`, no empty level, no `$` start (reserved for
/// the broker), at most 200 bytes, no control characters.
#[must_use]
pub fn is_topic(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 200
        && !t.starts_with('$')
        && !t.contains(['+', '#'])
        && !t.chars().any(char::is_control)
        && t.split('/').all(|level| !level.is_empty())
}

impl Mqtt {
    /// Checks the section. Off, only the numbers and the names' form must
    /// be sane (so a half-filled form can be saved); on, the broker is
    /// needed too. The message names the field.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let bad = |m: &str| Err(ConfigError::Mqtt(m.to_owned()));
        if self.port == 0 {
            return bad("mqtt.port: 1-65535");
        }
        if !(1..=3600).contains(&self.every_s) {
            return bad("mqtt.every_s: 1-3600 seconds");
        }
        if self.client_id.is_empty()
            || self.client_id.len() > 23
            || !self
                .client_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return bad("mqtt.client_id: 1-23 letters, digits, - or _");
        }
        if !is_topic(&self.topic) {
            return bad(
                "mqtt.topic: a topic like costos or home/costos, without + # or a leading /",
            );
        }
        if !is_topic(&self.discovery_prefix) {
            return bad(
                "mqtt.discovery_prefix: a topic like homeassistant, without + # or a leading /",
            );
        }
        if self.user.chars().any(char::is_control) || self.user.len() > 200 {
            return bad("mqtt.user: a user name without control characters");
        }
        // Someone pastes the wrong file: a key must never get into a
        // revision, a backup or a page.
        if self.ca.contains("PRIVATE KEY") {
            return bad("mqtt.ca: this contains a private key; paste only the CA's certificate");
        }
        if self.ca.len() > MAX_CA {
            return bad("mqtt.ca: at most 32 kB of certificates");
        }
        if !self.ca.is_empty() && !self.ca.contains("-----BEGIN CERTIFICATE-----") {
            return bad(
                "mqtt.ca: a certificate in PEM form, starting with -----BEGIN CERTIFICATE-----",
            );
        }
        if !self.enabled {
            return Ok(());
        }
        if self.host.trim().is_empty()
            || self.host.contains(char::is_whitespace)
            || self.host.len() > 253
        {
            return bad("mqtt.host: the broker's name or address, e.g. homeassistant.local");
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The CA field: a certificate or nothing; never a key, whatever else
    /// is in it.
    #[test]
    fn the_ca_is_a_certificate_and_never_a_key() {
        let with = |ca: &str| Mqtt {
            ca: ca.into(),
            ..Mqtt::default()
        };
        let cert = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";
        assert!(with("").validate().is_ok() && with(cert).validate().is_ok());
        let key = format!("{cert}-----BEGIN EC PRIVATE KEY-----\nMHc\n");
        let e = with(&key).validate().unwrap_err().to_string();
        assert!(e.contains("private key") && !e.contains("MHc"), "{e}");
        assert!(with("MIIB").validate().is_err());
        assert!(with(&cert.repeat(700)).validate().is_err(), "too long");
    }

    /// The default is off and valid, so it never stops a document from
    /// saving; switched on it needs the broker.
    #[test]
    fn off_by_default_needs_a_broker_when_on() {
        let m = Mqtt::default();
        assert!(!m.enabled);
        m.validate().unwrap();
        let on = Mqtt {
            enabled: true,
            ..Mqtt::default()
        };
        assert!(on.validate().unwrap_err().to_string().contains("mqtt.host"));
        let ok = Mqtt {
            enabled: true,
            host: "homeassistant.local".into(),
            ..Mqtt::default()
        };
        ok.validate().unwrap();
    }

    /// Topics: the forms a broker or Home Assistant would refuse or
    /// misread are refused here, with the field's name.
    #[test]
    fn topics_and_names() {
        for t in ["costos", "home/solar/costos", "a_b-c"] {
            assert!(is_topic(t), "{t}");
        }
        for t in [
            "", "/costos", "costos/", "a//b", "costos/#", "a/+/b", "$SYS", "a\nb",
        ] {
            assert!(!is_topic(t), "{t:?}");
        }
        let m = |f: fn(&mut Mqtt)| {
            let mut m = Mqtt::default();
            f(&mut m);
            m.validate().err().map(|e| e.to_string())
        };
        assert!(m(|m| m.every_s = 0).unwrap().contains("every_s"));
        assert!(
            m(|m| m.client_id = "x".repeat(24))
                .unwrap()
                .contains("client_id")
        );
        assert!(
            m(|m| m.client_id = "co stos".into())
                .unwrap()
                .contains("client_id")
        );
        assert!(
            m(|m| m.topic = "costos/#".into())
                .unwrap()
                .contains("mqtt.topic")
        );
        assert!(
            m(|m| m.discovery_prefix = String::new())
                .unwrap()
                .contains("discovery_prefix")
        );
        assert!(m(|m| m.port = 0).unwrap().contains("port"));
    }
}
