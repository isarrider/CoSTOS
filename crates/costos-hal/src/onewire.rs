//! S2–S10: DS18B20 sensors on the HAT's two 1-Wire buses (HAT-development
//! D31, 4.3).
//!
//! **Once a second**, for both buses at once: start one conversion on
//! every sensor ("bulk read", the kernel's `therm_bulk_read`), wait for it
//! (750 ms at 12 bit), then read each configured sensor. Sensors are found
//! by their ROM ID, so which bus a sensor sits on doesn't matter to the
//! readings (the bus plan only decides what one broken cable can take
//! down).
//!
//! **Faults**, in the core's terms (`SensorFault`; ARCHITECTURE 5.1):
//!
//! | Seen | Fault | Why |
//! |---|---|---|
//! | ROM ID not on the bus | `Missing` | unplugged, broken cable, wrong ID in the map |
//! | kernel I/O error | `CrcError` | the kernel retries a CRC failure before giving up; any other I/O error looks the same from here |
//! | exactly 85.000 °C as the first value, or straight after a fault or a value more than 5 K away | `PowerOnValue` | the DS18B20's power-up register value (a glitch reset it); a real 85 °C arrives gradually |
//! | below −55 °C or above 125 °C | `ReadError` | outside the chip's range: −127 °C and the like are bus errors |
//! | more than 10 K from the last value | `Jump` once | then accepted if the next reading confirms it (within 1 K): a pump start can move S4 fast, a glitch can't repeat itself |
//! | no new value for `stale_after` | `Stale` | the reader hangs or the bus is gone |
//!
//! **Glitches**: `CrcError`, `PowerOnValue`, `ReadError` and `Jump` mean
//! "this round gave no usable value", not "the sensor is broken". The last
//! good value is kept for up to `hold` (3 s), and the fault is only
//! reported if it lasts longer. Otherwise the safety supervisor's
//! "sensor fault = pump off" with its 60 s minimum off time would stop
//! the pump for a minute on a single CRC error on S2–S5. `Missing` is
//! reported at once: the kernel only drops a sensor after several failed
//! bus searches, so it is real. The fault counters count every glitch.
//!
//! **Without the bulk conversion** (an old kernel, or no permission to
//! write `therm_bulk_read`: it is root's, so costosd runs as root, see
//! `packaging/costosd.service`) every sensor converts
//! when it is read, 750 ms each, one after the other: a round of nine
//! sensors takes about 7 s. The stale limit and the glitch hold then
//! stretch to twice the measured round time, so the values are slower but
//! not faults; [`OneWireReader::bulk_problem`] says why, for the log.
//!
//! A sensor that isn't in the map is simply not read.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use costos_core::{Celsius, Reading, SensorFault};

use crate::io::{OneWire, OneWireError};

/// Which sensor a ROM ID is: 2 … 10 for S2 … S10.
pub type Slot = u8;

/// Settings of the reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OneWireConfig {
    /// One round every … (1 s: one control second).
    pub period: Duration,
    /// Wait after starting the conversion (750 ms at 12 bit, plus margin).
    pub conversion: Duration,
    /// A value older than this is stale.
    pub stale_after: Duration,
    /// A glitch keeps the last good value this long (shorter than
    /// `stale_after`).
    pub hold: Duration,
}

impl OneWireConfig {
    /// For the HAT: 1 s rounds, 800 ms conversion, stale after 5 s.
    pub const HAT: Self = Self {
        period: Duration::from_secs(1),
        conversion: Duration::from_millis(800),
        stale_after: Duration::from_secs(5),
        hold: Duration::from_secs(3),
    };
}

/// One sensor's history, for the fault rules.
#[derive(Clone, Copy, Debug, Default)]
struct Track {
    /// The last accepted value, m°C.
    last: Option<i32>,
    /// A jump waiting for confirmation, m°C.
    pending: Option<i32>,
    /// The newest result and when it was taken.
    reading: Option<(Reading, Instant)>,
}

/// Counters per sensor, for the metrics and the bring-up tool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SensorStats {
    /// Values accepted.
    pub ok: u64,
    /// Rounds that ended in a fault.
    pub faults: u64,
    /// The newest fault.
    pub last_fault: Option<SensorFault>,
}

