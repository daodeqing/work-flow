import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AnimatePresence, motion, useReducedMotion } from 'motion/react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  Clock,
  Copy,
  ExternalLink,
  FolderOpen,
  GitBranch,
  GitPullRequest,
  Lightbulb,
  Radar,
  RefreshCw,
  Sparkles,
  Star,
  Trash2,
  X,
} from '../assets/work-flow-action-icons';
import { hubApi, openExternalUrl } from '../api/client';
import { intelligenceApi } from '../api/intelligence';
import {
  AchievementBadge,
  formatAchievementRefBadge,
  formatAchievementShortDate,
} from '../components/AchievementVisuals';
import {
  ClientSourceBadge,
  ProjectStatusBadge,
  StalledBadge,
} from '../components/StatusBadge';
import { Button, IconButton } from '../components/ui/Button';
import { LottieSuccessBurst } from '../components/ui/LottieMicro';
import { ViewSkeleton } from '../components/ui/Skeleton';
import { useModalLayer } from '../components/ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_DRAWER_TRANSITION } from '../components/ui/motion';
import {
  WorkflowFlowMap,
  type DeliveryCategory,
} from '../components/visuals/WorkflowFlowMap';
import { RemoteGitHubReposSection } from '../components/RemoteGitHubReposSection';
import { useI18n } from '../i18n';
import { formatSyncAgo } from '../lib/uiPrefs';
import { createSeqGuard, getSwr, setSwr } from '../lib/uxRuntime';
import type {
  GlobalAchievementItemDto,
  GlobalAnalyticsDto,
  GlobalShippedPulseDto,
  ProjectDto,
  ProjectHoverTagDto,
  ProjectStatus,
} from '../types/api';
import {
  buildProjectDisambiguationMap,
  sortProjects,
  sumRecent14dChats,
} from '../utils/projects';
import './OverviewView.css';

export interface OverviewViewProps {
  projects: ProjectDto[];
  loading: boolean;
  refreshing: boolean;
  lastUpdatedAt: number | null;
  onRefresh: (opts?: { force?: boolean }) => Promise<void> | void;
  onProjectsMutated: (nextProjects: ProjectDto[]) => void;
  onOpenIdeas: (projectId?: string) => void;
  onOpenDiscovery: () => void;
  onOpenConnections: () => void;
  selectedProjectId?: string | null;
  onClearSelectedProject?: () => void;
}

const SWR_ANALYTICS_KEY = 'overview:analytics';
const SWR_PULSE_KEY = 'overview:shipped-pulse';

const QUICK_STATUS_OPTIONS: ProjectStatus[] = ['incubating', 'in_progress', 'completed'];

