use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::common::ClientSource;
use super::sync::PromptPresetDto;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SkillScopeKind {
    #[default]
    User,
    SharedAgents,
    Builtin,
    Plugin,
    Ssot,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillLocationDto {
    pub client: ClientSource,
    pub path: String,
    pub readonly: bool,
    #[serde(default)]
    pub scope: SkillScopeKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManagedSkillItemDto {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub installed_clients: Vec<ClientSource>,
    pub shared_agents_dir: bool,
    pub readonly: bool,
    pub subfiles: Vec<String>,
    pub locations: Vec<SkillLocationDto>,
    #[serde(default)]
    pub installed_at: Option<String>,
    pub updated_at: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub source_repo: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SkillWorkbenchListQuery {
    #[serde(default)]
    pub client: Option<ClientSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SkillWorkbenchDetailQuery {
    #[serde(default)]
    pub client: Option<ClientSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeleteWorkbenchSkillQuery {
    #[serde(default)]
    pub clients: Option<String>,
    #[serde(default)]
    pub all: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillWorkbenchListResponse {
    pub skills: Vec<ManagedSkillItemDto>,
    pub client_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillSubfileDto {
    pub rel_path: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManagedSkillDetailDto {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub body_markdown: String,
    pub raw_skill_md: String,
    pub frontmatter_valid: bool,
    pub subfiles: Vec<SkillSubfileDto>,
    pub installed_clients: Vec<ClientSource>,
    #[serde(default)]
    pub locations: Vec<SkillLocationDto>,
    #[serde(default)]
    pub shared_agents_dir: bool,
    pub readonly: bool,
    #[serde(default)]
    pub selected_client: Option<ClientSource>,
    #[serde(default)]
    pub installed_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub source_repo: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtraSkillFileInput {
    pub rel_path: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertWorkbenchSkillRequest {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub body_markdown: String,
    pub target_clients: Vec<ClientSource>,
    #[serde(default)]
    pub extra_files: Vec<ExtraSkillFileInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncWorkbenchSkillRequest {
    #[serde(default)]
    pub source_client: Option<ClientSource>,
    pub target_clients: Vec<ClientSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillWorkbenchMutationResponse {
    pub slug: String,
    pub skill: Option<ManagedSkillItemDto>,
    pub affected_clients: Vec<ClientSource>,
    pub written_paths: Vec<String>,
    pub removed_paths: Vec<String>,
    pub backup_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchDeleteSkillItem {
    pub slug: String,
    #[serde(default)]
    pub clients: Option<Vec<ClientSource>>,
    #[serde(default)]
    pub all: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BatchDeleteSkillsRequest {
    #[serde(default)]
    pub items: Vec<BatchDeleteSkillItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchDeleteSkillFailure {
    pub slug: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchDeleteSkillsResponse {
    pub deleted: Vec<String>,
    pub skipped_readonly: Vec<String>,
    pub failed: Vec<BatchDeleteSkillFailure>,
    pub backup_paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum InstructionWriteMode {
    #[default]
    UserPreserveManaged,
    Full,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum InstructionSyncStrategy {
    #[default]
    ReplaceUserSection,
    Append,
    OverwriteFull,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientInstructionDto {
    pub client: ClientSource,
    pub label: String,
    pub file_path: String,
    pub exists: bool,
    pub raw_content: String,
    pub user_content: String,
    pub managed_content: Option<String>,
    pub char_count: usize,
    pub line_count: usize,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstructionsOverviewResponse {
    pub clients: Vec<ClientInstructionDto>,
    pub shared_prompts: Vec<PromptPresetDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateClientInstructionRequest {
    pub content: String,
    #[serde(default)]
    pub mode: InstructionWriteMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncInstructionsRequest {
    #[serde(default)]
    pub source_client: Option<ClientSource>,
    #[serde(default)]
    pub content: Option<String>,
    pub target_clients: Vec<ClientSource>,
    #[serde(default)]
    pub strategy: InstructionSyncStrategy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncInstructionsResponse {
    pub updated: Vec<ClientInstructionDto>,
    pub backup_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillBackupClientEntry {
    pub client: ClientSource,
    pub subdir: String,
    pub source_path: String,
    pub file_count: usize,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillBackupManifestDto {
    pub backup_id: String,
    pub slug: String,
    pub operation: String,
    pub created_at: String,
    #[serde(default)]
    pub clients: Vec<SkillBackupClientEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillBackupItemDto {
    pub backup_id: String,
    pub slug: String,
    pub operation: String,
    pub created_at: String,
    pub clients: Vec<ClientSource>,
    pub has_manifest: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillBackupDiffResponse {
    pub backup_id: String,
    pub slug: String,
    pub client: ClientSource,
    pub unified_diff: String,
    pub changed_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RestoreSkillBackupRequest {
    pub backup_id: String,
    #[serde(default)]
    pub client: Option<ClientSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestoreSkillBackupResponse {
    pub slug: String,
    pub backup_id: String,
    pub restored_clients: Vec<ClientSource>,
    pub restored_paths: Vec<String>,
    pub pre_restore_backup_path: Option<String>,
}
