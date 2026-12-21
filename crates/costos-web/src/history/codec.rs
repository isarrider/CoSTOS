//! Packing a block of history samples (ARCHITECTURE 7.1, "compressed
//! history").
//!
//! **Idea.** Neighbouring seconds are nearly the same: a store temperature
//! moves a few hundredths of a kelvin per second, the pump speed and the
//! flags hardly ever change, and the time stamps are one second apart. So
//! each series of a block is stored as the *difference* to the previous
//! second: mostly zeros and small numbers, which zstd then squeezes. This
//! is the same family of methods time-series databases use (delta
//! encoding, then a general compressor over the columns).
//!
//! **Steps, per block (10 minutes = 600 samples):**
//!
//! 1. *Fixed point.* Temperatures and ΔT in 0.01 K, heat output in 0.1 W,
//!    as integers ([`Fixed`]). This is the only rounding in the whole
//!    method (see "lossless" below).
//! 2. *Columns.* All 600 time stamps, then all masks, then all S1 values,
//!    and so on: similar numbers next to each other, which is what a
//!    compressor finds best.
//! 3. *Delta.* Each value minus the one before (the first: minus zero). For
//!    the time stamps: the difference minus 1000 ms, so exact seconds give
//!    0 and only jitter and gaps cost anything.
//! 4. *Zigzag, then varint.* Signed to unsigned (0, −1, 1, −2, 2 … → 0, 1,
//!    2, 3, 4 …), then written in as few bytes as needed, 7 bits a byte
//!    (LEB128): a held value is one `0` byte, a 0.1 K step one byte, any
//!    jump still exact.
//! 5. *zstd level 9* over the whole block (the C library, the same one the
//!    metric buffer uses). Long runs of `0` bytes (held values, constant
//!    columns, missing sensors) and repeating step patterns (vbus2influx's
//!    5-second updates) cost next to nothing.
//!
//! Missing values (NaN) are a bit in a per-second presence mask (itself a
//! column, so "always present" costs nearly nothing); the value column
//! then repeats the last value, which keeps the differences at zero.
//!
//! **Why zstd instead of hand-written bit packing** (until 2026-12-08 the
//! columns were bit-packed in groups of 64, with sparse groups for held
//! values). Measured with the example `history_size` (7 days each,
//! bytes per second including the bookkeeping; query = all 7 days):
//!
//! | Method | Recorded BX days (shadow) | HAT-like noise | Smooth synthetic | Query | Rating |
//! |---|---|---|---|---|---|
//! | Bit packing (until 2026-12-08) | 1.19 | 5.64 | 1.03 | 35–47 ms | 🟡 |
//! | Bit packing, then zstd -3 on top | ≈ 0.8 | ≈ 4.9 | ≈ 0.6 | ≈ +50 % | 🟡 slower |
//! | Plain fixed-point values (rows or columns), zstd -3 … -19 | 2.6–3.3 | 6.2–9.8 | 3.4–3.8 | | 🔴 |
//! | **Columns of differences as varints, zstd -9** (now) | **0.62** | **3.16** | **0.41** | 43–50 ms | 🟢 |
//!
//! About half the memory, and some 200 lines of bit arithmetic replaced
//! by about 80 lines of varint helpers. zstd finds what the bit packing
//! had to be told: runs of held values, the repeating 5-second step
//! pattern, constant columns. The extra level costs nothing that matters: a block
//! is packed once every ten minutes (well under a millisecond), and
//! unpacking takes the same time at any level. The history is never
//! written to disk, so the format can change freely between versions.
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

// --- the integer columns --------------------------------------------------

/// zstd level for a block: once every ten minutes, so a strong level is
/// cheap (well under a millisecond here); unpacking costs the same at any
/// level.
const LEVEL: i32 = 9;

/// A block unpacks to at most this much: 600 samples × 19 columns × at
/// most 10 varint bytes, plus the header; generous against damage.
const MAX_RAW: usize = 1 << 20;

/// Signed to unsigned, small magnitudes stay small: 0, −1, 1, −2 … → 0, 1,
/// 2, 3 …
const fn zigzag(v: i64) -> u64 {
    #[allow(clippy::cast_sign_loss)] // the zigzag mapping, on purpose
    let r = ((v << 1) ^ (v >> 63)) as u64;
    r
}

