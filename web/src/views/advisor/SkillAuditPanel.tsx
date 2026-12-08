import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  RefreshCw,
  Search,
  X,
} from '../../assets/work-flow-action-icons';
import { openExternalUrl } from '../../api/client';
import { intelligenceApi } from '../../api/intelligence';
import { SkillSparkline, skillTrendBadge } from '../../components/EvidenceCapsules';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button } from '../../components/ui/Button';
import { EmptyState } from '../../components/ui/EmptyState';
import { Skeleton, SkeletonCard } from '../../components/ui/Skeleton';
import { useI18n } from '../../i18n';
import { createSeqGuard } from '../../lib/workflowDraft';
import { formatShortPath } from '../../utils/path';
import type {
  ClientSource,
  SimulateSkillTriggerResponse,
  SkillAuditItemDto,
  SkillAuditOverviewDto,
  SkillRoutingMode,
  SkillUserReviewDto,
  WfSkillRouterStatusResponse,
} from '../../types/api';

export interface SkillAuditPanelProps {
  audit: SkillAuditOverviewDto | null;
  loading: boolean;
  initialQuery?: string | null;
  onClearInitialQuery?: () => void;
  onRefresh: () => void;
  onOptimisticReviewChange?: (slug: string, review: SkillUserReviewDto) => void;
  onNotice?: (msg: string) => void;
}

type SkillFilterKind = 'all' | 'core' | 'idle' | 'routed' | 'drift' | 'overlap';
type SkillSortKey = 'usage' | 'tokens';

function safeNum(val: number | null | undefined, fallback = 0): number {
  return typeof val === 'number' && Number.isFinite(val) ? val : fallback;
}

function SkillAuditSkeleton({ label }: { label: string }) {
  return (
    <div
      role="status"
      aria-live="polite"
      aria-busy="true"
      aria-label={label}
      data-testid="skill-audit-skeleton"
      data-skeleton="true"
      className="space-y-4"
    >
      <span className="sr-only">{label}</span>
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <div className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
          <div className="flex items-center justify-between gap-2">
            <Skeleton className="h-4 w-32" rounded="md" />
            <Skeleton className="h-4 w-44 max-w-[55%]" rounded="full" />
          </div>
          <Skeleton className="h-9 w-full" rounded="lg" />
          <Skeleton className="h-9 w-5/6" rounded="lg" />
        </div>
        <div className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
          <Skeleton className="h-4 w-36" rounded="md" />
          <Skeleton className="h-3 w-64 max-w-[85%]" rounded="sm" />
          <div className="flex gap-2">
            <Skeleton className="h-9 flex-1" rounded="lg" />
            <Skeleton className="h-9 w-24 shrink-0" rounded="lg" />
            <Skeleton className="h-9 w-16 shrink-0" rounded="lg" />
          </div>
        </div>
      </div>

      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex items-center justify-between gap-2">
          <Skeleton className="h-4 w-40" rounded="md" />
          <Skeleton className="h-3.5 w-28" rounded="sm" />
        </div>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-5">
          {[0, 1, 2, 3, 4].map((idx) => (
            <div key={idx} className="rounded-xl border border-[#E3E8F0] p-2.5 space-y-2">
              <Skeleton className="h-3.5 w-24" rounded="sm" />
              <Skeleton className="h-1.5 w-full" rounded="full" />
              <Skeleton className="h-3 w-16" rounded="sm" />
            </div>
          ))}
        </div>
      </div>

      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap gap-1.5">
            {[0, 1, 2, 3, 4].map((idx) => (
              <Skeleton key={idx} className="h-7 w-18" rounded="lg" />
            ))}
          </div>
          <Skeleton className="h-7 w-24" rounded="lg" />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Skeleton className="h-9 w-72 max-w-full" rounded="lg" />
          <Skeleton className="h-9 w-28" rounded="lg" />
        </div>
      </div>

      <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
        {[0, 1, 2, 3].map((idx) => (
          <SkeletonCard key={idx} lines={2} showFooter />
        ))}
      </div>
    </div>
  );
}

