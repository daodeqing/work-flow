import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { advisorApi } from '../../api/advisor';
import { subscribeWorkflowSse, workflowsApi } from '../../api/workflows';
import { ViewSkeleton } from '../../components/ui/Skeleton';
import { useI18n } from '../../i18n';
import {
  WORKFLOW_SWR_KEYS,
  clearWorkflowDraft,
  createSeqGuard,
  getWorkflowSwr,
  listDirtyWorkflowIds,
  loadWorkflowDraft,
  saveWorkflowDraft,
  setWorkflowSwr,
} from '../../lib/workflowDraft';
import type {
  AdvisorBackendDto,
  CustomClientEntry,
  CustomModelEntry,
  WorkflowConfig,
  WorkflowDiscoveredClientDto,
} from '../../types/api';
import { WorkflowBindSyncLaunchPanel } from './workflows/WorkflowBindSyncLaunchPanel';
import { WorkflowEditorForm } from './workflows/WorkflowEditorForm';
import {
  areWorkflowDraftsEqual,
  buildClientOptions,
  draftToCreateRequest,
  draftToUpdateRequest,
  emptyWorkflowDraft,
  formatWorkflowSlashCommand,
  pickDefaultClientId,
  workflowToDraft,
  type WorkflowDraft,
  type WorkflowProjectSummary,
} from './workflows/workflowHelpers';
import { WorkflowListSidebar } from './workflows/WorkflowListSidebar';

const CodexSubagentSettingsModal = lazy(() =>
  import('./workflows/CodexSubagentSettingsModal').then((m) => ({
    default: m.CodexSubagentSettingsModal,
  })),
);

export interface PipelinePanelProps {
  projects: WorkflowProjectSummary[];
  backends?: AdvisorBackendDto[];
  initialWorkflowId?: string | null;
  onClearInitialWorkflow?: () => void;
  refreshTick?: number;
  manualRefreshTick?: number;
  onRefreshBackends?: () => Promise<void> | void;
  onWorkflowCountChange?: (count: number) => void;
  onRefreshingChange?: (refreshing: boolean) => void;
  onNotice?: (msg: string) => void;
}

const EMPTY_BACKENDS: AdvisorBackendDto[] = [];

