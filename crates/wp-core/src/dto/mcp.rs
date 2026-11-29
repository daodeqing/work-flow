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
