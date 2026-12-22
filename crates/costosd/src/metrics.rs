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
//! | `costos_alarm{kind="…"}` | 1 while active: `sensor`, `store_max`, `no_circulation`, `delta_t_too_high`, `night_circulation`, `flow_return_swapped` |
//! | `costos_heat_power_w` | heat output into the store now, W (flow from the duty × ρc × (S4 − S5)); not written with the pump off |
//! | `costos_heat_wh_total`, `costos_heat_loss_wh_total`, `costos_pump_seconds_total`, `costos_starts_total`, `costos_pump_wh_total`, `costos_collector_hot_seconds_total` | the counters |
//! | `costos_speed_level_percent` | the speed control's inner level: the PI controller's integral part (BX-like steps: the current step speed); with `costos_PWM_0_10V_A` and `costos_delta_t` against `costos_setting_speed_setpoint_k` it shows how the controller works |
//! | `costos_uptime_seconds`, `costos_cycle_ms` (time the control second took, reading to decision), `costos_tick_late_ms` (how late the second started against its schedule) | daemon health: alert when it stalls or the Pi is overloaded |
//! | `costos_vbus_data_age_seconds`, `costos_vbus_unusable_seconds_total` | shadow mode: how old vbus2influx's data is, and how many seconds had none usable |
//! | `costos_metrics_waiting`, `costos_metrics_compressed`, `costos_metrics_buffer_bytes`, `costos_metrics_sent_total`, `costos_metrics_dropped_total` | the push itself: samples waiting (of which compressed), the memory they take, sent, dropped at the limit |
//! | `costos_clock_holding`, `costos_clock_held_dropped_total` | 1 while samples are held until the clock is synced after a boot (`crate::clock`), and how many of them were dropped |
//! | `costos_hot_water_draw`, `_draws_today`, `_draw_minutes_today` | hot-water draws from S9/S10 (`crate::draw`), only where they are measured |
//! | HAT diagnostics (`costos_watchdog_*`, `costos_s1_*`, `costos_onewire_faults_sNN_total`, `costos_pwm_*`) | with `--hat`, see `crate::hat` and bring-up 4.1 |
//! | `costos_shadow_agree_today_percent`, `_differences_today`, `_only_costos_today_minutes`, `_only_bx_today_minutes`, `_no_bx_data_today_minutes`, `_speed_diff_today_percent` | shadow mode only: the day's comparison so far, reset at midnight UTC (the last value before it is the day's verdict) |
//! | `costos_shadow_class` | shadow mode only: 0 both off, 1 both on, 2 CoSTOS only, 3 BX only, 4 no BX data |
//! | `costos_temperature_09`, `_11`, `_12`, `costos_irradiation_10`, `costos_flow_rate_NN`, `costos_pressure_NN` | shadow mode only: whatever else vbus2influx delivers, mirrored raw (on the reference installation the BX's unused inputs: 999.9, full scale, 0) |
//!
//! The prefix is always `costos`, so it never collides with
//! `vbus2influx_*`; a chart of both is
//! `costos_temperature_01 or vbus2influx_temperature_01`.
//!
//! **Sending** happens in a thread of its own, so a slow or unreachable
//! database never delays the control second. Each second's sample goes
//! into the buffer (`crate::buffer`): uncompressed for the newest
//! `installation.metrics.raw_hours` (default 1), then compressed losslessly in
//! blocks of 10 minutes (the time stamp once per sample, then zstd: about
//! 176×), at most `installation.metrics.buffer_mb` (default 512) in all. Every request
//! carries either the newest samples (the newest always, so live dashboards
//! recover at once, plus up to 599 of the oldest) as plain text, or one
//! block, unpacked and sent as zstd with `Content-Encoding: zstd`: that
//! needs **VictoriaMetrics v1.114.0 or later (LTS: v1.110.4)**. A sample
//! leaves only after VictoriaMetrics answered 2xx; a failure keeps it and
//! waits longer before the next try (1 s, doubling, at most 60 s).
//!
//! **Across a restart**: what is still unsent when the daemon stops
//! (SIGTERM: an update, a reboot) is written to the state directory
//! (`metrics-queue.txt` and `metrics-queue.blocks/`) and sent first after
//! the next start. Only at the stop, on purpose (`crate::buffer`).
//!
//! **Before the clock is set** after a boot, samples are *held*
//! ([`Metrics::hold`], stamped from the boot by `crate::clock`) and go out
//! only after [`Metrics::release`] has shifted them to real time.
//!
//! **Unreachable for a day**: while every request fails, the time since
//! the first failure is kept ([`Health`]); after [`UNREACHABLE_WARN`]
//! (24 h) the web interface shows a large warning with the room left in
//! the buffer. The samples are kept either way, up to the limit. Earlier,
//! and by mail: an event after an hour, when the buffer is 80 % full and
//! when samples are dropped (`crate::metricswatch`).

