use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use wp_core::dto::common::HubEvent;
use wp_core::dto::sync::{SyncRollbackRequest, SyncRollbackResponse};
use wp_core::dto::workflows::{
    ClearAllWorkflowsResponse, CloneWorkflowRequest, CodexSubagentSettingsDto,
    CreateWorkflowRequest, CustomClientEntry, CustomModelEntry, DispatchWorkflowSubagentRequest,
    DispatchWorkflowSubagentResponse, GenerateWorkflowLaunchPromptRequest,
    SetWorkflowProjectsRequest, SyncWorkflowRequest, SyncWorkflowResponse,
    UpdateCodexSubagentSettingsRequest, UpdateWorkflowRequest, UpsertCustomClientRequest,
    UpsertCustomModelRequest, WorkflowConfig, WorkflowDiscoveredClientDto,
    WorkflowLaunchPromptResponse, WorkflowVerifyResponse,
};

use crate::client_discovery;
use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::state::AppState;
use crate::workflow_runtime;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct WorkflowListQuery {
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CustomModelListQuery {
    pub client_id: Option<String>,
}

pub async fn list_workflows(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<WorkflowListQuery>,
) -> Result<Json<Vec<WorkflowConfig>>, ApiError> {
    let items = state
        .run_core(move |core| core.list_workflows(query.project_id.as_deref()))
        .await?;
    Ok(Json(items))
}

pub async fn create_workflow(
    State(state): State<AppState>,
    AppJson(req): AppJson<CreateWorkflowRequest>,
) -> Result<(StatusCode, Json<WorkflowConfig>), ApiError> {
    let wf = state
        .run_core(move |core| core.create_workflow(req))
        .await?;
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: wf.id.clone(),
        action: "created".to_string(),
    });
    Ok((StatusCode::CREATED, Json(wf)))
}

pub async fn get_workflow(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<WorkflowConfig>, ApiError> {
    let wf = state.run_core(move |core| core.get_workflow(&id)).await?;
    Ok(Json(wf))
}

pub async fn update_workflow(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpdateWorkflowRequest>,
) -> Result<Json<WorkflowConfig>, ApiError> {
    let wf = state
        .run_core(move |core| core.update_workflow(&id, req))
        .await?;
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: wf.id.clone(),
        action: "updated".to_string(),
    });
    Ok(Json(wf))
}

pub async fn clone_workflow(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<CloneWorkflowRequest>,
) -> Result<(StatusCode, Json<WorkflowConfig>), ApiError> {
    let wf = state
        .run_core(move |core| core.clone_workflow(&id, req))
        .await?;
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: wf.id.clone(),
        action: "cloned".to_string(),
    });
    Ok((StatusCode::CREATED, Json(wf)))
}

pub async fn delete_workflow(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let deleted_id = id.clone();
    state
        .run_core(move |core| core.delete_workflow(&id))
        .await?;
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: deleted_id,
        action: "deleted".to_string(),
    });
    Ok(StatusCode::NO_CONTENT)
}

pub async fn reset_builtin_workflow(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<WorkflowConfig>, ApiError> {
    let wf = state
        .run_core(move |core| core.reset_builtin_workflow(&id))
        .await?;
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: wf.id.clone(),
        action: "reset".to_string(),
    });
    Ok(Json(wf))
}

pub async fn set_workflow_projects(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<SetWorkflowProjectsRequest>,
) -> Result<Json<WorkflowConfig>, ApiError> {
    let wf = state
        .run_core(move |core| core.set_workflow_projects(&id, req))
        .await?;
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: wf.id.clone(),
        action: "bindings_updated".to_string(),
    });
    Ok(Json(wf))
}

pub async fn bind_workflow_project(
    State(state): State<AppState>,
    Path((id, project_id)): Path<(String, String)>,
) -> Result<Json<WorkflowConfig>, ApiError> {
    let wf = state
        .run_core(move |core| core.add_workflow_project(&id, &project_id))
        .await?;
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: wf.id.clone(),
        action: "project_bound".to_string(),
    });
    Ok(Json(wf))
}

pub async fn unbind_workflow_project(
    State(state): State<AppState>,
    Path((id, project_id)): Path<(String, String)>,
) -> Result<Json<WorkflowConfig>, ApiError> {
    let wf = state
        .run_core(move |core| core.remove_workflow_project(&id, &project_id))
        .await?;
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: wf.id.clone(),
        action: "project_unbound".to_string(),
    });
    Ok(Json(wf))
}

pub async fn list_project_workflows(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<WorkflowConfig>>, ApiError> {
    let items = state
        .run_core(move |core| core.list_workflows_for_project(&project_id))
        .await?;
    Ok(Json(items))
}

pub async fn sync_workflow(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<SyncWorkflowRequest>,
) -> Result<Json<SyncWorkflowResponse>, ApiError> {
    let wf_id = id.clone();
    let resp = state
        .run_core(move |core| core.sync_workflow(&id, req))
        .await?;
    if !resp.dry_run {
        if !resp.applied_files.is_empty() {
            state.emit_event(HubEvent::SyncCompleted {
                synced_targets: resp.applied_files.clone(),
                drift_count: 0,
            });
        }
        state.emit_event(HubEvent::WorkflowUpdated {
            workflow_id: wf_id,
            action: "synced".to_string(),
        });
    }
    Ok(Json(resp))
}

pub async fn sync_workflow_rollback(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<SyncRollbackRequest>,
) -> Result<Json<SyncRollbackResponse>, ApiError> {
    let (resp, workflow_id) = state
        .run_core(move |core| core.workflow_sync_rollback_with_workflow_id(req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.restored_files.clone(),
        drift_count: 0,
    });
    if let Some(wf_id) = workflow_id {
        state.emit_event(HubEvent::WorkflowUpdated {
            workflow_id: wf_id,
            action: "sync_rolled_back".to_string(),
        });
    }
    Ok(Json(resp))
}

pub async fn launch_prompt(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<GenerateWorkflowLaunchPromptRequest>,
) -> Result<Json<WorkflowLaunchPromptResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.build_workflow_launch_prompt(&id, req))
        .await?;
    Ok(Json(resp))
}

