#[cfg(target_os = "windows")]
use std::collections::HashMap;
use std::collections::{BTreeMap, HashSet};
use std::process::Command;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use wp_core::dto::intelligence::{
    AdvisorContextBundleDto, AdvisorConversationDto, AdvisorMessageDto, AdvisorReportDto,
    AppendAdvisorMessageRequest, BuildAdvisorContextRequest, ConfigSnapshotDiffDto,
    ConfigSnapshotDto, CreateAdvisorConversationRequest, CreateAdvisorReportRequest,
    CreateConfigSnapshotRequest, ErrorTriageRequest, ErrorTriageResponseDto, FrictionReportDto,
    GitWorktreeItemDto, HabitExperienceCardDto, IdeaRadarResponseDto, InstructionAuditOverviewDto,
    PatchAdvisorReportRequest, PatchExperienceCardRequest, PortfolioBriefDto,
    ProjectAdvisorBriefDto, RefreshSkillReputationRequest, SanitizeTextRequest,
    SanitizeTextResponse, SecretScanResponseDto, SessionFeedbackTagDto, SessionResumeGroupDto,
    SessionSnippetHitDto, SimulateSkillTriggerRequest, SimulateSkillTriggerResponse,
    SkillAuditOverviewDto, SkillReputationDto, SkillUserReviewDto, SnippetSearchQuery,
    TaskRouteRecommendationDto, TaskRouteRequest, UpsertExperienceCardRequest,
    UpsertSessionFeedbackRequest, UpsertSkillReviewRequest, UpsertWorkModeRequest, WeeklyRetroDto,
    WorkModeProfileDto, WorkflowHabitsDto,
};
use wp_core::dto::projects::{ListProjectsQuery, OpenDirResponse, ProjectDto};
use wp_core::habits::ProjectHoverTagDto;
use wp_core::projects::normalize_path_key;

use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::state::AppState;
use crate::sys;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct WindowDaysQuery {
    pub days: Option<u32>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DevPortItemDto {
    pub port: u16,
    pub pid: u32,
    pub process_name: String,
    pub url: String,
    pub command_line: Option<String>,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
}

// ---------------------------------------------------------------------------
// Habits, Project Hover Tags, Experiences, Work Modes & Session Resume
// ---------------------------------------------------------------------------

pub async fn get_habits(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<WindowDaysQuery>,
) -> Result<Json<WorkflowHabitsDto>, ApiError> {
    let data = state
        .run_core(move |core| core.get_workflow_habits(q.days))
        .await?;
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
    Ok(Json(updated))
}

pub async fn delete_experience(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_experience_card(&id))
        .await?;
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
    Ok(Json(saved))
}

