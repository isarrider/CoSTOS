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
    // `as_chunks` gives `&[u8; 5]`, so the pattern below can't be out of
    // range; the rest of fewer than 5 bytes (`.1`) is dropped, as before.
    b.as_chunks::<5>()
        .0
        .iter()
        .map(|&[g0, g1, g2, g3, dir]| {
            let gap = u32::from_le_bytes([g0, g1, g2, g3]);
            t = t.saturating_add(u64::from(gap));
            Edge {
                t_ns: t,
                rising: dir & 1 == 1,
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
