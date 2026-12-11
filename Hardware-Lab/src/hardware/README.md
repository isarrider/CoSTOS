# CoSTOS Raspberry Pi HAT — Hardware Engineering Status & Fabrication Guide

This directory contains the complete hardware engineering, circuit simulation (`ngspice-39`), BOM/costing, and KiCad 10 PCB export suite for the **CoSTOS Raspberry Pi 3/4/5 HAT** (`65 × 56 mm`, Rev B/D/E), supporting two production editions:

* **1-Wire HAT Edition (`onewire`)**: 1× Pt1000 + 2× protected 1-Wire buses (`1W-A` / `1W-B`) on a single 8-pin `J6` (`DG350-3.5-08P`) rising-cage terminal block.
* **All-Pt1000 HAT Edition (`all_pt1000`)**: 8× switched-mux Pt1000 channels on a single dual-tier 2×8P `J6` (`DG350D-3.5-08P`) rising-cage terminal block (`0 mm` board overhang).

---

## 1. Directory Structure

| Folder | Subsystem / Tool |
| :--- | :--- |
| `01-PT1000` | Switched-mux Pt1000 collector front-end: **D27** `4× C17513` 1% Basic top divider (`4.00 kΩ`) + `6× C110774` 0.1% 25 ppm Extended **D30** 3-pt BIST references (`1.00 / 1.50 / 2.00 kΩ` via `Q2/Q24/Q3`), **D28** `8× AO3400A` series cable-short isolation (`all_pt1000`), **D29** DNP `PESD24VL1BA` (`C69324`) SOD-323 TVS footprints, Basic `C1710` 10 nF X7R ramp, `C106`/`C105` 100 nF 50 V ESD, `2× 100 Ω` (`50 Ω`) guards, `D8`/`D8B` 1N4148W |
| `02-OneWire` | Dual protected 1-Wire buses (`1W-A` / `1W-B`), Basic `TL431` 5.36 V clamps (`5.39 V` @ +12 V), 100 Ω limiters, `D34`/`D35` LEDs |
| `03-PumpSupply` | 57 kHz CMOS Schottky Dickson charge-pump (`C20` 1 nF X7R Basic, `R60A||B` 50 Ω Basic → `+V_DRV = 9.179 V`) & `D33` LED |
| `04-Watchdog` | Hardware heartbeat watchdog (`U4` Schmitt/RC timer + `Q15` S8550 Basic), Green `D3` OK & Red `D36` FAULT (`Q23` inverter) |
| `05-OutputStage` | S8550 Class-B PWM (`R9A+B` 200 Ω → `7.631 V` on `J2`), `R12A||B` 2.35 kΩ `FB1`, `D12` LED, populated `REL1` SMD (`123.2 mA` limit) |
| `06-PowerEntry` | Direct D18 `+5V_HAT` (`5.045 V`, `44 µF` MLCC, no eFuse), `+3V3_ANA` Pi-filter (`-36.04 dB`), `D9` Basic `TL431` 3.67 V clamp |
| `07-Connectors` | Rising-cage 3.50 mm terminal blocks (`J6`, `J2`, `J4`), normal 11 mm 40-pin RPi header (`J1`, all wave-soldered by JLCPCB) & DNP `J3`/`J5` |
| `08-FullHat` | Master BOM, JLCPCB Economic/Standard PCBA & Split-Order Cost Engine, KiCad 10 ZIP Bundle & PDF Report exporters |
| `09-HatSize` | Mechanical envelope, passive Raspberry Pi 5 heatsink clearance (`11.0 mm` stack), zero-overhang checks |
| `10-HatPreview` | Interactive PCB / 3D Isometric / CAD viewer with live LED simulation & 2-layer routed copper overlay |
| `11-DiscreteVsIC` | Discrete-component vs. specialized-IC trade-off & JLCPCB Basic/Extended reel optimization study |
| `12-SpiceVerification` | Full-board post-LED & D27–D30 `ngspice-39` verification results (3-pt BIST `1.00 / 1.50 / 2.00 kΩ` + D28 short-fault isolation) |

---

## 2. Current Hardware Status (Post-D27/D28/D29/D30 Full Verification)

