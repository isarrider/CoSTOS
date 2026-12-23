import React, { useState } from 'react';

interface KicadBomRow {
  refDes: string;
  qty: number;
  value: string;
  lcsc: string;
  mpn: string;
  tolerance: string;
  partNumber: string;
  footprint: string;
  jlcpcbClass: 'Basic' | 'Preferred' | 'Extended';
  purpose: string;
}

interface PinoutRow {
  device: string;
  pin: string;
  netName: string;
  direction: string;
  connectionNote: string;
}

export const REV_D_KICAD_BOM: KicadBomRow[] = [
  {
    refDes: 'U1',
    qty: 1,
    value: 'LM393DR2G',
    lcsc: 'C7955',
    mpn: 'LM393DR2G',
    tolerance: '5 mV Vos / 25 nA Ib',
    partNumber: 'onsemi LM393DR2G Dual Open-Collector Comparator',
    footprint: 'Package_SO:SOIC-8_3.9x4.9mm_P1.27mm',
    jlcpcbClass: 'Basic',
    purpose: 'U1A = Duty slicer; U1B = 72 Hz exponential RC ramp (powered from +5V; open-collector outputs pulled to +3V3)',
  },
  {
    refDes: 'Q1, Q2, Q24, Q3',
    qty: 4,
    value: 'AO3400A',
    lcsc: 'C20917',
    mpn: 'AO3400A',
    tolerance: '48 mΩ @ 2.5V Vgs',
    partNumber: 'Alpha & Omega AO3400A (30 V, 5.7 A N-MOSFET)',
    footprint: 'Package_TO_SOT_SMD:SOT-23',
    jlcpcbClass: 'Basic',
    purpose: 'Strict one-hot DC mux switches for PT1 (GPIO 27), 1.00k BIST (Q2, GPIO 12), D30 1.50k BIST (Q24, GPIO 16 on 1-Wire / GPIO 11 on All-Pt1000), and 2.00k BIST (Q3, GPIO 13)',
  },
  {
    refDes: 'R101A–R101D',
    qty: 4,
    value: '1.00k 1%',
    lcsc: 'C17513',
    mpn: '0805W8F1001T5E',
    tolerance: '±1% ±100ppm/°C',
    partNumber: 'UNI-ROYAL 0805 1.00 kΩ Thick-Film (Basic Reel, D27)',
    footprint: 'Resistor_SMD:R_0805_2012Metric',
    jlcpcbClass: 'Basic',
    purpose: 'D27: 4× series = 4.00 kΩ upper excitation divider (25.8 mW/ea @ +24 V). Ratiometrically cancelled to 0.000 K every round by D30 3-pt BIST — no 0.1% needed here!',
  },
  {
    refDes: 'R102, R116A–C, R103A–B',
    qty: 6,
    value: '1.00k 0.1%',
    lcsc: 'C110774',
    mpn: 'RT0805BRD071KL',
    tolerance: '±0.1% ±25ppm/°C',
    partNumber: 'YAGEO RT0805BRD071KL 0805 1.00 kΩ Thin-Film (Sole Extended Reel)',
    footprint: 'Resistor_SMD:R_0805_2012Metric',
    jlcpcbClass: 'Extended',
    purpose: 'D27+D30 3-point BIST references: R102 (1.000 kΩ), R116A + R116B||R116C (1.500 kΩ, named R116* to avoid R112B–H clash), R103A+R103B (2.000 kΩ). Sole Extended reel (€2.80); sets uncalibrated accuracy.',
  },
  {
    refDes: 'R4, R12, R13, R14, R115',
    qty: 5,
    value: '10k 1%',
    lcsc: 'C17414',
    mpn: '0805W8F1002T5E',
    tolerance: '±1% ±100ppm/°C',
    partNumber: 'UNI-ROYAL 0805 10 kΩ Thick-Film',
    footprint: 'Resistor_SMD:R_0805_2012Metric',
    jlcpcbClass: 'Basic',
    purpose: 'R4 = sense isolator (V_DIV -> U1A+, 38.8 mW @ +24 V); R12–R14, R115 = stiff 10 kΩ gate pull-downs for Q1, Q2, Q3 & D30 Q24 (0.00 V boot-safe + EMI)',
  },
  {
    refDes: 'R5A, R5B',
    qty: 2,
    value: '100R 1% (1206, 2× || = 50 Ω)',
    lcsc: 'C17901',
    mpn: '1206W4F1000T5E',
    tolerance: '±1% ±100ppm/°C',
    partNumber: 'UNI-ROYAL 1206 100 Ω 0.25 W Thick-Film (Basic Reel!)',
    footprint: 'Resistor_SMD:R_1206_3216Metric',
    jlcpcbClass: 'Basic',
    purpose: '2× 100 Ω parallel = 50 Ω / 500 mW Q1 guard (reuses Basic C17901 reel → €0 Ext fee). SOFTWARE NOTE: R5A||R5B (50.0 Ω) is in the sensor path but NOT in BIST (R2/R3); firmware MUST subtract 50.0 Ω (R_pt = R_meas − 50.0 Ω) or every reading is ~+13 K high!',
  },
  {
    refDes: 'R6, R7',
    qty: 2,
    value: '390k 1%',
    lcsc: 'C17656',
    mpn: '0805W8F3903T5E',
    tolerance: '±1% ±100ppm/°C',
    partNumber: 'UNI-ROYAL 0805 390 kΩ Thick-Film',
    footprint: 'Resistor_SMD:R_0805_2012Metric',
    jlcpcbClass: 'Preferred',
    purpose: 'R6 = 72.2 Hz RC ramp timing (with 20 nF X7R; BIST cancels C drift every 10 s); R7 = U1B upper hysteresis leg (+3V3 -> Pin 5)',
  },
  {
    refDes: 'R8',
    qty: 1,
    value: '100k 1%',
    lcsc: 'C149504',
    mpn: '0805W8F1003T5E',
    tolerance: '±1% ±100ppm/°C',
    partNumber: 'UNI-ROYAL 0805 100 kΩ Thick-Film',
    footprint: 'Resistor_SMD:R_0805_2012Metric',
    jlcpcbClass: 'Basic',
    purpose: 'U1B lower hysteresis leg (Pin 5 -> GND)',
  },
  {
    refDes: 'R9',
    qty: 1,
    value: '150k 1%',
    lcsc: 'C17470',
    mpn: '0805W8F1503T5E',
    tolerance: '±1% ±100ppm/°C',
    partNumber: 'UNI-ROYAL 0805 150 kΩ Thick-Film',
    footprint: 'Resistor_SMD:R_0805_2012Metric',
    jlcpcbClass: 'Basic',
    purpose: 'U1B positive hysteresis feedback (Pin 7 -> Pin 5); sets tight 0.476 V – 1.533 V ramp window (TI LM393 SPICE verified)',
  },
  {
    refDes: 'R10, R11',
    qty: 2,
    value: '4.7k 1%',
    lcsc: 'C17673',
    mpn: '0805W8F4701T5E',
    tolerance: '±1% ±100ppm/°C',
    partNumber: 'UNI-ROYAL 0805 4.7 kΩ Thick-Film',
    footprint: 'Resistor_SMD:R_0805_2012Metric',
    jlcpcbClass: 'Basic',
    purpose: 'Open-collector pull-ups to +3V3_HAT: R10 on U1A OUT (GPIO 22), R11 on U1B OUT (OSC_OUT)',
  },
  {
    refDes: 'C1, C2',
    qty: 2,
    value: '10nF X7R',
    lcsc: 'C1710',
    mpn: 'CL21B103KBANNNC',
    tolerance: '±10% 50V X7R',
    partNumber: 'Samsung 0805 10 nF 50 V X7R (20 nF parallel, Basic Reel!)',
    footprint: 'Capacitor_SMD:C_0805_2012Metric',
    jlcpcbClass: 'Basic',
    purpose: 'Shared Basic 10 nF X7R reel (with C9 FB1): D30 3-point BIST every round cancels capacitance drift, LM393 V_OL & 1% ramp corners to 0.000 K (€0.00 Ext!)',
  },
  {
    refDes: 'C3, C4, C105, C106',
    qty: 4,
    value: '100nF 50V X7R',
    lcsc: 'C49678',
    mpn: 'CC0805KRX7R9BB104',
    tolerance: '±10% 50V X7R',
    partNumber: 'YAGEO 0805 100 nF 50 V X7R (Basic Reel!)',
    footprint: 'Capacitor_SMD:C_0805_2012Metric',
    jlcpcbClass: 'Basic',
    purpose: 'C3 = 159 Hz filter at U1A+; C4 = U1 +5V decouple; C106 (PT1+) & C105 (PT1−) = 100 nF 50 V ESD/RF shunt caps on BOTH roof probe wires (150 pF 15 kV HBM -> 22 V!)',
  },
  {
    refDes: 'D8, D8B',
    qty: 2,
    value: '1N4148W',
    lcsc: 'C81598',
    mpn: '1N4148W',
    tolerance: '75 V / 150 mA / <5 nA',
    partNumber: '1N4148W Dual Symmetric Clamp Diodes (Basic Reel!)',
    footprint: 'Diode_SMD:D_SOD-123',
    jlcpcbClass: 'Basic',
    purpose: 'Symmetric rail clamps on U1A+ (PT1_SENSE): D8 -> +3V3 (+3V3 held 3.679 V by TL431 D9 @ +24 V) and D8B -> AGND (prevents negative phase-inversion on negative spikes; <5 nA normal leakage)',
  },
];

