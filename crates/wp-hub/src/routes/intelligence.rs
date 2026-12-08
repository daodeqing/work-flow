use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use wp_core::dto::common::HubEvent;
use wp_core::dto::intelligence::{
    AdvisorContextBundleDto, AdvisorConversationDto, AdvisorMessageDto, AdvisorReportDto,
    AppendAdvisorMessageRequest, BatchUpdateSkillRoutingRequest, BatchUpdateSkillRoutingResponse,
    BuildAdvisorContextRequest, ConfigSnapshotDiffDto, ConfigSnapshotDto,
    CreateAdvisorConversationRequest, CreateAdvisorReportRequest, CreateConfigSnapshotRequest,
    ErrorTriageRequest, ErrorTriageResponseDto, GitWorktreeItemDto, GuardrailTemplateDto,
    HabitExperienceCardDto, InstructionAuditOverviewDto, McpInventoryResponse, McpProbeRequest,
    McpProbeResultDto, PatchAdvisorReportRequest, PatchExperienceCardRequest, PortfolioBriefDto,
    ProjectAdvisorBriefDto, RefreshSkillReputationRequest, ResolveEffectiveRulesRequest,
    ResolveEffectiveRulesResponse, SanitizeTextRequest, SanitizeTextResponse,
    SessionResumeGroupDto, SimulateSkillTriggerRequest, SimulateSkillTriggerResponse,
    SkillAuditOverviewDto, SkillReputationDto, SkillRoutingPolicyDto, SkillTriggerMatchDto,
    SkillUserReviewDto, UpdateSkillRoutingRequest, UpsertExperienceCardRequest,
    UpsertSkillReviewRequest, UpsertWorkModeRequest, WorkModeProfileDto, WorkflowHabitsDto,
};
use wp_core::dto::projects::OpenDirResponse;
use wp_core::habits::ProjectHoverTagDto;
use wp_core::projects::normalize_path_key;