pub async fn activate_work_mode(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<WorkModeProfileDto>, ApiError> {
    let active = state
        .run_core(move |core| core.activate_work_mode(&id))
        .await?;
    Ok(Json(active))
}

pub async fn delete_work_mode(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .run_core(move |core| core.delete_work_mode(&id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn upsert_session_feedback(
    State(state): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<UpsertSessionFeedbackRequest>,
) -> Result<Json<SessionFeedbackTagDto>, ApiError> {
    let fb = state
        .run_core(move |core| core.upsert_session_feedback(&id, req))
        .await?;
    Ok(Json(fb))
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

pub async fn simulate_skill_trigger(
    State(state): State<AppState>,
    AppJson(req): AppJson<SimulateSkillTriggerRequest>,
) -> Result<Json<SimulateSkillTriggerResponse>, ApiError> {
    let resp = state
        .run_core(move |core| core.simulate_skill_trigger(req))
        .await?;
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

pub async fn secret_scan_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SecretScanResponseDto>, ApiError> {
    let resp = state
        .run_core(move |core| core.scan_project_secrets(&id))
        .await?;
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

pub async fn get_friction_report(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<LimitQuery>,
) -> Result<Json<FrictionReportDto>, ApiError> {
    let resp = state
        .run_core(move |core| core.distill_friction_patterns(q.limit))
        .await?;
    Ok(Json(resp))
}

pub async fn get_idea_radar(
    State(state): State<AppState>,
) -> Result<Json<IdeaRadarResponseDto>, ApiError> {
    let resp = state.run_core(|core| core.compute_idea_radar()).await?;
    Ok(Json(resp))
}

pub async fn search_snippets(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<SnippetSearchQuery>,
) -> Result<Json<Vec<SessionSnippetHitDto>>, ApiError> {
    let hits = state
        .run_core(move |core| core.search_session_snippets(q))
        .await?;
    Ok(Json(hits))
}

pub async fn triage_error(
    State(state): State<AppState>,
    AppJson(req): AppJson<ErrorTriageRequest>,
) -> Result<Json<ErrorTriageResponseDto>, ApiError> {
    let resp = state.run_core(move |core| core.triage_error(req)).await?;
    Ok(Json(resp))
}

pub async fn recommend_task_route(
    State(state): State<AppState>,
    AppJson(req): AppJson<TaskRouteRequest>,
) -> Result<Json<TaskRouteRecommendationDto>, ApiError> {
    let resp = state
        .run_core(move |core| core.recommend_task_route(req))
        .await?;
    Ok(Json(resp))
}

pub async fn get_weekly_retro(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<WindowDaysQuery>,
) -> Result<Json<WeeklyRetroDto>, ApiError> {
    let resp = state
        .run_core(move |core| core.generate_weekly_retro(q.days))
        .await?;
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

// ---------------------------------------------------------------------------
// On-Demand Local Dev Ports & Process Quick View (0 background overhead)
// ---------------------------------------------------------------------------

fn match_project_by_cmd_or_cwd<'a>(
    cmd_or_cwd: Option<&str>,
    projects: &'a [ProjectDto],
) -> Option<&'a ProjectDto> {
    let raw = cmd_or_cwd?.trim();
    if raw.is_empty() {
        return None;
    }
    let norm_bs = raw.replace('/', "\\").to_ascii_lowercase();
    let norm_fs = raw.replace('\\', "/").to_ascii_lowercase();
    let mut best: Option<(usize, &ProjectDto)> = None;
    for p in projects {
        let Some(ref lp) = p.local_path else { continue };
        let p_key = normalize_path_key(lp);
        if p_key.len() < 3 {
            continue;
        }
        let p_bs = p_key.replace('/', "\\").to_ascii_lowercase();
        let p_fs = p_key.replace('\\', "/").to_ascii_lowercase();
        if (norm_bs.contains(&p_bs) || norm_fs.contains(&p_fs) || raw.contains(lp))
            && best.is_none_or(|(len, _)| p_key.len() > len)
        {
            best = Some((p_key.len(), p));
        }
    }
    best.map(|(_, p)| p)
}

fn parse_port_from_addr(addr: &str) -> Option<u16> {
    let trimmed = addr.trim();
    let is_local = trimmed.starts_with("127.0.0.1:")
        || trimmed.starts_with("0.0.0.0:")
        || trimmed.starts_with("[::]:")
        || trimmed.starts_with("[::1]:")
        || trimmed.starts_with("*:");
    if !is_local {
        return None;
    }
    let port_str = trimmed.rsplit(':').next()?;
    port_str.parse::<u16>().ok().filter(|&p| p >= 1024)
}

fn is_priority_dev_port(port: u16) -> bool {
    matches!(
        port,
        1420 | 3000..=3010 | 4000 | 4173 | 4200 | 5000 | 5173..=5180 | 8000 | 8080 | 8787 | 8888 | 18420
    )
}

#[cfg(any(target_os = "windows", test))]
fn is_noisy_windows_system_process(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "system" | "idle" | "svchost.exe" | "lsass.exe" | "services.exe" | "wininit.exe"
    )
}

#[cfg(target_os = "windows")]
fn probe_listening_ports_sync(projects: &[ProjectDto]) -> Vec<DevPortItemDto> {
    let mut cmd = Command::new("netstat");
    sys::configure_background_command(&mut cmd);
    cmd.args(["-ano", "-p", "TCP"]);
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut port_pids: Vec<(u16, u32)> = Vec::new();
    let mut seen = HashSet::new();

    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 || !cols[0].eq_ignore_ascii_case("TCP") {
            continue;
        }
        if !cols[3].eq_ignore_ascii_case("LISTENING") {
            continue;
        }
        let Some(port) = parse_port_from_addr(cols[1]) else {
            continue;
        };
        let Ok(pid) = cols[4].parse::<u32>() else {
            continue;
        };
        if pid == 0 || !seen.insert((port, pid)) {
            continue;
        }
        port_pids.push((port, pid));
    }

    if port_pids.is_empty() {
        return Vec::new();
    }

    // Prioritize known dev ports and lower port numbers BEFORE truncating the PID batch,
    // so arbitrary high ephemeral/OS PIDs never crowd out Vite/Next/Cargo/Hub listeners.
    port_pids.sort_by(|a, b| {
        is_priority_dev_port(b.0)
            .cmp(&is_priority_dev_port(a.0))
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.1.cmp(&b.1))
    });

    let mut pid_list: Vec<u32> = Vec::new();
    let mut pid_seen = HashSet::new();
    for (_, pid) in &port_pids {
        if pid_seen.insert(*pid) {
            pid_list.push(*pid);
            if pid_list.len() >= 64 {
                break;
            }
        }
    }

    let ps_script = format!(
        "Get-CimInstance Win32_Process -Filter \"{}\" | Select-Object ProcessId,Name,CommandLine,ExecutablePath | ConvertTo-Json -Compress",
        pid_list
            .iter()
            .map(|p| format!("ProcessId={p}"))
            .collect::<Vec<_>>()
            .join(" OR ")
    );

    let mut proc_info: HashMap<u32, (String, Option<String>)> = HashMap::new();
    let mut ps_cmd = Command::new("powershell");
    sys::configure_background_command(&mut ps_cmd);
    ps_cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps_script]);
    if let Ok(ps_out) = ps_cmd.output() {
        let raw = String::from_utf8_lossy(&ps_out.stdout);
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
            let arr = match val {
                serde_json::Value::Array(items) => items,
                obj @ serde_json::Value::Object(_) => vec![obj],
                _ => Vec::new(),
            };
            for item in arr {
                let Some(pid) = item
                    .get("ProcessId")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32)
                else {
                    continue;
                };
                let name = item
                    .get("Name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("process")
                    .to_string();
                let cmdline = item
                    .get("CommandLine")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        item.get("ExecutablePath")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    })
                    .map(|s| s.chars().take(240).collect());
                proc_info.insert(pid, (name, cmdline));
            }
        }
    }

    let mut items: Vec<DevPortItemDto> = port_pids
        .into_iter()
        .filter_map(|(port, pid)| {
            let (process_name, command_line) = proc_info
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| ("unknown".to_string(), None));
            let matched = match_project_by_cmd_or_cwd(command_line.as_deref(), projects);
            if matched.is_none()
                && !is_priority_dev_port(port)
                && is_noisy_windows_system_process(&process_name)
            {
                return None;
            }
            Some(DevPortItemDto {
                port,
                pid,
                process_name,
                url: format!("http://127.0.0.1:{port}"),
                command_line,
                project_id: matched.map(|p| p.id.clone()),
                project_name: matched.map(|p| p.name.clone()),
            })
        })
        .collect();

    items.sort_by(|a, b| {
        b.project_id
            .is_some()
            .cmp(&a.project_id.is_some())
            .then_with(|| is_priority_dev_port(b.port).cmp(&is_priority_dev_port(a.port)))
            .then_with(|| a.port.cmp(&b.port))
    });
    items.truncate(30);
    items
}

