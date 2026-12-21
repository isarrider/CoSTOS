//! Persisted state: the counters (`counters.json`) and the latched alarms
//! (`alarms.json`) in the state directory.
//!
//! **Counters.**
//! The heat counter, pump hours and starts must survive a restart and a
//! power cut, but writing them every second would wear out the SD card
//! (86 400 writes a day). The daemon writes them every
//! [`SAVE_EVERY`](crate::SAVE_EVERY) and when it stops; after a power cut
//! at most that much is lost, which is a few Wh.
//!
//! **Latched alarms** (milestone M2): no circulation with its failure
//! count, ΔT too high, night circulation, and the pump inhibit. They are
//! written whenever they change, which is rare (an alarm, an
//! acknowledgement), so the file costs no SD wear; without it, a restart
//! would give a pump that did not circulate three fresh starts and drop
//! the alarm. A damaged file stops the start like damaged counters: an
//! inhibit is never silently lifted. An acknowledgement (Settings →
//! Alarms, or the file `acknowledge-alarms`) clears them on purpose; a
//! damaged file can only be deleted by hand, which clears them too.
//!
//! Every write is atomic (temporary file, `fsync`, rename, directory
//! `fsync`), so the file is always either the old or the new state.

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::Path;

use costos_core::heat::Counters;
use costos_cycle::Latched;
use serde::{Deserialize, Serialize};

/// The file as stored: the same fields as [`Counters`] (which lives in the
/// `no_std` core and has no serde), plus when it was saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)] // one-to-one with `Counters`
pub struct Saved {
    pub heat_wh: u64,
    pub heat_loss_wh: u64,
    pub pump_seconds: u64,
    pub starts: u64,
    pub pump_wh: u64,
    pub collector_hot_seconds: u64,
}

impl From<Counters> for Saved {
    fn from(c: Counters) -> Self {
        Self {
            heat_wh: c.heat_wh,
            heat_loss_wh: c.heat_loss_wh,
            pump_seconds: c.pump_seconds,
            starts: c.starts,
            pump_wh: c.pump_wh,
            collector_hot_seconds: c.collector_hot_seconds,
        }
    }
}

impl From<Saved> for Counters {
    fn from(s: Saved) -> Self {
        Self {
            heat_wh: s.heat_wh,
            heat_loss_wh: s.heat_loss_wh,
            pump_seconds: s.pump_seconds,
            starts: s.starts,
            pump_wh: s.pump_wh,
            collector_hot_seconds: s.collector_hot_seconds,
        }
    }
}

/// The alarms file as stored. Field for field the same as
/// [`costos_cycle::Latched`] (which lives in a `no_std` crate without
/// serde), plus `since`: when the state was saved, as Unix seconds, so a
/// returning user can see how old an alarm is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedAlarms {
    /// Failed circulation checks in a row.
    pub circulation_failures: u8,
    /// No circulation.
    pub no_circulation: bool,
    /// ΔT too high.
    pub delta_t_too_high: bool,
    /// Night circulation.
    pub night_circulation: bool,
    /// Flow and return swapped (SW8).
    pub flow_return_swapped: bool,
    /// Pump inhibited.
    pub inhibit: bool,
    /// When saved, Unix seconds (0 = unknown).
    pub since: u64,
}

impl SavedAlarms {
    /// From the cycle's latched state, saved at `since`.
    #[must_use]
    pub const fn new(l: Latched, since: u64) -> Self {
        Self {
            circulation_failures: l.alarms.circulation_failures,
            no_circulation: l.alarms.no_circulation,
            delta_t_too_high: l.alarms.delta_t_too_high,
            night_circulation: l.alarms.night_circulation,
            flow_return_swapped: l.alarms.flow_return_swapped,
            inhibit: l.inhibit,
            since,
        }
    }

    /// Back to the cycle's latched state.
    #[must_use]
    pub const fn latched(&self) -> Latched {
        Latched {
            alarms: costos_core::monitor::Latched {
                circulation_failures: self.circulation_failures,
                no_circulation: self.no_circulation,
                delta_t_too_high: self.delta_t_too_high,
                night_circulation: self.night_circulation,
                flow_return_swapped: self.flow_return_swapped,
            },
            inhibit: self.inhibit,
        }
    }
}

