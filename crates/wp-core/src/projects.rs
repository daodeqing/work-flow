use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Duration, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::dto::common::{ClientSource, ProjectStatus};
use crate::dto::projects::{
    CreateProjectRequest, ListProjectsQuery, ProjectDto, ProjectLatestSessionDto,
    ProjectSummaryRef, QuickCommand, UpdateProjectRequest,
};
use crate::error::{WpError, WpResult};
use crate::sync::managed_block::validate_no_managed_markers;
use crate::workspace::{
    init_project_dir, is_windows_reserved_device_name, slugify, update_status_md, validate_slug,
};

pub const MAX_QUICK_COMMANDS: usize = 8;

pub fn validate_quick_commands(cmds: &[QuickCommand]) -> WpResult<Vec<QuickCommand>> {
    if cmds.len() > MAX_QUICK_COMMANDS {
        return Err(WpError::Validation(format!(
            "quick_commands cannot exceed {MAX_QUICK_COMMANDS} items"
        )));
    }
    let mut out = Vec::with_capacity(cmds.len());
    for cmd in cmds {
        let label = cmd.label.trim();
        let command = cmd.command.trim();
        if label.is_empty() || label.chars().count() > 32 {
            return Err(WpError::Validation(
                "quick_command label must be 1..=32 chars".to_string(),
            ));
        }
        validate_no_managed_markers(label, "quick_command label")?;
        if command.is_empty() || command.chars().count() > 512 {
            return Err(WpError::Validation(
                "quick_command command must be 1..=512 chars".to_string(),
            ));
        }
        validate_no_managed_markers(command, "quick_command command")?;
        out.push(QuickCommand {
            label: label.to_string(),
            command: command.to_string(),
        });
    }
    Ok(out)
}

pub(crate) fn canonicalize_best_effort(path: &Path) -> Option<PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Some(canon);
    }
    let mut cur = path;
    let mut tail = Vec::new();
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            let mut out = canon_parent;
            for seg in tail.into_iter().rev() {
                out.push(seg);
            }
            return Some(out);
        }
        cur = parent;
    }
    None
}

pub fn normalize_path_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let cleaned = lexical_clean_path(trimmed);
    let path = Path::new(&cleaned);
    let mut s = match canonicalize_best_effort(path) {
        Some(canon) => canon.to_string_lossy().into_owned(),
        None => cleaned,
    };

    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        s = format!(r"\\{rest}");
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }

    if cfg!(windows) {
        s = s.replace('/', "\\");
    }

    while s.len() > 1 && (s.ends_with('\\') || s.ends_with('/')) {
        // Keep Windows drive root like C:\
        if cfg!(windows) && s.len() == 3 && s.as_bytes()[1] == b':' {
            break;
        }
        s.pop();
    }

    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn lexical_clean_path(raw: &str) -> String {
    let normalized = if cfg!(windows) {
        raw.replace('/', "\\")
    } else {
        raw.to_string()
    };
    let path = Path::new(&normalized);
    let mut parts: Vec<String> = Vec::new();
    let mut prefix_or_root = String::new();

    for comp in path.components() {
        match comp {
            Component::Prefix(p) => {
                prefix_or_root.push_str(&p.as_os_str().to_string_lossy());
            }
            Component::RootDir => {
                if cfg!(windows) {
                    prefix_or_root.push('\\');
                } else {
                    prefix_or_root.push('/');
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !parts.is_empty() {
                    parts.pop();
                }
            }
            Component::Normal(seg) => {
                parts.push(seg.to_string_lossy().into_owned());
            }
        }
    }

    let sep = if cfg!(windows) { "\\" } else { "/" };
    let mut out = PathBuf::from(&prefix_or_root);
    for p in &parts {
        out.push(p);
    }
    if out.as_os_str().is_empty() {
        parts.join(sep)
    } else {
        out.to_string_lossy().into_owned()
    }
}

pub fn compute_stale_days(last_activity_at: &str, now: DateTime<Utc>) -> i64 {
    DateTime::parse_from_rfc3339(last_activity_at)
        .map(|dt| (now - dt.with_timezone(&Utc)).num_days().max(0))
        .unwrap_or(0)
}

pub fn is_stalled(status: ProjectStatus, stale_days: i64, threshold_days: u32) -> bool {
    status == ProjectStatus::InProgress && stale_days >= threshold_days as i64
}

pub(crate) fn resolve_unique_slug(
    conn: &Connection,
    requested_slug: Option<&str>,
    name: &str,
    fallback_suffix: &str,
) -> WpResult<String> {
    if let Some(raw_slug) = requested_slug {
        let slug = raw_slug.trim().to_ascii_lowercase();
        validate_slug(&slug)?;
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM projects WHERE slug = ?1",
            [&slug],
            |r| r.get(0),
        )?;
        if exists > 0 {
            return Err(WpError::Conflict(format!(
                "project slug '{slug}' already exists"
            )));
        }
        return Ok(slug);
    }

    let mut base = slugify(name, fallback_suffix);
    if is_windows_reserved_device_name(&base) {
        base = format!("project-{base}");
    }
    validate_slug(&base)?;
    let exists_base: i64 = conn.query_row(
        "SELECT COUNT(*) FROM projects WHERE slug = ?1",
        [&base],
        |r| r.get(0),
    )?;
    if exists_base == 0 {
        return Ok(base);
    }

    for idx in 2..=1000 {
        let suffix = format!("-{idx}");
        let max_base_len = 64 - suffix.len();
        let mut prefix = base.clone();
        if prefix.len() > max_base_len {
            prefix.truncate(max_base_len);
            while prefix.ends_with('-') {
                prefix.pop();
            }
        }
        let candidate = format!("{prefix}{suffix}");
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM projects WHERE slug = ?1",
            [&candidate],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Ok(candidate);
        }
    }

    Err(WpError::Conflict(
        "could not allocate unique project slug".to_string(),
    ))
}

