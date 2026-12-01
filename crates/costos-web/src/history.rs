//! CoSTOS's own short-term history, in memory (ARCHITECTURE 7.1).
//!
//! **Why.** VictoriaMetrics is the long-term store, but it is a separate
//! service: when it is down, not set up, or the network is gone, the web
//! interface should still answer "what happened this afternoon?". So the
//! daemon keeps the last `--history HOURS` of every control second here,
//! independent of the metrics push.
//!
//! **What.** One [`Sample`] per control second, the values a chart needs:
//! S1–S8, the pump speed (commanded and requested), ΔT, the heat output,
//! a few state numbers and, in shadow mode, the BX's speed. A sample is
//! 64 bytes, so a day is about 5.5 MB (table below). Nothing is written to
//! disk: after a restart the history starts empty (VictoriaMetrics keeps
//! the long view; the SD card is spared).
//!
//! | `--history` | Samples | Memory |
//! |---|---|---|
//! | 0 | — | off |
//! | 6 h | 21 600 | ≈ 1.4 MB |
//! | 24 h (default) | 86 400 | ≈ 5.5 MB |
//! | 7 days | 604 800 | ≈ 39 MB |
//! | 31 days (largest) | 2 678 400 | ≈ 171 MB |
//!
//! **How it is read.** [`History::query`] picks the window (the last
//! `seconds`, or `from`…`to`) and averages it down to at most `points`
//! buckets, so a 24 h chart is 720 points, not 86 400. Temperatures, speeds
//! and power are bucket means; the state numbers take the bucket's last
//! value; "alarm" and "inhibit" are true if they were true at any second
//! of the bucket, so a short alarm never averages away. The result is
//! columnar JSON (one array per series), which charts use directly.
//!
//! **Concurrency.** The control loop pushes once a second under a write
//! lock held for a few nanoseconds; a query holds the read lock while it
//! averages (a millisecond or two for a full day). The loop never waits
//! for a browser: at worst one push waits for one query.

use std::collections::VecDeque;

use serde::Serialize;

/// The largest history: 31 days of seconds.
pub const MAX_SECONDS: u64 = 31 * 86_400;

/// Bucket lengths a query rounds up to, seconds: 1 s … 1 day.
const NICE_STEPS: [i64; 17] = [
    1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 10_800, 21_600, 86_400,
];

/// Most points a query may ask for.
pub const MAX_POINTS: usize = 5_000;

/// One control second. Missing temperatures are NaN (cheaper than
/// `Option<f32>`, which would double the size), and become `null` in JSON.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// Unix time, ms (the simulator: its own time line, as in the metrics).
    pub t_ms: i64,
    /// S1 … S8, °C; NaN = no valid value or not configured.
    pub temps: [f32; 8],
    /// Commanded pump speed, %.
    pub speed: u8,
    /// Speed the control asked for before the supervisor, %.
    pub requested: u8,
    /// `costos_delta_t_status` as a number (0 idle … 7 sensor fault).
    pub delta_t_status: u8,
    /// BX's speed in shadow mode, %; 255 = none.
    pub bx_speed: u8,
    /// ΔT used by the control, K; NaN = none.
    pub delta_t: f32,
    /// Heat output, W; NaN = pump off or no flow/return.
    pub heat_w: f32,
    /// Any alarm active.
    pub alarm: bool,
    /// Pump inhibited.
    pub inhibit: bool,
    /// Any supervisor intervention active.
    pub intervention: bool,
}

impl Sample {
    /// An empty sample at `t_ms` (all temperatures missing, pump off).
    #[must_use]
    pub const fn empty(t_ms: i64) -> Self {
        Self {
            t_ms,
            temps: [f32::NAN; 8],
            speed: 0,
            requested: 0,
            delta_t_status: 0,
            bx_speed: u8::MAX,
            delta_t: f32::NAN,
            heat_w: f32::NAN,
            alarm: false,
            inhibit: false,
            intervention: false,
        }
    }

    /// The chart values of a [`crate::Snapshot`], at `t_ms`.
    #[must_use]
    pub fn from_snapshot(s: &crate::Snapshot, t_ms: i64) -> Self {
        let mut temps = [f32::NAN; 8];
        for (slot, sensor) in temps.iter_mut().zip(s.sensors.iter().chain(s.extra.iter())) {
            *slot = sensor.celsius.unwrap_or(f32::NAN);
        }
        Self {
            t_ms,
            temps,
            speed: s.pump.percent,
            requested: s.pump.requested_percent,
            delta_t_status: status_number(&s.control.delta_t_status),
            bx_speed: s
                .shadow
                .as_ref()
                .and_then(|sh| sh.bx_percent)
                .unwrap_or(u8::MAX),
            delta_t: s.control.delta_t.unwrap_or(f32::NAN),
            heat_w: s.pump.heat_w.unwrap_or(f32::NAN),
            alarm: !s.alarms.is_empty(),
            inhibit: s.inhibit,
            intervention: !s.interventions.is_empty(),
        }
    }
}

