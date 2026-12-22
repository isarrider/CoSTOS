//! Hot-water draws, from S9 (cold water in) and S10 (hot water out)
//! (ARCHITECTURE 10.2 SW14, installation.md).
//!
//! The store heats domestic hot water in a stainless corrugated coil;
//! S9 sits on the cold-water pipe and S10 on the hot-water pipe, both
//! close to the coil's connections at the store top. Between draws both
//! pipes drift towards the room (and the store's own warmth); when water
//! is drawn, cold mains water flows past S9 and hot water from the coil
//! past S10, so within seconds:
//!
//! | Signal | Start of a draw | End of a draw |
//! |---|---|---|
//! | S9 cold water in | falls by ≥ `start_k` within `window_s` | climbs `end_k` above its lowest value during the draw (the pipe warms again) |
//! | S10 hot water out | rises by ≥ `start_k` within `window_s` | falls `end_k` below its highest value during the draw (the pipe cools again) |
//!
//! Either sensor alone is enough; with both, whichever shows the start or
//! the end first decides. The end is only seen once the pipes relax, so
//! a draw's duration comes out somewhat long (by the time the pipe needs
//! to move `end_k`): good for counting draws and their times of day,
//! rough for their length.
//!
//! **The thresholds are first guesses** (1 K in 10 s to start, 1 K back to
//! end): there are no S9/S10 recordings yet. A slow change such as the
//! store heating up (a few K per hour) stays far below them; DS18B20
//! steps (0.0625 K) and the reader's noise as well. Tune them with the
//! first weeks of data (`DrawConfig`).
//!
//! Nothing here feeds back into the control.

use std::collections::VecDeque;

/// Thresholds of the detector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawConfig {
    /// The start looks back this many seconds.
    pub window_s: usize,
    /// Rise of S10 or fall of S9 within the window that starts a draw, K.
    pub start_k: f32,
    /// How far a pipe has to move back to end the draw, K.
    pub end_k: f32,
    /// A draw that has lasted this long ends anyway (a stuck detector
    /// shouldn't count all day).
    pub max_s: u32,
}

impl Default for DrawConfig {
    fn default() -> Self {
        Self {
            window_s: 10,
            start_k: 1.0,
            end_k: 1.0,
            max_s: 3 * 3600,
        }
    }
}

/// A finished draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    /// Local time of day of the start, s.
    pub start_tod: u32,
    /// Duration until the end was seen, s (somewhat long, module docs).
    pub seconds: u32,
    /// Lowest S9 during the draw (≈ the mains water temperature).
    pub s9_min: Option<f32>,
    /// Highest S10 during the draw (≈ the hot water's temperature).
    pub s10_max: Option<f32>,
}

/// A draw in progress.
#[derive(Clone, Copy, Debug)]
struct Active {
    start_tod: u32,
    seconds: u32,
    s9_min: Option<f32>,
    s10_max: Option<f32>,
}

/// The detector: fed once per control second.
#[derive(Debug)]
pub struct DrawDetector {
    cfg: DrawConfig,
    /// The last `window_s + 1` seconds of S9 and S10 (`None` = no valid
    /// value that second).
    s9: VecDeque<Option<f32>>,
    s10: VecDeque<Option<f32>>,
    active: Option<Active>,
    /// Whether S9 or S10 has ever had a value (else no series at all).
    seen: bool,
    /// The highest date seen (UTC days since 1970, `Tick::date`): a new
    /// day starts only when the date goes above it, so a clock stepped
    /// back (NTP, a wrong start time corrected) never resets "today".
    max_date: Option<u32>,
    draws_today: u32,
    seconds_today: u64,
}

/// Keeps the newest `n` values.
fn push(q: &mut VecDeque<Option<f32>>, v: Option<f32>, n: usize) {
    q.push_back(v);
    while q.len() > n {
        q.pop_front();
    }
}

/// How much the newest value is above the lowest valid one before it.
fn rise(q: &VecDeque<Option<f32>>) -> Option<f32> {
    let now = (*q.back()?)?;
    let low = q.iter().rev().skip(1).flatten().copied().reduce(f32::min)?;
    Some(now - low)
}

/// How much the newest value is below the highest valid one before it.
fn fall(q: &VecDeque<Option<f32>>) -> Option<f32> {
    let now = (*q.back()?)?;
    let high = q.iter().rev().skip(1).flatten().copied().reduce(f32::max)?;
    Some(high - now)
}

impl DrawDetector {
    /// A detector with these thresholds.
    #[must_use]
    pub fn new(cfg: DrawConfig) -> Self {
        Self {
            cfg,
            s9: VecDeque::with_capacity(cfg.window_s.saturating_add(1)),
            s10: VecDeque::with_capacity(cfg.window_s.saturating_add(1)),
            active: None,
            seen: false,
            max_date: None,
            draws_today: 0,
            seconds_today: 0,
        }
    }

