import type { ProjectStatus } from '../types/api';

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

const PORTRAIT_COLORS: Record<ProjectStatus, { paper: string; ink: string; line: string }> = {
  in_progress: { paper: '#e8efff', ink: '#17377f', line: '#b2c7f8' },
  incubating: { paper: '#efeafd', ink: '#493685', line: '#cbb8f0' },
  completed: { paper: '#e6f4ef', ink: '#175347', line: '#abd7c8' },
  paused: { paper: '#fbf1dd', ink: '#744509', line: '#e6ca93' },
  archived: { paper: '#edf1f7', ink: '#3c506d', line: '#c1cddd' },
};

const SIZE_MAP = {
  xs: 'h-7 w-7 rounded-lg',
  sm: 'h-9 w-9 rounded-xl',
  md: 'h-10 w-10 rounded-xl',
  lg: 'h-12 w-12 rounded-2xl',
};

export interface ProjectPortraitProps {
  name: string;
  slug?: string;
  status: ProjectStatus;
  size?: keyof typeof SIZE_MAP;
  className?: string;
}

export function ProjectPortrait({ name, slug, status, size = 'md', className = '' }: ProjectPortraitProps) {
  const monogram = extractMonogram(name);
  const isCjk = /[\u4e00-\u9fff]/.test(monogram);
  const accentCorner = hashString(`${slug ?? ''}::${name}`) % 4;
  const colors = PORTRAIT_COLORS[status] ?? PORTRAIT_COLORS.in_progress;

  return (
    <div
      className={`portrait-emblem relative shrink-0 overflow-hidden ${SIZE_MAP[size]} ${className}`}
      aria-hidden="true"
    >
      <svg viewBox="0 0 48 48" className="block h-full w-full">
        <rect x=".75" y=".75" width="46.5" height="46.5" rx="11" fill={colors.paper} stroke={colors.line} strokeWidth="1.5" />
        <g transform={`rotate(${accentCorner * 90} 24 24)`} fill={colors.line} opacity=".78">
          <path d="M2 13A11 11 0 0 1 13 2h8v5h-8a6 6 0 0 0-6 6v8H2Z" />
          <rect x="35" y="35" width="4.5" height="4.5" rx="1.4" />
        </g>
        <text
          x="24"
          y={isCjk ? '29.5' : '30'}
          textAnchor="middle"
          fill={colors.ink}
          fontSize={monogram.length >= 2 ? (isCjk ? 15 : 16) : 19}
          fontWeight="720"
        >
          {monogram}
        </text>
      </svg>
    </div>
  );
}
