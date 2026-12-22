//! The metric samples waiting for VictoriaMetrics: uncompressed for the
//! newest hour, then losslessly compressed (ARCHITECTURE 6.5).
//!
//! One sample is one control second in Prometheus' text format: about 56
//! lines, **2.3 KB** (measured on a simulated summer day). VictoriaMetrics
//! may be unreachable for a while (the NAS is down, the network is gone),
//! so the samples wait here and go out once it answers again, and Grafana
//! has no gap.
//!
//! | Age of a waiting sample | Kept as | Size | Why |
//! |---|---|---|---|
//! | newer than `installation.metrics.raw_hours` (default 1 h) | text, as it will be sent | 2.3 KB, **≈ 8 MB an hour** | sent as it is; nothing to undo |
//! | older | **blocks of 600 samples** (10 minutes): the time stamp once per sample instead of on every line, then zstd level 3 | ≈ 13 B, **≈ 1.1 MB a day** (≈ 176×) | lossless; most of the text is the same 13-digit time stamp repeated on all 56 lines, which no compressor removes by itself |
//!
//! **The stored form** of a block, before zstd (a format of this file
//! only, never sent):
//!
//! ```text
//! @1796762646246                    ← a sample starts: its time stamp
//! costos_temperature_01 52.4        ← a line with that stamp, stamp removed
//! !costos_odd_line 1 1796762640000  ← a line without it, kept whole ("!")
//! @1796762647246                    ← the next sample
//! ```
//!
//! Every line `metrics::sample` writes ends with the sample's stamp, so the
//! `!` lines don't occur in practice; they keep the format lossless for any
//! text. A sample's last line always ends with a newline (one is added if
//! missing, harmless to Prometheus' text format).
//!
//! **Sending a block**: unpacked, the stamps put back on every line, packed
//! again with zstd level 1 and sent with `Content-Encoding: zstd`; about
//! 3 ms of CPU on a PC, a few times that on a Pi 5, once per block.
//! VictoriaMetrics reads zstd on `/api/v1/import/prometheus` **from v1.114.0
//! (2025-03-21), on the LTS line from v1.110.4**; older versions reject the
//! request (checked in VictoriaMetrics' source at the release tags: the
//! Prometheus import uses the common decompressing reader from those
//! versions on). There is no fallback: that version is required.
//!
//! **Why zstd, and why this form** (measured on the same midday hour,
//! 600-sample blocks, every result decompressed and compared):
//!
//! | Method | Ratio | Per day | CPU per block (x86) | Rating |
//! |---|---|---|---|---|
//! | gzip -6 (`flate2`, pure Rust; until 2026-12-08) | 13.0× | 15.5 MB | 17 ms | 🟡 |
//! | `ruzstd` 0.8.3, pure Rust: only its fastest level exists | 5.4× | 37.5 MB | 8.5 ms | 🔴 worse than gzip |
//! | zstd -1 / -3 / -9 / -11 / -19 (C library) | 26.8 / 25.8 / 29.2 / 28.2 / 30.4× | 6.6–7.8 MB | 1.5 / 1.4 / 11 / 25 / 1100 ms | 🟢 up to -9 |
//! | zstd -11 with 1 h blocks, or with a trained 16 KB dictionary | 28.2 / 27.5× | 7.1 / 7.3 MB | 108 / 17 ms | no gain |
//! | **stamp once per sample, then zstd -3** (chosen) | **176×** | **1.1 MB** | 1.2 ms (+ 2.5 ms to send) | 🟢 |
//! | stamp once per sample, then zstd -9 | 234× | 0.9 MB | ≈ 10 ms | 🟢 little more for 5× the CPU |
//!
//! zstd is the C library (`zstd` crate, statically built in); the pure-Rust
//! encoder is too weak today.
//!
//! **The limit** is `installation.metrics.buffer_mb` (default 512 MB) for both kinds
//! together: 1 h uncompressed plus far more than a year compressed. It is a
//! ceiling, not a reservation: memory grows only while VictoriaMetrics is
//! unreachable. Beyond it the oldest block (or, without blocks, the oldest
//! sample) is dropped and counted.
//!
//! **Sending order**: every request carries either the newest uncompressed
//! samples (the newest always, so live dashboards recover at once, plus
//! the oldest waiting ones, up to 600, as plain text) or one block. With
//! both waiting the sender alternates, so the backlog drains while the live
//! data keeps flowing. Order doesn't matter to VictoriaMetrics: every line
//! carries its own time stamp.
//!
//! **Held samples** (`crate::clock`): while the clock isn't synchronized,
//! samples are stamped in milliseconds since boot and marked *held*. They
//! wait like any other (compressed after the first hour; a block holds
//! only held or only real samples) but are never picked for sending. At
//! the release one shift (real time minus time since boot) applies to all
//! of them: the uncompressed ones are rewritten at once (at most an hour's
//! worth), a block only remembers the shift ([`Time::Shift`]) and applies
//! it when it is sent, so releasing a year of held blocks costs nothing.
//! There is no time limit; `installation.metrics.buffer_mb` is the only limit, as for
//! everything else. The sender waits for *sendable* samples, so held ones
//! don't keep it busy.
//!
//! **Across a restart** ([`save`], [`load`]), written only at the stop (no
//! SD card wear while VictoriaMetrics is unreachable or the clock unset):
//!
//! | File | Content |
//! |---|---|
//! | `metrics-queue.txt` | the uncompressed samples with real stamps |
//! | `metrics-queue.held.txt` | the uncompressed held samples |
//! | `metrics-queue.held-boot` | the boot their stamps count from (`/proc/sys/kernel/random/boot_id`) |
//! | `metrics-queue.blocks/NNNNNNNNNN-SSS.zst` | a block (number, samples), real stamps |
//! | `…-SSS-held.zst` / `…-SSS-sSHIFT.zst` | a held block / a released one with its shift in ms |
//!
//! Held samples are taken back only within the same boot: after a reboot
//! their stamps count from another boot and can't be placed in time; they
//! are dropped and logged. `zstdcat` shows a block in the stored form
//! above (`apt install zstd`).

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