pub fn create_project(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    req: CreateProjectRequest,
) -> WpResult<ProjectDto> {
    let name = req.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(WpError::Validation(
            "project name must be 1..=200 chars".to_string(),
        ));
    }
    validate_no_managed_markers(&name, "project name")?;
    let quick_commands = validate_quick_commands(&req.quick_commands)?;
    let status = req.status.unwrap_or(ProjectStatus::Incubating);
    let description = req
        .description
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let next_action = req
        .next_action
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref na) = next_action {
        validate_no_managed_markers(na, "next_action")?;
    }
    let local_path = req
        .local_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let canonical_path = local_path
        .as_deref()
        .map(normalize_path_key)
        .filter(|s| !s.is_empty());

    let id = Uuid::new_v4().to_string();
    let short_id = &id[..8];
    let now = Utc::now().to_rfc3339();

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let mut created_dir: Option<PathBuf> = None;
    let res = (|| -> WpResult<ProjectDto> {
        let slug = resolve_unique_slug(conn, req.slug.as_deref(), &name, short_id)?;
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
                id,
                slug,
                name,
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
            params![event_id, id, status.as_str(), "Project created", now],
        )?;

        let dir_path = crate::workspace::project_dir(data_root, &slug)?;
        let existed = dir_path.exists();
        init_project_dir(
            data_root,
            &slug,
            &name,
            status,
            next_action.as_deref(),
            &now,
            None,
        )?;
        if !existed {
            created_dir = Some(dir_path);
        }

        get_project_by_id(conn, stale_threshold_days, &id)
    })();

    match res {
        Ok(project) => {
            if let Err(err) = conn.execute_batch("COMMIT;") {
                let _ = conn.execute_batch("ROLLBACK;");
                if let Some(dir) = created_dir {
                    let _ = std::fs::remove_dir_all(dir);
                }
                return Err(err.into());
            }
            Ok(project)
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

pub fn list_projects(
    conn: &Connection,
    stale_threshold_days: u32,
    query: ListProjectsQuery,
) -> WpResult<Vec<ProjectDto>> {
    let now = Utc::now();
    let (mut out, canons) = list_projects_raw_with_canons(conn, stale_threshold_days, query, now)?;
    enrich_project_dtos(conn, &mut out, &canons, now)?;
    Ok(out)
}

/// Lightweight project list for internal intelligence/analytics/search callers that do not use
/// enriched `handoff_count`, `session_count`, `client_sources`, or `recent_activity_*` fields.
pub(crate) fn list_projects_raw(
    conn: &Connection,
    stale_threshold_days: u32,
    query: ListProjectsQuery,
) -> WpResult<Vec<ProjectDto>> {
    let (out, _) = list_projects_raw_with_canons(conn, stale_threshold_days, query, Utc::now())?;
    Ok(out)
}

fn list_projects_raw_with_canons(
    conn: &Connection,
    stale_threshold_days: u32,
    query: ListProjectsQuery,
    now: DateTime<Utc>,
) -> WpResult<(Vec<ProjectDto>, Vec<Option<String>>)> {
    let mut stmt = conn.prepare(
        "SELECT id, slug, name, description, status, next_action, local_path,
                quick_commands_json, stale_threshold_days, last_activity_at,
                latest_handoff_summary, latest_client_source, created_at, updated_at,
                canonical_path, github_repo, latest_client_label
         FROM projects
         ORDER BY updated_at DESC, id DESC",
    )?;
    let q_lower = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let rows = stmt.query_map([], |row| {
        Ok((
            row_to_project_dto(row, stale_threshold_days, now)?,
            row.get::<_, Option<String>>(14)?,
        ))
    })?;

    let mut out = Vec::new();
    let mut canons = Vec::new();
    for item in rows {
        let (p, canon) = item?;
        if let Some(status_filter) = query.status {
            if p.status != status_filter {
                continue;
            }
        }
        if query.stalled_only == Some(true) && !p.stalled {
            continue;
        }
        if let Some(ref needle) = q_lower {
            let matches = p.name.to_lowercase().contains(needle)
                || p.slug.to_lowercase().contains(needle)
                || p.description
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(needle))
                || p.next_action
                    .as_deref()
                    .is_some_and(|n| n.to_lowercase().contains(needle));
            if !matches {
                continue;
            }
        }
        out.push(p);
        canons.push(canon);
    }
    Ok((out, canons))
}

pub fn get_project_by_id(
    conn: &Connection,
    stale_threshold_days: u32,
    id: &str,
) -> WpResult<ProjectDto> {
    let now = Utc::now();
    let (mut project, canon) = conn
        .query_row(
            "SELECT id, slug, name, description, status, next_action, local_path,
                    quick_commands_json, stale_threshold_days, last_activity_at,
                    latest_handoff_summary, latest_client_source, created_at, updated_at,
                    canonical_path, github_repo, latest_client_label
             FROM projects WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row_to_project_dto(row, stale_threshold_days, now)?,
                    row.get::<_, Option<String>>(14)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| WpError::NotFound(format!("project '{id}' not found")))?;
    let mut slice = [project];
    let canon_slice = [canon];
    enrich_project_dtos(conn, &mut slice, &canon_slice, now)?;
    project = slice.into_iter().next().unwrap();
    Ok(project)
}

pub fn resolve_project(
    conn: &Connection,
    stale_threshold_days: u32,
    slug_or_path: &str,
) -> WpResult<ProjectDto> {
    let needle = slug_or_path.trim();
    if needle.is_empty() {
        return Err(WpError::Validation(
            "project_slug_or_path cannot be empty".to_string(),
        ));
    }

    let now = Utc::now();

    // 1. Exact ID match
    if let Some((p, canon)) = conn
        .query_row(
            "SELECT id, slug, name, description, status, next_action, local_path,
                    quick_commands_json, stale_threshold_days, last_activity_at,
                    latest_handoff_summary, latest_client_source, created_at, updated_at,
                    canonical_path, github_repo, latest_client_label
             FROM projects WHERE id = ?1",
            [needle],
            |row| {
                Ok((
                    row_to_project_dto(row, stale_threshold_days, now)?,
                    row.get::<_, Option<String>>(14)?,
                ))
            },
        )
        .optional()?
    {
        return enrich_single_project(conn, p, canon, now);
    }

    // 2. Lowercased slug match
    let lower_slug = needle.to_ascii_lowercase();
    if let Some((p, canon)) = conn
        .query_row(
            "SELECT id, slug, name, description, status, next_action, local_path,
                    quick_commands_json, stale_threshold_days, last_activity_at,
                    latest_handoff_summary, latest_client_source, created_at, updated_at,
                    canonical_path, github_repo, latest_client_label
             FROM projects WHERE slug = ?1",
            [&lower_slug],
            |row| {
                Ok((
                    row_to_project_dto(row, stale_threshold_days, now)?,
                    row.get::<_, Option<String>>(14)?,
                ))
            },
        )
        .optional()?
    {
        return enrich_single_project(conn, p, canon, now);
    }

    // 3. Canonicalized local_path lookup (exact, then longest component-boundary prefix)
    let key = normalize_path_key(needle);
    if !key.is_empty() {
        if let Some((p, canon)) = conn
            .query_row(
                "SELECT id, slug, name, description, status, next_action, local_path,
                        quick_commands_json, stale_threshold_days, last_activity_at,
                        latest_handoff_summary, latest_client_source, created_at, updated_at,
                        canonical_path, github_repo, latest_client_label
                 FROM projects
                 WHERE canonical_path = ?1
                 ORDER BY CASE WHEN status != 'archived' THEN 0 ELSE 1 END, updated_at DESC
                 LIMIT 1",
                [&key],
                |row| {
                    Ok((
                        row_to_project_dto(row, stale_threshold_days, now)?,
                        row.get::<_, Option<String>>(14)?,
                    ))
                },
            )
            .optional()?
        {
            return enrich_single_project(conn, p, canon, now);
        }

        let mut stmt = conn.prepare(
            "SELECT id, canonical_path, status
             FROM projects
             WHERE canonical_path IS NOT NULL AND canonical_path != ''
             ORDER BY CASE WHEN status != 'archived' THEN 0 ELSE 1 END, length(canonical_path) DESC",
        )?;
        let candidates = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;

        let mut best_active: Option<(usize, String)> = None;
        let mut best_archived: Option<(usize, String)> = None;
        for cand in candidates {
            let (id, cpath, status_str) = cand?;
            if path_starts_with_boundary(&key, &cpath) {
                let len = cpath.len();
                if status_str != "archived" {
                    if best_active.as_ref().is_none_or(|(bl, _)| len > *bl) {
                        best_active = Some((len, id));
                    }
                } else if best_archived.as_ref().is_none_or(|(bl, _)| len > *bl) {
                    best_archived = Some((len, id));
                }
            }
        }

        if let Some((_, best_id)) = best_active.or(best_archived) {
            return get_project_by_id(conn, stale_threshold_days, &best_id);
        }
    }

    Err(WpError::NotFound(format!(
        "project '{slug_or_path}' not found"
    )))
}

pub(crate) fn path_starts_with_boundary(path: &str, prefix: &str) -> bool {
    if !path.starts_with(prefix) {
        return false;
    }
    if path.len() == prefix.len() {
        return true;
    }
    if prefix.ends_with('\\') || prefix.ends_with('/') {
        return true;
    }
    matches!(path.as_bytes().get(prefix.len()), Some(b'\\') | Some(b'/'))
}

pub fn update_project(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    id_or_slug: &str,
    req: UpdateProjectRequest,
) -> WpResult<ProjectDto> {
    let current = resolve_project(conn, stale_threshold_days, id_or_slug)?;
    let now = Utc::now().to_rfc3339();

    let new_name = match req.name {
        Some(n) => {
            let t = n.trim().to_string();
            if t.is_empty() || t.chars().count() > 200 {
                return Err(WpError::Validation(
                    "project name must be 1..=200 chars".to_string(),
                ));
            }
            validate_no_managed_markers(&t, "project name")?;
            t
        }
        None => current.name.clone(),
    };

    let new_description = match req.description {
        Some(d) => {
            let t = d.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        }
        None => current.description.clone(),
    };

    let new_status = req.status.unwrap_or(current.status);
    let status_changed = new_status != current.status;

    let (new_next_action, next_action_changed) = match req.next_action {
        Some(Some(val)) => {
            let t = val.trim().to_string();
            if !t.is_empty() {
                validate_no_managed_markers(&t, "next_action")?;
            }
            let opt = if t.is_empty() { None } else { Some(t) };
            let changed = opt != current.next_action;
            (opt, changed)
        }
        Some(None) => {
            let changed = current.next_action.is_some();
            (None, changed)
        }
        None => (current.next_action.clone(), false),
    };

    let (new_local_path, new_canonical_path) = match req.local_path {
        Some(Some(val)) => {
            let t = val.trim().to_string();
            if t.is_empty() {
                (None, None)
            } else {
                let c = normalize_path_key(&t);
                (Some(t), if c.is_empty() { None } else { Some(c) })
            }
        }
        Some(None) => (None, None),
        None => (
            current.local_path.clone(),
            current
                .local_path
                .as_deref()
                .map(normalize_path_key)
                .filter(|s| !s.is_empty()),
        ),
    };

    let new_quick_commands = match req.quick_commands {
        Some(cmds) => validate_quick_commands(&cmds)?,
        None => current.quick_commands.clone(),
    };

    let new_github_repo = match req.github_repo {
        Some(Some(val)) => {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(crate::github::validate_github_repo_slug(trimmed)?)
            }
        }
        Some(None) => None,
        None => current.github_repo.clone(),
    };

    let new_last_activity_at = if status_changed || next_action_changed {
        now.clone()
    } else {
        current.last_activity_at.clone()
    };

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<ProjectDto> {
        if let Some(ref cpath) = new_canonical_path {
            if new_status != ProjectStatus::Archived {
                let conflict: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM projects
                     WHERE canonical_path = ?1 AND status != 'archived' AND id != ?2",
                    params![cpath, current.id],
                    |r| r.get(0),
                )?;
                if conflict > 0 {
                    return Err(WpError::Conflict(format!(
                        "another active project is already bound to path '{cpath}'"
                    )));
                }
            }
        }

        let quick_json = serde_json::to_string(&new_quick_commands)?;
        conn.execute(
            "UPDATE projects
             SET name = ?1,
                 description = ?2,
                 status = ?3,
                 next_action = ?4,
                 local_path = ?5,
                 canonical_path = ?6,
                 quick_commands_json = ?7,
                 last_activity_at = ?8,
                 updated_at = ?9,
                 github_repo = ?10
             WHERE id = ?11",
            params![
                new_name,
                new_description,
                new_status.as_str(),
                new_next_action,
                new_local_path,
                new_canonical_path,
                quick_json,
                new_last_activity_at,
                now,
                new_github_repo,
                current.id,
            ],
        )?;

        if status_changed {
            let event_id = Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO project_status_events (id, project_id, from_status, to_status, note, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    event_id,
                    current.id,
                    current.status.as_str(),
                    new_status.as_str(),
                    req.status_note.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                    now,
                ],
            )?;
        }

        if status_changed || next_action_changed || new_name != current.name {
            update_status_md(
                data_root,
                &current.slug,
                &new_name,
                new_status,
                new_next_action.as_deref(),
                &now,
                None,
            )?;
        }

        get_project_by_id(conn, stale_threshold_days, &current.id)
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

