//! Metrics push to VictoriaMetrics (ARCHITECTURE 6.5).
//!
//! **What is written, every control second** (Prometheus text format, one
//! line per value, with the cycle's own timestamp in milliseconds, so a
//! late send still lands on the right second):
//!
//! | Series | Value |
//! |---|---|
//! | `costos_temperature_NN` | each sensor, °C, numbered like its VBus channel (S1 → `01`, as `vbus2influx_temperature_01`), S1–S5 and the measured-only S6–S10 (S9 cold water in `09`, S10 hot water out `10`: HAT only). **Not written while faulty**: a gap, not a fake value |
//! | `costos_sensor_fault_NN` | 1 while that sensor is faulty, else 0 |
//! | `costos_relay_01` | 100 while the pump runs, else 0 (like the BX's R1 in `vbus2influx_relay_01`) |
//! | `costos_PWM_0_10V_A` | pump speed, % (like `vbus2influx_PWM_0_10V_A`) |
//! | `costos_relay_02` … `_05`, `costos_PWM_0_10V_B` | 0: not in use, written so every series vbus2influx has today exists under `costos_` too |
//! | `costos_requested_percent` | what the control chain asked for before the supervisor |
//! | `costos_delta_t` | collector − store bottom, K (with offsets) |
//! | `costos_delta_t_status` | 0 idle, 1 started, 2 running, 3 held by flow/return, 4 held by minimum run, 5 stopped, 6 below collector minimum, 7 sensor fault |
//! | `costos_speed_status` | 0 off, 1 starting (kick or ramp), 2 controlling |
//! | `costos_anti_seize` | 0 pass, 1 anti-seize run, 2 purge |
//! | `costos_store_max_reached` | 1 while the store maximum stops loading |
//! | `costos_safety_*` | supervisor flags: `collector_emergency`, `store_emergency`, `min_off_time`, `sensor_unknown`; 1 while active |
//! | `costos_inhibit` | 1 while the monitor inhibits the pump |
//! | `costos_alarm{kind="…"}` | 1 while active: `sensor`, `store_max`, `no_circulation`, `delta_t_too_high`, `night_circulation` |
//! | `costos_heat_power_w` | heat output into the store now, W (flow from the duty × ρc × (S4 − S5)); not written with the pump off |
//! | `costos_heat_wh_total`, `costos_heat_loss_wh_total`, `costos_pump_seconds_total`, `costos_starts_total`, `costos_pump_wh_total`, `costos_collector_hot_seconds_total` | the counters |
//! | `costos_speed_level_percent` | the speed control's inner level: the PI controller's integral part (BX-like steps: the current step speed); with `costos_PWM_0_10V_A` and `costos_delta_t` against `costos_setting_speed_setpoint_k` it shows how the controller works |
//! | `costos_uptime_seconds`, `costos_cycle_ms` (time the control second took, reading to decision), `costos_tick_late_ms` (how late the second started against its schedule) | daemon health: alert when it stalls or the Pi is overloaded |
//! | `costos_vbus_data_age_seconds`, `costos_vbus_unusable_seconds_total` | shadow mode: how old vbus2influx's data is, and how many seconds had none usable |
//! | `costos_metrics_waiting`, `costos_metrics_sent_total`, `costos_metrics_dropped_total` | the push itself |
//! | `costos_clock_holding`, `costos_clock_held_dropped_total` | 1 while samples are held until the clock is synced after a boot (`crate::clock`), and how many of them were dropped |
//! | `costos_hot_water_draw`, `_draws_today`, `_draw_minutes_today` | hot-water draws from S9/S10 (`crate::draw`), only where they are measured |
//! | HAT diagnostics (`costos_watchdog_*`, `costos_s1_*`, `costos_onewire_faults_sNN_total`, `costos_pwm_*`) | with `--hat`, see `crate::hat` and bring-up 4.1 |
//! | `costos_shadow_agree_today_percent`, `_differences_today`, `_only_costos_today_minutes`, `_only_bx_today_minutes`, `_no_bx_data_today_minutes`, `_speed_diff_today_percent` | shadow mode only: the day's comparison so far, reset at local midnight (the value at 23:59 is the day's verdict) |
//! | `costos_shadow_class` | shadow mode only: 0 both off, 1 both on, 2 CoSTOS only, 3 BX only, 4 no BX data |
//! | `costos_temperature_09`, `_11`, `_12`, `costos_irradiation_10`, `costos_flow_rate_NN`, `costos_pressure_NN` | shadow mode only: whatever else vbus2influx delivers, mirrored raw (on the reference installation the BX's unused inputs: 999.9, full scale, 0) |
//!
//! The prefix is always `costos`, so it never collides with
//! `vbus2influx_*`; a chart of both is
//! `costos_temperature_01 or vbus2influx_temperature_01`.
//!
//! **Sending** happens in a thread of its own, so a slow or unreachable
//! database never delays the control second. Each second's sample goes into
//! a queue in memory. Every request sends the **newest** sample (live
//! dashboards recover at once) plus up to [`BATCH`] − 1 of the **oldest**
//! waiting ones (the backlog fills in from the start). A sample leaves the
//! queue only after VictoriaMetrics answered 2xx; a failure keeps it and
//! waits longer before the next try (1 s, doubling, at most 60 s).
//!
//! **Capacity**: at most `--metrics-buffer` samples wait (default 21 600
//! = 6 h, about 30 MB in memory); beyond that the oldest are dropped and
//! counted.
//!
//! **Across a restart** (`save_queue` / `load_queue`): what is still
//! unsent when the daemon stops (SIGTERM: an update, a reboot) is written
//! to `metrics-queue.txt` in the state directory and sent first after the
//! next start; the file is removed once loaded. Only at the stop, on
//! purpose: writing the queue continuously would also survive a crash or a
//! power cut, but wear the SD card for a rare case.
//!
//! **Before the clock is set** after a boot, samples are held back and
//! re-stamped by `crate::clock`, not here.

