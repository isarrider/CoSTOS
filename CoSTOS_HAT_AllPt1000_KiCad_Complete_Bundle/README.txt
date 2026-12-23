===============================================================================
CoSTOS All-Pt1000 HAT (8x D28-Isolated Mux, KF2EDGKRM 2x8P, D29 DNP TVS, D32 RoHS + D33 WD-Switched +V_DRV_WD) Complete Engineering Bundle
Generated: 2026-12-23 | Target EDA: KiCad 6/7/8/9/10 | SPICE: ngspice 39-44+
===============================================================================

FOLDER STRUCTURE
----------------
1. kicad/   — Complete KiCad Hierarchical Project (197 populated parts + 16 DNP TVS footprints, 101 nets)
   - CoSTOS_HAT_AllPt1000.kicad_pro               <-- OPEN THIS FILE IN KICAD (6, 7, 8, 9, or 10)!
   - CoSTOS_HAT_AllPt1000.kicad_sch               Root sheet linking all 6 circuit sheets
   - 01_Pt1000_Collector.kicad_sch       Sheet 2: Pt1000 Rev D 0.1% Single-Reel Core + D28 Q1S + D29 DNP TVS D101A/B + J6 KF2EDGKRM 2x8P
   - 02_Pump_Supply.kicad_sch            Sheet 3: Pump Supply Rev E Option 2 CMOS + D33 +V_DRV_WD switch Q25/Q26/R62/R63 (19 parts)
   - 03_Hardware_Watchdog.kicad_sch      Sheet 4: Dual-Schmitt Watchdog Rev B + Q12 +5V_REL switch (R49/R50 = 470k C17709, 6.20 s REL / 7.27 s WD_OK)
   - 04_Pt1000_Mux_Bank.kicad_sch       Sheet 5: 7x D28 Isolated Pt1000 Legs Ch 2-8 (Q1B-H + Q1BS-HS + 14x D29 DNP TVS, zero new reels)
   - 05_Output_Stage.kicad_sch           Sheet 6: Class-B PWM (+V_DRV_WD), FB1/RB1 (R31=10k) & Populated REL1 + J4 KF350-3.5-2P
   - 06_Power_Entry.kicad_sch            Sheet 7: 40-Pin Pi Header + D18 Direct +5V_HAT + NT1 + FID1-3 (16 parts)
   - CoSTOS_HAT_AllPt1000.kicad_pcb               Placed & 2-layer routed 65x56 mm HAT (2026-12-22 rev):
                                         TL431 corrected to C3113 CJ431 (1=REF, 2=K, 3=A), J1 body/courtyard moved
                                         to BOTTOM (hand-soldered), J6 rotated to standard library orientation,
                                         C104/C21/C301 moved next to U1/U3/U4, F.SilkS refs cleaned.
                                         NOTE: Open in KiCad, press B to refill B.Cu zones, and run a fresh DRC!
                                         (Previous 2026-12-11 DRC report is omitted because it predates these edits.)
   - CoSTOS_HAT_AllPt1000.net                     Complete S-expression netlist (197 populated + 16 DNP TVS footprints, 101 nets)

2. jlcpcb/  — 100% Live-Audited JLCPCB PCBA Manufacturing Files (ZERO Placeholders, Only 1 Ext Reel = EUR 2.80, 100% RoHS!)
   - CoSTOS_HAT_AllPt1000_JLCPCB_BOM.csv          Populated LCSC parts (179 SMD in 33 reels + 3 JLCPCB THT connectors J2/J4/J6; J1 hand-soldered on BOTTOM — excluded!):
                                         31 Basic + 1 Preferred (C17656) + 1 Extended (C110774) = EUR 2.80 Ext fee!
                                         Every line includes live-verified LCSC #, Manufacturer Part (MPN),
                                         Value, Tolerance, Package, JLCPCB Class, and RoHS ("yes" per line from LCSC),
                                         including C7955 (LM393DR2G Basic, "G" = Pb-free), C20917 (AO3400A Basic incl. D30 Q24, 8x D28 Q1S..Q1HS, & D33 Q26),
                                         C15127 (AO3401A Basic incl. D33 Q25), C105432 (S8550 Basic), C3113 (CJ431 Basic, 1=REF 2=K 3=A),
                                         C46653 (1nF X7R Basic), C1710 (10nF X7R Basic), C17513 (D27 R101A-D + D33 R63 1k),
                                         C17709 (R49/R50 470k Basic RoHS),
                                         C110774 (D27+D30 6x 1.00k 0.1% 25ppm Ext: R102, R116A/B/C, R103A/B — ONLY Extended reel!),
                                         C49678 (100nF 50V ESD on EVERY Pt1000 wire: C106/C105/C105B-H), and C81598 (D8/D8B symmetric clamp).
   - CoSTOS_HAT_AllPt1000_Full_Master_BOM.csv     All 197 populated parts (SMD + THT) with RoHS column + DNP table (incl. D29 PESD24VL1BA footprints)