/// Samples per compressed block (10 minutes).
pub const BLOCK: usize = 600;

/// Samples per uncompressed request (the newest plus up to 599 oldest).
pub const BATCH: usize = 600;

/// zstd level for storing (module docs).
const STORE_LEVEL: i32 = 3;

/// zstd level for sending a block (fast; the request is short-lived).
const SEND_LEVEL: i32 = 1;

/// A block unpacks to at most this much (a 600-sample block in the stored
/// form is about 1 MB; generous, against a damaged file).
const MAX_UNPACKED: usize = 64 * 1024 * 1024;

/// The limits of the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferConfig {
    /// Samples kept uncompressed (the newest): `installation.metrics.raw_hours` × 3600.
    pub raw_samples: usize,
    /// Everything together at most this many bytes: `installation.metrics.buffer_mb`.
    pub max_bytes: usize,
}

impl BufferConfig {
    /// From hours uncompressed and megabytes in all.
    #[must_use]
    pub fn new(raw_hours: u32, max_mb: u32) -> Self {
        Self {
            raw_samples: usize::try_from(raw_hours)
                .unwrap_or(usize::MAX)
                .saturating_mul(3600),
            max_bytes: usize::try_from(max_mb)
                .unwrap_or(usize::MAX)
                .saturating_mul(1024 * 1024),
        }
    }
}

/// Where a waiting sample stands in time (module docs, "Held samples").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Time {
    /// Stamped with the real (synchronized) time: ready to send.
    Real,
    /// Stamped in milliseconds since boot, waiting for the clock: not
    /// sent until [`Buffer::release`].
    Held,
    /// Was held; add this many ms to every stamp when sending (the block
    /// stays packed as it was, so a release costs nothing up front).
    Shift(i64),
}

/// A compressed block: `samples` seconds in the stored form, zstd.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// Running number (unique within a run; the file name across runs).
    pub id: u64,
    /// Samples in it.
    pub samples: usize,
    /// The stored form, zstd level 3.
    pub packed: Vec<u8>,
    /// Whether its stamps are real, held, or to be shifted.
    pub time: Time,
}

/// One request's worth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Uncompressed samples by sequence number, and their text.
    Raw { seqs: Vec<u64>, body: String },
    /// The oldest sendable block, still in the stored form
    /// ([`wire_body`] turns it into a request body, shifting every stamp
    /// by `shift_ms`).
    Block {
        id: u64,
        packed: Vec<u8>,
        shift_ms: i64,
    },
}

/// The time stamp at the end of a line (`name value stamp`), if it has one.
fn stamp_of(line: &str) -> Option<&str> {
    let (head, last) = line.rsplit_once(' ')?;
    (!head.is_empty() && !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()))
        .then_some(last)
}

/// Samples → the stored form (module docs): each sample's stamp once, on
/// an `@` line; lines carrying that stamp without it; other lines whole
/// behind `!`.
#[must_use]
pub fn to_stored(samples: &[String]) -> String {
    // About two thirds of the text remain (the stamps go).
    let total: usize = samples.iter().map(String::len).sum();
    let mut out = String::with_capacity((total / 3).saturating_mul(2));
    for s in samples {
        // The sample's stamp: the first line's (all lines share it).
        let stamp = s.lines().next().and_then(stamp_of).unwrap_or("");
        out.push('@');
        out.push_str(stamp);
        out.push('\n');
        for line in s.lines() {
            match line.strip_suffix(stamp) {
                Some(head) if !stamp.is_empty() && head.ends_with(' ') => {
                    out.push_str(head.strip_suffix(' ').unwrap_or(head));
                }
                _ => {
                    out.push('!');
                    out.push_str(line);
                }
            }
            out.push('\n');
        }
    }
    out
}

/// The stored form → the samples' text, as one string ready to send
/// (every line with its stamp again), each sample's stamp moved by
/// `shift_ms` (0: unchanged). Lines kept whole (`!`) are not moved: they
/// don't carry the sample's stamp.
pub fn from_stored(stored: &str, shift_ms: i64) -> io::Result<String> {
    let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_owned());
    let mut out = String::with_capacity(stored.len().saturating_add(stored.len() / 2));
    let mut stamp: Option<String> = None;
    for line in stored.lines() {
        if let Some(st) = line.strip_prefix('@') {
            stamp = Some(if shift_ms == 0 || st.is_empty() {
                st.to_owned()
            } else {
                st.parse::<u64>()
                    .ok()
                    .and_then(|v| v.checked_add_signed(shift_ms))
                    .ok_or_else(|| bad("stored block: a stamp that can't be shifted"))?
                    .to_string()
            });
        } else if let Some(whole) = line.strip_prefix('!') {
            out.push_str(whole);
            out.push('\n');
        } else {
            let st = stamp
                .as_deref()
                .ok_or_else(|| bad("stored block: a line before the first sample"))?;
            // Writing to a String cannot fail.
            let _ = writeln!(out, "{line} {st}");
        }
    }
    Ok(out)
}

/// One sample's text with its stamp moved by `shift_ms` (a held sample
/// at the release).
fn shift_text(text: &str, shift_ms: i64) -> io::Result<String> {
    from_stored(&to_stored(std::slice::from_ref(&text.to_owned())), shift_ms)
}