use costos_web::snapshot::EXTRA;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use costos_core::Reading;
use costos_core::anti_seize::AntiSeizeStatus;
use costos_core::delta_t::DeltaTStatus;
use costos_core::speed::SpeedStatus;
use costos_cycle::CycleOutput;

use crate::shadow::Class;

/// Samples per request at most (10 min of backlog per request).
pub const BATCH: usize = 600;

/// Milliseconds since the Unix epoch, now.
#[must_use]
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Decimals a series is written with, by its name; `None` = as it comes
/// (integers, flags, and the vbus2influx passthrough, which arrives
/// rounded already).
///
/// Temperatures get one decimal, like vbus2influx and the BX display: the
/// sensors are accurate to a few tenths of a kelvin at best and a HAT
/// reading carries about 0.12 K of noise, so a second decimal would be
/// noise only (and costs VictoriaMetrics space). Averages over time lose
/// nothing by this rounding: the noise is larger than the step, so the
/// rounded readings average out to the true value (ARCHITECTURE 6.5,
/// "precision"). The control itself works unrounded.
fn decimals(name: &str) -> Option<usize> {
    let n = name.strip_prefix("costos_").unwrap_or(name);
    if n.contains("irradiation_") || n.contains("flow_rate_") || n.contains("pressure_") {
        return None;
    }
    if n.starts_with("temperature_")
        || n.ends_with("_celsius")
        || n.ends_with("delta_t")
        || n.ends_with("_k")
        || n.ends_with("_percent")
    {
        Some(1)
    } else if n.ends_with("_kwh") {
        Some(2)
    } else if n.ends_with("_w") || n.ends_with("_wh_total") || n.ends_with("_seconds_total") {
        Some(0)
    } else if n.ends_with("_seconds") {
        Some(1)
    } else if n.ends_with("_ms") {
        // Cycle times are fractions of a millisecond.
        Some(3)
    } else {
        None
    }
}