Both HAT editions are **placed, 2-layer routed, pre-filled with real KiCad `6.0.11` `B.Cu` copper zones, verified by strict no-refill KiCad `WriteDRCReport` (`0` DRC violations, `0` unconnected pads, `0` footprint errors — without pressing `B`), 100% live-audited on JLCPCB (ZERO placeholders), and verified in `ngspice-39` with 0 warnings using the official vendor Texas Instruments `.SUBCKT LM393` macromodel and real-time unscaled Watchdog values**:

| Metric | 1-Wire HAT Edition (`onewire`) | All-Pt1000 HAT Edition (`all_pt1000`) |
| :--- | :--- | :--- |
| **Footprints Placed & Routed** | `185 / 185` (`86` nets, `3,812` segs, `481` vias, `0` overlaps) | `209 / 209` (`98` nets, `5,096` segs, `608` vias, `0` overlaps) |
| **Pre-Filled `B.Cu` Copper Zones** | **Embedded** (`8` AGND `23/23` + `35` GND `70/70` = `43` `filled_polygon` blocks) | **Embedded** (`19` AGND `58/58` + `29` GND `57/57` = `48` `filled_polygon` blocks) |
| **Real KiCad `6.0.11` DRC (No Refill)** | **`0` violations · `0` unconnected pads · `0` footprint errors** (`CoSTOS_HAT_RevB.kicad_pcb`) | **`0` violations · `0` unconnected pads · `0` footprint errors** (`CoSTOS_HAT_AllPt1000.kicad_pcb`) |
| **Audited SMD Reels (Live JLCPCB)** | `165` SMD / `34` reels (`32` Basic + `1` Pref + **`1` Ext = `€2.80`**) | `175` SMD / `33` reels (`31` Basic + `1` Pref + **`1` Ext = `€2.80`**) |
| **`C110774` (0.1% Ext) vs `C17513` (1% Basic)** | **`6× C110774`** (`R102, R116A–C, R103A–B`) · **`4× C17513`** (`R101A–D`) | **`6× C110774`** (`R102, R116A–C, R103A–B`) · **`4× C17513`** (`R101A–D`) |
| **D28 Series FETs & D29 DNP TVS** | D28: N/A (1-ch) · D29: **`2×` DNP SOD-323** (`D101A/B`, `PESD24VL1BA` `C69324`) | D28: **`8× AO3400A`** (`Q1S, Q1BS–HS`) · D29: **`16×` DNP SOD-323** (`D101A/B–D108A/B`) |
| **`2×` Prototype Total (Turnkey / DIY, incl. VAT+Ship)** | **`€77.02` (`€38.51/bd`)** · DIY `€43.78` (`€21.89/bd`) | **`€79.81` (`€39.91/bd`)** · DIY `€46.27` (`€23.13/bd`) |
| **`5×` Batch Total (Turnkey / DIY, incl. VAT+Ship)** | **`€95.44` (`€19.09/bd`)** · DIY `€59.29` (`€11.86/bd`) | **`€102.42` (`€20.48/bd`)** · DIY `€65.51` (`€13.10/bd`) |
| **`ngspice-39` (Vendor TI `LM393`, 3-pt BIST)** | Exit `0`, **`0` warnings** (`1.00 / 1.50 / 2.00 kΩ` BIST + `+5V_HAT = 5.045 V`, `+V_DRV = 9.179 V`) | Exit `0`, **`0` warnings** (`1.00 / 1.50 / 2.00 kΩ` BIST + D28 short isolation, `+V_DRV = 9.180 V`) |
| **Populated `REL1` SMD (`D25`)** | `67.0 mA` coil · `123.2 mA` short · `5.307 V` flyback · `2.2 µV` WD cutoff | `67.0 mA` coil · `123.2 mA` short · `5.307 V` flyback · `2.2 µV` WD cutoff |
| **Watchdog SPICE (Real-Time Unscaled)** | **`16.11 s` REL (`Q12`) / `18.42 s` PUMP (`WD_OK`)** · `1 kHz` runaway `0.745 V` | **`16.11 s` REL (`Q12`) / `18.42 s` PUMP (`WD_OK`)** · `1 kHz` runaway `0.745 V` |