/// zstd at `level`, **with the frame checksum** (4 bytes, xxHash64 of
/// the content). Without it a flipped bit in a block kept in memory or in
/// the state directory often still decompresses, into slightly different
/// text: the fuzz run of 21 Dec 2026 found 2 149 of 4 001 damaged blocks
/// "fine". A wrong digit would then reach VictoriaMetrics as a wrong value
/// (it skips lines that don't parse, but 55.5 → 57.5 parses). With the
/// checksum the decompression fails, `metrics.rs` drops the block as
/// damaged and counts it. Blocks from before (no checksum) still read.
fn zstd_pack(data: &[u8], level: i32) -> io::Result<Vec<u8>> {
    let mut c = zstd::bulk::Compressor::new(level)?;
    c.set_parameter(zstd::zstd_safe::CParameter::ChecksumFlag(true))?;
    c.compress(data)
}

/// zstd back, at most [`MAX_UNPACKED`]. An empty input is an error, not
/// empty text: zstd reads zero bytes as zero frames, so a block file that
/// a power cut left empty would otherwise be "sent" as an empty request
/// and its samples counted as sent (found by the fuzz run, 21 Dec 2026);
/// as an error it is dropped and counted as damaged.
fn zstd_unpack(data: &[u8]) -> io::Result<Vec<u8>> {
    if data.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty block"));
    }
    zstd::bulk::decompress(data, MAX_UNPACKED)
}

/// Samples → a block's packed bytes (the stored form, zstd level 3).
pub fn pack(samples: &[String]) -> io::Result<Vec<u8>> {
    zstd_pack(to_stored(samples).as_bytes(), STORE_LEVEL)
}

/// A block's packed bytes → the samples' text, stamps moved by
/// `shift_ms`.
pub fn unpack(packed: &[u8], shift_ms: i64) -> io::Result<String> {
    let stored = String::from_utf8(zstd_unpack(packed)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    from_stored(&stored, shift_ms)
}

/// A block's packed bytes → a request body: the text (stamps moved by
/// `shift_ms`), zstd level 1, for `Content-Encoding: zstd`.
pub fn wire_body(packed: &[u8], shift_ms: i64) -> io::Result<Vec<u8>> {
    zstd_pack(unpack(packed, shift_ms)?.as_bytes(), SEND_LEVEL)
}

/// An uncompressed waiting sample.
#[derive(Debug)]
struct Raw {
    seq: u64,
    text: String,
    /// Stamped in ms since boot, waiting for the clock.
    held: bool,
}

/// Everything that waits, as [`Buffer::drain`] hands it over and
/// [`Buffer::restore`] takes it back (oldest first in each list).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Drained {
    /// The blocks, each with its [`Time`].
    pub blocks: Vec<Block>,
    /// Uncompressed samples with real stamps.
    pub raw: Vec<String>,
    /// Uncompressed samples still held (stamps in ms since boot).
    pub held_raw: Vec<String>,
}

impl Drained {
    /// Samples in all three.
    #[must_use]
    pub fn samples(&self) -> usize {
        self.blocks.iter().map(|b| b.samples).fold(
            self.raw.len().saturating_add(self.held_raw.len()),
            usize::saturating_add,
        )
    }

    /// Whether any sample is still held.
    #[must_use]
    pub fn has_held(&self) -> bool {
        !self.held_raw.is_empty() || self.blocks.iter().any(|b| b.time == Time::Held)
    }
}

/// The buffer itself (no threads, no network: `metrics` drives it).
#[derive(Debug)]
pub struct Buffer {
    cfg: BufferConfig,
    raw: VecDeque<Raw>,
    raw_bytes: usize,
    blocks: VecDeque<Block>,
    block_bytes: usize,
    /// Samples in all blocks.
    block_samples: usize,
    next_seq: u64,
    next_block: u64,
    /// New samples are held (the clock isn't synchronized).
    holding: bool,
    /// The shift of the last release, for a held block that is added
    /// after it (packed while the release happened).
    released_shift: Option<i64>,
    /// Dropped because the limit was reached.
    pub dropped: u64,
    /// Confirmed by VictoriaMetrics.
    pub sent: u64,
    /// The sender's turn: a block next (when both kinds wait).
    block_turn: bool,
}

impl Buffer {
    /// An empty buffer.
    #[must_use]
    pub fn new(cfg: BufferConfig) -> Self {
        Self {
            cfg,
            raw: VecDeque::new(),
            raw_bytes: 0,
            blocks: VecDeque::new(),
            block_bytes: 0,
            block_samples: 0,
            next_seq: 0,
            next_block: 0,
            holding: false,
            released_shift: None,
            dropped: 0,
            sent: 0,
            block_turn: false,
        }
    }

    /// The limit in bytes (`installation.metrics.buffer_mb`).
    #[must_use]
    pub const fn max_bytes(&self) -> usize {
        self.cfg.max_bytes
    }