/// `value` with `d` decimals, trailing zeros dropped ("61.2", "1520",
/// "0.25"), so the line stays short.
fn fixed(value: f64, d: usize) -> String {
    let s = format!("{value:.d$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    };
    // "-0" after rounding a tiny negative value.
    if s == "-0" { "0".into() } else { s }
}

fn line(out: &mut String, name: &str, value: impl std::fmt::Display, ts: u64) {
    let text = value.to_string();
    // Only floats are rounded; integers and flags are written as they are.
    let text = match (decimals(name), text.contains(['.', 'e'])) {
        (Some(d), true) => text.parse::<f64>().map_or(text, |v| fixed(v, d)),
        _ => text,
    };
    // Writing to a String cannot fail.
    let _ = writeln!(out, "{name} {text} {ts}");
}

fn flag(b: bool) -> u8 {
    u8::from(b)
}

const fn delta_t_code(s: DeltaTStatus) -> u8 {
    match s {
        DeltaTStatus::Idle => 0,
        DeltaTStatus::Started => 1,
        DeltaTStatus::Running => 2,
        DeltaTStatus::HeldByFlowReturn => 3,
        DeltaTStatus::HeldByMinRun => 4,
        DeltaTStatus::Stopped => 5,
        DeltaTStatus::BelowCollectorMin => 6,
        DeltaTStatus::SensorFault(_) => 7,
    }
}

const fn speed_code(s: SpeedStatus) -> u8 {
    match s {
        SpeedStatus::Off => 0,
        SpeedStatus::Starting => 1,
        SpeedStatus::Controlling => 2,
    }
}

const fn anti_seize_code(s: AntiSeizeStatus) -> u8 {
    match s {
        AntiSeizeStatus::Pass => 0,
        AntiSeizeStatus::AntiSeize => 1,
        AntiSeizeStatus::Purge => 2,
    }
}

const fn class_code(c: Class) -> u8 {
    match c {
        Class::BothOff => 0,
        Class::BothOn => 1,
        Class::OnlyCostos => 2,
        Class::OnlyBx => 3,
        Class::NoReference => 4,
    }
}

/// One control second as Prometheus text. `channels` are the VBus channel
/// numbers of S1..S5 (0 = not configured); `extra` the measured-only
/// sensors S6..S10 with theirs.
#[must_use]
pub fn sample(
    out: &CycleOutput,
    channels: [u8; 5],
    extra: [(Option<Reading>, u8); EXTRA],
    passthrough: &[(String, f64)],
    derived: &[(&str, f64)],
    shadow: Option<Class>,
    ts: u64,
) -> String {
    let mut s = String::with_capacity(1800);
    let r = &out.readings;
    let [c1, c2, c3, c4, c5] = channels;
    let own: [(Option<Reading>, u8); 5] = [
        (Some(r.collector), c1),
        (Some(r.store_bottom), c2),
        (r.store_top, c3),
        (r.flow, c4),
        (r.ret, c5),
    ];
    for (reading, ch) in own.iter().chain(extra.iter()) {
        let ch = *ch;
        let Some(reading) = reading else { continue };
        if ch == 0 {
            continue;
        }
        match reading {
            Ok(c) => {
                line(&mut s, &format!("costos_temperature_{ch:02}"), c.get(), ts);
                line(&mut s, &format!("costos_sensor_fault_{ch:02}"), 0, ts);
            }
            Err(_) => line(&mut s, &format!("costos_sensor_fault_{ch:02}"), 1, ts),
        }
    }
    let duty = out.duty.percent();
    line(
        &mut s,
        "costos_relay_01",
        if duty > 0 { 100 } else { 0 },
        ts,
    );
    line(&mut s, "costos_PWM_0_10V_A", duty, ts);
    // The BX's other outputs, as vbus2influx writes them: CoSTOS has no
    // second relay or PWM in use, so they are 0, and a dashboard built on
    // the vbus2influx series finds every one of them.
    for name in [
        "costos_relay_02",
        "costos_relay_03",
        "costos_relay_04",
        "costos_relay_05",
        "costos_PWM_0_10V_B",
    ] {
        line(&mut s, name, 0, ts);
    }
    line(
        &mut s,
        "costos_requested_percent",
        out.solar.requested.percent(),
        ts,
    );
    if let Some(k) = out.solar.delta_t.delta_t {
        line(&mut s, "costos_delta_t", k.get(), ts);
    }
    line(
        &mut s,
        "costos_delta_t_status",
        delta_t_code(out.solar.delta_t.status),
        ts,
    );
    line(
        &mut s,
        "costos_speed_status",
        speed_code(out.solar.speed),
        ts,
    );
    line(
        &mut s,
        "costos_anti_seize",
        anti_seize_code(out.solar.anti_seize),
        ts,
    );
    line(
        &mut s,
        "costos_store_max_reached",
        flag(!out.solar.store_max.allows_loading()),
        ts,
    );
    let i = out.interventions;
    line(
        &mut s,
        "costos_safety_collector_emergency",
        flag(i.collector_emergency),
        ts,
    );
    line(
        &mut s,
        "costos_safety_store_emergency",
        flag(i.store_emergency),
        ts,
    );
    line(
        &mut s,
        "costos_safety_min_off_time",
        flag(i.min_off_time),
        ts,
    );
    line(
        &mut s,
        "costos_safety_sensor_unknown",
        flag(i.sensor_unknown),
        ts,
    );
    line(&mut s, "costos_inhibit", flag(out.inhibit), ts);
    let a = out.alarms;
    for (kind, on) in [
        ("sensor", a.sensor.is_some()),
        ("store_max", a.store_max),
        ("no_circulation", a.no_circulation),
        ("delta_t_too_high", a.delta_t_too_high),
        ("night_circulation", a.night_circulation),
    ] {
        line(
            &mut s,
            &format!("costos_alarm{{kind=\"{kind}\"}}"),
            flag(on),
            ts,
        );
    }
    if let Some(w) = out.heat_power_w {
        line(&mut s, "costos_heat_power_w", w, ts);
    }
    let c = out.counters;
    line(&mut s, "costos_heat_wh_total", c.heat_wh, ts);
    line(&mut s, "costos_heat_loss_wh_total", c.heat_loss_wh, ts);
    line(&mut s, "costos_pump_seconds_total", c.pump_seconds, ts);
    line(&mut s, "costos_starts_total", c.starts, ts);
    line(&mut s, "costos_pump_wh_total", c.pump_wh, ts);
    line(
        &mut s,
        "costos_collector_hot_seconds_total",
        c.collector_hot_seconds,
        ts,
    );
    if let Some(class) = shadow {
        line(&mut s, "costos_shadow_class", class_code(class), ts);
    }
    // Values worked out from the readings and the settings
    // (`crate::derived`): store content, …
    for (name, value) in derived {
        line(&mut s, &format!("costos_{name}"), value, ts);
    }
    // Shadow mode: the rest of vbus2influx's series, raw (the BX's
    // unused inputs), under the same names. Only names vbus2influx itself
    // uses get here (letters, digits, underscore).
    for (name, value) in passthrough {
        if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            line(&mut s, &format!("costos_{name}"), value, ts);
        }
    }
    s
}

