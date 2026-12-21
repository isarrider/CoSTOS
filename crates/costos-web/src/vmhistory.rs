//! The long history: weeks to a year on `/history`, read from
//! VictoriaMetrics (ARCHITECTURE 7.4 slice 3).
//!
//! **Why here and not in memory.** CoSTOS keeps the last
//! `installation.history_days` (at most 31) of every second itself
//! ([`crate::history`]), so the page works without VictoriaMetrics, during
//! an outage and right after a restart. VictoriaMetrics already gets every
//! second too (`costosd` `metrics.rs`), so anything longer is read from
//! there instead of keeping months on the SD card.
//!
//! **Read only.** One `GET /api/v1/query_range` per series, with the
//! metrics address and token of Settings → Installation. Nothing is
//! written. If VictoriaMetrics sits behind an access proxy (vmauth), the
//! token needs read rights there too (`/api/v1/query_range`), not only
//! the import path the push uses.
//!
//! **Same answer as the local history.** The result is a
//! [`crate::history::Series`], so the charts draw it unchanged. Each
//! series is turned into buckets of `step` seconds by VictoriaMetrics
//! itself, the same way [`crate::history::View::query`] does in memory:
//!
//! | Chart value | PromQL per bucket |
//! |---|---|
//! | S1 … S10 | `avg_over_time({__name__=~"costos_temperature_(0[1-9]\|10)"}[step]) keep_metric_names`: one query, the name says which sensor (not `_11`/`_12`, which shadow mode mirrors from the BX and the charts don't show) |
//! | Pump speed, requested | `avg_over_time(costos_PWM_0_10V_A[step])`, `…costos_requested_percent…` |
//! | The BX's speed (shadow mode) | `avg_over_time(vbus2influx_PWM_0_10V_A[step])` (only where vbus2influx writes to the same VictoriaMetrics) |
//! | ΔT | `avg_over_time(costos_delta_t[step])` |
//! | Heat output | `sum_over_time(costos_heat_power_w[step]) / step`: the series isn't written with the pump off, so this counts those seconds as 0 W, as the local history does |
//! | ΔT state | `last_over_time(costos_delta_t_status[step])` |
//! | Alarm, inhibit, intervention | `max_over_time` of `costos_alarm`, `costos_inhibit`, the `costos_safety_*` flags: true if at any second of the bucket |
//!
//! Temperatures of 900 °C or more are treated as "no value": in shadow
//! mode `costos_temperature_09`… mirror the BX's unused inputs, which
//! read 999.9.
//!
//! **Pieces.** VictoriaMetrics refuses, by default, to read more than 30
//! million samples of one series in one query (`-search.maxSamplesPerSeries`,
//! HTTP 422), and a year at one a second is 31.5 million: the first version
//! failed on "1 year" against a real VictoriaMetrics. So every query is
//! asked in pieces of at most [`CHUNK`] (120 days) and joined.
//!
//! **Load, measured** against VictoriaMetrics v1.114.0 with a year of
//! per-second data (ARCHITECTURE 7, "The long history"; the
//! `vm_long_check` example measures your own): 31 days 0.5 s, 90 days
//! 1.5–2.6 s, a year 6–15 s on 2 cores, about 790 million samples read.
//! The answer is kept for [`CACHE`], so the page's refreshes don't ask
//! again.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::history::Series;
use crate::snapshot::TEMPS;

/// How long an answer is reused.
pub const CACHE: Duration = Duration::from_secs(300);

/// The longest range asked for (a bit over a year).
pub const MAX_SECONDS: u64 = 400 * 86_400;

/// The steps a point can stand for, seconds: at least a minute (below
/// that over weeks would only cost time), and lengths that divide a day
/// (then a day and a week).
pub const STEPS: [u64; 14] = [
    60, 120, 300, 600, 900, 1800, 3600, 7200, 10_800, 21_600, 43_200, 86_400, 172_800, 604_800,
];

/// The longest piece one query covers, seconds (120 days: 10.4 million
/// samples per series at one a second, a third of VictoriaMetrics'
/// default limit of 30 million). A year is four pieces.
pub const CHUNK: i64 = 120 * 86_400;

