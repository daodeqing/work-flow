import { requestJson } from './client';
import type {
  ApplyRolePresetRequest,
  CreatePipelineRunRequest,
  CreatePipelineSliceRequest,
  CreateSliceWorktreeRequest,
  GuardrailTemplateDto,
  MergeArchiveSliceRequest,
  MergeDryRunDto,
  PipelineGuardrailClient,
  PipelineReviewDto,
  PipelineRoleProfileDto,
  PipelineRunDetailDto,
  PipelineRunDto,
  PipelineSliceDto,
  RecordDesignDecisionRequest,
  RequestSliceReworkRequest,
  SpawnCleanupSliceRequest,
  SubmitMainVerifyRequest,
  SubmitRunAuditRequest,
  SubmitSliceEvidenceRequest,
  SubmitSliceReviewRequest,
  TriageReviewRequest,
  UpdatePipelineRunRequest,
  UpdatePipelineSliceRequest,
  UpdateRoleProfileRequest,
  WorktreeSessionCandidateDto,
} from '../types/api';

export const pipelineApi = {
  // Role routing matrix
  listRoles: () =>
    requestJson<PipelineRoleProfileDto[]>('/api/v1/pipeline/roles'),

  updateRole: (roleKey: string, body: UpdateRoleProfileRequest) =>
    requestJson<PipelineRoleProfileDto>(
      `/api/v1/pipeline/roles/${encodeURIComponent(roleKey)}`,
      {
        method: 'PUT',
        body: JSON.stringify(body),
      },
    ),

  applyRolePreset: (body: ApplyRolePresetRequest) =>
    requestJson<PipelineRoleProfileDto[]>('/api/v1/pipeline/roles/preset', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  // Pipeline runs
  listRuns: (projectId?: string) => {
    const query = projectId
      ? `?project_id=${encodeURIComponent(projectId)}`
      : '';
    return requestJson<PipelineRunDto[]>(`/api/v1/pipeline/runs${query}`);
  },

  createRun: (body: CreatePipelineRunRequest) =>
    requestJson<PipelineRunDetailDto>('/api/v1/pipeline/runs', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  getRun: (id: string) =>
    requestJson<PipelineRunDetailDto>(
      `/api/v1/pipeline/runs/${encodeURIComponent(id)}`,
    ),

  getRunDetail: (id: string) =>
    requestJson<PipelineRunDetailDto>(
      `/api/v1/pipeline/runs/${encodeURIComponent(id)}`,
    ),

  updateRun: (id: string, body: UpdatePipelineRunRequest) =>
    requestJson<PipelineRunDto>(
      `/api/v1/pipeline/runs/${encodeURIComponent(id)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(body),
      },
    ),

  deleteRun: (id: string) =>
    requestJson<void>(`/api/v1/pipeline/runs/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  // Slices & hard-gated lifecycle
  createSlice: (runId: string, body: CreatePipelineSliceRequest) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/runs/${encodeURIComponent(runId)}/slices`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  updateSlice: (id: string, body: UpdatePipelineSliceRequest) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(id)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(body),
      },
    ),

  deleteSlice: (id: string) =>
    requestJson<void>(`/api/v1/pipeline/slices/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  commitPlan: (sliceId: string) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/commit-plan`,
      { method: 'POST' },
    ),

  recordDesignDecision: (sliceId: string, body: RecordDesignDecisionRequest) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/design-decision`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  createWorktree: (sliceId: string, body: CreateSliceWorktreeRequest = {}) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/worktree`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  submitEvidence: (sliceId: string, body: SubmitSliceEvidenceRequest) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/evidence`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  submitReview: (sliceId: string, body: SubmitSliceReviewRequest) =>
    requestJson<PipelineReviewDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/reviews`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  submitSliceReview: (sliceId: string, body: SubmitSliceReviewRequest) =>
    requestJson<PipelineReviewDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/reviews`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  requestRework: (sliceId: string, body: RequestSliceReworkRequest = {}) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/rework`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  mergeDryRun: (sliceId: string) =>
    requestJson<MergeDryRunDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/merge-dry-run`,
    ),

  submitMainVerify: (sliceId: string, body: SubmitMainVerifyRequest) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/main-verify`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  mergeArchive: (sliceId: string, body: MergeArchiveSliceRequest = {}) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/merge-archive`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  mergeAndArchive: (sliceId: string, body: MergeArchiveSliceRequest = {}) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/merge-archive`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  revertMerged: (sliceId: string) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/revert`,
      { method: 'POST' },
    ),

  findCandidateSessions: (sliceId: string) =>
    requestJson<WorktreeSessionCandidateDto[]>(
      `/api/v1/pipeline/slices/${encodeURIComponent(sliceId)}/candidate-sessions`,
    ),

  // Periodic hygiene audits & verifier triage
  submitRunAudit: (runId: string, body: SubmitRunAuditRequest) =>
    requestJson<PipelineReviewDto>(
      `/api/v1/pipeline/runs/${encodeURIComponent(runId)}/audits`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  triageAudit: (reviewId: string, body: TriageReviewRequest) =>
    requestJson<PipelineReviewDto>(
      `/api/v1/pipeline/reviews/${encodeURIComponent(reviewId)}/triage`,
      {
        method: 'PATCH',
        body: JSON.stringify(body),
      },
    ),

  triageReview: (reviewId: string, body: TriageReviewRequest) =>
    requestJson<PipelineReviewDto>(
      `/api/v1/pipeline/reviews/${encodeURIComponent(reviewId)}/triage`,
      {
        method: 'PATCH',
        body: JSON.stringify(body),
      },
    ),

  spawnCleanup: (reviewId: string, body: SpawnCleanupSliceRequest = {}) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/reviews/${encodeURIComponent(reviewId)}/spawn-cleanup`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  spawnCleanupSlice: (reviewId: string, body: SpawnCleanupSliceRequest = {}) =>
    requestJson<PipelineSliceDto>(
      `/api/v1/pipeline/reviews/${encodeURIComponent(reviewId)}/spawn-cleanup`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    ),

  // 4-client read-only guardrail templates
  getGuardrailTemplate: (client: PipelineGuardrailClient) =>
    requestJson<GuardrailTemplateDto>(
      `/api/v1/pipeline/guardrail-templates?client=${encodeURIComponent(client)}`,
    ),
};
