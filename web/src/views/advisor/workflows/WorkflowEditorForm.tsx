import { useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  CircleAlert,
  Copy,
  FolderGit2,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldCheck,
  Trash2,
} from '../../../assets/work-flow-action-icons';
import { toast } from 'sonner';
import { Button, IconButton } from '../../../components/ui/Button';
import { useI18n } from '../../../i18n';
import type {
  AdvisorBackendDto,
  CustomModelEntry,
  WorkflowDiscoveredClientDto,
} from '../../../types/api';
import {
  WORKFLOW_TEMPLATES,
  applyTemplateToDraft,
  buildEffortOptions,
  buildSelectableModels,
  formatWorkflowSlashCommand,
  truncateLabel,
  type ClientOption,
  type SubagentDraft,
  type WorkflowDraft,
  type WorkflowProjectSummary,
} from './workflowHelpers';
import { WorkflowModelSelect } from './WorkflowModelSelect';

interface WorkflowEditorFormProps {
  draft: WorkflowDraft;
  isNew: boolean;
  isDirty?: boolean;
  hasRecoverableDraft?: boolean;
  externalUpdatePending?: boolean;
  saving: boolean;
  cloning: boolean;
  deleting: boolean;
  resetting: boolean;
  refreshing: boolean;
  nameError: string | null;
  projects: WorkflowProjectSummary[];
  clientOptions: ClientOption[];
  customModels: CustomModelEntry[];
  discoveredClients: WorkflowDiscoveredClientDto[];
  backends: AdvisorBackendDto[];
  onChangeDraft: (updater: (prev: WorkflowDraft) => WorkflowDraft) => void;
  onToggleProject: (projectId: string) => Promise<void> | void;
  onClearNameError: () => void;
  onRestoreDraft?: () => void;
  onDiscardDraft?: () => void;
  onReloadExternal?: () => void;
  onSave: () => void;
  onClone: () => void;
  onDelete: () => void;
  onResetBuiltin: () => void;
  onRefresh: () => void;
}

