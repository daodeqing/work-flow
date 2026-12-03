import { useMemo, useRef, useState, type ReactNode } from 'react';
import { toast } from 'sonner';
import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  ChevronRight,
  Clock,
  ExternalLink,
  Flag,
  FolderOpen,
  GitPullRequest,
  Layers,
  Lightbulb,
  Play,
  Plus,
  Radar,
  RefreshCw,
  Tag,
} from '../assets/work-flow-action-icons';
import { AnimatePresence, motion } from 'motion/react';
import { hubApi, openExternalUrl } from '../api/client';
import { intelligenceApi } from '../api/intelligence';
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
import {
  ClientSourceBadge,
  ProjectStatusBadge,
  StalledBadge,
} from '../components/StatusBadge';
import { Button } from '../components/ui/Button';
import { LottieSuccessBurst } from '../components/ui/LottieMicro';
import { WorkflowFlowMap } from '../components/visuals/WorkflowFlowMap';
import {
  FAST_EXIT_TRANSITION,
  SPRING_PILL_TRANSITION,
  prefersReducedMotion,
  useCardStagger,
} from '../components/ui/motion';
import { useI18n } from '../i18n';
import { formatSyncAgo } from '../lib/uiPrefs';
import type {
  AchievementKind,
  GlobalAchievementItemDto,
  GlobalAnalyticsDto,
  GlobalShippedPulseDto,
  ProjectDto,
  ProjectHoverTagDto,
  ProjectStatus,
} from '../types/api';
import { buildProjectDisambiguationMap, sortProjects } from '../utils/projects';
import './OverviewView.css';

type PulseFilter = 'all' | AchievementKind;

interface OverviewMetricProps {
  label: string;
  value: number;
  icon: ReactNode;
  detail?: string;
  tone?: 'primary' | 'alert';
  onClick?: () => void;
}

function OverviewMetric({ label, value, icon, detail, tone, onClick }: OverviewMetricProps) {
  const content = (
    <>
      <span className="wf-overview-metric__heading">
        <span className="wf-overview-metric__icon" aria-hidden="true">{icon}</span>
        <span>{label}</span>
        {onClick && <ChevronRight className="wf-overview-metric__arrow" />}
      </span>
      <span className="wf-overview-metric__reading">
        <strong>{value}</strong>
        {detail && <span>{detail}</span>}
      </span>
    </>
  );

  return onClick ? (
    <button type="button" className="wf-overview-metric" data-tone={tone} onClick={onClick}>
      {content}
    </button>
  ) : (
    <div className="wf-overview-metric" data-tone={tone}>{content}</div>
  );
}

function formatLastSynced(iso: string | null | undefined, lang: 'zh' | 'en'): string | null {
  if (!iso || Number.isNaN(Date.parse(iso))) return null;
  return formatSyncAgo(iso, lang);
}