/// How long VictoriaMetrics gets for one query.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Where to ask.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    /// `http://HOST:PORT` (Settings → Installation).
    pub url: String,
    /// The metrics token, if any.
    pub token: Option<String>,
}

/// The key of a kept answer: (address, seconds, points).
type Key = (String, u64, usize);

/// Answers kept for [`CACHE`], by address, seconds and points, with when
/// they were read.
#[derive(Debug, Default)]
pub struct Cache {
    answers: Mutex<HashMap<Key, (Instant, Series)>>,
}

#[derive(Deserialize)]
struct Answer {
    status: String,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    data: Option<AnswerData>,
}

#[derive(Deserialize)]
struct AnswerData {
    result: Vec<Matrix>,
}

#[derive(Deserialize)]
struct Matrix {
    /// The labels; `__name__` only where the query keeps it
    /// (`keep_metric_names`).
    #[serde(default)]
    metric: HashMap<String, String>,
    values: Vec<(f64, String)>,
}

/// The grid of a query: bucket starts `start + k·step` (Unix s).
#[derive(Clone, Copy, Debug)]
struct Grid {
    start: i64,
    step: i64,
    n: usize,
}

impl Grid {
    /// The bucket of a VictoriaMetrics point: its time stamp is the end of
    /// the `[step]` window, so the bucket starts one step earlier.
    fn index(&self, ts: f64) -> Option<usize> {
        #[allow(clippy::cast_possible_truncation)] // whole seconds
        let t = ts.round() as i64;
        let k = (t.checked_sub(self.step)?.checked_sub(self.start)?).checked_div(self.step)?;
        let k = usize::try_from(k).ok()?;
        (k < self.n).then_some(k)
    }
}

/// Asks VictoriaMetrics; the raw result series.
fn ask(agent: &ureq::Agent, src: &Source, g: Grid, promql: &str) -> Result<Vec<Matrix>, String> {
    // In pieces of at most CHUNK: VictoriaMetrics refuses to read more
    // than 30 million samples of one series per query by default
    // (`-search.maxSamplesPerSeries`), and a year at one sample a second
    // is 31.5 million (found with a real VictoriaMetrics, module docs).
    // Each piece asks for its own buckets only: a point's time stamp is
    // the end of its window, so the piece for buckets c0..c1 asks from
    // the end of bucket c0 to the end of bucket c1 − 1, and its window
    // reaches back exactly to the start of bucket c0.
    let per = usize::try_from(CHUNK.div_euclid(g.step.max(1)))
        .unwrap_or(1)
        .max(1);
    let mut all = Vec::new();
    let mut c0 = 0;
    while c0 < g.n {
        let c1 = c0.saturating_add(per).min(g.n);
        let at = |k: usize| {
            g.start
                .saturating_add(g.step.saturating_mul(i64::try_from(k).unwrap_or(0)))
        };
        all.extend(ask_once(
            agent,
            src,
            at(c0.saturating_add(1)),
            at(c1),
            g.step,
            promql,
        )?);
        c0 = c1;
    }
    Ok(all)
}

/// One `query_range` from `start` to `end` (Unix s, both included).
fn ask_once(
    agent: &ureq::Agent,
    src: &Source,
    start: i64,
    end: i64,
    step: i64,
    promql: &str,
) -> Result<Vec<Matrix>, String> {
    let url = format!("{}/api/v1/query_range", src.url.trim_end_matches('/'));
    let mut req = agent
        .get(&url)
        .query("query", promql)
        .query("start", start.to_string())
        .query("end", end.to_string())
        .query("step", format!("{step}s"));
    if let Some(t) = &src.token {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    let mut resp = req.call().map_err(|e| format!("{url}: {e}"))?;
    let code = resp.status().as_u16();
    // A year at daily steps is small; 16 MB is far above any real answer
    // and keeps a wrong address from filling the memory.
    let text = resp
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| format!("{url}: HTTP {code}: {e}"))?;
    // VictoriaMetrics explains errors in its JSON ("error"); a proxy in
    // front of it (vmauth, nginx) in plain text: show either.
    let a: Answer = match serde_json::from_str(&text) {
        Ok(a) => a,
        Err(e) if (200..300).contains(&code) => {
            return Err(format!("{url}: not a VictoriaMetrics answer: {e}"));
        }
        Err(_) => {
            let t: String = text.trim().chars().take(300).collect();
            return Err(format!("{url}: HTTP {code}: {t}"));
        }
    };
    if a.status != "success" {
        return Err(format!(
            "{url}: HTTP {code}: {}",
            a.error.unwrap_or(a.status)
        ));
    }
    Ok(a.data.map(|d| d.result).unwrap_or_default())
}