use costos_web::snapshot::EXTRA;

use crate::buffer::{Buffer, BufferConfig, Drained, Pick, pack, wire_body};
use std::fmt::Write as _;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use costos_core::Reading;
use costos_core::anti_seize::AntiSeizeStatus;
use costos_core::delta_t::DeltaTStatus;
use costos_core::speed::SpeedStatus;
use costos_cycle::CycleOutput;

use crate::shadow::Class;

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
        ("flow_return_swapped", a.flow_return_swapped),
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

/// The sender's own state beside the buffer.
#[derive(Debug)]
struct State {
    buf: Buffer,
    last_error: Option<String>,
    /// Since when every request has failed (`None`: the last one went
    /// through, or none was tried yet). The web interface warns after
    /// [`UNREACHABLE_WARN`].
    failing_since: Option<Instant>,
    stop: bool,
}

/// After this long without a successful request, the web interface shows
/// a warning (the samples are kept, up to `installation.metrics.buffer_mb`).
pub const UNREACHABLE_WARN: Duration = Duration::from_secs(24 * 3600);

/// The push's health for the web interface (`webview::problems`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Health {
    /// Every request has failed for this long.
    pub failing_for: Option<Duration>,
    /// Samples waiting, held ones included.
    pub waiting: usize,
    /// Of those, held for the clock.
    pub held: usize,
    /// Memory they take, and the limit.
    pub bytes: usize,
    /// `installation.metrics.buffer_mb` in bytes.
    pub max_bytes: usize,
    /// The last request's error, if it failed.
    pub last_error: Option<String>,
    /// Samples dropped at the limit since the start (`metricswatch`).
    pub dropped: u64,
}

/// State shared between the control thread and the sender thread.
type Shared = Arc<(Mutex<State>, Condvar)>;

/// How long the sender may keep sending after the stop before it hands
/// the rest to [`Metrics::stop`] (saved to disk by the caller).
const STOP_BUDGET: Duration = Duration::from_secs(5);

/// The push to VictoriaMetrics.
pub struct Metrics {
    shared: Shared,
    thread: Option<thread::JoinHandle<()>>,
}

impl Metrics {
    /// Starts the sender for `base` (e.g. `http://localhost:8428`); samples
    /// go to `base/api/v1/import/prometheus`. `token` is sent as
    /// `Authorization: Bearer …` if given. `cfg`: how long samples stay
    /// uncompressed and how much may wait in all (`crate::buffer`).
    pub fn start(base: &str, token: Option<String>, cfg: BufferConfig) -> Self {
        let url = format!("{}/api/v1/import/prometheus", base.trim_end_matches('/'));
        let shared: Shared = Arc::new((
            Mutex::new(State {
                buf: Buffer::new(cfg),
                last_error: None,
                failing_since: None,
                stop: false,
            }),
            Condvar::new(),
        ));
        let worker = Arc::clone(&shared);
        let thread = thread::spawn(move || send_loop(&url, token.as_deref(), &worker));
        Self {
            shared,
            thread: Some(thread),
        }
    }