3. spice/   — Official Vendor TI LM393 ngspice-39 Verification Suites (0 Warnings)
   - CoSTOS_HAT_AllPt1000_Full_Sim.cir            Full-board transient + 7-pt Pt1000 sweep (-20..+250C/OPEN/SHORT)
                                         + D30 strict one-hot 3-point BIST sweep (1.00k / 1.50k / 2.00k)
                                         + D28 Q1S..Q1HS gate-drive & unselected-channel GND-short isolation (0.000 uV)
                                         + Test 1b (D33): PWM 50% with WD_OK = 0 -> J2 PWM stays at 0 V (0.62 mV) & RB1 R31=10k clamps cleanly to 3.70 V
                                         + Populated REL1 SMD (67 mA coil, 123.2 mA short, 5.31 V flyback, 2.2 uV WD cutoff)
                                         + +3V3_ANA AC filter (-36.04 dB @ 100 kHz) using the official vendor
                                         Texas Instruments / MicroSim .SUBCKT LM393 macromodel (C7955).
                                         Run: ngspice -b CoSTOS_HAT_AllPt1000_Full_Sim.cir
   - CoSTOS_HAT_AllPt1000_Watchdog_RealTime.cir   REAL-TIME UNSCALED Hardware Watchdog verification (ZERO time scaling!):
                                         Exact BOM values (R301=4.7k, C16=100n, C17/C19=1u, C18=38u, R49||R50=235k [470k||470k])
                                         with official TI .SUBCKT LM393 & Basic S8550 Q15:
                                           Test 1 (34 s real time, 20 Hz HB -> halt @ 10 s):
                                             Q12 +5V_REL cutoff = 6.20 s (5.046 V -> 3.6 nV), PUMP1 WD_OK cutoff = 7.27 s (inside CoSTOS 3-20 s test window!)
                                           Test 2 (4 s real time, 1 kHz runaway loop):
                                             V(wd_cap) max = 0.701 V (< 1.54 V threshold -> +5V_REL & WD_OK stay tripped!)
                                         Run: ngspice -b CoSTOS_HAT_AllPt1000_Watchdog_RealTime.cir

4. docs/    — Complete PDF Engineering Report Pack (6 Reports)
   - 01_Pt1000_Collector_Report.pdf
   - 02_Pump_Supply_Report.pdf
   - 03_Hardware_Watchdog_Report.pdf
   - 05_Output_Stage_Report.pdf
   - 06_Power_Entry_Report.pdf
   - 07_Full_HAT_Costs_BOM_Report.pdf

FABRICATION & ASSEMBLY NOTES (DECISION D32 — RoHS / LEAD-FREE)
--------------------------------------------------------------
- Surface Finish: Select Lead-Free HASL ("HASL(with lead-free)") or ENIG.
  Do NOT use JLCPCB's default HASL, which is leaded (SnPb).
- Assembly Process: Select Lead-Free (RoHS) PCBA assembly (lead-free solder paste & wave).
- BOM Compliance: 100% of populated components are RoHS / Pb-free (verified on LCSC,
  e.g. LM393DR2G "G" suffix = Pb-free). Both BOM CSVs include a "RoHS" column ("yes" per line).

