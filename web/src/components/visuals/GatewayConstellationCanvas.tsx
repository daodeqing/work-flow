import { useEffect, useMemo, useRef, useState } from 'react';
import { prefersReducedMotion } from '../ui/motion';

export interface ConstellationNode {
  id: string;
  label?: string;
  weight?: number;
  tone?: 'accent' | 'secondary' | 'ok' | 'warn' | 'err';
}

export interface ConstellationPalette {
  surface: string;
  accent: string;
  secondary: string;
  ok: string;
  warn: string;
  err: string;
  textMuted: string;
  isDark?: boolean;
}

export interface GatewayConstellationCanvasProps {
  nodes: ConstellationNode[];
  palette: ConstellationPalette;
  activePulseKey?: number;
  heightClassName?: string;
  testId?: string;
  ariaLabel?: string;
}

function probeWebGLSupport(): boolean {
  try {
    const probe = document.createElement('canvas');
    const gl =
      probe.getContext('webgl2', { failIfMajorPerformanceCaveat: false }) ||
      probe.getContext('webgl', { failIfMajorPerformanceCaveat: false });
    if (!gl) return false;
    (gl as WebGLRenderingContext).getExtension('WEBGL_lose_context')?.loseContext();
    return true;
  } catch {
    return false;
  }
}

const FALLBACK_NODES: ConstellationNode[] = [
  { id: 'core-a', weight: 1, tone: 'accent' },
  { id: 'core-b', weight: 0.8, tone: 'ok' },
  { id: 'core-c', weight: 0.7, tone: 'secondary' },
];

function toneColor(tone: ConstellationNode['tone'], palette: ConstellationPalette): string {
  switch (tone) {
    case 'ok':
      return palette.ok;
    case 'warn':
      return palette.warn;
    case 'err':
      return palette.err;
    case 'secondary':
      return palette.secondary;
    case 'accent':
    default:
      return palette.accent;
  }
}

