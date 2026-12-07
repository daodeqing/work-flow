import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  CheckCircle2,
  CircleAlert,
  Download,
  ExternalLink,
  FolderCheck,
  FolderX,
  GitBranch,
  MessageSquare,
  Radar,
  RefreshCw,
  Search,
  SearchX,
  Sparkles,
  Star,
  X,
} from '../assets/work-flow-action-icons';
import { AnimatePresence, motion, useReducedMotion } from 'motion/react';
import { toast } from 'sonner';
import { hubApi, openExternalUrl } from '../api/client';
import { useI18n } from '../i18n';
import type {
  ClientSource,
  DiscoveredProjectDto,
  GitHubAccountStatusDto,
  GitHubRepoItemDto,
  ImportProjectItem,
  ProjectDiscoveryResult,
  ProjectDto,
  ProjectStatus,
  WatcherStatusDto,
} from '../types/api';
import { ProjectSparkline } from './Charts';
import {
  CLIENT_BRAND_THEMES,
  ClientSourceBadge,
  PROJECT_STATUS_THEMES,
} from './StatusBadge';
import { Button, IconButton, MorphButton, OdometerNumber } from './ui/Button';
import { EmptyState } from './ui/EmptyState';
import { Skeleton } from './ui/Skeleton';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

const STATUS_CHOICES: ProjectStatus[] = [
  'in_progress',
  'incubating',
  'completed',
  'paused',
  'archived',
];

function formatActiveDate(iso: string | null, lang: 'zh' | 'en'): string {
  if (!iso) return lang === 'zh' ? '无记录' : 'No date';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 10);
  const diffDays = Math.max(0, Math.floor((Date.now() - d.getTime()) / 86_400_000));
  if (diffDays === 0) return lang === 'zh' ? '今天' : 'Today';
  if (diffDays === 1) return lang === 'zh' ? '昨天' : 'Yesterday';
  if (diffDays < 30) return lang === 'zh' ? `${diffDays}天前` : `${diffDays}d ago`;
  return iso.slice(0, 10);
}

export type DiscoverySourceTab = 'local' | 'github';

export interface ProjectDiscoveryModalProps {
  open: boolean;
  initialSource?: DiscoverySourceTab;
  trackedProjects?: ProjectDto[];
  watcherStatus?: WatcherStatusDto | null;
  onSyncNow?: () => Promise<void>;
  onOpenConnections?: () => void;
  onClose: () => void;
  onImported: () => void;
  onNotice: (msg: string) => void;
}

