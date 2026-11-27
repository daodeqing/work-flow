import {
  AlertTriangle,
  Archive,
  CheckCircle2,
  Compass,
  PauseCircle,
  Sparkles,
} from 'lucide-react';
import { useI18n } from '../i18n';
import type { ClientSource, DriftStatus, IdeaStatus, ProjectStatus } from '../types/api';

export interface StatusTheme {
  hex: string;
  hexEnd: string;
  softBg: string;
  badgeCls: string;
  cardBorder: string;
  cardHoverBorder: string;
  glowBg: string;
  barCls: string;
  iconBg: string;
  pillActiveCls: string;
}

export const PROJECT_STATUS_THEMES: Record<ProjectStatus, StatusTheme> = {
  in_progress: {
    hex: '#2563EB',
    hexEnd: '#0EA5E9',
    softBg: '#EFF6FF',
    badgeCls:
      'bg-[#EFF6FF] text-[#1D4ED8] border-[#BFDBFE]',
    cardBorder: 'border-[#E3E8F0]',
    cardHoverBorder: 'hover:border-[#93C5FD]',
    glowBg: 'none',
    barCls: 'status-bar-in_progress',
    iconBg: 'bg-[#EFF6FF] text-[#1D4ED8] border border-[#BFDBFE]',
    pillActiveCls: 'bg-[#2563EB] text-white border-[#1D4ED8]',
  },
  incubating: {
    hex: '#7C3AED',
    hexEnd: '#6366F1',
    softBg: '#F5F3FF',
    badgeCls:
      'bg-[#F5F3FF] text-[#6D28D9] border-[#DDD6FE]',
    cardBorder: 'border-[#E3E8F0]',
    cardHoverBorder: 'hover:border-[#C4B5FD]',
    glowBg: 'none',
    barCls: 'status-bar-incubating',
    iconBg: 'bg-[#F5F3FF] text-[#6D28D9] border border-[#DDD6FE]',
    pillActiveCls: 'bg-[#6D28D9] text-white border-[#5B21B6]',
  },
  completed: {
    hex: '#059669',
    hexEnd: '#10B981',
    softBg: '#ECFDF5',
    badgeCls:
      'bg-[#ECFDF5] text-[#047857] border-[#A7F3D0]',
    cardBorder: 'border-[#E3E8F0]',
    cardHoverBorder: 'hover:border-[#6EE7B7]',
    glowBg: 'none',
    barCls: 'status-bar-completed',
    iconBg: 'bg-[#ECFDF5] text-[#047857] border border-[#A7F3D0]',
    pillActiveCls: 'bg-[#059669] text-white border-[#047857]',
  },
  paused: {
    hex: '#D97706',
    hexEnd: '#F59E0B',
    softBg: '#FFFBEB',
    badgeCls:
      'bg-[#FFFBEB] text-[#92400E] border-[#FDE68A]',
    cardBorder: 'border-[#E3E8F0]',
    cardHoverBorder: 'hover:border-[#FCD34D]',
    glowBg: 'none',
    barCls: 'status-bar-paused',
    iconBg: 'bg-[#FFFBEB] text-[#B45309] border border-[#FDE68A]',
    pillActiveCls: 'bg-[#D97706] text-white border-[#B45309]',
  },
  archived: {
    hex: '#475569',
    hexEnd: '#64748B',
    softBg: '#F1F5F9',
    badgeCls:
      'bg-[#F1F5F9] text-[#334155] border-[#CBD5E1]',
    cardBorder: 'border-[#E3E8F0]',
    cardHoverBorder: 'hover:border-[#CBD5E1]',
    glowBg: 'none',
    barCls: 'status-bar-archived',
    iconBg: 'bg-[#F1F5F9] text-[#475569] border border-[#CBD5E1]',
    pillActiveCls: 'bg-[#334155] text-white border-[#1E293B]',
  },
};

export const CLIENT_BRAND_THEMES: Record<
  ClientSource,
  { hex: string; hexEnd: string; pillCls: string; dotCls: string }
> = {
  antigravity: {
    hex: '#2563EB',
    hexEnd: '#38BDF8',
    pillCls: 'bg-[#EFF6FF] text-[#1D4ED8] border-[#BFDBFE]',
    dotCls: 'bg-[#2563EB]',
  },
  codex: {
    hex: '#059669',
    hexEnd: '#10B981',
    pillCls: 'bg-[#ECFDF5] text-[#047857] border-[#A7F3D0]',
    dotCls: 'bg-[#059669]',
  },
  cindy: {
    hex: '#0D9488',
    hexEnd: '#2DD4BF',
    pillCls: 'bg-[#F0FDFA] text-[#0F766E] border-[#99F6E4]',
    dotCls: 'bg-[#0D9488]',
  },
  claude: {
    hex: '#EA580C',
    hexEnd: '#FB923C',
    pillCls: 'bg-[#FFF7ED] text-[#C2410C] border-[#FED7AA]',
    dotCls: 'bg-[#EA580C]',
  },
  t3: {
    hex: '#7C3AED',
    hexEnd: '#A78BFA',
    pillCls: 'bg-[#F5F3FF] text-[#6D28D9] border-[#DDD6FE]',
    dotCls: 'bg-[#7C3AED]',
  },
  manual: {
    hex: '#64748B',
    hexEnd: '#94A3B8',
    pillCls: 'bg-[#F1F5F9] text-[#475569] border-[#CBD5E1]',
    dotCls: 'bg-[#64748B]',
  },
};

