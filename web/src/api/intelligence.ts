import { requestJson } from './client';
import type {
  AdvisorContextBundleDto,
  AdvisorConversationDto,
  AdvisorMessageDto,
  AdvisorReportDto,
  AppendAdvisorMessageRequest,
  BatchUpdateSkillRoutingResponse,
  BuildAdvisorContextRequest,
  ConfigSnapshotDiffDto,
  ConfigSnapshotDto,
  CreateAdvisorConversationRequest,
  CreateAdvisorReportRequest,
  ErrorTriageRequest,
  ErrorTriageResponseDto,
  GitWorktreeItemDto,
  GuardrailClient,
  GuardrailTemplateDto,
  HabitExperienceCardDto,
  InstructionAuditOverviewDto,
  OpenDirResponse,
  PatchExperienceCardRequest,
  PortfolioBriefDto,
  ProjectAdvisorBriefDto,
  ProjectHoverTagDto,
  RefreshSkillReputationRequest,
  SanitizeTextResponse,
  SessionResumeGroupDto,
  SimulateSkillTriggerRequest,
  SimulateSkillTriggerResponse,
  SkillAuditOverviewDto,
  SkillReputationDto,
  SkillRoutingMode,
  SkillRoutingPolicyDto,
  SkillUserReviewDto,
  SyncWfSkillRouterRequest,
  SyncWfSkillRouterResponse,
  UpsertExperienceCardRequest,
  UpsertSkillReviewRequest,
  UpsertWorkModeRequest,
  WfSkillRouteResponse,
  WfSkillRouterStatusResponse,
  WorkModeProfileDto,
  WorkflowHabitsDto,
} from '../types/api';

