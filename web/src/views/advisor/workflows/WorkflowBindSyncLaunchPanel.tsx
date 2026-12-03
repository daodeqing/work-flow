import { useEffect, useMemo, useState } from 'react';
import { CheckCircle2, Eye, RefreshCw, RotateCcw, ShieldAlert } from '../../../assets/work-flow-action-icons';
import { toast } from 'sonner';
import { workflowsApi } from '../../../api/workflows';
import { Button } from '../../../components/ui/Button';
import { useI18n } from '../../../i18n';
import type { SyncWorkflowResponse } from '../../../types/api';
import { formatClientDisplayName, type ClientOption } from './workflowHelpers';

interface WorkflowBindSyncLaunchPanelProps {
  workflowId: string | null;
  workflowSlashCommand: string;
  syncedClients: string[];
  clientOptions: ClientOption[];
  onWorkflowSynced: (syncedClients: string[]) => void;
  onNotice: (msg: string) => void;
}

const DEFAULT_SYNC_CLIENT_IDS = ['antigravity', 'codex', 'claude'] as const;

export function WorkflowBindSyncLaunchPanel({
  workflowId,
  workflowSlashCommand,
  syncedClients,
  clientOptions,
  onWorkflowSynced,
  onNotice,
}: WorkflowBindSyncLaunchPanelProps) {
  const { tx } = useI18n();

  const syncableClients = useMemo(
    () =>
      clientOptions.filter(
        (c) =>
          c.id === 'antigravity' ||
          c.id === 'codex' ||
          c.id === 'claude' ||
          c.id === 't3' ||
          c.ruleSyncSupported ||
          c.mcpSyncSupported,
      ),
    [clientOptions],
  );
  const syncableClientIds = useMemo(
    () => new Set(syncableClients.map((c) => c.id)),
    [syncableClients],
  );

  const [selectedSyncIds, setSelectedSyncIds] = useState<string[]>(() =>
    syncedClients.length > 0
      ? syncedClients.filter((id) => syncableClientIds.has(id))
      : DEFAULT_SYNC_CLIENT_IDS.filter((id) => syncableClientIds.has(id)),
  );
  const [syncing, setSyncing] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const [rollingBack, setRollingBack] = useState(false);
  const [syncResult, setSyncResult] = useState<SyncWorkflowResponse | null>(null);

  // Clear sync result and re-initialize sync checkboxes ONLY when switching workflowId
  useEffect(() => {
    setSyncResult(null);
    setSelectedSyncIds(
      syncedClients.length > 0
        ? syncedClients.filter((id) => syncableClientIds.has(id))
        : DEFAULT_SYNC_CLIENT_IDS.filter((id) => syncableClientIds.has(id)),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [workflowId]);

  // Reconcile selectedSyncIds if available syncable clients shrink
  useEffect(() => {
    setSelectedSyncIds((prev) => {
      const filtered = prev.filter((id) => syncableClientIds.has(id));
      return filtered.length === prev.length ? prev : filtered;
    });
  }, [syncableClientIds]);

  const handleToggleSyncClient = (clientId: string) => {
    setSelectedSyncIds((prev) =>
      prev.includes(clientId) ? prev.filter((id) => id !== clientId) : [...prev, clientId],
    );
  };

  const handleRunSync = async (dryRun: boolean) => {
    if (!workflowId) {
      toast.error(tx('请先保存工作流后再同步到客户端', 'Save workflow before syncing'));
      return;
    }
    if (selectedSyncIds.length === 0) {
      toast.error(tx('请至少勾选一个目标客户端', 'Select at least one client'));
      return;
    }
    if (dryRun) setPreviewing(true);
    else setSyncing(true);
    try {
      const res = await workflowsApi.sync(workflowId, {
        client_ids: selectedSyncIds,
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

      <div className="grid grid-cols-2 gap-1.5 min-w-0">
        {syncableClients.map((c) => {
          const checked = selectedSyncIds.includes(c.id);
          return (
            <label
              key={c.id}
              title={c.configPath || c.label}
              className={`flex cursor-pointer items-center justify-between gap-1 rounded-lg border px-2 py-1.5 text-[11.5px] select-none min-w-0 ${
                checked
                  ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
                  : 'border-[#E3E8F0] bg-[#FAFBFD] text-[#334155] hover:bg-white'
              }`}
            >
              <span className="flex items-center gap-1.5 min-w-0">
                <input
                  type="checkbox"
                  data-testid={`workflow-sync-client-${c.id}`}
                  checked={checked}
                  onChange={() => handleToggleSyncClient(c.id)}
                  className="size-4 shrink-0 accent-[var(--wf-control-blue)]"
                />
                <span className="truncate font-medium">{c.label}</span>
              </span>
              {c.installed && (
                <span
                  aria-label={tx('已检测', 'Detected')}
                  title={tx('已检测到本地客户端', 'Detected locally')}
                  className="h-1.5 w-1.5 shrink-0 rounded-full bg-[#10B981]"
                />
              )}
            </label>
          );
        })}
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
          {tx('同步到客户端', 'Sync Clients')}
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