pub fn delete_project(conn: &Connection, data_root: &Path, id_or_slug: &str) -> WpResult<()> {
    let current = resolve_project(conn, 7, id_or_slug)?;

    // Back up Hub's internal project metadata dir (<data_root>/projects/<slug>) if present;
    // NEVER touch the user's real repository at `current.local_path`!
    if let Ok(hub_proj_dir) = crate::workspace::project_dir(data_root, &current.slug) {
        if hub_proj_dir.is_dir() {
            let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
            let short_id = &current.id[..current.id.len().min(8)];
            let bak_dir = data_root
                .join("backups")
                .join("projects")
                .join(format!("{stamp}_{}_{short_id}", current.slug));
            if let Ok(canon) = std::fs::canonicalize(&hub_proj_dir) {
                let mut active = HashSet::new();
                active.insert(normalize_path_key(
                    &crate::workspace::strip_verbatim_prefix(&canon),
                ));
                let _ = crate::skills::copy_dir_lossless(&canon, &bak_dir, &mut active);
            }
            let _ = std::fs::remove_dir_all(&hub_proj_dir);
        }
    }

    conn.execute("DELETE FROM projects WHERE id = ?1", [&current.id])?;
    Ok(())
}

pub fn to_summary_ref(p: &ProjectDto) -> ProjectSummaryRef {
    ProjectSummaryRef {
        id: p.id.clone(),
        slug: p.slug.clone(),
        name: p.name.clone(),
        status: p.status,
        local_path: p.local_path.clone(),
        next_action: p.next_action.clone(),
        stalled: p.stalled,
    }
}

