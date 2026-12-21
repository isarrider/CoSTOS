//! Holding metric samples until the clock is set (ARCHITECTURE 6.5).
//!
//! A Raspberry Pi has no battery-backed clock. After a boot it starts from
//! the time saved at the last shutdown (`fake-hwclock`) or worse, and NTP
//! corrects it some seconds or minutes later. Samples stamped before that
//! would land at the wrong time in VictoriaMetrics, sometimes on top of
//! real data from before the reboot.
//!
//! **How the sync is seen: the kernel's own status.** Every NTP daemon
//! that disciplines the clock (chrony, systemd-timesyncd, ntpd, NTPsec)
//! clears the kernel's "unsynchronized" flag (`STA_UNSYNC`) once it has
//! set the clock; `timedatectl`'s "System clock synchronized: yes" is that
//! flag. [`kernel`] reads it with `adjtimex(2)` in read-only mode (no
//! field to change, so no privilege needed). It is the host's kernel, so
//! the same in a container, without any mount.
//!
//! **While it isn't synchronized**, samples are stamped with the
//! milliseconds since boot ([`BootClock`]: monotonic, so neither the
//! wrong wall clock nor a step of it disturbs them) and kept in the
//! metric buffer as *held* (`crate::buffer`, "Held samples"): compressed
//! like any other after the first hour, never sent, never given up on.
//! The buffer's limit (`installation.metrics.buffer_mb`, 512 MB: over a year) is the
//! only limit. When the clock is set, one shift (real time minus time
//! since boot, [`ClockGate::poll`]) moves every held stamp to real time
//! and they go out.
//!
//! | Situation | What happens |
//! |---|---|
//! | Clock not synchronized yet | samples held (stamps since boot); checked every 5 s; the footer says so |
//! | … for more than [`WARN_AFTER`] | an error banner in the web interface and one log warning, with what to check and how to set the clock by hand |
//! | … then synchronized | every held sample shifted to real time and sent; nothing lost, nothing at a wrong time |
//! | Set by hand (`date -s …`, then the file `clock-set` in the state directory) | the same: the file says "the clock is right now" (the kernel keeps reporting "unsynchronized" after a manual set, so it can't tell by itself); the file is removed once used |
//! | Restart of costosd while holding | the held samples are saved with this boot's id and taken back after the start; after a reboot their stamps mean nothing any more and they are dropped (logged) |
//! | Status can't be read (not Linux; a seccomp filter without `adjtimex`) | samples go out at once (logged once at the start) |
//! | clock wait off (Settings → Installation) | the same, by choice |
//!
//! **The status must not lapse.** The kernel's error estimate grows by
//! 0.5 ms a second without a correction; past 16 s (32 000 s, about
//! 9 h) it sets `STA_UNSYNC` again by itself. A client that corrects
//! less often (DietPi's mode 2, daily, the default; mode 1, boot only)
//! leaves gaps in which a starting costosd finds the flag set although
//! the clock is fine, and holds the metrics until the next correction or
//! `clock-set`. chrony, systemd-timesyncd as a daemon (DietPi mode 4) or
//! hourly (mode 3) keep it cleared (bring-up 6.1). Only the start is
//! affected: a running gate never starts holding again.
//!
//! The control itself doesn't wait: it needs local time only for the
//! anti-seize window and the night check, and a clock that is a few
//! minutes off at boot affects neither. The in-memory history isn't
//! held (its first minutes after a boot can carry the old time).
//!
//! **The one `unsafe` in the workspace** is the `adjtimex` call in
//! [`kernel`] (the workspace denies `unsafe_code`; this function alone
//! allows it). No safe wrapper exists in `std`, `rustix` or `nix`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How often the status is checked while waiting.
const CHECK_EVERY: Duration = Duration::from_secs(5);

/// After this long without a sync: the web interface shows an error, the
/// log a warning. A boot normally syncs within a minute.
pub const WARN_AFTER: Duration = Duration::from_secs(300);

/// The file that says "I have set the clock by hand, it is right now",
/// in the state directory.
pub const CLOCK_SET_FILE: &str = "clock-set";

