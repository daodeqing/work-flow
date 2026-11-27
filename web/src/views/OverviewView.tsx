import { useMemo, useRef, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  ArrowUpDown,
  Flag,
  FolderKanban,
  GitPullRequest,
  Layers,
  Radar,
  Sparkles,
  Tag,
} from 'lucide-react';
import { hubApi } from '../api/client';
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
import { useSlidingPill } from '../components/ui/SlidingPill';
import { useCardStagger } from '../components/ui/motion';
import { useI18n } from '../i18n';
import type {
  AchievementKind,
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

interface OverviewViewProps {
  analytics: GlobalAnalyticsDto | null;
  projects: ProjectDto[];
  shippedPulse?: GlobalShippedPulseDto | null;
  onOpenProject: (project: ProjectDto) => void;
  onGoBoard: () => void;
  onOpenDiscovery: () => void;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

export function OverviewView({
  analytics,
  projects,
  shippedPulse,
  onOpenProject,
  onGoBoard,
  onOpenDiscovery,
  onRefresh,
  onNotice,
}: OverviewViewProps) {
  const { tx, lang, statusLabel } = useI18n();
  const [statusFilter, setStatusFilter] = useState<'all' | ProjectStatus>('all');
  const [sortMode, setSortMode] = useState<ProjectSortMode>('smart');
  const [pulseFilter, setPulseFilter] = useState<'all' | AchievementKind>('all');

  const rootRef = useRef<HTMLDivElement>(null);
  const filterNavRef = useRef<HTMLDivElement>(null);
  const showcaseRef = useRef<HTMLDivElement>(null);

  const filterPill = useSlidingPill(filterNavRef, `${statusFilter}-${lang}`);
  useCardStagger(rootRef, '.stagger-card', 'overview');
  useCardStagger(showcaseRef, '.showcase-card', `${statusFilter}-${sortMode}-${projects.length}`);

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

  const handleStatusChange = async (project: ProjectDto, next: ProjectStatus) => {
    try {
      await hubApi.updateProject(project.id, { status: next });
      onNotice(
        tx(
          `「${project.name}」已切换为${statusLabel(next)}`,
          `"${project.name}" marked ${statusLabel(next)}`,
        ),
      );
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('更新状态失败', 'Status update failed'));
    }
  };

  const sharePct = (count: number) =>
    totalProjects > 0 ? `${Math.round((count / totalProjects) * 100)}%` : '0%';

  return (
    <div ref={rootRef} className="space-y-6">
      {/* Unified Single-Row Masthead */}
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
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

        <div className="flex items-center gap-2">
          <Button
            data-testid="overview-discover-btn"
            variant="secondary"
            size="sm"
            leadingIcon={<Radar className="h-3.5 w-3.5 text-[#2563EB]" />}
            onClick={onOpenDiscovery}
          >
            {tx('扫描项目', 'Discover')}
          </Button>
          <Button
            variant="secondary"
            size="sm"
            leadingIcon={<FolderKanban className="h-3.5 w-3.5 text-[#475569]" />}
            onClick={onGoBoard}
          >
            {tx('项目', 'Projects')}
          </Button>
        </div>
      </div>

      {/* 5 Clean Architectural KPI Tiles */}
      <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
        <div
          onClick={() => setStatusFilter('all')}
          className={`stagger-card surface-card card-interactive relative overflow-hidden cursor-pointer rounded-2xl border p-5 ${
            statusFilter === 'all' ? 'border-[#2563EB] ring-1 ring-[#2563EB]/25' : 'border-[#E3E8F0]'
          }`}
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {tx('全部项目', 'All Projects')}
            </span>
            <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-[#F1F4F9] text-[#2563EB]">
              <Layers className="h-3.5 w-3.5" />
            </span>
          </div>
          <div className="mt-3 flex items-baseline justify-between gap-2">
            <span className="text-[30px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A]">
              <OdometerNumber value={totalProjects} />
            </span>
            <span className="text-[12px] font-medium text-[#526074] tabular-nums">
              {tx('100%', '100%')}
            </span>
          </div>
        </div>

        <div
          onClick={() => setStatusFilter((s) => (s === 'in_progress' ? 'all' : 'in_progress'))}
          className={`stagger-card surface-card card-interactive relative overflow-hidden cursor-pointer rounded-2xl border p-5 ${
            statusFilter === 'in_progress'
              ? 'border-[#2563EB] ring-1 ring-[#2563EB]/25'
              : 'border-[#E3E8F0]'
          }`}
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {statusLabel('in_progress')}
            </span>
            <span
              className={`flex h-7 w-7 items-center justify-center rounded-lg ${PROJECT_STATUS_THEMES.in_progress.iconBg}`}
            >
              <StatusAnimatedIcon status="in_progress" size="sm" />
            </span>
          </div>
          <div className="mt-3 flex items-baseline justify-between gap-2">
            <span className="text-[30px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A]">
              <OdometerNumber value={statusCounts.in_progress} />
            </span>
            <span className="text-[12px] font-medium text-[#1D4ED8] tabular-nums">
              {sharePct(statusCounts.in_progress)}
            </span>
          </div>
        </div>

        <div
          onClick={() => setStatusFilter((s) => (s === 'incubating' ? 'all' : 'incubating'))}
          className={`stagger-card surface-card card-interactive relative overflow-hidden cursor-pointer rounded-2xl border p-5 ${
            statusFilter === 'incubating'
              ? 'border-[#7C3AED] ring-1 ring-[#7C3AED]/25'
              : 'border-[#E3E8F0]'
          }`}
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {statusLabel('incubating')}
            </span>
            <span
              className={`flex h-7 w-7 items-center justify-center rounded-lg ${PROJECT_STATUS_THEMES.incubating.iconBg}`}
            >
              <StatusAnimatedIcon status="incubating" size="sm" />
            </span>
          </div>
          <div className="mt-3 flex items-baseline justify-between gap-2">
            <span className="text-[30px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A]">
              <OdometerNumber value={statusCounts.incubating} />
            </span>
            <span className="text-[12px] font-medium text-[#6D28D9] tabular-nums">
              {sharePct(statusCounts.incubating)}
            </span>
          </div>
        </div>

        <div
          onClick={() => setStatusFilter((s) => (s === 'completed' ? 'all' : 'completed'))}
          className={`stagger-card surface-card card-interactive relative overflow-hidden cursor-pointer rounded-2xl border p-5 ${
            statusFilter === 'completed'
              ? 'border-[#059669] ring-1 ring-[#059669]/25'
              : 'border-[#E3E8F0]'
          }`}
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-[13px] font-medium text-[#475569]">
              {statusLabel('completed')}
            </span>
            <span
              className={`flex h-7 w-7 items-center justify-center rounded-lg ${PROJECT_STATUS_THEMES.completed.iconBg}`}
            >
              <StatusAnimatedIcon status="completed" size="sm" />
            </span>
          </div>
          <div className="mt-3 flex items-baseline justify-between gap-2">
            <span className="text-[30px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A]">
              <OdometerNumber value={statusCounts.completed} />
            </span>
            <span className="text-[12px] font-medium text-[#047857] tabular-nums">
              {sharePct(statusCounts.completed)}
            </span>
          </div>
        </div>

        <div
          className={`stagger-card surface-card card-interactive relative overflow-hidden rounded-2xl border p-5 col-span-2 sm:col-span-1 ${
            stalledProjects > 0 ? 'border-[#FDA4AF]' : 'border-[#E3E8F0]'
          }`}
        >
          <div className="flex items-center justify-between gap-2">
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
          <div className="mt-3 flex items-baseline justify-between gap-2">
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
        </div>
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
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-[15.5px] font-semibold tracking-[-0.01em] text-[#0F172A]">
              {tx('14 天对话趋势', '14d Chat Trend')}
            </h2>
            <Activity className="h-4 w-4 text-[#526074] shrink-0" />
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
          <h2 className="text-[15.5px] font-semibold tracking-[-0.01em] text-[#0F172A]">
            {tx('客户端分布', 'Clients')}
          </h2>
          <div className="mt-4 flex-1 flex items-center">
            <div className="w-full">
              <ClientActivityChart items={analytics?.client_activity ?? []} />
            </div>
          </div>
        </section>
      </div>

      {/* Shipped Pulse: Recent Merged PRs, Releases, Milestones & Features */}
      {shippedPulse && (projects.length > 0 || shippedPulse.recent_achievements.length > 0) && (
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
                <span className="inline-flex items-center gap-1 text-[#6D28D9]">
                  <GitPullRequest className="h-3.5 w-3.5" />
                  <span>{tx(`PR ${shippedPulse.stats.merged_prs_14d}`, `${shippedPulse.stats.merged_prs_14d} PRs`)}</span>
                </span>
                <span className="text-[#CBD5E1]">·</span>
                <span className="inline-flex items-center gap-1 text-[#1D4ED8]">
                  <Tag className="h-3.5 w-3.5" />
                  <span>{tx(`版本 ${shippedPulse.stats.releases_14d}`, `${shippedPulse.stats.releases_14d} tags`)}</span>
                </span>
                <span className="text-[#CBD5E1]">·</span>
                <span className="inline-flex items-center gap-1 text-[#047857]">
                  <Flag className="h-3.5 w-3.5" />
                  <span>{tx(`里程碑 ${shippedPulse.stats.milestones_done_14d}`, `${shippedPulse.stats.milestones_done_14d} milestones`)}</span>
                </span>
              </div>
            </div>

            <div className="inline-flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1">
              {(
                [
                  { id: 'all', zh: '全部', en: 'All' },
                  { id: 'pr_merged', zh: 'PR', en: 'PR' },
                  { id: 'release', zh: '版本', en: 'Release' },
                  { id: 'milestone_done', zh: '里程碑', en: 'Stage' },
                  { id: 'feature_commit', zh: '功能', en: 'Feat' },
                ] as const
              ).map((tabOpt) => (
                <button
                  key={tabOpt.id}
                  type="button"
                  onClick={() => setPulseFilter(tabOpt.id)}
                  className={`tactile-press rounded-lg px-2.5 py-1 text-[12px] font-semibold ${
                    pulseFilter === tabOpt.id
                      ? 'bg-white text-[#0F172A] shadow-[0_1px_2px_rgb(15_23_42/0.07)]'
                      : 'text-[#475569] hover:text-[#0F172A]'
                  }`}
                >
                  {tx(tabOpt.zh, tabOpt.en)}
                </button>
              ))}
            </div>
          </div>

          {(() => {
            const visibleItems = shippedPulse.recent_achievements
              .filter((row) => pulseFilter === 'all' || row.item.kind === pulseFilter)
              .slice(0, 6);
            if (visibleItems.length === 0) {
              return (
                <div className="py-4 text-[13px] text-[#526074]">
                  {tx('暂无近期交付', 'No shipped items yet')}
                </div>
              );
            }
            return (
              <div className="divide-y divide-[#EEF2F7]">
                {visibleItems.map((row) => {
                  const refBadge = formatAchievementRefBadge(row.item);
                  const dateLabel = formatAchievementShortDate(row.item.timestamp);
                  const matchedProject = projects.find((p) => p.id === row.project_id);
                  return (
                    <div
                      key={`${row.project_id}:${row.item.id}`}
                      className="flex flex-wrap items-center justify-between gap-2.5 py-2.5"
                    >
                      <div className="flex flex-wrap items-center gap-2 min-w-0 flex-1">
                        <AchievementBadge kind={row.item.kind} />
                        {refBadge && (
                          <span className="rounded bg-[#F1F4F9] px-1.5 py-0.5 font-mono text-[11.5px] font-semibold text-[#334155]">
                            {refBadge}
                          </span>
                        )}
                        <span className="text-[13.5px] font-medium text-[#0F172A] truncate">
                          {row.item.title}
                        </span>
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
                    </div>
                  );
                })}
              </div>
            );
          })()}
        </section>
      )}

      {/* High-Density Smart-Sorted Project Portrait Grid */}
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
            {/* Smart Sort Segmented Pill */}
            <div
              data-testid="overview-sort-control"
              role="group"
              aria-label={tx('排序', 'Sort')}
              className="inline-flex items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
            >
              <ArrowUpDown className="ml-1.5 mr-0.5 h-3.5 w-3.5 text-[#526074]" />
              {(
                [
                  { id: 'smart', zh: '智能', en: 'Smart' },
                  { id: 'recent', zh: '活跃', en: 'Recent' },
                  { id: 'chats', zh: '聊天', en: 'Chats' },
                ] as const
              ).map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => setSortMode(opt.id)}
                  className={`tactile-press rounded-lg px-2.5 py-1 text-[12px] font-semibold ${
                    sortMode === opt.id
                      ? 'bg-white text-[#0F172A] shadow-[0_1px_2px_rgb(15_23_42/0.07)]'
                      : 'text-[#475569] hover:text-[#0F172A]'
                  }`}
                >
                  {tx(opt.zh, opt.en)}
                </button>
              ))}
            </div>

            {/* Status Filter Sliding Pill */}
            <div
              ref={filterNavRef}
              role="group"
              aria-label={tx('状态筛选', 'Status filter')}
              className="relative flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
            >
              <span
                aria-hidden="true"
                className="pointer-events-none absolute left-0 top-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)] transition-[transform,width,height,opacity] duration-200 ease-[var(--ease-out)]"
                style={{
                  opacity: filterPill.ready ? 1 : 0,
                  width: filterPill.width,
                  height: filterPill.height,
                  transform: `translate3d(${filterPill.left}px, ${filterPill.top}px, 0)`,
                }}
              />
              {FILTER_STATUSES.map((st) => {
                const active = statusFilter === st;
                const count = st === 'all' ? projects.length : statusCounts[st] ?? 0;
                return (
                  <button
                    key={st}
                    type="button"
                    data-pill-key={`${st}-${lang}`}
                    aria-pressed={active}
                    onClick={() => setStatusFilter(st)}
                    className={`tactile-press relative z-10 inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-[12px] font-semibold ${
                      active
                        ? `${filterPill.ready ? 'bg-transparent' : 'bg-white'} text-[#0F172A]`
                        : 'text-[#475569] hover:text-[#0F172A]'
                    }`}
                  >
                    <span>{st === 'all' ? tx('全部', 'All') : statusLabel(st)}</span>
                    <span className="text-[11.5px] text-[#526074] tabular-nums">{count}</span>
                  </button>
                );
              })}
            </div>
          </div>
        </div>

        {projects.length === 0 ? (
          <div className="surface-card rounded-2xl p-8 text-center space-y-4">
            <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl bg-[#2563EB] text-white shadow-[var(--shadow-btn-primary)]">
              <Radar className="h-6 w-6" />
            </div>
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
            <div className="text-[14px] font-semibold text-[#0F172A]">
              {tx('暂无项目', 'No projects')}
            </div>
            <Button variant="subtle" size="sm" onClick={() => setStatusFilter('all')}>
              {tx('全部', 'All')}
            </Button>
          </div>
        ) : (
          <div
            ref={showcaseRef}
            className="grid grid-cols-1 gap-4 sm:grid-cols-2 md:grid-cols-3 xl:grid-cols-4"
          >
            {filteredProjects.map((p) => (
              <ProjectShowcaseCard
                key={p.id}
                project={p}
                progress={shippedPulse?.project_summaries?.[p.id]}
                subtitleHint={disambiguationMap.get(p.id)}
                testId={`overview-project-card-${p.slug}`}
                onInspect={onOpenProject}
                onStatusChange={handleStatusChange}
              />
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
