use chrono::{Duration, Utc};
use rusqlite::Connection;
use tempfile::TempDir;
use wp_core::config::ClientRootsConfig;
use wp_core::dto::common::{ClientSource, ProjectStatus};
use wp_core::dto::mcp::HandoffUpdateInput;
use wp_core::dto::projects::{
    CreateProjectRequest, ImportProjectItem, ImportProjectsRequest, ListProjectsQuery, ProjectDto,
};
use wp_core::dto::sessions::IndexSessionsRequest;
use wp_core::project_discovery::compute_suggested_status;
use wp_core::WpCore;

fn encode_file_uri(path: &std::path::Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                encoded.push(*b as char);
            }
            _ => encoded.push_str(&format!("%{:02X}", b)),
        }
    }
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

#[test]
fn multi_client_project_discovery_merges_dedupes_filters_noise_and_imports_idempotently() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    // Synthetic project directories on disk
    let proj_shared = tmp.path().join("work platform");
    let proj_old = tmp.path().join("legacy-paused");
    let proj_fresh = tmp.path().join("colab视频构建");
    let proj_cindy_only = tmp.path().join("记账");
    let proj_claude_only = tmp.path().join("车联网入侵检测");
    let proj_missing = tmp.path().join("deleted-project"); // intentionally NOT created
    for d in [
        &proj_shared,
        &proj_old,
        &proj_fresh,
        &proj_cindy_only,
        &proj_claude_only,
    ] {
        std::fs::create_dir_all(d).unwrap();
    }

    let now = Utc::now();
    let ts_recent = (now - Duration::hours(3)).to_rfc3339();
    let ts_yesterday = (now - Duration::days(1)).to_rfc3339();
    let ts_recent_ms = (now - Duration::hours(2)).timestamp_millis();
    let ts_old_sec = (now - Duration::days(30)).timestamp();

    // 1. Antigravity fixtures (.gemini/config/projects/*.json + antigravity/conversation_summaries.db)
    let gemini_root = clients.join(".gemini");
    let ag_projects_dir = gemini_root.join("config").join("projects");
    let ag_root = gemini_root.join("antigravity");
    std::fs::create_dir_all(&ag_projects_dir).unwrap();
    std::fs::create_dir_all(&ag_root).unwrap();

    // Real project with folderUri
    std::fs::write(
        ag_projects_dir.join("p-shared.json"),
        serde_json::json!({
            "id": "ag-proj-shared",
            "name": "work platform",
            "projectResources": {
                "resources": [{ "folderUri": encode_file_uri(&proj_shared) }]
            }
        })
        .to_string(),
    )
    .unwrap();

    // Real project with gitFolder.folderUri & zero sessions -> suggested_status = incubating
    std::fs::write(
        ag_projects_dir.join("p-fresh.json"),
        serde_json::json!({
            "id": "ag-proj-fresh",
            "name": "colab视频构建",
            "projectResources": {
                "resources": [{ "gitFolder": { "folderUri": encode_file_uri(&proj_fresh), "defaultBranch": "main" } }]
            }
        })
        .to_string(),
    )
    .unwrap();

    // Sidecar & outside-of-project noise -> must be ignored
    std::fs::write(
        ag_projects_dir.join("p-sidecar.json"),
        serde_json::json!({
            "id": "sidecar-1",
            "name": "swarm/swarm_board",
            "projectResources": {},
            "sidecar": { "sidecarId": "swarm/swarm_board" }
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        ag_projects_dir.join("outside.json"),
        serde_json::json!({
            "id": "outside-of-project",
            "name": "Outside of Project"
        })
        .to_string(),
    )
    .unwrap();

    // Antigravity conversation_summaries.db (includes top-level + subagent child row)
    let ag_db_path = ag_root.join("conversation_summaries.db");
    {
        let conn = Connection::open(&ag_db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                last_modified_time TEXT NOT NULL DEFAULT '',
                workspace_uris TEXT NOT NULL DEFAULT '',
                project_id TEXT NOT NULL DEFAULT '',
                parent_conversation_id TEXT NOT NULL DEFAULT ''
            );",
        )
        .unwrap();
        let shared_uris = serde_json::json!([encode_file_uri(&proj_shared)]).to_string();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4, ?5, '')",
            (
                "ag-conv-1",
                "Multi-Agent Platform Architecture",
                ts_recent.replace('T', " "),
                &shared_uris,
                "ag-proj-shared",
            ),
        )
        .unwrap();
        // Child subagent row must NOT inflate session count
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, '', ?2, ?3, ?4, 'ag-conv-1')",
            (
                "ag-conv-child",
                ts_recent.replace('T', " "),
                &shared_uris,
                "ag-proj-shared",
            ),
        )
        .unwrap();
    }

    // 2. Codex fixtures (state_5.sqlite + .codex-global-state.json + config.toml)
    let codex_home = clients.join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    {
        let conn = Connection::open(codex_home.join("state_5.sqlite")).unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT NOT NULL, updated_at_ms INTEGER NOT NULL);
             CREATE TABLE project_roots (project_id TEXT NOT NULL, position INTEGER NOT NULL, path TEXT NOT NULL);
             CREATE TABLE threads (id TEXT PRIMARY KEY, cwd TEXT NOT NULL, title TEXT NOT NULL, updated_at INTEGER NOT NULL, project_id TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO projects VALUES ('cp-1', 'work platform', ?1)",
            [ts_recent_ms],
        )
        .unwrap();
        // Use forward slashes / different case to verify cross-client path dedup
        let shared_alt = proj_shared.to_string_lossy().replace('\\', "/");
        conn.execute(
            "INSERT INTO project_roots VALUES ('cp-1', 0, ?1)",
            [&shared_alt],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO threads VALUES ('ct-1', ?1, 'Build project discovery API\nSecond detail line', ?2, 'cp-1')",
            (&shared_alt, now.timestamp()),
        )
        .unwrap();
        // Old paused project (> 14d ago)
        conn.execute(
            "INSERT INTO threads VALUES ('ct-old', ?1, 'Old migration experiment', ?2, NULL)",
            (proj_old.to_string_lossy().as_ref(), ts_old_sec),
        )
        .unwrap();
        // Codex ephemeral chat directory noise -> MUST be filtered out
        conn.execute(
            "INSERT INTO threads VALUES ('ct-noise', '\\\\?\\C:\\Users\\Demo\\Documents\\Codex\\2026-11-18\\new-chat', 'Random chat', ?1, NULL)",
            [now.timestamp()],
        )
        .unwrap();
    }
    std::fs::write(
        codex_home.join(".codex-global-state.json"),
        serde_json::json!({
            "local-projects": {
                "lp-missing": {
                    "id": "lp-missing",
                    "name": "deleted-project",
                    "rootPaths": [proj_missing.to_string_lossy()],
                    "updatedAt": ts_recent_ms
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        codex_home.join("config.toml"),
        format!(
            "[projects.'{}']\ntrust_level = \"trusted\"\n",
            proj_shared.to_string_lossy()
        ),
    )
    .unwrap();

    // 3. Cindy & CindyGlobal fixtures (cindy-local-v1.db, worktrees.json, codex-home/config.toml)
    let cindy_app = clients.join("Cindy");
    let cindy_codex = cindy_app.join("codex-home");
    std::fs::create_dir_all(&cindy_codex).unwrap();
    {
        let conn = Connection::open(cindy_app.join("cindy-local-v1.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE recent_workdirs (path TEXT PRIMARY KEY, last_used_at INTEGER NOT NULL);
             CREATE TABLE sessions (id TEXT PRIMARY KEY, title TEXT NOT NULL, working_dir TEXT, updated_at INTEGER NOT NULL, created_at INTEGER NOT NULL);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO recent_workdirs VALUES (?1, ?2)",
            (proj_cindy_only.to_string_lossy().as_ref(), ts_recent_ms),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions VALUES ('cs-1', '记账图表重构', ?1, ?2, ?2)",
            (proj_cindy_only.to_string_lossy().as_ref(), ts_recent_ms),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions VALUES ('cs-shared', 'Cindy review work platform', ?1, ?2, ?2)",
            (proj_shared.to_string_lossy().as_ref(), ts_recent_ms),
        )
        .unwrap();
        // Cindy internal bot/dialogue noise -> MUST be filtered out
        conn.execute(
            "INSERT INTO sessions VALUES ('cs-bot', 'Cindy', 'C:/Users/Demo/AppData/Roaming/Cindy/owners/abc/bots/cindy-default/workspace', ?1, ?1)",
            [ts_recent_ms],
        )
        .unwrap();
    }
    std::fs::write(
        cindy_app.join("worktrees.json"),
        serde_json::json!({
            "worktrees": {
                "wt-1": {
                    "baseRepo": proj_cindy_only.to_string_lossy(),
                    "path": proj_cindy_only.join(".cindy-worktrees").join("sharp-fermi").to_string_lossy(),
                    "createdAt": ts_recent
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        cindy_codex.join("config.toml"),
        format!(
            "[projects.'{}']\ntrust_level = \"trusted\"\n",
            proj_cindy_only.to_string_lossy()
        ),
    )
    .unwrap();

    // 4. Claude fixtures (.claude.json + .claude/projects/<mangled>/*.jsonl including nested subdir cwd)
    let claude_home = clients.join(".claude");
    let claude_proj_bucket = claude_home.join("projects").join("D--mangled------");
    std::fs::create_dir_all(&claude_proj_bucket).unwrap();
    let claude_json = clients.join(".claude.json");
    std::fs::write(
        &claude_json,
        serde_json::json!({
            "projects": {
                proj_claude_only.to_string_lossy().into_owned(): { "hasTrustDialogAccepted": true }
            }
        })
        .to_string(),
    )
    .unwrap();
    let nested_subdir = proj_claude_only.join("results").join("exp1");
    std::fs::create_dir_all(&nested_subdir).unwrap();
    std::fs::write(
        claude_proj_bucket.join("sess-claude-1.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "type": "user",
                "cwd": nested_subdir.to_string_lossy(),
                "sessionId": "cl-sess-1",
                "timestamp": ts_yesterday,
                "message": { "content": "Analyze IDS detection accuracy" }
            }),
            serde_json::json!({
                "type": "custom-title",
                "sessionId": "cl-sess-1",
                "customTitle": "车联网异常检测方案"
            })
        ),
    )
    .unwrap();

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
        antigravity_root: Some(ag_root.to_string_lossy().into_owned()),
        codex_home: Some(codex_home.to_string_lossy().into_owned()),
        cindy_home: Some(cindy_codex.to_string_lossy().into_owned()),
        cindy_global_home: None,
        claude_home: Some(claude_home.to_string_lossy().into_owned()),
        claude_json_path: Some(claude_json.to_string_lossy().into_owned()),
        ..ClientRootsConfig::isolated_empty()
    };

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();

    // Run read-only discovery
    let disc = core.discover_client_projects().unwrap();
    assert_eq!(disc.total_discovered, 6, "got: {:#?}", disc.projects);
    assert_eq!(disc.new_count, 6);
    assert_eq!(disc.already_tracked_count, 0);
    assert_eq!(disc.scanned_clients.len(), 4);
    assert!(disc.scanned_clients.iter().all(|c| c.available));

    // Verify noise dirs were filtered out
    assert!(
        !disc
            .projects
            .iter()
            .any(|p| p.root_path.contains("Documents\\Codex")
                || p.root_path.contains("AppData\\Roaming\\Cindy")
                || p.name == "swarm/swarm_board"
                || p.root_path.contains("results\\exp1")),
        "noise or nested subdir leaked into discovery: {:#?}",
        disc.projects
    );

    // Verify merged cross-client project (`work platform`)
    let shared = disc
        .projects
        .iter()
        .find(|p| p.name == "work platform")
        .expect("work platform discovered");
    assert_eq!(
        shared.sources,
        vec![
            ClientSource::Antigravity,
            ClientSource::Codex,
            ClientSource::Cindy
        ]
    );
    assert_eq!(shared.session_count, 3);
    assert!(shared.exists_on_disk);
    assert!(!shared.already_tracked);
    assert_eq!(shared.suggested_status, ProjectStatus::InProgress);
    assert_eq!(shared.recent_activity_7d.len(), 7);
    assert!(shared.recent_activity_7d.iter().sum::<i64>() >= 3);
    assert!(!shared.recent_titles.is_empty() && shared.recent_titles.len() <= 3);

    // Verify suggested_status rules:
    // - zero sessions -> incubating
    let fresh = disc
        .projects
        .iter()
        .find(|p| p.name == "colab视频构建")
        .expect("colab视频构建 discovered");
    assert_eq!(fresh.session_count, 0);
    assert_eq!(fresh.suggested_status, ProjectStatus::Incubating);

    // - >14 days old -> paused
    let old = disc
        .projects
        .iter()
        .find(|p| p.name == "legacy-paused")
        .expect("legacy-paused discovered");
    assert_eq!(old.suggested_status, ProjectStatus::Paused);

    // - missing on disk flagged
    let missing = disc
        .projects
        .iter()
        .find(|p| p.name == "deleted-project")
        .expect("deleted-project discovered");
    assert!(!missing.exists_on_disk);

    // - Claude nested subdir rolled up into `.claude.json` root with customTitle
    let claude_proj = disc
        .projects
        .iter()
        .find(|p| p.name == "车联网入侵检测")
        .expect("Claude Chinese project discovered");
    assert_eq!(claude_proj.sources, vec![ClientSource::Claude]);
    assert_eq!(claude_proj.session_count, 1);
    assert!(claude_proj
        .recent_titles
        .iter()
        .any(|t| t.contains("车联网异常检测方案")));

    // 5. Selective import with status override (override `colab视频构建` -> completed)
    let first_import = core
        .import_discovered_projects(ImportProjectsRequest {
            import_all_new: false,
            default_status: None,
            items: vec![
                ImportProjectItem {
                    root_path: shared.root_path.clone(),
                    name: None,
                    status: None,
                    description: Some("Unified control plane".to_string()),
                    next_action: Some("Ship v1".to_string()),
                },
                ImportProjectItem {
                    root_path: fresh.root_path.clone(),
                    name: None,
                    status: Some(ProjectStatus::Completed),
                    description: None,
                    next_action: None,
                },
            ],
        })
        .unwrap();
    assert_eq!(first_import.imported.len(), 2);
    assert_eq!(first_import.skipped_existing, 0);
    assert!(first_import.failed.is_empty());

    let imported_shared = first_import
        .imported
        .iter()
        .find(|p| p.name == "work platform")
        .unwrap();
    assert_eq!(imported_shared.status, ProjectStatus::InProgress);
    assert_eq!(imported_shared.session_count, 3);
    assert_eq!(
        imported_shared.client_sources,
        vec![
            ClientSource::Antigravity,
            ClientSource::Codex,
            ClientSource::Cindy
        ]
    );
    assert_eq!(imported_shared.recent_activity_7d.len(), 7);
    assert_eq!(
        imported_shared.latest_client_source,
        Some(ClientSource::Antigravity)
    );

    let imported_fresh = first_import
        .imported
        .iter()
        .find(|p| p.name == "colab视频构建")
        .unwrap();
    assert_eq!(imported_fresh.status, ProjectStatus::Completed);

    // Re-discover shows 2 already_tracked and 4 new
    let disc_after = core.discover_client_projects().unwrap();
    assert_eq!(disc_after.already_tracked_count, 2);
    assert_eq!(disc_after.new_count, 4);
    let shared_tracked = disc_after
        .projects
        .iter()
        .find(|p| p.name == "work platform")
        .unwrap();
    assert!(shared_tracked.already_tracked);
    assert_eq!(
        shared_tracked.tracked_project_id.as_deref(),
        Some(imported_shared.id.as_str())
    );

    // 6. One-click import_all_new imports remaining 4 and skips already tracked
    let bulk_import = core
        .import_discovered_projects(ImportProjectsRequest {
            import_all_new: true,
            default_status: None,
            items: vec![],
        })
        .unwrap();
    assert_eq!(bulk_import.imported.len(), 4);
    assert_eq!(bulk_import.skipped_existing, 0);
    assert!(bulk_import.failed.is_empty());

    // 7. Idempotency: importing again with import_all_new OR duplicate explicit paths creates 0 duplicates
    let repeat_bulk = core
        .import_discovered_projects(ImportProjectsRequest {
            import_all_new: true,
            default_status: None,
            items: vec![],
        })
        .unwrap();
    assert!(repeat_bulk.imported.is_empty());

    let repeat_explicit = core
        .import_discovered_projects(ImportProjectsRequest {
            import_all_new: false,
            default_status: None,
            items: vec![
                ImportProjectItem {
                    root_path: proj_shared.to_string_lossy().replace('\\', "/"),
                    name: None,
                    status: None,
                    description: None,
                    next_action: None,
                },
                ImportProjectItem {
                    root_path: proj_shared.to_string_lossy().into_owned(),
                    name: None,
                    status: None,
                    description: None,
                    next_action: None,
                },
            ],
        })
        .unwrap();
    assert!(repeat_explicit.imported.is_empty());
    assert_eq!(repeat_explicit.skipped_existing, 2);

    // 8. Verify global_analytics & project_analytics reflect discovered sessions BEFORE index_sessions
    let ga_before_idx = core.global_analytics(Some(30)).unwrap();
    let ga_sessions_for = |ga: &wp_core::dto::analytics::GlobalAnalyticsDto, cs: ClientSource| {
        ga.client_activity
            .iter()
            .find(|c| c.client_source == cs)
            .map(|c| c.sessions)
            .unwrap_or(0)
    };
    assert_eq!(
        ga_sessions_for(&ga_before_idx, ClientSource::Antigravity),
        1
    );
    assert_eq!(ga_sessions_for(&ga_before_idx, ClientSource::Codex), 2);
    assert_eq!(ga_sessions_for(&ga_before_idx, ClientSource::Cindy), 2);
    assert_eq!(ga_sessions_for(&ga_before_idx, ClientSource::Claude), 1);

    let pa_shared_before = core
        .project_analytics(&imported_shared.id, Some(30))
        .unwrap();
    let pa_sessions_for = |pa: &wp_core::dto::analytics::ProjectAnalyticsDto, cs: ClientSource| {
        pa.client_distribution
            .iter()
            .find(|c| c.client_source == cs)
            .map(|c| c.sessions)
            .unwrap_or(0)
    };
    assert_eq!(
        pa_sessions_for(&pa_shared_before, ClientSource::Antigravity),
        1
    );
    assert_eq!(pa_sessions_for(&pa_shared_before, ClientSource::Codex), 1);
    assert_eq!(pa_sessions_for(&pa_shared_before, ClientSource::Cindy), 1);
    assert_eq!(pa_sessions_for(&pa_shared_before, ClientSource::Claude), 0);

    // 9. Verify enriched ProjectDto stats via list_projects + handoff_update + index_sessions (no double-count)
    core.handoff_update(HandoffUpdateInput {
        project_slug_or_path: imported_shared.slug.clone(),
        summary_lines: vec![
            "Completed multi-client discovery engine".to_string(),
            "Added idempotent batch importer".to_string(),
            "Enriched ProjectDto with 7-day sparklines".to_string(),
        ],
        next_action: Some("Wire UI modal".to_string()),
        client_source: ClientSource::Claude.as_str().to_string(),
        decision: None,
        context: None,
    })
    .unwrap();

    let _ = core
        .index_sessions(IndexSessionsRequest::default())
        .unwrap();

    // After indexing sessions, Claude & Antigravity sessions must NOT double-count with discovery meta!
    let ga_after_idx = core.global_analytics(Some(30)).unwrap();
    assert_eq!(ga_sessions_for(&ga_after_idx, ClientSource::Claude), 1);
    assert_eq!(ga_sessions_for(&ga_after_idx, ClientSource::Codex), 2);
    assert_eq!(ga_sessions_for(&ga_after_idx, ClientSource::Cindy), 2);
    let pa_shared_after = core
        .project_analytics(&imported_shared.id, Some(30))
        .unwrap();
    assert_eq!(pa_sessions_for(&pa_shared_after, ClientSource::Codex), 1);
    assert_eq!(pa_sessions_for(&pa_shared_after, ClientSource::Cindy), 1);
    assert_eq!(
        pa_shared_after
            .client_distribution
            .iter()
            .find(|c| c.client_source == ClientSource::Claude)
            .map(|c| c.handoffs)
            .unwrap_or(0),
        1
    );

    let listed = core.list_projects(ListProjectsQuery::default()).unwrap();
    assert_eq!(listed.len(), 6);
    let listed_shared = listed.iter().find(|p| p.id == imported_shared.id).unwrap();
    assert_eq!(listed_shared.handoff_count, 1);
    assert!(listed_shared.session_count >= 3);
    assert!(listed_shared.client_sources.contains(&ClientSource::Claude));
    assert!(listed_shared
        .client_sources
        .contains(&ClientSource::Antigravity));
    assert_eq!(listed_shared.recent_activity_7d.len(), 7);
    assert!(listed_shared.recent_activity_7d[6] >= 1);

    let resolved_shared = core.resolve_project(&imported_shared.id).unwrap();
    assert_eq!(resolved_shared.handoff_count, 1);
    assert_eq!(resolved_shared.recent_activity_7d.len(), 7);
}

#[test]
fn project_dto_backward_compat_deserialization_and_suggested_status_rules() {
    // Old JSON payload without additive fields must still deserialize cleanly
    let legacy_json = serde_json::json!({
        "id": "p-1",
        "slug": "demo",
        "name": "Demo",
        "description": null,
        "status": "in_progress",
        "next_action": null,
        "local_path": null,
        "quick_commands": [],
        "stalled": false,
        "stale_days": 0,
        "last_activity_at": "2026-11-26T00:00:00Z",
        "latest_handoff_summary": null,
        "latest_client_source": null,
        "created_at": "2026-11-26T00:00:00Z",
        "updated_at": "2026-11-26T00:00:00Z"
    });
    let dto: ProjectDto = serde_json::from_value(legacy_json).unwrap();
    assert_eq!(dto.handoff_count, 0);
    assert_eq!(dto.session_count, 0);
    assert!(dto.client_sources.is_empty());
    assert!(dto.recent_activity_7d.is_empty());

    let now = Utc::now();
    assert_eq!(
        compute_suggested_status(0, Some(now), now),
        ProjectStatus::Incubating
    );
    assert_eq!(
        compute_suggested_status(5, Some(now - Duration::days(3)), now),
        ProjectStatus::InProgress
    );
    assert_eq!(
        compute_suggested_status(5, Some(now - Duration::days(20)), now),
        ProjectStatus::Paused
    );
    assert_eq!(
        compute_suggested_status(2, None, now),
        ProjectStatus::Incubating
    );
}

#[test]
fn isolated_empty_roots_discover_zero_host_projects() {
    let tmp = TempDir::new().unwrap();
    let core =
        WpCore::open_with_roots(tmp.path().join("data"), ClientRootsConfig::isolated_empty())
            .unwrap();
    let disc = core.discover_client_projects().unwrap();
    assert_eq!(disc.total_discovered, 0);
    assert!(disc.projects.is_empty());
    assert!(disc.scanned_clients.iter().all(|c| !c.available));

    // Manual project still gets length-7 sparkline & empty client_sources
    let created = core
        .create_project(CreateProjectRequest {
            name: "Manual Only".to_string(),
            slug: None,
            description: None,
            status: Some(ProjectStatus::Incubating),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();
    assert_eq!(created.handoff_count, 0);
    assert_eq!(created.session_count, 0);
    assert!(created.client_sources.is_empty());
    assert_eq!(created.recent_activity_7d.len(), 7);
    assert_eq!(created.recent_activity_7d[6], 1); // creation status event today
}

#[test]
fn codex_jsonl_fallback_discovery_works_without_sqlite() {
    let tmp = TempDir::new().unwrap();
    let proj_dir = tmp.path().join("codex-fallback-proj");
    std::fs::create_dir_all(&proj_dir).unwrap();

    let codex_home = tmp.path().join("clients").join(".codex");
    let sess_dir = codex_home.join("sessions").join("2026").join("11");
    std::fs::create_dir_all(&sess_dir).unwrap();
    let now_str = Utc::now().to_rfc3339();
    std::fs::write(
        sess_dir.join("rollout-fallback.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "timestamp": now_str,
                "type": "session_meta",
                "payload": { "id": "fb-1", "cwd": proj_dir.to_string_lossy() }
            }),
            serde_json::json!({
                "timestamp": now_str,
                "type": "response_item",
                "payload": { "role": "user", "content": [{ "type": "input_text", "text": "Fallback rollout title" }] }
            })
        ),
    )
    .unwrap();

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        codex_home: Some(codex_home.to_string_lossy().into_owned()),
        ..ClientRootsConfig::isolated_empty()
    };
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let disc = core.discover_client_projects().unwrap();
    assert_eq!(disc.total_discovered, 1);
    assert_eq!(disc.projects[0].name, "codex-fallback-proj");
    assert_eq!(disc.projects[0].sources, vec![ClientSource::Codex]);
    assert_eq!(disc.projects[0].session_count, 1);
    assert_eq!(
        disc.projects[0].recent_titles,
        vec!["Fallback rollout title".to_string()]
    );
}

#[test]
fn discovery_filters_agent_worktrees_and_excludes_missing_dirs_from_unimported_badge() {
    let tmp = TempDir::new().unwrap();
    let real_proj = tmp.path().join("real-app");
    let gone_proj = tmp.path().join("gone-project"); // intentionally NOT created
    std::fs::create_dir_all(&real_proj).unwrap();

    // Create actual directories on disk for worktree / agent-internal paths to prove
    // is_noise_path rejects them even when the folders exist.
    let ag_wt = tmp
        .path()
        .join(".gemini")
        .join("antigravity")
        .join("worktrees")
        .join("4702ee34")
        .join("swarm-core-features");
    let repo_dir = tmp.path().join("repo");
    let git_wt = repo_dir.join(".git").join("worktrees").join("wt-1");
    let dot_wt = repo_dir.join(".worktrees").join("wt-2");
    let swarm_wt = tmp.path().join("worktrees").join("swarm-ui-1");
    let sys_gen = real_proj.join(".system_generated").join("steps");
    for d in [&ag_wt, &git_wt, &dot_wt, &swarm_wt, &sys_gen] {
        std::fs::create_dir_all(d).unwrap();
    }

    let codex_home = tmp.path().join("clients").join(".codex");
    let sess_dir = codex_home.join("sessions").join("2026").join("11");
    std::fs::create_dir_all(&sess_dir).unwrap();
    let now_str = Utc::now().to_rfc3339();

    let candidates = [
        ("s-real", real_proj.to_string_lossy().into_owned()),
        ("s-gone", gone_proj.to_string_lossy().into_owned()),
        ("s-ag-wt", ag_wt.to_string_lossy().into_owned()),
        ("s-git-wt", git_wt.to_string_lossy().into_owned()),
        ("s-dot-wt", dot_wt.to_string_lossy().into_owned()),
        ("s-swarm-wt", swarm_wt.to_string_lossy().into_owned()),
        ("s-sys-gen", sys_gen.to_string_lossy().into_owned()),
        (
            "s-cpa",
            "C:/Users/Demo/AppData/Roaming/com.cpa.gui".to_string(),
        ),
        (
            "s-cli-proxy",
            "C:/Users/Demo/AppData/Roaming/cli-proxy-api".to_string(),
        ),
        (
            "s-programs",
            "C:/Users/Demo/AppData/Local/Programs/TestApp".to_string(),
        ),
    ];

    for (sid, cwd) in candidates {
        std::fs::write(
            sess_dir.join(format!("rollout-{sid}.jsonl")),
            format!(
                "{}\n{}\n",
                serde_json::json!({
                    "timestamp": now_str,
                    "type": "session_meta",
                    "payload": { "id": sid, "cwd": cwd }
                }),
                serde_json::json!({
                    "timestamp": now_str,
                    "type": "response_item",
                    "payload": {
                        "role": "user",
                        "content": [{ "type": "input_text", "text": format!("Task {sid}") }]
                    }
                })
            ),
        )
        .unwrap();
    }

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        codex_home: Some(codex_home.to_string_lossy().into_owned()),
        ..ClientRootsConfig::isolated_empty()
    };
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    let disc = core.discover_client_projects().unwrap();
    let names: Vec<&str> = disc.projects.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(disc.total_discovered, 2, "leaked noise: {names:?}");
    assert!(names.contains(&"real-app"));
    assert!(names.contains(&"gone-project"));

    // Watcher / topbar unimported badge MUST only count existing unimported directories on disk
    let sync = core.sync_tracked_projects_activity().unwrap();
    assert_eq!(sync.unimported_projects_count, 1);
}

#[test]
#[ignore = "Manual read-only live sanity check against real host client paths"]
fn host_live_readonly_discovery_sanity() {
    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path().join("data")).unwrap();
    let disc = core.discover_client_projects().unwrap();
    println!(
        "HOST DISCOVERY: total={}, new={}, scanned_clients={:?}",
        disc.total_discovered, disc.new_count, disc.scanned_clients
    );
    for p in &disc.projects {
        println!(
            "  - [{}] {} | path={} | exists={} | sessions={} | clients={:?} | 7d={:?} | titles={:?}",
            p.suggested_status.as_str(),
            p.name,
            p.root_path,
            p.exists_on_disk,
            p.session_count,
            p.sources,
            p.recent_activity_7d,
            p.recent_titles
        );
    }
    assert!(disc.total_discovered > 0);
}