/// Loads the latched alarms; a missing file means none. A damaged file is
/// an error (the inhibit must not vanish because a file broke).
pub fn load_alarms(path: &Path) -> Result<SavedAlarms, String> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<SavedAlarms>(&text).map_err(|e| {
            format!(
                "{}: {e} (check the file; deleting it clears the latched alarms and the pump inhibit, so only after the cause is fixed)",
                path.display()
            )
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(SavedAlarms::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Saves the latched alarms.
pub fn save_alarms(path: &Path, alarms: SavedAlarms) -> io::Result<()> {
    let mut text = serde_json::to_string_pretty(&alarms).map_err(io::Error::other)?;
    text.push('\n');
    write_atomic(path, &text)
}

/// Writes `text` to `path` atomically.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    write_atomic_bytes(path, text.as_bytes())
}

/// Writes `bytes` to `path` atomically: a temporary file beside it,
/// `fsync`, rename, `fsync` of the directory. A power cut leaves the old
/// file or the new one, never half of one.
pub fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.tmp"));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    File::open(dir)?.sync_all()
}

/// Loads the counters; a missing file is a first start (all zero). A
/// damaged file is an error: the daemon says so and does not silently
/// start the yield statistics from zero.
pub fn load(path: &Path) -> Result<Counters, String> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Saved>(&text)
            .map(Counters::from)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Counters::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Counters from a backup (`costos_web::backup`), checked like a file.
pub fn counters_from(v: &serde_json::Value) -> Result<Counters, String> {
    serde_json::from_value::<Saved>(v.clone())
        .map(Counters::from)
        .map_err(|e| format!("the backup's counters: {e}"))
}

/// Saves the counters.
pub fn save(path: &Path, counters: Counters) -> io::Result<()> {
    let mut text =
        serde_json::to_string_pretty(&Saved::from(counters)).map_err(io::Error::other)?;
    text.push('\n');
    write_atomic(path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("costosd-persist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("counters.json");
        assert_eq!(load(&path).unwrap(), Counters::default());
        let c = Counters {
            heat_wh: 15_000,
            starts: 3,
            ..Counters::default()
        };
        save(&path, c).unwrap();
        assert_eq!(load(&path).unwrap(), c);
        fs::write(&path, "{ broken").unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn alarms_round_trip_missing_and_damaged() {
        let dir = std::env::temp_dir().join(format!("costosd-alarms-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("alarms.json");
        assert_eq!(load_alarms(&path).unwrap(), SavedAlarms::default());
        let l = Latched {
            alarms: costos_core::monitor::Latched {
                circulation_failures: 3,
                no_circulation: true,
                ..costos_core::monitor::Latched::default()
            },
            inhibit: true,
        };
        save_alarms(&path, SavedAlarms::new(l, 1_764_612_000)).unwrap();
        let back = load_alarms(&path).unwrap();
        assert_eq!(back.latched(), l);
        assert_eq!(back.since, 1_764_612_000);
        fs::write(&path, "{ broken").unwrap();
        let e = load_alarms(&path).unwrap_err();
        assert!(e.contains("deleting it"), "{e}");
    }

    /// Fuzzing (`costos-fuzz`): `counters.json` and the latched alarms,
    /// as a power cut during the write (which is atomic, but the SD card
    /// may still return garbage) may leave them: read or refused, never a
    /// panic.
    #[test]
    fn fuzz_saved_files() {
        let dir = std::env::temp_dir().join(format!("costosd-fuzz-persist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let c = dir.join("counters.json");
        let a = dir.join("alarms.json");
        save(
            &c,
            Counters {
                heat_wh: 15_000,
                starts: 3,
                ..Counters::default()
            },
        )
        .unwrap();
        save_alarms(&a, SavedAlarms::default()).unwrap();
        let seed_c = fs::read(&c).unwrap();
        let seed_a = fs::read(&a).unwrap();
        costos_fuzz::run("counters_file", &[&seed_c], 3000, |b| {
            fs::write(&c, b).unwrap();
            load(&c).is_ok()
        });
        costos_fuzz::run("alarms_file", &[&seed_a], 3000, |b| {
            fs::write(&a, b).unwrap();
            load_alarms(&a).is_ok()
        });
        let _ = fs::remove_dir_all(&dir);
    }
}
