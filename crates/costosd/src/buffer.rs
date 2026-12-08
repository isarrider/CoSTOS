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
//! | newer than `--metrics-raw-hours` (default 1 h) | text, as it will be sent | 2.3 KB, **≈ 8 MB an hour** | sent as it is; nothing to undo |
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
//! **The limit** is `--metrics-buffer-mb` (default 512 MB) for both kinds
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
//! **Across a restart** ([`save`], [`load`]): the uncompressed samples go
//! to `metrics-queue.txt`, each block to its own file
//! `metrics-queue.blocks/NNNNNNNNNN-SSS.zst` (number, samples), written only
//! at the stop: no SD card wear while VictoriaMetrics is unreachable.
//! `zstdcat` shows a block in the stored form above (`apt install zstd`).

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
    /// Samples kept uncompressed (the newest): `--metrics-raw-hours` × 3600.
    pub raw_samples: usize,
    /// Everything together at most this many bytes: `--metrics-buffer-mb`.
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

/// A compressed block: `samples` seconds in the stored form, zstd.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// Running number (unique within a run; the file name across runs).
    pub id: u64,
    /// Samples in it.
    pub samples: usize,
    /// The stored form, zstd level 3.
    pub packed: Vec<u8>,
}

/// One request's worth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Uncompressed samples by sequence number, and their text.
    Raw { seqs: Vec<u64>, body: String },
    /// The oldest block, still in the stored form ([`wire_body`] turns it
    /// into a request body).
    Block { id: u64, packed: Vec<u8> },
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
/// (every line with its stamp again).
pub fn from_stored(stored: &str) -> io::Result<String> {
    let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_owned());
    let mut out = String::with_capacity(stored.len().saturating_add(stored.len() / 2));
    let mut stamp: Option<&str> = None;
    for line in stored.lines() {
        if let Some(st) = line.strip_prefix('@') {
            stamp = Some(st);
        } else if let Some(whole) = line.strip_prefix('!') {
            out.push_str(whole);
            out.push('\n');
        } else {
            let st = stamp.ok_or_else(|| bad("stored block: a line before the first sample"))?;
            // Writing to a String cannot fail.
            let _ = writeln!(out, "{line} {st}");
        }
    }
    Ok(out)
}

/// zstd at `level`.
fn zstd_pack(data: &[u8], level: i32) -> io::Result<Vec<u8>> {
    zstd::bulk::compress(data, level)
}

/// zstd back, at most [`MAX_UNPACKED`].
fn zstd_unpack(data: &[u8]) -> io::Result<Vec<u8>> {
    zstd::bulk::decompress(data, MAX_UNPACKED)
}

/// Samples → a block's packed bytes (the stored form, zstd level 3).
pub fn pack(samples: &[String]) -> io::Result<Vec<u8>> {
    zstd_pack(to_stored(samples).as_bytes(), STORE_LEVEL)
}

