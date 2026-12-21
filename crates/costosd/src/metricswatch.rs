//! Events about the VictoriaMetrics push (ARCHITECTURE 6.5 and 7, slice
//! 2): unreachable for long, its buffer filling, samples being dropped.
//!
//! **Why.** The push keeps every sample in memory while VictoriaMetrics
//! can't be reached (about 1.2 MB a day compressed, 512 MB by default:
//! over a year), so an outage loses nothing for a long time; the web
//! interface shows a banner after a day ([`crate::metrics::UNREACHABLE_WARN`]).
//! But a banner is only seen by someone who looks, and a buffer that
//! fills up loses the oldest samples for good. These events go into the
//! event log, and from there by mail where Settings → Integrations has
//! "system" ticked (`crate::mailer::wanted`: warnings and alarms; the
//! "Solved:" line with "cleared" ticked too).
//!
//! | Event | When | Level | Again |
//! |---|---|---|---|
//! | Unreachable | every request has failed for [`UNREACHABLE_EVENT`] (1 h): short outages (a VictoriaMetrics update, a router restart) make no event | warning | after it was reachable again |
//! | Reachable again | the first request that succeeds after that event: "Solved:", with how long it lasted and how many samples are now being sent | info (an all-clear) | — |
//! | Buffer filling | the buffer holds [`FULL_WARN`] (80 %) of its limit | warning | after VictoriaMetrics was reachable again and the buffer fell below [`FULL_RESET`] (50 %) |
//! | Samples dropped | the dropped count grew: the buffer is full and the oldest samples go | alarm (data lost for good) | likewise |
//!
//! **Once per outage, not per dip.** The buffer's size also falls while
//! VictoriaMetrics is still away: each time waiting samples are
//! compressed into a block (an hour's text shrinks about 100×). Re-arming
//! on the size alone repeated both events again and again in one outage
//! (the soak test of 21 Dec 2026, simulator at full speed); so they
//! re-arm only when the push works again.
//!
//! Pure: [`Watch::update`] gets the push's [`Health`] each second and
//! returns what to log; the daemon writes it into the event log
//! (`main.rs`). Nothing here sends or reads anything.

use std::time::Duration;

use costos_web::events::Level;

use crate::metrics::Health;
use crate::webview::{COMPRESSED_PER_DAY, human};

/// How long every request must have failed before it is an event.
pub const UNREACHABLE_EVENT: Duration = Duration::from_secs(3600);

/// The buffer's share of its limit that makes the "filling" warning.
pub const FULL_WARN: f64 = 0.8;

/// Below this share, with VictoriaMetrics reachable again, the "filling"
/// and "dropped" events may come again.
pub const FULL_RESET: f64 = 0.5;

/// What has been reported, so each event comes once per episode.
#[derive(Debug, Default)]
pub struct Watch {
    /// The "unreachable" event was logged and not yet solved; with how
    /// long it had failed at the last look (for the "Solved" line).
    unreachable: Option<Duration>,
    /// The "filling" event was logged.
    filling: bool,
    /// The "dropped" event was logged.
    dropping: bool,
    /// The dropped count at the last look; `None` before the first, so a
    /// count restored from before the start is no news.
    dropped_seen: Option<u64>,
}

