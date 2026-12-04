use std::path::Path;

use rusqlite::Connection;

use crate::db::{build_bilingual_search_plan, SearchQueryMode};
use crate::dto::ideas::ListIdeasQuery;
use crate::dto::mcp::{MemoryHitDto, MemorySearchScope, SearchMemoryInput, SearchMemoryOutput};
use crate::dto::projects::ListProjectsQuery;
use crate::error::WpResult;
use crate::ideas::list_ideas;
use crate::projects::{
    list_projects_raw, normalize_path_key, path_starts_with_boundary, resolve_project,
};
use crate::workspace::project_dir;

pub fn search_memory(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    input: SearchMemoryInput,
) -> WpResult<SearchMemoryOutput> {
    let query_trimmed = input.query.trim();
    if query_trimmed.is_empty() {
        return Ok(SearchMemoryOutput { hits: Vec::new() });
    }
    let scope = input.scope.unwrap_or(MemorySearchScope::All);
    let limit = input.limit.unwrap_or(20).clamp(1, 100);

    let project_filter = input
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|pid| {
            let resolved = resolve_project(conn, stale_threshold_days, pid).ok();
            let target_id = resolved
                .as_ref()
                .map(|p| p.id.clone())
                .unwrap_or_else(|| pid.to_string());
            let target_slug = resolved
                .as_ref()
                .map(|p| p.slug.clone())
                .unwrap_or_else(|| pid.to_string());
            let target_cpath = resolved
                .as_ref()
                .and_then(|p| p.local_path.as_deref())
                .map(normalize_path_key)
                .filter(|s| !s.is_empty());
            (pid.to_string(), target_id, target_slug, target_cpath)
        });

    let mut idea_hits: Vec<MemoryHitDto> = Vec::new();
    let mut memory_hits: Vec<MemoryHitDto> = Vec::new();
    let mut decision_hits: Vec<MemoryHitDto> = Vec::new();
    let mut session_hits: Vec<MemoryHitDto> = Vec::new();

    if matches!(scope, MemorySearchScope::All | MemorySearchScope::Ideas) {
        let fetch_limit = if project_filter.is_some() { 500 } else { limit };
        let ideas = list_ideas(
            conn,
            ListIdeasQuery {
                q: Some(query_trimmed.to_string()),
                tag: None,
                status: None,
                project_id: None,
                limit: Some(fetch_limit),
                offset: Some(0),
            },
        )?;
        for idea in ideas {
            if let Some((ref raw_pid, ref target_id, ref target_slug, _)) = project_filter {
                let matches_proj = idea.project_id.as_deref() == Some(target_id.as_str())
                    || idea.incubated_project_id.as_deref() == Some(target_id.as_str())
                    || idea.project_hint.as_deref().is_some_and(|h| {
                        h == target_slug.as_str()
                            || h == target_id.as_str()
                            || h == raw_pid.as_str()
                    });
                if !matches_proj {
                    continue;
                }
            }
            let snippet = if idea.body.trim().is_empty() {
                idea.title.clone()
            } else {
                format!("{}: {}", idea.title, truncate_snippet(&idea.body, 180))
            };
            idea_hits.push(MemoryHitDto {
                source_type: "idea".to_string(),
                source_path: format!("ideas/{}", idea.id),
                project_slug: idea.project_hint,
                timestamp: Some(idea.created_at),
                snippet,
            });
            if idea_hits.len() >= limit {
                break;
            }
        }
    }

    if matches!(
        scope,
        MemorySearchScope::All | MemorySearchScope::Memory | MemorySearchScope::Decisions
    ) {
        let projects = list_projects_raw(conn, stale_threshold_days, ListProjectsQuery::default())?;
        let needle_lower = query_trimmed.to_lowercase();
        let mut seen_terms = std::collections::HashSet::new();
        let mut terms: Vec<String> = Vec::new();
        for t in needle_lower.split_whitespace() {
            if seen_terms.insert(t.to_string()) {
                terms.push(t.to_string());
                if terms.len() >= crate::db::MAX_SEARCH_TERMS {
                    break;
                }
            }
        }

        for proj in projects {
            if let Some((ref raw_pid, ref target_id, ref target_slug, _)) = project_filter {
                if &proj.id != raw_pid
                    && &proj.slug != raw_pid
                    && &proj.id != target_id
                    && &proj.slug != target_slug
                {
                    continue;
                }
            }
            let dir = project_dir(data_root, &proj.slug)?;
            let mut files_to_scan = Vec::new();
            if matches!(scope, MemorySearchScope::All | MemorySearchScope::Memory) {
                files_to_scan.push(("memory", dir.join("MEMORY.md")));
            }
            if matches!(scope, MemorySearchScope::All | MemorySearchScope::Decisions) {
                files_to_scan.push(("decisions", dir.join("DECISIONS.md")));
            }

            for (source_type, file_path) in files_to_scan {
                if !file_path.exists() {
                    continue;
                }
                let bucket = if source_type == "memory" {
                    &mut memory_hits
                } else {
                    &mut decision_hits
                };
                if bucket.len() >= limit {
                    continue;
                }
                let content = std::fs::read_to_string(&file_path)?;
                for line in content.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let lower = trimmed.to_lowercase();
                    if terms.iter().all(|t| lower.contains(t)) {
                        bucket.push(MemoryHitDto {
                            source_type: source_type.to_string(),
                            source_path: file_path.to_string_lossy().into_owned(),
                            project_slug: Some(proj.slug.clone()),
                            timestamp: None,
                            snippet: truncate_snippet(trimmed, 200),
                        });
                        if bucket.len() >= limit {
                            break;
                        }
                    }
                }
            }
        }
    }

    if matches!(scope, MemorySearchScope::All | MemorySearchScope::Sessions) {
        session_hits = search_sessions_raw(
            conn,
            stale_threshold_days,
            query_trimmed,
            limit,
            project_filter
                .as_ref()
                .map(|(_, _, slug, cpath)| (slug.as_str(), cpath.as_deref())),
        )?;
    }

    let mut hits = Vec::with_capacity(limit);
    let mut buckets = [
        idea_hits.into_iter(),
        memory_hits.into_iter(),
        decision_hits.into_iter(),
        session_hits.into_iter(),
    ];
    while hits.len() < limit {
        let mut progressed = false;
        for bucket in &mut buckets {
            if hits.len() >= limit {
                break;
            }
            if let Some(hit) = bucket.next() {
                hits.push(hit);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    Ok(SearchMemoryOutput { hits })
}

fn search_sessions_raw(
    conn: &Connection,
    stale_threshold_days: u32,
    raw_query: &str,
    limit: usize,
    project_filter: Option<(&str, Option<&str>)>,
) -> WpResult<Vec<MemoryHitDto>> {
    let fetch_limit = match project_filter {
        Some((_, None)) => return Ok(Vec::new()),
        Some((_, Some(_))) => 500,
        None => limit,
    };

    let registered_projects: Vec<(String, String)> = if project_filter.is_none() {
        list_projects_raw(conn, stale_threshold_days, ListProjectsQuery::default())?
            .into_iter()
            .filter_map(|p| {
                let cpath = p
                    .local_path
                    .as_deref()
                    .map(normalize_path_key)
                    .filter(|s| !s.is_empty())?;
                Some((p.slug, cpath))
            })
            .collect()
    } else {
        Vec::new()
    };

    let (sql, sql_params): (String, Vec<rusqlite::types::Value>) = match build_bilingual_search_plan(
        raw_query,
    ) {
        SearchQueryMode::Empty => return Ok(Vec::new()),
        SearchQueryMode::Fts(expr) => (
            "SELECT s.source_path, s.session_updated_at, s.title, s.preview, s.workspace_path
                 FROM sessions s
                 WHERE s.rowid IN (SELECT rowid FROM sessions_fts WHERE sessions_fts MATCH ?1)
                 ORDER BY COALESCE(s.session_updated_at, s.indexed_at) DESC
                 LIMIT ?2"
                .to_string(),
            vec![expr.into(), (fetch_limit as i64).into()],
        ),
        SearchQueryMode::Like(patterns) => {
            let mut clauses = Vec::new();
            let mut params_vec: Vec<rusqlite::types::Value> = Vec::new();
            for pat in patterns {
                clauses.push(
                        "(s.title LIKE ? ESCAPE '\\' OR COALESCE(s.workspace_path, '') LIKE ? ESCAPE '\\' OR s.preview LIKE ? ESCAPE '\\' OR s.body_text LIKE ? ESCAPE '\\')"
                            .to_string(),
                    );
                params_vec.push(pat.clone().into());
                params_vec.push(pat.clone().into());
                params_vec.push(pat.clone().into());
                params_vec.push(pat.into());
            }
            params_vec.push((fetch_limit as i64).into());
            (
                format!(
                    "SELECT s.source_path, s.session_updated_at, s.title, s.preview, s.workspace_path
                         FROM sessions s
                         WHERE {}
                         ORDER BY COALESCE(s.session_updated_at, s.indexed_at) DESC
                         LIMIT ?",
                    clauses.join(" AND ")
                ),
                params_vec,
            )
        }
    };

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(sql_params), |r| {
        let source_path: String = r.get(0)?;
        let ts: Option<String> = r.get(1)?;
        let raw_title: String = r.get(2)?;
        let raw_preview: String = r.get(3)?;
        let workspace_path: Option<String> = r.get(4)?;
        let (_, clean_title) = crate::sessions::split_injected_instructions(&raw_title);
        let (_, clean_preview) = crate::sessions::split_injected_instructions(&raw_preview);
        let title = if clean_title.trim().is_empty() {
            raw_title
        } else {
            clean_title
        };
        let snippet = if clean_preview.trim().is_empty() {
            title
        } else {
            format!("{title}: {}", truncate_snippet(&clean_preview, 180))
        };
        Ok((
            workspace_path,
            MemoryHitDto {
                source_type: "session".to_string(),
                source_path,
                project_slug: None,
                timestamp: ts,
                snippet,
            },
        ))
    })?;

    let mut out = Vec::new();
    for r in rows {
        let (workspace_path, mut hit) = r?;
        let norm_wp = workspace_path
            .as_deref()
            .map(normalize_path_key)
            .filter(|wp| !wp.is_empty());

        if let Some((target_slug, Some(proj_cpath))) = project_filter {
            let matches = norm_wp
                .as_deref()
                .is_some_and(|wp| path_starts_with_boundary(wp, proj_cpath));
            if !matches {
                continue;
            }
            hit.project_slug = Some(target_slug.to_string());
        } else if let Some(ref wp) = norm_wp {
            hit.project_slug = registered_projects
                .iter()
                .filter(|(_, cpath)| path_starts_with_boundary(wp, cpath))
                .max_by_key(|(_, cpath)| cpath.len())
                .map(|(slug, _)| slug.clone());
        }

        out.push(hit);
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

fn truncate_snippet(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return s.chars().take(max_chars).collect();
    }
    let mut out: String = s.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}
