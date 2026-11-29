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
//!    skipped.
//! 2. Loads the counters (`counters.json`); a damaged file stops the
//!    start, so the yield statistics are never silently reset.
//! 3. Runs one control second after the other through
//!    [`costos_cycle::step`], the very function the simulation tests run,
//!    against a [`Backend`]: the simulator (real time or accelerated), or
//!    for shadow mode the BX Plus's readings from vbus2influx
//!    (`--vbus URL`, [`vbus`]); the hardware backend comes with the HAT.
//! 4. Prints a status line every `--status-every` seconds and logs every
//!    change of the supervisor's interventions and of the alarms
//!    (ARCHITECTURE 6.4: every safety intervention is logged).
//! 5. Saves the counters every [`SAVE_EVERY`] and at the end.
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
//! **Not yet:** hardware backend and watchdog, web interface and metrics,
//! persisting latched alarms.
//!
//! ```text
//! costosd --state-dir /var/lib/costos --sim --day-of-year 196 --days 3 --speed 0
//! costosd --state-dir /var/lib/costos --shadow --vbus-host 192.168.1.20
//! ```

mod backend;
mod persist;
mod shadow;
mod vbus;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use costos_config::Settings;
use costos_config::store::Store;
use costos_core::{Kelvin, Reading};
use costos_cycle::{CycleState, Readings};

use crate::backend::{Backend, Simulator};

/// How often the counters are saved, in control seconds.
pub const SAVE_EVERY: u64 = 600;

/// How many settings revisions are kept.
const KEEP_REVISIONS: usize = 50;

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
    vbus_stale: u64,
    /// Stop after this many control seconds (vbus: otherwise runs until
    /// stopped).
    seconds: Option<u64>,
    /// Settings maintenance instead of running.
    settings_cmd: Option<SettingsCmd>,
}

/// One-off settings commands (until the web interface exists).
#[derive(Clone, Debug, PartialEq)]
enum SettingsCmd {
    /// Print the settings in use (newest valid revision) as JSON.
    Export,
    /// Validate a JSON file and save it as the next revision, with a note.
    Import(PathBuf, String),
}

const USAGE: &str = "\
usage: costosd --state-dir DIR [--sim | --vbus URL] [options]

  --state-dir DIR      settings revisions and counters (created if missing)
  --sim                simulator backend (default)

shadow mode (the BX Plus controls, CoSTOS only decides):
  --shadow             read the BX values from vbus2influx at
                       http://HOST:PORT/ (real time, nothing switched)
  --vbus-host HOST     IP or name of vbus2influx (default localhost, or the
                       COSTOS_VBUS_HOST environment variable)
  --vbus-port PORT     its web port (default 11110, or COSTOS_VBUS_PORT)
  --vbus URL           the full endpoint URL instead of host and port
  --vbus-sensors LIST  vbus2influx temperature_NN for S1..S5, 0 = none
                       (default 1,2,3,4,5)
  --vbus-stale S       data older than S seconds counts as a sensor fault
                       (default 60)
  --seconds N          stop after N control seconds (default: run until
                       stopped)
  Local time of day for the anti-seize window comes from the TZ
  environment variable (e.g. TZ=Europe/Berlin), else the system zone.

