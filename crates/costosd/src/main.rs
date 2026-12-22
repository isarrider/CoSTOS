//! `costosd`: the CoSTOS daemon (ARCHITECTURE 6.1, milestone 4).
//!
//! **What it does.** The program that runs on the Pi (or in its Docker
//! image), around the control loop:
//!
//! 1. Loads the settings from the revision store (`costos-config`) in the
//!    state directory. On a first start it saves the reference
//!    installation's settings as revision 1, with every backend: CoSTOS
//!    is set up for that installation first. (For other installations a
//!    first start should keep the outputs off and open a setup wizard,
//!    ARCHITECTURE 6.3 and 7.2; not built.) If the newest revision is
//!    damaged it falls back to the newest good one and says which it
//!    skipped. While running, a newer revision takes effect from the next
//!    control second on, without a restart ([`settings`]).
//! 2. Loads the counters (`counters.json`); a damaged file stops the
//!    start, so the yield statistics are never silently reset.
//! 3. Runs one control second after the other through
//!    [`costos_cycle::step`], the very function the simulation tests run,
//!    against a [`Backend`]: the HAT ([`hat`], the default: no options
//!    but `--state-dir`), the simulator (`--sim`, real time or
//!    accelerated), or for shadow mode the BX Plus's readings from
//!    vbus2influx (`--shadow URL`, [`vbus`]; with `--hat` beside the
//!    HAT's own sensors).
//! 4. Prints a status line every `--status-every` seconds and logs every
//!    change of the supervisor's interventions and of the alarms
//!    (ARCHITECTURE 6.4: every safety intervention is logged).
//! 5. Saves the counters every [`SAVE_EVERY`] and at the end, and the
//!    latched alarms with the pump inhibit (`alarms.json`) whenever they
//!    change, so a restart keeps them (milestone M2). On start it loads
//!    them back; an acknowledgement (the file `acknowledge-alarms`,
//!    written by Settings → Alarms) clears them.
//! 6. In shadow mode, compares every second's decision with the BX's
//!    ([`shadow`]): each difference is logged when it starts (with what
//!    CoSTOS's control was doing) and when it ends (with its length), and
//!    the agreement is reported with every status line and at midnight.
//!
//! **Stopping.** SIGTERM (`docker stop`, systemd) or SIGINT (Ctrl-C) ends
//! the loop after the current second; the counters are saved and the
//! summary printed as at a normal end. A second signal while saving does
//! nothing more: the save always completes.
//!
//! **No production options** (W4, ARCHITECTURE 1): everything an
//! installation needs is set on the web interface; the options left are
//! for bring-up and development (simulator, shadow mode, the watchdog
//! self-test). Recovery goes through files in the state directory
//! (`USAGE`). The hardware backend and the watchdog are in [`hat`];
//! outside systemd a hung loop ends the process ([`guard`]).
//!
//! ```text
//! costosd --state-dir /data                       # the HAT (the Docker image)
//! costosd --state-dir /tmp/costos --sim --day-of-year 196 --days 3 --speed 0
//! costosd --state-dir /data --shadow http://localhost:11110/
//! costosd --state-dir /data --hat --shadow http://localhost:11110/
//! ```

// First: its macros (log_err!, log_warn!, log_notice!) are used below.
#[macro_use]
mod log;
mod backend;
mod buffer;
mod clock;
mod derived;
mod diag;
mod draw;
mod guard;
mod hat;
mod host;
mod install;
mod mailer;
mod manual;
mod metrics;
mod metricswatch;
mod mqtt;
mod notify;
mod persist;
mod settings;
mod shadow;
mod vbus;
mod webview;

use costos_web::snapshot::EXTRA;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use costos_core::{Duty, Kelvin, Reading};
use costos_cycle::{CycleState, Readings};

use crate::backend::{Backend, Simulator};

/// How often the counters are saved, in control seconds.
pub const SAVE_EVERY: u64 = 600;

/// Command line options.
#[derive(Clone, Debug, PartialEq)]
struct Options {
    state_dir: PathBuf,
    day_of_year: u32,
    days: u32,
    speed: u32,
    status_every: u64,
    store: (f32, f32),
    /// Shadow mode: vbus2influx endpoint; `None` = simulator.
    vbus: Option<String>,
    vbus_map: vbus::SensorMap,
    vbus_extra: vbus::ExtraMap,
    vbus_stale: u64,
    /// Stop after this many control seconds (vbus: otherwise runs until
    /// stopped).
    seconds: Option<u64>,
    /// Tests only: the web interface's address instead of the settings'
    /// (the tests run in parallel in one process, so each takes a free
    /// port). Not an option: production has none (ARCHITECTURE 1).
    web_override: Option<std::net::SocketAddr>,
    /// The HAT backend: the real one by default, `--hat-sim` the
    /// simulated one; `None` with `--sim` or `--shadow URL` alone.
    hat: Option<hat::HatKind>,
    /// Run the watchdog self-test at the start (`--no-watchdog-test`).
    watchdog_test: bool,
}

const USAGE: &str = "\
usage: costosd --state-dir DIR [--sim [simulator options] | --shadow URL [--hat]] [options]

Without further options costosd runs the HAT on this Raspberry Pi, as
the Docker image does: S1 Pt1000, S2-S10 1-Wire, pump PWM, watchdog.
Everything else is set on the web interface (Settings): its address,
history, metrics, PWM frequency, which 1-Wire probe is which, the
control. The options below are for bring-up and development only.

  --state-dir DIR      settings revisions, counters, latched alarms, users
                       (created if missing; the Docker image sets /data)
  --no-watchdog-test   skip the watchdog self-test at the start (10-20 s)
                       and the nightly one
  --hat-sim            a simulated HAT instead of the real one (any machine)

shadow mode (the BX Plus controls, CoSTOS only decides):
  --shadow URL         the BX values from vbus2influx's endpoint, e.g.
                       http://localhost:11110/ (real time, nothing switched)
  --hat                with --shadow: the HAT's own sensors beside the BX
                       (S1 and the decision from the BX, the pump NOT
                       driven; before the changeover)
  --vbus-sensors LIST  vbus2influx temperature_NN for S1..S5, 0 = none
                       (default 1,2,3,4,5)
  --vbus-extra LIST    temperature_NN for S6..S8 (or S6..S10), measured
                       only and shown in the web interface, 0 = none
                       (default 6,7,8)
  --vbus-stale S       data older than S seconds counts as a sensor fault
                       (default 60)
  --seconds N          stop after N control seconds (default: run until
                       stopped)
  CoSTOS works in UTC (the anti-seize start and the night window are
  UTC times); how times are shown is a setting (Settings → Time
  display). The TZ environment variable is not used.

simulator (the reference installation on clear days, no hardware):
  --sim                the simulator instead of the HAT
  --day-of-year N      first simulated day, 1-365 (default 196, mid-July)
  --days N             simulated days to run (default 1)
  --speed N            1 = real time, 60 = a minute per second, 0 = as fast
                       as possible (default 0)
  --store B,T          store bottom/top at the start, °C (default 40,45)
  --status-every S     status line every S control seconds (default 900)

recovery (files in the state directory, no options):
  users.json           delete it and restart for a new setup code (lost
                       password)
  acknowledge-alarms   create it to acknowledge the latched alarms and the
                       pump inhibit (as Settings -> Alarms)
  clock-set            create it to confirm a clock set by hand (as
                       Settings -> Clock)
  A web address that can't be opened falls back to 0.0.0.0:8080, then to
  the ports 8081 to 8089 (the log says which).
