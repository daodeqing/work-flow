export type PipelineRoleKey =
  | 'orchestrator'
  | 'implementer'
  | 'reviewer_frontend'
  | 'reviewer_backend'
  | 'auditor_hygiene'
  | 'verifier_triage'
  | string;

export type PipelineExecutionMode =
  | 'cli_readonly'
  | 'cli_implement'
  | 'ecpa_api'
  | 'manual_dispatch'
  | string;

export type PipelineRolePreset =
  | 'balanced_split'
  | 'cli_readonly_first'
  | 'ecpa_hybrid';

export type PipelineTier = 'fast' | 'standard' | 'flagship' | string;

export type PipelineRunStatus = 'active' | 'paused' | 'completed' | 'archived' | string;

export type PipelineSliceScopeKind =
  | 'frontend'
  | 'backend'
  | 'fullstack'
  | 'design_mockup'
  | 'hygiene'
  | string;

export type PipelineSliceStatus =
  | 'draft_contract'
  | 'plan_committed'
  | 'design_review'
  | 'in_worktree'
  | 'evidence_ready'
  | 'in_review'
  | 'rework'
  | 'main_verify'
  | 'merged_archived'
  | string;

export type PipelineAuditKind =
  | 'global_hygiene'
  | 'a11y_audit'
  | 'scalability_audit';

export type PipelineReviewKind =
  | 'frontend'
  | 'backend'
  | 'design'
  | PipelineAuditKind
  | string;

export type PipelineReviewVerdict =
  | 'approved'
  | 'changes_requested'
  | 'audit_recorded'
  | string;

export type PipelineFindingSeverity = 'critical' | 'high' | 'medium' | 'low' | 'info' | string;

export type PipelineFindingStatus = 'raw' | 'verified_true' | 'false_positive' | 'fixed' | string;

export type PipelineGuardrailClient = 'antigravity' | 'codex' | 'claude' | 't3';

export interface RoleCapabilityProfileDto {
  minContextK: number;
  needsReasoning: boolean;
  needsVision: boolean;
  sandboxMode: string;
}

export interface RoleFallbackEntryDto {
  client: string;
  mode: string;
  model_id: string;
  reasoning_effort: string;
}

export interface RolePrecisionStatsDto {
  model_id: string;
  total_reviews: number;
  total_findings: number;
  verified_true: number;
  false_positive: number;
  precision_pct: number | null;
}

export interface PipelineRoleProfileDto {
  role_key: PipelineRoleKey;
  display_name: string;
  description: string;
  capability_profile: RoleCapabilityProfileDto;
  preferred_client: string;
  execution_mode: PipelineExecutionMode;
  model_id: string;
  reasoning_effort: string;
  sandbox_policy: string;
  fallback_chain: RoleFallbackEntryDto[];
  shadow_client: string;
  shadow_mode: string;
  shadow_model_id: string;
  shadow_reasoning_effort: string;
  system_guardrails: string;
  precision_stats: RolePrecisionStatsDto[];
  updated_at: string;
}

export interface UpdateRoleProfileRequest {
  display_name?: string;
  description?: string;
  capability_profile?: RoleCapabilityProfileDto;
  preferred_client?: string;
  execution_mode?: string;
  model_id?: string;
  reasoning_effort?: string;
  sandbox_policy?: string;
  fallback_chain?: RoleFallbackEntryDto[];
  shadow_client?: string;
  shadow_mode?: string;
  shadow_model_id?: string;
  shadow_reasoning_effort?: string;
  system_guardrails?: string;
}

export interface ApplyRolePresetRequest {
  preset: PipelineRolePreset;
}

export interface PipelineRunDto {
  id: string;
  project_id: string;
  project_name: string;
  project_local_path: string | null;
  title: string;
  tier: PipelineTier;
  plan_doc_path: string;
  base_branch: string;
  completed_slices_since_audit: number;
  audit_cadence: number;
  audit_due: boolean;
  status: PipelineRunStatus;
  slices_total: number;
  slices_merged: number;
  created_at: string;
  updated_at: string;
}

