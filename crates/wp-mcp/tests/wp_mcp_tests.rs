use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::Instant;

use serde_json::{json, Value};
use tempfile::TempDir;
use wp_core::config::ClientRootsConfig;
use wp_core::dto::projects::CreateProjectRequest;
use wp_core::WpCore;

fn wp_mcp_bin() -> &'static str {
    env!("CARGO_BIN_EXE_wp-mcp")
}

fn spawn_wp_mcp_and_communicate(
    data_dir: &std::path::Path,
    hub_url: &str,
    input_lines: &[Value],
    extra_env: &[(&str, &str)],
) -> (Vec<Value>, String, std::time::Duration) {
    let start = Instant::now();
    let mut cmd = Command::new(wp_mcp_bin());
    cmd.arg("--data-dir")
        .arg(data_dir)
        .arg("--hub-url")
        .arg(hub_url)
        .env("WP_ISOLATED_CLIENTS", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for &(k, v) in extra_env {
        cmd.env(k, v);
    }

    let mut child = cmd.spawn().expect("spawn wp-mcp");
    {
        let mut stdin = child.stdin.take().expect("stdin pipe");
        for item in input_lines {
            let s = serde_json::to_string(item).unwrap();
            writeln!(stdin, "{s}").unwrap();
        }
        stdin.flush().unwrap();
    }

    let output = child.wait_with_output().expect("wait wp-mcp");
    let elapsed = start.elapsed();
    assert!(
        output.status.success(),
        "wp-mcp exited with {:?}: stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout_str = String::from_utf8(output.stdout).expect("stdout must be valid UTF-8");
    let stderr_str = String::from_utf8_lossy(&output.stderr).into_owned();

    let mut parsed_lines = Vec::new();
    for line in stdout_str.lines() {
        assert!(
            !line.trim().is_empty(),
            "stdout must not contain blank lines"
        );
        let val: Value = serde_json::from_str(line).unwrap_or_else(|err| {
            panic!("stdout line is not valid JSON-RPC: {err}; line={line:?}");
        });
        assert_eq!(val["jsonrpc"], "2.0", "line missing jsonrpc 2.0: {val}");
        parsed_lines.push(val);
    }

    (parsed_lines, stderr_str, elapsed)
}

#[test]
fn wp_mcp_stdio_protocol_and_offline_wal_fallback_subsecond() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let proj_dir = tmp.path().join("repo");
    std::fs::create_dir_all(&proj_dir).unwrap();

    // Seed project + MEMORY.md
    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Offline MCP Proj".to_string(),
        slug: Some("offline-mcp".to_string()),
        description: None,
        status: None,
        next_action: Some("initial step".to_string()),
        local_path: Some(proj_dir.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();
    std::fs::write(
        data_dir
            .join("projects")
            .join("offline-mcp")
            .join("MEMORY.md"),
        "# Memory\n- UniqueOfflineToken8842 remembered here.\n",
    )
    .unwrap();
    drop(core);

    // Reserve an ephemeral closed port so connection fails immediately
    let closed_port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let closed_hub_url = format!("http://127.0.0.1:{closed_port}");

    let requests = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "clientInfo": { "name": "test-client", "version": "1.0" }
            }
        }),
        // Notifications MUST produce zero output lines
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "initialized"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "ping"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/list"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "capture_idea",
                "arguments": {
                    "title": "Offline Captured Idea",
                    "body": "Captured while hub offline",
                    "tags": ["offline"]
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "handoff_update",
                "arguments": {
                    "project_slug_or_path": "offline-mcp",
                    "summary_lines": [
                        "Implemented offline fallback line 1",
                        "Verified managed block sync line 2",
                        "Updated next action line 3"
                    ],
                    "next_action": "resume from codex",
                    "client_source": "antigravity"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "get_project_context",
                "arguments": {
                    "project_slug_or_path": "offline-mcp"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "search_memory",
                "arguments": {
                    "query": "UniqueOfflineToken8842",
                    "scope": "memory"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "nonexistent/method"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "unknown_tool",
                "arguments": {}
            }
        }),
    ];

    let (resps, stderr, elapsed) =
        spawn_wp_mcp_and_communicate(&data_dir, &closed_hub_url, &requests, &[]);

    // 9 requests with id -> strictly 9 responses (notifications produced 0 lines)
    assert_eq!(resps.len(), 9, "expected 9 responses, got {resps:?}");
    assert!(
        elapsed.as_secs_f64() < 2.5,
        "offline fallback should be fast (<1s per connect attempt); took {elapsed:?}"
    );
    assert!(
        stderr.contains("falling back to direct SQLite WAL"),
        "expected fallback diagnostic on stderr, got: {stderr}"
    );

    // id 1: initialize
    assert_eq!(resps[0]["id"], 1);
    assert_eq!(resps[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(resps[0]["result"]["serverInfo"]["name"], "work-platform");

    // id 2: ping
    assert_eq!(resps[1]["id"], 2);
    assert_eq!(resps[1]["result"], json!({}));

    // id 3: tools/list
    assert_eq!(resps[2]["id"], 3);
    let tools = resps[2]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        vec![
            "capture_idea",
            "get_project_context",
            "handoff_update",
            "search_memory",
            "get_workflow_brief",
            "workflow_list",
            "workflow_get",
            "workflow_get_for_project",
            "workflow_discover_clients",
            "workflow_verify",
            "workflow_dispatch_subagent",
            "project_record_verification"
        ]
    );

    // id 4: capture_idea
    assert_eq!(resps[3]["id"], 4);
    assert_eq!(resps[3]["result"]["isError"], false);
    assert!(resps[3]["result"]["structuredContent"]["idea_id"]
        .as_str()
        .is_some());

    // id 5: handoff_update
    assert_eq!(resps[4]["id"], 5);
    assert_eq!(resps[4]["result"]["isError"], false);
    let synced = resps[4]["result"]["structuredContent"]["synced_targets"]
        .as_array()
        .unwrap();
    assert_eq!(synced.len(), 3);
    assert!(proj_dir.join("AGENTS.md").is_file());
    assert!(proj_dir.join("GEMINI.md").is_file());

    // id 6: get_project_context
    assert_eq!(resps[5]["id"], 6);
    assert_eq!(resps[5]["result"]["isError"], false);
    assert_eq!(
        resps[5]["result"]["structuredContent"]["pending_next_action"],
        "resume from codex"
    );

    // id 7: search_memory
    assert_eq!(resps[6]["id"], 7);
    assert_eq!(resps[6]["result"]["isError"], false);
    let hits = resps[6]["result"]["structuredContent"]["hits"]
        .as_array()
        .unwrap();
    assert!(!hits.is_empty());

    // id 8: method not found
    assert_eq!(resps[7]["id"], 8);
    assert_eq!(resps[7]["error"]["code"], -32601);

    // id 9: unknown tool
    assert_eq!(resps[8]["id"], 9);
    assert_eq!(resps[8]["error"]["code"], -32602);
}

