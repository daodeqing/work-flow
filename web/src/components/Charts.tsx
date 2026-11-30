import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { animate } from 'animejs/animation';
import { stagger } from 'animejs/utils';
import Ola from 'ola';
import { useI18n } from '../i18n';
import type {
  ClientActivityCount,
  ClientSource,
  DailyActivityPoint,
  DailyClientChatPoint,
  PrimaryClient,
  ProjectStatus,
  StatusCount,
  UsageDailyPointDto,
  UsageProviderBreakdownDto,
} from '../types/api';
import { CLIENT_BRAND_THEMES, PROJECT_STATUS_THEMES } from './StatusBadge';
import { OdometerNumber } from './ui/Button';
import { prefersReducedMotion } from './ui/motion';

const STATUS_ORDER: ProjectStatus[] = [
  'in_progress',
  'incubating',
  'completed',
  'paused',
  'archived',
];

const PRIMARY_CLIENT_ORDER: PrimaryClient[] = [
  'antigravity',
  'codex',
  'claude',
  't3',
];

function safeNum(val: number | undefined | null): number {
  return typeof val === 'number' && Number.isFinite(val) ? Math.max(0, val) : 0;
}

/**
 * Fritsch–Carlson monotone cubic Hermite spline path through (x, y) points.
 * Guarantees silky C1 curves with ZERO overshoot below baseline or above peaks.
 */
function buildMonotoneSplinePath(pts: { x: number; y: number }[]): string {
  const n = pts.length;
  if (n === 0) return '';
  if (n === 1) return `M ${pts[0].x.toFixed(1)} ${pts[0].y.toFixed(1)}`;
  if (n === 2) {
    return `M ${pts[0].x.toFixed(1)} ${pts[0].y.toFixed(1)} L ${pts[1].x.toFixed(1)} ${pts[1].y.toFixed(1)}`;
  }

  const dx: number[] = [];
  const m: number[] = [];
  for (let i = 0; i < n - 1; i += 1) {
    const stepX = Math.max(0.001, pts[i + 1].x - pts[i].x);
    const stepY = pts[i + 1].y - pts[i].y;
    dx.push(stepX);
    m.push(stepY / stepX);
  }

  const tangents: number[] = new Array<number>(n).fill(0);
  tangents[0] = m[0];
  tangents[n - 1] = m[n - 2];

  for (let i = 1; i < n - 1; i += 1) {
    if (m[i - 1] * m[i] <= 0) {
      tangents[i] = 0;
    } else {
      tangents[i] = (m[i - 1] + m[i]) / 2;
    }
  }

  for (let i = 0; i < n - 1; i += 1) {
    if (Math.abs(m[i]) < 1e-6) {
      tangents[i] = 0;
      tangents[i + 1] = 0;
    } else {
      const alpha = tangents[i] / m[i];
      const beta = tangents[i + 1] / m[i];
      const sq = alpha * alpha + beta * beta;
      if (sq > 9) {
        const tau = 3 / Math.sqrt(sq);
        tangents[i] = tau * alpha * m[i];
        tangents[i + 1] = tau * beta * m[i];
      }
    }
  }

  let d = `M ${pts[0].x.toFixed(1)} ${pts[0].y.toFixed(1)}`;
  for (let i = 0; i < n - 1; i += 1) {
    const p0 = pts[i];
    const p1 = pts[i + 1];
    const h = dx[i];
    const cp1x = p0.x + h / 3;
    const cp1y = p0.y + (tangents[i] * h) / 3;
    const cp2x = p1.x - h / 3;
    const cp2y = p1.y - (tangents[i + 1] * h) / 3;
    d += ` C ${cp1x.toFixed(1)} ${cp1y.toFixed(1)}, ${cp2x.toFixed(1)} ${cp2y.toFixed(1)}, ${p1.x.toFixed(1)} ${p1.y.toFixed(1)}`;
  }
  return d;
}

function buildClosedAreaPath(
  linePath: string,
  pts: { x: number; y: number }[],
  baselineY: number,
): string {
  if (!linePath || pts.length < 2) return '';
  const first = pts[0];
  const last = pts[pts.length - 1];
  return `${linePath} L ${last.x.toFixed(1)} ${baselineY.toFixed(1)} L ${first.x.toFixed(1)} ${baselineY.toFixed(1)} Z`;
}

function formatShortDate(raw: string, fallback: string): string {
  const clean = (raw || '').trim();
  if (!clean) return fallback;
  if (/^\d{4}-\d{2}-\d{2}$/.test(clean)) {
    return `${clean.slice(5, 7)}/${clean.slice(8, 10)}`;
  }
  if (/^\d{2}-\d{2}$/.test(clean)) {
    return clean.replace('-', '/');
  }
  return clean;
}

function fallbackLastNDates(days: number): string[] {
  const out: string[] = [];
  const now = new Date();
  for (let offset = days - 1; offset >= 0; offset -= 1) {
    const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - offset);
    const m = String(d.getMonth() + 1).padStart(2, '0');
    const day = String(d.getDate()).padStart(2, '0');
    out.push(`${m}/${day}`);
  }
  return out;
}

function computeNiceIntegerTicks(maxVal: number): number[] {
  const ceil = Math.max(1, Math.ceil(maxVal));
  if (ceil === 1) return [0, 1];
  if (ceil === 2) return [0, 1, 2];
  if (ceil <= 4) return [0, Math.round(ceil / 2), ceil];
  const evenTop = ceil % 2 === 0 ? ceil : ceil + 1;
  return [0, Math.round(evenTop / 2), evenTop];
}

