import { Suspense, lazy, useMemo, useRef, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  ArrowUpDown,
  Clock,
  ExternalLink,
  Flag,
  GitPullRequest,
  Layers,
  Radar,
  RefreshCw,
  Sparkles,
  Tag,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { hubApi, openExternalUrl } from '../api/client';
import {
  AchievementBadge,
  formatAchievementRefBadge,
  formatAchievementShortDate,
} from '../components/AchievementVisuals';
import {
  ActivityTimelineChart,
  ClientActivityChart,
  StatusDistributionChart,
} from '../components/Charts';
import { ProjectShowcaseCard } from '../components/ProjectShowcaseCard';
import {
  ClientSourceBadge,
  PROJECT_STATUS_THEMES,
  ProjectStatusBadge,
  StalledBadge,
  StatusAnimatedIcon,
} from '../components/StatusBadge';
import { Button, OdometerNumber } from '../components/ui/Button';
import { LottieEmptyOrbit, LottieSuccessBurst } from '../components/ui/LottieMicro';
import { OlaSpotlightSurface } from '../components/ui/OlaSpotlight';
import {
  FAST_EXIT_TRANSITION,
  SPRING_CARD_LAYOUT,
  SPRING_PILL_TRANSITION,
  useCardStagger,
} from '../components/ui/motion';
import { useI18n } from '../i18n';

const LazyGatewayConstellationCanvas = lazy(
  () => import('../components/visuals/GatewayConstellationCanvas'),
);

const STUDIO_CONSTELLATION_PALETTE = {
  surface: '#ffffff',
  accent: '#2563eb',
  secondary: '#0891b2',
  ok: '#059669',
  warn: '#d97706',
  err: '#e11d48',
  textMuted: '#64748b',
} as const;
import type {
  AchievementKind,
  GlobalAchievementItemDto,
  GlobalAnalyticsDto,
  GlobalShippedPulseDto,
  ProjectDto,
  ProjectStatus,
} from '../types/api';
import {
  buildProjectDisambiguationMap,
  sortProjects,
  type ProjectSortMode,
} from '../utils/projects';

const FILTER_STATUSES: ('all' | ProjectStatus)[] = [
  'all',
  'in_progress',
  'incubating',
  'completed',
  'paused',
  'archived',
];

type PulseFilter = 'all' | AchievementKind;

function formatLastSynced(iso: string | null | undefined, lang: 'zh' | 'en'): string | null {
  if (!iso) return null;
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return null;
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (diffSec < 60) return lang === 'zh' ? '刚刚同步' : 'Synced just now';
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return lang === 'zh' ? `${mins} 分钟前同步` : `Synced ${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  return lang === 'zh' ? `${hrs} 小时前同步` : `Synced ${hrs}h ago`;
}

interface OverviewViewProps {
  analytics: GlobalAnalyticsDto | null;
  projects: ProjectDto[];
  shippedPulse?: GlobalShippedPulseDto | null;
  lastSyncAt?: string | null;
  onOpenProject: (project: ProjectDto) => void;
  onGoBoard: () => void;
  onOpenDiscovery: () => void;
  onRefresh: (opts?: { force?: boolean }) => Promise<void> | void;
  onNotice: (msg: string) => void;
}

export function OverviewView({
  analytics,
  projects,
  shippedPulse,
  lastSyncAt,
  onOpenProject,
  onGoBoard,
  onOpenDiscovery,
  onRefresh,
  onNotice,
}: OverviewViewProps) {
  const { tx, lang, statusLabel } = useI18n();
  const [statusFilter, setStatusFilter] = useState<'all' | ProjectStatus>('all');
  const [sortMode, setSortMode] = useState<ProjectSortMode>('smart');
  const [pulseFilter, setPulseFilter] = useState<PulseFilter>('all');
  const [clientRange, setClientRange] = useState<'14d' | 'all' | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [refreshPulseKey, setRefreshPulseKey] = useState(0);

  const rootRef = useRef<HTMLDivElement>(null);
  // Subtle initial entrance on mount only — never re-fade cards on filter/sort clicks
  useCardStagger(rootRef, '.stagger-card', 'overview');

  const disambiguationMap = useMemo(
    () => buildProjectDisambiguationMap(projects),
    [projects],
  );

  const statusCounts = useMemo(() => {
    const map: Record<ProjectStatus, number> = {
      in_progress: 0,
      incubating: 0,
      completed: 0,
      paused: 0,
      archived: 0,
    };
    if (analytics?.projects_by_status && analytics.projects_by_status.length > 0) {
      for (const row of analytics.projects_by_status) {
        map[row.status] = row.count;
      }
    } else {
      for (const p of projects) {
        map[p.status] = (map[p.status] ?? 0) + 1;
      }
    }
    return map;
  }, [analytics?.projects_by_status, projects]);

  const totalProjects = analytics?.total_projects ?? projects.length;
  const stalledProjects =
    analytics?.stalled_projects ?? projects.filter((p) => p.stalled).length;
  const inboxIdeas = analytics?.inbox_ideas ?? 0;

  const constellationNodes = useMemo(() => ([
    { id: 'active', weight: Math.min(1, 0.4 + statusCounts.in_progress * 0.12), tone: 'accent' as const },
    { id: 'incubating', weight: Math.min(1, 0.35 + statusCounts.incubating * 0.1), tone: 'secondary' as const },
    { id: 'completed', weight: Math.min(1, 0.4 + statusCounts.completed * 0.12), tone: 'ok' as const },
    { id: 'paused', weight: Math.min(1, 0.3 + statusCounts.paused * 0.12), tone: 'warn' as const },
    { id: 'ideas', weight: Math.min(1, 0.35 + inboxIdeas * 0.08), tone: 'secondary' as const },
  ]), [inboxIdeas, statusCounts.completed, statusCounts.in_progress, statusCounts.incubating, statusCounts.paused]);

  const stalledList = useMemo(
    () => sortProjects(projects.filter((p) => p.stalled), 'smart'),
    [projects],
  );

  const filteredProjects = useMemo(() => {
    const base =
      statusFilter === 'all'
        ? projects
        : projects.filter((p) => p.status === statusFilter);
    return sortProjects(base, sortMode);
  }, [projects, sortMode, statusFilter]);

  // Client activity distribution: toggle cleanly between 14d (matching 14d trend) and all-time
  const has14dClientActivity = useMemo(
    () => (analytics?.client_activity_14d ?? []).some((row) => row.total > 0),
    [analytics?.client_activity_14d],
  );
  const activeClientRange: '14d' | 'all' =
    clientRange ?? (has14dClientActivity ? '14d' : 'all');
  const activeClientItems = useMemo(() => {
    if (activeClientRange === '14d' && analytics?.client_activity_14d) {
      return analytics.client_activity_14d;
    }
    return analytics?.client_activity ?? [];
  }, [activeClientRange, analytics?.client_activity, analytics?.client_activity_14d]);

  // Open PRs & Recent Achievements merged cleanly with open PRs pinned prominently at top
  const { openPrItems, openPrCount, mergedPulseFeed } = useMemo(() => {
    if (!shippedPulse) {
      return {
        openPrItems: [] as GlobalAchievementItemDto[],
        openPrCount: 0,
        mergedPulseFeed: [] as GlobalAchievementItemDto[],
      };
    }
    const seen = new Set<string>();
    const opens: GlobalAchievementItemDto[] = [];
    const pushOpen = (row: GlobalAchievementItemDto) => {
      const key = `${row.project_id}:${row.item.id}`;
      if (seen.has(key)) return;
      seen.add(key);
      opens.push(row);
    };

    for (const row of shippedPulse.open_prs ?? []) {
      pushOpen(row);
    }
    for (const row of shippedPulse.recent_achievements) {
      if (row.item.kind === 'pr_open') {
        pushOpen(row);
      }
    }
    opens.sort((a, b) => b.item.timestamp.localeCompare(a.item.timestamp));

    const others: GlobalAchievementItemDto[] = [];
    for (const row of shippedPulse.recent_achievements) {
      const key = `${row.project_id}:${row.item.id}`;
      if (seen.has(key)) continue;
      seen.add(key);
      others.push(row);
    }

    return {
      openPrItems: opens,
      openPrCount: Math.max(shippedPulse.stats.open_prs_count ?? 0, opens.length),
      mergedPulseFeed: [...opens, ...others],
    };
  }, [shippedPulse]);

  const visiblePulseItems = useMemo(() => {
    if (pulseFilter === 'all') {
      return mergedPulseFeed.slice(0, 8);
    }
    if (pulseFilter === 'pr_open') {
      return openPrItems.slice(0, 8);
    }
    return mergedPulseFeed
      .filter((row) => row.item.kind === pulseFilter)
      .slice(0, 8);
  }, [mergedPulseFeed, openPrItems, pulseFilter]);

  const handleFullRefresh = async () => {
    if (refreshing) return;
    setRefreshing(true);
    try {
      const [, ghStatus] = await Promise.all([
        hubApi.triggerAutoSync().catch(() => null),
        hubApi.getGitHubStatus().catch(() => null),
      ]);
      let ghSynced = 0;
      if (ghStatus?.connected) {
        const ghRes = await hubApi.syncAllGitHubRepos(projects).catch(() => null);
        ghSynced = ghRes?.synced ?? 0;
      }
      await onRefresh({ force: true });
      setRefreshPulseKey((prev) => prev + 1);
      onNotice(
        ghSynced > 0
          ? tx(
              `已刷新总览并同步 ${ghSynced} 个 GitHub 仓库`,
              `Overview refreshed & synced ${ghSynced} GitHub repo(s)`,
            )
          : tx('总览数据已刷新', 'Overview refreshed'),
      );
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('刷新失败', 'Refresh failed'));
    } finally {
      setRefreshing(false);
    }
  };

  const handleStatusChange = async (project: ProjectDto, next: ProjectStatus) => {
    try {
      await hubApi.updateProject(project.id, { status: next });
      onNotice(
        tx(
          `「${project.name}」已切换为${statusLabel(next)}`,
          `"${project.name}" marked ${statusLabel(next)}`,
        ),
      );
      await onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('更新状态失败', 'Status update failed'));
    }
  };

  const sharePct = (count: number) =>
    totalProjects > 0 ? `${Math.round((count / totalProjects) * 100)}%` : '0%';

  const syncLabel = formatLastSynced(lastSyncAt ?? shippedPulse?.generated_at, lang);

  return (
    <div ref={rootRef} className="space-y-6">
      {/* Decluttered Studio Masthead (no duplicate topbar Discover/Projects buttons) */}
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-3 min-w-0">
          <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
            {tx('总览', 'Overview')}
          </h1>
          <span className="hidden sm:inline-block rounded-full border border-[#E3E8F0] bg-white px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums">
            {tx(
              `${totalProjects} 项目 · ${inboxIdeas} 灵感`,
              `${totalProjects} projects · ${inboxIdeas} ideas`,
            )}
          </span>
        </div>

        <div className="flex items-center gap-2.5">
          {syncLabel && (
            <span className="hidden md:inline-flex items-center gap-1.5 text-[12px] font-medium text-[#64748B] tabular-nums">
              {refreshPulseKey > 0 ? (
                <LottieSuccessBurst playKey={refreshPulseKey} size={18} />
              ) : (
                <Clock className="h-3.5 w-3.5 text-[#94A3B8]" />
              )}
              <span>{syncLabel}</span>
            </span>
          )}
          <Button
            data-testid="overview-refresh-btn"
            variant="secondary"
            size="sm"
            disabled={refreshing}
            leadingIcon={
              <RefreshCw
                className={`h-3.5 w-3.5 text-[#2563EB] ${refreshing ? 'animate-spin' : ''}`}
              />
            }
            onClick={() => void handleFullRefresh()}
          >
            {refreshing ? tx('刷新中…', 'Refreshing...') : tx('刷新', 'Refresh')}
          </Button>
        </div>
      </div>

      {/* Studio Constellation Field (3D WebGL with automatic 2D Canvas fallback) */}
      <section className="stagger-card surface-card overflow-hidden rounded-2xl border border-[#E3E8F0] px-5 py-3">
        <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
          <div className="flex items-center gap-2 min-w-0">
            <span className="h-2 w-2 shrink-0 rounded-full bg-[#2563EB]" aria-hidden="true" />
            <span className="text-[12.5px] font-semibold text-[#0F172A] truncate">
              {tx('工作流脉络', 'Studio Constellation')}
            </span>
            <span className="text-[11.5px] text-[#64748B] tabular-nums">
              · {statusCounts.in_progress} {tx('进行中', 'active')} · {statusCounts.completed} {tx('完成', 'done')}
            </span>
          </div>
        </div>
        <div className="mt-2 min-w-0 overflow-hidden rounded-xl bg-[#F8FAFD]/70">
          <Suspense fallback={<div className="h-[88px] w-full" />}>
            <LazyGatewayConstellationCanvas
              nodes={constellationNodes}
              palette={STUDIO_CONSTELLATION_PALETTE}
              activePulseKey={refreshPulseKey}
              heightClassName="h-[88px]"
              testId="overview-constellation-canvas"
              ariaLabel={tx('工作流状态星图', 'Studio constellation visual')}
            />
          </Suspense>
        </div>
      </section>

      {/* 5 Architectural KPI Tiles with Ola Physics Hover Spotlight */}
      <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
        <OlaSpotlightSurface
          spotRgb="37 99 235"
          onClick={() => setStatusFilter('all')}
          className={`stagger-card surface-card card-interactive relative overflow-hidden cursor-pointer rounded-2xl border p-5 ${
            statusFilter === 'all' ? 'border-[#2563EB] ring-1 ring-[#2563EB]/25' : 'border-[#E3E8F0]'
          }`}
        >
          <div className="relative z-10 flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {tx('全部项目', 'All Projects')}
            </span>
            <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-[#EFF6FF] text-[#2563EB]">
              <Layers className="h-3.5 w-3.5" />
            </span>
          </div>
          <div className="relative z-10 mt-3 flex items-baseline justify-between gap-2">
            <span className="text-[30px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A]">
              <OdometerNumber value={totalProjects} />
            </span>
            <span className="text-[12px] font-medium text-[#526074] tabular-nums">
              {tx('100%', '100%')}
            </span>
          </div>
        </OlaSpotlightSurface>

        <OlaSpotlightSurface
          spotRgb="37 99 235"
          onClick={() => setStatusFilter((s) => (s === 'in_progress' ? 'all' : 'in_progress'))}
          className={`stagger-card surface-card card-interactive relative overflow-hidden cursor-pointer rounded-2xl border p-5 ${
            statusFilter === 'in_progress'
              ? 'border-[#2563EB] ring-1 ring-[#2563EB]/25'
              : 'border-[#E3E8F0]'
          }`}
        >
          <div className="relative z-10 flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {statusLabel('in_progress')}
            </span>
            <span
              className={`flex h-7 w-7 items-center justify-center rounded-lg ${PROJECT_STATUS_THEMES.in_progress.iconBg}`}
            >
              <StatusAnimatedIcon status="in_progress" size="sm" />
            </span>
          </div>
          <div className="relative z-10 mt-3 flex items-baseline justify-between gap-2">
            <span className="text-[30px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A]">
              <OdometerNumber value={statusCounts.in_progress} />
            </span>
            <span className="text-[12px] font-medium text-[#1D4ED8] tabular-nums">
              {sharePct(statusCounts.in_progress)}
            </span>
          </div>
        </OlaSpotlightSurface>

        <OlaSpotlightSurface
          spotRgb="124 58 237"
          onClick={() => setStatusFilter((s) => (s === 'incubating' ? 'all' : 'incubating'))}
          className={`stagger-card surface-card card-interactive relative overflow-hidden cursor-pointer rounded-2xl border p-5 ${
            statusFilter === 'incubating'
              ? 'border-[#7C3AED] ring-1 ring-[#7C3AED]/25'
              : 'border-[#E3E8F0]'
          }`}
        >
          <div className="relative z-10 flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {statusLabel('incubating')}
            </span>
            <span
              className={`flex h-7 w-7 items-center justify-center rounded-lg ${PROJECT_STATUS_THEMES.incubating.iconBg}`}
            >
              <StatusAnimatedIcon status="incubating" size="sm" />
            </span>
          </div>
          <div className="relative z-10 mt-3 flex items-baseline justify-between gap-2">
            <span className="text-[30px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A]">
              <OdometerNumber value={statusCounts.incubating} />
            </span>
            <span className="text-[12px] font-medium text-[#6D28D9] tabular-nums">
              {sharePct(statusCounts.incubating)}
            </span>
          </div>
        </OlaSpotlightSurface>

        <OlaSpotlightSurface
          spotRgb="5 150 105"
          onClick={() => setStatusFilter((s) => (s === 'completed' ? 'all' : 'completed'))}
          className={`stagger-card surface-card card-interactive relative overflow-hidden cursor-pointer rounded-2xl border p-5 ${
            statusFilter === 'completed'
              ? 'border-[#059669] ring-1 ring-[#059669]/25'
              : 'border-[#E3E8F0]'
          }`}
        >
          <div className="relative z-10 flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {statusLabel('completed')}
            </span>
            <span
              className={`flex h-7 w-7 items-center justify-center rounded-lg ${PROJECT_STATUS_THEMES.completed.iconBg}`}
            >
              <StatusAnimatedIcon status="completed" size="sm" />
            </span>
          </div>
          <div className="relative z-10 mt-3 flex items-baseline justify-between gap-2">
            <span className="text-[30px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A]">
              <OdometerNumber value={statusCounts.completed} />
            </span>
            <span className="text-[12px] font-medium text-[#047857] tabular-nums">
              {sharePct(statusCounts.completed)}
            </span>
          </div>
        </OlaSpotlightSurface>

        <OlaSpotlightSurface
          spotRgb={stalledProjects > 0 ? '225 29 72' : '109 40 217'}
          className={`stagger-card surface-card card-interactive relative overflow-hidden rounded-2xl border p-5 col-span-2 sm:col-span-1 ${
            stalledProjects > 0 ? 'border-[#FDA4AF]' : 'border-[#E3E8F0]'
          }`}
        >
          <div className="relative z-10 flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {stalledProjects > 0 ? tx('停滞', 'Stalled') : tx('灵感', 'Ideas')}
            </span>
            <span
              className={`flex h-7 w-7 items-center justify-center rounded-lg border ${
                stalledProjects > 0
                  ? 'border-[#FECDD3] bg-[#FFF1F2] text-[#E11D48]'
                  : 'border-[#DDD6FE] bg-[#F5F3FF] text-[#6D28D9]'
              }`}
            >
              {stalledProjects > 0 ? (
                <AlertTriangle className="h-3.5 w-3.5" />
              ) : (
                <Sparkles className="h-3.5 w-3.5" />
              )}
            </span>
          </div>
          <div className="relative z-10 mt-3 flex items-baseline justify-between gap-2">
            <span
              className={`text-[30px] font-semibold leading-none tracking-[-0.03em] ${
                stalledProjects > 0 ? 'text-[#BE123C]' : 'text-[#0F172A]'
              }`}
            >
              <OdometerNumber value={stalledProjects > 0 ? stalledProjects : inboxIdeas} />
            </span>
            <span className="text-[12px] font-medium text-[#526074] tabular-nums">
              {stalledProjects > 0 ? tx('预警', 'Alert') : tx('待处理', 'Inbox')}
            </span>
          </div>
        </OlaSpotlightSurface>
      </div>

      {/* 3 Cohesive Analytical Charts */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        <section className="stagger-card surface-card relative overflow-hidden rounded-2xl p-5 min-w-0 xl:col-span-4 flex flex-col">
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-[15.5px] font-semibold tracking-[-0.01em] text-[#0F172A]">
              {tx('状态分布', 'Status')}
            </h2>
            {statusFilter !== 'all' && (
              <Button variant="subtle" size="xs" onClick={() => setStatusFilter('all')}>
                {tx('重置', 'Reset')}
              </Button>
            )}
          </div>
          <div className="mt-4 flex-1 flex items-center">
            <div className="w-full">
              <StatusDistributionChart
                items={analytics?.projects_by_status ?? []}
                selectedStatus={statusFilter}
                onSelectStatus={setStatusFilter}
              />
            </div>
          </div>
        </section>

        <section className="stagger-card surface-card relative overflow-hidden rounded-2xl p-5 min-w-0 xl:col-span-5 flex flex-col">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0">
              <h2 className="text-[15.5px] font-semibold tracking-[-0.01em] text-[#0F172A]">
                {tx('14 天对话趋势', '14d Chat Trend')}
              </h2>
              <p className="mt-0.5 text-[11.5px] text-[#64748B]">
                {tx(
                  '近 14 天每日活跃会话数（按会话最后更新时间）',
                  'Active sessions/day (last 14d)',
                )}
              </p>
            </div>
            <Activity className="mt-0.5 h-4 w-4 text-[#526074] shrink-0" />
          </div>
          <div className="mt-3 flex-1 flex items-center">
            <div className="w-full">
              <ActivityTimelineChart
                dailyChats={analytics?.daily_client_chats}
                series={analytics?.activity_over_time ?? []}
              />
            </div>
          </div>
        </section>

        <section className="stagger-card surface-card relative overflow-hidden rounded-2xl p-5 min-w-0 xl:col-span-3 flex flex-col">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0">
              <h2 className="text-[15.5px] font-semibold tracking-[-0.01em] text-[#0F172A]">
                {tx('客户端分布', 'Clients')}
              </h2>
              <p className="mt-0.5 text-[11.5px] text-[#64748B]">
                {tx('会话次数 · 占比', 'Sessions · Share')}
              </p>
            </div>

            <div
              role="group"
              aria-label={tx('客户端统计窗口', 'Client activity range')}
              className="relative inline-flex shrink-0 items-center gap-0.5 rounded-lg border border-[#E3E8F0] bg-[#F1F4F9] p-0.5"
            >
              {(
                [
                  { id: '14d', testId: 'client-range-14d', zh: '近 14 天', en: '14d' },
                  { id: 'all', testId: 'client-range-all', zh: '全部历史', en: 'All' },
                ] as const
              ).map((opt) => {
                const active = activeClientRange === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    data-testid={opt.testId}
                    aria-pressed={active}
                    onClick={() => setClientRange(opt.id)}
                    className={`tactile-press relative rounded-md px-2 py-0.5 text-[11px] font-semibold ${
                      active
                        ? 'text-[#0F172A]'
                        : 'text-[#475569] hover:text-[#0F172A]'
                    }`}
                  >
                    {active && (
                      <motion.span
                        layoutId="overview-client-range-pill"
                        aria-hidden="true"
                        transition={SPRING_PILL_TRANSITION}
                        className="pointer-events-none absolute inset-0 rounded-md bg-white shadow-[0_1px_2px_rgb(15_23_42/0.09)]"
                      />
                    )}
                    <span className="relative z-10">{tx(opt.zh, opt.en)}</span>
                  </button>
                );
              })}
            </div>
          </div>
          <div className="mt-3 flex-1 flex items-center">
            <div className="w-full">
              <ClientActivityChart items={activeClientItems} />
            </div>
          </div>
        </section>
      </div>

      {/* Shipped Pulse: Open PRs, Merged PRs, Releases, Milestones & Features */}
      {shippedPulse &&
        (projects.length > 0 ||
          shippedPulse.recent_achievements.length > 0 ||
          openPrItems.length > 0) && (
          <section
            data-testid="overview-shipped-pulse"
            className="surface-card rounded-2xl p-5 space-y-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-3 min-w-0">
                <h2 className="text-[16px] font-semibold tracking-[-0.015em] text-[#0F172A]">
                  {tx('近期成果', 'Recent Shipped')}
                </h2>
                <div className="flex flex-wrap items-center gap-2 text-[12px] font-medium text-[#475569] tabular-nums">
                  {openPrCount > 0 && (
                    <button
                      type="button"
                      data-testid="overview-open-prs-badge"
                      onClick={() =>
                        setPulseFilter((prev) => (prev === 'pr_open' ? 'all' : 'pr_open'))
                      }
                      className="tactile-press inline-flex items-center gap-1 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[11.5px] font-semibold text-[#047857] hover:border-[#6EE7B7]"
                    >
                      <GitPullRequest className="h-3 w-3" />
                      <span>
                        {tx(`待合并 PR ${openPrCount}`, `${openPrCount} open PR`)}
                      </span>
                    </button>
                  )}
                  <span className="inline-flex items-center gap-1 text-[#6D28D9]">
                    <GitPullRequest className="h-3.5 w-3.5" />
                    <span>
                      {tx(
                        `已合并 PR ${shippedPulse.stats.merged_prs_14d}`,
                        `${shippedPulse.stats.merged_prs_14d} merged`,
                      )}
                    </span>
                  </span>
                  <span className="text-[#CBD5E1]">·</span>
                  <span className="inline-flex items-center gap-1 text-[#1D4ED8]">
                    <Tag className="h-3.5 w-3.5" />
                    <span>
                      {tx(
                        `版本 ${shippedPulse.stats.releases_14d}`,
                        `${shippedPulse.stats.releases_14d} tags`,
                      )}
                    </span>
                  </span>
                  <span className="text-[#CBD5E1]">·</span>
                  <span className="inline-flex items-center gap-1 text-[#047857]">
                    <Flag className="h-3.5 w-3.5" />
                    <span>
                      {tx(
                        `里程碑 ${shippedPulse.stats.milestones_done_14d}`,
                        `${shippedPulse.stats.milestones_done_14d} milestones`,
                      )}
                    </span>
                  </span>
                </div>
              </div>

              <div className="relative inline-flex flex-wrap items-center gap-0.5 rounded-xl bg-[#F1F5F9]/90 p-1 ring-1 ring-inset ring-[#E2E8F0]/80">
                {(
                  [
                    { id: 'all', zh: '全部', en: 'All' },
                    { id: 'pr_open', zh: '待合并 PR', en: 'Open PR' },
                    { id: 'pr_merged', zh: '已合并 PR', en: 'Merged' },
                    { id: 'release', zh: '版本', en: 'Release' },
                    { id: 'milestone_done', zh: '里程碑', en: 'Stage' },
                    { id: 'feature_commit', zh: '功能', en: 'Feat' },
                  ] as const
                ).map((tabOpt) => {
                  const active = pulseFilter === tabOpt.id;
                  return (
                    <button
                      key={tabOpt.id}
                      type="button"
                      data-testid={`pulse-filter-${tabOpt.id}`}
                      aria-pressed={active}
                      onClick={() => setPulseFilter(tabOpt.id)}
                      className={`tactile-press relative inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-[12px] font-semibold ${
                        active
                          ? 'text-[#0F172A]'
                          : 'text-[#475569] hover:text-[#0F172A]'
                      }`}
                    >
                      {active && (
                        <motion.span
                          layoutId="overview-pulse-pill"
                          aria-hidden="true"
                          transition={SPRING_PILL_TRANSITION}
                          className="pointer-events-none absolute inset-0 rounded-lg bg-white shadow-[0_1px_3px_rgb(15_23_42/0.08)]"
                        />
                      )}
                      <span className="relative z-10 inline-flex items-center gap-1">
                        <span>{tx(tabOpt.zh, tabOpt.en)}</span>
                        {tabOpt.id === 'pr_open' && openPrCount > 0 && (
                          <span className="rounded-full bg-[#ECFDF5] px-1.5 text-[10.5px] font-bold text-[#047857] tabular-nums">
                            {openPrCount}
                          </span>
                        )}
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>

            {visiblePulseItems.length === 0 ? (
              <div className="py-4 text-[13px] text-[#526074]">
                {pulseFilter === 'pr_open'
                  ? tx('当前没有待合并 PR', 'No open pull requests')
                  : tx('暂无近期交付', 'No shipped items yet')}
              </div>
            ) : (
              <div className="relative divide-y divide-[#EEF2F7]">
                <AnimatePresence initial={false} mode="popLayout">
                  {visiblePulseItems.map((row) => {
                    const refBadge = formatAchievementRefBadge(row.item);
                    const dateLabel = formatAchievementShortDate(row.item.timestamp);
                    const matchedProject = projects.find((p) => p.id === row.project_id);
                    const isOpenPr = row.item.kind === 'pr_open';
                    const itemUrl = row.item.url;
                    return (
                      <motion.div
                        key={`${row.project_id}:${row.item.id}`}
                        layout="position"
                        initial={{ opacity: 0, y: 4 }}
                        animate={{ opacity: 1, y: 0, transition: { duration: 0.16 } }}
                        exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
                        className={`flex flex-wrap items-center justify-between gap-2.5 py-2.5 ${
                          isOpenPr ? 'bg-[#ECFDF5]/35 -mx-2 px-2 rounded-lg' : ''
                        }`}
                      >
                        <div className="flex flex-wrap items-center gap-2 min-w-0 flex-1">
                          <AchievementBadge kind={row.item.kind} scope={row.item.scope} />
                          {refBadge && (
                            <span className="rounded bg-[#F1F4F9] px-1.5 py-0.5 font-mono text-[11.5px] font-semibold text-[#334155]">
                              {refBadge}
                            </span>
                          )}
                          {itemUrl ? (
                            <a
                              href={itemUrl}
                              target="_blank"
                              rel="noreferrer"
                              title={itemUrl}
                              onClick={(e) => {
                                e.preventDefault();
                                void openExternalUrl(itemUrl);
                              }}
                              className="inline-flex items-center gap-1 text-[13.5px] font-medium text-[#0F172A] hover:text-[#2563EB] hover:underline min-w-0 max-w-full"
                            >
                              <span className="truncate">{row.item.title}</span>
                              <ExternalLink className="h-3 w-3 shrink-0 text-[#64748B]" />
                            </a>
                          ) : (
                            <span className="text-[13.5px] font-medium text-[#0F172A] truncate">
                              {row.item.title}
                            </span>
                          )}
                          <span className="rounded-md border border-[#E3E8F0] bg-[#FAFBFD] px-2 py-0.5 text-[11.5px] font-medium text-[#475569] truncate max-w-[160px]">
                            {row.project_name}
                          </span>
                        </div>

                        <div className="flex items-center gap-2.5 shrink-0">
                          {(row.item.additions !== null || row.item.deletions !== null) && (
                            <span className="font-mono text-[11.5px] tabular-nums">
                              {row.item.additions !== null && (
                                <span className="text-[#059669]">+{row.item.additions}</span>
                              )}
                              {row.item.deletions !== null && (
                                <span className="ml-1 text-[#DC2626]">-{row.item.deletions}</span>
                              )}
                            </span>
                          )}
                          {dateLabel && (
                            <span className="text-[12px] text-[#526074] tabular-nums">
                              {dateLabel}
                            </span>
                          )}
                          {itemUrl && (
                            <a
                              href={itemUrl}
                              target="_blank"
                              rel="noreferrer"
                              aria-label={tx('在 GitHub 打开', 'Open on GitHub')}
                              title={tx('在 GitHub 打开', 'Open on GitHub')}
                              onClick={(e) => {
                                e.preventDefault();
                                void openExternalUrl(itemUrl);
                              }}
                              className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#E3E8F0] bg-white px-2 py-0.5 text-[11.5px] font-medium text-[#334155] hover:border-[#2563EB] hover:text-[#1D4ED8]"
                            >
                              <span>GitHub</span>
                              <ExternalLink className="h-3 w-3" />
                            </a>
                          )}
                          {matchedProject && (
                            <Button
                              variant="subtle"
                              size="xs"
                              onClick={() => onOpenProject(matchedProject)}
                            >
                              {tx('查看', 'Open')}
                            </Button>
                          )}
                        </div>
                      </motion.div>
                    );
                  })}
                </AnimatePresence>
              </div>
            )}
          </section>
        )}

      {/* High-Density Smart-Sorted Project Portrait Grid with Fluid Motion Layout */}
      <section className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-[#0F172A]">
              {tx('项目', 'Projects')}
            </h2>
            <span className="rounded-full border border-[#E3E8F0] bg-white px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums">
              {filteredProjects.length} / {projects.length}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-2.5">
            {/* Smart Sort Spring Pill */}
            <div
              data-testid="overview-sort-control"
              role="group"
              aria-label={tx('排序', 'Sort')}
              className="relative inline-flex items-center gap-0.5 rounded-xl bg-[#F1F5F9]/90 p-1 ring-1 ring-inset ring-[#E2E8F0]/80"
            >
              <ArrowUpDown className="ml-1.5 mr-0.5 h-3.5 w-3.5 text-[#526074]" />
              {(
                [
                  { id: 'smart', zh: '智能', en: 'Smart' },
                  { id: 'recent', zh: '活跃', en: 'Recent' },
                  { id: 'chats', zh: '聊天', en: 'Chats' },
                ] as const
              ).map((opt) => {
                const active = sortMode === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    aria-pressed={active}
                    onClick={() => setSortMode(opt.id)}
                    className={`tactile-press relative rounded-lg px-2.5 py-1 text-[12px] font-semibold ${
                      active
                        ? 'text-[#0F172A]'
                        : 'text-[#475569] hover:text-[#0F172A]'
                    }`}
                  >
                    {active && (
                      <motion.span
                        layoutId="overview-sort-pill"
                        aria-hidden="true"
                        transition={SPRING_PILL_TRANSITION}
                        className="pointer-events-none absolute inset-0 rounded-lg bg-white shadow-[0_1px_3px_rgb(15_23_42/0.08)]"
                      />
                    )}
                    <span className="relative z-10">{tx(opt.zh, opt.en)}</span>
                  </button>
                );
              })}
            </div>

            {/* Status Filter Spring Pill */}
            <div
              role="group"
              aria-label={tx('状态筛选', 'Status filter')}
              className="relative flex flex-wrap items-center gap-0.5 rounded-xl bg-[#F1F5F9]/90 p-1 ring-1 ring-inset ring-[#E2E8F0]/80"
            >
              {FILTER_STATUSES.map((st) => {
                const active = statusFilter === st;
                const count = st === 'all' ? projects.length : statusCounts[st] ?? 0;
                return (
                  <button
                    key={st}
                    type="button"
                    aria-pressed={active}
                    onClick={() => setStatusFilter(st)}
                    className={`tactile-press relative inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-[12px] font-semibold ${
                      active
                        ? 'text-[#0F172A]'
                        : 'text-[#475569] hover:text-[#0F172A]'
                    }`}
                  >
                    {active && (
                      <motion.span
                        layoutId="overview-status-pill"
                        aria-hidden="true"
                        transition={SPRING_PILL_TRANSITION}
                        className="pointer-events-none absolute inset-0 rounded-lg bg-white shadow-[0_1px_3px_rgb(15_23_42/0.08)]"
                      />
                    )}
                    <span className="relative z-10 inline-flex items-center gap-1">
                      <span>{st === 'all' ? tx('全部', 'All') : statusLabel(st)}</span>
                      <span className="text-[11.5px] text-[#526074] tabular-nums">{count}</span>
                    </span>
                  </button>
                );
              })}
            </div>
          </div>
        </div>

        {projects.length === 0 ? (
          <div className="surface-card rounded-2xl p-8 text-center space-y-4">
            <LottieEmptyOrbit tone="blue" size={56} />
            <div>
              <h3 className="text-[17px] font-semibold text-[#0F172A]">
                {tx('发现本地项目', 'Discover Local Projects')}
              </h3>
            </div>
            <div className="flex flex-wrap items-center justify-center gap-2">
              <ClientSourceBadge source="antigravity" />
              <ClientSourceBadge source="codex" />
              <ClientSourceBadge source="claude" />
              <ClientSourceBadge source="t3" />
            </div>
            <div className="flex flex-wrap items-center justify-center gap-2.5 pt-1">
              <Button
                variant="primary"
                size="md"
                leadingIcon={<Radar className="h-4 w-4" />}
                onClick={onOpenDiscovery}
              >
                {tx('扫描项目', 'Discover')}
              </Button>
              <Button variant="secondary" size="md" onClick={onGoBoard}>
                {tx('新建', 'Create')}
              </Button>
            </div>
          </div>
        ) : filteredProjects.length === 0 ? (
          <div className="surface-card rounded-2xl p-8 text-center space-y-3">
            <LottieEmptyOrbit tone="violet" size={48} />
            <div className="text-[14px] font-semibold text-[#0F172A]">
              {tx('暂无项目', 'No projects')}
            </div>
            <Button variant="subtle" size="sm" onClick={() => setStatusFilter('all')}>
              {tx('全部', 'All')}
            </Button>
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 md:grid-cols-3 xl:grid-cols-4">
            {filteredProjects.map((p) => (
              <motion.div
                key={p.id}
                layout="position"
                transition={SPRING_CARD_LAYOUT}
                className="min-w-0 flex"
              >
                <div className="w-full flex flex-col">
                  <ProjectShowcaseCard
                    project={p}
                    progress={shippedPulse?.project_summaries?.[p.id]}
                    subtitleHint={disambiguationMap.get(p.id)}
                    testId={`overview-project-card-${p.slug}`}
                    onInspect={onOpenProject}
                    onStatusChange={handleStatusChange}
                  />
                </div>
              </motion.div>
            ))}
          </div>
        )}
      </section>

      {/* Compact Stalled Strip */}
      {stalledList.length > 0 && (
        <section className="surface-card relative overflow-hidden rounded-2xl border border-[#FECDD3] p-5">
          <div className="flex items-center justify-between gap-2 pb-2">
            <h2 className="text-[15px] font-semibold text-[#0F172A]">
              {tx('停滞项目', 'Stalled')}
            </h2>
            <span className="rounded-full bg-[#FFF1F2] border border-[#FECDD3] px-2.5 py-0.5 text-[12px] font-semibold text-[#BE123C] tabular-nums">
              {tx(`${stalledList.length} 项`, `${stalledList.length}`)}
            </span>
          </div>
          <div className="divide-y divide-[#EEF2F7]">
            {stalledList.slice(0, 5).map((p) => (
              <div
                key={p.id}
                className="flex flex-wrap items-center justify-between gap-2 py-2.5"
              >
                <div className="flex flex-wrap items-center gap-2.5 min-w-0">
                  <span className="font-semibold text-[13.5px] text-[#0F172A] truncate">
                    {p.name}
                  </span>
                  <ProjectStatusBadge status={p.status} />
                  <StalledBadge staleDays={p.stale_days} />
                </div>
                <Button
                  variant="subtle"
                  size="xs"
                  className="shrink-0"
                  onClick={() => onOpenProject(p)}
                >
                  {tx('查看', 'Open')}
                </Button>
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
