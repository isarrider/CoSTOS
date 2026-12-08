//! Packing a block of history samples (ARCHITECTURE 7.1, "compressed
//! history").
//!
//! **Idea.** Neighbouring seconds are nearly the same: a store temperature
//! moves a few hundredths of a kelvin per second, the pump speed and the
//! flags hardly ever change, and the time stamps are one second apart. So
//! each series of a block is stored as the *difference* to the previous
//! second, and those differences need only a few bits. This is the same
//! family of methods time-series databases use (delta encoding plus bit
//! packing, as in VictoriaMetrics, Prometheus or "Simple-8b"/"FOR").
//!
//! **Steps, per block (10 minutes = 600 samples), per column:**
//!
//! 1. *Fixed point.* Temperatures and ΔT in 0.01 K, heat output in 0.1 W,
//!    as integers ([`Fixed`]). This is the only rounding in the whole
//!    method (see "lossless" below).
//! 2. *Delta.* Each value minus the one before (the first: minus zero). For
//!    the time stamps: the difference minus 1000 ms, so exact seconds give
//!    0 and only jitter and gaps cost bits.
//! 3. *Zigzag.* Signed to unsigned: 0, −1, 1, −2, 2 … → 0, 1, 2, 3, 4 …, so
//!    small differences of either sign are small numbers.
//! 4. *Bit packing in groups of 64.* One byte says how many bits the
//!    largest number of the group needs (0 … 64), then the 64 numbers at
//!    exactly that width (the first value of a column, its absolute start,
//!    gets a group of its own). Where most differences are 0 (a value
//!    held for a few seconds, then a jump: vbus2influx updates about every
//!    5 s), a *sparse* group is smaller: one bit per second "changed or
//!    not", then only the changed values. Each group takes whichever of
//!    the two is smaller. A group that does not change at all (a constant
//!    pump speed, no alarm, a sensor that holds its value) costs one byte
//!    for 64 seconds.
//!
//! Missing values (NaN) are a bit in a per-second presence mask (itself a
//! column, so "always present" costs nearly nothing); the value column
//! then repeats the last value, which keeps the differences small.
//!
//! **Lossless?** After step 1, yes: [`decode`] gives back exactly the
//! fixed-point samples [`encode`] got (tested on random data). Step 1
//! rounds to 0.01 K and 0.1 W, far below what any sensor here resolves:
//! vbus2influx sends 0.1 K steps (stored exactly), the HAT's Pt1000
//! decoder has about 0.12 K of noise. Pump speeds, the state and the
//! flags are integers anyway and the time stamps keep their milliseconds.

use super::Sample;
use crate::snapshot::TEMPS;

/// Temperatures and ΔT: hundredths of a kelvin.
const TEMP_SCALE: f32 = 100.0;
/// Heat output: tenths of a watt.
const HEAT_SCALE: f32 = 10.0;
/// Values per bit-packing group.
const GROUP: usize = 64;

/// The presence and flag bits of a sample, one mask per second.
mod bit {
    /// S1 … S10 valid: bits 0 … 9 (`TEMPS` = 10); the flags above them,
    /// bit 14 the highest, so the mask still fits a `u16`.
    pub const DELTA_T: u16 = 1 << 10;
    pub const HEAT: u16 = 1 << 11;
    pub const ALARM: u16 = 1 << 12;
    pub const INHIBIT: u16 = 1 << 13;
    pub const INTERVENTION: u16 = 1 << 14;
    // The temperatures' bits must stay below the first flag.
    const _: () = assert!(super::TEMPS <= 10);
}

/// A sample in fixed point: what a block stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fixed {
    t_ms: i64,
    temps: [i32; TEMPS],
    delta_t: i32,
    heat: i32,
    speed: u8,
    requested: u8,
    status: u8,
    bx: u8,
    mask: u16,
}

/// Float to fixed point; NaN gives `None`, out of range is clamped.
#[allow(clippy::cast_possible_truncation)] // clamped to the i32 range first
fn to_fixed(v: f32, scale: f32) -> Option<i32> {
    if v.is_nan() {
        return None;
    }
    let x = (f64::from(v) * f64::from(scale)).round();
    Some(x.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32)
}

/// Fixed point back to float.
#[allow(clippy::cast_precision_loss)] // values of a few thousand, exact in f32
fn from_fixed(v: i32, scale: f32) -> f32 {
    v as f32 / scale
}

impl Fixed {
    /// The time stamp, Unix ms.
    #[must_use]
    pub const fn t_ms(&self) -> i64 {
        self.t_ms
    }