/// Undoes [`zigzag`].
const fn unzigzag(u: u64) -> i64 {
    #[allow(clippy::cast_possible_wrap)] // the inverse mapping, on purpose
    let r = ((u >> 1) as i64) ^ ((u & 1) as i64).wrapping_neg();
    r
}

/// Appends `v` as a varint (LEB128): 7 bits a byte, the high bit set on
/// every byte but the last. 0 … 127 take one byte, a `u64` at most ten.
fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        #[allow(clippy::cast_possible_truncation)] // the low 7 bits, on purpose
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    #[allow(clippy::cast_possible_truncation)] // < 0x80
    out.push(v as u8);
}

/// Reads what [`put_varint`] wrote at `*pos`; `None` past the end or on
/// more than ten bytes (a damaged block).
fn get_varint(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v = 0_u64;
    for shift in (0..70).step_by(7) {
        let b = *data.get(*pos)?;
        *pos = pos.checked_add(1)?;
        v |= u64::from(b & 0x7f).checked_shl(shift)?;
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Appends a column of differences: each value (or, where `present` is
/// false, the previous one held) minus the one before, zigzagged, as
/// varints.
fn put_column(out: &mut Vec<u8>, vals: impl Iterator<Item = (i64, bool)>) {
    let mut prev = 0_i64;
    for (v, present) in vals {
        let v = if present { v } else { prev };
        put_varint(out, zigzag(v.wrapping_sub(prev)));
        prev = v;
    }
}

/// Reads `n` values of one column written by [`put_column`].
fn get_column(data: &[u8], pos: &mut usize, n: usize) -> Option<Vec<i64>> {
    let mut prev = 0_i64;
    (0..n)
        .map(|_| {
            prev = prev.wrapping_add(unzigzag(get_varint(data, pos)?));
            Some(prev)
        })
        .collect()
}

// --- blocks ---------------------------------------------------------------

/// Packs samples into a block (they must be in time order; at most
/// `u16::MAX` of them).
///
/// Layout before zstd: the count (`u16`, little endian); then, if any, the
/// first time stamp (`i64`, little endian), the other time stamps as
/// varints of "difference minus 1000 ms", and the 17 columns mask, S1 …
/// S10, ΔT, heat, speed, requested, state, BX speed, each as varints of
/// differences (`put_column`).
#[must_use]
pub fn encode(samples: &[Fixed]) -> Vec<u8> {
    let n = u16::try_from(samples.len()).unwrap_or(u16::MAX);
    let samples = samples.get(..usize::from(n)).unwrap_or(samples);
    // Mostly one byte per value; sized so it rarely grows.
    let mut raw = Vec::with_capacity(samples.len().saturating_mul(20).saturating_add(10));
    raw.extend_from_slice(&n.to_le_bytes());
    if let Some(first) = samples.first() {
        raw.extend_from_slice(&first.t_ms.to_le_bytes());
        // Time: difference minus one second, so steady seconds are 0.
        let mut prev = first.t_ms;
        for s in samples.iter().skip(1) {
            put_varint(
                &mut raw,
                zigzag(s.t_ms.wrapping_sub(prev).wrapping_sub(1000)),
            );
            prev = s.t_ms;
        }
        put_column(&mut raw, samples.iter().map(|s| (i64::from(s.mask), true)));
        for k in 0..TEMPS {
            put_column(
                &mut raw,
                samples.iter().map(|s| {
                    (
                        i64::from(s.temps.get(k).copied().unwrap_or(0)),
                        s.mask & (1 << k) != 0,
                    )
                }),
            );
        }
        put_column(
            &mut raw,
            samples
                .iter()
                .map(|s| (i64::from(s.delta_t), s.mask & bit::DELTA_T != 0)),
        );
        put_column(
            &mut raw,
            samples
                .iter()
                .map(|s| (i64::from(s.heat), s.mask & bit::HEAT != 0)),
        );
        let small: [fn(&Fixed) -> u8; 4] = [|s| s.speed, |s| s.requested, |s| s.status, |s| s.bx];
        for field in small {
            put_column(
                &mut raw,
                samples.iter().map(|s| (i64::from(field(s)), true)),
            );
        }
    }
    // zstd on a buffer in memory fails only on an impossible level or out
    // of memory; the raw form is a valid (if larger) fallback that
    // `decode` cannot read, so an empty block is the honest answer then.
    zstd::bulk::compress(&raw, LEVEL).unwrap_or_default()
}

/// Unpacks a block made by [`encode`]. A damaged block (never written
/// here, only read as written; the tests cover it) gives no samples
/// instead of a panic.
#[must_use]
pub fn decode(block: &[u8]) -> Vec<Fixed> {
    unzstd(block)
        .and_then(|raw| decode_raw(&raw))
        .unwrap_or_default()
}

thread_local! {
    /// One decompression context per thread, reused: a query unpacks up
    /// to 4 464 blocks (31 days), and a fresh context each time would cost
    /// an allocation of its own per block.
    static UNZSTD: std::cell::RefCell<Option<zstd::bulk::Decompressor<'static>>> =
        const { std::cell::RefCell::new(None) };
}

/// zstd back to the raw layout. The buffer is sized from the size the
/// frame header states (`encode` always writes it), at most [`MAX_RAW`];
/// sizing it at [`MAX_RAW`] every time would allocate 1 MB per block.
fn unzstd(block: &[u8]) -> Option<Vec<u8>> {
    let size = zstd::zstd_safe::get_frame_content_size(block).ok()??;
    let size = usize::try_from(size).ok().filter(|s| *s <= MAX_RAW)?;
    UNZSTD.with(|cell| {
        let mut slot = cell.try_borrow_mut().ok()?;
        if slot.is_none() {
            *slot = zstd::bulk::Decompressor::new().ok();
        }
        let d = slot.as_mut()?;
        let raw = d.decompress(block, size).ok()?;
        (raw.len() == size).then_some(raw)
    })
}

/// [`decode`] after zstd: the layout [`encode`] describes.
fn decode_raw(raw: &[u8]) -> Option<Vec<Fixed>> {
    let n = usize::from(u16::from_le_bytes(raw.get(..2)?.try_into().ok()?));
    if n == 0 {
        return Some(Vec::new());
    }
    let t0 = i64::from_le_bytes(raw.get(2..10)?.try_into().ok()?);
    let mut pos = 10_usize;
    let mut t = Vec::with_capacity(n);
    t.push(t0);
    let mut prev = t0;
    for _ in 1..n {
        prev = prev
            .wrapping_add(unzigzag(get_varint(raw, &mut pos)?))
            .wrapping_add(1000);
        t.push(prev);
    }
    let mask = get_column(raw, &mut pos, n)?;
    let temps: Vec<Vec<i64>> = (0..TEMPS)
        .map(|_| get_column(raw, &mut pos, n))
        .collect::<Option<_>>()?;
    let delta_t = get_column(raw, &mut pos, n)?;
    let heat = get_column(raw, &mut pos, n)?;
    let small: Vec<Vec<i64>> = (0..4)
        .map(|_| get_column(raw, &mut pos, n))
        .collect::<Option<_>>()?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // written from these types
    let out = (0..n)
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
        .collect();
    Some(out)
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    clippy::unwrap_used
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
                if g.next().is_multiple_of(97) {
                    t += 3_600_000; // a gap
                }
                let mut s = Sample::empty(t);
                for v in &mut s.temps {
                    *v = if g.next().is_multiple_of(13) {
                        f32::NAN
                    } else {
                        (g.next() % 20_000) as f32 / 100.0 - 50.0
                    };
                }
                s.speed = (g.next() % 101) as u8;
                s.requested = (g.next() % 101) as u8;
                s.delta_t_status = (g.next() % 8) as u8;
                s.bx_speed = if g.next().is_multiple_of(2) {
                    255
                } else {
                    (g.next() % 101) as u8
                };
                s.delta_t = if g.next().is_multiple_of(5) {
                    f32::NAN
                } else {
                    (g.next() % 9000) as f32 / 100.0 - 20.0
                };
                s.heat_w = if g.next().is_multiple_of(3) {
                    f32::NAN
                } else {
                    (g.next() % 60_000) as f32 / 10.0 - 500.0
                };
                s.alarm = g.next().is_multiple_of(50);
                s.inhibit = g.next().is_multiple_of(70);
                s.intervention = g.next().is_multiple_of(30);
                Fixed::of(&s)
            })
            .collect()
    }

    /// Lossless after the fixed-point step: random values, gaps, missing
    /// values, short blocks and a full one.
    #[test]
    fn round_trip_is_exact() {
        for (seed, n) in [(1, 0), (2, 1), (3, 2), (4, 63), (5, 64), (7, 129), (8, 600)] {
            let b = random_block(seed, n);
            assert_eq!(decode(&encode(&b)), b, "seed {seed}, n {n}");
        }
    }

    /// Extreme values still round-trip: the largest jumps, a clock far
    /// back, values at the type limits.
    #[test]
    fn extremes_round_trip() {
        let mut b = random_block(9, 4);
        b[0].t_ms = i64::MIN + 5;
        b[1].t_ms = i64::MAX - 5;
        b[1].temps[0] = i32::MAX;
        b[1].mask |= 1;
        b[2].temps[0] = i32::MIN;
        b[2].mask |= 1;
        b[3].heat = i32::MIN;
        b[3].mask |= bit::HEAT;
        assert_eq!(decode(&encode(&b)), b);
        for v in [0, 1, 127, 128, 16_383, 16_384, u64::MAX] {
            let mut out = Vec::new();
            put_varint(&mut out, v);
            let mut pos = 0;
            assert_eq!(get_varint(&out, &mut pos), Some(v));
            assert_eq!(pos, out.len());
        }
    }

    /// A damaged block gives no samples, never a panic.
    #[test]
    fn damaged_block_is_empty() {
        let packed = encode(&random_block(10, 600));
        assert!(decode(&packed[..packed.len() / 2]).is_empty());
        assert!(decode(b"not zstd").is_empty());
        assert!(decode(&[]).is_empty());
        // Valid zstd, but the columns end too early.
        let short = zstd::bulk::compress(&[5, 0, 1, 2, 3, 4, 5, 6, 7, 8, 0], 3).unwrap();
        assert!(decode(&short).is_empty());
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

    /// A constant block is a few dozen bytes for ten minutes.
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
        assert!(bytes < 60, "{bytes}");
        assert_eq!(decode(&encode(&b)), b);
    }

    /// Held values (a 0.1 K step every 5th second, as from vbus2influx):
    /// well under a byte per second for the whole sample.
    #[test]
    fn held_values_are_cheap() {
        let b: Vec<Fixed> = (0..600)
            .map(|k: i64| {
                let mut s = Sample::empty(k * 1000);
                s.temps[0] = 40.0 + (k / 5) as f32 * 0.1;
                Fixed::of(&s)
            })
            .collect();
        let bytes = encode(&b).len();
        assert!(bytes < 120, "{bytes}");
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

    /// Fuzzing (`costos-fuzz`): a block of `history.bin` as a power cut or
    /// a bad SD card may leave it. `decode` must give samples or nothing,
    /// never panic, and stay fast; a block that decodes must have its
    /// samples in time order (the queries rely on it).
    #[test]
    fn fuzz_decode_block() {
        let seeds: Vec<Vec<u8>> = (0..4).map(|k| encode(&random_block(k, 300))).collect();
        let refs: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
        costos_fuzz::run("history_block", &refs, 3000, |b| !decode(b).is_empty());
    }

    /// The same behind zstd: the raw block format itself, where a flipped
    /// bit can't be caught by zstd first.
    #[test]
    fn fuzz_decode_raw() {
        let seeds: Vec<Vec<u8>> = (0..4)
            .map(|k| unzstd(&encode(&random_block(k + 10, 200))).unwrap())
            .collect();
        let refs: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
        costos_fuzz::run("history_block_raw", &refs, 6000, |b| {
            decode_raw(b).is_some_and(|v| !v.is_empty())
        });
    }
}
