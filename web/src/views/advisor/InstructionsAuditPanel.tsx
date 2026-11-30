import { useMemo, useState, type FormEvent } from 'react';
import { createTwoFilesPatch } from 'diff';
import {
  AlertTriangle,
  Camera,
  CheckCircle2,
  ClipboardCheck,
  Copy,
  FileDiff,
  Filter,
  GitCompareArrows,
  Info,
  Minus,
  RefreshCw,
  Server,
  ShieldAlert,
  ShieldCheck,
  XCircle,
} from 'lucide-react';
import { intelligenceApi } from '../../api/intelligence';
import { pipelineApi } from '../../api/pipeline';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  ClientSource,
  ConfigSnapshotDiffDto,
  ConfigSnapshotDiffItemDto,
  ConfigSnapshotDto,
  InstructionAuditOverviewDto,
  PipelineGuardrailClient,
  PrimaryClient,
} from '../../types/api';

export interface InstructionsAuditPanelProps {
  audit: InstructionAuditOverviewDto | null;
  snapshots: ConfigSnapshotDto[];
  loading: boolean;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

const PRIMARY_CLIENTS: PrimaryClient[] = ['antigravity', 'codex', 'claude', 't3'];

const CLIENT_COLUMN_LABELS: Record<PrimaryClient, string> = {
  antigravity: 'Antigravity',
  codex: 'Codex',
  claude: 'Claude',
  t3: 'T3',
};

function formatBytes(bytes: number): string {
  const safe = Number.isFinite(bytes) && bytes >= 0 ? bytes : 0;
  if (safe < 1024) return `${safe} B`;
  return `${(safe / 1024).toFixed(1)} KB`;
}

function formatShortTime(iso: string | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 16).replace('T', ' ');
  return `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

function scoreToneClass(score: number): string {
  if (score >= 85) return 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]';
  if (score >= 65) return 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]';
  return 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]';
}

function buildAlignmentDraftMarkdown(audit: InstructionAuditOverviewDto): string {
  const clientPathMap = new Map<ClientSource, string>();
  for (const c of audit.clients) {
    clientPathMap.set(c.client, c.file_path);
  }

  const lines: string[] = [
    '# 4-Client Instruction Alignment Draft (Read-Only Checklist)',
    '',
    `- Generated: ${audit.generated_at || new Date().toISOString()}`,
    `- Parity Score: ${audit.overall_score}/100`,
    '- Policy: Strictly read-only review draft — apply manually to local rule files.',
    '',
  ];

  let totalItems = 0;
  for (const target of PRIMARY_CLIENTS) {
    const missingRules = audit.drift_rows.filter((row) => row.missing_in.includes(target));
    if (missingRules.length === 0) continue;
    totalItems += missingRules.length;
    const path = clientPathMap.get(target);
    const heading = path
      ? `## ${CLIENT_COLUMN_LABELS[target]} (\`${path}\`)`
      : `## ${CLIENT_COLUMN_LABELS[target]}`;
    lines.push(heading, '');
    for (const row of missingRules) {
      const presentLabels = row.present_in.map(
        (c) => CLIENT_COLUMN_LABELS[c as PrimaryClient] ?? c,
      );
      const sourceHint =
        presentLabels.length > 0 ? ` *(present in: ${presentLabels.join(', ')})*` : '';
      lines.push(`- [ ] ${row.rule_excerpt}${sourceHint}`);
    }
    lines.push('');
  }

  const mcpDrifts = audit.mcp_parity.filter((m) => m.missing_in.length > 0);
  if (mcpDrifts.length > 0) {
    lines.push('## MCP Parity Gaps', '');
    for (const m of mcpDrifts) {
      const missingLabels = m.missing_in.map(
        (c) => CLIENT_COLUMN_LABELS[c as PrimaryClient] ?? c,
      );
      lines.push(`- [ ] \`${m.server_name}\` missing in: ${missingLabels.join(', ')}`);
    }
    lines.push('');
  }

  if (totalItems === 0 && mcpDrifts.length === 0) {
    lines.push('All 4 clients are aligned — 0 rule drifts and 0 MCP parity gaps detected.');
  }

  return lines.join('\n').trim();
}