/// The waiting samples, oldest first, each with a sequence number: the
/// sender identifies what it sent by number, because the queue can lose
/// its oldest entries (capacity) while a request is in flight.
#[derive(Debug, Default)]
struct Queue {
    samples: VecDeque<(u64, String)>,
    next: u64,
    /// Dropped because the queue was full.
    dropped: u64,
    /// Samples confirmed by VictoriaMetrics.
    sent: u64,
    last_error: Option<String>,
    stop: bool,
}

impl Queue {
    fn push(&mut self, sample: String) {
        self.samples.push_back((self.next, sample));
        self.next = self.next.wrapping_add(1);
    }

    /// The next request: the newest sample and up to `batch − 1` of the
    /// oldest, as (sequence numbers, body).
    fn pick(&self, batch: usize) -> (Vec<u64>, String) {
        let n = self.samples.len();
        if n == 0 || batch == 0 {
            return (Vec::new(), String::new());
        }
        let oldest = n.saturating_sub(1).min(batch.saturating_sub(1));
        let chosen = self.samples.iter().take(oldest).chain(self.samples.back());
        let mut seqs = Vec::with_capacity(oldest.saturating_add(1));
        let mut body = String::new();
        for (seq, text) in chosen {
            seqs.push(*seq);
            body.push_str(text);
        }
        (seqs, body)
    }

    /// Removes what VictoriaMetrics confirmed.
    fn remove(&mut self, seqs: &[u64]) {
        let before = self.samples.len();
        self.samples.retain(|(seq, _)| !seqs.contains(seq));
        let gone = before.saturating_sub(self.samples.len());
        self.sent = self.sent.saturating_add(gone as u64);
    }
}

/// State shared between the control thread and the sender thread.
type Shared = Arc<(Mutex<Queue>, Condvar)>;

/// The push to VictoriaMetrics.
pub struct Metrics {
    shared: Shared,
    capacity: usize,
    thread: Option<thread::JoinHandle<()>>,
}

