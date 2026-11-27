use std::marker::PhantomData;

use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use wp_core::dto::relay::{
    MobileOverviewResponse, RelayHealthResponse, RelayNoteDto, RelaySyncRequest, RelaySyncResponse,
    WebhookIdeaRequest, WebhookIdeaResponse,
};

use crate::auth::verify_bearer_token;
use crate::error::{RelayError, RelayJson};
use crate::rate_limit::{ClientIp, RateBucket};
use crate::RelayState;

pub trait RateBucketTag {
    const BUCKET: RateBucket;
}

pub struct WebhookBucket;
impl RateBucketTag for WebhookBucket {
    const BUCKET: RateBucket = RateBucket::Webhook;
}

pub struct OverviewBucket;
impl RateBucketTag for OverviewBucket {
    const BUCKET: RateBucket = RateBucket::Overview;
}

pub struct SyncBucket;
impl RateBucketTag for SyncBucket {
    const BUCKET: RateBucket = RateBucket::Sync;
}

/// Runs rate limiting and Bearer authentication during `FromRequestParts`,
/// strictly before any body deserialization (`RelayJson`).
pub struct AuthorizedClient<B>(PhantomData<B>);

impl<B: RateBucketTag + Send + Sync> FromRequestParts<RelayState> for AuthorizedClient<B> {
    type Rejection = RelayError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &RelayState,
    ) -> Result<Self, Self::Rejection> {
        let Ok(ClientIp(ip)) = ClientIp::from_request_parts(parts, state).await;
        state.rate_limiter.check(ip, B::BUCKET)?;
        verify_bearer_token(&parts.headers, &state.token_hash)?;
        Ok(Self(PhantomData))
    }
}

#[derive(Debug, Deserialize)]
pub struct MobileNoteRequest {
    pub project_slug: String,
    pub content: String,
    #[serde(default)]
    pub source_device: Option<String>,
}

pub async fn healthz(State(state): State<RelayState>) -> Json<RelayHealthResponse> {
    Json(RelayHealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        uptime_sec: state.started_at.elapsed().as_secs(),
    })
}

pub async fn webhook_idea(
    State(state): State<RelayState>,
    _auth: AuthorizedClient<WebhookBucket>,
    RelayJson(req): RelayJson<WebhookIdeaRequest>,
) -> Result<(StatusCode, Json<WebhookIdeaResponse>), RelayError> {
    let out = state.run_db(move |db| db.insert_webhook_idea(req)).await?;
    Ok((StatusCode::CREATED, Json(out)))
}

pub async fn mobile_note(
    State(state): State<RelayState>,
    _auth: AuthorizedClient<WebhookBucket>,
    RelayJson(req): RelayJson<MobileNoteRequest>,
) -> Result<(StatusCode, Json<RelayNoteDto>), RelayError> {
    let out = state
        .run_db(move |db| db.insert_mobile_note(&req.project_slug, &req.content, req.source_device))
        .await?;
    Ok((StatusCode::CREATED, Json(out)))
}

pub async fn mobile_overview(
    State(state): State<RelayState>,
    _auth: AuthorizedClient<OverviewBucket>,
) -> Result<Json<MobileOverviewResponse>, RelayError> {
    let out = state.run_db(|db| db.get_mobile_overview()).await?;
    Ok(Json(out))
}

pub async fn sync(
    State(state): State<RelayState>,
    _auth: AuthorizedClient<SyncBucket>,
    RelayJson(req): RelayJson<RelaySyncRequest>,
) -> Result<Json<RelaySyncResponse>, RelayError> {
    let out = state.run_db(move |db| db.process_sync(req)).await?;
    Ok(Json(out))
}

pub async fn api_not_found() -> RelayError {
    RelayError::not_found("API endpoint not found")
}
