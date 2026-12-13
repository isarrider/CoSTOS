//! `costosd`: the CoSTOS daemon (ARCHITECTURE 6.1, milestone 4).
//!
//! **What it does now.** The skeleton of the program that will run on the
//! Pi, complete except for the hardware:
//!
//! 1. Loads the settings from the revision store (`costos-config`) in the
//!    state directory. On a first start it saves the reference
//!    installation's settings as revision 1. That is a simulator
//!    convenience: with the hardware backend a missing configuration will
//!    keep every output off and open the setup wizard instead
//!    (ARCHITECTURE 6.3, 7.2). If the newest revision is
//!    damaged it falls back to the newest good one and says which it
//!    skipped. While running, a newer revision takes effect from the next
//!    control second on, without a restart ([`settings`]).
//! 2. Loads the counters (`counters.json`); a damaged file stops the
//!    start, so the yield statistics are never silently reset.
//! 3. Runs one control second after the other through
//!    [`costos_cycle::step`], the very function the simulation tests run,
//!    against a [`Backend`]: the simulator (real time or accelerated), or
//!    for shadow mode the BX Plus's readings from vbus2influx
//!    (`--shadow URL`, [`vbus`]); the hardware backend comes with the HAT.
//! 4. Prints a status line every `--status-every` seconds and logs every
//!    change of the supervisor's interventions and of the alarms
//!    (ARCHITECTURE 6.4: every safety intervention is logged).
//! 5. Saves the counters every [`SAVE_EVERY`] and at the end, and the
//!    latched alarms with the pump inhibit (`alarms.json`) whenever they
//!    change, so a restart keeps them (milestone M2). On start it loads
//!    them back; `--acknowledge-alarms` clears them.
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
//! **Not yet:** acknowledging alarms from the web interface (W3). The
//! hardware backend and the watchdog are in [`hat`]; outside systemd a
//! hung loop ends the process ([`guard`]).
//!
//! ```text
//! costosd --state-dir /var/lib/costos --sim --day-of-year 196 --days 3 --speed 0
//! costosd --state-dir /var/lib/costos --shadow http://localhost:11110/
//! ```

// First: its macros (log_err!, log_warn!, log_notice!) are used below.
#[macro_use]
mod log;
mod backend;
mod buffer;
mod clock;
mod derived;
mod draw;
mod guard;
mod hat;
mod host;
mod install;
mod metrics;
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

use costos_core::{Kelvin, Reading};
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
    /// A settings command instead of running (`settings`).
    settings_cmd: Option<settings::Cmd>,
    /// `--author` for the settings commands that save.
    author: Option<String>,
    /// `--note` for them.
    note: Option<String>,
    /// The installation options given on the command line (web, history,
    /// metrics, PWM, 1-Wire map). Each overrides its field of the
    /// settings' `installation` section until W4 removes them
    /// (`install.rs`).
    flags: install::Flags,
    /// Clear the saved latched alarms and the inhibit at the start.
    acknowledge: bool,
    /// The HAT backend (`--hat`, `--hat-sim`); `None` = no HAT.
    hat: Option<hat::HatKind>,
    /// Run the watchdog self-test at the start (`--no-watchdog-test`).
    watchdog_test: bool,
}

const USAGE: &str = "\
usage: costosd --state-dir DIR [--sim | --shadow URL | --hat [--shadow URL]] [options]

  --state-dir DIR      settings revisions, counters and latched alarms
                       (created if missing)
  --sim                simulator backend (default)
  --acknowledge-alarms clear the saved latched alarms and the pump inhibit
                       at the start (after the cause has been fixed)