export function WorkflowEditorForm({
  draft,
  isNew,
  isDirty = false,
  hasRecoverableDraft = false,
  externalUpdatePending = false,
  saving,
  cloning,
  deleting,
  resetting,
  refreshing,
  nameError,
  projects,
  clientOptions,
  customModels,
  discoveredClients,
  backends,
  onChangeDraft,
  onToggleProject,
  onClearNameError,
  onRestoreDraft,
  onDiscardDraft,
  onReloadExternal,
  onSave,
  onClone,
  onDelete,
  onResetBuiltin,
  onRefresh,
}: WorkflowEditorFormProps) {
  const { tx, clientLabel } = useI18n();

  const [projectDropdownOpen, setProjectDropdownOpen] = useState(false);
  const [templateDropdownOpen, setTemplateDropdownOpen] = useState(false);
  const [expandedSubagents, setExpandedSubagents] = useState<Set<number>>(() => new Set());
  const [rulesExpanded, setRulesExpanded] = useState(false);
  const nameErrorId = useId();
  const projectOptionsId = useId();
  const rulesId = useId();
  const subagentContentId = useId();
  const projectDropdownRef = useRef<HTMLDivElement | null>(null);
  const projectTriggerRef = useRef<HTMLButtonElement | null>(null);
  const templateDropdownRef = useRef<HTMLDivElement | null>(null);
  const templateTriggerRef = useRef<HTMLButtonElement | null>(null);

  // Reset collapsible states and popover whenever switching workflows
  const workflowSelectionKey = isNew ? '__new__' : (draft.id ?? '__none__');
  useEffect(() => {
    setExpandedSubagents(new Set());
    setRulesExpanded(false);
    setProjectDropdownOpen(false);
    setTemplateDropdownOpen(false);
  }, [workflowSelectionKey]);

  // Close dropdowns on outside click.
  useEffect(() => {
    if (!projectDropdownOpen && !templateDropdownOpen) return;

    const handleMouseDown = (event: MouseEvent) => {
      if (
        projectDropdownOpen &&
        projectDropdownRef.current &&
        !projectDropdownRef.current.contains(event.target as Node)
      ) {
        setProjectDropdownOpen(false);
      }
      if (
        templateDropdownOpen &&
        templateDropdownRef.current &&
        !templateDropdownRef.current.contains(event.target as Node)
      ) {
        setTemplateDropdownOpen(false);
      }
    };
    document.addEventListener('mousedown', handleMouseDown);
    return () => {
      document.removeEventListener('mousedown', handleMouseDown);
    };
  }, [projectDropdownOpen, templateDropdownOpen]);

  const activeDiscoveredClient = useMemo(
    () =>
      discoveredClients.find(
        (d) =>
          d.clientId.trim().toLowerCase() === draft.planner.client_id.trim().toLowerCase(),
      ) ?? null,
    [discoveredClients, draft.planner.client_id],
  );

  const plannerModels = useMemo(
    () =>
      buildSelectableModels(
        draft.planner.client_id,
        customModels,
        discoveredClients,
        backends,
        draft.planner.model_id,
      ),
    [
      backends,
      customModels,
      discoveredClients,
      draft.planner.client_id,
      draft.planner.model_id,
    ],
  );
  const plannerEfforts = buildEffortOptions(draft.planner.reasoning_effort);
  const slashCmd = formatWorkflowSlashCommand(draft);

  const boundProjects = useMemo(
    () => projects.filter((p) => draft.bound_project_ids.includes(p.id)),
    [projects, draft.bound_project_ids],
  );

  const projectDropdownLabel = useMemo(() => {
    const count = draft.bound_project_ids.length;
    if (count === 0) {
      return tx('选择适用项目', 'Select projects');
    }
    if (count === 1 && boundProjects[0]) {
      return tx(
        `已绑 1 项 · ${truncateLabel(boundProjects[0].name, 10)}`,
        `1 bound · ${truncateLabel(boundProjects[0].name, 12)}`,
      );
    }
    return tx(`已绑 ${count} 个项目`, `${count} projects bound`);
  }, [boundProjects, draft.bound_project_ids.length, tx]);

  const projectDropdownTitle = useMemo(() => {
    if (boundProjects.length > 0) {
      return boundProjects.map((p) => p.name).join('、');
    }
    if (draft.bound_project_ids.length > 0) {
      return tx(`已绑定 ${draft.bound_project_ids.length} 个项目`, `${draft.bound_project_ids.length} bound`);
    }
    return tx('点击选择适用项目（支持多选）', 'Select projects for this workflow');
  }, [boundProjects, draft.bound_project_ids.length, tx]);

  const allSubagentsExpanded =
    draft.subagents.length > 0 && expandedSubagents.size >= draft.subagents.length;

  const handleToggleAllSubagents = () => {
    if (allSubagentsExpanded) {
      setExpandedSubagents(new Set());
    } else {
      setExpandedSubagents(new Set(draft.subagents.map((_, idx) => idx)));
    }
  };

  const handleToggleSubagent = (idx: number) => {
    setExpandedSubagents((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) next.delete(idx);
      else next.add(idx);
      return next;
    });
  };

  const handleAddSubagent = () => {
    const newIdx = draft.subagents.length;
    onChangeDraft((prev) => ({
      ...prev,
      subagents: [
        ...prev.subagents,
        {
          name: '',
          responsibility: '',
          is_readonly: false,
          client_id: prev.planner.client_id || 'codex',
          model_id: '',
          reasoning_effort: 'high',
          custom_params: '',
        },
      ],
    }));
    setExpandedSubagents((prev) => {
      const next = new Set(prev);
      next.add(newIdx);
      return next;
    });
  };

  const handleUpdateSubagent = (idx: number, patch: Partial<SubagentDraft>) => {
    onChangeDraft((prev) => ({
      ...prev,
      subagents: prev.subagents.map((s, i) => (i === idx ? { ...s, ...patch } : s)),
    }));
  };

  const handleMoveSubagent = (idx: number, dir: -1 | 1) => {
    const target = idx + dir;
    if (target < 0 || target >= draft.subagents.length) return;
    onChangeDraft((prev) => {
      const t = idx + dir;
      if (t < 0 || t >= prev.subagents.length) return prev;
      const next = [...prev.subagents];
      const [item] = next.splice(idx, 1);
      next.splice(t, 0, item);
      return { ...prev, subagents: next };
    });
    setExpandedSubagents((prev) => {
      const next = new Set(prev);
      const hadIdx = prev.has(idx);
      const hadTarget = prev.has(target);
      if (hadTarget) next.add(idx);
      else next.delete(idx);
      if (hadIdx) next.add(target);
      else next.delete(target);
      return next;
    });
  };

  const handleRemoveSubagent = (idx: number) => {
    const removed = draft.subagents[idx];
    if (!removed) return;
    const wasExpanded = expandedSubagents.has(idx);
    onChangeDraft((prev) => ({
      ...prev,
      subagents: prev.subagents.filter((_, i) => i !== idx),
    }));
    setExpandedSubagents((prev) => {
      const next = new Set<number>();
      for (const i of prev) {
        if (i < idx) next.add(i);
        else if (i > idx) next.add(i - 1);
      }
      return next;
    });
    const label = removed.name.trim() || tx(`子代理 #${idx + 1}`, `Subagent #${idx + 1}`);
    toast(tx(`已移除子代理「${truncateLabel(label, 20)}」`, `Removed "${truncateLabel(label, 20)}"`), {
      duration: 5000,
      action: {
        label: tx('撤销', 'Undo'),
        onClick: () => {
          onChangeDraft((prev) => {
            const insertAt = Math.min(idx, prev.subagents.length);
            const next = [...prev.subagents];
            next.splice(insertAt, 0, removed);
            return { ...prev, subagents: next };
          });
          if (wasExpanded) {
            setExpandedSubagents((prev) => {
              const next = new Set<number>();
              for (const i of prev) {
                next.add(i >= idx ? i + 1 : i);
              }
              next.add(idx);
              return next;
            });
          }
        },
      },
    });
  };

  const rulesSummary = useMemo(() => {
    const lines = draft.execution_rules
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter(Boolean);
    return {
      count: lines.length,
      preview: lines[0] ?? '',
    };
  }, [draft.execution_rules]);

  const canClearEditor = Boolean(
    draft.name.trim() ||
      draft.description.trim() ||
      draft.planner.responsibility.trim() ||
      draft.subagents.length > 0 ||
      draft.execution_rules.trim(),
  );

  const handleClearEditor = () => {
    if (!canClearEditor) return;
    const prevSnapshot: WorkflowDraft = {
      ...draft,
      planner: { ...draft.planner },
      subagents: draft.subagents.map((s) => ({ ...s })),
      bound_project_ids: [...draft.bound_project_ids],
      synced_clients: [...draft.synced_clients],
    };
    const prevExpanded = new Set(expandedSubagents);
    onChangeDraft((prev) => ({
      ...prev,
      name: '',
      description: '',
      planner: {
        ...prev.planner,
        responsibility: '',
      },
      subagents: [],
      execution_rules: '',
    }));
    onClearNameError();
    setExpandedSubagents(new Set());
    toast(tx('已清空当前工作流表单', 'Cleared workflow editor'), {
      duration: 5000,
      action: {
        label: tx('撤销', 'Undo'),
        onClick: () => {
          onChangeDraft(() => prevSnapshot);
          setExpandedSubagents(prevExpanded);
        },
      },
    });
  };

  return (
    <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3.5 space-y-3 min-w-0">
      {/* Header Action Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[#EEF2F7] pb-2.5">
        <div className="flex flex-wrap items-center gap-1.5 min-w-0">
          <h2 className="text-[14.5px] font-semibold text-[#0F172A]">
            {isNew ? tx('新建工作流', 'New Workflow') : tx('工作流配置', 'Workflow Editor')}
          </h2>
          <span
            data-testid="workflow-slash-badge"
            title={slashCmd}
            className="max-w-[200px] truncate rounded-md border border-[#CBD5E1] bg-[#F8FAFC] px-2 py-0.5 font-mono text-[11px] font-semibold text-[#1E293B]"
          >
            {slashCmd}
          </span>
          {draft.is_builtin && (
            <span className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2 py-0.5 text-[10.5px] font-medium text-[#1D4ED8]">
              {tx('内置模板', 'Built-in')}
            </span>
          )}
          {isDirty && (
            <span
              data-testid="workflow-dirty-badge"
              className="inline-flex items-center gap-1.5 rounded-full border border-[#FCD34D] bg-[#FFFBEB] px-2 py-0.5 text-[10.5px] font-medium text-[#92400E]"
            >
              <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[#F59E0B]" />
              <span>{tx('未保存', 'Unsaved')}</span>
            </span>
          )}
          {isDirty && onDiscardDraft && (
            <Button
              size="xs"
              variant="ghost"
              data-testid="workflow-discard-draft-btn"
              onClick={onDiscardDraft}
            >
              {tx('放弃改动', 'Discard')}
            </Button>
          )}
          {hasRecoverableDraft && !isDirty && onRestoreDraft && (
            <Button
              size="xs"
              variant="subtle"
              data-testid="workflow-restore-draft-btn"
              onClick={onRestoreDraft}
            >
              {tx('恢复草稿', 'Restore Draft')}
            </Button>
          )}
          {externalUpdatePending && onReloadExternal && (
            <Button
              size="xs"
              variant="subtle"
              data-testid="workflow-external-update-pill"
              onClick={onReloadExternal}
              className="border-[#FCD34D] bg-[#FFFBEB] text-[#92400E]"
            >
              {tx('外部已更新 · 重新加载', 'Updated · Reload')}
            </Button>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <div
            ref={templateDropdownRef}
            className="relative"
            onKeyDown={(event) => {
              if (event.key !== 'Escape' || !templateDropdownOpen) return;
              event.preventDefault();
              event.stopPropagation();
              setTemplateDropdownOpen(false);
              templateTriggerRef.current?.focus();
            }}
          >
            <Button
              ref={templateTriggerRef}
              size="xs"
              variant="secondary"
              data-testid="workflow-template-picker-btn"
              aria-expanded={templateDropdownOpen}
              onClick={() => setTemplateDropdownOpen((v) => !v)}
            >
              <span>{tx('模板一键填写', 'Fill Template')}</span>
              <ChevronDown className="h-3.5 w-3.5 shrink-0" />
            </Button>
            {templateDropdownOpen && (
              <div
                data-testid="workflow-template-picker-menu"
                className="absolute right-0 top-full z-40 mt-1 w-80 rounded-xl border border-[#CBD5E1] bg-white p-1.5 shadow-xl space-y-1"
              >
                <div className="px-2 py-1 text-[10.5px] font-semibold text-[#64748B]">
                  {tx('选择模板后自动填入名称、职责与子代理', 'Auto-fill workflow structure & subagents')}
                </div>
                {WORKFLOW_TEMPLATES.map((tpl) => (
                  <button
                    key={tpl.id}
                    type="button"
                    data-testid={`workflow-template-opt-${tpl.id}`}
                    onClick={() => {
                      onChangeDraft((prev) =>
                        applyTemplateToDraft(tpl, prev, prev.planner.client_id || 'codex'),
                      );
                      onClearNameError();
                      setExpandedSubagents(new Set([0]));
                      setTemplateDropdownOpen(false);
                      toast.success(
                        tx(`已填入模板「${tpl.name}」`, `Applied template "${tpl.labelEn}"`),
                      );
                    }}
                    className="w-full rounded-lg px-2 py-1.5 text-left hover:bg-[#F8FAFC] transition-colors"
                  >
                    <div className="text-[12px] font-semibold text-[#0F172A]">
                      {tx(tpl.labelZh, tpl.labelEn)}
                    </div>
                    <div className="mt-0.5 text-[10.5px] leading-snug text-[#64748B]">
                      {tx(tpl.summaryZh, tpl.summaryEn)}
                    </div>
                  </button>
                ))}
              </div>
            )}
          </div>
          <Button
            size="xs"
            variant="ghost"
            data-testid="workflow-clear-editor-btn"
            disabled={!canClearEditor}
            leadingIcon={<RotateCcw className="h-3.5 w-3.5" />}
            onClick={handleClearEditor}
            title={tx(
              '清空名称、简述、规划者职责、子代理和执行规则（保留主控客户端）',
              'Clear name, summary, planner prompt, subagents, and rules (keeps lead client)',
            )}
          >
            {tx('清空', 'Clear')}
          </Button>
          <Button
            size="xs"
            variant="primary"
            data-testid="workflow-save-btn"
            loading={saving}
            leadingIcon={<Save className="h-3.5 w-3.5" />}
            onClick={onSave}
          >
            {tx('保存工作流', 'Save')}
          </Button>
          {!isNew && draft.id && (
            <Button
              size="xs"
              variant="secondary"
              data-testid="workflow-clone-btn"
              loading={cloning}
              leadingIcon={<Copy className="h-3.5 w-3.5" />}
              onClick={onClone}
            >
              {tx('复制', 'Clone')}
            </Button>
          )}
          {!isNew && draft.is_builtin && (
            <Button
              size="xs"
              variant="subtle"
              data-testid="workflow-reset-builtin-btn"
              loading={resetting}
              leadingIcon={<RotateCcw className="h-3.5 w-3.5" />}
              onClick={onResetBuiltin}
            >
              {tx('恢复默认模板', 'Reset')}
            </Button>
          )}
          {!isNew && draft.id && (
            <Button
              size="xs"
              variant="danger"
              data-testid="workflow-delete-btn"
              loading={deleting}
              disabled={draft.is_builtin}
              title={
                draft.is_builtin
                  ? tx('内置模板受保护，不可删除', 'Built-in template cannot be deleted')
                  : tx('删除此工作流', 'Delete workflow')
              }
              leadingIcon={<Trash2 className="h-3.5 w-3.5" />}
              onClick={onDelete}
            >
              {tx('删除', 'Delete')}
            </Button>
          )}
          <Button
            size="xs"
            variant="ghost"
            data-testid="workflow-refresh-btn"
            loading={refreshing}
            leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
            onClick={onRefresh}
          >
            {tx('刷新探测', 'Refresh')}
          </Button>
        </div>
      </div>

      {/* Basic Name & Description */}
      <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2">
        <label className="block space-y-1 min-w-0">
          <span className="text-[11.5px] font-semibold text-[#334155]">
            {tx('工作流名称', 'Workflow Name')} <span className="text-[#BE123C]">*</span>
          </span>
          <input
            type="text"
            name="name"
            required
            aria-invalid={Boolean(nameError)}
            aria-describedby={nameError ? nameErrorId : undefined}
            data-testid="workflow-name-input"
            value={draft.name}
            onChange={(e) => {
              onChangeDraft((prev) => ({ ...prev, name: e.target.value }));
              if (nameError) onClearNameError();
            }}
            placeholder={tx('例如：全栈开发与双端复核流程', 'e.g. Fullstack + Cross-Model Review')}
            className="wf-input"
          />
          {nameError && (
            <span
              id={nameErrorId}
              role="alert"
              data-testid="workflow-name-error"
              className="flex items-start gap-1.5 text-[12px] font-medium text-[var(--wf-field-error)]"
            >
              <CircleAlert aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
              <span>{nameError}</span>
            </span>
          )}
        </label>

        <label className="block space-y-1 min-w-0">
          <span className="text-[11.5px] font-semibold text-[#334155]">
            {tx('用途简述', 'Description')}
          </span>
          <input
            type="text"
            name="description"
            data-testid="workflow-desc-input"
            value={draft.description}
            onChange={(e) =>
              onChangeDraft((prev) => ({ ...prev, description: e.target.value }))
            }
            placeholder={tx('一句话说明这套工作流适合什么开发场景', 'When to use this workflow')}
            className="wf-input"
          />
        </label>
      </div>

      {/* Planner Config + Inline Bound Projects Slot */}
      <div className="rounded-xl border border-[#DCE4F0] bg-[#FAFBFD] p-3 space-y-2.5">
        <div className="flex flex-wrap items-baseline justify-between gap-1.5">
          <h3 className="text-[13px] font-semibold text-[#0F172A]">
            {tx('整体规划者（主控）', 'Planner Configuration')}
          </h3>
          <span className="text-[11px] text-[#64748B]">
            {tx(
              '负责拆解任务、调度子代理、验证交付结果并统筹收尾合并。',
              'Task planning, subagent coordination, and final verification.',
            )}
          </span>
        </div>

        <div className="grid grid-cols-1 gap-2.5 md:grid-cols-4">
          <label className="block space-y-1 min-w-0">
            <span className="text-[11.5px] font-medium text-[#475569]">
              {tx('使用客户端', 'Client')}
            </span>
            <select
              data-testid="planner-client-select"
              value={draft.planner.client_id}
              onChange={(e) => {
                const nextClientId = e.target.value;
                const allowedModelIds = new Set(
                  buildSelectableModels(
                    nextClientId,
                    customModels,
                    discoveredClients,
                    backends,
                    '',
                  ).map((m) => m.id),
                );
                onChangeDraft((prev) => {
                  const switched = prev.planner.client_id !== nextClientId;
                  return {
                    ...prev,
                    planner: {
                      ...prev.planner,
                      client_id: nextClientId,
                      model_id:
                        switched &&
                        prev.planner.model_id &&
                        !allowedModelIds.has(prev.planner.model_id)
                          ? ''
                          : prev.planner.model_id,
                    },
                    subagents: prev.subagents.map((s) => ({
                      ...s,
                      client_id: nextClientId,
                      model_id:
                        switched && s.model_id && !allowedModelIds.has(s.model_id)
                          ? ''
                          : s.model_id,
                    })),
                  };
                });
              }}
              className="wf-input"
            >
              {clientOptions.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.label}
                  {c.installed ? ' ✓' : ''}
                </option>
              ))}
            </select>
          </label>

          <div className="space-y-1 min-w-0">
            <span className="block text-[11.5px] font-medium text-[#475569]">
              {tx('使用模型', 'Model')}
            </span>
            <WorkflowModelSelect
              label={tx('规划者模型', 'Planner model')}
              value={draft.planner.model_id}
              options={plannerModels}
              onChange={(modelId) =>
                onChangeDraft((prev) => ({
                  ...prev,
                  planner: { ...prev.planner, model_id: modelId },
                }))
              }
              dataTestId="planner-model-select"
            />
          </div>

          <label className="block space-y-1 min-w-0">
            <span className="text-[11.5px] font-medium text-[#475569]">
              {tx('思考深度', 'Reasoning Effort')}
            </span>
            <select
              data-testid="planner-effort-select"
              value={draft.planner.reasoning_effort}
              onChange={(e) =>
                onChangeDraft((prev) => ({
                  ...prev,
                  planner: { ...prev.planner, reasoning_effort: e.target.value },
                }))
              }
              className="wf-input"
            >
              {plannerEfforts.map((eff) => (
                <option key={eff} value={eff}>
                  {eff}
                </option>
              ))}
            </select>
          </label>

          {/* Col 4: Inline Compact Multi-Select Bound Projects Dropdown */}
          <div
            ref={projectDropdownRef}
            className="relative space-y-1 min-w-0"
            onKeyDown={(event) => {
              if (event.key !== 'Escape' || !projectDropdownOpen) return;
              event.preventDefault();
              event.stopPropagation();
              setProjectDropdownOpen(false);
              projectTriggerRef.current?.focus();
            }}
            onBlur={(event) => {
              if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) {
                setProjectDropdownOpen(false);
              }
            }}
          >
            <span className="block text-[11.5px] font-medium text-[#475569]">
              {tx('适用项目绑定', 'Bound Projects')}
            </span>
            <Button
              ref={projectTriggerRef}
              data-testid="workflow-project-dropdown-btn"
              aria-expanded={projectDropdownOpen}
              aria-controls={projectDropdownOpen ? projectOptionsId : undefined}
              title={projectDropdownTitle}
              onClick={() => setProjectDropdownOpen((open) => !open)}
              className="w-full justify-between gap-1.5"
            >
              <span className="flex items-center gap-1.5 min-w-0">
                <FolderGit2 className="h-3.5 w-3.5 shrink-0 text-[#2563EB]" />
                <span className="truncate font-medium">{projectDropdownLabel}</span>
              </span>
              <ChevronDown
                className={`h-3.5 w-3.5 shrink-0 text-[#64748B] transition-transform ${
                  projectDropdownOpen ? 'rotate-180' : ''
                }`}
              />
            </Button>

            {projectDropdownOpen && (
              <div
                id={projectOptionsId}
                role="group"
                aria-label={tx('选择适用项目', 'Select projects')}
                data-testid="workflow-project-dropdown-menu"
                className="absolute left-0 top-full z-30 mt-1.5 w-full space-y-1.5 rounded-xl border border-[var(--wf-control-edge)] bg-[var(--wf-control-fill)] p-2 shadow-lg md:left-auto md:right-0 md:w-[270px]"
              >
                <div className="flex items-center justify-between gap-2 border-b border-[#EEF2F7] pb-1.5 px-1">
                  <span className="text-[11px] font-semibold text-[#0F172A]">
                    {tx('选择适用项目（可多选）', 'Select Projects')}
                  </span>
                  <span className="rounded bg-[#F1F5F9] px-1.5 py-0.2 text-[10px] font-medium text-[#475569] tabular-nums">
                    {tx(`已选 ${draft.bound_project_ids.length}`, `${draft.bound_project_ids.length}`)}
                  </span>
                </div>

                {projects.length === 0 ? (
                  <div className="rounded-lg border border-dashed border-[#CBD5E1] bg-[#FAFBFD] px-2.5 py-3 text-center text-[11.5px] text-[#64748B]">
                    {tx('暂无已追踪项目', 'No tracked projects')}
                  </div>
                ) : (
                  <div className="max-h-[210px] overflow-y-auto space-y-1 pr-0.5">
                    {projects.map((p) => {
                      const checked = draft.bound_project_ids.includes(p.id);
                      const clientTag =
                        p.latest_client_source && p.latest_client_source !== 'cindy'
                          ? clientLabel(p.latest_client_source, p.client_label)
                          : p.client_label?.trim();
                      return (
                        <label
                          key={p.id}
                          className={`flex min-h-9 cursor-pointer items-center justify-between gap-2 rounded-lg border px-2 py-1.5 text-[12px] select-none ${
                            checked
                              ? 'border-[var(--wf-control-selected-edge)] bg-[var(--wf-control-selected)] text-[var(--wf-control-selected-ink)]'
                              : 'border-transparent text-[var(--ink-primary)] hover:bg-[var(--wf-control-hover)]'
                          }`}
                        >
                          <span className="flex items-center gap-2 min-w-0 flex-1">
                            <input
                              type="checkbox"
                              data-testid={`workflow-project-toggle-${p.id}`}
                              checked={checked}
                              onChange={() => void onToggleProject(p.id)}
                              className="size-4 shrink-0 accent-[var(--wf-control-blue)]"
                            />
                            <span className="truncate font-medium" title={p.name}>
                              {p.name}
                            </span>
                          </span>
                          {clientTag && (
                            <span className="shrink-0 rounded bg-white border border-[#E2E8F0] px-1.5 py-0.2 text-[10px] text-[#64748B]">
                              {clientTag}
                            </span>
                          )}
                        </label>
                      );
                    })}
                  </div>
                )}
              </div>
            )}
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[#64748B]">
          <span>
            {activeDiscoveredClient && plannerModels.length > 0
              ? tx(
                  `当前主控客户端已探测 ${plannerModels.length} 个模型（来源：${
                    activeDiscoveredClient.runtimeSources?.join(' · ') || '本地配置'
                  }），所有子代理将统一继承该客户端与模型目录。`,
                  `Detected ${plannerModels.length} models (${
                    activeDiscoveredClient.runtimeSources?.join(' · ') || 'local config'
                  }); subagents inherit this client.`,
                )
              : tx(
                  '子代理统一继承整体规划者选择的客户端与该客户端模型目录。',
                  'All subagents inherit the planner client and its discovered model catalog.',
                )}
          </span>
        </div>

        <label className="block space-y-1">
          <span className="text-[11.5px] font-medium text-[#475569]">
            {tx('规划者职责说明', 'Planner Responsibility')}
          </span>
          <textarea
            rows={2}
            name="planner_responsibility"
            data-testid="planner-responsibility-input"
            value={draft.planner.responsibility}
            onChange={(e) =>
              onChangeDraft((prev) => ({
                ...prev,
                planner: { ...prev.planner, responsibility: e.target.value },
              }))
            }
            placeholder={tx('说明规划者负责拆解哪些步骤、如何分配隔离分支与验收标准…', 'Describe planner duties...')}
            className="wf-input"
          />
        </label>
      </div>

      {/* Collapsible Subagents Builder */}
      <div className="space-y-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5 min-w-0">
            <h3 className="text-[13px] font-semibold text-[#0F172A]">
              {tx('子代理分工设置', 'Subagents')}
            </h3>
            <span className="rounded-full bg-[#F1F5F9] px-2 py-0.2 text-[11px] font-medium text-[#475569] tabular-nums">
              {draft.subagents.length}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {draft.subagents.length > 0 && (
              <Button
                size="xs"
                variant="ghost"
                data-testid="subagent-expand-all-btn"
                leadingIcon={
                  allSubagentsExpanded ? (
                    <ChevronsDownUp className="h-3.5 w-3.5" />
                  ) : (
                    <ChevronsUpDown className="h-3.5 w-3.5" />
                  )
                }
                onClick={handleToggleAllSubagents}
              >
                {allSubagentsExpanded
                  ? tx('全部收起', 'Collapse All')
                  : tx('全部展开', 'Expand All')}
              </Button>
            )}
            <Button
              size="xs"
              variant="secondary"
              data-testid="subagent-add-btn"
              leadingIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={handleAddSubagent}
            >
              {tx('添加子代理', 'Add Subagent')}
            </Button>
          </div>
        </div>

        {draft.subagents.length === 0 ? (
          <div className="rounded-xl border border-dashed border-[#CBD5E1] bg-[#FAFBFD] p-3 text-center text-[12px] text-[#64748B]">
            {tx('尚未添加子代理，点击上方「添加子代理」配置执行与审核角色。', 'No subagents yet. Click Add Subagent.')}
          </div>
        ) : (
          <div className="space-y-1.5">
            {draft.subagents.map((sub, idx) => {
              const isExpanded = expandedSubagents.has(idx);
              const subModels = buildSelectableModels(
                draft.planner.client_id,
                customModels,
                discoveredClients,
                backends,
                sub.model_id,
              );
              const subEfforts = buildEffortOptions(sub.reasoning_effort);
              const displayName = sub.name.trim()
                ? truncateLabel(sub.name.trim(), 24)
                : tx('未命名子代理', 'Untitled Subagent');
              const modelDisplay = sub.model_id.trim() || tx('默认模型', 'Default');

              return (
                <div
                  key={sub.id ?? `new-${idx}`}
                  data-testid={`subagent-card-${idx}`}
                  className="rounded-xl border border-[#DCE4F0] bg-[#FAFBFD] min-w-0"
                >
                  {/* Collapsed / Always-visible Accordion Header */}
                  <div
                    onClick={() => handleToggleSubagent(idx)}
                    className="flex flex-wrap items-center justify-between gap-2 px-2.5 py-2 cursor-pointer select-none min-w-0"
                  >
                    <div className="flex flex-wrap items-center gap-1.5 min-w-0 flex-1">
                      <Button
                        size="xs"
                        variant="ghost"
                        data-testid={`subagent-toggle-${idx}`}
                        aria-expanded={isExpanded}
                        aria-controls={isExpanded ? `${subagentContentId}-${idx}` : undefined}
                        title={sub.name.trim() || tx('展开或收起子代理配置', 'Toggle subagent details')}
                        onClick={(e) => {
                          e.stopPropagation();
                          handleToggleSubagent(idx);
                        }}
                        className="min-w-0 justify-start text-left"
                      >
                        {isExpanded ? (
                          <ChevronDown className="h-3.5 w-3.5 shrink-0 text-[#475569]" />
                        ) : (
                          <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[#475569]" />
                        )}
                        <span className="rounded bg-[#0F172A] px-1.5 py-0.2 font-mono text-[10px] font-semibold text-white shrink-0">
                          #{idx + 1}
                        </span>
                        <span className="truncate">{displayName}</span>
                      </Button>

                      {/* Summary metadata chips (client inherited from planner) */}
                      <span
                        title={modelDisplay}
                        className="max-w-[160px] truncate rounded border border-[#E2E8F0] bg-white px-1.5 py-0.2 font-mono text-[10.5px] text-[#475569]"
                      >
                        {modelDisplay}
                      </span>
                      <span className="rounded border border-[#E2E8F0] bg-white px-1.5 py-0.2 text-[10.5px] text-[#64748B] shrink-0">
                        {sub.reasoning_effort || 'auto'}
                      </span>
                      {sub.is_readonly && (
                        <span className="inline-flex items-center gap-0.5 rounded border border-[#A7F3D0] bg-[#ECFDF5] px-1.5 py-0.2 text-[10.5px] font-medium text-[#047857] shrink-0">
                          <ShieldCheck className="h-3 w-3 shrink-0" />
                          <span>{tx('只读', 'Read-only')}</span>
                        </span>
                      )}
                    </div>

                    <div
                      className="flex items-center gap-1 shrink-0"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <IconButton
                        size="xs"
                        data-testid={`subagent-up-${idx}`}
                        disabled={idx === 0}
                        label={tx('上移', 'Move up')}
                        icon={<ArrowUp />}
                        onClick={() => handleMoveSubagent(idx, -1)}
                      />
                      <IconButton
                        size="xs"
                        data-testid={`subagent-down-${idx}`}
                        disabled={idx === draft.subagents.length - 1}
                        label={tx('下移', 'Move down')}
                        icon={<ArrowDown />}
                        onClick={() => handleMoveSubagent(idx, 1)}
                      />
                      <Button
                        size="xs"
                        variant="danger"
                        data-testid={`subagent-remove-${idx}`}
                        onClick={() => handleRemoveSubagent(idx)}
                      >
                        {tx('移除', 'Remove')}
                      </Button>
                    </div>
                  </div>

                  {/* Expanded Body */}
                  {isExpanded && (
                    <div id={`${subagentContentId}-${idx}`} className="border-t border-[#E3E8F0] bg-white rounded-b-xl px-3 py-2.5 space-y-2.5">
                      {/* Row 1: Name + Read-only */}
                      <div className="flex flex-wrap items-center gap-2">
                        <input
                          type="text"
                          aria-label={tx('子代理名称', 'Subagent name')}
                          data-testid={`subagent-name-${idx}`}
                          value={sub.name}
                          onChange={(e) =>
                            handleUpdateSubagent(idx, { name: e.target.value })
                          }
                          placeholder={tx('子代理名称（如：前端只读复核）', 'Subagent name')}
                          className="wf-input min-w-[min(100%,10rem)] flex-1"
                        />
                        <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[#E2E8F0] bg-[#FAFBFD] px-2.5 py-1 text-[11.5px] text-[#334155] select-none shrink-0">
                          <input
                            type="checkbox"
                            data-testid={`subagent-readonly-${idx}`}
                            checked={sub.is_readonly}
                            onChange={(e) =>
                              handleUpdateSubagent(idx, { is_readonly: e.target.checked })
                            }
                            className="size-4 shrink-0 accent-[var(--wf-control-blue)]"
                          />
                          <ShieldCheck className="h-3.5 w-3.5 text-[#059669] shrink-0" />
                          <span>{tx('只读检查不改代码', 'Read-only')}</span>
                        </label>
                      </div>

                      {/* Row 2: Model | Reasoning Effort (Client inherited from planner) */}
                      <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
                        <div className="space-y-1 min-w-0">
                          <span className="block text-[11px] font-medium text-[#475569]">
                            {tx('使用模型', 'Model')}
                          </span>
                          <WorkflowModelSelect
                            compact
                            label={tx('子代理模型', 'Subagent model')}
                            value={sub.model_id}
                            options={subModels}
                            onChange={(modelId) =>
                              handleUpdateSubagent(idx, {
                                client_id: draft.planner.client_id,
                                model_id: modelId,
                              })
                            }
                            dataTestId={`subagent-model-${idx}`}
                          />
                        </div>

                        <label className="block space-y-1 min-w-0">
                          <span className="text-[11px] font-medium text-[#475569]">
                            {tx('思考深度', 'Reasoning')}
                          </span>
                          <select
                            data-testid={`subagent-effort-${idx}`}
                            value={sub.reasoning_effort}
                            onChange={(e) =>
                              handleUpdateSubagent(idx, {
                                client_id: draft.planner.client_id,
                                reasoning_effort: e.target.value,
                              })
                            }
                            className="wf-input"
                          >
                            {subEfforts.map((eff) => (
                              <option key={eff} value={eff}>
                                {eff}
                              </option>
                            ))}
                          </select>
                        </label>
                      </div>

                      {/* Row 3: Responsibility */}
                      <label className="block space-y-1">
                        <span className="text-[11px] font-medium text-[#475569]">
                          {tx('具体负责内容', 'Responsibility')}
                        </span>
                        <textarea
                          rows={2}
                          data-testid={`subagent-responsibility-${idx}`}
                          value={sub.responsibility}
                          onChange={(e) =>
                            handleUpdateSubagent(idx, { responsibility: e.target.value })
                          }
                          placeholder={tx('描述这个子代理具体干什么、交付什么证据…', 'What this subagent does...')}
                          className="wf-input"
                        />
                      </label>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Collapsible Execution Rules Checklist */}
      <div className="rounded-xl border border-[#DCE4F0] bg-[#FAFBFD] min-w-0">
        <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
          <div className="flex items-center gap-2 min-w-0 flex-1">
            <span className="text-[12.5px] font-semibold text-[#0F172A] shrink-0">
              {tx('工作流执行规则与协同要求', 'Execution Rules')}
            </span>
            <span className="rounded bg-white border border-[#E2E8F0] px-1.5 py-0.2 text-[10.5px] text-[#64748B] tabular-nums shrink-0">
              {tx(`${rulesSummary.count} 行`, `${rulesSummary.count} lines`)}
            </span>
            {!rulesExpanded && rulesSummary.preview && (
              <span
                className="hidden sm:inline truncate text-[11px] text-[#64748B] min-w-0"
                title={rulesSummary.preview}
              >
                {rulesSummary.preview}
              </span>
            )}
          </div>
          <Button
            size="xs"
            variant="ghost"
            data-testid="workflow-rules-toggle"
            aria-expanded={rulesExpanded}
            aria-controls={rulesExpanded ? rulesId : undefined}
            leadingIcon={
              rulesExpanded ? (
                <ChevronDown className="h-3.5 w-3.5" />
              ) : (
                <ChevronRight className="h-3.5 w-3.5" />
              )
            }
            onClick={() => setRulesExpanded((v) => !v)}
          >
            {rulesExpanded ? tx('收起', 'Collapse') : tx('展开编辑', 'Edit Rules')}
          </Button>
        </div>

        {rulesExpanded && (
          <div id={rulesId} className="border-t border-[#E3E8F0] bg-white rounded-b-xl p-3 space-y-1.5">
            <div className="text-[11px] text-[#64748B]">
              {tx(
                '同步到客户端时会自动带上这些协同规则。',
                'Included automatically when synced to clients.',
              )}
            </div>
            <textarea
              rows={5}
              name="execution_rules"
              aria-label={tx('工作流执行规则', 'Workflow execution rules')}
              data-testid="workflow-rules-input"
              value={draft.execution_rules}
              onChange={(e) =>
                onChangeDraft((prev) => ({ ...prev, execution_rules: e.target.value }))
              }
              placeholder={tx(
                '例如：先提交计划到主分支；在隔离工作副本和临时分支开发；交付附实测命令与结果…',
                'e.g. Commit plan to main; develop in isolated worktrees; attach test evidence...',
              )}
              className="wf-input leading-relaxed"
            />
          </div>
        )}
      </div>
    </div>
  );
}