### Live-Audited JLCPCB BOM (Only `1` Extended SMD Reel = `€2.80`, Zero Placeholders)
* **Comparator**: `U1`/`U3`/`U4` use **`C7955`** (`LM393DR2G`, onsemi open-collector dual comparator, SOIC-8, **Basic**).
* **Subsystems `02–06` are 100% JLCPCB Basic (`€0.00` Ext), and Subsystem `01` keeps ONLY `1` Extended precision reel (`C110774`)**: Basic reel optimization cut Extended SMD reels from **`12` (`€33.60`) → `1` (`€2.80`)**, saving **`€30.80/order`**:
  * **Subsystem 01 (`Pt1000`, D27–D30)**:
    * **D27 Divider Top (`R101A–D`, `4.00 kΩ`)**: `4× C17513` (`0805W8F1001T5E`, `1.00 kΩ ±1% ±100 ppm/°C`, `0805`, **Basic**) — divider top tolerance cancels to `0.000 K` across every 3-point BIST cycle (`0.025 K` with 2-point).
    * **D27 + D30 3-Point BIST References & Unified `AGND` Return**: `6× C110774` (`YAGEO RT0805BRD071KL`, `1.00 kΩ ±0.1% ±25 ppm/°C`, `0805`, **sole Extended SMD reel = `€2.80`**): `R102` (`1.000 kΩ`), `R116A + (R116B || R116C)` (`1.500 kΩ`, switched by Basic `AO3400A` `Q24` + `R115` `10 kΩ`), and `R103A + R103B` (`2.000 kΩ`). All four low-side returns (`Q1`/`Q1B–H`, `Q2`, `Q24`, `Q3`) tie to the quiet `AGND` copper shared with `U1` pin 4 (isolated from pump/relay `GND` currents until star-tie `NT1`).
    * **D28 Cable-Short Isolation (`all_pt1000` ONLY)**: `8×` Basic `AO3400A` (`C20917`: `Q1S, Q1BS–Q1HS`) in series with `PTx_A` (Source toward `J6` terminal, Drain toward shared `PT1_V_DIV` so the body diode blocks ground shorts on unselected channels; gates tied to existing `PT_SEL..PT_SEL8` signals — `0` extra GPIOs, `Rds(on) ≈ 45 mΩ` at `Vgs ≥ 2.2 V` with `3.3 V` drive, checked in SPICE).
    * **D29 Unpopulated TVS Footprints (BOTH editions)**: `2×` (`D101A/B` on `onewire`) or `16×` (`D101A/B–D108A/B` on `all_pt1000`, placed on the `J6` terminal side of the D28 transistors) **DNP** `SOD-323` footprints for `PESD24VL1BA` (`C69324`) from every Pt1000 wire to `AGND`. Excluded from JLCPCB SMT BOM and marked `DNP` in Master BOM. Existing `100 nF 50 V` X7R ESD/RFI shunts (`C106`/`C105*`), `2× 100 Ω` (`50 Ω`) guards (`R105A/B*`), and `D8`/`D8B` (`1N4148W`) stay unchanged.
    * **Ramp Network (`R106–R111`) & `C101/C102` (`10 nF X7R`)**: Stay `1%` Basic / Basic X7R — completely cancelled by the 3-point BIST fit (`0.00 K` over all `1%` ramp corners).
  * **Subsystems 02–06**: `S8550` (`C105432` Basic) replaces `MMBT3906`; `TL431` (`C181103` Basic) replaces `BZT52C3V6` & `BZX84C5V1`; `1 nF X7R` (`C46653` Basic) replaces `1 nF C0G`; `R105A||B`, `R60A||B`, `R9A+B`, and `R12A||B` reuse existing Basic reels (`C17901`, `C17673`).