/// Result series as values per bucket (`None` where none has a point);
/// several (e.g. one per alarm kind) are combined with `combine`.
fn buckets<'a>(
    g: Grid,
    result: impl IntoIterator<Item = &'a Matrix>,
    combine: fn(f64, f64) -> f64,
) -> Vec<Option<f64>> {
    let mut out: Vec<Option<f64>> = vec![None; g.n];
    for m in result {
        for (ts, v) in &m.values {
            let (Some(k), Ok(v)) = (g.index(*ts), v.parse::<f64>()) else {
                continue;
            };
            if let Some(slot) = out.get_mut(k) {
                *slot = Some(slot.map_or(v, |old| combine(old, v)));
            }
        }
    }
    out
}

/// One query, one chart value ([`buckets`]).
fn query(
    agent: &ureq::Agent,
    src: &Source,
    g: Grid,
    promql: &str,
    combine: fn(f64, f64) -> f64,
) -> Result<Vec<Option<f64>>, String> {
    Ok(buckets(g, &ask(agent, src, g, promql)?, combine))
}

#[allow(clippy::cast_possible_truncation)] // chart values, f32 is plenty
fn f32s(v: &[Option<f64>]) -> Vec<Option<f32>> {
    v.iter().map(|x| x.map(|x| x as f32)).collect()
}

