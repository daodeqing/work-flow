use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use chrono::{Duration, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use crate::client_registry::{
    find_builtin_meta, resolve_all_client_adapters, BUILTIN_CLIENT_CATALOG,
};
use crate::config::ResolvedClientRoots;
use crate::dto::analytics::{
    ClientActivityCount, DailyActivityPoint, DailyClientChatPoint, DynamicClientActivityDto,
    EnrichedGlobalAnalyticsDto, GlobalAnalyticsDto, ProjectAnalyticsDto, StatusCount,
};
use crate::dto::common::{ClientSource, ProjectStatus};
use crate::dto::projects::ListProjectsQuery;
use crate::error::WpResult;
use crate::project_discovery::{
    collect_live_14d_client_chats_with_custom, last_n_day_keys, parse_flexible_timestamp,
};
use crate::projects::{
    list_projects_raw, normalize_path_key, path_starts_with_boundary, resolve_project,
};

pub fn clamp_window_days(window_days: Option<u32>) -> u32 {
    window_days.unwrap_or(30).clamp(1, 365)
}

fn init_daily_buckets(window_days: u32) -> (String, BTreeMap<String, DailyActivityPoint>) {
    let today = Utc::now().date_naive();
    let start = today - Duration::days((window_days as i64) - 1);
    let mut map = BTreeMap::new();
    for offset in 0..window_days {
        let day = start + Duration::days(offset as i64);
        let key = day.format("%Y-%m-%d").to_string();
        map.insert(
            key.clone(),
            DailyActivityPoint {
                date: key,
                handoffs: 0,
                git_snapshots: 0,
                status_changes: 0,
                total: 0,
            },
        );
    }
    (start.format("%Y-%m-%d").to_string(), map)
}

pub fn project_analytics(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    window_days: Option<u32>,
) -> WpResult<ProjectAnalyticsDto> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let w = clamp_window_days(window_days);
    let (start_date, mut buckets) = init_daily_buckets(w);

    // Handoffs
    let mut stmt_h = conn.prepare(
        "SELECT substr(created_at, 1, 10) AS d, COUNT(*)
         FROM handoffs
         WHERE project_id = ?1 AND substr(created_at, 1, 10) >= ?2
         GROUP BY d",
    )?;
    let mut total_handoffs = 0u32;
    for row in stmt_h.query_map(params![project.id, start_date], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
    })? {
        let (d, cnt) = row?;
        if let Some(pt) = buckets.get_mut(&d) {
            pt.handoffs += cnt;
            pt.total += cnt;
            total_handoffs += cnt;
        }
    }

    // Git snapshots
    let mut stmt_g = conn.prepare(
        "SELECT substr(created_at, 1, 10) AS d, COUNT(*)
         FROM git_snapshots
         WHERE project_id = ?1 AND substr(created_at, 1, 10) >= ?2
         GROUP BY d",
    )?;
    let mut total_snapshots = 0u32;
    for row in stmt_g.query_map(params![project.id, start_date], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
    })? {
        let (d, cnt) = row?;
        if let Some(pt) = buckets.get_mut(&d) {
            pt.git_snapshots += cnt;
            pt.total += cnt;
            total_snapshots += cnt;
        }
    }

    // Status changes (excluding synthetic batch-import initial creation events)
    let mut stmt_s = conn.prepare(
        "SELECT substr(created_at, 1, 10) AS d, COUNT(*)
         FROM project_status_events
         WHERE project_id = ?1
           AND substr(created_at, 1, 10) >= ?2
           AND NOT (from_status IS NULL AND (COALESCE(note, '') = 'Project imported' OR project_id IN (SELECT project_id FROM project_discovery_meta)))
         GROUP BY d",
    )?;
    let mut total_status_changes = 0u32;
    for row in stmt_s.query_map(params![project.id, start_date], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
    })? {
        let (d, cnt) = row?;
        if let Some(pt) = buckets.get_mut(&d) {
            pt.status_changes += cnt;
            pt.total += cnt;
            total_status_changes += cnt;
        }
    }

    // Client distribution for this project (handoffs + deduplicated indexed/discovered sessions)
    let mut client_map: BTreeMap<&'static str, (u32, u32)> = BTreeMap::new();
    for cs in ClientSource::ALL {
        client_map.insert(cs.as_str(), (0, 0));
    }
    let mut stmt_c = conn.prepare(
        "SELECT client_source, COUNT(*)
         FROM handoffs
         WHERE project_id = ?1 AND substr(created_at, 1, 10) >= ?2
         GROUP BY client_source",
    )?;
    for row in stmt_c.query_map(params![project.id, start_date], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
    })? {
        let (cs_str, cnt) = row?;
        if let Some(cs) = ClientSource::from_db_str(&cs_str) {
            if let Some(entry) = client_map.get_mut(cs.as_str()) {
                entry.0 += cnt;
            }
        }
    }

    let mut indexed_by_client: HashMap<ClientSource, u32> = HashMap::new();
    let project_canon = project
        .local_path
        .as_deref()
        .map(normalize_path_key)
        .filter(|s| !s.is_empty());
    if let Some(ref p_canon) = project_canon {
        let mut stmt_ps = conn.prepare(
            "SELECT client, workspace_path
             FROM sessions
             WHERE workspace_path IS NOT NULL AND workspace_path != ''",
        )?;
        let mut ws_matches_cache: HashMap<String, bool> = HashMap::new();
        for row in
            stmt_ps.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (cs_str, ws_path) = row?;
            let matches = *ws_matches_cache.entry(ws_path).or_insert_with_key(|raw| {
                let ws_canon = normalize_path_key(raw);
                !ws_canon.is_empty() && path_starts_with_boundary(&ws_canon, p_canon)
            });
            if matches {
                if let Some(cs) = ClientSource::from_db_str(&cs_str) {
                    *indexed_by_client.entry(cs).or_insert(0) += 1;
                }
            }
        }
    }

    let discovered_by_client = conn
        .query_row(
            "SELECT session_count, client_sources_json, client_session_counts_json
             FROM project_discovery_meta
             WHERE project_id = ?1",
            [&project.id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
        .map(|(sess_cnt, sources_json, counts_json)| {
            parse_discovery_client_counts(&counts_json, &sources_json, sess_cnt)
        })
        .unwrap_or_default();

    for cs in ClientSource::ALL {
        let indexed = indexed_by_client.get(&cs).copied().unwrap_or(0);
        let discovered = discovered_by_client.get(&cs).copied().unwrap_or(0);
        if let Some(entry) = client_map.get_mut(cs.as_str()) {
            entry.1 = indexed.max(discovered);
        }
    }

    let client_distribution = ClientSource::ALL
        .iter()
        .map(|&cs| {
            let (h, s) = client_map.get(cs.as_str()).copied().unwrap_or((0, 0));
            ClientActivityCount {
                client_source: cs,
                handoffs: h,
                sessions: s,
                total: h + s,
            }
        })
        .collect();

    Ok(ProjectAnalyticsDto {
        project_id: project.id,
        slug: project.slug,
        window_days: w,
        total_handoffs,
        total_snapshots,
        total_status_changes,
        stale_days: project.stale_days,
        stalled: project.stalled,
        activity_series: buckets.into_values().collect(),
        client_distribution,
    })
}

pub fn global_analytics(
    conn: &Connection,
    stale_threshold_days: u32,
    window_days: Option<u32>,
) -> WpResult<GlobalAnalyticsDto> {
    Ok(global_analytics_with_roots(conn, stale_threshold_days, window_days, None, None)?.base)
}

pub fn global_analytics_with_roots(
    conn: &Connection,
    stale_threshold_days: u32,
    window_days: Option<u32>,
    roots: Option<&ResolvedClientRoots>,
    data_root: Option<&Path>,
) -> WpResult<EnrichedGlobalAnalyticsDto> {
    let w = clamp_window_days(window_days);
    let (start_date, mut buckets) = init_daily_buckets(w);

    let all_projects = list_projects_raw(conn, stale_threshold_days, ListProjectsQuery::default())?;
    let total_projects = all_projects.len() as u32;
    let stalled_projects = all_projects.iter().filter(|p| p.stalled).count() as u32;

    let mut status_counts: BTreeMap<&'static str, u32> = BTreeMap::new();
    for st in ProjectStatus::ALL {
        status_counts.insert(st.as_str(), 0);
    }
    for p in &all_projects {
        *status_counts.entry(p.status.as_str()).or_insert(0) += 1;
    }
    let projects_by_status = ProjectStatus::ALL
        .iter()
        .map(|&st| StatusCount {
            status: st,
            count: status_counts.get(st.as_str()).copied().unwrap_or(0),
        })
        .collect();

    let total_ideas: u32 = conn.query_row("SELECT COUNT(*) FROM ideas", [], |r| r.get(0))?;
    let inbox_ideas: u32 = conn.query_row(
        "SELECT COUNT(*) FROM ideas WHERE status = 'inbox'",
        [],
        |r| r.get(0),
    )?;
    let total_handoffs: u32 = conn.query_row(
        "SELECT COUNT(*) FROM handoffs WHERE substr(created_at, 1, 10) >= ?1",
        [&start_date],
        |r| r.get(0),
    )?;

    // Daily activity across all projects
    let mut stmt_h = conn.prepare(
        "SELECT substr(created_at, 1, 10) AS d, COUNT(*)
         FROM handoffs WHERE substr(created_at, 1, 10) >= ?1 GROUP BY d",
    )?;
    for row in stmt_h.query_map([&start_date], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
    })? {
        let (d, cnt) = row?;
        if let Some(pt) = buckets.get_mut(&d) {
            pt.handoffs += cnt;
            pt.total += cnt;
        }
    }

    let mut stmt_g = conn.prepare(
        "SELECT substr(created_at, 1, 10) AS d, COUNT(*)
         FROM git_snapshots WHERE substr(created_at, 1, 10) >= ?1 GROUP BY d",
    )?;
    for row in stmt_g.query_map([&start_date], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
    })? {
        let (d, cnt) = row?;
        if let Some(pt) = buckets.get_mut(&d) {
            pt.git_snapshots += cnt;
            pt.total += cnt;
        }
    }

    // Exclude synthetic batch-import initial creation status events so importing 60+ old projects
    // never creates a fake giant status_changes bar on today!
    let mut stmt_s = conn.prepare(
        "SELECT substr(created_at, 1, 10) AS d, COUNT(*)
         FROM project_status_events
         WHERE substr(created_at, 1, 10) >= ?1
           AND NOT (from_status IS NULL AND (COALESCE(note, '') = 'Project imported' OR project_id IN (SELECT project_id FROM project_discovery_meta)))
         GROUP BY d",
    )?;
    for row in stmt_s.query_map([&start_date], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
    })? {
        let (d, cnt) = row?;
        if let Some(pt) = buckets.get_mut(&d) {
            pt.status_changes += cnt;
            pt.total += cnt;
        }
    }

    // Global client activity (handoffs + sessions)
    let mut client_map: BTreeMap<&'static str, (u32, u32)> = BTreeMap::new();
    for cs in ClientSource::ALL {
        client_map.insert(cs.as_str(), (0, 0));
    }

    let mut stmt_ch = conn.prepare(
        "SELECT client_source, COUNT(*)
         FROM handoffs
         WHERE substr(created_at, 1, 10) >= ?1
         GROUP BY client_source",
    )?;
    for row in stmt_ch.query_map([&start_date], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
    })? {
        let (cs_str, cnt) = row?;
        if let Some(cs) = ClientSource::from_db_str(&cs_str) {
            if let Some(entry) = client_map.get_mut(cs.as_str()) {
                entry.0 += cnt;
            }
        }
    }

    // Deduplicated sessions per client across indexed `sessions` and `project_discovery_meta`
    let mut exact_canon_to_pid: HashMap<String, String> = HashMap::new();
    let mut sorted_project_canons: Vec<(String, String)> = Vec::new();
    {
        let mut stmt_pc = conn.prepare(
            "SELECT id, canonical_path
             FROM projects
             WHERE canonical_path IS NOT NULL AND canonical_path != ''
             ORDER BY CASE WHEN status != 'archived' THEN 0 ELSE 1 END, length(canonical_path) DESC",
        )?;
        for row in
            stmt_pc.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (pid, canon) = row?;
            exact_canon_to_pid
                .entry(canon.clone())
                .or_insert_with(|| pid.clone());
            sorted_project_canons.push((canon, pid));
        }
    }
    sorted_project_canons.sort_by_key(|(c, _)| std::cmp::Reverse(c.len()));

    let day_14_keys = last_n_day_keys(Utc::now(), 14);
    let start_date_14d = day_14_keys
        .first()
        .cloned()
        .unwrap_or_else(|| start_date.clone());
    let day_14_set: HashSet<String> = day_14_keys.iter().cloned().collect();

    let mut discovered_per_project: HashMap<String, HashMap<ClientSource, u32>> = HashMap::new();
    let mut disc_daily_per_project: HashMap<String, HashMap<(String, ClientSource), i64>> =
        HashMap::new();
    let mut any_db_sessions = false;
    {
        let mut stmt_dm = conn.prepare(
            "SELECT project_id, session_count, client_sources_json, client_session_counts_json,
                    daily_sessions_json, daily_client_sessions_json
             FROM project_discovery_meta",
        )?;
        for row in stmt_dm.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })? {
            let (pid, sess_cnt, sources_json, counts_json, daily_json, daily_client_json) = row?;
            if sess_cnt > 0 {
                any_db_sessions = true;
            }
            let per_client = parse_discovery_client_counts(&counts_json, &sources_json, sess_cnt);
            let daily_by_client = parse_discovery_daily_client_counts(
                &daily_client_json,
                &daily_json,
                &per_client,
                &day_14_set,
            );
            if !daily_by_client.is_empty() {
                disc_daily_per_project.insert(pid.clone(), daily_by_client);
            }
            if !per_client.is_empty() {
                discovered_per_project.insert(pid, per_client);
            }
        }
    }

    let mut indexed_per_project: HashMap<String, HashMap<ClientSource, u32>> = HashMap::new();
    let mut indexed_unmatched: HashMap<ClientSource, u32> = HashMap::new();
    let mut idx_daily_per_project: HashMap<String, HashMap<(String, ClientSource), i64>> =
        HashMap::new();
    let mut idx_daily_unmatched: HashMap<(String, ClientSource), i64> = HashMap::new();
    let mut dynamic_14d_sessions: HashMap<String, u32> = HashMap::new();
    let mut dynamic_14d_projects: HashMap<String, HashSet<String>> = HashMap::new();
    {
        let mut stmt_cs = conn.prepare(
            "SELECT client, workspace_path, session_updated_at, source_mtime, source_path
             FROM sessions",
        )?;
        let mut ws_pid_cache: HashMap<String, Option<String>> = HashMap::new();
        for row in stmt_cs.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })? {
            let (cs_str, ws_opt, ts_opt, source_mtime, source_path) = row?;
            any_db_sessions = true;
            let matched_pid = ws_opt.and_then(|ws_raw| {
                if let Some(cached) = ws_pid_cache.get(&ws_raw) {
                    return cached.clone();
                }
                let ws_canon = normalize_path_key(&ws_raw);
                let resolved = if ws_canon.is_empty() {
                    None
                } else {
                    exact_canon_to_pid.get(&ws_canon).cloned().or_else(|| {
                        sorted_project_canons
                            .iter()
                            .find(|(c, _)| path_starts_with_boundary(&ws_canon, c))
                            .map(|(_, pid)| pid.clone())
                    })
                };
                ws_pid_cache.insert(ws_raw, resolved.clone());
                resolved
            });

            let real_day = ts_opt
                .as_deref()
                .and_then(parse_flexible_timestamp)
                .or_else(|| {
                    if source_mtime > 0
                        && !source_path.contains(".db#")
                        && !source_path.contains(".sqlite#")
                        && !source_path.contains(".sqlite3#")
                    {
                        Utc.timestamp_opt(source_mtime, 0).single()
                    } else {
                        None
                    }
                })
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .filter(|d| day_14_set.contains(d));

            let norm_client = cs_str.trim().to_ascii_lowercase();
            if !norm_client.is_empty() && norm_client != "manual" && real_day.is_some() {
                *dynamic_14d_sessions.entry(norm_client.clone()).or_insert(0) += 1;
                if let Some(ref pid) = matched_pid {
                    dynamic_14d_projects
                        .entry(norm_client.clone())
                        .or_default()
                        .insert(pid.clone());
                }
            }

            let Some(cs) = ClientSource::from_db_str(&cs_str) else {
                continue;
            };

            if let Some(pid) = matched_pid {
                *indexed_per_project
                    .entry(pid.clone())
                    .or_default()
                    .entry(cs)
                    .or_insert(0) += 1;
                if let Some(d) = real_day {
                    *idx_daily_per_project
                        .entry(pid)
                        .or_default()
                        .entry((d, cs))
                        .or_insert(0) += 1;
                }
            } else {
                *indexed_unmatched.entry(cs).or_insert(0) += 1;
                if let Some(d) = real_day {
                    *idx_daily_unmatched.entry((d, cs)).or_insert(0) += 1;
                }
            }
        }
    }

    let mut all_pids: HashSet<String> = HashSet::new();
    all_pids.extend(indexed_per_project.keys().cloned());
    all_pids.extend(discovered_per_project.keys().cloned());

    for cs in ClientSource::ALL {
        let mut total_sessions = indexed_unmatched.get(&cs).copied().unwrap_or(0);
        for pid in &all_pids {
            let idx_cnt = indexed_per_project
                .get(pid)
                .and_then(|m| m.get(&cs))
                .copied()
                .unwrap_or(0);
            let disc_cnt = discovered_per_project
                .get(pid)
                .and_then(|m| m.get(&cs))
                .copied()
                .unwrap_or(0);
            total_sessions = total_sessions.saturating_add(idx_cnt.max(disc_cnt));
        }
        if let Some(entry) = client_map.get_mut(cs.as_str()) {
            entry.1 = total_sessions;
        }
    }

    let client_activity = ClientSource::ALL
        .iter()
        .map(|&cs| {
            let (h, s) = client_map.get(cs.as_str()).copied().unwrap_or((0, 0));
            ClientActivityCount {
                client_source: cs,
                handoffs: h,
                sessions: s,
                total: h + s,
            }
        })
        .collect();

    // Build 14-day multi-client chat series (oldest -> today) for the 4 primary clients
    let mut daily_pids: HashSet<String> = HashSet::new();
    daily_pids.extend(idx_daily_per_project.keys().cloned());
    daily_pids.extend(disc_daily_per_project.keys().cloned());

    let custom_clients = crate::workflows::list_custom_clients(conn).unwrap_or_default();
    let live_fallback = if !any_db_sessions {
        roots.map(|r| collect_live_14d_client_chats_with_custom(r, &custom_clients))
    } else {
        None
    };

    let daily_client_chats: Vec<DailyClientChatPoint> = day_14_keys
        .into_iter()
        .map(|date| {
            let count_for = |cs: ClientSource| -> i64 {
                if let Some(ref live) = live_fallback {
                    return live
                        .get(&date)
                        .and_then(|m| m.get(&cs))
                        .copied()
                        .unwrap_or(0);
                }
                let mut sum = idx_daily_unmatched
                    .get(&(date.clone(), cs))
                    .copied()
                    .unwrap_or(0);
                for pid in &daily_pids {
                    let ic = idx_daily_per_project
                        .get(pid)
                        .and_then(|m| m.get(&(date.clone(), cs)))
                        .copied()
                        .unwrap_or(0);
                    let dc = disc_daily_per_project
                        .get(pid)
                        .and_then(|m| m.get(&(date.clone(), cs)))
                        .copied()
                        .unwrap_or(0);
                    sum += ic.max(dc);
                }
                sum
            };

            let antigravity = count_for(ClientSource::Antigravity);
            let codex = count_for(ClientSource::Codex);
            let claude = count_for(ClientSource::Claude);
            let t3 = count_for(ClientSource::T3);
            let total = antigravity + codex + claude + t3;

            DailyClientChatPoint {
                date,
                antigravity,
                codex,
                claude,
                t3,
                total,
            }
        })
        .collect();

    // Build 14-day client activity breakdown directly from the same 14-day daily_client_chats
    // window plus 14-day handoffs so Overview "客户端分布 (近 14 天)" matches "14 天对话趋势" exactly.
    let mut handoffs_14d_map: HashMap<ClientSource, u32> = HashMap::new();
    {
        let mut stmt_ch14 = conn.prepare(
            "SELECT client_source, COUNT(*)
             FROM handoffs
             WHERE substr(created_at, 1, 10) >= ?1
             GROUP BY client_source",
        )?;
        for row in stmt_ch14.query_map([&start_date_14d], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
        })? {
            let (cs_str, cnt) = row?;
            if let Some(cs) = ClientSource::from_db_str(&cs_str) {
                *handoffs_14d_map.entry(cs).or_insert(0) += cnt;
            }
        }
    }

    let mut sessions_14d_map: HashMap<ClientSource, u32> = HashMap::new();
    for pt in &daily_client_chats {
        for (cs, cnt) in [
            (ClientSource::Antigravity, pt.antigravity),
            (ClientSource::Codex, pt.codex),
            (ClientSource::Claude, pt.claude),
            (ClientSource::T3, pt.t3),
        ] {
            if cnt > 0 {
                let entry = sessions_14d_map.entry(cs).or_insert(0);
                *entry = entry.saturating_add(cnt.min(u32::MAX as i64) as u32);
            }
        }
    }

    let client_activity_14d: Vec<ClientActivityCount> = ClientSource::ALL
        .iter()
        .map(|&cs| {
            let handoffs = handoffs_14d_map.get(&cs).copied().unwrap_or(0);
            let sessions = sessions_14d_map.get(&cs).copied().unwrap_or(0);
            ClientActivityCount {
                client_source: cs,
                handoffs,
                sessions,
                total: handoffs.saturating_add(sessions),
            }
        })
        .collect();

    for (pid, daily_map) in &disc_daily_per_project {
        for ((_, cs), &cnt) in daily_map {
            if cnt > 0 {
                dynamic_14d_projects
                    .entry(cs.as_str().to_string())
                    .or_default()
                    .insert(pid.clone());
            }
        }
    }

    let mut handoffs_14d_by_id: HashMap<String, u32> = HashMap::new();
    for (&cs, &cnt) in &handoffs_14d_map {
        handoffs_14d_by_id.insert(cs.as_str().to_string(), cnt);
    }

    let mut seen_dynamic_ids: HashSet<String> = HashSet::new();
    let mut dynamic_entries: Vec<(bool, DynamicClientActivityDto)> = Vec::new();

    if let Some(resolved) = roots {
        let adapters = resolve_all_client_adapters(
            Some(conn),
            data_root.unwrap_or_else(|| Path::new("")),
            resolved,
        );
        for adapter in adapters {
            let id_lower = adapter.id.to_ascii_lowercase();
            seen_dynamic_ids.insert(id_lower.clone());
            let sessions = if let Some(cs) = ClientSource::from_db_str(&id_lower) {
                let primary_cnt = sessions_14d_map.get(&cs).copied().unwrap_or(0);
                let raw_cnt = dynamic_14d_sessions.get(&id_lower).copied().unwrap_or(0);
                primary_cnt.max(raw_cnt)
            } else {
                dynamic_14d_sessions.get(&id_lower).copied().unwrap_or(0)
            };
            let handoffs = handoffs_14d_by_id.get(&id_lower).copied().unwrap_or(0);
            let total = sessions.saturating_add(handoffs);
            if !(adapter.is_primary || adapter.detected || adapter.is_custom || total > 0) {
                continue;
            }
            let project_count = dynamic_14d_projects
                .get(&id_lower)
                .map(|s| s.len() as u32)
                .unwrap_or(0);
            dynamic_entries.push((
                adapter.is_primary,
                DynamicClientActivityDto {
                    client_id: adapter.id,
                    display_name: adapter.name,
                    sessions,
                    handoffs,
                    total,
                    project_count,
                    detected: adapter.detected,
                    is_custom: adapter.is_custom,
                    color_hint: adapter.color_hint,
                },
            ));
        }
    } else {
        for meta in BUILTIN_CLIENT_CATALOG {
            let id_lower = meta.id.to_string();
            seen_dynamic_ids.insert(id_lower.clone());
            let sessions = ClientSource::from_db_str(&id_lower)
                .and_then(|cs| sessions_14d_map.get(&cs).copied())
                .unwrap_or_else(|| dynamic_14d_sessions.get(&id_lower).copied().unwrap_or(0));
            let handoffs = handoffs_14d_by_id.get(&id_lower).copied().unwrap_or(0);
            let total = sessions.saturating_add(handoffs);
            if !(meta.is_primary || total > 0) {
                continue;
            }
            let project_count = dynamic_14d_projects
                .get(&id_lower)
                .map(|s| s.len() as u32)
                .unwrap_or(0);
            dynamic_entries.push((
                meta.is_primary,
                DynamicClientActivityDto {
                    client_id: id_lower,
                    display_name: meta.display_name.to_string(),
                    sessions,
                    handoffs,
                    total,
                    project_count,
                    detected: total > 0,
                    is_custom: false,
                    color_hint: meta.color_hint.to_string(),
                },
            ));
        }
    }

    for (cid, &sessions) in &dynamic_14d_sessions {
        if cid == "manual"
            || cid == "cindy"
            || cid == "cindy_global"
            || seen_dynamic_ids.contains(cid)
        {
            continue;
        }
        seen_dynamic_ids.insert(cid.clone());
        let handoffs = handoffs_14d_by_id.get(cid).copied().unwrap_or(0);
        let total = sessions.saturating_add(handoffs);
        if total == 0 {
            continue;
        }
        let meta = find_builtin_meta(cid);
        let project_count = dynamic_14d_projects
            .get(cid)
            .map(|s| s.len() as u32)
            .unwrap_or(0);
        dynamic_entries.push((
            meta.is_some_and(|m| m.is_primary),
            DynamicClientActivityDto {
                client_id: cid.clone(),
                display_name: meta
                    .map(|m| m.display_name.to_string())
                    .unwrap_or_else(|| cid.clone()),
                sessions,
                handoffs,
                total,
                project_count,
                detected: true,
                is_custom: meta.is_none(),
                color_hint: meta
                    .map(|m| m.color_hint.to_string())
                    .unwrap_or_else(|| "#64748B".to_string()),
            },
        ));
    }

    dynamic_entries.sort_by(|(pa, a), (pb, b)| {
        (b.total > 0)
            .cmp(&(a.total > 0))
            .then_with(|| b.total.cmp(&a.total))
            .then_with(|| pb.cmp(pa))
            .then_with(|| b.detected.cmp(&a.detected))
            .then_with(|| a.client_id.cmp(&b.client_id))
    });
    let dynamic_client_activity_14d: Vec<DynamicClientActivityDto> =
        dynamic_entries.into_iter().map(|(_, d)| d).collect();

    Ok(EnrichedGlobalAnalyticsDto {
        base: GlobalAnalyticsDto {
            window_days: w,
            total_projects,
            stalled_projects,
            total_ideas,
            inbox_ideas,
            total_handoffs,
            projects_by_status,
            activity_over_time: buckets.into_values().collect(),
            client_activity,
        },
        daily_client_chats,
        client_activity_14d,
        dynamic_client_activity_14d,
    })
}