pub async fn list_custom_models(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<CustomModelListQuery>,
) -> Result<Json<Vec<CustomModelEntry>>, ApiError> {
    let items = state
        .run_core(move |core| core.list_custom_models(query.client_id.as_deref()))
        .await?;
    Ok(Json(items))
}

pub async fn create_custom_model(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpsertCustomModelRequest>,
) -> Result<(StatusCode, Json<CustomModelEntry>), ApiError> {
    let item = state
        .run_core(move |core| core.create_custom_model(req))
        .await?;
    state.emit_event(HubEvent::RegistryUpdated {
        kind: "models".to_string(),
    });
    Ok((StatusCode::CREATED, Json(item)))
}

pub async fn update_custom_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpsertCustomModelRequest>,
) -> Result<Json<CustomModelEntry>, ApiError> {
    let item = state
        .run_core(move |core| core.update_custom_model(&id, req))
        .await?;
    state.emit_event(HubEvent::RegistryUpdated {
        kind: "models".to_string(),
    });
    Ok(Json(item))
}

pub async fn delete_custom_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_custom_model(&id))
        .await?;
    state.emit_event(HubEvent::RegistryUpdated {
        kind: "models".to_string(),
    });
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_custom_clients(
    State(state): State<AppState>,
) -> Result<Json<Vec<CustomClientEntry>>, ApiError> {
    let items = state.run_core(|core| core.list_custom_clients()).await?;
    Ok(Json(items))
}

pub async fn create_custom_client(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpsertCustomClientRequest>,
) -> Result<(StatusCode, Json<CustomClientEntry>), ApiError> {
    let item = state
        .run_core(move |core| core.create_custom_client(req))
        .await?;
    state.emit_event(HubEvent::RegistryUpdated {
        kind: "clients".to_string(),
    });
    Ok((StatusCode::CREATED, Json(item)))
}

pub async fn update_custom_client(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpsertCustomClientRequest>,
) -> Result<Json<CustomClientEntry>, ApiError> {
    let item = state
        .run_core(move |core| core.update_custom_client(&id, req))
        .await?;
    state.emit_event(HubEvent::RegistryUpdated {
        kind: "clients".to_string(),
    });
    Ok(Json(item))
}

pub async fn delete_custom_client(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_custom_client(&id))
        .await?;
    state.emit_event(HubEvent::RegistryUpdated {
        kind: "clients".to_string(),
    });
    Ok(StatusCode::NO_CONTENT)
}

pub async fn discover_clients(
    State(state): State<AppState>,
) -> Result<Json<Vec<WorkflowDiscoveredClientDto>>, ApiError> {
    let items = client_discovery::discover_workflow_clients(&state).await?;
    Ok(Json(items))
}

pub async fn verify_workflow(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<WorkflowVerifyResponse>, ApiError> {
    let res = workflow_runtime::verify_workflow(&state, &id).await?;
    Ok(Json(res))
}

pub async fn dispatch_subagent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<DispatchWorkflowSubagentRequest>,
) -> Result<Json<DispatchWorkflowSubagentResponse>, ApiError> {
    let res = workflow_runtime::dispatch_workflow_subagent(&state, &id, req).await?;
    Ok(Json(res))
}

pub async fn clear_all_workflows(
    State(state): State<AppState>,
) -> Result<Json<ClearAllWorkflowsResponse>, ApiError> {
    let resp = state.run_core(|core| core.clear_all_workflows()).await?;
    let mut synced_targets = resp.modified_files.clone();
    synced_targets.extend(resp.removed_files.clone());
    if !synced_targets.is_empty() {
        state.emit_event(HubEvent::SyncCompleted {
            synced_targets,
            drift_count: 0,
        });
    }
    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: "*".to_string(),
        action: "cleared_all".to_string(),
    });
    Ok(Json(resp))
}

pub async fn get_codex_subagent_settings(
    State(state): State<AppState>,
) -> Result<Json<CodexSubagentSettingsDto>, ApiError> {
    let settings = state
        .run_core(|core| core.get_codex_subagent_settings())
        .await?;
    Ok(Json(settings))
}

pub async fn update_codex_subagent_settings(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpdateCodexSubagentSettingsRequest>,
) -> Result<Json<CodexSubagentSettingsDto>, ApiError> {
    let settings = state
        .run_core(move |core| core.update_codex_subagent_settings(req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: vec![settings.config_path.clone()],
        drift_count: 0,
    });
    state.emit_event(HubEvent::RegistryUpdated {
        kind: "clients".to_string(),
    });
    Ok(Json(settings))
}
