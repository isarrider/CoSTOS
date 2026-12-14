//! CoSTOS's own history, in memory (ARCHITECTURE 7.1).
//!
//! **Why.** VictoriaMetrics is the long-term store, but it is a separate
//! service: when it is down, not set up, or the network is gone, the web
//! interface should still answer "what happened this afternoon?". So the
//! daemon keeps the last `installation.history_days` of every control second here,
//! independent of the metrics push.
//!
//! **What.** One [`Sample`] per control second, the values a chart needs:
//! S1–S10, the pump speed (commanded and requested), ΔT, the heat output,
//! a few state numbers and, in shadow mode, the BX's speed. Unpacked, a
//! sample is 64 bytes (5.5 MB a day). It lives in memory and is written
//! to disk only at a **clean stop** ([`History::to_bytes`], `costosd`
//! saves it as `history.bin` beside the counters, like the unsent
//! metrics) and read back at the next start ([`History::from_bytes`]),
//! so an update or a reboot keeps it. A crash or a power cut loses it
//! (no writes while running: the SD card is spared; VictoriaMetrics keeps
//! the long view).
//!
//! **Packed.** The newest ten minutes stay as they are (a push costs
//! nothing); every full ten minutes are packed into a block ([`codec`]:
//! fixed point, columns of differences as varints, then zstd level 9).
//! Measured with the `history_size` example (7 days each; in brackets the
//! hand-written bit packing used until 2026-12-08):
//!
//! | Data | Bytes per second | Per day | 31 days | Gain |
//! |---|---|---|---|---|
//! | Recorded BX days via vbus2influx (shadow mode) | 0.62 (1.19) | 0.05 MB | 1.7 MB | 103× (54×) |
//! | The same with HAT-like noise on S1–S8 (0.12 K RMS, handed over in 0.1 K) | 3.16 (5.64) | 0.27 MB | 8.5 MB | 20× (11×) |
//! | The HAT with all ten sensors noisy (estimate: two more noisy columns) | ≈ 4 | ≈ 0.35 MB | ≈ 11 MB | ≈ 16× |
//! | Smooth synthetic (like the simulator) | 0.41 (1.03) | 0.04 MB | 1.1 MB | 156× (62×) |
//!
//! Lossless after rounding to 0.01 K and 0.1 W ([`codec`] explains). Noise
//! is what costs: it cannot be compressed, so the HAT's sensors set the
//! size, not the method.
//!
//! **How it is read.** [`View::query`] picks the window (the last
//! `seconds`, or `from`…`to`), unpacks only the blocks that overlap it, and
//! averages down to at most `points` buckets, so a 24 h chart is 720
//! points, not 86 400. Temperatures, speeds and power are bucket means;
//! the state numbers take the bucket's last value; "alarm" and "inhibit"
//! are true if they were true at any second of the bucket, so a short
//! alarm never averages away. The result is columnar JSON (one array per
//! series), which charts use directly. Seven days take about 45 ms here
//! (a few hundred on a Pi), as with the bit packing before.
//!
//! **Concurrency.** The control loop pushes once a second under a write
//! lock held for nanoseconds (packing a block once every ten minutes takes
//! well under a millisecond). A query takes a [`View`] under the read lock
//! (it shares the packed blocks, copies at most ten minutes) and does all
//! unpacking after releasing it: the loop never waits for a browser.

pub mod codec;

use crate::snapshot::TEMPS;
use std::collections::VecDeque;
use std::sync::Arc;

use serde::Serialize;

/// The largest history: 31 days of seconds (`installation.history_days` 31). Longer
/// would fit in memory (about 11 MB for 31 days of HAT data), but a query over
/// all of it unpacks every second; per-block summaries would lift that.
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
    pub temps: [f32; TEMPS],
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
            temps: [f32::NAN; TEMPS],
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
        let mut temps = [f32::NAN; TEMPS];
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

/// Samples per closed (packed) block: 10 minutes.
pub const BLOCK: usize = 600;

/// A closed block: [`BLOCK`] packed samples ([`codec`]) and their time
/// range, so a query skips blocks outside its window without unpacking.
#[derive(Debug)]
struct Block {
    first_ms: i64,
    last_ms: i64,
    len: usize,
    data: Box<[u8]>,
}

