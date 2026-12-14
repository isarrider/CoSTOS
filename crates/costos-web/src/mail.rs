//! Alarm mails, the sending side (ARCHITECTURE 6.7), and the form of
//! Settings → Integrations.
//!
//! [`send`] delivers one plain-text mail over SMTP with the settings'
//! [`Mail`] section and the password from its own file. It is used by the
//! "send test mail" button here and by `costosd`'s mail thread, which
//! decides *what* to send (`costosd` `mailer.rs`); both run it outside
//! anything time-critical (a blocking task here, a thread of its own
//! there), because a server can take seconds to answer or not answer at
//! all ([`TIMEOUT`]).
//!
//! **TLS** with rustls and the Mozilla root certificates compiled into the
//! binary: the Docker image is built `FROM scratch` and has no CA store,
//! and nothing depends on OpenSSL.

use std::time::Duration;

use costos_config::mail::{Mail, Security};
use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};

/// How long the server gets to answer, per step.
pub const TIMEOUT: Duration = Duration::from_secs(20);

/// Sends one plain-text mail to every recipient of `cfg`. `password`: the
/// content of `mail-password`, used when `cfg.user` is set.
///
/// # Errors
///
/// An address that can't be used, the server unreachable or refusing
/// (login, sender, recipient): the server's own words where it gave some,
/// so the settings page can show what to fix.
pub fn send(cfg: &Mail, password: Option<&str>, subject: &str, body: &str) -> Result<(), String> {
    let from = cfg
        .from
        .parse()
        .map_err(|e| format!("sender {}: {e}", cfg.from))?;
    let mut b = Message::builder()
        .from(from)
        .subject(subject)
        .header(ContentType::TEXT_PLAIN);
    for t in &cfg.to {
        b = b.to(t.parse().map_err(|e| format!("recipient {t}: {e}"))?);
    }
    let message = b.body(body.to_owned()).map_err(|e| e.to_string())?;
    let server = cfg.server.trim();
    let builder = match cfg.security {
        Security::Starttls => SmtpTransport::starttls_relay(server),
        Security::Tls => SmtpTransport::relay(server),
        Security::None => Ok(SmtpTransport::builder_dangerous(server)),
    }
    .map_err(|e| format!("{server}: {e}"))?;
    let mut builder = builder.port(cfg.port).timeout(Some(TIMEOUT));
    if !cfg.user.is_empty() {
        let Some(pw) = password else {
            return Err("a user name is set but no password (set it below)".into());
        };
        builder = builder.credentials(Credentials::new(cfg.user.clone(), pw.to_owned()));
    }
    builder
        .build()
        .send(&message)
        .map(|_| ())
        .map_err(|e| format!("{server}:{}: {e}", cfg.port))
}

/// The test mail of the settings page.
#[must_use]
pub fn test_message(user: &str) -> (String, String) {
    (
        "CoSTOS: test mail".to_owned(),
        format!(
            "This is a test mail from CoSTOS, sent by {user} from Settings -> Integrations.\n\n\
             If it arrived, alarm mails will arrive the same way: one mail per change, at most \
             one every few minutes (the gap set there), and what happened in between collected \
             into the next one.\n"
        ),
    )
}

/// The mail section as the form shows and returns it: every field as
/// text, the switches as checkboxes (present when ticked).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct MailForm {
    /// The session's form token.
    #[serde(default)]
    pub csrf: String,
    /// Checkbox.
    #[serde(default)]
    pub enabled: Option<String>,
    /// Host name.
    #[serde(default)]
    pub server: String,
    /// Port.
    #[serde(default)]
    pub port: String,
    /// `starttls`, `tls` or `none`.
    #[serde(default)]
    pub security: String,
    /// Login.
    #[serde(default)]
    pub user: String,
    /// Sender.
    #[serde(default)]
    pub from: String,
    /// Recipients, separated by commas, spaces or lines.
    #[serde(default)]
    pub to: String,
    /// Link to the web interface.
    #[serde(default)]
    pub link: String,
    /// Minutes between mails.
    #[serde(default)]
    pub gap_min: String,
    /// Checkbox.
    #[serde(default)]
    pub alarms: Option<String>,
    /// Checkbox.
    #[serde(default)]
    pub safety: Option<String>,
    /// Checkbox.
    #[serde(default)]
    pub system: Option<String>,
    /// Checkbox.
    #[serde(default)]
    pub cleared: Option<String>,
}

/// A checkbox's value for a switch.
fn ticked(on: bool) -> Option<String> {
    on.then(|| "on".to_owned())
}

/// The form for `m`.
#[must_use]
pub fn form_of(m: &Mail) -> MailForm {
    MailForm {
        csrf: String::new(),
        enabled: ticked(m.enabled),
        server: m.server.clone(),
        port: m.port.to_string(),
        security: match m.security {
            Security::Starttls => "starttls",
            Security::Tls => "tls",
            Security::None => "none",
        }
        .to_owned(),
        user: m.user.clone(),
        from: m.from.clone(),
        to: m.to.join(", "),
        link: m.link.clone(),
        gap_min: m.gap_min.to_string(),
        alarms: ticked(m.alarms),
        safety: ticked(m.safety),
        system: ticked(m.system),
        cleared: ticked(m.cleared),
    }
}

