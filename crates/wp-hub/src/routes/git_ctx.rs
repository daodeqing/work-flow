use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use wp_core::dto::common::HubEvent;
use wp_core::dto::context::{
    ContextHealthDto, PromoteKnowledgeRequest, PromoteKnowledgeResponse, SlimContextRequest,
    SlimContextResponse,
};
use wp_core::dto::git::{
    CreateWipRequest, GitSnapshotDto, GitStatusDto, GitWipResponse, GitWipRollbackResponse,
    RollbackWipRequest,
};

use crate::error::{ApiError, AppJson, OptionalJson};
use crate::state::AppState;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GitSnapshotRequest {
    pub note: Option<String>,
}

pub async fn git_status(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GitStatusDto>, ApiError> {
    let status = state.run_core(move |core| core.git_status(&id)).await?;
    Ok(Json(status))
}

pub async fn git_snapshot(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<GitSnapshotRequest>,
) -> Result<Json<GitSnapshotDto>, ApiError> {
    let snapshot = state
        .run_core(move |core| core.git_snapshot(&id, req.note))
        .await?;
    Ok(Json(snapshot))
}

pub async fn git_wip(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<CreateWipRequest>,
) -> Result<Json<GitWipResponse>, ApiError> {
    let resp = state.run_core(move |core| core.git_wip(&id, req)).await?;
    Ok(Json(resp))
}

pub async fn git_wip_rollback(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<RollbackWipRequest>,
) -> Result<Json<GitWipRollbackResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.git_wip_rollback(&id, req))
        .await?;
    Ok(Json(resp))
}

pub async fn git_head_rollback(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GitWipRollbackResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.git_head_rollback(&id))
        .await?;
    Ok(Json(resp))
}

pub async fn context_health(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ContextHealthDto>, ApiError> {
    let health = state.run_core(move |core| core.context_health(&id)).await?;
    Ok(Json(health))
}

pub async fn slim_context(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<SlimContextRequest>,
) -> Result<Json<SlimContextResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.slim_context(&id, req))
        .await?;
    Ok(Json(resp))
}

pub async fn promote_knowledge(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<PromoteKnowledgeRequest>,
) -> Result<Json<PromoteKnowledgeResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.promote_knowledge(&id, req))
        .await?;
    if !resp.synced_targets.is_empty() {
        state.emit_event(HubEvent::SyncCompleted {
            synced_targets: resp.synced_targets.clone(),
            drift_count: 0,
        });
    }
    Ok(Json(resp))
}
