import * as THREE from 'three';
import { HAT_DIMS, HatEdition, getHatEditionSpec } from '../data/hatLayout';
import { ROUTED_PCB_DATA } from '../../08-FullHat/data/routedPcbData';
import type { SolderMaskColor } from './HatBoardSvg';

export interface PcbTextureSet {
  topColor: THREE.CanvasTexture;
  bottomColor: THREE.CanvasTexture;
  topRoughness: THREE.CanvasTexture;
  bottomRoughness: THREE.CanvasTexture;
  dispose: () => void;
}

interface MaskTheme {
  substrate: string;
  copperUnderMask: string;
  pourUnderMask: string;
  agndPour: string;
  agndBorder: string;
  weaveTint: string;
  silk: string;
}

const MASK_THEMES: Record<SolderMaskColor, MaskTheme> = {
  green: {
    substrate: '#0d4f2c',
    copperUnderMask: '#1b7a47',
    pourUnderMask: '#136137',
    agndPour: '#187544',
    agndBorder: '#0a3a20',
    weaveTint: 'rgba(255, 255, 255, 0.032)',
    silk: '#f8fafc',
  },
  black: {
    substrate: '#171b22',
    copperUnderMask: '#2b3340',
    pourUnderMask: '#1e242e',
    agndPour: '#262e3c',
    agndBorder: '#0d1015',
    weaveTint: 'rgba(255, 255, 255, 0.025)',
    silk: '#f1f5f9',
  },
  blue: {
    substrate: '#113c75',
    copperUnderMask: '#1f5fb0',
    pourUnderMask: '#16498c',
    agndPour: '#1d57a3',
    agndBorder: '#0b274d',
    weaveTint: 'rgba(255, 255, 255, 0.032)',
    silk: '#f8fafc',
  },
};

const TEX_W = 2048;
const TEX_H = Math.round((TEX_W * HAT_DIMS.heightMm) / HAT_DIMS.widthMm); // 1764

function mmToPxX(mm: number): number {
  return (mm / HAT_DIMS.widthMm) * TEX_W;
}

function mmToPxY(mm: number): number {
  return (mm / HAT_DIMS.heightMm) * TEX_H;
}

function mmToPxScale(): number {
  return TEX_W / HAT_DIMS.widthMm;
}

function drawFr4Weave(ctx: CanvasRenderingContext2D, color: string) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.lineWidth = 1;
  const step = 12;
  ctx.beginPath();
  for (let x = 0; x < TEX_W; x += step) {
    ctx.moveTo(x, 0);
    ctx.lineTo(x, TEX_H);
  }
  for (let y = 0; y < TEX_H; y += step) {
    ctx.moveTo(0, y);
    ctx.lineTo(TEX_W, y);
  }
  ctx.stroke();
  ctx.restore();
}

function drawPadRect(
  ctx: CanvasRenderingContext2D,
  rCtx: CanvasRenderingContext2D,
  cxMm: number,
  cyMm: number,
  wMm: number,
  hMm: number,
  rotDeg: number,
  fill: string
) {
  const s = mmToPxScale();
  ctx.save();
  ctx.translate(mmToPxX(cxMm), mmToPxY(cyMm));
  if (rotDeg) ctx.rotate((rotDeg * Math.PI) / 180);
  ctx.fillStyle = fill;
  ctx.fillRect((-wMm * s) / 2, (-hMm * s) / 2, wMm * s, hMm * s);
  ctx.restore();

  rCtx.save();
  rCtx.translate(mmToPxX(cxMm), mmToPxY(cyMm));
  if (rotDeg) rCtx.rotate((rotDeg * Math.PI) / 180);
  rCtx.fillStyle = '#383838'; // shiny metal pad
  rCtx.fillRect((-wMm * s) / 2, (-hMm * s) / 2, wMm * s, hMm * s);
  rCtx.restore();
}

