//! The stall guard: ends the process when the control loop hangs, so
//! Docker's restart policy brings it back (bring-up 6.3).
//!
//! **Why:** under systemd, `WatchdogSec=30` restarts a hung daemon
//! ([`crate::notify`]). Docker has no such thing: `--restart unless-stopped`
//! only acts when the process *exits*, and the image's `HEALTHCHECK`
//! (`/healthz`) only marks the container "unhealthy". A control loop stuck
//! in a deadlock or a hung read would leave CoSTOS dead until someone
//! restarts it by hand. The HAT's own watchdog has long stopped the pump
//! by then (5–14 s); this guard brings the controller back.
//!
//! **How:** the loop calls [`Guard::beat`] once per control second. A
//! thread looks every second; once the first beat has come, a gap longer
//! than [`STALL_LIMIT`] logs an error and exits with [`EXIT_STALLED`].
//!
//! | Situation | Guard |
//! |---|---|
//! | starting (HAT self-test, first readings: up to about 30 s) | not armed until the first control second |
//! | running, one beat a second | quiet |
//! | the nightly watchdog test | quiet: the loop keeps running during it |
//! | the loop hangs for 30 s | logs, exits 70; Docker restarts the container |
//! | stopping (SIGTERM): saving the counters | disarmed first |
//! | under systemd (`NOTIFY_SOCKET` set) | not started: `WatchdogSec=` does the same |
//!
//! Exiting without unwinding is fine for the outputs: the heartbeat thread
//! dies with the process, so the watchdog holds the pump terminal at 0 V,
//! and the next start sets the PWM to 0 % before it feeds the watchdog
//! again. Counters are saved every 10 minutes ([`crate::SAVE_EVERY`]) and at every change of a
//! latched alarm, so at most those ten minutes of counting are lost.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// A gap without control seconds longer than this counts as a hang. The
/// same as systemd's `WatchdogSec=30` in the shipped unit.
pub const STALL_LIMIT: Duration = Duration::from_secs(30);

/// The exit code for a hang (`EX_SOFTWARE` from sysexits.h).
pub const EXIT_STALLED: i32 = 70;

/// The running guard.
pub struct Guard {
    last: Arc<Mutex<Option<Instant>>>,
    armed: Arc<AtomicBool>,
}

/// Whether the loop counts as hung: armed, a first beat seen, and the last
/// one longer ago than `limit`.
fn stalled(last: Option<Instant>, now: Instant, limit: Duration) -> bool {
    last.is_some_and(|t| now.saturating_duration_since(t) > limit)
}

impl Guard {
    /// Starts the guard with the process exit as its action.
    pub fn start() -> Self {
        Self::start_with(STALL_LIMIT, Duration::from_secs(1), |gap| {
            log_err!(
                "costosd: no control second for {:.0} s, the control loop hangs; exiting \
                 with {EXIT_STALLED} so Docker restarts it (the HAT's watchdog has stopped \
                 the pump)",
                gap.as_secs_f64()
            );
            std::process::exit(EXIT_STALLED);
        })
    }

    /// The guard with a given limit, poll interval and action (tests).
    fn start_with(
        limit: Duration,
        poll: Duration,
        on_stall: impl Fn(Duration) + Send + 'static,
    ) -> Self {
        let last = Arc::new(Mutex::new(None::<Instant>));
        let armed = Arc::new(AtomicBool::new(true));
        let (l, a) = (Arc::clone(&last), Arc::clone(&armed));
        // If the thread can't be spawned the guard is simply absent; the
        // HAT's watchdog still protects the pump.
        let spawned = thread::Builder::new()
            .name("costos-guard".into())
            .spawn(move || {
                while a.load(Ordering::Relaxed) {
                    thread::sleep(poll);
                    let t = *l.lock().unwrap_or_else(PoisonError::into_inner);
                    let now = Instant::now();
                    if a.load(Ordering::Relaxed) && stalled(t, now, limit) {
                        on_stall(t.map_or(Duration::ZERO, |t| now.saturating_duration_since(t)));
                        // Only reached when the action doesn't exit (tests).
                        a.store(false, Ordering::Relaxed);
                    }
                }
            });
        if let Err(e) = spawned {
            log_warn!("costosd: stall guard not started: {e}");
        }
        Self { last, armed }
    }

    /// A control second finished.
    pub fn beat(&self) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }

    /// Stopping on purpose: saving may take longer than a second.
    pub fn disarm(&self) {
        self.armed.store(false, Ordering::Relaxed);
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.disarm();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn the_rule() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        assert!(
            !stalled(None, t0 + s(100), s(30)),
            "not before the first beat"
        );
        assert!(!stalled(Some(t0), t0 + s(30), s(30)));
        assert!(stalled(Some(t0), t0 + s(31), s(30)));
    }

    /// Beats keep it quiet; a gap fires the action once; disarmed, nothing.
    #[test]
    fn fires_on_a_gap_only() {
        let (tx, rx) = mpsc::channel();
        let g = Guard::start_with(
            Duration::from_millis(100),
            Duration::from_millis(10),
            move |gap| {
                tx.send(gap).unwrap();
            },
        );
        // Not armed before the first beat.
        thread::sleep(Duration::from_millis(200));
        assert!(rx.try_recv().is_err());
        for _ in 0..20 {
            g.beat();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(rx.try_recv().is_err(), "beating");
        let gap = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(gap > Duration::from_millis(100));

        let (tx, rx) = mpsc::channel();
        let g = Guard::start_with(
            Duration::from_millis(50),
            Duration::from_millis(10),
            move |gap| {
                tx.send(gap).unwrap();
            },
        );
        g.beat();
        g.disarm();
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "disarmed"
        );
    }
}
