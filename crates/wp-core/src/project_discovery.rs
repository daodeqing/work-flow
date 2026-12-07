use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rusqlite::{params, Connection};
use serde_json::Value;
use uuid::Uuid;
use walkdir::WalkDir;

use crate::config::ResolvedClientRoots;
use crate::dto::common::{ClientSource, ProjectStatus};
use crate::dto::projects::{
    ClientScanSummaryDto, CreateProjectRequest, DiscoverProjectsQuery, DiscoveredProjectDto,
    ImportProjectErrorDto, ImportProjectItem, ImportProjectsRequest, ImportProjectsResult,
    ProjectDiscoveryResult,
};
use crate::error::{WpError, WpResult};
use crate::projects::{
    create_project, get_project_by_id, normalize_path_key, path_starts_with_boundary,
};
use crate::sessions::{
    collapse_whitespace, decode_file_uri, open_sqlite_readonly, read_bounded_line, truncate_chars,
    BoundedLine,
};
use crate::sync::managed_block::validate_no_managed_markers;
use crate::workspace::strip_verbatim_prefix;

const MAX_JSON_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 512 * 1024;
const MAX_JSONL_PROBE_LINES: usize = 80;
const MAX_RECENT_TITLES: usize = 3;
const MAX_RECENT_TITLE_CHARS: usize = 80;
const MAX_PROJECT_NAME_CHARS: usize = 120;

#[derive(Debug, Default)]
struct ProjectAccum {
    display_path: String,
    explicit_name: Option<String>,
    sources: HashSet<ClientSource>,
    seen_sessions: HashSet<(ClientSource, String)>,
    session_count: i64,
    titled_sessions: Vec<(String, String)>,
    last_active_dt: Option<DateTime<Utc>>,
    daily_counts: BTreeMap<String, i64>,
    daily_client_counts: BTreeMap<String, BTreeMap<String, i64>>,
}

struct SessionProbe {
    cwd: String,
    session_id: String,
    title: Option<String>,
    timestamp: Option<DateTime<Utc>>,
}

struct DiscoveredInternal {
    dto: DiscoveredProjectDto,
    daily_counts: BTreeMap<String, i64>,
    daily_client_counts: BTreeMap<String, BTreeMap<String, i64>>,
    client_session_counts: BTreeMap<String, i64>,
}

struct DiscoveryBundle {
    result: ProjectDiscoveryResult,
    items_by_canon: HashMap<String, DiscoveredInternal>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectActivitySyncOutcome {
    pub updated_projects: usize,
    pub unimported_projects_count: usize,
}

pub fn discover_client_projects(
    conn: &Connection,
    roots: &ResolvedClientRoots,
) -> WpResult<ProjectDiscoveryResult> {
    Ok(discover_internal(conn, roots, None)?.result)
}

pub fn discover_client_projects_with_query(
    conn: &Connection,
    roots: &ResolvedClientRoots,
    query: DiscoverProjectsQuery,
) -> WpResult<ProjectDiscoveryResult> {
    Ok(discover_internal(conn, roots, query.include_legacy)?.result)
}

/// Refreshes discovery activity metadata for already-tracked projects and counts
/// newly discovered unimported projects WITHOUT auto-importing them.
pub fn sync_tracked_projects_activity(
    conn: &Connection,
    roots: &ResolvedClientRoots,
) -> WpResult<ProjectActivitySyncOutcome> {
    let bundle = discover_internal(conn, roots, None)?;
    let now_rfc3339 = Utc::now().to_rfc3339();
    let mut updated_projects = 0usize;

    for disc in bundle.items_by_canon.values() {
        let Some(ref project_id) = disc.dto.tracked_project_id else {
            continue;
        };

        let clients_json = serde_json::to_string(&disc.dto.sources).unwrap_or_else(|_| "[]".into());
        let daily_json = serde_json::to_string(&disc.daily_counts).unwrap_or_else(|_| "{}".into());
        let daily_client_json =
            serde_json::to_string(&disc.daily_client_counts).unwrap_or_else(|_| "{}".into());
        let titles_json =
            serde_json::to_string(&disc.dto.recent_titles).unwrap_or_else(|_| "[]".into());
        let client_counts_json =
            serde_json::to_string(&disc.client_session_counts).unwrap_or_else(|_| "{}".into());

        let prev_meta: Option<(i64, String, String, String)> = conn
            .query_row(
                "SELECT session_count, client_sources_json, daily_sessions_json, daily_client_sessions_json
                 FROM project_discovery_meta WHERE project_id = ?1",
                [project_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok();

        let meta_changed = match prev_meta {
            Some((prev_cnt, prev_clients, prev_daily, prev_daily_client)) => {
                prev_cnt != disc.dto.session_count
                    || prev_clients != clients_json
                    || prev_daily != daily_json
                    || prev_daily_client != daily_client_json
            }
            None => true,
        };

        let last_activity = disc
            .dto
            .last_active_at
            .as_deref()
            .filter(|ts| DateTime::parse_from_rfc3339(ts).is_ok());

        let prev_last_activity: Option<String> = conn
            .query_row(
                "SELECT last_activity_at FROM projects WHERE id = ?1",
                [project_id],
                |r| r.get(0),
            )
            .ok();

        let activity_advanced = match (last_activity, prev_last_activity.as_deref()) {
            (Some(new_ts), Some(old_ts)) => {
                match (
                    DateTime::parse_from_rfc3339(new_ts),
                    DateTime::parse_from_rfc3339(old_ts),
                ) {
                    (Ok(n), Ok(o)) => n > o,
                    _ => false,
                }
            }
            (Some(_), None) => true,
            _ => false,
        };

        if !meta_changed && !activity_advanced {
            continue;
        }

        if activity_advanced {
            let primary_client = disc.dto.sources.first().map(|c| c.as_str());
            let _ = conn.execute(
                "UPDATE projects
                 SET latest_client_source = COALESCE(?1, latest_client_source),
                     last_activity_at = COALESCE(?2, last_activity_at)
                 WHERE id = ?3",
                params![primary_client, last_activity, project_id],
            );
        }

        if meta_changed {
            let _ = conn.execute(
                "INSERT INTO project_discovery_meta (
                    project_id, session_count, client_sources_json,
                    daily_sessions_json, recent_titles_json, updated_at,
                    client_session_counts_json, daily_client_sessions_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(project_id) DO UPDATE SET
                    session_count = excluded.session_count,
                    client_sources_json = excluded.client_sources_json,
                    daily_sessions_json = excluded.daily_sessions_json,
                    recent_titles_json = excluded.recent_titles_json,
                    updated_at = excluded.updated_at,
                    client_session_counts_json = excluded.client_session_counts_json,
                    daily_client_sessions_json = excluded.daily_client_sessions_json",
                params![
                    project_id,
                    disc.dto.session_count,
                    clients_json,
                    daily_json,
                    titles_json,
                    now_rfc3339,
                    client_counts_json,
                    daily_client_json,
                ],
            );
        }

        updated_projects += 1;
    }

    let unimported_projects_count = bundle
        .result
        .projects
        .iter()
        .filter(|p| !p.already_tracked && p.exists_on_disk)
        .count();

    Ok(ProjectActivitySyncOutcome {
        updated_projects,
        unimported_projects_count,
    })
}

pub fn import_discovered_projects(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    roots: &ResolvedClientRoots,
    req: ImportProjectsRequest,
) -> WpResult<ImportProjectsResult> {
    let bundle = discover_internal(conn, roots, None)?;

    let mut overrides_by_canon: HashMap<String, ImportProjectItem> = HashMap::new();
    let mut explicit_order: Vec<ImportProjectItem> = Vec::new();
    for item in req.items {
        let canon = normalize_path_key(&clean_display_path(&item.root_path));
        if req.import_all_new && !canon.is_empty() {
            overrides_by_canon.insert(canon, item.clone());
        }
        explicit_order.push(item);
    }

    let mut candidates: Vec<ImportProjectItem> = Vec::new();
    if req.import_all_new {
        let mut included_canons: HashSet<String> = HashSet::new();
        for proj in &bundle.result.projects {
            if proj.already_tracked {
                continue;
            }
            included_canons.insert(proj.canonical_path.clone());
            if let Some(ov) = overrides_by_canon.remove(&proj.canonical_path) {
                candidates.push(ov);
            } else {
                candidates.push(ImportProjectItem {
                    root_path: proj.root_path.clone(),
                    name: None,
                    status: None,
                    description: None,
                    next_action: None,
                });
            }
        }
        for item in explicit_order {
            let canon = normalize_path_key(&clean_display_path(&item.root_path));
            if canon.is_empty() || !included_canons.contains(&canon) {
                candidates.push(item);
            }
        }
    } else {
        candidates = explicit_order;
    }

    let mut imported = Vec::new();
    let mut skipped_existing = 0usize;
    let mut failed = Vec::new();
    let mut seen_in_req: HashSet<String> = HashSet::new();
    let now_rfc3339 = Utc::now().to_rfc3339();

    // Load active remote-only projects (local_path IS NULL, github_repo IS NOT NULL) once.
    // When empty, local discovery incurs zero extra git remote checks.
    let mut remote_only_by_repo: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, github_repo
             FROM projects
             WHERE local_path IS NULL
               AND github_repo IS NOT NULL
               AND TRIM(github_repo) != ''
               AND status != 'archived'",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows.flatten() {
            remote_only_by_repo.insert(row.1.trim().to_ascii_lowercase(), row.0);
        }
    }

    for item in candidates {
        let cleaned_path = clean_display_path(&item.root_path);
        if cleaned_path.is_empty() {
            failed.push(ImportProjectErrorDto {
                root_path: item.root_path,
                reason: "root_path cannot be empty".to_string(),
            });
            continue;
        }
        let canon = normalize_path_key(&cleaned_path);
        if canon.is_empty() {
            failed.push(ImportProjectErrorDto {
                root_path: item.root_path,
                reason: "root_path could not be normalized".to_string(),
            });
            continue;
        }
        if !seen_in_req.insert(canon.clone()) {
            skipped_existing += 1;
            continue;
        }

        let exists_active: i64 = conn.query_row(
            "SELECT COUNT(*) FROM projects WHERE canonical_path = ?1 AND status != 'archived'",
            [&canon],
            |r| r.get(0),
        )?;
        if exists_active > 0 {
            skipped_existing += 1;
            continue;
        }

        let discovered = bundle.items_by_canon.get(&canon);
        let final_path = discovered
            .map(|d| d.dto.root_path.clone())
            .unwrap_or_else(|| cleaned_path.clone());

        // If a remote-only project already tracks this repo's GitHub origin, merge local_path onto it
        // instead of creating a duplicate project.
        let matched_remote_id = if !remote_only_by_repo.is_empty() {
            crate::github::inspect_local_github_origin(&final_path)
                .and_then(|slug| remote_only_by_repo.remove(&slug.to_ascii_lowercase()))
        } else {
            None
        };

        if let Some(existing_id) = matched_remote_id {
            let _ = conn.execute(
                "UPDATE projects
                 SET local_path = ?1,
                     canonical_path = ?2,
                     updated_at = ?3
                 WHERE id = ?4",
                params![final_path, canon, now_rfc3339, existing_id],
            );
            if let Some(disc) = discovered {
                let primary_client = disc.dto.sources.first().map(|c| c.as_str());
                let last_activity = disc
                    .dto
                    .last_active_at
                    .as_deref()
                    .filter(|ts| DateTime::parse_from_rfc3339(ts).is_ok());
                if primary_client.is_some() || last_activity.is_some() {
                    let _ = conn.execute(
                        "UPDATE projects
                         SET latest_client_source = COALESCE(?1, latest_client_source),
                             last_activity_at = COALESCE(?2, last_activity_at)
                         WHERE id = ?3",
                        params![primary_client, last_activity, existing_id],
                    );
                }
                let clients_json =
                    serde_json::to_string(&disc.dto.sources).unwrap_or_else(|_| "[]".into());
                let daily_json =
                    serde_json::to_string(&disc.daily_counts).unwrap_or_else(|_| "{}".into());
                let daily_client_json = serde_json::to_string(&disc.daily_client_counts)
                    .unwrap_or_else(|_| "{}".into());
                let titles_json =
                    serde_json::to_string(&disc.dto.recent_titles).unwrap_or_else(|_| "[]".into());
                let client_counts_json = serde_json::to_string(&disc.client_session_counts)
                    .unwrap_or_else(|_| "{}".into());
                let _ = conn.execute(
                    "INSERT INTO project_discovery_meta (
                        project_id, session_count, client_sources_json,
                        daily_sessions_json, recent_titles_json, updated_at,
                        client_session_counts_json, daily_client_sessions_json
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(project_id) DO UPDATE SET
                        session_count = excluded.session_count,
                        client_sources_json = excluded.client_sources_json,
                        daily_sessions_json = excluded.daily_sessions_json,
                        recent_titles_json = excluded.recent_titles_json,
                        updated_at = excluded.updated_at,
                        client_session_counts_json = excluded.client_session_counts_json,
                        daily_client_sessions_json = excluded.daily_client_sessions_json",
                    params![
                        existing_id,
                        disc.dto.session_count,
                        clients_json,
                        daily_json,
                        titles_json,
                        now_rfc3339,
                        client_counts_json,
                        daily_client_json,
                    ],
                );
            }
            if let Ok(merged) = get_project_by_id(conn, stale_threshold_days, &existing_id) {
                imported.push(merged);
            }
            continue;
        }

        let raw_name = item
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| discovered.map(|d| d.dto.name.clone()))
            .unwrap_or_else(|| basename_fallback(&final_path));
        let safe_name = sanitize_import_name(&raw_name);
        if validate_no_managed_markers(&safe_name, "project name").is_err() {
            failed.push(ImportProjectErrorDto {
                root_path: item.root_path,
                reason: "project name contains forbidden managed markers".to_string(),
            });
            continue;
        }

        let status = item
            .status
            .or(req.default_status)
            .or_else(|| discovered.map(|d| d.dto.suggested_status))
            .unwrap_or(ProjectStatus::Incubating);

        let create_req = CreateProjectRequest {
            name: safe_name,
            slug: None,
            description: item
                .description
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            status: Some(status),
            next_action: item
                .next_action
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            local_path: Some(final_path),
            quick_commands: Vec::new(),
        };

        match create_project(conn, data_root, stale_threshold_days, create_req) {
            Ok(created) => {
                let _ = conn.execute(
                    "UPDATE project_status_events SET note = 'Project imported' WHERE project_id = ?1 AND from_status IS NULL",
                    params![created.id],
                );
                if let Some(disc) = discovered {
                    let primary_client = disc.dto.sources.first().map(|c| c.as_str());
                    let last_activity = disc
                        .dto
                        .last_active_at
                        .as_deref()
                        .filter(|ts| DateTime::parse_from_rfc3339(ts).is_ok());

                    if primary_client.is_some() || last_activity.is_some() {
                        let _ = conn.execute(
                            "UPDATE projects
                             SET latest_client_source = COALESCE(?1, latest_client_source),
                                 last_activity_at = COALESCE(?2, last_activity_at)
                             WHERE id = ?3",
                            params![primary_client, last_activity, created.id],
                        );
                    }

                    let clients_json =
                        serde_json::to_string(&disc.dto.sources).unwrap_or_else(|_| "[]".into());
                    let daily_json =
                        serde_json::to_string(&disc.daily_counts).unwrap_or_else(|_| "{}".into());
                    let daily_client_json = serde_json::to_string(&disc.daily_client_counts)
                        .unwrap_or_else(|_| "{}".into());
                    let titles_json = serde_json::to_string(&disc.dto.recent_titles)
                        .unwrap_or_else(|_| "[]".into());
                    let client_counts_json = serde_json::to_string(&disc.client_session_counts)
                        .unwrap_or_else(|_| "{}".into());

                    if let Some(ts) = last_activity {
                        let _ = conn.execute(
                            "UPDATE project_status_events SET created_at = ?1 WHERE project_id = ?2 AND from_status IS NULL",
                            params![ts, created.id],
                        );
                    }

                    let _ = conn.execute(
                        "INSERT INTO project_discovery_meta (
                            project_id, session_count, client_sources_json,
                            daily_sessions_json, recent_titles_json, updated_at,
                            client_session_counts_json, daily_client_sessions_json
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                         ON CONFLICT(project_id) DO UPDATE SET
                            session_count = excluded.session_count,
                            client_sources_json = excluded.client_sources_json,
                            daily_sessions_json = excluded.daily_sessions_json,
                            recent_titles_json = excluded.recent_titles_json,
                            updated_at = excluded.updated_at,
                            client_session_counts_json = excluded.client_session_counts_json,
                            daily_client_sessions_json = excluded.daily_client_sessions_json",
                        params![
                            created.id,
                            disc.dto.session_count,
                            clients_json,
                            daily_json,
                            titles_json,
                            now_rfc3339,
                            client_counts_json,
                            daily_client_json,
                        ],
                    );

                    match get_project_by_id(conn, stale_threshold_days, &created.id) {
                        Ok(enriched) => imported.push(enriched),
                        Err(_) => imported.push(created),
                    }
                } else {
                    imported.push(created);
                }
            }
            Err(WpError::Conflict(_)) => {
                skipped_existing += 1;
            }
            Err(err) => {
                failed.push(ImportProjectErrorDto {
                    root_path: item.root_path,
                    reason: err.to_string(),
                });
            }
        }
    }

