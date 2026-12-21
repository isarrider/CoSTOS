//! A small mutation fuzzer on stable Rust, for CoSTOS's parsers.
//!
//! **Why not cargo-fuzz.** `cargo fuzz` (libFuzzer) needs a nightly
//! toolchain and its coverage instrumentation. CoSTOS builds on stable
//! only, in CI and on the Pi, and the parsers to test are small: the
//! settings document, a backup file, the history and metrics files that a
//! power cut may leave half-written, the answers of vbus2influx, the
//! kernel's 1-Wire text, the S1 front end's edge times. For those, a
//! mutation fuzzer without coverage feedback finds what matters (a panic,
//! an endless loop, an allocation that eats the Pi's memory) in a few
//! seconds per million inputs, and runs in plain `cargo test`.
//!
//! **What a target is.** A closure that gets the bytes and must return
//! without panicking, whatever they are; it returns `true` when the input
//! was *accepted* (parsed into a valid value). Accepted mutants join the
//! seeds (up to [`MAX_CORPUS`]), so the fuzzer works its way into the
//! valid part of the input space instead of only producing garbage that
//! fails at the first byte. That is the poor man's coverage feedback.
//!
//! **The mutations** (1 to 8 per input):
//!
//! | Kind | What |
//! |---|---|
//! | bytes | flip a bit; set a byte to an "interesting" one (0, 0xff, 0x7f, 0x80, quotes, brackets, digits, `-`, `e`, `.`); insert or delete a run; duplicate a run; truncate; splice in part of another seed |
//! | JSON (where the seed is JSON) | parse it, pick a node, replace it with an edge value (0, −1, ±1e308, `i64::MAX`, `u64::MAX`, 1e-310, `""`, a 10 000-character string, `null`, `true`, `[]`, `{}`, 200 levels of nesting), delete an object key, add an unknown one, or swap two values; then write it back |
//!
//! **What fails a run.** A panic (caught, so the run can say which input),
//! or one call taking longer than [`SLOW`] (an endless or quadratic loop).
//! The failing input is written to `target/fuzz-crashes/<name>-<n>.bin`
//! and the test fails with its first bytes, the seed it came from and how
//! to replay it.
//!
//! **How long.** [`run`] does `iterations` inputs in `cargo test`, a few
//! thousand, in seconds; the environment variable `COSTOS_FUZZ_ITERS`
//! overrides it for a long run (`COSTOS_FUZZ_ITERS=2000000 cargo test
//! --release fuzz`). `COSTOS_FUZZ_SEED` changes the random sequence; the
//! default is fixed per target, so CI is repeatable.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The most seeds kept (the given ones plus accepted mutants).
pub const MAX_CORPUS: usize = 256;

/// One call longer than this fails the run as a hang.
pub const SLOW: Duration = Duration::from_secs(2);

/// Bytes a parser of JSON, numbers or text is likely to trip over.
const INTERESTING: &[u8] = b"\0\xff\x7f\x80\"{}[],:-+0019.eE\\\n ";

