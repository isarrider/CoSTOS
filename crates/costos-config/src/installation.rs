//! The installation section of the settings document (ARCHITECTURE 10.2
//! W2): where the web interface listens, how long it keeps history, where
//! the metrics go, the pump output's PWM frequency, and which 1-Wire
//! probe is which sensor.
//!
//! **Why in the document and not on the command line.** These used to be
//! `costosd` options and a `hat.json` file (removed, W4). In the
//! document they get the same
//! treatment as every control setting: edited in the web interface,
//! saved as numbered revisions with author and note, reviewed as a diff
//! before they apply, and restorable. The `docker run` line is just the
//! volume and a few Docker options.
//!
//! **What is not here.** The VictoriaMetrics token: a secret must never
//! end up in a revision (revisions are kept, exported and diffed), so it
//! lives in its own file `metrics-token` in the state directory
//! (`costosd` reads it; the web interface can set or clear it but never
//! shows it).
//!
//! **Probes by ROM ID.** The 1-Wire map is keyed by the probe's ROM ID, and
//! each probe carries its own calibration offset. A probe keeps its
//! offset wherever it is assigned, and a new probe never inherits the
//! correction of the one it replaces: swapping a dead S3 is "fit the new
//! one, assign it the slot", and the old entry can be removed. A probe
//! without a slot is known but not used (a spare, or one waiting to be
//! assigned). S1 is the Pt1000 and has no ROM ID; its offset stays in
//! `offsets.collector_k`.
//!
//! **What applies when.** The probe offsets apply live, at the next
//! control second, like every control setting. Everything else in this
//! section is read when `costosd` starts (sockets, buffers, the PWM
//! device, the 1-Wire readers); a revision that changes any of it makes
//! `costosd` save its state and restart by itself ([`restart_changes`]).
//! Docker's `--restart unless-stopped` and the systemd unit's
//! `Restart=always` bring it back within seconds.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ConfigError;
use crate::diff::{Change, diff};

/// The file in the state directory where `costosd` notes the address its
/// web interface really has (with the settings' port taken it is another
/// one); `costos-bringup health` asks there.
pub const WEB_ADDRESS_FILE: &str = "web-address";

/// The PWM frequencies the pump output accepts, Hz (ARCHITECTURE 5.3).
/// The same range as `costos_hal::pump::FREQ_RANGE_HZ`; a test in
/// `costosd` checks the two agree (this crate doesn't depend on the HAL).
pub const PWM_HZ_RANGE: std::ops::RangeInclusive<u32> = 100..=4000;

/// The recommended PWM frequency, Hz: suits every listed solar pump (the
/// RESOL controller uses 512 Hz). Higher is not better (5.3).
pub const PWM_HZ_DEFAULT: u32 = 500;

/// Web history, days kept in memory (the web page's charts).
pub const HISTORY_DAYS_RANGE: std::ops::RangeInclusive<u32> = 1..=31;

/// Metrics buffer, hours kept uncompressed before zstd blocks.
pub const RAW_HOURS_RANGE: std::ops::RangeInclusive<u32> = 1..=24;

/// Metrics buffer, megabytes in all (memory and the saved queue).
pub const BUFFER_MB_RANGE: std::ops::RangeInclusive<u32> = 1..=4096;

/// The 1-Wire slots: S2 … S10 (S1 is the Pt1000).
pub const SLOTS: std::ops::RangeInclusive<u8> = 2..=10;

/// Largest probe offset, K. The same limit the control applies to every
/// sensor offset (`costos_cycle::CycleConfig::validate`): more than any
/// sensor should be off, so a typo rather than a correction.
pub const MAX_OFFSET_K: f32 = 20.0;

