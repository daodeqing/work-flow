use serde::{Deserialize, Serialize};

use super::analytics::GlobalAnalyticsDto;
use super::common::{IdeaStatus, ProjectStatus};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayHealthResponse {
    pub status: String,
    pub version: String,
    pub uptime_sec: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookIdeaRequest {
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub source_device: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebhookIdeaResponse {
    pub id: String,
    pub seq: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayIdeaDto {
    pub id: String,
    pub seq: i64,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub source_device: Option<String>,
    pub status: IdeaStatus,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayNoteDto {
    pub id: String,
    pub seq: i64,
    pub project_slug: String,
    pub content: String,
    pub source_device: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayProjectSnapshot {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub status: ProjectStatus,
    pub next_action: Option<String>,
    pub stalled: bool,
    pub stale_days: i64,
    pub latest_handoff_summary: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct RelayWorkflowBriefSnapshot {
    pub health_score: u8,
    pub wip_summary: String,
    pub dominant_client: Option<String>,
    pub dominant_model: Option<String>,
    #[serde(default)]
    pub daily_focus: Vec<String>,
    #[serde(default)]
    pub pinned_experiences: Vec<String>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileOverviewResponse {
    pub projects: Vec<RelayProjectSnapshot>,
    pub global_metrics: GlobalAnalyticsDto,
    pub recent_ideas: Vec<RelayIdeaDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_brief: Option<RelayWorkflowBriefSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelaySyncRequest {
    pub since_seq: i64,
    pub local_ideas: Vec<RelayIdeaDto>,
    pub projects_snapshot: Vec<RelayProjectSnapshot>,
    pub global_metrics: GlobalAnalyticsDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_brief: Option<RelayWorkflowBriefSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelaySyncResponse {
    pub latest_seq: i64,
    pub remote_ideas: Vec<RelayIdeaDto>,
    pub remote_notes: Vec<RelayNoteDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelaySyncResultDto {
    pub pulled_ideas: usize,
    pub pulled_notes: usize,
    pub pushed_projects: usize,
    pub latest_seq: i64,
    pub synced_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSettingsDto {
    pub port: u16,
    pub stale_days: u32,
    pub relay_url: Option<String>,
    pub relay_token_configured: bool,
    pub t3_export_dir: Option<String>,
    #[serde(default)]
    pub github_oauth_client_id: Option<String>,
    #[serde(default)]
    pub decisions_api_url: Option<String>,
    #[serde(default)]
    pub decisions_model: Option<String>,
    #[serde(default)]
    pub decisions_api_key_configured: bool,
    #[serde(default)]
    pub decisions_api_key_masked: Option<String>,
    #[serde(default)]
    pub decisions_daily_limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateSettingsRequest {
    pub stale_days: Option<u32>,
    pub relay_url: Option<String>,
    #[serde(default)]
    pub relay_token: Option<String>,
    pub t3_export_dir: Option<String>,
    #[serde(default)]
    pub github_oauth_client_id: Option<String>,
    #[serde(default)]
    pub decisions_api_url: Option<String>,
    #[serde(default)]
    pub decisions_model: Option<String>,
    #[serde(default)]
    pub decisions_api_key: Option<String>,
    #[serde(default)]
    pub decisions_daily_limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TestDecisionsRequest {
    #[serde(default)]
    pub api_url: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TestDecisionsResponse {
    pub ok: bool,
    pub endpoint: String,
    pub model: String,
    pub latency_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noul_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_remaining: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_reset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DecisionsCallRecordInput {
    pub key_hash: String,
    pub feature: String,
    pub model: String,
    pub endpoint: String,
    pub status_code: u16,
    pub ok: bool,
    pub rate_limited: bool,
    pub latency_ms: u64,
    pub prompt_tokens: u64,
    pub total_tokens: u64,
    pub upstream_limit: Option<u64>,
    pub upstream_remaining: Option<u64>,
    pub upstream_reset: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionsFeatureUsageDto {
    pub feature: String,
    pub requests: u64,
    pub success_requests: u64,
    pub tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionsUsageSummaryDto {
    pub key_configured: bool,
    pub key_fingerprint: String,
    pub daily_limit: Option<u64>,
    pub today_requests: u64,
    pub today_tokens: u64,
    pub today_rate_limited: u64,
    pub last_7d_requests: u64,
    pub last_30d_requests: u64,
    pub total_requests: u64,
    pub total_tokens: u64,
    pub estimated_remaining_today: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_remaining: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_reset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_call_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status_code: Option<u16>,
    #[serde(default)]
    pub by_feature: Vec<DecisionsFeatureUsageDto>,
}