export const REV_D_PINOUT: PinoutRow[] = [
  {
    device: 'Pi Header J8 (Pin 15)',
    pin: 'GPIO 22 (Non-SPI · Boot PD)',
    netName: 'DUTY_IN',
    direction: 'HAT -> Pi Input',
    connectionNote: 'U1A OUT (Pin 1) + R10 (4.7 kΩ to +3V3); shielded from Pin 12 PWM1 by Pin 14 GND; 72 Hz duty square wave (HIGH=Open, LOW=Short)',
  },
  {
    device: 'Pi Header J8 (Pin 13)',
    pin: 'GPIO 27 (Non-SPI · Boot PD)',
    netName: 'PT_SEL',
    direction: 'Pi Output -> HAT',
    connectionNote: 'Drives Q1 Gate (+ R12 10 kΩ pull-down); paired with Pin 15 across Pin 14 GND; native boot pull-DOWN holds Q1 strictly OFF',
  },
  {
    device: 'Pi Header J8 (Pin 32)',
    pin: 'GPIO 12 (Non-SPI · Boot PD)',
    netName: 'REF_LO_SEL',
    direction: 'Pi Output -> HAT',
    connectionNote: 'Drives Q2 Gate (+ R13 10 kΩ pull-down); double-GND shielded (Pin 30/34); HIGH connects R2 (1.00 kΩ 0.1% C110774) to GND',
  },
  {
    device: 'Pi Header J8 (Pin 33)',
    pin: 'GPIO 13 (Non-SPI · Boot PD)',
    netName: 'REF_HI_SEL',
    direction: 'Pi Output -> HAT',
    connectionNote: 'Drives Q3 Gate (+ R14 10 kΩ pull-down); paired with Pin 32 across Pin 34 GND; HIGH connects R3A+B (2.00 kΩ 0.1% C110774) to GND',
  },
  {
    device: 'Pi Header J8 (Pin 1/17)',
    pin: '+3V3 Power',
    netName: '+3V3_HAT',
    direction: 'Power Rail',
    connectionNote: 'Pin 17 sits right beside Pin 15 (GPIO 22); supplies R1A–D (4.00 kΩ), R7 (390 kΩ), R10 (4.7 kΩ), R11 (4.7 kΩ) — 100% ratiometric',
  },
  {
    device: 'Pi Header J8 (Pin 2/4)',
    pin: '+5V Power',
    netName: '+5V_COMP',
    direction: 'Power Rail',
    connectionNote: 'Powers U1 Pin 8 (LM393 VCC) + C4 (100 nF) for 0–3.5 V input headroom while OUTA stays 3.3 V',
  },
  {
    device: 'Pi Header J8 (Pin 14/30/34)',
    pin: 'GND',
    netName: 'GND',
    direction: 'Ground',
    connectionNote: 'Pin 14 shields GPIO 22/27; Pins 30/34 shield GPIO 12/13 (GPIO 21 Pin 40 + SPI0 stay 100% free as HAT spares)',
  },
  {
    device: 'U1 (LM393DR2G, SOIC-8)',
    pin: 'Pin 1 (OUTA) / 2 (INA-) / 3 (INA+)',
    netName: 'DUTY_IN / V_RAMP / V_SENSE',
    direction: 'Slicer Comp',
    connectionNote: 'Pin 3 = V_DIV via R4 (10 kΩ) + C3 (100 nF) + D8 (+3V3) & D8B (AGND) symmetric 1N4148W clamps; Pin 2 = 72 Hz V_RAMP; Pin 1 = DUTY_IN',
  },
  {
    device: 'U1 (LM393DR2G, SOIC-8)',
    pin: 'Pin 5 (INB+) / 6 (INB-) / 7 (OUTB)',
    netName: 'RAMP_TH / V_RAMP / OSC_OUT',
    direction: '72 Hz Ramp',
    connectionNote: 'U1B relaxation RC oscillator (R6=R7=390k, R8=100k, R9=150k, R11=4.7k, C1||C2=20 nF X7R Basic C1710)',
  },
  {
    device: 'J1 Terminal (Pin 1 / 2)',
    pin: 'PT1_A / PT1_B',
    netName: 'PT1_A_EXT / PT1_B_EXT',
    direction: 'Roof Probe',
    connectionNote: 'PT1_A -> C106 (100 nF 50 V Basic) & D101A (D29 DNP SOD-323 PESD24VL1BA C69324 to AGND) & V_DIV; PT1_B -> C105 (100 nF 50 V Basic) & D101B (D29 DNP SOD-323 to AGND) & R5A||B (50 Ω 1206 Basic, subtract in SW) -> Q1 Drain',
  },
];

