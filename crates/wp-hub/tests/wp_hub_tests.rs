use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tower::ServiceExt;
use wp_core::config::ClientRootsConfig;
use wp_core::dto::common::ClientSource;
use wp_core::dto::sync::DriftStatus;
use wp_core::WpCore;
use wp_hub::build_router;
use wp_hub::cli::{CliArgs, HubConfig};
use wp_hub::state::AppState;

static CLI_ENV_LOCK: Mutex<()> = Mutex::new(());
static GITHUB_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn isolated_roots(
    tmp: &Path,
) -> (
    ClientRootsConfig,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
) {
    let clients = tmp.join("clients");
    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let cindy_home = clients.join("Cindy").join("codex-home");
    let claude_home = clients.join(".claude");
    let claude_json = clients.join(".claude.json");
    let agents_skills = clients.join(".agents").join("skills");
    let t3_dir = clients.join("t3_export");

    std::fs::create_dir_all(gemini_root.join("config")).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::create_dir_all(cindy_home.join("sessions")).unwrap();
    std::fs::create_dir_all(&claude_home).unwrap();
    std::fs::create_dir_all(&agents_skills).unwrap();
    std::fs::create_dir_all(&t3_dir).unwrap();

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        agents_skills_dir: Some(agents_skills.to_string_lossy().into_owned()),
        gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
        antigravity_root: None,
        codex_home: Some(codex_home.to_string_lossy().into_owned()),
        cindy_home: Some(cindy_home.to_string_lossy().into_owned()),
        cindy_global_home: None,
        claude_home: Some(claude_home.to_string_lossy().into_owned()),
        claude_json_path: Some(claude_json.to_string_lossy().into_owned()),
        hermes_skills_dir: None,
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
    };
    (
        roots,
        gemini_root,
        codex_home,
        cindy_home,
        claude_json,
        agents_skills,
    )
}

async fn send_req(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let req = match body {
        Some(v) => Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&v).unwrap()))
            .unwrap(),
        None => Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, val)
}

async fn spawn_live_hub(state: AppState) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = build_router(state);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, handle)
}

fn find_or_build_wp_mcp_bin() -> PathBuf {
    let exe_name = if cfg!(windows) {
        "wp-mcp.exe"
    } else {
        "wp-mcp"
    };
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let target_root = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root.join("target"));
    let candidate = target_root.join("debug").join(exe_name);
    if candidate.is_file() {
        return candidate;
    }
    let status = Command::new("cargo")
        .args(["build", "-p", "wp-mcp"])
        .current_dir(workspace_root)
        .status()
        .expect("build wp-mcp");
    assert!(status.success(), "cargo build -p wp-mcp failed");
    assert!(
        candidate.is_file(),
        "wp-mcp binary missing at {candidate:?}"
    );
    candidate
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn cli_no_gui_open_and_missing_static_dir_fail_fast() {
    let _lock = CLI_ENV_LOCK.lock().unwrap();
    let prev = std::env::var("WP_NO_GUI_OPEN").ok();
    std::env::set_var("WP_NO_GUI_OPEN", "1");

    let tmp = TempDir::new().unwrap();
    let cfg = HubConfig::from_cli(CliArgs {
        data_dir: Some(tmp.path().join("data")),
        host: "127.0.0.1".to_string(),
        port: Some(0),
        static_dir: None,
        relay_url: None,
        relay_token: None,
        open: true,
    })
    .unwrap();
    assert!(cfg.no_gui_open);
    assert!(
        !cfg.open_browser,
        "WP_NO_GUI_OPEN=1 must suppress --open browser launch"
    );

    let err = HubConfig::from_cli(CliArgs {
        data_dir: Some(tmp.path().join("data")),
        host: "127.0.0.1".to_string(),
        port: None,
        static_dir: Some(tmp.path().join("nonexistent_dist")),
        relay_url: None,
        relay_token: None,
        open: false,
    })
    .unwrap_err();
    assert!(err.to_string().contains("does not exist"));

    match prev {
        Some(v) => std::env::set_var("WP_NO_GUI_OPEN", v),
        None => std::env::remove_var("WP_NO_GUI_OPEN"),
    }
}

