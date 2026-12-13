//! The installation values `costosd` starts with (ARCHITECTURE 10.2 W2):
//! the settings document's `installation` section, with any command-line
//! option given overriding its field.
//!
//! **Why the options still exist.** They are the old way of setting
//! these values and stay until W4 removes them, for bring-up and for
//! scripts that already use them. Each override is logged at the start,
//! so a page that shows one value while the daemon runs on another is
//! explained in `docker logs`.
//!
//! **Read once, at the start.** These values open sockets, size buffers
//! and configure the PWM and the 1-Wire readers, so they can't change
//! under a running daemon. A revision that changes them makes `costosd`
//! restart itself (`costos_config::installation::restart_changes`, the
//! control loop in `main.rs`); the probes' offsets are the exception and
//! apply live.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;

use costos_config::installation::{self, Installation};
use costos_core::{Kelvin, Reading, SensorFault};
use costos_web::snapshot::EXTRA;

/// The values given on the command line (each `None` when not given).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// `--web ADDR`.
    pub web: Option<SocketAddr>,
    /// `--history DAYS` (0 = no history, which the document can't say).
    pub history_days: Option<u32>,
    /// `--metrics URL`.
    pub metrics: Option<String>,
    /// `--metrics-token T`.
    pub metrics_token: Option<String>,
    /// `--metrics-raw-hours H`.
    pub raw_hours: Option<u32>,
    /// `--metrics-buffer-mb MB`.
    pub buffer_mb: Option<u32>,
    /// `--no-clock-wait` (`Some(false)`).
    pub clock_wait: Option<bool>,
    /// `--pwm-hz N`.
    pub pwm_hz: Option<u32>,
    /// `--onewire MAP`.
    pub onewire: Option<String>,
}

/// What `costosd` runs with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effective {
    /// Web interface address; `None` = no web interface.
    pub web: Option<SocketAddr>,
    /// Days of web history (0 = none).
    pub history_days: u32,
    /// VictoriaMetrics; `None` = no metrics.
    pub metrics: Option<String>,
    /// Its token, from the secrets file or `--metrics-token`.
    pub token: Option<String>,
    /// Hours of samples kept uncompressed.
    pub raw_hours: u32,
    /// MB for all waiting samples.
    pub buffer_mb: u32,
    /// Hold samples until the clock is synchronized.
    pub clock_wait: bool,
    /// PWM frequency, Hz.
    pub pwm_hz: u32,
    /// `--onewire`, if given (else the document's probes).
    pub onewire_cli: Option<String>,
    /// The document's probes, slot → ROM ID.
    pub onewire: BTreeMap<u8, String>,
}

/// Document values, overridden by the flags given; logs each override.
/// The document is already validated (`Settings::to_cycle_config` ran
/// when its revision was loaded), so its web address parses.
pub fn resolve(f: &Flags, i: &Installation, state_dir: &Path) -> Result<Effective, String> {
    // Says which option overrides which document field.
    let over = |flag: &str, field: &str| {
        eprintln!("installation: {flag} overrides the settings' {field} (until W4 removes {flag})");
    };
    let web = if let Some(a) = f.web {
        over("--web", "installation.web");
        Some(a)
    } else if i.web.is_empty() {
        None
    } else {
        Some(
            i.web
                .parse()
                .map_err(|e| format!("installation.web {}: {e}", i.web))?,
        )
    };
    let pick = |flag: &str, field: &str, given: Option<u32>, doc: u32| {
        given.map_or(doc, |v| {
            over(flag, field);
            v
        })
    };
    let history_days = pick(
        "--history",
        "installation.history_days",
        f.history_days,
        i.history_days,
    );
    let raw_hours = pick(
        "--metrics-raw-hours",
        "installation.metrics.raw_hours",
        f.raw_hours,
        i.metrics.raw_hours,
    );
    let buffer_mb = pick(
        "--metrics-buffer-mb",
        "installation.metrics.buffer_mb",
        f.buffer_mb,
        i.metrics.buffer_mb,
    );
    let pwm_hz = pick("--pwm-hz", "installation.pwm_hz", f.pwm_hz, i.pwm_hz);
    let metrics = if let Some(u) = &f.metrics {
        over("--metrics", "installation.metrics.url");
        Some(u.clone())
    } else {
        (!i.metrics.url.is_empty()).then(|| i.metrics.url.clone())
    };
    let clock_wait = f.clock_wait.map_or(i.metrics.clock_wait, |v| {
        over("--no-clock-wait", "installation.metrics.clock_wait");
        v
    });
    let token = if let Some(t) = &f.metrics_token {
        over("--metrics-token", installation::TOKEN_FILE);
        Some(t.clone())
    } else {
        installation::read_token(state_dir).map_err(|e| {
            format!(
                "{}: {e}",
                state_dir.join(installation::TOKEN_FILE).display()
            )
        })?
    };
    if f.onewire.is_some() {
        over("--onewire", "installation.onewire");
    }
    Ok(Effective {
        web,
        history_days,
        metrics,
        token,
        raw_hours,
        buffer_mb,
        clock_wait,
        pwm_hz,
        onewire_cli: f.onewire.clone(),
        onewire: i.slot_map(),
    })
}

