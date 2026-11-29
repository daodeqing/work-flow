import { useState, type FormEvent } from 'react';
import {
  AlertTriangle,
  Copy,
  ExternalLink,
  RefreshCw,
  Search,
  Star,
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

interface SkillAuditPanelProps {
  audit: SkillAuditOverviewDto | null;
  loading: boolean;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

export function SkillAuditPanel({
  audit,
  loading,
  onRefresh,
  onNotice,
}: SkillAuditPanelProps) {
  const { tx } = useI18n();
  const [filterQ, setFilterQ] = useState('');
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
        repo_override: skill.user_review.custom_repo_url || skill.source_repo || undefined,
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

  const q = filterQ.trim().toLowerCase();
  const visibleSkills = audit.skills.filter(
    (s) =>
      !q ||
      s.name.toLowerCase().includes(q) ||
      s.slug.toLowerCase().includes(q) ||
      s.description.toLowerCase().includes(q),
  );

  return (
    <div className="space-y-4">
      {/* KPI & Trigger Dry-Run */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-[14px] font-semibold text-[#0F172A]">
              {tx('Skills 全景体检', 'Skills Health Summary')}
            </h2>
            <div className="flex items-center gap-2 text-[11.5px] font-medium text-[#475569] tabular-nums">
              <span>{audit.total_skills} {tx('个技能', 'skills')}</span>
              <span>· {audit.core_skills} {tx('高频', 'core')}</span>
              <span>· {audit.unused_skills} {tx('未用', 'unused')}</span>
              <span>· ~{audit.total_description_tokens} tok</span>
            </div>
          </div>

          {audit.overlap_pairs.length > 0 ? (
            <div className="space-y-1.5">
              <div className="text-[12px] font-medium text-[#B45309] flex items-center gap-1">
                <AlertTriangle className="h-3.5 w-3.5" />
                <span>{tx('潜在语义冲突 / 重叠描述', 'Semantic Overlap Warnings')}</span>
              </div>
              <div className="space-y-1">
                {audit.overlap_pairs.slice(0, 4).map((pair, idx) => (
                  <div
                    key={idx}
                    className="flex items-center justify-between gap-2 rounded-lg border border-[#FDE68A] bg-[#FFFBEB] px-2.5 py-1.5 text-[11.5px]"
                  >
                    <span className="font-mono font-semibold text-[#0F172A] truncate">
                      {pair.skill_a} ↔ {pair.skill_b}
                    </span>
                    <span className="shrink-0 text-[#B45309] tabular-nums">
                      {(pair.similarity * 100).toFixed(0)}% · {pair.shared_keywords.slice(0, 3).join(', ')}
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
              placeholder={tx('输入一句话任务，测试会命中哪个 Skill…', 'Test prompt against skills...')}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] px-2.5 py-1 text-[12px]"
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
                <div className="rounded-lg bg-[#FFFBEB] px-2.5 py-1 text-[11.5px] text-[#B45309]">
                  {triggerResult.ambiguity_warning}
                </div>
              )}
              <div className="flex flex-wrap gap-1.5">
                {triggerResult.matches.slice(0, 4).map((m) => (
                  <span
                    key={m.slug}
                    className={`rounded-lg border px-2 py-1 text-[11.5px] ${
                      m.confidence === 'high'
                        ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                        : 'border-[#E3E8F0] bg-[#FAFBFD] text-[#334155]'
                    }`}
                  >
                    {m.name} ({Math.round(m.score * 100)}%)
                  </span>
                ))}
              </div>
            </div>
          )}
        </section>
      </div>

      {/* Filter */}
      <div className="flex items-center gap-2">
        <div className="relative flex-1 max-w-sm">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[#94A3B8]" />
          <input
            type="text"
            value={filterQ}
            onChange={(e) => setFilterQ(e.target.value)}
            placeholder={tx('筛选 Skill 名称 / slug…', 'Filter skills...')}
            className="w-full rounded-lg border border-[#D6DCE6] bg-white py-1.5 pl-8 pr-2.5 text-[12.5px]"
          />
        </div>
        <span className="text-[12px] text-[#64748B]">
          {visibleSkills.length}/{audit.total_skills}
        </span>
      </div>

      {/* Skill Cards Grid */}
      <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
        {visibleSkills.map((s) => {
          const tb = skillTrendBadge(s.usage.trend, tx);
          const isEditing = editingSlug === s.slug;
          const rep = s.reputation;
          const repoSlug = s.user_review.custom_repo_url || rep?.source_repo || s.source_repo;

          return (
            <article
              key={s.slug}
              className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5"
            >
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span
                      className={`inline-flex h-5 w-5 items-center justify-center rounded text-[11px] font-bold ${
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
                    <span className={`rounded-full border px-2 py-0.5 text-[10.5px] font-semibold ${tb.cls}`}>
                      {tb.text}
                    </span>
                    {s.lint.cross_client_drift && (
                      <span className="rounded-full border border-[#FDE68A] bg-[#FFFBEB] px-2 py-0.5 text-[10.5px] font-medium text-[#B45309]">
                        {tx('缺端', 'Drift')}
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
                    30d: {s.usage.mentions_30d} · ~{s.lint.description_tokens} tok
                  </span>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-1">
                {s.installed_clients.map((c) => (
                  <ClientSourceBadge key={c} source={c} compact />
                ))}
                {s.user_review.rating && (
                  <span className="inline-flex items-center gap-0.5 rounded-full bg-[#FEF3C7] px-2 py-0.5 text-[10.5px] font-semibold text-[#B45309]">
                    <Star className="h-3 w-3 fill-current" />
                    {s.user_review.rating}
                  </span>
                )}
              </div>

              {rep && (
                <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 space-y-1.5 text-[11.5px]">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="font-mono font-semibold text-[#0F172A]">
                      {rep.source_repo || s.slug}
                    </span>
                    <div className="flex items-center gap-2 text-[#475569] tabular-nums">
                      {rep.github_stars !== null && <span>★ {rep.github_stars}</span>}
                      {rep.github_forks !== null && <span>Fork {rep.github_forks}</span>}
                      {rep.github_license && <span>{rep.github_license}</span>}
                    </div>
                  </div>
                  {rep.community_issues.length > 0 && (
                    <div className="text-[#475569] space-y-0.5">
                      {rep.community_issues.slice(0, 2).map((iss) => (
                        <div key={iss.number} className="flex items-center justify-between gap-2 truncate">
                          <button
                            type="button"
                            onClick={() => void openExternalUrl(iss.url)}
                            className="text-left text-[#2563EB] hover:underline truncate"
                          >
                            #{iss.number} {iss.title}
                          </button>
                          <span className="shrink-0 tabular-nums">👍{iss.thumbs_up}</span>
                        </div>
                      ))}
                    </div>
                  )}
                  {rep.similar_repos.length > 0 && (
                    <div className="pt-1 flex flex-wrap gap-1.5">
                      {rep.similar_repos.slice(0, 2).map((sr) => (
                        <button
                          key={sr.full_name}
                          type="button"
                          onClick={() =>
                            void navigator.clipboard
                              ?.writeText(`npx skills add ${sr.full_name}`)
                              .then(() => onNotice(tx('已复制安装命令', 'Copied install cmd')))
                          }
                          className="inline-flex items-center gap-1 rounded border border-[#E3E8F0] bg-white px-2 py-0.5 text-[11px] text-[#334155] hover:border-[#2563EB]"
                        >
                          <Copy className="h-3 w-3" />
                          <span>{sr.full_name} (★{sr.stars})</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              )}

              <div className="flex flex-wrap items-center gap-1.5 pt-1">
                <Button
                  size="xs"
                  variant="secondary"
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

              {isEditing && (
                <div className="rounded-xl border border-[#CBD5E1] bg-[#FAFBFD] p-2.5 space-y-2 text-[12px]">
                  <div className="flex flex-wrap items-center gap-2">
                    <select
                      value={ratingDraft}
                      onChange={(e) => setRatingDraft(Number(e.target.value))}
                      className="rounded border border-[#D6DCE6] bg-white px-2 py-1"
                    >
                      {[5, 4, 3, 2, 1].map((n) => (
                        <option key={n} value={n}>★ {n}</option>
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
                    <Button size="xs" variant="primary" onClick={() => void handleSaveReview(s.slug)}>
                      {tx('保存', 'Save')}
                    </Button>
                  </div>
                </div>
              )}
            </article>
          );
        })}
      </div>
    </div>
  );
}
