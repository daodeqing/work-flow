import { useMemo, useState, type FormEvent } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  FlaskConical,
  PlusCircle,
  SearchCheck,
  ShieldAlert,
  Sparkles,
  XCircle,
} from 'lucide-react';
import { toast } from 'sonner';
import { advisorApi } from '../../api/advisor';
import { pipelineApi } from '../../api/pipeline';
import { Button } from '../../components/ui/Button';
import { useFieldShake } from '../../hooks/useFieldShake';
import { useI18n } from '../../i18n';
import type {
  AdvisorBackendDto,
  PipelineAuditKind,
  PipelineFindingStatus,
  PipelineReviewDto,
  PipelineRoleProfileDto,
  PipelineRunDetailDto,
} from '../../types/api';

interface PipelineTriageBoardProps {
  detail: PipelineRunDetailDto;
  roles: PipelineRoleProfileDto[];
  backends: AdvisorBackendDto[];
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

const AUDIT_KINDS: { id: PipelineAuditKind; zh: string; en: string }[] = [
  { id: 'global_hygiene', zh: '全局冗余清理', en: 'Global Hygiene' },
  { id: 'a11y_audit', zh: '无障碍体检', en: 'Accessibility' },
  { id: 'scalability_audit', zh: '多场景扩展性', en: 'Scalability' },
];

export function extractReviewJsonPayload(raw: string): {
  summary?: string;
  findings?: Array<{
    severity?: string;
    category?: string;
    file?: string | null;
    line?: number | null;
    line_end?: number | null;
    summary?: string;
    detail?: string | null;
    evidence_snippet?: string | null;
    suggestion?: string | null;
  }>;
  verdict?: string;
} | null {
  const fenceMatch = raw.match(/```(?:json)?\s*([\s\S]*?)```/i);
  const candidate = (fenceMatch ? fenceMatch[1] : raw).trim();
  const start = candidate.indexOf('{');
  const end = candidate.lastIndexOf('}');
  if (start < 0 || end <= start) return null;
  try {
    return JSON.parse(candidate.slice(start, end + 1));
  } catch {
    return null;
  }
}

export function PipelineTriageBoard({
  detail,
  roles,
  backends,
  onRefresh,
  onNotice,
}: PipelineTriageBoardProps) {
  const { tx } = useI18n();
  const auditorRole = roles.find((r) => r.role_key === 'auditor_hygiene');

  const [auditKind, setAuditKind] = useState<PipelineAuditKind>('global_hygiene');
  const [auditClient, setAuditClient] = useState(auditorRole?.preferred_client || 'codex');
  const [auditModel, setAuditModel] = useState(auditorRole?.model_id || 'default');
  const [auditSessionId, setAuditSessionId] = useState('');
  const [rawReport, setRawReport] = useState('');
  const [streamingText, setStreamingText] = useState('');
  const [streaming, setStreaming] = useState(false);
  const [submittingAudit, setSubmittingAudit] = useState(false);

  const [verifierSessionId, setVerifierSessionId] = useState('');
  const [findingEdits, setFindingEdits] = useState<
    Record<string, { status: PipelineFindingStatus; note: string }>
  >({});
  const [selectedForCleanup, setSelectedForCleanup] = useState<Record<string, boolean>>({});
  const [savingTriageId, setSavingTriageId] = useState<string | null>(null);
  const [spawningId, setSpawningId] = useState<string | null>(null);

  const { fieldClass, triggerError, clearError } = useFieldShake<'rawReport'>();

  const resolvedAuditorBackend = useMemo(() => {
    return (
      backends.find(
        (b) => b.available && b.cliKind?.toLowerCase() === auditClient.toLowerCase(),
      ) ?? backends.find((b) => b.available && b.mode === 'cli')
    );
  }, [backends, auditClient]);

  const handleStreamAudit = async () => {
    if (!detail.run.project_local_path) {
      onNotice(tx('请先为项目配置本地仓库路径。', 'Project local path is required.'));
      return;
    }
    if (!resolvedAuditorBackend) {
      onNotice(tx('未检测到可用的只读 CLI 审计后端，可在下方手动粘贴结果。', 'No CLI auditor detected; paste output below.'));
      return;
    }
    setStreaming(true);
    setStreamingText('');
    let acc = '';
    try {
      const { dispose } = await advisorApi.runReadonlyReview(
        {
          backendId: resolvedAuditorBackend.id,
          modelId: auditModel || resolvedAuditorBackend.models[0] || 'default',
          reasoningEffort: auditorRole?.reasoning_effort || 'max',
          worktreePath: detail.run.project_local_path,
          baseBranch: detail.run.base_branch,
          reviewKind: auditKind,
          contractMarkdown: `Periodic Run Audit (${auditKind}) for ${detail.run.title}. Read-only scan for dead code, duplicated helpers, obsolete tests/docs, and accessibility/scalability risks.`,
          customGuardrails: auditorRole?.system_guardrails,
        },
        (ev) => {
          if (ev.kind === 'delta') {
            acc += ev.text;
            setStreamingText(acc);
          } else if (ev.kind === 'done') {
            setStreaming(false);
            setRawReport(acc);
            clearError('rawReport');
            dispose();
          } else if (ev.kind === 'error') {
            setStreaming(false);
            toast.error(ev.text);
            dispose();
          }
        },
      );
    } catch (err) {
      setStreaming(false);
      toast.error(err instanceof Error ? err.message : String(err));
    }
  };

  const handleSubmitAudit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!rawReport.trim()) {
      const msg = tx('请先运行只读审计或粘贴审计报告内容', 'Run audit or paste report first');
      triggerError('rawReport', msg);
      toast.error(msg);
      return;
    }
    setSubmittingAudit(true);
    try {
      const parsed = extractReviewJsonPayload(rawReport);
      const findings = (parsed?.findings ?? [])
        .filter((f) => f && (f.summary || f.detail))
        .map((f) => ({
          severity: f.severity || 'medium',
          category: f.category || 'redundancy',
          file: f.file ?? null,
          line: f.line ?? null,
          line_end: f.line_end ?? null,
          summary: (f.summary || f.detail || 'Audit finding').slice(0, 180),
          detail: f.detail ?? null,
          evidence_snippet: f.evidence_snippet ?? null,
          suggestion: f.suggestion ?? null,
        }));
      await pipelineApi.submitRunAudit(detail.run.id, {
        review_kind: auditKind,
        reviewer_client: auditClient,
        reviewer_model: auditModel || 'manual',
        reviewer_reasoning: auditorRole?.reasoning_effort || 'max',
        reviewer_session_id: auditSessionId.trim() || undefined,
        summary: parsed?.summary || `Submitted ${auditKind} (${findings.length} findings)`,
        findings,
        raw_report_markdown: rawReport,
      });
      setRawReport('');
      clearError('rawReport');
      setStreamingText('');
      onNotice(tx('周期性只读体检已记录，请逐条核实去伪存真。', 'Periodic audit saved for triage.'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmittingAudit(false);
    }
  };

  const handleSaveTriage = async (rev: PipelineReviewDto) => {
    const updates = rev.findings.map((f) => {
      const edit = findingEdits[f.id];
      return {
        finding_id: f.id,
        status: edit?.status ?? f.status,
        triage_note: (edit?.note ?? f.triage_note ?? '').trim() || undefined,
        verified_by_session_id: verifierSessionId.trim() || undefined,
      };
    });
    setSavingTriageId(rev.id);
    try {
      await pipelineApi.triageAudit(rev.id, { updates });
      onNotice(tx('核实结果已写入台账并更新模型准确率统计。', 'Triage saved and precision updated.'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingTriageId(null);
    }
  };

  const handleSpawnCleanup = async (rev: PipelineReviewDto) => {
    const pickedIds = rev.findings
      .filter((f) => {
        const effStatus = findingEdits[f.id]?.status ?? f.status;
        return (
          selectedForCleanup[f.id] ??
          (effStatus === 'verified_true' && !f.spawned_slice_id)
        );
      })
      .map((f) => f.id);
    if (pickedIds.length === 0) {
      toast.error(tx('请先勾选至少一条「已核实为真」的发现。', 'Select verified_true findings first.'));
      return;
    }
    setSpawningId(rev.id);
    try {
      await pipelineApi.spawnCleanup(rev.id, {
        finding_ids: pickedIds,
        title: `Hygiene Cleanup (${rev.review_kind})`,
      });
      onNotice(tx('已创建清理修复切片并重置审计周期计数。', 'Spawned hygiene cleanup slice.'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    } finally {
      setSpawningId(null);
    }
  };

  return (
    <div className="space-y-3 min-w-0">
      {/* Audit launcher card */}
      <form
        noValidate
        onSubmit={(e) => void handleSubmitAudit(e)}
        className="surface-card rounded-2xl border border-[#E3E8F0] p-3.5 space-y-2.5"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <SearchCheck className="h-4 w-4 text-[#2563EB]" />
            <h3 className="text-[13px] font-semibold text-[#0F172A]">
              {tx('周期只读体检与核实', 'Periodic Read-Only Audit & Verifier Triage')}
            </h3>
            {detail.run.audit_due && (
              <span className="inline-flex items-center gap-1 rounded-full border border-[#FDE68A] bg-[#FFFBEB] px-2 py-0.5 text-[10.5px] font-semibold text-[#B45309]">
                <AlertTriangle className="h-3 w-3" />
                {tx(
                  `已达审计阈值 (${detail.run.completed_slices_since_audit}/${detail.run.audit_cadence})`,
                  `Audit Due (${detail.run.completed_slices_since_audit}/${detail.run.audit_cadence})`,
                )}
              </span>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {advisorApi.isSupported() && (
              <Button
                type="button"
                size="xs"
                variant="primary"
                loading={streaming}
                leadingIcon={<Sparkles className="h-3 w-3" />}
                onClick={() => void handleStreamAudit()}
              >
                {tx('发起只读审计', 'Run Read-Only Audit')}
              </Button>
            )}
            <Button
              type="submit"
              size="xs"
              variant="secondary"
              loading={submittingAudit}
              leadingIcon={<CheckCircle2 className="h-3 w-3 text-[#059669]" />}
            >
              {tx('入库待核实', 'Record Audit')}
            </Button>
          </div>
        </div>

        <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
          <select
            value={auditKind}
            onChange={(e) => setAuditKind(e.target.value as PipelineAuditKind)}
            className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11.5px]"
          >
            {AUDIT_KINDS.map((k) => (
              <option key={k.id} value={k.id}>
                {tx(k.zh, k.en)}
              </option>
            ))}
          </select>
          <input
            value={auditClient}
            onChange={(e) => setAuditClient(e.target.value)}
            placeholder="auditor client"
            className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11.5px]"
          />
          <input
            value={auditModel}
            onChange={(e) => setAuditModel(e.target.value)}
            placeholder="auditor model"
            className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px]"
          />
          <input
            value={auditSessionId}
            onChange={(e) => setAuditSessionId(e.target.value)}
            placeholder="session id (optional)"
            className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px]"
          />
        </div>

        {streaming && streamingText && (
          <pre className="max-h-40 overflow-auto rounded-xl border border-[#DBEAFE] bg-[#F8FAFC] p-2.5 text-[11px] font-mono whitespace-pre-wrap text-[#1E293B]">
            {streamingText}
          </pre>
        )}

        <textarea
          rows={3}
          value={rawReport}
          onChange={(e) => {
            setRawReport(e.target.value);
            clearError('rawReport');
          }}
          placeholder={tx(
            '粘贴只读审计员返回的报告或 JSON 代码块（含 findings: [{severity, category, file, line, summary, suggestion}]）...',
            'Paste read-only audit markdown or JSON block...',
          )}
          className={fieldClass(
            'rawReport',
            'w-full rounded-xl border border-[#D8E1EB] bg-white px-2.5 py-1.5 font-mono text-[11px] text-[#0F172A] focus:outline-none',
          )}
        />
      </form>

      {/* Verifier Triage Cards */}
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3.5 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-[#0F172A]">
            <FlaskConical className="h-4 w-4 text-[#7C3AED]" />
            <span>{tx('@verifier_triage 去伪存真核实台', 'Verifier Triage Board')}</span>
          </div>
          <input
            value={verifierSessionId}
            onChange={(e) => setVerifierSessionId(e.target.value)}
            placeholder={tx('核实员只读会话 ID (可选)', 'Verifier session id (optional)')}
            className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px] w-56"
          />
        </div>

        {detail.run_audits.length === 0 ? (
          <p className="text-[12px] text-[#64748B]">
            {tx('当前流水线尚未录入周期体检报告。', 'No periodic audits recorded yet.')}
          </p>
        ) : (
          <div className="space-y-3">
            {detail.run_audits.map((rev) => (
              <div
                key={rev.id}
                className="rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-3 space-y-2"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-1.5 text-[11.5px]">
                    <span className="rounded bg-[#EFF6FF] border border-[#BFDBFE] px-1.5 py-0.5 font-semibold text-[#1D4ED8]">
                      {rev.review_kind}
                    </span>
                    <span className="font-mono text-[#334155]">
                      {rev.reviewer_client} / {rev.reviewer_model}
                    </span>
                    <span className="text-[#64748B]">
                      ({rev.findings.length} {tx('项', 'items')})
                    </span>
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Button
                      size="xs"
                      variant="secondary"
                      loading={savingTriageId === rev.id}
                      onClick={() => void handleSaveTriage(rev)}
                    >
                      {tx('保存核实', 'Save Triage')}
                    </Button>
                    <Button
                      size="xs"
                      variant="primary"
                      loading={spawningId === rev.id}
                      leadingIcon={<PlusCircle className="h-3 w-3" />}
                      onClick={() => void handleSpawnCleanup(rev)}
                    >
                      {tx('派发清理切片', 'Spawn Cleanup')}
                    </Button>
                  </div>
                </div>

                {rev.findings.length > 0 && (
                  <div className="space-y-1.5">
                    {rev.findings.map((f) => {
                      const curEdit = findingEdits[f.id] ?? {
                        status: f.status,
                        note: f.triage_note ?? '',
                      };
                      const checked =
                        selectedForCleanup[f.id] ??
                        (curEdit.status === 'verified_true' && !f.spawned_slice_id);

                      return (
                        <div
                          key={f.id}
                          className="rounded-lg border border-[#E2E8F0] bg-white p-2.5 space-y-1.5"
                        >
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={(e) =>
                                  setSelectedForCleanup((prev) => ({
                                    ...prev,
                                    [f.id]: e.target.checked,
                                  }))
                                }
                                title={tx('纳入清理切片', 'Include in cleanup slice')}
                              />
                              <span className="rounded bg-[#FEF2F2] border border-[#FECACA] px-1.5 py-0.5 text-[10px] font-semibold text-[#B91C1C]">
                                {f.severity}
                              </span>
                              <span
                                className={`inline-flex items-center gap-0.5 rounded px-1.5 py-0.5 text-[10px] ${
                                  f.grounding_status === 'grounded'
                                    ? 'bg-[#ECFDF5] text-[#047857]'
                                    : 'bg-[#FFFBEB] text-[#B45309]'
                                }`}
                              >
                                {f.grounding_status !== 'grounded' && (
                                  <ShieldAlert className="h-2.5 w-2.5" />
                                )}
                                {f.file ? `${f.file}${f.line ? `:${f.line}` : ''}` : 'ungrounded'}
                              </span>
                              <span className="text-[12px] font-medium text-[#0F172A]">
                                {f.summary}
                              </span>
                              {f.spawned_slice_id && (
                                <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[10px] text-[#1D4ED8]">
                                  {tx('已派发清理', 'Spawned')}
                                </span>
                              )}
                            </div>

                            <div className="flex items-center gap-1 shrink-0">
                              <button
                                type="button"
                                onClick={() =>
                                  setFindingEdits((prev) => ({
                                    ...prev,
                                    [f.id]: { ...curEdit, status: 'verified_true' },
                                  }))
                                }
                                className={`rounded px-2 py-0.5 text-[10.5px] font-medium border ${
                                  curEdit.status === 'verified_true'
                                    ? 'border-[#059669] bg-[#ECFDF5] text-[#047857]'
                                    : 'border-[#E2E8F0] text-[#475569]'
                                }`}
                              >
                                <CheckCircle2 className="inline h-3 w-3 mr-0.5" />
                                {tx('实锤', 'True')}
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  setFindingEdits((prev) => ({
                                    ...prev,
                                    [f.id]: { ...curEdit, status: 'false_positive' },
                                  }))
                                }
                                className={`rounded px-2 py-0.5 text-[10.5px] font-medium border ${
                                  curEdit.status === 'false_positive'
                                    ? 'border-[#E11D48] bg-[#FFF1F2] text-[#BE123C]'
                                    : 'border-[#E2E8F0] text-[#475569]'
                                }`}
                              >
                                <XCircle className="inline h-3 w-3 mr-0.5" />
                                {tx('误报', 'False')}
                              </button>
                            </div>
                          </div>

                          <input
                            value={curEdit.note}
                            onChange={(e) =>
                              setFindingEdits((prev) => ({
                                ...prev,
                                [f.id]: { ...curEdit, note: e.target.value },
                              }))
                            }
                            placeholder={tx('核实备注...', 'Triage verification note...')}
                            className="w-full rounded border border-[#E2E8F0] px-2 py-1 text-[11px] text-[#334155]"
                          />
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