#[tokio::test]
async fn rest_api_full_coverage_and_error_guards() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let (roots, gemini_root, codex_home, cindy_home, _claude_json, agents_skills) =
        isolated_roots(tmp.path());

    // Seed a skill in .agents/skills and a Cindy session in cindy_home
    let skill_dir = agents_skills.join("hub-test-skill");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: hub-test-skill\ndescription: Hub skill test\n---\nInstructions\n",
    )
    .unwrap();
    std::fs::write(
        cindy_home.join("sessions").join("s1.jsonl"),
        "{\"timestamp\":\"2026-11-25T09:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"hub-cindy-1\"}}\n{\"timestamp\":\"2026-11-25T09:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"HubSessionKeyword991\"}]}}\n",
    )
    .unwrap();

    // Seed a real git repo for project
    let repo_dir = tmp.path().join("demo_repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    run_git(&repo_dir, &["init"]);
    run_git(&repo_dir, &["config", "user.name", "Test User"]);
    run_git(&repo_dir, &["config", "user.email", "test@example.com"]);
    std::fs::write(repo_dir.join("README.md"), "# Demo Repo\n").unwrap();
    run_git(&repo_dir, &["add", "README.md"]);
    run_git(&repo_dir, &["commit", "-m", "init"]);

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let state = AppState::new(core, None, true);
    let app = build_router(state);

    // 1. Health + RSS
    let (st, health) = send_req(&app, Method::GET, "/api/v1/health", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    if cfg!(any(target_os = "windows", target_os = "linux")) {
        assert!(health["rss_bytes"].as_u64().unwrap() > 0);
    }

    // 2. Built-in HTML on / and /m + unknown /api/* 404 JSON
    let req_root = Request::builder().uri("/").body(Body::empty()).unwrap();
    let resp_root = app.clone().oneshot(req_root).await.unwrap();
    assert_eq!(resp_root.status(), StatusCode::OK);
    let root_ct = resp_root
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(root_ct.contains("text/html"));

    let (st, api_404) = send_req(&app, Method::GET, "/api/v1/nonexistent", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(api_404["error"]["kind"], "not_found");

    // 3. Ideas CRUD + empty-body incubate
    let (st, idea) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({ "title": "Hub Idea One", "body": "Details", "tags": ["rust"] })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let idea_id = idea["id"].as_str().unwrap().to_string();

    let (st, ideas) = send_req(&app, Method::GET, "/api/v1/ideas", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ideas.as_array().unwrap().len(), 1);

    let (st, _) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/ideas/{idea_id}"),
        Some(json!({ "title": "Hub Idea One Updated" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Empty body POST to incubate (OptionalJson)
    let (st, inc) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/ideas/{idea_id}/incubate"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let inc_proj_id = inc["project"]["id"].as_str().unwrap().to_string();

    // open-dir on project WITHOUT local_path -> 422
    let (st, err_422) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{inc_proj_id}/open-dir"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(err_422["error"]["kind"], "validation");

    // Delete a secondary idea
    let (st, idea2) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({ "title": "Disposable Idea" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/ideas/{}", idea2["id"].as_str().unwrap()),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    // 4. Create project bound to repo_dir + open-dir (200 opened=false under no_gui_open / 404)
    let (st, proj) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({
            "name": "Demo Repo Project",
            "slug": "demo-repo",
            "local_path": repo_dir.to_string_lossy(),
            "next_action": "wire endpoints"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let proj_id = proj["id"].as_str().unwrap().to_string();

    // Valid dir + no_gui_open=true -> 200 OK with opened=false and validated local_path
    let (st, open_ok) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/open-dir"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(open_ok["opened"], false);
    assert!(open_ok["local_path"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));

    // Missing dir on disk -> 404 (even when no_gui_open=true)
    let (st, missing_proj) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({
            "name": "Missing Path Proj",
            "slug": "missing-path",
            "local_path": tmp.path().join("does_not_exist").to_string_lossy()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, err_404) = send_req(
        &app,
        Method::POST,
        &format!(
            "/api/v1/projects/{}/open-dir",
            missing_proj["id"].as_str().unwrap()
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(err_404["error"]["kind"], "not_found");

    // 5. Handoff + Analytics + Review + Changelog + Capsule
    let (st, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/handoffs",
        Some(json!({
            "project_slug_or_path": "demo-repo",
            "summary_lines": ["Line 1", "Line 2", "Line 3"],
            "next_action": "check analytics",
            "client_source": "codex",
            "decision": "Use axum 0.8 route syntax."
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{proj_id}/analytics"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_req(&app, Method::GET, "/api/v1/analytics/global", None).await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{proj_id}/review"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, changelog) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/changelog"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(changelog["entries_count"].as_u64().unwrap() >= 1);

    let (st, capsule) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{proj_id}/capsule"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(capsule["capsule_text"]
        .as_str()
        .unwrap()
        .contains("demo-repo"));

    // 6. Git & Context endpoints
    std::fs::write(repo_dir.join("dirty.txt"), "uncommitted\n").unwrap();
    let (st, gstatus) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{proj_id}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(gstatus["dirty"], true);

    let (st, _) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/git/snapshot"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, wip) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/git/wip"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let wip_ref = wip["wip_ref"].as_str().unwrap().to_string();

    std::fs::write(repo_dir.join("README.md"), "# Overwritten\n").unwrap();
    let (st, _) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/git/wip-rollback"),
        Some(json!({ "wip_ref": wip_ref, "clean_extra_untracked": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("README.md"))
            .unwrap()
            .replace("\r\n", "\n"),
        "# Demo Repo\n"
    );

    let (st, _) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{proj_id}/context-health"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/slim"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, promo) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/promote"),
        Some(json!({
            "source_file": "decisions",
            "entry_text": "Always isolate test client directories.",
            "target_kind": "global_rule",
            "trigger_sync": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(promo["target_path"].as_str().is_some());

    // 7. Skills, Rules, Sync, MCP Register/Rollback
    let (st, disc) = send_req(&app, Method::POST, "/api/v1/skills/discover", None).await;
    assert_eq!(st, StatusCode::OK);
    let cpath = disc["skills"][0]["canonical_path"].as_str().unwrap();

    let (st, imp) = send_req(
        &app,
        Method::POST,
        "/api/v1/skills/import",
        Some(json!({ "canonical_paths": [cpath] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(imp["imported"].as_array().unwrap().len(), 1);

    let (st, skills) = send_req(&app, Method::GET, "/api/v1/skills", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(skills.as_array().unwrap().len(), 1);

    let (st, _) = send_req(
        &app,
        Method::PUT,
        "/api/v1/rules",
        Some(json!({ "content": "# Global Rules\n- Keep pure local.\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, preview) = send_req(&app, Method::POST, "/api/v1/sync/preview", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!preview["targets"].as_array().unwrap().is_empty());

    let (st, applied) = send_req(&app, Method::POST, "/api/v1/sync/apply", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!applied["applied_targets"].as_array().unwrap().is_empty());
    assert!(codex_home.join("AGENTS.md").is_file());
    assert!(gemini_root.join("GEMINI.md").is_file());

    let (st, _) = send_req(&app, Method::POST, "/api/v1/sync/rollback", None).await;
    assert_eq!(st, StatusCode::OK);

    let (st, mcp_reg) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp/register",
        Some(json!({ "clients": ["codex", "claude"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_reg["modified_files"].as_array().unwrap().len(), 2);

    let (st, _) = send_req(&app, Method::POST, "/api/v1/mcp/rollback", None).await;
    assert_eq!(st, StatusCode::OK);

    // 8. Sessions & Memory Search (including empty ?q= omitted)
    let (st, idx) = send_req(&app, Method::POST, "/api/v1/sessions/index", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(idx["indexed_files"], 1);

    let (st, empty_search) = send_req(&app, Method::GET, "/api/v1/sessions/search", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(empty_search["total"], 0);

    let (st, default_cindy_search) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/search?q=HubSessionKeyword991",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(default_cindy_search["total"], 0);

    let (st, found_sess) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/search?q=HubSessionKeyword991&client=cindy",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(found_sess["total"], 1);

    let (st, found_mem) = send_req(&app, Method::GET, "/api/v1/memory/search?q=axum", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!found_mem["hits"].as_array().unwrap().is_empty());

    // 9. Settings & Relay Config Guards (400 when URL/token unset)
    let (st, relay_unset) = send_req(&app, Method::POST, "/api/v1/relay/sync-now", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(relay_unset["error"]["code"], "relay_not_configured");

    let (st, settings) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(json!({ "relay_url": "http://127.0.0.1:18430", "stale_days": 5 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(settings["stale_days"], 5);
    assert_eq!(settings["relay_token_configured"], false);

    let (st, relay_no_tok) = send_req(&app, Method::POST, "/api/v1/relay/sync-now", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(relay_no_tok["error"]["code"], "relay_token_not_configured");
}

#[tokio::test]
async fn static_dir_serves_spa_while_guarding_api_404() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let static_dir = tmp.path().join("dist");
    std::fs::create_dir_all(&static_dir).unwrap();
    std::fs::write(static_dir.join("index.html"), "<html>SPA_INDEX</html>").unwrap();

    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    let state = AppState::new(core, Some(static_dir), true);
    let app = build_router(state);

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/projects/abc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = String::from_utf8(
        resp.into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(body.contains("SPA_INDEX"));

    // Unknown /api/* must STILL return 404 JSON, never index.html
    let (st, err) = send_req(&app, Method::GET, "/api/v1/unknown-route", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(err["error"]["kind"], "not_found");
}

#[test]
fn cli_empty_static_dir_resolves_to_none() {
    let _lock = CLI_ENV_LOCK.lock().unwrap();
    let tmp = TempDir::new().unwrap();

    let cfg_empty = HubConfig::from_cli(CliArgs {
        data_dir: Some(tmp.path().join("data")),
        host: "127.0.0.1".to_string(),
        port: Some(0),
        static_dir: Some(PathBuf::from("")),
        relay_url: None,
        relay_token: None,
        open: false,
    })
    .unwrap();
    assert!(cfg_empty.explicit_static_dir.is_none());

    let cfg_ws = HubConfig::from_cli(CliArgs {
        data_dir: Some(tmp.path().join("data")),
        host: "127.0.0.1".to_string(),
        port: Some(0),
        static_dir: Some(PathBuf::from("   ")),
        relay_url: None,
        relay_token: None,
        open: false,
    })
    .unwrap();
    assert!(cfg_ws.explicit_static_dir.is_none());
    assert!(wp_hub::static_files::resolve_static_dir(Some(PathBuf::from(""))).is_none());
}

#[test]
fn cli_and_binary_accept_empty_wp_static_dir_and_wp_data_dir_env_vars() {
    let _lock = CLI_ENV_LOCK.lock().unwrap();
    let prev_static = std::env::var_os("WP_STATIC_DIR");
    let prev_data = std::env::var_os("WP_DATA_DIR");
    let expected_default_data = wp_core::config::default_data_root().unwrap();

    for empty_val in ["", "   "] {
        std::env::set_var("WP_STATIC_DIR", empty_val);
        std::env::set_var("WP_DATA_DIR", empty_val);

        let parsed = <CliArgs as clap::Parser>::try_parse_from(["wp-hub"])
            .expect("CliArgs::try_parse_from must accept empty WP_STATIC_DIR and WP_DATA_DIR");
        let cfg = HubConfig::from_cli(parsed).unwrap();
        assert!(
            cfg.explicit_static_dir.is_none(),
            "empty/whitespace WP_STATIC_DIR={empty_val:?} must fall back to embedded SPA"
        );
        assert_eq!(
            cfg.data_dir, expected_default_data,
            "empty/whitespace WP_DATA_DIR={empty_val:?} must fall back to default_data_root()"
        );
    }

    match prev_static {
        Some(v) => std::env::set_var("WP_STATIC_DIR", v),
        None => std::env::remove_var("WP_STATIC_DIR"),
    }
    match prev_data {
        Some(v) => std::env::set_var("WP_DATA_DIR", v),
        None => std::env::remove_var("WP_DATA_DIR"),
    }

    let bin = env!("CARGO_BIN_EXE_wp-hub");

    // Verify compiled wp-hub binary accepts WP_DATA_DIR="" and WP_STATIC_DIR="" without exit 2
    let ver_out = Command::new(bin)
        .arg("--version")
        .env("WP_DATA_DIR", "")
        .env("WP_STATIC_DIR", "")
        .output()
        .expect("run wp-hub --version");
    assert!(
        ver_out.status.success(),
        "wp-hub --version with empty WP_DATA_DIR/WP_STATIC_DIR failed ({:?}): {}",
        ver_out.status.code(),
        String::from_utf8_lossy(&ver_out.stderr)
    );

    // Verify compiled wp-hub daemon starts cleanly with WP_STATIC_DIR="" and serves embedded SPA
    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("hub_data");
    let child = Command::new(bin)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .env("WP_STATIC_DIR", "")
        .env("WP_NO_GUI_OPEN", "1")
        .env("WP_ISOLATED_CLIENTS", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn wp-hub binary");
    let mut guard = ChildGuard(child);
    let stderr = guard.0.stderr.take().expect("stderr piped");
    let mut reader = BufReader::new(stderr);

    let mut bound_addr: Option<SocketAddr> = None;
    let mut stderr_log = String::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read wp-hub stderr");
        if n == 0 {
            break;
        }
        stderr_log.push_str(&line);
        if let Some(rest) = line.split("wp-hub listening on http://").nth(1) {
            if let Some(addr_str) = rest.split_whitespace().next() {
                bound_addr = addr_str.parse::<SocketAddr>().ok();
                if bound_addr.is_some() {
                    break;
                }
            }
        }
    }

    let addr = bound_addr.unwrap_or_else(|| {
        let status = guard.0.wait().ok();
        panic!("wp-hub failed to start with WP_STATIC_DIR=\"\" (status={status:?}):\n{stderr_log}");
    });

    for path in ["/", "/m"] {
        let resp = http_raw_request(addr, "GET", path, None);
        assert!(
            resp.starts_with("HTTP/1.1 200"),
            "expected 200 on {path} with WP_STATIC_DIR=\"\", got:\n{resp}"
        );
        assert!(
            resp.contains("id=\"root\""),
            "expected embedded SPA HTML on {path}"
        );
    }
}

#[tokio::test]
async fn embedded_spa_serves_routes_and_static_dir_overrides() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    let state = AppState::new(core, None, true);
    let app = build_router(state);

    assert!(
        wp_hub::static_files::has_embedded_spa(),
        "web/dist must be built before running embedded SPA tests"
    );

    // 1. Embedded index.html on /, /m, and SPA route /projects/abc
    let mut index_html = String::new();
    for path in ["/", "/m", "/projects/abc"] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "path={path}");
        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(ct.contains("text/html"), "path={path} ct={ct}");
        let body = String::from_utf8(
            resp.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("id=\"root\""), "path={path}");
        if path == "/" {
            index_html = body;
        }
    }

    // 2. PWA assets: manifest.webmanifest, sw.js, icon.svg, and built /assets/*.js
    let manifest_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/manifest.webmanifest")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(manifest_resp.status(), StatusCode::OK);
    let manifest_ct = manifest_resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        manifest_ct.contains("application/manifest+json"),
        "manifest ct={manifest_ct}"
    );
    let manifest_bytes = manifest_resp
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let manifest_json: Value = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(manifest_json["start_url"], "/m");

    let sw_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/sw.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sw_resp.status(), StatusCode::OK);
    let sw_ct = sw_resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(sw_ct.contains("javascript"), "sw ct={sw_ct}");

    let icon_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/icon.svg")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(icon_resp.status(), StatusCode::OK);
    let icon_ct = icon_resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(icon_ct.contains("image/svg+xml"), "icon ct={icon_ct}");

    let js_start = index_html
        .find("/assets/")
        .expect("index.html should reference /assets/*.js");
    let js_end = index_html[js_start..]
        .find('"')
        .map(|i| js_start + i)
        .unwrap();
    let js_path = &index_html[js_start..js_end];
    let js_resp = app
        .clone()
        .oneshot(Request::builder().uri(js_path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(js_resp.status(), StatusCode::OK, "js={js_path}");

    // 3. Missing file with extension returns 404, and /api/v1/unknown returns 404 JSON
    let missing_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/missing-file.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    let (st, api_err) = send_req(&app, Method::GET, "/api/v1/unknown", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(api_err["error"]["kind"], "not_found");

    // 4. Explicit static_dir overrides embedded web/dist
    let override_dir = tmp.path().join("override_dist");
    std::fs::create_dir_all(&override_dir).unwrap();
    std::fs::write(
        override_dir.join("index.html"),
        "<html>OVERRIDE_PRIORITY_HTML</html>",
    )
    .unwrap();
    let core2 = WpCore::open_with_roots(
        tmp.path().join("data2"),
        ClientRootsConfig::isolated_empty(),
    )
    .unwrap();
    let app_override = build_router(AppState::new(core2, Some(override_dir), true));
    let ov_resp = app_override
        .oneshot(Request::builder().uri("/m").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(ov_resp.status(), StatusCode::OK);
    let ov_body = String::from_utf8(
        ov_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(ov_body.contains("OVERRIDE_PRIORITY_HTML"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_http_streamable_and_legacy_sse_plus_wp_mcp_bridge_and_live_events() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let (roots, _gemini_root, _codex_home, _cindy_home, _claude_json, _agents_skills) =
        isolated_roots(tmp.path());

    let proj_dir = tmp.path().join("sync_proj");
    std::fs::create_dir_all(&proj_dir).unwrap();
    std::fs::write(
        proj_dir.join("AGENTS.md"),
        "# Custom Header\nKeep my handwritten instructions.\n",
    )
    .unwrap();
    std::fs::write(proj_dir.join("AGENTS.md.xdt-managed"), "xdt-keep").unwrap();

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    core.create_project(wp_core::dto::projects::CreateProjectRequest {
        name: "Dual Channel Proj".to_string(),
        slug: Some("dual-proj".to_string()),
        description: None,
        status: None,
        next_action: None,
        local_path: Some(proj_dir.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();

    let state = AppState::new(core, None, true);
    let (addr, server_handle) = spawn_live_hub(state).await;
    let hub_url = format!("http://{addr}");

    // 1. Connect blocking SSE listener to /api/v1/events
    let mut events_stream = TcpStream::connect(addr).unwrap();
    events_stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    events_stream
        .write_all(
            b"GET /api/v1/events HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n",
        )
        .unwrap();
    events_stream.flush().unwrap();
    let mut events_reader = BufReader::new(events_stream);
    // Read HTTP response headers
    loop {
        let mut hline = String::new();
        events_reader.read_line(&mut hline).unwrap();
        if hline == "\r\n" || hline.is_empty() {
            break;
        }
    }

    // 2. Test Streamable HTTP POST /mcp, DELETE /mcp, GET /mcp (405)
    let resp_get = http_raw_request(addr, "GET", "/mcp", None);
    assert!(resp_get.starts_with("HTTP/1.1 405"));
    let resp_del = http_raw_request(addr, "DELETE", "/mcp", None);
    assert!(resp_del.starts_with("HTTP/1.1 204"));

    let init_resp = http_raw_request(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        })),
    );
    assert!(init_resp.starts_with("HTTP/1.1 200"));
    assert!(init_resp.to_ascii_lowercase().contains("mcp-session-id:"));

    let notif_resp = http_raw_request(
        addr,
        "POST",
        "/mcp",
        Some(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
    );
    assert!(notif_resp.starts_with("HTTP/1.1 202"));

    // 3. Test Legacy SSE GET /sse -> POST /mcp/message?sessionId=...
    let mut mcp_sse_stream = TcpStream::connect(addr).unwrap();
    mcp_sse_stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    mcp_sse_stream
        .write_all(b"GET /sse HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n")
        .unwrap();
    mcp_sse_stream.flush().unwrap();
    let mut mcp_sse_reader = BufReader::new(mcp_sse_stream);
    loop {
        let mut hline = String::new();
        mcp_sse_reader.read_line(&mut hline).unwrap();
        if hline == "\r\n" || hline.is_empty() {
            break;
        }
    }
    let endpoint_data = read_next_sse_event_data(&mut mcp_sse_reader, "endpoint");
    assert!(endpoint_data.starts_with("/mcp/message?sessionId="));

    let msg_resp = http_raw_request(
        addr,
        "POST",
        &endpoint_data,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "tools/call",
            "params": {
                "name": "capture_idea",
                "arguments": { "title": "Idea via Legacy SSE" }
            }
        })),
    );
    assert!(msg_resp.starts_with("HTTP/1.1 202"));
    let sse_msg_data = read_next_sse_event_data(&mut mcp_sse_reader, "message");
    let sse_msg_json: Value = serde_json::from_str(&sse_msg_data).unwrap();
    assert_eq!(sse_msg_json["id"], 99);
    assert_eq!(sse_msg_json["result"]["isError"], false);

    // /api/v1/events should have received idea_created from Legacy SSE call
    let ev1 = read_next_sse_event_data(&mut events_reader, "idea_created");
    assert!(ev1.contains("Idea via Legacy SSE"));

    // 4. Spawn real wp-mcp binary pointing at live wp-hub
    let wp_mcp_path = find_or_build_wp_mcp_bin();
    let inputs = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "capture_idea",
                "arguments": { "title": "Idea via wp-mcp Online" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "handoff_update",
                "arguments": {
                    "project_slug_or_path": "dual-proj",
                    "summary_lines": [
                        "Completed M3 hub bridge",
                        "Synced managed block across 3 targets",
                        "Ready for M4 UI integration"
                    ],
                    "next_action": "build web SPA",
                    "client_source": "claude"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "get_project_context",
                "arguments": { "project_slug_or_path": "nonexistent-project-404" }
            }
        }),
    ];

    let output = tokio::task::spawn_blocking(move || {
        let mut child = Command::new(wp_mcp_path)
            .arg("--data-dir")
            .arg(&data_dir)
            .arg("--hub-url")
            .arg(&hub_url)
            .env("WP_ISOLATED_CLIENTS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            let mut stdin = child.stdin.take().unwrap();
            for item in &inputs {
                writeln!(stdin, "{}", serde_json::to_string(item).unwrap()).unwrap();
            }
            stdin.flush().unwrap();
        }
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap();

    assert!(output.status.success());
    let stdout_str = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<Value> = stdout_str
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4, "notification must produce zero lines");
    assert_eq!(lines[1]["result"]["isError"], false);
    assert_eq!(lines[2]["result"]["isError"], false);
    // 404 from wp-hub must propagate as isError: true
    assert_eq!(lines[3]["result"]["isError"], true);

    // /api/v1/events received idea_created + handoff_created from wp-mcp -> wp-hub!
    let ev2 = read_next_sse_event_data(&mut events_reader, "idea_created");
    assert!(ev2.contains("Idea via wp-mcp Online"));
    let ev3 = read_next_sse_event_data(&mut events_reader, "handoff_created");
    assert!(ev3.contains(ClientSource::Claude.as_str()));

    // Verify dual-channel sync preserved handwritten AGENTS.md & xdt-managed, and sync_preview reports InSync!
    let agents_md = std::fs::read_to_string(proj_dir.join("AGENTS.md")).unwrap();
    assert!(agents_md.contains("Keep my handwritten instructions."));
    assert!(agents_md.contains("Completed M3 hub bridge"));
    assert_eq!(
        std::fs::read_to_string(proj_dir.join("AGENTS.md.xdt-managed")).unwrap(),
        "xdt-keep"
    );

    let prev_resp = http_raw_request(
        addr,
        "POST",
        "/api/v1/sync/preview",
        Some(&json!({ "project_id": "dual-proj" })),
    );
    let prev_body = prev_resp.split("\r\n\r\n").nth(1).unwrap();
    let prev_json: wp_core::dto::sync::SyncPreviewResponse =
        serde_json::from_str(prev_body).unwrap();
    assert_eq!(prev_json.targets.len(), 3);
    assert!(prev_json
        .targets
        .iter()
        .all(|t| t.drift_status == DriftStatus::InSync));

    server_handle.abort();
}

fn http_raw_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let body_bytes = json_body
        .map(|v| serde_json::to_vec(v).unwrap())
        .unwrap_or_default();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if json_body.is_some() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body_bytes.len()
        ));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).unwrap();
    }
    stream.flush().unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    resp
}

fn read_next_sse_event_data(reader: &mut BufReader<TcpStream>, expected_event: &str) -> String {
    loop {
        let mut event_name = String::new();
        let mut data_lines = Vec::new();
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("read SSE line");
            assert!(
                n > 0,
                "SSE stream closed while waiting for '{expected_event}'"
            );
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() {
                break;
            }
            if let Some(ev) = trimmed.strip_prefix("event:") {
                event_name = ev.trim().to_string();
            } else if let Some(d) = trimmed.strip_prefix("data:") {
                data_lines.push(d.trim().to_string());
            }
        }
        if event_name == expected_event {
            return data_lines.join("\n");
        }
    }
}

#[tokio::test]
async fn m5_relay_sync_unreachable_preserves_db_and_accepts_empty_or_json_body() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");

    // Pick a closed port by binding then dropping listener
    let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);

    let overrides = wp_core::config::RelayRuntimeOverrides {
        relay_url: Some(format!("http://127.0.0.1:{dead_port}")),
        relay_token: Some("synthetic-test-token-123".to_string()),
    };
    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty())
        .unwrap()
        .with_relay_overrides(overrides);
    let state = AppState::new(core, None, true);
    let app = build_router(state);

    let (st, settings) = send_req(&app, Method::GET, "/api/v1/settings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        settings["relay_url"],
        format!("http://127.0.0.1:{dead_port}")
    );
    assert_eq!(settings["relay_token_configured"], true);
    assert!(!settings.to_string().contains("synthetic-test-token-123"));

    // config.toml must NEVER persist runtime WP_RELAY_TOKEN
    let config_toml = std::fs::read_to_string(data_dir.join("config.toml")).unwrap();
    assert!(!config_toml.contains("synthetic-test-token-123"));

    let (st, idea) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({ "title": "Local Before Offline Sync" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    // Empty body (as sent by web/src/api/client.ts)
    let (st_empty, err_empty) = send_req(&app, Method::POST, "/api/v1/relay/sync-now", None).await;
    assert!(st_empty.as_u16() >= 400);
    assert_eq!(err_empty["error"]["code"], "relay_sync_failed");

    // `{}` JSON body (as sent by Python E2E)
    let (st_json, err_json) = send_req(
        &app,
        Method::POST,
        "/api/v1/relay/sync-now",
        Some(json!({})),
    )
    .await;
    assert!(st_json.as_u16() >= 400);
    assert_eq!(err_json["error"]["code"], "relay_sync_failed");

    // Local idea remains intact
    let (st_list, list) = send_req(&app, Method::GET, "/api/v1/ideas", None).await;
    assert_eq!(st_list, StatusCode::OK);
    assert!(list
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["id"] == idea["id"]));
}

#[tokio::test]
async fn m5_relay_bidirectional_sync_sanitizes_paths_and_emits_sse() {
    use axum::extract::State as AxumState;
    use axum::http::HeaderMap;
    use axum::routing::post as axum_post;
    use axum::{Json as AxumJson, Router as AxumRouter};
    use wp_core::dto::relay::{RelayIdeaDto, RelayNoteDto, RelaySyncRequest, RelaySyncResponse};

    #[derive(Clone)]
    struct MockRelayState {
        expected_token: String,
        captured_requests: std::sync::Arc<Mutex<Vec<RelaySyncRequest>>>,
    }

    async fn mock_sync(
        AxumState(st): AxumState<MockRelayState>,
        headers: HeaderMap,
        AxumJson(req): AxumJson<RelaySyncRequest>,
    ) -> Result<AxumJson<RelaySyncResponse>, StatusCode> {
        let auth = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if auth != format!("Bearer {}", st.expected_token) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let first_sync = req.since_seq == 0;
        st.captured_requests.lock().unwrap().push(req);
        if first_sync {
            Ok(AxumJson(RelaySyncResponse {
                latest_seq: 2,
                remote_ideas: vec![RelayIdeaDto {
                    id: "remote-idea-1".to_string(),
                    seq: 1,
                    title: "Mobile Captured Idea".to_string(),
                    body: "From phone".to_string(),
                    tags: vec!["mobile".to_string()],
                    source_device: Some("phone".to_string()),
                    status: wp_core::dto::common::IdeaStatus::Inbox,
                    created_at: "2026-11-25T10:00:00Z".to_string(),
                }],
                remote_notes: vec![RelayNoteDto {
                    id: "remote-note-1".to_string(),
                    seq: 2,
                    project_slug: "secret-path-proj".to_string(),
                    content: "Check mobile note".to_string(),
                    source_device: Some("phone".to_string()),
                    created_at: "2026-11-25T10:01:00Z".to_string(),
                }],
            }))
        } else {
            Ok(AxumJson(RelaySyncResponse {
                latest_seq: 2,
                remote_ideas: vec![],
                remote_notes: vec![],
            }))
        }
    }

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let secret_proj_dir = tmp.path().join("super-secret-workspace-dir");
    std::fs::create_dir_all(&secret_proj_dir).unwrap();

    let captured = std::sync::Arc::new(Mutex::new(Vec::new()));
    let mock_state = MockRelayState {
        expected_token: "wp-e2e-synthetic-token-abc".to_string(),
        captured_requests: captured.clone(),
    };
    let mock_router = AxumRouter::new()
        .route("/api/v1/sync", axum_post(mock_sync))
        .with_state(mock_state);
    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let relay_handle = tokio::spawn(async move {
        axum::serve(relay_listener, mock_router).await.unwrap();
    });

    let overrides = wp_core::config::RelayRuntimeOverrides {
        relay_url: Some(format!("http://{relay_addr}")),
        relay_token: Some("wp-e2e-synthetic-token-abc".to_string()),
    };
    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty())
        .unwrap()
        .with_relay_overrides(overrides);
    let state = AppState::new(core, None, true);
    let mut sse_rx = state.events.subscribe();
    let app = build_router(state.clone());

    let (st, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({
            "name": "Secret Path Proj",
            "slug": "secret-path-proj",
            "local_path": secret_proj_dir.to_string_lossy(),
            "next_action": format!("Inspect {}", secret_proj_dir.display())
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({
            "title": "Desktop Idea",
            "body": format!("Located in {}", data_dir.display())
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    // 1st sync pulls remote idea + note and pushes sanitized snapshot
    let (st, sync_res) = send_req(&app, Method::POST, "/api/v1/relay/sync-now", None).await;
    assert_eq!(st, StatusCode::OK, "sync failed: {sync_res}");
    assert_eq!(sync_res["pulled_ideas"], 1);
    assert_eq!(sync_res["pulled_notes"], 1);
    assert_eq!(sync_res["pushed_projects"], 1);
    assert_eq!(sync_res["latest_seq"], 2);

    // Verify captured sync request sanitized local_path and data_dir
    {
        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].since_seq, 0);
        let serialized = serde_json::to_string(&reqs[0]).unwrap();
        assert!(!serialized.contains(&*secret_proj_dir.to_string_lossy()));
        assert!(!serialized.contains(&*data_dir.to_string_lossy()));
    }

    // Verify SSE emitted IdeaCreated and SyncCompleted
    let mut saw_idea = false;
    let mut saw_sync = false;
    while let Ok(ev) = sse_rx.try_recv() {
        match ev {
            wp_core::dto::common::HubEvent::IdeaCreated { idea_id, .. }
                if idea_id == "remote-idea-1" =>
            {
                saw_idea = true;
            }
            wp_core::dto::common::HubEvent::SyncCompleted { .. } => {
                saw_sync = true;
            }
            _ => {}
        }
    }
    assert!(saw_idea, "expected SSE IdeaCreated for pulled remote idea");
    assert!(saw_sync, "expected SSE SyncCompleted");

    // 2nd sync sends since_seq == 2 and pulls 0 new items
    let (st2, sync_res2) = send_req(
        &app,
        Method::POST,
        "/api/v1/relay/sync-now",
        Some(json!({})),
    )
    .await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(sync_res2["pulled_ideas"], 0);
    assert_eq!(sync_res2["pulled_notes"], 0);
    assert_eq!(sync_res2["latest_seq"], 2);
    {
        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].since_seq, 2);
    }

    relay_handle.abort();
}

#[tokio::test]
async fn http_skill_promotion_collision_409_and_t3_regular_file_422() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let state = AppState::new(core, None, true);
    let app = build_router(state);

    let (st, proj) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({ "name": "Collision Hub Proj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let proj_id = proj["id"].as_str().unwrap();

    // 1. First skill promotion -> 200 OK
    let (st1, p1) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/promote"),
        Some(json!({
            "source_file": "memory",
            "entry_text": "First skill body",
            "target_kind": "skill",
            "skill_name": "hub-collision-skill",
            "title": "Hub Collision Skill",
            "trigger_sync": false
        })),
    )
    .await;
    assert_eq!(st1, StatusCode::OK);
    assert_eq!(p1["deduplicated"], false);
    let skill_path = PathBuf::from(p1["target_path"].as_str().unwrap());
    let first_bytes = std::fs::read(&skill_path).unwrap();

    // 2. Identical promotion -> 200 OK, deduplicated == true
    let (st_dup, p_dup) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/promote"),
        Some(json!({
            "source_file": "memory",
            "entry_text": "First skill body",
            "target_kind": "skill",
            "skill_name": "hub-collision-skill",
            "title": "Hub Collision Skill",
            "trigger_sync": false
        })),
    )
    .await;
    assert_eq!(st_dup, StatusCode::OK);
    assert_eq!(p_dup["deduplicated"], true);
    assert_eq!(std::fs::read(&skill_path).unwrap(), first_bytes);

    // 3. Conflicting promotion on same skill_name -> 409 Conflict + bytes preserved
    let (st2, p2) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/promote"),
        Some(json!({
            "source_file": "memory",
            "entry_text": "Second skill body",
            "target_kind": "skill",
            "skill_name": "hub-collision-skill",
            "title": "Hub Collision Skill",
            "trigger_sync": false
        })),
    )
    .await;
    assert_eq!(st2, StatusCode::CONFLICT);
    assert_eq!(p2["error"]["kind"], "conflict");
    assert_eq!(std::fs::read(&skill_path).unwrap(), first_bytes);

    // 4. PUT /api/v1/settings with t3_export_dir pointing to regular file -> 422 Validation
    let reg_file = tmp.path().join("t3_file.txt");
    std::fs::write(&reg_file, "file").unwrap();
    let (st_set, set_err) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(json!({ "t3_export_dir": reg_file.to_string_lossy() })),
    )
    .await;
    assert_eq!(st_set, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(set_err["error"]["kind"], "validation");
}

#[tokio::test]
async fn regression_t5_hub_preflight_markers_search_limits_and_mcp_protocol_version() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let block_repo = tmp.path().join("block_repo");
    std::fs::create_dir_all(&block_repo).unwrap();
    std::fs::write(block_repo.join(".agent"), "regular-file").unwrap();

    let cfg = wp_core::config::AppConfig {
        client_roots: wp_core::config::ClientRootsConfig::isolated_empty(),
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    let proj = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "HTTP T5 Proj".to_string(),
            slug: Some("http-t5".to_string()),
            description: None,
            status: Some(wp_core::dto::common::ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(block_repo.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();
    let app = build_router(AppState::new(core, None, true));

    // T5-GAP-01 HTTP: regular `.agent` returns 422 Validation and leaves 0 persisted handoffs
    let (st_ho, ho_err) = send_req(
        &app,
        Method::POST,
        "/api/v1/handoffs",
        Some(json!({
            "project_slug_or_path": "http-t5",
            "summary_lines": ["A", "B", "C"],
            "client_source": "codex"
        })),
    )
    .await;
    assert_eq!(st_ho, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(ho_err["error"]["kind"], "validation");
    let (st_list, list_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/projects/http-t5/handoffs?limit=18446744073709551615",
        None,
    )
    .await;
    assert_eq!(st_list, StatusCode::OK);
    assert_eq!(list_val.as_array().unwrap().len(), 0);

    // T5-GAP-02 HTTP: PUT /api/v1/rules rejects marker injection with 422
    let (st_rules, rules_err) = send_req(
        &app,
        Method::PUT,
        "/api/v1/rules",
        Some(json!({ "content": "# Rules\n<!-- WORK_PLATFORM:MANAGED:END -->\n" })),
    )
    .await;
    assert_eq!(st_rules, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(rules_err["error"]["kind"], "validation");

    // T5-GAP-09 HTTP: 2000 short tokens in GET /api/v1/ideas?q= returns 200
    let long_q = vec!["a"; 2000].join("+");
    let (st_search, _) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/ideas?q={long_q}"),
        None,
    )
    .await;
    assert_eq!(st_search, StatusCode::OK);

    // T5-GAP-12 HTTP: /mcp respects negotiated 2024-11-05 (omits structuredContent) vs 2025-03-26 (includes it)
    let init_2024 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/mcp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "method": "initialize",
                        "params": { "protocolVersion": "2024-11-05" }
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(init_2024.status(), StatusCode::OK);
    let sid_2024 = init_2024
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    let call_2024 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/mcp")
                .header(header::CONTENT_TYPE, "application/json")
                .header("mcp-session-id", &sid_2024)
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 2,
                        "method": "tools/call",
                        "params": {
                            "name": "get_project_context",
                            "arguments": { "project_slug_or_path": proj.slug }
                        }
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(call_2024.status(), StatusCode::OK);
    let body_2024: Value =
        serde_json::from_slice(&call_2024.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body_2024["result"]["isError"], false);
    assert!(
        body_2024["result"].get("structuredContent").is_none(),
        "2024-11-05 session must omit structuredContent: {body_2024}"
    );

    let init_2025 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/mcp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 3,
                        "method": "initialize",
                        "params": { "protocolVersion": "2025-03-26" }
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let sid_2025 = init_2025
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let call_2025 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/mcp")
                .header(header::CONTENT_TYPE, "application/json")
                .header("mcp-session-id", &sid_2025)
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 4,
                        "method": "tools/call",
                        "params": {
                            "name": "get_project_context",
                            "arguments": { "project_slug_or_path": "http-t5" }
                        }
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let body_2025: Value =
        serde_json::from_slice(&call_2025.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(body_2025["result"].get("structuredContent").is_some());
}

#[tokio::test]
async fn regression_t5_gap04_hub_sync_now_drains_105_local_ideas_across_batches() {
    use axum::extract::State as AxumState;
    use axum::routing::post as axum_post;
    use axum::{Json as AxumJson, Router as AxumRouter};
    use wp_core::dto::ideas::CreateIdeaRequest;
    use wp_core::dto::relay::{RelaySyncRequest, RelaySyncResponse};

    #[derive(Clone)]
    struct BatchRelayState {
        batches: std::sync::Arc<Mutex<Vec<Vec<String>>>>,
    }

    async fn handle_sync(
        AxumState(st): AxumState<BatchRelayState>,
        AxumJson(req): AxumJson<RelaySyncRequest>,
    ) -> AxumJson<RelaySyncResponse> {
        let titles = req.local_ideas.into_iter().map(|i| i.title).collect();
        st.batches.lock().unwrap().push(titles);
        AxumJson(RelaySyncResponse {
            latest_seq: 0,
            remote_ideas: vec![],
            remote_notes: vec![],
        })
    }

    let batches = std::sync::Arc::new(Mutex::new(Vec::new()));
    let router = AxumRouter::new()
        .route("/api/v1/sync", axum_post(handle_sync))
        .with_state(BatchRelayState {
            batches: batches.clone(),
        });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let tmp = TempDir::new().unwrap();
    let overrides = wp_core::config::RelayRuntimeOverrides {
        relay_url: Some(format!("http://{addr}")),
        relay_token: Some("wp-e2e-synthetic-token-batch".to_string()),
    };
    let core = WpCore::open_with_roots(
        tmp.path().join("data"),
        wp_core::config::ClientRootsConfig::isolated_empty(),
    )
    .unwrap()
    .with_relay_overrides(overrides);
    for i in 1..=105 {
        core.create_idea(CreateIdeaRequest {
            title: Some(format!("Batch Idea {i:03}")),
            source: Some("local".to_string()),
            ..Default::default()
        })
        .unwrap();
    }

    let app = build_router(AppState::new(core, None, true));
    let (st, _) = send_req(&app, Method::POST, "/api/v1/relay/sync-now", None).await;
    assert_eq!(st, StatusCode::OK);

    {
        let recorded = batches.lock().unwrap();
        assert_eq!(recorded.len(), 2, "expected 2 batches for 105 ideas");
        assert_eq!(recorded[0].len(), 100);
        assert_eq!(recorded[1].len(), 5);
        assert_eq!(recorded[0][0], "Batch Idea 001");
        assert_eq!(recorded[1][4], "Batch Idea 105");
    }

    // Next sync-now sends 0 local ideas
    let (st2, _) = send_req(&app, Method::POST, "/api/v1/relay/sync-now", None).await;
    assert_eq!(st2, StatusCode::OK);
    let recorded2 = batches.lock().unwrap();
    assert_eq!(recorded2.len(), 3);
    assert!(recorded2[2].is_empty());

    handle.abort();
}

#[tokio::test]
#[allow(clippy::permissions_set_readonly_false)]
async fn regression_t5_iter2_http_rollback_dir_targets_markers_and_analytics() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_dir = tmp.path().join("codex");
    let cindy_dir = tmp.path().join("cindy");
    let t3_dir = tmp.path().join("t3");
    let repo_dir = tmp.path().join("ro_repo");
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::create_dir_all(&cindy_dir).unwrap();
    std::fs::create_dir_all(&t3_dir).unwrap();
    std::fs::create_dir_all(repo_dir.join(".agent").join("rules")).unwrap();

    // Directory targets for T5-ITER2-02 & T5-ITER2-03
    std::fs::create_dir_all(t3_dir.join("work-platform-rules.md")).unwrap();
    std::fs::create_dir_all(codex_dir.join("config.toml")).unwrap();

    let codex_agents = codex_dir.join("AGENTS.md");
    let cindy_agents = cindy_dir.join("AGENTS.md");
    let orig_codex = b"# Orig Codex\n";
    let orig_cindy = b"# Orig Cindy\n";
    std::fs::write(&codex_agents, orig_codex).unwrap();
    std::fs::write(&cindy_agents, orig_cindy).unwrap();

    let repo_agents = repo_dir.join("AGENTS.md");
    let repo_gemini = repo_dir.join("GEMINI.md");
    let repo_rules = repo_dir
        .join(".agent")
        .join("rules")
        .join("work-platform.md");
    let orig_repo_agents = b"# Orig Repo AGENTS\n";
    let orig_repo_gemini = b"# Orig Repo GEMINI\n";
    let orig_repo_rules = b"# Orig Repo Rules\n";
    std::fs::write(&repo_agents, orig_repo_agents).unwrap();
    std::fs::write(&repo_gemini, orig_repo_gemini).unwrap();
    std::fs::write(&repo_rules, orig_repo_rules).unwrap();

    let cfg = wp_core::config::AppConfig {
        client_roots: wp_core::config::ClientRootsConfig {
            use_system_defaults: false,
            codex_home: Some(codex_dir.to_string_lossy().into_owned()),
            cindy_home: Some(cindy_dir.to_string_lossy().into_owned()),
            t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
            ..wp_core::config::ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    core.update_global_rules(wp_core::dto::sync::UpdateGlobalRulesRequest {
        content: "- Global rule\n".to_string(),
    })
    .unwrap();
    let app = build_router(AppState::new(core, None, true));

    // T5-ITER2-02 HTTP: sync/preview returns 200 (corrupted_marker), sync/apply returns 422
    let (st_prev, prev_val) =
        send_req(&app, Method::POST, "/api/v1/sync/preview", Some(json!({}))).await;
    assert_eq!(st_prev, StatusCode::OK);
    let t3_entry = prev_val["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["target_id"] == "t3_global")
        .unwrap();
    assert_eq!(t3_entry["drift_status"], "corrupted_marker");

    let (st_apply_dir, apply_dir_err) =
        send_req(&app, Method::POST, "/api/v1/sync/apply", Some(json!({}))).await;
    assert_eq!(st_apply_dir, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(apply_dir_err["error"]["kind"], "validation");

    // T5-ITER2-03 HTTP: mcp/register returns 422 when codex/config.toml is a directory
    let (st_mcp_dir, mcp_dir_err) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp/register",
        Some(json!({ "clients": ["codex"] })),
    )
    .await;
    assert_eq!(st_mcp_dir, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(mcp_dir_err["error"]["kind"], "validation");

    // T5-ITER2-01 HTTP (sync/apply): cindy/AGENTS.md unmodifiable restores codex/AGENTS.md byte-for-byte
    #[cfg(windows)]
    {
        let mut p = std::fs::metadata(&cindy_agents).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&cindy_agents, p).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&cindy_dir).unwrap().permissions();
        p.set_mode(0o555);
        std::fs::set_permissions(&cindy_dir, p).unwrap();
    }

    let (st_apply_fail, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/sync/apply",
        Some(json!({ "target_ids": ["codex_global", "cindy_global"] })),
    )
    .await;
    assert_eq!(st_apply_fail, StatusCode::INTERNAL_SERVER_ERROR);

    #[cfg(windows)]
    {
        let mut p = std::fs::metadata(&cindy_agents).unwrap().permissions();
        p.set_readonly(false);
        std::fs::set_permissions(&cindy_agents, p).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&cindy_dir).unwrap().permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(&cindy_dir, p).unwrap();
    }
    assert_eq!(std::fs::read(&codex_agents).unwrap(), orig_codex);
    assert_eq!(std::fs::read(&cindy_agents).unwrap(), orig_cindy);

    // T5-ITER2-04 HTTP: marker injection rejected with 422 in create/update/incubate
    let (st_evil_p, evil_p_err) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({ "name": "Evil <!-- WORK_PLATFORM:MANAGED:END -->" })),
    )
    .await;
    assert_eq!(st_evil_p, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(evil_p_err["error"]["kind"], "validation");

    let (st_proj, proj_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({
            "name": "HTTP RO Repo",
            "slug": "http-ro-repo",
            "local_path": repo_dir.to_string_lossy()
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let proj_id = proj_val["id"].as_str().unwrap();

    let (st_patch_evil, _) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/projects/{proj_id}"),
        Some(json!({
            "quick_commands": [{ "label": "dev", "command": "echo <!-- WORK_PLATFORM:MANAGED:START -->" }]
        })),
    )
    .await;
    assert_eq!(st_patch_evil, StatusCode::UNPROCESSABLE_ENTITY);

    let (st_idea, idea_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({ "title": "Good Idea" })),
    )
    .await;
    assert_eq!(st_idea, StatusCode::CREATED);
    let idea_id = idea_val["id"].as_str().unwrap();
    let (st_inc_evil, _) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/ideas/{idea_id}/incubate"),
        Some(json!({ "name": "Bad <!-- WORK_PLATFORM:MANAGED:END -->" })),
    )
    .await;
    assert_eq!(st_inc_evil, StatusCode::UNPROCESSABLE_ENTITY);

    // T5-ITER2-01 HTTP (handoffs): GEMINI.md read-only restores AGENTS.md byte-for-byte
    #[cfg(windows)]
    {
        let mut p = std::fs::metadata(&repo_gemini).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&repo_gemini, p).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let rules_parent = repo_rules.parent().unwrap();
        let mut p = std::fs::metadata(rules_parent).unwrap().permissions();
        p.set_mode(0o555);
        std::fs::set_permissions(rules_parent, p).unwrap();
    }
    let (st_ho_fail, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/handoffs",
        Some(json!({
            "project_slug_or_path": "http-ro-repo",
            "summary_lines": ["L1", "L2", "L3"],
            "client_source": "codex"
        })),
    )
    .await;
    assert_eq!(st_ho_fail, StatusCode::INTERNAL_SERVER_ERROR);
    #[cfg(windows)]
    {
        let mut p = std::fs::metadata(&repo_gemini).unwrap().permissions();
        p.set_readonly(false);
        std::fs::set_permissions(&repo_gemini, p).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let rules_parent = repo_rules.parent().unwrap();
        let mut p = std::fs::metadata(rules_parent).unwrap().permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(rules_parent, p).unwrap();
    }
    assert_eq!(std::fs::read(&repo_agents).unwrap(), orig_repo_agents);
    assert_eq!(std::fs::read(&repo_gemini).unwrap(), orig_repo_gemini);
    assert_eq!(std::fs::read(&repo_rules).unwrap(), orig_repo_rules);

    // T5-ITER2-05 HTTP: global analytics client_activity handoffs match total_handoffs window
    let (st_ho_ok, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/handoffs",
        Some(json!({
            "project_slug_or_path": "http-ro-repo",
            "summary_lines": ["Ok 1", "Ok 2", "Ok 3"],
            "client_source": "codex"
        })),
    )
    .await;
    assert_eq!(st_ho_ok, StatusCode::OK);
    {
        let core_db = WpCore::open_with_roots(
            &data_dir,
            wp_core::config::ClientRootsConfig::isolated_empty(),
        )
        .unwrap();
        let conn = core_db.conn().unwrap();
        conn.execute(
            "INSERT INTO handoffs (id, project_id, client_source, summary_lines_json, decision, next_action, capsule_text, created_at)
             VALUES ('old-http-2020', ?1, 'claude', '[\"a\",\"b\",\"c\"]', NULL, NULL, '', '2020-01-01T00:00:00Z')",
            [proj_id],
        )
        .unwrap();
    }
    let (st_ga, ga_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/analytics/global?window_days=30",
        None,
    )
    .await;
    assert_eq!(st_ga, StatusCode::OK);
    let total_handoffs = ga_val["total_handoffs"].as_u64().unwrap();
    let sum_client_handoffs: u64 = ga_val["client_activity"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["handoffs"].as_u64().unwrap())
        .sum();
    assert_eq!(total_handoffs, 1);
    assert_eq!(sum_client_handoffs, total_handoffs);
}

#[tokio::test]
async fn project_discovery_and_import_http_endpoints_sse_and_enriched_cards() {
    use wp_core::dto::common::{HubEvent, ProjectStatus};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let (roots, gemini_root, codex_home, cindy_home, claude_json, _agents_skills) =
        isolated_roots(tmp.path());

    // Create two synthetic project folders on disk
    let proj_a = tmp.path().join("alpha-workspace");
    let proj_b = tmp.path().join("beta-studio");
    std::fs::create_dir_all(&proj_a).unwrap();
    std::fs::create_dir_all(&proj_b).unwrap();

    // Antigravity project JSON for alpha-workspace
    let ag_projects = gemini_root.join("config").join("projects");
    std::fs::create_dir_all(&ag_projects).unwrap();
    let proj_a_uri = format!(
        "file:///{}",
        proj_a
            .to_string_lossy()
            .replace('\\', "/")
            .replace(':', "%3A")
    );
    std::fs::write(
        ag_projects.join("alpha.json"),
        json!({
            "id": "ag-alpha",
            "name": "alpha-workspace",
            "projectResources": {
                "resources": [{ "folderUri": proj_a_uri }]
            }
        })
        .to_string(),
    )
    .unwrap();

    // Codex config.toml + rollout session for alpha-workspace
    std::fs::write(
        codex_home.join("config.toml"),
        format!(
            "[projects.'{}']\ntrust_level = \"trusted\"\n",
            proj_a.display()
        ),
    )
    .unwrap();
    let codex_sess_dir = codex_home.join("sessions").join("2026");
    std::fs::create_dir_all(&codex_sess_dir).unwrap();
    let now_ts = chrono::Utc::now().to_rfc3339();
    std::fs::write(
        codex_sess_dir.join("rollout-alpha.jsonl"),
        format!(
            "{}\n{}\n",
            json!({
                "timestamp": now_ts,
                "type": "session_meta",
                "payload": { "id": "cx-alpha-1", "cwd": proj_a.to_string_lossy() }
            }),
            json!({
                "timestamp": now_ts,
                "type": "response_item",
                "payload": { "role": "user", "content": [{ "type": "input_text", "text": "Implement HTTP discovery" }] }
            })
        ),
    )
    .unwrap();

    // Cindy session for beta-studio
    std::fs::write(
        cindy_home.join("sessions").join("beta.jsonl"),
        format!(
            "{}\n{}\n",
            json!({
                "timestamp": now_ts,
                "type": "session_meta",
                "payload": { "id": "cd-beta-1", "cwd": proj_b.to_string_lossy() }
            }),
            json!({
                "timestamp": now_ts,
                "type": "response_item",
                "payload": { "role": "user", "content": [{ "type": "input_text", "text": "Design Beta dashboard" }] }
            })
        ),
    )
    .unwrap();

    // Claude .claude.json also mentions beta-studio
    std::fs::write(
        &claude_json,
        json!({
            "projects": {
                proj_b.to_string_lossy().into_owned(): { "hasTrustDialogAccepted": true }
            }
        })
        .to_string(),
    )
    .unwrap();

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let state = AppState::new(core, None, true);
    let mut sse_rx = state.events.subscribe();
    let app = build_router(state);

    // 1. GET /api/v1/projects/discover must NOT be shadowed by /projects/{id}
    let (st_disc, disc) = send_req(&app, Method::GET, "/api/v1/projects/discover", None).await;
    assert_eq!(st_disc, StatusCode::OK, "discover failed: {disc}");
    assert_eq!(disc["total_discovered"], 2);
    assert_eq!(disc["new_count"], 2);
    assert_eq!(disc["already_tracked_count"], 0);
    let discovered_list = disc["projects"].as_array().unwrap();
    let alpha_disc = discovered_list
        .iter()
        .find(|p| p["name"] == "alpha-workspace")
        .expect("alpha-workspace discovered");
    assert_eq!(alpha_disc["session_count"], 1);
    assert_eq!(alpha_disc["suggested_status"], "in_progress");
    assert_eq!(alpha_disc["exists_on_disk"], true);
    assert_eq!(alpha_disc["already_tracked"], false);
    assert_eq!(
        alpha_disc["recent_activity_7d"].as_array().unwrap().len(),
        7
    );

    // 2. POST /api/v1/projects/import selective item with status override
    let (st_imp1, imp1) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects/import",
        Some(json!({
            "items": [{
                "root_path": alpha_disc["root_path"],
                "status": "paused"
            }]
        })),
    )
    .await;
    assert_eq!(st_imp1, StatusCode::OK, "import failed: {imp1}");
    assert_eq!(imp1["imported"].as_array().unwrap().len(), 1);
    assert_eq!(imp1["skipped_existing"], 0);
    assert_eq!(imp1["imported"][0]["status"], "paused");
    assert_eq!(imp1["imported"][0]["session_count"], 1);
    assert_eq!(
        imp1["imported"][0]["recent_activity_7d"]
            .as_array()
            .unwrap()
            .len(),
        7
    );

    // SSE ProjectUpdated event emitted
    let ev1 = sse_rx
        .try_recv()
        .expect("expected SSE ProjectUpdated event");
    assert!(matches!(
        ev1,
        HubEvent::ProjectUpdated {
            status: ProjectStatus::Paused,
            ..
        }
    ));

    // 3. POST /api/v1/projects/import with import_all_new=true imports only remaining beta-studio
    let (st_imp2, imp2) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects/import",
        Some(json!({ "import_all_new": true })),
    )
    .await;
    assert_eq!(st_imp2, StatusCode::OK, "import_all_new failed: {imp2}");
    assert_eq!(imp2["imported"].as_array().unwrap().len(), 1);
    assert_eq!(imp2["imported"][0]["name"], "beta-studio");
    assert_eq!(imp2["imported"][0]["status"], "in_progress");

    let ev2 = sse_rx
        .try_recv()
        .expect("expected SSE ProjectUpdated event for beta-studio");
    assert!(matches!(
        ev2,
        HubEvent::ProjectUpdated {
            status: ProjectStatus::InProgress,
            ..
        }
    ));

    // 4. Repeat import_all_new is idempotent (0 imported)
    let (st_imp3, imp3) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects/import",
        Some(json!({ "import_all_new": true })),
    )
    .await;
    assert_eq!(st_imp3, StatusCode::OK);
    assert_eq!(imp3["imported"].as_array().unwrap().len(), 0);

    // 5. GET /api/v1/projects returns enriched card stats
    let (st_list, list_val) = send_req(&app, Method::GET, "/api/v1/projects", None).await;
    assert_eq!(st_list, StatusCode::OK);
    let projects = list_val.as_array().unwrap();
    assert_eq!(projects.len(), 2);
    for p in projects {
        assert!(p["handoff_count"].is_i64());
        assert!(p["session_count"].as_i64().unwrap() >= 1);
        assert!(!p["client_sources"].as_array().unwrap().is_empty());
        assert_eq!(p["recent_activity_7d"].as_array().unwrap().len(), 7);
    }

    // 6. GET /api/v1/projects/{id} still resolves individual projects cleanly
    let alpha_id = imp1["imported"][0]["id"].as_str().unwrap();
    let (st_one, one_val) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{alpha_id}"),
        None,
    )
    .await;
    assert_eq!(st_one, StatusCode::OK);
    assert_eq!(one_val["id"], alpha_id);
    assert_eq!(one_val["session_count"], 1);
    assert_eq!(one_val["recent_activity_7d"].as_array().unwrap().len(), 7);

    // 7. Analytics endpoints immediately reflect discovered client sessions after import
    let (st_ga, ga_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/analytics/global?window_days=30",
        None,
    )
    .await;
    assert_eq!(st_ga, StatusCode::OK);
    let client_act = ga_val["client_activity"].as_array().unwrap();
    let codex_sess = client_act
        .iter()
        .find(|c| c["client_source"] == "codex")
        .and_then(|c| c["sessions"].as_u64())
        .unwrap_or(0);
    let cindy_sess = client_act
        .iter()
        .find(|c| c["client_source"] == "cindy")
        .and_then(|c| c["sessions"].as_u64())
        .unwrap_or(0);
    assert_eq!(codex_sess, 1);
    assert_eq!(cindy_sess, 1);

    let (st_pa, pa_val) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{alpha_id}/analytics?window_days=30"),
        None,
    )
    .await;
    assert_eq!(st_pa, StatusCode::OK);
    let alpha_codex_sess = pa_val["client_distribution"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["client_source"] == "codex")
        .and_then(|c| c["sessions"].as_u64())
        .unwrap_or(0);
    assert_eq!(alpha_codex_sess, 1);
}

#[tokio::test]
async fn http_project_bound_ideas_prompts_crud_get_skills_discover_and_4client_sync() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");
    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let claude_home = clients.join(".claude");
    let t3_dir = clients.join("t3");

    // Seed skills across Antigravity, Codex, Claude, T3
    for (dir, name) in [
        (
            gemini_root.join("config").join("skills").join("ag-skill"),
            "ag-skill",
        ),
        (codex_home.join("skills").join("codex-skill"), "codex-skill"),
        (
            claude_home.join("skills").join("claude-skill"),
            "claude-skill",
        ),
        (t3_dir.join("skills").join("t3-skill"), "t3-skill"),
    ] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Skill from {name}\n---\nBody\n"),
        )
        .unwrap();
    }

    let cfg = wp_core::config::AppConfig {
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        client_roots: wp_core::config::ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            ..wp_core::config::ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    let app = build_router(AppState::new(core, None, true));

    // 1. Project includes 7-day dates
    let (st_p, proj) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({ "name": "Vision Hub", "slug": "vision-hub", "status": "in_progress" })),
    )
    .await;
    assert_eq!(st_p, StatusCode::CREATED);
    let proj_id = proj["id"].as_str().unwrap().to_string();
    assert_eq!(proj["recent_activity_7d"].as_array().unwrap().len(), 7);
    assert_eq!(
        proj["recent_activity_dates_7d"].as_array().unwrap().len(),
        7
    );

    // 2. Project-bound ideas CRUD + query filter
    let (st_i1, idea1) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({ "title": "Bound idea", "project_id": proj_id })),
    )
    .await;
    assert_eq!(st_i1, StatusCode::CREATED);
    assert_eq!(idea1["project_id"], proj_id);
    assert_eq!(idea1["project_name"], "Vision Hub");

    let (st_i2, idea2) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({ "title": "Unbound idea" })),
    )
    .await;
    assert_eq!(st_i2, StatusCode::CREATED);
    assert!(idea2["project_id"].is_null());

    let (st_filtered, filtered) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/ideas?project_id={proj_id}"),
        None,
    )
    .await;
    assert_eq!(st_filtered, StatusCode::OK);
    assert_eq!(filtered.as_array().unwrap().len(), 1);
    assert_eq!(filtered[0]["title"], "Bound idea");

    // Clear project_id via PATCH
    let idea1_id = idea1["id"].as_str().unwrap();
    let (st_cleared, cleared) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/ideas/{idea1_id}"),
        Some(json!({ "project_id": null })),
    )
    .await;
    assert_eq!(st_cleared, StatusCode::OK);
    assert!(cleared["project_id"].is_null());
    assert!(cleared["project_name"].is_null());

    // 3. GET /api/v1/skills/discover returns all 4 clients' skills with origins
    let (st_sk, sk_val) = send_req(&app, Method::GET, "/api/v1/skills/discover", None).await;
    assert_eq!(st_sk, StatusCode::OK);
    let skills = sk_val["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 4);
    let origins: Vec<&str> = skills
        .iter()
        .filter_map(|s| s["source_client"].as_str())
        .collect();
    assert!(origins.contains(&"antigravity"));
    assert!(origins.contains(&"codex"));
    assert!(origins.contains(&"claude"));
    assert!(origins.contains(&"t3"));

    // 4. Personalized prompts CRUD + 4-client sync
    let (st_pr, pr) = send_req(
        &app,
        Method::POST,
        "/api/v1/prompts",
        Some(json!({
            "name": "Code Review Persona",
            "category": "review",
            "content": "Flag security and concurrency regressions first.",
            "target_clients": ["antigravity", "codex", "claude", "t3"]
        })),
    )
    .await;
    assert_eq!(st_pr, StatusCode::CREATED);
    let pr_id = pr["id"].as_str().unwrap().to_string();

    let (st_list_pr, list_pr) = send_req(&app, Method::GET, "/api/v1/prompts", None).await;
    assert_eq!(st_list_pr, StatusCode::OK);
    assert_eq!(list_pr.as_array().unwrap().len(), 1);

    let (st_prev, prev) =
        send_req(&app, Method::POST, "/api/v1/sync/preview", Some(json!({}))).await;
    assert_eq!(st_prev, StatusCode::OK);
    let targets = prev["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 4);
    assert!(targets
        .iter()
        .any(|t| t["target_id"] == "claude_global" && t["client"] == "claude"));

    let (st_apply, _) = send_req(&app, Method::POST, "/api/v1/sync/apply", Some(json!({}))).await;
    assert_eq!(st_apply, StatusCode::OK);
    let claude_md = std::fs::read_to_string(claude_home.join("CLAUDE.md")).unwrap();
    assert!(claude_md.contains("Code Review Persona"));

    let (st_patch_pr, patched_pr) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/prompts/{pr_id}"),
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st_patch_pr, StatusCode::OK);
    assert_eq!(patched_pr["enabled"], false);

    let (st_del_pr, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/prompts/{pr_id}"),
        None,
    )
    .await;
    assert_eq!(st_del_pr, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn http_skills_workbench_live_instructions_14d_chats_and_project_delete() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");
    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let claude_home = clients.join(".claude");
    let t3_dir = clients.join("t3");

    // Seed Codex AGENTS.md + builtin .system skill + Antigravity plugin skill
    std::fs::create_dir_all(
        codex_home
            .join("skills")
            .join(".system")
            .join("review-agent"),
    )
    .unwrap();
    std::fs::write(
        codex_home.join("AGENTS.md"),
        "ChatGPT personal rule line 1\nChatGPT personal rule line 2\n\n<!-- WORK_PLATFORM:MANAGED:START scope=\"global_rules\" version=\"1\" -->\n# Global Rules (SSOT)\n<!-- WORK_PLATFORM:MANAGED:END -->\n",
    )
    .unwrap();
    std::fs::write(
        codex_home
            .join("skills")
            .join(".system")
            .join("review-agent")
            .join("SKILL.md"),
        "---\nname: review-agent\ndescription: Builtin review skill\n---\nReview steps\n",
    )
    .unwrap();

    let cfg = wp_core::config::AppConfig {
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        client_roots: wp_core::config::ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            ..wp_core::config::ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    let app = build_router(AppState::new(core, None, true));

    // 1. Live Personal Instructions GET + PUT + Sync
    let (st_ins, ins_val) = send_req(&app, Method::GET, "/api/v1/instructions", None).await;
    assert_eq!(st_ins, StatusCode::OK);
    let ins_clients = ins_val["clients"].as_array().unwrap();
    assert_eq!(ins_clients.len(), 4);
    let codex_ins = ins_clients.iter().find(|c| c["client"] == "codex").unwrap();
    assert_eq!(codex_ins["exists"], true);
    assert_eq!(
        codex_ins["user_content"],
        "ChatGPT personal rule line 1\nChatGPT personal rule line 2"
    );
    assert!(codex_ins["managed_content"].is_null());

    // Sync ChatGPT instructions to Claude & T3
    let (st_isync, isync_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/instructions/sync",
        Some(json!({
            "source_client": "codex",
            "target_clients": ["claude", "t3"],
            "strategy": "replace_user_section"
        })),
    )
    .await;
    assert_eq!(st_isync, StatusCode::OK, "sync failed: {isync_val}");
    assert_eq!(isync_val["updated"].as_array().unwrap().len(), 2);
    assert!(claude_home.join("CLAUDE.md").is_file());
    assert!(t3_dir.join("T3_INSTRUCTIONS.md").is_file());

    // Update ChatGPT instructions via alias `/api/v1/instructions/chatgpt` -> backs up previous file!
    let (st_iput, iput_val) = send_req(
        &app,
        Method::PUT,
        "/api/v1/instructions/chatgpt",
        Some(json!({
            "content": "Updated ChatGPT personal instructions\nWith two lines"
        })),
    )
    .await;
    assert_eq!(st_iput, StatusCode::OK);
    assert_eq!(iput_val["line_count"], 2);
    assert!(data_dir.join("backups").join("instructions").is_dir());

    // 2. Skill Workbench GET + Create + Sync + Delete + 400 on readonly delete
    let (st_wb0, wb0) = send_req(&app, Method::GET, "/api/v1/skills/workbench", None).await;
    assert_eq!(st_wb0, StatusCode::OK);
    assert_eq!(wb0["client_counts"]["codex"], 1);
    assert_eq!(wb0["skills"][0]["slug"], "review-agent");
    assert_eq!(wb0["skills"][0]["readonly"], true);

    // Deleting readonly builtin skill MUST return 400 Bad Request
    let (st_ro_del, ro_del_err) = send_req(
        &app,
        Method::DELETE,
        "/api/v1/skills/workbench/review-agent?clients=codex",
        None,
    )
    .await;
    assert_eq!(st_ro_del, StatusCode::BAD_REQUEST, "got: {ro_del_err}");

    // Sync readonly builtin skill to Claude user skills -> succeeds!
    let (st_wsync, wsync_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/skills/workbench/review-agent/sync",
        Some(json!({
            "source_client": "codex",
            "target_clients": ["claude"]
        })),
    )
    .await;
    assert_eq!(st_wsync, StatusCode::OK, "wsync failed: {wsync_val}");
    assert!(claude_home
        .join("skills")
        .join("review-agent")
        .join("SKILL.md")
        .is_file());

    // Create official SKILL.md via POST /api/v1/skills/workbench
    let (st_wcreate, wcreate_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/skills/workbench",
        Some(json!({
            "slug": "deploy-checker",
            "name": "deploy-checker",
            "description": "Verify build artifacts and health checks before deployment.",
            "body_markdown": "# Deploy Checker\n\nRun `./scripts/check.sh`.",
            "target_clients": ["antigravity", "codex", "claude"],
            "extra_files": [{ "rel_path": "scripts/check.sh", "content": "echo healthy\n" }]
        })),
    )
    .await;
    assert_eq!(st_wcreate, StatusCode::OK, "wcreate failed: {wcreate_val}");
    assert_eq!(wcreate_val["written_paths"].as_array().unwrap().len(), 3);

    // Detail endpoint
    let (st_wdet, wdet_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/skills/workbench/deploy-checker?client=antigravity",
        None,
    )
    .await;
    assert_eq!(st_wdet, StatusCode::OK);
    assert_eq!(wdet_val["frontmatter_valid"], true);
    assert_eq!(wdet_val["subfiles"][0]["rel_path"], "scripts/check.sh");

    // Delete from Claude only -> backs up to <data_dir>/backups/skills/
    let (st_wdel, wdel_val) = send_req(
        &app,
        Method::DELETE,
        "/api/v1/skills/workbench/deploy-checker?clients=claude",
        None,
    )
    .await;
    assert_eq!(st_wdel, StatusCode::OK);
    assert!(!wdel_val["backup_path"].is_null());
    assert!(!claude_home.join("skills").join("deploy-checker").exists());
    assert!(codex_home
        .join("skills")
        .join("deploy-checker")
        .join("SKILL.md")
        .is_file());

    // 3. Global analytics includes 14-day daily_client_chats & DELETE /api/v1/projects/{id}
    let (st_ga, ga_val) = send_req(&app, Method::GET, "/api/v1/analytics/global", None).await;
    assert_eq!(st_ga, StatusCode::OK);
    assert_eq!(ga_val["daily_client_chats"].as_array().unwrap().len(), 14);

    let repo_dir = tmp.path().join("keep_me_repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let (st_cp, cp_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({
            "name": "Temp Imported",
            "local_path": repo_dir.to_string_lossy()
        })),
    )
    .await;
    assert_eq!(st_cp, StatusCode::CREATED);
    let pid = cp_val["id"].as_str().unwrap();
    let (st_dp, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/projects/{pid}"),
        None,
    )
    .await;
    assert_eq!(st_dp, StatusCode::NO_CONTENT);
    assert!(repo_dir.is_dir());

    // 4. Sessions browse mode (`?recent=true` returns indexed 4-client sessions, while bare `/sessions/search` keeps `total == 0`)
    let codex_sess_dir = codex_home.join("sessions").join("2026");
    std::fs::create_dir_all(&codex_sess_dir).unwrap();
    std::fs::write(
        codex_sess_dir.join("rollout-2026-11-26T10-00-00-browse.jsonl"),
        format!(
            "{}\n{}\n",
            json!({
                "timestamp": "2026-11-26T10:00:00Z",
                "type": "session_meta",
                "payload": { "id": "browse-cx-1", "cwd": repo_dir.to_string_lossy() }
            }),
            json!({
                "timestamp": "2026-11-26T10:00:05Z",
                "type": "response_item",
                "payload": { "role": "user", "content": [{ "type": "input_text", "text": "Recent browse session preview text" }] }
            })
        ),
    )
    .unwrap();

    let (st_idx, idx_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/sessions/index",
        Some(json!({ "clients": ["codex"] })),
    )
    .await;
    assert_eq!(st_idx, StatusCode::OK);
    assert_eq!(idx_val["indexed_files"], 1);

    let (st_bare, bare_val) = send_req(&app, Method::GET, "/api/v1/sessions/search", None).await;
    assert_eq!(st_bare, StatusCode::OK);
    assert_eq!(bare_val["total"], 0);
    assert_eq!(bare_val["hits"].as_array().unwrap().len(), 0);

    let (st_rec, rec_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/search?recent=true&limit=40",
        None,
    )
    .await;
    assert_eq!(st_rec, StatusCode::OK);
    assert_eq!(rec_val["total"], 1);
    assert_eq!(rec_val["hits"].as_array().unwrap().len(), 1);
    assert_eq!(rec_val["hits"][0]["client_source"], "codex");
    assert!(rec_val["hits"][0]["snippet"]
        .as_str()
        .unwrap()
        .contains("Recent browse session preview text"));
}

#[tokio::test]
async fn http_skills_workbench_batch_delete_and_sse() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let (roots, gemini_root, codex_home, _cindy_home, _claude_json, _agents_skills) =
        isolated_roots(tmp.path());
    let claude_home = PathBuf::from(roots.claude_home.as_ref().unwrap());

    // Seed readonly builtin skill in Codex .system/
    let ro_dir = codex_home
        .join("skills")
        .join(".system")
        .join("review-agent");
    std::fs::create_dir_all(&ro_dir).unwrap();
    std::fs::write(
        ro_dir.join("SKILL.md"),
        "---\nname: review-agent\ndescription: Readonly builtin skill\n---\nReview\n",
    )
    .unwrap();

    // Seed two user skills across Antigravity, Codex, and Claude
    for (slug, desc) in [("skill-one", "First skill"), ("skill-two", "Second skill")] {
        for base in [
            gemini_root.join("config").join("skills"),
            codex_home.join("skills"),
            claude_home.join("skills"),
        ] {
            let dir = base.join(slug);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("SKILL.md"),
                format!("---\nname: {slug}\ndescription: {desc}\n---\nBody for {slug}\n"),
            )
            .unwrap();
        }
    }

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let state = AppState::new(core, None, true);
    let mut sse_rx = state.events.subscribe();
    let app = build_router(state);

    // 1. Empty batch returns 200 OK and emits NO SyncCompleted SSE event
    let (st_empty, empty_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/skills/workbench/batch-delete",
        Some(json!({ "items": [] })),
    )
    .await;
    assert_eq!(st_empty, StatusCode::OK, "empty batch failed: {empty_val}");
    assert_eq!(empty_val["deleted"].as_array().unwrap().len(), 0);
    assert!(sse_rx.try_recv().is_err(), "0 deleted must not emit SSE");

    // 2. Pure readonly batch returns 200 OK, skipped_readonly populated, emits NO SSE event
    let (st_ro, ro_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/skills/workbench/batch-delete",
        Some(json!({
            "items": [{ "slug": "review-agent", "all": true }]
        })),
    )
    .await;
    assert_eq!(st_ro, StatusCode::OK, "readonly batch failed: {ro_val}");
    assert_eq!(ro_val["deleted"], json!([]));
    assert_eq!(ro_val["skipped_readonly"], json!(["review-agent"]));
    assert!(ro_dir.join("SKILL.md").is_file());
    assert!(
        sse_rx.try_recv().is_err(),
        "readonly-only skip must not emit SSE SyncCompleted"
    );

    // 3. Per-client batch delete removes only Claude copies, backs up, and emits SSE SyncCompleted
    let (st_client, client_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/skills/workbench/batch-delete",
        Some(json!({
            "items": [
                { "slug": "skill-one", "clients": ["claude"] },
                { "slug": "skill-two", "clients": ["claude"] }
            ]
        })),
    )
    .await;
    assert_eq!(
        st_client,
        StatusCode::OK,
        "per-client batch failed: {client_val}"
    );
    assert_eq!(client_val["deleted"], json!(["skill-one", "skill-two"]));
    assert_eq!(client_val["backup_paths"].as_array().unwrap().len(), 2);
    assert!(!claude_home.join("skills").join("skill-one").exists());
    assert!(!claude_home.join("skills").join("skill-two").exists());
    assert!(codex_home
        .join("skills")
        .join("skill-one")
        .join("SKILL.md")
        .is_file());
    assert!(codex_home
        .join("skills")
        .join("skill-two")
        .join("SKILL.md")
        .is_file());

    let ev1 = sse_rx
        .try_recv()
        .expect("expected SSE SyncCompleted event when skills are deleted");
    assert!(matches!(
        ev1,
        wp_core::dto::common::HubEvent::SyncCompleted { ref synced_targets, .. }
            if synced_targets == &vec!["skill-one".to_string(), "skill-two".to_string()]
    ));

    // 4. Unified batch delete (all: true) with mixed valid + readonly + missing
    let (st_uni, uni_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/skills/workbench/batch-delete",
        Some(json!({
            "items": [
                { "slug": "skill-one", "all": true },
                { "slug": "review-agent", "all": true },
                { "slug": "missing-skill", "all": true }
            ]
        })),
    )
    .await;
    assert_eq!(st_uni, StatusCode::OK, "unified batch failed: {uni_val}");
    assert_eq!(uni_val["deleted"], json!(["skill-one"]));
    assert_eq!(uni_val["skipped_readonly"], json!(["review-agent"]));
    assert_eq!(uni_val["failed"].as_array().unwrap().len(), 1);
    assert_eq!(uni_val["failed"][0]["slug"], "missing-skill");
    assert_eq!(uni_val["backup_paths"].as_array().unwrap().len(), 1);
    let bak_dir = Path::new(uni_val["backup_paths"][0].as_str().unwrap());
    assert!(bak_dir.is_dir());
    assert!(!gemini_root
        .join("config")
        .join("skills")
        .join("skill-one")
        .exists());
    assert!(!codex_home.join("skills").join("skill-one").exists());
    assert!(ro_dir.join("SKILL.md").is_file());

    let ev2 = sse_rx
        .try_recv()
        .expect("expected SSE SyncCompleted event for unified delete");
    assert!(matches!(
        ev2,
        wp_core::dto::common::HubEvent::SyncCompleted { ref synced_targets, .. }
            if synced_targets == &vec!["skill-one".to_string()]
    ));

    // 5. Duplicate/overlapping batch items via HTTP endpoint do not produce false NotFound failures
    for slug in ["dup-x", "dup-y"] {
        for base in [codex_home.join("skills"), claude_home.join("skills")] {
            let dir = base.join(slug);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("SKILL.md"),
                format!("---\nname: {slug}\ndescription: Dup {slug}\n---\nBody\n"),
            )
            .unwrap();
        }
    }
    let (st_dup, dup_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/skills/workbench/batch-delete",
        Some(json!({
            "items": [
                { "slug": "dup-x", "clients": ["codex"] },
                { "slug": "dup-x", "clients": ["codex"] },
                { "slug": "dup-y", "all": true },
                { "slug": "dup-y", "clients": ["codex"] }
            ]
        })),
    )
    .await;
    assert_eq!(st_dup, StatusCode::OK, "dup batch failed: {dup_val}");
    assert_eq!(dup_val["deleted"], json!(["dup-x", "dup-y"]));
    assert_eq!(dup_val["skipped_readonly"], json!([]));
    assert_eq!(dup_val["failed"], json!([]));
    assert_eq!(dup_val["backup_paths"].as_array().unwrap().len(), 2);
    assert!(!codex_home.join("skills").join("dup-x").exists());
    assert!(claude_home
        .join("skills")
        .join("dup-x")
        .join("SKILL.md")
        .is_file());
    assert!(!codex_home.join("skills").join("dup-y").exists());
    assert!(!claude_home.join("skills").join("dup-y").exists());
}

#[tokio::test]
async fn http_sessions_detail_and_zip_export_endpoints() {
    use std::io::{Cursor, Read};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let (roots, gemini_root, codex_home, _cindy_home, _claude_json, _agents_skills) =
        isolated_roots(tmp.path());
    let claude_home = PathBuf::from(roots.claude_home.as_ref().unwrap());
    let ag_root = gemini_root.join("antigravity");
    std::fs::create_dir_all(&ag_root).unwrap();

    // Seed Codex >90 KB rollout with # AGENTS.md instructions
    let codex_dir = codex_home.join("sessions").join("2026");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let mut lines = vec![
        json!({
            "timestamp": "2026-11-26T10:00:00Z",
            "type": "session_meta",
            "payload": { "id": "http-cx-big", "cwd": "d:/repo/http" }
        })
        .to_string(),
        json!({
            "timestamp": "2026-11-26T10:00:01Z",
            "type": "response_item",
            "payload": { "role": "user", "content": [{ "type": "input_text", "text": "# AGENTS.md instructions\n<INSTRUCTIONS>\nObey rules\n</INSTRUCTIONS>" }] }
        })
        .to_string(),
    ];
    let pad = "p".repeat(2200);
    for i in 0..46 {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        let ctype = if i % 2 == 0 {
            "input_text"
        } else {
            "output_text"
        };
        let text = if i == 45 {
            format!("HTTP_FINAL_END_MARKER {pad}")
        } else if i == 0 {
            format!("Denoised human prompt {pad}")
        } else {
            format!("Turn-{i} {pad}")
        };
        lines.push(
            json!({
                "timestamp": format!("2026-11-26T10:{:02}:{:02}Z", i / 60, i % 60),
                "type": "response_item",
                "payload": { "role": role, "content": [{ "type": ctype, "text": text }] }
            })
            .to_string(),
        );
    }
    std::fs::write(
        codex_dir.join("rollout-http-big.jsonl"),
        lines.join("\n") + "\n",
    )
    .unwrap();

    // Seed Claude session
    let claude_dir = claude_home.join("sessions");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::write(
        claude_dir.join("http-cl.jsonl"),
        concat!(
            "{\"type\":\"user\",\"sessionId\":\"http-cl-1\",\"timestamp\":\"2026-11-26T11:00:00Z\",\"message\":{\"content\":\"<system-reminder>skip</system-reminder>\\nClaude HTTP turn\"}}\n",
            "{\"type\":\"assistant\",\"sessionId\":\"http-cl-1\",\"timestamp\":\"2026-11-26T11:00:05Z\",\"message\":{\"content\":\"Claude HTTP reply\"}}\n"
        ),
    )
    .unwrap();

    // Seed Antigravity DB session
    {
        let conn = rusqlite::Connection::open(ag_root.join("conversation_summaries.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, step_count INTEGER, last_modified_time TEXT, workspace_uris TEXT);
             CREATE TABLE conversations_fts (conversation_id TEXT, chunk_index INTEGER, workspace TEXT, user_body TEXT, agent_body TEXT);
             INSERT INTO conversation_summaries VALUES ('http-ag-1', 'AG HTTP Title', 'AG HTTP preview', 2, '2026-11-26T12:00:00Z', '[]');
             INSERT INTO conversations_fts VALUES ('http-ag-1', 0, '', 'AG HTTP user', 'AG HTTP agent');",
        )
        .unwrap();
    }

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    let (st_idx, idx_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/sessions/index",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_idx, StatusCode::OK, "index failed: {idx_val}");
    assert_eq!(idx_val["indexed_files"], 3);

    let (st_rec, rec_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/search?recent=true&limit=20",
        None,
    )
    .await;
    assert_eq!(st_rec, StatusCode::OK);
    let hits = rec_val["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 3);
    for h in hits {
        assert!(h.get("external_session_id").is_some());
        assert!(!h["snippet"].as_str().unwrap().contains("AGENTS.md"));
        assert!(!h["snippet"].as_str().unwrap().contains("<system-reminder>"));
    }
    let cx_id = hits
        .iter()
        .find(|h| h["external_session_id"] == "http-cx-big")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let cl_id = hits
        .iter()
        .find(|h| h["external_session_id"] == "http-cl-1")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let ag_id = hits
        .iter()
        .find(|h| h["external_session_id"] == "http-ag-1")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Search past 64 KB finds the >90 KB Codex session
    let (st_search_big, search_big_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/search?q=HTTP_FINAL_END_MARKER",
        None,
    )
    .await;
    assert_eq!(st_search_big, StatusCode::OK);
    assert_eq!(search_big_val["total"], 1);
    assert_eq!(search_big_val["hits"][0]["id"], cx_id);

    // Detail 200 & 404
    let (st_404, _) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/nonexistent-id-999",
        None,
    )
    .await;
    assert_eq!(st_404, StatusCode::NOT_FOUND);

    let (st_det, det_val) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/sessions/{cx_id}"),
        None,
    )
    .await;
    assert_eq!(st_det, StatusCode::OK);
    assert_eq!(
        det_val["injected_instructions"].as_array().unwrap().len(),
        1
    );
    let msgs = det_val["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 46);
    assert!(msgs[45]["content"]
        .as_str()
        .unwrap()
        .contains("HTTP_FINAL_END_MARKER"));

    // Single ZIP export
    let single_req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/v1/sessions/{cx_id}/export"))
        .body(Body::empty())
        .unwrap();
    let single_resp = app.clone().oneshot(single_req).await.unwrap();
    assert_eq!(single_resp.status(), StatusCode::OK);
    assert_eq!(
        single_resp
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap(),
        "application/zip"
    );
    assert!(single_resp
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap()
        .contains(".zip"));
    assert_eq!(
        single_resp
            .headers()
            .get(header::CACHE_CONTROL)
            .unwrap()
            .to_str()
            .unwrap(),
        "no-store"
    );
    let single_bytes = single_resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&single_bytes[..2], b"PK");

    // Batch ZIP export errors: empty ids -> 400, unknown id -> 404
    let (st_empty, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/sessions/export-zip",
        Some(json!({ "ids": [] })),
    )
    .await;
    assert_eq!(st_empty, StatusCode::BAD_REQUEST);
    let (st_miss, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/sessions/export-zip",
        Some(json!({ "ids": ["missing-id"] })),
    )
    .await;
    assert_eq!(st_miss, StatusCode::NOT_FOUND);

    // Batch ZIP export with duplicate + 3 clients
    let batch_req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/sessions/export-zip")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "ids": [cx_id, cx_id, cl_id, ag_id] }).to_string(),
        ))
        .unwrap();
    let batch_resp = app.clone().oneshot(batch_req).await.unwrap();
    assert_eq!(batch_resp.status(), StatusCode::OK);
    let batch_bytes = batch_resp.into_body().collect().await.unwrap().to_bytes();
    let mut archive = zip::ZipArchive::new(Cursor::new(batch_bytes.as_ref())).unwrap();
    let mut mf = archive.by_name("manifest.json").unwrap();
    let mut mf_str = String::new();
    mf.read_to_string(&mut mf_str).unwrap();
    let mf_val: Value = serde_json::from_str(&mf_str).unwrap();
    assert_eq!(mf_val["sessions"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn http_sessions_search_beyond_512kb_and_v2_reindex() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let (roots, _gemini_root, codex_home, _cindy_home, _claude_json, _agents_skills) =
        isolated_roots(tmp.path());

    let codex_dir = codex_home.join("sessions").join("2026");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let mut lines = vec![json!({
        "timestamp": "2026-11-26T10:00:00Z",
        "type": "session_meta",
        "payload": { "id": "http-512kb-124", "cwd": "d:/repo/http-512" }
    })
    .to_string()];
    let pad = "q".repeat(4500);
    for i in 0..124 {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        let ctype = if i % 2 == 0 {
            "input_text"
        } else {
            "output_text"
        };
        let text = if i == 123 {
            format!("HTTP_END_512KB_124_TURNS {pad}")
        } else {
            format!("Turn-{i:03} {pad}")
        };
        lines.push(
            json!({
                "timestamp": format!("2026-11-26T10:{:02}:{:02}Z", i / 60, i % 60),
                "type": "response_item",
                "payload": { "role": role, "content": [{ "type": ctype, "text": text }] }
            })
            .to_string(),
        );
    }
    let big_file = codex_dir.join("rollout-http-512kb.jsonl");
    std::fs::write(&big_file, lines.join("\n") + "\n").unwrap();
    assert!(std::fs::metadata(&big_file).unwrap().len() > 512 * 1024);

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    let (st_idx, idx_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/sessions/index",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_idx, StatusCode::OK);
    assert_eq!(idx_val["indexed_files"], 1);

    let (st_search, search_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/search?q=HTTP_END_512KB_124_TURNS",
        None,
    )
    .await;
    assert_eq!(st_search, StatusCode::OK);
    assert_eq!(search_val["total"], 1);
    assert_eq!(search_val["needs_reindex"], false);
    assert_eq!(
        search_val["hits"][0]["external_session_id"],
        "http-512kb-124"
    );
}

#[tokio::test]
async fn r5_ideas_paragraph_first_http_patch_fts_and_sse() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
    use tokio::net::TcpStream as AsyncTcpStream;

    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let state = AppState::new(core, None, true);
    let (addr, server_handle) = spawn_live_hub(state.clone()).await;
    let app = build_router(state);

    // Create a project to bind to
    let (st_proj, proj_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({ "name": "R5 Quick Capture Project" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let proj_id = proj_val["id"].as_str().unwrap().to_string();

    // Connect async SSE listener to /api/v1/events
    let mut events_stream = AsyncTcpStream::connect(addr).await.unwrap();
    events_stream
        .write_all(
            b"GET /api/v1/events HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n",
        )
        .await
        .unwrap();
    events_stream.flush().await.unwrap();
    let mut events_reader = AsyncBufReader::new(events_stream);
    loop {
        let mut hline = String::new();
        tokio::time::timeout(Duration::from_secs(5), events_reader.read_line(&mut hline))
            .await
            .unwrap()
            .unwrap();
        if hline == "\r\n" || hline.is_empty() {
            break;
        }
    }

    // 1. POST { content, project_id }
    let long_para = "Implement a fast two-step inspiration capture modal across desktop views with clean UTF-8 title derivation and optional post-creation tag editing, avoiding extra upfront friction when recording longer engineering thoughts.";
    let (st_1, created_1) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({
            "content": long_para,
            "project_id": proj_id
        })),
    )
    .await;
    assert_eq!(st_1, StatusCode::CREATED);
    let derived_title = created_1["title"].as_str().unwrap();
    assert!((1..=120).contains(&derived_title.chars().count()));
    assert_eq!(created_1["body"], long_para);
    assert_eq!(created_1["project_id"], proj_id);
    assert_eq!(created_1["project_name"], "R5 Quick Capture Project");

    // Verify SSE event payload contains derived title
    let mut sse_payload = String::new();
    for _ in 0..12 {
        let mut line = String::new();
        match tokio::time::timeout(Duration::from_secs(3), events_reader.read_line(&mut line)).await
        {
            Ok(Ok(n)) if n > 0 => {
                sse_payload.push_str(&line);
                if sse_payload.contains("idea_created") && sse_payload.contains(derived_title) {
                    break;
                }
            }
            _ => break,
        }
    }
    assert!(
        sse_payload.contains("idea_created") && sse_payload.contains(derived_title),
        "expected SSE idea_created with derived title, got: {sse_payload}"
    );

    // 2. POST { body, project_id: null }
    let (st_body, created_2) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({
            "body": "General CJK 灵感🚀\n第二行补充",
            "project_id": null
        })),
    )
    .await;
    assert_eq!(st_body, StatusCode::CREATED);
    assert_eq!(created_2["title"], "General CJK 灵感🚀");
    assert!(created_2["project_id"].is_null());

    // 3. Empty/whitespace payloads -> 422
    for payload in [
        json!({}),
        json!({ "content": "   \n\t " }),
        json!({ "title": "  " }),
    ] {
        let (st_bad, _) = send_req(&app, Method::POST, "/api/v1/ideas", Some(payload)).await;
        assert_eq!(st_bad, StatusCode::UNPROCESSABLE_ENTITY);
    }

    // 4. Missing project_id -> 404, zero orphan rows
    let (st_missing, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({
            "content": "Orphan watchdog note",
            "project_id": "nonexistent-project-id"
        })),
    )
    .await;
    assert_eq!(st_missing, StatusCode::NOT_FOUND);
    let (st_list, list_val) = send_req(&app, Method::GET, "/api/v1/ideas", None).await;
    assert_eq!(st_list, StatusCode::OK);
    assert_eq!(list_val.as_array().unwrap().len(), 2);

    // 5. PATCH tags, status, and content, then verify FTS5 search
    let idea1_id = created_1["id"].as_str().unwrap();
    let (st_patch, patched) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/ideas/{idea1_id}"),
        Some(json!({
            "tags": ["Perf", "#UI"],
            "status": "archived",
            "content": format!("{long_para} watchdog_fts_marker")
        })),
    )
    .await;
    assert_eq!(st_patch, StatusCode::OK);
    assert_eq!(patched["tags"], json!(["perf", "ui"]));
    assert_eq!(patched["status"], "archived");

    let (st_fts, fts_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/ideas?q=watchdog_fts_marker",
        None,
    )
    .await;
    assert_eq!(st_fts, StatusCode::OK);
    let fts_arr = fts_val.as_array().unwrap();
    assert_eq!(fts_arr.len(), 1);
    assert_eq!(fts_arr[0]["id"], idea1_id);

    server_handle.abort();
}

#[tokio::test]
async fn r4_relay_configured_watch_updates_on_settings_patch() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let state = AppState::new(core, None, true);
    let mut rx = state.relay_configured_tx.subscribe();
    assert!(!*rx.borrow_and_update());

    let app = build_router(state.clone());

    let (st1, _) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(json!({
            "relay_url": "http://127.0.0.1:19999",
            "relay_token": "tok-test-watch"
        })),
    )
    .await;
    assert_eq!(st1, StatusCode::OK);
    assert!(rx.has_changed().unwrap());
    assert!(*rx.borrow_and_update());

    let (st2, _) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(json!({
            "relay_url": "",
            "relay_token": ""
        })),
    )
    .await;
    assert_eq!(st2, StatusCode::OK);
    assert!(rx.has_changed().unwrap());
    assert!(!*rx.borrow_and_update());
}

#[tokio::test]
async fn tier5_http_cindy_search_exclusion_and_project_delete_sse() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
    use tokio::net::TcpStream as AsyncTcpStream;

    let tmp = TempDir::new().unwrap();
    let (roots, _, _, cindy_home, _, _) = isolated_roots(tmp.path());
    std::fs::create_dir_all(cindy_home.join("sessions")).unwrap();
    std::fs::write(
        cindy_home.join("sessions").join("rollout-cindy-http.jsonl"),
        concat!(
            "{\"timestamp\":\"2026-11-26T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"cindy-http-1\"}}\n",
            "{\"timestamp\":\"2026-11-26T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"CINDY_HTTP_PROBE_XYZ\"}]}}\n"
        ),
    )
    .unwrap();

    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let state = AppState::new(core, None, true);
    let (addr, server_handle) = spawn_live_hub(state.clone()).await;
    let app = build_router(state);

    let (st_idx, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/sessions/index",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_idx, StatusCode::OK);

    let (st_search, search_val) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/search?q=CINDY_HTTP_PROBE_XYZ",
        None,
    )
    .await;
    assert_eq!(st_search, StatusCode::OK);
    assert_eq!(search_val["hits"].as_array().unwrap().len(), 0);

    // Subscribe to SSE and verify DELETE /api/v1/projects/{id} emits project_deleted
    let (st_proj, proj_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({ "name": "SSE Delete Target" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let proj_id = proj_val["id"].as_str().unwrap().to_string();

    let mut events_stream = AsyncTcpStream::connect(addr).await.unwrap();
    events_stream
        .write_all(
            b"GET /api/v1/events HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n",
        )
        .await
        .unwrap();
    events_stream.flush().await.unwrap();
    let mut events_reader = AsyncBufReader::new(events_stream);
    loop {
        let mut hline = String::new();
        tokio::time::timeout(Duration::from_secs(5), events_reader.read_line(&mut hline))
            .await
            .unwrap()
            .unwrap();
        if hline == "\r\n" || hline.is_empty() {
            break;
        }
    }

    let (st_del, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/projects/{proj_id}"),
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::NO_CONTENT);

    let mut sse_payload = String::new();
    for _ in 0..12 {
        let mut line = String::new();
        match tokio::time::timeout(Duration::from_secs(3), events_reader.read_line(&mut line)).await
        {
            Ok(Ok(n)) if n > 0 => {
                sse_payload.push_str(&line);
                if sse_payload.contains("project_deleted") && sse_payload.contains(&proj_id) {
                    break;
                }
            }
            _ => break,
        }
    }
    assert!(
        sse_payload.contains("project_deleted") && sse_payload.contains(&proj_id),
        "expected SSE project_deleted with project_id {proj_id}, got: {sse_payload}"
    );

    server_handle.abort();
}

#[tokio::test]
async fn http_milestones_progress_and_recent_achievements_pulse() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let repo_dir = tmp.path().join("shipped-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();

    let git_exec = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo_dir)
            .args(args)
            .output()
            .expect("git must execute");
        assert!(out.status.success(), "git {:?} failed", args);
    };
    git_exec(&["init"]);
    git_exec(&["config", "user.name", "Test"]);
    git_exec(&["config", "user.email", "test@example.com"]);
    std::fs::write(
        repo_dir.join("ROADMAP.md"),
        "- [x] Done step\n- [ ] Next step\n",
    )
    .unwrap();
    git_exec(&["add", "."]);
    git_exec(&["commit", "-m", "feat(ui): ship drawer milestones (#88)"]);
    git_exec(&["tag", "-a", "v1.0.0", "-m", "First GA"]);

    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    let (st_create, created) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({
            "name": "Shipped Repo",
            "status": "in_progress",
            "local_path": repo_dir.to_string_lossy()
        })),
    )
    .await;
    assert_eq!(st_create, StatusCode::CREATED);
    let proj_id = created["id"].as_str().unwrap().to_string();

    // Check /progress detects ROADMAP.md (50%), tag v1.0.0, and merged PR #88
    let (st_prog, prog1) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{proj_id}/progress?include_gh=false"),
        None,
    )
    .await;
    assert_eq!(st_prog, StatusCode::OK);
    assert_eq!(prog1["summary"]["source"], "checklist");
    assert_eq!(prog1["summary"]["percent"], 50);
    assert_eq!(prog1["summary"]["git"]["latest_tag"], "v1.0.0");
    assert_eq!(prog1["summary"]["git"]["merged_pr_count"], 1);

    // Apply research template, mark first milestone done, create custom milestone, then delete custom
    let (st_tpl, tpl_list) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/milestones/template"),
        Some(json!({ "template": "research" })),
    )
    .await;
    assert_eq!(st_tpl, StatusCode::OK);
    assert_eq!(tpl_list.as_array().unwrap().len(), 5);
    let first_ms_id = tpl_list[0]["id"].as_str().unwrap().to_string();

    let (st_upd, updated_ms) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/milestones/{first_ms_id}"),
        Some(json!({ "status": "done" })),
    )
    .await;
    assert_eq!(st_upd, StatusCode::OK);
    assert_eq!(updated_ms["status"], "done");
    assert!(updated_ms["completed_at"].is_string());

    let (st_add, custom_ms) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/projects/{proj_id}/milestones"),
        Some(json!({ "title": "Camera-ready PDF" })),
    )
    .await;
    assert_eq!(st_add, StatusCode::CREATED);
    let custom_id = custom_ms["id"].as_str().unwrap().to_string();

    let (st_del, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/milestones/{custom_id}"),
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::NO_CONTENT);

    // Now progress switches cleanly to milestones (1 / 5 = 20%)
    let (st_prog2, prog2) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{proj_id}/progress?include_gh=false&refresh=true"),
        None,
    )
    .await;
    assert_eq!(st_prog2, StatusCode::OK);
    assert_eq!(prog2["summary"]["source"], "milestones");
    assert_eq!(prog2["summary"]["milestones_done"], 1);
    assert_eq!(prog2["summary"]["milestones_total"], 5);
    assert_eq!(prog2["summary"]["percent"], 20);

    // Check /achievements/recent global shipped pulse
    let (st_pulse, pulse) = send_req(
        &app,
        Method::GET,
        "/api/v1/achievements/recent?days=14&limit=10",
        None,
    )
    .await;
    assert_eq!(st_pulse, StatusCode::OK);
    assert!(pulse["stats"]["merged_prs_14d"].as_u64().unwrap() >= 1);
    assert!(pulse["stats"]["releases_14d"].as_u64().unwrap() >= 1);
    assert!(pulse["stats"]["milestones_done_14d"].as_u64().unwrap() >= 1);
    assert!(pulse["project_summaries"][&proj_id]["percent"] == 20);
}

