import * as THREE from 'three';
import { HAT_DIMS, HatEdition, PlacedPart, getHatEditionSpec } from '../data/hatLayout';
import { ROUTED_PCB_DATA } from '../../08-FullHat/data/routedPcbData';
import type { BoardSimState, SolderMaskColor } from './HatBoardSvg';
import { createPcbTextures } from './hat3dTextures';

export const PCB_THICKNESS = 1.6;
export const PI_STACK_GAP = 11.0; // Standard 11 mm nylon standoffs + 8.5 mm socket + 2.54 mm Pi header base
export const PI_WIDTH = 85.0;
export const PI_HEIGHT = 56.0;

// Coordinate conversion: Board (0..65, 0..56) -> centered Three.js (X, Z) with +Y up
export function boardX(xMm: number): number {
  return xMm - HAT_DIMS.widthMm / 2;
}
export function boardZ(yMm: number): number {
  return yMm - HAT_DIMS.heightMm / 2;
}

export interface LedVisualHandle {
  ref: string;
  colorType: 'green' | 'red';
  lensMat: THREE.MeshPhysicalMaterial;
  haloMesh: THREE.Mesh;
  haloMat: THREE.MeshBasicMaterial;
}

export interface Hat3DAssembly {
  root: THREE.Group;
  hatGroup: THREE.Group;
  standoffGroup: THREE.Group;
  piGroup: THREE.Group;
  pickables: THREE.Object3D[];
  selectionRing: THREE.Mesh;
  leds: LedVisualHandle[];
  updateLedState: (state: BoardSimState) => void;
  updateSelectedPart: (partId: string | null) => void;
  dispose: () => void;
}

function isLedLit3D(ref: string, state: BoardSimState): boolean {
  if (ref === 'D2') return true;
  if (ref === 'D33') return true;
  if (ref === 'D34' || ref === 'D35') return true;
  if (ref === 'D3') return state !== 'wd_trip';
  if (ref === 'D36') return state === 'wd_trip';
  if (ref === 'D12') return state === 'running';
  if (ref === 'D7') return state === 'running';
  return false;
}

const PRECISION_RES_REFS = new Set(['R102', 'R103A', 'R103B', 'R116A', 'R116B', 'R116C']);
const LED_REFS = new Set(['D2', 'D3', 'D36', 'D33', 'D12', 'D34', 'D35', 'D7']);

function createRoundedBoardShape(
  width: number,
  height: number,
  radius: number,
  holes: ReadonlyArray<{ x: number; y: number; r: number }>
): THREE.Shape {
  const hw = width / 2;
  const hh = height / 2;
  const r = radius;
  const shape = new THREE.Shape();
  shape.moveTo(-hw + r, -hh);
  shape.lineTo(hw - r, -hh);
  shape.absarc(hw - r, -hh + r, r, -Math.PI / 2, 0, false);
  shape.lineTo(hw, hh - r);
  shape.absarc(hw - r, hh - r, r, 0, Math.PI / 2, false);
  shape.lineTo(-hw + r, hh);
  shape.absarc(-hw + r, hh - r, r, Math.PI / 2, Math.PI, false);
  shape.lineTo(-hw, -hh + r);
  shape.absarc(-hw + r, -hh + r, r, Math.PI, (3 * Math.PI) / 2, false);

  for (const h of holes) {
    const hole = new THREE.Path();
    hole.absarc(h.x, h.y, h.r, 0, Math.PI * 2, true);
    shape.holes.push(hole);
  }
  return shape;
}

/** Normalize ShapeGeometry UVs so (0..1, 0..1) maps cleanly over (-w/2..w/2, -h/2..h/2) */
function applyPlanarBoardUvs(geo: THREE.BufferGeometry, width: number, height: number, flipV = false) {
  const pos = geo.attributes.position;
  const uvs = new Float32Array(pos.count * 2);
  for (let i = 0; i < pos.count; i++) {
    const x = pos.getX(i);
    const y = pos.getY(i);
    const u = (x + width / 2) / width;
    const vRaw = (y + height / 2) / height;
    uvs[i * 2] = u;
    uvs[i * 2 + 1] = flipV ? 1 - vRaw : vRaw;
  }
  geo.setAttribute('uv', new THREE.BufferAttribute(uvs, 2));
}

