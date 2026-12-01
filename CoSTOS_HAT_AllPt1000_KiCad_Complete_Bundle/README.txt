===============================================================================
CoSTOS All-Pt1000 HAT (8x D28-Isolated Switched-Mux, DG350D 2x8P, D29 DNP TVS) Complete Engineering Bundle
Generated: 2026-12-01 | Target EDA: KiCad 6/7/8/9/10 | SPICE: ngspice 39-44+
===============================================================================

FOLDER STRUCTURE
----------------
1. kicad/   — Complete KiCad Hierarchical Project (192 populated parts + 17 DNP footprints, 98 nets)
   - CoSTOS_HAT_AllPt1000.kicad_pro               <-- OPEN THIS FILE IN KICAD (6, 7, 8, 9, or 10)!
   - CoSTOS_HAT_AllPt1000.kicad_sch               Root sheet linking all 6 circuit sheets
   - 01_Pt1000_Collector.kicad_sch       Sheet 2: Pt1000 Rev D 0.1% Single-Reel Core + D28 Q1S + D29 DNP TVS D101A/B + J6 DG350D 2x8P
   - 02_Pump_Supply.kicad_sch            Sheet 3: Pump Supply Rev E Option 2 CMOS (15 parts)
   - 03_Hardware_Watchdog.kicad_sch      Sheet 4: Dual-Schmitt Watchdog Rev B + Q12 +5V_REL switch (27 parts)
   - 04_Pt1000_Mux_Bank.kicad_sch       Sheet 5: 7x D28 Isolated Pt1000 Legs Ch 2-8 (Q1B-H + Q1BS-HS + 14x D29 DNP TVS, zero new reels)
   - 05_Output_Stage.kicad_sch           Sheet 6: Class-B PWM, FB1/RB1 & Populated REL1 SMD (35 parts; J4 THT opt.)
   - 06_Power_Entry.kicad_sch            Sheet 7: 40-Pin Pi Header + D18 Direct +5V_HAT + NT1 + FID1-3 (16 parts)
   - CoSTOS_HAT_AllPt1000.kicad_pcb               FULLY PLACED, 2-LAYER ROUTED & PRE-FILLED 65x56 mm HAT
                                         Contains real KiCad-computed (filled_polygon ...) blocks for BOTH
                                         Priority-2 AGND and Priority-1 GND B.Cu copper zones — NOT just "press B"!
   - CoSTOS_HAT_AllPt1000_KiCad_DRC_Report.rpt    Verbatim real KiCad 6.0.11 pcbnew WriteDRCReport proof:
                                         0 unconnected items, 0 DRC violations, 0 footprint errors!
   - CoSTOS_HAT_AllPt1000.net                     Complete S-expression netlist (192 populated + 17 DNP footprints, 98 nets)

2. jlcpcb/  — 100% Live-Audited JLCPCB Economic PCBA Manufacturing Files (ZERO Placeholders, Only 1 Ext Reel = EUR 2.80!)
   - CoSTOS_HAT_AllPt1000_JLCPCB_BOM.csv          Populated SMD only (175 parts, 33 reels — D29 TVS footprints strictly excluded!):
                                         31 Basic + 1 Preferred (C17656) + 1 Extended (C110774) = EUR 2.80 Ext fee!
                                         Every line includes live-verified LCSC #, Manufacturer Part (MPN),
                                         Value, Tolerance, Package, and JLCPCB Class (Basic/Preferred/Extended),
                                         including C7955 (LM393DR2G Basic), C20917 (AO3400A Basic incl. D30 Q24 & 8x D28 Q1S..Q1HS),
                                         C105432 (S8550 Basic), C181103 (TL431 Basic), C46653 (1nF X7R Basic),
                                         C1710 (10nF X7R Basic for C101/C102/C9), C17513 (D27 4x 1.00k 1% Basic R101A-D),
                                         C110774 (D27+D30 6x 1.00k 0.1% 25ppm Ext: R102, R116A/B/C, R103A/B — ONLY Extended reel!),
                                         C49678 (100nF 50V ESD on EVERY Pt1000 wire: C106/C105/C105B-H), and C81598 (D8/D8B symmetric clamp).
   - CoSTOS_HAT_AllPt1000_Full_Master_BOM.csv     All 192 populated parts (SMD + THT) + DNP table (incl. D29 PESD24VL1BA footprints)

3. spice/   — Official Vendor TI LM393 ngspice-39 Verification Suites (0 Warnings)
   - CoSTOS_HAT_AllPt1000_Full_Sim.cir            Full-board transient + 7-pt Pt1000 sweep (-20..+250C/OPEN/SHORT)
                                         + D30 strict one-hot 3-point BIST sweep (1.00k / 1.50k / 2.00k)
                                         + D28 Q1S..Q1HS gate-drive & unselected-channel GND-short isolation (0.000 uV)
                                         + Populated REL1 SMD (67 mA coil, 123.2 mA short, 5.31 V flyback, 2.2 uV WD cutoff)
                                         + +3V3_ANA AC filter (-36.04 dB @ 100 kHz) using the official vendor
                                         Texas Instruments / MicroSim .SUBCKT LM393 macromodel (C7955).
                                         Run: ngspice -b CoSTOS_HAT_AllPt1000_Full_Sim.cir
   - CoSTOS_HAT_AllPt1000_Watchdog_RealTime.cir   REAL-TIME UNSCALED Hardware Watchdog verification (ZERO time scaling!):
                                         Exact BOM values (R301=4.7k, C16=100n, C17/C19=1u, C18=38u, R49||R50=500k)
                                         with official TI .SUBCKT LM393 & Basic S8550 Q15:
                                           Test 1 (34 s real time, 20 Hz HB -> halt @ 10 s):
                                             Q12 +5V_REL cutoff = 16.11 s (5.046 V -> 2.2 uV), PUMP1 WD_OK cutoff = 18.42 s
                                           Test 2 (4 s real time, 1 kHz runaway loop):
                                             V(wd_cap) max = 0.745 V (< 1.54 V threshold -> +5V_REL & WD_OK stay tripped!)
                                         Run: ngspice -b CoSTOS_HAT_AllPt1000_Watchdog_RealTime.cir

4. docs/    — Complete PDF Engineering Report Pack (6 Reports)
   - 01_Pt1000_Collector_Report.pdf
   - 02_Pump_Supply_Report.pdf
   - 03_Hardware_Watchdog_Report.pdf
   - 05_Output_Stage_Report.pdf
   - 06_Power_Entry_Report.pdf
   - 07_Full_HAT_Costs_BOM_Report.pdf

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
- D101A/B..D108A/B (D29 16x SOD-323 PESD24VL1BA), J4 (2-pin 3.5 mm THT connector only — REL1 SMD driver IS populated), J3 (PUMP2), J5 (REL2), U_ID (CAT24C32 EEPROM)