/// A probe on a bus, assigned or not, as the sensors page lists it
/// ([`OneWireReader::probes`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeSeen {
    /// Its ROM ID.
    pub rom: String,
    /// The slot it is assigned to; `None` when found but not assigned.
    pub slot: Option<Slot>,
    /// Its newest value: an assigned probe's as the control sees it, an
    /// unassigned one's from the last scan. `None` before the first.
    pub reading: Option<Reading>,
    /// The clone check (`crate::ds18b20`); `None` until it has run.
    pub check: Option<crate::ds18b20::Check>,
    /// Found on a bus at the last scan (an assigned probe that isn't is
    /// missing: unplugged, or dead).
    pub present: bool,
}

/// An unassigned probe from the last scan.
#[derive(Clone, Debug)]
struct Spare {
    reading: Reading,
}

/// How often all buses are listed for probes that aren't assigned (and
/// assigned ones that went missing). Listing is cheap; the reads of the
/// unassigned probes cost 750 ms each without the bulk conversion.
const SCAN_EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct State {
    tracks: BTreeMap<Slot, Track>,
    /// ROM IDs on the buses at the last scan.
    present: Vec<String>,
    /// Unassigned probes and their values, from the last scan.
    spares: BTreeMap<String, Spare>,
    /// The clone check per ROM ID, done once each (module docs).
    checks: BTreeMap<String, crate::ds18b20::Check>,
    /// When the buses were last listed.
    last_scan: Option<Instant>,
    stats: BTreeMap<Slot, SensorStats>,
    rounds: u64,
    bulk: Option<bool>,
    /// Why the bulk trigger failed, if it did.
    bulk_error: Option<String>,
    /// How long the last round took.
    round_time: Duration,
}

/// A limit stretched to twice the round time when rounds are slow
/// (module docs: without the bulk conversion).
fn stretched(limit: Duration, round_time: Duration) -> Duration {
    limit.max(round_time.saturating_mul(2))
}

fn lock(s: &Mutex<State>) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The fault rules for one new value from the kernel (m°C).
fn judge(track: &mut Track, raw: Result<i32, OneWireError>) -> Reading {
    let v = match raw {
        Err(OneWireError::Missing) => return Err(SensorFault::Missing),
        Err(OneWireError::Io(_)) => return Err(SensorFault::CrcError),
        Ok(v) => v,
    };
    if !(-55_000..=125_000).contains(&v) {
        return Err(SensorFault::ReadError);
    }
    // 85.000 °C: the power-up value, unless the sensor was already near it.
    let near = |a: i32, b: i32| a.abs_diff(b) <= 5_000;
    if v == 85_000 && !track.last.is_some_and(|l| near(l, v)) {
        return Err(SensorFault::PowerOnValue);
    }
    // A jump of more than 10 K: once a fault, then accepted if confirmed.
    if let Some(last) = track.last
        && last.abs_diff(v) > 10_000
    {
        let confirmed = track.pending.is_some_and(|p| p.abs_diff(v) <= 1_000);
        if !confirmed {
            track.pending = Some(v);
            return Err(SensorFault::Jump);
        }
    }
    track.pending = None;
    track.last = Some(v);
    #[allow(clippy::cast_precision_loss)]
    let c = v as f32 / 1000.0;
    Celsius::new(c).ok_or(SensorFault::ReadError)
}

/// The running reader. Dropping it stops the thread.
pub struct OneWireReader {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    map: BTreeMap<Slot, String>,
    stale_after: Duration,
}

