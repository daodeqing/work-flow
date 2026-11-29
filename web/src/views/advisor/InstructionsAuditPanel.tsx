import { useState, type FormEvent } from 'react';
import { createTwoFilesPatch } from 'diff';
import { Camera, CheckCircle2, Copy, ShieldAlert } from 'lucide-react';
import { intelligenceApi } from '../../api/intelligence';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  ConfigSnapshotDiffDto,
  ConfigSnapshotDto,
  InstructionAuditOverviewDto,
} from '../../types/api';

interface InstructionsAuditPanelProps {
  audit: InstructionAuditOverviewDto | null;
  snapshots: ConfigSnapshotDto[];
  loading: boolean;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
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

  const handleCreateSnapshot = async (e: FormEvent) => {
    e.preventDefault();
    const clean = snapLabel.trim() || `snap-${new Date().toISOString().slice(0, 10)}`;
    setCreatingSnap(true);
    try {
      await intelligenceApi.createSnapshot(clean, 'Read-only UI snapshot');
      setSnapLabel('');
      onRefresh();
      onNotice(tx('只读配置快照已保存', 'Read-only config snapshot saved'));
    } finally {
      setCreatingSnap(false);
    }
  };

  const handleViewDiff = async (id: string) => {
    const res = await intelligenceApi.diffSnapshot(id);
    setSelectedDiff(res);
  };