export function SkillAuditPanel({
  audit,
  loading,
  initialQuery,
  onClearInitialQuery,
  onRefresh,
  onNotice,
}: SkillAuditPanelProps) {
  const { tx } = useI18n();
  const [filterQ, setFilterQ] = useState(() => initialQuery?.trim() ?? '');
  const [filterKind, setFilterKind] = useState<SkillFilterKind>('all');
  const [sortBy, setSortBy] = useState<SkillSortKey>('usage');
  const [activeOverlapPair, setActiveOverlapPair] = useState<[string, string] | null>(null);

  const [triggerPrompt, setTriggerPrompt] = useState('');
  const [triggerClient, setTriggerClient] = useState<ClientSource | ''>('');
  const [triggerResult, setTriggerResult] = useState<SimulateSkillTriggerResponse | null>(null);
  const [triggerBusy, setTriggerBusy] = useState(false);

  const [routerStatus, setRouterStatus] = useState<WfSkillRouterStatusResponse | null>(null);
  const [routerSyncing, setRouterSyncing] = useState(false);
  const [showTopTokens, setShowTopTokens] = useState(false);

  const [optimisticRouting, setOptimisticRouting] = useState<Record<string, SkillRoutingMode>>({});
  const [routingBusySlug, setRoutingBusySlug] = useState<string | null>(null);
  const [batchRoutingBusy, setBatchRoutingBusy] = useState(false);

  // Expandable lint warnings per skill slug
  const [expandedLintSlugs, setExpandedLintSlugs] = useState<Record<string, boolean>>({});

  // Refs for keyboard focus, smooth scroll, race-free simulator
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const cardsGridRef = useRef<HTMLDivElement | null>(null);
  const triggerSeqRef = useRef(createSeqGuard());
  const triggerAbortRef = useRef<AbortController | null>(null);
  const mountedRef = useRef(true);

  const notify = useCallback(
    (msg: string) => {
      if (onNotice) {
        onNotice(msg);
      } else {
        toast.success(msg);
      }
    },
    [onNotice],
  );

  useEffect(() => {
    mountedRef.current = true;
    const seqGuard = triggerSeqRef.current;
    return () => {
      mountedRef.current = false;
      seqGuard.invalidate();
      triggerAbortRef.current?.abort();
    };
  }, []);

  const fetchRouterStatus = useCallback(async () => {
    try {
      const res = await intelligenceApi.getSkillRouterStatus();
      if (mountedRef.current) setRouterStatus(res);
    } catch {
      // non-fatal
    }
  }, []);

  useEffect(() => {
    void fetchRouterStatus();
  }, [audit, fetchRouterStatus]);

  // Respect CommandPalette deep-link initialQuery
  useEffect(() => {
    if (!initialQuery) return;
    setFilterQ(initialQuery.trim());
    setFilterKind('all');
    setActiveOverlapPair(null);
    onClearInitialQuery?.();
  }, [initialQuery, onClearInitialQuery]);

  // Focus search input on '/' key when not typing in an input
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== '/' || event.ctrlKey || event.metaKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      const tag = target?.tagName?.toLowerCase();
      if (
        tag === 'input' ||
        tag === 'textarea' ||
        tag === 'select' ||
        target?.isContentEditable
      ) {
        return;
      }
      event.preventDefault();
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  // Race-free trigger simulator runner (AbortController + monotonic seq guard)
  const runTriggerSimulation = useCallback(
    async (promptText: string, clientVal: ClientSource | '') => {
      const clean = promptText.trim();
      triggerAbortRef.current?.abort();
      if (!clean) {
        triggerSeqRef.current.invalidate();
        setTriggerResult(null);
        setTriggerBusy(false);
        return;
      }

      const controller = new AbortController();
      triggerAbortRef.current = controller;
      const seq = triggerSeqRef.current.next();
      setTriggerBusy(true);

      try {
        const res = await intelligenceApi.simulateSkillTrigger({
          prompt: clean,
          client: clientVal || null,
        });
        if (
          !mountedRef.current ||
          controller.signal.aborted ||
          !triggerSeqRef.current.isLatest(seq)
        ) {
          return;
        }
        setTriggerResult(res);
      } catch {
        // Ignore stale or aborted simulator errors
      } finally {
        if (mountedRef.current && triggerSeqRef.current.isLatest(seq)) {
          setTriggerBusy(false);
        }
      }
    },
    [],
  );

  // Clear previous result when prompt is emptied; simulation runs manually on click or Enter.
  useEffect(() => {
    if (!triggerPrompt.trim()) {
      triggerAbortRef.current?.abort();
      triggerSeqRef.current.invalidate();
      setTriggerResult(null);
      setTriggerBusy(false);
    }
  }, [triggerPrompt]);

  const effectiveSkills = useMemo(() => {
    const raw = audit?.skills ?? [];
    if (Object.keys(optimisticRouting).length === 0) {
      return raw;
    }
    return raw.map((s) => {
      const routingOverride = optimisticRouting[s.slug];
      if (!routingOverride) return s;
      return {
        ...s,
        routing_mode: routingOverride,
      };
    });
  }, [audit?.skills, optimisticRouting]);

  const overlapSlugs = useMemo(() => {
    const set = new Set<string>();
    for (const pair of audit?.overlap_pairs ?? []) {
      if (pair.skill_a) set.add(pair.skill_a);
      if (pair.skill_b) set.add(pair.skill_b);
    }
    return set;
  }, [audit?.overlap_pairs]);

  const topBootTaxOffenders = useMemo(() => {
    if (!audit) return [];
    return [...effectiveSkills]
      .filter((s) => safeNum(s.lint.description_tokens) > 0)
      .sort((a, b) => safeNum(b.lint.description_tokens) - safeNum(a.lint.description_tokens))
      .slice(0, 5);
  }, [audit, effectiveSkills]);

  useEffect(() => {
    setOptimisticRouting({});
  }, [audit]);

  const filterCounts = useMemo(() => {
    let core = 0;
    let idle = 0;
    let routed = 0;
    let drift = 0;
    let overlap = 0;
    for (const s of effectiveSkills) {
      if (s.usage.usage_tier === 'core') core += 1;
      if (s.usage.usage_tier === 'unused' || s.usage.usage_tier === 'dormant') idle += 1;
      if ((s.routing_mode ?? 'pinned') === 'routed') routed += 1;
      if (s.lint.cross_client_drift) drift += 1;
      if (overlapSlugs.has(s.slug) || overlapSlugs.has(s.name)) overlap += 1;
    }
    return { all: effectiveSkills.length, core, idle, routed, drift, overlap };
  }, [effectiveSkills, overlapSlugs]);

  const unusedWritableSlugs = useMemo(() => {
    return effectiveSkills
      .filter(
        (s) =>
          !s.readonly &&
          (s.routing_mode ?? 'pinned') === 'pinned' &&
          (s.usage.usage_tier === 'unused' || s.usage.usage_tier === 'dormant'),
      )
      .map((s) => s.slug);
  }, [effectiveSkills]);

  const visibleSkills = useMemo(() => {
    if (!audit) return [];
    const q = filterQ.trim().toLowerCase();
    const pairSet = activeOverlapPair
      ? new Set([activeOverlapPair[0].toLowerCase(), activeOverlapPair[1].toLowerCase()])
      : null;

    const filtered = effectiveSkills.filter((s) => {
      if (pairSet) {
        const matchesPair =
          pairSet.has(s.slug.toLowerCase()) || pairSet.has(s.name.toLowerCase());
        if (!matchesPair) return false;
      } else {
        if (filterKind === 'core' && s.usage.usage_tier !== 'core') return false;
        if (
          filterKind === 'idle' &&
          s.usage.usage_tier !== 'unused' &&
          s.usage.usage_tier !== 'dormant'
        ) {
          return false;
        }
        if (filterKind === 'routed' && (s.routing_mode ?? 'pinned') !== 'routed') return false;
        if (filterKind === 'drift' && !s.lint.cross_client_drift) return false;
        if (
          filterKind === 'overlap' &&
          !overlapSlugs.has(s.slug) &&
          !overlapSlugs.has(s.name)
        ) {
          return false;
        }
      }
      if (!q) return true;
      return (
        s.name.toLowerCase().includes(q) ||
        s.slug.toLowerCase().includes(q) ||
        s.description.toLowerCase().includes(q)
      );
    });

    return [...filtered].sort((a, b) => {
      if (sortBy === 'tokens') {
        return safeNum(b.lint.description_tokens) - safeNum(a.lint.description_tokens);
      }
      const usageDiff = safeNum(b.usage.mentions_30d) - safeNum(a.usage.mentions_30d);
      if (usageDiff !== 0) return usageDiff;
      return safeNum(b.lint.description_tokens) - safeNum(a.lint.description_tokens);
    });
  }, [activeOverlapPair, audit, effectiveSkills, filterKind, filterQ, overlapSlugs, sortBy]);

  const handleSimulateTrigger = async (e: FormEvent) => {
    e.preventDefault();
    await runTriggerSimulation(triggerPrompt, triggerClient);
  };

  const handleSelectOverlapPair = (skillA: string, skillB: string) => {
    setActiveOverlapPair([skillA, skillB]);
    setFilterKind('all');
    setFilterQ('');
    window.requestAnimationFrame(() => {
      cardsGridRef.current?.scrollIntoView({ behavior: 'smooth', block: 'start' });
    });
  };

  const handleClearOverlapFilter = () => {
    setActiveOverlapPair(null);
    setFilterKind('all');
    setFilterQ('');
  };

  const handleChangeRoutingMode = async (skill: SkillAuditItemDto, nextMode: SkillRoutingMode) => {
    if ((skill.routing_mode ?? 'pinned') === nextMode) return;
    setRoutingBusySlug(skill.slug);
    setOptimisticRouting((prev) => ({ ...prev, [skill.slug]: nextMode }));
    try {
      await intelligenceApi.updateSkillRouting(skill.slug, nextMode);
      const label =
        nextMode === 'routed'
          ? tx('按需托管', 'Routed')
          : nextMode === 'disabled'
            ? tx('已禁用', 'Disabled')
            : tx('常驻', 'Pinned');
      notify(tx(`${skill.name} 已设为「${label}」`, `${skill.name} set to ${label}`));
      onRefresh();
    } catch (err) {
      setOptimisticRouting((prev) => {
        const next = { ...prev };
        delete next[skill.slug];
        return next;
      });
      toast.error(err instanceof Error ? err.message : tx('更新托管策略失败', 'Failed to update routing'));
    } finally {
      setRoutingBusySlug(null);
    }
  };

  const handleBatchOffloadUnused = async () => {
    if (unusedWritableSlugs.length === 0) return;
    setBatchRoutingBusy(true);
    try {
      const res = await intelligenceApi.batchUpdateSkillRouting(unusedWritableSlugs, 'routed');
      notify(
        tx(
          `已托管 ${res.updated.length} 个未用技能`,
          `Offloaded ${res.updated.length} unused skills`,
        ),
      );
      const failed = res.failed ?? [];
      if (failed.length > 0) {
        toast.warning(failed[0]);
      }
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('批量托管失败', 'Batch offload failed'));
    } finally {
      setBatchRoutingBusy(false);
    }
  };

  const handleSyncWfSkillRouter = async () => {
    setRouterSyncing(true);
    try {
      const res = await intelligenceApi.syncSkillRouter({
        client_ids: ['antigravity', 'codex', 'opencode'],
      });
      if (mountedRef.current) {
        setRouterStatus(res.status);
        notify(
          tx(
            `已同步 /wf-skill (${res.applied_files.length} 个文件)`,
            `Synced /wf-skill (${res.applied_files.length} file(s))`,
          ),
        );
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('同步失败', 'Sync failed'));
    } finally {
      if (mountedRef.current) setRouterSyncing(false);
    }
  };

  if (loading && !audit) {
    return (
      <SkillAuditSkeleton
        label={tx('扫描中…', 'Scanning…')}
      />
    );
  }

  if (!audit) return null;

  const totalDescTokens = Math.max(0, safeNum(audit.total_description_tokens));
  const routerClients = (routerStatus?.clients ?? []).filter((c) => c.detected);
  const visibleRouterClients =
    routerClients.length > 0 ? routerClients : (routerStatus?.clients ?? []);

  return (
    <div className="space-y-4">
      {/* 1. /wf-skill Cross-Client Router & Trigger Simulator */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2 min-w-0">
              <code className="rounded bg-[#EFF6FF] border border-[#BFDBFE] px-1.5 py-0.5 font-mono text-[12px] font-semibold text-[#1D4ED8]">
                /wf-skill
              </code>
              <button
                type="button"
                aria-expanded={showTopTokens}
                data-testid="skill-tokens-chip"
                onClick={() => setShowTopTokens((v) => !v)}
                className="cursor-pointer inline-flex items-center gap-1 rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2 py-0.5 font-mono text-[11px] font-medium text-[#475569] hover:border-[#93C5FD] hover:text-[#1D4ED8] tabular-nums"
              >
                <span>~{totalDescTokens} tok</span>
                {topBootTaxOffenders.length > 0 &&
                  (showTopTokens ? (
                    <ChevronUp className="h-3 w-3" />
                  ) : (
                    <ChevronDown className="h-3 w-3" />
                  ))}
              </button>
              {safeNum(audit.saved_description_tokens) > 0 && (
                <span
                  data-testid="skill-saved-tokens-badge"
                  title={tx('按需托管释放常驻上下文', 'Preload context saved by routing')}
                  className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2 py-0.5 text-[11px] font-semibold text-[#047857] tabular-nums"
                >
                  {tx(
                    `已省上下文 ~${safeNum(audit.saved_description_tokens)} tok`,
                    `Saved ~${safeNum(audit.saved_description_tokens)} tok`,
                  )}
                </span>
              )}
              {safeNum(audit.drift_count) > 0 && (
                <span className="text-[11px] font-medium text-[#92400E] tabular-nums">
                  {safeNum(audit.drift_count)} {tx('跨端不一致', 'drift')}
                </span>
              )}
            </div>

            <Button
              size="xs"
              variant="secondary"
              data-testid="skill-router-sync-btn"
              loading={routerSyncing}
              leadingIcon={<RefreshCw className="h-3 w-3" />}
              onClick={() => void handleSyncWfSkillRouter()}
            >
              {tx('同步 /wf-skill', 'Sync /wf-skill')}
            </Button>
          </div>

          {visibleRouterClients.length > 0 && (
            <div
              data-testid="skill-router-client-chips"
              className="flex flex-wrap items-center gap-1.5 text-[11px]"
            >
              {visibleRouterClients.map((c) => {
                const ready = c.command_installed && c.mcp_registered;
                const partial = c.command_installed || c.mcp_registered;
                const pathsHint = [
                  ...c.command_paths,
                  ...(c.mcp_config_path ? [c.mcp_config_path] : []),
                ]
                  .map(formatShortPath)
                  .join('\n');
                return (
                  <span
                    key={c.client_id}
                    title={pathsHint || undefined}
                    className={`inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 font-medium ${
                      ready
                        ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                        : partial
                          ? 'border-[#FCD34D] bg-[#FFFBEB] text-[#92400E]'
                          : 'border-[#E2E8F0] bg-[#F8FAFC] text-[#64748B]'
                    }`}
                  >
                    <span
                      className={`h-1.5 w-1.5 rounded-full ${
                        ready ? 'bg-[#10B981]' : partial ? 'bg-[#F59E0B]' : 'bg-[#94A3B8]'
                      }`}
                    />
                    <span>{c.name}</span>
                    {!ready && (
                      <span className="opacity-80">
                        {!c.command_installed ? tx('未同步', 'unsynced') : 'MCP'}
                      </span>
                    )}
                  </span>
                );
              })}
            </div>
          )}

          {showTopTokens && topBootTaxOffenders.length > 0 && (
            <div
              data-testid="skill-top-tokens-panel"
              className="flex flex-wrap items-center gap-1.5 border-t border-[#EEF2F7] pt-2 text-[11px]"
            >
              {topBootTaxOffenders.map((offender, idx) => {
                const tokens = safeNum(offender.lint.description_tokens);
                const isSelected = filterQ.trim().toLowerCase() === offender.slug.toLowerCase();
                return (
                  <button
                    key={offender.slug}
                    type="button"
                    aria-pressed={isSelected}
                    title={`${offender.name} (~${tokens} tok)`}
                    onClick={() => {
                      setActiveOverlapPair(null);
                      setFilterQ(isSelected ? '' : offender.slug);
                    }}
                    className={`cursor-pointer inline-flex items-center gap-1.5 rounded-lg border px-2 py-1 text-left transition-colors ${
                      isSelected
                        ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8]'
                        : 'border-[#E2E8F0] bg-[#FAFBFD] text-[#334155] hover:border-[#93C5FD]'
                    }`}
                  >
                    <span className="font-semibold truncate max-w-[140px]">
                      #{idx + 1} {offender.name}
                    </span>
                    <span className="font-mono text-[#64748B] tabular-nums">~{tokens} tok</span>
                  </button>
                );
              })}
            </div>
          )}

          {audit.overlap_pairs.length > 0 && (
            <div className="space-y-1.5 border-t border-[#EEF2F7] pt-2">
              <div className="flex items-center justify-between gap-2">
                <div className="text-[12px] font-medium text-[#92400E] flex items-center gap-1">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                  <span>{tx('描述重叠', 'Overlap')}</span>
                </div>
                {activeOverlapPair && (
                  <Button
                    size="xs"
                    variant="ghost"
                    data-testid="clear-overlap-filter-btn"
                    leadingIcon={<X className="h-3 w-3" />}
                    onClick={handleClearOverlapFilter}
                  >
                    {tx('清除', 'Clear')}
                  </Button>
                )}
              </div>
              <div className="space-y-1">
                {audit.overlap_pairs.slice(0, 4).map((pair, idx) => {
                  const isPairSelected =
                    activeOverlapPair?.[0] === pair.skill_a &&
                    activeOverlapPair?.[1] === pair.skill_b;
                  const pairLabel = `${pair.skill_a} ↔ ${pair.skill_b}`;
                  return (
                    <button
                      key={`${pair.skill_a}-${pair.skill_b}-${idx}`}
                      type="button"
                      data-testid={`overlap-pair-${idx}`}
                      aria-pressed={isPairSelected}
                      title={tx('对比', 'Compare')}
                      onClick={() =>
                        isPairSelected
                          ? handleClearOverlapFilter()
                          : handleSelectOverlapPair(pair.skill_a, pair.skill_b)
                      }
                      className={`flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg border px-2.5 py-1.5 text-left text-[11.5px] transition-colors ${
                        isPairSelected
                          ? 'border-[#D97706] bg-[#FEF3C7] ring-1 ring-[#F59E0B]'
                          : 'border-[#FCD34D] bg-[#FEF3C7]/60 hover:bg-[#FEF3C7]'
                      }`}
                    >
                      <span className="font-mono font-semibold text-[#0F172A] truncate">
                        {pairLabel}
                      </span>
                      <span className="shrink-0 text-[#92400E] tabular-nums">
                        {(safeNum(pair.similarity) * 100).toFixed(0)}% ·{' '}
                        {pair.shared_keywords.slice(0, 3).join(', ')}
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('触发测试', 'Trigger Test')}
          </h3>
          <form onSubmit={(e) => void handleSimulateTrigger(e)} className="flex flex-wrap gap-2">
            <input
              type="text"
              data-testid="skill-trigger-input"
              aria-label={tx('输入任务', 'Task prompt')}
              value={triggerPrompt}
              onChange={(e) => setTriggerPrompt(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                  e.preventDefault();
                }
              }}
              placeholder={tx('输入任务…', 'Enter task…')}
              className="wf-input min-w-[min(100%,10rem)] flex-1"
            />
            <select
              aria-label={tx('模拟客户端', 'Client for the simulation')}
              value={triggerClient}
              onChange={(e) => setTriggerClient(e.target.value as ClientSource | '')}
              className="wf-input w-auto max-w-full"
            >
              <option value="">{tx('全部端', 'All clients')}</option>
              <option value="antigravity">Antigravity</option>
              <option value="codex">Codex</option>
              <option value="claude">Claude</option>
              <option value="t3">T3</option>
            </select>
            <Button type="submit" size="xs" variant="primary" loading={triggerBusy}>
              {tx('模拟', 'Test')}
            </Button>
          </form>

          {triggerResult && (
            <div className="space-y-1.5" data-testid="skill-trigger-result">
              <div className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
                <span
                  data-testid="skill-trigger-engine-badge"
                  className={`inline-flex items-center rounded-full border px-2 py-0.5 font-medium ${
                    triggerResult.engine === 'gemini-decisions'
                      ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
                      : 'border-[#E2E8F0] bg-[#F8FAFC] text-[#475569]'
                  }`}
                >
                  {triggerResult.engine === 'gemini-decisions'
                    ? 'Gemini Decisions'
                    : tx('本地匹配', 'Local Match')}
                </span>
              </div>
              {triggerResult.fallback_error && (
                <div
                  data-testid="skill-trigger-fallback-error"
                  className="flex items-start gap-1.5 rounded-lg border border-[#FCD34D] bg-[#FEF3C7] px-2.5 py-1.5 text-[11.5px] text-[#92400E]"
                >
                  <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span className="break-words">{triggerResult.fallback_error}</span>
                </div>
              )}
              {triggerResult.ambiguity_warning && (
                <div className="rounded-lg bg-[#FEF3C7] px-2.5 py-1 text-[11.5px] text-[#92400E]">
                  {triggerResult.ambiguity_warning}
                </div>
              )}
              <div className="flex flex-wrap gap-1.5">
                {triggerResult.matches.slice(0, 4).map((m) => (
                  <span
                    key={m.slug}
                    className={`rounded-lg border px-2 py-1 text-[11.5px] tabular-nums ${
                      m.confidence === 'high'
                        ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                        : 'border-[#E3E8F0] bg-[#FAFBFD] text-[#334155]'
                    }`}
                  >
                    {m.name} ({Math.round(safeNum(m.score) * 100)}%)
                  </span>
                ))}
              </div>
            </div>
          )}
        </section>
      </div>

      {/* 2. Filter Pills, Search & Sort Selector */}
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          {/* Filter Pills */}
          <div className="flex flex-wrap items-center gap-1.5">
            {(
              [
                ['all', tx('全部', 'All'), filterCounts.all],
                ['core', tx('常用', 'Core'), filterCounts.core],
                ['idle', tx('长期未用', 'Idle'), filterCounts.idle],
                ['routed', tx('按需托管', 'Routed'), filterCounts.routed],
                ['drift', tx('跨端不一致', 'Drift'), filterCounts.drift],
                ['overlap', tx('描述重叠', 'Overlap'), filterCounts.overlap],
              ] as [SkillFilterKind, string, number][]
            ).map(([key, label, count]) => (
              <Button
                key={key}
                size="xs"
                aria-pressed={!activeOverlapPair && filterKind === key}
                onClick={() => {
                  setActiveOverlapPair(null);
                  setFilterKind(key);
                }}
              >
                <span className="tabular-nums">
                  {label} {count}
                </span>
              </Button>
            ))}

            {activeOverlapPair && (
              <span className="inline-flex items-center gap-1.5 rounded-full border border-[#FCD34D] bg-[#FFFBEB] px-2.5 py-0.5 text-[11px] font-medium text-[#92400E]">
                <span className="font-mono truncate max-w-[200px]">
                  {activeOverlapPair[0]} ↔ {activeOverlapPair[1]}
                </span>
                <Button
                  size="xs"
                  variant="ghost"
                  className="!py-0 !px-1 text-[11px] text-[#92400E]"
                  onClick={handleClearOverlapFilter}
                >
                  {tx('清除', 'Clear')}
                </Button>
              </span>
            )}
          </div>

          <Button
            size="xs"
            variant="secondary"
            data-testid="skill-batch-offload-btn"
            loading={batchRoutingBusy}
            disabled={unusedWritableSlugs.length === 0}
            onClick={() => void handleBatchOffloadUnused()}
          >
            {tx('托管未用', 'Offload Unused')}
            {unusedWritableSlugs.length > 0 ? ` (${unusedWritableSlugs.length})` : ''}
          </Button>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="wf-field-icon min-w-[min(100%,11rem)] max-w-sm flex-1">
            <Search aria-hidden="true" />
            <input
              ref={searchInputRef}
              type="search"
              data-testid="skill-search-input"
              aria-label={tx('搜索技能', 'Search skills')}
              value={filterQ}
              onChange={(e) => setFilterQ(e.target.value)}
              placeholder={tx('搜索…', 'Search…')}
              className="wf-input"
            />
          </div>

          <label className="inline-flex items-center gap-1.5 text-[12px] text-[#64748B]">
            <span>{tx('排序', 'Sort')}</span>
            <select
              value={sortBy}
              onChange={(e) => setSortBy(e.target.value as SkillSortKey)}
              className="wf-input w-auto"
            >
              <option value="usage">{tx('30d活跃', '30d Usage')}</option>
              <option value="tokens">{tx('加载体积', 'Preload Size')}</option>
            </select>
          </label>

          <span className="ml-auto text-[12px] text-[#64748B] tabular-nums">
            {visibleSkills.length}/{safeNum(audit.total_skills)}
          </span>
        </div>
      </div>

      {/* 3. Skill Cards Grid */}
      <div ref={cardsGridRef}>
        {visibleSkills.length === 0 ? (
          <div className="surface-card rounded-2xl">
            <EmptyState
              title={tx('无匹配', 'No matches')}
              icon={<Search size={18} />}
            />
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
            {visibleSkills.map((s) => {
              const tb = skillTrendBadge(s.usage.trend, tx);
              const repoSlug = (s.source_repo || s.user_review?.custom_repo_url)?.trim() || null;
              const isOverlap = overlapSlugs.has(s.slug) || overlapSlugs.has(s.name);
              const lintWarnings = s.lint.warnings ?? [];
              const isLintExpanded = Boolean(expandedLintSlugs[s.slug]);
              const mentions30d = safeNum(s.usage.mentions_30d);

              return (
                <article
                  key={s.slug}
                  data-testid={`skill-card-${s.slug}`}
                  className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5 min-w-0"
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-[13.5px] font-semibold text-[#0F172A] truncate">
                          {s.name}
                        </span>
                        <span
                          className={`rounded-full border px-2 py-0.5 text-[10.5px] font-semibold ${tb.cls}`}
                        >
                          {tb.text}
                        </span>
                        {(s.routing_mode ?? 'pinned') === 'routed' && (
                          <span className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8]">
                            {tx('按需托管', 'Routed')}
                          </span>
                        )}
                        {(s.routing_mode ?? 'pinned') === 'disabled' && (
                          <span className="rounded-full border border-[#E2E8F0] bg-[#F1F5F9] px-2 py-0.5 text-[10.5px] font-medium text-[#64748B]">
                            {tx('已禁用', 'Disabled')}
                          </span>
                        )}
                        {s.lint.cross_client_drift && (
                          <span
                            title={
                              s.lint.missing_clients.length > 0
                                ? `${tx('缺失:', 'Missing:')} ${s.lint.missing_clients.join(', ')}`
                                : undefined
                            }
                            className="rounded-full border border-[#FCD34D] bg-[#FEF3C7] px-2 py-0.5 text-[10.5px] font-medium text-[#92400E]"
                          >
                            {tx('跨端不一致', 'Drift')}
                          </span>
                        )}
                        {isOverlap && (
                          <span
                            title={tx('描述重叠', 'Overlapping description')}
                            className="rounded-full border border-[#FED7AA] bg-[#FFF7ED] px-2 py-0.5 text-[10.5px] font-medium text-[#C2410C]"
                          >
                            {tx('描述重叠', 'Overlap')}
                          </span>
                        )}
                      </div>
                      <div className="mt-1 text-[11.5px] text-[#64748B] line-clamp-2">
                        {s.description}
                      </div>
                    </div>

                    <div className="flex flex-col items-end gap-1 shrink-0">
                      {mentions30d > 0 && (
                        <SkillSparkline values={s.usage.sparkline_14d} trend={s.usage.trend} />
                      )}
                      <span className="text-[11px] text-[#64748B] tabular-nums">
                        {mentions30d > 0 ? `30d: ${mentions30d} · ` : ''}~
                        {safeNum(s.lint.description_tokens)} tok
                      </span>
                    </div>
                  </div>

                  {/* Installed Clients & Lint Disclosure */}
                  <div className="flex flex-wrap items-center gap-1.5">
                    {s.installed_clients.map((c) => (
                      <ClientSourceBadge key={c} source={c} compact />
                    ))}
                    {lintWarnings.length > 0 && (
                      <Button
                        size="xs"
                        variant="ghost"
                        className="!py-0.5 !px-2 text-[11px] text-[#92400E]"
                        leadingIcon={
                          isLintExpanded ? (
                            <ChevronUp className="h-3 w-3" />
                          ) : (
                            <ChevronDown className="h-3 w-3" />
                          )
                        }
                        onClick={() =>
                          setExpandedLintSlugs((prev) => ({
                            ...prev,
                            [s.slug]: !prev[s.slug],
                          }))
                        }
                      >
                        {tx(`规范提醒 (${lintWarnings.length})`, `Checks (${lintWarnings.length})`)}
                      </Button>
                    )}
                  </div>

                  {/* Expandable Lint Warnings */}
                  {lintWarnings.length > 0 && isLintExpanded && (
                    <div className="rounded-xl border border-[#FCD34D] bg-[#FEF3C7]/45 p-2.5 space-y-1.5 text-[11.5px]">
                      <div className="flex flex-wrap items-center justify-between gap-2 font-medium text-[#92400E]">
                        <span className="inline-flex items-center gap-1">
                          <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                          <span>{tx('规范提醒', 'Warnings')}</span>
                        </span>
                      </div>
                      <ul className="space-y-1 text-[#475569] list-disc list-inside">
                        {lintWarnings.map((w, idx) => (
                          <li key={idx} className="leading-snug break-words">
                            {w}
                          </li>
                        ))}
                      </ul>
                    </div>
                  )}

                  {/* Card Actions */}
                  <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                    {!s.readonly ? (
                      <div
                        role="group"
                        aria-label={tx(`${s.name} 托管模式`, `${s.name} routing mode`)}
                        className="inline-flex items-center rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] p-0.5 text-[11px]"
                      >
                        {(
                          [
                            ['pinned', tx('常驻', 'Pinned')],
                            ['routed', tx('按需托管', 'Routed')],
                            ['disabled', tx('禁用', 'Disabled')],
                          ] as [SkillRoutingMode, string][]
                        ).map(([modeKey, modeLabel]) => {
                          const active = (s.routing_mode ?? 'pinned') === modeKey;
                          return (
                            <button
                              key={modeKey}
                              type="button"
                              disabled={routingBusySlug === s.slug}
                              aria-pressed={active}
                              data-testid={`skill-routing-${s.slug}-${modeKey}`}
                              onClick={() => void handleChangeRoutingMode(s, modeKey)}
                              className={`cursor-pointer rounded-md px-2 py-0.5 font-medium transition-colors disabled:opacity-50 ${
                                active
                                  ? modeKey === 'routed'
                                    ? 'bg-[#2563EB] text-white'
                                    : modeKey === 'disabled'
                                      ? 'bg-[#475569] text-white'
                                      : 'bg-white text-[#0F172A] shadow-xs'
                                  : 'text-[#64748B] hover:text-[#0F172A]'
                              }`}
                            >
                              {modeLabel}
                            </button>
                          );
                        })}
                      </div>
                    ) : (
                      <span
                        title={tx('只读系统或插件技能', 'Read-only system or plugin skill')}
                        className="rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-2 py-0.5 text-[10.5px] text-[#64748B]"
                      >
                        {tx('只读', 'Read-only')}
                      </span>
                    )}
                    {repoSlug && (
                      <Button
                        size="xs"
                        variant="ghost"
                        leadingIcon={<ExternalLink className="h-3 w-3" />}
                        onClick={() =>
                          void openExternalUrl(
                            repoSlug.startsWith('http')
                              ? repoSlug
                              : `https://github.com/${repoSlug}`,
                          )
                        }
                      >
                        {tx('源码', 'Repo')}
                      </Button>
                    )}
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