#[tokio::test]
async fn http_github_pat_auto_match_pr_detail_and_composite_progress() {
    struct EnvReset(&'static str);
    impl Drop for EnvReset {
        fn drop(&mut self) {
            std::env::remove_var(self.0);
        }
    }

    // Spin up in-process mock GitHub REST API
    let mock_router = axum::Router::new()
        .route("/user", axum::routing::get(|| async {
            axum::Json(json!({ "login": "mock-octo" }))
        }))
        .route("/user/repos", axum::routing::get(|| async {
            axum::Json(json!([
                {
                    "full_name": "mock-octo/work-platform",
                    "name": "work-platform",
                    "owner": { "login": "mock-octo" },
                    "html_url": "https://github.com/mock-octo/work-platform",
                    "description": "Local-first AI workbench",
                    "default_branch": "main",
                    "private": false,
                    "stargazers_count": 42,
                    "forks_count": 5,
                    "open_issues_count": 2,
                    "language": "Rust",
                    "pushed_at": "2026-11-27T01:00:00Z"
                }
            ]))
        }))
        .route("/repos/mock-octo/work-platform", axum::routing::get(|| async {
            axum::Json(json!({
                "full_name": "mock-octo/work-platform",
                "name": "work-platform",
                "owner": { "login": "mock-octo" },
                "html_url": "https://github.com/mock-octo/work-platform",
                "description": "Local-first AI workbench",
                "default_branch": "main",
                "private": false,
                "stargazers_count": 42,
                "forks_count": 5,
                "open_issues_count": 1,
                "language": "Rust",
                "pushed_at": "2026-11-27T01:00:00Z"
            }))
        }))
        .route("/repos/mock-octo/work-platform/pulls", axum::routing::get(|| async {
            axum::Json(json!([
                {
                    "number": 21,
                    "title": "feat: add transparent GitHub progress engine",
                    "state": "open",
                    "draft": false,
                    "merged_at": null,
                    "html_url": "https://github.com/mock-octo/work-platform/pull/21",
                    "user": { "login": "mock-octo" },
                    "head": { "ref": "feat/gh-progress" },
                    "base": { "ref": "main" },
                    "labels": [{ "name": "enhancement", "color": "0e8a16" }],
                    "created_at": "2026-11-27T00:10:00Z",
                    "updated_at": "2026-11-27T01:00:00Z"
                },
                {
                    "number": 20,
                    "title": "feat: timeline drawer",
                    "state": "closed",
                    "draft": false,
                    "merged_at": "2026-11-26T18:00:00Z",
                    "html_url": "https://github.com/mock-octo/work-platform/pull/20",
                    "user": { "login": "mock-octo" },
                    "head": { "ref": "feat/timeline" },
                    "base": { "ref": "main" },
                    "labels": [],
                    "created_at": "2026-11-26T10:00:00Z",
                    "updated_at": "2026-11-26T18:00:00Z"
                }
            ]))
        }))
        .route("/repos/mock-octo/work-platform/issues", axum::routing::get(|| async {
            axum::Json(json!([
                {
                    "number": 5,
                    "title": "Expose transparent formula breakdown",
                    "state": "open",
                    "html_url": "https://github.com/mock-octo/work-platform/issues/5",
                    "user": { "login": "mock-octo" },
                    "labels": [],
                    "created_at": "2026-11-25T10:00:00Z",
                    "updated_at": "2026-11-26T10:00:00Z"
                },
                {
                    "number": 4,
                    "title": "Initial desktop white screen",
                    "state": "closed",
                    "html_url": "https://github.com/mock-octo/work-platform/issues/4",
                    "user": { "login": "mock-octo" },
                    "labels": [],
                    "created_at": "2026-11-24T10:00:00Z",
                    "updated_at": "2026-11-25T10:00:00Z"
                }
            ]))
        }))
        .route("/repos/mock-octo/work-platform/milestones", axum::routing::get(|| async {
            axum::Json(json!([]))
        }))
        .route("/repos/mock-octo/work-platform/actions/runs", axum::routing::get(|| async {
            axum::Json(json!({
                "workflow_runs": [
                    {
                        "id": 9001,
                        "name": "CI",
                        "status": "completed",
                        "conclusion": "success",
                        "head_branch": "main",
                        "html_url": "https://github.com/mock-octo/work-platform/actions/runs/9001",
                        "created_at": "2026-11-27T01:05:00Z"
                    }
                ]
            }))
        }))
        .route("/repos/mock-octo/work-platform/releases", axum::routing::get(|| async {
            axum::Json(json!([
                {
                    "tag_name": "v0.5.0",
                    "name": "GitHub Sync Release",
                    "html_url": "https://github.com/mock-octo/work-platform/releases/tag/v0.5.0",
                    "published_at": "2026-11-26T20:00:00Z",
                    "prerelease": false
                }
            ]))
        }))
        .route("/repos/mock-octo/work-platform/branches", axum::routing::get(|| async {
            axum::Json(json!([{ "name": "main" }, { "name": "feat/gh-progress" }]))
        }))
        .route("/repos/mock-octo/work-platform/pulls/21", axum::routing::get(|| async {
            axum::Json(json!({
                "number": 21,
                "title": "feat: add transparent GitHub progress engine",
                "state": "open",
                "draft": false,
                "merged": false,
                "merged_at": null,
                "html_url": "https://github.com/mock-octo/work-platform/pull/21",
                "user": { "login": "mock-octo" },
                "head": { "ref": "feat/gh-progress" },
                "base": { "ref": "main" },
                "body": "Implements PAT connection, smart matching, and composite progress.",
                "additions": 240,
                "deletions": 18,
                "changed_files": 4,
                "commits": 3,
                "mergeable_state": "clean",
                "labels": [{ "name": "enhancement", "color": "0e8a16" }],
                "created_at": "2026-11-27T00:10:00Z",
                "updated_at": "2026-11-27T01:00:00Z"
            }))
        }))
        .route("/repos/mock-octo/work-platform/pulls/21/files", axum::routing::get(|| async {
            axum::Json(json!([
                { "filename": "crates/wp-core/src/github.rs", "status": "added", "additions": 200, "deletions": 0 }
            ]))
        }))
        .route("/repos/mock-octo/work-platform/pulls/21/reviews", axum::routing::get(|| async {
            axum::Json(json!([{ "user": { "login": "reviewer" }, "state": "APPROVED" }]))
        }));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let _env_lock = GITHUB_ENV_LOCK.lock().await;
    let _guard = EnvReset("WP_GITHUB_API_BASE");
    std::env::set_var("WP_GITHUB_API_BASE", format!("http://{mock_addr}"));

    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    // Create a local project named "work platform" with NO local git remote -> should match "mock-octo/work-platform"
    let (st_proj, created_proj) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({ "name": "work platform", "status": "in_progress" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let proj_id = created_proj["id"].as_str().unwrap().to_string();

    // Save GitHub PAT (never echoed in plaintext)
    let (st_tok, tok_status) = send_req(
        &app,
        Method::PUT,
        "/api/v1/github/token",
        Some(json!({ "token": "ghp_test1234567890abcd" })),
    )
    .await;
    assert_eq!(st_tok, StatusCode::OK);
    assert_eq!(tok_status["connected"], true);
    assert_eq!(tok_status["username"], "mock-octo");
    assert_eq!(tok_status["token_masked"], "ghp_••••abcd");
    assert_eq!(tok_status["cached_repos_count"], 1);

    // Run auto-match -> binds "work platform" to "mock-octo/work-platform" and syncs snapshot
    let (st_match, match_res) = send_req(
        &app,
        Method::POST,
        "/api/v1/github/auto-match",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_match, StatusCode::OK);
    assert_eq!(match_res["matched"].as_array().unwrap().len(), 1);
    assert_eq!(
        match_res["matched"][0]["github_repo"],
        "mock-octo/work-platform"
    );
    assert_eq!(match_res["matched"][0]["reason"], "normalized_name");

    // Check progress breakdown & synced PR/CI snapshot
    let (st_prog, prog) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{proj_id}/progress"),
        None,
    )
    .await;
    assert_eq!(st_prog, StatusCode::OK);
    assert_eq!(prog["summary"]["source"], "github_composite");
    // 1/2 issues (18) + 1/2 PRs (18) + Release (15) + CI success (15) = 66%
    assert_eq!(prog["summary"]["percent"], 66);
    assert_eq!(prog["summary"]["open_prs_count"], 1);
    assert_eq!(prog["summary"]["ci_conclusion"], "success");
    assert_eq!(prog["github_snapshot"]["prs"].as_array().unwrap().len(), 2);

    // Fetch live PR #21 detail
    let (st_pr, pr_detail) = send_req(
        &app,
        Method::GET,
        "/api/v1/github/repos/mock-octo/work-platform/pulls/21",
        None,
    )
    .await;
    assert_eq!(st_pr, StatusCode::OK);
    assert_eq!(pr_detail["additions"], 240);
    assert_eq!(pr_detail["review_state"], "approved");
    assert_eq!(pr_detail["files"].as_array().unwrap().len(), 1);

    // Clear token
    let (st_clr, clr) = send_req(&app, Method::DELETE, "/api/v1/github/token", None).await;
    assert_eq!(st_clr, StatusCode::OK);
    assert_eq!(clr["connected"], false);

    mock_srv.abort();
}

struct ScopedEnvVar {
    key: &'static str,
    prev: Option<String>,
}

impl ScopedEnvVar {
    fn set(key: &'static str, value: impl AsRef<str>) -> Self {
        let prev = std::env::var(key).ok();
        std::env::set_var(key, value.as_ref());
        Self { key, prev }
    }

    fn remove(key: &'static str) -> Self {
        let prev = std::env::var(key).ok();
        std::env::remove_var(key);
        Self { key, prev }
    }
}

impl Drop for ScopedEnvVar {
    fn drop(&mut self) {
        if let Some(ref old) = self.prev {
            std::env::set_var(self.key, old);
        } else {
            std::env::remove_var(self.key);
        }
    }
}

#[tokio::test]
async fn http_github_device_flow_oauth_completes_and_auto_matches_project() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let _env_lock = GITHUB_ENV_LOCK.lock().await;
    let poll_calls = Arc::new(AtomicUsize::new(0));
    let poll_calls_for_route = Arc::clone(&poll_calls);

    let mock_router = axum::Router::new()
        .route(
            "/login/device/code",
            axum::routing::post(|| async {
                axum::Json(json!({
                    "device_code": "mock-dev-code-1",
                    "user_code": "WXYZ-1234",
                    "verification_uri": "https://github.com/login/device",
                    "expires_in": 600,
                    "interval": 1
                }))
            }),
        )
        .route(
            "/login/oauth/access_token",
            axum::routing::post(move || {
                let counter = Arc::clone(&poll_calls_for_route);
                async move {
                    let n = counter.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        axum::Json(json!({ "error": "authorization_pending" }))
                    } else {
                        axum::Json(json!({
                            "access_token": "wf_mock_oauth_demo_token_99",
                            "token_type": "bearer",
                            "scope": "repo,read:user"
                        }))
                    }
                }
            }),
        )
        .route(
            "/user",
            axum::routing::get(|| async { axum::Json(json!({ "login": "mock-octo" })) }),
        )
        .route(
            "/user/repos",
            axum::routing::get(|| async {
                axum::Json(json!([
                    {
                        "full_name": "mock-octo/work-flow",
                        "name": "work-flow",
                        "owner": { "login": "mock-octo" },
                        "html_url": "https://github.com/mock-octo/work-flow",
                        "description": "Work Flow workbench",
                        "default_branch": "main",
                        "private": false,
                        "stargazers_count": 7,
                        "forks_count": 1,
                        "open_issues_count": 0,
                        "language": "Rust",
                        "pushed_at": "2026-11-27T01:00:00Z"
                    }
                ]))
            }),
        )
        .route(
            "/repos/mock-octo/work-flow",
            axum::routing::get(|| async {
                axum::Json(json!({
                    "full_name": "mock-octo/work-flow",
                    "name": "work-flow",
                    "owner": { "login": "mock-octo" },
                    "html_url": "https://github.com/mock-octo/work-flow",
                    "description": "Work Flow workbench",
                    "default_branch": "main",
                    "private": false,
                    "stargazers_count": 7,
                    "forks_count": 1,
                    "open_issues_count": 0,
                    "language": "Rust",
                    "pushed_at": "2026-11-27T01:00:00Z"
                }))
            }),
        )
        .route(
            "/repos/mock-octo/work-flow/pulls",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        )
        .route(
            "/repos/mock-octo/work-flow/issues",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        )
        .route(
            "/repos/mock-octo/work-flow/milestones",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        )
        .route(
            "/repos/mock-octo/work-flow/actions/runs",
            axum::routing::get(|| async { axum::Json(json!({ "workflow_runs": [] })) }),
        )
        .route(
            "/repos/mock-octo/work-flow/releases",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        )
        .route(
            "/repos/mock-octo/work-flow/branches",
            axum::routing::get(|| async { axum::Json(json!([{ "name": "main" }])) }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let base_url = format!("http://{mock_addr}");
    let _g1 = ScopedEnvVar::set("WP_GITHUB_API_BASE", &base_url);
    let _g2 = ScopedEnvVar::set("WP_GITHUB_OAUTH_BASE", &base_url);
    let _g3 = ScopedEnvVar::set("WP_ISOLATED_CLIENTS", "1");

    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    // Configure custom OAuth Client ID via settings
    let (st_set, set_val) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(json!({ "github_oauth_client_id": "Ov23liMockClient1234" })),
    )
    .await;
    assert_eq!(st_set, StatusCode::OK);
    assert_eq!(set_val["github_oauth_client_id"], "Ov23liMockClient1234");

    // Verify auth-options detects device_flow mode
    let (st_opts, opts) = send_req(&app, Method::GET, "/api/v1/github/auth-options", None).await;
    assert_eq!(st_opts, StatusCode::OK);
    assert_eq!(opts["oauth_client_id_configured"], true);
    assert_eq!(opts["browser_login_available"], true);
    assert_eq!(opts["preferred_mode"], "device_flow");

    // Create local project matching mock-octo/work-flow
    let (st_proj, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/projects",
        Some(json!({ "name": "Work Flow", "status": "in_progress" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);

    // Start Device Flow
    let (st_start, flow) = send_req(
        &app,
        Method::POST,
        "/api/v1/github/oauth/start",
        Some(json!({ "open_browser": false })),
    )
    .await;
    assert_eq!(st_start, StatusCode::OK);
    assert_eq!(flow["mode"], "device_flow");
    assert_eq!(flow["status"], "pending");
    assert_eq!(flow["user_code"], "WXYZ-1234");
    let flow_id = flow["flow_id"].as_str().unwrap().to_string();

    // Poll until background poller completes after 2nd poll (~2s)
    let mut final_status = Value::Null;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let (st, val) = send_req(
            &app,
            Method::GET,
            &format!("/api/v1/github/oauth/status/{flow_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        if val["status"] == "completed" {
            final_status = val;
            break;
        }
    }
    assert_eq!(final_status["status"], "completed", "got {final_status}");
    assert_eq!(final_status["account"]["connected"], true);
    assert_eq!(final_status["account"]["username"], "mock-octo");
    assert_eq!(final_status["matched_count"], 1);

    // Also verify cancel flow works cleanly
    let (st_start2, flow2) = send_req(
        &app,
        Method::POST,
        "/api/v1/github/oauth/start",
        Some(json!({ "open_browser": false })),
    )
    .await;
    assert_eq!(st_start2, StatusCode::OK);
    let flow_id2 = flow2["flow_id"].as_str().unwrap();
    let (st_cancel, cancelled) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/github/oauth/cancel/{flow_id2}"),
        None,
    )
    .await;
    assert_eq!(st_cancel, StatusCode::OK);
    assert_eq!(cancelled["status"], "cancelled");

    mock_srv.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn http_github_gh_cli_probe_connect_and_web_flow() {
    use std::os::unix::fs::PermissionsExt;

    let _env_lock = GITHUB_ENV_LOCK.lock().await;

    let mock_router = axum::Router::new()
        .route(
            "/user",
            axum::routing::get(|| async { axum::Json(json!({ "login": "mock-gh-user" })) }),
        )
        .route(
            "/user/repos",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let tmp = TempDir::new().unwrap();
    let fake_gh = tmp.path().join("fake-gh");
    std::fs::write(
        &fake_gh,
        r#"#!/bin/sh
case "$1 $2" in
  "--version ")
    echo "gh version 2.65.0"
    exit 0
    ;;
  "auth status")
    echo "github.com"
    echo "  Logged in to github.com account mock-gh-user (keyring)"
    exit 0
    ;;
  "auth token")
    echo "wf_mock_gh_cli_demo_token_77"
    exit 0
    ;;
  "auth login")
    echo "! First copy your one-time code: ABCD-5678"
    echo "Open this URL to continue in your web browser: https://github.com/login/device"
    sleep 0.25
    echo "Authentication complete."
    exit 0
    ;;
esac
exit 1
"#,
    )
    .unwrap();
    let mut perms = std::fs::metadata(&fake_gh).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&fake_gh, perms).unwrap();

    let _g1 = ScopedEnvVar::set("WP_GITHUB_API_BASE", format!("http://{mock_addr}"));
    let _g2 = ScopedEnvVar::set("WP_GH_BIN", fake_gh.to_string_lossy());
    let _g3 = ScopedEnvVar::set("WP_ISOLATED_CLIENTS", "1");

    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    // 1. auth-options detects logged-in gh CLI
    let (st_opts, opts) = send_req(&app, Method::GET, "/api/v1/github/auth-options", None).await;
    assert_eq!(st_opts, StatusCode::OK);
    assert_eq!(opts["gh_cli_available"], true);
    assert_eq!(opts["gh_cli_logged_in"], true);
    assert_eq!(opts["gh_cli_username"], "mock-gh-user");
    assert_eq!(opts["preferred_mode"], "gh_cli_web");

    // 2. One-click connect-gh-cli binds account immediately
    let (st_conn, acc) = send_req(&app, Method::POST, "/api/v1/github/connect-gh-cli", None).await;
    assert_eq!(st_conn, StatusCode::OK);
    assert_eq!(acc["connected"], true);
    assert_eq!(acc["username"], "mock-gh-user");

    // Clear token and test gh_cli_web browser device flow
    let (st_del, _) = send_req(&app, Method::DELETE, "/api/v1/github/token", None).await;
    assert_eq!(st_del, StatusCode::OK);

    let (st_start, flow) = send_req(
        &app,
        Method::POST,
        "/api/v1/github/oauth/start",
        Some(json!({ "open_browser": false })),
    )
    .await;
    assert_eq!(st_start, StatusCode::OK);
    assert_eq!(flow["mode"], "gh_cli_web");
    assert_eq!(flow["user_code"], "ABCD-5678");
    let flow_id = flow["flow_id"].as_str().unwrap().to_string();

    let mut completed = Value::Null;
    for _ in 0..25 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let (st, val) = send_req(
            &app,
            Method::GET,
            &format!("/api/v1/github/oauth/status/{flow_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        if val["status"] == "completed" {
            completed = val;
            break;
        }
    }
    assert_eq!(completed["status"], "completed", "got {completed}");
    assert_eq!(completed["account"]["username"], "mock-gh-user");

    mock_srv.abort();
}

