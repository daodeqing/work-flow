use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use wp_core::dto::common::{ClientSource, HubEvent};
use wp_core::dto::intelligence::{
    SyncWfSkillRouterRequest, SyncWfSkillRouterResponse, WfSkillRouterStatusResponse,
};
use wp_core::dto::mcp::{WfSkillInput, WfSkillOutput};
use wp_core::dto::sync::{
    CreatePromptPresetRequest, DiscoverSkillsRequest, DiscoverSkillsResponse, GlobalRulesDto,
    ImportSkillsRequest, ImportSkillsResponse, McpActionResponse, McpRegisterRequest,
    PromptPresetDto, SkillSummaryDto, SyncApplyRequest, SyncApplyResponse, SyncPreviewRequest,
    SyncPreviewResponse, SyncRollbackRequest, SyncRollbackResponse, UpdateGlobalRulesRequest,
    UpdatePromptPresetRequest,
};
use wp_core::dto::workbench::{
    BatchDeleteSkillsRequest, BatchDeleteSkillsResponse, DeleteProjectAgentFileRequest,
    DeleteProjectAgentFileResponse, DeleteWorkbenchSkillQuery, InstructionsOverviewResponse,
    ManagedSkillDetailDto, ProjectAgentFileDto, ProjectAgentsOverviewResponse,
    RestoreSkillBackupRequest, RestoreSkillBackupResponse, SkillBackupDiffResponse,
    SkillBackupItemDto, SkillWorkbenchDetailQuery, SkillWorkbenchListQuery,
    SkillWorkbenchListResponse, SkillWorkbenchMutationResponse, SyncInstructionsRequest,
    SyncInstructionsResponse, SyncWorkbenchSkillRequest, UpdateClientInstructionRequest,
    UpdateProjectAgentFileRequest, UpsertWorkbenchSkillRequest,
};

#[derive(Debug, Clone, serde::Deserialize, Default)]
pub struct SkillBackupDiffQuery {
    pub client: Option<ClientSource>,
}

use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::state::AppState;

// --- Unified + Per-Client Skill Workbench ---

pub async fn list_skills_workbench(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<SkillWorkbenchListQuery>,
) -> Result<Json<SkillWorkbenchListResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.list_workbench_skills(query))
        .await?;
    Ok(Json(resp))
}

pub async fn get_skill_workbench_detail(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    AppQuery(query): AppQuery<SkillWorkbenchDetailQuery>,
) -> Result<Json<ManagedSkillDetailDto>, ApiError> {
    let resp = state
        .run_core(move |core| core.get_workbench_skill_detail(&slug, query))
        .await?;
    Ok(Json(resp))
}

pub async fn upsert_skill_workbench(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpsertWorkbenchSkillRequest>,
) -> Result<Json<SkillWorkbenchMutationResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.upsert_workbench_skill(req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.written_paths.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn sync_skill_workbench(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    AppJson(req): AppJson<SyncWorkbenchSkillRequest>,
) -> Result<Json<SkillWorkbenchMutationResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.sync_workbench_skill(&slug, req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.written_paths.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn delete_skill_workbench(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    AppQuery(query): AppQuery<DeleteWorkbenchSkillQuery>,
) -> Result<Json<SkillWorkbenchMutationResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.delete_workbench_skill(&slug, query))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.removed_paths.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn batch_delete_skills_workbench(
    State(state): State<AppState>,
    AppJson(req): AppJson<BatchDeleteSkillsRequest>,
) -> Result<Json<BatchDeleteSkillsResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.batch_delete_workbench_skills(req))
        .await?;
    if !resp.deleted.is_empty() {
        state.emit_event(HubEvent::SyncCompleted {
            synced_targets: resp.deleted.clone(),
            drift_count: 0,
        });
    }
    Ok(Json(resp))
}