/// The ΔT state names of the snapshot as the numbers used in the metrics
/// (`costos_delta_t_status`); an unknown name is 0.
fn status_number(name: &str) -> u8 {
    match name {
        "Started" => 1,
        "Running" => 2,
        "HeldByFlowReturn" => 3,
        "HeldByMinRun" => 4,
        "Stopped" => 5,
        "BelowCollectorMin" => 6,
        // `SensorFault(Open)` and the like.
        n if n.starts_with("SensorFault") => 7,
        _ => 0,
    }
}

/// The ring buffer.
#[derive(Debug)]
pub struct History {
    samples: VecDeque<Sample>,
    capacity: usize,
}

/// What a query returns: one array per series, all the same length.
/// `null` where a bucket had no valid value.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Series {
    /// Seconds covered by one point.
    pub step_seconds: u64,
    /// Bucket start, Unix ms.
    pub t: Vec<i64>,
    /// S1 … S8 (index 0 = S1), °C, bucket means.
    pub temps: [Vec<Option<f32>>; 8],
    /// Commanded speed, %, bucket mean.
    pub speed: Vec<f32>,
    /// Requested speed, %, bucket mean.
    pub requested: Vec<f32>,
    /// BX speed, %, bucket mean; `null` without shadow data.
    pub bx_speed: Vec<Option<f32>>,
    /// ΔT, K, bucket mean.
    pub delta_t: Vec<Option<f32>>,
    /// Heat output, W, bucket mean over the seconds that had a value
    /// (pump off counts as 0 W, not as missing).
    pub heat_w: Vec<f32>,
    /// ΔT state at the bucket's last second.
    pub delta_t_status: Vec<u8>,
    /// An alarm at any second of the bucket.
    pub alarm: Vec<bool>,
    /// Inhibited at any second of the bucket.
    pub inhibit: Vec<bool>,
    /// A supervisor intervention at any second of the bucket.
    pub intervention: Vec<bool>,
}

/// Which part of the history to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    /// From (inclusive), Unix ms; `None` = the oldest sample.
    pub from_ms: Option<i64>,
    /// To (inclusive), Unix ms; `None` = the newest sample.
    pub to_ms: Option<i64>,
    /// At most this many points (1 … [`MAX_POINTS`]).
    pub points: usize,
}

/// Running mean of an `f32` that skips NaN.
#[derive(Clone, Copy, Default)]
struct Mean {
    sum: f64,
    n: u32,
}

impl Mean {
    fn add(&mut self, v: f32) {
        if !v.is_nan() {
            self.sum += f64::from(v);
            self.n = self.n.saturating_add(1);
        }
    }

    #[allow(clippy::cast_possible_truncation)] // a mean of f32 values fits f32
    fn get(self) -> Option<f32> {
        (self.n > 0).then(|| (self.sum / f64::from(self.n)) as f32)
    }
}

impl History {
    /// A history of `seconds` samples (capped at [`MAX_SECONDS`]); 0 keeps
    /// nothing. Memory is taken as it fills, not up front.
    #[must_use]
    pub fn new(seconds: u64) -> Self {
        let capacity = usize::try_from(seconds.min(MAX_SECONDS)).unwrap_or(usize::MAX);
        Self {
            samples: VecDeque::new(),
            capacity,
        }
    }

    /// Samples kept at most.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Samples kept now.
    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Time of the newest sample, Unix ms.
    #[must_use]
    pub fn newest_ms(&self) -> Option<i64> {
        self.samples.back().map(|s| s.t_ms)
    }

    /// Whether nothing is kept yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Adds the newest second, dropping the oldest when full. A sample
    /// older than the newest (a clock step back) clears the history first:
    /// the buffer must stay sorted for the queries.
    pub fn push(&mut self, s: Sample) {
        if self.capacity == 0 {
            return;
        }
        if self.samples.back().is_some_and(|last| s.t_ms < last.t_ms) {
            self.samples.clear();
        }
        if self.samples.len() >= self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(s);
    }