export const intelligenceApi = {
  getHabits: (days = 30, refresh = false) =>
    requestJson<WorkflowHabitsDto>(
      `/api/v1/intelligence/habits?days=${days}${refresh ? '&refresh=true' : ''}`,
    ),

  getProjectHoverTags: () =>
    requestJson<Record<string, ProjectHoverTagDto>>('/api/v1/intelligence/project-tags'),

  listExperiences: (includeDismissed = false) =>
    requestJson<HabitExperienceCardDto[]>(
      `/api/v1/intelligence/experiences?include_dismissed=${includeDismissed}`,
    ),

  createExperience: (body: UpsertExperienceCardRequest) =>
    requestJson<HabitExperienceCardDto>('/api/v1/intelligence/experiences', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  patchExperience: (id: string, body: PatchExperienceCardRequest) =>
    requestJson<HabitExperienceCardDto>(
      `/api/v1/intelligence/experiences/${encodeURIComponent(id)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(body),
      },
    ),

  deleteExperience: (id: string) =>
    requestJson<void>(`/api/v1/intelligence/experiences/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  listWorkModes: () =>
    requestJson<WorkModeProfileDto[]>('/api/v1/intelligence/work-modes'),

  upsertWorkMode: (body: UpsertWorkModeRequest) =>
    requestJson<WorkModeProfileDto>('/api/v1/intelligence/work-modes', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  activateWorkMode: (id: string) =>
    requestJson<WorkModeProfileDto>(
      `/api/v1/intelligence/work-modes/${encodeURIComponent(id)}/activate`,
      { method: 'POST' },
    ),

  deleteWorkMode: (id: string) =>
    requestJson<void>(`/api/v1/intelligence/work-modes/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  listSessionResumeGroups: (limit = 50) =>
    requestJson<SessionResumeGroupDto[]>(
      `/api/v1/intelligence/sessions/resume-groups?limit=${limit}`,
    ),

  getSkillsAudit: () =>
    requestJson<SkillAuditOverviewDto>('/api/v1/intelligence/skills/audit'),

  refreshSkillReputation: (slug: string, body: RefreshSkillReputationRequest = {}) =>
    requestJson<SkillReputationDto>(
      `/api/v1/intelligence/skills/${encodeURIComponent(slug)}/refresh-reputation`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  upsertSkillReview: (slug: string, body: UpsertSkillReviewRequest) =>
    requestJson<SkillUserReviewDto>(
      `/api/v1/intelligence/skills/${encodeURIComponent(slug)}/review`,
      {
        method: 'PUT',
        body: JSON.stringify(body),
      },
    ),

  simulateSkillTrigger: (body: SimulateSkillTriggerRequest) =>
    requestJson<SimulateSkillTriggerResponse>('/api/v1/intelligence/skills/simulate-trigger', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  updateSkillRouting: (slug: string, mode: SkillRoutingMode) =>
    requestJson<SkillRoutingPolicyDto>(
      `/api/v1/intelligence/skills/${encodeURIComponent(slug)}/routing`,
      {
        method: 'PUT',
        body: JSON.stringify({ mode }),
      },
    ),

  batchUpdateSkillRouting: (slugs: string[], mode: SkillRoutingMode) =>
    requestJson<BatchUpdateSkillRoutingResponse>('/api/v1/intelligence/skills/routing/batch', {
      method: 'POST',
      body: JSON.stringify({ slugs, mode }),
    }),

  getInstructionsAudit: () =>
    requestJson<InstructionAuditOverviewDto>('/api/v1/intelligence/instructions/audit'),

  getGuardrailTemplate: (client: GuardrailClient) =>
    requestJson<GuardrailTemplateDto>(
      `/api/v1/intelligence/instructions/guardrail-template?client=${encodeURIComponent(client)}`,
    ),

  listSnapshots: () =>
    requestJson<ConfigSnapshotDto[]>('/api/v1/intelligence/snapshots'),

  createSnapshot: (label: string, note?: string) =>
    requestJson<ConfigSnapshotDto>('/api/v1/intelligence/snapshots', {
      method: 'POST',
      body: JSON.stringify({ label, note }),
    }),

  diffSnapshot: (id: string) =>
    requestJson<ConfigSnapshotDiffDto>(
      `/api/v1/intelligence/snapshots/${encodeURIComponent(id)}/diff`,
    ),

  getPortfolioBrief: () =>
    requestJson<PortfolioBriefDto>('/api/v1/intelligence/portfolio'),

  getProjectBrief: (projectId: string) =>
    requestJson<ProjectAdvisorBriefDto>(
      `/api/v1/intelligence/projects/${encodeURIComponent(projectId)}/brief`,
    ),

  getProjectWorktrees: (projectId: string) =>
    requestJson<GitWorktreeItemDto[]>(
      `/api/v1/intelligence/projects/${encodeURIComponent(projectId)}/worktrees`,
    ),

  openProjectWorktree: (projectId: string, path: string) =>
    requestJson<OpenDirResponse>(
      `/api/v1/intelligence/projects/${encodeURIComponent(projectId)}/worktrees/open`,
      {
        method: 'POST',
        body: JSON.stringify({ path }),
      },
    ),

  sanitizeText: (text: string) =>
    requestJson<SanitizeTextResponse>('/api/v1/intelligence/sanitize', {
      method: 'POST',
      body: JSON.stringify({ text }),
    }),

  triageError: (body: ErrorTriageRequest) =>
    requestJson<ErrorTriageResponseDto>('/api/v1/intelligence/error-triage', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  buildAdvisorContext: (body: BuildAdvisorContextRequest) =>
    requestJson<AdvisorContextBundleDto>('/api/v1/intelligence/advisor/context', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  listAdvisorReports: (kind?: string, limit = 30) => {
    const params = new URLSearchParams();
    if (kind) params.set('kind', kind);
    params.set('limit', String(limit));
    return requestJson<AdvisorReportDto[]>(
      `/api/v1/intelligence/advisor/reports?${params.toString()}`,
    );
  },

  createAdvisorReport: (body: CreateAdvisorReportRequest) =>
    requestJson<AdvisorReportDto>('/api/v1/intelligence/advisor/reports', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  patchAdvisorReport: (id: string, pinned: boolean) =>
    requestJson<AdvisorReportDto>(
      `/api/v1/intelligence/advisor/reports/${encodeURIComponent(id)}`,
      {
        method: 'PATCH',
        body: JSON.stringify({ pinned }),
      },
    ),

  deleteAdvisorReport: (id: string) =>
    requestJson<void>(
      `/api/v1/intelligence/advisor/reports/${encodeURIComponent(id)}`,
      { method: 'DELETE' },
    ),

  listAdvisorConversations: () =>
    requestJson<AdvisorConversationDto[]>('/api/v1/intelligence/advisor/conversations'),

  createAdvisorConversation: (body: CreateAdvisorConversationRequest) =>
    requestJson<AdvisorConversationDto>('/api/v1/intelligence/advisor/conversations', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  deleteAdvisorConversation: (id: string) =>
    requestJson<void>(
      `/api/v1/intelligence/advisor/conversations/${encodeURIComponent(id)}`,
      { method: 'DELETE' },
    ),

  listAdvisorMessages: (conversationId: string) =>
    requestJson<AdvisorMessageDto[]>(
      `/api/v1/intelligence/advisor/conversations/${encodeURIComponent(conversationId)}/messages`,
    ),

  appendAdvisorMessage: (conversationId: string, body: AppendAdvisorMessageRequest) =>
    requestJson<AdvisorMessageDto>(
      `/api/v1/intelligence/advisor/conversations/${encodeURIComponent(conversationId)}/messages`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  resolveEffectiveRules: (body: import('../types/intelligence').ResolveEffectiveRulesRequest) =>
    requestJson<import('../types/intelligence').ResolveEffectiveRulesResponse>(
      '/api/v1/intelligence/rules/resolve',
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  listMcpInventory: (projectId?: string | null) => {
    const qs = projectId ? `?project_id=${encodeURIComponent(projectId)}` : '';
    return requestJson<import('../types/intelligence').McpInventoryResponse>(
      `/api/v1/mcp/inventory${qs}`,
    );
  },

  probeMcpServer: (body: import('../types/intelligence').McpProbeRequest) =>
    requestJson<import('../types/intelligence').McpProbeResultDto>('/api/v1/mcp/probe', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  getSkillRouterStatus: () =>
    requestJson<WfSkillRouterStatusResponse>('/api/v1/skills/router-status'),

  syncSkillRouter: (body: SyncWfSkillRouterRequest = {}) =>
    requestJson<SyncWfSkillRouterResponse>('/api/v1/skills/sync-router', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  routeSkill: (body: { task: string; client?: string | null; limit?: number; include_pinned?: boolean }) =>
    requestJson<WfSkillRouteResponse>('/api/v1/skills/route', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
};
