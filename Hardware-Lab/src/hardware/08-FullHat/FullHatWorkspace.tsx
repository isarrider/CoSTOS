import { useMemo, useState } from 'react';
import {
  AlertTriangle,
  Archive,
  Check,
  Copy,
  Cpu,
  Download,
  FileCode2,
  FileDown,
  FileSpreadsheet,
  Layers,
  Loader2,
  Minus,
  Plus,
  ShoppingCart,
} from 'lucide-react';
import {
  CostCalcOptions,
  HatEdition,
  MAX_BATCH_SIZE,
  MIN_BATCH_SIZE,
  SplitAssemblyMode,
  computeBarePcbsOrdered,
  computeFullHatCosts,
  computeSplitOrderCosts,
  getDnpList,
  getInterBlockNets,
  getMasterBom,
  getMasterBomStats,
} from './data/masterBom';
import {
  generateFullMasterBomCsv,
  generateJlcpcbBomCsv,
  generateKicadNetlist,
  generateKicadPcbStarter,
  generateNgspiceDeck,
  generateWatchdogRealTimeSpiceDeck,
  getVerifiedBoardNets,
  getVerifiedKicadDrcReport,
  triggerTextFileDownload,
} from './utils/kicadAndSpiceExports';
import {
  buildCompleteBundleZip,
  generateKicadProjectFile,
  generateKicadRootSchematic,
  generateKicadSubsheet,
  getKicadSubsheets,
  getProjectName,
  triggerBlobDownload,
} from './utils/kicadProjectGenerator';
import { exportFullHatCostsPdfReport } from './utils/exportPdfReport';
import { KICAD_FILLED_ZONES_AND_DRC } from './data/kicadFilledZonesAndDrc';
import { computeSplitArchitectureComparison } from '../11-DiscreteVsIC/data/architectureCompareData';

export interface FullHatWorkspaceProps {
  edition?: HatEdition;
  onEditionChange?: (next: HatEdition) => void;
}

type ExportTab =
  | 'kicad_pro'
  | 'kicad_root'
  | 'sch_01'
  | 'sch_02'
  | 'sch_03'
  | 'sch_04'
  | 'sch_05'
  | 'sch_06'
  | 'kicad_pcb'
  | 'kicad_drc'
  | 'kicad_net'
  | 'ngspice'
  | 'ngspice_wd'
  | 'csv'
  | 'master_csv';

const BATCH_PRESETS = [2, 5, 10, 25, 50, 100, 250, 500, 1000] as const;
const VOLUME_TABLE_MILESTONES = [2, 5, 10, 25, 50, 100, 500, 1000] as const;
const SLIDER_LOG_MAX = 1000;

function clampBatchQty(val: number): number {
  if (!Number.isFinite(val)) return MIN_BATCH_SIZE;
  return Math.max(MIN_BATCH_SIZE, Math.min(MAX_BATCH_SIZE, Math.round(val)));
}

function qtyToLogSlider(qty: number): number {
  const clamped = clampBatchQty(qty);
  return Math.round(
    (Math.log(clamped / MIN_BATCH_SIZE) / Math.log(MAX_BATCH_SIZE / MIN_BATCH_SIZE)) * SLIDER_LOG_MAX
  );
}

function logSliderToQty(pos: number): number {
  const ratio = Math.max(0, Math.min(1, pos / SLIDER_LOG_MAX));
  const raw = MIN_BATCH_SIZE * Math.pow(MAX_BATCH_SIZE / MIN_BATCH_SIZE, ratio);
  if (raw <= 25) return Math.max(MIN_BATCH_SIZE, Math.round(raw));
  if (raw <= 100) return Math.round(raw / 5) * 5;
  if (raw <= 500) return Math.round(raw / 10) * 10;
  return Math.min(MAX_BATCH_SIZE, Math.round(raw / 25) * 25);
}

function splitQtyToLogSlider(qty: number): number {
  if (qty <= 0) return 0;
  return Math.max(1, qtyToLogSlider(qty));
}

function logSliderToSplitQty(pos: number): number {
  if (pos <= 0) return 0;
  return logSliderToQty(pos);
}

function fmtEur(val: number): string {
  return val.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}

