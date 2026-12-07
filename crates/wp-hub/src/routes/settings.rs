use axum::extract::State;
use axum::Json;
use wp_core::client_registry::{ClientDiagnosticsOverviewDto, DismissClientDiagnosticRequest};
use wp_core::dto::common::HubEvent;
use wp_core::dto::relay::{
    AppSettingsDto, DecisionsUsageSummaryDto, RelaySyncResultDto, TestDecisionsRequest,
    TestDecisionsResponse, UpdateSettingsRequest,
};

use crate::error::{ApiError, AppJson, OptionalJson};
use crate::state::AppState;

#[derive(Debug, Clone, serde::Deserialize, Default)]
pub struct ResetDecisionsUsageRequest {
    #[serde(default)]
    pub current_key_only: Option<bool>,
}

pub async fn get_settings(State(state): State<AppState>) -> Result<Json<AppSettingsDto>, ApiError> {
    let settings = state.run_core(|core| core.get_settings()).await?;
    Ok(Json(settings))
}

pub async fn update_settings(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpdateSettingsRequest>,
) -> Result<Json<AppSettingsDto>, ApiError> {
    let settings = state
        .run_core(move |core| core.update_settings(req))
        .await?;
    state.refresh_relay_configured();
    Ok(Json(settings))
}

pub async fn relay_sync_now(
    State(state): State<AppState>,
    OptionalJson(_): OptionalJson<serde_json::Value>,
) -> Result<Json<RelaySyncResultDto>, ApiError> {
    let result = execute_relay_sync(&state).await?;
    Ok(Json(result))
}

pub async fn test_decisions_connection(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<TestDecisionsRequest>,
) -> Result<Json<TestDecisionsResponse>, ApiError> {
    let (saved_url, saved_model, saved_key) = state
        .run_core(|core| core.effective_decisions_config())
        .await?;

    let api_url = req
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(saved_url);
    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(saved_model);
    let api_key = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or(saved_key);

    let Some(key) = api_key else {
        return Ok(Json(TestDecisionsResponse {
            ok: false,
            endpoint: api_url,
            model,
            latency_ms: 0,
            noul_score: None,
            prompt_tokens: None,
            total_tokens: None,
            upstream_limit: None,
            upstream_remaining: None,
            upstream_reset: None,
            error: Some("Decisions API key is not configured".to_string()),
        }));
    };

    let (resp, rec) = state
        .decisions_client
        .test_connection_tracked(&api_url, &model, &key)
        .await;
    crate::decisions_client::record_usage(&state, rec).await;
    Ok(Json(resp))
}

pub async fn get_decisions_usage(
    State(state): State<AppState>,
) -> Result<Json<DecisionsUsageSummaryDto>, ApiError> {
    let summary = state
        .run_core(|core| core.get_decisions_usage_summary())
        .await?;
    Ok(Json(summary))
}

pub async fn reset_decisions_usage(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<ResetDecisionsUsageRequest>,
) -> Result<Json<DecisionsUsageSummaryDto>, ApiError> {
    let current_only = req.current_key_only.unwrap_or(true);
    let summary = state
        .run_core(move |core| {
            let _ = core.reset_decisions_usage(current_only)?;
            core.get_decisions_usage_summary()
        })
        .await?;
    Ok(Json(summary))
}

pub async fn get_client_diagnostics(
    State(state): State<AppState>,
) -> Result<Json<ClientDiagnosticsOverviewDto>, ApiError> {
    let diag = state.run_core(|core| core.get_client_diagnostics()).await?;
    Ok(Json(diag))
}

pub async fn dismiss_client_diagnostic(
    State(state): State<AppState>,
    AppJson(req): AppJson<DismissClientDiagnosticRequest>,
) -> Result<Json<ClientDiagnosticsOverviewDto>, ApiError> {
    let diag = state
        .run_core(move |core| {
            core.dismiss_client_diagnostic(&req.client_id, &req.code)?;
            core.get_client_diagnostics()
        })
        .await?;
    Ok(Json(diag))
}

pub async fn restore_client_diagnostic(
    State(state): State<AppState>,
    AppJson(req): AppJson<DismissClientDiagnosticRequest>,
) -> Result<Json<ClientDiagnosticsOverviewDto>, ApiError> {
    let diag = state
        .run_core(move |core| {
            core.restore_client_diagnostic(&req.client_id, &req.code)?;
            core.get_client_diagnostics()
        })
        .await?;
    Ok(Json(diag))
}

pub async fn execute_relay_sync(state: &AppState) -> Result<RelaySyncResultDto, ApiError> {
    let _guard = state.relay_sync_lock.lock().await;

    let (relay_url_opt, relay_token_opt) = state
        .run_core(|core| core.effective_relay_credentials())
        .await?;

    let relay_url = relay_url_opt
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(ApiError::relay_not_configured)?;
    let relay_token = relay_token_opt
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(ApiError::relay_token_not_configured)?;

    let mut total_pulled_ideas = 0usize;
    let mut total_pulled_notes = 0usize;
    let mut all_created_ideas = Vec::new();
    let mut last_result: Option<RelaySyncResultDto> = None;

    for _batch in 0..500 {
        let sync_req = state
            .run_core(|core| core.prepare_relay_sync_request())
            .await?;
        let pushed_projects = sync_req.projects_snapshot.len();
        let pushed_idea_ids: Vec<String> =
            sync_req.local_ideas.iter().map(|i| i.id.clone()).collect();
        let batch_count = pushed_idea_ids.len();

        let sync_resp = state
            .relay_client
            .post_sync(&relay_url, &relay_token, &sync_req)
            .await?;

        let (result, created_ideas) = state
            .run_core(move |core| {
                core.apply_relay_sync_response_with_pushed(
                    sync_resp,
                    pushed_projects,
                    &pushed_idea_ids,
                )
            })
            .await?;

        total_pulled_ideas += result.pulled_ideas;
        total_pulled_notes += result.pulled_notes;
        all_created_ideas.extend(created_ideas);
        last_result = Some(result);

        if batch_count < wp_core::relay_sync::LOCAL_IDEA_SYNC_BATCH_SIZE {
            break;
        }
    }

    let mut result =
        last_result.ok_or_else(|| ApiError::internal("relay sync produced no result"))?;
    result.pulled_ideas = total_pulled_ideas;
    result.pulled_notes = total_pulled_notes;

    for idea in all_created_ideas {
        state.emit_event(HubEvent::IdeaCreated {
            idea_id: idea.id,
            title: idea.title,
            source: idea.source,
        });
    }
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: vec!["cloud_relay".to_string()],
        drift_count: 0,
    });

    Ok(result)
}
