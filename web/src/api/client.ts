import type {
  AppSettingsDto,
  BatchDeleteSkillsRequest,
  BatchDeleteSkillsResponse,
  ClientDiagnosticsOverviewDto,
  ClientInstructionDto,
  ClientSource,
  CreateIdeaRequest,
  CreateProjectRequest,
  CreatePromptPresetRequest,
  DecisionsUsageSummaryDto,
  DeleteProjectAgentFileRequest,
  DeleteProjectAgentFileResponse,
  ExecuteSkillInstallRequest,
  ExtraClientInstructionDto,
  GitHubAccountStatusDto,
  GitHubAuthOptionsDto,
  GitHubAutoMatchResponse,
  GitHubOAuthFlowStatusDto,
  GitHubPrDetailDto,
  GitHubRepoItemDto,
  GlobalAnalyticsDto,
  GlobalShippedPulseDto,
  HandoffCapsuleDto,
  HandoffUpdateInput,
  HandoffUpdateOutput,
  HealthResponse,
  IdeaDto,
  ImportGitHubReposRequest,
  ImportGitHubReposResponse,
  ImportProjectsRequest,
  ImportProjectsResult,
  IncubateIdeaRequest,
  IncubateIdeaResponse,
  InstallSkillBundleResponse,
  InstructionsOverviewResponse,
  ManagedSkillItemDto,
  McpActionResponse,
  McpTargetClient,
  MilestoneStatus,
  MobileOverviewResponse,
  OpenDirResponse,
  PreviewSkillInstallResponse,
  ProjectAgentFileDto,
  ProjectAgentsOverviewResponse,
  ProjectAnalyticsDto,
  ProjectDiscoveryResult,
  ProjectDto,
  ProjectMilestoneDto,
  ProjectProgressDetailDto,
  PromptPresetDto,
  RelaySyncResultDto,
  SkillDetailDto,
  SkillMutationResponse,
  SkillSearchResponseDto,
  SkillSubfileDetailDto,
  SkillSummaryDto,
  SkillWorkbenchResponse,
  SlimContextResponse,
  StartGitHubOAuthRequest,
  SyncInstructionsRequest,
  SyncInstructionsResponse,
  SyncPreviewResponse,
  SyncRollbackResponse,
  SyncSkillRequest,
  TestDecisionsRequest,
  TestDecisionsResponse,
  UpdateClientInstructionRequest,
  UpdateIdeaRequest,
  UpdateProjectAgentFileRequest,
  UpdateProjectRequest,
  UpdatePromptPresetRequest,
  UpdateSettingsRequest,
  UpsertSkillRequest,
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

function normalizeExtraInstructionClient(
  raw: Partial<ExtraClientInstructionDto>,
): ExtraClientInstructionDto {
  const base = normalizeInstructionClient(raw as Partial<ClientInstructionDto>);
  return {
    ...base,
    client: String(raw.client || ''),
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
  getProjectCapsule: (id: string) =>
    requestJson<HandoffCapsuleDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/capsule`,
    ),
  getProjectVerifications: (id: string, limit = 10) =>
    requestJson<import('../types/api').ProjectVerificationsResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/verifications?limit=${limit}`,
    ),
  recordProjectVerification: (
    id: string,
    body: import('../types/api').RecordVerificationRequest,
  ) =>
    requestJson<import('../types/api').CommitVerificationDto>(
      `/api/v1/projects/${encodeURIComponent(id)}/verifications`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),
  openProjectDir: (id: string) =>
    requestJson<OpenDirResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/open-dir`,
      { method: 'POST' },
    ),
  createHandoff: (body: HandoffUpdateInput) =>
    requestJson<HandoffUpdateOutput>('/api/v1/handoffs', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  slimContext: (id: string, dryRun = false) =>
    requestJson<SlimContextResponse>(
      `/api/v1/projects/${encodeURIComponent(id)}/slim`,
      {
        method: 'POST',
        body: JSON.stringify({ dry_run: dryRun }),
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
  listSkillBackups: (slug: string) =>
    requestJson<import('../types/api').SkillBackupItemDto[]>(
      `/api/v1/skills/workbench/${encodeURIComponent(slug)}/backups`,
    ),
  diffSkillBackup: (slug: string, backupId: string, client?: ClientSource) => {
    const qs = client ? `?client=${encodeURIComponent(client)}` : '';
    return requestJson<import('../types/api').SkillBackupDiffResponse>(
      `/api/v1/skills/workbench/${encodeURIComponent(slug)}/backups/${encodeURIComponent(backupId)}/diff${qs}`,
    );
  },
  restoreSkillBackup: (
    slug: string,
    body: import('../types/api').RestoreSkillBackupRequest,
  ) =>
    requestJson<import('../types/api').RestoreSkillBackupResponse>(
      `/api/v1/skills/workbench/${encodeURIComponent(slug)}/restore`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  // Live Personal Instructions APIs
  getInstructions: async (): Promise<InstructionsOverviewResponse> => {
    const raw = await requestJson<{
      clients?: Partial<ClientInstructionDto>[];
      extra_clients?: Partial<ExtraClientInstructionDto>[];
      shared_prompts?: PromptPresetDto[];
    }>('/api/v1/instructions');
    return {
      clients: Array.isArray(raw?.clients)
        ? raw.clients.map(normalizeInstructionClient)
        : [],
      extra_clients: Array.isArray(raw?.extra_clients)
        ? raw.extra_clients.map(normalizeExtraInstructionClient)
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
  updateExtraClientInstruction: async (
    clientId: string,
    body: UpdateClientInstructionRequest,
  ): Promise<ExtraClientInstructionDto> => {
    const raw = await requestJson<
      Partial<ExtraClientInstructionDto> & { instruction?: Partial<ExtraClientInstructionDto> }
    >(`/api/v1/instructions/${encodeURIComponent(clientId)}`, {
      method: 'PUT',
      body: JSON.stringify(body),
    });
    const inner = raw?.instruction ?? raw;
    return normalizeExtraInstructionClient({ ...inner, client: clientId });
  },
  syncInstructions: (body: SyncInstructionsRequest) =>
    requestJson<SyncInstructionsResponse>('/api/v1/instructions/sync', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  listProjectAgentFiles: () =>
    requestJson<ProjectAgentsOverviewResponse>('/api/v1/instructions/projects'),
  updateProjectAgentFile: (body: UpdateProjectAgentFileRequest) =>
    requestJson<ProjectAgentFileDto>('/api/v1/instructions/projects', {
      method: 'PUT',
      body: JSON.stringify(body),
    }),
  deleteProjectAgentFile: (body: DeleteProjectAgentFileRequest) =>
    requestJson<DeleteProjectAgentFileResponse>('/api/v1/instructions/projects', {
      method: 'DELETE',
      body: JSON.stringify(body),
    }),

  // Legacy skills / modular prompt presets
  listSkills: () => requestJson<SkillSummaryDto[]>('/api/v1/skills'),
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

  getSettings: () => requestJson<AppSettingsDto>('/api/v1/settings'),
  updateSettings: (body: UpdateSettingsRequest) =>
    requestJson<AppSettingsDto>('/api/v1/settings', {
      method: 'PUT',
      body: JSON.stringify(body),
    }),
  testDecisions: (body: TestDecisionsRequest = {}) =>
    requestJson<TestDecisionsResponse>('/api/v1/decisions/test', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  relaySyncNow: () =>
    requestJson<RelaySyncResultDto>('/api/v1/relay/sync-now', {
      method: 'POST',
    }),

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
  importGitHubRepos: (body: ImportGitHubReposRequest) =>
    requestJson<ImportGitHubReposResponse>('/api/v1/github/import', {
      method: 'POST',
      body: JSON.stringify(body),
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
  getDecisionsUsage: () => requestJson<DecisionsUsageSummaryDto>('/api/v1/decisions/usage'),
  resetDecisionsUsage: (currentKeyOnly = true) =>
    requestJson<DecisionsUsageSummaryDto>('/api/v1/decisions/usage/reset', {
      method: 'POST',
      body: JSON.stringify({ current_key_only: currentKeyOnly }),
    }),
  getClientDiagnostics: () =>
    requestJson<ClientDiagnosticsOverviewDto>('/api/v1/clients/diagnostics'),
  dismissClientDiagnostic: (clientId: string, code: string) =>
    requestJson<ClientDiagnosticsOverviewDto>('/api/v1/clients/diagnostics/dismiss', {
      method: 'POST',
      body: JSON.stringify({ client_id: clientId, code }),
    }),
  restoreClientDiagnostic: (clientId: string, code: string) =>
    requestJson<ClientDiagnosticsOverviewDto>('/api/v1/clients/diagnostics/dismiss', {
      method: 'DELETE',
      body: JSON.stringify({ client_id: clientId, code }),
    }),
  searchSkills: (q: string) =>
    requestJson<SkillSearchResponseDto>(`/api/v1/skills/search?q=${encodeURIComponent(q)}`),
  previewSkillInstall: (source: string) =>
    requestJson<PreviewSkillInstallResponse>('/api/v1/skills/install/preview', {
      method: 'POST',
      body: JSON.stringify({ source }),
    }),
  executeSkillInstall: (req: ExecuteSkillInstallRequest) =>
    requestJson<InstallSkillBundleResponse>('/api/v1/skills/install', {
      method: 'POST',
      body: JSON.stringify(req),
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