    /// Queues what was saved at the last stop, ahead of the new samples.
    pub fn restore(&self, saved: Drained) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.buf.restore(saved);
        }
        cvar.notify_one();
    }

    /// From now on samples are held: their stamps count from the boot,
    /// not from a real clock (`crate::clock`). Nothing held is sent.
    pub fn hold(&self) {
        let (lock, _) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.buf.hold();
        }
    }

    /// The clock is set: every held sample's stamp moves by `shift_ms`
    /// and it goes out like any other (`Buffer::release`).
    pub fn release(&self, shift_ms: i64) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.buf.release(shift_ms);
        }
        cvar.notify_one();
    }

    /// For the web interface's warnings.
    #[must_use]
    pub fn health(&self) -> Option<Health> {
        let (lock, _) = &*self.shared;
        lock.lock().ok().map(|st| Health {
            failing_for: st.failing_since.map(|t| t.elapsed()),
            waiting: st.buf.waiting(),
            held: st.buf.held(),
            bytes: st.buf.bytes(),
            max_bytes: st.buf.max_bytes(),
            last_error: st.last_error.clone(),
            dropped: st.buf.dropped,
        })
    }

    /// Queues one second's sample (never blocks on the network or on
    /// compression).
    pub fn push(&self, sample: String) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.buf.push(sample);
        }
        cvar.notify_one();
    }

    /// The buffer as metrics series (the push reports on itself; the
    /// numbers are from before this sample).
    #[must_use]
    pub fn series(&self) -> Vec<(&'static str, f64)> {
        let (lock, _) = &*self.shared;
        lock.lock().map_or_else(
            |_| Vec::new(),
            |st| {
                #[allow(clippy::cast_precision_loss)]
                let v = vec![
                    ("metrics_waiting", st.buf.waiting() as f64),
                    ("metrics_compressed", st.buf.compressed() as f64),
                    ("metrics_held", st.buf.held() as f64),
                    (
                        "metrics_failing_seconds",
                        st.failing_since
                            .map_or(0.0, |t| t.elapsed().as_secs_f64().floor()),
                    ),
                    ("metrics_buffer_bytes", st.buf.bytes() as f64),
                    ("metrics_sent_total", st.buf.sent as f64),
                    ("metrics_dropped_total", st.buf.dropped as f64),
                ];
                v
            },
        )
    }

    /// For the status line: waiting (of which compressed, and the memory),
    /// sent, dropped, last error.
    #[must_use]
    pub fn status(&self) -> String {
        let (lock, _) = &*self.shared;
        lock.lock().map_or_else(
            |_| "metrics: state unavailable".into(),
            |st| {
                #[allow(clippy::cast_precision_loss)]
                let mb = st.buf.bytes() as f64 / (1024.0 * 1024.0);
                let held = st.buf.held();
                format!(
                    "metrics: {} waiting ({} compressed{}, {mb:.1} MB), {} sent, {} dropped{}",
                    st.buf.waiting(),
                    st.buf.compressed(),
                    if held > 0 {
                        format!(", {held} held for the clock")
                    } else {
                        String::new()
                    },
                    st.buf.sent,
                    st.buf.dropped,
                    st.last_error
                        .as_ref()
                        .map_or_else(String::new, |e| format!(", last error: {e}"))
                )
            },
        )
    }

    /// Stops the sender: it keeps sending for at most [`STOP_BUDGET`],
    /// then ends. Returns what is still unsent, held samples included,
    /// for `crate::buffer::save`.
    pub fn stop(mut self) -> Drained {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.stop = true;
        }
        cvar.notify_one();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        lock.lock().map(|mut st| st.buf.drain()).unwrap_or_default()
    }
}

