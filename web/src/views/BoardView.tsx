import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import {
  Archive,
  ArrowUpDown,
  Bot,
  Check,
  CheckCircle2,
  CheckSquare,
  ChevronLeft,
  ChevronRight,
  Copy,
  ExternalLink,
  Flag,
  FolderOpen,
  GitBranch,
  GitPullRequest,
  Info,
  Lightbulb,
  Link2,
  Maximize2,
  Minimize2,
  PanelRightClose,
  Plus,
  Radar,
  RefreshCw,
  Search,
  Send,
  Star,
  Tag,
  Trash2,
  X,
} from 'lucide-react';
import { motion } from 'motion/react';
import { hubApi, openExternalUrl } from '../api/client';
import { intelligenceApi } from '../api/intelligence';
import {
  AchievementBadge,
  achievementKindMeta,
  formatAchievementRefBadge,
  formatAchievementShortDate,
} from '../components/AchievementVisuals';
import { ProjectActivityChart, ProjectChatLineChart } from '../components/Charts';
import { ProjectPortrait } from '../components/ProjectPortrait';
import { ProjectShowcaseCard } from '../components/ProjectShowcaseCard';
import {
  ClientSourceBadge,
  PROJECT_STATUS_THEMES,
  StalledBadge,
  StatusAnimatedIcon,
} from '../components/StatusBadge';
import { Button, MorphButton, OdometerNumber, StretchToggle } from '../components/ui/Button';
import { LottieEmptyOrbit } from '../components/ui/LottieMicro';
import { Skeleton, SkeletonCard } from '../components/ui/Skeleton';
import {
  SPRING_CARD_LAYOUT,
  SPRING_DRAWER_TRANSITION,
  SPRING_PILL_TRANSITION,
} from '../components/ui/motion';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import type {
  AchievementKind,
  ClientSource,
  GitHubPrDetailDto,
  GitHubRepoItemDto,
  GitWorktreeItemDto,
  IdeaDto,
  ProjectAnalyticsDto,
  ProjectDto,
  ProjectMilestoneDto,
  ProjectProgressDetailDto,
  ProjectProgressSummaryDto,
  ProjectStatus,
} from '../types/api';
import {
  buildProjectDisambiguationMap,
  filterPrimaryProjectSources,
  sortProjects,
  type ProjectSortMode,
} from '../utils/projects';

const STATUS_KEYS: ProjectStatus[] = [
  'in_progress',
  'incubating',
  'completed',
  'paused',
  'archived',
];

const BOARD_FILTER_KEYS: ('all' | ProjectStatus)[] = ['all', ...STATUS_KEYS];

interface BoardViewProps {
  projects: ProjectDto[];
  ideas: IdeaDto[];
  progressSummaries?: Record<string, ProjectProgressSummaryDto>;
  selectedProject: ProjectDto | null;
  onSelectProject: (project: ProjectDto | null) => void;
  onRefresh: () => void;
  onOpenDiscovery: () => void;
  onDiagnoseProject?: (project: ProjectDto) => void;
  onOpenPipeline?: (project: ProjectDto) => void;
  onNotice: (msg: string) => void;
}

