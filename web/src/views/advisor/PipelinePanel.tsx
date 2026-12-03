import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { advisorApi } from '../../api/advisor';
import { subscribeWorkflowSse, workflowsApi } from '../../api/workflows';
import { ViewSkeleton } from '../../components/ui/Skeleton';
import { useI18n } from '../../i18n';
import type {
  AdvisorBackendDto,
  CustomClientEntry,
  CustomModelEntry,
  ProjectDto,
  WorkflowConfig,
  WorkflowDiscoveredClientDto,
} from '../../types/api';
import { WorkflowBindSyncLaunchPanel } from './workflows/WorkflowBindSyncLaunchPanel';
import { WorkflowEditorForm } from './workflows/WorkflowEditorForm';
import {
  buildClientOptions,
  draftToCreateRequest,
  draftToUpdateRequest,
  emptyWorkflowDraft,
  formatWorkflowSlashCommand,
  workflowToDraft,
  type WorkflowDraft,
} from './workflows/workflowHelpers';
import { WorkflowListSidebar } from './workflows/WorkflowListSidebar';

interface PipelinePanelProps {
  projects: ProjectDto[];
  backends: AdvisorBackendDto[];
  onRefreshBackends?: () => Promise<void> | void;
  onNotice: (msg: string) => void;
}