    /// A sample in fixed point. Missing values become 0 with their mask
    /// bit clear; [`encode`] then repeats the last value instead.
    #[must_use]
    pub fn of(s: &Sample) -> Self {
        let mut mask = 0_u16;
        let mut temps = [0_i32; TEMPS];
        for (k, (slot, v)) in temps.iter_mut().zip(s.temps).enumerate() {
            if let Some(x) = to_fixed(v, TEMP_SCALE) {
                *slot = x;
                mask |= 1 << k;
            }
        }
        let delta_t = to_fixed(s.delta_t, TEMP_SCALE).inspect(|_| mask |= bit::DELTA_T);
        let heat = to_fixed(s.heat_w, HEAT_SCALE).inspect(|_| mask |= bit::HEAT);
        if s.alarm {
            mask |= bit::ALARM;
        }
        if s.inhibit {
            mask |= bit::INHIBIT;
        }
        if s.intervention {
            mask |= bit::INTERVENTION;
        }
        Self {
            t_ms: s.t_ms,
            temps,
            delta_t: delta_t.unwrap_or(0),
            heat: heat.unwrap_or(0),
            speed: s.speed,
            requested: s.requested,
            status: s.delta_t_status,
            bx: s.bx_speed,
            mask,
        }
    }

    /// Back to a [`Sample`] (missing values as NaN).
    #[must_use]
    pub fn sample(&self) -> Sample {
        let has = |b: u16| self.mask & b != 0;
        let mut temps = [f32::NAN; TEMPS];
        for (k, (slot, v)) in temps.iter_mut().zip(self.temps).enumerate() {
            if has(1 << k) {
                *slot = from_fixed(v, TEMP_SCALE);
            }
        }
        Sample {
            t_ms: self.t_ms,
            temps,
            speed: self.speed,
            requested: self.requested,
            delta_t_status: self.status,
            bx_speed: self.bx,
            delta_t: if has(bit::DELTA_T) {
                from_fixed(self.delta_t, TEMP_SCALE)
            } else {
                f32::NAN
            },
            heat_w: if has(bit::HEAT) {
                from_fixed(self.heat, HEAT_SCALE)
            } else {
                f32::NAN
            },
            alarm: has(bit::ALARM),
            inhibit: has(bit::INHIBIT),
            intervention: has(bit::INTERVENTION),
        }
    }
}

// --- bits -----------------------------------------------------------------

/// Appends values of a given bit width, least significant bit first.
#[derive(Default)]
struct BitWriter {
    out: Vec<u8>,
    acc: u128,
    n: u32,
}

// The bit arithmetic below is bounded: `width` ≤ 64 (checked by the
// callers' `min(64)` and the width computation) and `n` < 72 bits pending
// in a 128-bit accumulator, so no shift or sum can overflow.
#[allow(clippy::arithmetic_side_effects)]
impl BitWriter {
    fn put(&mut self, v: u64, width: u32) {
        if width == 0 {
            return;
        }
        let v = if width >= 64 {
            v
        } else {
            v & ((1_u64 << width) - 1)
        };
        self.acc |= u128::from(v) << self.n;
        self.n += width;
        while self.n >= 8 {
            #[allow(clippy::cast_possible_truncation)] // the low byte, on purpose
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    fn byte(&mut self, b: u8) {
        self.put(u64::from(b), 8);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            #[allow(clippy::cast_possible_truncation)]
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// Reads what [`BitWriter`] wrote. Reading past the end gives zeros (a
/// block is only ever read as written; the tests cover that).
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u128,
    n: u32,
}

// Bounded as in `BitWriter`: `width` ≤ 64, `n` < 72.
#[allow(clippy::arithmetic_side_effects)]
impl<'a> BitReader<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            acc: 0,
            n: 0,
        }
    }

    fn get(&mut self, width: u32) -> u64 {
        if width == 0 {
            return 0;
        }
        while self.n < width {
            let b = self.data.get(self.pos).copied().unwrap_or(0);
            self.pos = self.pos.saturating_add(1);
            self.acc |= u128::from(b) << self.n;
            self.n += 8;
        }
        let mask = if width >= 64 {
            u128::from(u64::MAX)
        } else {
            (1_u128 << width) - 1
        };
        #[allow(clippy::cast_possible_truncation)] // masked to `width` ≤ 64 bits
        let v = (self.acc & mask) as u64;
        self.acc >>= width;
        self.n -= width;
        v
    }
}