HAT (CoSTOS's own sensors and pump output, ARCHITECTURE 10.1 M4):
  --hat                the HAT on this Raspberry Pi: S1 Pt1000, S2-S10
                       1-Wire, pump PWM, watchdog. With --shadow URL too:
                       own sensors, the BX's decision as reference, the
                       pump NOT driven (before the changeover)
  --hat-sim            the same with a simulated HAT (any machine)
  --onewire MAP        which 1-Wire sensor is which, e.g.
                       S2=28-0123456789ab,S3=28-... (default: the probes
                       assigned in the settings, web: Settings -> Sensors;
                       without S2 the pump stays off until one is)
  --pwm-hz N           pump PWM frequency, 100-4000 Hz (default: the
                       settings, 500; higher is not better)
  --no-watchdog-test   skip the watchdog self-test at the start (10-20 s)
                       and the nightly one

shadow mode (the BX Plus controls, CoSTOS only decides):
  --shadow URL         read the BX values from vbus2influx's endpoint,
                       e.g. http://localhost:11110/ (real time, nothing
                       switched)
  --vbus-sensors LIST  vbus2influx temperature_NN for S1..S5, 0 = none
                       (default 1,2,3,4,5)
  --vbus-extra LIST    temperature_NN for S6..S8 (or S6..S10), measured only and shown in
                       the web interface, 0 = none (default 6,7,8)
  --vbus-stale S       data older than S seconds counts as a sensor fault
                       (default 60)
  --seconds N          stop after N control seconds (default: run until
                       stopped)
  Local time of day for the anti-seize window comes from the TZ
  environment variable (e.g. TZ=Europe/Berlin), else the system zone.