function drawPadCircle(
  ctx: CanvasRenderingContext2D,
  rCtx: CanvasRenderingContext2D,
  cxMm: number,
  cyMm: number,
  outerRMm: number,
  drillRMm: number,
  metalColor: string
) {
  const s = mmToPxScale();
  const px = mmToPxX(cxMm);
  const py = mmToPxY(cyMm);
  ctx.beginPath();
  ctx.arc(px, py, outerRMm * s, 0, Math.PI * 2);
  ctx.fillStyle = metalColor;
  ctx.fill();

  rCtx.beginPath();
  rCtx.arc(px, py, outerRMm * s, 0, Math.PI * 2);
  rCtx.fillStyle = '#363636';
  rCtx.fill();

  if (drillRMm > 0) {
    ctx.beginPath();
    ctx.arc(px, py, drillRMm * s, 0, Math.PI * 2);
    ctx.fillStyle = '#12161c';
    ctx.fill();

    rCtx.beginPath();
    rCtx.arc(px, py, drillRMm * s, 0, Math.PI * 2);
    rCtx.fillStyle = '#d8d8d8';
    rCtx.fill();
  }
}

/**
 * Generates high-resolution (2048x1764) procedural CanvasTextures for both the top (F.Cu + F.SilkS)
 * and bottom (B.Cu AGND/GND pours + tracks + B.SilkS) surfaces of the CoSTOS HAT PCB.
 */
