import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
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
} from 'lucide-react';
import { openExternalUrl } from '../../api/client';
import { intelligenceApi } from '../../api/intelligence';
import { SkillSparkline, skillTrendBadge } from '../../components/EvidenceCapsules';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  ClientSource,
  SimulateSkillTriggerResponse,
  SkillAuditItemDto,
  SkillAuditOverviewDto,
} from '../../types/api';

export interface SkillAuditPanelProps {
  audit: SkillAuditOverviewDto | null;
  loading: boolean;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

type SkillFilterKind = 'all' | 'core' | 'idle' | 'drift' | 'overlap';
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

export function SkillAuditPanel({
  audit,
  loading,
  onRefresh,
  onNotice,
}: SkillAuditPanelProps) {
  const { tx } = useI18n();
  const [filterQ, setFilterQ] = useState('');
  const [filterKind, setFilterKind] = useState<SkillFilterKind>('all');
  const [sortBy, setSortBy] = useState<SkillSortKey>('score');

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

  // Expandable lint warnings per skill slug
  const [expandedLintSlugs, setExpandedLintSlugs] = useState<Record<string, boolean>>({});

  // Sequential batch refresh state & abort ref
  const batchAbortRef = useRef(false);
  const mountedRef = useRef(true);
  const [batchProgress, setBatchProgress] = useState<{
    done: number;
    total: number;
    currentName: string;
  } | null>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      batchAbortRef.current = true;
    };
  }, []);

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
    return [...audit.skills]
      .filter((s) => safeNum(s.lint.description_tokens) > 0)
      .sort((a, b) => safeNum(b.lint.description_tokens) - safeNum(a.lint.description_tokens))
      .slice(0, 5);
  }, [audit]);

  const filterCounts = useMemo(() => {
    const skills = audit?.skills ?? [];
    let core = 0;
    let idle = 0;
    let drift = 0;
    let overlap = 0;
    for (const s of skills) {
      if (s.usage.usage_tier === 'core') core += 1;
      if (s.usage.usage_tier === 'unused' || s.usage.usage_tier === 'dormant') idle += 1;
      if (s.lint.cross_client_drift) drift += 1;
      if (overlapSlugs.has(s.slug) || overlapSlugs.has(s.name)) overlap += 1;
    }
    return { all: skills.length, core, idle, drift, overlap };
  }, [audit?.skills, overlapSlugs]);

  const batchTargets = useMemo(() => {
    return (audit?.skills ?? []).filter((s) => Boolean(getKnownRepo(s)));
  }, [audit?.skills]);

  const visibleSkills = useMemo(() => {
    if (!audit) return [];
    const q = filterQ.trim().toLowerCase();
    const filtered = audit.skills.filter((s) => {
      if (filterKind === 'core' && s.usage.usage_tier !== 'core') return false;
      if (
        filterKind === 'idle' &&
        s.usage.usage_tier !== 'unused' &&
        s.usage.usage_tier !== 'dormant'
      ) {
        return false;
      }
      if (filterKind === 'drift' && !s.lint.cross_client_drift) return false;
      if (
        filterKind === 'overlap' &&
        !overlapSlugs.has(s.slug) &&
        !overlapSlugs.has(s.name)
      ) {
        return false;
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
  }, [audit, filterKind, filterQ, overlapSlugs, sortBy]);

  const handleSimulateTrigger = async (e: FormEvent) => {
    e.preventDefault();
    if (!triggerPrompt.trim()) return;
    setTriggerBusy(true);
    try {
      const res = await intelligenceApi.simulateSkillTrigger({
        prompt: triggerPrompt.trim(),
        client: triggerClient || null,
      });
      setTriggerResult(res);
    } finally {
      setTriggerBusy(false);
    }
  };

  const handleRefreshReputation = async (skill: SkillAuditItemDto) => {
    setRefreshingSlug(skill.slug);
    try {
      const rep = await intelligenceApi.refreshSkillReputation(skill.slug, {
        repo_override: getKnownRepo(skill) || undefined,
      });
      onNotice(
        rep.fetch_status === 'cached_offline'
          ? tx('离线回退缓存', 'Using cached offline data')
          : tx(`已刷新 ${skill.name} 口碑`, `Refreshed reputation for ${skill.name}`),
      );
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('获取口碑失败', 'Refresh failed'));
    } finally {
      setRefreshingSlug(null);
    }
  };

  const handleBatchRefresh = async () => {
    if (batchProgress || batchTargets.length === 0) return;
    batchAbortRef.current = false;
    const targets = [...batchTargets];
    let completed = 0;
    let failed = 0;

    setBatchProgress({ done: 0, total: targets.length, currentName: targets[0].name });

    for (let i = 0; i < targets.length; i += 1) {
      if (batchAbortRef.current || !mountedRef.current) break;
      const skill = targets[i];
      setBatchProgress({ done: i, total: targets.length, currentName: skill.name });
      try {
        await intelligenceApi.refreshSkillReputation(skill.slug, {
          repo_override: getKnownRepo(skill) || undefined,
        });
        completed += 1;
      } catch {
        failed += 1;
      }
      if (mountedRef.current) {
        setBatchProgress({ done: i + 1, total: targets.length, currentName: skill.name });
      }
    }

    if (!mountedRef.current) return;
    const wasAborted = batchAbortRef.current;
    setBatchProgress(null);
    if (completed > 0) {
      onRefresh();
    }
    if (wasAborted) {
      onNotice(
        tx(
          `批量刷新已停止（已完成 ${completed}/${targets.length}）`,
          `Batch stopped (${completed}/${targets.length} done)`,
        ),
      );
    } else if (failed > 0) {
      onNotice(
        tx(
          `批量刷新完成：成功 ${completed}，失败 ${failed}`,
          `Batch done: ${completed} ok, ${failed} failed`,
        ),
      );
    } else {
      onNotice(
        tx(
          `已完成 ${completed}/${targets.length} 个 Skill 口碑刷新`,
          `Refreshed ${completed}/${targets.length} skills`,
        ),
      );
    }
  };

  const handleStopBatchRefresh = () => {
    batchAbortRef.current = true;
  };

  const handleSaveReview = async (slug: string) => {
    await intelligenceApi.upsertSkillReview(slug, {
      rating: ratingDraft,
      verdict: verdictDraft,
      notes: notesDraft,
      custom_repo_url: repoDraft.trim() || null,
    });
    setEditingSlug(null);
    onRefresh();
    onNotice(tx('Skill 评价已保存', 'Skill review saved'));
  };

  if (loading && !audit) {
    return (
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 text-[13px] text-[#64748B]">
        {tx('正在扫描跨端 Skills 与语义冲突…', 'Auditing installed skills...')}
      </div>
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
              {tx('Skills 全景体检', 'Skills Health Summary')}
            </h2>
            <div className="flex flex-wrap items-center gap-2 text-[11.5px] font-medium text-[#475569] tabular-nums">
              <span>
                {safeNum(audit.total_skills)} {tx('个技能', 'skills')}
              </span>
              <span>
                · {safeNum(audit.core_skills)} {tx('高频', 'core')}
              </span>
              <span>
                · {safeNum(audit.unused_skills)} {tx('未用', 'unused')}
              </span>
              {safeNum(audit.drift_count) > 0 && (
                <span className="text-[#92400E]">
                  · {safeNum(audit.drift_count)} {tx('漂移', 'drift')}
                </span>
              )}
              <span>· ~{totalDescTokens} tok</span>
            </div>
          </div>

          {audit.overlap_pairs.length > 0 ? (
            <div className="space-y-1.5">
              <div className="text-[12px] font-medium text-[#92400E] flex items-center gap-1">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                <span>{tx('潜在语义冲突 / 重叠描述', 'Semantic Overlap Warnings')}</span>
              </div>
              <div className="space-y-1">
                {audit.overlap_pairs.slice(0, 4).map((pair, idx) => (
                  <div
                    key={idx}
                    className="flex items-center justify-between gap-2 rounded-lg border border-[#FCD34D] bg-[#FEF3C7]/60 px-2.5 py-1.5 text-[11.5px]"
                  >
                    <span className="font-mono font-semibold text-[#0F172A] truncate">
                      {pair.skill_a} ↔ {pair.skill_b}
                    </span>
                    <span className="shrink-0 text-[#92400E] tabular-nums">
                      {(safeNum(pair.similarity) * 100).toFixed(0)}% ·{' '}
                      {pair.shared_keywords.slice(0, 3).join(', ')}
                    </span>
                  </div>
                ))}
              </div>
            </div>
          ) : (
            <div className="text-[12px] text-[#047857]">
              {tx('未检测到高风险描述重叠。', 'No high-overlap skill descriptions detected.')}
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('Skill 触发词模拟 (Dry-Run)', 'Trigger Dry-Run Simulator')}
          </h3>
          <form onSubmit={(e) => void handleSimulateTrigger(e)} className="flex flex-wrap gap-2">
            <input
              type="text"
              value={triggerPrompt}
              onChange={(e) => setTriggerPrompt(e.target.value)}
              placeholder={tx(
                '输入一句话任务，测试会命中哪个 Skill…',
                'Test prompt against skills...',
              )}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
            />
            <select
              value={triggerClient}
              onChange={(e) => setTriggerClient(e.target.value as ClientSource | '')}
              className="rounded-lg border border-[#D6DCE6] bg-white px-2 py-1 text-[12px]"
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
            <div className="space-y-1.5">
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
              <span>{tx('启动税 Top-5 消耗大户 (Boot Tax)', 'Top-5 Boot Tax Offenders')}</span>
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
                <div
                  key={offender.slug}
                  role="button"
                  tabIndex={0}
                  onClick={() => setFilterQ(isSelected ? '' : offender.slug)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' || e.key === ' ') {
                      e.preventDefault();
                      setFilterQ(isSelected ? '' : offender.slug);
                    }
                  }}
                  className={`rounded-xl border p-2.5 space-y-1.5 cursor-pointer transition-colors ${
                    isSelected
                      ? 'border-[#2563EB] bg-[#EFF6FF]/60'
                      : 'border-[#E3E8F0] bg-[#FAFBFD] hover:border-[#93C5FD]'
                  }`}
                >
                  <div className="flex items-center justify-between gap-1.5">
                    <span className="text-[11.5px] font-semibold text-[#0F172A] truncate">
                      #{idx + 1} {offender.name}
                    </span>
                    <span className="shrink-0 font-mono text-[11px] font-semibold text-[#92400E] tabular-nums">
                      {sharePct.toFixed(1)}%
                    </span>
                  </div>
                  <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
                    <div
                      className={`h-full rounded-full ${barColor}`}
                      style={{ width: `${Math.max(4, Math.round(sharePct))}%` }}
                    />
                  </div>
                  <div className="flex items-center justify-between text-[10.5px] text-[#64748B] tabular-nums">
                    <span className="font-mono">~{tokens} tok</span>
                    {offender.lint.exceeds_antigravity_cap && (
                      <span className="text-[#BE123C] font-semibold">
                        {tx('超限', 'Over cap')}
                      </span>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      )}

      {/* 3. Filter Pills, Search, Sort Selector & Sequential Batch Refresh */}
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          {/* Filter Pills */}
          <div className="flex flex-wrap items-center gap-1.5">
            {(
              [
                ['all', tx('全部', 'All'), filterCounts.all],
                ['core', tx('核心', 'Core'), filterCounts.core],
                ['idle', tx('吃灰', 'Idle'), filterCounts.idle],
                ['drift', tx('漂移', 'Drift'), filterCounts.drift],
                ['overlap', tx('冲突', 'Overlap'), filterCounts.overlap],
              ] as [SkillFilterKind, string, number][]
            ).map(([key, label, count]) => (
              <Button
                key={key}
                size="xs"
                variant={filterKind === key ? 'primary' : 'secondary'}
                onClick={() => setFilterKind(key)}
              >
                {label} {count}
              </Button>
            ))}
          </div>

          {/* Batch Refresh Controls */}
          <div className="flex flex-wrap items-center gap-1.5">
            {batchProgress ? (
              <>
                <span className="rounded-lg border border-[#BFDBFE] bg-[#EFF6FF] px-2 py-1 text-[11.5px] font-semibold text-[#1D4ED8] tabular-nums">
                  {batchProgress.done}/{batchProgress.total}
                </span>
                <Button
                  size="xs"
                  variant="danger"
                  leadingIcon={<Square className="h-3 w-3" />}
                  onClick={handleStopBatchRefresh}
                >
                  {tx('停止', 'Stop')}
                </Button>
              </>
            ) : (
              <Button
                size="xs"
                variant="secondary"
                disabled={batchTargets.length === 0}
                leadingIcon={<RefreshCw className="h-3 w-3" />}
                onClick={() => void handleBatchRefresh()}
                title={tx(
                  `按序刷新 ${batchTargets.length} 个已关联仓库的 Skill 口碑`,
                  `Sequentially refresh ${batchTargets.length} skills with repos`,
                )}
              >
                {tx('批量刷新', 'Batch Refresh')}
              </Button>
            )}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-[180px] flex-1 max-w-sm">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[#94A3B8]" />
            <input
              type="text"
              value={filterQ}
              onChange={(e) => setFilterQ(e.target.value)}
              placeholder={tx('筛选 Skill 名称 / slug / topic…', 'Filter skills or topics...')}
              className="w-full rounded-lg border border-[#D6DCE6] bg-white py-1.5 pl-8 pr-2.5 text-[12.5px]"
            />
          </div>

          <label className="inline-flex items-center gap-1.5 text-[12px] text-[#64748B]">
            <span>{tx('排序', 'Sort')}</span>
            <select
              value={sortBy}
              onChange={(e) => setSortBy(e.target.value as SkillSortKey)}
              className="rounded-lg border border-[#D6DCE6] bg-white px-2 py-1 text-[12px] text-[#0F172A]"
            >
              <option value="score">{tx('综合分', 'Score')}</option>
              <option value="usage">{tx('30d活跃', '30d Usage')}</option>
              <option value="tokens">{tx('Token税', 'Token Tax')}</option>
              <option value="stars">Stars</option>
            </select>
          </label>

          <span className="ml-auto text-[12px] text-[#64748B] tabular-nums">
            {visibleSkills.length}/{safeNum(audit.total_skills)}
          </span>
        </div>
      </div>

      {/* 4. Skill Cards Grid */}
      {visibleSkills.length === 0 ? (
        <div className="surface-card rounded-2xl border border-dashed border-[#CBD5E1] p-6 text-center text-[12.5px] text-[#64748B]">
          {tx('当前筛选条件下没有匹配的 Skill。', 'No skills match the current filter.')}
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
                      {s.lint.cross_client_drift && (
                        <span
                          title={
                            s.lint.missing_clients.length > 0
                              ? `${tx('缺失端:', 'Missing:')} ${s.lint.missing_clients.join(', ')}`
                              : undefined
                          }
                          className="rounded-full border border-[#FCD34D] bg-[#FEF3C7] px-2 py-0.5 text-[10.5px] font-medium text-[#92400E]"
                        >
                          {tx('缺端', 'Drift')}
                        </span>
                      )}
                      {isOverlap && (
                        <span className="rounded-full border border-[#FED7AA] bg-[#FFF7ED] px-2 py-0.5 text-[10.5px] font-medium text-[#C2410C]">
                          {tx('冲突', 'Overlap')}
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
                      {tx(`Lint (${lintWarnings.length})`, `Lint (${lintWarnings.length})`)}
                    </Button>
                  )}
                </div>

                {/* Expandable Lint Warnings */}
                {lintWarnings.length > 0 && isLintExpanded && (
                  <div className="rounded-xl border border-[#FCD34D] bg-[#FEF3C7]/45 p-2.5 space-y-1.5 text-[11.5px]">
                    <div className="flex flex-wrap items-center justify-between gap-2 font-medium text-[#92400E]">
                      <span className="inline-flex items-center gap-1">
                        <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                        <span>{tx('静态检查告警', 'Static Lint Warnings')}</span>
                      </span>
                      <span className="tabular-nums text-[11px]">
                        Lint {Math.round(safeNum(s.lint.lint_score))}/100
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
                            <span className="text-[#64748B] tabular-nums">
                              ★{formatCompactCount(sr.stars)}
                            </span>
                            <button
                              type="button"
                              aria-label={tx('复制命令', 'Copy cmd')}
                              title={`npx skills add ${sr.full_name}`}
                              onClick={() =>
                                void navigator.clipboard
                                  ?.writeText(`npx skills add ${sr.full_name}`)
                                  .then(() => onNotice(tx('已复制安装命令', 'Copied install cmd')))
                              }
                              className="inline-flex items-center text-[#2563EB] hover:text-[#1D4ED8]"
                            >
                              <Copy className="h-3 w-3" />
                            </button>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}

                {/* Card Actions */}
                <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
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
                          repoSlug.startsWith('http') ? repoSlug : `https://github.com/${repoSlug}`,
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
                        value={ratingDraft}
                        onChange={(e) => setRatingDraft(Number(e.target.value))}
                        className="rounded border border-[#D6DCE6] bg-white px-2 py-1"
                      >
                        {[5, 4, 3, 2, 1].map((n) => (
                          <option key={n} value={n}>
                            ★ {n}
                          </option>
                        ))}
                      </select>
                      <select
                        value={verdictDraft}
                        onChange={(e) => setVerdictDraft(e.target.value)}
                        className="rounded border border-[#D6DCE6] bg-white px-2 py-1"
                      >
                        <option value="keep">{tx('主力保留', 'Keep')}</option>
                        <option value="tune">{tx('需调优', 'Tune')}</option>
                        <option value="replace">{tx('可替代', 'Replace')}</option>
                      </select>
                      <input
                        type="text"
                        value={repoDraft}
                        onChange={(e) => setRepoDraft(e.target.value)}
                        placeholder="owner/repo"
                        className="min-w-0 flex-1 rounded border border-[#D6DCE6] bg-white px-2 py-1 font-mono"
                      />
                    </div>
                    <div className="flex items-center gap-2">
                      <input
                        type="text"
                        value={notesDraft}
                        onChange={(e) => setNotesDraft(e.target.value)}
                        placeholder={tx('个人使用备注 / 触发踩坑记录…', 'Personal notes...')}
                        className="min-w-0 flex-1 rounded border border-[#D6DCE6] bg-white px-2 py-1"
                      />
                      <Button
                        size="xs"
                        variant="primary"
                        onClick={() => void handleSaveReview(s.slug)}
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
  );
}