installation options: each overrides its field of the settings'
installation section (web: Settings -> Installation), which is where
they belong; they remain until W4 for bring-up and old scripts. A new
revision that changes one of these fields makes costosd restart itself
(exit 75; Docker's --restart unless-stopped starts it again).
  --metrics URL        push every second to VictoriaMetrics, e.g.
                       http://localhost:8428 (series costos_*)
  --metrics-token T    sent as Authorization: Bearer T (default: the file
                       metrics-token in the state directory)
  --web ADDR           serve the web interface, e.g. 0.0.0.0:8080
                       (default: the settings, 0.0.0.0:8080)
  --history DAYS       per-second history kept in memory (packed) for the
                       web interface and /api/history, independent of
                       VictoriaMetrics; about 0.05 MB a day in shadow mode,
                       0.35 MB with the HAT; saved at a clean stop
                       (default: the settings, 7; 0 = off, at most 31)
  --no-clock-wait      send metrics at once after a boot, even before NTP
                       has set the clock (default: hold them until the
                       kernel reports the clock synchronized, as chrony
                       or systemd-timesyncd make it, then shift them to
                       real time; or until the clock is set by hand and
                       the file clock-set is created in the state
                       directory. No time limit, only the buffer's)
  --metrics-raw-hours H
                       while VictoriaMetrics is unreachable, samples stay
                       uncompressed this long (default 1, about 8 MB an
                       hour), then are compressed losslessly (zstd, about
                       1.1 MB a day) until it answers again; sent as zstd,
                       so VictoriaMetrics v1.114.0 or later (LTS v1.110.4)
                       is required
  --metrics-buffer-mb MB
                       all waiting samples together at most this much
                       memory (default 512: well over a year); beyond it
                       the oldest are dropped

settings (instead of running, also while a costosd runs on the same
state directory: it uses a new revision from its next control second;
in Docker: docker exec costos /costosd --state-dir /data ...):
  --list-settings      the revisions (time, author, based on, note), the draft
  --export-settings    print the settings in use as JSON
  --draft-settings F   validate the JSON file F and save it as the draft;
                       prints what it would change
  --show-draft         the draft's changes against the settings in use
  --apply-draft        the draft becomes the next revision
  --discard-draft      remove the draft
  --import-settings F  --draft-settings F and --apply-draft in one step
  --restore-settings N revision N's settings again, as the next revision
  --author NAME        who makes the change (default: $SUDO_USER or $USER)
  --note TEXT          what it changes and why (default: from FILE)

simulator:
  --day-of-year N      first simulated day, 1-365 (default 196, mid-July)
  --days N             simulated days to run (default 1)
  --speed N            1 = real time, 60 = a minute per second, 0 = as fast
                       as possible (default 0)
  --status-every S     status line every S control seconds (default 900)
  --store B,T          store bottom/top at the start, °C (default 40,45)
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
        settings_cmd: None,
        author: None,
        note: None,
        flags: install::Flags::default(),
        acknowledge: false,
        hat: None,
        watchdog_test: true,
    };
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--state-dir" => o.state_dir = PathBuf::from(value("--state-dir")?),
            "--sim" => {}
            "--no-clock-wait" => o.flags.clock_wait = Some(false),
            "--hat" => o.hat = Some(hat::HatKind::Real),
            "--hat-sim" => o.hat = Some(hat::HatKind::Sim),
            "--onewire" => o.flags.onewire = Some(value("--onewire")?),
            "--no-watchdog-test" => o.watchdog_test = false,
            "--pwm-hz" => {
                let v = value("--pwm-hz")?;
                let hz = v.parse().map_err(|e| format!("--pwm-hz {v}: {e}"))?;
                o.flags.pwm_hz = Some(hz);
                if !costos_hal::pump::FREQ_RANGE_HZ.contains(&hz) {
                    return Err(format!("--pwm-hz {v}: 100-4000 (the pumps' range)"));
                }
            }
            "--day-of-year" => {
                o.day_of_year = value("--day-of-year")?
                    .parse()
                    .map_err(|e| format!("--day-of-year: {e}"))?;
                if !(1..=365).contains(&o.day_of_year) {
                    return Err("--day-of-year: 1-365".into());
                }
            }
            "--days" => {
                o.days = value("--days")?
                    .parse()
                    .map_err(|e| format!("--days: {e}"))?
            }
            "--speed" => {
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
            "--web" => {
                let v = value("--web")?;
                o.flags.web = Some(
                    v.parse()
                        .map_err(|e| format!("--web {v}: {e} (e.g. 0.0.0.0:8080)"))?,
                );
            }
            "--history" => {
                let v = value("--history")?;
                let d: u32 = v
                    .parse()
                    .map_err(|e| format!("--history {v}: {e} (whole days)"))?;
                if d > 31 {
                    return Err(format!("--history {d}: at most 31 days"));
                }
                o.flags.history_days = Some(d);
            }
            "--metrics" => {
                let v = value("--metrics")?;
                if !v.starts_with("http://") {
                    return Err(format!("--metrics {v}: expected http://HOST:PORT"));
                }
                o.flags.metrics = Some(v);
            }
            "--metrics-token" => o.flags.metrics_token = Some(value("--metrics-token")?),
            "--metrics-raw-hours" => {
                o.flags.raw_hours = Some(
                    value("--metrics-raw-hours")?
                        .parse()
                        .map_err(|e| format!("--metrics-raw-hours: {e}"))?,
                );
            }
            "--metrics-buffer-mb" => {
                let mb = value("--metrics-buffer-mb")?
                    .parse()
                    .map_err(|e| format!("--metrics-buffer-mb: {e}"))?;
                o.flags.buffer_mb = Some(mb);
                if mb == 0 {
                    return Err("--metrics-buffer-mb: at least 1".into());
                }
            }
            "--acknowledge-alarms" => o.acknowledge = true,
            "--list-settings" => o.settings_cmd = Some(settings::Cmd::List),
            "--export-settings" => o.settings_cmd = Some(settings::Cmd::Export),
            "--show-draft" => o.settings_cmd = Some(settings::Cmd::ShowDraft),
            "--apply-draft" => o.settings_cmd = Some(settings::Cmd::ApplyDraft),
            "--discard-draft" => o.settings_cmd = Some(settings::Cmd::DiscardDraft),
            "--draft-settings" => {
                o.settings_cmd = Some(settings::Cmd::Draft(PathBuf::from(value(
                    "--draft-settings",
                )?)));
            }
            "--import-settings" => {
                o.settings_cmd = Some(settings::Cmd::Import(PathBuf::from(value(
                    "--import-settings",
                )?)));
            }
            "--restore-settings" => {
                o.settings_cmd = Some(settings::Cmd::Restore(
                    value("--restore-settings")?
                        .parse()
                        .map_err(|e| format!("--restore-settings: {e}"))?,
                ));
            }
            "--author" => o.author = Some(value("--author")?),
            "--note" => o.note = Some(value("--note")?),
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if o.state_dir.as_os_str().is_empty() {
        return Err("--state-dir is required".into());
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

fn run(o: &Options) -> Result<Ended, String> {
    if let Some(cmd) = &o.settings_cmd {
        let author = o.author.clone().unwrap_or_else(settings::default_author);
        return settings::command(&o.state_dir, cmd, &author, o.note.as_deref(), unix_now())
            .map(|()| Ended::Done);
    }
    std::fs::create_dir_all(&o.state_dir).map_err(|e| format!("{}: {e}", o.state_dir.display()))?;
    let store = settings::open(&o.state_dir)?;
    let mut active = settings::load(&store, unix_now(), true)?;
    // A newer revision (a settings command, later the web interface) is
    // used from the next control second on, without a restart.
    let mut live = settings::Live::new(store, &active);
    // Addresses, recording, PWM and the 1-Wire map: the settings'
    // installation section, overridden by any option given (install.rs).
    // Read once here; a revision that changes them restarts costosd (in
    // the loop below).
    let inst = install::resolve(&o.flags, &active.settings.installation, &o.state_dir)?;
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
    let latched = if o.acknowledge {
        if saved_alarms.latched().any() {
            eprintln!("alarms: acknowledged, cleared {saved_alarms:?}");
        }
        persist::save_alarms(&alarms_path, persist::SavedAlarms::default())
            .map_err(|e| format!("alarms: {e}"))?;
        costos_cycle::Latched::default()
    } else {
        let l = saved_alarms.latched();
        if l.any() {
            log_warn!(
                "alarms: restored {saved_alarms:?}{}",
                if l.inhibit {
                    " - the pump stays inhibited until --acknowledge-alarms"
                } else {
                    ""
                }
            );
        }
        l
    };
    eprintln!(
        "counters: {} Wh, {} starts, {} h pump",
        counters.heat_wh,
        counters.starts,
        counters.pump_seconds / 3600
    );

    // Real time (shadow, HAT) runs until stopped; the simulator its days.
    let real_time = o.vbus.is_some() || o.hat.is_some();
    // TZ (e.g. Europe/Berlin) or the system zone; the anti-seize window and
    // the night check need local time.
    let zone = || {
        jiff::tz::TimeZone::try_system().unwrap_or_else(|e| {
            log_warn!("time zone: {e}; using UTC");
            jiff::tz::TimeZone::UTC
        })
    };
    let vbus = o.vbus.as_ref().map(|url| {
        let zone = zone();
        eprintln!(
            "shadow mode: {url}, sensors {:?}, stale after {} s, zone {}",
            o.vbus_map,
            o.vbus_stale,
            zone.iana_name().unwrap_or("(unnamed)")
        );
        vbus::Vbus2Influx::new(
            url.clone(),
            o.vbus_map,
            o.vbus_extra,
            Duration::from_secs(o.vbus_stale),
            zone,
        )
    });
    let mut backend: Box<dyn Backend> = match (o.hat, vbus) {
        (Some(kind), reference) => {
            let onewire = match kind {
                hat::HatKind::Real => hat::onewire_map(inst.onewire_cli.as_deref(), &inst.onewire)?,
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
                zone(),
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
    // Always said at a real-time start, with or without --metrics: the one
    // check of the kernel's clock status that needs no D-Bus (DietPi has
    // none, so `timedatectl` fails there): `docker logs costos 2>&1 | grep
    // clock:`. With --metrics it also says what that means for them.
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
    let web = match inst.web {
        Some(addr) => {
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
            let w = costos_web::Web::start(
                addr,
                u64::from(inst.history_days).saturating_mul(86_400),
                std::sync::Arc::new(auth),
                std::sync::Arc::new(doc),
            )
            .map_err(|e| format!("web {addr}: {e}"))?;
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
            } else {
                eprintln!("alarms: {who} acknowledged, but nothing was latched");
            }
        }
        let config = &active.config;
        // A tripped HAT (hat.rs) holds the output off: the control asks
        // for 0 % too, so page, metrics and counters match the pump.
        let state_in = state.with_output_off(backend.output_off());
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
        // This second's time stamp for the metrics and the history. Shadow
        // mode runs in real time: the wall clock. The simulator may run
        // accelerated: its own seconds from the start, so a simulated day
        // lands as a day in VictoriaMetrics and in the history.
        let ts = if real_time {
            metrics::now_ms()
        } else {
            sim_start_ms.saturating_add(tick.now.get().saturating_mul(1000))
        };
        if let Some(w) = &web {
            let mode = match (o.hat, &o.vbus) {
                (Some(kind), _) => costos_web::snapshot::Mode::Hat {
                    drive: o.vbus.is_none(),
                    sim: kind == hat::HatKind::Sim,
                },
                (None, Some(url)) => costos_web::snapshot::Mode::Shadow { url: url.clone() },
                (None, None) => costos_web::snapshot::Mode::Simulator { day: tick.day },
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
                        time: format!("{}:{:02}", hm(tod), tod % 60),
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
                    },
                ),
                i64::try_from(ts).unwrap_or(i64::MAX),
            );
        }
        if let Some(m) = &metrics {
            // The clock gate first: a release shifts the held samples,
            // and this second's stamp is real time again (clock.rs).
            if let Some(shift) = clock_gate.poll() {
                m.release(shift);
            }
            match clock_gate.take_event() {
                Some(clock::Event::Synced { shift_ms, by_hand }) => eprintln!(
                    "clock: {}: the held metric samples move by {} s to real time and are sent",
                    if by_hand {
                        "set by hand (clock-set)"
                    } else {
                        "synchronized"
                    },
                    shift_ms / 1000
                ),
                Some(clock::Event::StillWaiting(d)) => log_warn!(
                    "clock: still unsynchronized after {} min, samples are held; is an NTP daemon (chrony, systemd-timesyncd) running and reaching a server? Or set it by hand and create {} (bring-up 6.1)",
                    d.as_secs() / 60,
                    o.state_dir.join(clock::CLOCK_SET_FILE).display()
                ),
                None => {}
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
                tick.time_of_day,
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
                    }
                    shadow::Event::Ended { class, seconds } => {
                        eprintln!(
                            "day {} {}  shadow: {class:?} ends after {} min {} s",
                            tick.day,
                            hm(tod),
                            seconds / 60,
                            seconds % 60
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
    persist::save(&counters_path, state.counters()).map_err(|e| format!("counters: {e}"))?;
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

    #[test]
    fn options() {
        let o = parse_args(args("--state-dir /tmp/x --days 3 --store 50,60")).unwrap();
        assert_eq!(o.days, 3);
        assert!((o.store.1 - 60.0).abs() < 1e-6);
        assert!(parse_args(args("--days 3")).is_err());
        assert!(parse_args(args("--state-dir x --day-of-year 400")).is_err());
        assert!(parse_args(args("--state-dir x --bogus")).is_err());
        let o = parse_args(args("--state-dir x --shadow http://192.168.1.20:11110/")).unwrap();
        assert_eq!(o.vbus.as_deref(), Some("http://192.168.1.20:11110/"));
        assert!(parse_args(args("--state-dir x --shadow")).is_err());
        // The HAT: alone or with --shadow; the PWM within the board's range.
        let o = parse_args(args(
            "--state-dir x --hat --onewire S2=28-0123456789ab --pwm-hz 250",
        ))
        .unwrap();
        assert_eq!(o.hat, Some(hat::HatKind::Real));
        assert_eq!(o.flags.pwm_hz, Some(250));
        assert!(o.watchdog_test);
        let o = parse_args(args("--state-dir x --hat-sim --no-watchdog-test")).unwrap();
        assert_eq!(o.hat, Some(hat::HatKind::Sim));
        assert!(!o.watchdog_test);
        assert!(parse_args(args("--state-dir x --hat --pwm-hz 50")).is_err());
        assert!(parse_args(args("--state-dir x --hat --pwm-hz 4001")).is_err());
        assert!(parse_args(args("--state-dir x --hat --pwm-hz 4000")).is_ok());
        // Not given: None, so the settings' value applies (install.rs).
        assert_eq!(
            parse_args(args("--state-dir x")).unwrap().flags,
            install::Flags::default()
        );
        assert_eq!(
            parse_args(args("--state-dir x --no-clock-wait"))
                .unwrap()
                .flags
                .clock_wait,
            Some(false)
        );
        let o = parse_args(args(
            "--state-dir x --metrics-raw-hours 2 --metrics-buffer-mb 64",
        ))
        .unwrap();
        assert_eq!((o.flags.raw_hours, o.flags.buffer_mb), (Some(2), Some(64)));
        assert!(parse_args(args("--state-dir x --metrics-buffer-mb 0")).is_err());
        assert!(parse_args(args("--state-dir x --shadow https://x/")).is_err());
        assert!(parse_args(args("--state-dir x --shadow 192.168.1.20")).is_err());
        assert!(parse_args(args("--state-dir x --shadow http://")).is_err());
        assert!(
            parse_args(args("--state-dir x --acknowledge-alarms"))
                .unwrap()
                .acknowledge
        );
        assert!(!parse_args(args("--state-dir x")).unwrap().acknowledge);
        assert_eq!(
            parse_args(args("--state-dir x --history 31"))
                .unwrap()
                .flags
                .history_days,
            Some(31)
        );
        assert!(parse_args(args("--state-dir x --history 32")).is_err());
        assert!(parse_args(args("--state-dir x --history 1.5")).is_err());
    }

    /// A whole simulated summer day through the daemon: settings saved on
    /// the first start, heat counted, counters persisted and continued by a
    /// second run.
    #[test]
    fn first_start_and_continue() {
        let dir = std::env::temp_dir().join(format!("costosd-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let o = parse_args(vec![
            "--state-dir".into(),
            dir.display().to_string(),
            "--status-every".into(),
            "0".into(),
            // The settings turn the web interface on at :8080; the tests
            // run in parallel in one process, so each takes a free port.
            "--web".into(),
            "127.0.0.1:0".into(),
        ])
        .unwrap();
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
    }

    /// Milestone M2: an inhibit saved by an earlier run (a pump that did
    /// not circulate) holds through a restart. A whole sunny simulated day
    /// gives no single start and the file keeps the alarm; only
    /// `--acknowledge-alarms` releases the pump, and then the day runs as
    /// normal and the file is cleared.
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
        let o = parse_args(args(&format!(
            "--state-dir {} --status-every 0 --web 127.0.0.1:0 --days 60",
            dir.display()
        )))
        .unwrap();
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
            },
            inhibit: true,
        };
        persist::save_alarms(&alarms, persist::SavedAlarms::new(saved, 0)).unwrap();
        std::fs::write(dir.join(costos_web::doc::ACKNOWLEDGE_FILE), "alex\n").unwrap();
        let o = parse_args(args(&format!(
            "--state-dir {} --status-every 0 --web 127.0.0.1:0",
            dir.display()
        )))
        .unwrap();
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
        let mut o = parse_args(args(&format!(
            "--state-dir {} --status-every 0 --web 127.0.0.1:0",
            dir.display()
        )))
        .unwrap();

        run(&o).unwrap();
        let c = persist::load(&dir.join("counters.json")).unwrap();
        assert_eq!(c.starts, 0, "inhibited, yet started: {c:?}");
        assert_eq!(c.heat_wh, 0);
        let kept = persist::load_alarms(&alarms).unwrap();
        assert_eq!(kept.latched(), saved, "the alarm must stay latched");

        o.acknowledge = true;
        run(&o).unwrap();
        let c = persist::load(&dir.join("counters.json")).unwrap();
        assert!(c.starts > 0 && c.heat_wh > 5_000, "{c:?}");
        assert!(!persist::load_alarms(&alarms).unwrap().latched().any());

        // A damaged file stops the start instead of lifting an inhibit.
        std::fs::write(&alarms, "{ broken").unwrap();
        o.acknowledge = false;
        assert!(run(&o).is_err());
    }
}