interface OverviewViewProps {
  analytics: GlobalAnalyticsDto | null;
  projects: ProjectDto[];
  shippedPulse?: GlobalShippedPulseDto | null;
  lastSyncAt?: string | null;
  onOpenProject: (project: ProjectDto) => void;
  onGoBoard: () => void;
  onGoIdeas?: () => void;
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
  onGoIdeas,
  onOpenDiscovery,
  onRefresh,
  onNotice,
}: OverviewViewProps) {
  const { tx, lang, statusLabel } = useI18n();
  const [pulseFilter, setPulseFilter] = useState<PulseFilter>('all');
  const [clientRange, setClientRange] = useState<'14d' | 'all' | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [refreshPulseKey, setRefreshPulseKey] = useState(0);

  const rootRef = useRef<HTMLDivElement>(null);
  const shippedPulseRef = useRef<HTMLElement>(null);
  const hoverTagsLoadedRef = useRef(false);
  const [projectTags, setProjectTags] = useState<Record<string, ProjectHoverTagDto>>({});
  // Subtle initial entrance on mount only — never re-fade cards on filter/sort clicks
  useCardStagger(rootRef, '.stagger-card', 'overview');

  const handleHoverProjectNode = () => {
    if (hoverTagsLoadedRef.current) return;
    hoverTagsLoadedRef.current = true;
    void intelligenceApi
      .getProjectHoverTags()
      .then(setProjectTags)
      .catch(() => {
        hoverTagsLoadedRef.current = false;
      });
  };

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

  const focusPulseSection = (nextFilter: PulseFilter) => {
    setPulseFilter(nextFilter);
    window.requestAnimationFrame(() => {
      shippedPulseRef.current?.scrollIntoView({
        behavior: prefersReducedMotion() ? 'auto' : 'smooth',
        block: 'nearest',
      });
    });
  };

  const stalledList = useMemo(
    () => sortProjects(projects.filter((p) => p.stalled), 'smart'),
    [projects],
  );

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
      toast.error(err instanceof Error ? err.message : tx('刷新失败', 'Refresh failed'));
    } finally {
      setRefreshing(false);
    }
  };

  const retryLoad = async () => {
    if (refreshing) return;
    setRefreshing(true);
    try {
      await onRefresh({ force: true });
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('刷新失败', 'Refresh failed'));
    } finally {
      setRefreshing(false);
    }
  };

  const sharePct = (count: number) =>
    totalProjects > 0 ? `${Math.round((count / totalProjects) * 100)}%` : '0%';

  const syncLabel = formatLastSynced(lastSyncAt ?? shippedPulse?.generated_at, lang);
  const refreshButton = (
    <Button
      data-testid="overview-refresh-btn"
      variant="secondary"
      size="sm"
      loading={refreshing}
      leadingIcon={<RefreshCw size={16} />}
      onClick={() => void (analytics ? handleFullRefresh() : retryLoad())}
    >
      {refreshing ? tx('刷新中…', 'Refreshing...') : tx('刷新', 'Refresh')}
    </Button>
  );

  if (!analytics) {
    return (
      <div className="wf-overview">
        <header className="wf-overview__header">
          <h1>{tx('总览', 'Overview')}</h1>
        </header>
        <section className="wf-overview__onboard wf-overview__onboard--error">
          <span className="wf-overview__onboard-icon" aria-hidden="true"><AlertTriangle size={27} /></span>
          <div className="wf-overview__onboard-copy" role="status">
            <h2>{tx('总览数据加载失败', 'Overview data is unavailable')}</h2>
            <p>{tx('请确认本地服务已启动，然后刷新。', 'Check that the local service is running, then refresh.')}</p>
          </div>
          <div className="wf-overview__onboard-actions">{refreshButton}</div>
        </section>
      </div>
    );
  }

  return (
    <div ref={rootRef} className="wf-overview">
      <header className="wf-overview__header">
        <h1>{tx('总览', 'Overview')}</h1>
        <div className="wf-overview__header-actions">
          {syncLabel && (
            <span className="wf-overview__sync" role="status">
              {refreshPulseKey > 0 ? (
                <LottieSuccessBurst playKey={refreshPulseKey} size={16} />
              ) : (
                <Clock size={16} />
              )}
              {syncLabel}
            </span>
          )}
          {refreshButton}
        </div>
      </header>

      {projects.length === 0 && (
        <section data-testid="overview-empty-state" className="wf-overview__onboard">
          <span className="wf-overview__onboard-icon" aria-hidden="true"><FolderOpen size={30} /></span>
          <div className="wf-overview__onboard-copy">
            <h2>{tx('把本地项目加入工作台', 'Add your local projects')}</h2>
            <p>
              {tx(
                '扫描 AI 编程客户端中用过的项目，也可以手动添加项目。',
                'Find projects you have used in your AI coding clients, or add one yourself.',
              )}
            </p>
            <div className="wf-overview__clients">
              <ClientSourceBadge source="antigravity" />
              <ClientSourceBadge source="codex" />
              <ClientSourceBadge source="claude" />
              <ClientSourceBadge source="t3" />
            </div>
          </div>
          <div className="wf-overview__onboard-actions">
            <Button
              variant="primary"
              data-testid="overview-empty-scan-btn"
              leadingIcon={<Radar size={17} />}
              onClick={onOpenDiscovery}
            >
              {tx('扫描本地项目', 'Scan local projects')}
            </Button>
            <Button
              variant="secondary"
              data-testid="overview-empty-create-btn"
              leadingIcon={<Plus size={17} />}
              onClick={onGoBoard}
            >
              {tx('新建项目', 'Create project')}
            </Button>
          </div>
        </section>
      )}

      <section className="wf-overview__metrics" aria-label={tx('项目与灵感摘要', 'Projects and ideas summary')}>
        <OverviewMetric
          label={tx('全部项目', 'All projects')}
          value={totalProjects}
          icon={<Layers size={18} />}
          tone="primary"
          onClick={onGoBoard}
        />
        <OverviewMetric
          label={statusLabel('in_progress')}
          value={statusCounts.in_progress}
          detail={sharePct(statusCounts.in_progress)}
          icon={<Play size={18} />}
          onClick={onGoBoard}
        />
        <OverviewMetric
          label={statusLabel('incubating')}
          value={statusCounts.incubating}
          detail={sharePct(statusCounts.incubating)}
          icon={<Lightbulb size={18} />}
          onClick={onGoBoard}
        />
        <OverviewMetric
          label={statusLabel('completed')}
          value={statusCounts.completed}
          detail={sharePct(statusCounts.completed)}
          icon={<CheckCircle2 size={18} />}
          onClick={onGoBoard}
        />
        {stalledProjects > 0 ? (
          <OverviewMetric
            label={tx('停滞项目', 'Stalled projects')}
            value={stalledProjects}
            icon={<AlertTriangle size={18} />}
            tone="alert"
            onClick={onGoBoard}
          />
        ) : (
          <OverviewMetric
            label={tx('待处理灵感', 'Ideas inbox')}
            value={inboxIdeas}
            icon={<Lightbulb size={18} />}
            onClick={onGoIdeas}
          />
        )}
      </section>

      {/* Interactive Data-Driven Workflow Flow Map */}
      <WorkflowFlowMap
        projects={projects}
        disambiguationMap={disambiguationMap}
        projectTags={projectTags}
        statusCounts={statusCounts}
        inboxIdeas={inboxIdeas}
        stalledProjects={stalledProjects}
        stalledList={stalledList}
        clientItems={activeClientItems}
        clientRange={activeClientRange}
        shippedPulse={shippedPulse}
        openPrItems={openPrItems}
        openPrCount={openPrCount}
        statusFilter="all"
        refreshPulseKey={refreshPulseKey}
        onSelectStatus={() => onGoBoard()}
        onOpenProject={onOpenProject}
        onHoverProjectNode={handleHoverProjectNode}
        onGoBoard={onGoBoard}
        onGoIdeas={onGoIdeas}
        onOpenDiscovery={onOpenDiscovery}
        onFocusOpenPrs={() => focusPulseSection('pr_open')}
        onFocusShipped={() => focusPulseSection('all')}
      />

      {/* Shipped Pulse: Open PRs, Merged PRs, Releases, Milestones & Features */}
      {shippedPulse &&
        (projects.length > 0 ||
          shippedPulse.recent_achievements.length > 0 ||
          openPrItems.length > 0) && (
          <section
            ref={shippedPulseRef}
            data-testid="overview-shipped-pulse"
            className="wf-overview__panel wf-overview__deliveries"
          >
            <div className="wf-overview__delivery-header">
              <div className="wf-overview__delivery-title">
                <h2>{tx('近期成果', 'Recent Shipped')}</h2>
                <div className="wf-overview__delivery-summary">
                  {openPrCount > 0 && (
                    <button
                      type="button"
                      data-testid="overview-open-prs-badge"
                      title={tx('等待合并到主分支的代码变更请求 (Pull Request)', 'Open Pull Requests awaiting merge')}
                      onClick={() =>
                        setPulseFilter((prev) => (prev === 'pr_open' ? 'all' : 'pr_open'))
                      }
                      aria-pressed={pulseFilter === 'pr_open'}
                      className="wf-overview__open-prs"
                    >
                      <GitPullRequest className="h-3 w-3" />
                      <span>
                        {tx(`待合并 PR ${openPrCount}`, `${openPrCount} open PR`)}
                      </span>
                    </button>
                  )}
                  <span
                    title={tx('近 14 天内已合并的代码变更请求', 'Pull requests merged in the last 14 days')}
                    className="inline-flex items-center gap-1 text-[#6D28D9]"
                  >
                    <GitPullRequest className="h-3.5 w-3.5" />
                    <span>
                      {tx(
                        `已合并 PR ${shippedPulse.stats.merged_prs_14d}`,
                        `${shippedPulse.stats.merged_prs_14d} merged`,
                      )}
                    </span>
                  </span>
                  <span
                    title={tx('近 14 天发布的新版本标签 (Git Tag)', 'Version tags released in the last 14 days')}
                    className="inline-flex items-center gap-1 text-[#1D4ED8]"
                  >
                    <Tag className="h-3.5 w-3.5" />
                    <span>
                      {tx(
                        `版本 ${shippedPulse.stats.releases_14d}`,
                        `${shippedPulse.stats.releases_14d} tags`,
                      )}
                    </span>
                  </span>
                  <span
                    title={tx('近 14 天已完成的阶段目标', 'Milestones completed in the last 14 days')}
                    className="inline-flex items-center gap-1 text-[#047857]"
                  >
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

              <div
                role="group"
                aria-label={tx('筛选近期成果', 'Filter recent deliveries')}
                className="wf-overview__segments wf-overview__segments--deliveries"
              >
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
                      className="wf-overview__segment"
                    >
                      {active && (
                        <motion.span
                          layoutId="overview-pulse-pill"
                          aria-hidden="true"
                          transition={SPRING_PILL_TRANSITION}
                          className="wf-overview__segment-fill"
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
              <p className="wf-overview__empty-deliveries">
                {pulseFilter === 'pr_open'
                  ? tx('当前没有待合并 PR', 'No open pull requests')
                  : tx('这个筛选范围内还没有成果', 'No deliveries match this filter')}
              </p>
            ) : (
              <ul className="wf-overview__delivery-list">
                <AnimatePresence initial={false} mode="popLayout">
                  {visiblePulseItems.map((row) => {
                    const refBadge = formatAchievementRefBadge(row.item);
                    const dateLabel = formatAchievementShortDate(row.item.timestamp);
                    const matchedProject = projects.find((p) => p.id === row.project_id);
                    const itemUrl = row.item.url;
                    return (
                      <motion.li
                        key={`${row.project_id}:${row.item.id}`}
                        layout="position"
                        initial={{ opacity: 0, y: 4 }}
                        animate={{ opacity: 1, y: 0, transition: { duration: 0.16 } }}
                        exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
                        className="wf-overview__delivery"
                      >
                        <div className="wf-overview__delivery-name">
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
                              className="wf-overview__delivery-link"
                            >
                              <span>{row.item.title}</span>
                              <ExternalLink size={15} />
                            </a>
                          ) : (
                            <span className="wf-overview__delivery-label">{row.item.title}</span>
                          )}
                          <span className="rounded-md border border-[#E3E8F0] bg-[#FAFBFD] px-2 py-0.5 text-[11.5px] font-medium text-[#475569] truncate max-w-[160px]">
                            {row.project_name}
                          </span>
                        </div>

                        <div className="wf-overview__delivery-actions">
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
                      </motion.li>
                    );
                  })}
                </AnimatePresence>
              </ul>
            )}
          </section>
        )}

      {/* 3 Cohesive Analytical Charts */}
      <div className="wf-overview__charts">
        <section className="stagger-card wf-overview__panel wf-overview__panel--status">
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-[15.5px] font-semibold tracking-[-0.01em] text-[#0F172A]">
              {tx('状态分布', 'Status')}
            </h2>
          </div>
          <div className="mt-4 flex-1 flex items-center">
            <div className="w-full">
              <StatusDistributionChart
                items={analytics?.projects_by_status ?? []}
                selectedStatus="all"
                onSelectStatus={() => onGoBoard()}
              />
            </div>
          </div>
        </section>

        <section className="stagger-card wf-overview__panel wf-overview__panel--activity">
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

        <section className="stagger-card wf-overview__panel wf-overview__panel--clients">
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
              className="wf-overview__segments"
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
                    className="wf-overview__segment"
                  >
                    {active && (
                      <motion.span
                        layoutId="overview-client-range-pill"
                        aria-hidden="true"
                        transition={SPRING_PILL_TRANSITION}
                        className="wf-overview__segment-fill"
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

      {/* Compact Stalled Strip */}
      {stalledList.length > 0 && (
        <section className="wf-overview__panel wf-overview__stalled">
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