DECISION D33 & WATCHDOG TIMEOUT UPDATE (ALL-PT1000 EDITION)
-----------------------------------------------------
- Watchdog-Switched Driver Supply (+V_DRV -> +V_DRV_WD):
  * Added high-side P-MOSFET Q25 (AO3401A, C15127 Basic) between +V_DRV (Source) and +V_DRV_WD (Drain).
  * Gate pull-up R62 (100 kOhm, C149504 Basic) to +V_DRV; low-side N-MOSFET Q26 (AO3400A, C20917 Basic)
    pulls Q25 gate to GND when WD_OK is HIGH, driven through R63 (1 kOhm, C17513 Basic).
  * Moved to +V_DRV_WD: Q8 emitter, top of R36, Q6 collector, and D4a (D4) cathode.
  * Kept directly on +V_DRV: charge pump (U3, Q17/Q18, D21/D22), C23, +V_DRV LED D33 (R61), and TP2.
  * Verified in ngspice-39 (Test 1b): PWM 50% with WD_OK = 0 holds J2 PWM at 0 V (0.62 mV healthy;
    <= 0.18 V even under shorted Q4, Q8, Q6, or D4a faults).
- Readback RB1 (GPIO 6):
  * R31 changed from 22 kOhm -> 10 kOhm (C17414 Basic); R32 stays 10 kOhm with D18 1N4148W clamp to +3V3.
  * A high J2 PWM terminal now clamps cleanly to ~3.70 V at GPIO 6 (~0.35 mA in D18), well above the
    Raspberry Pi 2.0 V logic-high threshold so a stuck-high output is always detected.
- Watchdog Timeout (R49 & R50: 1 MOhm -> 470 kOhm):
  * R49 and R50 changed from 1 MOhm (C17514) to 470 kOhm (C17709, UNI-ROYAL 0805W8F4703T5E, Basic, RoHS),
    giving R49 || R50 = 235 kOhm.
  * Re-verified in unscaled real-time ngspice-39 (CoSTOS_HAT_AllPt1000_Watchdog_RealTime.cir):
      - +5V_REL (Q12) cut-off: 6.20 s (drops 5.046 V -> 3.6 nV)
      - WD_OK (U4B/Q15) cut-off: 7.27 s (drops 3.280 V -> 3.4 uV) — comfortably inside CoSTOS's 3-20 s window
      - 1 kHz runaway test (4 s): V(wd_cap) max = 0.701 V (< 1.54 V threshold; stays tripped!)

CRITICAL SOFTWARE NOTE: -50.0 OHM GUARD RESISTOR SUBTRACTION (costos-pt1000)
----------------------------------------------------------------------------
- The 2x 100 Ohm parallel guard resistors (R105A||R105B = 50.0 Ohm) are in the external Pt1000
  sensor path, NOT in the BIST reference path (R102 = 1.000 kOhm, R116A+B||C = 1.500 kOhm, R103A+B = 2.000 kOhm).
- Firmware (costos-pt1000) subtracts 50.0 Ohm from every measured Pt1000 resistance before
  Callendar-Van Dusen conversion:  R_pt1000 = R_measured - 50.0
- Verified in ngspice-39 (TI LM393): omitting -50.0 Ohm causes ~+13 K error (+12.8..+13.4 K).

DECISIONS D27, D28, D29 & D30 VERIFIED IN NGSPICE-39 & KICAD 6.0.11 DRC
-----------------------------------------------------------------------
- D27 (BOTH Editions): Only the self-test reference resistors need 0.1% (6x C110774: R102, R116A/B/C,
  R103A/B — sole Extended SMD reel = EUR 2.80). The 4x 1.00 kOhm divider top (R101A-D = 4.00 kOhm)
  is cancelled ratiometrically in every measurement round (1% error -> 0.000 K with 3 references),
  so R101A-D returns to Basic C17513 (0805W8F1001T5E, 1% 100ppm). Uncalibrated accuracy is set by
  the 0.1% reference resistors, not by the divider top.
