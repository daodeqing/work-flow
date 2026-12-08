use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::common::{ClientSource, ProjectStatus};

// ---------------------------------------------------------------------------
// Habits, Project x Model Matrix, Model ROI, Rhythm & Experience Cards
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClientHabitProfileDto {
    pub client: ClientSource,
    pub sessions_window: u32,
    pub sessions_all_time: u32,
    pub share_pct: f64,
    pub trend_delta_pct: f64,
    pub avg_messages_per_session: f64,
    pub top_projects: Vec<String>,
    pub top_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectModelUsageItemDto {
    pub model: String,
    pub sessions: u32,
    pub turns: u64,
    pub token_estimate: u64,
    pub share_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectModelMatrixRowDto {
    pub project_id: String,
    pub project_slug: String,
    pub project_name: String,
    pub status: ProjectStatus,
    pub dominant_client: Option<ClientSource>,
    pub dominant_model: Option<String>,
    pub total_sessions: u32,
    pub distinct_models: u32,
    pub token_estimate: u64,
    pub models: Vec<ProjectModelUsageItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelRoiRowDto {
    pub model: String,
    pub provider: String,
    pub requests: u64,
    pub sessions: u32,
    pub success_rate_pct: f64,
    pub avg_latency_ms: u64,
    pub avg_ttft_ms: u64,
    pub cache_hit_rate_pct: f64,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
    pub smooth_tags: u32,
    pub tweaked_tags: u32,
    pub off_track_tags: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WeekdayHourCellDto {
    pub weekday: u8,
    pub hour: u8,
    pub sessions: u32,
    pub messages: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientBootTaxDto {
    pub client: ClientSource,
    pub instruction_tokens: u64,
    pub skill_description_tokens: u64,
    pub skill_count: u32,
    pub total_boot_tokens: u64,
    pub antigravity_cap_pct: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BurnSpikeSessionDto {
    pub session_id: String,
    pub client: ClientSource,
    pub title: String,
    pub project_name: Option<String>,
    pub primary_model: Option<String>,
    pub message_count: u32,
    pub token_estimate: u64,
    pub updated_at: Option<String>,
    pub flag: String, // "high_burn" | "loop_suspect"
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowHealthPillarDto {
    pub key: String,
    pub label: String,
    pub score: u8,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowHealthScoreDto {
    pub overall: u8,
    pub pillars: Vec<WorkflowHealthPillarDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HabitExperienceCardDto {
    pub id: String,
    pub category: String,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub suggested_rule_text: Option<String>,
    pub source: String,
    pub pinned: bool,
    pub dismissed: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpsertExperienceCardRequest {
    pub category: String,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub suggested_rule_text: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PatchExperienceCardRequest {
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub dismissed: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowHabitsDto {
    pub window_days: u32,
    pub generated_at: String,
    pub total_sessions_analyzed: u32,
    pub dominant_client: Option<ClientSource>,
    pub dominant_model: Option<String>,
    pub peak_hours: Vec<u8>,
    pub late_night_share_pct: f64,
    pub context_switch_avg_projects_per_day: f64,
    pub health_score: WorkflowHealthScoreDto,
    pub client_profiles: Vec<ClientHabitProfileDto>,
    pub project_model_matrix: Vec<ProjectModelMatrixRowDto>,
    pub model_roi: Vec<ModelRoiRowDto>,
    pub rhythm_heatmap: Vec<WeekdayHourCellDto>,
    pub boot_taxes: Vec<ClientBootTaxDto>,
    pub burn_spikes: Vec<BurnSpikeSessionDto>,
    pub experiences: Vec<HabitExperienceCardDto>,
}

// ---------------------------------------------------------------------------
// Skill Reputation, Static Lint, Conflict Matrix & Trigger Dry-Run
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommunityIssueDigestDto {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub comments: u64,
    pub thumbs_up: u64,
    pub thumbs_down: u64,
    pub url: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SimilarSkillRepoDto {
    pub full_name: String,
    pub description: String,
    pub stars: u64,
    pub html_url: String,
    pub pushed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalReviewSnippetDto {
    pub source: String,
    pub url: String,
    pub title: String,
    pub excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillReputationDto {
    pub source_repo: Option<String>,
    pub github_stars: Option<u64>,
    pub github_forks: Option<u64>,
    pub github_watchers: Option<u64>,
    pub github_open_issues: Option<u64>,
    pub github_archived: bool,
    pub github_license: Option<String>,
    pub github_pushed_at: Option<String>,
    pub github_description: Option<String>,
    #[serde(default)]
    pub github_topics: Vec<String>,
    #[serde(default)]
    pub community_issues: Vec<CommunityIssueDigestDto>,
    #[serde(default)]
    pub similar_repos: Vec<SimilarSkillRepoDto>,
    #[serde(default)]
    pub external_reviews: Vec<ExternalReviewSnippetDto>,
    pub fetch_status: String,
    pub fetch_error: Option<String>,
    pub fetched_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillStaticLintDto {
    pub frontmatter_valid: bool,
    pub description_chars: usize,
    pub total_chars: usize,
    pub estimated_tokens: u64,
    pub description_tokens: u64,
    pub exceeds_antigravity_cap: bool,
    pub has_progressive_disclosure: bool,
    pub cross_client_drift: bool,
    pub missing_clients: Vec<ClientSource>,
    pub warnings: Vec<String>,
    pub lint_score: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillUserReviewDto {
    pub slug: String,
    pub rating: Option<u8>,
    pub verdict: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub notes: String,
    pub custom_repo_url: Option<String>,
    pub custom_review_url: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpsertSkillReviewRequest {
    pub rating: Option<u8>,
    pub verdict: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub custom_repo_url: Option<String>,
    #[serde(default)]
    pub custom_review_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillUsageTelemetryDto {
    pub mentions_30d: u32,
    pub mentions_all_time: u32,
    pub last_used_at: Option<String>,
    pub projects_used: Vec<String>,
    pub clients_used: Vec<ClientSource>,
    pub sparkline_14d: Vec<u32>,
    pub trend: String,      // "rising" | "steady" | "cooling" | "unused"
    pub usage_tier: String, // "core" | "active" | "dormant" | "unused"
}

fn default_routing_mode() -> String {
    "pinned".to_string()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SkillRoutingMode {
    #[default]
    Pinned,
    Routed,
    Disabled,
}

impl SkillRoutingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Routed => "routed",
            Self::Disabled => "disabled",
        }
    }

    pub fn from_db(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "routed" => Self::Routed,
            "disabled" => Self::Disabled,
            _ => Self::Pinned,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillRoutingPolicyDto {
    pub slug: String,
    pub mode: SkillRoutingMode,
    pub source_path: String,
    pub detached_count: usize,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSkillRoutingRequest {
    pub mode: SkillRoutingMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BatchUpdateSkillRoutingRequest {
    #[serde(default)]
    pub slugs: Vec<String>,
    pub mode: SkillRoutingMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchUpdateSkillRoutingResponse {
    pub updated: Vec<SkillRoutingPolicyDto>,
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillAuditItemDto {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub installed_clients: Vec<ClientSource>,
    pub readonly: bool,
    pub source_url: Option<String>,
    pub source_repo: Option<String>,
    #[serde(default = "default_routing_mode")]
    pub routing_mode: String, // "pinned" | "routed" | "disabled"
    pub grade: String, // "S" | "A" | "B" | "C" | "D"
    pub composite_score: u8,
    pub lint: SkillStaticLintDto,
    pub usage: SkillUsageTelemetryDto,
    pub reputation: Option<SkillReputationDto>,
    pub user_review: SkillUserReviewDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillOverlapPairDto {
    pub skill_a: String,
    pub skill_b: String,
    pub similarity: f64,
    pub shared_keywords: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillAuditOverviewDto {
    pub generated_at: String,
    pub total_skills: usize,
    pub core_skills: usize,
    pub unused_skills: usize,
    pub total_description_tokens: u64,
    #[serde(default)]
    pub routed_skills: usize,
    #[serde(default)]
    pub disabled_skills: usize,
    #[serde(default)]
    pub saved_description_tokens: u64,
    pub drift_count: usize,
    pub overlap_pairs: Vec<SkillOverlapPairDto>,
    pub skills: Vec<SkillAuditItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RefreshSkillReputationRequest {
    #[serde(default)]
    pub repo_override: Option<String>,
    #[serde(default)]
    pub include_web_reviews: bool,
    #[serde(default)]
    pub custom_review_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulateSkillTriggerRequest {
    pub prompt: String,
    #[serde(default)]
    pub client: Option<ClientSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillTriggerMatchDto {
    pub slug: String,
    pub name: String,
    pub score: f64,
    pub confidence: String, // "high" | "medium" | "low"
    pub matched_terms: Vec<String>,
    pub installed_on_client: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SimulateSkillTriggerResponse {
    pub prompt: String,
    pub matches: Vec<SkillTriggerMatchDto>,
    pub ambiguity_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WfSkillClientStatusDto {
    pub client_id: String,
    pub name: String,
    pub detected: bool,
    pub command_installed: bool,
    pub mcp_registered: bool,
    #[serde(default)]
    pub command_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_config_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WfSkillRouterStatusResponse {
    pub decisions_configured: bool,
    pub decisions_model: String,
    #[serde(default)]
    pub clients: Vec<WfSkillClientStatusDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncWfSkillRouterRequest {
    #[serde(default)]
    pub client_ids: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub command_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWfSkillRouterResponse {
    pub dry_run: bool,
    #[serde(default)]
    pub backup_id: String,
    #[serde(default)]
    pub synced_clients: Vec<String>,
    #[serde(default)]
    pub applied_files: Vec<String>,
    pub status: WfSkillRouterStatusResponse,
}

// ---------------------------------------------------------------------------
// Cross-Client Instruction & Config Parity Audit
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientInstructionHealthDto {
    pub client: ClientSource,
    pub label: String,
    pub file_path: String,
    pub exists: bool,
    pub char_count: usize,
    pub byte_count: usize,
    pub line_count: usize,
    pub estimated_tokens: u64,
    pub rule_item_count: usize,
    pub cap_bytes: Option<usize>,
    pub cap_usage_pct: Option<u8>,
    pub updated_at: Option<String>,
    pub score: u8,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstructionDriftRowDto {
    pub rule_excerpt: String,
    pub present_in: Vec<ClientSource>,
    pub missing_in: Vec<ClientSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstructionFindingDto {
    pub severity: String, // "error" | "warn" | "info"
    pub category: String, // "cap" | "conflict" | "bloat" | "leak" | "drift" | "filler"
    pub client: Option<ClientSource>,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientMcpParityDto {
    pub server_name: String,
    pub present_in: Vec<ClientSource>,
    pub missing_in: Vec<ClientSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstructionAuditOverviewDto {
    pub generated_at: String,
    pub overall_score: u8,
    pub clients: Vec<ClientInstructionHealthDto>,
    pub drift_rows: Vec<InstructionDriftRowDto>,
    pub findings: Vec<InstructionFindingDto>,
    pub mcp_parity: Vec<ClientMcpParityDto>,
}

// ---------------------------------------------------------------------------
// Project Progress, WIP Governance, Git Hygiene, Worktrees, Friction & Ideas
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitWorktreeItemDto {
    pub path: String,
    pub branch: Option<String>,
    pub head_short: Option<String>,
    pub is_main: bool,
    pub dirty: bool,
    pub changed_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreShipCheckItemDto {
    pub key: String,
    pub label: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectStoryEventDto {
    pub timestamp: String,
    pub kind: String, // "idea" | "session" | "handoff" | "git" | "milestone" | "pr"
    pub title: String,
    pub detail: Option<String>,
    pub client: Option<ClientSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectHygieneItemDto {
    pub project_id: String,
    pub project_slug: String,
    pub project_name: String,
    pub branch: Option<String>,
    pub dirty: bool,
    pub changed_files: usize,
    pub unpushed_commits: u32,
    pub stash_count: u32,
    pub worktree_count: usize,
    pub silent_progress_sessions: u32,
    pub last_handoff_at: Option<String>,
    pub last_session_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StalledDecisionCardDto {
    pub project_id: String,
    pub project_slug: String,
    pub project_name: String,
    pub stale_days: i64,
    pub completion_pct: u8,
    pub dirty_files: usize,
    pub open_prs: u32,
    pub recommended_action: String, // "finish_sprint" | "pause_archive" | "revive"
    pub rationale: String,
    pub quick_steps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WipHealthDto {
    pub total_projects: u32,
    pub in_progress_count: u32,
    pub stalled_count: u32,
    pub completed_count: u32,
    pub near_finish_count: u32,
    pub overload_level: String, // "healthy" | "elevated" | "overloaded"
    pub recommended_wip_limit: u32,
    pub focus_projects: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectAdvisorBriefDto {
    pub project_id: String,
    pub project_slug: String,
    pub project_name: String,
    pub status: ProjectStatus,
    pub stale_days: i64,
    pub stalled: bool,
    pub local_path: Option<String>,
    pub github_repo: Option<String>,
    pub dominant_client: Option<ClientSource>,
    pub dominant_model: Option<String>,
    pub top_models: Vec<ProjectModelUsageItemDto>,
    pub completion_pct: u8,
    pub stage_label: String,
    pub git_branch: Option<String>,
    pub git_dirty: bool,
    pub git_changed_files: usize,
    pub unpushed_commits: u32,
    pub stash_count: u32,
    pub worktrees: Vec<GitWorktreeItemDto>,
    pub open_prs_count: u32,
    pub failed_ci_count: u32,
    pub pending_milestones: Vec<String>,
    pub latest_handoff_summary: Option<String>,
    pub latest_next_action: Option<String>,
    pub silent_progress_alert: bool,
    pub linked_ideas_count: u32,
    pub deterministic_next_steps: Vec<String>,
    pub pre_ship_checks: Vec<PreShipCheckItemDto>,
    pub storyline: Vec<ProjectStoryEventDto>,
    pub task_context_pack: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PortfolioBriefDto {
    pub generated_at: String,
    pub wip_health: WipHealthDto,
    pub daily_focus_items: Vec<String>,
    pub stalled_decisions: Vec<StalledDecisionCardDto>,
    pub hygiene_alerts: Vec<ProjectHygieneItemDto>,
    pub silent_progress_projects: Vec<ProjectHygieneItemDto>,
    pub project_summaries: Vec<ProjectAdvisorBriefDto>,
}

// ---------------------------------------------------------------------------
// Friction Distiller, Idea Matcher, Snippets, Error Triage, Secret Scan, Retro
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FrictionPatternDto {
    pub id: String,
    pub category: String,
    pub pattern_summary: String,
    pub occurrences: u32,
    pub affected_clients: Vec<ClientSource>,
    pub sample_excerpts: Vec<String>,
    pub draft_rule: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FrictionReportDto {
    pub generated_at: String,
    pub scanned_sessions: u32,
    pub patterns: Vec<FrictionPatternDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IdeaProjectMatchDto {
    pub idea_id: String,
    pub idea_title: String,
    pub idea_status: String,
    pub triage_kind: String, // "bug" | "feature" | "rule_idea" | "skill_idea" | "general"
    pub recommended_project_id: Option<String>,
    pub recommended_project_name: Option<String>,
    pub match_score: f64,
    pub rationale: String,
    pub action_hint: String, // "attach_to_project" | "incubate_new" | "promote_to_rule"
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IdeaRadarResponseDto {
    pub generated_at: String,
    pub total_inbox_ideas: usize,
    pub matches: Vec<IdeaProjectMatchDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSnippetHitDto {
    pub id: String,
    pub session_id: String,
    pub client: ClientSource,
    pub session_title: String,
    pub workspace_path: Option<String>,
    pub project_name: Option<String>,
    pub language: String,
    pub kind: String,
    pub content: String,
    pub timestamp: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SnippetSearchQuery {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub client: Option<ClientSource>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ErrorTriageRequest {
    pub error_text: String,
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorTriageMatchDto {
    pub source_type: String, // "session" | "decision" | "memory" | "snippet"
    pub title: String,
    pub project_name: Option<String>,
    pub client: Option<ClientSource>,
    pub timestamp: Option<String>,
    pub excerpt: String,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorTriageResponseDto {
    pub query_terms: Vec<String>,
    pub local_matches: Vec<ErrorTriageMatchDto>,
    pub sanitized_error_text: String,
    pub suggested_ai_prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecretScanFindingDto {
    pub file: String,
    pub line: usize,
    pub rule: String,
    pub excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecretScanResponseDto {
    pub project_id: String,
    pub scanned_files: usize,
    pub passed: bool,
    pub findings: Vec<SecretScanFindingDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SanitizeTextRequest {
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SanitizeTextResponse {
    pub sanitized: String,
    pub redactions_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskRouteRequest {
    pub task_description: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub available_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskRouteRecommendationDto {
    pub task_category: String,
    pub recommended_client: ClientSource,
    pub recommended_model: String,
    pub fallback_model: Option<String>,
    pub recommended_skills: Vec<String>,
    pub rationale: Vec<String>,
    pub opening_prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WeeklyRetroDto {
    pub window_days: u32,
    pub range_start: String,
    pub range_end: String,
    pub generated_at: String,
    pub total_sessions: u32,
    pub total_handoffs: u32,
    pub completed_milestones: u32,
    pub merged_prs: u32,
    pub releases_count: u32,
    pub active_projects: Vec<String>,
    pub stalled_projects: Vec<String>,
    pub top_client: Option<ClientSource>,
    pub top_model: Option<String>,
    pub peak_hours: Vec<u8>,
    pub next_week_focus: Vec<String>,
    pub markdown_export: String,
}

// ---------------------------------------------------------------------------
// Work Modes, Config Snapshots, Session Feedback Tags
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkModeProfileDto {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub project_slugs: Vec<String>,
    pub preferred_backend_id: Option<String>,
    pub preferred_model_id: Option<String>,
    pub pinned_skills: Vec<String>,
    pub pinned_prompt_ids: Vec<String>,
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpsertWorkModeRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub project_slugs: Vec<String>,
    #[serde(default)]
    pub preferred_backend_id: Option<String>,
    #[serde(default)]
    pub preferred_model_id: Option<String>,
    #[serde(default)]
    pub pinned_skills: Vec<String>,
    #[serde(default)]
    pub pinned_prompt_ids: Vec<String>,
    #[serde(default)]
    pub is_active: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigSnapshotDto {
    pub id: String,
    pub label: String,
    pub note: String,
    pub snapshot_dir: String,
    pub clients: Vec<ClientSource>,
    pub skills_count: u32,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreateConfigSnapshotRequest {
    pub label: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigSnapshotDiffItemDto {
    pub client: ClientSource,
    pub file_name: String,
    pub changed: bool,
    pub snapshot_content: String,
    pub current_content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigSnapshotDiffDto {
    pub snapshot: ConfigSnapshotDto,
    pub items: Vec<ConfigSnapshotDiffItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionFeedbackTagDto {
    pub session_id: String,
    pub outcome: String, // "smooth" | "tweaked" | "off_track"
    pub task_category: String,
    pub note: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertSessionFeedbackRequest {
    pub outcome: String,
    #[serde(default)]
    pub task_category: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

// ---------------------------------------------------------------------------
// Read-Only AI Advisor Context Bundle, Reports & Conversations
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BuildAdvisorContextRequest {
    pub scenario: String, // "global" | "habits" | "skill_audit" | "instructions_audit" | "project_brief" | "task_routing" | "weekly_retro" | "friction_distill" | "error_triage"
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub budget_mode: Option<String>, // "compact" (2K) | "standard" (6K) | "deep" (16K)
    #[serde(default)]
    pub extra_query: Option<String>,
    #[serde(default)]
    pub project_ids: Vec<String>,
    #[serde(default)]
    pub include_sections: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceCapsuleDto {
    pub kind: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisorContextBundleDto {
    pub scenario: String,
    pub target_id: Option<String>,
    pub budget_mode: String,
    pub prompt_fingerprint: String,
    pub estimated_input_tokens: u64,
    pub system_prompt: String,
    pub context_markdown: String,
    pub evidence_capsules: Vec<EvidenceCapsuleDto>,
    pub cached_report: Option<AdvisorReportDto>,
    #[serde(default)]
    pub project_scope_paths: Vec<String>,
    #[serde(default)]
    pub included_projects_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisorReportDto {
    pub id: String,
    pub report_kind: String,
    pub target_id: Option<String>,
    pub title: String,
    pub backend_label: String,
    pub model_id: String,
    pub prompt_fingerprint: String,
    pub estimated_input_tokens: u64,
    pub content_markdown: String,
    pub structured_json: String,
    pub pinned: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAdvisorReportRequest {
    pub report_kind: String,
    #[serde(default)]
    pub target_id: Option<String>,
    pub title: String,
    pub backend_label: String,
    pub model_id: String,
    #[serde(default)]
    pub prompt_fingerprint: String,
    #[serde(default)]
    pub estimated_input_tokens: u64,
    pub content_markdown: String,
    #[serde(default)]
    pub structured_json: Option<String>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PatchAdvisorReportRequest {
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisorConversationDto {
    pub id: String,
    pub title: String,
    pub context_kind: String,
    pub context_target_id: Option<String>,
    pub backend_id: Option<String>,
    pub model_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub message_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisorMessageDto {
    pub id: String,
    pub conversation_id: String,
    pub role: String,
    pub content: String,
    pub metadata_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAdvisorConversationRequest {
    pub title: String,
    #[serde(default)]
    pub context_kind: Option<String>,
    #[serde(default)]
    pub context_target_id: Option<String>,
    #[serde(default)]
    pub backend_id: Option<String>,
    #[serde(default)]
    pub model_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppendAdvisorMessageRequest {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub metadata_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionResumeGroupDto {
    pub project_key: String,
    pub project_name: String,
    pub git_branch: Option<String>,
    pub sessions: Vec<SessionResumeItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionResumeItemDto {
    pub id: String,
    pub client: ClientSource,
    pub external_session_id: String,
    pub title: String,
    pub workspace_path: Option<String>,
    pub primary_model: Option<String>,
    pub git_branch: Option<String>,
    pub message_count: u32,
    pub updated_at: Option<String>,
    pub resume_command: Option<String>,
    pub feedback: Option<SessionFeedbackTagDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientSessionModelBreakdownDto {
    pub by_client: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GuardrailTemplateDto {
    pub client: String,
    pub file_name: String,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ResolveEffectiveRulesRequest {
    pub client: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub sub_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EffectiveRuleSourceDto {
    pub source_path: String,
    pub rel_path: String,
    pub scope: String,
    pub line_start: usize,
    pub line_end: usize,
    pub byte_size: usize,
    pub matched: bool,
    pub match_reason: String,
    #[serde(default)]
    pub always_apply: Option<bool>,
    #[serde(default)]
    pub globs: Vec<String>,
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default)]
    pub duplicate_of: Option<String>,
    #[serde(default)]
    pub legacy: bool,
    pub preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EffectiveRuleConflictDto {
    pub kind: String,
    pub message: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolveEffectiveRulesResponse {
    pub client: String,
    pub workspace_path: Option<String>,
    pub active_sub_path: String,
    pub detected_subdirs: Vec<String>,
    /// Honest runtime load state: "confirmed_loaded" ONLY when Codex rollout log proves AGENTS.md injection;
    /// otherwise "simulated_match" (never falsely claimed loaded).
    pub load_status: String,
    pub load_status_detail: String,
    #[serde(default)]
    pub verified_session_id: Option<String>,
    pub matched_count: usize,
    pub rules: Vec<EffectiveRuleSourceDto>,
    pub conflicts: Vec<EffectiveRuleConflictDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpInventoryItemDto {
    pub id: String,
    pub name: String,
    pub client: String,
    /// "global" | "workspace"
    pub scope: String,
    /// "stdio" | "http" | "sse"
    pub transport: String,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub env_keys: Vec<String>,
    pub config_path: String,
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpInventoryResponse {
    pub project_id: Option<String>,
    pub servers: Vec<McpInventoryItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpProbeRequest {
    pub server_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub confirm_workspace_exec: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpToolInfoDto {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpProbeResultDto {
    pub ok: bool,
    pub latency_ms: u64,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub protocol_version: Option<String>,
    pub tools: Vec<McpToolInfoDto>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub requires_confirmation: bool,
}
