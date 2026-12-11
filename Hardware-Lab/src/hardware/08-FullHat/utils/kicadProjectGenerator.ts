// KiCad 10 Complete Hierarchical Multi-Sheet Project + All-Downloadables ZIP Bundle Generator
// Generates:
//   - CoSTOS_HAT_RevB.kicad_pro (KiCad 10 project configuration + JLCPCB 2-layer DRC rules)
//   - CoSTOS_HAT_RevB.kicad_sch (Root hierarchical sheet linking 6 per-circuit sub-sheets)
//   - 01_Pt1000_Collector.kicad_sch       (31 parts — wired Rev D 0.1% single-reel ratiometric Pt1000 slicer)
//   - 02_Pump_Supply.kicad_sch            (15 parts — wired Rev E Option 2 CMOS doubler)
//   - 03_Hardware_Watchdog.kicad_sch      (27 parts — wired Rev B dual-Schmitt U4 watchdog + Q12 +5V_REL switch)
//   - 04_OneWire_Buses.kicad_sch          (23 parts — wired Rev B 5V 2N7002 buses A & B)
//   - 05_Output_Stage.kicad_sch           (35 parts — wired Rev B Class-B PWM, FB1/RB1 & Populated REL1 SMD; J4 THT opt.)
//   - 06_Power_Entry.kicad_sch            (16 parts — wired D18 direct +5V_HAT 40-pin J1, +3V3_ANA Pi-filter, D9 clamp)
//   - Complete ZIP bundle packing ALL KiCad 10 files, JLCPCB CSVs, ngspice .cir, and ALL 7 PDF reports!

import JSZip from 'jszip';
import {
  CostCalcOptions,
  HatEdition,
  MasterBomLine,
  getMasterBom,
  getMasterBomStats,
} from '../data/masterBom';
import {
  getD29DnpTvsRefs,
  getVerifiedBoardNets,
  generateFullMasterBomCsv,
  generateJlcpcbBomCsv,
  generateKicadNetlist,
  generateKicadPcbStarter,
  generateNgspiceDeck,
  generateWatchdogRealTimeSpiceDeck,
  getVerifiedKicadDrcReport,
} from './kicadAndSpiceExports';
import { buildFullHatCostsPdfDoc } from './exportPdfReport';
import { buildCostosPdfDoc } from '../../01-PT1000/utils/exportPdfReport';
import { DEFAULT_PARAMS as DEFAULT_PT1000_PARAMS } from '../../01-PT1000/physics/model';
import { buildOneWirePdfDoc } from '../../02-OneWire/utils/exportPdfReport';
import { DEFAULT_ONEWIRE_PARAMS } from '../../02-OneWire/physics/model';
import { buildPumpSupplyPdfDoc } from '../../03-PumpSupply/utils/exportPdfReport';
import { DEFAULT_PUMP_PARAMS } from '../../03-PumpSupply/physics/model';
import { buildWatchdogPdfDoc } from '../../04-Watchdog/utils/exportPdfReport';
import { DEFAULT_WATCHDOG_PARAMS } from '../../04-Watchdog/physics/model';
import { buildOutputStagePdfDoc } from '../../05-OutputStage/utils/exportPdfReport';
import { DEFAULT_OUTPUT_PARAMS } from '../../05-OutputStage/physics/model';
import { buildPowerEntryPdfDoc } from '../../06-PowerEntry/utils/exportPdfReport';
import { DEFAULT_POWER_PARAMS } from '../../06-PowerEntry/physics/model';

const ROOT_SCH_UUID = 'c0570500-000b-4000-8000-000000000001';
const PROJECT_NAME = 'CoSTOS_HAT_RevB';

export interface KicadSheetDescriptor {
  id: string;
  pageNumber: number;
  filename: string;
  sheetName: string;
  shortLabel: string;
  subtitle: string;
  uuid: string;
  rootBox: { x: number; y: number; w: number; h: number };
  groups: {
    title: string;
    note: string;
    refs: string[];
  }[];
}