* **1 Preferred Reel (`€0.00` fee)**: `C17656` (`0805W8F3903T5E`, `390 kΩ ±1% ±100 ppm/°C`, `0805`).
* **1 Extended SMD Reel (`€2.80` total SMD loading fee across BOTH editions)**: `C110774` (`YAGEO RT0805BRD071KL`, `1.00 kΩ ±0.1% ±25 ppm/°C`, `0805`, `6×` per board).
* **Honest Pt1000 Accuracy Error Budget (D27 + D30 3-Point BIST)**:
  * **Uncalibrated accuracy is set by the `0.1%` BIST reference resistors (`R102`, `R116A–C`, `R103A–B`), NOT by the `4.00 kΩ` top divider (`R101A–D`, `1%` Basic)** or the `1%` ramp network.
  * With **3-point BIST (`1.00 / 1.50 / 2.00 kΩ`, D30)**, the LM393 output low voltage (`V_OL ≈ 0.1 V`, drifting with temperature) and all `1%` ramp-network + divider-top tolerances are calibrated out on every round (`0.03 K` residual against the `ngspice` netlist, `0.00 K` over all `1%` corners; verified in `costos-pt1000`). The remaining out-of-the-box error is governed by the `0.1%` reference resistors (`±0.26 K` from `0.1%` ref tolerance + minor wire/switch/timing residuals) — still **bench-unproven** on Linux GPIO timing until verified on the `2×` prototype.
  * **Repo D25 `MAX31865` baseline**: `2–3` Extended reels (`€8.40`) → `±0.59 K` worst-case (bench-proven SPI IC). Order a **`2×` prototype first** and bench-test against precision resistors, a reference thermometer, Pi under load, and Pi 5 before any larger batch.
* **Watchdog SPICE (Real-Time Unscaled)**: Bundled as `spice/*_Watchdog_RealTime.cir` and executed directly in `ngspice-39` with **exact BOM values (`R301=4.7 kΩ`, `C16=100 nF`, `C17=C19=1 µF`, `C18=38 µF`, `R49||R50=500 kΩ`, `Q15=S8550`, `20 Hz` heartbeat, ZERO scaling)** and the **official vendor TI `.SUBCKT LM393`**: peak `2.171 V`, arm `3.60 s`, **`16.11 s` `Q12` `+5V_REL` cutoff (`5.046 V -> 2.2 µV`) / `18.42 s` `WD_OK` cutoff (`3.280 V -> 3.4 µV`)**, and **`0.745 V` max under `1 kHz` runaway**.

