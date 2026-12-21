# Reference installation

This is the system CoSTOS is built to control first. It is the **acceptance
spec**: CoSTOS is ready to replace the existing controller when it
reproduces its behaviour for this installation (see
[Migration](ARCHITECTURE.md#9-migration-from-the-deltasol-bx-plus)).

Status: **incomplete**. Open points are listed at the end.

## Controller being replaced

- RESOL DeltaSol BX Plus, read over VBus by
  [vbus2influx](https://github.com/isarrider/vbus2influx).
- A **Raspberry Pi 5** already sits next to it and runs vbus2influx.
  It has a **passive heatsink**, so the HAT's tall spacers (HAT D16)
  clear it.
  CoSTOS runs on this Pi (with the HAT), powered by the Pi's existing
  USB-C supply, which the HAT draws from through the header (HAT D15,
  [ARCHITECTURE 5.6](ARCHITECTURE.md#56-230-v-side) option A).
- **VBus connection today:** a self-built level shifter (voltage divider
  and two transistors, see the vbus2influx README) on the Pi's GPIO UART:
  VBus → RX on GPIO15 (header pin 10), read as `/dev/ttyAMA0` at 9600
  baud. vbus2influx runs in Docker, writes to VictoriaMetrics and serves
  the latest values as JSON over HTTP (`GET /`, port 11110).

## Sensors and outputs in use

From the existing Grafana dashboard on the vbus2influx data. The input
numbers are the vbus2influx field numbers (`temperature_01` …), assumed to
be BX Plus inputs S1–S8.

| Input | Name in the dashboard | Position | Role |
|---|---|---|---|
| S1 | Temp_1_Kollektor | Collector | **Control**: pump start/stop (ΔT), collector protection. Mounted inside the pipe insulation, not directly on the pipe (a small air gap): it reads about **8 K low** while the pump runs (ARCHITECTURE 8.4) and reacts slowly. Kept that way on purpose: the sensor sees less heat and lasts longer |
| S2 | Temp_2_Boiler_u | Store, bottom | **Control**: ΔT reference, store maximum (BX: Smax **95 °C**; CoSTOS: 90 °C, its highest allowed value, ARCHITECTURE 11) |
| S3 | Temp_3_Boiler_o | Store, top | Display |
| S4 | Temp_4_Vorlauf | Solar flow (collector → store), at the store | Display; heat quantity once a flow value exists |
| S5 | Temp_5_Rücklauf | Solar return (store → collector), at the store | Display; heat quantity once a flow value exists |
| S6 | nach Heizung / vor Boiler | Heating circuit: after the heat generator, before the store | Measurement only |
| S7 | nach Boiler / vor Haus | Heating circuit: after the store, before the house | Measurement only |
| S8 | nach Haus / vor Heizung | Heating circuit: after the house, back to the heat generator | Measurement only |
| **S9** *(planned sensor, software ready; CoSTOS only, DS18B20 on 1W-B)* | — | **Cold water in** (KW) at the store top, on the pipe close to the fresh-water coil's connection | Measurement only: a hot-water draw shows as a quick drop (fresh cold water flows) |
| **S10** *(planned sensor, software ready; CoSTOS only, DS18B20 on 1W-B)* | — | **Hot water out** (WW) at the store top, on the pipe close to the fresh-water coil's connection | Measurement only: a draw shows as a quick rise within seconds |

- **All eight sensors are Pt1000, each on its own 2-wire cable.** They
  stay with the BX.
- **CoSTOS's own sensors (decided 2 Dec 2026, HAT D31):** S1 stays the
  roof Pt1000 (it moves from the BX to CoSTOS at the switch, through the
  changeover switch); **S2–S10 are DS18B20** on the onewire HAT's two
  1-Wire buses, mounted next to the BX's Pt1000s so both controllers
  measure at the same time: **1W-A** S2, S3, S4, S5 (used by the control
  and the safety rules), **1W-B** S6, S7, S8, S9, S10 (measurement only).
  S4/S5 as silicone-cable probes (they see more than 100 °C), genuine
  chips at least for S2–S5, 3-wire, each calibrated once
  (HAT-development 4.3, ARCHITECTURE 10.2 H5).
- **S9 and S10 come with the switch to CoSTOS and are measured by CoSTOS
  only** (decided 2 Dec 2026), on its own 1-Wire bus; they are never
  wired to the BX, so neither the BX nor vbus2influx sees them, and the
  replay and shadow data stay S1–S8. Hot
  water is drawn through the fresh-water coil, which has no sensor, so
  today the draws can only be inferred from the store's own temperatures
  (ARCHITECTURE 8.4, "Recheck"). With a sensor on each pipe the draws are
  seen exactly, in time and duration. Clamp-on sensors (DS18B20 on a
  1-Wire bus, about €3 each), with heat-conducting paste, under the pipe
  insulation, as close to the store as possible. The names continue
  CoSTOS's numbering; they are not the BX's inputs 9/10 (unused, BX S10 is
  its irradiation input).
- **The other BX Plus inputs are unused**, confirmed from a live
  vbus2influx reading (2026-11-24, before sunrise): `temperature_09`,
  `_11`, `_12` read **999.9** (the BX value for an open input),
  `pressure_11/12` **99.99** and `flow_rate_09/11/12` **0** (no flow or
  pressure sensors), and `irradiation_10` **1350 W/m²** in the dark (no
  irradiation sensor on S10; the open input reads as full scale). Relays
  R2–R5 and PWM B are always 0. These series stay out of the replay data.
- **Plan for CoSTOS (decided 2 Dec 2026,
  [HAT D31](HAT-development.md#1-decisions)): 1 Pt1000 + DS18B20** with
  the 1-Wire edition, as below (S9/S10 for the hot-water draw join bus
  B with S6–S8). The earlier plan, keeping all eight Pt1000 sensors with the
  [PT edition](HAT-PT.md), stays documented as the alternative but is
  not pursued for now.
- **The 1-Wire layout: 1 Pt1000 + DS18B20** with the 1-Wire
  edition. S1 (collector) stays Pt1000 on the MAX31865: only 2 wires go
  to the roof, and the collector gets hotter than a DS18x20's 125 °C.
  S2–S8 become **DS18B20 probes** (6 mm stainless, they fit the ½"
  sleeves), wired as **two daisy-chained 3-wire cables** instead of one
  cable per sensor, because 1-Wire works reliably as a line, not as a
  star:
  - **Bus A** (HAT 1W-A, GPIO4): along the store, S2 → S3 → S4 → S5.
  - **Bus B** (HAT 1W-B, GPIO17): along the heating pipes, S6 → S7 → S8,
    then S9/S10 at the store top (hot-water draw, measurement only).
  - **Genuine DS18B20s**: most cheap probes carry clones (offsets of
    several kelvin, noise); buy at least S2–S5 from an authorised
    distributor. `costos-bringup onewire` flags recognisable clones
    (bring-up 3.5).
  - **Spares at home**: 2–3 genuine DS18B20 probes, at least one with a
    silicone cable (like S4/S5), and one Pt1000 for the collector (S1).
    A dead probe is then swapped in minutes: the ROM ID only tells CoSTOS
    which probe is which slot, so the new one is just assigned to the old
    one's slot on the web interface (Settings → Sensors; its old entry can then be forgotten). The new probe starts without the old one's offset.
  - The new sensors read slightly differently from the old Pt1000s (about
    ±0.5 K, different seat in the sleeve). Per-sensor calibration
    offsets, set against the BX Plus during shadow mode, keep the
    long-term charts continuous.
  - **S4 (solar flow) can briefly exceed a DS18B20's 125 °C** after a
    stagnation day; where that matters, the PT edition keeps S4 as a
    Pt1000. And a short in
    one probe or its cable takes down its whole bus: CoSTOS then treats
    those sensors as unknown, never as cold.
  - Cost comparison of both options:
    [HAT-development.md 4](HAT-development.md#4-pt-edition-choice-of-measuring-chip-d13).
  - Wiring of this alternative:
    ![1 Pt1000 + 7 DS18B20 + PWM pump](img/wiring-1wire-edition.svg)
- The heat generator ("Heizung") is a **heat pump** today; it was a gas
  boiler when the system was installed. S6–S8 are only measured, nothing
  acts on them.

| Output | vbus2influx field | Use |
|---|---|---|
| Relay 1 | `relay_01` | Solar pump, mains |
| PWM A | `PWM_0_10V_A` | Solar pump, speed (PWM2) |

No other relays or outputs are in use. With CoSTOS the solar pump is
**permanently powered and stopped over PWM only** (option A, HAT D15), so
only PUMP1 is used; REL1 stays free for an optional cut-off relay.

## Solar pump

| | |
|---|---|
| Pump | **Wilo Yonos PARA ST 15/7-50/iPWM2** (from the type plate) |
| Control | External PWM, profile **PWM2 (solar)** |
| Signal cable | 3 cores: **1 brown = PWM input**, **2 blue or grey = signal ground**, **3 black = PWM output (feedback from the pump)** |
| Input signal | 100–5000 Hz (1000 Hz nominal), high level from about 4 V; max. 15 V for Yonos PARA (24 V on the newer Para series). 12 V fits both. |
| Feedback output | open collector, 75 Hz, duty cycle = pump status (see below) |
| Cable break | Pump stops (active stop mode) |

### Routing the signal cable

The PWM cable may run right next to a mains cable (the pump's own two
cables leave the pump side by side anyway), as long as **each cable keeps
its own sheath**:

| Question | Answer | Rating |
|---|---|---|
| Does 50 Hz from a parallel 230 V cable disturb the PWM? | No. The HAT drives the input actively, ≈ 12 V through 100 Ω, and the pump's optocoupler draws a few mA. Over 3 m, a few tens of pF of coupling pick up ≈ 230 V · 2π · 50 Hz · 100 pF ≈ 7 µA, about a thousand times too little | 🟢 |
| Does the PWM disturb anything else? | Barely: it radiates at its edges, and at the default 500 Hz the cable carries 1000 edges a second, 8 times fewer than at 4 kHz. Another reason to stay at 500 Hz (ARCHITECTURE 5.3) | 🟢 at 500 Hz, 🟡 at 4 kHz |
| The feedback wire (black)? | An open collector with a pull-up on the HAT, so a little more sensitive than the driven PWM, but at 75 Hz and 3 m still far from any problem | 🟢 |
| Loose cores in one box or conduit with mains? | Only if the signal wiring is itself insulated for 230 V; never mains and signal cores loose together in one terminal box | 🔴 avoid |
| 1-Wire cables | Keep a few cm from mains cables where it is easy (more sensitive than the PWM, long lines) | 🟡 |

The pump's own limit for the signal cable is 3 m (ARCHITECTURE 5.3).

Earlier versions of this page listed a Yonos PARA ST 15/7.0-PWM2. The type
plate says **iPWM2**: the same solar profile, plus a feedback output on a
third wire.

### PWM2 input characteristic

| PWM input | Pump |
|---|---|
| < 7 % | active stop mode (also on cable break) |
| 7–15 % | minimum speed while running |
| 12–15 % | starting band: the pump starts from standby only above this |
| 15–95 % | speed rises linearly from minimum to maximum |
| > 95 % | maximum speed |

### Feedback output (black wire)

Open collector on the pump side (470 Ω in series), high level 3–25 V
supplied by the controller's pull-up, low ≤ 1 V, at most 1 mA in normal
operation. 75 Hz, duty cycle accurate to ±1 %. The duty cycle is the share
of time the line is high (an unpowered pump leaves it high: 100 %).

| Feedback duty | Meaning |
|---|---|
| 0 % | feedback interface damaged |
| 2 % | active stop mode, ready to start |
| 5–75 % | running; value is flow or power information |
| 80 % | running, but not at optimal performance (warning: motor overload, module over temperature) |
| 85 % | stopped by a temporary error (motor overload, over/under voltage, module over temperature); restarts by itself |
| 90 % | stopped by a temporary error (over current, over speed, turbine mode); restarts by itself |
| 95 % | stopped by a permanent failure (blocked rotor, driver fault, motor windings) |
| 100 % | pump has no power, or feedback interface damaged |

Source: Wilo, *Wilo-Para iPWM Communication Protocol*, technical guide V1.01.
Dry running and the deblocking routine show up as 5 % while running. Wilo
documents this table for its Para series; the Yonos PARA iPWM uses the same
VDMA 24224 interface, but **verify the values on the real pump** (2 % when
stopped, 5–75 % when running) before CoSTOS relies on them.

### Consequences for CoSTOS

- CoSTOS preset **"Wilo PWM2"**: stop = 0 %, start at ≥ 20 %, regulate
  between 15 % (minimum) and 100 % (maximum). The 7–15 % band, where
  start/stop depends on the previous state, is never used.
- Output stage: the CoSTOS HAT (≈ 7.6 V at the pump, rev B), or the driver
  board or optocoupler module from
  [Hardware needed](HARDWARE.md#pwm-pump-output) (12 V). Both are inside
  the input range (4–15 V).
- Frequency: 500 Hz (the RESOL controller uses 512 Hz).
- **The feedback output gives CoSTOS real pump monitoring**: confirmation
  that a stop really stopped the pump (2 %), that it runs when commanded
  (5–75 %), warnings (80 %), and errors (85–95 %), plus "no power" (100 %),
  which detects a lost supply (tripped breaker, unplugged pump). The driver board has the input
  for it (J2 FB, see [Hardware needed](HARDWARE.md#checking-the-feedback-signal)).
- **To do on the real pump**: confirm the table with the multimeter check
  in the hardware guide (standby about 0.4 V, running in between, no
  power about 3.3 V).

## Store

**TWL Hygiene-Kombispeicher KER-2 800** (art. no. KER2.0800): one 800 l
combination store with a stainless corrugated-tube coil for fresh domestic
hot water in the centre and two smooth-tube heat-exchanger coils. Redrawn
from the manufacturer's dimension drawing; the web interface will draw the
store on its overview page from the same data (see
[ARCHITECTURE 7.1](ARCHITECTURE.md#71-pages)), generated here by
`python3 tools/docs/store_svg.py > docs/img/store-reference.svg`.

![Store of the reference installation](img/store-reference.svg)

| | |
|---|---|
| Vessel | 800 l, Ø 790 mm (without insulation), 1845 mm high incl. the top flange, on a Ø 600 × 125 mm stand ring; 231 kg empty |
| Store water | max. **95 °C**, max. 4.5 bar (test pressure 6 bar) |
| Fresh-water coil | stainless 1.4404, 5.8 m², 29.2 l, max. 10 bar / 110 °C; cold (KW) and hot water (WW) ¾" at the top |
| Upper coil | 1.8 m², 10.4 l, max. 16 bar / 110 °C, water/glycol; 1" at 1380 and 1060 mm |
| Lower coil | 2.6 m², 15.1 l, max. 16 bar / 110 °C, water/glycol; 1" at 810 and 300 mm |
| Store-water connections | 1½" at 1560, 970, 660, 170 mm (right) and 905 mm (left) |
| ½" sleeves | 1280, 455 mm (right); 1270, 560 mm (left) |

- The store's 95 °C limit bounds CoSTOS: the store maximum stays below
  it (90 °C at most, the reference settings use 90 °C) and the emergency
  store shutdown acts at it (95 °C, ARCHITECTURE 4.2 and 11).
- **Lower coil: solar circuit**, in at 810 mm (top connection), out at
  300 mm (bottom), so S4 (solar flow) and S5 (solar return) measure the
  coil's inlet and outlet.
- **Upper coil: heat pump** heating water, in at 1060 mm (bottom
  connection), out at 1380 mm (top), on its way to the house: S6 measures
  the coil's inlet, S7 its outlet.
- **S2 and S5 (coil outlet) differ by about 7 K while the pump runs**: S2
  doesn't sit at the very bottom of the store, and the fluid still has a
  few metres to S5. They only come close when the store is very hot
  (owner; ARCHITECTURE 8.4).
- **The heat pump only runs when the house needs heat.** It never heats
  domestic hot water: in the warm months it is off, and the store, and with
  it the hot water, is heated by the sun alone. In the heating season the
  heating water passes the upper coil on its way to the house, so the store
  and the heating exchange heat there in both directions (the heat pump
  warms the store top, or a solar-warmed store pre-heats the heating
  water). Seen in the recording (S6–S8, November 2026): the heat pump runs
  in the daytime, roughly 10:00–16:00, and warms the store **top** (S3) from
  about 21 to 42 °C; the store **bottom** (S2) stays at about 21 °C unless
  the sun heats it (ARCHITECTURE 8.2).
- **S2 (store bottom)** sits in the ½" sleeve at 560 mm (left), **S3 (store
  top)** in the ½" sleeve at 1270 mm (left).

## Collector

**2 × Solardirekt24 EUROTHERM-SOLAR-PRO 30R**: heat-pipe evacuated tube
collectors with 30 tubes each. 2 tubes are broken and removed, so 58 of 60
tubes are in place.

| | per collector | installation |
|---|---|---|
| Tubes | 30, Ø 58 mm, borosilicate glass | 58 in place |
| Site and orientation | | Munich; facing **west, turned 10° towards south** (azimuth 80° in PVGIS terms, where 0° = south and 90° = west), tilt about **30°** |
| Summer holidays | | The collector is **covered** during the summer holidays, when nobody uses heat, so the system **hasn't gone into stagnation for years** |
| Shading | | **High trees directly to the south**; about 30–35° above the horizon as seen from the collector, fitted to the recorded pump hours (ARCHITECTURE 8.2). They block the low midday sun from about October to February |
| Gross area | 4.58 m² | 9.16 m² |
| Output (data sheet, 1000 W/m², ΔT 0 / 30 / 50 K) | 2037 / 1853 / 1682 W | about 3.9 / 3.6 / 3.3 kW with 58 tubes |
| Size (H × W × D) | 1980 × 2370 × 125 mm, 103 kg | |
| Max. working temperature | 95 °C | |
| **Stagnation temperature** | **208 °C** | |
| Connections | 22 mm copper | |
| Pressure drop | 78 Pa at 120 l/h | |

- **Heat pipes:** each tube carries its heat to a condenser in the
  manifold; the collector sensor sits in a sleeve in that manifold. The
  manifold therefore heats up without flow, so the "tube collector
  function" (short pump runs to bring heat to the sensor) is **off** in the
  BX Plus, as expected.
- **Daily pump kick:** the BX Plus runs the pump once a day for a short
  pulse so it doesn't seize. CoSTOS does the same (anti-seize run,
  configurable time and duration).
- **208 °C stagnation:** far above a DS18x20's range, so S1 stays Pt1000
  (as planned), and CoSTOS's collector emergency shutdown and cooling
  functions matter on hot summer days with a full store.
- A broken tube just lowers the output; a heat pipe has no fluid
  connection to the solar circuit, so there is no leak.

## Solar fluid

**SOLTHERM 5P (F)** (Alpha Thermotec): ready-mixed 1,2-propylene glycol and
demineralised water with corrosion inhibitors, frost protection to −32 °C.

| Property (20 °C) | Value |
|---|---|
| Density | 1.046 kg/l |
| Specific heat | 3.49 kJ/(kg·K) |
| Heat per litre and kelvin (ρ · c) | ≈ 3.65 kJ/(l·K), about 87 % of water (4.18) |
| Dynamic viscosity | 6.2 mPa·s |
| Boiling point at 1013 mbar | > 102 °C (higher under system pressure) |

- CoSTOS's heat quantity uses this fluid (propylene glycol, −32 °C mix);
  its density and specific heat change with temperature, so the fluid
  type is a setting and the calculation uses temperature-dependent values.
- Frost protection to −32 °C: no pump runs for frost protection are
  needed.
- Maintenance from the manufacturer's instructions: check frost
  protection and pH at least once a year.

## Flow measurement

- **No pulse flowmeter** in the solar circuit, so the HAT needs no flow
  input.
- CoSTOS estimates the flow from the pump speed (PWM duty) with a
  calibration table (flow at a few duty values, read once from a flow
  indicator or worked out from a measured heat output), and calculates
  the heat output from S4/S5 with it. The web interface marks these
  values as estimated.
- **Calibrated from the store's energy balance** (ARCHITECTURE 8.4), because
  the flow indicator can't be read in practice: on 67 summer days the
  store took about 0.37–0.45 times the heat the first estimate (from the
  transport delay after starts) gave. Calibrated table: about **0.30 l/min
  in the minimum band, 0.34 / 1.13 / 1.67 / 2.30 / 2.66 l/min at 20 / 30 /
  50 / 80 / 100 % PWM**, good to about ±20 %. The bottom end (20 % and the
  minimum band, formerly 0.81 and 0.68) was rechecked in December 2026 with
  the hot-water draws taken into account: at 20 % the pump barely moves
  the fluid (ARCHITECTURE 8.4, "Recheck"). This is CoSTOS's default
  calibration table until a better one exists. A throttled flow setter
  would explain why the pump delivers so little.
- **Pipes:** stainless corrugated twin solar pipe (Duo-Solarleitung
  Edelstahlwellrohr), **inner diameter 15 mm, outer 21 mm**, standard
  insulation, **25 m one way** from the store to the collector, of which
  only about **3 m are outdoors**.
- **A float-type flow indicator is installed, but it can't be read**: its
  glass is stained completely brown. The solar fluid was replaced in
  **October 2025**, after flushing the loop with water for a couple of
  days; the old fluid was very dirty. So aged fluid is not the reason for
  the low flow now; deposits left in the station (flow setter, non-return
  valve, strainer) still could be. The flow setter is fully open.
  **24 Nov 2026:** the glass has cleared a little. If it gets readable,
  a few readings at known speeds would check the calibrated flow table
  directly (8.4 derived it only from the store balance).
  (Calibration with a readable indicator would be: read l/min while the
  pump runs, note the time, take the PWM value from the vbus2influx data;
  three or four speeds make the table.)

## Overtemperature protection

- **No independent overtemperature cut-out**, and none planned. In
  practice the store doesn't reach its 95 °C limit: the household uses
  enough hot water, and during holidays part of the collector is covered.
- Protection therefore rests on CoSTOS's own layers: the store maximum
  (90 °C), the emergency store shutdown at 95 °C, the collector emergency
  shutdown, and
  the hardware watchdog that forces the PWM low (HAT D8). With the pump
  permanently powered (HAT D15) that is the only hardware stop path; a
  cut-off relay on REL1 (ARCHITECTURE 5.6 option C) or a mechanical
  cut-out can still be added later.
- Covering the collector is the right holiday measure for heat pipes:
  evacuated tubes lose almost no heat at night, so the "store recooling
  through the collector" function of flat-plate systems would barely work
  here.

## Integrations

- VictoriaMetrics: yes (the existing instance vbus2influx writes to;
  v1.114.0 or later, LTS v1.110.4 or later, for the zstd backlog,
  bring-up 6.3).
- MQTT / Home Assistant: **not used** for now. Built in CoSTOS (21 Dec
  2026) and off by default; to use it, Settings → MQTT & Home Assistant
  (ARCHITECTURE 6.8).

## Open points

- Flow calibration readings (see [Flow measurement](#flow-measurement)).
- The BX's ΔTsoll (Solar → Grundeinstellung), to be read off
  ([ARCHITECTURE 11](ARCHITECTURE.md#11-open-questions)).