export const KICAD_SUBSHEETS: KicadSheetDescriptor[] = [
  {
    id: '01',
    pageNumber: 2,
    filename: '01_Pt1000_Collector.kicad_sch',
    sheetName: '01. Pt1000 Collector (Rev D — D27/D30 3-Pt BIST)',
    shortLabel: '01 Pt1000',
    subtitle: 'D27 1% R101A-D (Basic C17513) + D30 3-Pt 0.1% BIST (6x C110774: 1.00/1.50/2.00k, Only Ext Reel €2.80) + U1 LM393DR 72 Hz Ramp',
    uuid: 'c0570500-0010-4000-8000-000000000001',
    rootBox: { x: 25.4, y: 30.48, w: 111.76, h: 81.28 },
    groups: [
      {
        title: 'Stage A: Sensor Terminal (J6), 100nF ESD, D29 DNP TVS, D27 1% Divider & D30 0.1% 3-Pt BIST Refs',
        note: 'J6 -> C106+C105 100nF + D29 DNP TVS (D101A/B) + R105A||B 50R (costos-pt1000 subtracts 50R!) + D27 4x1k 1% R101A-D + D30 6x1k 0.1% (R102, R116A/B/C, R103A/B)',
        refs: ['J6', 'C106', 'C105', 'D101A', 'D101B', 'R101A', 'R101B', 'R101C', 'R101D', 'R102', 'R116A', 'R116B', 'R116C', 'R103A', 'R103B', 'R104', 'R105A', 'R105B', 'C103', 'D8', 'D8B'],
      },
      {
        title: 'Stage B: Grounded-Source Strict One-Hot 3-Point BIST Mux (Q1, Q2, Q24, Q3 AO3400A)',
        note: 'GPIO 27 (PT_SEL), GPIO 12 (REF_LO 1.00k), GPIO 16 (REF_MID 1.50k), GPIO 13 (REF_HI 2.00k) — strict one-hot; SPI0 stays free',
        refs: ['Q1', 'Q2', 'Q24', 'Q3', 'R112', 'R113', 'R115', 'R114'],
      },
      {
        title: 'Stage C: U1 LM393DR 72.2 Hz X7R Ramp, Duty-Cycle Slicer & Test Pads (TP3, TP5)',
        note: 'U1B generates 0.48-1.53 V ramp on C101/C102 (2x10nF X7R Basic C1710); U1A slices PT1_SENSE -> DUTY_IN (GPIO 22); TP3=PT_RAMP, TP5=AGND',
        refs: ['U1', 'C104', 'R106', 'R107', 'R108', 'R109', 'R110', 'R111', 'C101', 'C102', 'TP3', 'TP5'],
      },
    ],
  },
  {
    id: '02',
    pageNumber: 3,
    filename: '02_Pump_Supply.kicad_sch',
    sheetName: '02. Pump Supply (Rev E CMOS + D33 WD Switch — 100% Basic)',
    shortLabel: '02 Pump Supply',
    subtitle: 'U3A 57 kHz Osc + AO3401A/AO3400A Doubler (+9.17 V +V_DRV) + D33 WD-Switched +V_DRV_WD (Q25/Q26/R62/R63)',
    uuid: 'c0570500-0020-4000-8000-000000000001',
    rootBox: { x: 152.4, y: 30.48, w: 111.76, h: 81.28 },
    groups: [
      {
        title: 'Stage A: U3A 57 kHz Relaxation Oscillator (U3B Tied Off)',
        note: 'R58 15k + C20 1nF X7R Basic (C46653, <1 mV drift +/-15%); R59 1.5k pull-up (<=3.5 mA); U3B Pin 5=+5V_HAT, Pin 6=GND',
        refs: ['U3', 'C21', 'R54', 'R55', 'R56', 'R58', 'R59', 'C20'],
      },
      {
        title: 'Stage B: Option 2 Rail-to-Rail CMOS Driver (Zero 2xVbe Loss)',
        note: 'Q17 AO3401A + Q18 AO3400A + R60A||B 50R/500mW Basic (2x100R 1206 C17901)',
        refs: ['R60A', 'R60B', 'Q17', 'Q18'],
      },
      {
        title: 'Stage C: SS14 Schottky Villard Charge-Pump Doubler -> +V_DRV, D33 LED & TP2',
        note: 'C22 4.7uF + D21/D22 SS14 + C23 10uF + R61/D33 LED + TP2 stay directly on +V_DRV (+9.17 V nom)',
        refs: ['C22', 'D21', 'D22', 'C23', 'R61', 'D33', 'TP2'],
      },
      {
        title: 'Stage D: D33 Watchdog-Switched Driver Supply (+V_DRV -> +V_DRV_WD)',
        note: 'Q25 AO3401A (S=+V_DRV, D=+V_DRV_WD), R62 100k gate PU to +V_DRV, Q26 AO3400A pulls gate to GND via R63 1k from WD_OK',
        refs: ['Q25', 'R62', 'Q26', 'R63'],
      },
    ],
  },
  {
    id: '03',
    pageNumber: 4,
    filename: '03_Hardware_Watchdog.kicad_sch',
    sheetName: '03. Hardware Watchdog (Rev B — 100% Basic)',
    shortLabel: '03 Watchdog',
    subtitle: 'Bandpass Charge Pump (R49/R50 470k) + Dedicated U4 LM393DR2G Dual Schmitt (6.20 s REL / 7.27 s WD_OK)',
    uuid: 'c0570500-0030-4000-8000-000000000001',
    rootBox: { x: 279.4, y: 30.48, w: 111.76, h: 81.28 },
    groups: [
      {
        title: 'Stage A: Bandpass LPF, Double-Fault DC Block, Hold Bank & TP4',
        note: 'GPIO 24 (WD_HB 20 Hz) -> R301/C16 LPF -> C17/C19 1uF -> D19/D20 -> C18A/B (2x22uF 1206) || R49/R50 470k (C17709); TP4=WD_VCAP',
        refs: ['R301', 'C16', 'C17', 'C19', 'D19', 'D20', 'C18A', 'C18B', 'R49', 'R50', 'JP1', 'TP4'],
      },
      {
        title: 'Stage B: U4 LM393DR2G (C7955) Dual Schmitt Comparators & Threshold Dividers',
        note: 'U4A (1.54V/0.91V -> 6.20 s +5V_REL cutoff, TI LM393 unscaled SPICE) & U4B (1.35V/0.79V -> 7.27 s WD_OK cutoff)',
        refs: ['U4', 'C301', 'R320', 'R321', 'R325', 'R323', 'R322', 'R324', 'R310', 'R311'],
      },
      {
        title: 'Stage C: High-Side +5V_REL Switch (Q12), Basic S8550 Q15 Inverter, Green D3 & Red D36 FAULT LED',
        note: 'Q12 AO3401A cuts +5V_REL at 6.20 s; Q15 S8550 drives WD_OK -> Q5 & D33 R63/Q26/Q25 at 7.27 s; Q23 drives Red D36',
        refs: ['Q12', 'Q15', 'R312', 'R313', 'R305', 'D3', 'Q23', 'R314', 'D36'],
      },
    ],
  },
  {
    id: '04',
    pageNumber: 5,
    filename: '04_OneWire_Buses.kicad_sch',
    sheetName: '04. 1-Wire Buses A & B (Rev B — 100% Basic)',
    shortLabel: '04 1-Wire',
    subtitle: 'Shared 3.92 V Gate Bias + Dual 5 V 2N7002 Level-Shifters + Basic TL431 5.36 V Clamps (0 Ext Reels!)',
    uuid: 'c0570500-0040-4000-8000-000000000001',
    rootBox: { x: 25.4, y: 132.08, w: 111.76, h: 81.28 },
    groups: [
      {
        title: 'Stage A: Shared 3.92 V Low-Vgs Gate Bias Rail (V_G_1W)',
        note: '+5V_HAT -> R405 1.5k -> D23 1N4148W to +3V3 (clamps V_G = 3.92 V) + C24 100nF bypass',
        refs: ['R405', 'D23', 'C24'],
      },
      {
        title: 'Stage B: 1-Wire Bus A (GPIO 4 -> Q19 2N7002 -> J6:3-5 + D31 TL431 Clamp + D34 VDD LED)',
        note: 'D26 SS14; D31 Basic TL431 (C181103, 5.36V clamp); R406 2.2k PU; R401/402 100R 1206; R410 4.7k + D34 LED -> J6:3-5',
        refs: ['R408', 'Q19', 'D26', 'D31', 'R412A', 'R412B', 'R413', 'R406', 'R401', 'R402', 'D24', 'D25', 'C25', 'R410', 'D34'],
      },
      {
        title: 'Stage C: 1-Wire Bus B (GPIO 17 -> Q20 2N7002 -> J6:6-8 + D32 TL431 Clamp + D35 VDD LED)',
        note: 'D29 SS14; D32 Basic TL431 (C181103, 5.36V clamp); R407 2.2k PU; R403/404 100R 1206; R411 4.7k + D35 LED -> J6:6-8',
        refs: ['R409', 'Q20', 'D29', 'D32', 'R414A', 'R414B', 'R415', 'R407', 'R403', 'R404', 'D27', 'D28', 'C26', 'R411', 'D35'],
      },
    ],
  },
  {
    id: '05',
    pageNumber: 6,
    filename: '05_Output_Stage.kicad_sch',
    sheetName: '05. Output Stage: PWM (+V_DRV_WD), FB1/RB1 & REL1 SMD (100% Basic)',
    shortLabel: '05 Output Stage',
    subtitle: 'D33 +V_DRV_WD Class-B Push-Pull + R31=10k RB1 Clamped (3.70 V) + FB1 + Populated REL1 SMD (0 Ext!)',
    uuid: 'c0570500-0050-4000-8000-000000000001',
    rootBox: { x: 152.4, y: 132.08, w: 111.76, h: 81.28 },
    groups: [
      {
        title: 'Stage A: Watchdog Series-AND Gate (Q4/Q5) & D33 +V_DRV_WD Class-B Push-Pull (Q6/Q7/Q8)',
        note: 'D33: Q8:E, R36:1, Q6:C & D4:K supplied from WD-switched +V_DRV_WD (Sheet 02 Q25/Q26/R62/R63); J2 PWM = 0 V when WD_OK=0',
        refs: ['R7', 'R33', 'Q4', 'Q5', 'R35', 'R36', 'Q8', 'R37', 'Q6', 'Q7', 'D4', 'D5', 'R9A', 'R9B', 'R38', 'R22', 'D12', 'J2'],
      },
      {
        title: 'Stage B: Pump Readback RB1 (GPIO 6, D33 R31=10k) & Feedback Input FB1 (GPIO 23)',
        note: 'D33 RB1: R31 10k / R32 10k + D18 clamp (3.70 V clamped, ~0.35 mA in D18); FB1: R12A||B 2.35k + D17/D30 + R11 22k + C9 10nF',
        refs: ['R31', 'R32', 'D18', 'R12A', 'R12B', 'R11', 'C9', 'D17', 'D30'],
      },
      {
        title: 'Stage C: Populated REL1 SMD Driver (D25 — 123 mA Limit, J4 THT Opt.) & Spare REL2 Pull-Down',
        note: 'Q10 AO3400A + Q11 MMBT3904 + R501A||B (2x10R = 5.0R) + D6 SS14 + D7 Green LED (R17 2.2k); 0 Ext reels; J4 THT opt., R16/R19 100k',
        refs: ['R15', 'R16', 'Q10', 'Q11', 'R501A', 'R501B', 'D6', 'R17', 'D7', 'R19'],
      },
    ],
  },
  {
    id: '06',
    pageNumber: 7,
    filename: '06_Power_Entry.kicad_sch',
    sheetName: '06. Power Entry (D18 Direct +5V — 100% Basic) & Pi J1',
    shortLabel: '06 Power Entry',
    subtitle: 'J1 40-Pin Pi 4/5 Header + D18 Direct +5V_HAT (5.045 V) + +3V3_ANA Pi-Filter (-36 dB) + D9 Basic TL431',
    uuid: 'c0570500-0060-4000-8000-000000000001',
    rootBox: { x: 279.4, y: 132.08, w: 111.76, h: 81.28 },
    groups: [
      {
        title: 'Stage A: Raspberry Pi 40-Pin Header (J1), M2.5 Holes, Star-Ground NT1 & Optical Fiducials',
        note: 'Pins 2/4 +5V_HAT direct (D18), Pins 1/17 +3V3, NT1 explicit GND<->AGND copper bridge at Pins 9/14, FID1-3 fiducials',
        refs: ['J1', 'H1', 'H2', 'H3', 'H4', 'NT1', 'FID1', 'FID2', 'FID3'],
      },
      {
        title: 'Stage B: D18 Direct +5V_HAT Bulk Reservoir (44 uF MLCC), PWR LED D2 & TP1',
        note: 'Matched to CoSTOS D18 (foldback eFuse dropped — saves EUR 2.80 Ext fee C15545): +5V_HAT = 5.045 V; C2A/B 2x22uF 1206 + C601 100nF; TP1=+5V_HAT',
        refs: ['C2A', 'C2B', 'C601', 'R1', 'D2', 'TP1'],
      },
      {
        title: 'Stage C: +3V3 Pi-OFF Clamp (D9 Basic TL431 3.67 V) & +3V3_ANA Quiet Pi-Filter',
        note: 'D9 Basic TL431 (C181103, R605 4.7k / R606 10k) + R604 4.7k absorb +24V back-feed <= 3.68 V; R602 10R + C604 10uF + C603 (-36.04 dB)',
        refs: ['C602', 'D9', 'R605', 'R606', 'R604', 'R602', 'C604', 'C603'],
      },
    ],
  },
];

const ALL_PT1000_SHEET_01: KicadSheetDescriptor = {
  ...KICAD_SUBSHEETS[0],
  subtitle: 'D27 1% R101A-D + D28 Isolated 8-Ch (Q1S..Q1HS) + D29 DNP TVS + D30 3-Pt 0.1% BIST (6x C110774) + U1 LM393DR',
  groups: [
    KICAD_SUBSHEETS[0].groups[0],
    {
      title: 'Stage B: Ch1 D28 High-Side Isolation (Q1S) + Low-Side & D30 3-Point BIST Mux (Q1, Q2, Q24, Q3 AO3400A)',
      note: 'Q1S shares GPIO 27 PT_SEL with Q1; strict one-hot BIST: GPIO 12 (1.00k Q2), GPIO 11 (1.50k Q24), GPIO 13 (2.00k Q3); costos-pt1000 subtracts 50R',
      refs: ['Q1S', 'Q1', 'Q2', 'Q24', 'Q3', 'R112', 'R113', 'R115', 'R114'],
    },
    KICAD_SUBSHEETS[0].groups[2],
  ],
};

