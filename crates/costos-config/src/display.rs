//! The display section of the settings document (ARCHITECTURE 6.3,
//! "Time"): how times are *shown*. CoSTOS itself works in UTC throughout:
//! the control's time of day, the day boundaries of "today", the anti-seize
//! start and the night window, the events, the history, the revisions. Only
//! what people read is converted:
//!
//! | Where | Shown in |
//! |---|---|
//! | Web interface | the **browser's** time zone when [`Display::browser`] is on (the default), else [`Display::zone`]; converted in the browser (`<time>` elements, `time.js`) |
//! | Mails, Settings → Diagnostics as text, the daemon's log | [`Display::zone`] (a mail has no browser) |
//! | MQTT, the JSON API, VictoriaMetrics, files | UTC, always (machines convert themselves) |
//!
//! Changing it never changes what CoSTOS does, only what people see; it
//! applies at once, like every revision.

use serde::{Deserialize, Serialize};

use crate::ConfigError;

/// The display section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Display {
    /// The web interface shows times in the browser's own time zone.
    /// Off: in [`Display::zone`] for everyone.
    pub browser: bool,
    /// A time zone by its IANA name (`Europe/Berlin`, `UTC`): for mails and
    /// texts without a browser, and for the web interface when `browser` is
    /// off. The zone data is built into CoSTOS (no zoneinfo files needed).
    pub zone: String,
}

impl Default for Display {
    /// A new installation: the browser's zone on the web, UTC elsewhere.
    fn default() -> Self {
        Self {
            browser: true,
            zone: "UTC".into(),
        }
    }
}

impl Display {
    /// The reference installation (Munich): the browser's zone on the web,
    /// German time in mails.
    #[must_use]
    pub fn reference() -> Self {
        Self {
            browser: true,
            zone: "Europe/Berlin".into(),
        }
    }

    /// The zone as jiff knows it.
    ///
    /// # Errors
    /// An unknown name.
    pub fn time_zone(&self) -> Result<jiff::tz::TimeZone, ConfigError> {
        jiff::tz::TimeZone::get(&self.zone).map_err(|_| {
            ConfigError::Display(format!(
                "unknown time zone {:?} (an IANA name such as Europe/Berlin, or UTC)",
                self.zone
            ))
        })
    }

    /// Checks the section.
    ///
    /// # Errors
    /// An unknown time zone.
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.time_zone().map(|_| ())
    }
}

/// `t_ms` (Unix milliseconds) as `YYYY-MM-DD HH:MM` in `zone`, with the
/// zone's abbreviation (`CET`, `CEST`, `UTC`): mails and texts.
#[must_use]
pub fn format_ms(t_ms: i64, zone: &jiff::tz::TimeZone) -> String {
    jiff::Timestamp::from_millisecond(t_ms).map_or_else(
        |_| "?".into(),
        |ts| {
            ts.to_zoned_datetime(zone.clone())
                .strftime("%Y-%m-%d %H:%M %Z")
                .to_string()
        },
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn zones_known_and_unknown() {
        assert!(Display::default().validate().is_ok());
        assert!(Display::reference().validate().is_ok());
        let bad = Display {
            zone: "Mars/Olympus".into(),
            ..Display::default()
        };
        assert!(matches!(bad.validate(), Err(ConfigError::Display(_))));
    }

    /// Winter and summer time in Munich, from the same UTC instants'
    /// pattern; UTC itself never jumps.
    #[test]
    fn format_in_zones() {
        let berlin = Display::reference().time_zone().unwrap();
        let utc = Display::default().time_zone().unwrap();
        // 2026-12-22 00:14 UTC.
        let winter = 1_797_898_440_000;
        assert_eq!(format_ms(winter, &utc), "2026-12-22 00:14 UTC");
        assert_eq!(format_ms(winter, &berlin), "2026-12-22 01:14 CET");
        // 2027-03-28 00:59 and 01:00 UTC: Germany jumps from 01:59 CET to
        // 03:00 CEST in between.
        let before = 1_806_195_540_000;
        assert_eq!(format_ms(before, &berlin), "2027-03-28 01:59 CET");
        assert_eq!(format_ms(before + 60_000, &berlin), "2027-03-28 03:00 CEST");
        assert_eq!(format_ms(before + 60_000, &utc), "2027-03-28 01:00 UTC");
    }
}