export function PipelinePanel({
  projects,
  backends,
  onRefreshBackends,
  onNotice,
}: PipelinePanelProps) {
  const { tx } = useI18n();

  const [workflows, setWorkflows] = useState<WorkflowConfig[]>([]);
  const [customModels, setCustomModels] = useState<CustomModelEntry[]>([]);
  const [customClients, setCustomClients] = useState<CustomClientEntry[]>([]);
  const [discoveredClients, setDiscoveredClients] = useState<WorkflowDiscoveredClientDto[]>([]);

  const [activeWorkflowId, setActiveWorkflowId] = useState<string | null>(null);
  const [isCreatingNew, setIsCreatingNew] = useState(false);
  const [draft, setDraft] = useState<WorkflowDraft>(() => emptyWorkflowDraft());
  const [nameError, setNameError] = useState<string | null>(null);

  const [initialLoading, setInitialLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [cloning, setCloning] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [resetting, setResetting] = useState(false);

  const activeIdRef = useRef<string | null>(null);
  const isCreatingRef = useRef(false);
  const dirtyRef = useRef(false);
  activeIdRef.current = activeWorkflowId;
  isCreatingRef.current = isCreatingNew;

  const handleChangeDraft = useCallback(
    (updater: (prev: WorkflowDraft) => WorkflowDraft) => {
      dirtyRef.current = true;
      setDraft(updater);
    },
    [],
  );

  const applyWorkflowsList = useCallback((wfList: WorkflowConfig[], preferredId?: string | null) => {
    setWorkflows(wfList);

    if (isCreatingRef.current && !preferredId) {
      return;
    }

    const currentId = preferredId ?? activeIdRef.current;
    const picked =
      (currentId ? wfList.find((w) => w.id === currentId) : undefined) ?? wfList[0] ?? null;
    if (picked) {
      const sameActiveWorkflow = !preferredId && activeIdRef.current === picked.id;
      if (sameActiveWorkflow && dirtyRef.current) {
        setIsCreatingNew(false);
        setActiveWorkflowId(picked.id);
        setDraft((prev) => ({
          ...prev,
          is_builtin: picked.is_builtin,
          command_slug: picked.command_slug ?? prev.command_slug,
          bound_project_ids: [...(picked.bound_project_ids ?? [])],
          synced_clients: [...(picked.synced_clients ?? [])],
        }));
      } else {
        dirtyRef.current = false;
        setIsCreatingNew(false);
        setActiveWorkflowId(picked.id);
        setDraft(workflowToDraft(picked));
      }
    } else {
      dirtyRef.current = false;
      setActiveWorkflowId(null);
      setDraft(emptyWorkflowDraft());
    }
  }, []);

  const loadAll = useCallback(async (preferredId?: string | null) => {
    const [wfList, models, clients, discovered] = await Promise.all([
      workflowsApi.list(),
      workflowsApi.listCustomModels().catch((): CustomModelEntry[] => []),
      workflowsApi.listCustomClients().catch((): CustomClientEntry[] => []),
      advisorApi.discoverWorkflowClients().catch((): WorkflowDiscoveredClientDto[] => []),
    ]);
    setCustomModels(models);
    setCustomClients(clients);
    setDiscoveredClients(discovered);
    applyWorkflowsList(wfList, preferredId);
    setInitialLoading(false);
  }, [applyWorkflowsList]);

  useEffect(() => {
    let active = true;
    void loadAll()
      .catch((err) => {
        if (active) {
          toast.error(err instanceof Error ? err.message : tx('加载工作流失败', 'Failed to load workflows'));
        }
      })
      .finally(() => {
        if (active) setInitialLoading(false);
      });

    const unsubSse = subscribeWorkflowSse({
      onWorkflowUpdated: () => {
        void loadAll().catch(() => undefined);
      },
      onRegistryUpdated: () => {
        void Promise.all([
          workflowsApi.listCustomModels().catch((): CustomModelEntry[] => []),
          workflowsApi.listCustomClients().catch((): CustomClientEntry[] => []),
          advisorApi.discoverWorkflowClients().catch((): WorkflowDiscoveredClientDto[] => []),
        ]).then(([models, clients, discovered]) => {
          setCustomModels(models);
          setCustomClients(clients);
          setDiscoveredClients(discovered);
        });
      },
    });

    return () => {
      active = false;
      unsubSse();
    };
  }, [loadAll, tx]);

  const clientOptions = useMemo(() => {
    const extraIds = [
      draft.planner.client_id,
      ...draft.subagents.map((s) => s.client_id),
      ...draft.synced_clients,
    ];
    return buildClientOptions(discoveredClients, customClients, backends, extraIds);
  }, [
    backends,
    customClients,
    discoveredClients,
    draft.planner.client_id,
    draft.subagents,
    draft.synced_clients,
  ]);

  const activeSlashCommand = useMemo(() => formatWorkflowSlashCommand(draft), [draft]);

  const handleSelectWorkflow = (wf: WorkflowConfig) => {
    dirtyRef.current = false;
    setIsCreatingNew(false);
    setActiveWorkflowId(wf.id);
    setDraft(workflowToDraft(wf));
    setNameError(null);
  };

  const handleCreateNew = () => {
    dirtyRef.current = false;
    setIsCreatingNew(true);
    setActiveWorkflowId(null);
    setDraft(emptyWorkflowDraft(clientOptions[0]?.id || 'claude'));
    setNameError(null);
  };

  const handleSave = async () => {
    if (!draft.name.trim()) {
      const msg = tx('工作流名称不能为空', 'Workflow name cannot be empty');
      setNameError(msg);
      toast.error(msg);
      return;
    }
    setNameError(null);
    setSaving(true);
    try {
      if (isCreatingNew || !draft.id) {
        const created = await workflowsApi.create(draftToCreateRequest(draft));
        dirtyRef.current = false;
        setIsCreatingNew(false);
        setActiveWorkflowId(created.id);
        setDraft(workflowToDraft(created));
        await loadAll(created.id);
        onNotice(tx(`已创建工作流「${created.name}」`, `Created "${created.name}"`));
      } else {
        const updated = await workflowsApi.update(draft.id, draftToUpdateRequest(draft));
        dirtyRef.current = false;
        setDraft(workflowToDraft(updated));
        await loadAll(updated.id);
        onNotice(tx(`已保存工作流「${updated.name}」`, `Saved "${updated.name}"`));
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存工作流失败', 'Save workflow failed'));
    } finally {
      setSaving(false);
    }
  };

  const handleClone = async () => {
    if (!draft.id) return;
    setCloning(true);
    try {
      const cloned = await workflowsApi.clone(draft.id);
      dirtyRef.current = false;
      setIsCreatingNew(false);
      setActiveWorkflowId(cloned.id);
      setDraft(workflowToDraft(cloned));
      await loadAll(cloned.id);
      onNotice(tx(`已复制为「${cloned.name}」`, `Cloned to "${cloned.name}"`));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('复制工作流失败', 'Clone failed'));
    } finally {
      setCloning(false);
    }
  };

  const handleDelete = async () => {
    if (!draft.id || draft.is_builtin) return;
    const deletedId = draft.id;
    setDeleting(true);
    try {
      await workflowsApi.remove(deletedId);
      const remaining = workflows.filter((w) => w.id !== deletedId);
      const next = remaining[0] ?? null;
      dirtyRef.current = false;
      setIsCreatingNew(false);
      setActiveWorkflowId(next?.id ?? null);
      setDraft(next ? workflowToDraft(next) : emptyWorkflowDraft());
      await loadAll(next?.id ?? null);
      onNotice(tx('工作流已删除', 'Workflow deleted'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('删除工作流失败', 'Delete failed'));
    } finally {
      setDeleting(false);
    }
  };

  const handleResetBuiltin = async () => {
    if (!draft.id || !draft.is_builtin) return;
    setResetting(true);
    try {
      const restored = await workflowsApi.resetBuiltin(draft.id);
      dirtyRef.current = false;
      setDraft(workflowToDraft(restored));
      await loadAll(restored.id);
      onNotice(tx('已恢复默认参考模板', 'Restored default template'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('恢复模板失败', 'Reset failed'));
    } finally {
      setResetting(false);
    }
  };

  const handleToggleProject = async (projectId: string) => {
    const exists = draft.bound_project_ids.includes(projectId);
    const nextIds = exists
      ? draft.bound_project_ids.filter((id) => id !== projectId)
      : [...draft.bound_project_ids, projectId];

    if (isCreatingNew || !draft.id) {
      setDraft((prev) => ({ ...prev, bound_project_ids: nextIds }));
      return;
    }

    try {
      const updated = await workflowsApi.setProjects(draft.id, nextIds);
      setDraft((prev) => ({
        ...prev,
        bound_project_ids: updated.bound_project_ids,
      }));
      setWorkflows((prev) =>
        prev.map((w) => (w.id === updated.id ? updated : w)),
      );
      onNotice(
        exists
          ? tx('已取消项目绑定', 'Project unbound')
          : tx('已绑定适用项目', 'Project bound'),
      );
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('更新项目绑定失败', 'Project binding failed'));
    }
  };

  const handleWorkflowSynced = (syncedClients: string[]) => {
    setDraft((prev) => ({ ...prev, synced_clients: syncedClients }));
    if (draft.id) {
      setWorkflows((prev) =>
        prev.map((w) => (w.id === draft.id ? { ...w, synced_clients: syncedClients } : w)),
      );
    }
  };

  const handleManualRefresh = async () => {
    setRefreshing(true);
    try {
      await loadAll();
      await onRefreshBackends?.();
      onNotice(tx('已刷新工作流与本地客户端状态', 'Refreshed workflows & clients'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('刷新失败', 'Refresh failed'));
    } finally {
      setRefreshing(false);
    }
  };

  if (initialLoading && workflows.length === 0) {
    return (
      <div data-testid="workflow-studio" className="min-w-0 overflow-x-clip">
        <ViewSkeleton
          variant="pipeline"
          label={tx('正在加载多工作流工作室…', 'Loading Workflow Studio...')}
        />
      </div>
    );
  }

  return (
    <div data-testid="workflow-studio" className="min-w-0 overflow-x-clip">
      <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-[290px_minmax(0,1fr)] items-start min-w-0">
        {/* Left Column: Workflow List + Compact Client Sync */}
        <div className="space-y-3 min-w-0">
          <WorkflowListSidebar
            workflows={workflows}
            activeWorkflowId={activeWorkflowId}
            isCreatingNew={isCreatingNew}
            onSelectWorkflow={handleSelectWorkflow}
            onCreateNew={handleCreateNew}
          />

          <WorkflowBindSyncLaunchPanel
            workflowId={isCreatingNew ? null : draft.id}
            workflowSlashCommand={activeSlashCommand}
            syncedClients={draft.synced_clients}
            clientOptions={clientOptions}
            onWorkflowSynced={handleWorkflowSynced}
            onNotice={onNotice}
          />
        </div>

        {/* Right Column: Single Compact Workflow Editor */}
        <div className="min-w-0">
          <WorkflowEditorForm
            draft={draft}
            isNew={isCreatingNew || !draft.id}
            saving={saving}
            cloning={cloning}
            deleting={deleting}
            resetting={resetting}
            refreshing={refreshing}
            nameError={nameError}
            projects={projects}
            clientOptions={clientOptions}
            customModels={customModels}
            discoveredClients={discoveredClients}
            backends={backends}
            onChangeDraft={handleChangeDraft}
            onToggleProject={handleToggleProject}
            onClearNameError={() => setNameError(null)}
            onSave={() => void handleSave()}
            onClone={() => void handleClone()}
            onDelete={() => void handleDelete()}
            onResetBuiltin={() => void handleResetBuiltin()}
            onRefresh={() => void handleManualRefresh()}
          />
        </div>
      </div>
    </div>
  );
}
