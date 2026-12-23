# CoSTOS architecture

Status (22 Dec 2026): **the software is built, the hardware is not yet.**
The control and safety crates, the simulation, the daemon with its
VictoriaMetrics push, the web interface with every settings page, shadow
mode against the BX and the HAT backend exist and are tested (section 10).
Waiting: the RevB board (ready to order, 10.2 H3), its bench test, the DS18B20s,
and weeks of shadow mode on the real system before the switch-over (9).
MQTT with Home Assistant discovery is built (6.8, off until switched on).
Manual mode is built (7.1, 21 Dec).
Not built: the setup wizard (10.2).
**New features are paused since 22 Dec 2026: shadow mode on the real
system comes first (section 9, "Development pause").** Each section says
what is implemented and what is still a plan; where the two differ, the
"Implemented" notes are right.

CoSTOS is an open-source controller for solar thermal systems. It runs on a
Raspberry Pi 4 or 5 (a Pi 3 B / B+ should work too), is written in
Rust, and is meant to **replace** a commercial controller. The reference
system is the one it replaces: a RESOL DeltaSol BX Plus that is read today by
[vbus2influx](https://github.com/isarrider/vbus2influx).

This document covers what CoSTOS has to do, how the hardware and software are
split up, how safety works, and how to move from the RESOL controller to
CoSTOS without risking the system.

---

## 1. Goals and non-goals

### Goals

- Take over everything the DeltaSol BX Plus does in this installation: ΔT
  pump control with speed control, store limits, collector protection
  functions and heat quantity metering.
- Be **fail-safe**. A software crash, hang, power loss or sensor fault must
  never leave a pump running or switched off in a dangerous state.
- Keep the control logic **pure and testable**: no I/O in the control code,
  so it can run against a simulator, against recorded data and in CI.
- Be **observable**: every input, decision and output is pushed to
  **VictoriaMetrics** once per second, and buffered locally while the
  database is unreachable, so no data is lost (section 6.5). The HTTP API
  and, optionally, MQTT expose the live state too.
- Make **everything configurable in the web interface**: status, sensors,
  outputs, control functions, integrations and users. No config files to
  edit by hand. Sensors, outputs and functions are wired up in config, not
  in code, and the web interface is the editor for that config (section 7).
  **Nothing for production on the command line** (decided 2026-12-08):
  a running installation is set up entirely in the web interface; the
  only option is `--state-dir`, which the Docker image sets, and without
  further flags `costosd` runs the HAT. Recovery goes through files in the
  state directory (a lost password: delete `users.json`, 7.5), not
  through commands (`acknowledge-alarms`, `clock-set`; `costosd --help`).
  Done in W4 (2026-12-14). **Bring-up and development keep their flags**: the
  simulator (`--sim`, `--days`, `--speed` …, `--hat-sim`), shadowing the
  BX through vbus2influx (`--shadow`, `--vbus-*`, also beside the HAT
  before the changeover), `--no-watchdog-test`, `--status-every`. The
  production options `costosd` had (metrics, history, web address,
  1-Wire map, PWM, acknowledging alarms, the settings commands) existed
  only because the interface couldn't change anything yet; they moved
  into the web interface (10.2, W2–W5) and were removed (W4).
- **Only looking needs no login** (decided 2026-12-08): the pages and
  endpoints that only show something (overview, history, events, the
  live updates, `/api/status`, `/api/history`, and `/healthz` for
  monitors: Docker's `HEALTHCHECK` asks it through `costos-bringup
  health`, 503 when no control second came for 10 s) are open to
  everyone who can reach the device; everything that changes something,
  and every settings page (they hold credentials), needs a logged-in
  user (7.5). The only other open pages are the ones that lead to a
  login: `/login` and `/setup` (the latter only with the setup code).

### Non-goals (for now)

- Space-heating circuits, mixers, heat pump or boiler demand. The BX Plus
  can do these. CoSTOS starts with the solar side only.
- A display and buttons on the device (general rule). The UI is a web
  page, plus (optional) Home Assistant over MQTT; the device itself only
  has status LEDs: power, watchdog, pump and relay, all hardware-driven
  (HAT-1wire 4.8).
- Wi-Fi (general rule). CoSTOS connects over **wired Ethernet**; whatever
  platform it runs on must have an Ethernet port.
- Certification. CoSTOS is a hobby project. Mains wiring is done by a
  qualified electrician, and the hardware safety devices described in
  section 4 are not optional.

---

## 2. What the controller replaces

The DeltaSol BX Plus has 8 Pt1000/Pt500/KTY sensor inputs (plus one impulse
input for a V40 flowmeter), 4 semiconductor relays for speed control, 1
potential-free relay and 2 PWM outputs (512 Hz, about 11 V, switchable to
0–10 V).

The vbus2influx data shows which of these are used here. That list is
written down in [`docs/installation.md`](installation.md) (its open points
at the end): sensor positions (collector, store bottom, store top, flow,
return, …), which relay drives which pump, the pump model and its PWM
profile.
This is the **acceptance spec**. CoSTOS is done when it reproduces the BX
Plus behaviour for this installation.

---

## 3. System overview

```
             ┌─────────────────────── Raspberry Pi 3 / 4 / 5 + HAT ─────────────────────────┐
             │                                                                               │
 S1 Pt1000 ─►│  S1 reader (ramp front end, ┌──────────────┐    ┌──────────────┐               │
 (collector) │  GPIO edge timestamps)  ──► │ control core │──► │  safety      │──► pump ──────┼──► PWM (watchdog-gated) ──► HE pump (230 V permanent)
 S2–S10      │  1-Wire reader (two w1  ──► │ (pure Rust)  │    │  supervisor  │    + readback ├──► optional relay (REL1, REL2)
 DS18B20 ───►│  buses, kernel w1_therm)    └──────────────┘    └──────────────┘               │
 (or VBus) ─►│  (shadow: the BX's values        │                    │                        │
             │   from vbus2influx)              ▼                    ▼                        │
             │                         state + events ───► VictoriaMetrics push, web interface│
             │                                              (HTTP, SSE, JSON), e-mail         │
             │  systemd/Docker restart ◄── stall guard     HAT watchdog ◄── heartbeat (GPIO)  │
             └───────────────────────────────────────────────────────────────────────────────┘
                     │
                     └── outside the Pi: the HAT's hardware watchdog forces the PWM low
                         without a heartbeat; relay outputs default to OFF
```

The loop is one `costos_cycle::step` per second (`costos-cycle`), the
same function the simulation runs; the daemon around it is `costosd`
(6.3). The pump's flow is estimated from its speed (a calibrated table,
8.4), there is no flowmeter input.

The control loop runs at **1 Hz**. Solar thermal systems are slow, so 1 Hz
is plenty, and a fixed rate keeps timing behaviour easy to reason about.

---

## 4. Safety

Safety comes in layers. Each layer assumes the one above it can fail.

### 4.1 Hardware layer (independent of software)

| Measure | Why |
|---|---|
| **Outputs default to OFF**: relay/SSR boards that switch off when the GPIO floats, plus pull-downs; PWM outputs pulled low (= stop for solar-profile pumps) | A booting, crashed or unpowered SBC must not switch pumps on. With a permanently powered solar pump (5.6 option A) the PWM line is the only stop path, so it is gated by the external watchdog too. |
| **Output enable via an external watchdog**: a charge pump into a capacitor (the HAT's choice, D24) or a retriggerable monostable, which only enables the output stage while the SBC toggles a heartbeat GPIO | Covers a hung kernel or a GPIO stuck high, which the internal watchdog can miss. |
| **SoC hardware watchdog** (`/dev/watchdog`) | Reboots a hung system. |
| **Independent overtemperature cut-out** on the store (capillary thermostat in series with the solar pump) | Last line of defence that does not depend on CoSTOS at all. Many systems already have one. Check. |
| **Manual changeover switch** RESOL ↔ CoSTOS per output (during migration) | Lets you fall back to the RESOL controller in seconds. See section 9. |

### 4.2 Software layer

The **safety supervisor** is a separate module that sits between the
control core and the outputs. It can only **reduce** what the core asks for
(force OFF, cap speed). It can never switch something on. It enforces:

- **Unknown sensor → safe state**: a sensor without a valid value counts
  as *unknown*, never as "cold", and the outputs that depend on it go to
  their safe state.
- **Emergency store shutdown** (95 °C, configurable only lower), checked
  against the hottest store sensor.
- **Collector emergency shutdown**: at about 130 °C (configurable only
  lower) the solar pump is forced OFF. Pumping into a stagnating
  collector can flash the fluid to steam and damage the system. This is
  the main case where "pump ON" is the dangerous state, which is why the
  safe state is defined per output and not as "everything off".
- Both emergencies **latch** and release only after cooling by a
  hysteresis (10 K by default). **After a start or restart of the
  daemon both start latched**, and a cool system releases them in the
  first cycle. So a restart while the collector is still cooling down
  from stagnation (inside the hysteresis band) can't restart the pump
  early, without having to store the latch on disk.
- **Output-specific safe states** from config (normally OFF).
- **Minimum off time** and **switching rate limits**, to protect relays
  and pumps.

Not everything that protects the system can sit in the supervisor,
because it may only switch off. Who does what:

| Protection | Where | Why there |
|---|---|---|
| Open, short, CRC error, power-on value, stale, jump (5.1) | Hardware layer (`costos-hal`) and daemon | Only they see the chip's fault bits and the reading times; they hand the core a fault instead of a value |
| Plausible range per sensor role (6.1 rule 18) | Core (`PlausibleRange`), applied before any function sees a reading | One place, the same for control and supervisor |
| Unknown sensor → off | Control functions **and** supervisor | Defence in depth: either one alone stops the pump |
| Store maximum (60–85 °C) | Control function (6.2) | Stops *loading*; an ordinary limit, not an emergency |
| Store and collector emergency | Supervisor | Must hold whatever the control logic does |
| Minimum **run** time | Control function | Keeping a pump *on* is not a reduction, so the supervisor can't enforce it |
| Minimum **off** time, switching rate | Supervisor | Holding a pump *off* is a reduction |
| Process hangs or crashes | Hardware watchdog on the HAT (4.1) | Software can't protect against itself |

If the supervisor itself panics, the process exits, the heartbeat stops and
the hardware layer turns everything off.

**Heartbeat for the HAT's watchdog** ([HAT-1wire 4.6](HAT-1wire.md#46-hardware-watchdog),
D24): a small task toggles GPIO 24 every 25 ms (about 20 Hz), but only
while the last control cycle (sensors read, decision made, outputs
written) succeeded less than about 1 s ago. So a hung control loop stops
the heartbeat even when the rest of the process still runs, and a crash
stops it anyway. The HAT's watchdog (rev B: a capacitor pumped by the
heartbeat, read by an LM393 Schmitt trigger, HAT-1wire 4.6) only stays
on with a heartbeat of the right speed: a pin that is stuck, or toggled
in a 1 kHz loop, does not hold it (simulated). Hardware PWM must never
drive the heartbeat, because it keeps running when the software hangs.
Linux stalls of a few seconds do not trip it; after the heartbeat stops,
the relay supply goes off after about 6 s and the pump output after about
7 s, which is enough because the watchdog only ever switches off.

### 4.3 Process layer

- systemd service with `WatchdogSec=`. The main loop calls `sd_notify` only
  after a complete control cycle has succeeded (sensors read → decision →
  outputs written).
- `panic = "abort"` in release builds, so a panic in any task ends the
  process, and systemd and the watchdog take over.
- On start, outputs stay OFF until a full set of valid sensor readings is
  available.

---

## 5. Hardware

### 5.1 Temperature measurement

Two sensor types are supported, and can be mixed freely: **Pt1000** (the
existing RESOL sensors) and **DS18x20** 1-Wire sensors. Both implement the
same `TemperatureInput` trait, so the control core doesn't know or care
which type a reading came from. A reading is always `Ok(°C)` or a typed
fault (`OpenCircuit`, `ShortCircuit`, `OutOfRange`, `Stale`, `CrcError`,
`Missing`, …), never a magic number.

| | Pt1000 | DS18x20 |
|---|---|---|
| Principle | Platinum resistor, 1000 Ω at 0 °C, +3.85 Ω/K | Digital sensor with its own ADC, 1-Wire bus |
| Range | −50 … +250 °C in practice (sensor and cable decide) | **−55 … +125 °C** |
| Use for | **Collector** (stagnation can exceed 200 °C), anything hot | Store, return, heating circuits, room, outdoor |
| Wiring | One input (2 wires) per sensor | Many sensors on one bus (3 wires), each with a unique 64-bit ID |
| Interface | LTC2983 (up to 9 sensors per chip) or MAX31865 (one per sensor), on SPI | Kernel `w1` bus via GPIO, or a DS2482 I²C bridge |
| Identification | By input number | By ROM ID, found with a bus scan |

The controller enforces the range: a function role has a maximum expected
temperature (the collector up to 250 °C, for example), and the web interface
refuses to assign a sensor whose range is too small for that role. A
DS18x20 can't be the collector sensor.

#### Pt1000

Existing Pt1000 sensors (from a commercial controller such as the RESOL)
are reused as they are.

- **Recommended: LTC2983** multi-sensor temperature measurement chip, on
  SPI (used on the HAT's PT edition). Up to 9 independent 2-wire Pt1000s
  per chip: each sensor uses two of its 20 inputs, and one shared 0.1 %
  sense resistor serves all of them, measured ratiometrically. It
  generates the excitation current, linearises Pt1000 itself, reports °C
  and a fault code per sensor (open, short, out of range), and its
  buffered inputs take series protection resistors without distorting the
  reading. The "18 RTDs in a series stack" wiring from Analog Devices'
  design note is not used: one broken cable would stop every sensor.
- **For a single Pt1000: MAX31865** RTD-to-digital converter (the
  collector input of the HAT's 1-Wire edition, or a breakout board on the
  bench). It measures ratiometrically against a reference resistor (430 Ω
  for Pt100 boards, **4.3 kΩ for Pt1000**, so check the board), has
  built-in open/short detection and ±45 V inputs, and is cheap. One chip
  select per channel.
- Considered and documented as alternatives: 8 × MAX31865 behind a
  chip-select decoder, and multi-channel ADCs (2 × ADS124S08, 2 ×
  AD7124-8), where fault detection, linearisation and input protection
  are left to the board and the software. Comparison:
  [HAT-development.md 4](HAT-development.md#4-pt-edition-choice-of-measuring-chip-d13).
- Collector sensor cables are long and outdoors, so add surge protection on
  that input (RESOL sells an SP10 for exactly this).
- Calibration: a per-sensor offset in the settings (implemented in
  `costos-cycle`), checked against the RESOL readings during shadow mode
  (section 9). With 2-wire sensors the cable resistance adds to the
  reading (roughly 0.3 K for 2 × 25 m of 0.75 mm²), and the offset
  compensates for that. With the discrete front end (HAT D26, D27) an
  optional two-point calibration per channel comes on top (10.2, SW11).

#### Accuracy budget

What each sensor needs (written for the all-Pt1000 build; the column
"with the 1-Wire edition" is the build chosen, D31), so the front end is designed for the right
numbers (HAT-development 4.1 turns this into the reference resistors,
D27). Most of it is about **stability and the difference between two
sensors**, not absolute accuracy: a constant error is calibrated out with
the offset, as the 8 K of S1 already is (8.4). 🟢 easy, 🟡 needs care.

| Sensor | Decides | What matters | Needed | With the 1-Wire edition (S1 Pt1000, S2–S10 DS18B20) | Rating |
|---|---|---|---|---|---|
| S1 collector (roof) | ΔT on/off (5 K / 2 K), emergency stop 130 °C | **Relative**: stable, and the difference to S2; absolute only for the emergency stop, which has a wide margin | Stable to ±0.5 K; absolute ±2 K is enough (the mounting error is 8 K anyway, 8.4) | Pt1000 class B through the HAT front end: noise 0.10–0.17 K (simulated); the offset takes the mounting error | 🟢 |
| S2 store bottom | ΔT reference, store maximum | The difference to S1 | ±0.5 K | genuine DS18B20: ±0.5 K worst case (datasheet, −10…85 °C), typically ±0.2 K; a Pt1000 against a DS18B20, so check the pair once (below) | 🟢 |
| S3 store top | Store emergency 95 °C, display | **Absolute** | ±1 K | DS18B20 ±0.5 K (above 85 °C ±2 K by the datasheet, still enough for 95 °C) | 🟢 |
| S4 / S5 flow / return | Heat counter, switch-off at S4 − S5 ≤ 2 K, "no circulation" | **Relative: the difference between the two**: on a 15–20 K spread, 0.3 K is already 2 % of the heat, and a pair offset moves the 2 K switch-off | **±0.2 K against each other** | two DS18B20 at ±0.5 K each could be 1 K apart: **calibrate the pair** (below), then ±0.1 K; a clone (B2: −0.5 K typical) can't hold it | 🟡 the hardest |
| S6–S10 heating, fresh water | Display, heat flows (measured only) | Pairs for the differences (S6 − S7, S10 − S9) | ±0.5 K | DS18B20, calibrated like S4/S5 where a difference is shown | 🟢 |
| All | Speed control (PI on ΔT) | Resolution and noise | 0.1 K, noise below ±0.1 K | DS18B20 0.125 K steps at the default 11 bit (5.1), 0.0625 K at 12 bit, which still fits one conversion per second (750 ms); noise ≈ 1 step | 🟢 |

**Absolute or relative?** Almost everything CoSTOS decides is a
difference (ΔT on/off, S4 − S5, the heat counter, the speed control), so
**relative accuracy and stability** count; a constant offset is fixed in
the settings once. Absolute accuracy only counts at the limits (collector
130 °C, store 95 °C), and those have margins of several kelvin. **Roof
vs basement:** the roof sensor (S1) needs stability more than precision,
because its 8 K mounting error dwarfs any electronics error and its
switch thresholds are 2 and 5 K; the basement pair S4/S5 is where 0.2 K
matters.

**Calibrating** (Settings → Sensors → Calibrate, 10.2 SW11): before
fitting, all probes together in ice water, then in hot water; CoSTOS works
out a gain and an offset for each, so they agree at both ends and in
between. With one bath only, the offsets. The steps are in bring-up 3.2.
For S4 and S5 it matters most: their difference is the heat, and only a
calibrated pair shows whether 8.1's "S4 reads above S5 at night" is real.
Genuine probes keep their calibration for years, so it is done once.

The sensor itself sets the floor for a Pt1000: class B is ±(0.3 + 0.005·|t|)
K, ±0.8 K at 100 °C. Roof and basement Pt1000s differ mainly by the
cable: the roof cable adds about 0.3 K of resistance (an offset) and picks
up interference (filtering and protection). The recording shows how much
the S4/S5 pair matters: at night, hours after the last run, the BX reads
S4 0.4–1.0 K above S5 (8.1); as a pure sensor error that would be about
4 % of the heat counter.

**The software side of the comparator-ramp front end** (Gemini's Rev D,
HAT-development 4.2) is `crates/costos-pt1000`: GPIO edge timestamps →
whole periods → outliers rejected → duty → exact ramp model inverted
→ minus the 50 Ω series resistance → Callendar–Van Dusen → °C, with a
self-test calibration in every round from two or three references.
Against Gemini's own ngspice netlist: 0.03 K with three references,
0.25 K with two on the nominal circuit (more over the part tolerances,
hence the third reference, HAT D30). What Linux timestamp jitter
costs, from `cargo run -p costos-pt1000 --example jitter`:

| Interrupt jitter σ | RMS error, 0.5 s window | RMS error, 1 s window | Rating |
|---|---|---|---|
| 5 µs | 0.04 K | 0.03 K | 🟢 |
| 20 µs | 0.18 K | 0.12 K | 🟢 |
| 50 µs | 0.46 K | 0.31 K | 🟡 |
| 100 µs | 0.92 K | 0.62 K | 🔴 for S4/S5 |

The bench test on the 2× prototype has to show which row the Pi 4 and
Pi 5 are in under load: `costos-bringup s1 --ohms R` (bring-up 3.4).

**Where the noise of a reading comes from, and the averaging**
(`cargo run --release -p costos-pt1000 --example s1_noise_split`: the
reader's real window sequence, 350 ms = 25 periods per window, 20 µs
jitter, 1 % late interrupts):

| Reading | 25 °C | 100 °C | 200 °C | Delay | Rating |
|---|---|---|---|---|---|
| one sensor window, newest references (first version) | 0.17 K | 0.24 K | 0.27 K | — | 🟡 |
| … with perfect references (the sensor window's share) | 0.12 K | 0.16 K | 0.22 K | — | — |
| … with a perfect sensor window (the calibration's share) | 0.11 K | 0.17 K | 0.16 K | — | — |
| A: mean of the last 2 sensor windows | 0.14 K | 0.19 K | 0.21 K | +0.4 s | 🟡 |
| **A + D4: and each reference over its last 4** (built) | **0.10 K** | **0.14 K** | **0.17 K** | +0.4 s; references ≈ 3.5 s | 🟢 |
| A + D8 | 0.10 K | 0.13 K | 0.16 K | references ≈ 8 s | 🟢 no gain worth it |
| A4 + D8: last 4 sensor windows, references over 8 | 0.07 K | 0.10 K | 0.12 K | ≈ 2.6 s span; references ≈ 9 s | 🟢 the fallback (below) |
| B: A + D4 with 700 ms windows | 0.07 K | 0.10 K | 0.12 K | ≈ 2.2 s span; a sensor value only every 1.5 s | 🟡 not chosen |

The two shares add as squares, so averaging only the sensor windows (A)
gains ÷ 1.2, not ÷ √2: two neighbouring sensor windows share two of
their three reference measurements. Averaging the references too (D)
takes the rest. The reference delay only follows the board's
temperature drift, which takes minutes. On the simulated HAT through the
whole reader (bring-up 3.4): 0.105 / 0.145 / 0.179 K, the mean within
0.05 K.

**Longer windows (B) vs more averaging (decided 2026-12-08).** The noise
depends only on how many ramp periods go into one reading, so 700 ms
windows and twice as many averaged 350 ms windows give the same σ and
about the same delay. B would also halve the update rate, make four
reference measurements span about 14 s (over `ref_max_age`), and let one
failed window leave a 3 s gap, longer than the 2 s glitch hold. So: A +
D4 stays as built; **if `costos-bringup s1` on the real Pi lands in the
50 µs row** (σ above 0.15 K at room temperature), the fallback is A4 + D8:
`S1Config::REV_B` `sensor_avg: 4`, `ref_avg: 8`, `ref_max_age` 10 → 20 s.
0.10 K is already the display's resolution and the control decides on
ΔT with several K of hysteresis, so there is nothing to gain before
that.

**Glitches are not faults.** At 1 % late interrupts a window sometimes
keeps fewer than the 20 periods the decoder needs. The reader keeps the
last good reading for up to 2 s through such a window (and skips a
failed reference window, whose older measurements stay valid), because
the safety supervisor stops the pump on any sensor fault for at least
the 60 s minimum off time. Open and short are reported from the window
that sees them; 1-Wire does the same for CRC errors, power-on values and
unconfirmed jumps (3 s), but not for a missing sensor.
- Faults: the LTC2983 and the MAX31865 both detect open and short
  circuits directly. Values outside the plausible range count as faults
  too.

#### DS18x20 (1-Wire)

- **Supported chips**: the whole family — DS18S20/DS1820 (9-bit, family
  code `10`), DS18B20 (9–12-bit, `28`) and DS1822 (`22`). The family code
  in the ROM ID tells the driver which chip it is talking to.
- **Bus master**, choose one per bus:
  - **Kernel `w1-gpio`** on a GPIO pin with a 4.7 kΩ pull-up
    (`dtoverlay=w1-gpio`). Simple, no extra chip. CoSTOS reads `/sys/bus/w1/devices/<id>/temperature`.
  - **DS2482-100/-800** I²C-to-1-Wire bridge (1 or 8 buses). Active pull-up
    and proper timing in hardware, so it copes much better with long cables
    and many sensors. Recommended for anything beyond a few metres. CoSTOS
    talks to it directly over `/dev/i2c-N`.
- **Powered mode only** (VDD connected). Parasite power is not supported:
  it is unreliable at high temperatures and with several sensors converting
  at once.
- **Timing**: a 12-bit conversion takes up to 750 ms per sensor. Sensors
  are read in a separate task with **one simultaneous conversion for all
  sensors on a bus** ("Convert T" to all, wait once, then read each), so
  the whole bus refreshes about once per second regardless of the number of
  sensors. 11-bit (0.125 K, 375 ms) is the default; that is more than
  precise enough and halves the conversion time. The control loop uses the
  latest reading, and a reading older than a few seconds counts as `Stale`.
- **Faults** specific to 1-Wire, all treated as sensor faults:
  - CRC error on the scratchpad (one retry, then fault).
  - Sensor missing from the bus (cable, connector).
  - **85.0 °C power-on value**: the DS18x20 reports exactly 85 °C if it was
    reset and never converted (typically a power glitch). CoSTOS checks the
    scratchpad state and treats this reading as a fault instead of a real
    85 °C. This matters, because 85 °C is a realistic store temperature.
  - −127 °C / all bits set: bus read failure.
  - Implausible jump between two readings (faster than the water can
    change temperature): treated like a CRC error.
- **Every glitch is counted**, per sensor and kind
  (`costos_sensor_errors_total{sensor="…",kind="crc|missing|power_on|read|jump"}`
  in VictoriaMetrics, and a counter per sensor on the Hardware page). A
  retried glitch is invisible to the control loop, but a rising counter
  shows a marginal cable or connector long before the sensor fails.
- **Topology**: one line per bus (daisy chain), not a star of separate
  cables per sensor; stubs to each sensor kept short.
- Clone chips are common and sometimes behave differently (conversion
  time, power-on value). The bus scan shows the chip type, and the driver
  is tested against a few known clones.

### 5.2 Switching outputs

- **High-efficiency PWM pumps stay permanently on 230 V** and are switched
  over PWM only (5.6). Relays are optional: a cut-off relay (5.6 option C),
  a heating-profile pump, a valve or an old on/off pump need one: DIN-rail
  **solid-state relays** (zero-crossing) or mechanical relay modules with
  suitable ratings and a fuse per output, in a proper enclosure. Speed control by switching mains in bursts (the way the
  BX Plus semiconductor relays do it) only applies to old standard pumps.
  Modern high-efficiency pumps are controlled over PWM instead.
- **PWM for high-efficiency pumps**: see 5.3.
- Optional 0–10 V output via a DAC or PWM low-pass, if a pump needs it.

### 5.3 PWM pump outputs

High-efficiency circulators (Grundfos UPM3, Wilo Yonos PARA / Para iPWM and
similar) get mains power **and** a low-voltage PWM signal that sets the
speed. Most also send a PWM feedback signal back.

#### What the pump expects

| | Grundfos UPM3 | Wilo Yonos PARA / Para iPWM |
|---|---|---|
| Input | Optocoupler in the pump, driven by the controller | Same |
| High level | 4–24 V, < 10 mA | 4–15 V (Yonos PARA), up to 24 V on newer iPWM pumps; about 3.5–10 mA |
| Low level | < 1 V | ≤ 1 V |
| Frequency | 100–4000 Hz | 100–5000 Hz (1000 Hz nominal); some variants 100–1000 Hz |
| Edges | | rise/fall time ≤ T/500 (2 µs at 1 kHz) |
| Cable | | max. 3 m |
| Feedback | open collector, 75 Hz, duty encodes power or alarm | iPWM models: open collector on the black wire, 75 Hz, duty encodes status, flow/power, warnings and errors |

So the controller has to **drive** the input: actively source a few mA at
roughly 10–12 V, with clean, fast edges. A 3.3 V GPIO can do neither. The
pump's input is already isolated inside the pump, so the signal ground can
be shared with the controller.

#### Profiles

The duty cycle means opposite things depending on the profile set on the
pump:

- **Solar** (Grundfos *profile C*, Wilo *PWM2*): low duty = stop, higher
  duty = faster. **No signal or a broken cable = pump stops.**
- **Heating** (Grundfos *profile A*, Wilo *PWM1*): inverted. Low duty = full
  speed, high duty = stop. **No signal = full speed.**

Profiles are data in the config: breakpoints (stop below x %, min speed at
y %, max speed at z %, hysteresis band) with built-in presets for the common
pumps, plus inversion and frequency. Default frequency 500 Hz (inside every
range above, slow enough for clean edges over 3 m of cable). The pump
itself must be set to the matching profile; the setup wizard asks for it and
the feedback signal can confirm the pump reacts.

#### PWM frequency: settable per output

The frequency is a setting per PWM output (Settings → Hardware), not a
constant. It costs nothing in software: the Pi's hardware PWM takes any
period. The range is **100–4000 Hz**, the pumps' own limit; the HAT's
edges allow about 6.9 kHz since D25 (below).

| | **Fixed 500 Hz** | **Settable per output** (chosen) |
|---|---|---|
| Wilo / Grundfos solar pumps | 🟢 inside every range (100–5000, 100–4000, some Wilo variants 100–1000 Hz) | 🟢 same default |
| Pump or datasheet that asks for its nominal 1 kHz | 🟡 works, but outside the maker's nominal value | 🟢 set 1000 Hz |
| Slow optocoupler in the signal path ([HARDWARE.md option 2](HARDWARE.md#option-2-optocoupler-module)) | 🔴 1–2 % duty error | 🟢 set 200 Hz, error halved |
| PWM → 0–10 V converter modules, other loads (fans, valves) | 🔴 often need 1–3 kHz | 🟢 up to 4 kHz |
| Risk of a wrong value | 🟢 none | 🟡 limited: range checked (below) |
| Cost | — | none: one config field, already in the web UI |

Rules:

- **Default 500 Hz** (the RESOL uses 512 Hz). Allowed range **100–4000 Hz**
  (`costos_hal::pump::FREQ_RANGE_HZ`): the top is the Grundfos UPM3's limit.
  Some Wilo variants only accept 100–1000 Hz, so pump presets narrow it
  from the maker's datasheet.
- **Higher is not better.** The pump only reads the duty; the frequency
  carries no information. A higher one means more edges per second
  radiated from the cable (at 500 Hz it carries 8 times fewer edges than
  at 4 kHz; routing next to mains cables: installation.md "Routing the
  signal cable"), a less exact readback (below), and a pump
  outside its own range. The settings page says so next to the field
  (W2):

  | Frequency | When | Rating |
  |---|---|---|
  | **500 Hz** (default) | every solar pump listed; what the RESOL uses | 🟢 recommended |
  | 1000 Hz | the pump's datasheet names 1 kHz as nominal (Wilo) | 🟢 |
  | 200 Hz | a slow optocoupler in the path (HARDWARE option 2) | 🟡 |
  | 100 Hz | the bottom; nothing needs it | 🟡 |
  | 2000–4000 Hz | only a load that asks for it (0–10 V converter, fan); the readback is least exact there | 🟡 |
- **The readback across the range** (`pump.rs`, `readback_config`): it
  captures 30 ms or 10 periods, whichever is longer, and accepts periods
  within ±5 % or ±150 µs of the median, whichever is wider, because the
  edge timestamps carry Linux interrupt jitter (σ about 20 µs assumed).
  Simulated, 2000 checks each:

  | Jitter σ | 100–1000 Hz | 2000 Hz | 4000 Hz | Rating |
  |---|---|---|---|---|
  | 20 µs | 0 % failed | 0 % | 0 % | 🟢 |
  | 40 µs | 0 % | 0.1 % | 3 % | 🟡 at 4 kHz |
  | 60 µs | ≤ 0.25 % | 3 % | 12 % | 🔴 at 4 kHz |

  A single failed check is only counted; a run of them is logged. The
  Pi's real jitter is measured at bring-up (`costos-bringup pwm --hz`).
- A value outside the range is **refused when the config is saved or
  loaded** (plausibility rule, 6.1), with the allowed range in the message;
  CoSTOS never runs an output at a frequency it has not checked.
- **The board's edges: the edge rule** (rise/fall ≤ T/500, 2 µs at
  1 kHz, 0.5 µs at 4 kHz). The HAT's driver switches in ≈ 25 ns, but behind its series
  resistor R9 sits the TVS diode D4, and a TVS diode is also a capacitor:
  about 1 nF for the SMBJ13A at 0 V, plus ≈ 0.3 nF of cable:

  | HAT build | R9 | TVS + cable | 10–90 % edge | Rule met up to |
  |---|---|---|---|---|
  | Since D25 (one build) | 100 Ω | ≈ 1.3 nF | ≈ 0.3 µs | ≈ 6.9 kHz |
  | Former 1-Wire Lite (SMBJ6.0A) | 100 Ω | ≈ 4.15 nF | ≈ 0.9 µs | ≈ 2.2 kHz |
  | Former normal build | 470 Ω | ≈ 1.3 nF | ≈ 1.3 µs | ≈ 1.5 kHz |

  The earlier builds were held to 1000 Hz. Since D25 (one build) the edges
  allow about 6.9 kHz, so the range went back to the pumps' own limit,
  4000 Hz (2026-12-10), with 0.3 µs against the 0.5 µs the rule asks at
  4 kHz. Measured at bring-up with `costos-bringup pwm --hz 4000` and a
  scope ([HAT-development 6](HAT-development.md#6-bring-up-plan-rev-a));
  if the real edges are slower, the top comes down again.
- The frequency only sets the period; the duty cycle (the speed) is
  unaffected, so a change takes effect at once without a pump stop. The
  watchdog gating and the "no signal = stop" behaviour do not depend on it.

#### Pump requirement (safety)

CoSTOS's standard setup keeps the pump permanently on 230 V and stops it
over PWM only (5.6). That is only safe with a pump that **stops by itself
when the signal is missing**, so the requirement is:

- **A high-efficiency pump with a PWM input in the solar profile**: Wilo
  PWM2 / iPWM2 (e.g. the reference installation's Wilo Yonos PARA
  ST 15/7-50/iPWM2), Grundfos profile C. Low duty, no signal or a broken
  cable = stop. With this profile every failure on the CoSTOS side (Pi
  off, crash, hang, HAT missing, cable cut) ends with the pump stopped.
- **Recommended: a feedback output** (Wilo iPWM, Grundfos PWM feedback),
  so CoSTOS sees whether the pump really runs, stops or has lost power.
- **Not allowed in the standard setup:** a heating-profile pump (Wilo
  PWM1, Grundfos profile A), where no signal means full speed, and an old
  on/off pump without PWM. Both need their mains switched by a relay on
  REL1 (option C); the setup wizard refuses a heating profile without a
  configured cut-off relay.

#### Output circuit (per pump)

Build instructions, parts lists and layouts for the practical options (a
TC4427 driver board at 12 V, the same board simplified to run from the
Pi's 5 V, or a ready-made optocoupler module) are in
[Hardware needed](HARDWARE.md#pwm-pump-output).

```
 3.3 V GPIO (HW PWM) ──► gate driver (e.g. MCP1402/TC4427, 12 V supply) ──► 100 Ω ──┬──► pump PWM in (brown)
                                                                                    TVS
 GND ───────────────────────────────────────────────────────────────────────────────┴──► signal GND (blue)
```

- **Hardware PWM** only, never software PWM: the timing must not depend on
  the Linux scheduler. Pi 4 and older: GPIO 18 (header pin 12), PWM0
  channel 0. Pi 5: GPIO 18 too, but the PWM is in the RP1 chip, channel 2.
  The PWM chip and channel are part of the per-board config.
- **Driver**: a small low-side MOSFET gate driver IC as level shifter. It
  accepts 3.3 V logic, outputs 0/12 V push-pull with edges far below a
  microsecond, and sources plenty of current. A plain transistor with a
  pull-up resistor also works but has slow, weak rising edges. **The HAT
  uses a discrete push-pull chain instead** (two transistors in series as
  the watchdog AND, one to the supply, one to ground; [HAT-1wire 4.1](HAT-1wire.md#41-pwm-pump-output),
  D22): the same job from basic parts, without the driver IC's 4.5 V
  minimum supply. The stripboard boards in HARDWARE.md use the TC4427.
- **12 V supply**: a small isolated 5 V → 12 V DC/DC module, or one 12 V
  supply for the whole controller with a buck converter for the SBC.
- **Protection**: series resistor (current limit if the cable is shorted)
  and a TVS diode at the connector against ESD and induced spikes.
- Parts cost: a few euros per channel.
- Optional galvanic isolation (digital isolator before the driver) if the
  signal cable runs far or near mains; not required, because the pump input
  is isolated already.

#### Feedback input (per pump)

```
 pump PWM out (black, open collector) ──► 1 kΩ ──┬──► GPIO (input, edge events)
                                       10 kΩ to 3.3 V, clamp diodes / TVS
```

- Pull-up to 3.3 V on the controller side, so the pump's open collector
  pulls it low. Series resistor and clamping protect the GPIO.
- Read with GPIO edge events, which the kernel timestamps; at 75 Hz that
  measures the duty cycle to well under 1 %.
- Decoded per pump type. For the Grundfos UPM3: 95 % = standby (stopped by
  the PWM signal), 90 % = alarm, blocked, 85 % = alarm, electrical error,
  75 % = warning, 0–70 % = power consumption (1 W per %).
- This is how CoSTOS detects a **stuck or failed pump** (alarm, or no power
  draw while it should run) and confirms that a commanded stop really
  stopped the pump.
- The feedback input is **optional per output** in the config (none /
  Wilo iPWM / Grundfos). With nothing connected, the board's pull-up holds
  the GPIO high, which would read as a constant 100 %; with feedback set
  to *none*, CoSTOS ignores the input.
- **Pumps without feedback** (for example the Wilo Yonos PARA PWM with
  the 2-wire cable: only PWM in and ground) need another way to check
  the pump: a plausibility check on the temperatures (the collector should
  cool down and the store flow should warm up once the pump runs), the
  flowmeter if there is one, or measuring the pump's mains current. The
  feedback input stays optional per output.

#### Mains switching and safety

- **Solar-profile pumps (default, decided, 5.6 option A): permanently on
  230 V, no mains relay.** Every stop goes over PWM. The **hardware PWM
  keeps running at its last duty cycle when the software crashes**, so the
  HAT's external watchdog gates the PWM line: no heartbeat, PWM forced low,
  pump in stand-by (HAT-1wire 4.6). The pump's feedback output shows that it
  really stopped. A mains relay or SSR (5.6 option C, HAT REL1) is an
  optional second stop path.
- **Heating-profile pumps: the relay is mandatory.** With a heating profile
  a dead signal means full speed, so only cutting the mains stops the pump;
  the relay is then part of the safe-by-default output stage (section 4.1).
- Speed and normal stops are done over PWM. Where a mains relay is fitted,
  it is the enable and the safety cut-off, switched rarely: high-efficiency pumps have a high
  inrush current and limited mains switching cycles (Wilo for example
  specifies a relay rated ≥ 8 A and at most 100 mains switchings per day for
  its Stratos PARA). CoSTOS rate-limits mains switching per output.
- With a solar profile, a broken signal cable stops the pump, which is the
  safe direction for the collector circuit. With a heating profile, it runs
  at full speed; the relay is what stops it.

#### 0–10 V pumps

Some pumps take 0–10 V instead of PWM. Optional: an I²C DAC (e.g. MCP4725)
plus an op-amp with gain 3, or the PWM output through an RC filter and
op-amp. Not planned for the first hardware version.

### 5.4 Other inputs

- **V40 flowmeter** impulse input: GPIO with interrupt and debounce, for
  heat quantity metering.
- Optional: CS10 irradiation sensor, Grundfos Direct Sensors (digital), later.

### 5.5 Kernel interfaces

The supported boards are the **Raspberry Pi 4 and Pi 5**; the **Pi 3 B /
B+** uses the same chip family as the Pi 4 and should work unchanged
(untested, [HAT-1wire.md](HAT-1wire.md#raspberry-pi-3)). The Pi 4 and Pi 5 differ more
than it seems: on the Pi 5, GPIO and PWM live in the separate RP1 chip,
with different PWM chip and channel numbers. So the Linux backend uses the
generic kernel interfaces only, not a Pi-specific library, and the same code
runs on both:

| Function | Kernel interface |
|---|---|
| GPIO | GPIO character device (`/dev/gpiochipN`, libgpiod / `gpio-cdev`) |
| SPI | `spidev` |
| I²C (DS2482) | `/dev/i2c-N` |
| 1-Wire (kernel master) | `/sys/bus/w1/` (`w1-gpio` + `w1_therm`) |
| PWM | sysfs PWM (`/sys/class/pwm`) |
| Supply under-voltage | hwmon sensor `rpi_volt` from the firmware driver `raspberrypi-hwmon`: `/sys/class/hwmon/hwmonN/in0_lcrit_alarm` (find N by its `name` file), read once per second (the driver polls the firmware every few seconds). Short dips in between are caught by the firmware's "under-voltage has occurred" bit (bit 16 of `vcgencmd get_throttled` / the mailbox call behind it), checked as well. Pi 3/4; checked on the Pi 5 during bring-up |
| PWM feedback | GPIO edge events with kernel timestamps |
| Watchdog | `/dev/watchdog` |

Pin and bus assignments live in a per-board config section, not in code.

### 5.6 230 V side

What the controller needs from the mains: 5 V for the Pi and the HAT, and
230 V for the pump. DiSoCon2 builds its own mains board (fuse, varistor,
EMI filter, HLK-PM01, TRIACs); CoSTOS keeps mains off its boards entirely
and uses only off-the-shelf, certified parts. A fully equipped DIN-rail
version (separate breaker and fuse terminal, SSR, surge protector, a
coupling relay to sense pump mains, 18 TE enclosure) came to about
€150–175, as much as a complete commercial controller (prices November
2026, single units incl. VAT, ≈ = estimate):

| Part (fully equipped version, not chosen) | Example | Price |
|---|---|---|
| SSR, zero-crossing, DC control | Finder 77.01.9.024.8050 | ≈ €49–52 |
| DIN enclosure, 1 row | IDE 12 TE (18 TE slightly more) | ≈ €23 (IP40) – €40 (IP65) |
| 5 V DIN-rail supply | Mean Well HDR-60-5 | ≈ €20–29 |
| Surge protector type 3 (optional) | CITEL MSB6-400 / DEHNrail DR M 2P 255 | ≈ €29 / €59 |
| Coupling relay, 230 V coil, to sense pump mains | Finder 38.51.8.240.0060 | ≈ €16 |
| DIN-rail holder for Pi + HAT | — | ≈ €10–15 |
| Breaker B6, 1-pole | Hager MBN106 | ≈ €6–9 |
| Wire, ferrules, glands, fuses | — | ≈ €10 |
| Fuse terminal 5×20, T 1 A | Phoenix PT 4-HESI | ≈ €4 |
| **Total** | | **≈ €150–175, ≈ €180–235 with surge protector** |

A 16 A relay with a **5 V** coil (for example Finder 40.61.7.005 on a DIN-rail
socket, ≈ €15 together) instead of the SSR would save about €35. A 12 V coil
doesn't work here: REL1 switches the HAT's 5 V supply (HAT-1wire 4.5). The
5 V coil draws about 100 mA (50 Ω), right at REL1's limit, so the SSR with
its 4–32 V DC input (Finder 77.01.9.024.8050: 6–24 V nominal, 4–32 V operating range, 0.4 W; under 20 mA at 5 V) stays the recommended part for option C. Three slim options were compared instead:

![Three options for the 230 V side](img/ac-options.svg)

| | A: no mains work | B: minimal DIN | C: B + cut-off relay |
|---|---|---|---|
| 5 V supply | Pi USB-C supply in a socket (most people already have one) | Mean Well HDR-60-5, USB-C lead to the Pi | as B |
| Pump | Permanently on 230 V, plug cord in a socket | Permanently on 230 V, existing circuit | L through an SSR (4–32 V DC input) or a 16 A relay with a 5 V coil, driven by REL1 |
| Enclosure | Pi case | small DIN box, 4–6 TE | as B |
| Electrician | not needed if the pump gets a plug cord | briefly | briefly |
| Ways to stop the pump | 1: PWM low (watchdog-gated) | 1 | 2: PWM low + relay |
| Cost | ≈ €0–10 with an existing supply (≈ €20–25 with a new one) | ≈ €35–45 | ≈ €50–60 |

**Decision: option A** (HAT D15), for cost and because permanent power
suits a PWM pump.

**Upsides of A** (keeping the pump permanently powered):

- **Cheapest:** with an existing Pi supply it costs nothing or only a plug
  cord for the pump, against ≈ €35–60 for B or C and ≈ €150–175 for the
  fully equipped version.
- **No mains switching wear:** high-efficiency pumps have a high inrush
  current and limited mains switching cycles (Wilo, for example, allows at
  most 100 a day for the Stratos PARA). Starting and stopping over PWM is
  how they are meant to be run, as in boilers and heat pumps.
- **Monitoring always works:** the iPWM feedback output only works while
  the pump is powered. Permanently powered, CoSTOS always sees stand-by,
  running, warnings, blocked, and "no power" (lost supply, tripped breaker),
  also while the pump should be stopped. With a relay cutting the mains,
  the pump would go silent whenever it is off. This also replaces the
  coupling relay that would otherwise sense pump mains.
- **Fewer parts, simpler wiring:** no relay contacts to fail, no
  enclosure, and no mains wiring; the house circuit's own breaker and RCD
  protect the pump and the supply.

**Downsides of A:**

- **Stand-by electricity:** Wilo specifies under 1 W for the Yonos PARA
  series, so at most about 9 kWh or €3 a year, in practice €2–3 because
  the pump runs part of the time.
- **The pump electronics are always live** and see every mains spike, not
  only while running. That is how boilers and heat pumps run their PWM
  pumps, so it is the normal case for these pumps.
- **One way to stop the pump instead of two** (the accepted risk below).

**Accepted risk (until D33):** if the HAT's PWM driver fails with its
output stuck high, the pump runs at full speed and CoSTOS can only raise an
alarm. **Since D33 and the trip (2026-12-10, HAT-development 10)** that is
closed for every single fault of the driver chain: CoSTOS sees the stuck
output through the threshold readback, stops the heartbeat, and the
watchdog cuts both the driver's switch and its supply. What stays is a
double fault, or a pump whose own electronics run without a signal.
The rest of this paragraph is the earlier reasoning: The worst case is a full
store on a hot day; in the reference installation the store margin and
covering the collector during holidays make this acceptable. Anyone who
wants the second stop path adds the relay of option C on REL1, which stays
on the HAT. Heating-profile pumps always need it (5.3).

DiSoCon2 ideas kept for the options: fuse the 5 V branch separately from
the pump (B, C), a zero-crossing SSR or a rarely switched relay instead of
bare TRIACs, and mains strictly separate from low voltage.

---

## 6. Software

### 6.1 Workspace layout

```
costos/
├─ crates/
│  ├─ costos-core/       # control logic: pure, no I/O, no async, no clock (time is an input)
│  ├─ costos-safety/     # safety supervisor: pure, can only reduce outputs
│  ├─ costos-cycle/      # one control second: gains, offsets → ranges → core → inhibit → supervisor → monitor → heat (no_std)
│  ├─ costos-replay/     # PC tool: replays recorded BX days (tests/replay) through the core, lists differences (8.1)
│  ├─ costos-pt1000/     # S1: comparator duty → °C (ramp model, reference calibration, Callendar–Van Dusen)
│  ├─ costos-hal/        # the HAT: line traits, Linux (gpio-cdev, sysfs PWM, w1) and a simulated HAT; S1 and 1-Wire readers, pump + readback, watchdog
│  ├─ costos-bringup/    # bench tests of the HAT with verdicts (docs/bring-up.md)
│  ├─ costos-sim/        # thermal model of collector + store, used for tests and dry runs
│  ├─ costos-config/     # settings document (JSON), validation into the core configs, revision store, draft and diff
│  ├─ costos-web/        # web interface: server-rendered pages (maud, axum), SSE, history, events, login, settings, tokens, backup
│  │  └─ assets/          # vendored htmx + SSE extension, CSS, history.js (embedded in the binary)
│  └─ costosd/           # daemon: control loop, backends (HAT, simulator, shadow), VictoriaMetrics push + buffer, mail, MQTT, systemd
├─ hardware/hat/         # the HAT boards: KiCad projects and JLCPCB order files (onewire, all_pt1000)
├─ hardware/workbench/   # the HAT Workbench (Gemini's web page): circuits, costs, 3D, and the generator of the boards
├─ site/                 # the project site on GitHub Pages; built by tools/site
├─ tools/                # ngspice, yield simulation, VBus analyses, flow recheck, fab checks (Python)
├─ tests/replay/        # recorded BX Plus days, the replay test data (8.1)
└─ docs/
```

`costos-core` and `costos-safety` contain everything that decides what the
pumps do; `costos-cycle` puts them together in the one order the daemon and
the simulation both run, so the simulation tests exactly what runs on the
Pi (it follows the same `no_std` rules and is in the bare-metal CI build). Because they are pure functions of `(config, inputs, time,
previous state) → (outputs, new state, events)`, they can be:

- unit- and property-tested (for example "the supervisor never switches
  anything on", "the collector emergency shutdown always wins"),
- replayed against **recorded vbus2influx data** to compare decisions with
  the real RESOL relay states,
- run against `costos-sim` in CI, including faults (sensor open circuit,
  stuck pump, overheating store).

#### Rules for `costos-core` and `costos-safety` (decided)

These two crates decide what the pumps do, so they follow stricter rules
than the rest of the code. They pay off even if CoSTOS never leaves the
Pi; a later microcontroller port (13.5) comes for free. 🟢 low, 🟡 some,
🔴 high.

| # | Rule | Without it | With it | Effort |
|---|---|---|---|---|
| 1 | **`no_std`**: only `core` and `alloc`, no `std`; tests may use `std` (`#![cfg_attr(not(test), no_std)]`) | 🔴 "no I/O, no clock" is only a convention; a hidden file access or clock read can slip in | 🟢 the compiler refuses it; same code runs on the Pi, a microcontroller or in WebAssembly | 🟡 a few different tools (`BTreeMap`, `libm`), mostly at the start |
| 2 | **Time and the time of day (UTC, 6.3 "Time") are inputs**, never read inside the core; the core counts in **whole seconds** (1 tick = 1 s = one control cycle) | 🔴 results depend on when the code runs; replays don't match | 🟢 fully deterministic: same inputs, same decisions; exact replay of the vbus2influx history | 🟢 the daemon passes two numbers in |
| 3 | **Diagnostics leave the core as returned events**, no `println!` / logging inside | 🟡 debug output scattered through the logic | 🟢 every decision is visible in logs, web UI and tests | 🟢 |
| 4 | **Measured values are `f32` inside a type that can only hold a finite value** | 🔴 a NaN from a bad sensor makes every comparison false: `t_store >= t_max` never becomes true, the store limit is silently off | 🟢 NaN can't exist in the core | 🟢 one small type |
| 5 | **A failed sensor arrives as "no value" (`Option`)**, and safety checks treat "no value" as stop | 🔴 a fault can look like a plausible temperature | 🟢 every function has to handle the fault case explicitly | 🟢 |
| 6 | **Counters are integers (`u64`)**: heat quantity in Wh, operating time in s, pump starts | 🔴 an `f32` total stops counting: at 1,000 kWh each 0.56 Wh step is already several % off, from ≈ 9,300 kWh (3–4 years) nothing is added at all, silently | 🟢 exact forever (`u64` Wh: never full) | 🟢 |
| 7 | **Saturating arithmetic for counters** (`saturating_add`) | 🟡 a counter at its maximum wraps to 0 in a release build | 🟢 stays at the maximum | 🟢 |
| 8 | **No milliseconds in the core**: all times and durations are whole seconds as `u64` (min run time, delays, anti-seize run, ramps, statistics) | 🔴 ms counters invite the classic bug: a `u32` in ms overflows after 49.7 days ("fails after seven weeks") | 🟢 1 s is ample for a solar thermal system; `u64` seconds last 585 billion years | 🟢 simpler than ms |
| 9 | **`overflow-checks = true`** in release builds of both crates | 🟡 integer overflow wraps silently in release builds | 🟢 a logic bug is caught instead of producing a wrong number | 🟢 one line in `Cargo.toml`, negligible speed cost |
| 10 | **`#![forbid(unsafe_code)]`** (in each crate's `lib.rs`; the workspace itself only denies it, 6.5 "Clock") | 🟡 memory safety could be switched off locally | 🟢 no memory buffer overflows possible at all | 🟢 one line |
| 11 | **`.get(i)` instead of `[i]`** for indexing | 🟡 an out-of-range index stops the daemon (safe, the watchdog stops the pump, but control is lost) | 🟢 the missing value is handled like a sensor fault | 🟢 |
| 12 | **CI job** builds both crates for a bare-metal target (`riscv32imafc-unknown-none-elf`) | 🔴 `std` creeps back in unnoticed | 🟢 the build fails the moment it does | 🟢 one CI job |
| 13 | **Tests for the edge cases**: sensor NaN or missing, counters near their maximum, 10 years of simulated runtime, a winter with the collector at −30 °C, ΔT of −60 K, negative heat flow | 🟡 these bugs only show after years in the field | 🟢 found in CI in seconds | 🟡 written once |
| 14 | **Temperatures and ΔT are signed** (`f32`), never an unsigned type; ΔT may be negative (cold collector −20 °C, store 45 °C → ΔT −65 K) | 🔴 an unsigned value underflows below 0 °C: −1 °C becomes a huge positive number, the pump starts on a frozen collector | 🟢 −40 °C is just a number | 🟢 |
| 15 | **Sign kept in the drivers** (`costos-hal`): the DS18B20's signed 16-bit value is sign-extended by the kernel's `w1_therm` and read as signed millidegrees (`i32`); S1 comes from the ramp front end through Callendar–Van Dusen, which covers −40 °C and below (`costos-pt1000`). (The PT edition's LTC2983, not built, would return 24-bit two's complement.) | 🔴 the classic driver bug: −10 °C reads as about +4,000 °C (DS18B20) | 🟢 tested: −10.125 °C read back as −10,125 m°C (`costos-hal` `linux.rs`), the CVD table down to −40 °C | 🟢 a unit test per reader |
| 16 | **Negative heat flow** (return warmer than flow, e.g. the daily pump kick with a cold collector) is not subtracted from the `u64` heat counter: positive heat goes into `costos_heat_wh`, negative into a separate `costos_heat_loss_wh` | 🔴 adding a negative value to an unsigned counter underflows, or the counter drops | 🟢 both counters only grow; losses stay visible | 🟢 |
| 17 | **Time differences with `saturating_sub`** (e.g. "seconds since pump start") | 🟡 `now - start` underflows if the order is ever wrong (restart, restored state) | 🟢 0 instead of a wrap or a panic | 🟢 |
| 18 | **Plausibility ranges per sensor role** (5.1), negative values included: collector −40 … +250 °C, store 0 … +110 °C; outside = fault (rule 5) | 🟡 a broken sensor could still look plausible | 🟢 in winter −25 °C on the collector is normal, −60 °C is a fault | 🟢 config with defaults |
| 19 | **Speed controller clamps its output and integrator** (0–100 %, anti-windup) | 🟡 after a long cold phase the integrator keeps growing, and the pump runs at full speed for minutes after the sun comes out | 🟢 the PI controller restarts cleanly | 🟢 |

Not under these rules: `costos-sim`, `costos-config`, `costos-hal`,
`costos-web` and `costosd` stay normal Rust with `std`. Finer timing exists
only at the edges and never reaches the core: the hardware layer measures
the pump feedback duty from edge timestamps (75 Hz signal) and hands the
core a percentage, and the VictoriaMetrics protocol takes millisecond
timestamps, which the daemon makes from the cycle's second.

#### Comments (decided, all crates)

The code is meant to be reviewed by people and by AI tools, so it is
commented **a lot and in detail**. A reviewer should be able to check a
function against the spec without reconstructing why it is written the
way it is.

| What | Comment it with | Example |
|---|---|---|
| Every module | What it is for, what it decides, and the section of ARCHITECTURE (or HAT-development) it implements | "ΔT control (ARCHITECTURE 6.2) …" |
| Every public item | What it means, its unit, its valid range, what `None` / an error means | "Shortest time the pump stays off after stopping, in s" |
| Every decision branch | **Why** this branch exists and which rule it serves, not what the code does | "A fault never counts as cold: unknown → off (4.2)" |
| Every number | Where it comes from: the spec, the BX Plus manual, a datasheet, a simulation | "130 °C: collector emergency limit, 4.2" |
| Every safety-relevant line | What would go wrong without it | "Without this, a stale reading keeps the pump running" |
| Every rule from the table above | The rule number where it is applied | "rule 17: saturating, a restored state may lie in the future" |
| Every test | The situation it stands for and why it matters | "−20 °C collector, 45 °C store: rule 14" |

Comments are kept true: a change to the code updates its comments in the
same commit. A comment that disagrees with the code counts as a bug.

### 6.2 Control functions (first version)

Each function is a small state machine wired to sensors and outputs in
config:

| Function | Behaviour |
|---|---|
| **ΔT control** | Pump ON when T(collector) − T(store bottom) ≥ ΔT_on (for example 6 K), OFF when ≤ ΔT_off (for example 4 K). Hysteresis plus minimum run time. **Collector minimum temperature** (optional, default on, 10 °C as on the BX Plus): no start below it, even when ΔT is met. The control loop uses a lightly smoothed ΔT (moving average over a few samples, as DiSoCon2 does) so single noisy readings don't toggle the pump; raw values still go to VictoriaMetrics. **Flow/return switch-off** (optional, as the BX Plus "flow sensor / return sensor" option): with a solar flow and return sensor, a running pump stops only once flow − return has fallen to ΔT_off as well, so it keeps running while the loop still carries heat into the store (8.1). A fault on flow or return only drops this extra condition and raises an alarm; the control then falls back to the plain collector difference, which stops earlier, never later. |
| **Speed control** | While on, the PWM duty is driven to keep ΔT (collector minus store bottom) at a **setpoint, default 10 K**, between a **minimum speed, default 30 %**, and the maximum (both defaults from the yield simulation, 8.2; a dynamic setpoint was simulated and gains nothing). Two controllers: a **PI controller** (default; 2 %/K proportional, 0.02 %/(K·s) integral, so at 2 K off it moves about 1 % every 25 s, as calm as the BX; the integral is clamped to the speed range against windup, rule 19) or **BX-like steps** (1 % every 30 s whenever ΔT is more than 1 K off the setpoint, as the replay data shows the BX doing), so shadow mode can compare like with like. A start first runs the pump's **start profile**, one of three: *kick* (default: 100 % for 5 s, then control; the sudden flow moves trapped air), *ramp* (soft start from 0 in steps of, say, 10 %/s up to the minimum, as DiSoCon2 does) or *soft kick* (ramp up to 100 %, hold 5 s, then control: no bang, but still a moment at full flow). Control then begins at the minimum speed, as on the BX. Ramp and soft kick are for hydraulics that knock or bang on a hard start; the pump motor itself doesn't need them, high-efficiency pumps soft-start internally. Code: `costos-core::speed`. |
| **Anti-seize run and full-speed purge** | Two parts, both configurable. **Anti-seize:** if a pump has been idle for more than 24 h, it runs for 10 s at 100 %, started at midday (from 11:00 UTC, around the sun's highest point: 12:00 CET, 13:00 CEST; never at night; 6.3 "Time"). This replaces the BX Plus "blocking protection" (daily at 12:00 for 10 s, skipped if the pump already ran that day), which in 147 days of replay data ran only 4 times. **Full-speed purge:** with speed control a pump rarely reaches 100 %, which is what flushes air and deposits out. If a pump hasn't been at 100 % for 7 days, its next normal start begins with 60 s at 100 % (the *kick* start profile, extended). It only happens while there is solar gain anyway, so it costs no heat; a timed weekly 100 % run was rejected because in winter it would move store heat out to the cold collector. Both runs reach 100 % the way the pump's **start profile** says (kick: at once; ramp and soft kick: in steps), and the time at 100 % counts from the first second at full speed. |
| **Store maximum** | Stops loading when the configured store sensor (reference installation: S2, store bottom, as on the BX Plus) reaches T_max, **default 60 °C** (RESOL factory value, settable 20–90 °C), and resumes once it has cooled by the **hysteresis, default 2 K**. An unknown store temperature blocks loading. Its result is ANDed with the ΔT control before the speed control: pump on = ΔT says on **and** the store isn't full. The emergency stop at the hard limit is the supervisor's (4.2), independent of this. Code: `costos-core::store_max`. |
| **Collector emergency shutdown** | Enforced in the supervisor (section 4.2). |
| **Collector cooling / recooling** | Optional, for other installations; **not for the reference installation** (checked again 14 Dec 2026). *Collector cooling* lets the store load past its maximum while the collector heads for stagnation; here the store maximum is already 90 °C and the store never got above 83 °C in 147 recorded days, so there is no headroom to add before the supervisor's 95 °C. *Recooling* runs the pump at night to dump store heat through the collector; heat-pipe tubes are thermal diodes (the manifold loses about 1 W/K, 8.2), so almost nothing leaves through the collector, and what the 2 × 25 m of pipe loses mostly warms the house. The holiday measure stays covering the collector ([installation.md](installation.md#overtemperature-protection)). Worth building for flat-plate collectors or a low store maximum. |
| **Tube collector function** | Optional: short periodic pump runs so a sensor in an evacuated tube collector sees the real temperature. |
| **Frost protection** | Optional. Only needed without glycol. |
| **Heat quantity** | From V40 pulses (or a configured fixed flow, or a flow table per PWM duty) × ΔT(flow, return) × the fluid's volumetric heat capacity (by glycol share: water 4180, 40 % 3650 J/(l·K)). Heat into the store and heat the other way are separate `u64` Wh counters that only grow (rule 16). Persisted. Implemented (`costos-core::heat`); in the simulation the counter agrees with the model's true heat within 3 %. For the reference installation the flow table is calibrated from the store's energy balance (8.4), good to about ±20 % |
| **Statistics** | Per pump: operating hours, starts, last run time and **electrical energy**: measured from the pump's PWM feedback where it reports power (Grundfos: 1 W per %), otherwise estimated from rated power × duty. From that, a **solar yield ratio** (heat delivered ÷ pump electricity) per day and month. Collector time above a threshold (for example 80 °C) per day and month, a stagnation indicator. Persisted with the heat quantity counters. Implemented so far (`costos-core::heat`): pump seconds, starts, estimated pump energy (3 W + 42 W × duty², until the feedback reports power), collector seconds above 80 °C; the yield ratio is computed from the counters (about 90 on a clear simulated day) |
| **Standby mode** | A global *automatic / standby* switch in the web interface (DiSoCon2 "Centralina in Automatico"): standby stops all control functions and keeps the outputs off, for filling, flushing and maintenance. The safety supervisor and logging keep running; it shows prominently on every page and is logged as an event. |
| **Multi-store priority** | Later, if the installation uses it (BX Plus supports 2–3 stores). |
| **Back-up heating suppression** | Optional, later. Publishes "solar is charging" and a forecast of the store top temperature, so an external heat source can hold back its hot-water run while solar will do the job. The BX Plus switches a relay for this; CoSTOS offers it through the HTTP API and, when enabled, MQTT. In the reference installation, Home Assistant would use it to delay the heat pump's hot-water heating. |

#### Function checks and alarms

Software plausibility checks, modelled on the BX Plus "function control"
installer menu, with one addition. They cost no hardware. Each one raises
an alarm on the web page, as a metric (`costos_alarm{kind}`) and, when
enabled, over MQTT. Thresholds and delays are configurable, and each check
can be switched off.

| Check | Detects | Typical cause | Action |
|---|---|---|---|
| **ΔT too high** | Pump running, ΔT above 50 K for 20 min, and the store bottom warmed by less than 1 K meanwhile | Air in the loop, seized pump, closed valve, scaled heat exchanger | Alarm. Implemented (`costos-core::monitor`) |
| **No circulation** (CoSTOS addition) | **At a start:** within 10 min the collector cools by 3 K below its start value, or the flow gets 2 K warmer than the store bottom, or the flow gets 3 K warmer than at the start (cold fluid from the return pipe reaches the collector, hot fluid from the collector reaches the store; the third criterion since 1 Dec 2026, for weak starts on a warm store with the S1 offset in use, scenario in 8.3). **While running** (flow and return sensors): in every further 10 min there is a moment with the flow 2 K above the return **and** the collector at most 10 K above the flow (S1 as measured: a positive S1 offset is added to the limit, since 22 Dec 2026, 8.11). The second part matters: when a pump stops mid-run, flow-over-return alone fades only over an hour or more (insulated pipes), while the collector runs away from the flow within minutes | Dead or unpowered pump, stuck rotor, air lock, broken PWM signal | Alarm. After **3 failed checks in a row** the pump is inhibited (requested 0 % before the supervisor) until the alarm is acknowledged, so it doesn't run dry. Implemented (`costos-core::monitor`). Checked against all 147 recorded days: no false alarm in 227 starts and 4,413 running windows (with the third criterion too: 148 of the 160 starts of 10 min or longer show the flow rise, median after 189 s; the other 12 are caught by the first two). In the simulation a pump dead from the morning is found 10 min after its first start and inhibited within about 30 min; a pump stopping mid-run is found within two windows (≈ 23 min), well before the collector emergency |
| **Night circulation** | Pump off between 21:00 and 03:00 UTC (22:00–04:00 CET, 23:00–05:00 CEST; the end before the earliest sunrise of the year, 6.3 "Time"), and within 30 min the collector warms by 3 K while the store bottom cools by 0.5 K | Faulty non-return valve (gravity circulation) | Alarm. Implemented (`costos-core::monitor`); no hit in the recording |
| **Flow/return swapped** | The pump has run for 10 min, the collector is at least 5 K above the store bottom (the loop carries heat), and the flow (S4) stays at least 1 K colder than the return (S5) for 5 min. Not at a start: then S5 reacts first (the coil's cold contents pass it), so a start can't tell | S4 and S5 fitted or wired the wrong way round | Alarm, latched until acknowledged, nothing inhibited: the control stays safe (the flow/return switch-off then never holds the pump on), but the heat counter counts backwards. Implemented (`costos-core::monitor`, SW8, 14 Dec 2026; the four limits on Settings → System). Recording (`tools/vbus/sw8_swapped.py`): with 10 min of running and S1 − S2 ≥ 5 K the flow was never less than 3.2 K *above* the return (399,677 samples), so it never fires; with S4 and S5 exchanged in the data it fires on the first day with a run and on 109 of 132. The no-circulation check now looks at the warmer and colder of S4/S5 instead of their labels: judged by the labels, swapped sensors made it raise "no circulation" and inhibit a working pump after three starts (found in the simulation) |
| **Store maximum reached** | Store at T_max | Full store in summer | Notice (on by default, as on the BX Plus) Implemented (`costos-core::monitor`) |
| **Sensor fault** | Open, short, out of range, sudden jumps (5.1), and **stale** (no new reading within a timeout, for example a hung converter or 1-Wire bus) | Cable, connector, sensor | Alarm; the affected functions go to their safe state The alarm comes in the same cycle as the fault and clears after 60 s of valid readings; a fault at noon has a deadline of about 20 min before the collector stagnates (8.3). Implemented (`costos-core::monitor`) |
| **PWM output check** (CoSTOS addition, needs the HAT's output readback) | Continuously: the line is high while 0 % is commanded, or its measured duty (edge timestamps, like the feedback input) differs from the command. At every start: **watchdog self-test**, PWM set high and the heartbeat stopped, the line must drop to 0 V within about 15 s; the watchdog readback (GPIO 20) gives the real timeout, which must lie between about 3 and 20 s | Stuck driver, AND gate or transistor; a watchdog layer that no longer cuts the output; a watchdog part that has drifted or failed (timeout outside its range); broken PWM path | Alarm. A failed self-test keeps the pump output off and the alarm active until the fault is fixed (**built 2026-12-10, "the trip"**: CoSTOS stops the heartbeat for good on a failed test, on the terminal clearly high right after the start's self-test, on the terminal high at 0 % for 5 s, or on a readback that never matches for 10 s; the control is then held at 0 % so page, metrics and counters match; metric `pwm_trip`, banner; only a restart lifts it; HAT-development 10); with a permanently powered solar-profile pump that means the solar loop is not used, which is the safe side. The pump runs for at most about 15 s during the self-test |
| **Supply under-voltage** (CoSTOS addition) | The Pi's own under-voltage flag is set (5 V rail below ≈ 4.63 V), now or since the last check | Weak or wrong supply (phone charger), long or thin USB cable, failing supply | Alarm. The HAT's pump signal is doubled from this 5 V and keeps a 2 V margin even at the flag ([HAT-1wire 11.1](HAT-1wire.md#111-rule-it-may-fail-but-it-may-not-break-anything)), but the Pi itself becomes unreliable; a pump that stops is also reported by the pump feedback |

A **fault output** (switching REL2 to drive a lamp or buzzer on any alarm)
is possible later, as on the BX Plus "fault relay". The web page and
VictoriaMetrics alerting cover this for now.

#### BX Plus functions not taken over

From the BX Plus manual (firmware 2.07 or later), checked against the
reference installation:

| BX Plus function | Why not (for now) |
|---|---|
| Bypass, CS bypass, irradiance switch | Need a bypass valve or an irradiance sensor (CS10), which the installation doesn't have |
| External heat exchanger, drainback, twin pump, overheat dissipation | Different hydraulics; overheat dissipation needs an extra output and a cooler |
| Multi-store charging logic, zone charging, parallel relay | Single store; see multi-store priority above |
| Holiday function (store recooling through the collector) | Evacuated tubes lose almost no heat at night; the collector is covered during holidays instead ([installation.md](installation.md#overtemperature-protection)) |
| Pressure and flow monitoring with Grundfos Direct Sensors | No sensors, and the HAT has no analogue input; the "no circulation" check covers the flow side |
| Mixer, heating circuits, solid-fuel boiler, return boost, return admixing, screed drying | Heating side, a non-goal for now (section 1) |
| DHW heating, thermal disinfection, circulation pump | Done by the heat pump |
| Function block (thermostats, timers and logic gates on spare outputs) | Useful for other installations, nothing to use it for yet; a candidate once there are spare outputs |
| Heat meter "CO₂ / fuel saved" display | A dashboard item, not a control function |

#### DiSoCon2 firmware behaviours not taken over

From its ESPHome configuration (`Software/hardware/interval.yaml` and friends):

| DiSoCon2 behaviour | Why not |
|---|---|
| **Collector above T_max → pump to 100 %** to cool it | The opposite of the BX Plus and CoSTOS collector emergency shutdown. Pumping glycol through a collector at stagnation temperature (208 °C here) puts steam into the loop and stresses the pump, the expansion vessel and the fluid. CoSTOS stops the pump above the emergency limit and restarts only once the collector has cooled (4.2); collector cooling (above) acts earlier, while the temperature is still safe |
| **Collector sensor fault between 12:00 and 16:00 → precautionary pump run** (up to 5 min) | Running blind can just as well move heat the wrong way or start the pump into steam. With a failed collector sensor CoSTOS goes to its safe state (pump off) and raises an alarm; evacuated tube collectors are designed to stagnate |
| Fixed speed steps (30 / 50 / 75 / 100 %) with hysteresis | Covered by the PI controller and the BX-compatible mode |
| Heat output from a fixed 5 l/min with water properties | CoSTOS uses a configured or measured flow and the real fluid properties (glycol) |
| Two-tank switching with a 3-way valve | Multi-store, later (see multi-store priority) |
| LCD menu, buttons, temperature trend arrows, Wi-Fi | No local display (general rule), wired Ethernet only; trend arrows are a web-page detail |

### 6.3 Runtime

- **One deterministic control loop** at 1 Hz on the main thread, plain
  `std`, no async. Everything slow runs beside it on threads of its own:
  the web server (axum on a one-thread `tokio` runtime), the
  VictoriaMetrics push, the mailer, the 1-Wire reader. A slow network or
  a hanging page can never delay a control second; the loop reads the
  newest sensor values, and a value older than its limit counts as a
  sensor fault.
- **Configuration** is owned by the daemon and edited only through the web
  interface (section 7). It is stored as numbered revisions in the state
  directory (`/data` in the Docker image; readable for backups, not meant
  for hand editing), fully validated before it is saved, and applied
  **live** at a control cycle boundary, without a restart (installation
  values: a restart by itself, W2). **A first start** saves the reference
  installation as revision 1 and runs it; the setup wizard planned for
  other installations (7.2) is not built.
- **Persistent state** (counters, latched alarms, the history, the events,
  the unsent metrics): small files written atomically, the counters every
  10 min and at a stop, to spare the SD card or eMMC.

**Implemented** (`costosd`, `costos-config`; milestone 4):

| Part | How it works now | Still to come |
|---|---|---|
| Control loop | One `costos_cycle::step` per second against a `Backend` (`tick`, `read`, `apply`). Three backends: the HAT (the default; `hat.rs`, with the watchdog heartbeat and self-test, M4), the simulator (`--sim`, the reference loop on clear days through the year, real time or accelerated) and, for shadow mode, vbus2influx (`--shadow URL`, alone or beside the HAT, section 9) | The bench test on the real board (M4) |
| Settings | Strict JSON document (`format` 8; °C, K, s, `"HH:MM"`; unknown or missing fields rejected), validated by the control crates' own checks before use, applied live at a cycle boundary (M1); [`reference.json`](../crates/costos-config/reference.json) is the reference installation. Names, units and help texts for the web interface are in `costos-web/src/system.rs` | Migrations between formats: none until the first release (an older document is refused, not converted) |
| Revisions | `settings/rev-NNNNNN.json`, each with number, time, author, the revision it was based on and a note; written atomically (temp file, fsync, rename, directory fsync); only valid documents are saved; restore saves an old revision as a new one; the newest 50 are kept; loading falls back past damaged revisions and reports them; draft → review → apply with the concurrent-edit check (7.3) | — |
| First start | The reference installation is saved as revision 1 (with the HAT too: CoSTOS is set up for it first). If revisions exist but none is usable, the daemon refuses to start rather than replacing them | For other installations: outputs off and the setup wizard (7.2), not built |
| Counters | `counters.json` (shadow mode: `counters-shadow.json`, so shadow mode's counting never mixes with the real one), atomic, every 10 min, at the end and on SIGTERM/SIGINT; a damaged file stops the start, so the statistics are never silently reset | — |
| Latched alarms | `alarms.json` (shadow mode: `alarms-shadow.json`): no circulation with its failure count, ΔT too high, night circulation and the pump inhibit, plus when saved. Written atomically **whenever they change** (rare, so no SD wear; a power cut right after an inhibit cannot lose it), loaded at the start so an inhibited pump stays off from the first second instead of getting three fresh starts. A damaged file stops the start (an inhibit is never silently lifted; deleting the file by hand is the only way past it). Settings → Alarms (W3), or the file `acknowledge-alarms` created in the state directory by hand, clears them, logged with who. The sensor alarm is not latched (it clears by itself), and the run timers start fresh | — |
| Logging | Status line every N seconds; every change of the supervisor's interventions and of the alarms logged with its syslog priority (`log.rs`); in shadow mode every difference to the BX (start with reason, end with length) and the agreement per day. The same things go into the event log (7, slice 2) | — (`tracing` decided against, 6.4) |
| Metrics | Every second to VictoriaMetrics, `costos_*` series, memory buffer compressed with zstd and saved across a restart, samples held until the clock is synchronized (6.5, M3) | — |
| Stopping | SIGTERM (`docker stop`, systemd) or SIGINT ends the loop after the current second, saves the counters and prints the summary | — |
| Installation values (W2) | Web address, history days, metrics (address, buffer, clock wait), PWM frequency and the 1-Wire map are in the settings' `installation` section, edited on the web interface; the VictoriaMetrics token is the file `metrics-token` in the state directory, never in a revision. Read once at the start (`install.rs`); a revision that changes one makes `costosd` finish the second, save as at any stop and exit 75, so the restart policy starts it with the new values (the pump is off for about half a minute: the watchdog, then the start's self-test). No options for them (W4). The web address is required (the only way to change anything); one that can't be opened falls back to `0.0.0.0:8080`, logged, and `costos-bringup health` asks there too | — |
| Settings by hand | **Removed** (W4): the web interface's settings pages do all of it (draft, review, apply, revisions, restore). Recovery is by files in the state directory: `users.json` deleted for a new setup code, `acknowledge-alarms` and `clock-set` created (`costosd --help`) | — |
| Options | **Only for bring-up and development** (W4, section 1): no option runs the HAT, as the Docker image does (`costosd --state-dir /data`); `--sim` and its `--days`, `--speed` … (the simulator options are refused without it); `--shadow URL` (the BX's sensors only) or `--hat --shadow URL` (beside the HAT), `--vbus-*`, `--seconds`; `--hat-sim`; `--no-watchdog-test`; `--status-every` | — |
| Web interface | At the settings' `installation.web` (default `0.0.0.0:8080`): the live overview, per-second history in memory with `GET /api/history` and the charts at `/history` (longer ranges, up to a year, read from VictoriaMetrics with `GET /api/history/long` where it is set up), the event log at `/events`, login, and the settings pages (Installation, Sensors, System, Integrations, Alarms, Manual mode, Clock, Time display, Revisions, Users, API tokens, Backup, Diagnostics) with draft → review → apply (7, W2–W5) | Manual mode, the wizard (7) |
| Backup | Settings → Backup (`costos-web/src/backup.rs`): one JSON file with the settings in use, `users.json` and `tokens.json` (hashes only), the counters of both modes and, only when the box is ticked, the metrics token, the mail password and the MQTT password in clear. Restore: the settings go into the draft (note "restore from the backup of …"), users and tokens are replaced at once (everyone logs in again), the secrets are written, and the counters go to `costosd` as the request file `restore-counters.json`, taken within a second (`CycleState::with_counters`, the running pump undisturbed). Downloads and restores are events. Not in a backup: earlier revisions, the history, the events, latched alarms, the metric backlog | — |
| Alarm mails | Off by default; Settings → Integrations; from the event log through a thread of their own (6.7, `mailer.rs`); an unclean stop is detected by the `running` marker | — |
| Container | `Dockerfile`: static musl binary, image `FROM scratch`, amd64 and arm64, published by CI as `ghcr.io/isarrider/costos` | — |

```sh
cargo run --release -p costosd -- --state-dir /tmp/costos --sim --days 3 --status-every 3600
```

A clear July day from 40 °C gives about 16.8 kWh into the store, then
14.5 kWh on the second day from the warmer store; the counter agrees with
the model's heat to the Wh because both use the calibrated flow table.
- **Manual mode** (built 21 Dec 2026, 7.1): the pump off, on or at a
  speed for 1 min … 12 h on Settings → Manual mode. The duty replaces the
  control's request *in front of* the safety supervisor
  (`CycleState::with_manual` in `costos-cycle`), so the supervisor still
  applies; it ends by itself and with a restart.

**Rust version** (22 Dec 2026). Every build uses the Rust pinned in
`rust-toolchain.toml` (now **1.100.1**): CI, the Docker image and a build
on any machine, which rustup installs on first use. `rust-version` in
`Cargo.toml` is the same minor version (1.100), so the promised minimum is
the version that is actually tested.

| Choice | Why | Rating |
|---|---|---|
| Pinned instead of "latest stable" | the same compiler everywhere, so a build can be repeated; a new Rust arrives as one deliberate commit, not as a red CI run on a random day (raising `rust-version` to 1.87 did exactly that: clippy's `manual_is_multiple_of` fired) | 🟢 |
| The newest stable (1.100, 12 Nov 2026) | the way from 1.97 brought two more fixed miscompilations (1.98.1: vtables; 1.99.1: `bool` returned from C on x86_64) and nothing in the compatibility notes that touches CoSTOS | 🟢 |
| 1.100.1, not 1.100.0 | it fixes a regression where some types were no longer seen as iterators; always the newest point release | 🟢 |
| The AI assistant's workspace stays on 1.97 | it can't download toolchains, so it checks with `--ignore-rust-version` first and then lets CI test a new Rust on a throwaway branch before main (CONTRIBUTING, "Rust version") | 🟡 CI has the last word on 1.100's own lints |
| No lower minimum (MSRV) tested | CoSTOS is a program shipped as an image, not a library others build with their own Rust | 🟢 |

Going to 1.97 unlocked one MSRV-gated clippy lint: `collapsible_if`
with let-chains (stable since 1.88), 11 places folded into one condition
each, the same logic (one of them a property test in `costos-safety`;
its mutation run is unchanged).

**Time** (22 Dec 2026). **CoSTOS works in UTC throughout**; only what
people read is converted.

| What | In | Rating |
|---|---|---|
| The control's time of day (`Tick::time_of_day`), "today" (draws, shadow mode's day, the daily totals) | UTC, from the system clock (`backend::utc_parts`); the simulator converts its local clock (`weather::utc_time_of_day`) | 🟢 |
| The time settings: anti-seize start, night window | UTC: **11:00** (around the sun's highest point, about 11:15 UTC in Munich all year; 12:00 CET, 13:00 CEST) and **21:00–03:00** (22:00–04:00 CET, 23:00–05:00 CEST). Not a plain conversion of 23:00–05:00 CET: that would end at 04:00 UTC, after the earliest sunrise of the year (about 03:12 UTC in Munich at midsummer), when a collector warming in the sun could look like night circulation. Settings → System labels them "(UTC)" and shows each in the reader's zone for today | 🟢 |
| Events, history, revisions, backups, the metrics, MQTT (`time`: ISO 8601), the JSON API | UTC instants (Unix ms, or ISO 8601 with `Z`) | 🟢 |
| The web pages | Every time is a `<time datetime="…Z">` (an SVG `data-time`), converted by `assets/time.js` into the zone the **display settings** ask for: each browser's own zone (the default) or a fixed one; the server's text (in the configured zone, with `CET`/`CEST`/`UTC`) stays without JavaScript. The charts' axis and the clock page use the same conversion | 🟢 tested in a browser |
| Mails, the plain-text diagnostics | The display settings' zone, with its abbreviation (`2026-12-22 01:14:05 CET`) | 🟢 |
| `TZ` | Ignored: the Docker image and the systemd unit no longer set it | 🟢 |

**Why UTC.** UTC has no daylight-saving jumps, and the sun's daily path,
which is what a solar controller follows, is the same in UTC all year;
local noon moves by an hour twice a year, the sun doesn't. A time stored
in UTC means the same thing forever, whoever reads it where.

**Display settings** (`display` section, since format 7; Settings → Time
display): `browser` (on: each browser converts to its own zone) and
`zone` (an IANA name such as `Europe/Berlin`, or `UTC`: for mails, and
for the web when `browser` is off). New installation: browser on, UTC;
the reference installation: browser on, `Europe/Berlin`. The zone data is
built into CoSTOS (no zoneinfo files in the image). Changing it changes
only what people see, from the next page or mail on.

**"Today" by date, not by the time of day going backwards.** Until now
the draws and shadow mode's day started when the time of day went
backwards (midnight). A clock stepped back, even by a few seconds (NTP
correcting a wrong start time), counted as midnight and reset today's
totals; so did October's change from summer to winter time while CoSTOS
used local time. Now a new day begins only when the **UTC date goes above
the highest seen**, so neither a step back nor a step back over midnight
and forward again counts a day twice.

| Clock event | Result | Test | Rating |
|---|---|---|---|
| Daylight-saving changes (28 Mar 2027 02:00 → 03:00, 31 Oct 2027 03:00 → 02:00) | Nothing changes inside (UTC); the display shows CET until 01:59 and CEST from 03:00 | `display::tests::format_in_zones`, `backend::tests::utc_parts_of_unix_times` | 🟢 |
| Clock stepped back an hour on the same date | Today's draws and shadow mode's day keep counting | `draw::tests::clock_steps_back_keep_today`, `shadow::tests::clock_steps_back_never_roll_the_day` | 🟢 fixed (used to reset) |
| Clock stepped back over midnight to yesterday and forward again | One day, not two | the same two tests | 🟢 |
| Clock stepped back into the anti-seize window right after its run | No second run (idle time is monotonic) | `anti_seize::tests::clock_steps_never_double_the_run` | 🟢 |
| Clock stepped forward over the whole anti-seize window | That day's run is skipped; the next day's comes (harmless, the idle limit grows by a day) | the field's documentation | 🟢 |
| A Pi without a clock booting before 1970 | Date 0: "today" waits for the real time; metric samples wait for the clock (6.5) | `utc_parts_of_unix_times` | 🟢 |
| Browser in New York, settings "browser's zone" / fixed `Europe/Berlin` | 00:49 UTC shown as 19:49; after switching, 01:29 UTC as 02:29, chart axis likewise, without a restart | in Chrome against `costosd --sim` | 🟢 |

**In shadow mode** the BX keeps its own (local, summer-time) clock: its
blocking protection was switched off on 16 Sep (8.1), and the night check
is CoSTOS's alone, so the comparison isn't affected.

### 6.4 Interfaces

| Interface | Purpose |
|---|---|
| **Web interface + HTTP API** (axum) | Status, configuration, history, events; JSON for status, history, events and, with an API token, the settings, the diagnostics and acknowledging alarms. Manual mode on its page (login), not over the API. See section 7. |
| **VictoriaMetrics** | All values pushed every second, with a local buffer for outages. See section 6.5. |
| **MQTT** with Home Assistant discovery (**optional, off by default**; built 21 Dec 2026) | Sensors, the pump and the alarms appear in HA by themselves once switched on. **Read only**: no commands over MQTT; manual mode is on the web page (its state is published). See section 6.8. |
| **E-mail notifications** (**optional, off by default**) | A mail when something fails, and when it is fixed again. See section 6.7. |
| **Logs** | To the journal (stdout/stderr under systemd), every state change and every safety intervention as a line, with its syslog priority (`costosd` `log.rs`: errors, warnings, notices; `journalctl -u costosd -p warning`). *Decided (M3)*: no `tracing` framework; a priority prefix is all the journal needs. |

Not planned: emulating VBus to be read by other RESOL tools.

### 6.5 VictoriaMetrics push and buffering

VictoriaMetrics is the only time-series target. No InfluxDB support.

**Implemented** (the address in Settings → Installation, `installation.metrics.url`; `crates/costosd/src/metrics.rs`;
tested against a real VictoriaMetrics):

| Part | Now | Still to come | Rating |
|---|---|---|---|
| Series | `costos_temperature_NN` per sensor by VBus channel, S1–S5 and the measured-only S6–S10 (S9/S10 with the HAT; not written while faulty), `costos_sensor_fault_NN`, `costos_relay_01` (100/0 like the BX's R1), `costos_PWM_0_10V_A` (speed %), `costos_relay_02`…`05` and `costos_PWM_0_10V_B` (0, not in use; so every series of a vbus2influx dashboard exists under `costos_` too), `costos_requested_percent`, `costos_delta_t`, `costos_delta_t_status` (0 idle, 1 started, 2 running, 3 held by flow/return, 4 held by minimum run, 5 stopped, 6 below collector minimum, 7 sensor fault), `costos_speed_status` (0 off, 1 starting, 2 controlling), `costos_anti_seize` (0 pass, 1 run, 2 purge), `costos_store_max_reached`, `costos_safety_*`, `costos_inhibit`, `costos_alarm{kind}`, the counters as `*_total`, and in shadow mode `costos_shadow_class` (0 both off, 1 both on, 2 CoSTOS only, 3 BX only, 4 no BX data) | Pump feedback, PWM readback, watchdog and supply series (they come with the hardware). In shadow mode the rest of what vbus2influx delivers is mirrored raw under the same names (`costos_temperature_09`, `_11`, `_12`, `costos_irradiation_10`, `costos_flow_rate_*`, `costos_pressure_*`; on the reference installation the BX's unused inputs: 999.9, full scale, 0, installation.md), so every vbus2influx series has a `costos_` twin. They exist only while vbus2influx is the source | 🟢 |
| Derived series | `costos_heat_power_w` (heat output now, W; negative when the loop takes heat out of the store), `costos_store_mean_celsius` and `costos_store_content_kwh` (mean of S2/S3/S4 when present, against `settings.store`: volume 800 l and reference 20 °C by default), `costos_upper_coil_delta_t` (S6 − S7; positive = the heat pump charges the store), `costos_setting_delta_t_on_k`, `_off_k`, `costos_setting_speed_setpoint_k`, `costos_setting_speed_min_percent`, `costos_setting_store_max_celsius` and `costos_settings_revision` (which settings were in force, so a change shows up as a step next to its effect), `costos_speed_level_percent` (the speed control's inner level: PI integral or step speed), in shadow mode the day's comparison `costos_shadow_agree_today_percent`, `costos_shadow_differences_today`, `costos_shadow_only_costos_today_minutes`, `_only_bx_`, `_no_bx_data_`, `costos_shadow_speed_diff_today_percent` | — | 🟢 |
| Manual mode | `costos_manual_active` (0/1), `costos_manual_percent` (the duty set, −1 while automatic) | — | 🟢 |
| Health | `costos_uptime_seconds`, `costos_cycle_ms` (time the cycle took), `costos_tick_late_ms`, `costos_metrics_waiting`, `costos_metrics_sent_total`, `costos_metrics_dropped_total`, `costos_clock_holding` and `costos_clock_held_dropped_total` (samples held until the clock is set); with the HAT its diagnostics (watchdog self-test and timeout, S1 resistance, v_sat and rejected share, 1-Wire faults per sensor, PWM readback; bring-up 4.1); shadow mode `costos_vbus_data_age_seconds`, `costos_vbus_unusable_seconds_total`; on a Pi `costos_pi_cpu_celsius` and `costos_pi_throttled` (firmware bit field, 0 = fine, bits 0/16 = under-voltage; left out where `/sys` lacks the files, a plain `docker run` sees them) | Pump feedback (FB1) | 🟢 |
| Timestamps | The cycle's own second in ms (real time: wall clock; simulator: its simulated seconds from the start). After a boot, while systemd-timesyncd hasn't synced the clock, samples are held and then re-stamped from the monotonic clock (`clock.rs`, below) | — | 🟢 |
| Sending | A thread of its own; each request carries the newest sample plus up to 599 of the oldest waiting; a sample leaves the queue only after a 2xx; backoff 1 s doubling to 60 s, **ended at once by a stop** (before 21 Dec 2026 a plain sleep: during an outage a `docker stop` waited up to 60 s, past the 20 s stop timeout, and the waiting samples were lost to the kill; found by the soak test, 8.6); **HTTP 400 drops the request** and counts it (the server can't use it, a retry won't change that; VictoriaMetrics itself skips bad lines with 204 and answers 400 only to a body it can't decompress, checked against v1.114.0), every other failure is retried; optional bearer token (the file `metrics-token` in the state directory, set on Settings → Installation, never in a revision) | Basic auth | 🟢 |
| Buffer | In memory (`buffer.rs`): uncompressed for `installation.metrics.raw_hours` (default 1; 2.3 KB a sample, about 8 MB an hour), then **losslessly compressed** in blocks of 10 minutes (the time stamp once per sample, then zstd: measured 176×, about 1.1 MB a day) **with zstd's frame checksum**, so a block damaged in memory or on the SD card fails to decompress and is dropped and counted instead of sending wrong values (without it, about half of the damaged blocks in the fuzz run decompressed into slightly different text; an empty block file counts as damaged too, 8.5), sent as zstd with `Content-Encoding: zstd` (**VictoriaMetrics v1.114.0 or later, LTS v1.110.4**); `installation.metrics.buffer_mb` (default 512) caps both: well over a year of outage. Beyond it the oldest are dropped and counted. What is unsent at a stop goes to the state directory (`metrics-queue.txt`, `metrics-queue.blocks/*.zst`) and is sent first after the next start | A continuous spill to disk (would survive a crash or power cut; decided against for the SD card's sake, below) | 🟢 |

**Grafana dashboard** (21 Dec 2026): `tools/grafana/costos-dashboard.json`,
import it in Grafana (Dashboards → New → Import) and pick the
VictoriaMetrics data source (any Prometheus-type data source; the one
variable `ds`). Rows: *Now* (S1, S3, S2, pump, heat output, heat today,
alarm / inhibit / manual), *Temperatures* (S1–S5 with the store maximum
in force; S6–S10), *Pump and control* (speed of CoSTOS, requested before
the supervisor, the BX and manual mode; ΔT with its on/off/speed
setpoints; a state timeline of the ΔT and speed control, anti-seize,
store maximum, alarm, inhibit, safety interventions and manual mode),
*Energy* (heat output, store content and mean temperature, per day: heat,
pump electricity, pump hours, starts), and folded away *Shadow mode*
(the day's comparison, who runs the pump, S1 of both, vbus2influx's data
age) and *HAT, watchdog and health* (self-test, heartbeat, trip, 1-Wire
faults per sensor, S1 front end, PWM readback, metrics buffer, the Pi's
temperature and power, timing). A marker wherever the settings in force
changed. Built by `make_dashboard.py` (the panels in readable Python);
`check_dashboard.py URL` runs every query against a VictoriaMetrics and
checks the layout. Checked against VictoriaMetrics v1.114.0 fed by
`costosd` in shadow mode (with `vbus2influx_*` series beside it) and with
the simulated HAT: 71 queries, 68 with data, the three empty ones being
manual mode (not used in the run) and the Pi's own series (no Pi). The
check caught two queries that VictoriaMetrics refused or answered with two
series where one was meant; both fixed. Not yet loaded into a running
Grafana (none reachable from the test machine): if a panel looks wrong
there, the generator is the place to change it. Daily totals use 1-day
steps, which VictoriaMetrics aligns to UTC midnight (1–2 h off local
midnight).

More queries for Grafana: `costos_temperature_01 or
vbus2influx_temperature_01` (both controllers' collector reading),
`costos_PWM_0_10V_A` against `vbus2influx_PWM_0_10V_A` (speed), and
`costos_shadow_class >= 2` (the seconds with a difference), `costos_store_content_kwh` (energy in the
store over the day), `costos_pi_throttled > 0` (an alert for a weak
supply).

- **Every control cycle (1 Hz)** produces one sample set: all temperatures,
  output states and speeds, pump feedback, ΔT, heat output, heat quantity
  counters, active functions, sensor fault and safety intervention flags.
  Each sample carries the timestamp of the control cycle, not the time it
  was sent.
- **Protocol**: VictoriaMetrics' Prometheus import endpoint
  (`/api/v1/import/prometheus`), text format with explicit millisecond
  timestamps, optional bearer token. One request per second in
  normal operation.
- **Metric names follow the vbus2influx scheme with the prefix `costos`.**
  vbus2influx writes Influx line protocol with measurement `vbus2influx`
  and fields like `temperature_01`, without tags, which VictoriaMetrics
  stores as series named `vbus2influx_temperature_01` with no labels.
  CoSTOS writes the same field names, without labels, under its own
  prefix: `costos_temperature_01`.
  - Every sensor gets a **VBus channel number** in the web interface, so
    the collector sensor that was `S1` on the RESOL becomes
    `costos_temperature_01`. Same for `relay_01` … `relay_05` (speed in %),
    `PWM_0_10V_A`/`_B`, `flow_rate_*`, `irradiation_10`, `pressure_*`.
    Units stay the same (°C, %).
  - Values the RESOL never had (ΔT, heat output, active function, fault and
    safety flags, buffer state) get new names under the same prefix, for
    example `costos_delta_t`, `costos_sensor_fault_01`.
  - *Planned, waits for a pump with a feedback output on the bench:*
    **pump feedback** (iPWM / Grundfos PWM feedback, 5.3), logged per
    pump output, numbered like the relays, whenever a feedback input is
    configured:
    - `costos_pump_feedback_01`: the raw feedback duty in %, averaged over
      the second (the input is sampled continuously at 75 Hz). Raw, so
      that values Wilo describes only as "flow or power information" are
      kept and can be interpreted later.
    - `costos_pump_status_01`: the decoded state as a number: 0 stand-by,
      1 running, 2 warning, 3 temporary error, 4 permanent failure, 5 no
      power, 6 feedback interface damaged.
    - `costos_pump_power_01`: electrical power in W, only for pumps whose
      feedback encodes power (Grundfos: 1 W per %); feeds the statistics
      (6.2).
    - A mismatch between commanded and reported state (stop commanded but
      running, run commanded but stand-by or no power) also raises an
      alarm (`costos_alarm{kind}`, 6.2).
  - **PWM output readback** (6.2, "PWM output check"), with the HAT:
    - `costos_pwm_readback_percent`: the duty measured at the terminal, %;
      `costos_pwm_readback_ok`, `costos_pwm_mismatches_total` and
      `costos_pwm_trip` say whether it matches what was asked for.
    - `costos_watchdog_selftest_ok`: 1 if the last self-test passed (the
      start's, or the nightly one), 0 if it failed.
    - `costos_watchdog_timeout_seconds`: the watchdog timeout measured by
      the last test through the readback on GPIO 20 (the start's to 50 ms,
      the nightly one to the second); a slow drift shows ageing parts long
      before they fail.
    - `costos_watchdog_selftests_total`, `costos_watchdog_selftest_age_seconds`:
      tests so far and the age of the last one; an age well above a day
      means the nightly test never finds a quiet moment.
  - *Not built as series* (the Pi's under-voltage flag is on Settings →
    Diagnostics, now and since the boot): **supply voltage** (6.2,
    "supply under-voltage"):
    - `costos_supply_undervoltage`: 1 while the Pi reports under-voltage,
      else 0.
    - `costos_supply_undervoltage_events_total`: how often it was seen
      since start, so short dips between two readings are not lost.
  - A sensor with a fault is **not written** for that second (a gap in the
    chart), instead of writing a fake value.
  - The prefix is fixed at `costos`, also after CoSTOS has replaced the
    RESOL controller. That way vbus2influx and CoSTOS never write to the
    same series, shadow mode needs no special setup, and the RESOL history
    stays under `vbus2influx_*`. Existing dashboards only need the prefix
    in their queries changed. To show old and new data in one chart, query
    both, for example `costos_temperature_01 or vbus2influx_temperature_01`.
- **Buffering**: a sender thread reads from a queue, so a slow or
  unreachable database never affects the control loop.
  - Samples go into an in-memory buffer: uncompressed for the newest
    `installation.metrics.raw_hours` (default 1), older ones losslessly
    compressed (10-minute blocks, zstd), at most `installation.metrics.buffer_mb` (default 512)
    in all; when full, the oldest are dropped and counted.

    | Sample size, measured (simulated summer day) | Per second | Per day | Rating |
    |---|---|---|---|
    | Sample size, 600-sample blocks | Per second | Per day | CPU per block (x86) | Rating |
    |---|---|---|---|---|
    | Uncompressed text, 56 lines | 2.3 KB | ≈ 200 MB | — | 🟡 RAM if kept long |
    | gzip -6 (until 2026-12-08) | 180 B (13.0×) | ≈ 15.5 MB | 17 ms | 🟡 |
    | `ruzstd` (pure Rust, only its fastest level) | 430 B (5.4×) | ≈ 37 MB | 8.5 ms | 🔴 |
    | zstd -1 / -3 / -9 / -11 / -19 | 86–76 B (26–30×) | ≈ 7.8–6.6 MB | 1.5 ms – 1.1 s | 🟢 up to -9 |
    | zstd -11 with 1 h blocks or a 16 KB dictionary | 82 / 84 B | ≈ 7.1 / 7.3 MB | 108 / 17 ms | 🔴 no gain |
    | **Time stamp once per sample, then zstd -3** | **13 B (176×)** | **≈ 1.1 MB** | **1.2 ms** (+ 2.5 ms to send) | 🟢 **chosen** |
    | Time stamp once, zstd -9 | 10 B (234×) | ≈ 0.9 MB | ≈ 10 ms | 🟡 little more for 5× the CPU |

    About a third of the text is the same 13-digit time stamp on all 56
    lines of a sample; no general compressor removes that by itself, so
    the block stores it once per sample (`@` line) and puts it back
    before sending. The round trip is exact (tested, also for lines that
    don't carry the sample's stamp: they are kept whole behind `!`).

    **Decided 2026-12-08**: 1 h uncompressed (a day would hold about
    200 MB of RAM for no gain: the compression is lossless), then the
    stamp-once form with zstd -3 (the C library, statically linked;
    `ruzstd` compresses worse than gzip today). A block is sent unpacked
    and packed again as zstd -1, with `Content-Encoding: zstd`. **No
    fallback**: VictoriaMetrics reads zstd on
    `/api/v1/import/prometheus` from **v1.114.0 (2025-03-21)**, on the
    LTS line from **v1.110.4**; v1.113.x, v1.110.0–3 and LTS v1.102.x
    reject it (checked in VictoriaMetrics' source at the tags: the
    Prometheus import uses `protoparserutil.GetUncompressedReader`, which
    handles zstd, snappy, gzip and deflate). Uncompressed requests (the
    live hour) work with any version. `buffer.rs` has the full
    comparison.
  - When VictoriaMetrics is back, the newest sample goes with every
    request, so live dashboards recover immediately, and the backlog
    follows oldest first in batches. VictoriaMetrics accepts backfilled
    samples, so the gap fills in. A sample leaves the queue only after a
    2xx answer.
  - **Across a restart** (an update, a reboot during an outage): what is
    unsent at SIGTERM is written to `metrics-queue.txt` (uncompressed) and
    `metrics-queue.blocks/` (the zstd blocks as they are, `NNNNNNNNNN-SSS.zst`; `zstdcat` shows one) and queued first
    at the next start.
  - **Decided (M3, 2026-12-08)**: no continuous spill to disk (the zstd
    segments first planned here). It would also survive a crash or a
    power cut, but writes the SD card all through every outage for a rare
    case; a power cut takes the Pi down anyway. A crash loses at most the
    memory queue.
- **Clock** (`costosd` `clock.rs`): a Pi 4 has no RTC, and a Pi 5's
  keeps time through a power cut only with its optional battery; either
  boots with the time saved at the last shutdown (or a wrong RTC time)
  until NTP syncs. What a power cut does as a whole: bring-up 6.5. While the
  kernel reports the clock unsynchronized (`adjtimex`, read-only: the
  `STA_UNSYNC` flag every NTP daemon clears, chrony, systemd-timesyncd,
  ntpd alike; also in a container, which shares the host's kernel),
  samples are stamped in milliseconds since boot (monotonic: neither the
  wrong wall clock nor a manual step disturbs them) and kept in the
  metric buffer as *held*: compressed like the rest, never sent. When
  the clock is set, one shift (real time minus time since boot) moves
  all of them to real time and they go out (a block only stores the
  shift and applies it when sent). **No time limit** (decided
  2026-12-08): the buffer's 512 MB, over a year, is the only one;
  nothing is ever sent with a time that may be wrong. After 5 min a
  large error banner in the web interface (and a log warning) says what
  to check. **Set by hand**: the kernel keeps reporting "unsynchronized"
  after `date -s`, so it is confirmed on the web interface (Settings →
  Clock, which shows the device's time beside the browser's; W3) or by
  creating the file `clock-set` in the state directory, which the page
  does too; it releases like a sync and is removed. A restart while
  holding saves the held samples with the boot id
  (`/proc/sys/kernel/random/boot_id`); after a reboot they can't be
  placed in time and are dropped (logged). If the status can't be read,
  samples go out at once. Every real-time start logs what the kernel said
  ("clock: the kernel reports it synchronized" / "… unsynchronized",
  with or without metrics), the check of what CoSTOS sees that
  needs no D-Bus (`timedatectl` fails without it, as on DietPi).
  **Decided 2026-12-08**: the kernel status instead of systemd-timesyncd's
  `/run/systemd/timesync/synchronized` file (used until then). The file
  exists only with timesyncd; with chrony, Docker's mount of the missing
  directory created an empty one, and the gate would have held the
  metrics for good. The price: the workspace's `unsafe_code` lint is
  `deny` instead of `forbid`, with the one `adjtimex` call in
  `clock::kernel` allowed (no safe wrapper exists in `std`, `rustix` or
  `nix`); the control crates keep `#![forbid(unsafe_code)]` themselves.
  The systemd unit drops `ProtectClock=` (it blocks the read too) and
  allows `adjtimex` alone; setting the clock still needs `CAP_SYS_TIME`,
  which it doesn't have (exposure 2.4 → 2.7).
  Control itself doesn't depend on wall-clock time beyond the UTC time
  of day (anti-seize window, night check) and the UTC date ("today").
- **Status** in the web interface: the footer shows waiting (compressed,
  held for the clock), memory, sent, dropped and the last error. **After
  24 h in which every request failed**, a large warning banner (decided
  2026-12-08): how long, the last error, how much waits, how many more
  days fit in the buffer. Series `costos_metrics_held` and
  `costos_metrics_failing_seconds` for Grafana.
- **Events and mails** (15 Dec 2026, `costosd` `metricswatch.rs`), so a
  person hears of it without looking at the page. Each comes once per
  episode; with "system" ticked on Settings → Integrations they are
  mailed (6.7):

  | Event | When | Level | Rating |
  |---|---|---|---|
  | VictoriaMetrics unreachable | every request has failed for **1 h** (a VictoriaMetrics update or a router restart makes none), with the last error, what waits and how many more days fit | warning | 🟢 |
  | "Solved: VictoriaMetrics reachable again after about …" | the first request that succeeds after that | info, mailed with "cleared" | 🟢 |
  | The metrics buffer is 80 % full | the buffer holds 80 % of its limit (with 512 MB that is months of outage) | warning | 🟢 |
  | Metrics samples are being dropped | the dropped count grows: the oldest samples are lost for good | alarm | 🟢 |

  The last two come once per outage: again only after VictoriaMetrics
  was reachable and the buffer below half. (Re-arming on the size alone
  repeated them within one outage, each time waiting samples were
  compressed into a block; soak test, 8.6.)
  Over MQTT (6.8) the alarms are the `alarm` / `alarms` values of the
  state; the metrics events above are not published there.

**Precision (decided 2 Dec 2026).** Measured and computed as finely as
the electronics allow, *shown and sent* in 0.1 K, like vbus2influx and
the BX display:

| What | How good | Consequence | Rating |
|---|---|---|---|
| Pt1000, absolute | Class B (the usual kind): ±(0.3 K + 0.5 % of the temperature), so ±0.4 K at 20 °C, ±0.6 K at 60 °C, ±0.9 K at 120 °C | A second decimal says nothing about the true temperature | — |
| HAT electronics | ±0.3 K uncalibrated, about ±0.1 K after the two-point calibration (10.2, SW11); about 0.10–0.17 K RMS noise per reading at 25–200 °C (5.1) | Each reading's second decimal is noise | — |
| Averages over time | 60 readings average the noise down to about 0.015 K, so slow trends below 0.1 K are real | Keep them: but rounding each reading to 0.1 K loses nothing here, because the noise (0.12 K) is larger than the step and the rounded readings average out to the true value | 🟢 |
| Control | ΔT is a difference (offsets partly cancel), hysteresis several kelvin | Works **unrounded**; rounding in the control path would only add error | 🟢 |
| Metrics, `/api/status`, web page, history | — | **0.1 K** for temperatures, ΔT and the settings in K; whole W for power and Wh; 0.01 kWh; 0.1 % for percentages; integers and flags as they are; the vbus2influx passthrough as it arrives (already rounded). One rule by series name (`costosd/src/metrics.rs: decimals`) and one at the snapshot (`webview.rs: tenth`) | 🟢 |

Only the noise-free simulator shows 0.1 K steps in its charts; real
readings do not.

### 6.6 Deployment

- A **native systemd service** is the primary target. *Built (M3)*:
  `packaging/costosd.service` (`Type=notify`, `WatchdogSec=30`, runs as
  root without capabilities in a strict sandbox, exposure 2.7) and
  `packaging/costosd.default`; installing it is in bring-up 5.
- **Docker** works too (the image is built by CI for amd64 and arm64,
  with the bring-up tool), `--privileged` for the HAT.
- **No release binaries** (a tarball or `.deb`): decided against on
  22 Dec 2026, the Docker image is what runs. The systemd unit stays for
  whoever builds `costosd` themselves.


### 6.7 E-mail notifications

Optional, off by default, set up under Settings → Integrations.

- **Server:** any SMTP server (own mail server, provider account), with
  STARTTLS or implicit TLS, user name and password or app password; one or
  more recipients. A "send test mail" button checks the settings. Sent
  with the `lettre` crate.
- **What triggers a mail** (each can be switched off):
  - every alarm from the function checks (6.2): sensor fault, no
    circulation, ΔT too high, night circulation, pump feedback error or
    mismatch, PWM output check or watchdog self-test failed, supply
    under-voltage, store maximum reached;
  - safety interventions: collector emergency shutdown, store hard limit,
    watchdog trip seen after a restart;
  - VictoriaMetrics unreachable for an hour, its buffer 80 % full,
    samples dropped (6.5, built 15 Dec 2026);
  - CoSTOS started after an unclean stop or a power cut;
  - **cleared:** a second mail when the alarm is gone.
- **No mail floods:** one mail per alarm kind until it clears, a minimum
  gap between mails (for example 15 min), and alarms that arrive close
  together are combined into one mail. A flapping sensor gives one mail,
  not hundreds.
- **Content:** what happened, since when, the current values (temperatures,
  pump state and feedback), and a link to the web interface.
- **Never in the way of control:** mails go through a queue and a separate
  task, like the VictoriaMetrics push. A slow or unreachable mail server
  changes nothing in the control loop; unsent mails are retried for a
  while, then dropped with a log entry.
- **Limit:** a controller that is dead, unpowered or offline can't send a
  mail about it. For that case the documentation recommends a "no data"
  alert in VictoriaMetrics or Grafana (series `costos_*` stops updating),
  which runs on another machine.

**Implemented (14 Dec 2026).** How it works now, and where it differs
from the plan above:

| Part | How | Rating |
|---|---|---|
| Settings | `mail` section of the settings document (format 5): on/off, server, port, STARTTLS / TLS / unencrypted, user, sender, recipients, a link to the web interface, the minimum gap (15 min), and four switches: alarms, safety, CoSTOS itself, "also when it's over". Checked by `costos_config::mail` (addresses, no login over an unencrypted connection). Applies live, no restart | 🟢 |
| Password | Its own file `mail-password` in the state directory (0600), set or removed on the page, never shown, never in a revision (like the metrics token) | 🟢 |
| Settings → Integrations | The form (draft → review → apply), the password, and **Send test mail**, which sends with the saved settings and shows the server's answer | 🟢 |
| What triggers a mail | **The event log** (7.4 slice 2): every alarm and warning of the switched-on kinds (sensor faults, no circulation, ΔT too high, night circulation, swapped sensors, the inhibit; supervisor interventions; the daemon's own problems: the watchdog, the clock, VictoriaMetrics unreachable for an hour, the metrics buffer 80 % full or dropping samples, 6.5), and with "cleared" the matching "it's over" events and acknowledgements. Not the store maximum (a full store on a sunny day is normal), not the pump, shadow differences, settings or users | 🟢 the same words as the overview and `/events` |
| Unclean stop | A marker file `running` in the state directory, created at the start, removed at a clean stop; still there means a power cut, a crash, a kill or the stall guard, logged as a warning event (and mailed) | 🟢 |
| No floods | `costosd` `mailer.rs`: the first event opens a batch, sent 30 s later (events that come together share a mail) and never sooner than the gap after the last one; everything in between joins it, at most 100 events a mail. A flapping sensor: one mail per gap | 🟢 tested |
| Content | Subject: the first alarm or warning (+ how many more); text: each event with local date and time, then the values now (every configured sensor, the pump, the inhibit, active alarms and problems), then the links to the web interface and `/events` | 🟢 |
| Never in the way | The web interface hands each event to the mail thread through a channel that never waits; the thread sends with `lettre` (rustls, ring, the Mozilla roots compiled in: the image has no CA store, no OpenSSL). A failure is retried every 5 min, given up after 6 h with a log line; a stop doesn't wait for a mail | 🟢 |
| Not yet | The pump feedback, PWM readback and supply alarms of the list above come with the HAT's diagnostics as events once they exist ("buffer full" for the metrics: done, 6.5) | 🟡 |

---

### 6.8 MQTT and Home Assistant

**Implemented (21 Dec 2026).** Optional and **off by default**: nothing
is sent until a user ticks "Publish to MQTT" on Settings → MQTT & Home
Assistant and applies the draft. **Read only**: CoSTOS subscribes to
nothing and takes no commands over MQTT; acknowledging alarms from Home
Assistant goes through the HTTP API with a token (7.5).

| Part | How | Rating |
|---|---|---|
| Settings | `mqtt` section of the settings document (`costos_config::mqtt`): on/off, broker host and port (1883, with TLS usually 8883), TLS on/off and the CA certificate for an own CA (format 8, 22 Dec 2026), user, client id (1–23 letters, digits, `-`, `_`; MQTT 3.1.1's limit), topic (`costos`), discovery on/off and its prefix (`homeassistant`), the interval for the values (10 s, 1–3600). Checked before a revision is accepted. Applied live: a change closes the session and opens a new one, no restart | 🟢 tested |
| Password | Its own file `mqtt-password` in the state directory (0600), set or removed on the page, never shown, never in a revision, in the backup only with the secrets box ticked (like the mail password, 6.7) | 🟢 |
| Settings page | `/settings/mqtt` (`costos-web/src/mqtt.rs`, `page.rs`): the form (draft → review → apply), the password, and **Test the connection**: a plain MQTT 3.1.1 CONNECT with the saved settings and client id `<id>-test`, 5 s timeout, then the broker's answer in words (accepted, bad user name or password, not authorised, …). Publishes nothing | 🟢 tested against a fake broker and Mosquitto |
| Topics | `<topic>/status`: `online` / `offline`, retained; `offline` is also the **last will**, so the broker sends it when CoSTOS disappears without a word (power cut, crash). `<topic>/state`: one JSON object, retained: `s1`…`s10` (°C, null when unconfigured or faulty), `pump_percent`, `requested_percent`, `pump_on`, `delta_t`, `heat_w` (0 while the pump is off; null only while it runs and the output can't be computed), `store_kwh`, `heat_kwh`, `pump_kwh`, `pump_hours`, `pump_starts`, `alarm`, `alarms` (the active ones as text; both without the store-maximum notice, so an alarm automation doesn't fire on every sunny afternoon), `store_max` (the notice), `inhibit`, `intervention`, `interventions`, `latched`, `manual` (manual mode's %, null when automatic), `mode` (normal, shadow …), `time` (ISO 8601 in UTC, `2026-12-22T00:14:05Z`) | 🟢 |
| When | The state every interval, and **at once** when the pump starts or stops, an alarm comes or goes, the inhibit or an intervention changes, manual mode starts, changes or ends. QoS 0 for the state (the next one follows soon), QoS 1 for `offline` at a clean stop | 🟢 |
| Discovery | With discovery on: one retained config per entity at `<prefix>/<component>/<client id>/<key>/config`, all on one device "CoSTOS" (manufacturer, model, software version), availability from `<topic>/status`. Sensors: S1–S10 (only the configured ones; an unconfigured one gets an empty config, which removes it from Home Assistant), pump %, ΔT, heat output (W), store energy, heat and pump energy (kWh, `total_increasing`, for the energy dashboard), pump hours, pump starts, alarms (text). Binary sensors: pump on, alarm, store maximum reached (device class `heat`), inhibit, intervention, manual mode (templates give Home Assistant's own `ON`/`OFF`). Entity ids are suggested with `default_entity_id` (`sensor.costos_s1`, …), which replaced `object_id` in Home Assistant 2025.10. Sent at every connect and again when the set of configured sensors changes | 🟢 |
| **TLS** (22 Dec 2026) | Off by default (a broker in the own network). On, the broker's certificate is **always** checked: against the public CAs (Mozilla's list, built in), or, if one is pasted, only against the own CA. The name in the settings must be in the certificate. There is no "accept any certificate": it would hand the password to whoever answers. A failure says what to do (own CA missing, wrong name, expired or CoSTOS's clock wrong, the CA certificate used as the server's, not a TLS port). A private key pasted as the CA is refused and not stored | 🟢 |
| The client | `costos-web/src/mqtt_client.rs`, ours: the five packets a publisher needs, over TCP or TLS, for the daemon and the connection test alike. Until 22 Dec 2026 it was the crate `rumqttc`; its TLS feature brings a `rustls-webpki` with three open advisories (RUSTSEC-2026-0049, -0098, -0099), which cargo deny refuses (8.9), and there is no newer release. TLS is the `rustls` with `ring` the alarm mails use. A ping goes out every 15 s, also while values do; no answer for 10 s is a lost connection | 🟢 |
| Never in the way | `costosd` `mqtt.rs`, a thread of its own that only reads the web interface's latest snapshot; connecting (name, TCP, TLS, login, 5 s each at most) happens in a second one, so a stop never waits for it. A broker that is gone is retried from 1 s, doubling to 60 s, logged once per outage (`mqtt: …` lines in the journal). A stop ends it within about a second | 🟢 tested (no broker: stop in < 1 s) |
| Tested end to end | Mosquitto 2.0.18 with a user and password, `costosd --sim`: `costos/status online`, 24 discovery configs (S6–S10 removed as unconfigured in the simulator), the state every interval; after `kill -9` of costosd the broker published `offline` (the last will) | 🟢 |
| TLS tested | Unit tests against a TLS server with certificates made on the spot (needs the `openssl` command): own CA by name and by address; public CAs only, another CA of the same name, wrong name, expired, CA as server certificate: each refused before the login is sent. Mosquitto 2 over TLS with a password: 100 s without values (pings only), `kill -9` (the broker publishes `offline`), the broker restarted (back after 2 s), the broker frozen (noticed, back once it runs), a clean stop (`offline`, 1.3 s) | 🟢 |
| Not built | Commands (set values, acknowledge) over MQTT; client certificates; the metrics events (6.5) as MQTT alarms | 🟡 |

**In Home Assistant**: the Mosquitto broker app (add-on) and the MQTT
integration with discovery on (its default); a user for CoSTOS in the
broker. Then the device "CoSTOS" appears under Settings → Devices with
every value above. **[docs/home-assistant.md](home-assistant.md)** has
the steps, the entity ids, a dashboard card and automations (alarm,
inhibit, offline, manual mode left on), all checked in a real Home
Assistant 2026.2.3 with Mosquitto and the simulator (21 Dec 2026): the
entity ids are the ones discovery created, every automation was
triggered and fired, the card was opened in the frontend. That check
found that `alarm` included the store-maximum notice; it now has its
own `store_max`.

## 7. Web interface

The web interface is the only user interface. It shows the live state of the
system and is where **everything** is configured: from first setup (which
sensor is on which input) to control parameters and integrations. Nobody
should ever need to edit a file or open a shell to run CoSTOS.

**Implemented**, in `crates/costos-web`, served by `costosd` at the
settings' web address (default `0.0.0.0:8080`): readable without a
login, the live overview, the history (own memory, longer ranges from
VictoriaMetrics) and the events; with a login, the settings pages
Installation, Sensors, System, Integrations (alarm mails), Alarms,
Clock, Revisions, Users, API tokens and Backup, each change through the
draft, review and apply (W1–W6, 2026-12-08 to 12-15). Every page has a
light / dark / auto switch in its header. Tested in light and dark mode,
on desktop and phone widths, with the simulator, the simulated HAT and
in shadow mode. Settings → Diagnostics and manual mode followed on
21 Dec (7.1). **Not built:** the setup wizard, the output test (slice 7,
7.1).

| Slice | Content | Status | Rating |
|---|---|---|---|
| 1 Overview | Banners (alarms, safety interventions, inhibit, sensor faults); server-drawn system diagram (heating circuit with heat pump, house and S6–S8, measured only; the fresh-water coil's cold inlet with S9 and hot outlet with S10 at the store top, measured only; the store to scale from the settings (W6) with its coils and its stratification on a cool-warm scale; the solar loop with collector, pipes with moving dashes while the pump runs and the pump with its speed; S1–S10 with values or faults; on a phone it scrolls sideways at a readable size); cards for pump, control, shadow comparison (BX pump and speed, this second, today's agreement) and counters (with hot-water draws today where S9/S10 exist); live every second over SSE, a 5 s refresh without JavaScript; `GET /api/status` (JSON), `GET /healthz` | **done** | 🟢 |
| 2 Events | `/events` (open, like every page that only shows) and `GET /api/events?since=SEQ` (`costos-web/src/events.rs`). Most events come from comparing two consecutive snapshots, in the overview's own words: the pump on (with speed and why: ΔT, anti-seize, purge) and off (with why: ΔT, store maximum, supervisor, inhibit), alarms raised and cleared (S1–S5 sensor faults among them), the inhibit, supervisor interventions, S6–S10 failing or back, the daemon's own problems, a new settings revision with its note and author. `costosd` adds what the snapshots can't show: its start (mode, revision) and stop, latched alarms restored, acknowledgements with who, a restart for installation settings, the clock synchronized or set by hand, each difference to the BX starting and ending. The users pages add who added or removed a user or changed a password. Newest first, a filter per kind, 200 a page with "older"; times as the display settings say (the browser's zone by default, 6.3 "Time"; the configured zone without JavaScript). Kept: the newest 5000 in memory and in `events.jsonl` in the state directory, one JSON line appended per event (a few dozen a day), rewritten with the newest 5000 at 10 000 lines, a damaged line skipped. The Server-Sent Events stream moved from `/events` to `/live` for it | **done** (2026-12-14) | 🟢 |
| 3 History | **From the own memory: done.** Settings → Installation, history days (default 7, at most 31; packed, about 0.1 MB a day in shadow mode, 0.5 MB with the HAT), `GET /api/history`, and the page `/history` (below): temperatures, pump speed (CoSTOS, requested, BX) and heat output on one time axis, alarm periods shaded, one crosshair and tooltip across all charts, legend toggles, range presets, table view, light and dark. **Longer ranges from VictoriaMetrics: done** (2026-12-15, below): 31 days, 90 days and a year, read only, where VictoriaMetrics is set up | done | 🟢 |
| 4 Login and security | 7.5: users, first user with the setup code, sessions, CSRF, guessing guard, the users page; API tokens | **done** (W1, 2026-12-08; tokens 2026-12-14) | 🟢 |
| 5a Settings → Installation, Sensors (W2) | **Installation**: web address, history days, VictoriaMetrics address, buffer and clock wait, its token (a file of its own, never shown), the PWM frequency with "higher is not better" and the "Which frequency?" guide. **Sensors**: every 1-Wire probe known or found (the reader scans the buses every 30 s), its value, the clone check as a chip (genuine, suspect, clone, missing; the reasons on hover) with a box linking Chris Petrich's survey, its slot and offset (kept with the probe's ROM ID), found-but-unassigned probes first, forget for one no longer on a bus, add by ROM ID, S1's offset. Both save a draft; **Review** lists the changes field by field, marks those read only at a start ("restart"), applies with the user as author and a note, refuses a draft someone else overtook | **done** (2026-12-13) | 🟢 |
| 5b Alarms, Clock, Revisions (W3) | Acknowledge latched alarms and the inhibit, confirm a clock set by hand, list and restore revisions (through the draft and review) | **done** (2026-12-13) | 🟢 |
| 5c Settings → System (W5) | Every control setting on one page, by section: when the pump runs (ΔT), store maximum, pump speed (controller PI or steps, start profile kick/ramp/soft kick), anti-seize run and purge, emergency limits, and folded away the plausibility checks, heat quantity (flow table or fixed) and the store (volume and shape, W6). Each field in its own unit (an idle limit in hours, the purge interval in days), with its range, a sentence on what it does and, where it differs, a chip with the reference installation's value; a choice shows only the chosen variant's fields. Built from one table (`costos-web/src/system.rs`), so a new document field needs one line there (a test fails until it has one). The page checks numbers, ranges and times; the control's own check names the field when saving. Saves a draft like 5a; applies within a second, no restart; the review shows each path with the page's label | **done** (2026-12-14) | 🟢 |
| 5d Integrations, API tokens, Backup | Alarm mails with a test button (6.7); API tokens (7.5); one backup file with settings, users, tokens and counters, restored through the draft (6.3) | **done** (2026-12-14) | 🟢 |
| 6 Manual mode | With timeout; safety limits stay | **done** (2026-12-21, 7.1) | 🟢 |
| 7 Settings → Hardware, setup wizard | Sensor assignment with live readings: **done in 5a**; output test, the wizard | not built; the output test waits for the HAT, the wizard for a second installation | 🟡 |

**The store in the diagram comes from the settings** (W6, 2026-12-14):
the `store` section holds, beside the volume, the height and diameter,
the solar coil's two connections, an optional second (heating) coil
and the heights of S2 and S3, all in mm above the floor as in a data
sheet; edited on Settings → System → Store, checked (every height inside
the vessel, each coil's lower connection below its upper one, the
heating coil above the solar one, S2 below S3) and applied live. The
drawing is always 300 units high; the width follows the diameter in the
same scale, kept within 70–140 units so a slim or squat store leaves
room for the pipes and badges. Without a second coil the heating circuit
(heat pump, house, S6–S8) is not drawn. The rest of the plant (the
collector, the pump on the return, the fresh-water connections at the
top with S9/S10) is drawn as in the reference installation.

**CoSTOS's own history** (`crates/costos-web/src/history.rs`). The
daemon keeps every control second of the last history days (Settings →
Installation) in
memory, independent of VictoriaMetrics, so the web interface can show
"this afternoon" even when VictoriaMetrics is down or not set up:

| Part | How | Rating |
|---|---|---|
| Content per second | S1–S10, pump speed commanded and requested, the BX's speed (shadow mode), ΔT, heat output, ΔT state, alarm / inhibit / intervention flags; 64 bytes unpacked (measured, with ten temperatures) | 🟢 |
| Length | Settings → Installation, history days: default 7, 1–31 . Memory grows as it fills | 🟢 |
| Packing (`history/codec.rs`) | The newest ten minutes stay unpacked (a push costs nothing); every full ten minutes become a block. Per block and column: fixed point (0.01 K, 0.1 W) → difference to the previous second (time: minus 1000 ms) → zigzag (small ± numbers stay small) → varint (7 bits a byte: a held value is one `0` byte), all 600 values of a column next to each other → zstd level 9 over the block (the C library, as for the metric buffer). zstd finds runs of held values, the repeating 5-second step pattern and constant columns by itself. Until 2026-12-08 hand-written bit packing in groups of 64 with sparse groups for held values; zstd halves the memory and replaces about 200 lines of bit arithmetic by about 80 (comparison in `codec.rs`). The same family of methods as time-series databases (delta, then a general compressor) | 🟢 |
| Lossless? | Values arrive in 0.1 K already (6.5, precision); after the fixed-point step, exactly (round trip tested on random data with gaps and missing values). The step rounds to 0.01 K and 0.1 W: vbus2influx's 0.1 K values are kept exactly, the HAT's 0.12 K noise is ten times coarser. Speeds, state, flags and the millisecond time stamps are not rounded | 🟢 |
| Memory, measured | Example `history_size` (7 days each): recorded BX days via vbus2influx (shadow mode) **0.62 B/s, 0.05 MB a day, 103× smaller than unpacked** (bit packing until 2026-12-08: 1.19 B/s, 54×); the same days with HAT-like noise on S1–S8 (0.12 K RMS, handed over in 0.1 K as costosd does) 3.16 B/s, 0.27 MB a day, 20× (before: 5.64 B/s, 11×); the HAT with all ten sensors noisy about 4 B/s, 0.35 MB a day, 11 MB for 31 days (estimate, two more noisy columns); smooth synthetic 0.41 B/s, 156× (before: 62×). Since SW14 a sample holds ten temperatures (S9/S10 absent cost almost nothing). Noise is what costs: it cannot be compressed | 🟢 |
| Further gain, not done | A coarser step for the HAT (0.05 K) would save about a quarter, but rounds (lossy). Per-block summaries would let queries over months skip the unpacking, so `--history` could go past 31 days (a year of HAT data ≈ 130 MB) | 🟡 options |
| Time stamps | The same as the metrics: wall clock in shadow mode, the simulator's own time line otherwise; a clock step back clears it (it must stay sorted) | 🟢 |
| `GET /api/history` | The own memory. `?seconds=3600` (the last hour, counted back from the newest sample) or `?from=MS&to=MS` (Unix ms), `&points=N` (default 720, at most 5 000). Averaged down into equal buckets of whole seconds: means for temperatures, speeds and power (pump off = 0 W), the last state, flags true if set at any second (a one-second alarm never averages away). Columnar JSON: `step_seconds`, `t`, `temps` (S1…S8), `speed`, `requested`, `bx_speed`, `delta_t`, `heat_w`, `delta_t_status`, `alarm`, `inhibit`, `intervention`; `null` where a bucket had no valid value | 🟢 |
| Restart | **Kept across a clean stop** (2026-12-10): written once at SIGTERM as `history.bin` in the state directory (the packed blocks as they are, about 11 MB for 31 days of HAT data, atomic), read and removed at the next start, so an update or a reboot keeps it. Every block is checked at loading; a damaged file is dropped with a warning. A crash or a power cut starts empty (nothing written while running: SD wear); a clock behind the saved history clears it (said in the log). VictoriaMetrics keeps the long view | 🟢 |
| Page `/history` | `assets/history.js`, plain JavaScript drawing SVG (no library, no build). Three or four charts as small multiples on one time axis, never two y-scales in one chart: temperatures °C in two charts, solar loop and store (S1–S5) and heating and fresh water (S6–S10, shown only where measured), at most five series each so every sensor keeps a distinct colour in the fixed order (sensors without any value are left out), pump speed % (CoSTOS solid, requested dashed, the BX in shadow mode), heat output W. Periods with an alarm or the inhibit shaded in all three. One crosshair across the charts snaps to the nearest point; one tooltip lists every series there, values first (mouse, touch, and the arrow keys on a focused chart). Legend entries switch series off and on. Range presets (1 h, 6 h, 24 h, 7 days, 31 days, up to the history days kept; beyond them from VictoriaMetrics), refetch every 60 s (the old drawing stays, dimmed, while loading), and a table view with every point. Colours: the validated eight-slot categorical order, stepped for the light and the dark surface (checked with the palette validator; three light slots are below 3:1, so tooltip and table carry every value too). Steps are rounded up to readable lengths (2 min, not 81 s) | 🟢 |
| Longer ranges | From VictoriaMetrics, read only (below). The own memory stays the part that always works | 🟢 |
| Cost to the control loop | One push per second under a write lock held for nanoseconds (packing a block every ten minutes: well under a millisecond). A query copies the block list under the read lock (shared, microseconds) and unpacks after releasing it, so the loop never waits for a browser. All 31 days: about 0.2 s here, around a second on a Pi; 7 days about 45 ms here (one zstd context per thread, reused) | 🟢 |

**The long history** (`crates/costos-web/src/vmhistory.rs`, 2026-12-15).
VictoriaMetrics already gets every second (6.5), so ranges beyond the own
memory are read from there instead of keeping months on the SD card. It is
**read only**: CoSTOS asks, it never writes, deletes or changes anything
there by this path. The own memory keeps working without it (an outage,
a restart, no VictoriaMetrics at all), which is why `history.bin`, the
counters, the latched alarms and the unsent metrics are still saved at a
clean stop: VictoriaMetrics holds the past, CoSTOS's state is its own.

| Part | How | Rating |
|---|---|---|
| When | Only with a metrics address on Settings → Installation. Then `/history` adds the ranges beyond the own history days: 31 days (if fewer are kept), 90 days and 1 year, the buttons with a dashed border ("from VictoriaMetrics"). Without an address the page is as before | 🟢 |
| `GET /api/history/long` | `?seconds=N` (the last N seconds of the wall clock, 1 h … 400 days; default 90 days) and `&points=N`. The same JSON as `/api/history`, so the charts draw it unchanged (`kept_seconds` and `memory_bytes` are 0). 404 without a metrics address; 502 with VictoriaMetrics' own words when it fails (unreachable, the token refused, a limit), e.g. `HTTP 400: … unsupported path requested` | 🟢 |
| Queries | `GET /api/v1/query_range` with the metrics address and the metrics token (`Authorization: Bearer`), ten per range: one for all temperatures (`avg_over_time({__name__=~"costos_temperature_(0[1-9]\|10)"}[step]) keep_metric_names`, the name says which sensor; not `_11`/`_12`, which shadow mode mirrors from the BX and the charts don't show), one each for the speed, requested speed, the BX's speed (`vbus2influx_PWM_0_10V_A`, where vbus2influx writes to the same VictoriaMetrics), ΔT, heat output, ΔT state, alarm, inhibit and the safety flags | 🟢 |
| Same meaning as the own memory | Means for temperatures, speeds and ΔT; heat output as `sum_over_time(…)/step`, because `costos_heat_power_w` isn't written with the pump off (6.5), so those seconds count as 0 W as in memory; the ΔT state's last value; alarm, inhibit and interventions true if set at any second of the step (`max_over_time`), so a short alarm never averages away. 900 °C and more counts as "no value" (shadow mode mirrors the BX's unused inputs as 999.9) | 🟢 |
| Steps | Rounded up to a whole length (1, 2, 5, 10, 15, 30 min, 1, 2, 3, 6, 12 h, 1 day, 2 days, 1 week), buckets on whole hours and days (UTC). The page asks for at most 400 points from VictoriaMetrics: a year in daily means (12 h points would zigzag between morning and afternoon), 90 days in 6 h, 31 days in 2 h | 🟢 |
| Pieces of 120 days | VictoriaMetrics refuses, by default, to read more than **30 million samples of one series in one query** (`-search.maxSamplesPerSeries`; HTTP 422). A year at one sample a second is 31.5 million, so the first version failed on "1 year" against a real VictoriaMetrics (the fake server had no such limit). Each query is now asked in pieces of at most 120 days (10.4 million samples per series) and joined: a year is 4 pieces per query, 40 requests; no gap and no double at the joins (unit test, and the check below). No VictoriaMetrics flag needs changing | 🟢 |
| Load | **Measured** (below): 31 days 0.5 s, 90 days 1.5–2.6 s, a year 6–15 s, with VictoriaMetrics' answer cache cleared each time (the first look at a range). A year reads about 790 million samples (25 series × 31.5 million). The daemon runs the queries outside its web thread (the live page keeps updating), keeps each answer for 5 minutes, and the page refreshes a long range every 10 minutes instead of every minute; VictoriaMetrics also keeps its own cache, so a second look is fast. 30 s timeout per request. A newer click on the page aborts the older request (its answer is ignored); the daemon still finishes the queries already running for it | 🟢 measured, 🟡 on a Pi |
| Token | The metrics token is used for reading too. Plain VictoriaMetrics with `-httpAuth.*` or a bearer token: works as is. Behind **vmauth** with a write-only user (only `/api/v1/import/prometheus`), reading needs that user to be allowed `/api/v1/query_range` as well, or the page shows VictoriaMetrics' "403" | 🟡 check |
| Tested | Unit tests against a fake VictoriaMetrics (the grid, the pieces of a year, the values, 999.9, the flags, the token, the cache, an unreachable server, the 404 and 502 answers), and **against a real VictoriaMetrics v1.114.0** (2026-12-15, below): a year of per-second data, the three ranges timed, one day of the chart compared with VictoriaMetrics' own instant query and with the generated data, the page clicked through | 🟢 |

**Measured against a real VictoriaMetrics** (2026-12-15). VictoriaMetrics
v1.114.0 (the oldest CoSTOS supports), default flags, in the 2-core cloud
sandbox (x86, 8 GB), filled with a year of synthetic per-second data in
shadow mode: the 25 series the queries read plus the BX's two 999.9
inputs, as costosd writes them (one decimal), through the same import path
(`/api/v1/import/prometheus`), 758 million samples in 4.5 min. The values are made up
(a season, a random weather per day, a sun curve, a store that loads, a
90 s alarm every 37 days and a 20 s intervention every 53 days), so the
disk size (52 MB) says nothing about real data; the times do, since
VictoriaMetrics reads every sample either way.

| Range | First look (3 rounds, cache cleared) | Points | Short events kept | Rating |
|---|---|---|---|---|
| 31 days | 0.50 / 0.49 / 0.52 s | 372 of 2 h | the one alarm | 🟢 |
| 90 days | 2.57 / 1.62 / 1.52 s | 360 of 6 h | 2 alarms, 2 interventions | 🟢 |
| 1 year | 14.55 / 6.03 / 12.07 s (on the page: about 10 s, "Asking VictoriaMetrics …") | 365 of 1 day | all 10 alarms, all 7 interventions | 🟡 slow, but once per 5 min |
| 1 year, before the pieces | failed: HTTP 422, 30 million samples per series | – | – | 🔴 fixed |

The correctness check: the daily point for 4 July 2026 had an S1 mean of
33.702427 °C and a heat output of 240.7539 W, equal in all three: the chart's
point, VictoriaMetrics' own `avg_over_time(costos_temperature_01[1d])` and
`sum_over_time(costos_heat_power_w[1d])/86400` for that day, and the mean
of the generated text itself (86 400 seconds counted). So the buckets sit on
the right day and the heat counts pump-off seconds as 0 W. The same check
for 18 June: 43.195667 against VictoriaMetrics' 43.19566782.

**On the Pi.** A Raspberry Pi 5 core is slower than this sandbox's; a year
there may take two to three times as long (an estimate, not measured).
It stays usable because it is asked once per 5 minutes at most and only
when someone opens that range; the 31 and 90 days stay around a few
seconds. To measure your own: `cargo run --release -p costos-web --example
vm_long_check -- http://HOST:8428` (the times and the one-day check, read
only; it clears VictoriaMetrics' answer cache before each range).

[Screenshot: a year from the real VictoriaMetrics with the synthetic data](img/history-long.png) (the seasons and the day-to-day zigzag of the made-up weather are the generator's; the page, the queries and VictoriaMetrics are real).

### 7.1 Pages

The plan, with what exists (🟢 built, 🟡 partly, 🔴 not built):

| Page | Content | Built |
|---|---|---|
| **Overview** | System diagram (collector, pipes, store, pumps) with live temperatures; the store is drawn to scale from its configured shape (dimensions, coils, connections, sensor positions; example: [reference store](img/store-reference.svg)), pump state and speed, ΔT, current heat output. Active alarms and safety interventions on top. Updates live. | 🟢 |
| **History** | Charts of temperatures, pump speed and heat output. The last history days (default 7, at most 31) from CoSTOS's own memory, every second, also without VictoriaMetrics; longer ranges (up to a year) read from VictoriaMetrics where it is set up (7, "The long history"). | 🟢 |
| **Manual mode** | Per output OFF / AUTO / ON / speed %, with a mandatory timeout after which it returns to AUTO. Clearly shows that the safety limits still apply. | 🟢 **Settings → Manual mode** (21 Dec 2026; `costosd` `manual.rs`, `costos-cycle` `with_manual`, `costos_web::doc::ManualRequest`). One output so far, the solar pump: off, on (100 %) or 1–100 %, for 1 min … 12 h (always; a forgotten "off" would let the collector stagnate on every sunny day), or back to automatic now. **Where it acts**: the manual duty replaces the control's request in front of the safety supervisor, so the collector and store emergency limits, a faulty sensor and the minimum off time still stop the pump, and the inhibit and the HAT's trip still hold it off (tests in `costos-cycle`: a manual 100 % with the collector at 140 °C stays off; with the trip, 0 %). The store maximum does **not** apply (a control setting; the store emergency limit at ≤ 95 °C does). The control keeps running underneath, so automatic takes over seamlessly. **Never forgotten**: it ends by itself with an event; it is not saved, so a restart is automatic; an orange banner on the overview ("Manual mode: pump at 35 % until 14:17, set by alex · change or end it"), "running (manual mode)" on the pump card, the reason "manual mode" on the pump's on/off events, `manual` in the MQTT state with a "Manual mode" binary sensor, and `costos_manual_active` / `costos_manual_percent` (−1 automatic) in the metrics. Only where CoSTOS drives the pump: in shadow mode the page says to use the BX's own. The page writes a request file (`manual-request`) that the control loop takes within a second, like the acknowledgement. Tested end to end in the simulator (35 % for a minute, automatic again on time) |
| **Events** | Log of state changes, sensor faults, safety interventions and config changes (who, when, what). | 🟢 |
| **Settings → Hardware** | Board, Pt1000 inputs and 1-Wire buses with a **bus scan** (lists every DS18x20 found with ROM ID, chip type and live reading; new or missing sensors are highlighted), per sensor: name, VBus channel number, calibration offset, live reading; outputs (relay/SSR/PWM, PWM profile and frequency, **test button**), flowmeter. | 🟡 the bus scan, offsets and the PWM frequency are on Settings → Sensors and Installation; no output test, no board choice |
| **Settings → System** | Hydraulic layout (which sensor is collector/store bottom/store top, which output is the solar pump), the store's shape (dimensions, coils, connections, sensor heights) for the overview drawing, and the control functions with their parameters (ΔT on/off, setpoint, store max, optional functions). Each parameter has a short explanation, unit, allowed range and default. | 🟢 except the hydraulic layout (fixed to the reference installation's) |
| **Settings → Integrations** | VictoriaMetrics (URL, auth, buffer size), MQTT + Home Assistant discovery, e-mail notifications (SMTP server, recipients, which events), each with a "test" button. | 🟢 e-mail and MQTT & Home Assistant (6.8), each with its test; VictoriaMetrics is on Settings → Installation |
| **Settings → Users & access** | Users, passwords, API tokens. | 🟢 (Users, API tokens) |
| **Settings → Backup** | Download/upload the whole config, list of config revisions with diff and one-click rollback. | 🟢 (Backup; Revisions) |
| **About / Diagnostics** | Version, uptime, watchdog state, board temperature, update check. | 🟢 **Settings → Diagnostics** (21 Dec 2026; `costosd` `diag.rs`, `costos_web::diagnostics`): every 5 s the daemon reports on itself in seven groups, each row in words and rated 🟢🟡🔴, groups with a problem first. **CoSTOS**: version and the commit the image was built from (Docker build argument `COSTOS_COMMIT`, CI's `github.sha`), how long the control loop runs, mode, settings in use, the source's status line, how late the last second started. **Watchdog and HAT**: self-test result and timeout, tests so far, age of the last one (🟡 after two days without a nightly re-test), heartbeat, trip, pump signal readback, S1's resistance, saturation and rejected windows, the 1-Wire fault count per sensor (🟡 from 100), in shadow mode vbus2influx's data age; series the page doesn't know yet are shown raw. **Clock**: the kernel's sync state, samples held. **Metrics**: working or failing for how long, waiting, buffer use (🟡 from 80 %), sent, dropped, the last error. **MQTT**: off, or connected / down (with the reason) and messages published and dropped. **Alarm mails**: on/off, recipients. **Host**: the Pi's CPU temperature (🟡 from 75 °C) and throttling / under-voltage (now 🔴, since the boot 🟡), load, memory, threads and open files of CoSTOS, free space for the state directory (🟡 below 200 MB). Also as plain text (`/settings/diagnostics.txt`, to paste into an issue) and as JSON with an API token (`/api/diagnostics`). Not built: the update check (CoSTOS makes no calls home) |
| **Time display** | How times are shown: each browser's own zone or a fixed one, and the zone for mails. | 🟢 **Settings → Time display** (22 Dec 2026; `costos_web::timefmt`, `assets/time.js`): the box "use each browser's own time zone" (default on), a list of every zone built into CoSTOS, "use this browser's zone", the time now in both. Draft, review, apply; applies from the next page. CoSTOS itself works in UTC (6.3 "Time") |

### 7.2 Setup wizard

*Not built.* Today a first start saves the reference installation as
revision 1 (6.3) and the first user is made with the setup code (7.5);
the sensors are assigned on Settings → Sensors. The wizard is for a
second, different installation:

On first start (or after a factory reset) there is no valid config, so all
outputs stay OFF and the interface opens a wizard:

1. Create the admin user.
2. Choose the board (Pi 3 / Pi 4 / Pi 5) and the sensor/output hardware.
3. **Assign sensors**: every Pt1000 input and every DS18x20 found by the
   bus scan shows its live temperature, so you can identify each sensor by
   its reading (or by warming it in your hand: the one that rises is
   highlighted) instead of guessing ROM IDs. Each sensor gets a name, a
   role and its VBus channel number.
4. **Assign and test outputs**: switch each output on for a few seconds and
   check that the right pump or valve runs. PWM pumps: test a few speeds.
5. Choose a system layout (single store first; templates for more later)
   and review the default parameters.
6. Summary, then activate. Only now does automatic control start.

### 7.3 How config changes are applied

Config changes can switch pumps, so they are applied carefully:

- **Validation** happens in `costos-config`, the same code the daemon uses.
  The API returns errors per field, and the interface shows them next to the
  field. Cross-field rules are validated too (ΔT_off < ΔT_on, every function
  has its sensors assigned, no output used twice).
- **Hard safety limits are not configurable.** Collector emergency shutdown
  and the absolute store limit can be set lower, never above the compiled-in
  maximum.
- **Draft → review → apply.** Edits are collected in a draft. Before applying,
  the interface shows a diff against the active config. Applying is atomic and
  takes effect at the next control cycle.
  *Implemented* (M1, 2026-12-08): one draft at a time
  (`settings/draft.json`, validated when saved); the review is
  `costos_config::diff`, field by field (`delta_t.on_k: 5.0 → 7.0`),
  generic over the whole document so a new field needs no code of its
  own; applying makes it the next revision. `costosd` lists the store's
  directory once a control second (nothing is read unless the newest
  number changed) and switches to a newer valid revision at the cycle
  boundary, never within a cycle; the log names it with its changes, the
  footer and `costos_settings_revision` follow. Safe because the cycle's
  state (ΔT state, speed controller, anti-seize timer, latched alarms)
  belongs to no configuration. *On the web interface* (W2,
  2026-12-13): Settings → Installation and Sensors save the draft
  (`crates/costos-web/src/doc.rs`; a second page edits on top of the
  draft), Settings → Review shows the changes, marks those read only at
  a start, and applies with the user as author and their note. The
  web side opens the same revision store as `costosd`; the store's
  atomic writes and the based-on check make the two writers safe. (The
  commands of 6.3 "Settings by hand" were removed in W4.)
- **Hardware changes** (sensor/output assignment, PWM profile) put the
  affected outputs into OFF while they are applied, and are flagged in the
  review step. *Implemented* (W2) for the installation section: what is
  read only at the start (1-Wire map, PWM frequency, addresses, buffers;
  `costos_config::installation::restart_changes`) is marked "restart" in
  the review, and applying it makes `costosd` save and exit 75 for its
  restart policy; the watchdog has the pump off within about 7 s, and the
  start's self-test checks the outputs before it runs again. A probe's
  offset applies live.
- **Revisions**: every applied config is kept as a numbered revision with
  author, time and an optional comment. Any revision can be restored.
  *Implemented in `costos-config::store`* (6.3): every revision records
  its author (the logged-in user; `costosd` for the first start) and the
  revision it was based on; Settings → Revisions lists them and restores
  one through the draft (W3).
- **Concurrent edits**: each change carries the revision it was based on. If
  someone else applied a change in the meantime, the interface asks to
  reload instead of silently overwriting it. *Implemented*: a save or an
  applied draft based on anything but the newest revision is refused
  ("reload and decide again"); the draft is kept for a second look.

### 7.4 Technology

The interface is **server-rendered HTML with htmx**. There is no separate
frontend app and no JavaScript build: `cargo build` produces the complete
program, web interface included.

- **Rendering**: pages and page fragments are rendered in Rust with
  [maud](https://maud.lambda.xyz/) (HTML as a Rust macro, checked at compile
  time, so a broken template is a compile error, not a runtime error). They
  live in `costos-web` and are served by axum.
- **Forms are plain HTML**: a POST, checked by the server, the page
  shown again with the error next to the field. That works without
  JavaScript and turned out to be enough, so htmx is used only for the
  live updates (below), not for validation as you type, which was the
  plan.
- **Live updates**: Server-Sent Events (`GET /live`), via the htmx SSE extension. The
  overview receives updated HTML fragments (temperatures, pump states, the
  system diagram) once per control cycle, but at most five times a second
  (`LIVE_MIN_GAP`, 23 Dec 2026). On a real system that changes nothing: one
  update a second. The sped-up simulator (`--sim --speed 300`) sent about
  230 a second, more than a browser can clean up after: in 30 s the page
  grew to 500,000 nodes and 1.7 GB, and the tab ran out of memory. With the
  limit it stays at about 4,100 nodes and 0.6 GB. Skipped states are only
  skipped on the page; control, history and counters see every second.
  Without JavaScript the page refreshes every 5 s.
- **System diagram**: an SVG rendered by the server. Values and states are
  elements in the SVG that the SSE stream replaces.
- **Charts**: plain JavaScript drawing SVG (`assets/history.js`, no
  library; uPlot was the plan and turned out unnecessary). The data comes
  from the daemon: its own memory (`/api/history`) and, for longer ranges,
  VictoriaMetrics through the daemon (`/api/history/long`), so the browser
  never needs VictoriaMetrics' address or token.
- **Forms built from one table**: names, units, ranges, reference values
  and help texts of the control settings are one table in Rust
  (`costos-web/src/system.rs`, W5), from which Settings → System is built;
  the validation is `costos-config`'s, which calls the control crates' own
  checks, and its error names the field. Interface and controller can't
  disagree about valid values. A new document field needs one line in the
  table (a test fails until it has one). The plan had the table in
  `costos-config`; it lives with the page because only the page uses it.
- **Assets** (htmx and its SSE extension, the stylesheet, `history.js`,
  `theme.js`, `time.js`) are **vendored** into
  `crates/costos-web/assets/` with pinned versions and checksums
  (its README), and embedded in the binary. No CDN, so the interface works with no internet connection, and
  there are no npm dependencies to keep updated.
- **CSS**: one small hand-written stylesheet with a mobile-first layout,
  since the interface is often used on a phone next to the store. No CSS
  framework that needs a build step.
- **JSON API**: `GET /api/status`, `/api/history`, `/api/history/long`,
  `/api/events` (open), and with an API token `GET /api/settings` and
  `POST /api/alarms/acknowledge` (7.5); documented in the `costos-web`
  module docs, no OpenAPI file (planned, not needed so far). The web
  pages don't depend on it; they talk HTML to the server.

### 7.5 Access and security

The interface can switch pumps, so changes need login. The rule
(section 1): **only looking is open, everything else needs a login.**

- **Without login**: the status pages (overview, history, events) are
  visible to everyone who can reach the device, **read-only**. Nothing can be
  changed, not even manual mode. Settings pages are not shown (they contain
  credentials such as the VictoriaMetrics, MQTT and mail passwords).
- **With login**: everything else (manual mode, all settings, users,
  backup). One role (admin) is enough; several admin users are possible, so
  the event log shows who changed what.
- Passwords stored as Argon2 hashes, session cookies (`HttpOnly`,
  `SameSite=Strict`), CSRF protection on all writes, rate-limited login.
- API tokens per integration, revocable. Read-only API endpoints, like the
  status pages, need no token.
- HTTP by default in the local network, with optional built-in TLS (own
  certificate or self-signed; *not built*, a reverse proxy does it
  meanwhile). Not meant to be exposed to the internet directly; use a
  VPN or reverse proxy for remote access.
- A **local recovery** path for a lost admin password: *built* as
  deleting `users.json` (below), no command.

**Implemented** (W1, 2026-12-08; `costos-web/src/auth.rs`, its module
docs have the full table):

| Part | How | Rating |
|---|---|---|
| Users | `users.json` in the state directory, Argon2id hashes (crate defaults: 19 MiB, 2 passes; about 20 ms per login on a PC, a few times that on a Pi 5, run off the page-serving thread), several users with one role | 🟢 |
| First user | without users the start logs a one-time setup code (`web: no users yet: … setup code xxxx-xxxx-xxxx`); `/setup` makes the first user only with it, so reaching the page first isn't enough | 🟢 |
| Lost password | the recovery path: delete `users.json` (Docker: in the volume) and restart; a new setup code is logged. A damaged file is moved aside the same way | 🟢 no command |
| Sessions | random 256-bit token in a cookie (`HttpOnly`, `SameSite=Strict`), in memory, 30 days without use; logout, removing the user and a password change end them; a restart logs everyone out | 🟢 |
| CSRF | a form token per session in every form, checked on every POST (403 otherwise) | 🟢 |
| Guessing | per client address: from the 5th wrong password in a row 1 min locked, doubling up to 1 h; unknown names take as long as wrong passwords | 🟢 |
| Pages | The header always shows Overview · History · Events · **Settings**; Settings without a login leads to `/login` and back to the settings afterwards (decided 2026-12-10: the login is met where it is needed, no separate "Log in" link); logged in, the user and "Log out". `/settings` (the sections), `/settings/users` (add, remove others, own password), `/setup`; overview and history stay public | 🟢 |
| API tokens | Settings → API tokens (14 Dec 2026, `costos-web/src/tokens.rs`): one per integration, named, made by a user, shown **once** (`costos_` + 43 characters, 256 random bits), kept in `tokens.json` only as a SHA-256 hash (enough for random tokens; nothing to guess), compared in constant time, revoked at once. Sent as `Authorization: Bearer …`, no cookie, no form token. A token may `GET /api/settings` (the settings in use, with its revision; no secrets are in the document) and `POST /api/alarms/acknowledge` (logged with its name, as Settings → Alarms); changing settings stays with the web interface. Making and revoking go into the event log. "Last used" is kept in memory only, so polling doesn't write to the SD card. A damaged file is moved aside and said in the log | 🟢 |
| Not yet | TLS (a reverse proxy does it meanwhile) | 🟡 |

---

## 8. Testing strategy

1. **Unit and property tests** on `costos-core` and `costos-safety`;
   unit tests everywhere else (about 400 in all).
2. **Replay tests**: feed recorded VBus data (temperatures plus RESOL relay
   states) through the core, and report where CoSTOS would have decided
   differently. This is the main tool for checking the behaviour against the
   reference controller.
3. **Simulation tests** with `costos-sim`: sunny day, cloudy day, store
   overheating, stagnation, sensor faults, stuck pump (8.3).
4. **Hardware-in-the-loop on the bench**: SBC plus sensor boards with
   resistors (or a decade box) in place of the Pt1000 sensors, LEDs or lamps
   in place of the pumps. Test the watchdog by killing the process and
   unplugging the SBC.
5. **Fuzzing** of every parser of outside input (8.5).
6. **Soak test**: the daemon through a simulated year (8.6).

### 8.1 Replay data and what it shows about the BX Plus

**Source.** vbus2influx has written the BX Plus values to VictoriaMetrics
since 1 July 2026. The full export (1 July – 22 November 2026, 147 days) was
analysed once; six days are kept in the repository as test data.

**Series mapping.** vbus2influx field numbers, S-numbers as in
[installation.md](installation.md):

| VictoriaMetrics series | Sensor | Used for |
|---|---|---|
| `vbus2influx_temperature_01` | S1 collector | ΔT on and off |
| `vbus2influx_temperature_02` | S2 store bottom | ΔT on and off |
| `vbus2influx_temperature_03` | S3 store top | Display, store maximum |
| `vbus2influx_temperature_04` | S4 solar flow (at the store) | Second off condition (below) |
| `vbus2influx_temperature_05` | S5 solar return (at the store) | Second off condition (below) |
| `vbus2influx_relay_01` | R1 solar pump mains | The on/off decision to compare against |
| `vbus2influx_PWM_0_10V_A` | PWM A solar pump speed (PWM2) | The speed, for comparing the speed control once it exists |

**Files.** `tests/replay/<date>.csv`, one local day (Europe/Berlin) each.
Comment lines start with `#` and say why the day was picked. Columns:
`unix_s,s1,s2,s3,s4,s5,relay,pwm`, temperatures in °C with one decimal, relay
and PWM in percent. A row is written whenever a value changes, and at least once every
60 s. The raw samples are sometimes up to about 90 s apart (a few skipped
telegrams), so only rows more than **120 s** apart count as a **recording
gap**; none of the kept days has one.

| Day | Why it is kept |
|---|---|
| 2026-07-09 | Sunny, one 9.5 h run; shows the second off condition (pump on for 36 min after S1 − S2 < 2 K) |
| 2026-07-13 | Hottest day: collector 91.3 °C, store top 83.0 °C |
| 2026-08-03 | Morning cycling: short runs that end at S1 − S2 = 2 K |
| 2026-08-17 | Most starts in one day (7) |
| 2026-09-16 | Irregular sampling: four raw sample intervals of 60–75 s. On this day the BX settings were changed (blocking protection off, minimum pump speed 30 %); while its menu is in use the BX writes to the VBus irregularly or not at all |
| 2026-11-06 | No pump run: collector never above 12.5 °C |
| 2026-11-14 | Cold night (collector −2.1 °C), then 4.6 h of winter sun with 2 starts |

**What the data shows.**

| Finding | Detail | Consequence for CoSTOS |
|---|---|---|
| 🟢 Samples about every 5 s | The core runs a 1 s cycle | The replay tool holds each row until the next one, so the core sees 5 identical cycles |
| 🟢 The relay is only **0 % or 100 %** | R1 only switches the pump's mains on and off; the speed comes from PWM A | Replay compares on/off now and the speed once the speed control exists |
| 🟢 The BX **speed-controls** the pump | Each run starts at the minimum speed (20 %, 30 % since 2026-09-16), with no kick, then moves in steps of 1 % every 10–170 s (median 39 s). Median speed by S1 − S2: 26–30 % below 8 K, 34 % at 8–10 K, 41 % at 10–12 K, 51 % at 12–15 K. So it holds S1 − S2 around 8–10 K | CoSTOS's speed control (10.2, SW1) gets a target to compare against. The BX's ΔTset is still to be read off the controller (RESOL default 10 K) |
| 🟡 Replay can't judge a speed control | Replay is **open loop**: the recorded temperatures are what the BX's speed produced, they don't react to CoSTOS's speed. A controller that holds ΔT would, on a recording where ΔT sits above its setpoint for hours, keep speeding up, because nothing pushes back. The BX-like steps with the same rule land at 22 % on average where the BX ran 30 %, and moving their setpoint from 9.5 to 9 K jumps them to 28 %: the comparison is that sensitive | Replay reports the speeds (mean BX / CoSTOS / mean difference while both ran) for information only. Whether a speed control holds ΔT is checked by unit tests, the yield simulation (closed loop) and shadow mode. With CoSTOS's PI controller the seven days average 30.1 % against the BX's 29.9 % |
| 🟡 The pump **almost never runs fast** | Outside the pulses below, the speed stayed between 20 % and 47 %; ≥ 60 % in only 0.03 % of the running time | Confirms the full-speed purge (6.2): without it the pump would hardly ever flush the loop |
| 🟢 Daily 100 % pulse during runs | Until 2026-09-16 the blocking protection also set 100 % for about 10 s once a day while the pump was running | The BX's own form of a purge; CoSTOS's purge replaces it |
| 🟢 Switch-on at **S1 − S2 ≥ 5 K** | 227 starts, median 4.9 K at the last sample before the start, p10 4.8 K | ΔT_on = 5 K here (the core's example default is 6 K) |
| 🟡 Switch-off needs **both** S1 − S2 ≤ 2 K **and** S4 − S5 ≤ 2 K | Long runs end at S4 − S5 = 2.1 K (p10 2.1, p90 2.4) while S1 − S2 is often far below zero (−18 K on 2026-07-09); short morning runs end at S1 − S2 = 2.1 K while S4 − S5 is negative (the store's cold coil contents pass S5 first) | A plain S1 − S2 rule stops the pump too early on a sunny evening, while S4 − S5 shows the loop still delivers about 10 K. A simulation of "on at S1 − S2 ≥ 4.9 K, off when S1 − S2 ≤ 2.1 K and S4 − S5 ≤ 2.1 K" matches the relay in **99.95 %** of the samples, and 789 h of pump time against 788 h. This matches the BX Plus option **flow and return sensor** (manual 8.5, Solar / Expert: *Vorlaufsensor*, *Rücklaufsensor*): with both enabled, the controller uses them for the switch-off condition. Confirmed on the controller: flow sensor S4 and return sensor S5 are enabled, ΔTon 5 K and ΔToff 2 K |
| 🟡 25 mismatches longer than 1 min | Mostly the BX stopping at S1 − S2 = 2 K while S4 − S5 was still 2.4–4.9 K, and a few starts the sample rate missed | The rule above is close, not exact; replay reports these as differences to look at, not as failures |
| 🟢 Eleven 10–15 s runs at about 14:57, the last on 09-09 | On days with no earlier run; none after 2026-09-16, when the blocking protection was switched off | The BX Plus blocking protection (anti-seize run, manual default 12:00, 10 s). The BX clock is about 3 h off, which explains the time. Replay compares in Unix time and ignores the BX clock; CoSTOS takes its time from NTP and uses its own anti-seize logic (6.2), so replay lists runs shorter than 30 s separately instead of as differences |
| 🟡 **No stagnation** in the record | Collector maximum 91.3 °C, store top maximum 83.0 °C | Emergency shutdown and store maximum can't be checked by replay; they stay with unit and simulation tests |
| 🟡 **S4 reads above S5 at night** | 02:00–05:00, at least 4 h after the last run, on all seven days: S4 − S5 = 0.6–1.0 K in July–September (mean 0.7–0.95), 0.3–0.5 K in November (mean 0.4–0.45) | With no flow both should read alike unless one is warmer for real. The seasonal pattern (more when the store is hot) points to part of it being real, heat from the store reaching the flow pipe; the rest could be sensor or input error. As a pure sensor error it would be about 4 % of the heat counter, which is why the pair needs ±0.2 K (5.1) and the optional calibration (HAT D27). Checked with the new board (10.2, SW12) |
| 🟢 17 days without a pump run | Autumn and November; there is no recording gap over 120 s in the whole export | Cold-collector and sensor-range behaviour gets real data. Gap handling is tested with made-up data |

**What counts as "decided differently".** The replay tool steps the core
with the recorded S1 and S2 (and S4/S5 once the second off condition
exists), compares `pump_on` with `relay > 0` and lists every stretch where
they differ, with its start, length and the temperatures at its start.
Differences shorter than 6 s (about one sample interval) are not listed:
the recording can't place a switch event more precisely than that. BX relay
runs shorter than 30 s are its anti-seize run; they are listed separately
and not compared. A recording gap ends the comparison and restarts it after the gap with a fresh state,
because CoSTOS would have seen stale sensors there (section 5.1) and the
recording doesn't show what the BX did.

**The replay tool** is the crate `costos-replay`:

```
cargo run -p costos-replay -- tests/replay/*.csv
cargo run -p costos-replay -- --no-flow-return tests/replay/2026-07-09.csv
```

Results with the BX settings (ΔT_on 5 K, ΔT_off 2 K, collector minimum
10 °C, no minimum run time, flow/return switch-off on S4/S5), November 2026:

| Day | Agreement | Pump on BX / CoSTOS | Starts BX / CoSTOS | Differences of 6 s or more |
|---|---|---|---|---|
| 2026-07-09 | 99.99 % | 9.5 h / 9.5 h | 1 / 1 | none |
| 2026-07-13 | 99.99 % | 7.6 h / 7.6 h | 1 / 1 | none |
| 2026-08-03 | 99.98 % | 8.0 h / 8.0 h | 2 / 2 | none |
| 2026-08-17 | 99.49 % | 1.7 h / 1.8 h | 6 / 5 | 🟡 406 s: the BX stopped at S1 − S2 = 1.9 K although S4 − S5 was still 4.9 K; CoSTOS ran on |
| 2026-09-16 | 99.99 % | 1.8 h / 1.8 h | 1 / 1 | none |
| 2026-11-06 | 100 % | 0 / 0 | 0 / 0 | none |
| 2026-11-14 | 99.97 % | 4.6 h / 4.6 h | 2 / 1 | 🟢 14 s: the BX paused briefly, CoSTOS didn't |
| **Total** | **99.92 %** | **33.2 h / 33.3 h** | **13 / 11** | |

Without the flow/return switch-off, 2026-07-09 drops to 96.9 % and CoSTOS
stops about 40 minutes before the BX. The 08-17 case was the open
detail: the BX sometimes stops on the collector difference alone while
the loop is still warm. **Examined in SW3** (14 Dec 2026,
[`tools/vbus/sw3_early_stops.py`](../tools/vbus/sw3_early_stops.py) on
all 147 days): of the BX's 227 stops, 10 happen with S4 − S5 above
2.4 K and the pump staying off, and a further 14 "stops" turned out to be
pauses.

| Group | Cases | What the data shows | Verdict |
|---|---|---|---|
| Pause at 12:00 BX time | 14 (23 Sep – 21 Nov), at 14:58:36 drifting to 14:58:01 | While the pump runs, relay and PWM go to 0 for 4–6 s and back to where they were, whatever ΔT is (S1 − S2 from −4.6 to +10.5 K). It is the moment of the old blocking protection: 12:00 on the BX clock, which runs about 2 h 58 min behind and *gains* about 0.6 s a day (the moment comes earlier each day). Until 15 Sep the BX set 100 % for about 10 s there while running; since the blocking protection was switched off on 16 Sep it pauses instead, but only on 14 of the 34 days the pump ran at that time (none from 17 to 22 Sep); on the other days nothing happens. The 4–5 s samples would catch a pause that long, so it really is only some days; why is unknown | 🟢 a BX quirk, not a stop: the run goes on. The "four runs ending at 14:57" were these pauses. CoSTOS doesn't copy it; in shadow mode it shows as a 5 s difference on those days |
| Evening at the threshold | 2 (07-16, 08-23), after 8 h runs | S4 − S5 at 2.4 / 2.5 K: the same rule with the BX's own unrounded values | 🟢 not a different rule |
| Late-morning short runs | 8 (08-02 … 10-22), 4–9 min into the run, mostly 11:14–11:44 | S1 − S2 at 2.1 K, S4 − S5 2.5–4.4 K, the flow already at or below the store bottom (S4 − S2 −1.8 … +1.1 K) | 🟡 no rule found, see below |

The tested rules, replayed on all days (CoSTOS today: 99.89 %, 32
differences over a minute, 788.8 h pumping against the BX's 788.2 h):

| Rule | Agreement | BX early stops reproduced | Wrong early stops | Rating |
|---|---|---|---|---|
| CoSTOS today (off at S1 − S2 ≤ 2.1 K and S4 − S5 ≤ 2.1 K) | 99.89 % | 4 of 10 | 0 | 🟢 kept |
| H1: flow/return only after 6 / 10 min of running | 99.53 / 98.81 % | 7 / 8 | 49 / 107 | 🔴 the BX keeps running in hundreds of early-run moments like these |
| H4: in the first 5 min flow/return only while S4 − S2 > 1 K | 99.88 % | 7 | 7 | 🟡 as many wrong stops as right ones |
| H4: the same for 10 min | 99.75 % | 9 | 17 | 🔴 |

So the BX's late-morning stops can't be told apart from the many
moments where it runs on, with the five sensors CoSTOS sees. Physically
CoSTOS's choice is the better one: S4 − S5 above 2 K means the coil
still gives heat to the store. The difference costs the BX a few minutes
of pumping on eight mornings in five months. The replay tests in
`costos-replay` keep every day at 99 % or more, so a change to the ΔT
control that breaks this has to explain why.

### 8.2 Yield simulation (first pass, recalibrated in SW10)

> **Status (14 Dec 2026):** the **charts** in this section are redrawn on
> the calibrated model of SW10 (next subsection). The **tables and
> numbers in the text further down** are the first pass, made with the
> first flow estimate (about twice the real flow) and without the three
> effects of 8.4; they are kept for the record, and where they disagree
> with the charts, the charts and the SW10 subsection count.

#### SW10: the calibrated model

`tools/sim/yield_sim.py` now runs with the same calibration as
`costos-sim` (8.4): the collector gives **90 % of the data sheet**, the
water around the lower coil is **7 K colder than at S2**, the collector
manifold holds **40 kJ/K**, and the calibrated flow table. The control
sees the collector the way CoSTOS does, with the reference settings' +8 K
S1 offset, i.e. the real temperature; for the check against the BX it
sees the 8 K low reading instead. Every run includes the incidence angle
(PVGIS beam/diffuse split) and the trees 30° to the south.

**Against the recording** (`… check`, BX view, July–November): the model
gives **620–673 kWh and 722–748 pump hours** (trees 30–20°), the recording
**836 kWh** by the flow table (the store balance agrees within about 6 %)
and **776 h**. The model runs on the mean weather of 2020–2023, and 2026
was far sunnier: in Bavaria July to October had **121–141 % of the
1991–2020 sunshine** (July 131 %, August 121 %, September 141 %, October
120 %, November 99 %;
[DWD figures via wetterkontor](https://www.wetterkontor.de/wetter-rueckblick/gebietsmittel/monatswerte/bayern)).
Scaled by those ratios the model's months add up to about 820 kWh, close
to the recording; single months differ more (July is low in the model,
because its store is reset to the hot 68 °C of the recorded July
mornings). Pump hours and the mean speed (30–32 % against 27–32 %) fit.
So the calibration holds for the totals; a month-by-month check needs
2026's own irradiance, which PVGIS doesn't have yet.

**The year** (mean weather, ΔTset 10 K, 30 % minimum): **1723 kWh** into
the store, 2035 pump hours, 22 kWh of pump electricity, mean speed 40 %.
Lower than the first pass's 1900 kWh, mostly through the 90 % collector;
the colder coil surroundings work the other way (with the coil seeing
S2's temperature: 1508 kWh).

**The sweeps** (`… sw10`, net = extra heat at heat-pump COP 3.5 minus
extra pump electricity, in kWh of electricity a year, against 10 K /
30 %):

| ΔTset ↓ / minimum speed → | 30 % | 40 % | 50 % | 60 % |
|---|---|---|---|---|
| 4 K | +5.3 | +6.8 | +5.8 | +2.4 |
| 6 K | +4.9 | **+7.6** | +7.1 | +3.6 |
| 8 K | +3.2 | +7.2 | **+7.5** | +4.0 |
| **10 K (default, BX)** | **0** | +5.7 | +6.8 | +3.4 |
| 12 K | −4.2 | +3.3 | +5.5 | +2.3 |
| 14 K | −8.6 | +1.0 | +4.4 | +1.5 |

![ΔTset × minimum speed](img/sim-grid.svg)

*The calibrated model moves the optimum the way 8.4 expected: a lower
ΔTset and a higher minimum speed. The optimum is flat: everything from
6 to 10 K at 40–50 % is within 2 kWh of electricity of the best.*

| Finding | Numbers | Rating |
|---|---|---|
| Minimum speed matters more than ΔTset | 40 % instead of 30 % gains +5.7 at 10 K; ΔTset 8 instead of 10 K +3.2 at 30 % | 🟢 |
| Best region | 6–8 K at 40–50 %: +7.1 … +7.6 kWh el a year, about **€2–3** | 🟢 small |
| 20 % minimum | −33 kWh el against 30 % | 🔴 confirms the change of 16 Sep 2026 |
| ΔTon / ΔToff | 3 / 1 K +3.2, 4 / 1.5 K +1.8, 6 / 3 K −4.4, 8 / 4 K −10.0 (more pump hours with lower values; starts not modelled) | 🟡 keep 5 / 2 K |
| How much rests on the coil's surroundings | 10 K → 6 K at 30 %: −4.4 with the coil at S2's temperature, +4.9 at 7 K below, +8.6 at 11 K below; 50 % minimum +0.6 / +6.8 / +12.7 | 🟡 the 7 K is from the recording (S2 − S5), the direction is solid |
| The flow estimate | With 40 % less or 50 % more flow a lower ΔTset still wins (4–8 K: +1.5 … +8.5) | 🟢 |

**What follows.** The defaults stay **10 K / 30 % / 5 K / 2 K for now**:
they are the BX's, so shadow mode compares like with like, and the gain
is a few euros a year. **After the changeover**, 8 K at 40 % (+7.2) is the
recommended setting for the reference installation, on Settings → System;
the generic defaults for other installations stay at the RESOL values.

#### First pass (SW7)

**Question.** Which ΔTset (the collector-minus-store-bottom difference the
speed control holds) gives the most solar heat, especially in spring and
autumn? And do ΔTon/ΔToff matter? Tools: `tools/sim/yield_sim.py` (the
model) and `tools/sim/plots.py` (the charts below); how to run them is in
the header of each file and in [tools/sim/README.md](../tools/sim/README.md).

**Why a simulation and not the recording.** The recording has only one
ΔTset (the BX's), no irradiance and no flow, so it can't say what another
setting would have done. A model can, once it reproduces what the recording
does show (pump hours, mean pump speed, transport delay).

**Model.** Lumped, 5 s steps, four years of hourly PVGIS irradiance and air
temperature (2020–2023, SARAH3) on the collector plane: Munich, tilt 30°,
azimuth 80° (west, turned 10° south).

| Part | Model | Source | Confidence |
|---|---|---|---|
| Collector | 2037 / 1853 / 1682 W per collector at 1000 W/m² and ΔT 0 / 30 / 50 K, fitted as a quadratic, scaled to 58 tubes; heat pipes as thermal diodes (no sun: the manifold loses 1 W/K) | Data sheet | 🟢 |
| Manifold and fluid in the collector | 15 kJ/K | Assumed | 🟡 |
| Pipes | **DN 16 stainless corrugated twin solar pipe** (invoice: Duo-Solarleitung Edelstahlwellrohr), 2 × 25 m, **about 3 m outdoors**, standard insulation: 0.22 W/(m·K) per pipe, 0.23 l/m, indoor part at 15 °C | Owner + assumed insulation value | 🟢 |
| Lower coil | UA 650 W/K (2.6 m²) | Assumed, checked against the recording (below): at least about 550–600 W/K | 🟢 sensitivity 400–1000 |
| Store | Two nodes of 400 l (lower with the solar coil, upper), mixing when the lower gets warmer, 2.5 W/K standing loss each; reset every morning to the month's typical store-bottom temperature (Jul–Nov from the recording: 68 / 57 / 58 / 40 / 21 °C; Dec–Jun guessed: 21 / 21 / 22 / 30 / 40 / 50 / 60 °C) | Recording + guesses | 🟡 good in summer, optimistic in autumn and winter |
| Flow | From the pump curve and a calibrated system curve, see below: 1.8 / 2.5 / 3.7 / 5.1 / 5.9 l/min at 20 / 30 / 50 / 80 / 100 % | Estimated from the data | 🟡 sensitivity −40 % / +50 % |
| Incidence angle | Optional (`iam` mode): beam light weighted with transversal × longitudinal incidence angle modifiers for evacuated tubes (transversal up to 1.2 at 60–70°, as in Quaschning, *Regenerative Energiesysteme*, Bild 3.25), tubes along the slope; beam share per hour from PVGIS (`&components=1`: Gb, Gd, Gr), 53 % of the year's in-plane irradiation is beam | Literature + PVGIS | 🟢 |
| Pump power | 3 W + 42 W × PWM² | Rough | 🟡 |
| Control | BX-like: on at ΔTon 5 K, off when S1 − S2 and S4 − S5 are both ≤ 2 K, start at 30 %, ±1 % every 30 s around ΔTset ± 1 K, 30–100 % | Replay data 8.1 | 🟢 |

**Flow without a flow meter.** The flow indicator can't be read in
practice, so the flow is estimated from the recording itself: after a pump
start, the hot fluid standing in the collector needs time to reach S4 at
the store. Over 67 starts at 30 % PWM, S4 rose by 5 K a median **198 s**
after the start (p25 179 s, p75 218 s). The flow pipe holds about 6.6 l
(25 m of DN 16 corrugated pipe, about 10 % more volume than a smooth pipe,
plus the station), so with some 40 s for the sensor's own response the
flow at 30 % is about **2.5 l/min**. The pump curve (Yonos PARA ST 15/7:
7.3 m, 3.3 m³/h, PWM2 minimum speed at 15 % taken as 30 % of maximum) and a
system curve (corrugated pipe, coil, collector, and one lumped resistance
for valves, flow indicator and station) calibrated to that point give the
table above, about 5.9 l/min at 100 %, so roughly 0.65 l/(min·m²) at full
speed, a usual low-flow figure for tubes. A cross-check: at ΔTset 10 K the
simulated mean speed is 36 %, the recorded one about 30 %, so the BX's
ΔTset is probably a little above 10 K or the flow a little higher.

![Estimated solar flow per PWM](img/sim-flow.svg)

*Estimated flow: the minimum band below 15 % PWM (PWM2) runs at the 20 %
value; the one measured point is 30 %, the rest follows the pump and system
curves.*

**The coil, checked against the recording.** With the flow estimate, the
coil's heat transfer can be read from S4 (coil inlet), S5 (coil outlet) and
S2 (store water at the coil's middle height): effectiveness ε = (S4 − S5) /
(S4 − S2), UA = −W · ln(1 − ε). Over 413 000 samples of steady runs (pump
on for 20 min or more, 20–60 % PWM, S4 − S2 > 6 K), **ε is above 0.98 in
99 % of them**, with a median of 1.33: the coil outlet S5 is usually
*colder* than S2. The water below S2 (the coil reaches down to 300 mm, S2
sits at 560 mm) is colder than at S2, and the fluid leaves the coil at
about that temperature. So the coil is not a bottleneck: it gives off
practically all the heat it can at this low flow (median 3.2 kW). The
samples with ε < 0.98 give UA ≈ 550 W/K (p25 520, p75 600), a lower bound;
the assumed 650 W/K fits, and the sensitivity case 1000 W/K changes the
yield by only +0.2 %. One consequence for the model: it takes S2 as the
coil's surroundings, while the real coil sees colder water further down,
so the real return to the collector is colder and the **model slightly
underestimates** the yield.

**Why the daily store reset works in summer.** The heat pump only runs
when the house needs heat and never heats hot water (installation.md,
Store), so from about May to September the store is heated by the sun
alone and cools by hot-water use and standing losses. Its morning
temperature is then a fair summary of everything the model leaves out, and
resetting to it each day keeps the model from drifting. In the heating
season the heat pump's heating water passes the upper coil and warms the
store during the day, which the model doesn't know: the store stays
cooler in the model than in reality, so the collector looks better and the
pump runs longer than recorded (November: 122 h simulated, 46 h recorded).

**The heat pump and the store in the heating season, from S6–S8.** S6
(heating water into the upper coil), S7 (out of it, to the house) and S8
(back from the house) were exported for July to November 2026:

| Month | What S6–S8 show | Effect on the store |
|---|---|---|
| Jul–Sep | All three at 20–28 °C, a few kelvin apart: pipes at room temperature, no heating | None: the store is heated by the sun alone |
| October | The same until the end of the month | None worth modelling |
| November | The heat pump runs in the **daytime**, roughly **10:00–16:00**: S6 rises to about 42 °C, S3 (store top) follows from about 21 to 42 °C; in the evening and at night S7 is about 0.5–1.5 K above S6, so the store gives a little heat back to the heating | The heat pump warms the **top** of the store only. **S2 (store bottom) stays at about 21 °C** unless the sun heats it |

So the heat pump does **not** raise the store bottom, and the store bottom
is what the solar loop works against. The model's November reset to 21 °C
is right, and the heat pump is **not** the reason for the autumn
overestimate (below).

**Plausibility.** About 2100 kWh/year (≈ 230 kWh per m² gross) without the
incidence angle effect, 2150–2200 kWh with it: sensible for 9 m² of tubes
facing west with 25 m of pipe. Pump hours per month Jul–Nov: simulated
214 / 205 / 174 / 143 / 122 h, recorded in 2026: 242 / 201 / 186 / 112 /
46 h (November only up to the 24th). Summer fits; autumn is
**overestimated**, and the gap grows as the sun gets lower (Jul −12 %,
Aug +2 %, Sep −6 %, Oct +28 %, Nov well over +100 %). What it is *not*:

- **Not the heat pump**: it only warms the store top (above), the store
  bottom stays at the model's 21 °C.
- **Not the weather of 2026**, at least for October: October 2026 had
  about 12 % more sunshine than usual in Germany (weather summaries of the
  DWD figures), so a real October should beat the PVGIS average, not fall
  30 % short of it.

What it is: **high trees directly to the south of the house** (owner). In
autumn and winter the sun stays low and passes behind them around midday;
PVGIS only knows the terrain horizon, not trees. The model blocks the beam
part of the light (from the PVGIS split) while the sun is between south-east
and south-west (135–225°) and below the trees; the tree height above the
horizon is fitted to the recorded pump hours (`… trees`):

| Trees (elevation) | Heat into store | Pump hours Jul / Aug / Sep / Oct / Nov | Mean error Jul–Oct | Rating |
|---|---|---|---|---|
| none | 2181 kWh | 210 / 200 / 171 / 141 / 121 | 11.9 % | 🔴 October and November far too high |
| 20° | 2062 kWh | 210 / 200 / 171 / 141 / 110 | 11.9 % | 🔴 |
| 25° | 1979 kWh | 210 / 200 / 171 / 138 / 98 | 11.3 % | 🟡 |
| **30°** | **1896 kWh** | **210 / 200 / 171 / 121 / 97** | **7.6 %** | 🟢 **used** |
| 35° | 1813 kWh | 210 / 200 / 168 / 110 / 97 | 6.2 % | 🟢 fits October best |
| recorded 2026 | — | 242 / 201 / 186 / 112 / 46 (to the 24th) | — | |

Trees about **30–35° high** explain October; 30° is used (for example 15 m
high trees about 25 m away). Summer is untouched, because the sun then
stands far above the trees at midday and the collector faces west.
November is still too high (97 h against about 58 h for a full month at
the recorded rate): frost, fog or a collector that needs a little heat to
get going may account for the rest. With the trees, the model's year is
about **1900 kWh**, and the months from November to February lose most of
their yield:

![Heat into store per month, without and with the trees](img/sim-monthly.svg)

*Per month at ΔTset 10 K, calibrated model (SW10), with the incidence
angle effect: without shading (light) and with trees 30° high to the
south (dark). March to June come out as high as or higher than July: the
store is cool then (guessed 30–50 °C in the morning) and the sun already
stands above the trees, while in July the store is already hot (68 °C).
The spring figures rest on guessed store temperatures; the recording
starts in July.*

**The recommendations hold with the trees**: at ΔTset 6 / 8 / 10 / 12 K the
heat is 1934 / 1912 / 1887 / 1866 kWh and the pump electricity 38.1 / 26.8 /
18.3 / 14.6 kWh, so 10 K is best (8 K −1.4, 12 K −2.3 kWh el a year); minimum
speed 20 / 30 / 40 %: 1867 / 1887 / 1902 kWh, 16.6 / 18.3 / 21.2 kWh el, so
30–40 % stay equal and 20 % stays worse.

**Results, base case (per year, mean of 2020–2023, without incidence
angle effect):**

| ΔTset | Heat into store | Mean speed | Pump electricity | Extra heat vs 10 K | Extra electricity vs 10 K | Net, heat valued at heat-pump COP 3.5 | Rating |
|---|---|---|---|---|---|---|---|
| 4 K | 2180 kWh | 69 % | 56.7 kWh | +78 kWh (+3.7 %) | +37.8 kWh | −16 kWh el | 🔴 pump eats more than the gain |
| 6 K | 2157 kWh | 55 % | 40.2 kWh | +55 kWh (+2.6 %) | +21.3 kWh | −6 kWh el | 🟡 |
| 8 K | 2129 kWh | 44 % | 27.0 kWh | +27 kWh (+1.3 %) | +8.1 kWh | −0.4 kWh el | 🟢 |
| **10 K (BX, RESOL default)** | **2102 kWh** | **36 %** | **18.9 kWh** | — | — | **0** | 🟢 **chosen** |
| 12 K | 2082 kWh | 32 % | 15.7 kWh | −20 kWh | −3.2 kWh | −2.5 kWh el | 🟡 |
| 14 K | 2069 kWh | 31 % | 14.6 kWh | −33 kWh | −4.3 kWh | −5 kWh el | 🟡 |
| 16 K | 2062 kWh | 30 % | 14.3 kWh | −40 kWh | −4.6 kWh | −7 kWh el | 🟡 pump at its 30 % minimum |

![ΔTset sweep: heat, pump electricity and net](img/sim-dtset.svg)

*Calibrated model (SW10), 30 % minimum. Left: heat into the store falls
steadily with ΔTset. Middle: the pump's electricity falls faster. Right:
the two combined, with the heat valued at what the heat pump would need
for it (COP 3.5); 10 K is the reference, so it is 0. With the colder coil
surroundings a lower ΔTset now pays (the first pass, in the table above,
had 8–10 K equal).*

- **Lower ΔTset brings slightly more heat** (4 K instead of 10 K: +3.7 %),
  but the pump electricity eats it and more. Heat-pipe tubes barely lose
  output when they run hotter, so a faster pump helps little.
- **8 and 10 K are equal** within 0.4 kWh of electricity a year; the whole
  range 6–14 K is within about ±6 kWh (around €2). The optimum sits at
  8–10 K in every sensitivity case: with 40 % less flow 10 K is 1.7 kWh
  better than 8 K, with 50 % more flow 8 K is 1.5 kWh better.
![Net result for three flow estimates](img/sim-flow-sensitivity.svg)

*The flow estimate is the least certain input (±30 %), so the sweep is
repeated with 40 % less and 50 % more flow (calibrated model, SW10). In
all three a lower ΔTset gains a little; how much depends on the flow
(+2.4 to +8.5 at 4 K).*

- **Spring and autumn don't behave differently**: the relative gain from a
  low ΔTset is about the same every month. The guess that the shoulder
  months gain most is not confirmed by this model.
- **Incidence angle:** tubes catch slanting light better than a flat plate
  (transversal modifier up to 1.2), which matters for a west-facing roof.
  With PVGIS's own beam/diffuse split per hour (53 % beam over the year)
  it adds **+3.8 %** (2181 instead of 2102 kWh at 10 K); the earlier
  assumed shares of 50 % and 80 % gave +2.6 % and +4.4 %. It changes the
  totals, not the ranking of ΔTset (6 / 8 / 10 K: 2237 / 2210 / 2181 kWh).
- **ΔTon/ΔToff** (at ΔTset 8 K): 3 / 1 K gives +14 kWh (+0.7 %) over 5 / 2 K
  with 180 more pump hours; 8 / 4 K gives −35 kWh (−1.6 %). Small.
- **The biggest lever is the pipes**, not the control: 25 m instead of
  15 m costs about **13 %** of the yield (2102 instead of 2409 kWh at
  10 K).

![Yield by variant at ΔTset 10 K](img/sim-variants.svg)

*Every variant against the calibrated base (SW10) at ΔTset 10 K: the
trees cost about 12 % and a shorter pipe would gain about 14 %, far more
than any control setting; the water around the coil matters as much (at
S2's temperature −12.5 %, 11 K below +8.3 %); the flow estimate moves the
total by a few percent; the coil size and ΔTon/ΔToff hardly matter.*

![Incidence angle modifiers](img/sim-iam.svg)

*The incidence angle modifiers used in the `iam` mode (after Quaschning,
Bild 3.25): across the tubes the round absorbers catch slanting light
better than at normal incidence (up to 1.2), along the tubes it falls off
like a flat plate. With a west-facing roof much of the light arrives at a
slant, hence the +2.6 % to +4.4 %.*

**Minimum pump speed.** The start value and lower limit of the speed
control, swept at ΔTset 8, 10 and 12 K (`… minspeed`):

![Minimum pump speed sweep](img/sim-minspeed.svg)

*Calibrated model (SW10), ΔTset 10 K. Heat into the store rises with the
minimum speed: at very low flow the fluid takes long through 2 × 25 m of
pipe and the collector runs hotter. The pump electricity rises too, so
the net result peaks at 40–50 % (+5.7 / +6.8 kWh el against 30 %) and
falls again at 60 %; 20 % is clearly worse (the calibrated 0.34 l/min).
The table below is the first pass.*

| Minimum speed | Flow at minimum | Heat into store (10 K) | Pump electricity | Net vs 30 % | Rating |
|---|---|---|---|---|---|
| 15 % | 1.5 l/min | 2068 kWh | 15.9 kWh | −6.9 kWh el | 🔴 |
| 20 % (BX until 2026-09-16) | 1.8 l/min | 2074 kWh | 16.7 kWh | −5.7 kWh el | 🟡 |
| **30 % (BX since 2026-09-16)** | **2.5 l/min** | **2102 kWh** | **18.9 kWh** | **0** | 🟢 **default** |
| 40 % | 3.2 l/min | 2125 kWh | 22.7 kWh | +2.8 kWh el | 🟢 |
| 50 % | 3.7 l/min | 2138 kWh | 28.3 kWh | +0.9 kWh el | 🟢 |
| 60 % | 4.0 l/min | 2145 kWh | 35.8 kWh | −4.7 kWh el | 🟡 |

- **The change from 20 % to 30 % on 2026-09-16 was right**: about +28 kWh
  of heat a year for 2 kWh more pump electricity.
- 40 % is a hair better still (+2.8 kWh el a year, under €1), within what
  the model can resolve. CoSTOS's default minimum stays **30 %**, as on the
  BX; 30–50 % are all fine.
- At ΔTset 8 or 12 K the picture is the same.

**Dynamic ΔTset.** Could a ΔTset that changes with the season, the store
temperature or the sun do better than a fixed 10 K, especially in spring
and autumn? Tested with the trees and the incidence angle (`… dynamic`):

| Strategy | Heat into store | Pump electricity | Net vs fixed 10 K | Rating |
|---|---|---|---|---|
| Fixed 10 K | 1896 kWh | 18.4 kWh | 0 | 🟢 |
| Best ΔTset chosen per month (upper bound of any seasonal rule) | — | — | **+0.3 kWh el** | 🟡 nothing to gain |
| Store hot (> 50 °C): 6 K, else 12 K | 1926 kWh | 32.0 kWh | −4.9 kWh el | 🔴 |
| Store hot: 12 K, else 6 K | 1892 kWh | 20.9 kWh | −3.4 kWh el | 🔴 |
| Strong sun (> 600 W/m²): 6 K, else 12 K | 1933 kWh | 35.6 kWh | −6.5 kWh el | 🔴 |
| Strong sun: 12 K, else 6 K | 1887 kWh | 16.6 kWh | −0.6 kWh el | 🟡 |

**No.** The best month-by-month choice is 8 K in July, September and
October and 10 K otherwise, and it gains 0.3 kWh of electricity a year;
every rule that switches during the day does worse than a fixed 10 K. The
reason is the same as for the fixed sweep: heat-pipe tubes lose almost
nothing when they run hotter, so more flow buys little heat, while the pump
pays for every extra percent. A dynamic ΔTset could still make sense for a
different goal than the most heat, for example getting the store top hot
quickly (a "target temperature" mode); that is a comfort question, not a
yield question, and not needed while the heat pump covers the heating
season.

**Reproduce.** SW10: `python3 tools/sim/yield_sim.py pvgis-components.csv
check` (against the recording) and `… sw10` (all sweeps on the calibrated
model, about half a minute); `tools/sim/plots.py pvgis-components.csv`
redraws the charts (a minute). First pass:
`python3 tools/sim/yield_sim.py pvgis.csv` (all cases),
`… onoff` (ΔTon/ΔToff), `… iam` (incidence angle), `… minspeed`
(minimum pump speed), `… trees` (shading fit), `… dynamic` (dynamic
ΔTset), and
`python3 tools/sim/plots.py pvgis.csv` for the charts; the PVGIS download
command is in the header of `yield_sim.py`. A full run takes about a
minute.

**Conclusion of the first pass** (superseded by SW10 above, which keeps
the same defaults for shadow mode and recommends 8 K / 40 % after the
changeover). The default ΔTset for CoSTOS's speed control is **10 K**:
as good as 8 K for the yield, the RESOL default, and the same as the BX, so
shadow mode compares like with like. Configurable. ΔTon/ΔToff stay at the
BX's 5 / 2 K, the minimum pump speed at 30 %. The realistic year for this
installation is about **1900 kWh** of solar heat into the store (trees
included). Still open (10.2, SW7): the rest of the November gap, and a check
of the spring figures once there is spring data.

### 8.3 Simulation tests (`costos-sim`)

**Why.** Unit tests check each function on fixed inputs; replay checks the
on/off decisions against the BX but is open loop (8.1). What only shows in
a closed loop (a speed control holding ΔT, a store maximum stopping a
heating store, an emergency latch releasing after the collector cools, a
restart in the middle of all that) needs a model whose temperatures react
to what CoSTOS does.

**What runs, every simulated second:** the plant gives S1–S5 → a simulated
sensor layer turns them into readings (with injected faults) →
**`costos_cycle::step`, the very function the daemon calls**: sensor
offsets, plausible ranges, the control chain `costos-core::solar` (ΔT
control AND store maximum → speed control → anti-seize/purge), the
monitor's inhibit, `costos-safety::supervise_solar_pump`, the
plausibility checks and the heat counter → the resulting flow goes back
into the plant.

```mermaid
flowchart LR
    P[plant model] --> F[fault injection] --> C
    subgraph C [costos_cycle::step, same in costosd]
        O[offsets] --> R[plausible ranges] --> S[solar chain] --> I[inhibit] --> V[supervisor]
        V --> M[monitor]
        V --> H[heat counter]
    end
    V -- duty --> P
    M -. inhibit next second .-> I
```

**The plant** is the Python yield model of 8.2 in Rust, same nodes:
data-sheet collector with heat pipes as thermal diodes, corrugated pipes
(inner 15 mm) 2 × 25 m, lower coil UA 650 W/K, two store nodes of 400 l,
**calibrated against the recording** (8.4): the calibrated flow table, the
collector sensor reading 8 K low, the coil's surroundings 7 K colder than
S2, and 90 % of the data-sheet output. One more change: the collector's heat capacity is
**40 kJ/K** instead of 15 kJ/K. It barely matters for the yield (under
1 %), but a lot for the control: with 15 kJ/K a clear summer morning gave
about 20 starts, because the cold fluid from 25 m of pipe kept cooling the
small collector node below the switch-off difference; the recording shows
one to three starts on clear days. 58 heat pipes with absorbers, the
manifold and its fluid come to roughly 35–45 kJ/K. The weather is a
clear-sky formula with scripted clouds and the trees to the south, so CI
needs no data files.

**The scenarios** (`crates/costos-sim/tests/scenarios.rs`, about one second
for all of them in `cargo test --workspace`):

| Scenario | What must hold | Result | Rating |
|---|---|---|---|
| Clear summer day | ΔT at the 10 K setpoint while controlling (mean within 0.5 K, 95 % within ±1.5 K), at most 10 starts, 14–22 kWh, no alarm, CoSTOS's heat counter within 3 % of the model's heat | ΔT held, 5 starts, 15.4 kWh, collector below 70 °C, no alarm | 🟢 |
| Passing clouds (every 20 min) | Still follows the sun; minimum off time (60 s) after every stop; at most 12 starts in any hour | Holds | 🟢 |
| Full store, then stagnation | Store bottom never above 80.5 °C (store maximum set to 80 °C here: with the real flow, 90 °C takes several clear days); pump off whenever the collector is at 130 °C or more; the latch holds down to 120 °C and is released below | Holds; the collector peaks around 160 °C | 🟢 |
| Collector sensor open for 2 min | Off in the same second, `sensor unknown`, running again afterwards | Holds | 🟢 |
| Collector sensor open for 30 min at noon | Without flow the collector stagnates within about 20 min; when the sensor is back at > 130 °C, the emergency latch keeps the pump off for the rest of the day | Holds: **safe, but the day's heat is lost** | 🟡 see below |
| Store sensor shorted for 10 min | Off during the fault, running again after | Holds | 🟢 |
| Collector sensor stops updating | Pump off once the reading is stale (10 s) and from then on | Holds | 🟢 |
| Pump stuck (signal, no flow) from 11:00, mid-run | "No circulation" alarm within two 10-minute windows and before the collector emergency; the emergency stop still cuts the signal at 130 °C | Alarm after ≈ 23 min | 🟢 |
| Pump dead from the morning | "No circulation" alarm 10 min after the first start; pump inhibited after three failed checks (≈ 30 min) and stays off | Holds | 🟢 |
| Restart at 14:00 in normal operation | Pump back within a minute, no protection trips | Holds | 🟢 |
| Restart while the collector cools through 125 °C | Starts latched (4.2): no start into the hot collector while above 120 °C | Holds | 🟢 |
| Overcast winter day behind the trees | No solar run; exactly one anti-seize run, 10 s at 100 % between 12:00 and 13:00 | Holds | 🟢 |
| Stagnation with the S1 offset +8 K | The offset is applied before the supervisor, so the emergency stop acts at a real 130 °C, i.e. while the sensor itself reads only about 122 °C (without the offset: at a real 138 °C) | Holds | 🟢 |
| Warm store, weak morning starts, S1 offset +8 K | 16 July, 13–25 °C, store bottom 40 / 46 / 50 °C: no "no circulation" alarm and no inhibit all day. The pump starts at a real ΔT of 5 K (the BX started at about 13 K), the collector settles instead of cooling by 3 K and the flow can't get 2 K above the store; only the flow's own rise shows the circulation | **Failed** before 1 Dec 2026 (false alarm at 10:17, found in the daemon's simulator); holds since the flow-rise criterion | 🟢 |
| S4 and S5 swapped, clear summer day, S1 offset +8 K | "Flow and return swapped" comes 15 min to 3 h after the first start, not before 15 min of running; no "no circulation" or "ΔT too high" alarm, no inhibit, the day's heat still arrives (above 10 kWh) | Holds | 🟢 |

**What the scenarios taught:**

- **A sensor fault at noon has a deadline.** Without flow the collector
  reaches stagnation in about 20 minutes on a clear day, and after that the
  latch (correctly) keeps the pump off until the evening. So a collector or
  store sensor fault must raise its alarm at once (6.3), and the e-mail
  notification (6.7, milestone 9) is worth having early, already in shadow
  mode.
- **A stuck pump was first only caught by its consequence**, the collector
  emergency. The "no circulation" check now finds it from the
  temperatures alone, within 10 minutes of a start or two windows of a
  mid-run stop; the pump feedback (5.4) will add a direct check later.

### 8.4 The flow, recalibrated, and what the recording says about the loop

**The problem.** Applying the heat counter to the recording with the first
flow table (8.2, from the transport delay after starts) gave **2,033 kWh
for July to November 2026**, 795 kWh in July alone. The collector's data
sheet allows at most about 20 kWh on a perfect clear day, so 25.6 kWh a
day on average over July is impossible.

**The store's energy balance.** From July to mid-September the heat pump
is off and the store is heated by the sun alone. On 67 days with at least
5 h of pumping (and no run the night before), the heat the store took is
its warming (800 l) plus its losses during the run, the losses estimated
from the cooling of the night before (median 4.4 W/K, which includes the
usual overnight use):

| | Per day (mean) |
|---|---|
| Heat by the first flow table | 22.5 kWh |
| Heat by the store balance | 8.0 kWh |
| Ratio store ÷ table | median **0.37** (p25 0.28, p75 0.41) |

Hot-water use *during* the day isn't in the balance, so the true ratio is
somewhat higher; **0.45** is used. The calibrated table:

| PWM | minimum band | 20 % | 30 % | 50 % | 80 % | 100 % |
|---|---|---|---|---|---|---|
| Flow, l/min | ~~0.68~~ **0.30** | ~~0.81~~ **0.34** | **1.13** | 1.67 | 2.30 | **2.66** |

Good to about ±20 % (20 % and the minimum band corrected by the recheck
below). At 100 % that is about 0.3 l/(min·m²), a low-flow
system. The pipes alone should take only 1–2 m of the pump's 7 m at that
flow, so something else throttles: the fluid was replaced in October 2025
after a flush (it was very dirty, and the flow indicator's glass is stained
brown), so deposits left in the station (flow setter, non-return valve,
strainer) are the likely place. Worth a look; it changes the flow table,
not the control logic.

**Recheck with the hot-water draws (2 Dec 2026, `tools/flow/flow_recheck.py`).**
The step from 0.37 to 0.45 above was a guess for the hot water used
during the day. Hot water is drawn through the fresh-water coil, which
has no sensor (installation.md, Store; S6–S8 belong to the heating
circuit, closed outside the heating season), so the draws are found
from the store itself: per 10 minutes, the store's warming plus its
standing loss minus the solar heat by the table is what else happened.
With the pump off this is quiet (p5 … p95: −750 … +150 W), and a strong
negative value (below −1000 W, ≥ 0.17 kWh in 10 minutes) is a draw.

| Step | Result | Rating |
|---|---|---|
| Pure standing loss | **5.1 W/K** (median of the nightly medians, 146 nights; a median ignores the few draw blocks of a night). The 4.4 W/K above included night-time use; `costos-sim` already uses 2 × 2.5 W/K | 🟢 |
| Draws by hour (pump off, Jul–15 Sep) | Mornings 6–10 h (up to 290 W mean), evenings 18–19 h (550 W at 19 h), smaller amounts in between; nights ≈ 0 | 🟢 clear pattern |
| Draws seen per day (pump off) | Median 1.1 kWh, almost all outside the run window, so they never biased the calibration | 🟢 |
| Draws hidden in the runs | The hourly draw power applied to every running minute: median **1.1 kWh a day** (table heat 10.1 kWh a day) | 🟡 an estimate |
| Ratio store ÷ table, run window | 0.81 without draws (= November's 0.37 against the first table); **0.94** with the hidden draws (p25 0.71, p75 1.03), 64 days | 🟢 |
| Per PWM band (non-negative least squares over the days, 90 % bootstrap range) | below 25 % (practically 20 %): **0.42** (0.16–0.73), 16 % of the heat; 25–35 %: **1.00** (0.83–1.19), 52 %; above 35 % (practically 40 %): **0.95** (0.73–1.14), 31 % | 🟢 30 %+ confirmed, 🔴 20 % too high |
| Weak days or low speed? | Weak days at > 25 % give 1.03, good days at 22–24 % give 0.56–0.60: it is the speed | 🟢 |

**So:** 30 % and above stay as they are. At 20 % the effective flow is
only about **0.34 l/min** instead of 0.81; the pump runs just above its
PWM2 minimum there (7–15 % minimum speed, 15–95 % rising linearly), and
at such a low flow the pipes between the coil and S4/S5 also lose heat,
which inflates S4 − S5. Both end up in the factor, so the table holds
*effective* values for flow × (S4 − S5). The minimum band and 10 % get
0.30 l/min, just below. CoSTOS never runs below its 30 % minimum, so this
only changes the BX's 20 % runs before 16 Sep 2026 in the recording
(heat by the table July–November: **917 → 845 kWh**, all of it July to
mid-September) and the simulators' low-speed cases.

**Minimum speed with the corrected table** (`yield_sim.py … minspeed`,
ΔTset 10 K, net in kWh of heat-pump electricity at COP 3.5, as in 8.2):

| Minimum speed | Flow at minimum | Heat into store | Pump electricity | Net vs 30 % | Rating |
|---|---|---|---|---|---|
| 15 % | 0.32 l/min | 1975 kWh | 48.8 kWh | −10.8 kWh el | 🔴 |
| 20 % (BX until 2026-09-16) | 0.34 l/min | 1975 kWh | 49.2 kWh | −11.2 kWh el | 🔴 |
| **30 % (BX since 2026-09-16, CoSTOS default)** | **1.13 l/min** | **2015 kWh** | **49.4 kWh** | **0** | 🟢 |
| 40 % | 1.44 l/min | 2029 kWh | 51.8 kWh | +1.6 kWh el | 🟢 |
| 50 % | 1.67 l/min | 2039 kWh | 55.5 kWh | +0.8 kWh el | 🟢 |
| 60 % | 1.80 l/min | 2045 kWh | 60.6 kWh | −2.6 kWh el | 🟡 |

The raise from 20 % to 30 % on 16 Sep 2026 was right, more clearly than
8.2 showed (about +40 kWh of heat a year). The yield model's other
assumptions are still those of 8.2 (pump electricity and absolute
yields differ from 8.2's tables, which used the first flow table); its
full recalibration stays with SW10 (10.2).

**What would sharpen it further:** a sensor on the hot-water pipe at the
top of the store (a DS18B20, about €3 on the HAT's 1-Wire) gives the
exact draw times; a flow meter in the solar loop (V40 pulse sensor, about
€40–60, the HAT has an input for it) makes the whole estimate
unnecessary.

**Why the transport delay misled.** The pipe is 25 m one way, stainless
corrugated with 15 mm inner diameter (owner), about 5 l plus the station.
With 1.13 l/min the collector's hot fluid would need about 5 minutes on
average to reach S4; the recording shows S4 rising by 5 K after about 3
minutes. Two effects make the first warm fluid arrive early:

- **Laminar flow.** At about 10 cm/s in a 15 mm pipe the fluid doesn't
  mix across the pipe (Reynolds number about 700); it moves in layers,
  the middle about twice as fast as the average. The first hot fluid
  arrives after roughly half the mean transit time, which alone makes
  the flow look about twice as high.
- **Pre-warmed pipe.** The last metres next to the collector and the 3 m
  outdoors are already warm before the pump starts, so warm fluid reaches
  S4 before the collector's own fluid does.

The store's energy balance measures the heat that actually arrived,
whatever the flow pattern, so it is the better calibration.

**What else the recording shows** (clear July days, pump running, means):

| Measured | 07-03 | 07-09 | 07-13 | 07-20 | Meaning |
|---|---|---|---|---|---|
| PWM | 32 % | 31 % | 33 % | 30 % | The BX runs near its minimum most of the day |
| S4 − S5 (flow minus return at the store) | 23.4 K | 20.7 K | 23.5 K | 22.7 K | A large spread: low flow |
| S1 − S2 (what the ΔT control sees) | 7.3 K | 7.4 K | 7.6 K | 7.1 K | |
| S2 − S5 (store sensor minus coil outlet) | 7.0 K | 5.6 K | 8.5 K | 6.9 K | The water around the lower coil is colder than at the S2 sensor |
| from these: S4 − S1 | ≈ +9 K | ≈ +8 K | ≈ +7 K | ≈ +9 K | The flow at the store is **warmer than the collector sensor reads**: S1 sits inside the pipe insulation, not directly on the pipe (owner), so it reads low and slowly |

**Consequence for the collector protection.** With S1 about 8 K low, the
emergency stop at a displayed 130 °C acts at about 138 °C real. The owner
keeps the sensor mounting on purpose (it lasts longer), and the collector
is covered over the summer holidays, so it hasn't stagnated for years.
CoSTOS gets a per-sensor offset (10.2, SW4) that applies to the
supervisor's limits as well as to the control, so the protection can work
on the corrected value.

**The simulation, calibrated.** `costos-sim` (8.3) now uses the calibrated
table and three parameters for what the recording shows: the collector
sensor reads 8 K low, the coil's surroundings are 7 K colder than S2, and
the collector gives 90 % of the data sheet (dirt, the real sky). A clear
July day then gives about 15 kWh (store balance: 15–17 kWh), a mean pump
speed of 38 % (recording 31 %), S4 − S5 of 18 K (22 K) and S1 − S2 of 6.3 K
(7.4 K). Close; the remaining gap fits a flow that is a little lower still
(ratio 0.37–0.45). All twelve scenarios pass with it; the stagnation
scenarios now set the store maximum to 80 °C, since 90 °C takes several
clear days to reach with the real flow.

**What it means for 8.2 (the yield simulation).** The charts and tables in
8.2 were made with the first flow table and without these three effects.
A first look with the calibrated flow and a colder coil surrounding shows
that the **rankings can move**:

| Model variant | Best ΔTset (net vs 10 K) | Best minimum speed (net vs 30 %) |
|---|---|---|
| First pass (8.2) | 8–10 K | 30–50 % equal |
| Calibrated flow, coil surroundings = S2 | 10–12 K (8 K −1.4, 12 K 0.0 kWh el) | 40 % (+1.1 kWh el) |
| Calibrated flow, coil surroundings 11 K colder | **6 K** (+8.7 kWh el), 8 K (+4.8) | **50 %** (+11.1), 40 % (+8.7) |
| Flow rechecked (Dec 2026, 20 % at 0.34 l/min), coil surroundings = S2 | — | 40 % (+1.6), 30–50 % within 2 kWh el; 15–20 % −11 |
| **SW10: fully calibrated** (90 % collector, coil 7 K below S2, 40 kJ/K, CoSTOS's corrected S1, incidence angle, trees) | **4–8 K** (+3.2 … +5.3 at 30 %) | **40–50 %** (+5.7 / +6.8); best together 6–8 K at 40–50 % (+7.6) |

The amounts stay small (at most about 10 kWh of electricity a year, a few
euros), so **the defaults stay** (10 K, 30 %, like the BX) for shadow mode; SW10
(8.2) recommends 8 K at 40 % for the reference installation after the
changeover. The colder the water around the coil really is, the more a
lower ΔTset and a higher minimum speed pay off.

### 8.5 Fuzzing (`costos-fuzz`)

**Why.** "No panics" (6.1) is a rule for the code; fuzzing checks it
against inputs nobody thought of. Everything CoSTOS reads from outside
can be anything: files in the state directory after a power cut or on a
dying SD card, an uploaded backup, the answers of vbus2influx and
VictoriaMetrics, what the kernel writes for the 1-Wire sensors and the
S1 front end. A panic in any of them stops the control loop (the HAT's
watchdog then stops the pump, and the stall guard restarts CoSTOS, but
it would happen again at once).

**How** (21 Dec 2026). `cargo fuzz` needs a nightly toolchain, which
CoSTOS doesn't use; `crates/costos-fuzz` is a small mutation fuzzer on
stable Rust instead: from valid seeds, 1 to 8 mutations per input (bit
flips, "interesting" bytes, inserted, deleted, duplicated and spliced
runs, truncation, edge integers; for JSON also a node replaced by an
edge value such as 1e308, `u64::MAX`, a 10 000-character string or 200
levels of nesting, keys removed or added), each run caught so the
failing input is saved (`target/fuzz-crashes/`), and a call longer than
2 s counted as a hang. Inputs a target accepts join the seeds, so it
works its way into the valid part. Each crate fuzzes its own parsers in
its tests: a few thousand inputs in every `cargo test` (seconds),
`COSTOS_FUZZ_ITERS=1000000 cargo test --release fuzz` for a long run.

| Target | Where | Also checks | Long run (21 Dec 2026) | Rating |
|---|---|---|---|---|
| Settings document, revision file | `costos-config/tests/fuzz.rs` | a valid document survives the round trip to JSON; the store falls back past a damaged revision | 1 000 000 / 200 000, none failed | 🟢 |
| Backup file, `history.bin`, `events.jsonl`, `users.json`, `tokens.json` | `costos-web/tests/fuzz.rs` | the event log still takes events after damage; a users file with absurd hash parameters must fail a login, not take minutes | 1 000 000 / 200 000 / 20 000 (users: a real login each), none failed | 🟢 |
| The store drawing from any valid settings | same | no `NaN` or `inf` in the SVG (sizes of 0, coils at the top, huge numbers) | 1 000 000, none failed | 🟢 |
| History blocks (zstd and the raw format behind it) | `costos-web` `history/codec.rs` | — | 1 000 000 each, none failed | 🟢 |
| VictoriaMetrics' answer (the long history) | `costos-web` `vmhistory.rs` | always as many buckets as asked | 1 000 000, none failed | 🟢 |
| `w1_slave` text, 1-Wire names | `costos-hal/tests/fuzz.rs` | the genuine-or-clone check on whatever was read | 1 000 000 each, none failed | 🟢 |
| S1 edge times | `costos-pt1000/tests/fuzz.rs` | a duty is finite and between 0 and 1 | 1 000 000, none failed | 🟢 |
| vbus2influx's answer | `costosd` `vbus.rs` | **every reading a fault or a finite temperature** (1e308 as f32 is infinite), the BX's speed ≤ 100 % | 1 000 000, none failed | 🟢 |
| Metrics blocks and their stored text, the saved queue, counters, latched alarms, `/proc/uptime`, the Pi's temperature and throttle files | `costosd` `buffer.rs`, `persist.rs`, `clock.rs`, `host.rs` | **a damaged block never gives other text** | 1 000 000 / 200 000, none failed **after the fix below** | 🟢 |

**Found.** Nothing panicked or hung. One real gap: **damaged metrics
blocks decompressed into wrong text.** zstd without its frame checksum
hands back what a flipped bit makes of the data: 2 149 of 4 001 damaged
blocks "decompressed", and a changed digit (55.5 → 57.5) would have
reached VictoriaMetrics as a wrong value. Also, an empty block file (a
power cut) decompressed into nothing, and its samples were then counted
as sent. Fixed: blocks carry the checksum, an empty block is damaged,
both are dropped and counted (6.5). After the fix, 106 of a million
damaged blocks decompressed, each into the original text.

### 8.6 Soak test (`tools/soak/`)

**Why.** Unit tests run for seconds; CoSTOS runs for years on a Pi with
1-8 GB. A slow leak, a file that only grows, a thread per restart or a
web page that gets slower with history would only show after months.

**How** (21 Dec 2026). `tools/soak/run.sh` runs the simulator at full
speed (about a simulated day per wall-clock second) through a year in
two halves with a stop and restart in between (counters, history,
events and the metrics queue must carry over), while `monitor.py`
samples the daemon every 2 s (memory, threads, open files, the state
directory) and requests the overview, the history (a day, 720 points),
the events and their JSON once a second. Two runs:

| Run | Setup | Result | Rating |
|---|---|---|---|
| A, a year, VictoriaMetrics reachable (`fakevm.py`, 15.7 million samples accepted) | 989 page requests | **memory 28 → 30 MB, flat** in both halves; 5-6 threads, 7-9 open files throughout; every request answered, none slower than 1 s; the state directory grows only by `events.jsonl` (345 KB for 3 656 events: 1 825 pump starts; capped at 10 000 lines, so about 1 MB after 2.7 years, then rewritten to half, unit test `the_file_stays_bounded`); counters, history and events carried over the restart | 🟢 |
| B, VictoriaMetrics unreachable, buffer 32 MB | — | memory at the full buffer about 80 MB (32 MB of samples plus the text's overhead), flat; the buffer events came (80 %, then "dropped") | 🟢 after two fixes |

**Found in B:**

| Finding | Effect on the Pi | Fix | Rating |
|---|---|---|---|
| The pause between two sends (up to 60 s) was a plain sleep, so a stop waited for it | a `docker stop` during an outage took up to 60 s; Docker kills after 20 s (`--stop-timeout`), so **the samples waiting for VictoriaMetrics were lost**, the very ones the buffer keeps | the pause waits on the stop (unit test `a_stop_ends_the_pause_between_tries`); B again: both halves end with 0, 13 604 waiting samples saved and queued first at the next start | 🟢 fixed |
| The stall guard was disarmed only on SIGTERM, not when the loop ended otherwise | the end of `--days`/`--seconds` (and in principle the restart for new installation settings) could be cut off with 70 while saving | disarmed after the loop on every path | 🟢 fixed |
| The buffer events re-armed whenever the buffer fell below half, which compressing an hour of samples does during an outage | repeated "80 % full" and "dropped" events (and mails) within one outage | re-armed only after VictoriaMetrics was reachable again (6.5) | 🟢 fixed |
| At full simulator speed the buffer fills with uncompressed samples: compression waits for the next try, up to 60 s, which is two simulated months | none (in real time that is 60 samples) | none; B shows memory at the cap and the events, not how long a 32 MB buffer lasts (the 1.1 MB a day of 6.5 is measured separately) | 🟡 simulator only |

To repeat: `cargo build --release -p costosd`, then
`python3 tools/soak/fakevm.py 18428 &` and
`tools/soak/run.sh A http://127.0.0.1:18428 512 18090` (or
`tools/soak/run.sh B http://127.0.0.1:1 32 18091` for an outage);
the logs and CSVs go to `soak-out/`.

---

### 8.7 Container test

**Why.** The image is `FROM scratch`: no shell, no `/etc`, no zoneinfo,
the daemon as PID 1. Its behaviour there (time zone, signals, the
volume, the health check, exit codes) is not covered by `cargo test`.

**How** (21 Dec 2026). `ghcr.io` (and the musl standard library) can't
be reached from the test machine, so the image was rebuilt there from
the Dockerfile's final stage: the same `FROM scratch`, the same two
binaries, `TZ`, `HEALTHCHECK` and `ENTRYPOINT`; the binaries were built
fully static against glibc (`-C target-feature=+crt-static`) instead of
musl. What that leaves untested is musl's own part: its allocator and its
DNS resolver (only used for the VictoriaMetrics, MQTT and mail
addresses). Docker 29.10, x86_64; the commands as in the README and
bring-up 6. For shadow mode a stand-in for vbus2influx answered `GET /`
with the current time.

| Check | Result | Rating |
|---|---|---|
| First start (`--sim`, README's run command with a volume) | Reference installation saved as revision 1, setup code in `docker logs costos 2>&1 \| grep setup`, web at :8080, first user made; `healthy` after the first check | 🟢 |
| Time zone without zoneinfo files | Local time correct (`TZ=Europe/Berlin`, the time zone data is built into the binary). Since 22 Dec 2026 CoSTOS ignores `TZ` and works in UTC; the zone data now serves the display (6.3 "Time") | 🟢 |
| `docker stop` | 1.6 s (`--sim`), 1.7 s (`--hat-sim`), exit 0; counters and history saved. Well inside bring-up's `--stop-timeout 20` | 🟢 |
| Restart | No new setup code (users kept), settings and counters kept, the history of the last run restored | 🟢 |
| `docker kill -s KILL`, start again | Exit 137; at the next start "didn't stop cleanly" in the log and a warning event | 🟢 |
| Shadow mode (`--shadow`, `--network host`) | Reads the stand-in, compares with the BX, today's agreement on the overview | 🟢 |
| vbus2influx gone for 75 s, then back | Stale after 60 s: sensor alarm, supervisor holds the pump off, events for the sensors; back: pump on, the alarm clears after 60 s of valid data (as designed, 6.2). **Found:** the pump-off event and an extra notice said "store maximum reached", because a store sensor without a value counted as "reached". **Fixed:** the notice is only for a real "reached" (`costos-cycle`, `webview.rs`, test `a_store_sensor_fault_is_not_a_full_store`) | 🟢 fixed |
| `--hat-sim` (bridge network, `-p 18080:8080`) | 1-Wire map, first readings after 1.6 s, watchdog self-test ok, web reachable through the port mapping | 🟢 |
| Health check by hand (`docker exec costos-hat /costos-bringup health`) | `ok`, exit 0 | 🟢 |
| No HAT, no `--privileged` (the default mode on a PC) | Clear message, exit 1. **Improved:** the message now says what to do in Docker (`--privileged` or `--device`, bring-up 6 and 7) | 🟢 |
| `costos-bringup watchdog` / `onewire` without a HAT | "not a Raspberry Pi …", exit 3 | 🟢 |
| `--read-only --cap-drop ALL --security-opt no-new-privileges` (`--sim`) | Runs, healthy, stops with exit 0: CoSTOS writes only to `/data`. Hardening option where no hardware is needed (the HAT needs `--privileged` or the devices) | 🟢 |
| Image size | 21.6 MB (glibc-static build; the musl build is of the same order) | 🟢 |
| User | root (no `USER`): needed for `--privileged` hardware access; the non-root ways are in bring-up 7 | 🟡 by design |
| Restart policy | `unless-stopped` doesn't restart after `docker stop` or `docker kill` (Docker's rule); it does after a crash or the stall guard's exit | 🟢 |

**Still to do on the Pi**: the published arm64 image itself (musl), with
the HAT (bring-up 6), and DNS names for VictoriaMetrics and the broker.

### 8.8 Mutation testing (`cargo-mutants`)

**Why.** Coverage says a line ran, not that a test would notice it being
wrong. `cargo-mutants` changes the code one small step at a time (`>`
to `>=`, `||` to `&&`, a function body to `Default::default()`, a field
left out) and runs the tests: a change that no test notices ("missed") is
either a gap in the tests or a change that can't make a difference
("equivalent"). Run on the three crates the pump's safety rests on, and
on the two that turn the HAT's signals into readings and outputs
(`costos-pt1000`, `costos-hal`).

**How** (21 Dec 2026, cargo-mutants 27.1). From the repository:

```sh
cargo install cargo-mutants
cargo mutants -p costos-safety
cargo mutants -p costos-core  --test-package costos-core,costos-cycle,costos-sim,costos-replay
cargo mutants -p costos-cycle --test-package costos-cycle,costos-sim,costos-replay
cargo mutants -p costos-pt1000
cargo mutants -p costos-hal          # about 20 min: threads and timeouts
```

The test packages include the simulation and replay tests, which also
exercise `costos-core`. About 1 s per mutant; the three crates take
about 10 min on two cores.

| Crate | Mutants | Caught | Not compilable | Missed at first | Missed now |
|---|---|---|---|---|---|
| costos-safety | 36 | 33 | 0 | 3 | 3 equivalent |
| costos-core | 421 | 389 | 27 | 58 (60 with its own tests only) | 5 equivalent |
| costos-cycle | 34 | 26 | 8 | 11 | 0 |
| costos-pt1000 (22 Dec) | 364 | 341 | 9 | 73 | 14 equivalent |
| costos-hal (22 Dec) | 376 | 274 + 50 that hang a test | 39 | 73 | 5 equivalent; 8 more only with `gpio-sim` (below) |

A mutant that makes a test hang (a loop that never sleeps or never
stops, mostly in the S1 and simulator threads) is counted by
cargo-mutants as a timeout: the test would hang in CI just the same, so
it is caught.

**What the gaps were**, now closed with tests written from the
specification (each says which rule it pins):

| Where | Gap | Rating before |
|---|---|---|
| `monitor`: "inhibit after 0 failures" | `> 0` changed to `>= 0` would hold the pump off for good, unnoticed | 🔴 |
| `monitor`: every check switched off (time 0) | none of the four "off" settings was tested | 🔴 |
| `monitor`: `with_latched`, `acknowledge` | the ΔT-too-high alarm could be lost at a restart or survive an acknowledgement; the round trip test had it `false` | 🔴 |
| `monitor`: night circulation | it needs the collector rising **and** the store falling; `&&` to `||` went unnoticed, and the 3 K / 0.5 K limits weren't tested exactly | 🟡 |
| `monitor`: running circulation, ΔT too high | flow over return `-` to `+`; "more than 50 K" and "less than 1 K of rise" at their exact values | 🟡 |
| `monitor`: the night window | only the wrapping case, not its edges or a window within one day | 🟡 |
| `cycle`: `restart`, `acknowledge`, `with_counters` | a restart could keep the old control and supervisor state; acknowledging or a backup restore could wipe what they must keep | 🔴 |
| `speed`: PI integral | `ki × error × dt`: every test stepped 1 s, so `/ dt` went unnoticed; a late cycle would have got the integral wrong | 🟡 |
| `speed`, `delta_t`, `anti_seize`, `sensor`, `heat`, `cycle`: limits | fixed speed (min = max), one bad gain, a band of 0, the step band edges, the minimum run time and collector minimum at their exact values, a window ending at midnight, the weekly purge, the plausible range (documented inclusive, never tested), the ±20 K offsets, the heat counter's remainder, "above 80 °C" | 🟡 |

In `costos-pt1000` and `costos-hal` (22 Dec):

| Where | Gap | Rating before |
|---|---|---|
| `ramp::Ramp::high_fraction` | every test went through the self-test calibration, whose straight-line correction absorbs any shift or scale of the model: a wrong numerator or period went unnoticed. Now the model alone is checked against ngspice and its ends (0 at the bottom of the ramp, 1 at the top) | 🔴 |
| `cvd`: the Newton slope below 0 °C | Newton converges with a rough slope (the C term is tiny), so the round trip can't see one: the slope is its own function now, checked against a finite difference | 🟡 |
| `ramp`: self-test limits, range ends | gain 0.8…1.25 and offset < 0.2 untested; "below the ramp" and "above 3 kΩ" after the correction, and the raw 0.005/0.995 limits, untested | 🟡 |
| `ramp::bisect` | a non-finite end with a sign change, a root at either end | 🟡 |
| `edges`: decoding | median of an even count, `min_periods` inclusive, the noise limit exclusive and a single edge, coincident edges, the ±2 % period rule | 🟡 |
| `edges::synth` (also the simulator's noise) | the xorshift64* sequence, the distributions, that jitter only delays: nothing pinned them, so a simulation could change silently | 🟡 |
| `ds18b20::check` | the power-up exemption needs all three bytes (one was enough unnoticed: a stuck byte 6 at 21 °C would pass), byte 5 or 6 alone, family B1, byte 6 = 0x10, the config and alarm notes, the wording | 🔴 |
| `onewire::OneWireReader` | stale on a hung bus, rounds keeping their period, the scan every 30 s (not every round), "no therm_bulk_read", dropping stops the thread, a 10 K jump inclusive, ROM IDs | 🔴 (stale) |
| `s1::S1` | stale on a hung comparator line; a failed sensor capture is a read error but a failed reference capture is skipped (swapped unnoticed); `stop` hands back the lines, dropping stops the thread; the rejected share | 🔴 (stale) |
| `pump::readback_config` | the ±150 µs tolerance (`*` to `+` would accept anything) | 🟡 |
| `watchdog::Heartbeat` | dropping it stops the thread with the line low | 🟡 |
| `linux` sysfs parts | the PWM export and the wait for udev, the 1-Wire family filter, an unreadable value is an I/O error and not a missing sensor | 🟡 |
| `sim` knobs | relay, PWM fault, jitter, edge times: the bring-up rehearsal's controls | 🟡 |

One test written for this was wrong at first, not the code: the minimum
run time test expected the stop one second after ΔT fell, but ΔT is
smoothed over a few seconds (as designed); it now feeds the low ΔT from
the start.

**The equivalent ones** (reviewed; no test can catch them, as the
result is the same either way):

| Where | Mutant | Why it changes nothing |
|---|---|---|
| `costos-safety` `supervise_solar_pump`, hottest store sensor | `t > b` → `t >= b` | equal: both branches give the same value |
| `costos-safety` `supervise_solar_pump`, "never more than asked" | `allowed > requested` → `>=` or `==` | `allowed` is 0 % or `requested`, never more: the guard is redundant on purpose (it protects a future rule) |
| `costos-core` `heat::FlowSource::flow` | `d < 10.0` → `<=` | 10 % reads the same table row either way |
| `costos-core` `speed::to_duty` | `is_nan() \|\| <= 0.0` → `&&` | NaN and negatives cast to 0 % anyway |
| `costos-core` `speed::limit` | `>` → `>=`, `<` → `<=` | at the limit both give the limit |
| `costos-core` `speed::step` | `dt > MAX_DT` → `>=` | equal: both give `MAX_DT` |
| `costos-pt1000` `ramp`: `d.abs() < 1e-6` in the fit (→ `<=`, `==`) | a near-zero spread of the references | the gain limit refuses the fit anyway: a second guard |
| `costos-pt1000` `ramp`: the self-test and raw-duty limits (`>`/`<` → `>=`/`<=`, 6 mutants) | exactly at 0.8, 1.25, 0.2, 0.005, 0.995 | a float exactly on the limit; either answer is right there |
| `costos-pt1000` `ramp`: the search range (`× 1.001`, `× 0.999` → `+`, `/`; the `> 0`, `< 0` end checks → `>=`, `<=`) | a bound a fraction of an ohm off, or a model exactly 0 at an end | beyond the ramp the duty saturates; 3 kΩ caps the top anyway |
| `costos-pt1000` `edges::synth`: `uniform() < late_p` → `<=` | | a draw exactly equal to the probability |
| `costos-hal` `pump::judge` 0 %/100 % (`<`, `>` → `<=`, `>=`); `onewire` and `linux` wait loops (`<` → `<=`); `sim` watchdog timing (`<` → `<=`) | | one exact value, or one more 20 ms sleep |

**The GPIO lines on the kernel's simulated chip** (22 Dec 2026). Eight
mutants in `costos-hal::linux` were out of reach: finding a line, setting
an output, reading an input and its active level, capturing edges and
their direction all need a GPIO chip. The kernel has a simulated one for
exactly this, `gpio-sim`: a real character device with real interrupts and
time stamps, whose lines a test sets and reads through sysfs. The test
`gpio_sim_every_line_of_the_hat` makes a chip with the Pi's lines
`GPIO0`–`GPIO27` and checks every output (low when opened, then as set, each
on its own pin), the inputs, both edges in order with their spacing, edges
from before the window being dropped, the inverted input, a line already
held, and a line that doesn't exist. It needs root and the module, so it is
`#[ignore]`d and runs in CI (job *GPIO on the kernel's simulator*, which
installs `linux-modules-extra` for the runner's kernel). A mutation run of
`linux.rs` there: 51 mutants, 41 caught, 9 not compilable, 1 missed (the
equivalent wait loop above). What only the board can show is left to the
bring-up (3): that the lines are wired to what the names say.

### 8.9 Dependency check (`cargo deny`)

**Why.** CoSTOS ships about 180 crates it didn't write. A security
advisory for one of them, a yanked version or a licence that doesn't fit
MIT should stop a push, and a new advisory should be noticed without
anyone looking. What is only out of date is reported once a month
(below).

**How** (21 Dec 2026, cargo-deny 0.22). `deny.toml` at the top of the
repository, checked by the workflow *Dependencies*
(`.github/workflows/deny.yml`) on every push and pull request and every
Monday morning; a failed scheduled run is mailed by GitHub. Locally:
`cargo install cargo-deny && cargo deny check`.

| Check | Rule | Rating |
|---|---|---|
| advisories | no RustSec advisory or unmaintained notice for a crate in the build, no yanked version; an advisory that doesn't apply goes into `ignore` with its reason | 🟢 |
| licenses | MIT, Apache-2.0, BSD-2/3-Clause, 0BSD, BSL-1.0, ISC, Unicode-3.0, Unlicense, CDLA-Permissive-2.0 (the CA list for TLS); each because a crate uses it | 🟢 |
| bans | no wildcard versions; two versions of one crate only warn (six pairs today, all inside the RustCrypto and syn families) | 🟢 |
| sources | crates.io only, no git dependencies | 🟢 |
| targets | only Linux, musl and glibc, amd64 and arm64: what CoSTOS is built for | 🟢 |

**What the first run found** and what was done:

| Finding | Matters for CoSTOS | Done | Rating |
|---|---|---|---|
| RUSTSEC-2026-0650, serde_json < 1.0.157: a crafted JSON nesting through the `RawValue` marker overflows the stack | **Yes**: `raw_value` is compiled in (axum enables it), and CoSTOS parses foreign JSON into a `Value` (vbus2influx's answer, VictoriaMetrics' answers, uploads). Checked: the advisory's payload aborted 1.0.154 with a stack overflow, 1.0.157 returns an error. The pump would have been safe (the watchdog), the daemon not | updated to 1.0.157; test `deeply_nested_raw_value_is_an_error_not_a_crash` in `vbus.rs` (aborts with the old version, passes with the new) | 🟢 fixed |
| RUSTSEC-2026-0649 and -0659, serde_json: `RawValue` from a map skips validation; a `bool` map key gives a non-UTF-8 error text | hardly (CoSTOS deserializes neither) | the same update | 🟢 |
| RUSTSEC-2026-0385, ctutils < 0.4.4 (under argon2): non-constant-time comparisons | slightly: a timing side channel on password checks, on the local network | updated to 0.4.4, which needs Rust 1.87: `rust-version` raised from 1.85 (CI and the image build with stable anyway) | 🟢 |
| Yanked: serde / serde_core / serde_derive 1.0.229, pin-project-lite 0.2.18 | no known effect | updated to 1.0.230 and 0.2.19 | 🟢 |
| Wildcard path dependencies between the workspace's crates | no: they are never published | `publish = false` for the workspace, which says so | 🟢 |

**The monthly report** (22 Dec 2026). cargo deny says what is *wrong*;
it doesn't say what is merely *old*. The workflow *Dependency report*
(`.github/workflows/deps-report.yml`) runs `tools/deps/report.py` on the
1st of every month and on request: the report goes into the job summary
and into an issue "Dependency report YYYY-MM" (label
`dependency-report`, last month's closed so one is open). It opens **no
pull requests**: an update is a commit of its own with the full checks,
and a major version needs its changelog read, which a bot can't do.

| Part | Compared | 🟢 | 🟡 | 🔴 |
|---|---|---|---|---|
| Rust | `rust-toolchain.toml` with the newest stable release | the newest | one or two minors behind (or a patch) | three or more minors behind |
| Direct dependencies | each crate's requirement, `Cargo.lock`, `cargo update --dry-run --verbose`, crates.io | locked = newest | `cargo update -p` takes a newer one | the newest is outside the requirement: a `Cargo.toml` change |
| Indirect dependencies | `cargo update --dry-run --verbose` | — | counted, listed folded (would update / held back by a requirement or the minimum Rust) | — |
| GitHub Actions | `uses:` tags with each action's latest release | same major | — | newer major |
| Docker base image | the build stage's Debian with Debian's current stable | stable | an older release | — |

A source that can't be reached gives "couldn't check" (❔) instead of
failing the report. The first run here (22 Dec 2026, from the
workspace, so without the GitHub and Debian answers): 12 direct
dependencies 🟢; 5 🟡 (jiff 1.1.1, libc, proptest 1.12, tokio 1.55,
ureq 3.6); 3 🔴 (maud 0.28, sha2 0.11, zstd 0.14); 35 indirect updates,
2 held back. The first run in CI the same day (issue #4) added what
the workspace couldn't reach: Rust 1.97.1 pinned, 1.100.1 out (🔴, the
planned move); six actions a major version behind (🔴: checkout and
upload-artifact v4 → v7, the four Docker actions one major each); the
build stage on Debian bookworm, trixie stable (🟡). To repeat:
`python3 tools/deps/report.py` from the repository root.

**What was done with the first report** (22 Dec 2026), one commit each,
tried on a throwaway branch in CI first:

| Update | What changed for CoSTOS | Checked | Rating |
|---|---|---|---|
| `cargo update` (jiff, libc, proptest, tokio, ureq, 35 indirect) | nothing in the code. ureq 3.6 made aws-lc-rs (C and assembly) its default TLS; CoSTOS uses ureq without TLS, so none of it is built in | all tests, `cargo tree` | 🟢 |
| sha2 0.10 → 0.11 (API tokens' hashes) | nothing in the code; the second, older set of hash crates leaves the tree | all tests | 🟢 |
| maud 0.27 → 0.28 (the pages' HTML) | names: `Markup` → `Html`, `Render` → `ToHtml`, `PreEscaped` → `Html::from_already_escaped_const` (fixed strings only, so user input can't go in unescaped there) | 16 pages from the old and the new build: the same HTML apart from numbers and tokens | 🟢 |
| zstd 0.13 → 0.14 (metric buffer, history blocks) | nothing in the code; the C library built in goes from 1.5.7 to 1.6.0 | 600 blocks written by each version, read by the other | 🟢 |
| Rust 1.97.1 → 1.100.1 | one new clippy lint, one place (a fuzz test) | CI: tests, `no_std` build, both image architectures | 🟢 |
| GitHub Actions, six major versions | Node 24; the inputs used here are the same | every workflow run once | 🟢 |
| Docker build stage bookworm → trixie | nothing: the image is `FROM scratch` with static binaries | both architectures built | 🟢 |

### 8.10 Crash consistency (`tools/crash/`)

**Why.** The Pi will lose power (a fuse, a storm, someone pulling the
plug) and the daemon can die mid-write (the stall guard, the OOM killer,
a `docker kill`). Every file CoSTOS keeps must come back whole: a
damaged counters file would stop the start (on purpose: the yield
statistics never restart from zero without a word), a damaged settings
revision would fall back to an older one, a lost `users.json` would
mean the setup code again.

**The rule** (22 Dec 2026). Every file in the state directory is written
through one function, `costos_config::atomic::write` (or
`write_private` for secrets): a temporary `.<name>.tmp` beside the
target, `fsync`, `rename` over the target, `fsync` of the directory. A
reader sees the old file or the new one; the event log appends lines
and only its rewrite to the newest entries goes through `atomic`.

| Writer | Before | Now | Rating |
|---|---|---|---|
| settings revisions and draft (`costos-config` store) | temp, fsync, rename, dir fsync | the same, via `atomic` | 🟢 |
| counters, latched alarms (`costosd::persist`) | temp, fsync, rename, dir fsync | the same, via `atomic` | 🟢 |
| secrets (`installation::write_secret`, 0600) | temp, fsync, rename, dir fsync | the same, via `atomic::write_private` | 🟢 |
| users (`auth.rs`), API tokens (`tokens.rs`) | temp, fsync, rename, **no directory fsync** | via `atomic` | 🟢 fixed: a power cut right after adding a user or revoking a token could bring the old file back |
| event log rewrite (`events.rs`) | temp, fsync, rename, **no directory fsync** | via `atomic` | 🟢 fixed (the same) |
| request files to `costosd` (`doc.rs`: clock set, …) | temp, fsync, rename, **no directory fsync** | via `atomic` | 🟢 fixed |
| metric buffer at a stop (`buffer.rs`): held samples' text | temp, rename, **no fsync at all** | via `atomic` | 🟢 fixed: a power cut during a stop could leave an empty file under the real name |
| metric buffer at a stop: one file per compressed block, the boot id | **written in place** | via `atomic`; `load` takes only `*.zst` | 🟢 fixed: a stop cut short could leave a cut-off block that fails to unpack |
| event log appends | a line per event, no fsync | unchanged | 🟡 by design: a crash can cut off the last line; the loader skips a line it can't read, and an fsync per pump start isn't worth the card's wear |

**The test.** `tools/crash/crash.py` starts `costosd --sim --speed 600`
on one state directory again and again, keeps the web interface
writing (settings drafts applied as new revisions, API tokens added and
revoked, users added and removed, manual-mode requests) and kills the
daemon with SIGKILL after a random 0.05-2 s. After each kill it checks
offline that every JSON file parses, that every line of
`events.jsonl` but a cut-off last one parses, and that the counters
(heat loss, pump seconds, starts, pump energy) never went back; the next
round's start must serve its page within 5 s and log nothing about a
damaged file. At 600x the counters are saved every second of real
time (`SAVE_EVERY`, 600 control seconds), so many kills land in a save.

| Run | Kills | Writes during the kills | Result | Rating |
|---|---|---|---|---|
| before the fixes (seed 7) | 300 | 7 319 settings revisions, 7 614 token, 7 389 user, 7 372 manual writes | every start clean, no damaged file; the daemon noticed the unclean stop 299 times (once the kill came before its marker) | 🟢 |
| after the fixes (seed 11) | 500 | 13 407 settings revisions, 13 849 token, 13 514 user, 13 494 manual writes | every start clean, no damaged file, the counters never went back (at the end 275 starts, 42.8 pump hours, 54.8 kWh store loss); unclean stop noticed 499 times | 🟢 |

**What it can't show.** A kill -9 is a process crash: what the process
wrote is in the kernel's page cache and survives, so the run before the
fixes passes too. The missing `fsync` calls only matter when the power
goes, which a test in a container can't pull; that half rests on the
review above and on all writers sharing one function with its own unit
tests (a leftover temporary file is truncated, not appended to; secrets
are 0600). Lost on a power cut, by design: up to ten minutes of the
counters (`SAVE_EVERY`), the event log's last line, the per-second
history in memory (VictoriaMetrics holds the long one).

To repeat: `cargo build --release -p costosd`, then
`python3 tools/crash/crash.py --rounds 500`; logs and `summary.json` in
`tools/crash/out/`.

### 8.11 Shadow-mode rehearsal (`tools/rehearsal/`)

**Why.** Shadow mode is the first thing that runs on the real Pi, beside a
real vbus2influx, for weeks. What goes wrong there costs days each time.
So it was rehearsed first (22 Dec 2026): the Docker image, started as the
README says, against a stand-in for vbus2influx.

**The stand-in** (`fakevbus.py`) sends what vbus2influx's own source
sends: the same JSON fields in the same order, a new value every 5 s, the
all-zero placeholder before the first packet, the last value with its old
time when the VBus goes quiet. The values come from the recorded BX days
(8.1).

**Part 1: everything that can go wrong** (`faults.py`, real time, about
20 min). A midday second with the pump running; each fault must show on
S1/S2 with the right name **and** switch the decision to 0 %, and the
values must be back within seconds.

| Case | Shown as | Back after | Rating |
|---|---|---|---|
| CoSTOS started before vbus2influx | ReadError, pump 0 %; web page up | 0.8 s | 🟢 |
| placeholder before the first VBus packet | Stale | 1 s | 🟢 |
| HTTP 500, another program on the port, half the JSON, connection lost in the answer or killed while answering | ReadError | 1 s | 🟢 |
| accepts and never answers; an answer that never ends | ReadError; the control second isn't held up | 1 s | 🟢 |
| 0.6 s per answer (a loaded Pi) | nothing: works | — | 🟢 |
| S1 open (888.8), S2 shorted (−888.8), a value `null`, a field missing | OpenCircuit, ShortCircuit, Missing; the others stay | 1 s | 🟢 |
| VBus cable off (last value stays) | Stale after 60 s | 1 s | 🟢 |
| the same, and the clock is set back an hour | **counted as fresh** until the clock had caught up; now Stale after 60 s by the monotonic clock | 1 s | 🔴 → 🟢 |
| live data from a machine whose clock is an hour ahead | accepted | — | 🟢 |
| vbus2influx stopped | ReadError | 1 s | 🟢 |
| `kill -9` of CoSTOS | Docker restarts it; values after 1 s; up to 10 min of counters lost, as designed (8.10) | 1 s | 🟢 |
| `docker stop` | exit 0 after 1.3 s | — | 🟢 |
| **port 8080 taken** by another service | **no web interface at all**, and the port could only be changed in it; now the first free port from 8081 to 8089, said in the log, and the health check asks there | — | 🔴 → 🟢 |

After every fault the pump waits out its minimum off time (60 s), as it
should. The longest gap between two control seconds through all of it was
1.0 s; the container needs 12–17 MB and 0.2 % of a core.

**Part 2: the seven recorded days** (`days.py`). `costosd` runs shadow mode
in real time only and nothing in it knows it is a test, so its clock is
sped up from outside (`libfaketime`, 40×): a day in 36 min, a request every
second of it. Each day twice: with S1's offset at 0, which must agree with
`costos-replay`'s result (8.1), and with the reference settings (+8 K),
which is what the owner sees.

Share of the day on which CoSTOS and the BX agree on on and off:

| Day | `costos-replay` | Offset 0: agree, speed CoSTOS − BX | +8 K, first run | +8 K, now: agree | … CoSTOS alone on | … speed CoSTOS − BX |
|---|---|---|---|---|---|---|
| 9 July | 99.99 % | 🟢 100.0 %, −0.9 | 🟡 99.4 %, false alarm | 🟢 99.4 % | 8 min | +65.3 |
| 13 July | 99.99 % | 🟢 100.0 %, −2.0 | 🔴 98.0 %, **inhibited itself** | 🟢 99.6 % | 6 min | +63.3 |
| 3 Aug | 99.98 % | 🟢 100.0 %, +3.9 | 🔴 96.7 %, **inhibited itself** | 🟢 89.1 % | 157 min | +70.4 |
| 17 Aug | 99.49 % | 🟢 99.5 %, +11.0 | 🔴 91.0 %, **inhibited itself** | 🟢 91.0 % | 129 min | +28.0 |
| 16 Sept | 99.99 % | 🟢 100.0 %, −0.2 | 🔴 97.3 %, **inhibited itself** | 🟢 94.1 % | 84 min | +55.1 |
| 6 Nov | 100.00 % | 🟢 100.0 %, – | 🟢 100.0 % | 🟢 100.0 % | 0 min | – |
| 14 Nov | 99.97 % | 🟢 100.0 %, −2.3 | 🟡 99.0 %, false alarm | 🟢 99.0 % | 14 min | +53.4 |

Speeds in percentage points while both run. The BX is never on alone any
more. Some days agree *less* than in the first run: there the inhibit
had cut CoSTOS's evening or midday run short.

**What it found.** With the default +8 K CoSTOS starts minutes before the
BX. The function checks judged CoSTOS's *wish*: "running", and nothing
circulated, because the BX's pump was still off. So a **false "no
circulation" on 6 of the 7 days**, a false "flow and return swapped" on
one, and on four days three failures in a row, after which CoSTOS
**inhibited its own pump** and decided "off" until someone acknowledged it:
the end of any comparison, in the first sunny week. The heat counter multiplied
the real S4 − S5 by the flow of a speed nobody ran. Now both follow the pump
that really runs (`CycleState::with_actual`),
and the counter shows the real heat.

The second run still had two false "no circulation" alarms, on the evenings
of 9 and 13 July, the latter ending in an inhibit again. The pump really
ran, but slowly, and the flow lagged about 8 K behind the collector; with
+8 K on top that is more than the check's 10 K. The limit had been proven
on the recording without the offset, so a positive S1 offset is now added
to it (`costos-cycle`, `monitor_with_offset`). The third run is silent, and
a test keeps it so: all recorded days with the reference settings must raise
no alarm (`crates/costos-replay/tests/monitor.rs`, one second instead of 36
minutes a day).

**What to expect**, and not to worry about: with +8 K the two agree on on
and off for 89 to 100 % of a day, the rest is CoSTOS starting earlier and
stopping later; and CoSTOS's *speed* climbs towards 100 % because its wish
changes nothing (section 9, expected differences).

**In CI** (since 22 Dec 2026):

| When | What | Where |
|---|---|---|
| every push to main | the image just built, on a **real ARM machine**, pulled without a login as the Pi does it: start, values, one fault and back, web page, health check, crash and restart, clean stop (`faults.py --quick`). Only then does it get the tag **`latest`**, the one the Pi pulls | `docker.yml`, jobs `arm64` and `latest` |
| Sundays, and by hand | all of part 1 on an Intel and an ARM machine; all of part 2 | `rehearsal.yml` |

Until then no image had the tag `latest`: it was reserved for releases, of
which there are none yet, so the `docker run` of the README would have
found nothing.

The ARM machine has 4 KB memory pages, the Pi 5's standard kernel 16 KB. A
program laid out for 4 KB starts everywhere but there, so `faults.py` reads
the layout from the programs' headers and wants at least 16 KB in an arm64
image. Not covered by any of this: the Pi's own kernel, GPIO and PWM
(bring-up.md).

A recorded day passes when the evaluation script of section 9 finds nothing
to explain in its log, and when CoSTOS without the offset agrees with the BX
for at least 99 % of it.

By hand: build the image (or `docker pull`), then
`sudo python3 tools/rehearsal/faults.py --image ghcr.io/isarrider/costos`;
and `cargo build --release -p costosd -p costos-replay`, the package
`faketime`, `python3 tools/rehearsal/days.py`.

## 9. Migration from the DeltaSol BX Plus

| Phase | What runs | Exit criteria |
|---|---|---|
| **0. Bench** | CoSTOS on the bench with simulated or resistor sensors | All tests green, watchdog and output-default-OFF verified |
| **1. Shadow mode** | RESOL controls the system. CoSTOS takes the **RESOL's sensor values over VBus** (the same data vbus2influx reads) and computes decisions **without outputs connected**. Its own sensors (HAT, DS18B20 in the free sleeves) are added once the hardware exists. | Weeks of data across sunny/cloudy/hot days. Temperature readings match RESOL within tolerance. Decisions match, or every difference is understood. |
| **2. Switchable** | Changeover switch on the pump's PWM line: RESOL or CoSTOS. On CoSTOS days the RESOL pump relay is set to manual ON, so the pump is permanently powered as in the final setup (5.6 option A) and CoSTOS starts and stops it over PWM; RESOL is one switch flip (and the relay back to Auto) away. | Runs through hot periods (store max, collector shutdown actually triggered) without intervention |
| **3. Replacement** | CoSTOS only. RESOL kept as a spare. | — |

Shadow mode starts with the RESOL values over VBus (decided): it tests the
control logic and the software right away, without hardware. CoSTOS doesn't
open the VBus UART itself (only one program can): it polls the latest
values once per second from vbus2influx's JSON endpoint
(`http://localhost:11110/`) through a `vbus2influx` sensor source, so
vbus2influx keeps running unchanged. For this phase CoSTOS runs as a
**Docker container** on the Pi that already runs vbus2influx, without a
HAT (implemented: `costosd --shadow URL`, below). When the HAT later goes onto
that Pi while the BX still runs, the VBus level shifter needs a way to
pin 10 (HAT-development D11). A Pt1000 can't
be connected to two measuring devices at once without affecting both
readings, so CoSTOS's own measurement comes in as extra sensors (the store
has two free ½" sleeves) once the HAT exists.

**Decided (HAT D31, 2 Dec 2026): S2–S10 are DS18B20, fitted next to the
BX's Pt1000s.** So from the HAT on, CoSTOS reads its **own** sensors in
shadow mode, beside the BX's values over VBus: weeks of side-by-side
readings that also calibrate the offsets (10.2, SW4). Only S1 (the single
roof sensor, Pt1000) can't be shared: it moves to CoSTOS with the switch.
In phase 2 the changeover switch therefore carries **the pump's PWM line
and the S1 cable**; everything else stays connected to both controllers,
so falling back to the BX is one switch, not rewiring seven sensors.

**Implemented (M4):** `costosd --hat --shadow URL` is phase 1 with the
HAT: S2–S10 from CoSTOS's own DS18B20s, S1 and the BX's decision over
VBus (the S1 cable is on the BX until the switch), the pump not driven and
the HAT's watchdog holding its output off. Phase 2 is `costosd` with no
option (the HAT is the default) and the switch on CoSTOS. The steps from a new board to both:
[bring-up.md](bring-up.md).

#### Development pause: shadow mode comes first

**Decided by the owner on 22 Dec 2026:** no new features for now; the next
step is shadow mode on the Pi.

**Why.** Everything that can be tested without the real system has been:
simulation, the recorded days, every fault of vbus2influx, the image on an
ARM machine (8.11). What is unknown now is how CoSTOS does beside the real
BX for weeks, and more code doesn't answer that. A program that stands
still is also easier to judge: a new image restarts the comparison and
raises the question which version a difference came from.

| Step | State on 22 Dec 2026 |
|---|---|
| Start CoSTOS on the Pi with `--shadow` (below; no HAT needed) | 🟡 next, by the owner |
| Look at the log after a few days, then evaluate it (`tools/shadow/evaluate.py`, below) | 🟡 after the start |
| 🟢 "Phase 1 is done": at least 14 complete days, 5 sunny and 3 mixed ones among them | 🟡 open; takes longer in winter |

| Meanwhile | |
|---|---|
| Fixes for what shadow mode shows, with a test each | 🟢 yes |
| Security updates of dependencies; corrections of the documentation | 🟢 yes |
| The hardware: ordering the board and the DS18B20s, their documentation and bench test (10.2 H3, H5) | 🟢 yes, independent of the pause |
| Settings (e.g. S1's offset) | 🟡 one at a time, with a note in the revision, so the log stays readable |
| New features, rewrites, version updates without a reason | 🔴 not until the pause ends |

Only update the image on the Pi for a fix that matters there, and save the
log first (below). **The pause ends** when the owner says so, at the latest
with the verdict of phase 1.

#### Running shadow mode

```sh
docker volume create costos   # once
docker run -d --name costos --restart unless-stopped --network host \
  -v costos:/data \
  ghcr.io/isarrider/costos --shadow http://localhost:11110/
docker logs -f costos
# then http://<pi>:8080/: Settings -> Installation for VictoriaMetrics
```

`--restart unless-stopped` is required, not a convenience: it starts
CoSTOS again after a reboot or power cut, and after the stall guard ends
a hung daemon (bring-up 6.4). Without it a dead CoSTOS means a stopped
pump, safe but without yield, until someone notices.

The image's entry point is `costosd --state-dir /data`; everything else
comes after the image name: nothing after the changeover (the HAT),
`--hat --shadow URL` before it with the HAT fitted, and `--shadow URL`
alone (as above) with no HAT yet, every sensor from the BX. Shadow mode
takes vbus2influx's endpoint. `--network host` lets the container reach
vbus2influx on `localhost`; otherwise give its address, e.g.
`--shadow http://192.168.1.20:11110/`, or its container name on a shared
Docker network. Without arguments the image runs the HAT; a simulated
run is `--sim` (e.g. `--sim --days 2`).

**After a "no circulation" inhibit** (the pump stays off across restarts
until acknowledged): fix the cause, then acknowledge it on the web
interface (the overview's banner links to Settings → Alarms; W3). The
running daemon clears it at its next second, no restart.

**`/data` must be mounted**: the named volume `costos` (`docker volume
create costos` once, then `-v costos:/data`; on DietPi it lies in
`/mnt/dietpi_userdata/docker-data/volumes/costos/_data`) or a host
directory (`-v /some/dir:/data`). It holds the settings
revisions, the counters and the latched alarms. The image declares no `VOLUME` on purpose, so
Docker never puts the state into an anonymous volume that is lost on the
next `docker rm`.

What `costosd` does in shadow mode (`crates/costosd/src/vbus.rs`,
`shadow.rs`):

| Step | Detail |
|---|---|
| Read | Once per second `GET` on the endpoint (0.8 s timeout); vbus2influx itself has a new value about every 5 s. `temperature_01`..`05` are S1–S5 (`--vbus-sensors` to change); `temperature_06`..`08` are S6–S8 of the heating circuit, shown in the web interface only, never used by the control (`--vbus-extra`, 0 = none) |
| Faults | Endpoint down or not JSON → read error; `time` older than 60 s (`--vbus-stale`), or unchanged for that long → stale; vbus2influx's all-zero placeholder before its first VBus packet → stale; RESOL 888.8 / −888.8 → open / short. Every fault acts like a broken sensor: no value, pump off where it matters |
| Decide | The same `costos_cycle::step` as everywhere; nothing is switched |
| Compare | Each second: both off, both on, CoSTOS only, BX only, or no BX data (`relay_01`, `PWM_0_10V_A`). A difference is logged when it starts, with CoSTOS's reason (ΔT and status, store maximum, speed, anti-seize, supervisor, inhibit), and when it ends, with its length. Each status line has the day's agreement in %, the minutes per difference and the mean speed difference while both run; at midnight UTC the day's totals |
| Function checks, heat | Judged by the pump that really runs, the BX's relay and PWM (`CycleState::with_actual`), since 22 Dec 2026: the temperatures answer to that pump, not to CoSTOS's wish. Before, CoSTOS raised a false "no circulation" on 6 of 7 recorded days and inhibited itself on four (8.11) |
| Counters | `counters-shadow.json`: heat, pump hours and starts of the real loop (the BX's pump), kept apart from the counters of CoSTOS's own runs. What CoSTOS would have done differently is the comparison's job |

**Expected differences**, so they aren't mistaken for errors:

| Difference | Why | Rating |
|---|---|---|
| CoSTOS starts earlier and stops later | The reference settings correct S1 by +8 K (8.4); the BX decides on the uncorrected reading. To compare the logic like for like, set S1's offset to 0 on Settings → Sensors, review and apply with a note such as "shadow: no S1 offset" (used from the next second) | 🟢 understood |
| CoSTOS runs 10 s around 12:00 on days without a solar run, and 60 s at its first start | Anti-seize run and weekly purge; the BX has its blocking protection off since 16 Sep (8.1) | 🟢 understood |
| **CoSTOS's speed climbs far above the BX's, often to 100 %** (on the recorded days +53 to +70 points on average) | Nobody listens: CoSTOS asks for more flow to bring ΔT down to 10 K, the pump keeps the BX's speed, ΔT stays, and the controller's integral part winds up. The +8 K on S1 makes it certain, as CoSTOS then sees 18–20 K where the BX holds 10–12 K. With S1's offset at 0 the difference is −2 to +4 points (8.11). So in shadow mode compare **on and off**, not the speed; the direction (CoSTOS would run faster) is real, the size isn't | 🟢 understood |
| A 5 s difference at about 14:58 on some days, the pump running | The BX switches its relay off for 4–6 s at 12:00 on its own clock while the pump runs, on about 4 days in 10 (since 23 Sep 2026; 8.1, SW3); CoSTOS doesn't copy it | 🟢 understood |
| The BX stops 4–9 min into a late-morning run while CoSTOS runs on | The BX's early stop with the loop still warm (8.1, SW3): no rule on S1, S2, S4, S5 reproduces it without stopping wrongly elsewhere; CoSTOS's own rule keeps the heat that S4 − S5 shows arriving | 🟢 understood, not copied |

**Evaluating it** (`tools/shadow/evaluate.py`, 22 Dec 2026). The script
reads the log and says whether phase 1's criterion is met. It needs only
Python 3, on the Pi or elsewhere:

```sh
docker logs -t costos > costos-1.log 2>&1      # -t: with dates
python3 tools/shadow/evaluate.py costos-1.log  # several logs: in order
```

**Save the log before every `docker rm`** (an update to a new image): it
goes with the container. After a fix, judge only what came after it
(`docker logs -t --since 2027-01-15 costos`): old alarms stay in the log.

Every difference is sorted by its length and by what CoSTOS's control was
doing when it started:

| Rating | Kinds |
|---|---|
| 🟢 understood | seconds apart; the BX's 5 s relay pause; anti-seize run and purge; CoSTOS earlier (up to 3 h); CoSTOS longer (up to 4 h); its minimum off time |
| 🟡 look at it | earlier or longer than that; a start in the dark (20–04 UTC); a missing sensor value; the store maximum; the BX on and CoSTOS off for 1–5 min; a sensor fault over 5 min; an unclean stop |
| 🔴 explain it first | CoSTOS inhibited; an emergency stop; the BX on and CoSTOS off for over 5 min; any alarm of the function checks; a crash; a line the script doesn't know |

"Weeks of data" is counted as at least **14 complete days** (23 h watched),
among them **5 sunny** (BX pump on for 4 h or more) and **3 mixed** ones (20
min to 4 h). In December that takes longer than two weeks. The verdict is 🔴
as long as one 🔴 is left, 🟡 for anything to look at or too few days, and
🟢 when phase 1 is done. Hot days are only counted: running at the store's
limit is phase 2's job. The script says nothing about the speed (above) or
the hardware. The limits are at the top of the file.

Checked with the rehearsal's logs (8.11): every day on which CoSTOS had
raised a false alarm gets 🔴, every day since the fixes none.

**If the BX Plus fails before CoSTOS is ready:** with the Wilo PWM2 profile
a missing PWM signal means *stop*, so the pump stands still and the
heat-pipe collector goes into stagnation. That costs solar yield but
doesn't damage anything short term. The way back is the RevB HAT (not
ordered yet, 10.2 H3) with the DS18B20s (H5): the software for it is done; the bench
test (bring-up.md) comes before it drives the pump. The quicker route
once planned, a Pi with MAX31865 breakout boards and an optocoupler
module, is **no longer supported by the software**: `costos-hal` reads
only the HAT's S1 front end and 1-Wire (D31). Until the board exists, a
replacement controller (any ΔT controller with a PWM output) is the
fallback.

---

## 10. Milestones

1. `costos-core` + `costos-safety` with ΔT control, speed control, store max
   and collector emergency shutdown. Tests and a replay tool for vbus2influx
   data. *Done so far:* basic types, ΔT control with the flow/return
   switch-off, speed control, anti-seize run and full-speed purge, start profiles, safety supervisor,
   replay tool with seven recorded days, store maximum. *All functions of
   milestone 1 exist*; they are wired into one control cycle for the
   simulation tests (milestone 2) and later the daemon (milestone 4).
2. `costos-sim` and simulation tests in CI. *Done*: the control cycle
   (`costos-core::solar`), the plant model, fault injection and fifteen
   closed-loop scenarios (8.3), plus the plausibility checks
   (`costos-core::monitor`) run in them.
3. HAL + Linux backend: GPIO outputs, PWM, watchdog, the S1 front end
   and 1-Wire (onewire edition only, D31). *Done in software* (M4):
   `costos-hal`, `costosd` on the HAT, the bring-up tool; open: the bench
   test on the real board (docs/bring-up.md).
4. `costosd` + `costos-config`: scheduler, systemd, config store with
   revisions, JSON API, VictoriaMetrics push with buffering. *Done*:
   `costos-cycle` (one control second, shared with the simulation),
   `costos-config` (settings document, validation, revision store, draft
   and diff), `costosd` on the HAT, the simulator and in shadow mode,
   with persisted counters and alarms, live settings (M1), the buffered
   push (M3), the Docker image, systemd (6.3, 6.6).
5. Web interface: overview, setup wizard, all settings pages, users/login,
   manual mode. *Done* except the setup wizard (7).
6. Shadow mode on the real system. ***Next***: ready (`--shadow`, 9),
   waits for the owner to start it on the Pi. New features are paused
   until then and while it runs (9, "Development pause").
7. Heat quantity, optional functions (cooling, tube collector, frost).
   *Heat quantity done* (6.2); collector cooling and recooling decided
   against for the reference installation (6.2); tube collector function
   and frost protection not built (not needed here).
8. Switch over.
9. Optional: e-mail notifications (6.7, off by default). *Done* (14 Dec
   2026), ahead of the switch-over, so they work in shadow mode already.
10. Optional: MQTT + Home Assistant discovery (off by default; built, 6.8).

### 10.1 Expected size

An estimate made before any code existed (November 2026), from the scope
in this document and experience with similar Rust projects; take it as
±30 %. Lines of Rust without blank lines;
vendored htmx, CI configuration and `Cargo.toml` files are not
counted. 🟢 small, 🟡 medium, 🔴 large. **The real numbers** (15 Dec
2026) follow the table.

| Crate / part | What's in it | Code (lines) | Tests (lines) |
|---|---|---|---|
| `costos-web` | All pages (7.1): overview with server-rendered SVG system and store drawing, history (charts), manual mode, events, settings, the setup wizard, backup with diff, diagnostics; forms built from the config definitions; login (Argon2, sessions, CSRF, rate limit, tokens); SSE; JSON API with OpenAPI | 🔴 7,000–10,000 | 1,000–2,000 |
| `costos-core` | The control functions and function checks (6.2), plausibility and smoothing, the rule types of 6.1 (finite `f32`, `Option`, `u64` counters) | 🟡 3,500–5,000 | 🔴 3,000–5,000 (property tests, 10-year runs, the edge cases of 6.1 rule 13) |
| `costos-hal` | *Built* (M4): line traits, Linux (gpio-cdev with kernel edge timestamps, sysfs PWM, w1 with bulk conversion), a simulated HAT, the S1 reader (reference schedule, calibration), the 1-Wire reader (fault rules), pump + readback check, the 20 Hz heartbeat and the watchdog self-test. Not needed after D31: spidev, DS2482, MAX31865, LTC2983 | 🟢 ≈ 1,950 (built) | ≈ 550 |
| `costos-bringup` | *Built*: bench tests s1, onewire, watchdog, pwm, relay, with verdicts, also on the simulated HAT | 🟢 ≈ 570 (built) | ≈ 110 |
| `costos-config` | Schema with names, units, ranges and help texts, cross-field validation, version migrations, revision store with diff and rollback | 🟡 2,500–4,000 | 1,000–2,000 |
| `costosd` | Scheduler and tasks, VictoriaMetrics push with disk buffer (6.5), persistence, systemd, logging, recovery command, MQTT with Home Assistant discovery, e-mail (6.7) | 🟡 3,000–4,500 | 800–1,200 |
| `costos-sim` | Thermal model of collector, pipes and store; weather days; fault injection | 🟢 1,000–2,000 | 300–600 |
| `costos-safety` | Supervisor (4.2): emergency shutdown, absolute limits, stale data; can only reduce outputs | 🟢 600–1,000 | 800–1,200 |
| Replay tool | vbus2influx history through the core, list of differing decisions | 🟢 500–1,000 | 200–400 |
| CSS and JS glue | One stylesheet, the chart code | 🟢 700–1,200 | — |
| **Total** | | **≈ 22,000–33,000** | **≈ 8,000–14,000** |

So roughly **30,000–47,000 lines including tests**. By milestone, code
without tests, as a running total:

| Milestone | Adds | Running total |
|---|---|---|
| 1. Core + safety + replay tool | ≈ 5,000 | ≈ 5,000 |
| 2. Simulation | ≈ 1,500 | ≈ 6,500 |
| 3. HAL + Linux drivers, bench | ≈ 4,000 | ≈ 10,500 |
| 4. Daemon + config + VictoriaMetrics | ≈ 6,000 | ≈ 16,500 |
| 5. Web interface | ≈ 8,500 | ≈ 25,000 |
| 6–8. Shadow mode, optional functions, switch-over | ≈ 2,000 (mostly in the core) | ≈ 27,000 |
| 9–10. E-mail, MQTT (both built) | ≈ 1,500 | ≈ 28,500 |

What drives the size:

- **The web interface is about a third of the code.** That is the price
  of "everything is configured in the browser, nobody edits a file"
  (section 7). A read-only overview with a config file would bring
  milestones 1–4 to about 15,000 lines, but goes against that principle.
- **Core and safety are small but carry the most tests**, on purpose:
  they decide what the pumps do.

**Real numbers, 15 December 2026** (non-blank lines of Rust; "tests" are
the `#[cfg(test)]` modules, `tests/` and `examples/`):

| Crate | Estimate (code) | Code | Tests | Rating |
|---|---|---|---|---|
| `costos-web` | 7,000–10,000 | 8,981 | 2,879 | 🟢 within, without manual mode and the wizard |
| `costosd` | 3,000–4,500 | 6,072 | 2,772 | 🔴 above: three backends, shadow comparison, the clock hold, mail, the stall guard |
| `costos-core` | 3,500–5,000 | 2,810 | 1,650 | 🟢 below |
| `costos-hal` | (≈ 1,950 when built) | 2,545 | 989 | 🟡 grew with the 1-Wire scan and clone check |
| `costos-config` | 2,500–4,000 | 1,774 | 585 | 🟢 below: no schema or migrations yet |
| `costos-sim` | 1,000–2,000 | 824 | 722 | 🟢 |
| `costos-bringup` | (≈ 570 when built) | 792 | 167 | 🟢 |
| `costos-pt1000` | — | 636 | 561 | 🟢 not in the estimate (D28) |
| `costos-replay` | 500–1,000 | 565 | 138 | 🟢 |
| `costos-cycle` | — | 385 | 179 | 🟢 |
| `costos-safety` | 600–1,000 | 325 | 202 | 🟢 below |
| CSS and JS | 700–1,200 | 975 | — | 🟢 |
| **Total** | **≈ 22,000–33,000** | **≈ 26,700** | **≈ 10,800** | 🟢 |

So far **about 37,500 lines including tests**, inside the estimate's
range, and milestones 5 to 9 are mostly behind it. As predicted, the
web interface is about a third of the code. Counted per file as
non-blank lines, split at the file's first `#[cfg(test)]` (`tokei`
gives slightly different numbers: it counts comments separately).

---

### 10.2 Open work

Everything that is known to be still to do, so nothing gets lost between
sessions. 🔴 blocks other work, 🟡 needed, 🟢 nice to have. Item
numbers: **H** hardware, **SW** software, **M** milestone work. "S" with a
number always means a **sensor** (S1–S10, installation.md); the software
items were called S1–S14 until 2 Dec 2026 and were renamed SW1–SW14 so
the two don't collide (older commit messages still use the old names).

**Paused since 22 Dec 2026** for shadow mode (9, "Development pause"):
of this list only the hardware items (H) go on.

| # | Topic | What is open | Depends on | Effort | Rating |
|---|---|---|---|---|---|
| H1 | ~~Pt1000 front end from basic parts~~ | **Superseded (D28–D31)**: the reference installation keeps only S1 as a Pt1000 (D31), and the RevB board measures it with Gemini's ramp-and-comparator front end (one series transistor per path, D28; TVS footprints unpopulated, D29; three 0.1 % references 1.0 / 1.5 / 2.0 kΩ, D30, D27), decoded by `costos-pt1000` (SW13) and read by `costos-hal` (M4). The 8-channel divider design (74HC4051 + ADS1115) is not built; the all-Pt1000 PT edition is not pursued for now, so the LTC2983 mentions (4.2, 6.1, 10.1, 11) stay as that edition's history | — | — | 🟢 |
| H2 | ~~The 1-Wire edition's single Pt1000 input~~ | **Done by RevB**: the ramp front end replaces the MAX31865 (HAT-1wire 4.3) | — | — | 🟢 |
| H3 | Real prices of the RevB board | From the JLCPCB quote when the board is ordered (`hardware/hat/onewire/order/`, checked 23 Dec 2026, HAT-development 4.2), into HAT-development 4 | the order | small | 🟡 |
| H4 | ~~Re-review of the HAT pull request #2~~ | **Obsolete**: PR #2 was closed without merging; the board came as upload branches instead, the newest (`CoSTOS_Hats_2026_12_23___002`) checked and ready to order (H3, HAT-development 4.2). Merged into `hardware/hat/` on 23 Dec 2026. Left: delete the upload branches (owner) | — | — | 🟢 |
| H5 | Sensors S2–S10 as DS18B20 for the switch to CoSTOS (HAT D31; installation.md) | **Onewire edition only** (all_pt1000 dropped for the reference installation, D31). S1 stays Pt1000 on the roof cable. Buy: genuine DS18B20 (Analog Devices) at least for S2–S5, **silicone-cable probes for S4/S5** (S4 reached 102 °C; PVC is good to about 100 °C), clamp-on or sleeve probes for the rest; ≈ €35–50. Fit them next to the BX's Pt1000s (store sleeves, pipes) during shadow mode, 3-wire, on two buses: 1W-A S2–S5 (control), 1W-B S6–S10 (measurement only), each through a junction box near the store (HAT-development 4.3); calibrate each once (ice water, near boiling); `costos-bringup onewire` lists the ROM IDs, which are assigned on Settings → Sensors (bring-up 3.5), and flags recognisable clones (`costos_hal::ds18b20`; most marketplace probes are clones). Spares: 2–3 genuine probes (one with silicone cable) and one Pt1000 for S1 | the HAT | small, ≈ €35–50 + an afternoon | 🟡 |
| SW1 | ~~Speed control (PI)~~ | **Done**: `costos-core::speed`, PI (default) or BX-like steps, setpoint 10 K, minimum 30 %, start profiles; replay runs it and reports speeds | — | — | 🟢 |
| SW2 | ~~Store maximum~~ | **Done**: `costos-core::store_max`, 60 °C / 2 K by default. The reference installation's BX value is still to be read off (section 11) | — | — | 🟢 |
| SW3 | ~~The 14 early BX stops (8.1)~~ | **Done** (2026-12-14, `tools/vbus/sw3_early_stops.py`): 14 of them are a 5 s relay pause at 12:00 BX time on some days since 23 Sep, not stops; 2 are the same rule at the threshold; 8 late-morning stops fit no rule that doesn't stop wrongly elsewhere (H1, H4 tested on all 147 days). CoSTOS keeps its rule (8.1); both kinds are listed as expected shadow differences (9) | — | — | 🟢 |
| SW4 | ~~Offset calibration per sensor~~ | **Done** (with a gain since SW11): one offset per sensor in `costos-cycle`, applied before control **and** supervisor (scenario in 8.3), set in the settings document (at most ±20 K); the reference installation has S1 +8 K. Open only: offsets for the other sensors from the recorded BX readings once the DS18B20s measure beside them in HAT + shadow (H5) | H5 | small | 🟢 |
| SW5 | ~~Start profiles and the purge~~ | **Done**: kick, ramp and soft kick (`start_profile`); anti-seize and purge follow the profile. The normal start uses it with the speed control (SW1) | — | — | 🟢 |
| SW6 | ~~Export the BX PWM A series~~ | **Done**: PWM A is the eighth column of the replay days, and the findings are in 8.1. The speed is compared once SW1 exists | — | — | 🟢 |
| SW7 | Best ΔTset for the yield | **Done** (8.2): ΔTset default **10 K**, minimum speed **30 %**, ΔTon/ΔToff 5 / 2 K; the coil is no bottleneck; incidence angle +3.8 %; trees about 30° high to the south fitted to the recorded hours, realistic year about **1900 kWh**. Open: the rest of the November gap (frost, fog, collector start), spring check next year | spring data | small | 🟢 |
| SW8 | ~~"Flow/return swapped" check~~ | **Done** (2026-12-14): `costos-core::monitor`, 10 min of running, S1 − S2 ≥ 5 K, S4 ≥ 1 K below S5 for 5 min; never on the 147 recorded days, on the first sunny day with the sensors exchanged; a simulation scenario (8.3). The no-circulation check is now independent of which of S4/S5 is which (6.2) | — | — | 🟢 |
| SW9 | ~~Recalibrate the flow table~~ | **Done** (8.4): 0.45 × the first table, from the store balance on 67 summer days; heat counter, `costos-sim` and the yield model use it | — | — | 🟢 |
| SW10 | ~~Recalibrate the yield model and rerun 8.2~~ | **Done** (2026-12-14): `yield_sim.py` with `costos-sim`'s calibration (`check`, `sw10`), checked against July–November 2026 (totals fit once 2026's 21–41 % extra sunshine is taken into account), all sweeps rerun, charts redrawn (8.2). The optimum moved as expected but stays flat: 6–8 K at 40–50 % gains about 7 kWh of electricity a year. Defaults unchanged for shadow mode; 8 K / 40 % recommended after the changeover | — | — | 🟢 |
| W9 | ~~Manual mode~~ | **Done** (2026-12-21, 7.1): the pump off/on/% for 1 min … 12 h, in front of the supervisor, ends by itself, not saved. Open: other outputs (when there are any), over the API / MQTT (deliberately not yet) | — | — | 🟢 |
| W8 | ~~Diagnostics page~~ | **Done** (2026-12-21, 7.1): Settings → Diagnostics, as text and JSON too. Open: an update check (deliberately not: no calls home) | — | — | 🟢 |
| W7 | ~~MQTT with Home Assistant discovery~~ | **Done** (2026-12-21, 6.8): off until switched on in the settings, read only, last will, discovery with one device, test button, password in its own file. TLS with a checked certificate since 2026-12-22. Open: commands | — | — | 🟢 |
| D1 | ~~`AGENTS.md` / `GEMINI.md`~~ | **Done**: both point AI tools to CONTRIBUTING.md | — | — | 🟢 |
| W1 | ~~Users and login~~ | **Done** (2026-12-08): 7.5 "Implemented" | — | — | 🟢 |
| W2 | ~~Installation settings in the web interface~~ | **Done** (2026-12-13): the settings' `installation` section (web address, history days, metrics with the token in a secrets file, PWM frequency, the 1-Wire probes keyed by ROM ID with their offsets; `costos-config/src/installation.rs`), `costosd` running on it and restarting itself (exit 75) for a change it can only read at a start, the pages Installation (with the PWM note and guide), Sensors (found probes, values, clone chips, the Petrich box, assign, forget, add by ROM ID, S1's offset) and Review (6.3, 7, 7.3), the 1-Wire reader's scan and clone checks, the light / dark / auto switch on every page, `costos-bringup health` at the settings' web address. Tested over HTTP and end to end with the simulator and the simulated HAT. Not built from W2's list: the mockup's draft bar (the settings home says when a draft waits) | — | — | 🟢 |
| W5 | ~~Settings → System: the control settings on the web interface~~ | **Done** (2026-12-14): one page for ΔT, store maximum, speed, anti-seize, safety, monitor, heat and the store volume (7.4 slice 5c), each field with its unit, range, reference value and a short explanation, saving into the same draft and review as W2. The store's shape: W6 | — | — | 🟢 |
| W6 | ~~The store's shape in the settings~~ | **Done** (2026-12-14): `store` holds height, diameter, the solar coil's connections, an optional heating coil and the S2/S3 heights (settings format 3), on Settings → System → Store, checked and applied live; the overview's store, its coils, sensors and volume label are drawn from it, the heating circuit only with a second coil (7.4). Open, only for an installation that differs more: the store-water connections, a third coil, the fresh-water coil, which sensor sits where beyond S2/S3 (7.1 "hydraulic layout") | — | — | 🟢 |
| W3 | ~~Actions in the web interface~~ | **Done** (2026-12-13): Settings → Alarms acknowledges latched alarms and the inhibit (a request file in the state directory, taken by `costosd` at its next second; the overview's banners link there), Settings → Clock confirms a clock set by hand (the `clock-set` file; the device's time beside the browser's, offered only while samples wait), Settings → Revisions lists every revision, shows what each changed and restores one through the draft and review (note "restore revision N" filled in) | — | — | 🟢 |
| W4 | ~~Remove the production options~~ | **Done** (2026-12-14): `--metrics*`, `--no-clock-wait`, `--history`, `--web`, `--onewire`, `--pwm-hz`, `--acknowledge-alarms` and the settings commands are gone; the HAT is the default (`--hat` only says "beside the HAT" with `--shadow`); the simulator needs `--sim`; the bring-up flags stay (section 1). The web address is required, with a fallback to `0.0.0.0:8080` when it can't be opened. The `docker run` keeps only the volume, `--privileged`, `--network host`, `TZ` (dropped on 22 Dec 2026: CoSTOS works in UTC, 6.3), `--stop-timeout` and **`--restart unless-stopped`** (required: it starts CoSTOS after a reboot or power cut and restarts it after the stall guard, bring-up 6.4) | — | — | 🟢 |
| M1 | ~~Live settings in `costosd`~~ | **Done** (2026-12-08): a new revision takes effect at the next cycle boundary without a restart, logged with its field-by-field diff; draft → review → apply, author and based-on revision in every revision, stale changes refused (7.3); the commands of 6.3 "Settings by hand" until the web interface. Tested with a running daemon changed by a second process. The web pages for the installation and the sensors: W2 (done); for the control settings: W5 (done). Installation changes restart costosd, which switches the outputs off meanwhile (W2) | — | — | 🟢 |
| M2 | ~~Persist the latched alarms~~ | **Done**: `alarms.json` beside the counters, written when the latched state changes, restored at the start (the inhibit holds from the first second), cleared by an acknowledgement (Settings → Alarms, or the file `acknowledge-alarms`; 6.3). Tested: an inhibited pump stays off a whole sunny simulated day after a restart. Acknowledging from the web interface: W3 (done) | — | — | 🟢 |
| M3 | ~~Runtime around the loop~~ | **Done**: SIGTERM saves the counters, Docker image (6.3), metrics push with a buffer (1 h uncompressed, then the time stamp once and zstd, 176×, 512 MB by default; VictoriaMetrics ≥ v1.114.0), saved across a restart, samples held (stamped from the boot, no time limit) until the kernel reports the clock synchronized or `clock-set` confirms a hand-set clock, then shifted to real time, web banners for an unsynchronized clock and a day without VictoriaMetrics (6.5); log priorities for the journal; systemd unit with notify and watchdog, sandboxed (6.6, bring-up 5); 1-Wire without bulk conversion slower but not faulty. Decided against: a continuous disk spill, `tracing`, release binaries and a `.deb` (22 Dec 2026: the Docker image is what runs) | — | small | 🟢 |
| M4 | ~~Hardware backend~~ | **Done in software**: `costos-hal` (Linux and simulated HAT, S1 and 1-Wire readers, pump with readback check, heartbeat only while cycles succeed, watchdog self-test at every start and every night (2026-12-10), a stall guard that exits a hung daemon outside systemd so Docker restarts it), `costosd --hat` (with `--shadow`: own S2–S10, the BX's S1 and decision, pump not driven), `costos-bringup` (docs/bring-up.md). Open: the bench test on the real RevB board, and the S1 offset after the changeover (bring-up 4.2) | the board | bench: 1 afternoon | 🟢 |
| SW11 | ~~Two-point calibration of the 1-Wire probes~~ | **Done** (2026-12-22): a gain beside each probe's offset (`installation.onewire.<rom>.gain`, 0.9–1.1; settings format 8), applied before the offset in `costos-cycle` (S2–S5) and `costosd` (S6–S10). **Settings → Sensors → Calibrate** (`costos-web/src/calibrate.rs`) guides through it: every probe in one bath, the reference temperature typed in, "take the low point", the hot bath, "take the high point", save as a draft. A point is the mean of the probe's last minute, taken only if all ticked probes were steady (within 0.32 K) and within 15 K of the bath; one bath gives an offset, two at least 30 K apart a gain and an offset. S1 needs none: the HAT measures its Pt1000 against its own reference resistors. To do once the DS18B20s are here (H5; bring-up 3.2) | H5 for the doing | — | 🟢 |
| SW12 | Night check of S4 against S5 | S4 reads 0.4–1.0 K above S5 at night in the BX recording, more in summer than in November (8.1). Find out how much of it is real (heat from the store reaching the flow pipe) before an automatic night zeroing of the pair is considered; with the DS18B20s, compare after their calibration | H5 | small | 🟢 |
| SW13 | ~~Pt1000 ramp decoder~~ | **Done**: `costos-pt1000` (edges → duty → exact ramp model → °C, two or three references, faults mapped), checked against Gemini's ngspice netlist; jitter table in 5.1. The GPIO edges (gpio-cdev v2, kernel timestamps), the round schedule (references 1.0/1.5/2.0 kΩ interleaved with sensor windows, 30 ms settle, 350 ms window) and the averaging (A + D4, 5.1) are in `costos-hal` (M4). Open: the bench test (`costos-bringup s1`, bring-up 3.4) | the RevB board | — | 🟢 |
| SW14 | ~~Sensors S9 and S10 in the software~~ | **Done**: five measured-only slots S6–S10 everywhere (snapshot, web view, metrics `costos_temperature_09` / `_10`, the history's sample and codec with 10 temperatures, the history page's second chart "heating and fresh water", the diagram with cold and hot water at the store top); `--vbus-extra` takes 3–5 numbers; in HAT + shadow the BX's open inputs 9/10 are dropped from the passthrough. **Draw detection** (`costosd` `draw`): start when S10 rises or S9 falls 1 K within 10 s, end when a pipe moves 1 K back; metrics `costos_hot_water_draw`, `_draws_today`, `_draw_minutes_today`, a log line per draw, a row in the counters card. Open: tune the thresholds with the first weeks of real data, and let the flow recheck (8.4, `tools/flow/flow_recheck.py`) use the draw times instead of the hourly estimate | H5 (data) | small | 🟢 |

## 11. Open questions

- **BX ΔTsoll** (Solar → Grundeinstellung): the owner will read it off.
  The simulation matches the recording best with a BX setpoint of about
  12–14 K rather than 10 K (8.4); the value checks the flow table and
  the shadow speed comparison (SW10 was done without it).
- Settled: the solar pipe is **25 m one way**, stainless corrugated, inner
  diameter 15 mm, outer 21 mm (owner). The flow was recalibrated from the
  store's energy balance instead (8.4).
- Settled: the BX store maximum is set to **95 °C** (owner), which is why
  the recording reached 81.6 °C at S2 without a stop. CoSTOS allows at
  most 90 °C (`store_max`): 95 °C is the store's own rating and the
  supervisor's emergency limit, so a store maximum there would never act
  before the emergency stop. For the reference installation CoSTOS uses
  **90 °C**; in the 147 recorded days the store never got above 83 °C, so
  in practice it behaves like the BX.
- Settled: the BX Plus switch-off rule is its flow and return sensor option
  (Solar / Expert, S4 and S5 enabled, ΔTon 5 K, ΔToff 2 K), see 8.1.
- **Installation details**: the remaining open points in
  [installation.md](installation.md#open-points).
- Settled: custom HAT ([HAT.md](HAT.md)); 1-Wire via kernel `w1-gpio` on
  two buses (HAT D4); a PT edition of the HAT with 8 Pt1000 inputs on an
  LTC2983 plus one 1-Wire bus, for installations that keep their sensors
  (HAT D12, D13). The reference installation uses the **1-Wire edition**
  (HAT D31): S1 stays a Pt1000 on the roof cable, measured by the RevB
  ramp front end, and S2–S10 become DS18B20 on two buses (H5). The PT
  edition stays documented as an alternative but is not pursued for now
  (H1).
- Settled: the platform stays the Raspberry Pi (HAT D14). An ESP32-P4
  port on the Waveshare ESP32-P4-WIFI6-DEV-KIT, which has the Pi form
  factor, was checked and is documented as a possible later option
  ([HAT-development 7](HAT-development.md#7-considered-waveshare-esp32-p4-wifi6-dev-kit)).

## 12. Related projects

### DiSoCon2 (carletz/DiSoCon)

An open-hardware ESP32-S3 differential solar controller with ESPHome
firmware: a 4-layer control board (ESP32-S3, W5500 Ethernet, ATmega32U4 +
ADS1115 for 4 Pt1000 inputs, RS-485) and a 2-layer 230 V power board
(HLK-PM01 supply, two triacs for pumps, two relays for 3-way valves),
LCD and buttons, in a 3D-printed DIN-rail case. About €40 in parts per
controller.

From its repository (EasyEDA files for JLCPCB): a **control board**,
86 × 100 mm, 4 layers, and a **power board**, 100 × 100 mm, 2 layers.
Bare PCBs come to roughly €3–5 per controller when ordering 5 sets, plus
shipping (estimate from JLCPCB's usual pricing; the repo states no prices).
The parts lists' "JLCPCB Price" column is unrealistically low; estimated
from LCSC: control board ≈ $24 (ESP32-S3 module, W5500 + RJ45,
ATmega32U4, ADS1115, MCP6004, RS-485, terminals, USB-C, buttons), power
board ≈ $14 (HLK-PM01, 2 × BTA41 + MOC3021, 2 relays, filter, varistor,
fuses), so ≈ €40 plus display and case. It has no PWM output for a
high-efficiency pump.

It is licensed **CC BY-NC-SA 4.0**, so nothing from it is copied into
CoSTOS (MIT). What we take from it as ideas:

- **Wired Ethernet with a W5500 and an RJ45 jack on the board** works
  for a controller in a boiler room. Any microcontroller version of
  CoSTOS should have wired Ethernet, not only Wi-Fi. The most likely
  candidate is the ESP32-P4, which has a built-in Ethernet MAC. For now
  CoSTOS stays on the Pi (HAT D14, pin check in [HAT-development 7](HAT-development.md#7-considered-waveshare-esp32-p4-wifi6-dev-kit)).
- **Standalone first:** it keeps controlling with no network at all and
  has a local display and buttons. CoSTOS's control loop is local too; its
  local indication is the HAT's hardware-driven status LEDs (HAT-1wire 4.8). A
  display is ruled out by the general rules (section 1).
- **Low voltage and mains on separate boards,** joined by a ribbon cable.
  CoSTOS keeps mains off its board entirely (the Pi's own USB-C supply,
  the pump on its existing circuit, 5.6); if
  an all-in-one option is ever wanted, a separate power board is the
  pattern to follow (EMI filter, varistor, fuses, zero-cross detection).
- **A cheap Pt1000 front-end:** a 0.1 % divider, an op-amp buffer and an
  ADS1115 per 4 sensors is accurate enough for solar control. CoSTOS went
  further down the same road: rev B measures its one Pt1000 with a
  discrete comparator ramp that calibrates itself on three 0.1 %
  references (D28–D30), with open/short detection in software; the
  LTC2983 / MAX31865 stay only on the PT edition and rev A.
- **Valve outputs for tank switching:** two relays for 3-way valves
  (multi-store systems). CoSTOS's REL2 position could serve the same
  purpose later.
- **Protection on every external line:** TVS diodes on sensor inputs,
  ESD arrays, polyfuses on sensor supplies, as on the CoSTOS HAT. Since
  D34 the DS18B20s are fed from their own fused 5 V branch (F2), like
  DiSoCon2's separately fused branches, which also keeps their current
  off the 3.3 V rail the S1 front end measures on.
- **Firmware behaviours** (from its ESPHome configuration), reviewed in
  6.2: taken over are ΔT smoothing, a soft-start ramp as a start profile,
  the grace-time flow check, a stale-reading watchdog for the sensor
  converter, a global automatic/standby switch, and pump energy and
  runtime statistics. Deliberately not taken over: running the pump at
  100 % when the collector overheats, and precautionary pump runs with a
  failed collector sensor.

---

## 13. Platform comparison (Pi or microcontroller)

Compared in November 2026 before any code was written. **Decision: stay
on the Raspberry Pi** (HAT D14): more people already own one, and Linux
gives more flexibility. The ESP32-P4 is documented as a possible later
port (pin check in [HAT-development 7](HAT-development.md#7-considered-waveshare-esp32-p4-wifi6-dev-kit)). Prices are single quantity; those marked
"from memory" were not looked up.

### 13.1 Cost per controller, including the computer

The Pi rows include an SD card (≈ €10). The HAT figures in this section
use the earlier single prices from EU distributors; with LCSC prices the
HAT parts cost ≈ €15 (1-Wire edition) and ≈ €52 (PT edition), see
[HAT-1wire 8.1](HAT-1wire.md#81-parts-rev-b-as-ordered).
The comparison between the platforms still holds, since every row
carries the same HAT parts.

| Base | Compute part | 1-Wire edition | PT edition | 5 V supply |
|---|---|---|---|---|
| Pi 5 + HAT | Pi 5 2 GB ≈ €80 ($77.50) | ≈ €125 | ≈ €160 | 5 A |
| Pi 4 + HAT | Pi 4 2 GB ≈ €70 ($67.50) | ≈ €115 | ≈ €150 | 3 A |
| Pi Zero 2 W + HAT | ≈ €15–18 | ≈ €63 | ≈ €97 | ≈ 1.5 A |
| ESP32-S3 on the board | module ≈ $4.70 + regulator, USB-C, microSD ≈ €8 | ≈ €40–45 | ≈ €75–80 | < 1 A |
| RP2350 (Pico 2 W) on the board | module ≈ €7–8 (from memory) + regulator, microSD ≈ €10 | ≈ €42–47 | ≈ €77–82 | < 1 A |

### 13.2 Board cost only (without the computer)

| Base | What the board adds | 1-Wire edition | PT edition |
|---|---|---|---|
| Any Pi: HAT | stacking header and spacers (≈ €3) | ≈ €35 (≈ €30 since D18) | ≈ €69 (≈ €65 since D18) |
| ESP32-S3 on the board | instead of the header: module (≈ €4.50), 3.3 V regulator (≈ €1), USB-C (≈ €0.50), microSD slot (≈ €0.50) | ≈ €39 | ≈ €73 |
| RP2350 (Pico 2 W) on the board | instead of the header: module (≈ €7.50, from memory), regulator (≈ €1), microSD slot (≈ €0.50) | ≈ €41 | ≈ €75 |

Not included: storage (SD or microSD, €5–10 either way) and, for the
microcontroller boards, wired Ethernet (W5500 + jack, ≈ €5). On the board
alone a microcontroller version costs only €4–6 more than the HAT; the
real saving is the Pi itself.

### 13.3 What each platform can do

| What CoSTOS has to do | Pi (Linux) | ESP32-S3 | RP2350 (Pico 2 W) |
|---|---|---|---|
| Control loop, outputs, PWM, feedback | via kernel drivers | 🟢 direct hardware, real-time | 🟢 direct hardware (PIO) |
| Pt1000 (LTC2983 / MAX31865), 1-Wire | 🟢 kernel drivers | 🟢 own drivers, 1-Wire via RMT | 🟢 own drivers, 1-Wire via PIO |
| Watchdog, boot time | external watchdog needed; boots in about 30 s | 🟢 built in; under 1 s | 🟢 built in; under 1 s |
| Web interface | 🟢 no limits | 🟡 works; 512 KB RAM + 8 MB PSRAM | 🔴 tight: 520 KB RAM |
| History charts in the web UI | 🟢 from local data (31 days), longer from VictoriaMetrics (done) | 🟡 last 24 h in RAM, longer from VictoriaMetrics | 🔴 VictoriaMetrics only |
| 1-second push with buffering | 🟢 on disk | 🟡 RAM for hours, microSD for days | 🟡 microSD |
| Network | 🟢 Ethernet (Pi 4/5) | 🟡 Wi-Fi; wired needs a W5500 | 🟡 Wi-Fi; wired needs a W5500 |
| Updates | 🟢 packages | 🟢 over the network, 2 firmware slots | 🟡 possible, less mature in Rust |
| Rust support | 🟢 standard Rust | 🟢 mature (esp-rs, std via ESP-IDF) | 🟡 good, no std (Embassy) |
| Independent of other software | 🔴 shares the Pi with other services | 🟢 dedicated device | 🟢 dedicated device |

With the general rules (wired Ethernet only, no local display; section 1)
the field narrows: the Pi Zero 2 W is out (Wi-Fi only), the RP2350 is out
(radio unused, needs a W5500, RAM too tight), the ESP32-S3 would leave its
Wi-Fi unused and still need a W5500. The **ESP32-P4** fits best among the
microcontrollers: Ethernet MAC built in, no radio, 32 MB PSRAM.

### 13.4 ESP32-P4 against the Pi

Assuming a ready-made P4 Ethernet board under the same HAT.

| | Pi 4 / Pi 5 + HAT | ESP32-P4 + HAT |
|---|---|---|
| Compute | 🔴 Pi 5 2 GB ≈ €80, Pi 4 2 GB ≈ €70 | 🟢 P4 board ≈ €12–25 |
| Storage | SD card ≈ €10 | microSD for the buffer ≈ €5 |
| 5 V supply | 🔴 Pi 5: 5 A · Pi 4: 3 A | 🟢 < 1 A |
| **Total per controller** | **≈ €130–145 (1-Wire) / €165–180 (PT)** | **≈ €60 (1-Wire) / €95 (PT)** |
| Power use | 🟡 3–5 W | 🟢 under 1 W (≈ €8/year less) |
| After a power cut | 🔴 boots in about 30 s | 🟢 running in about 1 s |
| Storage wear | 🔴 SD card can wear out or get corrupted | 🟢 firmware in flash |
| Watchdog | 🟡 external watchdog + systemd | 🟢 built in, plus the HAT's external watchdog |
| Independence | 🔴 shares the Pi with other services | 🟢 dedicated device |
| Rust platform | 🟢 standard Rust, every library | 🟡 ESP-IDF or bare metal, younger on the P4 |
| Drivers | 🟢 kernel drivers ready | 🟡 written ourselves (1-Wire, LTC2983/MAX31865, PWM, feedback capture) |
| Web interface, buffer | 🟢 no limits, disk | 🟢 htmx and uPlot are small; PSRAM holds days, microSD beyond |
| Updates, debugging | 🟢 apt, SSH, standard tools | 🟡 firmware upload with 2 slots; USB debugger, network logs |
| Development speed | 🟢 fastest | 🟡 slower, especially the first drivers |
| Other people building one | 🟡 must buy and set up a Pi | 🟢 flash the firmware |

Summary: the P4 is the better product (less than half the price, ready
in a second, no SD card, dedicated); the Pi is the faster and more
flexible development platform, and many people already own one. That
flexibility decided it (D14).

### 13.5 ESP32-P4 boards considered

| Board | Price | Notes |
|---|---|---|
| Waveshare ESP32-P4-ETH | $12.99 ($16.99 with PoE) | 32 MB PSRAM, 32 MB flash, RJ45, microSD, 40-pin header compatible with some Pico HATs; would need its own carrier board |
| Olimex ESP32-P4-DevKit | €16.00 | open hardware (OSHW certified), Ethernet with PoE option, all GPIOs exposed, 72 × 30 mm; needs a carrier board |
| Waveshare ESP32-P4-NANO | €22.60 incl. VAT (Eckstein) | 32 MB PSRAM, 16 MB flash, RJ45, ESP32-C6 (Wi-Fi, unused), 28 GPIOs; header not Pi-shaped, needs a carrier board |
| **Waveshare ESP32-P4-WIFI6-DEV-KIT** | €24.90 incl. VAT (Eckstein) | **Pi form factor** (85 × 56.5 mm) with a Pi-style 40-pin header, so the CoSTOS HAT could plug on directly; 32 MB PSRAM, 16 MB flash, RJ45, ESP32-C6 (unused), PoE header. Pin map checked against the HAT in HAT-development 7: three signals would have to move |

If the port is ever done, the WIFI6-DEV-KIT under the same HAT is the
simplest route. That door is kept open by the rules for `costos-core`
and `costos-safety` in 6.1 (`no_std`, decided), so they run unchanged on a
microcontroller:

- **What it means:** these two crates only compute. They get temperatures,
  settings and the time as plain values and return output commands. They
  use only Rust's `core` and `alloc` libraries, not `std`, so no files,
  threads, network, system clock or printing. Everything that touches
  Linux stays in `costos-hal` and `costosd`. This is section 6.1's
  "pure, no I/O" rule, enforced by the compiler instead of by discipline.
- **Advantages:** a later ESP32-P4 port rewrites only the hardware and
  daemon parts, not the control logic and its tests; the compiler refuses
  a file access or clock read slipped into the control code; the logic
  stays small and easy to test and replay on the PC.
- **Drawbacks:** a few conveniences need replacements (`HashMap` →
  `BTreeMap` or a fixed-size map, `f32::exp` and friends from the `libm`
  crate, no `println!` debugging inside the core, so debug output goes
  through returned events), and contributors must keep to the rule.
  Tests and the simulator still run on the PC with `std`.
