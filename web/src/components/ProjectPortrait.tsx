import { useId, useMemo } from 'react';
import type { ProjectStatus } from '../types/api';
import { PROJECT_STATUS_THEMES } from './StatusBadge';

/** Deterministic FNV-1a hash for stable procedural portraits. */
function hashString(input: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < input.length; i += 1) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** Extract a clean 1-2 char monogram supporting both CJK and Latin project names. */
function extractMonogram(name: string): string {
  const cleaned = (name || 'WP').trim();
  if (!cleaned) return 'WP';
  // If first char is CJK, take up to 2 CJK chars (or 1 if followed by ASCII)
  const cjkMatch = cleaned.match(/[\u4e00-\u9fff]/g);
  if (cjkMatch && /^[\u4e00-\u9fff]/.test(cleaned)) {
    return cleaned.slice(0, Math.min(2, cjkMatch.length >= 2 && /^[\u4e00-\u9fff]{2}/.test(cleaned) ? 2 : 1));
  }
  const tokens = cleaned
    .replace(/[_-]+/g, ' ')
    .split(/\s+/)
    .filter(Boolean);
  if (tokens.length >= 2) {
    return `${tokens[0][0] ?? ''}${tokens[1][0] ?? ''}`.toUpperCase();
  }
  return cleaned.slice(0, 2).toUpperCase();
}

const ACCENT_PAIRS: [string, string, string][] = [
  ['#2563EB', '#06B6D4', '#38BDF8'],
  ['#7C3AED', '#EC4899', '#A78BFA'],
  ['#059669', '#0EA5E9', '#34D399'],
  ['#EA580C', '#F59E0B', '#FBBF24'],
  ['#4F46E5', '#06B6D4', '#818CF8'],
  ['#0D9488', '#10B981', '#5EEAD4'],
  ['#DB2777', '#7C3AED', '#F472B6'],
  ['#0284C7', '#6366F1', '#7DD3FC'],
];

export interface ProjectPortraitProps {
  name: string;
  slug?: string;
  status: ProjectStatus;
  size?: 'xs' | 'sm' | 'md' | 'lg';
  className?: string;
}

const SIZE_MAP = {
  xs: 'h-7 w-7 rounded-lg',
  sm: 'h-9 w-9 rounded-xl',
  md: 'h-10 w-10 rounded-xl',
  lg: 'h-12 w-12 rounded-2xl',
};

export function ProjectPortrait({
  name,
  slug,
  status,
  size = 'md',
  className = '',
}: ProjectPortraitProps) {
  const uid = useId().replace(/:/g, '');

  const spec = useMemo(() => {
    const seed = hashString(`${slug || ''}::${name || 'project'}`);
    const motif = seed % 6;
    const pair = ACCENT_PAIRS[(seed >>> 4) % ACCENT_PAIRS.length];
    const angle = ((seed >>> 8) % 6) * 30;
    const statusTheme = PROJECT_STATUS_THEMES[status] ?? PROJECT_STATUS_THEMES.in_progress;

    // Blend status primary color with deterministic secondary accent so each project
    // looks unique AND reflects its status palette at a glance.
    const c1 = status === 'archived' ? '#475569' : statusTheme.hex;
    const c2 = status === 'archived' ? '#6366F1' : pair[1];
    const c3 = status === 'archived' ? '#94A3B8' : statusTheme.hexEnd;

    return {
      motif,
      angle,
      c1,
      c2,
      c3,
      monogram: extractMonogram(name),
      isCjk: /[\u4e00-\u9fff]/.test(extractMonogram(name)),
    };
  }, [name, slug, status]);

  return (
    <div
      className={`portrait-emblem relative shrink-0 overflow-hidden shadow-[0_4px_12px_-4px_rgb(15_23_42/0.28),inset_0_1px_0_rgb(255_255_255/0.35)] ${SIZE_MAP[size]} ${className}`}
      aria-hidden="true"
    >
      <svg
        viewBox="0 0 48 48"
        className="h-full w-full block"
        xmlns="http://www.w3.org/2000/svg"
      >
        <defs>
          <linearGradient id={`${uid}-bg`} x1="0%" y1="0%" x2="100%" y2="100%">
            <stop offset="0%" stopColor={spec.c1} />
            <stop offset="58%" stopColor={spec.c2} />
            <stop offset="100%" stopColor={spec.c3} />
          </linearGradient>
          <radialGradient id={`${uid}-glow`} cx="24%" cy="18%" r="72%">
            <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.42" />
            <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
          </radialGradient>
        </defs>

        {/* Base aurora field */}
        <rect x="0" y="0" width="48" height="48" fill={`url(#${uid}-bg)`} />
        <rect x="0" y="0" width="48" height="48" fill={`url(#${uid}-glow)`} />

        {/* Deterministic geometric emblem motif */}
        <g transform={`rotate(${spec.angle} 24 24)`} opacity="0.28">
          {spec.motif === 0 && (
            <>
              <circle cx="36" cy="14" r="14" fill="#FFFFFF" />
              <circle cx="12" cy="38" r="11" fill="none" stroke="#FFFFFF" strokeWidth="2.5" />
            </>
          )}
          {spec.motif === 1 && (
            <>
              <polygon points="24,4 44,24 24,44 4,24" fill="none" stroke="#FFFFFF" strokeWidth="2.4" />
              <polygon points="24,11 37,24 24,37 11,24" fill="#FFFFFF" opacity="0.55" />
            </>
          )}
          {spec.motif === 2 && (
            <>
              <path d="M -4 32 Q 12 16 24 28 T 52 20 L 52 52 L -4 52 Z" fill="#FFFFFF" />
              <circle cx="14" cy="14" r="6" fill="#FFFFFF" opacity="0.7" />
            </>
          )}
          {spec.motif === 3 && (
            <>
              <rect x="7" y="7" width="16" height="16" rx="4" fill="#FFFFFF" />
              <rect x="25" y="25" width="16" height="16" rx="4" fill="#FFFFFF" opacity="0.7" />
              <line x1="24" y1="6" x2="42" y2="24" stroke="#FFFFFF" strokeWidth="2" />
            </>
          )}
          {spec.motif === 4 && (
            <>
              <circle cx="24" cy="24" r="17" fill="none" stroke="#FFFFFF" strokeWidth="1.8" strokeDasharray="6 4" />
              <circle cx="24" cy="24" r="10" fill="none" stroke="#FFFFFF" strokeWidth="2" />
              <circle cx="36" cy="13" r="3.5" fill="#FFFFFF" />
            </>
          )}
          {spec.motif === 5 && (
            <>
              <polygon points="24,5 41,15 41,33 24,43 7,33 7,15" fill="none" stroke="#FFFFFF" strokeWidth="2.2" />
              <polygon points="24,5 41,15 24,24 7,15" fill="#FFFFFF" opacity="0.65" />
            </>
          )}
        </g>

        {/* Crisp readable monogram */}
        <text
          x="24"
          y={spec.isCjk ? '29.5' : '30'}
          textAnchor="middle"
          fill="#FFFFFF"
          fontSize={spec.monogram.length >= 2 ? (spec.isCjk ? '15' : '16') : '19'}
          fontWeight="800"
          letterSpacing={spec.isCjk ? '0' : '-0.4'}
          style={{
            textShadow: '0 1px 3px rgba(15, 23, 42, 0.32)',
          }}
        >
          {spec.monogram}
        </text>
      </svg>
    </div>
  );
}
