import { useEffect, useRef, useState } from 'react';
import { useI18n } from '../../i18n';
import type { RoutingBoard } from '../../services/routing';
import type { RoutePreview, RoutingDraft } from './routingPlan';
import { useEcpaCanvasTheme } from '../../themes/useEcpaCanvasTheme';

function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

interface RoutingPlanKonvaMapProps {
  board: RoutingBoard;
  draft: RoutingDraft;
  tierPriorities: number[];
  preview: RoutePreview;
}

interface InspectedNode {
  title: string;
  meta: string;
  x: number;
  y: number;
}

export default function RoutingPlanKonvaMap({
  board,
  draft,
  tierPriorities,
  preview,
}: RoutingPlanKonvaMapProps) {
  const { t, formatNumber } = useI18n();
  const theme = useEcpaCanvasTheme();
  const wrapRef = useRef<HTMLDivElement>(null);
  const stageHostRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [inspected, setInspected] = useState<InspectedNode | null>(null);

  const height = 178;

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const update = () => {
      const nextW = Math.max(0, Math.round(el.getBoundingClientRect().width));
      setWidth((prev) => (prev === nextW ? prev : nextW));
    };
    update();
    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const host = stageHostRef.current;
    if (!host || width < 80) return;

    let disposed = false;
    let stage: import('konva').default.Stage | null = null;
    let anim: import('konva').default.Animation | null = null;

    void import('konva')
      .then(({ default: Konva }) => {
        if (disposed) return;
        stage = new Konva.Stage({ container: host, width, height });
        const layer = new Konva.Layer();
        stage.add(layer);

        const tiers = draft.tiers.slice(0, 5);
        const stepByTier = new Map(preview.steps.map((s) => [s.tierId, s]));
        const memberMap = new Map(board.members.map((m) => [m.key, m]));
        const hubR = 20;
        const hubX = Math.max(32, Math.min(68, width * 0.08));
        const hubY = Math.round(height / 2) + 4;
        const hubRight = hubX + hubR;

        type BezierSeg = {
          kind: 'bezier';
          x0: number;
          y0: number;
          cx1: number;
          cy1: number;
          cx2: number;
          cy2: number;
          x1: number;
          y1: number;
          len: number;
        };
        type LineSeg = {
          kind: 'line';
          x0: number;
          y0: number;
          x1: number;
          y1: number;
          len: number;
        };
        type PathSeg = BezierSeg | LineSeg;

        const evalSeg = (seg: PathSeg, u: number): { x: number; y: number } => {
          if (seg.kind === 'line') {
            return {
              x: seg.x0 + (seg.x1 - seg.x0) * u,
              y: seg.y0 + (seg.y1 - seg.y0) * u,
            };
          }
          const inv = 1 - u;
          const b0 = inv * inv * inv;
          const b1 = 3 * inv * inv * u;
          const b2 = 3 * inv * u * u;
          const b3 = u * u * u;
          return {
            x: b0 * seg.x0 + b1 * seg.cx1 + b2 * seg.cx2 + b3 * seg.x1,
            y: b0 * seg.y0 + b1 * seg.cy1 + b2 * seg.cy2 + b3 * seg.y1,
          };
        };

        const evalPath = (segs: PathSeg[], totalLen: number, progress: number): { x: number; y: number } => {
          let target = Math.max(0, Math.min(1, progress)) * totalLen;
          for (const seg of segs) {
            if (target <= seg.len || seg === segs[segs.length - 1]) {
              const u = seg.len > 0 ? Math.max(0, Math.min(1, target / seg.len)) : 0;
              return evalSeg(seg, u);
            }
            target -= seg.len;
          }
          const last = segs[segs.length - 1];
          return { x: last.x1, y: last.y1 };
        };

        const packets: Array<{
          circle: import('konva').default.Circle;
          segs: PathSeg[];
          totalLen: number;
          phase: number;
        }> = [];

        const tierCount = Math.max(1, tiers.length);
        const rightPad = 14;
        const hubGap = Math.max(24, Math.min(48, width * 0.045));
        const availSpan = Math.max(80, width - rightPad - (hubRight + hubGap));
        const colGap = tierCount > 1 ? Math.max(10, Math.min(26, availSpan * 0.045)) : 0;
        const maxFitNodeW = (availSpan - (tierCount - 1) * colGap) / tierCount;
        const nodeW = Math.min(116, Math.max(36, Math.floor(maxFitNodeW)));

        const startX = Math.min(width - rightPad - nodeW / 2, hubRight + hubGap + nodeW / 2);
        const endX = Math.max(startX, width - rightPad - nodeW / 2);
        const usableW = Math.max(0, endX - startX);
        const colStep = tierCount > 1 ? usableW / (tierCount - 1) : 0;
        const t1Left = (tierCount === 1 ? (startX + endX) / 2 : startX) - nodeW / 2;

        // Vertical geometry leaves clear upper (y: 26..48) and lower (y: height-30..height-8) routing channels
        // completely outside all tier node boxes (y: 54..138).
        const maxRows = Math.max(1, ...tiers.map((tier) => Math.min(3, tier.memberKeys.length)));
        const spacingY = maxRows >= 3 ? 29 : 32;
        const stackHeight = (maxRows - 1) * spacingY + 24;
        const stackCenterY = Math.max(54 + stackHeight / 2, Math.min(height - 34 - stackHeight / 2, hubY));

        tiers.forEach((tier, tIdx) => {
          const step = stepByTier.get(tier.id);
          const isPrimary = Boolean(step?.isPrimary);
          const tx = tierCount === 1 ? (startX + endX) / 2 : startX + tIdx * colStep;
          const nodeLeft = tx - nodeW / 2;
          const visibleMembers = tier.memberKeys.slice(0, 3);
          const firstY = stackCenterY - ((visibleMembers.length - 1) * spacingY) / 2;

          // Tier label clamped safely within stage bounds
          const tierLabelW = Math.max(60, Math.min(84, nodeW + 12));
          const tierLabelX = Math.max(4, Math.min(width - tierLabelW - 4, tx - tierLabelW / 2));
          const tierLabel = new Konva.Text({
            x: tierLabelX,
            y: 7,
            width: tierLabelW,
            align: 'center',
            text: `T${tIdx + 1} · P${tierPriorities[tIdx] ?? 0}`,
            fontSize: 10.5,
            fontFamily: 'ui-monospace, Consolas, monospace',
            fill: isPrimary ? theme.accent : theme.textMuted,
          });
          layer.add(tierLabel);

          visibleMembers.forEach((key, mIdx) => {
            const member = memberMap.get(key);
            const routeMember = step?.members.find((m) => m.key === key);
            const ny = firstY + mIdx * spacingY;
            const active = isPrimary && routeMember?.state === 'serving';
            const stroke = active ? theme.accent : step ? theme.secondary : theme.border;

            // Route edges cleanly to the left edge of each node box.
            // Tier 1 connects directly; Tiers 2..5 route via upper/lower bus channels outside node bounds.
            const segs: PathSeg[] = [];
            if (tIdx === 0) {
              const dx = Math.max(12, nodeLeft - hubRight);
              const cx1 = hubRight + dx * 0.48;
              const cx2 = hubRight + dx * 0.52;
              segs.push({
                kind: 'bezier',
                x0: hubRight,
                y0: hubY,
                cx1,
                cy1: hubY,
                cx2,
                cy2: ny,
                x1: nodeLeft,
                y1: ny,
                len: Math.hypot(dx, ny - hubY) * 1.06,
              });
            } else {
              const useUpper = tIdx % 2 === 1;
              const tierBand = Math.floor((tIdx - 1) / 2);
              const channelY = useUpper
                ? Math.min(46, 27 + tierBand * 9 + mIdx * 2.2)
                : Math.max(height - 30, height - 10 - tierBand * 9 - mIdx * 2.2);
              const entryX = Math.max(hubRight + 8, t1Left - Math.max(8, Math.min(18, (t1Left - hubRight) * 0.28)));
              const gapBetweenCols = Math.max(8, colStep - nodeW);
              const dropX = nodeLeft - Math.max(6, Math.min(20, gapBetweenCols * 0.52));

              const dx1 = Math.max(8, entryX - hubRight);
              segs.push({
                kind: 'bezier',
                x0: hubRight,
                y0: hubY,
                cx1: hubRight + dx1 * 0.52,
                cy1: hubY,
                cx2: hubRight + dx1 * 0.48,
                cy2: channelY,
                x1: entryX,
                y1: channelY,
                len: Math.hypot(dx1, channelY - hubY) * 1.08,
              });

              if (dropX > entryX) {
                segs.push({
                  kind: 'line',
                  x0: entryX,
                  y0: channelY,
                  x1: dropX,
                  y1: channelY,
                  len: dropX - entryX,
                });
              }

              const startDropX = Math.min(entryX, dropX) === entryX ? dropX : entryX;
              const dx3 = Math.max(6, nodeLeft - startDropX);
              segs.push({
                kind: 'bezier',
                x0: startDropX,
                y0: channelY,
                cx1: startDropX + dx3 * 0.55,
                cy1: channelY,
                cx2: startDropX + dx3 * 0.45,
                cy2: ny,
                x1: nodeLeft,
                y1: ny,
                len: Math.hypot(dx3, ny - channelY) * 1.08,
              });
            }

            const totalLen = segs.reduce((acc, s) => acc + s.len, 0);

            const edgeShape = new Konva.Shape({
              stroke,
              strokeWidth: active ? 2 : 1.25,
              opacity: active ? 0.85 : step ? 0.45 : 0.25,
              dash: step ? undefined : [4, 4],
              listening: false,
              sceneFunc: (ctx, shape) => {
                ctx.beginPath();
                ctx.moveTo(segs[0].x0, segs[0].y0);
                for (const s of segs) {
                  if (s.kind === 'line') {
                    ctx.lineTo(s.x1, s.y1);
                  } else {
                    ctx.bezierCurveTo(s.cx1, s.cy1, s.cx2, s.cy2, s.x1, s.y1);
                  }
                }
                ctx.strokeShape(shape);
              },
            });
            layer.add(edgeShape);

            const rect = new Konva.Rect({
              x: nodeLeft,
              y: ny - 12,
              width: nodeW,
              height: 24,
              cornerRadius: 7,
              fill: theme.surface,
              stroke: active ? theme.accent : theme.border,
              strokeWidth: active ? 1.6 : 1,
            });

            const name = (member?.remark || member?.name || key).slice(0, 12);
            const shareText =
              routeMember?.share != null
                ? formatNumber(routeMember.share, { style: 'percent', maximumFractionDigits: 0 })
                : '';

            const label = new Konva.Text({
              x: nodeLeft + 6,
              y: ny - 6,
              width: Math.max(16, nodeW - 12),
              text: shareText ? `${name} ${shareText}` : name,
              fontSize: 10.5,
              fill: theme.textPrimary,
              ellipsis: true,
              wrap: 'none',
              listening: false,
            });

            const inspectTitle = member?.remark || member?.name || key;
            const inspectMeta = `${t('routing.priorityValue', { priority: tierPriorities[tIdx] ?? 0 })}${shareText ? ` · ${shareText}` : ''}`;

            rect.on('mouseenter', () => {
              rect.stroke(theme.accent);
              layer.batchDraw();
              setInspected({ title: inspectTitle, meta: inspectMeta, x: tx, y: ny });
            });
            rect.on('mouseleave', () => {
              rect.stroke(active ? theme.accent : theme.border);
              layer.batchDraw();
              setInspected((prev) => (prev?.title === inspectTitle ? null : prev));
            });
            rect.on('click tap', () => {
              setInspected({ title: inspectTitle, meta: inspectMeta, x: tx, y: ny });
            });

            layer.add(rect);
            layer.add(label);

            if (active) {
              const dot = new Konva.Circle({
                x: hubRight,
                y: hubY,
                radius: 2.6,
                fill: theme.accent,
                listening: false,
              });
              layer.add(dot);
              packets.push({
                circle: dot,
                segs,
                totalLen,
                phase: mIdx * 0.25,
              });
            }
          });
        });

        // Gateway hub circle
        const hubOuter = new Konva.Circle({
          x: hubX,
          y: hubY,
          radius: hubR,
          fill: theme.surfaceSubtle,
          stroke: theme.accent,
          strokeWidth: 1.8,
        });
        const hubText = new Konva.Text({
          x: hubX - 24,
          y: hubY - 6,
          width: 48,
          align: 'center',
          text: 'WF',
          fontSize: 11,
          fontStyle: 'bold',
          fill: theme.accent,
          listening: false,
        });
        layer.add(hubOuter);
        layer.add(hubText);
        layer.draw();

        if (packets.length > 0 && !prefersReducedMotion()) {
          anim = new Konva.Animation((frame) => {
            if (!frame) return false;
            const base = (frame.time / 1400) % 1;
            for (const p of packets) {
              const progress = (base + p.phase) % 1;
              p.circle.position(evalPath(p.segs, p.totalLen, progress));
            }
          }, layer);
          anim.start();
        }
      })
      .catch(() => {
        // clean fallback
      });

    return () => {
      disposed = true;
      anim?.stop();
      stage?.destroy();
    };
  }, [board, draft, tierPriorities, preview, width, theme, t, formatNumber]);

  return (
    <div
      ref={wrapRef}
      data-testid="routing-plan-konva-map"
      className="surface-card relative w-full min-w-0 overflow-hidden"
      style={{
        height: `${height}px`,
        borderRadius: '14px',
      }}
    >
      <div ref={stageHostRef} style={{ width: '100%', height: '100%' }} />
      {inspected && (() => {
        const anchorRight = inspected.x > width / 2;
        const rightPx = Math.max(12, Math.round(width - inspected.x - 24));
        const leftPx = Math.max(12, Math.min(Math.max(12, width - 132), Math.round(inspected.x - 24)));
        const maxWidth = anchorRight
          ? Math.max(120, Math.min(width - 24, width - rightPx - 12))
          : Math.max(120, Math.min(width - 24, width - leftPx - 12));
        return (
          <div
            data-testid="routing-plan-konva-tooltip"
            style={{
              position: 'absolute',
              ...(anchorRight ? { right: `${rightPx}px` } : { left: `${leftPx}px` }),
              top: `${Math.max(8, inspected.y - 42)}px`,
              maxWidth: `${maxWidth}px`,
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              boxSizing: 'border-box',
              pointerEvents: 'none',
              padding: '4px 8px',
              borderRadius: '7px',
              border: `1px solid ${theme.border}`,
              background: theme.surface,
              color: theme.textPrimary,
              fontSize: '11px',
              boxShadow: '0 4px 10px rgba(15, 23, 42, 0.12)',
              whiteSpace: 'nowrap',
            }}
          >
            <strong>{inspected.title}</strong> · <span style={{ color: theme.textMuted }}>{inspected.meta}</span>
          </div>
        );
      })()}
    </div>
  );
}
