// Zone fill cache and DRC status for both CoSTOS HAT editions.
// Cleared on 2026-12-22 after modifying D9/D31/D32 (C3113 CJ431 pinout), J1 bottom layers,
// J6 orientation, decoupling capacitors (C104/C21/C301), and F.SilkS reference placement.
// Re-fill B.Cu copper zones (press 'B') and run a fresh DRC inside KiCad before fabrication;
// no stale 2026-12-11 DRC report is presented as current.

import type { HatEdition } from './masterBom';

export interface KicadEditionZoneAndDrc {
  /** Compact polygon rings for Priority-2 AGND B.Cu zone: flat [x0, y0, x1, y1, ...] in 0.0001 mm board-local units */
  agndPolygons: number[][];
  /** Compact polygon rings for Priority-1 GND B.Cu zone: flat [x0, y0, x1, y1, ...] in 0.0001 mm board-local units */
  gndPolygons: number[][];
  /** Status note or verbatim KiCad pcbnew WriteDRCReport output */
  drcReport: string;
  /** Structured summary (null counts / 0 polygons when awaiting fresh KiCad refill & DRC) */
  drcSummary: {
    kicadVersion: string;
    drcViolations: number;
    unconnectedItems: number;
    footprintErrors: number;
    agndPolygonCount: number;
    gndPolygonCount: number;
  };
}

const NOT_RUN_NOTICE = (board: string) =>
  `** DRC report NOT RUN for ${board}.kicad_pcb **\n` +
  `** KiCad (kicad-cli / pcbnew) was not available in the editing environment on 2026-12-22. **\n` +
  `** The previous 2026-12-11 report predates the TL431 (C3113 CJ431) pinout swap, J1 bottom-side move, **\n` +
  `** J6 rotation, C104/C21/C301 relocation/rerouting, and F.SilkS cleanup, and has been removed. **\n` +
  `** Open ${board}.kicad_pcb in KiCad, press B to refill B.Cu zones, and run a fresh DRC before ordering. **\n`;

export const KICAD_FILLED_ZONES_AND_DRC: Record<HatEdition, KicadEditionZoneAndDrc> = {
  onewire: {
    agndPolygons: [],
    gndPolygons: [],
    drcReport: NOT_RUN_NOTICE('CoSTOS_HAT_RevB'),
    drcSummary: {
      kicadVersion: 'not run (refill & run DRC in KiCad)',
      drcViolations: -1,
      unconnectedItems: -1,
      footprintErrors: -1,
      agndPolygonCount: 0,
      gndPolygonCount: 0,
    },
  },
  all_pt1000: {
    agndPolygons: [],
    gndPolygons: [],
    drcReport: NOT_RUN_NOTICE('CoSTOS_HAT_AllPt1000'),
    drcSummary: {
      kicadVersion: 'not run (refill & run DRC in KiCad)',
      drcViolations: -1,
      unconnectedItems: -1,
      footprintErrors: -1,
      agndPolygonCount: 0,
      gndPolygonCount: 0,
    },
  },
};
