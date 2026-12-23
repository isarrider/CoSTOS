import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { RoomEnvironment } from 'three/examples/jsm/environments/RoomEnvironment.js';
import { ChevronDown, ChevronUp, Layers, RotateCw, RotateCcw } from 'lucide-react';
import type { HatEdition, PlacedPart } from '../data/hatLayout';
import type { BoardSimState, SolderMaskColor } from './HatBoardSvg';
import { buildHat3DAssembly, Hat3DAssembly, PI_STACK_GAP } from './hat3dBuilder';

export interface HatBoard3DProps {
  edition: HatEdition;
  maskColor: SolderMaskColor;
  boardState: BoardSimState;
  showDnp: boolean;
  selectedPartId: string | null;
  onSelectPart: (part: PlacedPart) => void;
}

type CameraPresetId = 'hero' | 'top' | 'bottom' | 'left' | 'front';

interface CameraPreset {
  id: CameraPresetId;
  label: string;
  position: [number, number, number];
  target: [number, number, number];
}

const CAMERA_PRESETS: ReadonlyArray<CameraPreset> = [
  { id: 'hero', label: '3/4 Hero', position: [52, 58, 72], target: [2, -2, 0] },
  { id: 'top', label: 'Top', position: [0, 96, 10], target: [0, 1, 0] },
  { id: 'bottom', label: 'Bottom (AGND)', position: [-6, -92, -12], target: [0, 0, 0] },
  { id: 'left', label: 'Left (J6)', position: [-92, 30, 8], target: [-6, 4, 0] },
  { id: 'front', label: 'Front (J2)', position: [4, 28, 94], target: [0, -1, 0] },
];

// Module-scope scratch objects to avoid per-frame GC allocations
const _raycaster = new THREE.Raycaster();
const _ndc = new THREE.Vector2();
const _camGoalPos = new THREE.Vector3();
const _camGoalTarget = new THREE.Vector3();

function detectSoftwareWebGL(): boolean {
  try {
    const probe = document.createElement('canvas');
    const gl = probe.getContext('webgl2') || probe.getContext('webgl');
    if (!gl) return true;
    const dbg = gl.getExtension('WEBGL_debug_renderer_info');
    const rendererStr = dbg ? String(gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL)) : '';
    gl.getExtension('WEBGL_lose_context')?.loseContext();
    return /SwiftShader|llvmpipe|Software|Mesa OffScreen/i.test(rendererStr);
  } catch {
    return false;
  }
}

