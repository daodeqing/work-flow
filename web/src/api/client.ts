import type {
  AppSettingsDto,
  BatchDeleteSkillsRequest,
  BatchDeleteSkillsResponse,
  ClientInstructionDto,
  ClientSource,
  ContextHealthDto,
  CreateIdeaRequest,
  CreateProjectRequest,
  CreatePromptPresetRequest,
  DiscoverSkillsResponse,
  ExportChangelogResponse,
  GitSnapshotDto,
  GitStatusDto,
  GitWipResponse,
  GitWipRollbackResponse,
  GitHubAccountStatusDto,
  GitHubAuthOptionsDto,
  GitHubAutoMatchResponse,
  GitHubOAuthFlowStatusDto,
  GitHubPrDetailDto,
  GitHubRepoItemDto,
  GlobalAnalyticsDto,
  GlobalRulesDto,
  GlobalShippedPulseDto,
  HandoffCapsuleDto,
  HandoffDto,
  HandoffUpdateInput,
  HandoffUpdateOutput,
  HealthResponse,
  IdeaDto,
  ImportProjectsRequest,
  ImportProjectsResult,
  ImportSkillsResponse,
  IncubateIdeaRequest,
  IncubateIdeaResponse,
  IndexSessionsResponse,
  InstructionsOverviewResponse,
  ManagedSkillItemDto,
  McpActionResponse,
  McpTargetClient,
  MilestoneStatus,
  MobileOverviewResponse,
  OpenDirResponse,
  OutputReviewCardDto,
  ProjectAnalyticsDto,
  ProjectDiscoveryResult,
  ProjectDto,
  ProjectMilestoneDto,
  ProjectProgressDetailDto,
  PromoteKnowledgeRequest,
  PromoteKnowledgeResponse,
  PromptPresetDto,
  RelaySyncResultDto,
  SessionDetailDto,
  SessionSearchResponse,
  SkillDetailDto,
  SkillMutationResponse,
  SkillSubfileDetailDto,
  SkillSummaryDto,
  SkillWorkbenchResponse,
  SlimContextResponse,
  StartGitHubOAuthRequest,
  SyncApplyResponse,
  SyncInstructionsRequest,
  SyncInstructionsResponse,
  SyncPreviewResponse,
  SyncRollbackResponse,
  SyncSkillRequest,
  UpdateClientInstructionRequest,
  UpdateIdeaRequest,
  UpdateProjectRequest,
  UpdatePromptPresetRequest,
  UpdateSettingsRequest,
  UpsertSkillRequest,
  UsageSummaryDto,
  WatcherStatusDto,
  WebhookIdeaRequest,
  WebhookIdeaResponse,
} from '../types/api';

export class ApiClientError extends Error {
  status: number;
  kind: string;
  code?: string;

  constructor(status: number, kind: string, message: string, code?: string) {
    super(message);
    this.name = 'ApiClientError';
    this.status = status;
    this.kind = kind;
    this.code = code;
  }
}

interface ErrorEnvelope {
  error?: {
    kind?: string;
    code?: string;
    message?: string;
  };
}

const DEFAULT_TAURI_HUB_URL = 'http://127.0.0.1:18420';

interface TauriInternalsLike {
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
}

function getTauriInternals(): TauriInternalsLike | null {
  if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) {
    return null;
  }
  const candidate = (
    window as unknown as { __TAURI_INTERNALS__?: TauriInternalsLike }
  ).__TAURI_INTERNALS__;
  return candidate && typeof candidate === 'object' ? candidate : null;
}

function normalizeHubBaseUrl(raw: string): string {
  return raw.trim().replace(/\/+$/, '');
}

/**
 * Capture native Tauri runtime presence once at module startup — BEFORE lazy-loaded
 * ECPA browser-mode mockIPC can install a synthetic `window.__TAURI_INTERNALS__`.
 */
const STARTED_IN_NATIVE_TAURI = Boolean(getTauriInternals());

export function isNativeTauriRuntime(): boolean {
  return STARTED_IN_NATIVE_TAURI && Boolean(getTauriInternals());
}