#[tokio::test]
async fn http_auto_sync_watcher_live_file_change_and_controls() {
    let _env_lock = GITHUB_ENV_LOCK.lock().await;
    let _g1 = ScopedEnvVar::set("WP_ISOLATED_CLIENTS", "1");
    let _g2 = ScopedEnvVar::set("WP_AUTO_SYNC_DEBOUNCE_MS", "150");

    let tmp = TempDir::new().unwrap();
    let (roots, _, codex_home, _, _, _) = isolated_roots(tmp.path());
    let codex_sessions = codex_home.join("sessions");
    std::fs::create_dir_all(&codex_sessions).unwrap();

    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let state = AppState::new(core, None, true);
    let running_watcher = wp_hub::watcher::start_auto_sync_watcher(state.clone());
    let app = build_router(state);

    // 1. Watcher status reports watching the Codex sessions directory
    let (st_w, w_status) = send_req(&app, Method::GET, "/api/v1/sync/watcher-status", None).await;
    assert_eq!(st_w, StatusCode::OK);
    assert_eq!(w_status["enabled"], true);
    assert_eq!(w_status["state"], "watching");
    assert!(!w_status["watched_dirs"].as_array().unwrap().is_empty());

    // 2. Pause & resume endpoints work cleanly
    let (st_p, paused) = send_req(
        &app,
        Method::POST,
        "/api/v1/sync/watcher",
        Some(json!({ "paused": true })),
    )
    .await;
    assert_eq!(st_p, StatusCode::OK);
    assert_eq!(paused["paused"], true);
    assert_eq!(paused["state"], "paused");

    let (st_r, resumed) = send_req(
        &app,
        Method::POST,
        "/api/v1/sync/watcher",
        Some(json!({ "paused": false })),
    )
    .await;
    assert_eq!(st_r, StatusCode::OK);
    assert_eq!(resumed["paused"], false);
    assert_eq!(resumed["state"], "watching");

    // 3. Write a brand-new Codex session pointing at a real directory -> watcher auto-indexes it
    //    and reports unimported_projects_count == 1 WITHOUT auto-importing the project!
    let new_proj_dir = tmp.path().join("live-watched-project");
    std::fs::create_dir_all(&new_proj_dir).unwrap();
    let cwd_json = serde_json::to_string(&new_proj_dir.to_string_lossy().to_string()).unwrap();
    std::fs::write(
        codex_sessions.join("rollout-live-watch-1.jsonl"),
        format!(
            "{{\"timestamp\":\"2026-11-27T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"watch-live-1\",\"cwd\":{cwd_json}}}}}\n{{\"timestamp\":\"2026-11-27T10:00:01Z\",\"type\":\"response_item\",\"payload\":{{\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"WATCHER_LIVE_INDEX_TOKEN\"}}]}}}}\n"
        ),
    )
    .unwrap();

    let mut synced = Value::Null;
    for _ in 0..35 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let (st, val) = send_req(&app, Method::GET, "/api/v1/sync/watcher-status", None).await;
        assert_eq!(st, StatusCode::OK);
        if val["total_syncs"].as_u64().unwrap_or(0) >= 1 {
            synced = val;
            break;
        }
    }
    assert!(
        synced["total_syncs"].as_u64().unwrap_or(0) >= 1,
        "expected watcher to auto-sync after file write, got {synced}"
    );
    assert_eq!(synced["unimported_projects_count"], 1);

    // Newly written session is searchable immediately
    let (st_s, search) = send_req(
        &app,
        Method::GET,
        "/api/v1/sessions/search?q=WATCHER_LIVE_INDEX_TOKEN",
        None,
    )
    .await;
    assert_eq!(st_s, StatusCode::OK);
    assert_eq!(search["hits"].as_array().unwrap().len(), 1);

    // Projects list remains empty (strictly zero auto-import)
    let (st_pr, projs) = send_req(&app, Method::GET, "/api/v1/projects", None).await;
    assert_eq!(st_pr, StatusCode::OK);
    assert_eq!(projs.as_array().unwrap().len(), 0);

    // Manual trigger works too
    let (st_t, triggered) = send_req(&app, Method::POST, "/api/v1/sync/trigger", None).await;
    assert_eq!(st_t, StatusCode::OK);
    assert!(triggered["last_sync_at"].is_string());

    running_watcher.stop();
}

