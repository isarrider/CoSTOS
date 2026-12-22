# Bringing up the HAT (RevB, onewire edition)

How to get from a freshly delivered board to CoSTOS reading its own
sensors beside the BX Plus. The measurements with a meter and a scope are
in the [bring-up plan](HAT-development.md#6-bring-up-plan-rev-a); this
page is the software side: Pi configuration, the automated bench tests of
`costos-bringup`, then `costosd` on the HAT.

Everything here runs first **on the bench**, with nothing of the
installation connected. The pump only gets connected once `watchdog` and
`pwm` are 🟢.

**Starting from a bare Pi 5?** Section 6 is the whole way, from the SD
card to CoSTOS running in Docker on DietPi; section 7 explains why it
runs as root and how it could run without.

**Finding a part.** The top silkscreen is dense and many references sit
nearer a neighbour than their own part (HAT-development 4.2, 21 Dec).
Use the **interactive BOM** instead: type a reference (R312, TP2, D36…)
or click a BOM line, and the board drawing highlights its pads, top and
bottom; click a pad to see its whole net. One offline HTML page,
[`docs/ibom/CoSTOS_HAT_RevB_ibom.html`](ibom/CoSTOS_HAT_RevB_ibom.html)
(download and open it; GitHub shows only its source), made by
`tools/fab/ibom.py` from the ordered board. Parts this order doesn't fit
(REL1's driver, the test pads, fiducials, D29's TVS spots) are greyed
out, not hidden.

## 1. What runs where

| Step | Tool | Needs | Time | Cost/effort |
|---|---|---|---|---|
| Pi configuration | `config.txt`, reboot | the Pi | 10 min | 🟢 none |
| Power, charge pump, rails | multimeter on the test pads (3.0) | meter, optionally a USB power meter and a scope | 15 min | 🟢 |
| Watchdog | `costos-bringup watchdog` | nothing extra | 30 s | 🟢 |
| Pump output | `costos-bringup pwm` | optionally a 1 kΩ dummy load, scope | 1 min | 🟢 |
| Relay | `costos-bringup relay` | ears or a meter | 10 s | 🟢 |
| S1 (Pt1000 front end) | `costos-bringup s1 --ohms R` | 0.1 % resistors, e.g. 1000 / 1100 / 1385 Ω (≈ €2) | 2 min each | 🟢 |
| 1-Wire sensors | `costos-bringup onewire` | the DS18B20s on their terminals | 1 min, plus finding out which is which | 🟡 one sensor at a time |
| CoSTOS beside the BX | `costosd --hat --shadow URL` | sensors fitted, vbus2influx running | days | 🟢 |
| CoSTOS drives the pump | `costosd` (no option: the HAT) | the changeover switch | — | the changeover itself (ARCHITECTURE 9) |

Each `costos-bringup` subcommand ends with 🟢 / 🟡 / 🔴; the exit code is 1
on 🔴, so the tests can be scripted. All of them also run with `--sim`
against a simulated HAT, on any machine, to see what the output looks
like.

**Stop `costosd` first.** A GPIO line can only be held by one program;
`costos-bringup` reports "Device or resource busy" otherwise.

## 2. Raspberry Pi configuration

`/boot/firmware/config.txt` for the RevB board (Pi 4 and Pi 5; the Pi 3
like the Pi 4, untested):

```ini
# Two 1-Wire buses for the DS18B20s (pull-ups and level shifting on the
# HAT; no "pullup" parameter, which would mean parasite power)
dtoverlay=w1-gpio,gpiopin=4
dtoverlay=w1-gpio,gpiopin=17

# Outputs, driven low as early as possible: heartbeat 24, relay 25,
# spare 5, and the four S1 selects 27/12/16/13 (low = none selected)
gpio=24,25,5,27,12,16,13=op,dl
# Inputs: PWM readback 6, watchdog readback 20 (pulled up on the HAT,
# low = watchdog on), S1 comparator 22, pump feedback 23
gpio=6=ip,pd
gpio=20,22,23=ip,np

[pi4]
# Hardware PWM on GPIO 18 (the overlay also sets up 19, unused on RevB)
dtoverlay=pwm-2chan,pin=18,func=2,pin2=19,func2=2
# The Pi 4's analog audio uses the same PWM hardware
dtparam=audio=off

[pi5]
# RP1 PWM0: GPIO 18 is channel 2. The single-channel overlay; sources
# disagree whether pwm-2chan works on the RP1 at all. Check after the
# reboot: `pinctrl get 18` shows PWM0_CHAN2 (section 6.2)
dtoverlay=pwm

[all]
```

No SPI and no I²C: the RevB board has neither (the S1 front end is the
ramp and comparator on GPIO 22, HAT-development D28–D31).

After the reboot:

| Check | Command | Expected |
|---|---|---|
| GPIO lines named | `gpioinfo \| grep -E 'GPIO(18\|22\|24)'` | lines `GPIO18`, `GPIO22`, `GPIO24` listed |
| PWM | `ls /sys/class/pwm/` | `pwmchip0` (Pi 4) or a chip with `npwm` = 4 (Pi 5) |
| 1-Wire | `ls /sys/bus/w1/devices/` | `w1_bus_master1`, `w1_bus_master2`, plus one `28-…` per sensor |
| Bulk conversion | `ls /sys/bus/w1/devices/w1_bus_master1/therm_bulk_read` | exists (kernel ≥ 5.10); without it each sensor converts on its own: slower, still works |

The PWM chip is found automatically (`costos_hal::linux::LinuxConfig::detect`):
on a Pi 5 the chip with four channels, channel 2; otherwise `pwmchip0`
channel 0.

## 3. The automated tests

Run them as root, or as a user in the `gpio` group with write access to
`/sys/class/pwm`. In Docker: `docker run --rm --privileged --entrypoint
/costos-bringup ghcr.io/isarrider/costos <command>`.

### 3.0 Power, rails and test pads (multimeter, first)

**First, solder the Pi socket (J1).** It comes without: put the 2 × 20
female header (2.54 mm, 8.5 mm body) in **from the bottom**, the side
without parts, and solder the 40 pins on the top. Solder one pin at each
end first and check that it sits flat and square: the boards must fit onto
each other. Then, before the HAT goes onto the Pi, measure the resistance
from header pin 1 (3.3 V) and from pin 2 (5 V) to pin 6 (GND), both ways
round: not near 0 Ω. That finds a short before the Pi does.

Before any test, with the HAT on the Pi, CoSTOS stopped, nothing on the
terminals. Black probe on **TP5 (AGND)** or any GND; the values are rev
B's (Gemini's simulation, also printed on the board's back):

| What | Where | Expected | If not |
|---|---|---|---|
| LEDs at power-on | right edge | D2 PWR and D33 V_DRV lit; D36 FAULT **red** (no heartbeat yet); D3 WD, D12 PUMP1 off; D34/D35 lit | D2 dark: no 5 V; D33 dark: charge pump (U3, Q17/Q18) |
| +5V_HAT | TP1 | 4.9–5.25 V (5.05 V) | the Pi's supply; the Pi's under-voltage flag (`vcgencmd get_throttled`) |
| +V_DRV | TP2 | ≈ 9.7 V with the watchdog off, ≈ 9.2 V running; above 8 V | below 5 V: the charge pump doesn't run (U3, C20, Q17/Q18, D21/D22) |
| +3V3, +3V3_ANA | header pin 1; C604 | 3.3 V; ≈ 3.3 V (a few mV less) | above 3.6 V: D9 clamps, check the Pi |
| S1 ramp | TP3 | a 72 Hz ramp between 0.44 and 1.58 V on a scope (a meter shows about 1 V) | U1B, C101/C102 |
| Watchdog capacitor | TP4 | ≈ 0 V without heartbeat; rises to ≈ 1.9 V within a few seconds while `costos-bringup watchdog` runs (the outputs switch on at 1.54 V) | stays at 0 V: R301/C16/C17/C19, D19/D20 |
| 1-Wire supply | J6 5V–GND (A and B) | ≈ 4.7 V (5 V minus D26) | 0 V: D26, R402/R404; LED D34/D35 dark |
| J2 PWM | J2 PWM–GND | 0 V | anything else: a stuck output; don't connect the pump |

JP1 stays open (forces the outputs on, bench only).

### 3.1 `watchdog`

```
costos-bringup watchdog
```

Sets the PWM to 100 %, starts the heartbeat (GPIO 24, 20 Hz), waits for
the readback (GPIO 20) to say "on" and checks the pump terminal is high
(readback on GPIO 6). Then it stops the heartbeat and measures how long
the readback *and* the pump terminal take to go off.

| Value | 🟢 | 🔴 |
|---|---|---|
| on after the first heartbeat | ≤ 10 s (designed: ≈ 4.4 s) | never |
| terminal high while on | yes | no: output stage, Q25 or the charge pump |
| readback off after the last heartbeat | 3–20 s (designed: ≈ 7.3 s; the relay supply ≈ 6.2 s) | outside, or never: the outputs are not protected |
| terminal at 0 V | together with the readback (± 0.5 s; 🟡 otherwise) | never |

The same timeout is measured by `costosd` at every start (self-test,
metric `costos_watchdog_timeout_seconds`), with the PWM at 0 %.

With D33 (rev B), measure once with a multimeter while the watchdog is
off: **+V_DRV_WD at 0 V** (Q25's drain, e.g. at D4's cathode; +V_DRV
itself stays at ≈ 9.7 V on TP2), and back at ≈ 9.2 V about 4–5 s after
the heartbeat starts. And with the PWM at 0 %, touch
the terminal through 1 kΩ to +V_DRV (a simulated shorted Q6): CoSTOS
must trip within about 5 s ("pump output switched off for good").

### 3.2 `pwm`

```
costos-bringup pwm --duty 40 --seconds 10 [--hz 500]
```

Feeds the heartbeat, sets the duty at 500 Hz (or `--hz`, 100–4000) and
compares the terminal with it every second (30 ms or 10 periods captured
on GPIO 6, ±3 %). Run it once at `--hz 4000` with a scope on the terminal:
rise and fall must stay under 0.5 µs, and every check should match; if
not, the top of the range comes down (ARCHITECTURE 5.3). 0 % and 100 % are
checked as steady levels. Try 0, 30, 70 and 100 % into the dummy load,
then with the pump (ARCHITECTURE 5.3).

### 3.3 `relay`

```
costos-bringup relay --seconds 3
```

Relay 1 on for 3 s, with the heartbeat running (its supply goes through
the watchdog). Listen for the click or measure the contact; no verdict.

### 3.4 `s1`

```
costos-bringup s1 --ohms 1100 --seconds 120
```

Put a 0.1 % resistor on the S1 terminal; the tool reads S1 once a second
and compares with the resistor's temperature by IEC 60751 (1000 Ω = 0 °C,
1100 Ω ≈ 25.7 °C, 1385.1 Ω ≈ 100 °C, 1758.6 Ω ≈ 200 °C).