    /// One control second: UTC date and time of day, and the valid S9/S10 values
    /// (`None` for not configured or faulty). Returns the draw that ended
    /// this second, if one did.
    pub fn observe(
        &mut self,
        date: u32,
        tod: u32,
        s9: Option<f32>,
        s10: Option<f32>,
    ) -> Option<Draw> {
        // A new day: the date went above the highest seen. Not "the time
        // of day went backwards": a clock stepped back by a few seconds
        // looked like midnight that way (and so did the October change in
        // local time, before CoSTOS used UTC).
        if self.max_date.is_some_and(|m| date > m) {
            self.draws_today = 0;
            self.seconds_today = 0;
        }
        self.max_date = Some(self.max_date.map_or(date, |m| m.max(date)));
        self.seen |= s9.is_some() || s10.is_some();
        let n = self.cfg.window_s.saturating_add(1);
        push(&mut self.s9, s9, n);
        push(&mut self.s10, s10, n);

        let Some(mut a) = self.active else {
            let started = rise(&self.s10).is_some_and(|r| r >= self.cfg.start_k)
                || fall(&self.s9).is_some_and(|f| f >= self.cfg.start_k);
            if started {
                self.active = Some(Active {
                    start_tod: tod,
                    seconds: 0,
                    s9_min: s9,
                    s10_max: s10,
                });
            }
            return None;
        };

        a.seconds = a.seconds.saturating_add(1);
        self.seconds_today = self.seconds_today.saturating_add(1);
        a.s9_min = match (a.s9_min, s9) {
            (Some(m), Some(v)) => Some(m.min(v)),
            (m, v) => m.or(v),
        };
        a.s10_max = match (a.s10_max, s10) {
            (Some(m), Some(v)) => Some(m.max(v)),
            (m, v) => m.or(v),
        };
        let s9_back = matches!((s9, a.s9_min), (Some(v), Some(m)) if v >= m + self.cfg.end_k);
        let s10_back = matches!((s10, a.s10_max), (Some(v), Some(m)) if v <= m - self.cfg.end_k);
        let blind = s9.is_none() && s10.is_none();
        if s9_back || s10_back || blind || a.seconds >= self.cfg.max_s {
            self.active = None;
            self.draws_today = self.draws_today.saturating_add(1);
            return Some(Draw {
                start_tod: a.start_tod,
                seconds: a.seconds,
                s9_min: a.s9_min,
                s10_max: a.s10_max,
            });
        }
        self.active = Some(a);
        None
    }

    /// Whether a draw is in progress.
    #[must_use]
    pub const fn active(&self) -> bool {
        self.active.is_some()
    }

