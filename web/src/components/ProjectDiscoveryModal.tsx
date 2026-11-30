import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  CheckCircle2,
  Download,
  FolderCheck,
  FolderX,
  MessageSquare,
  Radar,
  RefreshCw,
  Search,
  Sparkles,
  X,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { toast } from 'sonner';
import { hubApi } from '../api/client';
import { useI18n } from '../i18n';
import type {
  ClientSource,
  DiscoveredProjectDto,
  ImportProjectItem,
  ProjectDiscoveryResult,
  ProjectStatus,
  WatcherStatusDto,
} from '../types/api';
import { ProjectSparkline } from './Charts';
import {
  CLIENT_BRAND_THEMES,
  ClientSourceBadge,
  PROJECT_STATUS_THEMES,
} from './StatusBadge';
import { Button, MorphButton, OdometerNumber } from './ui/Button';
import { LottieEmptyOrbit } from './ui/LottieMicro';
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

export interface ProjectDiscoveryModalProps {
  open: boolean;
  watcherStatus?: WatcherStatusDto | null;
  onSyncNow?: () => Promise<void>;
  onClose: () => void;
  onImported: () => void;
  onNotice: (msg: string) => void;
}

export function ProjectDiscoveryModal({
  open,
  watcherStatus,
  onSyncNow,
  onClose,
  onImported,
  onNotice,
}: ProjectDiscoveryModalProps) {
  return (
    <AnimatePresence>
      {open && (
        <ProjectDiscoveryDialog
          key="project-discovery-dialog"
          watcherStatus={watcherStatus}
          onSyncNow={onSyncNow}
          onClose={onClose}
          onImported={onImported}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>
  );
}

function ProjectDiscoveryDialog({
  watcherStatus,
  onSyncNow,
  onClose,
  onImported,
  onNotice,
}: Omit<ProjectDiscoveryModalProps, 'open'>) {
  const { tx, lang, statusLabel, clientLabel } = useI18n();

  const [loading, setLoading] = useState(true);
  const [syncing, setSyncing] = useState(false);
  const [result, setResult] = useState<ProjectDiscoveryResult | null>(null);
  const [clientFilter, setClientFilter] = useState<'all' | ClientSource>('all');
  const [search, setSearch] = useState('');
  const [onlyNew, setOnlyNew] = useState(false);

  const [selectedPaths, setSelectedPaths] = useState<Set<string>>(new Set());
  const [statusOverrides, setStatusOverrides] = useState<Record<string, ProjectStatus>>({});

  const runDiscovery = useCallback(async () => {
    setLoading(true);
    try {
      const data = await hubApi.discoverProjects();
      setResult(data);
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
      toast.error(
        err instanceof Error
          ? err.message
          : tx('扫描本地客户端项目失败', 'Failed to scan local client projects'),
      );
    } finally {
      setLoading(false);
    }
  }, [tx]);

  useEffect(() => {
    void runDiscovery();
  }, [runDiscovery]);

  useModalLayer('project-discovery-modal', onClose);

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
      initial={{ opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="fixed inset-0 z-[1050] flex items-center justify-center bg-[#0F172A]/45 px-3 py-4 sm:px-6"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.div
        data-testid="project-discovery-modal"
        role="dialog"
        aria-modal="true"
        aria-label={tx('扫描项目', 'Discover Projects')}
        initial={{ opacity: 0, scale: 0.96, y: 10 }}
        animate={{ opacity: 1, scale: 1, y: 0, transition: SPRING_MODAL_ENTER }}
        exit={{ opacity: 0, scale: 0.97, y: 4, transition: FAST_EXIT_TRANSITION }}
        className="relative flex max-h-[88vh] w-full max-w-4xl flex-col overflow-hidden rounded-2xl border border-[#CBD5E1] bg-white shadow-[0_24px_64px_-16px_rgb(15_23_42/0.26)]"
      >
        {/* Header */}
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[#E5E9F0] bg-[#FAFBFD] px-6 py-4">
          <div className="flex items-center gap-3 min-w-0">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-[#0F172A] text-white shadow-xs">
              <Radar className="h-4.5 w-4.5" />
            </div>
            <div className="min-w-0">
              <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-[#0F172A]">
                {tx('项目发现与同步', 'Discover & Sync')}
              </h2>
              {watcherStatus && (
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
                {tx('增量同步', 'Sync')}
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
            <button
              type="button"
              onClick={onClose}
              aria-label={tx('关闭', 'Close')}
              className="tactile-press rounded-lg p-1.5 text-[#526074] hover:bg-[#F1F4F9] hover:text-[#0F172A]"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {/* Client filter pills + stats bar */}
        <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-[#E6EDF7] bg-[#F8FAFD] px-5 py-3">
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() => setClientFilter('all')}
              className={`tactile-press inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-[12px] font-semibold ${
                clientFilter === 'all'
                  ? 'border-[#2563EB] bg-gradient-to-r from-[#2563EB] to-[#0EA5E9] text-white shadow-xs'
                  : 'border-[#DCE4F0] bg-white text-[#475569] hover:border-[#93C5FD]'
              }`}
            >
              <span>{tx('全部', 'All')}</span>
              <span className="tabular-nums opacity-90">{result?.total_discovered ?? 0}</span>
            </button>

            {scannedClients.map((sc) => {
              const theme = CLIENT_BRAND_THEMES[sc.client] ?? CLIENT_BRAND_THEMES.manual;
              const active = clientFilter === sc.client;
              return (
                <button
                  key={sc.client}
                  type="button"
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
            <div className="rubber-search-wrap w-44 sm:w-52">
              <Search className="rubber-search-icon pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-[#64748B]" />
              <input
                type="text"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder={tx('搜索项目…', 'Search...')}
                className="rubber-input w-full rounded-lg border border-[#D5DFEE] bg-white pl-8 pr-2.5 py-1 text-[12.5px] text-[#0F172A] focus:outline-none"
              />
            </div>

            <button
              type="button"
              onClick={() => setOnlyNew((v) => !v)}
              className={`tactile-press rounded-lg border px-2.5 py-1 text-[12px] font-semibold ${
                onlyNew
                  ? 'border-[#7C3AED] bg-[#F5F3FF] text-[#6D28D9]'
                  : 'border-[#D5DFEE] bg-white text-[#475569] hover:text-[#0F172A]'
              }`}
            >
              {tx('仅未导入', 'New')}
            </button>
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
        <div className="flex-1 overflow-y-auto px-5 py-3.5 space-y-2.5 bg-[#F6F9FE]/70">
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
          ) : filteredProjects.length === 0 ? (
            <div className="rounded-xl border border-[#DCE4F0] bg-white p-8 text-center space-y-2.5">
              <LottieEmptyOrbit tone="violet" size={50} />
              <div className="text-[14px] font-semibold text-[#0F172A]">
                {allProjects.length === 0
                  ? tx('未发现项目', 'No projects found')
                  : tx('无匹配项目', 'No matches')}
              </div>
            </div>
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
                            aria-label={tx('已纳入', 'Tracked')}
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
                              {tx('已纳入', 'Tracked')}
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
        <div className="flex flex-wrap items-center justify-between gap-2.5 border-t border-[#E6EDF7] bg-white px-5 py-3.5">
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
      </motion.div>
    </motion.div>
  );
}