function buildPatchForItem(item: ConfigSnapshotDiffItemDto): string {
  if (!item.changed) return '';
  return createTwoFilesPatch(
    `${item.file_name} (snapshot)`,
    `${item.file_name} (current)`,
    item.snapshot_content ?? '',
    item.current_content ?? '',
  );
}

function countDiffDelta(patch: string): { added: number; removed: number } {
  let added = 0;
  let removed = 0;
  for (const line of patch.split('\n')) {
    if (line.startsWith('+') && !line.startsWith('+++')) added += 1;
    else if (line.startsWith('-') && !line.startsWith('---')) removed += 1;
  }
  return { added, removed };
}

function ColorizedUnifiedDiff({ patch }: { patch: string }) {
  const lines = useMemo(() => patch.split('\n'), [patch]);

  return (
    <div className="max-h-72 overflow-auto rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] font-mono text-[11px] leading-[1.55]">
      <div className="min-w-max">
        {lines.map((line, idx) => {
          const isHunk = line.startsWith('@@');
          const isHeader =
            line.startsWith('===') ||
            line.startsWith('Index:') ||
            line.startsWith('---') ||
            line.startsWith('+++');
          const isAdded = !isHeader && line.startsWith('+');
          const isRemoved = !isHeader && line.startsWith('-');

          const rowCls = isHunk
            ? 'bg-[#E0F2FE] text-[#0369A1] font-semibold'
            : isAdded
              ? 'bg-[#ECFDF5] text-[#047857]'
              : isRemoved
                ? 'bg-[#FFF1F2] text-[#BE123C]'
                : isHeader
                  ? 'bg-[#F1F5F9] text-[#64748B]'
                  : 'text-[#334155]';

          return (
            <div key={idx} className={`flex items-start px-2.5 py-0.5 whitespace-pre ${rowCls}`}>
              <span className="mr-3 inline-block w-7 shrink-0 select-none text-right text-[10px] opacity-60 tabular-nums">
                {idx + 1}
              </span>
              <span className="flex-1">{line || ' '}</span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

export function InstructionsAuditPanel({
  audit,
  snapshots,
  loading,
  onRefresh,
  onNotice,
}: InstructionsAuditPanelProps) {
  const { tx } = useI18n();
  const [snapLabel, setSnapLabel] = useState('');
  const [creatingSnap, setCreatingSnap] = useState(false);
  const [selectedDiff, setSelectedDiff] = useState<ConfigSnapshotDiffDto | null>(null);
  const [loadingDiffId, setLoadingDiffId] = useState<string | null>(null);
  const [changedOnly, setChangedOnly] = useState(false);
  const [showAllDrift, setShowAllDrift] = useState(false);

  const copyText = async (text: string, noticeMsg: string) => {
    try {
      await navigator.clipboard?.writeText(text);
      onNotice(noticeMsg);
    } catch {
      onNotice(tx('剪贴板写入失败', 'Clipboard copy failed'));
    }
  };

  const handleCreateSnapshot = async (e: FormEvent) => {
    e.preventDefault();
    const clean = snapLabel.trim() || `snap-${new Date().toISOString().slice(0, 10)}`;
    setCreatingSnap(true);
    try {
      await intelligenceApi.createSnapshot(clean, 'Read-only UI snapshot');
      setSnapLabel('');
      onRefresh();
      onNotice(tx('只读配置快照已保存', 'Read-only config snapshot saved'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('创建快照失败', 'Snapshot creation failed'));
    } finally {
      setCreatingSnap(false);
    }
  };

  const handleViewDiff = async (id: string) => {
    setLoadingDiffId(id);
    try {
      const res = await intelligenceApi.diffSnapshot(id);
      setSelectedDiff(res);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('加载快照对比失败', 'Failed to load diff'));
    } finally {
      setLoadingDiffId(null);
    }
  };

  const computedDiffs = useMemo(() => {
    if (!selectedDiff) return [];
    return selectedDiff.items.map((item) => {
      const patch = buildPatchForItem(item);
      const delta = item.changed ? countDiffDelta(patch) : { added: 0, removed: 0 };
      return { item, patch, delta };
    });
  }, [selectedDiff]);

  const visibleDiffs = useMemo(
    () => (changedOnly ? computedDiffs.filter((d) => d.item.changed) : computedDiffs),
    [changedOnly, computedDiffs],
  );

  const changedCount = useMemo(
    () => computedDiffs.filter((d) => d.item.changed).length,
    [computedDiffs],
  );

  if (loading && !audit) {
    return (
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 text-[13px] text-[#64748B]">
        {tx('正在执行 4 端规则只读审计…', 'Auditing instruction files read-only...')}
      </div>
    );
  }

  if (!audit) return null;

  const overallScore = Number.isFinite(audit.overall_score) ? Math.round(audit.overall_score) : 0;
  const visibleDriftRows = showAllDrift ? audit.drift_rows : audit.drift_rows.slice(0, 10);
  const alignedMcpCount = audit.mcp_parity.filter((m) => m.missing_in.length === 0).length;

  const handleCopyAllDiff = () => {
    const combined = computedDiffs
      .filter((d) => d.item.changed && d.patch)
      .map((d) => `# ${d.item.client} · ${d.item.file_name}\n${d.patch}`)
      .join('\n\n');
    if (!combined) {
      onNotice(tx('当前快照无变更可复制', 'No changed diff to copy'));
      return;
    }
    void copyText(combined, tx('已复制全部 Unified Diff', 'Copied unified diff'));
  };

  return (
    <div className="space-y-4">
      {/* Read-Only Pledge & Summary Hero */}
      <section className="surface-card rounded-2xl border border-[#BFDBFE] bg-[#F8FAFF] p-3.5 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <ShieldCheck className="h-4 w-4 shrink-0 text-[#2563EB]" />
            <span className="text-[12.5px] font-medium text-[#1D4ED8]">
              {tx(
                '严格只读承诺：绝不自动改写本地 GEMINI.md / AGENTS.md / CLAUDE.md / T3 文件。',
                'Strictly read-only: never auto-modifies GEMINI.md / AGENTS.md / CLAUDE.md / T3 files.',
              )}
            </span>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <span
              className={`rounded-full border px-2.5 py-0.5 text-[11.5px] font-semibold tabular-nums ${scoreToneClass(overallScore)}`}
            >
              {tx('同步分', 'Parity')} {overallScore}/100
            </span>
            <Button
              size="xs"
              variant="secondary"
              leadingIcon={<RefreshCw className="h-3 w-3" />}
              disabled={loading}
              onClick={onRefresh}
            >
              {tx('刷新', 'Refresh')}
            </Button>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2 text-[11.5px] text-[#475569] tabular-nums">
          <span className="rounded-lg border border-[#DBEAFE] bg-white px-2 py-0.5">
            {tx('已检测客户端', 'Clients')}:{' '}
            <strong className="text-[#0F172A]">
              {audit.clients.filter((c) => c.exists).length}/{audit.clients.length}
            </strong>
          </span>
          <span className="rounded-lg border border-[#DBEAFE] bg-white px-2 py-0.5">
            {tx('规则漂移', 'Rule Drift')}:{' '}
            <strong className={audit.drift_rows.length > 0 ? 'text-[#B45309]' : 'text-[#047857]'}>
              {audit.drift_rows.length}
            </strong>
          </span>
          <span className="rounded-lg border border-[#DBEAFE] bg-white px-2 py-0.5">
            {tx('MCP 一致', 'MCP Aligned')}:{' '}
            <strong className="text-[#0F172A]">
              {alignedMcpCount}/{audit.mcp_parity.length}
            </strong>
          </span>
          <span className="rounded-lg border border-[#DBEAFE] bg-white px-2 py-0.5">
            {tx('检出告警', 'Findings')}:{' '}
            <strong className="text-[#0F172A]">{audit.findings.length}</strong>
          </span>
        </div>
      </section>

      {/* 4 Client Instruction Health Cards */}
      <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
        {audit.clients.map((c) => {
          const clientScore = Number.isFinite(c.score) ? Math.round(c.score) : 0;
          const capPct =
            c.cap_usage_pct !== null && Number.isFinite(c.cap_usage_pct)
              ? Math.round(c.cap_usage_pct)
              : null;
          return (
            <section
              key={c.client}
              className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5 min-w-0"
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 min-w-0">
                  <ClientSourceBadge source={c.client} compact />
                  <span className="text-[13px] font-semibold text-[#0F172A] truncate">
                    {c.label}
                  </span>
                  {!c.exists && (
                    <span className="rounded-full border border-[#FDE68A] bg-[#FFFBEB] px-1.5 py-0.5 text-[10.5px] font-medium text-[#B45309]">
                      {tx('未发现', 'Missing')}
                    </span>
                  )}
                </div>
                <span
                  className={`shrink-0 rounded-full border px-2 py-0.5 text-[11.5px] font-semibold tabular-nums ${scoreToneClass(clientScore)}`}
                >
                  {clientScore}/100
                </span>
              </div>

              <div className="flex items-center justify-between gap-2 rounded-lg bg-[#FAFBFD] border border-[#EEF2F7] px-2.5 py-1">
                <span className="text-[11px] font-mono text-[#64748B] truncate" title={c.file_path}>
                  {c.file_path || '—'}
                </span>
                {c.file_path && (
                  <button
                    type="button"
                    title={tx('复制路径', 'Copy path')}
                    onClick={() =>
                      void copyText(c.file_path, tx('已复制文件路径', 'Copied file path'))
                    }
                    className="shrink-0 text-[#64748B] hover:text-[#2563EB]"
                  >
                    <Copy className="h-3 w-3" />
                  </button>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11.5px] text-[#475569] tabular-nums">
                <span>{formatBytes(c.byte_count)}</span>
                <span>~{c.estimated_tokens ?? 0} tok</span>
                <span>
                  {c.line_count ?? 0} {tx('行', 'lines')}
                </span>
                <span>
                  {c.rule_item_count ?? 0} {tx('条规则', 'rules')}
                </span>
                {c.updated_at && (
                  <span className="text-[#94A3B8]">{formatShortTime(c.updated_at)}</span>
                )}
              </div>

              {c.cap_bytes && capPct !== null && (
                <div className="space-y-1">
                  <div className="flex justify-between text-[11px] text-[#64748B] tabular-nums">
                    <span>Antigravity 24KB Cap</span>
                    <span
                      className={
                        capPct >= 85
                          ? 'text-[#BE123C] font-semibold'
                          : capPct >= 70
                            ? 'text-[#B45309] font-semibold'
                            : 'text-[#047857]'
                      }
                    >
                      {capPct}%
                    </span>
                  </div>
                  <div className="h-1.5 overflow-hidden rounded-full bg-[#E2E8F0]">
                    <div
                      className={`h-full rounded-full ${
                        capPct >= 85
                          ? 'bg-[#E11D48]'
                          : capPct >= 70
                            ? 'bg-[#D97706]'
                            : 'bg-[#2563EB]'
                      }`}
                      style={{ width: `${Math.min(100, Math.max(0, capPct))}%` }}
                    />
                  </div>
                </div>
              )}

              {c.warnings.length > 0 && (
                <ul className="space-y-1 text-[11.5px] text-[#B45309]">
                  {c.warnings.map((w, i) => (
                    <li key={i} className="flex items-start gap-1.5">
                      <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                      <span>{w}</span>
                    </li>
                  ))}
                </ul>
              )}
            </section>
          );
        })}
      </div>

      {/* Visual 4-Client Rule Drift Matrix */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <GitCompareArrows className="h-4 w-4 shrink-0 text-[#2563EB]" />
            <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('4 端规则漂移矩阵', '4-Client Rule Drift Matrix')}
            </h3>
            <span className="rounded-full bg-[#F1F5F9] px-2 py-0.5 text-[11px] font-semibold text-[#475569] tabular-nums">
              {audit.drift_rows.length}
            </span>
          </div>
          <div className="flex items-center gap-1.5">
            {audit.drift_rows.length > 10 && (
              <Button
                size="xs"
                variant="ghost"
                onClick={() => setShowAllDrift((v) => !v)}
              >
                {showAllDrift ? tx('收起', 'Collapse') : tx('展开全部', 'Show All')}
              </Button>
            )}
            <Button
              size="xs"
              variant="primary"
              leadingIcon={<ClipboardCheck className="h-3.5 w-3.5" />}
              onClick={() =>
                void copyText(
                  buildAlignmentDraftMarkdown(audit),
                  tx('已复制只读对齐清单草稿', 'Copied read-only alignment draft'),
                )
              }
            >
              {tx('复制对齐草稿', 'Copy Alignment Draft')}
            </Button>
          </div>
        </div>

        {audit.drift_rows.length === 0 ? (
          <div className="flex items-center gap-2 rounded-xl border border-[#A7F3D0] bg-[#ECFDF5] px-3 py-2.5 text-[12px] text-[#047857]">
            <CheckCircle2 className="h-4 w-4 shrink-0" />
            <span>
              {tx('四端核心指令规则保持一致，暂未检测到漂移项。', 'No cross-client rule drift detected.')}
            </span>
          </div>
        ) : (
          <div className="overflow-x-auto rounded-xl border border-[#E3E8F0]">
            <table className="w-full border-collapse text-left text-[12px]">
              <thead>
                <tr className="border-b border-[#E3E8F0] bg-[#F8FAFC] text-[11px] font-semibold text-[#64748B]">
                  <th className="min-w-[220px] px-3 py-2">{tx('规则摘录', 'Rule Excerpt')}</th>
                  {PRIMARY_CLIENTS.map((client) => (
                    <th key={client} className="w-[82px] px-2 py-2 text-center whitespace-nowrap">
                      {CLIENT_COLUMN_LABELS[client]}
                    </th>
                  ))}
                  <th className="w-[46px] px-2 py-2 text-right">{tx('操作', 'Act')}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#EEF2F7] bg-white">
                {visibleDriftRows.map((row, idx) => (
                  <tr key={idx} className="hover:bg-[#FAFBFD]">
                    <td className="px-3 py-2 text-[#0F172A]">
                      <div className="line-clamp-2 leading-snug" title={row.rule_excerpt}>
                        {row.rule_excerpt}
                      </div>
                    </td>
                    {PRIMARY_CLIENTS.map((client) => {
                      const present = row.present_in.includes(client);
                      const missing = row.missing_in.includes(client);
                      return (
                        <td key={client} className="px-2 py-2 text-center">
                          {present ? (
                            <span
                              title={tx('已覆盖', 'Present')}
                              aria-label={`${CLIENT_COLUMN_LABELS[client]} present`}
                              className="inline-flex h-6 w-6 items-center justify-center rounded-full bg-[#ECFDF5] text-[#059669]"
                            >
                              <CheckCircle2 className="h-3.5 w-3.5" />
                            </span>
                          ) : missing ? (
                            <span
                              title={tx('缺失', 'Missing')}
                              aria-label={`${CLIENT_COLUMN_LABELS[client]} missing`}
                              className="inline-flex h-6 w-6 items-center justify-center rounded-full bg-[#FFF1F2] text-[#E11D48]"
                            >
                              <XCircle className="h-3.5 w-3.5" />
                            </span>
                          ) : (
                            <span
                              title="N/A"
                              className="inline-flex h-6 w-6 items-center justify-center rounded-full bg-[#F1F5F9] text-[#94A3B8]"
                            >
                              <Minus className="h-3 w-3" />
                            </span>
                          )}
                        </td>
                      );
                    })}
                    <td className="px-2 py-2 text-right">
                      <Button
                        size="xs"
                        variant="ghost"
                        title={tx('复制单条规则', 'Copy rule')}
                        onClick={() =>
                          void copyText(
                            row.rule_excerpt,
                            tx('已复制规则摘录', 'Copied rule excerpt'),
                          )
                        }
                      >
                        <Copy className="h-3 w-3" />
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* 4-Client MCP Parity Matrix & Findings */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-w-0">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Server className="h-4 w-4 text-[#0891B2]" />
              <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
                {tx('4 端 MCP 一致性矩阵', '4-Client MCP Parity Matrix')}
              </h3>
            </div>
            <span className="rounded-full bg-[#F1F5F9] px-2 py-0.5 text-[11px] font-semibold text-[#475569] tabular-nums">
              {alignedMcpCount}/{audit.mcp_parity.length} {tx('对齐', 'aligned')}
            </span>
          </div>

          {audit.mcp_parity.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[#CBD5E1] p-4 text-[12px] text-[#64748B]">
              {tx('暂未在 4 端配置中发现 MCP 服务声明。', 'No MCP servers detected across clients.')}
            </div>
          ) : (
            <div className="overflow-x-auto rounded-xl border border-[#E3E8F0]">
              <table className="w-full border-collapse text-left text-[12px]">
                <thead>
                  <tr className="border-b border-[#E3E8F0] bg-[#F8FAFC] text-[11px] font-semibold text-[#64748B]">
                    <th className="min-w-[120px] px-3 py-2">MCP Server</th>
                    {PRIMARY_CLIENTS.map((client) => (
                      <th key={client} className="w-[68px] px-1.5 py-2 text-center whitespace-nowrap">
                        {CLIENT_COLUMN_LABELS[client]}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody className="divide-y divide-[#EEF2F7] bg-white">
                  {audit.mcp_parity.map((m) => {
                    const hasGap = m.missing_in.length > 0;
                    return (
                      <tr
                        key={m.server_name}
                        className={hasGap ? 'bg-[#FFFDF7] hover:bg-[#FFFBEB]' : 'hover:bg-[#FAFBFD]'}
                      >
                        <td className="px-3 py-2 font-mono text-[11.5px] font-medium text-[#0F172A]">
                          <span className="block truncate max-w-[180px]" title={m.server_name}>
                            {m.server_name}
                          </span>
                        </td>
                        {PRIMARY_CLIENTS.map((client) => {
                          const installed = m.present_in.includes(client);
                          const missing = m.missing_in.includes(client) || !installed;
                          return (
                            <td key={client} className="px-1.5 py-2 text-center">
                              {installed ? (
                                <span
                                  title={tx('已安装', 'Installed')}
                                  aria-label={`${m.server_name} installed on ${CLIENT_COLUMN_LABELS[client]}`}
                                  className="inline-flex h-6 w-6 items-center justify-center rounded-full bg-[#ECFDF5] text-[#059669]"
                                >
                                  <CheckCircle2 className="h-3.5 w-3.5" />
                                </span>
                              ) : missing ? (
                                <span
                                  title={tx('缺失', 'Missing')}
                                  aria-label={`${m.server_name} missing on ${CLIENT_COLUMN_LABELS[client]}`}
                                  className="inline-flex h-6 w-6 items-center justify-center rounded-full bg-[#FFF1F2] text-[#E11D48]"
                                >
                                  <XCircle className="h-3.5 w-3.5" />
                                </span>
                              ) : null}
                            </td>
                          );
                        })}
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-w-0">
          <div className="flex items-center justify-between gap-2">
            <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('检出问题与建议', 'Findings')} ({audit.findings.length})
            </h3>
          </div>
          {audit.findings.length === 0 ? (
            <div className="flex items-center gap-2 rounded-xl border border-[#A7F3D0] bg-[#ECFDF5] px-3 py-2.5 text-[12px] text-[#047857]">
              <CheckCircle2 className="h-4 w-4 shrink-0" />
              <span>{tx('各客户端指令规范整洁，无告警。', 'No instruction issues found.')}</span>
            </div>
          ) : (
            <div className="max-h-72 overflow-y-auto space-y-2 pr-1">
              {audit.findings.map((f, idx) => {
                const isErr = f.severity === 'error';
                const isWarn = f.severity === 'warn';
                return (
                  <div
                    key={idx}
                    className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 text-[12px] space-y-1"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-1.5">
                      <div className="flex items-center gap-1.5 min-w-0">
                        {isErr ? (
                          <XCircle className="h-3.5 w-3.5 shrink-0 text-[#E11D48]" />
                        ) : isWarn ? (
                          <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-[#D97706]" />
                        ) : (
                          <Info className="h-3.5 w-3.5 shrink-0 text-[#2563EB]" />
                        )}
                        <span className="font-semibold text-[#0F172A] truncate">{f.title}</span>
                      </div>
                      <div className="flex items-center gap-1 shrink-0">
                        {f.client && <ClientSourceBadge source={f.client} compact />}
                        <span
                          className={`rounded px-1.5 py-0.5 text-[10.5px] font-semibold uppercase ${
                            isErr
                              ? 'bg-[#FFF1F2] text-[#BE123C]'
                              : isWarn
                                ? 'bg-[#FFFBEB] text-[#B45309]'
                                : 'bg-[#EFF6FF] text-[#1D4ED8]'
                          }`}
                        >
                          {f.category}
                        </span>
                      </div>
                    </div>
                    <div className="text-[11.5px] text-[#475569] leading-relaxed">{f.detail}</div>
                  </div>
                );
              })}
            </div>
          )}
        </section>
      </div>

      {/* Config Snapshots & Colorized Unified Diff Viewer */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <FileDiff className="h-4 w-4 text-[#2563EB]" />
            <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('只读配置快照与 Diff 对比', 'Read-Only Snapshots & Unified Diff')}
            </h3>
          </div>
          <form onSubmit={(e) => void handleCreateSnapshot(e)} className="flex flex-wrap items-center gap-2">
            <input
              type="text"
              value={snapLabel}
              onChange={(e) => setSnapLabel(e.target.value)}
              placeholder={tx('快照标签…', 'Snapshot label...')}
              className="w-40 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px] focus:border-[#2563EB] focus:outline-none"
            />
            <Button
              type="submit"
              size="xs"
              variant="primary"
              loading={creatingSnap}
              leadingIcon={<Camera className="h-3.5 w-3.5" />}
            >
              {tx('保存快照', 'Snapshot')}
            </Button>
          </form>
        </div>

        {snapshots.length === 0 ? (
          <div className="rounded-xl border border-dashed border-[#CBD5E1] p-3.5 text-[12px] text-[#64748B]">
            {tx('尚未保存只读快照，点击「保存快照」留存基线以便后续对比。', 'No snapshots yet. Save a baseline snapshot to diff later.')}
          </div>
        ) : (
          <div className="flex flex-wrap gap-1.5">
            {snapshots.map((snap) => {
              const shortLabel =
                snap.label.length > 22 ? `${snap.label.slice(0, 22)}…` : snap.label;
              return (
                <Button
                  key={snap.id}
                  size="xs"
                  loading={loadingDiffId === snap.id}
                  variant={selectedDiff?.snapshot.id === snap.id ? 'primary' : 'secondary'}
                  title={`${snap.label} · ${formatShortTime(snap.created_at)}`}
                  onClick={() => void handleViewDiff(snap.id)}
                >
                  {shortLabel} ({snap.skills_count})
                </Button>
              );
            })}
          </div>
        )}

        {selectedDiff && (
          <div className="space-y-3 border-t border-[#EEF2F7] pt-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2 text-[12px] text-[#475569]">
                <span className="font-semibold text-[#0F172A]">{selectedDiff.snapshot.label}</span>
                <span className="text-[11px] text-[#64748B] tabular-nums">
                  {formatShortTime(selectedDiff.snapshot.created_at)}
                </span>
                <span className="rounded-full bg-[#F1F5F9] px-2 py-0.5 text-[11px] font-medium tabular-nums text-[#334155]">
                  {changedCount}/{selectedDiff.items.length} {tx('有变更', 'changed')}
                </span>
              </div>
              <div className="flex items-center gap-1.5">
                <Button
                  size="xs"
                  variant={changedOnly ? 'primary' : 'secondary'}
                  leadingIcon={<Filter className="h-3 w-3" />}
                  onClick={() => setChangedOnly((v) => !v)}
                >
                  {tx('仅看变更', 'Changed Only')}
                </Button>
                <Button
                  size="xs"
                  variant="subtle"
                  leadingIcon={<Copy className="h-3 w-3" />}
                  disabled={changedCount === 0}
                  onClick={handleCopyAllDiff}
                >
                  {tx('复制 Diff', 'Copy Diff')}
                </Button>
              </div>
            </div>

            {visibleDiffs.length === 0 ? (
              <div className="flex items-center gap-2 rounded-xl border border-[#A7F3D0] bg-[#ECFDF5] px-3 py-2.5 text-[12px] text-[#047857]">
                <CheckCircle2 className="h-4 w-4 shrink-0" />
                <span>
                  {tx('该快照与当前本地配置完全一致（0 项变更）。', 'No differences against this snapshot.')}
                </span>
              </div>
            ) : (
              <div className="space-y-2.5">
                {visibleDiffs.map(({ item, patch, delta }) => (
                  <div
                    key={`${item.client}-${item.file_name}`}
                    className="rounded-xl border border-[#E3E8F0] bg-white p-3 space-y-2"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2 min-w-0">
                        <ClientSourceBadge source={item.client} compact />
                        <span className="font-mono text-[12px] font-semibold text-[#0F172A] truncate">
                          {item.file_name}
                        </span>
                      </div>
                      <div className="flex items-center gap-2 shrink-0">
                        {item.changed ? (
                          <>
                            <span className="font-mono text-[11px] tabular-nums">
                              <span className="text-[#059669]">+{delta.added}</span>
                              {' / '}
                              <span className="text-[#E11D48]">-{delta.removed}</span>
                            </span>
                            <span className="rounded-full border border-[#FDE68A] bg-[#FFFBEB] px-2 py-0.5 text-[10.5px] font-semibold text-[#B45309]">
                              {tx('有变更', 'Changed')}
                            </span>
                            <Button
                              size="xs"
                              variant="ghost"
                              leadingIcon={<Copy className="h-3 w-3" />}
                              onClick={() =>
                                void copyText(
                                  patch,
                                  tx(`已复制 ${item.file_name} Diff`, `Copied ${item.file_name} diff`),
                                )
                              }
                            >
                              {tx('复制 Diff', 'Copy Diff')}
                            </Button>
                          </>
                        ) : (
                          <span className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2 py-0.5 text-[10.5px] font-semibold text-[#047857]">
                            {tx('无差异', 'Unchanged')}
                          </span>
                        )}
                      </div>
                    </div>
                    {item.changed && patch && <ColorizedUnifiedDiff patch={patch} />}
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>

      {/* Multi-Client Read-Only Pipeline Guardrail Templates */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-0.5 min-w-0">
          <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#0F172A]">
            <ShieldCheck className="h-4 w-4 text-[#059669]" />
            <span>{tx('多客户端只读流水线护栏', 'Multi-Client Pipeline Guardrails')}</span>
          </div>
          <p className="text-[11.5px] text-[#64748B]">
            {tx(
              '一键复制各客户端全局只读/交接约束规则到剪贴板，供 Antigravity、Codex、Claude 与 T3 协同生效。',
              'Copy client-specific pipeline guardrail rules for Antigravity, Codex, Claude, and T3.',
            )}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          {PRIMARY_CLIENTS.map((client) => (
            <Button
              key={client}
              size="xs"
              variant="secondary"
              leadingIcon={<Copy className="h-3 w-3" />}
              onClick={() =>
                void (async () => {
                  try {
                    const tpl = await pipelineApi.getGuardrailTemplate(
                      client as PipelineGuardrailClient,
                    );
                    await copyText(
                      tpl.markdown,
                      tx(
                        `已复制 ${CLIENT_COLUMN_LABELS[client]} 只读护栏 (${tpl.file_name})`,
                        `Copied ${CLIENT_COLUMN_LABELS[client]} guardrail (${tpl.file_name})`,
                      ),
                    );
                  } catch (err) {
                    onNotice(err instanceof Error ? err.message : String(err));
                  }
                })()
              }
            >
              {CLIENT_COLUMN_LABELS[client]}
            </Button>
          ))}
        </div>
      </section>
    </div>
  );
}