#[tokio::test]
async fn http_github_client_tunnels_through_http_connect_and_socks5_proxies() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let _env_lock = GITHUB_ENV_LOCK.lock().await;

    // 1. In-process mock GitHub API server
    let mock_router = axum::Router::new()
        .route(
            "/user",
            axum::routing::get(|| async { axum::Json(json!({ "login": "proxied-octo" })) }),
        )
        .route(
            "/user/repos",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        );
    let api_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_addr = api_listener.local_addr().unwrap();
    let api_srv = tokio::spawn(async move {
        let _ = axum::serve(api_listener, mock_router).await;
    });

    // 2. Minimal HTTP CONNECT proxy
    let http_proxy_hits = Arc::new(AtomicUsize::new(0));
    let http_hits_clone = Arc::clone(&http_proxy_hits);
    let http_proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_proxy_addr = http_proxy_listener.local_addr().unwrap();
    let http_proxy_srv = tokio::spawn(async move {
        while let Ok((mut client, _)) = http_proxy_listener.accept().await {
            let hits = Arc::clone(&http_hits_clone);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut b = [0u8; 1];
                while buf.len() < 4096 {
                    if client.read(&mut b).await.unwrap_or(0) == 0 {
                        return;
                    }
                    buf.push(b[0]);
                    if buf.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&buf);
                let first = head.lines().next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("");
                let target = parts.next().unwrap_or("");
                if method != "CONNECT" || target.is_empty() {
                    let _ = client.write_all(b"HTTP/1.1 405 Bad\r\n\r\n").await;
                    return;
                }
                let Ok(mut upstream) = tokio::net::TcpStream::connect(target).await else {
                    let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
                    return;
                };
                hits.fetch_add(1, Ordering::SeqCst);
                let _ = client
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await;
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            });
        }
    });

    // 3. Minimal SOCKS5 proxy (RFC 1928, no-auth + ATYP=domain)
    let socks_proxy_hits = Arc::new(AtomicUsize::new(0));
    let socks_hits_clone = Arc::clone(&socks_proxy_hits);
    let socks_proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let socks_proxy_addr = socks_proxy_listener.local_addr().unwrap();
    let socks_proxy_srv = tokio::spawn(async move {
        while let Ok((mut client, _)) = socks_proxy_listener.accept().await {
            let hits = Arc::clone(&socks_hits_clone);
            tokio::spawn(async move {
                let mut g = [0u8; 2];
                if client.read_exact(&mut g).await.is_err() || g[0] != 0x05 {
                    return;
                }
                let mut methods = vec![0u8; g[1] as usize];
                if client.read_exact(&mut methods).await.is_err() {
                    return;
                }
                if client.write_all(&[0x05, 0x00]).await.is_err() {
                    return;
                }
                let mut hdr = [0u8; 4];
                if client.read_exact(&mut hdr).await.is_err() || hdr[1] != 0x01 || hdr[3] != 0x03 {
                    return;
                }
                let mut dlen = [0u8; 1];
                if client.read_exact(&mut dlen).await.is_err() {
                    return;
                }
                let mut domain = vec![0u8; dlen[0] as usize];
                if client.read_exact(&mut domain).await.is_err() {
                    return;
                }
                let mut pbuf = [0u8; 2];
                if client.read_exact(&mut pbuf).await.is_err() {
                    return;
                }
                let host = String::from_utf8_lossy(&domain).to_string();
                let port = u16::from_be_bytes(pbuf);
                let Ok(mut upstream) = tokio::net::TcpStream::connect((host.as_str(), port)).await
                else {
                    let _ = client
                        .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                        .await;
                    return;
                };
                hits.fetch_add(1, Ordering::SeqCst);
                let _ = client
                    .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                    .await;
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            });
        }
    });

    let _g_api = ScopedEnvVar::set("WP_GITHUB_API_BASE", format!("http://{api_addr}"));
    let _g_iso = ScopedEnvVar::set("WP_ISOLATED_CLIENTS", "1");
    let _g_no_proxy = ScopedEnvVar::remove("NO_PROXY");
    let _g_no_proxy_lower = ScopedEnvVar::remove("no_proxy");

    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    // Verify HTTP CONNECT tunnel
    {
        let _g_proxy = ScopedEnvVar::set("WP_GITHUB_PROXY", format!("http://{http_proxy_addr}"));
        let (st, val) = send_req(
            &app,
            Method::PUT,
            "/api/v1/github/token",
            Some(json!({ "token": "wf_mock_http_proxy_tok_1" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "resp={val}");
        assert_eq!(val["connected"], true);
        assert_eq!(val["username"], "proxied-octo");
        assert!(http_proxy_hits.load(Ordering::SeqCst) >= 1);
    }

    // Verify SOCKS5 tunnel
    {
        let _g_proxy =
            ScopedEnvVar::set("WP_GITHUB_PROXY", format!("socks5h://{socks_proxy_addr}"));
        let (st, val) = send_req(
            &app,
            Method::PUT,
            "/api/v1/github/token",
            Some(json!({ "token": "wf_mock_socks_proxy_tok_2" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "resp={val}");
        assert_eq!(val["connected"], true);
        assert_eq!(val["username"], "proxied-octo");
        assert!(socks_proxy_hits.load(Ordering::SeqCst) >= 1);
    }

    api_srv.abort();
    http_proxy_srv.abort();
    socks_proxy_srv.abort();
}

#[tokio::test]
async fn tauri_cors_origins_and_recent_achievements_open_prs_refresh() {
    use wp_core::dto::github::{GitHubPrSummaryDto, GitHubRepoItemDto, GitHubRepoSnapshotDto};

    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    // Seed a project linked to a GitHub snapshot with 1 open PR + 1 merged PR
    let now = chrono::Utc::now().to_rfc3339();
    let proj = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "CORS Pulse Project".to_string(),
            slug: Some("cors-pulse".to_string()),
            description: None,
            status: Some(wp_core::dto::common::ProjectStatus::InProgress),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();
    core.update_project(
        &proj.id,
        wp_core::dto::projects::UpdateProjectRequest {
            github_repo: Some(Some("alice/cors-pulse".to_string())),
            ..Default::default()
        },
    )
    .unwrap();
    core.save_github_repo_snapshot(&GitHubRepoSnapshotDto {
        repo: GitHubRepoItemDto {
            full_name: "alice/cors-pulse".to_string(),
            name: "cors-pulse".to_string(),
            owner: "alice".to_string(),
            html_url: "https://github.com/alice/cors-pulse".to_string(),
            description: None,
            default_branch: "main".to_string(),
            private: false,
            stargazers_count: 1,
            forks_count: 0,
            open_issues_count: 0,
            language: Some("Rust".to_string()),
            pushed_at: Some(now.clone()),
        },
        branches_count: 2,
        prs: vec![GitHubPrSummaryDto {
            number: 7,
            title: "Open Tauri CORS PR".to_string(),
            state: "open".to_string(),
            draft: false,
            merged: false,
            merged_at: None,
            html_url: "https://github.com/alice/cors-pulse/pull/7".to_string(),
            user_login: Some("alice".to_string()),
            head_ref: Some("feat/tauri-cors".to_string()),
            base_ref: Some("main".to_string()),
            labels: vec![],
            created_at: now.clone(),
            updated_at: now.clone(),
        }],
        open_prs_count: 1,
        merged_prs_count: 0,
        issues: vec![],
        open_issues_count: 0,
        closed_issues_count: 0,
        milestones: vec![],
        ci_runs: vec![],
        releases: vec![],
        fetched_at: now,
    })
    .unwrap();

    let app = build_router(AppState::new(core, None, true));

    // 1. Verify all Tauri v2 + local loopback origins receive Access-Control-Allow-Origin
    for origin in [
        "tauri://localhost",
        "http://tauri.localhost",
        "https://tauri.localhost",
        "http://127.0.0.1:18420",
        "http://localhost:5173",
    ] {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/health")
            .header(header::ORIGIN, origin)
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some(origin),
            "expected CORS allow-origin for {origin}"
        );
    }

    // 2. Verify untrusted origin is NOT echoed in Access-Control-Allow-Origin
    let untrusted_req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/health")
        .header(header::ORIGIN, "https://evil.example.com")
        .body(Body::empty())
        .unwrap();
    let untrusted_resp = app.clone().oneshot(untrusted_req).await.unwrap();
    assert!(
        untrusted_resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none(),
        "untrusted origin must not receive Access-Control-Allow-Origin"
    );

    // 3. Verify preflight OPTIONS covers GET/POST/PUT/PATCH/DELETE, custom headers, and PNA
    let preflight_req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/api/v1/projects")
        .header(header::ORIGIN, "http://tauri.localhost")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "PATCH")
        .header(
            header::ACCESS_CONTROL_REQUEST_HEADERS,
            "content-type, x-wp-client",
        )
        .header("access-control-request-private-network", "true")
        .body(Body::empty())
        .unwrap();
    let preflight_resp = app.clone().oneshot(preflight_req).await.unwrap();
    assert_eq!(preflight_resp.status(), StatusCode::OK);
    assert_eq!(
        preflight_resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("http://tauri.localhost")
    );
    let methods = preflight_resp
        .headers()
        .get(header::ACCESS_CONTROL_ALLOW_METHODS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    for expected in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
        assert!(
            methods.contains(expected),
            "preflight allow-methods '{methods}' missing {expected}"
        );
    }
    let allow_headers_lc = preflight_resp
        .headers()
        .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    assert!(allow_headers_lc.contains("content-type"));
    assert!(allow_headers_lc.contains("x-wp-client"));
    assert_eq!(
        preflight_resp
            .headers()
            .get("access-control-allow-private-network")
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );

    // 4. Verify SSE /api/v1/events returns CORS header (do not collect infinite stream body)
    let sse_req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/events")
        .header(header::ORIGIN, "tauri://localhost")
        .body(Body::empty())
        .unwrap();
    let sse_resp = app.clone().oneshot(sse_req).await.unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert_eq!(
        sse_resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("tauri://localhost")
    );
    assert!(sse_resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("text/event-stream")));

    // 5. Verify GET /api/v1/achievements/recent?refresh=true returns open_prs & open_prs_count
    let (st, pulse) = send_req(
        &app,
        Method::GET,
        "/api/v1/achievements/recent?days=14&limit=20&refresh=true",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pulse["stats"]["open_prs_count"], 1);
    let open_prs = pulse["open_prs"].as_array().unwrap();
    assert_eq!(open_prs.len(), 1);
    assert_eq!(open_prs[0]["item"]["kind"], "pr_open");
    assert_eq!(open_prs[0]["item"]["badge"], "#7");

    // 6. Verify GET /api/v1/analytics/global exposes client_activity_14d
    let (st, ga) = send_req(&app, Method::GET, "/api/v1/analytics/global", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(ga["client_activity_14d"].is_array());
}

#[tokio::test]
async fn hub_intelligence_advisor_dev_ports_and_mcp_workflow_brief() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let proj = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "Intel Alpha".to_string(),
            slug: Some("intel-alpha".to_string()),
            description: Some("Intelligence test project".to_string()),
            status: None,
            next_action: Some("Ship v1".to_string()),
            local_path: Some(tmp.path().to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();
    let state = AppState::new(core, None, true);
    let app = build_router(state);

    for (method, path, body) in [
        (Method::GET, "/api/v1/intelligence/habits?days=30", None),
        (Method::GET, "/api/v1/intelligence/project-tags", None),
        (Method::GET, "/api/v1/intelligence/skills/audit", None),
        (Method::GET, "/api/v1/intelligence/instructions/audit", None),
        (Method::GET, "/api/v1/intelligence/portfolio", None),
        (
            Method::GET,
            &format!("/api/v1/intelligence/projects/{}/worktrees", proj.id),
            None,
        ),
        (
            Method::POST,
            "/api/v1/intelligence/advisor/context",
            Some(json!({ "scenario": "global", "budget_mode": "compact" })),
        ),
    ] {
        let (st, val) = send_req(&app, method, path, body).await;
        assert_eq!(
            st,
            StatusCode::OK,
            "expected 200 on {path}, got {st}: {val}"
        );
    }

    let (st_mcp, mcp_res) = send_req(
        &app,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 77,
            "method": "tools/call",
            "params": {
                "name": "get_workflow_brief",
                "arguments": { "project_slug_or_path": "intel-alpha", "include_experiences": true, "include_skill_hints": true }
            }
        })),
    )
    .await;
    assert_eq!(st_mcp, StatusCode::OK);
    assert_eq!(mcp_res["result"]["isError"], false);
    assert_eq!(
        mcp_res["result"]["structuredContent"]["project_slug"],
        "intel-alpha"
    );
}