/// The history: packed 10-minute blocks, oldest first, plus the open block
/// of the newest seconds (unpacked, so a push costs nothing).
///
/// Blocks are shared ([`Arc`]) so a query can take a cheap copy of the
/// list under the lock and unpack outside it: the control loop never
/// waits for a long query, however many days it reads.
#[derive(Debug)]
pub struct History {
    blocks: VecDeque<Arc<Block>>,
    open: Vec<codec::Fixed>,
    /// Samples in `blocks` (without `open`).
    packed: usize,
    /// Bytes of the packed data.
    packed_bytes: usize,
    capacity: usize,
}

/// A frozen copy of the history to query without the lock.
#[derive(Debug, Clone)]
pub struct View {
    blocks: Vec<Arc<Block>>,
    open: Vec<codec::Fixed>,
    kept: u64,
    bytes: u64,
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
    pub temps: [Vec<Option<f32>>; TEMPS],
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
    /// Seconds kept in the whole history now (not just this window).
    pub kept_seconds: u64,
    /// Memory the whole history takes now, bytes.
    pub memory_bytes: u64,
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

/// The first bytes of a saved history ([`History::to_bytes`]).
const FILE_MAGIC: &[u8; 8] = b"COSTOSH1";

/// Reads `n` bytes from the front of `b`, or says the file ends early.
fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    if b.len() < n {
        return Err("ends early".into());
    }
    let (head, rest) = b.split_at(n);
    *b = rest;
    Ok(head)
}

/// Reads a little-endian `i64`.
fn take_i64(b: &mut &[u8]) -> Result<i64, String> {
    let mut a = [0_u8; 8];
    a.copy_from_slice(take(b, 8)?);
    Ok(i64::from_le_bytes(a))
}

/// Reads a little-endian `u32` as a `usize`.
fn take_u32(b: &mut &[u8]) -> Result<usize, String> {
    let mut a = [0_u8; 4];
    a.copy_from_slice(take(b, 4)?);
    usize::try_from(u32::from_le_bytes(a)).map_err(|e| e.to_string())
}