export interface SliceDesignOptionDto {
  id: string;
  label: string;
  preview_path?: string | null;
  summary: string;
}

export interface PreflightCheckItemDto {
  rule: string;
  severity: 'blocking' | 'warning' | string;
  file_path: string | null;
  line: number | null;
  detail: string;
}

export interface PreflightReportDto {
  passed: boolean;
  blocking_count: number;
  warning_count: number;
  inferred_scope_kind: string;
  required_reviews: string[];
  risk_level: string;
  changed_files: string[];
  checks: PreflightCheckItemDto[];
  checked_at: string;
}

export interface SliceEvidenceItemDto {
  command: string;
  exit_code: number;
  output_excerpt: string;
  recorded_at: string;
}

export interface SliceMainVerifyDto {
  command: string;
  exit_code: number;
  output_excerpt: string;
  ui_verified: boolean;
  recorded_at: string;
}

export interface PipelineFindingInput {
  severity?: string;
  category?: string;
  file?: string | null;
  line?: number | null;
  line_end?: number | null;
  summary: string;
  detail?: string | null;
  evidence_snippet?: string | null;
  suggestion?: string | null;
}

export interface PipelineFindingDto {
  id: string;
  review_id: string;
  slice_id: string | null;
  severity: PipelineFindingSeverity;
  category: string;
  file: string | null;
  line: number | null;
  line_end: number | null;
  summary: string;
  detail: string;
  evidence_snippet: string | null;
  suggestion: string | null;
  grounding_status: string;
  status: PipelineFindingStatus;
  triage_note: string | null;
  verified_by_session_id: string | null;
  spawned_slice_id: string | null;
}

export interface PipelineReviewDto {
  id: string;
  run_id: string;
  slice_id: string | null;
  review_kind: PipelineReviewKind;
  reviewer_role: string;
  reviewer_client: string;
  reviewer_mode: string;
  reviewer_model: string;
  reviewer_reasoning: string;
  reviewer_session_id: string | null;
  reviewed_commit_sha: string | null;
  is_shadow: boolean;
  same_family_warning: boolean;
  verdict: PipelineReviewVerdict;
  summary: string;
  findings: PipelineFindingDto[];
  raw_report_markdown: string;
  duration_ms: number;
  round: number;
  created_at: string;
}

export interface SliceConflictOverlapDto {
  other_slice_id: string;
  other_slice_seq: number;
  other_slice_title: string;
  overlapping_globs: string[];
}

export interface PipelineSliceDto {
  id: string;
  run_id: string;
  project_id: string;
  seq: number;
  title: string;
  scope_kind: PipelineSliceScopeKind;
  detected_diff_scope: string | null;
  allowed_globs: string[];
  forbidden_globs: string[];
  depends_on: string[];
  changed_files: string[];
  required_reviews: string[];
  contract_markdown: string;
  guardrails: string[];
  acceptance_criteria: string[];
  design_options: SliceDesignOptionDto[];
  design_selected_option: string;
  design_decision_note: string;
  status: PipelineSliceStatus;
  worktree_path: string | null;
  temp_branch: string | null;
  merge_commit_sha: string | null;
  archive_ref: string | null;
  implementer_client: string | null;
  implementer_model: string | null;
  implementer_session_id: string | null;
  evidence_commit_sha: string | null;
  preflight_report: PreflightReportDto | null;
  rework_round: number;
  evidence: SliceEvidenceItemDto[];
  main_verify: SliceMainVerifyDto | null;
  runtime_smoke_confirmed: boolean;
  reviews: PipelineReviewDto[];
  conflict_overlaps: SliceConflictOverlapDto[];
  dispatch_prompt: string;
  created_at: string;
  updated_at: string;
}

export interface PipelineRunDetailDto {
  run: PipelineRunDto;
  slices: PipelineSliceDto[];
  run_audits: PipelineReviewDto[];
  roles: PipelineRoleProfileDto[];
}

export interface GuardrailTemplateDto {
  client: string;
  file_name: string;
  markdown: string;
}