const ALL_PT1000_SHEET_04: KicadSheetDescriptor = {
  id: '04',
  pageNumber: 5,
  filename: '04_Pt1000_Mux_Bank.kicad_sch',
  sheetName: '04. Pt1000 Mux Bank (Ch 2-8, D28 Isolated + D29 DNP TVS)',
  shortLabel: '04 Pt1000 Mux',
  subtitle: '7x D28 High-Side + Low-Side Switched-Mux Pt1000 Legs (Q1B-H + Q1BS-HS) + 14x D29 DNP SOD-323 TVS on J6 DG350D',
  uuid: 'c0570500-0040-4000-8000-000000000001',
  rootBox: { x: 25.4, y: 132.08, w: 111.76, h: 81.28 },
  groups: [
    {
      title: 'Stage A: Upper Tier Bank A — Ch 2 (GPIO 17), Ch 3 (GPIO 16), Ch 4 (GPIO 26) [D28 Q1BS-DS + D29 DNP TVS]',
      note: 'D28 Q1BS-DS (S->J6, D->PT1_V_DIV, shared PT_SEL2-4 gates) + D29 DNP D102-104A/B (terminal side) + C105B-D + R105B-D 50R + Q1B-D',
      refs: [
        'Q1BS', 'D102A', 'D102B', 'C105B', 'R105BA', 'R105BB', 'Q1B', 'R112B',
        'Q1CS', 'D103A', 'D103B', 'C105C', 'R105CA', 'R105CB', 'Q1C', 'R112C',
        'Q1DS', 'D104A', 'D104B', 'C105D', 'R105DA', 'R105DB', 'Q1D', 'R112D',
      ],
    },
    {
      title: 'Stage B: Lower Tier Bank B — Ch 5 (GPIO 19) & Ch 6 (GPIO 21) [D28 Q1ES-FS + D29 DNP TVS]',
      note: 'D28 Q1ES-FS (shared PT_SEL5-6 gates, 0 extra GPIOs) + D29 DNP D105-106A/B + C105E/F + R105E/F 50R + Q1E/F',
      refs: [
        'Q1ES', 'D105A', 'D105B', 'C105E', 'R105EA', 'R105EB', 'Q1E', 'R112E',
        'Q1FS', 'D106A', 'D106B', 'C105F', 'R105FA', 'R105FB', 'Q1F', 'R112F',
      ],
    },
    {
      title: 'Stage C: Lower Tier Bank B — Ch 7 (GPIO 10) & Ch 8 (GPIO 9) [D28 Q1GS-HS + D29 DNP TVS]',
      note: 'D28 Q1GS-HS (shared PT_SEL7-8 gates) + D29 DNP D107-108A/B + C105G/H + R105G/H 50R + Q1G/H (SW subtracts 50 Ohm!)',
      refs: [
        'Q1GS', 'D107A', 'D107B', 'C105G', 'R105GA', 'R105GB', 'Q1G', 'R112G',
        'Q1HS', 'D108A', 'D108B', 'C105H', 'R105HA', 'R105HB', 'Q1H', 'R112H',
      ],
    },
  ],
};

export function getKicadSubsheets(edition: HatEdition = 'onewire'): KicadSheetDescriptor[] {
  if (edition === 'onewire') return KICAD_SUBSHEETS;
  return KICAD_SUBSHEETS.map((s) =>
    s.id === '01'
      ? ALL_PT1000_SHEET_01
      : s.id === '04'
        ? ALL_PT1000_SHEET_04
        : s
  );
}

export function getProjectName(edition: HatEdition = 'onewire'): string {
  return edition === 'all_pt1000' ? 'CoSTOS_HAT_AllPt1000' : PROJECT_NAME;
}

// ---- Helpers: Component lookup, Pin->Net lookup, Strict RFC-4122 Hex UUIDs ----

interface ComponentMeta {
  ref: string;
  line: MasterBomLine;
  libId: string;
  isDnp?: boolean;
}

type SymbolPinSpec = {
  pin: string;
  name: string;
  /** Pin connection tip in lib Y-up coordinates (mm, multiples of 2.54) */
  px: number;
  py: number;
  /** Direction stub goes outward from tip on sheet (mm) */
  stubDx: number;
  stubDy: number;
  labelAngle: 0 | 90 | 180 | 270;
  justify: 'left' | 'right';
};

function getLibIdForComponent(ref: string, line: MasterBomLine): string {
  if (ref === 'J1') return 'CoSTOS:Conn_Pi_2x20';
  if (ref.startsWith('TP')) return 'CoSTOS:TestPoint';
  if (ref.startsWith('FID')) return 'CoSTOS:Fiducial';
  if (ref === 'NT1') return 'CoSTOS:NetTie_2';
  if (ref.startsWith('H')) return 'CoSTOS:MountingHole_Pad';
  if (ref.startsWith('U')) return 'CoSTOS:LM393DR';
  if (ref === 'D9' || ref === 'D31' || ref === 'D32') return 'CoSTOS:D_Zener_SOT23';
  if (ref.startsWith('D')) return 'CoSTOS:D';
  if (ref.startsWith('R')) return 'CoSTOS:R';
  if (ref.startsWith('C')) return 'CoSTOS:C';
  if (ref.startsWith('Q')) {
    if (line.mpn.includes('AO3401') || line.value.includes('PMOS')) return 'CoSTOS:Q_PMOS_GSD';
    if (line.mpn.includes('AO3400') || line.mpn.includes('2N7002') || line.value.includes('NMOS')) return 'CoSTOS:Q_NMOS_GSD';
    if (line.mpn.includes('3906') || line.mpn.includes('8550') || line.value.includes('PNP')) return 'CoSTOS:Q_PNP_BEC';
    return 'CoSTOS:Q_NPN_BEC';
  }
  if (line.pinsPerPart === 16) return 'CoSTOS:Conn_02x08_Pt1000';
  if (line.pinsPerPart === 8) return 'CoSTOS:Conn_01x08_Sensor';
  if (line.pinsPerPart === 3) return 'CoSTOS:Conn_01x03';
  return 'CoSTOS:Conn_01x02';
}

