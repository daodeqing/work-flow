import { useId } from 'react';
import { useI18n } from '../i18n';
import type { ProjectStatus, StatusCount } from '../types/api';
import { PROJECT_STATUS_THEMES } from './StatusBadge';

const STATUS_ORDER: ProjectStatus[] = [
  'in_progress',
  'incubating',
  'completed',
  'paused',
  'archived',
];

function safeNum(val: number | undefined | null): number {
  return typeof val === 'number' && Number.isFinite(val) ? Math.max(0, val) : 0;
}

/** Compact 7-day sparkline used in discovery/mobile cards (zero idle animations). */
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
  const { tx } = useI18n();
  const uid = useId().replace(/:/g, '');
  const theme = PROJECT_STATUS_THEMES[status] ?? PROJECT_STATUS_THEMES.in_progress;
  const pts = (values && values.length > 0 ? values : [0, 0]).map((v) => safeNum(v));
  const maxVal = Math.max(1, ...pts);
  const w = 160;
  const h = 34;
  const padX = 4;
  const padY = 5;
  const stepX = pts.length > 1 ? (w - padX * 2) / (pts.length - 1) : 0;

  const coords = pts.map((v, i) => ({
    x: padX + i * stepX,
    y: h - padY - (v / maxVal) * (h - padY * 2),
    v,
    date: dates?.[i] ?? '',
  }));

  const polyPoints = coords.map((c) => `${c.x.toFixed(1)},${c.y.toFixed(1)}`).join(' ');
  const last = coords[coords.length - 1];

  return (
    <div className="w-[168px] shrink-0">
      <svg
        viewBox={`0 0 ${w} ${h}`}
        className="block h-[34px] w-full"
        role="img"
        aria-label={label ?? tx('近 7 天活跃趋势', '7-day activity sparkline')}
      >
        <defs>
          <linearGradient id={`${uid}-spark`} x1="0" y1="0" x2="1" y2="0">
            <stop offset="0%" stopColor={theme.hex} />
            <stop offset="100%" stopColor={theme.hexEnd} />
          </linearGradient>
        </defs>
        <line
          x1={padX}
          y1={h - padY}
          x2={w - padX}
          y2={h - padY}
          stroke="#E5E9F0"
          strokeWidth="1"
        />
        <polyline
          fill="none"
          stroke={`url(#${uid}-spark)`}
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
          points={polyPoints}
        />
        {last && (
          <circle
            cx={last.x}
            cy={last.y}
            r="2.6"
            fill="#FFFFFF"
            stroke={theme.hex}
            strokeWidth="1.6"
          >
            <title>{last.date ? `${last.date}: ${last.v}` : String(last.v)}</title>
          </circle>
        )}
      </svg>
    </div>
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