#[test]
fn wp_mcp_mock_http_chunked_and_4xx_no_fallback_and_ignores_proxy_env() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");

    // Seed a project locally in SQLite so we prove 404 from hub does NOT fall back to SQLite!
    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Local Only Exists".to_string(),
        slug: Some("local-only".to_string()),
        description: None,
        status: None,
        next_action: None,
        local_path: None,
        quick_commands: vec![],
    })
    .unwrap();
    drop(core);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hub_url = format!("http://{addr}");

    let server_handle = std::thread::spawn(move || {
        // Handle 2 sequential requests:
        // 1) /api/v1/internal/mcp/capture_idea -> 200 chunked
        // 2) /api/v1/internal/mcp/get_project_context -> 404 JSON error
        for idx in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut req_line = String::new();
            reader.read_line(&mut req_line).unwrap();

            let mut content_len = 0usize;
            loop {
                let mut hline = String::new();
                reader.read_line(&mut hline).unwrap();
                if hline == "\r\n" || hline.is_empty() {
                    break;
                }
                if let Some((k, v)) = hline.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            let mut body_buf = vec![0u8; content_len];
            reader.read_exact(&mut body_buf).unwrap();

            if idx == 0 {
                assert!(req_line.contains("/api/v1/internal/mcp/capture_idea"));
                let json_body = r#"{"idea_id":"mock-idea-1","created_at":"2026-11-25T00:00:00Z"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{json_body}\r\n0\r\n\r\n",
                    json_body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
            } else {
                assert!(req_line.contains("/api/v1/internal/mcp/get_project_context"));
                let err_body = r#"{"error":{"kind":"not_found","message":"hub rejected request: project missing"}}"#;
                let resp = format!(
                    "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err_body}",
                    err_body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
            stream.flush().unwrap();
        }
    });

    let requests = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "capture_idea",
                "arguments": { "title": "Chunked Test" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "get_project_context",
                "arguments": { "project_slug_or_path": "local-only" }
            }
        }),
    ];

    // Also set bogus HTTP_PROXY / HTTPS_PROXY to verify wp-mcp ignores them completely
    let (resps, _stderr, _) = spawn_wp_mcp_and_communicate(
        &data_dir,
        &hub_url,
        &requests,
        &[
            ("HTTP_PROXY", "http://127.0.0.1:9"),
            ("HTTPS_PROXY", "http://127.0.0.1:9"),
        ],
    );
    server_handle.join().unwrap();

    assert_eq!(resps.len(), 3);
    // Negotiated 2024-11-05 omits structuredContent and returns content[0].text
    assert_eq!(resps[0]["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(resps[1]["result"]["isError"], false);
    assert!(resps[1]["result"].get("structuredContent").is_none());
    let text_payload: Value =
        serde_json::from_str(resps[1]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text_payload["idea_id"], "mock-idea-1");

    // 404 from hub MUST propagate as isError: true WITHOUT falling back to local SQLite
    assert_eq!(resps[2]["result"]["isError"], true);
    assert_eq!(
        resps[2]["result"]["content"][0]["text"],
        "hub rejected request: project missing"
    );
}

#[test]
fn wp_mcp_get_workflow_brief_tool_offline_sqlite() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Brief Proj".to_string(),
        slug: Some("brief-proj".to_string()),
        description: Some("Testing get_workflow_brief".to_string()),
        status: None,
        next_action: Some("Review integration test".to_string()),
        local_path: Some(tmp.path().to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();
    core.upsert_experience_card(wp_core::dto::intelligence::UpsertExperienceCardRequest {
        category: "workflow".to_string(),
        title: "Keep changes crisp".to_string(),
        summary: "Run workspace test suite before merge.".to_string(),
        evidence: vec![],
        suggested_rule_text: None,
        source: Some("manual".to_string()),
        pinned: Some(true),
    })
    .unwrap();
    drop(core);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_hub_url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);

    let requests = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_workflow_brief",
                "arguments": {
                    "project_slug_or_path": "brief-proj",
                    "include_experiences": true,
                    "include_skill_hints": true
                }
            }
        }),
    ];

    let (resps, _stderr, _) =
        spawn_wp_mcp_and_communicate(&data_dir, &closed_hub_url, &requests, &[]);
    assert_eq!(resps.len(), 2);
    assert_eq!(resps[1]["result"]["isError"], false);
    assert_eq!(
        resps[1]["result"]["structuredContent"]["project_slug"],
        "brief-proj"
    );
    let exps = resps[1]["result"]["structuredContent"]["pinned_experiences"]
        .as_array()
        .unwrap();
    assert!(!exps.is_empty());
}