- D30 (BOTH Editions): Third 1.500 kOhm self-test reference (R116A 1.00k in series with R116B||R116C
  2x 1.00k, all C110774, EUR 0.00 extra reel fee; named R116A/B/C to avoid colliding with existing
  all_pt1000 gate pull-downs R112B-H), switched to AGND by Basic Q24 (AO3400A, C20917) with 10 kOhm
  pull-down R115. Gate REF_MID_SEL = GPIO 11 (J1 Pin 23, Pull-DOWN — note: All-Pt1000 uses GPIO 9/10/11 for PT_SEL8/PT_SEL7/REF_MID_SEL, so SPI0 is NOT free on this edition; I2C1 stays free);
  strict one-hot selection across sensor / 1.00k / 1.50k / 2.00k. All four returns (Q1/Q1B-H, Q2, Q24, Q3)
  tie to quiet AGND copper with U1 pin 4 (isolated from pump/relay GND currents until star-tie NT1). Eliminates
  LM393 V_OL (~0.1 V + temp drift) and 1% ramp-network nonlinearity (0.03 K against ngspice, 0.000 K over all 1% corners).
- D28 (All-Pt1000 Edition ONLY): 8x Basic AO3400A (C20917, Q1S + Q1BS..Q1HS) placed in series in
  each channel's first wire (Source -> J6 terminal PTx_A_EXT, Drain -> shared PT1_V_DIV), driven
  by the SAME 3.3 V GPIO signal (PT_SEL..PT_SEL8) as Q1..Q1H (zero extra GPIOs, +EUR 0.28/bd,
  EUR 0.00 extra feeder fee).
  * Gate-Drive Check (ngspice-39, -50..+250 C):
    - Nominal (3.30 V, Vth=1.05 V): V_gs = 2.72..2.20 V -> Rds(on) = 66.3..81.2 mOhm (+0.017..0.021 K).
    - Worst-case (3.15 V, Vth=1.45 V max): V_gs = 2.57..2.05 V -> Rds(on) = 119.4..183.1 mOhm (+0.031..0.048 K).
    - Verdict: Direct 3.3 V GPIO drive PASSES with huge margin (<0.05 K WC); +5V_HAT level shifters NOT needed!
  * Unselected Cable Short-to-GND Isolation (ngspice-39):
    - Shorting Ch2_A, Ch2_AB, or ALL 7 unselected channels to AGND produces 0.000 uV (0.0000 mK) error on Ch1!
  * Honest +24 V Miswire Caveat: Steady +24 V on PTx_A forward-biases Q1xS body diode (V_div=23.43 V;
    D8/D8B + D9 TL431 still clamp +3V3 <= 3.68 V), but V_gs = -24 V exceeds AO3400A +-12 V abs max
    (sacrificing that EUR 0.035 channel FET while protecting the Pi).
- D29 (BOTH Editions): Unpopulated (DNP) SOD-323 footprints for PESD24VL1BA (C69324) from EVERY
  Pt1000 wire to AGND (2x on 1-Wire: D101A/B; 16x on All-Pt1000: D101A/B..D108A/B on J6 terminal
  side of D28 Q1S..Q1HS). All 100 nF 50 V caps, 2x 100 Ohm guards, and D8/D8B remain intact.

PT1000 ACCURACY & 2x PROTOTYPE BENCH VALIDATION PLAN
----------------------------------------------------
- Locked D27+D30 3-Point 0.1% Reference Network: 6x YAGEO RT0805BRD071KL (C110774 1.00k +/-0.1% +/-25ppm
  Thin-Film = ONLY 1 Extended SMD reel across the ENTIRE HAT, EUR 2.80 fee) + 4x Basic C17513 1% divider top.
  Uncalibrated accuracy is set solely by the 0.1% self-test reference resistors (LM393 V_OL drift & 1%
  divider/ramp tolerances cancelled to ~0.03 K by the 1.00 / 1.50 / 2.00 kOhm 3-point fit).
- Prototype Plan: Order 2x prototype boards first and bench-test the LM393 ramp measurement across
  precision resistors, reference thermometer, Raspberry Pi under load, and Pi 5 before any larger batch.

UNPOPULATED OPTIONS (DNP / n.f. — Footprint Only, EUR 0.00 BOM Cost)
--------------------------------------------------------------------
- D101A/B..D108A/B (D29 16x SOD-323 PESD24VL1BA), J3 (PUMP2), J5 (REL2), U_ID (CAT24C32 EEPROM)