    /// Samples waiting, uncompressed and in blocks, held or not.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.raw.len().saturating_add(self.block_samples)
    }

    /// Samples waiting in compressed blocks.
    #[must_use]
    pub const fn compressed(&self) -> usize {
        self.block_samples
    }

    /// Samples held for the clock.
    #[must_use]
    pub fn held(&self) -> usize {
        let raw = self.raw.iter().filter(|r| r.held).count();
        self.blocks
            .iter()
            .filter(|b| b.time == Time::Held)
            .map(|b| b.samples)
            .fold(raw, usize::saturating_add)
    }

    /// Bytes held, both kinds.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.raw_bytes.saturating_add(self.block_bytes)
    }

    /// Whether nothing waits (tests; the sender asks
    /// [`Self::has_sendable`]).
    #[cfg(test)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty() && self.blocks.is_empty()
    }

    /// Whether something may be sent now (held samples may not).
    #[must_use]
    pub fn has_sendable(&self) -> bool {
        self.raw.iter().any(|r| !r.held) || self.blocks.iter().any(|b| b.time != Time::Held)
    }

    /// From now on new samples are held (the clock isn't synchronized;
    /// their stamps are ms since boot).
    pub const fn hold(&mut self) {
        self.holding = true;
    }

    /// The clock is set: every held sample's stamp moves by `shift_ms`
    /// (real time minus time since boot) and becomes sendable. The
    /// uncompressed ones are rewritten now (at most an hour's worth), the
    /// blocks only remember the shift and apply it when sent.
    pub fn release(&mut self, shift_ms: i64) {
        self.holding = false;
        self.released_shift = Some(shift_ms);
        for r in self.raw.iter_mut().filter(|r| r.held) {
            // A sample that can't be shifted (no stamp) stays as it is.
            if let Ok(t) = shift_text(&r.text, shift_ms) {
                self.raw_bytes = self
                    .raw_bytes
                    .saturating_sub(r.text.len())
                    .saturating_add(t.len());
                r.text = t;
            }
            r.held = false;
        }
        for b in self.blocks.iter_mut().filter(|b| b.time == Time::Held) {
            b.time = Time::Shift(shift_ms);
        }
    }

    /// Queues one sample (the newest), held if the buffer is holding, then
    /// enforces the limit.
    pub fn push(&mut self, sample: String) {
        let held = self.holding;
        self.push_raw(sample, held);
    }

    fn push_raw(&mut self, text: String, held: bool) {
        self.raw_bytes = self.raw_bytes.saturating_add(text.len());
        self.raw.push_back(Raw {
            seq: self.next_seq,
            text,
            held,
        });
        self.next_seq = self.next_seq.wrapping_add(1);
        self.enforce_limit();
    }

    /// Drops the oldest until the limit holds: whole blocks first, then
    /// uncompressed samples. The newest sample always stays. Held samples
    /// are dropped like any other: the limit is the only one.
    fn enforce_limit(&mut self) {
        while self.bytes() > self.cfg.max_bytes {
            if let Some(b) = self.blocks.pop_front() {
                self.block_bytes = self.block_bytes.saturating_sub(b.packed.len());
                self.block_samples = self.block_samples.saturating_sub(b.samples);
                self.dropped = self.dropped.saturating_add(b.samples as u64);
            } else if self.raw.len() > 1 {
                if let Some(r) = self.raw.pop_front() {
                    self.raw_bytes = self.raw_bytes.saturating_sub(r.text.len());
                    self.dropped = self.dropped.saturating_add(1);
                }
            } else {
                break;
            }
        }
    }

    /// The oldest uncompressed samples due for compression, beyond the
    /// uncompressed window, taken out (the caller packs them without
    /// holding any lock, then calls [`Self::add_block`]). Normally a full
    /// block; shorter where held and real samples meet, since a block is
    /// one or the other. Also returns whether they are held.
    pub fn take_due(&mut self) -> Option<(Vec<String>, bool)> {
        if self.raw.len().saturating_sub(self.cfg.raw_samples) < BLOCK {
            return None;
        }
        let held = self.raw.front()?.held;
        let n = self
            .raw
            .iter()
            .take(BLOCK)
            .take_while(|r| r.held == held)
            .count();
        let taken: Vec<String> = self.raw.drain(..n).map(|r| r.text).collect();
        let bytes: usize = taken.iter().map(String::len).sum();
        self.raw_bytes = self.raw_bytes.saturating_sub(bytes);
        Some((taken, held))
    }

    /// A packed block made from [`Self::take_due`]'s samples (always newer
    /// than the blocks already here). A held block whose release came
    /// while it was being packed gets that release's shift.
    pub fn add_block(&mut self, samples: usize, packed: Vec<u8>, held: bool) {
        let time = match (held, self.holding, self.released_shift) {
            (false, _, _) => Time::Real,
            (true, true, _) | (true, false, None) => Time::Held,
            (true, false, Some(s)) => Time::Shift(s),
        };
        self.push_block(Block {
            id: 0,
            samples,
            packed,
            time,
        });
    }

    fn push_block(&mut self, mut b: Block) {
        b.id = self.next_block;
        self.next_block = self.next_block.wrapping_add(1);
        self.block_bytes = self.block_bytes.saturating_add(b.packed.len());
        self.block_samples = self.block_samples.saturating_add(b.samples);
        self.blocks.push_back(b);
        self.enforce_limit();
    }

    /// The next request: uncompressed samples or the oldest sendable
    /// block, alternating when both wait. Held samples are skipped.
    pub fn pick(&mut self) -> Option<Pick> {
        let raw_ready = self.raw.iter().any(|r| !r.held);
        let block = self.blocks.iter().find(|b| b.time != Time::Held);
        let use_block = match (raw_ready, block.is_some()) {
            (false, false) => return None,
            (false, true) => true,
            (true, false) => false,
            (true, true) => {
                self.block_turn = !self.block_turn;
                self.block_turn
            }
        };
        if use_block {
            return block.map(|b| Pick::Block {
                id: b.id,
                packed: b.packed.clone(),
                shift_ms: match b.time {
                    Time::Shift(s) => s,
                    Time::Real | Time::Held => 0,
                },
            });
        }
        // The oldest ready ones (up to BATCH − 1) and the newest ready one.
        let ready: Vec<&Raw> = self.raw.iter().filter(|r| !r.held).collect();
        let oldest = ready.len().saturating_sub(1).min(BATCH.saturating_sub(1));
        let mut seqs = Vec::with_capacity(oldest.saturating_add(1));
        let mut body = String::new();
        for r in ready.iter().take(oldest).chain(ready.last()) {
            seqs.push(r.seq);
            body.push_str(&r.text);
        }
        Some(Pick::Raw { seqs, body })
    }

    /// VictoriaMetrics confirmed a request: its samples leave.
    pub fn confirm(&mut self, pick: &Pick) {
        match pick {
            Pick::Raw { seqs, .. } => {
                let before = self.raw.len();
                let mut freed = 0_usize;
                self.raw.retain(|r| {
                    let keep = !seqs.contains(&r.seq);
                    if !keep {
                        freed = freed.saturating_add(r.text.len());
                    }
                    keep
                });
                self.raw_bytes = self.raw_bytes.saturating_sub(freed);
                let gone = before.saturating_sub(self.raw.len());
                self.sent = self.sent.saturating_add(gone as u64);
            }
            Pick::Block { id, .. } => {
                if let Some(b) = self.remove_block(*id) {
                    self.sent = self.sent.saturating_add(b.samples as u64);
                }
            }
        }
    }

    /// A request that can never succeed is dropped and counted, so it
    /// doesn't hold up the queue forever: a block that can't be turned
    /// into a request (damaged), or samples the server refused as
    /// malformed (HTTP 400, `metrics.rs`). Counted as dropped, not sent.
    pub fn discard(&mut self, pick: &Pick) {
        match pick {
            Pick::Block { id, .. } => {
                if let Some(b) = self.remove_block(*id) {
                    self.dropped = self.dropped.saturating_add(b.samples as u64);
                }
            }
            Pick::Raw { .. } => {
                // Same removal as a confirmation, then moved from "sent"
                // to "dropped".
                let sent = self.sent;
                self.confirm(pick);
                let gone = self.sent.saturating_sub(sent);
                self.sent = sent;
                self.dropped = self.dropped.saturating_add(gone);
            }
        }
    }

    fn remove_block(&mut self, id: u64) -> Option<Block> {
        let pos = self.blocks.iter().position(|b| b.id == id)?;
        let b = self.blocks.remove(pos)?;
        self.block_bytes = self.block_bytes.saturating_sub(b.packed.len());
        self.block_samples = self.block_samples.saturating_sub(b.samples);
        Some(b)
    }

    /// Everything that waits, for [`save`]. The buffer is empty after.
    pub fn drain(&mut self) -> Drained {
        let blocks: Vec<Block> = self.blocks.drain(..).collect();
        let (mut raw, mut held_raw) = (Vec::new(), Vec::new());
        for r in self.raw.drain(..) {
            if r.held {
                held_raw.push(r.text);
            } else {
                raw.push(r.text);
            }
        }
        self.raw_bytes = 0;
        self.block_bytes = 0;
        self.block_samples = 0;
        Drained {
            blocks,
            raw,
            held_raw,
        }
    }

    /// Puts saved samples back (at the start, before any new one): blocks
    /// first, then the uncompressed samples, the held ones last (they are
    /// the newest of the last run).
    pub fn restore(&mut self, d: Drained) {
        for b in d.blocks {
            self.push_block(b);
        }
        for s in d.raw {
            self.push_raw(s, false);
        }
        for s in d.held_raw {
            self.push_raw(s, true);
        }
    }
}