export function BoardView({
  projects,
  ideas,
  progressSummaries,
  selectedProject,
  onSelectProject,
  onRefresh,
  onOpenDiscovery,
  onDiagnoseProject,
  onOpenPipeline,
  onNotice,
}: BoardViewProps) {
  const { tx, statusLabel } = useI18n();
  const [statusFilter, setStatusFilter] = useState<'all' | ProjectStatus>('all');
  const [sortMode, setSortMode] = useState<ProjectSortMode>('smart');
  const [stalledOnly, setStalledOnly] = useState(false);
  const [search, setSearch] = useState('');
  const [showCreate, setShowCreate] = useState(false);

  // Batch organize / cleanup mode
  const [batchMode, setBatchMode] = useState(false);
  const [batchIds, setBatchIds] = useState<Set<string>>(new Set());
  const [batchBusy, setBatchBusy] = useState(false);

  // Split-pane & full-page detail mode controls
  const [drawerCollapsed, setDrawerCollapsed] = useState(false);
  const [fullPageDetail, setFullPageDetail] = useState(false);

  // Create project form
  const [newName, setNewName] = useState('');
  const [newPath, setNewPath] = useState('');
  const [newNext, setNewNext] = useState('');
  const [newDesc, setNewDesc] = useState('');
  const [newStatus, setNewStatus] = useState<ProjectStatus>('in_progress');
  const [creating, setCreating] = useState(false);

  // Detail panel interactive state
  const [nextActionDraft, setNextActionDraft] = useState('');
  const [nextActionDirty, setNextActionDirty] = useState(false);
  const [detailBurst, setDetailBurst] = useState(false);

  const newNameInputRef = useRef<HTMLInputElement>(null);
  const milestoneInputRef = useRef<HTMLInputElement>(null);
  const quickIdeaInputRef = useRef<HTMLInputElement>(null);
  const handoffInputRef = useRef<HTMLInputElement>(null);
  const { triggerError, clearError, clearAll, fieldClass } = useFieldShake<
    'newName' | 'milestone' | 'quickIdea' | 'handoff'
  >();

  // Loaded per-project detail data
  const [detailAnalytics, setDetailAnalytics] =
    useState<ProjectAnalyticsDto | null>(null);
  const [detailProgress, setDetailProgress] =
    useState<ProjectProgressDetailDto | null>(null);
  const [worktrees, setWorktrees] = useState<GitWorktreeItemDto[]>([]);
  const [progressLoading, setProgressLoading] = useState(false);
  const [milestoneTitleDraft, setMilestoneTitleDraft] = useState('');
  const [savingMilestone, setSavingMilestone] = useState(false);
  const [achievementFilter, setAchievementFilter] = useState<'all' | AchievementKind>('all');
  const [breakdownOpen, setBreakdownOpen] = useState(false);
  const [ghPickerOpen, setGhPickerOpen] = useState(false);
  const [ghRepos, setGhRepos] = useState<GitHubRepoItemDto[]>([]);
  const [ghReposLoading, setGhReposLoading] = useState(false);
  const [ghRepoSearch, setGhRepoSearch] = useState('');
  const [ghManualInput, setGhManualInput] = useState('');
  const [ghBindingBusy, setGhBindingBusy] = useState(false);
  const [ghSyncing, setGhSyncing] = useState(false);
  const [ghSubTab, setGhSubTab] = useState<'prs' | 'issues' | 'ci' | 'overview'>('prs');
  const [expandedPrNum, setExpandedPrNum] = useState<number | null>(null);
  const [prDetailCache, setPrDetailCache] = useState<Record<number, GitHubPrDetailDto>>({});
  const [loadingPrNum, setLoadingPrNum] = useState<number | null>(null);

  // Quick-add project idea inside detail panel
  const [quickIdeaTitle, setQuickIdeaTitle] = useState('');
  const [addingIdea, setAddingIdea] = useState(false);

  // Quick handoff note inside detail panel
  const [handoffNote, setHandoffNote] = useState('');
  const [handoffClient, setHandoffClient] = useState<ClientSource>('antigravity');
  const [savingHandoff, setSavingHandoff] = useState(false);

  // Sync next_action draft whenever selected project switches
  useEffect(() => {
    setNextActionDraft(selectedProject?.next_action ?? '');
    setNextActionDirty(false);
  }, [selectedProject?.id, selectedProject?.next_action]);

  useEffect(() => {
    clearAll();
  }, [selectedProject?.id, clearAll]);

  // Fetch project detail data when selectedProject changes (only 2 parallel requests)
  useEffect(() => {
    if (!selectedProject) {
      setDetailAnalytics(null);
      setDetailProgress(null);
      setWorktrees([]);
      setFullPageDetail(false);
      return;
    }

    let active = true;
    setAchievementFilter('all');
    setBreakdownOpen(false);
    setGhPickerOpen(false);
    setExpandedPrNum(null);
    setPrDetailCache({});
    setProgressLoading(true);

    Promise.all([
      hubApi.getProjectAnalytics(selectedProject.id),
      hubApi.getProjectProgress(selectedProject.id).catch(() => null),
      intelligenceApi.getProjectWorktrees(selectedProject.id).catch(() => []),
    ])
      .then(([analytics, progress, wts]) => {
        if (!active) return;
        setDetailAnalytics(analytics);
        setDetailProgress(progress);
        setWorktrees(wts);
      })
      .catch((err) => {
        if (!active) return;
        toast.error(
          err instanceof Error
            ? err.message
            : tx('加载项目详情失败', 'Failed to load project details'),
        );
      })
      .finally(() => {
        if (active) setProgressLoading(false);
      });

    return () => {
      active = false;
    };
  }, [selectedProject?.id, selectedProject?.updated_at, selectedProject?.local_path, tx]);

  const projectIdeas = useMemo(() => {
    if (!selectedProject) return [];
    return ideas.filter(
      (i) =>
        i.project_id === selectedProject.id ||
        i.incubated_project_id === selectedProject.id,
    );
  }, [ideas, selectedProject]);

  const handleSelectCard = (project: ProjectDto) => {
    onSelectProject(project);
    setDrawerCollapsed(false);
  };

  const handleCreateProject = async (e: FormEvent) => {
    e.preventDefault();
    if (creating) return;
    const trimmed = newName.trim();
    if (!trimmed) {
      const msg = tx('请输入项目名称', 'Project name is required');
      triggerError('newName', msg);
      toast.error(msg);
      newNameInputRef.current?.focus();
      return;
    }
    setCreating(true);
    clearError('newName');
    try {
      const created = await hubApi.createProject({
        name: trimmed,
        status: newStatus,
        local_path: newPath.trim() || undefined,
        next_action: newNext.trim() || undefined,
        description: newDesc.trim() || undefined,
      });
      setNewName('');
      setNewPath('');
      setNewNext('');
      setNewDesc('');
      setShowCreate(false);
      onNotice(tx(`已创建项目「${created.name}」`, `Created "${created.name}"`));
      onRefresh();
      onSelectProject(created);
      setDrawerCollapsed(false);
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('创建项目失败', 'Failed to create project');
      triggerError('newName', msg);
      toast.error(msg);
    } finally {
      setCreating(false);
    }
  };

  const handleStatusChange = async (project: ProjectDto, status: ProjectStatus) => {
    if (selectedProject?.id === project.id) {
      setDetailBurst(true);
      window.setTimeout(() => setDetailBurst(false), 450);
    }
    try {
      const updated = await hubApi.updateProject(project.id, { status });
      onNotice(tx(`「${project.name}」已设为${statusLabel(status)}`, `"${project.name}" -> ${statusLabel(status)}`));
      if (selectedProject?.id === project.id) {
        onSelectProject(updated);
      }
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('更新状态失败', 'Failed to update status'));
    }
  };

  const handleSaveNextAction = async (): Promise<boolean> => {
    if (!selectedProject) return false;
    try {
      const val = nextActionDraft.trim();
      const updated = await hubApi.updateProject(selectedProject.id, {
        next_action: val ? val : null,
      });
      onSelectProject(updated);
      setNextActionDirty(false);
      onNotice(tx('下一步行动已保存', 'Next action saved'));
      onRefresh();
      return true;
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('更新下一步失败', 'Failed to update next action'));
      return false;
    }
  };

  const handleQuickAddIdea = async (e: FormEvent) => {
    e.preventDefault();
    if (!selectedProject || addingIdea) return;
    const trimmed = quickIdeaTitle.trim();
    if (!trimmed) {
      const msg = tx('请输入灵感内容', 'Idea content is required');
      triggerError('quickIdea', msg);
      toast.error(msg);
      quickIdeaInputRef.current?.focus();
      return;
    }
    setAddingIdea(true);
    clearError('quickIdea');
    try {
      await hubApi.createIdea({
        content: trimmed,
        project_id: selectedProject.id,
        source: 'project_detail',
      });
      setQuickIdeaTitle('');
      onNotice(tx(`已为「${selectedProject.name}」记录灵感`, `Idea added to "${selectedProject.name}"`));
      onRefresh();
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('记录灵感失败', 'Failed to add idea');
      triggerError('quickIdea', msg);
      toast.error(msg);
    } finally {
      setAddingIdea(false);
    }
  };

  const handleToggleIdeaDone = async (idea: IdeaDto) => {
    try {
      const nextStatus = idea.status === 'archived' ? 'inbox' : 'archived';
      await hubApi.updateIdea(idea.id, { status: nextStatus });
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('更新灵感失败', 'Idea update failed'));
    }
  };

  const handleOpenDir = async (project: ProjectDto) => {
    try {
      const res = await hubApi.openProjectDir(project.id);
      onNotice(
        res.opened
          ? `${tx('已打开目录：', 'Opened: ')}${res.local_path}`
          : `${tx('目录已校验：', 'Verified: ')}${res.local_path}`,
      );
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('无法打开目录', 'Cannot open directory'));
    }
  };

  const reloadDetailProgress = async (projectId: string, refresh = false) => {
    setProgressLoading(true);
    try {
      const next = await hubApi.getProjectProgress(projectId, { refresh });
      setDetailProgress(next);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('加载进度失败', 'Failed to load progress'));
    } finally {
      setProgressLoading(false);
    }
  };

  const handleToggleGhPicker = async () => {
    const nextOpen = !ghPickerOpen;
    setGhPickerOpen(nextOpen);
    if (nextOpen && ghRepos.length === 0) {
      setGhReposLoading(true);
      try {
        const repos = await hubApi.listGitHubRepos(false);
        setGhRepos(repos);
      } catch {
        // user can still type owner/repo manually
      } finally {
        setGhReposLoading(false);
      }
    }
  };

  const handleBindGitHubRepo = async (repoFullName: string | null) => {
    if (!selectedProject) return;
    setGhBindingBusy(true);
    try {
      await hubApi.updateProject(selectedProject.id, { github_repo: repoFullName });
      if (repoFullName) {
        await hubApi.syncProjectGitHub(selectedProject.id).then(setDetailProgress).catch(() => reloadDetailProgress(selectedProject.id));
        onNotice(tx(`已关联 ${repoFullName}`, `Linked ${repoFullName}`));
      } else {
        await reloadDetailProgress(selectedProject.id);
        onNotice(tx('已解除 GitHub 关联', 'Unlinked repository'));
      }
      setGhPickerOpen(false);
      setGhManualInput('');
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('绑定仓库失败', 'Bind repository failed'));
    } finally {
      setGhBindingBusy(false);
    }
  };

  const handleSyncGitHubNow = async (projectId: string) => {
    setGhSyncing(true);
    try {
      const next = await hubApi.syncProjectGitHub(projectId);
      setDetailProgress(next);
      onNotice(tx('已同步 GitHub 数据', 'Synced GitHub'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('同步 GitHub 失败', 'GitHub sync failed'));
    } finally {
      setGhSyncing(false);
    }
  };

  const handleInspectPrDetail = async (repoFullName: string, prNumber: number) => {
    if (expandedPrNum === prNumber) {
      setExpandedPrNum(null);
      return;
    }
    setExpandedPrNum(prNumber);
    if (prDetailCache[prNumber]) return;
    setLoadingPrNum(prNumber);
    try {
      const detail = await hubApi.getGitHubPrDetail(repoFullName, prNumber);
      setPrDetailCache((prev) => ({ ...prev, [prNumber]: detail }));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('加载 PR 详情失败', 'Failed to load PR'));
    } finally {
      setLoadingPrNum(null);
    }
  };

  const handleAddMilestone = async (e: FormEvent) => {
    e.preventDefault();
    if (!selectedProject || savingMilestone) return;
    const title = milestoneTitleDraft.trim();
    if (!title) {
      const msg = tx('请输入里程碑标题', 'Milestone title is required');
      triggerError('milestone', msg);
      toast.error(msg);
      milestoneInputRef.current?.focus();
      return;
    }
    setSavingMilestone(true);
    clearError('milestone');
    try {
      await hubApi.createProjectMilestone(selectedProject.id, { title });
      setMilestoneTitleDraft('');
      await reloadDetailProgress(selectedProject.id);
      onRefresh();
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('添加阶段失败', 'Failed to add stage');
      triggerError('milestone', msg);
      toast.error(msg);
    } finally {
      setSavingMilestone(false);
    }
  };

  const handleToggleMilestone = async (ms: ProjectMilestoneDto) => {
    if (!selectedProject) return;
    const nextStatus = ms.status === 'done' ? 'todo' : 'done';
    try {
      await hubApi.updateMilestone(ms.id, { status: nextStatus });
      await reloadDetailProgress(selectedProject.id);
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('更新阶段失败', 'Failed to update stage'));
    }
  };

  const handleDeleteMilestone = async (ms: ProjectMilestoneDto) => {
    if (!selectedProject) return;
    try {
      await hubApi.deleteMilestone(ms.id);
      await reloadDetailProgress(selectedProject.id);
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('删除阶段失败', 'Failed to delete stage'));
    }
  };

  const handleApplyTemplate = async (template: 'engineering' | 'research' | 'content') => {
    if (!selectedProject) return;
    setSavingMilestone(true);
    try {
      await hubApi.applyMilestoneTemplate(selectedProject.id, template);
      await reloadDetailProgress(selectedProject.id);
      onNotice(tx('已应用阶段模板', 'Template applied'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('应用模板失败', 'Template failed'));
    } finally {
      setSavingMilestone(false);
    }
  };

  const handleQuickHandoff = async (e: FormEvent) => {
    e.preventDefault();
    if (!selectedProject || savingHandoff) return;
    const lines = handoffNote
      .split('\n')
      .map((s) => s.trim())
      .filter(Boolean);
    if (lines.length === 0) {
      const msg = tx('请输入进展要点', 'Progress note is required');
      triggerError('handoff', msg);
      toast.error(msg);
      handoffInputRef.current?.focus();
      return;
    }
    setSavingHandoff(true);
    clearError('handoff');
    try {
      await hubApi.createHandoff({
        project_slug_or_path: selectedProject.slug,
        summary_lines: lines,
        client_source: handoffClient,
        next_action: nextActionDraft.trim() || undefined,
      });
      setHandoffNote('');
      onNotice(tx('阶段进展已记录', 'Progress note recorded'));
      onRefresh();
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('记录进展失败', 'Failed to save note');
      triggerError('handoff', msg);
      toast.error(msg);
    } finally {
      setSavingHandoff(false);
    }
  };

  const disambiguationMap = useMemo(
    () => buildProjectDisambiguationMap(projects),
    [projects],
  );

  const filtered = useMemo(() => {
    const raw = projects.filter((p) => {
      if (statusFilter !== 'all' && p.status !== statusFilter) return false;
      if (stalledOnly && !p.stalled) return false;
      const q = search.trim().toLowerCase();
      if (!q) return true;
      return (
        p.name.toLowerCase().includes(q) ||
        p.slug.toLowerCase().includes(q) ||
        (p.local_path ?? '').toLowerCase().includes(q) ||
        (p.next_action ?? '').toLowerCase().includes(q)
      );
    });
    return sortProjects(raw, sortMode);
  }, [projects, search, sortMode, stalledOnly, statusFilter]);

  const toggleBatchItem = (project: ProjectDto) => {
    setBatchIds((prev) => {
      const next = new Set(prev);
      if (next.has(project.id)) next.delete(project.id);
      else next.add(project.id);
      return next;
    });
  };

  const handleBatchArchive = async () => {
    const ids = Array.from(batchIds);
    if (ids.length === 0) return;
    setBatchBusy(true);
    try {
      await Promise.all(ids.map((id) => hubApi.updateProject(id, { status: 'archived' })));
      onNotice(tx(`已批量归档 ${ids.length} 个项目`, `Archived ${ids.length} project(s)`));
      setBatchIds(new Set());
      setBatchMode(false);
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('批量归档失败', 'Batch archive failed'));
    } finally {
      setBatchBusy(false);
    }
  };

  const handleBatchDelete = async () => {
    const ids = Array.from(batchIds);
    if (ids.length === 0) return;
    setBatchBusy(true);
    try {
      await Promise.all(ids.map((id) => hubApi.deleteProject(id)));
      if (selectedProject && batchIds.has(selectedProject.id)) {
        onSelectProject(null);
      }
      onNotice(
        tx(
          `已移除 ${ids.length} 项（本地未改）`,
          `Removed ${ids.length} item(s) (files untouched)`,
        ),
      );
      setBatchIds(new Set());
      setBatchMode(false);
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('批量移除失败', 'Batch remove failed'));
    } finally {
      setBatchBusy(false);
    }
  };

  const handleUntrackSingle = async (project: ProjectDto) => {
    try {
      await hubApi.deleteProject(project.id);
      if (selectedProject?.id === project.id) {
        onSelectProject(null);
      }
      onNotice(
        tx(
          `已移除「${project.name}」（本地未改）`,
          `Untracked "${project.name}" (files untouched)`,
        ),
      );
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('移除失败', 'Failed to untrack'));
    }
  };

  const drawerVisible = Boolean(selectedProject && !drawerCollapsed && !fullPageDetail);

  const renderDetailBody = (project: ProjectDto, isFullPage: boolean) => {
    const sources = filterPrimaryProjectSources(
      project.client_sources,
      project.latest_client_source,
    );

    return (
      <div className={isFullPage ? 'grid grid-cols-1 gap-6 lg:grid-cols-12' : 'divide-y divide-[#EEF2F7]'}>
        {/* Primary Column */}
        <div className={isFullPage ? 'lg:col-span-7 divide-y divide-[#EEF2F7] min-w-0' : 'divide-y divide-[#EEF2F7] min-w-0'}>
          {/* Inline Status Switcher */}
          <div className="pb-4 space-y-2">
            <div className="flex items-center justify-between gap-2 text-[12px] font-semibold text-[#475569]">
              <span>{tx('项目状态', 'Status')}</span>
              {project.stalled && <StalledBadge staleDays={project.stale_days} />}
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {STATUS_KEYS.map((st) => {
                const active = project.status === st;
                const stTheme = PROJECT_STATUS_THEMES[st];
                return (
                  <button
                    key={st}
                    type="button"
                    aria-pressed={active}
                    onClick={() => void handleStatusChange(project, st)}
                    className={`tactile-press inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-[12px] font-semibold ${
                      active
                        ? stTheme.pillActiveCls
                        : 'border-[#E3E8F0] bg-white text-[#475569] hover:border-[#94A3B8] hover:text-[#0F172A]'
                    }`}
                  >
                    <StatusAnimatedIcon status={st} size="xs" />
                    <span>{statusLabel(st)}</span>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Quick Actions Bar */}
          <div className="py-4 flex flex-wrap items-center gap-1.5">
            {project.local_path && (
              <Button
                variant="secondary"
                size="xs"
                leadingIcon={<FolderOpen className="h-3.5 w-3.5 text-[#0891B2]" />}
                onClick={() => void handleOpenDir(project)}
              >
                {tx('打开目录', 'Folder')}
              </Button>
            )}
            {onDiagnoseProject && (
              <Button
                data-testid="detail-ai-diagnose-btn"
                variant="subtle"
                size="xs"
                leadingIcon={<Bot className="h-3.5 w-3.5 text-[#2563EB]" />}
                onClick={() => onDiagnoseProject(project)}
              >
                {tx('AI 诊断', 'Diagnose')}
              </Button>
            )}
            {onOpenPipeline && (
              <Button
                data-testid="detail-pipeline-btn"
                variant="subtle"
                size="xs"
                leadingIcon={<GitBranch className="h-3.5 w-3.5 text-[#059669]" />}
                onClick={() => onOpenPipeline(project)}
              >
                {tx('流水线', 'Pipeline')}
              </Button>
            )}
            {project.status !== 'archived' && (
              <Button
                variant="ghost"
                size="xs"
                leadingIcon={<Archive className="h-3.5 w-3.5 text-[#526074]" />}
                onClick={() => void handleStatusChange(project, 'archived')}
              >
                {tx('归档', 'Archive')}
              </Button>
            )}
            <Button
              variant="danger"
              size="xs"
              leadingIcon={<Trash2 className="h-3.5 w-3.5" />}
              onClick={() => void handleUntrackSingle(project)}
            >
              {tx('移除', 'Untrack')}
            </Button>
          </div>

          {/* Local Path & Client Sources */}
          <div className="py-4 space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-1.5">
                {sources.map((src) => (
                  <ClientSourceBadge key={src} source={src} compact />
                ))}
              </div>
              {detailProgress?.summary.git.is_git_repo && (
                <span className="inline-flex items-center gap-1 rounded-full border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[11.5px] font-medium text-[#334155]">
                  <GitBranch className="h-3 w-3 text-[#2563EB]" />
                  <span>{detailProgress.summary.git.branch || 'HEAD'}</span>
                  {detailProgress.summary.git.head_short && (
                    <span className="font-mono text-[#64748B]">
                      · {detailProgress.summary.git.head_short}
                    </span>
                  )}
                </span>
              )}
            </div>
            {project.local_path && (
              <div
                className="text-[12px] font-mono text-[#526074] break-all"
                title={project.local_path}
              >
                {project.local_path}
              </div>
            )}

            {worktrees.length > 0 && (
              <div
                data-testid="detail-worktree-bar"
                className="pt-1 flex flex-wrap items-center gap-1.5"
              >
                {worktrees.map((wt) => (
                  <div
                    key={wt.path}
                    className="inline-flex items-center gap-1.5 rounded-full border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-1 text-[11px] text-[#334155]"
                  >
                    <GitBranch className="h-3 w-3 shrink-0 text-[#2563EB]" />
                    <span className="font-mono font-medium max-w-[120px] truncate">
                      {wt.branch || wt.head_short || 'detached'}
                    </span>
                    {wt.dirty && (
                      <span className="rounded bg-[#FFFBEB] px-1 text-[10px] font-semibold text-[#B45309] tabular-nums">
                        {wt.changed_files}
                      </span>
                    )}
                    <button
                      type="button"
                      onClick={() =>
                        void intelligenceApi
                          .openProjectWorktree(project.id, wt.path)
                          .then(() => onNotice(tx('已打开 Worktree', 'Opened worktree')))
                          .catch((err) =>
                            onNotice(err instanceof Error ? err.message : tx('打开失败', 'Open failed')),
                          )
                      }
                      className="text-[#2563EB] hover:underline font-medium"
                    >
                      {tx('打开', 'Open')}
                    </button>
                    {!wt.is_main && (
                      <button
                        type="button"
                        onClick={() =>
                          void navigator.clipboard
                            ?.writeText(`git worktree remove "${wt.path}"`)
                            .then(() => onNotice(tx('已复制清理命令', 'Copied prune cmd')))
                        }
                        title={tx('复制清理命令', 'Copy remove command')}
                        className="inline-flex items-center gap-0.5 text-[#64748B] hover:text-[#0F172A]"
                      >
                        <Copy className="h-2.5 w-2.5" />
                        <span>{tx('清理', 'Clean')}</span>
                      </button>
                    )}
                  </div>
                ))}
              </div>
            )}

            {/* GitHub Repository Binding Row */}
            {(() => {
              const effectiveRepo =
                project.github_repo || detailProgress?.summary.github_repo || null;
              const filteredRepos = ghRepos
                .filter((r) => {
                  const q = ghRepoSearch.trim().toLowerCase();
                  return !q || r.full_name.toLowerCase().includes(q);
                })
                .slice(0, 10);

              return (
                <div className="pt-1 space-y-2">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 min-w-0">
                      <Link2 className="h-3.5 w-3.5 shrink-0 text-[#475569]" />
                      {effectiveRepo ? (
                        <a
                          href={`https://github.com/${effectiveRepo}`}
                          target="_blank"
                          rel="noreferrer"
                          onClick={(e) => {
                            e.preventDefault();
                            void openExternalUrl(`https://github.com/${effectiveRepo}`);
                          }}
                          className="inline-flex items-center gap-1 font-mono text-[12px] font-semibold text-[#2563EB] hover:underline truncate"
                        >
                          <span className="truncate">{effectiveRepo}</span>
                          <ExternalLink className="h-3 w-3 shrink-0" />
                        </a>
                      ) : (
                        <span className="text-[12px] text-[#526074]">
                          {tx('未绑定 GitHub', 'No GitHub repo')}
                        </span>
                      )}
                    </div>

                    <div className="flex items-center gap-1.5 shrink-0">
                      {effectiveRepo && (
                        <Button
                          type="button"
                          data-testid="detail-github-sync-btn"
                          variant="subtle"
                          size="xs"
                          loading={ghSyncing}
                          onClick={() => void handleSyncGitHubNow(project.id)}
                        >
                          {tx('同步', 'Sync')}
                        </Button>
                      )}
                      <Button
                        type="button"
                        data-testid="detail-github-bind-btn"
                        variant="secondary"
                        size="xs"
                        onClick={() => void handleToggleGhPicker()}
                      >
                        {effectiveRepo ? tx('改绑', 'Change') : tx('绑定', 'Link')}
                      </Button>
                    </div>
                  </div>

                  {ghPickerOpen && (
                    <div
                      data-testid="detail-github-picker"
                      className="panel-enter rounded-xl border border-[#CBD5E1] bg-[#FAFBFD] p-3 space-y-2"
                    >
                      <div className="flex items-center gap-1.5">
                        <input
                          type="text"
                          value={ghManualInput || ghRepoSearch}
                          onChange={(e) => {
                            setGhRepoSearch(e.target.value);
                            setGhManualInput(e.target.value);
                          }}
                          placeholder="owner/repo"
                          className="rubber-input min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12.5px] font-mono focus:outline-none"
                        />
                        <Button
                          type="button"
                          variant="primary"
                          size="xs"
                          loading={ghBindingBusy}
                          disabled={!ghManualInput.includes('/')}
                          onClick={() => void handleBindGitHubRepo(ghManualInput.trim())}
                        >
                          {tx('保存', 'Save')}
                        </Button>
                        {effectiveRepo && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="xs"
                            disabled={ghBindingBusy}
                            onClick={() => void handleBindGitHubRepo(null)}
                          >
                            {tx('解绑', 'Unlink')}
                          </Button>
                        )}
                      </div>

                      {ghReposLoading ? (
                        <div
                          role="status"
                          aria-label={tx('正在加载仓库列表…', 'Loading repositories...')}
                          className="space-y-1.5 rounded-lg border border-[#E3E8F0] bg-white p-2"
                        >
                          {[0, 1, 2].map((i) => (
                            <Skeleton key={i} className="h-6 w-full" rounded="md" />
                          ))}
                        </div>
                      ) : filteredRepos.length > 0 && (
                        <div className="max-h-36 overflow-y-auto divide-y divide-[#EEF2F7] rounded-lg border border-[#E3E8F0] bg-white">
                          {filteredRepos.map((repo) => (
                            <button
                              key={repo.full_name}
                              type="button"
                              onClick={() => void handleBindGitHubRepo(repo.full_name)}
                              className="w-full flex items-center justify-between gap-2 px-2.5 py-1.5 text-left text-[12px] hover:bg-[#F1F4F9]"
                            >
                              <span className="font-mono font-medium text-[#0F172A] truncate">
                                {repo.full_name}
                              </span>
                              <span className="text-[11px] text-[#526074] shrink-0">
                                {repo.language || (repo.private ? 'Private' : 'Public')}
                              </span>
                            </button>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              );
            })()}
          </div>

          {/* Editable Next Action */}
          <div className="py-4 space-y-2">
            <label className="text-[13px] font-semibold text-[#0F172A] block">
              {tx('下一步行动', 'Next Action')}
            </label>
            <div className="flex items-center gap-2">
              <input
                type="text"
                value={nextActionDraft}
                onChange={(e) => {
                  setNextActionDraft(e.target.value);
                  setNextActionDirty(true);
                }}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    void handleSaveNextAction();
                  }
                }}
                placeholder={tx('下一步…', 'Next action...')}
                className="rubber-input min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[13.5px] text-[#0F172A] focus:outline-none"
              />
              <MorphButton
                variant="primary"
                size="sm"
                disabled={!nextActionDirty}
                idleLabel={tx('保存', 'Save')}
                loadingLabel={tx('保存中', 'Save...')}
                successLabel={tx('已保存', 'Saved')}
                onAction={handleSaveNextAction}
              />
            </div>
          </div>

          {/* Project Maturity & Milestones Stepper */}
          <div data-testid="detail-milestones-section" className="py-4 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#0F172A]">
                <Flag className="h-3.5 w-3.5 text-[#059669]" />
                <span>{tx('阶段进度', 'Progress')}</span>
              </div>
              <div className="flex items-center gap-2">
                {detailProgress?.summary.percent !== null &&
                  detailProgress?.summary.percent !== undefined && (
                    <span className="text-[12px] font-semibold text-[#0F172A] tabular-nums">
                      {detailProgress.summary.completed !== null &&
                      detailProgress.summary.total !== null
                        ? `${detailProgress.summary.completed}/${detailProgress.summary.total} · ${detailProgress.summary.percent}%`
                        : `${detailProgress.summary.percent}%`}
                    </span>
                  )}
                {(detailProgress?.summary.progress_breakdown?.length ?? 0) > 0 && (
                  <button
                    type="button"
                    data-testid="detail-progress-rule-btn"
                    onClick={() => setBreakdownOpen((v) => !v)}
                    className="tactile-press inline-flex items-center gap-1 rounded-md border border-[#E3E8F0] bg-[#F8FAFC] px-1.5 py-0.5 text-[11px] font-semibold text-[#475569] hover:text-[#0F172A]"
                  >
                    <Info className="h-3 w-3" />
                    <span>{tx('依据', 'Rule')}</span>
                  </button>
                )}
              </div>
            </div>

            {progressLoading && !detailProgress ? (
              <div
                role="status"
                aria-live="polite"
                aria-busy="true"
                aria-label={tx('正在加载阶段进度…', 'Loading progress...')}
                data-testid="detail-progress-skeleton"
                className="space-y-2.5"
              >
                <span className="sr-only">{tx('正在加载阶段进度…', 'Loading progress...')}</span>
                <Skeleton className="h-2 w-full" rounded="full" />
                {[0, 1, 2].map((idx) => (
                  <div key={idx} className="flex items-center gap-2 py-1">
                    <Skeleton className="h-4 w-4 shrink-0" rounded="full" />
                    <Skeleton className="h-3.5 flex-1" rounded="sm" />
                  </div>
                ))}
              </div>
            ) : (
              <>
                {detailProgress?.summary.percent !== null &&
                  detailProgress?.summary.percent !== undefined && (
                    <div className="h-[6px] w-full overflow-hidden rounded-full bg-[#EEF2F7]">
                      <div
                        className="h-full rounded-full transition-[width] duration-300"
                        style={{
                          width: `${Math.max(
                            detailProgress.summary.percent,
                            detailProgress.summary.percent > 0 ? 6 : 0,
                          )}%`,
                          backgroundColor:
                            (PROJECT_STATUS_THEMES[project.status] ?? PROJECT_STATUS_THEMES.in_progress)
                              .hex,
                        }}
                      />
                    </div>
                  )}

                {breakdownOpen && detailProgress?.summary.progress_breakdown && (
                  <div
                    data-testid="detail-progress-breakdown"
                    className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-2 text-[12px]"
                  >
                    <div className="flex items-center justify-between gap-2 font-semibold text-[#0F172A]">
                      <span>{detailProgress.summary.rule_label || detailProgress.summary.source}</span>
                      <span className="tabular-nums">{detailProgress.summary.percent ?? 0}%</span>
                    </div>
                    <div className="divide-y divide-[#EEF2F7]">
                      {detailProgress.summary.progress_breakdown.map((f, idx) => (
                        <div key={idx} className="flex items-center justify-between gap-2 py-1.5">
                          <div className="min-w-0">
                            <div className="font-medium text-[#334155]">{f.label}</div>
                            <div className="text-[11px] text-[#526074] truncate">{f.detail}</div>
                          </div>
                          <span className="shrink-0 font-mono font-semibold text-[#0F172A] tabular-nums">
                            +{f.earned}/{f.weight}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>
                )}

                {(detailProgress?.milestones.length ?? 0) > 0 ? (
                  <ul className="divide-y divide-[#F1F4F9]">
                    {detailProgress!.milestones.map((ms) => {
                      const isDone = ms.status === 'done';
                      return (
                        <li key={ms.id} className="group flex items-center gap-2 py-2 text-[13px]">
                          <button
                            type="button"
                            aria-label={isDone ? tx('取消完成', 'Mark todo') : tx('标记完成', 'Mark done')}
                            onClick={() => void handleToggleMilestone(ms)}
                            className={`tactile-press flex h-4.5 w-4.5 shrink-0 items-center justify-center rounded-full border transition-colors ${
                              isDone
                                ? 'border-[#059669] bg-[#059669] text-white'
                                : 'border-[#CBD5E1] bg-white text-transparent hover:border-[#059669]'
                            }`}
                          >
                            <Check className="h-2.5 w-2.5" />
                          </button>
                          <span
                            className={`min-w-0 flex-1 break-words ${
                              isDone ? 'line-through text-[#64748B]' : 'font-medium text-[#0F172A]'
                            }`}
                          >
                            {ms.title}
                          </span>
                          {ms.completed_at && (
                            <span className="text-[11.5px] text-[#64748B] tabular-nums shrink-0">
                              {formatAchievementShortDate(ms.completed_at)}
                            </span>
                          )}
                          <button
                            type="button"
                            aria-label={tx('删除', 'Delete')}
                            onClick={() => void handleDeleteMilestone(ms)}
                            className="opacity-0 group-hover:opacity-100 focus:opacity-100 rounded p-1 text-[#94A3B8] hover:text-[#E11D48] transition-opacity"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                ) : (
                  <div className="space-y-2">
                    {detailProgress?.summary.checklist && (
                      <div className="rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2 text-[12px] text-[#475569] flex items-center justify-between gap-2">
                        <span className="font-mono truncate">
                          {detailProgress.summary.checklist.file_name}
                        </span>
                        <span className="tabular-nums shrink-0 font-semibold text-[#0F172A]">
                          {detailProgress.summary.checklist.done}/{detailProgress.summary.checklist.total}
                        </span>
                      </div>
                    )}
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button
                        type="button"
                        variant="secondary"
                        size="xs"
                        disabled={savingMilestone}
                        onClick={() => void handleApplyTemplate('engineering')}
                      >
                        {tx('研发模板', 'Dev')}
                      </Button>
                      <Button
                        type="button"
                        variant="secondary"
                        size="xs"
                        disabled={savingMilestone}
                        onClick={() => void handleApplyTemplate('research')}
                      >
                        {tx('论文模板', 'Paper')}
                      </Button>
                      <Button
                        type="button"
                        variant="secondary"
                        size="xs"
                        disabled={savingMilestone}
                        onClick={() => void handleApplyTemplate('content')}
                      >
                        {tx('创作模板', 'Content')}
                      </Button>
                    </div>
                  </div>
                )}
              </>
            )}

            <form noValidate onSubmit={handleAddMilestone} className="flex items-center gap-2 pt-0.5">
              <input
                ref={milestoneInputRef}
                type="text"
                data-testid="detail-milestone-input"
                value={milestoneTitleDraft}
                onChange={(e) => {
                  setMilestoneTitleDraft(e.target.value);
                  clearError('milestone');
                }}
                placeholder={tx('添加阶段里程碑…', 'Add milestone...')}
                className={fieldClass(
                  'milestone',
                  'rubber-input min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[13px] text-[#0F172A] focus:outline-none',
                )}
              />
              <Button
                type="submit"
                data-testid="detail-milestone-submit"
                variant="secondary"
                size="xs"
                loading={savingMilestone}
              >
                {tx('添加', 'Add')}
              </Button>
            </form>
          </div>

          {/* Shipped Achievements Timeline (Merged PRs, Tags, Milestones, Feature Commits) */}
          <div data-testid="detail-achievements-timeline" className="py-4 space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="text-[13px] font-semibold text-[#0F172A]">
                  {tx('阶段性成果', 'Shipped Timeline')}
                </span>
                {detailProgress?.summary.git.is_git_repo && (
                  <span className="rounded-full border border-[#E3E8F0] bg-[#FAFBFD] px-2 py-0.5 text-[11px] font-medium text-[#475569]">
                    {detailProgress.summary.git.gh_status === 'enriched'
                      ? tx('GitHub', 'GitHub')
                      : tx('本地 Git', 'Local Git')}
                  </span>
                )}
              </div>

              <button
                type="button"
                aria-label={tx('刷新', 'Refresh')}
                onClick={() => void reloadDetailProgress(project.id, true)}
                className="tactile-press inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11.5px] font-medium text-[#526074] hover:bg-[#F1F4F9] hover:text-[#0F172A]"
              >
                <RefreshCw className={`h-3 w-3 ${progressLoading ? 'animate-spin' : ''}`} />
                <span>{tx('同步', 'Sync')}</span>
              </button>
            </div>

            <div className="relative inline-flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1">
              {(
                [
                  { id: 'all', zh: '全部', en: 'All' },
                  { id: 'pr_open', zh: '待合并 PR', en: 'Open PR' },
                  { id: 'pr_merged', zh: '已合并 PR', en: 'Merged' },
                  { id: 'release', zh: '版本', en: 'Tag' },
                  { id: 'milestone_done', zh: '里程碑', en: 'Stage' },
                  { id: 'feature_commit', zh: '功能', en: 'Feat' },
                ] as const
              ).map((f) => {
                const active = achievementFilter === f.id;
                return (
                  <button
                    key={f.id}
                    type="button"
                    aria-pressed={active}
                    onClick={() => setAchievementFilter(f.id)}
                    className={`tactile-press relative rounded-lg px-2 py-0.5 text-[11.5px] font-semibold ${
                      active
                        ? 'text-[#0F172A]'
                        : 'text-[#475569] hover:text-[#0F172A]'
                    }`}
                  >
                    {active && (
                      <motion.span
                        layoutId="board-achievement-pill"
                        aria-hidden="true"
                        transition={SPRING_PILL_TRANSITION}
                        className="pointer-events-none absolute inset-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)]"
                      />
                    )}
                    <span className="relative z-10">{tx(f.zh, f.en)}</span>
                  </button>
                );
              })}
            </div>

            {progressLoading && !detailProgress ? (
              <div
                role="status"
                aria-live="polite"
                aria-busy="true"
                aria-label={tx('正在加载阶段成果…', 'Loading timeline...')}
                data-testid="detail-timeline-skeleton"
                className="space-y-2.5 pl-2 pr-1 py-1"
              >
                <span className="sr-only">{tx('正在加载阶段成果…', 'Loading timeline...')}</span>
                {[0, 1, 2].map((idx) => (
                  <div key={idx} className="space-y-1.5 border-l-2 border-[#E3E8F0] pl-4">
                    <div className="flex items-center gap-2">
                      <Skeleton className="h-4 w-16" rounded="full" />
                      <Skeleton className="h-3.5 w-14" rounded="sm" />
                    </div>
                    <Skeleton className="h-3.5 w-5/6" rounded="sm" />
                  </div>
                ))}
              </div>
            ) : (() => {
              const items = (detailProgress?.achievements ?? [])
                .filter((a) => achievementFilter === 'all' || a.kind === achievementFilter)
                .slice(0, 14);
              if (items.length === 0) {
                return (
                  <div className="py-2 text-[12.5px] text-[#526074]">
                    {tx('暂无合并 PR 或阶段成果', 'No shipped achievements yet')}
                  </div>
                );
              }
              return (
                <div className="max-h-72 overflow-y-auto pl-2 pr-1">
                  <div className="relative border-l-2 border-[#E3E8F0] pl-4 space-y-3">
                    {items.map((ach) => {
                      const meta = achievementKindMeta(ach.kind);
                      const refBadge = formatAchievementRefBadge(ach);
                      const dt = formatAchievementShortDate(ach.timestamp);
                      return (
                        <div key={ach.id} className="relative space-y-1">
                          <span
                            aria-hidden="true"
                            className={`absolute -left-[22px] top-1.5 h-2.5 w-2.5 rounded-full ring-2 ring-white ${meta.dotCls}`}
                          />
                        <div className="flex flex-wrap items-center justify-between gap-1.5">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <AchievementBadge kind={ach.kind} scope={ach.scope} />
                            {refBadge && (
                              <span className="rounded bg-[#F1F4F9] px-1.5 py-0.5 font-mono text-[11px] font-semibold text-[#334155]">
                                {refBadge}
                              </span>
                            )}
                            {(ach.additions !== null || ach.deletions !== null) && (
                              <span className="font-mono text-[11px] tabular-nums">
                                {ach.additions !== null && (
                                  <span className="text-[#059669]">+{ach.additions}</span>
                                )}
                                {ach.deletions !== null && (
                                  <span className="ml-1 text-[#DC2626]">-{ach.deletions}</span>
                                )}
                              </span>
                            )}
                          </div>
                          <div className="flex items-center gap-1.5 text-[11.5px] text-[#526074] tabular-nums">
                            {dt && <span>{dt}</span>}
                            {ach.url && (
                              <a
                                href={ach.url}
                                target="_blank"
                                rel="noreferrer"
                                aria-label="GitHub"
                                onClick={(e) => {
                                  e.preventDefault();
                                  if (ach.url) void openExternalUrl(ach.url);
                                }}
                                className="text-[#2563EB] hover:underline"
                              >
                                <ExternalLink className="h-3 w-3" />
                              </a>
                            )}
                          </div>
                        </div>
                        <div className="text-[13px] font-medium leading-snug text-[#0F172A] break-words">
                          {ach.title}
                        </div>
                      </div>
                    );
                  })}
                  </div>
                </div>
              );
            })()}
          </div>

          {/* Linked GitHub Repository Inspector (PRs, Issues, CI Runs, Releases) */}
          {detailProgress?.github_snapshot && (() => {
            const snap = detailProgress.github_snapshot;
            return (
              <div data-testid="detail-github-panel" className="py-4 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <GitPullRequest className="h-3.5 w-3.5 text-[#6D28D9]" />
                    <span className="text-[13px] font-semibold text-[#0F172A]">
                      {tx('GitHub 仓库', 'GitHub Repo')}
                    </span>
                  </div>
                  <div className="inline-flex items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-0.5">
                    {(
                      [
                        { id: 'prs', label: `PR (${snap.prs.length})` },
                        { id: 'issues', label: `Issue (${snap.open_issues_count})` },
                        { id: 'ci', label: 'CI' },
                        { id: 'overview', label: tx('概况', 'Info') },
                      ] as const
                    ).map((t) => (
                      <button
                        key={t.id}
                        type="button"
                        onClick={() => setGhSubTab(t.id)}
                        className={`tactile-press rounded-lg px-2 py-0.5 text-[11.5px] font-semibold ${
                          ghSubTab === t.id
                            ? 'bg-white text-[#0F172A] shadow-[0_1px_2px_rgb(15_23_42/0.07)]'
                            : 'text-[#475569] hover:text-[#0F172A]'
                        }`}
                      >
                        {t.label}
                      </button>
                    ))}
                  </div>
                </div>

                {ghSubTab === 'prs' && (
                  <div className="space-y-2 max-h-80 overflow-y-auto pr-1">
                    {snap.prs.length === 0 ? (
                      <div className="text-[12.5px] text-[#526074] py-1">
                        {tx('暂无 Pull Request', 'No pull requests')}
                      </div>
                    ) : (
                      snap.prs.map((pr) => {
                        const isExpanded = expandedPrNum === pr.number;
                        const prDetail = prDetailCache[pr.number];
                        const stateBadge = pr.merged
                          ? { text: tx('已合并', 'Merged'), cls: 'bg-[#F5F3FF] text-[#6D28D9] border-[#DDD6FE]' }
                          : pr.state === 'open'
                            ? { text: pr.draft ? tx('草稿', 'Draft') : tx('进行中', 'Open'), cls: 'bg-[#ECFDF5] text-[#047857] border-[#A7F3D0]' }
                            : { text: tx('已关闭', 'Closed'), cls: 'bg-[#F1F5F9] text-[#475569] border-[#CBD5E1]' };

                        return (
                          <div
                            key={pr.number}
                            className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 space-y-2"
                          >
                            <div className="flex items-start justify-between gap-2">
                              <div className="min-w-0 space-y-1">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <span className={`rounded-full border px-2 py-0.5 text-[10.5px] font-semibold leading-none ${stateBadge.cls}`}>
                                    {stateBadge.text}
                                  </span>
                                  <span className="font-mono text-[11.5px] font-semibold text-[#334155]">
                                    #{pr.number}
                                  </span>
                                  {pr.head_ref && pr.base_ref && (
                                    <span className="font-mono text-[11px] text-[#526074] truncate max-w-[160px]">
                                      {pr.head_ref} → {pr.base_ref}
                                    </span>
                                  )}
                                </div>
                                <div className="text-[12.5px] font-medium text-[#0F172A] break-words">
                                  {pr.title}
                                </div>
                              </div>

                              <Button
                                type="button"
                                data-testid={`gh-pr-detail-btn-${pr.number}`}
                                variant="secondary"
                                size="xs"
                                loading={loadingPrNum === pr.number}
                                onClick={() => void handleInspectPrDetail(snap.repo.full_name, pr.number)}
                              >
                                {isExpanded ? tx('收起', 'Hide') : tx('详情', 'Info')}
                              </Button>
                            </div>

                            {isExpanded && loadingPrNum === pr.number && !prDetail && (
                              <SkeletonCard
                                lines={2}
                                showHeader={false}
                                className="!rounded-lg !p-2.5"
                              />
                            )}

                            {isExpanded && prDetail && (
                              <div
                                data-testid={`gh-pr-detail-card-${pr.number}`}
                                className="rounded-lg border border-[#E3E8F0] bg-white p-2.5 space-y-2 text-[12px]"
                              >
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                  <div className="flex flex-wrap items-center gap-2 font-mono tabular-nums">
                                    <span className="text-[#059669]">+{prDetail.additions}</span>
                                    <span className="text-[#DC2626]">-{prDetail.deletions}</span>
                                    <span className="text-[#526074]">
                                      {tx(`${prDetail.changed_files} 文件 · ${prDetail.commits} 提交`, `${prDetail.changed_files} files`)}
                                    </span>
                                  </div>
                                  <a
                                    href={prDetail.html_url}
                                    target="_blank"
                                    rel="noreferrer"
                                    onClick={(e) => {
                                      e.preventDefault();
                                      void openExternalUrl(prDetail.html_url);
                                    }}
                                    className="inline-flex items-center gap-1 font-semibold text-[#2563EB] hover:underline"
                                  >
                                    <span>GitHub</span>
                                    <ExternalLink className="h-3 w-3" />
                                  </a>
                                </div>
                                {prDetail.body && (
                                  <div className="text-[12px] leading-relaxed text-[#475569] whitespace-pre-wrap break-words">
                                    {prDetail.body.slice(0, 260)}
                                  </div>
                                )}
                                {prDetail.files.length > 0 && (
                                  <div className="divide-y divide-[#F1F4F9] border-t border-[#EEF2F7] pt-1.5">
                                    {prDetail.files.slice(0, 5).map((f) => (
                                      <div key={f.filename} className="flex items-center justify-between gap-2 py-1 font-mono text-[11px]">
                                        <span className="truncate text-[#334155]">{f.filename}</span>
                                        <span className="shrink-0 tabular-nums">
                                          <span className="text-[#059669]">+{f.additions}</span>
                                          <span className="ml-1 text-[#DC2626]">-{f.deletions}</span>
                                        </span>
                                      </div>
                                    ))}
                                  </div>
                                )}
                              </div>
                            )}
                          </div>
                        );
                      })
                    )}
                  </div>
                )}

                {ghSubTab === 'issues' && (
                  <div className="divide-y divide-[#EEF2F7] max-h-64 overflow-y-auto">
                    {snap.issues.length === 0 ? (
                      <div className="text-[12.5px] text-[#526074] py-2">
                        {tx('当前无未关闭 Issue', 'No open issues')}
                      </div>
                    ) : (
                      snap.issues.map((issue) => (
                        <div key={issue.number} className="flex items-start justify-between gap-2 py-2 text-[12.5px]">
                          <div className="min-w-0">
                            <span className="font-mono text-[11.5px] font-semibold text-[#059669] mr-1.5">
                              #{issue.number}
                            </span>
                            <span className="text-[#0F172A] break-words">{issue.title}</span>
                          </div>
                          <a
                            href={issue.html_url}
                            target="_blank"
                            rel="noreferrer"
                            aria-label="GitHub Issue"
                            onClick={(e) => {
                              e.preventDefault();
                              void openExternalUrl(issue.html_url);
                            }}
                            className="shrink-0 text-[#2563EB] hover:underline pt-0.5"
                          >
                            <ExternalLink className="h-3.5 w-3.5" />
                          </a>
                        </div>
                      ))
                    )}
                  </div>
                )}

                {ghSubTab === 'ci' && (
                  <div className="divide-y divide-[#EEF2F7] max-h-64 overflow-y-auto">
                    {snap.ci_runs.length === 0 ? (
                      <div className="text-[12.5px] text-[#526074] py-2">
                        {tx('暂无 Actions 运行记录', 'No Actions runs')}
                      </div>
                    ) : (
                      snap.ci_runs.map((run) => {
                        const conc = run.conclusion || run.status;
                        const dotCls =
                          conc === 'success'
                            ? 'bg-[#059669]'
                            : conc === 'failure' || conc === 'cancelled'
                              ? 'bg-[#E11D48]'
                              : 'bg-[#D97706]';
                        return (
                          <div key={run.id} className="flex items-center justify-between gap-2 py-2 text-[12.5px]">
                            <div className="flex items-center gap-2 min-w-0">
                              <span className={`h-2 w-2 rounded-full shrink-0 ${dotCls}`} />
                              <span className="font-medium text-[#0F172A] truncate">{run.name}</span>
                              {run.head_branch && (
                                <span className="font-mono text-[11px] text-[#526074] truncate">
                                  {run.head_branch}
                                </span>
                              )}
                            </div>
                            <a
                              href={run.html_url}
                              target="_blank"
                              rel="noreferrer"
                              aria-label="Workflow Run"
                              onClick={(e) => {
                                e.preventDefault();
                                void openExternalUrl(run.html_url);
                              }}
                              className="shrink-0 text-[#2563EB] hover:underline"
                            >
                              <ExternalLink className="h-3.5 w-3.5" />
                            </a>
                          </div>
                        );
                      })
                    )}
                  </div>
                )}

                {ghSubTab === 'overview' && (
                  <div className="space-y-2.5 text-[12.5px]">
                    <div className="flex flex-wrap items-center gap-3 text-[#334155] tabular-nums">
                      <span className="inline-flex items-center gap-1">
                        <Star className="h-3.5 w-3.5 text-[#D97706]" />
                        <span>{snap.repo.stargazers_count}</span>
                      </span>
                      <span>{tx(`${snap.branches_count} 分支`, `${snap.branches_count} branches`)}</span>
                      {snap.repo.language && <span>{snap.repo.language}</span>}
                      <span>{snap.repo.default_branch}</span>
                    </div>
                    {snap.releases.length > 0 && (
                      <div className="space-y-1">
                        <div className="text-[11.5px] font-semibold text-[#475569]">
                          {tx('近期 Release', 'Releases')}
                        </div>
                        <div className="flex flex-wrap gap-1.5">
                          {snap.releases.slice(0, 4).map((r) => (
                            <a
                              key={r.tag_name}
                              href={r.html_url}
                              target="_blank"
                              rel="noreferrer"
                              onClick={(e) => {
                                e.preventDefault();
                                void openExternalUrl(r.html_url);
                              }}
                              className="inline-flex items-center gap-1 rounded-md border border-[#BFDBFE] bg-[#EFF6FF] px-2 py-0.5 font-mono text-[11.5px] font-semibold text-[#1D4ED8] hover:underline"
                            >
                              <Tag className="h-3 w-3" />
                              <span>{r.tag_name}</span>
                            </a>
                          ))}
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })()}

          {/* 7-Day Chat Line Chart */}
          <div className="py-4">
            <ProjectChatLineChart
              values={project.recent_activity_7d ?? []}
              dates={project.recent_activity_dates_7d}
              status={project.status}
              size="lg"
              label={`${project.name} ${tx('近7天对话', '7d chats')}`}
            />
          </div>

          {/* 30-Day Activity Chart */}
          <div className="py-4">
            <div className="flex items-center justify-between text-[13px] font-semibold text-[#0F172A] mb-2">
              <span>{tx('30 天活跃', '30d Activity')}</span>
              <span className="text-[12px] font-medium text-[#526074] tabular-nums">
                <OdometerNumber value={detailAnalytics?.total_handoffs ?? 0} />{' '}
                {tx('条进展', 'notes')}
              </span>
            </div>
            {progressLoading && !detailAnalytics ? (
              <div
                role="status"
                aria-label={tx('正在加载活跃趋势…', 'Loading activity...')}
                className="space-y-2 py-1"
              >
                <Skeleton className="h-28 w-full" rounded="xl" />
              </div>
            ) : (
              <ProjectActivityChart
                series={detailAnalytics?.activity_series ?? []}
                clients={detailAnalytics?.client_distribution ?? []}
              />
            )}
          </div>
        </div>

        {/* Secondary Column */}
        <div className={isFullPage ? 'lg:col-span-5 divide-y divide-[#EEF2F7] min-w-0' : 'divide-y divide-[#EEF2F7] min-w-0'}>
          {/* Project-Linked Ideas */}
          <div className={isFullPage ? 'pb-4 space-y-2.5' : 'py-4 space-y-2.5'}>
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#0F172A]">
                <Lightbulb className="h-3.5 w-3.5 text-[#6D28D9]" />
                <span>{tx('关联灵感', 'Ideas')}</span>
                <span className="rounded-full bg-[#F5F3FF] border border-[#DDD6FE] px-2 py-0.2 text-[11.5px] font-semibold text-[#6D28D9] tabular-nums">
                  {projectIdeas.length}
                </span>
              </div>
            </div>

            <form noValidate onSubmit={handleQuickAddIdea} className="flex items-center gap-2">
              <input
                ref={quickIdeaInputRef}
                type="text"
                data-testid="detail-quick-idea-input"
                value={quickIdeaTitle}
                onChange={(e) => {
                  setQuickIdeaTitle(e.target.value);
                  clearError('quickIdea');
                }}
                placeholder={tx('添加灵感…', 'Add idea...')}
                className={fieldClass(
                  'quickIdea',
                  'rubber-input min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[13px] text-[#0F172A] focus:outline-none',
                )}
              />
              <Button
                type="submit"
                data-testid="detail-quick-idea-submit"
                variant="accent"
                size="xs"
                loading={addingIdea}
              >
                {tx('添加', 'Add')}
              </Button>
            </form>

            {projectIdeas.length === 0 ? (
              <div className="text-[12.5px] text-[#526074] py-1">
                {tx('暂无灵感', 'No ideas')}
              </div>
            ) : (
              <ul className="divide-y divide-[#F1F4F9] max-h-44 overflow-y-auto">
                {projectIdeas.map((idea) => {
                  const done = idea.status === 'archived' || idea.status === 'incubated';
                  return (
                    <li
                      key={idea.id}
                      className="flex items-start gap-2 py-2 text-[13px]"
                    >
                      <button
                        type="button"
                        onClick={() => void handleToggleIdeaDone(idea)}
                        title={done ? tx('恢复', 'Restore') : tx('完成/归档', 'Done')}
                        className="mt-0.5 shrink-0 text-[#6D28D9] hover:text-[#059669]"
                      >
                        <CheckCircle2
                          className={`h-4 w-4 ${done ? 'text-[#059669]' : 'text-[#CBD5E1]'}`}
                        />
                      </button>
                      <span
                        className={`min-w-0 flex-1 break-words strike-label ${
                          done ? 'strike-label--done' : 'text-[#0F172A] font-medium'
                        }`}
                      >
                        {idea.title}
                      </span>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>

          {/* Quick Progress / Handoff Note */}
          <form
            noValidate
            onSubmit={handleQuickHandoff}
            className="py-4 space-y-2.5"
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-[13px] font-semibold text-[#0F172A]">
                {tx('进展记录', 'Progress Note')}
              </span>
              <select
                aria-label={tx('来源客户端', 'Client source')}
                value={handoffClient}
                onChange={(e) => setHandoffClient(e.target.value as ClientSource)}
                className="rounded-md border border-[#D6DCE6] bg-[#F8FAFC] px-2 py-0.5 text-[12px] font-medium text-[#334155]"
              >
                <option value="antigravity">Antigravity</option>
                <option value="codex">ChatGPT</option>
                <option value="claude">Claude</option>
                <option value="t3">T3</option>
              </select>
            </div>
            <div className="flex items-center gap-2">
              <input
                ref={handoffInputRef}
                type="text"
                data-testid="detail-handoff-input"
                value={handoffNote}
                onChange={(e) => {
                  setHandoffNote(e.target.value);
                  clearError('handoff');
                }}
                placeholder={tx('进展要点…', 'Progress note...')}
                className={fieldClass(
                  'handoff',
                  'rubber-input min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[13px] focus:outline-none',
                )}
              />
              <Button
                type="submit"
                data-testid="detail-handoff-submit"
                variant="secondary"
                size="xs"
                loading={savingHandoff}
                leadingIcon={<Send className="h-3 w-3" />}
              >
                {tx('记录', 'Log')}
              </Button>
            </div>
          </form>
        </div>
      </div>
    );
  };

  // Full-Page Project Detail View
  if (selectedProject && fullPageDetail) {
    const theme =
      PROJECT_STATUS_THEMES[selectedProject.status] ?? PROJECT_STATUS_THEMES.in_progress;
    return (
      <div className="space-y-4">
        <div className="surface-card relative overflow-hidden rounded-2xl border border-[#CBD5E1]">
          <div aria-hidden="true" className={`h-[2px] w-full opacity-60 ${theme.barCls}`} />
          <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[#E6EDF7] px-5 py-3.5">
            <div className="flex items-center gap-3 min-w-0">
              <Button
                data-testid="exit-fullscreen-btn"
                variant="subtle"
                size="sm"
                leadingIcon={<ChevronLeft className="h-3.5 w-3.5" />}
                onClick={() => setFullPageDetail(false)}
              >
                {tx('返回', 'Back')}
              </Button>
              <ProjectPortrait
                name={selectedProject.name}
                slug={selectedProject.slug}
                status={selectedProject.status}
                size="md"
              />
              <div className="min-w-0">
                <h1 className="text-[18px] font-bold text-[#0F172A] truncate">
                  {selectedProject.name}
                </h1>
                <div className="text-[12px] text-[#64748B] truncate">
                  {selectedProject.local_path || selectedProject.slug}
                </div>
              </div>
            </div>

            <div className="flex items-center gap-1.5">
              <Button
                variant="secondary"
                size="sm"
                leadingIcon={<Minimize2 className="h-3.5 w-3.5" />}
                onClick={() => setFullPageDetail(false)}
              >
                {tx('分栏', 'Split')}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                leadingIcon={<X className="h-3.5 w-3.5" />}
                onClick={() => {
                  setFullPageDetail(false);
                  onSelectProject(null);
                }}
              >
                {tx('关闭', 'Close')}
              </Button>
            </div>
          </div>

          <div className="p-5">{renderDetailBody(selectedProject, true)}</div>
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-6">
      {/* Unified Single-Row Masthead */}
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
            {tx('项目', 'Projects')}
          </h1>
          <span className="rounded-full border border-[#E3E8F0] bg-white px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums">
            {filtered.length} / {projects.length}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {selectedProject && drawerCollapsed && (
            <button
              type="button"
              data-testid="expand-detail-btn"
              onClick={() => setDrawerCollapsed(false)}
              className="tactile-press inline-flex items-center gap-1.5 rounded-xl border border-[#BFDBFE] bg-[#EFF6FF] px-3 py-1.5 text-[12.5px] font-semibold text-[#1D4ED8]"
            >
              <ChevronLeft className="h-3.5 w-3.5" />
              <span title={selectedProject.name} className="max-w-[110px] truncate">
                {selectedProject.name.length > 24 ? `${selectedProject.name.slice(0, 23)}…` : selectedProject.name}
              </span>
              <span>{tx('详情', 'Details')}</span>
            </button>
          )}

          {projects.length > 0 && (
            <Button
              data-testid="board-batch-toggle"
              variant={batchMode ? 'accent' : 'secondary'}
              size="sm"
              leadingIcon={<CheckSquare className="h-3.5 w-3.5" />}
              onClick={() => {
                setBatchMode((v) => !v);
                setBatchIds(new Set());
              }}
            >
              {batchMode ? tx('完成', 'Done') : tx('整理', 'Organize')}
            </Button>
          )}

          <Button
            data-testid="board-discover-btn"
            variant="secondary"
            size="sm"
            leadingIcon={<Radar className="h-3.5 w-3.5 text-[#2563EB]" />}
            onClick={onOpenDiscovery}
          >
            {tx('扫描项目', 'Discover')}
          </Button>
          <Button
            data-testid="board-new-project-btn"
            variant="primary"
            size="sm"
            leadingIcon={<Plus className="h-3.5 w-3.5" />}
            onClick={() => {
              clearError('newName');
              setShowCreate((v) => !v);
            }}
          >
            {tx('新建', 'New')}
          </Button>
        </div>
      </div>

      {showCreate && (
        <form
          noValidate
          data-testid="board-create-project-form"
          onSubmit={handleCreateProject}
          className="panel-enter surface-card rounded-2xl p-5 space-y-3.5"
        >
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-5">
            <input
              ref={newNameInputRef}
              type="text"
              data-testid="board-create-project-name"
              value={newName}
              onChange={(e) => {
                setNewName(e.target.value);
                clearError('newName');
              }}
              placeholder={tx('项目名称', 'Project name')}
              className={fieldClass(
                'newName',
                'rubber-input rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[13.5px] focus:outline-none',
              )}
            />
            <select
              aria-label={tx('初始状态', 'Initial status')}
              value={newStatus}
              onChange={(e) => setNewStatus(e.target.value as ProjectStatus)}
              className="rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[13.5px] font-medium text-[#0F172A] focus:border-[#2563EB] focus:outline-none"
            >
              {STATUS_KEYS.map((st) => (
                <option key={st} value={st}>
                  {statusLabel(st)}
                </option>
              ))}
            </select>
            <input
              type="text"
              value={newPath}
              onChange={(e) => setNewPath(e.target.value)}
              placeholder={tx('目录 (可选)', 'Path')}
              className="rubber-input rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[13.5px] focus:outline-none"
            />
            <input
              type="text"
              value={newNext}
              onChange={(e) => setNewNext(e.target.value)}
              placeholder={tx('下一步', 'Next action')}
              className="rubber-input rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[13.5px] focus:outline-none"
            />
            <input
              type="text"
              value={newDesc}
              onChange={(e) => setNewDesc(e.target.value)}
              placeholder={tx('描述', 'Description')}
              className="rubber-input rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[13.5px] focus:outline-none"
            />
          </div>
          <div className="flex items-center gap-2">
            <Button
              type="submit"
              data-testid="board-create-project-submit"
              variant="primary"
              size="sm"
              loading={creating}
            >
              {creating ? tx('创建中…', 'Creating...') : tx('创建', 'Create')}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                clearError('newName');
                setShowCreate(false);
              }}
            >
              {tx('取消', 'Cancel')}
            </Button>
          </div>
        </form>
      )}

      {/* Compact Filter + Smart Sort Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2.5 min-w-0 flex-1">
          <div className="rubber-search-wrap min-w-0 flex-1 sm:max-w-xs">
            <Search className="rubber-search-icon pointer-events-none absolute left-3 top-2.5 h-4 w-4 text-[#526074]" />
            <input
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={tx('搜索项目…', 'Search projects...')}
              className="rubber-input w-full rounded-xl border border-[#D6DCE6] bg-white pl-9 pr-3 py-1.5 text-[13.5px] text-[#0F172A] focus:outline-none"
            />
          </div>

          <div
            role="group"
            aria-label={tx('按状态筛选', 'Filter projects by status')}
            className="relative flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
          >
            {BOARD_FILTER_KEYS.map((key) => {
              const active = statusFilter === key;
              return (
                <button
                  key={key}
                  type="button"
                  aria-pressed={active}
                  onClick={() => setStatusFilter(key)}
                  className={`tactile-press relative rounded-lg px-2.5 py-1 text-[12.5px] font-semibold ${
                    active
                      ? 'text-[#0F172A]'
                      : 'text-[#475569] hover:text-[#0F172A]'
                  }`}
                >
                  {active && (
                    <motion.span
                      layoutId="board-status-pill"
                      aria-hidden="true"
                      transition={SPRING_PILL_TRANSITION}
                      className="pointer-events-none absolute inset-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)]"
                    />
                  )}
                  <span className="relative z-10">
                    {key === 'all' ? tx('全部', 'All') : statusLabel(key)}
                  </span>
                </button>
              );
            })}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <div
            data-testid="board-sort-control"
            role="group"
            aria-label={tx('排序方式', 'Sort order')}
            className="relative inline-flex items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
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
                      layoutId="board-sort-pill"
                      aria-hidden="true"
                      transition={SPRING_PILL_TRANSITION}
                      className="pointer-events-none absolute inset-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)]"
                    />
                  )}
                  <span className="relative z-10">{tx(opt.zh, opt.en)}</span>
                </button>
              );
            })}
          </div>

          <StretchToggle
            checked={stalledOnly}
            onChange={setStalledOnly}
            label={tx('仅停滞', 'Stalled')}
          />
        </div>
      </div>

      {/* Batch Organize Action Bar */}
      {batchMode && (
        <div
          data-testid="board-batch-bar"
          className="panel-enter flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-[#BFDBFE] bg-[#EFF6FF] px-4 py-2.5"
        >
          <div className="flex flex-wrap items-center gap-2.5 text-[13px] font-semibold text-[#1E3A8A]">
            <span>{tx(`已选 ${batchIds.size}`, `${batchIds.size} selected`)}</span>
            <Button
              variant="secondary"
              size="xs"
              onClick={() => {
                const allFilteredSelected =
                  filtered.length > 0 && filtered.every((p) => batchIds.has(p.id));
                if (allFilteredSelected) {
                  setBatchIds(new Set());
                } else {
                  setBatchIds(new Set(filtered.map((p) => p.id)));
                }
              }}
            >
              {tx('全选', 'Select All')}
            </Button>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="secondary"
              size="xs"
              loading={batchBusy}
              disabled={batchIds.size === 0}
              leadingIcon={<Archive className="h-3.5 w-3.5" />}
              onClick={() => void handleBatchArchive()}
            >
              {tx('归档', 'Archive')}
            </Button>
            <Button
              variant="danger"
              size="xs"
              loading={batchBusy}
              disabled={batchIds.size === 0}
              leadingIcon={<Trash2 className="h-3.5 w-3.5" />}
              onClick={() => void handleBatchDelete()}
            >
              {tx('移除', 'Untrack')}
            </Button>
          </div>
        </div>
      )}

      {/* Main Split-Pane Workspace: Multi-Column Portrait Grid + Pinned Independent-Scroll Drawer */}
      <div className="flex flex-col lg:flex-row items-start gap-5">
        {/* Left Project Portrait Grid — ALWAYS multi-column on desktop! */}
        <div className="min-w-0 flex-1 w-full">
          {filtered.length === 0 ? (
            <div className="surface-card rounded-2xl p-10 text-center space-y-3">
              <LottieEmptyOrbit tone="blue" size={50} />
              <div className="text-[14.5px] font-semibold text-[#0F172A]">
                {tx('暂无项目', 'No projects')}
              </div>
              <Button
                variant="primary"
                size="sm"
                leadingIcon={<Radar className="h-3.5 w-3.5" />}
                onClick={onOpenDiscovery}
              >
                {tx('扫描项目', 'Discover')}
              </Button>
            </div>
          ) : (
            <div
              data-testid="projects-portrait-grid"
              className={
                drawerVisible
                  ? 'grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4'
                  : 'grid grid-cols-1 gap-4 sm:grid-cols-2 md:grid-cols-3 xl:grid-cols-4 2xl:grid-cols-5'
              }
            >
              {filtered.map((p) => (
                <motion.div
                  key={p.id}
                  layout="position"
                  transition={SPRING_CARD_LAYOUT}
                  className="min-w-0 flex"
                >
                  <div className="w-full flex flex-col">
                    <ProjectShowcaseCard
                      project={p}
                      progress={progressSummaries?.[p.id]}
                      subtitleHint={disambiguationMap.get(p.id)}
                      batchMode={batchMode}
                      batchChecked={batchIds.has(p.id)}
                      onToggleBatch={toggleBatchItem}
                      selected={selectedProject?.id === p.id}
                      testId={`project-card-${p.slug}`}
                      onInspect={handleSelectCard}
                      onStatusChange={handleStatusChange}
                    />
                  </div>
                </motion.div>
              ))}
            </div>
          )}
        </div>

        {/* Right Pinned Independent-Scroll Detail Drawer with Spring Slide-In */}
        {drawerVisible && selectedProject && (
          <motion.aside
            data-testid="project-detail-drawer"
            initial={{ opacity: 0, x: 18 }}
            animate={{ opacity: 1, x: 0, transition: SPRING_DRAWER_TRANSITION }}
            className={`w-full lg:w-[416px] xl:w-[460px] 2xl:w-[490px] shrink-0 lg:sticky lg:top-[68px] lg:h-[calc(100vh-88px)] flex flex-col surface-card overflow-hidden rounded-2xl border border-[#CBD5E1] shadow-[0_14px_38px_-14px_rgb(15_23_42/0.14)] ${
              detailBurst ? 'status-switch-burst' : ''
            }`}
          >
            {/* Subtle 2px top status bar */}
            <div
              aria-hidden="true"
              className={`h-[2px] w-full shrink-0 opacity-60 ${
                (PROJECT_STATUS_THEMES[selectedProject.status] ?? PROJECT_STATUS_THEMES.in_progress)
                  .barCls
              }`}
            />

            {/* Pinned Drawer Header (does not scroll away) */}
            <div className="shrink-0 flex items-center justify-between gap-2 border-b border-[#E3E8F0] bg-white px-5 py-4">
              <div className="flex items-center gap-3 min-w-0 flex-1">
                <ProjectPortrait
                  name={selectedProject.name}
                  slug={selectedProject.slug}
                  status={selectedProject.status}
                  size="sm"
                />
                <div className="min-w-0">
                  <h2 className="text-[15.5px] font-semibold tracking-[-0.01em] text-[#0F172A] truncate">
                    {selectedProject.name}
                  </h2>
                  <div className="text-[12px] text-[#526074] truncate">
                    {selectedProject.slug}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <button
                  type="button"
                  data-testid="collapse-detail-btn"
                  title={tx('收起', 'Collapse')}
                  onClick={() => setDrawerCollapsed(true)}
                  className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-1 text-[12px] font-medium text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]"
                >
                  <PanelRightClose className="h-3.5 w-3.5" />
                  <span>{tx('折叠', 'Fold')}</span>
                </button>
                <button
                  type="button"
                  data-testid="fullscreen-detail-btn"
                  title={tx('全屏', 'Full page')}
                  onClick={() => setFullPageDetail(true)}
                  className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-1 text-[12px] font-medium text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]"
                >
                  <Maximize2 className="h-3.5 w-3.5" />
                  <span>{tx('全屏', 'Full')}</span>
                </button>
                <button
                  type="button"
                  data-testid="close-detail-btn"
                  aria-label={tx('关闭详情', 'Close detail')}
                  onClick={() => onSelectProject(null)}
                  className="tactile-press rounded-lg p-1.5 text-[#526074] hover:bg-[#F1F4F9] hover:text-[#0F172A]"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>
            </div>

            {/* Independently Scrollable Drawer Body */}
            <div
              data-testid="project-detail-scroll"
              className="flex-1 min-h-0 overflow-y-auto overscroll-contain px-5 py-4"
            >
              {renderDetailBody(selectedProject, false)}
            </div>
          </motion.aside>
        )}

        {/* Slim Floating Re-open Rail on Desktop when Collapsed */}
        {selectedProject && drawerCollapsed && !fullPageDetail && (
          <div className="hidden lg:flex lg:sticky lg:top-[64px] shrink-0">
            <button
              type="button"
              onClick={() => setDrawerCollapsed(false)}
              title={tx('展开项目详情', 'Expand project detail')}
              className="tactile-press surface-card flex flex-col items-center gap-2 rounded-2xl border border-[#93C5FD] px-2 py-3 text-[#1D4ED8] hover:bg-[#EFF6FF]"
            >
              <ChevronRight className="h-4 w-4 rotate-180" />
              <ProjectPortrait
                name={selectedProject.name}
                slug={selectedProject.slug}
                status={selectedProject.status}
                size="xs"
              />
              <span className="text-[11px] font-bold [writing-mode:vertical-rl]">
                {tx('详情', 'Details')}
              </span>
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