impl History {
    /// The history as a file, for a clean stop.
    ///
    /// | Part | Bytes |
    /// |---|---|
    /// | magic `COSTOSH1` | 8 |
    /// | per packed block, oldest first: first and last time (Unix ms, `i64` LE), sample count (`u32` LE), data length (`u32` LE), the block as packed in memory | 24 + data |
    /// | the open block (the newest seconds, under ten minutes), packed the same way at saving | the same, once, if there is one |
    ///
    /// The packed blocks are written as they are, so a full 31 days
    /// (about 11 MB with the HAT's noise) costs one write, not a repack.
    /// No format version: nothing has been released (CONTRIBUTING), and
    /// a file that doesn't read is dropped with a warning.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let open = (!self.open.is_empty()).then(|| Block {
            first_ms: self.open.first().map_or(0, codec::Fixed::t_ms),
            last_ms: self.open.last().map_or(0, codec::Fixed::t_ms),
            len: self.open.len(),
            data: codec::encode(&self.open).into_boxed_slice(),
        });
        let mut out = Vec::with_capacity(self.packed_bytes.saturating_add(64));
        out.extend_from_slice(FILE_MAGIC);
        for b in self.blocks.iter().map(|b| &**b).chain(open.as_ref()) {
            out.extend_from_slice(&b.first_ms.to_le_bytes());
            out.extend_from_slice(&b.last_ms.to_le_bytes());
            for n in [b.len, b.data.len()] {
                out.extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes());
            }
            out.extend_from_slice(&b.data);
        }
        out
    }

    /// A history of `seconds` read back from [`History::to_bytes`].
    ///
    /// Every block is unpacked once to check it (its count and its times
    /// must match what the header says, and the times must rise from
    /// block to block): a damaged file is refused as a whole, never shown
    /// half. A full block (ten minutes) stays packed as it was; a shorter
    /// one (the open block at saving) becomes the open block again, so
    /// the next pushes continue it. If `seconds` is smaller than what was
    /// saved (the history days lowered), the oldest blocks go.
    ///
    /// # Errors
    ///
    /// The file is not a saved history, or damaged.
    pub fn from_bytes(seconds: u64, bytes: &[u8]) -> Result<Self, String> {
        let mut h = Self::new(seconds);
        let mut b = bytes;
        if take(&mut b, FILE_MAGIC.len())? != FILE_MAGIC {
            return Err("not a saved history".into());
        }
        let mut last = i64::MIN;
        while !b.is_empty() {
            let first_ms = take_i64(&mut b)?;
            let last_ms = take_i64(&mut b)?;
            let len = take_u32(&mut b)?;
            let data_len = take_u32(&mut b)?;
            let data = take(&mut b, data_len)?;
            let samples = codec::decode(data);
            let ok = samples.len() == len
                && len > 0
                && len <= BLOCK
                && samples.first().map(codec::Fixed::t_ms) == Some(first_ms)
                && samples.last().map(codec::Fixed::t_ms) == Some(last_ms)
                && first_ms > last;
            if !ok {
                return Err(format!("damaged block at {first_ms}"));
            }
            if !h.open.is_empty() {
                return Err("a short block before the end".into());
            }
            last = last_ms;
            if len == BLOCK {
                h.packed = h.packed.saturating_add(len);
                h.packed_bytes = h.packed_bytes.saturating_add(data.len());
                h.blocks.push_back(Arc::new(Block {
                    first_ms,
                    last_ms,
                    len,
                    data: data.into(),
                }));
            } else {
                h.open = samples;
                h.open.reserve(BLOCK.saturating_sub(h.open.len()));
            }
        }
        h.trim();
        Ok(h)
    }

    /// A history of `seconds` samples (capped at [`MAX_SECONDS`]); 0 keeps
    /// nothing. Memory is taken as it fills, not up front.
    #[must_use]
    pub fn new(seconds: u64) -> Self {
        let capacity = usize::try_from(seconds.min(MAX_SECONDS)).unwrap_or(usize::MAX);
        Self {
            blocks: VecDeque::new(),
            open: Vec::new(),
            packed: 0,
            packed_bytes: 0,
            capacity,
        }
    }

    /// Samples kept at most (the oldest block goes once a whole block
    /// fits beyond it, so up to [`BLOCK`] more are kept for a while).
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Samples kept now.
    #[must_use]
    pub fn len(&self) -> usize {
        self.packed.saturating_add(self.open.len())
    }

    /// Memory the samples take now, bytes (packed blocks, the open block,
    /// and the bookkeeping per block).
    #[must_use]
    pub fn bytes(&self) -> usize {
        // The block itself plus the `Arc` counters around it.
        let per_block = std::mem::size_of::<Block>()
            .saturating_add(std::mem::size_of::<usize>().saturating_mul(2));
        self.packed_bytes
            .saturating_add(self.blocks.len().saturating_mul(per_block))
            .saturating_add(
                self.open
                    .capacity()
                    .saturating_mul(std::mem::size_of::<codec::Fixed>()),
            )
    }

    /// Time of the newest sample, Unix ms.
    #[must_use]
    pub fn newest_ms(&self) -> Option<i64> {
        self.open
            .last()
            .map(codec::Fixed::t_ms)
            .or_else(|| self.blocks.back().map(|b| b.last_ms))
    }

    /// Whether nothing is kept yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Adds the newest second (rounded to 0.01 K / 0.1 W, see [`codec`]).
    /// A full open block is packed; the oldest block goes when the rest
    /// still holds `capacity`. A sample older than the newest (a clock step
    /// back) clears the history first: it must stay sorted.
    pub fn push(&mut self, s: Sample) {
        if self.capacity == 0 {
            return;
        }
        if self.newest_ms().is_some_and(|last| s.t_ms < last) {
            self.blocks.clear();
            self.open.clear();
            self.packed = 0;
            self.packed_bytes = 0;
        }
        self.open.push(codec::Fixed::of(&s));
        if self.open.len() >= BLOCK {
            let data = codec::encode(&self.open).into_boxed_slice();
            let block = Block {
                first_ms: self.open.first().map_or(0, codec::Fixed::t_ms),
                last_ms: self.open.last().map_or(0, codec::Fixed::t_ms),
                len: self.open.len(),
                data,
            };
            self.packed = self.packed.saturating_add(block.len);
            self.packed_bytes = self.packed_bytes.saturating_add(block.data.len());
            self.blocks.push_back(Arc::new(block));
            self.open = Vec::with_capacity(BLOCK);
        }
        self.trim();
    }

    /// Drops whole old blocks while the rest still holds `capacity`;
    /// below one block (tiny histories, the tests) trims the open one.
    fn trim(&mut self) {
        while self.len() > self.capacity {
            match self.blocks.front() {
                Some(b) if self.len().saturating_sub(b.len) >= self.capacity => {
                    self.packed = self.packed.saturating_sub(b.len);
                    self.packed_bytes = self.packed_bytes.saturating_sub(b.data.len());
                    self.blocks.pop_front();
                }
                Some(_) => break,
                None => {
                    let extra = self.open.len().saturating_sub(self.capacity);
                    self.open.drain(..extra);
                }
            }
        }
    }

    /// The packed blocks' bytes, oldest first (for measurements, e.g.
    /// trying a general compressor on top; see the `history_size`
    /// example).
    pub fn packed_blocks(&self) -> impl Iterator<Item = &[u8]> {
        self.blocks.iter().map(|b| &*b.data)
    }

    /// A frozen copy for [`View::query`]: shares the packed blocks,
    /// copies only the open block (at most ten minutes). Take it under the
    /// lock, query after releasing it.
    #[must_use]
    pub fn view(&self) -> View {
        View {
            blocks: self.blocks.iter().cloned().collect(),
            open: self.open.clone(),
            kept: u64::try_from(self.len()).unwrap_or(u64::MAX),
            bytes: u64::try_from(self.bytes()).unwrap_or(u64::MAX),
        }
    }

    /// Shorthand: [`History::view`] then [`View::query`] (for tests and
    /// small windows; the web server releases the lock in between).
    #[must_use]
    pub fn query(&self, w: Window) -> Series {
        self.view().query(w)
    }
}

