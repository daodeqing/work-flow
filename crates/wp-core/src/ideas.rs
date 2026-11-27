use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::db::{build_bilingual_search_plan, SearchQueryMode};
use crate::dto::common::{IdeaStatus, ProjectStatus};
use crate::dto::ideas::{
    CreateIdeaRequest, IdeaDto, IncubateIdeaRequest, IncubateIdeaResponse, ListIdeasQuery,
    UpdateIdeaRequest,
};
use crate::dto::relay::RelayIdeaDto;
use crate::error::{WpError, WpResult};
use crate::projects::{
    get_project_by_id, normalize_path_key, resolve_unique_slug, validate_quick_commands,
};
use crate::sync::managed_block::validate_no_managed_markers;
use crate::workspace::{init_project_dir, project_dir};

pub fn normalize_tags(raw_tags: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in raw_tags {
        let cleaned = raw
            .trim()
            .trim_start_matches('#')
            .trim()
            .to_ascii_lowercase();
        if cleaned.is_empty() {
            continue;
        }
        if seen.insert(cleaned.clone()) {
            out.push(cleaned);
        }
    }
    out
}

fn resolve_optional_project_id(conn: &Connection, raw: Option<&str>) -> WpResult<Option<String>> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let lower_slug = trimmed.to_ascii_lowercase();
    let found: Option<String> = conn
        .query_row(
            "SELECT id FROM projects WHERE id = ?1 OR slug = ?2 LIMIT 1",
            params![trimmed, lower_slug],
            |r| r.get(0),
        )
        .optional()?;
    found
        .map(Some)
        .ok_or_else(|| WpError::NotFound(format!("project '{trimmed}' not found")))
}

const IDEA_SELECT_SQL: &str =
    "SELECT ideas.id, ideas.title, ideas.body, ideas.tags_json, ideas.project_hint,
            ideas.project_id, projects.name,
            ideas.source, ideas.source_device, ideas.relay_seq, ideas.status,
            ideas.incubated_project_id, ideas.created_at, ideas.updated_at
     FROM ideas
     LEFT JOIN projects ON projects.id = ideas.project_id";

pub fn derive_idea_title(paragraph: &str, max_chars: usize) -> String {
    let first_line = paragraph
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if max_chars == 0 || first_line.is_empty() {
        return String::new();
    }
    if first_line.chars().count() <= max_chars {
        return first_line.to_string();
    }
    if max_chars <= 3 {
        return first_line.chars().take(max_chars).collect();
    }
    let prefix_limit = max_chars - 3;
    let cut_byte = first_line
        .char_indices()
        .nth(prefix_limit)
        .map(|(idx, _)| idx)
        .unwrap_or(first_line.len());
    let mut prefix = &first_line[..cut_byte];
    let min_snap_chars = (prefix_limit / 2).max(60.min(prefix_limit));
    if let Some((ws_byte, _)) = prefix
        .char_indices()
        .enumerate()
        .filter(|(_, (_, ch))| ch.is_whitespace())
        .filter(|(char_idx, _)| *char_idx >= min_snap_chars)
        .map(|(_, pair)| pair)
        .last()
    {
        let snapped = prefix[..ws_byte].trim_end();
        if !snapped.is_empty() {
            prefix = snapped;
        }
    }
    format!("{}...", prefix.trim_end())
}