fn create_sample_hub_workflow(core: &WpCore) -> wp_core::dto::workflows::WorkflowConfig {
    let seed = wp_core::workflows::builtin_reference_workflow_seed();
    core.create_workflow(wp_core::dto::workflows::CreateWorkflowRequest {
        name: "默认参考模板".to_string(),
        description: seed.description,
        planner: seed.planner,
        subagents: seed
            .subagents
            .into_iter()
            .enumerate()
            .map(|(i, s)| wp_core::dto::workflows::WorkflowSubagentInput {
                id: None,
                sort_order: Some((i + 1) as i32),
                name: s.name,
                responsibility: s.responsibility,
                is_readonly: s.is_readonly,
                client_id: s.client_id,
                model_id: s.model_id,
                reasoning_effort: s.reasoning_effort,
                custom_params: s.custom_params,
            })
            .collect(),
        execution_rules: seed.execution_rules,
        bound_project_ids: vec![],
    })
    .unwrap()
}

#[tokio::test]
async fn workflows_crud_clone_reset_builtin_and_project_bindings_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let p1 = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "WF Bind 1".to_string(),
            slug: Some("wf-bind-1".to_string()),
            description: None,
            status: None,
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();
    let p2 = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "WF Bind 2".to_string(),
            slug: Some("wf-bind-2".to_string()),
            description: None,
            status: None,
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();

    let state = AppState::new(core, None, true);
    let mut rx = state.events.subscribe();
    let app = build_router(state);

    // 1. Fresh DB starts with empty workflow list (no pre-seeded builtin row)
    let (st, list_val) = send_req(&app, Method::GET, "/api/v1/workflows", None).await;
    assert_eq!(st, StatusCode::OK);
    let arr = list_val.as_array().unwrap();
    assert!(
        arr.is_empty(),
        "expected empty workflow list initially, got {list_val}"
    );

    // Unknown workflow reset-builtin -> 404
    let (st_rst, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows/nonexistent-wf-id/reset-builtin",
        None,
    )
    .await;
    assert_eq!(st_rst, StatusCode::NOT_FOUND);

    // 2. Create, clone, bind/unbind M:N, delete (and verify subagents inherit planner client_id)
    let (st_cr, cr_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows",
        Some(json!({
            "name": "REST Custom WF",
            "description": "Created via REST",
            "planner": {
                "client_id": "claude",
                "model_id": "future-claude-v9",
                "reasoning_effort": "high",
                "custom_params": "",
                "responsibility": "Plan everything"
            },
            "subagents": [
                {
                    "name": "Impl Agent",
                    "responsibility": "Write code",
                    "is_readonly": false,
                    "client_id": "codex",
                    "model_id": "future-codex-v9",
                    "reasoning_effort": "high"
                },
                {
                    "name": "Review Agent",
                    "responsibility": "Readonly audit",
                    "is_readonly": true,
                    "client_id": "antigravity",
                    "model_id": "future-gemini-v9",
                    "reasoning_effort": "high"
                }
            ],
            "execution_rules": "1. Work in worktrees.",
            "bound_project_ids": [p1.id]
        })),
    )
    .await;
    assert_eq!(st_cr, StatusCode::CREATED);
    let wf_id = cr_val["id"].as_str().unwrap().to_string();
    assert_eq!(cr_val["subagents"].as_array().unwrap().len(), 2);
    assert_eq!(cr_val["subagents"][0]["client_id"], "claude");
    assert_eq!(cr_val["subagents"][1]["client_id"], "claude");

    let (st_cl, cl_val) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{wf_id}/clone"),
        None,
    )
    .await;
    assert_eq!(st_cl, StatusCode::CREATED);
    let clone_id = cl_val["id"].as_str().unwrap().to_string();
    assert_eq!(cl_val["name"], "REST Custom WF (副本)");

    // Non-builtin reset -> 422
    let (st_bad_rst, _) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{wf_id}/reset-builtin"),
        None,
    )
    .await;
    assert_eq!(st_bad_rst, StatusCode::UNPROCESSABLE_ENTITY);

    // M:N bindings: bind p1 & p2 to wf_id, and p1 to clone_id
    let (st_set, set_val) = send_req(
        &app,
        Method::PUT,
        &format!("/api/v1/workflows/{wf_id}/projects"),
        Some(json!({ "project_ids": [p1.id, p2.id] })),
    )
    .await;
    assert_eq!(st_set, StatusCode::OK);
    assert_eq!(set_val["bound_project_ids"].as_array().unwrap().len(), 2);

    let (st_add, add_val) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{clone_id}/projects/{}", p1.id),
        None,
    )
    .await;
    assert_eq!(st_add, StatusCode::OK);
    assert_eq!(add_val["bound_project_ids"].as_array().unwrap().len(), 1);

    let (st_p1, p1_wfs) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/projects/{}/workflows", p1.id),
        None,
    )
    .await;
    assert_eq!(st_p1, StatusCode::OK);
    assert_eq!(p1_wfs.as_array().unwrap().len(), 2);

    // Unbind p1 from wf_id -> returns 200 OK with updated WorkflowConfig
    let (st_unb, unb_val) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/workflows/{wf_id}/projects/{}", p1.id),
        None,
    )
    .await;
    assert_eq!(st_unb, StatusCode::OK);
    assert_eq!(unb_val["bound_project_ids"], json!([p2.id]));

    // Delete clone -> 204
    let (st_del, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/workflows/{clone_id}"),
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::NO_CONTENT);

    // Verify SSE event emitted
    let mut saw_wf_event = false;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, wp_core::dto::common::HubEvent::WorkflowUpdated { .. }) {
            saw_wf_event = true;
            break;
        }
    }
    assert!(saw_wf_event, "expected WorkflowUpdated SSE event");
}