| Value | 🟢 | 🟡 | 🔴 |
|---|---|---|---|
| error of the mean | ≤ 0.5 K | ≤ 1.0 K | more: a reference resistor, the divider, the decoder constants |
| σ of the readings, at room temperature (1100 Ω) | ≤ 0.15 K | ≤ 0.5 K | more: the Pi's interrupt latency is too poor |
| failed windows (held through) | ≤ 5 % | ≤ 15 % | more |
| faulted seconds (what reaches the control) | 0 | ≤ 1 % | more |

**How a reading is made** (ARCHITECTURE 5.1): the reader averages the
last two sensor windows, and each reference over its last four
measurements. The noise of a single window comes about half from the
sensor window and half from the calibration (the references are timed
with the same interrupt jitter), so averaging only the sensor windows
would have gained little; `cargo run --release -p costos-pt1000 --example
s1_noise_split [jitter_us]` shows the split.

**Failed windows vs faulted seconds.** A window can fail without the
sensor being at fault: late interrupts left fewer than 20 of its 25
periods. The reader then keeps the last good reading for up to 2 s
(about three windows) and only reports a fault if the problem lasts.
That matters because the safety supervisor stops the pump on any sensor
fault, for at least the 60 s minimum off time. "Faulted seconds" are
what the control would actually see; anything above 0 needs looking at.

**Measured on the simulated HAT** (20 µs jitter, 1 % late interrupts,
120 s each):

| Resistor | °C | σ | Error | Failed windows | Faulted seconds | Verdict |
|---|---|---|---|---|---|---|
| 1100 Ω | 25.7 | 0.105 K | −0.02 K | 0 % | 0 | 🟢 |
| 1385.1 Ω | 100.0 | 0.145 K | −0.04 K | 0 % | 0 | 🟢 |
| 1758.6 Ω | 200.0 | 0.179 K | −0.05 K | 0.6 % | 0 | 🟡 by σ only: the limit is meant for room temperature; the ramp is flatter at high resistance |

The σ limit is tied to the room-temperature reading on purpose: 🟢 there
means the Pi is at 20 µs of jitter or better, the row the design assumes.

**If σ at 1100 Ω comes out 🟡** (above 0.15 K, the Pi is nearer 50 µs):
switch to the fallback in ARCHITECTURE 5.1, averaging more windows
instead of longer ones: in `crates/costos-hal/src/s1.rs`, `S1Config::REV_B`
`sensor_avg: 4`, `ref_avg: 8`, `ref_max_age: 20 s`. That divides σ by
about 1.4 for about 1.5 s more delay; then repeat the test.

