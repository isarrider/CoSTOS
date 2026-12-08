//! The metric samples waiting for VictoriaMetrics: uncompressed for the
//! newest hours, losslessly compressed after that (ARCHITECTURE 6.5).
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
//! | older | **gzip blocks of 600 samples** (10 minutes), level 6 | ≈ 190 B, **≈ 16 MB a day** (12×) | lossless; sent exactly as stored, with `Content-Encoding: gzip`, which VictoriaMetrics' import reads |
//!
//! Measured on 3600 simulated midday samples (pump running): gzip -1
//! 10.0×, -6 12.4×, -9 13.3×; level 6 is the usual balance, about 10 ms of
//! CPU per block on a Pi 5, once per 10 minutes, in the sender thread.
//!
//! **The limit** is `--metrics-buffer-mb` (default 512 MB) for both
//! together. With the default 1 h uncompressed that is about 31 days of
//! outage; beyond it the oldest block (or, without blocks, the oldest
//! sample) is dropped and counted.
//!
//! **Why gzip** (measured on the same midday hour, 600-sample blocks):
//!
//! | Method | Ratio | Per day | CPU per block (x86) | VictoriaMetrics reads it as stored | Rust | Rating |
//! |---|---|---|---|---|---|---|
//! | **gzip -6** | 12.4× | 16 MB | 10 ms | yes, every version (`Content-Encoding: gzip`) | `flate2`, pure Rust | 🟢 chosen |
//! | zstd -3 | 25.8× | 7.8 MB | 2 ms | only recent versions (zstd for all ingestion protocols since 2025) | `zstd` wraps the C library; pure-Rust encoders are weaker | 🟡 |
//! | xz -6 | 45.8× | 4.4 MB | 470 ms | no: would have to be unpacked before sending | C library | 🟡 |
//!
//! The difference only shows in outages of weeks (512 MB: 31 days with
//! gzip, about two months with zstd); gzip works with any VictoriaMetrics
//! and needs no C code. Switching later is local to this file.
//!
//! **Sending**: every request carries either the newest uncompressed
//! samples (the newest always, so live dashboards recover at once, plus
//! the oldest waiting ones, up to 600) or one compressed block. With both
//! waiting the sender alternates, so the backlog of blocks drains while
//! the live data keeps flowing. Order doesn't matter to VictoriaMetrics:
//! every line carries its own time stamp.
//!
//! **Across a restart** ([`save`], [`load`]): the uncompressed
//! samples go to `metrics-queue.txt`, each block to its own file
//! `metrics-queue.blocks/NNNNNNNNNN-SSS.gz` (number, samples; `zcat`
//! shows it), written only at the stop. Nothing is written while
//! VictoriaMetrics is unreachable: no SD card wear for a rare case.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;

/// Samples per compressed block (10 minutes).
pub const BLOCK: usize = 600;

/// Samples per uncompressed request (the newest plus up to 599 oldest).
pub const BATCH: usize = 600;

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

/// A compressed block: `samples` seconds, gzip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// Running number (unique within a run; the file name across runs).
    pub id: u64,
    /// Samples in it.
    pub samples: usize,
    /// The gzip stream, sent as it is.
    pub gz: Vec<u8>,
}

/// One request's worth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Uncompressed samples by sequence number, and their text.
    Raw { seqs: Vec<u64>, body: String },
    /// The oldest compressed block.
    Block { id: u64, gz: Vec<u8> },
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

/// gzip at level 6 (module docs).
pub fn compress(text: &str) -> io::Result<Vec<u8>> {
    let mut e = GzEncoder::new(Vec::with_capacity(text.len() / 8), Compression::new(6));
    e.write_all(text.as_bytes())?;
    e.finish()
}