const fn zigzag(v: i64) -> u64 {
    #[allow(clippy::cast_sign_loss)] // the zigzag mapping, on purpose
    let r = ((v << 1) ^ (v >> 63)) as u64;
    r
}

const fn unzigzag(u: u64) -> i64 {
    #[allow(clippy::cast_possible_wrap)] // the inverse mapping, on purpose
    let r = ((u >> 1) as i64) ^ ((u & 1) as i64).wrapping_neg();
    r
}

/// Marks a sparse group in its width byte (the width itself is 0 … 64).
const SPARSE: u8 = 0x80;

/// Writes one group: one width byte, then either all values at that width
/// (dense), or, when that is smaller, a map with one bit per value saying
/// "changed" and only the changed (non-zero) values (sparse, marked by
/// [`SPARSE`] in the width byte). Sparse wins where a value holds for a
/// few seconds and then jumps, as vbus2influx's 5-second updates do.
fn put_group(w: &mut BitWriter, g: &[u64]) {
    let width = g
        .iter()
        .map(|v| 64_u32.saturating_sub(v.leading_zeros()))
        .max()
        .unwrap_or(0);
    let n = u32::try_from(g.len()).unwrap_or(u32::MAX);
    let changed = u32::try_from(g.iter().filter(|v| **v != 0).count()).unwrap_or(u32::MAX);
    let dense_bits = n.saturating_mul(width);
    let sparse_bits = n.saturating_add(changed.saturating_mul(width));
    #[allow(clippy::cast_possible_truncation)] // 0 … 64
    let wb = width as u8;
    if width > 0 && sparse_bits < dense_bits {
        w.byte(SPARSE | wb);
        for &v in g {
            w.put(u64::from(v != 0), 1);
        }
        for &v in g.iter().filter(|v| **v != 0) {
            w.put(v, width);
        }
    } else {
        w.byte(wb);
        for &v in g {
            w.put(v, width);
        }
    }
}

/// Reads one group of `k` values written by [`put_group`].
fn get_group(r: &mut BitReader<'_>, k: usize, out: &mut Vec<u64>) {
    let wb = u8::try_from(r.get(8)).unwrap_or(0);
    let width = u32::from(wb & !SPARSE).min(64);
    if wb & SPARSE != 0 {
        let map: Vec<bool> = (0..k).map(|_| r.get(1) != 0).collect();
        for changed in map {
            out.push(if changed { r.get(width) } else { 0 });
        }
    } else {
        for _ in 0..k {
            out.push(r.get(width));
        }
    }
}

/// Writes one column of differences (already zigzagged): the first value
/// alone in its own group (it is the absolute start value, e.g. 2000 for
/// 20.00 °C, and would otherwise widen its whole group), the rest in
/// groups of [`GROUP`].
fn put_column(w: &mut BitWriter, vals: &[u64]) {
    let Some((&head, rest)) = vals.split_first() else {
        return;
    };
    put_group(w, &[head]);
    for g in rest.chunks(GROUP) {
        put_group(w, g);
    }
}

/// Reads `n` values of one column written by [`put_column`].
fn get_column(r: &mut BitReader<'_>, n: usize) -> Vec<u64> {
    let mut out = Vec::with_capacity(n);
    if n > 0 {
        get_group(r, 1, &mut out);
    }
    while out.len() < n {
        let k = n.saturating_sub(out.len()).min(GROUP);
        get_group(r, k, &mut out);
    }
    out
}

/// Differences of an integer series, zigzagged; `hold` replaces values
/// whose presence bit is clear by the previous one first.
fn deltas(vals: impl Iterator<Item = (i64, bool)>) -> Vec<u64> {
    let mut prev = 0_i64;
    vals.map(|(v, present)| {
        let v = if present { v } else { prev };
        let d = zigzag(v.wrapping_sub(prev));
        prev = v;
        d
    })
    .collect()
}

/// Undoes [`deltas`].
fn undelta(ds: &[u64]) -> Vec<i64> {
    let mut prev = 0_i64;
    ds.iter()
        .map(|&d| {
            prev = prev.wrapping_add(unzigzag(d));
            prev
        })
        .collect()
}

// --- blocks ---------------------------------------------------------------