impl OneWireReader {
    /// Starts reading the sensors in `map` (slot → ROM ID).
    pub fn start(
        mut bus: Box<dyn OneWire>,
        map: BTreeMap<Slot, String>,
        cfg: OneWireConfig,
    ) -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (state, stop, map) = (Arc::clone(&state), Arc::clone(&stop), map.clone());
            thread::Builder::new()
                .name("costos-1wire".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let t0 = Instant::now();
                        round(bus.as_mut(), &map, cfg, &state);
                        lock(&state).round_time = t0.elapsed();
                        let rest = cfg.period.saturating_sub(t0.elapsed());
                        // Sleep in short steps so a stop is quick.
                        let slept = Instant::now();
                        while slept.elapsed() < rest && !stop.load(Ordering::Relaxed) {
                            thread::sleep(Duration::from_millis(20).min(rest));
                        }
                    }
                })?
        };
        Ok(Self {
            state,
            stop,
            thread: Some(thread),
            map,
            stale_after: cfg.stale_after,
        })
    }

    /// The newest reading of a slot; `None` if the slot isn't in the map.
    #[must_use]
    pub fn reading(&self, slot: Slot) -> Option<Reading> {
        if !self.map.contains_key(&slot) {
            return None;
        }
        let s = lock(&self.state);
        let limit = stretched(self.stale_after, s.round_time);
        Some(match s.tracks.get(&slot).and_then(|t| t.reading) {
            Some((r, at)) if at.elapsed() <= limit => r,
            _ => Err(SensorFault::Stale),
        })
    }

    /// Why the bulk conversion isn't used, if it isn't: the trigger
    /// failed (with the error), or the kernel has none. `None` while it
    /// works, and before the first round.
    #[must_use]
    pub fn bulk_problem(&self) -> Option<String> {
        let s = lock(&self.state);
        match (s.bulk, &s.bulk_error) {
            (_, Some(e)) => Some(format!("the bulk trigger failed: {e}")),
            (Some(false), None) => Some("the kernel has no therm_bulk_read".into()),
            _ => None,
        }
    }

    /// Counters per slot.
    #[must_use]
    pub fn stats(&self) -> BTreeMap<Slot, SensorStats> {
        lock(&self.state).stats.clone()
    }

    /// Rounds done, and whether the kernel supports the bulk conversion
    /// (`None` before the first round).
    #[must_use]
    pub fn rounds(&self) -> (u64, Option<bool>) {
        let s = lock(&self.state);
        (s.rounds, s.bulk)
    }

    /// Every probe: the assigned ones (by slot, present or not) and the
    /// ones found but not assigned (by ROM ID), with value and clone
    /// check, for the sensors page (W2).
    #[must_use]
    pub fn probes(&self) -> Vec<ProbeSeen> {
        // The assigned probes' readings first: `reading` takes the lock
        // itself, so it can't be called while it is held below.
        let readings: BTreeMap<Slot, Option<Reading>> =
            self.map.keys().map(|s| (*s, self.reading(*s))).collect();
        let s = lock(&self.state);
        let scanned = s.last_scan.is_some();
        let mut out: Vec<ProbeSeen> = self
            .map
            .iter()
            .map(|(slot, rom)| ProbeSeen {
                rom: rom.clone(),
                slot: Some(*slot),
                reading: readings.get(slot).copied().flatten(),
                check: s.checks.get(rom).cloned(),
                // Before the first scan, trust the reading.
                present: if scanned {
                    s.present.contains(rom)
                } else {
                    matches!(s.tracks.get(slot).and_then(|t| t.reading), Some((Ok(_), _)))
                },
            })
            .collect();
        out.extend(s.spares.iter().map(|(rom, sp)| ProbeSeen {
            rom: rom.clone(),
            slot: None,
            reading: Some(sp.reading),
            check: s.checks.get(rom).cloned(),
            present: true,
        }));
        out
    }
}

impl Drop for OneWireReader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// One round: convert all, wait, read each.
fn round(
    bus: &mut dyn OneWire,
    map: &BTreeMap<Slot, String>,
    cfg: OneWireConfig,
    state: &Mutex<State>,
) {
    let bulk = match bus.start_conversion() {
        Ok(b) => {
            lock(state).bulk_error = None;
            b
        }
        // E.g. permission denied: every read converts on its own then.
        Err(e) => {
            lock(state).bulk_error = Some(e.to_string());
            false
        }
    };
    let hold = stretched(cfg.hold, lock(state).round_time);
    if bulk {
        thread::sleep(cfg.conversion);
    }
    for (slot, rom) in map {
        let raw = bus.read_millicelsius(rom);
        let mut s = lock(state);
        let mut track = s.tracks.get(slot).copied().unwrap_or_default();
        let r = judge(&mut track, raw);
        // A glitch keeps a good value younger than `hold` (module docs).
        let keep = r.is_err()
            && r != Err(SensorFault::Missing)
            && matches!(track.reading, Some((Ok(_), at)) if at.elapsed() <= hold);
        if !keep {
            track.reading = Some((r, Instant::now()));
        }
        s.tracks.insert(*slot, track);
        let st = s.stats.entry(*slot).or_default();
        match r {
            Ok(_) => st.ok = st.ok.saturating_add(1),
            Err(f) => {
                st.faults = st.faults.saturating_add(1);
                st.last_fault = Some(f);
            }
        }
    }
    scan(bus, map, state);
    let mut s = lock(state);
    s.rounds = s.rounds.saturating_add(1);
    s.bulk = Some(bulk);
}

