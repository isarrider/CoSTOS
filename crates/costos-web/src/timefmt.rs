//! Times on the web pages (ARCHITECTURE 6.3, "Time").
//!
//! CoSTOS works in UTC; a page shows a time as a `<time>` element whose
//! `datetime` is the UTC instant (`2026-12-22T00:14:05Z`) and whose text
//! is that instant in the configured zone, with the zone's abbreviation
//! (`2026-12-22 01:14 CET`), readable without JavaScript. `assets/time.js`
//! then rewrites the text in the zone the settings ask for: the browser's
//! own (the default) or the configured one (`meta name="costos-tz"`), so
//! every time on every page follows the same rule, live updates included.
//!
//! The settings in use come from the daemon through [`set`] (at the start
//! and with every revision); before that, and in tests, the browser's zone
//! with UTC as the fallback.

use std::sync::{PoisonError, RwLock};

use maud::{Markup, html};

/// How a time is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    /// `14:05`
    Hm,
    /// `14:05:07`
    Hms,
    /// `2026-12-22 14:05`
    Dt,
    /// `2026-12-22 14:05:07`
    Dts,
}

impl Fmt {
    /// The `data-f` value `time.js` reads.
    const fn code(self) -> &'static str {
        match self {
            Self::Hm => "hm",
            Self::Hms => "hms",
            Self::Dt => "dt",
            Self::Dts => "dts",
        }
    }

    /// The jiff `strftime` pattern for the server's fallback text.
    const fn pattern(self) -> &'static str {
        match self {
            Self::Hm => "%H:%M %Z",
            Self::Hms => "%H:%M:%S %Z",
            Self::Dt => "%Y-%m-%d %H:%M %Z",
            Self::Dts => "%Y-%m-%d %H:%M:%S %Z",
        }
    }
}

/// The display settings in use.
#[derive(Clone, Debug)]
struct Shown {
    browser: bool,
    zone: jiff::tz::TimeZone,
    name: String,
}

static SHOWN: RwLock<Option<Shown>> = RwLock::new(None);

/// Takes the display settings in use (the daemon, at the start and with
/// each revision). An unknown zone can't get here (the settings are
/// checked before they apply); if it did, UTC.
pub fn set(d: &costos_config::display::Display) {
    let zone = d.time_zone().unwrap_or(jiff::tz::TimeZone::UTC);
    *SHOWN.write().unwrap_or_else(PoisonError::into_inner) = Some(Shown {
        browser: d.browser,
        zone,
        name: d.zone.clone(),
    });
}

fn shown() -> Shown {
    SHOWN
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| Shown {
            browser: true,
            zone: jiff::tz::TimeZone::UTC,
            name: "UTC".into(),
        })
}

/// What `time.js` should convert to: `browser`, or the zone's IANA name.
#[must_use]
pub fn meta_value() -> String {
    let s = shown();
    if s.browser { "browser".into() } else { s.name }
}

/// The configured zone's name (`Europe/Berlin`): mails, texts.
#[must_use]
pub fn zone_name() -> String {
    shown().name
}

/// `t_ms` (Unix milliseconds) as ISO 8601 in UTC, whole seconds
/// (`2026-12-22T00:14:05Z`): the `datetime` attribute, MQTT, the API.
#[must_use]
pub fn iso(t_ms: i64) -> String {
    jiff::Timestamp::from_millisecond(t_ms).map_or_else(
        |_| String::new(),
        |ts| ts.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
    )
}

/// The server's text for `t_ms`: in the configured zone, with its
/// abbreviation (what a page shows before `time.js`, and without it).
#[must_use]
pub fn text(t_ms: i64, f: Fmt) -> String {
    let zone = shown().zone;
    jiff::Timestamp::from_millisecond(t_ms).map_or_else(
        |_| "?".into(),
        |ts| ts.to_zoned_datetime(zone).strftime(f.pattern()).to_string(),
    )
}

/// A `<time>` element for `t_ms`.
#[must_use]
pub fn time(t_ms: i64, f: Fmt) -> Markup {
    html! { time datetime=(iso(t_ms)) data-f=(f.code()) { (text(t_ms, f)) } }
}

/// The attributes `time.js` reads on an element that can't be a `<time>`
/// (an SVG `<text>`): `(data-time, data-f)`.
#[must_use]
pub fn attrs(t_ms: i64, f: Fmt) -> (String, &'static str) {
    (iso(t_ms), f.code())
}

/// Every time zone CoSTOS knows (the zone data built in), sorted: the
/// choices of Settings → Time display.
#[must_use]
pub fn zones() -> Vec<String> {
    let mut v: Vec<String> = jiff::tz::db()
        .available()
        .map(|n| n.as_str().to_owned())
        .filter(|n| n.contains('/') || n == "UTC")
        .collect();
    v.sort();
    v.dedup();
    v
}

