//! Settings → Diagnostics: what the daemon reports on itself
//! (ARCHITECTURE 7.1, `costos_web::diagnostics`).
//!
//! The control loop calls [`collect`] every [`EVERY`] and hands the result
//! to the web interface. Everything here is a read of what already exists
//! (the backend's health series, the metrics buffer, the MQTT status, a
//! few files under `/proc` and `/sys`) and takes well under a millisecond;
//! nothing here can fail the control loop: a value that can't be read is
//! left out or says "unknown".
//!
//! The rows are put into words and rated here, where the meaning of each
//! number is known ([`hardware`] for the HAT's series):
//!
//! | Group | Rows |
//! |---|---|
//! | CoSTOS | version (and the commit the image was built from), running since, mode, settings in use, the backend's status line, how late the last second started |
//! | Watchdog and HAT | the backend's health series in words: watchdog self-test, its timeout, tests, age of the last one, heartbeat, trip, S1 front end, 1-Wire faults per sensor, pump output readback; shadow mode: vbus2influx's data age |
//! | Clock | the kernel's sync state, samples held for the clock |
//! | Metrics | VictoriaMetrics: waiting, memory of the buffer, sent, dropped, failing since, last error |
//! | MQTT | off, or connected/down, broker, messages published and dropped |
//! | Alarm mails | on/off, recipients |
//! | Host | the Pi's CPU temperature and throttling, load, memory and threads of the process, open files, free space of the state directory, host uptime |

use std::path::Path;
use std::time::{Duration, Instant};

use costos_web::diagnostics::{Diagnostics, Group, Rating};

use crate::webview::human;

/// How often the page's data is collected.
pub const EVERY: Duration = Duration::from_secs(5);

/// The version of this build.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The commit the image was built from (the Docker build passes
/// `COSTOS_COMMIT`, CI's `github.sha`); `None` in a local build.
const COMMIT: Option<&str> = option_env!("COSTOS_COMMIT");

/// Below this much free space in the state directory: a warning (the
/// settings revisions, counters and the metrics buffer at a stop live
/// there).
const LOW_SPACE: u64 = 200 * 1024 * 1024;

