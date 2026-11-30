use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RoleCapabilityProfileDto {
    #[serde(default = "default_min_ctx")]
    pub min_context_k: u32,
    #[serde(default = "default_true")]
    pub needs_reasoning: bool,
    #[serde(default)]
    pub needs_vision: bool,
    #[serde(default = "default_sandbox_ro")]
    pub sandbox_mode: String,
}

fn default_min_ctx() -> u32 {
    128
}
fn default_true() -> bool {
    true
}
fn default_sandbox_ro() -> String {
    "readonly".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RoleFallbackEntryDto {
    pub client: String,
    pub mode: String,
    pub model_id: String,
    pub reasoning_effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RolePrecisionStatsDto {
    pub model_id: String,
    pub total_reviews: usize,
    pub total_findings: usize,
    pub verified_true: usize,
    pub false_positive: usize,
    pub precision_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRoleProfileDto {
    pub role_key: String,
    pub display_name: String,
    pub description: String,
    pub capability_profile: RoleCapabilityProfileDto,
    pub preferred_client: String,
    pub execution_mode: String,
    pub model_id: String,
    pub reasoning_effort: String,
    pub sandbox_policy: String,
    pub fallback_chain: Vec<RoleFallbackEntryDto>,
    pub shadow_client: String,
    pub shadow_mode: String,
    pub shadow_model_id: String,
    pub shadow_reasoning_effort: String,
    pub system_guardrails: String,
    #[serde(default)]
    pub precision_stats: Vec<RolePrecisionStatsDto>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateRoleProfileRequest {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub capability_profile: Option<RoleCapabilityProfileDto>,
    #[serde(default)]
    pub preferred_client: Option<String>,
    #[serde(default)]
    pub execution_mode: Option<String>,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub sandbox_policy: Option<String>,
    #[serde(default)]
    pub fallback_chain: Option<Vec<RoleFallbackEntryDto>>,
    #[serde(default)]
    pub shadow_client: Option<String>,
    #[serde(default)]
    pub shadow_mode: Option<String>,
    #[serde(default)]
    pub shadow_model_id: Option<String>,
    #[serde(default)]
    pub shadow_reasoning_effort: Option<String>,
    #[serde(default)]
    pub system_guardrails: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyRolePresetRequest {
    pub preset: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRunDto {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub project_local_path: Option<String>,
    pub title: String,
    pub tier: String,
    pub plan_doc_path: String,
    pub base_branch: String,
    pub completed_slices_since_audit: i64,
    pub audit_cadence: i64,
    pub audit_due: bool,
    pub status: String,
    pub slices_total: usize,
    pub slices_merged: usize,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceDesignOptionDto {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub preview_path: Option<String>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightCheckItemDto {
    pub rule: String,
    pub severity: String, // "blocking" | "warning"
    pub file_path: Option<String>,
    pub line: Option<usize>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PreflightReportDto {
    pub passed: bool,
    pub blocking_count: usize,
    pub warning_count: usize,
    pub inferred_scope_kind: String,
    pub required_reviews: Vec<String>,
    pub risk_level: String,
    pub changed_files: Vec<String>,
    pub checks: Vec<PreflightCheckItemDto>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceEvidenceItemDto {
    pub command: String,
    pub exit_code: i32,
    pub output_excerpt: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceMainVerifyDto {
    pub command: String,
    pub exit_code: i32,
    pub output_excerpt: String,
    #[serde(default)]
    pub ui_verified: bool,
    #[serde(default)]
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineFindingInput {
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub line: Option<i64>,
    #[serde(default)]
    pub line_end: Option<i64>,
    pub summary: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub evidence_snippet: Option<String>,
    #[serde(default)]
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineFindingDto {
    pub id: String,
    pub review_id: String,
    pub slice_id: Option<String>,
    pub severity: String,
    pub category: String,
    pub file: Option<String>,
    pub line: Option<i64>,
    pub line_end: Option<i64>,
    pub summary: String,
    pub detail: String,
    pub evidence_snippet: Option<String>,
    pub suggestion: Option<String>,
    pub grounding_status: String,
    pub status: String,
    pub triage_note: Option<String>,
    pub verified_by_session_id: Option<String>,
    pub spawned_slice_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineReviewDto {
    pub id: String,
    pub run_id: String,
    pub slice_id: Option<String>,
    pub review_kind: String,
    pub reviewer_role: String,
    pub reviewer_client: String,
    pub reviewer_mode: String,
    pub reviewer_model: String,
    pub reviewer_reasoning: String,
    pub reviewer_session_id: Option<String>,
    pub reviewed_commit_sha: Option<String>,
    pub is_shadow: bool,
    pub same_family_warning: bool,
    pub verdict: String,
    pub summary: String,
    pub findings: Vec<PipelineFindingDto>,
    pub raw_report_markdown: String,
    pub duration_ms: i64,
    pub round: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceConflictOverlapDto {
    pub other_slice_id: String,
    pub other_slice_seq: i64,
    pub other_slice_title: String,
    pub overlapping_globs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineSliceDto {
    pub id: String,
    pub run_id: String,
    pub project_id: String,
    pub seq: i64,
    pub title: String,
    pub scope_kind: String,
    pub detected_diff_scope: Option<String>,
    pub allowed_globs: Vec<String>,
    pub forbidden_globs: Vec<String>,
    pub depends_on: Vec<String>,
    pub changed_files: Vec<String>,
    pub required_reviews: Vec<String>,
    pub contract_markdown: String,
    pub guardrails: Vec<String>,
    pub acceptance_criteria: Vec<String>,
    pub design_options: Vec<SliceDesignOptionDto>,
    pub design_selected_option: String,
    pub design_decision_note: String,
    pub status: String,
    pub worktree_path: Option<String>,
    pub temp_branch: Option<String>,
    pub merge_commit_sha: Option<String>,
    pub archive_ref: Option<String>,
    pub implementer_client: Option<String>,
    pub implementer_model: Option<String>,
    pub implementer_session_id: Option<String>,
    pub evidence_commit_sha: Option<String>,
    pub preflight_report: Option<PreflightReportDto>,
    pub rework_round: i64,
    pub evidence: Vec<SliceEvidenceItemDto>,
    pub main_verify: Option<SliceMainVerifyDto>,
    pub runtime_smoke_confirmed: bool,
    pub reviews: Vec<PipelineReviewDto>,
    pub conflict_overlaps: Vec<SliceConflictOverlapDto>,
    pub dispatch_prompt: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRunDetailDto {
    pub run: PipelineRunDto,
    pub slices: Vec<PipelineSliceDto>,
    pub run_audits: Vec<PipelineReviewDto>,
    pub roles: Vec<PipelineRoleProfileDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardrailTemplateDto {
    pub client: String,
    pub file_name: String,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorktreeSessionCandidateDto {
    pub session_id: String,
    pub client: String,
    pub title: String,
    pub primary_model: Option<String>,
    pub updated_at: Option<String>,
    pub workspace_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeDryRunDto {
    pub clean: bool,
    pub base_branch: String,
    pub slice_branch: String,
    pub conflict_files: Vec<String>,
    pub summary: String,
}

// --- Requests ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePipelineRunRequest {
    pub project_id: String,
    pub title: String,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub audit_cadence: Option<i64>,
    #[serde(default)]
    pub plan_doc_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdatePipelineRunRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub audit_cadence: Option<i64>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub plan_doc_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePipelineSliceRequest {
    pub title: String,
    #[serde(default)]
    pub scope_kind: Option<String>,
    #[serde(default)]
    pub contract_markdown: Option<String>,
    #[serde(default)]
    pub allowed_globs: Option<Vec<String>>,
    #[serde(default)]
    pub forbidden_globs: Option<Vec<String>>,
    #[serde(default)]
    pub depends_on: Option<Vec<String>>,
    #[serde(default)]
    pub guardrails: Option<Vec<String>>,
    #[serde(default)]
    pub acceptance_criteria: Option<Vec<String>>,
    #[serde(default)]
    pub design_options: Option<Vec<SliceDesignOptionDto>>,
    #[serde(default)]
    pub require_design_review: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdatePipelineSliceRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub scope_kind: Option<String>,
    #[serde(default)]
    pub contract_markdown: Option<String>,
    #[serde(default)]
    pub allowed_globs: Option<Vec<String>>,
    #[serde(default)]
    pub forbidden_globs: Option<Vec<String>>,
    #[serde(default)]
    pub depends_on: Option<Vec<String>>,
    #[serde(default)]
    pub guardrails: Option<Vec<String>>,
    #[serde(default)]
    pub acceptance_criteria: Option<Vec<String>>,
    #[serde(default)]
    pub design_options: Option<Vec<SliceDesignOptionDto>>,
    #[serde(default)]
    pub implementer_client: Option<String>,
    #[serde(default)]
    pub implementer_model: Option<String>,
    #[serde(default)]
    pub implementer_session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreateSliceWorktreeRequest {
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub worktree_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordDesignDecisionRequest {
    pub selected_option: String,
    #[serde(default)]
    pub decision_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitSliceEvidenceRequest {
    pub command: String,
    pub exit_code: i32,
    pub output_excerpt: String,
    #[serde(default)]
    pub implementer_client: Option<String>,
    #[serde(default)]
    pub implementer_model: Option<String>,
    #[serde(default)]
    pub implementer_session_id: Option<String>,
    #[serde(default)]
    pub waive_preflight_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitSliceReviewRequest {
    pub review_kind: String,
    #[serde(default)]
    pub reviewer_role: Option<String>,
    pub reviewer_client: String,
    pub reviewer_model: String,
    #[serde(default)]
    pub reviewer_reasoning: Option<String>,
    #[serde(default)]
    pub reviewer_session_id: Option<String>,
    #[serde(default)]
    pub reviewed_commit_sha: Option<String>,
    #[serde(default)]
    pub is_shadow: Option<bool>,
    pub verdict: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub findings: Vec<PipelineFindingInput>,
    #[serde(default)]
    pub raw_report_markdown: String,
    #[serde(default)]
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RequestSliceReworkRequest {
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitMainVerifyRequest {
    pub command: String,
    pub exit_code: i32,
    pub output_excerpt: String,
    #[serde(default)]
    pub ui_verified: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MergeArchiveSliceRequest {
    #[serde(default)]
    pub archive_ref: Option<String>,
    #[serde(default)]
    pub cleanup_worktree: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmitRunAuditRequest {
    pub review_kind: String,
    pub reviewer_client: String,
    pub reviewer_model: String,
    #[serde(default)]
    pub reviewer_reasoning: Option<String>,
    #[serde(default)]
    pub reviewer_session_id: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub findings: Vec<PipelineFindingInput>,
    #[serde(default)]
    pub raw_report_markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriageFindingUpdate {
    pub finding_id: String,
    pub status: String,
    #[serde(default)]
    pub triage_note: Option<String>,
    #[serde(default)]
    pub verified_by_session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriageReviewRequest {
    pub updates: Vec<TriageFindingUpdate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpawnCleanupSliceRequest {
    #[serde(default)]
    pub finding_ids: Option<Vec<String>>,
    #[serde(default)]
    pub title: Option<String>,
}
