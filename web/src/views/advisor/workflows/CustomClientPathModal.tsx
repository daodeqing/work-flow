import { useEffect, useMemo, useState, type JSX } from 'react';
import { toast } from 'sonner';
import { Folder, Plus, RotateCcw, Save, Trash2, X } from '../../../assets/work-flow-action-icons';
import { workflowsApi } from '../../../api/workflows';
import { Button } from '../../../components/ui/Button';
import { useI18n } from '../../../i18n';
import type {
  CustomClientEntry,
  CustomClientMcpFormat,
  CustomClientRuleFormat,
} from '../../../types/api';

export interface CustomClientPathModalProps {
  open: boolean;
  initialEntry?: CustomClientEntry | null;
  overrideBuiltinId?: string | null;
  overrideBuiltinName?: string | null;
  onClose: () => void;
  onSaved: () => void;
}

interface ClientPreset {
  key: string;
  label: string;
  builtinId: string | null;
  name: string;
  cliCommand: string;
  ruleFilePath: string;
  ruleFormat: CustomClientRuleFormat;
  skillsDir: string;
  sessionsDir: string;
  mcpConfigPath: string;
  mcpConfigFormat: CustomClientMcpFormat;
  description: string;
}

const CLIENT_PRESETS: ClientPreset[] = [
  {
    key: 'chatgpt',
    label: 'ChatGPT / GPT',
    builtinId: 'chatgpt',
    name: 'ChatGPT Desktop / CLI',
    cliCommand: 'chatgpt',
    ruleFilePath: '~/.chatgpt/AGENTS.md',
    ruleFormat: 'markdown_managed',
    skillsDir: '~/.chatgpt/skills',
    sessionsDir: '~/.chatgpt/conversations',
    mcpConfigPath: '~/.chatgpt/mcp.json',
    mcpConfigFormat: 'json_mcp_servers',
    description: 'ChatGPT Desktop / Exported conversations & custom GPT workspace',
  },
  {
    key: 'cursor',
    label: 'Cursor',
    builtinId: 'cursor',
    name: 'Cursor',
    cliCommand: 'cursor',
    ruleFilePath: '~/.cursor/rules/work-flow.mdc',
    ruleFormat: 'dedicated_file',
    skillsDir: '~/.cursor/skills',
    sessionsDir: '~/.config/Cursor/User/workspaceStorage',
    mcpConfigPath: '~/.cursor/mcp.json',
    mcpConfigFormat: 'json_mcp_servers',
    description: 'Cursor AI IDE rules, skills & workspace sessions',
  },
  {
    key: 'windsurf',
    label: 'Windsurf',
    builtinId: 'windsurf',
    name: 'Windsurf',
    cliCommand: 'windsurf',
    ruleFilePath: '~/.codeium/windsurf/memories/global_rules.md',
    ruleFormat: 'markdown_managed',
    skillsDir: '~/.codeium/windsurf/skills',
    sessionsDir: '~/.codeium/windsurf/cascade',
    mcpConfigPath: '~/.codeium/windsurf/mcp_config.json',
    mcpConfigFormat: 'json_mcp_servers',
    description: 'Codeium Windsurf IDE Cascade rules & skills',
  },
  {
    key: 'opencode',
    label: 'OpenCode',
    builtinId: 'opencode',
    name: 'OpenCode',
    cliCommand: 'opencode',
    ruleFilePath: '~/.config/opencode/AGENTS.md',
    ruleFormat: 'markdown_managed',
    skillsDir: '~/.config/opencode/skills',
    sessionsDir: '~/.local/share/opencode/storage',
    mcpConfigPath: '~/.config/opencode/opencode.json',
    mcpConfigFormat: 'json_mcp_servers',
    description: 'OpenCode CLI rules, skills & local sessions',
  },
  {
    key: 'gemini_cli',
    label: 'Gemini CLI',
    builtinId: 'gemini_cli',
    name: 'Gemini CLI',
    cliCommand: 'gemini',
    ruleFilePath: '~/.gemini/GEMINI.md',
    ruleFormat: 'markdown_managed',
    skillsDir: '~/.gemini/skills',
    sessionsDir: '~/.gemini/tmp',
    mcpConfigPath: '~/.gemini/settings.json',
    mcpConfigFormat: 'json_mcp_servers',
    description: 'Google Gemini CLI GEMINI.md, skills & sessions',
  },
  {
    key: 'zed',
    label: 'Zed',
    builtinId: 'zed',
    name: 'Zed',
    cliCommand: 'zed',
    ruleFilePath: '~/.config/zed/AGENTS.md',
    ruleFormat: 'markdown_managed',
    skillsDir: '~/.config/zed/skills',
    sessionsDir: '~/.local/share/zed/threads',
    mcpConfigPath: '~/.config/zed/settings.json',
    mcpConfigFormat: 'json_mcp_servers',
    description: 'Zed editor AI threads & rules',
  },
  {
    key: 'cline',
    label: 'Cline',
    builtinId: 'cline',
    name: 'Cline',
    cliCommand: '',
    ruleFilePath: '~/Documents/Cline/Rules/work-flow.md',
    ruleFormat: 'dedicated_file',
    skillsDir: '~/.cline/skills',
    sessionsDir: '~/.cline/tasks',
    mcpConfigPath: '',
    mcpConfigFormat: 'json_mcp_servers',
    description: 'Cline autonomous coding agent rules & tasks',
  },
  {
    key: 'aider',
    label: 'Aider',
    builtinId: 'aider',
    name: 'Aider',
    cliCommand: 'aider',
    ruleFilePath: '~/.aider/CONVENTIONS.md',
    ruleFormat: 'markdown_managed',
    skillsDir: '',
    sessionsDir: '~/.aider',
    mcpConfigPath: '',
    mcpConfigFormat: 'json_mcp_servers',
    description: 'Aider terminal pair programmer conventions',
  },
  {
    key: 'custom',
    label: '自定义',
    builtinId: null,
    name: '',
    cliCommand: '',
    ruleFilePath: '',
    ruleFormat: 'markdown_managed',
    skillsDir: '',
    sessionsDir: '',
    mcpConfigPath: '',
    mcpConfigFormat: 'json_mcp_servers',
    description: '',
  },
];

