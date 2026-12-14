//! The installation values `costosd` starts with (ARCHITECTURE 10.2 W2):
//! the settings document's `installation` section and the metrics token
//! file. There are no options for them (W4): they are set on the web
//! interface, Settings -> Installation and Sensors.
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

/// Where the web interface listens when the settings' address can't be
/// opened (`main.rs`): the default, on every interface, so a wrong
/// address never locks out the only way to correct it.
pub const FALLBACK_WEB: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), 8080);

/// What `costosd` runs with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effective {
    /// Web interface address.
    pub web: SocketAddr,
    /// Days of web history (0 = none).
    pub history_days: u32,
    /// VictoriaMetrics; `None` = no metrics.
    pub metrics: Option<String>,
    /// Its token, from the file `metrics-token`.
    pub token: Option<String>,
    /// Hours of samples kept uncompressed.
    pub raw_hours: u32,
    /// MB for all waiting samples.
    pub buffer_mb: u32,
    /// Hold samples until the clock is synchronized.
    pub clock_wait: bool,
    /// PWM frequency, Hz.
    pub pwm_hz: u32,
    /// The document's probes, slot → ROM ID.
    pub onewire: BTreeMap<u8, String>,
}

/// The document's values and the token file. The document is already
/// validated (`Settings::to_cycle_config` ran when its revision was
/// loaded), so its web address parses.
pub fn resolve(i: &Installation, state_dir: &Path) -> Result<Effective, String> {
    let web = i
        .web
        .parse()
        .map_err(|e| format!("installation.web {}: {e}", i.web))?;
    let token = installation::read_token(state_dir).map_err(|e| {
        format!(
            "{}: {e}",
            state_dir.join(installation::TOKEN_FILE).display()
        )
    })?;
    Ok(Effective {
        web,
        history_days: i.history_days,
        metrics: (!i.metrics.url.is_empty()).then(|| i.metrics.url.clone()),
        token,
        raw_hours: i.metrics.raw_hours,
        buffer_mb: i.metrics.buffer_mb,
        clock_wait: i.metrics.clock_wait,
        pwm_hz: i.pwm_hz,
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

    /// The document's values and the token file; an empty metrics URL
    /// means no metrics.
    #[test]
    fn from_the_document() {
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
        let e = resolve(&i, &dir).unwrap();
        assert_eq!(e.web, FALLBACK_WEB, "the default is the fallback");
        assert_eq!(e.metrics.as_deref(), Some("http://vm:8428"));
        assert_eq!(e.token.as_deref(), Some("abc"));
        assert_eq!((e.history_days, e.pwm_hz, e.clock_wait), (7, 500, true));
        assert_eq!(e.onewire[&2], "28-0123456789ab");
        i.metrics.url.clear();
        installation::write_token(&dir, None).unwrap();
        let e = resolve(&i, &dir).unwrap();
        assert_eq!((e.metrics, e.token), (None, None));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