impl Metrics {
    /// Starts the sender for `base` (e.g. `http://localhost:8428`); samples
    /// go to `base/api/v1/import/prometheus`. `token` is sent as
    /// `Authorization: Bearer …` if given. At most `capacity` samples wait.
    pub fn start(base: &str, token: Option<String>, capacity: usize) -> Self {
        let url = format!("{}/api/v1/import/prometheus", base.trim_end_matches('/'));
        let shared: Shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let worker = Arc::clone(&shared);
        let thread = thread::spawn(move || send_loop(&url, token.as_deref(), &worker));
        Self {
            shared,
            capacity: capacity.max(1),
            thread: Some(thread),
        }
    }

    /// Queues samples saved at the last stop, oldest first, ahead of the
    /// new ones (the capacity applies as for [`Self::push`]).
    pub fn restore(&self, samples: Vec<String>) {
        for s in samples {
            self.push(s);
        }
    }

    /// Queues one second's sample (never blocks on the network).
    pub fn push(&self, sample: String) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut q) = lock.lock() {
            while q.samples.len() >= self.capacity {
                let _ = q.samples.pop_front();
                q.dropped = q.dropped.saturating_add(1);
            }
            q.push(sample);
        }
        cvar.notify_one();
    }

    /// The queue as metrics series: waiting, sent, dropped (the push
    /// reports on itself; the numbers are from before this sample).
    #[must_use]
    pub fn series(&self) -> Vec<(&'static str, f64)> {
        let (lock, _) = &*self.shared;
        lock.lock().map_or_else(
            |_| Vec::new(),
            |q| {
                #[allow(clippy::cast_precision_loss)]
                let v = vec![
                    ("metrics_waiting", q.samples.len() as f64),
                    ("metrics_sent_total", q.sent as f64),
                    ("metrics_dropped_total", q.dropped as f64),
                ];
                v
            },
        )
    }

    /// For the status line: waiting, sent, dropped, last error.
    #[must_use]
    pub fn status(&self) -> String {
        let (lock, _) = &*self.shared;
        lock.lock().map_or_else(
            |_| "metrics: state unavailable".into(),
            |q| {
                format!(
                    "metrics: {} waiting, {} sent, {} dropped{}",
                    q.samples.len(),
                    q.sent,
                    q.dropped,
                    q.last_error
                        .as_ref()
                        .map_or_else(String::new, |e| format!(", last error: {e}"))
                )
            },
        )
    }

    /// Stops the sender after one last attempt to send what is waiting
    /// (bounded by the request timeout).
    ///
    /// Returns what is still unsent afterwards, oldest first, for
    /// [`save_queue`].
    pub fn stop(mut self) -> Vec<String> {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut q) = lock.lock() {
            q.stop = true;
        }
        cvar.notify_one();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        lock.lock()
            .map(|mut q| q.samples.drain(..).map(|(_, s)| s).collect())
            .unwrap_or_default()
    }
}

/// The separator line between samples in the queue file (a comment in
/// Prometheus' text format, so a stray one would be harmless).
const SAMPLE_MARK: &str = "# costos sample";

