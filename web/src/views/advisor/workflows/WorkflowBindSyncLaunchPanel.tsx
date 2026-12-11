import { Suspense, lazy, useEffect, useMemo, useState } from 'react';
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Edit3,
  Eye,
  Plus,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
} from '../../../assets/work-flow-action-icons';
import { toast } from 'sonner';
import { workflowsApi } from '../../../api/workflows';
import { Button } from '../../../components/ui/Button';
import { useI18n } from '../../../i18n';
import type {
  CustomClientEntry,
  SyncWorkflowResponse,
  WorkflowDiscoveredClientDto,
  WorkflowVerifyResponse,
} from '../../../types/api';
import { formatClientDisplayName, type ClientOption } from './workflowHelpers';
import { formatShortPath } from '../../../utils/path';

const CustomClientPathModal = lazy(() =>
  import('./CustomClientPathModal').then((m) => ({ default: m.CustomClientPathModal })),
);
const CodexSubagentSettingsModal = lazy(() =>
  import('./CodexSubagentSettingsModal').then((m) => ({
    default: m.CodexSubagentSettingsModal,
  })),
);

interface WorkflowBindSyncLaunchPanelProps {
  workflowId: string | null;
  workflowSlashCommand: string;
  plannerClientId: string;
  syncedClients: string[];
  clientOptions: ClientOption[];
  discoveredClients: WorkflowDiscoveredClientDto[];
  customClients?: CustomClientEntry[];
  onClientsChanged?: () => void;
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
  customClients = [],
  onClientsChanged,
  onWorkflowSynced,
  onNotice,
}: WorkflowBindSyncLaunchPanelProps) {
  const { tx } = useI18n();

  const effectiveClientId = (plannerClientId || 'codex').trim();

  const syncCandidates = useMemo(() => {
    const map = new Map<
      string,
      {
        id: string;
        name: string;
        detected: boolean;
        isCustom: boolean;
        overrideBuiltinId: string | null;
        pathHint: string | null;
        runtimeSources: string[];
        syncSupported: boolean;
      }
    >();

    for (const d of discoveredClients) {
      const id = d.clientId.trim();
      if (!id) continue;
      const lower = id.toLowerCase();
      const rawPathHint =
        lower === 't3'
          ? d.skillsDir
            ? d.skillsDir.replace(/[/\\]skills$/, '/work-platform-rules.md')
            : d.configPath && !d.configPath.endsWith('settings.json')
              ? d.configPath
              : d.skillsDir || null
          : d.configPath || d.skillsDir || d.sessionsDir || null;
      map.set(lower, {
        id,
        name: d.name || id,
        detected: Boolean(d.detected || d.installed),
        isCustom: Boolean(d.isCustom || d.kind === 'custom'),
        overrideBuiltinId: d.overrideBuiltinId ?? null,
        pathHint: rawPathHint,
        runtimeSources: d.runtimeSources ?? [],
        syncSupported: Boolean(d.ruleSyncSupported || d.mcpSyncSupported || d.skillsDir),
      });
    }

    for (const c of customClients) {
      const targetId = (c.override_builtin_id || c.id).trim();
      const lower = targetId.toLowerCase();
      if (!targetId) continue;
      if (!map.has(lower)) {
        map.set(lower, {
          id: targetId,
          name: c.name || targetId,
          detected: true,
          isCustom: true,
          overrideBuiltinId: c.override_builtin_id ?? null,
          pathHint: c.rule_file_path || c.skills_dir || c.sessions_dir || c.mcp_config_path || null,
          runtimeSources: ['Custom Client'],
          syncSupported: Boolean(c.rule_file_path || c.skills_dir || c.mcp_config_path),
        });
      }
    }

    const effLower = effectiveClientId.toLowerCase();
    if (!map.has(effLower)) {
      const opt = clientOptions.find((o) => o.id.toLowerCase() === effLower);
      map.set(effLower, {
        id: effectiveClientId,
        name: opt?.label || formatClientDisplayName(effectiveClientId, clientOptions),
        detected: Boolean(opt?.installed || opt?.detected),
        isCustom: Boolean(opt?.isCustom),
        overrideBuiltinId: null,
        pathHint: opt?.configPath ?? null,
        runtimeSources: [],
        syncSupported: true,
      });
    }

    return Array.from(map.values());
  }, [clientOptions, customClients, discoveredClients, effectiveClientId]);

  const detectedOrCustomCandidates = useMemo(
    () =>
      syncCandidates.filter(
        (c) =>
          c.detected ||
          c.isCustom ||
          Boolean(c.overrideBuiltinId) ||
          c.id.toLowerCase() === effectiveClientId.toLowerCase(),
      ),
    [effectiveClientId, syncCandidates],
  );

  const undetectedCandidates = useMemo(
    () =>
      syncCandidates.filter(
        (c) =>
          !(
            c.detected ||
            c.isCustom ||
            Boolean(c.overrideBuiltinId) ||
            c.id.toLowerCase() === effectiveClientId.toLowerCase()
          ),
      ),
    [effectiveClientId, syncCandidates],
  );

  const [selectedSyncIds, setSelectedSyncIds] = useState<string[]>(() =>
    syncedClients.length > 0 ? syncedClients : [effectiveClientId],
  );
  const [showUndetected, setShowUndetected] = useState(false);
  const [clientModalOpen, setClientModalOpen] = useState(false);
  const [codexSettingsOpen, setCodexSettingsOpen] = useState(false);
  const [editingEntry, setEditingEntry] = useState<CustomClientEntry | null>(null);
  const [editingBuiltinId, setEditingBuiltinId] = useState<string | null>(null);
  const [editingBuiltinName, setEditingBuiltinName] = useState<string | null>(null);

  const [syncing, setSyncing] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const [verifying, setVerifying] = useState(false);
  const [rollingBack, setRollingBack] = useState(false);
  const [syncResult, setSyncResult] = useState<SyncWorkflowResponse | null>(null);
  const [verifyResult, setVerifyResult] = useState<WorkflowVerifyResponse | null>(null);

  useEffect(() => {
    setSyncResult(null);
    setVerifyResult(null);
    if (syncedClients.length > 0) {
      setSelectedSyncIds(syncedClients);
    } else {
      const defaults = detectedOrCustomCandidates
        .filter((c) => c.syncSupported && (c.detected || c.isCustom))
        .map((c) => c.id);
      setSelectedSyncIds(defaults.length > 0 ? defaults : [effectiveClientId]);
    }
  }, [workflowId, effectiveClientId]);

  const toggleSyncClient = (cid: string) => {
    setSelectedSyncIds((prev) =>
      prev.includes(cid) ? prev.filter((x) => x !== cid) : [...prev, cid],
    );
  };

  const openNewClientModal = () => {
    setEditingEntry(null);
    setEditingBuiltinId(null);
    setEditingBuiltinName(null);
    setClientModalOpen(true);
  };

  const openEditClientModal = (cid: string, displayName: string, isCustom: boolean) => {
    const customMatch = customClients.find(
      (c) =>
        c.id.toLowerCase() === cid.toLowerCase() ||
        (c.override_builtin_id || '').toLowerCase() === cid.toLowerCase(),
    );
    if (customMatch && isCustom && !customMatch.override_builtin_id) {
      setEditingEntry(customMatch);
      setEditingBuiltinId(null);
      setEditingBuiltinName(null);
    } else if (customMatch) {
      setEditingEntry(customMatch);
      setEditingBuiltinId(cid);
      setEditingBuiltinName(displayName);
    } else {
      setEditingEntry(null);
      setEditingBuiltinId(cid);
      setEditingBuiltinName(displayName);
    }
    setClientModalOpen(true);
  };

  const handleRunSync = async (dryRun: boolean) => {
    if (!workflowId) {
      toast.error(tx('请先保存', 'Save first'));
      return;
    }
    const targetIds = selectedSyncIds.length > 0 ? selectedSyncIds : [effectiveClientId];
    if (dryRun) setPreviewing(true);
    else setSyncing(true);
    try {
      const res = await workflowsApi.sync(workflowId, {
        client_ids: targetIds,
        dry_run: dryRun,
        register_mcp: true,
      });
      setSyncResult(res);
      if (!dryRun) {
        onWorkflowSynced(res.synced_clients);
        onNotice(
          tx(
            `已同步 ${res.clients.length} 端 / ${res.applied_files.length} 个配置文件`,
            `Synced ${res.applied_files.length} file(s) across ${res.clients.length} client(s)`,
          ),
        );
      } else {
        onNotice(tx('已生成多端同步预览', 'Sync preview ready'));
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
      toast.error(tx('请先保存', 'Save first'));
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
        toast.warning(tx('校验未通过', 'Verification failed'));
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
          `已恢复 ${res.restored_files.length} 个文件`,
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

      <div className="flex flex-wrap items-center gap-1.5 text-[11px] leading-snug text-[#64748B] break-words">
        <code className="rounded bg-[#F1F5F9] px-1 py-0.2 font-mono text-[10.5px] font-semibold text-[#0F172A]">
          /workflow
        </code>
        <span>·</span>
        <code className="rounded bg-[#F1F5F9] px-1 py-0.2 font-mono text-[10.5px] font-semibold text-[#1D4ED8] break-all">
          {workflowSlashCommand}
        </code>
      </div>

      <div className="space-y-1.5" data-testid="workflow-sync-clients-list">
        <div className="flex items-center justify-between gap-2">
          <span className="text-[11px] font-medium text-[#475569]">
            {tx(
              `选择同步目标端（已选 ${selectedSyncIds.length}）`,
              `Target Clients (${selectedSyncIds.length} selected)`,
            )}
          </span>
          <button
            type="button"
            data-testid="workflow-add-custom-client-btn"
            onClick={openNewClientModal}
            className="inline-flex cursor-pointer items-center gap-0.5 rounded-md border border-[#CBD5E1] bg-white px-1.5 py-0.5 text-[10.5px] font-medium text-[#334155] hover:border-[#2563EB] hover:text-[#2563EB]"
          >
            <Plus className="h-2.5 w-2.5" />
            <span>{tx('自定义 / 路径', 'Custom / Path')}</span>
          </button>
        </div>

        <div className="space-y-1.5">
          {detectedOrCustomCandidates.map((cand) => {
            const checked = selectedSyncIds.some(
              (id) => id.toLowerCase() === cand.id.toLowerCase(),
            );
            const isPlanner = cand.id.toLowerCase() === effectiveClientId.toLowerCase();
            return (
              <div
                key={cand.id}
                data-testid={`workflow-sync-client-${cand.id}`}
                title={cand.pathHint ? formatShortPath(cand.pathHint) : undefined}
                className={`rounded-xl border px-2.5 py-1.5 transition-colors min-w-0 ${
                  checked
                    ? 'border-[#BFDBFE] bg-[#EFF6FF]'
                    : 'border-[#E2E8F0] bg-[#FAFBFD]'
                }`}
              >
                <div className="flex items-center justify-between gap-1.5 min-w-0">
                  <label className="flex flex-1 cursor-pointer items-center gap-1.5 min-w-0">
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={() => toggleSyncClient(cand.id)}
                      className="h-3.5 w-3.5 rounded border-[#94A3B8] text-[#2563EB]"
                    />
                    <span
                      className={`h-2 w-2 shrink-0 rounded-full ${
                        cand.detected ? 'bg-[#10B981]' : 'bg-[#F59E0B]'
                      }`}
                    />
                    <span className="truncate text-[12px] font-semibold text-[#0F172A]">
                      {cand.name}
                    </span>
                    {isPlanner && (
                      <span className="shrink-0 rounded border border-[#BFDBFE] bg-white px-1 py-0 text-[9.5px] font-medium text-[#1D4ED8]">
                        {tx('主控', 'Planner')}
                      </span>
                    )}
                    {cand.isCustom && (
                      <span className="shrink-0 rounded border border-[#DDD6FE] bg-[#F5F3FF] px-1 py-0 text-[9.5px] font-medium text-[#6D28D9]">
                        {cand.overrideBuiltinId ? tx('自定义路径', 'Override') : tx('自定义端', 'Custom')}
                      </span>
                    )}
                  </label>
                  <div className="flex items-center gap-0.5 shrink-0">
                    {cand.id.toLowerCase() === 'codex' && (
                      <button
                        type="button"
                        data-testid="codex-subagent-settings-btn"
                        onClick={() => setCodexSettingsOpen(true)}
                        title={tx('Codex 子代理全局设置', 'Codex subagent settings')}
                        className="cursor-pointer rounded border border-[#DCE4F0] bg-white px-1.5 py-0.5 text-[10px] font-medium text-[#334155] hover:border-[#2563EB] hover:text-[#2563EB]"
                      >
                        {tx('子代理设置', 'Subagents')}
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => openEditClientModal(cand.id, cand.name, cand.isCustom)}
                      title={tx('配置 / 覆写该端路径', 'Configure / override client paths')}
                      className="cursor-pointer rounded p-1 text-[#64748B] hover:bg-white hover:text-[#2563EB]"
                    >
                      <Edit3 className="h-3 w-3" />
                    </button>
                  </div>
                </div>
              </div>
            );
          })}
        </div>

        {undetectedCandidates.length > 0 && (
          <div className="pt-0.5">
            <button
              type="button"
              onClick={() => setShowUndetected((v) => !v)}
              className="flex w-full cursor-pointer items-center gap-1 rounded-lg px-1.5 py-1 text-[11px] font-medium text-[#64748B] hover:bg-[#F1F5F9] hover:text-[#334155]"
              data-testid="workflow-undetected-toggle"
            >
              {showUndetected ? (
                <ChevronDown className="h-3 w-3 shrink-0" />
              ) : (
                <ChevronRight className="h-3 w-3 shrink-0" />
              )}
              <span>
                {tx(
                  `未检测 (${undetectedCandidates.length})`,
                  `Undetected (${undetectedCandidates.length})`,
                )}
              </span>
            </button>

            {showUndetected && (
              <div className="mt-1 space-y-1 pl-1">
                {undetectedCandidates.map((cand) => {
                  const checked = selectedSyncIds.some(
                    (id) => id.toLowerCase() === cand.id.toLowerCase(),
                  );
                  return (
                    <div
                      key={cand.id}
                      title={cand.pathHint ? formatShortPath(cand.pathHint) : undefined}
                      className="flex items-center justify-between gap-1.5 rounded-lg border border-dashed border-[#CBD5E1] bg-[#FAFBFD] px-2 py-1 text-[11.5px]"
                    >
                      <label className="flex flex-1 cursor-pointer items-center gap-1.5 min-w-0">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => toggleSyncClient(cand.id)}
                          className="h-3.5 w-3.5 rounded border-[#94A3B8] text-[#2563EB]"
                        />
                        <span className="truncate font-medium text-[#475569]">{cand.name}</span>
                      </label>
                      <button
                        type="button"
                        onClick={() => openEditClientModal(cand.id, cand.name, cand.isCustom)}
                        className="cursor-pointer shrink-0 rounded border border-[#DCE4F0] bg-white px-1.5 py-0.5 text-[10px] font-medium text-[#2563EB] hover:border-[#2563EB]"
                      >
                        {tx('配置路径', 'Set Path')}
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        <Button
          size="xs"
          variant="primary"
          data-testid="workflow-sync-btn"
          loading={syncing}
          disabled={!workflowId || selectedSyncIds.length === 0}
          leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
          onClick={() => void handleRunSync(false)}
        >
          {tx(
            selectedSyncIds.length <= 1
              ? `同步到 ${formatClientDisplayName(selectedSyncIds[0] || effectiveClientId, clientOptions)}`
              : `同步到所选 ${selectedSyncIds.length} 端`,
            selectedSyncIds.length <= 1
              ? `Sync ${formatClientDisplayName(selectedSyncIds[0] || effectiveClientId, clientOptions)}`
              : `Sync ${selectedSyncIds.length} Clients`,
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
                        {tx('超出 24KB 上限', 'Exceeds 24KB cap')}
                      </span>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}
      {clientModalOpen && (
        <Suspense fallback={null}>
          <CustomClientPathModal
            open={clientModalOpen}
            initialEntry={editingEntry}
            overrideBuiltinId={editingBuiltinId}
            overrideBuiltinName={editingBuiltinName}
            onClose={() => setClientModalOpen(false)}
            onSaved={() => {
              onClientsChanged?.();
            }}
          />
        </Suspense>
      )}
      {codexSettingsOpen && (
        <Suspense fallback={null}>
          <CodexSubagentSettingsModal
            open={codexSettingsOpen}
            discoveredClients={discoveredClients}
            onClose={() => setCodexSettingsOpen(false)}
            onSaved={() => {
              onClientsChanged?.();
            }}
          />
        </Suspense>
      )}
    </section>
  );
}