/// What the kernel says about the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    /// An NTP daemon has set it (`STA_UNSYNC` clear).
    Synced,
    /// Not (yet) synchronized.
    Unsynced,
    /// Can't be read here.
    Unknown,
}

/// The kernel's clock status, read-only (module docs).
#[cfg(target_os = "linux")]
#[must_use]
#[allow(unsafe_code)]
pub fn kernel() -> Sync {
    // SAFETY: `timex` is a C struct of integers only (and padding), for
    // which all zeros is a valid value. `modes` = 0 makes `adjtimex` a
    // pure read: the kernel fills `tx` and changes nothing. `tx` is a
    // live, exclusively borrowed local for the whole call, and nothing of
    // it is kept beyond it.
    let (state, tx) = unsafe {
        let mut tx: libc::timex = std::mem::zeroed();
        let state = libc::adjtimex(&raw mut tx);
        (state, tx)
    };
    if state < 0 {
        Sync::Unknown
    } else if state == libc::TIME_ERROR || tx.status & libc::STA_UNSYNC != 0 {
        Sync::Unsynced
    } else {
        Sync::Synced
    }
}

/// Elsewhere there is no `adjtimex`: can't tell.
#[cfg(not(target_os = "linux"))]
#[must_use]
pub fn kernel() -> Sync {
    Sync::Unknown
}

/// This boot's id (`/proc/sys/kernel/random/boot_id`): held samples
/// saved at a stop are only valid again within the same boot.
#[must_use]
pub fn boot_id() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// Milliseconds since boot: read once from `/proc/uptime` (10 ms
/// resolution), then carried on with the monotonic clock. Two runs within
/// one boot agree to about 10 ms, so held samples from before a restart
/// and after it share one time line.
#[derive(Clone, Copy, Debug)]
pub struct BootClock {
    at: Instant,
    boot_ms: u64,
}

impl BootClock {
    /// From `/proc/uptime`; `None` where there is none.
    #[must_use]
    pub fn read() -> Option<Self> {
        let text = std::fs::read_to_string("/proc/uptime").ok()?;
        Self::parse(&text)
    }

    /// The first number of `/proc/uptime` ("12345.67 …"), seconds.
    fn parse(text: &str) -> Option<Self> {
        let (secs, frac) = text.split_whitespace().next()?.split_once('.')?;
        let secs: u64 = secs.parse().ok()?;
        // Hundredths, as the kernel writes them.
        let centis: u64 = frac.get(..2)?.parse().ok()?;
        Some(Self {
            at: Instant::now(),
            boot_ms: secs
                .checked_mul(1000)?
                .checked_add(centis.checked_mul(10)?)?,
        })
    }

    /// Milliseconds since boot, now.
    #[must_use]
    pub fn now_ms(&self) -> u64 {
        let since = u64::try_from(self.at.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.boot_ms.saturating_add(since)
    }
}

/// The gate between the control second and the metrics push: decides
/// each sample's stamp, and when held samples may go.
pub struct ClockGate {
    /// Where the status comes from ([`kernel`]; a stand-in in tests).
    probe: fn() -> Sync,
    /// The [`CLOCK_SET_FILE`], if there is a state directory.
    manual: Option<PathBuf>,
    boot: Option<BootClock>,
    holding: bool,
    /// Since when samples are held.
    since: Instant,
    last_check: Option<Instant>,
    warned: bool,
    /// Something to log, taken by the caller ([`ClockGate::take_event`]).
    event: Option<Event>,
}

/// What [`ClockGate::new`] decided, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Not synchronized yet: samples are held.
    Holding,
    /// Synced already.
    Synced,
    /// No way to tell, or switched off: samples go out at once.
    NotWaiting,
}

/// What happened while holding, for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The clock is set (by NTP, or by hand with the file): held samples
    /// move by `shift_ms`.
    Synced { shift_ms: i64, by_hand: bool },
    /// Still not synchronized after [`WARN_AFTER`].
    StillWaiting(Duration),
}

/// Removes the hand-set file; a missing one is fine, any other failure
/// is only logged by the caller's status (it would be used again).
fn consume(path: Option<&PathBuf>) {
    if let Some(p) = path {
        let _ = std::fs::remove_file(p);
    }
}