export async function invokeNativeTauri<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const internals = isNativeTauriRuntime() ? getTauriInternals() : null;
  if (!internals || typeof internals.invoke !== 'function') {
    throw new Error(`Tauri native IPC unavailable for ${cmd}`);
  }
  return (await internals.invoke(cmd, args)) as T;
}

let cachedHubBaseUrl: string | null = null;
let pendingHubBaseUrl: Promise<string> | null = null;

export function getHubBaseUrlSync(): string {
  if (cachedHubBaseUrl !== null) {
    return cachedHubBaseUrl;
  }
  if (STARTED_IN_NATIVE_TAURI && getTauriInternals()) {
    return DEFAULT_TAURI_HUB_URL;
  }
  return '';
}

export async function openExternalUrl(url: string): Promise<void> {
  const clean = url.trim();
  if (!clean) return;
  if (STARTED_IN_NATIVE_TAURI) {
    const internals = getTauriInternals();
    if (internals && typeof internals.invoke === 'function') {
      try {
        await internals.invoke('open_external_url', { url: clean });
        return;
      } catch {
        // fall through to window.open if invoke fails
      }
    }
  }
  if (typeof window !== 'undefined') {
    window.open(clean, '_blank', 'noopener,noreferrer');
  }
}

export async function resolveHubBaseUrl(): Promise<string> {
  if (cachedHubBaseUrl !== null) {
    return cachedHubBaseUrl;
  }
  const internals = STARTED_IN_NATIVE_TAURI ? getTauriInternals() : null;
  if (!internals || typeof internals.invoke !== 'function') {
    cachedHubBaseUrl = '';
    return cachedHubBaseUrl;
  }
  if (!pendingHubBaseUrl) {
    pendingHubBaseUrl = Promise.resolve()
      .then(() => internals.invoke?.('wp_get_hub_url'))
      .then((res) => {
        const resolved =
          typeof res === 'string' && res.trim().length > 0
            ? normalizeHubBaseUrl(res)
            : DEFAULT_TAURI_HUB_URL;
        cachedHubBaseUrl = resolved;
        return resolved;
      })
      .catch(() => {
        cachedHubBaseUrl = DEFAULT_TAURI_HUB_URL;
        return cachedHubBaseUrl;
      });
  }
  return pendingHubBaseUrl;
}

function buildApiUrl(baseUrl: string, path: string): string {
  if (/^https?:\/\//i.test(path) || !baseUrl) {
    return path;
  }
  return path.startsWith('/') ? `${baseUrl}${path}` : `${baseUrl}/${path}`;
}

export async function requestJson<T>(
  path: string,
  init: RequestInit = {},
): Promise<T> {
  const baseUrl = await resolveHubBaseUrl();
  const headers = new Headers(init.headers);
  if (init.body !== undefined && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }

  const response = await fetch(buildApiUrl(baseUrl, path), { ...init, headers });

  if (!response.ok) {
    let kind = 'http_error';
    let code: string | undefined;
    let message = `Request failed (${response.status})`;
    try {
      const payload = (await response.json()) as ErrorEnvelope;
      if (payload?.error) {
        kind = payload.error.kind || kind;
        code = payload.error.code;
        message = payload.error.message || message;
      }
    } catch {
      // keep fallback message
    }
    throw new ApiClientError(response.status, kind, message, code);
  }

  if (response.status === 204) {
    return undefined as T;
  }

  return (await response.json()) as T;
}

