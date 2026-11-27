use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileBudgetDto {
    pub name: String,
    pub chars: usize,
    pub est_tokens: usize,
    pub stale_days: i64,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextBudgetSummary {
    pub total_chars: usize,
    pub est_tokens: usize,
    pub stale_days: i64,
    pub needs_slimming: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextHealthDto {
    pub project_id: String,
    pub total_chars: usize,
    pub est_tokens: usize,
    pub stale_days: i64,
    pub needs_slimming: bool,
    pub files: Vec<FileBudgetDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SlimContextRequest {
    pub keep_last_n: Option<usize>,
    pub max_age_days: Option<u32>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SlimContextResponse {
    pub dry_run: bool,
    pub archived_entries: usize,
    pub archive_files: Vec<String>,
    pub before_chars: usize,
    pub after_chars: usize,
    pub before_tokens: usize,
    pub after_tokens: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeSourceFile {
    Memory,
    Decisions,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PromotionTargetKind {
    GlobalRule,
    Skill,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromoteKnowledgeRequest {
    pub source_file: KnowledgeSourceFile,
    pub entry_text: String,
    pub target_kind: PromotionTargetKind,
    pub skill_name: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub trigger_sync: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromoteKnowledgeResponse {
    pub target_path: String,
    pub promoted_title: String,
    pub synced_targets: Vec<String>,
    pub sync_recommended: bool,
    pub deduplicated: bool,
}