export function PipelinePanel({
  projects,
  backends = EMPTY_BACKENDS,
  initialWorkflowId,
  onClearInitialWorkflow,
  refreshTick = 0,
  manualRefreshTick = 0,
  onRefreshBackends,
  onWorkflowCountChange,
  onRefreshingChange,
  onNotice,
}: PipelinePanelProps) {
  const { tx } = useI18n();

  const cachedWorkflows = useMemo(
    () => getWorkflowSwr<WorkflowConfig[]>(WORKFLOW_SWR_KEYS.workflows) ?? [],
    [],
  );

  const [workflows, setWorkflows] = useState<WorkflowConfig[]>(cachedWorkflows);
  const [customModels, setCustomModels] = useState<CustomModelEntry[]>(
    () => getWorkflowSwr<CustomModelEntry[]>(WORKFLOW_SWR_KEYS.customModels) ?? [],
  );
  const [customClients, setCustomClients] = useState<CustomClientEntry[]>(
    () => getWorkflowSwr<CustomClientEntry[]>(WORKFLOW_SWR_KEYS.customClients) ?? [],
  );
  const [discoveredClients, setDiscoveredClients] = useState<WorkflowDiscoveredClientDto[]>(
    () => getWorkflowSwr<WorkflowDiscoveredClientDto[]>(WORKFLOW_SWR_KEYS.discoveredClients) ?? [],
  );

  const [activeWorkflowId, setActiveWorkflowId] = useState<string | null>(() => {
    if (initialWorkflowId && cachedWorkflows.some((w) => w.id === initialWorkflowId)) {
      return initialWorkflowId;
    }
    return cachedWorkflows[0]?.id ?? null;
  });
  const [isCreatingNew, setIsCreatingNew] = useState(() => cachedWorkflows.length === 0);
  const [draft, setDraft] = useState<WorkflowDraft>(() => {
    const picked =
      (initialWorkflowId ? cachedWorkflows.find((w) => w.id === initialWorkflowId) : undefined) ??
      cachedWorkflows[0] ??
      null;
    if (picked) return workflowToDraft(picked);
    const cachedDiscovered =
      getWorkflowSwr<WorkflowDiscoveredClientDto[]>(WORKFLOW_SWR_KEYS.discoveredClients) ?? [];
    const cachedCustomClients =
      getWorkflowSwr<CustomClientEntry[]>(WORKFLOW_SWR_KEYS.customClients) ?? [];
    const defaultClient = pickDefaultClientId(
      buildClientOptions(cachedDiscovered, cachedCustomClients, backends),
      cachedDiscovered,
    );
    return emptyWorkflowDraft(defaultClient);
  });
  const [nameError, setNameError] = useState<string | null>(null);
  const [isDirty, setIsDirty] = useState(false);
  const [hasRecoverableDraft, setHasRecoverableDraft] = useState(false);
  const [externalUpdatePending, setExternalUpdatePending] = useState(false);
  const [dirtyWorkflowIds, setDirtyWorkflowIds] = useState<Set<string>>(() =>
    listDirtyWorkflowIds(),
  );

  const [initialLoading, setInitialLoading] = useState(() => cachedWorkflows.length === 0);
  const [refreshing, setRefreshing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [cloning, setCloning] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [clearingAll, setClearingAll] = useState(false);
  const [codexSettingsOpen, setCodexSettingsOpen] = useState(false);

  const activeIdRef = useRef<string | null>(activeWorkflowId);
  const isCreatingRef = useRef(isCreatingNew);
  const dirtyRef = useRef(false);
  const savingRef = useRef(false);
  const baseUpdatedAtRef = useRef<string | null>(null);
  const workflowsRef = useRef<WorkflowConfig[]>(workflows);
  const loadSeqRef = useRef(createSeqGuard());
  const prevRefreshTickRef = useRef(refreshTick);
  const prevManualRefreshTickRef = useRef(manualRefreshTick);

  activeIdRef.current = activeWorkflowId;
  isCreatingRef.current = isCreatingNew;
  workflowsRef.current = workflows;

  const notify = useCallback(
    (msg: string) => {
      if (onNotice) {
        onNotice(msg);
      } else {
        toast.success(msg);
      }
    },
    [onNotice],
  );

  useEffect(() => {
    onWorkflowCountChange?.(workflows.length);
  }, [onWorkflowCountChange, workflows.length]);

  useEffect(() => {
    onRefreshingChange?.(refreshing);
  }, [onRefreshingChange, refreshing]);

  const refreshDirtyMap = useCallback(() => {
    setDirtyWorkflowIds(listDirtyWorkflowIds());
  }, []);

  const checkRecoverableDraft = useCallback((wf: WorkflowConfig | null) => {
    if (!wf) {
      setHasRecoverableDraft(false);
      return;
    }
    const stored = loadWorkflowDraft(wf.id);
    if (stored && !areWorkflowDraftsEqual(stored.draft, workflowToDraft(wf))) {
      setHasRecoverableDraft(true);
    } else {
      setHasRecoverableDraft(false);
    }
  }, []);

  const handleChangeDraft = useCallback(
    (updater: (prev: WorkflowDraft) => WorkflowDraft) => {
      setDraft((prev) => {
        const next = updater(prev);
        const targetId = isCreatingRef.current ? null : (next.id ?? activeIdRef.current);
        const serverWf = targetId
          ? workflowsRef.current.find((w) => w.id === targetId) ?? null
          : null;
        const clean = serverWf
          ? areWorkflowDraftsEqual(next, workflowToDraft(serverWf))
          : !next.name.trim() &&
            !next.description.trim() &&
            next.subagents.length === 0 &&
            !next.execution_rules.trim();

        dirtyRef.current = !clean;
        setIsDirty(!clean);

        if (clean) {
          clearWorkflowDraft(targetId);
        } else {
          saveWorkflowDraft(targetId, next, serverWf?.updated_at ?? baseUpdatedAtRef.current);
          setHasRecoverableDraft(false);
        }
        setDirtyWorkflowIds(listDirtyWorkflowIds());
        return next;
      });
    },
    [],
  );

  const applyWorkflowsList = useCallback(
    (
      wfList: WorkflowConfig[],
      preferredId?: string | null,
      fromExternalSse = false,
      preferredDefaultClient?: string,
    ) => {
      setWorkflows(wfList);
      setWorkflowSwr(WORKFLOW_SWR_KEYS.workflows, wfList);

      // Respect active new-workflow creation when existing workflows are present or draft has edits
      if (
        isCreatingRef.current &&
        !preferredId &&
        (dirtyRef.current || (wfList.length > 0 && workflowsRef.current.length > 0))
      ) {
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
          // Do not clobber dirty editor fields; only sync server-managed metadata
          setDraft((prev) => ({
            ...prev,
            is_builtin: picked.is_builtin,
            command_slug: picked.command_slug ?? prev.command_slug,
            bound_project_ids: [...(picked.bound_project_ids ?? [])],
            synced_clients: [...(picked.synced_clients ?? [])],
          }));
          if (
            fromExternalSse ||
            (baseUpdatedAtRef.current &&
              picked.updated_at &&
              picked.updated_at !== baseUpdatedAtRef.current)
          ) {
            setExternalUpdatePending(true);
          }
        } else {
          dirtyRef.current = false;
          setIsDirty(false);
          setExternalUpdatePending(false);
          baseUpdatedAtRef.current = picked.updated_at ?? null;
          setIsCreatingNew(false);
          setActiveWorkflowId(picked.id);
          setDraft(workflowToDraft(picked));
          checkRecoverableDraft(picked);
        }
      } else {
        dirtyRef.current = false;
        setIsDirty(false);
        setHasRecoverableDraft(false);
        setExternalUpdatePending(false);
        baseUpdatedAtRef.current = null;
        setIsCreatingNew(true);
        setActiveWorkflowId(null);
        setDraft(emptyWorkflowDraft(preferredDefaultClient || 'codex'));
      }
    },
    [checkRecoverableDraft],
  );

  const loadAll = useCallback(
    async (preferredId?: string | null, fromExternalSse = false) => {
      const seq = loadSeqRef.current.next();
      const [wfList, models, clients, discovered] = await Promise.all([
        workflowsApi.list(),
        workflowsApi.listCustomModels().catch((): CustomModelEntry[] => []),
        workflowsApi.listCustomClients().catch((): CustomClientEntry[] => []),
        advisorApi.discoverWorkflowClients().catch((): WorkflowDiscoveredClientDto[] => []),
      ]);
      if (!loadSeqRef.current.isLatest(seq)) return;

      setCustomModels(models);
      setCustomClients(clients);
      setDiscoveredClients(discovered);
      setWorkflowSwr(WORKFLOW_SWR_KEYS.customModels, models);
      setWorkflowSwr(WORKFLOW_SWR_KEYS.customClients, clients);
      setWorkflowSwr(WORKFLOW_SWR_KEYS.discoveredClients, discovered);

      const defaultClientId = pickDefaultClientId(
        buildClientOptions(discovered, clients, backends),
        discovered,
      );
      applyWorkflowsList(wfList, preferredId, fromExternalSse, defaultClientId);
      setInitialLoading(false);
    },
    [applyWorkflowsList, backends],
  );

  // Initial mount + workflow SSE subscription
  useEffect(() => {
    let active = true;
    const seqGuard = loadSeqRef.current;
    void loadAll(initialWorkflowId ?? undefined)
      .catch((err) => {
        if (active) {
          toast.error(
            err instanceof Error ? err.message : tx('加载工作流失败', 'Failed to load workflows'),
          );
        }
      })
      .finally(() => {
        if (active) setInitialLoading(false);
      });

    const unsubSse = subscribeWorkflowSse({
      onWorkflowUpdated: () => {
        void loadAll(undefined, true).catch(() => undefined);
      },
      onRegistryUpdated: () => {
        void Promise.all([
          workflowsApi.listCustomModels().catch((): CustomModelEntry[] => []),
          workflowsApi.listCustomClients().catch((): CustomClientEntry[] => []),
          advisorApi.discoverWorkflowClients().catch((): WorkflowDiscoveredClientDto[] => []),
        ]).then(([models, clients, discovered]) => {
          if (!active) return;
          setCustomModels(models);
          setCustomClients(clients);
          setDiscoveredClients(discovered);
          setWorkflowSwr(WORKFLOW_SWR_KEYS.customModels, models);
          setWorkflowSwr(WORKFLOW_SWR_KEYS.customClients, clients);
          setWorkflowSwr(WORKFLOW_SWR_KEYS.discoveredClients, discovered);
        });
      },
    });

    return () => {
      active = false;
      seqGuard.invalidate();
      unsubSse();
    };
  }, [loadAll, tx]); // eslint-disable-line react-hooks/exhaustive-deps

  // Respect App-level SSE refreshTick without clobbering dirty edits
  useEffect(() => {
    if (refreshTick === prevRefreshTickRef.current) return;
    prevRefreshTickRef.current = refreshTick;
    void loadAll(undefined, true).catch(() => undefined);
  }, [loadAll, refreshTick]);

  // Respect deep-link initialWorkflowId from CommandPalette
  useEffect(() => {
    if (!initialWorkflowId) return;
    const matched = workflows.find((w) => w.id === initialWorkflowId);
    if (matched) {
      dirtyRef.current = false;
      setIsDirty(false);
      setExternalUpdatePending(false);
      baseUpdatedAtRef.current = matched.updated_at ?? null;
      setIsCreatingNew(false);
      setActiveWorkflowId(matched.id);
      setDraft(workflowToDraft(matched));
      setNameError(null);
      checkRecoverableDraft(matched);
      onClearInitialWorkflow?.();
    }
  }, [checkRecoverableDraft, initialWorkflowId, onClearInitialWorkflow, workflows]);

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
    setIsDirty(false);
    setExternalUpdatePending(false);
    baseUpdatedAtRef.current = wf.updated_at ?? null;
    setIsCreatingNew(false);
    setActiveWorkflowId(wf.id);
    setDraft(workflowToDraft(wf));
    setNameError(null);
    checkRecoverableDraft(wf);
  };

  const handleCreateNew = () => {
    dirtyRef.current = false;
    setIsDirty(false);
    setExternalUpdatePending(false);
    baseUpdatedAtRef.current = null;
    setIsCreatingNew(true);
    setActiveWorkflowId(null);
    const fresh = emptyWorkflowDraft(pickDefaultClientId(clientOptions, discoveredClients));
    setDraft(fresh);
    setNameError(null);
    const storedNew = loadWorkflowDraft(null);
    setHasRecoverableDraft(Boolean(storedNew && !areWorkflowDraftsEqual(storedNew.draft, fresh)));
  };

  const handleRestoreDraft = () => {
    const targetId = isCreatingNew ? null : activeWorkflowId;
    const stored = loadWorkflowDraft(targetId);
    if (!stored) {
      setHasRecoverableDraft(false);
      return;
    }
    dirtyRef.current = true;
    setIsDirty(true);
    setHasRecoverableDraft(false);
    setDraft((prev) => ({
      ...stored.draft,
      id: prev.id,
      is_builtin: prev.is_builtin,
      command_slug: prev.command_slug || stored.draft.command_slug,
      bound_project_ids: prev.bound_project_ids,
      synced_clients: prev.synced_clients,
    }));
    notify(tx('已恢复本地草稿', 'Restored local draft'));
  };

  const handleDiscardDraft = () => {
    const targetId = isCreatingNew ? null : activeWorkflowId;
    clearWorkflowDraft(targetId);
    refreshDirtyMap();
    dirtyRef.current = false;
    setIsDirty(false);
    setHasRecoverableDraft(false);
    setExternalUpdatePending(false);
    if (isCreatingNew) {
      setDraft(emptyWorkflowDraft(pickDefaultClientId(clientOptions, discoveredClients)));
    } else if (activeWorkflowId) {
      const serverWf = workflows.find((w) => w.id === activeWorkflowId);
      if (serverWf) {
        baseUpdatedAtRef.current = serverWf.updated_at ?? null;
        setDraft(workflowToDraft(serverWf));
      }
    }
    notify(tx('已放弃未保存改动', 'Discarded unsaved changes'));
  };

  const handleReloadExternal = () => {
    if (!activeWorkflowId) return;
    const serverWf = workflows.find((w) => w.id === activeWorkflowId);
    clearWorkflowDraft(activeWorkflowId);
    refreshDirtyMap();
    dirtyRef.current = false;
    setIsDirty(false);
    setHasRecoverableDraft(false);
    setExternalUpdatePending(false);
    if (serverWf) {
      baseUpdatedAtRef.current = serverWf.updated_at ?? null;
      setDraft(workflowToDraft(serverWf));
    } else {
      void loadAll(activeWorkflowId);
    }
    notify(tx('已重新加载最新配置', 'Reloaded latest workflow'));
  };

  const handleSave = useCallback(async () => {
    if (savingRef.current) return;
    if (!draft.name.trim()) {
      const msg = tx('工作流名称不能为空', 'Workflow name cannot be empty');
      setNameError(msg);
      toast.error(msg);
      return;
    }
    setNameError(null);
    savingRef.current = true;
    setSaving(true);
    try {
      if (isCreatingNew || !draft.id) {
        const created = await workflowsApi.create(draftToCreateRequest(draft));
        clearWorkflowDraft(null);
        clearWorkflowDraft(created.id);
        refreshDirtyMap();
        dirtyRef.current = false;
        setIsDirty(false);
        setHasRecoverableDraft(false);
        setExternalUpdatePending(false);
        baseUpdatedAtRef.current = created.updated_at ?? null;
        setIsCreatingNew(false);
        setActiveWorkflowId(created.id);
        setDraft(workflowToDraft(created));
        await loadAll(created.id);
        notify(tx(`已创建工作流「${created.name}」`, `Created "${created.name}"`));
      } else {
        const updated = await workflowsApi.update(draft.id, draftToUpdateRequest(draft));
        clearWorkflowDraft(updated.id);
        refreshDirtyMap();
        dirtyRef.current = false;
        setIsDirty(false);
        setHasRecoverableDraft(false);
        setExternalUpdatePending(false);
        baseUpdatedAtRef.current = updated.updated_at ?? null;
        setDraft(workflowToDraft(updated));
        await loadAll(updated.id);
        notify(tx(`已保存工作流「${updated.name}」`, `Saved "${updated.name}"`));
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存工作流失败', 'Save workflow failed'));
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }, [draft, isCreatingNew, loadAll, notify, refreshDirtyMap, tx]);

  // Ctrl+S / Cmd+S immediate save with idempotent in-flight lock
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault();
        void handleSave();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [handleSave]);

  const handleClone = async () => {
    if (!draft.id) return;
    setCloning(true);
    try {
      const cloned = await workflowsApi.clone(draft.id);
      dirtyRef.current = false;
      setIsDirty(false);
      setExternalUpdatePending(false);
      baseUpdatedAtRef.current = cloned.updated_at ?? null;
      setIsCreatingNew(false);
      setActiveWorkflowId(cloned.id);
      setDraft(workflowToDraft(cloned));
      await loadAll(cloned.id);
      notify(tx(`已复制为「${cloned.name}」`, `Cloned to "${cloned.name}"`));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('复制工作流失败', 'Clone failed'));
    } finally {
      setCloning(false);
    }
  };

  const handleDelete = async () => {
    if (!draft.id || draft.is_builtin) return;
    const deletedId = draft.id;
    const deletedSnapshot = workflows.find((w) => w.id === deletedId);
    const restorePayload = draftToCreateRequest(
      deletedSnapshot ? workflowToDraft(deletedSnapshot) : draft,
    );
    const deletedName = deletedSnapshot?.name || draft.name;

    setDeleting(true);
    try {
      await workflowsApi.remove(deletedId);
      clearWorkflowDraft(deletedId);
      refreshDirtyMap();
      const remaining = workflows.filter((w) => w.id !== deletedId);
      const next = remaining[0] ?? null;
      dirtyRef.current = false;
      setIsDirty(false);
      setHasRecoverableDraft(false);
      setExternalUpdatePending(false);
      baseUpdatedAtRef.current = next?.updated_at ?? null;
      setIsCreatingNew(next === null);
      setActiveWorkflowId(next?.id ?? null);
      setDraft(
        next
          ? workflowToDraft(next)
          : emptyWorkflowDraft(pickDefaultClientId(clientOptions, discoveredClients)),
      );
      setWorkflows(remaining);
      setWorkflowSwr(WORKFLOW_SWR_KEYS.workflows, remaining);
      await loadAll(next?.id ?? null);

      toast(tx(`已删除工作流「${deletedName}」`, `Deleted "${deletedName}"`), {
        duration: 5000,
        action: {
          label: tx('撤销', 'Undo'),
          onClick: () => {
            void workflowsApi
              .create(restorePayload)
              .then(async (restored) => {
                await loadAll(restored.id);
                notify(tx(`已恢复工作流「${restored.name}」`, `Restored "${restored.name}"`));
              })
              .catch((err) => {
                toast.error(
                  err instanceof Error ? err.message : tx('恢复工作流失败', 'Restore failed'),
                );
              });
          },
        },
      });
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
      clearWorkflowDraft(draft.id);
      refreshDirtyMap();
      dirtyRef.current = false;
      setIsDirty(false);
      setHasRecoverableDraft(false);
      setExternalUpdatePending(false);
      baseUpdatedAtRef.current = restored.updated_at ?? null;
      setDraft(workflowToDraft(restored));
      await loadAll(restored.id);
      notify(tx('已恢复默认参考模板', 'Restored default template'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('恢复模板失败', 'Reset failed'));
    } finally {
      setResetting(false);
    }
  };

  const handleClearAll = async () => {
    setClearingAll(true);
    try {
      await workflowsApi.clearAll();
      for (const wf of workflows) {
        clearWorkflowDraft(wf.id);
      }
      refreshDirtyMap();
      dirtyRef.current = false;
      setIsDirty(false);
      setHasRecoverableDraft(false);
      setExternalUpdatePending(false);
      baseUpdatedAtRef.current = null;
      setIsCreatingNew(true);
      setActiveWorkflowId(null);
      setDraft(emptyWorkflowDraft(pickDefaultClientId(clientOptions, discoveredClients)));
      setWorkflows([]);
      setWorkflowSwr(WORKFLOW_SWR_KEYS.workflows, []);
      await loadAll(null);
      notify(tx('已清空全部工作流', 'Cleared all workflows'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('清空失败', 'Clear failed'));
    } finally {
      setClearingAll(false);
    }
  };

  // Optimistic project binding with rollback on error
  const handleToggleProject = async (projectId: string) => {
    const prevIds = draft.bound_project_ids;
    const exists = prevIds.includes(projectId);
    const nextIds = exists
      ? prevIds.filter((id) => id !== projectId)
      : [...prevIds, projectId];

    if (isCreatingNew || !draft.id) {
      setDraft((prev) => ({ ...prev, bound_project_ids: nextIds }));
      return;
    }

    const targetId = draft.id;
    const prevWorkflows = workflows;

    // Optimistic UI update
    setDraft((prev) => ({ ...prev, bound_project_ids: nextIds }));
    setWorkflows((prev) =>
      prev.map((w) => (w.id === targetId ? { ...w, bound_project_ids: nextIds } : w)),
    );

    try {
      const updated = await workflowsApi.setProjects(targetId, nextIds);
      setDraft((prev) => ({
        ...prev,
        bound_project_ids: updated.bound_project_ids,
      }));
      setWorkflows((prev) => {
        const reconciled = prev.map((w) => (w.id === updated.id ? updated : w));
        setWorkflowSwr(WORKFLOW_SWR_KEYS.workflows, reconciled);
        return reconciled;
      });
      notify(
        exists
          ? tx('已取消项目绑定', 'Project unbound')
          : tx('已绑定适用项目', 'Project bound'),
      );
    } catch (err) {
      // Rollback on error
      setDraft((prev) => ({ ...prev, bound_project_ids: prevIds }));
      setWorkflows(prevWorkflows);
      toast.error(
        err instanceof Error ? err.message : tx('更新项目绑定失败', 'Project binding failed'),
      );
    }
  };

  const handleWorkflowSynced = (syncedClients: string[]) => {
    setDraft((prev) => ({ ...prev, synced_clients: syncedClients }));
    if (draft.id) {
      setWorkflows((prev) => {
        const next = prev.map((w) =>
          w.id === draft.id ? { ...w, synced_clients: syncedClients } : w,
        );
        setWorkflowSwr(WORKFLOW_SWR_KEYS.workflows, next);
        return next;
      });
    }
  };

  const handleManualRefresh = useCallback(async () => {
    setRefreshing(true);
    try {
      await loadAll();
      await onRefreshBackends?.();
      notify(tx('已刷新', 'Refreshed'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('刷新失败', 'Refresh failed'));
    } finally {
      setRefreshing(false);
    }
  }, [loadAll, notify, onRefreshBackends, tx]);

  // Trigger manual refresh when parent masthead button is clicked
  useEffect(() => {
    if (manualRefreshTick === prevManualRefreshTickRef.current) return;
    prevManualRefreshTickRef.current = manualRefreshTick;
    void handleManualRefresh();
  }, [handleManualRefresh, manualRefreshTick]);

  if (initialLoading && workflows.length === 0) {
    return (
      <div data-testid="workflow-studio" className="min-w-0 overflow-x-clip">
        <ViewSkeleton
          variant="pipeline"
          label={tx('加载中…', 'Loading…')}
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
            dirtyWorkflowIds={dirtyWorkflowIds}
            clearingAll={clearingAll}
            onSelectWorkflow={handleSelectWorkflow}
            onCreateNew={handleCreateNew}
            onClearAll={handleClearAll}
          />

          {workflows.length > 0 && (
            <WorkflowBindSyncLaunchPanel
              workflowId={isCreatingNew ? null : draft.id}
              workflowSlashCommand={activeSlashCommand}
              plannerClientId={draft.planner.client_id}
              syncedClients={draft.synced_clients}
              clientOptions={clientOptions}
              discoveredClients={discoveredClients}
              customClients={customClients}
              onClientsChanged={() => {
                void loadAll(draft.id);
              }}
              onOpenCodexSubagentSettings={() => setCodexSettingsOpen(true)}
              onWorkflowSynced={handleWorkflowSynced}
              onNotice={notify}
            />
          )}
        </div>

        {/* Right Column: Single Compact Workflow Editor */}
        <div className="min-w-0">
          <WorkflowEditorForm
            draft={draft}
            isNew={isCreatingNew || !draft.id}
            isDirty={isDirty}
            hasRecoverableDraft={hasRecoverableDraft}
            externalUpdatePending={externalUpdatePending}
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
            onRestoreDraft={handleRestoreDraft}
            onDiscardDraft={handleDiscardDraft}
            onReloadExternal={handleReloadExternal}
            onSave={() => void handleSave()}
            onClone={() => void handleClone()}
            onDelete={() => void handleDelete()}
            onResetBuiltin={() => void handleResetBuiltin()}
            onRefresh={() => void handleManualRefresh()}
            onOpenCodexSubagentSettings={() => setCodexSettingsOpen(true)}
          />
        </div>
      </div>
      {codexSettingsOpen && (
        <Suspense fallback={null}>
          <CodexSubagentSettingsModal
            open={codexSettingsOpen}
            discoveredClients={discoveredClients}
            onClose={() => setCodexSettingsOpen(false)}
            onSaved={() => {
              void loadAll(draft.id);
            }}
          />
        </Suspense>
      )}
    </div>
  );
}