function createSoftGlowTexture(colorHex: string): THREE.CanvasTexture {
  const c = document.createElement('canvas');
  c.width = 64;
  c.height = 64;
  const ctx = c.getContext('2d')!;
  const grad = ctx.createRadialGradient(32, 32, 2, 32, 32, 30);
  grad.addColorStop(0, colorHex);
  grad.addColorStop(0.35, colorHex);
  grad.addColorStop(1, 'rgba(0,0,0,0)');
  ctx.fillStyle = grad;
  ctx.fillRect(0, 0, 64, 64);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

/**
 * Builds the complete, millimeter-accurate 3D CoSTOS HAT + optional Raspberry Pi 5 stack.
 * Uses InstancedMesh for repeated SMD components (>150 parts) and composite multi-part
 * groups for hero connectors (J6 8P / 2x8P screw terminal, J2, J4, J1 2x20 header, SOIC-8 ICs, Pi 5).
 */
export function buildHat3DAssembly(params: {
  edition: HatEdition;
  maskColor: SolderMaskColor;
  boardState: BoardSimState;
  showDnp: boolean;
  maxAnisotropy: number;
  isSoftwareGl: boolean;
}): Hat3DAssembly {
  const { edition, maskColor, boardState, showDnp, maxAnisotropy, isSoftwareGl } = params;
  const spec = getHatEditionSpec(edition);
  const routed = ROUTED_PCB_DATA[edition];
  const disposables: Array<{ dispose: () => void }> = [];

  const trackGeo = <T extends THREE.BufferGeometry>(g: T): T => {
    disposables.push(g);
    return g;
  };
  const trackMat = <T extends THREE.Material>(m: T): T => {
    disposables.push(m);
    return m;
  };
  const trackTex = <T extends THREE.Texture>(t: T): T => {
    disposables.push(t);
    return t;
  };

  const root = new THREE.Group();
  const hatGroup = new THREE.Group();
  const standoffGroup = new THREE.Group();
  const piGroup = new THREE.Group();
  root.add(hatGroup, standoffGroup, piGroup);

  const pickables: THREE.Object3D[] = [];
  const partMap = new Map<string, PlacedPart>();
  for (const p of spec.parts) {
    partMap.set(p.id, p);
    partMap.set(p.ref, p);
  }

  // ---- Shared PBR Materials (distinct roughness/metalness contrast) ----
  const matFr4Edge = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xb7a676,
      roughness: 0.78,
      metalness: 0.02,
    })
  );
  const matSolderMetal = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xd8dee6,
      roughness: 0.22,
      metalness: 0.92,
    })
  );
  const matGoldMetal = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xe6bf55,
      roughness: 0.18,
      metalness: 0.96,
    })
  );
  const matSteelScrew = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xc2cbd4,
      roughness: 0.26,
      metalness: 0.9,
    })
  );
  const matIcEpoxy = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x1a1e24,
      roughness: 0.42,
      metalness: 0.05,
    })
  );
  const matResDark = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x1e2229,
      roughness: 0.36,
      metalness: 0.08,
    })
  );
  const matResPrecision = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x1d6a8a, // iconic blue-teal 0.1% thin-film resistor finish
      roughness: 0.32,
      metalness: 0.1,
    })
  );
  const matCapMlcc = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xb48252, // warm tan X7R/X5R MLCC ceramic
      roughness: 0.28,
      metalness: 0.06,
    })
  );
  const matTermGreen = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x15803d, // Degson / Phoenix rising-cage green polyamide
      roughness: 0.48,
      metalness: 0.02,
    })
  );
  const matTermDarkSlot = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x0b1710,
      roughness: 0.85,
      metalness: 0.0,
    })
  );
  const matHeaderBlack = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x16191f,
      roughness: 0.46,
      metalness: 0.04,
    })
  );
  const matNylonWhite = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xe9edf2,
      roughness: 0.55,
      metalness: 0.0,
    })
  );
  const matWhiteCeramic = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xf1f5f9,
      roughness: 0.35,
      metalness: 0.02,
    })
  );
  const matCathodeBand = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xdbe3ec,
      roughness: 0.3,
      metalness: 0.55,
    })
  );

  // ---- 1. HAT PCB SUBSTRATE (65 x 56 x 1.6 mm with 3 mm corners & 4x M2.5 holes) ----
  const textures = createPcbTextures(edition, maskColor, showDnp, maxAnisotropy);
  disposables.push(textures);

  const hatHoles = HAT_DIMS.mountingHoles.map((h) => ({
    x: boardX(h.x),
    // In 2D Shape coordinates before rotateX(PI/2), shape Y maps to -Z or +Z depending on rotation.
    // Let's rotateX(-Math.PI/2) so shape +Y maps to -Z, therefore shape y = -boardZ(h.y)
    y: -boardZ(h.y),
    r: 1.375,
  }));

  const boardShape = createRoundedBoardShape(
    HAT_DIMS.widthMm,
    HAT_DIMS.heightMm,
    HAT_DIMS.cornerRadiusMm,
    hatHoles
  );

  // FR4 core extrusion (Y = 0 to Y = 1.6)
  const coreGeo = trackGeo(
    new THREE.ExtrudeGeometry(boardShape, {
      depth: PCB_THICKNESS,
      bevelEnabled: false,
      curveSegments: 16,
    })
  );
  coreGeo.rotateX(-Math.PI / 2); // now lies on XZ, Y from 0 to +1.6
  const coreMesh = new THREE.Mesh(coreGeo, matFr4Edge);
  coreMesh.castShadow = true;
  coreMesh.receiveShadow = true;
  hatGroup.add(coreMesh);

  // Top textured surface face (Y = PCB_THICKNESS + 0.015)
  const topFaceGeo = trackGeo(new THREE.ShapeGeometry(boardShape, 16));
  applyPlanarBoardUvs(topFaceGeo, HAT_DIMS.widthMm, HAT_DIMS.heightMm, false);
  topFaceGeo.rotateX(-Math.PI / 2);
  const topFaceMat = trackMat(
    new THREE.MeshStandardMaterial({
      map: textures.topColor,
      roughnessMap: textures.topRoughness,
      roughness: 0.88,
      metalness: 0.14,
      polygonOffset: true,
      polygonOffsetFactor: -1,
      polygonOffsetUnits: -1,
    })
  );
  const topFace = new THREE.Mesh(topFaceGeo, topFaceMat);
  topFace.position.y = PCB_THICKNESS + 0.015;
  topFace.receiveShadow = true;
  hatGroup.add(topFace);

  // Bottom textured surface face (Y = -0.015, facing -Y)
  const botFaceGeo = trackGeo(new THREE.ShapeGeometry(boardShape, 16));
  applyPlanarBoardUvs(botFaceGeo, HAT_DIMS.widthMm, HAT_DIMS.heightMm, false);
  botFaceGeo.rotateX(-Math.PI / 2);
  const botFaceMat = trackMat(
    new THREE.MeshStandardMaterial({
      map: textures.bottomColor,
      roughnessMap: textures.bottomRoughness,
      roughness: 0.88,
      metalness: 0.14,
      side: THREE.BackSide,
      polygonOffset: true,
      polygonOffsetFactor: -1,
      polygonOffsetUnits: -1,
    })
  );
  const botFace = new THREE.Mesh(botFaceGeo, botFaceMat);
  botFace.position.y = -0.015;
  botFace.receiveShadow = true;
  hatGroup.add(botFace);

  // ---- 2. COMPOSITE HERO CONNECTORS (J1, J6, J2, J4) ----

  // J1: 2x20 Female Raspberry Pi HAT Socket on BOTTOM (C2977589, 8.5 mm body) + 40 top solder pins
  const buildPiHeader = (xMm: number, yMm: number) => {
    const g = new THREE.Group();
    g.position.set(boardX(xMm), 0, boardZ(yMm));

    // Matte black PBT socket body hanging below board (8.5 mm tall)
    const bodyGeo = trackGeo(new THREE.BoxGeometry(51.4, 8.5, 5.1));
    const body = new THREE.Mesh(bodyGeo, matHeaderBlack);
    body.position.y = -4.25;
    body.castShadow = true;
    body.receiveShadow = true;
    g.add(body);

    // Subtle alignment rim at bottom entry
    const rimGeo = trackGeo(new THREE.BoxGeometry(51.8, 0.7, 5.4));
    const rim = new THREE.Mesh(rimGeo, matHeaderBlack);
    rim.position.y = -0.35;
    g.add(rim);

    // 40 recessed pin sockets (bottom face) + 40 wave-soldered top tips protruding through PCB
    const pinTipGeo = trackGeo(new THREE.CylinderGeometry(0.28, 0.42, 0.85, 8));
    const pinTips = new THREE.InstancedMesh(pinTipGeo, matSolderMetal, 40);
    const sockGeo = trackGeo(new THREE.BoxGeometry(0.95, 0.4, 0.95));
    const sockets = new THREE.InstancedMesh(sockGeo, matGoldMetal, 40);

    const dummy = new THREE.Object3D();
    let idx = 0;
    for (let col = 0; col < 20; col++) {
      const px = -(19 * 2.54) / 2 + col * 2.54;
      for (let row = 0; row < 2; row++) {
        const pz = row === 0 ? 1.27 : -1.27;
        dummy.position.set(px, PCB_THICKNESS + 0.42, pz);
        dummy.rotation.set(0, 0, 0);
        dummy.scale.set(1, 1, 1);
        dummy.updateMatrix();
        pinTips.setMatrixAt(idx, dummy.matrix);

        dummy.position.set(px, -8.35, pz);
        dummy.updateMatrix();
        sockets.setMatrixAt(idx, dummy.matrix);
        idx++;
      }
    }
    pinTips.instanceMatrix.needsUpdate = true;
    pinTips.computeBoundingSphere();
    sockets.instanceMatrix.needsUpdate = true;
    sockets.computeBoundingSphere();
    g.add(pinTips, sockets);

    hatGroup.add(g);
  };

  // Rising-cage green screw terminal block builder (single-tier 3P/2P/8P or dual-tier 2x8P)
  const buildScrewTerminal = (cfg: {
    xMm: number;
    yMm: number;
    pins: number;
    orientation: 'left' | 'front';
    dualTier?: boolean;
  }) => {
    const { xMm, yMm, pins, orientation, dualTier = false } = cfg;
    const pitch = 3.5;
    const length = pins * pitch + 0.8; // e.g. 8P -> 28.8 mm, 3P -> 11.3 mm, 2P -> 7.8 mm
    const depth = dualTier ? 10.0 : 7.8;
    const height = dualTier ? 18.2 : 10.2;

    const g = new THREE.Group();
    g.position.set(boardX(xMm), PCB_THICKNESS, boardZ(yMm));
    // Local axes: +X = along pins, +Z = wire entry face (facing outwards), +Y = height
    if (orientation === 'left') {
      // Wire entry faces -X (Left Edge), pins run along Z
      g.rotation.y = -Math.PI / 2;
    }

    if (dualTier) {
      // Lower tier full depth + stepped upper tier recessed back 3.2 mm
      const lowerBodyGeo = trackGeo(new THREE.BoxGeometry(length, 9.6, depth));
      const lowerBody = new THREE.Mesh(lowerBodyGeo, matTermGreen);
      lowerBody.position.set(0, 4.8, 0);
      lowerBody.castShadow = true;
      lowerBody.receiveShadow = true;
      g.add(lowerBody);

      const upperBodyGeo = trackGeo(new THREE.BoxGeometry(length, 8.6, depth - 3.0));
      const upperBody = new THREE.Mesh(upperBodyGeo, matTermGreen);
      upperBody.position.set(0, 9.6 + 4.3, -1.5);
      upperBody.castShadow = true;
      upperBody.receiveShadow = true;
      g.add(upperBody);
    } else {
      const bodyGeo = trackGeo(new THREE.BoxGeometry(length, height, depth));
      const body = new THREE.Mesh(bodyGeo, matTermGreen);
      body.position.set(0, height / 2, 0);
      body.castShadow = true;
      body.receiveShadow = true;
      g.add(body);

      // Molded top bevel rib
      const ribGeo = trackGeo(new THREE.BoxGeometry(length - 0.6, 0.7, depth - 0.8));
      const rib = new THREE.Mesh(ribGeo, matTermGreen);
      rib.position.set(0, height + 0.25, 0);
      g.add(rib);
    }

    // Per-position wire entries, metallic cage clamps, recessed screw chimneys & slotted screws
    const tiers = dualTier
      ? [
          { yWire: 4.5, yScrew: 9.75, zWire: depth / 2 - 0.3, zScrew: depth / 2 - 1.5 },
          { yWire: 13.6, yScrew: height + 0.05, zWire: depth / 2 - 3.3, zScrew: -1.5 },
        ]
      : [{ yWire: 4.6, yScrew: height + 0.55, zWire: depth / 2 - 0.3, zScrew: 0.2 }];

    const wireHoleGeo = trackGeo(new THREE.BoxGeometry(2.3, 3.1, 0.9));
    const cageGeo = trackGeo(new THREE.BoxGeometry(1.9, 1.5, 0.6));
    const screwHeadGeo = trackGeo(new THREE.CylinderGeometry(1.1, 1.1, 0.45, 14));
    const screwSlotGeo = trackGeo(new THREE.BoxGeometry(1.75, 0.22, 0.32));
    const pinTailGeo = trackGeo(new THREE.CylinderGeometry(0.32, 0.32, 2.3, 8));

    for (let i = 0; i < pins; i++) {
      const lx = -((pins - 1) * pitch) / 2 + i * pitch;
      for (let t = 0; t < tiers.length; t++) {
        const tier = tiers[t];
        // Wire entry opening
        const hole = new THREE.Mesh(wireHoleGeo, matTermDarkSlot);
        hole.position.set(lx, tier.yWire, tier.zWire);
        g.add(hole);

        // Metallic rising cage visible inside wire opening
        const cage = new THREE.Mesh(cageGeo, matSteelScrew);
        cage.position.set(lx, tier.yWire - 0.4, tier.zWire - 0.15);
        g.add(cage);

        // Slotted M2 screw head on top
        const screw = new THREE.Mesh(screwHeadGeo, matSteelScrew);
        screw.position.set(lx, tier.yScrew, tier.zScrew);
        g.add(screw);

        const slot = new THREE.Mesh(screwSlotGeo, matTermDarkSlot);
        slot.position.set(lx, tier.yScrew + 0.18, tier.zScrew);
        slot.rotation.y = (i * 0.45 + t * 0.9) % Math.PI;
        g.add(slot);

        // Bottom solder pin poking under the board
        const pinTail = new THREE.Mesh(pinTailGeo, matSolderMetal);
        pinTail.position.set(lx, -PCB_THICKNESS - 0.45, t === 0 ? 0 : -2.54);
        g.add(pinTail);
      }
    }

    hatGroup.add(g);
  };

  // SOIC-8 composite IC (LM393 U1, U3, U4)
  const buildSoic8 = (xMm: number, yMm: number, rotDeg: number) => {
    const g = new THREE.Group();
    g.position.set(boardX(xMm), PCB_THICKNESS, boardZ(yMm));
    g.rotation.y = (-rotDeg * Math.PI) / 180;

    // Epoxy package body (3.9 x 1.45 x 4.9 mm)
    const bodyGeo = trackGeo(new THREE.BoxGeometry(3.9, 1.35, 4.9));
    const body = new THREE.Mesh(bodyGeo, matIcEpoxy);
    body.position.y = 0.85;
    body.castShadow = true;
    body.receiveShadow = true;
    g.add(body);

    // Pin-1 recessed indicator dot
    const dotGeo = trackGeo(new THREE.CylinderGeometry(0.32, 0.32, 0.08, 12));
    const dot = new THREE.Mesh(dotGeo, matWhiteCeramic);
    dot.position.set(-1.2, 1.54, -1.65);
    g.add(dot);

    // 8 gull-wing metallic leads (4 per side)
    const leadUpperGeo = trackGeo(new THREE.BoxGeometry(0.85, 0.2, 0.42));
    const leadVertGeo = trackGeo(new THREE.BoxGeometry(0.2, 0.65, 0.42));
    const leadFootGeo = trackGeo(new THREE.BoxGeometry(0.7, 0.18, 0.44));

    for (let i = 0; i < 4; i++) {
      const lz = -1.905 + i * 1.27;
      for (const side of [-1, 1]) {
        const u = new THREE.Mesh(leadUpperGeo, matSolderMetal);
        u.position.set(side * 2.1, 0.68, lz);
        const v = new THREE.Mesh(leadVertGeo, matSolderMetal);
        v.position.set(side * 2.45, 0.38, lz);
        const f = new THREE.Mesh(leadFootGeo, matSolderMetal);
        f.position.set(side * 2.68, 0.1, lz);
        g.add(u, v, f);
      }
    }

    hatGroup.add(g);
  };

  // ---- 3. INSTANCED BUCKETS FOR ALL REPEATED SMD PARTS ----
  type InstancePose = { x: number; y: number; rot: number; ref: string };
  const bucketRes0805: InstancePose[] = [];
  const bucketRes0805Prec: InstancePose[] = [];
  const bucketRes1206: InstancePose[] = [];
  const bucketCap0805: InstancePose[] = [];
  const bucketCap1206: InstancePose[] = [];
  const bucketSot23: InstancePose[] = [];
  const bucketSma: InstancePose[] = [];
  const bucketSod123: InstancePose[] = [];
  const bucketSod323: InstancePose[] = [];
  const ledPlacements: InstancePose[] = [];

  for (const part of routed.parts) {
    const { ref, x, y, rot, pkg } = part;

    if (pkg === 'PI_HDR') {
      buildPiHeader(x, y);
      continue;
    }
    if (pkg === 'TERM_8P') {
      buildScrewTerminal({ xMm: x, yMm: y, pins: 8, orientation: 'left', dualTier: false });
      continue;
    }
    if (pkg === 'TERM_2X8P') {
      buildScrewTerminal({ xMm: x, yMm: y, pins: 8, orientation: 'left', dualTier: true });
      continue;
    }
    if (pkg === 'TERM_3P') {
      buildScrewTerminal({ xMm: x, yMm: y, pins: 3, orientation: 'front' });
      continue;
    }
    if (pkg === 'TERM_2P') {
      if (showDnp) {
        buildScrewTerminal({ xMm: x, yMm: y, pins: 2, orientation: 'front' });
      }
      continue;
    }
    if (pkg === 'SOIC8') {
      buildSoic8(x, y, rot);
      continue;
    }
    if (pkg === 'SOT23') {
      bucketSot23.push({ x, y, rot, ref });
      continue;
    }
    if (pkg === 'SMA') {
      bucketSma.push({ x, y, rot, ref });
      continue;
    }
    if (pkg === 'SOD123') {
      bucketSod123.push({ x, y, rot, ref });
      continue;
    }
    if (pkg === 'SOD323') {
      if (showDnp) bucketSod323.push({ x, y, rot, ref });
      continue;
    }
    if (pkg === 'SMD0805' || pkg === 'R0805') {
      if (LED_REFS.has(ref)) {
        ledPlacements.push({ x, y, rot, ref });
      } else if (ref.startsWith('C')) {
        bucketCap0805.push({ x, y, rot, ref });
      } else if (PRECISION_RES_REFS.has(ref)) {
        bucketRes0805Prec.push({ x, y, rot, ref });
      } else {
        bucketRes0805.push({ x, y, rot, ref });
      }
      continue;
    }
    if (pkg === 'SMD1206') {
      if (ref.startsWith('C')) {
        bucketCap1206.push({ x, y, rot, ref });
      } else {
        bucketRes1206.push({ x, y, rot, ref });
      }
      continue;
    }
  }

  // Helper to instantiate composite 2-terminal SMD chips (body + 2 silver end caps)
  const addInstancedChip = (
    items: InstancePose[],
    len: number,
    wid: number,
    hgt: number,
    bodyMat: THREE.Material,
    hasCathodeStripe = false
  ) => {
    if (items.length === 0) return;
    const capLen = len * 0.22;
    const bodyLen = len * 0.62;

    const bodyGeo = trackGeo(new THREE.BoxGeometry(bodyLen, hgt, wid));
    const capGeo = trackGeo(new THREE.BoxGeometry(capLen, hgt * 0.96, wid * 1.03));

    const bodyInst = new THREE.InstancedMesh(bodyGeo, bodyMat, items.length);
    const capInst = new THREE.InstancedMesh(capGeo, matSolderMetal, items.length * 2);
    bodyInst.castShadow = !isSoftwareGl && len >= 2.8;
    bodyInst.receiveShadow = true;

    let bandInst: THREE.InstancedMesh | null = null;
    if (hasCathodeStripe) {
      const bandGeo = trackGeo(new THREE.BoxGeometry(bodyLen * 0.22, hgt * 1.02, wid * 1.02));
      bandInst = new THREE.InstancedMesh(bandGeo, matCathodeBand, items.length);
    }

    const dummy = new THREE.Object3D();
    for (let i = 0; i < items.length; i++) {
      const it = items[i];
      const rad = (-it.rot * Math.PI) / 180;
      const cos = Math.cos(rad);
      const sin = Math.sin(rad);
      const cx = boardX(it.x);
      const cz = boardZ(it.y);
      const cy = PCB_THICKNESS + hgt / 2;

      dummy.position.set(cx, cy, cz);
      dummy.rotation.set(0, rad, 0);
      dummy.scale.set(1, 1, 1);
      dummy.updateMatrix();
      bodyInst.setMatrixAt(i, dummy.matrix);

      const capOff = (len - capLen) / 2;
      for (let sIdx = 0; sIdx < 2; sIdx++) {
        const sign = sIdx === 0 ? -1 : 1;
        dummy.position.set(cx + sign * capOff * cos, cy, cz - sign * capOff * sin);
        dummy.rotation.set(0, rad, 0);
        dummy.updateMatrix();
        capInst.setMatrixAt(i * 2 + sIdx, dummy.matrix);
      }

      if (bandInst) {
        const bOff = -bodyLen * 0.3;
        dummy.position.set(cx + bOff * cos, cy + 0.01, cz - bOff * sin);
        dummy.rotation.set(0, rad, 0);
        dummy.updateMatrix();
        bandInst.setMatrixAt(i, dummy.matrix);
      }
    }

    bodyInst.instanceMatrix.needsUpdate = true;
    bodyInst.computeBoundingSphere();
    capInst.instanceMatrix.needsUpdate = true;
    capInst.computeBoundingSphere();
    hatGroup.add(bodyInst, capInst);
    if (bandInst) {
      bandInst.instanceMatrix.needsUpdate = true;
      bandInst.computeBoundingSphere();
      hatGroup.add(bandInst);
    }
  };

  addInstancedChip(bucketRes0805, 2.0, 1.25, 0.55, matResDark);
  addInstancedChip(bucketRes0805Prec, 2.0, 1.25, 0.58, matResPrecision);
  addInstancedChip(bucketRes1206, 3.2, 1.6, 0.65, matResDark);
  addInstancedChip(bucketCap0805, 2.0, 1.25, 0.95, matCapMlcc);
  addInstancedChip(bucketCap1206, 3.2, 1.6, 1.25, matCapMlcc);
  addInstancedChip(bucketSma, 4.4, 2.5, 2.05, matIcEpoxy, true);
  addInstancedChip(bucketSod123, 3.2, 1.5, 1.05, matIcEpoxy, true);
  addInstancedChip(bucketSod323, 2.2, 1.2, 0.85, matIcEpoxy, true);

  // Instanced SOT-23 transistors (epoxy body + 3 gull-wing pins)
  if (bucketSot23.length > 0) {
    const sotBodyGeo = trackGeo(new THREE.BoxGeometry(2.9, 0.95, 1.35));
    const sotPinGeo = trackGeo(new THREE.BoxGeometry(0.45, 0.25, 0.72));
    const sotBodyInst = new THREE.InstancedMesh(sotBodyGeo, matIcEpoxy, bucketSot23.length);
    const sotPinInst = new THREE.InstancedMesh(sotPinGeo, matSolderMetal, bucketSot23.length * 3);
    sotBodyInst.castShadow = !isSoftwareGl;
    sotBodyInst.receiveShadow = true;

    const dummy = new THREE.Object3D();
    const pinOffsets: [number, number][] = [
      [-0.95, 0.92],
      [0.95, 0.92],
      [0, -0.92],
    ];
    for (let i = 0; i < bucketSot23.length; i++) {
      const it = bucketSot23[i];
      const rad = (-it.rot * Math.PI) / 180;
      const cos = Math.cos(rad);
      const sin = Math.sin(rad);
      const cx = boardX(it.x);
      const cz = boardZ(it.y);

      dummy.position.set(cx, PCB_THICKNESS + 0.52, cz);
      dummy.rotation.set(0, rad, 0);
      dummy.scale.set(1, 1, 1);
      dummy.updateMatrix();
      sotBodyInst.setMatrixAt(i, dummy.matrix);

      for (let p = 0; p < 3; p++) {
        const [lx, lz] = pinOffsets[p];
        dummy.position.set(cx + lx * cos + lz * sin, PCB_THICKNESS + 0.14, cz - lx * sin + lz * cos);
        dummy.rotation.set(0, rad, 0);
        dummy.updateMatrix();
        sotPinInst.setMatrixAt(i * 3 + p, dummy.matrix);
      }
    }
    sotBodyInst.instanceMatrix.needsUpdate = true;
    sotBodyInst.computeBoundingSphere();
    sotPinInst.instanceMatrix.needsUpdate = true;
    sotPinInst.computeBoundingSphere();
    hatGroup.add(sotBodyInst, sotPinInst);
  }

  // ---- 4. LIVE DIAGNOSTIC 0805 LEDs (React live to boardState!) ----
  const greenGlowTex = trackTex(createSoftGlowTexture('rgba(52, 211, 153, 0.95)'));
  const redGlowTex = trackTex(createSoftGlowTexture('rgba(248, 113, 113, 0.95)'));
  const ledBaseGeo = trackGeo(new THREE.BoxGeometry(2.0, 0.35, 1.25));
  const ledCapGeo = trackGeo(new THREE.BoxGeometry(0.38, 0.36, 1.28));
  const ledLensGeo = trackGeo(new THREE.BoxGeometry(1.18, 0.46, 1.0));
  const haloGeo = trackGeo(new THREE.PlaneGeometry(4.4, 4.4));
  haloGeo.rotateX(-Math.PI / 2);

  const leds: LedVisualHandle[] = [];
  for (const it of ledPlacements) {
    const colorType: 'green' | 'red' = it.ref === 'D36' ? 'red' : 'green';
    const g = new THREE.Group();
    g.position.set(boardX(it.x), PCB_THICKNESS, boardZ(it.y));
    g.rotation.y = (-it.rot * Math.PI) / 180;

    const base = new THREE.Mesh(ledBaseGeo, matWhiteCeramic);
    base.position.y = 0.18;
    const capL = new THREE.Mesh(ledCapGeo, matSolderMetal);
    capL.position.set(-0.82, 0.18, 0);
    const capR = new THREE.Mesh(ledCapGeo, matSolderMetal);
    capR.position.set(0.82, 0.18, 0);

    const lensMat = trackMat(
      new THREE.MeshPhysicalMaterial({
        color: colorType === 'red' ? 0xef4444 : 0x22c55e,
        emissive: colorType === 'red' ? 0xff2a2a : 0x22ff66,
        emissiveIntensity: 0.0,
        roughness: 0.12,
        metalness: 0.0,
        clearcoat: 1.0,
      })
    );
    const lens = new THREE.Mesh(ledLensGeo, lensMat);
    lens.position.y = 0.56;

    const haloMat = trackMat(
      new THREE.MeshBasicMaterial({
        map: colorType === 'red' ? redGlowTex : greenGlowTex,
        transparent: true,
        opacity: 0.0,
        depthWrite: false,
        blending: THREE.AdditiveBlending,
      })
    );
    const haloMesh = new THREE.Mesh(haloGeo, haloMat);
    haloMesh.position.y = 0.92;
    haloMesh.renderOrder = 5;

    g.add(base, capL, capR, lens, haloMesh);
    hatGroup.add(g);

    leds.push({ ref: it.ref, colorType, lensMat, haloMesh, haloMat });
  }

  const updateLedState = (st: BoardSimState) => {
    for (const led of leds) {
      const lit = isLedLit3D(led.ref, st);
      led.lensMat.emissiveIntensity = lit ? 2.6 : 0.04;
      led.lensMat.color.setHex(
        lit ? (led.colorType === 'red' ? 0xff6b6b : 0x4ade80) : led.colorType === 'red' ? 0x5c1f1f : 0x1e4a2b
      );
      led.haloMat.opacity = lit ? 0.85 : 0.0;
      led.haloMesh.visible = lit;
    }
  };
  updateLedState(boardState);

  // ---- 5. 4x 11.0 mm WHITE HEX NYLON STANDOFFS + M2.5 SCREWS ----
  const standoffBodyGeo = trackGeo(new THREE.CylinderGeometry(2.75, 2.75, PI_STACK_GAP, 6));
  const screwCapGeo = trackGeo(new THREE.CylinderGeometry(2.15, 2.15, 1.35, 16));
  const screwSlotHGeo = trackGeo(new THREE.BoxGeometry(2.1, 0.25, 0.42));

  for (const h of HAT_DIMS.mountingHoles) {
    const sx = boardX(h.x);
    const sz = boardZ(h.y);

    const hex = new THREE.Mesh(standoffBodyGeo, matNylonWhite);
    hex.position.set(sx, -PI_STACK_GAP / 2, sz);
    hex.castShadow = !isSoftwareGl;
    hex.receiveShadow = true;
    standoffGroup.add(hex);

    // Top M2.5 pan-head screw seated on HAT top
    const topScrew = new THREE.Mesh(screwCapGeo, matSteelScrew);
    topScrew.position.set(sx, PCB_THICKNESS + 0.68, sz);
    const slot1 = new THREE.Mesh(screwSlotHGeo, matTermDarkSlot);
    slot1.position.set(sx, PCB_THICKNESS + 1.34, sz);
    const slot2 = new THREE.Mesh(screwSlotHGeo, matTermDarkSlot);
    slot2.position.set(sx, PCB_THICKNESS + 1.34, sz);
    slot2.rotation.y = Math.PI / 2;
    hatGroup.add(topScrew, slot1, slot2);
  }

  // ---- 6. OPTIONAL RASPBERRY PI 5 BASE BOARD (85 x 56 x 1.6 mm underneath) ----
  const piOffsetX = (PI_WIDTH - HAT_DIMS.widthMm) / 2; // +10 mm right overhang for GbE + Dual USB-A
  const piYTop = -PI_STACK_GAP;

  const piShape = createRoundedBoardShape(PI_WIDTH, PI_HEIGHT, 3.0, []);
  const piBoardGeo = trackGeo(
    new THREE.ExtrudeGeometry(piShape, {
      depth: PCB_THICKNESS,
      bevelEnabled: false,
      curveSegments: 14,
    })
  );
  piBoardGeo.rotateX(-Math.PI / 2);
  const matPiGreen = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x136a3c,
      roughness: 0.52,
      metalness: 0.1,
    })
  );
  const piPcbMesh = new THREE.Mesh(piBoardGeo, matPiGreen);
  piPcbMesh.position.set(piOffsetX, piYTop - PCB_THICKNESS, 0);
  piPcbMesh.castShadow = true;
  piPcbMesh.receiveShadow = true;
  piGroup.add(piPcbMesh);

  // Brushed aluminum metal shells for Pi 5 Ethernet + 2x Dual USB-A (right overhang X = 68..85 mm)
  const matBrushedAl = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0xcbd5e1,
      roughness: 0.24,
      metalness: 0.9,
    })
  );
  const matUsb3Blue = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x1d4ed8,
      roughness: 0.4,
      metalness: 0.05,
    })
  );
  const matHeatsink = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x64748b,
      roughness: 0.36,
      metalness: 0.82,
    })
  );

  // Pi 5 Dual USB 3.0 (top-right), Dual USB 2.0 (mid-right), Gigabit Ethernet (bottom-right)
  const addPiPortShell = (xCenterMm: number, yCenterMm: number, w: number, d: number, h: number, accent?: 'usb3' | 'usb2' | 'eth') => {
    const shell = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(w, h, d)), matBrushedAl);
    shell.position.set(boardX(xCenterMm), piYTop + h / 2, boardZ(yCenterMm));
    shell.castShadow = !isSoftwareGl;
    shell.receiveShadow = true;
    piGroup.add(shell);

    if (accent === 'usb3' || accent === 'usb2') {
      const portMat = accent === 'usb3' ? matUsb3Blue : matHeaderBlack;
      for (const pyOff of [-3.2, 3.2]) {
        const cav = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(0.6, 4.6, 11.2)), matTermDarkSlot);
        cav.position.set(boardX(xCenterMm) + w / 2 - 0.1, piYTop + h / 2 + pyOff, boardZ(yCenterMm));
        const tongue = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(0.8, 1.2, 9.6)), portMat);
        tongue.position.set(boardX(xCenterMm) + w / 2 - 0.05, piYTop + h / 2 + pyOff + 0.6, boardZ(yCenterMm));
        piGroup.add(cav, tongue);
      }
    } else if (accent === 'eth') {
      const cav = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(0.8, 9.2, 11.4)), matTermDarkSlot);
      cav.position.set(boardX(xCenterMm) + w / 2 - 0.1, piYTop + h / 2 + 0.5, boardZ(yCenterMm));
      piGroup.add(cav);
    }
  };

  addPiPortShell(77.2, 11.2, 16.8, 13.8, 14.8, 'usb3');
  addPiPortShell(77.2, 28.5, 16.8, 13.8, 14.8, 'usb2');
  addPiPortShell(76.4, 46.2, 18.2, 15.8, 13.6, 'eth');

  // Pi 5 Low-Profile Finned Passive Heatsink (30 x 26 x 6.0 mm -> leaves 5 mm clear space to HAT!)
  const hsBase = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(30.0, 2.0, 26.0)), matHeatsink);
  hsBase.position.set(boardX(33.0), piYTop + 1.0, boardZ(29.0));
  piGroup.add(hsBase);
  const finGeo = trackGeo(new THREE.BoxGeometry(29.4, 4.0, 0.9));
  for (let f = 0; f < 9; f++) {
    const fin = new THREE.Mesh(finGeo, matHeatsink);
    fin.position.set(boardX(33.0), piYTop + 4.0, boardZ(17.5 + f * 2.85));
    fin.castShadow = !isSoftwareGl;
    piGroup.add(fin);
  }

  // Pi 5 2x20 Male GPIO Pin Header (2.54 mm plastic base + 40 gold pins rising into HAT J1)
  const piHdrBase = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(50.8, 2.54, 5.08)), matHeaderBlack);
  piHdrBase.position.set(boardX(32.5), piYTop + 1.27, boardZ(3.5));
  piGroup.add(piHdrBase);

  const malePinGeo = trackGeo(new THREE.BoxGeometry(0.62, 8.6, 0.62));
  const malePins = new THREE.InstancedMesh(malePinGeo, matGoldMetal, 40);
  const pDummy = new THREE.Object3D();
  let pIdx = 0;
  for (let col = 0; col < 20; col++) {
    const px = boardX(32.5) - (19 * 2.54) / 2 + col * 2.54;
    for (let row = 0; row < 2; row++) {
      const pz = boardZ(3.5) + (row === 0 ? 1.27 : -1.27);
      pDummy.position.set(px, piYTop + 2.54 + 4.3, pz);
      pDummy.rotation.set(0, 0, 0);
      pDummy.scale.set(1, 1, 1);
      pDummy.updateMatrix();
      malePins.setMatrixAt(pIdx++, pDummy.matrix);
    }
  }
  malePins.instanceMatrix.needsUpdate = true;
  malePins.computeBoundingSphere();
  piGroup.add(malePins);

  // Pi 5 Front-edge USB-C power & dual micro-HDMI shells
  const usbc = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(9.0, 3.2, 7.2)), matBrushedAl);
  usbc.position.set(boardX(11.2), piYTop + 1.6, boardZ(53.2));
  const hdmi1 = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(6.5, 3.0, 6.2)), matBrushedAl);
  hdmi1.position.set(boardX(25.8), piYTop + 1.5, boardZ(53.4));
  const hdmi2 = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(6.5, 3.0, 6.2)), matBrushedAl);
  hdmi2.position.set(boardX(39.4), piYTop + 1.5, boardZ(53.4));
  piGroup.add(usbc, hdmi1, hdmi2);

  // ---- 7. RAYCASTING PICK PROXIES (Layer 1) + SELECTION HIGHLIGHT FRAME ----
  const pickMat = trackMat(new THREE.MeshBasicMaterial({ visible: false }));
  const routedLookup = new Map(routed.parts.map((p) => [p.ref, p]));
  const partCenters = new Map<string, { x: number; z: number; w: number; d: number; y: number }>();

  for (const part of spec.parts) {
    if (part.isDnp && !showDnp && part.id !== 'J4') continue;
    // Prefer exact routed coordinates when available so picking matches the 3D mesh 1:1
    const rp = routedLookup.get(part.id) ?? routedLookup.get(part.ref);
    const px = rp ? rp.x : part.x;
    const py = rp ? rp.y : part.y;

    let h = 1.6;
    let yCenter = PCB_THICKNESS + 0.8;
    if (part.kind === 'pi_header') {
      h = 10.5;
      yCenter = -3.4;
    } else if (part.kind === 'terminal_left_dual_fixed') {
      h = 18.5;
      yCenter = PCB_THICKNESS + 9.25;
    } else if (part.kind === 'terminal_left_8p_fixed' || part.kind === 'terminal_bottom' || part.id === 'J4') {
      h = 10.5;
      yCenter = PCB_THICKNESS + 5.25;
    } else if (part.kind === 'ic_soic8') {
      h = 2.0;
      yCenter = PCB_THICKNESS + 1.0;
    }

    const boxW = Math.max(part.w, 2.4);
    const boxD = Math.max(part.h, 2.4);
    const proxy = new THREE.Mesh(trackGeo(new THREE.BoxGeometry(boxW, h, boxD)), pickMat);
    proxy.position.set(boardX(px), yCenter, boardZ(py));
    proxy.layers.set(1);
    proxy.userData.part = part;
    hatGroup.add(proxy);
    pickables.push(proxy);
    partCenters.set(part.id, { x: boardX(px), z: boardZ(py), w: boxW + 1.2, d: boxD + 1.2, y: PCB_THICKNESS + 0.14 });
  }

  // Crisp glowing selection ring around currently selected part
  const ringGeo = trackGeo(new THREE.PlaneGeometry(1, 1));
  ringGeo.rotateX(-Math.PI / 2);
  const ringCanvas = document.createElement('canvas');
  ringCanvas.width = 128;
  ringCanvas.height = 128;
  const rCtx = ringCanvas.getContext('2d')!;
  rCtx.strokeStyle = '#38bdf8';
  rCtx.lineWidth = 10;
  rCtx.strokeRect(8, 8, 112, 112);
  rCtx.fillStyle = 'rgba(56, 189, 248, 0.14)';
  rCtx.fillRect(12, 12, 104, 104);
  const ringTex = trackTex(new THREE.CanvasTexture(ringCanvas));
  ringTex.colorSpace = THREE.SRGBColorSpace;

  const selectionRingMat = trackMat(
    new THREE.MeshBasicMaterial({
      map: ringTex,
      transparent: true,
      depthWrite: false,
      side: THREE.DoubleSide,
    })
  );
  const selectionRing = new THREE.Mesh(ringGeo, selectionRingMat);
  selectionRing.renderOrder = 10;
  selectionRing.visible = false;
  hatGroup.add(selectionRing);

  const updateSelectedPart = (partId: string | null) => {
    if (!partId) {
      selectionRing.visible = false;
      return;
    }
    const info = partCenters.get(partId);
    if (!info) {
      selectionRing.visible = false;
      return;
    }
    selectionRing.position.set(info.x, info.y, info.z);
    selectionRing.scale.set(info.w, 1, info.d);
    selectionRing.visible = true;
  };

  return {
    root,
    hatGroup,
    standoffGroup,
    piGroup,
    pickables,
    selectionRing,
    leds,
    updateLedState,
    updateSelectedPart,
    dispose: () => {
      for (const d of disposables) d.dispose();
    },
  };
}