/// The separator line between samples in the text files (a comment in
/// Prometheus' text format, so a stray one would be harmless).
const SAMPLE_MARK: &str = "# costos sample";

/// The block directory next to the text file.
fn block_dir(text_path: &Path) -> PathBuf {
    text_path.with_extension("blocks")
}

/// The held samples' text file next to the text file.
fn held_path(text_path: &Path) -> PathBuf {
    text_path.with_extension("held.txt")
}

/// The boot the held samples' stamps count from, next to the text file.
fn held_boot_path(text_path: &Path) -> PathBuf {
    text_path.with_extension("held-boot")
}

/// A block's file name: number, samples, and its time (`held`, or
/// `s<shift>` for a released one).
fn block_name(k: usize, b: &Block) -> String {
    match b.time {
        Time::Real => format!("{k:010}-{}.zst", b.samples),
        Time::Held => format!("{k:010}-{}-held.zst", b.samples),
        Time::Shift(s) => format!("{k:010}-{}-s{s}.zst", b.samples),
    }
}

/// Reads [`block_name`] back: samples and time.
fn parse_block_name(stem: &str) -> Option<(usize, Time)> {
    let mut parts = stem.splitn(3, '-');
    let _number = parts.next()?;
    let samples = parts.next()?.parse().ok()?;
    let time = match parts.next() {
        None => Time::Real,
        Some("held") => Time::Held,
        Some(s) => Time::Shift(s.strip_prefix('s')?.parse().ok()?),
    };
    Some((samples, time))
}