impl ClockGate {
    /// A gate asking `probe` (normally [`kernel`]); `manual` is the
    /// [`CLOCK_SET_FILE`] in the state directory; `wait` false switches
    /// the waiting off.
    #[must_use]
    pub fn new(probe: fn() -> Sync, manual: Option<PathBuf>, wait: bool) -> (Self, Wait) {
        let boot = BootClock::read();
        let by_hand = manual.as_ref().is_some_and(|p| p.exists());
        let how = match (wait, boot.is_some(), probe()) {
            (false, _, _) | (_, false, _) | (_, _, Sync::Unknown) => Wait::NotWaiting,
            (true, true, Sync::Synced) => Wait::Synced,
            (true, true, Sync::Unsynced) if by_hand => Wait::Synced,
            (true, true, Sync::Unsynced) => Wait::Holding,
        };
        // Not holding: a leftover file must not count for a later boot.
        if how != Wait::Holding {
            consume(manual.as_ref());
        }
        (
            Self {
                probe,
                manual,
                boot,
                holding: how == Wait::Holding,
                since: Instant::now(),
                last_check: Some(Instant::now()),
                warned: false,
                event: None,
            },
            how,
        )
    }

    /// Whether samples are held now.
    #[must_use]
    pub const fn holding(&self) -> bool {
        self.holding
    }

    /// Since when samples are held (for the web interface).
    #[must_use]
    pub fn held_for(&self) -> Option<Duration> {
        self.holding.then(|| self.since.elapsed())
    }

    /// The [`CLOCK_SET_FILE`]'s path, for the hint in the web interface.
    #[must_use]
    pub const fn manual_file(&self) -> Option<&PathBuf> {
        self.manual.as_ref()
    }

    /// The last thing worth logging, once.
    pub const fn take_event(&mut self) -> Option<Event> {
        self.event.take()
    }

    /// The stamp for this second's sample: the wall clock `wall_ms`, or,
    /// while holding, the milliseconds since boot.
    #[must_use]
    pub fn stamp(&self, wall_ms: u64) -> u64 {
        match (self.holding, &self.boot) {
            (true, Some(b)) => b.now_ms(),
            _ => wall_ms,
        }
    }

    /// Real time minus time since boot, now: what moves a held stamp to
    /// real time (`None` without a boot clock). Used at the release, and
    /// at the start for held samples saved earlier in this boot when the
    /// clock is synchronized by now.
    #[must_use]
    pub fn shift_now(&self) -> Option<i64> {
        let boot = i64::try_from(self.boot.as_ref()?.now_ms()).ok()?;
        let now = i64::try_from(crate::metrics::now_ms()).ok()?;
        now.checked_sub(boot)
    }

