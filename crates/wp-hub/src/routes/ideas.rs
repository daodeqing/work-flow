use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use wp_core::dto::common::HubEvent;
use wp_core::dto::ideas::{
    CreateIdeaRequest, IdeaDto, IncubateIdeaRequest, IncubateIdeaResponse, ListIdeasQuery,
    UpdateIdeaRequest,
};

use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::state::AppState;

pub async fn list_ideas(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<ListIdeasQuery>,
) -> Result<Json<Vec<IdeaDto>>, ApiError> {
    let ideas = state.run_core(move |core| core.list_ideas(query)).await?;
    Ok(Json(ideas))
}

pub async fn create_idea(
    State(state): State<AppState>,
    AppJson(req): AppJson<CreateIdeaRequest>,
) -> Result<(StatusCode, Json<IdeaDto>), ApiError> {
    let idea = state.run_core(move |core| core.create_idea(req)).await?;
    state.emit_event(HubEvent::IdeaCreated {
        idea_id: idea.id.clone(),
        title: idea.title.clone(),
        source: idea.source.clone(),
    });
    Ok((StatusCode::CREATED, Json(idea)))
}

pub async fn get_idea(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<IdeaDto>, ApiError> {
    let idea = state.run_core(move |core| core.get_idea(&id)).await?;
    Ok(Json(idea))
}

pub async fn update_idea(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpdateIdeaRequest>,
) -> Result<Json<IdeaDto>, ApiError> {
    let idea = state
        .run_core(move |core| core.update_idea(&id, req))
        .await?;
    Ok(Json(idea))
}

pub async fn delete_idea(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.run_core(move |core| core.delete_idea(&id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn incubate_idea(
    State(state): State<AppState>,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<IncubateIdeaRequest>,
) -> Result<Json<IncubateIdeaResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.incubate_idea(&id, req))
        .await?;
    state.emit_event(HubEvent::ProjectUpdated {
        project_id: resp.project.id.clone(),
        slug: resp.project.slug.clone(),
        status: resp.project.status,
    });
    Ok(Json(resp))
}
