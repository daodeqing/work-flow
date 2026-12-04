use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use chrono::{DateTime, Datelike, Duration, Local, Timelike, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::config::{resolve_usage_sources_with_system_defaults, ResolvedClientRoots};
use crate::dto::common::ClientSource;
use crate::dto::intelligence::{
    BurnSpikeSessionDto, ClientBootTaxDto, ClientHabitProfileDto, HabitExperienceCardDto,
    ModelRoiRowDto, PatchExperienceCardRequest, ProjectModelMatrixRowDto, ProjectModelUsageItemDto,
    SessionFeedbackTagDto, SessionResumeGroupDto, SessionResumeItemDto,
    UpsertExperienceCardRequest, UpsertSessionFeedbackRequest, UpsertWorkModeRequest,
    WeekdayHourCellDto, WorkModeProfileDto, WorkflowHabitsDto, WorkflowHealthPillarDto,
    WorkflowHealthScoreDto,
};
use crate::dto::projects::{ListProjectsQuery, ProjectDto};
use crate::dto::workbench::{SkillWorkbenchListQuery, SkillWorkbenchListResponse};
use crate::error::{WpError, WpResult};
use crate::instructions::get_instructions_overview;
use crate::projects::{list_projects_raw, normalize_path_key, path_starts_with_boundary};
use crate::skill_workbench::list_workbench_skills;
use crate::usage::collect_model_roi_metrics;

const ANTIGRAVITY_CAP_BYTES: usize = crate::sync::managed_block::ANTIGRAVITY_MAX_RULE_BYTES;

#[derive(Debug, Clone)]
pub(crate) struct SessionIntelRow {
    pub id: String,
    pub client: ClientSource,
    pub external_session_id: String,
    pub title: String,
    pub workspace_path: Option<String>,
    pub message_count: u32,
    pub session_updated_at: Option<String>,
    pub primary_model: Option<String>,
    pub models_map: BTreeMap<String, u64>,
    pub skills_used: Vec<String>,
    pub git_branch: Option<String>,
    pub active_hour: Option<u8>,
    pub token_estimate: u64,
}

pub(crate) fn load_session_intel_rows(conn: &Connection) -> WpResult<Vec<SessionIntelRow>> {
    load_session_intel_rows_limited(conn, None)
}

fn map_session_intel_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SessionIntelRow> {
    let client_str: String = r.get(1)?;
    let client = ClientSource::from_db_str(&client_str).unwrap_or(ClientSource::Manual);
    let models_json: String = r.get(8)?;
    let skills_json: String = r.get(9)?;
    let active_hour_i: Option<i64> = r.get(11)?;
    let msg_cnt: i64 = r.get(5)?;
    let tok_est: i64 = r.get(12)?;
    Ok(SessionIntelRow {
        id: r.get(0)?,
        client,
        external_session_id: r.get(2)?,
        title: r.get(3)?,
        workspace_path: r.get(4)?,
        message_count: msg_cnt.max(0) as u32,
        session_updated_at: r.get(6)?,
        primary_model: r.get(7)?,
        models_map: serde_json::from_str(&models_json).unwrap_or_default(),
        skills_used: serde_json::from_str(&skills_json).unwrap_or_default(),
        git_branch: r.get(10)?,
        active_hour: active_hour_i
            .and_then(|h| u8::try_from(h).ok())
            .filter(|&h| h < 24),
        token_estimate: tok_est.max(0) as u64,
    })
}

pub(crate) fn load_session_intel_rows_limited(
    conn: &Connection,
    limit: Option<usize>,
) -> WpResult<Vec<SessionIntelRow>> {
    let sql = if limit.is_some() {
        "SELECT id, client, external_session_id, title, workspace_path, message_count,
                session_updated_at, primary_model, models_json, skills_used_json,
                git_branch, active_hour, token_estimate
         FROM sessions
         ORDER BY COALESCE(session_updated_at, indexed_at) DESC
         LIMIT ?1"
    } else {
        "SELECT id, client, external_session_id, title, workspace_path, message_count,
                session_updated_at, primary_model, models_json, skills_used_json,
                git_branch, active_hour, token_estimate
         FROM sessions
         ORDER BY COALESCE(session_updated_at, indexed_at) DESC"
    };
    let mut stmt = conn.prepare(sql)?;
    if let Some(lim) = limit {
        let rows = stmt.query_map([lim as i64], map_session_intel_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    } else {
        let rows = stmt.query_map([], map_session_intel_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

pub(crate) fn load_session_intel_rows_since(
    conn: &Connection,
    min_updated_at_rfc3339: &str,
) -> WpResult<Vec<SessionIntelRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, client, external_session_id, title, workspace_path, message_count,
                session_updated_at, primary_model, models_json, skills_used_json,
                git_branch, active_hour, token_estimate
         FROM sessions
         WHERE session_updated_at IS NULL
            OR length(session_updated_at) < 10
            OR session_updated_at >= ?1
         ORDER BY COALESCE(session_updated_at, indexed_at) DESC",
    )?;
    let rows = stmt.query_map([min_updated_at_rfc3339], map_session_intel_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Pre-normalizes project paths once and memoizes workspace-to-project lookups so
/// scanning thousands of sessions never triggers O(N*M) `canonicalize` syscalls.
pub(crate) struct ProjectPathMatcher<'a> {
    projects: &'a [ProjectDto],
    exact: HashMap<String, usize>,
    prefixes: Vec<(String, usize)>,
    ws_cache: HashMap<String, Option<usize>>,
}

impl<'a> ProjectPathMatcher<'a> {
    pub(crate) fn new(projects: &'a [ProjectDto]) -> Self {
        let mut exact = HashMap::with_capacity(projects.len());
        let mut prefixes = Vec::with_capacity(projects.len());
        for (idx, proj) in projects.iter().enumerate() {
            let Some(ref lp) = proj.local_path else {
                continue;
            };
            let p_key = normalize_path_key(lp);
            if p_key.is_empty() {
                continue;
            }
            exact.entry(p_key.clone()).or_insert(idx);
            prefixes.push((p_key, idx));
        }
        prefixes.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
        Self {
            projects,
            exact,
            prefixes,
            ws_cache: HashMap::new(),
        }
    }

    pub(crate) fn match_workspace(
        &mut self,
        workspace_path: Option<&str>,
    ) -> Option<&'a ProjectDto> {
        let raw_ws = workspace_path?.trim();
        if raw_ws.is_empty() {
            return None;
        }
        let idx = if let Some(&cached) = self.ws_cache.get(raw_ws) {
            cached
        } else {
            let ws_key = normalize_path_key(raw_ws);
            let found = if ws_key.is_empty() {
                None
            } else {
                self.exact.get(&ws_key).copied().or_else(|| {
                    self.prefixes
                        .iter()
                        .find(|(p_key, _)| path_starts_with_boundary(&ws_key, p_key))
                        .map(|(_, idx)| *idx)
                })
            };
            self.ws_cache.insert(raw_ws.to_string(), found);
            found
        };
        idx.map(|i| &self.projects[i])
    }
}

#[allow(dead_code)]
pub(crate) fn match_workspace_to_project<'a>(
    workspace_path: Option<&str>,
    projects: &'a [ProjectDto],
) -> Option<&'a ProjectDto> {
    let raw_ws = workspace_path?.trim();
    if raw_ws.is_empty() {
        return None;
    }
    let ws_key = normalize_path_key(raw_ws);
    if ws_key.is_empty() {
        return None;
    }
    let mut best: Option<(usize, &ProjectDto)> = None;
    for proj in projects {
        let Some(ref lp) = proj.local_path else {
            continue;
        };
        let p_key = normalize_path_key(lp);
        if p_key.is_empty() {
            continue;
        }
        if ws_key == p_key || path_starts_with_boundary(&ws_key, &p_key) {
            let len = p_key.len();
            if best.is_none_or(|(b_len, _)| len > b_len) {
                best = Some((len, proj));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn parse_rfc3339_utc(raw: Option<&str>) -> Option<DateTime<Utc>> {
    raw.and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

fn round_1(val: f64) -> f64 {
    (val * 10.0).round() / 10.0
}

pub fn compute_workflow_habits(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_days: u32,
    window_days: u32,
) -> WpResult<WorkflowHabitsDto> {
    compute_workflow_habits_inner(
        conn,
        data_root,
        roots,
        stale_days,
        window_days,
        true,
        None,
        None,
        None,
    )
}

pub(crate) fn compute_workflow_habits_readonly(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_days: u32,
    window_days: u32,
) -> WpResult<WorkflowHabitsDto> {
    compute_workflow_habits_inner(
        conn,
        data_root,
        roots,
        stale_days,
        window_days,
        false,
        None,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_workflow_habits_readonly_with_cache(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_days: u32,
    window_days: u32,
    preloaded_projects: &[ProjectDto],
    preloaded_sessions: &[SessionIntelRow],
    preloaded_skills: Option<&SkillWorkbenchListResponse>,
) -> WpResult<WorkflowHabitsDto> {
    compute_workflow_habits_inner(
        conn,
        data_root,
        roots,
        stale_days,
        window_days,
        false,
        Some(preloaded_projects),
        Some(preloaded_sessions),
        preloaded_skills,
    )
}

#[allow(clippy::too_many_arguments)]
fn compute_workflow_habits_inner(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_days: u32,
    window_days: u32,
    seed_experiences: bool,
    preloaded_projects: Option<&[ProjectDto]>,
    preloaded_sessions: Option<&[SessionIntelRow]>,
    preloaded_skills: Option<&SkillWorkbenchListResponse>,
) -> WpResult<WorkflowHabitsDto> {
    let clamped_days = window_days.clamp(1, 365);
    let now = Utc::now();
    let cutoff = now - Duration::days(clamped_days as i64);
    let prev_cutoff = cutoff - Duration::days(clamped_days as i64);

    let owned_projects;
    let projects: &[ProjectDto] = match preloaded_projects {
        Some(p) => p,
        None => {
            owned_projects = list_projects_raw(conn, stale_days, ListProjectsQuery::default())?;
            &owned_projects
        }
    };
    let mut proj_matcher = ProjectPathMatcher::new(projects);
    let sql_cutoff = (prev_cutoff - Duration::days(2)).to_rfc3339();
    let owned_sessions;
    let mut all_time_by_client: HashMap<ClientSource, u32> = HashMap::new();
    let scoped_sessions: &[SessionIntelRow] = match preloaded_sessions {
        Some(s) => s,
        None => {
            let mut stmt = conn.prepare("SELECT client, COUNT(*) FROM sessions GROUP BY client")?;
            let rows = stmt.query_map([], |r| {
                let client_str: String = r.get(0)?;
                let cnt: i64 = r.get(1)?;
                Ok((client_str, cnt))
            })?;
            for row in rows {
                let (client_str, cnt) = row?;
                let client = ClientSource::from_db_str(&client_str).unwrap_or(ClientSource::Manual);
                *all_time_by_client.entry(client).or_insert(0) += cnt.max(0) as u32;
            }
            owned_sessions = load_session_intel_rows_since(conn, &sql_cutoff)?;
            &owned_sessions
        }
    };
    let feedback_map = list_session_feedback_map(conn)?;

    let mut window_sessions: Vec<&SessionIntelRow> = Vec::new();
    let mut prev_sessions_by_client: HashMap<ClientSource, u32> = HashMap::new();
    let count_all_time_in_loop = preloaded_sessions.is_some();

    for s in scoped_sessions {
        if count_all_time_in_loop {
            *all_time_by_client.entry(s.client).or_insert(0) += 1;
        }
        let dt = parse_rfc3339_utc(s.session_updated_at.as_deref());
        if let Some(t) = dt {
            if t >= cutoff {
                window_sessions.push(s);
            } else if t >= prev_cutoff {
                *prev_sessions_by_client.entry(s.client).or_insert(0) += 1;
            }
        } else {
            window_sessions.push(s);
        }
    }

    let total_window = window_sessions.len() as u32;
    let mut client_counts: HashMap<ClientSource, u32> = HashMap::new();
    let mut client_msgs: HashMap<ClientSource, u64> = HashMap::new();
    let mut client_projects: HashMap<ClientSource, HashMap<String, u32>> = HashMap::new();
    let mut client_models: HashMap<ClientSource, HashMap<String, u64>> = HashMap::new();
    let mut global_models: HashMap<String, u64> = HashMap::new();
    let mut model_sessions: HashMap<String, u32> = HashMap::new();
    let mut model_feedback: HashMap<String, (u32, u32, u32)> = HashMap::new();
    let mut hour_counts = [0u32; 24];
    let mut late_night_count = 0u32;
    let mut heatmap_acc: HashMap<(u8, u8), (u32, u32)> = HashMap::new();
    let mut day_projects: HashMap<String, BTreeSet<String>> = HashMap::new();

    #[derive(Default)]
    struct ProjMatrixAcc {
        clients: HashMap<ClientSource, u32>,
        models: HashMap<String, (u32, u64, u64)>, // (sessions, turns, token_estimate)
        total_sessions: u32,
        token_estimate: u64,
    }
    let mut proj_matrix_acc: HashMap<String, ProjMatrixAcc> = HashMap::new();

    for &s in &window_sessions {
        *client_counts.entry(s.client).or_insert(0) += 1;
        *client_msgs.entry(s.client).or_insert(0) += u64::from(s.message_count);

        let matched_proj = proj_matcher.match_workspace(s.workspace_path.as_deref());
        if let Some(p) = matched_proj {
            *client_projects
                .entry(s.client)
                .or_default()
                .entry(p.name.clone())
                .or_insert(0) += 1;
        }

        let mut session_models: BTreeMap<String, u64> = s.models_map.clone();
        if session_models.is_empty() {
            if let Some(ref pm) = s.primary_model {
                session_models.insert(pm.clone(), u64::from(s.message_count.max(1)));
            }
        }
        let session_total_turns: u64 = session_models.values().sum::<u64>().max(1);

        for (model, turns) in &session_models {
            *client_models
                .entry(s.client)
                .or_default()
                .entry(model.clone())
                .or_insert(0) += *turns;
            *global_models.entry(model.clone()).or_insert(0) += *turns;
            *model_sessions.entry(model.clone()).or_insert(0) += 1;
        }

        if let Some(ref pm) = s.primary_model {
            if let Some(fb) = feedback_map.get(&s.id) {
                let entry = model_feedback.entry(pm.clone()).or_insert((0, 0, 0));
                match fb.outcome.as_str() {
                    "smooth" => entry.0 += 1,
                    "tweaked" => entry.1 += 1,
                    "off_track" => entry.2 += 1,
                    _ => {}
                }
            }
        }

        if let Some(p) = matched_proj {
            let acc = proj_matrix_acc.entry(p.id.clone()).or_default();
            *acc.clients.entry(s.client).or_insert(0) += 1;
            acc.total_sessions += 1;
            acc.token_estimate = acc.token_estimate.saturating_add(s.token_estimate);
            for (model, turns) in &session_models {
                let proportional_tokens =
                    (s.token_estimate.saturating_mul(*turns)) / session_total_turns;
                let m_entry = acc.models.entry(model.clone()).or_insert((0, 0, 0));
                m_entry.0 += 1;
                m_entry.1 = m_entry.1.saturating_add(*turns);
                m_entry.2 = m_entry.2.saturating_add(proportional_tokens);
            }
        }

        let dt_local =
            parse_rfc3339_utc(s.session_updated_at.as_deref()).map(|u| u.with_timezone(&Local));
        let hour = s
            .active_hour
            .or_else(|| dt_local.map(|l| l.hour() as u8))
            .unwrap_or(12)
            .min(23);
        let weekday = dt_local
            .map(|l| l.weekday().num_days_from_monday() as u8)
            .unwrap_or(0)
            .min(6);
        hour_counts[hour as usize] += 1;
        if !(5..23).contains(&hour) {
            late_night_count += 1;
        }
        let cell = heatmap_acc.entry((weekday, hour)).or_insert((0, 0));
        cell.0 += 1;
        cell.1 = cell.1.saturating_add(s.message_count);

        if let (Some(l), Some(p)) = (dt_local, matched_proj) {
            let day_key = l.format("%Y-%m-%d").to_string();
            day_projects
                .entry(day_key)
                .or_default()
                .insert(p.id.clone());
        }
    }

    let mut client_profiles: Vec<ClientHabitProfileDto> = Vec::new();
    for client in ClientSource::ALL {
        let sess_win = *client_counts.get(&client).unwrap_or(&0);
        let sess_all = *all_time_by_client.get(&client).unwrap_or(&0);
        if sess_win == 0 && sess_all == 0 {
            continue;
        }
        let share_pct = if total_window > 0 {
            round_1((sess_win as f64 / total_window as f64) * 100.0)
        } else {
            0.0
        };
        let prev = *prev_sessions_by_client.get(&client).unwrap_or(&0);
        let trend_delta_pct = if prev > 0 {
            round_1(((sess_win as f64 - prev as f64) / prev as f64) * 100.0)
        } else if sess_win > 0 {
            100.0
        } else {
            0.0
        };
        let total_m = *client_msgs.get(&client).unwrap_or(&0);
        let avg_messages_per_session = if sess_win > 0 {
            round_1(total_m as f64 / sess_win as f64)
        } else {
            0.0
        };
        let mut top_projs: Vec<(String, u32)> = client_projects
            .get(&client)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
            .unwrap_or_default();
        top_projs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let mut top_mods: Vec<(String, u64)> = client_models
            .get(&client)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
            .unwrap_or_default();
        top_mods.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        client_profiles.push(ClientHabitProfileDto {
            client,
            sessions_window: sess_win,
            sessions_all_time: sess_all,
            share_pct,
            trend_delta_pct,
            avg_messages_per_session,
            top_projects: top_projs.into_iter().take(3).map(|x| x.0).collect(),
            top_models: top_mods.into_iter().take(3).map(|x| x.0).collect(),
        });
    }
    client_profiles.sort_by(|a, b| {
        b.sessions_window
            .cmp(&a.sessions_window)
            .then_with(|| b.sessions_all_time.cmp(&a.sessions_all_time))
    });

    let dominant_client = client_profiles.first().map(|p| p.client);
    let dominant_model = global_models
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(k, _)| k.clone());

    let mut project_model_matrix: Vec<ProjectModelMatrixRowDto> = projects
        .iter()
        .filter_map(|p| {
            let acc = proj_matrix_acc.get(&p.id)?;
            if acc.total_sessions == 0 {
                return None;
            }
            let dom_client = acc
                .clients
                .iter()
                .max_by(|a, b| a.1.cmp(b.1))
                .map(|(c, _)| *c)
                .or(p.latest_client_source);

            let total_turns: u64 = acc.models.values().map(|v| v.1).sum::<u64>().max(1);
            let mut models: Vec<ProjectModelUsageItemDto> = acc
                .models
                .iter()
                .map(|(m, (sess, turns, tok))| ProjectModelUsageItemDto {
                    model: m.clone(),
                    sessions: *sess,
                    turns: *turns,
                    token_estimate: *tok,
                    share_pct: round_1((*turns as f64 / total_turns as f64) * 100.0),
                })
                .collect();
            models.sort_by(|a, b| {
                b.turns
                    .cmp(&a.turns)
                    .then_with(|| b.sessions.cmp(&a.sessions))
                    .then_with(|| a.model.cmp(&b.model))
            });
            let dom_model = models.first().map(|m| m.model.clone());
            Some(ProjectModelMatrixRowDto {
                project_id: p.id.clone(),
                project_slug: p.slug.clone(),
                project_name: p.name.clone(),
                status: p.status,
                dominant_client: dom_client,
                dominant_model: dom_model,
                total_sessions: acc.total_sessions,
                distinct_models: models.len() as u32,
                token_estimate: acc.token_estimate,
                models,
            })
        })
        .collect();
    project_model_matrix.sort_by_key(|a| std::cmp::Reverse(a.total_sessions));

    // Model ROI from usage sources + sessions/feedback
    let usage_sources = resolve_usage_sources_with_system_defaults(roots.use_system_defaults);
    let roi_aggs = collect_model_roi_metrics(&usage_sources, Some(clamped_days));
    let mut model_roi: Vec<ModelRoiRowDto> = roi_aggs
        .into_iter()
        .map(|agg| {
            let success_rate_pct = if agg.requests > 0 {
                let ok = agg.requests.saturating_sub(agg.failed);
                round_1((ok as f64 / agg.requests as f64) * 100.0)
            } else {
                100.0
            };
            let cache_hit_rate_pct = {
                let denom = agg.input_tokens.saturating_add(agg.cache_read_tokens);
                if denom > 0 {
                    round_1((agg.cache_read_tokens as f64 / denom as f64) * 100.0)
                } else {
                    0.0
                }
            };
            let (smooth, tweaked, off_track) =
                model_feedback.get(&agg.model).copied().unwrap_or((0, 0, 0));
            let sess_cnt = *model_sessions.get(&agg.model).unwrap_or(&0);
            ModelRoiRowDto {
                model: agg.model,
                provider: agg.provider,
                requests: agg.requests,
                sessions: sess_cnt,
                success_rate_pct,
                avg_latency_ms: agg.avg_latency_ms,
                avg_ttft_ms: agg.avg_ttft_ms,
                cache_hit_rate_pct,
                total_tokens: agg.total_tokens,
                estimated_cost_usd: agg.estimated_cost_usd,
                smooth_tags: smooth,
                tweaked_tags: tweaked,
                off_track_tags: off_track,
            }
        })
        .collect();

    // Ensure session-only models still show up in ROI if no ECPA usage events exist
    let seen_roi_models: BTreeSet<String> = model_roi.iter().map(|r| r.model.clone()).collect();
    for (model, turns) in &global_models {
        if seen_roi_models.contains(model) {
            continue;
        }
        let (smooth, tweaked, off_track) = model_feedback.get(model).copied().unwrap_or((0, 0, 0));
        model_roi.push(ModelRoiRowDto {
            model: model.clone(),
            provider: "session_log".to_string(),
            requests: *turns,
            sessions: *model_sessions.get(model).unwrap_or(&0),
            success_rate_pct: 100.0,
            avg_latency_ms: 0,
            avg_ttft_ms: 0,
            cache_hit_rate_pct: 0.0,
            total_tokens: 0,
            estimated_cost_usd: 0.0,
            smooth_tags: smooth,
            tweaked_tags: tweaked,
            off_track_tags: off_track,
        });
    }

    let mut hour_ranked: Vec<(u8, u32)> = hour_counts
        .iter()
        .enumerate()
        .filter(|(_, c)| **c > 0)
        .map(|(h, c)| (h as u8, *c))
        .collect();
    hour_ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let peak_hours: Vec<u8> = hour_ranked.into_iter().take(3).map(|x| x.0).collect();

    let late_night_share_pct = if total_window > 0 {
        round_1((late_night_count as f64 / total_window as f64) * 100.0)
    } else {
        0.0
    };
    let context_switch_avg_projects_per_day = if day_projects.is_empty() {
        0.0
    } else {
        let sum: usize = day_projects.values().map(BTreeSet::len).sum();
        round_1(sum as f64 / day_projects.len() as f64)
    };

    let mut rhythm_heatmap: Vec<WeekdayHourCellDto> = heatmap_acc
        .into_iter()
        .map(
            |((weekday, hour), (sessions, messages))| WeekdayHourCellDto {
                weekday,
                hour,
                sessions,
                messages,
            },
        )
        .collect();
    rhythm_heatmap.sort_by_key(|c| (c.weekday, c.hour));

    // Boot tax per client
    let ins_overview = get_instructions_overview(conn, data_root, roots)?;
    let owned_wb_skills;
    let wb_skills: &SkillWorkbenchListResponse = match preloaded_skills {
        Some(s) => s,
        None => {
            owned_wb_skills =
                list_workbench_skills(data_root, roots, SkillWorkbenchListQuery::default())?;
            &owned_wb_skills
        }
    };
    let mut boot_taxes = Vec::new();
    for ci in &ins_overview.clients {
        let ins_tokens = (ci.raw_content.len() as u64).div_ceil(4);
        let mut skill_desc_bytes = 0usize;
        let mut skill_count = 0u32;
        for sk in &wb_skills.skills {
            if sk.installed_clients.contains(&ci.client) {
                skill_count += 1;
                skill_desc_bytes += sk.name.len() + sk.description.len() + 24;
            }
        }
        let skill_tokens = (skill_desc_bytes as u64).div_ceil(4);
        let ag_pct = if ci.client == ClientSource::Antigravity {
            Some(
                ((ci.raw_content.len() as f64 / ANTIGRAVITY_CAP_BYTES as f64) * 100.0)
                    .round()
                    .clamp(0.0, 200.0) as u8,
            )
        } else {
            None
        };
        boot_taxes.push(ClientBootTaxDto {
            client: ci.client,
            instruction_tokens: ins_tokens,
            skill_description_tokens: skill_tokens,
            skill_count,
            total_boot_tokens: ins_tokens.saturating_add(skill_tokens),
            antigravity_cap_pct: ag_pct,
        });
    }

    // Burn spikes
    let mut burn_candidates: Vec<BurnSpikeSessionDto> = window_sessions
        .iter()
        .filter(|s| s.token_estimate >= 40_000 || s.message_count >= 45)
        .map(|s| {
            let p_name = proj_matcher
                .match_workspace(s.workspace_path.as_deref())
                .map(|p| p.name.clone());
            let flag = if s.message_count >= 55 && s.token_estimate < 80_000 {
                "loop_suspect".to_string()
            } else {
                "high_burn".to_string()
            };
            BurnSpikeSessionDto {
                session_id: s.id.clone(),
                client: s.client,
                title: s.title.clone(),
                project_name: p_name,
                primary_model: s.primary_model.clone(),
                message_count: s.message_count,
                token_estimate: s.token_estimate,
                updated_at: s.session_updated_at.clone(),
                flag,
            }
        })
        .collect();
    burn_candidates.sort_by(|a, b| {
        b.token_estimate
            .cmp(&a.token_estimate)
            .then_with(|| b.message_count.cmp(&a.message_count))
    });
    burn_candidates.truncate(8);

    // Health score pillars
    let in_prog = projects
        .iter()
        .filter(|p| p.status == crate::dto::common::ProjectStatus::InProgress)
        .count();
    let stalled_cnt = projects.iter().filter(|p| p.stalled).count();
    let focus_score = 100i32
        .saturating_sub((in_prog.saturating_sub(3) * 10) as i32)
        .saturating_sub((stalled_cnt * 12) as i32)
        .clamp(25, 100) as u8;

    let drift_skills = wb_skills
        .skills
        .iter()
        .filter(|s| !s.readonly && s.installed_clients.len() == 1)
        .count();
    let skill_score = 100i32
        .saturating_sub((drift_skills * 5) as i32)
        .clamp(40, 100) as u8;

    let empty_ins = ins_overview.clients.iter().filter(|c| !c.exists).count();
    let over_cap = ins_overview
        .clients
        .iter()
        .filter(|c| {
            c.client == ClientSource::Antigravity && c.raw_content.len() > ANTIGRAVITY_CAP_BYTES
        })
        .count();
    let instr_score = 100i32
        .saturating_sub((empty_ins * 15) as i32)
        .saturating_sub((over_cap * 25) as i32)
        .clamp(30, 100) as u8;

    let rhythm_score = 100i32
        .saturating_sub((late_night_share_pct * 0.6) as i32)
        .saturating_sub(((context_switch_avg_projects_per_day - 3.0).max(0.0) * 8.0) as i32)
        .clamp(35, 100) as u8;

    let overall = ((u16::from(focus_score)
        + u16::from(skill_score)
        + u16::from(instr_score)
        + u16::from(rhythm_score))
        / 4) as u8;

    let health_score = WorkflowHealthScoreDto {
        overall,
        pillars: vec![
            WorkflowHealthPillarDto {
                key: "focus_wip".to_string(),
                label: "WIP Focus".to_string(),
                score: focus_score,
                detail: format!("{in_prog} in progress, {stalled_cnt} stalled"),
            },
            WorkflowHealthPillarDto {
                key: "skill_hygiene".to_string(),
                label: "Skill Hygiene".to_string(),
                score: skill_score,
                detail: format!(
                    "{} total skills ({drift_skills} single-client)",
                    wb_skills.skills.len()
                ),
            },
            WorkflowHealthPillarDto {
                key: "instruction_parity".to_string(),
                label: "Instruction Parity".to_string(),
                score: instr_score,
                detail: format!(
                    "{} clients present",
                    ins_overview.clients.len().saturating_sub(empty_ins)
                ),
            },
            WorkflowHealthPillarDto {
                key: "rhythm_balance".to_string(),
                label: "Rhythm Balance".to_string(),
                score: rhythm_score,
                detail: format!("{late_night_share_pct:.1}% late night"),
            },
        ],
    };

    if seed_experiences {
        ensure_deterministic_experience_cards(
            conn,
            total_window,
            dominant_client,
            dominant_model.as_deref(),
            late_night_share_pct,
            stalled_cnt,
            &project_model_matrix,
        )?;
    }
    let experiences = list_experience_cards(conn, false)?;

    Ok(WorkflowHabitsDto {
        window_days: clamped_days,
        generated_at: now.to_rfc3339(),
        total_sessions_analyzed: total_window,
        dominant_client,
        dominant_model,
        peak_hours,
        late_night_share_pct,
        context_switch_avg_projects_per_day,
        health_score,
        client_profiles,
        project_model_matrix,
        model_roi,
        rhythm_heatmap,
        boot_taxes,
        burn_spikes: burn_candidates,
        experiences,
    })
}

fn ensure_deterministic_experience_cards(
    conn: &Connection,
    total_sessions: u32,
    dominant_client: Option<ClientSource>,
    dominant_model: Option<&str>,
    late_night_pct: f64,
    stalled_cnt: usize,
    matrix: &[ProjectModelMatrixRowDto],
) -> WpResult<()> {
    let existing_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM habit_experience_cards", [], |r| {
            r.get(0)
        })?;
    if existing_count > 0 || total_sessions == 0 {
        return Ok(());
    }
    let client_display = |c: ClientSource| match c {
        ClientSource::Antigravity => "Antigravity",
        ClientSource::Codex => "Codex",
        ClientSource::Claude => "Claude Code",
        ClientSource::T3 => "T3",
        ClientSource::Cindy => "Cindy",
        ClientSource::Manual => "手动记录",
    };
    type ExperienceSeed<'a> = (&'a str, String, String, Vec<String>, Option<String>);
    let now = Utc::now().to_rfc3339();
    let mut seeds: Vec<ExperienceSeed<'_>> = Vec::new();
    if let (Some(c), Some(m)) = (dominant_client, dominant_model) {
        let c_label = client_display(c);
        seeds.push((
            "routing",
            format!("主力组合：{c_label} + {m}"),
            format!("最近 {total_sessions} 次会话中，你在 {c_label} 上最高频使用的模型是 {m}。"),
            vec![format!("已统计 {total_sessions} 次会话")],
            None,
        ));
    }
    if late_night_pct >= 25.0 {
        seeds.push((
            "rhythm",
            "深夜编码占比较高".to_string(),
            format!("有 {late_night_pct:.1}% 的会话发生在 22:00–05:00，建议在休息前留一条简短交接记录。"),
            vec![format!("深夜占比：{late_night_pct:.1}%")],
            Some("夜间停手前，用 handoff_update 记下明天可直接执行的下一步验证命令。".to_string()),
        ));
    }
    if stalled_cnt > 0 {
        seeds.push((
            "wip",
            format!("{stalled_cnt} 个停滞项目待整理"),
            "开启新探索前，建议先收口或归档长期未推进的项目，避免上下文分散。".to_string(),
            vec![format!("停滞项目：{stalled_cnt} 个")],
            None,
        ));
    }
    if let Some(top_proj) = matrix.first() {
        if let Some(ref dm) = top_proj.dominant_model {
            seeds.push((
                "project_model",
                format!("{} 偏爱使用 {}", top_proj.project_name, dm),
                format!(
                    "项目「{}」最近 {} 次会话中，有 {} 次使用了 {dm}。",
                    top_proj.project_name,
                    top_proj.total_sessions,
                    top_proj.models.first().map(|x| x.sessions).unwrap_or(0)
                ),
                vec![format!("项目：{}", top_proj.project_slug)],
                None,
            ));
        }
    }

    for (cat, title, summary, ev, rule) in seeds {
        let id = Uuid::new_v4().to_string();
        let ev_json = serde_json::to_string(&ev).unwrap_or_else(|_| "[]".to_string());
        conn.execute(
            "INSERT INTO habit_experience_cards
             (id, category, title, summary, evidence_json, suggested_rule_text, source, pinned, dismissed, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'deterministic', 0, 0, ?7, ?7)",
            params![id, cat, title, summary, ev_json, rule, now],
        )?;
    }
    Ok(())
}

fn row_to_experience_card(row: &rusqlite::Row<'_>) -> rusqlite::Result<HabitExperienceCardDto> {
    let ev_json: String = row.get(4)?;
    let pinned_i: i64 = row.get(7)?;
    let dismissed_i: i64 = row.get(8)?;
    Ok(HabitExperienceCardDto {
        id: row.get(0)?,
        category: row.get(1)?,
        title: row.get(2)?,
        summary: row.get(3)?,
        evidence: serde_json::from_str(&ev_json).unwrap_or_default(),
        suggested_rule_text: row.get(5)?,
        source: row.get(6)?,
        pinned: pinned_i != 0,
        dismissed: dismissed_i != 0,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

pub fn list_experience_cards(
    conn: &Connection,
    include_dismissed: bool,
) -> WpResult<Vec<HabitExperienceCardDto>> {
    let sql = if include_dismissed {
        "SELECT id, category, title, summary, evidence_json, suggested_rule_text, source, pinned, dismissed, created_at, updated_at
         FROM habit_experience_cards
         ORDER BY pinned DESC, updated_at DESC"
    } else {
        "SELECT id, category, title, summary, evidence_json, suggested_rule_text, source, pinned, dismissed, created_at, updated_at
         FROM habit_experience_cards
         WHERE dismissed = 0
         ORDER BY pinned DESC, updated_at DESC"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], row_to_experience_card)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn upsert_experience_card(
    conn: &Connection,
    req: UpsertExperienceCardRequest,
) -> WpResult<HabitExperienceCardDto> {
    let title = req.title.trim();
    let summary = req.summary.trim();
    if title.is_empty() || summary.is_empty() {
        return Err(WpError::Validation(
            "experience card title and summary are required".to_string(),
        ));
    }
    let category = if req.category.trim().is_empty() {
        "custom"
    } else {
        req.category.trim()
    };
    let source = req
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("user");
    let pinned = i64::from(req.pinned.unwrap_or(false));
    let ev_json = serde_json::to_string(&req.evidence)?;
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO habit_experience_cards
         (id, category, title, summary, evidence_json, suggested_rule_text, source, pinned, dismissed, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?9)",
        params![
            id,
            category,
            title,
            summary,
            ev_json,
            req.suggested_rule_text.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            source,
            pinned,
            now
        ],
    )?;
    conn.query_row(
        "SELECT id, category, title, summary, evidence_json, suggested_rule_text, source, pinned, dismissed, created_at, updated_at
         FROM habit_experience_cards WHERE id = ?1",
        [&id],
        row_to_experience_card,
    )
    .map_err(Into::into)
}

pub fn patch_experience_card(
    conn: &Connection,
    id: &str,
    req: PatchExperienceCardRequest,
) -> WpResult<HabitExperienceCardDto> {
    let now = Utc::now().to_rfc3339();
    let updated = conn.execute(
        "UPDATE habit_experience_cards
         SET pinned = COALESCE(?1, pinned),
             dismissed = COALESCE(?2, dismissed),
             updated_at = ?3
         WHERE id = ?4",
        params![
            req.pinned.map(i64::from),
            req.dismissed.map(i64::from),
            now,
            id
        ],
    )?;
    if updated == 0 {
        return Err(WpError::NotFound(format!(
            "experience card '{id}' not found"
        )));
    }
    conn.query_row(
        "SELECT id, category, title, summary, evidence_json, suggested_rule_text, source, pinned, dismissed, created_at, updated_at
         FROM habit_experience_cards WHERE id = ?1",
        [id],
        row_to_experience_card,
    )
    .map_err(Into::into)
}

pub fn delete_experience_card(conn: &Connection, id: &str) -> WpResult<()> {
    let deleted = conn.execute("DELETE FROM habit_experience_cards WHERE id = ?1", [id])?;
    if deleted == 0 {
        return Err(WpError::NotFound(format!(
            "experience card '{id}' not found"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Work Modes
// ---------------------------------------------------------------------------

fn row_to_work_mode(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkModeProfileDto> {
    let slugs_json: String = row.get(3)?;
    let skills_json: String = row.get(6)?;
    let prompts_json: String = row.get(7)?;
    let active_i: i64 = row.get(8)?;
    Ok(WorkModeProfileDto {
        id: row.get(0)?,
        name: row.get(1)?,
        icon: row.get(2)?,
        project_slugs: serde_json::from_str(&slugs_json).unwrap_or_default(),
        preferred_backend_id: row.get(4)?,
        preferred_model_id: row.get(5)?,
        pinned_skills: serde_json::from_str(&skills_json).unwrap_or_default(),
        pinned_prompt_ids: serde_json::from_str(&prompts_json).unwrap_or_default(),
        is_active: active_i != 0,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

pub fn list_work_modes(conn: &Connection) -> WpResult<Vec<WorkModeProfileDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, icon, project_slugs_json, preferred_backend_id, preferred_model_id,
                pinned_skills_json, pinned_prompt_ids_json, is_active, created_at, updated_at
         FROM work_mode_profiles
         ORDER BY is_active DESC, updated_at DESC",
    )?;
    let rows = stmt.query_map([], row_to_work_mode)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn upsert_work_mode(
    conn: &Connection,
    req: UpsertWorkModeRequest,
) -> WpResult<WorkModeProfileDto> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(WpError::Validation(
            "work mode name is required".to_string(),
        ));
    }
    let id = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let icon = req
        .icon
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("code");
    let now = Utc::now().to_rfc3339();
    let slugs_json = serde_json::to_string(&req.project_slugs)?;
    let skills_json = serde_json::to_string(&req.pinned_skills)?;
    let prompts_json = serde_json::to_string(&req.pinned_prompt_ids)?;
    let is_active = req.is_active.unwrap_or(false);
    if is_active {
        conn.execute("UPDATE work_mode_profiles SET is_active = 0", [])?;
    }
    conn.execute(
        "INSERT INTO work_mode_profiles
         (id, name, icon, project_slugs_json, preferred_backend_id, preferred_model_id,
          pinned_skills_json, pinned_prompt_ids_json, is_active, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)
         ON CONFLICT(id) DO UPDATE SET
           name = excluded.name,
           icon = excluded.icon,
           project_slugs_json = excluded.project_slugs_json,
           preferred_backend_id = excluded.preferred_backend_id,
           preferred_model_id = excluded.preferred_model_id,
           pinned_skills_json = excluded.pinned_skills_json,
           pinned_prompt_ids_json = excluded.pinned_prompt_ids_json,
           is_active = CASE WHEN ?11 = 1 THEN 1 ELSE work_mode_profiles.is_active END,
           updated_at = excluded.updated_at",
        params![
            id,
            name,
            icon,
            slugs_json,
            req.preferred_backend_id,
            req.preferred_model_id,
            skills_json,
            prompts_json,
            i64::from(is_active),
            now,
            i64::from(is_active),
        ],
    )?;
    conn.query_row(
        "SELECT id, name, icon, project_slugs_json, preferred_backend_id, preferred_model_id,
                pinned_skills_json, pinned_prompt_ids_json, is_active, created_at, updated_at
         FROM work_mode_profiles WHERE id = ?1",
        [&id],
        row_to_work_mode,
    )
    .map_err(Into::into)
}

pub fn activate_work_mode(conn: &Connection, id: &str) -> WpResult<WorkModeProfileDto> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM work_mode_profiles WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(WpError::NotFound(format!("work mode '{id}' not found")));
    }
    let now = Utc::now().to_rfc3339();
    conn.execute("UPDATE work_mode_profiles SET is_active = 0", [])?;
    conn.execute(
        "UPDATE work_mode_profiles SET is_active = 1, updated_at = ?1 WHERE id = ?2",
        params![now, id],
    )?;
    conn.query_row(
        "SELECT id, name, icon, project_slugs_json, preferred_backend_id, preferred_model_id,
                pinned_skills_json, pinned_prompt_ids_json, is_active, created_at, updated_at
         FROM work_mode_profiles WHERE id = ?1",
        [id],
        row_to_work_mode,
    )
    .map_err(Into::into)
}

pub fn delete_work_mode(conn: &Connection, id: &str) -> WpResult<()> {
    let deleted = conn.execute("DELETE FROM work_mode_profiles WHERE id = ?1", [id])?;
    if deleted == 0 {
        return Err(WpError::NotFound(format!("work mode '{id}' not found")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Session Feedback & Resume Groups & Flow Map Hover Tags
// ---------------------------------------------------------------------------

pub(crate) fn list_session_feedback_map(
    conn: &Connection,
) -> WpResult<HashMap<String, SessionFeedbackTagDto>> {
    let mut stmt = conn.prepare(
        "SELECT session_id, outcome, task_category, note, updated_at FROM session_feedback_tags",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(SessionFeedbackTagDto {
            session_id: r.get(0)?,
            outcome: r.get(1)?,
            task_category: r.get(2)?,
            note: r.get(3)?,
            updated_at: r.get(4)?,
        })
    })?;
    let mut map = HashMap::new();
    for item in rows {
        let dto = item?;
        map.insert(dto.session_id.clone(), dto);
    }
    Ok(map)
}

pub fn upsert_session_feedback(
    conn: &Connection,
    session_id: &str,
    req: UpsertSessionFeedbackRequest,
) -> WpResult<SessionFeedbackTagDto> {
    let exists: Option<i64> = conn
        .query_row("SELECT 1 FROM sessions WHERE id = ?1", [session_id], |r| {
            r.get(0)
        })
        .optional()?;
    if exists.is_none() {
        return Err(WpError::NotFound(format!(
            "session '{session_id}' not found"
        )));
    }
    let outcome = match req.outcome.trim() {
        "smooth" | "tweaked" | "off_track" => req.outcome.trim().to_string(),
        other => {
            return Err(WpError::Validation(format!(
                "invalid session feedback outcome '{other}'"
            )))
        }
    };
    let task_category = req
        .task_category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("general")
        .to_string();
    let note = req.note.unwrap_or_default().trim().to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO session_feedback_tags (session_id, outcome, task_category, note, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(session_id) DO UPDATE SET
           outcome = excluded.outcome,
           task_category = excluded.task_category,
           note = excluded.note,
           updated_at = excluded.updated_at",
        params![session_id, outcome, task_category, note, now],
    )?;
    Ok(SessionFeedbackTagDto {
        session_id: session_id.to_string(),
        outcome,
        task_category,
        note,
        updated_at: now,
    })
}

pub fn build_native_resume_command(client: ClientSource, external_id: &str) -> Option<String> {
    let clean = external_id.trim();
    if clean.is_empty()
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return None;
    }
    match client {
        ClientSource::Codex => Some(format!("codex resume {clean}")),
        ClientSource::Claude => Some(format!("claude --resume {clean}")),
        _ => None,
    }
}

pub fn build_cd_resume_command(
    client: ClientSource,
    external_id: &str,
    workspace_path: Option<&str>,
) -> Option<String> {
    let native = build_native_resume_command(client, external_id)?;
    let dir = workspace_path.map(str::trim).filter(|s| !s.is_empty());
    match dir {
        Some(path) => {
            let escaped = path.replace('"', "\\\"");
            Some(format!("cd \"{escaped}\" && {native}"))
        }
        None => Some(native),
    }
}

pub fn list_session_resume_groups(
    conn: &Connection,
    stale_days: u32,
    limit: usize,
) -> WpResult<Vec<SessionResumeGroupDto>> {
    let clamped = limit.clamp(1, 200);
    let projects = list_projects_raw(conn, stale_days, ListProjectsQuery::default())?;
    let mut proj_matcher = ProjectPathMatcher::new(&projects);
    let feedback_map = list_session_feedback_map(conn)?;
    let sessions = load_session_intel_rows_limited(conn, Some(clamped))?;

    let mut groups: HashMap<(String, Option<String>), SessionResumeGroupDto> = HashMap::new();
    let mut order: Vec<(String, Option<String>)> = Vec::new();

    for s in sessions {
        let matched = proj_matcher.match_workspace(s.workspace_path.as_deref());
        let (project_key, project_name) = if let Some(p) = matched {
            (p.slug.clone(), p.name.clone())
        } else if let Some(ws) = s
            .workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|w| !w.is_empty())
        {
            let name = Path::new(ws)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .unwrap_or(ws)
                .to_string();
            (normalize_path_key(ws), name)
        } else {
            ("unassigned".to_string(), "Unassigned".to_string())
        };

        let key = (project_key.clone(), s.git_branch.clone());
        let cmd = build_native_resume_command(s.client, &s.external_session_id);
        let fb = feedback_map.get(&s.id).cloned();
        let item = SessionResumeItemDto {
            id: s.id,
            client: s.client,
            external_session_id: s.external_session_id,
            title: s.title,
            workspace_path: s.workspace_path,
            primary_model: s.primary_model,
            git_branch: s.git_branch.clone(),
            message_count: s.message_count,
            updated_at: s.session_updated_at,
            resume_command: cmd,
            feedback: fb,
        };
        if let Some(existing) = groups.get_mut(&key) {
            existing.sessions.push(item);
        } else {
            order.push(key.clone());
            groups.insert(
                key,
                SessionResumeGroupDto {
                    project_key,
                    project_name,
                    git_branch: s.git_branch,
                    sessions: vec![item],
                },
            );
        }
    }

    Ok(order
        .into_iter()
        .filter_map(|k| groups.remove(&k))
        .collect())
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ProjectHoverTagDto {
    pub project_id: String,
    pub dominant_model: Option<String>,
    pub top_skill: Option<String>,
}

pub fn list_project_hover_tags(
    conn: &Connection,
    stale_days: u32,
) -> WpResult<BTreeMap<String, ProjectHoverTagDto>> {
    let projects = list_projects_raw(conn, stale_days, ListProjectsQuery::default())?;
    let mut proj_matcher = ProjectPathMatcher::new(&projects);
    let sessions = load_session_intel_rows(conn)?;

    let mut models_by_proj: HashMap<String, HashMap<String, u64>> = HashMap::new();
    let mut skills_by_proj: HashMap<String, HashMap<String, u32>> = HashMap::new();

    for s in sessions {
        let Some(p) = proj_matcher.match_workspace(s.workspace_path.as_deref()) else {
            continue;
        };
        let m_acc = models_by_proj.entry(p.id.clone()).or_default();
        if s.models_map.is_empty() {
            if let Some(ref pm) = s.primary_model {
                *m_acc.entry(pm.clone()).or_insert(0) += u64::from(s.message_count.max(1));
            }
        } else {
            for (m, turns) in &s.models_map {
                *m_acc.entry(m.clone()).or_insert(0) += *turns;
            }
        }
        let s_acc = skills_by_proj.entry(p.id.clone()).or_default();
        for sk in s.skills_used {
            *s_acc.entry(sk).or_insert(0) += 1;
        }
    }

    let mut out = BTreeMap::new();
    for p in projects {
        let dom_model = models_by_proj.get(&p.id).and_then(|m| {
            m.iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(k, _)| k.clone())
        });
        let top_skill = skills_by_proj.get(&p.id).and_then(|m| {
            m.iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(k, _)| k.clone())
        });
        if dom_model.is_some() || top_skill.is_some() {
            out.insert(
                p.id.clone(),
                ProjectHoverTagDto {
                    project_id: p.id,
                    dominant_model: dom_model,
                    top_skill,
                },
            );
        }
    }
    Ok(out)
}