pub async fn list_skill_backups(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<Vec<SkillBackupItemDto>>, ApiError> {
    let items = state
        .run_core(move |core| core.list_skill_backups(&slug))
        .await?;
    Ok(Json(items))
}

pub async fn diff_skill_backup(
    State(state): State<AppState>,
    Path((slug, backup_id)): Path<(String, String)>,
    AppQuery(query): AppQuery<SkillBackupDiffQuery>,
) -> Result<Json<SkillBackupDiffResponse>, ApiError> {
    let diff = state
        .run_core(move |core| core.diff_skill_backup(&slug, &backup_id, query.client))
        .await?;
    Ok(Json(diff))
}

pub async fn restore_skill_backup(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    AppJson(req): AppJson<RestoreSkillBackupRequest>,
) -> Result<Json<RestoreSkillBackupResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.restore_skill_backup(&slug, req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.restored_paths.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

// --- Live Personal Instructions ---

pub async fn get_instructions(
    State(state): State<AppState>,
) -> Result<Json<InstructionsOverviewResponse>, ApiError> {
    let resp = state
        .run_core(|core| core.get_instructions_overview())
        .await?;
    Ok(Json(resp))
}

pub async fn update_instruction(
    State(state): State<AppState>,
    Path(client_raw): Path<String>,
    AppJson(req): AppJson<UpdateClientInstructionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Ok(client) = parse_instruction_client_param(&client_raw) {
        let dto = state
            .run_core(move |core| core.update_client_instruction(client, req))
            .await?;
        state.emit_event(HubEvent::SyncCompleted {
            synced_targets: vec![dto.file_path.clone()],
            drift_count: 0,
        });
        let val = serde_json::to_value(dto).map_err(|e| ApiError::internal(e.to_string()))?;
        return Ok(Json(val));
    }
    let cid = client_raw.trim().to_string();
    let dto = state
        .run_core(move |core| core.update_extra_client_instruction(&cid, req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: vec![dto.file_path.clone()],
        drift_count: 0,
    });
    let val = serde_json::to_value(dto).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(val))
}

pub async fn sync_instructions(
    State(state): State<AppState>,
    AppJson(req): AppJson<SyncInstructionsRequest>,
) -> Result<Json<SyncInstructionsResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.sync_client_instructions(req))
        .await?;
    let mut synced_targets: Vec<String> =
        resp.updated.iter().map(|u| u.file_path.clone()).collect();
    synced_targets.extend(resp.extra_updated.iter().map(|u| u.file_path.clone()));
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets,
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn list_project_agent_files(
    State(state): State<AppState>,
) -> Result<Json<ProjectAgentsOverviewResponse>, ApiError> {
    let resp = state
        .run_core(|core| core.list_project_agent_files())
        .await?;
    Ok(Json(resp))
}

pub async fn update_project_agent_file(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpdateProjectAgentFileRequest>,
) -> Result<Json<ProjectAgentFileDto>, ApiError> {
    let dto = state
        .run_core(move |core| core.update_project_agent_file(req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: vec![dto.file_path.clone()],
        drift_count: 0,
    });
    Ok(Json(dto))
}

pub async fn delete_project_agent_file(
    State(state): State<AppState>,
    AppJson(req): AppJson<DeleteProjectAgentFileRequest>,
) -> Result<Json<DeleteProjectAgentFileResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.delete_project_agent_file(req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: vec![resp.deleted_path.clone()],
        drift_count: 0,
    });
    Ok(Json(resp))
}

fn parse_instruction_client_param(raw: &str) -> Result<ClientSource, ApiError> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "antigravity" | "gemini" => Ok(ClientSource::Antigravity),
        "codex" | "chatgpt" => Ok(ClientSource::Codex),
        "claude" => Ok(ClientSource::Claude),
        "t3" => Ok(ClientSource::T3),
        _ => Err(ApiError::bad_request(format!(
            "unsupported instruction client '{raw}' (expected antigravity, codex, claude, or t3)"
        ))),
    }
}

// --- Legacy SSOT Skills, Prompts, Rules & Sync ---

pub async fn discover_skills_get(
    State(state): State<AppState>,
) -> Result<Json<DiscoverSkillsResponse>, ApiError> {
    let resp = state
        .run_core(|core| core.discover_skills(DiscoverSkillsRequest::default()))
        .await?;
    Ok(Json(resp))
}

pub async fn discover_skills(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<DiscoverSkillsRequest>,
) -> Result<Json<DiscoverSkillsResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.discover_skills(req))
        .await?;
    Ok(Json(resp))
}

pub async fn list_prompts(
    State(state): State<AppState>,
) -> Result<Json<Vec<PromptPresetDto>>, ApiError> {
    let presets = state.run_core(|core| core.list_prompt_presets()).await?;
    Ok(Json(presets))
}

pub async fn create_prompt(
    State(state): State<AppState>,
    AppJson(req): AppJson<CreatePromptPresetRequest>,
) -> Result<(StatusCode, Json<PromptPresetDto>), ApiError> {
    let preset = state
        .run_core(move |core| core.create_prompt_preset(req))
        .await?;
    Ok((StatusCode::CREATED, Json(preset)))
}

pub async fn update_prompt(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpdatePromptPresetRequest>,
) -> Result<Json<PromptPresetDto>, ApiError> {
    let preset = state
        .run_core(move |core| core.update_prompt_preset(&id, req))
        .await?;
    Ok(Json(preset))
}