    Ok(ImportProjectsResult {
        imported,
        skipped_existing,
        failed,
    })
}

fn should_include_legacy(roots: &ResolvedClientRoots, include_legacy: Option<bool>) -> bool {
    match include_legacy {
        Some(v) => v,
        None => {
            !roots.use_system_defaults
                && (roots.cindy_home.is_some() || roots.cindy_global_home.is_some())
        }
    }
}

type DiscoveryPathMap = HashMap<String, (String, Option<String>)>;

thread_local! {
    static DISCOVERY_PATH_CACHE: RefCell<Option<DiscoveryPathMap>> =
        const { RefCell::new(None) };
}

struct ScopedDiscoveryPathCache {
    prev: Option<DiscoveryPathMap>,
}

impl ScopedDiscoveryPathCache {
    fn enter() -> Self {
        let prev = DISCOVERY_PATH_CACHE.with(|cell| cell.borrow_mut().replace(HashMap::new()));
        Self { prev }
    }
}

impl Drop for ScopedDiscoveryPathCache {
    fn drop(&mut self) {
        let prev = self.prev.take();
        DISCOVERY_PATH_CACHE.with(|cell| {
            *cell.borrow_mut() = prev;
        });
    }
}

#[allow(dead_code)]
pub(crate) fn collect_live_14d_client_chats(
    roots: &ResolvedClientRoots,
) -> BTreeMap<String, BTreeMap<ClientSource, i64>> {
    collect_live_14d_client_chats_with_custom(roots, &[])
}

pub(crate) fn collect_live_14d_client_chats_with_custom(
    roots: &ResolvedClientRoots,
    custom_clients: &[crate::dto::workflows::CustomClientEntry],
) -> BTreeMap<String, BTreeMap<ClientSource, i64>> {
    let _cache_guard = ScopedDiscoveryPathCache::enter();
    let now = Utc::now();
    let day_14_keys: HashSet<String> = last_n_day_keys(now, 14).into_iter().collect();
    let filter_temp_subdirs = roots.use_system_defaults;
    let mut acc_map: HashMap<String, ProjectAccum> = HashMap::new();

    let _ = scan_antigravity(roots, custom_clients, filter_temp_subdirs, &mut acc_map);
    let _ = scan_codex(roots, filter_temp_subdirs, &mut acc_map);
    let _ = scan_claude(roots, filter_temp_subdirs, &mut acc_map);
    let _ = scan_t3(roots, custom_clients, filter_temp_subdirs, &mut acc_map);

    let mut totals: BTreeMap<String, BTreeMap<ClientSource, i64>> = BTreeMap::new();
    for acc in acc_map.into_values() {
        for (date_key, by_client) in acc.daily_client_counts {
            if !day_14_keys.contains(&date_key) {
                continue;
            }
            let day_map = totals.entry(date_key).or_default();
            for (cs_str, cnt) in by_client {
                if let Some(cs) = ClientSource::from_db_str(&cs_str) {
                    if matches!(
                        cs,
                        ClientSource::Antigravity
                            | ClientSource::Codex
                            | ClientSource::Claude
                            | ClientSource::T3
                    ) {
                        *day_map.entry(cs).or_insert(0) += cnt.max(0);
                    }
                }
            }
        }
    }
    totals
}