### Locked Architecture Decisions Register (D18 / D25 / D27 / D28 / D29 / D30)
| # | Decision | Locked Rev B/D/E Status | Engineering Reason & Trade-Off | Revert / Option Path |
| :---: | :--- | :--- | :--- | :--- |
| 1 | **D25 (`REL1` fitted)** | **MATCHED TO D25** — All `REL1` SMD driver parts populated; only `J4` 2-pin THT optional | `Q10` AO3400A, `Q12` AO3401A, `Q11` MMBT3904, `D6` SS14, `D7` Green LED, `R15` `10 kΩ`, `R17` `2.2 kΩ`, `R501A||B = 2×10 Ω` (`5.0 Ω`, `123.2 mA` limit) reuse existing Basic reels (`€0.00` extra fee, `+€0.23/bd`). | Add a `€0.15` 2-pin `3.5 mm` terminal into `J4` only if relay switching is needed. |
| 2 | **D18 (no 5 V eFuse)** | **MATCHED TO D18** — Foldback eFuse dropped + Basic SMD reel optimization | Direct Pi `+5V` → `+5V_HAT` (`5.045 V`) + Basic consolidation cuts Extended SMD reels `12 → 1` (`€2.80`, **`-€30.80/order`**) with zero series voltage drop. | N/A — aligned with repo D18. |
| 3 | **3.3 V 1-Wire baseline** | **KEEP `5 V` 1-Wire** (`onewire` only) via `2N7002` + `TL431` 5.36 V + `D34/D35` | Reaches `40–65 m` DS18B20 cables without `DS2482` (`+€0.23/bd`, `€0.00` Extended fee); Basic `TL431` clamps `+12 V` faults to **`5.390 V`** (below DS18B20 `5.5 V` max!). | Omit `Q19/Q20` and connect `DQ` directly to `3.3 V` pull-up if `<10 m` bus only. |
| 4 | **D25 tall stacking header** | **KEEP plain `11 mm` female 2×20 header** (`J1`, `€0.45`, JLCPCB turnkey THT) | Clears passive Pi 5 heatsinks with `11 mm` nylon standoffs; factory wave-soldered by JLCPCB Standard PCBA. | Substitute a standard `2×20` long-pin stacking header on the same `J1` footprint. |
| 5 | **Separate sensor blocks** | **KEEP combined 8-pin `J6`** (`DG350-3.5-08P` / Dual-Tier `DG350D-3.5-08P`) | `0 mm` overhang and only `3` factory-soldered THT parts (`J1`, `J2`, `J6`) with M2 rising-cage clamps. | Re-split `J6` into separate `2P`/`3P` terminal footprints in KiCad if modular plugs are preferred. |
| 6 | **D27 (Divider vs Ref tol.)** | **APPLIED (BOTH editions)** — `R101A–D` (`4×`) → Basic `1%` `C17513`; only BIST refs (`6×`) stay `0.1%` `C110774` | Divider top cancels to `0.000 K` with 3-point BIST (`0.025 K` with 2-point). Uncalibrated accuracy is set by the `0.1%` BIST references (`C110774` remains the sole Extended reel = `€2.80`). | Swap `R101A–D` back to `C110774` anytime (identical `0805` footprint). |
| 7 | **D30 (3rd `1.50 kΩ` BIST ref)** | **APPLIED (BOTH editions)** — `R116A + (R116B \|\| R116C) = 1.500 kΩ` (`C110774`) + `Q24` (`AO3400A`) + `R115` (`10 kΩ`) | Eliminates LM393 `V_OL ≈ 0.1 V` thermal drift & `1%` ramp-network nonlinearity (`2.6 K` with 2 refs → `0.03 K` netlist / `0.00 K` over all `1%` corners). Reuses `C110774` & `C20917` reels (`€0.00` new fee). Gate `REF_MID_SEL`: `GPIO 16` (`onewire`) / `GPIO 11` (`all_pt1000`), strict 1-hot selection. | Drive `REF_MID_SEL` LOW to disable; firmware falls back to 2-point fit if desired. |
| 8 | **D28 (Series channel FET)** | **APPLIED (`all_pt1000` ONLY)** — `8× AO3400A` (`Q1S, Q1BS–Q1HS`) in series with `PTx_A` | Source→`J6`, Drain→`PT1_V_DIV` blocks ground shorts on unselected cables via body diode; shares existing channel gates (`0` extra GPIOs, `Rds(on) ≈ 45 mΩ` @ `Vgs ≥ 2.2 V`, `3.3 V` drive). | Populate `0 Ω` jumpers across D–S if isolation not needed. |
| 9 | **D29 (DNP TVS footprints)** | **APPLIED (BOTH editions)** — Unpopulated `SOD-323` footprints for `PESD24VL1BA` (`C69324`) on every Pt1000 wire to `AGND` | `2×` (`D101A/B`) on `onewire`, `16×` (`D101A/B–D108A/B`, on `J6` terminal side of D28 FETs) on `all_pt1000`. Marked `DNP` in BOM (`€0.00` fee); existing `100 nF 50 V` caps, `2× 100 Ω` guards & `D8/D8B` unchanged. | Hand-solder `PESD24VL1BA` (`C69324`) later if harsh lightning/surge sites require TVS diodes. |

### Included Zero-Cost DFM & Commissioning Features
* **Diagnostic LEDs**: `D2` (`+5V_HAT`), `D33` (`+V_DRV` `9.21 V`), `D34`/`D35` (`1W-A`/`1W-B` cable-short detect on 1-Wire Edition), Green `D3` (WD OK), Red `D36` (WD FAULT via zero-load `Q23` NMOS inverter), `D12` (`PUMP1` PWM), and `D7` (`REL1` energized, Green `C2297`).
* **Optical Fiducials (`FID1`–`FID3`)**: 3 asymmetric 1.0 mm bare-copper fiducials for JLCPCB SMT pick-and-place alignment.
* **Star-Ground Net-Tie (`NT1`)**: Clean 2-pad KiCad net-tie bridging Kelvin `AGND` and digital `GND` at a single controlled point near `J1` Pins 9/14.
* **Back-Side Silkscreen (`B.SilkS`)**: Mirrored field-commissioning cheat-sheet listing `J6`/`J2`/`J4` pinouts, Raspberry Pi GPIO map, `TP1`–`TP5` test points, and LED legend.