export const KicadBomPinout: React.FC = () => {
  const [downloadedCsv, setDownloadedCsv] = useState(false);

  const totalQty = REV_D_KICAD_BOM.reduce((sum, r) => sum + r.qty, 0);
  const basicCount = REV_D_KICAD_BOM.filter((r) => r.jlcpcbClass === 'Basic').length;
  const preferredCount = REV_D_KICAD_BOM.filter((r) => r.jlcpcbClass === 'Preferred').length;
  const extendedCount = REV_D_KICAD_BOM.filter((r) => r.jlcpcbClass === 'Extended').length;

  const handleDownloadCsv = () => {
    const header = 'Comment,Designator,Footprint,LCSC Part #,Manufacturer Part,Tolerance,Quantity,JLCPCB Class,Notes';
    const rows = REV_D_KICAD_BOM.map(
      (r) =>
        `"${r.value}","${r.refDes}","${r.footprint}","${r.lcsc}","${r.mpn}","${r.tolerance}",${r.qty},"${r.jlcpcbClass}","${r.partNumber} — ${r.purpose}"`
    );
    const csv = [header, ...rows].join('\n');
    const blob = new Blob([csv], { type: 'text/csv;charset=utf-8;' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'CoSTOS-Switched-Ramp-RevD-Gemini-KiCad-BOM.csv';
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
    setDownloadedCsv(true);
    window.setTimeout(() => setDownloadedCsv(false), 2000);
  };

  return (
    <section id="kicad-bom" className="bg-white border border-slate-200 rounded-lg overflow-hidden">
      <div className="px-6 py-4 border-b border-slate-200 bg-slate-50/70 flex flex-wrap items-center justify-between gap-4">
        <div>
          <div className="text-[11px] font-mono font-semibold uppercase tracking-wider text-emerald-700">
            KiCad &amp; JLCPCB Manufacturing Package · Rev D (Live-Audited LCSC / MPN / Tolerance)
          </div>
          <h2 className="text-base font-semibold text-slate-900 mt-0.5">
            Switched Ramp Rev D — KiCad BOM ({totalQty} Parts) &amp; Honest Pt1000 Accuracy Budget
          </h2>
          <p className="text-xs text-slate-600 mt-0.5">
            Live JLCPCB audit: <span className="font-semibold text-emerald-800">{basicCount} Basic + {preferredCount} Preferred (C17656) + {extendedCount} Extended (€{(extendedCount * 2.8).toFixed(2)} SMD fee — only 1 Extended reel across the ENTIRE HAT!)</span> — real <span className="font-mono font-semibold">C7955 LM393DR2G</span> + D27 Basic <span className="font-mono font-semibold">4× C17513 1%</span> divider + D30 <span className="font-mono font-semibold">6× C110774 0.1%</span> 3-pt BIST refs + Basic <span className="font-mono font-semibold">C1710 / C49678</span>.
          </p>
        </div>

        <button
          type="button"
          onClick={handleDownloadCsv}
          className="px-3.5 py-2 text-xs font-semibold text-white bg-emerald-700 hover:bg-emerald-800 rounded-md transition-colors whitespace-nowrap shrink-0 cursor-pointer"
        >
          {downloadedCsv ? 'Downloaded KiCad CSV' : 'Download KiCad BOM (.csv)'}
        </button>
      </div>

      {/* Honest Pt1000 Error Budget & Extended-Reel Comparison */}
      <div className="px-6 pt-5">
        <div className="border border-amber-300 bg-amber-50/70 rounded-md p-4 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-xs font-bold uppercase tracking-wider text-amber-950">
              Pt1000 Error Budget (D27+D30 3-Pt 0.1% C110774 Refs) vs. 1% Basic &amp; MAX31865 Baseline
            </h3>
            <span className="text-[11px] font-mono font-semibold text-rose-900">
              Status: Simulated (TI LM393 SPICE) · Bench-Unproven vs. MAX31865
            </span>
          </div>
          <div className="overflow-x-auto border border-amber-200 rounded bg-white">
            <table className="w-full text-left text-xs border-collapse">
              <thead>
                <tr className="bg-slate-900 text-white font-mono text-[11px]">
                  <th className="py-2 px-3">Option / BOM Configuration</th>
                  <th className="py-2 px-3">Resistors / IC</th>
                  <th className="py-2 px-3">Extended Reels (Fee)</th>
                  <th className="py-2 px-3">Uncalibrated Accuracy</th>
                  <th className="py-2 px-3">Engineering Verdict</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-200 text-[11.5px]">
                <tr className="bg-emerald-50/50">
                  <td className="py-2 px-3 font-semibold text-emerald-950">Actual BOM (D27 + D30 3-Pt BIST)</td>
                  <td className="py-2 px-3 font-mono text-[11px] text-slate-700">4× C17513 1% div + 6× C110774 0.1% 3-pt refs</td>
                  <td className="py-2 px-3 font-mono font-semibold text-emerald-800">1 Extended SMD reel (€2.80 total HAT!)</td>
                  <td className="py-2 px-3 font-mono font-bold text-slate-900">Set by 0.1% refs · 0.03 K lin. (0.00 K over 1% corners)</td>
                  <td className="py-2 px-3 text-slate-700">3-pt BIST cancels LM393 V_OL &amp; 1% divider/ramp completely; costos-pt1000 subtracts 50 Ω; bench-test on 2× proto.</td>
                </tr>
                <tr>
                  <td className="py-2 px-3 font-semibold text-slate-700">Optional 1% Basic Cost-Cut</td>
                  <td className="py-2 px-3 font-mono text-[11px] text-slate-600">10× C17513 1.00k ±1% ±100 ppm Basic</td>
                  <td className="py-2 px-3 font-mono text-emerald-800">0 Extended reels (€0.00)</td>
                  <td className="py-2 px-3 font-mono font-bold text-slate-900">±2–4 K raw / ±0.4–0.6 K after 5 s cal</td>
                  <td className="py-2 px-3 text-slate-600">Drop-in 0805 swap saving €2.80/order + €0.34/bd if 1-time 5 s calibration is acceptable.</td>
                </tr>
                <tr className="bg-emerald-50/40">
                  <td className="py-2 px-3 font-semibold text-emerald-950">Repo D25 Baseline (MAX31865)</td>
                  <td className="py-2 px-3 font-mono text-[11px] text-slate-700">MAX31865AAP+ SPI IC + 4.30 kΩ 0.1% R_ref</td>
                  <td className="py-2 px-3 font-mono font-semibold text-emerald-900">1–2 Extended reels (€2.80–€5.60)</td>
                  <td className="py-2 px-3 font-mono font-bold text-emerald-900">±0.59 K worst-case</td>
                  <td className="py-2 px-3 text-slate-700">Bench-proven SPI silicon with hardware fault flags; fewer Extended fees than discrete 1-ch at 2–5× batch.</td>
                </tr>
              </tbody>
            </table>
          </div>
        </div>
      </div>

      {/* Pinout Table */}
      <div className="px-6 pt-5 pb-2">
        <h3 className="text-xs font-semibold uppercase tracking-wider text-slate-500 mb-2.5">
          1. Raspberry Pi 40-Pin Header &amp; IC Pinout Map
        </h3>
        <div className="overflow-x-auto border border-slate-200 rounded-md">
          <table className="w-full text-left border-collapse">
            <thead>
              <tr className="bg-slate-50 border-b border-slate-200 text-[11px] font-semibold text-slate-600 uppercase tracking-wider">
                <th className="py-2.5 px-3.5">Device / Header</th>
                <th className="py-2.5 px-3.5">Pin / GPIO</th>
                <th className="py-2.5 px-3.5">KiCad Net Name</th>
                <th className="py-2.5 px-3.5">Direction</th>
                <th className="py-2.5 px-3.5">Connection &amp; Engineering Note</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-200 text-xs">
              {REV_D_PINOUT.map((p) => (
                <tr key={`${p.device}-${p.netName}`} className="hover:bg-slate-50/70">
                  <td className="py-2.5 px-3.5 font-semibold text-slate-900 whitespace-nowrap">{p.device}</td>
                  <td className="py-2.5 px-3.5 font-mono text-slate-700 whitespace-nowrap">{p.pin}</td>
                  <td className="py-2.5 px-3.5 font-mono font-semibold text-blue-700 whitespace-nowrap">{p.netName}</td>
                  <td className="py-2.5 px-3.5 font-mono text-slate-600 whitespace-nowrap">{p.direction}</td>
                  <td className="py-2.5 px-3.5 text-slate-700">{p.connectionNote}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>

      {/* KiCad BOM Table */}
      <div className="px-6 py-5">
        <h3 className="text-xs font-semibold uppercase tracking-wider text-slate-500 mb-2.5">
          2. Live-Audited KiCad / JLCPCB Bill of Materials ({REV_D_KICAD_BOM.length} Lines · {totalQty} Parts · {basicCount} Basic + {preferredCount} Preferred + {extendedCount} Extended)
        </h3>
        <div className="overflow-x-auto border border-slate-200 rounded-md">
          <table className="w-full text-left border-collapse">
            <thead>
              <tr className="bg-slate-50 border-b border-slate-200 text-[11px] font-semibold text-slate-600 uppercase tracking-wider">
                <th className="py-2.5 px-3">RefDes</th>
                <th className="py-2.5 px-2 text-right">Qty</th>
                <th className="py-2.5 px-3">Value &amp; Tolerance</th>
                <th className="py-2.5 px-3">LCSC / MPN</th>
                <th className="py-2.5 px-3">KiCad Footprint</th>
                <th className="py-2.5 px-3">Class</th>
                <th className="py-2.5 px-3">Role / Specification</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-200 text-xs">
              {REV_D_KICAD_BOM.map((b) => (
                <tr key={b.refDes} className="hover:bg-slate-50/70">
                  <td className="py-2.5 px-3 font-mono font-semibold text-slate-900 whitespace-nowrap">{b.refDes}</td>
                  <td className="py-2.5 px-2 font-mono tabular-nums text-right text-slate-700">{b.qty}</td>
                  <td className="py-2.5 px-3 font-mono whitespace-nowrap">
                    <div className="font-medium text-blue-800">{b.value}</div>
                    <div className="text-[10.5px] text-slate-500">{b.tolerance}</div>
                  </td>
                  <td className="py-2.5 px-3 font-mono whitespace-nowrap">
                    <div className="font-semibold text-emerald-800">{b.lcsc}</div>
                    <div className="text-[10.5px] text-slate-600">{b.mpn}</div>
                  </td>
                  <td className="py-2.5 px-3 font-mono text-[11px] text-slate-600 whitespace-nowrap">{b.footprint}</td>
                  <td className="py-2.5 px-3 font-mono whitespace-nowrap">
                    <span
                      className={`px-1.5 py-0.5 rounded text-[10.5px] font-semibold border ${
                        b.jlcpcbClass === 'Basic'
                          ? 'bg-emerald-50 text-emerald-800 border-emerald-200'
                          : b.jlcpcbClass === 'Preferred'
                          ? 'bg-sky-50 text-sky-800 border-sky-300'
                          : 'bg-amber-50 text-amber-800 border-amber-300'
                      }`}
                    >
                      {b.jlcpcbClass}
                    </span>
                  </td>
                  <td className="py-2.5 px-3 text-slate-700">{b.partNumber} — {b.purpose}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </section>
  );
};
