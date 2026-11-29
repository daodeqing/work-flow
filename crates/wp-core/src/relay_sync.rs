use std::collections::HashSet;
use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

use crate::analytics::global_analytics;
use crate::config::{system_home_dir, ResolvedClientRoots};
use crate::dto::common::IdeaStatus;
use crate::dto::ideas::IdeaDto;
use crate::dto::mcp::GetWorkflowBriefInput;
use crate::dto::projects::{ListProjectsQuery, ProjectDto};
use crate::dto::relay::{
    RelayIdeaDto, RelayNoteDto, RelayProjectSnapshot, RelaySyncRequest, RelaySyncResponse,
    RelaySyncResultDto, RelayWorkflowBriefSnapshot,
};
use crate::error::WpResult;
use crate::ideas::upsert_remote_idea_in_tx;
use crate::project_advisor::get_workflow_brief;
use crate::projects::list_projects;

const RELAY_LAST_SEQ_KEY: &str = "relay_last_seq";
const RELAY_LAST_SYNCED_AT_KEY: &str = "relay_last_synced_at";
pub const LOCAL_IDEA_SYNC_BATCH_SIZE: usize = 100;

pub fn get_relay_last_seq(conn: &Connection) -> WpResult<i64> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM sync_meta WHERE key = ?1",
            [RELAY_LAST_SEQ_KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0)
        .max(0))
}

pub fn set_relay_last_seq(conn: &Connection, seq: i64, now: &str) -> WpResult<()> {
    conn.execute(
        "INSERT INTO sync_meta (key, value, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![RELAY_LAST_SEQ_KEY, seq.max(0).to_string(), now],
    )?;
    conn.execute(
        "INSERT INTO sync_meta (key, value, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![RELAY_LAST_SYNCED_AT_KEY, now, now],
    )?;
    Ok(())
}

fn push_path_variants(out: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str) {
    let trimmed = raw.trim().trim_end_matches(['\\', '/']);
    if trimmed.len() < 3 {
        return;
    }
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    for candidate in [
        stripped.to_string(),
        stripped.replace('\\', "/"),
        stripped.replace('/', "\\"),
    ] {
        if candidate.len() >= 3 && seen.insert(candidate.clone()) {
            out.push(candidate);
        }
    }
}

pub fn collect_sensitive_paths(data_root: &Path, projects: &[ProjectDto]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(home) = system_home_dir() {
        push_path_variants(&mut out, &mut seen, &home.to_string_lossy());
        if let Ok(canon) = std::fs::canonicalize(&home) {
            push_path_variants(&mut out, &mut seen, &canon.to_string_lossy());
        }
    }
    push_path_variants(&mut out, &mut seen, &data_root.to_string_lossy());
    if let Ok(canon) = std::fs::canonicalize(data_root) {
        push_path_variants(&mut out, &mut seen, &canon.to_string_lossy());
    }
    for p in projects {
        if let Some(ref lp) = p.local_path {
            push_path_variants(&mut out, &mut seen, lp);
            if let Ok(canon) = std::fs::canonicalize(lp) {
                push_path_variants(&mut out, &mut seen, &canon.to_string_lossy());
            }
        }
    }

    // Replace longest paths first so project subpaths are stripped before parent home dirs.
    out.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    out
}

pub fn sanitize_for_relay(text: &str, sensitive_paths: &[String]) -> String {
    let mut current = text.to_string();
    for needle in sensitive_paths {
        if needle.is_empty() {
            continue;
        }
        current = replace_path_prefix(&current, needle, "[local-path]");
    }
    current
}

fn replace_path_prefix(haystack: &str, needle: &str, replacement: &str) -> String {
    #[cfg(windows)]
    {
        let lower_hay = haystack.to_ascii_lowercase();
        let lower_needle = needle.to_ascii_lowercase();
        if !lower_hay.contains(&lower_needle) {
            return haystack.to_string();
        }
        let mut out = String::with_capacity(haystack.len());
        let mut cursor = 0;
        while cursor < haystack.len() {
            if let Some(rel) = lower_hay[cursor..].find(&lower_needle) {
                let abs = cursor + rel;
                // Only slice on valid UTF-8 char boundaries in original haystack.
                if haystack.is_char_boundary(abs)
                    && haystack.is_char_boundary(abs + lower_needle.len())
                {
                    out.push_str(&haystack[cursor..abs]);
                    out.push_str(replacement);
                    cursor = abs + lower_needle.len();
                    continue;
                }
            }
            out.push_str(&haystack[cursor..]);
            break;
        }
        out
    }
    #[cfg(not(windows))]
    {
        haystack.replace(needle, replacement)
    }
}

pub fn prepare_relay_sync_request(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
) -> WpResult<RelaySyncRequest> {
    let roots = ResolvedClientRoots::default();
    prepare_relay_sync_request_with_roots(conn, data_root, &roots, stale_threshold_days)
}