/// Removes a file, fine if it isn't there.
fn remove_if_there(p: &Path) -> io::Result<()> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Writes samples into a text file atomically (`costos_config::atomic`:
/// temporary file, `fsync`, rename, `fsync` of the directory), or removes
/// it when there are none.
fn write_samples(path: &Path, samples: &[String]) -> io::Result<()> {
    if samples.is_empty() {
        return remove_if_there(path);
    }
    let mut body = String::with_capacity(samples.iter().map(String::len).sum::<usize>());
    for s in samples {
        body.push_str(SAMPLE_MARK);
        body.push('\n');
        body.push_str(s);
        if !s.ends_with('\n') {
            body.push('\n');
        }
    }
    costos_config::atomic::write(path, body.as_bytes())
}

/// Reads [`write_samples`]' file and removes it; nothing if it isn't
/// there.
fn read_samples(path: &Path) -> io::Result<Vec<String>> {
    match std::fs::read_to_string(path) {
        Ok(body) => {
            let mut out: Vec<String> = Vec::new();
            for line in body.lines() {
                if line == SAMPLE_MARK {
                    out.push(String::new());
                } else if let Some(cur) = out.last_mut() {
                    cur.push_str(line);
                    cur.push('\n');
                }
            }
            out.retain(|s| !s.is_empty());
            std::fs::remove_file(path)?;
            Ok(out)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Writes what waits: the text file, the held samples' file and the boot
/// they count from, and one file per block. With nothing, removes all.
/// `boot_id`: this boot's id (`clock::boot_id`), needed only when
/// something is held.
pub fn save(text_path: &Path, d: &Drained, boot_id: Option<&str>) -> io::Result<()> {
    let dir = block_dir(text_path);
    // Old blocks from an earlier save would be sent twice: clear first.
    match std::fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    if !d.blocks.is_empty() {
        std::fs::create_dir_all(&dir)?;
        for (k, b) in d.blocks.iter().enumerate() {
            // Numbered by position, so the order survives the restart.
            // Atomically: a stop cut short (the watchdog, a power cut)
            // must not leave a cut-off block that fails to unpack on the
            // next start; the temporary `.name.tmp` doesn't end in `.zst`,
            // so `load` passes over a leftover one.
            costos_config::atomic::write(&dir.join(block_name(k, b)), &b.packed)?;
        }
    }
    write_samples(text_path, &d.raw)?;
    write_samples(&held_path(text_path), &d.held_raw)?;
    match (d.has_held(), boot_id) {
        (true, Some(id)) => costos_config::atomic::write(&held_boot_path(text_path), id.as_bytes()),
        _ => remove_if_there(&held_boot_path(text_path)),
    }
}

/// Reads what [`save`] wrote and removes it; nothing if there is nothing.
/// Held samples count in ms since *their* boot: from another boot (or
/// when either boot id is unknown) they can't be placed in time any
/// more and are dropped; the second value says how many.
pub fn load(text_path: &Path, boot_id: Option<&str>) -> io::Result<(Drained, usize)> {
    let dir = block_dir(text_path);
    let mut blocks = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            let mut files: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            files.sort();
            for f in files {
                // `NNNNNNNNNN-SSS[-held|-sSHIFT].zst`; anything else (a
                // `.name.zst.tmp` left by a cut-short stop) is passed over.
                if f.extension().and_then(|e| e.to_str()) != Some("zst") {
                    continue;
                }
                let parsed = f
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(parse_block_name);
                if let Some((samples, time)) = parsed {
                    blocks.push(Block {
                        id: 0,
                        samples,
                        packed: std::fs::read(&f)?,
                        time,
                    });
                }
            }
            std::fs::remove_dir_all(&dir)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let raw = read_samples(text_path)?;
    let mut held_raw = read_samples(&held_path(text_path))?;
    let saved_boot = match std::fs::read_to_string(held_boot_path(text_path)) {
        Ok(s) => {
            remove_if_there(&held_boot_path(text_path))?;
            Some(s.trim().to_owned())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let same_boot = matches!((saved_boot.as_deref(), boot_id), (Some(a), Some(b)) if a == b);
    let mut lost = 0_usize;
    if !same_boot {
        lost = held_raw.len();
        held_raw.clear();
        blocks.retain(|b| {
            let keep = b.time != Time::Held;
            if !keep {
                lost = lost.saturating_add(b.samples);
            }
            keep
        });
    }
    Ok((
        Drained {
            blocks,
            raw,
            held_raw,
        },
        lost,
    ))
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use super::*;

    fn sample(k: usize) -> String {
        let ts = 1_796_762_646_000 + k * 1000;
        format!(
            "costos_temperature_01 {}.5 {ts}\ncostos_relay_01 0 {ts}\ncostos_alarm{{kind=\"sensor\"}} 0 {ts}\n",
            k % 90
        )
    }

    /// A held sample: stamped in ms since boot.
    fn held_sample(k: usize) -> String {
        let ts = 30_000 + k * 1000;
        format!("costos_temperature_01 {k}.5 {ts}\ncostos_relay_01 0 {ts}\n")
    }

    fn cfg(raw: usize, max: usize) -> BufferConfig {
        BufferConfig {
            raw_samples: raw,
            max_bytes: max,
        }
    }

    /// The stored form round-trips exactly, odd lines included; packed it
    /// is far smaller than the text; a shift moves every sample's stamp.
    #[test]
    fn stored_form_is_lossless() {
        let mut samples: Vec<String> = (0..BLOCK).map(sample).collect();
        // Odd lines: another stamp, no stamp, a value that looks like one,
        // a missing final newline.
        samples[3].push_str("costos_odd 1 1796762640000\n");
        samples[4].push_str("# a comment\n");
        samples[5] = "x 1796762651000 1796762651000\n".into();
        samples[6] = "costos_y 2 1796762652000".into();
        let stored = to_stored(&samples);
        assert!(stored.starts_with("@1796762646000\ncostos_temperature_01 0.5\n"));
        assert!(stored.contains("\n!costos_odd 1 1796762640000\n"));
        let back = from_stored(&stored, 0).unwrap();
        // Only change: the missing final newline is added.
        let expected: String = samples
            .iter()
            .map(|s| {
                if s.ends_with('\n') {
                    s.clone()
                } else {
                    format!("{s}\n")
                }
            })
            .collect();
        assert_eq!(back, expected);
        let packed = pack(&samples).unwrap();
        assert_eq!(unpack(&packed, 0).unwrap(), expected);
        assert!(
            packed.len() * 20 < expected.len(),
            "{} vs {}",
            packed.len(),
            expected.len()
        );
        // The request body is plain zstd of the text.
        let wire = wire_body(&packed, 0).unwrap();
        assert_eq!(
            zstd::bulk::decompress(&wire, MAX_UNPACKED).unwrap(),
            expected.as_bytes()
        );
        // Shifted: every sample's stamp moves, the rest stays.
        let shifted = unpack(&pack(&[sample(0)]).unwrap(), -646_000).unwrap();
        assert_eq!(shifted, sample(0).replace("1796762646000", "1796762000000"));
        assert!(from_stored("@5\nx 1\n", -6).is_err(), "below zero");
        // Damaged data is an error, not a panic.
        assert!(unpack(&packed[..packed.len() / 2], 0).is_err());
        assert!(from_stored("line before any sample\n", 0).is_err());
    }

    /// Beyond the uncompressed window, whole blocks are taken out.
    #[test]
    fn takes_whole_blocks_beyond_the_window() {
        let mut b = Buffer::new(cfg(100, usize::MAX));
        for k in 0..(100 + BLOCK - 1) {
            b.push(sample(k));
        }
        assert!(b.take_due().is_none(), "not a whole block beyond yet");
        b.push(sample(100 + BLOCK - 1));
        let (due, held) = b.take_due().unwrap();
        assert!(!held);
        assert_eq!(due.len(), BLOCK);
        assert_eq!(due[0], sample(0), "the oldest");
        b.add_block(due.len(), pack(&due).unwrap(), held);
        assert_eq!(b.waiting(), 100 + BLOCK);
        assert_eq!(b.compressed(), BLOCK);
    }

    /// Sending alternates between the live samples and the backlog; a
    /// confirmation removes exactly what was sent; a damaged block can be
    /// discarded.
    #[test]
    fn alternates_confirms_discards() {
        let mut b = Buffer::new(cfg(0, usize::MAX));
        for k in 0..BLOCK {
            b.push(sample(k));
        }
        let (due, _) = b.take_due().unwrap();
        b.add_block(BLOCK, pack(&due).unwrap(), false);
        b.push(sample(9000));
        b.push(sample(9001));
        let first = b.pick().unwrap();
        let second = b.pick().unwrap();
        let kinds = [&first, &second].map(|p| matches!(p, Pick::Block { .. }));
        assert!(kinds[0] != kinds[1], "one of each: {kinds:?}");
        for p in [&first, &second] {
            if let Pick::Raw { body, .. } = p {
                // The newest is always in a raw request.
                assert!(body.contains(&sample(9001)));
            }
            b.confirm(p);
        }
        assert!(b.is_empty());
        assert_eq!(b.sent, BLOCK as u64 + 2);
        b.add_block(5, vec![1, 2, 3], false);
        let pick = b.pick().unwrap();
        assert!(matches!(pick, Pick::Block { .. }), "a block");
        b.discard(&pick);
        assert!(b.is_empty());
        assert_eq!(b.dropped, 5);
        // Raw samples the server refused: dropped and counted, not sent.
        b.push(sample(1));
        b.push(sample(2));
        let pick = b.pick().unwrap();
        assert!(matches!(pick, Pick::Raw { .. }));
        let sent = b.sent;
        b.discard(&pick);
        assert!(b.is_empty());
        assert_eq!((b.sent, b.dropped), (sent, 7));
    }

    /// The frame checksum (`zstd_pack`): every single-bit flip anywhere in
    /// a block gives an error or, by chance, the same text; never other
    /// text (which would reach VictoriaMetrics as wrong values). Before
    /// the checksum, about half of the damaged blocks in the fuzz run
    /// decompressed into something.
    #[test]
    fn a_damaged_block_never_gives_other_text() {
        let samples: Vec<String> = (0..50).map(sample).collect();
        let packed = pack(&samples).unwrap();
        let good = unpack(&packed, 0).unwrap();
        let mut caught = 0;
        for i in 0..packed.len() {
            for bit in [0, 3, 7] {
                let mut p = packed.clone();
                p[i] ^= 1 << bit;
                match unpack(&p, 0) {
                    Ok(t) => assert_eq!(t, good, "byte {i} bit {bit} changed the text"),
                    Err(_) => caught += 1,
                }
            }
        }
        assert!(
            caught > packed.len() * 2,
            "almost every flip is caught: {caught}"
        );
    }

    /// Held samples are never picked; blocks never mix held and real
    /// samples; the release shifts them all (uncompressed at once, blocks
    /// when sent), also a block packed while the release happened.
    #[test]
    fn held_until_released() {
        let mut b = Buffer::new(cfg(0, usize::MAX));
        // From the last run: real samples.
        for k in 0..10 {
            b.push(sample(k));
        }
        b.hold();
        for k in 0..(BLOCK + 20) {
            b.push(held_sample(k));
        }
        assert_eq!(b.held(), BLOCK + 20);
        // The first block: only the 10 real ones.
        let (due, held) = b.take_due().unwrap();
        assert_eq!((due.len(), held), (10, false));
        b.add_block(10, pack(&due).unwrap(), false);
        let (due, held) = b.take_due().unwrap();
        assert_eq!((due.len(), held), (BLOCK, true));
        let packed_held = pack(&due).unwrap();
        // Only the real block may go.
        let p = b.pick().unwrap();
        assert!(matches!(p, Pick::Block { shift_ms: 0, .. }));
        b.confirm(&p);
        assert!(b.pick().is_none(), "nothing but held left");
        assert!(!b.has_sendable());
        // The release comes while the held block is being packed.
        let shift = 1_796_000_000_000_i64;
        b.release(shift);
        b.add_block(BLOCK, packed_held, true);
        assert_eq!(b.held(), 0);
        let mut seen = 0;
        while let Some(p) = b.pick() {
            match &p {
                Pick::Raw { body, .. } => {
                    // 600 + 1000 * 600 = the 601st held sample's stamp.
                    assert!(body.contains(&format!(" {}\n", 30_000 + BLOCK as i64 * 1000 + shift)));
                    seen += 1;
                }
                Pick::Block {
                    packed, shift_ms, ..
                } => {
                    assert_eq!(*shift_ms, shift);
                    let text = unpack(packed, *shift_ms).unwrap();
                    assert!(
                        text.starts_with(&format!(
                            "costos_temperature_01 0.5 {}\n",
                            30_000 + shift
                        ))
                    );
                    seen += 1;
                }
            }
            b.confirm(&p);
        }
        assert_eq!(seen, 2);
        assert!(b.is_empty());
    }

    /// The limit drops whole old blocks first, then old samples, never the
    /// newest, and counts them.
    #[test]
    fn limit_drops_the_oldest() {
        let one = sample(1).len();
        let mut b = Buffer::new(cfg(usize::MAX, one * 3));
        for k in 0..5 {
            b.push(sample(k));
        }
        assert_eq!(b.waiting(), 3);
        assert_eq!(b.dropped, 2);
        let mut b = Buffer::new(cfg(0, 4000));
        b.add_block(600, vec![0; 3000], false);
        b.add_block(600, vec![0; 900], false);
        b.push("x".repeat(200));
        assert_eq!(b.compressed(), 600, "the older block dropped");
        assert_eq!(b.dropped, 600);
    }

    /// Saved at a stop, loaded at the start, in order; the files are gone
    /// once loaded; held samples survive a restart within the same boot
    /// only.
    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("costosd-buffer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("metrics-queue.txt");
        let mut b = Buffer::new(cfg(2, usize::MAX));
        for k in 0..(2 + 2 * BLOCK) {
            b.push(sample(k));
        }
        while let Some((due, held)) = b.take_due() {
            let n = due.len();
            b.add_block(n, pack(&due).unwrap(), held);
        }
        b.hold();
        for k in 0..3 {
            b.push(held_sample(k));
        }
        let mut d = b.drain();
        // One released block, one held block, as a run can leave them.
        d.blocks[1].time = Time::Shift(-5);
        d.blocks.push(Block {
            id: 0,
            samples: 7,
            packed: pack(&[held_sample(9)]).unwrap(),
            time: Time::Held,
        });
        assert_eq!((d.blocks.len(), d.raw.len(), d.held_raw.len()), (3, 2, 3));
        save(&path, &d, Some("boot-a")).unwrap();
        let (d2, lost) = load(&path, Some("boot-a")).unwrap();
        assert_eq!(lost, 0);
        assert_eq!(d2.raw, d.raw);
        assert_eq!(d2.held_raw, d.held_raw);
        assert_eq!(
            d2.blocks.iter().map(|b| b.time).collect::<Vec<_>>(),
            [Time::Real, Time::Shift(-5), Time::Held]
        );
        assert_eq!(
            unpack(&d2.blocks[0].packed, 0).unwrap(),
            (0..BLOCK).map(sample).collect::<String>()
        );
        for p in [
            path.clone(),
            path.with_extension("blocks"),
            path.with_extension("held.txt"),
            path.with_extension("held-boot"),
        ] {
            assert!(!p.exists(), "{}", p.display());
        }
        assert_eq!(
            load(&path, Some("boot-a")).unwrap(),
            (Drained::default(), 0)
        );
        // Another boot: the held ones can't be placed in time any more.
        save(&path, &d, Some("boot-a")).unwrap();
        let (d3, lost) = load(&path, Some("boot-b")).unwrap();
        assert_eq!(lost, 3 + 7);
        assert!(!d3.has_held());
        assert_eq!(d3.blocks.len(), 2);
        let mut b = Buffer::new(cfg(2, usize::MAX));
        b.restore(d2);
        assert_eq!(b.waiting(), 2 + 2 * BLOCK + 3 + 7);
        assert_eq!(b.held(), 3 + 7);
        save(&path, &Drained::default(), None).unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_from_hours_and_mb() {
        let c = BufferConfig::new(1, 512);
        assert_eq!(c.raw_samples, 3600);
        assert_eq!(c.max_bytes, 512 * 1024 * 1024);
    }

    /// Fuzzing (`costos-fuzz`): a saved block and the stored text inside
    /// it. A block that a power cut or the SD card damaged must give text
    /// or an error (it is then dropped as damaged, `metrics.rs`), never a
    /// panic; and never more than [`MAX_UNPACKED`] (a "zip bomb" in the
    /// state directory must not eat the Pi's memory).
    #[test]
    fn fuzz_saved_block() {
        let samples: Vec<String> = (0..200).map(sample).collect();
        let packed = pack(&samples).unwrap();
        let stored = to_stored(&samples);
        let good = unpack(&packed, 3_600_000).unwrap();
        costos_fuzz::run("metrics_block", &[&packed], 4000, |b| {
            match unpack(b, 3_600_000) {
                Ok(t) => {
                    assert!(t.len() <= MAX_UNPACKED * 2, "unpacked {} bytes", t.len());
                    // The frame checksum and the empty-block rule: damage
                    // never turns into other text (see zstd_pack).
                    assert_eq!(t, good, "a damaged block gave other text");
                    true
                }
                Err(_) => false,
            }
        });
        costos_fuzz::run("metrics_stored_text", &[stored.as_bytes()], 20_000, |b| {
            let text = String::from_utf8_lossy(b);
            from_stored(&text, -3_600_000).is_ok()
        });
    }

    /// The waiting samples saved at a stop (`metrics.txt` and its
    /// siblings): read back or refused.
    #[test]
    fn fuzz_saved_text() {
        let dir = std::env::temp_dir().join(format!("costosd-fuzz-buffer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("metrics.txt");
        let mut b = Buffer::new(cfg(100, 1 << 20));
        for k in 0..50 {
            b.push(sample(k));
        }
        save(&path, &b.drain(), Some("boot-1")).unwrap();
        let seed = std::fs::read(&path).unwrap();
        costos_fuzz::run("metrics_saved_text", &[&seed], 2000, |bytes| {
            std::fs::write(&path, bytes).unwrap();
            match load(&path, Some("boot-1")) {
                Ok((d, _lost)) => {
                    let mut b = Buffer::new(cfg(100, 1 << 20));
                    b.restore(d);
                    true
                }
                Err(_) => false,
            }
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