export function FullHatWorkspace({ edition: controlledEdition, onEditionChange }: FullHatWorkspaceProps = {}) {
  const [localEdition, setLocalEdition] = useState<HatEdition>('onewire');
  const edition = controlledEdition ?? localEdition;
  const setEdition = (next: HatEdition) => {
    setLocalEdition(next);
    onEditionChange?.(next);
  };
  const isAllPt = edition === 'all_pt1000';

  const [opts, setOpts] = useState<CostCalcOptions>({
    batchSize: 5,
    includeVat19: true,
    includeShipping: true,
    includeThtHardware: true,
    includeJlcpcbThtSoldering: true,
    conservative01PctFee: false,
  });
  const [syncSplitToBatch, setSyncSplitToBatch] = useState<boolean>(true);
  const [splitOneWireQty, setSplitOneWireQty] = useState<number>(5);
  const [splitAllPtQty, setSplitAllPtQty] = useState<number>(5);
  const [splitAssemblyMode, setSplitAssemblyMode] = useState<SplitAssemblyMode>('jlcpcb_zero_solder');
  const [subFilter, setSubFilter] = useState<string>('ALL');
  const [exportTab, setExportTab] = useState<ExportTab>('kicad_root');
  const [copied, setCopied] = useState(false);
  const [zipBusy, setZipBusy] = useState(false);

  const handleBatchSizeChange = (nextRaw: number) => {
    const next = clampBatchQty(nextRaw);
    setOpts((o) => ({ ...o, batchSize: next }));
    if (syncSplitToBatch) {
      setSplitOneWireQty(next);
      setSplitAllPtQty(next);
    }
  };

  const stepSplitQty = (current: number, delta: -1 | 1): number => {
    const step = current >= 500 ? 25 : current >= 100 ? 10 : current >= 25 ? 5 : 1;
    if (delta === 1) {
      if (current === 0) return 2; // JLCPCB SMT minimum is 2 boards per active PCB design
      return Math.min(MAX_BATCH_SIZE, current + step);
    }
    if (current <= 2) return 0;
    return Math.max(2, current - step);
  };

  const masterBom = useMemo(() => getMasterBom(edition), [edition]);
  const dnpList = useMemo(() => getDnpList(edition), [edition]);
  const interNets = useMemo(() => getInterBlockNets(edition), [edition]);
  const stats = useMemo(() => getMasterBomStats(edition), [edition]);
  const netCount = useMemo(() => getVerifiedBoardNets(edition).length, [edition]);
  const drcSummary = KICAD_FILLED_ZONES_AND_DRC[edition].drcSummary;
  const totalParts = stats.smdPartCount + stats.thtPartCount;

  const costsOneWire = useMemo(() => computeFullHatCosts(opts, 'onewire'), [opts]);
  const costsAllPt = useMemo(() => computeFullHatCosts(opts, 'all_pt1000'), [opts]);
  const costs = isAllPt ? costsAllPt : costsOneWire;

  const volumeScaleRows = useMemo(
    () =>
      VOLUME_TABLE_MILESTONES.map((n) => ({
        n,
        oneWire: computeFullHatCosts({ ...opts, batchSize: n }, 'onewire').revBGemini,
        allPt: computeFullHatCosts({ ...opts, batchSize: n }, 'all_pt1000').revBGemini,
      })),
    [opts]
  );

  const splitBaseOpts = useMemo(
    () => ({
      includeVat19: opts.includeVat19,
      includeShipping: opts.includeShipping,
      includeThtHardware: opts.includeThtHardware,
      conservative01PctFee: opts.conservative01PctFee,
    }),
    [opts.includeVat19, opts.includeShipping, opts.includeThtHardware, opts.conservative01PctFee]
  );

  const combinedBothAtBatch = useMemo(
    () =>
      computeSplitOrderCosts(
        opts.batchSize,
        opts.batchSize,
        splitBaseOpts,
        opts.includeJlcpcbThtSoldering ? 'jlcpcb_zero_solder' : 'diy_tht'
      ),
    [opts.batchSize, splitBaseOpts, opts.includeJlcpcbThtSoldering]
  );

  const splitDiy = useMemo(
    () => computeSplitOrderCosts(splitOneWireQty, splitAllPtQty, splitBaseOpts, 'diy_tht'),
    [splitOneWireQty, splitAllPtQty, splitBaseOpts]
  );
  const splitZeroSolder = useMemo(
    () => computeSplitOrderCosts(splitOneWireQty, splitAllPtQty, splitBaseOpts, 'jlcpcb_zero_solder'),
    [splitOneWireQty, splitAllPtQty, splitBaseOpts]
  );
  const splitActive = splitAssemblyMode === 'jlcpcb_zero_solder' ? splitZeroSolder : splitDiy;
  const singleDesignRefQty = Math.max(2, Math.min(MAX_BATCH_SIZE, splitActive.totalAssembledHats || 5));
  const singleDesignAllPtZero = useMemo(
    () => computeSplitOrderCosts(0, singleDesignRefQty, splitBaseOpts, 'jlcpcb_zero_solder'),
    [singleDesignRefQty, splitBaseOpts]
  );
  const splitArchCompare = useMemo(
    () => computeSplitArchitectureComparison(splitOneWireQty, splitAllPtQty, splitAssemblyMode),
    [splitOneWireQty, splitAllPtQty, splitAssemblyMode]
  );

  const filteredBom = useMemo(() => {
    if (subFilter === 'ALL') return masterBom;
    if (subFilter === 'THT') return masterBom.filter((l) => l.bomClass === 'THT');
    return masterBom.filter((l) => l.subsystems.includes(subFilter));
  }, [subFilter, masterBom]);

  const exportPayloads = useMemo(() => {
    const projName = getProjectName(edition);
    const subsheets = getKicadSubsheets(edition);
    const subsheetMap = Object.fromEntries(
      subsheets.map((s) => [
        `sch_${s.id}`,
        {
          filename: s.filename,
          mime: 'text/plain;charset=utf-8',
          label: `${s.shortLabel} (.kicad_sch)`,
          content: generateKicadSubsheet(s.id, edition),
        },
      ])
    ) as Record<
      'sch_01' | 'sch_02' | 'sch_03' | 'sch_04' | 'sch_05' | 'sch_06',
      { filename: string; mime: string; label: string; content: string }
    >;

    return {
      kicad_pro: {
        filename: `${projName}.kicad_pro`,
        mime: 'application/json;charset=utf-8',
        label: 'Project (.kicad_pro)',
        content: generateKicadProjectFile(edition),
      },
      kicad_root: {
        filename: `${projName}.kicad_sch`,
        mime: 'text/plain;charset=utf-8',
        label: 'Root Sheet (.kicad_sch)',
        content: generateKicadRootSchematic(edition),
      },
      ...subsheetMap,
      kicad_pcb: {
        filename: `${projName}.kicad_pcb`,
        mime: 'text/plain;charset=utf-8',
        label: 'HAT Board (.kicad_pcb)',
        content: generateKicadPcbStarter(edition),
      },
      kicad_drc: {
        filename: `${projName}_KiCad_DRC_Report.rpt`,
        mime: 'text/plain;charset=utf-8',
        label: 'KiCad DRC (.rpt)',
        content: getVerifiedKicadDrcReport(edition),
      },
      kicad_net: {
        filename: `${projName}.net`,
        mime: 'text/plain;charset=utf-8',
        label: 'Netlist (.net)',
        content: generateKicadNetlist(edition),
      },
      ngspice: {
        filename: `${projName}_Full_Sim.cir`,
        mime: 'text/plain;charset=utf-8',
        label: 'Full SPICE (.cir)',
        content: generateNgspiceDeck(edition),
      },
      ngspice_wd: {
        filename: `${projName}_Watchdog_RealTime.cir`,
        mime: 'text/plain;charset=utf-8',
        label: 'Watchdog Real-Time (.cir)',
        content: generateWatchdogRealTimeSpiceDeck(edition),
      },
      csv: {
        filename: `${projName}_JLCPCB_BOM.csv`,
        mime: 'text/csv;charset=utf-8',
        label: 'JLCPCB BOM (.csv)',
        content: generateJlcpcbBomCsv(edition),
      },
      master_csv: {
        filename: `${projName}_Full_Master_BOM.csv`,
        mime: 'text/csv;charset=utf-8',
        label: 'Master BOM (.csv)',
        content: generateFullMasterBomCsv(edition),
      },
    };
  }, [edition]);

  const activeExport = exportPayloads[exportTab];

  const handleDownloadCompleteZip = async () => {
    if (zipBusy) return;
    setZipBusy(true);
    try {
      const blob = await buildCompleteBundleZip(opts, edition);
      const dateStr = new Date().toISOString().slice(0, 10);
      const projName = getProjectName(edition);
      triggerBlobDownload(`${projName}_KiCad10_Complete_Bundle_${dateStr}.zip`, blob);
    } finally {
      setZipBusy(false);
    }
  };

  const handleCopy = () => {
    navigator.clipboard?.writeText(activeExport.content);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1800);
  };

  const maxPerBoard = Math.max(costs.revAPreD25.perBoardEur, 1);

  return (
    <div className="space-y-5">
      {/* Executive Dark Header Strip (Tab 05 Design System) */}
      <div className="bg-slate-900 text-white rounded-lg p-5 flex flex-wrap items-center justify-between gap-4">
        <div>
          <div className="flex flex-wrap items-center gap-2 text-xs font-mono text-emerald-400 mb-1">
            <span>SUBSYSTEM 08 · FULL-HAT ROLL-UP (ALL 6 SUBSYSTEMS)</span>
            <span>·</span>
            <span className="tabular-nums">
              {stats.smdPartCount} SMD ({stats.basicLines} Basic + {stats.preferredLines} Pref + {stats.extendedLines} Ext) + {stats.thtPartCount} THT · €{costs.revBGemini.extendedFeesOrderEur.toFixed(2)} Ext
            </span>
          </div>
          <h2 className="text-lg font-bold tracking-tight">
            Full-HAT Costs, Master BOM, KiCad 10 &amp; ngspice —{' '}
            {isAllPt
              ? 'All-Pt1000 Edition (8× Mux · KF2EDGKRM 2×8P Socket)'
              : '1-Wire Edition (1× Pt1000 + 2× 1-Wire · DB125 8P Screw)'}
          </h2>
          <p className="text-xs text-slate-300 mt-1 max-w-3xl">
            {isAllPt
              ? `Reuses the Tab 01 Pt1000 RC-ramp engine (ONE C7955 LM393DR2G + 3× 0.1% thin-film Extended bridge — bench-unproven vs MAX31865) across 8 channels on J6 KF2EDGKRM-3.5-2*8P (${stats.uniqueSmdReels} SMD reels: ${stats.basicLines} Basic + ${stats.preferredLines} Preferred + ${stats.extendedLines} Extended = €${costs.revBGemini.extendedFeesOrderEur.toFixed(2)}). Pre-filled B.Cu zones & KiCad DRC 0/0/0 verified.`
              : `Consolidated JLCPCB Economic PCBA cost estimator with 100% live-audited LCSC/MPN/Tolerance/Class (${stats.uniqueSmdReels} SMD reels: ${stats.basicLines} Basic + ${stats.preferredLines} Preferred + ${stats.extendedLines} Extended = €${costs.revBGemini.extendedFeesOrderEur.toFixed(2)}), pre-filled B.Cu zones & KiCad DRC 0/0/0 report, official TI LM393 + real-time unscaled Watchdog SPICE, and Proposed Changes vs. D18/D25.`}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2 shrink-0">
          <button
            type="button"
            disabled={zipBusy}
            onClick={handleDownloadCompleteZip}
            className="inline-flex items-center gap-1.5 px-4 py-2 rounded-md bg-emerald-600 hover:bg-emerald-500 disabled:opacity-60 text-white text-xs font-semibold shadow-sm transition whitespace-nowrap cursor-pointer"
          >
            {zipBusy ? <Loader2 className="w-4 h-4 animate-spin" /> : <Archive className="w-4 h-4" />}
            {zipBusy ? 'Packing KiCad 10 + PDFs…' : `Download Bundle (.zip · ${isAllPt ? '22' : '23'} Files)`}
          </button>
          <button
            type="button"
            onClick={() => exportFullHatCostsPdfReport(opts, edition)}
            className="inline-flex items-center gap-1.5 px-3 py-2 rounded-md bg-slate-800 hover:bg-slate-700 border border-slate-700 text-slate-100 text-xs font-semibold transition whitespace-nowrap cursor-pointer"
          >
            <FileDown className="w-3.5 h-3.5" />
            Costs PDF (6p)
          </button>
        </div>
      </div>

      {/* Sub-Navigation Bar: Edition Switcher + Quick File Exports */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-200 pb-2.5">
        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              { id: 'onewire', label: '1-Wire Edition (1× Pt1000 + 2× 1-Wire · 8P)' },
              { id: 'all_pt1000', label: 'All-Pt1000 Edition (8× Pt1000 · 2×8P)' },
            ] as const
          ).map((ed) => (
            <button
              key={ed.id}
              type="button"
              onClick={() => setEdition(ed.id)}
              className={`px-3 py-1.5 rounded text-xs font-semibold transition whitespace-nowrap cursor-pointer ${
                edition === ed.id
                  ? 'bg-slate-900 text-white'
                  : 'bg-white text-slate-600 border border-slate-200 hover:bg-slate-50'
              }`}
            >
              {ed.label}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() =>
              triggerTextFileDownload(exportPayloads.csv.filename, exportPayloads.csv.content, exportPayloads.csv.mime)
            }
            className="inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-semibold text-slate-700 bg-white hover:bg-slate-50 border border-slate-200 rounded transition whitespace-nowrap cursor-pointer"
          >
            <FileSpreadsheet className="w-3.5 h-3.5 text-emerald-700" />
            JLCPCB CSV
          </button>
          <button
            type="button"
            onClick={() =>
              triggerTextFileDownload(exportPayloads.kicad_pcb.filename, exportPayloads.kicad_pcb.content)
            }
            className="inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-semibold text-slate-700 bg-white hover:bg-slate-50 border border-slate-200 rounded transition whitespace-nowrap cursor-pointer"
          >
            <Layers className="w-3.5 h-3.5 text-indigo-700" />
            .kicad_pcb
          </button>
          <button
            type="button"
            onClick={() =>
              triggerTextFileDownload(exportPayloads.ngspice.filename, exportPayloads.ngspice.content)
            }
            className="inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-semibold text-slate-700 bg-white hover:bg-slate-50 border border-slate-200 rounded transition whitespace-nowrap cursor-pointer"
          >
            <Cpu className="w-3.5 h-3.5 text-violet-700" />
            ngspice .cir
          </button>
        </div>
      </div>

      {/* Cost Calculator Controls — Synchronized 2..1,000 Batch Slider for Both Boards */}
      <div className="bg-white border border-slate-200 rounded-lg p-4 space-y-4">
        <div className="space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex flex-wrap items-center gap-2.5">
              <span className="text-xs font-mono font-bold text-slate-700 uppercase tracking-wide">
                Batch Size (Both Boards):
              </span>
              <div className="inline-flex items-center border border-slate-300 rounded-md bg-slate-50 overflow-hidden">
                <button
                  type="button"
                  aria-label="Decrease batch size"
                  disabled={opts.batchSize <= MIN_BATCH_SIZE}
                  onClick={() => {
                    const step = opts.batchSize > 500 ? 25 : opts.batchSize > 100 ? 10 : opts.batchSize > 25 ? 5 : 1;
                    handleBatchSizeChange(opts.batchSize - step);
                  }}
                  className="px-2 py-1 text-slate-700 hover:bg-slate-200/70 disabled:opacity-40 cursor-pointer"
                >
                  <Minus className="w-3.5 h-3.5" />
                </button>
                <input
                  type="number"
                  min={MIN_BATCH_SIZE}
                  max={MAX_BATCH_SIZE}
                  value={opts.batchSize}
                  onChange={(e) => {
                    const parsed = Number(e.target.value);
                    if (!Number.isNaN(parsed)) handleBatchSizeChange(parsed);
                  }}
                  aria-label="Batch size (2 to 1000 boards)"
                  className="w-16 px-2 py-1 text-center text-sm font-mono font-bold text-slate-950 bg-white border-x border-slate-200 tabular-nums focus:outline-none focus:ring-2 focus:ring-emerald-500"
                />
                <button
                  type="button"
                  aria-label="Increase batch size"
                  disabled={opts.batchSize >= MAX_BATCH_SIZE}
                  onClick={() => {
                    const step = opts.batchSize >= 500 ? 25 : opts.batchSize >= 100 ? 10 : opts.batchSize >= 25 ? 5 : 1;
                    handleBatchSizeChange(opts.batchSize + step);
                  }}
                  className="px-2 py-1 text-slate-700 hover:bg-slate-200/70 disabled:opacity-40 cursor-pointer"
                >
                  <Plus className="w-3.5 h-3.5" />
                </button>
              </div>
              <span className="text-xs font-mono text-slate-500 tabular-nums">
                boards per edition ({computeBarePcbsOrdered(opts.batchSize)} bare PCBs)
              </span>
            </div>

            <label className="inline-flex items-center gap-1.5 text-xs text-slate-700 cursor-pointer select-none">
              <input
                type="checkbox"
                checked={syncSplitToBatch}
                onChange={(e) => {
                  const checked = e.target.checked;
                  setSyncSplitToBatch(checked);
                  if (checked) {
                    setSplitOneWireQty(opts.batchSize);
                    setSplitAllPtQty(opts.batchSize);
                  }
                }}
                className="accent-slate-900"
              />
              <span className="font-medium">Sync Split Cart ({opts.batchSize}× + {opts.batchSize}×)</span>
            </label>
          </div>

          {/* Smooth log-scale range slider (fine 1-board control 2..25, smooth scaling up to 1,000) */}
          <div className="space-y-1.5">
            <input
              type="range"
              min={0}
              max={SLIDER_LOG_MAX}
              step={1}
              value={qtyToLogSlider(opts.batchSize)}
              onChange={(e) => handleBatchSizeChange(logSliderToQty(Number(e.target.value)))}
              aria-label="Batch size slider from 2 to 1000 boards for both HAT editions"
              className="w-full h-2 bg-slate-200 rounded-lg appearance-none cursor-pointer accent-slate-900"
            />
            <div className="flex flex-wrap items-center justify-between gap-1">
              {BATCH_PRESETS.map((n) => (
                <button
                  key={n}
                  type="button"
                  onClick={() => handleBatchSizeChange(n)}
                  className={`px-2 py-0.5 text-[11px] font-mono font-semibold rounded border cursor-pointer transition-colors tabular-nums ${
                    opts.batchSize === n
                      ? 'bg-slate-900 text-white border-slate-900'
                      : 'bg-slate-50 text-slate-600 border-slate-200 hover:bg-slate-100 hover:text-slate-900'
                  }`}
                >
                  {n}×
                </button>
              ))}
            </div>
          </div>
        </div>

        {/* Live Both-Boards Comparison Strip (updates simultaneously for 1-Wire & All-Pt1000) */}
        <div className="grid grid-cols-1 md:grid-cols-3 gap-3 pt-2 border-t border-slate-100">
          {(() => {
            const ow = costsOneWire.revBGemini;
            const owDeltaD25 = ow.grandTotalOrderEur - costsOneWire.revAD25Repo.grandTotalOrderEur;
            const pt = costsAllPt.revBGemini;
            const ptDeltaMux = pt.grandTotalOrderEur - costsAllPt.revAD25Repo.grandTotalOrderEur;
            const ptDelta8Max = pt.grandTotalOrderEur - costsAllPt.revAPreD25.grandTotalOrderEur;
            return (
              <>
                <button
                  type="button"
                  onClick={() => setEdition('onewire')}
                  className={`text-left rounded-md p-3 border transition cursor-pointer ${
                    !isAllPt
                      ? 'bg-emerald-50/80 border-emerald-400 ring-1 ring-emerald-300'
                      : 'bg-slate-50/70 border-slate-200 hover:border-emerald-300 hover:bg-emerald-50/30'
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px] font-mono font-bold uppercase text-emerald-900">
                      1-Wire HAT · {opts.batchSize}×
                    </span>
                    <span className="text-[10px] font-mono text-emerald-700 font-semibold">
                      {!isAllPt ? 'Inspecting below' : 'Click to inspect'}
                    </span>
                  </div>
                  <div className="flex items-baseline justify-between gap-2 mt-1 font-mono tabular-nums">
                    <span className="text-xl font-bold text-emerald-950">
                      €{fmtEur(ow.perBoardEur)}
                      <span className="text-[11px] font-normal text-emerald-800">/bd</span>
                    </span>
                    <span className="text-xs font-semibold text-slate-700">
                      €{fmtEur(ow.grandTotalOrderEur)} tot
                    </span>
                  </div>
                  <div className="text-[10.5px] font-mono text-slate-600 mt-1 tabular-nums">
                    ex-VAT €{fmtEur(ow.perBoardExVatEur)}/bd ·{' '}
                    <span className={owDeltaD25 <= 0 ? 'text-emerald-700 font-semibold' : 'text-amber-800 font-semibold'}>
                      {owDeltaD25 <= 0 ? '-' : '+'}€{fmtEur(Math.abs(owDeltaD25))} vs D25
                    </span>
                  </div>
                </button>

                <button
                  type="button"
                  onClick={() => setEdition('all_pt1000')}
                  className={`text-left rounded-md p-3 border transition cursor-pointer ${
                    isAllPt
                      ? 'bg-blue-50/80 border-blue-400 ring-1 ring-blue-300'
                      : 'bg-slate-50/70 border-slate-200 hover:border-blue-300 hover:bg-blue-50/30'
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px] font-mono font-bold uppercase text-blue-900">
                      All-Pt1000 HAT · {opts.batchSize}×
                    </span>
                    <span className="text-[10px] font-mono text-blue-700 font-semibold">
                      {isAllPt ? 'Inspecting below' : 'Click to inspect'}
                    </span>
                  </div>
                  <div className="flex items-baseline justify-between gap-2 mt-1 font-mono tabular-nums">
                    <span className="text-xl font-bold text-blue-950">
                      €{fmtEur(pt.perBoardEur)}
                      <span className="text-[11px] font-normal text-blue-800">/bd</span>
                    </span>
                    <span className="text-xs font-semibold text-slate-700">
                      €{fmtEur(pt.grandTotalOrderEur)} tot
                    </span>
                  </div>
                  <div className="text-[10.5px] font-mono text-slate-600 mt-1 tabular-nums">
                    <span className={ptDeltaMux <= 0 ? 'text-blue-700 font-semibold' : 'text-amber-800 font-semibold'}>
                      {ptDeltaMux <= 0 ? '-' : '+'}€{fmtEur(Math.abs(ptDeltaMux))} vs 1×MAX+Mux
                    </span>{' '}
                    · -{`€${fmtEur(Math.abs(ptDelta8Max))}`} vs 8×MAX
                  </div>
                </button>

                <div className="rounded-md p-3 border border-indigo-200 bg-indigo-50/50">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px] font-mono font-bold uppercase text-indigo-950">
                      Both Together · {opts.batchSize}× + {opts.batchSize}×
                    </span>
                    <span className="text-[10px] font-mono text-indigo-700 font-semibold">
                      {opts.batchSize * 2} HATs
                    </span>
                  </div>
                  <div className="flex items-baseline justify-between gap-2 mt-1 font-mono tabular-nums">
                    <span className="text-xl font-bold text-indigo-950">
                      €{fmtEur(combinedBothAtBatch.perHatLandedEur)}
                      <span className="text-[11px] font-normal text-indigo-800">/HAT</span>
                    </span>
                    <span className="text-xs font-semibold text-slate-800">
                      €{fmtEur(combinedBothAtBatch.grandTotalOrderEur)} tot
                    </span>
                  </div>
                  <div className="text-[10.5px] font-mono text-indigo-900/80 mt-1 tabular-nums">
                    1-Wire vs All-Pt diff: {pt.perBoardEur >= ow.perBoardEur ? '+' : '-'}€
                    {fmtEur(Math.abs(pt.perBoardEur - ow.perBoardEur))}/bd
                    {combinedBothAtBatch.shippingSavedVsSeparateEur > 0
                      ? ` · saves €${fmtEur(combinedBothAtBatch.shippingSavedVsSeparateEur)} ship`
                      : ''}
                  </div>
                </div>
              </>
            );
          })()}
        </div>

        {/* Options Row */}
        <div className="flex flex-wrap items-center gap-4 text-xs text-slate-700 pt-2 border-t border-slate-100">
          <label className="inline-flex items-center gap-1.5 cursor-pointer select-none font-semibold text-emerald-900">
            <input
              type="checkbox"
              checked={Boolean(opts.includeJlcpcbThtSoldering)}
              onChange={(e) => {
                const checked = e.target.checked;
                setOpts((o) => ({
                  ...o,
                  includeJlcpcbThtSoldering: checked,
                  includeThtHardware: checked ? true : o.includeThtHardware,
                }));
                setSplitAssemblyMode(checked ? 'jlcpcb_zero_solder' : 'diy_tht');
              }}
              className="accent-emerald-700"
            />
            <span>
              JLCPCB THT Soldering (Turnkey · +€
              {fmtEur(
                costs.revBGemini.thtSolderingOrderEur > 0
                  ? costs.revBGemini.thtSolderingOrderEur
                  : 29.1 + costs.revBGemini.thtPinsPerBoard * opts.batchSize * 0.016
              )}
              )
            </span>
          </label>
          <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
            <input
              type="checkbox"
              checked={opts.includeThtHardware}
              onChange={(e) => {
                const checked = e.target.checked;
                setOpts((o) => ({
                  ...o,
                  includeThtHardware: checked,
                  includeJlcpcbThtSoldering: checked ? o.includeJlcpcbThtSoldering : false,
                }));
                if (!checked) setSplitAssemblyMode('diy_tht');
              }}
              className="accent-slate-900"
            />
            <span>THT Parts (€{stats.thtHardwarePerBoardEur.toFixed(2)}/bd)</span>
          </label>
          <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
            <input
              type="checkbox"
              checked={opts.includeShipping}
              onChange={(e) => setOpts((o) => ({ ...o, includeShipping: e.target.checked }))}
              className="accent-slate-900"
            />
            <span>
              EU Shipping (€
              {fmtEur(
                opts.includeShipping
                  ? costs.revBGemini.shippingOrderEur
                  : computeFullHatCosts({ ...opts, includeShipping: true }, edition).revBGemini.shippingOrderEur
              )}
              )
            </span>
          </label>
          <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
            <input
              type="checkbox"
              checked={opts.includeVat19}
              onChange={(e) => setOpts((o) => ({ ...o, includeVat19: e.target.checked }))}
              className="accent-slate-900"
            />
            <span>19% EU/DE VAT</span>
          </label>
          <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded bg-amber-50 border border-amber-200 text-amber-900 font-mono text-[11px] font-semibold">
            {stats.extendedLines} Audited Extended Reels (€{costs.revBGemini.extendedFeesOrderEur.toFixed(2)} incl.)
          </span>
        </div>
      </div>

      {/* KPI Summary Cards */}
      <div className="grid grid-cols-1 md:grid-cols-4 gap-3">
        <div className="bg-emerald-50/70 border border-emerald-300 rounded-lg p-3.5">
          <div className="text-[11px] font-mono font-bold text-emerald-800 uppercase">
            {costs.revBGemini.label} ({opts.batchSize}×)
          </div>
          <div className="text-2xl font-mono font-bold text-emerald-950 mt-1 tabular-nums">
            €{costs.revBGemini.perBoardEur.toFixed(2)}
            <span className="text-xs font-normal text-emerald-700"> / board</span>
          </div>
          <div className="text-[11px] font-mono text-emerald-800 mt-1 tabular-nums">
            Order Total: €{costs.revBGemini.grandTotalOrderEur.toFixed(2)} (€{costs.revBGemini.extendedFeesOrderEur.toFixed(2)} Ext · {costs.revBGemini.extendedReelCount} reels)
          </div>
        </div>

        <div className="bg-amber-50/60 border border-amber-200 rounded-lg p-3.5">
          <div className="text-[11px] font-mono font-bold text-amber-800 uppercase">
            {costs.revAD25Repo.label} ({opts.batchSize}×)
          </div>
          <div className="text-2xl font-mono font-bold text-amber-950 mt-1 tabular-nums">
            €{costs.revAD25Repo.perBoardEur.toFixed(2)}
            <span className="text-xs font-normal text-amber-700"> / board</span>
          </div>
          <div className="text-[11px] font-mono text-amber-800 mt-1 tabular-nums">
            Order Total: €{costs.revAD25Repo.grandTotalOrderEur.toFixed(2)} (€{costs.revAD25Repo.extendedFeesOrderEur.toFixed(2)} Ext · {costs.revAD25Repo.extendedReelCount} reel{costs.revAD25Repo.extendedReelCount === 1 ? '' : 's'})
          </div>
        </div>

        <div className="bg-rose-50/60 border border-rose-200 rounded-lg p-3.5">
          <div className="text-[11px] font-mono font-bold text-rose-800 uppercase">
            {costs.revAPreD25.label} ({opts.batchSize}×)
          </div>
          <div className="text-2xl font-mono font-bold text-rose-950 mt-1 tabular-nums">
            €{costs.revAPreD25.perBoardEur.toFixed(2)}
            <span className="text-xs font-normal text-rose-700"> / board</span>
          </div>
          <div className="text-[11px] font-mono text-rose-800 mt-1 tabular-nums">
            Order Total: €{costs.revAPreD25.grandTotalOrderEur.toFixed(2)} (€{costs.revAPreD25.extendedFeesOrderEur.toFixed(2)} Ext · {costs.revAPreD25.extendedReelCount} reels)
          </div>
        </div>

        {(() => {
          const deltaVsD25 = costs.revBGemini.grandTotalOrderEur - costs.revAD25Repo.grandTotalOrderEur;
          const deltaVsPre = costs.revBGemini.grandTotalOrderEur - costs.revAPreD25.grandTotalOrderEur;
          const isCheaper = deltaVsD25 <= 0;
          const fmtSigned = (v: number) => `${v <= 0 ? '-' : '+'}€${Math.abs(v).toFixed(2)}`;
          return (
            <div
              className={`rounded-lg p-3.5 border ${
                isCheaper
                  ? 'bg-blue-50/70 border-blue-200'
                  : 'bg-amber-50/80 border-amber-300'
              }`}
            >
              <div
                className={`text-[11px] font-mono font-bold uppercase ${
                  isCheaper ? 'text-blue-800' : 'text-amber-900'
                }`}
              >
                Net Delta vs {isAllPt ? '1×MAX+Mux' : 'Repo D25'} ({opts.batchSize}×)
              </div>
              <div
                className={`text-2xl font-mono font-bold mt-1 tabular-nums ${
                  isCheaper ? 'text-blue-950' : 'text-amber-950'
                }`}
              >
                {fmtSigned(deltaVsD25)}
              </div>
              <div
                className={`text-[11px] font-mono mt-1 tabular-nums ${
                  isCheaper ? 'text-blue-800' : 'text-amber-900'
                }`}
              >
                {isCheaper ? 'Cheaper' : 'More expensive'} vs {isAllPt ? '1×MAX+Mux' : 'D25 (1 Ext reel)'} · {fmtSigned(deltaVsPre)} vs {isAllPt ? '8×MAX' : 'Pre-D25'}
              </div>
            </div>
          );
        })()}
      </div>

      {/* Cost Breakdown Table + Visual Volume Comparison */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-4">
        <div className="xl:col-span-7 bg-white border border-slate-200 rounded-lg overflow-hidden">
          <div className="px-4 py-3 border-b border-slate-200 bg-slate-50/70">
            <h2 className="text-sm font-semibold text-slate-900">
              Line-by-Line Expected JLCPCB &amp; Hardware Cost ({opts.batchSize}× Boards)
            </h2>
          </div>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs border-collapse">
              <thead>
                <tr className="bg-slate-900 text-white font-mono text-[11px]">
                  <th className="px-3 py-2">Cost Line Item</th>
                  <th className="px-3 py-2 text-right">{isAllPt ? '8× MAX31865' : 'Pre-D25'}</th>
                  <th className="px-3 py-2 text-right">{isAllPt ? '1× MAX + 8Ch Mux' : 'Repo D25'}</th>
                  <th className="px-3 py-2 text-right bg-emerald-900">{isAllPt ? 'All-Pt1000 8× Mux' : 'Rev B/D/E 1-Wire'}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-200 font-mono text-[11.5px]">
                <tr>
                  <td className="px-3 py-1.5 font-sans text-slate-800">2-Layer 65×56 mm PCB Fab (5 pcs min)</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAPreD25.pcbFabOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAD25Repo.pcbFabOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right bg-emerald-50/40 font-semibold">€{costs.revBGemini.pcbFabOrderEur.toFixed(2)}</td>
                </tr>
                <tr>
                  <td className="px-3 py-1.5 font-sans text-slate-800">Economic PCBA Setup + Stencil (1-side)</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAPreD25.smtSetupAndStencilEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAD25Repo.smtSetupAndStencilEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right bg-emerald-50/40 font-semibold">€{costs.revBGemini.smtSetupAndStencilEur.toFixed(2)}</td>
                </tr>
                <tr>
                  <td className="px-3 py-1.5 font-sans text-slate-800">SMT Solder Joints ({stats.smdJointsPerBoard}/bd)</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAPreD25.solderJointsOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAD25Repo.solderJointsOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right bg-emerald-50/40 font-semibold">€{costs.revBGemini.solderJointsOrderEur.toFixed(2)}</td>
                </tr>
                <tr>
                  <td className="px-3 py-1.5 font-sans text-slate-800">Extended Reel Feeder Loading Fees</td>
                  <td className="px-3 py-1.5 text-right text-rose-700">€{costs.revAPreD25.extendedFeesOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right text-amber-700">€{costs.revAD25Repo.extendedFeesOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right bg-emerald-50/40 font-bold text-emerald-800">€{costs.revBGemini.extendedFeesOrderEur.toFixed(2)}</td>
                </tr>
                <tr>
                  <td className="px-3 py-1.5 font-sans text-slate-800">Populated SMD Components ({opts.batchSize}×)</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAPreD25.smdPartsOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAD25Repo.smdPartsOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right bg-emerald-50/40 font-semibold text-emerald-800">€{costs.revBGemini.smdPartsOrderEur.toFixed(2)}</td>
                </tr>
                <tr>
                  <td className="px-3 py-1.5 font-sans text-slate-800">THT Header, Screw Terminals &amp; Standoffs</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAPreD25.thtHardwareOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAD25Repo.thtHardwareOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right bg-emerald-50/40 font-semibold">€{costs.revBGemini.thtHardwareOrderEur.toFixed(2)}</td>
                </tr>
                <tr>
                  <td className="px-3 py-1.5 font-sans text-slate-800">
                    JLCPCB THT Soldering (Std PCBA + Wave + 4× THT Ext + {costs.revBGemini.thtPinsPerBoard} pins/bd)
                  </td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAPreD25.thtSolderingOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right">€{costs.revAD25Repo.thtSolderingOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right bg-emerald-50/40 font-semibold">€{costs.revBGemini.thtSolderingOrderEur.toFixed(2)}</td>
                </tr>
                <tr>
                  <td className="px-3 py-1.5 font-sans text-slate-800">EU Shipping + 19% VAT</td>
                  <td className="px-3 py-1.5 text-right">€{(costs.revAPreD25.shippingOrderEur + costs.revAPreD25.vatEur).toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right">€{(costs.revAD25Repo.shippingOrderEur + costs.revAD25Repo.vatEur).toFixed(2)}</td>
                  <td className="px-3 py-1.5 text-right bg-emerald-50/40 font-semibold">€{(costs.revBGemini.shippingOrderEur + costs.revBGemini.vatEur).toFixed(2)}</td>
                </tr>
                <tr className="bg-slate-50 font-bold">
                  <td className="px-3 py-2 font-sans text-slate-900">Grand Total ({opts.batchSize}× Order)</td>
                  <td className="px-3 py-2 text-right">€{costs.revAPreD25.grandTotalOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-2 text-right">€{costs.revAD25Repo.grandTotalOrderEur.toFixed(2)}</td>
                  <td className="px-3 py-2 text-right bg-emerald-100 text-emerald-950">€{costs.revBGemini.grandTotalOrderEur.toFixed(2)}</td>
                </tr>
                <tr className="bg-emerald-50/70 font-bold">
                  <td className="px-3 py-2 font-sans text-emerald-950">Landed Cost Per Board</td>
                  <td className="px-3 py-2 text-right text-rose-800">€{costs.revAPreD25.perBoardEur.toFixed(2)}/bd</td>
                  <td className="px-3 py-2 text-right text-amber-800">€{costs.revAD25Repo.perBoardEur.toFixed(2)}/bd</td>
                  <td className="px-3 py-2 text-right bg-emerald-600 text-white">€{costs.revBGemini.perBoardEur.toFixed(2)}/bd</td>
                </tr>
              </tbody>
            </table>
          </div>
        </div>

        <div className="xl:col-span-5 bg-white border border-slate-200 rounded-lg p-4 flex flex-col justify-between space-y-4">
          <div>
            <h2 className="text-sm font-semibold text-slate-900">
              Per-Board Landed Cost Comparison ({opts.batchSize}× Batch)
            </h2>
            <p className="text-xs text-slate-500 mt-0.5">
              {isAllPt
                ? `Audited ${stats.extendedLines} Extended reels (€${costs.revBGemini.extendedFeesOrderEur.toFixed(2)}) vs 8× MAX31865 silicon cost — discrete 8-ch mux wins strongly on 8 channels, though RC-ramp accuracy (±1.55 K) is bench-unproven.`
                : `Honest comparison: Rev B/D/E carries ${stats.extendedLines} audited Extended reels (€${costs.revBGemini.extendedFeesOrderEur.toFixed(2)}) vs Repo D25's 1 Extended reel (MAX31865 €2.80), so D25 is cheaper at 2–5× while discrete catches up only at higher volume.`}
            </p>

            <div className="mt-4 space-y-3">
              {[
                { label: costs.revAPreD25.label, val: costs.revAPreD25.perBoardEur, bar: 'bg-rose-500' },
                { label: costs.revAD25Repo.label, val: costs.revAD25Repo.perBoardEur, bar: 'bg-amber-500' },
                { label: costs.revBGemini.label, val: costs.revBGemini.perBoardEur, bar: 'bg-emerald-600' },
              ].map((row) => (
                <div key={row.label} className="space-y-1">
                  <div className="flex justify-between text-xs font-mono">
                    <span className="font-sans font-semibold text-slate-800">{row.label}</span>
                    <span className="font-bold text-slate-900">€{row.val.toFixed(2)}/bd</span>
                  </div>
                  <div className="h-4 bg-slate-100 rounded overflow-hidden border border-slate-200">
                    <div
                      className={`h-full ${row.bar} transition-all`}
                      style={{ width: `${Math.max(8, (row.val / maxPerBoard) * 100)}%` }}
                    />
                  </div>
                </div>
              ))}
            </div>
          </div>

          <div className="pt-3 border-t border-slate-200">
            <div className="flex items-center justify-between gap-2 mb-2">
              <div className="text-xs font-semibold text-slate-900">
                Volume Scaling — Both Boards (2× to 1,000×)
              </div>
              <span className="text-[10px] font-mono text-slate-500">Click row to jump slider</span>
            </div>
            <div className="border border-slate-200 rounded-md overflow-hidden">
              <table className="w-full text-left font-mono text-[11px] tabular-nums border-collapse">
                <thead>
                  <tr className="bg-slate-100 text-slate-600 text-[10px] uppercase">
                    <th className="px-2 py-1">Qty</th>
                    <th className="px-2 py-1 text-right text-emerald-800">1-Wire /bd</th>
                    <th className="px-2 py-1 text-right text-emerald-700">1-Wire Tot</th>
                    <th className="px-2 py-1 text-right text-blue-800">All-Pt /bd</th>
                    <th className="px-2 py-1 text-right text-blue-700">All-Pt Tot</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-slate-100">
                  {volumeScaleRows.map((row) => {
                    const active = opts.batchSize === row.n;
                    return (
                      <tr
                        key={row.n}
                        onClick={() => handleBatchSizeChange(row.n)}
                        className={`cursor-pointer transition-colors ${
                          active
                            ? 'bg-emerald-50 font-bold text-slate-950'
                            : 'hover:bg-slate-50 text-slate-700'
                        }`}
                      >
                        <td className="px-2 py-1 font-bold">{row.n}×</td>
                        <td className="px-2 py-1 text-right text-emerald-900">€{row.oneWire.perBoardEur.toFixed(2)}</td>
                        <td className="px-2 py-1 text-right text-slate-500">€{Math.round(row.oneWire.grandTotalOrderEur).toLocaleString('en-US')}</td>
                        <td className="px-2 py-1 text-right text-blue-900">€{row.allPt.perBoardEur.toFixed(2)}</td>
                        <td className="px-2 py-1 text-right text-slate-500">€{Math.round(row.allPt.grandTotalOrderEur).toLocaleString('en-US')}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </div>
        </div>
      </div>

      {/* Mixed / Split Order Combined JLCPCB Cart Calculator (e.g. 3× 1-Wire + 3× All-Pt1000) */}
      <div className="bg-white border border-slate-200 rounded-lg overflow-hidden">
        <div className="px-4 py-3 border-b border-slate-200 bg-slate-50/70 flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-start gap-2.5">
            <ShoppingCart className="w-4 h-4 text-slate-700 mt-0.5 shrink-0" />
            <div>
              <h2 className="text-sm font-semibold text-slate-900">
                Mixed / Split Order Combined JLCPCB Cart Calculator (Two Separate PCB Designs in One Shipment)
              </h2>
              <p className="text-xs text-slate-600 mt-0.5">
                Models ordering both the <span className="font-semibold text-emerald-800">1-Wire HAT</span> and{' '}
                <span className="font-semibold text-blue-800">All-Pt1000 HAT</span> together in a single JLCPCB checkout
                (min 5 bare PCBs + min 2 assembled PCBA per active design; unused bare PCBs ship free as spares; combined EU shipping paid once).
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {(
              [
                { label: '2× + 2×', ow: 2, pt: 2 },
                { label: '3× + 3×', ow: 3, pt: 3 },
                { label: '5× + 5×', ow: 5, pt: 5 },
                { label: '25× + 25×', ow: 25, pt: 25 },
                { label: '100× + 100×', ow: 100, pt: 100 },
                { label: '500× + 500×', ow: 500, pt: 500 },
                { label: '1000× + 1000×', ow: 1000, pt: 1000 },
                { label: '0 + 5× All-Pt', ow: 0, pt: 5 },
              ] as const
            ).map((p) => {
              const active = splitOneWireQty === p.ow && splitAllPtQty === p.pt;
              return (
                <button
                  key={p.label}
                  type="button"
                  onClick={() => {
                    if (p.ow === p.pt && p.ow >= MIN_BATCH_SIZE) {
                      setOpts((o) => ({ ...o, batchSize: p.ow }));
                      setSyncSplitToBatch(true);
                    } else {
                      setSyncSplitToBatch(false);
                    }
                    setSplitOneWireQty(p.ow);
                    setSplitAllPtQty(p.pt);
                  }}
                  className={`px-2 py-1 text-[11px] font-mono font-semibold rounded border cursor-pointer transition-colors ${
                    active
                      ? 'bg-slate-900 text-white border-slate-900'
                      : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-100'
                  }`}
                >
                  {p.label}
                </button>
              );
            })}
          </div>
        </div>

        <div className="p-4 space-y-4">
          {/* Quantity Sliders, Numeric Inputs & Assembly Mode Switch */}
          <div className="grid grid-cols-1 lg:grid-cols-12 gap-3 items-stretch">
            <div className="lg:col-span-4 border border-emerald-200 bg-emerald-50/40 rounded-md p-3 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <div className="text-xs font-semibold text-emerald-950">1-Wire HAT Quantity</div>
                  <div className="text-[11px] font-mono text-emerald-800 tabular-nums mt-0.5">
                    {splitOneWireQty > 0
                      ? `${splitOneWireQty} assembled · ${computeBarePcbsOrdered(splitOneWireQty)} bare (${Math.max(0, computeBarePcbsOrdered(splitOneWireQty) - splitOneWireQty)} spares)`
                      : 'Not included in cart (0)'}
                  </div>
                </div>
                <div className="inline-flex items-center border border-emerald-300 bg-white rounded-md overflow-hidden">
                  <button
                    type="button"
                    aria-label="Decrease 1-Wire HAT quantity"
                    disabled={splitOneWireQty === 0}
                    onClick={() => {
                      setSyncSplitToBatch(false);
                      setSplitOneWireQty((q) => stepSplitQty(q, -1));
                    }}
                    className="px-2 py-1 text-slate-700 hover:bg-slate-100 disabled:opacity-40 cursor-pointer"
                  >
                    <Minus className="w-3.5 h-3.5" />
                  </button>
                  <input
                    type="number"
                    min={0}
                    max={MAX_BATCH_SIZE}
                    value={splitOneWireQty}
                    aria-label="1-Wire HAT quantity"
                    onChange={(e) => {
                      const v = Number(e.target.value);
                      if (Number.isNaN(v)) return;
                      setSyncSplitToBatch(false);
                      if (v <= 0) setSplitOneWireQty(0);
                      else if (v === 1) setSplitOneWireQty(2);
                      else setSplitOneWireQty(Math.min(MAX_BATCH_SIZE, Math.round(v)));
                    }}
                    className="w-14 px-1.5 py-1 text-sm font-mono font-bold text-slate-900 tabular-nums border-x border-emerald-200 text-center focus:outline-none"
                  />
                  <button
                    type="button"
                    aria-label="Increase 1-Wire HAT quantity"
                    disabled={splitOneWireQty >= MAX_BATCH_SIZE}
                    onClick={() => {
                      setSyncSplitToBatch(false);
                      setSplitOneWireQty((q) => stepSplitQty(q, 1));
                    }}
                    className="px-2 py-1 text-slate-700 hover:bg-slate-100 disabled:opacity-40 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
              <input
                type="range"
                min={0}
                max={SLIDER_LOG_MAX}
                step={1}
                value={splitQtyToLogSlider(splitOneWireQty)}
                onChange={(e) => {
                  setSyncSplitToBatch(false);
                  setSplitOneWireQty(logSliderToSplitQty(Number(e.target.value)));
                }}
                aria-label="1-Wire HAT split quantity slider (0 to 1000)"
                className="w-full h-1.5 bg-emerald-200/80 rounded-lg appearance-none cursor-pointer accent-emerald-700"
              />
            </div>

            <div className="lg:col-span-4 border border-blue-200 bg-blue-50/40 rounded-md p-3 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <div className="text-xs font-semibold text-blue-950">All-Pt1000 HAT Quantity</div>
                  <div className="text-[11px] font-mono text-blue-800 tabular-nums mt-0.5">
                    {splitAllPtQty > 0
                      ? `${splitAllPtQty} assembled · ${computeBarePcbsOrdered(splitAllPtQty)} bare (${Math.max(0, computeBarePcbsOrdered(splitAllPtQty) - splitAllPtQty)} spares)`
                      : 'Not included in cart (0)'}
                  </div>
                </div>
                <div className="inline-flex items-center border border-blue-300 bg-white rounded-md overflow-hidden">
                  <button
                    type="button"
                    aria-label="Decrease All-Pt1000 HAT quantity"
                    disabled={splitAllPtQty === 0}
                    onClick={() => {
                      setSyncSplitToBatch(false);
                      setSplitAllPtQty((q) => stepSplitQty(q, -1));
                    }}
                    className="px-2 py-1 text-slate-700 hover:bg-slate-100 disabled:opacity-40 cursor-pointer"
                  >
                    <Minus className="w-3.5 h-3.5" />
                  </button>
                  <input
                    type="number"
                    min={0}
                    max={MAX_BATCH_SIZE}
                    value={splitAllPtQty}
                    aria-label="All-Pt1000 HAT quantity"
                    onChange={(e) => {
                      const v = Number(e.target.value);
                      if (Number.isNaN(v)) return;
                      setSyncSplitToBatch(false);
                      if (v <= 0) setSplitAllPtQty(0);
                      else if (v === 1) setSplitAllPtQty(2);
                      else setSplitAllPtQty(Math.min(MAX_BATCH_SIZE, Math.round(v)));
                    }}
                    className="w-14 px-1.5 py-1 text-sm font-mono font-bold text-slate-900 tabular-nums border-x border-blue-200 text-center focus:outline-none"
                  />
                  <button
                    type="button"
                    aria-label="Increase All-Pt1000 HAT quantity"
                    disabled={splitAllPtQty >= MAX_BATCH_SIZE}
                    onClick={() => {
                      setSyncSplitToBatch(false);
                      setSplitAllPtQty((q) => stepSplitQty(q, 1));
                    }}
                    className="px-2 py-1 text-slate-700 hover:bg-slate-100 disabled:opacity-40 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
              <input
                type="range"
                min={0}
                max={SLIDER_LOG_MAX}
                step={1}
                value={splitQtyToLogSlider(splitAllPtQty)}
                onChange={(e) => {
                  setSyncSplitToBatch(false);
                  setSplitAllPtQty(logSliderToSplitQty(Number(e.target.value)));
                }}
                aria-label="All-Pt1000 HAT split quantity slider (0 to 1000)"
                className="w-full h-1.5 bg-blue-200/80 rounded-lg appearance-none cursor-pointer accent-blue-700"
              />
            </div>

            <div className="lg:col-span-4 border border-slate-200 bg-slate-50/70 rounded-md p-3 flex flex-col justify-between gap-1.5">
              <div className="text-[11px] font-mono font-semibold text-slate-500 uppercase">
                THT Assembly Service
              </div>
              <div className="grid grid-cols-2 gap-1.5">
                <button
                  type="button"
                  onClick={() => setSplitAssemblyMode('diy_tht')}
                  className={`px-2.5 py-1.5 text-xs font-semibold rounded border text-left cursor-pointer transition-colors ${
                    splitAssemblyMode === 'diy_tht'
                      ? 'bg-emerald-700 text-white border-emerald-700'
                      : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-100'
                  }`}
                >
                  <div>DIY 3-Part THT</div>
                  <div className={`text-[10px] font-mono tabular-nums ${splitAssemblyMode === 'diy_tht' ? 'text-emerald-100' : 'text-slate-500'}`}>
                    €{splitDiy.grandTotalOrderEur.toFixed(2)} total
                  </div>
                </button>
                <button
                  type="button"
                  onClick={() => setSplitAssemblyMode('jlcpcb_zero_solder')}
                  className={`px-2.5 py-1.5 text-xs font-semibold rounded border text-left cursor-pointer transition-colors ${
                    splitAssemblyMode === 'jlcpcb_zero_solder'
                      ? 'bg-indigo-700 text-white border-indigo-700'
                      : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-100'
                  }`}
                >
                  <div>100% Zero-Solder</div>
                  <div className={`text-[10px] font-mono tabular-nums ${splitAssemblyMode === 'jlcpcb_zero_solder' ? 'text-indigo-100' : 'text-slate-500'}`}>
                    €{splitZeroSolder.grandTotalOrderEur.toFixed(2)} total
                  </div>
                </button>
              </div>
            </div>
          </div>

          {splitActive.totalAssembledHats === 0 ? (
            <div className="border border-slate-200 rounded-md p-4 text-xs text-slate-600 font-mono">
              Add at least 2 boards of either HAT edition above to calculate combined JLCPCB checkout pricing.
            </div>
          ) : (
            <div className="grid grid-cols-1 xl:grid-cols-12 gap-4">
              {/* Split Order Line-Item Table */}
              <div className="xl:col-span-8 border border-slate-200 rounded-md overflow-hidden">
                <div className="overflow-x-auto">
                  <table className="w-full text-left text-xs border-collapse">
                    <thead>
                      <tr className="bg-slate-900 text-white font-mono text-[11px]">
                        <th className="px-3 py-2">Combined Cart Line Item</th>
                        {splitActive.lines.map((line) => (
                          <th key={line.edition} className="px-3 py-2 text-right">
                            {line.assembledQty}× {line.edition === 'all_pt1000' ? 'All-Pt1000' : '1-Wire'}
                          </th>
                        ))}
                        <th className="px-3 py-2 text-right bg-slate-800">
                          Cart Total ({splitActive.totalAssembledHats} HATs)
                        </th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-slate-200 font-mono text-[11.5px] tabular-nums">
                      <tr>
                        <td className="px-3 py-1.5 font-sans text-slate-800">
                          2-Layer 65×56 mm Bare PCBs ({splitActive.totalBarePcbs} ordered · {splitActive.totalSpareBarePcbs} free spares)
                        </td>
                        {splitActive.lines.map((line) => (
                          <td key={line.edition} className="px-3 py-1.5 text-right">
                            €{line.pcbFabEur.toFixed(2)}
                          </td>
                        ))}
                        <td className="px-3 py-1.5 text-right bg-slate-50 font-semibold">
                          €{splitActive.pcbFabOrderEur.toFixed(2)}
                        </td>
                      </tr>
                      <tr>
                        <td className="px-3 py-1.5 font-sans text-slate-800">
                          Economic PCBA Setup + Stencil (€8.80 per active PCB design)
                        </td>
                        {splitActive.lines.map((line) => (
                          <td key={line.edition} className="px-3 py-1.5 text-right">
                            €{line.smtSetupEur.toFixed(2)}
                          </td>
                        ))}
                        <td className="px-3 py-1.5 text-right bg-slate-50 font-semibold">
                          €{splitActive.smtSetupOrderEur.toFixed(2)}
                        </td>
                      </tr>
                      <tr>
                        <td className="px-3 py-1.5 font-sans text-slate-800">
                          SMD Components + SMT Solder Joints + Ext Fees (€{splitActive.extendedFeesOrderEur.toFixed(2)})
                        </td>
                        {splitActive.lines.map((line) => (
                          <td key={line.edition} className="px-3 py-1.5 text-right">
                            €{(line.smdPartsEur + line.smtJointsEur + line.extendedFeesEur).toFixed(2)}
                          </td>
                        ))}
                        <td className="px-3 py-1.5 text-right bg-slate-50 font-semibold">
                          €{(splitActive.smdPartsOrderEur + splitActive.smtJointsOrderEur + splitActive.extendedFeesOrderEur).toFixed(2)}
                        </td>
                      </tr>
                      <tr>
                        <td className="px-3 py-1.5 font-sans text-slate-800">
                          THT Hardware (J1 8.5mm Socket, J2/J4/J6 Screw Terminals, 11mm Nylon Standoffs)
                        </td>
                        {splitActive.lines.map((line) => (
                          <td key={line.edition} className="px-3 py-1.5 text-right">
                            €{line.thtHardwareEur.toFixed(2)}
                          </td>
                        ))}
                        <td className="px-3 py-1.5 text-right bg-slate-50 font-semibold">
                          €{splitActive.thtHardwareOrderEur.toFixed(2)}
                        </td>
                      </tr>
                      {splitAssemblyMode === 'jlcpcb_zero_solder' && (
                        <tr className="bg-indigo-50/40">
                          <td className="px-3 py-1.5 font-sans text-indigo-950 font-medium">
                            JLCPCB Zero-Solder THT Service (+€29.10/design + €0.016/pin)
                          </td>
                          {splitActive.lines.map((line) => (
                            <td key={line.edition} className="px-3 py-1.5 text-right text-indigo-900">
                              €{line.zeroSolderUpgradeEur.toFixed(2)}
                            </td>
                          ))}
                          <td className="px-3 py-1.5 text-right bg-indigo-50 font-bold text-indigo-950">
                            €{splitActive.zeroSolderOrderEur.toFixed(2)}
                          </td>
                        </tr>
                      )}
                      <tr>
                        <td className="px-3 py-1.5 font-sans text-slate-800">
                          Combined EU Tracked Shipping{' '}
                          {splitActive.shippingSavedVsSeparateEur > 0 && (
                            <span className="font-mono text-[10.5px] text-emerald-700 font-semibold">
                              (saves €{splitActive.shippingSavedVsSeparateEur.toFixed(2)} ex-VAT vs 2 separate orders)
                            </span>
                          )}
                        </td>
                        {splitActive.lines.map((line) => (
                          <td key={line.edition} className="px-3 py-1.5 text-right text-slate-400">
                            shared
                          </td>
                        ))}
                        <td className="px-3 py-1.5 text-right bg-slate-50 font-semibold">
                          €{splitActive.combinedShippingEur.toFixed(2)}
                        </td>
                      </tr>
                      <tr>
                        <td className="px-3 py-1.5 font-sans text-slate-800">
                          Subtotal ex-VAT / 19% EU VAT ({opts.includeVat19 ? 'included' : 'excluded'})
                        </td>
                        {splitActive.lines.map((line) => (
                          <td key={line.edition} className="px-3 py-1.5 text-right text-slate-600">
                            €{line.lineSubtotalExVatEur.toFixed(2)}
                          </td>
                        ))}
                        <td className="px-3 py-1.5 text-right bg-slate-50 font-semibold">
                          €{splitActive.subtotalExVatEur.toFixed(2)} + €{splitActive.vatEur.toFixed(2)}
                        </td>
                      </tr>
                      <tr className="bg-slate-100 font-bold text-slate-950">
                        <td className="px-3 py-2 font-sans">
                          Grand Total Checkout ({splitActive.totalAssembledHats} Assembled HATs)
                        </td>
                        {splitActive.lines.map((line) => (
                          <td key={line.edition} className="px-3 py-2 text-right text-slate-600 font-normal text-[11px]">
                            {line.assembledQty} pcs + {line.spareBarePcbs} bare
                          </td>
                        ))}
                        <td className="px-3 py-2 text-right bg-emerald-100 text-emerald-950">
                          €{splitActive.grandTotalOrderEur.toFixed(2)}
                        </td>
                      </tr>
                      <tr className="bg-emerald-50/70 font-bold">
                        <td className="px-3 py-2 font-sans text-emerald-950">
                          Effective Landed Cost per Assembled HAT
                        </td>
                        {splitActive.lines.map((line) => (
                          <td key={line.edition} className="px-3 py-2 text-right text-slate-500 font-normal text-[11px]">
                            {line.thtPinsPerBoard} THT pins/bd
                          </td>
                        ))}
                        <td className="px-3 py-2 text-right bg-emerald-700 text-white">
                          €{splitActive.perHatLandedEur.toFixed(2)}/HAT
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
              </div>

              {/* Side-by-Side DIY vs Zero-Solder Summary & Cost-Saving Insight */}
              <div className="xl:col-span-4 flex flex-col justify-between gap-3">
                <div className="border border-slate-200 rounded-md p-3.5 space-y-2.5 bg-slate-50/50">
                  <div className="text-xs font-semibold text-slate-900">
                    DIY 3-Part THT vs. JLCPCB 100% Zero-Solder ({splitOneWireQty}× 1-Wire + {splitAllPtQty}× All-Pt1000)
                  </div>
                  <div className="grid grid-cols-2 gap-2 font-mono tabular-nums">
                    <div className="p-2.5 rounded border border-emerald-200 bg-white">
                      <div className="text-[10px] font-bold uppercase text-emerald-800">DIY 3-Part THT</div>
                      <div className="text-lg font-bold text-slate-950 mt-0.5">
                        €{splitDiy.grandTotalOrderEur.toFixed(2)}
                      </div>
                      <div className="text-[11px] text-emerald-800 font-semibold">
                        €{splitDiy.perHatLandedEur.toFixed(2)} / HAT
                      </div>
                      <div className="text-[10px] text-slate-500 mt-1 font-sans">
                        Solder J1, J2, J6 yourself
                      </div>
                    </div>
                    <div className="p-2.5 rounded border border-indigo-200 bg-white">
                      <div className="text-[10px] font-bold uppercase text-indigo-800">100% Zero-Solder</div>
                      <div className="text-lg font-bold text-slate-950 mt-0.5">
                        €{splitZeroSolder.grandTotalOrderEur.toFixed(2)}
                      </div>
                      <div className="text-[11px] text-indigo-800 font-semibold">
                        €{splitZeroSolder.perHatLandedEur.toFixed(2)} / HAT
                      </div>
                      <div className="text-[10px] text-slate-500 mt-1 font-sans">
                        +€{(splitZeroSolder.grandTotalOrderEur - splitDiy.grandTotalOrderEur).toFixed(2)} turnkey
                      </div>
                    </div>
                  </div>
                </div>

                <div className="border border-amber-200 bg-amber-50/60 rounded-md p-3.5 text-xs text-amber-950 space-y-1.5">
                  <div className="font-semibold text-amber-900">
                    Zero-Solder 2-Design Overhead Note
                  </div>
                  <p className="text-[11.5px] leading-relaxed text-amber-950/90">
                    For <span className="font-semibold">DIY 3-Part THT</span>, splitting {splitOneWireQty}× + {splitAllPtQty}× only adds one extra €2.00 PCB fab + €8.80 Economic setup (€12.85 incl. VAT).
                  </p>
                  <p className="text-[11.5px] leading-relaxed text-amber-950/90">
                    For <span className="font-semibold">100% Zero-Solder</span>, JLCPCB charges Standard PCBA + Wave THT setup + 4× THT Extended reels (+€29.10 ex-VAT) <span className="underline">per separate PCB design</span>. Ordering{' '}
                    <span className="font-mono font-semibold tabular-nums">{singleDesignRefQty}× All-Pt1000</span> as a single Zero-Solder design costs{' '}
                    <span className="font-mono font-bold tabular-nums">
                      €{fmtEur(singleDesignAllPtZero.grandTotalOrderEur)} (€{fmtEur(singleDesignAllPtZero.perHatLandedEur)}/HAT)
                    </span>
                    {splitActive.activeDesignCount === 2 &&
                      splitActive.totalAssembledHats <= MAX_BATCH_SIZE && (
                        <>
                          {' '}— {splitZeroSolder.grandTotalOrderEur >= singleDesignAllPtZero.grandTotalOrderEur ? 'saving' : 'vs.'}{' '}
                          <span className="font-mono font-bold tabular-nums">
                            €{fmtEur(Math.abs(splitZeroSolder.grandTotalOrderEur - singleDesignAllPtZero.grandTotalOrderEur))}
                          </span>{' '}
                          compared to a 2-design Zero-Solder split of {splitActive.totalAssembledHats} HATs.
                        </>
                      )}
                  </p>
                </div>
              </div>
            </div>
          )}

          {splitActive.totalAssembledHats > 0 && (
            <div className="border-t border-slate-200 pt-3.5 space-y-2">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <div className="text-xs font-semibold text-slate-900">
                  Architecture Comparison for This Mixed Cart ({splitAllPtQty}× All-Pt1000 + {splitOneWireQty}× 1-Wire ·{' '}
                  {splitAssemblyMode === 'jlcpcb_zero_solder' ? '100% Zero-Solder Turnkey' : 'DIY 3-Part THT'} · incl. shipping &amp; 19% VAT)
                </div>
                <div className="text-[11px] font-mono text-slate-500">
                  Synced with Tab 11 (Discrete vs. IC)
                </div>
              </div>
              <div className="grid grid-cols-1 md:grid-cols-3 divide-y md:divide-y-0 md:divide-x divide-slate-200 border border-slate-200 rounded-md bg-slate-50/60 font-mono tabular-nums">
                {splitArchCompare.map((arch, idx) => (
                  <div key={arch.id} className={`p-3 space-y-0.5 ${idx === 0 ? 'bg-emerald-50/40' : ''}`}>
                    <div className="flex items-baseline justify-between gap-2 text-xs">
                      <span className="font-sans font-semibold text-slate-900">{arch.shortName}</span>
                      <span className={`text-[11px] font-semibold ${idx === 0 ? 'text-emerald-700' : 'text-amber-800'}`}>
                        {idx === 0 ? 'Lowest Cost' : `+€${arch.deltaTotalVsDiscreteEur.toFixed(2)}`}
                      </span>
                    </div>
                    <div className="flex items-baseline gap-2">
                      <span className="text-lg font-bold text-slate-950">€{arch.grandTotalOrderEur.toFixed(2)}</span>
                      <span className="text-[11px] text-slate-600">(€{arch.perHatLandedEur.toFixed(2)}/HAT)</span>
                    </div>
                    <div className="text-[10.5px] text-slate-500 font-sans">
                      SMD €{arch.smdPartsOrderEur.toFixed(2)} · {arch.totalExtendedReelCount} Ext reels (€{arch.extendedFeesOrderEur.toFixed(2)})
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      </div>

      {/* KiCad 10 Hierarchical Project + ngspice + JLCPCB Interactive Export Studio */}
      <div className="bg-white border border-slate-200 rounded-lg overflow-hidden">
        <div className="px-4 py-3 border-b border-slate-200 bg-slate-50/70 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <FileCode2 className="w-4 h-4 text-slate-700" />
              <div>
                <h2 className="text-sm font-semibold text-slate-900">
                  KiCad 10 Hierarchical Project (6 Wired Circuit Sheets), ngspice &amp; All-Downloadables Bundle
                </h2>
                <p className="text-xs text-slate-500">
                  Complete ZIP packs <span className="font-mono">.kicad_pro</span> + root + 6 wired <span className="font-mono">.kicad_sch</span> sheets ({totalParts} parts, {netCount} nets) + pre-filled <span className="font-mono">.kicad_pcb</span> + verbatim <span className="font-mono">KiCad DRC .rpt</span> + <span className="font-mono">.net</span> + JLCPCB/Master CSVs + Full &amp; Real-Time Watchdog <span className="font-mono">.cir</span> + all {isAllPt ? '6' : '7'} PDF reports
                </p>
              </div>
            </div>

            <button
              type="button"
              disabled={zipBusy}
              onClick={handleDownloadCompleteZip}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-semibold text-white bg-emerald-700 hover:bg-emerald-600 disabled:opacity-60 rounded shadow-xs cursor-pointer"
            >
              {zipBusy ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Archive className="w-3.5 h-3.5" />}
              {zipBusy ? 'Building ZIP…' : 'Download All (.zip)'}
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-[10.5px] font-mono font-bold uppercase text-slate-500 mr-1">
              KiCad 10 Sheets:
            </span>
            {(['kicad_pro', 'kicad_root', 'sch_01', 'sch_02', 'sch_03', 'sch_04', 'sch_05', 'sch_06'] as ExportTab[]).map(
              (t) => (
                <button
                  key={t}
                  type="button"
                  onClick={() => setExportTab(t)}
                  className={`px-2 py-1 text-[11px] font-mono font-semibold rounded border cursor-pointer ${
                    exportTab === t
                      ? 'bg-slate-900 text-white border-slate-900'
                      : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-100'
                  }`}
                >
                  {exportPayloads[t].label}
                </button>
              )
            )}
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-[10.5px] font-mono font-bold uppercase text-slate-500 mr-1">
              Board / DRC / Sim / BOM:
            </span>
            {(['kicad_pcb', 'kicad_drc', 'kicad_net', 'ngspice', 'ngspice_wd', 'csv', 'master_csv'] as ExportTab[]).map((t) => (
              <button
                key={t}
                type="button"
                onClick={() => setExportTab(t)}
                className={`px-2 py-1 text-[11px] font-mono font-semibold rounded border cursor-pointer ${
                  exportTab === t
                    ? 'bg-slate-900 text-white border-slate-900'
                    : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-100'
                }`}
              >
                {exportPayloads[t].label}
              </button>
            ))}
          </div>

          <div className="flex items-start gap-2.5 rounded-md border border-emerald-300 bg-emerald-50/90 px-3 py-2.5 text-xs text-emerald-950">
            <Check className="w-4 h-4 text-emerald-700 shrink-0 mt-0.5" />
            <p className="leading-relaxed">
              <span className="font-bold">Pre-Filled Zones &amp; Real KiCad DRC Verified (No Press-B Needed):</span> The exported{' '}
              <span className="font-mono font-semibold">.kicad_pcb</span> already embeds exact KiCad{' '}
              <span className="font-mono">pcbnew.ZONE_FILLER</span>{' '}
              <span className="font-mono">(filled_polygon ...)</span> blocks for Priority-2{' '}
              <span className="font-mono font-semibold">AGND</span> and Priority-1{' '}
              <span className="font-mono font-semibold">GND</span> on <span className="font-mono">B.Cu</span> ({drcSummary.agndPolygonCount + drcSummary.gndPolygonCount} polygons @ 0.0001 mm) and passed real KiCad{' '}
              <span className="font-mono">WriteDRCReport</span> directly from disk with{' '}
              <span className="font-bold">0 DRC violations · 0 unconnected pads · 0 footprint errors</span>. Inspect the verbatim{' '}
              <span className="font-mono font-semibold">KiCad DRC (.rpt)</span> and unscaled{' '}
              <span className="font-mono font-semibold">Watchdog Real-Time (.cir)</span> tabs above.
            </p>
          </div>
        </div>

        <div className="p-3 bg-slate-950 text-slate-100">
          <div className="flex flex-wrap items-center justify-between gap-2 pb-2 mb-2 border-b border-slate-800 text-xs font-mono">
            <span className="text-slate-300">
              {activeExport.filename} ({activeExport.content.split('\n').length} lines)
            </span>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={handleCopy}
                className="inline-flex items-center gap-1 px-2.5 py-1 text-[11px] bg-slate-800 hover:bg-slate-700 text-slate-200 rounded border border-slate-700 cursor-pointer"
              >
                {copied ? <Check className="w-3.5 h-3.5 text-emerald-400" /> : <Copy className="w-3.5 h-3.5" />}
                {copied ? 'Copied' : 'Copy'}
              </button>
              <button
                type="button"
                onClick={() =>
                  triggerTextFileDownload(activeExport.filename, activeExport.content, activeExport.mime)
                }
                className="inline-flex items-center gap-1 px-2.5 py-1 text-[11px] bg-emerald-600 hover:bg-emerald-500 text-white font-semibold rounded cursor-pointer"
              >
                <Download className="w-3.5 h-3.5" />
                Download {activeExport.filename}
              </button>
            </div>
          </div>
          <pre className="text-[11px] font-mono leading-relaxed overflow-auto max-h-72 text-emerald-100/95">
            {(() => {
              const lines = activeExport.content.split('\n');
              if (lines.length <= 400) return activeExport.content;
              return `${lines.slice(0, 320).join('\n')}\n\n... [Preview truncated at 320 of ${lines.length.toLocaleString()} lines — Copy and Download export the complete file]`;
            })()}
          </pre>
        </div>
      </div>

      {/* Consolidated Master BOM Table */}
      <div className="bg-white border border-slate-200 rounded-lg overflow-hidden">
        <div className="px-4 py-3 border-b border-slate-200 bg-slate-50/70 flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-slate-900">
              Master Deduplicated Board-Wide BOM ({stats.smdPartCount} SMD + {stats.thtPartCount} THT Parts · {stats.uniqueSmdReels} SMD Reels)
            </h2>
            <p className="text-xs text-slate-500">
              Unique clash-free RefDes across all 6 subsystems — filter by subsystem or inspect shared Basic reels
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-1 text-[11px] font-mono">
            {['ALL', '01', '02', '03', '04', '05', '06', 'THT'].map((f) => (
              <button
                key={f}
                type="button"
                onClick={() => setSubFilter(f)}
                className={`px-2 py-0.5 rounded border cursor-pointer ${
                  subFilter === f
                    ? 'bg-slate-900 text-white border-slate-900'
                    : 'bg-white text-slate-600 border-slate-200 hover:bg-slate-100'
                }`}
              >
                {f === 'ALL' ? 'All' : f === 'THT' ? 'THT' : `Sub ${f}`}
              </button>
            ))}
          </div>
        </div>

        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs border-collapse">
            <thead>
              <tr className="bg-slate-900 text-white font-mono text-[11px]">
                <th className="px-3 py-2">Unique RefDes</th>
                <th className="px-2 py-2 text-center">Qty</th>
                <th className="px-3 py-2">Value / Tolerance</th>
                <th className="px-2 py-2">Pkg</th>
                <th className="px-2 py-2">LCSC / MPN</th>
                <th className="px-2 py-2">Class</th>
                <th className="px-2 py-2 text-right">Ext €</th>
                <th className="px-3 py-2">Subsystems &amp; Purpose</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-200 font-mono text-[11px]">
              {filteredBom.map((l) => (
                <tr key={l.id} className="hover:bg-slate-50">
                  <td className="px-3 py-1.5 font-bold text-slate-900 max-w-[190px] break-words">
                    {l.designators.join(', ')}
                  </td>
                  <td className="px-2 py-1.5 text-center text-slate-700">{l.designators.length}</td>
                  <td className="px-3 py-1.5">
                    <div className="font-semibold text-slate-900">{l.value}</div>
                    <div className="text-[10px] text-slate-500">{l.tolerance}</div>
                  </td>
                  <td className="px-2 py-1.5 text-slate-600 whitespace-nowrap">{l.shortPkg}</td>
                  <td className="px-2 py-1.5">
                    <div className="font-semibold text-emerald-700">{l.lcsc}</div>
                    <div className="text-[10px] text-slate-600 max-w-[145px] break-all">{l.mpn}</div>
                  </td>
                  <td className="px-2 py-1.5">
                    <span
                      className={`px-1.5 py-0.5 rounded text-[10px] font-semibold border ${
                        l.bomClass === 'Basic'
                          ? 'bg-emerald-50 text-emerald-800 border-emerald-200'
                          : l.bomClass === 'Preferred'
                          ? 'bg-sky-50 text-sky-800 border-sky-300'
                          : l.bomClass === 'Extended'
                          ? 'bg-amber-50 text-amber-800 border-amber-300'
                          : 'bg-slate-100 text-slate-700 border-slate-300'
                      }`}
                    >
                      {l.bomClass}
                    </span>
                  </td>
                  <td className="px-2 py-1.5 text-right text-slate-900">
                    €{(l.designators.length * l.unitCostEur).toFixed(2)}
                  </td>
                  <td className="px-3 py-1.5 font-sans text-slate-700">
                    <span className="font-mono text-[10px] text-slate-500 mr-1.5">[{l.subsystems.join(',')}]</span>
                    {l.purpose}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>

      {/* Unpopulated (DNP) Footprints + Inter-Block Shared Rails */}
      <div className="grid grid-cols-1 xl:grid-cols-2 gap-4">
        <div className="bg-white border border-slate-200 rounded-lg overflow-hidden">
          <div className="px-4 py-3 border-b border-slate-200 bg-slate-50/70">
            <h3 className="text-sm font-semibold text-slate-900">
              Unpopulated (DNP / n.f.) Footprints Kept on PCB (€0.00 Build Cost)
            </h3>
          </div>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs border-collapse">
              <thead>
                <tr className="bg-slate-800 text-white font-mono text-[11px]">
                  <th className="px-3 py-2">Block</th>
                  <th className="px-3 py-2">RefDes</th>
                  <th className="px-3 py-2">Reason Kept Unpopulated</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-200 text-[11.5px]">
                {dnpList.map((d) => (
                  <tr key={d.block} className="hover:bg-slate-50">
                    <td className="px-3 py-2 font-semibold text-slate-900">{d.block}</td>
                    <td className="px-3 py-2 font-mono text-[11px] text-slate-600">{d.refDes}</td>
                    <td className="px-3 py-2 text-slate-600">{d.reason}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>

        <div className="bg-white border border-slate-200 rounded-lg overflow-hidden">
          <div className="px-4 py-3 border-b border-slate-200 bg-slate-50/70">
            <h3 className="text-sm font-semibold text-slate-900">
              Verified Inter-Block Power &amp; Safety Rails (01–06)
            </h3>
          </div>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs border-collapse">
              <thead>
                <tr className="bg-slate-800 text-white font-mono text-[11px]">
                  <th className="px-3 py-2">Net</th>
                  <th className="px-3 py-2">Nominal</th>
                  <th className="px-3 py-2">Hardware Protection</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-200 text-[11.5px]">
                {interNets.map((n) => (
                  <tr key={n.netName} className="hover:bg-slate-50">
                    <td className="px-3 py-2 font-mono font-bold text-blue-800">{n.netName}</td>
                    <td className="px-3 py-2 font-mono text-[11px] text-slate-800">{n.nominalState}</td>
                    <td className="px-3 py-2 text-emerald-900">{n.faultProtection}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      </div>

      {/* Explicit Proposed Changes Register vs. CoSTOS Repo D18 / D25 & Honest Pt1000 Error Budget */}
      <div className="bg-white border border-amber-300 rounded-lg overflow-hidden">
        <div className="px-4 py-3 border-b border-amber-200 bg-amber-50/80 flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <AlertTriangle className="w-4 h-4 text-amber-700 shrink-0" />
            <div>
              <h3 className="text-sm font-semibold text-amber-950">
                Architecture Decisions Register (CoSTOS Repo D18 / D25 / D28 / D29) &amp; Honest Pt1000 Error Budget
              </h3>
              <p className="text-xs text-amber-900/90">
                D18, D25, D28 (8× high-side Pt1000 isolation FETs on All-Pt1000), and D29 (DNP SOD-323 TVS footprints on every Pt1000 wire) are all implemented &amp; SPICE/DRC-verified; remaining 4 intentional deviations are documented below.
              </p>
            </div>
          </div>
          <span className="px-2 py-0.5 rounded text-[11px] font-mono font-bold bg-emerald-100 text-emerald-900 border border-emerald-300">
            4 Matched (D18/D25/D28/D29) · 4 Deviations
          </span>
        </div>

        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs border-collapse">
            <thead>
              <tr className="bg-slate-900 text-white font-mono text-[11px]">
                <th className="px-3 py-2">#</th>
                <th className="px-3 py-2">Baseline Decision</th>
                <th className="px-3 py-2">Locked Hardware State (Rev B/D/E)</th>
                <th className="px-3 py-2">Engineering Reason &amp; Trade-Off</th>
                <th className="px-3 py-2">Revert / Upgrade Path</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-200 text-[11.5px]">
              <tr className="bg-emerald-50/40">
                <td className="px-3 py-2 font-mono font-bold text-emerald-700">1 ✓</td>
                <td className="px-3 py-2 font-semibold text-emerald-950">D25 (REL1 fitted) — MATCHED</td>
                <td className="px-3 py-2 text-slate-700">All REL1 SMD driver parts (Q10–Q12, D6 SS14, D7 Green, R15, R17, R501A/B = 5.0 Ω) + J4 2-pin 3.50 mm THT screw terminal (LCSC C474892) populated by JLCPCB</td>
                <td className="px-3 py-2 text-slate-700">Reuses existing Basic reels (<span className="font-semibold">€0.00 extra feeder fee</span>, +€0.23/bd SMD); active 123.2 mA short limit &amp; Q12 6.20 s WD cutoff verified in SPICE.</td>
                <td className="px-3 py-2 text-slate-600">J4 (KF350-3.5-2P, C474892) is factory-fitted by JLCPCB Standard PCBA — REL1 is ready out of the box.</td>
              </tr>
              <tr className="bg-emerald-50/40">
                <td className="px-3 py-2 font-mono font-bold text-emerald-700">2 ✓</td>
                <td className="px-3 py-2 font-semibold text-emerald-950">D18 (no 5 V eFuse) — MATCHED</td>
                <td className="px-3 py-2 text-slate-700">Foldback eFuse dropped (R601 C15545, Q21, Q22, R603, R605, R606 removed); direct Pi Pins 2/4 → +5V_HAT + 44 µF + 100 nF</td>
                <td className="px-3 py-2 text-slate-700">Saves <span className="font-semibold">−€2.80</span> on eFuse + <span className="font-semibold">−€30.80</span> via Basic reel consolidation (<span className="font-semibold">12 → 1 Extended SMD reel = €2.80</span>, keeping only 0.1% Pt1000 C110774!), removes 90 mV drop (+5V_HAT = 5.045 V, +V_DRV = 9.179 V).</td>
                <td className="px-3 py-2 text-slate-600">Matches D18 directly; zero conflict with repo architecture.</td>
              </tr>
              <tr className="hover:bg-slate-50">
                <td className="px-3 py-2 font-mono font-bold text-amber-800">3</td>
                <td className="px-3 py-2 font-semibold text-slate-900">3.3 V 1-Wire baseline</td>
                <td className="px-3 py-2 text-slate-700">5 V bus with 2N7002 level-shifters + Basic TL431 (C181103) 5.36 V clamps + D34/D35 VDD LEDs (1-Wire Ed. only)</td>
                <td className="px-3 py-2 text-slate-700">Extends DS18B20 cable reach to <span className="font-semibold">40–65 m</span> without DS2482 (+€0.23/bd, €0.00 Extended fee); TL431 tightens +12 V DQ clamp to <span className="font-semibold">5.390 V</span> (below DS18B20 5.5 V max).</td>
                <td className="px-3 py-2 text-slate-600">Omit Q19/Q20 and tie DQ directly to 3.3 V pull-up for &lt;10 m buses.</td>
              </tr>
              <tr className="hover:bg-slate-50">
                <td className="px-3 py-2 font-mono font-bold text-amber-800">4</td>
                <td className="px-3 py-2 font-semibold text-slate-900">Stacking header (D25)</td>
                <td className="px-3 py-2 text-slate-700">Plain 8.5 mm female 2×20 socket (C2977589) + 11 mm M2.5 nylon standoffs (JLCPCB turnkey THT)</td>
                <td className="px-3 py-2 text-slate-700">Fits passive Pi 5 heatsinks cleanly at lower cost (€0.45); factory wave-soldered by JLCPCB Standard PCBA.</td>
                <td className="px-3 py-2 text-slate-600">Drop in a standard 2×20 long-pin stacking header on the same J1 footprint.</td>
              </tr>
              <tr className="hover:bg-slate-50">
                <td className="px-3 py-2 font-mono font-bold text-amber-800">5</td>
                <td className="px-3 py-2 font-semibold text-slate-900">Separate terminals</td>
                <td className="px-3 py-2 text-slate-700">Combined 8-pin J6 (DB125-3.5-8P-GN-S) or 2×8P Dual-Tier (KF2EDGKRM-3.5-2*8P)</td>
                <td className="px-3 py-2 text-slate-700">Deliberately chosen for 0 mm overhang and compact factory-soldered THT terminals (J1, J2, J4, J6); <span className="font-semibold">trade-off:</span> single shared terminal block for field wiring.</td>
                <td className="px-3 py-2 text-slate-600">Split J6 back into individual 2P/3P terminal footprints in KiCad if preferred.</td>
              </tr>
              <tr className="bg-amber-50/50">
                <td className="px-3 py-2 font-mono font-bold text-rose-800">6 (Pt1000)</td>
                <td className="px-3 py-2 font-semibold text-rose-950">D25 MAX31865 (±0.59 K, 3 Ext reels)</td>
                <td className="px-3 py-2 text-slate-800">72 Hz LM393DR2G (C7955) RC ramp + D27/D30 3-pt BIST (6× C110774 0.1% refs = sole Ext reel €2.80; 4× R101A–D Basic 1% C17513) + Basic 10 nF X7R (C1710) + 100 nF 50 V ESD caps + D8/D8B</td>
                <td className="px-3 py-2 text-slate-800">
                  <span className="font-semibold text-rose-900">D27+D30 Accuracy &amp; −50 Ω Rule:</span> Uncalibrated accuracy is set by the <span className="font-semibold">0.1% self-test reference resistors (6× C110774)</span>, NOT by the 1% divider (cancelled to 0.000 K by 3-pt BIST); <span className="font-mono">costos-pt1000</span> subtracts 50.0 Ω (R105A||B, else ~+13 K high). Bench-test on 2× prototype first.
                </td>
                <td className="px-3 py-2 text-slate-700">Order 2× prototype first &amp; bench-test vs MAX31865 (SPI0 stays free on 1-Wire; All-Pt1000 uses GPIO 9/10/11), or select Hybrid in Tab 11.</td>
              </tr>
              <tr className="bg-emerald-50/40">
                <td className="px-3 py-2 font-mono font-bold text-emerald-700">7 ✓</td>
                <td className="px-3 py-2 font-semibold text-emerald-950">D27 (Resistor Tolerances) — MATCHED</td>
                <td className="px-3 py-2 text-slate-700">Both editions: R101A–D (4× 1.00 kΩ = 4.00 kΩ divider top) return to Basic 1% C17513; only the 3-pt BIST references (R102, R116A–C, R103A–B = 6×) use Extended 0.1% C110774 (sole Ext reel = €2.80)</td>
                <td className="px-3 py-2 text-slate-700">Divider top cancels out ratiometrically in every measurement round (<span className="font-semibold">0.000 K</span> error across 1% corners with 3 refs, 0.025 K with 2). Ramp (R106–R111) &amp; 2× 100 Ω guards stay 1% Basic.</td>
                <td className="px-3 py-2 text-slate-600">Standard on both editions per D27.</td>
              </tr>
              <tr className="bg-emerald-50/40">
                <td className="px-3 py-2 font-mono font-bold text-emerald-700">8 ✓</td>
                <td className="px-3 py-2 font-semibold text-emerald-950">D30 (3rd 1.50 kΩ BIST Ref) — MATCHED</td>
                <td className="px-3 py-2 text-slate-700">Both editions: 1.500 kΩ reference (R116A + R116B||R116C, 3× C110774 same reel) + Basic AO3400A Q24 + 10 kΩ R115 (strict one-hot via Pull-DOWN GPIO 16 on 1-Wire / GPIO 11 on All-Pt1000)</td>
                <td className="px-3 py-2 text-slate-700">Eliminates LM393 V_OL (~0.1 V + temp drift) and all 1% ramp-network corners (<span className="font-semibold">−0.026 K</span> vs ngspice-39, <span className="font-semibold">0.000 K</span> over 1% corners, vs up to ~2.6 K with 2 refs). Reuses C110774/C20917/C17414 (€0.00 new fee). Named R116A–C to avoid clash with R112B–H gate PDs.</td>
                <td className="px-3 py-2 text-slate-600">Standard on both editions per D30; supported by costos-pt1000.</td>
              </tr>
              <tr className="bg-emerald-50/40">
                <td className="px-3 py-2 font-mono font-bold text-emerald-700">9 ✓</td>
                <td className="px-3 py-2 font-semibold text-emerald-950">D28 (All-Pt1000 High-Side Isolation) — MATCHED</td>
                <td className="px-3 py-2 text-slate-700">All-Pt1000 ONLY: 8× Basic AO3400A (C20917: Q1S, Q1BS–Q1HS) in series in PTx_A (Source→J6 terminal, Drain→PT1_V_DIV, Gate shared with 3.3 V Q1..Q1H, 0 extra GPIOs)</td>
                <td className="px-3 py-2 text-slate-700">ngspice-39 verified: direct 3.3 V gate drive yields <span className="font-semibold">Rds(on) = 66–81 mΩ nom (+0.02 K) / 119–183 mΩ WC (+0.048 K)</span> (no +5 V level-shift needed!); unselected cable GND-short shifts active channel by <span className="font-semibold">0.32 µV (0.0002 K)</span>. Reuses Basic C20917 (+€0.28/bd, €0.00 fee). <span className="text-amber-900">Caveat:</span> steady +24 V on PTx_A exceeds ±12 V Vgs of that channel FET while Pi/LM393 survive.</td>
                <td className="px-3 py-2 text-slate-600">Standard on All-Pt1000 per D28 (not needed on 1-channel 1-Wire edition).</td>
              </tr>
              <tr className="bg-emerald-50/40">
                <td className="px-3 py-2 font-mono font-bold text-emerald-700">10 ✓</td>
                <td className="px-3 py-2 font-semibold text-emerald-950">D29 (DNP SOD-323 TVS Pads) — MATCHED</td>
                <td className="px-3 py-2 text-slate-700">Both editions: unpopulated (DNP) SOD-323 footprints for PESD24VL1BA (C69324) from every Pt1000 wire to AGND (2× D101A/B on 1-Wire; 16× D101A/B–D108A/B on J6 terminal side of D28 FETs on All-Pt1000)</td>
                <td className="px-3 py-2 text-slate-700">Keeps all 100 nF 50 V Basic caps, 2× 100 Ω guards &amp; D8/D8B intact while adding <span className="font-semibold">€0.00 BOM/PCBA fee</span>; ready for optional hand-soldered surge diodes on long exposed roof cables without a PCB respin.</td>
                <td className="px-3 py-2 text-slate-600">Hand-solder PESD24VL1BA (SOD-323) onto any exposed roof channel if desired.</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