    /// Called once a second before [`Self::stamp`]: while holding, looks
    /// at the kernel (every 5 s) and the hand-set file. When the clock is
    /// set, stops holding and returns the shift for the held samples
    /// (`Metrics::release`).
    pub fn poll(&mut self) -> Option<i64> {
        if !self.holding || self.last_check.is_some_and(|t| t.elapsed() < CHECK_EVERY) {
            return None;
        }
        self.last_check = Some(Instant::now());
        let by_hand = self.manual.as_ref().is_some_and(|p| p.exists());
        if by_hand || (self.probe)() == Sync::Synced {
            let shift_ms = self.shift_now()?;
            self.holding = false;
            consume(self.manual.as_ref());
            self.event = Some(Event::Synced { shift_ms, by_hand });
            return Some(shift_ms);
        }
        let waited = self.since.elapsed();
        if !self.warned && waited >= WARN_AFTER {
            self.warned = true;
            self.event = Some(Event::StillWaiting(waited));
        }
        None
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    /// The real kernel answers something (whatever this machine's clock
    /// state), without a panic; on a Linux CI runner it can be read, and
    /// so can the boot clock and id.
    #[test]
    fn kernel_status_reads() {
        let s = kernel();
        eprintln!("kernel clock status here: {s:?}");
        #[cfg(target_os = "linux")]
        if std::env::var_os("CI").is_some() {
            assert_ne!(s, Sync::Unknown);
            assert!(BootClock::read().is_some());
            assert!(boot_id().is_some());
        }
    }

    #[test]
    fn boot_clock_parses_uptime() {
        let b = BootClock::parse("12345.67 54321.00\n").unwrap();
        assert!((12_345_670..12_346_670).contains(&b.now_ms()));
        assert!(BootClock::parse("nonsense").is_none());
        assert!(BootClock::parse("5\n").is_none());
    }

    /// The tests' stand-in kernel: 0 unsynced, 1 synced, 2 unknown.
    static STATE: AtomicU8 = AtomicU8::new(0);
    fn fake() -> Sync {
        match STATE.load(Ordering::SeqCst) {
            0 => Sync::Unsynced,
            1 => Sync::Synced,
            _ => Sync::Unknown,
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("costosd-clock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// One test for the shared stand-in (tests run in parallel): not
    /// waiting, holding until NTP, holding until set by hand, the stale
    /// file, the warning.
    #[test]
    fn gate() {
        let d = dir("gate");
        let file = d.join(CLOCK_SET_FILE);
        if BootClock::read().is_none() {
            return; // not Linux: nothing to hold with
        }
        // Unknown, or switched off: no waiting, wall stamps.
        STATE.store(2, Ordering::SeqCst);
        let (g, how) = ClockGate::new(fake, Some(file.clone()), true);
        assert_eq!(how, Wait::NotWaiting);
        assert_eq!(g.stamp(1_796_000_000_000), 1_796_000_000_000);
        STATE.store(0, Ordering::SeqCst);
        assert_eq!(ClockGate::new(fake, None, false).1, Wait::NotWaiting);

        // Held until NTP: stamps since boot, then the shift.
        let (mut g, how) = ClockGate::new(fake, Some(file.clone()), true);
        assert_eq!(how, Wait::Holding);
        let held = g.stamp(5);
        assert!(held < 100 * 365 * 86_400_000, "since boot: {held}");
        g.last_check = None;
        assert_eq!(g.poll(), None);
        STATE.store(1, Ordering::SeqCst);
        assert_eq!(g.poll(), None, "checked at most every 5 s");
        g.last_check = None;
        let shift = g.poll().unwrap();
        // The held stamp, shifted, is real time now (ms since 1970).
        let real = i64::try_from(held).unwrap() + shift;
        let now = i64::try_from(crate::metrics::now_ms()).unwrap();
        assert!((now - real).abs() < 2_000, "{real} vs {now}");
        assert!(!g.holding());
        assert!(matches!(
            g.take_event(),
            Some(Event::Synced { by_hand: false, .. })
        ));
        assert_eq!(g.stamp(7), 7);

        // Set by hand: the file releases (and is consumed).
        STATE.store(0, Ordering::SeqCst);
        let (mut g, _) = ClockGate::new(fake, Some(file.clone()), true);
        g.since = Instant::now().checked_sub(WARN_AFTER).unwrap();
        g.last_check = None;
        assert_eq!(g.poll(), None);
        assert!(matches!(g.take_event(), Some(Event::StillWaiting(_))));
        assert!(g.held_for().unwrap() >= WARN_AFTER);
        std::fs::write(&file, "").unwrap();
        g.last_check = None;
        assert!(g.poll().is_some());
        assert!(matches!(
            g.take_event(),
            Some(Event::Synced { by_hand: true, .. })
        ));
        assert!(!file.exists(), "consumed");

        // A file present at the start: counts as set (and is consumed);
        // while synced, a leftover one is removed too.
        std::fs::write(&file, "").unwrap();
        assert_eq!(
            ClockGate::new(fake, Some(file.clone()), true).1,
            Wait::Synced
        );
        assert!(!file.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Fuzzing (`costos-fuzz`): `/proc/uptime` text.
    #[test]
    fn fuzz_uptime_text() {
        costos_fuzz::run("uptime", &[b"12345.67 54321.00\n"], 20_000, |b| {
            BootClock::parse(&String::from_utf8_lossy(b)).is_some()
        });
    }
}
