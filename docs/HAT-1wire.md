# CoSTOS HAT: 1-Wire edition

Status: **rev B, ready to order** (Gemini's KiCad project,
`CoSTOS_HAT_RevB` in [`hardware/hat/onewire`](../hardware/hat/README.md),
checked on 23 Dec 2026; older upload branches have faults, don't order from them:
[HAT-development 4.2](HAT-development.md#42-review-of-geminis-discrete-front-end-branch-costos_hats-d28-d29)).
Not built or tested yet: the [bring-up guide](bring-up.md) tests every
block before the pump is connected. This page describes the 1-Wire
edition **as it will be built**: one Pt1000 input (the collector) and two
1-Wire buses for DS18B20 sensors, one pump output, a relay output (not
fitted on the reference order) and a hardware watchdog. The software for
it is `costos-hal` and the bring-up tool. Which HAT to choose:
[HAT.md](HAT.md); the PT edition, which shares everything except the
sensor inputs: [HAT-PT.md](HAT-PT.md). Why it is built this way, the
dropped alternatives, the single-fault simulations and the earlier
design these docs described until 11 Dec 2026:
[HAT-development.md](HAT-development.md); "Dn" (for example D22) refers
to a decision there.

## 1. Scope

**On the HAT** (low voltage only, 3.3 V / 5 V / ≈ 9.2 V):

- One PWM pump output with its feedback input
- One Pt1000 input (the collector)
- Two 1-Wire buses for DS18x20 sensors
- One control output for an external relay / SSR (not fitted on the
  reference order)
- **No power input** (D18): the Pi is powered by its own USB-C supply and
  the HAT takes about 45 mA from header pins 2/4 (4.9)
- Hardware watchdog that switches the pump output and the relay supply
  off when the software stops
- Protection on every connection that leaves the board, status LEDs

**Not on the HAT, deliberately:**

- **Anything with 230 V.** The pump's mains supply and an optional relay
  or SSR stay off the board (ARCHITECTURE 5.6). The HAT only sends a relay
  a low-voltage control signal.

## 2. Target boards and form factor

| | |
|---|---|
| Boards | Raspberry Pi 4, Raspberry Pi 5; Raspberry Pi 3 B / B+ should work (untested, see below) |
| Size | Raspberry Pi HAT: 65 × 56.5 mm, 4 × M2.5 mounting holes matching the Pi |
| Header | 40-pin female header, 8.5 mm body (C2977589) on 11 mm standoffs: about 11 mm between the boards. Enough for the reference installation's **passive** cooler (decided 1 Dec 2026); a Pi 5 Active Cooler needs the height checked, or the tall stacking header of D16 |
| Connectors | Field connections on the left and bottom edges, fixed 3.5 mm screw terminals (see 7) |
| Component height | Low enough for a standard enclosure; the screw terminals are the tallest parts |
| ID EEPROM | None on rev B; pins 27/28 stay free (D6) |

### Mockup

Top view to scale. The placement shows that everything fits; the real
layout is done in KiCad.

![HAT mockup, top view](img/hat-mockup.svg)

On a Pi 5, top and side view: the HAT covers the left 65 mm, Ethernet and
USB stay free, sensors leave to the left and the pump cable to the front.
Heights are approximate and get fixed in KiCad.

![Pi 5 with the CoSTOS HAT, top and side view](img/pi-hat-assembly.svg)

A complete installation with the 1-Wire edition: 1 Pt1000 on the
collector, 7 DS18B20 on two daisy-chained buses and the PWM pump (sensor
names from the [reference installation](installation.md#sensors-and-outputs-in-use)).
The pump must have a PWM input in the solar profile
([Pump requirement](ARCHITECTURE.md#pump-requirement-safety)).

![Wiring of a complete installation, 1-Wire edition](img/wiring-1wire-edition.svg)

### Raspberry Pi 3

The Pi 3 B and B+ have the same 40-pin header, HAT size and mounting holes,
and the same PWM, SPI and 1-Wire blocks as the Pi 4, so the HAT and the
software should work unchanged. **Untested**: it gets checked in bring-up
([bring-up](HAT-development.md#6-bring-up-plan-rev-a)) if a Pi 3 is at hand. For someone with a spare Pi 3 it is the cheapest
way in: the HAT is then the only purchase.

| | Pi 3 B / B+ | Pi 4 / Pi 5 |
|---|---|---|
| 40-pin header, HAT size, mounting holes | 🟢 same | 🟢 |
| PWM (GPIO 18/19), SPI, 1-Wire, GPIO edge events | 🟢 same as the Pi 4, same overlays (6) | 🟢 |
| CPU and RAM for CoSTOS (1 Hz loop, web UI, local buffer) | 🟢 1 GB is plenty | 🟢 |
| Power | 🟡 **micro-USB**, 5.1 V 2.5 A supply, not USB-C | 🟢 USB-C |
| Ethernet | 🟡 100 Mbit (B), ≈ 300 Mbit (B+): plenty for the metrics | 🟢 Gigabit |
| Tall spacers (D16) | 🟢 fit, with more air than needed | 🟢 |
| Software | 🟢 the same 64-bit build (aarch64) | 🟢 |

Not the Pi 3 A+: it has no Ethernet, and CoSTOS uses no Wi-Fi. Older
boards (Pi 2, Pi 1 B+) have the header but too little CPU and RAM, and are
not considered.

## 3. Block diagram

Rev B as built (Gemini's KiCad project, upload of 12 Dec 2026; the
sheet numbers are its schematic sheets):

```
                40-pin header (J1)
 ┌──────────────────┼──────────────────────────────────────────────────────────┐
 │  5 V (pins 2/4) ─► +5V_HAT: bulk 44 µF, PWR LED                    sheet 06 │
 │  3.3 V (pins 1/17) ─► +3V3; RC filter ─► +3V3_ANA (S1, watchdog thresholds) │
 │                                                                             │
 │  +5V_HAT ─► LM393 oscillator + charge pump ─► +V_DRV ≈ 9.2 V       sheet 02 │
 │                 └─► Q25 (on only with WD_OK, D33) ─► +V_DRV_WD              │
 │                                                                             │
 │  GPIO 18 ─► Q4 · Q5 (AND WD_OK) ─► Q8 ─► Q6 / Q7 ─► 200 Ω ─► J2 PWM  sheet 05│
 │  GPIO 6  ◄─ 10 k / 10 k + clamp ◄───────────────────────────┘  (readback)   │
 │  GPIO 23 ◄─ 2.35 k, 22 k pull-up, 10 nF, clamps ◄──────────── J2 FB         │
 │                                                                             │
 │  GPIO 24 heartbeat ─► diode pump ─► C18 ─► U4A ─► Q12: +5V_REL      sheet 03 │
 │                                      └──► U4B ─► GPIO 20 (low = on),        │
 │                                                  Q15 ─► WD_OK, LEDs WD/FAULT│
 │  GPIO 25 ─► Q10 (limit 130 mA, Q11) ─► J4 REL1 (not fitted here)  sheet 05 │
 │                                                                             │
 │  GPIO 27/12/16/13 select ─► ramp + comparator U1 ─► GPIO 22 ◄─ J6 PT1 sh. 01│
 │  GPIO 4, 17 ─► 2N7002 level shifters ─► 5 V buses ─► J6 1W-A, 1W-B  sh. 04  │
 └─────────────────────────────────────────────────────────────────────────────┘
```

### Schematics (rev B, as ordered)

**[CoSTOS_HAT_RevB-schematic.pdf](hardware/CoSTOS_HAT_RevB-schematic.pdf)**
is exported from Gemini's KiCad project by the CI job "HAT schematics"
(KiCad 9, `tools/hw/export_schematics.sh`; every sheet also as SVG on the
branch `hat-schematics`). It is the reference for every part and net;
what each part is for: [section 12](#12-every-part-and-what-it-is-for).
Gemini draws each part on its own with net labels rather than wired
together, so the sections below sketch how each block is connected. The
Gemini also drew an all-Pt1000 variant on the same blocks, not ordered (D31):
[CoSTOS_HAT_AllPt1000-schematic.pdf](hardware/CoSTOS_HAT_AllPt1000-schematic.pdf).

The drawn diagrams of the earlier design (H3 driver, transistor doubler,
capacitor watchdog: `img/hat-sch-*.svg`) describe what these docs planned
until 11 Dec 2026; they are kept with that design in
[HAT-development 11](HAT-development.md#11-the-documented-design-until-11-dec-2026).

## 4. Functions

### 4.1 PWM pump output

Schematic sheet 05.

- **One output, PUMP1** (solar pump), terminal J2 **PWM, GND, FB** in
  the pump cable's order (brown, blue, black). A second pump position
  exists only as unfitted footprints (D2).
- **The driver: a watchdog AND, a pre-driver and a push-pull pair**
  (Gemini's class-B stage; D22, D24, D33):

  ```
                         +V_DRV_WD (≈ 9.2 V, only while WD_OK is up: Q25, 4.7)
                           │
                  R36 4.7k ┤
                           ├── Q8 S8550 (PNP pre-driver) ──┬── R37 2.2k ── GND
                  R35 4.7k │      emitter on +V_DRV_WD     │ PWM_NODE_DRV
   PWM1 (GPIO 18)           │                               ├─► Q6 MMBT3904 (to +V_DRV_WD) ─┐
     │ R7 100k to GND       │                               └─► Q7 S8550   (to GND)        ─┤
     └ R33 10k ─► Q4 MMBT3904 (PWM switch)                                  PWM_PUSH_OUT ───┤
                    │                                  D4 to +V_DRV_WD, D5 to GND (1N4148W) ┤
   WD_OK ─────────► Q5 AO3400A (watchdog switch) ── GND                                     │
                                                    R9A 100 Ω ── R9B 100 Ω ────────► J2 PWM │
                                                    R38 4.7k to GND; D12 LED + R22 2.2k      │
                                                    R31 10k / R32 10k + D18 to 3.3 V ─► GPIO 6
  ```

  **How it works:** only while PWM1 is high **and** WD_OK is up do Q4
  and Q5 conduct; the current through R35 turns the PNP Q8 on, which
  lifts PWM_NODE_DRV to +V_DRV_WD; Q6 follows it as an emitter follower
  and drives the terminal high. Otherwise R36 holds Q8 off, R37 pulls
  PWM_NODE_DRV to ground, and Q7 pulls the terminal low. Q6 and Q7 share
  one base node, so they can't both conduct (no shoot-through). R7 holds
  GPIO 18 low while the Pi boots.
- **Two watchdog layers** (D24, D33): Q5 breaks the AND, and Q25
  switches the whole stage's supply (+V_DRV_WD, 4.7). With the watchdog
  off the terminal is at 0 V even with any one transistor shorted
  (simulated part by part, [HAT-development 10](HAT-development.md#10-single-faults-on-the-board-simulated-2026-12-10)).
- **Levels** (Gemini's ngspice deck, a normal pump input of 2.2 kΩ):
  high **7.6 V** at J2 (+V_DRV 9.2 V), low below 1 V; the pump needs at
  least 4 V high and accepts up to 24 V. Edges about 0.3 µs, below the
  T/500 rule up to 4 kHz (0.5 µs).
- **Protection:** R9A + R9B (200 Ω, two 1206 resistors) limit a shorted
  cable to about 46 mA (≈ 0.2 W in each), D4/D5 clamp what comes back on
  the cable into the supply and ground, R38 defines the terminal with no
  pump connected.
- **Readback on GPIO 6** (pin 31): R31 10 kΩ / R32 10 kΩ from the
  terminal, D18 clamps to 3.3 V: about 3.7 V when high (a clear high for
  the Pi), ≈ 0.05 mA into D18. CoSTOS compares it with the command every
  second; a terminal high at 0 % for 5 s or one that never matches for
  10 s trips the outputs off for good (ARCHITECTURE 6.2, "the trip").
  R31 was 22 kΩ until D33: its 2.3 V high was too close to the Pi's
  2.0 V threshold to see a stuck output for sure.
- **LED D12** (PUMP1) with R22 2.2 kΩ sits on the terminal: what really
  leaves the board, brighter = faster.
- **Frequency** settable in software, default 500 Hz, range 100–4000 Hz
  ([ARCHITECTURE 5.3](ARCHITECTURE.md#pwm-frequency-settable-per-output)).
- **With a heating-profile pump** (PWM1: no signal = full speed) the
  output alone can't stop it; such a pump needs REL1 cutting its mains
  (4.5), which the reference installation doesn't use.

### 4.2 Pump feedback input

Schematic sheet 05.

- J2's FB pin → **R12A ∥ R12B (2.35 kΩ)** → GPIO 23 (pin 16), with
  **R11 22 kΩ** pull-up to 3.3 V (the pump's open collector pulls it
  down), **C9 10 nF** to GND (≈ 720 Hz with the pull-up, enough for the
  pump's 75 Hz) and **D17 / D30** (1N4148W) clamping to 3.3 V and GND.
- A swapped PWM wire (≈ 7.6 V) or even 24 V on FB only pushes a few mA
  through 2.35 kΩ into D17; nothing reaches the GPIO above 3.3 V + a
  diode.
- Optional in software; an unconnected input reads constant high and is
  ignored. CoSTOS reads it but doesn't check it yet (ARCHITECTURE 6.2).

### 4.3 Pt1000 input

Schematic sheet 01.

- **A discrete front end for PT1, the collector** (D28–D30), the same
  on both editions (the PT edition has four of the selected paths):

  ```
   +3V3_ANA ─ R101A..D (4 × 1.00 kΩ) ─┬─ J6 PT1+ ── Pt1000 + cable ── J6 PT1− ─ R105A ∥ B (50 Ω) ─ Q1 ─ AGND
                     (PT1_V_DIV)      ├─ R102 1.00 kΩ                        ─ Q2  ─ AGND
                                      ├─ R116A + (R116B ∥ C) = 1.50 kΩ        ─ Q24 ─ AGND
                                      ├─ R103A + R103B       = 2.00 kΩ        ─ Q3  ─ AGND
                                      └─ R104 10 kΩ ─ C103 100 nF, D8/D8B clamps ─► U1A (LM393) + input
                                       0.44–1.58 V ramp, 72 Hz (U1B, C101/C102; TP3) ─► U1A − input
                                                              U1A output, R110 4.7k pull-up ─► GPIO 22
  ```

  GPIO 27 / 12 / 16 / 13 switch exactly one path at a time (Q1 the
  sensor, Q2 / Q24 / Q3 the references; N-MOSFETs to AGND). The divider
  gives 0.66 V (1.0 kΩ), 0.90 V (1.5 kΩ), 1.10 V (2.0 kΩ) and 0.69–0.95 V
  for the Pt1000 between 0 and 150 °C, all inside the ramp's 0.44–1.58 V.
  U1A compares it with the ramp, so GPIO 22 is high for a share of each
  period that grows with the voltage. U1 runs from +5V_HAT; its output,
  the divider and the ramp's thresholds hang on +3V3_ANA.
  `costos-hal` measures it from kernel edge timestamps, calibrates on the
  three 0.1 % references every few seconds (so the ramp's shape and the
  comparator's offset cancel) and converts with `costos-pt1000`. The 50 Ω
  in the sensor's return path (a current limit if PT1− is shorted to a
  supply) is known and subtracted in software (ARCHITECTURE 5.1).
- **Accuracy:** noise 0.10–0.17 K (simulated), stable after the
  reference calibration; the collector needs stability to ±0.5 K and
  ±2 K absolute, and its 8 K mounting error is taken by the offset anyway
  ([ARCHITECTURE 5.1, accuracy budget](ARCHITECTURE.md#accuracy-budget)).
- **Protection:** C106 / C105 (100 nF) at both terminal pins, R104
  10 kΩ and D8 / D8B (clamps to +3V3 and AGND) in front of the comparator; TVS footprints
  D101A/B (PESD24VL1BA) are not fitted (D29).
- **The collector needs a Pt1000:** the cable to the roof usually has only
  two wires, which is exactly what a Pt1000 needs. A DS18x20 would need
  three (normal powered mode) and only goes up to 125 °C. The cable's
  resistance shows up as a small fixed offset (about 0.25 K for 20 m of
  0.75 mm²), corrected by the per-sensor calibration value.
- One Pt1000 input only (D3): whoever needs more, for example a flow
  line that can pass 125 °C after a stagnation day, takes the PT edition.

### 4.4 1-Wire buses

Schematic sheet 04.

- **Two independent buses** on the kernel's `w1-gpio` driver: bus A on
  GPIO 4 (pin 7, S2–S5, the control), bus B on GPIO 17 (pin 11, S6–S10,
  measured only). A short on one bus takes out only that bus.
- **A 5 V bus with level shifters** (Gemini's design; D34 asked for the
  5 V supply, rev B runs the data line at 5 V too). Per bus (A; B the
  same with Q20, D29, D32, R404, R407, R409, R403, C26, D27/D28, D35):

  ```
   GPIO 4 ──┬── R408 10k to 3.3 V
            └── Q19 2N7002 (source; gate V_G_1W ≈ 3.9 V) ── DQ_INT ── R401 100 Ω ─► J6 DQ
                                                              │
                                        R406 2.2k to the bus's 5 V; D24 / D25 clamps
   +5V_HAT ─► D26 SS14 ─► bus 5 V, held ≤ 5.36 V by D31 (TL431) ─► R402 100 Ω ─► J6 5V
                                                       C25 100 nF, LED D34 (R410 4.7k)
  ```

  The 2N7002 passes a low both ways and isolates the Pi's 3.3 V from the
  bus's 5 V; R405 1.5 kΩ, D23 and C24 make its gate voltage (3.3 V + one
  diode). D26 blocks a reverse voltage, the TL431 clamps anything pushed
  in from the field to 5.36 V, and R402/R401 (100 Ω) limit a shorted
  sensor cable to about 50 mA.
- **Sensors run in normal powered mode** (5V, DQ, GND), never parasite.
- **Cable reach** (Gemini's simulation, 75 pF/m boiler cable): the Pi
  sees a clean high at the read slot up to about 90 m; the reference
  installation needs well under 30 m per bus. The 2.2 kΩ pull-up to 5 V
  is what makes long cables work, compared with 4.7 kΩ to 3.3 V.
- **Protection tested in simulation:** a shorted VDD (≈ 48 mA through
  R402), 12 V on DQ or on VDD (clamped, the Pi side stays at 3.3 V).
- **No DS2482 on rev B.** D4 planned an unfitted DS2482 footprint as a
  fallback for very long buses; Gemini's rev B doesn't have one, and the
  I²C pins 3/5 are not connected. The 5 V bus with 2.2 kΩ pull-ups reaches
  about 90 m in simulation, so the fallback isn't needed for the
  reference installation.

### 4.5 Relay output REL1 (not fitted on the reference order)

Schematic sheet 05.

- **Q12** (AO3401A) switches +5V_HAT to **+5V_REL** while the watchdog's
  first stage (U4A, 4.6) says "on": without a heartbeat the relay supply
  is off within about 6 s, whatever the GPIO does.
- GPIO 25 (pin 22) → **R15 10 kΩ** → **Q10** (AO3400A, low side), **R16
  100 kΩ** holds the gate low while the Pi boots.
- **Current limit ≈ 130 mA:** Q10's source returns through R501A ∥
  R501B (5 Ω); at 0.65 V across them **Q11** (MMBT3904) pulls Q10's gate
  down, so a shorted relay wire can't overload the Pi's 5 V (123 mA in
  Gemini's simulation).
- **D6** (SS14) catches a relay coil's flyback, **D7** with R17 2.2 kΩ
  shows the output on. Terminal **J4: +5V (switched), OUT**.
- Load: a DIN-rail SSR with a 4–32 V DC input (e.g. Finder
  77.01.9.024.8050) or a 5 V relay coil up to about 100 mA.
- **Not fitted on the reference order** (11 Dec 2026): the pump is
  permanently powered and stopped over PWM only (D15), so `fab.py` leaves
  Q12, R15, Q10, Q11, R501A/B, D6, D7, R17 and J4 off; the footprints
  stay, R16 keeps GPIO 25 low. REL2 exists only as R19 (GPIO 5 held low).

### 4.6 Hardware watchdog

Schematic sheet 03.

**A capacitor that only the heartbeat keeps charged, read by two
Schmitt triggers** (Gemini's design; D24's idea, the timing from D33):

```
 GPIO 24 ─ R301 4.7k ─┬─ C16 100 nF to GND (low-pass ≈ 340 Hz: a 1 kHz loop arrives too weak)
                      └─ C17 1 µF ── C19 1 µF ─┬─ D20 from GND
                                               └─ D19 ─► WD_VCAP: C18A ∥ C18B (2 × 22 µF, ≈ 38 µF under DC bias), R49 ∥ R50 (235 kΩ) to GND
 WD_VCAP ─► U4A (LM393, threshold from +3V3_ANA, hysteresis) ─► WD_REL_N ─► Q12 gate (relay supply, 4.5)
         └► U4B (LM393, the same)  ─► WD_RB (R311 10k to 3.3 V) ─► GPIO 20, low = on
                                       ├─ D3 green "WD" (R305 1.5k from 3.3 V), lit when on
                                       ├─ Q23 ─► D36 red "FAULT" (R314 2.2k from 5 V), lit when off
                                       └─ R312 ─► Q15 S8550 ─► WD_OK (R313 100k to GND) ─► Q5, Q26
```

- CoSTOS toggles **GPIO 24 at 20 Hz** from a task that runs only while
  the last control second succeeded less than 1 s ago. Each edge pumps a
  little charge through the two series capacitors and D19 into C18; the
  drain resistors empty it all the time.
- **Times** (Gemini's real-time simulation, exact parts, re-run here):
  **on 4.4 s** after the heartbeat starts; after it stops the **relay
  supply goes off after 6.2 s, WD_OK after 7.3 s**. A program stuck in a
  1 kHz loop can't hold it on (C18 stays at 0.7 V, far below the 1.54 V
  threshold). CoSTOS accepts on within 10 s and off within 3–20 s.
- **No single part keeps it on:** two coupling capacitors in series, two
  drain resistors in parallel, two comparators; the relay stage switches
  off first.
- **Readback GPIO 20** (pin 38, low = on). CoSTOS tests the whole chain
  at every start and **every night** (00:00–03:00 UTC, the pump at 0 % for
  10 minutes; given up at once when the pump is needed): heartbeat
  stopped, the timeout measured, heartbeat on again. A failed test trips
  the outputs off for good and shows a red banner (bring-up 6.4).
  The daemon's test runs with the PWM at 0 %, so it can't see a shorted
  Q5; the bring-up test (`costos-bringup watchdog`, PWM 100 %) can.
- **LEDs:** D3 green "WD" (outputs enabled), **D36 red "FAULT"**
  (watchdog off: CoSTOS stopped or hung, or the board not yet armed).
  Both are driven by the watchdog itself, not by software (11 Dec 2026:
  kept).
- **Bench:** pads JP1 (not fitted) connect WD_VCAP to 3.3 V to force the
  outputs on for bench tests only; TP4 is WD_VCAP for a scope.
- **Why it matters:** the pump is permanently powered (D15), so this
  circuit is the only hardware path that stops it; the Pi's own watchdog
  and the stall guard bring CoSTOS back, this one stops the pump
  meanwhile.

### 4.7 Power: from the Pi (D18)

Schematic sheets 02 and 06.

The HAT has **no power input**: it takes 5 V from header pins 2/4 and
3.3 V from pins 1/17, behind the Pi's own input protection.

| Rail | Made by | Feeds |
|---|---|---|
| **+5V_HAT** | J1 pins 2/4, C2A ∥ C2B (44 µF) + C601, LED D2 "PWR" (R1 2.2k); TP1 | charge pump (U3, Q17/Q18), 1-Wire buses, the comparators U1 and U4, relay supply Q12, LEDs PWR and FAULT |
| **+3V3** | J1 pins 1/17, C602; D9 (TL431, R605/R606) clamps it at 3.67 V, R604 (4.7 kΩ) a small load | 1-Wire Pi-side pull-ups, the clamps D8, D17, D18, D23, the watchdog readback and WD_OK (Q15), LED WD |
| **+3V3_ANA** | +3V3 through R602 10 Ω, C604 10 µF + C603 100 nF (−36 dB at 100 kHz) | the S1 divider (R101A–D), U1's output pull-ups (R110, R111) and ramp thresholds, the watchdog thresholds (R320, R323) |
| **+V_DRV** | charge pump: U3A (LM393) oscillator ≈ 60 kHz (R58 15 kΩ, C20 1 nF), CMOS pair Q17/Q18 switching C22 4.7 µF, D21/D22 (SS14) into C23 10 µF; R60A ∥ B (50 Ω) damps Q17's supply; LED D33 (R61 10k); TP2 | Q25 only |
| **+V_DRV_WD** | **Q25** (AO3401A) from +V_DRV, gate pulled up by R62 100 kΩ, pulled down by **Q26** (AO3400A) from WD_OK through R63 1 kΩ (D33) | the pump output stage (4.1) |

- **+V_DRV ≈ 9.2 V** with the output stage running, 9.7 V with it
  switched off (Gemini's deck). The pump sees ≈ 7.6 V, against the 4 V it
  needs; the charge pump runs all the time, independent of the software.
- **If the charge pump stops**, +V_DRV falls to about 4.4 V (5 V through
  the two diodes): the pump runs weakly or not, and the "no circulation"
  alarm sees it.
- **AGND** (the S1 front end's ground) meets GND at one point, NT1, near
  J1's ground pins.
- **Supply:** the official Raspberry Pi USB-C supply (27 W for the Pi 5,
  15 W for the Pi 4) or an equivalent; no phone chargers or long, thin
  USB cables. DIN-rail builds: a 5 V DIN-rail supply through a short
  USB-C lead (a Pi 5 on a lead without power delivery needs
  `PSU_MAX_CURRENT=5000`).

### 4.8 Status LEDs

The LEDs are CoSTOS's only local display. All of them are driven by the
hardware and show the real state even if the software is wrong.

| LED | Colour | Driven by | Shows | Current |
|---|---|---|---|---|
| D2 PWR | green | +5V_HAT, R1 2.2 kΩ | the HAT has power | ≈ 1.3 mA |
| D33 V_DRV | green | +V_DRV, R61 10 kΩ | the charge pump runs | ≈ 0.7 mA |
| D3 WD | green | U4B, R305 1.5 kΩ from 3.3 V | heartbeat seen, outputs enabled | ≈ 0.65 mA |
| **D36 FAULT** | **red** | Q23 from U4B, R314 2.2 kΩ from 5 V | watchdog off: CoSTOS stopped, hung, or not started yet | ≈ 1.4 mA |
| D12 PUMP1 | green | the J2 terminal, R22 2.2 kΩ | what reaches the pump: off = stop, brighter = faster | up to ≈ 2.5 mA × duty |
| D34 / D35 1W-A / 1W-B | green | each bus's 5 V, R410/R411 4.7 kΩ | the sensor supply is there (off: shorted or clamped bus) | ≈ 0.6 mA |
| D7 REL1 | green | relay output | not fitted on the reference order | |

Alarms otherwise go to the web page, the metrics and (optionally) MQTT.
The LEDs face up; a closed enclosure needs a window above them.

### 4.9 Power budget

Gemini's estimate for rev B (sheet 06 report), at 5.05 V:

| Consumer | Rail | Current |
|---|---|---|
| Charge pump and output stage | 5 V | ≈ 22 mA |
| 1-Wire buses, 10 DS18B20 converting | 5 V | ≈ 15 mA |
| REL1 with a 5 V relay coil (not fitted on the reference order) | 5 V | ≈ 67 mA |
| S1 front end, watchdog, pull-ups, LEDs | 3.3 V | ≈ 7 mA |

| Situation | Current from the Pi's 5 V | Power | Rating |
|---|---|---|---|
| Reference order (no REL1) | ≈ 45 mA | ≈ 0.25 W | 🟢 |
| With REL1 and a relay coil | ≈ 110 mA | ≈ 0.55 W | 🟢 |

Next to the Pi 5 itself (roughly 2.5–3 W idle) the HAT is a small part
of the controller's consumption. Bring-up measures it (6.2 step 8).

## 5. Pin assignment

**RevB**, from its netlist (`CoSTOS_HAT_RevB.net`, connector J1). The same
on the Raspberry Pi 3, Pi 4 and Pi 5; only the PWM chip and channel
behind GPIO 18 differ, which `costos-hal` detects. The constants are in
`crates/costos-hal/src/pins.rs`.

| Function | Header pin | GPIO | Direction | Pi 5 note |
|---|---|---|---|---|
| 1-Wire bus A (S2–S5) | 7 | 4 | 1-Wire | |
| 1-Wire bus B (S6–S10) | 11 | 17 | 1-Wire | |
| PWM 1 (pump) | 12 | 18 | out, hardware PWM | RP1 PWM0 channel 2 (Pi 3/4: PWM0 channel 0) |
| S1 sensor select (Q1) | 13 | 27 | out, high = selected | |
| S1 comparator (duty) | 15 | 22 | in, both edges | |
| Feedback 1 | 16 | 23 | in | |
| Heartbeat | 18 | 24 | out, 20 Hz | |
| Relay 1 | 22 | 25 | out | |
| Relay 2 (spare, pull-down only) | 29 | 5 | out, held low | |
| PWM readback 1 | 31 | 6 | in, both edges | |
| S1 reference 1.0 kΩ (Q2) | 32 | 12 | out | |
| S1 reference 2.0 kΩ (Q3) | 33 | 13 | out | |
| S1 reference 1.5 kΩ (Q24) | 36 | 16 | out | |
| Watchdog readback | 38 | 20 | in, low = on | |
| 5 V (Pi → HAT) | 2, 4 | | | |
| 3.3 V | 1, 17 | | | |
| GND / AGND | 6, 20, 25, 30, 34, 39 / 9, 14 | | | |

**Changed from rev A:** GPIO 16 is now the 1.5 kΩ reference select, not
Feedback 2; SPI (pins 19/21/23/24) is unused; there is no PWM 2
(GPIO 19), readback 2 (GPIO 26) or ID EEPROM (pins 27/28). GPIO 27, 12,
13 and 22 are new.

## 6. Raspberry Pi configuration

What has to be enabled on the Pi for the HAT. The CoSTOS installer will
set this up; listed here so it can be checked by hand.

**`/boot/firmware/config.txt`** (RevB)

```ini
# Two 1-Wire buses for the DS18x20 sensors (external pull-ups on the HAT;
# no "pullup" parameter, which would mean parasite power)
dtoverlay=w1-gpio,gpiopin=4
dtoverlay=w1-gpio,gpiopin=17

# Outputs the firmware drives low at power-on, long before Linux and
# CoSTOS run (see the note below the block):
#   24 heartbeat (low and still = the watchdog stays off)
#   25 REL1, 5 REL2 spare (low = relay / SSR off)
#   27, 12, 16, 13 the four S1 selects (low = none selected)
gpio=24,25,5,27,12,16,13=op,dl
# PWM output readback: input with pull-down
gpio=6=ip,pd
# Watchdog readback (pulled up on the HAT, low = watchdog on), S1
# comparator, pump feedback
gpio=20,22,23=ip,np

[pi3]
# Same as the Pi 4 (untested on the Pi 3)
dtoverlay=pwm-2chan,pin=18,func=2,pin2=19,func2=2
dtparam=audio=off

[pi4]
# Hardware PWM on GPIO 18 (the overlay also sets up 19, unused on RevB)
dtoverlay=pwm-2chan,pin=18,func=2,pin2=19,func2=2
# The Pi 4's analog audio uses the same PWM hardware
dtparam=audio=off

[pi5]
# RP1 PWM0 channel 2 on GPIO 18 (check with `pinctrl get 18`, bring-up 6.2)
dtoverlay=pwm

[all]
```

**Why the `gpio=…=op,dl` line.** From power-on until CoSTOS has opened
its pins, the Pi's firmware and Linux own them for 20–60 s; a GPIO left as
an input floats or follows its default pull. This line makes the
firmware set them as outputs, driven low, in the first second of the boot,
so the board sits in its safe state the whole time:

| GPIO | Function | Low means | Without the line | Rating |
|---|---|---|---|---|
| 24 | Heartbeat to the watchdog (4.6) | no edges: the watchdog stays off, so PUMP1 and the relay supply stay off | still safe: the heartbeat is AC-coupled, so only a 20 Hz toggle can switch the watchdog on; a stuck level never does | 🟢 belt and braces |
| 25 | REL1 (4.5): an external SSR or 5 V relay, e.g. a cut-off relay for a heating-profile pump or a valve; **not fitted on the reference order** | relay off | still safe: R16 (100 kΩ) pulls the gate low, and the relay supply is off until the watchdog is on | 🟢 belt and braces |
| 5 | REL2: only a spare position, nothing on it but R19 (pull-down) | — | nothing happens | 🟢 kept for a later REL2 |
| 27, 12, 16, 13 | S1 path selects (4.3) | no path selected | two paths could be on at once: a wrong reading for a few seconds, no harm | 🟢 |

GPIO 18 (PWM) is not in the line: the PWM overlay takes it over, and R7
(100 kΩ) holds it low until then. In short, every output on the HAT is
safe on its own when its pin is not driven; the config line only shortens
the time anything depends on those resistors.

**Not needed:**

- No SPI on RevB (rev A needed `dtparam=spi=on` for the MAX31865).
- No I²C: pins 3/5 are not connected on rev B (no DS2482, 4.4).
- No overlays for the feedback inputs, the PWM readback or the S1
  comparator: they are read as GPIO edge events with kernel timestamps
  through the GPIO character device.
- With the ID EEPROM fitted later (D6), the overlays above could be
  loaded automatically.

**Also on the system side:**

- **Docker (the chosen setup):** the container runs `--privileged` as
  root and reaches `/dev/gpiochip*`, `/sys/bus/w1` and `/sys/class/pwm`
  that way; no service user, no groups (Dockerfile, bring-up 6.3). No
  `spidev`: since rev B, S1 is read as GPIO edges, not over SPI.
- *Natively* (bring-up 5 and 7): the same three, as root without
  capabilities, or as a user in the group `gpio` with the PWM channel and
  the 1-Wire triggers handed to it first.
- The SoC hardware watchdog is armed by the **host's** systemd
  (`RuntimeWatchdogSec=15` in a drop-in under `/etc/systemd/system.conf.d/`, bring-up 6.3
  step 4a), in addition to the HAT's own watchdog; Docker or not makes no
  difference.

## 7. Field connectors

Rev B has **13 terminal positions on three fixed 3.5 mm screw terminal
blocks** (8 + 3 + 2), on two edges (Gemini's placement, 11 Dec 2026):

- **Left edge: J6**, 8 positions: PT1+ PT1− · 1W-A 5V DQ GND · 1W-B 5V
  DQ GND (DORABO DB125, C5184954).
- **Front (bottom) edge, from the left: J2 PUMP1** (PWM GND FB, KF350
  3-pole) and **J4 REL1** (+5V REL, KF350 2-pole; not fitted on the
  reference order, 4.5). There is no power terminal (D18), and no PUMP2 or
  REL2 position on rev B.
- The top edge holds the 40-pin header. The right edge carries the LED
  column (4.8); on the Pi, the USB and Ethernet sockets sit next to it.

The planning below (option B, D17) put PUMP1 on the left edge too; rev B
keeps it on the front edge next to REL1, which is still clear of the
USB-C plug.

**Where the field terminals go (decided: B, D17).** With the Pi powered
over USB-C (D15) the USB-C cable leaves at the front edge. Moving PUMP1 to
the left edge puts all wiring that is normally used on one side and
leaves the front to the USB-C plug and to REL1, which option A doesn't
use. (The drawing still shows the PWR terminal, dropped later by D18.) The three arrangements compared (1-Wire edition):

![Three terminal arrangements on a Pi 5](img/hat-edge-options.svg)

Fixed means one block per connector, soldered to the board, with the
cable screwed straight into it. Pluggable terminals (a soldered socket and
a removable screw plug) would let the HAT come off without undoing any
wire, but cost about €4 more per board; for a controller that stays in its
cabinet that isn't worth it (D10). To swap the Pi or the HAT, label the
wires and unscrew them.

![Pluggable versus fixed screw terminal, side view](img/terminal-types.svg)

All labelled on the silkscreen:

| Connector | Pins | Function |
|---|---|---|
| J2 PUMP1 | PWM, GND, FB | pump 1 signal cable (brown, blue, black) |
| J6 PT1 | PT1+, PT1− | Pt1000 sensor 1 (collector); no polarity, wires in any order |
| J6 1W-A, 1W-B | 5V, DQ, GND | DS18x20 sensors (5 V supply, D34) |
| J4 REL1 | +5V, REL | relay / SSR 1, optional (not fitted on the reference order): cut-off relay (option C), heating-profile pump, valve |

### 7.1 Silkscreen: wiring instructions on the board (D21)

The board carries as much wiring information as fits, so it can be wired
without the docs open. Silkscreen is free on both sides at JLCPCB, so this
costs nothing. Rules: text at least 1 mm high with a 0.15 mm line (most of
it 1.2–1.4 mm), nothing printed over pads or under terminal bodies.

**What rev B prints** (upload of 21 Dec 2026, rendered from the board
file's silkscreen layers with KiCad 7; HAT-development 4.2):

| Where | What is printed | Read when | Readability |
|---|---|---|---|
| Top, at each terminal | Pin names at every pin (PT1+ PT1−, 5V DQ GND twice, PWM GND FB, +5V REL) and the block names PT1, 1W-A, 1W-B | while wiring, HAT on the Pi | 🟢 the most useful text |
| Top, at the LEDs | PWR, WD, FAULT, V_DRV, PUMP, 1W-A, 1W-B and REL (D7, not fitted on this order) next to each LED (4.8) | any time, HAT on the Pi | 🟢 |
| Top, by the header | "CoSTOS 1-Wire HAT rev B 2026-12", so the revision shows with the HAT on the Pi (21 Dec) | any time | 🟢 |
| Top, everywhere | The reference of every part (D2, R31, TP1–TP5, JP1, …), small. On this dense board many sit nearer a neighbour than their own part (about 70 of 186; HAT-development 4.2, 21 Dec): with a reference, find the part with the [interactive BOM](ibom/CoSTOS_HAT_RevB_ibom.html) (bring-up), not by the nearest text | bring-up, fault finding, with section 12 | 🟡 small, partly ambiguous |
| Bottom | Board name and URL, the J6 and J2 pinouts with levels, every GPIO with its use, TP1–TP5 with their expected values, what each LED means (1.0 mm text) | before mounting, or with the HAT off | 🟡 hidden once on the Pi |
| Bottom, lower left | `JLCJLCJLCJLC`: where JLCPCB prints its order number (choose "Order Number (Specify Position)" when ordering), so it can't land in the text above (21 Dec) | — | 🟢 |

The real silkscreen (rendered from the board file; printed white on the
green mask, here black on white):
[top](img/hat-revb-silk-top.png) ·
[bottom, seen from below](img/hat-revb-silk-bottom.png).

The plan these docs made before rev B (D21) printed more:

| Where | What is printed | Read when | Readability |
|---|---|---|---|
| Top, signal paths | Thin lines with arrows and small text from each terminal through its circuit to the Pi: PT1 → front end → GPIO 22, the 1-Wire buses → GPIO4/17, GPIO18 (PWM) and GPIO24 (heartbeat) → the output stage → PUMP1, the pump feedback → checks, the relay → REL1 (see the [mockup](#mockup)) | when tracing a fault, or learning how the board works | 🟢 |
| Bottom, cheat sheet | pump wire colours (brown · blue · black), the safety rules (heating-profile pump only with REL1 cutting its power, no 230 V on the board) | before mounting | 🟡 |
| Bottom, QR code (10 × 10 mm) | link to the repository | any time, with a phone | 🟢 |

Not printed: **DS18B20 wire colours**. They differ between makers (red /
yellow / black is common, not guaranteed), so a printed colour could lead
to wrong wiring; the pin names are safe. The pump colours are printed
because they come from the pump maker's cable (Wilo: brown PWM, blue GND,
black FB).

The top-side pin names are in the [mockup](#mockup). The bottom side,
seen from below (mirrored, so the left-edge terminals appear on the
right):

![HAT bottom side with the silkscreen cheat sheet](img/hat-bottom.svg)

The PT edition gets the same layout with its own terminal table (S1–S8 as
2-wire Pt1000, 1W-A at the front).

## 8. Manufacturing

- **Design:** Gemini's KiCad project (KiCad 9 files), in
  [`hardware/hat/onewire/`](../hardware/hat/README.md) since 23 Dec 2026;
  Gemini's uploads arrive on branches `CoSTOS_Hats_…` and move there once
  checked.
- **Every upload is checked by CI** ("HAT check", `tools/fab/fab.py`,
  KiCad 7): zone refill and DRC, the S1 ground rules, the BOM against the
  board; it also writes the JLCPCB order files (Gerbers, BOM, placement),
  leaving off what this order doesn't fit (REL1, 4.5). "HAT schematics"
  exports the schematics (3).
- **Maker and assembly: JLCPCB**, 2-layer, 65 × 56 mm, SMD on the top,
  the terminals and the header soldered through-hole by JLCPCB too.
  **Lead-free HASL or ENIG and lead-free assembly** (D32, 8.3).
- **Parts rule (D20):** every part a JLCPCB basic part except one reel:
  the six 0.1 % reference resistors of the S1 front end (one €2.80
  loading fee per order).
- **J1, the Pi socket, is soldered by hand**, on the bottom: JLCPCB's
  Economic assembly fits one side only (HAT-development 4.2, 22 Dec).
- **Before ordering:** the HAT check green, JLCPCB's placement preview
  looked at once (rotations), lead-free options chosen; step by step:

#### Ordering at JLCPCB, step by step

The three order files (`…-gerbers.zip`, `…-bom.csv`, `…-cpl.csv`) are in
[`hardware/hat/onewire/order/`](../hardware/hat/onewire/order). They are
made from the checked board by `python3 tools/fab/fab.py --keep`, and the
HAT check turns red if the board changes without them.

| Step | What |
|---|---|
| 1. Board | Upload the Gerbers. 2 layers, 1.6 mm, **lead-free HASL or ENIG** (D32), "Order Number (Specify Position)" |
| 2. Assembly | Economic, **top side**, 2 boards; upload the BOM and the CPL |
| 3. Parts | Every line in stock? J1 and REL1's parts are missing on purpose |
| 4. **Placement preview, before paying** | Compare with the white print of the board: |
| … diodes, LEDs | the cathode stripe on the side with the white line |
| … U1, U3, U4 | pin 1 at the white dot |
| … transistors, D9, D31, D32 | the three legs on the three pads |
| … J6, J2 | wire openings to the board edge: left for J6, bottom for J2 |
| 5. Also buy | per board one 2 × 20 female header, 2.54 mm, 8.5 mm high (e.g. C2977589), for J1 |

If a part looks turned, don't pay: enter the correction in `ROTATION_FIX`
(`tools/fab/fab.py`) and make the files again (`--keep`). When the boards arrive:
[bring-up 3.0](bring-up.md#30-power-rails-and-test-pads-multimeter-first),
which starts with soldering J1 and a check for shorts.

### 8.1 Parts (rev B as ordered)

From Gemini's master BOM (LCSC prices, Dec 2026, per board):

| Group | Parts | ≈ € |
|---|---|---|
| Comparators LM393 (U1 S1, U3 charge pump, U4 watchdog) | 3 | 0.24 |
| MOSFETs AO3400A / AO3401A / 2N7002 | 14 | 0.47 |
| Transistors MMBT3904 / S8550 | 6 | 0.09 |
| TL431 (3.3 V clamp, two 1-Wire clamps) | 3 | 0.08 |
| Diodes 1N4148W, SS14; LEDs (7 green, 1 red) | 27 | 0.36 |
| 0.1 % reference resistors (the one extended reel) | 6 | 0.36 |
| Other resistors (0805 / 1206) | 84 | 0.45 |
| Capacitors | 26 | 0.45 |
| Pi header (8.5 mm), J2, J4, J6 (8-pole), spacers | 8 | 1.39 |
| **Parts per board** | | **≈ 3.88** |
| REL1 left off (Q10–Q12, D6, D7, J4, resistors) | | − 0.29 |

### 8.2 What one controller costs

Factory assembly has fixed costs per order, so the price depends mostly
on how many boards are ordered. JLCPCB's smallest economic assembly order
is 2 boards, so "price for one" means the total of that order; the second
board is a spare.

**The model** (JLCPCB, incl. shipping and 19 % import VAT; estimates until
a real quote exists):

- **Fixed part per order ≈ €45.60:** setup and stencil, one loading fee
  of about €2.80 (the 0.1 % reference reel, the only non-basic part), the
  through-hole soldering setup (J2, J6) and shipping.
- **Variable part per board:**

  | | Rev B, REL1 not fitted |
  |---|---|
  | Parts at LCSC prices (8.1, without PCB) | €3.60 |
  | PCB share (JLCPCB makes 5 bare boards) | €0.40 |
  | Soldering per joint (SMD and through-hole) | €1.10 |
  | **Per board, incl. 19 % VAT** | **≈ €6.10** |

| How you get it | What you pay for | **1-Wire edition, rev B** |
|---|---|---|
| **Order it ready-made, just for you** | the smallest order: 2 assembled boards, shipping included | 🔴 **≈ €58** (the fixed costs are €45.60 of it) |
| **Order it ready-made with others** | a group order of 5 assembled boards, your share | 🟢 **≈ €15** |
| **Build it yourself** | parts for one board from LCSC plus 3 bare PCBs (AISLER, ≈ €19 + VAT); fine-pitch SMD soldering (SOIC-8, SOT-23, 0805); LCSC shipping (≈ €10–20) not included | 🟡 **≈ €27** |

Fitting REL1 adds about €0.35 per board (incl. VAT). The PT edition's costs (the
LTC2983 plan): [HAT-PT.md 5](HAT-PT.md#5-space-and-cost). Earlier
estimates (rev A with the MAX31865: ≈ €63 / €18 / €30.50) are in
[HAT-development 11](HAT-development.md#11-the-documented-design-until-11-dec-2026).

### 8.3 RoHS, REACH and CE (D32, both boards)

The boards are built **RoHS-compliant (lead-free)**, whoever makes them.
This is a requirement of every order, for this edition and for the PT
edition ([HAT-PT.md 5](HAT-PT.md#5-space-and-cost)):

| What | Requirement | Why / how it is checked | Rating |
|---|---|---|---|
| Board surface | **lead-free HASL** (or ENIG) | AISLER uses lead-free HASL only. At JLCPCB the cheapest option, "HASL", is tin-lead (up to 37 % lead, not RoHS): choose "Lead-free HASL" | 🟢 AISLER / 🟡 JLCPCB: one order option |
| Solder (assembly) | **lead-free only** | JLCPCB solders leaded on a leaded board and decides by the parts on a lead-free one: lead-free board **and** "lead-free solder only" in the order remark. At AISLER ask for it in the quote | 🟡 one line in the order |
| Every part | the RoHS variant | a "RoHS" column in the KiCad BOM, checked against the distributor (LCSC/DigiKey show it per part) before ordering. Gemini's master BOM of rev B has this column filled for every part (11 Dec 2026). Rev B has no special chips; where one is added later, check its part number for the lead-free suffix (e.g. Maxim's `+`) | 🟡 once per BOM revision |
| Terminals, header, spacers | RoHS versions (the usual ones are) | same BOM column | 🟢 |
| REACH | no declarable substances expected in these parts | the distributors' REACH statements per part, kept with the BOM | 🟢 |
| Mains voltage | none on the board (section 1: 3.3 / 5 / ≈ 9.2 V; 230 V and its relay stay off) | the Low Voltage Directive doesn't apply to the HAT | 🟢 |

**CE** (a summary, not legal advice). A board built for one's own
installation is not "placed on the market"; the usual reading is that it
needs no CE marking but should still meet the essential safety and EMC
requirements, which the design aims for anyway (low voltage only,
protection on every terminal, short tracks, the PWM's slow edges). Whoever
**sells or hands on** boards becomes their manufacturer: an EMC
assessment and declaration, RoHS documentation, the CE mark, and in
Germany a WEEE registration (stiftung ear). This project publishes the
design; it does not sell boards.

## 9. Bring-up and testing

Every board is brought up block by block before the pump is connected,
with the test pads TP1–TP5, a multimeter and `costos-bringup`:
[bring-up.md](bring-up.md) (the expected values there are rev B's:
+V_DRV ≈ 9.2 V, J2 high ≈ 7.6 V, readback ≈ 3.7 V, watchdog on after
≈ 4.4 s and off ≈ 7.3 s after the heartbeat stops).

## 10. Decisions

All design decisions D1–D37, each with its reasoning, are in
[HAT-development.md 1](HAT-development.md#1-decisions). This page states
the result; the decision number in brackets leads to the reason.

---

## 11. Safety rules and the pump signal

### 11.1 Rule: it may fail, but it may not break anything

1. **Every single fault ends in "pump stopped" or "can't run"**
   (simulated part by part on rev B's output stage, with D33 and
   CoSTOS's trip: [HAT-development 10.4](HAT-development.md#104-geminis-rev-b-board-simulated-2026-12-10)).
   For **solar-profile pumps** (Wilo PWM2, Grundfos profile C) no signal
   means stop. **Heating-profile pumps** run at full speed without a
   signal: CoSTOS only accepts them with REL1 cutting their power.
2. **Field wiring can't reach the Pi.** The pump output has 200 Ω and
   clamps, the readback and feedback series resistors and clamps to
   3.3 V, the 1-Wire buses level shifters, 100 Ω and 5.36 V clamps, the
   Pt1000 input 100 nF and clamps behind 10 kΩ (and TVS footprints, D29).
   A short or a swapped wire damages nothing. (230 V on a low-voltage
   terminal is beyond any HAT.)
3. **No power path of its own** (D18): powered by the Pi.
4. **The weakest part fails safe.** If the charge pump stops, the pump
   runs weakly or not; if the watchdog fails, the outputs go off.
5. **The pump signal comes from the Pi's 5 V, pumped up to ≈ 9.2 V**:
   the pump sees ≈ 7.6 V and needs 4 V, so a sagging supply has a wide
   margin; the Pi's own under-voltage flag raises an alarm long before.
   Still: the official Raspberry Pi supply or one that holds 5.1 V under
   load.

### 11.2 The pump signal, step by step

From the Pi pin to the pump terminal (4.1, sheet 05):

1. **GPIO 18** makes the PWM in hardware: 0 V or 3.3 V, 500 Hz by
   default. **R7** (100 kΩ) holds it low while the Pi boots.
2. **Q4 and Q5 in series:** the PWM switch and the watchdog switch (WD_OK,
   4.6). Only when both conduct does anything switch on.
3. **Q8, the pre-driver** (PNP), lifts the drive node to +V_DRV_WD.
4. **Q6 / Q7, the push-pull pair**, follow the drive node: the terminal
   goes to about 7.6 V or to 0 V, actively both ways.
5. **R9A + R9B** (200 Ω) and **D4/D5** at the output: a shorted cable
   draws ≈ 46 mA, spikes from the cable go into the supply or ground.
6. **Q25** switches the stage's supply only while the watchdog is on, a
   second layer behind Q5 (D33).
7. **D12** shows what leaves the board; **R31/R32** let CoSTOS read it
   back on GPIO 6 and trip the outputs off if it is wrong.

The pump signal of the earlier design (H3, transistor doubler) is
described with it in [HAT-development 11](HAT-development.md#11-the-documented-design-until-11-dec-2026).

## 12. Every part and what it is for

Every entry of rev B's netlist (upload of 12 Dec 2026, 189 entries:
173 parts, the not-fitted footprints and the board features), grouped by
block. "Not fitted" means JLCPCB doesn't place it; **(REL1)** marks the
parts left off the reference order (4.5). Values as in the BOM; the
reasoning behind each block is in section 4.

### 12.1 Pi connection and power (sheet 06)

| Part | Value | What it is for |
|---|---|---|
| J1 | 2 × 20 female header, 8.5 mm (e.g. C2977589), **on the bottom, soldered by hand** | The connection to the Pi: 5 V (pins 2/4), 3.3 V (1/17), GND, AGND (9/14) and the 14 GPIOs of section 5 |
| H1–H4 | M2.5 × 11 mm nylon standoffs | Hold the HAT 11 mm above the Pi at the four HAT holes; nylon, so they don't connect anything |
| C2A, C2B | 22 µF each | Bulk capacitance on +5V_HAT: cover the charge pump's current pulses so the Pi's 5 V isn't disturbed |
| C601 | 100 nF | High-frequency decoupling of +5V_HAT near the header |
| C602 | 100 nF | Decoupling of the Pi's +3V3 on the HAT |
| D9, R605, R606 | TL431; 4.7 kΩ, 10 kΩ | Clamp on +3V3 at 3.67 V: whatever the clamp diodes (D8, D17, D18, D23) push into the 3.3 V rail from the field goes into D9, not into the Pi |
| R604 | 4.7 kΩ | A small permanent load on +3V3 (0.7 mA). Gemini's reports don't say why; our reading: with D9 it gives currents pushed in by the clamp diodes a path, also when the Pi's regulator is off |
| R602, C604, C603 | 10 Ω; 10 µF, 100 nF | RC filter that makes **+3V3_ANA**, a quiet 3.3 V for the S1 divider and the comparators' thresholds (−36 dB at 100 kHz) |
| NT1 | star point (copper) | The one place where AGND (S1 front end) meets GND, so pump and LED currents don't flow through the measurement's ground |
| D2, R1 | green LED; 2.2 kΩ | "PWR": the HAT has 5 V |
| TP1, TP5 | test pads | +5V_HAT and AGND for the multimeter (bring-up 3.0) |
| FID1–FID3 | fiducials | Optical marks for JLCPCB's placement machine |

### 12.2 Pump supply: the charge pump (sheet 02)

| Part | Value | What it is for |
|---|---|---|
| U3 | LM393 | U3A is an oscillator (≈ 60 kHz); U3B is unused, its inputs tied so it stays quiet |
| R54, R55 | 100 kΩ, 47 kΩ | Divider from 5 V: U3A's switching threshold |
| R56 | 100 kΩ | Feedback from the output: the hysteresis that makes U3A oscillate (thresholds 1.21 / 2.42 V) |
| R58, C20 | 15 kΩ, 1 nF | The RC that sets the frequency |
| R59 | 1.5 kΩ | Pull-up for U3A's open-collector output |
| C21 | 100 nF | Decoupling of +5V_HAT for the charge pump and U3 |
| Q17, Q18 | AO3401A, AO3400A | A CMOS inverter: drives the bottom of C22 between 0 V and 5 V at 60 kHz |
| R60A, R60B | 100 Ω each (50 Ω) | In Q17's supply: limit the current pulses into C22, so the 5 V rail stays clean |
| C22 | 4.7 µF | The "flying" capacitor that carries charge up |
| D21 | SS14 | Charges C22 from 5 V while the inverter is low |
| D22 | SS14 | Passes the lifted charge into C23 while the inverter is high |
| C23 | 10 µF | Reservoir: **+V_DRV ≈ 9.2 V** |
| D33, R61 | green LED; 10 kΩ | "V_DRV": the charge pump runs |
| TP2 | test pad | +V_DRV |
| Q25 | AO3401A | Switches +V_DRV to **+V_DRV_WD**, the pump stage's supply, only while the watchdog is on (D33) |
| R62 | 100 kΩ | Holds Q25 off by default |
| Q26, R63 | AO3400A; 1 kΩ | WD_OK turns Q26 on, which turns Q25 on |

### 12.3 Pump output and feedback (sheet 05)

| Part | Value | What it is for |
|---|---|---|
| R7 | 100 kΩ | Holds GPIO 18 (PWM) low while the Pi boots |
| R33 | 10 kΩ | Base resistor of Q4 |
| Q4 | MMBT3904 | The PWM switch: conducts while GPIO 18 is high |
| Q5 | AO3400A | The watchdog switch, in series with Q4: conducts only while WD_OK is up (the "AND") |
| R35 | 4.7 kΩ | Carries Q4/Q5's current into Q8's base |
| R36 | 4.7 kΩ | Holds Q8 off when Q4/Q5 don't conduct |
| Q8 | S8550 | Pre-driver: lifts the drive node to +V_DRV_WD |
| R37 | 2.2 kΩ | Pulls the drive node to ground when Q8 is off |
| Q6 | MMBT3904 | Upper half of the push-pull pair: drives the terminal high (≈ 7.6 V) |
| Q7 | S8550 | Lower half: drives the terminal low, actively |
| D4, D5 | 1N4148W | Clamp what comes back on the cable into +V_DRV_WD and GND |
| R9A, R9B | 100 Ω each, 1206 (200 Ω) | Limit a shorted pump cable to ≈ 46 mA; two in series share the heat |
| R38 | 4.7 kΩ | Defines the terminal (low) with no pump connected |
| D12, R22 | green LED; 2.2 kΩ | "PUMP": on the terminal itself, brighter = faster |
| R31, R32 | 10 kΩ, 10 kΩ | Readback divider: halves the terminal voltage for GPIO 6 (3.7 V high, clamped) |
| D18 | 1N4148W | Clamps the readback to 3.3 V |
| R12A, R12B | 4.7 kΩ each (2.35 kΩ) | Series resistance from the pump's FB wire to GPIO 23: limits the current of a wrong wire |
| R11 | 22 kΩ | Pull-up of FB to 3.3 V (the pump's open collector pulls it down) |
| C9 | 10 nF | Filters FB (corner ≈ 720 Hz, the pump sends 75 Hz) |
| D17, D30 | 1N4148W | Clamp FB to 3.3 V and GND |
| J2 | KF350 3-pole (C474893) | PUMP1: PWM, GND, FB |

### 12.4 Relay output REL1 (sheet 05)

| Part | Value | What it is for |
|---|---|---|
| Q12 **(REL1)** | AO3401A | Switches 5 V to **+5V_REL** only while the watchdog's first stage (U4A) is on |
| R15 **(REL1)** | 10 kΩ | Gate resistor of Q10 from GPIO 25 |
| R16 | 100 kΩ | Holds GPIO 25 low while the Pi boots (stays on the reference order) |
| Q10 **(REL1)** | AO3400A | Low-side switch of the relay or SSR |
| R501A, R501B **(REL1)** | 10 Ω each (5 Ω) | Current sense under Q10 |
| Q11 **(REL1)** | MMBT3904 | Current limit: at 0.65 V across R501 (≈ 130 mA) it pulls Q10's gate down |
| D6 **(REL1)** | SS14 | Catches a relay coil's flyback |
| D7, R17 **(REL1)** | green LED; 2.2 kΩ | "REL1": the output is on |
| J4 **(REL1)** | KF350 2-pole (C474892) | +5V (switched) and the switched low side |
| R19 | 100 kΩ | Holds GPIO 5 (REL2, no circuit) low |

### 12.5 Hardware watchdog (sheet 03)

| Part | Value | What it is for |
|---|---|---|
| R301, C16 | 4.7 kΩ, 100 nF | Low-pass (≈ 340 Hz) on the heartbeat: a 1 kHz runaway loop arrives too weak |
| C17, C19 | 1 µF each, in series | Couple only the heartbeat's edges: a stuck high or low passes nothing. Two in series, so one shorted capacitor doesn't pass DC |
| D20, D19 | 1N4148W | The diode pump: each edge pushes a little charge into C18 |
| C18A, C18B | 22 µF each (≈ 38 µF under DC bias) | Store the charge: their voltage is the watchdog's state |
| R49, R50 | 470 kΩ each (235 kΩ) | Drain C18 all the time: without a heartbeat it falls below the thresholds in 6–7 s |
| U4 | LM393 | Two comparators with hysteresis watching C18 |
| R320, R321, R325 | 100 kΩ, 47 kΩ, 220 kΩ | U4A's thresholds: on at 1.53 V, off at 0.92 V |
| R310 | 10 kΩ | Pull-up of U4A's output to 5 V: high = Q12 off (relay supply off) |
| R323, R322, R324 | 100 kΩ, 47 kΩ, 100 kΩ | U4B's thresholds: on at 1.54 V, off at 0.80 V (so the pump goes off after the relay) |
| R311 | 10 kΩ | Pull-up of U4B's output to 3.3 V: **WD_RB**, read on GPIO 20, low = on |
| C301 | 100 nF | Decoupling of +5V_HAT for U4 |
| R312, Q15 | 10 kΩ; S8550 | Invert WD_RB into **WD_OK** (≈ 3.3 V = outputs allowed) |
| R313 | 100 kΩ | Pulls WD_OK to 0 V when Q15 is off |
| D3, R305 | green LED; 1.5 kΩ | "WD": lit while the watchdog is on |
| Q23, D36, R314 | AO3400A; red LED; 2.2 kΩ | "FAULT": lit while the watchdog is off |
| JP1 | two pads, open | Bench only: bridged, it holds C18 at 3.3 V and forces the outputs on |
| TP4 | test pad | WD_VCAP, C18's voltage |

### 12.6 1-Wire buses (sheet 04)

Bus A / bus B; the parts are the same twice.

| Part (A / B) | Value | What it is for |
|---|---|---|
| R408 / R409 | 10 kΩ | Pull-up on the Pi side to 3.3 V (GPIO 4 / 17) |
| Q19 / Q20 | 2N7002 | Level shifter: passes a low both ways, keeps the bus's 5 V away from the Pi |
| R405, D23, C24 (shared) | 1.5 kΩ, 1N4148W, 100 nF | The level shifters' gate voltage, ≈ 3.9 V (3.3 V plus one diode) |
| R406 / R407 | 2.2 kΩ | Pull-up of DQ to the bus's 5 V: strong enough for long cables |
| R401 / R403 | 100 Ω, 1206 | In series with DQ: limits a shorted or wrongly wired data line |
| D24, D25 / D27, D28 | 1N4148W | Clamp DQ to the bus's 5 V and GND |
| D26 / D29 | SS14 | Feed the bus's 5 V from +5V_HAT; block anything pushed back from the field |
| D31 / D32 | TL431 | Clamp the bus's 5 V at 5.36 V |
| R412A, R412B, R413 / R414A, R414B, R415 | 10 kΩ, 1.5 kΩ, 10 kΩ | Set the TL431's clamp voltage |
| R402 / R404 | 100 Ω, 1206 | In series with the sensors' 5 V: limit a shorted supply wire to ≈ 50 mA |
| C25 / C26 | 100 nF | Decoupling of the sensors' supply at the terminal |
| D34, R410 / D35, R411 | green LED; 4.7 kΩ | "1W-A" / "1W-B": the bus has its 5 V (dark: shorted or clamped) |
| J6 pins 3–5 / 6–8 | (part of J6) | 5V, DQ, GND of each bus |

### 12.7 Pt1000 input S1 (sheet 01)

| Part | Value | What it is for |
|---|---|---|
| J6 | DORABO DB125 8-pole (C5184954) | PT1+, PT1− and both 1-Wire buses |
| R101A–R101D | 1.00 kΩ each (4 kΩ) | Upper half of the divider from +3V3_ANA (4 kΩ); 1 % parts, their error is calibrated out against the 0.1 % references |
| C106, C105 | 100 nF | Filter at PT1+ and PT1− against noise from the cable |
| R105A, R105B | 100 Ω each, 1206 (50 Ω) | In the sensor's return: limit the current if PT1− touches a supply; subtracted in software |
| Q1, R112 | AO3400A; 10 kΩ | Selects the sensor path (GPIO 27); R112 holds it off at boot |
| R102 | 1.00 kΩ, 0.1 % | Reference 1.0 kΩ |
| Q2, R113 | AO3400A; 10 kΩ | Selects the 1.0 kΩ reference (GPIO 12) |
| R116A, R116B, R116C | 1.00 kΩ each, 0.1 % | Reference 1.5 kΩ (1 kΩ + 1 kΩ ∥ 1 kΩ) |
| Q24, R115 | AO3400A; 10 kΩ | Selects the 1.5 kΩ reference (GPIO 16) |
| R103A, R103B | 1.00 kΩ each, 0.1 % | Reference 2.0 kΩ |
| Q3, R114 | AO3400A; 10 kΩ | Selects the 2.0 kΩ reference (GPIO 13) |
| R104, C103 | 10 kΩ, 100 nF | Filter and current limit between the divider and the comparator |
| D8, D8B | 1N4148W | Clamp the comparator input to +3V3 and AGND |
| U1 | LM393 | U1A compares the divider with the ramp; U1B makes the ramp |
| R110 | 4.7 kΩ | Pull-up of U1A's output to +3V3_ANA: the duty signal on GPIO 22 |
| R106, C101, C102 | 390 kΩ; 10 nF each | The ramp: C101 ∥ C102 charge and discharge through R106 |
| R107, R108, R109 | 390 kΩ, 100 kΩ, 150 kΩ | U1B's thresholds with hysteresis: the ramp runs between 0.44 and 1.58 V (72 Hz) |
| R111 | 4.7 kΩ | Pull-up of U1B's output |
| C104 | 100 nF | Decoupling of U1's supply (+5V_HAT to AGND) |
| TP3 | test pad | The ramp, for a scope |
| D101A, D101B | PESD24VL1BA, not fitted | TVS footprints for PT1+ / PT1− (D29), for long or outdoor sensor cables |
