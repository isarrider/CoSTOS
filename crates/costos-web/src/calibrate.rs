//! The guided calibration of the 1-Wire probes (Settings → Sensors →
//! Calibrate; ARCHITECTURE 7.1 and 10.2, SW11).
//!
//! **What it is for.** A DS18B20 is good to ±0.5 K up to 85 °C and to
//! ±2 K above; a clone is often worse. The control compares two sensors
//! (ΔT, and flow against return), so what matters is that they agree. All
//! probes in one bath at a known temperature show each probe's error at
//! that point:
//!
//! | Points taken | Correction | When |
//! |---|---|---|
//! | one (ice water, or any bath) | offset only, gain 1 | the probe is off by the same amount everywhere |
//! | two, at least [`MIN_SPAN`] apart (ice water and near boiling) | gain and offset: a straight line through both points | the usual case, above all for S2–S5 |
//!
//! With readings `m1`, `m2` in baths of `r1`, `r2`:
//! `gain = (r2 − r1) / (m2 − m1)`, `offset = r1 − gain · m1`, and the
//! control uses `gain · reading + offset` (`costos-cycle`).
//!
//! **Averages, not single readings.** Each point is the mean of the last
//! [`WINDOW`] control seconds of the probe's *raw* readings, and it is
//! only accepted when they were steady ([`MAX_SPREAD`]): a probe just put
//! into the bath still changes. The DS18B20's own step is 0.0625 K, so the
//! mean of a minute is finer than any household reference.
//!
//! **Nothing here changes a setting.** The points live in memory only
//! (lost at a restart); the result goes into the draft like every other
//! change and applies after the review.

use std::collections::{BTreeMap, VecDeque};

use costos_config::installation::{GAIN_RANGE, MAX_OFFSET_K};

use crate::snapshot::Probe;

/// Readings averaged for a point, control seconds.
pub const WINDOW: usize = 60;
/// Fewer readings than this are not enough for a point.
pub const MIN_READINGS: usize = 30;
/// Largest difference between the highest and the lowest reading of the
/// window for a steady probe, K (five steps of a DS18B20).
pub const MAX_SPREAD: f32 = 0.32;
/// The two baths must be at least this far apart, K: the closer they are,
/// the more an error of the reference is magnified at the other end.
pub const MIN_SPAN: f32 = 30.0;
/// The bath temperatures accepted, °C.
pub const REFERENCE_RANGE: std::ops::RangeInclusive<f32> = -5.0..=120.0;
/// A probe further than this from the bath isn't in it, K.
pub const MAX_ERROR: f32 = 15.0;

/// The colder or the warmer bath.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// Ice water.
    Low,
    /// Near boiling, or as hot as it gets.
    High,
}

/// One point: what the probe read in a bath of known temperature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Mean of the probe's raw readings, °C.
    pub read: f32,
    /// The bath, °C.
    pub reference: f32,
}

/// The points taken for one probe.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Points {
    /// In the colder bath.
    pub low: Option<Point>,
    /// In the warmer bath.
    pub high: Option<Point>,
}

/// What to do with the probe's readings: `gain · reading + offset_k`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Correction {
    /// 1 with a single point.
    pub gain: f32,
    /// K.
    pub offset_k: f32,
}

/// The last minute of a probe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Average {
    /// Mean, °C.
    pub mean: f32,
    /// Highest − lowest, K.
    pub spread: f32,
    /// Readings in it.
    pub count: usize,
}

impl Average {
    /// Enough readings, and none of them far from the others.
    #[must_use]
    pub fn steady(&self) -> bool {
        self.count >= MIN_READINGS && self.spread <= MAX_SPREAD
    }
}

impl Points {
    /// The correction these points give: `None` without any, the reason
    /// if they can't be right.
    #[must_use]
    pub fn correction(&self) -> Option<Result<Correction, String>> {
        let c = match (self.low, self.high) {
            (None, None) => return None,
            (Some(p), None) | (None, Some(p)) => Correction {
                gain: 1.0,
                offset_k: p.reference - p.read,
            },
            (Some(lo), Some(hi)) => {
                if hi.reference - lo.reference < MIN_SPAN {
                    return Some(Err(format!(
                        "the baths are less than {MIN_SPAN:.0} K apart: take one of them again"
                    )));
                }
                // Not zero: each reading is within MAX_ERROR of its bath
                // and the baths are MIN_SPAN (twice that) apart; exactly
                // twice would give 0 and a gain outside the range below.
                let gain = (hi.reference - lo.reference) / (hi.read - lo.read);
                Correction {
                    gain,
                    offset_k: lo.reference - gain * lo.read,
                }
            }
        };
        // Rounded as the settings show them: 4 decimals of the gain are
        // 0.005 K at 100 °C.
        let c = Correction {
            gain: (c.gain * 1e4).round() / 1e4,
            offset_k: (c.offset_k * 1e2).round() / 1e2,
        };
        Some(if !GAIN_RANGE.contains(&c.gain) {
            Err(format!(
                "gain {:.3}: more than 10 % off, so a wrong reference or a broken probe",
                c.gain
            ))
        } else if c.offset_k.abs() > MAX_OFFSET_K {
            Err(format!(
                "offset {:+.1} K: more than {MAX_OFFSET_K} K",
                c.offset_k
            ))
        } else {
            Ok(c)
        })
    }
}