pub fn prepare_relay_sync_request_with_roots(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_threshold_days: u32,
) -> WpResult<RelaySyncRequest> {
    let since_seq = get_relay_last_seq(conn)?;
    let projects = list_projects(conn, stale_threshold_days, ListProjectsQuery::default())?;
    let sensitive_paths = collect_sensitive_paths(data_root, &projects);

    let projects_snapshot: Vec<RelayProjectSnapshot> = projects
        .into_iter()
        .map(|p| RelayProjectSnapshot {
            id: p.id,
            slug: p.slug,
            name: sanitize_for_relay(&p.name, &sensitive_paths),
            status: p.status,
            next_action: p
                .next_action
                .map(|na| sanitize_for_relay(&na, &sensitive_paths)),
            stalled: p.stalled,
            stale_days: p.stale_days,
            latest_handoff_summary: p
                .latest_handoff_summary
                .map(|s| sanitize_for_relay(&s, &sensitive_paths)),
            updated_at: p.updated_at,
        })
        .collect();

    let mut stmt = conn.prepare(
        "SELECT id, title, body, tags_json, source_device, status, created_at
         FROM ideas
         WHERE relay_seq IS NULL AND local_seq IS NULL
         ORDER BY created_at ASC, rowid ASC
         LIMIT ?1",
    )?;
    let mut local_ideas = Vec::new();
    let rows = stmt.query_map([LOCAL_IDEA_SYNC_BATCH_SIZE as i64], |row| {
        let tags_json: String = row.get(3)?;
        let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
        let status_str: String = row.get(5)?;
        let status = IdeaStatus::from_db_str(&status_str).unwrap_or(IdeaStatus::Inbox);
        Ok(RelayIdeaDto {
            id: row.get(0)?,
            seq: 0,
            title: row.get(1)?,
            body: row.get(2)?,
            tags,
            source_device: row.get(4)?,
            status,
            created_at: row.get(6)?,
        })
    })?;
    for item in rows {
        let mut idea = item?;
        idea.title = sanitize_for_relay(&idea.title, &sensitive_paths);
        idea.body = sanitize_for_relay(&idea.body, &sensitive_paths);
        local_ideas.push(idea);
    }

    let global_metrics = global_analytics(conn, stale_threshold_days, Some(30))?;
    let workflow_brief = get_workflow_brief(
        conn,
        data_root,
        roots,
        stale_threshold_days,
        GetWorkflowBriefInput {
            project_slug_or_path: None,
            include_experiences: Some(true),
            include_skill_hints: Some(false),
        },
    )
    .ok()
    .map(|b| RelayWorkflowBriefSnapshot {
        health_score: b.health_score,
        wip_summary: sanitize_for_relay(&b.wip_summary, &sensitive_paths),
        dominant_client: b
            .dominant_client
            .map(|c| sanitize_for_relay(&c, &sensitive_paths)),
        dominant_model: b
            .dominant_model
            .map(|m| sanitize_for_relay(&m, &sensitive_paths)),
        daily_focus: b
            .next_steps
            .into_iter()
            .take(3)
            .map(|s| sanitize_for_relay(&s, &sensitive_paths))
            .collect(),
        pinned_experiences: b
            .pinned_experiences
            .into_iter()
            .take(3)
            .map(|s| sanitize_for_relay(&s, &sensitive_paths))
            .collect(),
        generated_at: b.generated_at,
    });

    Ok(RelaySyncRequest {
        since_seq,
        local_ideas,
        projects_snapshot,
        global_metrics,
        workflow_brief,
    })
}

pub fn apply_relay_sync_response(
    conn: &Connection,
    resp: RelaySyncResponse,
    pushed_projects: usize,
) -> WpResult<(RelaySyncResultDto, Vec<IdeaDto>)> {
    apply_relay_sync_response_with_pushed(conn, resp, pushed_projects, &[])
}

pub fn apply_relay_sync_response_with_pushed(
    conn: &Connection,
    resp: RelaySyncResponse,
    pushed_projects: usize,
    pushed_idea_ids: &[String],
) -> WpResult<(RelaySyncResultDto, Vec<IdeaDto>)> {
    let now = Utc::now().to_rfc3339();
    conn.execute_batch("BEGIN IMMEDIATE;")?;

    let res = (|| -> WpResult<(RelaySyncResultDto, Vec<IdeaDto>)> {
        if !pushed_idea_ids.is_empty() {
            let mut mark_stmt = conn.prepare(
                "UPDATE ideas
                 SET local_seq = rowid
                 WHERE id = ?1 AND relay_seq IS NULL AND local_seq IS NULL",
            )?;
            for idea_id in pushed_idea_ids {
                mark_stmt.execute([idea_id])?;
            }
        }

        let mut pulled_ideas = 0usize;
        let mut created_ideas = Vec::new();
        for remote_idea in resp.remote_ideas {
            let (idea, inserted) = upsert_remote_idea_in_tx(conn, remote_idea)?;
            if inserted {
                pulled_ideas += 1;
                created_ideas.push(idea);
            }
        }

        let mut pulled_notes = 0usize;
        for note in resp.remote_notes {
            if insert_remote_note_in_tx(conn, &note, &now)? {
                pulled_notes += 1;
            }
        }

        let current_seq = get_relay_last_seq(conn)?;
        let new_seq = current_seq.max(resp.latest_seq.max(0));
        set_relay_last_seq(conn, new_seq, &now)?;

        Ok((
            RelaySyncResultDto {
                pulled_ideas,
                pulled_notes,
                pushed_projects,
                latest_seq: new_seq,
                synced_at: now.clone(),
            },
            created_ideas,
        ))
    })();

    match res {
        Ok(out) => {
            conn.execute_batch("COMMIT;")?;
            Ok(out)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

fn insert_remote_note_in_tx(
    conn: &Connection,
    note: &RelayNoteDto,
    synced_at: &str,
) -> WpResult<bool> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM remote_notes WHERE id = ?1 OR relay_seq = ?2 LIMIT 1",
            params![note.id, note.seq],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_some() {
        return Ok(false);
    }

    let project_id: Option<String> = conn
        .query_row(
            "SELECT id FROM projects WHERE slug = ?1 LIMIT 1",
            [&note.project_slug],
            |row| row.get(0),
        )
        .optional()?;

    conn.execute(
        "INSERT INTO remote_notes (id, relay_seq, project_slug, project_id, content, source_device, created_at, synced_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            note.id,
            note.seq,
            note.project_slug,
            project_id,
            note.content,
            note.source_device,
            note.created_at,
            synced_at,
        ],
    )?;
    Ok(true)
}
