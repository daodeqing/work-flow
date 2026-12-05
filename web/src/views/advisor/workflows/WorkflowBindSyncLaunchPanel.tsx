import { useEffect, useMemo, useState } from 'react';
import { CheckCircle2, Eye, RefreshCw, RotateCcw, ShieldAlert } from '../../../assets/work-flow-action-icons';
import { toast } from 'sonner';
import { workflowsApi } from '../../../api/workflows';
import { Button } from '../../../components/ui/Button';
import { useI18n } from '../../../i18n';
import type {
  SyncWorkflowResponse,
  WorkflowDiscoveredClientDto,
  WorkflowVerifyResponse,
} from '../../../types/api';
import { formatClientDisplayName, type ClientOption } from './workflowHelpers';

interface WorkflowBindSyncLaunchPanelProps {
  workflowId: string | null;
  workflowSlashCommand: string;
  plannerClientId: string;
  syncedClients: string[];
  clientOptions: ClientOption[];
  discoveredClients: WorkflowDiscoveredClientDto[];
  onWorkflowSynced: (syncedClients: string[]) => void;
  onNotice: (msg: string) => void;
}

export function WorkflowBindSyncLaunchPanel({
  workflowId,
  workflowSlashCommand,
  plannerClientId,
  syncedClients,
  clientOptions,
  discoveredClients,
  onWorkflowSynced,
  onNotice,
}: WorkflowBindSyncLaunchPanelProps) {
  const { tx } = useI18n();

  const effectiveClientId = (plannerClientId || 'codex').trim();
  const targetClientOption = useMemo(
    () =>
      clientOptions.find(
        (c) => c.id.trim().toLowerCase() === effectiveClientId.toLowerCase(),
      ) ?? null,
    [clientOptions, effectiveClientId],
  );
  const discoveredTarget = useMemo(
    () =>
      discoveredClients.find(
        (d) => d.clientId.trim().toLowerCase() === effectiveClientId.toLowerCase(),
      ) ?? null,
    [discoveredClients, effectiveClientId],
  );

  const [syncing, setSyncing] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const [verifying, setVerifying] = useState(false);
  const [rollingBack, setRollingBack] = useState(false);
  const [syncResult, setSyncResult] = useState<SyncWorkflowResponse | null>(null);
  const [verifyResult, setVerifyResult] = useState<WorkflowVerifyResponse | null>(null);

  useEffect(() => {
    setSyncResult(null);
    setVerifyResult(null);
  }, [workflowId, effectiveClientId]);

  const handleRunSync = async (dryRun: boolean) => {
    if (!workflowId) {
      toast.error(tx('请先保存工作流后再同步到客户端', 'Save workflow before syncing'));
      return;
    }
    if (dryRun) setPreviewing(true);
    else setSyncing(true);
    try {
      const res = await workflowsApi.sync(workflowId, {
        client_ids: [effectiveClientId],
        dry_run: dryRun,
        register_mcp: true,
      });
      setSyncResult(res);
      if (!dryRun) {
        onWorkflowSynced(res.synced_clients);
        onNotice(
          tx(
            `已安全同步 ${res.applied_files.length} 个客户端文件`,
            `Synced ${res.applied_files.length} file(s)`,
          ),
        );
      } else {
        onNotice(tx('已生成同步预览', 'Sync preview ready'));
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('同步失败', 'Sync failed'));
    } finally {
      setPreviewing(false);
      setSyncing(false);
    }
  };

  const handleVerifyWorkflow = async () => {
    if (!workflowId) {
      toast.error(tx('请先保存工作流后再校验可用性', 'Save workflow before verifying'));
      return;
    }
    setVerifying(true);
    try {
      const res = await workflowsApi.verify(workflowId);
      setVerifyResult(res);
      if (res.ok) {
        toast.success(
          tx(
            `工作流已就绪（${formatClientDisplayName(res.client_id, clientOptions)}）`,
            `Workflow verified for ${res.client_id}`,
          ),
        );
      } else {
        toast.warning(
          tx('部分校验项未通过，请查看下方明细', 'Some verification checks need attention'),
        );
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('校验失败', 'Verify failed'));
    } finally {
      setVerifying(false);
    }
  };

  const handleRollbackSync = async () => {
    setRollingBack(true);
    try {
      const res = await workflowsApi.rollbackSync(syncResult?.backup_id || undefined);
      setSyncResult(null);
      if (workflowId) {
        const refreshed = await workflowsApi.get(workflowId).catch(() => null);
        if (refreshed) {
          onWorkflowSynced(refreshed.synced_clients);
        }
      }
      onNotice(
        tx(
          `已回滚恢复 ${res.restored_files.length} 个配置文件`,
          `Restored ${res.restored_files.length} file(s)`,
        ),
      );
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('回滚失败', 'Rollback failed'));
    } finally {
      setRollingBack(false);
    }
  };

  const formatSyncStatusLabel = (status: string): string => {
    switch (status) {
      case 'applied':
        return tx('已同步', 'Applied');
      case 'preview':
      case 'dry_run':
        return tx('预览', 'Preview');
      case 'unchanged':
        return tx('无变化', 'Unchanged');
      case 'size_exceeded':
        return tx('超限', 'Limit');
      case 'skipped':
        return tx('跳过', 'Skipped');
      default:
        return status;
    }
  };

  const formatMcpStatusLabel = (mcpStatus?: string | null): string | null => {
    if (!mcpStatus) return null;
    switch (mcpStatus) {
      case 'preview':
        return tx('MCP 预览', 'MCP Preview');
      case 'applied':
      case 'updated':
        return tx('MCP 已配', 'MCP Ready');
      case 'unchanged':
        return tx('MCP 无变', 'MCP Same');
      case 'not_configured':
        return tx('无 MCP', 'No MCP');
      case 'skipped':
        return tx('MCP 跳过', 'MCP Skip');
      default:
        return `MCP: ${mcpStatus}`;
    }
  };

  const allSyncedSlashCommands = useMemo(() => {
    if (!syncResult) return [];
    const seen = new Set<string>();
    const out: string[] = [];
    for (const cr of syncResult.clients) {
      for (const cmd of cr.slash_commands ?? []) {
        const clean = cmd.trim();
        if (clean && !seen.has(clean)) {
          seen.add(clean);
          out.push(clean);
        }
      }
    }
    return out;
  }, [syncResult]);

  return (
    <section
      data-testid="workflow-sync-panel"
      className="surface-card rounded-2xl border border-[#E3E8F0] p-3 space-y-2.5 min-w-0"
    >
      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <h3 className="text-[13px] font-semibold text-[#0F172A]">
          {tx('同步到客户端', 'Sync to Clients')}
        </h3>
        {syncedClients.length > 0 && (
          <span className="rounded-full bg-[#ECFDF5] border border-[#A7F3D0] px-2 py-0.2 text-[10.5px] font-medium text-[#047857] tabular-nums">
            {tx(`已同步 ${syncedClients.length}`, `${syncedClients.length} synced`)}
          </span>
        )}
      </div>

      <div className="text-[11px] leading-snug text-[#64748B] break-words">
        {tx('同步后在客户端直接输入 ', 'After sync, type ')}
        <code className="rounded bg-[#F1F5F9] px-1 py-0.2 font-mono text-[10.5px] font-semibold text-[#0F172A]">
          /workflow
        </code>
        {tx(' 或 ', ' or ')}
        <code className="rounded bg-[#F1F5F9] px-1 py-0.2 font-mono text-[10.5px] font-semibold text-[#1D4ED8] break-all">
          {workflowSlashCommand}
        </code>
        {tx(' 即可调用', ' in your client')}
      </div>

      <div
        data-testid="workflow-sync-locked-client"
        className="rounded-xl border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-2 space-y-1 min-w-0"
      >
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 min-w-0">
            <span
              className={`h-2 w-2 shrink-0 rounded-full ${
                targetClientOption?.installed || discoveredTarget?.installed
                  ? 'bg-[#10B981]'
                  : 'bg-[#F59E0B]'
              }`}
            />
            <span className="truncate text-[12px] font-semibold text-[#0F172A]">
              {formatClientDisplayName(effectiveClientId, clientOptions)}
            </span>
          </div>
          <span className="shrink-0 rounded border border-[#BFDBFE] bg-white px-1.5 py-0.2 text-[10px] font-medium text-[#1D4ED8]">
            {tx('仅同步主控客户端', 'Planner Client Only')}
          </span>
        </div>
        {(discoveredTarget?.runtimeSources?.length ?? 0) > 0 && (
          <div className="text-[10.5px] text-[#475569] truncate" title={discoveredTarget?.runtimeSources?.join(', ')}>
            {tx('模型来源：', 'Sources: ')}
            {discoveredTarget?.runtimeSources?.join(' · ')}
          </div>
        )}
        {(discoveredTarget?.configPath || targetClientOption?.configPath) && (
          <div className="truncate font-mono text-[10px] text-[#64748B]">
            {discoveredTarget?.configPath || targetClientOption?.configPath}
          </div>
        )}
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        <Button
          size="xs"
          variant="primary"
          data-testid="workflow-sync-btn"
          loading={syncing}
          disabled={!workflowId}
          leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
          onClick={() => void handleRunSync(false)}
        >
          {tx(
            `同步到 ${formatClientDisplayName(effectiveClientId, clientOptions)}`,
            `Sync ${formatClientDisplayName(effectiveClientId, clientOptions)}`,
          )}
        </Button>
        <Button
          size="xs"
          variant="secondary"
          data-testid="workflow-sync-preview-btn"
          loading={previewing}
          disabled={!workflowId}
          leadingIcon={<Eye className="h-3.5 w-3.5" />}
          onClick={() => void handleRunSync(true)}
        >
          {tx('预览变更', 'Preview')}
        </Button>
        <Button
          size="xs"
          variant="secondary"
          data-testid="workflow-verify-btn"
          loading={verifying}
          disabled={!workflowId}
          leadingIcon={<CheckCircle2 className="h-3.5 w-3.5" />}
          onClick={() => void handleVerifyWorkflow()}
        >
          {tx('校验真实可用', 'Verify')}
        </Button>
        {syncResult?.backup_id && !syncResult.dry_run && (
          <Button
            size="xs"
            variant="ghost"
            data-testid="workflow-sync-rollback-btn"
            loading={rollingBack}
            leadingIcon={<RotateCcw className="h-3.5 w-3.5" />}
            onClick={() => void handleRollbackSync()}
          >
            {tx('撤销同步', 'Rollback')}
          </Button>
        )}
      </div>

      {verifyResult && (
        <div
          data-testid="workflow-verify-result"
          className="rounded-xl border border-[#CBD5E1] bg-[#FAFBFD] p-2.5 space-y-1.5 text-[11px] min-w-0"
        >
          <div className="flex items-center justify-between gap-2 font-semibold text-[#0F172A]">
            <span className="inline-flex items-center gap-1">
              {verifyResult.ok ? (
                <CheckCircle2 className="h-3.5 w-3.5 text-[#059669] shrink-0" />
              ) : (
                <ShieldAlert className="h-3.5 w-3.5 text-[#D97706] shrink-0" />
              )}
              <span>
                {verifyResult.ok
                  ? tx('真实可执行校验通过', 'Runtime verification passed')
                  : tx('存在未通过检查项', 'Verification checks incomplete')}
              </span>
            </span>
          </div>
          <div className="space-y-1">
            {verifyResult.checks.map((chk) => (
              <div
                key={chk.key}
                className="rounded-lg border border-[#E2E8F0] bg-white px-2 py-1 space-y-0.5"
              >
                <div className="flex items-center justify-between gap-1.5">
                  <span className="font-medium text-[#0F172A] truncate">{chk.label}</span>
                  <span
                    className={`rounded px-1.5 py-0.2 text-[10px] font-medium shrink-0 ${
                      chk.ok
                        ? 'bg-[#ECFDF5] text-[#047857]'
                        : 'bg-[#FFFBEB] text-[#92400E]'
                    }`}
                  >
                    {chk.ok ? tx('通过', 'OK') : tx('待完善', 'Warn')}
                  </span>
                </div>
                {chk.detail && (
                  <div className="font-mono text-[10px] text-[#64748B] break-all">
                    {chk.detail}
                  </div>
                )}
              </div>
            ))}
          </div>
        </div>
      )}

      {syncResult && (
        <div
          data-testid="workflow-sync-result"
          className="rounded-xl border border-[#CBD5E1] bg-[#FAFBFD] p-2.5 space-y-2 text-[11px] max-h-[220px] overflow-y-auto min-w-0"
        >
          <div className="flex flex-wrap items-center justify-between gap-1 font-semibold text-[#0F172A]">
            <span className="inline-flex items-center gap-1">
              <CheckCircle2 className="h-3.5 w-3.5 text-[#059669] shrink-0" />
              <span>
                {syncResult.dry_run
                  ? tx('变更预览完成', 'Preview complete')
                  : tx(
                      `已同步 ${syncResult.applied_files.length} 个文件`,
                      `Applied ${syncResult.applied_files.length} file(s)`,
                    )}
              </span>
            </span>
            {syncResult.backup_id && (
              <span
                className="font-mono text-[10px] text-[#64748B] truncate max-w-[120px]"
                title={syncResult.backup_id}
              >
                {syncResult.backup_id}
              </span>
            )}
          </div>

          {allSyncedSlashCommands.length > 0 && (
            <div className="flex flex-wrap items-center gap-1">
              {allSyncedSlashCommands.map((cmd) => (
                <span
                  key={cmd}
                  className="rounded border border-[#BFDBFE] bg-[#EFF6FF] px-1.5 py-0.2 font-mono text-[10px] font-medium text-[#1D4ED8] max-w-full truncate"
                  title={cmd}
                >
                  {cmd}
                </span>
              ))}
            </div>
          )}

          <div className="space-y-1">
            {syncResult.clients.map((cr) => {
              const statusLabel = formatSyncStatusLabel(cr.status);
              const mcpLabel = formatMcpStatusLabel(cr.mcp_status);
              return (
                <div
                  key={cr.client_id}
                  className="rounded-lg border border-[#E2E8F0] bg-white px-2 py-1.5 space-y-0.5 min-w-0"
                >
                  <div className="flex flex-wrap items-center justify-between gap-1">
                    <span className="font-semibold text-[#0F172A] truncate">
                      {formatClientDisplayName(cr.client_id, clientOptions)}
                    </span>
                    <div className="flex items-center gap-1 shrink-0">
                      <span
                        className={`rounded px-1.5 py-0.2 text-[10px] font-medium ${
                          cr.exceeds_limit
                            ? 'bg-[#FEF2F2] text-[#BE123C]'
                            : 'bg-[#ECFDF5] text-[#047857]'
                        }`}
                      >
                        {statusLabel}
                      </span>
                      {mcpLabel && (
                        <span className="rounded bg-[#EFF6FF] px-1.5 py-0.2 text-[10px] text-[#1D4ED8]">
                          {mcpLabel}
                        </span>
                      )}
                    </div>
                  </div>
                  {cr.rule_target_paths.map((tp) => (
                    <div
                      key={tp}
                      className="truncate font-mono text-[10px] text-[#64748B]"
                      title={tp}
                    >
                      {tp}
                    </div>
                  ))}
                  {(cr.native_agent_paths ?? []).map((np) => (
                    <div
                      key={np}
                      className="truncate font-mono text-[10px] text-[#1D4ED8]"
                      title={np}
                    >
                      {tx('原生代理: ', 'Agent: ')}
                      {np}
                    </div>
                  ))}
                  {cr.exceeds_limit && (
                    <div className="flex items-center gap-1 text-[10px] text-[#BE123C]">
                      <ShieldAlert className="h-3 w-3 shrink-0" />
                      <span>
                        {tx('超过 24KB 体积上限，请精简规则。', 'Exceeds 24KB ceiling.')}
                      </span>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}
    </section>
  );
}