export function StatusAnimatedIcon({
  status,
  size = 'sm',
}: {
  status: ProjectStatus;
  size?: 'xs' | 'sm' | 'md';
}) {
  const iconCls = size === 'xs' ? 'h-3 w-3' : size === 'md' ? 'h-4 w-4' : 'h-3.5 w-3.5';

  if (status === 'in_progress') {
    return (
      <span className="inline-flex items-center justify-center shrink-0">
        <Compass className={iconCls} />
      </span>
    );
  }

  if (status === 'incubating') {
    return (
      <span className="inline-flex items-center justify-center shrink-0">
        <Sparkles className={iconCls} />
      </span>
    );
  }

  if (status === 'completed') {
    return (
      <span className="inline-flex items-center justify-center shrink-0">
        <CheckCircle2 className={iconCls} />
      </span>
    );
  }

  if (status === 'paused') {
    return (
      <span className="inline-flex items-center justify-center shrink-0">
        <PauseCircle className={iconCls} />
      </span>
    );
  }

  return (
    <span className="inline-flex items-center justify-center shrink-0">
      <Archive className={iconCls} />
    </span>
  );
}

export function ProjectStatusBadge({ status }: { status: ProjectStatus }) {
  const { statusLabel } = useI18n();
  const theme = PROJECT_STATUS_THEMES[status] ?? PROJECT_STATUS_THEMES.incubating;

  return (
    <span
      data-status={status}
      className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[12px] font-semibold leading-tight whitespace-nowrap ${theme.badgeCls}`}
    >
      <StatusAnimatedIcon status={status} size="xs" />
      <span>{statusLabel(status)}</span>
    </span>
  );
}

export function ClientSourceBadge({
  source,
  compact = false,
}: {
  source: ClientSource;
  compact?: boolean;
}) {
  const { clientLabel } = useI18n();
  const theme = CLIENT_BRAND_THEMES[source] ?? CLIENT_BRAND_THEMES.manual;

  return (
    <span
      className={`inline-flex items-center gap-1.5 rounded-full border font-medium leading-tight whitespace-nowrap ${
        compact ? 'px-2.5 py-0.5 text-[11.5px]' : 'px-3 py-0.5 text-[12px]'
      } ${theme.pillCls}`}
    >
      <span className={`h-1.5 w-1.5 rounded-full shrink-0 ${theme.dotCls}`} />
      <span>{clientLabel(source)}</span>
    </span>
  );
}

const DRIFT_STYLES: Record<DriftStatus, string> = {
  in_sync: 'bg-[#ECFDF5] text-[#047857] border-[#6EE7B7]',
  drifted: 'bg-[#FFF1F2] text-[#BE123C] border-[#FDA4AF]',
  missing_target: 'bg-[#FFFBEB] text-[#B45309] border-[#FCD34D]',
  corrupted_marker: 'bg-[#FFF1F2] text-[#BE123C] border-[#FDA4AF]',
  size_exceeded: 'bg-[#FFF1F2] text-[#BE123C] border-[#FDA4AF]',
};

const IDEA_STATUS_STYLES: Record<IdeaStatus, string> = {
  inbox: 'bg-[#EFF6FF] text-[#1D4ED8] border-[#93C5FD]',
  incubated: 'bg-[#ECFDF5] text-[#047857] border-[#6EE7B7]',
  archived: 'bg-[#F1F5F9] text-[#475569] border-[#CBD5E1]',
};

export function DriftStatusBadge({ status }: { status: DriftStatus }) {
  const { driftLabel } = useI18n();
  const cls = DRIFT_STYLES[status] ?? DRIFT_STYLES.drifted;
  return (
    <span
      className={`inline-flex items-center rounded-full border px-2.5 py-0.5 text-[12px] font-semibold leading-tight whitespace-nowrap ${cls}`}
    >
      {driftLabel(status)}
    </span>
  );
}

export function IdeaStatusBadge({ status }: { status: IdeaStatus }) {
  const { ideaStatusLabel } = useI18n();
  const cls = IDEA_STATUS_STYLES[status] ?? IDEA_STATUS_STYLES.inbox;
  return (
    <span
      className={`inline-flex items-center rounded-full border px-2.5 py-0.5 text-[12px] font-semibold leading-tight whitespace-nowrap ${cls}`}
    >
      {ideaStatusLabel(status)}
    </span>
  );
}

export function StalledBadge({ staleDays }: { staleDays?: number }) {
  const { tx } = useI18n();
  const days = typeof staleDays === 'number' && Number.isFinite(staleDays) ? staleDays : 0;
  return (
    <span
      title={tx(`停滞 ${days} 天`, `${days}d inactive`)}
      className="inline-flex items-center gap-1.5 rounded-full border border-[#FDA4AF] bg-gradient-to-r from-[#FFF1F2] to-[#FFF7ED] px-2.5 py-0.5 text-[12px] font-semibold leading-tight text-[#BE123C] shadow-[0_1px_8px_-2px_rgb(225_29_72/0.25)] tabular-nums whitespace-nowrap"
    >
      <span className="inline-flex h-3 w-3 items-center justify-center shrink-0">
        <AlertTriangle className="h-3 w-3 text-[#E11D48]" />
      </span>
      <span>
        {tx('已停滞', 'Stalled')}
        {days > 0 ? tx(` ${days}天`, ` ${days}d`) : ''}
      </span>
    </span>
  );
}