use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::state::AppState;
use crate::sys;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct WindowDaysQuery {
    pub days: Option<u32>,
    pub refresh: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GuardrailClientQuery {
    pub client: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LimitQuery {
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct IncludeDismissedQuery {
    pub include_dismissed: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ReportsListQuery {
    pub kind: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OpenWorktreeRequest {
    pub path: String,
}

// ---------------------------------------------------------------------------
// Habits, Project Hover Tags, Experiences, Work Modes & Session Resume
// ---------------------------------------------------------------------------

pub async fn get_habits(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<WindowDaysQuery>,
) -> Result<Json<WorkflowHabitsDto>, ApiError> {
    if !q.refresh.unwrap_or(false) {
        if let Some(cached) = state.get_cached_habits(q.days) {
            return Ok(Json(cached));
        }
    }
    let data = state
        .run_core(move |core| core.get_workflow_habits(q.days))
        .await?;
    state.set_cached_habits(q.days, data.clone());
    Ok(Json(data))
}

pub async fn get_project_hover_tags(
    State(state): State<AppState>,
) -> Result<Json<BTreeMap<String, ProjectHoverTagDto>>, ApiError> {
    let data = state
        .run_core(|core| core.list_project_hover_tags())
        .await?;
    Ok(Json(data))
}

pub async fn list_experiences(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<IncludeDismissedQuery>,
) -> Result<Json<Vec<HabitExperienceCardDto>>, ApiError> {
    let include = q.include_dismissed.unwrap_or(false);
    let data = state
        .run_core(move |core| core.list_experience_cards(include))
        .await?;
    Ok(Json(data))
}

pub async fn create_experience(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpsertExperienceCardRequest>,
) -> Result<(StatusCode, Json<HabitExperienceCardDto>), ApiError> {
    let created = state
        .run_core(move |core| core.upsert_experience_card(req))
        .await?;
    state.invalidate_habits_cache();
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn patch_experience(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<PatchExperienceCardRequest>,
) -> Result<Json<HabitExperienceCardDto>, ApiError> {
    let updated = state
        .run_core(move |core| core.patch_experience_card(&id, req))
        .await?;
    state.invalidate_habits_cache();
    Ok(Json(updated))
}

pub async fn delete_experience(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_experience_card(&id))
        .await?;
    state.invalidate_habits_cache();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_work_modes(
    State(state): State<AppState>,
) -> Result<Json<Vec<WorkModeProfileDto>>, ApiError> {
    let items = state.run_core(|core| core.list_work_modes()).await?;
    Ok(Json(items))
}

pub async fn upsert_work_mode(
    State(state): State<AppState>,
    AppJson(req): AppJson<UpsertWorkModeRequest>,
) -> Result<Json<WorkModeProfileDto>, ApiError> {
    let saved = state
        .run_core(move |core| core.upsert_work_mode(req))
        .await?;
    state.invalidate_habits_cache();
    Ok(Json(saved))
}

pub async fn activate_work_mode(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<WorkModeProfileDto>, ApiError> {
    let active = state
        .run_core(move |core| core.activate_work_mode(&id))
        .await?;
    state.invalidate_habits_cache();
    Ok(Json(active))
}

pub async fn delete_work_mode(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_work_mode(&id))
        .await?;
    state.invalidate_habits_cache();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_session_resume_groups(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<LimitQuery>,
) -> Result<Json<Vec<SessionResumeGroupDto>>, ApiError> {
    let groups = state
        .run_core(move |core| core.list_session_resume_groups(q.limit))
        .await?;
    Ok(Json(groups))
}

// ---------------------------------------------------------------------------
// Skill Audit, Reputation Refresh & Trigger Dry-Run
// ---------------------------------------------------------------------------

pub async fn get_skills_audit(
    State(state): State<AppState>,
) -> Result<Json<SkillAuditOverviewDto>, ApiError> {
    let audit = state
        .run_core(|core| core.get_skill_audit_overview())
        .await?;
    Ok(Json(audit))
}

fn parse_repo_slug_candidate(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Some(rest) = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
    {
        let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() >= 2 {
            return Some(format!("{}/{}", parts[0], parts[1]));
        }
        return None;
    }
    let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() == 2
        && parts.iter().all(|p| {
            p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
    {
        return Some(format!("{}/{}", parts[0], parts[1]));
    }
    None
}

pub async fn refresh_skill_reputation(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    OptionalJson(req): OptionalJson<RefreshSkillReputationRequest>,
) -> Result<Json<SkillReputationDto>, ApiError> {
    let clean_slug = slug.trim().to_ascii_lowercase();
    let (resolved_repo, search_query, cached, gh_token) = state
        .run_core({
            let s_slug = clean_slug.clone();
            let repo_override = req.repo_override.clone();
            move |core| {
                let audit = core.get_skill_audit_overview()?;
                let skill = audit.skills.into_iter().find(|sk| sk.slug == s_slug);
                let repo_candidate = repo_override
                    .as_deref()
                    .and_then(parse_repo_slug_candidate)
                    .or_else(|| {
                        skill
                            .as_ref()
                            .and_then(|sk| sk.user_review.custom_repo_url.as_deref())
                            .and_then(parse_repo_slug_candidate)
                    })
                    .or_else(|| {
                        skill
                            .as_ref()
                            .and_then(|sk| sk.source_repo.as_deref())
                            .and_then(parse_repo_slug_candidate)
                    })
                    .or_else(|| {
                        skill
                            .as_ref()
                            .and_then(|sk| sk.source_url.as_deref())
                            .and_then(parse_repo_slug_candidate)
                    });
                let query = skill.map(|sk| sk.name).unwrap_or_else(|| s_slug.clone());
                let cached = core.get_skill_reputation_cache(&s_slug)?;
                let token = core.get_github_token_internal().ok().flatten();
                Ok((repo_candidate, query, cached, token))
            }
        })
        .await?;

    match state
        .github_client
        .fetch_skill_reputation(gh_token.as_deref(), resolved_repo.as_deref(), &search_query)
        .await
    {
        Ok(rep) => {
            let rep_to_save = rep.clone();
            let _ = state
                .run_core(move |core| core.save_skill_reputation_cache(&clean_slug, &rep_to_save))
                .await;
            Ok(Json(rep))
        }
        Err(err) => {
            if let Some(mut c) = cached {
                c.fetch_status = "cached_offline".to_string();
                c.fetch_error = Some(err.message);
                return Ok(Json(c));
            }
            Ok(Json(SkillReputationDto {
                source_repo: resolved_repo,
                github_stars: None,
                github_forks: None,
                github_watchers: None,
                github_open_issues: None,
                github_archived: false,
                github_license: None,
                github_pushed_at: None,
                github_description: None,
                github_topics: Vec::new(),
                community_issues: Vec::new(),
                similar_repos: Vec::new(),
                external_reviews: Vec::new(),
                fetch_status: "cached_offline".to_string(),
                fetch_error: Some(err.message),
                fetched_at: None,
            }))
        }
    }
}

pub async fn upsert_skill_review(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    AppJson(req): AppJson<UpsertSkillReviewRequest>,
) -> Result<Json<SkillUserReviewDto>, ApiError> {
    let review = state
        .run_core(move |core| core.upsert_skill_user_review(&slug, req))
        .await?;
    Ok(Json(review))
}

pub async fn update_skill_routing(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    AppJson(req): AppJson<UpdateSkillRoutingRequest>,
) -> Result<Json<SkillRoutingPolicyDto>, ApiError> {
    let policy = state
        .run_core(move |core| core.set_skill_routing_mode(&slug, req.mode))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: vec!["skill_routing".to_string()],
        drift_count: 0,
    });
    Ok(Json(policy))
}

pub async fn batch_update_skill_routing(
    State(state): State<AppState>,
    AppJson(req): AppJson<BatchUpdateSkillRoutingRequest>,
) -> Result<Json<BatchUpdateSkillRoutingResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.batch_set_skill_routing_mode(req))
        .await?;
    state.emit_event(HubEvent::SyncCompleted {
        synced_targets: vec!["skill_routing".to_string()],
        drift_count: 0,
    });
    Ok(Json(resp))
}

pub async fn simulate_skill_trigger(
    State(state): State<AppState>,
    AppJson(req): AppJson<SimulateSkillTriggerRequest>,
) -> Result<Json<SimulateSkillTriggerResponse>, ApiError> {
    let prompt_trimmed = req.prompt.trim().to_string();
    if prompt_trimmed.is_empty() {
        return Err(ApiError::validation("prompt cannot be empty"));
    }

    let (dec_cfg, candidates, sanitized_prompt) = state
        .run_core({
            let p = prompt_trimmed.clone();
            move |core| {
                let dec = core.effective_decisions_config()?;
                let cands = core.collect_routable_skills(true)?;
                let san = core.sanitize_for_external_decision(&p)?;
                Ok((dec, cands, san))
            }
        })
        .await?;

    let (dec_url, dec_model, dec_key_opt) = dec_cfg;
    let mut fallback_error: Option<String> = None;
    if let Some(ref api_key) = dec_key_opt {
        let candidate_tuples: Vec<(String, String, String)> = candidates
            .iter()
            .map(|c| (c.slug.clone(), c.name.clone(), c.description.clone()))
            .collect();
        let (ranked_res, rec_opt) = state
            .decisions_client
            .rank_skills_tracked(
                &dec_url,
                &dec_model,
                api_key,
                &sanitized_prompt,
                &candidate_tuples,
            )
            .await;
        if let Some(rec) = rec_opt {
            crate::decisions_client::record_usage(&state, rec).await;
        }
        match ranked_res {
            Ok(ranked) => {
                let cand_map: std::collections::HashMap<String, _> = candidates
                    .into_iter()
                    .map(|c| (c.slug.clone(), c))
                    .collect();
                let mut matches = Vec::new();
                for (slug, prob, _conf) in ranked.into_iter().take(8) {
                    if prob < 0.25 {
                        continue;
                    }
                    let Some(c) = cand_map.get(&slug) else {
                        continue;
                    };
                    let confidence = if prob >= 0.65 {
                        "high"
                    } else if prob >= 0.35 {
                        "medium"
                    } else {
                        "low"
                    };
                    let installed_on_client = req
                        .client
                        .map(|cl| c.installed_clients.contains(&cl))
                        .unwrap_or(true);
                    matches.push(SkillTriggerMatchDto {
                        slug: c.slug.clone(),
                        name: c.name.clone(),
                        score: (prob * 100.0).round() / 100.0,
                        confidence: confidence.to_string(),
                        matched_terms: vec!["semantic".to_string()],
                        installed_on_client,
                    });
                }
                let ambiguity_warning = if matches.len() >= 2
                    && matches[0].score >= 0.35
                    && (matches[0].score - matches[1].score).abs() <= 0.10
                {
                    Some(format!(
                        "Close semantic scores between '{}' and '{}'; consider tightening trigger descriptions.",
                        matches[0].slug, matches[1].slug
                    ))
                } else {
                    None
                };
                return Ok(Json(SimulateSkillTriggerResponse {
                    prompt: prompt_trimmed,
                    matches,
                    ambiguity_warning,
                    engine: Some("gemini-decisions".to_string()),
                    fallback_error: None,
                }));
            }
            Err(err) => {
                fallback_error = Some(err);
            }
        }
    }

    let mut resp = state
        .run_core(move |core| core.simulate_skill_trigger(req))
        .await?;
    resp.fallback_error = fallback_error;
    Ok(Json(resp))
}

// ---------------------------------------------------------------------------
// Instructions Audit (Read-Only) & Config Snapshots
// ---------------------------------------------------------------------------

pub async fn get_instructions_audit(
    State(state): State<AppState>,
) -> Result<Json<InstructionAuditOverviewDto>, ApiError> {
    let resp = state.run_core(|core| core.audit_instructions()).await?;
    Ok(Json(resp))
}

pub async fn get_guardrail_template(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<GuardrailClientQuery>,
) -> Result<Json<GuardrailTemplateDto>, ApiError> {
    let client = q.client.unwrap_or_else(|| "codex".to_string());
    let tpl = state
        .run_core(move |core| core.get_guardrail_template(&client))
        .await?;
    Ok(Json(tpl))
}

pub async fn list_snapshots(
    State(state): State<AppState>,
) -> Result<Json<Vec<ConfigSnapshotDto>>, ApiError> {
    let items = state.run_core(|core| core.list_config_snapshots()).await?;
    Ok(Json(items))
}

pub async fn create_snapshot(
    State(state): State<AppState>,
    AppJson(req): AppJson<CreateConfigSnapshotRequest>,
) -> Result<(StatusCode, Json<ConfigSnapshotDto>), ApiError> {
    let created = state
        .run_core(move |core| core.create_config_snapshot(req))
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn diff_snapshot(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ConfigSnapshotDiffDto>, ApiError> {
    let diff = state
        .run_core(move |core| core.diff_config_snapshot(&id))
        .await?;
    Ok(Json(diff))
}

// ---------------------------------------------------------------------------
// Portfolio, Project Advisor, Worktrees, Friction, Retro & Utilities
// ---------------------------------------------------------------------------

pub async fn get_portfolio(
    State(state): State<AppState>,
) -> Result<Json<PortfolioBriefDto>, ApiError> {
    let resp = state.run_core(|core| core.get_portfolio_brief()).await?;
    Ok(Json(resp))
}

pub async fn get_project_brief(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectAdvisorBriefDto>, ApiError> {
    let resp = state
        .run_core(move |core| core.get_project_advisor_brief(&id))
        .await?;
    Ok(Json(resp))
}

pub async fn get_project_worktrees(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<GitWorktreeItemDto>>, ApiError> {
    let items = state
        .run_core(move |core| core.list_project_worktrees(&id))
        .await?;
    Ok(Json(items))
}

pub async fn open_project_worktree(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<OpenWorktreeRequest>,
) -> Result<Json<OpenDirResponse>, ApiError> {
    let target_key = normalize_path_key(&req.path);
    if target_key.is_empty() {
        return Err(ApiError::validation("worktree path cannot be empty"));
    }
    let worktrees = state
        .run_core(move |core| core.list_project_worktrees(&id))
        .await?;
    let matched = worktrees
        .into_iter()
        .find(|w| normalize_path_key(&w.path) == target_key)
        .ok_or_else(|| ApiError::not_found("worktree path does not belong to this project"))?;
    let no_gui_open = state.no_gui_open;
    let resp = tokio::task::spawn_blocking(move || sys::open_local_dir(&matched.path, no_gui_open))
        .await
        .map_err(|err| ApiError::internal(format!("blocking task failed: {err}")))??;
    Ok(Json(resp))
}

pub async fn sanitize_text(
    State(state): State<AppState>,
    AppJson(req): AppJson<SanitizeTextRequest>,
) -> Result<Json<SanitizeTextResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.sanitize_text(&req.text))
        .await?;
    Ok(Json(resp))
}

pub async fn triage_error(
    State(state): State<AppState>,
    AppJson(req): AppJson<ErrorTriageRequest>,
) -> Result<Json<ErrorTriageResponseDto>, ApiError> {
    let resp = state.run_core(move |core| core.triage_error(req)).await?;
    Ok(Json(resp))
}

// ---------------------------------------------------------------------------
// Advisor Context, Reports & Conversations
// ---------------------------------------------------------------------------

pub async fn build_advisor_context(
    State(state): State<AppState>,
    AppJson(req): AppJson<BuildAdvisorContextRequest>,
) -> Result<Json<AdvisorContextBundleDto>, ApiError> {
    let bundle = state
        .run_core(move |core| core.build_advisor_context_bundle(req))
        .await?;
    Ok(Json(bundle))
}

pub async fn list_advisor_reports(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<ReportsListQuery>,
) -> Result<Json<Vec<AdvisorReportDto>>, ApiError> {
    let reports = state
        .run_core(move |core| core.list_advisor_reports(q.kind.as_deref(), q.limit))
        .await?;
    Ok(Json(reports))
}

pub async fn create_advisor_report(
    State(state): State<AppState>,
    AppJson(req): AppJson<CreateAdvisorReportRequest>,
) -> Result<(StatusCode, Json<AdvisorReportDto>), ApiError> {
    let report = state
        .run_core(move |core| core.create_advisor_report(req))
        .await?;
    Ok((StatusCode::CREATED, Json(report)))
}

pub async fn patch_advisor_report(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<PatchAdvisorReportRequest>,
) -> Result<Json<AdvisorReportDto>, ApiError> {
    let report = state
        .run_core(move |core| core.patch_advisor_report(&id, req))
        .await?;
    Ok(Json(report))
}

pub async fn delete_advisor_report(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_advisor_report(&id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_advisor_conversations(
    State(state): State<AppState>,
) -> Result<Json<Vec<AdvisorConversationDto>>, ApiError> {
    let convs = state
        .run_core(|core| core.list_advisor_conversations())
        .await?;
    Ok(Json(convs))
}

pub async fn create_advisor_conversation(
    State(state): State<AppState>,
    AppJson(req): AppJson<CreateAdvisorConversationRequest>,
) -> Result<(StatusCode, Json<AdvisorConversationDto>), ApiError> {
    let conv = state
        .run_core(move |core| core.create_advisor_conversation(req))
        .await?;
    Ok((StatusCode::CREATED, Json(conv)))
}

pub async fn delete_advisor_conversation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_advisor_conversation(&id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_advisor_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<AdvisorMessageDto>>, ApiError> {
    let msgs = state
        .run_core(move |core| core.list_advisor_messages(&id))
        .await?;
    Ok(Json(msgs))
}

pub async fn append_advisor_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<AppendAdvisorMessageRequest>,
) -> Result<(StatusCode, Json<AdvisorMessageDto>), ApiError> {
    let msg = state
        .run_core(move |core| core.append_advisor_message(&id, req))
        .await?;
    Ok((StatusCode::CREATED, Json(msg)))
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct McpInventoryQuery {
    pub project_id: Option<String>,
}

pub async fn resolve_effective_rules(
    State(state): State<AppState>,
    AppJson(req): AppJson<ResolveEffectiveRulesRequest>,
) -> Result<Json<ResolveEffectiveRulesResponse>, ApiError> {
    let res = state
        .run_core(move |core| core.resolve_effective_rules(req))
        .await?;
    Ok(Json(res))
}

pub async fn list_mcp_inventory(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<McpInventoryQuery>,
) -> Result<Json<McpInventoryResponse>, ApiError> {
    let res = state
        .run_core(move |core| core.list_mcp_inventory(q.project_id.as_deref()))
        .await?;
    Ok(Json(res))
}

pub async fn probe_mcp_server(
    State(state): State<AppState>,
    AppJson(req): AppJson<McpProbeRequest>,
) -> Result<Json<McpProbeResultDto>, ApiError> {
    let server_id = req.server_id.clone();
    let project_id = req.project_id.clone();
    let target = state
        .run_core(move |core| core.resolve_mcp_probe_target(&server_id, project_id.as_deref()))
        .await?
        .ok_or_else(|| {
            ApiError::not_found(format!(
                "MCP server '{}' not found in inventory",
                req.server_id
            ))
        })?;
    let confirm = req.confirm_workspace_exec.unwrap_or(false);
    let res = crate::mcp_probe::execute_mcp_probe(&target, confirm).await;
    Ok(Json(res))
}
