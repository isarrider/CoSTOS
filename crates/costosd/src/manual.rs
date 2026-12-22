//! Manual mode (ARCHITECTURE 7.1): a user runs the pump by hand, or holds
//! it off, for a while.
//!
//! The request comes from Settings → Manual mode as a file in the state
//! directory (`costos_web::doc::take_manual`, like the acknowledgement);
//! the control loop takes it every second, before the step. The duty then
//! goes into the cycle as `CycleState::with_manual`, which puts it in
//! place of the control's request **in front of the safety supervisor**:
//! the emergency limits, a sensor fault and the minimum off time still
//! stop the pump, and the inhibit and the HAT's trip still hold it off.
//!
//! What keeps it from being forgotten:
//!
//! | Rule | Why |
//! |---|---|
//! | Always a duration, 1 min … 12 h (`MANUAL_MAX_MINUTES`) | a pump held off by hand on a sunny day lets the collector stagnate; one left on all night cools the store |
//! | Ends by itself, with an event | the event log and a mail (if mails are on for the pump) say so |
//! | Not saved: a restart is automatic | a power cut never leaves the system in a manual state nobody remembers |
//! | Only where CoSTOS drives the pump | in shadow mode the BX drives it; a manual duty would only spoil the comparison |
//! | A banner on the overview, the duty on MQTT and in the metrics | nobody mistakes a manual pump for the control's decision |
//!
//! Times are wall-clock (`Instant`), also in an accelerated simulator.

use std::time::{Duration, Instant};

use costos_core::Duty;
use costos_web::doc::ManualRequest;
use costos_web::events::Level;

/// Manual mode while it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Active {
    duty: Duty,
    /// When it ends by itself.
    until: Instant,
    /// The same as Unix milliseconds (UTC), for the page: the browser
    /// shows it in the display zone.
    until_ms: i64,
    /// The length asked for, minutes (for the events).
    minutes: u32,
    /// Who set it.
    by: String,
}

/// Manual mode: automatic, or a duty until a time.
#[derive(Debug, Default)]
pub struct Manual {
    active: Option<Active>,
}

/// The duty in words, for events and the log.
fn words(d: Duty) -> String {
    match d.percent() {
        0 => "pump held off".into(),
        100 => "pump at full speed".into(),
        p => format!("pump at {p} %"),
    }
}

impl Manual {
    /// Takes a request (`Ok`: checked by `take_manual`; `Err`: an
    /// unreadable file). `drives`: CoSTOS drives the pump in this mode.
    /// `now_ms`: the wall clock, Unix milliseconds (for the page's "until").
    /// Returns the event to log, if any. The events name durations, not
    /// clock times: an event's text is kept for good, and a clock time in
    /// it would be in one fixed zone (the page shows "until" in the
    /// reader's zone instead).
    pub fn take(
        &mut self,
        req: Result<ManualRequest, String>,
        now: Instant,
        now_ms: i64,
        drives: bool,
    ) -> Option<(Level, String)> {
        let r = match req {
            Ok(r) => r,
            Err(e) => return Some((Level::Warning, format!("Manual mode request ignored: {e}"))),
        };
        let Some(p) = r.percent else {
            // Back to automatic.
            return self.active.take().map(|a| {
                let left = a
                    .until
                    .saturating_duration_since(now)
                    .as_secs()
                    .div_ceil(60);
                (
                    Level::Info,
                    format!(
                        "Manual mode ended by {} ({}, {left} of {} min left): automatic again",
                        r.user,
                        words(a.duty),
                        a.minutes
                    ),
                )
            });
        };
        if !drives {
            return Some((
                Level::Warning,
                format!(
                    "Manual mode request by {} ignored: in shadow mode the BX drives the pump",
                    r.user
                ),
            ));
        }
        // `take_manual` checked both; again here, as this is what the
        // pump gets (a bad value is refused, never clamped).
        let (Some(duty), true) = (
            Duty::new(p),
            (1..=costos_web::doc::MANUAL_MAX_MINUTES).contains(&r.minutes),
        ) else {
            return Some((
                Level::Warning,
                format!("Manual mode request by {} ignored: out of range", r.user),
            ));
        };
        let length = Duration::from_secs(u64::from(r.minutes).saturating_mul(60));
        let a = Active {
            duty,
            until: now.checked_add(length).unwrap_or(now),
            until_ms: now_ms.saturating_add(i64::from(r.minutes).saturating_mul(60_000)),
            minutes: r.minutes,
            by: r.user,
        };
        let text = format!(
            "Manual mode by {}: {} for {} min; the safety supervisor still applies",
            a.by,
            words(a.duty),
            r.minutes
        );
        self.active = Some(a);
        Some((Level::Warning, text))
    }

