use serde::{Deserialize, Serialize};

use super::common::ProjectStatus;
use super::git::GitSnapshotDto;
use super::projects::{HandoffDto, ProjectSummaryRef};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffCapsuleDto {
    pub project_id: String,
    pub slug: String,
    pub capsule_text: String,
    pub line_count: usize,
    pub char_count: usize,
    pub est_tokens: usize,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StatusTransitionDto {
    pub id: String,
    pub from_status: Option<ProjectStatus>,
    pub to_status: ProjectStatus,
    pub note: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OutputReviewCardDto {
    pub project: ProjectSummaryRef,
    pub stale_days: i64,
    pub window_days: u32,
    pub recent_handoffs: Vec<HandoffDto>,
    pub status_transitions: Vec<StatusTransitionDto>,
    pub git_snapshots: Vec<GitSnapshotDto>,
    pub highlights: Vec<String>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ExportChangelogRequest {
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExportChangelogResponse {
    pub path: String,
    pub markdown: String,
    pub entries_count: usize,
}