";

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        state_dir: PathBuf::new(),
        day_of_year: 196,
        days: 1,
        speed: 0,
        status_every: 900,
        store: (40.0, 45.0),
        vbus: None,
        vbus_map: vbus::DEFAULT_MAP,
        vbus_extra: vbus::DEFAULT_EXTRA,
        vbus_stale: 60,
        seconds: None,
        web_override: None,
        hat: Some(hat::HatKind::Real),
        watchdog_test: true,
    };
    // Which backend: the HAT unless --sim, or --shadow without --hat.
    let (mut sim, mut hat_given, mut sim_option) = (false, false, None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--state-dir" => o.state_dir = PathBuf::from(value("--state-dir")?),
            "--sim" => sim = true,
            "--hat" => {
                o.hat = Some(hat::HatKind::Real);
                hat_given = true;
            }
            "--hat-sim" => {
                o.hat = Some(hat::HatKind::Sim);
                hat_given = true;
            }
            "--no-watchdog-test" => o.watchdog_test = false,
            "--day-of-year" => {
                sim_option = Some("--day-of-year");
                o.day_of_year = value("--day-of-year")?
                    .parse()
                    .map_err(|e| format!("--day-of-year: {e}"))?;
                if !(1..=365).contains(&o.day_of_year) {
                    return Err("--day-of-year: 1-365".into());
                }
            }
            "--days" => {
                sim_option = Some("--days");
                o.days = value("--days")?
                    .parse()
                    .map_err(|e| format!("--days: {e}"))?
            }
            "--speed" => {
                sim_option = Some("--speed");
                o.speed = value("--speed")?
                    .parse()
                    .map_err(|e| format!("--speed: {e}"))?
            }
            "--status-every" => {
                o.status_every = value("--status-every")?
                    .parse()
                    .map_err(|e| format!("--status-every: {e}"))?;
            }
            "--store" => {
                sim_option = Some("--store");
                let v = value("--store")?;
                let (b, t) = v.split_once(',').ok_or("--store: B,T")?;
                o.store = (
                    b.parse().map_err(|e| format!("--store: {e}"))?,
                    t.parse().map_err(|e| format!("--store: {e}"))?,
                );
            }
            "--shadow" => o.vbus = Some(shadow_url(&value("--shadow")?)?),
            "--vbus-sensors" => o.vbus_map = vbus::parse_map(&value("--vbus-sensors")?)?,
            "--vbus-extra" => o.vbus_extra = vbus::parse_extra_map(&value("--vbus-extra")?)?,
            "--vbus-stale" => {
                o.vbus_stale = value("--vbus-stale")?
                    .parse()
                    .map_err(|e| format!("--vbus-stale: {e}"))?;
            }
            "--seconds" => {
                o.seconds = Some(
                    value("--seconds")?
                        .parse()
                        .map_err(|e| format!("--seconds: {e}"))?,
                );
            }
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if o.state_dir.as_os_str().is_empty() {
        return Err("--state-dir is required".into());
    }
    if sim {
        if hat_given || o.vbus.is_some() {
            return Err("--sim runs the simulator: not with --hat, --hat-sim or --shadow".into());
        }
        o.hat = None;
    } else if let Some(name) = sim_option {
        return Err(format!("{name} is a simulator option: add --sim"));
    } else if o.vbus.is_some() && !hat_given {
        // --shadow alone: the BX's sensors only, no HAT.
        o.hat = None;
    }
    Ok(o)
}

/// Checks the `--shadow` URL: plain `http://` (vbus2influx serves no
/// TLS, and this build has no TLS client) with a host.
fn shadow_url(url: &str) -> Result<String, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("--shadow {url}: expected http://HOST:PORT/"))?;
    if rest.is_empty() || rest.starts_with('/') {
        return Err(format!("--shadow {url}: no host"));
    }
    Ok(url.to_owned())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A reading for the status line: `12.3` or the fault.
fn show(r: Reading) -> String {
    match r {
        Ok(c) => format!("{:5.1}", c.get()),
        Err(f) => format!("{f:?}"),
    }
}

fn show_opt(r: Option<Reading>) -> String {
    r.map_or_else(|| "  -  ".into(), show)
}

/// `HH:MM` of a time of day in seconds.
/// The display settings' zone (mails); checked when the revision was
/// accepted, so an unknown name can't get here (if it did: UTC).
fn display_zone(d: &costos_config::display::Display) -> jiff::tz::TimeZone {
    d.time_zone().unwrap_or(jiff::tz::TimeZone::UTC)
}

fn hm(seconds: u32) -> String {
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

fn status_line(day: u32, tod: u32, r: &Readings, out: &costos_cycle::CycleOutput) -> String {
    let dt = out
        .solar
        .delta_t
        .delta_t
        .map_or_else(|| "  -  ".into(), |k: Kelvin| format!("{:5.1}", k.get()));
    let c = out.counters;
    #[allow(clippy::cast_precision_loss)]
    let kwh = c.heat_wh as f64 / 1000.0;
    format!(
        "day {day} {}  S1 {} S2 {} S3 {} S4 {} S5 {}  ΔT {dt}  pump {:3} %  \
         {:?}  heat {kwh:.2} kWh, {} starts{}",
        hm(tod),
        show(r.collector),
        show(r.store_bottom),
        show_opt(r.store_top),
        show_opt(r.flow),
        show_opt(r.ret),
        out.duty.percent(),
        out.solar.speed,
        c.starts,
        if out.alarms.any_alarm() {
            format!("  ALARM {:?}", out.alarms)
        } else {
            String::new()
        },
    )
}

/// What CoSTOS's control was doing, for the log line of a shadow
/// difference: ΔT and its status, store maximum, speed, anti-seize, the
/// supervisor and the inhibit.
fn reason(out: &costos_cycle::CycleOutput) -> String {
    let dt = out
        .solar
        .delta_t
        .delta_t
        .map_or_else(|| "-".into(), |k: Kelvin| format!("{:.1} K", k.get()));
    format!(
        "ΔT {dt} {:?}, store max {:?}, speed {:?} {} %, anti-seize {:?}, supervisor {:?}{}",
        out.solar.delta_t.status,
        out.solar.store_max,
        out.solar.speed,
        out.duty.percent(),
        out.solar.anti_seize,
        out.interventions,
        if out.inhibit { ", INHIBITED" } else { "" }
    )
}

/// Adds an event to the web interface's log (`costos_web::events`), if
/// it runs.
fn event(
    web: Option<&costos_web::Web>,
    t_ms: u64,
    kind: costos_web::events::Kind,
    level: costos_web::events::Level,
    text: impl Into<String>,
) {
    if let Some(w) = web {
        w.event(i64::try_from(t_ms).unwrap_or(i64::MAX), kind, level, text);
    }
}

/// How `run` ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// Stopped (signal, `--seconds`, the simulated days) or a command
    /// finished: exit 0.
    Done,
    /// A new settings revision changes what is read only at the start:
    /// exit [`RESTART_EXIT`] so the restart policy starts it again.
    Restart,
}

/// Exit code of a restart for new installation settings (`EX_TEMPFAIL`
/// of sysexits.h: "try again"). Any exit restarts costosd under Docker's
/// `--restart unless-stopped` and systemd's `Restart=always`; the code
/// tells it apart from a crash (1) and the stall guard (70) in the logs.
const RESTART_EXIT: u8 = 75;

/// In the state directory while costosd runs; still there at a start means
/// the last run ended without a clean stop.
const RUNNING_FILE: &str = "running";