    /// Ends manual mode when its time is up; the event, if it ended.
    pub fn tick(&mut self, now: Instant) -> Option<(Level, String)> {
        let a = self.active.as_ref()?;
        if now < a.until {
            return None;
        }
        let a = self.active.take()?;
        Some((
            Level::Info,
            format!(
                "Manual mode ({}, set by {}) ended after its {} min: automatic again",
                words(a.duty),
                a.by,
                a.minutes
            ),
        ))
    }

    /// The duty for the cycle (`CycleState::with_manual`); `None`:
    /// automatic.
    #[must_use]
    pub fn duty(&self) -> Option<Duty> {
        self.active.as_ref().map(|a| a.duty)
    }

    /// For the web page and MQTT.
    #[must_use]
    pub fn view(&self, now: Instant) -> Option<costos_web::snapshot::Manual> {
        self.active.as_ref().map(|a| costos_web::snapshot::Manual {
            percent: a.duty.percent(),
            until_ms: a.until_ms,
            remaining_s: a.until.saturating_duration_since(now).as_secs(),
            by: a.by.clone(),
        })
    }

    /// Metrics: `manual_active` 0/1, `manual_percent` (−1 when automatic,
    /// so a graph never mistakes automatic for "held off").
    #[must_use]
    pub fn series(&self) -> [(&'static str, f64); 2] {
        match &self.active {
            Some(a) => [
                ("manual_active", 1.0),
                ("manual_percent", f64::from(a.duty.percent())),
            ],
            None => [("manual_active", 0.0), ("manual_percent", -1.0)],
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn req(percent: Option<u8>, minutes: u32) -> Result<ManualRequest, String> {
        Ok(ManualRequest {
            percent,
            minutes,
            user: "alex".into(),
        })
    }

    /// The wall clock in the tests: 2026-12-22 00:00 UTC.
    const T0_MS: i64 = 1_797_897_600_000;

    #[test]
    fn on_for_a_while_then_automatic_by_itself() {
        let t0 = Instant::now();
        let mut m = Manual::default();
        assert_eq!(m.duty(), None);
        assert_eq!(
            m.series(),
            [("manual_active", 0.0), ("manual_percent", -1.0)]
        );
        let (lvl, text) = m.take(req(Some(40), 30), t0, T0_MS, true).unwrap();
        assert_eq!(lvl, Level::Warning);
        assert!(
            text.contains("alex: pump at 40 % for 30 min; the safety supervisor"),
            "{text}"
        );
        assert_eq!(m.duty(), Duty::new(40));
        let v = m.view(t0 + Duration::from_secs(60)).unwrap();
        assert_eq!(
            (v.percent, v.remaining_s, v.until_ms),
            (40, 29 * 60, T0_MS + 30 * 60_000)
        );
        assert_eq!(m.series()[1], ("manual_percent", 40.0));
        assert_eq!(m.tick(t0 + Duration::from_secs(29 * 60)), None);
        let (_, text) = m.tick(t0 + Duration::from_secs(30 * 60)).unwrap();
        assert!(
            text.contains("ended after its 30 min: automatic again"),
            "{text}"
        );
        assert_eq!(m.duty(), None);
        assert_eq!(m.tick(t0 + Duration::from_secs(31 * 60)), None, "once");
    }

    #[test]
    fn back_to_automatic_by_hand() {
        let t0 = Instant::now();
        let mut m = Manual::default();
        assert_eq!(
            m.take(req(None, 0), t0, T0_MS, true),
            None,
            "already automatic"
        );
        m.take(req(Some(0), 60), t0, T0_MS, true);
        assert_eq!(m.duty(), Some(Duty::OFF));
        let (_, text) = m.take(req(None, 0), t0, T0_MS, true).unwrap();
        assert!(
            text.contains("ended by alex (pump held off, 60 of 60 min left)"),
            "{text}"
        );
        assert_eq!(m.duty(), None);
    }

    #[test]
    fn refused_in_shadow_mode_and_out_of_range() {
        let t0 = Instant::now();
        let mut m = Manual::default();
        let (lvl, text) = m.take(req(Some(100), 10), t0, T0_MS, false).unwrap();
        assert_eq!(lvl, Level::Warning);
        assert!(text.contains("shadow mode"));
        assert_eq!(m.duty(), None);
        for (p, min) in [(Some(101), 10), (Some(50), 0), (Some(50), 721)] {
            assert!(m.take(req(p, min), t0, T0_MS, true).is_some());
            assert_eq!(m.duty(), None, "{p:?} {min}");
        }
        assert!(m.take(Err("bad json".into()), t0, T0_MS, true).is_some());
        assert_eq!(m.duty(), None);
    }

    #[test]
    fn a_new_request_replaces_the_running_one() {
        let t0 = Instant::now();
        let mut m = Manual::default();
        m.take(req(Some(100), 10), t0, T0_MS, true);
        m.take(req(Some(30), 120), t0, T0_MS, true);
        assert_eq!(m.duty(), Duty::new(30));
        assert_eq!(
            m.tick(t0 + Duration::from_secs(11 * 60)),
            None,
            "the new length counts"
        );
    }
}
