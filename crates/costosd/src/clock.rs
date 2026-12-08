//! Holding metric samples until the clock is set (ARCHITECTURE 6.5).
//!
//! A Raspberry Pi has no battery-backed clock. After a boot it starts from
//! the time saved at the last shutdown (`fake-hwclock`) or worse, and NTP
//! corrects it some seconds or minutes later. Samples stamped before that
//! would land at the wrong time in VictoriaMetrics, sometimes on top of
//! real data from before the reboot.
//!
//! **How the sync is seen**, without a C library or `unsafe`:
//! systemd-timesyncd creates `/run/systemd/timesync/synchronized` once the
//! clock is synchronized (and keeps it until the next boot).
//!
//! | Situation | What happens |
//! |---|---|
//! | timesyncd in use (`/run/systemd/timesync` exists), not yet synced | samples are held, with their monotonic time |
//! | … then synced | every held sample is **re-stamped**: now minus its age on the monotonic clock, then sent; nothing lost, nothing at the wrong time |
//! | no timesyncd (chrony, a container without `/run/systemd/timesync` mounted) | can't tell: samples go out at once, as before (logged once at the start) |
//! | `--no-clock-wait` | the same, by choice |
//!
//! In Docker, mount `/run/systemd/timesync:/run/systemd/timesync:ro` to
//! get the wait. The control itself doesn't wait: it needs local time only
//! for the anti-seize window and the night check, and a clock that is a
//! few minutes off at boot affects neither. The in-memory history isn't
//! re-stamped (its first minutes after a boot can carry the old time).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Where systemd-timesyncd keeps its state.
pub const TIMESYNC_DIR: &str = "/run/systemd/timesync";

/// How often the flag file is looked at while waiting.
const CHECK_EVERY: Duration = Duration::from_secs(5);

/// The gate between the control second and the metrics push.
pub struct ClockGate {
    /// The flag file to wait for; `None` = don't wait.
    flag: Option<PathBuf>,
    synced: bool,
    last_check: Option<Instant>,
    /// Held samples: when they were made, their stamp, the text.
    held: Vec<(Instant, u64, String)>,
    /// At most this many are held; beyond that the oldest are dropped
    /// (the same cap as the push queue).
    cap: usize,
    dropped: u64,
}

/// What [`ClockGate::new`] decided, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// timesyncd is there and hasn't synced yet: samples are held.
    Holding,
    /// Synced already.
    Synced,
    /// No way to tell, or switched off: samples go out at once.
    NotWaiting,
}

impl ClockGate {
    /// A gate watching `timesync_dir` (normally [`TIMESYNC_DIR`]); `wait`
    /// false switches it off.
    #[must_use]
    pub fn new(timesync_dir: &Path, wait: bool, cap: usize) -> (Self, Wait) {
        let flag = (wait && timesync_dir.is_dir()).then(|| timesync_dir.join("synchronized"));
        let synced = flag.as_ref().is_none_or(|f| f.exists());
        let how = match (&flag, synced) {
            (None, _) => Wait::NotWaiting,
            (Some(_), true) => Wait::Synced,
            (Some(_), false) => Wait::Holding,
        };
        (
            Self {
                flag,
                synced,
                last_check: None,
                held: Vec::new(),
                cap: cap.max(1),
                dropped: 0,
            },
            how,
        )
    }

    /// Samples dropped because too many were held.
    #[must_use]
    pub const fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Whether samples are being held now.
    #[must_use]
    pub const fn holding(&self) -> bool {
        !self.synced
    }

    /// One second's sample, stamped `ts` (ms since the epoch, from the
    /// unsynced clock). Returns the samples to send now: this one at once
    /// once the clock is synced; nothing while holding; everything held,
    /// re-stamped, at the moment of the sync.
    pub fn pass(&mut self, ts: u64, sample: String) -> Vec<String> {
        if self.synced {
            return vec![sample];
        }
        self.held.push((Instant::now(), ts, sample));
        if self.held.len() > self.cap {
            let n = self.held.len().saturating_sub(self.cap);
            self.held.drain(..n);
            self.dropped = self.dropped.saturating_add(n as u64);
        }
        if self.last_check.is_some_and(|t| t.elapsed() < CHECK_EVERY) {
            return Vec::new();
        }
        self.last_check = Some(Instant::now());
        if !self.flag.as_ref().is_none_or(|f| f.exists()) {
            return Vec::new();
        }
        self.synced = true;
        let now = crate::metrics::now_ms();
        std::mem::take(&mut self.held)
            .into_iter()
            .map(|(made, old, text)| {
                let age = u64::try_from(made.elapsed().as_millis()).unwrap_or(u64::MAX);
                restamp(&text, old, now.saturating_sub(age))
            })
            .collect()
    }
}

/// Replaces the stamp `old` at the end of every line with `new`. Every
/// line of a sample ends with the same stamp (`metrics::line`).
#[must_use]
pub fn restamp(text: &str, old: u64, new: u64) -> String {
    let (old, new) = (format!(" {old}"), format!(" {new}"));
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        match line.strip_suffix(old.as_str()) {
            Some(head) => {
                out.push_str(head);
                out.push_str(&new);
            }
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("costosd-clock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn restamps_every_line() {
        let t = "costos_temperature_01 61.5 1000\ncostos_relay_01 100 1000\n";
        assert_eq!(
            restamp(t, 1000, 2_000_000),
            "costos_temperature_01 61.5 2000000\ncostos_relay_01 100 2000000\n"
        );
        // A value that happens to equal the stamp is left alone.
        assert_eq!(restamp("x 1000 1000\n", 1000, 5), "x 1000 5\n");
    }

    /// Without timesyncd, or switched off: no waiting.
    #[test]
    fn no_timesyncd() {
        let d = dir("none");
        let (mut g, how) = ClockGate::new(&d, true, 10);
        assert_eq!(how, Wait::NotWaiting);
        assert_eq!(g.pass(1, "a 1 1\n".into()), vec!["a 1 1\n".to_owned()]);
        std::fs::create_dir_all(&d).unwrap();
        let (_, how) = ClockGate::new(&d, false, 10);
        assert_eq!(how, Wait::NotWaiting);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Held until the flag appears, then re-stamped from the monotonic
    /// clock and released in order; the cap drops the oldest.
    #[test]
    fn holds_then_restamps() {
        let d = dir("hold");
        std::fs::create_dir_all(&d).unwrap();
        let (mut g, how) = ClockGate::new(&d, true, 3);
        assert_eq!(how, Wait::Holding);
        // The unsynced clock says 1970-ish: 1000, 2000, ...
        for k in 1..=4_u64 {
            assert!(g.pass(k * 1000, format!("s {k} {}\n", k * 1000)).is_empty());
        }
        assert_eq!(g.dropped(), 1);
        std::fs::write(d.join("synchronized"), "").unwrap();
        // Checked at most every 5 s: force the next check.
        g.last_check = None;
        let out = g.pass(5000, "s 5 5000\n".into());
        assert_eq!(out.len(), 3, "{out:?}");
        assert!(out[0].starts_with("s 3 ") && out[2].starts_with("s 5 "));
        // Stamped with real time now (ms since 1970, so > 2020).
        let stamp: u64 = out[2].trim().rsplit(' ').next().unwrap().parse().unwrap();
        assert!(stamp > 1_577_836_800_000, "{stamp}");
        assert!(!g.holding());
        assert_eq!(g.pass(6000, "s 6 6000\n".into()).len(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