/// The probes' last minute and the points taken so far.
#[derive(Debug, Default)]
pub struct Calibration {
    recent: BTreeMap<String, VecDeque<f32>>,
    points: BTreeMap<String, Points>,
}

impl Calibration {
    /// One control second: every probe's raw reading. A fault or a probe
    /// that went missing starts its minute again.
    pub fn observe(&mut self, probes: &[Probe]) {
        self.recent
            .retain(|rom, _| probes.iter().any(|p| &p.rom == rom));
        for p in probes {
            match p.celsius.filter(|_| p.present) {
                Some(c) => {
                    let q = self.recent.entry(p.rom.clone()).or_default();
                    if q.len() >= WINDOW {
                        q.pop_front();
                    }
                    q.push_back(c);
                }
                None => {
                    self.recent.remove(&p.rom);
                }
            }
        }
    }

    /// The probe's last minute.
    #[must_use]
    pub fn average(&self, rom: &str) -> Option<Average> {
        let q = self.recent.get(rom).filter(|q| !q.is_empty())?;
        let (lo, hi) = q
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
        #[allow(clippy::cast_precision_loss)]
        let mean = q.iter().sum::<f32>() / q.len() as f32;
        Some(Average {
            mean,
            spread: hi - lo,
            count: q.len(),
        })
    }

    /// The points taken for a probe.
    #[must_use]
    pub fn points(&self, rom: &str) -> Points {
        self.points.get(rom).copied().unwrap_or_default()
    }

    /// Whether any point is taken.
    #[must_use]
    pub fn any(&self) -> bool {
        !self.points.is_empty()
    }

    /// Takes a point for each of `roms` in a bath of `reference` °C. All or
    /// none: one probe that isn't steady refuses the lot, so the points of
    /// one bath always belong together.
    pub fn take(&mut self, which: Which, roms: &[String], reference: f32) -> Result<(), String> {
        if !REFERENCE_RANGE.contains(&reference) {
            return Err(format!(
                "the bath's temperature: {} to {} °C",
                REFERENCE_RANGE.start(),
                REFERENCE_RANGE.end()
            ));
        }
        if roms.is_empty() {
            return Err("tick the probes that are in the bath".into());
        }
        let mut taken = Vec::new();
        for rom in roms {
            let Some(a) = self.average(rom) else {
                return Err(format!("{rom}: no reading"));
            };
            if a.count < MIN_READINGS {
                return Err(format!(
                    "{rom}: only {} s of readings so far, wait for {MIN_READINGS}",
                    a.count
                ));
            }
            if a.spread > MAX_SPREAD {
                return Err(format!(
                    "{rom} is still changing ({:.2} K in the last minute): stir, wait, try again",
                    a.spread
                ));
            }
            if (a.mean - reference).abs() > MAX_ERROR {
                return Err(format!(
                    "{rom} reads {:.1} °C, more than {MAX_ERROR:.0} K from the bath: is it in it?",
                    a.mean
                ));
            }
            taken.push((
                rom,
                Point {
                    read: a.mean,
                    reference,
                },
            ));
        }
        for (rom, p) in taken {
            let e = self.points.entry(rom.clone()).or_default();
            match which {
                Which::Low => e.low = Some(p),
                Which::High => e.high = Some(p),
            }
        }
        Ok(())
    }

    /// Every probe's correction, or why one can't be used.
    pub fn results(&self) -> Result<Vec<(String, Correction)>, String> {
        self.points
            .iter()
            .filter_map(|(rom, p)| {
                p.correction().map(|c| {
                    c.map(|c| (rom.clone(), c))
                        .map_err(|e| format!("{rom}: {e}"))
                })
            })
            .collect()
    }