Also run it under load (`stress-ng --cpu 4` in a second terminal), on the
Pi 4 and the Pi 5: the jitter table's question is which row each Pi is in.
Last, an open terminal and a short: they must show up as faults at once,
not held (the tool lists `OpenCircuit` / `ShortCircuit` under "faulted
seconds", and the verdict is 🔴).

### 3.5 `onewire`

```
costos-bringup onewire --rounds 20
```

Lists every sensor on both buses with its value, once a second. A sensor
reading exactly 85.000 °C is still at its power-on value (🟡: supply or
read too early). The tool shows the raw values; `costosd` treats a single
CRC error, power-on value or implausible jump as a glitch and keeps the
last good value for up to 3 s, so only a lasting problem reaches the
control (a sensor gone from the bus is reported at once). To find out which ROM ID is which, warm one sensor in
your hand and watch which value rises.

**Genuine or clone?** After the rounds the tool checks every sensor
(`costos_hal::ds18b20`, after Chris Petrich's survey,
<https://github.com/cpetrich/counterfeit_DS18B20>), from harmless reads
only: the ROM code and the scratchpad the kernel shows anyway, never an
undocumented function code (those can ruin a sensor). About 750 ms per
sensor.

| Result | Meaning | What to do |
|---|---|---|
| 🟢 likely genuine | ROM `28-0000…` and the scratchpad's reserved bytes as on the genuine part | nothing |
| 🟢 suspect | passes, but in the one way a clone imitates (ROM `28-000000…`), or the scratchpad couldn't be read | nothing; bought from a distributor it is genuine |
| 🟡 clone | a test fails; the family and what it is known for (offset, noise) in the "Why" column | calibrate it (ice water, near boiling) or keep it away from S2–S5, which the control uses |

Most probes sold on marketplaces carry clones; probes with a genuine chip
come from authorised distributors (DigiKey, Mouser, TME).

**Which probe is which** is set on the web interface once CoSTOS runs:
**Settings → Sensors** lists every probe on the buses with its value and
the same clone check, and gives each a slot (S2 store bottom, required:
without it the pump stays off; S3 store top, S4 solar flow, S5 solar
return; S6–S8 measured only; S9 cold water in, S10 hot water out;
HAT-development 4.3) and, if it needs them, a gain and an offset. Warming one probe
at a time in the hand tells them apart. Saved as a draft, reviewed,
applied; a new assignment restarts CoSTOS by itself (ARCHITECTURE 10.2
W2). The map is part of the settings, with every revision kept.

**Calibrate them first, all together**, before they go into their sleeves
(about 30 min; S4 and S5 matter most, their difference is the heat
quantity). **Settings → Sensors → Calibrate** shows each probe's mean of the
last minute and whether it is steady:

| Step | What | Good when |
|---|---|---|
| 1 | Crushed ice and a little water in a thermos flask, all probes in it, stir, 5 min | every probe "steady" |
| 2 | Tick them, enter 0.0, **Take the low point** | the table shows each probe's reading |
| 3 | Hot water in a pot, all probes, stir, a good thermometer beside them; or boiling water without one: 98.3 °C in Munich (about 500 m), ± 0.3 K with the weather | steady again |
| 4 | Enter the temperature, **Take the high point** | gain between about 0.98 and 1.02; a genuine probe is within 0.5 K in ice water |
| 5 | **Save as draft and review**, apply | applies from the next second, no restart |

Only one bath gives the offset alone. If CoSTOS already drives the pump,
set Manual mode to "off" first: a probe in ice water would mislead the
control.

## 4. CoSTOS on the HAT

**Beside the BX** (shadow, before the changeover):

```
costosd --state-dir /var/lib/costos --hat --shadow http://localhost:11110/
```

(`--shadow URL` alone would take every sensor from the BX; `--hat` adds
the HAT's own.)

CoSTOS reads S2–S10 itself and decides every second; the BX's decision
comes from vbus2influx as the reference. **S1 also comes from the BX**:
the changeover switch carries the S1 cable (D31), so until the changeover
the collector sensor is wired to the BX and the HAT's S1 terminal is open
(its reader isn't started). **The pump is not driven** and the heartbeat
stops after the self-test, so the watchdog holds the pump terminal at 0 V
as well. Counters and alarms go to the shadow files.

**CoSTOS drives the pump** (after the changeover):

```
costosd --state-dir /var/lib/costos
```

No option: the HAT is the default (the Docker image runs exactly this).

What happens at the start, in order: PWM to 0 %, relay off, the S1 and
1-Wire readers start, the watchdog self-test (10–20 s, `--no-watchdog-test`
skips it and the nightly one), then the control loop. Each night between
00:00 and 03:00 UTC, with the pump at 0 % for 10 minutes, the same test runs
again inside the loop (`watchdog: nightly test ok …` in the log; given up
when the pump is needed). Each second that reaches the PWM write
feeds the heartbeat; when the loop hangs for 1 s the heartbeat stops, the
outputs go off about 7 s later (3–20 s accepted). On SIGTERM the PWM goes to 0 % at once.

**On any machine:** `costosd --state-dir /tmp/x --hat-sim` runs the same
path on a simulated HAT (S1 at 1100 Ω, fixed 1-Wire values).

### 4.1 Metrics from the HAT

All `costos_` + the name, every second (the same values, in words and
rated, are on Settings → Diagnostics, ARCHITECTURE 7.1):

| Series | Meaning | Alarm when |
|---|---|---|
| `watchdog_selftest_ok`, `watchdog_timeout_seconds` | the last self-test: the start's, then the nightly one | 0, or outside 3–20 s |
| `watchdog_selftests_total`, `watchdog_selftest_age_seconds`, `watchdog_retest_running` | tests so far, age of the last, a nightly test running now | age above about 2 days |
| `watchdog_on`, `heartbeat_beating` | readback (GPIO 20) and heartbeat now | 0 while driving, except during the nightly test (`watchdog_retest_running` 1) |
| `s1_ohms`, `s1_vsat` | S1 resistance without the 50 Ω, the comparator's saturation (fraction of the rail) | v_sat drifts far from ≈ 0.035 |
| `s1_rejected_share` | late-interrupt periods thrown away | ≫ 5 % |
| `s1_failed_windows_total`, `s1_selftest_failures_total` | windows without a reading (held through if short), failed calibrations | rising faster than a few per hour |
| `onewire_faults_s2_total` … `_s10_total` | per sensor: CRC, power-on value, jumps, missing; glitches held through count too | rising fast (a few a day are normal on long cables) |
| `temperature_06` … `temperature_10` | S6–S8 heating, S9 cold water in, S10 hot water out, like S1–S5 (not written while faulty) | — |
| `hot_water_draw`, `hot_water_draws_today`, `hot_water_draw_minutes_today` | hot-water draws from S9/S10 (ARCHITECTURE 10.2 SW14); thresholds still to tune with real data | — |
| `pwm_readback_ok`, `pwm_readback_percent` | the terminal against the command | 0 for more than a few seconds |
| `pwm_trip` | 1: CoSTOS switched the outputs off for good (terminal high at 0 %, readback never matching, or a failed watchdog test; the banner says which) | 1: check the board (HAT-development 10), then restart |
| `pwm_mismatches_total`, `pwm_errors_total` | | rising |

### 4.2 The S1 offset

The default settings carry a **+8 K S1 offset** (`offsets.collector_k`):
the collector reading is that much low (ARCHITECTURE 8.4). Part of it may
be where the sensor sits (mounting, contact), which stays; part may be
the BX's input, which goes with the changeover. They can be told apart
**at night**, when the collector temperature hardly moves: note the BX's
S1 (vbus2influx), flip the changeover switch, and read the HAT's S1 a few
minutes later (`costos-bringup s1` with costosd stopped, or `costosd
--hat`). If the HAT reads Δ higher than the BX did, the new offset is
about 8 K − Δ. The `s1` test on the bench (3.4) has already shown the
HAT's own error against a resistor.

## 5. Running it natively (systemd)

Docker works as described in the Dockerfile (`--privileged`). Without
Docker, `packaging/` has a systemd unit and its settings file:

```
sudo install -m 755 costosd costos-bringup /usr/local/bin/
sudo install -m 644 packaging/costosd.service /etc/systemd/system/
sudo install -m 644 packaging/costosd.default /etc/default/costosd
sudoedit /etc/default/costosd          # mode (--hat, --shadow URL)
sudo systemctl daemon-reload
sudo systemctl enable --now costosd
journalctl -u costosd -f               # the log
systemctl status costosd               # with the current status line
```

The binaries come from the release build (`cargo build --release -p
costosd -p costos-bringup`, or cross-compiled as in the Dockerfile:
`cargo zigbuild --release --target aarch64-unknown-linux-musl`).

| Choice | Why | Rating |
|---|---|---|
| **Runs as root, with no capabilities** | the HAT's files (`/dev/gpiochip*`, `/sys/class/pwm/…`, the 1-Wire buses' `therm_bulk_read`) belong to root; handing them to a group takes udev rules that differ between the Pi 4 and the Pi 5. As their owner, root without capabilities may write them, and the sandbox leaves little else writable | 🟢 |
| Sandbox | read-only system except `/var/lib/costos` and the API file systems (`/sys` must stay writable), only the GPIO chips among the devices, no namespaces, no new privileges, the usual system-service syscalls plus `adjtimex` (to *read* whether the clock is synchronized; changing the clock needs `CAP_SYS_TIME`, which the service doesn't have, so `ProtectClock=` is left off because it would block the read too). `systemd-analyze security`: exposure 2.7, "OK" (2.4 with `ProtectClock=yes`; the 0.3 is that rule of thumb, not a real way to set the clock) | 🟢 |
| `Type=notify`, `WatchdogSec=30` | "started" means the first control second ran; a hung control loop is restarted by systemd after 30 s. The HAT's own watchdog has switched the pump off long before (≈ 7 s): systemd's brings the daemon back, the HAT's protects the pump | 🟢 |
| `Restart=always`, `TimeoutStopSec=20` | a crash restarts after 5 s; a stop gets time to save the counters and the latched alarms | 🟢 |
| State in `/var/lib/costos` | counters, alarms, settings (with the 1-Wire map), users, the metrics token | 🟢 |
| Log | the daemon's output goes to the journal (`journalctl -u costosd`). Lines carry their priority: errors (watchdog self-test, PWM readback), warnings (alarms, sensor-side problems), notices (safety interventions), the rest info; `journalctl -u costosd -p warning` shows only what's worth a look | 🟢 |

**After a boot** the Pi's clock runs on the time saved at the last
shutdown until NTP has set it; costosd holds the metric samples until
the kernel reports the clock synchronized (chrony and systemd-timesyncd
both set that status; `timedatectl` shows it as "System clock
synchronized" where D-Bus is installed, and costosd says it at every
start: "clock: the kernel reports it synchronized"), then shifts them to real time and sends them (log:
"metrics: … holding samples …", "clock synchronized: the held samples
move …"). The same in Docker: the container shares the host's kernel, no
mount needed. Held samples wait as long as it takes, compressed like any
other, up to the buffer's size (Settings → Installation, 512 MB: over a year); nothing is sent with a
wrong time.

| Clock not synchronized for | What you see | What to do |
|---|---|---|
| under 5 min | the footer: "… held for the clock" | nothing: normal after a boot |
| 5 min and more | a large red banner on the web interface, a warning in the log | check the NTP daemon: `chronyc tracking` (6.1 step 2; `timedatectl` only with D-Bus), the network |
| for good (no network to a time server) | the same | set the clock by hand, then confirm it: `date -s "2026-12-08 15:04:00"`, then **Settings → Clock** on the web interface ("The clock is correct now"), or `touch /var/lib/costos/clock-set` (Docker: `touch /mnt/dietpi_userdata/docker-data/volumes/costos/_data/clock-set` on the host). The kernel keeps reporting "unsynchronized" after a manual set, so CoSTOS needs this file; it is removed once used |

A restart of costosd while holding keeps the held samples (saved with
the boot's id); after a *reboot* their times can't be placed any more
and they are dropped (logged).

The web interface also shows a large warning when **VictoriaMetrics**
has been unreachable for 24 hours, with how much is waiting and how many
more days fit; the samples are kept up to the limit either way.
Unsent samples at a stop go to the state directory (`metrics-queue.txt`,
`metrics-queue.blocks/`) and are sent first after the next start.

If costosd ever runs as a normal user instead: without write access to
`therm_bulk_read` the 1-Wire reader still works, slower (every sensor
converts on its own, about 0.75 s each); the log says so at the start and
the stale limits stretch with the slower rounds.

## 6. The Pi 5 from scratch: DietPi and Docker

The reference installation runs **DietPi** (Debian, slimmed down, on the
Raspberry Pi kernel and firmware) with CoSTOS in **Docker**, started
`--privileged` (the simple way, section 7). Three stages, on the same Pi
and SD card:

| Stage | Where | What gets installed | Leaves behind | Effort |
|---|---|---|---|---|
| 6.1 Base system | anywhere | DietPi, Docker, the `config.txt` lines | everything here stays | 🟢 1 h |
| 6.2 Bench test | the desk: Pi + HAT, test resistors, no installation | optionally two small diagnostic packages | nothing (containers run with `--rm`) | 🟢 1–2 h |
| 6.3 Final run | at the store, beside the BX | **nothing new** | the running container | 🟢 30 min, then days of shadow mode |

**Docker or systemd?** Two ways to run CoSTOS, pick one: Docker (this
section) or the native systemd service (section 5). With Docker nothing
from section 5 is installed. systemd still matters as the Pi's own
system manager: it starts Docker, which restarts the container. The
clock is set by an NTP daemon on the host (chrony or systemd-timesyncd,
6.1 step 2); CoSTOS reads the kernel's "synchronized" status, so the
metrics wait for NTP after a boot without any mount.

### 6.1 Base system (once)

| # | Step | Command / where | Check |
|---|---|---|---|
| 1 | DietPi for the Pi 5, 64-bit, current | flash the image; before the first boot set network, time zone and the rest in `/boot/dietpi.txt` on the card | `ssh root@…` works, the first-run setup finished |
| 2 | Clock: an NTP **daemon** that keeps running, chrony recommended (table "Time sync" after it). DietPi's default only runs systemd-timesyncd at boot and daily, then stops it | chrony: `chronyc tracking` → "Leap status : Normal" (`timedatectl` fails on DietPi, see below) |
| 3 | Update | `dietpi-update`, then `apt update && apt full-upgrade` | any current kernel (≥ 5.10 has the 1-Wire bulk read) |
| 4 | `config.txt`: 1-Wire, outputs low, PWM | `nano /boot/firmware/config.txt`, the lines of section 2; **don't** switch 1-Wire on in `dietpi-config` (it adds a `w1-gpio` on GPIO 4 a second time); leave I²C and SPI off; `reboot` | `ls /sys/bus/w1/devices/` → `w1_bus_master1`, `w1_bus_master2`; `ls /sys/class/pwm/` → a chip |
| 5 | Docker | `dietpi-software install 162` (Docker Compose is 134, Portainer 185 if wanted) | `docker run --rm hello-world` |
| 6 | The image and the state directory, a named Docker volume | `docker pull ghcr.io/isarrider/costos`; `docker volume create costos` | `docker volume inspect costos --format '{{.Mountpoint}}'` → `/mnt/dietpi_userdata/docker-data/volumes/costos/_data` (DietPi keeps Docker's data in `/mnt/dietpi_userdata/docker-data`); that is where `clock-set` goes |

**Time sync, the ways** (step 2). costosd looks at the kernel's
"synchronized" status when it starts. The kernel keeps an estimate of
the clock's possible error that grows by 0.5 ms every second without a
correction; above 16 s, after 32 000 s or about 9 h, it sets
"unsynchronized" again by itself. A time client that corrects the clock
less often than that lets the status lapse in between, and a costosd
started in such a gap (an update, a restart) holds the metrics until
the next correction, or until `clock-set` (section 5). A running
costosd is not affected: it only waits once, at its start.

| Way | Commands | Check | Rating |
|---|---|---|---|
| **chrony** (DietPi leaves time sync alone, chrony replaces systemd-timesyncd): steps the clock at once after a boot, then keeps it within milliseconds; better on a Pi without a battery clock | `/boot/dietpi/func/dietpi-set_software ntpd-mode custom`, then `apt update && apt install chrony` (apt removes systemd-timesyncd; chrony's Debian defaults use the Debian pool). Optional: `libsensors5`, so `htop` can show the CPU temperature | `chronyc sources -v && chronyc sourcestats && chronyc activity && chronyc serverstats && chronyc tracking` (tracking: "Leap status : Normal") | 🟢 recommended |
| systemd-timesyncd as a daemon | `dietpi-config` → Advanced Options → Time sync mode → **4: Daemon + Drift** (`CONFIG_NTP_MODE=4` in `dietpi.txt`) | `ls /run/systemd/timesync/synchronized` exists; `journalctl -u systemd-timesyncd -n 5`: "Contacted time server" | 🟢 |
| DietPi mode 3: at boot and hourly | `CONFIG_NTP_MODE=3` | as above | 🟢 the status never lapses (an hour < 9 h) |
| DietPi mode 2: at boot and daily (the default) | `CONFIG_NTP_MODE=2` | as above | 🟡 lapses from about 9 h after each daily run until the next one: a costosd restarted then holds until it |
| DietPi mode 1: at boot only | `CONFIG_NTP_MODE=1` | as above | 🔴 lapses for good about 9 h after the boot: every later costosd start holds until `clock-set` or a reboot |

**`timedatectl` on DietPi** fails with "Failed to connect to system
scope bus via local transport: No such file or directory": it asks
systemd over D-Bus, and DietPi doesn't install D-Bus. CoSTOS doesn't need
it (it asks the kernel directly), so there are three ways to check:

| Check | Works on DietPi as installed | Shows | Rating |
|---|---|---|---|
| `chronyc tracking` (chrony) | yes, any time | "Leap status : Normal" = synchronized; chrony sets the kernel's status from that | 🟢 **the check for the system** (6.1) |
| `docker logs costos 2>&1 \| grep clock:` | only once CoSTOS runs as the container `costos` (6.3; an image from 2026-12-08 evening on), about 20 s after its start (after the HAT's self-test) | costosd's own reading of the kernel at its start: "clock: the kernel reports it synchronized" or "… unsynchronized: holding the metric samples …". Without a container named `costos` the command prints nothing: Docker's "No such container" goes through the `grep` too | 🟢 exactly what CoSTOS sees |
| `timedatectl` | after `apt install dbus` (a few MB; started at once, no reboot) | "System clock synchronized: yes", the kernel's status | 🟡 one more package for a check |

### 6.2 Bench test (temporary)

The HAT on the Pi, nothing of the installation connected: no pump, no
sensor of the BX, the changeover switch not involved. The tests run
from the same image as CoSTOS (`--entrypoint /costos-bringup`) with
`--rm`, so they leave nothing behind.

| # | Step | Command | Pass |
|---|---|---|---|
| 1 | *(optional)* diagnostic tools, only to look closer if a test fails | `apt install gpiod raspi-utils-core` (`gpioinfo`, `pinctrl`) | `pinctrl get 18` → PWM0_CHAN2 (`a3`); `pinctrl get 24,25,27` → `op dl` |
| 2 | Watchdog | `docker run --rm --privileged --entrypoint /costos-bringup ghcr.io/isarrider/costos watchdog` | 🟢 (3.1) |
| 3 | Pump output | … `pwm --duty 40`, then 0 / 70 / 100 (dummy load or scope) | 🟢 (3.2) |
| 4 | Relay *(only if REL1 is fitted; not on the reference order)* | … `relay` | it clicks (3.3) |
| 5 | S1 | … `s1 --ohms 1100`, then 1385.1 and 1758.6 Ω; under load once (3.4) | 🟢 at 1100 Ω |
| 6 | 1-Wire | … `onewire --rounds 20` with the sensors on their terminals (3.5); if they are already mounted at the store, do this in 6.3 instead | every sensor answers |
| 7 | *(if 6 was done)* note the ROM IDs | which probe is which, warming one at a time (3.5); they are assigned on the web interface in 6.3 | |
| 8 | *(optional)* current draw | a USB-C power meter between the supply and the Pi: once without the HAT, once with it (idle, then `pwm --duty 100` and `relay`) | the HAT's share as estimated in HAT-1wire 4.9: ≈ 0.25 W (REL1 not fitted), ≈ 0.55 W with REL1 and a relay coil |
| 9 | Clean up | `apt purge gpiod raspi-utils-core && apt autoremove` if step 1 was done (or keep them: a few hundred KB) | `docker ps -a` shows no test container |

After 6.2 the Pi is exactly the base system of 6.1.

### 6.3 Final run (in the installation)

**Only the final run?** This is what has to be done before, condensed
from 2, 6.1 and 6.2 (details there):

| # | Before the final run | Command | Check | Needed for |
|---|---|---|---|---|
| 1 | DietPi, Pi 5, 64-bit; network and time zone in `dietpi.txt` | flash, first boot | `ssh root@…` | everything |
| 2 | Time sync with chrony | `/boot/dietpi/func/dietpi-set_software ntpd-mode custom`, `apt update && apt install chrony` | `chronyc tracking` → "Leap status : Normal" | metrics at the right time (otherwise held, 6.1) |
| 3 | Up to date | `dietpi-update`, `apt full-upgrade` | | 1-Wire bulk read (kernel ≥ 5.10) |
| 4 | The HAT's lines in `/boot/firmware/config.txt` (section 2), then `reboot`; 1-Wire **not** via `dietpi-config` | `nano /boot/firmware/config.txt` | `ls /sys/bus/w1/devices/` → `w1_bus_master1`, `w1_bus_master2`; `ls /sys/class/pwm/` → a chip | the HAT |
| 4a | *(optional)* The SoC watchdog, armed by the host's systemd (DietPi runs systemd as PID 1; Docker changes nothing here) | a drop-in, so system updates leave it alone: `mkdir -p /etc/systemd/system.conf.d && printf '[Manager]\nRuntimeWatchdogSec=15\n' > /etc/systemd/system.conf.d/costos-watchdog.conf` (`RuntimeWatchdogSec=15` (the Pi's watchdog allows at most about 15 s), then `reboot` | `ls /dev/watchdog*` → `/dev/watchdog0`; `systemctl show -p RuntimeWatchdogUSec` → `15s` | a hung kernel reboots the Pi (the HAT's watchdog has stopped the pump long before) |
| 5 | Docker | `dietpi-software install 162` | `docker run --rm hello-world` | running CoSTOS |
| 6 | The image and the state directory (a named volume) | `docker pull ghcr.io/isarrider/costos`, `docker volume create costos` | `docker volume inspect costos --format '{{.Mountpoint}}'` → `/mnt/dietpi_userdata/docker-data/volumes/costos/_data` | the counters, settings (with the 1-Wire map), users |
| 7 | Reachable from the Pi: vbus2influx (the BX's data, `--shadow`) and VictoriaMetrics **v1.114.0 or later** | `curl -s http://localhost:11110/ \| head`; `curl -s http://victoriametrics:8428/metrics \| grep vm_app_version` | an answer each | shadow mode, metrics |
| — | The bench tests of 6.2 (watchdog, pump output, relay, S1) | | | **not** needed for shadow mode: the changeover switch stays on the BX, the HAT drives nothing. Needed **before the changeover** at the latest. At the store with the switch on BX they reach nothing but the HAT's own terminals: the pump output into a dummy load or scope, the S1 test with its resistors on the HAT's S1 input; the relay test only while nothing is wired to the relay's contact |

The 1-Wire probes are assigned on the web interface after the start (step 5 below).

Nothing to install. The Pi with the HAT goes to the store, the
DS18B20s are mounted next to the BX's sensors (installation.md), the
changeover switch stays **on the BX**: the BX keeps the pump and S1, CoSTOS
measures S2–S10 itself and decides alongside (section 4).

| # | Step | Command / action | Check |
|---|---|---|---|
| 1 | Wire S2–S10 to the HAT (1W-A: S2–S5, 1W-B: S6–S10), the changeover switch on BX | HAT-development 4.3 | |
| 2 | *(optional)* the buses | `docker run --rm --privileged --entrypoint /costos-bringup ghcr.io/isarrider/costos onewire --rounds 30` | every sensor answers, none at 85 °C |
| 3 | Start CoSTOS beside the BX | the command below, vbus2influx running | `docker logs -f costos`: "HAT: first readings after …", "HAT + shadow: S1 from the BX", "clock: the kernel reports it synchronized", the status lines; after about a minute `docker ps` shows `(healthy)` (the image's check of the control loop, `costos-bringup health`; it asks at the web address in the settings, port 8080 by default) |
| 4 | Look at it | web interface on port 8080: S1–S10 plausible, the shadow card; Grafana: `costos_*` beside `vbus2influx_*` | S2–S5 within about 1 K of the BX's sensors |
| 5 | The first user | "Settings" → `/setup`; the setup code: `docker logs costos 2>&1 \| grep setup`. Lost password later: delete `/mnt/dietpi_userdata/docker-data/volumes/costos/_data/users.json`, `docker restart costos`, new code in the log | logged in: your name top right |
| 5a | Assign the probes | **Settings → Sensors**: every probe found, with its value and the clone check; warm one at a time to tell them apart, give each its slot (S2 first), save, review, apply. CoSTOS restarts by itself (about half a minute) and reads them | S2–S10 with values on the overview |
| 5b | Metrics and the rest | **Settings → Installation**: the VictoriaMetrics address (and its token, kept outside the settings), history days, the web address, the PWM frequency (500 Hz; higher is not better); review, apply, CoSTOS restarts | `costos_*` series arriving |
| 6 | Let it run | at least 14 days, sunny ones among them; `costos_shadow_agree_today_percent` and the differences (ARCHITECTURE 9). Before every `docker rm` save the log: `docker logs -t costos > costos-1.log 2>&1` | agreement as expected |
| 7 | Evaluate it | `python3 tools/shadow/evaluate.py costos-1.log …` (needs only Python 3; ARCHITECTURE 9) | 🟢 "Phase 1 is done"; until then it says what is missing or to explain |

```
docker run -d --name costos --restart unless-stopped --network host \
  --privileged --stop-timeout 20 \
  -v costos:/data \
  ghcr.io/isarrider/costos --hat --shadow http://localhost:11110/
```

The web interface comes up on port 8080 by default; everything else of
the installation (metrics, history, PWM frequency, the 1-Wire map) is
set on the web interface (steps 5a, 5b), saved in the settings and kept
across updates. There are no options for them (ARCHITECTURE 1): the
`docker run` holds only the Docker options and, until the changeover,
`--hat --shadow URL`. If CoSTOS can't open the web address in the
settings (an IP the Pi no longer has, a port taken), it uses
`0.0.0.0:8080` instead, and if that is taken too the first free port from
8081 to 8089; `docker logs costos 2>&1 | grep web:` says which. So the
page to correct it stays reachable. (Is something else on 8080? `sudo ss
-tlnp | grep 8080`.)

`--stop-timeout 20` gives the daemon time to save the counters, the
alarms and the unsent metrics at a `docker stop` or a reboot (Docker's
default is 10 s, then it kills). While VictoriaMetrics is unreachable
the samples wait: 1 h uncompressed, then compressed losslessly (about
1.1 MB a day), up to 512 MB (well over a year)
(Settings → Installation; ARCHITECTURE 6.5).

**VictoriaMetrics v1.114.0 or later** (LTS line: v1.110.4 or later) is
required: the compressed backlog is sent with `Content-Encoding: zstd`,
which older versions reject (there is no fallback). Check with
`curl -s http://victoriametrics:8428/metrics | grep vm_app_version` or the
image tag. Live data alone (no outage) would also reach older versions,
but the backlog after an outage would not.

**The changeover** (phase 2, when the shadow days are convincing):

| # | Step | Command / action |
|---|---|---|
| 1 | At night (collector steady): note the BX's S1 | vbus2influx / Grafana |
| 2 | Changeover switch to **CoSTOS** (pump PWM and the S1 cable move to the HAT) | |
| 3 | CoSTOS without `--shadow` | `docker stop costos && docker rm costos`, then the command above without `--shadow http://…` |
| 4 | Check | `docker logs costos`: watchdog self-test ok, "first readings"; no red banner; Settings → Diagnostics all 🟢 (its "Watchdog and HAT" card has the same values in words); the pump starts on the next sunny morning; `costos_pwm_readback_ok` 1; the next morning "nightly test ok" (6.4) |
| 5 | The S1 offset | compare with step 1, adjust (section 4.2) |
| **Back to the BX** | any time | switch to BX, `docker stop costos && docker rm costos`, start it again with `--shadow` |

**Updating**: `docker pull ghcr.io/isarrider/costos`, then `docker stop
costos && docker rm costos` and the same `docker run` (the state directory keeps counters,
alarms, settings (with the 1-Wire map), users, the unsent metrics and the web page's
history, all saved at the stop). **`docker stop` first, never `docker
rm -f`**: `rm -f` kills at once (SIGKILL) and loses what the stop would
have saved, like a power cut (6.5).

**A new SD card or a new device**: copy the Docker volume. It holds
everything (settings with all revisions, users, tokens, secrets,
counters, latched alarms, history, events, unsent metrics), and the new
installation carries on exactly where the old one stopped:

```
# Old device: stop first, so everything is saved (never rm -f).
docker stop costos
docker run --rm -v costos:/data -v "$PWD":/out alpine \
  tar -C /data -czf /out/costos-data.tgz .
# New device (same or newer image), before the first docker run:
docker volume create costos
docker run --rm -v costos:/data -v "$PWD":/in alpine \
  tar -C /data -xzf /in/costos-data.tgz
```

`tar` as root keeps the owners and the 0600 of the secret files.

**The backup file** (Settings → Backup) is for when the volume is gone:
a dead SD card can't be copied, so download one now and then (after a
settings change) and keep it on another machine; tick the secrets box
only if that machine is safe. To use it: make a first user with the
setup code on the new installation, Settings → Backup → Restore, review
and apply the settings draft, log in again with the old users. History,
events and earlier revisions are not in it.

**DietPi specifics worth knowing:**

| Topic | DietPi | Consequence for CoSTOS | Rating |
|---|---|---|---|
| Time sync | default: systemd-timesyncd at boot and daily only (mode 2) | chrony, or timesyncd as a daemon or hourly (6.1 step 2): the kernel's "synchronized" status, which the metrics' clock gate reads at the start, stays set. With the daily default a costosd restarted more than about 9 h after the last sync holds the metrics until the next one | 🟢 chrony, mode 4 or 3 |
| Logs | DietPi-RAMlog keeps `/var/log` in RAM | `docker logs` lives under `/var/lib/docker` on the card, not affected; the system journal is lost at a reboot. Counters, alarms and settings are in the state directory | 🟢 |
| `config.txt` | `/boot/firmware/config.txt`, `dietpi-config` edits it too | add the HAT's lines by hand once; `dietpi-config` leaves foreign lines alone | 🟢 |
| `gpio=` lines in `config.txt` | the firmware applies them before Linux; a pin an overlay claims ignores them | none of the HAT's outputs is claimed by an overlay; the bench test's watchdog and PWM steps prove them | 🟢 |
| GPIO group | DietPi may not have the group `gpio` / its udev rules (`ls -l /dev/gpiochip*`) | irrelevant with `--privileged`; matters only for section 7's non-root ways | — |

Two things differ from the native service: the log is `docker logs`
(the journal's priorities from section 5 only apply under systemd), and
there is no systemd watchdog (`WatchdogSec=` is per unit; Docker's
HEALTHCHECK only marks the container unhealthy, it restarts nothing).
Instead costosd's **stall guard** ends the process when no control second
came for 30 s (log line "the control loop hangs; exiting with 70"), and
`--restart unless-stopped` starts it again. The HAT's own watchdog
protects the pump either way.
The **SoC watchdog** is the host's and works the same with Docker (step
4a of 6.3).

### 6.4 The watchdogs: what you do at setup

**Required: only `--restart unless-stopped`** in the `docker run`
(below), which every command in this guide carries. Nothing else: a Pi
running CoSTOS is expected to run for months;
a dead CoSTOS is like a broken solar controller, and with a solar-profile
pump (Wilo PWM2, Grundfos profile C: no signal = stop) it fails safe:

| CoSTOS … | Pump | Worst case | Rating |
|---|---|---|---|
| dead, crashed, Pi off, power cut | no signal (the PWM line at 0 V) → **stops** | **lost yield.** On a long sunny outage the collector could go into stagnation, as in a summer power cut, which the system is built for (expansion vessel, glycol); the reference installation has never stagnated (owner, 2026-12). When CoSTOS is back, the collector emergency stop (130 °C) keeps the pump off until it has cooled, so no steam is pumped | 🟢 safe, only lost yield |
| hung **while the pump runs**, HAT watchdog working | stopped by the HAT within ≈ 7 s | as above | 🟢 |
| hung while the pump runs, **without** the HAT watchdog (JP1 closed, or a heating-profile pump, PWM1: no signal = full speed) | runs on at its last speed | the store overheats towards collector temperature (scalding water at the taps without a mixing valve), at night the pump carries the store's heat out to the roof | 🔴 why the HAT watchdog stays and is tested every night |

So the HAT watchdog is part of the board and needs only JP1 open (its
default). What brings CoSTOS back, and so ends the lost yield:

| Part | Brings back CoSTOS after | Without it | Status |
|---|---|---|---|
| `--restart unless-stopped` | the stall guard's exit, a crash, **a reboot or a power cut**, and CoSTOS's own restart after a settings change that needs one (exit 75) | CoSTOS stays off after any of these, and the pump with it, until someone notices | 🟢 **required**, in every `docker run` here |
| the stall guard (always on in costosd) | a hung control loop: 30 s (needs the restart policy) | CoSTOS stays hung until you restart it | 🟢 built in, nothing to do |
| the SoC watchdog (`RuntimeWatchdogSec=15`) | a hung kernel or Pi: the Pi reboots | the Pi stays hung until you power-cycle it | 🟡 optional, rare |

The three watchdogs, each catching what the others can't:

| Watchdog | Catches | Then | Your part |
|---|---|---|---|
| **The HAT's** (LM393 Schmitt watchdog, HAT-1wire 4.6) | CoSTOS hung or dead, a control second failing, the Pi hung | the pump terminal at 0 V within ≈ 7 s | JP1 open; the bench test; nothing after that: CoSTOS tests it at every start and every night |
| **The stall guard** (costosd, guard.rs) | the control loop hung, the process still alive | CoSTOS exits after 30 s, Docker starts it again | `--restart unless-stopped` in the `docker run` (it is in the command above) |
| **The SoC watchdog** (the Pi's, armed by the host's systemd) | the kernel or the whole Pi hung | the Pi reboots, Docker starts CoSTOS | `RuntimeWatchdogSec=15`, 6.3 step 4a |

**In production, the whole setup** (as root on the DietPi Pi, once;
step 2 is optional, the restart policy in step 3 is not):

```
# 1. The HAT: jumper JP1 open (by eye, before fitting it).

# 2. (optional) The Pi's watchdog, armed by the host's systemd:
mkdir -p /etc/systemd/system.conf.d
printf '[Manager]\nRuntimeWatchdogSec=15\n' > /etc/systemd/system.conf.d/costos-watchdog.conf
reboot
systemctl show -p RuntimeWatchdogUSec      # → RuntimeWatchdogUSec=15s

# 3. CoSTOS with Docker's restart policy (required: it starts CoSTOS
#    after a reboot or power cut, and the stall guard needs it):
docker run -d --name costos --restart unless-stopped --network host \
  --privileged --stop-timeout 20 -v costos:/data \
  ghcr.io/isarrider/costos

# 4. Check:
docker inspect -f '{{.HostConfig.RestartPolicy.Name}}' costos   # → unless-stopped
docker logs costos 2>&1 | grep watchdog    # → self-test ok; next morning: nightly test ok
```

The HAT's watchdog and the stall guard need nothing more: they are on by
default (only `--no-watchdog-test` turns the tests off, so it never goes
into this command). The installation (web address, metrics, PWM
frequency, the 1-Wire map) is in the settings (Settings → Installation
and Sensors), so after the changeover the `docker run` holds only the
volume and the Docker options: no argument after the image name.

Step by step:

| # | When | Do | Check |
|---|---|---|---|
| 1 | Before fitting the HAT | Jumper **JP1 open** (it forces the watchdog on for bench work and makes it useless) | by eye |
| 2 | Bench test (6.2) | `costos-bringup watchdog` (3.1) | every row 🟢: on after ≈ 4.4 s, off ≈ 7.3 s after the last heartbeat, terminal at 0 V with it |
| 3 | Host (6.3 step 4a), *optional* | `RuntimeWatchdogSec=15`, reboot | `systemctl show -p RuntimeWatchdogUSec` → `15s` |
| 4 | Every `docker run` | keep `--restart unless-stopped`; **never `--no-watchdog-test`** outside the bench (it turns off both tests) | the command |
| 5 | First start | wait about 30 s | `docker logs costos 2>&1 \| grep watchdog` → "self-test ok, … off 9.0 s after the last heartbeat"; LED WD on; no red banner on the web page |
| 6 | The morning after | — | `docker logs costos 2>&1 \| grep "nightly test"` → "nightly test ok"; or `costos_watchdog_selftest_age_seconds` below a day |
| 7 | From then on | nothing; look when a banner appears | `costos_watchdog_timeout_seconds` in Grafana: a flat line; a slow drift shows ageing parts |

**The red banners** on every page (they stay until the next test
passes; a restart of CoSTOS tests again at once):

| Banner | Means | Do | Rating |
|---|---|---|---|
| "… never switches off" | a hang would not stop the pump | JP1 open? Then restart; if it repeats, the board (U4, Q15, C18A/B; with the PWM at 100 %: Q5, Q25/Q26) | 🔴 the pump unprotected |
| "… never saw it switch on" / "didn't switch on again" / "off for … while CoSTOS is running" | the pump gets no signal and can't run | the log (failing control seconds?), LED WD, restart; then the board | 🔴 no solar heat |
| "… couldn't read its state (GPIO 20)" | unknown whether the stop works | restart; then the readback (U4B's output, R311) | 🟡 |
| "… switch-off time of N s, outside 3–20 s" | it works, a part drifts | have the board checked (R49/R50, C18A/B) | 🟡 |
| "… not tested for 3 d" | the nightly test found no quiet 10 minutes | nothing wrong yet; a restart tests at once | 🟡 |

### 6.5 After a power cut

What happens when the power goes and comes back (the Pi on its USB-C
supply, the pump on its own mains plug, usually the same circuit):

| Time | What happens | Pump | Rating |
|---|---|---|---|
| Power gone | Pi and HAT off; the pump too if it is on the same circuit | stopped (no power, or no signal: PWM2 = stop) | 🟢 |
| Power back, 0 s | The pump has mains again, the HAT is unpowered or its watchdog off: the PWM line at 0 V | **stays stopped** (no signal) | 🟢 |
| ≈ 30 s | DietPi has booted, Docker starts the container (`--restart unless-stopped`; without it CoSTOS stays off) | stopped | 🟢 |
| + 1 s | costosd: PWM to 0 %, settings, `counters.json`, `alarms.json` (a latched pump inhibit stays), the readers start | stopped | 🟢 |
| + 10–20 s | the watchdog self-test (6.4) | stopped | 🟢 |
| ≈ 1 min after the power came back | the control runs: the pump starts when ΔT ≥ 5 K and the collector is below its emergency limit; a collector that got very hot meanwhile keeps the pump off until it has cooled (no steam pumped) | as the control says | 🟢 |
| seconds to minutes later | NTP syncs; until then the metrics are held and then sent with the right times (6.1) | — | 🟢 |

**What a power cut loses and keeps:**

| | After a power cut | Why | Rating |
|---|---|---|---|
| Settings (with the 1-Wire map), revisions, users, the metrics token | kept | written atomically when they change (temporary file, fsync, rename) | 🟢 |
| Latched alarms and the pump inhibit | kept | written at every change | 🟢 |
| Counters (heat, pump hours, starts, energy) | **up to the last 10 minutes lost** | saved every 10 minutes and at a clean stop | 🟡 a few Wh |
| Metrics of the minutes without power | a gap in Grafana | nothing ran | 🟢 expected |
| Unsent metrics (only if VictoriaMetrics was unreachable at that moment) | **lost** | kept in memory, written to disk only at a clean stop (decided M3: no SD writes all through an outage for a rare case) | 🟡 |
| The web page's history (`/history`) | **empty again** | kept in memory, written to disk only at a clean stop (`history.bin`: an update or a reboot keeps it, a power cut doesn't); VictoriaMetrics / Grafana keep the long-term history | 🟡 |
| Web logins | log in again | sessions live in memory | 🟢 |
| The SD card | normally fine | ext4's journal; CoSTOS writes rarely and atomically; DietPi keeps `/var/log` in RAM. A good card (A1/A2, from a known maker) matters more than anything here | 🟡 a cheap card can still corrupt |

**Nothing to do afterwards.** Check if you like: `docker ps` shows the
container up for a minute, the web page has no red banner. A UPS for the
Pi is not needed (the pump can't run without power anyway). With alarm
mails switched on (ARCHITECTURE 6.7) CoSTOS mails that it started after an
unclean stop, and the event log says so either way.

## 7. Why root, and how it could run without

**What the HAT needs from Linux, and who may use it** (Raspberry Pi OS
ships udev rules for the group `gpio`; on DietPi check whether they are
there, `ls -l /dev/gpiochip*`):

| Resource | Used for | Owner (Raspberry Pi OS; DietPi possibly root only) | As a normal user |
|---|---|---|---|
| `/dev/gpiochip*` | every GPIO line: S1 selects and comparator, heartbeat, readbacks, relay | `root:gpio`, mode 0660 (a udev rule of Raspberry Pi OS); without that rule `root:root` | 🟢 with the group `gpio`; on DietPi possibly a rule to add first |
| `/sys/class/pwm/pwmchipN/export`, then `pwmM/period`, `duty_cycle`, `enable` | the pump's PWM on GPIO 18 | root; Raspberry Pi OS has a udev rule handing them to `gpio`, written for the older chips' path (`…soc/*.pwm…`): whether it covers the Pi 5's RP1 PWM has to be checked | 🟡 to verify on the Pi 5 |
| `/sys/bus/w1/devices/w1_bus_masterN/therm_bulk_read` | starting one conversion on all sensors of a bus at once | root, writable by root only; no rule hands it to a group | 🔴 not writable: the 1-Wire reader falls back to one sensor after the other, about 7 s per round instead of 1 s (works, slower; logged) |
| `/sys/bus/w1/devices/28-…/temperature` | reading the values | readable by everyone | 🟢 |

**Why the shipped setup runs as root.** Each of these files belongs to
root. Root may write them as their *owner*, so it needs no capabilities
at all: the systemd unit drops every capability and makes the rest of
the system read-only (section 5, exposure 2.7). Running as a normal user
would need the files handed to a group first, and the rules for that
differ between the Pi 4 and the Pi 5 and can only be tested on the real
board. Root without capabilities is about as contained as a normal user
here, without that step.

**How it could run without root** (not tested yet: do it at the bench).

*Natively*: a user `costos` in the group `gpio`, and a small script that
runs as root **before** the daemon starts (systemd's `ExecStartPre=+`)
and hands the PWM channel and the 1-Wire triggers to that group. A drop-in
for the shipped unit:

```ini
# /etc/systemd/system/costosd.service.d/user.conf
[Service]
User=costos
SupplementaryGroups=gpio
# Runs as root ("+"), before costosd:
ExecStartPre=+/usr/local/lib/costos/hw-access.sh
```

```sh
#!/bin/sh
# /usr/local/lib/costos/hw-access.sh: give the gpio group the HAT's files.
set -eu
# PWM for GPIO 18: on the Pi 5 the chip with 4 channels, channel 2;
# otherwise pwmchip0, channel 0 (as costos-hal detects it).
chip=/sys/class/pwm/pwmchip0; ch=0
for c in /sys/class/pwm/pwmchip*; do
  [ "$(cat "$c/npwm")" = 4 ] && grep -q "Raspberry Pi 5" /proc/device-tree/model \
    && { chip=$c; ch=2; }
done
[ -d "$chip/pwm$ch" ] || echo "$ch" > "$chip/export"
sleep 0.2
chgrp gpio "$chip/pwm$ch/period" "$chip/pwm$ch/duty_cycle" "$chip/pwm$ch/enable"
chmod g+w "$chip/pwm$ch/period" "$chip/pwm$ch/duty_cycle" "$chip/pwm$ch/enable"
# The 1-Wire bulk conversion triggers.
for t in /sys/bus/w1/devices/w1_bus_master*/therm_bulk_read; do
  [ -e "$t" ] && chgrp gpio "$t" && chmod g+w "$t"
done
```

`sudo useradd --system --no-create-home --groups gpio costos` (on DietPi
first `groupadd --system gpio` and, if `/dev/gpiochip*` is `root:root`, a
rule `SUBSYSTEM=="gpio", KERNEL=="gpiochip*", GROUP="gpio", MODE="0660"`
in `/etc/udev/rules.d/60-gpiochip.rules`), and the
state directory then belongs to `costos` (systemd does that by itself
with `StateDirectory=`). Check: `systemctl status costosd` shows no
"1-Wire without the bulk conversion" line, and `costos-bringup pwm` works
as that user.

*In Docker without `--privileged`*: the container needs the GPIO chips,
and `/sys` writable, which Docker normally mounts read-only. Inside, the
process is still root, but without any capabilities, which is the same
situation as the native unit:

```
docker run -d --name costos --restart unless-stopped --network host \
  $(for d in /dev/gpiochip*; do printf -- '--device %s ' "$d"; done) \
  -v /sys:/sys \
  --cap-drop ALL \
  -v costos:/data \
  ghcr.io/isarrider/costos --hat --shadow http://localhost:11110/
```

Docker's default seccomp profile has to allow the read-only `adjtimex`
for the clock gate; if the log says "can't read the kernel's clock
status", the metrics simply go out at once after a boot.

If AppArmor is active on the Pi (`cat
/sys/module/apparmor/parameters/enabled` says `Y`), Docker's default
profile forbids writes under `/sys`; then add `--security-opt
apparmor=unconfined`.

| Way | Isolation | Effort | Status | Rating |
|---|---|---|---|---|
| Docker `--privileged` | little: root with every capability and every device | none | **chosen for the reference installation** (section 6): the simple way | 🟡 isolation, 🟢 effort |
| Docker with the GPIO chips, `/sys` and no capabilities | like the native unit | one longer command | to try at the bench | 🟢 if it works |
| Native, root without capabilities (shipped unit) | read-only system, only the GPIO chips, exposure 2.7 | install the unit | shipped | 🟢 |
| Native as user `costos` | the same plus a normal user | the drop-in and the script above | to try at the bench | 🟢 if it works, 🟡 more to maintain |