/// Packs samples into a block (they must be in time order; at most
/// `u16::MAX` of them).
#[must_use]
pub fn encode(samples: &[Fixed]) -> Vec<u8> {
    let mut w = BitWriter::default();
    let n = u16::try_from(samples.len()).unwrap_or(u16::MAX);
    let samples = samples.get(..usize::from(n)).unwrap_or(samples);
    w.put(u64::from(n), 16);
    let Some(first) = samples.first() else {
        return w.finish();
    };
    #[allow(clippy::cast_sign_loss)] // stored as raw bits, read back as i64
    w.put(first.t_ms as u64, 64);
    // Time: difference minus one second, so steady seconds cost 0 bits.
    let mut prev = first.t_ms;
    let t: Vec<u64> = samples
        .iter()
        .map(|s| {
            let d = s.t_ms.wrapping_sub(prev).wrapping_sub(1000);
            prev = s.t_ms;
            zigzag(d)
        })
        .collect();
    put_column(&mut w, t.get(1..).unwrap_or(&[]));
    put_column(
        &mut w,
        &deltas(samples.iter().map(|s| (i64::from(s.mask), true))),
    );
    for k in 0..TEMPS {
        put_column(
            &mut w,
            &deltas(samples.iter().map(|s| {
                (
                    i64::from(s.temps.get(k).copied().unwrap_or(0)),
                    s.mask & (1 << k) != 0,
                )
            })),
        );
    }
    put_column(
        &mut w,
        &deltas(
            samples
                .iter()
                .map(|s| (i64::from(s.delta_t), s.mask & bit::DELTA_T != 0)),
        ),
    );
    put_column(
        &mut w,
        &deltas(
            samples
                .iter()
                .map(|s| (i64::from(s.heat), s.mask & bit::HEAT != 0)),
        ),
    );
    let small: [fn(&Fixed) -> u8; 4] = [|s| s.speed, |s| s.requested, |s| s.status, |s| s.bx];
    for field in small {
        put_column(
            &mut w,
            &deltas(samples.iter().map(|s| (i64::from(field(s)), true))),
        );
    }
    w.finish()
}

