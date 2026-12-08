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
//! | Situation | What happens |
//! |---|---|
//! | Clock not synchronized yet | samples are held, with their monotonic time; checked every 5 s |
//! | … then synchronized | every held sample is **re-stamped**: now minus its age on the monotonic clock, then sent; nothing lost, nothing at the wrong time |
//! | Still not synchronized after 10 min | logged once: is an NTP daemon running and does it reach a server? |
//! | Still not synchronized after 6 h (no NTP daemon at all, no network) | the gate gives up: the held samples go out with their own stamps, everything after at once (logged) |
//! | Status can't be read (not Linux; a seccomp filter without `adjtimex`) | samples go out at once (logged once at the start) |
//! | `--no-clock-wait` | the same, by choice |
//!
//! **A daemon is needed that keeps running.** The kernel sets
//! `STA_UNSYNC` again by itself once its error estimate passes 16 s,
//! about 9 h after the last correction. With an NTP client that runs
//! only at boot and once a day (DietPi's default time-sync modes 1–3), a
//! restart of costosd late in the day can find the flag set although the
//! clock is fine, and holds the metrics until the next sync (at most the
//! 6 h above). chrony or systemd-timesyncd as a daemon (DietPi mode 4)
//! keep it cleared (bring-up 6.1).
//!
//! The control itself doesn't wait: it needs local time only for the
//! anti-seize window and the night check, and a clock that is a few
//! minutes off at boot affects neither. The in-memory history isn't
//! re-stamped (its first minutes after a boot can carry the old time).
//!
//! **The one `unsafe` in the workspace** is the `adjtimex` call in
//! [`kernel`] (the workspace denies `unsafe_code`; this function alone
//! allows it). No safe wrapper exists in `std`, `rustix` or `nix`.

use std::time::{Duration, Instant};

/// How often the status is checked while waiting.
const CHECK_EVERY: Duration = Duration::from_secs(5);

/// After this long without a sync, one warning.
const WARN_AFTER: Duration = Duration::from_secs(600);

/// After this long without a sync, the gate gives up (normally).
pub const GIVE_UP: Duration = Duration::from_secs(6 * 3600);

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

/// The gate between the control second and the metrics push.
pub struct ClockGate {
    /// Where the status comes from ([`kernel`]; a stand-in in tests).
    probe: fn() -> Sync,
    /// Samples pass straight through (synced, gave up, or not waiting).
    open: bool,
    /// Since when samples are held.
    since: Instant,
    last_check: Option<Instant>,
    warned: bool,
    give_up: Duration,
    /// Something [`ClockGate::pass`] has to tell, taken by the caller.
    event: Option<Event>,
    /// Held samples: when they were made, their stamp, the text.
    held: Vec<(Instant, u64, String)>,
    /// At most this many are held; beyond that the oldest are dropped.
    cap: usize,
    dropped: u64,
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

/// What happened while holding, for the log ([`ClockGate::take_event`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Synchronized: this many held samples were re-stamped and released.
    Synced(usize),
    /// Still not synchronized after [`WARN_AFTER`].
    StillWaiting(Duration),
    /// Gave up after the limit: this many released with their own stamps.
    GaveUp(usize),
}

