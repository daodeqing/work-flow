use super::*;
use crate::advisor_client::{build_advisor_backends_from_inputs, parse_local_client_config};
use crate::workflow_clients::{
    build_client_launch_plan, build_safe_cli_terminal_command,
    discover_workflow_clients_from_inputs, render_launch_args_template,
    resolve_launch_context_with_core, validate_launch_project_dir, AcpAccountDiscoveryInfo,
    AcpDiscoverySnapshot, LaunchAction, WorkflowDiscoveryInputs,
};
use std::fs;
use std::path::{Path, PathBuf};
use wp_core::config::ClientRootsConfig;
use wp_core::dto::projects::CreateProjectRequest;
use wp_core::dto::workflows::{
    CreateWorkflowRequest, UpsertCustomClientRequest, UpsertCustomModelRequest,
    WorkflowPlannerConfig, WorkflowSubagentInput,
};
use wp_core::WpCore;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = crate::unique_test_temp_path(prefix);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn dynamic_discovery_merges_custom_clients_and_models_without_hardcoded_walls() {
    let temp = TempDirGuard::new("wp-m2-discovery");
    let data_dir = temp.path().join("data");
    let home_dir = temp.path().join("home");
    let t3_dir = temp.path().join("t3-exports");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&t3_dir).unwrap();

    // Synthetic home directories & binaries for antigravity, codex, claude, gemini
    let agy_cli_dir = home_dir.join(".gemini").join("antigravity-cli");
    fs::create_dir_all(&agy_cli_dir).unwrap();
    fs::write(
        agy_cli_dir.join("settings.json"),
        r#"{"customModelsConfig":{"customModels":{"CPA":{"modelName":"antigravity-live-model"}}}}"#,
    )
    .unwrap();
    let agy_bin = home_dir.join(".local").join("bin").join("agy");
    fs::create_dir_all(agy_bin.parent().unwrap()).unwrap();
    fs::write(&agy_bin, b"stub").unwrap();

    let codex_dir = home_dir.join(".codex");
    fs::create_dir_all(&codex_dir).unwrap();
    fs::write(
        codex_dir.join("config.toml"),
        "model = \"codex-user-model\"\n",
    )
    .unwrap();

    let claude_dir = home_dir.join(".claude");
    fs::create_dir_all(&claude_dir).unwrap();
    fs::write(
        claude_dir.join("settings.json"),
        r#"{"model":"claude-user-model"}"#,
    )
    .unwrap();

    let gemini_settings = home_dir.join(".gemini").join("settings.json");
    fs::write(&gemini_settings, r#"{"model":"gemini-user-model"}"#).unwrap();

    let custom_cli_bin = temp.path().join("my-runner.exe");
    fs::write(&custom_cli_bin, b"stub").unwrap();

    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    let custom_client = core
        .create_custom_client(UpsertCustomClientRequest {
            id: Some("my-runner".into()),
            name: "My Runner".into(),
            description: Some("Custom CLI runner".into()),
            cli_command: Some(custom_cli_bin.to_string_lossy().into_owned()),
            launch_args_template: Some("--dir {project_path} --prompt {prompt}".into()),
            rule_file_path: Some(
                temp.path()
                    .join("my-runner-rules.md")
                    .to_string_lossy()
                    .into_owned(),
            ),
            rule_format: Some("markdown_managed".into()),
            mcp_config_path: Some(
                temp.path()
                    .join("my-runner-mcp.json")
                    .to_string_lossy()
                    .into_owned(),
            ),
            mcp_config_format: Some("json_mcp_servers".into()),
            ..Default::default()
        })
        .unwrap();

    // Register global + scoped arbitrary models (with unusual IDs and effort)
    core.create_custom_model(UpsertCustomModelRequest {
        client_id: None,
        model_id: "global-future-model@2027".into(),
        display_name: Some("Global Future".into()),
        reasoning_effort: Some("ultra".into()),
        params_json: None,
    })
    .unwrap();
    core.create_custom_model(UpsertCustomModelRequest {
        client_id: Some("cli:codex".into()),
        model_id: "codex-custom-r1+thinking".into(),
        display_name: None,
        reasoning_effort: Some("minimal".into()),
        params_json: None,
    })
    .unwrap();
    core.create_custom_model(UpsertCustomModelRequest {
        client_id: Some(custom_client.id.clone()),
        model_id: "runner-model-x".into(),
        display_name: None,
        reasoning_effort: None,
        params_json: None,
    })
    .unwrap();

    let custom_clients = core.list_custom_clients().unwrap();
    let custom_models = core.list_custom_models(None).unwrap();

    let discovered = discover_workflow_clients_from_inputs(&WorkflowDiscoveryInputs {
        home_dir: Some(home_dir.clone()),
        data_dir: data_dir.clone(),
        t3_dir_override: Some(t3_dir.clone()),
        use_system_env: false,
        imported_records: Vec::new(),
        custom_clients: custom_clients.clone(),
        custom_models: custom_models.clone(),
        kernel_models: vec!["ecpa-live-1".into()],
        kernel_available: true,
        kernel_port: 8317,
        oauth_auth_files: Vec::new(),
        acp_snapshot: Some(AcpDiscoverySnapshot {
            available: false,
            models: Vec::new(),
            accounts: vec![AcpAccountDiscoveryInfo {
                id: "acct-1".into(),
                label: "ACP One".into(),
                email: None,
            }],
        }),
    });

    let find = |id: &str| {
        discovered
            .iter()
            .find(|c| c.client_id == id)
            .unwrap_or_else(|| panic!("missing client {id}"))
    };

    let agy = find("antigravity");
    assert!(agy.installed);
    assert!(agy.detected);
    assert!(agy.rule_sync_supported);
    assert!(agy.mcp_sync_supported);
    assert!(agy
        .discovered_models
        .contains(&"antigravity-live-model".to_string()));
    assert!(agy.discovered_models.contains(&"ecpa-live-1".to_string()));
    assert!(agy
        .discovered_models
        .contains(&"global-future-model@2027".to_string()));

    let codex = find("codex");
    assert!(codex.detected);
    assert!(codex
        .discovered_models
        .contains(&"codex-user-model".to_string()));
    assert!(codex
        .discovered_models
        .contains(&"codex-custom-r1+thinking".to_string()));
    assert!(codex
        .discovered_models
        .contains(&"global-future-model@2027".to_string()));

    let claude = find("claude");
    assert!(claude.detected);
    assert!(claude
        .discovered_models
        .contains(&"claude-user-model".to_string()));
    assert!(claude
        .discovered_models
        .contains(&"global-future-model@2027".to_string()));
    assert!(!claude
        .discovered_models
        .contains(&"claude-sonnet-4-6".to_string()));

    let gemini = find("gemini");
    assert!(gemini.detected);
    assert!(!gemini.rule_sync_supported);
    assert!(!gemini.mcp_sync_supported);
    assert!(gemini
        .discovered_models
        .contains(&"gemini-user-model".to_string()));

    let t3 = find("t3");
    assert!(t3.installed);
    assert!(t3.rule_sync_supported);
    assert!(!t3.mcp_sync_supported);
    assert!(t3
        .discovered_models
        .contains(&"global-future-model@2027".to_string()));

    let runner = find("my-runner");
    assert!(runner.installed);
    assert!(runner.rule_sync_supported);
    assert!(runner.mcp_sync_supported);
    assert!(runner
        .discovered_models
        .contains(&"runner-model-x".to_string()));
    assert!(runner
        .discovered_models
        .contains(&"global-future-model@2027".to_string()));

    // Verify empty/stopped backends do NOT inject hardcoded "gpt-5.4" / "claude-sonnet-4-6" / "default".
    let empty_home = temp.path().join("empty-home");
    fs::create_dir_all(&empty_home).unwrap();
    let backends = build_advisor_backends_from_inputs(
        8317,
        &[],
        false,
        &[("auth.json".into(), "oauth".into(), "auth.json".into())],
        Some((false, Vec::new(), vec![("acp1".into(), "ACP".into(), None)])),
        Vec::new(),
        &custom_clients,
        &[],
        Some(&empty_home),
        false,
    );
    let ecpa = backends.iter().find(|b| b.id == "ecpa_kernel").unwrap();
    assert!(ecpa.models.is_empty());
    let oauth = backends
        .iter()
        .find(|b| b.id == "ecpa_oauth:auth.json")
        .unwrap();
    assert!(oauth.models.is_empty());
    let acp = backends.iter().find(|b| b.id == "acp:acp1").unwrap();
    assert!(acp.models.is_empty());
    let claude_backend = backends.iter().find(|b| b.id == "cli:claude").unwrap();
    assert!(claude_backend.models.is_empty());
    let custom_backend = backends.iter().find(|b| b.id == "my-runner").unwrap();
    assert!(custom_backend.available);
    assert_eq!(custom_backend.source_kind, "custom_client");

    // Also verify parse_local_client_config does not inject hardcoded fallback models when omitted.
    let local_cfg = temp.path().join("local-client.json");
    fs::write(&local_cfg, r#"{"base_url":"http://127.0.0.1:19000/v1"}"#).unwrap();
    let parsed_local = parse_local_client_config(&local_cfg, None).unwrap();
    assert!(parsed_local.models.is_empty());
}

#[test]
fn validates_launch_project_dir_without_requiring_git_and_renders_templates_safely() {
    let temp = TempDirGuard::new("wp-m2-security");
    let non_git_dir = temp.path().join("plain-project");
    fs::create_dir_all(&non_git_dir).unwrap();
    let file_path = temp.path().join("not-a-dir.txt");
    fs::write(&file_path, "hello").unwrap();

    // Validation checks
    assert!(validate_launch_project_dir(None).is_err());
    assert!(validate_launch_project_dir(Some("")).is_err());
    assert!(validate_launch_project_dir(Some("   ")).is_err());
    assert!(validate_launch_project_dir(Some("relative/path")).is_err());
    assert!(
        validate_launch_project_dir(Some(&temp.path().join("missing").to_string_lossy())).is_err()
    );
    assert!(validate_launch_project_dir(Some(&file_path.to_string_lossy())).is_err());
    assert!(validate_launch_project_dir(Some("C:\\bad\npath")).is_err());
    // Plain directory without .git MUST succeed
    assert!(validate_launch_project_dir(Some(&non_git_dir.to_string_lossy())).is_ok());

    // shlex-first template tokenization & substitution security
    let adversarial_path = r#"C:\Users\O'Reilly\my "v2" repo"#;
    let adversarial_prompt = "## Title\nLine 2 with $(exit 99) & del /q * | cat `whoami` %PATH% !VAR! 'single' \"double\"";
    let adversarial_wf_name = "Workflow {prompt} Test";

    let (args, injected) = render_launch_args_template(
        r#"--dir {project_path} --prompt {prompt} --wf "{workflow_name}" --id={workflow_id}"#,
        adversarial_path,
        adversarial_prompt,
        "wf-123",
        adversarial_wf_name,
    )
    .unwrap();

    assert!(injected);
    // Exact 7 tokens — spaces, quotes, newlines, and metacharacters inside substituted values MUST NOT split tokens!
    assert_eq!(args.len(), 7);
    assert_eq!(args[0], "--dir");
    assert_eq!(args[1], adversarial_path);
    assert_eq!(args[2], "--prompt");
    assert_eq!(args[3], adversarial_prompt);
    assert_eq!(args[4], "--wf");
    // Single-pass substitution prevents {prompt} inside workflow_name from expanding into adversarial_prompt!
    assert_eq!(args[5], adversarial_wf_name);
    assert_eq!(args[6], "--id=wf-123");
}

#[test]
fn render_launch_args_template_edge_cases_and_token_count() {
    let (args, injected) = render_launch_args_template(
        r#"--dir {project_path} --prompt {prompt} --wf "{workflow_name}" --id={workflow_id}"#,
        "/path/with spaces/O'Reilly",
        "Line1\nLine2 && rm -rf / | cat",
        "wf-1",
        "WF {prompt} Name",
    )
    .unwrap();
    assert!(injected);
    assert_eq!(
        args,
        vec![
            "--dir",
            "/path/with spaces/O'Reilly",
            "--prompt",
            "Line1\nLine2 && rm -rf / | cat",
            "--wf",
            "WF {prompt} Name",
            "--id=wf-1",
        ]
    );

    let (no_prompt_args, no_prompt_injected) = render_launch_args_template(
        "--cwd {project_path} --workflow {workflow_id}",
        "/tmp/p",
        "ignored",
        "wf-2",
        "Demo",
    )
    .unwrap();
    assert!(!no_prompt_injected);
    assert_eq!(
        no_prompt_args,
        vec!["--cwd", "/tmp/p", "--workflow", "wf-2"]
    );

    assert!(render_launch_args_template("--bad \"unclosed quote", "/tmp/p", "", "", "").is_err());
    assert!(render_launch_args_template("--bad\nline", "/tmp/p", "", "", "").is_err());
}

#[test]
fn resolves_workflow_launch_prompt_and_builds_per_client_launch_plans() {
    let temp = TempDirGuard::new("wp-m2-launch");
    let data_dir = temp.path().join("data");
    let project_dir = temp.path().join("demo-project");
    let home_dir = temp.path().join("home");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(home_dir.join(".local").join("bin")).unwrap();

    // Fake CLI binaries inside isolated home
    for bin_name in ["codex.exe", "claude.exe", "gemini.exe", "agy.exe"] {
        let bin_path = home_dir.join(".local").join("bin").join(bin_name);
        fs::write(&bin_path, b"stub").unwrap();
    }
    let custom_bin = temp.path().join("custom-cli.exe");
    fs::write(&custom_bin, b"stub").unwrap();

    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    let project = core
        .create_project(CreateProjectRequest {
            name: "Demo Project".into(),
            slug: Some("demo-proj".into()),
            description: None,
            status: None,
            next_action: Some("Implement M2".into()),
            local_path: Some(project_dir.to_string_lossy().into_owned()),
            quick_commands: Vec::new(),
        })
        .unwrap();

    let wf = core
        .create_workflow(CreateWorkflowRequest {
            name: "M2 Test Workflow".into(),
            description: "Workflow description".into(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".into(),
                model_id: "my-custom-model@latest".into(),
                reasoning_effort: "ultra".into(),
                custom_params: String::new(),
                responsibility: "Plan tasks".into(),
            },
            subagents: vec![WorkflowSubagentInput {
                id: None,
                sort_order: Some(1),
                name: "Reviewer".into(),
                responsibility: "Readonly check".into(),
                is_readonly: true,
                client_id: "claude".into(),
                model_id: "claude-next".into(),
                reasoning_effort: "high".into(),
                custom_params: String::new(),
            }],
            execution_rules: "Rule 1: Always run cargo test.".into(),
            bound_project_ids: vec![project.id.clone()],
        })
        .unwrap();

    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("my-cli".into()),
        name: "My CLI".into(),
        description: None,
        cli_command: Some(custom_bin.to_string_lossy().into_owned()),
        launch_args_template: Some("--workspace {project_path} --task {prompt}".into()),
        rule_file_path: Some(temp.path().join("my-cli.md").to_string_lossy().into_owned()),
        rule_format: Some("dedicated_file".into()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();

    // 1. Resolve with (project_id, workflow_id) only — resolves working_dir and generates prompt_text
    let ctx_codex = resolve_launch_context_with_core(
        &core,
        "codex",
        Some(&project.id),
        None,
        Some(&wf.id),
        None,
    )
    .unwrap();
    assert!(ctx_codex.prompt_text.contains("M2 Test Workflow"));
    assert!(ctx_codex
        .prompt_text
        .contains("Rule 1: Always run cargo test."));
    assert!(ctx_codex.prompt_text.contains("demo-proj"));
    assert_eq!(ctx_codex.workflow_name, "M2 Test Workflow");

    // 2. Caller prompt_text override is preserved
    let ctx_override = resolve_launch_context_with_core(
        &core,
        "claude",
        Some(&project.id),
        None,
        Some(&wf.id),
        Some("Custom prompt text"),
    )
    .unwrap();
    assert_eq!(ctx_override.prompt_text, "Custom prompt text");

    // 3. Unregistered project_path + workflow_id resolves workflow_name without failing
    let unregistered_dir = temp.path().join("unregistered-folder");
    fs::create_dir_all(&unregistered_dir).unwrap();
    let ctx_unreg = resolve_launch_context_with_core(
        &core,
        "gemini",
        None,
        Some(&unregistered_dir.to_string_lossy()),
        Some(&wf.id),
        Some("Ad-hoc prompt"),
    )
    .unwrap();
    assert_eq!(ctx_unreg.workflow_name, "M2 Test Workflow");
    assert_eq!(ctx_unreg.prompt_text, "Ad-hoc prompt");

    // 4. Per-client plans
    let codex_plan =
        build_client_launch_plan(&ctx_codex, None, Some(&home_dir), &[], false).unwrap();
    match codex_plan.action {
        LaunchAction::CliTerminal { args, .. } => {
            assert_eq!(args[0], "-C");
            assert_eq!(args[1], ctx_codex.working_dir_display);
            assert!(args[2].contains("M2 Test Workflow"));
        }
        other => panic!("Expected CliTerminal for codex, got {other:?}"),
    }

    let claude_plan =
        build_client_launch_plan(&ctx_override, None, Some(&home_dir), &[], false).unwrap();
    match claude_plan.action {
        LaunchAction::CliTerminal { args, .. } => {
            assert_eq!(args, vec!["Custom prompt text"]);
        }
        other => panic!("Expected CliTerminal for claude, got {other:?}"),
    }

    let gemini_plan =
        build_client_launch_plan(&ctx_unreg, None, Some(&home_dir), &[], false).unwrap();
    match gemini_plan.action {
        LaunchAction::CliTerminal { args, .. } => {
            assert_eq!(args, vec!["-i", "Ad-hoc prompt"]);
        }
        other => panic!("Expected CliTerminal for gemini, got {other:?}"),
    }

    let ctx_agy = resolve_launch_context_with_core(
        &core,
        "antigravity",
        Some(&project.id),
        None,
        Some(&wf.id),
        None,
    )
    .unwrap();
    let agy_plan = build_client_launch_plan(&ctx_agy, None, Some(&home_dir), &[], false).unwrap();
    assert!(matches!(agy_plan.action, LaunchAction::GuiFolder { .. }));

    let ctx_t3 =
        resolve_launch_context_with_core(&core, "t3", Some(&project.id), None, Some(&wf.id), None)
            .unwrap();
    let t3_plan = build_client_launch_plan(&ctx_t3, None, Some(&home_dir), &[], false).unwrap();
    match t3_plan.action {
        LaunchAction::Fallback { method, note } => {
            assert_eq!(method, "prompt_only_fallback");
            assert!(note.contains("T3"));
        }
        other => panic!("Expected prompt_only_fallback for t3, got {other:?}"),
    }

    let ctx_custom = resolve_launch_context_with_core(
        &core,
        "my-cli",
        Some(&project.id),
        None,
        Some(&wf.id),
        Some("Run review"),
    )
    .unwrap();
    let custom_plan =
        build_client_launch_plan(&ctx_custom, None, Some(&home_dir), &[], false).unwrap();
    match custom_plan.action {
        LaunchAction::CliTerminal { args, .. } => {
            assert_eq!(
                args,
                vec![
                    "--workspace",
                    ctx_custom.working_dir_display.as_str(),
                    "--task",
                    "Run review"
                ]
            );
        }
        other => panic!("Expected CliTerminal for custom client, got {other:?}"),
    }

    // 5. Safe CLI terminal command NEVER uses cmd /C string interpolation
    let cmd = build_safe_cli_terminal_command(
        &custom_bin,
        "My CLI",
        &project_dir,
        &["--prompt".into(), "a & b | c".into()],
        "powershell",
    )
    .unwrap();
    let prog_name = Path::new(cmd.get_program())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    assert_ne!(prog_name, "cmd.exe");
    assert_ne!(prog_name, "cmd");
    #[cfg(windows)]
    {
        assert_eq!(prog_name, "powershell.exe");
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"-EncodedCommand".to_string()));
    }

    // 6. Oversized prompt exceeding Windows/Unix command-line budget degrades cleanly to paste/fallback note
    let mut ctx_huge = ctx_codex.clone();
    ctx_huge.prompt_text = "x".repeat(30_000);
    let huge_codex_plan =
        build_client_launch_plan(&ctx_huge, None, Some(&home_dir), &[], false).unwrap();
    match huge_codex_plan.action {
        LaunchAction::CliTerminal { args, note, .. } => {
            assert_eq!(
                args,
                vec!["-C".to_string(), ctx_huge.working_dir_display.clone()]
            );
            assert!(note.is_some());
        }
        other => panic!(
            "Expected CliTerminal without inline prompt for huge codex prompt, got {other:?}"
        ),
    }

    let mut ctx_huge_custom = ctx_custom.clone();
    ctx_huge_custom.prompt_text = "x".repeat(30_000);
    let huge_custom_plan =
        build_client_launch_plan(&ctx_huge_custom, None, Some(&home_dir), &[], false).unwrap();
    match huge_custom_plan.action {
        LaunchAction::Fallback { method, .. } => assert_eq!(method, "prompt_only_fallback"),
        other => panic!("Expected prompt_only_fallback for huge custom prompt, got {other:?}"),
    }
}