#[test]
fn wp_mcp_get_workflow_brief_bounds_default_args_and_readonly_wal() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    core.create_project(CreateProjectRequest {
        name: "中文边界项目".to_string(),
        slug: Some("zh-bounds".to_string()),
        description: Some("Bounds verification".to_string()),
        status: None,
        next_action: Some("检查超长中文下一步动作".repeat(40)),
        local_path: Some(tmp.path().to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();
    assert!(core.list_experience_cards(true).unwrap().is_empty());
    drop(core);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_hub_url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);

    let requests = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
        // Omitted arguments object MUST default cleanly
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_workflow_brief"
            }
        }),
        // Targeted Chinese project with huge next_action MUST respect strict char bounds
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "get_workflow_brief",
                "arguments": {
                    "project_slug_or_path": "zh-bounds",
                    "include_experiences": false,
                    "include_skill_hints": false
                }
            }
        }),
    ];

    let (resps, _stderr, _) =
        spawn_wp_mcp_and_communicate(&data_dir, &closed_hub_url, &requests, &[]);
    assert_eq!(resps.len(), 3);
    assert_eq!(resps[1]["result"]["isError"], false);
    assert!(resps[1]["result"]["structuredContent"]["wip_summary"]
        .as_str()
        .is_some());

    assert_eq!(resps[2]["result"]["isError"], false);
    let sc = &resps[2]["result"]["structuredContent"];
    assert_eq!(sc["project_slug"], "zh-bounds");
    assert_eq!(sc["pinned_experiences"].as_array().unwrap().len(), 0);
    assert_eq!(sc["skill_hints"].as_array().unwrap().len(), 0);
    let steps = sc["next_steps"].as_array().unwrap();
    assert!(!steps.is_empty() && steps.len() <= 4);
    for s in steps {
        assert!(s.as_str().unwrap().chars().count() <= 200);
    }

    // Verify strictly read-only WAL behavior (still zero experience cards inserted)
    let core_after =
        WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    assert!(core_after.list_experience_cards(true).unwrap().is_empty());
}

