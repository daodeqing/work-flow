import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import {
  Archive,
  ArrowUpRight,
  ChevronDown,
  ChevronRight,
  Clock,
  Copy,
  FileText,
  FolderKanban,
  RefreshCw,
  Search,
  ShieldAlert,
  X,
} from 'lucide-react';
import { hubApi } from '../api/client';
import { CLIENT_BRAND_THEMES, ClientSourceBadge } from '../components/StatusBadge';
import { Button, MorphButton } from '../components/ui/Button';
import { useSlidingPill } from '../components/ui/SlidingPill';
import { useCardStagger } from '../components/ui/motion';
import { useI18n } from '../i18n';
import type {
  ClientSource,
  IndexSessionsResponse,
  PrimaryClient,
  ProjectDto,
  SessionDetailDto,
  SessionHitDto,
  SessionSearchResponse,
} from '../types/api';
import { matchProjectByPath, PRIMARY_CLIENT_IDS } from '../utils/projects';

const SESSION_CLIENT_FILTERS: ('' | PrimaryClient)[] = [
  '',
  ...PRIMARY_CLIENT_IDS,
];

interface SessionsViewProps {
  initialSessions?: SessionSearchResponse | null;
  hasAutoIndexed?: boolean;
  projects?: ProjectDto[];
  onOpenProject?: (project: ProjectDto) => void;
  onSessionsUpdated?: (res: SessionSearchResponse) => void;
  onAutoIndexed?: () => void;
  onIndexSessions?: () => Promise<IndexSessionsResponse>;
  onNotice: (msg: string) => void;
}

