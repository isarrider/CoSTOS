//! `costos-bringup`: the HAT's bench tests, automated (docs/bring-up.md).
//!
//! Each subcommand tests one part of a freshly assembled HAT on the Pi,
//! before it is connected to the installation, and ends with a verdict:
//!
//! | Subcommand | Tests | Needs on the bench | 🟢 | 🟡 | 🔴 |
//! |---|---|---|---|---|---|
//! | `s1 --ohms R` | the Pt1000 front end: mean, noise, error against a known resistor | a 0.1 % resistor (e.g. 1100 Ω ≈ 25.7 °C) on the S1 terminal | σ ≤ 0.15 K, error ≤ 0.5 K, no faulted second | σ ≤ 0.5 K, error ≤ 1 K | worse, > 15 % failed windows or > 1 % faulted seconds |
//! | `onewire` | both buses: which sensors answer, their values; **genuine or clone** (`costos_hal::ds18b20`, ROM and scratchpad only); the ROM IDs to assign on Settings → Sensors | the DS18B20s on their terminals | all answer, no clone recognised | some read the 85 °C power-on value, or a clone | none found |
//! | `watchdog` | the heartbeat switches the outputs on; stopping it switches them off in 3–20 s, the pump terminal with them | nothing (PWM readback is on the board) | all within limits | terminal and readback disagree > 0.5 s | never on / never off / timeout out of range |
//! | `pwm --duty P` | the PWM chain: duty at the terminal (readback) every second | nothing; optionally a scope or the pump | every check matches | some don't | none |
//! | `relay` | relay 1 switches (by ear or meter) | nothing | — (manual) | — | — |
//! | `health [--port N] [--state-dir DIR]` | not the HAT: whether the running costosd's control loop runs (`/healthz`, at the settings' web address); the Docker image's `HEALTHCHECK` | costosd with its web interface | 200 `ok` | — | 503 or no answer (exit 1) |
//!
//! Every subcommand also runs with `--sim` against the simulated HAT
//! (`costos_hal::sim`), so the tool itself is tested without hardware and
//! its output can be seen before the board arrives.
//!
//! **Before the first run** the costosd daemon must be stopped: the lines
//! can only be held by one program.

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use costos_core::Duty;
use costos_hal::io::{HatLines, OneWire, OneWireError, S1Lines};
use costos_hal::pump::{DEFAULT_FREQ_HZ, FREQ_RANGE_HZ, Pump};
use costos_hal::s1::{S1, S1Config};
use costos_hal::sim::{SimHat, SimParams, SimSensor};
use costos_hal::watchdog::{Heartbeat, HeartbeatConfig, SelfTestConfig};
use costos_pt1000::cvd;

mod health;

const USAGE: &str = "\
usage: costos-bringup [--sim] COMMAND [options]

  s1 [--ohms R] [--seconds N]   S1 accuracy against a known resistor R on the
                                terminal (default 1100 Ω, 120 s)
  onewire [--rounds N]          list the 1-Wire sensors with their values,
                                N rounds 1 s apart (default 1; warm one
                                sensor by hand to find out which is which)
  watchdog                      heartbeat on/off, readback and pump terminal
  pwm [--duty P] [--seconds N] [--hz F]
                                duty P % on pump 1 at F Hz, readback every
                                second (default 40 %, 10 s, 500 Hz; F within
                                100-4000, to measure the edges at the top)
  relay [--seconds N]           relay 1 on for N s (default 3)
  health [--port N] [--state-dir DIR]
                                whether the running costosd's control loop
                                runs (its /healthz): at the web address in
                                the settings in DIR (default /data, as in
                                the image), or on 127.0.0.1:N; exit 0 if
                                so: the Docker image's HEALTHCHECK

  --sim                         the simulated HAT instead of this Pi's
  Stop costosd first: a line can only be held by one program.
";

/// A test's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Verdict {
    /// Within the limits.
    Green,
    /// Usable, but look at it.
    Yellow,
    /// Not usable as it is.
    Red,
}