pub async fn delete_prompt(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_prompt_preset(&id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn import_skills(
    State(state): State<AppState>,
    AppJson(req): AppJson<ImportSkillsRequest>,
) -> Result<Json<ImportSkillsResponse>, ApiError> {
    let resp = state.run_core(move |core| core.import_skills(req)).await?;
    Ok(Json(resp))
}

pub async fn list_skills(
    State(state): State<AppState>,
) -> Result<Json<Vec<SkillSummaryDto>>, ApiError> {
    let skills = state.run_core(|core| core.list_skills()).await?;
    Ok(Json(skills))
}

pub async fn get_rules(State(state): State<AppState>) -> Result<Json<GlobalRulesDto>, ApiError> {
    let rules = state.run_core(|core| core.get_global_rules()).await?;
    Ok(Json(rules))
}

pub async fn update_rules(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpdateGlobalRulesRequest>,
) -> Result<Json<GlobalRulesDto>, ApiError> {
    let rules = state
        .run_core(move |core| core.update_global_rules(req))
        .await?;
    Ok(Json(rules))
}

pub async fn sync_preview(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<SyncPreviewRequest>,
) -> Result<Json<SyncPreviewResponse>, ApiError> {
    let resp = state.run_core(move |core| core.sync_preview(req)).await?;
    Ok(Json(resp))
}

pub async fn sync_apply(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<SyncApplyRequest>,
) -> Result<Json<SyncApplyResponse>, ApiError> {
    let resp = state.run_core(move |core| core.sync_apply(req)).await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.applied_targets.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn sync_rollback(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<SyncRollbackRequest>,
) -> Result<Json<SyncRollbackResponse>, ApiError> {
    let resp = state.run_core(move |core| core.sync_rollback(req)).await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.restored_files.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn mcp_register(
    State(state): State<AppState>,
    AppJson(req): AppJson<McpRegisterRequest>,
) -> Result<Json<McpActionResponse>, ApiError> {
    let resp = state.run_core(move |core| core.mcp_register(req)).await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.modified_files.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn mcp_rollback(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<SyncRollbackRequest>,
) -> Result<Json<SyncRollbackResponse>, ApiError> {
    let resp = state.run_core(move |core| core.mcp_rollback(req)).await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.restored_files.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

// --- Auto-Sync File Watcher Control ---

pub async fn get_watcher_status(
    State(state): State<AppState>,
) -> Result<Json<wp_core::dto::sync::WatcherStatusDto>, ApiError> {
    Ok(Json(state.watcher.status()))
}

pub async fn trigger_sync(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<wp_core::dto::sync::TriggerSyncRequest>,
) -> Result<Json<wp_core::dto::sync::WatcherStatusDto>, ApiError> {
    let status = state
        .watcher
        .run_incremental_sync(&state, req.clients, true)
        .await?;
    Ok(Json(status))
}

pub async fn toggle_watcher(
    State(state): State<AppState>,
    AppJson(req): AppJson<wp_core::dto::sync::ToggleWatcherRequest>,
) -> Result<Json<wp_core::dto::sync::WatcherStatusDto>, ApiError> {
    let status = state.watcher.set_paused(req.paused);
    Ok(Json(status))
}

// --- Skill Download & Multi-Target Installer ---

pub async fn search_skills(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<crate::skill_installer::SkillSearchQuery>,
) -> Result<Json<crate::skill_installer::SkillSearchResponseDto>, ApiError> {
    let resp = crate::skill_installer::search_github_skills(&state, &query.q).await?;
    Ok(Json(resp))
}

pub async fn preview_skill_install(
    State(state): State<AppState>,
    AppJson(req): AppJson<crate::skill_installer::PreviewSkillInstallRequest>,
) -> Result<Json<crate::skill_installer::PreviewSkillInstallResponse>, ApiError> {
    let resp = crate::skill_installer::preview_skill_source(&state, req).await?;
    Ok(Json(resp))
}

pub async fn execute_skill_install(
    State(state): State<AppState>,
    AppJson(req): AppJson<crate::skill_installer::ExecuteSkillInstallRequest>,
) -> Result<Json<wp_core::dto::workbench::InstallSkillBundleResponse>, ApiError> {
    let resp = crate::skill_installer::install_skill_from_source(&state, req).await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: resp.written_paths.clone(),
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn route_skill(
    State(state): State<AppState>,
    AppJson(req): AppJson<WfSkillInput>,
) -> Result<Json<WfSkillOutput>, ApiError> {
    let out = super::mcp_http::exec_wf_skill(&state, req).await?;
    Ok(Json(out))
}

pub async fn get_skill_router_status(
    State(state): State<AppState>,
) -> Result<Json<WfSkillRouterStatusResponse>, ApiError> {
    let resp = state
        .run_core(|core| core.get_wf_skill_router_status())
        .await?;
    Ok(Json(resp))
}

pub async fn sync_skill_router(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<SyncWfSkillRouterRequest>,
) -> Result<Json<SyncWfSkillRouterResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.sync_wf_skill_router(req))
        .await?;
    if !resp.dry_run && !resp.applied_files.is_empty() {
        state.emit_event(HubEvent::SyncCompleted {
            synced_targets: resp.applied_files.clone(),
            drift_count: 0,
        });
    }
    Ok(Json(resp))
}