export function StatusDistributionChart({
  items,
  selectedStatus = 'all',
  onSelectStatus,
}: {
  items: StatusCount[];
  selectedStatus?: 'all' | ProjectStatus;
  onSelectStatus?: (status: 'all' | ProjectStatus) => void;
}) {
  const { statusLabel, tx } = useI18n();
  const uid = useId().replace(/:/g, '');
  const [hovered, setHovered] = useState<ProjectStatus | null>(null);
  const svgRef = useRef<SVGSVGElement>(null);

  const counts = new Map<ProjectStatus, number>();
  for (const item of items) {
    counts.set(item.status, safeNum(item.count));
  }

  const rows = STATUS_ORDER.map((key) => {
    const theme = PROJECT_STATUS_THEMES[key];
    return {
      key,
      label: statusLabel(key),
      color: theme.hex,
      colorEnd: theme.hexEnd,
      count: counts.get(key) ?? 0,
    };
  });

  const total = rows.reduce((sum, r) => sum + r.count, 0);
  const maxVal = Math.max(1, ...rows.map((r) => r.count));

  const cx = 92;
  const cy = 92;
  const radius = 65;
  const circumference = 2 * Math.PI * radius;

  const hasAnimatedDonutRef = useRef(false);

  useEffect(() => {
    const el = svgRef.current;
    if (!el || total <= 0 || hasAnimatedDonutRef.current) return;
    hasAnimatedDonutRef.current = true;
    if (prefersReducedMotion() || document.hidden) return;
    const segs = Array.from(el.querySelectorAll<SVGCircleElement>('.donut-seg-anim'));
    if (segs.length === 0) return;
    const anims = segs.map((seg, idx) => {
      const targetOffset = Number(seg.dataset.targetOffset ?? '0');
      return animate(seg, {
        strokeDashoffset: [targetOffset + 26, targetOffset],
        opacity: [0.22, 1],
        duration: 460,
        delay: idx * 55,
        ease: 'outCubic',
      });
    });
    return () => {
      for (const a of anims) a.pause();
    };
  }, [total]);

  let cumulativeFraction = 0;
  const segments = rows
    .filter((r) => r.count > 0 && total > 0)
    .map((row) => {
      const fraction = row.count / total;
      const gap = rows.filter((x) => x.count > 0).length > 1 ? 3.5 : 0;
      const arcLen = Math.max(4, fraction * circumference - gap);
      const dashOffset = -(cumulativeFraction * circumference);
      cumulativeFraction += fraction;
      return {
        ...row,
        fraction,
        arcLen,
        dashOffset,
      };
    });

  const focusKey = hovered ?? (selectedStatus !== 'all' ? selectedStatus : null);
  const focusRow = focusKey ? rows.find((r) => r.key === focusKey) ?? null : null;

  const handleToggle = (key: ProjectStatus) => {
    if (!onSelectStatus) return;
    onSelectStatus(selectedStatus === key ? 'all' : key);
  };

  return (
    <div className="grid grid-cols-1 gap-5 sm:grid-cols-12 items-center min-h-[228px]">
      <div className="sm:col-span-5 flex items-center justify-center">
        <div className="relative w-[178px] h-[178px] shrink-0">
          <svg
            ref={svgRef}
            viewBox="0 0 184 184"
            className="w-full h-full block overflow-visible"
            role="img"
            aria-label={tx('状态分布', 'Status distribution')}
          >
            <defs>
              {rows.map((r) => (
                <linearGradient
                  key={r.key}
                  id={`${uid}-donut-${r.key}`}
                  x1="0%"
                  y1="0%"
                  x2="100%"
                  y2="100%"
                >
                  <stop offset="0%" stopColor={r.color} />
                  <stop offset="100%" stopColor={r.colorEnd} />
                </linearGradient>
              ))}
            </defs>

            <circle
              cx={cx}
              cy={cy}
              r={radius}
              fill="none"
              stroke="#EDF1F7"
              strokeWidth="13"
            />

            {total === 0 ? (
              <circle
                cx={cx}
                cy={cy}
                r={radius}
                fill="none"
                stroke="#CBD5E1"
                strokeWidth="12"
                strokeDasharray="10 8"
                opacity="0.8"
              />
            ) : (
              <g transform={`rotate(-90 ${cx} ${cy})`}>
                {segments.map((seg) => {
                  const isActive = focusKey === seg.key;
                  const dimmed = focusKey !== null && !isActive;
                  return (
                    <circle
                      key={seg.key}
                      cx={cx}
                      cy={cy}
                      r={radius}
                      fill="none"
                      stroke={`url(#${uid}-donut-${seg.key})`}
                      strokeWidth={isActive ? 17 : 13}
                      strokeLinecap="round"
                      strokeDasharray={`${seg.arcLen} ${circumference}`}
                      strokeDashoffset={seg.dashOffset}
                      data-target-offset={seg.dashOffset}
                      opacity={dimmed ? 0.35 : 1}
                      className="donut-segment donut-seg-anim cursor-pointer"
                      onMouseEnter={() => setHovered(seg.key)}
                      onMouseLeave={() => setHovered(null)}
                      onClick={() => handleToggle(seg.key)}
                    >
                      <title>{`${seg.label}: ${seg.count} (${Math.round(seg.fraction * 100)}%)`}</title>
                    </circle>
                  );
                })}
              </g>
            )}
          </svg>

          <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center text-center px-3">
            <span className="text-[12px] font-medium text-[#475569]">
              {focusRow ? focusRow.label : tx('总计', 'Total')}
            </span>
            <span
              className="mt-0.5 text-[28px] font-bold leading-none tracking-[-0.03em]"
              style={{ color: focusRow ? focusRow.color : '#0F172A' }}
            >
              <OdometerNumber value={focusRow ? focusRow.count : total} />
            </span>
            <span className="mt-1 text-[11.5px] font-medium text-[#526074] tabular-nums">
              {focusRow && total > 0
                ? `${Math.round((focusRow.count / total) * 100)}%`
                : tx('筛选', 'Filter')}
            </span>
          </div>
        </div>
      </div>

      <div className="sm:col-span-7 space-y-2">
        {rows.map((row) => {
          const pct = total > 0 ? Math.round((row.count / total) * 100) : 0;
          const barPct = row.count > 0 ? Math.max(8, Math.round((row.count / maxVal) * 100)) : 0;
          const isSelected = selectedStatus === row.key;
          const isHovered = hovered === row.key;

          return (
            <div
              key={row.key}
              onMouseEnter={() => setHovered(row.key)}
              onMouseLeave={() => setHovered(null)}
              onClick={() => handleToggle(row.key)}
              className={`group rounded-lg px-2.5 py-1.5 transition-colors duration-150 ${
                onSelectStatus ? 'cursor-pointer' : ''
              } ${
                isSelected
                  ? 'bg-[#EFF6FF] ring-1 ring-[#93C5FD]'
                  : isHovered
                    ? 'bg-[#F8FAFC]'
                    : 'hover:bg-[#F8FAFC]'
              }`}
            >
              <div className="flex items-center justify-between gap-2 text-[13px]">
                <div className="flex items-center gap-2 min-w-0">
                  <span
                    className="inline-block h-2.5 w-2.5 rounded-full shrink-0"
                    style={{ backgroundColor: row.color }}
                  />
                  <span className="font-medium text-[#0F172A] truncate">{row.label}</span>
                </div>
                <div className="flex items-center gap-2.5 shrink-0 tabular-nums">
                  <span className="text-[12px] text-[#526074]">{pct}%</span>
                  <span
                    className="min-w-[1.5rem] text-right font-semibold text-[13.5px]"
                    style={{ color: row.count > 0 ? '#0F172A' : '#526074' }}
                  >
                    {row.count}
                  </span>
                </div>
              </div>
              <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-full bg-[#EEF2F7]">
                <div
                  className="h-full rounded-full transition-[width] duration-300 ease-[var(--ease-out)]"
                  style={{
                    width: `${barPct}%`,
                    backgroundColor: row.color,
                  }}
                />
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}

interface NormalizedDayPoint {
  dateLabel: string;
  rawDate: string;
  antigravity: number;
  codex: number;
  claude: number;
  t3: number;
  total: number;
}

/**
 * Multi-Client Smooth Spline Area Chart (`近 14 天多端对话趋势`).
 * Replaces the legacy yellow-bar + purple-line combo with layered monotone cubic splines,
 * soft translucent gradient areas, interactive client spotlight pills, and a floating hover tooltip.
 */
export function ActivityTimelineChart({
  dailyChats,
  series = [],
  label,
}: {
  dailyChats?: DailyClientChatPoint[];
  series?: DailyActivityPoint[];
  label?: string;
}) {
  const { tx, clientLabel } = useI18n();
  const uid = useId().replace(/:/g, '');
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);
  const [focusClient, setFocusClient] = useState<'all' | PrimaryClient>('all');
  const svgRef = useRef<SVGSVGElement>(null);
  const guideLineRef = useRef<SVGLineElement>(null);
  const tooltipGroupRef = useRef<SVGGElement>(null);
  const scrubberRef = useRef<
    (Record<'x' | 'alpha', number> & {
      get: (name: 'x' | 'alpha', now?: Date) => number;
      set: (values: Record<'x' | 'alpha', number>, time?: number) => void;
    }) | null
  >(null);
  const scrubberTargetRef = useRef({ x: 34, alpha: 0 });
  const scrubberRafRef = useRef<number | null>(null);
  const lastHoveredDayRef = useRef<NormalizedDayPoint | null>(null);

  const days = useMemo<NormalizedDayPoint[]>(() => {
    const fallbackDates = fallbackLastNDates(14);

    if (dailyChats && dailyChats.length > 0) {
      const sliced = dailyChats.slice(-14);
      const padCount = Math.max(0, 14 - sliced.length);
      const padded: NormalizedDayPoint[] = [];
      for (let i = 0; i < padCount; i += 1) {
        padded.push({
          dateLabel: fallbackDates[i],
          rawDate: fallbackDates[i],
          antigravity: 0,
          codex: 0,
          claude: 0,
          t3: 0,
          total: 0,
        });
      }
      sliced.forEach((pt, idx) => {
        const ag = safeNum(pt.antigravity);
        const cx = safeNum(pt.codex);
        const cl = safeNum(pt.claude);
        const t3 = safeNum(pt.t3);
        const sum4 = ag + cx + cl + t3;
        const tot = Math.max(sum4, safeNum(pt.total));
        const fb = fallbackDates[padCount + idx] ?? '';
        padded.push({
          dateLabel: formatShortDate(pt.date, fb),
          rawDate: pt.date || fb,
          antigravity: ag,
          codex: cx,
          claude: cl,
          t3,
          total: tot,
        });
      });
      return padded;
    }

    if (series.length > 0) {
      const sliced = series.slice(-14);
      const padCount = Math.max(0, 14 - sliced.length);
      const padded: NormalizedDayPoint[] = [];
      for (let i = 0; i < padCount; i += 1) {
        padded.push({
          dateLabel: fallbackDates[i],
          rawDate: fallbackDates[i],
          antigravity: 0,
          codex: 0,
          claude: 0,
          t3: 0,
          total: 0,
        });
      }
      sliced.forEach((pt, idx) => {
        const fb = fallbackDates[padCount + idx] ?? '';
        padded.push({
          dateLabel: formatShortDate(pt.date, fb),
          rawDate: pt.date || fb,
          antigravity: 0,
          codex: 0,
          claude: 0,
          t3: 0,
          total: safeNum(pt.total),
        });
      });
      return padded;
    }

    return fallbackDates.map((d) => ({
      dateLabel: d,
      rawDate: d,
      antigravity: 0,
      codex: 0,
      claude: 0,
      t3: 0,
      total: 0,
    }));
  }, [dailyChats, series]);

  const clientSums = useMemo(() => {
    const sums: Record<PrimaryClient, number> = {
      antigravity: 0,
      codex: 0,
      claude: 0,
      t3: 0,
    };
    let grandTotal = 0;
    for (const d of days) {
      sums.antigravity += d.antigravity;
      sums.codex += d.codex;
      sums.claude += d.claude;
      sums.t3 += d.t3;
      grandTotal += d.total;
    }
    return {
      sums,
      hasClientBreakdown:
        sums.antigravity + sums.codex + sums.claude + sums.t3 > 0,
      grandTotal,
    };
  }, [days]);

  const chartLeft = 34;
  const chartRight = 548;
  const chartTop = 16;
  const chartBottom = 186;
  const plotW = chartRight - chartLeft;
  const plotH = chartBottom - chartTop;

  const rawPeak = useMemo(() => {
    if (focusClient !== 'all') {
      return Math.max(1, ...days.map((d) => d[focusClient]));
    }
    if (clientSums.hasClientBreakdown) {
      let peak = 1;
      for (const d of days) {
        peak = Math.max(peak, d.antigravity, d.codex, d.claude, d.t3, d.total);
      }
      return peak;
    }
    return Math.max(1, ...days.map((d) => d.total));
  }, [clientSums.hasClientBreakdown, days, focusClient]);

  const yTicks = useMemo(() => computeNiceIntegerTicks(rawPeak), [rawPeak]);
  const scaleMax = Math.max(1, yTicks[yTicks.length - 1]);
  const stepX = days.length > 1 ? plotW / (days.length - 1) : plotW;

  const toY = (val: number) =>
    chartBottom - (Math.min(val, scaleMax) / scaleMax) * (plotH - 6);

  const clientCurves = useMemo(() => {
    return PRIMARY_CLIENT_ORDER.map((client) => {
      const theme = CLIENT_BRAND_THEMES[client];
      const pts = days.map((d, i) => ({
        x: chartLeft + i * stepX,
        y: toY(d[client]),
        val: d[client],
      }));
      const linePath = buildMonotoneSplinePath(pts);
      const areaPath = buildClosedAreaPath(linePath, pts, chartBottom);
      return {
        client,
        label: clientLabel(client),
        hex: theme.hex,
        hexEnd: theme.hexEnd,
        sum: clientSums.sums[client],
        pts,
        linePath,
        areaPath,
      };
    });
  }, [clientLabel, clientSums.sums, days, stepX, scaleMax]);

  const totalPts = useMemo(
    () =>
      days.map((d, i) => ({
        x: chartLeft + i * stepX,
        y: toY(d.total),
        val: d.total,
      })),
    [days, stepX, scaleMax],
  );
  const totalLinePath = useMemo(() => buildMonotoneSplinePath(totalPts), [totalPts]);
  const totalAreaPath = useMemo(
    () => buildClosedAreaPath(totalLinePath, totalPts, chartBottom),
    [totalLinePath, totalPts],
  );

  const hoveredDay = hoverIdx !== null ? days[hoverIdx] ?? null : null;
  if (hoveredDay) {
    lastHoveredDayRef.current = hoveredDay;
  }
  const displayHoveredDay = hoveredDay ?? lastHoveredDayRef.current;

  const lastAnimatedFocusRef = useRef<string | null>(null);

  // animejs v4 staggered SVG path draw-in on initial data load or user client-filter switch
  // (never replays full draw-in on background SSE count updates)
  useEffect(() => {
    const svgEl = svgRef.current;
    if (!svgEl || clientSums.grandTotal === 0) return;
    if (lastAnimatedFocusRef.current === focusClient) return;
    lastAnimatedFocusRef.current = focusClient;
    if (prefersReducedMotion() || document.hidden) return;
    const paths = svgEl.querySelectorAll<SVGPathElement>('.spline-draw-path');
    if (paths.length === 0) return;
    const anim = animate(paths, {
      strokeDashoffset: [104, 0],
      opacity: [0.3, 1],
      duration: 540,
      delay: stagger(70),
      ease: 'outCubic',
    });
    return () => {
      anim.pause();
      paths.forEach((p) => {
        p.style.strokeDashoffset = '0';
        p.style.opacity = '';
      });
    };
  }, [clientSums.grandTotal, focusClient]);

  // Self-stopping ola physics loop for silky SVG crosshair + tooltip scrubbing
  const startScrubberLoop = useCallback(() => {
    if (scrubberRafRef.current !== null || document.hidden) return;
    const tick = () => {
      const sp = scrubberRef.current;
      if (!sp || document.hidden) {
        scrubberRafRef.current = null;
        return;
      }
      const cx = sp.get('x');
      const ca = sp.get('alpha');
      if (guideLineRef.current) {
        guideLineRef.current.setAttribute('x1', cx.toFixed(1));
        guideLineRef.current.setAttribute('x2', cx.toFixed(1));
        guideLineRef.current.setAttribute('opacity', (ca * 0.75).toFixed(3));
      }
      if (tooltipGroupRef.current) {
        const clampedX = Math.min(Math.max(cx, chartLeft + 92), chartRight - 92);
        tooltipGroupRef.current.setAttribute(
          'transform',
          `translate(${clampedX.toFixed(1)}, ${chartTop + 2})`,
        );
        tooltipGroupRef.current.setAttribute('opacity', ca.toFixed(3));
      }
      const tgt = scrubberTargetRef.current;
      if (Math.abs(cx - tgt.x) < 0.35 && Math.abs(ca - tgt.alpha) < 0.01) {
        if (guideLineRef.current) {
          guideLineRef.current.setAttribute('x1', tgt.x.toFixed(1));
          guideLineRef.current.setAttribute('x2', tgt.x.toFixed(1));
          guideLineRef.current.setAttribute('opacity', (tgt.alpha * 0.75).toFixed(3));
        }
        if (tooltipGroupRef.current) {
          const clampedX = Math.min(Math.max(tgt.x, chartLeft + 92), chartRight - 92);
          tooltipGroupRef.current.setAttribute(
            'transform',
            `translate(${clampedX.toFixed(1)}, ${chartTop + 2})`,
          );
          tooltipGroupRef.current.setAttribute('opacity', tgt.alpha.toFixed(3));
        }
        scrubberRafRef.current = null;
        return;
      }
      scrubberRafRef.current = window.requestAnimationFrame(tick);
    };
    scrubberRafRef.current = window.requestAnimationFrame(tick);
  }, []);

  useEffect(() => {
    return () => {
      if (scrubberRafRef.current !== null) {
        window.cancelAnimationFrame(scrubberRafRef.current);
        scrubberRafRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (hoverIdx !== null) {
      const targetX = chartLeft + hoverIdx * stepX;
      if (!scrubberRef.current) {
        scrubberRef.current = Ola({ x: targetX, alpha: 0 }, 150);
      }
      scrubberTargetRef.current = { x: targetX, alpha: 1 };
      if (prefersReducedMotion()) {
        scrubberRef.current.set({ x: targetX, alpha: 1 }, 1);
      } else {
        scrubberRef.current.set({ x: targetX, alpha: 1 }, 145);
      }
      startScrubberLoop();
    } else if (scrubberRef.current) {
      scrubberTargetRef.current = { ...scrubberTargetRef.current, alpha: 0 };
      scrubberRef.current.set(
        { x: scrubberTargetRef.current.x, alpha: 0 },
        prefersReducedMotion() ? 1 : 140,
      );
      startScrubberLoop();
    }
  }, [hoverIdx, startScrubberLoop, stepX]);

  return (
    <div data-testid="multi-client-spline-chart" className="space-y-3 select-none">
      {/* Interactive 4-Client Series Legend Pills */}
      <div className="flex flex-wrap items-center justify-between gap-1.5 text-[12px]">
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() => setFocusClient('all')}
            className={`tactile-press inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 font-semibold ${
              focusClient === 'all'
                ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8]'
                : 'border-[#E3E8F0] bg-white text-[#475569] hover:text-[#0F172A]'
            }`}
          >
            <span>{tx('全部', 'All')}</span>
            <span className="tabular-nums opacity-90">{clientSums.grandTotal}</span>
          </button>

          {PRIMARY_CLIENT_ORDER.map((c) => {
            const theme = CLIENT_BRAND_THEMES[c];
            const active = focusClient === c;
            const cSum = clientSums.sums[c];
            return (
              <button
                key={c}
                type="button"
                onClick={() => setFocusClient((prev) => (prev === c ? 'all' : c))}
                className={`tactile-press inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 font-medium ${
                  active
                    ? theme.pillCls
                    : 'border-[#E3E8F0] bg-white text-[#334155] hover:border-[#CBD5E1]'
                }`}
              >
                <span
                  className="h-2 w-2 rounded-full shrink-0"
                  style={{ backgroundColor: theme.hex }}
                />
                <span>{clientLabel(c)}</span>
                <span className="tabular-nums text-[11.5px] text-[#526074]">{cSum}</span>
              </button>
            );
          })}
        </div>
      </div>

      <svg
        ref={svgRef}
        viewBox="0 0 564 214"
        className="w-full h-[212px] min-h-[204px] block overflow-visible"
        role="img"
        aria-label={label ?? tx('14 天对话趋势', '14d chat trend')}
      >
        <defs>
          <linearGradient id={`${uid}-total-area`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#2563EB" stopOpacity="0.14" />
            <stop offset="65%" stopColor="#06B6D4" stopOpacity="0.04" />
            <stop offset="100%" stopColor="#06B6D4" stopOpacity="0" />
          </linearGradient>
          <linearGradient id={`${uid}-total-stroke`} x1="0" y1="0" x2="1" y2="0">
            <stop offset="0%" stopColor="#2563EB" />
            <stop offset="55%" stopColor="#0891B2" />
            <stop offset="100%" stopColor="#6366F1" />
          </linearGradient>
          {clientCurves.map((c) => (
            <linearGradient key={c.client} id={`${uid}-area-${c.client}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor={c.hex} stopOpacity="0.16" />
              <stop offset="80%" stopColor={c.hexEnd} stopOpacity="0.02" />
              <stop offset="100%" stopColor={c.hexEnd} stopOpacity="0" />
            </linearGradient>
          ))}
        </defs>

        {/* Horizontal dashed gridlines + integer Y ticks */}
        {yTicks.map((tickVal) => {
          const y = toY(tickVal);
          const isZero = tickVal === 0;
          return (
            <g key={tickVal}>
              <line
                x1={chartLeft}
                y1={y}
                x2={chartRight}
                y2={y}
                stroke={isZero ? '#CBD5E1' : '#E8EDF5'}
                strokeDasharray={isZero ? undefined : '4 4'}
                strokeWidth="1"
              />
              <text
                x={chartLeft - 8}
                y={y + 4}
                textAnchor="end"
                fill="#526074"
                fontSize="11"
                fontWeight="500"
              >
                {tickVal}
              </text>
            </g>
          );
        })}

        {/* Total luminous envelope backdrop when viewing 'all' */}
        {focusClient === 'all' && clientSums.grandTotal > 0 && (
          <>
            <path d={totalAreaPath} fill={`url(#${uid}-total-area)`} />
            {!clientSums.hasClientBreakdown && (
              <path
                d={totalLinePath}
                pathLength={100}
                fill="none"
                stroke={`url(#${uid}-total-stroke)`}
                strokeWidth="2.4"
                strokeLinecap="round"
                strokeDasharray="104"
                strokeDashoffset="0"
                className="spline-draw-path"
              />
            )}
            {clientSums.hasClientBreakdown && (
              <path
                d={totalLinePath}
                fill="none"
                stroke="#94A3B8"
                strokeWidth="1.2"
                strokeDasharray="3 3"
                opacity="0.65"
              />
            )}
          </>
        )}

        {/* Calm empty-state baseline when all 14 days are 0 */}
        {clientSums.grandTotal === 0 && (
          <g>
            <line
              x1={chartLeft}
              y1={chartBottom - 1.5}
              x2={chartRight}
              y2={chartBottom - 1.5}
              stroke="#93C5FD"
              strokeWidth="2"
              opacity="0.7"
            />
            <text
              x={(chartLeft + chartRight) / 2}
              y={(chartTop + chartBottom) / 2}
              textAnchor="middle"
              fill="#526074"
              fontSize="13"
              fontWeight="500"
            >
              {tx('暂无对话', 'No chats')}
            </text>
          </g>
        )}

        {/* Multi-client smooth spline areas & strokes */}
        {clientCurves.map((curve) => {
          const isFocused = focusClient === curve.client;
          const visible =
            focusClient === 'all' ? curve.sum > 0 : isFocused;
          if (!visible) return null;

          return (
            <g key={curve.client}>
              <path
                d={curve.areaPath}
                fill={`url(#${uid}-area-${curve.client})`}
                opacity={isFocused ? 1 : 0.85}
              />
              <path
                d={curve.linePath}
                pathLength={100}
                fill="none"
                stroke={curve.hex}
                strokeWidth={isFocused ? '2.5' : '2.1'}
                strokeLinecap="round"
                strokeLinejoin="round"
                strokeDasharray="104"
                strokeDashoffset="0"
                className="spline-draw-path"
              />
            </g>
          );
        })}

        {/* Vertical interactive ola-interpolated hover guide line */}
        <line
          ref={guideLineRef}
          x1={chartLeft}
          y1={chartTop}
          x2={chartLeft}
          y2={chartBottom}
          stroke="#2563EB"
          strokeWidth="1.25"
          strokeDasharray="3 3"
          opacity="0"
          className="pointer-events-none"
        />

        {/* Active data dots on curves */}
        {days.map((day, idx) => {
          const x = chartLeft + idx * stepX;
          const isHover = hoverIdx === idx;
          const showDate =
            idx === 0 || idx === 4 || idx === 9 || idx === days.length - 1;
          const hitW = stepX;
          const hitX = idx === 0 ? chartLeft - 6 : x - hitW / 2;

          return (
            <g
              key={`${day.rawDate}-${idx}`}
              className="cursor-pointer"
              onMouseEnter={() => setHoverIdx(idx)}
              onMouseLeave={() => setHoverIdx(null)}
            >
              <rect
                x={hitX}
                y={chartTop - 4}
                width={hitW}
                height={plotH + 26}
                fill="transparent"
              >
                <title>{`${day.dateLabel}: ${tx('共', 'Total')} ${day.total} (Antigravity ${day.antigravity}, ChatGPT ${day.codex}, Claude ${day.claude}, T3 ${day.t3})`}</title>
              </rect>

              {clientSums.hasClientBreakdown ? (
                clientCurves.map((curve) => {
                  const visible =
                    focusClient === 'all'
                      ? curve.sum > 0
                      : focusClient === curve.client;
                  if (!visible) return null;
                  const pt = curve.pts[idx];
                  if (!pt || (pt.val === 0 && !isHover)) return null;
                  return (
                    <circle
                      key={curve.client}
                      cx={pt.x}
                      cy={pt.y}
                      r={isHover ? 4.3 : 2.7}
                      fill="#FFFFFF"
                      stroke={curve.hex}
                      strokeWidth={isHover ? '2.2' : '1.8'}
                    />
                  );
                })
              ) : (
                day.total > 0 && (
                  <circle
                    cx={x}
                    cy={totalPts[idx]?.y ?? chartBottom}
                    r={isHover ? 4.5 : 3}
                    fill="#FFFFFF"
                    stroke="#2563EB"
                    strokeWidth={isHover ? '2.3' : '1.8'}
                  />
                )
              )}

              {showDate && (
                <text
                  x={x}
                  y={chartBottom + 18}
                  textAnchor={
                    idx === 0
                      ? 'start'
                      : idx === days.length - 1
                        ? 'end'
                        : 'middle'
                  }
                  fill={isHover ? '#1D4ED8' : '#526074'}
                  fontWeight={isHover ? '700' : '500'}
                  fontSize="11"
                >
                  {day.dateLabel}
                </text>
              )}
            </g>
          );
        })}

        {/* Floating Ink Pill Tooltip — smoothly scrubbed via ola physics */}
        <g
          ref={tooltipGroupRef}
          transform={`translate(${chartLeft + 92}, ${chartTop + 2})`}
          opacity="0"
          className="pointer-events-none"
        >
          {displayHoveredDay && (
            <>
              <rect
                x="-90"
                y="0"
                width="180"
                height={clientSums.hasClientBreakdown ? '38' : '22'}
                rx="8"
                fill="#0F172A"
                opacity="0.94"
              />
              <text
                x="0"
                y="14"
                textAnchor="middle"
                fill="#FFFFFF"
                fontSize="10.5"
                fontWeight="700"
              >
                {`${displayHoveredDay.dateLabel} · ${tx('合计', 'Total')} ${displayHoveredDay.total} ${tx('次对话', 'chats')}`}
              </text>
              {clientSums.hasClientBreakdown && (
                <text
                  x="0"
                  y="29"
                  textAnchor="middle"
                  fill="#CBD5E1"
                  fontSize="9.5"
                  fontWeight="500"
                >
                  {`AG ${displayHoveredDay.antigravity} · GPT ${displayHoveredDay.codex} · Claude ${displayHoveredDay.claude} · T3 ${displayHoveredDay.t3}`}
                </text>
              )}
            </>
          )}
        </g>
      </svg>
    </div>
  );
}

/**
 * 4-Client Activity Distribution (`多客户端分布` — strictly focused on
 * Antigravity, ChatGPT, Claude, and T3 without legacy Cindy clutter).
 */
export function ClientActivityChart({ items }: { items: ClientActivityCount[] }) {
  const { clientLabel, tx } = useI18n();
  const uid = useId().replace(/:/g, '');

  const map = new Map<ClientSource, { total: number; handoffs: number; sessions: number }>();
  for (const item of items) {
    map.set(item.client_source, {
      total: safeNum(item.total),
      handoffs: safeNum(item.handoffs),
      sessions: safeNum(item.sessions),
    });
  }

  const rows = PRIMARY_CLIENT_ORDER.map((key) => {
    const theme = CLIENT_BRAND_THEMES[key];
    const stats = map.get(key) ?? { total: 0, handoffs: 0, sessions: 0 };
    return {
      key,
      label: clientLabel(key),
      hex: theme.hex,
      hexEnd: theme.hexEnd,
      ...stats,
    };
  });

  const sumTotal = rows.reduce((acc, r) => acc + r.total, 0);
  const maxVal = Math.max(1, ...rows.map((r) => r.total));

  return (
    <svg
      viewBox="0 0 380 212"
      className="w-full h-[212px] min-h-[200px] block"
      role="img"
      aria-label={tx('客户端分布', 'Client share')}
    >
      <defs>
        {rows.map((r) => (
          <linearGradient
            key={r.key}
            id={`${uid}-client-${r.key}`}
            x1="0%"
            y1="0%"
            x2="100%"
            y2="0%"
          >
            <stop offset="0%" stopColor={r.hex} />
            <stop offset="100%" stopColor={r.hexEnd} />
          </linearGradient>
        ))}
      </defs>

      {rows.map((row, idx) => {
        const y = 10 + idx * 49;
        const barW = Math.round((row.total / maxVal) * 296);
        const pct = sumTotal > 0 ? Math.round((row.total / sumTotal) * 100) : 0;

        return (
          <g key={row.key} className="chart-bar-group">
            <title>{`${row.label}: ${row.total} (${tx('会话', 'Sessions')} ${row.sessions}, ${tx('进展', 'Notes')} ${row.handoffs})`}</title>
            <circle cx="10" cy={y + 8} r="4.5" fill={row.hex} />
            <text
              x="22"
              y={y + 12}
              textAnchor="start"
              fill="#0F172A"
              fontSize="13"
              fontWeight="600"
            >
              {row.label}
            </text>

            <text
              x="332"
              y={y + 12}
              textAnchor="end"
              fill={row.total > 0 ? '#0F172A' : '#526074'}
              fontSize="13.5"
              fontWeight="700"
            >
              {row.total}
            </text>
            <text
              x="374"
              y={y + 12}
              textAnchor="end"
              fill="#526074"
              fontSize="12"
              fontWeight="500"
            >
              {pct}%
            </text>

            <rect
              x="6"
              y={y + 22}
              width="368"
              height="9"
              rx="4.5"
              fill="#EEF2F7"
            />
            {barW > 0 && (
              <rect
                x="6"
                y={y + 22}
                width={Math.max(10, Math.round((row.total / maxVal) * 368))}
                height="9"
                rx="4.5"
                fill={`url(#${uid}-client-${row.key})`}
                className="chart-bar-fill chart-bar-h"
                style={{ transition: 'width 240ms cubic-bezier(0.22, 1, 0.36, 1)' }}
              />
            )}
          </g>
        );
      })}
    </svg>
  );
}

/**
 * 7-Day Project Chat Line Chart (X = 天数, Y = 聊天次数).
 * Uses monotone cubic Hermite splines so curves never dip below the 0 baseline.
 */
export function ProjectChatLineChart({
  values,
  dates,
  status,
  size = 'compact',
  label,
}: {
  values: number[];
  dates?: string[];
  status: ProjectStatus;
  size?: 'compact' | 'lg';
  label?: string;
}) {
  const { tx } = useI18n();
  const uid = useId().replace(/:/g, '');
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);
  const theme = PROJECT_STATUS_THEMES[status] ?? PROJECT_STATUS_THEMES.in_progress;

  const padded =
    values.length >= 7
      ? values.slice(-7).map((v) => safeNum(v))
      : [...Array<number>(7 - values.length).fill(0), ...values.map((v) => safeNum(v))];

  const fallbackDates = fallbackLastNDates(7);
  const dateLabels =
    dates && dates.length >= 7
      ? dates.slice(-7).map((d, i) => formatShortDate(d, fallbackDates[i]))
      : fallbackDates;

  const total7d = padded.reduce((acc, v) => acc + v, 0);
  const maxV = Math.max(1, ...padded);
  const hasAny = total7d > 0;

  const isLg = size === 'lg';
  const w = isLg ? 360 : 236;
  const h = isLg ? 124 : 84;
  const chartLeft = isLg ? 30 : 24;
  const chartRight = w - (isLg ? 14 : 10);
  const chartTop = isLg ? 16 : 11;
  const chartBottom = isLg ? 98 : 64;
  const plotW = chartRight - chartLeft;
  const plotH = chartBottom - chartTop;
  const stepX = plotW / (padded.length - 1);

  const pts = padded.map((v, i) => ({
    x: chartLeft + i * stepX,
    y: hasAny ? chartBottom - (v / maxV) * (plotH - 4) : chartBottom - 2,
    v,
    date: dateLabels[i],
  }));

  const linePath = buildMonotoneSplinePath(pts);
  const areaPath = buildClosedAreaPath(linePath, pts, chartBottom);
  const hovered = hoverIdx !== null ? pts[hoverIdx] ?? null : null;

  const yTicks =
    maxV >= 2
      ? [
          { val: 0, y: chartBottom },
          { val: Math.round(maxV / 2), y: chartBottom - (plotH - 4) * 0.5 },
          { val: maxV, y: chartTop + 4 },
        ]
      : [
          { val: 0, y: chartBottom },
          { val: maxV, y: chartTop + 4 },
        ];

  return (
    <div className="w-full select-none">
      <div className="mb-1 flex items-center justify-between gap-1 text-[12px] leading-tight">
        <span className="text-[#475569] font-medium truncate">
          {tx('近7天对话', 'Chats · 7d')}
        </span>
        <span
          className="font-semibold tabular-nums whitespace-nowrap"
          style={{ color: hovered ? theme.hex : '#0F172A' }}
        >
          {hovered
            ? `${hovered.date} · ${hovered.v}${tx('次', '')}`
            : tx(`${total7d}次`, `${total7d}`)}
        </span>
      </div>

      <svg
        viewBox={`0 0 ${w} ${h}`}
        className={`w-full block overflow-visible ${isLg ? 'h-[124px] min-h-[118px]' : 'h-[80px] min-h-[76px]'}`}
        role="img"
        aria-label={label ?? tx('近7天每日聊天次数折线图', '7-day daily chat count line chart')}
      >
        <defs>
          <linearGradient id={`${uid}-sp-fill`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor={theme.hex} stopOpacity={hasAny ? 0.16 : 0.05} />
            <stop offset="100%" stopColor={theme.hexEnd} stopOpacity="0.01" />
          </linearGradient>
          <linearGradient id={`${uid}-sp-stroke`} x1="0" y1="0" x2="1" y2="0">
            <stop offset="0%" stopColor={theme.hex} />
            <stop offset="100%" stopColor={theme.hexEnd} />
          </linearGradient>
        </defs>

        <line
          x1={chartLeft}
          y1={chartTop}
          x2={chartLeft}
          y2={chartBottom}
          stroke="#E3E8F0"
          strokeWidth="1"
        />

        {yTicks.map((t) => (
          <g key={`${t.val}-${t.y.toFixed(0)}`}>
            <line
              x1={chartLeft}
              y1={t.y}
              x2={chartRight}
              y2={t.y}
              stroke={t.val === 0 ? '#CBD5E1' : '#EDF1F7'}
              strokeWidth="1"
              strokeDasharray={t.val === 0 ? undefined : '2.5 3'}
            />
            <text
              x={chartLeft - 6}
              y={t.y + 3.5}
              textAnchor="end"
              fill="#526074"
              fontSize={isLg ? '10.5' : '9.5'}
              fontWeight="600"
            >
              {t.val}
            </text>
          </g>
        ))}

        <path d={areaPath} fill={`url(#${uid}-sp-fill)`} />
        <path
          d={linePath}
          pathLength={100}
          fill="none"
          stroke={`url(#${uid}-sp-stroke)`}
          strokeWidth={hasAny ? (isLg ? '2.3' : '2') : '1.4'}
          strokeOpacity={hasAny ? 1 : 0.45}
          strokeLinecap="round"
          strokeLinejoin="round"
          className="chat-line-draw"
        />

        {hovered && (
          <line
            x1={hovered.x}
            y1={chartTop}
            x2={hovered.x}
            y2={chartBottom}
            stroke={theme.hex}
            strokeWidth="1"
            strokeDasharray="2 2"
            opacity="0.55"
          />
        )}

        {pts.map((pt, i) => {
          const isHover = hoverIdx === i;
          const showXTick = isLg || i === 0 || i === 3 || i === 6 || isHover;
          const hitW = stepX;
          const hitX = i === 0 ? chartLeft - 4 : pt.x - hitW / 2;
          const anchor = i === 0 ? 'start' : i === pts.length - 1 ? 'end' : 'middle';

          return (
            <g
              key={pt.date || i}
              className="cursor-pointer"
              onMouseEnter={() => setHoverIdx(i)}
              onMouseLeave={() => setHoverIdx(null)}
            >
              <rect
                x={hitX}
                y={chartTop - 4}
                width={hitW}
                height={plotH + 22}
                fill="transparent"
              >
                <title>{`${pt.date}: ${pt.v} ${tx('次聊天', 'chats')}`}</title>
              </rect>

              {(pt.v > 0 || isHover || i === pts.length - 1) && (
                <g>
                  {isHover && (
                    <circle
                      cx={pt.x}
                      cy={pt.y}
                      r={isLg ? 7.5 : 6}
                      fill={theme.hex}
                      opacity="0.18"
                    />
                  )}
                  <circle
                    cx={pt.x}
                    cy={pt.y}
                    r={isHover ? (isLg ? 4.4 : 3.8) : pt.v > 0 ? (isLg ? 3.2 : 2.6) : 2}
                    fill="#FFFFFF"
                    stroke={pt.v > 0 || isHover ? theme.hex : '#94A3B8'}
                    strokeWidth={isHover ? '2.2' : '1.7'}
                    className="chat-node-dot"
                    style={{ animationDelay: `${i * 45}ms` }}
                  />
                </g>
              )}

              {showXTick && (
                <text
                  x={pt.x}
                  y={chartBottom + (isLg ? 16 : 14)}
                  textAnchor={anchor}
                  fill={isHover ? theme.hex : '#526074'}
                  fontSize={isLg ? '10.5' : '9.5'}
                  fontWeight={isHover ? '700' : '500'}
                >
                  {pt.date}
                </text>
              )}
            </g>
          );
        })}

        {hovered && (
          <g
            transform={`translate(${Math.min(Math.max(hovered.x, chartLeft + 34), chartRight - 34)}, ${Math.max(chartTop + 2, hovered.y - 18)})`}
            className="pointer-events-none"
          >
            <rect
              x="-34"
              y="-10"
              width="68"
              height="18"
              rx="6"
              fill="#0F172A"
              opacity="0.92"
            />
            <text
              x="0"
              y="2.5"
              textAnchor="middle"
              fill="#FFFFFF"
              fontSize="9.5"
              fontWeight="600"
            >
              {`${hovered.date} · ${hovered.v}${tx('次', '')}`}
            </text>
          </g>
        )}
      </svg>
    </div>
  );
}

/** Backward-compatible compact 7-day sparkline wrapper for modals. */
export function ProjectSparkline({
  values,
  dates,
  status,
  label,
}: {
  values: number[];
  dates?: string[];
  status: ProjectStatus;
  label?: string;
}) {
  return (
    <div className="w-[168px] shrink-0">
      <ProjectChatLineChart
        values={values}
        dates={dates}
        status={status}
        size="compact"
        label={label}
      />
    </div>
  );
}

/**
 * Per-Project Smooth Spline Activity Chart (clean area spline, zero bar+line collision).
 */
export function ProjectActivityChart({
  series,
  clients,
}: {
  series: DailyActivityPoint[];
  clients: ClientActivityCount[];
}) {
  const { tx } = useI18n();
  const uid = useId().replace(/:/g, '');
  const points = series.slice(-14);
  const maxTotal = Math.max(1, ...points.map((p) => safeNum(p.total)));
  const totalClients = clients
    .filter((c) => c.client_source !== 'cindy')
    .reduce((acc, c) => acc + safeNum(c.total), 0);

  const chartLeft = 32;
  const chartRight = 442;
  const chartTop = 16;
  const chartBottom = 140;
  const plotW = chartRight - chartLeft;
  const plotH = chartBottom - chartTop;

  const stepX = points.length > 1 ? plotW / (points.length - 1) : plotW;

  const linePts = points.map((pt, idx) => ({
    x: chartLeft + idx * stepX,
    y: chartBottom - (safeNum(pt.total) / maxTotal) * (plotH - 6),
    total: safeNum(pt.total),
    date: pt.date,
  }));
  const linePath = buildMonotoneSplinePath(linePts);
  const areaPath = buildClosedAreaPath(linePath, linePts, chartBottom);

  return (
    <svg
      viewBox="0 0 460 184"
      className="w-full h-46 min-h-[180px] block"
      role="img"
      aria-label={tx('单项目活跃趋势曲线', 'Per-project activity spline chart')}
    >
      <defs>
        <linearGradient id={`${uid}-p-area`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#2563EB" stopOpacity="0.22" />
          <stop offset="100%" stopColor="#06B6D4" stopOpacity="0.01" />
        </linearGradient>
        <linearGradient id={`${uid}-p-stroke`} x1="0" y1="0" x2="1" y2="0">
          <stop offset="0%" stopColor="#2563EB" />
          <stop offset="100%" stopColor="#06B6D4" />
        </linearGradient>
      </defs>

      <line x1={chartLeft} y1={chartBottom} x2={chartRight} y2={chartBottom} stroke="#CBD5E1" strokeWidth="1" />
      <line x1={chartLeft} y1={chartTop + 6} x2={chartRight} y2={chartTop + 6} stroke="#E8EDF5" strokeDasharray="4 4" strokeWidth="1" />
      <text x={chartLeft - 6} y={chartBottom + 4} textAnchor="end" fill="#526074" fontSize="11">
        0
      </text>
      <text x={chartLeft - 6} y={chartTop + 10} textAnchor="end" fill="#526074" fontSize="11">
        {maxTotal}
      </text>

      {points.length === 0 ? (
        <g>
          <rect x={chartLeft + 10} y={chartBottom - 3} width={plotW - 20} height="3" rx="1.5" fill="#E3E8F0" />
          <text
            x={(chartLeft + chartRight) / 2}
            y={(chartTop + chartBottom) / 2}
            textAnchor="middle"
            fill="#526074"
            fontSize="12.5"
          >
            {tx('暂无活动', 'No activity')}
          </text>
        </g>
      ) : (
        <>
          {areaPath && <path d={areaPath} fill={`url(#${uid}-p-area)`} />}
          {linePath && (
            <path
              d={linePath}
              pathLength={100}
              fill="none"
              stroke={`url(#${uid}-p-stroke)`}
              strokeWidth="2.2"
              strokeLinecap="round"
              className="chat-line-draw"
            />
          )}
          {linePts.map((pt, idx) => (
            <g key={pt.date || idx}>
              <title>{`${pt.date}: ${pt.total}`}</title>
              {(pt.total > 0 || idx === linePts.length - 1) && (
                <circle
                  cx={pt.x}
                  cy={pt.y}
                  r={pt.total > 0 ? 3.2 : 2.2}
                  fill="#FFFFFF"
                  stroke={pt.total > 0 ? '#2563EB' : '#64748B'}
                  strokeWidth="1.8"
                />
              )}
              {(idx === 0 || idx === linePts.length - 1 || idx === Math.floor(linePts.length / 2)) && (
                <text
                  x={pt.x}
                  y={chartBottom + 17}
                  textAnchor={idx === 0 ? 'start' : idx === linePts.length - 1 ? 'end' : 'middle'}
                  fill="#526074"
                  fontSize="11"
                >
                  {(pt.date || '').slice(5)}
                </text>
              )}
            </g>
          ))}
        </>
      )}

      <text x={chartLeft} y="177" fill="#475569" fontSize="12" fontWeight="500">
        {tx(`交互总计：${totalClients}`, `Interactions: ${totalClients}`)}
      </text>
    </svg>
  );
}

export function MobileMetricsChart({ items }: { items: StatusCount[] }) {
  const { statusLabel, tx } = useI18n();
  const uid = useId().replace(/:/g, '');

  const counts = new Map<ProjectStatus, number>();
  for (const item of items) {
    counts.set(item.status, safeNum(item.count));
  }
  const rows = STATUS_ORDER.slice(0, 4).map((key) => {
    const theme = PROJECT_STATUS_THEMES[key];
    return {
      key,
      label: statusLabel(key),
      color: theme.hex,
      colorEnd: theme.hexEnd,
      count: counts.get(key) ?? 0,
    };
  });
  const maxVal = Math.max(1, ...rows.map((r) => r.count));

  return (
    <svg
      viewBox="0 0 330 128"
      className="w-full h-32 min-h-[128px] block"
      role="img"
      aria-label={tx('移动端项目状态统计', 'Mobile project metrics chart')}
    >
      <defs>
        {rows.map((r) => (
          <linearGradient key={r.key} id={`${uid}-m-${r.key}`} x1="0%" y1="0%" x2="100%" y2="0%">
            <stop offset="0%" stopColor={r.color} />
            <stop offset="100%" stopColor={r.colorEnd} />
          </linearGradient>
        ))}
      </defs>
      {rows.map((row, idx) => {
        const y = 10 + idx * 29;
        const barW = Math.round((row.count / maxVal) * 194);
        return (
          <g key={row.key} className="chart-bar-group">
            <text x="76" y={y + 15} textAnchor="end" fill="#334155" fontSize="12" fontWeight="600">
              {row.label}
            </text>
            <rect x="86" y={y + 5} width="194" height="11" rx="5.5" fill="#EDF1F7" />
            {barW > 0 && (
              <rect
                x="86"
                y={y + 5}
                width={Math.max(8, barW)}
                height="11"
                rx="5.5"
                fill={`url(#${uid}-m-${row.key})`}
                className="chart-bar-fill chart-bar-h"
              />
            )}
            <text
              x="290"
              y={y + 15}
              fill={row.count > 0 ? '#0F172A' : '#526074'}
              fontSize="12.5"
              fontWeight="700"
            >
              {row.count}
            </text>
          </g>
        );
      })}
    </svg>
  );
}

function formatCompactAxisValue(raw: number): string {
  const n = Number.isFinite(raw) ? Math.max(0, raw) : 0;
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(1)}B`;
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return String(Math.round(n));
}

export function UsageDailyTrendChart({
  daily,
}: {
  daily: UsageDailyPointDto[];
}) {
  const { tx } = useI18n();
  const uid = useId().replace(/:/g, '');
  const [metric, setMetric] = useState<'tokens' | 'requests'>('tokens');
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  const points = useMemo(() => daily.slice(-30), [daily]);
  const maxVal = useMemo(() => {
    let peak = 1;
    for (const pt of points) {
      const v = metric === 'tokens' ? safeNum(pt.total_tokens) : safeNum(pt.requests);
      if (v > peak) peak = v;
    }
    return peak;
  }, [metric, points]);

  const chartLeft = 48;
  const chartRight = 542;
  const chartTop = 18;
  const chartBottom = 166;
  const plotW = chartRight - chartLeft;
  const plotH = chartBottom - chartTop;

  const coords = useMemo(() => {
    const n = points.length;
    if (n === 0) return [];
    return points.map((pt, idx) => {
      const val = metric === 'tokens' ? safeNum(pt.total_tokens) : safeNum(pt.requests);
      const x = n === 1 ? chartLeft + plotW / 2 : chartLeft + (idx * plotW) / (n - 1);
      const y = chartBottom - (val / maxVal) * (plotH - 10);
      return {
        x,
        y,
        val,
        day: pt.day,
        shortDate: formatShortDate(pt.day, String(idx + 1)),
        tokens: safeNum(pt.total_tokens),
        requests: safeNum(pt.requests),
      };
    });
  }, [maxVal, metric, plotH, plotW, points]);

  const linePath = useMemo(() => buildMonotoneSplinePath(coords), [coords]);
  const areaPath = useMemo(
    () => buildClosedAreaPath(linePath, coords, chartBottom),
    [coords, linePath],
  );
  const hovered = hoverIdx !== null ? coords[hoverIdx] ?? null : null;

  return (
    <div data-testid="usage-daily-trend-chart" className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-[15px] font-semibold text-[#0F172A]">
          {tx('每日趋势', 'Daily Trend')}
        </div>
        <div className="inline-flex items-center rounded-lg border border-[#E3E8F0] bg-[#F1F4F9] p-0.5">
          <button
            type="button"
            onClick={() => setMetric('tokens')}
            className={`rounded-md px-2.5 py-0.5 text-[12px] font-semibold ${
              metric === 'tokens'
                ? 'bg-white text-[#0F172A] shadow-xs'
                : 'text-[#475569] hover:text-[#0F172A]'
            }`}
          >
            {tx('Token', 'Tokens')}
          </button>
          <button
            type="button"
            onClick={() => setMetric('requests')}
            className={`rounded-md px-2.5 py-0.5 text-[12px] font-semibold ${
              metric === 'requests'
                ? 'bg-white text-[#0F172A] shadow-xs'
                : 'text-[#475569] hover:text-[#0F172A]'
            }`}
          >
            {tx('请求', 'Reqs')}
          </button>
        </div>
      </div>

      <svg
        viewBox="0 0 560 202"
        className="w-full h-50 min-h-[188px] block"
        role="img"
        aria-label={tx('每日用量趋势图', 'Daily usage trend chart')}
        onMouseLeave={() => setHoverIdx(null)}
      >
        <defs>
          <linearGradient id={`${uid}-u-area`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#2563EB" stopOpacity="0.18" />
            <stop offset="100%" stopColor="#06B6D4" stopOpacity="0.02" />
          </linearGradient>
          <linearGradient id={`${uid}-u-stroke`} x1="0" y1="0" x2="1" y2="0">
            <stop offset="0%" stopColor="#2563EB" />
            <stop offset="100%" stopColor="#06B6D4" />
          </linearGradient>
        </defs>

        <line x1={chartLeft} y1={chartBottom} x2={chartRight} y2={chartBottom} stroke="#CBD5E1" strokeWidth="1" />
        {maxVal >= 2 && (
          <>
            <line
              x1={chartLeft}
              y1={chartTop + plotH / 2}
              x2={chartRight}
              y2={chartTop + plotH / 2}
              stroke="#E8EDF5"
              strokeDasharray="4 4"
              strokeWidth="1"
            />
            <text x={chartLeft - 8} y={chartTop + plotH / 2 + 4} textAnchor="end" fill="#526074" fontSize="11">
              {formatCompactAxisValue(maxVal / 2)}
            </text>
          </>
        )}
        <line
          x1={chartLeft}
          y1={chartTop + 6}
          x2={chartRight}
          y2={chartTop + 6}
          stroke="#E8EDF5"
          strokeDasharray="4 4"
          strokeWidth="1"
        />

        <text x={chartLeft - 8} y={chartBottom + 4} textAnchor="end" fill="#526074" fontSize="11">
          0
        </text>
        <text x={chartLeft - 8} y={chartTop + 10} textAnchor="end" fill="#526074" fontSize="11">
          {formatCompactAxisValue(maxVal)}
        </text>

        {coords.length === 0 ? (
          <g>
            <rect x={chartLeft + 12} y={chartBottom - 3} width={plotW - 24} height="3" rx="1.5" fill="#E3E8F0" />
            <text
              x={(chartLeft + chartRight) / 2}
              y={(chartTop + chartBottom) / 2}
              textAnchor="middle"
              fill="#526074"
              fontSize="12.5"
            >
              {tx('暂无数据', 'No data')}
            </text>
          </g>
        ) : (
          <>
            {areaPath && <path d={areaPath} fill={`url(#${uid}-u-area)`} />}
            {coords.length >= 2 && linePath && (
              <path
                d={linePath}
                pathLength={100}
                fill="none"
                stroke={`url(#${uid}-u-stroke)`}
                strokeWidth="2.3"
                strokeLinecap="round"
                className="chat-line-draw"
              />
            )}

            {hovered && (
              <line
                x1={hovered.x}
                y1={chartTop}
                x2={hovered.x}
                y2={chartBottom}
                stroke="#93C5FD"
                strokeDasharray="3 3"
                strokeWidth="1"
              />
            )}

            {coords.map((pt, idx) => {
              const showLabel =
                coords.length <= 7 ||
                idx === 0 ||
                idx === coords.length - 1 ||
                idx === Math.floor(coords.length / 2);
              const hitW = coords.length > 1 ? Math.max(14, plotW / coords.length) : 48;
              return (
                <g key={pt.day || idx} onMouseEnter={() => setHoverIdx(idx)}>
                  <title>{`${pt.day}: ${pt.tokens.toLocaleString()} tokens / ${pt.requests.toLocaleString()} reqs`}</title>
                  <rect
                    x={pt.x - hitW / 2}
                    y={chartTop}
                    width={hitW}
                    height={plotH}
                    fill="transparent"
                  />
                  <circle
                    cx={pt.x}
                    cy={pt.y}
                    r={hoverIdx === idx ? 4.5 : coords.length <= 14 ? 3 : 2.2}
                    fill="#FFFFFF"
                    stroke={hoverIdx === idx ? '#1D4ED8' : '#2563EB'}
                    strokeWidth="2"
                  />
                  {showLabel && (
                    <text
                      x={pt.x}
                      y={chartBottom + 18}
                      textAnchor={
                        coords.length === 1
                          ? 'middle'
                          : idx === 0
                            ? 'start'
                            : idx === coords.length - 1
                              ? 'end'
                              : 'middle'
                      }
                      fill="#526074"
                      fontSize="11"
                    >
                      {pt.shortDate}
                    </text>
                  )}
                </g>
              );
            })}

            {hovered && (
              <g
                transform={`translate(${Math.min(Math.max(hovered.x, chartLeft + 62), chartRight - 62)}, ${Math.max(chartTop + 14, hovered.y - 16)})`}
                className="pointer-events-none"
              >
                <rect x="-60" y="-12" width="120" height="22" rx="6" fill="#0F172A" opacity="0.94" />
                <text x="0" y="3" textAnchor="middle" fill="#FFFFFF" fontSize="11" fontWeight="600">
                  {`${hovered.shortDate} · ${formatCompactAxisValue(hovered.val)}`}
                </text>
              </g>
            )}
          </>
        )}
      </svg>
    </div>
  );
}

const PROVIDER_PALETTE = [
  ['#2563EB', '#0EA5E9'],
  ['#7C3AED', '#A855F7'],
  ['#059669', '#10B981'],
  ['#D97706', '#F59E0B'],
  ['#0891B2', '#06B6D4'],
  ['#E11D48', '#FB7185'],
];

export function UsageProviderShareChart({
  items,
}: {
  items: UsageProviderBreakdownDto[];
}) {
  const { tx } = useI18n();
  const uid = useId().replace(/:/g, '');
  const top = useMemo(() => items.slice(0, 6), [items]);
  const totalTokens = useMemo(
    () => top.reduce((sum, item) => sum + safeNum(item.total_tokens), 0),
    [top],
  );
  const maxTokens = useMemo(
    () => Math.max(1, ...top.map((item) => safeNum(item.total_tokens))),
    [top],
  );
  const rowCount = Math.max(1, top.length);
  const viewH = top.length === 0 ? 184 : Math.max(140, 20 + rowCount * 30);

  return (
    <div data-testid="usage-provider-share-chart" className="space-y-3">
      <div className="flex items-center justify-between gap-2">
        <div className="text-[15px] font-semibold text-[#0F172A]">
          {tx('渠道分布', 'By Provider')}
        </div>
        <span className="text-[12px] font-medium text-[#526074] tabular-nums">
          {tx(`${items.length} 个`, `${items.length}`)}
        </span>
      </div>

      <svg
        viewBox={`0 0 420 ${viewH}`}
        className="w-full h-50 min-h-[188px] block"
        role="img"
        aria-label={tx('渠道 Token 分布图', 'Provider token share chart')}
      >
        <defs>
          {PROVIDER_PALETTE.map(([c0, c1], idx) => (
            <linearGradient key={idx} id={`${uid}-prov-${idx}`} x1="0%" y1="0%" x2="100%" y2="0%">
              <stop offset="0%" stopColor={c0} />
              <stop offset="100%" stopColor={c1} />
            </linearGradient>
          ))}
        </defs>

        {top.length === 0 ? (
          <g>
            <rect x="20" y="156" width="380" height="3" rx="1.5" fill="#E3E8F0" />
            <text x="210" y="88" textAnchor="middle" fill="#526074" fontSize="12.5">
              {tx('暂无数据', 'No data')}
            </text>
          </g>
        ) : (
          top.map((row, idx) => {
            const y = 12 + idx * 30;
            const tok = safeNum(row.total_tokens);
            const barW = Math.round((tok / maxTokens) * 204);
            const pct = totalTokens > 0 ? Math.round((tok / totalTokens) * 100) : 0;
            const label =
              row.provider.length > 13 ? `${row.provider.slice(0, 12)}…` : row.provider;
            return (
              <g key={row.provider || idx}>
                <title>
                  {`${row.provider}: ${tok.toLocaleString()} tokens (${safeNum(row.requests).toLocaleString()} reqs)`}
                </title>
                <text x="98" y={y + 15} textAnchor="end" fill="#334155" fontSize="12.5" fontWeight="600">
                  {label}
                </text>
                <rect x="108" y={y + 5} width="204" height="10" rx="5" fill="#EDF1F7" />
                {tok > 0 && (
                  <rect
                    x="108"
                    y={y + 5}
                    width={Math.max(8, barW)}
                    height="10"
                    rx="5"
                    fill={`url(#${uid}-prov-${idx % PROVIDER_PALETTE.length})`}
                  />
                )}
                <text x="320" y={y + 15} fill="#0F172A" fontSize="12" fontWeight="600">
                  {`${formatCompactAxisValue(tok)} (${pct}%)`}
                </text>
              </g>
            );
          })
        )}
      </svg>
    </div>
  );
}