---

## 3. PCB Stackup Decision: 2-Layer (Selected for Production)

**Decision**: Stay with the verified **2-layer** stackup (`100%` routed and pre-filled on both editions, **`0` KiCad DRC violations / `0` unconnected pads / `0` footprint errors**).

*Archived reference (if ever revisiting 4-layer in a future revision)*:
* **Bare PCB (65 × 56 mm, 5 pcs minimum per design)**:
  * **2-Layer (Selected)**: `$2` (`~€1.85`) ex-VAT per design.
  * **4-Layer (Optional future upgrade)**: `$7` (`~€6.50`) ex-VAT per design (**`+€4.65` ex-VAT** per design).
* **JLCPCB Economic PCBA Fee**: **`€0.00` extra** for 4-layer (green solder mask, HASL, single-sided SMD).
* **Split Order Delta (`3× 1-Wire + 3× All-Pt1000`, 2 designs)**: **`+€9.30` ex-VAT / `+€11.07` incl. 19% VAT** total (**`+€1.85` per active HAT**).

---

## 4. Next Steps: From Export to Working Boards (~15 min)

### Step 1 — Download the Complete Bundle(s)
Open **Tab 08 (`08-FullHat`)**, select the target edition (`1-Wire HAT` and/or `All-Pt1000 HAT`), and click **Download Complete Bundle (.zip)**. Each ZIP contains the full KiCad project (`.kicad_pro`, root + 6 wired `.kicad_sch` sheets, placed/routed/pre-filled `.kicad_pcb`, **verbatim KiCad DRC report `*_KiCad_DRC_Report.rpt`**, `.net`), live-audited JLCPCB & Master BOM CSVs (with D29 `PESD24VL1BA` marked `DNP`), full-board `ngspice` deck (with D30 `1.00 / 1.50 / 2.00 kΩ` 3-pt BIST sweep & D28 short-fault test) + **real-time unscaled Watchdog `*_Watchdog_RealTime.cir`**, `README.txt`, and all PDF engineering reports.

### Step 2 — Generate Gerbers / Drill / CPL in KiCad (~2 min per board)
> **Pre-Filled & DRC-Verified:** Both exported `.kicad_pcb` files already contain exact `B.Cu` `AGND` & `GND` `(filled_polygon ...)` copper pours generated by KiCad `6.0.11` `pcbnew.ZONE_FILLER` and verified with strict no-refill `WriteDRCReport` (**`0` DRC violations · `0` unconnected pads · `0` footprint errors** — without pressing `B`).

Generate the JLCPCB fabrication package (Gerbers + Drill + Position/CPL):
* Easiest method: use the free **JLCPCB Fabrication Toolkit** plugin (via KiCad Plugin & Content Manager), or export manually via `File → Fabrication Outputs`.

### Step 3 — Order `2×` Prototype First & Verify in JLCPCB 3D Assembly Preview (~10 min)
1. **Order a `2×` prototype batch first** (`€77.02` Turnkey / `€43.78` DIY for `onewire`, `€79.81` Turnkey / `€46.27` DIY for `all_pt1000`, incl. 19% VAT + shipping) and bench-test the ramp measurement before committing to any larger batch.
2. Upload the Gerbers/Drill ZIP, `jlcpcb/*_JLCPCB_BOM.csv` (100% live-verified LCSC C-numbers, MPNs, tolerances, and classes — zero placeholders, D29 `C69324` excluded as DNP), and the exported KiCad CPL (`.pos` / `.csv`) file to JLCPCB.
3. Select **Standard PCBA (Zero-Solder Turnkey THT)** so JLCPCB factory wave-solders `J1`, `J6`, and `J2` (or Economic PCBA for SMD-only), and verify the `32`/`31` Basic + `1` Preferred (`C17656`) + **`1` Extended (`6× C110774` = `€2.80`)** SMD reel classification.
4. **Visually inspect JLCPCB's 3D Component Placement Preview before paying**:
   * Check Pin-1 dots on `U1`, `U3`, `U4` (`SOIC-8`, `C7955`).
   * Check pin alignment on `SOT-23` MOSFETs (`Q*`, including `Q24` and `Q1S..Q1HS`), `S8550` (`Q7/Q8/Q15`), and `TL431` (`D9/D31/D32`).
   * Check cathode stripes on all diodes and LEDs (`D1`–`D36`), as JLCPCB CPL rotation conventions occasionally require a 90°/180° click-rotate in their viewer.

