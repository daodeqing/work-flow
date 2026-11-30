use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use rusqlite::Connection;

use crate::config::ResolvedClientRoots;
use crate::dto::common::ProjectStatus;
use crate::dto::intelligence::WeeklyRetroDto;
use crate::dto::projects::ListProjectsQuery;
use crate::error::WpResult;
use crate::github::get_cached_github_repo_snapshot;
use crate::habits::{
    compute_workflow_habits_readonly, load_session_intel_rows, ProjectPathMatcher,
};
use crate::projects::list_projects_raw;

fn parse_utc(raw: Option<&str>) -> Option<DateTime<Utc>> {
    raw.and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
        .map(|d| d.with_timezone(&Utc))
}

pub fn generate_weekly_retro(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_days: u32,
    window_days: u32,
) -> WpResult<WeeklyRetroDto> {
    let clamped = window_days.clamp(1, 90);
    let now = Utc::now();
    let start = now - Duration::days(clamped as i64);
    let range_start = start.format("%Y-%m-%d").to_string();
    let range_end = now.format("%Y-%m-%d").to_string();

    let projects = list_projects_raw(conn, stale_days, ListProjectsQuery::default())?;
    let mut proj_matcher = ProjectPathMatcher::new(&projects);
    let habits = compute_workflow_habits_readonly(conn, data_root, roots, stale_days, clamped)?;
    let sessions = load_session_intel_rows(conn)?;

    let mut total_sessions = 0u32;
    let mut active_set: BTreeSet<String> = BTreeSet::new();
    for s in &sessions {
        let in_win = parse_utc(s.session_updated_at.as_deref()).is_none_or(|t| t >= start);
        if !in_win {
            continue;
        }
        total_sessions += 1;
        if let Some(p) = proj_matcher.match_workspace(s.workspace_path.as_deref()) {
            active_set.insert(p.name.clone());
        }
    }

    let mut handoffs_stmt =
        conn.prepare("SELECT project_id, created_at FROM handoffs ORDER BY created_at DESC")?;
    let handoffs_rows =
        handoffs_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let proj_by_id: HashMap<&str, &str> = projects
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();
    let mut total_handoffs = 0u32;
    for item in handoffs_rows {
        let (pid, ts) = item?;
        if parse_utc(Some(&ts)).is_some_and(|t| t >= start) {
            total_handoffs += 1;
            if let Some(&pname) = proj_by_id.get(pid.as_str()) {
                active_set.insert(pname.to_string());
            }
        }
    }

    let mut ms_stmt = conn.prepare(
        "SELECT completed_at FROM project_milestones WHERE status = 'done' AND completed_at IS NOT NULL",
    )?;
    let ms_rows = ms_stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut completed_milestones = 0u32;
    for ts in ms_rows {
        if parse_utc(Some(&ts?)).is_some_and(|t| t >= start) {
            completed_milestones += 1;
        }
    }

    let mut merged_prs = 0u32;
    let mut releases_count = 0u32;
    let mut seen_repos: BTreeSet<String> = BTreeSet::new();
    for p in &projects {
        let Some(ref slug) = p.github_repo else {
            continue;
        };
        let key = slug.trim().to_ascii_lowercase();
        if !seen_repos.insert(key) {
            continue;
        }
        if let Ok(Some(snap)) = get_cached_github_repo_snapshot(conn, slug) {
            for pr in &snap.prs {
                if pr.merged
                    && pr
                        .merged_at
                        .as_deref()
                        .and_then(|s| parse_utc(Some(s)))
                        .is_some_and(|t| t >= start)
                {
                    merged_prs += 1;
                }
            }
            for rel in &snap.releases {
                if rel
                    .published_at
                    .as_deref()
                    .and_then(|s| parse_utc(Some(s)))
                    .is_some_and(|t| t >= start)
                {
                    releases_count += 1;
                }
            }
        }
    }

    let active_projects: Vec<String> = active_set.into_iter().collect();
    let stalled_projects: Vec<String> = projects
        .iter()
        .filter(|p| p.stalled)
        .map(|p| p.name.clone())
        .collect();

    let mut next_week_focus: Vec<String> = projects
        .iter()
        .filter(|p| p.status == ProjectStatus::InProgress && !p.stalled)
        .filter_map(|p| {
            p.next_action
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|na| format!("{}: {}", p.name, na))
        })
        .take(3)
        .collect();
    if next_week_focus.is_empty() && !stalled_projects.is_empty() {
        next_week_focus.push(format!(
            "Triage stalled project(s): {}",
            stalled_projects.join(", ")
        ));
    }

    let top_client_str = habits
        .dominant_client
        .map(|c| c.as_str().to_string())
        .unwrap_or_else(|| "none".to_string());
    let top_model_str = habits
        .dominant_model
        .clone()
        .unwrap_or_else(|| "none".to_string());
    let peak_hours_str = if habits.peak_hours.is_empty() {
        "n/a".to_string()
    } else {
        habits
            .peak_hours
            .iter()
            .map(|h| format!("{h:02}:00"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let markdown_export = format!(
        "# Engineering Retro ({range_start} -> {range_end}, {clamped}d)\n\n\
         ## Summary\n\
         - **Sessions**: {total_sessions} | **Handoffs**: {total_handoffs} | **Health**: {}/100\n\
         - **Milestones Completed**: {completed_milestones} | **Merged PRs**: {merged_prs} | **Releases**: {releases_count}\n\
         - **Top Client / Model**: `{top_client_str}` / `{top_model_str}`\n\
         - **Peak Focus Hours**: {peak_hours_str}\n\n\
         ## Active Projects\n{}\n\n\
         ## Stalled Projects\n{}\n\n\
         ## Next Window Focus\n{}\n",
        habits.health_score.overall,
        if active_projects.is_empty() {
            "- (none)".to_string()
        } else {
            active_projects
                .iter()
                .map(|p| format!("- {p}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        if stalled_projects.is_empty() {
            "- (none)".to_string()
        } else {
            stalled_projects
                .iter()
                .map(|p| format!("- {p}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        if next_week_focus.is_empty() {
            "- Define top 1-3 goals for the next sprint.".to_string()
        } else {
            next_week_focus
                .iter()
                .map(|f| format!("- {f}"))
                .collect::<Vec<_>>()
                .join("\n")
        }
    );

    Ok(WeeklyRetroDto {
        window_days: clamped,
        range_start,
        range_end,
        generated_at: now.to_rfc3339(),
        total_sessions,
        total_handoffs,
        completed_milestones,
        merged_prs,
        releases_count,
        active_projects,
        stalled_projects,
        top_client: habits.dominant_client,
        top_model: habits.dominant_model,
        peak_hours: habits.peak_hours,
        next_week_focus,
        markdown_export,
    })
}