fn discover_internal(
    conn: &Connection,
    roots: &ResolvedClientRoots,
    include_legacy_opt: Option<bool>,
) -> WpResult<DiscoveryBundle> {
    let _cache_guard = ScopedDiscoveryPathCache::enter();
    let now = Utc::now();
    let include_legacy = should_include_legacy(roots, include_legacy_opt);
    let filter_temp_subdirs = roots.use_system_defaults;
    let mut acc_map: HashMap<String, ProjectAccum> = HashMap::new();

    let custom_clients = crate::workflows::list_custom_clients(conn).unwrap_or_default();

    let ag_available = scan_antigravity(roots, &custom_clients, filter_temp_subdirs, &mut acc_map);
    let codex_available = scan_codex(roots, filter_temp_subdirs, &mut acc_map);
    let cindy_available = if include_legacy {
        scan_cindy_all(roots, filter_temp_subdirs, &mut acc_map)
    } else {
        false
    };
    let claude_available = scan_claude(roots, filter_temp_subdirs, &mut acc_map);
    let t3_available = scan_t3(roots, &custom_clients, filter_temp_subdirs, &mut acc_map);

    let tracked_map = load_tracked_projects(conn)?;
    let day_keys_7d = last_n_day_keys(now, 7);
    let day_labels_7d = crate::projects::last_7_day_labels(now);
    let day_keys_14d = last_n_day_keys(now, 14);

    let mut per_client_counts: HashMap<ClientSource, usize> = HashMap::new();
    let mut items_by_canon: HashMap<String, DiscoveredInternal> = HashMap::new();
    let mut projects: Vec<DiscoveredProjectDto> = Vec::with_capacity(acc_map.len());

    for (canon, acc) in acc_map {
        let sources: Vec<ClientSource> = ClientSource::ALL
            .iter()
            .copied()
            .filter(|cs| (include_legacy || *cs != ClientSource::Cindy) && acc.sources.contains(cs))
            .collect();
        if sources.is_empty() {
            continue;
        }
        let exists_on_disk = Path::new(&acc.display_path).is_dir();
        let tracked_project_id = tracked_map.get(&canon).cloned();
        let already_tracked = tracked_project_id.is_some();
        if filter_temp_subdirs
            && !exists_on_disk
            && !already_tracked
            && is_ephemeral_temp_path(&canon)
        {
            continue;
        }
        for &src in &sources {
            *per_client_counts.entry(src).or_insert(0) += 1;
        }

        let recent_titles = select_recent_titles(acc.titled_sessions);
        let last_active_at = acc.last_active_dt.map(|dt| dt.to_rfc3339());
        let suggested_status = compute_suggested_status(acc.session_count, acc.last_active_dt, now);
        // Never invent a fake bucket for undated sessions; only real session dates populate daily_counts
        let daily_counts = acc.daily_counts;
        let daily_client_counts = acc.daily_client_counts;

        let recent_activity_7d: Vec<i64> = day_keys_7d
            .iter()
            .map(|k| daily_counts.get(k).copied().unwrap_or(0))
            .collect();
        let recent_activity_14d: Vec<i64> = day_keys_14d
            .iter()
            .map(|k| daily_counts.get(k).copied().unwrap_or(0))
            .collect();

        let name = extract_project_name(acc.explicit_name.as_deref(), &acc.display_path);

        let dto = DiscoveredProjectDto {
            name,
            root_path: acc.display_path,
            canonical_path: canon.clone(),
            sources,
            session_count: acc.session_count,
            recent_titles,
            last_active_at,
            exists_on_disk,
            already_tracked,
            tracked_project_id,
            suggested_status,
            recent_activity_7d,
            recent_activity_dates_7d: day_labels_7d.clone(),
            recent_activity_14d,
            recent_activity_dates_14d: day_keys_14d.clone(),
        };

        let mut client_session_counts: BTreeMap<String, i64> = BTreeMap::new();
        for (cs, _) in &acc.seen_sessions {
            if !include_legacy && *cs == ClientSource::Cindy {
                continue;
            }
            *client_session_counts
                .entry(cs.as_str().to_string())
                .or_insert(0) += 1;
        }

        items_by_canon.insert(
            canon,
            DiscoveredInternal {
                dto: dto.clone(),
                daily_counts,
                daily_client_counts,
                client_session_counts,
            },
        );
        projects.push(dto);
    }

    projects.sort_by(|a, b| {
        a.already_tracked
            .cmp(&b.already_tracked)
            .then_with(|| b.exists_on_disk.cmp(&a.exists_on_disk))
            .then_with(|| b.last_active_at.cmp(&a.last_active_at))
            .then_with(|| b.session_count.cmp(&a.session_count))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let total_discovered = projects.len();
    let already_tracked_count = projects.iter().filter(|p| p.already_tracked).count();
    let new_count = total_discovered.saturating_sub(already_tracked_count);

    let mut scanned_clients = vec![
        ClientScanSummaryDto {
            client: ClientSource::Antigravity,
            available: ag_available,
            discovered_count: per_client_counts
                .get(&ClientSource::Antigravity)
                .copied()
                .unwrap_or(0),
        },
        ClientScanSummaryDto {
            client: ClientSource::Codex,
            available: codex_available,
            discovered_count: per_client_counts
                .get(&ClientSource::Codex)
                .copied()
                .unwrap_or(0),
        },
    ];
    if include_legacy {
        scanned_clients.push(ClientScanSummaryDto {
            client: ClientSource::Cindy,
            available: cindy_available,
            discovered_count: per_client_counts
                .get(&ClientSource::Cindy)
                .copied()
                .unwrap_or(0),
        });
    }
    scanned_clients.push(ClientScanSummaryDto {
        client: ClientSource::Claude,
        available: claude_available,
        discovered_count: per_client_counts
            .get(&ClientSource::Claude)
            .copied()
            .unwrap_or(0),
    });
    if !include_legacy || t3_available {
        scanned_clients.push(ClientScanSummaryDto {
            client: ClientSource::T3,
            available: t3_available,
            discovered_count: per_client_counts
                .get(&ClientSource::T3)
                .copied()
                .unwrap_or(0),
        });
    }

    Ok(DiscoveryBundle {
        result: ProjectDiscoveryResult {
            projects,
            total_discovered,
            new_count,
            already_tracked_count,
            scanned_clients,
            scanned_at: now.to_rfc3339(),
        },
        items_by_canon,
    })
}

pub fn compute_suggested_status(
    session_count: i64,
    last_active_dt: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> ProjectStatus {
    if session_count <= 0 {
        return ProjectStatus::Incubating;
    }
    match last_active_dt {
        Some(dt) => {
            let days = (now - dt).num_days().max(0);
            if days <= 7 {
                ProjectStatus::InProgress
            } else if days > 14 {
                ProjectStatus::Paused
            } else {
                ProjectStatus::InProgress
            }
        }
        None => ProjectStatus::Incubating,
    }
}

fn load_tracked_projects(conn: &Connection) -> WpResult<HashMap<String, String>> {
    let mut map = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, canonical_path
         FROM projects
         WHERE canonical_path IS NOT NULL AND canonical_path != '' AND status != 'archived'",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, canon) = row?;
        map.insert(canon, id);
    }
    Ok(map)
}

pub(crate) fn last_n_day_keys(now: DateTime<Utc>, days: usize) -> Vec<String> {
    let today = now.date_naive();
    let span = days.saturating_sub(1) as i64;
    (0..days)
        .map(|offset| {
            let day = today - Duration::days(span - offset as i64);
            day.format("%Y-%m-%d").to_string()
        })
        .collect()
}

fn record_project(
    acc_map: &mut HashMap<String, ProjectAccum>,
    raw_path: &str,
    client: ClientSource,
    explicit_name: Option<&str>,
    updated_at: Option<DateTime<Utc>>,
    filter_temp_subdirs: bool,
) -> Option<String> {
    let display = clean_display_path(raw_path);
    if display.is_empty() {
        return None;
    }

    let (canon, cached_preferred) = DISCOVERY_PATH_CACHE
        .with(|cell| {
            if let Some(ref map) = *cell.borrow() {
                if let Some((c, pref)) = map.get(&display) {
                    return Some((c.clone(), pref.clone()));
                }
            }
            None
        })
        .unwrap_or_else(|| {
            let c = normalize_path_key(&display);
            let pref = if c.is_empty() || is_noise_path(&c, filter_temp_subdirs) {
                None
            } else {
                Some(resolve_preferred_display_path(&display))
            };
            DISCOVERY_PATH_CACHE.with(|cell| {
                if let Some(ref mut map) = *cell.borrow_mut() {
                    map.insert(display.clone(), (c.clone(), pref.clone()));
                }
            });
            (c, pref)
        });

    if canon.is_empty() || is_noise_path(&canon, filter_temp_subdirs) {
        return None;
    }

    let preferred_display =
        cached_preferred.unwrap_or_else(|| resolve_preferred_display_path(&display));
    let entry = acc_map
        .entry(canon.clone())
        .or_insert_with(|| ProjectAccum {
            display_path: preferred_display.clone(),
            ..Default::default()
        });

    if should_prefer_display(&preferred_display, &entry.display_path) {
        entry.display_path = preferred_display;
    }
    entry.sources.insert(client);

    if let Some(name) = explicit_name.and_then(clean_explicit_name) {
        if entry.explicit_name.is_none() {
            entry.explicit_name = Some(name);
        }
    }
    if let Some(dt) = updated_at {
        if entry.last_active_dt.is_none_or(|cur| dt > cur) {
            entry.last_active_dt = Some(dt);
        }
    }
    Some(canon)
}

fn record_session(
    acc_map: &mut HashMap<String, ProjectAccum>,
    raw_path: &str,
    client: ClientSource,
    session_id: &str,
    title: Option<&str>,
    ts_dt: Option<DateTime<Utc>>,
    filter_temp_subdirs: bool,
) {
    let Some(canon) = record_project(acc_map, raw_path, client, None, ts_dt, filter_temp_subdirs)
    else {
        return;
    };
    let Some(entry) = acc_map.get_mut(&canon) else {
        return;
    };

    let sid = if session_id.trim().is_empty() {
        format!("anon-{}", entry.seen_sessions.len())
    } else {
        session_id.trim().to_string()
    };

    if entry.seen_sessions.insert((client, sid)) {
        entry.session_count += 1;
        if let Some(dt) = ts_dt {
            let day = dt.format("%Y-%m-%d").to_string();
            *entry.daily_counts.entry(day.clone()).or_insert(0) += 1;
            *entry
                .daily_client_counts
                .entry(day)
                .or_default()
                .entry(client.as_str().to_string())
                .or_insert(0) += 1;
        }
        if let Some(clean_title) = title.and_then(clean_session_title) {
            let sort_key = ts_dt
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| "0000-00-00T00:00:00Z".to_string());
            entry.titled_sessions.push((sort_key, clean_title));
        }
    }
}

// --- 1. Antigravity Scanner ---

fn scan_antigravity(
    roots: &ResolvedClientRoots,
    custom_clients: &[crate::dto::workflows::CustomClientEntry],
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> bool {
    let mut available = false;
    let mut project_id_to_path: HashMap<String, String> = HashMap::new();

    if let Some(ref gemini_root) = roots.gemini_root {
        if gemini_root.is_dir() {
            available = true;
            let projects_dir = gemini_root.join("config").join("projects");
            if projects_dir.is_dir() {
                if let Ok(rd) = std::fs::read_dir(&projects_dir) {
                    for entry in rd.flatten() {
                        let path = entry.path();
                        if !path.is_file()
                            || path.extension().and_then(|e| e.to_str()) != Some("json")
                        {
                            continue;
                        }
                        if path.metadata().is_ok_and(|m| m.len() > MAX_JSON_FILE_BYTES) {
                            continue;
                        }
                        let Ok(raw) = std::fs::read_to_string(&path) else {
                            continue;
                        };
                        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                            continue;
                        };
                        if val.get("sidecar").is_some_and(|v| !v.is_null()) {
                            continue;
                        }
                        let proj_id = val.get("id").and_then(Value::as_str).unwrap_or("");
                        if proj_id == "outside-of-project" {
                            continue;
                        }
                        let name = val.get("name").and_then(Value::as_str);
                        let updated_at = val
                            .get("updatedAt")
                            .or_else(|| val.get("updated_at"))
                            .and_then(parse_json_timestamp);

                        let uris = extract_antigravity_folder_uris(&val);
                        for uri in uris {
                            let decoded = decode_file_uri(&uri);
                            if let Some(_canon) = record_project(
                                acc_map,
                                &decoded,
                                ClientSource::Antigravity,
                                name,
                                updated_at,
                                filter_temp_subdirs,
                            ) {
                                if !proj_id.is_empty() {
                                    project_id_to_path
                                        .entry(proj_id.to_string())
                                        .or_insert_with(|| decoded.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut ag_dirs: Vec<PathBuf> = Vec::new();
    if let Some(ref ag_root) = roots.antigravity_root {
        ag_dirs.push(ag_root.clone());
    }
    for extra in crate::client_registry::resolve_antigravity_extra_roots(roots, custom_clients) {
        ag_dirs.push(extra);
    }
    for ag_root in ag_dirs {
        if ag_root.is_dir() {
            available = true;
            let db_path = ag_root.join("conversation_summaries.db");
            let brain_dir = ag_root.join("brain");
            if db_path.is_file() {
                let _ = scan_antigravity_db(
                    &db_path,
                    Some(&brain_dir),
                    &project_id_to_path,
                    filter_temp_subdirs,
                    acc_map,
                );
            }
        }
    }

    available
}

fn extract_antigravity_folder_uris(val: &Value) -> Vec<String> {
    let mut uris = Vec::new();
    let Some(resources) = val
        .get("projectResources")
        .and_then(|pr| pr.get("resources"))
        .and_then(Value::as_array)
    else {
        return uris;
    };
    for res in resources {
        if let Some(uri) = res.get("folderUri").and_then(Value::as_str) {
            if !uri.trim().is_empty() {
                uris.push(uri.trim().to_string());
            }
        }
        if let Some(uri) = res
            .get("gitFolder")
            .and_then(|gf| gf.get("folderUri"))
            .and_then(Value::as_str)
        {
            if !uri.trim().is_empty() {
                uris.push(uri.trim().to_string());
            }
        }
    }
    uris
}

fn scan_antigravity_db(
    db_path: &Path,
    brain_dir: Option<&Path>,
    project_id_to_path: &HashMap<String, String>,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> WpResult<()> {
    let conn = open_sqlite_readonly(db_path)?;
    if !sqlite_has_table(&conn, "conversation_summaries") {
        return Ok(());
    }
    let cols = sqlite_table_columns(&conn, "conversation_summaries");
    if !cols.contains("conversation_id") {
        return Ok(());
    }

    let sel_title = if cols.contains("title") {
        "CAST(COALESCE(title, '') AS TEXT)"
    } else {
        "''"
    };
    let sel_mtime = if cols.contains("last_modified_time") {
        "CAST(COALESCE(last_modified_time, '') AS TEXT)"
    } else {
        "''"
    };
    let sel_uris = if cols.contains("workspace_uris") {
        "CAST(COALESCE(workspace_uris, '') AS TEXT)"
    } else {
        "''"
    };
    let sel_proj_id = if cols.contains("project_id") {
        "CAST(COALESCE(project_id, '') AS TEXT)"
    } else {
        "''"
    };
    let where_clause = if cols.contains("parent_conversation_id") {
        "WHERE COALESCE(parent_conversation_id, '') = ''"
    } else {
        ""
    };

    let sql = format!(
        "SELECT CAST(conversation_id AS TEXT), {sel_title}, {sel_mtime}, {sel_uris}, {sel_proj_id}
         FROM conversation_summaries {where_clause}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;

    for row in rows.flatten() {
        let (conv_id, title, raw_mtime, raw_uris, proj_id) = row;
        let ts_dt = parse_flexible_timestamp(&raw_mtime)
            .or_else(|| brain_dir.and_then(|bd| file_mtime_utc(&bd.join(&conv_id))));
        let mut paths = decode_all_workspace_uris(&raw_uris);
        if paths.is_empty() && !proj_id.is_empty() {
            if let Some(mapped) = project_id_to_path.get(&proj_id) {
                paths.push(mapped.clone());
            }
        }
        for p in paths {
            record_session(
                acc_map,
                &p,
                ClientSource::Antigravity,
                &conv_id,
                Some(&title),
                ts_dt,
                filter_temp_subdirs,
            );
        }
    }
    Ok(())
}

// --- 2. Codex Scanner ---

fn scan_codex(
    roots: &ResolvedClientRoots,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> bool {
    let Some(ref codex_home) = roots.codex_home else {
        return false;
    };
    if !codex_home.is_dir() {
        return false;
    }

    let found_sqlite_threads = scan_codex_state_sqlites(
        codex_home,
        ClientSource::Codex,
        filter_temp_subdirs,
        acc_map,
    );
    scan_codex_global_state(
        codex_home,
        ClientSource::Codex,
        filter_temp_subdirs,
        acc_map,
    );
    scan_codex_config_toml(
        codex_home,
        ClientSource::Codex,
        filter_temp_subdirs,
        acc_map,
    );

    if !found_sqlite_threads {
        scan_codex_rollout_dirs(
            codex_home,
            ClientSource::Codex,
            filter_temp_subdirs,
            acc_map,
        );
    }

    true
}

fn scan_codex_state_sqlites(
    codex_home: &Path,
    client: ClientSource,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> bool {
    let mut state_dbs: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(codex_home) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if fname.starts_with("state_") && fname.ends_with(".sqlite") {
                state_dbs.push(p);
            }
        }
    }
    // Sort descending so highest state version (e.g. state_5.sqlite) is processed first
    state_dbs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));

    let mut saw_threads = false;
    for db_path in state_dbs {
        if let Ok(had_threads) =
            scan_single_codex_state_db(&db_path, client, filter_temp_subdirs, acc_map)
        {
            if had_threads {
                saw_threads = true;
            }
        }
    }
    saw_threads
}

fn scan_single_codex_state_db(
    db_path: &Path,
    client: ClientSource,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> WpResult<bool> {
    let conn = open_sqlite_readonly(db_path)?;
    let mut project_id_to_path: HashMap<String, String> = HashMap::new();

    if sqlite_has_table(&conn, "projects") && sqlite_has_table(&conn, "project_roots") {
        let p_cols = sqlite_table_columns(&conn, "projects");
        let sel_name = if p_cols.contains("name") {
            "CAST(COALESCE(p.name, '') AS TEXT)"
        } else {
            "''"
        };
        let sel_upd = if p_cols.contains("updated_at_ms") {
            "CAST(COALESCE(p.updated_at_ms, '') AS TEXT)"
        } else if p_cols.contains("updated_at") {
            "CAST(COALESCE(p.updated_at, '') AS TEXT)"
        } else {
            "''"
        };
        let sql = format!(
            "SELECT CAST(p.id AS TEXT), {sel_name}, {sel_upd}, CAST(r.path AS TEXT)
             FROM projects p
             JOIN project_roots r ON p.id = r.project_id
             WHERE r.path IS NOT NULL AND r.path != ''"
        );
        if let Ok(mut stmt) = conn.prepare(&sql) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (pid, name, upd, path) = row;
                    let ts_dt = parse_flexible_timestamp(&upd);
                    if record_project(
                        acc_map,
                        &path,
                        client,
                        Some(&name),
                        ts_dt,
                        filter_temp_subdirs,
                    )
                    .is_some()
                    {
                        project_id_to_path.entry(pid).or_insert(path);
                    }
                }
            }
        }
    }

    let mut thread_rows_seen = false;
    if sqlite_has_table(&conn, "threads") {
        let t_cols = sqlite_table_columns(&conn, "threads");
        if t_cols.contains("id") && (t_cols.contains("cwd") || t_cols.contains("project_id")) {
            let sel_cwd = if t_cols.contains("cwd") {
                "CAST(COALESCE(cwd, '') AS TEXT)"
            } else {
                "''"
            };
            let sel_name = if t_cols.contains("name") {
                "CAST(COALESCE(name, '') AS TEXT)"
            } else {
                "''"
            };
            let sel_title = if t_cols.contains("title") {
                "CAST(COALESCE(title, '') AS TEXT)"
            } else {
                "''"
            };
            let sel_upd = if t_cols.contains("updated_at_ms") {
                "CAST(COALESCE(updated_at_ms, updated_at, created_at, '') AS TEXT)"
            } else if t_cols.contains("updated_at") {
                "CAST(COALESCE(updated_at, '') AS TEXT)"
            } else if t_cols.contains("created_at") {
                "CAST(COALESCE(created_at, '') AS TEXT)"
            } else {
                "''"
            };
            let sel_proj_id = if t_cols.contains("project_id") {
                "CAST(COALESCE(project_id, '') AS TEXT)"
            } else {
                "''"
            };

            let sql = format!(
                "SELECT CAST(id AS TEXT), {sel_cwd}, {sel_name}, {sel_title}, {sel_upd}, {sel_proj_id}
                 FROM threads"
            );
            if let Ok(mut stmt) = conn.prepare(&sql) {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                }) {
                    for row in rows.flatten() {
                        thread_rows_seen = true;
                        let (tid, cwd, name, title, upd, pid) = row;
                        let effective_path = if !cwd.trim().is_empty() {
                            Some(cwd)
                        } else if !pid.is_empty() {
                            project_id_to_path.get(&pid).cloned()
                        } else {
                            None
                        };
                        let Some(path) = effective_path else {
                            continue;
                        };
                        let chosen_title = if !name.trim().is_empty() { name } else { title };
                        let ts_dt = parse_flexible_timestamp(&upd);
                        record_session(
                            acc_map,
                            &path,
                            client,
                            &tid,
                            Some(&chosen_title),
                            ts_dt,
                            filter_temp_subdirs,
                        );
                    }
                }
            }
        }
    }

    Ok(thread_rows_seen)
}

fn scan_codex_global_state(
    codex_home: &Path,
    client: ClientSource,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) {
    let gs_path = codex_home.join(".codex-global-state.json");
    if !gs_path.is_file()
        || gs_path
            .metadata()
            .is_ok_and(|m| m.len() > MAX_JSON_FILE_BYTES)
    {
        return;
    }
    let Ok(raw) = std::fs::read_to_string(&gs_path) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return;
    };

    // 1. Modern Codex Desktop `local-projects` map
    if let Some(local_projects) = val.get("local-projects").and_then(Value::as_object) {
        for proj in local_projects.values() {
            let name = proj.get("name").and_then(Value::as_str);
            let ts_dt = proj
                .get("updatedAt")
                .or_else(|| proj.get("createdAt"))
                .and_then(parse_json_timestamp);
            if let Some(paths) = proj.get("rootPaths").and_then(Value::as_array) {
                for p in paths.iter().filter_map(Value::as_str) {
                    record_project(acc_map, p, client, name, ts_dt, filter_temp_subdirs);
                }
            }
        }
    }

    // 2. Legacy/Electron workspace root lists + labels
    let labels = val
        .get("electron-workspace-root-labels")
        .and_then(Value::as_object);
    for key in ["electron-saved-workspace-roots", "active-workspace-roots"] {
        if let Some(arr) = val.get(key).and_then(Value::as_array) {
            for p in arr.iter().filter_map(Value::as_str) {
                let label = labels.and_then(|m| m.get(p)).and_then(Value::as_str);
                record_project(acc_map, p, client, label, None, filter_temp_subdirs);
            }
        }
    }
}

fn scan_codex_config_toml(
    codex_home: &Path,
    client: ClientSource,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) {
    let cfg_path = codex_home.join("config.toml");
    if !cfg_path.is_file()
        || cfg_path
            .metadata()
            .is_ok_and(|m| m.len() > MAX_JSON_FILE_BYTES)
    {
        return;
    }
    let Ok(raw) = std::fs::read_to_string(&cfg_path) else {
        return;
    };
    let Ok(val) = toml::from_str::<toml::Value>(&raw) else {
        return;
    };
    if let Some(projects) = val.get("projects").and_then(toml::Value::as_table) {
        for proj_path in projects.keys() {
            record_project(acc_map, proj_path, client, None, None, filter_temp_subdirs);
        }
    }
}

fn scan_codex_rollout_dirs(
    codex_home: &Path,
    client: ClientSource,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) {
    let idx_map = load_codex_session_index_titles(codex_home);
    let dirs = [
        codex_home.join("sessions"),
        codex_home.join("archived_sessions"),
    ];
    for dir in &dirs {
        if !dir.is_dir() {
            continue;
        }
        for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let is_zst = fname.ends_with(".jsonl.zst");
            let is_jsonl = !is_zst && fname.ends_with(".jsonl");
            if !is_zst && !is_jsonl {
                continue;
            }

            let probe = if is_zst {
                probe_codex_zst_file(path)
            } else {
                probe_codex_jsonl_file(path)
            };
            let Some(probe) = probe else {
                continue;
            };
            let idx_entry = idx_map.get(&probe.session_id);
            let title = idx_entry
                .and_then(|(t, _)| t.as_deref())
                .or(probe.title.as_deref());
            let ts_dt = probe
                .timestamp
                .or_else(|| parse_rollout_filename_timestamp(fname))
                .or_else(|| {
                    idx_entry
                        .and_then(|(_, u)| u.as_deref())
                        .and_then(parse_flexible_timestamp)
                })
                .or_else(|| file_mtime_utc(path));
            record_session(
                acc_map,
                &probe.cwd,
                client,
                &probe.session_id,
                title,
                ts_dt,
                filter_temp_subdirs,
            );
        }
    }
}

fn load_codex_session_index_titles(
    codex_home: &Path,
) -> HashMap<String, (Option<String>, Option<String>)> {
    let mut map = HashMap::new();
    let idx_path = codex_home.join("session_index.jsonl");
    let Ok(file) = File::open(&idx_path) else {
        return map;
    };
    let mut reader = BufReader::new(file);
    loop {
        match read_bounded_line(&mut reader, MAX_LINE_BYTES) {
            Ok(BoundedLine::Eof) | Err(_) => break,
            Ok(BoundedLine::Oversized) => continue,
            Ok(BoundedLine::Line(line)) => {
                let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
                    continue;
                };
                if let Some(id) = val.get("id").and_then(Value::as_str) {
                    let tn = val
                        .get("thread_name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    let upd = val
                        .get("updated_at")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    map.insert(id.to_string(), (tn, upd));
                }
            }
        }
    }
    map
}

fn probe_codex_jsonl_file(path: &Path) -> Option<SessionProbe> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    probe_codex_reader(&mut reader, path)
}

fn probe_codex_zst_file(path: &Path) -> Option<SessionProbe> {
    let file = File::open(path).ok()?;
    let mut outer = BufReader::new(file);
    let mut decoder = ruzstd::decoding::StreamingDecoder::new(&mut outer).ok()?;
    let mut reader = BufReader::new(&mut decoder);
    probe_codex_reader(&mut reader, path)
}

fn probe_codex_reader<R: BufRead>(reader: &mut R, path: &Path) -> Option<SessionProbe> {
    let mut cwd: Option<String> = None;
    let mut sid: Option<String> = None;
    let mut title: Option<String> = None;
    let mut latest_ts: Option<DateTime<Utc>> = None;

    for _ in 0..MAX_JSONL_PROBE_LINES {
        match read_bounded_line(reader, MAX_LINE_BYTES) {
            Ok(BoundedLine::Eof) | Err(_) => break,
            Ok(BoundedLine::Oversized) => continue,
            Ok(BoundedLine::Line(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if let Some(dt) = val.get("timestamp").and_then(parse_json_timestamp) {
                    if latest_ts.is_none_or(|cur| dt > cur) {
                        latest_ts = Some(dt);
                    }
                }
                let rtype = val.get("type").and_then(Value::as_str).unwrap_or("");
                let payload = val.get("payload").unwrap_or(&Value::Null);
                match rtype {
                    "session_meta" => {
                        if sid.is_none() {
                            sid = payload
                                .get("id")
                                .or_else(|| payload.get("session_id"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned);
                        }
                        if cwd.is_none() {
                            cwd = payload
                                .get("cwd")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned);
                        }
                    }
                    "turn_context" => {
                        if cwd.is_none() {
                            cwd = payload
                                .get("cwd")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned);
                        }
                    }
                    "response_item"
                        if title.is_none()
                            && payload.get("role").and_then(Value::as_str) == Some("user") =>
                    {
                        title = extract_text_snippet(payload.get("content"));
                    }
                    "event_msg"
                        if title.is_none()
                            && payload.get("type").and_then(Value::as_str)
                                == Some("user_message") =>
                    {
                        if let Some(msg) = payload
                            .get("message")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            let (_, clean) = crate::sessions::split_injected_instructions(msg);
                            if !clean.is_empty() {
                                title = Some(clean);
                            }
                        }
                    }
                    _ => {}
                }
                if cwd.is_some() && sid.is_some() && title.is_some() {
                    break;
                }
            }
        }
    }

    let cwd = cwd?;
    let fallback_sid = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();
    Some(SessionProbe {
        cwd,
        session_id: sid.unwrap_or(fallback_sid),
        title,
        timestamp: latest_ts,
    })
}

// --- 3. Cindy & CindyGlobal Scanner ---

fn scan_cindy_all(
    roots: &ResolvedClientRoots,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> bool {
    let mut any_available = false;
    for configured in [&roots.cindy_home, &roots.cindy_global_home]
        .into_iter()
        .flatten()
    {
        if scan_single_cindy_root(configured, filter_temp_subdirs, acc_map) {
            any_available = true;
        }
    }
    any_available
}

fn scan_single_cindy_root(
    configured: &Path,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> bool {
    let is_codex_home_leaf = configured
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("codex-home"));

    let (app_root, codex_home_dir): (Option<PathBuf>, PathBuf) = if is_codex_home_leaf {
        (
            configured.parent().map(Path::to_path_buf),
            configured.to_path_buf(),
        )
    } else {
        let nested = configured.join("codex-home");
        let ch = if nested.is_dir() {
            nested
        } else {
            configured.to_path_buf()
        };
        (Some(configured.to_path_buf()), ch)
    };

    let app_exists = app_root.as_ref().is_some_and(|p| p.is_dir());
    let ch_exists = codex_home_dir.is_dir();
    if !app_exists && !ch_exists {
        return false;
    }

    let mut saw_db_sessions = false;
    if let Some(ref root) = app_root {
        if root.is_dir() {
            // 1. Scan all cindy-*.db files (cindy-local-v1.db, cindy-<owner>.db)
            if let Ok(rd) = std::fs::read_dir(root) {
                let mut dbs: Vec<PathBuf> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && is_cindy_main_db(p))
                    .collect();
                dbs.sort();
                for db_path in dbs {
                    if let Ok(had_sess) = scan_cindy_db(&db_path, filter_temp_subdirs, acc_map) {
                        if had_sess {
                            saw_db_sessions = true;
                        }
                    }
                }
            }
            // 2. Scan worktrees.json
            scan_cindy_worktrees(&root.join("worktrees.json"), filter_temp_subdirs, acc_map);
        }
    }

    if ch_exists {
        scan_codex_config_toml(
            &codex_home_dir,
            ClientSource::Cindy,
            filter_temp_subdirs,
            acc_map,
        );
        let saw_state_threads = scan_codex_state_sqlites(
            &codex_home_dir,
            ClientSource::Cindy,
            filter_temp_subdirs,
            acc_map,
        );
        if !saw_db_sessions && !saw_state_threads {
            scan_codex_rollout_dirs(
                &codex_home_dir,
                ClientSource::Cindy,
                filter_temp_subdirs,
                acc_map,
            );
        }
    }

    true
}

fn is_cindy_main_db(path: &Path) -> bool {
    let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = fname.to_ascii_lowercase();
    lower.starts_with("cindy-")
        && lower.ends_with(".db")
        && !lower.contains(".lock.")
        && !lower.contains("mutation-lock")
        && !lower.contains(".bak.")
}

fn scan_cindy_db(
    db_path: &Path,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> WpResult<bool> {
    let conn = open_sqlite_readonly(db_path)?;

    // Optional project aliases (local:<path> -> alias)
    let mut aliases: HashMap<String, String> = HashMap::new();
    if sqlite_has_table(&conn, "project_aliases") {
        let cols = sqlite_table_columns(&conn, "project_aliases");
        if cols.contains("project_key") && cols.contains("alias") {
            if let Ok(mut stmt) = conn.prepare(
                "SELECT CAST(project_key AS TEXT), CAST(alias AS TEXT) FROM project_aliases",
            ) {
                if let Ok(rows) =
                    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                {
                    for (key, alias) in rows.flatten() {
                        let raw_p = key.strip_prefix("local:").unwrap_or(&key);
                        let canon = normalize_path_key(&clean_display_path(raw_p));
                        if !canon.is_empty() && !alias.trim().is_empty() {
                            aliases.insert(canon, alias.trim().to_string());
                        }
                    }
                }
            }
        }
    }

    if sqlite_has_table(&conn, "recent_workdirs") {
        let cols = sqlite_table_columns(&conn, "recent_workdirs");
        if cols.contains("path") {
            let sel_ts = if cols.contains("last_used_at") {
                "CAST(COALESCE(last_used_at, '') AS TEXT)"
            } else {
                "''"
            };
            let sql = format!("SELECT CAST(path AS TEXT), {sel_ts} FROM recent_workdirs");
            if let Ok(mut stmt) = conn.prepare(&sql) {
                if let Ok(rows) =
                    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                {
                    for (path, ts) in rows.flatten() {
                        let canon_probe = normalize_path_key(&clean_display_path(&path));
                        let alias = aliases.get(&canon_probe).map(String::as_str);
                        record_project(
                            acc_map,
                            &path,
                            ClientSource::Cindy,
                            alias,
                            parse_flexible_timestamp(&ts),
                            filter_temp_subdirs,
                        );
                    }
                }
            }
        }
    }

    if sqlite_has_table(&conn, "project_automation_consents") {
        let cols = sqlite_table_columns(&conn, "project_automation_consents");
        if cols.contains("working_dir") {
            let sel_ts = if cols.contains("consented_at") {
                "CAST(COALESCE(consented_at, '') AS TEXT)"
            } else {
                "''"
            };
            let sql = format!(
                "SELECT CAST(working_dir AS TEXT), {sel_ts} FROM project_automation_consents"
            );
            if let Ok(mut stmt) = conn.prepare(&sql) {
                if let Ok(rows) =
                    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                {
                    for (path, ts) in rows.flatten() {
                        record_project(
                            acc_map,
                            &path,
                            ClientSource::Cindy,
                            None,
                            parse_flexible_timestamp(&ts),
                            filter_temp_subdirs,
                        );
                    }
                }
            }
        }
    }

    let mut had_sessions = false;
    if sqlite_has_table(&conn, "sessions") {
        let cols = sqlite_table_columns(&conn, "sessions");
        if cols.contains("id") && cols.contains("working_dir") {
            let sel_title = if cols.contains("title") {
                "CAST(COALESCE(title, '') AS TEXT)"
            } else {
                "''"
            };
            let sel_ts = if cols.contains("updated_at") && cols.contains("created_at") {
                "CAST(COALESCE(updated_at, created_at, '') AS TEXT)"
            } else if cols.contains("updated_at") {
                "CAST(COALESCE(updated_at, '') AS TEXT)"
            } else if cols.contains("created_at") {
                "CAST(COALESCE(created_at, '') AS TEXT)"
            } else {
                "''"
            };
            let sql = format!(
                "SELECT CAST(id AS TEXT), {sel_title}, CAST(working_dir AS TEXT), {sel_ts}
                 FROM sessions
                 WHERE working_dir IS NOT NULL AND working_dir != ''"
            );
            if let Ok(mut stmt) = conn.prepare(&sql) {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                }) {
                    for (sid, title, workdir, ts) in rows.flatten() {
                        had_sessions = true;
                        record_session(
                            acc_map,
                            &workdir,
                            ClientSource::Cindy,
                            &sid,
                            Some(&title),
                            parse_flexible_timestamp(&ts),
                            filter_temp_subdirs,
                        );
                    }
                }
            }
        }
    }

    Ok(had_sessions)
}

fn scan_cindy_worktrees(
    wt_path: &Path,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) {
    if !wt_path.is_file()
        || wt_path
            .metadata()
            .is_ok_and(|m| m.len() > MAX_JSON_FILE_BYTES)
    {
        return;
    }
    let Ok(raw) = std::fs::read_to_string(wt_path) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    let Some(worktrees) = val.get("worktrees").and_then(Value::as_object) else {
        return;
    };
    for wt in worktrees.values() {
        let Some(base_repo) = wt
            .get("baseRepo")
            .or_else(|| wt.get("base_repo"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let created = wt
            .get("createdAt")
            .or_else(|| wt.get("created_at"))
            .and_then(parse_json_timestamp);
        record_project(
            acc_map,
            base_repo,
            ClientSource::Cindy,
            None,
            created,
            filter_temp_subdirs,
        );
    }
}

// --- 4. Claude Scanner ---

fn scan_claude(
    roots: &ResolvedClientRoots,
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> bool {
    let mut available = false;
    let mut known_roots: Vec<(String, String)> = Vec::new(); // (canonical_path, display_path)

    if let Some(ref claude_json) = roots.claude_json_path {
        if claude_json.is_file() {
            available = true;
            if claude_json
                .metadata()
                .is_ok_and(|m| m.len() <= MAX_JSON_FILE_BYTES)
            {
                if let Ok(raw) = std::fs::read_to_string(claude_json) {
                    if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                        if let Some(projects) = val.get("projects").and_then(Value::as_object) {
                            for proj_path in projects.keys() {
                                if let Some(canon) = record_project(
                                    acc_map,
                                    proj_path,
                                    ClientSource::Claude,
                                    None,
                                    None,
                                    filter_temp_subdirs,
                                ) {
                                    known_roots.push((canon, proj_path.clone()));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Sort longest canonical root first so nested subdirs roll up to the most specific known root
    known_roots.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    if let Some(ref claude_home) = roots.claude_home {
        if claude_home.is_dir() {
            available = true;
            let projects_dir = claude_home.join("projects");
            if projects_dir.is_dir() {
                for entry in WalkDir::new(&projects_dir)
                    .min_depth(2)
                    .max_depth(2)
                    .follow_links(false)
                    .into_iter()
                    .flatten()
                {
                    if !entry.file_type().is_file() {
                        continue;
                    }
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                        continue;
                    }
                    let Some(probe) = probe_claude_jsonl(path) else {
                        continue;
                    };
                    let cwd_canon = normalize_path_key(&clean_display_path(&probe.cwd));
                    let target_path = known_roots
                        .iter()
                        .find(|(root_canon, _)| path_starts_with_boundary(&cwd_canon, root_canon))
                        .map(|(_, disp)| disp.as_str())
                        .unwrap_or(&probe.cwd);

                    record_session(
                        acc_map,
                        target_path,
                        ClientSource::Claude,
                        &probe.session_id,
                        probe.title.as_deref(),
                        probe.timestamp.or_else(|| file_mtime_utc(path)),
                        filter_temp_subdirs,
                    );
                }
            }
        }
    }

    available
}

// --- 5. T3 Scanner ---

fn scan_t3(
    roots: &ResolvedClientRoots,
    custom_clients: &[crate::dto::workflows::CustomClientEntry],
    filter_temp_subdirs: bool,
    acc_map: &mut HashMap<String, ProjectAccum>,
) -> bool {
    let mut available = false;

    // 1. Scan modern T3 Code SQLite stores (e.g. ~/.t3/userdata/statev2.sqlite)
    let ud_candidates =
        crate::client_registry::resolve_t3_userdata_dirs(Path::new(""), roots, custom_clients);
    for ud in &ud_candidates {
        if !ud.is_dir() {
            continue;
        }
        for db_name in ["statev2.sqlite", "state.sqlite"] {
            let db_path = ud.join(db_name);
            if !db_path.is_file() {
                continue;
            }
            available = true;
            if let Ok(threads) =
                crate::client_registry::read_t3_threads_from_sqlite(&db_path, false)
            {
                for th in threads {
                    if let Some(ref ws) = th.workspace_path {
                        let ts_dt = parse_flexible_timestamp(&th.updated_at)
                            .or_else(|| parse_flexible_timestamp(&th.created_at));
                        record_session(
                            acc_map,
                            ws,
                            ClientSource::T3,
                            &th.thread_id,
                            Some(&th.title),
                            ts_dt,
                            filter_temp_subdirs,
                        );
                    }
                }
            }
        }
    }

    // 2. Legacy / explicit t3_export_dir/sessions/*.jsonl support
    if let Some(ref t3_dir) = roots.t3_export_dir {
        if t3_dir.is_dir() {
            available = true;
            let sessions_dir = t3_dir.join("sessions");
            if sessions_dir.is_dir() {
                for entry in WalkDir::new(&sessions_dir)
                    .max_depth(3)
                    .follow_links(false)
                    .into_iter()
                    .flatten()
                {
                    if !entry.file_type().is_file() {
                        continue;
                    }
                    let path = entry.path();
                    let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if !fname.ends_with(".jsonl") {
                        continue;
                    }
                    if let Some(probe) =
                        probe_codex_jsonl_file(path).or_else(|| probe_claude_jsonl(path))
                    {
                        let ts_dt = probe
                            .timestamp
                            .or_else(|| parse_rollout_filename_timestamp(fname))
                            .or_else(|| file_mtime_utc(path));
                        record_session(
                            acc_map,
                            &probe.cwd,
                            ClientSource::T3,
                            &probe.session_id,
                            probe.title.as_deref(),
                            ts_dt,
                            filter_temp_subdirs,
                        );
                    }
                }
            }
        }
    }

    available
}

fn probe_claude_jsonl(path: &Path) -> Option<SessionProbe> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);

    let mut cwd: Option<String> = None;
    let mut sid: Option<String> = None;
    let mut custom_title: Option<String> = None;
    let mut first_user: Option<String> = None;
    let mut latest_ts: Option<DateTime<Utc>> = None;

    for _ in 0..MAX_JSONL_PROBE_LINES {
        match read_bounded_line(&mut reader, MAX_LINE_BYTES) {
            Ok(BoundedLine::Eof) | Err(_) => break,
            Ok(BoundedLine::Oversized) => continue,
            Ok(BoundedLine::Line(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if let Some(dt) = val.get("timestamp").and_then(parse_json_timestamp) {
                    if latest_ts.is_none_or(|cur| dt > cur) {
                        latest_ts = Some(dt);
                    }
                }
                if cwd.is_none() {
                    cwd = val
                        .get("cwd")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                }
                if sid.is_none() {
                    sid = val
                        .get("sessionId")
                        .or_else(|| val.get("session_id"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                }
                let rtype = val.get("type").and_then(Value::as_str).unwrap_or("");
                match rtype {
                    "custom-title" => {
                        if let Some(ct) = val
                            .get("customTitle")
                            .or_else(|| val.get("custom_title"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            custom_title = Some(ct.to_string());
                        }
                    }
                    "ai-title" => {
                        if custom_title.is_none() {
                            if let Some(at) = val
                                .get("aiTitle")
                                .or_else(|| val.get("title"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                custom_title = Some(at.to_string());
                            }
                        }
                    }
                    "user" if first_user.is_none() => {
                        let is_meta = val.get("isMeta").and_then(Value::as_bool).unwrap_or(false);
                        if !is_meta {
                            first_user = extract_text_snippet(
                                val.get("message").and_then(|m| m.get("content")),
                            );
                        }
                    }
                    _ => {}
                }
                if cwd.is_some() && sid.is_some() && custom_title.is_some() && latest_ts.is_some() {
                    break;
                }
            }
        }
    }

    let cwd = cwd?;
    let fallback_sid = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("claude-session")
        .to_string();
    Some(SessionProbe {
        cwd,
        session_id: sid.unwrap_or(fallback_sid),
        title: custom_title.or(first_user),
        timestamp: latest_ts,
    })
}

// --- Shared Helpers ---

fn sqlite_has_table(conn: &Connection, table_name: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1",
        [table_name],
        |r| r.get::<_, i64>(0),
    )
    .is_ok_and(|cnt| cnt > 0)
}

fn sqlite_table_columns(conn: &Connection, table_name: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info(\"{}\")", table_name.replace('"', ""));
    if let Ok(mut stmt) = conn.prepare(&sql) {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) {
            for col in rows.flatten() {
                cols.insert(col);
            }
        }
    }
    cols
}

fn decode_all_workspace_uris(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed) {
        return arr
            .into_iter()
            .filter_map(|v| v.as_str().map(decode_file_uri))
            .filter(|s| !s.is_empty())
            .collect();
    }
    let single = decode_file_uri(trimmed);
    if single.is_empty() {
        Vec::new()
    } else {
        vec![single]
    }
}

pub(crate) fn clean_display_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let decoded = if trimmed.starts_with("file://") {
        decode_file_uri(trimmed)
    } else {
        trimmed.to_string()
    };
    let mut s = if let Some(rest) = decoded.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = decoded.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        decoded
    };

    if cfg!(windows) {
        s = s.replace('/', "\\");
        let bytes = s.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_lowercase() && bytes[1] == b':' {
            let upper = (bytes[0] as char).to_ascii_uppercase();
            s.replace_range(0..1, &upper.to_string());
        }
    }

    while s.len() > 1 && (s.ends_with('\\') || s.ends_with('/')) {
        if cfg!(windows) && s.len() == 3 && s.as_bytes()[1] == b':' {
            break;
        }
        s.pop();
    }
    s
}

fn resolve_preferred_display_path(display: &str) -> String {
    let p = Path::new(display);
    if p.is_dir() {
        if let Ok(canon) = std::fs::canonicalize(p) {
            return clean_display_path(&strip_verbatim_prefix(&canon));
        }
    }
    display.to_string()
}

fn should_prefer_display(candidate: &str, existing: &str) -> bool {
    let cand_upper = candidate.chars().filter(|c| c.is_ascii_uppercase()).count();
    let exist_upper = existing.chars().filter(|c| c.is_ascii_uppercase()).count();
    cand_upper > exist_upper
}

pub(crate) fn is_noise_path(canonical_lower: &str, filter_temp_subdirs: bool) -> bool {
    let p = canonical_lower.trim();
    if p.is_empty() || p == "/" || p == "\\" {
        return true;
    }

    let slash = p.replace('\\', "/").to_ascii_lowercase();

    // Bare Windows drive root like "c:" or "c:/"
    let b = slash.as_bytes();
    if b.len() <= 3 && b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return true;
    }

    // User home directory root itself (e.g. "c:/users/luo" or "/home/user" or "/users/user")
    let segments: Vec<&str> = slash.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() == 3
        && segments[0].ends_with(':')
        && segments[1].eq_ignore_ascii_case("users")
    {
        return true;
    }
    if segments.len() == 2
        && (segments[0].eq_ignore_ascii_case("home") || segments[0].eq_ignore_ascii_case("users"))
    {
        return true;
    }

    // OS system directories
    for prefix in [
        "c:/windows",
        "c:/program files",
        "c:/program files (x86)",
        "c:/programdata",
        "/etc",
        "/usr",
        "/bin",
        "/sbin",
        "/proc",
        "/sys",
        "/dev",
    ] {
        if slash == prefix || slash.starts_with(&format!("{prefix}/")) {
            return true;
        }
    }
    if slash.contains("/$recycle.bin") || slash.contains("/system volume information") {
        return true;
    }

    // Exact temp directories
    if slash == "/tmp"
        || slash == "/var/tmp"
        || slash.ends_with("/appdata/local/temp")
        || slash.ends_with("/temp")
    {
        return true;
    }
    if filter_temp_subdirs
        && (slash.contains("/appdata/local/temp/")
            || slash.contains("/local/temp/")
            || slash.contains("/windows/temp/")
            || slash.contains("/private/var/folders/")
            || slash.starts_with("/tmp/")
            || slash.starts_with("/var/tmp/"))
    {
        return true;
    }

    // Swarm worktrees nested under any `.../worktrees/[<uuid>/]swarm-*` directory
    if let Some(wt_idx) = segments.iter().position(|s| *s == "worktrees") {
        for seg in &segments[wt_idx + 1..] {
            if seg.starts_with("swarm-") {
                return true;
            }
        }
    }

    // Client internal workspaces, bots, dialogues, worktrees, app data, and config roots
    for marker in [
        "/appdata/roaming/cindy/",
        "/appdata/roaming/cindyglobal/",
        "/appdata/roaming/com.cpa.gui/",
        "/appdata/roaming/cli-proxy-api/",
        "/appdata/roaming/work-platform/",
        "/appdata/roaming/workplatform/",
        "/appdata/local/programs/",
        "/.cindy-worktrees/",
        "/.gemini/antigravity/worktrees/",
        "/antigravity/worktrees/",
        "/.git/worktrees/",
        "/.codex/worktrees/",
        "/.claude/worktrees/",
        "/.claude-worktrees/",
        "/.worktrees/",
        "/worktrees/swarm-",
        "/.system_generated/",
        "/.agents/",
        "/documents/codex/",
        "/.gemini/",
        "/.codex/",
        "/.claude/",
        "/.antigravity/",
        "/node_modules/",
        "/.git/",
        "/__pycache__/",
    ] {
        if slash.contains(marker) {
            return true;
        }
    }
    for tail in [
        "/appdata/roaming/cindy",
        "/appdata/roaming/cindyglobal",
        "/appdata/roaming/com.cpa.gui",
        "/appdata/roaming/cli-proxy-api",
        "/appdata/roaming/work-platform",
        "/appdata/roaming/workplatform",
        "/appdata/local/programs",
        "/.cindy-worktrees",
        "/.gemini/antigravity/worktrees",
        "/antigravity/worktrees",
        "/.git/worktrees",
        "/.codex/worktrees",
        "/.claude/worktrees",
        "/.claude-worktrees",
        "/.worktrees",
        "/.system_generated",
        "/.agents",
        "/documents/codex",
        "/.gemini",
        "/.codex",
        "/.claude",
        "/.antigravity",
        "/node_modules",
        "/.git",
        "/__pycache__",
    ] {
        if slash.ends_with(tail) {
            return true;
        }
    }

    false
}

fn is_ephemeral_temp_path(canonical_lower: &str) -> bool {
    let slash = canonical_lower.replace('\\', "/").to_ascii_lowercase();
    for seg in slash.split('/').filter(|s| !s.is_empty()) {
        if matches!(seg, "tmp" | "temp" | "scratch")
            || seg.starts_with(".tmp")
            || seg.starts_with("tmp-")
            || seg.starts_with("tmp_")
            || seg.starts_with("temp-")
            || seg.starts_with("temp_")
            || seg.starts_with("test-tmp")
        {
            return true;
        }
    }
    false
}

fn parse_json_timestamp(val: &Value) -> Option<DateTime<Utc>> {
    match val {
        Value::String(s) => parse_flexible_timestamp(s),
        Value::Number(n) => n
            .as_i64()
            .and_then(unix_number_to_utc)
            .or_else(|| n.as_f64().and_then(|f| unix_number_to_utc(f as i64))),
        _ => None,
    }
}

fn unix_number_to_utc(num: i64) -> Option<DateTime<Utc>> {
    if num <= 0 {
        return None;
    }
    if num > 10_000_000_000 {
        Utc.timestamp_millis_opt(num).single()
    } else {
        Utc.timestamp_opt(num, 0).single()
    }
}

pub(crate) fn parse_flexible_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(num) = trimmed.parse::<i64>() {
        return unix_number_to_utc(num);
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    // Handle Go/SQLite "2026-11-26 03:23:20.8740294+00:00"
    if trimmed.len() >= 19 && trimmed.as_bytes()[10] == b' ' {
        let mut iso = trimmed.to_string();
        iso.replace_range(10..11, "T");
        if let Ok(dt) = DateTime::parse_from_rfc3339(&iso) {
            return Some(dt.with_timezone(&Utc));
        }
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(Utc.from_utc_datetime(&naive));
        }
    }
    None
}

pub(crate) fn parse_rollout_filename_timestamp(fname: &str) -> Option<DateTime<Utc>> {
    let rest = fname.strip_prefix("rollout-").unwrap_or(fname);
    if rest.is_char_boundary(19) && rest[..19].is_ascii() {
        let head = &rest[..19];
        let b = head.as_bytes();
        if b[4] == b'-'
            && b[7] == b'-'
            && (b[10] == b'T' || b[10] == b'_' || b[10] == b'-')
            && (b[13] == b'-' || b[13] == b':')
            && (b[16] == b'-' || b[16] == b':')
        {
            let iso = format!(
                "{}T{}:{}:{}",
                &head[0..10],
                &head[11..13],
                &head[14..16],
                &head[17..19]
            );
            if let Ok(naive) = NaiveDateTime::parse_from_str(&iso, "%Y-%m-%dT%H:%M:%S") {
                return Some(Utc.from_utc_datetime(&naive));
            }
        }
    }
    if rest.is_char_boundary(10) && rest[..10].is_ascii() {
        if let Ok(date) = NaiveDate::parse_from_str(&rest[..10], "%Y-%m-%d") {
            if let Some(naive) = date.and_hms_opt(0, 0, 0) {
                return Some(Utc.from_utc_datetime(&naive));
            }
        }
    }
    None
}

fn file_mtime_utc(path: &Path) -> Option<DateTime<Utc>> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(DateTime::<Utc>::from)
}

fn extract_text_snippet(content: Option<&Value>) -> Option<String> {
    let content = content?;
    match content {
        Value::String(s) => {
            let (_, clean) = crate::sessions::split_injected_instructions(s);
            let t = clean.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
        Value::Array(items) => {
            for item in items {
                let itype = item.get("type").and_then(Value::as_str);
                if matches!(itype, Some("text" | "input_text") | None) {
                    if let Some(t) = item.get("text").and_then(Value::as_str) {
                        let (_, clean) = crate::sessions::split_injected_instructions(t);
                        let trimmed = clean.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn clean_session_title(raw: &str) -> Option<String> {
    let (_, clean_raw) = crate::sessions::split_injected_instructions(raw);
    let chosen = clean_raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !is_boilerplate_title_line(l))?;
    let collapsed = collapse_whitespace(chosen);
    if collapsed.is_empty() {
        return None;
    }
    let lower = collapsed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "new ccs" | "new chat" | "untitled" | "cindy" | "continue"
    ) {
        return None;
    }
    if Uuid::parse_str(&collapsed).is_ok() {
        return None;
    }
    Some(truncate_chars(&collapsed, MAX_RECENT_TITLE_CHARS))
}

fn is_boilerplate_title_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.starts_with("[ui language]")
        || lower.contains("system note appended each turn")
        || lower.starts_with("# files mentioned by the user")
        || lower.starts_with("# agents.md instructions")
        || lower.starts_with("<instructions")
        || lower.starts_with("<environment_context")
        || lower.starts_with("<user_instructions")
        || lower.starts_with("<system-reminder")
        || lower.starts_with("<system_reminder")
        || lower.starts_with("<local-command-caveat")
        || lower.starts_with("<permissions instructions")
        || lower.starts_with("<collaboration_mode")
        || lower.starts_with("<skills_instructions")
        || lower.starts_with("<app-context")
        || lower.starts_with("<turn_aborted")
        || lower.starts_with("begin_session_reference_data")
        || lower.starts_with("end_session_reference_data")
}

fn select_recent_titles(mut titled: Vec<(String, String)>) -> Vec<String> {
    titled.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (_, title) in titled {
        let key = title.to_lowercase();
        if seen.insert(key) {
            out.push(title);
            if out.len() >= MAX_RECENT_TITLES {
                break;
            }
        }
    }
    out
}

fn clean_explicit_name(raw: &str) -> Option<String> {
    let trimmed = collapse_whitespace(raw.trim());
    if trimmed.is_empty() {
        return None;
    }
    // Reject names that are actually raw filesystem paths like "d:\LUO\计时"
    if trimmed.contains('\\')
        || trimmed.contains('/')
        || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':')
    {
        return None;
    }
    if Uuid::parse_str(&trimmed).is_ok() {
        return None;
    }
    Some(truncate_chars(&trimmed, MAX_PROJECT_NAME_CHARS))
}

fn basename_fallback(display_path: &str) -> String {
    let name = Path::new(display_path)
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported Project");
    truncate_chars(name, MAX_PROJECT_NAME_CHARS)
}

fn extract_project_name(explicit_name: Option<&str>, display_path: &str) -> String {
    explicit_name
        .and_then(clean_explicit_name)
        .unwrap_or_else(|| basename_fallback(display_path))
}

fn sanitize_import_name(raw: &str) -> String {
    let collapsed = collapse_whitespace(raw.trim());
    if collapsed.is_empty() {
        "Imported Project".to_string()
    } else {
        truncate_chars(&collapsed, 190)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_noise_path_filters_worktrees_agent_internals_and_temp_dirs() {
        let always_noise = [
            "c:/users/demo/.gemini/antigravity/worktrees/4702ee34/swarm-core-features",
            "d:/custom/antigravity/worktrees/worker-1",
            "d:/repos/app/.git/worktrees/feat-branch",
            "d:/repos/app/.worktrees/feat-branch",
            "d:/repos/worktrees/swarm-ui-123",
            "d:/repos/worktrees/4702ee34-uuid/swarm-ecpa-vendor",
            "d:/repos/app/.system_generated/logs",
            "c:/users/demo/.agents/skills/my-skill",
            "c:/users/demo/appdata/roaming/com.cpa.gui",
            "c:/users/demo/appdata/roaming/com.cpa.gui/usage-records",
            "c:/users/demo/appdata/roaming/cli-proxy-api",
            "c:/users/demo/appdata/roaming/cli-proxy-api/config",
            "c:/users/demo/appdata/local/programs/cursor",
        ];
        for path in always_noise {
            assert!(is_noise_path(path, false), "noise(false): {path}");
            assert!(is_noise_path(path, true), "noise(true): {path}");
        }

        // Temp subdirs: preserved for isolated TempDir tests (false), filtered on live hosts (true)
        let temp_subdirs = [
            "c:/users/demo/appdata/local/temp/.tmpabc123/my-project",
            "/tmp/test-workspace/my-project",
            "/var/tmp/scratch-build",
            "/private/var/folders/ab/cd/t/scratch",
        ];
        for path in temp_subdirs {
            assert!(!is_noise_path(path, false), "test-safe: {path}");
            assert!(is_noise_path(path, true), "live-temp: {path}");
        }

        // Real user projects (including one with "swarm-" outside worktrees) MUST NOT be filtered
        for real in [
            "d:/projects/work-flow",
            "d:/projects/swarm-orchestrator",
            "/home/dev/repos/worktrees-demo",
        ] {
            assert!(!is_noise_path(real, false), "real(false): {real}");
            assert!(!is_noise_path(real, true), "real(true): {real}");
        }

        assert!(is_ephemeral_temp_path("d:/work/.tmp98a12/proj"));
        assert!(is_ephemeral_temp_path("d:/work/scratch/experiment"));
        assert!(!is_ephemeral_temp_path("d:/projects/work-flow"));
    }
}