#[test]
fn main_rs_registers_workflow_commands_in_both_remote_and_local_handlers() {
    let main_src = include_str!("../main.rs");
    let remote_start = main_src
        .find("let remote_handler = target_commands![")
        .expect("remote_handler marker missing");
    let local_start = main_src
        .find("let local_handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![")
        .expect("local_handler marker missing");
    let invoke_start = main_src
        .find("let app = app.invoke_handler(")
        .expect("invoke_handler marker missing");

    let remote_block = &main_src[remote_start..local_start];
    let local_block = &main_src[local_start..invoke_start];

    for cmd in [
        "advisor_client::workflow_discover_clients",
        "advisor_client::workflow_launch_client",
    ] {
        assert!(
            remote_block.contains(cmd),
            "{cmd} missing from remote_handler"
        );
        assert!(
            local_block.contains(cmd),
            "{cmd} missing from local_handler"
        );
    }
}

#[tokio::test]
async fn external_hub_http_fallback_resolves_registry_settings_and_launch_prompt() {
    let temp = TempDirGuard::new("wp-m2-http-fallback");
    let hub_data_dir = temp.path().join("external-hub-data");
    let desktop_other_dir = temp.path().join("desktop-different-data");
    let proj_dir = temp.path().join("proj-repo");
    let t3_dir = temp.path().join("custom-t3-dir");
    fs::create_dir_all(&hub_data_dir).unwrap();
    fs::create_dir_all(&desktop_other_dir).unwrap();
    fs::create_dir_all(&proj_dir).unwrap();
    fs::create_dir_all(&t3_dir).unwrap();

    // Seed external hub's DB (with a custom client, model, project, workflow, and t3_export_dir)
    let core = WpCore::open_with_roots(&hub_data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    core.update_settings(wp_core::dto::relay::UpdateSettingsRequest {
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        ..Default::default()
    })
    .unwrap();
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("ext-cli".into()),
        name: "External Hub CLI".into(),
        description: None,
        cli_command: Some("ext-cli".into()),
        launch_args_template: Some("{project_path}".into()),
        rule_file_path: Some(temp.path().join("ext.md").to_string_lossy().into_owned()),
        rule_format: Some("dedicated_file".into()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();
    core.create_custom_model(UpsertCustomModelRequest {
        client_id: Some("ext-cli".into()),
        model_id: "ext-model-2027".into(),
        display_name: None,
        reasoning_effort: None,
        params_json: None,
    })
    .unwrap();
    let project = core
        .create_project(CreateProjectRequest {
            name: "External Project".into(),
            slug: Some("ext-proj".into()),
            description: None,
            status: None,
            next_action: None,
            local_path: Some(proj_dir.to_string_lossy().into_owned()),
            quick_commands: Vec::new(),
        })
        .unwrap();
    let wf = core
        .create_workflow(CreateWorkflowRequest {
            name: "External Hub Workflow".into(),
            description: "From external hub".into(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".into(),
                model_id: "ext-model-2027".into(),
                reasoning_effort: "high".into(),
                custom_params: String::new(),
                responsibility: "Plan".into(),
            },
            subagents: Vec::new(),
            execution_rules: "Verify via external hub.".into(),
            bound_project_ids: vec![project.id.clone()],
        })
        .unwrap();
    drop(core);

    let hub_cfg = wp_hub::cli::HubConfig {
        data_dir: hub_data_dir.clone(),
        host: "127.0.0.1".to_string(),
        port_override: Some(0),
        explicit_static_dir: None,
        relay_overrides: wp_core::config::RelayRuntimeOverrides::default(),
        open_browser: false,
        no_gui_open: true,
    };
    let running_hub = wp_hub::start_hub_server(hub_cfg).await.unwrap();
    let hub_url = running_hub.url.clone();

    // 1. Direct HTTP registry & settings fetch
    let (clients, models, fetched_t3) = crate::workflow_clients::fetch_registry_via_http(&hub_url)
        .await
        .unwrap();
    assert!(clients.iter().any(|c| c.id == "ext-cli"));
    assert!(models.iter().any(|m| m.model_id == "ext-model-2027"));
    assert_eq!(
        fetched_t3.as_deref(),
        Some(t3_dir.to_string_lossy().as_ref())
    );

    // 2. fetch_registry_and_settings when WpHubState.running == None (external hub with different data_dir)
    let core_state = crate::WpCoreState::new(desktop_other_dir.clone());
    let hub_state = crate::WpHubState {
        url: hub_url.clone(),
        data_dir: desktop_other_dir,
        running: tokio::sync::Mutex::new(None),
    };
    let (c2, m2, t3_2, _) =
        crate::workflow_clients::fetch_registry_and_settings(&core_state, &hub_state).await;
    assert!(c2.iter().any(|c| c.id == "ext-cli"));
    assert!(m2.iter().any(|m| m.model_id == "ext-model-2027"));
    assert!(t3_2.is_some());

    // 3. HTTP launch context resolution
    let ctx = crate::workflow_clients::resolve_launch_context_via_http(
        &hub_url,
        "codex",
        Some(&project.id),
        None,
        Some(&wf.id),
        None,
    )
    .await;
    let _ = running_hub.shutdown().await;
    let ctx = ctx.unwrap();
    assert_eq!(ctx.workflow_name, "External Hub Workflow");
    assert!(ctx.prompt_text.contains("Verify via external hub."));
    assert!(ctx.custom_clients.iter().any(|c| c.id == "ext-cli"));
}

#[test]
fn windows_powershell_single_quoted_literal_escapes_all_five_quote_delimiters() {
    let input = "a'b\u{2018}c\u{2019}d\u{201A}e\u{201B}f";
    let quoted = crate::agents::windows_powershell_single_quoted_literal(input);
    assert_eq!(
        quoted,
        "'a''b\u{2018}\u{2018}c\u{2019}\u{2019}d\u{201A}\u{201A}e\u{201B}\u{201B}f'"
    );
}

#[cfg(windows)]
#[test]
fn windows_powershell_encoded_command_neutralizes_unicode_smart_quote_breakout() {
    use base64::Engine;
    use std::process::Command;

    let temp = TempDirGuard::new("wp-m2-ps-smart-quotes");
    let marker = temp.path().join("pwned-marker.txt");
    let print_script = temp.path().join("print_args.ps1");
    fs::write(
        &print_script,
        "foreach ($a in $args) { [Console]::WriteLine([Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($a))) }\r\n",
    )
    .unwrap();

    let marker_str = marker.to_string_lossy().into_owned();
    let payloads = vec![
        format!(
            "Review\u{2018} ; Set-Content -LiteralPath '{marker_str}' -Value 'U2018'; \u{2018}done"
        ),
        format!(
            "Review\u{2019} ; Set-Content -LiteralPath '{marker_str}' -Value 'U2019'; \u{2019}done"
        ),
        format!(
            "Review\u{201A} ; Set-Content -LiteralPath '{marker_str}' -Value 'U201A'; \u{201A}done"
        ),
        format!(
            "Review\u{201B} ; Set-Content -LiteralPath '{marker_str}' -Value 'U201B'; \u{201B}done"
        ),
        "don\u{2019}t break odd \u{2018} or \u{201A} or \u{201B} quotes".to_string(),
        "测试中文‘单引号’和“双引号” don’t; & $(whoami) 'quoted' \"dbl\" \\".to_string(),
    ];

    let ps_exe = crate::agents::windows_powershell_executable();
    let mut forwarded = vec![
        "-NoLogo".to_string(),
        "-NoProfile".to_string(),
        "-NonInteractive".to_string(),
        "-ExecutionPolicy".to_string(),
        "Bypass".to_string(),
        "-File".to_string(),
        print_script.to_string_lossy().into_owned(),
    ];
    forwarded.extend(payloads.clone());

    let script = crate::agents::windows_powershell_cli_script(&ps_exe, temp.path(), &forwarded);
    let encoded = crate::agents::windows_encoded_script(&script);
    let mut cmd = Command::new(&ps_exe);
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-EncodedCommand",
        &encoded,
    ]);
    crate::configure_background_command(&mut cmd);
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "PowerShell exited {}: stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !marker.exists(),
        "PowerShell smart-quote breakout created marker file!"
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let decoded: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|line| {
            let raw = base64::engine::general_purpose::STANDARD
                .decode(line)
                .unwrap();
            String::from_utf8(raw).unwrap()
        })
        .collect();
    assert_eq!(decoded, payloads);
}