impl View {
    /// Time of the newest sample, Unix ms.
    #[must_use]
    pub fn newest_ms(&self) -> Option<i64> {
        self.open
            .last()
            .map(codec::Fixed::t_ms)
            .or_else(|| self.blocks.last().map(|b| b.last_ms))
    }

    /// Calls `f` for every sample within `from..=to`, oldest first,
    /// unpacking only the blocks that overlap the window.
    fn each(&self, from: i64, to: i64, mut f: impl FnMut(&Sample)) {
        for b in &self.blocks {
            if b.last_ms < from || b.first_ms > to {
                continue;
            }
            for x in codec::decode(&b.data) {
                if (from..=to).contains(&x.t_ms()) {
                    f(&x.sample());
                }
            }
        }
        for x in &self.open {
            if (from..=to).contains(&x.t_ms()) {
                f(&x.sample());
            }
        }
    }

    /// Time of the first and the last sample within `from..=to`.
    fn bounds(&self, from: i64, to: i64) -> Option<(i64, i64)> {
        let times = self.blocks.iter().map(|b| (b.first_ms, b.last_ms)).chain(
            self.open
                .first()
                .zip(self.open.last())
                .map(|(a, b)| (a.t_ms(), b.t_ms())),
        );
        // Exact edges need the samples near them: find the blocks at both
        // ends cheaply by their ranges, then unpack just those.
        let mut first = None;
        let mut last = None;
        for (lo, hi) in times {
            if hi < from || lo > to {
                continue;
            }
            if first.is_none() {
                first = Some((lo, hi));
            }
            last = Some((lo, hi));
        }
        let (f_lo, f_hi) = first?;
        let (l_lo, l_hi) = last?;
        let mut t_first = None;
        self.each(from.max(f_lo), to.min(f_hi), |s| {
            t_first.get_or_insert(s.t_ms);
        });
        let mut t_last = None;
        self.each(from.max(l_lo), to.min(l_hi), |s| t_last = Some(s.t_ms));
        t_first.zip(t_last)
    }

    /// The window, averaged down to at most `w.points` buckets of whole
    /// seconds.
    #[must_use]
    pub fn query(&self, w: Window) -> Series {
        let from = w.from_ms.unwrap_or(i64::MIN);
        let to = w.to_ms.unwrap_or(i64::MAX);
        let Some((first_ms, last_ms)) = self.bounds(from, to) else {
            return Series {
                kept_seconds: self.kept,
                memory_bytes: self.bytes,
                ..Series::default()
            };
        };
        let span_ms = last_ms.saturating_sub(first_ms).saturating_add(1000);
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
            kept_seconds: self.kept,
            memory_bytes: self.bytes,
            ..Series::default()
        };
        let mut bucket: Option<(i64, Acc)> = None;
        self.each(first_ms, last_ms, |s| {
            let b0 = first_ms.saturating_add(
                s.t_ms
                    .saturating_sub(first_ms)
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
        });
        if let Some((t, acc)) = bucket {
            acc.emit(t, &mut out);
        }
        out
    }
}