/// The last `seconds` up to `now_s` (Unix s) in at most `points` buckets,
/// from VictoriaMetrics (module docs). Blocking: call it outside the
/// async runtime.
///
/// # Errors
///
/// VictoriaMetrics unreachable or refusing (the token's rights), with its
/// words.
pub fn read(src: &Source, seconds: u64, points: usize, now_s: i64) -> Result<Series, String> {
    let seconds = seconds.clamp(3600, MAX_SECONDS);
    let points = points.clamp(10, crate::history::MAX_POINTS);
    // The step: the next "round" length at or above range / points
    // ([`STEPS`]), so a point is "the mean of 6 h", not of 8.14 h, and the
    // buckets start at whole hours and days (UTC).
    let raw = seconds.div_ceil(u64::try_from(points).unwrap_or(1));
    let step = STEPS
        .iter()
        .copied()
        .find(|s| *s >= raw)
        .unwrap_or(7 * 86_400);
    let step = i64::try_from(step).unwrap_or(86_400);
    let span = i64::try_from(seconds).unwrap_or(i64::MAX);
    // Buckets on whole steps, so the same range asked twice gives the
    // same grid (and VictoriaMetrics its cache).
    let end = now_s
        .div_euclid(step)
        .saturating_add(1)
        .saturating_mul(step);
    let start = end
        .saturating_sub(span)
        .div_euclid(step)
        .saturating_mul(step);
    let n = usize::try_from(end.saturating_sub(start).checked_div(step).unwrap_or(0)).unwrap_or(0);
    let g = Grid { start, step, n };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // 4xx/5xx answers are read too: they carry VictoriaMetrics' reason.
        .http_status_as_error(false)
        .build()
        .into();
    let w = format!("[{step}s]");
    let avg = |name: &str| format!("avg_over_time({name}{w})");
    let first = |a: f64, _b: f64| a;
    let max = f64::max;

    // All temperatures in one query: `keep_metric_names` keeps
    // `__name__` on the result, so each series says which sensor it is.
    let all = ask(
        &agent,
        src,
        g,
        &format!(
            "avg_over_time({{__name__=~\"costos_temperature_(0[1-9]|10)\"}}{w}) keep_metric_names"
        ),
    )?;
    let mut temps: [Vec<Option<f32>>; TEMPS] = Default::default();
    for (i, t) in temps.iter_mut().enumerate() {
        let name = format!("costos_temperature_{:02}", i.saturating_add(1));
        let v = buckets(
            g,
            all.iter()
                .filter(|m| m.metric.get("__name__") == Some(&name)),
            first,
        );
        // 900 °C and more: the BX's "no sensor" in shadow mode.
        *t = f32s(&v)
            .into_iter()
            .map(|x| x.filter(|c| *c < 900.0))
            .collect();
    }
    let speed = query(&agent, src, g, &avg("costos_PWM_0_10V_A"), first)?;
    let requested = query(&agent, src, g, &avg("costos_requested_percent"), first)?;
    let bx = query(&agent, src, g, &avg("vbus2influx_PWM_0_10V_A"), first)?;
    let delta_t = query(&agent, src, g, &avg("costos_delta_t"), first)?;
    let heat = query(
        &agent,
        src,
        g,
        &format!("sum_over_time(costos_heat_power_w{w}) / {step}"),
        first,
    )?;
    let status = query(
        &agent,
        src,
        g,
        &format!("last_over_time(costos_delta_t_status{w})"),
        first,
    )?;
    let alarm = query(
        &agent,
        src,
        g,
        &format!("max_over_time(costos_alarm{w})"),
        max,
    )?;
    let inhibit = query(
        &agent,
        src,
        g,
        &format!("max_over_time(costos_inhibit{w})"),
        max,
    )?;
    let intervention = query(
        &agent,
        src,
        g,
        &format!("max_over_time({{__name__=~\"costos_safety_.*\"}}{w})"),
        max,
    )?;

    let on = |v: &[Option<f64>]| v.iter().map(|x| x.is_some_and(|x| x > 0.5)).collect();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0-100 %, 0-7
    let series = Series {
        step_seconds: u64::try_from(step).unwrap_or(60),
        t: (0..n)
            .map(|k| {
                start
                    .saturating_add(step.saturating_mul(i64::try_from(k).unwrap_or(0)))
                    .saturating_mul(1000)
            })
            .collect(),
        temps,
        speed: speed.iter().map(|x| x.unwrap_or(0.0) as f32).collect(),
        requested: requested.iter().map(|x| x.unwrap_or(0.0) as f32).collect(),
        bx_speed: f32s(&bx),
        delta_t: f32s(&delta_t),
        // Hours with no data at all are 0 W in the chart; the line breaks
        // only for the temperatures.
        heat_w: heat.iter().map(|x| x.unwrap_or(0.0) as f32).collect(),
        delta_t_status: status.iter().map(|x| x.unwrap_or(0.0) as u8).collect(),
        alarm: on(&alarm),
        inhibit: on(&inhibit),
        intervention: on(&intervention),
        kept_seconds: 0,
        memory_bytes: 0,
    };
    Ok(series)
}

impl Cache {
    /// [`read`], or the answer of the same question within [`CACHE`].
    ///
    /// # Errors
    ///
    /// As [`read`]; errors are not cached.
    pub fn read(
        &self,
        src: &Source,
        seconds: u64,
        points: usize,
        now_s: i64,
    ) -> Result<Series, String> {
        let key = (src.url.clone(), seconds, points);
        if let Some((at, s)) = self
            .answers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            && at.elapsed() < CACHE
        {
            return Ok(s.clone());
        }
        let s = read(src, seconds, points, now_s)?;
        let mut g = self
            .answers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.retain(|_, (at, _)| at.elapsed() < CACHE);
        g.insert(key, (Instant::now(), s.clone()));
        Ok(s)
    }
}

/// A tiny VictoriaMetrics for the tests: answers every `query_range` with
/// one point per bucket, the value chosen by `value(query)`, and counts
/// the requests and remembers the last `Authorization` header.
#[doc(hidden)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test support: small numbers from the test's own requests"
)]
pub mod fake_vm {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// What the fake saw.
    #[derive(Debug, Default)]
    pub struct Seen {
        /// Requests answered.
        pub requests: AtomicUsize,
        /// The last Authorization header.
        pub auth: Mutex<Option<String>>,
    }