/// The text of a gzip block (tests; a saved block on disk: `zcat`).
#[cfg(test)]
pub fn decompress(gz: &[u8]) -> io::Result<String> {
    use std::io::Read as _;
    let mut s = String::new();
    flate2::read::GzDecoder::new(gz).read_to_string(&mut s)?;
    Ok(s)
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
                self.block_bytes = self.block_bytes.saturating_sub(b.gz.len());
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
    /// beyond the uncompressed window, taken out (the caller compresses
    /// them without holding any lock, then calls [`Self::add_block`]).
    pub fn take_due(&mut self) -> Option<Vec<String>> {
        if self.raw.len().saturating_sub(self.cfg.raw_samples) < BLOCK {
            return None;
        }
        let taken: Vec<String> = self.raw.drain(..BLOCK).map(|(_, s)| s).collect();
        let n: usize = taken.iter().map(String::len).sum();
        self.raw_bytes = self.raw_bytes.saturating_sub(n);
        Some(taken)
    }

    /// A compressed block made from [`Self::take_due`]'s samples (always
    /// newer than the blocks already here).
    pub fn add_block(&mut self, samples: usize, gz: Vec<u8>) {
        self.block_bytes = self.block_bytes.saturating_add(gz.len());
        self.block_samples = self.block_samples.saturating_add(samples);
        self.blocks.push_back(Block {
            id: self.next_block,
            samples,
            gz,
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
                gz: b.gz.clone(),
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
                if let Some(pos) = self.blocks.iter().position(|b| b.id == *id) {
                    if let Some(b) = self.blocks.remove(pos) {
                        self.block_bytes = self.block_bytes.saturating_sub(b.gz.len());
                        self.block_samples = self.block_samples.saturating_sub(b.samples);
                        self.sent = self.sent.saturating_add(b.samples as u64);
                    }
                }
            }
        }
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
            self.add_block(b.samples, b.gz);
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
            std::fs::write(dir.join(format!("{k:010}-{}.gz", b.samples)), &b.gz)?;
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
pub fn load(text_path: &Path) -> io::Result<(Vec<Block>, Vec<String>)> {
    let dir = block_dir(text_path);
    let mut blocks = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            let mut files: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            files.sort();
            for f in files {
                // `NNNNNNNNNN-SSS.gz`: the sample count after the dash.
                let samples = f
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.split_once('-'))
                    .and_then(|(_, n)| n.trim_end_matches(".gz").parse::<usize>().ok());
                if let Some(samples) = samples {
                    blocks.push(Block {
                        id: 0,
                        samples,
                        gz: std::fs::read(&f)?,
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
        format!(
            "costos_temperature_01 {}.5 {}\ncostos_relay_01 0 {}\n",
            k % 90,
            k * 1000,
            k * 1000
        )
    }

    fn cfg(raw: usize, max: usize) -> BufferConfig {
        BufferConfig {
            raw_samples: raw,
            max_bytes: max,
        }
    }

    /// Beyond the uncompressed window, whole blocks are taken out; the
    /// block decompresses to exactly the samples (lossless).
    #[test]
    fn compresses_losslessly_beyond_the_window() {
        let mut b = Buffer::new(cfg(100, usize::MAX));
        for k in 0..(100 + BLOCK - 1) {
            b.push(sample(k));
        }
        assert!(b.take_due().is_none(), "not a whole block beyond yet");
        b.push(sample(100 + BLOCK - 1));
        let due = b.take_due().unwrap();
        assert_eq!(due.len(), BLOCK);
        assert_eq!(due[0], sample(0), "the oldest");
        let text: String = due.concat();
        let gz = compress(&text).unwrap();
        assert!(gz.len() * 5 < text.len(), "{} vs {}", gz.len(), text.len());
        assert_eq!(decompress(&gz).unwrap(), text);
        b.add_block(due.len(), gz);
        assert_eq!(b.waiting(), 100 + BLOCK);
        assert_eq!(b.compressed(), BLOCK);
    }

    /// Sending alternates between the live samples and the backlog; a
    /// confirmation removes exactly what was sent.
    #[test]
    fn alternates_and_confirms() {
        let mut b = Buffer::new(cfg(0, usize::MAX));
        for k in 0..BLOCK {
            b.push(sample(k));
        }
        let due = b.take_due().unwrap();
        b.add_block(BLOCK, compress(&due.concat()).unwrap());
        b.push(sample(9000));
        b.push(sample(9001));
        let first = b.pick().unwrap();
        let second = b.pick().unwrap();
        let kinds = [&first, &second].map(|p| matches!(p, Pick::Block { .. }));
        assert!(kinds[0] != kinds[1], "one of each: {kinds:?}");
        for p in [&first, &second] {
            if let Pick::Raw { body, .. } = p {
                // The newest is always in a raw request.
                assert!(body.contains(" 9001000\n"));
            }
            b.confirm(p);
        }
        assert!(b.is_empty());
        assert_eq!(b.sent, BLOCK as u64 + 2);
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
        // Blocks go first.
        let mut b = Buffer::new(cfg(0, 4000));
        b.add_block(600, vec![0; 3000]);
        b.add_block(600, vec![0; 900]);
        b.push("x".repeat(200));
        assert_eq!(b.compressed(), 600, "the older block dropped");
        assert_eq!(b.dropped, 600);
    }

    /// Saved at a stop, loaded at the start, in order; the files are gone
    /// once loaded.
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
            b.add_block(n, compress(&due.concat()).unwrap());
        }
        let (blocks, raw) = b.drain();
        assert_eq!((blocks.len(), raw.len()), (2, 2));
        save(&path, &blocks, &raw).unwrap();
        assert!(path.with_extension("blocks").is_dir());
        let (blocks2, raw2) = load(&path).unwrap();
        assert_eq!(raw2, raw);
        assert_eq!(blocks2.len(), 2);
        assert_eq!(
            decompress(&blocks2[0].gz).unwrap(),
            (0..BLOCK).map(sample).collect::<String>()
        );
        assert_eq!(blocks2[1].samples, BLOCK);
        assert!(!path.exists() && !path.with_extension("blocks").exists());
        assert_eq!(load(&path).unwrap(), (Vec::new(), Vec::new()));
        // Restored: blocks and samples back, nothing lost.
        let mut b = Buffer::new(cfg(2, usize::MAX));
        b.restore(blocks2, raw2);
        assert_eq!(b.waiting(), 2 + 2 * BLOCK);
        // Nothing left: nothing on disk.
        save(&path, &[], &[]).unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_from_hours_and_mb() {
        let c = BufferConfig::new(24, 512);
        assert_eq!(c.raw_samples, 86_400);
        assert_eq!(c.max_bytes, 512 * 1024 * 1024);
    }
}
