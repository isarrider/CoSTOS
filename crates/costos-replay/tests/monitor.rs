//! The function checks (`costos-core::monitor`) on the recorded days,
//! with the **reference installation's settings**, its +8 K on S1
//! included, and the pump as the BX really ran it.
//!
//! **Why.** The checks' limits were first proven on the recordings as they
//! are, without the S1 offset. With it the collector is 8 K hotter in
//! CoSTOS's eyes, and on two of these seven perfectly normal days the
//! "no circulation" check fired on a running pump, on one of them three
//! times in a row: it would have inhibited the pump on a sunny afternoon
//! (found by the shadow-mode rehearsal, 22 Dec 2026; ARCHITECTURE 8.11).
//! A working installation must never raise an alarm, so every recorded day
//! is one more proof here.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]

use costos_config::Settings;
use costos_core::heat::Counters;
use costos_core::{Celsius, Duty, Seconds, TimeOfDay};
use costos_cycle::{CycleState, Readings};
use costos_replay::{GAP, Row, parse};

/// Runs a day; returns every (UTC second of the day, what) an alarm came
/// up, and for how many seconds the pump was inhibited.
fn day(rows: &[Row], settings: &Settings) -> (Vec<(u64, String)>, u32) {
    let cfg = settings.to_cycle_config().unwrap();
    let mut state = CycleState::start(Counters::default());
    let mut before = Vec::new();
    let mut raised = Vec::new();
    let mut inhibited = 0;
    let mut now = 0;
    for w in rows.windows(2) {
        let [row, next] = w else { unreachable!() };
        // A gap in the recording: CoSTOS would have seen stale sensors;
        // nothing is known about the time in between.
        let hold = (next.t - row.t).min(GAP);
        let c = |v: f32| Ok(Celsius::new(v).unwrap());
        let [s1, s2, s3, s4, s5] = row.s;
        let raw = Readings {
            collector: c(s1),
            store_bottom: c(s2),
            store_top: Some(c(s3)),
            flow: Some(c(s4)),
            ret: Some(c(s5)),
        };
        let bx = if row.relay > 0 {
            Duty::clamped(row.pwm)
        } else {
            Duty::OFF
        };
        for k in 0..hold {
            let tod = u32::try_from((row.t + k) % 86_400).unwrap();
            let (s, o) = costos_cycle::step(
                &cfg,
                state.with_actual(Some(bx)),
                Seconds::new(now),
                TimeOfDay::new(tod).unwrap(),
                &raw,
            );
            state = s;
            now += 1;
            inhibited += u32::from(o.inhibit);
            let a = o.alarms;
            let active: Vec<&str> = [
                (a.no_circulation, "no circulation"),
                (a.delta_t_too_high, "ΔT too high"),
                (a.night_circulation, "night circulation"),
                (a.flow_return_swapped, "flow and return swapped"),
            ]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect();
            for name in active.iter().filter(|n| !before.contains(*n)) {
                raised.push((u64::from(tod), (*name).to_owned()));
            }
            before = active;
        }
    }
    (raised, inhibited)
}

/// No alarm and no inhibit on any recorded day.
#[test]
fn silent_on_every_recorded_day() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/replay");
    let mut bad = Vec::new();
    let mut days = 0;
    for f in std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()) {
        if f.extension().is_none_or(|e| e != "csv") {
            continue;
        }
        days += 1;
        let rows = parse(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let (raised, inhibited) = day(&rows, &Settings::reference());
        if !raised.is_empty() || inhibited > 0 {
            bad.push(format!(
                "{}: {:?}, inhibited for {inhibited} s",
                f.file_name().unwrap().display(),
                raised
                    .iter()
                    .map(|(t, n)| format!("{:02}:{:02} {n}", t / 3600, t / 60 % 60))
                    .collect::<Vec<_>>()
            ));
        }
    }
    assert!(days >= 7, "{days} days found");
    assert!(bad.is_empty(), "false alarms:\n{}", bad.join("\n"));
}