export function ProjectDiscoveryModal({
  open,
  initialSource = 'local',
  trackedProjects,
  watcherStatus,
  onSyncNow,
  onOpenConnections,
  onClose,
  onImported,
  onNotice,
}: ProjectDiscoveryModalProps) {
  return (
    <AnimatePresence>
      {open && (
        <ProjectDiscoveryDialog
          key={`project-discovery-dialog-${initialSource}`}
          initialSource={initialSource}
          trackedProjects={trackedProjects}
          watcherStatus={watcherStatus}
          onSyncNow={onSyncNow}
          onOpenConnections={onOpenConnections}
          onClose={onClose}
          onImported={onImported}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>
  );
}

function ProjectDiscoveryDialog({
  initialSource = 'local',
  trackedProjects = [],
  watcherStatus,
  onSyncNow,
  onOpenConnections,
  onClose,
  onImported,
  onNotice,
}: Omit<ProjectDiscoveryModalProps, 'open'>) {
  const { tx, lang, statusLabel, clientLabel } = useI18n();
  const reduceMotion = useReducedMotion();
  const dialogRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  const [sourceTab, setSourceTab] = useState<DiscoverySourceTab>(initialSource);

  // Local discovery state
  const [loading, setLoading] = useState(initialSource === 'local');
  const [scanError, setScanError] = useState<string | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [result, setResult] = useState<ProjectDiscoveryResult | null>(null);
  const [clientFilter, setClientFilter] = useState<'all' | ClientSource>('all');
  const [search, setSearch] = useState('');
  const [onlyNew, setOnlyNew] = useState(false);

  const [selectedPaths, setSelectedPaths] = useState<Set<string>>(new Set());
  const [statusOverrides, setStatusOverrides] = useState<Record<string, ProjectStatus>>({});

  // GitHub remote repo discovery state (lazy loaded when GitHub tab is opened)
  const [ghStatus, setGhStatus] = useState<GitHubAccountStatusDto | null>(null);
  const [ghRepos, setGhRepos] = useState<GitHubRepoItemDto[]>([]);
  const [ghLoading, setGhLoading] = useState(false);
  const [ghLoadedOnce, setGhLoadedOnce] = useState(false);
  const [ghError, setGhError] = useState<string | null>(null);
  const [ghSearch, setGhSearch] = useState('');
  const [ghOnlyNew, setGhOnlyNew] = useState(false);
  const [ghSelected, setGhSelected] = useState<Set<string>>(new Set());
  const [ghStatusOverrides, setGhStatusOverrides] = useState<Record<string, ProjectStatus>>({});
  const [localLoadedOnce, setLocalLoadedOnce] = useState(false);

  const runDiscovery = useCallback(async () => {
    setLoading(true);
    setScanError(null);
    try {
      const data = await hubApi.discoverProjects();
      setResult(data);
      setLocalLoadedOnce(true);
      const nextSelected = new Set<string>();
      const nextStatus: Record<string, ProjectStatus> = {};
      for (const p of data.projects ?? []) {
        nextStatus[p.root_path] = p.suggested_status ?? 'incubating';
        if (!p.already_tracked) {
          nextSelected.add(p.root_path);
        }
      }
      setSelectedPaths(nextSelected);
      setStatusOverrides(nextStatus);
    } catch (err) {
      setScanError(
        err instanceof Error
          ? err.message
          : tx('扫描本地客户端项目失败', 'Failed to scan local client projects'),
      );
    } finally {
      setLoading(false);
    }
  }, [tx]);

  const loadGitHubRepos = useCallback(
    async (forceRefresh = false) => {
      setGhLoading(true);
      setGhError(null);
      try {
        const status = await hubApi.getGitHubStatus();
        setGhStatus(status);
        if (!status.connected) {
          setGhRepos([]);
          setGhLoadedOnce(true);
          return;
        }
        const repos = await hubApi.listGitHubRepos(forceRefresh);
        setGhRepos(repos);
        setGhLoadedOnce(true);
      } catch (err) {
        setGhError(
          err instanceof Error
            ? err.message
            : tx('获取 GitHub 仓库列表失败', 'Failed to load GitHub repositories'),
        );
      } finally {
        setGhLoading(false);
      }
    },
    [tx],
  );

  useEffect(() => {
    if (sourceTab === 'local' && !localLoadedOnce) {
      void runDiscovery();
    } else if (sourceTab === 'github' && !ghLoadedOnce) {
      void loadGitHubRepos(false);
    }
  }, [ghLoadedOnce, loadGitHubRepos, localLoadedOnce, runDiscovery, sourceTab]);

  // Also fetch lightweight GitHub status badge count once so the tab badge shows (25)
  useEffect(() => {
    if (ghStatus !== null) return;
    void hubApi
      .getGitHubStatus()
      .then(setGhStatus)
      .catch(() => null);
  }, [ghStatus]);

  useModalLayer('project-discovery-modal', onClose, { dialogRef });

  const trackedByGithubLower = useMemo(() => {
    const map = new Map<string, ProjectDto>();
    for (const p of trackedProjects) {
      if (p.status === 'archived') continue;
      if (p.github_repo?.trim()) {
        map.set(p.github_repo.trim().toLowerCase(), p);
      }
    }
    return map;
  }, [trackedProjects]);

  const sortedGhRepos = useMemo(() => {
    return [...ghRepos].sort((a, b) => {
      const aTracked = trackedByGithubLower.has(a.full_name.toLowerCase()) ? 1 : 0;
      const bTracked = trackedByGithubLower.has(b.full_name.toLowerCase()) ? 1 : 0;
      if (aTracked !== bTracked) return aTracked - bTracked;
      if (b.stargazers_count !== a.stargazers_count) {
        return b.stargazers_count - a.stargazers_count;
      }
      return (b.pushed_at ?? '').localeCompare(a.pushed_at ?? '');
    });
  }, [ghRepos, trackedByGithubLower]);

  const filteredGhRepos = useMemo(() => {
    const q = ghSearch.trim().toLowerCase();
    return sortedGhRepos.filter((r) => {
      const tracked = trackedByGithubLower.has(r.full_name.toLowerCase());
      if (ghOnlyNew && tracked) return false;
      if (!q) return true;
      return (
        r.full_name.toLowerCase().includes(q) ||
        r.name.toLowerCase().includes(q) ||
        (r.description ?? '').toLowerCase().includes(q) ||
        (r.language ?? '').toLowerCase().includes(q)
      );
    });
  }, [ghOnlyNew, ghSearch, sortedGhRepos, trackedByGithubLower]);

  const untrackGhRepos = useMemo(
    () => sortedGhRepos.filter((r) => !trackedByGithubLower.has(r.full_name.toLowerCase())),
    [sortedGhRepos, trackedByGithubLower],
  );

  const ghTrackedCount = sortedGhRepos.length - untrackGhRepos.length;

  const toggleGhSelect = (fullName: string) => {
    setGhSelected((prev) => {
      const next = new Set(prev);
      if (next.has(fullName)) next.delete(fullName);
      else next.add(fullName);
      return next;
    });
  };

  const toggleAllVisibleGhNew = () => {
    const visibleNew = filteredGhRepos.filter(
      (r) => !trackedByGithubLower.has(r.full_name.toLowerCase()),
    );
    const allChecked =
      visibleNew.length > 0 && visibleNew.every((r) => ghSelected.has(r.full_name));
    setGhSelected((prev) => {
      const next = new Set(prev);
      for (const r of visibleNew) {
        if (allChecked) next.delete(r.full_name);
        else next.add(r.full_name);
      }
      return next;
    });
  };

  const ghSelectedCount = untrackGhRepos.filter((r) => ghSelected.has(r.full_name)).length;

  const handleImportSelectedGitHub = async (): Promise<boolean> => {
    const picked = untrackGhRepos.filter((r) => ghSelected.has(r.full_name));
    if (picked.length === 0) {
      toast.error(tx('请先勾选要导入的 GitHub 仓库', 'Select at least one GitHub repository'));
      return false;
    }
    try {
      const res = await hubApi.importGitHubRepos({
        items: picked.map((r) => ({
          full_name: r.full_name,
          name: r.name,
          status: ghStatusOverrides[r.full_name] ?? 'incubating',
          description: r.description ?? undefined,
        })),
      });
      setGhSelected((prev) => {
        const next = new Set(prev);
        for (const p of res.imported) {
          if (p.github_repo) next.delete(p.github_repo);
        }
        for (const s of res.skipped) next.delete(s);
        return next;
      });
      if (res.imported.length > 0) {
        onNotice(
          tx(
            `已导入 ${res.imported.length} 个 GitHub 远程仓库`,
            `Imported ${res.imported.length} GitHub repositories`,
          ),
        );
        onImported();
      } else if (res.skipped.length > 0) {
        onNotice(tx('所选仓库已在追踪列表中', 'Selected repositories are already tracked'));
      }
      if (res.errors.length > 0) {
        toast.error(res.errors[0].message);
      }
      return res.imported.length > 0;
    } catch (err) {
      toast.error(
        err instanceof Error
          ? err.message
          : tx('导入 GitHub 仓库失败', 'Failed to import GitHub repositories'),
      );
      return false;
    }
  };

  const allProjects = result?.projects ?? [];
  const scannedClients = useMemo(
    () => (result?.scanned_clients ?? []).filter((sc) => sc.client !== 'cindy'),
    [result?.scanned_clients],
  );

  const filteredProjects = useMemo(() => {
    const q = search.trim().toLowerCase();
    return allProjects.filter((p) => {
      if (onlyNew && p.already_tracked) return false;
      if (clientFilter !== 'all' && !(p.sources ?? []).includes(clientFilter)) {
        return false;
      }
      if (!q) return true;
      return (
        p.name.toLowerCase().includes(q) ||
        p.root_path.toLowerCase().includes(q) ||
        (p.recent_titles ?? []).some((t) => t.toLowerCase().includes(q))
      );
    });
  }, [allProjects, clientFilter, onlyNew, search]);

  const newProjects = useMemo(
    () => allProjects.filter((p) => !p.already_tracked),
    [allProjects],
  );

  const toggleSelect = (rootPath: string) => {
    setSelectedPaths((prev) => {
      const next = new Set(prev);
      if (next.has(rootPath)) next.delete(rootPath);
      else next.add(rootPath);
      return next;
    });
  };

  const toggleAllNew = () => {
    const visibleNew = filteredProjects.filter((p) => !p.already_tracked);
    const allChecked =
      visibleNew.length > 0 && visibleNew.every((p) => selectedPaths.has(p.root_path));
    setSelectedPaths((prev) => {
      const next = new Set(prev);
      for (const p of visibleNew) {
        if (allChecked) next.delete(p.root_path);
        else next.add(p.root_path);
      }
      return next;
    });
  };

  const buildOverrideItems = (list: DiscoveredProjectDto[]): ImportProjectItem[] =>
    list.map((p) => ({
      root_path: p.root_path,
      name: p.name,
      status: statusOverrides[p.root_path] ?? p.suggested_status ?? 'incubating',
    }));

  const handleImportSelected = async (): Promise<boolean> => {
    const picked = allProjects.filter(
      (p) => !p.already_tracked && selectedPaths.has(p.root_path),
    );
    if (picked.length === 0) {
      toast.error(tx('请先选择要导入的项目', 'Select at least one project'));
      return false;
    }
    try {
      const res = await hubApi.importProjects({
        import_all_new: false,
        items: buildOverrideItems(picked),
      });
      onNotice(
        tx(
          `成功导入 ${res.imported.length} 个项目`,
          `Imported ${res.imported.length} projects`,
        ),
      );
      onImported();
      await runDiscovery();
      return true;
    } catch (err) {
      toast.error(
        err instanceof Error
          ? err.message
          : tx('导入项目失败', 'Failed to import projects'),
      );
      return false;
    }
  };

  const handleImportAllNew = async (): Promise<boolean> => {
    if (newProjects.length === 0) return false;
    try {
      const res = await hubApi.importProjects({
        import_all_new: true,
        items: buildOverrideItems(newProjects),
      });
      onNotice(
        tx(
          `已导入 ${res.imported.length} 个新项目`,
          `Imported ${res.imported.length} new projects`,
        ),
      );
      onImported();
      await runDiscovery();
      return true;
    } catch (err) {
      toast.error(
        err instanceof Error
          ? err.message
          : tx('导入失败', 'Import failed'),
      );
      return false;
    }
  };

  const selectedCount = allProjects.filter(
    (p) => !p.already_tracked && selectedPaths.has(p.root_path),
  ).length;

  return (
    <motion.div
      initial={reduceMotion ? false : { opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="wf-dialog-overlay wf-dialog-overlay--centered fixed inset-0 z-[1050] flex items-center justify-center px-3 sm:px-6"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.div
        ref={dialogRef}
        data-testid="project-discovery-modal"
        role="dialog"
        aria-modal="true"
        aria-label={tx('扫描项目', 'Discover Projects')}
        tabIndex={-1}
        initial={reduceMotion ? false : { opacity: 0, scale: 0.96, y: 10 }}
        animate={{ opacity: 1, scale: 1, y: 0, transition: SPRING_MODAL_ENTER }}
        exit={
          reduceMotion
            ? { opacity: 0, transition: FAST_EXIT_TRANSITION }
            : { opacity: 0, scale: 0.97, y: 4, transition: FAST_EXIT_TRANSITION }
        }
        className="wf-dialog wf-dialog--wide relative"
      >
        {/* Header */}
        <div className="wf-dialog__header flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-3 min-w-0">
            <div className="wf-dialog__mark">
              {sourceTab === 'github' ? (
                <GitBranch className="h-4.5 w-4.5" />
              ) : (
                <Radar className="h-4.5 w-4.5" />
              )}
            </div>
            <div className="min-w-0">
              <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-[#0F172A]">
                {sourceTab === 'github'
                  ? tx('导入 GitHub 仓库', 'Import GitHub Repositories')
                  : tx('发现本地项目', 'Discover Local Projects')}
              </h2>
              <p className="text-[11.5px] text-[#64748B]">
                {sourceTab === 'github'
                  ? tx(
                      '从已连接的 GitHub 账号勾选仓库加入工作台（无需本地 clone，自动同步 PR / Issue / Star）',
                      'Select GitHub repositories to track remotely without requiring a local clone',
                    )
                  : tx(
                      '扫描本机 AI 对话记录与代码目录，一键导入工作台管理',
                      'Scan local AI sessions and folders to import into Work Flow',
                    )}
              </p>
              {sourceTab === 'local' && watcherStatus && (
                <div className="flex items-center gap-1.5 text-[11.5px] text-[#64748B]">
                  <span
                    aria-hidden="true"
                    className={`h-1.5 w-1.5 rounded-full ${
                      watcherStatus.paused || !watcherStatus.enabled
                        ? 'bg-[#D97706]'
                        : 'bg-[#10B981]'
                    }`}
                  />
                  <span>
                    {watcherStatus.paused || !watcherStatus.enabled
                      ? tx('自动监听已暂停', 'Watcher paused')
                      : tx(
                          `实时监听 ${watcherStatus?.watched_dirs?.length ?? 0} 个目录`,
                          `Watching ${watcherStatus?.watched_dirs?.length ?? 0} dirs`,
                        )}
                  </span>
                </div>
              )}
            </div>
          </div>

          <div className="flex items-center gap-2">
            {/* Source Tab Switcher */}
            <div
              role="tablist"
              aria-label={tx('项目导入来源', 'Project import source')}
              className="inline-flex items-center rounded-xl border border-[#DCE4F0] bg-[#F1F5F9] p-0.5 text-[12px]"
            >
              <button
                type="button"
                role="tab"
                data-testid="discovery-tab-local"
                aria-selected={sourceTab === 'local'}
                onClick={() => setSourceTab('local')}
                className={`cursor-pointer inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 font-semibold transition-colors ${
                  sourceTab === 'local'
                    ? 'bg-white text-[#0F172A] shadow-xs'
                    : 'text-[#64748B] hover:text-[#0F172A]'
                }`}
              >
                <Radar className="h-3.5 w-3.5" />
                <span>{tx('本地发现', 'Local')}</span>
              </button>
              <button
                type="button"
                role="tab"
                data-testid="discovery-tab-github"
                aria-selected={sourceTab === 'github'}
                onClick={() => setSourceTab('github')}
                className={`cursor-pointer inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 font-semibold transition-colors ${
                  sourceTab === 'github'
                    ? 'bg-white text-[#0F172A] shadow-xs'
                    : 'text-[#64748B] hover:text-[#0F172A]'
                }`}
              >
                <GitBranch className="h-3.5 w-3.5" />
                <span>{tx('GitHub 仓库', 'GitHub Repos')}</span>
                {ghStatus?.connected && ghStatus.cached_repos_count > 0 && (
                  <span className="rounded-full bg-[#EFF6FF] px-1.5 py-0.25 text-[10.5px] font-bold text-[#1D4ED8] tabular-nums">
                    {ghStatus.cached_repos_count}
                  </span>
                )}
              </button>
            </div>

            {sourceTab === 'local' ? (
              <>
                {onSyncNow && (
                  <Button
                    variant="secondary"
                    size="sm"
                    loading={syncing}
                    leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
                    onClick={() => {
                      setSyncing(true);
                      void onSyncNow()
                        .then(() => runDiscovery())
                        .catch((err) => {
                          toast.error(
                            err instanceof Error ? err.message : tx('增量同步失败', 'Sync failed'),
                          );
                        })
                        .finally(() => setSyncing(false));
                    }}
                  >
                    {tx('刷新记录', 'Sync')}
                  </Button>
                )}
                <Button
                  variant="secondary"
                  size="sm"
                  loading={loading}
                  leadingIcon={<Radar className="h-3.5 w-3.5" />}
                  onClick={() => void runDiscovery()}
                >
                  {tx('扫描', 'Rescan')}
                </Button>
              </>
            ) : (
              <Button
                variant="secondary"
                size="sm"
                data-testid="discovery-github-refresh-btn"
                loading={ghLoading}
                leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
                onClick={() => void loadGitHubRepos(true)}
              >
                {tx('刷新仓库', 'Refresh')}
              </Button>
            )}
            <IconButton onClick={onClose} label={tx('关闭', 'Close')} icon={<X />} />
          </div>
        </div>

        {sourceTab === 'github' ? (
          <>
            {/* GitHub filter bar */}
            <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-[#E6EDF7] bg-[#F8FAFD] px-5 py-3">
              <div className="flex flex-wrap items-center gap-3 text-[12.5px]">
                <div className="flex items-center gap-1.5">
                  <span className="text-[#64748B]">{tx('全部仓库', 'Total')}</span>
                  <OdometerNumber
                    value={sortedGhRepos.length}
                    className="text-[15px] font-bold text-[#0F172A]"
                  />
                </div>
                <div className="flex items-center gap-1.5">
                  <span className="text-[#64748B]">{tx('未导入', 'Available')}</span>
                  <OdometerNumber
                    value={untrackGhRepos.length}
                    className="text-[15px] font-bold text-[#2563EB]"
                  />
                </div>
                <div className="flex items-center gap-1.5">
                  <span className="text-[#64748B]">{tx('已追踪', 'Tracked')}</span>
                  <OdometerNumber
                    value={ghTrackedCount}
                    className="text-[15px] font-bold text-[#059669]"
                  />
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <div className="wf-field-icon w-48 sm:w-56">
                  <Search aria-hidden="true" />
                  <input
                    type="text"
                    data-testid="discovery-github-search"
                    aria-label={tx('搜索 GitHub 仓库', 'Search GitHub repositories')}
                    value={ghSearch}
                    onChange={(e) => setGhSearch(e.target.value)}
                    placeholder={tx('搜索仓库名、语言或描述…', 'Search repo, language...')}
                    className="wf-input"
                  />
                </div>
                <Button
                  variant="secondary"
                  size="sm"
                  aria-pressed={ghOnlyNew}
                  onClick={() => setGhOnlyNew((v) => !v)}
                >
                  {tx('仅未导入', 'Available only')}
                </Button>
              </div>
            </div>

            {/* GitHub repos list */}
            <div className="wf-dialog__body flex-1 px-5 py-3.5 space-y-2 bg-[#F6F9FE]/70">
              {ghError && (
                <div className="wf-inline-alert" role="alert">
                  <CircleAlert size={16} />
                  <div>
                    <p className="font-semibold">{tx('拉取仓库失败', 'Load failed')}</p>
                    <p>{ghError}</p>
                  </div>
                  <Button variant="danger" size="xs" onClick={() => void loadGitHubRepos(true)}>
                    {tx('重试', 'Retry')}
                  </Button>
                </div>
              )}

              {ghLoading ? (
                <div className="space-y-2.5" role="status" aria-busy="true">
                  {[0, 1, 2, 3].map((i) => (
                    <div key={i} className="rounded-xl border border-[#DCE4F0] bg-white p-3.5">
                      <Skeleton className="h-4 w-48 mb-2" rounded="md" />
                      <Skeleton className="h-3 w-72 max-w-[85%]" rounded="sm" />
                    </div>
                  ))}
                </div>
              ) : ghStatus && !ghStatus.connected ? (
                <div className="flex flex-col items-center gap-3 py-4">
                  <EmptyState
                    icon={<GitBranch size={18} />}
                    title={tx('尚未连接 GitHub 账号', 'GitHub not connected')}
                    description={tx(
                      '请先在「连接」页授权登录 GitHub，然后即可在此勾选导入全部远程仓库。',
                      'Connect your GitHub account in Connections first to import remote repositories.',
                    )}
                  />
                  {onOpenConnections && (
                    <Button
                      variant="primary"
                      size="sm"
                      onClick={() => {
                        onClose();
                        onOpenConnections();
                      }}
                    >
                      {tx('前往连接 GitHub', 'Go to Connections')}
                    </Button>
                  )}
                </div>
              ) : filteredGhRepos.length === 0 ? (
                <EmptyState
                  icon={<SearchX size={18} />}
                  title={tx('没有匹配的仓库', 'No matching repositories')}
                  description={tx(
                    '试试更换搜索词或关闭「仅未导入」筛选。',
                    'Try another search term or show tracked repos.',
                  )}
                />
              ) : (
                filteredGhRepos.map((repo) => {
                  const trackedProj = trackedByGithubLower.get(repo.full_name.toLowerCase());
                  const isTracked = Boolean(trackedProj);
                  const isLocalClone = Boolean(trackedProj?.local_path?.trim());
                  const checked = ghSelected.has(repo.full_name);
                  const chosenStatus = ghStatusOverrides[repo.full_name] ?? 'incubating';
                  const stTheme =
                    PROJECT_STATUS_THEMES[chosenStatus] ?? PROJECT_STATUS_THEMES.incubating;
                  const starTier =
                    repo.stargazers_count >= 50
                      ? 3
                      : repo.stargazers_count >= 5
                        ? 2
                        : repo.stargazers_count >= 1
                          ? 1
                          : 0;

                  return (
                    <div
                      key={repo.full_name}
                      data-testid={`discovery-gh-repo-${repo.name}`}
                      className={`rounded-xl border p-3.5 transition-[border-color,background-color,box-shadow] duration-150 ${
                        isTracked
                          ? 'border-[#A7F3D0]/85 bg-[#F0FDF9]/50'
                          : checked
                            ? 'border-[#C7D9F8] bg-[#F7FAFF] shadow-xs'
                            : 'border-[#E3E8F0] bg-white hover:border-[#CBD5E1] hover:shadow-xs'
                      }`}
                    >
                      <div className="flex flex-wrap items-start justify-between gap-3">
                        <div className="flex items-start gap-3 min-w-0 flex-1">
                          <div className="pt-0.5 shrink-0">
                            {isTracked ? (
                              <CheckCircle2
                                className="h-4.5 w-4.5 text-[#059669]"
                                aria-label={tx('已追踪', 'Tracked')}
                              />
                            ) : (
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={() => toggleGhSelect(repo.full_name)}
                                aria-label={repo.full_name}
                                className="h-4 w-4 rounded border-[#94A3B8] accent-[#2563EB] cursor-pointer"
                              />
                            )}
                          </div>

                          <div className="min-w-0 flex-1 space-y-1">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="text-[14px] font-bold text-[#0F172A] break-all">
                                {repo.name}
                              </span>
                              <span className="font-mono text-[11px] text-[#64748B]">
                                {repo.owner}
                              </span>
                              {repo.private && (
                                <span className="rounded-md border border-[#E2E8F0] bg-[#F1F5F9] px-1.5 py-0.25 text-[10px] font-medium text-[#475569]">
                                  Private
                                </span>
                              )}
                              {starTier > 0 && (
                                <span className={`wf-star-badge wf-star-badge--tier${starTier}`}>
                                  <Star className="h-2.5 w-2.5 fill-current shrink-0" />
                                  <span>{repo.stargazers_count}</span>
                                </span>
                              )}
                              {isTracked && (
                                <span className="rounded-full border border-[#6EE7B7] bg-[#ECFDF5] px-2 py-0.5 text-[10.5px] font-semibold text-[#047857]">
                                  {isLocalClone
                                    ? tx('已追踪 · 本地', 'Tracked · Local')
                                    : tx('已追踪 · 仅远程', 'Tracked · Remote')}
                                </span>
                              )}
                            </div>

                            {repo.description && (
                              <p className="text-[12px] text-[#475569] line-clamp-2">
                                {repo.description}
                              </p>
                            )}

                            <div className="flex flex-wrap items-center gap-3 text-[11.5px] text-[#64748B] tabular-nums">
                              {repo.language && (
                                <span className="font-medium text-[#334155]">{repo.language}</span>
                              )}
                              {repo.open_issues_count > 0 && (
                                <span>Issue {repo.open_issues_count}</span>
                              )}
                              <span>
                                {tx('最近推送', 'Pushed')} {formatActiveDate(repo.pushed_at, lang)}
                              </span>
                              <button
                                type="button"
                                onClick={() => void openExternalUrl(repo.html_url)}
                                className="inline-flex items-center gap-0.5 text-[#2563EB] hover:underline cursor-pointer"
                              >
                                <span>GitHub</span>
                                <ExternalLink className="h-2.5 w-2.5" />
                              </button>
                            </div>
                          </div>
                        </div>

                        {!isTracked && (
                          <div className="shrink-0">
                            <select
                              aria-label={`${tx('初始状态', 'Initial status')} ${repo.name}`}
                              value={chosenStatus}
                              onChange={(e) =>
                                setGhStatusOverrides((prev) => ({
                                  ...prev,
                                  [repo.full_name]: e.target.value as ProjectStatus,
                                }))
                              }
                              style={{ borderColor: stTheme.hex }}
                              className="rounded-lg border bg-white px-2.5 py-1 text-[12px] font-semibold text-[#0F172A] focus:outline-none"
                            >
                              {STATUS_CHOICES.map((st) => (
                                <option key={st} value={st}>
                                  {statusLabel(st)}
                                </option>
                              ))}
                            </select>
                          </div>
                        )}
                      </div>
                    </div>
                  );
                })
              )}
            </div>

            {/* GitHub Footer */}
            <div className="wf-dialog__footer flex flex-wrap items-center justify-between gap-2.5">
              <div className="flex items-center gap-2">
                <Button
                  variant="subtle"
                  size="sm"
                  disabled={untrackGhRepos.length === 0}
                  onClick={toggleAllVisibleGhNew}
                >
                  {tx('全选未导入', 'Select All New')}
                </Button>
                <span className="text-[12.5px] text-[#64748B] tabular-nums">
                  {tx(`已选 ${ghSelectedCount} 项`, `${ghSelectedCount} selected`)}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <MorphButton
                  data-testid="discovery-github-import-btn"
                  variant="primary"
                  size="md"
                  disabled={ghSelectedCount === 0}
                  idleLabel={tx(`导入选中仓库 (${ghSelectedCount})`, `Import Selected (${ghSelectedCount})`)}
                  loadingLabel={tx('导入中…', 'Importing...')}
                  successLabel={tx('已导入', 'Imported')}
                  idleIcon={<Download className="h-3.5 w-3.5" />}
                  onAction={handleImportSelectedGitHub}
                />
              </div>
            </div>
          </>
        ) : (
          <>

        {/* Client filter pills + stats bar */}
        <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-[#E6EDF7] bg-[#F8FAFD] px-5 py-3">
          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              variant="secondary"
              size="xs"
              aria-pressed={clientFilter === 'all'}
              onClick={() => setClientFilter('all')}
            >
              <span>{tx('全部', 'All')}</span>
              <span className="tabular-nums">{result?.total_discovered ?? 0}</span>
            </Button>

            {scannedClients.map((sc) => {
              const theme = CLIENT_BRAND_THEMES[sc.client] ?? CLIENT_BRAND_THEMES.manual;
              const active = clientFilter === sc.client;
              return (
                <button
                  key={sc.client}
                  type="button"
                  aria-pressed={active}
                  onClick={() =>
                    setClientFilter((prev) => (prev === sc.client ? 'all' : sc.client))
                  }
                  className={`tactile-press inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[12px] font-semibold ${
                    active
                      ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8] ring-1 ring-[#3B82F6]/30'
                      : sc.available
                        ? `${theme.pillCls} hover:brightness-97`
                        : 'border-[#E2E8F0] bg-[#F1F5F9] text-[#94A3B8]'
                  }`}
                >
                  <span className={`h-2 w-2 rounded-full ${theme.dotCls}`} />
                  <span>{clientLabel(sc.client)}</span>
                  <span className="tabular-nums font-bold">{sc.discovered_count}</span>
                </button>
              );
            })}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center gap-1.5">
              <div className="wf-field-icon w-40 sm:w-48">
                <Search aria-hidden="true" />
                <input
                  ref={searchRef}
                  type="text"
                  aria-label={tx('搜索项目', 'Search projects')}
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  placeholder={tx('搜索项目…', 'Search...')}
                  className="wf-input"
                />
              </div>
              {search && (
                <IconButton
                  label={tx('清除搜索', 'Clear search')}
                  icon={<X />}
                  onClick={() => {
                    setSearch('');
                    searchRef.current?.focus();
                  }}
                />
              )}
            </div>

            <Button
              variant="secondary"
              size="sm"
              aria-pressed={onlyNew}
              onClick={() => setOnlyNew((v) => !v)}
            >
              {tx('仅未导入', 'New')}
            </Button>
          </div>
        </div>

        {/* Summary KPI Strip */}
        <div className="flex flex-wrap items-center gap-6 border-b border-[#E6EDF7] bg-white px-5 py-2.5 text-[12.5px]">
          <div className="flex items-center gap-2">
            <span className="text-[#64748B]">{tx('发现', 'Found')}</span>
            <OdometerNumber
              value={result?.total_discovered ?? 0}
              className="text-[15px] font-bold text-[#0F172A]"
            />
          </div>
          <div className="flex items-center gap-2">
            <span className="text-[#64748B]">{tx('未导入', 'New')}</span>
            <OdometerNumber
              value={result?.new_count ?? 0}
              className="text-[15px] font-bold text-[#2563EB]"
            />
          </div>
          <div className="flex items-center gap-2">
            <span className="text-[#64748B]">{tx('已导入', 'Tracked')}</span>
            <OdometerNumber
              value={result?.already_tracked_count ?? 0}
              className="text-[15px] font-bold text-[#059669]"
            />
          </div>
        </div>

        {/* Discovered list */}
        <div className="wf-dialog__body flex-1 px-5 py-3.5 space-y-2.5 bg-[#F6F9FE]/70">
          {scanError && (
            <div className="wf-inline-alert" role="alert">
              <CircleAlert size={16} />
              <div>
                <p className="font-semibold">{tx('扫描失败', 'Scan failed')}</p>
                <p>{scanError}</p>
              </div>
              <Button variant="danger" size="xs" onClick={() => void runDiscovery()}>
                {tx('重试', 'Retry')}
              </Button>
            </div>
          )}
          {loading ? (
            <div
              role="status"
              aria-live="polite"
              aria-busy="true"
              aria-label={tx('正在扫描本地项目…', 'Scanning projects...')}
              data-testid="discovery-loading-skeleton"
              className="space-y-2.5"
            >
              <span className="sr-only">{tx('正在扫描本地项目…', 'Scanning projects...')}</span>
              {[0, 1, 2, 3].map((i) => (
                <div
                  key={i}
                  className="rounded-xl border border-[#DCE4F0] bg-white p-3.5"
                >
                  <div className="flex items-start justify-between gap-3">
                    <div className="flex items-start gap-3 min-w-0 flex-1">
                      <Skeleton className="mt-0.5 h-4 w-4 shrink-0" rounded="sm" />
                      <div className="min-w-0 flex-1 space-y-2">
                        <div className="flex flex-wrap items-center gap-2">
                          <Skeleton className="h-4 w-36 max-w-[60%]" rounded="md" />
                          <Skeleton className="h-4 w-16" rounded="full" />
                        </div>
                        <Skeleton className="h-3 w-64 max-w-[85%]" rounded="sm" />
                        <Skeleton className="h-3 w-28" rounded="sm" />
                      </div>
                    </div>
                    <div className="flex flex-col items-end gap-2 shrink-0">
                      <Skeleton className="h-6 w-20" rounded="md" />
                      <Skeleton className="h-6 w-20" rounded="lg" />
                    </div>
                  </div>
                </div>
              ))}
            </div>
          ) : !result && scanError ? null : filteredProjects.length === 0 ? (
            <EmptyState
              icon={allProjects.length === 0 ? <Radar size={17} /> : <SearchX size={17} />}
              title={allProjects.length === 0 ? tx('未发现项目', 'No projects found') : tx('无匹配项目', 'No matches')}
              description={allProjects.length > 0 ? tx('清除筛选条件可查看其他项目。', 'Clear the filters to see other projects.') : undefined}
            />
          ) : (
            filteredProjects.map((proj) => {
              const checked = selectedPaths.has(proj.root_path);
              const chosenStatus =
                statusOverrides[proj.root_path] ?? proj.suggested_status ?? 'incubating';
              const stTheme =
                PROJECT_STATUS_THEMES[chosenStatus] ?? PROJECT_STATUS_THEMES.incubating;

              return (
                <div
                  key={proj.canonical_path || proj.root_path}
                  className={`rounded-xl border p-3.5 transition-[border-color,background-color,box-shadow] duration-150 ${
                    proj.already_tracked
                      ? 'border-[#A7F3D0]/85 bg-[#F0FDF9]/50'
                      : checked
                        ? 'border-[#C7D9F8] bg-[#F7FAFF] shadow-xs'
                        : 'border-[#E3E8F0] bg-white hover:border-[#CBD5E1] hover:shadow-xs'
                  }`}
                >
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    {/* Left: checkbox + info */}
                    <div className="flex items-start gap-3 min-w-0 flex-1">
                      <div className="pt-0.5 shrink-0">
                        {proj.already_tracked ? (
                          <CheckCircle2
                            className="h-4.5 w-4.5 text-[#059669]"
                            aria-label={tx('已添加', 'Tracked')}
                          />
                        ) : (
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() => toggleSelect(proj.root_path)}
                            aria-label={proj.name}
                            className="h-4 w-4 rounded border-[#94A3B8] accent-[#2563EB] cursor-pointer"
                          />
                        )}
                      </div>

                      <div className="min-w-0 flex-1 space-y-1.5">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-[14.5px] font-bold text-[#0F172A] break-all">
                            {proj.name}
                          </span>
                          {(proj.sources ?? [])
                            .filter((src) => src !== 'cindy')
                            .map((src) => (
                              <ClientSourceBadge key={src} source={src} compact />
                            ))}
                          {proj.already_tracked ? (
                            <span className="rounded-full border border-[#6EE7B7] bg-[#ECFDF5] px-2 py-0.5 text-[11px] font-semibold text-[#047857]">
                              {tx('已添加', 'Tracked')}
                            </span>
                          ) : null}
                          {proj.exists_on_disk ? (
                            <span className="inline-flex items-center gap-1 text-[11px] text-[#059669]">
                              <FolderCheck className="h-3 w-3" />
                              <span>{tx('存在', 'On disk')}</span>
                            </span>
                          ) : (
                            <span className="inline-flex items-center gap-1 text-[11px] text-[#D97706]">
                              <FolderX className="h-3 w-3" />
                              <span>{tx('缺失', 'Missing')}</span>
                            </span>
                          )}
                        </div>

                        <div className="text-[12px] text-[#64748B] break-all">
                          {proj.root_path}
                        </div>

                        <div className="flex flex-wrap items-center gap-3 text-[12px] text-[#475569] tabular-nums">
                          <span className="inline-flex items-center gap-1">
                            <MessageSquare className="h-3 w-3 text-[#6366F1]" />
                            <span>
                              {tx('会话', 'Sessions')} {proj.session_count ?? 0}
                            </span>
                          </span>
                          <span>{formatActiveDate(proj.last_active_at, lang)}</span>
                        </div>

                        {(proj.recent_titles ?? []).length > 0 && (
                          <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                            {proj.recent_titles.slice(0, 3).map((title, idx) => (
                              <span
                                key={idx}
                                className="max-w-[240px] truncate rounded-md border border-[#E2E8F0] bg-[#F8FAFC] px-2 py-0.5 text-[11.5px] text-[#475569]"
                                title={title}
                              >
                                {title}
                              </span>
                            ))}
                          </div>
                        )}
                      </div>
                    </div>

                    {/* Right: sparkline + status selector */}
                    <div className="flex flex-row sm:flex-col items-center sm:items-end justify-between gap-2 shrink-0">
                      <ProjectSparkline
                        values={proj.recent_activity_7d ?? []}
                        dates={proj.recent_activity_dates_7d}
                        status={chosenStatus}
                      />
                      {!proj.already_tracked && (
                        <select
                          aria-label={`${tx('初始状态', 'Initial status')} ${proj.name}`}
                          value={chosenStatus}
                          onChange={(e) =>
                            setStatusOverrides((prev) => ({
                              ...prev,
                              [proj.root_path]: e.target.value as ProjectStatus,
                            }))
                          }
                          style={{ borderColor: stTheme.hex }}
                          className="rounded-lg border bg-white px-2.5 py-1 text-[12px] font-semibold text-[#0F172A] focus:outline-none"
                        >
                          {STATUS_CHOICES.map((st) => (
                            <option key={st} value={st}>
                              {statusLabel(st)}
                            </option>
                          ))}
                        </select>
                      )}
                    </div>
                  </div>
                </div>
              );
            })
          )}
        </div>

        {/* Footer action bar */}
        <div className="wf-dialog__footer flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-2">
            <Button
              variant="subtle"
              size="sm"
              disabled={newProjects.length === 0}
              onClick={toggleAllNew}
            >
              {tx('全选', 'Select All')}
            </Button>
            <span className="text-[12.5px] text-[#64748B] tabular-nums">
              {tx(`已选 ${selectedCount} 项`, `${selectedCount} selected`)}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <MorphButton
              variant="secondary"
              size="md"
              disabled={selectedCount === 0}
              idleLabel={tx(`导入 (${selectedCount})`, `Import (${selectedCount})`)}
              loadingLabel={tx('导入中…', 'Importing...')}
              successLabel={tx('已导入', 'Imported')}
              idleIcon={<Download className="h-3.5 w-3.5" />}
              onAction={handleImportSelected}
            />
            <MorphButton
              data-testid="discovery-import-all-btn"
              variant="primary"
              size="md"
              disabled={newProjects.length === 0}
              idleLabel={tx('全部导入', 'Import All')}
              loadingLabel={tx('导入中…', 'Importing...')}
              successLabel={tx('已导入', 'Imported')}
              idleIcon={<Sparkles className="h-3.5 w-3.5" />}
              onAction={handleImportAllNew}
            />
          </div>
        </div>
          </>
        )}
      </motion.div>
    </motion.div>
  );
}