### Step 4 — Turnkey THT Parts (`J1`, `J6`, `J2`) + Nylon Standoffs
Factory-soldered by JLCPCB Standard PCBA (no hand-soldering required for `J1`, `J6`, `J2`):
* `J1`: Standard normal-height (`11.0 mm` stack) 40-pin female Raspberry Pi GPIO header.
* `J6`: `DG350-3.5-08P` (1-Wire Edition) or `DG350D-3.5-08P` Dual-Tier 2×8P (All-Pt1000 Edition).
* `J2`: `DG350-3.5-03P` 3-pin rising-cage screw terminal (`PUMP1`).
* *(Optional)* `J4`: 2-pin `3.5 mm` screw terminal (`+€0.15`) — all `REL1` SMD driver parts (`Q10–Q12`, `D6`, `D7`, `R501A/B`) are already factory-populated per D25!
* Hardware: 4× `M2.5` `11.0 mm` **nylon** (non-conductive) standoffs + screws (tool-free finger-tight).
* Leave `JP1` as a bare 2-pad tweezer test point (DNP), leave D29 `D101A/B*` (`SOD-323`) unpopulated (DNP), and keep `J3`/`J5`/`U_ID` unpopulated.

---

## 5. `2×` Prototype Bench Bring-Up & Validation Checklist (Before Larger Batch)

Power the `2×` prototype HAT on a bare Raspberry Pi via USB-C and verify these four steps in order:

1. **Rails & Diagnostic LEDs**:
   * Confirm Green `D2` (`+5V_HAT`), `D33` (`+V_DRV`), and `D34`/`D35` (1-Wire Edition) light cleanly.
   * Probe test pads: `TP1 (+5V_HAT) = 4.95–5.10 V` (direct D18 rail), `TP2 (+V_DRV) = 9.05–9.30 V`, `+3V3_ANA = 3.25–3.30 V`, `TP5 = AGND`.
2. **Populated `REL1` SMD & 1-Wire Short Protection Check**:
   * Drive `GPIO 25` (`J1` Pin `22`) HIGH while watchdog heartbeat is active — confirm Green `D7` lights (`~1.1 mA`) and `J4` pads show `~5.0 V` (`+5V_REL` to `REL1_OUT`). Briefly short `J4` Pin 1–2 through an ammeter and verify `Q11 + R501A||B` limits current cleanly to `~123 mA`.
   * *(1-Wire Edition)* Briefly short `1W-A VDD` to `GND` on `J6` — confirm `D34` goes dark while `D35` stays lit and `+5V_HAT` remains `> 4.9 V`.
3. **Hardware Watchdog & Fault LED Test**:
   * Drive a `20 Hz` square wave on `GPIO 24` (`WD_HB`, `J1` Pin `18`) — confirm Green `D3` turns ON, Red `D36` turns OFF, `Q12` energizes `+5V_REL`, and `Q5` enables `PUMP1`.
   * Stop the `20 Hz` heartbeat — confirm `Q12` drops `+5V_REL` & `D7` after `~16.1 s`, then Green `D3` turns OFF, Red `D36` lights cleanly, `GPIO 20` (`WD_RB`, `J1` Pin `38`) goes HIGH, and `PUMP1` is forced safe after `~18.4 s`.