impl Watch {
    /// Looks at the push's health once a second; the events to log.
    pub fn update(&mut self, h: &Health) -> Vec<(Level, String)> {
        let mut out = Vec::new();
        #[allow(clippy::cast_precision_loss)] // bytes, shown as MB and %
        let (share, mb, max_mb, room_days) = (
            if h.max_bytes == 0 {
                0.0
            } else {
                h.bytes as f64 / h.max_bytes as f64
            },
            h.bytes as f64 / (1024.0 * 1024.0),
            h.max_bytes as f64 / (1024.0 * 1024.0),
            h.max_bytes.saturating_sub(h.bytes) as f64 / COMPRESSED_PER_DAY,
        );
        let why = h
            .last_error
            .as_ref()
            .map_or_else(String::new, |e| format!(" ({e})"));

        // Unreachable, and reachable again.
        match (h.failing_for, self.unreachable) {
            (Some(d), None) if d >= UNREACHABLE_EVENT => {
                out.push((
                    Level::Warning,
                    format!(
                        "VictoriaMetrics unreachable for {}{why}: {} samples wait in memory \
                         ({mb:.1} MB of {max_mb:.0} MB, room for about {room_days:.0} more days); \
                         nothing is lost until the buffer is full. Check the metrics address \
                         (Settings -> Installation) and that VictoriaMetrics runs",
                        human(d),
                        h.waiting
                    ),
                ));
                self.unreachable = Some(d);
            }
            (Some(d), Some(_)) => self.unreachable = Some(d),
            (None, Some(d)) => {
                out.push((
                    Level::Info,
                    format!(
                        "Solved: VictoriaMetrics reachable again after about {}; the {} waiting \
                         samples are being sent",
                        human(d),
                        h.waiting
                    ),
                ));
                self.unreachable = None;
            }
            _ => {}
        }

        // The buffer filling up.
        if share >= FULL_WARN && !self.filling {
            out.push((
                Level::Warning,
                format!(
                    "The metrics buffer is {:.0} % full ({mb:.0} MB of {max_mb:.0} MB, room for \
                     about {room_days:.1} more days); when it is full the oldest samples are \
                     dropped. Make VictoriaMetrics reachable{why}, or raise the buffer on \
                     Settings -> Installation",
                    share * 100.0
                ),
            ));
            self.filling = true;
        }

        // Samples dropped: lost for good.
        let grew = self.dropped_seen.is_some_and(|seen| h.dropped > seen);
        if grew && !self.dropping {
            out.push((
                Level::Alarm,
                format!(
                    "Metrics samples are being dropped: the buffer is full ({max_mb:.0} MB), the \
                     oldest go first and are lost for good ({} so far){why}",
                    h.dropped
                ),
            ));
            self.dropping = true;
        }
        self.dropped_seen = Some(h.dropped);

        if share < FULL_RESET && h.failing_for.is_none() {
            self.filling = false;
            self.dropping = false;
        }
        out
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use super::*;

    const MB: usize = 1024 * 1024;

    fn health(failing_min: Option<u64>, bytes_mb: usize, dropped: u64) -> Health {
        Health {
            failing_for: failing_min.map(|m| Duration::from_secs(m * 60)),
            waiting: 1000,
            held: 0,
            bytes: bytes_mb * MB,
            max_bytes: 512 * MB,
            last_error: failing_min.map(|_| "connection refused".to_owned()),
            dropped,
        }
    }

    /// A short outage is no event; an hour is one warning, logged once;
    /// coming back is one "Solved:" line with the length.
    #[test]
    fn unreachable_and_back() {
        let mut w = Watch::default();
        assert!(w.update(&health(None, 1, 0)).is_empty());
        assert!(
            w.update(&health(Some(30), 1, 0)).is_empty(),
            "30 min: no event"
        );
        let e = w.update(&health(Some(60), 1, 0));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].0, Level::Warning);
        assert!(
            e[0].1
                .contains("unreachable for 1 h 0 min (connection refused)"),
            "{}",
            e[0].1
        );
        assert!(e[0].1.contains("room for about"), "{}", e[0].1);
        assert!(
            w.update(&health(Some(300), 1, 0)).is_empty(),
            "once per outage"
        );
        let e = w.update(&health(None, 1, 0));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].0, Level::Info);
        assert!(
            e[0].1
                .starts_with("Solved: VictoriaMetrics reachable again after about 5 h 0 min"),
            "{}",
            e[0].1
        );
        // A second outage is a new event.
        assert!(w.update(&health(Some(61), 1, 0)).len() == 1);
    }

    /// Back within the hour: no "Solved" either (nothing was reported).
    #[test]
    fn short_outage_is_silent() {
        let mut w = Watch::default();
        assert!(w.update(&health(Some(59), 1, 0)).is_empty());
        assert!(w.update(&health(None, 1, 0)).is_empty());
    }

    /// 80 % full warns once; dropping is an alarm once; both may come
    /// again only after VictoriaMetrics was back and the buffer below
    /// half, not when compression shrinks it during the outage.
    #[test]
    fn filling_and_dropping() {
        let mut w = Watch::default();
        // A dropped count restored from before the start is no news.
        assert!(w.update(&health(None, 100, 7)).is_empty());
        let e = w.update(&health(None, 410, 7));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].0, Level::Warning);
        assert!(
            e[0].1
                .starts_with("The metrics buffer is 80 % full (410 MB of 512 MB"),
            "{}",
            e[0].1
        );
        assert!(w.update(&health(None, 500, 7)).is_empty(), "once");
        let e = w.update(&health(None, 512, 9));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].0, Level::Alarm);
        assert!(e[0].1.contains("lost for good (9 so far)"), "{}", e[0].1);
        assert!(w.update(&health(None, 512, 50)).is_empty(), "once");
        // Still unreachable, compressed down below half and up again:
        // the same outage, no new events.
        // (The first look at two hours of failing is the "unreachable"
        // warning, nothing else.)
        let e = w.update(&health(Some(120), 100, 50));
        assert_eq!(e.len(), 1);
        assert!(e[0].1.starts_with("VictoriaMetrics unreachable"), "{e:?}");
        assert!(w.update(&health(Some(121), 420, 60)).is_empty());
        // Reachable again and sent away: below half, then a new outage
        // that fills it warns again.
        let _ = w.update(&health(None, 200, 60));
        assert_eq!(w.update(&health(None, 420, 60)).len(), 1);
    }
}
