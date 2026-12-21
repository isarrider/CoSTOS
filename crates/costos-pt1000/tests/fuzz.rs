//! Fuzzing the S1 decoder (`costos-fuzz`): the edge times come from the
//! kernel's GPIO events, so a noisy roof cable, a missed edge or a stuck
//! line gives any sequence at all. `decode` must answer with a duty or
//! an error, never panic, and a duty must be a real fraction (between 0
//! and 1, finite), or the temperature computed from it would be nonsense
//! the plausibility checks have to catch instead.

#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing
)]

use costos_pt1000::edges::{Edge, EdgeConfig, decode};

/// Bytes → edges: 5 bytes each, a 4-byte gap in ns (little endian) and a
/// byte whose low bit is the direction. Gaps rather than absolute times,
/// so mutations make plausible jitter, doubled edges and long pauses.
fn edges_of(b: &[u8]) -> Vec<Edge> {
    let mut t = 1_000_000_000_u64;
    b.chunks_exact(5)
        .map(|c| {
            let gap = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            t = t.saturating_add(u64::from(gap));
            Edge {
                t_ns: t,
                rising: c[4] & 1 == 1,
            }
        })
        .collect()
}

/// A clean 72 Hz square wave at `high` duty, as bytes.
fn wave(high: f64, periods: usize) -> Vec<u8> {
    let period = 1e9 / 72.0;
    let mut out = Vec::new();
    for _ in 0..periods {
        for (gap, rising) in [
            ((period * (1.0 - high)) as u32, 1_u8),
            ((period * high) as u32, 0),
        ] {
            out.extend_from_slice(&gap.to_le_bytes());
            out.push(rising);
        }
    }
    out
}

#[test]
fn fuzz_edge_decoder() {
    let seeds = [wave(0.4, 40), wave(0.55, 40), wave(0.7, 60)];
    let refs: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
    costos_fuzz::run("pt1000_edges", &refs, 20_000, |b| {
        match decode(&edges_of(b), &EdgeConfig::REV_D) {
            Ok(d) => {
                assert!(
                    d.high_fraction.is_finite() && (0.0..=1.0).contains(&d.high_fraction),
                    "duty {d:?}"
                );
                true
            }
            Err(_) => false,
        }
    });
}