/// S6 … S10 with their probes' offsets added (S2 … S5 get theirs in the
/// control, `costos-cycle`, from the same probes). Read live from the
/// settings in use, so a changed offset shows from the next second. A
/// slot without a probe (the BX's sensors in shadow mode, the simulator)
/// is left as it is.
#[must_use]
pub fn extra_with_offsets(
    extra: [Option<Reading>; EXTRA],
    i: &Installation,
) -> [Option<Reading>; EXTRA] {
    let mut out = extra;
    // Index 0 is S6, index 4 S10.
    for (slot, r) in (6u8..=10).zip(out.iter_mut()) {
        let k = i.slot_offset_k(slot);
        if k == 0.0 {
            continue;
        }
        if let Some(Ok(c)) = *r {
            // Validated to ±20 K, so `Kelvin::new` can't fail; an offset
            // that pushes a reading out of the representable range is a
            // sensor fault, as in the control's own correction.
            *r = Some(
                Kelvin::new(k)
                    .and_then(|k| c.plus(k))
                    .ok_or(SensorFault::OutOfRange),
            );
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The settings' PWM range is the HAL's: `costos-config` can't depend
    /// on the HAL, so the two constants are checked here.
    #[test]
    fn pwm_ranges_agree() {
        assert_eq!(installation::PWM_HZ_RANGE, costos_hal::pump::FREQ_RANGE_HZ);
        assert_eq!(
            installation::PWM_HZ_DEFAULT,
            costos_hal::pump::DEFAULT_FREQ_HZ
        );
    }

    /// S6's probe reads 0.5 K low; S7 has no probe and is left alone.
    #[test]
    fn extra_offsets() {
        use costos_core::Celsius;
        let mut i = Installation::default();
        i.onewire.insert(
            "28-0123456789ab".into(),
            installation::Probe {
                slot: Some(6),
                offset_k: 0.5,
            },
        );
        let c = |v| Some(Ok(Celsius::new(v).unwrap()));
        let out = extra_with_offsets([c(40.0), c(30.0), None, None, None], &i);
        assert!((out[0].unwrap().unwrap().get() - 40.5).abs() < 1e-4);
        assert!((out[1].unwrap().unwrap().get() - 30.0).abs() < 1e-4);
        assert!(out[2].is_none());
    }

    #[test]
    fn document_then_flags() {
        let dir = std::env::temp_dir().join(format!("costosd-install-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut i = Installation::default();
        i.metrics.url = "http://vm:8428".into();
        i.onewire.insert(
            "28-0123456789ab".into(),
            installation::Probe {
                slot: Some(2),
                offset_k: 0.0,
            },
        );
        installation::write_token(&dir, Some("abc")).unwrap();

        // Nothing given: the document, and the token file.
        let e = resolve(&Flags::default(), &i, &dir).unwrap();
        assert_eq!(e.web, Some("0.0.0.0:8080".parse().unwrap()));
        assert_eq!(e.metrics.as_deref(), Some("http://vm:8428"));
        assert_eq!(e.token.as_deref(), Some("abc"));
        assert_eq!((e.history_days, e.pwm_hz, e.clock_wait), (7, 500, true));
        assert_eq!(e.onewire[&2], "28-0123456789ab");
        assert!(e.onewire_cli.is_none());

        // Every flag wins over its field.
        let f = Flags {
            web: Some("127.0.0.1:9000".parse().unwrap()),
            history_days: Some(0),
            metrics: Some("http://other:8428".into()),
            metrics_token: Some("xyz".into()),
            raw_hours: Some(3),
            buffer_mb: Some(64),
            clock_wait: Some(false),
            pwm_hz: Some(1000),
            onewire: Some("S2=28-aaaaaaaaaaaa".into()),
        };
        let e = resolve(&f, &i, &dir).unwrap();
        assert_eq!(e.web, Some("127.0.0.1:9000".parse().unwrap()));
        assert_eq!(e.metrics.as_deref(), Some("http://other:8428"));
        assert_eq!(e.token.as_deref(), Some("xyz"));
        assert_eq!(
            (
                e.history_days,
                e.raw_hours,
                e.buffer_mb,
                e.pwm_hz,
                e.clock_wait
            ),
            (0, 3, 64, 1000, false)
        );
        assert_eq!(e.onewire_cli.as_deref(), Some("S2=28-aaaaaaaaaaaa"));

        // An empty web address and metrics URL: both off.
        i.web.clear();
        i.metrics.url.clear();
        let e = resolve(&Flags::default(), &i, &dir).unwrap();
        assert_eq!((e.web, e.metrics), (None, None));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