export interface WorktreeSessionCandidateDto {
  session_id: string;
  client: string;
  title: string;
  primary_model: string | null;
  updated_at: string | null;
  workspace_path: string;
}

export interface MergeDryRunDto {
  clean: boolean;
  base_branch: string;
  slice_branch: string;
  conflict_files: string[];
  summary: string;
}

export interface CreatePipelineRunRequest {
  project_id: string;
  title: string;
  tier?: PipelineTier;
  base_branch?: string;
  audit_cadence?: number;
  plan_doc_path?: string;
}

export interface UpdatePipelineRunRequest {
  title?: string;
  tier?: PipelineTier;
  base_branch?: string;
  audit_cadence?: number;
  status?: PipelineRunStatus;
  plan_doc_path?: string;
}

export interface CreatePipelineSliceRequest {
  title: string;
  scope_kind?: PipelineSliceScopeKind;
  contract_markdown?: string;
  allowed_globs?: string[];
  forbidden_globs?: string[];
  depends_on?: string[];
  guardrails?: string[];
  acceptance_criteria?: string[];
  design_options?: SliceDesignOptionDto[];
  require_design_review?: boolean;
}

export interface UpdatePipelineSliceRequest {
  title?: string;
  scope_kind?: PipelineSliceScopeKind;
  contract_markdown?: string;
  allowed_globs?: string[];
  forbidden_globs?: string[];
  depends_on?: string[];
  guardrails?: string[];
  acceptance_criteria?: string[];
  design_options?: SliceDesignOptionDto[];
  implementer_client?: string;
  implementer_model?: string;
  implementer_session_id?: string;
}

export interface CreateSliceWorktreeRequest {
  base_branch?: string;
  branch_name?: string;
  worktree_dir?: string;
}

export interface RecordDesignDecisionRequest {
  selected_option: string;
  decision_note?: string;
}

export interface SubmitSliceEvidenceRequest {
  command: string;
  exit_code: number;
  output_excerpt: string;
  implementer_client?: string;
  implementer_model?: string;
  implementer_session_id?: string;
  waive_preflight_reason?: string;
}

export interface SubmitSliceReviewRequest {
  review_kind: PipelineReviewKind;
  reviewer_role?: string;
  reviewer_client: string;
  reviewer_model: string;
  reviewer_reasoning?: string;
  reviewer_session_id?: string;
  reviewed_commit_sha?: string;
  is_shadow?: boolean;
  verdict: PipelineReviewVerdict;
  summary?: string;
  findings?: PipelineFindingInput[];
  raw_report_markdown: string;
  duration_ms?: number;
}

export interface RequestSliceReworkRequest {
  reason?: string;
}

export interface SubmitMainVerifyRequest {
  command: string;
  exit_code: number;
  output_excerpt: string;
  ui_verified?: boolean;
}

export interface MergeArchiveSliceRequest {
  archive_ref?: string;
  cleanup_worktree?: boolean;
}

export interface SubmitRunAuditRequest {
  review_kind: PipelineReviewKind;
  reviewer_client: string;
  reviewer_model: string;
  reviewer_reasoning?: string;
  reviewer_session_id?: string;
  summary?: string;
  findings?: PipelineFindingInput[];
  raw_report_markdown: string;
}

export interface TriageFindingUpdate {
  finding_id: string;
  status: PipelineFindingStatus;
  triage_note?: string;
  verified_by_session_id?: string;
}

export interface TriageReviewRequest {
  updates: TriageFindingUpdate[];
}

export interface SpawnCleanupSliceRequest {
  finding_ids?: string[];
  title?: string;
}

export interface LaunchWorktreeCliRequest {
  client: string;
  worktreePath: string;
  sessionId?: string | null;
  modelId?: string | null;
  reasoningEffort?: string | null;
}

export interface PipelineReadonlyReviewRequest {
  backendId: string;
  modelId: string;
  reasoningEffort?: string | null;
  worktreePath: string;
  baseBranch?: string | null;
  reviewKind: string;
  contractMarkdown: string;
  preflightSummary?: string | null;
  diffSummary?: string | null;
  customGuardrails?: string | null;
  isShadow?: boolean;
}
