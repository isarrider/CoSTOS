//! Settings backup and restore (Settings → Backup): one JSON file to keep
//! on another machine, for when the Docker volume is lost (a dead SD
//! card). Moving a working installation is easier by copying the volume,
//! which holds everything (bring-up.md); this file holds what can't be
//! made again.
//!
//! **What a backup holds**
//!
//! | Part | From | Restored how |
//! |---|---|---|
//! | `settings` | the revision in use (with its number) | into the **draft**, with the note "restore from the backup of …": reviewed and applied like any change, so nothing applies behind anyone's back |
//! | `users` | `users.json` (names and Argon2id hashes, never passwords) | replaces the users at once; everyone logs in again with the old passwords |
//! | `tokens` | `tokens.json` (names and SHA-256 hashes) | replaces the API tokens; the integrations keep working |
//! | `secrets` | the metrics token, the mail and the MQTT password, **only when asked for** at download | written back to their files |
//! | `counters` | `counters.json` and `counters-shadow.json` (heat, pump hours, starts) | handed to `costosd` as a request file ([`COUNTERS_REQUEST`]), which takes it at its next second: the running totals can't be overwritten behind its back, it saves them itself |
//!
//! Not in it: the revision history (only the settings in use), the
//! per-second history, the event log, the latched alarms, the metric
//! backlog. They belong to the device, not to the installation.
//!
//! **Secrets in clear.** The two secrets are usable as they are, so they
//! are only included when the box at download is ticked, and the page
//! says to keep such a file like a password. Users and tokens are hashes:
//! a backup without secrets gives nobody access, but treat it as private
//! anyway (the hashes can be attacked offline).
//!
//! **No other formats.** A backup's settings must have the settings
//! format of this CoSTOS ([`costos_config::FORMAT`]); there is no
//! conversion until the first release (CONTRIBUTING).

use std::path::Path;

use costos_config::Settings;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `format` of a backup file.
pub const FORMAT: &str = "costos-backup";
/// Its version.
pub const VERSION: u32 = 1;
/// The request file for `costosd` with the counters to restore.
pub const COUNTERS_REQUEST: &str = "restore-counters.json";
/// The counters files (`costosd` `persist.rs`).
pub const COUNTERS: &str = "counters.json";
/// The shadow mode's counters.
pub const COUNTERS_SHADOW: &str = "counters-shadow.json";

/// The secrets (files of their own in the state directory).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Secrets {
    /// The VictoriaMetrics token.
    pub metrics_token: Option<String>,
    /// The SMTP password.
    pub mail_password: Option<String>,
    /// The MQTT broker password.
    #[serde(default)]
    pub mqtt_password: Option<String>,
}

/// The counters, as `costosd` keeps them (raw: this crate doesn't know
/// their fields; `costosd` checks them when it takes the request).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counters {
    /// `counters.json`.
    pub normal: Option<Value>,
    /// `counters-shadow.json`.
    pub shadow: Option<Value>,
}

/// A backup file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    /// [`FORMAT`].
    pub format: String,
    /// [`VERSION`].
    pub version: u32,
    /// When, Unix seconds.
    pub made_at: u64,
    /// By whom.
    pub made_by: String,
    /// The number of the revision in use.
    pub revision: u64,
    /// Its settings.
    pub settings: Settings,
    /// `users.json`, as it is.
    pub users: Option<Value>,
    /// `tokens.json`, as it is.
    pub tokens: Option<Value>,
    /// Only when asked for.
    pub secrets: Option<Secrets>,
    /// The counters.
    pub counters: Counters,
}