#[tokio::test]
async fn registry_custom_models_and_clients_crud_and_workflow_sync_and_launch_prompt() {
    let tmp = TempDir::new().unwrap();
    let (roots, gemini_root, codex_home, _cindy_home, claude_json, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let repo_dir = tmp.path().join("sync-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let proj = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "Sync Hub Proj".to_string(),
            slug: Some("sync-hub".to_string()),
            description: None,
            status: Some(wp_core::dto::common::ProjectStatus::InProgress),
            next_action: Some("Sync rules".to_string()),
            local_path: Some(repo_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();
    let sample_wf = create_sample_hub_workflow(&core);
    core.add_workflow_project(&sample_wf.id, &proj.id).unwrap();

    let state = AppState::new(core, None, true);
    let app = build_router(state);

    // 1. Custom models CRUD
    let (st_m, m_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/registry/models",
        Some(json!({
            "client_id": "opencode",
            "model_id": "custom/next-gen-model-x1",
            "display_name": "Next Gen X1",
            "reasoning_effort": "max",
            "params_json": "{\"max_tokens\":32768}"
        })),
    )
    .await;
    assert_eq!(st_m, StatusCode::CREATED);
    let model_entry_id = m_val["id"].as_str().unwrap().to_string();

    let (st_ml, ml_val) = send_req(&app, Method::GET, "/api/v1/registry/models", None).await;
    assert_eq!(st_ml, StatusCode::OK);
    assert_eq!(ml_val.as_array().unwrap().len(), 1);

    let (st_mu, mu_val) = send_req(
        &app,
        Method::PUT,
        &format!("/api/v1/registry/models/{model_entry_id}"),
        Some(json!({
            "model_id": "custom/next-gen-model-x2",
            "display_name": "Next Gen X2"
        })),
    )
    .await;
    assert_eq!(st_mu, StatusCode::OK);
    assert_eq!(mu_val["model_id"], "custom/next-gen-model-x2");

    // 2. Custom clients CRUD
    let custom_rule = tmp.path().join("clients").join("opencode").join("RULES.md");
    let custom_mcp = tmp.path().join("clients").join("opencode").join("mcp.json");
    let (st_c, c_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/registry/clients",
        Some(json!({
            "id": "opencode",
            "name": "OpenCode CLI",
            "cli_command": "opencode",
            "launch_args_template": "--prompt {prompt}",
            "rule_file_path": custom_rule,
            "rule_format": "markdown_managed",
            "mcp_config_path": custom_mcp,
            "mcp_config_format": "json_mcp_servers"
        })),
    )
    .await;
    assert_eq!(st_c, StatusCode::CREATED);
    assert_eq!(c_val["id"], "opencode");

    // 3. Seed user files & run workflow sync across antigravity, codex, claude, t3, opencode
    std::fs::write(gemini_root.join("GEMINI.md"), "# Existing Gemini\n").unwrap();
    std::fs::write(codex_home.join("AGENTS.md"), "# Existing Codex\n").unwrap();
    std::fs::write(&claude_json, "{\"existingFlag\":true}\n").unwrap();

    let (st_sync, sync_val) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{}/sync", sample_wf.id),
        Some(json!({
            "client_ids": ["antigravity", "codex", "claude", "t3", "opencode"],
            "dry_run": false,
            "register_mcp": true,
            "command_path": "/usr/bin/wp-mcp"
        })),
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK, "resp={sync_val}");
    assert!(!sync_val["backup_id"].as_str().unwrap().is_empty());
    assert_eq!(sync_val["synced_clients"].as_array().unwrap().len(), 5);
    assert!(std::fs::read_to_string(gemini_root.join("GEMINI.md"))
        .unwrap()
        .contains("# Existing Gemini"));
    assert!(repo_dir
        .join(".agent")
        .join("rules")
        .join("work-platform.md")
        .is_file());
    assert!(custom_rule.is_file());
    assert!(custom_mcp.is_file());

    // 4. Launch prompt generation
    let (st_lp, lp_val) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{}/launch-prompt", sample_wf.id),
        Some(json!({
            "project_id": proj.id,
            "client_id": "opencode"
        })),
    )
    .await;
    assert_eq!(st_lp, StatusCode::OK);
    let prompt = lp_val["prompt"].as_str().unwrap();
    assert!(prompt.contains("Sync Hub Proj"));
    assert!(prompt.contains("wf_context"));
    assert!(prompt.contains("wf_record"));
    assert!(prompt.contains("\"opencode\""));

    // 5. Delete model & client -> 204
    let (st_dm, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/registry/models/{model_entry_id}"),
        None,
    )
    .await;
    assert_eq!(st_dm, StatusCode::NO_CONTENT);
    let (st_dc, _) = send_req(
        &app,
        Method::DELETE,
        "/api/v1/registry/clients/opencode",
        None,
    )
    .await;
    assert_eq!(st_dc, StatusCode::NO_CONTENT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_http_sse_and_stdio_workflow_tools_parity_and_custom_handoff_client() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let data_dir = tmp.path().join("data");
    let proj_dir = tmp.path().join("parity-repo");
    std::fs::create_dir_all(&proj_dir).unwrap();

    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let parity_proj = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "Parity Proj".to_string(),
            slug: Some("parity-proj".to_string()),
            description: None,
            status: Some(wp_core::dto::common::ProjectStatus::InProgress),
            next_action: Some("Verify MCP parity".to_string()),
            local_path: Some(proj_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();
    let sample_wf = create_sample_hub_workflow(&core);
    core.add_workflow_project(&sample_wf.id, &parity_proj.id)
        .unwrap();
    let proj = parity_proj;

    let (addr, server_handle) = spawn_live_hub(AppState::new(core, None, true)).await;

    // 1. Streamable HTTP POST /mcp: tools/list + workflow_list + workflow_get + workflow_get_for_project + custom handoff_update
    let list_resp = http_raw_request(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list"
        })),
    );
    assert!(list_resp.starts_with("HTTP/1.1 200"));
    let list_body = list_resp.split("\r\n\r\n").nth(1).unwrap();
    let list_json: Value = serde_json::from_str(list_body).unwrap();
    let http_tools = list_json["result"]["tools"].as_array().unwrap();
    let http_names: Vec<&str> = http_tools
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        http_names,
        vec!["wf_skill", "wf_context", "wf_record", "wf_workflow"]
    );
    let rec_tool = http_tools
        .iter()
        .find(|t| t["name"] == "wf_record")
        .unwrap();
    assert!(rec_tool["inputSchema"]["properties"]["client"]
        .get("enum")
        .is_none());

    let wf_proj_http = http_raw_request(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "workflow_get_for_project",
                "arguments": { "project_path": proj_dir.to_string_lossy() }
            }
        })),
    );
    assert!(wf_proj_http.starts_with("HTTP/1.1 200"));
    let wf_proj_http_body = wf_proj_http.split("\r\n\r\n").nth(1).unwrap();
    let wf_proj_http_json: Value = serde_json::from_str(wf_proj_http_body).unwrap();
    assert_eq!(wf_proj_http_json["result"]["isError"], false);
    assert_eq!(wf_proj_http_json["result"]["structuredContent"]["total"], 1);

    // Custom handoff client via POST /api/v1/handoffs
    let handoff_rest = http_raw_request(
        addr,
        "POST",
        "/api/v1/handoffs",
        Some(&json!({
            "project_slug_or_path": "parity-proj",
            "summary_lines": [
                "REST custom client 1",
                "REST custom client 2",
                "REST custom client 3"
            ],
            "client_source": "opencode"
        })),
    );
    assert!(handoff_rest.starts_with("HTTP/1.1 200"));
    let handoff_body = handoff_rest.split("\r\n\r\n").nth(1).unwrap();
    let handoff_json: Value = serde_json::from_str(handoff_body).unwrap();
    assert!(handoff_json["capsule"]
        .as_str()
        .unwrap()
        .contains("opencode"));

    // Preserved guardrail template & actions runs endpoints
    let guardrail_resp = http_raw_request(
        addr,
        "GET",
        "/api/v1/intelligence/instructions/guardrail-template?client=claude",
        None,
    );
    assert!(guardrail_resp.starts_with("HTTP/1.1 200"));
    let gh_runs_resp = http_raw_request(
        addr,
        "GET",
        "/api/v1/github/repos/octo/demo/actions/runs",
        None,
    );
    assert!(!gh_runs_resp.starts_with("HTTP/1.1 404"));

    // 2. Spawn real wp-mcp binary pointing at live wp-hub -> exact parity with HTTP /mcp
    let wp_mcp_path = find_or_build_wp_mcp_bin();
    let hub_url = format!("http://{addr}");
    let inputs = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "workflow_get_for_project",
                "arguments": { "project_id": proj.id }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "workflow_get",
                "arguments": { "workflow_id": sample_wf.id }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "workflow_list",
                "arguments": { "project_id": proj.id }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "handoff_update",
                "arguments": {
                    "project_slug_or_path": "parity-proj",
                    "summary_lines": ["Stdio online 1", "Stdio online 2", "Stdio online 3"],
                    "client_source": "custom-stdio-agent"
                }
            }
        }),
    ];

    let output = tokio::task::spawn_blocking(move || {
        let mut child = Command::new(wp_mcp_path)
            .arg("--data-dir")
            .arg(&data_dir)
            .arg("--hub-url")
            .arg(&hub_url)
            .env("WP_ISOLATED_CLIENTS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            let mut stdin = child.stdin.take().unwrap();
            for item in &inputs {
                writeln!(stdin, "{}", serde_json::to_string(item).unwrap()).unwrap();
            }
            stdin.flush().unwrap();
        }
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap();

    assert!(output.status.success());
    let stdout_str = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<Value> = stdout_str
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[1]["result"]["tools"], list_json["result"]["tools"]);
    assert_eq!(
        lines[2]["result"]["structuredContent"],
        wf_proj_http_json["result"]["structuredContent"]
    );
    assert_eq!(
        lines[3]["result"]["structuredContent"]["workflow"]["id"],
        sample_wf.id
    );
    assert_eq!(lines[4]["result"]["structuredContent"]["total"], 1);
    assert_eq!(lines[5]["result"]["isError"], false);
    assert!(lines[5]["result"]["structuredContent"]["capsule"]
        .as_str()
        .unwrap()
        .contains("custom-stdio-agent"));

    server_handle.abort();
}