  if (loading && !audit) {
    return (
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 text-[13px] text-[#64748B]">
        {tx('正在执行 4 端规则只读审计…', 'Auditing instruction files read-only...')}
      </div>
    );
  }

  if (!audit) return null;

  return (
    <div className="space-y-4">
      <div className="rounded-xl border border-[#BFDBFE] bg-[#EFF6FF] px-3.5 py-2 text-[12px] text-[#1D4ED8] flex items-center justify-between gap-2">
        <span>
          {tx(
            '严格只读承诺：Work Flow 不会自动改写任何本地 GEMINI.md / AGENTS.md / CLAUDE.md / T3 文件。',
            'Strictly read-only: Work Flow never auto-modifies client instruction files.',
          )}
        </span>
        <span className="shrink-0 font-semibold tabular-nums">
          {tx('同步分', 'Parity')}: {audit.overall_score}/100
        </span>
      </div>

      {/* 4 Client Instruction Cards */}
      <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
        {audit.clients.map((c) => (
          <section key={c.client} className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <ClientSourceBadge source={c.client} />
                <span className="text-[13px] font-semibold text-[#0F172A]">{c.label}</span>
              </div>
              <span className="text-[12px] font-semibold tabular-nums text-[#2563EB]">
                {c.score}/100
              </span>
            </div>
            <div className="text-[11px] font-mono text-[#64748B] truncate">{c.file_path}</div>
            <div className="flex flex-wrap gap-3 text-[12px] text-[#475569] tabular-nums">
              <span>{c.byte_count} bytes</span>
              <span>~{c.estimated_tokens} tok</span>
              <span>{c.line_count} {tx('行', 'lines')}</span>
              <span>{c.rule_item_count} {tx('条规则', 'rules')}</span>
            </div>
            {c.cap_bytes && c.cap_usage_pct !== null && (
              <div className="space-y-1">
                <div className="flex justify-between text-[11px] text-[#64748B]">
                  <span>Antigravity 24KB Cap</span>
                  <span className={c.cap_usage_pct >= 85 ? 'text-[#BE123C] font-semibold' : ''}>
                    {c.cap_usage_pct}%
                  </span>
                </div>
                <div className="h-1.5 overflow-hidden rounded-full bg-[#E2E8F0]">
                  <div
                    className={`h-full rounded-full ${
                      c.cap_usage_pct >= 85 ? 'bg-[#E11D48]' : 'bg-[#2563EB]'
                    }`}
                    style={{ width: `${Math.min(100, c.cap_usage_pct)}%` }}
                  />
                </div>
              </div>
            )}
            {c.warnings.length > 0 && (
              <ul className="space-y-0.5 text-[11.5px] text-[#B45309]">
                {c.warnings.map((w, i) => (
                  <li key={i} className="flex items-start gap-1">
                    <ShieldAlert className="mt-0.5 h-3 w-3 shrink-0" />
                    <span>{w}</span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        ))}
      </div>

      {/* Findings & Rule Drift */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('检出问题与建议', 'Findings')} ({audit.findings.length})
          </h3>
          {audit.findings.length === 0 ? (
            <div className="flex items-center gap-1.5 text-[12px] text-[#047857]">
              <CheckCircle2 className="h-4 w-4" />
              <span>{tx('各客户端指令规范整洁。', 'No instruction issues found.')}</span>
            </div>
          ) : (
            <div className="space-y-2">
              {audit.findings.map((f, idx) => (
                <div
                  key={idx}
                  className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 text-[12px] space-y-0.5"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-semibold text-[#0F172A]">{f.title}</span>
                    <span
                      className={`rounded px-1.5 py-0.5 text-[10.5px] font-semibold uppercase ${
                        f.severity === 'error'
                          ? 'bg-[#FFF1F2] text-[#BE123C]'
                          : 'bg-[#FFFBEB] text-[#B45309]'
                      }`}
                    >
                      {f.category}
                    </span>
                  </div>
                  <div className="text-[#475569]">{f.detail}</div>
                </div>
              ))}
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('跨端规则漂移 & MCP 一致性', 'Rule Drift & MCP Parity')}
          </h3>
          {audit.drift_rows.length > 0 && (
            <div className="space-y-1.5">
              {audit.drift_rows.slice(0, 6).map((d, idx) => (
                <div
                  key={idx}
                  className="flex items-center justify-between gap-2 rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-1.5 text-[11.5px]"
                >
                  <span className="truncate text-[#0F172A]">{d.rule_excerpt}</span>
                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      size="xs"
                      variant="ghost"
                      onClick={() =>
                        void navigator.clipboard
                          ?.writeText(d.rule_excerpt)
                          .then(() => onNotice(tx('已复制规则建议稿', 'Copied rule draft')))
                      }
                    >
                      <Copy className="h-3 w-3" />
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          )}

          {audit.mcp_parity.length > 0 && (
            <div className="pt-2 space-y-1">
              <div className="text-[11.5px] font-semibold text-[#475569]">MCP Parity</div>
              {audit.mcp_parity.map((m) => (
                <div key={m.server_name} className="flex items-center justify-between text-[11.5px] text-[#334155]">
                  <span className="font-mono font-medium">{m.server_name}</span>
                  <span>
                    +{m.present_in.join(',')} / -{m.missing_in.join(',') || '0'}
                  </span>
                </div>
              ))}
            </div>
          )}
        </section>
      </div>

      {/* Config Snapshots & Unified Diff */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('只读配置快照与 Diff 对比', 'Read-Only Snapshots & Diff')}
          </h3>
          <form onSubmit={(e) => void handleCreateSnapshot(e)} className="flex items-center gap-2">
            <input
              type="text"
              value={snapLabel}
              onChange={(e) => setSnapLabel(e.target.value)}
              placeholder={tx('快照标签…', 'Snapshot label...')}
              className="rounded-lg border border-[#D6DCE6] px-2.5 py-1 text-[12px]"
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

        <div className="flex flex-wrap gap-2">
          {snapshots.map((snap) => (
            <Button
              key={snap.id}
              size="xs"
              variant={selectedDiff?.snapshot.id === snap.id ? 'primary' : 'secondary'}
              onClick={() => void handleViewDiff(snap.id)}
            >
              {snap.label} ({snap.skills_count})
            </Button>
          ))}
        </div>

        {selectedDiff && (
          <div className="space-y-2 pt-2">
            {selectedDiff.items.map((item) => {
              const patch = item.changed
                ? createTwoFilesPatch(
                    `${item.file_name} (snapshot)`,
                    `${item.file_name} (current)`,
                    item.snapshot_content,
                    item.current_content,
                  )
                : '';
              return (
                <div key={`${item.client}-${item.file_name}`} className="rounded-xl border border-[#E3E8F0] p-3 space-y-1.5">
                  <div className="flex items-center justify-between text-[12px] font-semibold">
                    <span>{item.client} · {item.file_name}</span>
                    <span className={item.changed ? 'text-[#B45309]' : 'text-[#047857]'}>
                      {item.changed ? tx('有变更', 'Changed') : tx('无差异', 'Unchanged')}
                    </span>
                  </div>
                  {item.changed && (
                    <pre className="max-h-48 overflow-auto rounded-lg bg-[#0F172A] p-2.5 text-[11px] text-[#E2E8F0]">
                      {patch}
                    </pre>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </section>
    </div>
  );
}
