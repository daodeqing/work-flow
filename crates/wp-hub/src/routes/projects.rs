use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use wp_core::dto::analytics::{EnrichedGlobalAnalyticsDto, ProjectAnalyticsDto};
use wp_core::dto::common::HubEvent;
use wp_core::dto::mcp::{
    GetProjectContextInput, GetProjectContextOutput, HandoffUpdateInput, HandoffUpdateOutput,
};
use wp_core::dto::progress::{
    ApplyMilestoneTemplateRequest, CommitVerificationDto, CreateMilestoneRequest,
    GlobalShippedPulseDto, ProjectMilestoneDto, ProjectProgressDetailDto,
    ProjectVerificationsResponse, RecordVerificationRequest, UpdateMilestoneRequest,
};
use wp_core::dto::projects::{
    CreateProjectRequest, DiscoverProjectsQuery, HandoffDto, ImportProjectsRequest,
    ImportProjectsResult, ListProjectsQuery, OpenDirResponse, ProjectDiscoveryResult, ProjectDto,
    UpdateProjectRequest,
};
use wp_core::dto::review::{
    ExportChangelogRequest, ExportChangelogResponse, HandoffCapsuleDto, OutputReviewCardDto,
};

use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::routes::mcp_http::exec_handoff_update;
use crate::state::AppState;
use crate::sys;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct WindowDaysQuery {
    pub window_days: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LimitQuery {
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ProgressDetailQuery {
    pub refresh: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RecentAchievementsQuery {
    pub days: Option<u32>,
    pub limit: Option<usize>,
    pub refresh: Option<bool>,
}

pub async fn list_projects(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<ListProjectsQuery>,
) -> Result<Json<Vec<ProjectDto>>, ApiError> {
    let projects = state
        .run_core(move |core| core.list_projects(query))
        .await?;
    Ok(Json(projects))
}

pub async fn discover_projects(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<DiscoverProjectsQuery>,
) -> Result<Json<ProjectDiscoveryResult>, ApiError> {
    let result = state
        .run_core(move |core| core.discover_client_projects_query(query))
        .await?;
    Ok(Json(result))
}

pub async fn import_projects(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<ImportProjectsRequest>,
) -> Result<Json<ImportProjectsResult>, ApiError> {
    let result = state
        .run_core(move |core| core.import_discovered_projects(req))
        .await?;
    for project in &result.imported {
        state.emit_event(HubEvent::ProjectUpdated {
            project_id: project.id.clone(),
            slug: project.slug.clone(),
            status: project.status,
        });
    }
    if !result.imported.is_empty() {
        let bg = state.clone();
        tokio::spawn(async move {
            bg.watcher.refresh_unimported_count(&bg).await;
        });
    }
    Ok(Json(result))
}

pub async fn create_project(
    State(state): State<AppState>,
    AppJson(req): AppJson<CreateProjectRequest>,
) -> Result<(StatusCode, Json<ProjectDto>), ApiError> {
    let project = state.run_core(move |core| core.create_project(req)).await?;
    state.emit_event(HubEvent::ProjectUpdated {
        project_id: project.id.clone(),
        slug: project.slug.clone(),
        status: project.status,
    });
    Ok((StatusCode::CREATED, Json(project)))
}

pub async fn get_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectDto>, ApiError> {
    let project = state
        .run_core(move |core| core.resolve_project(&id))
        .await?;
    Ok(Json(project))
}

pub async fn update_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpdateProjectRequest>,
) -> Result<Json<ProjectDto>, ApiError> {
    let project = state
        .run_core(move |core| core.update_project(&id, req))
        .await?;
    state.emit_event(HubEvent::ProjectUpdated {
        project_id: project.id.clone(),
        slug: project.slug.clone(),
        status: project.status,
    });
    Ok(Json(project))
}

pub async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let deleted_id = id.clone();
    state.run_core(move |core| core.delete_project(&id)).await?;
    state.emit_event(HubEvent::ProjectDeleted {
        project_id: deleted_id,
    });
    let bg = state.clone();
    tokio::spawn(async move {
        bg.watcher.refresh_unimported_count(&bg).await;
    });
    Ok(StatusCode::NO_CONTENT)
}

pub async fn project_analytics(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppQuery(q): AppQuery<WindowDaysQuery>,
) -> Result<Json<ProjectAnalyticsDto>, ApiError> {
    let analytics = state
        .run_core(move |core| core.project_analytics(&id, q.window_days))
        .await?;
    Ok(Json(analytics))
}

pub async fn global_analytics(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<WindowDaysQuery>,
) -> Result<Json<EnrichedGlobalAnalyticsDto>, ApiError> {
    let analytics = state
        .run_core(move |core| core.global_analytics_enriched(q.window_days))
        .await?;
    Ok(Json(analytics))
}

pub async fn project_review(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppQuery(q): AppQuery<WindowDaysQuery>,
) -> Result<Json<OutputReviewCardDto>, ApiError> {
    let card = state
        .run_core(move |core| core.generate_output_review_card(&id, q.window_days))
        .await?;
    Ok(Json(card))
}

pub async fn export_changelog(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<ExportChangelogRequest>,
) -> Result<Json<ExportChangelogResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.export_changelog(&id, req))
        .await?;
    Ok(Json(resp))
}