    fn param(q: &str, key: &str) -> Option<String> {
        q.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == key).then(|| {
                // Percent-decoding of what the client encodes.
                let b = v.as_bytes();
                let mut out = Vec::new();
                let mut i = 0;
                while i < b.len() {
                    match b.get(i) {
                        Some(b'%') => {
                            let h = std::str::from_utf8(b.get(i + 1..i + 3).unwrap_or(b"00"))
                                .unwrap_or("00");
                            out.push(u8::from_str_radix(h, 16).unwrap_or(b'?'));
                            i += 3;
                        }
                        Some(b'+') => {
                            out.push(b' ');
                            i += 1;
                        }
                        Some(c) => {
                            out.push(*c);
                            i += 1;
                        }
                        None => break,
                    }
                }
                String::from_utf8_lossy(&out).into_owned()
            })
        })
    }

    /// Starts it; returns the base URL and what it saw.
    #[must_use]
    pub fn start(value: fn(&str) -> Vec<(&'static str, f64)>) -> (String, Arc<Seen>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("bind: {e}"));
        let url = format!(
            "http://{}",
            l.local_addr()
                .map_or_else(|_| String::new(), |a| a.to_string())
        );
        let seen = Arc::new(Seen::default());
        let s2 = Arc::clone(&seen);
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(mut c) = conn else { return };
                let Ok(read) = c.try_clone() else { return };
                let mut r = BufReader::new(read);
                let mut first = String::new();
                let _ = r.read_line(&mut first);
                let mut line = String::new();
                while r.read_line(&mut line).unwrap_or(0) > 2 {
                    if let Some(v) = line
                        .strip_prefix("authorization: ")
                        .or_else(|| line.strip_prefix("Authorization: "))
                    {
                        *s2.auth
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(v.trim().to_owned());
                    }
                    line.clear();
                }
                let target = first.split_whitespace().nth(1).unwrap_or("");
                let q = target.split_once('?').map_or("", |(_, q)| q);
                let query = param(q, "query").unwrap_or_default();
                let start: i64 = param(q, "start").and_then(|v| v.parse().ok()).unwrap_or(0);
                let end: i64 = param(q, "end").and_then(|v| v.parse().ok()).unwrap_or(0);
                let step: i64 = param(q, "step")
                    .and_then(|v| v.trim_end_matches('s').parse().ok())
                    .unwrap_or(60);
                // One result series per (name, value), a point in every
                // bucket.
                let series: Vec<String> = value(&query)
                    .into_iter()
                    .map(|(name, v)| {
                        let mut pts = Vec::new();
                        let mut t = start;
                        while t <= end {
                            pts.push(format!("[{t},\"{v}\"]"));
                            t += step;
                        }
                        let metric = if name.is_empty() {
                            String::new()
                        } else {
                            format!("\"__name__\":\"{name}\"")
                        };
                        format!("{{\"metric\":{{{metric}}},\"values\":[{}]}}", pts.join(","))
                    })
                    .collect();
                let body = format!(
                    "{{\"status\":\"success\",\"data\":{{\"resultType\":\"matrix\",\"result\":[{}]}}}}",
                    series.join(",")
                );
                s2.requests.fetch_add(1, Ordering::Relaxed);
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, seen)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::float_cmp)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn value(q: &str) -> Vec<(&'static str, f64)> {
        if q.contains("costos_temperature_") {
            // S1, and the BX's unused input in shadow mode.
            vec![
                ("costos_temperature_01", 61.5),
                ("costos_temperature_09", 999.9),
            ]
        } else if q.contains("PWM_0_10V_A") && q.contains("costos") {
            vec![("", 42.0)]
        } else if q.contains("heat_power") {
            vec![("", 1500.0)]
        } else if q.contains("costos_inhibit") {
            vec![("", 1.0)]
        } else if q.contains("costos_alarm") {
            // Two kinds, one off, one on: "any" is on.
            vec![("", 0.0), ("", 1.0)]
        } else {
            Vec::new()
        }
    }

    /// A month in at most 100 buckets: the grid, the values, the BX's
    /// 999.9 as missing, the flags, the token sent, the cache used.
    #[test]
    fn reads_a_month() {
        let (url, seen) = fake_vm::start(value);
        let src = Source {
            url,
            token: Some("tok".into()),
        };
        let now = 1_765_699_200;
        let s = read(&src, 30 * 86_400, 100, now).unwrap();
        assert_eq!(
            s.step_seconds, 43_200,
            "30 days / 100 = 7.2 h, rounded up to 12 h"
        );
        assert!((60..=61).contains(&s.t.len()), "{}", s.t.len());
        assert_eq!(s.t[0] % 43_200_000, 0, "on whole half days");
        assert!(*s.t.last().unwrap() <= now * 1000);
        assert_eq!(s.temps[0][5], Some(61.5));
        assert_eq!(s.temps[8][5], None, "999.9 is no value");
        assert_eq!(s.temps[1][5], None, "no series, no value");
        assert_eq!(s.speed[5], 42.0);
        assert_eq!(s.heat_w[5], 1500.0);
        assert!(s.inhibit[5] && s.alarm[5] && !s.intervention[5]);
        assert_eq!(s.bx_speed[5], None);
        assert_eq!(seen.auth.lock().unwrap().as_deref(), Some("Bearer tok"));
        // One query for the temperatures, nine for the rest.
        assert_eq!(seen.requests.load(Ordering::Relaxed), 10);
        let cache = Cache::default();
        cache.read(&src, 30 * 86_400, 100, now).unwrap();
        cache.read(&src, 30 * 86_400, 100, now).unwrap();
        assert_eq!(
            seen.requests.load(Ordering::Relaxed),
            20,
            "the second came from the cache"
        );
    }

    /// A year: daily points, asked in pieces of at most [`CHUNK`] (the
    /// real VictoriaMetrics refuses more than 30 million samples of one
    /// series per query), joined without a gap or a double.
    #[test]
    fn a_year_in_pieces() {
        let (url, seen) = fake_vm::start(value);
        let src = Source { url, token: None };
        let s = read(&src, 365 * 86_400, 400, 1_797_292_800).unwrap();
        assert_eq!(s.step_seconds, 86_400);
        assert_eq!(s.t.len(), 365, "now is a midnight: 365 whole days");
        assert!(s.t.windows(2).all(|w| w[1] - w[0] == 86_400_000));
        assert!(
            s.temps[0].iter().all(|v| *v == Some(61.5)),
            "every day filled"
        );
        // Ten queries, each in four pieces (120 + 120 + 120 + 5 days).
        assert_eq!(seen.requests.load(Ordering::Relaxed), 40);
    }

    #[test]
    fn unreachable_is_an_error() {
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let src = Source {
            url: format!("http://127.0.0.1:{free}"),
            token: None,
        };
        assert!(
            read(&src, 86_400, 100, 1_765_699_200)
                .unwrap_err()
                .contains("127.0.0.1")
        );
    }

    #[test]
    fn grid() {
        let g = Grid {
            start: 1000,
            step: 100,
            n: 3,
        };
        assert_eq!(g.index(1100.0), Some(0), "the end of the first window");
        assert_eq!(g.index(1300.0), Some(2));
        assert_eq!(g.index(1400.0), None);
        assert_eq!(g.index(1000.0), None);
    }

    /// Fuzzing (`costos-fuzz`): VictoriaMetrics' answer is outside input
    /// (another program, maybe a proxy in front). Whatever its body, it
    /// becomes a [`Series`]'s buckets or an error, never a panic: odd time
    /// stamps (negative, NaN text, 1e300), values that don't parse, series
    /// without a name, thousands of points.
    #[test]
    fn fuzz_answer() {
        let seed = br#"{"status":"success","data":{"resultType":"matrix","result":[{"metric":{"__name__":"costos_temperature_01"},"values":[[1765843200,"61.5"],[1765929600,"62"]]},{"metric":{},"values":[[1765843200,"1"],[1766016000,"0"]]}]}}"#;
        let err = br#"{"status":"error","errorType":"422","error":"too many samples"}"#;
        let g = Grid {
            start: 1_765_756_800,
            step: 86_400,
            n: 10,
        };
        costos_fuzz::run("vm_answer", &[seed, err], 6000, |b| {
            let Ok(text) = std::str::from_utf8(b) else {
                return false;
            };
            let Ok(a) = serde_json::from_str::<Answer>(text) else {
                return false;
            };
            let result = a.data.map(|d| d.result).unwrap_or_default();
            let v = buckets(g, &result, f64::max);
            assert_eq!(v.len(), g.n);
            true
        });
    }
}