    /// Forgets the points (started over, or saved as a draft).
    pub fn clear(&mut self) {
        self.points.clear();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const A: &str = "28-0000071a00aa";
    const B: &str = "28-0000071a00bb";

    fn probe(rom: &str, c: Option<f32>) -> Probe {
        Probe {
            rom: rom.into(),
            slot: None,
            celsius: c,
            fault: None,
            verdict: None,
            family: None,
            notes: vec![],
            present: true,
        }
    }

    fn hold(cal: &mut Calibration, a: f32, b: f32, seconds: usize) {
        for _ in 0..seconds {
            cal.observe(&[probe(A, Some(a)), probe(B, Some(b))]);
        }
    }

    fn roms() -> Vec<String> {
        vec![A.into(), B.into()]
    }

    /// Both baths, two probes with different errors: afterwards both read
    /// both baths right, to the rounding.
    #[test]
    fn two_points_make_the_probes_agree() {
        let mut cal = Calibration::default();
        hold(&mut cal, 0.5, -0.31, 60);
        cal.take(Which::Low, &roms(), 0.0).unwrap();
        hold(&mut cal, 97.1, 99.0, 60);
        cal.take(Which::High, &roms(), 98.3).unwrap();
        let r = cal.results().unwrap();
        assert_eq!(r.len(), 2);
        for ((_, c), (lo, hi)) in r.iter().zip([(0.5, 97.1), (-0.31, 99.0)]) {
            assert!((c.gain * lo + c.offset_k).abs() < 0.01, "{c:?}");
            assert!((c.gain * hi + c.offset_k - 98.3).abs() < 0.02, "{c:?}");
        }
    }

    /// One bath: an offset, no gain, whichever button it was.
    #[test]
    fn one_point_is_an_offset() {
        for which in [Which::Low, Which::High] {
            let mut cal = Calibration::default();
            hold(&mut cal, 0.5, -0.25, 60);
            cal.take(which, &roms(), 0.0).unwrap();
            let r = cal.results().unwrap();
            assert_eq!(
                r[0].1,
                Correction {
                    gain: 1.0,
                    offset_k: -0.5
                }
            );
            assert!((r[1].1.offset_k - 0.25).abs() < 1e-6);
        }
    }

    /// The mean of the last minute counts, not the last reading, and only
    /// the last minute.
    #[test]
    fn averages_the_last_minute() {
        let mut cal = Calibration::default();
        hold(&mut cal, 20.0, 20.0, 100);
        for k in 0..60 {
            let v = if k % 2 == 0 { 0.0 } else { 0.125 };
            cal.observe(&[probe(A, Some(v))]);
        }
        let a = cal.average(A).unwrap();
        assert_eq!((a.count, a.steady()), (60, true));
        assert!((a.mean - 0.0625).abs() < 1e-5 && (a.spread - 0.125).abs() < 1e-6);
        assert_eq!(cal.average(B), None, "gone from the bus");
        // A fault starts the minute again.
        cal.observe(&[probe(A, None)]);
        assert_eq!(cal.average(A), None);
    }

    /// Every reason to refuse a point, and that one bad probe refuses all.
    #[test]
    fn refuses_what_cant_be_right() {
        let mut cal = Calibration::default();
        hold(&mut cal, 0.0, 0.0, MIN_READINGS - 1);
        let no = |cal: &mut Calibration, r: &[String], t: f32| {
            let e = cal.take(Which::Low, r, t).unwrap_err();
            assert!(!cal.any(), "nothing taken: {e}");
            e
        };
        assert!(no(&mut cal, &roms(), 0.0).contains("so far"));
        hold(&mut cal, 0.0, 0.0, 1);
        assert!(no(&mut cal, &[], 0.0).contains("tick"));
        assert!(no(&mut cal, &roms(), 121.0).contains("bath's temperature"));
        assert!(no(&mut cal, &roms(), f32::NAN).contains("bath's temperature"));
        assert!(no(&mut cal, &roms(), 40.0).contains("is it in it"));
        assert!(no(&mut cal, &["28-000000000000".into()], 0.0).contains("no reading"));
        // B still cooling: A isn't taken either.
        cal.observe(&[probe(A, Some(0.0)), probe(B, Some(0.5))]);
        assert!(no(&mut cal, &roms(), 0.0).contains("still changing"));
        cal.take(Which::Low, &[A.into()], 0.0).unwrap();
        assert!(cal.points(A).low.is_some() && cal.points(B).low.is_none());
        cal.clear();
        assert!(!cal.any() && cal.results().unwrap().is_empty());
    }

    /// Baths too close, swapped, or a gain past ±10 %: no correction.
    #[test]
    fn refuses_useless_pairs() {
        let p = |read, reference| Some(Point { read, reference });
        let c = |low, high| Points { low, high }.correction().unwrap();
        assert!(c(p(0.0, 0.0), p(29.0, 29.9)).unwrap_err().contains("apart"));
        assert!(c(p(98.0, 98.0), p(0.0, 0.0)).unwrap_err().contains("apart"));
        assert!(c(p(0.0, 0.0), p(30.0, 30.0)).is_ok());
        assert!(c(p(5.0, 0.0), p(45.0, 50.0)).unwrap_err().contains("gain"));
        // Both readings the same: a division by zero, not a gain.
        assert!(c(p(15.0, 0.0), p(15.0, 30.0)).is_err());
        assert_eq!(Points::default().correction(), None);
    }
}
