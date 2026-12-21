//! Health of the computer costosd runs on (a Raspberry Pi in the
//! target installation).
//!
//! Two values, both read from Linux `/sys` files once a cycle:
//!
//! | Series | Source | Meaning |
//! |---|---|---|
//! | `costos_pi_cpu_celsius` | `/sys/class/thermal/thermal_zone0/temp` (milli-°C) | SoC temperature; a Pi throttles from 80 °C (85 °C hard) |
//! | `costos_pi_throttled` | `/sys/devices/platform/soc/soc:firmware/get_throttled` (hex bit field) | the firmware's throttle flags, as the number; 0 = all good |
//!
//! Bits of `get_throttled` (same as `vcgencmd get_throttled`):
//! 0 under-voltage now, 1 frequency capped now, 2 throttled now,
//! 3 soft temperature limit now; 16–19 the same "has occurred since
//! boot". An under-voltage (bit 0 or 16) is the one to alarm on: it
//! points at a weak supply, which also corrupts SD cards.
//!
//! On machines without these files (a PC, a Pi 5 kernel that lacks
//! `get_throttled`, a container that hides `/sys`) the series are
//! simply left out — nothing is invented and nothing is logged every
//! second. In Docker, `/sys` is mounted read-only by default and
//! neither path is among Docker's masked paths, so a plain
//! `docker run` sees both; no extra mount or privilege is needed.

use std::path::Path;

/// Default location of the SoC temperature (milli-°C as text).
const TEMP: &str = "/sys/class/thermal/thermal_zone0/temp";
/// Default location of the firmware's throttle flags (hex as text).
const THROTTLED: &str = "/sys/devices/platform/soc/soc:firmware/get_throttled";

/// The host series for this cycle, from the standard paths.
pub fn series() -> Vec<(&'static str, f64)> {
    series_from(Path::new(TEMP), Path::new(THROTTLED))
}

/// The host series, read from the given files (testable).
fn series_from(temp: &Path, throttled: &Path) -> Vec<(&'static str, f64)> {
    let mut out = Vec::new();
    if let Some(c) = std::fs::read_to_string(temp)
        .ok()
        .and_then(|s| parse_temp(&s))
    {
        out.push(("pi_cpu_celsius", c));
    }
    if let Some(t) = std::fs::read_to_string(throttled)
        .ok()
        .and_then(|s| parse_throttled(&s))
    {
        out.push(("pi_throttled", f64::from(t)));
    }
    out
}

/// "48312\n" (milli-°C) → 48.312 °C. Values outside −40…150 °C are
/// treated as a broken sensor and dropped.
fn parse_temp(s: &str) -> Option<f64> {
    let milli: i64 = s.trim().parse().ok()?;
    #[allow(clippy::cast_precision_loss)] // small integers, exact
    let c = milli as f64 / 1000.0;
    (-40.0..=150.0).contains(&c).then_some(c)
}

/// "50005\n" or "0x50005" (hex, as the firmware writes it) → the
/// bit field.
fn parse_throttled(s: &str) -> Option<u32> {
    let t = s.trim();
    let t = t.strip_prefix("0x").unwrap_or(t);
    u32::from_str_radix(t, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temperature() {
        assert_eq!(parse_temp("48312\n"), Some(48.312));
        assert_eq!(parse_temp("-5000"), Some(-5.0));
        assert_eq!(parse_temp("999999"), None, "broken sensor");
        assert_eq!(parse_temp("abc"), None);
    }

    #[test]
    fn throttled() {
        assert_eq!(parse_throttled("0\n"), Some(0));
        // Under-voltage has occurred + now: bits 16 and 0.
        assert_eq!(parse_throttled("50005"), Some(0x5_0005));
        assert_eq!(parse_throttled("0x50005"), Some(0x5_0005));
        assert_eq!(parse_throttled("zz"), None);
    }

    #[test]
    fn missing_files_give_nothing() {
        let none = Path::new("/nonexistent/costos");
        assert!(series_from(none, none).is_empty());
    }

    #[test]
    fn reads_files() {
        let dir = std::env::temp_dir().join(format!("costos-host-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (t, th) = (dir.join("temp"), dir.join("thr"));
        std::fs::write(&t, "51000\n").unwrap();
        std::fs::write(&th, "0\n").unwrap();
        assert_eq!(
            series_from(&t, &th),
            vec![("pi_cpu_celsius", 51.0), ("pi_throttled", 0.0)]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Fuzzing (`costos-fuzz`): the Pi's temperature and throttle files.
    #[test]
    fn fuzz_host_files() {
        costos_fuzz::run("host_temp", &[b"48312\n"], 20_000, |b| {
            parse_temp(&String::from_utf8_lossy(b)).is_some_and(f64::is_finite)
        });
        costos_fuzz::run("host_throttled", &[b"0x50005\n"], 20_000, |b| {
            parse_throttled(&String::from_utf8_lossy(b)).is_some()
        });
    }
}