settings (instead of running; the state directory is the same):
  --export-settings    print the settings in use as JSON
  --import-settings F  validate the JSON file F and save it as the next
                       revision (the running daemon uses it after a
                       restart)
  --note TEXT          note for --import-settings (default: imported)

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
        vbus_stale: 60,
        seconds: None,
        settings_cmd: None,
    };
    let mut note = String::from("imported");
    let (mut shadow, mut host, mut port) = (false, None, None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--state-dir" => o.state_dir = PathBuf::from(value("--state-dir")?),
            "--sim" => {}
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
            "--vbus" => o.vbus = Some(value("--vbus")?),
            "--shadow" => shadow = true,
            "--vbus-host" => host = Some(value("--vbus-host")?),
            "--vbus-port" => port = Some(value("--vbus-port")?),
            "--vbus-sensors" => o.vbus_map = vbus::parse_map(&value("--vbus-sensors")?)?,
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
            "--export-settings" => o.settings_cmd = Some(SettingsCmd::Export),
            "--import-settings" => {
                o.settings_cmd = Some(SettingsCmd::Import(
                    PathBuf::from(value("--import-settings")?),
                    String::new(),
                ));
            }
            "--note" => note = value("--note")?,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if o.state_dir.as_os_str().is_empty() {
        return Err("--state-dir is required".into());
    }
    // Shadow mode by host and port: flags first, then the environment
    // (handy in a container: `-e COSTOS_VBUS_HOST=192.168.1.20`), then the
    // defaults. `--vbus URL` wins over all of it.
    if (shadow || host.is_some() || port.is_some()) && o.vbus.is_none() {
        let host = host
            .or_else(|| std::env::var("COSTOS_VBUS_HOST").ok())
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "localhost".into());
        let port = port
            .or_else(|| std::env::var("COSTOS_VBUS_PORT").ok())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "11110".into());
        o.vbus = Some(vbus_url(&host, &port)?);
    }
    if let Some(SettingsCmd::Import(_, n)) = o.settings_cmd.as_mut() {
        *n = note;
    }
    Ok(o)
}

/// `http://HOST:PORT/`; an IPv6 address gets its brackets. The port must
/// be a number 1–65535, the host must not contain a scheme or a path.
fn vbus_url(host: &str, port: &str) -> Result<String, String> {
    let port: u16 = port
        .trim()
        .parse()
        .map_err(|e| format!("vbus port {port}: {e}"))?;
    if port == 0 {
        return Err("vbus port: 1-65535".into());
    }
    let host = host.trim();
    if host.contains('/') || host.contains(' ') {
        return Err(format!(
            "vbus host {host}: an IP or a name, no scheme or path"
        ));
    }
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    Ok(format!("http://{host}:{port}/"))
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

/// The settings to run with: the newest valid revision, or the reference
/// installation saved as revision 1 on a first start.
fn load_settings(store: &Store) -> Result<costos_cycle::CycleConfig, String> {
    let (latest, skipped) = store
        .latest_valid()
        .map_err(|e| format!("{}: {e}", store.dir().display()))?;
    for (n, e) in &skipped {
        eprintln!("settings: revision {n} skipped: {e}");
    }
    let rev = match latest {
        Some(rev) => rev,
        None if skipped.is_empty() => {
            let rev = store
                .save(
                    &Settings::reference(),
                    "first start: reference installation",
                    unix_now(),
                )
                .map_err(|e| format!("settings: {e}"))?;
            eprintln!("settings: none found, saved the reference installation as revision 1");
            rev
        }
        // Revisions exist but none is usable: do not quietly replace a
        // configured installation with the reference one.
        None => return Err("settings: no usable revision; fix or remove the files".into()),
    };
    eprintln!("settings: revision {} ({})", rev.revision, rev.note);
    rev.settings
        .to_cycle_config()
        .map_err(|e| format!("settings: {e}"))
}

/// `--export-settings` / `--import-settings`.
fn settings_command(o: &Options, cmd: &SettingsCmd) -> Result<(), String> {
    let store = Store::open(o.state_dir.join("settings"), KEEP_REVISIONS)
        .map_err(|e| format!("settings: {e}"))?;
    match cmd {
        SettingsCmd::Export => {
            let config = load_settings(&store)?;
            let text = Settings::from_cycle_config(&config)
                .to_json()
                .map_err(|e| format!("settings: {e}"))?;
            println!("{text}");
        }
        SettingsCmd::Import(path, note) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let settings =
                Settings::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            let rev = store
                .save(&settings, note, unix_now())
                .map_err(|e| format!("{}: {e}", path.display()))?;
            eprintln!("settings: saved as revision {} ({note})", rev.revision);
        }
    }
    Ok(())
}

