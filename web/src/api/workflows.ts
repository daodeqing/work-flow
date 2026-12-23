import { requestJson, resolveHubBaseUrl } from './client';
import type {
  ClearAllWorkflowsResponse,
  CloneWorkflowRequest,
  CodexSubagentSettingsDto,
  CreateWorkflowRequest,
  CustomClientEntry,
  CustomModelEntry,
  DispatchWorkflowSubagentRequest,
  DispatchWorkflowSubagentResponse,
  RegistryUpdatedEventData,
  SyncWorkflowRequest,
  SyncWorkflowResponse,
  UpdateCodexSubagentSettingsRequest,
  UpdateWorkflowRequest,
  UpsertCustomClientRequest,
  WorkflowConfig,
  WorkflowSyncCompletedEventData,
  WorkflowSyncRollbackResponse,
  WorkflowUpdatedEventData,
  WorkflowVerifyResponse,
} from '../types/api';

export const workflowsApi = {
  list: (projectId?: string) => {
    const qs = projectId ? `?project_id=${encodeURIComponent(projectId)}` : '';
    return requestJson<WorkflowConfig[]>(`/api/v1/workflows${qs}`);
  },

  get: (id: string) =>
    requestJson<WorkflowConfig>(`/api/v1/workflows/${encodeURIComponent(id)}`),

  create: (body: CreateWorkflowRequest) =>
    requestJson<WorkflowConfig>('/api/v1/workflows', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  update: (id: string, body: UpdateWorkflowRequest) =>
    requestJson<WorkflowConfig>(`/api/v1/workflows/${encodeURIComponent(id)}`, {
      method: 'PUT',
      body: JSON.stringify(body),
    }),

  clone: (id: string, body: CloneWorkflowRequest = {}) =>
    requestJson<WorkflowConfig>(`/api/v1/workflows/${encodeURIComponent(id)}/clone`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  remove: (id: string) =>
    requestJson<void>(`/api/v1/workflows/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  resetBuiltin: (id: string) =>
    requestJson<WorkflowConfig>(
      `/api/v1/workflows/${encodeURIComponent(id)}/reset-builtin`,
      { method: 'POST' },
    ),

  setProjects: (id: string, projectIds: string[]) =>
    requestJson<WorkflowConfig>(
      `/api/v1/workflows/${encodeURIComponent(id)}/projects`,
      {
        method: 'PUT',
        body: JSON.stringify({ project_ids: projectIds }),
      },
    ),

  sync: (id: string, body: SyncWorkflowRequest) =>
    requestJson<SyncWorkflowResponse>(
      `/api/v1/workflows/${encodeURIComponent(id)}/sync`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  rollbackSync: (backupId?: string) =>
    requestJson<WorkflowSyncRollbackResponse>('/api/v1/workflows/sync/rollback', {
      method: 'POST',
      body: JSON.stringify(backupId ? { backup_id: backupId } : {}),
    }),

  clearAll: () =>
    requestJson<ClearAllWorkflowsResponse>('/api/v1/workflows/clear-all', {
      method: 'POST',
    }),

  verify: (id: string) =>
    requestJson<WorkflowVerifyResponse>(
      `/api/v1/workflows/${encodeURIComponent(id)}/verify`,
      { method: 'POST' },
    ),

  dispatch: (id: string, body: DispatchWorkflowSubagentRequest) =>
    requestJson<DispatchWorkflowSubagentResponse>(
      `/api/v1/workflows/${encodeURIComponent(id)}/dispatch`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  // Custom Model Registry
  listCustomModels: (clientId?: string) => {
    const qs = clientId ? `?client_id=${encodeURIComponent(clientId)}` : '';
    return requestJson<CustomModelEntry[]>(`/api/v1/registry/models${qs}`);
  },

  // Custom Client Registry
  listCustomClients: () =>
    requestJson<CustomClientEntry[]>('/api/v1/registry/clients'),
  createCustomClient: (body: UpsertCustomClientRequest) =>
    requestJson<CustomClientEntry>('/api/v1/registry/clients', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updateCustomClient: (id: string, body: UpsertCustomClientRequest) =>
    requestJson<CustomClientEntry>(`/api/v1/registry/clients/${encodeURIComponent(id)}`, {
      method: 'PUT',
      body: JSON.stringify(body),
    }),
  deleteCustomClient: (id: string) =>
    requestJson<void>(`/api/v1/registry/clients/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  // Codex Native Subagent Settings (~/.codex/config.toml [agents])
  getCodexSubagentSettings: () =>
    requestJson<CodexSubagentSettingsDto>('/api/v1/clients/codex/subagent-settings'),
  updateCodexSubagentSettings: (body: UpdateCodexSubagentSettingsRequest) =>
    requestJson<CodexSubagentSettingsDto>('/api/v1/clients/codex/subagent-settings', {
      method: 'PUT',
      body: JSON.stringify(body),
    }),
};

export interface WorkflowSseHandlers {
  onWorkflowUpdated?: (data: WorkflowUpdatedEventData) => void;
  onRegistryUpdated?: (data: RegistryUpdatedEventData) => void;
  onSyncCompleted?: (data: WorkflowSyncCompletedEventData) => void;
}

type WorkflowSseSub = {
  handlers: WorkflowSseHandlers;
  pendingWorkflow: WorkflowUpdatedEventData | null;
  pendingRegistry: RegistryUpdatedEventData | null;
  pendingSync: WorkflowSyncCompletedEventData | null;
};

const sseSubscribers = new Set<WorkflowSseSub>();
let sharedEs: EventSource | null = null;
let sharedEsStarting = false;
let sharedVisBound = false;
let sharedEsGen = 0;

function parseSseData<T>(ev: Event): T | null {
  try {
    const msg = ev as MessageEvent<string>;
    const parsed = JSON.parse(msg.data) as { data?: T } | T;
    if (parsed && typeof parsed === 'object' && 'data' in parsed && parsed.data !== undefined) {
      return parsed.data;
    }
    return parsed as T;
  } catch {
    return null;
  }
}

function flushSharedSsePending() {
  if (typeof document === 'undefined' || document.hidden) return;
  for (const sub of sseSubscribers) {
    if (sub.pendingWorkflow) {
      const data = sub.pendingWorkflow;
      sub.pendingWorkflow = null;
      sub.handlers.onWorkflowUpdated?.(data);
    }
    if (sub.pendingRegistry) {
      const data = sub.pendingRegistry;
      sub.pendingRegistry = null;
      sub.handlers.onRegistryUpdated?.(data);
    }
    if (sub.pendingSync) {
      const data = sub.pendingSync;
      sub.pendingSync = null;
      sub.handlers.onSyncCompleted?.(data);
    }
  }
}

function ensureSharedWorkflowSse() {
  if (sharedEs || sharedEsStarting || sseSubscribers.size === 0) return;
  sharedEsStarting = true;
  const gen = ++sharedEsGen;

  if (!sharedVisBound && typeof document !== 'undefined') {
    sharedVisBound = true;
    document.addEventListener('visibilitychange', flushSharedSsePending);
  }

  void resolveHubBaseUrl()
    .then((baseUrl) => {
      if (gen !== sharedEsGen) return;
      sharedEsStarting = false;
      if (sseSubscribers.size === 0 || sharedEs) return;
      const eventsUrl = baseUrl ? `${baseUrl}/api/v1/events` : '/api/v1/events';
      const es = new EventSource(eventsUrl);
      sharedEs = es;

      es.addEventListener('workflow_updated', (ev) => {
        const data = parseSseData<WorkflowUpdatedEventData>(ev) ?? {
          workflow_id: '',
          action: 'updated',
        };
        for (const sub of sseSubscribers) {
          if (!sub.handlers.onWorkflowUpdated) continue;
          if (typeof document !== 'undefined' && document.hidden) {
            sub.pendingWorkflow = data;
          } else {
            sub.handlers.onWorkflowUpdated(data);
          }
        }
      });

      es.addEventListener('registry_updated', (ev) => {
        const data = parseSseData<RegistryUpdatedEventData>(ev) ?? { kind: 'all' };
        for (const sub of sseSubscribers) {
          if (!sub.handlers.onRegistryUpdated) continue;
          if (typeof document !== 'undefined' && document.hidden) {
            sub.pendingRegistry = data;
          } else {
            sub.handlers.onRegistryUpdated(data);
          }
        }
      });

      es.addEventListener('sync_completed', (ev) => {
        const data = parseSseData<WorkflowSyncCompletedEventData>(ev) ?? {
          synced_targets: [],
          drift_count: 0,
        };
        for (const sub of sseSubscribers) {
          if (!sub.handlers.onSyncCompleted) continue;
          if (typeof document !== 'undefined' && document.hidden) {
            sub.pendingSync = data;
          } else {
            sub.handlers.onSyncCompleted(data);
          }
        }
      });
    })
    .catch(() => {
      sharedEsStarting = false;
    });
}

/**
 * Subscribe to Hub workflow & registry SSE events using a shared EventSource
 * over resolveHubBaseUrl(). Visibility-safe and cleanly closed when unmounted.
 */
export function subscribeWorkflowSse(handlers: WorkflowSseHandlers): () => void {
  if (
    typeof window === 'undefined' ||
    typeof EventSource === 'undefined' ||
    import.meta.env.VITE_TARGET === 'relay' ||
    import.meta.env.MODE === 'relay'
  ) {
    return () => {};
  }

  const sub: WorkflowSseSub = {
    handlers,
    pendingWorkflow: null,
    pendingRegistry: null,
    pendingSync: null,
  };
  sseSubscribers.add(sub);
  ensureSharedWorkflowSse();

  return () => {
    sseSubscribers.delete(sub);
    if (sseSubscribers.size === 0) {
      sharedEsGen += 1;
      sharedEsStarting = false;
      if (sharedEs) {
        sharedEs.close();
        sharedEs = null;
      }
      if (sharedVisBound && typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', flushSharedSsePending);
        sharedVisBound = false;
      }
    }
  };
}