/// Why a request didn't go through.
enum PostError {
    /// The network or VictoriaMetrics: try again later.
    Send(String),
    /// The block itself can't be unpacked (its checksum fails, or it
    /// isn't zstd): drop it (`Buffer::discard`).
    Damaged(String),
    /// The server answered 400: it can't use this request, and sending it
    /// again won't change that. Dropped like a damaged block, or it would
    /// hold up everything behind it forever. VictoriaMetrics itself
    /// answers 400 only to a body it can't decompress (lines that don't
    /// parse are skipped with 204, checked against v1.114.0 on
    /// 21 Dec 2026), so this guards against a proxy in front of it. Every
    /// other failure (401, 403, 413, 5xx, the network) is retried: those
    /// are settings or outages, and the samples should wait for the fix.
    Refused(String),
}

/// One request: plain text, or a block unpacked and packed again as zstd
/// for `Content-Encoding: zstd` (VictoriaMetrics v1.114.0 / v1.110.4 or
/// later, `crate::buffer`).
fn post(agent: &ureq::Agent, url: &str, token: Option<&str>, pick: &Pick) -> Result<(), PostError> {
    let mut req = agent.post(url).header("Content-Type", "text/plain");
    if let Some(t) = token {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    match pick {
        Pick::Raw { body, .. } => req.send(body.as_bytes()),
        Pick::Block {
            packed, shift_ms, ..
        } => {
            let body =
                wire_body(packed, *shift_ms).map_err(|e| PostError::Damaged(e.to_string()))?;
            req.header("Content-Encoding", "zstd").send(body.as_slice())
        }
    }
    .map(|_| ())
    .map_err(|e| match e {
        ureq::Error::StatusCode(400) => {
            PostError::Refused("refused by the server as malformed (HTTP 400)".into())
        }
        e => PostError::Send(e.to_string()),
    })
}

fn send_loop(url: &str, token: Option<&str>, shared: &Shared) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let (lock, cvar) = &**shared;
    let mut backoff = Duration::from_secs(1);
    let mut stop_since: Option<Instant> = None;
    loop {
        // Compress what has left the uncompressed window: taken out under
        // the lock, compressed outside it, so the control thread's push
        // never waits on zstd.
        let due = lock.lock().ok().and_then(|mut st| st.buf.take_due());
        if let Some((samples, held)) = due {
            let n = samples.len();
            match pack(&samples) {
                Ok(packed) => {
                    if let Ok(mut st) = lock.lock() {
                        st.buf.add_block(n, packed, held);
                    }
                }
                // Can't happen writing to memory; if it did, the samples
                // would be lost: say so.
                Err(e) => {
                    if let Ok(mut st) = lock.lock() {
                        st.last_error = Some(format!("compression: {e}"));
                        st.buf.dropped = st.buf.dropped.saturating_add(n as u64);
                    }
                }
            }
            continue;
        }
        // Wait for something to send (or the stop).
        let pick = {
            let Ok(mut st) = lock.lock() else { return };
            // Held samples don't count: they wait for the clock, and
            // `push`/`release` wake this thread again.
            while !st.buf.has_sendable() && !st.stop {
                st = match cvar.wait(st) {
                    Ok(st) => st,
                    Err(_) => return,
                };
            }
            if st.stop {
                let since = *stop_since.get_or_insert_with(Instant::now);
                if !st.buf.has_sendable() || since.elapsed() > STOP_BUDGET {
                    return;
                }
            }
            match st.buf.pick() {
                Some(p) => p,
                None => continue,
            }
        };
        let result = post(&agent, url, token, &pick);
        let Ok(mut st) = lock.lock() else { return };
        match result {
            Ok(()) => {
                st.buf.confirm(&pick);
                st.last_error = None;
                st.failing_since = None;
                backoff = Duration::from_secs(1);
            }
            Err(PostError::Damaged(e)) => {
                st.buf.discard(&pick);
                st.last_error = Some(format!("damaged block dropped: {e}"));
            }
            Err(PostError::Refused(e)) => {
                st.buf.discard(&pick);
                st.last_error = Some(format!("samples dropped: {e}"));
            }
            Err(PostError::Send(e)) => {
                st.last_error = Some(e);
                st.failing_since.get_or_insert_with(Instant::now);
                if st.stop {
                    // No more tries at the stop: the rest is saved.
                    return;
                }
                // The pause before the next try, ended early by a stop
                // only (new samples don't shorten it). A plain sleep here
                // held a `docker stop` for up to 60 s during an outage,
                // past Docker's stop timeout (20 s in bring-up 6), so the
                // samples waiting for VictoriaMetrics, the very ones this
                // buffer keeps, were lost to the kill (soak test,
                // 21 Dec 2026).
                let wait = cvar.wait_timeout_while(st, backoff, |st| !st.stop);
                drop(wait);
                backoff = (backoff.saturating_mul(2)).min(Duration::from_secs(60));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};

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
        let m = Metrics::start(
            &format!("http://{addr}/"),
            Some("secret".into()),
            BufferConfig::new(24, 64),
        );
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
            if m.status().contains(" 1 sent") {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            m.status().starts_with("metrics: 0 waiting (0 compressed")
                && m.status().contains(" 1 sent"),
            "{}",
            m.status()
        );
        let _ = m.stop();
    }

    /// A server that answers 400 (a proxy refusing the body): that
    /// request is dropped and counted, and the next one goes through, so
    /// one refused request can't hold up the queue forever.
    #[test]
    fn a_refused_request_does_not_block_the_queue() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut bodies = Vec::new();
            for answer in ["400 Bad Request", "204 No Content"] {
                let (s, _) = listener.accept().unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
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
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let mut s = s;
                write!(
                    s,
                    "HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                bodies.push(String::from_utf8(body).unwrap());
            }
            bodies
        });
        let m = Metrics::start(&format!("http://{addr}/"), None, BufferConfig::new(24, 64));
        m.push("costos_refused 1 1764444000000\n".into());
        // The second sample only after the first was refused.
        for _ in 0..100 {
            if m.status().contains("1 dropped") {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(m.status().contains("0 sent, 1 dropped"), "{}", m.status());
        assert!(m.health().unwrap().last_error.unwrap().contains("HTTP 400"));
        m.push("costos_next 1 1764444001000\n".into());
        let bodies = server.join().unwrap();
        assert_eq!(
            bodies,
            [
                "costos_refused 1 1764444000000\n",
                "costos_next 1 1764444001000\n"
            ]
        );
        for _ in 0..50 {
            if m.status().contains("1 sent") {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(m.status().contains("1 sent, 1 dropped"), "{}", m.status());
        let _ = m.stop();
    }

    /// A stop during the pause between two tries ends the pause at once:
    /// `stop` returns long before the pause would (soak test, 21 Dec
    /// 2026: it used to wait up to 60 s, past Docker's stop timeout).
    #[test]
    fn a_stop_ends_the_pause_between_tries() {
        let m = Metrics::start("http://127.0.0.1:9", None, BufferConfig::new(24, 64));
        m.push("costos_wait 1 1764444000000\n".into());
        // Refused at once, twice: now in the second pause (2 s, until ~3 s).
        thread::sleep(Duration::from_millis(1500));
        let t = Instant::now();
        let unsent = m.stop();
        assert!(
            t.elapsed() < Duration::from_millis(500),
            "stop took {:?}",
            t.elapsed()
        );
        assert_eq!(unsent.samples(), 1, "the sample comes back out to be saved");
    }

    /// Nobody listening: samples stay queued (up to the limit, then the
    /// oldest are dropped and counted), and come back out at the stop.
    #[test]
    fn keeps_samples_while_unreachable() {
        let one = "x 0 0\n".len();
        let m = Metrics::start(
            "http://127.0.0.1:9",
            None,
            BufferConfig {
                raw_samples: 100,
                max_bytes: one * 3,
            },
        );
        for i in 0..5 {
            m.push(format!("x {i} 0\n"));
        }
        thread::sleep(Duration::from_millis(100));
        let st = m.status();
        assert!(
            st.starts_with("metrics: 3 waiting") && st.contains("2 dropped"),
            "{st}"
        );
        let h = m.health().unwrap();
        assert!(h.failing_for.is_some(), "the failure is timed");
        assert_eq!((h.waiting, h.held), (3, 0));
        let d = m.stop();
        assert!(d.blocks.is_empty());
        assert_eq!(d.raw, ["x 2 0\n", "x 3 0\n", "x 4 0\n"]);
    }

    /// Beyond the uncompressed window the sender compresses whole blocks
    /// by itself; a block is sent as zstd with `Content-Encoding: zstd`
    /// and arrives as the exact original text.
    #[test]
    fn compresses_and_sends_blocks() {
        let m = Metrics::start(
            "http://127.0.0.1:9",
            None,
            BufferConfig {
                raw_samples: 10,
                max_bytes: usize::MAX,
            },
        );
        for i in 0..(10 + crate::buffer::BLOCK) {
            m.push(format!("costos_x {i} {i}000\n"));
        }
        let mut st = String::new();
        for _ in 0..100 {
            st = m.status();
            if st.contains("(600 compressed") {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(st.contains("(600 compressed"), "{st}");
        let d = m.stop();
        let blocks = d.blocks;
        assert_eq!((blocks.len(), d.raw.len()), (1, 10));
        let text = crate::buffer::unpack(&blocks[0].packed, 0).unwrap();
        assert!(text.starts_with("costos_x 0 0000\n") && text.ends_with("costos_x 599 599000\n"));

        // And over HTTP: the header, and a body that unpacks to the text.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut zstd, mut len) = (false, 0);
            loop {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                let low = l.to_ascii_lowercase();
                zstd |= low.trim() == "content-encoding: zstd";
                if let Some(v) = low.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if l == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let mut s = s;
            s.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
            (zstd, body)
        });
        let m = Metrics::start(&format!("http://{addr}/"), None, BufferConfig::new(24, 64));
        m.restore(Drained {
            blocks: blocks.clone(),
            ..Drained::default()
        });
        let (zstd, body) = server.join().unwrap();
        assert!(zstd, "Content-Encoding: zstd");
        let sent = zstd::bulk::decompress(&body, 1 << 24).unwrap();
        assert_eq!(String::from_utf8(sent).unwrap(), text, "the original text");
        let _ = m.stop();
    }

    /// Held samples don't leave until the release, then arrive with the
    /// shift applied; a real sample pushed meanwhile goes out at once.
    #[test]
    fn held_until_released_over_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        thread::spawn(move || {
            for conn in listener.incoming() {
                let s = conn.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut len = 0;
                loop {
                    let mut l = String::new();
                    if r.read_line(&mut l).unwrap() == 0 {
                        break;
                    }
                    if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    if l == "\r\n" {
                        let mut body = vec![0; len];
                        r.read_exact(&mut body).unwrap();
                        let mut w = s.try_clone().unwrap();
                        w.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")
                            .unwrap();
                        tx.send(String::from_utf8(body).unwrap()).unwrap();
                        len = 0;
                    }
                }
            }
        });
        let m = Metrics::start(&format!("http://{addr}/"), None, BufferConfig::new(1, 64));
        m.hold();
        // Stamped from the boot: 30 s and 31 s after it.
        m.push("costos_x 1 30000\n".into());
        m.push("costos_x 2 31000\n".into());
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "nothing held may leave"
        );
        assert_eq!(m.health().unwrap().held, 2);
        m.release(1_796_000_000_000);
        let body = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(body, "costos_x 1 1796000030000\ncostos_x 2 1796000031000\n");
        m.push("costos_x 3 1796000032000\n".into());
        let body = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(body, "costos_x 3 1796000032000\n");
        assert_eq!(m.health().unwrap().held, 0);
        let _ = m.stop();
    }
}