    /// The window, averaged down to at most `w.points` buckets of whole
    /// seconds.
    #[must_use]
    pub fn query(&self, w: Window) -> Series {
        let from = w.from_ms.unwrap_or(i64::MIN);
        let to = w.to_ms.unwrap_or(i64::MAX);
        // Sorted by time: find the slice with two binary searches.
        let start = self.samples.partition_point(|s| s.t_ms < from);
        let end = self.samples.partition_point(|s| s.t_ms <= to);
        let (Some(first), Some(last)) = (
            self.samples.get(start),
            end.checked_sub(1).and_then(|i| self.samples.get(i)),
        ) else {
            return Series::default();
        };
        if start >= end {
            return Series::default();
        }
        let span_ms = last.t_ms.saturating_sub(first.t_ms).saturating_add(1000);
        let points = i64::try_from(w.points.clamp(1, MAX_POINTS)).unwrap_or(1);
        // Bucket length in whole seconds, at least one.
        // Divisors are at least 1000 (points ≥ 1), so the divisions
        // cannot fail; `checked_div` only satisfies the lint.
        let per = points.saturating_mul(1000);
        let raw_s = span_ms
            .saturating_add(per.saturating_sub(1))
            .checked_div(per)
            .unwrap_or(1)
            .max(1);
        // Round up to a step people read at a glance ("2 min", not
        // "81 s"); a few points fewer than asked for is fine.
        let step_s = NICE_STEPS
            .iter()
            .copied()
            .find(|&s| s >= raw_s)
            .unwrap_or(raw_s);
        let step_ms = step_s.saturating_mul(1000);

        let mut out = Series {
            step_seconds: u64::try_from(step_s).unwrap_or(1),
            ..Series::default()
        };
        let mut bucket: Option<(i64, Acc)> = None;
        for s in self.samples.range(start..end) {
            let b0 = first.t_ms.saturating_add(
                s.t_ms
                    .saturating_sub(first.t_ms)
                    .checked_div(step_ms)
                    .unwrap_or(0)
                    .saturating_mul(step_ms),
            );
            match &mut bucket {
                Some((t, acc)) if *t == b0 => acc.add(s),
                _ => {
                    if let Some((t, acc)) = bucket.take() {
                        acc.emit(t, &mut out);
                    }
                    let mut acc = Acc::default();
                    acc.add(s);
                    bucket = Some((b0, acc));
                }
            }
        }
        if let Some((t, acc)) = bucket {
            acc.emit(t, &mut out);
        }
        out
    }
}

/// One bucket being averaged.
#[derive(Clone, Copy, Default)]
struct Acc {
    temps: [Mean; 8],
    speed: Mean,
    requested: Mean,
    bx: Mean,
    delta_t: Mean,
    heat: Mean,
    status: u8,
    alarm: bool,
    inhibit: bool,
    intervention: bool,
}

impl Acc {
    fn add(&mut self, s: &Sample) {
        for (m, v) in self.temps.iter_mut().zip(s.temps) {
            m.add(v);
        }
        self.speed.add(f32::from(s.speed));
        self.requested.add(f32::from(s.requested));
        if s.bx_speed != u8::MAX {
            self.bx.add(f32::from(s.bx_speed));
        }
        self.delta_t.add(s.delta_t);
        // Pump off is 0 W of heat, not "unknown": the mean over a bucket
        // with the pump on half the time is half the power.
        self.heat
            .add(if s.heat_w.is_nan() { 0.0 } else { s.heat_w });
        self.status = s.delta_t_status;
        self.alarm |= s.alarm;
        self.inhibit |= s.inhibit;
        self.intervention |= s.intervention;
    }

    fn emit(self, t: i64, out: &mut Series) {
        out.t.push(t);
        for (col, m) in out.temps.iter_mut().zip(self.temps) {
            col.push(m.get());
        }
        out.speed.push(self.speed.get().unwrap_or(0.0));
        out.requested.push(self.requested.get().unwrap_or(0.0));
        out.bx_speed.push(self.bx.get());
        out.delta_t.push(self.delta_t.get());
        out.heat_w.push(self.heat.get().unwrap_or(0.0));
        out.delta_t_status.push(self.status);
        out.alarm.push(self.alarm);
        out.inhibit.push(self.inhibit);
        out.intervention.push(self.intervention);
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects, clippy::float_cmp)]
mod tests {
    use super::*;

    fn at(sec: i64, s1: f32, speed: u8) -> Sample {
        let mut s = Sample::empty(sec * 1000);
        s.temps[0] = s1;
        s.speed = speed;
        s
    }

