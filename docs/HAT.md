# CoSTOS HAT

The CoSTOS HAT plugs onto the Raspberry Pi's 40-pin header and connects
it to the solar system: temperature sensors in, PWM to the pump, an
optional relay. It combines the circuits from
[Hardware needed](HARDWARE.md) on one board.

Status: **1-Wire edition rev B ready to order** (checked 23 Dec 2026,
[4.2](HAT-development.md#42-review-of-geminis-discrete-front-end-branch-costos_hats-d28-d29)), not yet built or tested. Once it has passed bring-up, this
line will say "released".

**See it first:** the [HAT Workbench](https://isarrider.github.io/CoSTOS/workbench/)
shows every circuit and the board in 3D in the browser; the
[parts finder](https://isarrider.github.io/CoSTOS/ibom/) shows where each
part sits.

## The documents

| Document | For whom | What's in it |
|---|---|---|
| **HAT.md** (this page) | Everyone choosing a HAT | The editions side by side |
| [HAT-1wire.md](HAT-1wire.md) | Building, ordering or wiring the 1-Wire edition | The board as it will be built (rev B): functions, terminals, wiring, silkscreen, LEDs, Pi configuration, costs, safety rules, schematics |
| [HAT-PT.md](HAT-PT.md) | The same for the PT edition | What differs from the 1-Wire edition: the 8 Pt1000 inputs on one LTC2983, terminals, configuration, costs |
| [HAT-development.md](HAT-development.md) | Checking, testing or changing the design | Decisions D1–D37 with their reasons, the alternatives that were dropped, the simulations, the reviews of Gemini's uploads, the design these docs described before rev B |

## The editions

- **1-Wire edition** ([HAT-1wire.md](HAT-1wire.md)): 1 Pt1000 input
  (collector) plus two 1-Wire buses for DS18x20 sensors. For new
  installations and anyone replacing their sensors. One build since D25
  (the cheaper 1-Wire Lite build is no longer needed: the full board now
  costs about the same).
- **PT edition** ([HAT-PT.md](HAT-PT.md)): 8 Pt1000 inputs on one LTC2983
  plus one 1-Wire bus, for installations that keep their existing Pt1000
  sensors, as most commercial controllers use them.

**The reference installation uses the 1-Wire edition** (decided 2 Dec
2026, [HAT-development D31](HAT-development.md)): S1 stays Pt1000, S2–S10
become DS18B20 next to the BX's Pt1000s, so the BX stays connected as the
fallback. The 8-channel edition (Gemini's discrete `all_pt1000` board,
which replaced the LTC2983 plan) stays designed and documented for
installations that keep their Pt1000 sensors, but isn't ordered.

Both need a **PWM pump**. The solar profile (no signal = stop) is the
safe default; a heating-profile pump only with REL1 cutting its power:
[ARCHITECTURE 5.3](ARCHITECTURE.md#pump-requirement-safety).

| 1-Wire edition | PT edition |
|---|---|
| ![1-Wire edition](img/hat-mockup.svg) | ![PT edition](img/hat-pt-mockup.svg) |

## Which HAT? Both editions compared

Prices are estimates until a real quote exists (cost model:
[HAT-1wire.md 8.2](HAT-1wire.md#82-what-one-controller-costs)).
🟢 good, 🟡 medium, 🔴 weak or missing.

| | **1-Wire edition** | **PT edition** |
|---|---|---|
| **Best for** | new installations, or replacing the sensors anyway | keeping the existing Pt1000 sensors (e.g. replacing a RESOL) |
| ***Sensors*** | | |
| Pt1000 inputs | 🟡 1 (collector) | 🟢 **8** (S1–S8, LTC2983) |
| 1-Wire buses for DS18x20 | 🟢 2 | 🟡 1 |
| ***Outputs*** | | |
| PUMP1, PWM with feedback | 🟢 ≈ 7.6 V at the pump (4 V needed), from a charge pump (rev B) | 🟢 same |
| PWM frequency | 🟢 settable, 100–4000 Hz (default 500) ([ARCHITECTURE](ARCHITECTURE.md#pwm-frequency-settable-per-output)) | 🟢 same |
| REL1 (cut-off relay, valve, on/off load) | 🟢 on the board, not fitted on the reference order | 🟢 yes |
| Pumps | 🟢 solar profile; heating profile with REL1 cutting its power | 🟢 same |
| Unfitted spare positions | REL1, TVS on PT1 | PUMP2, REL2 |
| ***The same on both*** | | |
| Transistor pump driver with a hardware watchdog (two layers, D33) and output readback, field-line protection, power from the Pi, status LEDs incl. a red FAULT LED, silkscreen reference, HAT size | 🟢 | 🟢 |
| ***Cost*** (incl. 19 % VAT unless noted) | | |
| **Price for one** (smallest assembled order: 2 boards) | 🟢 **≈ €58** | 🔴 ≈ €151.50 |
| Assembled, per board in a group order of 5 | 🟢 ≈ €15 | 🔴 ≈ €62 |
| Build it yourself (parts from LCSC + 3 bare PCBs, LCSC shipping extra) | 🟢 ≈ €27 | 🔴 ≈ €73.50 |
| Parts for one board (LCSC prices, excl. VAT) | ≈ €3.60 (REL1 not fitted) | ≈ €49.20 (LTC2983 ≈ €39 of it) |
| ***Compliance*** | | |
| RoHS (lead-free) | 🟢 required for every order: lead-free HASL or ENIG, lead-free solder, RoHS parts ([HAT-1wire.md 8.3](HAT-1wire.md#83-rohs-reach-and-ce-d32-both-boards)) | 🟢 same (LTC2983 as `#PBF`) |
| CE | 🟢 not needed for one's own installation; whoever passes boards on needs it (EMC, RoHS, WEEE) | 🟢 same |
| JLCPCB loading fees (non-basic parts) | 🟢 1 (the 0.1 % reference resistors) | 🟢 1 (LTC2983 handling) |
| ***Building and status*** | | |
| Hardest part to solder (only when building it yourself) | 🟢 LM393, SOIC-8 at 1.27 mm pitch | 🔴 LTC2983, LQFP-48 at 0.5 mm pitch |
| Status | 🟡 rev B ready to order (23 Dec 2026) | 🔴 not pursued for now (D31) |