/// Unpacks a block made by [`encode`].
#[must_use]
pub fn decode(block: &[u8]) -> Vec<Fixed> {
    let mut r = BitReader::new(block);
    let n = usize::try_from(r.get(16)).unwrap_or(0);
    if n == 0 {
        return Vec::new();
    }
    #[allow(clippy::cast_possible_wrap)] // raw bits written by `encode`
    let t0 = r.get(64) as i64;
    let tds = get_column(&mut r, n.saturating_sub(1));
    let mut t = Vec::with_capacity(n);
    t.push(t0);
    let mut prev = t0;
    for d in tds {
        prev = prev.wrapping_add(unzigzag(d)).wrapping_add(1000);
        t.push(prev);
    }
    let int = |r: &mut BitReader<'_>| undelta(&get_column(r, n));
    let mask = int(&mut r);
    let temps: Vec<Vec<i64>> = (0..TEMPS).map(|_| int(&mut r)).collect();
    let delta_t = int(&mut r);
    let heat = int(&mut r);
    let small: Vec<Vec<i64>> = (0..4).map(|_| int(&mut r)).collect();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // written from these types
    (0..n)
        .map(|i| {
            let at = |c: &Vec<i64>| c.get(i).copied().unwrap_or(0);
            let mut tt = [0_i32; TEMPS];
            let m = at(&mask) as u16;
            for (k, slot) in tt.iter_mut().enumerate() {
                // A missing value was stored as the held one: back to 0,
                // as `Fixed::of` makes it, so a round trip is exact.
                *slot = if m & (1 << k) != 0 {
                    temps.get(k).map_or(0, at) as i32
                } else {
                    0
                };
            }
            Fixed {
                t_ms: t.get(i).copied().unwrap_or(0),
                temps: tt,
                delta_t: if m & bit::DELTA_T != 0 {
                    at(&delta_t) as i32
                } else {
                    0
                },
                heat: if m & bit::HEAT != 0 {
                    at(&heat) as i32
                } else {
                    0
                },
                speed: small.first().map_or(0, at) as u8,
                requested: small.get(1).map_or(0, at) as u8,
                status: small.get(2).map_or(0, at) as u8,
                bx: small.get(3).map_or(0, at) as u8,
                mask: m,
            }
        })
        .collect()
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
mod tests {
    use super::*;

    /// A small deterministic random generator (no extra crate).
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            self.0 >> 33
        }
    }

    fn random_block(seed: u64, n: usize) -> Vec<Fixed> {
        let mut g = Lcg(seed);
        let mut t = 1_764_000_000_000_i64;
        (0..n)
            .map(|_| {
                t += 1000 + (g.next() % 7) as i64 - 3;
                if g.next() % 97 == 0 {
                    t += 3_600_000; // a gap
                }
                let mut s = Sample::empty(t);
                for v in &mut s.temps {
                    *v = if g.next() % 13 == 0 {
                        f32::NAN
                    } else {
                        (g.next() % 20_000) as f32 / 100.0 - 50.0
                    };
                }
                s.speed = (g.next() % 101) as u8;
                s.requested = (g.next() % 101) as u8;
                s.delta_t_status = (g.next() % 8) as u8;
                s.bx_speed = if g.next() % 2 == 0 {
                    255
                } else {
                    (g.next() % 101) as u8
                };
                s.delta_t = if g.next() % 5 == 0 {
                    f32::NAN
                } else {
                    (g.next() % 9000) as f32 / 100.0 - 20.0
                };
                s.heat_w = if g.next() % 3 == 0 {
                    f32::NAN
                } else {
                    (g.next() % 60_000) as f32 / 10.0 - 500.0
                };
                s.alarm = g.next() % 50 == 0;
                s.inhibit = g.next() % 70 == 0;
                s.intervention = g.next() % 30 == 0;
                Fixed::of(&s)
            })
            .collect()
    }

    /// Lossless after the fixed-point step: random values, gaps, missing
    /// values, every block length up to two groups and a full block.
    #[test]
    fn round_trip_is_exact() {
        for (seed, n) in [
            (1, 0),
            (2, 1),
            (3, 2),
            (4, 63),
            (5, 64),
            (6, 65),
            (7, 129),
            (8, 600),
        ] {
            let b = random_block(seed, n);
            assert_eq!(decode(&encode(&b)), b, "seed {seed}, n {n}");
        }
    }

    /// The fixed-point step: 0.01 K and 0.1 W, NaN kept as missing.
    #[test]
    fn fixed_point() {
        let mut s = Sample::empty(5);
        s.temps[0] = 61.237;
        s.temps[1] = 20.1; // a vbus2influx value: exact in 0.01 K
        s.heat_w = 1520.83;
        let back = Fixed::of(&s).sample();
        assert!((back.temps[0] - 61.24).abs() < 1e-4);
        assert!((back.temps[1] - 20.1).abs() < 1e-4);
        assert!(back.temps[2].is_nan());
        assert!((back.heat_w - 1520.8).abs() < 1e-3);
        assert!(back.delta_t.is_nan());
    }

    /// Constant series cost one byte per 64 seconds per column.
    #[test]
    fn constant_block_is_tiny() {
        let mut s = Sample::empty(0);
        s.temps = [20.0; TEMPS];
        let b: Vec<Fixed> = (0..600)
            .map(|k| {
                let mut x = s;
                x.t_ms = k * 1000;
                Fixed::of(&x)
            })
            .collect();
        let bytes = encode(&b).len();
        // 2 + 8 header, 19 columns × (10 groups × 1 byte + the start
        // value): about 225 bytes, under 0.4 byte per second.
        assert!(bytes < 240, "{bytes}");
        assert_eq!(decode(&encode(&b)), b);
    }

    /// Held values (a jump every 5th second, as from vbus2influx) take
    /// sparse groups: about a third of the dense size, still exact.
    #[test]
    fn held_values_go_sparse() {
        let b: Vec<Fixed> = (0..600)
            .map(|k: i64| {
                let mut s = Sample::empty(k * 1000);
                s.temps[0] = 40.0 + (k / 5) as f32 * 0.1;
                Fixed::of(&s)
            })
            .collect();
        let mut dense = BitWriter::default();
        let vals = deltas(b.iter().map(|s| (i64::from(s.temps[0]), true)));
        for g in vals.chunks(GROUP) {
            let width = g.iter().map(|v| 64 - v.leading_zeros()).max().unwrap_or(0);
            dense.byte(width as u8);
            for &v in g {
                dense.put(v, width);
            }
        }
        let mut sparse = BitWriter::default();
        put_column(&mut sparse, &vals);
        let (d, s) = (dense.finish().len(), sparse.finish().len());
        assert!(s * 2 < d, "sparse {s} vs dense {d}");
        assert_eq!(decode(&encode(&b)), b);
    }

    #[test]
    fn zigzag_round_trip() {
        for v in [0, 1, -1, 2, -2, i64::MAX, i64::MIN, 12_345, -98_765] {
            assert_eq!(unzigzag(zigzag(v)), v);
        }
        assert_eq!(zigzag(-1), 1);
        assert_eq!(zigzag(1), 2);
    }
}