pub(crate) fn row_to_project_dto(
    row: &rusqlite::Row<'_>,
    global_stale_threshold_days: u32,
    now: DateTime<Utc>,
) -> rusqlite::Result<ProjectDto> {
    let status_str: String = row.get(4)?;
    let status = ProjectStatus::from_db_str(&status_str).unwrap_or(ProjectStatus::Incubating);
    let quick_json: String = row.get(7)?;
    let quick_commands: Vec<QuickCommand> = serde_json::from_str(&quick_json).unwrap_or_default();
    let per_project_threshold: Option<u32> = row.get(8)?;
    let threshold = per_project_threshold
        .filter(|&v| v >= 1)
        .unwrap_or(global_stale_threshold_days);
    let last_activity_at: String = row.get(9)?;
    let stale_days = compute_stale_days(&last_activity_at, now);
    let stalled = is_stalled(status, stale_days, threshold);
    let latest_client_str: Option<String> = row.get(11)?;
    let latest_client_source = latest_client_str
        .as_deref()
        .and_then(ClientSource::from_db_str);
    let github_repo: Option<String> = row.get(15).unwrap_or(None);
    let latest_client_label_raw: Option<String> = row.get(16).unwrap_or(None);
    let client_label = latest_client_label_raw
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .filter(|s| latest_client_source.is_none_or(|cs| cs.as_str() != s));

    Ok(ProjectDto {
        id: row.get(0)?,
        slug: row.get(1)?,
        name: row.get(2)?,
        description: row.get(3)?,
        status,
        next_action: row.get(5)?,
        local_path: row.get(6)?,
        quick_commands,
        stalled,
        stale_days,
        last_activity_at,
        latest_handoff_summary: row.get(10)?,
        latest_client_source,
        client_label,
        github_repo,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
        handoff_count: 0,
        session_count: 0,
        client_sources: Vec::new(),
        recent_activity_7d: vec![0; 7],
        recent_activity_dates_7d: last_7_day_labels(now),
        recent_activity_14d: vec![0; 14],
        recent_activity_dates_14d: crate::project_discovery::last_n_day_keys(now, 14),
        latest_session: None,
        open_milestones_count: 0,
    })
}

