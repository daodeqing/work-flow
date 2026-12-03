import { Flag, GitCommitHorizontal, GitPullRequest, Sparkles, Tag } from '../assets/work-flow-action-icons';
import { useI18n } from '../i18n';
import type { AchievementItemDto, AchievementKind } from '../types/api';

const KIND_STYLES: Record<
  AchievementKind,
  {
    zh: string;
    en: string;
    pillCls: string;
    dotCls: string;
    Icon: typeof GitPullRequest;
  }
> = {
  pr_open: {
    zh: '待合并 PR',
    en: 'Open PR',
    pillCls: 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]',
    dotCls: 'bg-[#10B981]',
    Icon: GitPullRequest,
  },
  pr_merged: {
    zh: '合并 PR',
    en: 'PR Merged',
    pillCls: 'border-[#DDD6FE] bg-[#F5F3FF] text-[#6D28D9]',
    dotCls: 'bg-[#7C3AED]',
    Icon: GitPullRequest,
  },
  release: {
    zh: '版本',
    en: 'Release',
    pillCls: 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]',
    dotCls: 'bg-[#2563EB]',
    Icon: Tag,
  },
  milestone_done: {
    zh: '里程碑',
    en: 'Milestone',
    pillCls: 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]',
    dotCls: 'bg-[#059669]',
    Icon: Flag,
  },
  feature_commit: {
    zh: '功能',
    en: 'Feature',
    pillCls: 'border-[#BAE6FD] bg-[#F0F9FF] text-[#0369A1]',
    dotCls: 'bg-[#0284C7]',
    Icon: GitCommitHorizontal,
  },
  handoff: {
    zh: '进展',
    en: 'Note',
    pillCls: 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]',
    dotCls: 'bg-[#D97706]',
    Icon: Sparkles,
  },
};

export function achievementKindMeta(kind: AchievementKind) {
  return KIND_STYLES[kind] ?? KIND_STYLES.feature_commit;
}

export function AchievementBadge({
  kind,
  scope,
}: {
  kind: AchievementKind;
  scope?: string | null;
}) {
  const { tx } = useI18n();
  const meta = achievementKindMeta(kind);
  const Icon = meta.Icon;
  const isDraftPr = kind === 'pr_open' && scope === 'draft';
  const pillCls = isDraftPr
    ? 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]'
    : meta.pillCls;
  const label = isDraftPr ? tx('草稿 PR', 'Draft PR') : tx(meta.zh, meta.en);

  return (
    <span
      className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-semibold leading-none whitespace-nowrap ${pillCls}`}
    >
      <Icon className="h-3 w-3 shrink-0" />
      <span>{label}</span>
    </span>
  );
}

export function formatAchievementShortDate(iso: string): string {
  if (!iso) return '';
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(iso.trim());
  if (m) return `${m[2]}/${m[3]}`;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  return `${mm}/${dd}`;
}

export function formatAchievementRefBadge(item: AchievementItemDto): string | null {
  if (item.badge && item.kind !== 'milestone_done' && item.kind !== 'handoff') {
    if (item.scope && item.kind === 'feature_commit') {
      return `${item.badge}(${item.scope})`;
    }
    return item.badge;
  }
  if (item.scope) return item.scope;
  return null;
}
