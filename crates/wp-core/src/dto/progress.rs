use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::common::ProjectStatus;
use super::github::GitHubRepoSnapshotDto;
use super::projects::ProjectSummaryRef;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MilestoneStatus {
    Todo,
    InProgress,
    Done,
}

impl MilestoneStatus {
    pub fn as_db_str(self) -> &'static str {
        match self {
            MilestoneStatus::Todo => "todo",
            MilestoneStatus::InProgress => "in_progress",
            MilestoneStatus::Done => "done",
        }
    }

    pub fn from_db_str(s: &str) -> Option<Self> {
        match s {
            "todo" => Some(MilestoneStatus::Todo),
            "in_progress" => Some(MilestoneStatus::InProgress),
            "done" => Some(MilestoneStatus::Done),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectMilestoneDto {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub description: Option<String>,
    pub status: MilestoneStatus,
    pub sort_order: i64,
    pub completed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreateMilestoneRequest {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: Option<MilestoneStatus>,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateMilestoneRequest {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<MilestoneStatus>,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyMilestoneTemplateRequest {
    pub template: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AchievementKind {
    PrOpen,
    PrMerged,
    Release,
    MilestoneDone,
    FeatureCommit,
    Handoff,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AchievementItemDto {
    pub id: String,
    pub kind: AchievementKind,
    pub title: String,
    pub badge: Option<String>,
    pub scope: Option<String>,
    pub url: Option<String>,
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    pub timestamp: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChecklistProgressDto {
    pub file_name: String,
    pub done: usize,
    pub total: usize,
    pub recent_done: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct GitProgressMetaDto {
    pub is_git_repo: bool,
    pub branch: Option<String>,
    pub head_short: Option<String>,
    pub github_repo: Option<String>,
    pub latest_tag: Option<String>,
    pub merged_pr_count: usize,
    pub commits_14d: usize,
    pub total_commits: usize,
    pub gh_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProgressFactorDto {
    pub label: String,
    pub weight: u8,
    pub earned: u8,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectProgressSummaryDto {
    pub project_id: String,
    pub source: String,
    #[serde(default)]
    pub rule_label: String,
    pub completed: Option<usize>,
    pub total: Option<usize>,
    pub percent: Option<u8>,
    pub stage_label: String,
    pub milestones_done: usize,
    pub milestones_total: usize,
    pub checklist: Option<ChecklistProgressDto>,
    pub git: GitProgressMetaDto,
    pub latest_achievement: Option<AchievementItemDto>,
    #[serde(default)]
    pub progress_breakdown: Vec<ProgressFactorDto>,
    #[serde(default)]
    pub github_repo: Option<String>,
    #[serde(default)]
    pub open_prs_count: usize,
    #[serde(default)]
    pub open_issues_count: usize,
    #[serde(default)]
    pub github_stars: Option<u32>,
    #[serde(default)]
    pub ci_conclusion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectProgressDetailDto {
    pub project: ProjectSummaryRef,
    pub summary: ProjectProgressSummaryDto,
    pub milestones: Vec<ProjectMilestoneDto>,
    pub achievements: Vec<AchievementItemDto>,
    #[serde(default)]
    pub github_snapshot: Option<GitHubRepoSnapshotDto>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GlobalAchievementItemDto {
    pub project_id: String,
    pub project_name: String,
    pub project_slug: String,
    pub project_status: ProjectStatus,
    pub item: AchievementItemDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ShippedPulseStatsDto {
    #[serde(default)]
    pub open_prs_count: usize,
    #[serde(default)]
    pub open_issues_count: usize,
    pub merged_prs_14d: usize,
    pub releases_14d: usize,
    pub milestones_done_14d: usize,
    pub feature_commits_14d: usize,
    pub tracked_with_progress: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GlobalShippedPulseDto {
    pub window_days: u32,
    pub stats: ShippedPulseStatsDto,
    #[serde(default)]
    pub open_prs: Vec<GlobalAchievementItemDto>,
    pub recent_achievements: Vec<GlobalAchievementItemDto>,
    pub project_summaries: HashMap<String, ProjectProgressSummaryDto>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum VerificationKind {
    Build,
    Test,
    Lint,
    HostTest,
    Ci,
    Custom,
}

impl VerificationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Test => "test",
            Self::Lint => "lint",
            Self::HostTest => "host_test",
            Self::Ci => "ci",
            Self::Custom => "custom",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "build" => Some(Self::Build),
            "test" => Some(Self::Test),
            "lint" => Some(Self::Lint),
            "host_test" | "host" => Some(Self::HostTest),
            "ci" => Some(Self::Ci),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn default_label(self) -> &'static str {
        match self {
            Self::Build => "构建",
            Self::Test => "单测",
            Self::Lint => "静态检查",
            Self::HostTest => "宿主实测",
            Self::Ci => "CI",
            Self::Custom => "验证",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    Skipped,
    Pass,
    Running,
    Fail,
}

impl VerificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Running => "running",
            Self::Skipped => "skipped",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pass" | "passed" | "success" | "ok" => Some(Self::Pass),
            "fail" | "failed" | "error" | "failure" => Some(Self::Fail),
            "running" | "in_progress" | "queued" | "pending" => Some(Self::Running),
            "skipped" | "neutral" | "cancelled" | "canceled" => Some(Self::Skipped),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitVerificationDto {
    pub id: String,
    pub project_id: String,
    pub commit_sha: String,
    pub commit_short: String,
    pub branch: Option<String>,
    pub check_kind: VerificationKind,
    pub status: VerificationStatus,
    pub label: String,
    pub command: Option<String>,
    pub exit_code: Option<i64>,
    pub summary: Option<String>,
    pub log_excerpt: Option<String>,
    pub source: String,
    pub external_url: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitVerificationGroupDto {
    pub commit_sha: String,
    pub commit_short: String,
    pub branch: Option<String>,
    pub is_current_head: bool,
    pub is_stale_sha: bool,
    pub overall_status: VerificationStatus,
    pub latest_at: String,
    pub checks: Vec<CommitVerificationDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecordVerificationRequest {
    #[serde(default)]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    pub check_kind: String,
    pub status: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub log_excerpt: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub external_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectVerificationsResponse {
    pub project_id: String,
    pub current_head_sha: Option<String>,
    pub current_branch: Option<String>,
    pub groups: Vec<CommitVerificationGroupDto>,
}