function createContactShadowTexture(): THREE.CanvasTexture {
  const size = 256;
  const c = document.createElement('canvas');
  c.width = size;
  c.height = size;
  const ctx = c.getContext('2d')!;
  const grad = ctx.createRadialGradient(size / 2, size / 2, 18, size / 2, size / 2, size / 2);
  grad.addColorStop(0, 'rgba(2, 6, 23, 0.56)');
  grad.addColorStop(0.55, 'rgba(2, 6, 23, 0.24)');
  grad.addColorStop(1, 'rgba(2, 6, 23, 0)');
  ctx.fillStyle = grad;
  ctx.fillRect(0, 0, size, size);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

export function HatBoard3D({
  edition,
  maskColor,
  boardState,
  showDnp,
  selectedPartId,
  onSelectPart,
}: HatBoard3DProps) {
  const mountRef = useRef<HTMLDivElement | null>(null);

  // Interactive UI controls (minimal, collapsible bottom dock)
  const [activePreset, setActivePreset] = useState<CameraPresetId | null>('hero');
  const [showPi5, setShowPi5] = useState<boolean>(true);
  const [explodePct, setExplodePct] = useState<number>(0);
  const [autoSpin, setAutoSpin] = useState<boolean>(false);
  const [controlsOpen, setControlsOpen] = useState<boolean>(true);
  const [hoveredPart, setHoveredPart] = useState<PlacedPart | null>(null);
  const [contextLost, setContextLost] = useState<boolean>(false);
  const [isSwGl, setIsSwGl] = useState<boolean>(false);

  // Latest React callback & state refs accessible inside imperative WebGL loop
  const onSelectPartRef = useRef(onSelectPart);
  onSelectPartRef.current = onSelectPart;

  const boardStateRef = useRef(boardState);
  boardStateRef.current = boardState;

  const selectedPartIdRef = useRef(selectedPartId);
  selectedPartIdRef.current = selectedPartId;

  const showPi5Ref = useRef(showPi5);
  showPi5Ref.current = showPi5;

  const explodeTargetRef = useRef(explodePct / 100);
  explodeTargetRef.current = explodePct / 100;

  const autoSpinRef = useRef(autoSpin);
  autoSpinRef.current = autoSpin;

  // Imperative scene handles shared across React effects
  const sceneCtxRef = useRef<{
    scene: THREE.Scene;
    camera: THREE.PerspectiveCamera;
    controls: OrbitControls;
    renderer: THREE.WebGLRenderer;
    assembly: Hat3DAssembly | null;
    contactShadow: THREE.Mesh;
    isSoftwareGl: boolean;
    maxAnisotropy: number;
    requestRender: () => void;
    flyToPreset: (preset: CameraPreset) => void;
    cancelCameraTransition: () => void;
  } | null>(null);

  // 1. Mount & lifecycle of WebGLRenderer, Scene, Lights, PMREM Environment, OrbitControls
  useEffect(() => {
    const container = mountRef.current;
    if (!container) return;

    const isSoftwareGl = detectSoftwareWebGL();
    setIsSwGl(isSoftwareGl);

    const width = Math.max(container.clientWidth, 320);
    const height = Math.max(container.clientHeight, 320);

    const renderer = new THREE.WebGLRenderer({
      antialias: !isSoftwareGl,
      powerPreference: 'high-performance',
      alpha: false,
    });
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.12;
    renderer.setPixelRatio(isSoftwareGl ? 1 : Math.min(window.devicePixelRatio || 1, 2));
    renderer.setSize(width, height, false);
    renderer.shadowMap.enabled = !isSoftwareGl;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    renderer.domElement.style.display = 'block';
    renderer.domElement.style.width = '100%';
    renderer.domElement.style.height = '100%';
    renderer.domElement.style.touchAction = 'none';
    container.appendChild(renderer.domElement);

    const maxAnisotropy = Math.min(renderer.capabilities.getMaxAnisotropy(), 8);

    // Scene + deep studio backdrop
    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x0f172a);
    scene.fog = new THREE.Fog(0x0f172a, 210, 460);

    // PMREM Studio IBL for authentic copper/HASL/gold/brushed-aluminum reflections
    const pmrem = new THREE.PMREMGenerator(renderer);
    pmrem.compileEquirectangularShader();
    const roomEnv = new RoomEnvironment();
    const envTarget = pmrem.fromScene(roomEnv, 0.04);
    scene.environment = envTarget.texture;
    scene.environmentIntensity = 0.85;
    roomEnv.dispose();
    pmrem.dispose();

    // 3-point warm/cool studio light rig + under-board inspection fill
    const hemi = new THREE.HemisphereLight(0xdbeafe, 0x1e293b, 0.72);
    scene.add(hemi);

    const keyLight = new THREE.DirectionalLight(0xfff7ed, 2.15);
    keyLight.position.set(48, 86, 54);
    if (!isSoftwareGl) {
      keyLight.castShadow = true;
      keyLight.shadow.mapSize.set(1024, 1024);
      keyLight.shadow.camera.near = 15;
      keyLight.shadow.camera.far = 220;
      const d = 68;
      keyLight.shadow.camera.left = -d;
      keyLight.shadow.camera.right = d;
      keyLight.shadow.camera.top = d;
      keyLight.shadow.camera.bottom = -d;
      keyLight.shadow.bias = -0.0005;
      keyLight.shadow.normalBias = 0.02;
    }
    scene.add(keyLight);

    const rimLight = new THREE.DirectionalLight(0x93c5fd, 0.68);
    rimLight.position.set(-60, 44, -56);
    scene.add(rimLight);

    // Subtle cool under-light so flipping underneath cleanly illuminates B.Cu AGND & J1 socket
    const bottomFill = new THREE.DirectionalLight(0xe0f2fe, 0.82);
    bottomFill.position.set(-28, -68, -22);
    scene.add(bottomFill);

    // Soft studio contact shadow plane underneath stack
    const contactTex = createContactShadowTexture();
    const contactGeo = new THREE.PlaneGeometry(148, 118);
    contactGeo.rotateX(-Math.PI / 2);
    const contactMat = new THREE.MeshBasicMaterial({
      map: contactTex,
      transparent: true,
      depthWrite: false,
    });
    const contactShadow = new THREE.Mesh(contactGeo, contactMat);
    contactShadow.position.set(4, -(PI_STACK_GAP + 4.5), 0);
    scene.add(contactShadow);

    // Camera (36° product-photography lens)
    const camera = new THREE.PerspectiveCamera(36, width / height, 0.5, 600);
    const heroPreset = CAMERA_PRESETS[0];
    camera.position.set(...heroPreset.position);

    // OrbitControls — full 360° orbit including underneath view
    const controls = new OrbitControls(camera, renderer.domElement);
    controls.target.set(...heroPreset.target);
    controls.enableDamping = !isSoftwareGl;
    controls.dampingFactor = 0.075;
    controls.enablePan = true;
    controls.panSpeed = 0.7;
    controls.rotateSpeed = 0.75;
    controls.zoomSpeed = 0.9;
    controls.minDistance = 26;
    controls.maxDistance = 210;
    controls.minPolarAngle = 0.02;
    controls.maxPolarAngle = Math.PI - 0.02;
    controls.autoRotate = false;
    controls.autoRotateSpeed = 1.4;
    controls.update();

    // Animation & render-on-demand state
    let disposed = false;
    let rafId: number | null = null;
    let timerId: number | null = null;
    let inFlight = false;
    let dirty = true;
    let lastTime = performance.now();
    let currentExplode = explodeTargetRef.current;
    let camTransitionActive = false;

    const glCtx = renderer.getContext();

    const afterDraw = (cb: () => void) => {
      if (!isSoftwareGl) {
        cb();
        return;
      }
      if ('fenceSync' in glCtx) {
        const gl2 = glCtx as WebGL2RenderingContext;
        const sync = gl2.fenceSync(gl2.SYNC_GPU_COMMANDS_COMPLETE, 0);
        if (sync) {
          gl2.flush();
          const poll = () => {
            if (disposed) {
              gl2.deleteSync(sync);
              return;
            }
            const status = gl2.clientWaitSync(sync, 0, 0);
            if (status === gl2.TIMEOUT_EXPIRED) {
              timerId = window.setTimeout(poll, 16);
            } else {
              gl2.deleteSync(sync);
              cb();
            }
          };
          timerId = window.setTimeout(poll, 16);
          return;
        }
      }
      timerId = window.setTimeout(cb, 32);
    };

    const requestRender = () => {
      dirty = true;
      if (inFlight || rafId !== null || disposed) return;
      rafId = window.requestAnimationFrame(stepFrame);
    };

    const stepFrame = (now: number) => {
      rafId = null;
      if (disposed) return;

      const dt = Math.min((now - lastTime) / 1000, 0.05);
      lastTime = now;
      dirty = false;

      let stillAnimating = false;

      // Smoothly transition camera to preset when active
      if (camTransitionActive) {
        const lambda = 7.5;
        camera.position.x = THREE.MathUtils.damp(camera.position.x, _camGoalPos.x, lambda, dt);
        camera.position.y = THREE.MathUtils.damp(camera.position.y, _camGoalPos.y, lambda, dt);
        camera.position.z = THREE.MathUtils.damp(camera.position.z, _camGoalPos.z, lambda, dt);
        controls.target.x = THREE.MathUtils.damp(controls.target.x, _camGoalTarget.x, lambda, dt);
        controls.target.y = THREE.MathUtils.damp(controls.target.y, _camGoalTarget.y, lambda, dt);
        controls.target.z = THREE.MathUtils.damp(controls.target.z, _camGoalTarget.z, lambda, dt);

        const posDist = camera.position.distanceTo(_camGoalPos);
        const tgtDist = controls.target.distanceTo(_camGoalTarget);
        if (posDist < 0.08 && tgtDist < 0.08) {
          camera.position.copy(_camGoalPos);
          controls.target.copy(_camGoalTarget);
          camTransitionActive = false;
        } else {
          stillAnimating = true;
        }
      }

      // Smoothly animate exploded stack height & Pi 5 shadow floor
      const assembly = sceneCtxRef.current?.assembly ?? null;
      const targetExplode = explodeTargetRef.current;
      const piVisible = showPi5Ref.current;

      if (Math.abs(currentExplode - targetExplode) > 0.001) {
        currentExplode = THREE.MathUtils.damp(currentExplode, targetExplode, 9, dt);
        if (Math.abs(currentExplode - targetExplode) <= 0.001) {
          currentExplode = targetExplode;
        } else {
          stillAnimating = true;
        }
      }

      if (assembly) {
        assembly.piGroup.visible = piVisible;
        assembly.standoffGroup.visible = piVisible;
        const liftHat = piVisible ? currentExplode * 16.0 : 0;
        const liftStandoff = piVisible ? currentExplode * 4.5 : 0;
        const dropPi = piVisible ? -currentExplode * 4.0 : 0;
        assembly.hatGroup.position.y = liftHat;
        assembly.standoffGroup.position.y = liftStandoff;
        assembly.piGroup.position.y = dropPi;

        const targetShadowY = piVisible ? -(PI_STACK_GAP + 4.2) + dropPi : -10.5;
        contactShadow.position.y = THREE.MathUtils.damp(contactShadow.position.y, targetShadowY, 9, dt);
        if (Math.abs(contactShadow.position.y - targetShadowY) > 0.04) {
          stillAnimating = true;
        }
      }

      controls.autoRotate = !isSoftwareGl && autoSpinRef.current && !camTransitionActive;
      const controlsMoved = controls.update();
      if (controlsMoved || controls.autoRotate) {
        stillAnimating = true;
      }

      inFlight = true;
      renderer.render(scene, camera);

      afterDraw(() => {
        inFlight = false;
        if (disposed) return;
        if (dirty || stillAnimating) {
          requestRender();
        }
      });
    };

    const cancelCameraTransition = () => {
      if (camTransitionActive) {
        camTransitionActive = false;
        setActivePreset(null);
      }
    };

    const flyToPreset = (preset: CameraPreset) => {
      _camGoalPos.set(...preset.position);
      _camGoalTarget.set(...preset.target);
      setActivePreset(preset.id);
      if (isSoftwareGl) {
        camera.position.copy(_camGoalPos);
        controls.target.copy(_camGoalTarget);
        camTransitionActive = false;
        controls.update();
      } else {
        camTransitionActive = true;
      }
      requestRender();
    };

    // Controls events
    const handleControlsStart = () => {
      cancelCameraTransition();
      if (autoSpinRef.current) {
        setAutoSpin(false);
      }
      requestRender();
    };
    const handleControlsChange = () => {
      requestRender();
    };
    controls.addEventListener('start', handleControlsStart);
    controls.addEventListener('change', handleControlsChange);

    // Layer-1 picking (click = select part, throttled hover = tooltip + cursor)
    _raycaster.layers.set(1);
    let downX = 0;
    let downY = 0;
    let lastHoverTime = 0;

    const raycastAtClient = (clientX: number, clientY: number): PlacedPart | null => {
      const assembly = sceneCtxRef.current?.assembly;
      if (!assembly || assembly.pickables.length === 0) return null;
      const rect = renderer.domElement.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return null;
      _ndc.x = ((clientX - rect.left) / rect.width) * 2 - 1;
      _ndc.y = -((clientY - rect.top) / rect.height) * 2 + 1;
      _raycaster.setFromCamera(_ndc, camera);
      const hits = _raycaster.intersectObjects(assembly.pickables, false);
      if (hits.length === 0) return null;
      return (hits[0].object.userData.part as PlacedPart) ?? null;
    };

    const handlePointerDown = (e: PointerEvent) => {
      downX = e.clientX;
      downY = e.clientY;
    };

    const handlePointerUp = (e: PointerEvent) => {
      const dist = Math.hypot(e.clientX - downX, e.clientY - downY);
      if (dist > 5) return; // User orbited/panned, not a click
      const hitPart = raycastAtClient(e.clientX, e.clientY);
      if (hitPart) {
        onSelectPartRef.current(hitPart);
      }
    };

    const handlePointerMove = (e: PointerEvent) => {
      if (e.buttons !== 0) return; // Don't raycast while actively orbiting
      const now = performance.now();
      if (now - lastHoverTime < 55) return;
      lastHoverTime = now;
      const hitPart = raycastAtClient(e.clientX, e.clientY);
      renderer.domElement.style.cursor = hitPart ? 'pointer' : 'grab';
      setHoveredPart((prev) => (prev?.id === hitPart?.id ? prev : hitPart));
    };

    const handlePointerLeave = () => {
      renderer.domElement.style.cursor = 'grab';
      setHoveredPart(null);
    };

    renderer.domElement.style.cursor = 'grab';
    renderer.domElement.addEventListener('pointerdown', handlePointerDown);
    renderer.domElement.addEventListener('pointerup', handlePointerUp);
    renderer.domElement.addEventListener('pointermove', handlePointerMove);
    renderer.domElement.addEventListener('pointerleave', handlePointerLeave);

    // WebGL context loss / restoration safety
    const handleContextLost = (e: Event) => {
      e.preventDefault();
      setContextLost(true);
    };
    const handleContextRestored = () => {
      setContextLost(false);
      requestRender();
    };
    renderer.domElement.addEventListener('webglcontextlost', handleContextLost);
    renderer.domElement.addEventListener('webglcontextrestored', handleContextRestored);

    // Responsive sizing via ResizeObserver
    const ro = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      const w = Math.max(Math.floor(entry.contentRect.width), 280);
      const h = Math.max(Math.floor(entry.contentRect.height), 280);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setSize(w, h, false);
      requestRender();
    });
    ro.observe(container);

    sceneCtxRef.current = {
      scene,
      camera,
      controls,
      renderer,
      assembly: null,
      contactShadow,
      isSoftwareGl,
      maxAnisotropy,
      requestRender,
      flyToPreset,
      cancelCameraTransition,
    };

    requestRender();

    return () => {
      disposed = true;
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      if (timerId !== null) window.clearTimeout(timerId);
      ro.disconnect();
      controls.removeEventListener('start', handleControlsStart);
      controls.removeEventListener('change', handleControlsChange);
      controls.dispose();
      renderer.domElement.removeEventListener('pointerdown', handlePointerDown);
      renderer.domElement.removeEventListener('pointerup', handlePointerUp);
      renderer.domElement.removeEventListener('pointermove', handlePointerMove);
      renderer.domElement.removeEventListener('pointerleave', handlePointerLeave);
      renderer.domElement.removeEventListener('webglcontextlost', handleContextLost);
      renderer.domElement.removeEventListener('webglcontextrestored', handleContextRestored);

      if (sceneCtxRef.current?.assembly) {
        scene.remove(sceneCtxRef.current.assembly.root);
        sceneCtxRef.current.assembly.dispose();
      }
      contactGeo.dispose();
      contactMat.dispose();
      contactTex.dispose();
      envTarget.dispose();
      renderer.dispose();
      if (renderer.domElement.parentNode === container) {
        container.removeChild(renderer.domElement);
      }
      sceneCtxRef.current = null;
    };
  }, []);

  // 2. Rebuild PCB + component assembly when edition, solder mask, or DNP visibility changes (preserving camera!)
  useEffect(() => {
    const ctx = sceneCtxRef.current;
    if (!ctx) return;

    if (ctx.assembly) {
      ctx.scene.remove(ctx.assembly.root);
      ctx.assembly.dispose();
      ctx.assembly = null;
    }

    const nextAssembly = buildHat3DAssembly({
      edition,
      maskColor,
      boardState: boardStateRef.current,
      showDnp,
      maxAnisotropy: ctx.maxAnisotropy,
      isSoftwareGl: ctx.isSoftwareGl,
    });
    nextAssembly.updateSelectedPart(selectedPartIdRef.current);
    nextAssembly.piGroup.visible = showPi5Ref.current;
    nextAssembly.standoffGroup.visible = showPi5Ref.current;

    ctx.scene.add(nextAssembly.root);
    ctx.assembly = nextAssembly;
    ctx.requestRender();
  }, [edition, maskColor, showDnp]);

  // 3. In-place live LED update (zero geometry rebuild)
  useEffect(() => {
    const ctx = sceneCtxRef.current;
    if (!ctx?.assembly) return;
    ctx.assembly.updateLedState(boardState);
    ctx.requestRender();
  }, [boardState]);

  // 4. In-place selected part highlight update
  useEffect(() => {
    const ctx = sceneCtxRef.current;
    if (!ctx?.assembly) return;
    ctx.assembly.updateSelectedPart(selectedPartId);
    ctx.requestRender();
  }, [selectedPartId]);

  // 5. Trigger smooth re-render when Pi 5 stack, explode slider, or spin toggles change
  useEffect(() => {
    sceneCtxRef.current?.requestRender();
  }, [showPi5, explodePct, autoSpin]);

  return (
    <div className="relative w-full h-[520px] sm:h-[560px] rounded-md overflow-hidden border border-slate-800 bg-slate-950 select-none">
      {/* Dedicated empty Three.js WebGL canvas mount */}
      <div ref={mountRef} className="w-full h-full" />

      {/* Top-Left Static Orientation Hint */}
      <div className="pointer-events-none absolute top-3 left-3 px-2.5 py-1 rounded bg-slate-900/90 border border-slate-700/80 text-[11px] font-mono text-slate-300">
        Drag to rotate 360° · Scroll to zoom · Right-drag to pan
      </div>

      {/* Top-Right Hover Readout (only visible while hovering a pickable part) */}
      {hoveredPart && (
        <div className="pointer-events-none absolute top-3 right-3 px-2.5 py-1 rounded bg-slate-900/95 border border-sky-500/70 text-[11px] font-mono text-sky-200">
          <span className="font-bold text-white">{hoveredPart.ref}</span>
          <span className="text-slate-400"> · </span>
          <span>{hoveredPart.value}</span>
          <span className="text-sky-400"> (click to inspect)</span>
        </div>
      )}

      {/* WebGL Context Lost Notice */}
      {contextLost && (
        <div className="absolute inset-0 flex items-center justify-center bg-slate-950/90 text-slate-200 text-xs font-mono">
          WebGL context lost — waiting for browser GPU recovery…
        </div>
      )}

      {/* Bottom Collapsible Control Dock (solid dark surface, zero backdrop-filter) */}
      <div className="absolute bottom-3 left-3 right-3 flex flex-col items-center pointer-events-none">
        <div className="pointer-events-auto max-w-full rounded-md bg-slate-900/95 border border-slate-700 shadow-lg text-slate-200">
          {controlsOpen ? (
            <div className="px-2.5 py-2 flex flex-wrap items-center justify-center gap-x-3 gap-y-2 text-[11px] font-mono">
              {/* Camera Presets */}
              <div className="flex flex-wrap items-center gap-1">
                {CAMERA_PRESETS.map((preset) => (
                  <button
                    key={preset.id}
                    type="button"
                    onClick={() => sceneCtxRef.current?.flyToPreset(preset)}
                    className={`px-2 py-1 rounded border transition-colors cursor-pointer ${
                      activePreset === preset.id
                        ? 'bg-emerald-600 text-white border-emerald-500 font-semibold'
                        : 'bg-slate-800 text-slate-300 border-slate-700 hover:bg-slate-700 hover:text-white'
                    }`}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>

              <span className="hidden sm:inline text-slate-700">|</span>

              {/* Pi 5 Stack Toggle */}
              <button
                type="button"
                onClick={() => {
                  setShowPi5((v) => {
                    if (v) setExplodePct(0);
                    return !v;
                  });
                }}
                className={`inline-flex items-center gap-1 px-2 py-1 rounded border transition-colors cursor-pointer ${
                  showPi5
                    ? 'bg-slate-800 text-emerald-300 border-emerald-600/70'
                    : 'bg-slate-800 text-slate-400 border-slate-700 hover:text-white'
                }`}
              >
                <Layers className="w-3 h-3" />
                {showPi5 ? 'Pi 5: ON' : 'HAT Only'}
              </button>

              {/* Exploded Stack Slider (when Pi 5 mounted) */}
              {showPi5 && (
                <label className="inline-flex items-center gap-1.5 text-slate-300">
                  <span className="text-slate-400">Explode</span>
                  <input
                    type="range"
                    min={0}
                    max={100}
                    step={1}
                    value={explodePct}
                    onChange={(e) => setExplodePct(Number(e.target.value))}
                    className="w-20 accent-emerald-500 cursor-pointer"
                  />
                  <span className="w-8 text-right tabular-nums text-slate-200">{explodePct}%</span>
                </label>
              )}

              {/* Turntable Spin (disabled on software WebGL) */}
              {!isSwGl && (
                <button
                  type="button"
                  onClick={() => setAutoSpin((s) => !s)}
                  className={`inline-flex items-center gap-1 px-2 py-1 rounded border transition-colors cursor-pointer ${
                    autoSpin
                      ? 'bg-sky-600 text-white border-sky-500'
                      : 'bg-slate-800 text-slate-300 border-slate-700 hover:bg-slate-700'
                  }`}
                >
                  <RotateCw className="w-3 h-3" />
                  Spin
                </button>
              )}

              {/* Reset View */}
              <button
                type="button"
                title="Reset camera"
                onClick={() => {
                  setAutoSpin(false);
                  setExplodePct(0);
                  sceneCtxRef.current?.flyToPreset(CAMERA_PRESETS[0]);
                }}
                className="inline-flex items-center gap-1 px-2 py-1 rounded border bg-slate-800 text-slate-300 border-slate-700 hover:bg-slate-700 hover:text-white cursor-pointer"
              >
                <RotateCcw className="w-3 h-3" />
                Reset
              </button>

              {/* Collapse Dock */}
              <button
                type="button"
                onClick={() => setControlsOpen(false)}
                title="Hide 3D controls"
                className="inline-flex items-center gap-0.5 px-1.5 py-1 rounded text-slate-400 hover:text-white cursor-pointer"
              >
                <ChevronDown className="w-3.5 h-3.5" />
              </button>
            </div>
          ) : (
            <button
              type="button"
              onClick={() => setControlsOpen(true)}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 text-[11px] font-mono text-slate-300 hover:text-white cursor-pointer"
            >
              <ChevronUp className="w-3.5 h-3.5" />
              3D Camera &amp; Stack Controls
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
