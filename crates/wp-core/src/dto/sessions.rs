use serde::{Deserialize, Serialize};

use super::common::ClientSource;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IndexSessionsRequest {
    pub clients: Option<Vec<ClientSource>>,
    #[serde(default)]
    pub max_upgrade_files: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexSessionsResponse {
    pub indexed_files: usize,
    pub indexed_messages: usize,
    pub skipped_unchanged: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionSearchQuery {
    #[serde(default)]
    pub q: String,
    pub client: Option<ClientSource>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionHitDto {
    pub id: String,
    pub client_source: ClientSource,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_session_id: Option<String>,
    pub title: String,
    pub project_path: Option<String>,
    pub timestamp: Option<String>,
    pub source_path: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSearchResponse {
    pub hits: Vec<SessionHitDto>,
    pub total: usize,
    #[serde(default)]
    pub needs_reindex: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionInjectedInstructionDto {
    pub kind: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionMessageDto {
    pub index: usize,
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
}

fn default_true_detail() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionDetailDto {
    pub id: String,
    pub client: ClientSource,
    pub external_session_id: String,
    pub title: String,
    pub workspace_path: Option<String>,
    pub source_path: String,
    pub session_updated_at: Option<String>,
    pub message_count: usize,
    pub injected_instructions: Vec<SessionInjectedInstructionDto>,
    pub messages: Vec<SessionMessageDto>,
    #[serde(default = "default_true_detail")]
    pub source_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ExportSessionsZipRequest {
    #[serde(default)]
    pub ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SessionExportOutcome {
    pub filename: String,
    pub bytes: Vec<u8>,
}
