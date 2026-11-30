import { useEffect, useRef, useState } from 'react';
import { windowActivity } from '../../services/windowActivity';
import { useEcpaCanvasTheme } from '../../themes/useEcpaCanvasTheme';

export interface RoutingKonvaEdgeItem {
  id: string;
  label: string;
  from: [number, number];
  to: [number, number];
  state: 'idle' | 'recorded' | 'flowing' | 'failing';
  focused: boolean;
  hasFocusRecord: boolean;
  width: number;
  opacity: number;
  count: number;
  latency?: number;
  failures?: number;
  onSelect?: () => void;
}

interface RoutingKonvaEdgesProps {
  width: number;
  height: number;
  edges: RoutingKonvaEdgeItem[];
  paused?: boolean;
}

function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function cubicPoint(
  p0: [number, number],
  p1: [number, number],
  p2: [number, number],
  p3: [number, number],
  t: number,
): [number, number] {
  const u = 1 - t;
  const tt = t * t;
  const uu = u * u;
  const uuu = uu * u;
  const ttt = tt * t;
  return [
    uuu * p0[0] + 3 * uu * t * p1[0] + 3 * u * tt * p2[0] + ttt * p3[0],
    uuu * p0[1] + 3 * uu * t * p1[1] + 3 * u * tt * p2[1] + ttt * p3[1],
  ];
}