/// xorshift64*: small, fast, good enough for picking mutations.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A generator from a seed (0 becomes a fixed non-zero value).
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    /// The next 64 random bits.
    pub const fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number below `n` (0 for `n == 0`).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        // The modulo bias is irrelevant here.
        let n64 = u64::try_from(n).unwrap_or(u64::MAX);
        usize::try_from(self.next().checked_rem(n64).unwrap_or(0)).unwrap_or(0)
    }

    /// True with probability 1/n.
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// A seed from the target's name, so each target has its own fixed
/// sequence unless `COSTOS_FUZZ_SEED` says otherwise.
fn seed_for(name: &str) -> u64 {
    if let Some(s) = std::env::var("COSTOS_FUZZ_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        return s;
    }
    // FNV-1a.
    name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// How many inputs: `COSTOS_FUZZ_ITERS` or the target's default.
#[must_use]
pub fn iterations(default: usize) -> usize {
    std::env::var("COSTOS_FUZZ_ITERS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

/// One byte-level mutation of `data`, using `others` for splices.
pub fn mutate_bytes(rng: &mut Rng, data: &mut Vec<u8>, others: &[Vec<u8>]) {
    let len = data.len();
    match rng.below(8) {
        // Flip one bit.
        0 if len > 0 => {
            let i = rng.below(len);
            if let Some(b) = data.get_mut(i) {
                *b ^= 1 << rng.below(8);
            }
        }
        // An interesting byte.
        1 if len > 0 => {
            let i = rng.below(len);
            let v = INTERESTING
                .get(rng.below(INTERESTING.len()))
                .copied()
                .unwrap_or(0);
            if let Some(b) = data.get_mut(i) {
                *b = v;
            }
        }
        // Insert a run of random or repeated bytes.
        2 => {
            let at = rng.below(len.saturating_add(1));
            let n = 1usize.saturating_add(rng.below(16));
            let fill = u8::try_from(rng.below(256)).unwrap_or(0);
            let run: Vec<u8> = (0..n)
                .map(|_| {
                    if rng.one_in(2) {
                        fill
                    } else {
                        u8::try_from(rng.below(256)).unwrap_or(0)
                    }
                })
                .collect();
            data.splice(at..at, run);
        }
        // Delete a run.
        3 if len > 0 => {
            let at = rng.below(len);
            let n = 1usize
                .saturating_add(rng.below(16))
                .min(len.saturating_sub(at));
            data.drain(at..at.saturating_add(n));
        }
        // Duplicate a run (repetition is what breaks counters and lengths).
        4 if len > 0 => {
            let at = rng.below(len);
            let n = 1usize
                .saturating_add(rng.below(64))
                .min(len.saturating_sub(at));
            let run: Vec<u8> = data.get(at..at.saturating_add(n)).unwrap_or(&[]).to_vec();
            let to = rng.below(len.saturating_add(1));
            data.splice(to..to, run);
        }
        // Truncate: a file cut off by a power cut.
        5 if len > 0 => data.truncate(rng.below(len)),
        // Splice in part of another seed.
        6 if !others.is_empty() => {
            if let Some(o) = others.get(rng.below(others.len()))
                && !o.is_empty()
            {
                let from = rng.below(o.len());
                let n = 1usize
                    .saturating_add(rng.below(64))
                    .min(o.len().saturating_sub(from));
                let at = rng.below(len.saturating_add(1));
                let part = o.get(from..from.saturating_add(n)).unwrap_or(&[]).to_vec();
                data.splice(at..at, part);
            }
        }
        // Overwrite 2, 4 or 8 bytes with an edge integer (binary formats).
        _ if len >= 8 => {
            let edge: [u64; 6] = [0, 1, u64::MAX, u64::MAX >> 1, 1 << 63, 0x8000_0000];
            let v = edge
                .get(rng.below(edge.len()))
                .copied()
                .unwrap_or(0)
                .to_le_bytes();
            let w = [2usize, 4, 8].get(rng.below(3)).copied().unwrap_or(4);
            let at = rng.below(len.saturating_sub(w).saturating_add(1));
            for (k, b) in v.iter().take(w).enumerate() {
                if let Some(d) = data.get_mut(at.saturating_add(k)) {
                    *d = *b;
                }
            }
        }
        _ => {}
    }
}

/// An edge-case JSON value.
fn edge_value(rng: &mut Rng) -> Value {
    match rng.below(15) {
        0 => Value::from(0),
        1 => Value::from(-1),
        2 => serde_json::Number::from_f64(1e308).map_or(Value::Null, Value::Number),
        3 => serde_json::Number::from_f64(-1e308).map_or(Value::Null, Value::Number),
        4 => Value::from(i64::MAX),
        5 => Value::from(u64::MAX),
        6 => serde_json::Number::from_f64(1e-310).map_or(Value::Null, Value::Number),
        7 => Value::from(""),
        8 => Value::from("x".repeat(10_000)),
        9 => Value::Null,
        10 => Value::Bool(rng.one_in(2)),
        11 => Value::Array(Vec::new()),
        12 => Value::Object(serde_json::Map::new()),
        13 => {
            // Deep nesting: a recursive reader must not overflow its stack.
            let mut v = Value::from(1);
            for _ in 0..200 {
                v = Value::Array(vec![v]);
            }
            v
        }
        _ => Value::from(i64::MIN),
    }
}

/// All paths to nodes of a JSON tree (as indices into objects/arrays).
fn paths(v: &Value, here: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    out.push(here.clone());
    let children: Vec<&Value> = match v {
        Value::Object(m) => m.values().collect(),
        Value::Array(a) => a.iter().collect(),
        _ => Vec::new(),
    };
    for (i, c) in children.into_iter().enumerate() {
        here.push(i);
        paths(c, here, out);
        here.pop();
    }
}

/// The node at a path.
fn node_mut<'a>(v: &'a mut Value, path: &[usize]) -> Option<&'a mut Value> {
    let Some((first, rest)) = path.split_first() else {
        return Some(v);
    };
    let child = match v {
        Value::Object(m) => m.values_mut().nth(*first)?,
        Value::Array(a) => a.get_mut(*first)?,
        _ => return None,
    };
    node_mut(child, rest)
}

/// One JSON-level mutation; `None` if `data` isn't JSON.
pub fn mutate_json(rng: &mut Rng, data: &[u8]) -> Option<Vec<u8>> {
    let mut v: Value = serde_json::from_slice(data).ok()?;
    let mut all = Vec::new();
    paths(&v, &mut Vec::new(), &mut all);
    let path = all.get(rng.below(all.len()))?.clone();
    let node = node_mut(&mut v, &path)?;
    match rng.below(4) {
        // Replace the node with an edge value.
        0 | 1 => *node = edge_value(rng),
        // Delete a key / an element.
        2 => match node {
            Value::Object(m) if !m.is_empty() => {
                let k = m.keys().nth(rng.below(m.len())).cloned();
                if let Some(k) = k {
                    m.remove(&k);
                }
            }
            Value::Array(a) if !a.is_empty() => {
                let i = rng.below(a.len());
                a.remove(i);
            }
            _ => *node = edge_value(rng),
        },
        // Add an unknown key / an element.
        _ => match node {
            Value::Object(m) => {
                m.insert(format!("unknown_{}", rng.below(100)), edge_value(rng));
            }
            Value::Array(a) => a.push(edge_value(rng)),
            _ => *node = edge_value(rng),
        },
    }
    serde_json::to_vec(&v).ok()
}

/// Runs a target on `iterations` mutated inputs (see the module docs).
///
/// # Panics
///
/// When the target panics or takes longer than [`SLOW`] on an input: the
/// message names the input, which is also saved to
/// `target/fuzz-crashes/`.
pub fn run<F>(name: &str, seeds: &[&[u8]], default_iterations: usize, mut target: F)
where
    F: FnMut(&[u8]) -> bool,
{
    let n = iterations(default_iterations);
    let mut rng = Rng::new(seed_for(name));
    let mut corpus: Vec<Vec<u8>> = seeds.iter().map(|s| s.to_vec()).collect();
    if corpus.is_empty() {
        corpus.push(Vec::new());
    }
    // The seeds themselves first: each must be handled, valid or not.
    let mut inputs_tried = 0usize;
    let mut accepted = 0usize;
    for i in 0..n.saturating_add(corpus.len()) {
        let input: Vec<u8> = if let Some(s) = seeds.get(i) {
            s.to_vec()
        } else {
            let mut d = corpus
                .get(rng.below(corpus.len()))
                .cloned()
                .unwrap_or_default();
            let rounds = 1usize.saturating_add(rng.below(8));
            for _ in 0..rounds {
                if rng.one_in(3)
                    && let Some(j) = mutate_json(&mut rng, &d)
                {
                    d = j;
                    continue;
                }
                mutate_bytes(&mut rng, &mut d, &corpus);
            }
            d
        };
        let t = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| target(&input)));
        let took = t.elapsed();
        inputs_tried = inputs_tried.saturating_add(1);
        let failed = match &result {
            Err(_) => Some("panicked"),
            Ok(_) if took > SLOW => Some("took too long"),
            Ok(_) => None,
        };
        if let Some(why) = failed {
            let dir =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fuzz-crashes");
            let _ = std::fs::create_dir_all(&dir);
            let file = dir.join(format!("{name}-{i}.bin"));
            let _ = std::fs::write(&file, &input);
            let head: String =
                String::from_utf8_lossy(input.get(..input.len().min(200)).unwrap_or(&[]))
                    .into_owned();
            panic!(
                "fuzz target {name}: input {i} {why} ({took:?}), saved to {}; first bytes: {head:?}",
                file.display()
            );
        }
        if matches!(result, Ok(true)) {
            accepted = accepted.saturating_add(1);
            if corpus.len() < MAX_CORPUS && i >= seeds.len() {
                corpus.push(input);
            }
        }
    }
    // One line per target, so a long run shows what it did.
    println!(
        "fuzz {name}: {inputs_tried} inputs, {accepted} accepted, corpus {}",
        corpus.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine itself: a target that panics on one byte pattern is
    /// caught and reported (a fuzzer that can't find a planted bug
    /// proves nothing).
    #[test]
    fn finds_a_planted_panic() {
        let r = catch_unwind(|| {
            run("planted", &[b"{\"a\": 1}"], 20_000, |d| {
                assert!(!d.contains(&b'\xff'), "planted");
                true
            });
        });
        assert!(r.is_err(), "the planted panic must be found");
    }

    /// JSON mutations always give a document, and it reads back as JSON
    /// except where the 200-level nesting went in: serde_json refuses
    /// more than 128 levels, which is what that edge value tests.
    #[test]
    fn json_mutations_stay_json() {
        let mut rng = Rng::new(7);
        let seed = br#"{"a":{"b":[1,2,{"c":"x"}]},"d":true}"#;
        let out: Vec<Vec<u8>> = (0..500)
            .filter_map(|_| mutate_json(&mut rng, seed))
            .collect();
        assert_eq!(out.len(), 500);
        for v in out {
            let deep = v.windows(150).any(|w| w.iter().all(|b| *b == b'['));
            assert!(deep || serde_json::from_slice::<Value>(&v).is_ok());
        }
    }
}
