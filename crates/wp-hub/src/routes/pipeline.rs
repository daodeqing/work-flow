use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use wp_core::dto::pipeline::{
    ApplyRolePresetRequest, CreatePipelineRunRequest, CreatePipelineSliceRequest,
    CreateSliceWorktreeRequest, GuardrailTemplateDto, MergeArchiveSliceRequest, MergeDryRunDto,
    PipelineReviewDto, PipelineRoleProfileDto, PipelineRunDetailDto, PipelineRunDto,
    PipelineSliceDto, RecordDesignDecisionRequest, RequestSliceReworkRequest,
    SpawnCleanupSliceRequest, SubmitMainVerifyRequest, SubmitRunAuditRequest,
    SubmitSliceEvidenceRequest, SubmitSliceReviewRequest, TriageReviewRequest,
    UpdatePipelineRunRequest, UpdatePipelineSliceRequest, UpdateRoleProfileRequest,
    WorktreeSessionCandidateDto,
};

use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::state::AppState;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RunListQuery {
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GuardrailQuery {
    pub client: Option<String>,
}

pub async fn list_roles(
    State(state): State<AppState>,
) -> Result<Json<Vec<PipelineRoleProfileDto>>, ApiError> {
    let roles = state.run_core(|core| core.list_pipeline_roles()).await?;
    Ok(Json(roles))
}

pub async fn update_role(
    State(state): State<AppState>,
    Path(role_key): Path<String>,
    AppJson(req): AppJson<UpdateRoleProfileRequest>,
) -> Result<Json<PipelineRoleProfileDto>, ApiError> {
    let updated = state
        .run_core(move |core| core.update_pipeline_role(&role_key, req))
        .await?;
    Ok(Json(updated))
}

pub async fn apply_role_preset(
    State(state): State<AppState>,
    AppJson(req): AppJson<ApplyRolePresetRequest>,
) -> Result<Json<Vec<PipelineRoleProfileDto>>, ApiError> {
    let updated = state
        .run_core(move |core| core.apply_pipeline_role_preset(req))
        .await?;
    Ok(Json(updated))
}

pub async fn list_runs(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<RunListQuery>,
) -> Result<Json<Vec<PipelineRunDto>>, ApiError> {
    let runs = state
        .run_core(move |core| core.list_pipeline_runs(q.project_id.as_deref()))
        .await?;
    Ok(Json(runs))
}

pub async fn create_run(
    State(state): State<AppState>,
    AppJson(req): AppJson<CreatePipelineRunRequest>,
) -> Result<(StatusCode, Json<PipelineRunDetailDto>), ApiError> {
    let created = state
        .run_core(move |core| core.create_pipeline_run(req))
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn get_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PipelineRunDetailDto>, ApiError> {
    let detail = state
        .run_core(move |core| core.get_pipeline_run(&id))
        .await?;
    Ok(Json(detail))
}

pub async fn update_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpdatePipelineRunRequest>,
) -> Result<Json<PipelineRunDto>, ApiError> {
    let updated = state
        .run_core(move |core| core.update_pipeline_run(&id, req))
        .await?;
    Ok(Json(updated))
}

pub async fn delete_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_pipeline_run(&id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn create_slice(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    AppJson(req): AppJson<CreatePipelineSliceRequest>,
) -> Result<(StatusCode, Json<PipelineSliceDto>), ApiError> {
    let created = state
        .run_core(move |core| core.create_pipeline_slice(&run_id, req))
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn update_slice(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpdatePipelineSliceRequest>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let updated = state
        .run_core(move |core| core.update_pipeline_slice(&id, req))
        .await?;
    Ok(Json(updated))
}

pub async fn delete_slice(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_pipeline_slice(&id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn commit_plan(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let slice = state
        .run_core(move |core| core.commit_pipeline_slice_plan(&id))
        .await?;
    Ok(Json(slice))
}

pub async fn record_design_decision(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<RecordDesignDecisionRequest>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let slice = state
        .run_core(move |core| core.record_pipeline_design_decision(&id, req))
        .await?;
    Ok(Json(slice))
}

pub async fn create_worktree(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<CreateSliceWorktreeRequest>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let slice = state
        .run_core(move |core| core.create_pipeline_slice_worktree(&id, req))
        .await?;
    Ok(Json(slice))
}

pub async fn submit_evidence(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<SubmitSliceEvidenceRequest>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let slice = state
        .run_core(move |core| core.submit_pipeline_slice_evidence(&id, req))
        .await?;
    Ok(Json(slice))
}

pub async fn submit_slice_review(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<SubmitSliceReviewRequest>,
) -> Result<Json<PipelineReviewDto>, ApiError> {
    let rev = state
        .run_core(move |core| core.submit_pipeline_slice_review(&id, req))
        .await?;
    Ok(Json(rev))
}

pub async fn request_rework(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<RequestSliceReworkRequest>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let slice = state
        .run_core(move |core| core.request_pipeline_slice_rework(&id, req))
        .await?;
    Ok(Json(slice))
}

pub async fn merge_dry_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MergeDryRunDto>, ApiError> {
    let res = state
        .run_core(move |core| core.preview_pipeline_merge_dry_run(&id))
        .await?;
    Ok(Json(res))
}

pub async fn submit_main_verify(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<SubmitMainVerifyRequest>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let slice = state
        .run_core(move |core| core.submit_pipeline_main_verify(&id, req))
        .await?;
    Ok(Json(slice))
}

pub async fn merge_and_archive(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<MergeArchiveSliceRequest>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let slice = state
        .run_core(move |core| core.merge_and_archive_pipeline_slice(&id, req))
        .await?;
    Ok(Json(slice))
}

pub async fn revert_merged(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PipelineSliceDto>, ApiError> {
    let slice = state
        .run_core(move |core| core.revert_pipeline_merged_slice(&id))
        .await?;
    Ok(Json(slice))
}

pub async fn find_candidate_sessions(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<WorktreeSessionCandidateDto>>, ApiError> {
    let items = state
        .run_core(move |core| core.find_pipeline_worktree_sessions(&id))
        .await?;
    Ok(Json(items))
}

pub async fn submit_run_audit(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    AppJson(req): AppJson<SubmitRunAuditRequest>,
) -> Result<Json<PipelineReviewDto>, ApiError> {
    let rev = state
        .run_core(move |core| core.submit_pipeline_run_audit(&run_id, req))
        .await?;
    Ok(Json(rev))
}

pub async fn triage_review(
    State(state): State<AppState>,
    Path(review_id): Path<String>,
    AppJson(req): AppJson<TriageReviewRequest>,
) -> Result<Json<PipelineReviewDto>, ApiError> {
    let rev = state
        .run_core(move |core| core.triage_pipeline_review(&review_id, req))
        .await?;
    Ok(Json(rev))
}

pub async fn spawn_cleanup_slice(
    State(state): State<AppState>,
    Path(review_id): Path<String>,
    OptionalJson(req): OptionalJson<SpawnCleanupSliceRequest>,
) -> Result<(StatusCode, Json<PipelineSliceDto>), ApiError> {
    let slice = state
        .run_core(move |core| core.spawn_pipeline_cleanup_slice(&review_id, req))
        .await?;
    Ok((StatusCode::CREATED, Json(slice)))
}

pub async fn get_guardrail_template(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<GuardrailQuery>,
) -> Result<Json<GuardrailTemplateDto>, ApiError> {
    let client = q.client.unwrap_or_else(|| "antigravity".to_string());
    let tpl = state
        .run_core(move |core| core.get_pipeline_guardrail_template(&client))
        .await?;
    Ok(Json(tpl))
}