/// A block's packed bytes → the samples' text.
pub fn unpack(packed: &[u8]) -> io::Result<String> {
    let stored = String::from_utf8(zstd_unpack(packed)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    from_stored(&stored)
}

/// A block's packed bytes → a request body: the text, zstd level 1, for
/// `Content-Encoding: zstd`.
pub fn wire_body(packed: &[u8]) -> io::Result<Vec<u8>> {
    zstd_pack(unpack(packed)?.as_bytes(), SEND_LEVEL)
}

/// The buffer itself (no threads, no network: `metrics` drives it).
#[derive(Debug)]
pub struct Buffer {
    cfg: BufferConfig,
    raw: VecDeque<(u64, String)>,
    raw_bytes: usize,
    blocks: VecDeque<Block>,
    block_bytes: usize,
    /// Samples in all blocks.
    block_samples: usize,
    next_seq: u64,
    next_block: u64,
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
            dropped: 0,
            sent: 0,
            block_turn: false,
        }
    }

    /// Samples waiting, uncompressed and in blocks.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.raw.len().saturating_add(self.block_samples)
    }

    /// Samples waiting in compressed blocks.
    #[must_use]
    pub const fn compressed(&self) -> usize {
        self.block_samples
    }

    /// Bytes held, both kinds.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.raw_bytes.saturating_add(self.block_bytes)
    }

    /// Whether nothing waits.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty() && self.blocks.is_empty()
    }

    /// Queues one sample (the newest), then enforces the limit.
    pub fn push(&mut self, sample: String) {
        self.raw_bytes = self.raw_bytes.saturating_add(sample.len());
        self.raw.push_back((self.next_seq, sample));
        self.next_seq = self.next_seq.wrapping_add(1);
        self.enforce_limit();
    }

    /// Drops the oldest until the limit holds: whole blocks first, then
    /// uncompressed samples. The newest sample always stays.
    fn enforce_limit(&mut self) {
        while self.bytes() > self.cfg.max_bytes {
            if let Some(b) = self.blocks.pop_front() {
                self.block_bytes = self.block_bytes.saturating_sub(b.packed.len());
                self.block_samples = self.block_samples.saturating_sub(b.samples);
                self.dropped = self.dropped.saturating_add(b.samples as u64);
            } else if self.raw.len() > 1 {
                if let Some((_, s)) = self.raw.pop_front() {
                    self.raw_bytes = self.raw_bytes.saturating_sub(s.len());
                    self.dropped = self.dropped.saturating_add(1);
                }
            } else {
                break;
            }
        }
    }

    /// The oldest uncompressed samples due for compression: a full block
    /// beyond the uncompressed window, taken out (the caller packs them
    /// without holding any lock, then calls [`Self::add_block`]).
    pub fn take_due(&mut self) -> Option<Vec<String>> {
        if self.raw.len().saturating_sub(self.cfg.raw_samples) < BLOCK {
            return None;
        }
        let taken: Vec<String> = self.raw.drain(..BLOCK).map(|(_, s)| s).collect();
        let n: usize = taken.iter().map(String::len).sum();
        self.raw_bytes = self.raw_bytes.saturating_sub(n);
        Some(taken)
    }

    /// A packed block made from [`Self::take_due`]'s samples (always newer
    /// than the blocks already here).
    pub fn add_block(&mut self, samples: usize, packed: Vec<u8>) {
        self.block_bytes = self.block_bytes.saturating_add(packed.len());
        self.block_samples = self.block_samples.saturating_add(samples);
        self.blocks.push_back(Block {
            id: self.next_block,
            samples,
            packed,
        });
        self.next_block = self.next_block.wrapping_add(1);
        self.enforce_limit();
    }

    /// The next request: uncompressed samples or the oldest block,
    /// alternating when both wait.
    pub fn pick(&mut self) -> Option<Pick> {
        let use_block = match (self.raw.is_empty(), self.blocks.is_empty()) {
            (true, true) => return None,
            (true, false) => true,
            (false, true) => false,
            (false, false) => {
                self.block_turn = !self.block_turn;
                self.block_turn
            }
        };
        if use_block {
            return self.blocks.front().map(|b| Pick::Block {
                id: b.id,
                packed: b.packed.clone(),
            });
        }
        let n = self.raw.len();
        let oldest = n.saturating_sub(1).min(BATCH.saturating_sub(1));
        let mut seqs = Vec::with_capacity(oldest.saturating_add(1));
        let mut body = String::new();
        for (seq, text) in self.raw.iter().take(oldest).chain(self.raw.back()) {
            seqs.push(*seq);
            body.push_str(text);
        }
        Some(Pick::Raw { seqs, body })
    }

    /// VictoriaMetrics confirmed a request: its samples leave.
    pub fn confirm(&mut self, pick: &Pick) {
        match pick {
            Pick::Raw { seqs, .. } => {
                let before = self.raw.len();
                let mut freed = 0_usize;
                self.raw.retain(|(seq, s)| {
                    let keep = !seqs.contains(seq);
                    if !keep {
                        freed = freed.saturating_add(s.len());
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

    /// A block that can't be turned into a request (damaged) is dropped
    /// and counted, so it doesn't block the queue forever.
    pub fn discard(&mut self, id: u64) {
        if let Some(b) = self.remove_block(id) {
            self.dropped = self.dropped.saturating_add(b.samples as u64);
        }
    }

    fn remove_block(&mut self, id: u64) -> Option<Block> {
        let pos = self.blocks.iter().position(|b| b.id == id)?;
        let b = self.blocks.remove(pos)?;
        self.block_bytes = self.block_bytes.saturating_sub(b.packed.len());
        self.block_samples = self.block_samples.saturating_sub(b.samples);
        Some(b)
    }

    /// Everything that waits, for [`save`]: the blocks (oldest first) and
    /// the uncompressed samples (oldest first). The buffer is empty after.
    pub fn drain(&mut self) -> (Vec<Block>, Vec<String>) {
        let blocks: Vec<Block> = self.blocks.drain(..).collect();
        let raw: Vec<String> = self.raw.drain(..).map(|(_, s)| s).collect();
        self.raw_bytes = 0;
        self.block_bytes = 0;
        self.block_samples = 0;
        (blocks, raw)
    }

    /// Puts saved samples back (at the start, before any new one): blocks
    /// first, then the uncompressed samples.
    pub fn restore(&mut self, blocks: Vec<Block>, raw: Vec<String>) {
        for b in blocks {
            self.add_block(b.samples, b.packed);
        }
        for s in raw {
            self.push(s);
        }
    }
}

/// The separator line between samples in the text file (a comment in
/// Prometheus' text format, so a stray one would be harmless).
const SAMPLE_MARK: &str = "# costos sample";

/// The block directory next to the text file.
fn block_dir(text_path: &Path) -> PathBuf {
    text_path.with_extension("blocks")
}

/// Writes what waits: the text file (atomically, a temporary file renamed
/// over it) and one file per block. With nothing, removes both.
pub fn save(text_path: &Path, blocks: &[Block], raw: &[String]) -> io::Result<()> {
    let dir = block_dir(text_path);
    // Old blocks from an earlier save would be sent twice: clear first.
    match std::fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    if !blocks.is_empty() {
        std::fs::create_dir_all(&dir)?;
        for (k, b) in blocks.iter().enumerate() {
            // Numbered by position, so the order survives the restart.
            std::fs::write(dir.join(format!("{k:010}-{}.zst", b.samples)), &b.packed)?;
        }
    }
    if raw.is_empty() {
        return match std::fs::remove_file(text_path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let mut body = String::with_capacity(raw.iter().map(String::len).sum::<usize>());
    for s in raw {
        body.push_str(SAMPLE_MARK);
        body.push('\n');
        body.push_str(s);
        if !s.ends_with('\n') {
            body.push('\n');
        }
    }
    let tmp = text_path.with_extension("tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, text_path)
}

/// Reads what [`save`] wrote and removes it; nothing if there is nothing.
/// Blocks from before 2026-12-08 (gzip, `.gz`) are skipped: they can't be
/// sent any more.
pub fn load(text_path: &Path) -> io::Result<(Vec<Block>, Vec<String>)> {
    let dir = block_dir(text_path);
    let mut blocks = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            let mut files: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            files.sort();
            for f in files {
                if f.extension().and_then(|e| e.to_str()) != Some("zst") {
                    continue;
                }
                // `NNNNNNNNNN-SSS.zst`: the sample count after the dash.
                let samples = f
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.split_once('-'))
                    .and_then(|(_, n)| n.parse::<usize>().ok());
                if let Some(samples) = samples {
                    blocks.push(Block {
                        id: 0,
                        samples,
                        packed: std::fs::read(&f)?,
                    });
                }
            }
            std::fs::remove_dir_all(&dir)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let raw = match std::fs::read_to_string(text_path) {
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
            std::fs::remove_file(text_path)?;
            out
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    Ok((blocks, raw))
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

    fn cfg(raw: usize, max: usize) -> BufferConfig {
        BufferConfig {
            raw_samples: raw,
            max_bytes: max,
        }
    }

    /// The stored form round-trips exactly, odd lines included; packed it
    /// is far smaller than the text.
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
        let back = from_stored(&stored).unwrap();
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
        assert_eq!(unpack(&packed).unwrap(), expected);
        assert!(
            packed.len() * 20 < expected.len(),
            "{} vs {}",
            packed.len(),
            expected.len()
        );
        // The request body is plain zstd of the text.
        let wire = wire_body(&packed).unwrap();
        assert_eq!(
            zstd::bulk::decompress(&wire, MAX_UNPACKED).unwrap(),
            expected.as_bytes()
        );
        // Damaged data is an error, not a panic.
        assert!(unpack(&packed[..packed.len() / 2]).is_err());
        assert!(from_stored("line before any sample\n").is_err());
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
        let due = b.take_due().unwrap();
        assert_eq!(due.len(), BLOCK);
        assert_eq!(due[0], sample(0), "the oldest");
        b.add_block(due.len(), pack(&due).unwrap());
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
        let due = b.take_due().unwrap();
        b.add_block(BLOCK, pack(&due).unwrap());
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
        b.add_block(5, vec![1, 2, 3]);
        let Some(Pick::Block { id, .. }) = b.pick() else {
            panic!("a block")
        };
        b.discard(id);
        assert!(b.is_empty());
        assert_eq!(b.dropped, 5);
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
        b.add_block(600, vec![0; 3000]);
        b.add_block(600, vec![0; 900]);
        b.push("x".repeat(200));
        assert_eq!(b.compressed(), 600, "the older block dropped");
        assert_eq!(b.dropped, 600);
    }

    /// Saved at a stop, loaded at the start, in order; the files are gone
    /// once loaded; old gzip blocks are skipped.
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
        while let Some(due) = b.take_due() {
            let n = due.len();
            b.add_block(n, pack(&due).unwrap());
        }
        let (blocks, raw) = b.drain();
        assert_eq!((blocks.len(), raw.len()), (2, 2));
        save(&path, &blocks, &raw).unwrap();
        // A leftover gzip block from an older version.
        std::fs::write(
            path.with_extension("blocks").join("0000000099-600.gz"),
            b"old",
        )
        .unwrap();
        let (blocks2, raw2) = load(&path).unwrap();
        assert_eq!(raw2, raw);
        assert_eq!(blocks2.len(), 2, "the .gz one skipped");
        assert_eq!(
            unpack(&blocks2[0].packed).unwrap(),
            (0..BLOCK).map(sample).collect::<String>()
        );
        assert_eq!(blocks2[1].samples, BLOCK);
        assert!(!path.exists() && !path.with_extension("blocks").exists());
        assert_eq!(load(&path).unwrap(), (Vec::new(), Vec::new()));
        let mut b = Buffer::new(cfg(2, usize::MAX));
        b.restore(blocks2, raw2);
        assert_eq!(b.waiting(), 2 + 2 * BLOCK);
        save(&path, &[], &[]).unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_from_hours_and_mb() {
        let c = BufferConfig::new(1, 512);
        assert_eq!(c.raw_samples, 3600);
        assert_eq!(c.max_bytes, 512 * 1024 * 1024);
    }
}