#[test]
fn wp_mcp_workflow_3_tools_and_custom_handoff_offline_wal() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let proj_dir = tmp.path().join("my-repo");
    let sub_dir = proj_dir.join("packages").join("app");
    std::fs::create_dir_all(&sub_dir).unwrap();

    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    let p1 = core
        .create_project(CreateProjectRequest {
            name: "MCP Workflow Proj".to_string(),
            slug: Some("mcp-wf".to_string()),
            description: None,
            status: None,
            next_action: Some("Check workflow".to_string()),
            local_path: Some(proj_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();
    let custom_wf = core
        .create_workflow(wp_core::dto::workflows::CreateWorkflowRequest {
            name: "Offline MCP Custom WF".to_string(),
            description: "Offline workflow test".to_string(),
            planner: wp_core::dto::workflows::WorkflowPlannerConfig {
                client_id: "claude".to_string(),
                model_id: "claude-custom".to_string(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
                responsibility: "Plan".to_string(),
            },
            subagents: vec![wp_core::dto::workflows::WorkflowSubagentInput {
                id: None,
                sort_order: Some(1),
                name: "只读审核".to_string(),
                responsibility: "Readonly check".to_string(),
                is_readonly: true,
                client_id: "codex".to_string(),
                model_id: "gpt-custom".to_string(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
            }],
            execution_rules: "1. Read only review.".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();
    drop(core);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_hub_url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);

    // Phase 1: unbound project -> workflows: [] + default_workflow fallback; workflow_list; workflow_get; custom handoff
    let requests_phase1 = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "workflow_list",
                "arguments": {}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "workflow_get",
                "arguments": { "workflow_id": custom_wf.id }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "workflow_get",
                "arguments": { "workflow_id": "missing-wf-id" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "workflow_get_for_project",
                "arguments": { "project_id": p1.id }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "handoff_update",
                "arguments": {
                    "project_slug_or_path": "mcp-wf",
                    "summary_lines": [
                        "Custom client handoff 1",
                        "Custom client handoff 2",
                        "Custom client handoff 3"
                    ],
                    "next_action": "continue in opencode",
                    "client_source": "my-custom-cli"
                }
            }
        }),
    ];

    let (resps1, _stderr, _) =
        spawn_wp_mcp_and_communicate(&data_dir, &closed_hub_url, &requests_phase1, &[]);
    assert_eq!(resps1.len(), 7);

    // tools/list has no enum restriction on handoff_update.client_source and exposes new workflow tools
    let tools = resps1[1]["result"]["tools"].as_array().unwrap();
    let tool_names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(tool_names.contains(&"workflow_discover_clients"));
    assert!(tool_names.contains(&"workflow_verify"));
    assert!(tool_names.contains(&"workflow_dispatch_subagent"));
    let hu_schema = tools
        .iter()
        .find(|t| t["name"] == "handoff_update")
        .unwrap();
    assert!(hu_schema["inputSchema"]["properties"]["client_source"]
        .get("enum")
        .is_none());

    assert_eq!(resps1[2]["result"]["isError"], false);
    assert_eq!(resps1[2]["result"]["structuredContent"]["total"], 1);
    assert_eq!(resps1[3]["result"]["isError"], false);
    assert_eq!(
        resps1[3]["result"]["structuredContent"]["workflow"]["name"],
        "Offline MCP Custom WF"
    );
    assert_eq!(resps1[4]["result"]["isError"], true);
    assert_eq!(resps1[5]["result"]["isError"], false);
    assert_eq!(resps1[5]["result"]["structuredContent"]["total"], 0);
    assert_eq!(
        resps1[5]["result"]["structuredContent"]["default_workflow"]["id"],
        custom_wf.id
    );
    assert_eq!(resps1[6]["result"]["isError"], false);
    assert!(resps1[6]["result"]["structuredContent"]["capsule"]
        .as_str()
        .unwrap()
        .contains("my-custom-cli"));

    // Phase 2: bind custom_wf to p1 and query via project_path subdirectory
    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    core.add_workflow_project(&custom_wf.id, &p1.id).unwrap();
    drop(core);

    let requests_phase2 = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "workflow_get_for_project",
                "arguments": { "project_path": sub_dir.to_string_lossy() }
            }
        }),
    ];
    let (resps2, _, _) =
        spawn_wp_mcp_and_communicate(&data_dir, &closed_hub_url, &requests_phase2, &[]);
    assert_eq!(resps2.len(), 2);
    assert_eq!(resps2[1]["result"]["isError"], false);
    assert_eq!(resps2[1]["result"]["structuredContent"]["total"], 1);
    assert_eq!(
        resps2[1]["result"]["structuredContent"]["workflows"][0]["id"],
        custom_wf.id
    );
    assert!(resps2[1]["result"]["structuredContent"]
        .get("default_workflow")
        .is_none());
}
