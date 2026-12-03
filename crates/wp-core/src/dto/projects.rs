use serde::{Deserialize, Deserializer, Serialize};

use super::common::{ClientSource, ProjectStatus};

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuickCommand {
    pub label: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectDto {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub status: ProjectStatus,
    pub next_action: Option<String>,
    pub local_path: Option<String>,
    pub quick_commands: Vec<QuickCommand>,
    pub stalled: bool,
    pub stale_days: i64,
    pub last_activity_at: String,
    pub latest_handoff_summary: Option<String>,
    pub latest_client_source: Option<ClientSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_label: Option<String>,
    #[serde(default)]
    pub github_repo: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub handoff_count: i64,
    #[serde(default)]
    pub session_count: i64,
    #[serde(default)]
    pub client_sources: Vec<ClientSource>,
    #[serde(default)]
    pub recent_activity_7d: Vec<i64>,
    #[serde(default)]
    pub recent_activity_dates_7d: Vec<String>,
    #[serde(default)]
    pub recent_activity_14d: Vec<i64>,
    #[serde(default)]
    pub recent_activity_dates_14d: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_session: Option<ProjectLatestSessionDto>,
    #[serde(default)]
    pub open_milestones_count: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffContextDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_test_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_test_result: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_path: Option<String>,
}

impl HandoffContextDto {
    pub fn is_empty(&self) -> bool {
        self.branch.as_deref().is_none_or(|s| s.trim().is_empty())
            && self
                .last_test_command
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            && self
                .last_test_result
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            && self.changed_files.iter().all(|s| s.trim().is_empty())
            && self
                .session_id
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            && self.client.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.sub_path.as_deref().is_none_or(|s| s.trim().is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectLatestSessionDto {
    pub client: ClientSource,
    pub external_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    pub can_direct_resume: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cd_resume_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectSummaryRef {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub status: ProjectStatus,
    pub local_path: Option<String>,
    pub next_action: Option<String>,
    pub stalled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ListProjectsQuery {
    pub status: Option<ProjectStatus>,
    pub stalled_only: Option<bool>,
    pub q: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProjectRequest {
    pub name: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: Option<ProjectStatus>,
    #[serde(default)]
    pub next_action: Option<String>,
    #[serde(default)]
    pub local_path: Option<String>,
    #[serde(default)]
    pub quick_commands: Vec<QuickCommand>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub status: Option<ProjectStatus>,
    pub status_note: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub next_action: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub local_path: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub github_repo: Option<Option<String>>,
    pub quick_commands: Option<Vec<QuickCommand>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffDto {
    pub id: String,
    pub project_id: String,
    pub client_source: ClientSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_label: Option<String>,
    pub summary_lines: Vec<String>,
    pub decision: Option<String>,
    pub next_action: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<HandoffContextDto>,
}

impl HandoffDto {
    pub fn effective_client_label(&self) -> &str {
        self.client_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.client_source.as_str())
    }
}

impl ProjectDto {
    pub fn effective_client_label(&self) -> Option<&str> {
        self.client_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| self.latest_client_source.map(|c| c.as_str()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenDirResponse {
    pub local_path: String,
    pub opened: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredProjectDto {
    pub name: String,
    pub root_path: String,
    pub canonical_path: String,
    pub sources: Vec<ClientSource>,
    pub session_count: i64,
    pub recent_titles: Vec<String>,
    pub last_active_at: Option<String>,
    pub exists_on_disk: bool,
    pub already_tracked: bool,
    pub tracked_project_id: Option<String>,
    pub suggested_status: ProjectStatus,
    #[serde(default)]
    pub recent_activity_7d: Vec<i64>,
    #[serde(default)]
    pub recent_activity_dates_7d: Vec<String>,
    #[serde(default)]
    pub recent_activity_14d: Vec<i64>,
    #[serde(default)]
    pub recent_activity_dates_14d: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct DiscoverProjectsQuery {
    #[serde(default)]
    pub include_legacy: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientScanSummaryDto {
    pub client: ClientSource,
    pub available: bool,
    pub discovered_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectDiscoveryResult {
    pub projects: Vec<DiscoveredProjectDto>,
    pub total_discovered: usize,
    pub new_count: usize,
    pub already_tracked_count: usize,
    pub scanned_clients: Vec<ClientScanSummaryDto>,
    pub scanned_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportProjectItem {
    pub root_path: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub status: Option<ProjectStatus>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ImportProjectsRequest {
    #[serde(default)]
    pub import_all_new: bool,
    #[serde(default)]
    pub default_status: Option<ProjectStatus>,
    #[serde(default)]
    pub items: Vec<ImportProjectItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportProjectErrorDto {
    pub root_path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportProjectsResult {
    pub imported: Vec<ProjectDto>,
    pub skipped_existing: usize,
    pub failed: Vec<ImportProjectErrorDto>,
}