export function SessionsView({
  initialSessions,
  hasAutoIndexed = false,
  projects = [],
  onOpenProject,
  onSessionsUpdated,
  onAutoIndexed,
  onIndexSessions,
  onNotice,
}: SessionsViewProps) {
  const { tx, lang, clientLabel } = useI18n();
  const [query, setQuery] = useState('');
  const [client, setClient] = useState<'' | PrimaryClient>('');
  const [hits, setHits] = useState<SessionHitDto[]>(() => initialSessions?.hits ?? []);
  const [total, setTotal] = useState<number>(() => initialSessions?.total ?? 0);
  const [searching, setSearching] = useState(false);
  const [autoIndexing, setAutoIndexing] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [selectedHit, setSelectedHit] = useState<SessionHitDto | null>(
    () => initialSessions?.hits?.[0] ?? null,
  );
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [detail, setDetail] = useState<SessionDetailDto | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [instructionsExpanded, setInstructionsExpanded] = useState(false);
  const [exportingSingleId, setExportingSingleId] = useState<string | null>(null);
  const [exportingBatch, setExportingBatch] = useState(false);

  const autoIndexedOnceRef = useRef(false);
  const didMountFetchRef = useRef(false);
  const detailSeqRef = useRef(0);
  const filterNavRef = useRef<HTMLDivElement>(null);
  const filterPill = useSlidingPill(filterNavRef, `${client || 'all'}-${lang}`);
  const hitsRef = useRef<HTMLDivElement>(null);
  useCardStagger(hitsRef, '.session-hit-card', `${hits.length}-${client}`);

  useEffect(() => {
    if (initialSessions && !query && !client) {
      setHits(initialSessions.hits);
      setTotal(initialSessions.total);
      setSelectedHit((prev) =>
        prev
          ? initialSessions.hits.find((h) => h.id === prev.id) ??
            initialSessions.hits[0] ??
            null
          : initialSessions.hits[0] ?? null,
      );
    }
  }, [client, initialSessions, query]);

  const runSearch = useCallback(
    async (
      qVal: string,
      clientVal: '' | PrimaryClient,
      allowAutoIndex = false,
    ) => {
      setSearching(true);
      setErrorMsg(null);
      try {
        const res = await hubApi.searchSessions(qVal, clientVal as ClientSource | '');
        if (
          allowAutoIndex &&
          !autoIndexedOnceRef.current &&
          !hasAutoIndexed &&
          ((res.total === 0 && !qVal && !clientVal) || res.needs_reindex)
        ) {
          autoIndexedOnceRef.current = true;
          setAutoIndexing(true);
          try {
            const idxRes = await (onIndexSessions
              ? onIndexSessions()
              : hubApi.indexSessions());
            onAutoIndexed?.();
            const after =
              idxRes.indexed_files === 0 &&
              res.total === 0 &&
              !res.needs_reindex &&
              !qVal &&
              !clientVal
                ? res
                : await hubApi.searchSessions(qVal, clientVal as ClientSource | '');
            setHits(after.hits);
            setTotal(after.total);
            setSelectedIds((prev) =>
              prev.filter((id) => after.hits.some((h) => h.id === id)),
            );
            setSelectedHit((prev) => {
              if (!prev) return after.hits[0] ?? null;
              return after.hits.find((h) => h.id === prev.id) ?? after.hits[0] ?? null;
            });
            if (!qVal && !clientVal) {
              onSessionsUpdated?.(after);
            }
            return;
          } finally {
            setAutoIndexing(false);
          }
        }

        setHits(res.hits);
        setTotal(res.total);
        setSelectedIds((prev) =>
          prev.filter((id) => res.hits.some((h) => h.id === id)),
        );
        setSelectedHit((prev) => {
          if (!prev) return res.hits[0] ?? null;
          return res.hits.find((h) => h.id === prev.id) ?? res.hits[0] ?? null;
        });
        if (!qVal && !clientVal) {
          onSessionsUpdated?.(res);
        }
      } catch (err) {
        setErrorMsg(
          err instanceof Error ? err.message : tx('会话检索失败', 'Session search failed'),
        );
      } finally {
        setSearching(false);
      }
    },
    [hasAutoIndexed, onAutoIndexed, onIndexSessions, onSessionsUpdated, tx],
  );

  useEffect(() => {
    const alreadyAutoIndexed = hasAutoIndexed || autoIndexedOnceRef.current;
    if (!didMountFetchRef.current) {
      didMountFetchRef.current = true;
      const shouldAutoIndexEmpty =
        initialSessions?.total === 0 && !alreadyAutoIndexed;
      if (
        !initialSessions ||
        (initialSessions.needs_reindex && !alreadyAutoIndexed) ||
        shouldAutoIndexEmpty
      ) {
        void runSearch('', '', !alreadyAutoIndexed);
      }
      return;
    }
    if (initialSessions?.needs_reindex && !alreadyAutoIndexed) {
      void runSearch('', '', true);
    }
  }, [hasAutoIndexed, initialSessions, runSearch]);

  useEffect(() => {
    setInstructionsExpanded(false);
    setDetailError(null);
    const activeId = selectedHit?.id ?? null;
    if (!activeId) {
      setDetail(null);
      setDetailLoading(false);
      return;
    }

    const seq = ++detailSeqRef.current;
    const controller = new AbortController();
    setDetailLoading(true);
    setDetail((prev) => (prev?.id === activeId ? prev : null));

    void hubApi
      .getSessionDetail(activeId, controller.signal)
      .then((res) => {
        if (controller.signal.aborted || seq !== detailSeqRef.current) return;
        setDetail(res);
      })
      .catch((err) => {
        if (
          controller.signal.aborted ||
          seq !== detailSeqRef.current ||
          (err instanceof DOMException && err.name === 'AbortError')
        ) {
          return;
        }
        setDetailError(
          err instanceof Error ? err.message : tx('详情加载失败', 'Failed to load detail'),
        );
      })
      .finally(() => {
        if (controller.signal.aborted || seq !== detailSeqRef.current) return;
        setDetailLoading(false);
      });

    return () => {
      controller.abort();
    };
  }, [selectedHit?.id, tx]);

  const handleSearch = (e: FormEvent) => {
    e.preventDefault();
    void runSearch(query, client, false);
  };

  const handleSelectClient = (nextClient: '' | PrimaryClient) => {
    setClient(nextClient);
    void runSearch(query, nextClient, false);
  };

  const handleIndex = async (): Promise<boolean> => {
    setErrorMsg(null);
    try {
      const res = await (onIndexSessions ? onIndexSessions() : hubApi.indexSessions());
      onNotice(
        tx(
          `已索引 ${res.indexed_files} 个会话（${res.indexed_messages} 条消息）`,
          `Indexed ${res.indexed_files} sessions (${res.indexed_messages} messages)`,
        ),
      );
      await runSearch(query, client, false);
      return true;
    } catch (err) {
      setErrorMsg(
        err instanceof Error ? err.message : tx('会话索引失败', 'Session indexing failed'),
      );
      return false;
    }
  };

  const visibleSelectedIds = useMemo(() => {
    if (selectedIds.length === 0 || hits.length === 0) return [];
    const hitSet = new Set(hits.map((h) => h.id));
    return selectedIds.filter((id) => hitSet.has(id));
  }, [hits, selectedIds]);

  const allVisibleSelected =
    hits.length > 0 && visibleSelectedIds.length === hits.length;

  const toggleSelectId = (id: string) => {
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  };

  const handleToggleSelectAll = () => {
    if (allVisibleSelected) {
      setSelectedIds([]);
    } else {
      setSelectedIds(hits.map((h) => h.id));
    }
  };

  const handleExportSingle = async (id: string) => {
    if (exportingSingleId) return;
    setExportingSingleId(id);
    try {
      const filename = await hubApi.exportSessionZip(id);
      onNotice(tx(`已导出 ${filename}`, `Exported ${filename}`));
    } catch (err) {
      onNotice(
        err instanceof Error ? err.message : tx('导出 ZIP 失败', 'ZIP export failed'),
      );
    } finally {
      setExportingSingleId(null);
    }
  };

  const handleExportBatch = async () => {
    if (exportingBatch || visibleSelectedIds.length === 0) return;
    setExportingBatch(true);
    try {
      const filename = await hubApi.exportSessionsZip(visibleSelectedIds);
      onNotice(
        tx(
          `已打包导出 ${visibleSelectedIds.length} 条会话 (${filename})`,
          `Exported ${visibleSelectedIds.length} sessions (${filename})`,
        ),
      );
    } catch (err) {
      onNotice(
        err instanceof Error ? err.message : tx('批量导出 ZIP 失败', 'Batch ZIP export failed'),
      );
    } finally {
      setExportingBatch(false);
    }
  };

  const roleLabel = (role: string) => {
    switch (role.toLowerCase()) {
      case 'user':
        return tx('用户', 'User');
      case 'assistant':
        return tx('助手', 'Assistant');
      case 'tool':
        return tx('工具', 'Tool');
      default:
        return role;
    }
  };

  const roleBadgeClass = (role: string) => {
    switch (role.toLowerCase()) {
      case 'user':
        return 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]';
      case 'tool':
        return 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]';
      default:
        return 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]';
    }
  };

  const handleCopyFullTranscript = () => {
    const activeDetail = detail && detail.id === selectedHit?.id ? detail : null;
    const text =
      activeDetail && activeDetail.messages.length > 0
        ? activeDetail.messages
            .map((m) => {
              const ts = m.timestamp ? ` ${m.timestamp.slice(0, 19).replace('T', ' ')}` : '';
              return `[${roleLabel(m.role)}${ts}]\n${m.content}`;
            })
            .join('\n\n')
        : selectedHit?.snippet ?? '';
    void navigator.clipboard?.writeText(text);
    onNotice(tx('已复制完整对话', 'Copied conversation'));
  };

  const matchedProject = useMemo(
    () => (selectedHit ? matchProjectByPath(projects, selectedHit.project_path) : null),
    [projects, selectedHit],
  );

  const activeDetail = detail && detail.id === selectedHit?.id ? detail : null;

  return (
    <div className="space-y-6">
      {/* Unified Single-Row Masthead */}
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
            {tx('会话检索', 'Sessions')}
          </h1>
          <span className="rounded-full border border-[#E3E8F0] bg-white px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums">
            {autoIndexing
              ? tx('索引中…', 'Indexing...')
              : tx(`${total} 条`, `${total}`)}
          </span>
        </div>

        <MorphButton
          variant="primary"
          size="sm"
          idleLabel={tx('刷新索引', 'Re-index')}
          loadingLabel={tx('索引中…', 'Indexing...')}
          successLabel={tx('已完成', 'Indexed')}
          idleIcon={<RefreshCw className="h-3.5 w-3.5" />}
          onAction={handleIndex}
        />
      </div>

      {/* Search + 4-Client Sliding-Pill Filter */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <form
          onSubmit={handleSearch}
          className="flex min-w-0 flex-1 items-center gap-2 sm:max-w-md"
        >
          <div className="rubber-search-wrap min-w-0 flex-1">
            <Search className="rubber-search-icon pointer-events-none absolute left-3 top-2.5 h-4 w-4 text-[#526074]" />
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={tx('搜索会话…', 'Search sessions...')}
              className="rubber-input w-full rounded-xl border border-[#D6DCE6] bg-white pl-9 pr-3 py-1.5 text-[13.5px] text-[#0F172A] focus:outline-none"
            />
          </div>
          <Button type="submit" variant="secondary" size="sm" loading={searching}>
            {tx('搜索', 'Search')}
          </Button>
        </form>

        <div
          ref={filterNavRef}
          data-testid="session-client-filter"
          role="group"
          aria-label={tx('按客户端筛选', 'Filter by client')}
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
          {SESSION_CLIENT_FILTERS.map((c) => {
            const key = c || 'all';
            const active = client === c;
            const brand = c ? CLIENT_BRAND_THEMES[c] : null;
            return (
              <button
                key={key}
                type="button"
                data-pill-key={`${key}-${lang}`}
                onClick={() => handleSelectClient(c)}
                className={`tactile-press relative z-10 inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-[12.5px] font-semibold ${
                  active
                    ? `${filterPill.ready ? 'bg-transparent' : 'bg-white'} text-[#0F172A]`
                    : 'text-[#475569] hover:text-[#0F172A]'
                }`}
              >
                {brand && <span className={`h-2 w-2 rounded-full ${brand.dotCls}`} />}
                <span>{c ? clientLabel(c) : tx('全部', 'All')}</span>
              </button>
            );
          })}
        </div>
      </div>

      {/* Multi-select Batch Export Toolbar */}
      {hits.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-y border-[#E3E8F0] py-2">
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              variant="secondary"
              size="xs"
              onClick={handleToggleSelectAll}
            >
              {allVisibleSelected
                ? tx('取消全选', 'Unselect')
                : tx('全选', 'Select All')}
            </Button>
            {visibleSelectedIds.length > 0 && (
              <>
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  onClick={() => setSelectedIds([])}
                >
                  {tx('清空', 'Clear')}
                </Button>
                <span className="text-[12.5px] font-medium text-[#475569] tabular-nums">
                  {tx(`已选 ${visibleSelectedIds.length}`, `${visibleSelectedIds.length} selected`)}
                </span>
              </>
            )}
          </div>

          {visibleSelectedIds.length > 0 && (
            <Button
              type="button"
              variant="primary"
              size="xs"
              data-testid="sessions-batch-export-btn"
              leadingIcon={<Archive className="h-3.5 w-3.5" />}
              loading={exportingBatch}
              onClick={() => void handleExportBatch()}
            >
              {tx(`批量导出 (${visibleSelectedIds.length})`, `Export (${visibleSelectedIds.length})`)}
            </Button>
          )}
        </div>
      )}

      {errorMsg && (
        <div className="panel-enter rounded-xl border border-[#FECDD3] bg-[#FFF1F2] px-4 py-2.5 text-[13px] text-[#BE123C]">
          {errorMsg}
        </div>
      )}

      {/* Split-Pane Session List + Preview Drawer */}
      <div className="flex flex-col lg:flex-row items-start gap-5">
        <div ref={hitsRef} className="min-w-0 flex-1 w-full space-y-3">
          {hits.length === 0 ? (
            <div className="surface-card rounded-2xl p-10 text-center text-[14px] text-[#526074]">
              {autoIndexing
                ? tx('正在扫描会话…', 'Scanning sessions...')
                : tx('暂无会话记录', 'No sessions')}
            </div>
          ) : (
            hits.map((hit) => {
              const snippet =
                hit.snippet.length > 200
                  ? `${hit.snippet.slice(0, 200)}…`
                  : hit.snippet;
              const isSelected = selectedHit?.id === hit.id;
              const isChecked = selectedIds.includes(hit.id);
              return (
                <article
                  key={hit.id}
                  data-testid={`session-hit-${hit.id}`}
                  onClick={() => setSelectedHit(hit)}
                  className={`session-hit-card surface-card tactile-card-press cursor-pointer rounded-2xl border p-4 space-y-2 min-w-0 ${
                    isSelected
                      ? 'border-[#2563EB] ring-2 ring-[#3B82F6]/20'
                      : 'border-[#E3E8F0]'
                  }`}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2.5 min-w-0 flex-1">
                      <input
                        type="checkbox"
                        data-testid={`session-select-${hit.id}`}
                        checked={isChecked}
                        aria-label={hit.title || hit.session_id}
                        onClick={(e) => e.stopPropagation()}
                        onChange={() => toggleSelectId(hit.id)}
                        className="h-4 w-4 shrink-0 rounded border-[#CBD5E1] text-[#2563EB] accent-[#2563EB]"
                      />
                      <ClientSourceBadge source={hit.client_source} compact />
                      <h2 className="text-[14.5px] font-semibold text-[#0F172A] break-words min-w-0">
                        {hit.title || hit.session_id}
                      </h2>
                    </div>
                    {hit.timestamp && (
                      <span className="text-[12px] text-[#526074] tabular-nums shrink-0">
                        {hit.timestamp.slice(0, 16).replace('T', ' ')}
                      </span>
                    )}
                  </div>
                  {snippet && (
                    <div className="text-[13px] leading-[1.6] text-[#475569] line-clamp-2 break-words pl-6.5">
                      {snippet}
                    </div>
                  )}
                  {hit.project_path && (
                    <div className="font-mono text-[11.5px] text-[#526074] truncate pl-6.5">
                      {hit.project_path}
                    </div>
                  )}
                </article>
              );
            })
          )}
        </div>

        {/* Sticky Session Preview Drawer */}
        {selectedHit && (
          <aside
            data-testid="session-preview-drawer"
            className="drawer-slide-in w-full lg:w-[440px] xl:w-[500px] shrink-0 min-w-0 lg:sticky lg:top-[68px] lg:max-h-[calc(100vh-88px)] flex flex-col surface-card overflow-hidden rounded-2xl border border-[#CBD5E1] shadow-[0_14px_38px_-14px_rgb(15_23_42/0.14)]"
          >
            <div className="flex items-start justify-between gap-2 border-b border-[#E3E8F0] bg-white px-5 py-4">
              <div className="min-w-0 flex-1 space-y-1.5">
                <div className="flex flex-wrap items-center gap-2">
                  <ClientSourceBadge source={selectedHit.client_source} compact />
                  {selectedHit.timestamp && (
                    <span className="inline-flex items-center gap-1 text-[12px] text-[#526074] tabular-nums">
                      <Clock className="h-3.5 w-3.5" />
                      <span>{selectedHit.timestamp.slice(0, 19).replace('T', ' ')}</span>
                    </span>
                  )}
                </div>
                <h3 className="text-[15.5px] font-semibold leading-snug text-[#0F172A] break-words">
                  {activeDetail?.title || selectedHit.title || selectedHit.session_id}
                </h3>
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <Button
                  type="button"
                  variant="secondary"
                  size="xs"
                  data-testid="session-export-zip-btn"
                  leadingIcon={<Archive className="h-3.5 w-3.5" />}
                  loading={exportingSingleId === selectedHit.id}
                  onClick={() => void handleExportSingle(selectedHit.id)}
                >
                  {tx('导出 ZIP', 'Export ZIP')}
                </Button>
                <button
                  type="button"
                  aria-label={tx('关闭', 'Close')}
                  onClick={() => setSelectedHit(null)}
                  className="tactile-press rounded-lg p-1.5 text-[#526074] hover:bg-[#F1F4F9] hover:text-[#0F172A]"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>
            </div>

            <div className="flex-1 min-h-0 overflow-y-auto overscroll-contain px-5 py-4 space-y-4">
              {matchedProject && onOpenProject && (
                <div className="rounded-xl border border-[#BFDBFE] bg-[#EFF6FF]/70 px-3.5 py-2.5 flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    <FolderKanban className="h-4 w-4 shrink-0 text-[#2563EB]" />
                    <span className="text-[13px] font-semibold text-[#1E3A8A] truncate">
                      {matchedProject.name}
                    </span>
                  </div>
                  <Button
                    variant="secondary"
                    size="xs"
                    leadingIcon={<ArrowUpRight className="h-3 w-3" />}
                    onClick={() => onOpenProject(matchedProject)}
                  >
                    {tx('打开', 'Open')}
                  </Button>
                </div>
              )}

              <div className="space-y-1.5">
                <div className="flex items-center justify-between text-[12.5px]">
                  <span className="font-semibold text-[#334155]">
                    {tx('路径', 'Path')}
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      void navigator.clipboard?.writeText(selectedHit.source_path);
                      onNotice(tx('已复制路径', 'Copied path'));
                    }}
                    className="tactile-press inline-flex items-center gap-1 text-[12px] font-semibold text-[#2563EB] hover:underline"
                  >
                    <Copy className="h-3 w-3" />
                    <span>{tx('复制', 'Copy')}</span>
                  </button>
                </div>
                <div className="rounded-lg border border-[#E3E8F0] bg-[#F8FAFC] px-3 py-2 font-mono text-[11.5px] text-[#475569] break-all">
                  {selectedHit.source_path}
                </div>
              </div>

              {activeDetail && activeDetail.source_available === false && (
                <div className="flex items-center gap-1.5 rounded-lg border border-[#FDE68A] bg-[#FFFBEB] px-3 py-2 text-[12px] text-[#92400E]">
                  <ShieldAlert className="h-3.5 w-3.5 shrink-0" />
                  <span>{tx('源文件缺失（缓存）', 'Source missing (cached)')}</span>
                </div>
              )}

              {/* Collapsible System Injected Instructions (collapsed by default) */}
              {activeDetail && activeDetail.injected_instructions.length > 0 && (
                <div
                  data-testid="session-injected-instructions"
                  className="rounded-xl border border-[#E3E8F0] bg-[#F8FAFC] overflow-hidden"
                >
                  <button
                    type="button"
                    data-testid="toggle-injected-instructions"
                    aria-expanded={instructionsExpanded}
                    onClick={() => setInstructionsExpanded((prev) => !prev)}
                    className="flex w-full items-center justify-between gap-2 px-3.5 py-2.5 text-left text-[12.5px] font-semibold text-[#334155] hover:bg-[#F1F4F9]"
                  >
                    <span className="inline-flex items-center gap-1.5">
                      {instructionsExpanded ? (
                        <ChevronDown className="h-3.5 w-3.5 text-[#526074]" />
                      ) : (
                        <ChevronRight className="h-3.5 w-3.5 text-[#526074]" />
                      )}
                      <span>
                        {tx(
                          `系统指令 (${activeDetail.injected_instructions.length})`,
                          `System Instructions (${activeDetail.injected_instructions.length})`,
                        )}
                      </span>
                    </span>
                    <span className="text-[11.5px] font-medium text-[#526074]">
                      {instructionsExpanded ? tx('收起', 'Hide') : tx('展开', 'Show')}
                    </span>
                  </button>
                  {instructionsExpanded && (
                    <div
                      data-testid="injected-instructions-body"
                      className="max-h-[260px] overflow-y-auto border-t border-[#E3E8F0] bg-white p-3 space-y-2.5"
                    >
                      {activeDetail.injected_instructions.map((ins, idx) => (
                        <div
                          key={`${ins.kind}-${idx}`}
                          className="space-y-1 border-b border-[#EEF2F7] pb-2.5 last:border-b-0 last:pb-0"
                        >
                          <div className="font-mono text-[11px] font-semibold text-[#526074]">
                            {ins.kind}
                          </div>
                          <div className="editorial-prose whitespace-pre-wrap break-words text-[12.5px] text-[#334155]">
                            {ins.content}
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}

              {/* Full Conversation Messages */}
              <div className="space-y-2.5 pt-1">
                <div className="flex items-center justify-between text-[13px]">
                  <span className="inline-flex items-center gap-1.5 font-semibold text-[#0F172A]">
                    <FileText className="h-3.5 w-3.5 text-[#2563EB]" />
                    <span>
                      {activeDetail &&
                      activeDetail.source_available === false &&
                      activeDetail.message_count > activeDetail.messages.length
                        ? tx(
                            `对话 (缓存 · 原 ${activeDetail.message_count} 条)`,
                            `Messages (cached · ${activeDetail.message_count})`,
                          )
                        : tx(
                            `对话 (${activeDetail?.messages.length ?? 0})`,
                            `Messages (${activeDetail?.messages.length ?? 0})`,
                          )}
                    </span>
                  </span>
                  <button
                    type="button"
                    onClick={handleCopyFullTranscript}
                    className="tactile-press text-[12px] font-semibold text-[#2563EB] hover:underline"
                  >
                    {tx('复制', 'Copy')}
                  </button>
                </div>

                {detailLoading && !activeDetail ? (
                  <div className="py-6 text-center text-[13px] text-[#526074]">
                    {tx('加载中…', 'Loading...')}
                  </div>
                ) : detailError && !activeDetail ? (
                  <div className="space-y-2.5">
                    <div className="rounded-xl border border-[#FECDD3] bg-[#FFF1F2] px-3.5 py-2 text-[12.5px] text-[#BE123C]">
                      {detailError}
                    </div>
                    <div className="editorial-prose rounded-xl border border-[#E3E8F0] bg-[#F8FAFC] p-3.5 text-[13px] text-[#1E293B] whitespace-pre-wrap break-words">
                      {selectedHit.snippet || tx('（无内容）', '(No content)')}
                    </div>
                  </div>
                ) : activeDetail && activeDetail.messages.length > 0 ? (
                  <div className="divide-y divide-[#EEF2F7] border-t border-[#EEF2F7]">
                    {activeDetail.messages.map((msg) => (
                      <div
                        key={msg.index}
                        className="py-3.5 space-y-2 min-w-0"
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span
                            className={`inline-flex items-center rounded-md border px-2 py-0.5 text-[11.5px] font-semibold ${roleBadgeClass(msg.role)}`}
                          >
                            {roleLabel(msg.role)}
                          </span>
                          {msg.timestamp && (
                            <span className="text-[11.5px] text-[#526074] tabular-nums">
                              {msg.timestamp.slice(0, 19).replace('T', ' ')}
                            </span>
                          )}
                        </div>
                        <div className="editorial-prose text-[13.5px] text-[#1E293B] whitespace-pre-wrap break-words">
                          {msg.content}
                        </div>
                      </div>
                    ))}
                  </div>
                ) : (
                  <div className="py-4 text-[13px] text-[#526074]">
                    {tx('（无对话正文）', '(No messages)')}
                  </div>
                )}
              </div>
            </div>
          </aside>
        )}
      </div>
    </div>
  );
}
