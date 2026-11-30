import { useEffect, useMemo, useState, type FormEvent } from 'react';
import {
  AlertTriangle,
  Archive,
  CheckCircle2,
  Copy,
  FileCode2,
  FlaskConical,
  GitBranch,
  GitMerge,
  Link2,
  Play,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Terminal,
  Trash2,
  X,
} from 'lucide-react';
import { toast } from 'sonner';
import { advisorApi } from '../../api/advisor';
import { pipelineApi } from '../../api/pipeline';
import { Button } from '../../components/ui/Button';
import { useFieldShake } from '../../hooks/useFieldShake';
import { useI18n } from '../../i18n';
import type {
  AdvisorBackendDto,
  MergeDryRunDto,
  PipelineReviewVerdict,
  PipelineRoleProfileDto,
  PipelineRunDetailDto,
  PipelineSliceDto,
  WorktreeSessionCandidateDto,
} from '../../types/api';
import { extractReviewJsonPayload } from './PipelineTriageBoard';

interface PipelineSliceDrawerProps {
  detail: PipelineRunDetailDto;
  slice: PipelineSliceDto;
  roles: PipelineRoleProfileDto[];
  backends: AdvisorBackendDto[];
  onClose: () => void;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

type SliceStageTab = 'contract' | 'implement' | 'review' | 'merge';

export function PipelineSliceDrawer({
  detail,
  slice,
  roles,
  backends,
  onClose,
  onRefresh,
  onNotice,
}: PipelineSliceDrawerProps) {
  const { tx } = useI18n();
  const [stageTab, setStageTab] = useState<SliceStageTab>(() => {
    if (slice.status === 'in_review' || slice.status === 'rework') return 'review';
    if (slice.status === 'main_verify' || slice.status === 'merged_archived') return 'merge';
    if (slice.status === 'in_worktree' || slice.status === 'evidence_ready') return 'implement';
    return 'contract';
  });

  // Contract & isolation edits
  const [contractText, setContractText] = useState(slice.contract_markdown);
  const [allowedText, setAllowedText] = useState(slice.allowed_globs.join(', '));
  const [forbiddenText, setForbiddenText] = useState(slice.forbidden_globs.join(', '));
  const [guardrailsText, setGuardrailsText] = useState(slice.guardrails.join('\n'));
  const [acceptanceText, setAcceptanceText] = useState(slice.acceptance_criteria.join('\n'));
  const [designSelected, setDesignSelected] = useState(slice.design_selected_option || 'A');
  const [designNote, setDesignNote] = useState(slice.design_decision_note || '');
  const [busyAction, setBusyAction] = useState<string | null>(null);

  // Implementation, Worktree CLI & Evidence state
  const implementerRole = roles.find((r) => r.role_key === 'implementer');
  const [cliClient, setCliClient] = useState(
    slice.implementer_client || implementerRole?.preferred_client || 'codex',
  );
  const [cliModel, setCliModel] = useState(
    slice.implementer_model || implementerRole?.model_id || '',
  );
  const [cliSessionId, setCliSessionId] = useState(slice.implementer_session_id || '');
  const [candidates, setCandidates] = useState<WorktreeSessionCandidateDto[]>([]);
  const [evCommand, setEvCommand] = useState('cargo test');
  const [evExitCode, setEvExitCode] = useState('0');
  const [evExcerpt, setEvExcerpt] = useState('');
  const [waiveReason, setWaiveReason] = useState('');

  // Read-only Review state
  const [reviewKind, setReviewKind] = useState<'frontend' | 'backend' | 'design'>(() =>
    slice.scope_kind === 'frontend' ? 'frontend' : 'backend',
  );
  const targetReviewRole = roles.find((r) =>
    reviewKind === 'backend' ? r.role_key === 'reviewer_backend' : r.role_key === 'reviewer_frontend',
  );
  const [revBackendId, setRevBackendId] = useState('');
  const [revClient, setRevClient] = useState(targetReviewRole?.preferred_client || 'codex');
  const [revModel, setRevModel] = useState(targetReviewRole?.model_id || 'default');
  const [revEffort, setRevEffort] = useState(targetReviewRole?.reasoning_effort || 'high');
  const [revSessionId, setRevSessionId] = useState('');
  const [revVerdict, setRevVerdict] = useState<PipelineReviewVerdict>('approved');
  const [revMarkdown, setRevMarkdown] = useState('');
  const [runShadowAlso, setRunShadowAlso] = useState(false);
  const [streamingReview, setStreamingReview] = useState(false);
  const [streamPreview, setStreamPreview] = useState('');
  const [shadowPreview, setShadowPreview] = useState('');
  const [reworkReason, setReworkReason] = useState('');

  // Main verify & Controlled Merge state
  const [dryRunResult, setDryRunResult] = useState<MergeDryRunDto | null>(null);
  const [mvCommand, setMvCommand] = useState(slice.main_verify?.command || 'pnpm build && cargo test');
  const [mvExitCode, setMvExitCode] = useState(
    slice.main_verify ? String(slice.main_verify.exit_code) : '0',
  );
  const [mvExcerpt, setMvExcerpt] = useState(slice.main_verify?.output_excerpt || '');
  const [uiVerified, setUiVerified] = useState(slice.runtime_smoke_confirmed);
  const [customArchiveTag, setCustomArchiveTag] = useState('');
  const [cleanupWorktree, setCleanupWorktree] = useState(true);

  const { fieldClass, triggerError, clearError, clearAll } = useFieldShake<
    'evCommand' | 'revMarkdown' | 'mvCommand'
  >();

  useEffect(() => {
    setContractText(slice.contract_markdown);
    setAllowedText(slice.allowed_globs.join(', '));
    setForbiddenText(slice.forbidden_globs.join(', '));
    setGuardrailsText(slice.guardrails.join('\n'));
    setAcceptanceText(slice.acceptance_criteria.join('\n'));
    setDesignSelected(slice.design_selected_option || 'A');
    setDesignNote(slice.design_decision_note || '');
    setCliSessionId(slice.implementer_session_id || '');
    setUiVerified(slice.runtime_smoke_confirmed);
    setDryRunResult(null);
    clearAll();
  }, [clearAll, slice]);

  useEffect(() => {
    if (!targetReviewRole) return;
    setRevClient(targetReviewRole.preferred_client);
    setRevModel(targetReviewRole.model_id);
    setRevEffort(targetReviewRole.reasoning_effort);
    const matching = backends.find(
      (b) =>
        b.available &&
        (b.cliKind?.toLowerCase() === targetReviewRole.preferred_client.toLowerCase() ||
          b.id.toLowerCase().includes(targetReviewRole.preferred_client.toLowerCase())),
    );
    if (matching) setRevBackendId(matching.id);
  }, [reviewKind, targetReviewRole, backends]);

  const matchedShadowBackend = useMemo(() => {
    const sc = targetReviewRole?.shadow_client?.trim().toLowerCase();
    if (!sc) return null;
    return (
      backends.find(
        (b) => b.available && (b.cliKind?.toLowerCase() === sc || b.id.toLowerCase().includes(sc)),
      ) ?? null
    );
  }, [backends, targetReviewRole]);

  const splitCommaOrLines = (raw: string) =>
    raw
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter(Boolean);

  const handleSaveContract = async () => {
    setBusyAction('save_contract');
    try {
      await pipelineApi.updateSlice(slice.id, {
        contract_markdown: contractText,
        allowed_globs: splitCommaOrLines(allowedText),
        forbidden_globs: splitCommaOrLines(forbiddenText),
        guardrails: guardrailsText
          .split(/\r?\n/)
          .map((s) => s.trim())
          .filter(Boolean),
        acceptance_criteria: acceptanceText
          .split(/\r?\n/)
          .map((s) => s.trim())
          .filter(Boolean),
      });
      onNotice(tx('切片合同与隔离范围已保存。', 'Slice contract updated.'));
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleCommitPlan = async () => {
    setBusyAction('commit_plan');
    try {
      await pipelineApi.commitPlan(slice.id);
      onNotice(tx('计划合同已持久化并同步提交。', 'Plan contract committed.'));
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleDesignDecision = async () => {
    setBusyAction('design_decision');
    try {
      await pipelineApi.recordDesignDecision(slice.id, {
        selected_option: designSelected.trim() || 'A',
        decision_note: designNote.trim() || undefined,
      });
      onNotice(tx('视觉方案已定稿签字。', 'Design direction signed off.'));
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleCreateWorktree = async () => {
    setBusyAction('worktree');
    try {
      await pipelineApi.createWorktree(slice.id, {});
      onNotice(tx('Git 隔离 Worktree 与临时分支已就绪。', 'Isolated worktree created.'));
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleDeleteSlice = async () => {
    setBusyAction('delete');
    try {
      await pipelineApi.deleteSlice(slice.id);
      onNotice(tx('切片已删除。', 'Slice deleted.'));
      onClose();
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleLaunchCli = async (resumeExisting: boolean) => {
    if (!slice.worktree_path) {
      onNotice(tx('请先创建 Git 隔离 Worktree。', 'Create worktree first.'));
      return;
    }
    try {
      await advisorApi.launchWorktreeCli({
        client: cliClient,
        worktreePath: slice.worktree_path,
        sessionId: resumeExisting ? cliSessionId.trim() || undefined : undefined,
        modelId: cliModel.trim() || undefined,
        reasoningEffort: implementerRole?.reasoning_effort || 'high',
      });
      onNotice(tx('已在隔离 Worktree 目录拉起原生终端。', 'Launched native CLI in worktree.'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    }
  };

  const handleDiscoverSessions = async () => {
    setBusyAction('discover_sessions');
    try {
      const list = await pipelineApi.findCandidateSessions(slice.id);
      setCandidates(list);
      onNotice(tx(`匹配到 ${list.length} 条工作区会话。`, `Found ${list.length} workspace sessions.`));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleBindSession = async (c: WorktreeSessionCandidateDto) => {
    setBusyAction('bind_session');
    try {
      await pipelineApi.updateSlice(slice.id, {
        implementer_client: c.client,
        implementer_model: c.primary_model || undefined,
        implementer_session_id: c.session_id,
      });
      setCliClient(c.client);
      if (c.primary_model) setCliModel(c.primary_model);
      setCliSessionId(c.session_id);
      onNotice(tx('已绑定实施会话，反自审门禁生效。', 'Implementer session bound.'));
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleSubmitEvidence = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!evCommand.trim()) {
      const msg = tx('请输入实跑验证命令', 'Enter verification command');
      triggerError('evCommand', msg);
      toast.error(msg);
      return;
    }
    setBusyAction('evidence');
    try {
      await pipelineApi.submitEvidence(slice.id, {
        command: evCommand.trim(),
        exit_code: Number(evExitCode) || 0,
        output_excerpt: evExcerpt.trim() || 'exit 0',
        implementer_client: cliClient.trim() || undefined,
        implementer_model: cliModel.trim() || undefined,
        implementer_session_id: cliSessionId.trim() || undefined,
        waive_preflight_reason: waiveReason.trim() || undefined,
      });
      clearError('evCommand');
      onNotice(tx('实跑证据与 Layer 1 预检门禁已记录。', 'Evidence & pre-flight recorded.'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleRunReadonlyStream = async () => {
    if (!slice.worktree_path) {
      toast.error(tx('请先创建并绑定隔离 Worktree。', 'Worktree path required.'));
      return;
    }
    const backend =
      backends.find((b) => b.id === revBackendId && b.available) ??
      backends.find((b) => b.available);
    if (!backend) {
      toast.error(tx('未检测到可用的本地参谋或只读 CLI 后端。', 'No local advisor backend found.'));
      return;
    }
    setStreamingReview(true);
    setStreamPreview('');
    setShadowPreview('');
    let mainAcc = '';
    const pfSummary = slice.preflight_report
      ? `passed=${slice.preflight_report.passed}, blocking=${slice.preflight_report.blocking_count}, warnings=${slice.preflight_report.warning_count}`
      : undefined;

    try {
      const { dispose } = await advisorApi.runReadonlyReview(
        {
          backendId: backend.id,
          modelId: revModel.trim() || backend.models[0] || 'default',
          reasoningEffort: revEffort,
          worktreePath: slice.worktree_path,
          baseBranch: detail.run.base_branch,
          reviewKind,
          contractMarkdown: slice.contract_markdown || slice.title,
          preflightSummary: pfSummary,
          diffSummary: slice.changed_files.join('\n') || undefined,
          customGuardrails: targetReviewRole?.system_guardrails,
        },
        (ev) => {
          if (ev.kind === 'delta') {
            mainAcc += ev.text;
            setStreamPreview(mainAcc);
          } else if (ev.kind === 'done') {
            setStreamingReview(false);
            setRevMarkdown(mainAcc);
            clearError('revMarkdown');
            const parsed = extractReviewJsonPayload(mainAcc);
            if (parsed?.verdict === 'approved' || parsed?.verdict === 'changes_requested') {
              setRevVerdict(parsed.verdict);
            }
            dispose();
          } else if (ev.kind === 'error') {
            setStreamingReview(false);
            toast.error(ev.text);
            dispose();
          }
        },
      );

      if (
        runShadowAlso &&
        matchedShadowBackend &&
        targetReviewRole?.shadow_model_id?.trim()
      ) {
        let shadowAcc = '';
        const shadowStream = await advisorApi.runShadowReview(
          {
            backendId: matchedShadowBackend.id,
            modelId: targetReviewRole.shadow_model_id.trim(),
            reasoningEffort: targetReviewRole.shadow_reasoning_effort || 'high',
            worktreePath: slice.worktree_path,
            baseBranch: detail.run.base_branch,
            reviewKind,
            contractMarkdown: slice.contract_markdown || slice.title,
            preflightSummary: pfSummary,
            diffSummary: slice.changed_files.join('\n') || undefined,
            customGuardrails: targetReviewRole.system_guardrails,
            isShadow: true,
          },
          (ev) => {
            if (ev.kind === 'delta') {
              shadowAcc += ev.text;
              setShadowPreview(shadowAcc);
            } else if (ev.kind === 'done') {
              const sp = extractReviewJsonPayload(shadowAcc);
              void pipelineApi.submitReview(slice.id, {
                review_kind: reviewKind,
                reviewer_role: targetReviewRole.role_key,
                reviewer_client: targetReviewRole.shadow_client,
                reviewer_model: targetReviewRole.shadow_model_id,
                reviewer_reasoning: targetReviewRole.shadow_reasoning_effort || 'high',
                is_shadow: true,
                verdict:
                  sp?.verdict === 'changes_requested' ? 'changes_requested' : 'approved',
                summary: sp?.summary || 'Shadow A/B review',
                findings: (sp?.findings ?? []).map((f) => ({
                  severity: f.severity || 'medium',
                  category: f.category || 'logic',
                  file: f.file ?? null,
                  line: f.line ?? null,
                  line_end: f.line_end ?? null,
                  summary: (f.summary || f.detail || 'Shadow finding').slice(0, 180),
                  detail: f.detail ?? null,
                  evidence_snippet: f.evidence_snippet ?? null,
                  suggestion: f.suggestion ?? null,
                })),
                raw_report_markdown: shadowAcc,
              });
              shadowStream.dispose();
            } else if (ev.kind === 'error') {
              shadowStream.dispose();
            }
          },
        );
      }
    } catch (err) {
      setStreamingReview(false);
      toast.error(err instanceof Error ? err.message : String(err));
    }
  };

  const handleSubmitReview = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!revMarkdown.trim()) {
      const msg = tx('请先启动只读复核或粘贴复核报告', 'Run review or paste report first');
      triggerError('revMarkdown', msg);
      toast.error(msg);
      return;
    }
    setBusyAction('submit_review');
    try {
      const parsed = extractReviewJsonPayload(revMarkdown);
      const effVerdict =
        parsed?.verdict === 'approved' || parsed?.verdict === 'changes_requested'
          ? parsed.verdict
          : revVerdict;
      const findings = (parsed?.findings ?? [])
        .filter((f) => f && (f.summary || f.detail))
        .map((f) => ({
          severity: f.severity || 'medium',
          category: f.category || 'logic',
          file: f.file ?? null,
          line: f.line ?? null,
          line_end: f.line_end ?? null,
          summary: (f.summary || f.detail || 'Review finding').slice(0, 180),
          detail: f.detail ?? null,
          evidence_snippet: f.evidence_snippet ?? null,
          suggestion: f.suggestion ?? null,
        }));
      await pipelineApi.submitReview(slice.id, {
        review_kind: reviewKind,
        reviewer_role:
          reviewKind === 'backend' ? 'reviewer_backend' : 'reviewer_frontend',
        reviewer_client: revClient.trim() || 'manual',
        reviewer_model: revModel.trim() || 'manual',
        reviewer_reasoning: revEffort,
        reviewer_session_id: revSessionId.trim() || undefined,
        verdict: effVerdict,
        summary: parsed?.summary || undefined,
        findings,
        raw_report_markdown: revMarkdown,
      });
      setRevMarkdown('');
      clearError('revMarkdown');
      onNotice(tx('只读复核结论已写入切片门禁。', 'Review verdict recorded.'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleRework = async () => {
    setBusyAction('rework');
    try {
      await pipelineApi.requestRework(slice.id, {
        reason: reworkReason.trim() || undefined,
      });
      onNotice(tx('已打回原实施线程执行定向返工。', 'Sent back for surgical rework.'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleDryRun = async () => {
    setBusyAction('dry_run');
    try {
      const res = await pipelineApi.mergeDryRun(slice.id);
      setDryRunResult(res);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleMainVerify = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!mvCommand.trim()) {
      const msg = tx('请输入主干全量验收命令', 'Enter main-branch verify command');
      triggerError('mvCommand', msg);
      toast.error(msg);
      return;
    }
    setBusyAction('main_verify');
    try {
      await pipelineApi.submitMainVerify(slice.id, {
        command: mvCommand.trim(),
        exit_code: Number(mvExitCode) || 0,
        output_excerpt: mvExcerpt.trim() || 'exit 0',
        ui_verified: uiVerified,
      });
      clearError('mvCommand');
      onNotice(tx('主干全量验收记录已保存。', 'Main-branch verification saved.'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleMergeArchive = async () => {
    setBusyAction('merge_archive');
    try {
      await pipelineApi.mergeArchive(slice.id, {
        archive_ref: customArchiveTag.trim() || undefined,
        cleanup_worktree: cleanupWorktree,
      });
      onNotice(tx('已受控合入主干、创建归档标签并清理 Worktree。', 'Merged & archived slice cleanly.'));
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleRevertMerged = async () => {
    setBusyAction('revert');
    try {
      await pipelineApi.revertMerged(slice.id);
      onNotice(tx('已执行 git revert -m 1 安全回滚并置为返工状态。', 'Reverted merge commit safely.'));
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <div className="surface-card rounded-2xl border border-[#CBD5E1] p-4 space-y-3 min-w-0">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-2 pb-2.5 border-b border-[#E8EDF4]">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <span className="rounded bg-[#0F172A] px-2 py-0.5 font-mono text-[11px] font-semibold text-white">
            S{String(slice.seq).padStart(2, '0')}
          </span>
          <h3 className="text-[14px] font-semibold text-[#0F172A] truncate">
            {slice.title}
          </h3>
          <span className="rounded-full border border-[#DBEAFE] bg-[#EFF6FF] px-2 py-0.5 text-[10.5px] font-medium text-[#1D4ED8]">
            {slice.status}
          </span>
          {slice.rework_round > 0 && (
            <span className="rounded-full border border-[#FDE68A] bg-[#FFFBEB] px-2 py-0.5 text-[10.5px] font-medium text-[#B45309]">
              R{slice.rework_round}
            </span>
          )}
        </div>
        <div className="flex items-center gap-1.5 shrink-0">
          {slice.status !== 'merged_archived' && (
            <Button
              size="xs"
              variant="danger"
              loading={busyAction === 'delete'}
              leadingIcon={<Trash2 className="h-3 w-3" />}
              onClick={() => void handleDeleteSlice()}
            >
              {tx('删除', 'Delete')}
            </Button>
          )}
          <Button
            size="xs"
            variant="ghost"
            leadingIcon={<X className="h-3.5 w-3.5" />}
            onClick={onClose}
          >
            {tx('关闭', 'Close')}
          </Button>
        </div>
      </div>

      {/* Stage Sub-tabs */}
      <div className="flex flex-wrap items-center gap-1.5">
        {(
          [
            ['contract', tx('契约与隔离', 'Contract')],
            ['implement', tx('实装与证据', 'Implement')],
            ['review', tx('只读复核', 'Review')],
            ['merge', tx('主干合入', 'Merge')],
          ] as [SliceStageTab, string][]
        ).map(([id, label]) => (
          <Button
            key={id}
            size="xs"
            variant={stageTab === id ? 'primary' : 'secondary'}
            onClick={() => setStageTab(id)}
          >
            {label}
          </Button>
        ))}
      </div>

      {/* 1. Contract & Isolation */}
      {stageTab === 'contract' && (
        <div className="space-y-2.5">
          {slice.conflict_overlaps.length > 0 && (
            <div className="rounded-xl border border-[#FDE68A] bg-[#FFFBEB] px-3 py-2 text-[11.5px] text-[#92400E] flex items-start gap-2">
              <AlertTriangle className="h-4 w-4 shrink-0 mt-0.5" />
              <div>
                {tx('作用域重叠预警：', 'Scope Overlap Radar: ')}
                {slice.conflict_overlaps
                  .map((o) => `S${o.other_slice_seq}(${o.overlapping_globs.join(', ')})`)
                  .join(' ; ')}
              </div>
            </div>
          )}

          <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
            <label className="block space-y-1">
              <span className="text-[11px] font-medium text-[#475569]">
                {tx('允许修改路径 (Allowed Globs)', 'Allowed Globs')}
              </span>
              <input
                value={allowedText}
                onChange={(e) => setAllowedText(e.target.value)}
                placeholder="crates/wp-core/src/*, web/src/views/*"
                className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1.5 font-mono text-[11px]"
              />
            </label>
            <label className="block space-y-1">
              <span className="text-[11px] font-medium text-[#475569]">
                {tx('禁止触碰路径 (Forbidden Globs)', 'Forbidden Globs')}
              </span>
              <input
                value={forbiddenText}
                onChange={(e) => setForbiddenText(e.target.value)}
                placeholder="crates/ecpa-core/**"
                className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1.5 font-mono text-[11px]"
              />
            </label>
          </div>

          <label className="block space-y-1">
            <span className="text-[11px] font-medium text-[#475569]">
              {tx('自包含任务合同 (Markdown)', 'Self-Contained Contract')}
            </span>
            <textarea
              rows={4}
              value={contractText}
              onChange={(e) => setContractText(e.target.value)}
              className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1.5 font-mono text-[11px]"
            />
          </label>

          <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
            <label className="block space-y-1">
              <span className="text-[11px] font-medium text-[#475569]">
                {tx('工程护栏 (每行一条)', 'Engineering Guardrails')}
              </span>
              <textarea
                rows={2}
                value={guardrailsText}
                onChange={(e) => setGuardrailsText(e.target.value)}
                className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
              />
            </label>
            <label className="block space-y-1">
              <span className="text-[11px] font-medium text-[#475569]">
                {tx('验收标准 (每行一条)', 'Acceptance Criteria')}
              </span>
              <textarea
                rows={2}
                value={acceptanceText}
                onChange={(e) => setAcceptanceText(e.target.value)}
                className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
              />
            </label>
          </div>

          {/* Visual Mockup Sign-off if frontend/design */}
          <div className="rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-2.5 flex flex-wrap items-center gap-2">
            <span className="text-[11px] font-semibold text-[#334155]">
              {tx('视觉效果图定稿：', 'Design Sign-Off:')}
            </span>
            <input
              value={designSelected}
              onChange={(e) => setDesignSelected(e.target.value)}
              placeholder="A / B"
              className="w-20 rounded border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
            />
            <input
              value={designNote}
              onChange={(e) => setDesignNote(e.target.value)}
              placeholder={tx('选定理由/布局备注...', 'Decision note...')}
              className="flex-1 min-w-[160px] rounded border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
            />
            <Button
              size="xs"
              variant="secondary"
              loading={busyAction === 'design_decision'}
              onClick={() => void handleDesignDecision()}
            >
              {tx('确认方案', 'Sign Off')}
            </Button>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              size="xs"
              variant="secondary"
              loading={busyAction === 'save_contract'}
              onClick={() => void handleSaveContract()}
            >
              {tx('保存合同', 'Save Contract')}
            </Button>
            <Button
              size="xs"
              variant="primary"
              loading={busyAction === 'commit_plan'}
              onClick={() => void handleCommitPlan()}
            >
              {tx('提交计划', 'Commit Plan')}
            </Button>
            <Button
              size="xs"
              variant="primary"
              loading={busyAction === 'worktree'}
              leadingIcon={<GitBranch className="h-3 w-3" />}
              onClick={() => void handleCreateWorktree()}
            >
              {tx('建Worktree', 'Worktree')}
            </Button>
            <Button
              size="xs"
              variant="subtle"
              leadingIcon={<Copy className="h-3 w-3" />}
              onClick={async () => {
                await navigator.clipboard.writeText(slice.dispatch_prompt);
                onNotice(tx('已复制完整派工合同到剪贴板。', 'Copied dispatch prompt.'));
              }}
            >
              {tx('复制派工单', 'Copy Prompt')}
            </Button>
          </div>
        </div>
      )}

      {/* 2. Implement, Session Auto-Bind & Layer 1 Gate */}
      {stageTab === 'implement' && (
        <div className="space-y-2.5">
          <div className="rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-2.5 text-[11.5px] space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <GitBranch className="h-3.5 w-3.5 text-[#2563EB]" />
              <span className="font-mono text-[#0F172A]">
                {slice.worktree_path || tx('尚未创建隔离 Worktree', 'No worktree created yet')}
              </span>
              {slice.temp_branch && (
                <span className="rounded bg-white border border-[#CBD5E1] px-1.5 py-0.5 font-mono text-[10.5px]">
                  {slice.temp_branch}
                </span>
              )}
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
            <select
              value={cliClient}
              onChange={(e) => setCliClient(e.target.value)}
              className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11.5px]"
            >
              <option value="codex">codex</option>
              <option value="claude">claude</option>
              <option value="gemini">gemini</option>
              <option value="terminal">terminal</option>
            </select>
            <input
              value={cliModel}
              onChange={(e) => setCliModel(e.target.value)}
              placeholder="implementer model"
              className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px]"
            />
            <input
              value={cliSessionId}
              onChange={(e) => setCliSessionId(e.target.value)}
              placeholder="implementer session_id"
              className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px]"
            />
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              size="xs"
              variant="primary"
              leadingIcon={<Terminal className="h-3 w-3" />}
              onClick={() => void handleLaunchCli(false)}
            >
              {tx('开Worktree', 'Launch CLI')}
            </Button>
            {cliSessionId.trim() && (
              <Button
                size="xs"
                variant="secondary"
                leadingIcon={<Play className="h-3 w-3" />}
                onClick={() => void handleLaunchCli(true)}
              >
                {tx('续原线程', 'Resume CLI')}
              </Button>
            )}
            <Button
              size="xs"
              variant="subtle"
              loading={busyAction === 'discover_sessions'}
              leadingIcon={<Link2 className="h-3 w-3" />}
              onClick={() => void handleDiscoverSessions()}
            >
              {tx('绑定会话', 'Find Sessions')}
            </Button>
          </div>

          {candidates.length > 0 && (
            <div className="rounded-xl border border-[#E2E8F0] bg-white p-2 space-y-1 max-h-36 overflow-auto">
              {candidates.map((c) => (
                <div
                  key={`${c.client}-${c.session_id}`}
                  className="flex flex-wrap items-center justify-between gap-2 text-[11px] py-1 border-b border-[#F1F5F9] last:border-0"
                >
                  <div className="min-w-0 truncate">
                    <span className="font-semibold text-[#1D4ED8] mr-1.5">{c.client}</span>
                    <span className="font-mono text-[#64748B] mr-1.5">{c.session_id.slice(0, 12)}</span>
                    <span className="text-[#0F172A]">{c.title}</span>
                  </div>
                  <Button
                    size="xs"
                    variant="secondary"
                    loading={busyAction === 'bind_session'}
                    onClick={() => void handleBindSession(c)}
                  >
                    {tx('绑定', 'Bind')}
                  </Button>
                </div>
              ))}
            </div>
          )}

          {/* Evidence Submission */}
          <form
            noValidate
            onSubmit={(e) => void handleSubmitEvidence(e)}
            className="rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-3 space-y-2"
          >
            <div className="flex items-center justify-between">
              <span className="text-[11.5px] font-semibold text-[#0F172A]">
                {tx('交付实跑证据 (触发 Layer 1 零 Token 预检)', 'Submit Evidence + Layer 1 Gate')}
              </span>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-4 gap-2">
              <input
                value={evCommand}
                onChange={(e) => {
                  setEvCommand(e.target.value);
                  clearError('evCommand');
                }}
                placeholder="pnpm build && cargo test"
                className={fieldClass(
                  'evCommand',
                  'sm:col-span-3 rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 font-mono text-[11px] focus:outline-none',
                )}
              />
              <input
                value={evExitCode}
                onChange={(e) => setEvExitCode(e.target.value)}
                placeholder="0"
                className="rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 font-mono text-[11px]"
              />
            </div>
            <textarea
              rows={2}
              value={evExcerpt}
              onChange={(e) => setEvExcerpt(e.target.value)}
              placeholder={tx('真实测试/构建输出摘要...', 'Command output excerpt...')}
              className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 font-mono text-[11px]"
            />
            <div className="flex flex-wrap items-center justify-between gap-2">
              <input
                value={waiveReason}
                onChange={(e) => setWaiveReason(e.target.value)}
                placeholder={tx('可选：跳过预检豁免原因', 'Optional pre-flight waiver reason')}
                className="flex-1 min-w-[180px] rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
              />
              <Button
                type="submit"
                size="xs"
                variant="primary"
                loading={busyAction === 'evidence'}
              >
                {tx('提交证据', 'Submit Evidence')}
              </Button>
            </div>
          </form>

          {/* Layer 1 Preflight Report */}
          {slice.preflight_report && (
            <div
              className={`rounded-xl border p-2.5 text-[11.5px] space-y-1 ${
                slice.preflight_report.passed
                  ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                  : 'border-[#FECACA] bg-[#FEF2F2] text-[#B91C1C]'
              }`}
            >
              <div className="flex flex-wrap items-center justify-between gap-2 font-semibold">
                <span className="inline-flex items-center gap-1">
                  {slice.preflight_report.passed ? (
                    <CheckCircle2 className="h-3.5 w-3.5" />
                  ) : (
                    <ShieldAlert className="h-3.5 w-3.5" />
                  )}
                  Layer 1 Pre-Flight: {slice.preflight_report.risk_level} ({slice.preflight_report.blocking_count} blocking /{' '}
                  {slice.preflight_report.warning_count} warn)
                </span>
                <span className="font-mono text-[10.5px]">
                  scope={slice.preflight_report.inferred_scope_kind} | files={slice.preflight_report.changed_files.length}
                </span>
              </div>
              {slice.preflight_report.checks.slice(0, 6).map((c, idx) => (
                <div key={idx} className="font-mono text-[10.5px]">
                  [{c.severity}] {c.rule} {c.file_path ? `(${c.file_path}${c.line ? `:${c.line}` : ''})` : ''} — {c.detail}
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {/* 3. Dual Read-Only Review */}
      {stageTab === 'review' && (
        <div className="space-y-2.5">
          <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
            <span className="text-[#475569] font-medium">{tx('必审队列：', 'Required:')}</span>
            {slice.required_reviews.map((rk) => {
              const latest = [...slice.reviews]
                .reverse()
                .find((r) => !r.is_shadow && r.review_kind === rk);
              const passed =
                latest?.verdict === 'approved' &&
                (!slice.evidence_commit_sha ||
                  !latest.reviewed_commit_sha ||
                  latest.reviewed_commit_sha === slice.evidence_commit_sha);
              return (
                <span
                  key={rk}
                  className={`rounded-full border px-2 py-0.5 font-medium ${
                    passed
                      ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                      : 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]'
                  }`}
                >
                  {rk}: {passed ? tx('通过', 'Approved') : tx('待审', 'Pending')}
                </span>
              );
            })}
          </div>

          <form
            noValidate
            onSubmit={(e) => void handleSubmitReview(e)}
            className="rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-3 space-y-2"
          >
            <div className="grid grid-cols-2 sm:grid-cols-5 gap-2">
              <select
                value={reviewKind}
                onChange={(e) => setReviewKind(e.target.value as 'frontend' | 'backend' | 'design')}
                className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11.5px]"
              >
                <option value="frontend">frontend</option>
                <option value="backend">backend</option>
                <option value="design">design</option>
              </select>
              <select
                value={revBackendId}
                onChange={(e) => {
                  setRevBackendId(e.target.value);
                  const b = backends.find((x) => x.id === e.target.value);
                  if (b?.cliKind) setRevClient(b.cliKind);
                  if (b?.models?.[0]) setRevModel(b.models[0]);
                }}
                className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
              >
                <option value="">{tx('自动/手工', 'Auto/Manual')}</option>
                {backends.filter((b) => b.available).map((b) => (
                  <option key={b.id} value={b.id}>
                    {b.label}
                  </option>
                ))}
              </select>
              <input
                value={revClient}
                onChange={(e) => setRevClient(e.target.value)}
                placeholder="client"
                className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
              />
              <input
                value={revModel}
                onChange={(e) => setRevModel(e.target.value)}
                placeholder="model"
                className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px]"
              />
              <input
                value={revSessionId}
                onChange={(e) => setRevSessionId(e.target.value)}
                placeholder="reviewer_session_id"
                className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px]"
              />
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
              <label className="inline-flex items-center gap-1.5 text-[11px] text-[#475569]">
                <input
                  type="checkbox"
                  checked={runShadowAlso}
                  onChange={(e) => setRunShadowAlso(e.target.checked)}
                />
                <FlaskConical className="h-3.5 w-3.5 text-[#7C3AED]" />
                <span>{tx('并发 Shadow A/B 评测', 'Run Shadow A/B')}</span>
              </label>

              <div className="flex flex-wrap items-center gap-1.5">
                {advisorApi.isSupported() && (
                  <Button
                    type="button"
                    size="xs"
                    variant="primary"
                    loading={streamingReview}
                    leadingIcon={<Sparkles className="h-3 w-3" />}
                    onClick={() => void handleRunReadonlyStream()}
                  >
                    {tx('只读AI复核', 'Run AI Review')}
                  </Button>
                )}
                <select
                  value={revVerdict}
                  onChange={(e) => setRevVerdict(e.target.value as PipelineReviewVerdict)}
                  className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
                >
                  <option value="approved">approved</option>
                  <option value="changes_requested">changes_requested</option>
                </select>
                <Button
                  type="submit"
                  size="xs"
                  variant="secondary"
                  loading={busyAction === 'submit_review'}
                >
                  {tx('录入复核', 'Record Verdict')}
                </Button>
              </div>
            </div>

            {streamingReview && streamPreview && (
              <pre className="max-h-36 overflow-auto rounded-lg border border-[#BFDBFE] bg-white p-2 font-mono text-[11px] whitespace-pre-wrap">
                {streamPreview}
              </pre>
            )}
            {shadowPreview && (
              <pre className="max-h-28 overflow-auto rounded-lg border border-[#DDD6FE] bg-[#F5F3FF] p-2 font-mono text-[10.5px] whitespace-pre-wrap">
                [Shadow A/B] {shadowPreview}
              </pre>
            )}

            <textarea
              rows={3}
              value={revMarkdown}
              onChange={(e) => {
                setRevMarkdown(e.target.value);
                clearError('revMarkdown');
              }}
              placeholder={tx(
                '可粘贴 T3 / Antigravity / Claude / Codex 只读复核输出（支持自动解析 ```json findings）...',
                'Paste T3/CLI review output or JSON block...',
              )}
              className={fieldClass(
                'revMarkdown',
                'w-full rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1.5 font-mono text-[11px] focus:outline-none',
              )}
            />
          </form>

          {/* Review history & Rework */}
          {slice.reviews.map((rev) => (
            <div
              key={rev.id}
              className="rounded-xl border border-[#E2E8F0] bg-white p-2.5 text-[11.5px] space-y-1"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-semibold text-[#0F172A]">{rev.review_kind}</span>
                  <span className="font-mono text-[#64748B]">
                    {rev.reviewer_client}/{rev.reviewer_model}
                  </span>
                  {rev.is_shadow && (
                    <span className="rounded bg-[#F5F3FF] px-1.5 py-0.5 text-[10px] text-[#6D28D9]">
                      Shadow
                    </span>
                  )}
                  {rev.same_family_warning && (
                    <span className="rounded bg-[#FFFBEB] px-1.5 py-0.5 text-[10px] text-[#B45309]">
                      Same-Family
                    </span>
                  )}
                </div>
                <span
                  className={`rounded-full px-2 py-0.5 text-[10.5px] font-semibold ${
                    rev.verdict === 'approved'
                      ? 'bg-[#ECFDF5] text-[#047857]'
                      : 'bg-[#FFF1F2] text-[#BE123C]'
                  }`}
                >
                  {rev.verdict}
                </span>
              </div>
              {rev.summary && <div className="text-[#334155]">{rev.summary}</div>}
            </div>
          ))}

          <div className="flex flex-wrap items-center gap-2">
            <input
              value={reworkReason}
              onChange={(e) => setReworkReason(e.target.value)}
              placeholder={tx('返工原因备注 (可选)', 'Rework reason...')}
              className="flex-1 min-w-[180px] rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 text-[11.5px]"
            />
            <Button
              size="xs"
              variant="secondary"
              loading={busyAction === 'rework'}
              leadingIcon={<RotateCcw className="h-3 w-3" />}
              onClick={() => void handleRework()}
            >
              {tx('打回返工', 'Request Rework')}
            </Button>
          </div>
        </div>
      )}

      {/* 4. Controlled Main Verify & Archive Merge */}
      {stageTab === 'merge' && (
        <div className="space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-2.5">
            <div className="text-[11.5px] text-[#334155]">
              {dryRunResult
                ? `${dryRunResult.slice_branch} -> ${dryRunResult.base_branch}: ${dryRunResult.summary}`
                : tx('合入前可执行免切换 git merge-tree 冲突预演。', 'Run conflict dry-run before merging.')}
            </div>
            <Button
              size="xs"
              variant="secondary"
              loading={busyAction === 'dry_run'}
              onClick={() => void handleDryRun()}
            >
              {tx('冲突预演', 'Merge Dry-Run')}
            </Button>
          </div>

          <form
            noValidate
            onSubmit={(e) => void handleMainVerify(e)}
            className="rounded-xl border border-[#E2E8F0] bg-white p-3 space-y-2"
          >
            <div className="text-[11.5px] font-semibold text-[#0F172A]">
              {tx('主控全量验收 + 运行环境实测', 'Main Verify & Runtime Smoke')}
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-4 gap-2">
              <input
                value={mvCommand}
                onChange={(e) => {
                  setMvCommand(e.target.value);
                  clearError('mvCommand');
                }}
                className={fieldClass(
                  'mvCommand',
                  'sm:col-span-3 rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 font-mono text-[11px] focus:outline-none',
                )}
              />
              <input
                value={mvExitCode}
                onChange={(e) => setMvExitCode(e.target.value)}
                className="rounded-lg border border-[#D8E1EB] px-2.5 py-1 font-mono text-[11px]"
              />
            </div>
            <textarea
              rows={2}
              value={mvExcerpt}
              onChange={(e) => setMvExcerpt(e.target.value)}
              placeholder={tx('主干重跑全量测试真实输出...', 'Main verification output excerpt...')}
              className="w-full rounded-lg border border-[#D8E1EB] px-2.5 py-1 font-mono text-[11px]"
            />
            <div className="flex flex-wrap items-center justify-between gap-2">
              <label className="inline-flex items-center gap-1.5 text-[11.5px] text-[#334155]">
                <input
                  type="checkbox"
                  checked={uiVerified}
                  onChange={(e) => setUiVerified(e.target.checked)}
                />
                <span>{tx('已在桌面/真机界面实测通过', 'Confirmed runtime UI smoke test')}</span>
              </label>
              <Button
                type="submit"
                size="xs"
                variant="secondary"
                loading={busyAction === 'main_verify'}
                leadingIcon={<ShieldCheck className="h-3 w-3 text-[#059669]" />}
              >
                {tx('保存验收', 'Save Verify')}
              </Button>
            </div>
          </form>

          {slice.status !== 'merged_archived' ? (
            <div className="rounded-xl border border-[#BFDBFE] bg-[#EFF6FF] p-3 flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <input
                  value={customArchiveTag}
                  onChange={(e) => setCustomArchiveTag(e.target.value)}
                  placeholder={tx('归档标签 (留空自动生成)', 'Archive tag (auto)')}
                  className="rounded-lg border border-[#93C5FD] bg-white px-2.5 py-1 font-mono text-[11px] w-48"
                />
                <label className="inline-flex items-center gap-1 text-[11px] text-[#1E3A8A]">
                  <input
                    type="checkbox"
                    checked={cleanupWorktree}
                    onChange={(e) => setCleanupWorktree(e.target.checked)}
                  />
                  <span>{tx('合入后清理 Worktree', 'Cleanup worktree')}</span>
                </label>
              </div>
              <Button
                size="xs"
                variant="primary"
                loading={busyAction === 'merge_archive'}
                leadingIcon={<GitMerge className="h-3 w-3" />}
                onClick={() => void handleMergeArchive()}
              >
                {tx('确认合入并归档', 'Merge & Archive')}
              </Button>
            </div>
          ) : (
            <div className="rounded-xl border border-[#A7F3D0] bg-[#ECFDF5] p-3 flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-[11.5px] text-[#047857]">
                <Archive className="h-4 w-4 shrink-0" />
                <span className="font-mono">
                  {slice.archive_ref} ({slice.merge_commit_sha?.slice(0, 10)})
                </span>
              </div>
              <Button
                size="xs"
                variant="danger"
                loading={busyAction === 'revert'}
                leadingIcon={<FileCode2 className="h-3 w-3" />}
                onClick={() => void handleRevertMerged()}
              >
                {tx('安全回滚', 'Revert Merge')}
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