4. **Pt1000 3-Point BIST, `-50.0 Ω` Software Subtraction & Bench Stress Tests**:
   * Run strict 1-hot **3-point BIST** (`Q2` `1.000 kΩ` `R102`, `Q24` `1.500 kΩ` `R116A + R116B||R116C`, `Q3` `2.000 kΩ` `R103A+B` from single-reel `0.1%` `C110774`). Never enable two of sensor / `1.00 kΩ` / `1.50 kΩ` / `2.00 kΩ` simultaneously!
   * **Software note (`costos-pt1000`)**: The `2× 100 Ω` parallel fault-guard resistors (`R105A||R105B` = `50.0 Ω`) are in the sensor path but NOT in the BIST reference path; `costos-pt1000` **must subtract `50.0 Ω`** from the measured sensor resistance (otherwise every reading is `~13 K` too high).
   * **Bench-test before scaling**: Verify accuracy across precision test resistors (`1.00 / 1.385 / 1.50 / 2.00 kΩ`), against a calibrated reference thermometer, under heavy Raspberry Pi CPU/I/O load, and on **Raspberry Pi 5** (RP1 GPIO timing). On `all_pt1000`, also short one sensor cable (`PTx_A` or `PTx_B`) to `AGND` and confirm D28 (`Q1S..Q1HS`) isolates the fault so all other 7 channels keep reading normally.

---

## 6. Software / CoSTOS HAL Driver — Exact Verified Raspberry Pi `J1` GPIO Map

Every GPIO pin below is verified directly against the routed KiCad PCB netlist for both editions:

* **Switched-Mux Pt1000 Acquisition & 3-Point BIST (`costos-pt1000`, strict 1-hot selection)**:
  * `DUTY_IN` = **`GPIO 22`** (`J1` Pin `15`), `PT_SEL` (CH1) = **`GPIO 27`** (`J1` Pin `13`).
  * `REF_LO_SEL` (`1.000 kΩ`, `Q2`) = **`GPIO 12`** (`J1` Pin `32`), `REF_HI_SEL` (`2.000 kΩ`, `Q3`) = **`GPIO 13`** (`J1` Pin `33`).
  * `REF_MID_SEL` (**D30**, `1.500 kΩ`, `Q24`) = **`GPIO 16`** (`J1` Pin `36`, `onewire`) or **`GPIO 11`** (`J1` Pin `23`, `all_pt1000`).
  * *(All-Pt1000 Edition channels 2–8, direct 1-hot gates driving both low-side `Q1B–H` and D28 series `Q1BS–HS`)*: `PT_SEL2` = **`GPIO 17`** (Pin `11`), `PT_SEL3` = **`GPIO 16`** (Pin `36`), `PT_SEL4` = **`GPIO 26`** (Pin `37`), `PT_SEL5` = **`GPIO 19`** (Pin `35`), `PT_SEL6` = **`GPIO 21`** (Pin `40`), `PT_SEL7` = **`GPIO 10`** (Pin `19`), `PT_SEL8` = **`GPIO 9`** (Pin `21`).
  * **Hardware Bus Availability (`SPI0` / `I²C1`)**: On **`onewire`**, both **`SPI0`** (`GPIO 7–11`) and **`I²C1`** (`GPIO 2/3`) stay completely free. On **`all_pt1000`**, `GPIO 9/10/11` (`SPI0` `MISO/MOSI/SCLK`) are used by `PT_SEL8`, `PT_SEL7`, and `REF_MID_SEL`, so **`SPI0` is NOT free on `all_pt1000`** (`I²C1` stays free on both editions).
* **Hardware Watchdog Heartbeat Daemon**: `20 Hz` heartbeat on **`GPIO 24`** (`WD_HB`, Pin `18`), fault readback on **`GPIO 20`** (`WD_RB`, Pin `38`).
* **1-Wire Dual-Bus Reader** *(1-Wire Edition only)*: Kernel `w1-gpio` overlays on **`GPIO 4`** (`1W-A`, Pin `7`) and **`GPIO 17`** (`1W-B`, Pin `11`).
* **Pump Control, Feedback & Relay Outputs**: Hardware PWM on **`GPIO 18`** (`PWM1`, Pin `12`), `0–10 V` feedback on **`GPIO 23`** (`FB1`, Pin `16`), readback supervision on **`GPIO 6`** (`RB1`, Pin `31`), relay `REL1` on **`GPIO 25`** (Pin `22`), spare `REL2_SPARE` on **`GPIO 5`** (Pin `29`).
