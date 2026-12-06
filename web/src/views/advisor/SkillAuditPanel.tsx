import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  Archive,
  ChevronDown,
  ChevronUp,
  Copy,
  ExternalLink,
  Flame,
  MessageSquareQuote,
  RefreshCw,
  Search,
  Square,
  Star,
  WifiOff,
  X,
} from '../../assets/work-flow-action-icons';
import { openExternalUrl } from '../../api/client';
import { intelligenceApi } from '../../api/intelligence';
import { SkillSparkline, skillTrendBadge } from '../../components/EvidenceCapsules';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button, IconButton } from '../../components/ui/Button';
import { EmptyState } from '../../components/ui/EmptyState';
import { Skeleton, SkeletonCard } from '../../components/ui/Skeleton';
import { useI18n } from '../../i18n';
import { createSeqGuard, runWithConcurrency } from '../../lib/workflowDraft';
import type {
  ClientSource,
  SimulateSkillTriggerResponse,
  SkillAuditItemDto,
  SkillAuditOverviewDto,
  SkillRoutingMode,
  SkillUserReviewDto,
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
type SkillSortKey = 'score' | 'usage' | 'tokens' | 'stars';

function safeNum(val: number | null | undefined, fallback = 0): number {
  return typeof val === 'number' && Number.isFinite(val) ? val : fallback;
}

function formatCompactCount(val: number | null | undefined): string {
  const n = Math.max(0, Math.round(safeNum(val, 0)));
  if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
  return String(n);
}

function getKnownRepo(s: SkillAuditItemDto): string | null {
  const raw = s.user_review.custom_repo_url || s.reputation?.source_repo || s.source_repo;
  return raw && raw.trim() ? raw.trim() : null;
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
  onOptimisticReviewChange,
  onNotice,
}: SkillAuditPanelProps) {
  const { tx } = useI18n();
  const [filterQ, setFilterQ] = useState(() => initialQuery?.trim() ?? '');
  const [filterKind, setFilterKind] = useState<SkillFilterKind>('all');
  const [sortBy, setSortBy] = useState<SkillSortKey>('score');
  const [activeOverlapPair, setActiveOverlapPair] = useState<[string, string] | null>(null);

  const [triggerPrompt, setTriggerPrompt] = useState('');
  const [triggerClient, setTriggerClient] = useState<ClientSource | ''>('');
  const [triggerResult, setTriggerResult] = useState<SimulateSkillTriggerResponse | null>(null);
  const [triggerBusy, setTriggerBusy] = useState(false);

  const [refreshingSlug, setRefreshingSlug] = useState<string | null>(null);
  const [editingSlug, setEditingSlug] = useState<string | null>(null);
  const [ratingDraft, setRatingDraft] = useState<number>(5);
  const [verdictDraft, setVerdictDraft] = useState('keep');
  const [notesDraft, setNotesDraft] = useState('');
  const [repoDraft, setRepoDraft] = useState('');
  const [optimisticReviews, setOptimisticReviews] = useState<Record<string, SkillUserReviewDto>>(
    {},
  );
  const [optimisticRouting, setOptimisticRouting] = useState<Record<string, SkillRoutingMode>>({});
  const [routingBusySlug, setRoutingBusySlug] = useState<string | null>(null);
  const [batchRoutingBusy, setBatchRoutingBusy] = useState(false);

  // Expandable lint warnings per skill slug
  const [expandedLintSlugs, setExpandedLintSlugs] = useState<Record<string, boolean>>({});

  // Refs for keyboard focus, smooth scroll, race-free simulator, and backpressure batch runner
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const cardsGridRef = useRef<HTMLDivElement | null>(null);
  const triggerSeqRef = useRef(createSeqGuard());
  const triggerAbortRef = useRef<AbortController | null>(null);
  const batchAbortRef = useRef<AbortController | null>(null);
  const mountedRef = useRef(true);

  const [batchProgress, setBatchProgress] = useState<{
    done: number;
    total: number;
    currentName: string;
  } | null>(null);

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
      batchAbortRef.current?.abort();
    };
  }, []);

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
    if (
      Object.keys(optimisticReviews).length === 0 &&
      Object.keys(optimisticRouting).length === 0
    ) {
      return raw;
    }
    return raw.map((s) => {
      const reviewOverride = optimisticReviews[s.slug];
      const routingOverride = optimisticRouting[s.slug];
      if (!reviewOverride && !routingOverride) return s;
      return {
        ...s,
        ...(reviewOverride ? { user_review: reviewOverride } : {}),
        ...(routingOverride ? { routing_mode: routingOverride } : {}),
      };
    });
  }, [audit?.skills, optimisticReviews, optimisticRouting]);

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

  const batchTargets = useMemo(() => {
    return effectiveSkills.filter((s) => Boolean(getKnownRepo(s)));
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
        s.description.toLowerCase().includes(q) ||
        (s.reputation?.github_topics ?? []).some((t) => t.toLowerCase().includes(q))
      );
    });

    return [...filtered].sort((a, b) => {
      if (sortBy === 'usage') {
        return safeNum(b.usage.mentions_30d) - safeNum(a.usage.mentions_30d);
      }
      if (sortBy === 'tokens') {
        return safeNum(b.lint.description_tokens) - safeNum(a.lint.description_tokens);
      }
      if (sortBy === 'stars') {
        const sa = a.reputation?.github_stars ?? -1;
        const sb = b.reputation?.github_stars ?? -1;
        return safeNum(sb, -1) - safeNum(sa, -1);
      }
      return safeNum(b.composite_score) - safeNum(a.composite_score);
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
          `已将 ${res.updated.length} 个未用技能切换为按需托管`,
          `Offloaded ${res.updated.length} unused skills to on-demand routing`,
        ),
      );
      if (res.errors.length > 0) {
        toast.warning(res.errors[0]);
      }
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('批量托管失败', 'Batch offload failed'));
    } finally {
      setBatchRoutingBusy(false);
    }
  };

  const handleRefreshReputation = async (skill: SkillAuditItemDto) => {
    setRefreshingSlug(skill.slug);
    try {
      const rep = await intelligenceApi.refreshSkillReputation(skill.slug, {
        repo_override: getKnownRepo(skill) || undefined,
      });
      notify(
        rep.fetch_status === 'cached_offline'
          ? tx('离线回退缓存', 'Using cached offline data')
          : tx(`已刷新 ${skill.name} 口碑`, `Refreshed reputation for ${skill.name}`),
      );
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('获取口碑失败', 'Refresh failed'));
    } finally {
      setRefreshingSlug(null);
    }
  };

  // Backpressure-paced batch refresh (max concurrency 2 + AbortController)
  const handleBatchRefresh = async () => {
    if (batchProgress || batchTargets.length === 0) return;
    const controller = new AbortController();
    batchAbortRef.current = controller;
    const targets = [...batchTargets];

    setBatchProgress({ done: 0, total: targets.length, currentName: targets[0].name });

    const result = await runWithConcurrency(
      targets,
      2,
      async (skill) => {
        await intelligenceApi.refreshSkillReputation(skill.slug, {
          repo_override: getKnownRepo(skill) || undefined,
        });
      },
      {
        signal: controller.signal,
        onProgress: ({ done, total, item }) => {
          if (mountedRef.current) {
            setBatchProgress({ done, total, currentName: item.name });
          }
        },
      },
    );

    if (!mountedRef.current) return;
    batchAbortRef.current = null;
    setBatchProgress(null);

    if (result.completed > 0) {
      onRefresh();
    }
    if (result.aborted) {
      notify(
        tx(
          `批量刷新已停止（已完成 ${result.completed}/${targets.length}）`,
          `Batch stopped (${result.completed}/${targets.length} done)`,
        ),
      );
    } else if (result.failed > 0) {
      notify(
        tx(
          `批量刷新完成：成功 ${result.completed}，失败 ${result.failed}`,
          `Batch done: ${result.completed} ok, ${result.failed} failed`,
        ),
      );
    } else {
      notify(
        tx(
          `已完成 ${result.completed}/${targets.length} 个 Skill 口碑刷新`,
          `Refreshed ${result.completed}/${targets.length} skills`,
        ),
      );
    }
  };

  const handleStopBatchRefresh = () => {
    batchAbortRef.current?.abort();
  };

  // Optimistic review/rating save with rollback on error
  const handleSaveReview = async (skill: SkillAuditItemDto) => {
    const slug = skill.slug;
    const prevReview = skill.user_review;
    const optimisticReview: SkillUserReviewDto = {
      ...prevReview,
      slug,
      rating: ratingDraft,
      verdict: verdictDraft,
      notes: notesDraft,
      custom_repo_url: repoDraft.trim() || null,
      updated_at: new Date().toISOString(),
    };

    // Optimistic UI update
    setOptimisticReviews((prev) => ({ ...prev, [slug]: optimisticReview }));
    onOptimisticReviewChange?.(slug, optimisticReview);
    setEditingSlug(null);

    try {
      const saved = await intelligenceApi.upsertSkillReview(slug, {
        rating: ratingDraft,
        verdict: verdictDraft,
        notes: notesDraft,
        custom_repo_url: repoDraft.trim() || null,
      });
      if (mountedRef.current) {
        setOptimisticReviews((prev) => ({ ...prev, [slug]: saved }));
        onOptimisticReviewChange?.(slug, saved);
        onRefresh();
        notify(tx('Skill 评价已保存', 'Skill review saved'));
      }
    } catch (err) {
      // Rollback on error
      if (mountedRef.current) {
        setOptimisticReviews((prev) => ({ ...prev, [slug]: prevReview }));
        onOptimisticReviewChange?.(slug, prevReview);
        toast.error(err instanceof Error ? err.message : tx('保存评价失败', 'Save review failed'));
      }
    }
  };

  if (loading && !audit) {
    return (
      <SkillAuditSkeleton
        label={tx('正在扫描跨端 Skills 与语义冲突…', 'Auditing installed skills...')}
      />
    );
  }

  if (!audit) return null;

  const totalDescTokens = Math.max(0, safeNum(audit.total_description_tokens));

  return (
    <div className="space-y-4">
      {/* 1. KPI Summary & Trigger Dry-Run */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-[14px] font-semibold text-[#0F172A]">
              {tx('技能全景体检', 'Skills Health Summary')}
            </h2>
            <div className="flex flex-wrap items-center gap-2 text-[11.5px] font-medium text-[#475569] tabular-nums">
              <span>
                {safeNum(audit.total_skills)} {tx('个技能', 'skills')}
              </span>
              <span>
                · {safeNum(audit.core_skills)} {tx('常用', 'core')}
              </span>
              <span title={tx('长期未被调用的技能', 'Skills rarely or never triggered')}>
                · {safeNum(audit.unused_skills)} {tx('长期未用', 'unused')}
              </span>
              {safeNum(audit.routed_skills) > 0 && (
                <span className="text-[#1D4ED8]">
                  · {safeNum(audit.routed_skills)} {tx('按需托管', 'routed')}
                </span>
              )}
              {safeNum(audit.drift_count) > 0 && (
                <span
                  title={tx('各 AI 客户端之间版本不一致或未全部安装', 'Inconsistent or missing across clients')}
                  className="text-[#92400E]"
                >
                  · {safeNum(audit.drift_count)} {tx('多端未同步', 'drift')}
                </span>
              )}
              <span>· ~{totalDescTokens} tok</span>
              {safeNum(audit.saved_description_tokens) > 0 && (
                <span
                  data-testid="skill-saved-tokens-badge"
                  title={tx('按需托管与禁用释放的常驻上下文估算', 'Estimated preload context tokens saved')}
                  className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2 py-0.5 text-[11px] font-semibold text-[#047857]"
                >
                  {tx(
                    `已省 ~${safeNum(audit.saved_description_tokens)} tok`,
                    `Saved ~${safeNum(audit.saved_description_tokens)} tok`,
                  )}
                </span>
              )}
            </div>
          </div>

          {audit.overlap_pairs.length > 0 ? (
            <div className="space-y-1.5">
              <div className="flex items-center justify-between gap-2">
                <div className="text-[12px] font-medium text-[#92400E] flex items-center gap-1">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                  <span>{tx('潜在语义冲突 / 重叠描述', 'Semantic Overlap Warnings')}</span>
                </div>
                {activeOverlapPair && (
                  <Button
                    size="xs"
                    variant="ghost"
                    data-testid="clear-overlap-filter-btn"
                    leadingIcon={<X className="h-3 w-3" />}
                    onClick={handleClearOverlapFilter}
                  >
                    {tx('清除筛选', 'Clear Filter')}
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
                      title={tx('点击定位并对比这两个冲突技能', 'Filter and scroll to conflicting skills')}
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
          ) : (
            <div className="text-[12px] text-[#047857]">
              {tx('未检测到高风险描述重叠。', 'No high-overlap skill descriptions detected.')}
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="space-y-0.5">
            <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('技能触发测试（模拟演练）', 'Trigger Simulator')}
            </h3>
            <div className="text-[11px] text-[#64748B]">
              {tx('输入任务描述后点击「模拟」或按 Enter 预览命中技能，不会实际执行', 'Enter a task and click Test (or press Enter) to preview matching skills without executing anything')}
            </div>
          </div>
          <form onSubmit={(e) => void handleSimulateTrigger(e)} className="flex flex-wrap gap-2">
            <input
              type="text"
              data-testid="skill-trigger-input"
              aria-label={tx('模拟任务描述', 'Example task for the simulator')}
              value={triggerPrompt}
              onChange={(e) => setTriggerPrompt(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                  e.preventDefault();
                }
              }}
              placeholder={tx(
                '输入一句话任务，点击「模拟」测试会命中哪个技能…',
                'Enter a task and click Test to check matching skills...',
              )}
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

      {/* 2. Boot Tax Top-5 Offenders Strip */}
      {topBootTaxOffenders.length > 0 && (
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="inline-flex items-center gap-1.5 text-[13px] font-semibold text-[#0F172A]">
              <Flame className="h-3.5 w-3.5 text-[#D97706]" />
              <span>{tx('每次对话加载体积 Top-5', 'Top-5 Preload Size')}</span>
            </div>
            <span className="text-[11.5px] text-[#64748B] tabular-nums">
              {tx(`总描述开销 ~${totalDescTokens} tok`, `Total desc ~${totalDescTokens} tok`)}
            </span>
          </div>

          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-5">
            {topBootTaxOffenders.map((offender, idx) => {
              const tokens = safeNum(offender.lint.description_tokens);
              const sharePct =
                totalDescTokens > 0 ? Math.min(100, (tokens / totalDescTokens) * 100) : 0;
              const isSelected = filterQ.trim().toLowerCase() === offender.slug.toLowerCase();
              const barColor =
                sharePct >= 20
                  ? 'bg-[#E11D48]'
                  : sharePct >= 10
                    ? 'bg-[#D97706]'
                    : 'bg-[#2563EB]';
              return (
                <Button
                  key={offender.slug}
                  variant="subtle"
                  size="sm"
                  aria-pressed={isSelected}
                  title={`${offender.name} (~${tokens} tok)`}
                  onClick={() => {
                    setActiveOverlapPair(null);
                    setFilterQ(isSelected ? '' : offender.slug);
                  }}
                  className="grid w-full min-w-0 justify-stretch gap-1.5 p-2.5 text-left"
                >
                  <span className="flex min-w-0 items-center justify-between gap-1.5">
                    <span className="text-[11.5px] font-semibold text-[#0F172A] truncate">
                      #{idx + 1} {offender.name.length > 26 ? `${offender.name.slice(0, 25)}…` : offender.name}
                    </span>
                    <span className="shrink-0 font-mono text-[11px] font-semibold text-[#92400E] tabular-nums">
                      {sharePct.toFixed(1)}%
                    </span>
                  </span>
                  <span aria-hidden="true" className="block h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
                    <span
                      className={`block h-full rounded-full ${barColor}`}
                      style={{ width: `${Math.max(4, Math.round(sharePct))}%` }}
                    />
                  </span>
                  <span className="flex items-center justify-between text-[10.5px] font-normal text-[#64748B] tabular-nums">
                    <span className="font-mono">~{tokens} tok</span>
                    {offender.lint.exceeds_antigravity_cap && (
                      <span className="text-[#BE123C] font-semibold">
                        {tx('超限', 'Over cap')}
                      </span>
                    )}
                  </span>
                </Button>
              );
            })}
          </div>
        </section>
      )}

      {/* 3. Filter Pills, Search, Sort Selector & Backpressure Batch Refresh */}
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
                ['drift', tx('多端未同步', 'Drift'), filterCounts.drift],
                ['overlap', tx('触发重叠', 'Overlap'), filterCounts.overlap],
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
                  {tx('清除筛选', 'Clear')}
                </Button>
              </span>
            )}
          </div>

          {/* Batch Refresh Controls (concurrency 2 + AbortController) */}
          <div className="flex flex-wrap items-center gap-1.5">
            {batchProgress ? (
              <>
                <span
                  data-testid="skill-batch-progress"
                  className="rounded-lg border border-[#BFDBFE] bg-[#EFF6FF] px-2 py-1 text-[11.5px] font-semibold text-[#1D4ED8] tabular-nums"
                >
                  {tx(
                    `已完成 ${batchProgress.done}/${batchProgress.total}`,
                    `Done ${batchProgress.done}/${batchProgress.total}`,
                  )}
                </span>
                <Button
                  size="xs"
                  variant="danger"
                  data-testid="skill-batch-stop-btn"
                  leadingIcon={<Square className="h-3 w-3" />}
                  onClick={handleStopBatchRefresh}
                >
                  {tx('停止', 'Stop')}
                </Button>
              </>
            ) : (
              <>
                <Button
                  size="xs"
                  variant="secondary"
                  data-testid="skill-batch-offload-btn"
                  loading={batchRoutingBusy}
                  disabled={unusedWritableSlugs.length === 0}
                  onClick={() => void handleBatchOffloadUnused()}
                  title={tx(
                    `将 ${unusedWritableSlugs.length} 个未用可写技能切换为按需托管`,
                    `Offload ${unusedWritableSlugs.length} unused writable skills to on-demand routing`,
                  )}
                >
                  {tx('一键托管未用技能', 'Offload Unused')}
                  {unusedWritableSlugs.length > 0 ? ` (${unusedWritableSlugs.length})` : ''}
                </Button>
                <Button
                  size="xs"
                  variant="secondary"
                  data-testid="skill-batch-refresh-btn"
                  disabled={batchTargets.length === 0}
                  leadingIcon={<RefreshCw className="h-3 w-3" />}
                  onClick={() => void handleBatchRefresh()}
                  title={tx(
                    `并发 2 刷新 ${batchTargets.length} 个已关联仓库的 Skill 口碑`,
                    `Refresh ${batchTargets.length} skills with repos (concurrency 2)`,
                  )}
                >
                  {tx('批量刷新', 'Batch Refresh')}
                </Button>
              </>
            )}
          </div>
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
              placeholder={tx('按 / 搜索技能名称或关键词…', 'Press / to filter skills...')}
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
              <option value="score">{tx('综合分', 'Score')}</option>
              <option value="usage">{tx('30d活跃', '30d Usage')}</option>
              <option value="tokens">{tx('加载体积', 'Preload Size')}</option>
              <option value="stars">Stars</option>
            </select>
          </label>

          <span className="ml-auto text-[12px] text-[#64748B] tabular-nums">
            {visibleSkills.length}/{safeNum(audit.total_skills)}
          </span>
        </div>
      </div>

      {/* 4. Skill Cards Grid */}
      <div ref={cardsGridRef}>
        {visibleSkills.length === 0 ? (
          <div className="surface-card rounded-2xl">
            <EmptyState
              title={tx('没有匹配的技能', 'No matching skills')}
              description={tx('可以更换关键词或筛选条件。', 'Try a different search term or filter.')}
              icon={<Search size={18} />}
            />
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
            {visibleSkills.map((s) => {
              const tb = skillTrendBadge(s.usage.trend, tx);
              const isEditing = editingSlug === s.slug;
              const rep = s.reputation;
              const repoSlug = getKnownRepo(s);
              const isOverlap = overlapSlugs.has(s.slug) || overlapSlugs.has(s.name);
              const lintWarnings = s.lint.warnings ?? [];
              const isLintExpanded = Boolean(expandedLintSlugs[s.slug]);
              const topics = rep?.github_topics ?? [];
              const extReviews = rep?.external_reviews ?? [];

              return (
                <article
                  key={s.slug}
                  data-testid={`skill-card-${s.slug}`}
                  className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5 min-w-0"
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span
                          title={tx(`综合分 ${Math.round(safeNum(s.composite_score))}`, `Score ${Math.round(safeNum(s.composite_score))}`)}
                          className={`inline-flex h-5 min-w-5 items-center justify-center rounded px-1 text-[11px] font-bold tabular-nums ${
                            s.grade === 'S' || s.grade === 'A'
                              ? 'bg-[#ECFDF5] text-[#047857]'
                              : s.grade === 'B'
                                ? 'bg-[#EFF6FF] text-[#1D4ED8]'
                                : 'bg-[#FFF1F2] text-[#BE123C]'
                          }`}
                        >
                          {s.grade}
                        </span>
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
                                ? `${tx('以下客户端尚未安装:', 'Missing on:')} ${s.lint.missing_clients.join(', ')}`
                                : undefined
                            }
                            className="rounded-full border border-[#FCD34D] bg-[#FEF3C7] px-2 py-0.5 text-[10.5px] font-medium text-[#92400E]"
                          >
                            {tx('部分端未装', 'Drift')}
                          </span>
                        )}
                        {isOverlap && (
                          <span
                            title={tx('与其他技能描述相似，容易误触发', 'Similar description to another skill')}
                            className="rounded-full border border-[#FED7AA] bg-[#FFF7ED] px-2 py-0.5 text-[10.5px] font-medium text-[#C2410C]"
                          >
                            {tx('描述重叠', 'Overlap')}
                          </span>
                        )}
                        {rep?.github_archived && (
                          <span className="inline-flex items-center gap-1 rounded-full border border-[#FECDD3] bg-[#FFF1F2] px-2 py-0.5 text-[10.5px] font-semibold text-[#BE123C]">
                            <Archive className="h-3 w-3 shrink-0" />
                            <span>{tx('仓库已归档', 'Archived')}</span>
                          </span>
                        )}
                      </div>
                      <div className="mt-1 text-[11.5px] text-[#64748B] line-clamp-2">
                        {s.description}
                      </div>
                    </div>

                    <div className="flex flex-col items-end gap-1 shrink-0">
                      <SkillSparkline values={s.usage.sparkline_14d} trend={s.usage.trend} />
                      <span className="text-[11px] text-[#64748B] tabular-nums">
                        30d: {safeNum(s.usage.mentions_30d)} · ~{safeNum(s.lint.description_tokens)} tok
                      </span>
                    </div>
                  </div>

                  {/* Installed Clients, Composite Score, Rating & Lint Disclosure */}
                  <div className="flex flex-wrap items-center gap-1.5">
                    {s.installed_clients.map((c) => (
                      <ClientSourceBadge key={c} source={c} compact />
                    ))}
                    <span className="rounded-full border border-[#E3E8F0] bg-[#FAFBFD] px-2 py-0.5 text-[10.5px] font-medium text-[#475569] tabular-nums">
                      {tx('评分', 'Score')} {Math.round(safeNum(s.composite_score))}
                    </span>
                    {s.user_review.rating !== null && Number.isFinite(s.user_review.rating) && (
                      <span className="inline-flex items-center gap-0.5 rounded-full bg-[#FEF3C7] px-2 py-0.5 text-[10.5px] font-semibold text-[#92400E] tabular-nums">
                        <Star className="h-3 w-3 fill-current" />
                        {s.user_review.rating}
                      </span>
                    )}
                    {s.user_review.notes && s.user_review.notes.trim() && (
                      <span
                        title={s.user_review.notes}
                        className="max-w-[180px] truncate rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2 py-0.5 text-[10.5px] text-[#475569]"
                      >
                        {s.user_review.notes}
                      </span>
                    )}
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
                          <span>{tx('格式与规范检查提醒', 'Skill Format Warnings')}</span>
                        </span>
                        <span className="tabular-nums text-[11px]">
                          {tx('规范评分', 'Score')} {Math.round(safeNum(s.lint.lint_score))}/100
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

                  {/* Reputation & Community Details */}
                  {rep && (
                    <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 space-y-2 text-[11.5px]">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                          <span className="font-mono font-semibold text-[#0F172A] truncate">
                            {rep.source_repo || s.slug}
                          </span>
                          {rep.fetch_status === 'cached_offline' && (
                            <span className="inline-flex items-center gap-1 rounded-full border border-[#FCD34D] bg-[#FEF3C7] px-2 py-0.5 text-[10px] font-semibold text-[#92400E]">
                              <WifiOff className="h-2.5 w-2.5 shrink-0" />
                              <span>{tx('离线缓存', 'Offline Cache')}</span>
                            </span>
                          )}
                        </div>
                        <div className="flex flex-wrap items-center gap-2 text-[#475569] tabular-nums">
                          {rep.github_stars !== null && (
                            <span>★ {formatCompactCount(rep.github_stars)}</span>
                          )}
                          {rep.github_forks !== null && (
                            <span>Fork {formatCompactCount(rep.github_forks)}</span>
                          )}
                          {rep.github_license && <span>{rep.github_license}</span>}
                        </div>
                      </div>

                      {/* GitHub Topics Chips */}
                      {topics.length > 0 && (
                        <div className="flex flex-wrap gap-1">
                          {topics.slice(0, 8).map((topic) => (
                            <span
                              key={topic}
                              className="rounded-md border border-[#DBEAFE] bg-[#EFF6FF] px-1.5 py-0.5 text-[10.5px] font-medium text-[#1D4ED8]"
                            >
                              {topic}
                            </span>
                          ))}
                        </div>
                      )}

                      {/* Community Issues */}
                      {rep.community_issues.length > 0 && (
                        <div className="text-[#475569] space-y-0.5">
                          {rep.community_issues.slice(0, 2).map((iss) => (
                            <div
                              key={iss.number}
                              className="flex items-center justify-between gap-2 min-w-0"
                            >
                              <a
                                href={iss.url}
                                target="_blank"
                                rel="noreferrer"
                                onClick={(e) => {
                                  e.preventDefault();
                                  void openExternalUrl(iss.url);
                                }}
                                className="text-left text-[#2563EB] hover:underline truncate"
                              >
                                #{iss.number} {iss.title}
                              </a>
                              <span className="shrink-0 tabular-nums">
                                👍{safeNum(iss.thumbs_up)}
                              </span>
                            </div>
                          ))}
                        </div>
                      )}

                      {/* External Reviews Excerpts */}
                      {extReviews.length > 0 && (
                        <div className="border-t border-[#E3E8F0] pt-2 space-y-1.5">
                          <div className="inline-flex items-center gap-1 text-[11px] font-semibold text-[#475569]">
                            <MessageSquareQuote className="h-3 w-3 text-[#2563EB]" />
                            <span>{tx('外部评测摘录', 'External Reviews')}</span>
                          </div>
                          <div className="space-y-1.5">
                            {extReviews.slice(0, 2).map((rev, idx) => (
                              <div
                                key={`${rev.url}-${idx}`}
                                className="rounded-lg border border-[#E3E8F0] bg-white px-2.5 py-1.5 space-y-0.5"
                              >
                                <div className="flex items-center justify-between gap-2">
                                  <a
                                    href={rev.url}
                                    target="_blank"
                                    rel="noreferrer"
                                    onClick={(e) => {
                                      e.preventDefault();
                                      void openExternalUrl(rev.url);
                                    }}
                                    className="inline-flex items-center gap-1 font-medium text-[#2563EB] hover:underline truncate"
                                  >
                                    <span className="truncate">{rev.title || rev.source}</span>
                                    <ExternalLink className="h-2.5 w-2.5 shrink-0" />
                                  </a>
                                  <span className="shrink-0 rounded bg-[#F1F5F9] px-1.5 py-0.5 text-[10px] font-medium text-[#475569]">
                                    {rev.source}
                                  </span>
                                </div>
                                {rev.excerpt && (
                                  <div className="text-[11px] leading-snug text-[#64748B] line-clamp-2">
                                    {rev.excerpt}
                                  </div>
                                )}
                              </div>
                            ))}
                          </div>
                        </div>
                      )}

                      {/* Similar Repos */}
                      {rep.similar_repos.length > 0 && (
                        <div className="pt-0.5 flex flex-wrap gap-1.5">
                          {rep.similar_repos.slice(0, 2).map((sr) => (
                            <div
                              key={sr.full_name}
                              className="inline-flex items-center gap-1.5 rounded-md border border-[#E3E8F0] bg-white px-2 py-0.5 text-[11px] text-[#334155]"
                            >
                              <span className="font-mono truncate max-w-[160px]">
                                {sr.full_name}
                              </span>
                              <span className="inline-flex items-center gap-0.5 text-[#64748B] tabular-nums">
                                <Star aria-hidden="true" size={11} />
                                {formatCompactCount(sr.stars)}
                              </span>
                              <IconButton
                                size="xs"
                                label={tx('复制安装命令', 'Copy install command')}
                                icon={<Copy />}
                                title={`npx skills add ${sr.full_name}`}
                                onClick={() =>
                                  void navigator.clipboard
                                    ?.writeText(`npx skills add ${sr.full_name}`)
                                    .then(() => notify(tx('已复制安装命令', 'Copied install cmd')))
                                }
                              />
                            </div>
                          ))}
                        </div>
                      )}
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
                              disabled={routingBusySlug === s.slug || Boolean(batchProgress)}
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
                        title={tx('只读系统或插件技能不可移出客户端目录', 'Read-only built-in/plugin skill')}
                        className="rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-2 py-0.5 text-[10.5px] text-[#64748B]"
                      >
                        {tx('系统只读', 'Read-only')}
                      </span>
                    )}
                    <Button
                      size="xs"
                      variant="secondary"
                      disabled={Boolean(batchProgress)}
                      loading={refreshingSlug === s.slug}
                      leadingIcon={<RefreshCw className="h-3 w-3" />}
                      onClick={() => void handleRefreshReputation(s)}
                    >
                      {tx('刷新口碑', 'Reputation')}
                    </Button>
                    <Button
                      size="xs"
                      variant="ghost"
                      aria-expanded={isEditing}
                      onClick={() => {
                        if (isEditing) {
                          setEditingSlug(null);
                        } else {
                          setEditingSlug(s.slug);
                          setRatingDraft(s.user_review.rating ?? 5);
                          setVerdictDraft(s.user_review.verdict || 'keep');
                          setNotesDraft(s.user_review.notes || '');
                          setRepoDraft(s.user_review.custom_repo_url || s.source_repo || '');
                        }
                      }}
                    >
                      {isEditing ? tx('收起评价', 'Cancel') : tx('我的评价', 'Review')}
                    </Button>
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

                  {/* Inline User Review Editor */}
                  {isEditing && (
                    <div className="rounded-xl border border-[#CBD5E1] bg-[#FAFBFD] p-2.5 space-y-2 text-[12px]">
                      <div className="flex flex-wrap items-center gap-2">
                        <select
                          aria-label={tx('技能评分', 'Skill rating')}
                          value={ratingDraft}
                          onChange={(e) => setRatingDraft(Number(e.target.value))}
                          className="wf-input w-auto"
                        >
                          {[5, 4, 3, 2, 1].map((n) => (
                            <option key={n} value={n}>
                              {tx(`${n} 星`, `${n} stars`)}
                            </option>
                          ))}
                        </select>
                        <select
                          aria-label={tx('使用建议', 'Review verdict')}
                          value={verdictDraft}
                          onChange={(e) => setVerdictDraft(e.target.value)}
                          className="wf-input w-auto"
                        >
                          <option value="keep">{tx('主力保留', 'Keep')}</option>
                          <option value="tune">{tx('需调优', 'Tune')}</option>
                          <option value="replace">{tx('可替代', 'Replace')}</option>
                        </select>
                        <input
                          type="text"
                          aria-label={tx('技能仓库', 'Skill repository')}
                          value={repoDraft}
                          onChange={(e) => setRepoDraft(e.target.value)}
                          placeholder="owner/repo"
                          className="wf-input min-w-[min(100%,10rem)] flex-1 font-mono"
                        />
                      </div>
                      <div className="flex items-center gap-2">
                        <input
                          type="text"
                          aria-label={tx('个人使用备注', 'Personal notes')}
                          value={notesDraft}
                          onChange={(e) => setNotesDraft(e.target.value)}
                          placeholder={tx('个人使用备注 / 触发踩坑记录…', 'Personal notes...')}
                          className="wf-input min-w-0 flex-1"
                        />
                        <Button
                          size="xs"
                          variant="primary"
                          onClick={() => void handleSaveReview(s)}
                        >
                          {tx('保存', 'Save')}
                        </Button>
                      </div>
                    </div>
                  )}
                </article>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