/// Writes unsent samples to `path` (atomically: a temporary file renamed
/// over it); with none, removes the file.
pub fn save_queue(path: &std::path::Path, samples: &[String]) -> std::io::Result<()> {
    if samples.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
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
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// Reads samples saved by [`save_queue`] and removes the file; none if
/// there is no file.
pub fn load_queue(path: &std::path::Path) -> std::io::Result<Vec<String>> {
    let body = match std::fs::read_to_string(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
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

fn post(agent: &ureq::Agent, url: &str, token: Option<&str>, body: &str) -> Result<(), String> {
    let mut req = agent.post(url).header("Content-Type", "text/plain");
    if let Some(t) = token {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    req.send(body).map(|_| ()).map_err(|e| e.to_string())
}

fn send_loop(url: &str, token: Option<&str>, shared: &Shared) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let (lock, cvar) = &**shared;
    let mut backoff = Duration::from_secs(1);
    loop {
        // Wait for something to send (or the stop).
        let (seqs, body, stopping) = {
            let Ok(mut q) = lock.lock() else { return };
            while q.samples.is_empty() && !q.stop {
                q = match cvar.wait(q) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
            if q.samples.is_empty() {
                return;
            }
            let (seqs, body) = q.pick(BATCH);
            (seqs, body, q.stop)
        };
        let result = post(&agent, url, token, &body);
        let Ok(mut q) = lock.lock() else { return };
        match result {
            Ok(()) => {
                q.remove(&seqs);
                q.last_error = None;
                backoff = Duration::from_secs(1);
                if stopping && q.samples.is_empty() {
                    return;
                }
            }
            Err(e) => {
                q.last_error = Some(e);
                if stopping {
                    // One try at the end only; what is left is lost (it is
                    // memory only until the disk buffer exists).
                    return;
                }
                drop(q);
                thread::sleep(backoff);
                backoff = (backoff.saturating_mul(2)).min(Duration::from_secs(60));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};

    #[test]
    fn pick_newest_and_oldest() {
        let mut q = Queue::default();
        assert!(q.pick(600).0.is_empty());
        for i in 0..5 {
            q.push(format!("{i}\n"));
        }
        assert_eq!(q.pick(3), (vec![0, 1, 4], "0\n1\n4\n".to_owned()));
        assert_eq!(q.pick(600).0, vec![0, 1, 2, 3, 4]);
        // The oldest is dropped while the request is in flight: removing
        // by number still removes exactly what was sent and is left.
        let (seqs, _) = q.pick(3);
        let _ = q.samples.pop_front();
        q.remove(&seqs);
        let left: Vec<&str> = q.samples.iter().map(|(_, s)| s.as_str()).collect();
        assert_eq!(left, ["2\n", "3\n"]);
        assert_eq!(q.sent, 2);
    }

    /// The format of one sample, from a real control second of the
    /// simulator.
    /// Precision by series: temperatures 0.1 K, power whole W, energy
    /// 0.01 kWh, integers untouched, the passthrough as it comes.
    #[test]
    fn rounding_by_series() {
        let mut s = String::new();
        line(&mut s, "costos_temperature_01", 61.237_003_f32, 1);
        line(&mut s, "costos_delta_t", -0.04_f32, 1);
        line(&mut s, "costos_heat_power_w", 1520.83_f32, 1);
        line(&mut s, "costos_store_content_kwh", 12.3456_f64, 1);
        line(&mut s, "costos_store_mean_celsius", 50.0_f64, 1);
        line(&mut s, "costos_starts_total", 17_u32, 1);
        line(&mut s, "costos_cycle_ms", 0.034_567_f64, 1);
        line(&mut s, "costos_irradiation_sensor", 345.678_f64, 1);
        assert_eq!(
            s,
            "costos_temperature_01 61.2 1\n\
             costos_delta_t 0 1\n\
             costos_heat_power_w 1521 1\n\
             costos_store_content_kwh 12.35 1\n\
             costos_store_mean_celsius 50 1\n\
             costos_starts_total 17 1\n\
             costos_cycle_ms 0.035 1\n\
             costos_irradiation_sensor 345.678 1\n"
        );
    }

    #[test]
    fn sample_lines() {
        let cfg = costos_sim::Scenario::summer_day().cycle_config();
        let raw = costos_cycle::Readings {
            collector: Ok(costos_core::Celsius::from_const(60.0)),
            store_bottom: Ok(costos_core::Celsius::from_const(40.0)),
            store_top: Some(Ok(costos_core::Celsius::from_const(45.0))),
            flow: Some(Err(costos_core::SensorFault::OpenCircuit)),
            ret: None,
        };
        let (_, out) = costos_cycle::step(
            &cfg,
            costos_cycle::CycleState::default(),
            costos_core::Seconds::new(0),
            costos_core::TimeOfDay::MIDNIGHT,
            &raw,
        );
        let extra = [
            (Some(Ok(costos_core::Celsius::from_const(35.5))), 6),
            (Some(Err(costos_core::SensorFault::Stale)), 7),
            (None, 8),
            // S9 not configured here (the passthrough below carries the
            // BX's 09); S10 from the HAT.
            (None, 0),
            (Some(Ok(costos_core::Celsius::from_const(48.5))), 10),
        ];
        let s = sample(
            &out,
            [1, 2, 3, 4, 5],
            extra,
            &[("temperature_09".into(), 999.9), ("bad name".into(), 1.0)],
            &[("store_content_kwh", 27.9)],
            Some(Class::OnlyCostos),
            1_764_444_000_000,
        );
        assert!(
            s.contains("costos_temperature_01 60 1764444000000\n"),
            "{s}"
        );
        assert!(s.contains("costos_sensor_fault_04 1 "));
        assert!(
            !s.contains("costos_temperature_04"),
            "faulty sensor written"
        );
        assert!(
            !s.contains("costos_temperature_05") && !s.contains("costos_sensor_fault_05"),
            "unconfigured sensor written"
        );
        assert!(s.contains("costos_alarm{kind=\"sensor\"} 1 "));
        assert!(s.contains("costos_shadow_class 2 "));
        assert!(s.contains("costos_temperature_06 35.5 "));
        assert!(s.contains("costos_sensor_fault_07 1 "));
        assert!(
            !s.contains("costos_temperature_08") && !s.contains("costos_sensor_fault_08"),
            "S8 not configured"
        );
        assert!(s.contains("costos_relay_05 0 "));
        assert!(s.contains("costos_PWM_0_10V_B 0 "));
        assert!(s.contains("costos_temperature_09 999.9 "));
        assert!(s.contains("costos_temperature_10 48.5 "));
        assert!(!s.contains("bad name"));
        assert!(s.contains("costos_store_content_kwh 27.9 "));
        for l in s.lines() {
            assert_eq!(l.split(' ').count(), 3, "bad line {l}");
        }
    }

    /// Against a tiny HTTP server: the sample arrives at the import path
    /// with the token; the queue is empty afterwards.
    #[test]
    fn pushes_over_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut head = Vec::new();
            let mut len = 0;
            loop {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if l == "\r\n" {
                    break;
                }
                head.push(l);
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let mut s = s;
            s.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
            (head, String::from_utf8(body).unwrap())
        });
        let m = Metrics::start(&format!("http://{addr}/"), Some("secret".into()), 10);
        m.push("costos_test 1 1764444000000\n".into());
        let (head, body) = server.join().unwrap();
        assert!(head[0].starts_with("POST /api/v1/import/prometheus "));
        assert!(
            head.iter()
                .any(|h| h.trim() == "authorization: Bearer secret"
                    || h.trim() == "Authorization: Bearer secret")
        );
        assert_eq!(body, "costos_test 1 1764444000000\n");
        // Wait for the sender to record the success.
        for _ in 0..50 {
            if m.status().starts_with("metrics: 0 waiting, 1 sent") {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            m.status().starts_with("metrics: 0 waiting, 1 sent"),
            "{}",
            m.status()
        );
        m.stop();
    }

    /// Nobody listening: samples stay queued (up to the capacity, then
    /// the oldest are dropped and counted).
    #[test]
    fn keeps_samples_while_unreachable() {
        let m = Metrics::start("http://127.0.0.1:9", None, 3);
        for i in 0..5 {
            m.push(format!("x {i} 0\n"));
        }
        thread::sleep(Duration::from_millis(100));
        let st = m.status();
        assert!(
            st.starts_with("metrics: 3 waiting, 0 sent, 2 dropped"),
            "{st}"
        );
        // What's unsent at the stop survives a restart through the file.
        let rest = m.stop();
        assert_eq!(rest, ["x 2 0\n", "x 3 0\n", "x 4 0\n"]);
        let dir = std::env::temp_dir().join(format!("costosd-queue-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("metrics-queue.txt");
        save_queue(&path, &rest).unwrap();
        let back = load_queue(&path).unwrap();
        assert_eq!(back, rest);
        assert!(!path.exists(), "removed once loaded");
        assert!(load_queue(&path).unwrap().is_empty());
        // Restored ahead of new samples, oldest first.
        let m = Metrics::start("http://127.0.0.1:9", None, 10);
        m.restore(back);
        m.push("x 5 0\n".into());
        thread::sleep(Duration::from_millis(50));
        assert_eq!(m.stop(), ["x 2 0\n", "x 3 0\n", "x 4 0\n", "x 5 0\n"]);
        // Nothing left: the file goes.
        save_queue(&path, &["y 1 0\n".to_owned()]).unwrap();
        save_queue(&path, &[]).unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
