use serde::{Deserialize, Serialize};

use super::common::ClientSource;
use super::context::ContextBudgetSummary;
use super::git::GitUncommittedWarning;
use super::projects::{HandoffDto, ProjectSummaryRef};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureIdeaInput {
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub project_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CaptureIdeaOutput {
    pub idea_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetProjectContextInput {
    pub project_slug_or_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GetProjectContextOutput {
    pub project: ProjectSummaryRef,
    pub status_md: String,
    pub recent_handoffs: Vec<HandoffDto>,
    pub pending_next_action: Option<String>,
    pub git_uncommitted_warning: GitUncommittedWarning,
    pub context_budget: ContextBudgetSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoffUpdateInput {
    pub project_slug_or_path: String,
    pub summary_lines: Vec<String>,
    #[serde(default)]
    pub next_action: Option<String>,
    pub client_source: ClientSource,
    #[serde(default)]
    pub decision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffUpdateOutput {
    pub handoff_id: String,
    pub status_updated: bool,
    pub synced_targets: Vec<String>,
    pub capsule: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemorySearchScope {
    #[default]
    All,
    Memory,
    Decisions,
    Sessions,
    Ideas,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMemoryInput {
    pub query: String,
    #[serde(default)]
    pub scope: Option<MemorySearchScope>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryHitDto {
    pub source_type: String,
    pub source_path: String,
    pub project_slug: Option<String>,
    pub timestamp: Option<String>,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchMemoryOutput {
    pub hits: Vec<MemoryHitDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GetWorkflowBriefInput {
    #[serde(default)]
    pub project_slug_or_path: Option<String>,
    #[serde(default)]
    pub include_experiences: Option<bool>,
    #[serde(default)]
    pub include_skill_hints: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GetWorkflowBriefOutput {
    pub health_score: u8,
    pub dominant_client: Option<String>,
    pub dominant_model: Option<String>,
    pub wip_summary: String,
    pub project_slug: Option<String>,
    pub next_steps: Vec<String>,
    pub pinned_experiences: Vec<String>,
    pub skill_hints: Vec<String>,
    pub latest_advisor_summary: Option<String>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PipelineGetRoutingInput {
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineGetRoutingOutput {
    pub roles: Vec<super::pipeline::PipelineRoleProfileDto>,
    pub runs: Vec<super::pipeline::PipelineRunDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineGetContractInput {
    pub slice_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineGetContractOutput {
    pub run: super::pipeline::PipelineRunDto,
    pub slice: super::pipeline::PipelineSliceDto,
    pub roles: Vec<super::pipeline::PipelineRoleProfileDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineSubmitEvidenceInput {
    pub slice_id: String,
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
pub struct PipelineSubmitReviewInput {
    pub slice_id: String,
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
    pub findings: Vec<super::pipeline::PipelineFindingInput>,
    #[serde(default)]
    pub raw_report_markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRecordDecisionInput {
    pub decision_kind: String, // "design_mockup" | "triage" | "main_verify"
    #[serde(default)]
    pub slice_id: Option<String>,
    #[serde(default)]
    pub review_id: Option<String>,
    #[serde(default)]
    pub selected_option: Option<String>,
    #[serde(default)]
    pub decision_note: Option<String>,
    #[serde(default)]
    pub triage_updates: Option<Vec<super::pipeline::TriageFindingUpdate>>,
    #[serde(default)]
    pub main_verify_command: Option<String>,
    #[serde(default)]
    pub main_verify_exit_code: Option<i32>,
    #[serde(default)]
    pub main_verify_excerpt: Option<String>,
    #[serde(default)]
    pub ui_verified: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRecordDecisionOutput {
    pub ok: bool,
    pub decision_kind: String,
    pub message: String,
    pub slice: Option<super::pipeline::PipelineSliceDto>,
    pub review: Option<super::pipeline::PipelineReviewDto>,
}