export function OverviewView({
  projects,
  loading,
  refreshing,
  lastUpdatedAt,
  onRefresh,
  onProjectsMutated,
  onOpenIdeas,
  onOpenDiscovery,
  onOpenConnections,
  selectedProjectId,
  onClearSelectedProject,
}: OverviewViewProps) {
  const { tx, lang, statusLabel } = useI18n();
  const [analytics, setAnalytics] = useState<GlobalAnalyticsDto | null>(
    () => getSwr<GlobalAnalyticsDto>(SWR_ANALYTICS_KEY)?.data ?? null,
  );
  const [shippedPulse, setShippedPulse] = useState<GlobalShippedPulseDto | null>(
    () => getSwr<GlobalShippedPulseDto>(SWR_PULSE_KEY)?.data ?? null,
  );
  const [projectTags, setProjectTags] = useState<Record<string, ProjectHoverTagDto>>({});
  const [localRefreshing, setLocalRefreshing] = useState(false);
  const [refreshPulseKey, setRefreshPulseKey] = useState(0);
  const [refreshBurstKey, setRefreshBurstKey] = useState(0);

  const [inspectedProjectId, setInspectedProjectId] = useState<string | null>(
    selectedProjectId ?? null,
  );
  const [inspectedDelivery, setInspectedDelivery] = useState<DeliveryCategory | null>(null);

  const hoverTagsLoadedRef = useRef(false);
  const seqGuardRef = useRef(createSeqGuard());

  // Sync externally focused project (e.g., from CommandPalette)
  useEffect(() => {
    if (selectedProjectId) {
      setInspectedDelivery(null);
      setInspectedProjectId(selectedProjectId);
    }
  }, [selectedProjectId]);

  const fetchOverviewExtras = useCallback(async (force = false) => {
    const seq = seqGuardRef.current.next();
    const [gAnalytics, pulse] = await Promise.all([
      hubApi.getGlobalAnalytics().catch(() => null),
      hubApi
        .getRecentAchievements({ days: 14, limit: 18, refresh: force })
        .catch(() => null),
    ]);
    if (!seqGuardRef.current.isLatest(seq)) return;
    if (gAnalytics) {
      setSwr(SWR_ANALYTICS_KEY, gAnalytics);
      setAnalytics(gAnalytics);
    }
    if (pulse) {
      setSwr(SWR_PULSE_KEY, pulse);
      setShippedPulse(pulse);
    }
  }, []);

  useEffect(() => {
    void fetchOverviewExtras(false);
  }, [fetchOverviewExtras, lastUpdatedAt]);

  const handleHoverProjectNode = useCallback(() => {
    if (hoverTagsLoadedRef.current) return;
    hoverTagsLoadedRef.current = true;
    void intelligenceApi
      .getProjectHoverTags()
      .then(setProjectTags)
      .catch(() => {
        hoverTagsLoadedRef.current = false;
      });
  }, []);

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
    for (const p of projects) {
      map[p.status] = (map[p.status] ?? 0) + 1;
    }
    return map;
  }, [projects]);

  const stalledList = useMemo(
    () => sortProjects(projects.filter((p) => p.stalled), 'smart'),
    [projects],
  );
  const stalledProjects = stalledList.length;
  const inboxIdeas = analytics?.inbox_ideas ?? 0;

  const has14dClientActivity = useMemo(
    () => (analytics?.client_activity_14d ?? []).some((row) => row.total > 0),
    [analytics?.client_activity_14d],
  );
  const activeClientRange: '14d' | 'all' = has14dClientActivity ? '14d' : 'all';
  const activeClientItems = useMemo(() => {
    if (activeClientRange === '14d' && analytics?.client_activity_14d) {
      return analytics.client_activity_14d;
    }
    return analytics?.client_activity ?? [];
  }, [activeClientRange, analytics?.client_activity, analytics?.client_activity_14d]);

  const { openPrItems, openPrCount, shippedItems } = useMemo(() => {
    if (!shippedPulse) {
      return {
        openPrItems: [] as GlobalAchievementItemDto[],
        openPrCount: 0,
        shippedItems: [] as GlobalAchievementItemDto[],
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
    for (const row of shippedPulse.open_prs ?? []) pushOpen(row);
    for (const row of shippedPulse.recent_achievements) {
      if (row.item.kind === 'pr_open') pushOpen(row);
    }
    opens.sort((a, b) => b.item.timestamp.localeCompare(a.item.timestamp));

    const shipped: GlobalAchievementItemDto[] = [];
    for (const row of shippedPulse.recent_achievements) {
      const key = `${row.project_id}:${row.item.id}`;
      if (seen.has(key)) continue;
      seen.add(key);
      shipped.push(row);
    }
    return {
      openPrItems: opens,
      openPrCount: Math.max(shippedPulse.stats.open_prs_count ?? 0, opens.length),
      shippedItems: shipped,
    };
  }, [shippedPulse]);

  const inspectedProject = useMemo(
    () => (inspectedProjectId ? projects.find((p) => p.id === inspectedProjectId) ?? null : null),
    [inspectedProjectId, projects],
  );

  const closeInspector = useCallback(() => {
    setInspectedProjectId(null);
    setInspectedDelivery(null);
    onClearSelectedProject?.();
  }, [onClearSelectedProject]);

  const handleSelectProject = useCallback((project: ProjectDto) => {
    setInspectedDelivery(null);
    setInspectedProjectId(project.id);
  }, []);

  const handleSelectDelivery = useCallback(
    (category: DeliveryCategory) => {
      setInspectedProjectId(null);
      onClearSelectedProject?.();
      setInspectedDelivery(category);
    },
    [onClearSelectedProject],
  );

  const handleManualRefresh = async () => {
    if (localRefreshing) return;
    setLocalRefreshing(true);
    try {
      await Promise.all([
        hubApi.triggerAutoSync().catch(() => null),
        onRefresh({ force: true }),
        fetchOverviewExtras(true),
      ]);
      setRefreshPulseKey((prev) => prev + 1);
      setRefreshBurstKey((prev) => prev + 1);
      toast.success(tx('总览数据已刷新', 'Overview refreshed'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('刷新失败', 'Refresh failed'));
    } finally {
      setLocalRefreshing(false);
    }
  };

  const handleStatusChange = useCallback(
    async (project: ProjectDto, nextStatus: ProjectStatus) => {
      if (project.status === nextStatus) return;
      const prevStatus = project.status;
      const optimistic = projects.map((item) =>
        item.id === project.id ? { ...item, status: nextStatus } : item,
      );
      onProjectsMutated(optimistic);

      try {
        await hubApi.updateProject(project.id, { status: nextStatus });
        toast.success(
          tx(
            `已更新为「${statusLabel(nextStatus)}」`,
            `Updated to ${statusLabel(nextStatus)}`,
          ),
          {
            duration: 5000,
            action: {
              label: tx('撤销', 'Undo'),
              onClick: () => {
                const reverted = optimistic.map((item) =>
                  item.id === project.id ? { ...item, status: prevStatus } : item,
                );
                onProjectsMutated(reverted);
                void hubApi
                  .updateProject(project.id, { status: prevStatus })
                  .catch(() => {
                    void onRefresh({ force: true });
                  });
              },
            },
          },
        );
      } catch (err) {
        onProjectsMutated(projects);
        toast.error(
          err instanceof Error ? err.message : tx('状态更新失败', 'Failed to update status'),
        );
      }
    },
    [onProjectsMutated, onRefresh, projects, statusLabel, tx],
  );

  const handleOpenFolder = useCallback(
    async (project: ProjectDto) => {
      try {
        const res = await hubApi.openProjectDir(project.id);
        if (res?.opened) {
          toast.success(tx('已打开项目目录', 'Opened project folder'));
          return;
        }
      } catch {
        // Fall through to copy path fallback in browser mode
      }
      const pathText = project.local_path?.trim();
      if (pathText) {
        await navigator.clipboard?.writeText(pathText).catch(() => undefined);
        toast.info(tx('已复制目录路径', 'Copied folder path'));
      } else {
        toast.error(tx('该项目未记录本地路径', 'No local path recorded'));
      }
    },
    [tx],
  );

  const handleCopyCapsule = useCallback(
    async (project: ProjectDto) => {
      try {
        const res = await hubApi.getProjectCapsule(project.id);
        await navigator.clipboard?.writeText(res.capsule_text).catch(() => undefined);
        toast.success(
          tx(`已复制交接胶囊（${res.line_count} 行）`, `Copied handoff (${res.line_count} lines)`),
        );
      } catch (err) {
        toast.error(
          err instanceof Error ? err.message : tx('复制交接胶囊失败', 'Failed to copy handoff'),
        );
      }
    },
    [tx],
  );

  const handleDeleteProject = useCallback(
    async (project: ProjectDto) => {
      try {
        await hubApi.deleteProject(project.id);
        onProjectsMutated(projects.filter((item) => item.id !== project.id));
        closeInspector();
        toast.success(
          tx(
            `已移除项目追踪「${project.name}」（未删除本地或 GitHub 文件）`,
            `Untracked "${project.name}" (local and GitHub files untouched)`,
          ),
        );
      } catch (err) {
        toast.error(
          err instanceof Error ? err.message : tx('移除项目追踪失败', 'Failed to untrack project'),
        );
      }
    },
    [closeInspector, onProjectsMutated, projects, tx],
  );

  const handleRemoteProjectImported = useCallback(
    async (imported: ProjectDto[]) => {
      if (imported.length > 0) {
        const seenIds = new Set(projects.map((p) => p.id));
        const merged = [...projects];
        for (const item of imported) {
          if (!seenIds.has(item.id)) {
            merged.push(item);
            seenIds.add(item.id);
          }
        }
        onProjectsMutated(merged);
      }
      await Promise.all([
        Promise.resolve(onRefresh({ force: true })).catch(() => null),
        fetchOverviewExtras(true).catch(() => null),
      ]);
    },
    [fetchOverviewExtras, onProjectsMutated, onRefresh, projects],
  );

  if (loading && projects.length === 0) {
    return (
      <ViewSkeleton
        variant="overview"
        label={tx('正在加载工作台总览…', 'Loading Overview...')}
      />
    );
  }

  const syncTimestamp = lastUpdatedAt ?? shippedPulse?.generated_at ?? null;
  const syncLabel = formatSyncAgo(syncTimestamp, lang);

  return (
    <div className="wf-overview">
      <header className="wf-overview__header">
        <div className="wf-overview__title-group">
          <h1>{tx('总览', 'Overview')}</h1>
          {refreshing && (
            <span
              data-testid="overview-syncing-badge"
              className="wf-overview__syncing"
              role="status"
            >
              {tx('正在同步', 'Syncing')}
            </span>
          )}
        </div>
        <div className="wf-overview__header-actions">
          <span className="wf-overview__sync" role="status">
            <Clock size={15} />
            <span>{syncLabel}</span>
            {refreshBurstKey > 0 && <LottieSuccessBurst playKey={refreshBurstKey} size={18} />}
          </span>
          <Button
            data-testid="overview-refresh-btn"
            variant="secondary"
            size="sm"
            loading={localRefreshing}
            leadingIcon={<RefreshCw size={15} />}
            onClick={() => void handleManualRefresh()}
          >
            {tx('刷新', 'Refresh')}
          </Button>
        </div>
      </header>

      {projects.length === 0 ? (
        <section data-testid="overview-empty-state" className="wf-overview__onboard">
          <span className="wf-overview__onboard-icon" aria-hidden="true">
            <FolderOpen size={28} />
          </span>
          <div className="wf-overview__onboard-copy">
            <h2>{tx('把本地项目接入协作总览图', 'Connect your workspace')}</h2>
            <p>
              {tx(
                '扫描本机 AI 编程客户端中的项目，或先连接 GitHub 仓库。',
                'Discover local projects from your AI coding clients or connect GitHub.',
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
              leadingIcon={<Radar size={16} />}
              onClick={onOpenDiscovery}
            >
              {tx('发现本地项目', 'Discover projects')}
            </Button>
            <Button
              variant="secondary"
              data-testid="overview-empty-github-btn"
              leadingIcon={<GitBranch size={16} />}
              onClick={onOpenConnections}
            >
              {tx('连接 GitHub', 'Connect GitHub')}
            </Button>
          </div>
        </section>
      ) : (
        <WorkflowFlowMap
          projects={projects}
          disambiguationMap={disambiguationMap}
          projectTags={projectTags}
          statusCounts={statusCounts}
          inboxIdeas={inboxIdeas}
          stalledProjects={stalledProjects}
          stalledList={stalledList}
          clientItems={activeClientItems}
          dynamicClientItems={analytics?.dynamic_client_activity_14d}
          clientRange={activeClientRange}
          shippedPulse={shippedPulse}
          openPrItems={openPrItems}
          openPrCount={openPrCount}
          refreshPulseKey={refreshPulseKey}
          selectedProjectId={inspectedProject?.id ?? null}
          selectedDelivery={inspectedDelivery}
          onSelectProject={handleSelectProject}
          onSelectDelivery={handleSelectDelivery}
          onHoverProjectNode={handleHoverProjectNode}
          onOpenIdeas={() => onOpenIdeas()}
          onOpenDiscovery={onOpenDiscovery}
        />
      )}

      <RemoteGitHubReposSection
        projects={projects}
        forceRefreshKey={refreshPulseKey}
        onProjectImported={handleRemoteProjectImported}
      />

      <AnimatePresence>
        {(inspectedProject || inspectedDelivery) && (
          <QuickInspectorDrawer
            key={inspectedProject ? `proj:${inspectedProject.id}` : `del:${inspectedDelivery}`}
            project={inspectedProject}
            deliveryCategory={inspectedDelivery}
            projects={projects}
            shippedPulse={shippedPulse}
            openPrItems={openPrItems}
            shippedItems={shippedItems}
            stalledList={stalledList}
            onClose={closeInspector}
            onSelectProject={handleSelectProject}
            onStatusChange={handleStatusChange}
            onOpenFolder={handleOpenFolder}
            onCopyCapsule={handleCopyCapsule}
            onOpenIdeas={onOpenIdeas}
            onDeleteProject={handleDeleteProject}
          />
        )}
      </AnimatePresence>
    </div>
  );
}

interface QuickInspectorDrawerProps {
  project: ProjectDto | null;
  deliveryCategory: DeliveryCategory | null;
  projects: ProjectDto[];
  shippedPulse: GlobalShippedPulseDto | null;
  openPrItems: GlobalAchievementItemDto[];
  shippedItems: GlobalAchievementItemDto[];
  stalledList: ProjectDto[];
  onClose: () => void;
  onSelectProject: (project: ProjectDto) => void;
  onStatusChange: (project: ProjectDto, nextStatus: ProjectStatus) => Promise<void>;
  onOpenFolder: (project: ProjectDto) => Promise<void>;
  onCopyCapsule: (project: ProjectDto) => Promise<void>;
  onOpenIdeas: (projectId?: string) => void;
  onDeleteProject: (project: ProjectDto) => Promise<void>;
}

function QuickInspectorDrawer({
  project,
  deliveryCategory,
  projects,
  shippedPulse,
  openPrItems,
  shippedItems,
  stalledList,
  onClose,
  onSelectProject,
  onStatusChange,
  onOpenFolder,
  onCopyCapsule,
  onOpenIdeas,
  onDeleteProject,
}: QuickInspectorDrawerProps) {
  const { tx, statusLabel } = useI18n();
  const reduceMotion = useReducedMotion();
  const drawerRef = useRef<HTMLDivElement>(null);
  const [confirmUntrack, setConfirmUntrack] = useState(false);
  const [deletingProject, setDeletingProject] = useState(false);

  useEffect(() => {
    setConfirmUntrack(false);
    setDeletingProject(false);
  }, [project?.id]);

  useModalLayer('overview-quick-inspector', onClose, {
    dialogRef: drawerRef,
  });

  const projectOpenPrs = useMemo(
    () => (project ? openPrItems.filter((item) => item.project_id === project.id) : []),
    [openPrItems, project],
  );
  const projectSummary = project ? shippedPulse?.project_summaries?.[project.id] : undefined;
  const projectOpenIssues = projectSummary?.open_issues_count ?? 0;
  const projectStars = Math.max(0, projectSummary?.github_stars ?? 0);
  const projectStarTier = projectStars >= 50 ? 3 : projectStars >= 5 ? 2 : projectStars >= 1 ? 1 : 0;
  const isRemoteOnly = Boolean(project && !project.local_path?.trim());
  const chats14d = project ? sumRecent14dChats(project) : 0;
  const githubRepoUrl = project?.github_repo
    ? project.github_repo.startsWith('http')
      ? project.github_repo
      : `https://github.com/${project.github_repo}`
    : null;
  const attentionList = useMemo(() => {
    const seen = new Set<string>();
    const items: ProjectDto[] = [];
    for (const p of stalledList) {
      seen.add(p.id);
      items.push(p);
    }
    for (const p of projects) {
      if (seen.has(p.id)) continue;
      const issues = shippedPulse?.project_summaries?.[p.id]?.open_issues_count ?? 0;
      const isIdleRed = p.status === 'in_progress' && (p.stale_days ?? 0) >= 10;
      if (issues > 0 || isIdleRed) {
        seen.add(p.id);
        items.push(p);
      }
    }
    return items;
  }, [projects, shippedPulse?.project_summaries, stalledList]);

  const deliveryTitle =
    deliveryCategory === 'open_pr'
      ? tx('待合并 PR', 'Open PRs')
      : deliveryCategory === 'shipped'
        ? tx('14 天交付', '14d Shipped')
        : tx('停滞预警', 'Stalled Alert');

  return (
    <motion.div
      initial={reduceMotion ? false : { opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="wf-inspector-backdrop"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.aside
        ref={drawerRef}
        data-testid="overview-quick-inspector"
        role="dialog"
        aria-modal="true"
        aria-label={project ? project.name : deliveryTitle}
        tabIndex={-1}
        initial={reduceMotion ? false : { opacity: 0, x: 24 }}
        animate={{ opacity: 1, x: 0, transition: SPRING_DRAWER_TRANSITION }}
        exit={
          reduceMotion
            ? { opacity: 0, transition: FAST_EXIT_TRANSITION }
            : { opacity: 0, x: 18, transition: FAST_EXIT_TRANSITION }
        }
        className="wf-inspector"
      >
        <div className="wf-inspector__header">
          <div className="min-w-0 flex-1">
            {project ? (
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="truncate text-[16px] font-semibold text-[#0F172A]">
                  {project.name}
                </h2>
                <ProjectStatusBadge status={project.status} />
                {isRemoteOnly && (
                  <span className="rounded-full border border-[#CBD5E1] bg-[#F8FAFC] px-2 py-0.5 text-[11px] font-medium text-[#475569]">
                    {tx('仅远程追踪', 'Remote only')}
                  </span>
                )}
                {projectStarTier > 0 && (
                  <span className={`wf-star-badge wf-star-badge--tier${projectStarTier}`}>
                    <Star className="h-2.5 w-2.5 fill-current shrink-0" />
                    <span>{projectStars}</span>
                  </span>
                )}
                {project.stalled && <StalledBadge staleDays={project.stale_days} />}
              </div>
            ) : (
              <h2 className="flex items-center gap-2 text-[16px] font-semibold text-[#0F172A]">
                {deliveryCategory === 'open_pr' ? (
                  <GitPullRequest className="h-4 w-4 text-[#059669]" />
                ) : deliveryCategory === 'shipped' ? (
                  <Sparkles className="h-4 w-4 text-[#2563EB]" />
                ) : (
                  <AlertTriangle className="h-4 w-4 text-[#E11D48]" />
                )}
                <span>{deliveryTitle}</span>
              </h2>
            )}
            {project?.local_path ? (
              <p className="mt-1 truncate font-mono text-[11.5px] text-[#64748B]" title={project.local_path}>
                {project.local_path}
              </p>
            ) : project?.github_repo ? (
              <p className="mt-1 truncate font-mono text-[11.5px] text-[#64748B]" title={project.github_repo}>
                github.com/{project.github_repo}
              </p>
            ) : null}
          </div>
          <IconButton
            onClick={onClose}
            label={tx('关闭', 'Close')}
            icon={<X />}
          />
        </div>

        <div className="wf-inspector__body">
          {project ? (
            <>
              {/* Status pills with optimistic update + 5s Undo */}
              <section className="wf-inspector__section">
                <h3>{tx('项目状态', 'Status')}</h3>
                <div className="wf-inspector__pills" role="group" aria-label={tx('切换状态', 'Change status')}>
                  {QUICK_STATUS_OPTIONS.map((st) => (
                    <button
                      key={st}
                      type="button"
                      data-testid={`inspector-status-${st}`}
                      aria-pressed={project.status === st}
                      onClick={() => void onStatusChange(project, st)}
                      className="wf-inspector__pill"
                    >
                      {statusLabel(st)}
                    </button>
                  ))}
                </div>
              </section>

              {/* Quick actions */}
              <section className="wf-inspector__section">
                <h3>{tx('快捷操作', 'Quick Actions')}</h3>
                <div className="flex flex-wrap gap-2">
                  <Button
                    variant="secondary"
                    size="sm"
                    data-testid="inspector-open-folder"
                    disabled={isRemoteOnly}
                    title={
                      isRemoteOnly
                        ? tx('该项目为远程追踪，尚未克隆到本地', 'Remote-only project (not cloned locally)')
                        : undefined
                    }
                    leadingIcon={<FolderOpen size={15} />}
                    onClick={() => void onOpenFolder(project)}
                  >
                    {tx('打开目录', 'Open folder')}
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    data-testid="inspector-copy-capsule"
                    leadingIcon={<Copy size={15} />}
                    onClick={() => void onCopyCapsule(project)}
                  >
                    {tx('复制交接胶囊', 'Copy handoff')}
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    data-testid="inspector-view-ideas"
                    leadingIcon={<Lightbulb size={15} />}
                    onClick={() => {
                      onClose();
                      onOpenIdeas(project.id);
                    }}
                  >
                    {tx('查看灵感', 'View ideas')}
                  </Button>
                  {githubRepoUrl && (
                    <Button
                      variant="subtle"
                      size="sm"
                      data-testid="inspector-github-repo"
                      leadingIcon={<ExternalLink size={15} />}
                      onClick={() => void openExternalUrl(githubRepoUrl)}
                    >
                      {tx('打开仓库', 'Open repo')}
                    </Button>
                  )}
                  {githubRepoUrl && projectOpenIssues > 0 && (
                    <Button
                      variant="subtle"
                      size="sm"
                      data-testid="inspector-github-issues"
                      leadingIcon={<AlertTriangle size={15} />}
                      onClick={() => void openExternalUrl(`${githubRepoUrl}/issues`)}
                    >
                      {tx('查看 Issues', 'Open issues')}
                    </Button>
                  )}
                </div>
              </section>

              {/* 14d Activity Summary */}
              <section className="wf-inspector__section">
                <h3>{tx('近 14 天活跃与健康', '14d Activity & Health')}</h3>
                <div className="wf-inspector__stats">
                  <div className="wf-inspector__stat">
                    <span>{tx('14天对话', '14d chats')}</span>
                    <strong>{chats14d}</strong>
                  </div>
                  <div className="wf-inspector__stat">
                    <span>{tx('待合并 PR', 'Open PRs')}</span>
                    <strong>{projectOpenPrs.length}</strong>
                  </div>
                  <div className="wf-inspector__stat">
                    <span>{tx('未关闭 Issue', 'Open Issues')}</span>
                    <strong>{projectOpenIssues}</strong>
                  </div>
                </div>
                {projectSummary?.git?.branch && (
                  <p className="mt-2 inline-flex items-center gap-1.5 font-mono text-[12px] text-[#475569]">
                    <GitBranch className="h-3.5 w-3.5 text-[#64748B]" />
                    <span>{projectSummary.git.branch}</span>
                  </p>
                )}
                {(project.next_action || project.latest_handoff_summary) && (
                  <p className="mt-2 rounded-xl border border-[#E5E9F0] bg-[#F8FAFC] p-3 text-[13px] text-[#334155]">
                    {project.next_action || project.latest_handoff_summary}
                  </p>
                )}
              </section>

              {/* Open PRs for this project */}
              {projectOpenPrs.length > 0 && (
                <section className="wf-inspector__section">
                  <h3>{tx('待合并 PR', 'Open Pull Requests')}</h3>
                  <ul className="wf-inspector__list">
                    {projectOpenPrs.map((row) => (
                      <li key={`${row.project_id}:${row.item.id}`} className="wf-inspector__list-item">
                        <div className="min-w-0 flex-1">
                          <span className="block truncate text-[13px] font-semibold text-[#0F172A]">
                            {row.item.title}
                          </span>
                          <span className="text-[11.5px] text-[#64748B] tabular-nums">
                            {formatAchievementRefBadge(row.item)} · {formatAchievementShortDate(row.item.timestamp)}
                          </span>
                        </div>
                        {row.item.url && (
                          <Button
                            variant="subtle"
                            size="xs"
                            leadingIcon={<ExternalLink size={13} />}
                            onClick={() => void openExternalUrl(row.item.url!)}
                          >
                            {tx('查看', 'Open')}
                          </Button>
                        )}
                      </li>
                    ))}
                  </ul>
                </section>
              )}

              {/* Untrack / remove from Work Flow (never deletes disk or GitHub repo) */}
              <section className="wf-inspector__section border-t border-[#E5E9F0] pt-3">
                {!confirmUntrack ? (
                  <Button
                    variant="ghost"
                    size="xs"
                    data-testid="inspector-untrack-btn"
                    leadingIcon={<Trash2 size={13} />}
                    className="text-[#BE123C]"
                    onClick={() => setConfirmUntrack(true)}
                  >
                    {tx('取消追踪此项目', 'Untrack project')}
                  </Button>
                ) : (
                  <div className="rounded-xl border border-[#FECDD3] bg-[#FFF1F2] p-3 space-y-2">
                    <p className="text-[12px] text-[#9F1239]">
                      {tx(
                        `确认从 Work Flow 移除「${project.name}」的追踪记录吗？不会删除本地代码或 GitHub 仓库。`,
                        `Remove "${project.name}" from Work Flow? Local files and GitHub repositories are never deleted.`,
                      )}
                    </p>
                    <div className="flex items-center gap-2">
                      <Button
                        variant="danger"
                        size="xs"
                        data-testid="inspector-untrack-confirm-btn"
                        loading={deletingProject}
                        onClick={() => {
                          setDeletingProject(true);
                          void onDeleteProject(project).finally(() => setDeletingProject(false));
                        }}
                      >
                        {tx('确认移除', 'Confirm remove')}
                      </Button>
                      <Button
                        variant="secondary"
                        size="xs"
                        disabled={deletingProject}
                        onClick={() => setConfirmUntrack(false)}
                      >
                        {tx('取消', 'Cancel')}
                      </Button>
                    </div>
                  </div>
                )}
              </section>
            </>
          ) : deliveryCategory === 'open_pr' ? (
            <section className="wf-inspector__section">
              {openPrItems.length === 0 ? (
                <p className="text-[13px] text-[#64748B]">
                  {tx('当前没有待合并 PR。', 'No open pull requests right now.')}
                </p>
              ) : (
                <ul className="wf-inspector__list">
                  {openPrItems.map((row) => {
                    const matched = projects.find((p) => p.id === row.project_id);
                    return (
                      <li key={`${row.project_id}:${row.item.id}`} className="wf-inspector__list-item">
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <AchievementBadge kind={row.item.kind} scope={row.item.scope} />
                            <span className="rounded-lg border border-[#E5E9F0] bg-[#FAFBFD] px-1.5 py-0.5 text-[11px] font-medium text-[#475569]">
                              {row.project_name}
                            </span>
                          </div>
                          <p className="truncate text-[13px] font-semibold text-[#0F172A]">
                            {row.item.title}
                          </p>
                        </div>
                        <div className="flex items-center gap-1.5 shrink-0">
                          {row.item.url && (
                            <Button
                              variant="subtle"
                              size="xs"
                              leadingIcon={<ExternalLink size={13} />}
                              onClick={() => void openExternalUrl(row.item.url!)}
                            >
                              {tx('PR', 'PR')}
                            </Button>
                          )}
                          {matched && (
                            <Button
                              variant="secondary"
                              size="xs"
                              onClick={() => onSelectProject(matched)}
                            >
                              {tx('详情', 'Inspect')}
                            </Button>
                          )}
                        </div>
                      </li>
                    );
                  })}
                </ul>
              )}
            </section>
          ) : deliveryCategory === 'shipped' ? (
            <section className="wf-inspector__section">
              {shippedItems.length === 0 ? (
                <p className="text-[13px] text-[#64748B]">
                  {tx('近 14 天暂无交付记录。', 'No deliveries recorded in the last 14 days.')}
                </p>
              ) : (
                <ul className="wf-inspector__list">
                  {shippedItems.map((row) => {
                    const matched = projects.find((p) => p.id === row.project_id);
                    const dateLabel = formatAchievementShortDate(row.item.timestamp);
                    return (
                      <li key={`${row.project_id}:${row.item.id}`} className="wf-inspector__list-item">
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <AchievementBadge kind={row.item.kind} scope={row.item.scope} />
                            <span className="rounded-lg border border-[#E5E9F0] bg-[#FAFBFD] px-1.5 py-0.5 text-[11px] font-medium text-[#475569]">
                              {row.project_name}
                            </span>
                            {dateLabel && (
                              <span className="text-[11px] text-[#64748B] tabular-nums">{dateLabel}</span>
                            )}
                          </div>
                          <p className="truncate text-[13px] font-semibold text-[#0F172A]">
                            {row.item.title}
                          </p>
                        </div>
                        <div className="flex items-center gap-1.5 shrink-0">
                          {row.item.url && (
                            <Button
                              variant="subtle"
                              size="xs"
                              leadingIcon={<ExternalLink size={13} />}
                              onClick={() => void openExternalUrl(row.item.url!)}
                            >
                              {tx('链接', 'Link')}
                            </Button>
                          )}
                          {matched && (
                            <Button
                              variant="secondary"
                              size="xs"
                              onClick={() => onSelectProject(matched)}
                            >
                              {tx('详情', 'Inspect')}
                            </Button>
                          )}
                        </div>
                      </li>
                    );
                  })}
                </ul>
              )}
            </section>
          ) : (
            <section className="wf-inspector__section">
              {attentionList.length === 0 ? (
                <div className="space-y-3">
                  <p className="text-[13px] text-[#475569]">
                    {tx('当前没有停滞或未关闭 Issue 项目，所有项目推进顺畅。', 'No stalled or open-issue projects right now.')}
                  </p>
                  <Button
                    variant="secondary"
                    size="sm"
                    leadingIcon={<Lightbulb size={15} />}
                    onClick={() => {
                      onClose();
                      onOpenIdeas();
                    }}
                  >
                    {tx('查看灵感', 'View ideas')}
                  </Button>
                </div>
              ) : (
                <ul className="wf-inspector__list">
                  {attentionList.map((p) => {
                    const issues = shippedPulse?.project_summaries?.[p.id]?.open_issues_count ?? 0;
                    return (
                      <li key={p.id} className="wf-inspector__list-item">
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="truncate text-[13.5px] font-semibold text-[#0F172A]">
                              {p.name}
                            </span>
                            {issues > 0 && (
                              <span className="inline-flex items-center rounded-lg border border-[#FECDD3] bg-[#FFF1F2] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#BE123C] tabular-nums">
                                Issue {issues}
                              </span>
                            )}
                            {(p.status === 'in_progress' && (p.stalled || (p.stale_days ?? 0) >= 10)) && (
                              <StalledBadge staleDays={p.stale_days} />
                            )}
                          </div>
                          {p.next_action && (
                            <p className="truncate text-[12px] text-[#64748B]">{p.next_action}</p>
                          )}
                        </div>
                        <Button
                          variant="secondary"
                          size="xs"
                          onClick={() => onSelectProject(p)}
                        >
                          {tx('详情', 'Inspect')}
                        </Button>
                      </li>
                    );
                  })}
                </ul>
              )}
            </section>
          )}
        </div>
      </motion.aside>
    </motion.div>
  );
}
