import { useEffect, useMemo, useState, type JSX } from 'react';
import { toast } from 'sonner';
import {
  ChevronDown,
  ChevronRight,
  Save,
  X,
} from '../../../assets/work-flow-action-icons';
import { workflowsApi } from '../../../api/workflows';
import { Button } from '../../../components/ui/Button';
import { useI18n } from '../../../i18n';
import type {
  CodexSubagentSettingsDto,
  WorkflowDiscoveredClientDto,
} from '../../../types/api';
import { formatShortPath } from '../../../utils/path';

export interface CodexSubagentSettingsModalProps {
  open: boolean;
  discoveredClients: WorkflowDiscoveredClientDto[];
  onClose: () => void;
  onSaved?: () => void;
}

const EFFORT_OPTIONS = ['low', 'medium', 'high', 'xhigh', 'max'] as const;

export function CodexSubagentSettingsModal({
  open,
  discoveredClients,
  onClose,
  onSaved,
}: CodexSubagentSettingsModalProps): JSX.Element | null {
  const { tx } = useI18n();

  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [settings, setSettings] = useState<CodexSubagentSettingsDto | null>(null);

  const [enabled, setEnabled] = useState(true);
  const [maxThreads, setMaxThreads] = useState('6');
  const [defaultModel, setDefaultModel] = useState('');
  const [defaultEffort, setDefaultEffort] = useState('');
  const [interruptMessage, setInterruptMessage] = useState(true);
  const [rolesExpanded, setRolesExpanded] = useState(false);

  const codexModels = useMemo(() => {
    const codex = discoveredClients.find(
      (c) => c.clientId.trim().toLowerCase() === 'codex',
    );
    const seen = new Set<string>();
    const list: { id: string; label: string }[] = [];
    for (const detail of codex?.modelDetails ?? []) {
      const id = detail.id.trim();
      if (!id || seen.has(id)) continue;
      seen.add(id);
      list.push({
        id,
        label: detail.displayName && detail.displayName !== id ? `${detail.displayName} (${id})` : id,
      });
    }
    for (const mid of codex?.discoveredModels ?? []) {
      const id = mid.trim();
      if (!id || seen.has(id)) continue;
      seen.add(id);
      list.push({ id, label: id });
    }
    const cur = defaultModel.trim();
    if (cur && !seen.has(cur)) {
      list.unshift({ id: cur, label: cur });
    }
    return list;
  }, [discoveredClients, defaultModel]);

  useEffect(() => {
    if (!open) return;
    let active = true;
    setLoading(true);
    void workflowsApi
      .getCodexSubagentSettings()
      .then((dto) => {
        if (!active) return;
        setSettings(dto);
        setEnabled(dto.enabled);
        setMaxThreads(String(dto.max_concurrent_threads_per_session || 6));
        setDefaultModel(dto.default_subagent_model || '');
        setDefaultEffort(dto.default_subagent_reasoning_effort || '');
        setInterruptMessage(dto.interrupt_message);
      })
      .catch((err) => {
        if (!active) return;
        toast.error(err instanceof Error ? err.message : tx('读取配置失败', 'Load failed'));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [open, tx]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, onClose]);

  if (!open) return null;

  const handleSave = async () => {
    const parsedThreads = Number.parseInt(maxThreads.trim(), 10);
    if (!Number.isFinite(parsedThreads) || parsedThreads < 1 || parsedThreads > 64) {
      toast.error(tx('并发线程数需为 1–64', 'Max threads must be 1–64'));
      return;
    }
    setSaving(true);
    try {
      const next = await workflowsApi.updateCodexSubagentSettings({
        enabled,
        max_concurrent_threads_per_session: parsedThreads,
        default_subagent_model: defaultModel.trim(),
        default_subagent_reasoning_effort: defaultEffort.trim(),
        interrupt_message: interruptMessage,
      });
      setSettings(next);
      toast.success(tx('已保存', 'Saved'));
      onSaved?.();
      onClose();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    } finally {
      setSaving(false);
    }
  };

  const roles = settings?.registered_roles ?? [];

  return (
    <div
      data-testid="codex-subagent-settings-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[2px]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="surface-card w-full max-w-[480px] rounded-2xl border border-[#DCE4F0] p-5 shadow-2xl space-y-4">
        {/* Header */}
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <h2 className="text-[17px] font-semibold text-[#0F172A]">
              {tx('Codex 子代理设置', 'Codex Subagent Settings')}
            </h2>
            {settings?.config_path && (
              <div
                className="mt-0.5 truncate font-mono text-[11px] text-[#64748B]"
                title={settings.config_path}
              >
                {formatShortPath(settings.config_path)}
              </div>
            )}
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={tx('关闭', 'Close')}
            className="cursor-pointer rounded-lg p-1 text-[#64748B] hover:bg-[#F1F5F9] hover:text-[#0F172A]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Controls */}
        <div className="space-y-3">
          {/* 1. Enable subagents */}
          <div className="flex items-center justify-between gap-3 rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] px-3.5 py-2.5">
            <div className="min-w-0">
              <div className="text-[13px] font-semibold text-[#0F172A]">
                {tx('启用子代理', 'Enable Subagents')}
              </div>
              <div className="text-[11.5px] text-[#64748B]">
                {tx('允许 Codex 使用多代理工具创建子代理', 'Allow Codex multi-agent spawning')}
              </div>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={enabled}
              data-testid="codex-subagent-enabled-toggle"
              disabled={loading || saving}
              onClick={() => setEnabled((v) => !v)}
              className={`relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
                enabled ? 'bg-[#2563EB]' : 'bg-[#64748B]/45'
              }`}
            >
              <span
                className={`inline-block h-4.5 w-4.5 transform rounded-full bg-white shadow transition-transform ${
                  enabled ? 'translate-x-5.5' : 'translate-x-1'
                }`}
              />
            </button>
          </div>

          {/* 2. Max concurrent threads per session */}
          <label className="block space-y-1">
            <span className="text-[12.5px] font-semibold text-[#0F172A]">
              {tx('每个会话最大并发线程数', 'Max Concurrent Threads / Session')}
            </span>
            <input
              type="number"
              min={1}
              max={64}
              data-testid="codex-subagent-max-threads-input"
              value={maxThreads}
              disabled={loading || saving}
              onChange={(e) => setMaxThreads(e.target.value)}
              className="wf-input tabular-nums"
            />
          </label>

          {/* 3. Default subagent model */}
          <label className="block space-y-1">
            <span className="text-[12.5px] font-semibold text-[#0F172A]">
              {tx('默认子代理模型', 'Default Subagent Model')}
            </span>
            <select
              data-testid="codex-subagent-default-model-select"
              value={defaultModel}
              disabled={loading || saving}
              onChange={(e) => setDefaultModel(e.target.value)}
              className="wf-input"
            >
              <option value="">{tx('继承父代理设置', 'Inherit parent agent')}</option>
              {codexModels.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
            </select>
          </label>

          {/* 4. Default reasoning effort */}
          <label className="block space-y-1">
            <span className="text-[12.5px] font-semibold text-[#0F172A]">
              {tx('默认推理强度', 'Default Reasoning Effort')}
            </span>
            <select
              data-testid="codex-subagent-default-effort-select"
              value={defaultEffort}
              disabled={loading || saving}
              onChange={(e) => setDefaultEffort(e.target.value)}
              className="wf-input"
            >
              <option value="">{tx('继承父代理设置', 'Inherit parent agent')}</option>
              {EFFORT_OPTIONS.map((eff) => (
                <option key={eff} value={eff}>
                  {eff}
                </option>
              ))}
            </select>
          </label>

          {/* 5. Record interrupt message */}
          <div className="flex items-center justify-between gap-3 rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] px-3.5 py-2.5">
            <div className="min-w-0">
              <div className="text-[13px] font-semibold text-[#0F172A]">
                {tx('记录中断消息', 'Record Interrupt Message')}
              </div>
              <div className="text-[11.5px] text-[#64748B]">
                {tx('子代理中断时写入其上下文', 'Write notice into subagent context on interrupt')}
              </div>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={interruptMessage}
              data-testid="codex-subagent-interrupt-toggle"
              disabled={loading || saving}
              onClick={() => setInterruptMessage((v) => !v)}
              className={`relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
                interruptMessage ? 'bg-[#2563EB]' : 'bg-[#64748B]/45'
              }`}
            >
              <span
                className={`inline-block h-4.5 w-4.5 transform rounded-full bg-white shadow transition-transform ${
                  interruptMessage ? 'translate-x-5.5' : 'translate-x-1'
                }`}
              />
            </button>
          </div>

          {/* Registered roles collapsible list */}
          {roles.length > 0 && (
            <div className="rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] px-3 py-2">
              <button
                type="button"
                aria-expanded={rolesExpanded}
                data-testid="codex-registered-roles-toggle"
                onClick={() => setRolesExpanded((v) => !v)}
                className="flex w-full cursor-pointer items-center justify-between gap-2 text-left text-[12px] font-semibold text-[#334155]"
              >
                <span className="inline-flex items-center gap-1.5">
                  {rolesExpanded ? (
                    <ChevronDown className="h-3.5 w-3.5 text-[#64748B]" />
                  ) : (
                    <ChevronRight className="h-3.5 w-3.5 text-[#64748B]" />
                  )}
                  <span>
                    {tx(`已注册角色 (${roles.length})`, `Registered Roles (${roles.length})`)}
                  </span>
                </span>
              </button>

              {rolesExpanded && (
                <div className="mt-2 max-h-40 space-y-1.5 overflow-y-auto pr-0.5">
                  {roles.map((r) => (
                    <div
                      key={r.name}
                      className="rounded-lg border border-[#E2E8F0] bg-white px-2.5 py-1.5 text-[11px] space-y-0.5"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-1.5">
                        <span className="font-mono font-semibold text-[#0F172A] truncate">
                          {r.name}
                        </span>
                        <div className="flex items-center gap-1 shrink-0">
                          {r.sandbox_mode && (
                            <span
                              className={`rounded px-1.5 py-0 text-[10px] font-medium ${
                                r.sandbox_mode === 'read-only'
                                  ? 'bg-[#EFF6FF] text-[#1D4ED8]'
                                  : 'bg-[#ECFDF5] text-[#047857]'
                              }`}
                            >
                              {r.sandbox_mode}
                            </span>
                          )}
                          {!r.file_exists && (
                            <span className="rounded bg-[#FFFBEB] px-1.5 py-0 text-[10px] font-medium text-[#92400E]">
                              {tx('缺文件', 'Missing')}
                            </span>
                          )}
                        </div>
                      </div>
                      <div className="flex flex-wrap items-center gap-1.5 font-mono text-[10px] text-[#64748B]">
                        <span>{r.model || tx('继承模型', 'inherit model')}</span>
                        {r.reasoning_effort && <span>· {r.reasoning_effort}</span>}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="flex items-center justify-end gap-2 pt-1">
          <Button
            type="button"
            variant="secondary"
            size="sm"
            disabled={saving}
            onClick={onClose}
          >
            {tx('取消', 'Cancel')}
          </Button>
          <Button
            type="button"
            variant="primary"
            size="sm"
            data-testid="codex-subagent-settings-save-btn"
            loading={saving}
            disabled={loading}
            leadingIcon={<Save className="h-3.5 w-3.5" />}
            onClick={() => void handleSave()}
          >
            {tx('保存', 'Save')}
          </Button>
        </div>
      </div>
    </div>
  );
}
