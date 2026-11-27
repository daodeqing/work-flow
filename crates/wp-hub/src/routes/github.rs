use std::sync::Arc;

use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use tokio::sync::Semaphore;
use wp_core::dto::common::HubEvent;
use wp_core::dto::github::{
    GitHubAccountStatusDto, GitHubAutoMatchResponse, GitHubPrDetailDto, GitHubRepoItemDto,
    SaveGitHubTokenRequest,
};
use wp_core::dto::progress::ProjectProgressDetailDto;
use wp_core::github::validate_github_repo_slug;

use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::state::AppState;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RefreshQuery {
    pub refresh: Option<bool>,
}

pub async fn get_status(
    State(state): State<AppState>,
) -> Result<Json<GitHubAccountStatusDto>, ApiError> {
    let status = state
        .run_core(|core| core.get_github_account_status())
        .await?;
    Ok(Json(status))
}

pub async fn save_token(
    State(state): State<AppState>,
    AppJson(req): AppJson<SaveGitHubTokenRequest>,
) -> Result<Json<GitHubAccountStatusDto>, ApiError> {
    let token = req.token.trim().to_string();
    if token.is_empty() {
        return Err(ApiError::validation("GitHub token cannot be empty"));
    }

    let username = state.github_client.verify_user(&token).await?;
    state
        .run_core({
            let token = token.clone();
            let username = username.clone();
            move |core| core.save_github_account(&token, &username)
        })
        .await?;

    if let Ok(repos) = state.github_client.list_user_repos(&token).await {
        let _ = state
            .run_core(move |core| core.save_github_repos_catalog(&repos))
            .await;
    }

    let status = state
        .run_core(|core| core.get_github_account_status())
        .await?;
    Ok(Json(status))
}

pub async fn clear_token(
    State(state): State<AppState>,
) -> Result<Json<GitHubAccountStatusDto>, ApiError> {
    let status = state.run_core(|core| core.clear_github_account()).await?;
    Ok(Json(status))
}

pub async fn list_repos(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<RefreshQuery>,
) -> Result<Json<Vec<GitHubRepoItemDto>>, ApiError> {
    let cached = state
        .run_core(|core| core.list_cached_github_repos())
        .await?;
    if !q.refresh.unwrap_or(false) && !cached.is_empty() {
        return Ok(Json(cached));
    }

    let Some(token) = state
        .run_core(|core| core.get_github_token_internal())
        .await?
    else {
        return Ok(Json(cached));
    };

    let repos = state.github_client.list_user_repos(&token).await?;
    let repos_clone = repos.clone();
    state
        .run_core(move |core| core.save_github_repos_catalog(&repos_clone))
        .await?;
    Ok(Json(repos))
}

pub async fn auto_match(
    State(state): State<AppState>,
    OptionalJson(_): OptionalJson<serde_json::Value>,
) -> Result<Json<GitHubAutoMatchResponse>, ApiError> {
    let mut repos = state
        .run_core(|core| core.list_cached_github_repos())
        .await?;
    let token_opt = state
        .run_core(|core| core.get_github_token_internal())
        .await?;

    if repos.is_empty() {
        if let Some(ref token) = token_opt {
            if let Ok(fetched) = state.github_client.list_user_repos(token).await {
                let fetched_c = fetched.clone();
                let _ = state
                    .run_core(move |core| core.save_github_repos_catalog(&fetched_c))
                    .await;
                repos = fetched;
            }
        }
    }

    let result = state
        .run_core(move |core| core.auto_match_projects_to_github(&repos))
        .await?;

    if let Some(token) = token_opt {
        let sem = Arc::new(Semaphore::new(4));
        let mut handles = Vec::new();
        for item in result.matched.iter().take(8) {
            let repo_slug = item.github_repo.clone();
            let cli = state.github_client.clone();
            let st = state.clone();
            let tok = token.clone();
            let permit_sem = Arc::clone(&sem);
            handles.push(tokio::spawn(async move {
                let Ok(_permit) = permit_sem.acquire().await else {
                    return;
                };
                if let Ok(snap) = cli.fetch_repo_snapshot(&tok, &repo_slug).await {
                    let _ = st
                        .run_core(move |core| core.save_github_repo_snapshot(&snap))
                        .await;
                }
            }));
        }
        for h in handles {
            let _ = h.await;
        }
    }

    for item in &result.matched {
        if let Ok(proj) = state
            .run_core({
                let pid = item.project_id.clone();
                move |core| core.resolve_project(&pid)
            })
            .await
        {
            state.emit_event(HubEvent::ProjectUpdated {
                project_id: proj.id,
                slug: proj.slug,
                status: proj.status,
            });
        }
    }

    Ok(Json(result))
}

pub async fn sync_project_github(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectProgressDetailDto>, ApiError> {
    let project = state
        .run_core({
            let pid = id.clone();
            move |core| core.resolve_project(&pid)
        })
        .await?;

    let repo_slug = project
        .github_repo
        .clone()
        .ok_or_else(|| ApiError::validation("Project is not linked to a GitHub repository"))?;

    let token = state
        .run_core(|core| core.get_github_token_internal())
        .await?
        .ok_or_else(|| ApiError::validation("GitHub PAT is not configured in Settings"))?;

    let snap = state
        .github_client
        .fetch_repo_snapshot(&token, &repo_slug)
        .await?;
    state
        .run_core(move |core| core.save_github_repo_snapshot(&snap))
        .await?;

    state.emit_event(HubEvent::ProjectUpdated {
        project_id: project.id.clone(),
        slug: project.slug.clone(),
        status: project.status,
    });

    let detail = state
        .run_core(move |core| core.get_project_progress(&id, true))
        .await?;
    Ok(Json(detail))
}

pub async fn get_pr_detail(
    State(state): State<AppState>,
    Path((owner, repo, number)): Path<(String, String, u64)>,
) -> Result<Json<GitHubPrDetailDto>, ApiError> {
    let slug = validate_github_repo_slug(&format!("{owner}/{repo}"))?;
    let token = state
        .run_core(|core| core.get_github_token_internal())
        .await?
        .ok_or_else(|| ApiError::validation("GitHub PAT is not configured in Settings"))?;
    let detail = state
        .github_client
        .fetch_pr_detail(&token, &slug, number)
        .await?;
    Ok(Json(detail))
}