/// The posted form as a mail section; the numbers checked here, the rest
/// by `Mail::validate` when the draft is saved.
///
/// # Errors
///
/// A number that isn't one, an unknown security choice.
pub fn mail_from(f: &MailForm) -> Result<Mail, String> {
    let port = f
        .port
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("Port: \"{}\" is not 1-65535", f.port.trim()))?;
    let gap_min = f
        .gap_min
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("Gap: \"{}\" is not a number of minutes", f.gap_min.trim()))?;
    let security = match f.security.as_str() {
        "starttls" => Security::Starttls,
        "tls" => Security::Tls,
        "none" => Security::None,
        other => return Err(format!("Connection: unknown choice \"{other}\"")),
    };
    Ok(Mail {
        enabled: f.enabled.is_some(),
        server: f.server.trim().to_owned(),
        port,
        security,
        user: f.user.trim().to_owned(),
        from: f.from.trim().to_owned(),
        to: f
            .to
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .filter(|a| !a.is_empty())
            .map(str::to_owned)
            .collect(),
        link: f.link.trim().to_owned(),
        gap_min,
        alarms: f.alarms.is_some(),
        safety: f.safety.is_some(),
        system: f.system.is_some(),
        cleared: f.cleared.is_some(),
    })
}

/// A tiny SMTP server for the tests (here and in `costosd`): accepts one
/// connection, answers every command with success and returns what was
/// sent between `DATA` and the final dot.
#[doc(hidden)]
pub mod fake_smtp {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// Starts the server on a free port; the receiver gets each mail's
    /// envelope (`MAIL FROM`, `RCPT TO` lines) and text.
    #[must_use]
    pub fn start() -> (u16, mpsc::Receiver<(Vec<String>, String)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("bind: {e}"));
        let port = l.local_addr().map_or(0, |a| a.port());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(mut c) = conn else { return };
                let Ok(read) = c.try_clone() else { return };
                let mut r = BufReader::new(read);
                let _ = c.write_all(b"220 fake ESMTP\r\n");
                let (mut env, mut data, mut in_data) = (Vec::new(), String::new(), false);
                let mut line = String::new();
                while r.read_line(&mut line).unwrap_or(0) > 0 {
                    if in_data {
                        if line == ".\r\n" {
                            in_data = false;
                            let _ = c.write_all(b"250 queued\r\n");
                            let _ = tx.send((std::mem::take(&mut env), std::mem::take(&mut data)));
                        } else {
                            data.push_str(&line);
                        }
                    } else {
                        let cmd = line.trim_end().to_owned();
                        let up = cmd.to_ascii_uppercase();
                        let reply: &[u8] = if up.starts_with("EHLO") {
                            b"250-fake\r\n250 OK\r\n"
                        } else if up.starts_with("DATA") {
                            in_data = true;
                            b"354 go on\r\n"
                        } else if up.starts_with("QUIT") {
                            let _ = c.write_all(b"221 bye\r\n");
                            break;
                        } else {
                            if up.starts_with("MAIL") || up.starts_with("RCPT") {
                                env.push(cmd);
                            }
                            b"250 OK\r\n"
                        };
                        let _ = c.write_all(reply);
                    }
                    line.clear();
                }
            }
        });
        (port, rx)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn local(port: u16) -> Mail {
        Mail {
            enabled: true,
            server: "127.0.0.1".into(),
            port,
            security: Security::None,
            from: "costos@example.com".into(),
            to: vec!["alex@example.com".into(), "sam@example.com".into()],
            ..Mail::default()
        }
    }

    /// A mail reaches a server: both recipients, the subject, the text.
    #[test]
    fn sends_to_a_server() {
        let (port, rx) = fake_smtp::start();
        send(
            &local(port),
            None,
            "CoSTOS: Alarm",
            "the pump is inhibited\n",
        )
        .unwrap();
        let (env, data) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(env[0].contains("costos@example.com"));
        assert_eq!(env.len(), 3, "{env:?}");
        assert!(data.contains("Subject: CoSTOS: Alarm"));
        assert!(data.contains("the pump is inhibited"));
    }

    /// Nothing listening: an error naming the server, not a hang.
    #[test]
    fn unreachable_server_is_an_error() {
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let e = send(&local(free), None, "x", "y").unwrap_err();
        assert!(e.contains("127.0.0.1"), "{e}");
        let mut m = local(free);
        m.user = "costos".into();
        assert!(send(&m, None, "x", "y").unwrap_err().contains("password"));
    }

    /// STARTTLS refused by a server that doesn't offer it: an error (the
    /// TLS set-up itself works, rustls with ring and the compiled-in
    /// roots), never a fall back to plain text.
    #[test]
    fn starttls_is_required() {
        let (port, rx) = fake_smtp::start();
        let mut m = local(port);
        m.security = Security::Starttls;
        assert!(send(&m, None, "x", "y").is_err());
        assert!(rx.try_recv().is_err(), "nothing was sent in clear");
    }

    /// The form round trip, recipients split on commas, spaces and lines.
    #[test]
    fn form_round_trip() {
        let m = local(587);
        assert_eq!(mail_from(&form_of(&m)).unwrap(), m);
        let mut f = form_of(&m);
        f.to = "a@b.de,\n c@d.de; e@f.de".into();
        assert_eq!(mail_from(&f).unwrap().to.len(), 3);
        f.port = "x".into();
        assert!(mail_from(&f).unwrap_err().starts_with("Port"));
    }
}