fn run(o: &Options) -> Result<(), String> {
    if let Some(cmd) = &o.settings_cmd {
        return settings_command(o, cmd);
    }
    std::fs::create_dir_all(&o.state_dir).map_err(|e| format!("{}: {e}", o.state_dir.display()))?;
    let store = Store::open(o.state_dir.join("settings"), KEEP_REVISIONS)
        .map_err(|e| format!("settings: {e}"))?;
    let config = load_settings(&store)?;
    // Shadow mode counts what CoSTOS *would* have done with the BX's
    // readings (its own pump decision, no real flow behind it): kept in a
    // file of its own, so it never mixes with the real counters later.
    let counters_path = o.state_dir.join(if o.vbus.is_some() {
        "counters-shadow.json"
    } else {
        "counters.json"
    });
    let counters = persist::load(&counters_path)?;
    eprintln!(
        "counters: {} Wh, {} starts, {} h pump",
        counters.heat_wh,
        counters.starts,
        counters.pump_seconds / 3600
    );

    let (mut backend, total): (Box<dyn Backend>, u64) = match &o.vbus {
        Some(url) => {
            // TZ (e.g. Europe/Berlin) or the system zone; the anti-seize
            // window and the night check need local time.
            let zone = jiff::tz::TimeZone::try_system().unwrap_or_else(|e| {
                eprintln!("time zone: {e}; using UTC");
                jiff::tz::TimeZone::UTC
            });
            eprintln!(
                "shadow mode: {url}, sensors {:?}, stale after {} s, zone {}",
                o.vbus_map,
                o.vbus_stale,
                zone.iana_name().unwrap_or("(unnamed)")
            );
            let b = vbus::Vbus2Influx::new(
                url.clone(),
                o.vbus_map,
                Duration::from_secs(o.vbus_stale),
                zone,
            );
            (Box::new(b), o.seconds.unwrap_or(u64::MAX))
        }
        None => (
            Box::new(Simulator::new(o.day_of_year, o.store, o.speed)),
            o.seconds
                .unwrap_or_else(|| u64::from(o.days).saturating_mul(86_400)),
        ),
    };
    let mut state = CycleState::start(counters);
    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, Arc::clone(&stop)).map_err(|e| format!("signal: {e}"))?;
    }
    let mut last_interventions = costos_safety::Interventions::default();
    let mut last_alarms = costos_core::monitor::Alarms::default();
    let mut comparison = o.vbus.is_some().then(shadow::Comparison::default);

    for i in 0..total {
        if stop.load(Ordering::Relaxed) {
            eprintln!("stop requested: saving counters");
            break;
        }
        let tick = backend.tick();
        let raw = backend.read();
        let (next, out) = costos_cycle::step(&config, state, tick.now, tick.time_of_day, &raw);
        state = next;
        backend.apply(out.duty);

        let tod = tick.time_of_day.get();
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
            eprintln!(
                "day {} {}  supervisor: {:?}",
                tick.day,
                hm(tod),
                out.interventions
            );
            last_interventions = out.interventions;
        }
        if out.alarms != last_alarms {
            eprintln!("day {} {}  alarms: {:?}", tick.day, hm(tod), out.alarms);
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
        }
        if i % SAVE_EVERY == SAVE_EVERY - 1 {
            persist::save(&counters_path, state.counters())
                .map_err(|e| format!("counters: {e}"))?;
        }
    }
    persist::save(&counters_path, state.counters()).map_err(|e| format!("counters: {e}"))?;
    if let Some(cmp) = &comparison {
        println!("shadow, whole run: {}", cmp.total.summary());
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
    Ok(())
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)) {
        Ok(o) => match run(&o) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("costosd: {e}");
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
        let o = parse_args(args(
            "--state-dir x --vbus-host 192.168.1.20 --vbus-port 8080",
        ))
        .unwrap();
        assert_eq!(o.vbus.as_deref(), Some("http://192.168.1.20:8080/"));
        let o = parse_args(args("--state-dir x --vbus http://a:1/ --vbus-host b")).unwrap();
        assert_eq!(o.vbus.as_deref(), Some("http://a:1/"));
        assert_eq!(
            vbus_url("fd00::5", "11110").unwrap(),
            "http://[fd00::5]:11110/"
        );
        assert!(vbus_url("http://x", "1").is_err());
        assert!(vbus_url("x", "0").is_err());
        assert!(vbus_url("x", "70000").is_err());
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
}