pub(crate) fn last_7_day_labels(now: DateTime<Utc>) -> Vec<String> {
    let today = now.date_naive();
    (0..7)
        .map(|offset| {
            let day = today - Duration::days(6 - offset);
            day.format("%m/%d").to_string()
        })
        .collect()
}

fn enrich_single_project(
    conn: &Connection,
    project: ProjectDto,
    canon: Option<String>,
    now: DateTime<Utc>,
) -> WpResult<ProjectDto> {
    let mut slice = [project];
    let canons = [canon];
    enrich_project_dtos(conn, &mut slice, &canons, now)?;
    Ok(slice.into_iter().next().unwrap())
}

#[derive(Clone)]
struct SessionLatestCandidate {
    client: ClientSource,
    external_session_id: String,
    title: Option<String>,
    git_branch: Option<String>,
    workspace_path: String,
    updated_at: Option<String>,
    sort_ts_ms: i64,
    sort_mtime: i64,
}

#[derive(Default)]
struct ProjectEnrichAccum {
    handoff_count: i64,
    db_session_count: i64,
    discovered_session_count: i64,
    open_milestones_count: i64,
    latest_session: Option<SessionLatestCandidate>,
    clients: HashSet<ClientSource>,
    non_session_14d: [i64; 14],
    db_session_14d: [i64; 14],
    discovered_session_14d: [i64; 14],
}