#[cfg(not(target_os = "windows"))]
fn probe_listening_ports_sync(projects: &[ProjectDto]) -> Vec<DevPortItemDto> {
    let mut cmd = Command::new("lsof");
    cmd.args(["-nP", "-iTCP", "-sTCP:LISTEN"]);
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 9 {
            continue;
        }
        let proc_name = cols[0].to_string();
        let Ok(pid) = cols[1].parse::<u32>() else {
            continue;
        };
        let addr = cols[8];
        let Some(port) = parse_port_from_addr(addr) else {
            continue;
        };
        if !seen.insert((port, pid)) {
            continue;
        }
        let cwd = std::fs::read_link(format!("/proc/{pid}/cwd"))
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        let matched = match_project_by_cmd_or_cwd(cwd.as_deref(), projects);
        items.push(DevPortItemDto {
            port,
            pid,
            process_name: proc_name,
            url: format!("http://127.0.0.1:{port}"),
            command_line: cwd,
            project_id: matched.map(|p| p.id.clone()),
            project_name: matched.map(|p| p.name.clone()),
        });
    }
    items.sort_by(|a, b| {
        b.project_id
            .is_some()
            .cmp(&a.project_id.is_some())
            .then_with(|| is_priority_dev_port(b.port).cmp(&is_priority_dev_port(a.port)))
            .then_with(|| a.port.cmp(&b.port))
    });
    items.truncate(30);
    items
}