impl Verdict {
    const fn mark(self) -> &'static str {
        match self {
            Self::Green => "🟢",
            Self::Yellow => "🟡",
            Self::Red => "🔴",
        }
    }
}

/// What to run.
#[derive(Clone, Debug, PartialEq)]
enum Cmd {
    S1 {
        ohms: f64,
        seconds: u64,
    },
    OneWire {
        rounds: u32,
    },
    Watchdog,
    Pwm {
        duty: u8,
        seconds: u64,
        hz: u32,
    },
    Relay {
        seconds: u64,
    },
    Health {
        port: Option<u16>,
        state_dir: std::path::PathBuf,
    },
}

fn parse(args: &[String]) -> Result<(Cmd, bool), String> {
    let sim = args.iter().any(|a| a == "--sim");
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--sim")
        .collect();
    let (&name, opts) = rest.split_first().ok_or("no command")?;
    // `--name value` pairs.
    let mut kv = BTreeMap::new();
    let mut it = opts.iter();
    while let Some(k) = it.next() {
        let v = it.next().ok_or(format!("{k} needs a value"))?;
        kv.insert(*k, *v);
    }
    let num = |k: &str, default: f64| -> Result<f64, String> {
        kv.get(k).map_or(Ok(default), |v| {
            v.parse::<f64>()
                .map_err(|e| format!("{k} {v}: {e}"))
                .and_then(|x| {
                    if x.is_finite() && x >= 0.0 {
                        Ok(x)
                    } else {
                        Err(format!("{k} {v}: must be ≥ 0"))
                    }
                })
        })
    };
    let allowed: &[&str] = match name {
        "s1" => &["--ohms", "--seconds"],
        "onewire" => &["--rounds"],
        "watchdog" => &[],
        "pwm" => &["--duty", "--seconds", "--hz"],
        "relay" => &["--seconds"],
        "health" => &["--port", "--state-dir"],
        other => return Err(format!("unknown command {other}")),
    };
    if let Some(bad) = kv.keys().find(|k| !allowed.contains(k)) {
        return Err(format!("{name}: unknown option {bad}"));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let whole = |x: f64| x.round() as u64;
    let cmd = match name {
        "s1" => Cmd::S1 {
            ohms: num("--ohms", 1100.0)?,
            seconds: whole(num("--seconds", 120.0)?).max(1),
        },
        "onewire" => Cmd::OneWire {
            rounds: u32::try_from(whole(num("--rounds", 1.0)?))
                .unwrap_or(u32::MAX)
                .max(1),
        },
        "watchdog" => Cmd::Watchdog,
        "pwm" => {
            let d = whole(num("--duty", 40.0)?);
            Cmd::Pwm {
                duty: u8::try_from(d)
                    .ok()
                    .filter(|d| *d <= 100)
                    .ok_or("--duty: 0-100")?,
                seconds: whole(num("--seconds", 10.0)?).max(1),
                hz: u32::try_from(whole(num("--hz", f64::from(DEFAULT_FREQ_HZ))?))
                    .ok()
                    .filter(|f| FREQ_RANGE_HZ.contains(f))
                    .ok_or("--hz: 100-4000")?,
            }
        }
        "health" => Cmd::Health {
            port: match kv.get("--port") {
                None => None,
                Some(_) => Some(
                    u16::try_from(whole(num("--port", 0.0)?))
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or("--port: 1-65535")?,
                ),
            },
            state_dir: kv
                .get("--state-dir")
                .map_or(health::DEFAULT_STATE_DIR, |v| *v)
                .into(),
        },
        _ => Cmd::Relay {
            seconds: whole(num("--seconds", 3.0)?).max(1),
        },
    };
    Ok((cmd, sim))
}

/// The HAT's lines: this Pi's or a simulated HAT's.
fn open(sim: Option<SimParams>) -> Result<(Option<SimHat>, HatLines), String> {
    match sim {
        Some(p) => {
            let (hat, lines) = SimHat::new(p);
            Ok((Some(hat), lines))
        }
        None => {
            let cfg = costos_hal::linux::LinuxConfig::detect().map_err(|e| e.to_string())?;
            let lines = costos_hal::linux::open(&cfg).map_err(|e| e.to_string())?;
            Ok((None, lines))
        }
    }
}

/// Mean, standard deviation and peak-to-peak of the values.
fn stats(v: &[f64]) -> Option<(f64, f64, f64)> {
    if v.is_empty() {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let n = v.len() as f64;
    let mean = v.iter().sum::<f64>() / n;
    let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
    let lo = v.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some((mean, var.sqrt(), hi - lo))
}

/// The S1 verdict from the noise σ, the error against the resistor, the
/// share of failed windows and the share of seconds the control saw a
/// fault.
///
/// **σ** (ARCHITECTURE 5.1, `s1_noise_split`): with the averaging (2 sensor
/// windows, references over 4) 20 µs of interrupt jitter, the planning
/// value, gives 0.10 / 0.14 / 0.17 K at 25 / 100 / 200 °C; 50 µs about
/// 2.5 times that. The test is meant at room temperature (1100 Ω), so
/// 🟢 ≤ 0.15 K says the Pi is at 20 µs or better, 🟡 ≤ 0.5 K that it is
/// worse but still usable.
///
/// **Failed windows** are glitches (late interrupts left too few
/// periods): the reader holds the last good reading through them, so a
/// few percent are normal (≈ 2.5 % at 1 % late interrupts). **Faulted
/// seconds** are what reaches the control: each one would stop the pump
/// for the 60 s minimum off time.
fn s1_verdict(sd: f64, error: f64, failed: f64, faulted: f64) -> Verdict {
    if failed > 0.15 || faulted > 0.01 || sd > 0.5 || error.abs() > 1.0 {
        Verdict::Red
    } else if sd > 0.15 || error.abs() > 0.5 || failed > 0.05 || faulted > 0.0 {
        Verdict::Yellow
    } else {
        Verdict::Green
    }
}

/// `s1`: one reading a second for `seconds`, after the first calibration.
fn run_s1(lines: S1Lines, ohms: f64, seconds: u64) -> Result<Verdict, String> {
    let expected = cvd::temperature(ohms);
    println!(
        "S1: {ohms:.1} Ω on the terminal = {expected:.2} °C (IEC 60751); {seconds} s, \
         first the three reference windows..."
    );
    let s1 = S1::start(lines, S1Config::REV_B).map_err(|e| e.to_string())?;
    // References 3, 2, 1, then the first sensor window: about 1.5 s.
    thread::sleep(Duration::from_secs(2));
    let mut vals = Vec::new();
    let mut faults: BTreeMap<String, u32> = BTreeMap::new();
    for _ in 0..seconds {
        thread::sleep(Duration::from_secs(1));
        match s1.reading() {
            Ok(c) => vals.push(f64::from(c.get())),
            Err(f) => {
                let n = faults.entry(format!("{f:?}")).or_default();
                *n = n.saturating_add(1);
            }
        }
    }
    let st = s1.stats();
    let failed = if st.windows == 0 {
        1.0
    } else {
        #[allow(clippy::cast_precision_loss)]
        let f = st.failed as f64 / st.windows as f64;
        f
    };
    let Some((mean, sd, pp)) = stats(&vals) else {
        println!("{} no reading at all: {faults:?}", Verdict::Red.mark());
        return Ok(Verdict::Red);
    };
    let error = mean - expected;
    #[allow(clippy::cast_precision_loss)]
    let faulted = faults.values().map(|&n| f64::from(n)).sum::<f64>() / seconds.max(1) as f64;
    let v = s1_verdict(sd, error, failed, faulted);
    println!();
    println!("| Value | Measured | Limit 🟢 / 🟡 |");
    println!("|---|---|---|");
    println!("| mean | {mean:.3} °C | — |");
    println!("| error | {error:+.3} K | ≤ 0.5 / ≤ 1.0 K |");
    println!("| σ | {sd:.3} K | ≤ 0.15 / ≤ 0.5 K (at room temperature) |");
    println!("| peak-to-peak | {pp:.3} K | — |");
    println!(
        "| failed windows (held through) | {} of {} ({:.1} %) | ≤ 5 / ≤ 15 % |",
        st.failed,
        st.windows,
        failed * 100.0
    );
    println!(
        "| rejected periods | {:.2} % | (late interrupts) |",
        st.rejected_share() * 100.0
    );
    if let Some(vs) = st.v_sat {
        println!("| comparator v_sat | {vs:.4} of the rail | — |");
    }
    if let Some(o) = st.ohms {
        println!("| sensor resistance | {o:.2} Ω | — |");
    }
    println!(
        "| faulted seconds (the control would stop the pump) | {} | 0 / ≤ 1 % |",
        if faults.is_empty() {
            "none".into()
        } else {
            format!("{faults:?}")
        }
    );
    println!("\n{} S1", v.mark());
    Ok(v)
}

/// `onewire`: the sensors on both buses, `rounds` times.
fn run_onewire(mut bus: Box<dyn OneWire>, rounds: u32) -> Result<Verdict, String> {
    let roms = bus.devices().map_err(|e| e.to_string())?;
    if roms.is_empty() {
        println!(
            "{} no 1-Wire sensor found. Check: dtoverlay=w1-gpio,gpiopin=4 and \
             dtoverlay=w1-gpio,gpiopin=17 in config.txt, the 4.7 kΩ pull-ups, the \
             sensors' wiring (docs/bring-up.md)",
            Verdict::Red.mark()
        );
        return Ok(Verdict::Red);
    }
    let mut verdict = Verdict::Green;
    for round in 1..=rounds {
        // A refused trigger (not root, no udev rule) isn't fatal: every
        // read then converts on its own, 750 ms per sensor.
        let (bulk, why) = match bus.start_conversion() {
            Ok(b) => (b, String::new()),
            Err(e) => (false, format!(": {e}, see docs/bring-up.md 5")),
        };
        if bulk {
            thread::sleep(Duration::from_millis(800));
        }
        println!(
            "\nround {round}{}",
            if bulk {
                String::new()
            } else {
                format!(" (no bulk read{why})")
            }
        );
        println!("| ROM ID | °C | Note |");
        println!("|---|---|---|");
        for rom in &roms {
            let (val, note) = match bus.read_millicelsius(rom) {
                Ok(85_000) => {
                    verdict = verdict.max(Verdict::Yellow);
                    ("85.000".into(), "power-on value: supply, or read too early")
                }
                #[allow(clippy::cast_precision_loss)]
                Ok(m) => (format!("{:.3}", f64::from(m) / 1000.0), ""),
                Err(OneWireError::Missing) => {
                    verdict = verdict.max(Verdict::Yellow);
                    ("—".into(), "gone from the bus")
                }
                Err(OneWireError::Io(e)) => {
                    verdict = verdict.max(Verdict::Yellow);
                    (
                        "—".into(),
                        if e.is_empty() {
                            "I/O error"
                        } else {
                            "I/O error (CRC?)"
                        },
                    )
                }
            };
            println!("| {rom} | {val} | {note} |");
        }
        if round < rounds {
            thread::sleep(Duration::from_millis(200));
        }
    }
    verdict = verdict.max(genuine_or_clone(bus.as_mut(), &roms));
    // Assigning is done on the web interface (Settings -> Sensors, W2),
    // which lists the same probes with their values and checks.
    println!(
        "\n{} {} sensor(s). Assign them in the web interface (Settings -> Sensors; \
         S2 = store bottom: without it the pump stays off).",
        verdict.mark(),
        roms.len()
    );
    Ok(verdict)
}

/// Genuine DS18B20 or clone? (`costos_hal::ds18b20`: the ROM code and the
/// scratchpad only, never an undocumented function code.) Reading a
/// scratchpad converts on its own, so this takes about 750 ms a sensor.
/// A clone is 🟡: usable, but its offset and noise can be far beyond the
/// datasheet's, which matters most for S2–S5 (the control's sensors);
/// calibrate it against a known thermometer or replace it.
fn genuine_or_clone(bus: &mut dyn OneWire, roms: &[String]) -> Verdict {
    use costos_hal::ds18b20::{Verdict as Kind, check};
    println!(
        "\nGenuine or clone? (ROM and scratchpad only, see \
         https://github.com/cpetrich/counterfeit_DS18B20)"
    );
    println!("| ROM ID | Verdict | Why |");
    println!("|---|---|---|");
    let mut verdict = Verdict::Green;
    for rom in roms {
        let sp = bus.scratchpad(rom).ok();
        let c = check(rom, sp.as_ref());
        let mark = match c.verdict {
            Kind::LikelyGenuine | Kind::Suspect | Kind::NotDs18b20 => Verdict::Green,
            Kind::Clone => Verdict::Yellow,
        };
        verdict = verdict.max(mark);
        println!(
            "| {rom} | {} {} | {} |",
            mark.mark(),
            c.verdict,
            c.notes.join("; ")
        );
    }
    println!(
        "Harmless reads can't prove a sensor genuine (one clone copies the ROM pattern); \
         probes from an authorised distributor (DigiKey, Mouser, TME) are. A clone works, \
         but calibrate it (ice water, near boiling) or keep it away from S2–S5."
    );
    verdict
}

/// Feeds the heartbeat until the readback says "on" (or `limit`).
fn feed_until_on(
    hb: &Heartbeat,
    rb: &mut dyn costos_hal::io::Input,
    limit: Duration,
) -> Option<Duration> {
    let t0 = Instant::now();
    while t0.elapsed() <= limit {
        hb.cycle_ok();
        if rb.get().is_ok_and(|high| !high) {
            return Some(t0.elapsed());
        }
        thread::sleep(Duration::from_millis(20));
    }
    None
}

/// `watchdog`: the full test with the PWM at 100 %: on, terminal high,
/// heartbeat stopped, how long until the readback *and* the terminal go
/// low.
fn run_watchdog(lines: HatLines, lim: SelfTestConfig) -> Result<Verdict, String> {
    let HatLines {
        heartbeat,
        mut wd_readback,
        pwm,
        pwm_readback,
        ..
    } = lines;
    let mut pump = Pump::new(pwm, pwm_readback, DEFAULT_FREQ_HZ).map_err(|e| e.to_string())?;
    pump.apply(Duty::FULL).map_err(|e| e.to_string())?;
    let hb = Heartbeat::start(heartbeat, HeartbeatConfig::HAT).map_err(|e| e.to_string())?;
    println!("watchdog: PWM at 100 %, heartbeat on...");
    let Some(on_after) = feed_until_on(&hb, wd_readback.as_mut(), lim.on_within) else {
        println!(
            "{} never switched on within {:.0} s (heartbeat GPIO 24 → watchdog → readback GPIO 20)",
            Verdict::Red.mark(),
            lim.on_within.as_secs_f64()
        );
        pump.apply(Duty::OFF).map_err(|e| e.to_string())?;
        return Ok(Verdict::Red);
    };
    // Keep feeding for a moment so the terminal has settled.
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_millis(300) {
        hb.cycle_ok();
        thread::sleep(Duration::from_millis(20));
    }
    let high = pump.check().map_err(|e| e.to_string())?;
    println!(
        "on after {:.2} s; terminal {}",
        on_after.as_secs_f64(),
        if high.ok { "high (100 %)" } else { "NOT high" }
    );
    hb.pause(true);
    let t0 = Instant::now();
    let (mut rb_off, mut term_off) = (None, None);
    while t0.elapsed() <= lim.max_timeout.saturating_mul(2)
        && (rb_off.is_none() || term_off.is_none())
    {
        if rb_off.is_none() && wd_readback.get().is_ok_and(|h| h) {
            rb_off = Some(t0.elapsed());
        }
        if term_off.is_none()
            && pump
                .check()
                .is_ok_and(|c| c.measured.is_some_and(|m| m < 0.01))
        {
            term_off = Some(t0.elapsed());
        }
        thread::sleep(lim.poll);
    }
    pump.apply(Duty::OFF).map_err(|e| e.to_string())?;
    let s = |d: Option<Duration>| {
        d.map_or_else(|| "never".into(), |d| format!("{:.2} s", d.as_secs_f64()))
    };
    println!("\n| Step | Measured | Limit |");
    println!("|---|---|---|");
    println!(
        "| on after the first heartbeat | {:.2} s | ≤ {:.0} s |",
        on_after.as_secs_f64(),
        lim.on_within.as_secs_f64()
    );
    println!(
        "| terminal high while on | {} | yes |",
        if high.ok { "yes" } else { "no" }
    );
    println!(
        "| readback off after the last heartbeat | {} | {:.0}–{:.0} s |",
        s(rb_off),
        lim.min_timeout.as_secs_f64(),
        lim.max_timeout.as_secs_f64()
    );
    println!(
        "| pump terminal at 0 V after | {} | with the readback (± 0.5 s) |",
        s(term_off)
    );
    let v = match (rb_off, term_off) {
        (Some(r), Some(t)) => {
            let in_range = (lim.min_timeout..=lim.max_timeout).contains(&r);
            let together = r.abs_diff(t) <= Duration::from_millis(500);
            if !in_range || !high.ok {
                Verdict::Red
            } else if !together {
                Verdict::Yellow
            } else {
                Verdict::Green
            }
        }
        _ => Verdict::Red,
    };
    println!("\n{} watchdog", v.mark());
    Ok(v)
}

/// `pwm`: the duty on pump 1, checked at the terminal every second.
fn run_pwm(lines: HatLines, duty: u8, seconds: u64, hz: u32) -> Result<Verdict, String> {
    let HatLines {
        heartbeat,
        mut wd_readback,
        pwm,
        pwm_readback,
        ..
    } = lines;
    let d = Duty::new(duty).ok_or("--duty: 0-100")?;
    let mut pump = Pump::new(pwm, pwm_readback, hz).map_err(|e| e.to_string())?;
    let hb = Heartbeat::start(heartbeat, HeartbeatConfig::HAT).map_err(|e| e.to_string())?;
    if feed_until_on(&hb, wd_readback.as_mut(), Duration::from_secs(5)).is_none() {
        println!(
            "{} the watchdog didn't switch on: run `watchdog` first",
            Verdict::Red.mark()
        );
        return Ok(Verdict::Red);
    }
    pump.apply(d).map_err(|e| e.to_string())?;
    println!("pump 1 at {duty} %, {hz} Hz, {seconds} s");
    println!("| s | at the terminal | ok |");
    println!("|---|---|---|");
    let mut ok = 0_u64;
    for i in 1..=seconds {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(1) {
            hb.cycle_ok();
            thread::sleep(Duration::from_millis(50));
        }
        let c = pump.check().map_err(|e| e.to_string())?;
        if c.ok {
            ok = ok.saturating_add(1);
        }
        println!(
            "| {i} | {} | {} |",
            c.measured
                .map_or_else(|| "unreadable".into(), |m| format!("{:.1} %", m * 100.0)),
            if c.ok { "✓" } else { "✗" }
        );
    }
    pump.apply(Duty::OFF).map_err(|e| e.to_string())?;
    let v = if ok == seconds {
        Verdict::Green
    } else if ok > 0 {
        Verdict::Yellow
    } else {
        Verdict::Red
    };
    println!("\n{} PWM: {ok} of {seconds} checks matched", v.mark());
    Ok(v)
}

/// `relay`: relay 1 on for a few seconds (its supply needs the watchdog).
fn run_relay(lines: HatLines, seconds: u64) -> Result<Verdict, String> {
    let HatLines {
        heartbeat,
        mut wd_readback,
        mut relay,
        ..
    } = lines;
    let hb = Heartbeat::start(heartbeat, HeartbeatConfig::HAT).map_err(|e| e.to_string())?;
    if feed_until_on(&hb, wd_readback.as_mut(), Duration::from_secs(5)).is_none() {
        println!(
            "{} the watchdog didn't switch on: run `watchdog` first",
            Verdict::Red.mark()
        );
        return Ok(Verdict::Red);
    }
    relay.set(true).map_err(|e| e.to_string())?;
    println!("relay 1 ON for {seconds} s: listen for the click, or measure the contact");
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(seconds) {
        hb.cycle_ok();
        thread::sleep(Duration::from_millis(50));
    }
    relay.set(false).map_err(|e| e.to_string())?;
    println!("relay 1 off (a manual check: no verdict)");
    Ok(Verdict::Green)
}

fn run(cmd: &Cmd, sim: bool) -> Result<Verdict, String> {
    // Not a HAT test: no lines to open (they belong to the running costosd).
    if let Cmd::Health { port, state_dir } = cmd {
        let addr = match health::address(*port, state_dir) {
            Ok(a) => a,
            Err(e) => {
                println!("{e}");
                return Ok(Verdict::Red);
            }
        };
        // No answer at the settings' address: costosd may have fallen
        // back to 0.0.0.0:8080 (it couldn't open that address).
        let answer = match health::check(addr) {
            Err(e) if addr != health::FALLBACK => {
                health::check(health::FALLBACK).map_err(|f| format!("{e}; {f}"))
            }
            a => a,
        };
        return Ok(match answer {
            Ok((200, body)) => {
                println!("{body}");
                Verdict::Green
            }
            Ok((code, body)) => {
                println!("{code} {body}");
                Verdict::Red
            }
            Err(e) => {
                println!("no answer: {e}");
                Verdict::Red
            }
        });
    }
    let params = |ohms: f64| SimParams {
        s1_ohms: ohms,
        ..SimParams::default()
    };
    let ohms = match cmd {
        Cmd::S1 { ohms, .. } => *ohms,
        _ => 1100.0,
    };
    let (hat, lines) = open(sim.then(|| params(ohms)))?;
    if let Some(h) = &hat {
        println!("(simulated HAT)");
        // Three sensors, one of them still at its power-on value.
        // Three sensors: one with a genuine-looking ROM, one with a clone's
        // (7Q-Tek, family B2), one still at its power-on value.
        h.set_onewire("28-0000072a9c2b", SimSensor::Value(45_250));
        h.set_onewire("28-3c01d6070cff", SimSensor::Value(12_125));
        h.set_onewire("28-00000a1b2c3d", SimSensor::PowerOnThen(48_000));
    }
    match cmd {
        Cmd::S1 { ohms, seconds } => run_s1(lines.s1, *ohms, *seconds),
        Cmd::OneWire { rounds } => run_onewire(lines.onewire, *rounds),
        Cmd::Watchdog => run_watchdog(lines, SelfTestConfig::HAT),
        Cmd::Pwm { duty, seconds, hz } => run_pwm(lines, *duty, *seconds, *hz),
        Cmd::Relay { seconds } => run_relay(lines, *seconds),
        Cmd::Health { .. } => Ok(Verdict::Green), // handled above
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let (cmd, sim) = match parse(&args) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("costos-bringup: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&cmd, sim) {
        Ok(Verdict::Red) => ExitCode::from(1),
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("costos-bringup: {e}");
            ExitCode::from(3)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn a(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn parses() {
        assert_eq!(
            parse(&a("--sim s1 --ohms 1385.1 --seconds 30")).unwrap(),
            (
                Cmd::S1 {
                    ohms: 1385.1,
                    seconds: 30
                },
                true
            )
        );
        assert_eq!(parse(&a("watchdog")).unwrap(), (Cmd::Watchdog, false));
        assert!(parse(&a("pwm --duty 101")).is_err());
        assert!(parse(&a("pwm --bogus 1")).is_err());
        assert!(parse(&a("s1 --ohms")).is_err());
        assert!(parse(&a("dance")).is_err());
    }

    #[test]
    fn statistics_and_verdicts() {
        let (m, sd, pp) = stats(&[1.0, 2.0, 3.0]).unwrap();
        assert!((m - 2.0).abs() < 1e-12 && (sd - (2.0_f64 / 3.0).sqrt()).abs() < 1e-12);
        assert!((pp - 2.0).abs() < 1e-12);
        assert!(stats(&[]).is_none());
        assert_eq!(s1_verdict(0.1, 0.2, 0.03, 0.0), Verdict::Green);
        assert_eq!(s1_verdict(0.2, 0.2, 0.0, 0.0), Verdict::Yellow);
        assert_eq!(s1_verdict(0.05, -0.7, 0.0, 0.0), Verdict::Yellow);
        assert_eq!(s1_verdict(0.05, 0.2, 0.08, 0.0), Verdict::Yellow);
        assert_eq!(s1_verdict(0.05, 0.2, 0.0, 0.005), Verdict::Yellow);
        assert_eq!(s1_verdict(0.6, 0.2, 0.0, 0.0), Verdict::Red);
        assert_eq!(s1_verdict(0.05, 0.2, 0.2, 0.0), Verdict::Red);
        assert_eq!(s1_verdict(0.05, 0.2, 0.0, 0.02), Verdict::Red);
    }

    fn fast() -> SimParams {
        SimParams {
            wd_on_after: Duration::from_millis(100),
            wd_off_after: Duration::from_millis(400),
            ..SimParams::default()
        }
    }

    /// `s1` on the simulated HAT: 1100 Ω ≈ 25.7 °C at the planning jitter
    /// (σ ≈ 0.10 K, inside the green limit).
    #[test]
    fn s1_on_the_sim() {
        let (_h, lines) = open(Some(SimParams {
            s1_ohms: 1100.0,
            ..SimParams::default()
        }))
        .unwrap();
        assert_eq!(run_s1(lines.s1, 1100.0, 4).unwrap(), Verdict::Green);
    }

    #[test]
    fn onewire_on_the_sim() {
        let (h, lines) = open(Some(fast())).unwrap();
        h.as_ref()
            .unwrap()
            .set_onewire("28-0000000000a1", SimSensor::Value(45_250));
        assert_eq!(run_onewire(lines.onewire, 1).unwrap(), Verdict::Green);
        // A clone's ROM (family B2): usable, but 🟡.
        let (h, lines) = open(Some(fast())).unwrap();
        h.as_ref()
            .unwrap()
            .set_onewire("28-3c01d6070cff", SimSensor::Value(45_250));
        assert_eq!(run_onewire(lines.onewire, 1).unwrap(), Verdict::Yellow);
        let (_h, lines) = open(Some(fast())).unwrap();
        assert_eq!(
            run_onewire(lines.onewire, 1).unwrap(),
            Verdict::Red,
            "none found"
        );
    }

    #[test]
    fn watchdog_on_the_sim() {
        let (_h, lines) = open(Some(fast())).unwrap();
        let lim = SelfTestConfig {
            on_within: Duration::from_secs(1),
            min_timeout: Duration::from_millis(200),
            max_timeout: Duration::from_millis(800),
            poll: Duration::from_millis(5),
        };
        assert_eq!(run_watchdog(lines, lim).unwrap(), Verdict::Green);
    }

    #[test]
    fn pwm_on_the_sim() {
        let (h, lines) = open(Some(fast())).unwrap();
        assert_eq!(
            run_pwm(lines, 40, 2, DEFAULT_FREQ_HZ).unwrap(),
            Verdict::Green
        );
        assert_eq!(h.unwrap().pwm().1, Duty::OFF, "back to 0 % at the end");
    }
}
