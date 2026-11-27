use serde::{Deserialize, Serialize};

use super::common::ClientSource;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillSummaryDto {
    pub name: String,
    pub description: String,
    pub source_client: Option<ClientSource>,
    pub ssot_path: String,
    pub canonical_origin: Option<String>,
    pub imported_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredSkillDto {
    pub name: String,
    pub description: String,
    pub source_client: ClientSource,
    pub path: String,
    pub canonical_path: String,
    pub already_in_ssot: bool,
    pub is_junction: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillRootSpec {
    pub client: ClientSource,
    pub path: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiscoverSkillsRequest {
    pub roots: Option<Vec<SkillRootSpec>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoverSkillsResponse {
    pub skills: Vec<DiscoveredSkillDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ImportSkillsRequest {
    pub canonical_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportSkillsResponse {
    pub imported: Vec<SkillSummaryDto>,
    pub skipped: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GlobalRulesDto {
    pub content: String,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateGlobalRulesRequest {
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptPresetDto {
    pub id: String,
    pub name: String,
    pub category: String,
    pub content: String,
    pub enabled: bool,
    pub target_clients: Vec<ClientSource>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePromptPresetRequest {
    pub name: String,
    #[serde(default)]
    pub category: Option<String>,
    pub content: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub target_clients: Option<Vec<ClientSource>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdatePromptPresetRequest {
    pub name: Option<String>,
    pub category: Option<String>,
    pub content: Option<String>,
    pub enabled: Option<bool>,
    pub target_clients: Option<Vec<ClientSource>>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DriftStatus {
    InSync,
    Drifted,
    MissingTarget,
    CorruptedMarker,
    SizeExceeded,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncTargetPreviewDto {
    pub target_id: String,
    pub client: ClientSource,
    pub target_path: String,
    pub drift_status: DriftStatus,
    pub unified_diff: String,
    pub byte_size: usize,
    pub exceeds_limit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncPreviewRequest {
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncPreviewResponse {
    pub targets: Vec<SyncTargetPreviewDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncApplyRequest {
    pub project_id: Option<String>,
    pub target_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncApplyResponse {
    pub backup_id: String,
    pub applied_targets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncRollbackRequest {
    pub backup_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncRollbackResponse {
    pub restored_files: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum McpTargetClient {
    Antigravity,
    Codex,
    Cindy,
    CindyGlobal,
    Claude,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpRegisterRequest {
    pub clients: Vec<McpTargetClient>,
    pub command_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpActionResponse {
    pub backup_id: String,
    pub modified_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WatcherStatusDto {
    pub enabled: bool,
    pub paused: bool,
    pub state: String,
    pub watched_dirs: Vec<String>,
    pub last_sync_at: Option<String>,
    pub last_sync_duration_ms: Option<u64>,
    pub last_indexed_files: usize,
    pub unimported_projects_count: usize,
    pub total_syncs: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TriggerSyncRequest {
    #[serde(default)]
    pub clients: Option<Vec<ClientSource>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ToggleWatcherRequest {
    pub paused: bool,
}