function getSymbolPins(libId: string): SymbolPinSpec[] {
  switch (libId) {
    case 'CoSTOS:R':
    case 'CoSTOS:C':
      return [
        { pin: '1', name: '1', px: -5.08, py: 0, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '2', name: '2', px: 5.08, py: 0, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:D':
      return [
        { pin: '1', name: 'K', px: -5.08, py: 0, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '2', name: 'A', px: 5.08, py: 0, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:D_Zener_SOT23':
      return [
        { pin: '1', name: 'A', px: -5.08, py: 2.54, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '2', name: 'REF', px: -5.08, py: -2.54, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '3', name: 'K', px: 5.08, py: 0, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:Q_NMOS_GSD':
      return [
        { pin: '1', name: 'G', px: -5.08, py: 0, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '3', name: 'D', px: 5.08, py: 2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '2', name: 'S', px: 5.08, py: -2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:Q_PMOS_GSD':
      return [
        { pin: '1', name: 'G', px: -5.08, py: 0, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '2', name: 'S', px: 5.08, py: 2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '3', name: 'D', px: 5.08, py: -2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:Q_NPN_BEC':
      return [
        { pin: '1', name: 'B', px: -5.08, py: 0, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '3', name: 'C', px: 5.08, py: 2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '2', name: 'E', px: 5.08, py: -2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:Q_PNP_BEC':
      return [
        { pin: '1', name: 'B', px: -5.08, py: 0, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '2', name: 'E', px: 5.08, py: 2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '3', name: 'C', px: 5.08, py: -2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:LM393DR':
      return [
        { pin: '3', name: 'IN1+', px: -12.7, py: 7.62, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '2', name: 'IN1-', px: -12.7, py: 2.54, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '5', name: 'IN2+', px: -12.7, py: -2.54, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '6', name: 'IN2-', px: -12.7, py: -7.62, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '1', name: 'OUT1', px: 12.7, py: 5.08, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '7', name: 'OUT2', px: 12.7, py: -5.08, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '8', name: 'V+', px: 0, py: 12.7, stubDx: 0, stubDy: -3.81, labelAngle: 90, justify: 'left' },
        { pin: '4', name: 'GND', px: 0, py: -12.7, stubDx: 0, stubDy: 3.81, labelAngle: 270, justify: 'left' },
      ];
    case 'CoSTOS:Conn_01x02':
      return [
        { pin: '1', name: 'Pin_1', px: 7.62, py: 2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '2', name: 'Pin_2', px: 7.62, py: -2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:Conn_01x03':
      return [
        { pin: '1', name: 'Pin_1', px: 7.62, py: 2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '2', name: 'Pin_2', px: 7.62, py: 0, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
        { pin: '3', name: 'Pin_3', px: 7.62, py: -2.54, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:Conn_01x08_Sensor': {
      // Combined 8-Pin DG350-3.5-08P Fixed Screw Block: PT1± (1-2), 1W-A 5V/DQ/G (3-5), 1W-B 5V/DQ/G (6-8)
      const names = ['PT1+', 'PT1-', '1WA_5V', '1WA_DQ', '1WA_GND', '1WB_5V', '1WB_DQ', '1WB_GND'];
      return names.map((name, row) => ({
        pin: String(row + 1),
        name,
        px: 7.62,
        py: +(8.89 - row * 2.54).toFixed(2),
        stubDx: 7.62,
        stubDy: 0,
        labelAngle: 0,
        justify: 'left' as const,
      }));
    }
    case 'CoSTOS:Conn_02x08_Pt1000': {
      // Top Plug Bank A (Pins 1..8: PT1+..PT4-) on left, Bottom Plug Bank B (Pins 9..16: PT5+..PT8-) on right
      const specs: SymbolPinSpec[] = [];
      for (let row = 0; row < 8; row++) {
        const py = +(8.89 - row * 2.54).toFixed(2);
        const chA = Math.floor(row / 2) + 1;
        const chB = chA + 4;
        const pol = row % 2 === 0 ? '+' : '-';
        specs.push({
          pin: String(row + 1),
          name: `PT${chA}${pol}`,
          px: -10.16,
          py,
          stubDx: -7.62,
          stubDy: 0,
          labelAngle: 180,
          justify: 'right',
        });
        specs.push({
          pin: String(row + 9),
          name: `PT${chB}${pol}`,
          px: 10.16,
          py,
          stubDx: 7.62,
          stubDy: 0,
          labelAngle: 0,
          justify: 'left',
        });
      }
      return specs;
    }
    case 'CoSTOS:MountingHole_Pad':
    case 'CoSTOS:TestPoint':
      return [
        { pin: '1', name: '1', px: 5.08, py: 0, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:Fiducial':
      return [];
    case 'CoSTOS:NetTie_2':
      return [
        { pin: '1', name: 'GND', px: -5.08, py: 0, stubDx: -5.08, stubDy: 0, labelAngle: 180, justify: 'right' },
        { pin: '2', name: 'AGND', px: 5.08, py: 0, stubDx: 5.08, stubDy: 0, labelAngle: 0, justify: 'left' },
      ];
    case 'CoSTOS:Conn_Pi_2x20': {
      const specs: SymbolPinSpec[] = [];
      for (let row = 0; row < 20; row++) {
        const py = +(24.13 - row * 2.54).toFixed(2); // top=24.13 down to -24.13 in Y-up
        const oddPin = String(row * 2 + 1);
        const evenPin = String(row * 2 + 2);
        specs.push({
          pin: oddPin,
          name: `P${oddPin}`,
          px: -12.7,
          py,
          stubDx: -7.62,
          stubDy: 0,
          labelAngle: 180,
          justify: 'right',
        });
        specs.push({
          pin: evenPin,
          name: `P${evenPin}`,
          px: 12.7,
          py,
          stubDx: 7.62,
          stubDy: 0,
          labelAngle: 0,
          justify: 'left',
        });
      }
      return specs;
    }
    default:
      return [];
  }
}

function buildLibSymbolSexpr(libId: string): string {
  const shortName = libId.split(':')[1];
  const pins = getSymbolPins(libId);

  const pinTypeFor = (lib: string, pName: string): string => {
    if (pName === 'V+' || pName === 'GND') return 'power_in';
    if (pName === 'OUT1' || pName === 'OUT2') return 'open_collector';
    if (pName.startsWith('IN')) return 'input';
    if (pName === 'NC') return 'no_connect';
    return 'passive';
  };

  let graphic = '';
  let refPos = '(at 0 5.08 0)';
  let valPos = '(at 0 -5.08 0)';

  if (libId === 'CoSTOS:R') {
    graphic = `      (rectangle (start -2.54 1.016) (end 2.54 -1.016) (stroke (width 0.254) (type default)) (fill (type none)))`;
    refPos = '(at 0 2.54 0)';
    valPos = '(at 0 -2.54 0)';
  } else if (libId === 'CoSTOS:C') {
    graphic =
      `      (polyline (pts (xy -0.762 2.032) (xy -0.762 -2.032)) (stroke (width 0.3048) (type default)) (fill (type none)))\n` +
      `      (polyline (pts (xy 0.762 2.032) (xy 0.762 -2.032)) (stroke (width 0.3048) (type default)) (fill (type none)))\n` +
      `      (polyline (pts (xy -2.54 0) (xy -0.762 0)) (stroke (width 0.1524) (type default)) (fill (type none)))\n` +
      `      (polyline (pts (xy 0.762 0) (xy 2.54 0)) (stroke (width 0.1524) (type default)) (fill (type none)))`;
    refPos = '(at 0 3.556 0)';
    valPos = '(at 0 -3.556 0)';
  } else if (libId === 'CoSTOS:D') {
    graphic =
      `      (polyline (pts (xy -1.27 1.27) (xy -1.27 -1.27)) (stroke (width 0.254) (type default)) (fill (type none)))\n` +
      `      (polyline (pts (xy 1.27 1.27) (xy 1.27 -1.27) (xy -1.27 0) (xy 1.27 1.27)) (stroke (width 0.254) (type default)) (fill (type none)))\n` +
      `      (polyline (pts (xy -2.54 0) (xy 2.54 0)) (stroke (width 0.1524) (type default)) (fill (type none)))`;
    refPos = '(at 0 2.794 0)';
    valPos = '(at 0 -2.794 0)';
  } else if (libId === 'CoSTOS:D_Zener_SOT23') {
    graphic =
      `      (rectangle (start -2.54 3.81) (end 2.54 -3.81) (stroke (width 0.254) (type default)) (fill (type background)))`;
    refPos = '(at 0 5.334 0)';
    valPos = '(at 0 -5.334 0)';
  } else if (libId.startsWith('CoSTOS:Q_')) {
    graphic =
      `      (circle (center 0.508 0) (radius 3.048) (stroke (width 0.254) (type default)) (fill (type background)))\n` +
      `      (polyline (pts (xy -0.762 1.778) (xy -0.762 -1.778)) (stroke (width 0.3048) (type default)) (fill (type none)))\n` +
      `      (polyline (pts (xy -2.54 0) (xy -0.762 0)) (stroke (width 0.1524) (type default)) (fill (type none)))\n` +
      `      (polyline (pts (xy -0.762 1.016) (xy 2.54 2.54)) (stroke (width 0.1524) (type default)) (fill (type none)))\n` +
      `      (polyline (pts (xy -0.762 -1.016) (xy 2.54 -2.54)) (stroke (width 0.1524) (type default)) (fill (type none)))`;
    refPos = '(at 0 4.572 0)';
    valPos = '(at 0 -4.572 0)';
  } else if (libId === 'CoSTOS:LM393DR') {
    graphic = `      (rectangle (start -10.16 10.16) (end 10.16 -10.16) (stroke (width 0.254) (type default)) (fill (type background)))`;
    refPos = '(at -6.35 12.7 0)';
    valPos = '(at 6.35 -12.7 0)';
  } else if (libId === 'CoSTOS:Conn_01x02' || libId === 'CoSTOS:Conn_01x03') {
    graphic = `      (rectangle (start -2.54 3.81) (end 5.08 -3.81) (stroke (width 0.254) (type default)) (fill (type background)))`;
    refPos = '(at 1.27 5.334 0)';
    valPos = '(at 1.27 -5.334 0)';
  } else if (libId === 'CoSTOS:MountingHole_Pad') {
    graphic =
      `      (circle (center 0 0) (radius 1.905) (stroke (width 0.254) (type default)) (fill (type background)))\n` +
      `      (circle (center 0 0) (radius 0.889) (stroke (width 0.254) (type default)) (fill (type none)))`;
    refPos = '(at 0 3.302 0)';
    valPos = '(at 0 -3.302 0)';
  } else if (libId === 'CoSTOS:TestPoint') {
    graphic =
      `      (circle (center 0 0) (radius 1.27) (stroke (width 0.254) (type default)) (fill (type background)))\n` +
      `      (polyline (pts (xy 1.27 0) (xy 2.54 0)) (stroke (width 0.1524) (type default)) (fill (type none)))`;
    refPos = '(at 0 2.794 0)';
    valPos = '(at 0 -2.794 0)';
  } else if (libId === 'CoSTOS:Fiducial') {
    graphic =
      `      (circle (center 0 0) (radius 1.27) (stroke (width 0.254) (type default)) (fill (type none)))\n` +
      `      (circle (center 0 0) (radius 0.508) (stroke (width 0.254) (type default)) (fill (type outline)))`;
    refPos = '(at 0 2.794 0)';
    valPos = '(at 0 -2.794 0)';
  } else if (libId === 'CoSTOS:NetTie_2') {
    graphic =
      `      (circle (center 0 0) (radius 1.524) (stroke (width 0.254) (type default)) (fill (type background)))\n` +
      `      (polyline (pts (xy -2.54 0) (xy 2.54 0)) (stroke (width 0.3048) (type default)) (fill (type none)))`;
    refPos = '(at 0 2.794 0)';
    valPos = '(at 0 -2.794 0)';
  } else if (libId === 'CoSTOS:Conn_01x08_Sensor') {
    graphic = `      (rectangle (start -5.08 11.43) (end 5.08 -11.43) (stroke (width 0.254) (type default)) (fill (type background)))`;
    refPos = '(at 0 13.97 0)';
    valPos = '(at 0 -13.97 0)';
  } else if (libId === 'CoSTOS:Conn_02x08_Pt1000') {
    graphic = `      (rectangle (start -7.62 11.43) (end 7.62 -11.43) (stroke (width 0.254) (type default)) (fill (type background)))`;
    refPos = '(at 0 13.97 0)';
    valPos = '(at 0 -13.97 0)';
  } else if (libId === 'CoSTOS:Conn_Pi_2x20') {
    graphic = `      (rectangle (start -10.16 26.67) (end 10.16 -26.67) (stroke (width 0.254) (type default)) (fill (type background)))`;
    refPos = '(at 0 29.21 0)';
    valPos = '(at 0 -29.21 0)';
  }

  const showPinNames =
    libId === 'CoSTOS:LM393DR' ||
    libId === 'CoSTOS:Conn_Pi_2x20' ||
    libId === 'CoSTOS:Conn_02x08_Pt1000' ||
    libId === 'CoSTOS:Conn_01x08_Sensor' ||
    libId === 'CoSTOS:Conn_01x02' ||
    libId === 'CoSTOS:Conn_01x03' ||
    libId.startsWith('CoSTOS:Q_') ||
    libId === 'CoSTOS:D_Zener_SOT23';

  const pinLines = pins
    .map((p) => {
      // Pin points INWARD toward body from (px, py)
      let angle = 0;
      if (p.px < 0) angle = 0;
      else if (p.px > 0) angle = 180;
      else if (p.py > 0) angle = 270;
      else angle = 90;
      const len = 2.54;
      const pType = pinTypeFor(libId, p.name);
      return `      (pin ${pType} line (at ${p.px} ${p.py} ${angle}) (length ${len}) (name "${p.name}" (effects (font (size 0.9 0.9)))) (number "${p.pin}" (effects (font (size 0.9 0.9)))))`;
    })
    .join('\n');

  const refPrefix = shortName.startsWith('TestPoint')
    ? 'TP'
    : shortName.startsWith('Fiducial')
      ? 'FID'
      : shortName.startsWith('NetTie')
        ? 'NT'
        : shortName.startsWith('R')
          ? 'R'
          : shortName.startsWith('C') && !shortName.startsWith('Conn')
            ? 'C'
            : shortName.startsWith('D')
              ? 'D'
              : shortName.startsWith('Q')
                ? 'Q'
                : shortName.startsWith('LM')
                  ? 'U'
                  : shortName.startsWith('Mounting')
                    ? 'H'
                    : 'J';

  return `    (symbol "${libId}"
      (pin_names (offset 0.508)${showPinNames ? '' : ' (hide yes)'})
      (exclude_from_sim no)
      (in_bom yes)
      (on_board yes)
      (property "Reference" "${refPrefix}" ${refPos} (effects (font (size 1.27 1.27))))
      (property "Value" "${shortName}" ${valPos} (effects (font (size 1.27 1.27))))
      (property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
      (property "Datasheet" "~" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
      (symbol "${shortName}_0_1"
${graphic}
      )
      (symbol "${shortName}_1_1"
${pinLines}
      )
    )`;
}

function buildComponentLookup(edition: HatEdition = 'onewire'): Map<string, ComponentMeta> {
  const map = new Map<string, ComponentMeta>();
  for (const line of getMasterBom(edition)) {
    for (const ref of line.designators) {
      map.set(ref, { ref, line, libId: getLibIdForComponent(ref, line) });
    }
  }
  // D29: Register unpopulated SOD-323 TVS footprints (PESD24VL1BA, C69324) with isDnp: true
  const d29Line: MasterBomLine = {
    id: 'd29_pesd24v_dnp',
    designators: getD29DnpTvsRefs(edition),
    subsystems: edition === 'all_pt1000' ? ['01', '04'] : ['01'],
    mpn: 'PESD24VL1BA',
    value: 'PESD24VL1BA (DNP)',
    tolerance: '24V Bidirectional ESD (DNP)',
    partName: 'Nexperia PESD24VL1BA 24V Bidirectional ESD TVS (D29 DNP Footprint)',
    footprint: 'Diode_SMD:D_SOD-323',
    shortPkg: 'SOD-323',
    lcsc: 'DNP',
    bomClass: 'Basic',
    unitCostEur: 0,
    pinsPerPart: 2,
    purpose: 'D29 unpopulated SOD-323 ESD TVS footprint (C69324) from Pt1000 wire to AGND',
  };
  for (const dRef of d29Line.designators) {
    map.set(dRef, { ref: dRef, line: d29Line, libId: 'CoSTOS:D', isDnp: true });
  }
  return map;
}

function buildPinNetLookup(edition: HatEdition = 'onewire'): Map<string, string> {
  const map = new Map<string, string>();
  for (const net of getVerifiedBoardNets(edition)) {
    for (const [ref, pin] of net.nodes) {
      map.set(`${ref}:${pin}`, net.name);
    }
  }
  return map;
}

/** Determine which nets span >1 subsheet (must be global_label) vs local to 1 subsheet */
function buildGlobalNetSet(edition: HatEdition = 'onewire'): Set<string> {
  const refToSheet = new Map<string, string>();
  for (const sheet of getKicadSubsheets(edition)) {
    for (const g of sheet.groups) {
      for (const r of g.refs) refToSheet.set(r, sheet.id);
    }
  }
  const globals = new Set<string>(['GND', 'AGND', '+5V_PI', '+5V_HAT', '+V_DRV', '+3V3', '+3V3_ANA']);
  for (const net of getVerifiedBoardNets(edition)) {
    const sheets = new Set<string>();
    for (const [ref] of net.nodes) {
      const s = refToSheet.get(ref);
      if (s) sheets.add(s);
    }
    if (sheets.size > 1) globals.add(net.name);
  }
  return globals;
}

function makeUuidFactory(sheetNumericId: number) {
  let seq = 1;
  const block = sheetNumericId.toString(16).padStart(4, '0');
  return () => {
    const s = (seq++).toString(16).padStart(12, '0');
    return `c0570500-${block}-4000-8000-${s}`;
  };
}

function esc(str: string): string {
  return str
    .replace(/Ω/g, 'Ohm')
    .replace(/µ/g, 'u')
    .replace(/μ/g, 'u')
    .replace(/×/g, 'x')
    .replace(/±/g, '+/-')
    .replace(/°/g, 'deg')
    .replace(/"/g, "'");
}

/** Snap to exact 1.27 mm KiCad schematic grid */
function snap(mm: number): number {
  return +(Math.round(mm / 1.27) * 1.27).toFixed(2);
}

/** Generate one complete, wired, KiCad 10-native sub-sheet (.kicad_sch) */
export function generateKicadSubsheet(sheetId: string, edition: HatEdition = 'onewire'): string {
  const sheet = getKicadSubsheets(edition).find((s) => s.id === sheetId);
  if (!sheet) throw new Error(`Unknown KiCad subsheet: ${sheetId}`);

  const dateStr = new Date().toISOString().slice(0, 10);
  const compMap = buildComponentLookup(edition);
  const pinNetMap = buildPinNetLookup(edition);
  const globalNets = buildGlobalNetSet(edition);
  const nextUuid = makeUuidFactory(0x100 + sheet.pageNumber * 0x10);

  // Collect all unique libIds needed on this sheet
  const usedLibIds = new Set<string>();
  for (const g of sheet.groups) {
    for (const ref of g.refs) {
      const meta = compMap.get(ref);
      if (!meta) throw new Error(`Ref ${ref} missing from Master BOM (${edition})`);
      usedLibIds.add(meta.libId);
    }
  }
  const libSymbolsBlock = [...usedLibIds].map(buildLibSymbolSexpr).join('\n');

  const graphicsOut: string[] = [];
  const symbolsOut: string[] = [];
  const wiresOut: string[] = [];
  const labelsOut: string[] = [];
  const noConnectsOut: string[] = [];

  // Sheet header banner text
  graphicsOut.push(
    `  (text "${esc(sheet.sheetName)} - ${esc(sheet.subtitle)}" (exclude_from_sim no) (at 17.78 15.24 0) (effects (font (size 2.0 2.0) bold) (justify left top)) (uuid "${nextUuid()}"))`
  );

  // Layout groups cleanly vertically across the A3 sheet (420 x 297 mm, usable X: 17.78..401.32, Y: 22.86..266.7)
  let curBandY = 22.86;
  const bandX = 17.78;
  const bandW = 383.54;

  const projName = getProjectName(edition);

  for (const group of sheet.groups) {
    const hasJ1 = group.refs.includes('J1');
    const hasJ6Large = group.refs.includes('J6');
    const hasIc = group.refs.some((r) => r.startsWith('U'));

    // Compute clean grid positions inside this group band
    const placements: { ref: string; x: number; y: number }[] = [];
    let bandH = 66.04;

    if (hasJ1) {
      // Special clean layout for Sheet 06 Stage A: J1 tall 40-pin header on left + H1..H4 stacked cleanly on right
      bandH = 71.12;
      placements.push({ ref: 'J1', x: snap(bandX + 55.88), y: snap(curBandY + 40.64) });
      const others = group.refs.filter((r) => r !== 'J1');
      others.forEach((ref, i) => {
        const col = i % 2;
        const row = Math.floor(i / 2);
        placements.push({
          ref,
          x: snap(bandX + 165.1 + col * 60.96),
          y: snap(curBandY + 25.4 + row * 22.86),
        });
      });
    } else if (hasJ6Large) {
      // Special clean layout for Sheet 01 Stage A: J6 on left + passives/D29 TVS in clean 5-col grid on right
      const others = group.refs.filter((r) => r !== 'J6');
      const cols = others.length > 12 ? 5 : 4;
      const rows = Math.ceil(others.length / cols);
      bandH = snap(Math.max(58.42, 17.78 + rows * 17.78 + 5.08));
      placements.push({ ref: 'J6', x: snap(bandX + 43.18), y: snap(curBandY + bandH * 0.54) });
      const colStep = cols === 5 ? 55.88 : 66.04;
      others.forEach((ref, i) => {
        const col = i % cols;
        const row = Math.floor(i / cols);
        placements.push({
          ref,
          x: snap(bandX + 114.3 + col * colStep),
          y: snap(curBandY + 19.05 + row * 17.78),
        });
      });
    } else {
      // Clean A3-fitting component grid (up to 8 cols for dense All-Pt1000 mux bank)
      const cols =
        group.refs.length <= 4
          ? group.refs.length
          : group.refs.length <= 10
            ? 5
            : group.refs.length <= 16
              ? 8
              : 8;
      const cellW = snap(bandW / Math.max(cols, 1));
      const rowStep = hasIc ? 27.94 : group.refs.length > 16 ? 16.51 : 17.78;
      const rows = Math.ceil(group.refs.length / cols);
      bandH = snap(15.24 + rows * rowStep + 3.81);

      group.refs.forEach((ref, idx) => {
        const col = idx % cols;
        const row = Math.floor(idx / cols);
        const cx = snap(bandX + col * cellW + cellW * 0.5);
        const cy = snap(curBandY + 17.78 + row * rowStep + (ref.startsWith('U') ? 3.81 : 0));
        placements.push({ ref, x: cx, y: cy });
      });
    }

    // Group box + title + note
    const boxY2 = snap(curBandY + bandH);
    graphicsOut.push(
      `  (rectangle (start ${bandX} ${curBandY}) (end ${snap(bandX + bandW)} ${boxY2}) (stroke (width 0.254) (type dash)) (fill (type none)) (uuid "${nextUuid()}"))`,
      `  (text "${esc(group.title)}" (exclude_from_sim no) (at ${snap(bandX + 2.54)} ${snap(curBandY + 2.54)} 0) (effects (font (size 1.6 1.6) bold) (justify left top)) (uuid "${nextUuid()}"))`,
      `  (text "${esc(group.note)}" (exclude_from_sim no) (at ${snap(bandX + 2.54)} ${snap(curBandY + 6.35)} 0) (effects (font (size 1.15 1.15)) (justify left top)) (uuid "${nextUuid()}"))`
    );

    // Emit placed symbol instances + exact pin wires + net labels / no-connects
    for (const pl of placements) {
      const meta = compMap.get(pl.ref)!;
      const symUuid = nextUuid();
      const pins = getSymbolPins(meta.libId);
      const pinUuids = pins.map((p) => `    (pin "${p.pin}" (uuid "${nextUuid()}"))`).join('\n');

      const refYOffset =
        meta.libId === 'CoSTOS:Conn_Pi_2x20'
          ? -29.21
          : meta.libId === 'CoSTOS:Conn_02x08_Pt1000' || meta.libId === 'CoSTOS:Conn_01x08_Sensor'
            ? -13.97
            : meta.libId === 'CoSTOS:LM393DR'
              ? -13.97
              : -5.08;
      const valYOffset =
        meta.libId === 'CoSTOS:Conn_Pi_2x20'
          ? 29.21
          : meta.libId === 'CoSTOS:Conn_02x08_Pt1000' || meta.libId === 'CoSTOS:Conn_01x08_Sensor'
            ? 13.97
            : meta.libId === 'CoSTOS:LM393DR'
              ? 13.97
              : 5.08;

      symbolsOut.push(`  (symbol
    (lib_id "${meta.libId}")
    (at ${pl.x} ${pl.y} 0)
    (unit 1)
    (exclude_from_sim ${meta.isDnp ? 'yes' : 'no'})
    (in_bom ${meta.isDnp ? 'no' : 'yes'})
    (on_board yes)
    (dnp ${meta.isDnp ? 'yes' : 'no'})
    (fields_autoplaced yes)
    (uuid "${symUuid}")
    (property "Reference" "${pl.ref}" (at ${pl.x} ${snap(pl.y + refYOffset)} 0) (effects (font (size 1.27 1.27) bold)))
    (property "Value" "${esc(meta.line.value)}" (at ${pl.x} ${snap(pl.y + valYOffset)} 0) (effects (font (size 1.15 1.15))))
    (property "Footprint" "${esc(meta.line.footprint)}" (at ${pl.x} ${pl.y} 0) (effects (font (size 1.27 1.27)) (hide yes)))
    (property "Datasheet" "~" (at ${pl.x} ${pl.y} 0) (effects (font (size 1.27 1.27)) (hide yes)))
    (property "LCSC" "${esc(meta.line.lcsc)}" (at ${pl.x} ${pl.y} 0) (effects (font (size 1.0 1.0)) (hide yes)))
    (property "JLCPCB_Class" "${meta.isDnp ? 'DNP' : esc(meta.line.bomClass)}" (at ${pl.x} ${pl.y} 0) (effects (font (size 1.0 1.0)) (hide yes)))
${pinUuids}
    (instances
      (project "${projName}"
        (path "/${ROOT_SCH_UUID}/${sheet.uuid}"
          (reference "${pl.ref}")
          (unit 1)
        )
      )
    )
  )`);

      // Connect every single pin on exact KiCad sheet coordinates (sheetX = sx + px, sheetY = sy - py)!
      for (const p of pins) {
        const pinX = +(pl.x + p.px).toFixed(2);
        const pinY = +(pl.y - p.py).toFixed(2);
        const netName = pinNetMap.get(`${pl.ref}:${p.pin}`);

        if (!netName) {
          noConnectsOut.push(`  (no_connect (at ${pinX} ${pinY}) (uuid "${nextUuid()}"))`);
          continue;
        }

        const endX = +(pinX + p.stubDx).toFixed(2);
        const endY = +(pinY + p.stubDy).toFixed(2);

        wiresOut.push(
          `  (wire (pts (xy ${pinX} ${pinY}) (xy ${endX} ${endY})) (stroke (width 0) (type default)) (uuid "${nextUuid()}"))`
        );

        const isGlobal = globalNets.has(netName);
        const fontSize =
          meta.libId === 'CoSTOS:Conn_Pi_2x20' ||
          meta.libId === 'CoSTOS:Conn_02x08_Pt1000' ||
          meta.libId === 'CoSTOS:Conn_01x08_Sensor'
            ? 0.95
            : 1.1;
        if (isGlobal) {
          labelsOut.push(
            `  (global_label "${esc(netName)}" (shape bidirectional) (at ${endX} ${endY} ${p.labelAngle}) (fields_autoplaced yes) (effects (font (size ${fontSize} ${fontSize})) (justify ${p.justify})) (uuid "${nextUuid()}"))`
          );
        } else {
          labelsOut.push(
            `  (label "${esc(netName)}" (at ${endX} ${endY} ${p.labelAngle}) (fields_autoplaced yes) (effects (font (size ${fontSize} ${fontSize})) (justify ${p.justify})) (uuid "${nextUuid()}"))`
          );
        }
      }
    }

    curBandY = snap(boxY2 + 5.08);
  }

  const subStats = getMasterBomStats(edition);
  const subReelSummary = `${subStats.basicLines} Basic + ${subStats.preferredLines} Pref + ${subStats.extendedLines} Ext reels, EUR ${(subStats.extendedLines * 2.8).toFixed(2)} Ext fees`;
  const subsheetFileUuid = `c0570500-00f${sheet.id[1]}-4000-8000-000000000001`;
  return `(kicad_sch
  (version 20250114)
  (generator "eeschema")
  (generator_version "10.0")
  (uuid "${subsheetFileUuid}")
  (paper "A3")
  (title_block
    (title "${esc(sheet.sheetName)}")
    (date "${dateStr}")
    (rev "Rev B/D/E")
    (company "CoSTOS Solar Thermal Controller (github.com/isarrider/CoSTOS)")
    (comment 1 "${esc(sheet.subtitle)}")
    (comment 2 "Live-Audited JLCPCB BOM (${subReelSummary}) | KiCad Hierarchical Sheet ${sheet.pageNumber} of 7")
  )
  (lib_symbols
${libSymbolsBlock}
  )
${graphicsOut.join('\n')}
${wiresOut.join('\n')}
${labelsOut.join('\n')}
${noConnectsOut.join('\n')}
${symbolsOut.join('\n')}
  (sheet_instances
    (path "/${ROOT_SCH_UUID}/${sheet.uuid}"
      (page "${sheet.pageNumber}")
    )
  )
  (embedded_fonts no)
)
`;
}

/** Generate the Root Hierarchical KiCad 10 Schematic linking all 6 sub-sheets */
export function generateKicadRootSchematic(edition: HatEdition = 'onewire'): string {
  const dateStr = new Date().toISOString().slice(0, 10);
  const nextUuid = makeUuidFactory(0x000c);
  const subsheets = getKicadSubsheets(edition);
  const projName = getProjectName(edition);
  const stats = getMasterBomStats(edition);
  const totalParts = stats.smdPartCount + stats.thtPartCount;
  const netCount = getVerifiedBoardNets(edition).length;
  const isAllPt = edition === 'all_pt1000';

  const sheetBlocks = subsheets.map((s) => {
    const partCount = s.groups.reduce((acc, g) => acc + g.refs.length, 0);
    return `  (sheet
    (at ${s.rootBox.x} ${s.rootBox.y})
    (size ${s.rootBox.w} ${s.rootBox.h})
    (fields_autoplaced yes)
    (stroke (width 0.254) (type solid))
    (fill (color 248 250 252 1.0))
    (uuid "${s.uuid}")
    (property "Sheetname" "${esc(s.sheetName)}" (at ${s.rootBox.x} ${+(s.rootBox.y - 2.0).toFixed(2)} 0) (effects (font (size 1.6 1.6) bold) (justify left bottom)))
    (property "Sheetfile" "${s.filename}" (at ${s.rootBox.x} ${+(s.rootBox.y + s.rootBox.h + 2.0).toFixed(2)} 0) (effects (font (size 1.27 1.27)) (justify left top)))
    (instances
      (project "${projName}"
        (path "/${ROOT_SCH_UUID}"
          (page "${s.pageNumber}")
        )
      )
    )
  )
  (text "${esc(s.subtitle)}" (exclude_from_sim no) (at ${+(s.rootBox.x + 3.81).toFixed(2)} ${+(s.rootBox.y + 6.35).toFixed(2)} 0) (effects (font (size 1.15 1.15)) (justify left top)) (uuid "${nextUuid()}"))
  (text "Populated parts on sheet: ${partCount} (Double-click box in KiCad 10 to open circuit)" (exclude_from_sim no) (at ${+(s.rootBox.x + 3.81).toFixed(2)} ${+(s.rootBox.y + 15.24).toFixed(2)} 0) (effects (font (size 1.15 1.15) bold) (justify left top)) (uuid "${nextUuid()}"))`;
  }).join('\n');

  const keyNets = isAllPt
    ? ['+5V_HAT', '+5V_REL', '+V_DRV', '+3V3', '+3V3_ANA', 'GND', 'AGND', 'PT1_V_DIV', 'PT_SEL1..8', 'WD_OK', 'DUTY_IN', 'PWM1', 'REL1_OUT', 'FB1', 'RB1']
    : ['+5V_HAT', '+5V_REL', '+V_DRV', '+V_DRV_WD', '+3V3', '+3V3_ANA', 'GND', 'AGND', 'WD_OK', 'DUTY_IN', 'PWM1', 'REL1_OUT', 'FB1', 'RB1', '1W_A_PI', '1W_B_PI'];

  const editionTitle = isAllPt
    ? 'CoSTOS All-Pt1000 HAT (8x Switched-Mux, DG350D 2x8P Fixed Screw, Zero 1-Wire)'
    : 'CoSTOS 1-Wire HAT (Rev B/D/E — DG350 8P Fixed Screw)';
  const dnpSummary = isAllPt
    ? 'D101A/B..D108A/B (D29 16x SOD-323 PESD24V) | J4 (2P THT Terminal Only — REL1 SMD Populated) | J3 PUMP2 | J5 REL2 | U_ID CAT24C32 EEPROM'
    : 'D101A/B (D29 2x SOD-323 PESD24V) | J4 (2P THT Terminal Only — REL1 SMD Populated) | J3 PUMP2 | J5 REL2 | U_ID CAT24C32 EEPROM | U10 DS2482-800';

  const railSummary =
    `  (text "${editionTitle} - Root Hierarchical Schematic (6 Per-Circuit Sub-Sheets | ${totalParts} Parts | ${netCount} Nets)" (exclude_from_sim no) (at 25.4 16.51 0) (effects (font (size 2.1 2.1) bold) (justify left top)) (uuid "${nextUuid()}"))\n` +
    `  (text "Shared Inter-Sheet Global Rails & Signals: ${keyNets.join(' | ')}" (exclude_from_sim no) (at 25.4 231.14 0) (effects (font (size 1.35 1.35)) (justify left top)) (uuid "${nextUuid()}"))\n` +
    `  (text "DNP (Unpopulated PCB Footprints Only): ${dnpSummary}" (exclude_from_sim no) (at 25.4 238.76 0) (effects (font (size 1.35 1.35)) (justify left top)) (uuid "${nextUuid()}"))\n` +
    `  (text "Workflow: Open ${projName}.kicad_pro in KiCad 10 -> double-click any sheet -> press F8 in PCB Editor to sync all ${totalParts} footprints into ${projName}.kicad_pcb." (exclude_from_sim no) (at 25.4 246.38 0) (effects (font (size 1.35 1.35) bold) (justify left top)) (uuid "${nextUuid()}"))`;

  return `(kicad_sch
  (version 20250114)
  (generator "eeschema")
  (generator_version "10.0")
  (uuid "${ROOT_SCH_UUID}")
  (paper "A3")
  (title_block
    (title "${editionTitle} - Root Hierarchical Schematic")
    (date "${dateStr}")
    (rev "Rev B/D/E")
    (company "CoSTOS Solar Thermal Controller (github.com/isarrider/CoSTOS)")
    (comment 1 "6 separate wired circuit sheets (${totalParts} populated parts, ${netCount} nets) - Official TI LM393 ngspice-39 verified")
    (comment 2 "Live-Audited JLCPCB BOM (${stats.basicLines} Basic + ${stats.preferredLines} Pref + ${stats.extendedLines} Ext reels, EUR ${(stats.extendedLines * 2.8).toFixed(2)} Ext fees) | DNP: ${dnpSummary.replace(/ \| /g, ', ')}")
  )
  (lib_symbols)
${railSummary}
${sheetBlocks}
  (sheet_instances
    (path "/"
      (page "1")
    )
  )
  (embedded_fonts no)
)
`;
}

/** Generate valid KiCad 10 Project File with JLCPCB 2-layer rules */
export function generateKicadProjectFile(edition: HatEdition = 'onewire'): string {
  const projName = getProjectName(edition);
  const subsheets = getKicadSubsheets(edition);
  const stats = getMasterBomStats(edition);
  const totalParts = stats.smdPartCount + stats.thtPartCount;
  const isAllPt = edition === 'all_pt1000';

  const pro = {
    board: {
      design_settings: {
        defaults: {
          board_outline_line_width: 0.15,
          copper_line_width: 0.25,
          copper_text_size_h: 1.5,
          copper_text_size_v: 1.5,
          copper_text_thickness: 0.3,
          silk_line_width: 0.15,
          silk_text_size_h: 1.0,
          silk_text_size_v: 1.0,
          silk_text_thickness: 0.15,
        },
        rules: {
          min_clearance: 0.15,
          min_copper_edge_clearance: 0.25,
          min_hole_clearance: 0.2,
          min_hole_to_hole: 0.25,
          min_silk_clearance: 0.15,
          min_through_hole_diameter: 0.3,
          min_track_width: 0.15,
          min_via_annular_width: 0.1,
          min_via_diameter: 0.45,
          solder_mask_clearance: 0.05,
        },
      },
      layer_presets: [],
    },
    meta: {
      filename: `${projName}.kicad_pro`,
      version: 1,
    },
    net_settings: {
      classes: [
        {
          bus_width: 12,
          clearance: 0.15,
          diff_pair_gap: 0.2,
          diff_pair_via_gap: 0.2,
          diff_pair_width: 0.2,
          name: 'Default',
          pcb_color: 'rgba(0, 0, 0, 0.000)',
          schematic_color: 'rgba(0, 0, 0, 0.000)',
          track_width: 0.2,
          via_diameter: 0.5,
          via_drill: 0.3,
        },
        {
          bus_width: 12,
          clearance: 0.15,
          diff_pair_gap: 0.2,
          diff_pair_via_gap: 0.2,
          diff_pair_width: 0.2,
          name: 'Power',
          pcb_color: 'rgba(220, 38, 38, 0.850)',
          schematic_color: 'rgba(220, 38, 38, 0.850)',
          track_width: 0.5,
          via_diameter: 0.5,
          via_drill: 0.3,
        },
      ],
      netclass_patterns: [
        { netclass: 'Power', pattern: '+5V*' },
        { netclass: 'Power', pattern: '+3V3*' },
        { netclass: 'Power', pattern: '+V_DRV*' },
        { netclass: 'Power', pattern: 'GND' },
        { netclass: 'Power', pattern: 'AGND' },
      ],
    },
    schematic: {
      drawing: {
        default_line_thickness: 6.0,
        default_text_size: 50.0,
        pin_symbol_size: 25.0,
      },
      legacy_lib_dir: '',
      legacy_lib_list: [],
      meta: {
        version: 1,
      },
    },
    sheets: [
      [ROOT_SCH_UUID, 'Root'],
      ...subsheets.map((s) => [s.uuid, s.sheetName]),
    ],
    text_variables: {
      BOARD_REV: isAllPt
        ? 'Rev B/D/E All-Pt1000 (8x Mux, DG350D 2x8P Fixed Screw)'
        : 'Rev B/D/E 1-Wire (DG350 8P Fixed Screw)',
      PARTS_COUNT: `${totalParts} (${stats.smdPartCount} SMD / ${stats.uniqueSmdReels} Reels + ${stats.thtPartCount} THT)`,
      DNP_LIST: isAllPt
        ? 'D101A/B..D108A/B (D29 16x SOD-323 PESD24V), J4 THT Terminal Only (REL1 SMD Pop.), J3 PUMP2, J5 REL2, U_ID EEPROM'
        : 'D101A/B (D29 2x SOD-323 PESD24V), J4 THT Terminal Only (REL1 SMD Pop.), J3 PUMP2, J5 REL2, U_ID EEPROM, U10 DS2482',
    },
  };
  return JSON.stringify(pro, null, 2) + '\n';
}

/** Generate bundle README.txt */
export function generateBundleReadme(edition: HatEdition = 'onewire'): string {
  const dateStr = new Date().toISOString().slice(0, 10);
  const projName = getProjectName(edition);
  const stats = getMasterBomStats(edition);
  const totalParts = stats.smdPartCount + stats.thtPartCount;
  const netCount = getVerifiedBoardNets(edition).length;
  const isAllPt = edition === 'all_pt1000';
  const sheet04Line = isAllPt
    ? `   - 04_Pt1000_Mux_Bank.kicad_sch       Sheet 5: 7x D28 Isolated Pt1000 Legs Ch 2-8 (Q1B-H + Q1BS-HS + 14x D29 DNP TVS, zero new reels)`
    : `   - 04_OneWire_Buses.kicad_sch         Sheet 5: 5V 2N7002 1-Wire Buses A & B (21 parts -> J6:3-8)`;
  const doc04Line = isAllPt ? '' : `   - 04_OneWire_Buses_Report.pdf\n`;

  return `===============================================================================
${isAllPt ? 'CoSTOS All-Pt1000 HAT (8x D28-Isolated Mux, DG350D 2x8P, D29 DNP TVS, D32 RoHS + D33 WD-Switched +V_DRV_WD)' : 'CoSTOS 1-Wire HAT — Rev B/D/E (D32 RoHS + D33 WD-Switched +V_DRV_WD, DG350 8P)'} Complete Engineering Bundle
Generated: ${dateStr} | Target EDA: KiCad 6/7/8/9/10 | SPICE: ngspice 39-44+
===============================================================================

FOLDER STRUCTURE
----------------
1. kicad/   — Complete KiCad Hierarchical Project (${totalParts} populated parts + ${isAllPt ? '17' : '3'} DNP footprints, ${netCount} nets)
   - ${projName}.kicad_pro               <-- OPEN THIS FILE IN KICAD (6, 7, 8, 9, or 10)!
   - ${projName}.kicad_sch               Root sheet linking all 6 circuit sheets
   - 01_Pt1000_Collector.kicad_sch       Sheet 2: Pt1000 Rev D 0.1% Single-Reel Core${isAllPt ? ' + D28 Q1S' : ''} + D29 DNP TVS D101A/B + J6 ${isAllPt ? 'DG350D 2x8P' : 'DG350 8P'}
   - 02_Pump_Supply.kicad_sch            Sheet 3: Pump Supply Rev E Option 2 CMOS + D33 +V_DRV_WD switch Q25/Q26/R62/R63 (19 parts)
   - 03_Hardware_Watchdog.kicad_sch      Sheet 4: Dual-Schmitt Watchdog Rev B + Q12 +5V_REL switch (R49/R50 = 470k C17709, 6.20 s REL / 7.27 s WD_OK)
${sheet04Line}
   - 05_Output_Stage.kicad_sch           Sheet 6: Class-B PWM (+V_DRV_WD), FB1/RB1 (R31=10k) & Populated REL1 SMD (J4 THT opt.)
   - 06_Power_Entry.kicad_sch            Sheet 7: 40-Pin Pi Header + D18 Direct +5V_HAT + NT1 + FID1-3 (16 parts)
   - ${projName}.kicad_pcb               FULLY PLACED, 2-LAYER ROUTED & PRE-FILLED 65x56 mm HAT
                                         Contains real KiCad-computed (filled_polygon ...) blocks for BOTH
                                         Priority-2 AGND and Priority-1 GND B.Cu copper zones — NOT just "press B"!
   - ${projName}_KiCad_DRC_Report.rpt    Verbatim real KiCad 6.0.11 pcbnew WriteDRCReport proof:
                                         0 unconnected items, 0 DRC violations, 0 footprint errors!
   - ${projName}.net                     Complete S-expression netlist (${totalParts} populated + ${isAllPt ? '17' : '3'} DNP footprints, ${netCount} nets)

2. jlcpcb/  — 100% Live-Audited JLCPCB PCBA Manufacturing Files (ZERO Placeholders, Only 1 Ext Reel = EUR 2.80, 100% RoHS!)
   - ${projName}_JLCPCB_BOM.csv          Populated LCSC parts (${stats.smdPartCount} SMD in ${stats.uniqueSmdReels} reels + 4 THT connectors — D29 TVS footprints strictly excluded!):
                                         ${stats.basicLines} Basic + ${stats.preferredLines} Preferred (C17656) + ${stats.extendedLines} Extended (C110774) = EUR ${(stats.extendedLines * 2.8).toFixed(2)} Ext fee!
                                         Every line includes live-verified LCSC #, Manufacturer Part (MPN),
                                         Value, Tolerance, Package, JLCPCB Class, and RoHS ("yes" per line from LCSC),
                                         including C7955 (LM393DR2G Basic, "G" = Pb-free), C20917 (AO3400A Basic incl. D30 Q24${isAllPt ? ', 8x D28 Q1S..Q1HS,' : ''} & D33 Q26),
                                         C15127 (AO3401A Basic incl. D33 Q25), C105432 (S8550 Basic), C181103 (TL431 Basic),
                                         C46653 (1nF X7R Basic), C1710 (10nF X7R Basic), C17513 (D27 R101A-D + D33 R63 1k),
                                         C17709 (R49/R50 470k Basic RoHS),
                                         C110774 (D27+D30 6x 1.00k 0.1% 25ppm Ext: R102, R116A/B/C, R103A/B — ONLY Extended reel!),
                                         C49678 (100nF 50V ESD on EVERY Pt1000 wire: C106/C105${isAllPt ? '/C105B-H' : ''}), and C81598 (D8/D8B symmetric clamp).
   - ${projName}_Full_Master_BOM.csv     All ${totalParts} populated parts (SMD + THT) with RoHS column + DNP table (incl. D29 PESD24VL1BA footprints)

3. spice/   — Official Vendor TI LM393 ngspice-39 Verification Suites (0 Warnings)
   - ${projName}_Full_Sim.cir            Full-board transient + 7-pt Pt1000 sweep (-20..+250C/OPEN/SHORT)
                                         + D30 strict one-hot 3-point BIST sweep (1.00k / 1.50k / 2.00k)
                                         ${isAllPt ? '+ D28 Q1S..Q1HS gate-drive & unselected-channel GND-short isolation (0.000 uV)\n                                         ' : ''}+ Test 1b (D33): PWM 50% with WD_OK = 0 -> J2 PWM stays at 0 V (0.62 mV) & RB1 R31=10k clamps cleanly to 3.70 V
                                         + Populated REL1 SMD (67 mA coil, 123.2 mA short, 5.31 V flyback, 2.2 uV WD cutoff)
                                         + +3V3_ANA AC filter (-36.04 dB @ 100 kHz) using the official vendor
                                         Texas Instruments / MicroSim .SUBCKT LM393 macromodel (C7955).
                                         Run: ngspice -b ${projName}_Full_Sim.cir
   - ${projName}_Watchdog_RealTime.cir   REAL-TIME UNSCALED Hardware Watchdog verification (ZERO time scaling!):
                                         Exact BOM values (R301=4.7k, C16=100n, C17/C19=1u, C18=38u, R49||R50=235k [470k||470k])
                                         with official TI .SUBCKT LM393 & Basic S8550 Q15:
                                           Test 1 (34 s real time, 20 Hz HB -> halt @ 10 s):
                                             Q12 +5V_REL cutoff = 6.20 s (5.046 V -> 3.6 nV), PUMP1 WD_OK cutoff = 7.27 s (inside CoSTOS 3-20 s test window!)
                                           Test 2 (4 s real time, 1 kHz runaway loop):
                                             V(wd_cap) max = 0.701 V (< 1.54 V threshold -> +5V_REL & WD_OK stay tripped!)
                                         Run: ngspice -b ${projName}_Watchdog_RealTime.cir

4. docs/    — Complete PDF Engineering Report Pack (${isAllPt ? '6' : '7'} Reports)
   - 01_Pt1000_Collector_Report.pdf
   - 02_Pump_Supply_Report.pdf
   - 03_Hardware_Watchdog_Report.pdf
${doc04Line}   - 05_Output_Stage_Report.pdf
   - 06_Power_Entry_Report.pdf
   - 07_Full_HAT_Costs_BOM_Report.pdf

FABRICATION & ASSEMBLY NOTES (DECISION D32 — RoHS / LEAD-FREE)
--------------------------------------------------------------
- Surface Finish: Select Lead-Free HASL ("HASL(with lead-free)") or ENIG.
  Do NOT use JLCPCB's default HASL, which is leaded (SnPb).
- Assembly Process: Select Lead-Free (RoHS) PCBA assembly (lead-free solder paste & wave).
- BOM Compliance: 100% of populated components are RoHS / Pb-free (verified on LCSC,
  e.g. LM393DR2G "G" suffix = Pb-free). Both BOM CSVs include a "RoHS" column ("yes" per line).

DECISION D33 & WATCHDOG TIMEOUT UPDATE (${isAllPt ? 'ALL-PT1000 EDITION' : '1-WIRE REV B'})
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
  * Re-verified in unscaled real-time ngspice-39 (${projName}_Watchdog_RealTime.cir):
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
  pull-down R115. Gate REF_MID_SEL = ${isAllPt ? 'GPIO 11 (J1 Pin 23, Pull-DOWN — note: All-Pt1000 uses GPIO 9/10/11 for PT_SEL8/PT_SEL7/REF_MID_SEL, so SPI0 is NOT free on this edition; I2C1 stays free)' : 'GPIO 16 (J1 Pin 36, Pull-DOWN — SPI0 & I2C1 stay free!)'};
  strict one-hot selection across sensor / 1.00k / 1.50k / 2.00k. All four returns (Q1${isAllPt ? '/Q1B-H' : ''}, Q2, Q24, Q3)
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
- ${isAllPt ? 'D101A/B..D108A/B (D29 16x SOD-323 PESD24VL1BA), J4 (2-pin 3.5 mm THT connector only — REL1 SMD driver IS populated), J3 (PUMP2), J5 (REL2), U_ID (CAT24C32 EEPROM)' : 'D101A/B (D29 2x SOD-323 PESD24VL1BA), J4 (2-pin 3.5 mm THT connector only — REL1 SMD driver IS populated), J3 (PUMP2), J5 (REL2), U_ID (CAT24C32 EEPROM), U10 (DS2482-800)'}
`;
}

/** Build the complete ZIP archive containing ALL KiCad files, pre-filled PCB, DRC report, CSVs, SPICE decks, and PDFs */
export async function buildCompleteBundleZip(
  opts: CostCalcOptions,
  edition: HatEdition = 'onewire'
): Promise<Blob> {
  const zip = new JSZip();
  const projName = getProjectName(edition);
  const subsheets = getKicadSubsheets(edition);
  const isAllPt = edition === 'all_pt1000';
  const root = zip.folder(`${projName}_KiCad_Complete_Bundle`)!;

  // 1. README
  root.file('README.txt', generateBundleReadme(edition));

  // 2. Complete KiCad Hierarchical Project + Pre-Filled PCB + Real KiCad DRC Report
  const kicad = root.folder('kicad')!;
  kicad.file(`${projName}.kicad_pro`, generateKicadProjectFile(edition));
  kicad.file(`${projName}.kicad_sch`, generateKicadRootSchematic(edition));
  for (const sheet of subsheets) {
    kicad.file(sheet.filename, generateKicadSubsheet(sheet.id, edition));
  }
  kicad.file(`${projName}.kicad_pcb`, generateKicadPcbStarter(edition));
  kicad.file(`${projName}_KiCad_DRC_Report.rpt`, getVerifiedKicadDrcReport(edition));
  kicad.file(`${projName}.net`, generateKicadNetlist(edition));

  // 3. JLCPCB & Master BOM CSVs
  const jlcpcb = root.folder('jlcpcb')!;
  jlcpcb.file(`${projName}_JLCPCB_BOM.csv`, generateJlcpcbBomCsv(edition));
  jlcpcb.file(`${projName}_Full_Master_BOM.csv`, generateFullMasterBomCsv(edition));

  // 4. Runnable ngspice Decks (Full Board + Real-Time Unscaled Watchdog)
  const spice = root.folder('spice')!;
  spice.file(`${projName}_Full_Sim.cir`, generateNgspiceDeck(edition));
  spice.file(`${projName}_Watchdog_RealTime.cir`, generateWatchdogRealTimeSpiceDeck(edition));

  // 5. PDF Engineering Reports (binary ArrayBuffers)
  const docs = root.folder('docs')!;
  const subBatch: 2 | 5 = opts.batchSize === 2 ? 2 : 5;

  const pdfJobs: { name: string; build: () => ReturnType<typeof buildFullHatCostsPdfDoc> }[] = [
    {
      name: '01_Pt1000_Collector_Report.pdf',
      build: () => buildCostosPdfDoc('pwm_dac_lm393', DEFAULT_PT1000_PARAMS, subBatch),
    },
    {
      name: '02_Pump_Supply_Report.pdf',
      build: () => buildPumpSupplyPdfDoc('lm393_schottky_doubler', DEFAULT_PUMP_PARAMS, subBatch, true),
    },
    {
      name: '03_Hardware_Watchdog_Report.pdf',
      build: () => buildWatchdogPdfDoc('u3b_schmitt_wd', DEFAULT_WATCHDOG_PARAMS, subBatch, true),
    },
    ...(isAllPt
      ? []
      : [
          {
            name: '04_OneWire_Buses_Report.pdf',
            build: () => buildOneWirePdfDoc('gemini_rev_b_2n7002', DEFAULT_ONEWIRE_PARAMS, subBatch),
          },
        ]),
    {
      name: '05_Output_Stage_Report.pdf',
      build: () => buildOutputStagePdfDoc('gemini_rev_b_pushpull', DEFAULT_OUTPUT_PARAMS, subBatch, true),
    },
    {
      name: '06_Power_Entry_Report.pdf',
      build: () => buildPowerEntryPdfDoc('gemini_rev_b_efuse', DEFAULT_POWER_PARAMS, subBatch),
    },
    {
      name: '07_Full_HAT_Costs_BOM_Report.pdf',
      build: () => buildFullHatCostsPdfDoc(opts, edition),
    },
  ];

  for (const job of pdfJobs) {
    const pdfDoc = job.build();
    const arrayBuf = pdfDoc.output('arraybuffer');
    docs.file(job.name, arrayBuf);
  }

  return zip.generateAsync({ type: 'blob', compression: 'DEFLATE', compressionOptions: { level: 6 } });
}

/** Triggers a browser download for a Blob (e.g. ZIP bundle) */
export function triggerBlobDownload(filename: string, blob: Blob): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
  URL.revokeObjectURL(url);
}