export function GatewayConstellationCanvas({
  nodes,
  palette,
  activePulseKey = 0,
  heightClassName = 'h-[112px]',
  testId = 'gateway-constellation-canvas',
  ariaLabel = 'Topology constellation',
}: GatewayConstellationCanvasProps) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const pointerRef = useRef({ x: 0, y: 0, targetX: 0, targetY: 0 });
  const pulseRef = useRef(0);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [reduced, setReduced] = useState(() => prefersReducedMotion());
  const [webglReady] = useState(() => probeWebGLSupport());
  const [contextLost, setContextLost] = useState(false);

  useEffect(() => {
    if (activePulseKey > 0) {
      pulseRef.current = 1;
    }
  }, [activePulseKey]);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    const onChange = () => setReduced(mq.matches);
    mq.addEventListener?.('change', onChange);
    return () => mq.removeEventListener?.('change', onChange);
  }, []);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const measure = () => {
      const rect = el.getBoundingClientRect();
      const w = Math.max(1, Math.round(rect.width));
      const h = Math.max(1, Math.round(rect.height));
      setSize((prev) => (prev.width === w && prev.height === h ? prev : { width: w, height: h }));
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const nodesKey = nodes
    .slice(0, 12)
    .map((n) => `${n.id}:${n.weight ?? ''}:${n.tone ?? ''}`)
    .join('|');

  const normalizedNodes = useMemo<ConstellationNode[]>(() => {
    if (nodes.length === 0) return FALLBACK_NODES;
    return nodes.slice(0, 12).map((n) => ({
      id: n.id,
      label: n.label,
      weight: n.weight,
      tone: n.tone,
    }));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [nodesKey]);

  // 3D WebGL path (lazy-loaded only when probe succeeds)
  useEffect(() => {
    if (!webglReady || contextLost || size.width < 4 || size.height < 4) return;
    const canvas = canvasRef.current;
    if (!canvas) return;

    let disposed = false;
    let rafId = 0;
    let renderer: import('three').WebGLRenderer | null = null;
    const geometries: Array<{ dispose: () => void }> = [];
    const materials: Array<{ dispose: () => void }> = [];

    const onContextLost = (e: Event) => {
      e.preventDefault();
      if (!disposed) setContextLost(true);
    };
    canvas.addEventListener('webglcontextlost', onContextLost);

    void import('three')
      .then((THREE) => {
        if (disposed) return;
        try {
          renderer = new THREE.WebGLRenderer({
            canvas,
            alpha: true,
            antialias: true,
            powerPreference: 'low-power',
          });
        } catch {
          if (!disposed) setContextLost(true);
          return;
        }

        const dpr = Math.min(window.devicePixelRatio || 1, 2);
        renderer.setPixelRatio(dpr);
        renderer.setSize(size.width, size.height, false);

        const scene = new THREE.Scene();
        const camera = new THREE.PerspectiveCamera(42, size.width / size.height, 0.1, 100);
        camera.position.set(0, 0, 5.2);

        const rootGroup = new THREE.Group();
        scene.add(rootGroup);

        // Central faceted core
        const coreGeo = new THREE.IcosahedronGeometry(0.76, 1);
        geometries.push(coreGeo);
        const wireGeo = new THREE.WireframeGeometry(coreGeo);
        geometries.push(wireGeo);
        const coreMat = new THREE.LineBasicMaterial({
          color: new THREE.Color(palette.accent),
          transparent: true,
          opacity: palette.isDark ? 0.52 : 0.42,
        });
        materials.push(coreMat);
        const coreWire = new THREE.LineSegments(wireGeo, coreMat);
        rootGroup.add(coreWire);

        // Inner core glow sphere
        const innerGeo = new THREE.OctahedronGeometry(0.38, 0);
        geometries.push(innerGeo);
        const innerMat = new THREE.MeshBasicMaterial({
          color: new THREE.Color(palette.secondary),
          wireframe: true,
          transparent: true,
          opacity: palette.isDark ? 0.5 : 0.36,
        });
        materials.push(innerMat);
        const innerMesh = new THREE.Mesh(innerGeo, innerMat);
        rootGroup.add(innerMesh);

        // Orbital rings
        const ringGeo = new THREE.RingGeometry(1.55, 1.57, 48);
        geometries.push(ringGeo);
        const ringMat = new THREE.MeshBasicMaterial({
          color: new THREE.Color(palette.textMuted),
          side: THREE.DoubleSide,
          transparent: true,
          opacity: palette.isDark ? 0.22 : 0.18,
        });
        materials.push(ringMat);
        const ringMesh = new THREE.Mesh(ringGeo, ringMat);
        ringMesh.rotation.x = Math.PI * 0.38;
        ringMesh.rotation.y = 0.22;
        rootGroup.add(ringMesh);

        // Satellite nodes & connector lines
        const count = normalizedNodes.length;
        const linePositions = new Float32Array(count * 6);
        const nodeMeshes: Array<{
          mesh: import('three').Mesh;
          baseAngle: number;
          radius: number;
          yAmp: number;
          speed: number;
        }> = [];
        const nodeGeo = new THREE.SphereGeometry(0.085, 12, 12);
        geometries.push(nodeGeo);

        normalizedNodes.forEach((n, idx) => {
          const angle = (idx / count) * Math.PI * 2;
          const radius = 1.45 + (idx % 3) * 0.42;
          const yAmp = ((idx % 2 === 0 ? 1 : -1) * 0.28) * Math.max(0.4, n.weight ?? 0.7);
          const nodeMat = new THREE.MeshBasicMaterial({
            color: new THREE.Color(toneColor(n.tone, palette)),
            transparent: true,
            opacity: 0.92,
          });
          materials.push(nodeMat);
          const mesh = new THREE.Mesh(nodeGeo, nodeMat);
          const px = Math.cos(angle) * radius;
          const py = Math.sin(angle) * 0.48 + yAmp;
          const pz = Math.sin(angle) * 0.55;
          mesh.position.set(px, py, pz);
          const scale = 0.75 + Math.min(1, n.weight ?? 0.6) * 0.65;
          mesh.scale.setScalar(scale);
          rootGroup.add(mesh);
          nodeMeshes.push({ mesh, baseAngle: angle, radius, yAmp, speed: 0.18 + (idx % 3) * 0.04 });

          linePositions[idx * 6] = 0;
          linePositions[idx * 6 + 1] = 0;
          linePositions[idx * 6 + 2] = 0;
          linePositions[idx * 6 + 3] = px;
          linePositions[idx * 6 + 4] = py;
          linePositions[idx * 6 + 5] = pz;
        });

        const lineGeo = new THREE.BufferGeometry();
        lineGeo.setAttribute('position', new THREE.BufferAttribute(linePositions, 3));
        geometries.push(lineGeo);
        const lineMat = new THREE.LineBasicMaterial({
          color: new THREE.Color(palette.accent),
          transparent: true,
          opacity: palette.isDark ? 0.26 : 0.2,
        });
        materials.push(lineMat);
        const connectors = new THREE.LineSegments(lineGeo, lineMat);
        rootGroup.add(connectors);

        let lastTime = performance.now();
        let elapsed = 0;

        const renderFrame = (now: number) => {
          if (disposed || !renderer) return;
          const dt = Math.min(0.05, Math.max(0, (now - lastTime) / 1000));
          lastTime = now;

          if (!reduced && !document.hidden) {
            elapsed += dt;
            pulseRef.current = Math.max(0, pulseRef.current - dt * 1.4);
          }

          const ptr = pointerRef.current;
          ptr.x += (ptr.targetX - ptr.x) * 0.12;
          ptr.y += (ptr.targetY - ptr.y) * 0.12;

          const pulseBoost = 1 + pulseRef.current * 0.14;
          coreWire.rotation.y = elapsed * 0.28 + ptr.x * 0.35;
          coreWire.rotation.x = elapsed * 0.14 + ptr.y * 0.25;
          coreWire.scale.setScalar(pulseBoost);
          innerMesh.rotation.y = -elapsed * 0.38;
          ringMesh.rotation.z = elapsed * 0.12;

          const posAttr = lineGeo.getAttribute('position') as import('three').BufferAttribute;
          nodeMeshes.forEach((entry, idx) => {
            const a = entry.baseAngle + elapsed * entry.speed;
            const px = Math.cos(a) * entry.radius;
            const py = Math.sin(a) * 0.45 + entry.yAmp;
            const pz = Math.sin(a) * 0.55;
            entry.mesh.position.set(px, py, pz);
            posAttr.setXYZ(idx * 2 + 1, px, py, pz);
          });
          posAttr.needsUpdate = true;

          rootGroup.rotation.y = ptr.x * 0.18;
          rootGroup.rotation.x = ptr.y * 0.12;
          renderer.render(scene, camera);

          if (!reduced) {
            rafId = window.requestAnimationFrame(renderFrame);
          }
        };

        renderFrame(performance.now());
      })
      .catch(() => {
        if (!disposed) setContextLost(true);
      });

    return () => {
      disposed = true;
      canvas.removeEventListener('webglcontextlost', onContextLost);
      if (rafId) window.cancelAnimationFrame(rafId);
      geometries.forEach((g) => g.dispose());
      materials.forEach((m) => m.dispose());
      renderer?.dispose();
    };
  }, [webglReady, contextLost, size.width, size.height, palette, reduced, normalizedNodes]);

  // 2D Canvas fallback path (headless CI / WebGL-disabled / context-lost)
  useEffect(() => {
    if ((webglReady && !contextLost) || size.width < 4 || size.height < 4) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    canvas.width = Math.round(size.width * dpr);
    canvas.height = Math.round(size.height * dpr);

    let disposed = false;
    let rafId = 0;
    let phase = 0;
    let lastTime = performance.now();

    const draw = (now: number) => {
      if (disposed) return;
      const dt = Math.min(0.05, Math.max(0, (now - lastTime) / 1000));
      lastTime = now;
      if (!reduced && !document.hidden) {
        phase += dt * 0.55;
        pulseRef.current = Math.max(0, pulseRef.current - dt * 1.4);
      }

      const ptr = pointerRef.current;
      ptr.x += (ptr.targetX - ptr.x) * 0.14;
      ptr.y += (ptr.targetY - ptr.y) * 0.14;

      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, size.width, size.height);

      const cx = size.width * 0.5 + ptr.x * 12;
      const cy = size.height * 0.5 + ptr.y * 6;
      const rx = Math.max(44, Math.min(size.width * 0.36, 220));
      const ry = Math.max(20, size.height * 0.34);

      // Ambient core glow
      const safeAlpha = (color: string, hexAlpha: string, fallbackRgba: string) =>
        /^#[0-9a-f]{6}$/i.test(color.trim()) ? `${color.trim()}${hexAlpha}` : fallbackRgba;
      const glow = ctx.createRadialGradient(cx, cy, 4, cx, cy, Math.max(rx * 0.85, 64));
      glow.addColorStop(0, safeAlpha(palette.accent, '26', 'rgba(37,99,235,0.15)'));
      glow.addColorStop(0.55, safeAlpha(palette.secondary, '12', 'rgba(8,145,178,0.07)'));
      glow.addColorStop(1, 'transparent');
      ctx.fillStyle = glow;
      ctx.fillRect(0, 0, size.width, size.height);

      // Orbital ellipse rings
      ctx.strokeStyle = palette.textMuted;
      ctx.globalAlpha = palette.isDark ? 0.24 : 0.18;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.ellipse(cx, cy, rx, ry, 0.08, 0, Math.PI * 2);
      ctx.stroke();

      ctx.beginPath();
      ctx.ellipse(cx, cy, rx * 0.62, ry * 0.68, -0.1, 0, Math.PI * 2);
      ctx.stroke();

      // Core node
      const coreRadius = 6 + pulseRef.current * 2.5;
      ctx.globalAlpha = 0.9;
      ctx.fillStyle = palette.accent;
      ctx.beginPath();
      ctx.arc(cx, cy, coreRadius, 0, Math.PI * 2);
      ctx.fill();

      // Constellation nodes & Bezier arcs
      const count = normalizedNodes.length;
      normalizedNodes.forEach((n, idx) => {
        const angle = (idx / count) * Math.PI * 2 + phase * (0.65 + (idx % 3) * 0.12);
        const ringScale = idx % 2 === 0 ? 1 : 0.68;
        const nx = cx + Math.cos(angle) * rx * ringScale;
        const ny = cy + Math.sin(angle) * ry * ringScale;
        const color = toneColor(n.tone, palette);

        ctx.globalAlpha = palette.isDark ? 0.3 : 0.22;
        ctx.strokeStyle = color;
        ctx.lineWidth = 1.15;
        ctx.beginPath();
        ctx.moveTo(cx, cy);
        ctx.quadraticCurveTo((cx + nx) * 0.5, cy * 0.85 + ny * 0.15, nx, ny);
        ctx.stroke();

        const dotR = 3.2 + Math.min(1, n.weight ?? 0.6) * 2.6;
        ctx.globalAlpha = 0.92;
        ctx.fillStyle = color;
        ctx.beginPath();
        ctx.arc(nx, ny, dotR, 0, Math.PI * 2);
        ctx.fill();
      });

      ctx.restore();
      if (!reduced) {
        rafId = window.requestAnimationFrame(draw);
      }
    };

    draw(performance.now());
    return () => {
      disposed = true;
      if (rafId) window.cancelAnimationFrame(rafId);
    };
  }, [webglReady, contextLost, size.width, size.height, palette, reduced, normalizedNodes]);

  return (
    <div
      ref={wrapRef}
      data-testid={testId}
      data-render-mode={webglReady && !contextLost ? 'webgl' : 'canvas2d'}
      className={`relative w-full min-w-0 overflow-hidden ${heightClassName}`}
      onPointerMove={(e) => {
        const rect = e.currentTarget.getBoundingClientRect();
        if (rect.width <= 0 || rect.height <= 0) return;
        pointerRef.current.targetX = ((e.clientX - rect.left) / rect.width - 0.5) * 2;
        pointerRef.current.targetY = ((e.clientY - rect.top) / rect.height - 0.5) * 2;
      }}
      onPointerLeave={() => {
        pointerRef.current.targetX = 0;
        pointerRef.current.targetY = 0;
      }}
    >
      <canvas
        key={webglReady && !contextLost ? 'webgl' : 'canvas2d'}
        ref={canvasRef}
        role="img"
        aria-label={ariaLabel}
        className="block h-full w-full"
      />
    </div>
  );
}

export default GatewayConstellationCanvas;