/// The form of Settings → Time display.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct DisplayForm {
    /// The session's CSRF token.
    #[serde(default)]
    pub csrf: String,
    /// "on" when the browser's zone is wanted on the web.
    #[serde(default)]
    pub browser: Option<String>,
    /// The configured zone.
    #[serde(default)]
    pub zone: String,
}

/// The form for a display section.
#[must_use]
pub fn form_of(d: &costos_config::display::Display) -> DisplayForm {
    DisplayForm {
        csrf: String::new(),
        browser: d.browser.then(|| "on".into()),
        zone: d.zone.clone(),
    }
}

/// The section from the form, checked.
///
/// # Errors
/// An unknown zone, in words.
pub fn display_from(f: &DisplayForm) -> Result<costos_config::display::Display, String> {
    let d = costos_config::display::Display {
        browser: f.browser.is_some(),
        zone: f.zone.trim().to_owned(),
    };
    d.validate().map_err(|e| e.to_string())?;
    Ok(d)
}

/// Today's instant (UTC date) at a UTC time of day `HH:MM`, Unix
/// milliseconds: a time setting shown in the reader's zone. `None` for a
/// malformed time.
#[must_use]
pub fn today_at_utc(hhmm: &str) -> Option<i64> {
    let (h, m) = hhmm.split_once(':')?;
    let (h, m): (i64, i64) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    if !(0..24).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    let now = jiff::Timestamp::now().as_millisecond();
    let day = now.div_euclid(86_400_000).saturating_mul(86_400_000);
    // h < 24 and m < 60 (checked above): at most 86 340 000 ms.
    let ms = h
        .checked_mul(3_600_000)?
        .checked_add(m.checked_mul(60_000)?)?;
    Some(day.saturating_add(ms))
}

/// Unix seconds to milliseconds (revisions, backups and users keep
/// seconds).
#[must_use]
pub fn ms(unix_s: u64) -> i64 {
    i64::try_from(unix_s)
        .unwrap_or(i64::MAX)
        .saturating_mul(1000)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// One test only touches the global settings, so the order of tests
    /// can't change what another sees.
    #[test]
    fn element_and_texts() {
        // 2026-12-22 00:14:05 UTC.
        let t = 1_797_898_445_000;
        assert_eq!(iso(t), "2026-12-22T00:14:05Z");
        assert_eq!(ms(1_797_898_445), t);

        set(&costos_config::display::Display::default());
        assert_eq!(meta_value(), "browser");
        assert_eq!(text(t, Fmt::Dt), "2026-12-22 00:14 UTC");
        let html = time(t, Fmt::Hms).into_string();
        assert_eq!(
            html,
            r#"<time datetime="2026-12-22T00:14:05Z" data-f="hms">00:14:05 UTC</time>"#
        );

        set(&costos_config::display::Display {
            browser: false,
            zone: "Europe/Berlin".into(),
        });
        assert_eq!(meta_value(), "Europe/Berlin");
        assert_eq!(zone_name(), "Europe/Berlin");
        assert_eq!(text(t, Fmt::Dts), "2026-12-22 01:14:05 CET");
        // Summer time: 2027-07-01 10:00 UTC is 12:00 CEST.
        assert_eq!(text(1_814_436_000_000, Fmt::Hm), "12:00 CEST");
        set(&costos_config::display::Display::default());
    }

    #[test]
    fn today_at_a_utc_time() {
        let t = today_at_utc("11:00").unwrap();
        assert_eq!(t.rem_euclid(86_400_000), 11 * 3_600_000);
        assert_eq!(
            today_at_utc("03:12").unwrap() - today_at_utc("00:00").unwrap(),
            11_520_000
        );
        assert_eq!(today_at_utc("24:00"), None);
        assert_eq!(today_at_utc("x"), None);
    }

    #[test]
    fn zone_list_and_form() {
        let z = zones();
        assert!(z.iter().any(|n| n == "Europe/Berlin"));
        assert!(z.iter().any(|n| n == "UTC"));
        assert!(z.len() > 300, "{}", z.len());
        assert!(z.windows(2).all(|w| w[0] < w[1]), "sorted, no duplicates");
        let f = form_of(&costos_config::display::Display::reference());
        assert_eq!(f.browser.as_deref(), Some("on"));
        assert_eq!(
            display_from(&f).unwrap(),
            costos_config::display::Display::reference()
        );
        let bad = DisplayForm {
            zone: "Atlantis/Capital".into(),
            ..DisplayForm::default()
        };
        assert!(
            display_from(&bad)
                .unwrap_err()
                .contains("unknown time zone")
        );
    }
}
