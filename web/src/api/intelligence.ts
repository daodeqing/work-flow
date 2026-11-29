import { requestJson } from './client';
import type {
  AdvisorContextBundleDto,
  AdvisorConversationDto,
  AdvisorMessageDto,
  AdvisorReportDto,
  AppendAdvisorMessageRequest,
  BuildAdvisorContextRequest,
  ConfigSnapshotDiffDto,
  ConfigSnapshotDto,
  CreateAdvisorConversationRequest,
  CreateAdvisorReportRequest,
  DevPortItemDto,
  ErrorTriageRequest,
  ErrorTriageResponseDto,
  FrictionReportDto,
  GitWorktreeItemDto,
  HabitExperienceCardDto,
  IdeaRadarResponseDto,
  InstructionAuditOverviewDto,
  OpenDirResponse,
  PatchExperienceCardRequest,
  PortfolioBriefDto,
  ProjectAdvisorBriefDto,
  ProjectHoverTagDto,
  RefreshSkillReputationRequest,
  SanitizeTextResponse,
  SecretScanResponseDto,
  SessionFeedbackTagDto,
  SessionResumeGroupDto,
  SessionSnippetHitDto,
  SimulateSkillTriggerRequest,
  SimulateSkillTriggerResponse,
  SkillAuditOverviewDto,
  SkillReputationDto,
  SkillUserReviewDto,
  SnippetSearchQuery,
  TaskRouteRecommendationDto,
  TaskRouteRequest,
  UpsertExperienceCardRequest,
  UpsertSessionFeedbackRequest,
  UpsertSkillReviewRequest,
  UpsertWorkModeRequest,
  WeeklyRetroDto,
  WorkModeProfileDto,
  WorkflowHabitsDto,
} from '../types/api';

export const intelligenceApi = {
  getHabits: (days = 30) =>
    requestJson<WorkflowHabitsDto>(`/api/v1/intelligence/habits?days=${days}`),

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

  upsertSessionFeedback: (sessionId: string, body: UpsertSessionFeedbackRequest) =>
    requestJson<SessionFeedbackTagDto>(
      `/api/v1/intelligence/sessions/${encodeURIComponent(sessionId)}/feedback`,
      {
        method: 'PUT',
        body: JSON.stringify(body),
      },
    ),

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

  getInstructionsAudit: () =>
    requestJson<InstructionAuditOverviewDto>('/api/v1/intelligence/instructions/audit'),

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

  secretScanProject: (projectId: string) =>
    requestJson<SecretScanResponseDto>(
      `/api/v1/intelligence/projects/${encodeURIComponent(projectId)}/secret-scan`,
      { method: 'POST' },
    ),

  sanitizeText: (text: string) =>
    requestJson<SanitizeTextResponse>('/api/v1/intelligence/sanitize', {
      method: 'POST',
      body: JSON.stringify({ text }),
    }),

  getFrictionReport: (limit = 20) =>
    requestJson<FrictionReportDto>(`/api/v1/intelligence/friction?limit=${limit}`),

  getIdeaRadar: () =>
    requestJson<IdeaRadarResponseDto>('/api/v1/intelligence/idea-radar'),

  searchSnippets: (query: SnippetSearchQuery) => {
    const params = new URLSearchParams();
    if (query.q) params.set('q', query.q);
    if (query.language) params.set('language', query.language);
    if (query.kind) params.set('kind', query.kind);
    if (query.client) params.set('client', query.client);
    if (query.limit) params.set('limit', String(query.limit));
    const qs = params.toString();
    return requestJson<SessionSnippetHitDto[]>(
      `/api/v1/intelligence/snippets${qs ? `?${qs}` : ''}`,
    );
  },

  triageError: (body: ErrorTriageRequest) =>
    requestJson<ErrorTriageResponseDto>('/api/v1/intelligence/error-triage', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  recommendTaskRoute: (body: TaskRouteRequest) =>
    requestJson<TaskRouteRecommendationDto>('/api/v1/intelligence/task-route', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  getWeeklyRetro: (days: 7 | 30 = 7) =>
    requestJson<WeeklyRetroDto>(`/api/v1/intelligence/retro?days=${days}`),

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

  getDevPorts: () => requestJson<DevPortItemDto[]>('/api/v1/system/dev-ports'),
};