pub async fn get_dev_ports(
    State(state): State<AppState>,
) -> Result<Json<Vec<DevPortItemDto>>, ApiError> {
    let projects = state
        .run_core(|core| core.list_projects(ListProjectsQuery::default()))
        .await?;
    let items = tokio::task::spawn_blocking(move || probe_listening_ports_sync(&projects))
        .await
        .map_err(|err| ApiError::internal(format!("blocking task failed: {err}")))?;
    Ok(Json(items))
}

#[cfg(test)]
mod tests {
    use super::{
        is_noisy_windows_system_process, is_priority_dev_port, match_project_by_cmd_or_cwd,
        parse_port_from_addr,
    };
    use wp_core::dto::common::ProjectStatus;
    use wp_core::dto::projects::ProjectDto;

    fn sample_project(id: &str, name: &str, local_path: Option<&str>) -> ProjectDto {
        ProjectDto {
            id: id.to_string(),
            slug: id.to_string(),
            name: name.to_string(),
            description: None,
            status: ProjectStatus::InProgress,
            next_action: None,
            local_path: local_path.map(|s| s.to_string()),
            quick_commands: Vec::new(),
            stalled: false,
            stale_days: 0,
            last_activity_at: "2026-01-01T00:00:00Z".to_string(),
            latest_handoff_summary: None,
            latest_client_source: None,
            github_repo: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            handoff_count: 0,
            session_count: 0,
            client_sources: Vec::new(),
            recent_activity_7d: Vec::new(),
            recent_activity_dates_7d: Vec::new(),
            recent_activity_14d: Vec::new(),
            recent_activity_dates_14d: Vec::new(),
        }
    }

    #[test]
    fn parse_port_from_addr_handles_ipv4_ipv6_and_privileged_ports() {
        assert_eq!(parse_port_from_addr("127.0.0.1:5173"), Some(5173));
        assert_eq!(parse_port_from_addr("0.0.0.0:18420"), Some(18420));
        assert_eq!(parse_port_from_addr("[::1]:3000"), Some(3000));
        assert_eq!(parse_port_from_addr("[::]:8080"), Some(8080));
        assert_eq!(parse_port_from_addr("*:4173"), Some(4173));
        assert_eq!(parse_port_from_addr("127.0.0.1:80"), None);
        assert_eq!(parse_port_from_addr("192.168.1.10:3000"), None);
    }

    #[test]
    fn priority_dev_port_and_noisy_daemon_classification() {
        assert!(is_priority_dev_port(5173));
        assert!(is_priority_dev_port(3000));
        assert!(is_priority_dev_port(18420));
        assert!(!is_priority_dev_port(49721));

        assert!(is_noisy_windows_system_process("svchost.exe"));
        assert!(is_noisy_windows_system_process("System"));
        assert!(!is_noisy_windows_system_process("node.exe"));
    }

    #[test]
    fn match_project_prefers_longest_matching_local_path() {
        let projects = vec![
            sample_project("parent", "Parent Repo", Some(r"D:\zuhui")),
            sample_project("child", "Work Platform", Some(r"D:\zuhui\work platform")),
        ];
        let matched = match_project_by_cmd_or_cwd(
            Some(r#"node "d:\zuhui\work platform\web\node_modules\.bin\vite""#),
            &projects,
        );
        assert_eq!(matched.map(|p| p.id.as_str()), Some("child"));
    }
}