pub fn create_idea(conn: &Connection, req: CreateIdeaRequest) -> WpResult<IdeaDto> {
    let explicit_title = req
        .title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());

    let (title, body) = if let Some(t) = explicit_title {
        if t.chars().count() > 200 {
            return Err(WpError::Validation(
                "idea title must be 1..=200 chars".to_string(),
            ));
        }
        let body_text = [req.body, req.content]
            .into_iter()
            .flatten()
            .map(|s| s.trim_end().to_string())
            .find(|s| !s.trim().is_empty())
            .unwrap_or_default();
        (t, body_text)
    } else {
        let para = [req.body, req.content]
            .into_iter()
            .flatten()
            .map(|s| s.trim().to_string())
            .find(|s| !s.is_empty())
            .ok_or_else(|| {
                WpError::Validation("idea title or content must not be empty".to_string())
            })?;
        let derived = derive_idea_title(&para, 120);
        (derived, para)
    };
    let tags = normalize_tags(&req.tags);
    let project_hint = req
        .project_hint
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let source = req
        .source
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "local".to_string());
    let source_device = req
        .source_device
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let tags_json = serde_json::to_string(&tags)?;

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<IdeaDto> {
        if let Some(seq) = req.remote_seq {
            if let Some(existing) = get_idea_by_remote_seq(conn, seq)? {
                return Ok(existing);
            }
        }
        let resolved_project_id = resolve_optional_project_id(conn, req.project_id.as_deref())?;

        conn.execute(
            "INSERT INTO ideas (
                id, local_seq, relay_seq, source, source_device, title, body, tags_json,
                project_hint, project_id, status, incubated_project_id, created_at, updated_at
            ) VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'inbox', NULL, ?10, ?10)",
            params![
                id,
                req.remote_seq,
                source,
                source_device,
                title,
                body,
                tags_json,
                project_hint,
                resolved_project_id,
                now,
            ],
        )?;

        sync_idea_tags(conn, &id, &tags)?;
        get_idea_by_id(conn, &id)
    })();

    match res {
        Ok(idea) => {
            conn.execute_batch("COMMIT;")?;
            Ok(idea)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

/// Idempotently imports a mobile/relay idea, deduplicating on `id` or `remote_seq`.
pub fn upsert_remote_idea(conn: &Connection, remote: RelayIdeaDto) -> WpResult<IdeaDto> {
    upsert_remote_idea_with_status(conn, remote).map(|(dto, _)| dto)
}

/// Idempotently imports a mobile/relay idea inside a fresh transaction, returning `(dto, was_inserted)`.
pub fn upsert_remote_idea_with_status(
    conn: &Connection,
    remote: RelayIdeaDto,
) -> WpResult<(IdeaDto, bool)> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = upsert_remote_idea_in_tx(conn, remote);
    match res {
        Ok(pair) => {
            conn.execute_batch("COMMIT;")?;
            Ok(pair)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

/// Idempotently imports a mobile/relay idea assuming the caller already holds a transaction.
pub(crate) fn upsert_remote_idea_in_tx(
    conn: &Connection,
    remote: RelayIdeaDto,
) -> WpResult<(IdeaDto, bool)> {
    let title = remote.title.trim().to_string();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(WpError::Validation(
            "idea title must be 1..=200 chars".to_string(),
        ));
    }
    let tags = normalize_tags(&remote.tags);
    let tags_json = serde_json::to_string(&tags)?;
    let now = Utc::now().to_rfc3339();
    let created_at = if remote.created_at.trim().is_empty() {
        now.clone()
    } else {
        remote.created_at.clone()
    };

    if let Some(existing) = get_idea_by_remote_seq(conn, remote.seq)? {
        return Ok((existing, false));
    }
    if let Some(existing) = conn
        .query_row(
            &format!("{IDEA_SELECT_SQL} WHERE ideas.id = ?1"),
            [&remote.id],
            row_to_idea_dto,
        )
        .optional()?
    {
        return Ok((existing, false));
    }

    conn.execute(
        "INSERT INTO ideas (
            id, local_seq, relay_seq, source, source_device, title, body, tags_json,
            project_hint, project_id, status, incubated_project_id, created_at, updated_at
        ) VALUES (?1, NULL, ?2, 'relay_mobile', ?3, ?4, ?5, ?6, NULL, NULL, ?7, NULL, ?8, ?9)",
        params![
            remote.id,
            remote.seq,
            remote.source_device,
            title,
            remote.body.trim_end(),
            tags_json,
            remote.status.as_str(),
            created_at,
            now,
        ],
    )?;
    sync_idea_tags(conn, &remote.id, &tags)?;
    let dto = get_idea_by_id(conn, &remote.id)?;
    Ok((dto, true))
}

pub fn get_idea_by_id(conn: &Connection, id: &str) -> WpResult<IdeaDto> {
    conn.query_row(
        &format!("{IDEA_SELECT_SQL} WHERE ideas.id = ?1"),
        [id],
        row_to_idea_dto,
    )
    .optional()?
    .ok_or_else(|| WpError::NotFound(format!("idea '{id}' not found")))
}

pub fn get_idea_by_remote_seq(conn: &Connection, remote_seq: i64) -> WpResult<Option<IdeaDto>> {
    conn.query_row(
        &format!("{IDEA_SELECT_SQL} WHERE ideas.relay_seq = ?1"),
        [remote_seq],
        row_to_idea_dto,
    )
    .optional()
    .map_err(Into::into)
}

pub fn update_idea(conn: &Connection, id: &str, req: UpdateIdeaRequest) -> WpResult<IdeaDto> {
    let current = get_idea_by_id(conn, id)?;
    let title = match req.title {
        Some(t) => {
            let trimmed = t.trim().to_string();
            if trimmed.is_empty() || trimmed.chars().count() > 200 {
                return Err(WpError::Validation(
                    "idea title must be 1..=200 chars".to_string(),
                ));
            }
            trimmed
        }
        None => current.title.clone(),
    };
    let body = match req.body.or(req.content) {
        Some(b) => b.trim_end().to_string(),
        None => current.body.clone(),
    };
    let tags = req
        .tags
        .map(|t| normalize_tags(&t))
        .unwrap_or_else(|| current.tags.clone());
    let tags_json = serde_json::to_string(&tags)?;
    let project_hint = match req.project_hint {
        Some(h) => {
            let trimmed = h.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        None => current.project_hint.clone(),
    };
    let status = req.status.unwrap_or(current.status);
    let now = Utc::now().to_rfc3339();

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<IdeaDto> {
        let project_id = match req.project_id {
            Some(Some(raw)) => resolve_optional_project_id(conn, Some(&raw))?,
            Some(None) => None,
            None => current.project_id.clone(),
        };
        conn.execute(
            "UPDATE ideas
             SET title = ?1, body = ?2, tags_json = ?3, project_hint = ?4, project_id = ?5,
                 status = ?6,
                 local_seq = CASE WHEN relay_seq IS NULL THEN NULL ELSE local_seq END,
                 updated_at = ?7
             WHERE id = ?8",
            params![
                title,
                body,
                tags_json,
                project_hint,
                project_id,
                status.as_str(),
                now,
                id
            ],
        )?;
        sync_idea_tags(conn, id, &tags)?;
        get_idea_by_id(conn, id)
    })();

    match res {
        Ok(updated) => {
            conn.execute_batch("COMMIT;")?;
            Ok(updated)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn delete_idea(conn: &Connection, id: &str) -> WpResult<()> {
    let affected = conn.execute("DELETE FROM ideas WHERE id = ?1", [id])?;
    if affected == 0 {
        return Err(WpError::NotFound(format!("idea '{id}' not found")));
    }
    Ok(())
}

pub fn list_ideas(conn: &Connection, query: ListIdeasQuery) -> WpResult<Vec<IdeaDto>> {
    let mut clauses: Vec<String> = Vec::new();
    let mut sql_params: Vec<rusqlite::types::Value> = Vec::new();

    if let Some(status) = query.status {
        clauses.push("ideas.status = ?".to_string());
        sql_params.push(status.as_str().to_string().into());
    }

    if let Some(ref pid) = query.project_id {
        let trimmed = pid.trim();
        if !trimmed.is_empty() {
            clauses.push("(ideas.project_id = ? OR projects.slug = ?)".to_string());
            sql_params.push(trimmed.to_string().into());
            sql_params.push(trimmed.to_ascii_lowercase().into());
        }
    }

    if let Some(ref tag) = query.tag {
        let norm = tag
            .trim()
            .trim_start_matches('#')
            .trim()
            .to_ascii_lowercase();
        if !norm.is_empty() {
            clauses.push(
                "EXISTS (SELECT 1 FROM idea_tags WHERE idea_tags.idea_id = ideas.id AND idea_tags.tag = ?)"
                    .to_string(),
            );
            sql_params.push(norm.into());
        }
    }

    if let Some(ref raw_q) = query.q {
        match build_bilingual_search_plan(raw_q) {
            SearchQueryMode::Empty => {}
            SearchQueryMode::Fts(fts_expr) => {
                clauses.push(
                    "ideas.rowid IN (SELECT rowid FROM ideas_fts WHERE ideas_fts MATCH ?)"
                        .to_string(),
                );
                sql_params.push(fts_expr.into());
            }
            SearchQueryMode::Like(patterns) => {
                for pat in patterns {
                    clauses.push(
                        "(ideas.title LIKE ? ESCAPE '\\' OR ideas.body LIKE ? ESCAPE '\\' OR ideas.tags_json LIKE ? ESCAPE '\\')"
                            .to_string(),
                    );
                    sql_params.push(pat.clone().into());
                    sql_params.push(pat.clone().into());
                    sql_params.push(pat.into());
                }
            }
        }
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };

    let limit = query.limit.unwrap_or(200).min(1000) as i64;
    let offset = query.offset.unwrap_or(0) as i64;
    sql_params.push(limit.into());
    sql_params.push(offset.into());

    let sql = format!(
        "{IDEA_SELECT_SQL}
         {where_sql}
         ORDER BY ideas.created_at DESC, ideas.id DESC
         LIMIT ? OFFSET ?"
    );

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(sql_params), row_to_idea_dto)?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item?);
    }
    Ok(out)
}

pub fn incubate_idea(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    idea_id: &str,
    req: IncubateIdeaRequest,
) -> WpResult<IncubateIdeaResponse> {
    let quick_commands = validate_quick_commands(&req.quick_commands)?;
    let now = Utc::now().to_rfc3339();
    let project_id = Uuid::new_v4().to_string();
    let short_id = &project_id[..8];

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let mut created_dir: Option<PathBuf> = None;

    let res = (|| -> WpResult<IncubateIdeaResponse> {
        let idea = get_idea_by_id(conn, idea_id)?;
        if idea.status == IdeaStatus::Incubated || idea.incubated_project_id.is_some() {
            return Err(WpError::Conflict(format!(
                "idea '{idea_id}' has already been incubated"
            )));
        }

        let project_name = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&idea.title)
            .to_string();
        if project_name.chars().count() > 200 {
            return Err(WpError::Validation(
                "project name must be 1..=200 chars".to_string(),
            ));
        }
        validate_no_managed_markers(&project_name, "project name")?;

        let slug = resolve_unique_slug(conn, req.slug.as_deref(), &project_name, short_id)?;
        let status = req.initial_status.unwrap_or(ProjectStatus::Incubating);
        let description = req
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let b = idea.body.trim();
                if b.is_empty() {
                    None
                } else {
                    Some(b.to_string())
                }
            });
        let next_action = req
            .next_action
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(ref na) = next_action {
            validate_no_managed_markers(na, "next_action")?;
        }
        let local_path = req
            .local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let canonical_path = local_path
            .as_deref()
            .map(normalize_path_key)
            .filter(|s| !s.is_empty());

        if let Some(ref cpath) = canonical_path {
            if status != ProjectStatus::Archived {
                let conflict: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM projects WHERE canonical_path = ?1 AND status != 'archived'",
                    [cpath],
                    |r| r.get(0),
                )?;
                if conflict > 0 {
                    return Err(WpError::Conflict(format!(
                        "an active project is already bound to path '{cpath}'"
                    )));
                }
            }
        }

        let quick_json = serde_json::to_string(&quick_commands)?;
        conn.execute(
            "INSERT INTO projects (
                id, slug, name, description, status, next_action, local_path, canonical_path,
                quick_commands_json, stale_threshold_days, last_activity_at,
                latest_handoff_summary, latest_client_source, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, NULL, NULL, ?10, ?10)",
            params![
                project_id,
                slug,
                project_name,
                description,
                status.as_str(),
                next_action,
                local_path,
                canonical_path,
                quick_json,
                now,
            ],
        )?;

        let event_id = Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO project_status_events (id, project_id, from_status, to_status, note, created_at)
             VALUES (?1, ?2, NULL, ?3, ?4, ?5)",
            params![
                event_id,
                project_id,
                status.as_str(),
                "Incubated from idea",
                now
            ],
        )?;

        conn.execute(
            "UPDATE ideas
             SET status = 'incubated', incubated_project_id = ?1,
                 local_seq = CASE WHEN relay_seq IS NULL THEN NULL ELSE local_seq END,
                 updated_at = ?2
             WHERE id = ?3",
            params![project_id, now, idea.id],
        )?;

        let seed = {
            let mut lines = vec![format!("- **Origin Idea**: {} (`{}`)", idea.title, idea.id)];
            if !idea.tags.is_empty() {
                lines.push(format!("- **Tags**: {}", idea.tags.join(", ")));
            }
            if !idea.body.trim().is_empty() {
                lines.push(String::new());
                lines.push(idea.body.trim().to_string());
            }
            lines.join("\n")
        };

        let dir_path = project_dir(data_root, &slug)?;
        let existed = dir_path.exists();
        init_project_dir(
            data_root,
            &slug,
            &project_name,
            status,
            next_action.as_deref(),
            &now,
            Some(&seed),
        )?;
        if !existed {
            created_dir = Some(dir_path);
        }

        let updated_idea = get_idea_by_id(conn, &idea.id)?;
        let project = get_project_by_id(conn, stale_threshold_days, &project_id)?;
        Ok(IncubateIdeaResponse {
            idea: updated_idea,
            project,
        })
    })();

    match res {
        Ok(resp) => {
            if let Err(err) = conn.execute_batch("COMMIT;") {
                let _ = conn.execute_batch("ROLLBACK;");
                if let Some(dir) = created_dir {
                    let _ = std::fs::remove_dir_all(dir);
                }
                return Err(err.into());
            }
            Ok(resp)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            if let Some(dir) = created_dir {
                let _ = std::fs::remove_dir_all(dir);
            }
            Err(err)
        }
    }
}

fn sync_idea_tags(conn: &Connection, idea_id: &str, tags: &[String]) -> WpResult<()> {
    conn.execute("DELETE FROM idea_tags WHERE idea_id = ?1", [idea_id])?;
    for tag in tags {
        conn.execute(
            "INSERT OR IGNORE INTO idea_tags (idea_id, tag) VALUES (?1, ?2)",
            params![idea_id, tag],
        )?;
    }
    Ok(())
}

fn row_to_idea_dto(row: &rusqlite::Row<'_>) -> rusqlite::Result<IdeaDto> {
    let tags_json: String = row.get(3)?;
    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    let status_str: String = row.get(10)?;
    let status = IdeaStatus::from_db_str(&status_str).unwrap_or(IdeaStatus::Inbox);
    Ok(IdeaDto {
        id: row.get(0)?,
        title: row.get(1)?,
        body: row.get(2)?,
        tags,
        project_hint: row.get(4)?,
        project_id: row.get(5)?,
        project_name: row.get(6)?,
        source: row.get(7)?,
        source_device: row.get(8)?,
        remote_seq: row.get(9)?,
        status,
        incubated_project_id: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}
