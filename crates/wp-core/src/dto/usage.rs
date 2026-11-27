use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageSummaryDto {
    pub sources: UsageSourcesDto,
    pub totals: UsageTotalsDto,
    pub daily: Vec<UsageDailyPointDto>,
    pub by_provider: Vec<UsageProviderBreakdownDto>,
    pub by_model: Vec<UsageModelBreakdownDto>,
    pub quotas: Vec<UsageQuotaObservationDto>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageSourcesDto {
    pub easy_cli_proxy: EasyCliProxySourceDto,
    pub cockpit_tools: CockpitToolsSourceDto,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EasyCliProxySourceDto {
    pub available: bool,
    pub db_events_count: u64,
    pub agent_usage_available: bool,
    pub live_8317_online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_queue_len: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_auth_count: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CockpitToolsSourceDto {
    pub available: bool,
    pub token_cache_entries: u64,
    pub quota_observations_count: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageTotalsDto {
    pub total_requests: u64,
    pub failed_requests: u64,
    pub canceled_requests: u64,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageDailyPointDto {
    pub day: String,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageProviderBreakdownDto {
    pub provider: String,
    pub requests: u64,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageModelBreakdownDto {
    pub model: String,
    pub provider: String,
    pub requests: u64,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageQuotaObservationDto {
    pub platform: String,
    pub metric: String,
    pub label: String,
    pub remaining: i64,
    #[serde(default)]
    pub reset_at_ms: Option<i64>,
    pub observed_at_ms: i64,
}
