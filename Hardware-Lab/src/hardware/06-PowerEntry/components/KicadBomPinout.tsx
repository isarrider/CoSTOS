export interface PowerKicadBomRow {
  refDes: string;
  qty: number;
  value: string;
  footprint: string;
  lcscPart: string;
  jlcpcbClass: 'Basic' | 'Extended';
  purpose: string;
}

export interface PiHeaderPinRow {
  headerPin: string;
  gpio: string;
  netName: string;
  subsystem: string;
  revStatus: string;
}

export const POWER_REV_B_BOM: PowerKicadBomRow[] = [
  { refDes: 'C2A, C2B', qty: 2, value: '22 µF 16V X5R', footprint: '1206', lcscPart: 'C12891', jlcpcbClass: 'Basic', purpose: 'Solid MLCC +5V_HAT bulk bank (>25 yr @ 60 °C; direct from Pi Pins 2/4 per D18)' },
  { refDes: 'C601, C602, C603', qty: 3, value: '100 nF 50V X7R', footprint: '0805', lcscPart: 'C49678', jlcpcbClass: 'Basic', purpose: 'HF bypass on +5V_HAT, +3V3 digital & +3V3_ANA' },
  { refDes: 'D9', qty: 1, value: 'TL431 (3.67V Shunt)', footprint: 'SOT-23', lcscPart: 'C181103', jlcpcbClass: 'Basic', purpose: 'Tier 2 Basic precision shunt (shared w/ 1-Wire D31/D32); clamps Pi-OFF +24V back-feed on +3V3 <= 3.68 V' },
  { refDes: 'R605, R606', qty: 2, value: '4.7 kΩ + 10 kΩ 1%', footprint: '0805', lcscPart: 'C17673 / C17414', jlcpcbClass: 'Basic', purpose: 'Sets D9 TL431 clamp knee to 2.495 × (1 + 4.7k/10k) = 3.67 V (reuses existing Basic reels, €0.00 fee)' },
  { refDes: 'R602', qty: 1, value: '10 Ω 1%', footprint: '0805', lcscPart: 'C17415', jlcpcbClass: 'Basic', purpose: '+3V3 -> +3V3_ANA RC filter series R (f_c = 1.6 kHz; shared reel w/ REL1 R501A/B)' },
  { refDes: 'C604', qty: 1, value: '10 µF 16V X5R', footprint: '0805', lcscPart: 'C15850', jlcpcbClass: 'Basic', purpose: '+3V3_ANA filter bulk cap (-36.04 dB @ 100 kHz buck)' },
  { refDes: 'R1, D2', qty: 2, value: '2.2 kΩ + Green LED', footprint: '0805', lcscPart: 'C17520 / C2297', jlcpcbClass: 'Basic', purpose: '+5V_HAT healthy PWR indicator (1.3 mA)' },
];

/** Complete Master 40-Pin Raspberry Pi Header Map (Block 3) reconciling Rev A vs. Rev B/D/E */
export const MASTER_40PIN_HEADER: PiHeaderPinRow[] = [
  { headerPin: 'Pins 2, 4', gpio: 'PWR', netName: '+5V_HAT (Direct D18)', subsystem: '06. Pi Power Entry', revStatus: 'Matched to D18: Direct Pi +5V -> +5V_HAT (5.045 V, 44 µF MLCC; eFuse dropped)' },
  { headerPin: 'Pins 1, 17', gpio: 'PWR', netName: '+3V3 -> +3V3_ANA', subsystem: '06. Pi Power Entry', revStatus: 'Rev B Basic TL431 3.67V shunt (C181103) + 10Ω/10µF analog filter (-36.04 dB @ 100 kHz)' },
  { headerPin: 'Pins 6,9,14,20,25,30,34,39', gpio: 'GND', netName: 'GND / AGND Star', subsystem: '06. Pi Power Entry', revStatus: 'Kelvin AGND return on Pin 9/14 via NT1 net-tie for Pt1000' },
  { headerPin: 'Pins 15,13,32,33,36/23', gpio: 'GPIO 22,27,12,13,16/11', netName: 'DUTY_IN / PT_SEL / REF', subsystem: '01. Pt1000 Collector', revStatus: 'Rev D LM393DR2G 72 Hz converter (boot-safe PD; SPI0 free on 1-Wire only)' },
  { headerPin: 'Pins 3,5 / 19-24', gpio: 'I2C1 / SPI0', netName: 'SDA,SCL / SPI0', subsystem: 'Expansion / Spares', revStatus: 'I2C1 free on both editions; SPI0 free on 1-Wire only (All-Pt1000 uses GPIO 9/10/11)' },
  { headerPin: 'Pins 7, 11', gpio: 'GPIO 4, 17', netName: '1W_A, 1W_B', subsystem: '04. 1-Wire Buses', revStatus: '100% Rev A pin-compatible (Rev B 5V 2N7002 + Basic TL431 5.36 V)' },
  { headerPin: 'Pin 18 / Pin 38', gpio: 'GPIO 24 / 20', netName: 'HEARTBEAT / WD_RB', subsystem: '03. Hardware Watchdog', revStatus: '100% Rev A pin-compatible (U4 LM393DR2G 16.11s REL / 18.42s PWM)' },
  { headerPin: 'Pin 12 / 16 / 31', gpio: 'GPIO 18 / 23 / 6', netName: 'PWM1 / FB1 / RB1', subsystem: '05. Pump Out & Relays', revStatus: '100% Rev A pin-compatible (Rev B Push-Pull 7.649 V + Clamps, 100% Basic)' },
  { headerPin: 'Pin 22 / Pin 29', gpio: 'GPIO 25 / 5', netName: 'REL1 (SMD Pop.) / REL2 (n.f.)', subsystem: '05. Pump Out & Relays', revStatus: 'Matched to D25: REL1 SMD populated (123.2 mA active limit, J4 THT opt.)' },
  { headerPin: 'Pins 27, 28', gpio: 'GPIO 0, 1', netName: 'ID_SD, ID_SC (n.f.)', subsystem: '06. HAT ID EEPROM', revStatus: 'D6: Unfitted footprint on PCB (fit if auto-DT wanted)' },
];