/// The installation section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    /// Where the web interface listens, `HOST:PORT` (`0.0.0.0:8080`: on
    /// every interface). Required: the web interface is the only way to
    /// change anything. If it can't be opened, `costosd` falls back to
    /// `0.0.0.0:8080`.
    pub web: String,
    /// How many days of history the web interface keeps (1–31).
    pub history_days: u32,
    /// Where the metrics go.
    pub metrics: Metrics,
    /// The pump output's PWM frequency, Hz (100–4000, recommended 500).
    pub pwm_hz: u32,
    /// The 1-Wire probes, by ROM ID (`28-0123456789ab`).
    pub onewire: BTreeMap<String, Probe>,
}

/// Metrics to VictoriaMetrics (ARCHITECTURE 6.5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    /// `http://HOST:PORT` of VictoriaMetrics (at least v1.114.0, for
    /// zstd). Empty: no metrics. The token is not here (module docs).
    pub url: String,
    /// Hours of samples kept uncompressed while VictoriaMetrics can't be
    /// reached, before they go into zstd blocks (1–24).
    pub raw_hours: u32,
    /// All waiting samples together at most this many MB (1–4096).
    pub buffer_mb: u32,
    /// Hold the samples until the clock is synchronized (on: samples are
    /// never sent with a wrong time; off only for a machine without any
    /// time source, ARCHITECTURE 6.5).
    pub clock_wait: bool,
}

/// One 1-Wire probe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    /// The sensor it is: 2 … 10 for S2 … S10; `null` for a probe that is
    /// known but not used.
    pub slot: Option<u8>,
    /// Calibration offset, K added to its readings (positive = the probe
    /// reads low). Stays with the probe, not with the slot.
    pub offset_k: f32,
    /// Calibration gain, its readings are multiplied by before the offset:
    /// the slope of a two-point calibration (Settings → Sensors →
    /// Calibrate; ARCHITECTURE 10.2, SW11), 1 without one. Stays with the
    /// probe too.
    pub gain: f32,
}

/// The gains accepted ([`costos_cycle::Gains::RANGE`]).
pub const GAIN_RANGE: std::ops::RangeInclusive<f32> = costos_cycle::Gains::RANGE;

impl Default for Metrics {
    fn default() -> Self {
        Self {
            url: String::new(),
            raw_hours: 1,
            buffer_mb: 512,
            clock_wait: true,
        }
    }
}

impl Default for Installation {
    /// Web interface on port 8080 of every interface, a week of history,
    /// no metrics, 500 Hz, no probes yet (`costosd` then lists the ones
    /// it finds and the sensors page assigns them).
    fn default() -> Self {
        Self {
            web: "0.0.0.0:8080".into(),
            history_days: 7,
            metrics: Metrics::default(),
            pwm_hz: PWM_HZ_DEFAULT,
            onewire: BTreeMap::new(),
        }
    }
}

/// `28-0123456789ab`: family code, a dash, 12 hex digits (lower case, as
/// the kernel writes them; the web form lower-cases what it is given).
#[must_use]
pub fn is_rom_id(s: &str) -> bool {
    s.split_once('-').is_some_and(|(fam, serial)| {
        fam.len() == 2
            && serial.len() == 12
            && fam
                .chars()
                .chain(serial.chars())
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    })
}

fn bad(msg: String) -> ConfigError {
    ConfigError::Installation(msg)
}

