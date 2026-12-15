//! The mail section of the settings document (ARCHITECTURE 6.7): where
//! alarm mails go and which ones are sent.
//!
//! **Off by default.** A new installation sends nothing until a server
//! and at least one recipient are set and `enabled` is ticked (Settings →
//! Integrations, which also has a "send test mail" button).
//!
//! **The password is not here.** Like the metrics token it lives in its
//! own file, [`PASSWORD_FILE`] in the state directory, readable by its
//! owner only, and never in a revision (revisions are kept, exported and
//! shown as diffs). See [`crate::installation::read_secret`].
//!
//! **Applies live.** Unlike the installation section, nothing here opens a
//! socket at the start: the daemon's mail thread takes a new revision's
//! mail section from the next second on, without a restart.

use serde::{Deserialize, Serialize};

use crate::ConfigError;

/// The file in the state directory that holds the SMTP password.
pub const PASSWORD_FILE: &str = "mail-password";

/// How the connection to the server is protected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    /// Plain connection, upgraded with STARTTLS (port 587, the usual one
    /// for a provider's submission port). Refuses a server without it.
    Starttls,
    /// TLS from the first byte (port 465).
    Tls,
    /// No encryption: only for a relay on the same machine or LAN (port
    /// 25); a password is never sent this way.
    None,
}

/// The mail section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mail {
    /// Mails are sent at all.
    pub enabled: bool,
    /// SMTP server, a host name or address (`smtp.example.com`).
    pub server: String,
    /// Its port (587 STARTTLS, 465 TLS, 25 none).
    pub port: u16,
    /// How the connection is protected.
    pub security: Security,
    /// User name for the login; empty = no login.
    pub user: String,
    /// Sender address (`costos@example.com`); many providers want the
    /// account's own address here.
    pub from: String,
    /// Recipients.
    pub to: Vec<String>,
    /// The web interface's address for the link in each mail
    /// (`http://costos.local:8080/`); empty = no link.
    pub link: String,
    /// At least this many minutes between two mails; what happens in
    /// between is collected into the next one (1-1440).
    pub gap_min: u32,
    /// Mail about alarms (sensor faults, no circulation, ΔT too high,
    /// night circulation, swapped sensors, the inhibit).
    pub alarms: bool,
    /// Mail about safety interventions (emergency stops).
    pub safety: bool,
    /// Mail about the daemon itself (an unclean stop, the watchdog, the
    /// clock, VictoriaMetrics unreachable for an hour, the metrics buffer
    /// filling up or dropping samples: `costosd` `metricswatch.rs`).
    pub system: bool,
    /// A second mail when what was reported is gone again.
    pub cleared: bool,
}

impl Default for Mail {
    /// Off, with the usual submission port and every kind of mail ticked,
    /// so switching it on only needs the server and the addresses.
    fn default() -> Self {
        Self {
            enabled: false,
            server: String::new(),
            port: 587,
            security: Security::Starttls,
            user: String::new(),
            from: String::new(),
            to: Vec::new(),
            link: String::new(),
            gap_min: 15,
            alarms: true,
            safety: true,
            system: true,
            cleared: true,
        }
    }
}

/// `name@domain`: one `@`, something on both sides, no spaces or angle
/// brackets. Not a full RFC 5322 check; the server has the last word, and
/// the test mail shows it.
#[must_use]
pub fn is_address(a: &str) -> bool {
    let mut parts = a.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !a
            .chars()
            .any(|c| c.is_whitespace() || c == '<' || c == '>' || c == ',')
}

impl Mail {
    /// Checks the section. Off, only the numbers must be sane (so a
    /// half-filled form can be saved); on, the server and the addresses
    /// are needed too. The message names the field.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let bad = |m: &str| Err(ConfigError::Mail(m.to_owned()));
        if self.port == 0 {
            return bad("mail.port: 1-65535");
        }
        if !(1..=1440).contains(&self.gap_min) {
            return bad("mail.gap_min: 1-1440 minutes");
        }
        if !self.link.is_empty()
            && !(self.link.starts_with("http://") || self.link.starts_with("https://"))
        {
            return bad("mail.link: an address starting with http:// or https://, or empty");
        }
        if !self.enabled {
            return Ok(());
        }
        if self.server.trim().is_empty() || self.server.contains(char::is_whitespace) {
            return bad("mail.server: the SMTP server's name, e.g. smtp.example.com");
        }
        if !is_address(&self.from) {
            return bad("mail.from: a sender address like costos@example.com");
        }
        if self.to.is_empty() {
            return bad("mail.to: at least one recipient");
        }
        if let Some(a) = self.to.iter().find(|a| !is_address(a)) {
            return Err(ConfigError::Mail(format!(
                "mail.to: \"{a}\" is not an address like name@example.com"
            )));
        }
        if self.security == Security::None && !self.user.is_empty() {
            return bad(
                "mail.user: a login over an unencrypted connection would send the password in clear; use STARTTLS or TLS",
            );
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn on() -> Mail {
        Mail {
            enabled: true,
            server: "smtp.example.com".into(),
            from: "costos@example.com".into(),
            to: vec!["alex@example.com".into()],
            user: "costos@example.com".into(),
            ..Mail::default()
        }
    }

    #[test]
    fn off_by_default_and_valid() {
        let m = Mail::default();
        assert!(!m.enabled);
        m.validate().unwrap();
        on().validate().unwrap();
    }

    /// Each mistake is named by its field.
    #[test]
    fn named_mistakes() {
        let named = |f: &dyn Fn(&mut Mail), field: &str| {
            let mut m = on();
            f(&mut m);
            let e = m.validate().unwrap_err().to_string();
            assert!(e.starts_with(field), "{field}: {e}");
        };
        named(&|m| m.server.clear(), "mail.server");
        named(&|m| m.from = "costos".into(), "mail.from");
        named(&|m| m.to.clear(), "mail.to");
        named(&|m| m.to.push("a b@example.com".into()), "mail.to");
        named(&|m| m.port = 0, "mail.port");
        named(&|m| m.gap_min = 0, "mail.gap_min");
        named(&|m| m.link = "costos.local".into(), "mail.link");
        named(&|m| m.security = Security::None, "mail.user");
        // Off, a half-filled form is fine.
        let mut half = on();
        half.enabled = false;
        half.to.clear();
        half.validate().unwrap();
    }

    #[test]
    fn addresses() {
        for ok in ["a@b.de", "first.last+tag@mail.example.com"] {
            assert!(is_address(ok), "{ok}");
        }
        for bad in [
            "",
            "a",
            "a@b",
            "@b.de",
            "a@@b.de",
            "a@b.de,c@d.de",
            "<a@b.de>",
            "a@.de",
        ] {
            assert!(!is_address(bad), "{bad}");
        }
    }
}
