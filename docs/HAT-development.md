# CoSTOS HAT: development

Status: **rev A prototype, not yet designed in KiCad**. This page is for
everyone who wants to know *why* the HAT is built the way it is, check
the design, test a prototype or change it. What the HAT **is** (the
design as it will be built, terminals, wiring, costs) is in the release
documents, [HAT-1wire.md](HAT-1wire.md) and [HAT-PT.md](HAT-PT.md) (the
editions compared: [HAT.md](HAT.md)); this page does not repeat them.

- [1. Decisions](#1-decisions): D1–D25, the short answer to every design
  question, referred to as "Dn" in both documents.
- [2. Pump driver chain: alternatives](#2-pump-driver-chain-alternatives-d22)
  and the rev A prototype test of the transistor chain.
- [3. 1-Wire Lite: why no dedicated board](#3-1-wire-lite-why-no-dedicated-board-d19)
- [4. PT edition: choice of measuring chip](#4-pt-edition-choice-of-measuring-chip-d13)
- [5. Assembly services compared](#5-assembly-services-compared-d7-d20)
- [6. Bring-up plan (rev A)](#6-bring-up-plan-rev-a)
- [7. Considered: Waveshare ESP32-P4-WIFI6-DEV-KIT](#7-considered-waveshare-esp32-p4-wifi6-dev-kit)
- [8. Relay supply switch and watchdog without fee parts](#8-relay-supply-switch-and-watchdog-without-fee-parts-d23-d24)
- [9. One 1-Wire build: a voltage doubler instead of the DC/DC](#9-one-1-wire-build-a-voltage-doubler-instead-of-the-dcdc-d25)
- [10. Single faults on the board, simulated](#10-single-faults-on-the-board-simulated-2026-12-10)

Section numbers in the decisions (4.1, 11.1, …) refer to
[HAT-1wire.md](HAT-1wire.md) unless they name this page or the PT edition
([HAT-PT.md](HAT-PT.md)).

## 1. Decisions

| # | Question | Decision |
|---|---|---|
| D1 | 12 V (DC/DC) or 5 V driver supply? | ~~**12 V**: the HAT is meant to run for years; the margin is worth one DC/DC module~~, replaced by D25: a voltage doubler from basic parts (≈ 7 V) |
| D2 | One or two PWM outputs and relay outputs? | **Two positions each, one fitted**: PUMP1 and REL1 for the solar pump; PUMP2 and REL2 stay unfitted until a second pump is added |
| D3 | How many Pt1000 inputs? | **One** (revised): PT1 for the collector. The unfitted PT2 position (second MAX31865, terminal) was dropped: it made the board, the KiCad work and the docs bigger for an option few would use, and fitting it later meant hand-soldering an SSOP-20. A second Pt1000 (e.g. a flow line that passes 125 °C) means the PT edition. Frees space on the front edge |
| D4 | DS2482 or plain `w1-gpio`? | **`w1-gpio` on two buses** (GPIO 4 and 17), sensors in powered mode, DS2482 footprint as unfitted fallback. Keeps I²C out of normal use |
| D5 | Power the Pi from the HAT? | ~~Yes~~, replaced by D18: **no**, the Pi uses its own USB-C supply |
| D6 | Fit the HAT ID EEPROM? | **Footprint only**; fit later if automatic configuration is wanted |
| D7 | Hand assembly or factory assembly? | **Factory-assembled, delivered fully soldered**; AISLER or JLCPCB decided on quotes once the BOM exists (8.2) |
| D8 | Keep the external watchdog and PWM gating? | **Yes**: about €3 in parts, a few cents since D24. Since D15 (pump permanently powered) it is the main hardware stop path; with an optional cut-off relay it is the second, independent one, e.g. when an SSR fails short-circuited |
| D9 | Keep the MAX31865 or measure the Pt1000 more cheaply? | **Keep the MAX31865**: timing a capacitor charge with a GPIO is too inaccurate under Linux, and a small SPI ADC saves only about €6 but loses the ±45 V input protection on the roof cable and the sensor fault detection |
| D10 | Pluggable or fixed screw terminals? | **Fixed**: about €4 per board cheaper; the HAT rarely comes off, and then the wires are unscrewed |
| D11 | VBus receiver on the HAT? | **No**: VBus is only needed while the BX Plus is still connected (shadow mode, switchable phase). vbus2influx keeps reading it with the existing self-built level shifter on the Pi UART (GPIO15, pin 10), and CoSTOS takes the values from vbus2influx's HTTP/JSON output (ARCHITECTURE 9), first as a Docker container on that Pi without any HAT. **Only once the HAT goes onto that Pi while the BX still runs** does the level shifter need a way to pin 10: a stacking header, a 3-pin header footprint on the HAT for pins 1, 6 and 10 (cents; asked of the plain-header board from Gemini, PR #2), or a USB-serial adapter for the level shifter (`/dev/ttyUSB0`, no HAT change). To be decided before that step |
| D12 | Offer a Pt1000-only HAT? | **Yes, as a second edition** of the same board ([HAT-PT.md](HAT-PT.md)): same outline and shared KiCad sheets for power, pump, relay and watchdog; only the sensor sheet differs. Measuring chip: see D13 |
| D13 | Measuring chip for the PT edition? | **One LTC2983**: 8 independent 2-wire Pt1000 inputs (18 of its 20 inputs), excitation, fault detection and linearisation built in, result in °C, buffered inputs for simple protection. Costs a little more than 2 × ADS124S08 but needs far less analog design and software, and it frees GPIO4 for a 1-Wire bus. Comparison in section 4 of this page |
| D14 | Raspberry Pi or ESP32-P4 (Waveshare ESP32-P4-WIFI6-DEV-KIT, same form factor)? | **Raspberry Pi**: more people already own one, and Linux gives more flexibility. The P4 board is a possible later port; its pin check is in section 7 of this page. On the P4, SCLK, REL1 and PWM2 would hit the RTC crystal and the audio amplifier |
| D15 | How do the Pi, the HAT and the pump get their power? | **Option A** ([ARCHITECTURE 5.6](ARCHITECTURE.md#56-230-v-side)): the Pi's own USB-C supply in a socket (most people already have one), the pump permanently on 230 V and stopped over PWM only. Cheapest, no mains wiring, no switching wear, and the pump feedback works at all times. Accepted: one stop path instead of two. REL1 stays on the board for an optional cut-off relay (option C), which heating-profile pumps always need |
| D16 | Spacer height: per board, or one for all? | **One tall height for all** (≈ 16–17 mm with a stacking header): fits the Pi 5 with active cooler or a passive heatsink, and a Pi 4; one BOM. Check that a passive heatsink stays below about 14 mm |
| D17 | Where do the field terminals go? | **Option B** (section 7): sensors and PUMP1 on the left edge, the rarely used PWR/REL1 and the unfitted positions at the front. All normally used wiring leaves on one side and the USB-C plug (D15) has the front edge to itself. Costs nothing; the left edge is then full. PT edition: S1–S8 and PUMP1 left, 1W-A at the front |
| D18 | Does the HAT need its own power input? | **No**: with option A (D15) the Pi runs from its own USB-C supply, so the PWR terminal, fuse, TVS and ideal diode were never used. Removed: about €4 and nine parts; the HAT's 5 V now sits behind the Pi's own input protection. DIN-rail builds feed the Pi through a USB-C lead (4.7). Replaces D5 |
| D19 | A separate low-cost board? | ~~Replaced by D25: there is only one 1-Wire build now.~~ Until then: **No: 1-Wire Lite, a lighter build of the 1-Wire edition** (section 11): same board, without the 12 V DC/DC and the relay output; the pump driver runs on 5 V through R26 (0 Ω), with R9 = 100 Ω and D4 = SMBJ6.0A. Both 1-Wire buses and the PWR LED stay. Saves ≈ €4.50 in parts and ≈ €17 for one controller, as much as a dedicated Lite board would with the same parts, without a second layout, and can be upgraded. Solar-profile pumps only |
| D20 | Which parts to pick for the BOM? | **JLCPCB basic or preferred extended parts for everything ordinary** (section 5 of this page), so only the special chips pay a loading fee: one fee per order (since D25) instead of fifteen or more, ≈ €25–30 less for a small order. Checked against the current lists before ordering. LEDs: types with a forward voltage of about 2 V (4.8) |
| D21 | How much text goes on the board? | **As much as fits** (7.1): pin names at every terminal and the signal paths (lines, arrows and small text from each terminal through its circuit to its GPIO) on the top side, a full wiring cheat sheet with the safety rules, the R25/R26 rule, LED meanings, build tick boxes and a QR code on the empty bottom side. Free at JLCPCB; text at least 1 mm high. DS18B20 wire colours are left out because they vary between makers |
| D22 | How is the pump signal driven? | **Transistor chain H3, the default** (HAT-1wire.md 4.1; alternatives in section 2 of this page): two NPN switches in series as the watchdog AND (PWM and WD_OK), a PNP to the supply, an NPN pulling the terminal low; all basic parts, ≈ €8.55 less for one than the original AND gate + TC4427, easy to explain, 40 V parts, the 600 W TVS and full pump voltage stay, and no 4.5 V minimum supply (helps the 1-Wire Lite, 11.1). Confirmed on the rev A prototype, which also carries the AND gate + TC4427 as a jumper-selected fallback; if H3 fails the tests in section 2 of this page, the released board goes back to it. Dropped: UCC27524 (enable defaults to on), two transistors with a resistor pull-down (too slow), H2 (weaker cable protection), single gate, single transistor, the Pi pin directly, level shifters. PWM range 100–1000 Hz |
| D23 | Can the relay supply switch and the watchdog be built from basic parts? | **Relay supply switch: yes**, an AO3401A P-MOSFET switched by an MMBT3904 from WD_OK (both JLCPCB basic parts) replaces the TPS22918: one loading fee less, ≈ €3 less for one controller on the 1-Wire and PT editions; it fails safe the same way. Watchdog: see D24. Section 8 of this page |
| D24 | Which watchdog? | **A capacitor watchdog from basic parts** instead of the 74LVC1G123: the software toggles the heartbeat at about 20 Hz while the control loop is healthy; each edge pumps a little charge into a capacitor through two diodes, and the capacitor holds the gates of the MOSFETs that let the pump signal and the relay supply through. Heartbeat stops (or is stuck, too slow or too fast) → the capacitor empties → everything off within about 5–14 s, long on purpose: the watchdog only ever switches off, and nothing in a solar system turns dangerous within seconds. No single failed part leaves it on (two drain resistors in parallel, two coupling capacitors in series), and a readback on GPIO20 lets the self-test measure the timeout at every start. No fee, about €4 less for one on every edition, only 3.3 V, easy to explain. Simulated; rev A carries both, selected by 0 Ω. Section 8.2 of this page |
| D25 | One 1-Wire build instead of normal and 1-Wire Lite? | **Yes**: the 12 V DC/DC (B0512S) is replaced by a **voltage doubler from basic parts** (two-transistor oscillator, push-pull pair, two diodes, three capacitors) that lifts the Pi's 5 V to about 7 V, and REL1 is fitted on every board (no fee part since D23). The pump sees 6–7 V (4 V needed), 5.2 V even in the worst case, against 4.1 V on the 1-Wire Lite. One set of values (R9 100 Ω, D4 SMBJ13A, R31 12 kΩ), no 0 Ω selection, and the last fee part apart from the measuring chip goes: ≈ €63 for one with everything the normal board had. The PT edition uses the same doubler. Simulated in ngspice. Section 9 of this page |
| D26 | Which edition is built first, and with which measuring front end? | *(Sensor part superseded by D31: S2–S10 become DS18B20.)* **The reference installation keeps its eight Pt1000 sensors, and the final board is built from cheap, discrete basic parts.** The LTC2983 PT edition (≈ €151.50 for one, ≈ €62 each in a group of 5) is too expensive for that, so **D13 is reopened**: a Pt1000 front end from basic parts (divider with a precision resistor, ADC, input protection) is being worked out (section 4). No PT board is ordered until it is decided. The bring-up (section 6) still tests the shared parts (supply, doubler, watchdog, REL1, PUMP1) before the measuring part |
| D27 | Reference resistors of the Pt1000 front end (D26)? | **0.1 % / 25 ppm/K thin film**, one per channel (for example YAGEO RT0603BRD071KL, 1 kΩ, about $0.02 at LCSC, an extended part: $3 per order, about $0.17 per board for 8). Every board then reads within about ±0.3 K **without calibration**. A **two-point calibration per channel** is still built into the software, optional, for whoever wants the heat counter exact: S4 and S5 can be up to 0.6 K apart with two 0.1 % resistors at opposite ends of their tolerance, and calibrating both with the same two resistors brings them to about ±0.05 K. Rejected: 1 % basic resistors with mandatory calibration (a board that nobody calibrated reads up to 3.6 K off) and averaging four 1 % resistors (halves the random error at best, not the drift). Reasons and numbers: [section 4.1](#41-accuracy-budget-and-reference-resistors-d27). **Refined 29 Nov 2026 for Gemini's comparator-ramp board (4.2):** only the **reference resistors** (R102 1 kΩ, R103A/B 2 kΩ, and a third reference if D30 comes) need 0.1 %; the divider top R101A–D goes back to the 1 % basic part (C17513), because the reference measurement in every round cancels it (1 % off leaves 0.000 K with three references, 0.025 K with two; checked in the decoder model), saving about €0.27 per board. The ramp network and the 2 × 100 Ω stay 1 % |
| D28 | 8-channel edition: all eight sensors share one node on their first wire (Gemini's board, PR #2). Accept? | **No: one series transistor per channel.** An AO3400A (basic, already on the BOM) in each sensor's first wire, gate on the same signal that already switches that channel's low-side transistor, so no extra GPIO. Source towards the terminal, drain towards the shared node, so the body diode blocks a short to ground on an unselected wire: one faulty cable then affects only its own channel instead of all eight. About €0.20 per board, no fee; adds about 0.05 Ω (≈ 0.01 K). Over-voltage on a wire still reaches the shared node through the body diode and stays the job of the existing protection. Rejected: accepting it (one cable takes out all readings), a divider per channel with an analog multiplexer (about €2 per board, possibly a fee part). Section 4.2 |
| D29 | TVS diodes on the Pt1000 wires (Gemini dropped them for 100 nF capacitors)? | **Footprints, not populated.** A SOD-323 footprint from every Pt1000 wire to AGND (on the 8-channel edition on the terminal side of the D28 transistor), so a TVS (for example PESD24VL1BA) can be soldered in later without a new board. €0 now; the 100 nF capacitors, series resistors and clamp diodes stay. Long surges on the roof cable remain the job of an external surge protector (RESOL SP10). Section 4.2 |
| D30 | Third self-test reference on the comparator-ramp board (Gemini, 4.2)? | **Yes: 1.50 kΩ** (R112A 1 kΩ in series with R112B ∥ R112C, all three C110774 from the 0.1 % reel already used for R102/R103), switched to AGND by one more AO3400A like Q2/Q3, gate from a free GPIO (onewire edition) or a free 74HC138 output (all_pt1000), strictly one-hot with the sensor and the other references. Reason: the LM393's output low voltage moves the reading by several K and can only be fitted with three references; two give up to about 2.6 K over the 1 % ramp-network tolerances, three give 0.03 K against Gemini's ngspice netlist and 0.00 K over all corners (`costos-pt1000`). About €0.20 per board, no new part number, no fee. Section 4.2 |
| D31 | Keep the 8-channel (all_pt1000) edition for the reference installation? | **No: the onewire edition only** (2 Dec 2026, owner). S1 stays Pt1000 on the existing roof cable (DS18B20 stops at 125 °C, the collector stagnates far above). **S2–S10 become DS18B20** on the two 1-Wire buses, mounted next to the BX's Pt1000s, which stay connected: during shadow mode CoSTOS reads its own sensors beside the BX, and at the switch the BX remains the fallback with only the pump PWM and the S1 cable on the changeover switch (ARCHITECTURE 9). **S4/S5 need silicone-cable probes** (PVC is good to about 100 °C, S4 reached 102 °C in the recording); **genuine chips** (Analog Devices) at least for S2–S5, which the control uses (the cheap packs are often clones), always 3-wire (never parasite power), each sensor calibrated once (ARCHITECTURE 10.2, SW4/SW11). Sensor cost ≈ €35–50. Gains: one board to order, check and bring up; the analog front end only has to work for S1; DS18B20 noise far below the ramp circuit's. Losses: 7 new sensors to fit; ±2 K above 85 °C uncalibrated; the all_pt1000 design (kept on its branch, documented, not ordered) for others who want to reuse their Pt1000 sensors. **Supersedes D26's "the reference installation keeps its eight Pt1000 sensors"**; D26's discrete front end stays, for S1. Bus plan: section 4.3 |
| D32 | RoHS and CE? | **Both boards RoHS-compliant (lead-free)**, a requirement of every order (10 Dec 2026, owner): lead-free HASL or ENIG (at JLCPCB not the default "HASL", which is tin-lead), lead-free solder only, the RoHS variant of every part (`+` for Maxim, `#PBF` for Analog Devices/Linear), checked in a BOM column before ordering. No mains voltage on the boards, so the Low Voltage Directive doesn't apply. CE marking only when boards are passed on, not for one's own installation ([HAT-1wire.md 8.3](HAT-1wire.md#83-rohs-reach-and-ce-d32-both-boards)) |
| D33 | Close the three single faults that start or run the pump against CoSTOS (10)? | **Yes** (10 Dec 2026, owner): **the driver supply switched by the watchdog** (Q19 AO3401A between +V_DRV and Q6/R36 = +V_DRV_WD, gate pulled up by R58 100 kΩ, pulled down by Q20 AO3400A on WD_OK through R59 1 kΩ) and **a readback with a threshold** (Q21 MMBT3904, base from the terminal through R31 22 kΩ with R32 10 kΩ to GND, ≈ 2.1 V; collector pulls GPIO 6 low against R60 10 kΩ; read active low). With the software trip (P1, built) every single fault of the pump path ends in "stop" or "can't run" (simulated, 10). ≈ €0.05, 7 basic parts. **On Gemini's rev B** (class-B stage, 10.4): the switched supply in front of Q8/R36/Q6/D4a and R31 22 kΩ → 10 kΩ instead of the transistor readback; also R49/R50 1 MΩ → 470 kΩ for a ≈ 9 s watchdog. **In both editions since the upload of 11 Dec** (Q25, Q26, R62, R63; WD_OK off after 7.27 s; 4.2) | 10, 4.1 |
| D34 | DS18B20 supply: 3.3 V or 5 V? | **5 V** (Gemini's rev B already runs the whole bus at 5 V with level shifters; nothing to change there) (10 Dec 2026, owner's question "better 5 V?"): VDD from the Pi's 5 V through F2, DQ pulled up to 3.3 V as before, series resistors R29/R30 100 Ω → 470 Ω. 2 V margin to the sensors' 3.0 V minimum instead of 0.3 V, the clone survey's test voltage, and the sensors' conversion pulses off the 3.3 V rail the S1 front end measures on. No extra parts | HAT-1wire 4.4 |

## 2. Pump driver chain: alternatives (D22)

The chain as built is described in [HAT-1wire.md 4.1](HAT-1wire.md#41-pwm-pump-outputs)
and, step by step, in [HAT-1wire.md 11.2](HAT-1wire.md#112-the-pump-signal-step-by-step).

The chain from GPIO 18 to the terminal (step by step in
[HAT-1wire.md 11.2](HAT-1wire.md#112-the-pump-signal-step-by-step)) has four jobs: raise
3.3 V to at least 3.6 V (≈ 4.7 V wanted) at the pump, deliver its input
current (up to 7.5 mA), go to 0 V when the watchdog trips, and survive a
shorted or disturbed cable. The original design used an AND gate and a
TC4427, ≈ €8.60 per order of two boards in parts and JLCPCB fees; the
transistor chain H3 replaced it as the default. Pump voltages for the
1-Wire Lite at 3 mA; "price for one" against today.

| Option | How | Pump voltage | Watchdog / fail behaviour | Robust on the cable | Price for one | Verdict |
|---|---|---|---|---|---|---|
| A: AND gate + TC4427 (original design) | 74LVC1G08 gates the PWM with WD_OK, TC4427 drives | 🟢 ≈ 4.7 V | 🟢 AND gate forces 0 V; pull-down at boot | 🟢 TC4427 takes shorts and spikes | — | 🟡 **prototype fallback** (jumper on rev A) |
| B: one 5 V gate (74AHCT1G08), 1-Wire Lite only | TTL inputs accept 3.3 V, 5 V output, does the AND itself | 🟡 ≈ 4.1 V (R9 ≥ 220 Ω for its 25 mA limit); ≈ 3.4 V at 7.5 mA, below the minimum | 🟢 as A | 🟡 a logic gate on the field cable | ≈ −€5.40 (1-Wire Lite) | 🔴 no margin; the normal build still needs the TC4427, so two footprints |
| C: driver with enable input (UCC27524) instead of AND gate + TC4427 | WD_OK to the enable pins; pin-compatible with the TC4427 (its NC pins 1/8 are ENA/ENB) | 🟢 ≈ 4.7 V | 🔴 enable pins pulled **up** internally (200 kΩ): open = enabled, so safety depends on an external pull-down; gating and driving in one chip. Under-voltage lockout only below ≈ 3.8 V (3.5–4.1 V), so no help between 4.5 and 4 V | 🟢 like the TC4427 | ≈ −€3.60 (≈ −€1.30 per board in a group of 5) | 🔴 reviewed and dropped (below) |
| D: transistor + pull-up to 5 V | Transistor pulls down, resistor pulls up | 🔴 1 kΩ pull-up: ≈ 2 V at the pump | 🔴 inverts: Pi stopped or transistor open = **full speed** | 🟡 | ≈ −€5.50 | 🔴 unsafe fail direction |
| E: discrete push-pull | Totem pole from basic transistors, no fees | 🟢 ≈ 4.5 V | 🟡 safety logic from transistors, needs careful checking | 🟡 | ≈ −€5.00 | 🔴 5–7 parts in the safety path instead of one proven chip |
| F: Pi GPIO directly | Through a resistor | 🔴 3.3 V, below 3.6 V | 🔴 no gating | 🔴 Pi pin on the field cable | ≈ −€8.60 | 🔴 doesn't work |
| G: level-shifter chip (TXS0101 etc.) | 3.3 V → 5 V translator | 🔴 made for logic inputs, not mA loads | 🟡 | 🔴 | ≈ −€2 | 🔴 |
| **H2: three transistors instead of AND gate + TC4427** | Two NPNs in series (PWM and watchdog: "two switches in a row") drive a PNP high-side switch; pull-down and a small ESD diode at the terminal | 🟢 ≈ 4.3 V (1-Wire Lite), ≈ 7–8 V (normal) | 🟢 open parts end in 0 V; 🟡 three parts can fail short | 🟡 small ESD diode instead of the 600 W TVS | ≈ −€8.60 | 🟡 superseded by H3 |
| **H3: H2 plus an active pull-down transistor at the terminal** | As H2; a third transistor behind R9 pulls the terminal low whenever Q2 is off | 🟢 ≈ 4.55 V (1-Wire Lite), ≈ 10.5 V (normal) | 🟢 open parts end in 0 V; the new transistor fails to "stop" or "slower edge" | 🟢 the 600 W TVS stays | **≈ −€8.55** | 🟢 **default** (D22); confirmed on the rev A prototype (below) |
| H: two transistors instead of the TC4427 (AND gate stays) | NPN pulls the base of a PNP high-side switch down; a resistor pulls the output low | 🟢 ≈ 4.6 V | 🟢 non-inverting, open parts end in 0 V; two parts instead of one can fail "stuck high" | 🟡 relies on D4 and R9; 40 V transistors | ≈ −€5.30 | 🔴 the resistor pull-down is too slow against D4's capacitance; a fix needs a third transistor (below) |

**Option C in detail, and why it was dropped.** Checked against TI's
UCC27524 datasheet:

| Benefit | Weight |
|---|---|
| One JLCPCB fee fewer: ≈ −€3.60 for one, ≈ −€1.30 per board in a group of 5 | 🟡 small |
| One chip fewer in the chain | 🟢 small |
| A later PUMP2 needs no second AND gate (ENB gates channel B) | 🟡 only if PUMP2 is fitted |
| Outputs held low when the supply collapses below ≈ 3.8 V (TC4427: undefined below 4.5 V) | 🟡 between 4.5 and 3.8 V both behave the same |
| Stronger, faster output (5 A peak) | ⚪ irrelevant at the pump's few mA |

| Drawback | Weight |
|---|---|
| Enable pins default to **enabled** (internal pull-up): against the rule "anything missing = stop". Needs an external pull-down; one fault (pull-down missing or WD_OK broken) is still safe, both together are not | 🔴 |
| Watchdog gating and driving in one chip: less easy to test and explain than a separate gate whose output can be measured on its own | 🟡 |
| SMD only: the stripboard boards (HARDWARE.md) use the TC4427 in DIP-8, so HAT and stripboards would no longer share driver, tests and experience | 🟡 |
| New, less proven part in this project; new bring-up tests and documentation | 🟡 |
| Same 4.5 V minimum supply: no help for the 1-Wire Lite's margin (11.1 point 5) | ⚪ |
| A shared footprint for both options would double the variants (normal/1-Wire Lite × A/C) and add another either/or rule (AND gate vs its 0 Ω bypass) | 🔴 |

The benefit is almost only money, the drawbacks touch the safety concept.
If the real JLCPCB quote shows the fees matter more, the better lever is a
basic-part equivalent of the AND gate: same circuit, no fee.

**Option H in detail: two transistors instead of the TC4427.** Worked out
because it is simpler to explain and uses only basic parts (no JLCPCB fee).
The AND gate stays, so the watchdog logic is unchanged.

```
               +V_DRV (5 V 1-Wire Lite / 12 V normal)
                 │
               ┌─┴── R3 2.2 kΩ (holds Q2 off)
               │  ┌── emitter
               ├──┤ Q2 MMBT3906 (PNP)
        R2     │  └── collector ──┬──► R9 → D4 → J2 PWM
        2.7 kΩ │                  │
               │                R4 pull-down
 AND ─R1 10 kΩ─► Q1 MMBT3904 (NPN)│
               │                 GND
              GND
```

| Value | 1-Wire Lite (5 V) | Normal (12 V) |
|---|---|---|
| Q1 base current (R1, from 3.3 V) | 0.26 mA | 0.26 mA |
| Q2 base current (R2, minus 0.3 mA in R3) | ≈ 1.2 mA | ≈ 3.8 mA |
| Q2 load while high: pump (≤ 7.5 mA) + R4 + PUMP1 LED | ≈ 14 mA | ≈ 24 mA |
| Q2 saturated? (forced gain ≤ 12, MMBT3906 h_FE ≥ 60) | 🟢 yes | 🟢 yes |
| Output high / at the pump (3 mA through R9) | ≈ 4.85 V / ≈ 4.55 V | ≈ 11.9 V / ≈ 10.5 V |
| Shorted cable: Q2 current | ≈ 55 mA, ≈ 0.05 W in Q2 | ≈ 37 mA |
| Parts against the TC4427 | Q1, Q2, R1–R4 (6) instead of TC4427, C7, C8, R8 (4) | same |
| Price for one | ≈ −€5.30 (TC4427 and its fee gone) | same |

What speaks for it: everything is a basic part; it is easy to explain
("one transistor switches the other"); open parts end in 0 V = stop; the
transistors are rated 40 V, against the TC4427's 22 V absolute maximum,
so overvoltage from the cable has more headroom. Both a small-signal
transistor and a small driver IC have very low failure rates; in the field
the risk is overvoltage on the cable, which favours the 40 V parts.

What sinks it, in this simple form: **the falling edge.** Only R4 pulls the
line low, and it has to discharge the TVS diode D4 through R9. D4 is not a
small part electrically: an SMBJ6.0A has about 3.85 nF of junction
capacitance (at 0 V; less with voltage applied), the SMBJ13A about 1 nF,
plus ≈ 0.3 nF of cable. With R4 = 1 kΩ that gives a time constant of ≈ 4.6 µs in the 1-Wire Lite, a
10–90 % edge of ≈ 10 µs, against the edge rule of ≤ T/500 (4 µs at
500 Hz, ARCHITECTURE 5.3). A smaller R4 wastes current (470 Ω: 10 mA at
5 V, 25 mA and 0.3 W at 12 V) and is still borderline. Pulling the line
low actively needs a third transistor (a push-pull output), with care
against both output transistors conducting at once during switching:
then it is about eight parts, no longer simpler than one TC4427.

**Result for H:** in this form the TC4427 is the simpler solution: one
part with a real push-pull output, both edges driven in ≈ 25 ns.

**Option H2: three transistors replace AND gate and TC4427 (candidate).**
H fails only on the falling edge, and that can be fixed without a third
output transistor: move the pull-down to the terminal side and use a
small protection diode. The watchdog AND moves into transistors as well,
so the whole pump chain needs no part with a JLCPCB fee.

```
              +V_DRV (5 V 1-Wire Lite / 12 V normal)
                │
              ┌─┴── R3 2.2 kΩ (holds Q2 off)
              ├──┤ Q2 MMBT3906 PNP ──► R9 ──┬──► J2 PWM
              │                             ├── R4 1 kΩ to GND (at the terminal)
             R2 2.7 kΩ                      └── D4: small ESD/TVS diode to GND
              │
 PWM1 ─R1a 10 kΩ─► Q1a MMBT3904   "PWM switch"
              │
 WD_OK ─R1b 10 kΩ─► Q1b MMBT3904  "watchdog switch"
              │
             GND
```

Q2 switches the output to the supply only when **both** Q1a (the PWM) and
Q1b (the watchdog) are on: an AND made of two switches in a row. R7 stays
as the boot pull-down on PWM1.

| | AND gate + TC4427 (rev A design) | H2 |
|---|---|---|
| Parts in the chain | U4, U6, C7, C8, R8 (5) | Q1a, Q1b, Q2, R1a, R1b, R2, R3, R4 (8) |
| Parts with a JLCPCB fee | 2 | **0** (all basic) |
| **Price for one** | — | **≈ −€8.60** (≈ 10 % of €90, ≈ 12 % of €73) |
| Group order of 5 | — | ≈ −€2.60 per board |
| Pump voltage at 3 mA | ≈ 4.7 V 1-Wire Lite, ≈ 10.6 V normal | ≈ 4.3 V 1-Wire Lite, ≈ 7–8 V normal (R9/R4 divider): above the 3.6 V minimum in both |
| Falling edge | driven, ≈ 25 ns + R9 into D4 | R4 discharges cable and diode directly: ≈ 1.3 µs with ≈ 0.6 nF |
| Rising edge | through R9 into D4 | through R9 into the small diode: ≈ 0.3 µs (1-Wire Lite), ≈ 1.3 µs (normal) |
| Edge rule ≤ T/500 met up to | ≈ 1.5–2.2 kHz (D4 capacitance) | ≈ 1.5 kHz: **the 100–1000 Hz range stays** |
| Wasted current while high | ≈ 4 mA (driver) | ≈ 4.5 mA (1-Wire Lite), ≈ 8 mA (normal) in R4 |
| Overvoltage rating of the active parts | 22 V (TC4427 abs. max) | 40 V (transistors) |
| Cable protection | 600 W TVS (SMBJ) | small ESD/TVS diode, a few hundred pF: enough for static and switching spikes on a 3 m cable, less margin for large surges |
| Single faults ending in "full speed" | AND gate output stuck high, TC4427 output stage short | Q2 short; Q1a short (while the watchdog is OK). Q1b short silently removes the watchdog layer |
| Proven in this project | stripboard boards, measurements | new |

Why it is attractive: cheapest (no fee in the pump chain), easy to
explain ("two switches in a row, then one switch to the supply"), 40 V
parts. Why it is not decided: it changes driver, watchdog gating and
cable protection at once, all in the safety path, and the smaller
protection diode is the open question for a boiler room, where the pump's
signal cable often runs next to its 230 V cable.

**Option H3: H2 plus an active pull-down (the default).** Nearly
all of H2's weak points come from the resistor that pulls the line low.
A third transistor at the terminal does that job actively:

```
              +V_DRV (5 V / 12 V)
                │
              ┌─┴── R36 2.2 kΩ
              ├──┤ Q6 MMBT3906 PNP ──► R9 ──┬──────────────► J2 PWM
       node PWM_OFF │                             ├── D4 SMBJ (600 W TVS), as today
              │                             ├──┤ Q7 MMBT3904 NPN "pull-down switch"
              │                             │     base from Q4's collector via R37 47 kΩ
             R35 2.7 kΩ                      └── R38 10 kΩ to GND (keeps the line defined)
              │
 PWM1 ─R33 10 kΩ─► Q4 MMBT3904   "PWM switch"
 WD_OK ──────────► Q5 AO3400A    "watchdog switch"
              │
             GND
```

Both switches on: current flows through R35, Q6 gets base current and
switches the output to the supply; Q4's collector sits near 0 V, so Q7 has
no base current and is off. Either switch off: R36 pulls node PWM_OFF up to
the supply, Q6 turns off, Q4's collector rises with it and Q7 turns on and
pulls the terminal actively to 0 V.

**Correction (found by simulation, November 2026).** The first version of
H3 took Q7's base from node PWM_OFF through 10 kΩ. That does not work:
with Q4 on, PWM_OFF only drops to about 0.7 V below the supply (Q6's
base-emitter junction holds it there), so Q7 stays on; and with Q4 off,
Q7's base current through R36 (2.2 kΩ) is enough to switch Q6 on as
well. In an ngspice simulation the terminal stayed at 0.13 V with 26–30
mA flowing through Q6, R9 and Q7, in both states. Taking Q7's base from
Q4's collector through 47 kΩ fixes both:

| ngspice, pump input modelled as 2.2 kΩ + LED | First version (R37 10 kΩ from PWM_OFF) | **Fixed (R37 47 kΩ from Q4's collector)** |
|---|---|---|
| Terminal, PWM high, 12 V / R9 470 Ω | 🔴 0.13 V | 🟢 9.82 V |
| Terminal, PWM low | 🟡 0.13 V | 🟢 0.02 V |
| Supply current, PWM high / low | 🔴 30 / 26 mA | 🟢 8.7 / 0.2 mA |
| Terminal, PWM high, 5 V / R9 100 Ω | 🔴 0.34 V | 🟢 4.80 V |

| | H2 | **H3** |
|---|---|---|
| Falling edge | R4 discharges cable and diode: ≈ 1.3 µs | Q7 discharges them directly: well under 1 µs |
| Cable protection | small ESD diode (open question) | **the 600 W SMBJ TVS stays**: the fall is active, the rise through R9 is the same as with the TC4427 |
| Pump voltage at 3 mA | ≈ 4.3 V / ≈ 7–8 V (R9/R4 divider) | ≈ 4.55 V / ≈ 10.5 V (no divider) |
| Wasted current while high | ≈ 4.5 / 8 mA | ≈ 0.5 / 1.2 mA (R38 10 kΩ) |
| Frequency range | 100–1000 Hz | 100–1000 Hz (the rise through R9 into the TVS sets it, as with the TC4427) |
| Parts with a JLCPCB fee | 0 | 0 |
| Price for one vs AND gate + TC4427 | ≈ −€8.60 | ≈ −€8.55 (one transistor and one resistor more) |

**Shoot-through:** while switching, Q6 and Q7 can both be on for about a
microsecond (a saturated transistor needs that long to switch off).
Because Q7 sits behind R9, that current is limited by R9 to the same
≈ 50 mA (1-Wire Lite) / ≈ 25 mA (normal) a shorted cable causes, which the design
already takes; at 1000 Hz it is a few µs per period and no heat to speak
of (at 4000 Hz four times that, still well under a milliwatt in R9).

**Fail behaviour, part by part:**

| Part | Breaks open | Breaks short |
|---|---|---|
| Q4 (PWM switch) | 🟢 stop | 🔴 follows only the watchdog: full speed while CoSTOS runs (caught by the output readback, 4.1) |
| Q5 (watchdog switch) | 🟢 stop | 🟡 works, but the watchdog layer is silently gone (caught by the readback self-test at start) |
| Q6 (to the supply) | 🟢 stop | 🔴 stuck high: full speed (caught by the readback and the pump feedback) |
| Q7 (pull-down) | 🟡 slower falling edge through R38; pump still runs and stops | 🟢 output stuck at 0 V = stop; R9 limits the current |

The dangerous and the silent faults exist in the AND gate + TC4427 chain
too, inside the chips; the readback (4.1) catches them in either chain.

**Possible later:** "digital" transistors with built-in resistors (e.g.
DTC114 / DTA114) or dual transistors in one package would cut the parts
from nine to about five; only worth it if JLCPCB has them as basic parts,
checked with the BOM.

**4 kHz is not possible with H2 or H3 either:** the edge rule needs ≤ 0.5 µs at
4 kHz; R4 would have to be ≈ 300 Ω (≈ 40 mA and 0.5 W at 12 V). No listed
pump needs more than 1 kHz, so the range stayed 100–1000 Hz. (H3 discharges
actively, and since D25 R9 is 100 Ω: about 6.9 kHz, so the range is
100–4000 Hz again, ARCHITECTURE 5.3.)

**Test on the rev A prototype, not on a stripboard.** The first assembled
order (rev A) is a prototype anyway (bring-up plan, section 6). It carries
**both chains** (H3 and, as the fallback, AND gate + TC4427), populated by
JLCPCB, selected by solder jumpers (prototype only; the released board
keeps one chain and no jumpers):

1. Both chains on the same board, switched by jumper, measured with the
   same pump and cable: high level at J2 and at the pump (3 mA and with
   the pump's maximum current), rise and fall time at 1000 and 4000 Hz.
2. Watchdog: with H3, the output must go to 0 V within ≈ 5–14 s after
   the heartbeat stops, measured at J2 and seen by the output readback.
3. Fail behaviour by hand: lift R33, R35, R37 one at a time (output
   must stay at 0 V); lift Q7 (output still stops, slower falling edge);
   short Q4, Q5, Q7 (document the effect; the readback must report Q4 and
   the self-test Q5).
4. Shoot-through: current from +V_DRV during switching at 1000 Hz, and
   the temperature of Q6, Q7 and R9 after an hour.
5. Bursts: switch the pump's 230 V (and a nearby contactor or the boiler)
   on and off many times with the signal cable laid next to the mains
   cable; the PWM output and the pump must not react, and nothing may fail.
6. ESD with the HAT powered: discharges to the J2 terminals (by hand from
   a charged body, or with an ESD gun if one can be borrowed).

H3 is the default; if it fails these tests, the released board goes back
to the AND gate + TC4427. The extra cost of carrying both on the prototype
(two more fees for one order) is less than a second prototype order.

## 3. 1-Wire Lite: why no dedicated board (D19)

**History:** since D25 there is only one 1-Wire build, so the 1-Wire Lite no longer exists; this section records how it was decided.

**Why no dedicated Lite board:** the comparison that decided D19, both
Lite variants against the normal build (single-quantity parts; 🟢 good,
🟡 medium, 🔴 weak):

| | **Normal HAT** (1-Wire edition) | **HAT Lite** (own board) | **1-Wire Lite (build option)** | **Saved: Lite (own board)** | **Saved: 1-Wire Lite** |
|---|---|---|---|---|---|
| ***What's left out*** | | | | | |
| 12 V converter + its load resistor | 🟢 12 V pump signal, large margin | 🟡 5 V, small margin (≈ 4.7 V against 4 V) | 🟡 5 V via a 0 Ω link; converter can be fitted later | **€3.05** | **€3.05** |
| Relay output REL1 (switch chip, MOSFET, diode, terminal, R1 LED) | 🟢 cut-off relay (option C), heating-profile pumps, on/off loads | 🔴 none: solar-profile pumps only | 🟡 not fitted, spot stays | **€1.55** | **€1.55** |
| Second 1-Wire bus (terminal, ESD, pull-up) | 🟢 2 buses | 🟡 1 bus | 🟡 1 fitted, 1W-B can be fitted later | **€0.65** | **€0.65** |
| PWR LED | 🟢 | 🟡 none (WD shows power too) | 🟡 not fitted | **€0.15** | **€0.15** |
| 0 Ω link for 5 V | — | — | one extra part | — | **−€0.01** |
| ***Kept on all three*** | | | | | |
| MAX31865 for the collector, watchdog + PWM gating, all field-line protection, PUMP1 with feedback, WD and PUMP1 LEDs, tall header, full outline | 🟢 | 🟢 | 🟢 | — | — |
| PUMP2, REL2, DS2482 spots for later | 🟢 | 🔴 none | 🟢 | — | — |
| ***Totals*** | | | | | |
| Parts, single quantity | ≈ €30 | ≈ €24.60 | ≈ €24.60 | **≈ €5.40** | **≈ €5.39** |
| **Price for one** (smallest assembled order: 2 boards, 8.2) | ≈ €90 | ≈ €71 | ≈ €71 | **≈ €19** | **≈ €19** |
| Assembled, per board in a batch of 5 | ≈ €27 | ≈ €19.50 | ≈ €19.50 | **≈ €7.50** | **≈ €7.50** |
| Extra design work | — | 🔴 second board, layout, parts list, tests, docs | 🟢 one extra part and a second parts list | — | — |
| Upgrade later to the full HAT | — | 🔴 buy a new board | 🟢 solder the missing parts on | — | — |

Both savings columns come out the same: the saving comes only from parts
that are not fitted, empty footprints cost nothing, and a dedicated board
would have the same outline. The dedicated board would only add a second
design to maintain and remove the upgrade path. After this comparison the
second 1-Wire bus and the PWR LED were put back into the 1-Wire Lite (11.2),
so it now saves about €4.60 (≈ €4.50 since D22).

## 4. PT edition: choice of measuring chip (D13)

Chips that measure several Pt1000s, compared for 8 two-wire sensors; the
last column is the 1-Wire edition with new DS18B20 probes, for comparison
with keeping the existing Pt1000 sensors. **Decided: LTC2983 (D13).** The
other options stay documented as alternatives.

Prices are single quantity at the time of writing; totals are estimates
until a real BOM exists, and LCSC stock changes daily. The totals were
made with the power input, since dropped (D18): subtract about €4 from
every column for parts, about €5 per board at 5 boards and about €15 for
the smallest order of 2 (8.2). 🟢 good,
🟡 medium, 🔴 weak.

| | **8 × MAX31865** | **2 × ADS124S08** | **2 × AD7124-8** | **1 × LTC2986** | **1 × LTC2983** (chosen) | **1-Wire edition:** 1 × MAX31865 + 7 × DS18B20 |
|---|---|---|---|---|---|---|
| ***Channels*** | | | | | | |
| Independent 2-wire Pt1000s per chip | 1 | 5 (force + sense pin each) | 7 (16 analog pins) | 🔴 4 (10 inputs, 2 per sensor + sense resistor) | 🟢 9 (20 inputs) | collector: 1; DS18B20: one chip per probe |
| Spare channels with 8 sensors | 🔴 0 | 🟡 2 | 🟢 6 | 🔴 none: 8 only as a series stack | 🟡 1 more sensor | 🟡 the buses take more probes |
| 1-Wire bus on the same board | 🔴 no: GPIO4/17 drive the chip-select decoder | 🟢 possible | 🟢 possible | 🟢 possible | 🟢 **yes, 1W-A** | 🟢 2 buses |
| ***Cost*** | | | | | | |
| Chips, LCSC | 🟡 8 × $4.27 = $34 | 🟢 2 × $6.46 = $13 | 🟢 2 × $10.47 = $21 | 🔴 $53 | 🟡 $39 | 🟢 $4.27 |
| Chips, DigiKey / Farnell EU | 🔴 8 × €8.76 = €70 | 🟢 2 × €9.94 = €20 | 🟢 ≈ €20–25 | 🟡 €34–42 | 🟡 ≈ €37–42 | 🟢 €8.76 |
| Extra parts on the board | 8 reference resistors 0.1 %, 16 ESD, decoder ≈ €8 | 2 reference resistors, 16 R + clamps + ESD ≈ €3 | like ADS ≈ €3 | 1 sense resistor, protection R ≈ €2 | 1 sense resistor, 16 protection R + ESD, 1-Wire parts ≈ €3 | pull-ups, ESD, polyfuse ≈ €1 |
| Sensor section, assembled | 🟡 ≈ €40 | 🟢 ≈ €15 | 🟢 ≈ €22 | 🔴 ≈ €50 | 🟡 ≈ €39 | 🟢 ≈ €6 |
| Rest of the board, assembled | ≈ €28 | ≈ €28 | ≈ €28 | ≈ €28 | ≈ €28 | ≈ €27 |
| New sensors and cable | 🟢 none | 🟢 none | 🟢 none | 🟢 none | 🟢 none | 🔴 7 DS18B20 probes + 2 cables ≈ €60–80 |
| **Total, assembled (5 boards, JLCPCB, incl. VAT and shipping)** | 🟡 **≈ €68** | 🟢 **≈ €43** | 🟢 **≈ €50** | 🔴 **≈ €78** | 🟡 **≈ €67** | 🟡 **≈ €33 + €60–80 = €93–113** |
| **Price for one: smallest assembled order (2 boards, JLCPCB)** | 🟡 **≈ €175** | 🟢 **≈ €125** | 🟢 **≈ €139** | 🔴 **≈ €195** | 🟡 **≈ €173** | 🟡 **≈ €105 + €60–80 = €165–185** |
| **Total, single-quantity parts (DigiKey, excl. VAT)** | 🔴 **≈ €103** | 🟢 **≈ €48** | 🟢 **≈ €50** | 🟡 **≈ €61–69** | 🟡 **≈ €69** | 🟡 **≈ €35 + €60–80 = €95–115** |
| Stock for assembly | 🟡 varies | 🟢 good (≈ 1,700 at LCSC) | 🔴 thin, one variant out | 🔴 thin | 🟡 thin at LCSC; buy at DigiKey and consign | 🟡 MAX varies; probes bought separately (fakes are common) |
| ***Function*** | | | | | | |
| Input protection | 🟢 ±45 V built in | 🟡 external parts, needs care | 🟡 external parts, needs care | 🟢 external, easy (buffered inputs) | 🟢 external, easy (buffered inputs) | 🟢 MAX ±45 V; 1-Wire ESD + polyfuse |
| Open / short detection | 🟢 fault register | 🟡 burnout current + software | 🟢 burnout + diagnostics built in | 🟢 built in, per sensor type | 🟢 built in, per sensor type | 🟡 CRC, missing probe; a short takes down its whole bus |
| Output | ratio, converted to °C in software | raw ADC codes, software does all | raw ADC codes, software does all | 🟢 °C directly, linearised | 🟢 °C directly, linearised | 🟢 DS18B20 gives °C directly |
| Range, accuracy | 🟢 Pt1000 beyond 200 °C, class B ±0.6 K at 60 °C | 🟢 same sensors | 🟢 same sensors | 🟢 same sensors | 🟢 same sensors | 🟡 ±0.5 K, max 125 °C (S4 can exceed it: PT edition) |
| Resolution | 15-bit, ≈ 0.03 K | 24-bit | 24-bit | 24-bit, 0.1 °C accuracy | 24-bit, 0.1 °C accuracy | DS18B20 12-bit, 0.0625 K |
| Package, space | 🔴 8 × SSOP-20, tight | 🟢 2 × TQFP-32 5×5 | 🟢 2 × QFN-32 5×5 (no hand soldering) | 🟢 1 × LQFP-48 7×7 | 🟢 1 × LQFP-48 7×7 | 🟢 roomy |
| ***Effort and risk*** | | | | | | |
| Circuit design | 🟢 low: PT1 circuit × 8 | 🔴 high: analog force/sense layout | 🔴 high: like ADS | 🟢 low–medium: datasheet circuits | 🟢 low–medium: datasheet circuits | 🟢 done: schematic drawn |
| Software | 🟢 simple, driver shared with the 1-Wire edition | 🔴 most: input and current switching, settling, linearising | 🟡 medium: the sequencer helps | 🟢 simple: write channel setup, read °C | 🟢 simple: write channel setup, read °C | 🟢 simple: kernel 1-Wire + MAX driver |
| Work at the installation | 🟢 move the existing wires | 🟢 move the existing wires | 🟢 move the existing wires | 🟢 move the existing wires | 🟢 move the existing wires | 🔴 fit 7 probes, run 2 cables, set calibration offsets |
| Charts vs. history | 🟢 seamless | 🟢 seamless | 🟢 seamless | 🟢 seamless | 🟢 seamless | 🟡 small step, fixed with offsets |
| ***Verdict*** | | | | | | |
| Best for | fallback with a proven circuit, no 1-Wire | cheapest; cost-down option | spare analog inputs (other sensors) | only up to 4 independent sensors | 🟢 **PT edition: chosen** | 🟢 new installations, or when sensors get replaced anyway |

(A 1-Wire edition with a second Pt1000 for S4 was a variant here; its
PT2 position was dropped, D3.) The LTC2984 is the LTC2983 with an EEPROM for the channel setup; it
costs more (≈ $71 at LCSC) and CoSTOS doesn't need it.

**Also considered: a DiSoCon2-style divider front-end** (each Pt1000 in a
divider with a 0.1 % resistor, op-amp buffer, ADS1115; see
[ARCHITECTURE 12](ARCHITECTURE.md#12-related-projects)). For 8 sensors:
2 × ADS1115 ≈ €5–7, 8 precision resistors ≈ €1–2, 2 quad op-amps
≈ €1–3, reference ≈ €1, protection ≈ €2, so ≈ €10–15 instead of ≈ €42
for the LTC2983 section: **about €30 less per PT board** (≈ €40–45
instead of ≈ €69). On the 1-Wire edition it would save only about €5 on
the single Pt1000 (D9). Not taken, because it gives up:

- open/short **fault detection** (a broken sensor just reads extreme),
- **input protection** for the roof cable,
- **drift-free accuracy**: the ADS1115 measures against its internal
  reference, so supply and reference drift go into the reading unless a
  spare channel measures the excitation and the code works ratiometrically,
- **simple software**: divider maths, calibration and Callendar–Van Dusen
  in our code instead of °C over SPI.

Solar control would cope with ±0.5–1 K, but for a controller meant to run
10+ years the €30 is worth it. *(Since D26 the discrete front end is being
worked out after all, because the LTC2983 board is too expensive; the
points above become its requirements: fault detection from the divider
voltage, input protection, ratiometric measurement, and the software.
The reference resistors are decided in 4.1.)*

### 4.1 Accuracy budget and reference resistors (D27)

**How a divider input measures.** Each Pt1000 sits in a divider with its
reference resistor Rref; the ADS1115 measures the divider voltage (through
the 74HC4051) and the excitation voltage on another input, and the
software computes `R_pt = Rref × V_sensor / (V_excitation − V_sensor)`.
The supply voltage drops out (ratiometric), **Rref does not**: an Rref
that is 1 % high makes every resistance 1 % high. A Pt1000 changes by only
3.85 Ω/K, so 1 % of Rref is **2.6 K at 0 °C and 3.6 K at 100 °C**.

```
 +3.3 V ──┬── Rref ──┬── Pt1000 ── GND
          │          │
      ADS1115     74HC4051 → ADS1115
   (excitation)   (one of 8 sensors)
```

**What the control needs** (ARCHITECTURE 5.1 has the full table): S1 and
S2 ±0.5 K against each other, S3 ±1 K absolute, **S4 and S5 ±0.2 K
against each other** (heat counter: 0.3 K on a 15–20 K spread is already
2 %), 0.1 K resolution everywhere. A class B Pt1000 itself is ±0.8 K at
100 °C, so the front end should stay within about ±0.3 K.

| Option | Error without calibration | Between two channels | Drift (board ±10 K) | Cost per board | Rating |
|---|---|---|---|---|---|
| 1 % basic resistor | 🔴 up to ±2.6 K (0 °C) / ±3.6 K (100 °C) | 🔴 up to ±7 K | 🟡 100 ppm/K → ±0.26 K | 🟢 ≈ $0.01 | 🔴 only usable with calibration |
| 1 % + mandatory two-point calibration | 🔴 until calibrated, then 🟢 ±0.26 K (the calibration kit's tolerance) | 🟢 ≈ ±0.05 K | 🟡 ±0.26 K absolute, channels drift together | 🟢 ≈ $0.01, kit a few € | 🟡 every board must be calibrated (~15 min) |
| 4 × 1 % averaged (2 ∥ 2, in series) | 🟡 ±1.3 K at best: parts from one reel err the same way, and 1 % bins can lack the parts near the nominal value | 🟡 | 🔴 unchanged, all four drift alike | 🟡 4× parts and area | 🔴 |
| **0.1 % / 25 ppm thin film** | 🟢 ±0.26 K (0 °C) / ±0.36 K (100 °C) | 🟡 up to ±0.6 K worst case (+0.1 % against −0.1 %) | 🟢 ±0.07 K | 🟢 ≈ $0.17 + $3 per order | 🟢 **decided** |
| 0.1 % + optional calibration | 🟢 as above | 🟢 ≈ ±0.05 K on calibrated channels | 🟢 ±0.07 K | 🟢 as above, kit only if used | 🟢 **decided, the calibration is a software feature** |

**The optional calibration** (software, ARCHITECTURE 10.2 SW11): for each
channel, disconnect the sensor, connect a known resistor (for example
1000 Ω, 0.1 %: 0 °C), confirm in the web interface, then a second one
(for example 1400 Ω, 0.1 %: about 104 °C), confirm. The software stores
a gain and an offset per channel in the settings document; it removes
the Rref error and the ADC's own error of that channel. Because every
channel is calibrated with the **same** two resistors, an error in the
kit is the same on all channels, so the channels match each other far
better than the kit's tolerance. Worth doing at least for S4 and S5.

**Also part of the design:** a sensing current of about 0.3 mA (or
measuring in short pulses), so the sensor doesn't heat itself, which
matters most for S1 in still air inside the insulation; the cable's
resistance (25 m two-wire ≈ +0.3 K) goes into the per-sensor offset that
already exists (`costos-cycle`).

### 4.2 Review of Gemini's discrete front end (branch `CoSTOS_Hats`, D28, D29)

Gemini's two editions (`onewire`: 1 × Pt1000 + 2 × 1-Wire; `all_pt1000`:
8 × Pt1000) measure the Pt1000 without an ADC: a 4 kΩ divider from
+3V3_ANA, an LM393 comparator against a 72 Hz RC ramp, and the Pi timing
the comparator's pulse on a GPIO; a built-in two-point self-test (1 kΩ
and 2 kΩ switched in by transistors) is measured every time and cancels
the drift of the ramp, the divider and the comparator. Checked here in
ngspice with Gemini's own netlist (29 Nov 2026):

| Finding | Detail | Consequence | Rating |
|---|---|---|---|
| Sensitivity | 1 K ≈ 29 µs of pulse width (0.1 K ≈ 3 µs) | Linux interrupt jitter (10–50 µs, more on the Pi 5 behind RP1) is 0.3–2 K per pulse; needs averaging over many pulses with outlier rejection. **Bench test on a 2× prototype before any larger order**, also under load and on a Pi 5. This is the concern of D9, now tested rather than assumed | 🔴 until bench-proven |
| Non-linear | Time → temperature: straight-line interpolation between the two self-test points would be up to 22 K off | The software solves the exact curve (divider plus exponential ramp): **done in `costos-pt1000`** | 🟢 software |
| Comparator saturation voltage | The LM393's output low voltage (about 0.1 V, depends on sink current and temperature) sets where the ramp falls to, and the reading is very sensitive to it: 30 mV move it by several K. With **two** references it can't be fitted: within 0.25 K on the nominal ngspice circuit, but up to about 2.6 K over the ramp network's 1 % corners and 0.03–0.2 V saturation. With **three** references (1 kΩ, 1.5 kΩ, 2 kΩ) it is fitted in every round: 0.03 K against ngspice, 0.00 K over all corners, so only the references' own 0.1 % remain | **Decided: a third reference of 1.5 kΩ (D30)** (1 kΩ + 1 kΩ ∥ 1 kΩ from the same 0.1 % reel, three resistors, plus one AO3400A and its gate signal); no new part numbers, no fee, about €0.20 per board. The decoder takes two or three | 🟢 decided |
| Jitter | Measured with the decoder (`cargo run -p costos-pt1000 --example jitter`, three references, 3 % late interrupts): interrupt jitter σ 5 / 20 / 50 / 100 µs gives 0.03 / 0.12 / 0.31 / 0.62 K RMS over a 1 s window (worst of 200 rounds 0.08 / 0.31 / 0.77 / 1.65 K). Averaging the references over several rounds (they change slowly) lowers it further | The bench test measures σ on the real Pi 4 and Pi 5 under load; up to about 20 µs the result is well inside the budget (5.1) | 🟡 bench test |
| 50 Ω in series | The 2 × 100 Ω current limiters sit in the sensor path but not in the self-test path: +13 K if not subtracted | The software subtracts 50 Ω (±1 % → ±0.13 K) | 🟡 software |
| Settling | Well under 5 ms after switching a channel; Gemini discards 28 ms | — | 🟢 |
| Reference resistors | Gemini had moved them to 1 % to save the last fee part | Back to 0.1 % (D27; Gemini restored all seven, €2.80 per order) | 🟢 |
| Shared first wire (8 channels) | A short on any one sensor's first wire corrupts all eight readings | One series transistor per channel (D28) | 🟢 decided |
| Protection | 100 nF on every wire, 2 × 100 Ω, clamp diodes; ESD (8 kV, 150 pF) ends near 12 V. The roof cable is about 25 m one way (about 3 m outdoors), not "3 m". 24 V on a return wire burns the 2 × 100 Ω open (acting as a fuse) | TVS footprints, not populated (D29); external SP10 for the collector line | 🟢 decided |
| Header | Plain 11 mm female header instead of the stacking header (D16) | Fine for now: shadow mode starts without a HAT (D11). The reference installation uses a **passive** cooler, so the 11 mm header is enough (decided 1 Dec 2026); an Active Cooler would need the height checked | 🟢 |

**Check of Gemini's upload of 1 Dec 2026** (branch `CoSTOS_Hats_2026_12_01`;
netlists, BOMs and Gemini's ngspice suite run here, KiCad DRC not
re-run):

| Point | Found | Rating |
|---|---|---|
| D27 | R101A–D on C17513 (1 %), R102, R103A/B and R116A–C on C110774 (0.1 %), still the only fee part | 🟢 |
| D30 | R116A in series with R116B ∥ R116C = 1.50 kΩ, switched by Q24 (10 kΩ gate pull-down), GPIO 16 (onewire) / GPIO 11 (all_pt1000); ngspice: the three references give 0.648 / 0.885 / 1.082 V, as the divider predicts | 🟢 |
| D28 | Q1S…Q1HS in every first wire, source on the terminal, drain on the shared node, gate on the channel's select line. ngspice: a dead short on an unselected first wire moves the reading by 0.3 µV; the transistor drops 44 µV (≈ 0.12 Ω, about 0.03 K, constant) | 🟢 |
| D29 | 2 (onewire) / 16 (all_pt1000) SOD-323 footprints on the terminal side, DNP | 🟢 |
| 50 Ω | Noted in the SPICE file for the software | 🟢 |
| **Reference returns** | Q1 (sensor) and Q24 (1.5 kΩ) return to **AGND**, but Q2 (1 kΩ) and Q3 (2 kΩ) to **GND**. Any voltage between the two grounds at those transistors (pump driver and relay currents flow in GND; the grounds meet only at NT1 and the Pi) adds to two of the three references but not to the sensors: 1 mV ≈ 0.5 K | 🔴 move Q2 and Q3 sources to AGND |
| GPIO use | all_pt1000 uses GPIO 9, 10, 11 (SPI0) for channel and reference selection, so SPI0 is no longer free there (earlier notes said it was) | 🟡 fine if nothing needs SPI0 |
| DRC report | 0 violations, 0 unconnected, 0 footprint errors for both; the all_pt1000 report names `CoSTOS_HAT_AllPt1000_RevB.kicad_pcb`, the file is `CoSTOS_HAT_AllPt1000.kicad_pcb`. Track counts in the files (3 818 / 5 062 segments) differ from the 3 948 / 5 323 quoted | 🟡 confirm the report is from these files |

**Re-check of Gemini's fix of 1 Dec 2026, evening** (branches
`CoSTOS_Hats_2026_12` and `Workbench_2026_12`; netlists and routed
boards checked here with our own copper-connectivity script, KiCad not
run here):

| Point | Found | Rating |
|---|---|---|
| Reference returns | Q2 and Q3 sources moved to AGND in the netlist, the schematic and the routed board of both editions. Copper check: one single AGND island on each board, holding U1 pin 4, Q1 (onewire) or Q1, Q1B–H (all_pt1000), Q2, Q3, Q24, the ramp capacitors and NT1; GND is likewise one connected net. The netlist diff against `CoSTOS_Hats_2026_12_01` is exactly these two pins | 🟢 fixed |
| Pi ground pins | J1 pins 9 and 14 sit on AGND, so the Pi ties AGND to GND a second time besides NT1, and part of the Pi's supply return flows into AGND. Both pins and NT1 are at the header end of the island (y 82–87 mm), 16 mm from the reference transistors and U1 (y 100–104 mm), so that current does not pass them | 🟢 harmless as routed; keep it so in later edits |
| Q24 on onewire | Outside the AGND pour (about 146.7 / 133.0 mm), reached by its own track that carries only its own ≈ 3 mA: a constant drop in series with the 1.5 kΩ reference, taken out by the calibration (ARCHITECTURE 10.2, SW11) | 🟢 |
| DRC report | Now names the shipped files (`CoSTOS_HAT_RevB.kicad_pcb`, `CoSTOS_HAT_AllPt1000.kicad_pcb`): 0 violations, 0 unconnected, 0 footprint errors | 🟢 |
| Segment counts | 3 814 segments / 481 vias (onewire), 5 096 / 608 (all_pt1000), counted in the files: match Gemini's tables | 🟢 |
| SPI0 | all_pt1000: GPIO 10 (pin 19) PT_SEL7, GPIO 9 (pin 21) PT_SEL8, GPIO 11 (pin 23) REF_MID_SEL, now stated in the README; I²C1 free on both | 🟢 documented |
| BOM | Unchanged against the afternoon upload: no cost change | 🟢 |

Before ordering, also note what the bundles do **not** contain:

| Item | Status | What to do | Cost / effort | Rating |
|---|---|---|---|---|
| Gerbers, drill files, placement file (CPL) | Not in the bundles; only the BOM is | Export from KiCad (Fabrication outputs: Gerbers, drill, component placement) and check the part rotations in JLCPCB's placement preview | 15 min | 🔴 must |
| Through-hole parts | J1 (2 × 20 socket), J2, J4, J6 (terminal blocks) are not in the JLCPCB BOM | Order them separately and solder by hand, or add them as JLCPCB through-hole assembly | a few € | 🟡 |
| Not fitted on purpose | D101A/B (onewire), D101A–D108B (all_pt1000): the TVS footprints of D29; JP1 open; NT1, test points, fiducials, holes need no part | Nothing | — | 🟢 |
| The only extended part | C110774 (0.1 %, 1 kΩ), the same on both editions: in stock at LCSC (about 256 000 pieces, checked 1 Dec 2026), so one extended-part fee (about $3) per order | Nothing | ≈ $3 | 🟢 |

Ready for the two prototypes from our side once the HAT check below is
green (it runs KiCad's DRC, so the report no longer comes from the
generator alone).

**Check of Gemini's upload of 2 Dec 2026, noon** (branches
`CoSTOS_Hats_2026_12_02`, `Workbench_2026_12_02`): the HAT check ran by
itself on the push and is **green for both editions**; checked again here
with the same script and by eye.

| Point | Found | Rating |
|---|---|---|
| KiCad 7 DRC | 0 violations, 0 unconnected (only "footprint library not installed"); the fiducial and thermal-spoke findings of 1 Dec are gone | 🟢 |
| Ground rules | U1 and every reference and sensor switch on AGND, both editions | 🟢 |
| Netlist against 1 Dec evening | Electrically unchanged (only new property fields) | 🟢 |
| BOM | J1, J2, J4, J6 added for through-hole assembly; everything fitted is in the BOM. J2 C474893, J4 C474892 (KF350, 3.5 mm) and J6 C5184954 (DORABO DB125, 8 positions, 3.5 mm) exist at LCSC and are in stock | 🟢 |
| **J1 = C9900105788** | **Not found at LCSC or JLCPCB**; the number is far outside LCSC's usual range. A verified alternative: C2977589 (ZHOURI 2.54-2*20, female, 8.5 mm body, JLCPCB extended part). Check which body height gives the planned 11 mm board spacing with the 11 mm standoffs (a standard 8.5 mm socket on the Pi's pins is the usual combination) | 🔴 fix before ordering |
| Silkscreen | All reference designators (0.8 mm) and polarity dots/bars, no overlaps | 🟢 |
| Terminal labels | No wiring labels at J6/J2/J4 (PT1+/−, 1W-A 5V/DQ/GND, 1W-B …, PWM/GND/FB, REL) | 🟡 recommended: they matter most when wiring in the boiler room |
| 50 Ω in the Pt1000 path (R105A ∥ R105B) | Known: the decoder subtracts it (`costos-pt1000`, test "forgetting it reads about 13 K high") | 🟢 |

**Before ordering:** fix J1's part number, ideally add the terminal labels,
then the HAT check runs again by itself; on green, its `hat-fab` files
are the order. Only the onewire edition is ordered (D31).

**Check of the upload of 2 Dec 2026, evening — ready to order** (branch
`CoSTOS_Hats_2026_12_02_v2`; HAT check run 46936374117, green):

| Point | Found | Rating |
|---|---|---|
| HAT check | Green for both editions: KiCad 7 DRC clean, ground rules, BOM against the board, Gerbers, placement | 🟢 |
| Netlist against the noon upload | Unchanged | 🟢 |
| J1 | Now C2977589 (ZHOURI 2.54-2*20, 8.5 mm body; with the Pi's 2.54 mm header base about 11 mm spacing, flush with the 11 mm standoffs); 40 pads, 48.26 mm span, drill 1.02 mm as the datasheet says. The only BOM change | 🟢 |
| Terminal labels | Checked pin by pin against the nets: J6 PT1+ PT1− · 5V DQ GND (1W-A) · 5V DQ GND (1W-B), J2 PWM GND FB, J4 +5V REL, each at its pin's height | 🟢 |
| Still at the order | JLCPCB's placement preview: diodes, transistors and comparators the right way round (record any correction in `ROTATION_FIX`) | 🟡 one look |

**Order:** 2 × the onewire edition (`CoSTOS_HAT_RevB`, D31), with the
files from that run's `hat-fab` download (kept 30 days) or from
`python3 tools/fab/fab.py` on the branch. After the order, the branch is
merged as planned (below).

**Check of the upload of 11 Dec 2026 — D32, D33, watchdog timeout, both
editions** (branch `CoSTOS_Hats_2026_12_11`; HAT check run 48746041527,
green for both). Gemini applied the four points of 10.4 to the onewire
and the all-Pt1000 board alike; checked here against the 2 Dec netlist,
by running its own simulation decks, and with `faults.py --revb`:

| Point | Found | Rating |
|---|---|---|
| Netlist against 2 Dec evening | Only the intended changes, the same on both boards: Q25, Q26, R62, R63 new; R31 22 → 10 kΩ; R49/R50 1 MΩ → 470 kΩ; a new net +V_DRV_WD; nothing else moved | 🟢 |
| D33 switched supply | Q25 AO3401A (C15127): pin 1 gate on VDRV_WD_G, pin 2 source on +V_DRV, pin 3 drain on +V_DRV_WD; R62 100 kΩ +V_DRV → gate; Q26 AO3400A (C20917): drain on the gate net, source GND, gate through R63 1 kΩ from WD_OK. On +V_DRV_WD: Q8's emitter, R36, Q6's collector, D4 (the clamp to the supply); on +V_DRV: C23, D22, R61/D33, TP2 | 🟢 |
| D33 readback | R31 10 kΩ (C17414), R32 10 kΩ, D18 clamp: 3.70 V at GPIO 6 with the pump high, 0.05 mA into D18 (its deck) | 🟢 |
| D33 simulated | Its deck, test 1b: PWM 50 % with WD_OK = 0 → J2 at 0.6 mV, +V_DRV_WD falls; ours (`faults.py --revb --gated`, R31 10 kΩ): no single fault left that runs the pump against CoSTOS | 🟢 |
| +V_DRV | 9.17 V running (it was 7.43 V in the 2 Dec deck: the charge pump's own numbers), 9.73 V with the output stage switched off; the pump terminal 7.58 V high. Q25's gate sees −9.7 V (AO3401A: ±12 V) | 🟢 |
| Watchdog timeout | Its real-time deck re-run here: WD_OK off **7.27 s**, +5V_REL 6.20 s after the last heartbeat; a 1 kHz runaway stays tripped (0.70 V on the capacitor). Inside CoSTOS's 3–20 s with room either way | 🟢 |
| D32 RoHS | "RoHS" column in both BOMs, "yes" on every line; README: lead-free HASL ("HASL(with lead-free)") or ENIG, lead-free assembly | 🟢 |
| BOM | 173 parts in 38 lines (onewire), 183 in 37 (all-Pt1000), every one with an LCSC number; the new resistors share existing reels (100 kΩ C149504, 1 kΩ C17513, 10 kΩ C17414), 470 kΩ C17709 new, all Basic | 🟢 |
| Still at the order | JLCPCB's placement preview (rotations), as before | 🟡 one look |

**Order:** 2 × the onewire edition from this branch (`CoSTOS_HAT_RevB`,
D31), with the files from run 48746041527's `hat-fab` download or
`python3 tools/fab/fab.py` on the branch; choose lead-free HASL or ENIG
and lead-free assembly (D32).

**REL1 left off this order** (11 Dec 2026, owner): the reference
installation doesn't use REL1, so `fab.py` drops its driver from the
order files of the onewire board (`ORDER_LEAVE_OFF`: Q12, R15, Q10,
Q11, R501A/B, D6, D7, R17, J4; 163 placements instead of 173). The board
keeps the footprints, so REL1 can be fitted by hand later; R16 stays and
holds GPIO 25 low. The red watchdog-fault LED D36 stays (11 Dec 2026):
the hardware drives it, not the software, so it shows the real state.

**HAT check and order files (`tools/fab/fab.py`, CI job "HAT check").**
Every upload is checked the same way with real KiCad 7, and the files
for JLCPCB come out of the same run:

| Step | What | Red when | Rating |
|---|---|---|---|
| Zone refill + DRC | KiCad's own DRC on a refilled copy (as KiCad does before DRC); KiCad 7 also checks solder-mask bridges and thermal spokes, which KiCad 6 (Gemini's) does not | any violation (except "footprint library not installed", which only means the CI has no libraries) or an unconnected pad | 🟢 |
| Ground rules | U1 pin 4 and the sources of every Q1 sensor switch, Q2, Q3 and Q24 on AGND | one of them elsewhere | 🟢 |
| BOM ↔ board | Every fitted part in the JLCPCB BOM with an LCSC number; nothing in the BOM that the board lacks. Never fitted: fiducials, holes, test points, JP1, NT1, the D29 TVS footprints | a part would be left off | 🟢 |
| Order files | Gerbers + drill as one zip, the BOM, the placement file (Designator, Mid X, Mid Y, Layer, Rotation) for the BOM's parts | export fails | 🟢 |
| Notes | Empty silkscreen (no part labels or polarity marks) | — (note only) | 🟡 |
| Placement rotations | Corrections per footprint in `ROTATION_FIX`, empty until JLCPCB's preview shows a turned part at the first order | — | 🟡 check once |

It runs by itself on every push that touches a bundle (an upload branch
made from main carries the job), and by hand for any branch: Actions →
HAT check → Run workflow, branch name in "ref". The result is in the
run's summary, the files in its artifact `hat-fab` (30 days). Locally:
`python3 tools/fab/fab.py` in a checkout of the branch (needs `apt
install kicad`, about 6 s per run).

First run, on `CoSTOS_Hats_2026_12` (1 Dec 2026): both boards red for
exactly the points sent to Gemini that evening (fiducial clearances, two
thermal spokes on the onewire J1, J1/J2/J4/J6 not in the BOM); ground
rules green on both; silkscreen empty on both.

**Branches and merging (decided 1 Dec 2026).** Gemini's uploads live on
branches, one upload commit each, adding only new folders. The plan:

| Step | When | What | Rating |
|---|---|---|---|
| Merge the HAT bundles | Right after the order, with exactly the ordered revision | Normal merge commit of the final `CoSTOS_Hats_…` branch (Gemini's commit stays visible), then one commit moving the bundles to `hardware/hat/onewire/` and `hardware/hat/all_pt1000/` with the KiCad 7 DRC report and the JLCPCB files, then a docs commit | 🟢 |
| Workbench (`Hardware-Lab`) | Stays out of main (option B) | Only the newest `Workbench_…` branch is kept | 🟢 |
| Delete outdated branches | Later, on Alex's word, not yet | `CoSTOS_Hats`, `CoSTOS_Hats_2026_12_01`, `isarrider-CoSTOS-HAT`, `Workbench`, `Workbench_2026_12_01`, `add-hardware-lab` (PRs #2 and #3 are closed unmerged) | 🟡 waits |

### 4.3 The 1-Wire buses for S2–S10 (D31)

**How many sensors fit on one bus?** Three limits, the tightest wins:

| Limit | What it allows | For CoSTOS | Rating |
|---|---|---|---|
| Addressing | Every DS18B20 has a unique 64-bit ROM code; the number on one bus is practically unlimited | — | 🟢 |
| Electrically (cable and pull-up) | It is the cable more than the devices that limits a bus: Analog Devices reports 300 m of cable with over 500 devices, but with an active pull-up and twisted pair. With the HAT's simple resistor pull-up a few dozen sensors on a few tens of metres in one room are fine. Wire it as a line (daisy chain) with short stubs, not a star | the boiler room: about 10–30 m in all | 🟢 |
| Supply | 1–1.5 mA per sensor while converting, all at once with a broadcast "convert" | 10 sensors: 15 mA from the HAT's 5 V, no problem | 🟢 |
| **Time per control second** | One broadcast conversion for all sensors (750 ms at 12 bit, 375 ms at 11 bit), then reading each sensor: reset, address (64 bits) and 9 bytes at about 60–70 µs per bit, about **12 ms per sensor** | 12 bit: about 1000 − 750 = 250 ms left, so **≈ 15–20 per bus**; 11 bit (0.125 K steps, finer than the 0.1 K shown): **≈ 40–50 per bus** | 🟢 |

**So:** in practice 10–15 per bus at 12 bit is comfortable; the HAT has
two buses that work at the same time. The reference installation needs 9.

**Plan for the reference installation:**

| Bus | Sensors | Why | Rating |
|---|---|---|---|
| **1W-A (GPIO 4)** | S2 store bottom, S3 store top, S4 solar flow, S5 solar return | Everything the control and the safety rules use. A shorted or broken cable on the other bus can't take these down (a fault on S2 or S4/S5 stops the pump, by design) | 🟢 |
| **1W-B (GPIO 17)** | S6, S7, S8 (heating circuit), S9 cold water in, S10 hot water out | Measurement only: a fault here never stops the pump | 🟢 |

Each bus has one 3-pole terminal (5 V, DQ, GND) on the HAT: the sensors
of a bus join in a small junction box near the store (lever terminals),
as a line with short tails. Software: one broadcast conversion per bus per
second, then the readings; the power-up value 85.0 °C, CRC errors and a
missing ROM code count as sensor faults (ARCHITECTURE 10.2, M4).

**Why D31: what dropping the 8-channel edition gains and loses** (2 Dec
2026):

| | What | Why | Rating |
|---|---|---|---|
| Gain | One board instead of two | Only the onewire edition is ordered, checked (HAT check), brought up and maintained; a whole prototype order is saved (setup, extended-part fees, boards). The boards themselves cost about the same | 🟢 |
| Gain | The BX stays connected as the fallback | The BX keeps its Pt1000s, CoSTOS reads its own DS18B20s beside them; the changeover switch carries only the pump PWM and the S1 cable (ARCHITECTURE 9) | 🟢 big |
| Gain | Shadow mode with CoSTOS's own sensors | Weeks of side-by-side readings (CoSTOS's DS18B20 against the BX's Pt1000 over VBus) before the switch; they also calibrate the offsets (ARCHITECTURE 10.2, SW4) | 🟢 |
| Gain | Less analog risk | The comparator-ramp front end only has to work for S1, where the margin is widest (ΔT hysteresis of several kelvin, emergency limit far away); the Pi 5 jitter test (4.2) then only concerns the collector | 🟢 |
| Gain | Lower noise | DS18B20: digital, 0.0625 K steps, hardly any noise, against about 0.12 K RMS for the ramp circuit (ARCHITECTURE 5.1) | 🟢 |
| Gain | More sensors are cheap | S9/S10 and any later ones go on the same buses, about €2–5 each | 🟢 |
| Loss | 7 new sensors to fit (plus S9/S10) | The installed Pt1000s S2–S8 stay with the BX | 🟡 an afternoon |
| Loss | **Temperature limit** | The chip measures up to 125 °C, but the cheap probes' PVC cable is meant for about 100 °C; **S4 reached 102.1 °C** in the recording (Jul–Nov 2026). The collector (stagnation far above 125 °C) stays Pt1000 anyway | 🔴 S4/S5 need silicone cable |
| Loss | **Clone chips** | Cheap packs often carry copies, not Analog Devices parts; a buyer review of the AZDelivery 10-pack says so and that they don't support parasite power. Clones can be less accurate at high temperatures | 🟡 genuine chips for S2–S5, 3-wire only |
| Loss | Accuracy above 85 °C | DS18B20: ±0.5 K from −10 to +85 °C, ±2 K over the full range; matters near the store limits (95 °C store, CoSTOS's maximum 90 °C) | 🟡 one calibration each (ice water, near boiling) |
| Loss | Mixed sensor types in ΔT | S1 (Pt1000) against S2 (DS18B20): different errors | 🟢 the per-sensor offset (SW4) already handles S1's 8 K |
| Loss | A new software path | 1-Wire backend: bus scan, the power-up value 85.0 °C, CRC errors, missing sensors, all mapped to sensor faults | 🟡 planned anyway (M4) |
| Loss | Fewer potential users | Pt1000 is the solar standard; someone replacing a RESOL may want to reuse their sensors | 🟡 the all_pt1000 design stays on its branch, documented |

**Sensors to buy (estimates, 2 Dec 2026, incl. VAT):**

| Position | Sensor | Why this one | Each | Qty | Sum | Rating |
|---|---|---|---|---|---|---|
| S4, S5 (solar flow / return) | Waterproof DS18B20 probe with **silicone cable**, stainless tube 6 mm, genuine chip | Up to 125 °C (the chip's limit); S4 already reached 102 °C | ≈ €8–10 | 2 | ≈ €16–20 | 🔴 must be silicone |
| S2, S3 (store bottom / top) | Waterproof DS18B20 probe, genuine chip, 6 mm tube for the ½" sleeves next to the BX's sensors | Used by the control and the store limits | ≈ €4–6 | 2 | ≈ €8–12 | 🟢 |
| S6–S10 (heating circuit, cold / hot water) | Waterproof DS18B20 probe as a clamp-on with heat-conducting paste, under the pipe insulation | Measurement only, below 60 °C | ≈ €2–4 (clone packs: 10 × 3 m about €16) | 5 | ≈ €10–20 | 🟢 |
| Junction boxes | Two small boxes with lever terminals (one per bus) near the store | Line wiring with short tails | ≈ €5 | — | ≈ €5 | 🟢 |
| **All** | | | | **9** | **≈ €35–50** | 🟢 |

Recorded maxima that set the limits (Jul–24 Nov 2026, 1-minute means):
S2 81.6 °C, S3 83.0 °C, **S4 102.1 °C**, S5 73.0 °C, S6 50.4 °C,
S7 48.7 °C, S8 43.2 °C.

Sources: Analog Devices DS18B20 data sheet (accuracy, 1–1.5 mA active
current, conversion 93.75–750 ms by resolution); Analog Devices, "Three
Rules to a Working MicroLAN" (cable, not device count, limits a bus;
300 m with over 500 devices, with an active pull-up) and Tutorial 148
"Guidelines for Reliable Long Line 1-Wire Networks" (radius and weight;
no unswitched star); The Pi Hut / DFRobot / Adafruit product pages for the
PVC cable limit of about 100 °C and Adafruit's silicone version up to
125 °C; an eBay listing of the AZDelivery 10 × 3 m pack (€16.07) with
the buyer note on clone chips.

## 5. Assembly services compared (D7, D20)

The estimates in 8.2 use JLCPCB. Other services, as published in
November 2026 (fees and promotions change often; real quotes with the
BOM decide, D7). 🟢 good for one CoSTOS board, 🟡 possible, 🔴 weak.

| Service | Smallest assembled order | Fixed costs for a small order | Where | Fit for one CoSTOS board |
|---|---|---|---|---|
| **JLCPCB** (Economic PCBA) | 🟡 2 boards | setup $8.18, **$3.07 per extended part type** (basic and "preferred extended" parts: none) | China | 🟢 cheapest per board today (8.2); one-sided only, which suits the HAT; LTC2983 usually consigned |
| **PCBWay** | 🟢 1 board | assembly from about $29 plus parts; passives bought with overage (min. 50 pieces) | China | 🟡 true single board; the overage on cheap passives costs little |
| **NextPCB** | 🟢 1 board | promotions for 1–10 boards: up to $200 off the SMT cost, minimum SMT cost $50 | China | 🟡 could be the cheapest single board while the promotion runs |
| **Seeed Fusion** | 🟢 1 board assembled (5 bare boards made) | setup from $25; parts from its Open Parts Library | China | 🔴 limited parts library; the MAX31865 / LTC2983 may not be in it |
| **AISLER** | 🟡 boards in sets of 3 | boards + stencil + parts + assembly fee, priced per project | Germany / EU | 🟡 no import VAT and customs handling, EU-sourced LTC2983; quote with the BOM |
| **Eurocircuits** | 🟢 1–5 boards (PCB proto) | per project; stencil included | Germany, Hungary | 🔴 usually the most expensive; best for fast EU turnaround |

**JLCPCB part categories.** The category of a part decides whether an
order pays a loading fee for it, per part *type* (not per piece):

| Category | What it is | Fee per part type (Economic PCBA) |
|---|---|---|
| **Basic** | a couple of thousand common parts, permanently loaded on the pick-and-place machines | 🟢 none |
| **Preferred extended** | popular parts that are not permanently loaded but treated like basic ones (many were basic before) | 🟢 none |
| **Extended** | everything else; a feeder is loaded just for this order | 🔴 ≈ $3 ($3.07) |

The fee is why a $0.015 capacitor that is "extended" effectively costs
$3.015 on a small order. Two catches: it applies to **Economic** PCBA only
(Standard PCBA charges about $1.53 for every part type, basic or not),
and parts move between categories, so the BOM is checked against the
current lists just before ordering.

**Design rule (D20):** in KiCad, every ordinary part (resistors,
capacitors, AO3400A, 1N4148W, LEDs, TVS and ESD diodes, terminals) is
chosen from JLCPCB's basic or preferred extended parts. Only the special
chips without such an equivalent pay the fee: the MAX31865 (the LTC2983
of the PT edition is consigned; the pump driver, the relay supply switch,
the watchdog and the pump driver supply are built from basic parts,
D22–D25). That is one fee per
order instead of fifteen or more, roughly €25–30 less per order, which matters most for a single
controller (8.2). The same rule helps at other services: fewer special
part types means less setup everywhere.

Once the BOM exists, quotes from JLCPCB, PCBWay, NextPCB and AISLER go
into 8.2.

## 6. Bring-up plan (rev A)

The software side, with the automated tests for steps 4–8
(`costos-bringup watchdog`, `relay`, `pwm`, `s1`, `onewire`) and the
RevB Pi configuration: [bring-up.md](bring-up.md).

1. Visual check, then resistance checks between all rails before power.
2. HAT on the Pi, Pi on its USB-C supply with a USB power meter: current
   rises by well under 200 mA, power LED on.
3. 3.3 V present on the HAT; the voltage doubler (D25) oscillates
   (≈ 15 kHz at C22) and +V_DRV is about 7 V. Switch the Pi's supply on
   and off a few times, and once through a slow ramp from a lab supply:
   the oscillator must start every time. Measure the 5 V on the HAT (at
   C2) idle and with the Pi under load (`stress-ng` on all cores plus a
   USB drive copying): it must stay at or above 4.75 V. Measure the PWM
   high level at J2 (pump connected, 100 % duty), idle and under load:
   it must stay above 5 V. Measure the rise and fall times at J2 at
   4000 Hz with `costos-bringup pwm --hz 4000` (simulated ≈ 0.1 µs; must
   be ≤ 0.5 µs, the top of the 100–4000 Hz range) and note how far they
   would allow the frequency range to go (ARCHITECTURE 5.3). Check that
   the Pi reports no under-voltage (`vcgencmd get_throttled` returns
   `0x0`). Then the comparison: remove R26 (the doubler's 0 Ω output
   link), fit U2 (B0512S) and R25, and measure the same at 12 V.
4. Watchdog (D24): `WD_OK` low after boot, high while a test script
   toggles the heartbeat at 20 Hz, low again within about 5–14 s after it
   stops (scope on C18, and the readback on GPIO 20). Then the window: 0.5 Hz
   and 2 kHz must not hold it on. Then each fault from the table in 8.2
   by hand (lift R49, short C17, …). Last, the 74LVC1G123 (U3, R53)
   against it on the same board.
5. Relay output REL1 with an LED/resistor as dummy load, with and without
   heartbeat.
6. PWM output PUMP1 into a 1 kΩ dummy load, then the real pump (as in
   [Connecting the pump](HARDWARE.md#connecting-the-pump)).
7. Pt1000 inputs with fixed resistors (1000 Ω = 0 °C, 1385 Ω ≈ 100 °C).
   **PT edition** (D26): the Pt1000 front end on all eight channels, also
   an open and a shorted channel (must be reported as faults), then the
   eight real sensors on their cables, compared with the BX Plus readings
   over a day.
   **1-Wire edition**: PT1 on the MAX31865, then the real collector sensor
   on its 2-wire cable.
8. 1-Wire bus scan with one, then five DS18x20: on 1W-A on the PT
   edition, on both buses on the 1-Wire edition. On the Pi 5, check that
   `w1-gpio` works reliably through the RP1 chip; otherwise fit the
   DS2482.
9. Repeat steps 3–8 on the other board (Pi 4 ↔ Pi 5), and on a Pi 3 B / B+
   if one is at hand.
10. Pump driver chains (D22): test the transistor chain H3 (the default)
    against the fallback AND gate + TC4427 chain by jumper, as in the test
    list in section 2.

## 7. Considered: Waveshare ESP32-P4-WIFI6-DEV-KIT

The Waveshare ESP32-P4-WIFI6-DEV-KIT has the Pi form factor and a
40-pin header, so a microcontroller version could in principle use the
same HAT. The pin maps were checked against each other (header
silkscreen and the board schematic, November 2026):

- 5 V, 3.3 V and GND are on the same pins as on the Pi.
- The board's 3.3 V buck (MP1658, 3 A) has plenty of headroom; the HAT
  needs under 50 mA.
- The USB inputs appear to be ORed through a P-MOSFET and a Schottky
  diode. Same rule as on the Pi: one supply at a time.
- I²C (pins 3/5, GPIO7/8) is shared with the on-board audio codec. It
  only matters if the DS2482 is ever fitted.

Three HAT signals land on pins the P4 board uses itself:

| HAT signal | Pi header pin | P4 GPIO there | Used on the P4 board for | Free P4 pin instead |
|---|---|---|---|---|
| SCLK | 23 | GPIO0 | 32.768 kHz crystal (via R29, 0 Ω) | 37 (GPIO47) |
| REL1 | 22 | GPIO1 | 32.768 kHz crystal (via R33, 0 Ω) | 31 (GPIO26) |
| PWM2 (unfitted) | 35 | GPIO53 | audio amplifier enable (via R73, 0 Ω) | 33 (GPIO48) |

There are two ways to fit the HAT to the P4:

- **Move the three signals.** The HAT then no longer works on a Pi,
  because the Pi's SPI clock is fixed to pin 23.
- **Remove R29/R33 on every P4 board.** This costs the board's RTC
  crystal, and PWM2 still has to move.

**Decision D14: CoSTOS stays on the Raspberry Pi.** More people already
own one, and Linux gives more flexibility for the web interface,
VictoriaMetrics buffering, updates and add-ons. The P4 stays a possible
later port. If it is ever done, the "move the three signals" variant
above is the starting point. The full cost and capability comparison of the Pi
against the ESP32-S3, RP2350 and ESP32-P4, and the P4 boards considered,
are in [ARCHITECTURE 13](ARCHITECTURE.md#13-platform-comparison-pi-or-microcontroller).

## 8. Relay supply switch and watchdog without fee parts (D23, D24)

After the transistor chain (D22), four part types still paid JLCPCB's
loading fee of about €2.80 per order: the MAX31865, the 74LVC1G123
watchdog, the B0512S DC/DC and the TPS22918 relay supply switch. Two of
them do simple jobs that transistors could do: the switch and the
watchdog. Prices from LCSC/JLCPCB, November 2026.

### 8.1 Relay supply switch

The job: give the relay outputs their 5 V only while `WD_OK` is high,
and switch it off when `WD_OK` is low, floating, or the Pi is off.

```
 +5V ───────┬──────────────── S ┐
            │                   Q12 AO3401A (P-MOSFET)
           R45 100 kΩ         D ├──── +5V_REL ─► REL1, REL2
            │                 G ┘
            ├───────────────────┘
            │
            C  Q13 MMBT3904 (NPN)
 WD_OK ─R46 10 kΩ─B
            E      R47 100 kΩ from B to GND
            │
           GND
```

- `WD_OK` high → Q13 conducts → the gate of Q12 is pulled to 0 V
  (V_GS = −5 V) → Q12 conducts with about 60 mΩ → the relays have power.
- `WD_OK` low or floating → Q13 is off → R45 holds the gate at 5 V →
  Q12 is off. R47 keeps Q13 off while the Pi boots.
- With a 100 mA relay coil the drop across Q12 is about 6 mV.

| | **TPS22918 (until now)** | **AO3401A + MMBT3904 (D23)** |
|---|---|---|
| JLCPCB category | 🔴 extended: loading fee ≈ €2.80 per order | 🟢 both basic: no fee |
| Part cost | 🟢 $0.14 | 🟢 ≈ $0.03 incl. three resistors |
| Off without `WD_OK` (fail-safe) | 🟢 | 🟢 |
| Soft start, output discharge | 🟢 built in | 🟡 none; harmless for a relay coil or an SSR input |
| Easy to explain | 🟡 "a load-switch chip" | 🟢 "the transistor pulls the gate down" |
| Parts on the board | 🟢 1 | 🟡 5 (two transistors, three resistors) |
| One part shorted | 🟡 relay supply always on; the GPIO-driven relay MOSFETs still decide | 🟡 same |
| **Saved, price for one** | — | 🟢 **≈ €3** (1-Wire and PT editions; the 1-Wire Lite has no relay output) |
| **Saved per board, group of 5** | — | 🟢 **≈ €0.70** |

**Decision:** adopted. Designators Q12, Q13, R45–R47; C11 and C12 stay
as input and output capacitors. U7 is gone.

### 8.2 Watchdog: a capacitor that the software must keep charged (D24)

**The job:** let the pump signal and the relay supply through only while
the software is demonstrably alive, and stop both within a few seconds
when it is not, whatever the GPIOs do. After power-up everything stays
off until the software starts.

**The idea.** A MOSFET gate draws no current, so a charged capacitor
alone keeps it on. The software keeps the capacitor charged with a fast
heartbeat; resistors drain it all the time. When the heartbeat stops,
the capacitor empties and the MOSFETs switch off.

```
                    C17 470 nF  C19 470 nF
GPIO24 ─R48 4.7 kΩ─●──┤├────────┤├──●──►|── D19 1N4148W ──●── WD_OK ──► gates of Q5, Q13, Q14 (AO3400A)
(heartbeat 20 Hz)  │                │                     ├──────────┬──────────┐
                  ═══ C16           ▲ D20 1N4148W        ═══ C18    ▯ R49      ▯ R50
                   │ 100 nF         │                     │ 10 µF   │ 2.2 MΩ   │ 2.2 MΩ
                  GND              GND                   GND       GND        GND

 Q14 (gate on WD_OK) ── drain: WD LED D3 with R5 to +3V3, R51 10 kΩ to +3V3, readback to GPIO20 (pin 38)
```

- **R48 with C16** is a low-pass filter (about 340 Hz): a pin toggled
  much faster, for example by a program stuck in a loop, gets through
  too weakly to charge anything.
- **C17/C19 with D20 and D19** is a charge pump: each falling edge lets
  the coupling capacitors recharge through D20, each rising edge pushes
  charge through D19 into C18. Only a change does that: a pin stuck high
  or stuck low pumps nothing, and the DC level never reaches C18. The
  coupling capacitors are small compared with C18, so one slow edge adds
  little: a heartbeat that is too slow does not hold it on.
- **C18 with R49 ∥ R50** sets the timeout (τ ≈ 11 s). Long on purpose:
  the watchdog only ever switches **off**, so a few seconds more do not
  matter (a hung controller does no harm within seconds; overheating
  takes minutes), while a long time constant rides through Linux stalls
  of several seconds, makes the MOSFET's threshold spread matter less,
  and makes a single stray edge count for little.
- **Q5** (pump chain, in series with the PWM switch Q4), **Q13** (relay
  supply switch, D23) and **Q14** (WD LED and readback) are AO3400A whose
  gates sit on `WD_OK`, the voltage on C18. Q5 and Q13 replace two MMBT3904 and their base
  resistors.
- **Readback (GPIO20, pin 38):** a pin no edition uses and no overlay
  claims (CE1 / GPIO7 would need `spi0-1cs`). Reads Q14's drain, low
  while the watchdog is on. Never the capacitor itself: a GPIO's pull-up
  or pull-down at boot would charge or drain C18.
- **Software:** a small task toggles GPIO24 every 25 ms, but only while
  the last control cycle succeeded less than about 1 s ago. A hung
  control loop therefore stops the heartbeat as well. Hardware PWM must
  not drive the heartbeat: it keeps running when the software hangs. At
  each start the self-test stops the heartbeat, measures how long the
  readback takes to go high (metric `costos_watchdog_timeout_seconds`)
  and raises an alarm outside about 3–20 s.
- **Bench override:** JP1 ties `WD_OK` to +3V3 through R52 10 kΩ (open
  by default).

**Simulated** (time-step simulation, 1N4148 diode model, AO3400A gate
threshold 0.65–1.45 V by the datasheet):

| Heartbeat | `WD_OK` | Result |
|---|---|---|
| 20 Hz (normal) | 2.34 V | 🟢 on, MOSFETs fully switched |
| 5 Hz / 200 Hz | 1.65–1.67 / 2.36 V | 🟢 on: the exact rate does not matter much |
| 2 Hz / 1 Hz | 1.01–1.05 / 0.60–0.65 V | 🟡 in between: a MOSFET at the low end of its threshold range may conduct a little |
| 0.5 Hz / 0.25 Hz (too slow) | 0.32–0.35 / 0.16–0.17 V | 🟢 off |
| 2 kHz (too fast, a runaway loop) | 0.20 V | 🟢 off (without the filter: 2.56 V, held on) |
| Stuck high or low (stops at t = 0) | below 1.45 V after 5 s, below 0.65 V after 14 s, 0.3 V after 22 s | 🟢 off within about 5–14 s, depending on the MOSFET |
| Linux stalls 1 s / 3 s / 5 s | lowest 2.13 / 1.78 / 1.48 V | 🟢 stays on, no false trip |
| Power-up | 0 V until the heartbeat starts, then on within about 2 s | 🟢 off while the Pi boots |
| One drain resistor open | timeout 12–30 s | 🟢 still stops, slower |
| One coupling capacitor shorted | 2.48 V, timeout 6–15 s | 🟢 works as before |

**Why the capacitor watchdog and no longer the 74LVC1G123:**

| | **74LVC1G123 (until now)** | **NE555 (considered)** | **Capacitor watchdog (D24)** |
|---|---|---|---|
| JLCPCB category | 🔴 extended: fee ≈ €2.80 per order | 🔴 extended: fee | 🟢 all basic parts: no fee |
| Part cost | 🟡 $1.48 | 🟢 ≈ $0.10 + PNP, capacitors | 🟢 ≈ $0.05 for twelve small parts |
| **Saved, price for one** | — | ≈ €1 | 🟢 **≈ €4 on every edition** (1-Wire, 1-Wire Lite, PT) |
| Supply | 🟢 3.3 V | 🔴 5 V (4.5–16 V) | 🟢 none of its own: the heartbeat pin powers it |
| Easy to explain | 🟡 "a retriggerable monostable" | 🟡 "a 555 as missing-pulse detector" | 🟢 "the software has to keep a capacitor charged" |
| Heartbeat | 🟢 one toggle per control cycle (edge every 2 s) | 🟢 same | 🟡 a 20 Hz task, gated by the control loop |
| Stuck high / stuck low | 🟢 off | 🟢 off | 🟢 off |
| Too slow | 🟡 accepted down to the timeout | 🟡 same | 🟢 0.5 Hz and slower: off |
| Too fast (runaway loop toggling) | 🔴 accepted: every edge retriggers | 🔴 accepted | 🟢 rejected by the input filter (window watchdog) |
| Timeout | 🟢 ≈ 3 s, set by one RC | 🟢 set by one RC | 🟡 about 5–14 s: depends on the MOSFET threshold; long on purpose (it only switches off); measured at every start |
| Switch-off | 🟢 sharp | 🟢 sharp | 🟡 over about 1–2 s while the gate passes the threshold; harmless for a pump signal and a relay |
| Linux stall | 🟡 up to about 1 s | 🟡 same | 🟢 up to about 5 s |
| One part fails, watchdog stays on | 🔴 output stuck high | 🔴 output stuck high | 🟢 none (only Q5/Q13 themselves, as with any switch) |
| Software sees its state | 🔴 only through the pump output | 🔴 same | 🟢 readback on GPIO20, timeout measured at every start |
| Parts on the board | 🟢 1 chip + RC | 🔴 chip, PNP, 3–4 R/C | 🟡 12 small parts; Q5 and Q13 replace transistors already there |
| Layout | 🟢 ordinary | 🟢 ordinary | 🟡 `WD_OK` is a high-impedance node: short, kept clean, no flux residue |

**Failure of a single part:**

| Part | Open | Short |
|---|---|---|
| C17 or C19 (coupling, in series) | 🟢 nothing pumped → off | 🟢 the other still blocks DC: works as before |
| D20 (clamp) | 🟢 the coupling capacitors cannot recharge → off | 🟢 nothing pumped → off |
| D19 (rectifier) | 🟢 off | 🟢 no rectification → off |
| C18 (hold) | 🟡 gates follow the pulses: the pump signal is chopped at 20 Hz, the PWM output check raises an alarm | 🟢 off |
| R49 or R50 (drain, in parallel) | 🟢 timeout about doubles (12–30 s); the start-up measurement raises an alarm | 🟢 off (cannot charge) |
| R48 (filter) | 🟢 off | 🟡 filter gone: fast toggling is accepted again; otherwise works |
| Q14 (LED, readback) | 🟡 LED off, readback reads "off": the self-test raises an alarm | 🟡 LED on, readback reads "on": the self-test raises an alarm |
| Q5 / Q13 | 🟢 pump or relays off | 🔴 that path is no longer gated, as with any switch; the other path still stops, and the self-test sees the pump output keep running |
| 74LVC1G123, for comparison | 🟢 output low → off | 🔴 output stuck high → stays on; found only through the pump output |

**Improvements adopted (each costs less than a cent):**

| # | Improvement | What it fixes |
|---|---|---|
| 1 | Two drain resistors in parallel (R49 ∥ R50) | One open: the timeout doubles instead of the watchdog staying on for minutes |
| 2 | Two coupling capacitors in series (C17 + C19), small against C18 | One shorted: still no DC path. Small coupling capacitors also turn heartbeats of 0.5 Hz and slower away |
| 3 | Readback on GPIO20 through Q14 | Software sees the watchdog; the self-test measures the real timeout at every start |

Considered and not adopted: a second MOSFET with feedback for a sharp
switch-off with hysteresis (the slow switch-off is harmless for a solar
pump, and it is harder to explain), and a shorter time constant to
narrow the window at the slow end (Linux stalls would trip it).

**Decision:** adopted. Rev A carries the 74LVC1G123 (U3) as well, not
fitted, with a 0 Ω link R53 from its output to `WD_OK`; bring-up can
compare both. Designators: R48–R53, C16–C19, D19, D20, Q14; Q5 and Q13
become AO3400A (R34, R46 and R47 go).

## 9. One 1-Wire build: a voltage doubler instead of the DC/DC (D25)

Until D25 the 1-Wire edition came in two builds: the normal build with a
12 V DC/DC (B0512S) for the pump signal and a relay output, and the
1-Wire Lite, which ran the pump signal from the Pi's 5 V and left the
relay output out. The normal build had three advantages; each can now be
had for cents:

| What the normal build had | Why it mattered | Since D25 |
|---|---|---|
| REL1 relay output | heating-profile pumps (no signal = full speed, so only cutting the power stops them), on/off loads, an optional cut-off relay | 🟢 fitted on every board: no fee part since D23, ≈ €0.20 |
| 12 V pump signal, large margin | the pump needs a high level of 4–24 V; the 1-Wire Lite gave ≈ 4.8 V, ≈ 4.1 V in the worst case | 🟢 the doubler gives 6–7 V, 5.2 V in the worst case |
| An isolated DC/DC | — | nothing lost: the driver chain ties the 12 V return to the Pi's ground, so the isolation was never used |

### 9.1 The doubler

```
 +5V ──┬── R54 1 kΩ ──┬─ C20 4.7 nF ─┐       ┌── R55 1 kΩ ──┐
       │              │ (Q15 C)      └ Q16 B │              │ (Q16 C) = OSC
       ├── R56 10 kΩ ─┘ Q15 B ─ C21 4.7 nF ── Q16 C          │
       └── R57 10 kΩ ── Q16 B        Q15, Q16 MMBT3904, emitters to GND
                                     two-transistor oscillator, ≈ 15 kHz

 OSC ──┬─► Q17 MMBT3904 (collector +5V) ─┐
       └─► Q18 MMBT3906 (collector GND) ─┴── SW ── C22 2.2 µF ──● A
                                                                 │
 +5V ─────────────────── D21 1N4148W ──►|────────────────────────●
                                                                 │
                         A ── D22 1N4148W ──►|── +V_DRV ── C23 10 µF to GND
```

- **Q15/Q16** form the classic two-transistor oscillator (astable
  multivibrator), about 15 kHz, square wave.
- **Q17/Q18** are a push-pull pair: they let the oscillator's weak
  output switch C22 hard between about 0.8 V and 4.3 V.
- **C22, D21, D22** are the doubler: while SW is low, C22 charges to
  about 4.3 V through D21; when SW goes high, C22's other side is lifted
  by the same swing and D22 passes that into C23. +V_DRV ends up at
  5 V + swing − two diode drops ≈ 7 V.
- The oscillator runs all the time, independently of the Pi's software.
  It draws about 10 mA from the Pi's 5 V.

### 9.2 Simulated (ngspice, standard 2N3904/2N3906/1N4148 models)

The netlists and a script that re-runs them are in
[tools/sim](../tools/sim/README.md); they also cover the H3 correction
(section 2) and the capacitor watchdog (8.2).

The pump input is modelled as a resistor and an LED, like the
optocoupler inside the pump: 2.2 kΩ for a normal pump (≈ 2–3 mA), 470 Ω
as a stress case (≈ 10 mA, the maximum Grundfos allows at 24 V). The
chain is H3 with the corrected Q7 drive (section 2), R9 = 100 Ω.

| At the pump terminal, PWM high | Pi's 5 V | 1-Wire Lite (5 V) | **Doubler (D25)** | Normal build (12 V) |
|---|---|---|---|---|
| Normal pump | 5.0 V | 4.80 V | 🟢 **6.66 V** | 9.82 V |
| Normal pump, Pi flags under-voltage | 4.63 V | 4.45 V | 🟢 **6.00 V** | 9.82 V |
| Stress pump (≈ 10 mA) | 5.0 V | 4.39 V | 🟢 **5.79 V** | 6.80 V (R9 470 Ω) |
| Stress pump, under-voltage | 4.63 V | 🟡 4.09 V | 🟢 **5.23 V** | 6.80 V |
| Strong supply, normal pump | 5.25 V | 5.04 V | 🟢 7.11 V | 9.82 V |

| Other cases | Result |
|---|---|
| PWM low | 🟢 0.02 V (Q7 pulls the terminal down) |
| Rise / fall time at the terminal | 🟢 about 0.07 / 0.13 µs: far below the 2 µs at 1000 Hz and the 0.5 µs at 4000 Hz the edge rule needs |
| Short circuit at the terminal, PWM 100 %, 5.25 V | 🟢 +V_DRV drops to 5.1 V; R9 takes 0.24 W (½ W part), Q6 10 mW, the Pi supplies 107 mA. Nothing overheats |
| Oscillator dead (a transistor open) | 🟢 +V_DRV ≈ 3.8 V, pump terminal 3.66 V: a solar pump stops or runs weakly; the readback (R31 12 kΩ / R32 8.2 kΩ) sees only 1.5 V and reports "output low while commanded" → alarm |
| Start-up, supply ramp 1 µs / 1 ms / 50 ms / 500 ms | 🟢 oscillates every time, +V_DRV 6.97 V (a two-transistor oscillator can lock up on a slow ramp; checked again at bring-up) |
| Supply current, oscillator and doubler | 🟡 ≈ 10 mA more than without; irrelevant for the Pi's supply |

### 9.3 What changes on the board

| | Normal build until now | 1-Wire Lite until now | **One build (D25)** |
|---|---|---|---|
| Driver supply | 🟡 B0512S 5 V → 12 V, isolated, fee part | 🟡 Pi's 5 V through R26 (0 Ω) | 🟢 doubler from basic parts, ≈ 7 V |
| Pump signal (normal pump) | 🟢 9.8 V | 🟡 4.8 V | 🟢 6.7 V |
| R9 / D4 / R31 | 470 Ω / SMBJ13A / 27 kΩ | 100 Ω / SMBJ6.0A / 6.8 kΩ | 🟢 one set: 100 Ω ½ W / SMBJ13A / 12 kΩ |
| 0 Ω selection R25/R26 ("never both") | 🔴 needed | 🔴 needed | 🟢 gone |
| REL1 | 🟢 | 🔴 not fitted | 🟢 fitted |
| Heating-profile pumps | 🟢 with REL1 | 🔴 refused by the setup wizard | 🟢 with REL1 |
| Fee parts | MAX31865, B0512S | MAX31865 | 🟢 **MAX31865 only** |
| Price for one | ≈ €69 | ≈ €62.50 | 🟢 **≈ €63** |
| Group of 5, per board | ≈ €19.70 | ≈ €17.50 | 🟢 **≈ €18** |
| Parts on the driver supply | 6 (U2, C3, C4, R2, R25, R26) | 1 (R26) | 🟡 13 small parts |

Dropped: U2 (B0512S), C3, C4, R2 (U2 and R25 stay as unfitted rev A
footprints). Added: Q15–Q18, R54–R57, C20–C23, D21, D22, R26 now as
the doubler's 0 Ω output link. The PT edition uses the same doubler and drops its
B0512S too.

**Decision:** adopted. The 1-Wire edition has one build; the name
"1-Wire Lite" is retired. The doubler reaches +V_DRV through a 0 Ω link (R26).
Rev A keeps a footprint for the B0512S (U2, not fitted, with its own
0 Ω link R25) so bring-up can compare the doubler with the 12 V supply
on the same board; never fit R25 and R26 together. Released boards drop
U2 and R25.

## 10. Single faults on the board, simulated (2026-12-10)

What happens when one part fails, open or short, and whether CoSTOS
notices. **Method** (`python3 tools/sim/faults.py --md`, ngspice, about
4 minutes): the voltage doubler, the H3 driver chain with the watchdog
switch Q5, the TVS D4 and the readback divider as one netlist; every part
fails once open (gone) and once short (its main path at 0.1 Ω; a
transistor collector to emitter). Three cases each, the ones that matter
for a solar (PWM2) pump:

| Case | Command | Watchdog | Must give |
|---|---|---|---|
| run | PWM 50 % at 500 Hz | on | the pump follows |
| 0 % | PWM 0 % | on | stop |
| watchdog off | PWM 50 % | off | stop |

At the terminal (a normal pump: 2.2 kΩ and an LED, like its
optocoupler): above 4 V a high, below 1 V a low, between "unsure"; a
constant high is full speed for a PWM2 pump. The readback (R31/R32 →
GPIO 6) counts as "found" only when the Pi sees a sure high where a low is
expected or the other way round (above 2.0 V / below 0.8 V); a level
between is "uncertain", since the Pi may read it either way. **Today** a
readback mismatch is only logged; **with the trip** (proposal P1 below)
it would stop the heartbeat, so the watchdog switches the output off.

### 10.1 The pump signal path

| Part | Fault | +V_DRV | Pump sees: run / 0 % / watchdog off | Outcome | Readback | Today | With the trip |
|---|---|---|---|---|---|---|---|
| R54–R57, C20–C22, Q15–Q18 (the oscillator and follower, 20 faults) | open or short | 3.8 V | unsure / stop / stop | doubler stops, the terminal reaches about 3.6 V: pump runs weakly or not | uncertain: the GPIO sees about 1.5 V | 🟡 | 🟡 |
| none | - | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| D21 | open | 0.5 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| D21 | short | 4.4 V | follows / stop / stop | no effect | not seen by the readback (uncertain: PWM readback) | 🟢 | 🟢 |
| D22 | open | 0.0 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| D22 | short | 4.5 V | follows / stop / stop | no effect | not seen by the readback (uncertain: PWM readback) | 🟢 | 🟢 |
| C23 | open | 5.3 V | follows / stop / stop | no effect | not seen by the readback (uncertain: PWM readback) | 🟢 | 🟢 |
| C23 | short | 0.2 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| R7 | open | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| R7 | short | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| R33 | open | 7.5 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| R33 | short | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| Q4 | open | 7.5 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| Q4 | short | 6.8 V | full / full / stop | pump runs although 0 % is commanded; the watchdog stops it | found: PWM readback, readback at 0 % | 🔴 | 🟡 |
| Q5 | open | 7.5 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| Q5 | short | 7.0 V | follows / stop / follows | the watchdog no longer stops the pump (one layer lost) | only at bring-up (see below) | 🟡 | 🟡 |
| R35 | open | 7.7 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| R35 | short | 5.8 V | unsure / stop / stop | pump signal weak (about 3.6 V): runs weakly or not | not seen by the readback (uncertain: PWM readback) | 🟡 | 🟡 |
| R36 | open | 6.5 V | unsure / unsure / unsure | pump runs although 0 % is commanded, the watchdog can't stop it | not seen by the readback (uncertain: PWM readback, readback at 0 %, watchdog test) | 🔴 | 🔴 |
| R36 | short | 7.1 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| Q6 | open | 7.2 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| Q6 | short | 6.4 V | full / full / full | pump runs although 0 % is commanded, the watchdog can't stop it | not seen by the readback (uncertain: PWM readback, readback at 0 %, watchdog test) | 🔴 | 🔴 |
| R9 | open | 7.2 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| R9 | short | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| R37 | open | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| R37 | short | 5.7 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| Q7 | open | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| Q7 | short | 5.7 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| R38 | open | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| R38 | short | 5.7 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| D4 | open | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| D4 | short | 5.7 V | stop / stop / stop | pump can't run (no yield) | found: PWM readback | 🟡 | 🟡 |
| R31 | open | 7.0 V | follows / stop / stop | no effect | found: PWM readback | 🟢 | 🟢 |
| R31 | short | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| R32 | open | 7.0 V | follows / stop / stop | no effect | not seen by the readback | 🟢 | 🟢 |
| R32 | short | 7.0 V | follows / stop / stop | no effect | found: PWM readback | 🟢 | 🟢 |

The other 16 faults (R7 open and short, R33 short, R9 short, R37 open
and short, Q7 open, R38 open, D4 open, R31 and R32 open and short, the
doubler's D21/D22 short and C23 open): 🟢 no effect on the pump. R31
open and R32 short leave the readback always low: a false "PWM readback"
alarm, and with P1 a needless stop (the safe side).

**What this shows:**

| Finding | Faults | Today | Rating |
|---|---|---|---|
| Most faults end in "pump can't run" and the readback finds them | Q4, Q5, Q6, R9, R33, R35, R36 open; Q7, R38, D4, R36 short; the doubler's rectifier | no solar heat, "PWM readback" in the log | 🟡 fail-safe, as designed (HAT-1wire 11.1) |
| A dead doubler leaves about 3.6 V at the terminal | the 20 oscillator parts | the pump runs weakly or not; the readback sits at 1.5 V, uncertain; the "no circulation" alarm sees it (and the pump feedback, once it is checked: ARCHITECTURE 6.2) | 🟡 |
| **Q4 short: full speed while 0 % is commanded** | Q4 C–E | the watchdog would stop it, the readback sees it ("high at 0 %"), but nothing acts: the pump runs at night until someone reads the log | 🔴 → 🟡 with P1 |
| Q5 short: the watchdog layer is lost | Q5 D–S | normal operation unchanged. **Correction (2026-12-10):** costosd's watchdog test runs with the PWM at 0 % and reads only the watchdog's own readback (GPIO 20), so it can't see whether Q5 still cuts the output; only `costos-bringup watchdog` (PWM at 100 %, terminal watched) finds it. The simulation's "watchdog off" case counted the PWM readback, which the daemon doesn't look at then | 🟡 found at bring-up only; with D33 a second layer (🟢) |
| **Q6 short: full speed, the watchdog can't stop it** | Q6 C–E (the high-side switch) | the terminal never goes below 4.3 V; the readback sees 1.7 V, uncertain; only the "night circulation" alarm (and the pump feedback, once checked) notices, and nothing on the board can stop it | 🔴 → 🟡 with P1 + P2 + P3 |
| **R36 open: the terminal sits at 2.2 V at 0 %** | R36 open (Q6's base pull-up) | Q6 and Q7 fight; whether a pump reads 2.2 V as high is not known; the readback sees 0.9 V, uncertain | 🔴 → 🟡 with P1 + P2 + P3 |

The rule "every fault ends in pump stopped" (HAT-1wire 11.1) therefore
holds for all but three faults, two of which (Q6, R36) no software can
fix on today's board: a single high-side switch has no second switch
behind it.

### 10.2 Proposals

| # | Change | Fixes | Cost | Rating |
|---|---|---|---|---|
| **P1** ✔ built | **Software trip:** a readback that is high while 0 % is commanded (5 s), or never matches while the watchdog is on (10 s), or a failed watchdog test makes CoSTOS stop the heartbeat for good (alarm, banner, metric `pwm_trip`; a restart tests again). Not on the "night circulation" alarm after all: gravity circulation through a weak check valve looks the same, and the pump inhibit already covers the alarms that need it; with P3 the readback sees Q6 and R36 directly | Q4 short (🔴 → 🟡); the precondition for P2 | none, software | 🟢 |
| **P2 (D33)** ✔ adopted | **The driver's supply switched by the watchdog**, like the relay supply (4.5): a P-MOSFET (AO3401A) between +V_DRV and Q6/R36, its gate pulled up by 100 kΩ and down by an N-MOSFET (AO3400A) on WD_OK through 1 kΩ. Simulated with `--gated`: Q6 short and R36 open now end in "stop" once the watchdog is off; Q5 short becomes 🟢 (two layers); none of the four new parts adds a 🔴 (Q19/Q20 open, R58 short: pump can't run, found) | Q6 short, R36 open (with P1 and a detection) | ≈ €0.05, 4 basic parts | 🟢 |
| **P3 (D33)** ✔ adopted | **A readback with a threshold:** an NPN (base from the terminal through a divider, ≈ 2 V threshold) pulling GPIO 6 low against a pull-up, instead of the R31/R32 divider, so every level above about 2 V reads as a sure high. Then Q6 short (4.3 V) and R36 open (2.2 V) are found at 0 % | detection for P1 | ≈ €0.03, 1 transistor, 2 resistors (R31/R32 stay, with new values); the software reads the line active low (done) | 🟢 simulated (10.3) |
| — | REL1 with an SSR in the pump's mains (exists, optional) | everything: a second, independent stop | ≈ €15 (SSR) | 🟢 for installations that want it; the reference installation doesn't use REL1 |

**Decision (owner, 2026-12-10): all three, after a first "noted only".**
The three 🔴 faults are also unwanted *starts*: a shorted Q4 or Q6, or an
open R36, put the signal on as soon as the board has power (and the
watchdog is on, for Q4), so after a power cut on a sunny day the pump
would start into a hot collector, which the collector emergency stop
(130 °C) could not prevent. **P1 is built** (`costosd` `hat.rs`, "the
trip"); **P2 and P3 are D33** (section 1, schematic block 7 in
`docs/img/hat-sch-pwm.svg`).

### 10.3 With D33 and the trip, simulated

`python3 tools/sim/faults.py --md --gated --threshold`: the same faults
plus the seven new parts. Only what differs from 10.1:

| Part | Fault | Pump sees: run / 0 % / watchdog off | Readback | Today (10.1) | With D33 and the trip |
|---|---|---|---|---|---|
| Q4 | short | full / full / stop | found at 0 % | 🔴 | 🟡 the trip stops it within 5 s, then the watchdog |
| Q6 | short | full / full / stop | found at 0 % (now a sure high) | 🔴 | 🟡 the trip, then Q19 cuts the supply |
| R36 | open | unsure / unsure / stop | found at 0 % | 🔴 | 🟡 as Q6 |
| Q5 | short | follows / stop / stop | — | 🟡 one layer | 🟢 Q19 is the second layer |
| The doubler's oscillator parts, R35 short | — | unsure (3.6 V) / stop / stop | not seen: 3.6 V reads as high now | 🟡 | 🟡 the "no circulation" alarm sees it |
| R31 short (the new base resistor) | — | unsure / stop / stop | not seen | 🟢 (as divider) | 🟡 loads the terminal like a weak driver |
| Q19, Q20 open; R58 short | — | stop / stop / stop | found | — | 🟡 pump can't run |
| Q19, Q20 short; R58, R59 open or short; Q21, R60 | — | follows / stop / stop | — | — | 🟢 |

**No 🔴 left.** Two follow-ups from the review (2026-12-10, built): a
terminal stuck high from the start is caught by one readback right after
the self-test, about 2 s after the watchdog comes on, instead of after
the whole self-test plus 5 s; and while tripped the control is held at
0 % (`CycleState::with_output_off`), so the page, the metrics and the
counters show the pump as it really is. The readback keeps its timing: at 4 kHz it measured
40.4 % for 40.3 % at the terminal (Q21's storage time is a few hundred
ns). What D33 costs on the board: seven basic parts, ≈ €0.05, room
beside the driver chain; the KiCad project still needs them (rev B).

With P1 + P2 + P3 every single fault in the pump path ends in "stop" or
"can't run". Until then: the "night circulation" alarm is the backstop for
Q6 and R36, and the pump would run against
the store (night cooling), not dangerously.

### 10.4 Gemini's rev B board, simulated (2026-12-10)

**The board that will be ordered is not the circuit this page and
HAT-1wire describe.** Gemini's rev B (branch `CoSTOS_Hats_2026_12_02_v2`,
"ready to order" in 4.2) realises the same functions differently:

| Function | These docs (H3, D22–D25) | Gemini's rev B |
|---|---|---|
| Pump output | H3: Q4 + Q5 in series, Q6 PNP to the supply, Q7 NPN pull-down | class B: Q4 + Q5 (AO3400A) in series, Q8 S8550 pre-driver, Q6 MMBT3904 / Q7 S8550 emitter followers, R9A + R9B 200 Ω, D4a/D4b clamps |
| Readback | R31 12 kΩ / R32 8.2 kΩ | R31 22 kΩ / R32 10 kΩ, D18 clamp to 3.3 V: 2.32 V at 7.43 V, close to the Pi's 2.0 V |
| Driver supply | transistor doubler | LM393 oscillator (U3) and a CMOS charge pump (Q17/Q18), ≈ 7.4 V |
| Watchdog | capacitor watchdog, MOSFET threshold, ≈ 5–14 s | LM393 dual Schmitt (U4), C18 38 µF, R49 ∥ R50 500 kΩ: **WD_OK off ≈ 18.4 s**, relay ≈ 16.1 s; red fault LED D36 |
| 1-Wire | 3.3 V logic, 5 V supply (D34) | **5 V bus** (supply and DQ), 2N7002 level shifters (Q19/Q20), TL431 clamps, Schottky blockers: D34 is already there |

`python3 tools/sim/faults.py --md --revb` runs the single faults on rev
B's output stage (from its own `spice/CoSTOS_HAT_RevB_Full_Sim.cir`,
supply as an ideal 7.43 V):

| Rev B as uploaded | Faults that run the pump against CoSTOS | Rating |
|---|---|---|
| Today | **Q4 short** (watchdog stops it, readback uncertain at 1.9 V), **Q5 short** (layer lost), **Q8, Q6, D4a short** (full speed, the watchdog can't stop them) | 🔴 five |
| `--gated` (D33's switched supply in front of Q8, R36, Q6, D4a) | Q4 and Q8 short: the watchdog would stop them, but the readback (1.9 V) doesn't see them | 🔴 two |
| `--gated` and **R31 22 kΩ → 10 kΩ** (ratio 0.5; D18 clamps the 3.7 V, ≈ 0.35 mA) | none: every fault ends in "stop" or "can't run", with the trip | 🟢 |
| `--gated --threshold` (D33's transistor readback) | none | 🟢 |

**So D33 on rev B is: the switched driver supply (4 parts) and R31 =
10 kΩ** — in both editions since Gemini's upload of 11 Dec (Q25, Q26,
R62, R63; checked in 4.2). The transistor readback isn't needed there, because rev B's
faults all go to a full high, never to a middle level; one resistor
value is simpler. The software reads GPIO 6 as before (not inverted).

**Watchdog timeout:** rev B's ≈ 18.4 s sits just under CoSTOS's 20 s
limit; with ±20 % capacitors it can pass it and raise "timeout outside
3–20 s" at every test. R49 and R50 470 kΩ (instead of 1 MΩ) halve it to
≈ 9 s, the middle of the 5–14 s these docs plan with.

### 10.5 The other blocks (by analysis, not simulated)

| Block | Fault | What happens | CoSTOS sees it | Rating |
|---|---|---|---|---|
| Watchdog (C17–C19, D19, D20, R48–R50, Q14) | any one part | 8.2's table: every fault ends in "off" or a measured timeout outside 3–20 s | the watchdog test, every start and every night; banner | 🟢 |
| S1 front end: a reference resistor or its MOSFET open | that window stuck → calibration fails | S1 `ReadError` → sensor fault → pump off, alarm | 🟡 no yield, found |
| S1: a select MOSFET shorted (two paths in parallel) | every window measures a parallel combination | expected: the fit finds no consistent `v_sat` (`ConvertError::SelfTest`) → S1 fault; not simulated yet | 🟡 found (expected) |
| S1: a reference drifts by a few tenths of a % | the fit follows the wrong reference | not found: S1 reads off by up to a few K (3 references, 3 parameters: no spare to check) | 🟡 a fourth reference or the shadow comparison would catch it; the S1 offset check against the BX (bring-up 4.2) does once |
| S1: comparator, ramp capacitor, divider | stuck or wrong | stuck: `OpenCircuit`/`ShortCircuit`; drift: calibrated out by the references | 🟢 |
| S1 sensor or cable open / short | — | `OpenCircuit` / `ShortCircuit` → pump off, alarm (the collector is the ΔT's input) | 🟢 |
| 1-Wire bus: pull-up open, series resistor open, DQ shorted | that bus silent | its sensors `Missing`; S2 on bus A → no control → pump off, alarm; bus B only measured sensors | 🟡 bus A, 🟢 bus B |
| 1-Wire: polyfuse tripped (5 V sensor supply, D34) | both buses silent or 85 °C power-on values | `Missing` / power-on value rejected → as above | 🟡 found |
| Pump feedback input: pull-up open, series resistor open | input constant | the feedback is read but not yet checked (ARCHITECTURE 6.2); no effect on the control | 🟢 |
| REL1: MOSFET short | relay always on while the watchdog is on | the watchdog still switches the relay supply off (Q13) | 🟡 one layer |
| REL1: MOSFET open | relay never on | a pump behind REL1 never runs; the reference installation doesn't use REL1 | 🟡 |
| Pi supply sagging | the pump signal falls twice as fast as the 5 V, from 6.66 V | "supply under-voltage" alarm (the Pi's own flag); the pump signal outlasts the Pi (11.1) | 🟢 |