impl Installation {
    /// Checks every field. Called by [`crate::Settings::to_cycle_config`],
    /// so no document with a bad installation section is ever saved.
    pub fn validate(&self) -> Result<(), ConfigError> {
        // Required: the web interface is the only way to change anything
        // (no settings commands, W4), so it can't be switched off.
        if self.web.parse::<SocketAddr>().is_err() {
            return Err(bad(format!(
                "installation.web: \"{}\" is not HOST:PORT (e.g. 0.0.0.0:8080)",
                self.web
            )));
        }
        if !HISTORY_DAYS_RANGE.contains(&self.history_days) {
            return Err(bad("installation.history_days: 1-31 days".into()));
        }
        let m = &self.metrics;
        if !m.url.is_empty() && !valid_metrics_url(&m.url) {
            return Err(bad(format!(
                "installation.metrics.url: \"{}\" is not http://HOST:PORT",
                m.url
            )));
        }
        if !RAW_HOURS_RANGE.contains(&m.raw_hours) {
            return Err(bad("installation.metrics.raw_hours: 1-24 hours".into()));
        }
        if !BUFFER_MB_RANGE.contains(&m.buffer_mb) {
            return Err(bad("installation.metrics.buffer_mb: 1-4096 MB".into()));
        }
        if !PWM_HZ_RANGE.contains(&self.pwm_hz) {
            return Err(bad(
                "installation.pwm_hz: 100-4000 Hz (the pumps' range; 500 recommended)".into(),
            ));
        }
        let mut used: BTreeMap<u8, &str> = BTreeMap::new();
        for (rom, p) in &self.onewire {
            if !is_rom_id(rom) {
                return Err(bad(format!(
                    "installation.onewire: \"{rom}\" is not a ROM ID like 28-0123456789ab"
                )));
            }
            if !(p.offset_k.is_finite() && p.offset_k.abs() <= MAX_OFFSET_K) {
                return Err(bad(format!(
                    "installation.onewire.{rom}.offset_k: at most ±{MAX_OFFSET_K} K"
                )));
            }
            if !GAIN_RANGE.contains(&p.gain) {
                return Err(bad(format!(
                    "installation.onewire.{rom}.gain: {} to {}",
                    GAIN_RANGE.start(),
                    GAIN_RANGE.end()
                )));
            }
            if let Some(slot) = p.slot {
                if !SLOTS.contains(&slot) {
                    return Err(bad(format!(
                        "installation.onewire.{rom}.slot: S2-S10 (S1 is the Pt1000)"
                    )));
                }
                if let Some(other) = used.insert(slot, rom) {
                    return Err(bad(format!(
                        "installation.onewire: S{slot} is given to both {other} and {rom}"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Which probe is which slot: S2 … S10 → ROM ID, the assigned ones.
    #[must_use]
    pub fn slot_map(&self) -> BTreeMap<u8, String> {
        self.onewire
            .iter()
            .filter_map(|(rom, p)| p.slot.map(|s| (s, rom.clone())))
            .collect()
    }

    /// The offset of the probe in `slot`, K; 0 when no probe is assigned
    /// there (then the sensor comes from elsewhere, e.g. the BX in shadow
    /// mode, and isn't corrected).
    #[must_use]
    pub fn slot_offset_k(&self, slot: u8) -> f32 {
        self.onewire
            .values()
            .find(|p| p.slot == Some(slot))
            .map_or(0.0, |p| p.offset_k)
    }

    /// The gain of the probe in `slot`; 1 when no probe is assigned there.
    #[must_use]
    pub fn slot_gain(&self, slot: u8) -> f32 {
        self.onewire
            .values()
            .find(|p| p.slot == Some(slot))
            .map_or(1.0, |p| p.gain)
    }
}

/// `http://HOST:PORT` with a host and a port, nothing after but an
/// optional `/` (the paths are CoSTOS's own).
fn valid_metrics_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let Some((host, port)) = rest.rsplit_once(':') else {
        return false;
    };
    !host.is_empty() && !host.contains('/') && port.parse::<u16>().is_ok_and(|p| p > 0)
}

/// The changes between two documents that only take effect after a
/// restart: every installation field except the probes' offsets and gains. Empty
/// when the new revision can apply live. `costosd` restarts itself when
/// this isn't empty (module docs, "What applies when").
#[must_use]
pub fn restart_changes(old: &crate::Settings, new: &crate::Settings) -> Vec<Change> {
    // Every installation field that differs, except the probes' offsets
    // and gains (`installation.onewire.<rom>.offset_k`, `.gain`), which
    // apply live. A probe
    // added or removed shows as its slot field too, so it still counts.
    diff(old, new)
        .into_iter()
        .filter(|c| c.field.starts_with("installation."))
        .filter(|c| !c.field.ends_with(".offset_k") && !c.field.ends_with(".gain"))
        .collect()
}

/// The file in the state directory that holds the VictoriaMetrics token
/// (module docs: a secret never goes into a revision).
pub const TOKEN_FILE: &str = "metrics-token";

/// The token, if one is set: the file's content without surrounding
/// white space; a missing or empty file means none.
pub fn read_token(state_dir: &Path) -> io::Result<Option<String>> {
    read_secret(state_dir, TOKEN_FILE)
}

/// Sets the token (`Some`) or removes it (`None`) ([`write_secret`]).
pub fn write_token(state_dir: &Path, token: Option<&str>) -> io::Result<()> {
    write_secret(state_dir, TOKEN_FILE, token)
}

/// A secret kept in its own file in the state directory (the metrics
/// token, the mail password): the file's content without surrounding
/// white space; a missing or empty file means none.
pub fn read_secret(state_dir: &Path, name: &str) -> io::Result<Option<String>> {
    match fs::read_to_string(state_dir.join(name)) {
        Ok(t) => {
            let t = t.trim();
            Ok((!t.is_empty()).then(|| t.to_owned()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Sets a secret (`Some`) or removes it (`None`). Written atomically
/// (temporary file, `fsync`, rename) and readable by its owner only, so
/// other users of the machine can't read it.
pub fn write_secret(state_dir: &Path, name: &str, value: Option<&str>) -> io::Result<()> {
    let path = state_dir.join(name);
    let Some(value) = value else {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    // A pasted secret often brings a line break: surrounding white space
    // goes, but a break inside it is a mistake (two lines pasted).
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "it must be one line of visible characters",
        ));
    }
    // Owner-only, atomically (crate::atomic, ARCHITECTURE 8.10).
    crate::atomic::write_private(&path, value.as_bytes())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::Settings;

    fn with(f: impl FnOnce(&mut Installation)) -> Result<(), ConfigError> {
        let mut s = Settings::reference();
        f(&mut s.installation);
        s.to_cycle_config().map(|_| ())
    }

    fn probe(slot: Option<u8>, offset_k: f32) -> Probe {
        Probe {
            slot,
            offset_k,
            gain: 1.0,
        }
    }

    /// The reference document with one probe added, validated.
    fn one_probe(rom: &str, slot: Option<u8>, offset_k: f32) -> Result<(), ConfigError> {
        with(|i| {
            i.onewire.insert(rom.into(), probe(slot, offset_k));
        })
    }

    #[test]
    fn defaults_are_valid() {
        Installation::default().validate().unwrap();
    }

    #[test]
    fn addresses() {
        assert!(
            with(|i| i.web = String::new()).is_err(),
            "the web interface can't be switched off"
        );
        with(|i| i.web = "127.0.0.1:80".into()).unwrap();
        with(|i| i.web = "[::]:8080".into()).unwrap();
        assert!(
            with(|i| i.web = "localhost:8080".into()).is_err(),
            "names need DNS"
        );
        assert!(with(|i| i.web = "0.0.0.0".into()).is_err());

        with(|i| i.metrics.url = "http://victoriametrics:8428".into()).unwrap();
        with(|i| i.metrics.url = "http://192.168.1.5:8428/".into()).unwrap();
        for bad in [
            "https://vm:8428",
            "http://vm",
            "http://:8428",
            "http://vm:0",
            "http://vm:8428/api",
            "vm:8428",
        ] {
            assert!(with(|i| i.metrics.url = bad.into()).is_err(), "{bad}");
        }
    }

    #[test]
    fn ranges() {
        assert!(with(|i| i.history_days = 0).is_err());
        assert!(with(|i| i.history_days = 32).is_err());
        assert!(with(|i| i.pwm_hz = 99).is_err());
        assert!(with(|i| i.pwm_hz = 4001).is_err());
        with(|i| i.pwm_hz = 4000).unwrap();
        assert!(with(|i| i.metrics.raw_hours = 0).is_err());
        assert!(with(|i| i.metrics.buffer_mb = 0).is_err());
    }

    #[test]
    fn probes() {
        let rom_a = "28-0123456789ab";
        let rom_b = "28-00000000beef";
        with(|i| {
            i.onewire.insert(rom_a.into(), probe(Some(2), 0.3));
            i.onewire.insert(rom_b.into(), probe(None, 0.0));
        })
        .unwrap();
        // Two probes in one slot.
        let e = with(|i| {
            i.onewire.insert(rom_a.into(), probe(Some(3), 0.0));
            i.onewire.insert(rom_b.into(), probe(Some(3), 0.0));
        })
        .unwrap_err();
        assert!(e.to_string().contains("S3 is given to both"), "{e}");
        // S1 is the Pt1000; S11 doesn't exist.
        assert!(one_probe(rom_a, Some(1), 0.0).is_err());
        assert!(one_probe(rom_a, Some(11), 0.0).is_err());
        // Upper case, wrong length, offset too large.
        assert!(one_probe("28-0123456789AB", None, 0.0).is_err());
        assert!(one_probe("28-0123", None, 0.0).is_err());
        assert!(one_probe(rom_a, Some(2), 25.0).is_err());
        assert!(one_probe(rom_a, Some(2), f32::NAN).is_err());
    }

    /// A probe's offset reaches the control through its slot, and only
    /// through its slot: a swapped probe doesn't inherit it.
    #[test]
    fn offsets_follow_the_probe() {
        let mut s = Settings::reference();
        s.installation
            .onewire
            .insert("28-0123456789ab".into(), probe(Some(3), 0.5));
        let c = s.to_cycle_config().unwrap();
        assert!((c.offsets.store_top.get() - 0.5).abs() < 1e-6);
        assert!(c.offsets.store_bottom.get().abs() < 1e-6, "S2 has no probe");

        // The probe dies; a new one takes S3, the old entry loses its slot.
        s.installation
            .onewire
            .get_mut("28-0123456789ab")
            .unwrap()
            .slot = None;
        s.installation
            .onewire
            .insert("28-00000000beef".into(), probe(Some(3), 0.0));
        let c = s.to_cycle_config().unwrap();
        assert!(c.offsets.store_top.get().abs() < 1e-6, "not inherited");
        assert_eq!(s.installation.slot_map()[&3], "28-00000000beef");
    }

    /// Set, read back, private to its owner, removed; bad tokens refused.
    #[test]
    fn token_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("costos-token-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_token(&dir).unwrap(), None);
        write_token(&dir, Some(" s3cret \n")).unwrap();
        assert_eq!(read_token(&dir).unwrap().as_deref(), Some("s3cret"));
        let mode = fs::metadata(dir.join(TOKEN_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(write_token(&dir, Some("two\nlines")).is_err());
        assert!(write_token(&dir, Some("  ")).is_err());
        write_token(&dir, None).unwrap();
        write_token(&dir, None).unwrap(); // removing twice is fine
        assert_eq!(read_token(&dir).unwrap(), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_needs_a_restart() {
        let a = Settings::reference();
        let mut b = a.clone();
        b.delta_t.on_k = 6.0;
        assert!(
            restart_changes(&a, &b).is_empty(),
            "control settings are live"
        );

        let rom = "28-0123456789ab";
        let mut b = a.clone();
        b.installation
            .onewire
            .insert(rom.into(), probe(Some(2), 0.0));
        assert_eq!(restart_changes(&a, &b).len(), 1, "a new assignment");

        let c = {
            let mut c = b.clone();
            c.installation.onewire.get_mut(rom).unwrap().offset_k = 0.4;
            c.installation.onewire.get_mut(rom).unwrap().gain = 1.01;
            c
        };
        assert!(restart_changes(&b, &c).is_empty(), "offsets are live");

        let mut d = a.clone();
        d.installation.pwm_hz = 1000;
        d.installation.web = "0.0.0.0:9090".into();
        let ch = restart_changes(&a, &d);
        assert_eq!(ch.len(), 2);
        assert!(ch.iter().any(|c| c.field == "installation.pwm_hz"));
    }
}
