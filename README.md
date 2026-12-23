# CoSTOS

**Controller for Solar Thermal – Open Source**

CoSTOS is an open-source controller for solar thermal systems: the box that
decides when the solar pump runs, how fast, and when it has to stop to
protect the store and the collector. It runs on a Linux single-board
computer (Raspberry Pi 3, 4 or 5), is written in Rust, and is
configured completely through a web interface.

> **Status (December 2026): the software is built and tested, the
> hardware is not.** Control, safety, simulation, the daemon, the web
> interface and shadow mode (CoSTOS computing beside the existing RESOL
> controller, switching nothing) are done. The HAT (rev B) is ready to
> order and not yet bench-tested. **Don't let CoSTOS drive a real pump
> yet.** When it may, this README will say so.
>
> **Look around first:** [the project site](https://isarrider.github.io/CoSTOS/)
> shows the HAT's circuits and the board in 3D, nothing to install. Or run
> CoSTOS with a simulated sunny day, no hardware needed ([below](#code)).
>
> **New features are paused since 22 December 2026; the next step is
> shadow mode on the real system.** Until its results are in, only fixes
> go in ([what that means](docs/ARCHITECTURE.md#development-pause-shadow-mode-comes-first)).

## Why

Commercial solar controllers work, but they are closed: you can't see why
they decided something, you can't add a function, and getting data out of
them needs reverse-engineered protocols. CoSTOS is meant to be a controller
you can read, test and extend, with its data available everywhere you need
it.

The first goal is to replace a RESOL DeltaSol BX Plus in a real
installation, so that's the reference for which functions come first.

## Features

Built (✅) and planned (🔲):

- ✅ **Solar control**: ΔT pump control with hysteresis and the flow/return
  switch-off, speed control for high-efficiency pumps (PWM; PI or
  BX-like steps), start profiles, store maximum, anti-seize run and
  purge, collector and store emergency shutdown, heat quantity from a
  calibrated flow table, pump statistics.
- ✅ **Function checks**: sensor faults, ΔT too high, no circulation
  (inhibits a dead pump), night circulation, flow/return swapped, PWM
  output and watchdog self-test.
- ✅ **Sensors** on the [HAT](docs/HAT.md): the collector as a Pt1000
  (discrete ramp front end), the rest DS18B20 1-Wire probes on two buses,
  with a genuine-or-clone check and a guided two-point calibration (ice
  water, hot water). In shadow mode: the RESOL's own sensors
  over VBus through vbus2influx.
- ✅ **Web interface** for everything: live system diagram, history
  (own per-second memory, longer from VictoriaMetrics), events, and all
  settings, each change drafted, reviewed and kept as a revision; users,
  API tokens, backup, alarm mails. Looking needs no login, any change
  does. No config files to edit.
- ✅ **Data**: every value pushed to VictoriaMetrics (v1.114.0 or later)
  once per second, buffered while the database is unreachable (losslessly
  compressed, about 1.1 MB a day, kept across a restart) and backfilled
  afterwards.
- ✅ **Safety first**: outputs off by default, hardware and software
  watchdogs, plausibility checks on every sensor, and a safety layer that
  can only switch things off, never on. See
  [Safety](docs/ARCHITECTURE.md#4-safety).
- ✅ **UTC inside, your time on the screen**: CoSTOS works in UTC (no
  daylight-saving jumps; the anti-seize start and the night window are
  UTC times), and every page shows times in your browser's zone or a
  fixed one (Settings → Time display). See
  [Runtime](docs/ARCHITECTURE.md#63-runtime).
- ✅ **Settings → Diagnostics**: version and commit, uptime, the
  watchdog's self-test, heartbeat and trip, the 1-Wire fault counts per
  sensor, the clock, the metrics buffer, MQTT, the Pi's temperature and
  power, each rated 🟢🟡🔴; also as text to paste into an issue. See
  [Web interface](docs/ARCHITECTURE.md#71-pages).
- ✅ **MQTT with Home Assistant discovery**, optional and off until
  switched on in the settings: every value appears in Home Assistant as
  one "CoSTOS" device, read only; TLS with a checked certificate for a
  broker elsewhere. See
  [MQTT and Home Assistant](docs/ARCHITECTURE.md#68-mqtt-and-home-assistant),
  and [docs/home-assistant.md](docs/home-assistant.md) for a dashboard
  card and automations (alarm, inhibit, offline, manual mode left on).
- ✅ **Manual mode**: the pump off, on or at a speed for 1 min … 12 h,
  with the safety supervisor still in charge; ends by itself, not kept
  over a restart, shown as a banner. See
  [Pages](docs/ARCHITECTURE.md#71-pages).
- 🔲 A setup wizard for other installations, TLS for the web interface
  ([open work](docs/ARCHITECTURE.md#102-open-work)).

## Hardware

- Raspberry Pi 4 or Raspberry Pi 5 with its own USB-C power supply, or a
  Raspberry Pi 3 B / B+ with its micro-USB supply (should work, untested;
  [details](docs/HAT-1wire.md#raspberry-pi-3))
- The [CoSTOS HAT](docs/HAT.md), 1-Wire edition rev B (one Pt1000 for
  the collector, DS18B20s for the rest; not ordered yet). The PT edition
  (8 Pt1000) is documented but not pursued, and the software reads only
  the 1-Wire edition. Shadow mode needs no HAT at all.
- **A high-efficiency pump with a PWM input in the solar profile** (Wilo
  PWM2 / iPWM2 such as the Wilo Yonos PARA ST …/iPWM2, Grundfos profile
  C). This is a safety requirement: the pump stays permanently on 230 V
  and is started, regulated and stopped over PWM, and with the solar
  profile a missing signal means *stop*, so any failure of the Pi or the
  HAT stops the pump. A feedback output (iPWM) is recommended. Pumps with
  a heating profile or without PWM need a cut-off relay on the HAT's
  optional relay output. Details:
  [Pump requirement](docs/ARCHITECTURE.md#pump-requirement-safety)
- An independent overtemperature cut-out on the store. CoSTOS does not
  replace that.

Mains wiring belongs in the hands of a qualified electrician.

## Documentation

- [Architecture](docs/ARCHITECTURE.md): goals, safety concept, hardware,
  software structure, web interface, data export, testing and the
  migration plan.
- [Hardware needed](docs/HARDWARE.md): parts lists and build instructions,
  starting with the PWM pump output.
- [HAT](docs/HAT.md): the plug-on board that combines all of it: the
  editions compared, and which one to choose.
  - [1-Wire edition](docs/HAT-1wire.md) (1 Pt1000 + two 1-Wire buses): the
    board as it will be built, wiring, costs.
  - [PT edition](docs/HAT-PT.md) (8 Pt1000 + one 1-Wire bus, for
    installations that keep their existing sensors).
- [HAT development](docs/HAT-development.md): why the HAT is built this
  way: decisions D1–D37, the alternatives that were dropped, the
  simulations, the rev A prototype, rev B and the checks before ordering.
- [Bringing up the HAT](docs/bring-up.md): Pi configuration for the RevB
  board, the automated bench tests (`costos-bringup`), then `costosd` on the HAT
  beside the BX and on its own.
- [Reference installation](docs/installation.md): the system CoSTOS is
  built to control first.

## Code

A Cargo workspace (layout: [ARCHITECTURE 6.1](docs/ARCHITECTURE.md#61-workspace-layout)).
So far:

| Crate | What it does | Status |
|---|---|---|
| `crates/costos-core` | Control logic, `no_std`: temperature, time, sensor and duty types (the rules of ARCHITECTURE 6.1); ΔT control with the flow/return switch-off, store maximum, speed control (PI or BX-like steps), start profiles, anti-seize run and full-speed purge, and the control cycle that chains them | 🟢 milestone 1 done |
| `crates/costos-safety` | Safety supervisor, `no_std`: sensor unknown → off, collector and store emergency shutdown with hysteresis and latch, minimum off time; can only reduce the request | 🟢 milestone 1 done |
| `crates/costos-replay` | PC tool: replays recorded BX Plus days (`tests/replay`) through the control and lists where CoSTOS decides differently | 🟢 |
| `crates/costos-cycle` | One control second, `no_std`: sensor offsets, plausible ranges, control chain, inhibit, safety supervisor, plausibility checks, heat counter. The daemon and the simulation both call it | 🟢 |
| `crates/costos-sim` | Thermal model of the reference solar loop and closed-loop scenario tests of the whole control second (sunny, cloudy, stagnation, sensor faults and offsets, stuck pump, restarts) | 🟢 milestone 2 done |
| `crates/costos-pt1000` | Pt1000 measurement for the discrete HAT front end: GPIO pulse timestamps to °C (outlier rejection, exact comparator-ramp model, self-test calibration from two or three references, Callendar–Van Dusen), checked against the board's ngspice netlist; jitter example | 🟢 ready for the bench test |
| `crates/costos-hal` | The HAT's hardware layer: every line behind small traits, implemented for Linux (GPIO character device with kernel edge timestamps, sysfs PWM, kernel 1-Wire with bulk conversion) and as a simulated HAT; the S1 reader (reference calibration every few seconds), the 1-Wire reader (power-on value, jumps, CRC), the DS18B20 genuine/clone check (ROM and scratchpad only), pump PWM with readback check, the heartbeat that only beats while control cycles succeed, and the watchdog self-test | 🟢 waiting for the board |
| `crates/costos-bringup` | Bench tests of a new HAT with 🟢🟡🔴 verdicts: S1 against a resistor, the 1-Wire sensors and their map, the watchdog with the pump terminal, the PWM, the relay; all also with `--sim` ([bring-up](docs/bring-up.md)) | 🟢 waiting for the board |
| `crates/costos-web` | The web interface: server-rendered pages (maud, axum), live system diagram over Server-Sent Events with htmx, JSON API, its own per-second history in memory with charts (`/history`, `/api/history`), longer ranges read from VictoriaMetrics (`/api/history/long`), the event log, every settings page, manual mode, diagnostics, users and login (Argon2id, first user with a one-time setup code from the log, sessions, CSRF, guessing guard), API tokens, backup; assets embedded, no JavaScript build | 🟢 done except the setup wizard |
| `crates/costos-config` | The settings document (strict JSON, validated by the control crates' own checks), generic and reference defaults ([`reference.json`](crates/costos-config/reference.json)), revision store with atomic writes, author, draft → review → apply, field-by-field diff, restore and fallback; `costosd` uses a new revision from its next control second | 🟢 |
| `crates/costosd` | The daemon: settings, counters and latched alarms from the state directory (an inhibited pump stays off across restarts until acknowledged on Settings → Alarms), the control loop against a backend (the simulator; the BX's values from vbus2influx for **shadow mode** with a second-by-second comparison; or the HAT, the default, beside the BX with `--hat --shadow`), the VictoriaMetrics push with its buffer, alarm mails, MQTT, status lines, logged interventions, alarms and differences to the BX; Docker image `ghcr.io/isarrider/costos` | 🟢 shadow mode ready, HAT backend waiting for the board |
| `crates/costos-fuzz` | A small mutation fuzzer on stable Rust (tests only): every crate fuzzes its parsers of outside input with it, a few thousand inputs in each `cargo test`, millions on request ([ARCHITECTURE 8.5](docs/ARCHITECTURE.md#85-fuzzing-costos-fuzz)); `tools/soak/` runs the daemon through a simulated year (8.6), `tools/crash/` kills it hundreds of times mid-write and checks every file comes back whole (8.10) | 🟢 |
| `tools/sim` | ngspice circuit simulations of the HAT, and the Python yield simulation (ARCHITECTURE 8.2) | 🟢 |
| `tools/fab` | HAT check and JLCPCB order files with KiCad 7: DRC, ground rules, BOM against the board, Gerbers/drill/BOM/placement; CI job "HAT check" on every upload ([HAT-development 4.2](docs/HAT-development.md)) | 🟢 |
| `tools/flow` | Recheck of the flow table from the store's energy balance, with the hot-water draws found in the store's own temperatures ([ARCHITECTURE 8.4](docs/ARCHITECTURE.md)) | 🟢 |
| `tools/grafana` | A Grafana dashboard for the `costos_*` series in VictoriaMetrics (temperatures, pump against the BX, ΔT with its setpoints, control and safety timeline, heat and store content, daily totals, shadow mode, watchdog and 1-Wire health); `make_dashboard.py` builds it, `check_dashboard.py` runs every query against a VictoriaMetrics ([ARCHITECTURE 6.5](docs/ARCHITECTURE.md#65-victoriametrics-push-and-buffering)) | 🟢 |
| `tools/rehearsal` | Shadow mode rehearsed: a stand-in for vbus2influx with the recorded days, every fault it can have against the Docker image, and whole days with a sped-up clock against the replay ([ARCHITECTURE 8.11](docs/ARCHITECTURE.md#811-shadow-mode-rehearsal-toolsrehearsal)) | 🟢 |
| `hardware/hat` | The two HAT boards: KiCad projects, simulations and the finished JLCPCB order files ([README](hardware/hat/README.md)) | 🟡 ready to order |
| `hardware/workbench` | The HAT Workbench: every circuit with its calculations, costs and the board in 3D, as a web page ([open it](https://isarrider.github.io/CoSTOS/workbench/), [README](hardware/workbench/README.md)); the generator the boards come from | 🟢 |
| `site`, `tools/site` | The project site and its build; it fails when the Workbench shows another board than `hardware/hat` ([README](site/README.md)) | 🟢 |
| `tools/shadow` | Shadow mode evaluated: reads the daemon's log, sorts every difference to the BX into expected or not, counts the days and says 🟢🟡🔴 whether the changeover can come ([ARCHITECTURE 9](docs/ARCHITECTURE.md#running-shadow-mode)) | 🟢 |
| `tools/deps` | The monthly dependency report: Rust, direct and indirect crates, GitHub Actions and the Docker base image against their newest versions, as an issue on the 1st of each month (workflow *Dependency report*, [ARCHITECTURE 8.9](docs/ARCHITECTURE.md#89-dependency-check-cargo-deny)); no pull requests | 🟢 |

```sh
cargo test --workspace                                   # unit, property, replay and simulation tests
cargo clippy --workspace --all-targets -- -D warnings    # lints as in CI
cargo mutants -p costos-safety                           # mutation testing (ARCHITECTURE 8.8)
cargo deny check                                         # advisories, licences, sources (8.9)
python3 tools/deps/report.py                            # what is out of date (8.9, monthly in CI)
cargo run --release -p costosd -- --state-dir /tmp/costos --sim --days 3 --status-every 3600
                                                         # three simulated days through the daemon
cargo run --release -p costosd -- --state-dir /tmp/costos --shadow http://localhost:11110/
                                                         # shadow mode against vbus2influx
```

**Try it without hardware** (Docker, nothing to check out): a simulated
July day at 300 times the speed, with the real web interface on
<http://localhost:8080/>. It starts at night; the pump starts after about
two minutes. Ctrl+C ends it.

```sh
docker run --rm -p 8080:8080 ghcr.io/isarrider/costos --sim --speed 300 --days 30
```

**Shadow mode as a container** next to vbus2influx (details and the
expected differences to the BX: [ARCHITECTURE 9](docs/ARCHITECTURE.md#running-shadow-mode)):

```sh
docker volume create costos   # once: the state (settings, counters, alarms)
docker run -d --name costos --restart unless-stopped --network host \
  -v costos:/data \
  ghcr.io/isarrider/costos --shadow http://localhost:11110/
```

Shadow mode needs no hardware access, so the container can also run
with `--read-only --cap-drop ALL --security-opt no-new-privileges`
(CoSTOS writes only to `/data`). How the image behaves (time zone,
stop, restart, unclean stop, health check, a vanishing vbus2influx):
[ARCHITECTURE 8.7](docs/ARCHITECTURE.md#87-container-test).

Then open `http://<pi>:8080/` (port taken: the log says which of 8081 to
8089 it uses) for the live overview, readable without a
login; `http://<pi>:8080/history` shows charts of the last hours from
CoSTOS's own memory (7 days kept by default, packed to about 0.1–0.5 MB
a day), and `/api/history?seconds=3600` gives the same data as JSON.
With VictoriaMetrics set up (Settings → Installation), the same page also
offers 90 days and a year, read from VictoriaMetrics (read only, with the
metrics token; behind vmauth that token needs read rights too).
`/events` lists what happened (the pump on and off, alarms, safety
interventions, sensor faults, differences to the BX, settings changes
and who made them, starts and stops), newest first and filtered by kind;
`/api/events?since=N` gives the same as JSON. For more than looking (reading the
settings, acknowledging alarms from Home Assistant), Settings → API
tokens makes a token per integration, revocable. The header switches between
light, dark and auto.

**Settings** (login; the first user is made with a setup code from
`docker logs costos 2>&1 | grep setup`): **Installation** holds the web
address, the history days, the VictoriaMetrics address and its token
(pushing the `costos_*` series next to the `vbus2influx_*` ones,
[ARCHITECTURE 6.5](docs/ARCHITECTURE.md#65-victoriametrics-push-and-buffering))
and the PWM frequency; **Sensors** says which 1-Wire probe is which,
with its offset and a genuine-or-clone check; **System** holds the
control: when the pump runs (ΔT), its speed and start profile, the store
maximum, the anti-seize run, the emergency limits and the plausibility
checks, each with its unit, range and the reference value, and the
store's size and shape, which the overview draws; **Integrations** sends
alarm mails (off by default; a test-mail button checks the server);
**Backup** downloads one file with the settings, users, API tokens and
counters, to keep on another machine for a dead SD card (moving to a new
card is easier by copying the Docker volume, see
[bring-up](docs/bring-up.md)). Every change is saved as a
draft, reviewed and applied as a numbered revision; one that CoSTOS can
only read at a start makes it restart by itself.

`/data` must be mounted (settings, counters, latched alarms, users).
vbus2influx elsewhere: its address in the URL.

CI also builds `costos-core`, `costos-safety` and `costos-cycle` for a
bare-metal RISC-V target, so they stay free of `std`.

## Contributing

Please read [CONTRIBUTING.md](CONTRIBUTING.md) first, whether you are a
person or an AI assistant: the rules for the control and safety code
(`no_std`, no panics, the supervisor only reduces), comments, tests,
commits and docs.

## Related

- [vbus2influx](https://github.com/isarrider/vbus2influx): reads a RESOL
  controller over VBus and pushes the data to InfluxDB/VictoriaMetrics.
  CoSTOS uses the same metric names (with the prefix `costos`), so
  dashboards carry over.

## License

[MIT](LICENSE)