fn enrich_project_dtos(
    conn: &Connection,
    projects: &mut [ProjectDto],
    canonical_paths: &[Option<String>],
    now: DateTime<Utc>,
) -> WpResult<()> {
    if projects.is_empty() {
        return Ok(());
    }

    let today = now.date_naive();
    let mut day_index_14: HashMap<String, usize> = HashMap::with_capacity(14);
    let mut day_keys_14: Vec<String> = Vec::with_capacity(14);
    for offset in 0..14usize {
        let day = today - Duration::days((13 - offset) as i64);
        let key = day.format("%Y-%m-%d").to_string();
        day_index_14.insert(key.clone(), offset);
        day_keys_14.push(key);
    }
    let start_date_14 = day_keys_14[0].clone();
    let day_labels_7 = last_7_day_labels(now);

    let mut idx_by_id: HashMap<String, usize> = HashMap::with_capacity(projects.len());
    let mut accums: Vec<ProjectEnrichAccum> = Vec::with_capacity(projects.len());
    for (i, p) in projects.iter().enumerate() {
        idx_by_id.insert(p.id.clone(), i);
        let mut acc = ProjectEnrichAccum::default();
        if let Some(cs) = p.latest_client_source {
            acc.clients.insert(cs);
        }
        accums.push(acc);
    }

    // 1. Handoff counts and clients per project
    {
        let mut stmt = conn.prepare(
            "SELECT project_id, client_source, COUNT(*)
             FROM handoffs
             GROUP BY project_id, client_source",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (pid, cs_str, cnt) = row?;
            if let Some(&idx) = idx_by_id.get(&pid) {
                accums[idx].handoff_count += cnt;
                if let Some(cs) = ClientSource::from_db_str(&cs_str) {
                    accums[idx].clients.insert(cs);
                }
            }
        }
    }

    // 2. 14-day daily activity from handoffs, git_snapshots, and genuine project_status_events
    //    (excluding synthetic batch-import initial creation events so imported projects never get fake today spikes!)
    for (table, extra_where) in [
        ("handoffs", ""),
        ("git_snapshots", ""),
        (
            "project_status_events",
            "AND NOT (from_status IS NULL AND (COALESCE(note, '') = 'Project imported' OR project_id IN (SELECT project_id FROM project_discovery_meta)))",
        ),
    ] {
        let sql = format!(
            "SELECT project_id, substr(created_at, 1, 10) AS d, COUNT(*)
             FROM {table}
             WHERE substr(created_at, 1, 10) >= ?1 {extra_where}
             GROUP BY project_id, d"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([&start_date_14], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (pid, d, cnt) = row?;
            if let (Some(&p_idx), Some(&d_idx)) = (idx_by_id.get(&pid), day_index_14.get(&d)) {
                accums[p_idx].non_session_14d[d_idx] += cnt;
            }
        }
    }

    // 3. Discovery metadata (stored on project import)
    {
        let mut stmt = conn.prepare(
            "SELECT project_id, session_count, client_sources_json, daily_sessions_json
             FROM project_discovery_meta",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (pid, sess_cnt, clients_json, daily_json) = row?;
            if let Some(&idx) = idx_by_id.get(&pid) {
                accums[idx].discovered_session_count = sess_cnt.max(0);
                if let Ok(clients) = serde_json::from_str::<Vec<ClientSource>>(&clients_json) {
                    for cs in clients {
                        accums[idx].clients.insert(cs);
                    }
                }
                if let Ok(daily) = serde_json::from_str::<HashMap<String, i64>>(&daily_json) {
                    for (d, cnt) in daily {
                        if let Some(&d_idx) = day_index_14.get(&d) {
                            accums[idx].discovered_session_14d[d_idx] += cnt.max(0);
                        }
                    }
                }
            }
        }
    }

    // 3.5 Open milestones count per project
    {
        let mut stmt = conn.prepare(
            "SELECT project_id, COUNT(*)
             FROM project_milestones
             WHERE status != 'done'
             GROUP BY project_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (pid, cnt) = row?;
            if let Some(&idx) = idx_by_id.get(&pid) {
                accums[idx].open_milestones_count = cnt.max(0);
            }
        }
    }

    // 4. Indexed sessions matched by canonical path (NEVER fall back to `indexed_at`!)
    let mut exact_canon_to_idx: HashMap<String, usize> = HashMap::new();
    let mut sorted_canons: Vec<(String, usize)> = Vec::new();
    for (i, opt_c) in canonical_paths.iter().enumerate() {
        if let Some(c) = opt_c.as_deref().filter(|s| !s.is_empty()) {
            exact_canon_to_idx.entry(c.to_string()).or_insert(i);
            sorted_canons.push((c.to_string(), i));
        }
    }
    if !sorted_canons.is_empty() {
        sorted_canons.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        let mut stmt = conn.prepare(
            "SELECT client, workspace_path, session_updated_at, source_mtime, source_path,
                    external_session_id, title, git_branch
             FROM sessions
             WHERE workspace_path IS NOT NULL AND workspace_path != ''",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
            ))
        })?;
        let mut ws_match_cache: HashMap<String, Option<usize>> = HashMap::new();
        for row in rows {
            let (
                client_str,
                ws_path,
                ts_opt,
                source_mtime,
                source_path,
                external_session_id,
                title,
                git_branch,
            ) = row?;
            let matched_idx = if let Some(&cached) = ws_match_cache.get(&ws_path) {
                cached
            } else {
                let ws_canon = normalize_path_key(&ws_path);
                let resolved = if ws_canon.is_empty() {
                    None
                } else {
                    exact_canon_to_idx.get(&ws_canon).copied().or_else(|| {
                        sorted_canons
                            .iter()
                            .find(|(c, _)| path_starts_with_boundary(&ws_canon, c))
                            .map(|(_, i)| *i)
                    })
                };
                ws_match_cache.insert(ws_path.clone(), resolved);
                resolved
            };
            if let Some(p_idx) = matched_idx {
                accums[p_idx].db_session_count += 1;
                let parsed_cs = ClientSource::from_db_str(&client_str);
                if let Some(cs) = parsed_cs {
                    accums[p_idx].clients.insert(cs);
                }
                let real_dt = ts_opt
                    .as_deref()
                    .and_then(crate::project_discovery::parse_flexible_timestamp)
                    .or_else(|| {
                        if source_mtime > 0 && !source_path.contains(".db#") {
                            Utc.timestamp_opt(source_mtime, 0).single()
                        } else {
                            None
                        }
                    });
                if let Some(dt) = real_dt {
                    let day_key = dt.format("%Y-%m-%d").to_string();
                    if let Some(&d_idx) = day_index_14.get(&day_key) {
                        accums[p_idx].db_session_14d[d_idx] += 1;
                    }
                }
                if let Some(cs) = parsed_cs {
                    let sort_ts_ms = real_dt.map(|dt| dt.timestamp_millis()).unwrap_or(0);
                    let replace = accums[p_idx].latest_session.as_ref().is_none_or(|prev| {
                        (sort_ts_ms, source_mtime) > (prev.sort_ts_ms, prev.sort_mtime)
                    });
                    if replace {
                        accums[p_idx].latest_session = Some(SessionLatestCandidate {
                            client: cs,
                            external_session_id,
                            title: title
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty()),
                            git_branch: git_branch
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty()),
                            workspace_path: ws_path,
                            updated_at: ts_opt.or_else(|| real_dt.map(|dt| dt.to_rfc3339())),
                            sort_ts_ms,
                            sort_mtime: source_mtime,
                        });
                    }
                }
            }
        }
    }

    for (p, acc) in projects.iter_mut().zip(accums) {
        p.handoff_count = acc.handoff_count;
        p.session_count = acc.db_session_count.max(acc.discovered_session_count);
        p.open_milestones_count = acc.open_milestones_count;
        p.latest_session = acc.latest_session.map(|cand| {
            let resume_command =
                crate::habits::build_native_resume_command(cand.client, &cand.external_session_id);
            let effective_ws = if !cand.workspace_path.trim().is_empty() {
                Some(cand.workspace_path.as_str())
            } else {
                p.local_path.as_deref()
            };
            let cd_resume_command = crate::habits::build_cd_resume_command(
                cand.client,
                &cand.external_session_id,
                effective_ws,
            );
            let can_direct_resume =
                matches!(cand.client, ClientSource::Codex | ClientSource::Claude)
                    && resume_command.is_some();
            ProjectLatestSessionDto {
                client: cand.client,
                external_session_id: cand.external_session_id,
                title: cand.title,
                git_branch: cand.git_branch,
                updated_at: cand.updated_at,
                can_direct_resume,
                resume_command,
                cd_resume_command,
            }
        });
        p.client_sources = ClientSource::ALL
            .iter()
            .copied()
            .filter(|cs| acc.clients.contains(cs))
            .collect();
        let series_14d: Vec<i64> = (0..14)
            .map(|i| {
                acc.non_session_14d[i] + acc.db_session_14d[i].max(acc.discovered_session_14d[i])
            })
            .collect();
        p.recent_activity_7d = series_14d[7..14].to_vec();
        p.recent_activity_dates_7d = day_labels_7.clone();
        p.recent_activity_14d = series_14d;
        p.recent_activity_dates_14d = day_keys_14.clone();
    }

    Ok(())
}