#[tokio::test]
async fn workflow_sync_http_rollback_roundtrip_409_and_404() {
    let tmp = TempDir::new().unwrap();
    let (roots, gemini_root, codex_home, _cindy_home, _claude_json, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let repo_dir = tmp.path().join("rollback-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let rb_proj = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "Rollback Proj".to_string(),
            slug: Some("rollback-proj".to_string()),
            description: None,
            status: Some(wp_core::dto::common::ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(repo_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();
    let sample_wf = create_sample_hub_workflow(&core);
    core.add_workflow_project(&sample_wf.id, &rb_proj.id)
        .unwrap();
    let proj = rb_proj;
    let _ = proj;

    let gemini_md = gemini_root.join("GEMINI.md");
    let orig_gemini = "# User Gemini CRLF\r\nRule 1\r\n";
    std::fs::write(&gemini_md, orig_gemini).unwrap();
    let codex_toml = codex_home.join("config.toml");
    let orig_toml = "# Comment preserved\r\n[mcp_servers.other]\r\ncommand = \"other\"\r\n";
    std::fs::write(&codex_toml, orig_toml).unwrap();

    let custom_ded_rule = tmp.path().join("clients").join("ded").join("WORKFLOW.md");
    core.create_custom_client(wp_core::dto::workflows::UpsertCustomClientRequest {
        id: Some("ded-client".to_string()),
        name: "Dedicated Rollback".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(custom_ded_rule.to_string_lossy().into_owned()),
        rule_format: Some("dedicated_file".to_string()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();

    let state = AppState::new(core, None, true);
    let mut sse_rx = state.events.subscribe();
    let app = build_router(state);

    // 1. Sync creates backup_id & mutates disk
    let (st_sync, sync_val) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{}/sync", sample_wf.id),
        Some(json!({
            "client_ids": ["antigravity", "codex", "ded-client"],
            "dry_run": false,
            "register_mcp": true,
            "command_path": "/usr/bin/wp-mcp"
        })),
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK, "sync={sync_val}");
    let backup_id = sync_val["backup_id"].as_str().unwrap().to_string();
    assert!(!backup_id.is_empty());
    assert!(custom_ded_rule.is_file());
    let proj_ag_rule = repo_dir
        .join(".agent")
        .join("rules")
        .join("work-platform.md");
    assert!(proj_ag_rule.is_file());

    // Drain sync events
    while sse_rx.try_recv().is_ok() {}

    // 2. Rollback -> 200, restores exact CRLF bytes, deletes created files, emits SyncCompleted
    let (st_rb, rb_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows/sync/rollback",
        Some(json!({ "backup_id": backup_id })),
    )
    .await;
    assert_eq!(st_rb, StatusCode::OK, "rollback={rb_val}");
    let restored = rb_val["restored_files"].as_array().unwrap();
    assert!(!restored.is_empty());
    assert_eq!(std::fs::read_to_string(&gemini_md).unwrap(), orig_gemini);
    assert_eq!(std::fs::read_to_string(&codex_toml).unwrap(), orig_toml);
    assert!(!custom_ded_rule.exists());
    assert!(!proj_ag_rule.exists());

    let mut saw_sync_completed = false;
    let mut saw_workflow_updated = false;
    while let Ok(ev) = sse_rx.try_recv() {
        match ev {
            wp_core::dto::common::HubEvent::SyncCompleted {
                synced_targets,
                drift_count,
            } => {
                assert_eq!(drift_count, 0);
                assert_eq!(synced_targets.len(), restored.len());
                saw_sync_completed = true;
            }
            wp_core::dto::common::HubEvent::WorkflowUpdated {
                workflow_id,
                action,
            } => {
                assert_eq!(workflow_id, sample_wf.id);
                assert_eq!(action, "sync_rolled_back");
                saw_workflow_updated = true;
            }
            _ => {}
        }
    }
    assert!(saw_sync_completed, "expected HubEvent::SyncCompleted");
    assert!(saw_workflow_updated, "expected HubEvent::WorkflowUpdated");

    // Verify GET /api/v1/workflows/{id} synced_clients reflects rollback state
    let (st_wf_after_rb, wf_after_rb) = send_req(
        &app,
        Method::GET,
        &format!("/api/v1/workflows/{}", sample_wf.id),
        None,
    )
    .await;
    assert_eq!(st_wf_after_rb, StatusCode::OK);
    assert_eq!(
        wf_after_rb["synced_clients"].as_array().unwrap().len(),
        0,
        "expected synced_clients to be empty after rollback, got {wf_after_rb}"
    );

    // 3. Repeat same rollback -> 409 Conflict
    let (st_409, err_409) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows/sync/rollback",
        Some(json!({ "backup_id": backup_id })),
    )
    .await;
    assert_eq!(st_409, StatusCode::CONFLICT);
    assert_eq!(err_409["error"]["kind"], "conflict");

    // 4. Unknown backup_id -> 404 NotFound
    let (st_404, err_404) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows/sync/rollback",
        Some(json!({ "backup_id": "unknown-backup-id" })),
    )
    .await;
    assert_eq!(st_404, StatusCode::NOT_FOUND);
    assert_eq!(err_404["error"]["kind"], "not_found");

    // 5. Empty body when no pending workflow_sync backup -> 404 NotFound
    let (st_empty_404, _) =
        send_req(&app, Method::POST, "/api/v1/workflows/sync/rollback", None).await;
    assert_eq!(st_empty_404, StatusCode::NOT_FOUND);

    // 6. Whitespace backup_id -> 422 Validation
    let (st_422, err_422) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows/sync/rollback",
        Some(json!({ "backup_id": "   " })),
    )
    .await;
    assert_eq!(st_422, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(err_422["error"]["kind"], "validation");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_sync_concurrent_http_requests_preserve_integrity() {
    let tmp = TempDir::new().unwrap();
    let (roots, gemini_root, codex_home, _cindy_home, claude_json, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    let gemini_md = gemini_root.join("GEMINI.md");
    let codex_agents = codex_home.join("AGENTS.md");
    let codex_toml = codex_home.join("config.toml");
    std::fs::write(&gemini_md, "# Existing Gemini\nLine A\n").unwrap();
    std::fs::write(&codex_agents, "# Existing Codex\nLine B\n").unwrap();
    std::fs::write(
        &codex_toml,
        "[mcp_servers.sibling]\ncommand = \"sib\"\nargs = []\n",
    )
    .unwrap();
    std::fs::write(
        &claude_json,
        "{\"mcpServers\":{\"sibling\":{\"command\":\"npx\",\"args\":[]}}}\n",
    )
    .unwrap();

    let conc_wf = create_sample_hub_workflow(&core);
    let state = AppState::new(core, None, true);
    let app = build_router(state);

    let mut set = tokio::task::JoinSet::new();
    for i in 0..8 {
        let app_clone = app.clone();
        let wf_id = conc_wf.id.clone();
        set.spawn(async move {
            let clients = if i % 2 == 0 {
                json!(["antigravity", "codex", "claude"])
            } else {
                json!(["codex", "claude", "t3"])
            };
            send_req(
                &app_clone,
                Method::POST,
                &format!("/api/v1/workflows/{wf_id}/sync"),
                Some(json!({
                    "client_ids": clients,
                    "dry_run": false,
                    "register_mcp": true,
                    "command_path": "/usr/bin/wp-mcp"
                })),
            )
            .await
        });
    }

    while let Some(res) = set.join_next().await {
        let (st, val) = res.unwrap();
        assert_eq!(st, StatusCode::OK, "concurrent sync failed: {val}");
    }

    assert!(std::fs::read_to_string(&gemini_md)
        .unwrap()
        .contains("# Existing Gemini"));
    assert!(std::fs::read_to_string(&codex_agents)
        .unwrap()
        .contains("# Existing Codex"));
    assert!(std::fs::read_to_string(&codex_toml)
        .unwrap()
        .contains("[mcp_servers.sibling]"));
    let claude_val: Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert_eq!(claude_val["mcpServers"]["sibling"]["command"], "npx");

    let (st_prev, prev_val) =
        send_req(&app, Method::POST, "/api/v1/sync/preview", Some(json!({}))).await;
    assert_eq!(st_prev, StatusCode::OK);
    for t in prev_val["targets"].as_array().unwrap() {
        assert_ne!(t["drift_status"], "corrupted_marker");
    }
}

#[tokio::test]
async fn custom_registry_http_validation_filter_and_subagent_conflict() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    // (a) Traversal & relative paths rejected at registration with 400 (path_safety)
    for bad in [
        "../../etc/passwd",
        "~/../../outside.md",
        "~/",
        "~//etc/passwd",
        "relative/rules.md",
    ] {
        let (st, err) = send_req(
            &app,
            Method::POST,
            "/api/v1/registry/clients",
            Some(json!({
                "id": "bad-client",
                "name": "Bad",
                "rule_file_path": bad
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "path='{bad}' err={err}");
        assert_eq!(err["error"]["kind"], "path_safety");
    }

    let (st_ok, ok_client) = send_req(
        &app,
        Method::POST,
        "/api/v1/registry/clients",
        Some(json!({
            "id": "good-tilde",
            "name": "Good Tilde",
            "rule_file_path": "~/custom/RULES.md"
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::CREATED, "resp={ok_client}");

    let (st_put_bad, err_put) = send_req(
        &app,
        Method::PUT,
        "/api/v1/registry/clients/good-tilde",
        Some(json!({
            "name": "Good Tilde",
            "rule_file_path": "~/custom/RULES.md",
            "mcp_config_path": "../evil.json"
        })),
    )
    .await;
    assert_eq!(st_put_bad, StatusCode::BAD_REQUEST);
    assert_eq!(err_put["error"]["kind"], "path_safety");

    // (b) Non-object params_json rejected with 422 (validation)
    for non_obj in ["123", "[1,2]", "true", "null"] {
        let (st, err) = send_req(
            &app,
            Method::POST,
            "/api/v1/registry/models",
            Some(json!({
                "model_id": "bad-model",
                "params_json": non_obj
            })),
        )
        .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "params={non_obj}");
        assert_eq!(err["error"]["kind"], "validation");
    }

    // (c) Case-insensitive client_id filter
    let (st_m, m_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/registry/models",
        Some(json!({
            "client_id": "Claude",
            "model_id": "claude-next-z",
            "params_json": "{\"temperature\":0.2}"
        })),
    )
    .await;
    assert_eq!(st_m, StatusCode::CREATED);
    assert_eq!(m_val["client_id"], "claude");

    for q in ["claude", "CLAUDE"] {
        let (st_q, q_val) = send_req(
            &app,
            Method::GET,
            &format!("/api/v1/registry/models?client_id={q}"),
            None,
        )
        .await;
        assert_eq!(st_q, StatusCode::OK);
        assert_eq!(q_val.as_array().unwrap().len(), 1);
    }

    // (d) Cross-workflow subagent.id reuse returns 409 Conflict on POST and PUT
    let (st_seed_sub, seed_sub_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows",
        Some(json!({
            "name": "Existing Subagent Owner",
            "planner": { "client_id": "claude" },
            "subagents": [{
                "name": "Existing Sub",
                "responsibility": "Own id",
                "is_readonly": false
            }]
        })),
    )
    .await;
    assert_eq!(st_seed_sub, StatusCode::CREATED);
    let stolen_sub_id = seed_sub_val["subagents"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (st_wf_c, err_wf_c) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows",
        Some(json!({
            "name": "Conflict Create",
            "planner": { "client_id": "claude" },
            "subagents": [{
                "id": stolen_sub_id,
                "name": "Stolen",
                "client_id": "codex"
            }]
        })),
    )
    .await;
    assert_eq!(st_wf_c, StatusCode::CONFLICT, "resp={err_wf_c}");
    assert_eq!(err_wf_c["error"]["kind"], "conflict");

    let (st_wf_ok, wf_ok) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows",
        Some(json!({
            "name": "Clean WF",
            "planner": { "client_id": "claude" },
            "subagents": []
        })),
    )
    .await;
    assert_eq!(st_wf_ok, StatusCode::CREATED);
    let clean_id = wf_ok["id"].as_str().unwrap();

    let (st_wf_u, err_wf_u) = send_req(
        &app,
        Method::PUT,
        &format!("/api/v1/workflows/{clean_id}"),
        Some(json!({
            "subagents": [{
                "id": stolen_sub_id,
                "name": "Stolen Update",
                "client_id": "codex"
            }]
        })),
    )
    .await;
    assert_eq!(st_wf_u, StatusCode::CONFLICT, "resp={err_wf_u}");
    assert_eq!(err_wf_u["error"]["kind"], "conflict");
}

#[tokio::test]
async fn http_workflow_clients_discover_reads_codex_cockpit_t3_and_live_v1_models() {
    let mock_router = axum::Router::new().route(
        "/v1/models",
        axum::routing::get(|| async {
            axum::Json(json!({
                "data": [
                    { "id": "gpt-5.4" },
                    { "id": "gpt-5-codex" },
                    { "id": "claude-sonnet-4-5" }
                ]
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let _env_lock = GITHUB_ENV_LOCK.lock().await;
    let tmp = TempDir::new().unwrap();
    let (roots, _gemini_root, codex_home, _cindy_home, _claude_json, _) =
        isolated_roots(tmp.path());

    let cockpit_dir = tmp.path().join("cockpit");
    std::fs::create_dir_all(&cockpit_dir).unwrap();
    std::fs::write(
        cockpit_dir.join("codex-client-models.cache.json"),
        json!({
            "models": [
                { "slug": "cockpit-cached-model", "display_name": "Cockpit Cached" }
            ]
        })
        .to_string(),
    )
    .unwrap();

    std::fs::write(
        codex_home.join("config.toml"),
        format!(
            "model = \"gpt-5.4\"\nmodel_provider = \"ecpa\"\n\n[model_providers.ecpa]\nname = \"ECPA Proxy\"\nbase_url = \"http://{mock_addr}/v1\"\nexperimental_bearer_token = \"local-test-tok\"\n"
        ),
    )
    .unwrap();

    let t3_userdata = PathBuf::from(roots.t3_export_dir.as_deref().unwrap()).join("userdata");
    std::fs::create_dir_all(&t3_userdata).unwrap();
    std::fs::write(
        t3_userdata.join("settings.json"),
        json!({
            "providerInstances": {
                "antigravity": { "driver": "antigravity", "enabled": true },
                "claudeAgent": { "driver": "claudeAgent", "enabled": false }
            }
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        t3_userdata.join("model-manifest.json"),
        json!({
            "manifest": {
                "currentModels": {
                    "antigravity": ["gemini-3-pro"],
                    "claudeAgent": ["disabled-claude-model"]
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    let _g_cockpit = ScopedEnvVar::set("WP_COCKPIT_DIR", cockpit_dir.to_string_lossy());
    let _g_t3 = ScopedEnvVar::remove("WP_T3_USERDATA_DIR");

    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    let (st, val) = send_req(
        &app,
        Method::GET,
        "/api/v1/workflows/clients/discover",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "discover failed: {val}");
    let clients = val.as_array().unwrap();

    let codex = clients.iter().find(|c| c["clientId"] == "codex").unwrap();
    let codex_models: Vec<&str> = codex["discoveredModels"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(codex_models.contains(&"gpt-5.4"), "codex={codex_models:?}");
    assert!(
        codex_models.contains(&"gpt-5-codex"),
        "codex={codex_models:?}"
    );
    assert!(
        codex_models.contains(&"cockpit-cached-model"),
        "codex={codex_models:?}"
    );

    let t3 = clients.iter().find(|c| c["clientId"] == "t3").unwrap();
    let t3_models: Vec<&str> = t3["discoveredModels"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(t3_models.contains(&"gemini-3-pro"), "t3={t3_models:?}");
    assert!(
        !t3_models.contains(&"disabled-claude-model"),
        "disabled provider leaked: {t3_models:?}"
    );

    // Cross-client isolation check: Claude must not inherit Codex/Cockpit/T3 models
    let claude = clients.iter().find(|c| c["clientId"] == "claude").unwrap();
    let claude_models: Vec<&str> = claude["discoveredModels"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(!claude_models.contains(&"cockpit-cached-model"));
    assert!(!claude_models.contains(&"gemini-3-pro"));

    mock_srv.abort();
}

#[tokio::test]
async fn http_workflow_verify_reports_checks_before_and_after_sync() {
    let mock_router = axum::Router::new().route(
        "/v1/models",
        axum::routing::get(|| async { axum::Json(json!({ "data": [{ "id": "gpt-5.4" }] })) }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let _env_lock = GITHUB_ENV_LOCK.lock().await;
    let tmp = TempDir::new().unwrap();
    let (roots, _gemini_root, codex_home, _cindy_home, _claude_json, _) =
        isolated_roots(tmp.path());
    std::fs::write(
        codex_home.join("config.toml"),
        format!(
            "model = \"gpt-5.4\"\nmodel_provider = \"ecpa\"\n\n[model_providers.ecpa]\nname = \"ECPA Proxy\"\nbase_url = \"http://{mock_addr}/v1\"\n"
        ),
    )
    .unwrap();
    let _g_cockpit = ScopedEnvVar::remove("WP_COCKPIT_DIR");
    let _g_t3 = ScopedEnvVar::remove("WP_T3_USERDATA_DIR");

    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let app = build_router(AppState::new(core, None, true));

    let (st_cr, cr_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows",
        Some(json!({
            "name": "Verify Runtime WF",
            "planner": { "client_id": "codex", "model_id": "gpt-5.4" },
            "subagents": [{
                "name": "readonly-checker",
                "responsibility": "Inspect code read-only",
                "is_readonly": true,
                "model_id": "gpt-5.4"
            }],
            "execution_rules": "Run tests."
        })),
    )
    .await;
    assert_eq!(st_cr, StatusCode::CREATED);
    let wf_id = cr_val["id"].as_str().unwrap().to_string();

    // Before sync: single_client & planner_model pass, native_sync is false
    let (st_v1, v1) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{wf_id}/verify"),
        None,
    )
    .await;
    assert_eq!(st_v1, StatusCode::OK, "verify1={v1}");
    let checks1 = v1["checks"].as_array().unwrap();
    assert_eq!(
        checks1
            .iter()
            .find(|c| c["key"] == "single_client")
            .unwrap()["ok"],
        true
    );
    assert_eq!(
        checks1
            .iter()
            .find(|c| c["key"] == "planner_model")
            .unwrap()["ok"],
        true
    );
    assert_eq!(
        checks1.iter().find(|c| c["key"] == "native_sync").unwrap()["ok"],
        false
    );

    // Sync workflow -> creates native .codex/agents/*.toml + SKILL.md + MCP entry
    let (st_sync, sync_val) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{wf_id}/sync"),
        Some(json!({ "client_ids": ["codex"], "dry_run": false, "register_mcp": true })),
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK, "sync={sync_val}");

    // After sync: native_sync is true and overall ok is true
    let (st_v2, v2) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{wf_id}/verify"),
        None,
    )
    .await;
    assert_eq!(st_v2, StatusCode::OK, "verify2={v2}");
    let checks2 = v2["checks"].as_array().unwrap();
    assert_eq!(
        checks2.iter().find(|c| c["key"] == "native_sync").unwrap()["ok"],
        true
    );
    assert_eq!(v2["ok"], true, "expected verified ok=true, got {v2}");

    mock_srv.abort();
}

#[tokio::test]
async fn decisions_api_mock_powers_wf_skill_idea_matching_workflow_route_and_fallbacks() {
    let tmp = TempDir::new().unwrap();
    let (roots, _gemini_root, codex_home, _cindy_home, _claude_json, _) =
        isolated_roots(tmp.path());
    std::fs::create_dir_all(codex_home.join("skills")).unwrap();

    let ext_skill_dir = tmp.path().join("ext-skills").join("omarchy-demo");
    std::fs::create_dir_all(ext_skill_dir.join("references")).unwrap();
    std::fs::write(
        ext_skill_dir.join("SKILL.md"),
        "---\nname: omarchy-demo\ndescription: Build Omarchy desktop apps cleanly\n---\n\n# Omarchy Demo\nUse native desktop conventions.\n",
    )
    .unwrap();
    std::fs::write(
        ext_skill_dir.join("references").join("guide.md"),
        "# Companion Guide\nStep-by-step instructions.\n",
    )
    .unwrap();
    // Place real dir in codex_home/skills/omarchy-demo so vault offloading works cross-platform too
    let sk_dir = codex_home.join("skills").join("omarchy-demo");
    std::fs::create_dir_all(sk_dir.join("references")).unwrap();
    std::fs::copy(ext_skill_dir.join("SKILL.md"), sk_dir.join("SKILL.md")).unwrap();
    std::fs::copy(
        ext_skill_dir.join("references").join("guide.md"),
        sk_dir.join("references").join("guide.md"),
    )
    .unwrap();

    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    core.set_skill_routing_mode(
        "omarchy-demo",
        wp_core::dto::intelligence::SkillRoutingMode::Routed,
    )
    .unwrap();

    let proj = core
        .create_project(wp_core::dto::projects::CreateProjectRequest {
            name: "Telemetry Metrics Service".to_string(),
            slug: Some("telemetry-metrics".to_string()),
            description: Some("Live Prometheus & OpenTelemetry exporter".to_string()),
            status: Some(wp_core::dto::common::ProjectStatus::InProgress),
            next_action: Some("Add live metrics dashboard".to_string()),
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();
    let wf = create_sample_hub_workflow(&core);
    let _wf2 = core
        .create_workflow(wp_core::dto::workflows::CreateWorkflowRequest {
            name: "Codex Fast Flow".to_string(),
            description: "Quick bugfix and test flow in Codex".to_string(),
            planner: wp_core::dto::workflows::WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                model_id: "gpt-5.4".to_string(),
                reasoning_effort: String::new(),
                custom_params: String::new(),
                responsibility: "Fast implementation".to_string(),
            },
            subagents: vec![],
            execution_rules: "Run cargo test before finishing.".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();
    let proj_id = proj.id.clone();
    let wf_id = wf.id.clone();
    let expected_key = ["mock", "-decisions-test-key"].concat();

    let mock_proj_id = proj_id.clone();
    let mock_wf_id = wf_id.clone();
    let mock_expected_key = expected_key.clone();
    let mock_router = axum::Router::new().route(
        "/v1beta/decisions",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, axum::Json(payload): axum::Json<Value>| {
                let p_id = mock_proj_id.clone();
                let w_id = mock_wf_id.clone();
                let exp_k = mock_expected_key.clone();
                async move {
                    let key_ok = headers.get("x-goog-api-key").and_then(|v| v.to_str().ok())
                        == Some(exp_k.as_str());
                    if !key_ok {
                        return (
                            StatusCode::UNAUTHORIZED,
                            axum::Json(json!({ "error": "invalid key" })),
                        );
                    }
                    let mut answers = serde_json::Map::new();
                    if let Some(qs) = payload.get("questions").and_then(|v| v.as_object()) {
                        for (qkey, qdef) in qs {
                            if qkey == "ping" {
                                answers.insert(
                                    qkey.clone(),
                                    json!({ "noul": 0.99, "confidence": 0.99 }),
                                );
                            } else if qkey == "project" {
                                answers.insert(
                                    qkey.clone(),
                                    json!({
                                        "choice": p_id,
                                        "probabilities": { (p_id.clone()): 0.91, "__none__": 0.09 },
                                        "confidence": 0.91
                                    }),
                                );
                            } else if qkey == "workflow" {
                                answers.insert(
                                    qkey.clone(),
                                    json!({
                                        "choice": w_id,
                                        "probabilities": { (w_id.clone()): 0.89 },
                                        "confidence": 0.89
                                    }),
                                );
                            } else if qkey == "client" {
                                answers.insert(
                                    qkey.clone(),
                                    json!({
                                        "choice": "codex",
                                        "probabilities": { "codex": 0.87 },
                                        "confidence": 0.87
                                    }),
                                );
                            } else {
                                let instr = qdef
                                    .get("instructions")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                if instr.contains("omarchy-demo") {
                                    answers.insert(
                                        qkey.clone(),
                                        json!({ "noul": 0.92, "confidence": 0.90 }),
                                    );
                                } else {
                                    answers.insert(
                                        qkey.clone(),
                                        json!({ "noul": 0.05, "confidence": 0.95 }),
                                    );
                                }
                            }
                        }
                    }
                    (StatusCode::OK, axum::Json(json!({ "answers": answers })))
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let app = build_router(AppState::new(core, None, true));

    // Configure Decisions API via settings API and check key masking
    let decisions_url = format!("http://{mock_addr}/v1beta/decisions");
    let (st_put, put_val) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(json!({
            "decisions_api_url": decisions_url,
            "decisions_model": "gemini-decision-1",
            "decisions_api_key": expected_key
        })),
    )
    .await;
    assert_eq!(st_put, StatusCode::OK, "put settings={put_val}");
    assert_eq!(put_val["decisions_api_key_configured"], true);
    let masked = put_val["decisions_api_key_masked"].as_str().unwrap_or("");
    assert!(!masked.is_empty() && !masked.contains(&expected_key));

    // 1. POST /api/v1/decisions/test -> ok=true
    let (st_test, test_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/decisions/test",
        Some(json!({})),
    )
    .await;
    assert_eq!(st_test, StatusCode::OK, "decisions test={test_val}");
    assert_eq!(test_val["ok"], true, "decisions test={test_val}");
    assert!(test_val["noul_score"].as_f64().unwrap_or(0.0) > 0.9);

    // 2. POST /mcp wf_skill -> uses gemini-decisions and loads full SKILL.md + companions
    let (st_sk, sk_val) = send_req(
        &app,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "wf_skill",
                "arguments": { "task": "Help me build a new UI utility" }
            }
        })),
    )
    .await;
    assert_eq!(st_sk, StatusCode::OK);
    let sk_out = &sk_val["result"]["structuredContent"];
    assert_eq!(sk_out["engine"], "gemini-decisions", "sk_out={sk_out}");
    assert_eq!(sk_out["matches"][0]["slug"], "omarchy-demo");
    assert!(sk_out["matches"][0]["skill_md"]
        .as_str()
        .is_some_and(|s| s.contains("Use native desktop conventions")));
    assert!(sk_out["matches"][0]["companion_files"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|v| v == "references/guide.md")));

    // 3. POST /mcp wf_record(kind="idea") without project -> auto-binds to proj.id
    let (st_rec, rec_val) = send_req(
        &app,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "wf_record",
                "arguments": {
                    "kind": "idea",
                    "title": "Add live metrics",
                    "content": "Export Prometheus latency histograms"
                }
            }
        })),
    )
    .await;
    assert_eq!(st_rec, StatusCode::OK);
    assert_eq!(
        rec_val["result"]["structuredContent"]["project_id"], proj_id,
        "idea={rec_val}"
    );

    // 4. POST /mcp wf_workflow(action="route") -> returns gemini-decisions choice + codex client
    let (st_rt, rt_val) = send_req(
        &app,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "wf_workflow",
                "arguments": {
                    "action": "route",
                    "task": "Refactor Rust MCP handlers"
                }
            }
        })),
    )
    .await;
    assert_eq!(st_rt, StatusCode::OK);
    let rt_out = &rt_val["result"]["structuredContent"];
    assert_eq!(rt_out["engine"], "gemini-decisions", "rt_out={rt_out}");
    assert_eq!(rt_out["workflow_id"], wf_id);
    assert_eq!(rt_out["recommended_client"], "codex");

    // 4b. Explicit auto_match_project=false skips Decisions, and PATCH auto_match_project=true classifies existing idea
    let (st_gen, gen_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/ideas",
        Some(json!({
            "content": "Keep this strictly general",
            "auto_match_project": false
        })),
    )
    .await;
    assert_eq!(st_gen, StatusCode::CREATED);
    assert!(
        gen_val["project_id"].is_null(),
        "auto_match_project=false should stay general: {gen_val}"
    );
    let gen_id = gen_val["id"].as_str().unwrap().to_string();

    let (st_rebind, rebind_val) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/ideas/{gen_id}"),
        Some(json!({ "auto_match_project": true })),
    )
    .await;
    assert_eq!(st_rebind, StatusCode::OK, "rebind_val={rebind_val}");
    assert_eq!(
        rebind_val["project_id"].as_str(),
        Some(proj_id.as_str()),
        "PATCH auto_match_project=true should bind via Decisions: {rebind_val}"
    );

    // 5. Clear decisions_api_key -> verifies seamless local fallback
    let (st_clr, clr_val) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(json!({ "decisions_api_key": "" })),
    )
    .await;
    assert_eq!(st_clr, StatusCode::OK);
    assert_eq!(clr_val["decisions_api_key_configured"], false);

    // Explicit PATCH auto_match_project=true without key returns clear config error
    let (st_nocfg, nocfg_val) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/ideas/{gen_id}"),
        Some(json!({ "auto_match_project": true })),
    )
    .await;
    assert_eq!(st_nocfg, StatusCode::BAD_REQUEST);
    assert_eq!(nocfg_val["error"]["code"], "decisions_not_configured");

    let (st_sk_fb, sk_fb_val) = send_req(
        &app,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "wf_skill",
                "arguments": { "task": "omarchy-demo desktop app" }
            }
        })),
    )
    .await;
    assert_eq!(st_sk_fb, StatusCode::OK);
    assert_eq!(
        sk_fb_val["result"]["structuredContent"]["engine"],
        "local_keyword"
    );
    assert_eq!(
        sk_fb_val["result"]["structuredContent"]["matches"][0]["slug"],
        "omarchy-demo"
    );

    let (st_rt_fb, rt_fb_val) = send_req(
        &app,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "wf_workflow",
                "arguments": {
                    "action": "route",
                    "task": "Refactor Rust MCP handlers"
                }
            }
        })),
    )
    .await;
    assert_eq!(st_rt_fb, StatusCode::OK);
    assert_eq!(
        rt_fb_val["result"]["structuredContent"]["engine"],
        "local_heuristic"
    );

    mock_srv.abort();
}

#[tokio::test]
async fn achievements_recent_swr_ttl_and_force_refresh_sync_github_prs() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use wp_core::dto::common::{HubEvent, ProjectStatus};
    use wp_core::dto::github::{GitHubPrSummaryDto, GitHubRepoItemDto, GitHubRepoSnapshotDto};
    use wp_core::dto::projects::{CreateProjectRequest, UpdateProjectRequest};

    let fetch_count = Arc::new(AtomicUsize::new(0));
    let return_open_pr = Arc::new(AtomicBool::new(false));

    let mock_router = axum::Router::new()
        .route(
            "/repos/mock-octo/swr-repo",
            axum::routing::get({
                let fetch_count = Arc::clone(&fetch_count);
                move || {
                    fetch_count.fetch_add(1, Ordering::SeqCst);
                    async {
                        axum::Json(json!({
                            "full_name": "mock-octo/swr-repo",
                            "name": "swr-repo",
                            "owner": { "login": "mock-octo" },
                            "html_url": "https://github.com/mock-octo/swr-repo",
                            "description": "SWR cache test repo",
                            "default_branch": "main",
                            "private": false,
                            "stargazers_count": 3,
                            "forks_count": 0,
                            "open_issues_count": 0,
                            "language": "Rust",
                            "pushed_at": "2026-12-09T01:00:00Z"
                        }))
                    }
                }
            }),
        )
        .route(
            "/repos/mock-octo/swr-repo/pulls",
            axum::routing::get({
                let return_open_pr = Arc::clone(&return_open_pr);
                move || {
                    let has_open = return_open_pr.load(Ordering::SeqCst);
                    async move {
                        if has_open {
                            axum::Json(json!([
                                {
                                    "number": 99,
                                    "title": "feat: fresh open PR",
                                    "state": "open",
                                    "draft": false,
                                    "merged_at": null,
                                    "html_url": "https://github.com/mock-octo/swr-repo/pull/99",
                                    "user": { "login": "mock-octo" },
                                    "head": { "ref": "feat/fresh" },
                                    "base": { "ref": "main" },
                                    "labels": [],
                                    "created_at": "2026-12-09T01:00:00Z",
                                    "updated_at": "2026-12-09T01:05:00Z"
                                }
                            ]))
                        } else {
                            axum::Json(json!([]))
                        }
                    }
                }
            }),
        )
        .route(
            "/repos/mock-octo/swr-repo/issues",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        )
        .route(
            "/repos/mock-octo/swr-repo/milestones",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        )
        .route(
            "/repos/mock-octo/swr-repo/actions/runs",
            axum::routing::get(|| async { axum::Json(json!({ "workflow_runs": [] })) }),
        )
        .route(
            "/repos/mock-octo/swr-repo/releases",
            axum::routing::get(|| async { axum::Json(json!([])) }),
        )
        .route(
            "/repos/mock-octo/swr-repo/branches",
            axum::routing::get(|| async { axum::Json(json!([{ "name": "main" }])) }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let _env_lock = GITHUB_ENV_LOCK.lock().await;
    let _g_api = ScopedEnvVar::set("WP_GITHUB_API_BASE", format!("http://{mock_addr}"));
    let _g_ttl = ScopedEnvVar::set("WP_GITHUB_CACHE_TTL_SECS", "300");
    let _g_cd = ScopedEnvVar::set("WP_GITHUB_MANUAL_COOLDOWN_SECS", "0");

    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    core.save_github_account("ghp_test1234567890abcd", "mock-octo")
        .unwrap();
    let proj = core
        .create_project(CreateProjectRequest {
            name: "swr-repo".to_string(),
            slug: Some("swr-repo".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();
    core.update_project(
        &proj.id,
        UpdateProjectRequest {
            github_repo: Some(Some("mock-octo/swr-repo".to_string())),
            ..Default::default()
        },
    )
    .unwrap();

    // Seed stale cached snapshot (10 minutes old) showing 1 open PR
    let stale_ts = (chrono::Utc::now() - chrono::Duration::minutes(10)).to_rfc3339();
    core.save_github_repo_snapshot(&GitHubRepoSnapshotDto {
        repo: GitHubRepoItemDto {
            full_name: "mock-octo/swr-repo".to_string(),
            name: "swr-repo".to_string(),
            owner: "mock-octo".to_string(),
            html_url: "https://github.com/mock-octo/swr-repo".to_string(),
            description: None,
            default_branch: "main".to_string(),
            private: false,
            stargazers_count: 3,
            forks_count: 0,
            open_issues_count: 0,
            language: Some("Rust".to_string()),
            pushed_at: Some(stale_ts.clone()),
        },
        branches_count: 1,
        prs: vec![GitHubPrSummaryDto {
            number: 31,
            title: "stale open PR".to_string(),
            state: "open".to_string(),
            draft: false,
            merged: false,
            merged_at: None,
            html_url: "https://github.com/mock-octo/swr-repo/pull/31".to_string(),
            user_login: Some("mock-octo".to_string()),
            head_ref: Some("develop".to_string()),
            base_ref: Some("main".to_string()),
            labels: vec![],
            created_at: stale_ts.clone(),
            updated_at: stale_ts.clone(),
        }],
        open_prs_count: 1,
        merged_prs_count: 0,
        issues: vec![],
        open_issues_count: 0,
        closed_issues_count: 0,
        milestones: vec![],
        ci_runs: vec![],
        releases: vec![],
        fetched_at: stale_ts,
    })
    .unwrap();

    let state = AppState::new(core, None, true);
    let mut rx = state.events.subscribe();
    let app = build_router(state);

    // 1. Non-blocking SWR read immediately returns stale cache (open_prs_count == 1)
    let (st1, p1) = send_req(
        &app,
        Method::GET,
        "/api/v1/achievements/recent?days=14&limit=10",
        None,
    )
    .await;
    assert_eq!(st1, StatusCode::OK);
    assert_eq!(p1["stats"]["open_prs_count"], 1);

    // Background sync refreshes cache and emits HubEvent::ProjectUpdated
    let ev = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match rx.recv().await {
                Ok(HubEvent::ProjectUpdated { project_id, .. }) if project_id == proj.id => {
                    return true;
                }
                Ok(_) => continue,
                Err(_) => return false,
            }
        }
    })
    .await
    .unwrap();
    assert!(ev);
    assert_eq!(fetch_count.load(Ordering::SeqCst), 1);

    // Next read sees updated cache (0 open PRs) and does not re-fetch while within TTL
    let (st2, p2) = send_req(
        &app,
        Method::GET,
        "/api/v1/achievements/recent?days=14&limit=10",
        None,
    )
    .await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(p2["stats"]["open_prs_count"], 0);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(fetch_count.load(Ordering::SeqCst), 1);

    // 2. Flip mock server to 1 open PR and hit ?refresh=true -> synchronously returns 1 on first call
    return_open_pr.store(true, Ordering::SeqCst);
    let (st3, p3) = send_req(
        &app,
        Method::GET,
        "/api/v1/achievements/recent?days=14&limit=10&refresh=true",
        None,
    )
    .await;
    assert_eq!(st3, StatusCode::OK);
    assert_eq!(p3["stats"]["open_prs_count"], 1);
    assert_eq!(fetch_count.load(Ordering::SeqCst), 2);

    mock_srv.abort();
}

#[tokio::test]
async fn codex_subagent_settings_rest_api_and_verify_check() {
    let tmp = TempDir::new().unwrap();
    let codex_home = tmp.path().join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::write(codex_home.join("config.toml"), "model = \"gpt-5.4\"\n").unwrap();

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        codex_home: Some(codex_home.to_string_lossy().into_owned()),
        ..ClientRootsConfig::isolated_empty()
    };
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let state = AppState::new(core, None, true);
    let app = build_router(state);

    // 1. GET default settings
    let (st, initial) = send_req(
        &app,
        Method::GET,
        "/api/v1/clients/codex/subagent-settings",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(initial["enabled"], true);
    assert_eq!(initial["max_concurrent_threads_per_session"], 6);

    // 2. PUT updated settings
    let (st2, updated) = send_req(
        &app,
        Method::PUT,
        "/api/v1/clients/codex/subagent-settings",
        Some(json!({
            "enabled": true,
            "max_concurrent_threads_per_session": 10,
            "default_subagent_model": "gpt-5.4",
            "default_subagent_reasoning_effort": "high",
            "interrupt_message": true
        })),
    )
    .await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(updated["max_concurrent_threads_per_session"], 10);
    assert_eq!(updated["default_subagent_model"], "gpt-5.4");
    assert_eq!(updated["default_subagent_reasoning_effort"], "high");

    // 3. Create Codex workflow, sync, and verify `codex_agents_config` check passes
    let (st_wf, wf_val) = send_req(
        &app,
        Method::POST,
        "/api/v1/workflows",
        Some(json!({
            "name": "Codex Native Subagents",
            "planner": { "client_id": "codex", "model_id": "gpt-5.4", "reasoning_effort": "high" },
            "subagents": [
                {
                    "name": "Reviewer",
                    "responsibility": "Read-only audit",
                    "is_readonly": true,
                    "client_id": "codex",
                    "model_id": "gpt-5.4",
                    "reasoning_effort": "xhigh"
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_wf, StatusCode::CREATED);
    let wf_id = wf_val["id"].as_str().unwrap();

    let (st_sync, _) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{wf_id}/sync"),
        Some(json!({ "client_ids": ["codex"], "dry_run": false, "register_mcp": true })),
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK);

    let (st_ver, ver_val) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{wf_id}/verify"),
        None,
    )
    .await;
    assert_eq!(st_ver, StatusCode::OK);
    let checks = ver_val["checks"].as_array().unwrap();
    let codex_chk = checks
        .iter()
        .find(|c| c["key"] == "codex_agents_config")
        .expect("codex_agents_config check must exist");
    assert_eq!(codex_chk["ok"], true);

    // 4. Disable subagents -> verify check reports ok=false
    let (st_dis, _) = send_req(
        &app,
        Method::PUT,
        "/api/v1/clients/codex/subagent-settings",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st_dis, StatusCode::OK);

    let (st_ver2, ver_val2) = send_req(
        &app,
        Method::POST,
        &format!("/api/v1/workflows/{wf_id}/verify"),
        None,
    )
    .await;
    assert_eq!(st_ver2, StatusCode::OK);
    let codex_chk2 = ver_val2["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["key"] == "codex_agents_config")
        .unwrap();
    assert_eq!(codex_chk2["ok"], false);
}
