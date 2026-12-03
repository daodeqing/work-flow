import { useEffect, useId, useMemo, useRef, useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import {
  Archive,
  ArrowUpDown,
  Bot,
  Check,
  CheckCircle2,
  CheckSquare,
  ChevronDown,
  ChevronLeft,
  ChevronUp,
  Circle,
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
  Play,
  Plus,
  Radar,
  RefreshCw,
  Search,
  Send,
  Star,
  Tag,
  Trash2,
  X,
} from '../assets/work-flow-action-icons';
import { motion } from 'motion/react';
import { hubApi, invokeNativeTauri, isNativeTauriRuntime, openExternalUrl } from '../api/client';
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
import { Button, IconButton, MorphButton, OdometerNumber, StretchToggle } from '../components/ui/Button';
import { EmptyState } from '../components/ui/EmptyState';
import { FormField } from '../components/ui/FormField';
import { Skeleton, SkeletonCard } from '../components/ui/Skeleton';
import {
  SPRING_CARD_LAYOUT,
  SPRING_DRAWER_TRANSITION,
} from '../components/ui/motion';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import { loadSavedBoardFilters, saveBoardFilters } from '../lib/uiPrefs';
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
  ProjectVerificationsResponse,
  VerificationKind,
  VerificationStatus,
} from '../types/api';
import {
  buildProjectDisambiguationMap,
  resolveProjectClientBadges,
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
const EXTERNAL_ICON_LINK = 'inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-[#2450C1] hover:bg-[#EBF2FF] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[#2B62D6]';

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
  const controlPrefix = useId();
  const initialFiltersRef = useRef<ReturnType<typeof loadSavedBoardFilters> | null>(null);
  if (initialFiltersRef.current === null) {
    initialFiltersRef.current = loadSavedBoardFilters();
  }
  const [statusFilter, setStatusFilter] = useState<'all' | ProjectStatus>(
    () => initialFiltersRef.current?.statusFilter ?? 'all',
  );
  const [sortMode, setSortMode] = useState<ProjectSortMode>(
    () => initialFiltersRef.current?.sortMode ?? 'smart',
  );
  const [stalledOnly, setStalledOnly] = useState(
    () => initialFiltersRef.current?.stalledOnly ?? false,
  );
  const [search, setSearch] = useState('');
  const [showCreate, setShowCreate] = useState(false);

  useEffect(() => {
    saveBoardFilters({ statusFilter, sortMode, stalledOnly });
  }, [statusFilter, sortMode, stalledOnly]);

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
  const detailBurstTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (detailBurstTimerRef.current !== null) {
        window.clearTimeout(detailBurstTimerRef.current);
        detailBurstTimerRef.current = null;
      }
    };
  }, []);

  const newNameInputRef = useRef<HTMLInputElement>(null);
  const newProjectTriggerRef = useRef<HTMLButtonElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const milestoneInputRef = useRef<HTMLInputElement>(null);
  const quickIdeaInputRef = useRef<HTMLInputElement>(null);
  const handoffInputRef = useRef<HTMLTextAreaElement>(null);
  const { triggerError, clearError, clearAll, fieldClass, errorMessage } = useFieldShake<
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
  const [detailVerifications, setDetailVerifications] =
    useState<ProjectVerificationsResponse | null>(null);
  const [expandedVerifIds, setExpandedVerifIds] = useState<Set<string>>(() => new Set());
  const [verifKind, setVerifKind] = useState<VerificationKind>('host_test');
  const [verifStatus, setVerifStatus] = useState<VerificationStatus>('pass');
  const [verifSummaryDraft, setVerifSummaryDraft] = useState('');
  const [verifCommandDraft, setVerifCommandDraft] = useState('');
  const [verifShaDraft, setVerifShaDraft] = useState('');
  const [savingVerif, setSavingVerif] = useState(false);
  const [expandedBoardIdeaIds, setExpandedBoardIdeaIds] = useState<Set<string>>(() => new Set());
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
  const [handoffBranchDraft, setHandoffBranchDraft] = useState('');
  const [handoffTestCmdDraft, setHandoffTestCmdDraft] = useState('');
  const [handoffTestResDraft, setHandoffTestResDraft] = useState('');
  const [handoffCtxOpen, setHandoffCtxOpen] = useState(false);
  const [resumingProject, setResumingProject] = useState(false);
  const [savingHandoff, setSavingHandoff] = useState(false);

  useEffect(() => {
    if (showCreate) newNameInputRef.current?.focus();
  }, [showCreate]);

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
      setDetailVerifications(null);
      setWorktrees([]);
      setFullPageDetail(false);
      setHandoffBranchDraft('');
      setHandoffTestCmdDraft('');
      setHandoffTestResDraft('');
      setHandoffCtxOpen(false);
      return;
    }

    let active = true;
    setAchievementFilter('all');
    setBreakdownOpen(false);
    setExpandedVerifIds(new Set());
    setExpandedBoardIdeaIds(new Set());
    setVerifShaDraft('');
    setVerifCommandDraft('');
    setVerifSummaryDraft('');
    setHandoffBranchDraft(selectedProject.latest_session?.git_branch ?? '');
    setHandoffTestCmdDraft('');
    setHandoffTestResDraft('');
    setGhPickerOpen(false);
    setExpandedPrNum(null);
    setPrDetailCache({});
    setProgressLoading(true);

    Promise.all([
      hubApi.getProjectAnalytics(selectedProject.id),
      hubApi.getProjectProgress(selectedProject.id).catch(() => null),
      intelligenceApi.getProjectWorktrees(selectedProject.id).catch(() => []),
      hubApi.getProjectVerifications(selectedProject.id).catch(() => null),
    ])
      .then(([analytics, progress, wts, verifs]) => {
        if (!active) return;
        setDetailAnalytics(analytics);
        setDetailProgress(progress);
        if (progress?.summary.git.branch) {
          setHandoffBranchDraft((prev) => prev || progress.summary.git.branch || '');
        }
        setWorktrees(wts);
        setDetailVerifications(verifs);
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
      newNameInputRef.current?.focus();
    } finally {
      setCreating(false);
    }
  };

  const handleStatusChange = async (project: ProjectDto, status: ProjectStatus) => {
    if (selectedProject?.id === project.id) {
      setDetailBurst(true);
      if (detailBurstTimerRef.current !== null) {
        window.clearTimeout(detailBurstTimerRef.current);
      }
      detailBurstTimerRef.current = window.setTimeout(() => {
        detailBurstTimerRef.current = null;
        setDetailBurst(false);
      }, 450);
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
      quickIdeaInputRef.current?.focus();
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
      const [next, verifs] = await Promise.all([
        hubApi.getProjectProgress(projectId, { refresh }),
        hubApi.getProjectVerifications(projectId).catch(() => null),
      ]);
      setDetailProgress(next);
      if (verifs) setDetailVerifications(verifs);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('加载进度失败', 'Failed to load progress'));
    } finally {
      setProgressLoading(false);
    }
  };

  const handleCopyBoardIdea = async (idea: IdeaDto, withContext: boolean) => {
    const title = idea.title.trim();
    const body = idea.body.trim();
    const raw =
      !body || body === title
        ? title || body
        : title && body.startsWith(title)
          ? body
          : title
            ? `${title}\n\n${body}`
            : body;
    let payload = raw;
    if (withContext && selectedProject) {
      const meta: string[] = [`${tx('项目', 'Project')}: ${selectedProject.name}`];
      if (selectedProject.local_path) {
        meta.push(`${tx('目录', 'Dir')}: ${selectedProject.local_path}`);
      }
      if (selectedProject.next_action) {
        meta.push(`${tx('验收 / 下一步', 'Next / Criteria')}: ${selectedProject.next_action}`);
      }
      if (idea.tags.length > 0) {
        meta.push(`${tx('标签', 'Tags')}: ${idea.tags.map((t) => `#${t}`).join(' ')}`);
      }
      payload = `${meta.join('\n')}\n---\n${raw}`;
    }
    try {
      await navigator.clipboard.writeText(payload);
      onNotice(
        withContext
          ? tx('已连同项目背景复制', 'Copied with context')
          : tx('已复制原文', 'Copied raw idea'),
      );
    } catch {
      toast.error(tx('复制失败', 'Copy failed'));
    }
  };

  const handleRecordVerification = async (e: FormEvent) => {
    e.preventDefault();
    if (!selectedProject || savingVerif) return;
    setSavingVerif(true);
    try {
      await hubApi.recordProjectVerification(selectedProject.id, {
        commit_sha: verifShaDraft.trim() || undefined,
        check_kind: verifKind,
        status: verifStatus,
        command: verifCommandDraft.trim() || undefined,
        summary: verifSummaryDraft.trim() || undefined,
        source: 'manual',
      });
      setVerifSummaryDraft('');
      setVerifCommandDraft('');
      const refreshed = await hubApi.getProjectVerifications(selectedProject.id).catch(() => null);
      if (refreshed) setDetailVerifications(refreshed);
      onNotice(tx('已记录提交验证结果', 'Verification recorded'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('记录验证失败', 'Failed to record verification'));
    } finally {
      setSavingVerif(false);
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
      milestoneInputRef.current?.focus();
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

  const buildFallbackHandoffText = (project: ProjectDto) => {
    const ls = project.latest_session;
    const branch =
      ls?.git_branch ||
      detailVerifications?.current_branch ||
      detailProgress?.summary.git.branch ||
      null;
    const lastTestVerif = detailVerifications?.groups?.[0]?.checks?.[0];
    return [
      `# ${project.name} (${project.slug})`,
      project.local_path ? `目录: ${project.local_path}` : '',
      branch ? `分支: ${branch}` : '',
      ls ? `最近会话: ${ls.client} (${ls.external_session_id})` : '',
      ls?.cd_resume_command ? `恢复命令: ${ls.cd_resume_command}` : '',
      project.next_action ? `下一步: ${project.next_action}` : '',
      lastTestVerif
        ? `最近验证: ${lastTestVerif.check_kind} -> ${lastTestVerif.status}${lastTestVerif.command ? ` (${lastTestVerif.command})` : ''}`
        : '',
      project.latest_handoff_summary
        ? `上次停在:\n${project.latest_handoff_summary}`
        : '',
    ]
      .filter(Boolean)
      .join('\n');
  };

  const handleContinueProject = async (project: ProjectDto, copyOnly = false) => {
    if (resumingProject) return;
    setResumingProject(true);
    try {
      const ls = project.latest_session;
      if (!copyOnly && isNativeTauriRuntime() && ls?.can_direct_resume) {
        try {
          await invokeNativeTauri('advisor_launch_session_resume', {
            client: ls.client,
            sessionId: ls.external_session_id,
            workspacePath: project.local_path ?? null,
          });
          onNotice(tx(`已打开终端恢复 ${ls.client} 会话`, `Resumed ${ls.client} session`));
          return;
        } catch (err) {
          const fallback =
            ls.cd_resume_command || ls.resume_command || buildFallbackHandoffText(project);
          await navigator.clipboard?.writeText(fallback).catch(() => {});
          toast.warning(
            err instanceof Error
              ? tx(`直接恢复失败，已复制恢复命令：${err.message}`, `Launch failed; copied command: ${err.message}`)
              : tx('直接恢复失败，已复制恢复命令', 'Launch failed; copied resume command'),
          );
          return;
        }
      }
      const capsule = await hubApi.getProjectCapsule(project.id).catch(() => null);
      const payload = [
        ls?.cd_resume_command ? `# 终端恢复命令\n${ls.cd_resume_command}` : '',
        capsule?.capsule_text || buildFallbackHandoffText(project),
      ]
        .filter(Boolean)
        .join('\n\n');
      await navigator.clipboard.writeText(payload);
      onNotice(tx('已复制交接摘要与恢复命令', 'Copied handoff summary'));
    } catch {
      toast.error(tx('复制交接失败', 'Failed to copy handoff'));
    } finally {
      setResumingProject(false);
    }
  };

  const handleCopyOpenMilestones = async (project: ProjectDto) => {
    const openItems = (detailProgress?.milestones ?? []).filter((m) => m.status !== 'done');
    if (openItems.length === 0) {
      onNotice(tx('当前没有未完成的里程碑', 'No open milestones'));
      return;
    }
    const text = [
      `# ${project.name} ${tx('未完成里程碑', 'Open Milestones')} (${openItems.length})`,
      ...openItems.map((m) => `- [ ] ${m.title}`),
    ].join('\n');
    try {
      await navigator.clipboard.writeText(text);
      onNotice(tx(`已复制 ${openItems.length} 项未完成里程碑`, `Copied ${openItems.length} open milestones`));
    } catch {
      toast.error(tx('复制失败', 'Copy failed'));
    }
  };

  const handleQuickHandoff = async (e: FormEvent) => {
    e.preventDefault();
    if (!selectedProject || savingHandoff) return;
    const rawLines = handoffNote
      .split('\n')
      .map((s) => s.trim())
      .filter(Boolean);
    if (rawLines.length === 0) {
      const msg = tx('请输入进展要点', 'Progress note is required');
      triggerError('handoff', msg);
      handoffInputRef.current?.focus();
      return;
    }
    // Backend handoff_update enforces strictly 3..=5 summary lines
    const summaryLines =
      rawLines.length > 5
        ? [...rawLines.slice(0, 4), rawLines.slice(4).join('；')]
        : [...rawLines];
    const padCandidates = [
      nextActionDraft.trim() || selectedProject.next_action
        ? `下一步：${nextActionDraft.trim() || selectedProject.next_action}`
        : `状态：${statusLabel(selectedProject.status)}`,
      handoffBranchDraft.trim()
        ? `当前分支：${handoffBranchDraft.trim()}`
        : `记录客户端：${handoffClient}`,
      `项目目录：${selectedProject.local_path || selectedProject.slug}`,
    ];
    for (const pad of padCandidates) {
      if (summaryLines.length >= 3) break;
      summaryLines.push(pad);
    }
    const hasCtx =
      handoffBranchDraft.trim() ||
      handoffTestCmdDraft.trim() ||
      handoffTestResDraft.trim();

    setSavingHandoff(true);
    clearError('handoff');
    try {
      await hubApi.createHandoff({
        project_slug_or_path: selectedProject.slug,
        summary_lines: summaryLines.slice(0, 5),
        client_source: handoffClient,
        next_action: nextActionDraft.trim() || undefined,
        ...(hasCtx
          ? {
              context: {
                branch: handoffBranchDraft.trim() || undefined,
                last_test_command: handoffTestCmdDraft.trim() || undefined,
                last_test_result: handoffTestResDraft.trim() || undefined,
                session_id: selectedProject.latest_session?.external_session_id || undefined,
                client: handoffClient,
              },
            }
          : {}),
      });
      setHandoffNote('');
      setHandoffTestCmdDraft('');
      setHandoffTestResDraft('');
      onNotice(tx('阶段进展已记录', 'Progress note recorded'));
      onRefresh();
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('记录进展失败', 'Failed to save note');
      triggerError('handoff', msg);
      handoffInputRef.current?.focus();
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
    const sources = resolveProjectClientBadges(project);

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
                return (
                  <Button
                    key={st}
                    size="xs"
                    aria-pressed={active}
                    onClick={() => void handleStatusChange(project, st)}
                    leadingIcon={<StatusAnimatedIcon status={st} size="xs" />}
                  >
                    {statusLabel(st)}
                  </Button>
                );
              })}
            </div>
          </div>

          {/* Quick Actions Bar */}
          <div className="py-4 space-y-2.5">
            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                data-testid="detail-continue-dev-btn"
                variant="primary"
                size="xs"
                loading={resumingProject}
                title={
                  project.latest_session?.can_direct_resume
                    ? tx('直接打开终端继续上次客户端会话', 'Resume last client session in terminal')
                    : tx('复制交接摘要与目录命令到剪贴板', 'Copy handoff summary & folder command')
                }
                leadingIcon={<Play className="h-3.5 w-3.5" />}
                onClick={() => void handleContinueProject(project, false)}
              >
                {tx('继续开发', 'Continue')}
              </Button>
              <Button
                data-testid="detail-copy-handoff-btn"
                variant="secondary"
                size="xs"
                title={tx('复制含目录、分支、上次测试与下一步的交接摘要', 'Copy handoff summary for switching clients')}
                leadingIcon={<Copy className="h-3.5 w-3.5 text-[#475569]" />}
                onClick={() => void handleContinueProject(project, true)}
              >
                {tx('复制交接', 'Handoff')}
              </Button>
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
                  title={tx('查看或绑定该项目的 AI 工作流', 'Configure or view AI workflows for this project')}
                  leadingIcon={<GitBranch className="h-3.5 w-3.5 text-[#059669]" />}
                  onClick={() => onOpenPipeline(project)}
                >
                  {tx('工作流', 'Workflows')}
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

            {(project.latest_session || project.next_action || project.latest_handoff_summary) && (
              <div
                data-testid="detail-last-stopped-card"
                className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2 text-[12px] space-y-1"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-semibold text-[#334155]">
                    {tx('上次开发断点', 'Last Stopped')}
                  </span>
                  <div className="flex flex-wrap items-center gap-1.5">
                    {project.latest_session && (
                      <ClientSourceBadge source={project.latest_session.client} compact />
                    )}
                    {project.latest_session?.git_branch && (
                      <span className="inline-flex items-center gap-1 rounded bg-white border border-[#E2E8F0] px-1.5 py-0.5 font-mono text-[10.5px] text-[#334155]">
                        <GitBranch className="h-2.5 w-2.5 text-[#2563EB]" />
                        <span>{project.latest_session.git_branch}</span>
                      </span>
                    )}
                    {project.latest_session?.can_direct_resume && (
                      <span className="rounded bg-[#ECFDF5] border border-[#A7F3D0] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#047857]">
                        {tx('支持恢复原会话', 'Direct resume')}
                      </span>
                    )}
                  </div>
                </div>
                <div className="text-[#475569] whitespace-pre-wrap break-words">
                  {project.latest_session?.title ||
                    project.latest_handoff_summary ||
                    project.next_action}
                </div>
                {project.latest_session?.cd_resume_command && (
                  <div className="rounded bg-white border border-[#E2E8F0] px-2 py-1 font-mono text-[10.5px] text-[#334155] truncate">
                    {project.latest_session.cd_resume_command}
                  </div>
                )}
              </div>
            )}
          </div>

          {/* Local Path & Client Sources */}
          <div className="py-4 space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-1.5">
                {sources.map((item) => (
                  <ClientSourceBadge
                    key={`${item.source}-${item.label ?? ''}`}
                    source={item.source}
                    label={item.label}
                    compact
                  />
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
                title={tx('为该分支创建的独立本地副本文件夹 (git worktree)', 'Isolated local folder for this branch (git worktree)')}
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
                      <span
                        title={tx('未提交改动文件数', 'Uncommitted changed files')}
                        className="rounded bg-[#FFFBEB] px-1 text-[10px] font-semibold text-[#B45309] tabular-nums"
                      >
                        {wt.changed_files}
                      </span>
                    )}
                    <Button
                      size="xs"
                      variant="ghost"
                      leadingIcon={<FolderOpen />}
                      title={tx('在系统文件管理器中打开此工作副本文件夹', 'Open this isolated branch folder')}
                      onClick={() =>
                        void intelligenceApi
                          .openProjectWorktree(project.id, wt.path)
                          .then(() => onNotice(tx('已打开工作副本目录', 'Opened worktree folder')))
                          .catch((err) =>
                            onNotice(err instanceof Error ? err.message : tx('打开失败', 'Open failed')),
                          )
                      }
                    >
                      {tx('打开', 'Open')}
                    </Button>
                    {!wt.is_main && (
                      <IconButton
                        size="xs"
                        label={tx('复制清理命令', 'Copy remove command')}
                        icon={<Copy />}
                        onClick={() =>
                          void navigator.clipboard
                            ?.writeText(`git worktree remove "${wt.path}"`)
                            .then(() => onNotice(tx('已复制清理命令', 'Copied prune cmd')))
                        }
                      />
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
                        aria-expanded={ghPickerOpen}
                        aria-controls={ghPickerOpen ? `${controlPrefix}-github-picker` : undefined}
                        variant="secondary"
                        size="xs"
                        onClick={() => void handleToggleGhPicker()}
                      >
                        {effectiveRepo ? tx('更换仓库', 'Change') : tx('关联仓库', 'Link')}
                      </Button>
                    </div>
                  </div>

                  {ghPickerOpen && (
                    <div
                      id={`${controlPrefix}-github-picker`}
                      data-testid="detail-github-picker"
                      className="panel-enter rounded-xl border border-[#CBD5E1] bg-[#FAFBFD] p-3 space-y-2"
                    >
                      <div className="flex items-center gap-1.5">
                        <input
                          type="text"
                          aria-label={tx('GitHub 仓库', 'GitHub repository')}
                          value={ghManualInput || ghRepoSearch}
                          onChange={(e) => {
                            setGhRepoSearch(e.target.value);
                            setGhManualInput(e.target.value);
                          }}
                          placeholder="owner/repo"
                          className="wf-input min-w-0 flex-1 font-mono text-xs"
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
                            {tx('取消关联', 'Unlink')}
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
                            <Button
                              key={repo.full_name}
                              size="xs"
                              variant="ghost"
                              onClick={() => void handleBindGitHubRepo(repo.full_name)}
                              className="w-full justify-between gap-2 rounded-none text-left"
                            >
                              <span className="font-mono font-medium text-[#0F172A] truncate">
                                {repo.full_name}
                              </span>
                              <span className="text-[11px] text-[#526074] shrink-0">
                                {repo.language || (repo.private ? 'Private' : 'Public')}
                              </span>
                            </Button>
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
            <FormField label={tx('下一步行动', 'Next action')}>
              {(attributes) => (
                <div className="flex items-center gap-2">
                  <input
                    {...attributes}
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
                    className="wf-input min-w-0 flex-1"
                  />
                  <MorphButton
                    variant="primary"
                    disabled={!nextActionDirty}
                    idleLabel={tx('保存', 'Save')}
                    loadingLabel={tx('保存中', 'Saving...')}
                    successLabel={tx('已保存', 'Saved')}
                    onAction={handleSaveNextAction}
                  />
                </div>
              )}
            </FormField>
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
                {(detailProgress?.milestones.some((m) => m.status !== 'done') ?? false) && (
                  <Button
                    size="xs"
                    variant="subtle"
                    leadingIcon={<Copy />}
                    data-testid="detail-copy-open-milestones-btn"
                    title={tx('复制未完成的里程碑列表', 'Copy open milestones checklist')}
                    onClick={() => void handleCopyOpenMilestones(project)}
                  >
                    {tx('复制未完成', 'Copy Open')}
                  </Button>
                )}
                {detailProgress && (
                  <Button
                    size="xs"
                    variant="subtle"
                    leadingIcon={<Info />}
                    aria-expanded={breakdownOpen}
                    aria-controls={breakdownOpen ? `${controlPrefix}-progress` : undefined}
                    data-testid="detail-progress-rule-btn"
                    title={tx('查看阶段依据与按提交记录验证状态', 'See rule breakdown and per-commit verifications')}
                    onClick={() => setBreakdownOpen((v) => !v)}
                  >
                    {tx('依据', 'Rule')}
                  </Button>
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

                {breakdownOpen && detailProgress && (
                  <div
                    id={`${controlPrefix}-progress`}
                    data-testid="detail-progress-breakdown"
                    className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-3 text-[12px]"
                  >
                    {detailProgress.summary.progress_breakdown &&
                      detailProgress.summary.progress_breakdown.length > 0 && (
                        <div className="space-y-2">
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

                    {/* Per-Commit Verification Evidence (Wave 1 Top #5) */}
                    <div
                      data-testid="detail-commit-verifications"
                      className="border-t border-[#E3E8F0] pt-2.5 space-y-2"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="font-semibold text-[#0F172A]">
                          {tx('按提交验证记录', 'Per-Commit Verifications')}
                        </span>
                        {detailVerifications?.current_head_sha && (
                          <span className="font-mono text-[11px] text-[#475569]">
                            HEAD {detailVerifications.current_head_sha.slice(0, 7)}
                            {detailVerifications.current_branch
                              ? ` · ${detailVerifications.current_branch}`
                              : ''}
                          </span>
                        )}
                      </div>

                      {detailVerifications && detailVerifications.groups.length > 0 ? (
                        <div className="space-y-2">
                          {detailVerifications.groups.slice(0, 5).map((grp) => {
                            const overallCls =
                              grp.overall_status === 'pass'
                                ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                                : grp.overall_status === 'fail'
                                  ? 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]'
                                  : grp.overall_status === 'running'
                                    ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
                                    : 'border-[#E2E8F0] bg-[#F8FAFC] text-[#475569]';
                            const overallText =
                              grp.overall_status === 'pass'
                                ? tx('全部通过', 'All Passed')
                                : grp.overall_status === 'fail'
                                  ? tx('存在失败', 'Has Failure')
                                  : grp.overall_status === 'running'
                                    ? tx('运行中', 'Running')
                                    : tx('已跳过', 'Skipped');

                            return (
                              <div
                                key={grp.commit_sha}
                                className="rounded-lg border border-[#E2E8F0] bg-white p-2.5 space-y-1.5"
                              >
                                <div className="flex flex-wrap items-center justify-between gap-1.5">
                                  <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                                    <span className="font-mono text-[11.5px] font-semibold text-[#0F172A]">
                                      {grp.commit_short}
                                    </span>
                                    {grp.is_current_head && (
                                      <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[10px] font-semibold text-[#1D4ED8]">
                                        {tx('当前版本', 'HEAD')}
                                      </span>
                                    )}
                                    {grp.is_stale_sha && (
                                      <span className="rounded bg-[#FFFBEB] px-1.5 py-0.5 text-[10px] font-semibold text-[#B45309]">
                                        {tx('提交已重写', 'Rewritten')}
                                      </span>
                                    )}
                                    {grp.branch && (
                                      <span className="text-[11px] text-[#64748B] truncate max-w-[120px]">
                                        {grp.branch}
                                      </span>
                                    )}
                                  </div>
                                  <span
                                    className={`rounded-full border px-2 py-0.5 text-[10.5px] font-semibold ${overallCls}`}
                                  >
                                    {overallText}
                                  </span>
                                </div>

                                <div className="space-y-1">
                                  {grp.checks.map((chk) => {
                                    const kindText =
                                      chk.check_kind === 'build'
                                        ? tx('构建', 'Build')
                                        : chk.check_kind === 'test'
                                          ? tx('单测', 'Unit Test')
                                          : chk.check_kind === 'lint'
                                            ? tx('静态检查', 'Lint')
                                            : chk.check_kind === 'host_test'
                                              ? tx('宿主实测', 'Host Test')
                                              : chk.check_kind === 'ci'
                                                ? 'CI'
                                                : tx('验证', 'Custom');
                                    const statusText =
                                      chk.status === 'pass'
                                        ? tx('通过', 'Pass')
                                        : chk.status === 'fail'
                                          ? tx('失败', 'Fail')
                                          : chk.status === 'running'
                                            ? tx('运行中', 'Running')
                                            : tx('跳过', 'Skipped');
                                    const pillCls =
                                      chk.status === 'pass'
                                        ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                                        : chk.status === 'fail'
                                          ? 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]'
                                          : chk.status === 'running'
                                            ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
                                            : 'border-[#E2E8F0] bg-[#F8FAFC] text-[#475569]';
                                    const isExp = expandedVerifIds.has(chk.id);
                                    return (
                                      <div key={chk.id} className="space-y-1 text-[11px]">
                                        <div className="flex flex-wrap items-center justify-between gap-1.5">
                                          <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                                            <span className={`rounded border px-1.5 py-0.5 font-semibold ${pillCls}`}>
                                              {kindText}{chk.label && chk.label !== kindText ? `·${chk.label}` : ''} {statusText}
                                            </span>
                                            {chk.command && (
                                              <code className="font-mono text-[10.5px] text-[#475569] truncate max-w-[180px]">
                                                {chk.command}
                                              </code>
                                            )}
                                            {chk.summary && (
                                              <span className="text-[#334155] truncate max-w-[200px]">
                                                {chk.summary}
                                              </span>
                                            )}
                                          </div>
                                          <div className="flex items-center gap-1.5 shrink-0">
                                            {chk.log_excerpt && (
                                              <Button
                                                size="xs"
                                                variant="ghost"
                                                aria-expanded={isExp}
                                                aria-controls={isExp ? `${controlPrefix}-check-${chk.id}` : undefined}
                                                onClick={() =>
                                                  setExpandedVerifIds((prev) => {
                                                    const next = new Set(prev);
                                                    if (next.has(chk.id)) next.delete(chk.id);
                                                    else next.add(chk.id);
                                                    return next;
                                                  })
                                                }
                                              >
                                                {isExp ? tx('收起', 'Hide') : tx('日志', 'Log')}
                                              </Button>
                                            )}
                                            {chk.external_url && (
                                              <Button
                                                size="xs"
                                                variant="ghost"
                                                leadingIcon={<ExternalLink />}
                                                aria-label={tx('打开 CI 记录', 'Open CI run')}
                                                onClick={() => void openExternalUrl(chk.external_url!)}
                                              >
                                                CI
                                              </Button>
                                            )}
                                          </div>
                                        </div>
                                        {isExp && chk.log_excerpt && (
                                          <div id={`${controlPrefix}-check-${chk.id}`} className="rounded bg-[#0F172A] px-2.5 py-1.5 font-mono text-[10.5px] text-[#E2E8F0] whitespace-pre-wrap break-all max-h-36 overflow-y-auto">
                                            {chk.log_excerpt}
                                          </div>
                                        )}
                                      </div>
                                    );
                                  })}
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      ) : (
                        <div className="text-[11px] text-[#64748B]">
                          {tx(
                            '暂无按提交记录的验证证据，可在下方快速登记构建/单测/宿主实测状态。',
                            'No commit verification records yet; log build, unit test, or host test status below.',
                          )}
                        </div>
                      )}

                      <form
                        noValidate
                        onSubmit={handleRecordVerification}
                        className="flex flex-wrap items-center gap-1.5 pt-1"
                      >
                        <select
                          aria-label={tx('验证类型', 'Check kind')}
                          value={verifKind}
                          onChange={(e) => setVerifKind(e.target.value as VerificationKind)}
                          className="wf-input w-auto min-h-7 px-2 py-1 text-xs"
                        >
                          <option value="build">{tx('构建', 'Build')}</option>
                          <option value="test">{tx('单测', 'Test')}</option>
                          <option value="lint">{tx('检查', 'Lint')}</option>
                          <option value="host_test">{tx('宿主实测', 'Host Test')}</option>
                          <option value="custom">{tx('其他', 'Custom')}</option>
                        </select>
                        <select
                          aria-label={tx('验证结果', 'Check status')}
                          value={verifStatus}
                          onChange={(e) => setVerifStatus(e.target.value as VerificationStatus)}
                          className="wf-input w-auto min-h-7 px-2 py-1 text-xs"
                        >
                          <option value="pass">{tx('通过', 'Pass')}</option>
                          <option value="fail">{tx('失败', 'Fail')}</option>
                        </select>
                        <input
                          type="text"
                          aria-label={tx('提交 SHA', 'Commit SHA')}
                          value={verifShaDraft}
                          onChange={(e) => setVerifShaDraft(e.target.value)}
                          placeholder={tx('提交 SHA（留空取 HEAD）', 'SHA (default HEAD)')}
                          className="wf-input w-36 min-h-7 px-2 py-1 font-mono text-xs"
                        />
                        <input
                          type="text"
                          aria-label={tx('验证命令', 'Verification command')}
                          value={verifCommandDraft}
                          onChange={(e) => setVerifCommandDraft(e.target.value)}
                          placeholder={tx('命令（可选）', 'Command (opt)')}
                          className="wf-input min-h-7 min-w-32 flex-1 px-2 py-1 text-xs"
                        />
                        <input
                          type="text"
                          aria-label={tx('验证说明', 'Verification summary')}
                          value={verifSummaryDraft}
                          onChange={(e) => setVerifSummaryDraft(e.target.value)}
                          placeholder={tx('现象/说明（可选）', 'Summary (opt)')}
                          className="wf-input min-h-7 min-w-32 flex-1 px-2 py-1 text-xs"
                        />
                        <Button
                          type="submit"
                          data-testid="detail-record-verification-btn"
                          variant="secondary"
                          size="xs"
                          loading={savingVerif}
                        >
                          {tx('记录验证', 'Log')}
                        </Button>
                      </form>
                    </div>
                  </div>
                )}

                {(detailProgress?.milestones.length ?? 0) > 0 ? (
                  <ul className="divide-y divide-[#F1F4F9]">
                    {detailProgress!.milestones.map((ms) => {
                      const isDone = ms.status === 'done';
                      return (
                        <li key={ms.id} className="group flex items-center gap-2 py-2 text-[13px]">
                          <IconButton
                            size="xs"
                            label={tx(`完成里程碑：${ms.title}`, `Complete milestone: ${ms.title}`)}
                            title={isDone ? tx('取消完成', 'Mark todo') : tx('标记完成', 'Mark done')}
                            aria-pressed={isDone}
                            icon={isDone ? <Check /> : <Circle />}
                            onClick={() => void handleToggleMilestone(ms)}
                          />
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
                          <IconButton
                            size="xs"
                            variant="danger"
                            label={tx(`删除里程碑：${ms.title}`, `Delete milestone: ${ms.title}`)}
                            title={tx('删除', 'Delete')}
                            icon={<Trash2 />}
                            onClick={() => void handleDeleteMilestone(ms)}
                          />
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
                        title={tx('一键套用软件研发常见阶段清单', 'Apply software engineering milestone template')}
                        disabled={savingMilestone}
                        onClick={() => void handleApplyTemplate('engineering')}
                      >
                        {tx('研发模板', 'Dev')}
                      </Button>
                      <Button
                        type="button"
                        variant="secondary"
                        size="xs"
                        title={tx('一键套用学术研究/论文阶段清单', 'Apply research & paper milestone template')}
                        disabled={savingMilestone}
                        onClick={() => void handleApplyTemplate('research')}
                      >
                        {tx('论文模板', 'Paper')}
                      </Button>
                      <Button
                        type="button"
                        variant="secondary"
                        size="xs"
                        title={tx('一键套用内容创作阶段清单', 'Apply content creation milestone template')}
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

            <form noValidate onSubmit={handleAddMilestone} className="pt-0.5">
              <FormField label={tx('新增里程碑', 'New milestone')} error={errorMessage('milestone')}>
                {(attributes) => (
                  <div className="flex items-center gap-2">
                    <input
                      {...attributes}
                      ref={milestoneInputRef}
                      type="text"
                      data-testid="detail-milestone-input"
                      value={milestoneTitleDraft}
                      onChange={(e) => {
                        setMilestoneTitleDraft(e.target.value);
                        clearError('milestone');
                      }}
                      placeholder={tx('输入里程碑名称', 'Enter a milestone title')}
                      className={fieldClass('milestone', 'wf-input min-w-0 flex-1')}
                    />
                    <Button
                      type="submit"
                      data-testid="detail-milestone-submit"
                      variant="secondary"
                      loading={savingMilestone}
                      leadingIcon={<Plus />}
                    >
                      {tx('添加', 'Add')}
                    </Button>
                  </div>
                )}
              </FormField>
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

              <Button
                size="xs"
                variant="ghost"
                leadingIcon={<RefreshCw />}
                loading={progressLoading}
                onClick={() => void reloadDetailProgress(project.id, true)}
              >
                {tx('同步', 'Sync')}
              </Button>
            </div>

            <div role="group" aria-label={tx('筛选阶段成果', 'Filter achievements')} className="inline-flex flex-wrap items-center gap-1 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1">
              {(
                [
                  { id: 'all', zh: '全部', en: 'All' },
                  { id: 'pr_open', zh: '待合并 PR', en: 'Open PR' },
                  { id: 'pr_merged', zh: '已合并 PR', en: 'Merged' },
                  { id: 'release', zh: '版本', en: 'Tag' },
                  { id: 'milestone_done', zh: '里程碑', en: 'Stage' },
                  { id: 'feature_commit', zh: '功能', en: 'Feat' },
                ] as const
              ).map((f) => (
                <Button
                  key={f.id}
                  size="xs"
                  variant="ghost"
                  aria-pressed={achievementFilter === f.id}
                  onClick={() => setAchievementFilter(f.id)}
                >
                  {tx(f.zh, f.en)}
                </Button>
              ))}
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
                                aria-label={tx(`打开 GitHub 记录：${ach.title}`, `Open GitHub record: ${ach.title}`)}
                                onClick={(e) => {
                                  e.preventDefault();
                                  if (ach.url) void openExternalUrl(ach.url);
                                }}
                                className={EXTERNAL_ICON_LINK}
                              >
                                <ExternalLink aria-hidden="true" className="h-3.5 w-3.5" />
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
                      <Button
                        key={t.id}
                        size="xs"
                        variant="ghost"
                        aria-pressed={ghSubTab === t.id}
                        onClick={() => setGhSubTab(t.id)}
                      >
                        {t.label}
                      </Button>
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
                                aria-expanded={isExpanded}
                                aria-controls={isExpanded && prDetail ? `${controlPrefix}-pr-${pr.number}` : undefined}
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
                                id={`${controlPrefix}-pr-${pr.number}`}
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
                            aria-label={tx(`打开 GitHub 议题 #${issue.number}`, `Open GitHub issue #${issue.number}`)}
                            onClick={(e) => {
                              e.preventDefault();
                              void openExternalUrl(issue.html_url);
                            }}
                            className={EXTERNAL_ICON_LINK}
                          >
                            <ExternalLink aria-hidden="true" className="h-3.5 w-3.5" />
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
                              aria-label={tx(`打开工作流运行：${run.name}`, `Open workflow run: ${run.name}`)}
                              onClick={(e) => {
                                e.preventDefault();
                                void openExternalUrl(run.html_url);
                              }}
                              className={EXTERNAL_ICON_LINK}
                            >
                              <ExternalLink aria-hidden="true" className="h-3.5 w-3.5" />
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

            <form noValidate onSubmit={handleQuickAddIdea}>
              <FormField label={tx('记录灵感', 'Capture an idea')} error={errorMessage('quickIdea')}>
                {(attributes) => (
                  <div className="flex items-center gap-2">
                    <input
                      {...attributes}
                      ref={quickIdeaInputRef}
                      type="text"
                      data-testid="detail-quick-idea-input"
                      value={quickIdeaTitle}
                      onChange={(e) => {
                        setQuickIdeaTitle(e.target.value);
                        clearError('quickIdea');
                      }}
                      placeholder={tx('输入灵感标题', 'Enter an idea title')}
                      className={fieldClass('quickIdea', 'wf-input min-w-0 flex-1')}
                    />
                    <Button
                      type="submit"
                      data-testid="detail-quick-idea-submit"
                      variant="accent"
                      loading={addingIdea}
                      leadingIcon={<Plus />}
                    >
                      {tx('添加', 'Add')}
                    </Button>
                  </div>
                )}
              </FormField>
            </form>

            {projectIdeas.length === 0 ? (
              <div className="text-[12.5px] text-[#526074] py-1">
                {tx('暂无灵感', 'No ideas')}
              </div>
            ) : (
              <ul className="divide-y divide-[#F1F4F9] max-h-64 overflow-y-auto">
                {projectIdeas.map((idea) => {
                  const done = idea.status === 'archived' || idea.status === 'incubated';
                  const trimmedBody = idea.body.trim();
                  const showBody = trimmedBody.length > 0 && trimmedBody !== idea.title.trim();
                  const isExp = expandedBoardIdeaIds.has(idea.id);
                  return (
                    <li
                      key={idea.id}
                      className="space-y-1.5 py-2 text-[13px]"
                    >
                      <div className="flex flex-wrap items-start justify-between gap-2">
                        <div className="flex min-w-36 flex-1 items-center gap-1.5">
                          <IconButton
                            size="xs"
                            label={tx(`归档灵感：${idea.title}`, `Archive idea: ${idea.title}`)}
                            title={done ? tx('恢复', 'Restore') : tx('归档', 'Archive')}
                            aria-pressed={done}
                            icon={done ? <CheckCircle2 /> : <Circle />}
                            onClick={() => void handleToggleIdeaDone(idea)}
                          />
                          <span
                            className={`min-w-0 flex-1 break-words strike-label ${
                              done ? 'strike-label--done' : 'text-[#0F172A] font-medium'
                            }`}
                          >
                            {idea.title}
                          </span>
                        </div>
                        <div className="flex flex-wrap items-center gap-1">
                          <Button
                            size="xs"
                            variant="subtle"
                            leadingIcon={<Copy />}
                            onClick={() => void handleCopyBoardIdea(idea, false)}
                          >
                            {tx('复制原文', 'Copy Raw')}
                          </Button>
                          <Button
                            size="xs"
                            variant="subtle"
                            onClick={() => void handleCopyBoardIdea(idea, true)}
                          >
                            {tx('带背景复制', 'Copy with context')}
                          </Button>
                          {showBody && (
                            <IconButton
                              size="xs"
                              label={isExp ? tx('收起灵感正文', 'Hide idea text') : tx('展开灵感正文', 'Expand idea text')}
                              icon={isExp ? <ChevronUp /> : <ChevronDown />}
                              aria-expanded={isExp}
                              aria-controls={isExp ? `${controlPrefix}-idea-${idea.id}` : undefined}
                              onClick={() =>
                                setExpandedBoardIdeaIds((prev) => {
                                  const next = new Set(prev);
                                  if (next.has(idea.id)) next.delete(idea.id);
                                  else next.add(idea.id);
                                  return next;
                                })
                              }
                            />
                          )}
                        </div>
                      </div>
                      {isExp && showBody && (
                        <div id={`${controlPrefix}-idea-${idea.id}`} className="ml-6 rounded-lg border border-[#E2E8F0] bg-[#FAFBFD] px-2.5 py-1.5 text-[12px] leading-relaxed text-[#334155] whitespace-pre-wrap break-words">
                          {trimmedBody}
                        </div>
                      )}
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
              <div className="space-y-0.5">
                <span className="text-[13px] font-semibold text-[#0F172A] block">
                  {tx('进展交接记录', 'Progress Handoff')}
                </span>
                <div className="text-[11px] text-[#64748B]">
                  {tx('建议写 3–5 行交接要点（换行分条；单行将自动补全状态与目录）', 'Suggest 3-5 lines (single line auto-padded)')}
                </div>
              </div>
              <select
                aria-label={tx('来源客户端', 'Client source')}
                value={handoffClient}
                onChange={(e) => setHandoffClient(e.target.value as ClientSource)}
                className="wf-input w-auto min-h-8 px-2 py-1 text-xs font-medium"
              >
                <option value="antigravity">Antigravity</option>
                <option value="codex">Codex</option>
                <option value="claude">Claude</option>
                <option value="t3">T3</option>
              </select>
            </div>
            <FormField label={tx('交接内容', 'Handoff notes')} error={errorMessage('handoff')}>
              {(attributes) => (
                <textarea
                  {...attributes}
                  ref={handoffInputRef}
                  rows={3}
                  data-testid="detail-handoff-input"
                  value={handoffNote}
                  onChange={(e) => {
                    setHandoffNote(e.target.value);
                    clearError('handoff');
                  }}
                  placeholder={tx('1. 本次完成了什么\n2. 验证命令与结果\n3. 下一步停在哪里 / 待办…', '1. Done\n2. Test result\n3. Next step...')}
                  className={fieldClass('handoff', 'wf-input')}
                />
              )}
            </FormField>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <Button
                size="xs"
                variant="ghost"
                aria-expanded={handoffCtxOpen}
                aria-controls={handoffCtxOpen ? `${controlPrefix}-handoff` : undefined}
                leadingIcon={<GitBranch />}
                onClick={() => setHandoffCtxOpen((v) => !v)}
              >
                {tx('分支与测试结果', 'Branch and test results')}
              </Button>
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
            {handoffCtxOpen && (
              <div id={`${controlPrefix}-handoff`} className="grid grid-cols-1 gap-2 rounded-lg border border-[#E2E8F0] bg-[#FAFBFD] p-2 sm:grid-cols-3">
                <FormField label={tx('分支', 'Branch')}>
                  {(attributes) => (
                    <input
                      {...attributes}
                      type="text"
                      value={handoffBranchDraft}
                      onChange={(e) => setHandoffBranchDraft(e.target.value)}
                      placeholder="feat/example"
                      className="wf-input font-mono text-xs"
                    />
                  )}
                </FormField>
                <FormField label={tx('测试命令', 'Test command')}>
                  {(attributes) => (
                    <input
                      {...attributes}
                      type="text"
                      value={handoffTestCmdDraft}
                      onChange={(e) => setHandoffTestCmdDraft(e.target.value)}
                      className="wf-input font-mono text-xs"
                    />
                  )}
                </FormField>
                <FormField label={tx('测试结果', 'Test result')}>
                  {(attributes) => (
                    <input
                      {...attributes}
                      type="text"
                      value={handoffTestResDraft}
                      onChange={(e) => setHandoffTestResDraft(e.target.value)}
                      className="wf-input text-xs"
                    />
                  )}
                </FormField>
              </div>
            )}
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
            <Button
              size="sm"
              variant="subtle"
              leadingIcon={<ChevronLeft />}
              data-testid="expand-detail-btn"
              onClick={() => setDrawerCollapsed(false)}
            >
              <span title={selectedProject.name} className="max-w-[110px] truncate">
                {selectedProject.name}
              </span>
              <span>{tx('详情', 'Details')}</span>
            </Button>
          )}

          {projects.length > 0 && (
            <Button
              data-testid="board-batch-toggle"
              variant={batchMode ? 'accent' : 'secondary'}
              aria-pressed={batchMode}
              size="sm"
              leadingIcon={<CheckSquare className="h-3.5 w-3.5" />}
              onClick={() => {
                setBatchMode((v) => !v);
                setBatchIds(new Set());
              }}
            >
              {batchMode ? tx('完成', 'Done') : tx('批量整理', 'Organize')}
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
            ref={newProjectTriggerRef}
            data-testid="board-new-project-btn"
            variant="primary"
            aria-expanded={showCreate}
            aria-controls={showCreate ? `${controlPrefix}-new-project` : undefined}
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
          id={`${controlPrefix}-new-project`}
          noValidate
          data-testid="board-create-project-form"
          onSubmit={handleCreateProject}
          className="panel-enter surface-card rounded-2xl p-5 space-y-3.5"
        >
          <div className="grid grid-cols-1 items-start gap-3 sm:grid-cols-2 lg:grid-cols-5">
            <FormField label={tx('项目名称', 'Project name')} error={errorMessage('newName')}>
              {(attributes) => (
                <input
                  {...attributes}
                  ref={newNameInputRef}
                  type="text"
                  data-testid="board-create-project-name"
                  value={newName}
                  onChange={(e) => {
                    setNewName(e.target.value);
                    clearError('newName');
                  }}
                  className={fieldClass('newName', 'wf-input')}
                />
              )}
            </FormField>
            <FormField label={tx('初始状态', 'Initial status')}>
              {(attributes) => (
                <select
                  {...attributes}
                  value={newStatus}
                  onChange={(e) => setNewStatus(e.target.value as ProjectStatus)}
                  className="wf-input"
                >
                  {STATUS_KEYS.map((st) => (
                    <option key={st} value={st}>
                      {statusLabel(st)}
                    </option>
                  ))}
                </select>
              )}
            </FormField>
            <FormField label={tx('本地目录（选填）', 'Local folder (optional)')}>
              {(attributes) => (
                <input {...attributes} type="text" value={newPath} onChange={(e) => setNewPath(e.target.value)} className="wf-input" />
              )}
            </FormField>
            <FormField label={tx('下一步', 'Next action')}>
              {(attributes) => (
                <input {...attributes} type="text" value={newNext} onChange={(e) => setNewNext(e.target.value)} className="wf-input" />
              )}
            </FormField>
            <FormField label={tx('描述', 'Description')}>
              {(attributes) => (
                <input {...attributes} type="text" value={newDesc} onChange={(e) => setNewDesc(e.target.value)} className="wf-input" />
              )}
            </FormField>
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
                newProjectTriggerRef.current?.focus();
              }}
            >
              {tx('取消', 'Cancel')}
            </Button>
          </div>
        </form>
      )}

      {/* Compact Filter + Smart Sort Bar */}
      <div className="flex flex-col gap-3 xl:flex-row xl:flex-wrap xl:items-center xl:justify-between">
        <div className="flex min-w-0 flex-col items-start gap-2.5 lg:flex-1 lg:flex-row lg:items-center">
          <div className="wf-field-icon w-full lg:min-w-48 lg:max-w-xs lg:flex-1">
            <Search aria-hidden="true" />
            <input
              ref={searchInputRef}
              type="search"
              aria-label={tx('搜索项目', 'Search projects')}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={tx('搜索项目…', 'Search projects...')}
              className="wf-input"
            />
          </div>

          <div
            role="group"
            aria-label={tx('按状态筛选', 'Filter projects by status')}
            className="flex max-w-full flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
          >
            {BOARD_FILTER_KEYS.map((key) => (
              <Button key={key} size="xs" variant="ghost" aria-pressed={statusFilter === key} onClick={() => setStatusFilter(key)}>
                {key === 'all' ? tx('全部', 'All') : statusLabel(key)}
              </Button>
            ))}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <div
            data-testid="board-sort-control"
            role="group"
            aria-label={tx('排序方式', 'Sort order')}
            className="relative inline-flex items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
          >
            <ArrowUpDown aria-hidden="true" className="ml-1.5 mr-0.5 h-3.5 w-3.5 text-[#526074]" />
            {(
              [
                { id: 'smart', zh: '智能', en: 'Smart', tipZh: '综合项目状态、近期活跃度与对话数排序', tipEn: 'Sort by status, recent activity & chats' },
                { id: 'recent', zh: '活跃', en: 'Recent', tipZh: '按最近一次活动时间从新到旧排序', tipEn: 'Sort by latest activity time' },
                { id: 'chats', zh: '聊天', en: 'Chats', tipZh: '按近 7 天 AI 对话次数从多到少排序', tipEn: 'Sort by 7-day AI chat count' },
              ] as const
            ).map((opt) => (
              <Button
                key={opt.id}
                size="xs"
                variant="ghost"
                aria-pressed={sortMode === opt.id}
                title={tx(opt.tipZh, opt.tipEn)}
                onClick={() => setSortMode(opt.id)}
              >
                {tx(opt.zh, opt.en)}
              </Button>
            ))}
          </div>

          <span title={tx('只显示超过停滞天数未更新的项目', 'Show only projects inactive past your stalled threshold')}>
            <StretchToggle
              checked={stalledOnly}
              onChange={setStalledOnly}
              label={tx('仅停滞', 'Stalled')}
            />
          </span>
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
            <div className="surface-card rounded-2xl px-4 pb-6 text-center">
              <EmptyState
                icon={<FolderOpen size={18} />}
                title={projects.length === 0 ? tx('暂无项目', 'No projects yet') : tx('没有匹配的项目', 'No matching projects')}
                description={projects.length === 0
                  ? tx('扫描本地工作区来发现项目。', 'Scan your local workspace to find projects.')
                  : tx('更改搜索词或清除筛选条件。', 'Change the search or reset your filters.')}
              />
              <Button
                variant={projects.length === 0 ? 'primary' : 'secondary'}
                size="sm"
                leadingIcon={projects.length === 0 ? <Radar /> : <X />}
                onClick={
                  projects.length === 0
                    ? onOpenDiscovery
                    : () => {
                        setSearch('');
                        setStalledOnly(false);
                        setStatusFilter('all');
                        searchInputRef.current?.focus();
                      }
                }
              >
                {projects.length === 0 ? tx('扫描项目', 'Discover') : tx('清除筛选', 'Reset filters')}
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

              <div className="flex items-center gap-1 shrink-0">
                <IconButton
                  size="sm"
                  variant="subtle"
                  label={tx('折叠项目详情', 'Collapse project detail')}
                  icon={<PanelRightClose />}
                  data-testid="collapse-detail-btn"
                  onClick={() => setDrawerCollapsed(true)}
                />
                <IconButton
                  size="sm"
                  variant="subtle"
                  label={tx('全屏查看项目详情', 'Open full-page project detail')}
                  icon={<Maximize2 />}
                  data-testid="fullscreen-detail-btn"
                  onClick={() => setFullPageDetail(true)}
                />
                <IconButton
                  size="sm"
                  label={tx('关闭详情', 'Close detail')}
                  icon={<X />}
                  data-testid="close-detail-btn"
                  onClick={() => onSelectProject(null)}
                />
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
            <Button
              variant="secondary"
              onClick={() => setDrawerCollapsed(false)}
              aria-label={tx('展开项目详情', 'Expand project detail')}
              className="flex-col gap-2 px-2 py-3"
            >
              <ChevronLeft aria-hidden="true" className="h-4 w-4" />
              <ProjectPortrait
                name={selectedProject.name}
                slug={selectedProject.slug}
                status={selectedProject.status}
                size="xs"
              />
              <span className="text-[11px] font-bold [writing-mode:vertical-rl]">
                {tx('详情', 'Details')}
              </span>
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
