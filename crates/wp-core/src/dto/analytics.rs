use serde::{Deserialize, Serialize};

use super::common::{ClientSource, ProjectStatus};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyActivityPoint {
    pub date: String,
    pub handoffs: u32,
    pub git_snapshots: u32,
    pub status_changes: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientActivityCount {
    pub client_source: ClientSource,
    pub handoffs: u32,
    pub sessions: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StatusCount {
    pub status: ProjectStatus,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectAnalyticsDto {
    pub project_id: String,
    pub slug: String,
    pub window_days: u32,
    pub total_handoffs: u32,
    pub total_snapshots: u32,
    pub total_status_changes: u32,
    pub stale_days: i64,
    pub stalled: bool,
    pub activity_series: Vec<DailyActivityPoint>,
    pub client_distribution: Vec<ClientActivityCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyClientChatPoint {
    pub date: String,
    pub antigravity: i64,
    pub codex: i64,
    pub claude: i64,
    pub t3: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GlobalAnalyticsDto {
    pub window_days: u32,
    pub total_projects: u32,
    pub stalled_projects: u32,
    pub total_ideas: u32,
    pub inbox_ideas: u32,
    pub total_handoffs: u32,
    pub projects_by_status: Vec<StatusCount>,
    pub activity_over_time: Vec<DailyActivityPoint>,
    pub client_activity: Vec<ClientActivityCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DynamicClientActivityDto {
    pub client_id: String,
    pub display_name: String,
    pub sessions: u32,
    pub handoffs: u32,
    pub total: u32,
    pub project_count: u32,
    pub detected: bool,
    pub is_custom: bool,
    pub color_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EnrichedGlobalAnalyticsDto {
    #[serde(flatten)]
    pub base: GlobalAnalyticsDto,
    #[serde(default)]
    pub daily_client_chats: Vec<DailyClientChatPoint>,
    #[serde(default)]
    pub client_activity_14d: Vec<ClientActivityCount>,
    #[serde(default)]
    pub dynamic_client_activity_14d: Vec<DynamicClientActivityDto>,
}

impl std::ops::Deref for EnrichedGlobalAnalyticsDto {
    type Target = GlobalAnalyticsDto;

    fn deref(&self) -> &Self::Target {
        &self.base
    }
}