pub async fn project_capsule(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<HandoffCapsuleDto>, ApiError> {
    let capsule = state
        .run_core(move |core| core.generate_handoff_capsule(&id))
        .await?;
    Ok(Json(capsule))
}

pub async fn open_dir(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OpenDirResponse>, ApiError> {
    let project = state
        .run_core(move |core| core.resolve_project(&id))
        .await?;
    let local_path = project
        .local_path
        .ok_or_else(|| ApiError::validation("project local_path is not set"))?;
    let no_gui_open = state.no_gui_open;
    let resp = tokio::task::spawn_blocking(move || sys::open_local_dir(&local_path, no_gui_open))
        .await
        .map_err(|err| ApiError::internal(format!("blocking task failed: {err}")))??;
    Ok(Json(resp))
}

pub async fn project_context(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GetProjectContextOutput>, ApiError> {
    let ctx = state
        .run_core(move |core| {
            core.get_project_context(GetProjectContextInput {
                project_slug_or_path: id,
            })
        })
        .await?;
    Ok(Json(ctx))
}

pub async fn project_handoffs(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppQuery(q): AppQuery<LimitQuery>,
) -> Result<Json<Vec<HandoffDto>>, ApiError> {
    let limit = q.limit.unwrap_or(10).clamp(1, 200);
    let handoffs = state
        .run_core(move |core| {
            let project = core.resolve_project(&id)?;
            core.list_recent_handoffs(&project.id, limit)
        })
        .await?;
    Ok(Json(handoffs))
}

pub async fn create_handoff(
    State(state): State<AppState>,
    AppJson(input): AppJson<HandoffUpdateInput>,
) -> Result<Json<HandoffUpdateOutput>, ApiError> {
    let out = exec_handoff_update(&state, input).await?;
    Ok(Json(out))
}

pub async fn global_shipped_pulse(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<RecentAchievementsQuery>,
) -> Result<Json<GlobalShippedPulseDto>, ApiError> {
    let refresh = q.refresh.unwrap_or(false);
    if refresh {
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            crate::routes::github::sync_linked_github_snapshots(&state, true),
        )
        .await;
    }
    let pulse = state
        .run_core(move |core| core.get_global_shipped_pulse_with_refresh(q.days, q.limit, refresh))
        .await?;
    if !refresh {
        crate::routes::github::maybe_spawn_stale_github_snapshot_sync(state.clone());
    }
    Ok(Json(pulse))
}

pub async fn project_progress(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppQuery(q): AppQuery<ProgressDetailQuery>,
) -> Result<Json<ProjectProgressDetailDto>, ApiError> {
    let refresh = q.refresh.unwrap_or(false);
    let initial = state
        .run_core({
            let id_c = id.clone();
            move |core| core.get_project_progress(&id_c, refresh)
        })
        .await?;

    let needs_live_fetch =
        refresh || (initial.summary.github_repo.is_some() && initial.github_snapshot.is_none());
    if needs_live_fetch {
        if let Some(ref repo_slug) = initial.summary.github_repo {
            if let Ok(Some(token)) = state
                .run_core(|core| core.get_github_token_internal())
                .await
            {
                if let Ok(snap) = state
                    .github_client
                    .fetch_repo_snapshot(&token, repo_slug)
                    .await
                {
                    let _ = state
                        .run_core(move |core| core.save_github_repo_snapshot(&snap))
                        .await;
                    let updated = state
                        .run_core(move |core| core.get_project_progress(&id, refresh))
                        .await?;
                    return Ok(Json(updated));
                }
            }
        }
    } else if initial.github_snapshot.as_ref().is_some_and(|s| {
        crate::routes::github::is_snapshot_stale(
            Some(&s.fetched_at),
            crate::routes::github::github_snapshot_ttl_secs(),
        )
    }) {
        crate::routes::github::maybe_spawn_stale_github_snapshot_sync(state.clone());
    }

    Ok(Json(initial))
}

pub async fn list_milestones(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<ProjectMilestoneDto>>, ApiError> {
    let items = state
        .run_core(move |core| core.list_project_milestones(&id))
        .await?;
    Ok(Json(items))
}

pub async fn create_milestone(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<CreateMilestoneRequest>,
) -> Result<(StatusCode, Json<ProjectMilestoneDto>), ApiError> {
    let (item, proj) = state
        .run_core(move |core| {
            let item = core.create_project_milestone(&id, req)?;
            let proj = core.resolve_project(&item.project_id)?;
            Ok((item, proj))
        })
        .await?;
    state.emit_event(HubEvent::ProjectUpdated {
        project_id: proj.id,
        slug: proj.slug,
        status: proj.status,
    });
    Ok((StatusCode::CREATED, Json(item)))
}

pub async fn apply_milestone_template(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<ApplyMilestoneTemplateRequest>,
) -> Result<Json<Vec<ProjectMilestoneDto>>, ApiError> {
    let (items, proj) = state
        .run_core(move |core| {
            let proj = core.resolve_project(&id)?;
            let items = core.apply_milestone_template(&proj.id, req)?;
            Ok((items, proj))
        })
        .await?;
    state.emit_event(HubEvent::ProjectUpdated {
        project_id: proj.id,
        slug: proj.slug,
        status: proj.status,
    });
    Ok(Json(items))
}

pub async fn update_milestone(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpdateMilestoneRequest>,
) -> Result<Json<ProjectMilestoneDto>, ApiError> {
    let (item, proj) = state
        .run_core(move |core| {
            let item = core.update_project_milestone(&id, req)?;
            let proj = core.resolve_project(&item.project_id)?;
            Ok((item, proj))
        })
        .await?;
    state.emit_event(HubEvent::ProjectUpdated {
        project_id: proj.id,
        slug: proj.slug,
        status: proj.status,
    });
    Ok(Json(item))
}

pub async fn delete_milestone(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_project_milestone(&id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_verifications(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppQuery(q): AppQuery<LimitQuery>,
) -> Result<Json<ProjectVerificationsResponse>, ApiError> {
    let res = state
        .run_core(move |core| core.list_project_verifications(&id, q.limit))
        .await?;
    Ok(Json(res))
}

pub async fn record_verification(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<RecordVerificationRequest>,
) -> Result<(StatusCode, Json<CommitVerificationDto>), ApiError> {
    let (item, proj) = state
        .run_core(move |core| {
            let item = core.record_commit_verification(&id, req)?;
            let proj = core.resolve_project(&item.project_id)?;
            Ok((item, proj))
        })
        .await?;
    state.emit_event(HubEvent::ProjectUpdated {
        project_id: proj.id,
        slug: proj.slug,
        status: proj.status,
    });
    Ok((StatusCode::CREATED, Json(item)))
}
