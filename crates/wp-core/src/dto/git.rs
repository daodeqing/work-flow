use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitFileChange {
    pub path: String,
    pub status: String,
    pub insertions: Option<u32>,
    pub deletions: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitUncommittedWarning {
    pub dirty: bool,
    pub changed_files: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitStatusDto {
    pub is_git_repo: bool,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub dirty: bool,
    pub changed_files: usize,
    pub staged: usize,
    pub unstaged: usize,
    pub untracked: usize,
    pub summary: String,
    pub files: Vec<GitFileChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitSnapshotDto {
    pub id: String,
    pub project_id: String,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub dirty: bool,
    pub changed_files: usize,
    pub insertions: u32,
    pub deletions: u32,
    pub summary: String,
    pub wip_ref: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreateWipRequest {
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitWipResponse {
    pub wip_ref: String,
    pub snapshot: GitSnapshotDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RollbackWipRequest {
    pub wip_ref: Option<String>,
    #[serde(default)]
    pub clean_extra_untracked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitWipRollbackResponse {
    pub restored_ref: String,
    pub status: GitStatusDto,
}
