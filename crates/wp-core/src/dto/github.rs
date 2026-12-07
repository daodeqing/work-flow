use serde::{Deserialize, Serialize};

use super::common::ProjectStatus;
use super::projects::ProjectDto;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubAccountStatusDto {
    pub connected: bool,
    pub username: Option<String>,
    pub token_masked: Option<String>,
    pub cached_repos_count: usize,
    pub repos_fetched_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveGitHubTokenRequest {
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubAuthOptionsDto {
    pub oauth_client_id_configured: bool,
    pub oauth_client_id_preview: Option<String>,
    pub gh_cli_available: bool,
    pub gh_cli_logged_in: bool,
    pub gh_cli_username: Option<String>,
    pub browser_login_available: bool,
    pub preferred_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StartGitHubOAuthRequest {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub open_browser: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubOAuthFlowStatusDto {
    pub flow_id: String,
    pub mode: String,
    pub status: String,
    pub user_code: Option<String>,
    pub verification_uri: String,
    pub browser_opened: bool,
    pub expires_at: Option<String>,
    pub interval_sec: u64,
    pub account: Option<GitHubAccountStatusDto>,
    pub matched_count: Option<usize>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubRepoItemDto {
    pub full_name: String,
    pub name: String,
    pub owner: String,
    pub html_url: String,
    pub description: Option<String>,
    pub default_branch: String,
    pub private: bool,
    pub stargazers_count: u32,
    pub forks_count: u32,
    pub open_issues_count: u32,
    pub language: Option<String>,
    pub pushed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubLabelDto {
    pub name: String,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubPrSummaryDto {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub merged: bool,
    pub merged_at: Option<String>,
    pub html_url: String,
    pub user_login: Option<String>,
    pub head_ref: Option<String>,
    pub base_ref: Option<String>,
    #[serde(default)]
    pub labels: Vec<GitHubLabelDto>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubPrFileDto {
    pub filename: String,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubPrDetailDto {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub merged: bool,
    pub merged_at: Option<String>,
    pub html_url: String,
    pub user_login: Option<String>,
    pub head_ref: Option<String>,
    pub base_ref: Option<String>,
    pub body: Option<String>,
    pub additions: u32,
    pub deletions: u32,
    pub changed_files: u32,
    pub commits: u32,
    pub mergeable_state: Option<String>,
    pub review_state: String,
    #[serde(default)]
    pub labels: Vec<GitHubLabelDto>,
    #[serde(default)]
    pub files: Vec<GitHubPrFileDto>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubIssueSummaryDto {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub html_url: String,
    pub user_login: Option<String>,
    #[serde(default)]
    pub labels: Vec<GitHubLabelDto>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubCiRunDto {
    pub id: u64,
    pub name: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub head_branch: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    pub html_url: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubReleaseDto {
    pub tag_name: String,
    pub name: Option<String>,
    pub html_url: String,
    pub published_at: Option<String>,
    pub prerelease: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubMilestoneDto {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub open_issues: u32,
    pub closed_issues: u32,
    pub due_on: Option<String>,
    pub html_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubRepoSnapshotDto {
    pub repo: GitHubRepoItemDto,
    pub branches_count: u32,
    #[serde(default)]
    pub prs: Vec<GitHubPrSummaryDto>,
    pub open_prs_count: usize,
    pub merged_prs_count: usize,
    #[serde(default)]
    pub issues: Vec<GitHubIssueSummaryDto>,
    pub open_issues_count: usize,
    pub closed_issues_count: usize,
    #[serde(default)]
    pub milestones: Vec<GitHubMilestoneDto>,
    #[serde(default)]
    pub ci_runs: Vec<GitHubCiRunDto>,
    #[serde(default)]
    pub releases: Vec<GitHubReleaseDto>,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubAutoMatchItemDto {
    pub project_id: String,
    pub project_name: String,
    pub github_repo: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubAutoMatchResponse {
    pub matched: Vec<GitHubAutoMatchItemDto>,
    pub already_linked: usize,
    pub unmatched: usize,
    pub total_repos: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubRunnerTokenDto {
    pub token: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubArtifactItemDto {
    pub id: u64,
    pub name: String,
    pub size_in_bytes: u64,
    pub expired: bool,
    pub archive_download_url: String,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubActionsRunItemDto {
    pub id: u64,
    pub name: String,
    pub display_title: Option<String>,
    pub status: String,
    pub conclusion: Option<String>,
    pub head_branch: Option<String>,
    pub head_sha: Option<String>,
    pub html_url: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub artifacts: Vec<GitHubArtifactItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DispatchWorkflowRequest {
    #[serde(default)]
    pub workflow_file: Option<String>,
    #[serde(default)]
    pub git_ref: Option<String>,
    #[serde(default)]
    pub try_xwin: Option<bool>,
    #[serde(default)]
    pub build_relay: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubWorkflowDispatchDto {
    pub dispatched: bool,
    pub workflow_file: String,
    pub git_ref: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportGitHubRepoItem {
    pub full_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub status: Option<ProjectStatus>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ImportGitHubReposRequest {
    #[serde(default)]
    pub items: Vec<ImportGitHubRepoItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportGitHubRepoErrorDto {
    pub full_name: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportGitHubReposResponse {
    pub imported: Vec<ProjectDto>,
    pub skipped: Vec<String>,
    pub errors: Vec<ImportGitHubRepoErrorDto>,
}