export function PowerKicadBomPinout() {
  const totalParts = POWER_REV_B_BOM.reduce((s, r) => s + r.qty, 0);

  return (
    <div className="space-y-4">
      {/* Block 1 KiCad BOM */}
      <div className="bg-white border border-slate-200 rounded-lg overflow-hidden">
        <div className="px-4 py-3 border-b border-slate-200 bg-slate-50/70 flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 className="text-sm font-semibold text-slate-900">
              Block 1 KiCad BOM — Rev B (D18 Direct +5V_HAT + +3V3_ANA Pi-Filter)
            </h3>
            <p className="text-xs text-slate-500">
              Audited JLCPCB Basic SMD library · {totalParts} total SMD parts ({POWER_REV_B_BOM.length} lines; 100% Basic, €0.00 Extended fees! Tier 2 swapped D9 to Basic TL431 C181103 = 3.67 V) · ~€0.18/board
            </p>
          </div>
          <span className="text-[11px] font-mono font-semibold text-emerald-800 bg-emerald-50 border border-emerald-200 px-2 py-0.5 rounded">
            D18 MATCHED · 0 EXT REELS
          </span>
        </div>

        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs border-collapse">
            <thead>
              <tr className="bg-slate-900 text-white font-mono text-[11px]">
                <th className="px-3 py-2">RefDes</th>
                <th className="px-2 py-2 text-center">Qty</th>
                <th className="px-3 py-2">Value / Part</th>
                <th className="px-2 py-2">Pkg</th>
                <th className="px-2 py-2">LCSC</th>
                <th className="px-2 py-2">Class</th>
                <th className="px-3 py-2">Engineering Purpose</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-200 font-mono text-[11px]">
              {POWER_REV_B_BOM.map((r) => (
                <tr key={r.refDes} className="hover:bg-slate-50">
                  <td className="px-3 py-1.5 font-bold text-slate-900">{r.refDes}</td>
                  <td className="px-2 py-1.5 text-center text-slate-700">{r.qty}</td>
                  <td className="px-3 py-1.5 text-slate-800">{r.value}</td>
                  <td className="px-2 py-1.5 text-slate-600">{r.footprint}</td>
                  <td className="px-2 py-1.5 text-slate-600">{r.lcscPart}</td>
                  <td className="px-2 py-1.5">
                    <span className="px-1.5 py-0.5 rounded bg-emerald-50 text-emerald-800 border border-emerald-200 text-[10px] font-semibold">
                      {r.jlcpcbClass}
                    </span>
                  </td>
                  <td className="px-3 py-1.5 font-sans text-slate-700">{r.purpose}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>

      {/* Block 3 Master 40-Pin Pi Header & Conflict Audit */}
      <div className="bg-white border border-slate-200 rounded-lg overflow-hidden">
        <div className="px-4 py-3 border-b border-slate-200 bg-slate-50/70">
          <h3 className="text-sm font-semibold text-slate-900">
            Block 3 — Master 40-Pin Raspberry Pi 4 / Pi 5 Header Map &amp; Conflict Audit
          </h3>
          <p className="text-xs text-slate-500">
            Zero GPIO conflicts across all 6 subsystems · 100% compatible with CoSTOS GPIO map (with SPI0 freed by Pt1000 Rev D I²C ADS1115)
          </p>
        </div>

        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs border-collapse">
            <thead>
              <tr className="bg-slate-900 text-white font-mono text-[11px]">
                <th className="px-3 py-2">Header Pin(s)</th>
                <th className="px-3 py-2">BCM GPIO</th>
                <th className="px-3 py-2">HAT Net</th>
                <th className="px-3 py-2">Subsystem</th>
                <th className="px-3 py-2">Rev B / D / E Audit Status</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-200 font-mono text-[11px]">
              {MASTER_40PIN_HEADER.map((p) => (
                <tr key={p.netName} className="hover:bg-slate-50">
                  <td className="px-3 py-1.5 font-bold text-slate-900">{p.headerPin}</td>
                  <td className="px-3 py-1.5 text-slate-700">{p.gpio}</td>
                  <td className="px-3 py-1.5 font-semibold text-blue-800">{p.netName}</td>
                  <td className="px-3 py-1.5 font-sans text-slate-700">{p.subsystem}</td>
                  <td className="px-3 py-1.5 font-sans text-slate-700">{p.revStatus}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