export function createPcbTextures(
  edition: HatEdition,
  maskColor: SolderMaskColor,
  showDnp: boolean,
  maxAnisotropy: number
): PcbTextureSet {
  const theme = MASK_THEMES[maskColor];
  const spec = getHatEditionSpec(edition);
  const routed = ROUTED_PCB_DATA[edition];
  const s = mmToPxScale();

  const topCanvas = document.createElement('canvas');
  topCanvas.width = TEX_W;
  topCanvas.height = TEX_H;
  const topCtx = topCanvas.getContext('2d')!;

  const topRoughCanvas = document.createElement('canvas');
  topRoughCanvas.width = TEX_W;
  topRoughCanvas.height = TEX_H;
  const topRCtx = topRoughCanvas.getContext('2d')!;

  const botCanvas = document.createElement('canvas');
  botCanvas.width = TEX_W;
  botCanvas.height = TEX_H;
  const botCtx = botCanvas.getContext('2d')!;

  const botRoughCanvas = document.createElement('canvas');
  botRoughCanvas.width = TEX_W;
  botRoughCanvas.height = TEX_H;
  const botRCtx = botRoughCanvas.getContext('2d')!;

  // 1. Base solder mask fill + fiberglass weave
  topCtx.fillStyle = theme.substrate;
  topCtx.fillRect(0, 0, TEX_W, TEX_H);
  drawFr4Weave(topCtx, theme.weaveTint);

  // Satin solder mask roughness baseline (matte black slightly rougher than green/blue)
  const maskRoughHex = maskColor === 'black' ? '#9e9e9e' : '#6c6c6c';
  topRCtx.fillStyle = maskRoughHex;
  topRCtx.fillRect(0, 0, TEX_W, TEX_H);

  // Bottom side: GND copper pour everywhere except AGND moat + AGND island!
  botCtx.fillStyle = theme.substrate;
  botCtx.fillRect(0, 0, TEX_W, TEX_H);
  // Priority-1 GND copper pour (inset 0.6 mm from edges)
  botCtx.fillStyle = theme.pourUnderMask;
  botCtx.fillRect(mmToPxX(0.6), mmToPxY(0.6), (HAT_DIMS.widthMm - 1.2) * s, (HAT_DIMS.heightMm - 1.2) * s);

  // Isolation moat around AGND island
  const ag = routed.agndRect;
  botCtx.fillStyle = theme.agndBorder;
  botCtx.fillRect(mmToPxX(ag.x - 0.5), mmToPxY(ag.y - 0.5), (ag.w + 1.0) * s, (ag.h + 1.0) * s);
  // Priority-2 AGND copper pour island
  botCtx.fillStyle = theme.agndPour;
  botCtx.fillRect(mmToPxX(ag.x), mmToPxY(ag.y), ag.w * s, ag.h * s);
  drawFr4Weave(botCtx, theme.weaveTint);

  botRCtx.fillStyle = maskRoughHex;
  botRCtx.fillRect(0, 0, TEX_W, TEX_H);

  // 2. Real routed F.Cu (layer 0) and B.Cu (layer 1) copper segments under solder mask
  topCtx.lineCap = 'round';
  topCtx.lineJoin = 'round';
  botCtx.lineCap = 'round';
  botCtx.lineJoin = 'round';

  topCtx.strokeStyle = theme.copperUnderMask;
  botCtx.strokeStyle = theme.copperUnderMask;

  // Slightly smoother sheen over raised copper traces
  topRCtx.lineCap = 'round';
  topRCtx.strokeStyle = maskColor === 'black' ? '#858585' : '#585858';
  botRCtx.lineCap = 'round';
  botRCtx.strokeStyle = maskColor === 'black' ? '#858585' : '#585858';

  for (let i = 0; i < routed.segments.length; i++) {
    const [, layer, x1, y1, x2, y2, widthMm] = routed.segments[i];
    const lw = Math.max(1.6, widthMm * s * 1.15);
    const px1 = mmToPxX(x1);
    const py1 = mmToPxY(y1);
    const px2 = mmToPxX(x2);
    const py2 = mmToPxY(y2);
    if (layer === 0) {
      topCtx.lineWidth = lw;
      topCtx.beginPath();
      topCtx.moveTo(px1, py1);
      topCtx.lineTo(px2, py2);
      topCtx.stroke();

      topRCtx.lineWidth = lw;
      topRCtx.beginPath();
      topRCtx.moveTo(px1, py1);
      topRCtx.lineTo(px2, py2);
      topRCtx.stroke();
    } else {
      botCtx.lineWidth = lw;
      botCtx.beginPath();
      botCtx.moveTo(px1, py1);
      botCtx.lineTo(px2, py2);
      botCtx.stroke();

      botRCtx.lineWidth = lw;
      botRCtx.beginPath();
      botRCtx.moveTo(px1, py1);
      botRCtx.lineTo(px2, py2);
      botRCtx.stroke();
    }
  }

  // 3. Real stitched vias (480+ vias) on both sides
  const viaMetal = '#c9d1d9';
  for (let i = 0; i < routed.vias.length; i++) {
    const [, vx, vy] = routed.vias[i];
    drawPadCircle(topCtx, topRCtx, vx, vy, 0.28, 0.14, viaMetal);
    drawPadCircle(botCtx, botRCtx, vx, vy, 0.28, 0.14, viaMetal);
  }

  // 4. Component footprints (pads, fiducials, test pads, net-tie, mounting holes)
  const haslSilver = '#d6dde5';
  const enigGold = '#e5bd5a';

  for (const part of routed.parts) {
    const { x, y, rot, pkg, ref } = part;

    if (pkg === 'FID') {
      // 2.0 mm solder mask clearance ring + 1.0 mm bare gold copper fiducial disc
      const px = mmToPxX(x);
      const py = mmToPxY(y);
      topCtx.beginPath();
      topCtx.arc(px, py, 1.0 * s, 0, Math.PI * 2);
      topCtx.fillStyle = '#072a17';
      topCtx.fill();
      drawPadCircle(topCtx, topRCtx, x, y, 0.5, 0, enigGold);
      continue;
    }

    if (pkg === 'TP') {
      drawPadCircle(topCtx, topRCtx, x, y, 0.65, 0, enigGold);
      continue;
    }

    if (pkg === 'NETTIE') {
      drawPadRect(topCtx, topRCtx, x - 0.55, y, 0.7, 0.9, rot, enigGold);
      drawPadRect(topCtx, topRCtx, x + 0.55, y, 0.7, 0.9, rot, enigGold);
      drawPadRect(topCtx, topRCtx, x, y, 1.2, 0.45, rot, theme.copperUnderMask);
      // Bottom side NT1 star-tie bridge highlight
      drawPadRect(botCtx, botRCtx, x, y, 2.2, 0.9, 0, theme.agndPour);
      continue;
    }

    if (pkg === 'JP2') {
      drawPadRect(topCtx, topRCtx, x - 0.7, y, 1.0, 1.6, rot, enigGold);
      drawPadRect(topCtx, topRCtx, x + 0.7, y, 1.0, 1.6, rot, enigGold);
      continue;
    }

    if (pkg === 'MHOLE') {
      drawPadCircle(topCtx, topRCtx, x, y, 2.45, 1.375, haslSilver);
      drawPadCircle(botCtx, botRCtx, x, y, 2.45, 1.375, haslSilver);
      continue;
    }

    if (pkg === 'PI_HDR') {
      // 2x20 2.54 mm THT plated pads (square Pin 1 pad!)
      for (let col = 0; col < 20; col++) {
        const pxMm = x - (19 * 2.54) / 2 + col * 2.54;
        for (let row = 0; row < 2; row++) {
          const pyMm = y + (row === 0 ? 1.27 : -1.27);
          const isPin1 = col === 0 && row === 0;
          if (isPin1) {
            drawPadRect(topCtx, topRCtx, pxMm, pyMm, 1.75, 1.75, 0, enigGold);
            drawPadRect(botCtx, botRCtx, pxMm, pyMm, 1.75, 1.75, 0, enigGold);
            drawPadCircle(topCtx, topRCtx, pxMm, pyMm, 0.52, 0.52, '#12161c');
            drawPadCircle(botCtx, botRCtx, pxMm, pyMm, 0.52, 0.52, '#12161c');
          } else {
            drawPadCircle(topCtx, topRCtx, pxMm, pyMm, 0.88, 0.51, haslSilver);
            drawPadCircle(botCtx, botRCtx, pxMm, pyMm, 0.88, 0.51, haslSilver);
          }
        }
      }
      continue;
    }

    if (pkg === 'TERM_8P' || pkg === 'TERM_2X8P') {
      const pitch = 3.5;
      for (let i = 0; i < 8; i++) {
        const pyMm = y - (7 * pitch) / 2 + i * pitch;
        drawPadCircle(topCtx, topRCtx, x, pyMm, 1.1, 0.65, haslSilver);
        drawPadCircle(botCtx, botRCtx, x, pyMm, 1.1, 0.65, haslSilver);
        if (pkg === 'TERM_2X8P') {
          drawPadCircle(topCtx, topRCtx, x + 2.54, pyMm, 1.05, 0.62, haslSilver);
          drawPadCircle(botCtx, botRCtx, x + 2.54, pyMm, 1.05, 0.62, haslSilver);
        }
      }
      continue;
    }

    if (pkg === 'TERM_3P' || pkg === 'TERM_2P') {
      const pins = pkg === 'TERM_3P' ? 3 : 2;
      const pitch = 3.5;
      for (let i = 0; i < pins; i++) {
        const pxMm = x - ((pins - 1) * pitch) / 2 + i * pitch;
        drawPadCircle(topCtx, topRCtx, pxMm, y, 1.1, 0.65, haslSilver);
        drawPadCircle(botCtx, botRCtx, pxMm, y, 1.1, 0.65, haslSilver);
      }
      continue;
    }

    if (pkg === 'SMD0805' || pkg === 'R0805') {
      const rad = (rot * Math.PI) / 180;
      const dx = Math.cos(rad) * 0.95;
      const dy = Math.sin(rad) * 0.95;
      drawPadRect(topCtx, topRCtx, x - dx, y - dy, 0.9, 1.3, rot, haslSilver);
      drawPadRect(topCtx, topRCtx, x + dx, y + dy, 0.9, 1.3, rot, haslSilver);
      continue;
    }

    if (pkg === 'SMD1206') {
      const rad = (rot * Math.PI) / 180;
      const dx = Math.cos(rad) * 1.5;
      const dy = Math.sin(rad) * 1.5;
      drawPadRect(topCtx, topRCtx, x - dx, y - dy, 1.15, 1.75, rot, haslSilver);
      drawPadRect(topCtx, topRCtx, x + dx, y + dy, 1.15, 1.75, rot, haslSilver);
      continue;
    }

    if (pkg === 'SOD123' || pkg === 'SOD323') {
      const span = pkg === 'SOD123' ? 1.5 : 1.1;
      const rad = (rot * Math.PI) / 180;
      const dx = Math.cos(rad) * span;
      const dy = Math.sin(rad) * span;
      const padColor = pkg === 'SOD323' && !showDnp ? haslSilver : haslSilver;
      drawPadRect(topCtx, topRCtx, x - dx, y - dy, 0.9, 1.15, rot, padColor);
      drawPadRect(topCtx, topRCtx, x + dx, y + dy, 0.9, 1.15, rot, padColor);
      continue;
    }

    if (pkg === 'SMA') {
      const rad = (rot * Math.PI) / 180;
      const dx = Math.cos(rad) * 2.05;
      const dy = Math.sin(rad) * 2.05;
      drawPadRect(topCtx, topRCtx, x - dx, y - dy, 1.6, 1.9, rot, haslSilver);
      drawPadRect(topCtx, topRCtx, x + dx, y + dy, 1.6, 1.9, rot, haslSilver);
      continue;
    }

    if (pkg === 'SOT23') {
      const rad = (rot * Math.PI) / 180;
      const cos = Math.cos(rad);
      const sin = Math.sin(rad);
      const localPads: [number, number][] = [
        [-0.95, 1.05],
        [0.95, 1.05],
        [0, -1.05],
      ];
      for (const [lx, ly] of localPads) {
        drawPadRect(topCtx, topRCtx, x + lx * cos - ly * sin, y + lx * sin + ly * cos, 0.75, 0.95, rot, haslSilver);
      }
      continue;
    }

    if (pkg === 'SOIC8') {
      const rad = (rot * Math.PI) / 180;
      const cos = Math.cos(rad);
      const sin = Math.sin(rad);
      for (let i = 0; i < 4; i++) {
        const ly = -1.905 + i * 1.27;
        for (const lx of [-2.45, 2.45]) {
          drawPadRect(topCtx, topRCtx, x + lx * cos - ly * sin, y + lx * sin + ly * cos, 1.55, 0.65, rot, haslSilver);
        }
      }
      continue;
    }

    // Fallback reference marker (keeps TypeScript happy on ref)
    void ref;
  }

  // Optional DNP footprints (J3 / J5) on front edge
  if (showDnp) {
    // J3 3P DNP
    for (let i = 0; i < 3; i++) {
      const pxMm = 38.8 - 3.5 + i * 3.5;
      drawPadCircle(topCtx, topRCtx, pxMm, 51.8, 1.0, 0.6, haslSilver);
      drawPadCircle(botCtx, botRCtx, pxMm, 51.8, 1.0, 0.6, haslSilver);
    }
    // J5 2P DNP
    for (let i = 0; i < 2; i++) {
      const pxMm = 50.8 - 1.75 + i * 3.5;
      drawPadCircle(topCtx, topRCtx, pxMm, 51.8, 1.0, 0.6, haslSilver);
      drawPadCircle(botCtx, botRCtx, pxMm, 51.8, 1.0, 0.6, haslSilver);
    }
  }

  // 5. Crisp White F.Silkscreen (Title, RefDes, Terminal Wiring Labels, LED Labels, Polarity Marks)
  topCtx.save();
  topCtx.fillStyle = theme.silk;
  topCtx.strokeStyle = theme.silk;
  topCtx.textBaseline = 'middle';

  // Board perimeter silkscreen hairline
  topCtx.lineWidth = 2;
  topCtx.strokeRect(mmToPxX(0.7), mmToPxY(0.7), (HAT_DIMS.widthMm - 1.4) * s, (HAT_DIMS.heightMm - 1.4) * s);

  // Board title block near bottom-right free area / top-left
  topCtx.font = `700 ${Math.round(1.55 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  topCtx.textAlign = 'left';
  topCtx.fillText(spec.silkTitle, mmToPxX(9.2), mmToPxY(49.2));
  topCtx.font = `600 ${Math.round(0.95 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  topCtx.fillText(spec.silkSubtitle, mmToPxX(9.2), mmToPxY(51.1));

  // Terminal wiring labels (real F.SilkS labels requested for production!)
  topCtx.font = `700 ${Math.round(0.88 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  topCtx.textAlign = 'center';
  // J2 PUMP1 wiring label
  topCtx.fillText('PWM  GND  FB', mmToPxX(15.2), mmToPxY(47.2));
  topCtx.fillText('J2 PUMP1', mmToPxX(15.2), mmToPxY(55.0));
  // J4 REL1 wiring label
  topCtx.fillText('+5V  REL', mmToPxX(30.4), mmToPxY(46.0));
  topCtx.fillText('J4 REL1', mmToPxX(30.4), mmToPxY(54.2));

  // J6 Left-edge vertical wiring legend
  topCtx.save();
  topCtx.translate(mmToPxX(edition === 'all_pt1000' ? 10.6 : 9.0), mmToPxY(28.0));
  topCtx.rotate(-Math.PI / 2);
  topCtx.textAlign = 'center';
  topCtx.font = `700 ${Math.round(0.78 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  topCtx.fillText(
    edition === 'all_pt1000'
      ? 'J6: PT1..PT4 (TOP) | PT5..PT8 (BOT)'
      : 'J6: PT1+ PT1- | 5V DQ GND (1W-A) | 5V DQ GND (1W-B)',
    0,
    0
  );
  topCtx.restore();

  // Right-edge status LED legends
  topCtx.textAlign = 'right';
  topCtx.font = `700 ${Math.round(0.85 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  const ledLabels: Array<[string, number]> =
    edition === 'all_pt1000'
      ? [
          ['PWR', 11.6],
          ['WD OK', 16.0],
          ['WD FLT', 20.6],
          ['+V_DRV', 25.0],
          ['PWM', 29.6],
          ['REL1', 42.8],
        ]
      : [
          ['PWR', 11.6],
          ['WD OK', 16.0],
          ['WD FLT', 20.6],
          ['+V_DRV', 25.0],
          ['PWM', 29.6],
          ['1W-A', 34.0],
          ['1W-B', 38.6],
          ['REL1', 42.8],
        ];
  for (const [lbl, ly] of ledLabels) {
    topCtx.fillText(lbl, mmToPxX(59.6), mmToPxY(ly));
  }

  // Key component reference designators & polarity dots on F.SilkS
  topCtx.textAlign = 'center';
  topCtx.font = `700 ${Math.round(0.8 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  for (const part of routed.parts) {
    if (part.pkg === 'SOIC8') {
      // Pin-1 silkscreen dot + RefDes
      topCtx.beginPath();
      topCtx.arc(mmToPxX(part.x - 1.9), mmToPxY(part.y - 2.9), 0.35 * s, 0, Math.PI * 2);
      topCtx.fill();
      topCtx.fillText(part.ref, mmToPxX(part.x), mmToPxY(part.y - 3.6));
    } else if (part.pkg === 'SMA') {
      topCtx.fillText(part.ref, mmToPxX(part.x), mmToPxY(part.y - 1.75));
    } else if (part.pkg === 'TP' || part.pkg === 'FID' || part.pkg === 'NETTIE' || part.pkg === 'JP2') {
      topCtx.fillText(part.ref, mmToPxX(part.x), mmToPxY(part.y - 1.45));
    } else if (
      part.pkg === 'SOT23' &&
      (part.ref === 'Q1' ||
        part.ref === 'Q2' ||
        part.ref === 'Q3' ||
        part.ref === 'Q10' ||
        part.ref === 'Q12' ||
        part.ref === 'Q17' ||
        part.ref === 'Q18' ||
        part.ref === 'Q19' ||
        part.ref === 'Q20' ||
        part.ref === 'D9')
    ) {
      topCtx.fillText(part.ref, mmToPxX(part.x), mmToPxY(part.y - 1.85));
    }
  }

  // Silkscreen roughness slightly matte
  topRCtx.fillStyle = '#c8c8c8';
  topRCtx.fillRect(mmToPxX(9.0), mmToPxY(48.3), 18 * s, 3.6 * s);

  // J1 Pin 1 triangle indicator
  topCtx.beginPath();
  topCtx.moveTo(mmToPxX(7.0), mmToPxY(5.0));
  topCtx.lineTo(mmToPxX(6.1), mmToPxY(4.4));
  topCtx.lineTo(mmToPxX(6.1), mmToPxY(5.6));
  topCtx.closePath();
  topCtx.fill();
  topCtx.restore();

  // 6. Bottom silkscreen (mirrored horizontally on B.Cu so it reads properly when viewed from underneath!)
  botCtx.save();
  botCtx.translate(TEX_W, 0);
  botCtx.scale(-1, 1);
  botCtx.fillStyle = theme.silk;
  botCtx.strokeStyle = 'rgba(248, 250, 252, 0.7)';
  botCtx.lineWidth = 2.5;
  botCtx.setLineDash([12, 8]);
  // Highlight AGND island border on bottom silkscreen (remembering horizontal mirror)
  const mirroredAgX = HAT_DIMS.widthMm - (ag.x + ag.w);
  botCtx.strokeRect(mmToPxX(mirroredAgX), mmToPxY(ag.y), ag.w * s, ag.h * s);
  botCtx.setLineDash([]);

  botCtx.textAlign = 'center';
  botCtx.textBaseline = 'middle';
  botCtx.font = `700 ${Math.round(1.5 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  botCtx.fillText('KELVIN AGND ISLAND', mmToPxX(mirroredAgX + ag.w / 2), mmToPxY(ag.y + ag.h / 2 - 1.2));
  botCtx.font = `600 ${Math.round(0.95 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  botCtx.fillText('Star Tie -> NT1 -> Pi Pin 9/14', mmToPxX(mirroredAgX + ag.w / 2), mmToPxY(ag.y + ag.h / 2 + 1.1));

  botCtx.font = `700 ${Math.round(1.4 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  botCtx.fillText('CoSTOS HAT · B.Cu GND POUR', mmToPxX(HAT_DIMS.widthMm - 43.0), mmToPxY(28.0));
  botCtx.font = `600 ${Math.round(0.95 * s)}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  botCtx.fillText('2-Layer FR4 1.6mm · HASL · KiCad DRC 0/0/0', mmToPxX(HAT_DIMS.widthMm - 43.0), mmToPxY(30.6));
  botCtx.restore();

  const makeTex = (canvas: HTMLCanvasElement, isColor: boolean): THREE.CanvasTexture => {
    const tex = new THREE.CanvasTexture(canvas);
    tex.colorSpace = isColor ? THREE.SRGBColorSpace : THREE.NoColorSpace;
    tex.anisotropy = Math.max(1, maxAnisotropy);
    tex.generateMipmaps = true;
    tex.minFilter = THREE.LinearMipmapLinearFilter;
    tex.magFilter = THREE.LinearFilter;
    tex.needsUpdate = true;
    return tex;
  };

  const topColor = makeTex(topCanvas, true);
  const bottomColor = makeTex(botCanvas, true);
  const topRoughness = makeTex(topRoughCanvas, false);
  const bottomRoughness = makeTex(botRoughCanvas, false);

  return {
    topColor,
    bottomColor,
    topRoughness,
    bottomRoughness,
    dispose: () => {
      topColor.dispose();
      bottomColor.dispose();
      topRoughness.dispose();
      bottomRoughness.dispose();
    },
  };
}