impl ClockGate {
    /// A gate asking `probe` (normally [`kernel`]); `wait` false switches
    /// it off. `cap` limits the held samples, `give_up` the waiting.
    #[must_use]
    pub fn new(probe: fn() -> Sync, wait: bool, cap: usize, give_up: Duration) -> (Self, Wait) {
        let how = match (wait, probe()) {
            (false, _) | (true, Sync::Unknown) => Wait::NotWaiting,
            (true, Sync::Synced) => Wait::Synced,
            (true, Sync::Unsynced) => Wait::Holding,
        };
        (
            Self {
                probe,
                open: how != Wait::Holding,
                since: Instant::now(),
                last_check: Some(Instant::now()),
                warned: false,
                give_up,
                event: None,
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
        !self.open
    }

    /// The last thing worth logging, once.
    pub const fn take_event(&mut self) -> Option<Event> {
        self.event.take()
    }

    /// One second's sample, stamped `ts` (ms since the epoch, from the
    /// clock as it is). Returns the samples to send now: this one at once
    /// once the gate is open; nothing while holding; everything held at
    /// the moment it opens (re-stamped on a sync, as they are when giving
    /// up).
    pub fn pass(&mut self, ts: u64, sample: String) -> Vec<String> {
        if self.open {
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
        let waited = self.since.elapsed();
        if (self.probe)() == Sync::Synced {
            self.open = true;
            let now = crate::metrics::now_ms();
            let out: Vec<String> = std::mem::take(&mut self.held)
                .into_iter()
                .map(|(made, old, text)| {
                    let age = u64::try_from(made.elapsed().as_millis()).unwrap_or(u64::MAX);
                    restamp(&text, old, now.saturating_sub(age))
                })
                .collect();
            self.event = Some(Event::Synced(out.len()));
            return out;
        }
        if waited >= self.give_up {
            self.open = true;
            let out: Vec<String> = std::mem::take(&mut self.held)
                .into_iter()
                .map(|(_, _, text)| text)
                .collect();
            self.event = Some(Event::GaveUp(out.len()));
            return out;
        }
        if !self.warned && waited >= WARN_AFTER {
            self.warned = true;
            self.event = Some(Event::StillWaiting(waited));
        }
        Vec::new()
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
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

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

    /// The real kernel answers something (whatever this machine's clock
    /// state), without a panic; on a Linux CI runner it can be read.
    #[test]
    fn kernel_status_reads() {
        let s = kernel();
        eprintln!("kernel clock status here: {s:?}");
        #[cfg(target_os = "linux")]
        if std::env::var_os("CI").is_some() {
            assert_ne!(s, Sync::Unknown);
        }
    }

    /// Unknown, or switched off: no waiting.
    #[test]
    fn not_waiting() {
        let (mut g, how) = ClockGate::new(|| Sync::Unknown, true, 10, GIVE_UP);
        assert_eq!(how, Wait::NotWaiting);
        assert_eq!(g.pass(1, "a 1 1\n".into()), vec!["a 1 1\n".to_owned()]);
        let (_, how) = ClockGate::new(|| Sync::Unsynced, false, 10, GIVE_UP);
        assert_eq!(how, Wait::NotWaiting);
        let (_, how) = ClockGate::new(|| Sync::Synced, true, 10, GIVE_UP);
        assert_eq!(how, Wait::Synced);
    }

    /// The stand-in kernel for the next test: 0 unsynced, 1 synced.
    static STATE: AtomicU8 = AtomicU8::new(0);
    fn fake() -> Sync {
        if STATE.load(Ordering::SeqCst) == 1 {
            Sync::Synced
        } else {
            Sync::Unsynced
        }
    }

    /// Held until the kernel says synced, then re-stamped from the
    /// monotonic clock and released in order; the cap drops the oldest.
    #[test]
    fn holds_then_restamps() {
        STATE.store(0, Ordering::SeqCst);
        let (mut g, how) = ClockGate::new(fake, true, 3, GIVE_UP);
        assert_eq!(how, Wait::Holding);
        // The unsynced clock says 1970-ish: 1000, 2000, ...
        for k in 1..=4_u64 {
            g.last_check = None;
            assert!(g.pass(k * 1000, format!("s {k} {}\n", k * 1000)).is_empty());
        }
        assert_eq!(g.dropped(), 1);
        assert_eq!(g.take_event(), None);
        STATE.store(1, Ordering::SeqCst);
        // Checked at most every 5 s: force the next check.
        g.last_check = None;
        let out = g.pass(5000, "s 5 5000\n".into());
        assert_eq!(out.len(), 3, "{out:?}");
        assert!(out[0].starts_with("s 3 ") && out[2].starts_with("s 5 "));
        // Stamped with real time now (ms since 1970, so > 2020).
        let stamp: u64 = out[2].trim().rsplit(' ').next().unwrap().parse().unwrap();
        assert!(stamp > 1_577_836_800_000, "{stamp}");
        assert!(!g.holding());
        assert_eq!(g.take_event(), Some(Event::Synced(3)));
        assert_eq!(g.pass(6000, "s 6 6000\n".into()).len(), 1);
    }

    /// Never synchronized: a warning after 10 min, then at the limit the
    /// held samples go out with their own stamps and the gate stays open.
    #[test]
    fn gives_up() {
        let (mut g, _) = ClockGate::new(|| Sync::Unsynced, true, 100, Duration::from_secs(3600));
        assert!(g.pass(1000, "s 1 1000\n".into()).is_empty());
        g.since = Instant::now()
            .checked_sub(Duration::from_secs(700))
            .unwrap();
        g.last_check = None;
        assert!(g.pass(2000, "s 2 2000\n".into()).is_empty());
        assert!(matches!(g.take_event(), Some(Event::StillWaiting(_))));
        g.since = Instant::now()
            .checked_sub(Duration::from_secs(3601))
            .unwrap();
        g.last_check = None;
        let out = g.pass(3000, "s 3 3000\n".into());
        assert_eq!(out, ["s 1 1000\n", "s 2 2000\n", "s 3 3000\n"]);
        assert_eq!(g.take_event(), Some(Event::GaveUp(3)));
        assert!(!g.holding());
        assert_eq!(g.pass(4000, "s 4 4000\n".into()).len(), 1);
    }
}
