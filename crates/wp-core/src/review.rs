use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{Duration, Utc};
use rusqlite::{params, Connection};

use crate::dto::common::ProjectStatus;
use crate::dto::git::GitSnapshotDto;
use crate::dto::review::{
    ExportChangelogRequest, ExportChangelogResponse, OutputReviewCardDto, StatusTransitionDto,
};
use crate::error::WpResult;
use crate::handoffs::row_to_handoff_dto;
use crate::projects::{resolve_project, to_summary_ref};
use crate::workspace::{atomic_write, project_dir};

pub fn generate_output_review_card(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    window_days: Option<u32>,
) -> WpResult<OutputReviewCardDto> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let w = window_days.unwrap_or(14).clamp(1, 365);
    let cutoff = (Utc::now() - Duration::days(w as i64)).to_rfc3339();

    let mut stmt_h = conn.prepare(
        "SELECT id, project_id, client_source, summary_lines_json, decision, next_action, created_at
         FROM handoffs
         WHERE project_id = ?1 AND created_at >= ?2
         ORDER BY created_at DESC, id DESC
         LIMIT 50",
    )?;
    let recent_handoffs: Vec<_> = stmt_h
        .query_map(params![project.id, cutoff], row_to_handoff_dto)?
        .collect::<Result<Vec<_>, _>>()?;

    let mut stmt_s = conn.prepare(
        "SELECT id, from_status, to_status, note, created_at
         FROM project_status_events
         WHERE project_id = ?1 AND created_at >= ?2
         ORDER BY created_at DESC, id DESC
         LIMIT 50",
    )?;
    let status_transitions: Vec<StatusTransitionDto> = stmt_s
        .query_map(params![project.id, cutoff], |row| {
            let from_str: Option<String> = row.get(1)?;
            let to_str: String = row.get(2)?;
            Ok(StatusTransitionDto {
                id: row.get(0)?,
                from_status: from_str.as_deref().and_then(ProjectStatus::from_db_str),
                to_status: ProjectStatus::from_db_str(&to_str).unwrap_or(ProjectStatus::Incubating),
                note: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut stmt_g = conn.prepare(
        "SELECT id, project_id, branch, head_oid, dirty, changed_files_count, insertions, deletions, summary, wip_ref, created_at
         FROM git_snapshots
         WHERE project_id = ?1 AND created_at >= ?2
         ORDER BY created_at DESC, id DESC
         LIMIT 50",
    )?;
    let git_snapshots: Vec<GitSnapshotDto> = stmt_g
        .query_map(params![project.id, cutoff], |row| {
            let dirty_i: i64 = row.get(4)?;
            let changed: i64 = row.get(5)?;
            let ins: i64 = row.get(6)?;
            let del: i64 = row.get(7)?;
            Ok(GitSnapshotDto {
                id: row.get(0)?,
                project_id: row.get(1)?,
                branch: row.get(2)?,
                head_sha: row.get(3)?,
                dirty: dirty_i != 0,
                changed_files: changed.max(0) as usize,
                insertions: ins.max(0) as u32,
                deletions: del.max(0) as u32,
                summary: row.get(8)?,
                wip_ref: row.get(9)?,
                created_at: row.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut highlights = Vec::new();
    highlights.push(format!(
        "{} handoff(s) across last {w} day(s)",
        recent_handoffs.len()
    ));
    let active_clients: BTreeSet<&str> = recent_handoffs
        .iter()
        .map(|h| h.client_source.as_str())
        .collect();
    if !active_clients.is_empty() {
        let joined: Vec<&str> = active_clients.into_iter().collect();
        highlights.push(format!("Active clients: {}", joined.join(", ")));
    }
    let decisions_count = recent_handoffs
        .iter()
        .filter(|h| h.decision.as_ref().is_some_and(|d| !d.trim().is_empty()))
        .count();
    if decisions_count > 0 {
        highlights.push(format!("{decisions_count} recorded decision(s)"));
    }
    if !git_snapshots.is_empty() {
        highlights.push(format!("{} git snapshot(s) captured", git_snapshots.len()));
    }
    if project.stalled {
        highlights.push(format!(
            "STALLED: no progress for {} day(s) while in_progress",
            project.stale_days
        ));
    }

    Ok(OutputReviewCardDto {
        project: to_summary_ref(&project),
        stale_days: project.stale_days,
        window_days: w,
        recent_handoffs,
        status_transitions,
        git_snapshots,
        highlights,
        generated_at: Utc::now().to_rfc3339(),
    })
}

pub fn export_changelog(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    req: ExportChangelogRequest,
) -> WpResult<ExportChangelogResponse> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let limit = req.limit.unwrap_or(200).clamp(1, 1000) as i64;

    let mut by_day: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut entries_count = 0usize;

    // 1. Handoffs
    let mut stmt_h = conn.prepare(
        "SELECT id, project_id, client_source, summary_lines_json, decision, next_action, created_at
         FROM handoffs
         WHERE project_id = ?1
         ORDER BY created_at DESC, id DESC
         LIMIT ?2",
    )?;
    for item in stmt_h.query_map(params![project.id, limit], row_to_handoff_dto)? {
        let h = item?;
        let day = h.created_at.get(..10).unwrap_or("unknown").to_string();
        let summary_inline = h.summary_lines.join("; ");
        let mut line = format!(
            "- **[handoff / {}]** {summary_inline}",
            h.client_source.as_str()
        );
        if let Some(ref dec) = h.decision {
            line.push_str(&format!(" *(Decision: {dec})*"));
        }
        by_day
            .entry(day)
            .or_default()
            .push((format!("0_{}_{}", h.created_at, h.id), line));
        entries_count += 1;
    }

    // 2. Status transitions
    let mut stmt_s = conn.prepare(
        "SELECT id, from_status, to_status, note, created_at
         FROM project_status_events
         WHERE project_id = ?1
         ORDER BY created_at DESC, id DESC
         LIMIT ?2",
    )?;
    for item in stmt_s.query_map(params![project.id, limit], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
        ))
    })? {
        let (id, from_st, to_st, note, created_at) = item?;
        let day = created_at.get(..10).unwrap_or("unknown").to_string();
        let transition = match from_st {
            Some(f) => format!("`{f}` -> `{to_st}`"),
            None => format!("initialized as `{to_st}`"),
        };
        let note_part = note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        let line = format!("- **[status]** {transition}{note_part}");
        by_day
            .entry(day)
            .or_default()
            .push((format!("1_{created_at}_{id}"), line));
        entries_count += 1;
    }

    // 3. Git snapshots
    let mut stmt_g = conn.prepare(
        "SELECT id, summary, wip_ref, created_at
         FROM git_snapshots
         WHERE project_id = ?1
         ORDER BY created_at DESC, id DESC
         LIMIT ?2",
    )?;
    for item in stmt_g.query_map(params![project.id, limit], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
        ))
    })? {
        let (id, summary, wip_ref, created_at) = item?;
        let day = created_at.get(..10).unwrap_or("unknown").to_string();
        let wip_tag = wip_ref
            .as_deref()
            .map(|r| format!(" [{r}]"))
            .unwrap_or_default();
        let line = format!("- **[git]** {summary}{wip_tag}");
        by_day
            .entry(day)
            .or_default()
            .push((format!("2_{created_at}_{id}"), line));
        entries_count += 1;
    }

    // 4. Completed milestones
    let mut stmt_m = conn.prepare(
        "SELECT id, title, COALESCE(completed_at, updated_at) AS done_at
         FROM project_milestones
         WHERE project_id = ?1 AND status = 'done'
         ORDER BY done_at DESC, id DESC
         LIMIT ?2",
    )?;
    for item in stmt_m.query_map(params![project.id, limit], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })? {
        let (id, title, done_at) = item?;
        let day = done_at.get(..10).unwrap_or("unknown").to_string();
        let line = format!("- **[milestone]** {title}");
        by_day
            .entry(day)
            .or_default()
            .push((format!("3_{done_at}_{id}"), line));
        entries_count += 1;
    }

    let mut md = format!("# Changelog: {}\n", project.name);
    if by_day.is_empty() {
        md.push_str("\n_No recorded activity yet._\n");
    } else {
        for (day, mut items) in by_day.into_iter().rev() {
            items.sort_by(|a, b| b.0.cmp(&a.0));
            md.push_str(&format!("\n## {day}\n\n"));
            for (_, line) in items {
                md.push_str(&line);
                md.push('\n');
            }
        }
    }

    let dir = project_dir(data_root, &project.slug)?;
    let changelog_path = dir.join("CHANGELOG.md");
    atomic_write(&changelog_path, &md)?;

    Ok(ExportChangelogResponse {
        path: changelog_path.to_string_lossy().into_owned(),
        markdown: md,
        entries_count,
    })
}
