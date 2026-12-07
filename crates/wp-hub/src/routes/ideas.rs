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

pub enum IdeaAutoMatchOutcome {
    Matched(String),
    NoMatch,
    NotConfigured,
    Failed(String),
}

pub async fn auto_match_idea_project_detailed(
    state: &AppState,
    text: &str,
) -> IdeaAutoMatchOutcome {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return IdeaAutoMatchOutcome::NoMatch;
    }
    let text_owned = trimmed.to_string();
    let prep = match state
        .run_core(move |core| {
            let (url, model, key_opt) = core.effective_decisions_config()?;
            let Some(api_key) = key_opt else {
                return Ok(None);
            };
            let projects =
                core.list_projects(wp_core::dto::projects::ListProjectsQuery::default())?;
            let sanitized = core.sanitize_for_external_decision(&text_owned)?;
            let mut candidates: Vec<(String, String, String)> = Vec::with_capacity(projects.len());
            for p in projects {
                let mut desc_parts: Vec<String> = vec![format!("slug={}", p.slug)];
                if let Some(ref d) = p.description {
                    let clean_d = core.sanitize_for_external_decision(d)?;
                    let clean_d = clean_d.trim();
                    if !clean_d.is_empty() {
                        desc_parts.push(clean_d.to_string());
                    }
                }
                if let Some(ref next) = p.next_action {
                    let clean_n = core.sanitize_for_external_decision(next)?;
                    let clean_n = clean_n.trim();
                    if !clean_n.is_empty() {
                        desc_parts.push(format!("next={clean_n}"));
                    }
                }
                if let Some(ref summary) = p.latest_handoff_summary {
                    let clean_s = core.sanitize_for_external_decision(summary)?;
                    let clean_s = clean_s.trim();
                    if !clean_s.is_empty() {
                        desc_parts.push(format!("recent={clean_s}"));
                    }
                }
                candidates.push((p.id, p.name, desc_parts.join(" | ")));
            }
            Ok(Some((url, model, api_key, sanitized, candidates)))
        })
        .await
    {
        Ok(Some(v)) => v,
        Ok(None) => return IdeaAutoMatchOutcome::NotConfigured,
        Err(err) => return IdeaAutoMatchOutcome::Failed(err.to_string()),
    };

    let (url, model, api_key, sanitized, candidates) = prep;
    if candidates.is_empty() {
        return IdeaAutoMatchOutcome::NoMatch;
    }
    let valid_ids: std::collections::HashSet<String> =
        candidates.iter().map(|(id, _, _)| id.clone()).collect();
    let (outcome_res, rec_opt) = state
        .decisions_client
        .choose_project_for_idea_tracked(&url, &model, &api_key, &sanitized, &candidates)
        .await;
    if let Some(rec) = rec_opt {
        crate::decisions_client::record_usage(state, rec).await;
    }
    match outcome_res {
        Ok(Some((chosen_id, prob))) if prob >= 0.50 && valid_ids.contains(&chosen_id) => {
            IdeaAutoMatchOutcome::Matched(chosen_id)
        }
        Ok(_) => IdeaAutoMatchOutcome::NoMatch,
        Err(err) => IdeaAutoMatchOutcome::Failed(err),
    }
}

pub async fn auto_match_idea_project(state: &AppState, text: &str) -> Option<String> {
    match auto_match_idea_project_detailed(state, text).await {
        IdeaAutoMatchOutcome::Matched(id) => Some(id),
        _ => None,
    }
}

pub async fn create_idea(
    State(state): State<AppState>,
    AppJson(mut req): AppJson<CreateIdeaRequest>,
) -> Result<(StatusCode, Json<IdeaDto>), ApiError> {
    if req.project_id.is_none() && req.auto_match_project.unwrap_or(true) {
        let mut parts: Vec<String> = Vec::new();
        if let Some(t) = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(t.to_string());
        }
        if let Some(c) = req
            .content
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(c.to_string());
        }
        if let Some(b) = req.body.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(b.to_string());
        }
        if let Some(h) = req
            .project_hint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(format!("project_hint: {h}"));
        }
        if !req.tags.is_empty() {
            parts.push(format!("tags: {}", req.tags.join(", ")));
        }
        if !parts.is_empty() {
            let query_text = parts.join("\n");
            if let Some(matched_id) = auto_match_idea_project(&state, &query_text).await {
                req.project_id = Some(matched_id);
            }
        }
    }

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
    AppJson(mut req): AppJson<UpdateIdeaRequest>,
) -> Result<Json<IdeaDto>, ApiError> {
    if req.auto_match_project == Some(true) && req.project_id.is_none() {
        let id_for_read = id.clone();
        let existing = state
            .run_core(move |core| core.get_idea(&id_for_read))
            .await?;
        let mut parts: Vec<String> = Vec::new();
        let title_str = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| existing.title.trim());
        if !title_str.is_empty() {
            parts.push(title_str.to_string());
        }
        let body_str = req
            .content
            .as_deref()
            .or(req.body.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| existing.body.trim());
        if !body_str.is_empty() && body_str != title_str {
            parts.push(body_str.to_string());
        }
        let tags = req.tags.as_deref().unwrap_or(&existing.tags);
        if !tags.is_empty() {
            parts.push(format!("tags: {}", tags.join(", ")));
        }
        let query_text = parts.join("\n");
        match auto_match_idea_project_detailed(&state, &query_text).await {
            IdeaAutoMatchOutcome::Matched(pid) => {
                req.project_id = Some(Some(pid));
            }
            IdeaAutoMatchOutcome::NoMatch => {
                req.project_id = Some(None);
            }
            IdeaAutoMatchOutcome::NotConfigured => {
                return Err(ApiError::with_code(
                    StatusCode::BAD_REQUEST,
                    "config",
                    "decisions_not_configured",
                    "Gemini Decisions API key is not configured",
                ));
            }
            IdeaAutoMatchOutcome::Failed(err) => {
                return Err(ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    "decisions_error",
                    format!("Decisions project matching failed: {err}"),
                ));
            }
        }
    }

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