#[cfg(windows)]
#[test]
fn windows_command_line_budget_prevents_createprocess_overflow() {
    use std::ffi::OsStr;

    let temp = TempDirGuard::new("wp-m2-win-budget");
    let project_dir = temp.path().join("project-dir");
    let home_dir = temp.path().join("home");
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(home_dir.join(".local").join("bin")).unwrap();

    for bin_name in ["codex.exe", "claude.exe", "gemini.exe"] {
        fs::write(home_dir.join(".local").join("bin").join(bin_name), b"stub").unwrap();
    }
    let custom_bin = temp.path().join("custom-cli.exe");
    fs::write(&custom_bin, b"stub").unwrap();

    let custom_single = wp_core::dto::workflows::CustomClientEntry {
        id: "custom-single".into(),
        name: "Custom Single".into(),
        description: String::new(),
        cli_command: custom_bin.to_string_lossy().into_owned(),
        launch_args_template: "--prompt {prompt}".into(),
        rule_file_path: String::new(),
        rule_format: "dedicated_file".into(),
        mcp_config_path: None,
        mcp_config_format: None,
        skills_dir: String::new(),
        sessions_dir: String::new(),
        override_builtin_id: None,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let custom_dup = wp_core::dto::workflows::CustomClientEntry {
        id: "custom-dup".into(),
        name: "Custom Dup".into(),
        description: String::new(),
        cli_command: custom_bin.to_string_lossy().into_owned(),
        launch_args_template: "--a {prompt} --b {prompt}".into(),
        rule_file_path: String::new(),
        rule_format: "dedicated_file".into(),
        mcp_config_path: None,
        mcp_config_format: None,
        skills_dir: String::new(),
        sessions_dir: String::new(),
        override_builtin_id: None,
        created_at: String::new(),
        updated_at: String::new(),
    };

    let make_ctx =
        |client_id: &str, prompt: String| crate::workflow_clients::ResolvedLaunchContext {
            client_id: client_id.to_string(),
            working_dir: project_dir.clone(),
            working_dir_display: project_dir.to_string_lossy().into_owned(),
            workflow_id: "wf-1".to_string(),
            workflow_name: "WF".to_string(),
            prompt_text: prompt,
            custom_clients: vec![custom_single.clone(), custom_dup.clone()],
        };

    let assert_cmd_under_limit = |exe: &Path, args: &[String], term: &str| {
        let cmd = build_safe_cli_terminal_command(exe, "test", &project_dir, args, term).unwrap();
        let cmd_args: Vec<&OsStr> = cmd.get_args().collect();
        let len =
            crate::workflow_clients::windows_command_line_utf16_len(cmd.get_program(), &cmd_args);
        assert!(
            len < crate::workflow_clients::WINDOWS_MAX_CMDLINE_UTF16_LEN,
            "Windows cmdline UTF-16 length {len} >= {}",
            crate::workflow_clients::WINDOWS_MAX_CMDLINE_UTF16_LEN
        );
    };

    // 1. 11,950 ASCII chars: built-in CLIs omit inline prompt & stay < 32,000; custom {prompt} degrades cleanly.
    let ascii_11950 = "A".repeat(11_950);
    for (client_id, expected_args) in [
        (
            "codex",
            vec!["-C".to_string(), project_dir.to_string_lossy().into_owned()],
        ),
        ("claude", Vec::new()),
        ("gemini", Vec::new()),
    ] {
        let plan = build_client_launch_plan(
            &make_ctx(client_id, ascii_11950.clone()),
            None,
            Some(&home_dir),
            &[],
            false,
        )
        .unwrap();
        match plan.action {
            LaunchAction::CliTerminal {
                executable,
                args,
                note,
                ..
            } => {
                assert_eq!(
                    args, expected_args,
                    "{client_id} should omit oversized prompt"
                );
                assert!(note.is_some());
                assert_cmd_under_limit(&executable, &args, "powershell");
            }
            other => panic!("Expected CliTerminal for {client_id}, got {other:?}"),
        }
    }

    let custom_ascii_plan = build_client_launch_plan(
        &make_ctx("custom-single", ascii_11950),
        None,
        Some(&home_dir),
        &[],
        false,
    )
    .unwrap();
    assert!(matches!(
        custom_ascii_plan.action,
        LaunchAction::Fallback {
            method: "prompt_only_fallback",
            ..
        }
    ));

    // 2. 8,000 single-quote chars (' -> '' + Base64 expansion exceeds 32,000) degrades cleanly.
    let quotes_8000 = "'".repeat(8_000);
    let codex_quotes_plan = build_client_launch_plan(
        &make_ctx("codex", quotes_8000.clone()),
        None,
        Some(&home_dir),
        &[],
        false,
    )
    .unwrap();
    match codex_quotes_plan.action {
        LaunchAction::CliTerminal {
            executable,
            args,
            note,
            ..
        } => {
            assert_eq!(args.len(), 2);
            assert!(note.is_some());
            assert_cmd_under_limit(&executable, &args, "powershell");
        }
        other => panic!("Expected CliTerminal for codex quotes, got {other:?}"),
    }

    let custom_quotes_plan = build_client_launch_plan(
        &make_ctx("custom-single", quotes_8000),
        None,
        Some(&home_dir),
        &[],
        false,
    )
    .unwrap();
    assert!(matches!(
        custom_quotes_plan.action,
        LaunchAction::Fallback {
            method: "prompt_only_fallback",
            ..
        }
    ));

    // 3. Duplicate {prompt} (7,000 x 2) expands past 32,000 UTF-16 chars and degrades cleanly.
    let dup_7000 = "B".repeat(7_000);
    let dup_plan = build_client_launch_plan(
        &make_ctx("custom-dup", dup_7000),
        None,
        Some(&home_dir),
        &[],
        false,
    )
    .unwrap();
    assert!(matches!(
        dup_plan.action,
        LaunchAction::Fallback {
            method: "prompt_only_fallback",
            ..
        }
    ));

    // 4. Short prompt still passes inline and stays strictly < 32,000 UTF-16 chars.
    let short_plan = build_client_launch_plan(
        &make_ctx("custom-single", "Short prompt".to_string()),
        None,
        Some(&home_dir),
        &[],
        false,
    )
    .unwrap();
    match short_plan.action {
        LaunchAction::CliTerminal {
            executable, args, ..
        } => {
            assert_eq!(args, vec!["--prompt", "Short prompt"]);
            assert_cmd_under_limit(&executable, &args, "powershell");
        }
        other => panic!("Expected CliTerminal for short prompt, got {other:?}"),
    }
}

#[test]
fn custom_client_id_collisions_and_imported_cli_custom_are_preserved_and_deduplicated() {
    let temp = TempDirGuard::new("wp-m2-client-collisions");
    let data_dir = temp.path().join("data");
    let project_dir = temp.path().join("proj");
    let home_dir = temp.path().join("home");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(home_dir.join(".local").join("bin")).unwrap();

    let builtin_claude = home_dir.join(".local").join("bin").join("claude.exe");
    let custom_claude_code = temp.path().join("custom-claude-code.exe");
    let imported_custom_exe = temp.path().join("imported-custom.exe");
    let custom_gemini_exe = temp.path().join("custom-gemini.exe");
    for f in [
        &builtin_claude,
        &custom_claude_code,
        &imported_custom_exe,
        &custom_gemini_exe,
    ] {
        fs::write(f, b"stub").unwrap();
    }

    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    // Custom client with ID "claude-code" is valid in wp-core, whereas "gemini" is reserved.
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("claude-code".into()),
        name: "My Custom Claude-Code".into(),
        description: None,
        cli_command: Some(custom_claude_code.to_string_lossy().into_owned()),
        launch_args_template: Some("--custom-flag {project_path}".into()),
        rule_file_path: None,
        rule_format: None,
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();
    let gemini_reserved_err = core.create_custom_client(UpsertCustomClientRequest {
        id: Some("gemini".into()),
        name: "Duplicate Gemini".into(),
        description: None,
        cli_command: Some(custom_gemini_exe.to_string_lossy().into_owned()),
        launch_args_template: None,
        rule_file_path: None,
        rule_format: None,
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    });
    assert!(
        gemini_reserved_err.is_err(),
        "wp-core must reject reserved built-in client id 'gemini'"
    );
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("rule-only-custom".into()),
        name: "Rule Only".into(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(temp.path().join("rule.md").to_string_lossy().into_owned()),
        rule_format: Some("dedicated_file".into()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();

    // Model scoped to "cli:custom:claude-code" must match "claude-code" symmetrically.
    assert!(crate::workflow_clients::custom_model_matches_client(
        Some("cli:custom:claude-code"),
        "claude-code"
    ));
    assert!(crate::workflow_clients::custom_model_matches_client(
        Some("claude-code"),
        "cli:custom:claude-code"
    ));

    let mut custom_clients = core.list_custom_clients().unwrap();
    // Inject an in-memory colliding "gemini" custom entry to preserve desktop-layer deduplication coverage.
    custom_clients.push(wp_core::dto::workflows::CustomClientEntry {
        id: "gemini".into(),
        name: "Duplicate Gemini".into(),
        description: String::new(),
        cli_command: custom_gemini_exe.to_string_lossy().into_owned(),
        launch_args_template: String::new(),
        rule_file_path: String::new(),
        rule_format: "markdown_managed".into(),
        mcp_config_path: None,
        mcp_config_format: None,
        skills_dir: String::new(),
        sessions_dir: String::new(),
        override_builtin_id: None,
        created_at: String::new(),
        updated_at: String::new(),
    });
    let imported_records = vec![crate::advisor_client::ImportedClientRecord {
        id: "cli-custom-99".into(),
        label: "Imported Custom CLI".into(),
        file_path: imported_custom_exe.to_string_lossy().into_owned(),
        format: "cli".into(),
        detected_protocol: "cli-custom".into(),
        created_at: String::new(),
        record_kind: Some("cli_path".into()),
        cli_kind: Some("custom".into()),
    }];

    // 1. discover_workflow_clients_from_inputs deduplicates "gemini" (no duplicate client_id).
    let discovered = discover_workflow_clients_from_inputs(&WorkflowDiscoveryInputs {
        home_dir: Some(home_dir.clone()),
        data_dir: data_dir.clone(),
        t3_dir_override: None,
        use_system_env: false,
        imported_records: imported_records.clone(),
        custom_clients: custom_clients.clone(),
        custom_models: Vec::new(),
        kernel_models: Vec::new(),
        kernel_available: false,
        kernel_port: 8317,
        oauth_auth_files: Vec::new(),
        acp_snapshot: None,
    });
    let gemini_count = discovered
        .iter()
        .filter(|c| c.client_id.eq_ignore_ascii_case("gemini"))
        .count();
    assert_eq!(gemini_count, 1, "gemini must not be duplicated");
    assert!(discovered.iter().any(|c| c.client_id == "claude-code"));
    assert!(discovered
        .iter()
        .any(|c| c.client_id == "cli:custom:cli-custom-99"));

    // 2. Launching "claude-code" resolves to custom client "claude-code", NOT shadowed by built-in "claude".
    let ctx_cc = resolve_launch_context_with_core(
        &core,
        "claude-code",
        None,
        Some(&project_dir.to_string_lossy()),
        None,
        Some("hi"),
    )
    .unwrap();
    assert_eq!(ctx_cc.client_id, "claude-code");
    let plan_cc =
        build_client_launch_plan(&ctx_cc, None, Some(&home_dir), &imported_records, false).unwrap();
    match plan_cc.action {
        LaunchAction::CliTerminal {
            executable, args, ..
        } => {
            assert_eq!(
                executable.file_name().and_then(|s| s.to_str()),
                Some("custom-claude-code.exe")
            );
            assert_eq!(args[0], "--custom-flag");
        }
        other => panic!("Expected custom claude-code CliTerminal, got {other:?}"),
    }

    // 3. Launching imported "cli:custom:cli-custom-99" resolves cleanly instead of "Unknown client 'custom:...'".
    let ctx_imp = resolve_launch_context_with_core(
        &core,
        "cli:custom:cli-custom-99",
        None,
        Some(&project_dir.to_string_lossy()),
        None,
        Some("run task"),
    )
    .unwrap();
    assert_eq!(ctx_imp.client_id, "cli:custom:cli-custom-99");
    let plan_imp =
        build_client_launch_plan(&ctx_imp, None, Some(&home_dir), &imported_records, false)
            .unwrap();
    match plan_imp.action {
        LaunchAction::CliTerminal {
            executable, args, ..
        } => {
            assert_eq!(
                executable.file_name().and_then(|s| s.to_str()),
                Some("imported-custom.exe")
            );
            assert_eq!(args, vec!["run task"]);
        }
        other => panic!("Expected imported cli:custom CliTerminal, got {other:?}"),
    }

    // 4. advisor_list_backends marks rule-only custom_client as available=false and resolve_custom_client_target_from_entries handles custom clients.
    let backends = build_advisor_backends_from_inputs(
        8317,
        &[],
        false,
        &[],
        None,
        Vec::new(),
        &custom_clients,
        &[],
        Some(&home_dir),
        false,
    );
    let rule_only_b = backends
        .iter()
        .find(|b| b.id == "rule-only-custom")
        .unwrap();
    assert!(!rule_only_b.available);
    let cc_b = backends.iter().find(|b| b.id == "claude-code").unwrap();
    assert!(cc_b.available);

    let resolved_cc = crate::advisor_client::resolve_custom_client_target_from_entries(
        "claude-code",
        &custom_clients,
        Some(&home_dir),
        false,
    )
    .expect("custom client should match")
    .expect("executable exists");
    assert!(matches!(
        resolved_cc,
        crate::advisor_client::ResolvedTarget::AgentCli { ref cli_kind, .. } if cli_kind == "custom"
    ));

    let resolved_rule_only = crate::advisor_client::resolve_custom_client_target_from_entries(
        "rule-only-custom",
        &custom_clients,
        Some(&home_dir),
        false,
    )
    .expect("custom client should match");
    assert!(resolved_rule_only.is_err());
}

#[tokio::test]
async fn nonexistent_workflow_id_is_rejected_and_external_hub_4xx_is_not_masked() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    assert_eq!(
        crate::workflow_clients::encode_url_path_segment("wf/a?b#c%20"),
        "wf%2Fa%3Fb%23c%2520"
    );

    let temp = TempDirGuard::new("wp-m2-wf-notfound");
    let data_dir = temp.path().join("data");
    let project_dir = temp.path().join("unregistered-dir");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&project_dir).unwrap();

    let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
    // 1. Direct WpCore resolution MUST fail when workflow_id does not exist even if project_id is None.
    let err = resolve_launch_context_with_core(
        &core,
        "codex",
        None,
        Some(&project_dir.to_string_lossy()),
        Some("does-not-exist-wf"),
        None,
    )
    .unwrap_err();
    assert!(!err.is_empty());
    drop(core);

    // 2. Mock reachable external hub returning 200 for /api/v1/registry/clients and 404 for workflows.
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_task = tokio::spawn(async move {
        for _ in 0..8 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (status, body) = if first_line.contains("/api/v1/registry/clients") {
                    ("200 OK", "[]")
                } else if first_line.contains("/api/v1/registry/models") {
                    ("500 Internal Server Error", r#"{"error":"boom"}"#)
                } else {
                    ("404 Not Found", r#"{"error":"workflow not found"}"#)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let hub_url = format!("http://{addr}");
    let core_state = crate::WpCoreState::new(data_dir.clone());
    let hub_state = crate::WpHubState {
        url: hub_url.clone(),
        data_dir: data_dir.clone(),
        running: tokio::sync::Mutex::new(None),
    };

    // Reachable external hub returning 404 MUST return HttpStatus(404) and NOT fall back to WpCoreState!
    let http_err = crate::workflow_clients::resolve_launch_context_via_http_detailed(
        &hub_url,
        "codex",
        None,
        Some(&project_dir.to_string_lossy()),
        Some("builtin-master-fullstack-review"),
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        http_err,
        crate::workflow_clients::HubHttpError::HttpStatus { status: 404, .. }
    ));

    let state_err = crate::workflow_clients::resolve_launch_context_for_states(
        &core_state,
        &hub_state,
        "codex",
        None,
        Some(&project_dir.to_string_lossy()),
        Some("builtin-master-fullstack-review"),
        None,
    )
    .await
    .unwrap_err();
    assert!(
        state_err.contains("404"),
        "Expected HTTP 404 from external hub, got: {state_err}"
    );

    // Reachable external hub returning HTTP 500 on /registry/models MUST NOT mask with local WpCoreState!
    let reg_err = crate::workflow_clients::try_fetch_registry_and_settings(&core_state, &hub_state)
        .await
        .unwrap_err();
    assert!(reg_err.contains("500"), "Expected HTTP 500, got: {reg_err}");

    server_task.abort();

    // 3. Unreachable external hub (transport error) DOES fall back to local WpCoreState cleanly.
    let closed_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let closed_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);
    let dead_hub_state = crate::WpHubState {
        url: format!("http://127.0.0.1:{closed_port}"),
        data_dir,
        running: tokio::sync::Mutex::new(None),
    };
    let fallback_ctx = crate::workflow_clients::resolve_launch_context_for_states(
        &core_state,
        &dead_hub_state,
        "codex",
        None,
        Some(&project_dir.to_string_lossy()),
        Some("builtin-master-fullstack-review"),
        None,
    )
    .await
    .unwrap();
    assert_eq!(fallback_ctx.workflow_id, "builtin-master-fullstack-review");
}

#[test]
fn relative_cli_command_resolves_to_absolute_and_empty_args_batch_builds_safely() {
    let resolved =
        crate::workflow_clients::resolve_custom_cli_executable("Cargo.toml", None, false)
            .expect("relative Cargo.toml in crate dir should resolve");
    assert!(
        resolved.is_absolute(),
        "resolved path must be absolute, got {}",
        resolved.display()
    );

    #[cfg(windows)]
    {
        let temp = TempDirGuard::new("wp-m2-batch-empty");
        let proj_dir = temp.path().join("proj");
        fs::create_dir_all(&proj_dir).unwrap();
        let batch = temp.path().join("custom-tool.cmd");
        fs::write(&batch, "@echo off\r\necho custom-tool\r\n").unwrap();

        let empty_cmd =
            build_safe_cli_terminal_command(&batch, "Custom Batch", &proj_dir, &[], "powershell");
        assert!(
            empty_cmd.is_ok(),
            "empty-args .cmd wrapper should succeed: {:?}",
            empty_cmd.err()
        );

        let non_empty_cmd = build_safe_cli_terminal_command(
            &batch,
            "Custom Batch",
            &proj_dir,
            &["--flag".into()],
            "powershell",
        );
        assert!(
            non_empty_cmd.is_err(),
            "non-empty args on non-Node .cmd wrapper must still be rejected"
        );
    }
}