/// The sensors page's part of a round (W2), after the assigned probes are
/// read so they never wait for it:
///
/// - every [`SCAN_EVERY`] (and in the first round), list the buses and
///   read the probes that aren't assigned, so a new probe shows up with
///   its value and can be given a slot;
/// - then at most **one** clone check per round, for a probe that has
///   none yet. Reading the scratchpad converts again (about 750 ms), so
///   one per round keeps a round under two seconds while the checks run,
///   inside the stale limit, which is stretched to twice the round time
///   anyway.
fn scan(bus: &mut dyn OneWire, map: &BTreeMap<Slot, String>, state: &Mutex<State>) {
    let due = lock(state)
        .last_scan
        .is_none_or(|t| t.elapsed() >= SCAN_EVERY);
    if due {
        // A failed listing keeps the last one (the bus may recover).
        if let Ok(found) = bus.devices() {
            let mut spares = BTreeMap::new();
            for rom in found.iter().filter(|r| !map.values().any(|m| m == *r)) {
                // The same fault rules as for an assigned probe, but each
                // scan on its own (no history: a jump can't be judged).
                let reading = judge(&mut Track::default(), bus.read_millicelsius(rom));
                spares.insert(rom.clone(), Spare { reading });
            }
            let mut s = lock(state);
            s.present = found;
            s.spares = spares;
        }
        lock(state).last_scan = Some(Instant::now());
    }
    let next = {
        let s = lock(state);
        s.present
            .iter()
            .find(|r| !s.checks.contains_key(*r))
            .cloned()
    };
    if let Some(rom) = next {
        // An unreadable scratchpad still gets a verdict (Suspect): the
        // ROM ID alone is checked then.
        let sp = bus.scratchpad(&rom).ok();
        let c = crate::ds18b20::check(&rom, sp.as_ref());
        lock(state).checks.insert(rom, c);
    }
}