function parseDownloadFilename(
  contentDisposition: string | null,
  fallbackFilename: string,
): string {
  let candidate = '';
  if (contentDisposition) {
    const utf8Match = /filename\*\s*=\s*UTF-8''([^;]+)/i.exec(contentDisposition);
    if (utf8Match?.[1]) {
      try {
        candidate = decodeURIComponent(utf8Match[1].trim().replace(/^["']|["']$/g, ''));
      } catch {
        candidate = utf8Match[1].trim();
      }
    }
    if (!candidate) {
      const asciiMatch = /filename\s*=\s*"([^"]+)"|filename\s*=\s*([^;\s]+)/i.exec(
        contentDisposition,
      );
      candidate = (asciiMatch?.[1] || asciiMatch?.[2] || '').trim();
    }
  }
  const clean = candidate.replace(/[\\/:*?"<>|]/g, '-').trim();
  if (!clean) {
    return fallbackFilename;
  }
  return clean.toLowerCase().endsWith('.zip') ? clean : `${clean}.zip`;
}

async function downloadBinary(
  path: string,
  init: RequestInit,
  fallbackFilename: string,
): Promise<string> {
  const baseUrl = await resolveHubBaseUrl();
  const response = await fetch(buildApiUrl(baseUrl, path), init);
  if (!response.ok) {
    let kind = 'http_error';
    let code: string | undefined;
    let message = `Request failed (${response.status})`;
    try {
      const payload = (await response.json()) as ErrorEnvelope;
      if (payload?.error) {
        kind = payload.error.kind || kind;
        code = payload.error.code;
        message = payload.error.message || message;
      }
    } catch {
      // keep fallback message
    }
    throw new ApiClientError(response.status, kind, message, code);
  }

  const filename = parseDownloadFilename(
    response.headers.get('Content-Disposition'),
    fallbackFilename,
  );
  const blob = await response.blob();
  const blobUrl = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = blobUrl;
  anchor.download = filename;
  anchor.style.display = 'none';
  document.body.appendChild(anchor);
  anchor.click();
  document.body.removeChild(anchor);
  window.setTimeout(() => URL.revokeObjectURL(blobUrl), 30_000);
  return filename;
}

function normalizeManagedSkill(raw: Partial<ManagedSkillItemDto>): ManagedSkillItemDto {
  const slug = String(raw.slug || raw.name || 'skill').trim();
  return {
    slug,
    name: String(raw.name || slug).trim(),
    description: String(raw.description || '').trim(),
    installed_clients: Array.isArray(raw.installed_clients) ? raw.installed_clients : [],
    shared_agents_dir: Boolean(raw.shared_agents_dir),
    readonly: Boolean(raw.readonly),
    subfiles: Array.isArray(raw.subfiles) ? raw.subfiles.map(String) : [],
    locations: Array.isArray(raw.locations)
      ? raw.locations.map((loc) => ({
          client: loc.client,
          path: String(loc.path || ''),
          readonly: Boolean(loc.readonly),
          scope: loc.scope,
        }))
      : [],
    installed_at: raw.installed_at ?? null,
    updated_at: raw.updated_at ?? null,
    source_url: raw.source_url ?? null,
    source_repo: raw.source_repo ?? null,
  };
}

function normalizeSubfileDetail(
  item: SkillSubfileDetailDto | string,
): SkillSubfileDetailDto {
  if (typeof item === 'string') {
    return { rel_path: item, size_bytes: 0 };
  }
  return {
    rel_path: String(item.rel_path || ''),
    size_bytes:
      typeof item.size_bytes === 'number' && Number.isFinite(item.size_bytes)
        ? Math.max(0, item.size_bytes)
        : 0,
    content: item.content ?? null,
  };
}

function normalizeInstructionClient(
  raw: Partial<ClientInstructionDto>,
): ClientInstructionDto {
  const rawText = typeof raw.raw_content === 'string' ? raw.raw_content : '';
  const userText =
    typeof raw.user_content === 'string' ? raw.user_content : rawText;
  return {
    client: (raw.client as ClientSource) || 'antigravity',
    label: String(raw.label || raw.client || ''),
    file_path: String(raw.file_path || ''),
    exists: Boolean(raw.exists),
    raw_content: rawText,
    user_content: userText,
    managed_content: raw.managed_content ?? null,
    char_count:
      typeof raw.char_count === 'number' && Number.isFinite(raw.char_count)
        ? raw.char_count
        : rawText.length,
    line_count:
      typeof raw.line_count === 'number' && Number.isFinite(raw.line_count)
        ? raw.line_count
        : rawText
          ? rawText.split(/\r?\n/).length
          : 0,
    updated_at: raw.updated_at ?? null,
  };
}

export const hubApi = {
  getHealth: () => requestJson<HealthResponse>('/api/v1/health'),

  listIdeas: (params?: { q?: string; status?: string; project_id?: string; limit?: number }) => {
    const qs = new URLSearchParams();
    if (params?.q) qs.set('q', params.q);
    if (params?.status) qs.set('status', params.status);
    if (params?.project_id) qs.set('project_id', params.project_id);
    if (params?.limit !== undefined) qs.set('limit', String(params.limit));
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return requestJson<IdeaDto[]>(`/api/v1/ideas${suffix}`);
  },
  createIdea: (body: CreateIdeaRequest) =>
    requestJson<IdeaDto>('/api/v1/ideas', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updateIdea: (id: string, body: UpdateIdeaRequest) =>
    requestJson<IdeaDto>(`/api/v1/ideas/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  deleteIdea: (id: string) =>
    requestJson<void>(`/api/v1/ideas/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  incubateIdea: (id: string, body: IncubateIdeaRequest = {}) =>
    requestJson<IncubateIdeaResponse>(
      `/api/v1/ideas/${encodeURIComponent(id)}/incubate`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  listProjects: (params?: { status?: string; stalled_only?: boolean; q?: string }) => {
    const qs = new URLSearchParams();
    if (params?.status) qs.set('status', params.status);
    if (params?.stalled_only) qs.set('stalled_only', 'true');
    if (params?.q) qs.set('q', params.q);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return requestJson<ProjectDto[]>(`/api/v1/projects${suffix}`);
  },
  createProject: (body: CreateProjectRequest) =>
    requestJson<ProjectDto>('/api/v1/projects', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updateProject: (id: string, body: UpdateProjectRequest) =>
    requestJson<ProjectDto>(`/api/v1/projects/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  deleteProject: (id: string) =>
    requestJson<void>(`/api/v1/projects/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  discoverProjects: () =>
    requestJson<ProjectDiscoveryResult>('/api/v1/projects/discover'),
  importProjects: (body: ImportProjectsRequest) =>
    requestJson<ImportProjectsResult>('/api/v1/projects/import', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  getGlobalAnalytics: (windowDays = 30) =>
    requestJson<GlobalAnalyticsDto>(
      `/api/v1/analytics/global?window_days=${windowDays}`,
    ),
  getProjectAnalytics: (id: string, windowDays = 30) =>
    requestJson<ProjectAnalyticsDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/analytics?window_days=${windowDays}`,
    ),
  getProjectReview: (id: string, windowDays = 14) =>
    requestJson<OutputReviewCardDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/review?window_days=${windowDays}`,
    ),
  exportChangelog: (id: string, limit = 30) =>
    requestJson<ExportChangelogResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/changelog`,
      {
        method: 'POST',
        body: JSON.stringify({ limit }),
      },
    ),
  getProjectCapsule: (id: string) =>
    requestJson<HandoffCapsuleDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/capsule`,
    ),
  openProjectDir: (id: string) =>
    requestJson<OpenDirResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/open-dir`,
      { method: 'POST' },
    ),
  listProjectHandoffs: (id: string, limit = 10) =>
    requestJson<HandoffDto[]>(
      `/api/v1/projects/${encodeURIComponent(id)}/handoffs?limit=${limit}`,
    ),
  createHandoff: (body: HandoffUpdateInput) =>
    requestJson<HandoffUpdateOutput>('/api/v1/handoffs', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  getGitStatus: (id: string) =>
    requestJson<GitStatusDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/git/status`,
    ),
  createGitSnapshot: (id: string, note?: string) =>
    requestJson<GitSnapshotDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/git/snapshot`,
      {
        method: 'POST',
        body: JSON.stringify(note ? { note } : {}),
      },
    ),
  createGitWip: (id: string, message?: string) =>
    requestJson<GitWipResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/git/wip`,
      {
        method: 'POST',
        body: JSON.stringify(message ? { message } : {}),
      },
    ),
  rollbackGitWip: (id: string, wipRef?: string) =>
    requestJson<GitWipRollbackResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/git/wip-rollback`,
      {
        method: 'POST',
        body: JSON.stringify(wipRef ? { wip_ref: wipRef } : {}),
      },
    ),

  getContextHealth: (id: string) =>
    requestJson<ContextHealthDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/context-health`,
    ),
  slimContext: (id: string, dryRun = false) =>
    requestJson<SlimContextResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/slim`,
      {
        method: 'POST',
        body: JSON.stringify({ dry_run: dryRun }),
      },
    ),
  promoteKnowledge: (id: string, body: PromoteKnowledgeRequest) =>
    requestJson<PromoteKnowledgeResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/promote`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  // Unified + Per-Client Skill Workbench APIs
  getSkillsWorkbench: async (): Promise<SkillWorkbenchResponse> => {
    const raw = await requestJson<{
      skills?: Partial<ManagedSkillItemDto>[];
      client_counts?: Record<string, number>;
    }>('/api/v1/skills/workbench');
    const skills = Array.isArray(raw?.skills)
      ? raw.skills.map(normalizeManagedSkill)
      : [];
    return {
      skills,
      client_counts: raw?.client_counts ?? {},
    };
  },
  getSkillDetail: async (
    slug: string,
    client?: ClientSource,
  ): Promise<SkillDetailDto> => {
    const qs = client ? `?client=${encodeURIComponent(client)}` : '';
    const raw = await requestJson<
      Partial<SkillDetailDto> & { subfiles?: (SkillSubfileDetailDto | string)[] }
    >(`/api/v1/skills/workbench/${encodeURIComponent(slug)}${qs}`);
    return {
      slug: String(raw.slug || slug),
      name: String(raw.name || slug),
      description: String(raw.description || ''),
      body_markdown: String(raw.body_markdown || ''),
      raw_skill_md: String(raw.raw_skill_md || ''),
      frontmatter_valid: raw.frontmatter_valid !== false,
      subfiles: Array.isArray(raw.subfiles)
        ? raw.subfiles.map(normalizeSubfileDetail)
        : [],
      installed_clients: Array.isArray(raw.installed_clients)
        ? raw.installed_clients
        : [],
      locations: Array.isArray(raw.locations) ? raw.locations : [],
      shared_agents_dir: Boolean(raw.shared_agents_dir),
      readonly: Boolean(raw.readonly),
      selected_client: raw.selected_client ?? null,
      installed_at: raw.installed_at ?? null,
      updated_at: raw.updated_at ?? null,
      source_url: raw.source_url ?? null,
      source_repo: raw.source_repo ?? null,
    };
  },
  upsertSkill: (body: UpsertSkillRequest) =>
    requestJson<SkillMutationResponse>('/api/v1/skills/workbench', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  syncSkill: (slug: string, body: SyncSkillRequest) =>
    requestJson<SkillMutationResponse>(
      `/api/v1/skills/workbench/${encodeURIComponent(slug)}/sync`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),
  deleteSkill: (
    slug: string,
    opts: { clients?: ClientSource[]; all?: boolean },
  ) => {
    const qs = new URLSearchParams();
    if (opts.all) {
      qs.set('all', 'true');
    } else if (opts.clients && opts.clients.length > 0) {
      qs.set('clients', opts.clients.join(','));
    }
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return requestJson<SkillMutationResponse>(
      `/api/v1/skills/workbench/${encodeURIComponent(slug)}${suffix}`,
      {
        method: 'DELETE',
      },
    );
  },
  batchDeleteSkills: (body: BatchDeleteSkillsRequest) =>
    requestJson<BatchDeleteSkillsResponse>('/api/v1/skills/workbench/batch-delete', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  // Live Personal Instructions APIs
  getInstructions: async (): Promise<InstructionsOverviewResponse> => {
    const raw = await requestJson<{
      clients?: Partial<ClientInstructionDto>[];
      shared_prompts?: PromptPresetDto[];
    }>('/api/v1/instructions');
    return {
      clients: Array.isArray(raw?.clients)
        ? raw.clients.map(normalizeInstructionClient)
        : [],
      shared_prompts: Array.isArray(raw?.shared_prompts)
        ? raw.shared_prompts
        : [],
    };
  },
  updateClientInstruction: async (
    client: ClientSource,
    body: UpdateClientInstructionRequest,
  ): Promise<ClientInstructionDto> => {
    const raw = await requestJson<
      Partial<ClientInstructionDto> & { instruction?: Partial<ClientInstructionDto> }
    >(`/api/v1/instructions/${encodeURIComponent(client)}`, {
      method: 'PUT',
      body: JSON.stringify(body),
    });
    const inner = raw?.instruction ?? raw;
    return normalizeInstructionClient({ ...inner, client });
  },
  syncInstructions: (body: SyncInstructionsRequest) =>
    requestJson<SyncInstructionsResponse>('/api/v1/instructions/sync', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  // Legacy skills / rules / modular prompt presets
  discoverSkills: () =>
    requestJson<DiscoverSkillsResponse>('/api/v1/skills/discover', {
      method: 'POST',
      body: JSON.stringify({}),
    }),
  importSkills: (canonicalPaths: string[]) =>
    requestJson<ImportSkillsResponse>('/api/v1/skills/import', {
      method: 'POST',
      body: JSON.stringify({ canonical_paths: canonicalPaths }),
    }),
  listSkills: () => requestJson<SkillSummaryDto[]>('/api/v1/skills'),
  getRules: () => requestJson<GlobalRulesDto>('/api/v1/rules'),
  updateRules: (content: string) =>
    requestJson<GlobalRulesDto>('/api/v1/rules', {
      method: 'PUT',
      body: JSON.stringify({ content }),
    }),
  listPrompts: () => requestJson<PromptPresetDto[]>('/api/v1/prompts'),
  createPrompt: (body: CreatePromptPresetRequest) =>
    requestJson<PromptPresetDto>('/api/v1/prompts', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updatePrompt: (id: string, body: UpdatePromptPresetRequest) =>
    requestJson<PromptPresetDto>(`/api/v1/prompts/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  deletePrompt: (id: string) =>
    requestJson<void>(`/api/v1/prompts/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  syncPreview: (projectId?: string) =>
    requestJson<SyncPreviewResponse>('/api/v1/sync/preview', {
      method: 'POST',
      body: JSON.stringify(projectId ? { project_id: projectId } : {}),
    }),
  syncApply: (projectId?: string, targetIds?: string[]) =>
    requestJson<SyncApplyResponse>('/api/v1/sync/apply', {
      method: 'POST',
      body: JSON.stringify({
        ...(projectId ? { project_id: projectId } : {}),
        ...(targetIds ? { target_ids: targetIds } : {}),
      }),
    }),
  syncRollback: (backupId?: string) =>
    requestJson<SyncRollbackResponse>('/api/v1/sync/rollback', {
      method: 'POST',
      body: JSON.stringify(backupId ? { backup_id: backupId } : {}),
    }),
  registerMcp: (clients: McpTargetClient[], commandPath?: string) =>
    requestJson<McpActionResponse>('/api/v1/mcp/register', {
      method: 'POST',
      body: JSON.stringify({
        clients,
        ...(commandPath ? { command_path: commandPath } : {}),
      }),
    }),
  rollbackMcp: (backupId?: string) =>
    requestJson<SyncRollbackResponse>('/api/v1/mcp/rollback', {
      method: 'POST',
      body: JSON.stringify(backupId ? { backup_id: backupId } : {}),
    }),

  indexSessions: () =>
    requestJson<IndexSessionsResponse>('/api/v1/sessions/index', {
      method: 'POST',
      body: JSON.stringify({}),
    }),
  searchSessions: (q: string, client?: ClientSource | '') => {
    const qs = new URLSearchParams();
    const trimmed = q.trim();
    if (trimmed) {
      qs.set('q', trimmed);
      qs.set('limit', '50');
    } else {
      qs.set('recent', 'true');
      qs.set('limit', '40');
    }
    if (client) qs.set('client', client);
    return requestJson<SessionSearchResponse>(
      `/api/v1/sessions/search?${qs.toString()}`,
    );
  },
  getSessionDetail: (id: string, signal?: AbortSignal) =>
    requestJson<SessionDetailDto>(
      `/api/v1/sessions/${encodeURIComponent(id)}`,
      { signal },
    ),
  exportSessionZip: (id: string) =>
    downloadBinary(
      `/api/v1/sessions/${encodeURIComponent(id)}/export`,
      { method: 'GET' },
      `session-${id.slice(0, 8) || 'export'}.zip`,
    ),
  exportSessionsZip: (ids: string[]) =>
    downloadBinary(
      '/api/v1/sessions/export-zip',
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ids }),
      },
      `sessions-export-${ids.length}.zip`,
    ),

  getSettings: () => requestJson<AppSettingsDto>('/api/v1/settings'),
  updateSettings: (body: UpdateSettingsRequest) =>
    requestJson<AppSettingsDto>('/api/v1/settings', {
      method: 'PUT',
      body: JSON.stringify(body),
    }),
  relaySyncNow: () =>
    requestJson<RelaySyncResultDto>('/api/v1/relay/sync-now', {
      method: 'POST',
    }),
  getUsageSummary: (days: number | 'all' = 30, signal?: AbortSignal) =>
    requestJson<UsageSummaryDto>(
      `/api/v1/usage/summary?days=${encodeURIComponent(String(days))}`,
      { signal },
    ),

  getRecentAchievements: (opts?: { days?: number; limit?: number; refresh?: boolean }) => {
    const qs = new URLSearchParams();
    if (opts?.days) qs.set('days', String(opts.days));
    if (opts?.limit) qs.set('limit', String(opts.limit));
    if (opts?.refresh) qs.set('refresh', 'true');
    const q = qs.toString();
    return requestJson<GlobalShippedPulseDto>(`/api/v1/achievements/recent${q ? `?${q}` : ''}`);
  },
  getProjectProgress: (
    id: string,
    opts?: { refresh?: boolean },
    signal?: AbortSignal,
  ) => {
    const qs = new URLSearchParams();
    if (opts?.refresh) qs.set('refresh', 'true');
    const q = qs.toString();
    return requestJson<ProjectProgressDetailDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/progress${q ? `?${q}` : ''}`,
      { signal },
    );
  },
  getGitHubStatus: () => requestJson<GitHubAccountStatusDto>('/api/v1/github/status'),
  getGitHubAuthOptions: () =>
    requestJson<GitHubAuthOptionsDto>('/api/v1/github/auth-options'),
  startGitHubOAuth: (body: StartGitHubOAuthRequest = {}) =>
    requestJson<GitHubOAuthFlowStatusDto>('/api/v1/github/oauth/start', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  getGitHubOAuthStatus: (flowId: string) =>
    requestJson<GitHubOAuthFlowStatusDto>(
      `/api/v1/github/oauth/status/${encodeURIComponent(flowId)}`,
    ),
  cancelGitHubOAuth: (flowId: string) =>
    requestJson<GitHubOAuthFlowStatusDto>(
      `/api/v1/github/oauth/cancel/${encodeURIComponent(flowId)}`,
      { method: 'POST' },
    ),
  connectGitHubCli: () =>
    requestJson<GitHubAccountStatusDto>('/api/v1/github/connect-gh-cli', {
      method: 'POST',
    }),
  saveGitHubToken: (token: string) =>
    requestJson<GitHubAccountStatusDto>('/api/v1/github/token', {
      method: 'PUT',
      body: JSON.stringify({ token }),
    }),
  clearGitHubToken: () =>
    requestJson<GitHubAccountStatusDto>('/api/v1/github/token', {
      method: 'DELETE',
    }),
  listGitHubRepos: (refresh = false) =>
    requestJson<GitHubRepoItemDto[]>(
      `/api/v1/github/repos${refresh ? '?refresh=true' : ''}`,
    ),
  autoMatchGitHub: () =>
    requestJson<GitHubAutoMatchResponse>('/api/v1/github/auto-match', {
      method: 'POST',
      body: JSON.stringify({}),
    }),
  syncProjectGitHub: (id: string) =>
    requestJson<ProjectProgressDetailDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/github/sync`,
      { method: 'POST', body: JSON.stringify({}) },
    ),
  syncAllGitHubRepos: async (
    projectsHint?: ProjectDto[],
  ): Promise<{ synced: number; failed: number }> => {
    await hubApi.listGitHubRepos(true).catch(() => null);
    const list = projectsHint ?? (await hubApi.listProjects().catch(() => []));
    const linked = list
      .filter((p) => Boolean(p.github_repo) && p.status !== 'archived')
      .slice(0, 12);
    if (linked.length === 0) {
      return { synced: 0, failed: 0 };
    }
    const outcomes = await Promise.allSettled(
      linked.map((p) => hubApi.syncProjectGitHub(p.id)),
    );
    let synced = 0;
    let failed = 0;
    for (const outcome of outcomes) {
      if (outcome.status === 'fulfilled') synced += 1;
      else failed += 1;
    }
    return { synced, failed };
  },
  getGitHubPrDetail: (ownerRepo: string, prNumber: number) => {
    const [owner, repo] = ownerRepo.split('/');
    return requestJson<GitHubPrDetailDto>(
      `/api/v1/github/repos/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}/pulls/${prNumber}`,
    );
  },
  getWatcherStatus: () => requestJson<WatcherStatusDto>('/api/v1/sync/watcher-status'),
  triggerAutoSync: (clients?: ClientSource[]) =>
    requestJson<WatcherStatusDto>('/api/v1/sync/trigger', {
      method: 'POST',
      body: JSON.stringify(clients ? { clients } : {}),
    }),
  toggleAutoSyncWatcher: (paused: boolean) =>
    requestJson<WatcherStatusDto>('/api/v1/sync/watcher', {
      method: 'POST',
      body: JSON.stringify({ paused }),
    }),
  listProjectMilestones: (id: string) =>
    requestJson<ProjectMilestoneDto[]>(
      `/api/v1/projects/${encodeURIComponent(id)}/milestones`,
    ),
  createProjectMilestone: (
    id: string,
    body: { title: string; description?: string; status?: MilestoneStatus; sort_order?: number },
  ) =>
    requestJson<ProjectMilestoneDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/milestones`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),
  applyMilestoneTemplate: (id: string, template: 'engineering' | 'research' | 'content') =>
    requestJson<ProjectMilestoneDto[]>(
      `/api/v1/projects/${encodeURIComponent(id)}/milestones/template`,
      {
        method: 'POST',
        body: JSON.stringify({ template }),
      },
    ),
  updateMilestone: (
    milestoneId: string,
    body: { title?: string; description?: string; status?: MilestoneStatus; sort_order?: number },
  ) =>
    requestJson<ProjectMilestoneDto>(
      `/api/v1/milestones/${encodeURIComponent(milestoneId)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(body),
      },
    ),
  deleteMilestone: (milestoneId: string) =>
    requestJson<void>(`/api/v1/milestones/${encodeURIComponent(milestoneId)}`, {
      method: 'DELETE',
    }),
};

export const relayApi = {
  getOverview: (token: string) =>
    requestJson<MobileOverviewResponse>('/api/v1/mobile/overview', {
      headers: {
        Authorization: `Bearer ${token}`,
      },
    }),
  postWebhookIdea: (token: string, body: WebhookIdeaRequest) =>
    requestJson<WebhookIdeaResponse>('/api/v1/webhook/idea', {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${token}`,
      },
      body: JSON.stringify(body),
    }),
};