fn parse_discovery_daily_client_counts(
    daily_client_json: &str,
    daily_json: &str,
    per_client_totals: &HashMap<ClientSource, u32>,
    day_14_set: &HashSet<String>,
) -> HashMap<(String, ClientSource), i64> {
    let mut out: HashMap<(String, ClientSource), i64> = HashMap::new();

    if let Ok(nested) =
        serde_json::from_str::<HashMap<String, HashMap<String, i64>>>(daily_client_json)
    {
        for (date, by_client) in nested {
            if !day_14_set.contains(&date) {
                continue;
            }
            for (cs_str, cnt) in by_client {
                if cnt > 0 {
                    if let Some(cs) = ClientSource::from_db_str(&cs_str) {
                        out.insert((date.clone(), cs), cnt);
                    }
                }
            }
        }
    }
    if !out.is_empty() {
        return out;
    }

    // Fallback for rows stored before migration 0007: attribute daily_sessions_json to primary 4-client source
    let primary_cs = [
        ClientSource::Codex,
        ClientSource::Antigravity,
        ClientSource::Claude,
        ClientSource::T3,
    ]
    .into_iter()
    .max_by_key(|cs| per_client_totals.get(cs).copied().unwrap_or(0))
    .filter(|cs| per_client_totals.get(cs).copied().unwrap_or(0) > 0);

    if let Some(cs) = primary_cs {
        if let Ok(daily) = serde_json::from_str::<HashMap<String, i64>>(daily_json) {
            for (date, cnt) in daily {
                if cnt > 0 && day_14_set.contains(&date) {
                    out.insert((date, cs), cnt);
                }
            }
        }
    }
    out
}

fn parse_discovery_client_counts(
    counts_json: &str,
    sources_json: &str,
    total_sessions: i64,
) -> HashMap<ClientSource, u32> {
    let mut map: HashMap<ClientSource, u32> = HashMap::new();
    if let Ok(raw) = serde_json::from_str::<HashMap<String, i64>>(counts_json) {
        for (k, v) in raw {
            if v > 0 {
                if let Some(cs) = ClientSource::from_db_str(&k) {
                    map.insert(cs, v.min(u32::MAX as i64) as u32);
                }
            }
        }
    }
    if !map.is_empty() {
        return map;
    }

    if total_sessions > 0 {
        if let Ok(sources) = serde_json::from_str::<Vec<ClientSource>>(sources_json) {
            if !sources.is_empty() {
                let total = total_sessions.min(u32::MAX as i64) as u32;
                let n = sources.len() as u32;
                let base = total / n;
                let rem = total % n;
                for (i, cs) in sources.into_iter().enumerate() {
                    let share = base + u32::from((i as u32) < rem);
                    if share > 0 {
                        *map.entry(cs).or_insert(0) += share;
                    }
                }
            }
        }
    }
    map
}