fn run(o: &Options) -> Result<Ended, String> {
    std::fs::create_dir_all(&o.state_dir).map_err(|e| format!("{}: {e}", o.state_dir.display()))?;
    let store = settings::open(&o.state_dir)?;
    let mut active = settings::load(&store, unix_now(), true)?;
    // How times are shown on the pages (the web side's formatter): from
    // the settings in use; a new revision updates it.
    costos_web::timefmt::set(&active.settings.display);
    // A newer revision (applied on the web interface) is used from the
    // next control second on, without a restart.
    let mut live = settings::Live::new(store, &active);
    // Addresses, recording, PWM and the 1-Wire map: the settings'
    // installation section (install.rs). Read once here; a revision that
    // changes them restarts costosd (in the loop below).
    let mut inst = install::resolve(&active.settings.installation, &o.state_dir)?;
    if let Some(a) = o.web_override {
        inst.web = a;
    }
    // Shadow mode counts what CoSTOS *would* have done with the BX's
    // readings (its own pump decision, no real flow behind it): kept in a
    // file of its own, so it never mixes with the real counters later.
    let counters_path = o.state_dir.join(if o.vbus.is_some() {
        "counters-shadow.json"
    } else {
        "counters.json"
    });
    let counters = persist::load(&counters_path)?;
    // The latched alarms, beside the counters and, like them, separate
    // for shadow mode.
    let alarms_path = o.state_dir.join(if o.vbus.is_some() {
        "alarms-shadow.json"
    } else {
        "alarms.json"
    });
    let saved_alarms = persist::load_alarms(&alarms_path)?;
    // Acknowledged (the file acknowledge-alarms, from the web interface or
    // created by hand) is taken by the loop in its first second.
    let latched = saved_alarms.latched();
    if latched.any() {
        log_warn!(
            "alarms: restored {saved_alarms:?}{}",
            if latched.inhibit {
                " - the pump stays inhibited until acknowledged (Settings -> Alarms)"
            } else {
                ""
            }
        );
    }
    eprintln!(
        "counters: {} Wh, {} starts, {} h pump",
        counters.heat_wh,
        counters.starts,
        counters.pump_seconds / 3600
    );

    // Real time (shadow, HAT) runs until stopped; the simulator its days.
    let real_time = o.vbus.is_some() || o.hat.is_some();
    // No time zone: CoSTOS works in UTC (time of day, "today", the
    // anti-seize start and the night window); the display settings only
    // say how times are shown (ARCHITECTURE 6.3, "Time"). TZ is ignored.
    let vbus = o.vbus.as_ref().map(|url| {
        eprintln!(
            "shadow mode: {url}, sensors {:?}, stale after {} s (times in UTC)",
            o.vbus_map, o.vbus_stale,
        );
        vbus::Vbus2Influx::new(
            url.clone(),
            o.vbus_map,
            o.vbus_extra,
            Duration::from_secs(o.vbus_stale),
        )
    });
    let mut backend: Box<dyn Backend> = match (o.hat, vbus) {
        (Some(kind), reference) => {
            let onewire = match kind {
                hat::HatKind::Real => hat::onewire_map(&inst.onewire),
                hat::HatKind::Sim => std::collections::BTreeMap::new(),
            };
            let drive = reference.is_none();
            Box::new(hat::Hat::start(
                &hat::HatOptions {
                    kind,
                    onewire,
                    pwm_hz: inst.pwm_hz,
                    drive,
                    watchdog_test: o.watchdog_test,
                },
                reference,
            )?)
        }
        (None, Some(v)) => Box::new(v),
        (None, None) => Box::new(Simulator::new(o.day_of_year, o.store, o.speed)),
    };
    let total = if real_time {
        o.seconds.unwrap_or(u64::MAX)
    } else {
        o.seconds
            .unwrap_or_else(|| u64::from(o.days).saturating_mul(86_400))
    };
    let mut state = CycleState::start(counters).with_latched(latched);
    // Hot-water draws from S9/S10 (SW14); thresholds to tune with data.
    let mut draws = draw::DrawDetector::new(draw::DrawConfig::default());
    // What has been said about the VictoriaMetrics push (metricswatch.rs).
    let mut metrics_watch = metricswatch::Watch::default();
    let mut last_latched = latched;
    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, Arc::clone(&stop)).map_err(|e| format!("signal: {e}"))?;
    }
    let mut last_interventions = costos_safety::Interventions::default();
    let mut last_alarms = costos_core::monitor::Alarms::default();
    let mut comparison = o.vbus.is_some().then(shadow::Comparison::default);
    // Unsent metric samples across a restart (metrics.rs).
    let queue_path = o.state_dir.join("metrics-queue.txt");
    // The web page's history across a clean restart (costos-web history),
    // and the newest restored second: a first sample older than it (the
    // clock behind the saved history, or the accelerated simulator's own
    // time line) clears the history, which is said once.
    let history_path = o.state_dir.join("history.bin");
    let mut restored_newest: Option<i64> = None;
    // Held samples (clock.rs) count from this boot; saved ones are valid
    // again only within it.
    let boot_id = clock::boot_id();
    let buffer_cfg = buffer::BufferConfig::new(inst.raw_hours, inst.buffer_mb);
    let metrics = inst.metrics.as_ref().map(|url| {
        eprintln!(
            "metrics: {url} (waiting samples: uncompressed {} h, then zstd blocks; at most {} MB)",
            inst.raw_hours, inst.buffer_mb
        );
        let m = metrics::Metrics::start(url, inst.token.clone(), buffer_cfg);
        // What the last run couldn't send goes first.
        match buffer::load(&queue_path, boot_id.as_deref()) {
            Ok((saved, lost)) => {
                if lost > 0 {
                    log_warn!(
                        "metrics: {lost} samples held for the clock before a reboot dropped: their time stamps counted from that boot and can't be placed in time"
                    );
                }
                let n = saved.samples();
                if n > 0 {
                    eprintln!(
                        "metrics: {n} samples from the last run queued first{}",
                        if saved.has_held() {
                            " (some still held for the clock)"
                        } else {
                            ""
                        }
                    );
                    m.restore(saved);
                }
            }
            Err(e) => log_warn!("metrics: {}: {e}", queue_path.display()),
        }
        m
    });
    // Metric samples wait for a synced clock (real time only: the
    // simulator stamps its own seconds).
    // Held samples wait in the metric buffer, as long as it takes (its
    // limit is the only one); `clock-set` in the state directory releases
    // them after setting the clock by hand.
    let (mut clock_gate, clock_how) = clock::ClockGate::new(
        clock::kernel,
        Some(o.state_dir.join(clock::CLOCK_SET_FILE)),
        inst.clock_wait && real_time && metrics.is_some(),
    );
    if let Some(m) = &metrics {
        if clock_gate.holding() {
            m.hold();
        } else if let Some(shift) = clock_gate.shift_now() {
            // Held samples saved earlier in this boot, and the clock is
            // set by now: they can go.
            m.release(shift);
        }
    }
    // Always said at a real-time start, with or without metrics: the one
    // check of the kernel's clock status that needs no D-Bus (DietPi has
    // none, so `timedatectl` fails there): `docker logs costos 2>&1 | grep
    // clock:`. With metrics it also says what that means for them.
    if real_time {
        let held = if metrics.is_none() {
            " (no metrics: nothing to hold)"
        } else {
            match clock_how {
                clock::Wait::Holding => {
                    ": holding the metric samples (stamped from the boot) until NTP has set it, then shifting them to real time"
                }
                clock::Wait::Synced => ": metrics go out at once",
                clock::Wait::NotWaiting => ": metrics go out at once (clock wait off)",
            }
        };
        match clock::kernel() {
            clock::Sync::Synced => eprintln!("clock: the kernel reports it synchronized{held}"),
            clock::Sync::Unsynced if clock_how == clock::Wait::Synced => eprintln!(
                "clock: the kernel reports it unsynchronized, but {} confirms it was set by hand{held}",
                clock::CLOCK_SET_FILE
            ),
            clock::Sync::Unsynced => eprintln!("clock: the kernel reports it unsynchronized{held}"),
            clock::Sync::Unknown => log_warn!(
                "clock: can't read the kernel's status (adjtimex){}",
                if metrics.is_some() && inst.clock_wait {
                    ": metrics go out at once, unchecked"
                } else {
                    ""
                }
            ),
        }
    }
    let sim_start_ms = metrics::now_ms();
    // Docker creates this file in every container: the clock hint in the
    // web interface then names the directory on the host too.
    let in_docker = std::path::Path::new("/.dockerenv").exists();
    let web = {
        let addr = inst.web;
        {
            // Users and sessions (costos_web::auth): `users.json` in the
            // state directory. Without users, a one-time setup code is
            // logged; the page /setup asks for it, so only someone who can
            // read this log can make the first user. Deleting users.json
            // and restarting is the way back from a lost password.
            let (auth, note) = costos_web::auth::Auth::open(&o.state_dir)
                .map_err(|e| format!("web: {}: {e}", o.state_dir.display()))?;
            if let Some(n) = note {
                log_warn!("web: {n}");
            }
            if let Some(code) = auth.setup_code() {
                log_notice!(
                    "web: no users yet: open /setup and make the first user with the setup code {code}"
                );
            }
            // The settings pages edit the same revision store as the
            // settings commands; this loop picks up what they apply at
            // its next second (settings::Live).
            let doc = costos_web::doc::Doc::open(&o.state_dir, settings::KEEP_REVISIONS)
                .map_err(|e| format!("web: settings: {e}"))?;
            let (auth, doc) = (std::sync::Arc::new(auth), std::sync::Arc::new(doc));
            let history_s = u64::from(inst.history_days).saturating_mul(86_400);
            let start =
                |a| costos_web::Web::start(a, history_s, Arc::clone(&auth), Arc::clone(&doc));
            // The web interface is the only way to change anything, so an
            // address that can't be opened (an IP this host no longer has,
            // a port taken) must not lock it out: 0.0.0.0:8080 instead,
            // then 8081 ... 8089, said loudly. The control runs on either
            // way.
            let w = install::open_web(addr, start, |a, e, next| match next {
                Some(n) => log_err!(
                    "web: {a}: {e}; trying {n} instead (correct it on Settings -> Installation)"
                ),
                None => log_err!("web: {a}: {e}; no web interface"),
            });
            // Where it really is, for `costos-bringup health`.
            let where_file = o
                .state_dir
                .join(costos_config::installation::WEB_ADDRESS_FILE);
            let noted = match &w {
                Some(w) => {
                    costos_config::atomic::write(&where_file, w.addr().to_string().as_bytes())
                }
                None => costos_config::atomic::remove(&where_file),
            };
            if let Err(e) = noted {
                log_warn!("web: {}: {e}", where_file.display());
            }
            match w {
                Some(w) => {
                    if inst.history_days > 0 {
                        // Measured (ARCHITECTURE 7.1): ≈ 0.6 B/s on vbus2influx
                        // data, ≈ 3.2 B/s with HAT-like noise on S1-S8; with all
                        // ten sensors noisy (the HAT's S1-S10) about 4 B/s,
                        // 0.35 MB a day (estimate: two more noisy columns).
                        eprintln!(
                            "history: {} days in memory, packed (about {:.1}-{:.1} MB when full)",
                            inst.history_days,
                            f64::from(inst.history_days) * 0.05,
                            f64::from(inst.history_days) * 0.35
                        );
                    }
                    // The history saved at the last clean stop. The file is removed
                    // once read: after a crash or a power cut (nothing saved) the
                    // history must start empty, not with an older one again.
                    if inst.history_days > 0 {
                        match std::fs::read(&history_path) {
                            Ok(bytes) => {
                                match w.restore_history(&bytes) {
                                    Ok((n, newest)) => {
                                        eprintln!(
                                            "history: {} from the last run restored",
                                            webview::human(Duration::from_secs(n as u64))
                                        );
                                        restored_newest = newest;
                                    }
                                    Err(e) => log_warn!(
                                        "history: {} not used ({e}); starting empty",
                                        history_path.display()
                                    ),
                                }
                                if let Err(e) = std::fs::remove_file(&history_path) {
                                    log_warn!("history: {}: {e}", history_path.display());
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Err(e) => log_warn!("history: {}: {e}", history_path.display()),
                        }
                    }
                    eprintln!("web: http://{}/", w.addr());
                    Some(w)
                }
                None => None,
            }
        }
    };
    // VBus channel numbers of S1..S5 for the series names: the shadow
    // mapping, or 1..5 for the simulator and the HAT (whose S1..S5 replace
    // the BX's inputs 1..5).
    let channels = if o.vbus.is_some() && o.hat.is_none() {
        o.vbus_map
    } else {
        vbus::DEFAULT_MAP
    };

    // systemd (Type=notify, WatchdogSec=): a no-op elsewhere.
    let mut notify = notify::Notify::from_env();
    // Outside systemd (Docker): exit on a hung loop so the restart
    // policy brings costosd back (guard.rs). Under systemd its own
    // watchdog does that.
    let guard = if notify.active() {
        eprintln!("systemd: ready and watchdog notifications on");
        None
    } else {
        Some(guard::Guard::start())
    };
    let started = std::time::Instant::now();
    // The event log: the start, and what it found latched. Real time
    // with the HAT and in shadow mode; the simulator's own time line
    // otherwise, as for the history.
    let t_start = if real_time {
        metrics::now_ms()
    } else {
        sim_start_ms
    };
    // Alarm mails (mailer.rs, ARCHITECTURE 6.7): a thread of their own
    // that takes the events as they are logged. Started before the first
    // event, so an unclean stop is mailed too.
    let mailer = web.as_ref().map(|w| {
        mailer::Mailer::start(
            active.settings.mail.clone(),
            w.subscribe(),
            w.latest(),
            o.state_dir.clone(),
            display_zone(&active.settings.display),
        )
    });
    // MQTT (mqtt.rs, ARCHITECTURE 6.8): a thread of its own that reads the
    // newest snapshot once a second; it connects to nothing until the
    // settings' mqtt.enabled is ticked (off by default).
    let mqtt = web.as_ref().map(|w| {
        mqtt::Mqtt::start(
            active.settings.mqtt.clone(),
            w.latest(),
            o.state_dir.clone(),
        )
    });
    // Settings → Diagnostics: collected every diag::EVERY in the loop.
    let mut diag_last: Option<std::time::Instant> = None;
    // Manual mode (manual.rs): automatic at every start.
    let mut manual = manual::Manual::default();
    // An unclean stop (power cut, crash, kill -9, the stall guard): the
    // marker of the last run is still there. Created now, removed at the
    // end of a clean stop.
    let running_marker = o.state_dir.join(RUNNING_FILE);
    let unclean = running_marker.exists();
    if let Err(e) = std::fs::write(&running_marker, b"") {
        log_warn!("{}: {e}", running_marker.display());
    }
    if unclean {
        log_warn!("the last run didn't stop cleanly (power cut, crash, kill or the stall guard)");
    }
    {
        use costos_web::events::{Kind, Level};
        let t = t_start;
        let what = match (o.hat, &o.vbus) {
            (Some(hat::HatKind::Real), None) => "the HAT, driving the pump".to_owned(),
            (Some(hat::HatKind::Sim), None) => "a simulated HAT".to_owned(),
            (Some(_), Some(url)) => format!("the HAT beside the BX ({url})"),
            (None, Some(url)) => format!("shadow mode, the BX's sensors ({url})"),
            (None, None) => "the simulator".to_owned(),
        };
        event(
            web.as_ref(),
            t,
            Kind::System,
            Level::Info,
            format!("CoSTOS started: {what}, {}", active.label),
        );
        if unclean {
            event(
                web.as_ref(),
                t,
                Kind::System,
                Level::Warning,
                "CoSTOS started after an unclean stop (power cut, crash, kill or the stall guard): \
                 the counters may have lost up to 10 minutes",
            );
        }
        if latched.any() {
            event(
                web.as_ref(),
                t,
                Kind::Alarm,
                Level::Alarm,
                format!(
                    "Latched alarms restored{}",
                    if latched.inhibit {
                        ": the pump stays inhibited until acknowledged"
                    } else {
                        ""
                    }
                ),
            );
        }
    }
    let mut last_ts = t_start;
    // Set when a new revision needs a restart (below).
    let mut restart_requested = false;
    for i in 0..total {
        if stop.load(Ordering::Relaxed) {
            if let Some(g) = &guard {
                g.disarm();
            }
            notify.stopping();
            eprintln!("stop requested: saving counters");
            break;
        }
        let tick = backend.tick();
        let cycle_start = std::time::Instant::now();
        // This second's time stamp for the metrics and the history. Shadow
        // mode runs in real time: the wall clock. The simulator may run
        // accelerated: its own seconds from the start, so a simulated day
        // lands as a day in VictoriaMetrics and in the history.
        let ts = if real_time {
            metrics::now_ms()
        } else {
            sim_start_ms.saturating_add(tick.now.get().saturating_mul(1000))
        };
        last_ts = ts;
        let raw = backend.read();
        // A new settings revision takes effect at this cycle boundary,
        // never within a cycle.
        if let Some(new) = live.poll(&active) {
            // Control settings and the probes' offsets apply from this
            // second on. What is read only at the start (addresses,
            // buffers, PWM, the 1-Wire map) needs a restart, which
            // costosd does itself: it finishes this second, saves
            // counters, alarms, history and metrics as at any stop, and
            // exits with RESTART_EXIT; Docker's --restart unless-stopped
            // or systemd's Restart=always start it again with the new
            // values (install.rs).
            let restart =
                costos_config::installation::restart_changes(&active.settings, &new.settings);
            if !restart.is_empty() && !restart_requested {
                let what: Vec<String> = restart.iter().map(ToString::to_string).collect();
                log_notice!(
                    "settings: revision {} changes what applies only at a start ({}): restarting",
                    new.revision,
                    what.join(", ")
                );
                restart_requested = true;
                stop.store(true, Ordering::Relaxed);
                event(
                    web.as_ref(),
                    ts,
                    costos_web::events::Kind::Settings,
                    costos_web::events::Level::Info,
                    format!(
                        "Revision {} changes what applies only at a start ({}): CoSTOS restarts (the pump is off for about half a minute)",
                        new.revision,
                        what.join(", ")
                    ),
                );
            }
            if let Some(m) = &mailer
                && new.settings.mail != active.settings.mail
            {
                m.configure(new.settings.mail.clone());
            }
            // How times are shown: on the pages from the next request on,
            // in the mails from the next one.
            if new.settings.display != active.settings.display {
                costos_web::timefmt::set(&new.settings.display);
                if let Some(m) = &mailer {
                    m.set_zone(display_zone(&new.settings.display));
                }
            }
            if let Some(m) = &mqtt
                && new.settings.mqtt != active.settings.mqtt
            {
                m.configure(new.settings.mqtt.clone());
            }
            active = new;
        }
        // Alarms acknowledged on the web interface (W3): a request file
        // in the state directory, taken once. Acknowledged before the
        // step, so this very second runs without the inhibit; the changed
        // latched state is saved below like any other change.
        if let Some(who) = costos_web::doc::take_acknowledge(&o.state_dir) {
            if state.latched().any() {
                log_notice!(
                    "alarms: acknowledged by {who} on the web interface: cleared {:?}",
                    state.latched()
                );
                state = state.acknowledge();
                event(
                    web.as_ref(),
                    ts,
                    costos_web::events::Kind::Alarm,
                    costos_web::events::Level::Info,
                    format!("Alarms acknowledged by {who}"),
                );
            } else {
                eprintln!("alarms: {who} acknowledged, but nothing was latched");
            }
        }
        // Manual mode (manual.rs, Settings → Manual mode): a request from
        // the web page, taken before the step so this very second has it;
        // then the end of its time. Only where CoSTOS drives the pump
        // (not next to the BX: --shadow).
        {
            let mono = std::time::Instant::now();
            let now_ms = jiff::Timestamp::now().as_millisecond();
            let taken = costos_web::doc::take_manual(&o.state_dir)
                .and_then(|r| manual.take(r, mono, now_ms, o.vbus.is_none()));
            for (level, text) in taken.into_iter().chain(manual.tick(mono)) {
                log_notice!("manual: {text}");
                event(
                    web.as_ref(),
                    ts,
                    costos_web::events::Kind::Pump,
                    level,
                    text,
                );
            }
        }
        // Counters from a restored backup (Settings → Backup): this
        // mode's go into the running state and are saved at once; the
        // other mode's file is written as it is.
        if let Some(r) = costos_web::doc::take_counters(&o.state_dir) {
            let shadow_mode = o.vbus.is_some();
            let (mine, other, other_path) = match r {
                Ok(c) if shadow_mode => (c.shadow, c.normal, o.state_dir.join("counters.json")),
                Ok(c) => (c.normal, c.shadow, o.state_dir.join("counters-shadow.json")),
                Err(e) => {
                    log_warn!("counters: restore request not used: {e}");
                    (None, None, std::path::PathBuf::new())
                }
            };
            if let Some(v) = mine {
                match persist::counters_from(&v) {
                    Ok(c) => {
                        state = state.with_counters(c);
                        persist::save(&counters_path, c).map_err(|e| format!("counters: {e}"))?;
                        log_notice!(
                            "counters: restored from a backup: {} Wh, {} starts, {} h pump",
                            c.heat_wh,
                            c.starts,
                            c.pump_seconds / 3600
                        );
                        event(
                            web.as_ref(),
                            ts,
                            costos_web::events::Kind::System,
                            costos_web::events::Level::Info,
                            format!(
                                "Counters restored from a backup: {:.1} kWh, {} starts, {} h pump",
                                c.heat_wh as f64 / 1000.0,
                                c.starts,
                                c.pump_seconds / 3600
                            ),
                        );
                    }
                    Err(e) => log_warn!("counters: {e}"),
                }
            }
            if let Some(v) = other {
                match persist::counters_from(&v) {
                    Ok(c) => {
                        if let Err(e) = persist::save(&other_path, c) {
                            log_warn!("counters: {}: {e}", other_path.display());
                        }
                    }
                    Err(e) => log_warn!("counters: {e}"),
                }
            }
        }
        let config = &active.config;
        // A tripped HAT (hat.rs) holds the output off: the control asks
        // for 0 % too, so page, metrics and counters match the pump.
        let state_in = state
            .with_output_off(backend.output_off())
            .with_manual(manual.duty())
            // Shadow mode: the BX drives the pump. The function checks and
            // the heat counter follow what it really does (costos-cycle);
            // without its state nothing is known to run.
            .with_actual(o.vbus.is_some().then(|| {
                backend
                    .reference()
                    .filter(|r| r.pump_on)
                    .map_or(Duty::OFF, |r| Duty::clamped(r.speed_percent))
            }));
        let (next, out) = costos_cycle::step(config, state_in, tick.now, tick.time_of_day, &raw);
        state = next;
        backend.apply(out.duty);

        let tod = tick.time_of_day.get();
        // S6..S10 with their probes' offsets (S2..S5 get theirs in the
        // control); used for the draws, the web page and the metrics.
        let extra_now = install::extra_with_offsets(backend.extra(), &active.settings.installation);
        // Hot-water draws from S9/S10 (extra slots 3 and 4), measured only.
        let valid = |r: Option<costos_core::Reading>| r.and_then(Result::ok).map(|c| c.get());
        if let Some(d) = draws.observe(
            tick.date,
            tod,
            valid(extra_now.get(3).copied().flatten()),
            valid(extra_now.get(4).copied().flatten()),
        ) {
            eprintln!(
                "day {} {}  hot water drawn from {} for about {:.1} min (cold {}, hot {})",
                tick.day,
                hm(tod),
                hm(d.start_tod),
                f64::from(d.seconds) / 60.0,
                d.s9_min
                    .map_or_else(|| "-".into(), |c| format!("{c:.1} °C")),
                d.s10_max
                    .map_or_else(|| "-".into(), |c| format!("{c:.1} °C")),
            );
        }
        if let Some(w) = &web {
            let mode = match (o.hat, &o.vbus) {
                (Some(kind), _) => costos_web::snapshot::Mode::Hat {
                    drive: o.vbus.is_none(),
                    sim: kind == hat::HatKind::Sim,
                },
                (None, Some(url)) => costos_web::snapshot::Mode::Shadow { url: url.clone() },
                (None, None) => costos_web::snapshot::Mode::Simulator { day: tick.day },
            };
            // The mode in words, for the Diagnostics page.
            let mode_words = match &mode {
                costos_web::snapshot::Mode::Hat { drive, sim } => format!(
                    "{}{}",
                    if *drive {
                        "HAT, driving the pump"
                    } else {
                        "HAT, watching only (shadow)"
                    },
                    if *sim { ", simulated HAT" } else { "" }
                ),
                costos_web::snapshot::Mode::Shadow { url } => {
                    format!("shadow mode next to the BX ({url})")
                }
                costos_web::snapshot::Mode::Simulator { day } => format!("simulator, day {day}"),
            };
            if let Some(newest) = restored_newest.take()
                && i64::try_from(ts).unwrap_or(i64::MAX) < newest
            {
                log_warn!(
                    "history: the restored history is newer than this second's time stamp \
                     (the clock is behind it, or the simulator's own time line); it starts \
                     empty"
                );
            }
            w.publish(
                webview::snapshot(
                    &out,
                    webview::Context {
                        t_ms: i64::try_from(ts).unwrap_or(i64::MAX),
                        mode,
                        store_max: config.solar.store_max.max,
                        settings: &active.label,
                        metrics: metrics.as_ref().map(metrics::Metrics::status),
                        shadow: comparison.as_ref().map(|c| (backend.reference(), &c.day)),
                        extra: extra_now,
                        store_kwh: derived::store(&out, &active.settings.store).map(|(_, k)| k),
                        upper_coil_dt: derived::upper_coil_delta_t(&extra_now),
                        hot_water: draws.today().map(|(n, min)| (draws.active(), n, min)),
                        // The hardware's first (watchdog: the pump's only
                        // hardware stop), then clock and metrics.
                        problems: backend
                            .problems()
                            .into_iter()
                            .chain(webview::problems(
                                clock_gate.held_for(),
                                clock_gate.manual_file().map(std::path::PathBuf::as_path),
                                in_docker,
                                metrics.as_ref().and_then(metrics::Metrics::health).as_ref(),
                            ))
                            .collect(),
                        probes: backend.probes(),
                        latched: state.latched().any(),
                        clock_waiting: clock_gate.holding(),
                        store: &active.settings.store,
                        manual: manual.view(std::time::Instant::now()),
                    },
                ),
                i64::try_from(ts).unwrap_or(i64::MAX),
            );
            // Diagnostics: reads of what exists, well under a millisecond
            // (diag.rs); every few seconds is plenty for a page.
            if diag_last.is_none_or(|t| t.elapsed() >= diag::EVERY) {
                diag_last = Some(std::time::Instant::now());
                w.set_diagnostics(diag::collect(&diag::Inputs {
                    now_ms: jiff::Timestamp::now().as_millisecond(),
                    started,
                    mode: mode_words,
                    settings: &active.label,
                    backend: backend.status(),
                    health: backend.health(),
                    lateness: backend.lateness(),
                    clock: clock::kernel(),
                    clock_holding: clock_gate.holding(),
                    metrics: metrics.as_ref().map(|m| (m.health(), m.series())),
                    mqtt: mqtt.as_ref().map(mqtt::Mqtt::status),
                    mail: &active.settings.mail,
                    host: host::series(),
                    state_dir: &o.state_dir,
                    in_docker,
                }));
            }
        }
        if let Some(m) = &metrics {
            // The clock gate first: a release shifts the held samples,
            // and this second's stamp is real time again (clock.rs).
            if let Some(shift) = clock_gate.poll() {
                m.release(shift);
            }
            match clock_gate.take_event() {
                Some(clock::Event::Synced { shift_ms, by_hand }) => {
                    let how = if by_hand {
                        "set by hand (clock-set)"
                    } else {
                        "synchronized"
                    };
                    eprintln!(
                        "clock: {how}: the held metric samples move by {} s to real time and are sent",
                        shift_ms / 1000
                    );
                    event(
                        web.as_ref(),
                        ts,
                        costos_web::events::Kind::System,
                        costos_web::events::Level::Info,
                        format!("Clock {how}: the held metric samples are sent"),
                    );
                }
                Some(clock::Event::StillWaiting(d)) => log_warn!(
                    "clock: still unsynchronized after {} min, samples are held; is an NTP daemon (chrony, systemd-timesyncd) running and reaching a server? Or set it by hand and create {} (bring-up 6.1)",
                    d.as_secs() / 60,
                    o.state_dir.join(clock::CLOCK_SET_FILE).display()
                ),
                None => {}
            }
            // The push's health as events (and so as mails): unreachable
            // for an hour, the buffer filling, samples dropped
            // (metricswatch.rs). Also in the journal, at the event's
            // priority.
            if let Some(h) = m.health() {
                for (level, text) in metrics_watch.update(&h) {
                    match level {
                        costos_web::events::Level::Alarm => log_err!("metrics: {text}"),
                        costos_web::events::Level::Warning => log_warn!("metrics: {text}"),
                        costos_web::events::Level::Info => log_notice!("metrics: {text}"),
                    }
                    event(
                        web.as_ref(),
                        ts,
                        costos_web::events::Kind::System,
                        level,
                        text,
                    );
                }
            }
            let metrics_ts = clock_gate.stamp(ts);
            let class = comparison
                .is_some()
                .then(|| shadow::Class::of(out.duty.percent() > 0, backend.reference()));
            // Metric numbers of S6..S10: the HAT's own (06..10), the
            // shadow mapping, or none (the simulator has no S6..S10).
            let numbers = if o.hat.is_some() {
                vbus::HAT_EXTRA
            } else if o.vbus.is_some() {
                o.vbus_extra
            } else {
                [0; EXTRA]
            };
            let readings = extra_now;
            let extra: [(Option<Reading>, u8); EXTRA] = std::array::from_fn(|i| {
                (
                    readings.get(i).copied().flatten(),
                    numbers.get(i).copied().unwrap_or(0),
                )
            });
            let sample = metrics::sample(
                &out,
                channels,
                extra,
                backend.passthrough(),
                &{
                    let mut d = derived::series(
                        &out,
                        &active.settings.store,
                        &extra_now,
                        config,
                        active.revision,
                    );
                    if let Some(cmp) = &comparison {
                        d.extend(cmp.day.series());
                    }
                    // Speed control internals, for tuning.
                    d.push(("speed_level_percent", f64::from(state.speed_level())));
                    d.extend(draws.series());
                    // Manual mode: active 0/1 and its duty (-1 automatic).
                    d.extend(manual.series());
                    // Health: of the daemon, the source and the push.
                    d.push(("uptime_seconds", started.elapsed().as_secs_f64()));
                    d.push(("cycle_ms", cycle_start.elapsed().as_secs_f64() * 1000.0));
                    if let Some(late) = backend.lateness() {
                        d.push(("tick_late_ms", late.as_secs_f64() * 1000.0));
                    }
                    d.extend(backend.health());
                    // Health of the Pi itself (left out where /sys lacks it).
                    d.extend(host::series());
                    d.extend(m.series());
                    d.push(("clock_holding", f64::from(u8::from(clock_gate.holding()))));
                    d
                },
                class,
                metrics_ts,
            );
            m.push(sample);
        }
        if let Some(cmp) = comparison.as_mut() {
            let events = cmp.observe(
                tick.now,
                tick.date,
                out.duty.percent(),
                backend.reference(),
                || reason(&out),
            );
            for e in events {
                match e {
                    shadow::Event::Started { class, reason } => {
                        eprintln!(
                            "day {} {}  shadow: {class:?} starts; CoSTOS: {reason}",
                            tick.day,
                            hm(tod)
                        );
                        event(
                            web.as_ref(),
                            ts,
                            costos_web::events::Kind::Shadow,
                            costos_web::events::Level::Info,
                            format!("Differs from the BX: {class:?}; CoSTOS: {reason}"),
                        );
                    }
                    shadow::Event::Ended { class, seconds } => {
                        eprintln!(
                            "day {} {}  shadow: {class:?} ends after {} min {} s",
                            tick.day,
                            hm(tod),
                            seconds / 60,
                            seconds % 60
                        );
                        event(
                            web.as_ref(),
                            ts,
                            costos_web::events::Kind::Shadow,
                            costos_web::events::Level::Info,
                            format!(
                                "{class:?} ended after {} min {} s",
                                seconds / 60,
                                seconds % 60
                            ),
                        );
                    }
                    shadow::Event::Day(t) => println!("shadow, day before: {}", t.summary()),
                }
            }
        }
        if out.interventions != last_interventions {
            log_notice!(
                "day {} {}  supervisor: {:?}",
                tick.day,
                hm(tod),
                out.interventions
            );
            last_interventions = out.interventions;
        }
        // Saved at once when it changes (rare), not on the counter
        // schedule: a power cut right after the inhibit must not lose it.
        let now_latched = state.latched();
        if now_latched != last_latched {
            persist::save_alarms(
                &alarms_path,
                persist::SavedAlarms::new(now_latched, metrics::now_ms() / 1000),
            )
            .map_err(|e| format!("alarms: {e}"))?;
            last_latched = now_latched;
        }
        if out.alarms != last_alarms {
            log_warn!("day {} {}  alarms: {:?}", tick.day, hm(tod), out.alarms);
            last_alarms = out.alarms;
        }
        if i.checked_rem(o.status_every) == Some(0) {
            // In shadow mode also what the BX itself did this second.
            let bx = backend.reference().map_or_else(String::new, |r| {
                format!(
                    "  BX: pump {} {:3} %",
                    if r.pump_on { "on " } else { "off" },
                    r.speed_percent
                )
            });
            println!(
                "{}{bx}  | {}",
                status_line(tick.day, tod, &out.readings, &out),
                backend.status()
            );
            if let Some(cmp) = &comparison {
                println!("shadow, today: {}", cmp.day.summary());
            }
            if let Some(m) = &metrics {
                println!("{}", m.status());
            }
        }
        // The first second ran: systemd may consider the daemon started.
        // Then every second feeds its watchdog (rate-limited inside).
        if i == 0 {
            notify.ready();
        }
        notify.alive(|| status_line(tick.day, tod, &out.readings, &out));
        if let Some(g) = &guard {
            g.beat();
        }
        if i % SAVE_EVERY == SAVE_EVERY - 1 {
            persist::save(&counters_path, state.counters())
                .map_err(|e| format!("counters: {e}"))?;
        }
    }
    // Whatever ended the loop (a stop, a restart for new settings, the end
    // of --days or --seconds): saving below may take seconds, which is no
    // hang. Before, only a SIGTERM disarmed the guard, so a long save at
    // the end of a simulator run was cut off with 70 (soak test).
    if let Some(g) = &guard {
        g.disarm();
    }
    persist::save(&counters_path, state.counters()).map_err(|e| format!("counters: {e}"))?;
    event(
        web.as_ref(),
        last_ts,
        costos_web::events::Kind::System,
        costos_web::events::Level::Info,
        if restart_requested {
            "CoSTOS stopped for new installation settings; it starts again by itself"
        } else {
            "CoSTOS stopped"
        },
    );
    // The web page's history for the next start (a clean stop only: a
    // crash or a power cut starts empty). At most about 11 MB for 31 days
    // of HAT data, one write.
    if let Some(w) = &web {
        let (n, _) = w.history_len();
        if n > 0 {
            let bytes = w.history_bytes();
            match persist::write_atomic_bytes(&history_path, &bytes) {
                Ok(()) => eprintln!(
                    "history: {} saved for the next start ({:.1} MB)",
                    webview::human(Duration::from_secs(n as u64)),
                    f64::from(u32::try_from(bytes.len()).unwrap_or(u32::MAX)) / 1_048_576.0
                ),
                Err(e) => log_warn!("history: not saved: {e}"),
            }
        }
    }
    if let Some(cmp) = &comparison {
        println!("shadow, whole run: {}", cmp.total.summary());
    }
    if let Some(m) = metrics {
        // One last send of what is waiting, then the sender ends; the
        // rest goes to disk and is sent first after the next start.
        let unsent = m.stop();
        let n = unsent.samples();
        match buffer::save(&queue_path, &unsent, boot_id.as_deref()) {
            Ok(()) if n > 0 => eprintln!(
                "metrics: {n} unsent samples saved for the next start{}",
                if unsent.has_held() {
                    " (those held for the clock only count if it comes before a reboot)"
                } else {
                    ""
                }
            ),
            Ok(()) => {}
            Err(e) => log_warn!("metrics: {n} unsent samples lost: {e}"),
        }
    }
    let c = state.counters();
    println!(
        "end: heat {} Wh, pump {} Wh, {} starts, {} h pump | {}",
        c.heat_wh,
        c.pump_wh,
        c.starts,
        c.pump_seconds / 3600,
        backend.status()
    );
    if let Some(m) = mailer {
        m.stop();
    }
    // "offline" to the broker, then disconnect (about a second at most).
    if let Some(m) = mqtt {
        m.stop();
    }
    // A clean stop: the next start won't report an unclean one.
    if let Err(e) = std::fs::remove_file(&running_marker) {
        log_warn!("{}: {e}", running_marker.display());
    }
    if restart_requested {
        eprintln!("restart: exiting with {RESTART_EXIT}; the restart policy starts costosd again");
        return Ok(Ended::Restart);
    }
    Ok(Ended::Done)
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)) {
        Ok(o) => match run(&o) {
            Ok(Ended::Done) => ExitCode::SUCCESS,
            Ok(Ended::Restart) => ExitCode::from(RESTART_EXIT),
            Err(e) => {
                log_err!("costosd: {e}");
                ExitCode::FAILURE
            }
        },
        Err(e) => {
            if !e.is_empty() {
                eprintln!("costosd: {e}\n");
            }
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    /// The simulator for these tests: `--sim` with the given options,
    /// the web interface on a free port.
    fn sim(dir: &std::path::Path, more: &str) -> Options {
        let mut o = parse_args(args(&format!(
            "--state-dir {} --sim --status-every 0 {more}",
            dir.display()
        )))
        .unwrap();
        o.web_override = Some("127.0.0.1:0".parse().unwrap());
        o
    }

    #[test]
    fn options() {
        // Nothing but the state directory: the HAT (ARCHITECTURE 1).
        let o = parse_args(args("--state-dir x")).unwrap();
        assert_eq!(o.hat, Some(hat::HatKind::Real));
        assert!(o.watchdog_test && o.vbus.is_none());
        assert!(parse_args(args("--days 3")).is_err(), "no state directory");
        // The simulator, with its options; those need --sim.
        let o = parse_args(args("--state-dir /tmp/x --sim --days 3 --store 50,60")).unwrap();
        assert_eq!((o.hat, o.days), (None, 3));
        assert!((o.store.1 - 60.0).abs() < 1e-6);
        let e = parse_args(args("--state-dir x --days 3")).unwrap_err();
        assert!(e.contains("--sim"), "{e}");
        assert!(parse_args(args("--state-dir x --sim --day-of-year 400")).is_err());
        assert!(parse_args(args("--state-dir x --sim --hat-sim")).is_err());
        assert!(parse_args(args("--state-dir x --sim --shadow http://h:1/")).is_err());
        assert!(parse_args(args("--state-dir x --bogus")).is_err());
        // Shadow mode: the BX alone, or beside the HAT with --hat.
        let o = parse_args(args("--state-dir x --shadow http://192.168.1.20:11110/")).unwrap();
        assert_eq!(o.vbus.as_deref(), Some("http://192.168.1.20:11110/"));
        assert_eq!(o.hat, None);
        let o = parse_args(args("--state-dir x --hat --shadow http://h:1/")).unwrap();
        assert_eq!(o.hat, Some(hat::HatKind::Real));
        assert!(parse_args(args("--state-dir x --shadow")).is_err());
        assert!(parse_args(args("--state-dir x --shadow https://x/")).is_err());
        assert!(parse_args(args("--state-dir x --shadow 192.168.1.20")).is_err());
        assert!(parse_args(args("--state-dir x --shadow http://")).is_err());
        let o = parse_args(args("--state-dir x --hat-sim --no-watchdog-test")).unwrap();
        assert_eq!(o.hat, Some(hat::HatKind::Sim));
        assert!(!o.watchdog_test);
        // The production options are gone (W4): set on the web interface.
        for gone in [
            "--web 0.0.0.0:8080",
            "--history 7",
            "--metrics http://vm:8428",
            "--metrics-token t",
            "--metrics-raw-hours 1",
            "--metrics-buffer-mb 64",
            "--no-clock-wait",
            "--pwm-hz 500",
            "--onewire S2=28-0123456789ab",
            "--acknowledge-alarms",
            "--list-settings",
            "--import-settings f",
            "--restore-settings 1",
        ] {
            assert!(
                parse_args(args(&format!("--state-dir x {gone}"))).is_err(),
                "{gone}"
            );
        }
    }

    /// A whole simulated summer day through the daemon: settings saved on
    /// the first start, heat counted, counters persisted and continued by a
    /// second run.
    #[test]
    fn first_start_and_continue() {
        let dir = std::env::temp_dir().join(format!("costosd-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let o = sim(&dir, "");
        run(&o).unwrap();
        let first = persist::load(&dir.join("counters.json")).unwrap();
        assert!(first.heat_wh > 5_000, "{first:?}");
        assert!(dir.join("settings/rev-000001.json").exists());

        run(&o).unwrap();
        let second = persist::load(&dir.join("counters.json")).unwrap();
        assert!(second.heat_wh > first.heat_wh);
        assert!(second.starts > first.starts);
        // Still only the one revision: the second start used it.
        assert!(!dir.join("settings/rev-000002.json").exists());
        // The event log (costos_web::events): the starts, the pump going
        // on and off on the simulated days, the stops; kept in the file.
        let log = std::fs::read_to_string(dir.join(costos_web::events::FILE)).unwrap();
        assert_eq!(
            log.matches("CoSTOS started: the simulator").count(),
            2,
            "{log}"
        );
        assert!(
            log.contains("Pump on at") && log.contains("Pump off ("),
            "{log}"
        );
        assert_eq!(log.matches("\"CoSTOS stopped\"").count(), 2, "{log}");
        // A clean stop removes the marker; one left behind (a power cut)
        // is reported at the next start.
        assert!(!dir.join(RUNNING_FILE).exists());
        assert!(!log.contains("unclean"));
        std::fs::write(dir.join(RUNNING_FILE), b"").unwrap();
        run(&o).unwrap();
        let log = std::fs::read_to_string(dir.join(costos_web::events::FILE)).unwrap();
        assert!(log.contains("after an unclean stop"), "{log}");
    }

    /// A revision that changes what is read only at the start makes the
    /// running daemon stop cleanly and ask for a restart; one that only
    /// changes control settings doesn't (ARCHITECTURE 10.2 W2).
    #[test]
    fn new_installation_settings_restart_the_daemon() {
        let dir = std::env::temp_dir().join(format!("costosd-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Long enough to still be running when the revisions come: 60
        // simulated days as fast as possible.
        let o = sim(&dir, "--days 60");
        let daemon = std::thread::spawn(move || run(&o));
        // The first start saves revision 1; wait for it.
        let store = settings::open(&dir).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while store.newest().unwrap_or(0) < 1 {
            assert!(std::time::Instant::now() < deadline, "no first revision");
            std::thread::sleep(Duration::from_millis(20));
        }
        let first = store.load(1).unwrap().settings;
        // A control change: applied live, no restart.
        let mut live = first.clone();
        live.delta_t.on_k = 6.0;
        store.save(&live, 1, "test", "live", 0).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!daemon.is_finished(), "a control change must not stop it");
        // The PWM frequency: read at the start, so a restart.
        let mut restart = live.clone();
        restart.installation.pwm_hz = 1000;
        store.save(&restart, 2, "test", "pwm", 0).unwrap();
        let ended = daemon.join().unwrap().unwrap();
        assert_eq!(ended, Ended::Restart);
        // It stopped as at any stop: the counters are saved.
        assert!(dir.join("counters.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Counters from a restored backup (Settings → Backup) are taken in
    /// the first second: the simulated day counts on from them, and the
    /// other mode's file is written as it came.
    #[test]
    fn restored_counters_are_taken() {
        let dir = std::env::temp_dir().join(format!("costosd-restore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let saved = |wh: u64| {
            let c = costos_core::heat::Counters {
                heat_wh: wh,
                starts: 500,
                ..costos_core::heat::Counters::default()
            };
            serde_json::to_value(persist::Saved::from(c)).unwrap()
        };
        let req = serde_json::json!({ "normal": saved(1_000_000), "shadow": saved(7) });
        std::fs::write(
            dir.join(costos_web::backup::COUNTERS_REQUEST),
            req.to_string(),
        )
        .unwrap();
        run(&sim(&dir, "")).unwrap();
        assert!(
            !dir.join(costos_web::backup::COUNTERS_REQUEST).exists(),
            "taken"
        );
        let c = persist::load(&dir.join("counters.json")).unwrap();
        assert!(c.heat_wh > 1_005_000 && c.starts > 500, "counted on: {c:?}");
        let shadow = persist::load(&dir.join("counters-shadow.json")).unwrap();
        assert_eq!(shadow.heat_wh, 7);
        let log = std::fs::read_to_string(dir.join(costos_web::events::FILE)).unwrap();
        assert!(
            log.contains("Counters restored from a backup: 1000.0 kWh"),
            "{log}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The web interface writes its files under the names costosd looks
    /// for (two crates, one name each).
    #[test]
    fn request_file_names_agree() {
        assert_eq!(clock::CLOCK_SET_FILE, costos_web::doc::CLOCK_SET_FILE);
    }

    /// An inhibited pump, released by an acknowledgement from the web
    /// interface (W3): the request file is taken once, the pump runs, the
    /// cleared state is saved.
    #[test]
    fn web_acknowledgement_releases_the_inhibit() {
        let dir = std::env::temp_dir().join(format!("costosd-weback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let alarms = dir.join("alarms.json");
        let saved = costos_cycle::Latched {
            alarms: costos_core::monitor::Latched {
                circulation_failures: 3,
                no_circulation: true,
                delta_t_too_high: false,
                night_circulation: false,
                flow_return_swapped: false,
            },
            inhibit: true,
        };
        persist::save_alarms(&alarms, persist::SavedAlarms::new(saved, 0)).unwrap();
        std::fs::write(dir.join(costos_web::doc::ACKNOWLEDGE_FILE), "alex\n").unwrap();
        let o = sim(&dir, "");
        run(&o).unwrap();
        assert!(
            !dir.join(costos_web::doc::ACKNOWLEDGE_FILE).exists(),
            "taken"
        );
        let c = persist::load(&dir.join("counters.json")).unwrap();
        assert!(c.starts > 0 && c.heat_wh > 5_000, "released: {c:?}");
        let kept = persist::load_alarms(&alarms).unwrap();
        assert!(!kept.latched().inhibit, "the cleared state is saved");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Milestone M2: an inhibit saved by an earlier run (a pump that did
    /// not circulate) holds through a restart. A whole sunny simulated day
    /// gives no single start and the file keeps the alarm; only an
    /// acknowledgement releases the pump, and then the day runs as
    /// normal and the file is cleared.
    #[test]
    fn latched_alarms_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("costosd-latched-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let alarms = dir.join("alarms.json");
        let saved = costos_cycle::Latched {
            alarms: costos_core::monitor::Latched {
                circulation_failures: 3,
                no_circulation: true,
                ..costos_core::monitor::Latched::default()
            },
            inhibit: true,
        };
        persist::save_alarms(&alarms, persist::SavedAlarms::new(saved, 0)).unwrap();
        let o = sim(&dir, "");

        run(&o).unwrap();
        let c = persist::load(&dir.join("counters.json")).unwrap();
        assert_eq!(c.starts, 0, "inhibited, yet started: {c:?}");
        assert_eq!(c.heat_wh, 0);
        let kept = persist::load_alarms(&alarms).unwrap();
        assert_eq!(kept.latched(), saved, "the alarm must stay latched");

        // Acknowledged: the request file (the web interface writes it;
        // created by hand it does the same).
        std::fs::write(dir.join(costos_web::doc::ACKNOWLEDGE_FILE), "").unwrap();
        run(&o).unwrap();
        let c = persist::load(&dir.join("counters.json")).unwrap();
        assert!(c.starts > 0 && c.heat_wh > 5_000, "{c:?}");
        assert!(!persist::load_alarms(&alarms).unwrap().latched().any());

        // A damaged file stops the start instead of lifting an inhibit.
        std::fs::write(&alarms, "{ broken").unwrap();
        assert!(run(&o).is_err());
    }
}