export default function RoutingKonvaEdges({
  width,
  height,
  edges,
  paused = false,
}: RoutingKonvaEdgesProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const theme = useEcpaCanvasTheme();
  const [hoveredEdge, setHoveredEdge] = useState<{
    id: string;
    label: string;
    count: number;
    latency?: number;
    failures?: number;
    x: number;
    y: number;
  } | null>(null);

  useEffect(() => {
    const container = hostRef.current;
    if (!container || width < 10 || height < 10) return;

    let disposed = false;
    let stage: import('konva').default.Stage | null = null;
    let anim: import('konva').default.Animation | null = null;
    let stopActivity: (() => void) | null = null;

    void import('konva')
      .then(({ default: Konva }) => {
        if (disposed) return;

        stage = new Konva.Stage({
          container,
          width,
          height,
        });

        const layer = new Konva.Layer();
        stage.add(layer);

        const packetEntries: Array<{
          dot: import('konva').default.Circle;
          halo: import('konva').default.Circle;
          p0: [number, number];
          p1: [number, number];
          p2: [number, number];
          p3: [number, number];
          phase: number;
        }> = [];

        edges.forEach((edge, idx) => {
          const dx = Math.max(16, Math.abs(edge.to[0] - edge.from[0]) * 0.5);
          const p0 = edge.from;
          const p1: [number, number] = [edge.from[0] + dx, edge.from[1]];
          const p2: [number, number] = [edge.to[0] - dx, edge.to[1]];
          const p3 = edge.to;

          const strokeColor =
            edge.state === 'failing'
              ? theme.err
              : edge.state === 'flowing' || (edge.focused && edge.hasFocusRecord)
                ? theme.accent
                : theme.textMuted;

          const curve = new Konva.Shape({
            stroke: strokeColor,
            strokeWidth: edge.width,
            opacity: edge.opacity,
            lineCap: 'round',
            dash: edge.state === 'failing' ? [4, 6] : edge.state === 'flowing' ? [5, 5] : undefined,
            hitStrokeWidth: 12,
            listening: true,
            sceneFunc: (ctx, shape) => {
              ctx.beginPath();
              ctx.moveTo(p0[0], p0[1]);
              ctx.bezierCurveTo(p1[0], p1[1], p2[0], p2[1], p3[0], p3[1]);
              ctx.strokeShape(shape);
            },
          });

          curve.on('mouseenter', () => {
            const mid = cubicPoint(p0, p1, p2, p3, 0.5);
            curve.strokeWidth(edge.width + 1.1);
            layer.batchDraw();
            setHoveredEdge({
              id: edge.id,
              label: edge.label,
              count: edge.count,
              latency: edge.latency,
              failures: edge.failures,
              x: mid[0],
              y: mid[1],
            });
          });
          curve.on('mouseleave', () => {
            curve.strokeWidth(edge.width);
            layer.batchDraw();
            setHoveredEdge((prev) => (prev?.id === edge.id ? null : prev));
          });
          curve.on('click tap', () => {
            edge.onSelect?.();
          });

          layer.add(curve);

          if (edge.state === 'flowing' && !paused) {
            const halo = new Konva.Circle({
              x: p0[0],
              y: p0[1],
              radius: 5.5,
              fill: theme.accent,
              opacity: 0.24,
              listening: false,
            });
            const dot = new Konva.Circle({
              x: p0[0],
              y: p0[1],
              radius: 2.8,
              fill: theme.accent,
              opacity: 0.96,
              listening: false,
            });
            layer.add(halo);
            layer.add(dot);
            packetEntries.push({
              dot,
              halo,
              p0,
              p1,
              p2,
              p3,
              phase: (idx * 0.23) % 1,
            });
          }
        });

        layer.draw();

        if (packetEntries.length > 0 && !prefersReducedMotion() && windowActivity.active() && !document.hidden) {
          const BURST_DURATION_MS = 1600;
          anim = new Konva.Animation((frame) => {
            if (!frame || !windowActivity.active() || document.hidden) {
              anim?.stop();
              return false;
            }
            if (frame.time >= BURST_DURATION_MS) {
              for (const item of packetEntries) {
                item.dot.visible(false);
                item.halo.visible(false);
              }
              anim?.stop();
              layer.batchDraw();
              return false;
            }
            const baseT = Math.min(1, frame.time / BURST_DURATION_MS);
            for (const item of packetEntries) {
              const t = (baseT + item.phase) % 1;
              const [px, py] = cubicPoint(item.p0, item.p1, item.p2, item.p3, t);
              item.dot.position({ x: px, y: py });
              item.halo.position({ x: px, y: py });
            }
          }, layer);
          anim.start();
          stopActivity = windowActivity.subscribe(() => {
            if (!windowActivity.active()) {
              anim?.stop();
            }
          });
        }
      })
      .catch(() => {
        // fallback cleanly
      });

    return () => {
      disposed = true;
      stopActivity?.();
      anim?.stop();
      stage?.destroy();
    };
  }, [width, height, edges, paused, theme.accent, theme.err, theme.textMuted]);

  return (
    <div
      className="live-routing-edges"
      style={{ pointerEvents: 'none' }}
      aria-hidden="true"
    >
      <div
        ref={hostRef}
        style={{ width: '100%', height: '100%', pointerEvents: 'auto' }}
      />
      {hoveredEdge && (() => {
        const anchorRight = hoveredEdge.x > width / 2;
        const rightPx = Math.max(12, Math.round(width - hoveredEdge.x - 24));
        const leftPx = Math.max(12, Math.min(Math.max(12, width - 132), Math.round(hoveredEdge.x - 24)));
        const maxWidth = anchorRight
          ? Math.max(120, Math.min(width - 24, width - rightPx - 12))
          : Math.max(120, Math.min(width - 24, width - leftPx - 12));
        return (
          <div
            data-testid="routing-konva-edge-tooltip"
            style={{
              position: 'absolute',
              ...(anchorRight ? { right: `${rightPx}px` } : { left: `${leftPx}px` }),
              top: `${Math.max(6, hoveredEdge.y - 44)}px`,
              maxWidth: `${maxWidth}px`,
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              boxSizing: 'border-box',
              pointerEvents: 'none',
              padding: '5px 9px',
              borderRadius: '8px',
              border: `1px solid ${theme.border}`,
              background: theme.surface,
              color: theme.textPrimary,
              fontSize: '11px',
              lineHeight: 1.35,
              boxShadow: '0 4px 12px rgba(15, 23, 42, 0.14)',
              zIndex: 4,
              whiteSpace: 'nowrap',
            }}
          >
            <strong>{hoveredEdge.label}</strong>
            <div style={{ color: theme.textMuted, overflow: 'hidden', textOverflow: 'ellipsis' }}>
              {hoveredEdge.count} req
              {hoveredEdge.latency !== undefined ? ` · ${Math.round(hoveredEdge.latency)} ms` : ''}
              {hoveredEdge.failures ? ` · ${hoveredEdge.failures} err` : ''}
            </div>
          </div>
        );
      })()}
    </div>
  );
}