/// A JSON file in `dir`, if there is one.
fn read_json(dir: &Path, name: &str) -> Result<Option<Value>, String> {
    match std::fs::read_to_string(dir.join(name)) {
        Ok(t) => serde_json::from_str(&t)
            .map(Some)
            .map_err(|e| format!("{name}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// Makes a backup of the installation in `state_dir`, with the settings
/// in use (`revision`, `settings`).
///
/// # Errors
///
/// A file that can't be read.
pub fn make(
    state_dir: &Path,
    revision: u64,
    settings: Settings,
    secrets: bool,
    by: &str,
    now: u64,
) -> Result<Backup, String> {
    let secret = |name: &str| {
        costos_config::installation::read_secret(state_dir, name)
            .map_err(|e| format!("{name}: {e}"))
    };
    Ok(Backup {
        format: FORMAT.into(),
        version: VERSION,
        made_at: now,
        made_by: by.into(),
        revision,
        settings,
        users: read_json(state_dir, crate::auth::USERS_FILE)?,
        tokens: read_json(state_dir, crate::tokens::FILE)?,
        secrets: if secrets {
            Some(Secrets {
                metrics_token: secret(costos_config::installation::TOKEN_FILE)?,
                mail_password: secret(costos_config::mail::PASSWORD_FILE)?,
                mqtt_password: secret(costos_config::mqtt::PASSWORD_FILE)?,
            })
        } else {
            None
        },
        counters: Counters {
            normal: read_json(state_dir, COUNTERS)?,
            shadow: read_json(state_dir, COUNTERS_SHADOW)?,
        },
    })
}

/// Reads an uploaded backup and checks it: the right format and version,
/// settings this CoSTOS can use.
///
/// # Errors
///
/// Not a backup, another version, settings that don't validate; the
/// message says which.
pub fn parse(bytes: &[u8]) -> Result<Backup, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("not a JSON file: {e}"))?;
    if v.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err("not a CoSTOS backup (Settings -> Backup makes them)".into());
    }
    if v.get("version").and_then(Value::as_u64) != Some(u64::from(VERSION)) {
        return Err(format!(
            "a backup of another version; this CoSTOS reads version {VERSION}"
        ));
    }
    let b: Backup = serde_json::from_value(v).map_err(|e| {
        format!(
            "the backup can't be used by this CoSTOS (settings format {}): {e}",
            costos_config::FORMAT
        )
    })?;
    b.settings
        .to_cycle_config()
        .map_err(|e| format!("the backup's settings: {e}"))?;
    Ok(b)
}

/// What a backup holds, in words for the page.
#[must_use]
pub fn summary(b: &Backup) -> Vec<String> {
    let count = |v: &Option<Value>, key: &str| {
        v.as_ref()
            .and_then(|v| v.get(key))
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    };
    let mut out = vec![format!(
        "made {} by {}, settings revision {}",
        crate::timefmt::text(crate::timefmt::ms(b.made_at), crate::timefmt::Fmt::Dt),
        b.made_by,
        b.revision
    )];
    out.push(format!(
        "{} user(s), {} API token(s)",
        count(&b.users, "users"),
        count(&b.tokens, "tokens")
    ));
    out.push(match &b.secrets {
        Some(s) => format!(
            "secrets: metrics token {}, mail password {}, MQTT password {}",
            if s.metrics_token.is_some() {
                "yes"
            } else {
                "none"
            },
            if s.mail_password.is_some() {
                "yes"
            } else {
                "none"
            },
            if s.mqtt_password.is_some() {
                "yes"
            } else {
                "none"
            }
        ),
        None => "no secrets".into(),
    });
    out.push(format!(
        "counters: {}{}",
        if b.counters.normal.is_some() {
            "yes"
        } else {
            "none"
        },
        if b.counters.shadow.is_some() {
            ", and shadow mode's"
        } else {
            ""
        }
    ));
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Made from a state directory, written as JSON, read back the same;
    /// secrets only when asked for.
    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("costos-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        costos_config::installation::write_token(&dir, Some("tok")).unwrap();
        std::fs::write(dir.join(COUNTERS), r#"{"heat_wh":123}"#).unwrap();
        let b = make(&dir, 7, Settings::reference(), false, "alex", 1_765_699_200).unwrap();
        assert!(b.secrets.is_none(), "no secrets unless asked");
        assert_eq!(b.counters.normal.as_ref().unwrap()["heat_wh"], 123);
        let text = serde_json::to_vec(&b).unwrap();
        assert_eq!(parse(&text).unwrap(), b);
        let with = make(&dir, 7, Settings::reference(), true, "alex", 1).unwrap();
        assert_eq!(with.secrets.unwrap().metrics_token.as_deref(), Some("tok"));
        assert!(summary(&b)[0].contains("revision 7"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_what_it_cant_use() {
        assert!(parse(b"nope").unwrap_err().contains("JSON"));
        assert!(
            parse(br#"{"format":"x"}"#)
                .unwrap_err()
                .contains("not a CoSTOS backup")
        );
        assert!(
            parse(br#"{"format":"costos-backup","version":9}"#)
                .unwrap_err()
                .contains("version")
        );
        // Settings that don't validate.
        let mut b = make(
            &std::env::temp_dir(),
            1,
            Settings::reference(),
            false,
            "a",
            1,
        )
        .unwrap();
        b.settings.delta_t.off_k = 99.0;
        assert!(
            parse(&serde_json::to_vec(&b).unwrap())
                .unwrap_err()
                .contains("settings")
        );
    }
}