/// The metrics push's health and its series, as [`Inputs::metrics`].
pub type MetricsView = (Option<crate::metrics::Health>, Vec<(&'static str, f64)>);

/// Everything [`collect`] reads, gathered by the control loop.
pub struct Inputs<'a> {
    /// Local time now, `YYYY-MM-DD HH:MM:SS`.
    pub now: String,
    /// When the daemon started.
    pub started: Instant,
    /// Simulator, shadow, HAT … in words.
    pub mode: String,
    /// The settings in use ("revision 7: …").
    pub settings: &'a str,
    /// The backend's own status line.
    pub backend: String,
    /// The backend's health series (`Backend::health`).
    pub health: Vec<(&'static str, f64)>,
    /// How late the last second started (real-time backends).
    pub lateness: Option<Duration>,
    /// The kernel's clock state.
    pub clock: crate::clock::Sync,
    /// Metric samples are held until the clock is confirmed.
    pub clock_holding: bool,
    /// The metrics push, if configured: its health and series.
    pub metrics: Option<MetricsView>,
    /// The MQTT publisher's status, if the web interface runs.
    pub mqtt: Option<crate::mqtt::Status>,
    /// The alarm mails' settings in use.
    pub mail: &'a costos_config::mail::Mail,
    /// The Pi's own series (`host::series`).
    pub host: Vec<(&'static str, f64)>,
    /// The state directory (for its free space).
    pub state_dir: &'a Path,
    /// Running in a container.
    pub in_docker: bool,
}

/// Collects the page's data.
#[must_use]
pub fn collect(i: &Inputs<'_>) -> Diagnostics {
    let mut groups = vec![
        about(i),
        hardware(&i.health),
        clock(i),
        metrics(i.metrics.as_ref()),
        mqtt(i.mqtt.as_ref()),
        mail(i.mail),
        host(i),
    ];
    // A group with nothing in it (the simulator has no hardware) says so
    // rather than showing an empty card.
    for g in &mut groups {
        if g.rows.is_empty() {
            g.row("—", "nothing to report here", Rating::Info);
        }
    }
    Diagnostics {
        collected: i.now.clone(),
        groups,
    }
}

/// Version, uptime, mode, settings, backend.
fn about(i: &Inputs<'_>) -> Group {
    let mut g = Group::new("CoSTOS");
    g.row(
        "Version",
        // An empty value (a local `docker build`) counts as none.
        COMMIT.filter(|c| !c.is_empty()).map_or_else(
            || format!("{VERSION} (local build)"),
            |c| format!("{VERSION}, commit {}", c.get(..12).unwrap_or(c)),
        ),
        Rating::Info,
    );
    g.row(
        "Control loop running for",
        human(i.started.elapsed()),
        Rating::Info,
    );
    g.row(
        "Mode",
        format!(
            "{}{}",
            i.mode,
            if i.in_docker { ", in a container" } else { "" }
        ),
        Rating::Info,
    );
    g.row("Settings in use", i.settings, Rating::Info);
    g.row("Source", &i.backend, Rating::Info);
    if let Some(l) = i.lateness {
        // A second that starts half a second late is still fine for the
        // control; much later points at an overloaded host.
        let ms = l.as_millis();
        g.row(
            "Last second started late by",
            format!("{ms} ms"),
            if ms < 500 { Rating::Ok } else { Rating::Warn },
        );
    }
    g
}

/// The value of a health series, if present.
fn get(h: &[(&'static str, f64)], name: &str) -> Option<f64> {
    h.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

/// The HAT's (or vbus2influx's) health series in words. Unknown series
/// are shown with their raw value, so a new counter is never hidden.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn hardware(h: &[(&'static str, f64)]) -> Group {
    let mut g = Group::new("Watchdog and HAT");
    let yes = |v: f64| v > 0.5;
    let secs = |v: f64| human(Duration::from_secs_f64(v.max(0.0)));
    let mut shown: Vec<&str> = Vec::new();
    let mut take = |n: &'static str| {
        shown.push(n);
        get(h, n)
    };
    if let Some(ok) = take("watchdog_selftest_ok") {
        let timeout = take("watchdog_timeout_seconds")
            .map_or_else(String::new, |t| format!(", timeout {t:.2} s"));
        if yes(ok) {
            g.row("Watchdog self-test", format!("passed{timeout}"), Rating::Ok);
        } else {
            g.row(
                "Watchdog self-test",
                format!("FAILED{timeout} (see the red banner)"),
                Rating::Bad,
            );
        }
    }
    if let Some(n) = take("watchdog_selftests_total") {
        g.row(
            "Watchdog tests since the start",
            format!("{n:.0}"),
            Rating::Info,
        );
    }
    if let Some(a) = take("watchdog_selftest_age_seconds") {
        // Re-tested every night in a quiet moment: older than two days
        // means none came (the pump ran through every night?).
        g.row(
            "Last watchdog test",
            format!("{} ago", secs(a)),
            if a < 2.0 * 86_400.0 {
                Rating::Ok
            } else {
                Rating::Warn
            },
        );
    }
    if let Some(r) = take("watchdog_retest_running") {
        if yes(r) {
            g.row("Watchdog re-test", "running now", Rating::Info);
        }
    }
    if let Some(on) = take("watchdog_on") {
        g.row(
            "Outputs enabled (GPIO 20)",
            if yes(on) { "yes" } else { "no" },
            Rating::Info,
        );
    }
    if let Some(b) = take("heartbeat_beating") {
        g.row(
            "Heartbeat to the watchdog",
            if yes(b) { "beating" } else { "stopped" },
            if yes(b) { Rating::Ok } else { Rating::Warn },
        );
    }
    if let Some(t) = take("pwm_trip") {
        g.row(
            "Pump output tripped",
            if yes(t) {
                "YES: held off until a restart (see the red banner)"
            } else {
                "no"
            },
            if yes(t) { Rating::Bad } else { Rating::Ok },
        );
    }
    if let Some(ok) = take("pwm_readback_ok") {
        let pct = take("pwm_readback_percent")
            .map_or_else(String::new, |p| format!(", measured {p:.0} %"));
        g.row(
            "Pump signal readback",
            format!("{}{pct}", if yes(ok) { "matches" } else { "differs" }),
            if yes(ok) { Rating::Ok } else { Rating::Warn },
        );
    }
    for (n, label) in [
        (
            "pwm_mismatches_total",
            "Pump signal mismatches since the start",
        ),
        (
            "pwm_errors_total",
            "Pump output write errors since the start",
        ),
    ] {
        if let Some(v) = take(n) {
            g.row(
                label,
                format!("{v:.0}"),
                if v > 0.0 { Rating::Warn } else { Rating::Ok },
            );
        }
    }
    // S1, the collector, on the HAT's own front end.
    if let Some(o) = take("s1_ohms") {
        g.row("S1 resistance", format!("{o:.1} Ω"), Rating::Info);
    }
    if let Some(v) = take("s1_vsat") {
        g.row("S1 front end saturation", format!("{v:.3} V"), Rating::Info);
    }
    if let Some(r) = take("s1_rejected_share") {
        // A few rejected windows are noise; many mean interference or a
        // bad contact.
        g.row(
            "S1 windows rejected",
            format!("{:.1} %", r * 100.0),
            if r < 0.1 { Rating::Ok } else { Rating::Warn },
        );
    }
    for (n, label) in [
        (
            "s1_failed_windows_total",
            "S1 failed windows since the start",
        ),
        (
            "s1_selftest_failures_total",
            "S1 self-test failures since the start",
        ),
    ] {
        if let Some(v) = take(n) {
            g.row(
                label,
                format!("{v:.0}"),
                if v > 0.0 { Rating::Warn } else { Rating::Ok },
            );
        }
    }
    // 1-Wire: one fault counter per sensor S2 … S10.
    for slot in 2..=10u8 {
        let name: &'static str = match slot {
            2 => "onewire_faults_s2_total",
            3 => "onewire_faults_s3_total",
            4 => "onewire_faults_s4_total",
            5 => "onewire_faults_s5_total",
            6 => "onewire_faults_s6_total",
            7 => "onewire_faults_s7_total",
            8 => "onewire_faults_s8_total",
            9 => "onewire_faults_s9_total",
            _ => "onewire_faults_s10_total",
        };
        if let Some(v) = take(name) {
            // CRC errors and missed conversions happen; the control
            // treats a single one as a fault second. Hundreds point at
            // a cable or a probe.
            g.row(
                format!("1-Wire faults S{slot} since the start"),
                format!("{v:.0}"),
                if v < 1.0 {
                    Rating::Ok
                } else if v < 100.0 {
                    Rating::Info
                } else {
                    Rating::Warn
                },
            );
        }
    }
    // Shadow mode: the BX's data through vbus2influx.
    if let Some(a) = take("vbus_data_age_seconds") {
        g.row(
            "vbus2influx data age",
            format!("{a:.0} s"),
            if a < 30.0 { Rating::Ok } else { Rating::Warn },
        );
    }
    if let Some(v) = take("vbus_unusable_seconds_total") {
        g.row(
            "Seconds without usable vbus2influx data",
            format!("{v:.0}"),
            Rating::Info,
        );
    }
    // Anything else, raw.
    for (n, v) in h {
        if !shown.contains(n) {
            g.row(*n, format!("{v}"), Rating::Info);
        }
    }
    g
}

/// The clock.
fn clock(i: &Inputs<'_>) -> Group {
    let mut g = Group::new("Clock");
    let (text, r) = match i.clock {
        crate::clock::Sync::Synced => ("synchronized (NTP)", Rating::Ok),
        crate::clock::Sync::Unsynced => ("NOT synchronized", Rating::Warn),
        crate::clock::Sync::Unknown => ("can't be read here", Rating::Info),
    };
    g.row("Kernel clock", text, r);
    g.row(
        "Metric samples",
        if i.clock_holding {
            "held until the clock is synchronized or confirmed (Settings → Clock)"
        } else {
            "sent with the clock's time"
        },
        if i.clock_holding {
            Rating::Warn
        } else {
            Rating::Ok
        },
    );
    g
}

/// The metrics push.
#[allow(clippy::cast_precision_loss)]
fn metrics(m: Option<&MetricsView>) -> Group {
    let mut g = Group::new("Metrics (VictoriaMetrics)");
    let Some((health, series)) = m else {
        g.row(
            "Push",
            "off (no address in Settings → Installation)",
            Rating::Info,
        );
        return g;
    };
    let Some(h) = health else {
        g.row("Push", "state unavailable", Rating::Warn);
        return g;
    };
    match h.failing_for {
        None => g.row("Push", "working", Rating::Ok),
        Some(d) => g.row(
            "Push",
            format!("failing for {}", human(d)),
            // A minute is a hiccup; an hour is the event (metricswatch).
            if d < Duration::from_secs(3600) {
                Rating::Warn
            } else {
                Rating::Bad
            },
        ),
    }
    g.row(
        "Waiting",
        format!(
            "{} samples{}",
            h.waiting,
            if h.held > 0 {
                format!(" ({} held for the clock)", h.held)
            } else {
                String::new()
            }
        ),
        Rating::Info,
    );
    let share = if h.max_bytes == 0 {
        0.0
    } else {
        h.bytes as f64 / h.max_bytes as f64
    };
    g.row(
        "Buffer",
        format!(
            "{:.1} of {:.0} MB ({:.0} %)",
            h.bytes as f64 / 1_048_576.0,
            h.max_bytes as f64 / 1_048_576.0,
            share * 100.0
        ),
        if share < 0.8 {
            Rating::Ok
        } else {
            Rating::Warn
        },
    );
    if let Some(s) = get(series, "metrics_sent_total") {
        g.row(
            "Sent since the start",
            format!("{s:.0} samples"),
            Rating::Info,
        );
    }
    g.row(
        "Dropped since the start",
        format!("{} samples", h.dropped),
        if h.dropped == 0 {
            Rating::Ok
        } else {
            Rating::Warn
        },
    );
    if let Some(e) = &h.last_error {
        g.row("Last error", e, Rating::Warn);
    }
    g
}

/// The MQTT publisher.
fn mqtt(s: Option<&crate::mqtt::Status>) -> Group {
    let mut g = Group::new("MQTT & Home Assistant");
    match s {
        None => g.row("Publishing", "not running (no web interface)", Rating::Info),
        Some(s) if !s.enabled => g.row(
            "Publishing",
            "off (Settings → MQTT & Home Assistant)",
            Rating::Info,
        ),
        Some(s) => {
            g.row("Broker", &s.broker, Rating::Info);
            match (&s.connected_since, &s.down) {
                (Some(t), _) => g.row(
                    "Connection",
                    format!("connected for {}", human(t.elapsed())),
                    Rating::Ok,
                ),
                (None, Some((why, since))) => g.row(
                    "Connection",
                    format!("down for {}: {why}", human(since.elapsed())),
                    Rating::Warn,
                ),
                (None, None) => g.row("Connection", "connecting", Rating::Info),
            }
            g.row(
                "Messages since the start",
                format!("{} published, {} dropped", s.published, s.dropped),
                if s.dropped == 0 {
                    Rating::Ok
                } else {
                    Rating::Warn
                },
            );
        }
    }
    g
}

/// The alarm mails.
fn mail(m: &costos_config::mail::Mail) -> Group {
    let mut g = Group::new("Alarm mails");
    if m.enabled {
        g.row(
            "Mails",
            format!(
                "on, via {}:{} to {} recipient{}",
                m.server,
                m.port,
                m.to.len(),
                if m.to.len() == 1 { "" } else { "s" }
            ),
            Rating::Ok,
        );
    } else {
        g.row("Mails", "off (Settings → Integrations)", Rating::Info);
    }
    g
}

/// The Pi and the process.
fn host(i: &Inputs<'_>) -> Group {
    let mut g = Group::new("Host");
    if let Some(c) = get(&i.host, "pi_cpu_celsius") {
        // The Pi 5 throttles from 85 °C; above 75 °C is worth a look at
        // the case and its airflow.
        g.row(
            "CPU temperature",
            format!("{c:.1} °C"),
            if c < 75.0 { Rating::Ok } else { Rating::Warn },
        );
    }
    if let Some(t) = get(&i.host, "pi_throttled") {
        let (text, r) = throttled_words(t);
        g.row("Power and throttling", text, r);
    }
    if let Some(l) = read("/proc/loadavg").as_deref().and_then(loadavg) {
        g.row("Load (1, 5, 15 min)", l, Rating::Info);
    }
    if let Some(up) = read("/proc/uptime").as_deref().and_then(uptime) {
        g.row("Host running for", human(up), Rating::Info);
    }
    if let Some(st) = read("/proc/self/status") {
        if let Some(kb) = status_kb(&st, "VmRSS:") {
            g.row(
                "Memory of CoSTOS",
                format!("{:.1} MB", kb as f64 / 1024.0),
                Rating::Info,
            );
        }
        if let Some(n) = status_kb(&st, "Threads:") {
            g.row("Threads", n.to_string(), Rating::Info);
        }
    }
    if let Ok(d) = std::fs::read_dir("/proc/self/fd") {
        g.row("Open files", d.count().to_string(), Rating::Info);
    }
    if let Some(free) = free_space(i.state_dir) {
        g.row(
            "Free space for the state directory",
            format!("{:.0} MB", free as f64 / 1_048_576.0),
            if free >= LOW_SPACE {
                Rating::Ok
            } else {
                Rating::Warn
            },
        );
    }
    g
}

/// A small file's text (`/proc`, `/sys`), or `None`.
fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The Pi firmware's throttled bits in words: now (bits 0–3) and since
/// the boot (bits 16–19).
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn throttled_words(v: f64) -> (String, Rating) {
    let bits = v.max(0.0) as u32;
    let names = [
        "under-voltage",
        "frequency capped",
        "throttled",
        "soft temperature limit",
    ];
    let list = |shift: u32| -> Vec<&str> {
        names
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                u32::try_from(*i)
                    .ok()
                    .and_then(|i| i.checked_add(shift))
                    .and_then(|b| 1u32.checked_shl(b))
                    .is_some_and(|m| bits & m != 0)
            })
            .map(|(_, n)| *n)
            .collect()
    };
    let (now, before) = (list(0), list(16));
    match (now.is_empty(), before.is_empty()) {
        (true, true) => ("fine".into(), Rating::Ok),
        (true, false) => (
            format!("fine now; since the boot: {}", before.join(", ")),
            Rating::Warn,
        ),
        (false, _) => (format!("NOW: {}", now.join(", ")), Rating::Bad),
    }
}

/// `/proc/loadavg`'s first three numbers.
#[must_use]
pub fn loadavg(text: &str) -> Option<String> {
    let v: Vec<&str> = text.split_whitespace().take(3).collect();
    (v.len() == 3 && v.iter().all(|x| x.parse::<f64>().is_ok())).then(|| v.join(", "))
}

/// `/proc/uptime`'s first number as a duration.
#[must_use]
pub fn uptime(text: &str) -> Option<Duration> {
    let s: f64 = text.split_whitespace().next()?.parse().ok()?;
    (s.is_finite() && s >= 0.0).then(|| Duration::from_secs_f64(s))
}

/// A number from `/proc/self/status` (`VmRSS:  12345 kB`, `Threads: 6`).
#[must_use]
pub fn status_kb(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Free bytes for an unprivileged writer on the file system of `dir`.
#[cfg(unix)]
#[allow(unsafe_code)]
fn free_space(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt as _;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` is a C struct of integers, for which all zeros is
    // valid. `c` is a live NUL-terminated string and `st` a live,
    // exclusively borrowed local for the whole call; the call only fills
    // `st` and keeps nothing.
    let (rc, st) = unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        let rc = libc::statvfs(c.as_ptr(), &raw mut st);
        (rc, st)
    };
    if rc != 0 {
        return None;
    }
    #[allow(clippy::useless_conversion)]
    u64::from(st.f_bavail).checked_mul(u64::from(st.f_frsize))
}

#[cfg(not(unix))]
fn free_space(_: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn find<'a>(g: &'a Group, name: &str) -> &'a costos_web::diagnostics::Row {
        g.rows
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("{name} missing in {g:?}"))
    }

    #[test]
    fn hardware_in_words_and_rated() {
        let h = vec![
            ("watchdog_selftest_ok", 1.0),
            ("watchdog_timeout_seconds", 1.62),
            ("watchdog_selftests_total", 3.0),
            ("watchdog_selftest_age_seconds", 3.0 * 86_400.0),
            ("pwm_trip", 0.0),
            ("heartbeat_beating", 1.0),
            ("onewire_faults_s3_total", 250.0),
            ("onewire_faults_s4_total", 0.0),
            ("s1_rejected_share", 0.02),
            ("something_new", 7.0),
        ];
        let g = hardware(&h);
        let r = find(&g, "Watchdog self-test");
        assert_eq!(
            (r.value.as_str(), r.rating),
            ("passed, timeout 1.62 s", Rating::Ok)
        );
        assert_eq!(
            find(&g, "Last watchdog test").rating,
            Rating::Warn,
            "3 days old"
        );
        assert_eq!(find(&g, "Pump output tripped").rating, Rating::Ok);
        assert_eq!(
            find(&g, "1-Wire faults S3 since the start").rating,
            Rating::Warn
        );
        assert_eq!(
            find(&g, "1-Wire faults S4 since the start").rating,
            Rating::Ok
        );
        assert_eq!(find(&g, "S1 windows rejected").value, "2.0 %");
        assert_eq!(find(&g, "something_new").value, "7", "unknown series raw");
        assert!(
            !g.rows.iter().any(|r| r.name == "watchdog_timeout_seconds"),
            "known series not repeated raw"
        );
        assert_eq!(g.worst(), Rating::Warn);

        let bad = hardware(&[("watchdog_selftest_ok", 0.0), ("pwm_trip", 1.0)]);
        assert_eq!(bad.worst(), Rating::Bad);
        assert!(hardware(&[]).rows.is_empty());
    }

    #[test]
    fn throttled_bits() {
        assert_eq!(throttled_words(0.0), ("fine".into(), Rating::Ok));
        let (t, r) = throttled_words(f64::from(0x5_0000u32));
        assert_eq!(r, Rating::Warn);
        assert_eq!(t, "fine now; since the boot: under-voltage, throttled");
        let (t, r) = throttled_words(f64::from(0x5_0005u32));
        assert_eq!(
            (t.as_str(), r),
            ("NOW: under-voltage, throttled", Rating::Bad)
        );
    }

    #[test]
    fn proc_texts() {
        assert_eq!(
            loadavg("0.15 0.10 0.05 1/123 4567\n").as_deref(),
            Some("0.15, 0.10, 0.05")
        );
        assert_eq!(loadavg("x"), None);
        assert_eq!(uptime("12345.67 54321.00\n").unwrap().as_secs(), 12345);
        assert_eq!(uptime("-1 0"), None);
        let st = "Name:\tcostosd\nVmRSS:\t   28672 kB\nThreads:\t6\n";
        assert_eq!(status_kb(st, "VmRSS:"), Some(28672));
        assert_eq!(status_kb(st, "Threads:"), Some(6));
        assert_eq!(status_kb(st, "VmSwap:"), None);
    }

    #[test]
    fn free_space_of_tmp() {
        assert!(free_space(&std::env::temp_dir()).is_some_and(|b| b > 0));
        assert!(free_space(Path::new("/no/such/dir")).is_none());
    }

    #[test]
    fn collect_simulator_like() {
        let mail = costos_config::mail::Mail::default();
        let d = collect(&Inputs {
            now: "2026-12-21 14:00:00".into(),
            started: Instant::now(),
            mode: "simulator".into(),
            settings: "revision 1",
            backend: "simulator day 1".into(),
            health: Vec::new(),
            lateness: None,
            clock: crate::clock::Sync::Synced,
            clock_holding: false,
            metrics: None,
            mqtt: Some(crate::mqtt::Status::default()),
            mail: &mail,
            host: Vec::new(),
            state_dir: &std::env::temp_dir(),
            in_docker: false,
        });
        let titles: Vec<&str> = d.groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "CoSTOS",
                "Watchdog and HAT",
                "Clock",
                "Metrics (VictoriaMetrics)",
                "MQTT & Home Assistant",
                "Alarm mails",
                "Host"
            ]
        );
        assert_eq!(d.groups[1].rows[0].value, "nothing to report here");
        assert!(find(&d.groups[0], "Version").value.starts_with(VERSION));
        assert_eq!(
            find(&d.groups[4], "Publishing").value,
            "off (Settings → MQTT & Home Assistant)"
        );
        assert_eq!(d.worst(), Rating::Ok);
    }
}