/// One bucket being averaged.
#[derive(Clone, Copy, Default)]
struct Acc {
    temps: [Mean; TEMPS],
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

    /// Across packed blocks: the oldest whole block goes once the rest
    /// holds the capacity, the window starts at the oldest kept second, and
    /// every value comes back as pushed (rounded to 0.01 K).
    #[test]
    fn blocks_and_capacity() {
        let mut h = History::new(1500);
        for k in 0..2000 {
            h.push(at(k, k as f32 * 0.01, (k % 100) as u8));
        }
        // 3 blocks of 600 closed, 200 open; the first block went (the
        // remaining 1400 + … must hold 1500: 2000 − 600 = 1400 < 1500, so
        // it stays) – check the rule rather than a number.
        assert!(h.len() >= 1500 && h.len() <= 1500 + BLOCK, "{}", h.len());
        let q = h.query(Window {
            from_ms: None,
            to_ms: None,
            points: 5000,
        });
        assert_eq!(q.step_seconds, 1);
        assert_eq!(q.t.len(), h.len());
        let first = 2000 - h.len() as i64;
        assert_eq!(q.t[0], first * 1000);
        for (i, t) in q.t.iter().enumerate() {
            let k = t / 1000;
            assert!((q.temps[0][i].unwrap() - k as f32 * 0.01).abs() < 0.006);
            assert_eq!(q.speed[i], (k % 100) as f32);
        }
        assert_eq!(q.kept_seconds, h.len() as u64);
        // Less than half of the unpacked 64 B/s, even with the open block's
        // 600 reserved slots (a constant ≈ 34 KB) counted.
        assert!(
            q.memory_bytes > 0 && q.memory_bytes < 2000 * 64 / 2,
            "{}",
            q.memory_bytes
        );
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

    /// Saved and read back: the same samples, the open block continues,
    /// a lowered capacity drops the oldest, damage is refused.
    #[test]
    fn save_and_restore() {
        let mut h = History::new(3 * BLOCK as u64);
        let n = 2 * BLOCK + 123;
        for k in 0..n {
            #[allow(clippy::cast_possible_wrap, clippy::cast_precision_loss)]
            h.push(at(1_000 + k as i64, 40.0 + (k % 7) as f32, (k % 100) as u8));
        }
        let bytes = h.to_bytes();
        let back = History::from_bytes(3 * BLOCK as u64, &bytes).unwrap();
        assert_eq!(back.len(), n);
        assert_eq!(back.newest_ms(), h.newest_ms());
        let w = Window {
            from_ms: None,
            to_ms: None,
            points: MAX_POINTS,
        };
        assert_eq!(back.query(w).temps, h.query(w).temps);
        assert_eq!(back.query(w).speed, h.query(w).speed);
        // The open block continues: 477 more fill it, packed then.
        let mut back = back;
        for k in 0..(BLOCK - 123) {
            #[allow(clippy::cast_possible_wrap)]
            back.push(at(1_000 + (n + k) as i64, 41.0, 5));
        }
        assert_eq!(back.blocks.len(), 3);
        assert!(back.open.is_empty());
        // The history days lowered to one block: the oldest go.
        let small = History::from_bytes(BLOCK as u64, &bytes).unwrap();
        assert!(small.len() <= 2 * BLOCK && small.newest_ms() == h.newest_ms());
        // Damage: refused whole.
        assert!(History::from_bytes(100, b"nonsense").is_err());
        let mut cut = bytes.clone();
        cut.truncate(bytes.len() - 5);
        assert!(History::from_bytes(100, &cut).is_err());
        let mut flipped = bytes;
        if let Some(x) = flipped.get_mut(40) {
            *x ^= 0xff;
        }
        assert!(History::from_bytes(100, &flipped).is_err());
        // Empty history: only the magic, read back empty.
        let e = History::new(10).to_bytes();
        assert!(History::from_bytes(10, &e).unwrap().is_empty());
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
