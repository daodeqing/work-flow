import { useEffect, useRef, useState, type FormEvent } from 'react';
import {
  AlertTriangle,
  Archive,
  GitBranch,
  RotateCcw,
  Save,
  Scissors,
  Sparkles,
} from 'lucide-react';
import { hubApi } from '../api/client';
import { ClientSourceBadge } from '../components/StatusBadge';
import { Button, MorphButton, StretchToggle } from '../components/ui/Button';
import { useCardStagger } from '../components/ui/motion';
import { useI18n } from '../i18n';
import type {
  ClientSource,
  ContextHealthDto,
  GitStatusDto,
  HandoffDto,
  KnowledgeSourceFile,
  ProjectDto,
  PromotionTargetKind,
  SlimContextResponse,
} from '../types/api';

interface HandoffViewProps {
  projects: ProjectDto[];
  selectedProject: ProjectDto | null;
  onSelectProject: (p: ProjectDto) => void;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

export function HandoffView({
  projects,
  selectedProject,
  onSelectProject,
  onRefresh,
  onNotice,
}: HandoffViewProps) {
  const { tx, clientLabel } = useI18n();
  const active = selectedProject ?? projects[0] ?? null;

  const [clientSource, setClientSource] = useState<ClientSource>('codex');
  const [summaryText, setSummaryText] = useState('');
  const [nextAction, setNextAction] = useState('');
  const [decision, setDecision] = useState('');
  const [handoffStatus, setHandoffStatus] = useState<'idle' | 'loading' | 'success'>('idle');
  const [latestCapsule, setLatestCapsule] = useState<string | null>(null);

  const [handoffs, setHandoffs] = useState<HandoffDto[]>([]);
  const [gitStatus, setGitStatus] = useState<GitStatusDto | null>(null);
  const [contextHealth, setContextHealth] = useState<ContextHealthDto | null>(
    null,
  );
  const [slimPreview, setSlimPreview] = useState<SlimContextResponse | null>(
    null,
  );

  // Promote form
  const [sourceFile, setSourceFile] = useState<KnowledgeSourceFile>('memory');
  const [targetKind, setTargetKind] =
    useState<PromotionTargetKind>('global_rule');
  const [skillName, setSkillName] = useState('');
  const [promoTitle, setPromoTitle] = useState('');
  const [promoEntry, setPromoEntry] = useState('');
  const [triggerSync, setTriggerSync] = useState(true);
  const [promoting, setPromoting] = useState(false);

  const [banner, setBanner] = useState<{ kind: 'info' | 'warn'; text: string } | null>(
    null,
  );

  const rootRef = useRef<HTMLDivElement>(null);
  useCardStagger(rootRef, '.handoff-panel', active?.id ?? 'none');

  useEffect(() => {
    if (handoffStatus !== 'success') return;
    const t = window.setTimeout(() => setHandoffStatus('idle'), 1400);
    return () => window.clearTimeout(t);
  }, [handoffStatus]);

  const loadProjectPanels = async (projectId: string) => {
    try {
      const [hList, gStat, ctx] = await Promise.all([
        hubApi.listProjectHandoffs(projectId, 10),
        hubApi.getGitStatus(projectId),
        hubApi.getContextHealth(projectId),
      ]);
      setHandoffs(hList);
      setGitStatus(gStat);
      setContextHealth(ctx);
      setSlimPreview(null);
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('加载项目状态失败', 'Failed to load project state'),
      });
    }
  };

  useEffect(() => {
    if (!active) {
      setHandoffs([]);
      setGitStatus(null);
      setContextHealth(null);
      return;
    }
    void loadProjectPanels(active.id);
  }, [active?.id, active?.updated_at]);

  if (!active) {
    return (
      <div className="space-y-4">
        <h1 className="text-[20px] font-bold tracking-tight text-[#0F172A]">
          {tx('交接与防护', 'Handoff & Safety')}
        </h1>
        <div className="surface-card rounded-2xl p-8 text-center text-[13.5px] text-[#64748B]">
          {tx('请先添加项目', 'No projects yet')}
        </div>
      </div>
    );
  }

  const summaryLines = summaryText
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean);

  const handleSubmitHandoff = async (e: FormEvent) => {
    e.preventDefault();
    if (summaryLines.length < 3 || summaryLines.length > 5) {
      setBanner({
        kind: 'warn',
        text: tx(
          `请填写 3 至 5 行非空交接要点（当前 ${summaryLines.length} 行）。`,
          `Provide 3 to 5 non-empty summary lines (currently ${summaryLines.length}).`,
        ),
      });
      return;
    }
    setHandoffStatus('loading');
    setBanner(null);
    try {
      const res = await hubApi.createHandoff({
        project_slug_or_path: active.slug,
        summary_lines: summaryLines,
        client_source: clientSource,
        next_action: nextAction.trim() || undefined,
        decision: decision.trim() || undefined,
      });
      setLatestCapsule(res.capsule);
      setSummaryText('');
      setDecision('');
      setNextAction('');
      setHandoffStatus('success');
      onNotice(
        tx(
          `交接棒已保存（同步 ${res.synced_targets.length} 个目标）`,
          `Handoff saved (synced ${res.synced_targets.length} targets)`,
        ),
      );
      onRefresh();
      await loadProjectPanels(active.id);
    } catch (err) {
      setHandoffStatus('idle');
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('提交交接棒失败', 'Handoff submission failed'),
      });
    }
  };

  const handleSnapshot = async () => {
    setBanner(null);
    try {
      const snap = await hubApi.createGitSnapshot(active.id);
      onNotice(
        tx(
          `已记录快照（${snap.changed_files} 个变更文件）`,
          `Snapshot recorded (${snap.changed_files} changed files)`,
        ),
      );
      await loadProjectPanels(active.id);
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('Git 快照失败', 'Git snapshot failed'),
      });
    }
  };

  const handleWip = async (): Promise<boolean> => {
    setBanner(null);
    try {
      const res = await hubApi.createGitWip(active.id);
      setBanner({ kind: 'info', text: `${tx('已创建 WIP 快照：', 'Created WIP ref: ')}${res.wip_ref}` });
      onNotice(`${tx('已保存 WIP：', 'WIP saved: ')}${res.wip_ref}`);
      await loadProjectPanels(active.id);
      return true;
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('WIP 快照失败', 'WIP snapshot failed'),
      });
      return false;
    }
  };

  const handleRollbackWip = async () => {
    setBanner(null);
    try {
      const res = await hubApi.rollbackGitWip(active.id);
      setBanner({
        kind: 'info',
        text: `${tx('已回滚至 WIP：', 'Restored WIP ref: ')}${res.restored_ref}`,
      });
      await loadProjectPanels(active.id);
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('WIP 回滚失败', 'WIP rollback failed'),
      });
    }
  };

  const handleSlim = async (dryRun: boolean): Promise<boolean> => {
    setBanner(null);
    try {
      const res = await hubApi.slimContext(active.id, dryRun);
      setSlimPreview(res);
      if (!dryRun) {
        onNotice(tx(`已归档 ${res.archived_entries} 条历史`, `Archived ${res.archived_entries} entries`));
        await loadProjectPanels(active.id);
      }
      return true;
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('上下文瘦身失败', 'Context slimming failed'),
      });
      return false;
    }
  };

  const handlePromote = async (e: FormEvent) => {
    e.preventDefault();
    if (!promoEntry.trim()) {
      setBanner({ kind: 'warn', text: tx('请先填写待提炼的知识内容。', 'Enter the entry text to promote.') });
      return;
    }
    if (targetKind === 'skill' && !skillName.trim()) {
      setBanner({
        kind: 'warn',
        text: tx('提炼为共享 Skill 时需填写 Skill 标识。', 'Skill slug is required when promoting to a Skill.'),
      });
      return;
    }
    setPromoting(true);
    setBanner(null);
    try {
      const res = await hubApi.promoteKnowledge(active.id, {
        source_file: sourceFile,
        entry_text: promoEntry.trim(),
        target_kind: targetKind,
        skill_name: targetKind === 'skill' ? skillName.trim() : undefined,
        title: promoTitle.trim() || undefined,
        trigger_sync: triggerSync,
      });
      setPromoEntry('');
      setPromoTitle('');
      setSkillName('');
      setBanner({
        kind: 'info',
        text: tx(
          `已沉淀「${res.promoted_title}」至 ${res.target_path}`,
          `Promoted "${res.promoted_title}" to ${res.target_path}`,
        ),
      });
      onRefresh();
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('知识沉淀失败', 'Knowledge promotion failed'),
      });
    } finally {
      setPromoting(false);
    }
  };

  const tokenRatio = contextHealth
    ? Math.min(100, Math.round((contextHealth.est_tokens / 4000) * 100))
    : 0;
  const budgetScale = Math.max(0, Math.min(1, tokenRatio / 100));

  return (
    <div ref={rootRef} className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-[20px] font-bold tracking-tight text-[#0F172A]">
          {tx('交接与防护', 'Handoff & Safety')}
        </h1>
        <select
          aria-label={tx('当前项目', 'Active project')}
          value={active.id}
          onChange={(e) => {
            const found = projects.find((p) => p.id === e.target.value);
            if (found) onSelectProject(found);
          }}
          className="max-w-full rounded-xl border border-[#CBD5E1] bg-white px-3 py-1.5 text-[13px] font-semibold text-[#0F172A] shadow-xs focus:border-[#2563EB] focus:outline-none"
        >
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
      </div>

      {banner && (
        <div
          className={`panel-enter rounded-xl border px-3.5 py-2.5 text-[13px] break-words ${
            banner.kind === 'warn'
              ? 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]'
              : 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
          }`}
        >
          {banner.text}
        </div>
      )}

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <form
          onSubmit={handleSubmitHandoff}
          className="handoff-panel surface-card card-interactive relative overflow-hidden rounded-2xl p-4 space-y-3 min-w-0"
        >
          <div
            aria-hidden="true"
            className="absolute inset-x-0 top-0 h-1 bg-gradient-to-r from-[#2563EB] to-[#06B6D4]"
          />
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-[15.5px] font-bold text-[#0F172A]">
              {tx('交接记录', 'Handoff')}
            </h2>
            <span className="rounded-full bg-[#EFF6FF] px-2.5 py-0.5 text-[12px] font-semibold text-[#1D4ED8] tabular-nums">
              {summaryLines.length}/5 {tx('行', 'lines')}
            </span>
          </div>

          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
            <label className="space-y-1 block">
              <span className="text-[12.5px] font-medium text-[#475569]">
                {tx('来源客户端', 'Client Source')}
              </span>
              <select
                value={clientSource}
                onChange={(e) =>
                  setClientSource(e.target.value as ClientSource)
                }
                className="w-full rounded-lg border border-[#CBD5E1] bg-white px-2.5 py-1.5 text-[13px] focus:border-[#2563EB] focus:outline-none"
              >
                {(['antigravity', 'codex', 'cindy', 'claude', 't3', 'manual'] as ClientSource[]).map(
                  (c) => (
                    <option key={c} value={c}>
                      {clientLabel(c)}
                    </option>
                  ),
                )}
              </select>
            </label>
            <label className="space-y-1 block">
              <span className="text-[12.5px] font-medium text-[#475569]">
                {tx('下一步行动', 'Next Action')}
              </span>
              <input
                type="text"
                value={nextAction}
                onChange={(e) => setNextAction(e.target.value)}
                placeholder={tx('下一步（可选）…', 'Next step...')}
                className="rubber-input w-full rounded-lg border border-[#CBD5E1] bg-white px-2.5 py-1.5 text-[13px] focus:outline-none"
              />
            </label>
          </div>

          <label className="space-y-1 block">
            <span className="text-[12.5px] font-medium text-[#475569]">
              {tx('要点（3–5 行）', 'Summary (3–5 lines)')}
            </span>
            <textarea
              rows={4}
              value={summaryText}
              onChange={(e) => setSummaryText(e.target.value)}
              placeholder={tx(
                '每行一条（3–5 行）…',
                'One point per line (3–5)...',
              )}
              className="rubber-input w-full rounded-lg border border-[#CBD5E1] bg-white px-3 py-2 text-[13px] text-[#0F172A] focus:outline-none"
            />
          </label>

          <input
            type="text"
            value={decision}
            onChange={(e) => setDecision(e.target.value)}
            placeholder={tx('关键决策（可选）', 'Decision (optional)')}
            className="rubber-input w-full rounded-lg border border-[#CBD5E1] bg-white px-3 py-1.5 text-[13px] focus:outline-none"
          />

          <MorphButton
            type="submit"
            variant="primary"
            size="md"
            status={handoffStatus}
            idleLabel={tx('保存', 'Save')}
            loadingLabel={tx('保存中…', 'Saving...')}
            successLabel={tx('已保存', 'Saved')}
            idleIcon={<Save className="h-3.5 w-3.5" />}
          />

          {latestCapsule && (
            <pre className="panel-enter overflow-x-auto rounded-xl border border-[#DCE4F0] bg-[#F8FAFD] p-3 text-[12px] text-[#0F172A] whitespace-pre-wrap">
              {latestCapsule}
            </pre>
          )}
        </form>

        <div className="space-y-4 min-w-0">
          <section className="handoff-panel surface-card card-interactive relative overflow-hidden rounded-2xl p-4 space-y-3">
            <div
              aria-hidden="true"
              className={`absolute inset-x-0 top-0 h-1 ${
                gitStatus?.dirty
                  ? 'bg-gradient-to-r from-[#E11D48] to-[#F97316]'
                  : 'bg-gradient-to-r from-[#059669] to-[#14B8A6]'
              }`}
            />
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <GitBranch className="h-4 w-4 text-[#059669]" />
                <h2 className="text-[15.5px] font-bold text-[#0F172A]">
                  {tx('Git 状态', 'Git Guard')}
                </h2>
              </div>
              {gitStatus?.dirty ? (
                <span className="inline-flex items-center gap-1 rounded-full border border-[#FECDD3] bg-[#FFF1F2] px-2.5 py-0.5 text-[12px] font-semibold text-[#BE123C] tabular-nums">
                  <AlertTriangle className="h-3.5 w-3.5" />
                  <span>{tx(`有改动 (${gitStatus.changed_files})`, `Dirty (${gitStatus.changed_files})`)}</span>
                </span>
              ) : (
                <span className="rounded-full border border-[#6EE7B7] bg-[#ECFDF5] px-2.5 py-0.5 text-[12px] font-semibold text-[#047857]">
                  {gitStatus?.is_git_repo
                    ? tx('工作区干净', 'Clean')
                    : tx('非 Git 目录', 'No Git Repo')}
                </span>
              )}
            </div>

            <div className="text-[13px] text-[#475569] break-words">
              {gitStatus
                ? `${gitStatus.branch ?? tx('游离分支', 'detached')}: ${gitStatus.summary}`
                : tx('加载中…', 'Loading...')}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant="secondary"
                size="md"
                onClick={() => void handleSnapshot()}
              >
                {tx('记录快照', 'Snapshot')}
              </Button>
              <MorphButton
                variant="primary"
                size="md"
                idleLabel={tx('WIP 备份', 'WIP Snapshot')}
                loadingLabel={tx('备份中…', 'Saving...')}
                successLabel={tx('已备份', 'Saved')}
                onAction={handleWip}
              />
              <Button
                variant="danger"
                size="md"
                leadingIcon={<RotateCcw className="h-3.5 w-3.5" />}
                onClick={() => void handleRollbackWip()}
              >
                {tx('回滚 WIP', 'Rollback')}
              </Button>
            </div>
          </section>

          <section className="handoff-panel surface-card card-interactive relative overflow-hidden rounded-2xl p-4 space-y-3">
            <div
              aria-hidden="true"
              className={`absolute inset-x-0 top-0 h-1 ${
                contextHealth?.needs_slimming
                  ? 'bg-gradient-to-r from-[#D97706] to-[#F59E0B]'
                  : 'bg-gradient-to-r from-[#2563EB] to-[#6366F1]'
              }`}
            />
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-[15.5px] font-bold text-[#0F172A]">
                {tx('上下文 Token 预算', 'Context Budget')}
              </h2>
              {contextHealth?.needs_slimming && (
                <span className="rounded-full border border-[#FCD34D] bg-[#FFFBEB] px-2.5 py-0.5 text-[12px] font-semibold text-[#B45309]">
                  {tx('建议瘦身', 'Slimming Suggested')}
                </span>
              )}
            </div>

            <div className="space-y-1.5">
              <div className="flex justify-between text-[13px] text-[#475569] tabular-nums">
                <span>
                  {contextHealth?.total_chars ?? 0} {tx('字符', 'chars')} / ~
                  {contextHealth?.est_tokens ?? 0} tokens
                </span>
                <span>
                  {contextHealth?.stale_days ?? 0} {tx('天未更新', 'd stale')}
                </span>
              </div>
              <div className="h-2.5 w-full overflow-hidden rounded-full bg-[#E8EEF7]">
                <div
                  className={`h-full w-full origin-left rounded-full transition-transform duration-200 ease-[var(--ease-out)] ${
                    contextHealth?.needs_slimming
                      ? 'bg-gradient-to-r from-[#D97706] to-[#F59E0B]'
                      : 'bg-gradient-to-r from-[#2563EB] to-[#06B6D4]'
                  }`}
                  style={{ transform: `scaleX(${budgetScale})` }}
                />
              </div>
            </div>

            {contextHealth && contextHealth.files.length > 0 && (
              <div className="divide-y divide-[#EEF3FA] text-[13px]">
                {contextHealth.files.map((f) => (
                  <div
                    key={f.name}
                    className="flex items-center justify-between py-1 text-[#475569] tabular-nums"
                  >
                    <span className="font-semibold text-[#0F172A]">{f.name}</span>
                    <span>
                      {f.exists
                        ? `${f.chars} ch (${f.est_tokens} tok)`
                        : tx('未创建', 'missing')}
                    </span>
                  </div>
                ))}
              </div>
            )}

            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant="secondary"
                size="md"
                leadingIcon={<Scissors className="h-3.5 w-3.5" />}
                onClick={() => void handleSlim(true)}
              >
                {tx('预演瘦身', 'Dry-Run')}
              </Button>
              <MorphButton
                variant="primary"
                size="md"
                idleLabel={tx('瘦身归档', 'Slim & Archive')}
                loadingLabel={tx('归档中…', 'Slimming...')}
                successLabel={tx('已归档', 'Archived')}
                idleIcon={<Archive className="h-3.5 w-3.5" />}
                onAction={() => handleSlim(false)}
              />
            </div>

            {slimPreview && (
              <div className="panel-enter rounded-xl border border-[#DCE4F0] bg-[#F8FAFD] p-2.5 text-[13px] text-[#0F172A] tabular-nums">
                {slimPreview.dry_run ? tx('预演结果：', 'Dry-run: ') : tx('已归档：', 'Archived: ')}
                {slimPreview.archived_entries} {tx('条', 'entries')} (
                {slimPreview.before_tokens} -&gt; {slimPreview.after_tokens} tokens)
              </div>
            )}
          </section>
        </div>
      </div>

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <form
          onSubmit={handlePromote}
          className="handoff-panel surface-card card-interactive relative overflow-hidden rounded-2xl p-4 space-y-3 min-w-0"
        >
          <div
            aria-hidden="true"
            className="absolute inset-x-0 top-0 h-1 bg-gradient-to-r from-[#7C3AED] to-[#EC4899]"
          />
          <div className="flex items-center gap-2">
            <Sparkles className="h-4 w-4 text-[#7C3AED]" />
            <h2 className="text-[15.5px] font-bold text-[#0F172A]">
              {tx('经验沉淀', 'Promote')}
            </h2>
          </div>

          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
            <select
              aria-label={tx('来源文件', 'Source file')}
              value={sourceFile}
              onChange={(e) =>
                setSourceFile(e.target.value as KnowledgeSourceFile)
              }
              className="rounded-lg border border-[#CBD5E1] bg-white px-2.5 py-1.5 text-[13px]"
            >
              <option value="memory">{tx('源自 MEMORY.md', 'From MEMORY.md')}</option>
              <option value="decisions">{tx('源自 DECISIONS.md', 'From DECISIONS.md')}</option>
            </select>

            <select
              aria-label={tx('沉淀目标', 'Promotion target')}
              value={targetKind}
              onChange={(e) =>
                setTargetKind(e.target.value as PromotionTargetKind)
              }
              className="rounded-lg border border-[#CBD5E1] bg-white px-2.5 py-1.5 text-[13px]"
            >
              <option value="global_rule">{tx('升格为全局规则', 'To Global Rule')}</option>
              <option value="skill">{tx('升格为共享 Skill', 'To Shared Skill')}</option>
            </select>
          </div>

          {targetKind === 'skill' && (
            <input
              type="text"
              value={skillName}
              onChange={(e) => setSkillName(e.target.value)}
              placeholder={tx('Skill 标识（如 rust-release-check）', 'Skill slug (e.g. rust-release-check)')}
              className="rubber-input w-full rounded-lg border border-[#CBD5E1] bg-white px-3 py-1.5 text-[13px] focus:outline-none"
            />
          )}

          <input
            type="text"
            value={promoTitle}
            onChange={(e) => setPromoTitle(e.target.value)}
            placeholder={tx('标题（可选）', 'Title (optional)')}
            className="rubber-input w-full rounded-lg border border-[#CBD5E1] bg-white px-3 py-1.5 text-[13px] focus:outline-none"
          />

          <textarea
            rows={3}
            value={promoEntry}
            onChange={(e) => setPromoEntry(e.target.value)}
            placeholder={tx('可复用规则…', 'Reusable rule...')}
            className="rubber-input w-full rounded-lg border border-[#CBD5E1] bg-white px-3 py-2 text-[13px] focus:outline-none"
          />

          <div className="flex flex-wrap items-center justify-between gap-2">
            <StretchToggle
              checked={triggerSync}
              onChange={setTriggerSync}
              label={tx('沉淀后自动同步', 'Sync after promote')}
            />
            <Button
              type="submit"
              variant="accent"
              size="md"
              loading={promoting}
            >
              {promoting ? tx('沉淀中…', 'Promoting...') : tx('沉淀', 'Promote')}
            </Button>
          </div>
        </form>

        <section className="handoff-panel surface-card card-interactive relative overflow-hidden rounded-2xl p-4 space-y-3 min-w-0">
          <div
            aria-hidden="true"
            className="absolute inset-x-0 top-0 h-1 bg-gradient-to-r from-[#0EA5E9] to-[#2563EB]"
          />
          <h2 className="text-[15.5px] font-bold text-[#0F172A]">
            {tx('最近交接记录', 'Recent Handoffs')}
          </h2>
          {handoffs.length === 0 ? (
            <div className="text-[13px] text-[#64748B]">
              {tx('暂无交接记录', 'No handoffs')}
            </div>
          ) : (
            <div className="space-y-3 max-h-72 overflow-y-auto">
              {handoffs.map((h) => (
                <div
                  key={h.id}
                  className="border-b border-[#EEF3FA] pb-2.5 last:border-b-0 space-y-1.5"
                >
                  <div className="flex items-center justify-between gap-2 text-[12.5px]">
                    <ClientSourceBadge source={h.client_source} compact />
                    <span className="text-[#64748B] tabular-nums">
                      {h.created_at.slice(0, 16).replace('T', ' ')}
                    </span>
                  </div>
                  <ul className="space-y-0.5 text-[13px] text-[#0F172A]">
                    {h.summary_lines.map((line, i) => (
                      <li key={i} className="break-words">
                        • {line}
                      </li>
                    ))}
                  </ul>
                </div>
              ))}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
