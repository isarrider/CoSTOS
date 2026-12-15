//! Times the long history ([`costos_web::vmhistory`]) against a running
//! VictoriaMetrics, the way `/history` asks it: 31 days, 90 days and a
//! year, 400 points at most, three rounds.
//!
//! ```text
//! cargo run --release -p costos-web --example vm_long_check -- http://HOST:8428 [NOW_S]
//! ```
//!
//! `NOW_S` (Unix seconds) is the end of the ranges, default now. A metrics
//! token, if VictoriaMetrics wants one, comes from the environment
//! variable `VM_TOKEN`.
//!
//! Before each range it clears VictoriaMetrics' cache of earlier answers
//! (`/internal/resetRollupResultCache`, with curl), so every time is a
//! first look that reads all samples again. That only empties a cache:
//! nothing is written or deleted. Measured in the sandbox, 2026-12-15:
//! ARCHITECTURE 7, "The long history".
//!
//! Then it checks one point of the year against VictoriaMetrics' own
//! answer for that day: print both and compare.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use costos_web::vmhistory::{Source, read};

fn main() {
    let mut a = std::env::args().skip(1);
    let url = a.next().unwrap_or_else(|| "http://127.0.0.1:8428".into());
    let now: i64 = a.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
    });
    let token = std::env::var("VM_TOKEN").ok().filter(|t| !t.is_empty());
    let src = Source {
        url: url.clone(),
        token: token.clone(),
    };
    let reset = || {
        let mut c = std::process::Command::new("curl");
        c.args(["-s", "-o", "/dev/null", "--noproxy", "*"]);
        if let Some(t) = &token {
            c.args(["-H", &format!("Authorization: Bearer {t}")]);
        }
        c.arg(format!(
            "{}/internal/resetRollupResultCache",
            url.trim_end_matches('/')
        ));
        let _ = c.status();
    };

    for round in 1..=3 {
        for (label, secs) in [
            ("31 days", 31 * 86_400),
            ("90 days", 90 * 86_400),
            ("1 year", 365 * 86_400),
        ] {
            reset();
            let t = Instant::now();
            match read(&src, secs, 400, now) {
                Ok(s) => println!(
                    "round {round}, {label}: {:.2} s, {} points of {} s, {} with an alarm, {} with an intervention",
                    t.elapsed().as_secs_f64(),
                    s.t.len(),
                    s.step_seconds,
                    s.alarm.iter().filter(|x| **x).count(),
                    s.intervention.iter().filter(|x| **x).count(),
                ),
                Err(e) => println!(
                    "round {round}, {label}: {:.2} s, ERROR {e}",
                    t.elapsed().as_secs_f64()
                ),
            }
        }
    }

    // One day of the year view against VictoriaMetrics' own answer: ask
    //   avg_over_time(costos_temperature_01[1d])
    // at the printed end time; it must equal the printed S1.
    if let Ok(s) = read(&src, 365 * 86_400, 400, now) {
        let k = s.t.len() / 2;
        if let (Some(t), Some(s1)) = (s.t.get(k), s.temps[0].get(k)) {
            println!(
                "check: the day starting {} s (ends {} s): S1 mean {s1:?}, heat {:?} W",
                t / 1000,
                (t / 1000).saturating_add(86_400),
                s.heat_w.get(k)
            );
        }
    }
}