export function CustomClientPathModal({
  open,
  initialEntry,
  overrideBuiltinId,
  overrideBuiltinName,
  onClose,
  onSaved,
}: CustomClientPathModalProps): JSX.Element | null {
  const { tx } = useI18n();

  const [existingList, setExistingList] = useState<CustomClientEntry[]>([]);
  const [selectedPresetKey, setSelectedPresetKey] = useState<string>('custom');

  const [name, setName] = useState('');
  const [description, setDescription] = useState('');
  const [cliCommand, setCliCommand] = useState('');
  const [ruleFilePath, setRuleFilePath] = useState('');
  const [ruleFormat, setRuleFormat] = useState<CustomClientRuleFormat>('markdown_managed');
  const [skillsDir, setSkillsDir] = useState('');
  const [sessionsDir, setSessionsDir] = useState('');
  const [mcpConfigPath, setMcpConfigPath] = useState('');
  const [mcpConfigFormat, setMcpConfigFormat] = useState<CustomClientMcpFormat>('json_mcp_servers');
  const [activeBuiltinOverride, setActiveBuiltinOverride] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);

  const [saving, setSaving] = useState(false);
  const [deleting, setDeleting] = useState(false);

  const populateFromEntry = (entry: CustomClientEntry) => {
    setEditingId(entry.id);
    setActiveBuiltinOverride(entry.override_builtin_id ?? null);
    setName(entry.name);
    setDescription(entry.description || '');
    setCliCommand(entry.cli_command || '');
    setRuleFilePath(entry.rule_file_path || '');
    setRuleFormat(entry.rule_format || 'markdown_managed');
    setSkillsDir(entry.skills_dir || '');
    setSessionsDir(entry.sessions_dir || '');
    setMcpConfigPath(entry.mcp_config_path || '');
    setMcpConfigFormat(entry.mcp_config_format || 'json_mcp_servers');
  };

  const applyPreset = (preset: ClientPreset, listSnapshot: CustomClientEntry[]) => {
    setSelectedPresetKey(preset.key);
    if (preset.builtinId) {
      const existingOv = listSnapshot.find(
        (c) => (c.override_builtin_id || '').toLowerCase() === preset.builtinId!.toLowerCase(),
      );
      if (existingOv) {
        populateFromEntry(existingOv);
        return;
      }
    }
    setEditingId(null);
    setActiveBuiltinOverride(preset.builtinId);
    setName(preset.name);
    setDescription(preset.description);
    setCliCommand(preset.cliCommand);
    setRuleFilePath(preset.ruleFilePath);
    setRuleFormat(preset.ruleFormat);
    setSkillsDir(preset.skillsDir);
    setSessionsDir(preset.sessionsDir);
    setMcpConfigPath(preset.mcpConfigPath);
    setMcpConfigFormat(preset.mcpConfigFormat);
  };

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    void workflowsApi
      .listCustomClients()
      .then((list) => {
        if (cancelled) return;
        setExistingList(list);
        if (initialEntry) {
          populateFromEntry(initialEntry);
          return;
        }
        if (overrideBuiltinId) {
          const matchedOv = list.find(
            (c) =>
              (c.override_builtin_id || '').toLowerCase() === overrideBuiltinId.toLowerCase(),
          );
          if (matchedOv) {
            populateFromEntry(matchedOv);
            return;
          }
          const matchedPreset = CLIENT_PRESETS.find(
            (p) => p.builtinId?.toLowerCase() === overrideBuiltinId.toLowerCase(),
          );
          if (matchedPreset) {
            applyPreset(matchedPreset, list);
            return;
          }
          setEditingId(null);
          setActiveBuiltinOverride(overrideBuiltinId);
          setName(overrideBuiltinName || overrideBuiltinId);
          setDescription('');
          setCliCommand('');
          setRuleFilePath('');
          setRuleFormat('markdown_managed');
          setSkillsDir('');
          setSessionsDir('');
          setMcpConfigPath('');
          setMcpConfigFormat('json_mcp_servers');
          return;
        }
        setEditingId(null);
        setActiveBuiltinOverride(null);
        setSelectedPresetKey('custom');
        setName('');
        setDescription('');
        setCliCommand('');
        setRuleFilePath('');
        setRuleFormat('markdown_managed');
        setSkillsDir('');
        setSessionsDir('');
        setMcpConfigPath('');
        setMcpConfigFormat('json_mcp_servers');
      })
      .catch(() => {
        // non-blocking
      });
    return () => {
      cancelled = true;
    };
  }, [open, initialEntry, overrideBuiltinId, overrideBuiltinName]);

  const effectiveTitle = useMemo(() => {
    if (activeBuiltinOverride) {
      return tx(
        `配置或覆写客户端路径：${overrideBuiltinName || name || activeBuiltinOverride}`,
        `Configure Paths: ${overrideBuiltinName || name || activeBuiltinOverride}`,
      );
    }
    if (editingId) {
      return tx(`编辑自定义客户端：${name}`, `Edit Custom Client: ${name}`);
    }
    return tx('添加自定义客户端 / 覆写路径', 'Add Custom Client / Override Paths');
  }, [activeBuiltinOverride, editingId, name, overrideBuiltinName, tx]);

  const handleSubmit = async () => {
    if (!name.trim()) {
      toast.error(tx('请填写客户端名称', 'Client name is required'));
      return;
    }
    if (
      !ruleFilePath.trim() &&
      !skillsDir.trim() &&
      !sessionsDir.trim() &&
      !mcpConfigPath.trim()
    ) {
      toast.error(
        tx(
          '至少填写规则路径、Skills 目录、会话目录或 MCP 配置路径中的一项',
          'Provide at least one path (rules, skills, sessions, or MCP)',
        ),
      );
      return;
    }

    setSaving(true);
    try {
      const payload = {
        name: name.trim(),
        description: description.trim() || undefined,
        cli_command: cliCommand.trim() || undefined,
        rule_file_path: ruleFilePath.trim() || undefined,
        rule_format: ruleFormat,
        skills_dir: skillsDir.trim() || undefined,
        sessions_dir: sessionsDir.trim() || undefined,
        mcp_config_path: mcpConfigPath.trim() || undefined,
        mcp_config_format: mcpConfigPath.trim() ? mcpConfigFormat : undefined,
        override_builtin_id: activeBuiltinOverride || undefined,
      };
      if (editingId) {
        await workflowsApi.updateCustomClient(editingId, payload);
        toast.success(tx('客户端路径配置已更新', 'Client paths updated'));
      } else {
        await workflowsApi.createCustomClient(payload);
        toast.success(tx('已添加客户端路径配置', 'Custom client saved'));
      }
      onSaved();
      onClose();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存失败', 'Failed to save'));
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!editingId || deleting) return;
    setDeleting(true);
    try {
      await workflowsApi.deleteCustomClient(editingId);
      toast.success(
        activeBuiltinOverride
          ? tx('已恢复默认路径配置', 'Restored default paths')
          : tx('已删除自定义客户端', 'Deleted custom client'),
      );
      onSaved();
      onClose();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('删除失败', 'Failed to delete'));
    } finally {
      setDeleting(false);
    }
  };

  if (!open) return null;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-xs p-4"
      role="dialog"
      aria-modal="true"
      aria-label={effectiveTitle}
      data-testid="custom-client-path-modal"
    >
      <div className="surface-card w-full max-w-2xl max-h-[88vh] flex flex-col rounded-2xl border border-[#DCE4F0] shadow-xl overflow-hidden">
        <header className="flex items-center justify-between gap-3 border-b border-[#E5E9F0] px-5 py-3.5">
          <div className="flex items-center gap-2 min-w-0">
            <Folder className="h-4.5 w-4.5 text-[#2563EB] shrink-0" />
            <h2 className="text-[15px] font-semibold text-[#0F172A] truncate">
              {effectiveTitle}
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={tx('关闭弹窗', 'Close')}
            className="cursor-pointer rounded-lg p-1.5 text-[#64748B] hover:bg-[#F1F5F9] hover:text-[#0F172A]"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="flex-1 overflow-y-auto px-5 py-4 space-y-4">
          {!initialEntry && !overrideBuiltinId && (
            <div className="space-y-1.5">
              <div className="text-[11.5px] font-medium text-[#475569]">
                {tx('一键填充常见客户端预设（也可直接自定义）：', 'Quick Client Presets:')}
              </div>
              <div className="flex flex-wrap gap-1.5">
                {CLIENT_PRESETS.map((preset) => {
                  const active = selectedPresetKey === preset.key;
                  return (
                    <button
                      key={preset.key}
                      type="button"
                      onClick={() => applyPreset(preset, existingList)}
                      className={`cursor-pointer inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[11.5px] font-medium transition-colors ${
                        active
                          ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8]'
                          : 'border-[#DCE4F0] bg-[#F8FAFC] text-[#334155] hover:border-[#94A3B8]'
                      }`}
                    >
                      {preset.builtinId === null && <Plus className="h-3 w-3" />}
                      <span>{preset.key === 'custom' ? tx('自定义', 'Custom') : preset.label}</span>
                    </button>
                  );
                })}
              </div>
            </div>
          )}

          {activeBuiltinOverride && (
            <div className="rounded-xl border border-[#BFDBFE] bg-[#EFF6FF] px-3 py-2 text-[11.5px] text-[#1D4ED8]">
              {tx(
                `当前配置将覆写内置客户端 "${activeBuiltinOverride}" 的默认路径，驱动工作流同步、Skill 安装与会话采集。`,
                `Overrides default paths for built-in client "${activeBuiltinOverride}" across sync, skill install, and session indexing.`,
              )}
            </div>
          )}

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div className="space-y-1">
              <label className="text-[11.5px] font-medium text-[#334155]">
                {tx('显示名称', 'Display Name')}
              </label>
              <input
                type="text"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder={tx('例如 Cursor 或 ChatGPT', 'e.g. Cursor or ChatGPT')}
                className="wf-input text-[12.5px]"
                data-testid="custom-client-name-input"
              />
            </div>

            <div className="space-y-1">
              <label className="text-[11.5px] font-medium text-[#334155]">
                {tx('CLI 启动命令（选填）', 'CLI Command (optional)')}
              </label>
              <input
                type="text"
                value={cliCommand}
                onChange={(e) => setCliCommand(e.target.value)}
                placeholder="cursor / opencode / gemini / chatgpt"
                className="wf-input font-mono text-[12px]"
              />
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <div className="sm:col-span-2 space-y-1">
              <label className="text-[11.5px] font-medium text-[#334155]">
                {tx('工作流规则文件路径（AGENTS.md / RULES.md 等）', 'Rule File Path')}
              </label>
              <input
                type="text"
                value={ruleFilePath}
                onChange={(e) => setRuleFilePath(e.target.value)}
                placeholder="~/.cursor/rules/work-flow.mdc"
                className="wf-input font-mono text-[12px]"
                data-testid="custom-client-rule-input"
              />
            </div>
            <div className="space-y-1">
              <label className="text-[11.5px] font-medium text-[#334155]">
                {tx('规则写入格式', 'Rule Format')}
              </label>
              <select
                value={ruleFormat}
                onChange={(e) => setRuleFormat(e.target.value as CustomClientRuleFormat)}
                className="wf-input text-[12px]"
              >
                <option value="markdown_managed">{tx('Managed 区块合并', 'Managed Block')}</option>
                <option value="dedicated_file">{tx('独立文件覆写', 'Dedicated File')}</option>
              </select>
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div className="space-y-1">
              <label className="text-[11.5px] font-medium text-[#334155]">
                {tx('Skills 目录（用于下载安装与 /wf-* 斜杠命令）', 'Skills Directory (for Skill install & slash commands)')}
              </label>
              <input
                type="text"
                value={skillsDir}
                onChange={(e) => setSkillsDir(e.target.value)}
                placeholder="~/.cursor/skills"
                className="wf-input font-mono text-[12px]"
                data-testid="custom-client-skills-input"
              />
            </div>

            <div className="space-y-1">
              <label className="text-[11.5px] font-medium text-[#334155]">
                {tx('本地会话 / 对话日志目录（支持 ~/ 与绝对路径）', 'Sessions / History Directory')}
              </label>
              <input
                type="text"
                value={sessionsDir}
                onChange={(e) => setSessionsDir(e.target.value)}
                placeholder="~/.t3/userdata 或 ~/.local/share/opencode/storage"
                className="wf-input font-mono text-[12px]"
                data-testid="custom-client-sessions-input"
              />
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <div className="sm:col-span-2 space-y-1">
              <label className="text-[11.5px] font-medium text-[#334155]">
                {tx('MCP 配置文件路径（选填）', 'MCP Config Path (optional)')}
              </label>
              <input
                type="text"
                value={mcpConfigPath}
                onChange={(e) => setMcpConfigPath(e.target.value)}
                placeholder="~/.cursor/mcp.json"
                className="wf-input font-mono text-[12px]"
              />
            </div>
            <div className="space-y-1">
              <label className="text-[11.5px] font-medium text-[#334155]">
                {tx('MCP 格式', 'MCP Format')}
              </label>
              <select
                value={mcpConfigFormat}
                onChange={(e) => setMcpConfigFormat(e.target.value as CustomClientMcpFormat)}
                className="wf-input text-[12px]"
              >
                <option value="json_mcp_servers">JSON (mcpServers)</option>
                <option value="toml_mcp_servers">TOML (mcp_servers)</option>
              </select>
            </div>
          </div>

          <div className="space-y-1">
            <label className="text-[11.5px] font-medium text-[#334155]">
              {tx('备注说明（选填）', 'Notes (optional)')}
            </label>
            <input
              type="text"
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder={tx('简短描述用途或特殊安装位置', 'Optional notes about installation path')}
              className="wf-input text-[12px]"
            />
          </div>
        </div>

        <footer className="flex items-center justify-between gap-2 border-t border-[#E5E9F0] px-5 py-3">
          <div>
            {editingId && (
              <Button
                size="sm"
                variant="danger"
                loading={deleting}
                leadingIcon={activeBuiltinOverride ? <RotateCcw className="h-3.5 w-3.5" /> : <Trash2 className="h-3.5 w-3.5" />}
                onClick={() => void handleDelete()}
                data-testid="custom-client-delete-btn"
              >
                {activeBuiltinOverride
                  ? tx('恢复默认路径', 'Restore Defaults')
                  : tx('删除客户端', 'Delete')}
              </Button>
            )}
          </div>
          <div className="flex items-center gap-2">
            <Button size="sm" variant="ghost" onClick={onClose}>
              {tx('取消', 'Cancel')}
            </Button>
            <Button
              size="sm"
              variant="primary"
              loading={saving}
              leadingIcon={<Save className="h-3.5 w-3.5" />}
              onClick={() => void handleSubmit()}
              data-testid="custom-client-save-btn"
            >
              {tx('保存配置', 'Save')}
            </Button>
          </div>
        </footer>
      </div>
    </div>
  );
}