/// `28-0123456789ab`: family code, a dash, 12 hex digits.
#[must_use]
pub fn is_rom_id(s: &str) -> bool {
    s.split_once('-').is_some_and(|(fam, serial)| {
        fam.len() == 2
            && serial.len() == 12
            && fam
                .chars()
                .chain(serial.chars())
                .all(|c| c.is_ascii_hexdigit())
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A slot map from pairs.
    fn map(pairs: &[(Slot, &str)]) -> BTreeMap<Slot, String> {
        pairs.iter().map(|&(s, r)| (s, r.to_owned())).collect()
    }
    use crate::sim::{SimHat, SimParams, SimSensor};

    fn c(v: f32) -> Reading {
        Ok(Celsius::new(v).unwrap())
    }

    #[test]
    fn rules() {
        let mut t = Track::default();
        assert_eq!(judge(&mut t, Ok(21_500)), c(21.5));
        assert_eq!(
            judge(&mut t, Err(OneWireError::Missing)),
            Err(SensorFault::Missing)
        );
        assert_eq!(
            judge(&mut t, Err(OneWireError::Io("x".into()))),
            Err(SensorFault::CrcError)
        );
        assert_eq!(judge(&mut t, Ok(-127_000)), Err(SensorFault::ReadError));
        // 85.0 out of nowhere: power-on value; the store really at 84 °C:
        // a real 85.
        assert_eq!(judge(&mut t, Ok(85_000)), Err(SensorFault::PowerOnValue));
        let mut hot = Track::default();
        assert!(judge(&mut hot, Ok(84_000)).is_ok());
        assert_eq!(judge(&mut hot, Ok(85_000)), c(85.0));
        // First value 85.0: power-on.
        assert_eq!(
            judge(&mut Track::default(), Ok(85_000)),
            Err(SensorFault::PowerOnValue)
        );
    }

    /// A jump is a fault once; confirmed by the next reading, accepted.
    #[test]
    fn jumps() {
        let mut t = Track::default();
        assert!(judge(&mut t, Ok(30_000)).is_ok());
        assert_eq!(judge(&mut t, Ok(55_000)), Err(SensorFault::Jump));
        assert_eq!(judge(&mut t, Ok(55_400)), c(55.4));
        // A single glitch that doesn't repeat: the old value stays valid.
        assert_eq!(judge(&mut t, Ok(10_000)), Err(SensorFault::Jump));
        assert_eq!(judge(&mut t, Ok(55_500)), c(55.5));
    }

    /// The thread: one bulk conversion per round, values and faults per
    /// slot, unmapped slots `None`.
    #[test]
    fn reader_on_the_sim() {
        let (hat, lines) = SimHat::new(SimParams::default());
        hat.set_onewire("28-000000000002", SimSensor::Value(45_250));
        hat.set_onewire("28-000000000003", SimSensor::PowerOnThen(60_000));
        let map = map(&[
            (2, "28-000000000002"),
            (3, "28-000000000003"),
            (4, "28-000000000004"),
        ]);
        let cfg = OneWireConfig {
            period: Duration::from_millis(20),
            conversion: Duration::from_millis(5),
            stale_after: Duration::from_secs(1),
            hold: Duration::from_millis(300),
        };
        let r = OneWireReader::start(lines.onewire, map, cfg).unwrap();
        let t0 = Instant::now();
        while r.rounds().0 < 3 && t0.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(r.reading(2), Some(c(45.25)));
        assert_eq!(r.reading(3), Some(c(60.0)), "power-on value only once");
        assert_eq!(r.reading(4), Some(Err(SensorFault::Missing)));
        assert_eq!(r.reading(5), None);
        assert_eq!(r.rounds().1, Some(true));
        assert!(hat.conversions() >= 3);
        let st = r.stats();
        assert_eq!(
            st.get(&3).map(|s| s.last_fault),
            Some(Some(SensorFault::PowerOnValue))
        );
    }

    /// The sensors page's list: an assigned probe with its value, one on
    /// the bus but not assigned (found by the scan, with its value), an
    /// assigned one that isn't on the bus; every present probe gets its
    /// clone check, one per round.
    #[test]
    fn probes_found_and_checked() {
        let (hat, lines) = SimHat::new(SimParams::default());
        hat.set_onewire("28-000000000002", SimSensor::Value(45_000));
        hat.set_onewire("28-0000071a2b3c", SimSensor::Value(30_500));
        let map = map(&[(2, "28-000000000002"), (4, "28-000000000004")]);
        let cfg = OneWireConfig {
            period: Duration::from_millis(20),
            conversion: Duration::from_millis(5),
            stale_after: Duration::from_secs(1),
            hold: Duration::from_millis(300),
        };
        let r = OneWireReader::start(lines.onewire, map, cfg).unwrap();
        let t0 = Instant::now();
        while r.rounds().0 < 4 && t0.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(5));
        }
        let p = r.probes();
        let by = |rom: &str| p.iter().find(|x| x.rom == rom).unwrap().clone();
        let s2 = by("28-000000000002");
        assert_eq!(
            (s2.slot, s2.present, s2.reading),
            (Some(2), true, Some(c(45.0)))
        );
        assert!(s2.check.is_some(), "checked");
        let spare = by("28-0000071a2b3c");
        assert_eq!(
            (spare.slot, spare.present, spare.reading),
            (None, true, Some(c(30.5)))
        );
        assert!(spare.check.is_some(), "checked too");
        let gone = by("28-000000000004");
        assert_eq!((gone.slot, gone.present), (Some(4), false));
        assert!(gone.check.is_none(), "can't check what isn't there");
        assert_eq!(p.len(), 3);
    }

    /// A glitch keeps the last good value for `hold`, then the fault is
    /// reported; a sensor gone from the bus is reported at once.
    #[test]
    fn glitches_hold_the_last_value() {
        let (hat, lines) = SimHat::new(SimParams::default());
        let rom = "28-000000000002";
        hat.set_onewire(rom, SimSensor::Value(45_250));
        let cfg = OneWireConfig {
            period: Duration::from_millis(20),
            conversion: Duration::from_millis(2),
            stale_after: Duration::from_secs(2),
            hold: Duration::from_millis(300),
        };
        let r = OneWireReader::start(lines.onewire, map(&[(2, rom)]), cfg).unwrap();
        let wait = |want: Reading| {
            let t0 = Instant::now();
            while r.reading(2) != Some(want) && t0.elapsed() < Duration::from_secs(3) {
                thread::sleep(Duration::from_millis(5));
            }
            t0.elapsed()
        };
        wait(c(45.25));
        hat.set_onewire(rom, SimSensor::IoError);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(r.reading(2), Some(c(45.25)), "held through the glitch");
        let after = wait(Err(SensorFault::CrcError));
        assert_eq!(
            r.reading(2),
            Some(Err(SensorFault::CrcError)),
            "reported once it lasts"
        );
        assert!(after >= Duration::from_millis(150), "{after:?}");
        assert!(
            r.stats().get(&2).is_some_and(|st| st.faults > 0),
            "every glitch counted"
        );
        hat.set_onewire(rom, SimSensor::Value(46_000));
        wait(c(46.0));
        hat.set_onewire(rom, SimSensor::Missing);
        let gone = wait(Err(SensorFault::Missing));
        assert!(
            gone < Duration::from_millis(150),
            "missing at once: {gone:?}"
        );
    }

    /// A bus whose bulk trigger is refused and whose reads are slow, like
    /// `w1_therm` converting on every read without permission.
    struct SlowBus;

    impl OneWire for SlowBus {
        fn devices(&mut self) -> std::io::Result<Vec<String>> {
            Ok(vec!["28-000000000002".into()])
        }
        fn start_conversion(&mut self) -> std::io::Result<bool> {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "Permission denied",
            ))
        }
        fn read_millicelsius(&mut self, _rom: &str) -> Result<i32, OneWireError> {
            thread::sleep(Duration::from_millis(150));
            Ok(45_000)
        }
    }

    /// Slow rounds stretch the stale limit instead of turning into faults,
    /// and the reason is reported.
    #[test]
    fn without_bulk_read() {
        let cfg = OneWireConfig {
            period: Duration::from_millis(10),
            conversion: Duration::from_millis(1),
            // Shorter than a round (150 ms read + nothing else).
            stale_after: Duration::from_millis(100),
            hold: Duration::from_millis(50),
        };
        let r =
            OneWireReader::start(Box::new(SlowBus), map(&[(2, "28-000000000002")]), cfg).unwrap();
        let t0 = Instant::now();
        while r.rounds().0 < 3 && t0.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(5));
        }
        // Sampled many times across rounds: never stale.
        for _ in 0..40 {
            assert_eq!(r.reading(2), Some(c(45.0)));
            thread::sleep(Duration::from_millis(7));
        }
        assert!(r.bulk_problem().unwrap().contains("Permission denied"));
    }

    /// What the [`ProbeBus`] was asked, shared with the test.
    #[derive(Default)]
    struct Calls {
        devices: std::sync::atomic::AtomicUsize,
        reads: std::sync::atomic::AtomicUsize,
        /// While set, every read waits (a hung bus).
        hang: AtomicBool,
    }

    /// A bus that counts its calls, answers the bulk trigger with a fixed
    /// value and can be made to hang.
    struct ProbeBus {
        calls: Arc<Calls>,
        bulk: bool,
    }

    impl OneWire for ProbeBus {
        fn devices(&mut self) -> std::io::Result<Vec<String>> {
            self.calls.devices.fetch_add(1, Ordering::Relaxed);
            Ok(vec!["28-000000000002".into()])
        }
        fn start_conversion(&mut self) -> std::io::Result<bool> {
            Ok(self.bulk)
        }
        fn read_millicelsius(&mut self, _rom: &str) -> Result<i32, OneWireError> {
            self.calls.reads.fetch_add(1, Ordering::Relaxed);
            while self.calls.hang.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(5));
            }
            Ok(45_000)
        }
    }

    fn probe_reader(bulk: bool, period_ms: u64) -> (OneWireReader, Arc<Calls>) {
        let calls = Arc::new(Calls::default());
        let bus = ProbeBus {
            calls: Arc::clone(&calls),
            bulk,
        };
        let cfg = OneWireConfig {
            period: Duration::from_millis(period_ms),
            conversion: Duration::from_millis(1),
            stale_after: Duration::from_millis(150),
            hold: Duration::from_millis(50),
        };
        let r = OneWireReader::start(Box::new(bus), map(&[(2, "28-000000000002")]), cfg).unwrap();
        (r, calls)
    }

    fn wait_rounds(r: &OneWireReader, n: u64) {
        let t0 = Instant::now();
        while r.rounds().0 < n && t0.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(r.rounds().0 >= n, "{:?}", r.rounds());
    }

    /// A kernel without `therm_bulk_read` (the trigger answers "no") is
    /// reported as such, and `rounds` says so; with it, nothing is
    /// reported.
    #[test]
    fn no_bulk_read_in_the_kernel() {
        let (r, _) = probe_reader(false, 10);
        wait_rounds(&r, 2);
        assert_eq!(r.rounds().1, Some(false));
        assert!(r.bulk_problem().unwrap().contains("no therm_bulk_read"));
        let (r, _) = probe_reader(true, 10);
        wait_rounds(&r, 2);
        assert_eq!(r.rounds().1, Some(true));
        assert_eq!(r.bulk_problem(), None);
    }

    /// Rounds keep to their period (here 50 ms: about 6 in 300 ms, not
    /// hundreds back to back), and the bus is listed once per
    /// [`SCAN_EVERY`], not every round.
    #[test]
    fn rounds_keep_their_period_and_scans_are_rare() {
        let (r, calls) = probe_reader(true, 50);
        thread::sleep(Duration::from_millis(300));
        let n = r.rounds().0;
        assert!((3..=8).contains(&n), "{n} rounds");
        assert_eq!(calls.devices.load(Ordering::Relaxed), 1);
    }

    /// A hung bus turns the last value stale after `stale_after`
    /// (stretched to twice the last round time, here short).
    #[test]
    fn a_hung_bus_goes_stale() {
        let (r, calls) = probe_reader(true, 10);
        wait_rounds(&r, 2);
        assert_eq!(r.reading(2), Some(c(45.0)));
        calls.hang.store(true, Ordering::Relaxed);
        thread::sleep(Duration::from_millis(400));
        assert_eq!(r.reading(2), Some(Err(SensorFault::Stale)));
        calls.hang.store(false, Ordering::Relaxed);
    }

    /// A bus that doesn't offer the scratchpad says so (the clone check
    /// then judges the ROM ID alone) instead of making one up.
    #[test]
    fn scratchpad_is_optional() {
        let mut bus = ProbeBus {
            calls: Arc::new(Calls::default()),
            bulk: true,
        };
        assert!(matches!(
            bus.scratchpad("28-000000000002"),
            Err(OneWireError::Io(_))
        ));
    }

    /// Dropping the reader stops its thread: the bus isn't read any more.
    #[test]
    fn drop_stops_the_thread() {
        let (r, calls) = probe_reader(true, 5);
        wait_rounds(&r, 2);
        drop(r);
        let before = calls.reads.load(Ordering::Relaxed);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(calls.reads.load(Ordering::Relaxed), before);
    }

    /// A jump of exactly 10 K is still accepted; only more is a fault.
    #[test]
    fn jump_limit_is_inclusive() {
        let mut t = Track::default();
        assert!(judge(&mut t, Ok(30_000)).is_ok());
        assert_eq!(judge(&mut t, Ok(40_000)), c(40.0));
        assert_eq!(judge(&mut t, Ok(50_001)), Err(SensorFault::Jump));
    }

    /// ROM IDs: two hex digits, a dash, twelve hex digits; nothing else.
    #[test]
    fn rom_ids() {
        assert!(is_rom_id("28-0000072a9c2b"));
        assert!(is_rom_id("28-0000072A9C2B"));
        for bad in [
            "28-123",
            "2-0000072a9c2b",
            "028-0000072a9c2b",
            "28-00000g2a9c2b",
            "2x-0000072a9c2b",
            "w1_bus_master1",
            "280000072a9c2b",
        ] {
            assert!(!is_rom_id(bad), "{bad}");
        }
    }
}