    #[test]
    fn sample_is_small() {
        // The memory table in the module docs assumes 64 bytes or less.
        assert!(
            std::mem::size_of::<Sample>() <= 64,
            "{}",
            std::mem::size_of::<Sample>()
        );
    }

    #[test]
    fn ring_drops_the_oldest() {
        let mut h = History::new(3);
        for k in 0..5 {
            h.push(at(k, k as f32, 0));
        }
        assert_eq!(h.len(), 3);
        let all = h.query(Window {
            from_ms: None,
            to_ms: None,
            points: 100,
        });
        assert_eq!(all.t, vec![2000, 3000, 4000]);
        assert_eq!(all.temps[0], vec![Some(2.0), Some(3.0), Some(4.0)]);
    }

    #[test]
    fn off_keeps_nothing() {
        let mut h = History::new(0);
        h.push(at(0, 1.0, 0));
        assert!(h.is_empty());
        assert_eq!(
            h.query(Window {
                from_ms: None,
                to_ms: None,
                points: 10
            }),
            Series::default()
        );
    }

    /// A day of seconds into 720 points: 2-minute buckets, means right,
    /// a one-second alarm still visible, missing values skipped.
    #[test]
    fn downsampling() {
        let mut h = History::new(86_400);
        for k in 0..86_400 {
            let mut s = at(k, if k % 2 == 0 { 10.0 } else { 20.0 }, 50);
            s.temps[1] = f32::NAN;
            s.alarm = k == 1000;
            h.push(s);
        }
        let d = h.query(Window {
            from_ms: None,
            to_ms: None,
            points: 720,
        });
        assert_eq!(d.step_seconds, 120);
        assert_eq!(d.t.len(), 720);
        assert!(d.temps[0].iter().all(|v| *v == Some(15.0)));
        assert!(d.temps[1].iter().all(Option::is_none));
        assert!(d.speed.iter().all(|v| *v == 50.0));
        assert_eq!(d.alarm.iter().filter(|a| **a).count(), 1);
        assert!(d.alarm[1000 / 120]);
    }

    #[test]
    fn window_and_points_bounds() {
        let mut h = History::new(1000);
        for k in 0..1000 {
            h.push(at(k, k as f32, 0));
        }
        let w = h.query(Window {
            from_ms: Some(100_000),
            to_ms: Some(199_000),
            points: 10_000_000,
        });
        // 100 s asked, more points than seconds: one point per second.
        assert_eq!(w.step_seconds, 1);
        assert_eq!(w.t.first(), Some(&100_000));
        assert_eq!(w.t.last(), Some(&199_000));
        // Outside the history: empty.
        let none = h.query(Window {
            from_ms: Some(5_000_000),
            to_ms: None,
            points: 10,
        });
        assert!(none.t.is_empty());
    }

    /// Steps are rounded up to readable lengths: 7 h into 300 points
    /// would be 84 s, it becomes 2 min (210 points).
    #[test]
    fn nice_steps() {
        let mut h = History::new(7 * 3600);
        for k in 0..7 * 3600 {
            h.push(at(k, 1.0, 0));
        }
        let d = h.query(Window {
            from_ms: None,
            to_ms: None,
            points: 300,
        });
        assert_eq!(d.step_seconds, 120);
        assert_eq!(d.t.len(), 210);
    }

    #[test]
    fn heat_off_counts_as_zero() {
        let mut h = History::new(10);
        for k in 0..4 {
            let mut s = at(k, 50.0, 0);
            s.heat_w = if k < 2 { 1000.0 } else { f32::NAN };
            h.push(s);
        }
        let d = h.query(Window {
            from_ms: None,
            to_ms: None,
            points: 1,
        });
        assert_eq!(d.heat_w, vec![500.0]);
    }

    #[test]
    fn clock_step_back_clears() {
        let mut h = History::new(10);
        h.push(at(100, 1.0, 0));
        h.push(at(50, 2.0, 0));
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn status_names() {
        assert_eq!(status_number("HeldByMinRun"), 4);
        assert_eq!(status_number("SensorFault(Open)"), 7);
        assert_eq!(status_number("Idle"), 0);
    }

    #[test]
    fn from_snapshot_maps_everything() {
        let snap = crate::Snapshot::example();
        let s = Sample::from_snapshot(&snap, 7);
        assert_eq!(s.t_ms, 7);
        assert_eq!(s.speed, snap.pump.percent);
        let s1 = snap.sensors[0].celsius.unwrap_or(f32::NAN);
        assert!(s.temps[0] == s1 || (s.temps[0].is_nan() && s1.is_nan()));
    }
}