    /// Draws finished today and minutes drawn today (the running one
    /// included); `None` while neither S9 nor S10 has had a value.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn today(&self) -> Option<(u32, f64)> {
        self.seen
            .then(|| (self.draws_today, self.seconds_today as f64 / 60.0))
    }

    /// Metric series: `hot_water_draw` (0/1), `hot_water_draws_today`,
    /// `hot_water_draw_minutes_today`; none without S9/S10.
    #[must_use]
    pub fn series(&self) -> Vec<(&'static str, f64)> {
        self.today().map_or_else(Vec::new, |(n, min)| {
            vec![
                ("hot_water_draw", if self.active() { 1.0 } else { 0.0 }),
                ("hot_water_draws_today", f64::from(n)),
                ("hot_water_draw_minutes_today", min),
            ]
        })
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;

    /// A DS18B20 reading: rounded to 1/16 K.
    fn ds(x: f32) -> f32 {
        (x * 16.0).round() / 16.0
    }

    /// First-order approach of a pipe sensor to `target` with time
    /// constant `tau` s.
    fn approach(from: f32, target: f32, t: f32, tau: f32) -> f32 {
        target + (from - target) * (-t / tau).exp()
    }

    /// One morning: resting pipes, a 3-minute shower at 07:00 (S9 → 11 °C,
    /// S10 → 50 °C, τ 15 s), then relaxing (τ 300 s).
    fn shower(det: &mut DrawDetector, s9_on: bool, s10_on: bool) -> Vec<Draw> {
        let start = 7 * 3600;
        let (rest9, rest10) = (19.0_f32, 26.0_f32);
        let mut out = Vec::new();
        let (mut v9, mut v10) = (rest9, rest10);
        for k in 0..1800_u32 {
            let t = k as f32;
            if (60..240).contains(&k) {
                let d = t - 60.0;
                v9 = approach(rest9, 11.0, d, 15.0);
                v10 = approach(rest10, 50.0, d, 15.0);
            } else if k >= 240 {
                let d = t - 240.0;
                let (e9, e10) = (
                    approach(rest9, 11.0, 180.0, 15.0),
                    approach(rest10, 50.0, 180.0, 15.0),
                );
                v9 = approach(e9, rest9, d, 300.0);
                v10 = approach(e10, rest10, d, 300.0);
            }
            let s9 = s9_on.then(|| ds(v9));
            let s10 = s10_on.then(|| ds(v10));
            out.extend(det.observe(0, start - 60 + k, s9, s10));
        }
        out
    }

    #[test]
    fn a_shower_is_one_draw() {
        for (s9, s10) in [(true, true), (true, false), (false, true)] {
            let mut det = DrawDetector::new(DrawConfig::default());
            let d = shower(&mut det, s9, s10);
            assert_eq!(d.len(), 1, "S9 {s9}, S10 {s10}: {d:?}");
            let d = d[0];
            // Seen within a few seconds of 07:00.
            assert!(
                d.start_tod >= 7 * 3600 && d.start_tod <= 7 * 3600 + 5,
                "{d:?}"
            );
            // 180 s of flow; the end shows a little later (relaxation).
            assert!(d.seconds >= 180 && d.seconds <= 240, "{d:?}");
            if s9 {
                assert!(d.s9_min.unwrap() < 11.5);
            }
            if s10 {
                assert!(d.s10_max.unwrap() > 49.5);
            }
            let (n, min) = det.today().unwrap();
            assert_eq!(n, 1);
            assert!((3.0..=4.0).contains(&min), "{min}");
            assert!(!det.active());
        }
    }

    /// Slow changes and DS18B20 steps never start a draw.
    #[test]
    fn slow_drift_is_no_draw() {
        let mut det = DrawDetector::new(DrawConfig::default());
        // The store heats the hot-water pipe by 5 K an hour, the cold pipe
        // follows the room by 2 K an hour, plus ±0.1 K noise.
        for k in 0..7200_u32 {
            let t = k as f32;
            let wiggle = if k % 7 == 0 { 0.1 } else { -0.05 };
            let s10 = ds(30.0 + 5.0 * t / 3600.0 + wiggle);
            let s9 = ds(18.0 - 2.0 * t / 3600.0 - wiggle);
            assert_eq!(det.observe(0, k, Some(s9), Some(s10)), None);
            assert!(!det.active(), "second {k}");
        }
        assert_eq!(det.today(), Some((0, 0.0)));
    }

    /// Without S9 and S10 there are no series; a new day resets the counts.
    #[test]
    fn series_and_new_day() {
        let mut det = DrawDetector::new(DrawConfig::default());
        det.observe(0, 100, None, None);
        assert!(det.series().is_empty());
        let d = shower(&mut det, true, true);
        assert_eq!(d.len(), 1);
        let s = det.series();
        assert!(s.contains(&("hot_water_draws_today", 1.0)));
        assert!(s.contains(&("hot_water_draw", 0.0)));
        // The next date (midnight UTC): a new day.
        det.observe(1, 5, Some(19.0), Some(26.0));
        assert_eq!(det.today(), Some((0, 0.0)));
    }

    /// A clock stepped back never starts a new day: not an hour back on
    /// the same date (the time of day going backwards used to count as
    /// midnight), not even back over midnight to yesterday and forward
    /// again. Only a date above the highest seen does.
    #[test]
    fn clock_steps_back_keep_today() {
        let mut det = DrawDetector::new(DrawConfig::default());
        det.observe(10, 50_000, None, None);
        assert_eq!(shower(&mut det, true, true).len(), 1);
        assert_eq!(det.today().map(|t| t.0), Some(1));
        // An hour back on the same date.
        det.observe(10, 46_400, Some(19.0), Some(26.0));
        assert_eq!(det.today().map(|t| t.0), Some(1), "same day");
        // Back to yesterday, then today again.
        det.observe(9, 86_000, Some(19.0), Some(26.0));
        det.observe(10, 100, Some(19.0), Some(26.0));
        assert_eq!(det.today().map(|t| t.0), Some(1), "still the same day");
        // Tomorrow.
        det.observe(11, 0, Some(19.0), Some(26.0));
        assert_eq!(det.today(), Some((0, 0.0)), "a new day");
    }

    /// Both sensors failing mid-draw ends it rather than counting on.
    #[test]
    fn blind_ends_a_draw() {
        let mut det = DrawDetector::new(DrawConfig::default());
        for k in 0..20 {
            det.observe(0, k, Some(19.0), Some(26.0));
        }
        det.observe(0, 20, Some(15.0), Some(30.0));
        assert!(det.active());
        let d = det.observe(0, 21, None, None).unwrap();
        assert_eq!(d.seconds, 1);
        assert!(!det.active());
    }
}
