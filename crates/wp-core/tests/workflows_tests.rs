use std::path::PathBuf;

use tempfile::TempDir;
use wp_core::config::ClientRootsConfig;
use wp_core::dto::common::{ClientSource, ProjectStatus};
use wp_core::dto::mcp::{
    HandoffUpdateInput, WorkflowGetForProjectInput, WorkflowGetInput, WorkflowListInput,
};
use wp_core::dto::projects::CreateProjectRequest;
use wp_core::dto::sync::{SyncApplyRequest, SyncRollbackRequest};
use wp_core::dto::workflows::{
    CloneWorkflowRequest, CreateWorkflowRequest, GenerateWorkflowLaunchPromptRequest,
    SetWorkflowProjectsRequest, SyncWorkflowRequest, UpdateWorkflowRequest,
    UpsertCustomClientRequest, UpsertCustomModelRequest, WorkflowConfig, WorkflowPlannerConfig,
    WorkflowSubagentInput,
};
use wp_core::sync::managed_block::ANTIGRAVITY_MAX_RULE_BYTES;
use wp_core::workflows::{builtin_reference_workflow_seed, compute_workflow_command_slug};
use wp_core::{ErrorKind, WpCore};

fn isolated_roots(
    base: &std::path::Path,
) -> (
    ClientRootsConfig,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
) {
    let clients = base.join("clients");
    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let claude_home = clients.join(".claude");
    let claude_json = clients.join(".claude.json");
    let cindy_home = clients.join("Cindy").join("codex-home");
    let cindy_global_home = clients.join("CindyGlobal").join("codex-home");
    let t3_dir = clients.join("t3_export");

    std::fs::create_dir_all(gemini_root.join("config")).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::create_dir_all(&claude_home).unwrap();
    std::fs::create_dir_all(&cindy_home).unwrap();
    std::fs::create_dir_all(&cindy_global_home).unwrap();
    std::fs::create_dir_all(&t3_dir).unwrap();

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        agents_skills_dir: Some(
            clients
                .join(".agents")
                .join("skills")
                .to_string_lossy()
                .into(),
        ),
        gemini_root: Some(gemini_root.to_string_lossy().into()),
        antigravity_root: Some(gemini_root.join("antigravity").to_string_lossy().into()),
        codex_home: Some(codex_home.to_string_lossy().into()),
        cindy_home: Some(cindy_home.to_string_lossy().into()),
        cindy_global_home: Some(cindy_global_home.to_string_lossy().into()),
        claude_home: Some(claude_home.to_string_lossy().into()),
        claude_json_path: Some(claude_json.to_string_lossy().into()),
        hermes_skills_dir: None,
        t3_export_dir: Some(t3_dir.to_string_lossy().into()),
    };

    (
        roots,
        gemini_root,
        codex_home,
        claude_home,
        claude_json,
        cindy_global_home,
        t3_dir,
        clients,
    )
}

fn create_sample_workflow(core: &WpCore) -> WorkflowConfig {
    let seed = builtin_reference_workflow_seed();
    core.create_workflow(CreateWorkflowRequest {
        name: "默认参考模板".to_string(),
        description: seed.description,
        planner: seed.planner,
        subagents: seed
            .subagents
            .into_iter()
            .enumerate()
            .map(|(i, s)| WorkflowSubagentInput {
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

#[test]
fn workflow_seed_crud_clone_reset_and_delete_protection() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    // 1. Fresh DB starts empty (no pre-seeded builtin row); canonical seed helper remains available for templates
    let list = core.list_workflows(None).unwrap();
    assert!(
        list.is_empty(),
        "expected empty workflows on fresh DB, got {}",
        list.len()
    );
    let canonical = builtin_reference_workflow_seed();
    assert_eq!(canonical.subagents.len(), 5);
    assert!(!canonical.subagents[0].is_readonly);
    assert!(canonical.subagents[1..].iter().all(|s| s.is_readonly));
    for rule_fragment in [
        "先提交任务计划、验收标准和规范到主分支",
        "写代码在隔离的工作副本和临时分支中进行，不互相干扰",
        "交付时必须附上实际运行测试的命令和结果",
        "同一任务返工继续用原对话，新任务开新对话隔离上下文",
        "前端与后端改动分别由全新的只读检查子代理独立审核",
        "每完成 4–5 个任务做一次全局只读清理检查",
        "全部通过后由主控重跑全量测试与界面/关键流程实测",
    ] {
        assert!(
            canonical.execution_rules.contains(rule_fragment),
            "canonical seed missing clause: {rule_fragment}"
        );
    }

    // 2. Bind a project and test single-client inheritance normalization across create & update
    let proj = core
        .create_project(CreateProjectRequest {
            name: "Seed Bind Proj".to_string(),
            slug: Some("seed-bind".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();

    let created = core
        .create_workflow(CreateWorkflowRequest {
            name: "多模型并发开发流".to_string(),
            description: "测试自定义工作流".to_string(),
            planner: WorkflowPlannerConfig {
                client_id: "claude".to_string(),
                model_id: "claude-next-99".to_string(),
                reasoning_effort: "max".to_string(),
                custom_params: "--thinking-budget 8000".to_string(),
                responsibility: "整体拆解与验收".to_string(),
            },
            subagents: vec![
                WorkflowSubagentInput {
                    id: None,
                    sort_order: Some(1),
                    name: "后端实施".to_string(),
                    responsibility: "写 Rust 接口".to_string(),
                    is_readonly: false,
                    client_id: "codex".to_string(),
                    model_id: "gpt-next-codex".to_string(),
                    reasoning_effort: "high".to_string(),
                    custom_params: String::new(),
                },
                WorkflowSubagentInput {
                    id: None,
                    sort_order: Some(2),
                    name: "只读安全复核".to_string(),
                    responsibility: "只读检查".to_string(),
                    is_readonly: true,
                    client_id: "antigravity".to_string(),
                    model_id: "gemini-next-ultra".to_string(),
                    reasoning_effort: "high".to_string(),
                    custom_params: String::new(),
                },
            ],
            execution_rules: "1. 严禁自审；\n2. 附测试输出。".to_string(),
            bound_project_ids: vec![proj.slug.clone()],
        })
        .unwrap();
    assert!(!created.is_builtin);
    assert_eq!(created.bound_project_ids, vec![proj.id.clone()]);
    assert_eq!(created.subagents.len(), 2);
    assert!(
        created.subagents.iter().all(|s| s.client_id == "claude"),
        "all subagents must inherit planner.client_id"
    );

    // Updating planner client with subagents: None propagates client_id to existing subagents
    let switched = core
        .update_workflow(
            &created.id,
            UpdateWorkflowRequest {
                planner: Some(WorkflowPlannerConfig {
                    client_id: "codex".to_string(),
                    ..created.planner.clone()
                }),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(switched.subagents.iter().all(|s| s.client_id == "codex"));

    let cloned = core
        .clone_workflow(&created.id, CloneWorkflowRequest { name: None })
        .unwrap();
    assert!(!cloned.is_builtin);
    assert_ne!(cloned.id, created.id);
    assert_eq!(cloned.name, "多模型并发开发流 (副本)");
    assert!(cloned.bound_project_ids.is_empty());
    assert_eq!(cloned.subagents.len(), 2);
    assert_ne!(cloned.subagents[0].id, created.subagents[0].id);

    // Non-builtin cannot be reset
    let reset_err = core.reset_builtin_workflow(&created.id).unwrap_err();
    assert_eq!(reset_err.kind(), ErrorKind::Validation);

    core.delete_workflow(&cloned.id).unwrap();
    let get_deleted = core.get_workflow(&cloned.id).unwrap_err();
    assert_eq!(get_deleted.kind(), ErrorKind::NotFound);
}

#[test]
fn workflow_mn_project_bindings_and_mcp_queries() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    let repo1 = tmp.path().join("repo-alpha");
    let repo1_sub = repo1.join("src").join("nested");
    std::fs::create_dir_all(&repo1_sub).unwrap();
    let repo2 = tmp.path().join("repo-beta");
    std::fs::create_dir_all(&repo2).unwrap();

    let p1 = core
        .create_project(CreateProjectRequest {
            name: "Alpha".to_string(),
            slug: Some("alpha".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(repo1.to_string_lossy().into()),
            quick_commands: vec![],
        })
        .unwrap();
    let p2 = core
        .create_project(CreateProjectRequest {
            name: "Beta".to_string(),
            slug: Some("beta".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(repo2.to_string_lossy().into()),
            quick_commands: vec![],
        })
        .unwrap();

    let wf1 = core
        .create_workflow(CreateWorkflowRequest {
            name: "WF One".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: "Rule 1".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();
    let wf2 = core
        .create_workflow(CreateWorkflowRequest {
            name: "WF Two".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "claude".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: "Rule 2".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();

    // Unbound project returns empty workflows + default_workflow fallback in MCP
    let unbound_mcp = core
        .mcp_workflow_get_for_project(WorkflowGetForProjectInput {
            project_id: Some(p1.id.clone()),
            project_path: None,
            project_slug_or_path: None,
        })
        .unwrap();
    assert!(unbound_mcp.workflows.is_empty());
    assert_eq!(unbound_mcp.total, 0);
    // list_workflows orders by updated_at DESC, so most recently created wf2 is the fallback default
    assert_eq!(
        unbound_mcp.default_workflow.as_ref().map(|w| w.id.as_str()),
        Some(wf2.id.as_str())
    );

    // Bind p1 to both wf1 and wf2, p2 to wf1
    core.set_workflow_projects(
        &wf1.id,
        SetWorkflowProjectsRequest {
            project_ids: vec![p1.id.clone(), p2.slug.clone(), p1.id.clone()],
        },
    )
    .unwrap();
    core.add_workflow_project(&wf2.id, &p1.id).unwrap();

    let p1_workflows = core.list_workflows_for_project(&p1.id).unwrap();
    assert_eq!(p1_workflows.len(), 2);

    // Resolve via subdirectory path in MCP tool
    let sub_mcp = core
        .mcp_workflow_get_for_project(WorkflowGetForProjectInput {
            project_id: None,
            project_path: Some(repo1_sub.to_string_lossy().into()),
            project_slug_or_path: None,
        })
        .unwrap();
    assert_eq!(sub_mcp.project.id, p1.id);
    assert_eq!(sub_mcp.total, 2);
    assert!(sub_mcp.default_workflow.is_none());

    // MCP list filtered & workflow_get
    let filtered = core
        .mcp_workflow_list(WorkflowListInput {
            project_id: Some(p2.id.clone()),
        })
        .unwrap();
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.workflows[0].id, wf1.id);

    let got = core
        .mcp_workflow_get(WorkflowGetInput {
            workflow_id: wf2.id.clone(),
        })
        .unwrap();
    assert_eq!(got.workflow.name, "WF Two");

    // Unbind p1 from wf1 -> p1 retains wf2
    let after_unbind = core.remove_workflow_project(&wf1.id, &p1.id).unwrap();
    assert_eq!(after_unbind.bound_project_ids, vec![p2.id.clone()]);
    assert_eq!(core.list_workflows_for_project(&p1.id).unwrap().len(), 1);

    // Deleting p2 cascades bindings
    core.delete_project(&p2.id).unwrap();
    let wf1_after_del = core.get_workflow(&wf1.id).unwrap();
    assert!(wf1_after_del.bound_project_ids.is_empty());
}

#[test]
fn custom_models_and_clients_registry_no_hardcoded_walls() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _, _, clients_dir) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    // Arbitrary future models accepted
    let m1 = core
        .create_custom_model(UpsertCustomModelRequest {
            client_id: Some("opencode".to_string()),
            model_id: "vendor/future-omni-2029".to_string(),
            display_name: Some("Future Omni 2029".to_string()),
            reasoning_effort: Some("extreme".to_string()),
            params_json: Some("{\"temperature\":0.2,\"max_tokens\":65536}".to_string()),
        })
        .unwrap();
    let m2 = core
        .create_custom_model(UpsertCustomModelRequest {
            client_id: None,
            model_id: "local-gguf/qwen-next".to_string(),
            display_name: None,
            reasoning_effort: None,
            params_json: None,
        })
        .unwrap();
    assert_eq!(m2.display_name, "local-gguf/qwen-next");
    assert_eq!(m2.params_json, "{}");

    assert_eq!(core.list_custom_models(None).unwrap().len(), 2);
    assert_eq!(core.list_custom_models(Some("opencode")).unwrap().len(), 2); // global + opencode
    assert_eq!(core.list_custom_models(Some("codex")).unwrap().len(), 1); // global only

    let updated_m1 = core
        .update_custom_model(
            &m1.id,
            UpsertCustomModelRequest {
                client_id: Some("opencode".to_string()),
                model_id: "vendor/future-omni-2030".to_string(),
                display_name: Some("Future Omni 2030".to_string()),
                reasoning_effort: Some("high".to_string()),
                params_json: Some("{\"top_p\":0.9}".to_string()),
            },
        )
        .unwrap();
    assert_eq!(updated_m1.model_id, "vendor/future-omni-2030");

    // Invalid JSON rejected
    let bad_json = core
        .create_custom_model(UpsertCustomModelRequest {
            client_id: None,
            model_id: "bad-json-model".to_string(),
            display_name: None,
            reasoning_effort: None,
            params_json: Some("{not-json".to_string()),
        })
        .unwrap_err();
    assert_eq!(bad_json.kind(), ErrorKind::Validation);

    core.delete_custom_model(&m2.id).unwrap();
    assert_eq!(core.list_custom_models(None).unwrap().len(), 1);

    // Custom clients CRUD & guards: all 8 reserved built-in IDs + case-insensitive "GEMINI"
    for reserved_id in [
        "antigravity",
        "codex",
        "claude",
        "gemini",
        "GEMINI",
        "t3",
        "cindy",
        "cindy_global",
        "manual",
    ] {
        let reserved_err = core
            .create_custom_client(UpsertCustomClientRequest {
                id: Some(reserved_id.to_string()),
                name: format!("Fake {reserved_id}"),
                description: None,
                cli_command: None,
                launch_args_template: None,
                rule_file_path: None,
                rule_format: None,
                mcp_config_path: None,
                mcp_config_format: None,
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(
            reserved_err.kind(),
            ErrorKind::Validation,
            "reserved id '{reserved_id}' must be rejected"
        );
    }

    // Explicit blank id ("   ") must be rejected rather than silently auto-slugified
    let blank_id_err = core
        .create_custom_client(UpsertCustomClientRequest {
            id: Some("   ".to_string()),
            name: "Blank Slug Client".to_string(),
            description: None,
            cli_command: None,
            launch_args_template: None,
            rule_file_path: None,
            rule_format: None,
            mcp_config_path: None,
            mcp_config_format: None,
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(blank_id_err.kind(), ErrorKind::PathSafety);

    // "Gemini" with id: None must auto-slugify to "custom-gemini"
    let auto_gemini = core
        .create_custom_client(UpsertCustomClientRequest {
            id: None,
            name: "Gemini".to_string(),
            description: None,
            cli_command: Some("gemini".to_string()),
            launch_args_template: None,
            rule_file_path: None,
            rule_format: None,
            mcp_config_path: None,
            mcp_config_format: None,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(auto_gemini.id, "custom-gemini");
    core.delete_custom_client(&auto_gemini.id).unwrap();

    let sample_wf = create_sample_workflow(&core);

    // sync_workflow(..., ["gemini"]) must return NotFound (no built-in sync target, not a custom client)
    let gemini_sync_err = core
        .sync_workflow(
            &sample_wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["gemini".to_string()],
                dry_run: true,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(gemini_sync_err.kind(), ErrorKind::NotFound);

    let xdt_err = core
        .create_custom_client(UpsertCustomClientRequest {
            id: Some("bad-xdt".to_string()),
            name: "Bad XDT".to_string(),
            description: None,
            cli_command: None,
            launch_args_template: None,
            rule_file_path: Some(
                clients_dir
                    .join("AGENTS.md.xdt-managed")
                    .to_string_lossy()
                    .into(),
            ),
            rule_format: Some("markdown_managed".to_string()),
            mcp_config_path: None,
            mcp_config_format: None,
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(xdt_err.kind(), ErrorKind::PathSafety);

    let custom = core
        .create_custom_client(UpsertCustomClientRequest {
            id: Some("opencode".to_string()),
            name: "OpenCode CLI".to_string(),
            description: Some("Open-source terminal coding agent".to_string()),
            cli_command: Some("opencode".to_string()),
            launch_args_template: Some("--prompt {prompt}".to_string()),
            rule_file_path: Some(
                clients_dir
                    .join("opencode")
                    .join("RULES.md")
                    .to_string_lossy()
                    .into(),
            ),
            rule_format: Some("markdown_managed".to_string()),
            mcp_config_path: Some(
                clients_dir
                    .join("opencode")
                    .join("mcp.json")
                    .to_string_lossy()
                    .into(),
            ),
            mcp_config_format: Some("json_mcp_servers".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(custom.id, "opencode");
    assert_eq!(core.list_custom_clients().unwrap().len(), 1);
    core.delete_custom_client(&custom.id).unwrap();
    assert!(core.list_custom_clients().unwrap().is_empty());
}

#[test]
fn workflow_sync_preserves_user_configs_enforces_antigravity_cap_and_rolls_back() {
    let tmp = TempDir::new().unwrap();
    let (
        roots,
        gemini_root,
        codex_home,
        claude_home,
        claude_json,
        cindy_global_home,
        t3_dir,
        clients_dir,
    ) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    // Create bound project
    let repo_dir = tmp.path().join("bound-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let proj = core
        .create_project(CreateProjectRequest {
            name: "Sync Target Proj".to_string(),
            slug: Some("sync-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Implement feature".to_string()),
            local_path: Some(repo_dir.to_string_lossy().into()),
            quick_commands: vec![],
        })
        .unwrap();
    let sample_wf = create_sample_workflow(&core);
    core.add_workflow_project(&sample_wf.id, &proj.id).unwrap();

    // Pre-populate user configs, existing MCP entries, TOML comments, and Cindy .xdt-managed
    let gemini_md = gemini_root.join("GEMINI.md");
    std::fs::write(
        &gemini_md,
        "# My Personal Gemini Rules\nKeep TypeScript strict.\n",
    )
    .unwrap();
    let codex_agents = codex_home.join("AGENTS.md");
    std::fs::write(
        &codex_agents,
        "# User Codex Notes\nAlways explain tradeoffs.\n",
    )
    .unwrap();
    let codex_toml = codex_home.join("config.toml");
    let orig_codex_toml =
        "# Keep this comment\nmodel = \"gpt-5\"\n\n[mcp_servers.other-tool]\ncommand = \"other\"\nargs = [\"--ok\"]\n";
    std::fs::write(&codex_toml, orig_codex_toml).unwrap();
    std::fs::write(
        &claude_json,
        "{\n  \"mcpServers\": {\n    \"existing\": { \"command\": \"npx\", \"args\": [\"-y\", \"demo\"] }\n  },\n  \"theme\": \"dark\"\n}\n",
    )
    .unwrap();
    let claude_settings = claude_home.join("settings.json");
    std::fs::write(&claude_settings, "{\"keep\":true}\n").unwrap();
    let xdt_marker = cindy_global_home.join("AGENTS.md.xdt-managed");
    std::fs::write(&xdt_marker, "DO NOT TOUCH XDT").unwrap();

    // Register two custom clients: markdown_managed + JSON, and dedicated_file + TOML
    let custom_md_rule = clients_dir.join("custom_a").join("CUSTOM.md");
    let custom_md_mcp = clients_dir.join("custom_a").join("mcp.json");
    std::fs::create_dir_all(custom_md_rule.parent().unwrap()).unwrap();
    std::fs::write(&custom_md_rule, "# Custom A Header\nUser line.\n").unwrap();
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("custom-a".to_string()),
        name: "Custom A".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(custom_md_rule.to_string_lossy().into()),
        rule_format: Some("markdown_managed".to_string()),
        mcp_config_path: Some(custom_md_mcp.to_string_lossy().into()),
        mcp_config_format: Some("json_mcp_servers".to_string()),
        ..Default::default()
    })
    .unwrap();

    let custom_ded_rule = clients_dir.join("custom_b").join("WORKFLOW.md");
    let custom_ded_mcp = clients_dir.join("custom_b").join("config.toml");
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("custom-b".to_string()),
        name: "Custom B".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(custom_ded_rule.to_string_lossy().into()),
        rule_format: Some("dedicated_file".to_string()),
        mcp_config_path: Some(custom_ded_mcp.to_string_lossy().into()),
        mcp_config_format: Some("toml_mcp_servers".to_string()),
        ..Default::default()
    })
    .unwrap();

    let target_clients = vec![
        "antigravity".to_string(),
        "codex".to_string(),
        "claude".to_string(),
        "t3".to_string(),
        "cindy_global".to_string(),
        "custom-a".to_string(),
        "custom-b".to_string(),
    ];

    // 1. Dry-run makes zero disk changes
    let dry = core
        .sync_workflow(
            &sample_wf.id,
            SyncWorkflowRequest {
                client_ids: target_clients.clone(),
                dry_run: true,
                register_mcp: Some(true),
                command_path: Some("/usr/local/bin/wp-mcp".to_string()),
            },
        )
        .unwrap();
    assert!(dry.dry_run);
    assert!(dry.backup_id.is_empty());
    assert!(dry.applied_files.is_empty());
    assert!(!repo_dir
        .join(".agent")
        .join("rules")
        .join("work-platform.md")
        .exists());
    assert!(!custom_ded_rule.exists());

    // 2. Real sync applies all files cleanly while preserving existing user data
    let applied = core
        .sync_workflow(
            &sample_wf.id,
            SyncWorkflowRequest {
                client_ids: target_clients.clone(),
                dry_run: false,
                register_mcp: Some(true),
                command_path: Some("/usr/local/bin/wp-mcp".to_string()),
            },
        )
        .unwrap();
    let native_paths: Vec<PathBuf> = applied
        .clients
        .iter()
        .flat_map(|c| c.native_agent_paths.iter().map(PathBuf::from))
        .collect();
    assert!(
        !native_paths.is_empty(),
        "expected native agent/workflow files"
    );
    for np in &native_paths {
        assert!(
            np.is_file(),
            "expected native agent file at {}",
            np.display()
        );
    }
    assert!(!applied.dry_run);
    assert!(!applied.backup_id.is_empty());
    assert_eq!(applied.synced_clients.len(), 7);

    let gemini_after = std::fs::read_to_string(&gemini_md).unwrap();
    assert!(gemini_after.contains("Keep TypeScript strict."));
    assert!(gemini_after.contains("scope=\"workflow_rules\""));
    assert!(gemini_after.contains("全栈实现执行者"));
    assert!(gemini_after.len() <= ANTIGRAVITY_MAX_RULE_BYTES);

    let proj_ag_rule = repo_dir
        .join(".agent")
        .join("rules")
        .join("work-platform.md");
    assert!(proj_ag_rule.is_file());
    assert!(std::fs::read_to_string(&proj_ag_rule)
        .unwrap()
        .contains("scope=\"workflow_rules\""));

    let codex_agents_after = std::fs::read_to_string(&codex_agents).unwrap();
    assert!(codex_agents_after.contains("Always explain tradeoffs."));
    assert!(codex_agents_after.contains("scope=\"workflow_rules\""));

    let codex_toml_after = std::fs::read_to_string(&codex_toml).unwrap();
    assert!(codex_toml_after.contains("# Keep this comment"));
    assert!(codex_toml_after.contains("[mcp_servers.other-tool]"));
    assert!(codex_toml_after.contains("[mcp_servers.work-platform]"));

    let claude_json_after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert_eq!(claude_json_after["theme"], "dark");
    assert_eq!(
        claude_json_after["mcpServers"]["existing"]["command"],
        "npx"
    );
    assert_eq!(
        claude_json_after["mcpServers"]["work-platform"]["command"],
        "/usr/local/bin/wp-mcp"
    );
    assert_eq!(
        std::fs::read_to_string(&claude_settings).unwrap(),
        "{\"keep\":true}\n"
    );

    assert!(t3_dir.join("work-platform-rules.md").is_file());
    assert_eq!(
        std::fs::read_to_string(&xdt_marker).unwrap(),
        "DO NOT TOUCH XDT"
    );
    assert!(cindy_global_home.join("AGENTS.md").is_file());

    let custom_a_after = std::fs::read_to_string(&custom_md_rule).unwrap();
    assert!(custom_a_after.contains("# Custom A Header"));
    assert!(custom_a_after.contains("scope=\"workflow_rules\""));
    assert!(custom_md_mcp.is_file());

    let custom_b_after = std::fs::read_to_string(&custom_ded_rule).unwrap();
    assert!(custom_b_after.contains("# Work Flow:"));
    assert!(!custom_b_after.contains("WORK_PLATFORM:MANAGED"));
    assert!(std::fs::read_to_string(&custom_ded_mcp)
        .unwrap()
        .contains("work-platform"));

    // 3. Existing global rule sync_apply MUST succeed alongside WorkflowRules blocks
    let global_apply = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert!(!global_apply.applied_targets.is_empty());
    let gemini_both = std::fs::read_to_string(&gemini_md).unwrap();
    assert!(gemini_both.contains("scope=\"global_rules\""));
    assert!(gemini_both.contains("scope=\"workflow_rules\""));
    assert!(gemini_both.contains("Keep TypeScript strict."));

    // 4. Rollback global sync first, then rollback workflow sync -> restores exact pre-sync state
    core.sync_rollback(SyncRollbackRequest {
        backup_id: Some(global_apply.backup_id),
    })
    .unwrap();
    core.workflow_sync_rollback(SyncRollbackRequest {
        backup_id: Some(applied.backup_id),
    })
    .unwrap();
    let wf_after_rb = core.get_workflow(&sample_wf.id).unwrap();
    for np in &native_paths {
        assert!(!np.exists(), "expected rollback to remove {}", np.display());
    }
    assert!(
        wf_after_rb.synced_clients.is_empty(),
        "expected synced_clients to be empty after full rollback, got {:?}",
        wf_after_rb.synced_clients
    );
    assert_eq!(
        std::fs::read_to_string(&gemini_md).unwrap(),
        "# My Personal Gemini Rules\nKeep TypeScript strict.\n"
    );
    assert_eq!(
        std::fs::read_to_string(&codex_toml).unwrap(),
        orig_codex_toml
    );
    assert!(!custom_ded_rule.exists());

    // 5. Antigravity 24,000-byte cap enforcement
    let oversized_wf = core
        .create_workflow(CreateWorkflowRequest {
            name: "Oversized Antigravity WF".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "antigravity".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: "X".repeat(ANTIGRAVITY_MAX_RULE_BYTES + 100),
            bound_project_ids: vec![],
        })
        .unwrap();
    let dry_over = core
        .sync_workflow(
            &oversized_wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["antigravity".to_string()],
                dry_run: true,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    assert!(dry_over.clients[0].exceeds_limit);
    assert_eq!(dry_over.clients[0].status, "size_exceeded");

    let apply_over_err = core
        .sync_workflow(
            &oversized_wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["antigravity".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(apply_over_err.kind(), ErrorKind::Validation);
}

#[test]
fn launch_prompt_and_custom_handoff_client_label_preserve_custom_names() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    let repo_dir = tmp.path().join("prompt-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let proj = core
        .create_project(CreateProjectRequest {
            name: "Prompt Launch Proj".to_string(),
            slug: Some("prompt-launch".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Verify prompt".to_string()),
            local_path: Some(repo_dir.to_string_lossy().into()),
            quick_commands: vec![],
        })
        .unwrap();

    let wf = create_sample_workflow(&core);
    let prompt_resp = core
        .build_workflow_launch_prompt(
            &wf.id,
            GenerateWorkflowLaunchPromptRequest {
                project_id: proj.id.clone(),
                client_id: Some("codex".to_string()),
            },
        )
        .unwrap();
    assert!(prompt_resp.prompt.contains("Prompt Launch Proj"));
    assert!(prompt_resp.prompt.contains("全栈实现执行者"));
    assert!(prompt_resp.prompt.contains("[只读检查 — 严禁修改代码]"));
    assert!(prompt_resp.prompt.contains("wf_context"));
    assert!(prompt_resp.prompt.contains("wf_skill"));
    assert!(prompt_resp.prompt.contains("wf_record"));

    let t3_prompt = core
        .build_workflow_launch_prompt(
            &wf.id,
            GenerateWorkflowLaunchPromptRequest {
                project_id: proj.slug.clone(),
                client_id: Some("t3".to_string()),
            },
        )
        .unwrap();
    assert!(t3_prompt.prompt.contains("无本地 MCP"));

    // Custom handoff client string ("opencode") succeeds and renders in STATUS.md, DECISIONS.md, capsule
    let out = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: proj.slug.clone(),
            summary_lines: vec![
                "Custom client line 1".to_string(),
                "Custom client line 2".to_string(),
                "Custom client line 3".to_string(),
            ],
            next_action: Some("Continue on opencode".to_string()),
            client_source: "opencode".to_string(),
            decision: Some("Adopted custom client label".to_string()),
            context: None,
        })
        .unwrap();
    assert!(out.capsule.contains("opencode"));

    let recent = core.list_recent_handoffs(&proj.id, 5).unwrap();
    assert_eq!(recent[0].client_source, ClientSource::Manual);
    assert_eq!(recent[0].client_label.as_deref(), Some("opencode"));
    let resolved = core.resolve_project(&proj.id).unwrap();
    assert_eq!(resolved.latest_client_source, Some(ClientSource::Manual));
    assert_eq!(resolved.client_label.as_deref(), Some("opencode"));

    let status_md = std::fs::read_to_string(
        tmp.path()
            .join("data")
            .join("projects")
            .join("prompt-launch")
            .join("STATUS.md"),
    )
    .unwrap();
    assert!(status_md.contains("] opencode\n"));
    let decisions_md = std::fs::read_to_string(
        tmp.path()
            .join("data")
            .join("projects")
            .join("prompt-launch")
            .join("DECISIONS.md"),
    )
    .unwrap();
    assert!(decisions_md.contains("] opencode Decision\n"));
}

fn create_test_dir_junction_or_symlink(link: &std::path::Path, target: &std::path::Path) {
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .expect("mklink /J");
        assert!(
            out.status.success(),
            "mklink /J failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
    }
}

fn try_create_test_file_symlink(link: &std::path::Path, target: &std::path::Path) -> bool {
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

#[test]
fn workflow_sync_windows_case_variant_path_collision_prevented() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, codex_home, _, _, _, _, clients_dir) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    let codex_agents = codex_home.join("AGENTS.md");
    let variant_agents_name = if cfg!(windows) {
        "agents.md"
    } else {
        "AGENTS.md"
    };
    let initial_codex = "# User Codex\n";
    std::fs::write(&codex_agents, initial_codex).unwrap();

    // Register dedicated_file custom client targeting colliding agents file in codex_home
    // (case-variant lowercase on Windows, exact path on case-sensitive Unix filesystems)
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("lower-codex-ded".to_string()),
        name: "Lower Codex Dedicated".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(
            codex_home
                .join(variant_agents_name)
                .to_string_lossy()
                .into(),
        ),
        rule_format: Some("dedicated_file".to_string()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();

    let wf = create_sample_workflow(&core);

    // 1. Collision when codex is drifted -> Conflict (409), AGENTS.md untouched
    let err_drifted = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["codex".to_string(), "lower-codex-ded".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(err_drifted.kind(), ErrorKind::Conflict);
    assert_eq!(
        std::fs::read_to_string(&codex_agents).unwrap(),
        initial_codex
    );

    // 2. Sync codex alone so codex is already in sync (changed == false)
    let codex_only = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["codex".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    assert!(!codex_only.applied_files.is_empty());
    let synced_codex_text = std::fs::read_to_string(&codex_agents).unwrap();
    assert!(synced_codex_text.contains("# User Codex"));
    assert!(synced_codex_text.contains("scope=\"workflow_rules\""));

    // Even when codex is unchanged, lower-codex-ded (dedicated_file) MUST still return Conflict
    let err_in_sync = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["codex".to_string(), "lower-codex-ded".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(err_in_sync.kind(), ErrorKind::Conflict);
    assert_eq!(
        std::fs::read_to_string(&codex_agents).unwrap(),
        synced_codex_text
    );

    // 3. Same-client rule_file_path == mcp_config_path -> Conflict
    let same_path = clients_dir.join("same_target").join("shared.md");
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("self-collide".to_string()),
        name: "Self Collide".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(same_path.to_string_lossy().into()),
        rule_format: Some("markdown_managed".to_string()),
        mcp_config_path: Some(same_path.to_string_lossy().into()),
        mcp_config_format: Some("json_mcp_servers".to_string()),
        ..Default::default()
    })
    .unwrap();
    let err_self = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["self-collide".to_string()],
                dry_run: true,
                register_mcp: Some(true),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(err_self.kind(), ErrorKind::Conflict);

    // 4. Benign duplicate (markdown_managed on AGENTS.md + colliding path) deduplicates to 1 write & 1 backup row
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("lower-codex-md".to_string()),
        name: "Lower Codex Managed".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(
            codex_home
                .join(variant_agents_name)
                .to_string_lossy()
                .into(),
        ),
        rule_format: Some("markdown_managed".to_string()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();
    let wf2 = core
        .create_workflow(CreateWorkflowRequest {
            name: "Dedup Workflow".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: "Dedup check".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();
    let dedup_resp = core
        .sync_workflow(
            &wf2.id,
            SyncWorkflowRequest {
                client_ids: vec!["codex".to_string(), "lower-codex-md".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    // AGENTS.md + agents.md must deduplicate to 1 rule write (plus updated workflow/SKILL.md + new wf-dedup-workflow/SKILL.md)
    let agents_applied_count = dedup_resp
        .applied_files
        .iter()
        .filter(|p| {
            std::path::Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("agents.md"))
        })
        .count();
    assert_eq!(agents_applied_count, 1);
    assert_eq!(dedup_resp.applied_files.len(), 3);
    let backup_rows: i64 = core
        .conn()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sync_backups WHERE batch_id = ?1",
            [&dedup_resp.backup_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(backup_rows, 3);
    let agents_backup_rows: i64 = core
        .conn()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sync_backups WHERE batch_id = ?1 AND LOWER(target_path) LIKE '%agents.md'",
            [&dedup_resp.backup_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(agents_backup_rows, 1);
}

#[test]
fn workflow_sync_concurrent_execution_preserves_integrity() {
    let tmp = TempDir::new().unwrap();
    let (roots, gemini_root, codex_home, _, claude_json, _, _, _) = isolated_roots(tmp.path());
    let data_dir = tmp.path().join("data");

    let gemini_md = gemini_root.join("GEMINI.md");
    let codex_agents = codex_home.join("AGENTS.md");
    let codex_toml = codex_home.join("config.toml");
    std::fs::write(&gemini_md, "# User Gemini Header\nKeep concise.\n").unwrap();
    std::fs::write(&codex_agents, "# User Codex Header\nKeep tests.\n").unwrap();
    std::fs::write(
        &codex_toml,
        "# Sibling TOML\n[mcp_servers.sibling]\ncommand = \"sib\"\nargs = [\"--ok\"]\n",
    )
    .unwrap();
    std::fs::write(
        &claude_json,
        "{\"mcpServers\":{\"sibling\":{\"command\":\"npx\",\"args\":[\"-y\",\"sib\"]}},\"theme\":\"dark\"}\n",
    )
    .unwrap();

    // Seed global rules and workflow once so sync_apply & sync_workflow both touch GEMINI.md & AGENTS.md
    let wf_id = {
        let core = WpCore::open_with_roots(&data_dir, roots.clone()).unwrap();
        core.update_global_rules(wp_core::dto::sync::UpdateGlobalRulesRequest {
            content: "- Global rule line\n".to_string(),
        })
        .unwrap();
        create_sample_workflow(&core).id
    };

    let mut handles = Vec::new();
    for tid in 0..4 {
        let d_dir = data_dir.clone();
        let r_cfg = roots.clone();
        let wf_id_cloned = wf_id.clone();
        handles.push(std::thread::spawn(move || {
            let core = WpCore::open_with_roots(&d_dir, r_cfg).unwrap();
            for iter in 0..3 {
                if tid % 2 == 0 {
                    let clients = if iter % 2 == 0 {
                        vec![
                            "antigravity".to_string(),
                            "codex".to_string(),
                            "claude".to_string(),
                        ]
                    } else {
                        vec!["antigravity".to_string(), "t3".to_string()]
                    };
                    core.sync_workflow(
                        &wf_id_cloned,
                        SyncWorkflowRequest {
                            client_ids: clients,
                            dry_run: false,
                            register_mcp: Some(true),
                            command_path: Some("/usr/local/bin/wp-mcp".to_string()),
                        },
                    )
                    .unwrap();
                } else {
                    core.sync_apply(SyncApplyRequest::default()).unwrap();
                }
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    let verify_core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    let gemini_after = std::fs::read_to_string(&gemini_md).unwrap();
    assert!(gemini_after.contains("# User Gemini Header"));
    assert!(gemini_after.contains("scope=\"global_rules\""));
    assert!(gemini_after.contains("scope=\"workflow_rules\""));

    let codex_after = std::fs::read_to_string(&codex_agents).unwrap();
    assert!(codex_after.contains("# User Codex Header"));
    assert!(codex_after.contains("scope=\"global_rules\""));
    assert!(codex_after.contains("scope=\"workflow_rules\""));

    let prev = verify_core
        .sync_preview(wp_core::dto::sync::SyncPreviewRequest::default())
        .unwrap();
    assert!(
        prev.targets
            .iter()
            .all(|t| t.drift_status != wp_core::dto::sync::DriftStatus::CorruptedMarker),
        "unexpected CorruptedMarker in sync_preview: {:?}",
        prev.targets
    );

    let toml_after = std::fs::read_to_string(&codex_toml).unwrap();
    assert!(toml_after.contains("[mcp_servers.sibling]"));
    assert!(toml_after.contains("[mcp_servers.work-platform]"));

    let claude_after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert_eq!(claude_after["theme"], "dark");
    assert_eq!(claude_after["mcpServers"]["sibling"]["command"], "npx");
    assert_eq!(
        claude_after["mcpServers"]["work-platform"]["command"],
        "/usr/local/bin/wp-mcp"
    );

    let wf = verify_core.get_workflow(&wf_id).unwrap();
    for expected in ["antigravity", "codex", "claude", "t3"] {
        assert!(
            wf.synced_clients.iter().any(|c| c == expected),
            "missing '{expected}' in synced_clients: {:?}",
            wf.synced_clients
        );
    }
}

#[test]
fn workflow_sync_symlink_and_junction_safety() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _, t3_dir, clients_dir) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let sample_wf = create_sample_workflow(&core);
    let t3_rule_file = t3_dir.join("work-platform-rules.md");

    // (a) Dangling junction as ancestor of custom rule_file_path (junc/sub/RULES.md)
    let junc_target_a = tmp.path().join("gone_target_a");
    std::fs::create_dir_all(&junc_target_a).unwrap();
    let dangling_anc = clients_dir.join("dangling_anc");
    create_test_dir_junction_or_symlink(&dangling_anc, &junc_target_a);
    std::fs::remove_dir_all(&junc_target_a).unwrap();

    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("bad-dangling-anc".to_string()),
        name: "Bad Dangling Anc".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(
            dangling_anc
                .join("sub")
                .join("RULES.md")
                .to_string_lossy()
                .into(),
        ),
        rule_format: Some("markdown_managed".to_string()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();
    let err_a = core
        .sync_workflow(
            &sample_wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["t3".to_string(), "bad-dangling-anc".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(err_a.kind(), ErrorKind::Validation);
    assert!(!t3_rule_file.exists(), "t3 must stay unwritten on failure");

    // (b) Custom rule_file_path pointing directly to an existing directory/junction
    let real_dir_b = tmp.path().join("real_dir_b");
    std::fs::create_dir_all(&real_dir_b).unwrap();
    let live_dir_junc = clients_dir.join("live_dir_target");
    create_test_dir_junction_or_symlink(&live_dir_junc, &real_dir_b);
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("bad-dir-target".to_string()),
        name: "Bad Dir Target".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(live_dir_junc.to_string_lossy().into()),
        rule_format: Some("markdown_managed".to_string()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();
    let err_b = core
        .sync_workflow(
            &sample_wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["t3".to_string(), "bad-dir-target".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(err_b.kind(), ErrorKind::Validation);
    assert!(!t3_rule_file.exists());
    assert_eq!(
        wp_core::workspace::atomic_write_bytes(&live_dir_junc, b"nope")
            .unwrap_err()
            .kind(),
        ErrorKind::PathSafety
    );

    // (c) Custom rule_file_path pointing directly to a dangling junction
    let junc_target_c = tmp.path().join("gone_target_c");
    std::fs::create_dir_all(&junc_target_c).unwrap();
    let dangling_target = clients_dir.join("dangling_target");
    create_test_dir_junction_or_symlink(&dangling_target, &junc_target_c);
    std::fs::remove_dir_all(&junc_target_c).unwrap();
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("bad-dangling-target".to_string()),
        name: "Bad Dangling Target".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(dangling_target.to_string_lossy().into()),
        rule_format: Some("markdown_managed".to_string()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();
    let err_c = core
        .sync_workflow(
            &sample_wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["t3".to_string(), "bad-dangling-target".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(err_c.kind(), ErrorKind::Validation);
    assert!(!t3_rule_file.exists());

    // (d) Regular file as ancestor of rule_file_path
    let file_anc = clients_dir.join("regular_file_ancestor");
    std::fs::write(&file_anc, "not a directory").unwrap();
    core.create_custom_client(UpsertCustomClientRequest {
        id: Some("bad-file-anc".to_string()),
        name: "Bad File Anc".to_string(),
        description: None,
        cli_command: None,
        launch_args_template: None,
        rule_file_path: Some(file_anc.join("RULES.md").to_string_lossy().into()),
        rule_format: Some("markdown_managed".to_string()),
        mcp_config_path: None,
        mcp_config_format: None,
        ..Default::default()
    })
    .unwrap();
    let err_d = core
        .sync_workflow(
            &sample_wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["t3".to_string(), "bad-file-anc".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap_err();
    assert_eq!(err_d.kind(), ErrorKind::Validation);
    assert!(!t3_rule_file.exists());

    // (e) Live directory junction at bound project root MUST remain supported
    let real_proj_dir = tmp.path().join("real_junc_proj");
    std::fs::create_dir_all(&real_proj_dir).unwrap();
    let junc_proj_dir = tmp.path().join("junc_proj");
    create_test_dir_junction_or_symlink(&junc_proj_dir, &real_proj_dir);
    let junc_proj = core
        .create_project(CreateProjectRequest {
            name: "Junction Proj".to_string(),
            slug: Some("junc-wf-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(junc_proj_dir.to_string_lossy().into()),
            quick_commands: vec![],
        })
        .unwrap();
    core.add_workflow_project(&sample_wf.id, &junc_proj.id)
        .unwrap();
    let ok_junc = core
        .sync_workflow(
            &sample_wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["antigravity".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    assert!(!ok_junc.applied_files.is_empty());
    assert!(real_proj_dir
        .join(".agent")
        .join("rules")
        .join("work-platform.md")
        .is_file());

    // (f) Live file symlink target (when OS permits creating file symlinks)
    let secret_outside = tmp.path().join("secret_outside.txt");
    std::fs::write(&secret_outside, "TOP_SECRET_DATA").unwrap();
    let file_symlink = clients_dir.join("symlink_rule.md");
    if try_create_test_file_symlink(&file_symlink, &secret_outside) {
        core.create_custom_client(UpsertCustomClientRequest {
            id: Some("bad-file-symlink".to_string()),
            name: "Bad File Symlink".to_string(),
            description: None,
            cli_command: None,
            launch_args_template: None,
            rule_file_path: Some(file_symlink.to_string_lossy().into()),
            rule_format: Some("markdown_managed".to_string()),
            mcp_config_path: None,
            mcp_config_format: None,
            ..Default::default()
        })
        .unwrap();
        let err_sym_dry = core
            .sync_workflow(
                &sample_wf.id,
                SyncWorkflowRequest {
                    client_ids: vec!["bad-file-symlink".to_string()],
                    dry_run: true,
                    register_mcp: Some(false),
                    command_path: None,
                },
            )
            .unwrap_err();
        assert_eq!(err_sym_dry.kind(), ErrorKind::PathSafety);
        let err_sym_apply = core
            .sync_workflow(
                &sample_wf.id,
                SyncWorkflowRequest {
                    client_ids: vec!["bad-file-symlink".to_string()],
                    dry_run: false,
                    register_mcp: Some(false),
                    command_path: None,
                },
            )
            .unwrap_err();
        assert_eq!(err_sym_apply.kind(), ErrorKind::PathSafety);
        assert_eq!(
            wp_core::workspace::atomic_write_bytes(&file_symlink, b"overwrite")
                .unwrap_err()
                .kind(),
            ErrorKind::PathSafety
        );
        assert_eq!(
            std::fs::read_to_string(&secret_outside).unwrap(),
            "TOP_SECRET_DATA"
        );
    }
}

#[test]
fn custom_registry_early_validation_model_filter_and_subagent_conflict() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    // (a) Early custom_clients path validation
    for bad_path in [
        "../../etc/passwd",
        "~/../../outside.md",
        "~/",
        "~//etc/passwd",
        "relative/rules.md",
    ] {
        let err = core
            .create_custom_client(UpsertCustomClientRequest {
                id: Some("bad-path-client".to_string()),
                name: "Bad Path".to_string(),
                description: None,
                cli_command: None,
                launch_args_template: None,
                rule_file_path: Some(bad_path.to_string()),
                rule_format: Some("markdown_managed".to_string()),
                mcp_config_path: None,
                mcp_config_format: None,
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(
            err.kind(),
            ErrorKind::PathSafety,
            "expected PathSafety for '{bad_path}'"
        );
    }

    let valid_home_client = core
        .create_custom_client(UpsertCustomClientRequest {
            id: Some("home-tilde-client".to_string()),
            name: "Home Tilde".to_string(),
            description: None,
            cli_command: None,
            launch_args_template: None,
            rule_file_path: Some("~/custom/RULES.md".to_string()),
            rule_format: Some("markdown_managed".to_string()),
            mcp_config_path: Some("~/custom/mcp.json".to_string()),
            mcp_config_format: Some("json_mcp_servers".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(valid_home_client.rule_file_path, "~/custom/RULES.md");

    let err_bad_mcp = core
        .update_custom_client(
            &valid_home_client.id,
            UpsertCustomClientRequest {
                id: None,
                name: "Home Tilde".to_string(),
                description: None,
                cli_command: None,
                launch_args_template: None,
                rule_file_path: Some("~/custom/RULES.md".to_string()),
                rule_format: Some("markdown_managed".to_string()),
                mcp_config_path: Some("../evil.json".to_string()),
                mcp_config_format: None,
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(err_bad_mcp.kind(), ErrorKind::PathSafety);

    // (b) custom_models.params_json must be a JSON object
    for non_obj in ["123", "[1,2]", "true", "null", "\"str\""] {
        let err = core
            .create_custom_model(UpsertCustomModelRequest {
                client_id: None,
                model_id: "bad-params-model".to_string(),
                display_name: None,
                reasoning_effort: None,
                params_json: Some(non_obj.to_string()),
            })
            .unwrap_err();
        assert_eq!(
            err.kind(),
            ErrorKind::Validation,
            "expected Validation for params_json='{non_obj}'"
        );
    }

    // (c) Case-insensitive client_id normalization and filtering
    let model = core
        .create_custom_model(UpsertCustomModelRequest {
            client_id: Some("Claude".to_string()),
            model_id: "claude-future-1".to_string(),
            display_name: None,
            reasoning_effort: None,
            params_json: Some("{\"temperature\":0.2}".to_string()),
        })
        .unwrap();
    assert_eq!(model.client_id.as_deref(), Some("claude"));
    assert_eq!(core.list_custom_models(Some("claude")).unwrap().len(), 1);
    assert_eq!(core.list_custom_models(Some("CLAUDE")).unwrap().len(), 1);
    assert_eq!(core.list_custom_models(Some("Claude")).unwrap().len(), 1);

    // (d) Cross-workflow subagent.id reuse -> 409 Conflict with clean rollback
    let seed_wf = create_sample_workflow(&core);
    let existing_sub_id = seed_wf.subagents[0].id.clone();

    let err_create_conflict = core
        .create_workflow(CreateWorkflowRequest {
            name: "Steal Subagent Create".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "claude".to_string(),
                ..Default::default()
            },
            subagents: vec![WorkflowSubagentInput {
                id: Some(existing_sub_id.clone()),
                sort_order: Some(1),
                name: "Stolen".to_string(),
                responsibility: "Should conflict".to_string(),
                is_readonly: true,
                client_id: "claude".to_string(),
                model_id: String::new(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
            }],
            execution_rules: String::new(),
            bound_project_ids: vec![],
        })
        .unwrap_err();
    assert_eq!(err_create_conflict.kind(), ErrorKind::Conflict);
    assert_eq!(core.list_workflows(None).unwrap().len(), 1);

    let other_wf = core
        .create_workflow(CreateWorkflowRequest {
            name: "Other Clean WF".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "claude".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: "Clean".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();
    let err_update_conflict = core
        .update_workflow(
            &other_wf.id,
            UpdateWorkflowRequest {
                name: Some("Mutated Before Conflict".to_string()),
                subagents: Some(vec![WorkflowSubagentInput {
                    id: Some(existing_sub_id),
                    sort_order: Some(1),
                    name: "Stolen Update".to_string(),
                    responsibility: "Should rollback".to_string(),
                    is_readonly: true,
                    client_id: "claude".to_string(),
                    model_id: String::new(),
                    reasoning_effort: "high".to_string(),
                    custom_params: String::new(),
                }]),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(err_update_conflict.kind(), ErrorKind::Conflict);
    let after_failed_update = core.get_workflow(&other_wf.id).unwrap();
    assert_eq!(after_failed_update.name, "Other Clean WF");
    assert!(after_failed_update.subagents.is_empty());
}

#[test]
fn workflow_sync_rollback_reconciles_synced_clients_lifo_and_out_of_order() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, codex_home, _, claude_json, _, t3_dir, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    let wf = core
        .create_workflow(CreateWorkflowRequest {
            name: "Multi-Batch Rollback WF".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: "Rollback reconciliation rule".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();

    // Batch 1: codex
    let b1 = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["codex".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    assert_eq!(b1.synced_clients, vec!["codex".to_string()]);
    assert!(codex_home.join("AGENTS.md").is_file());

    // Batch 2: claude + t3
    let b2 = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["claude".to_string(), "t3".to_string()],
                dry_run: false,
                register_mcp: Some(true),
                command_path: Some("/usr/local/bin/wp-mcp".to_string()),
            },
        )
        .unwrap();
    assert_eq!(
        b2.synced_clients,
        vec!["codex".to_string(), "claude".to_string(), "t3".to_string()]
    );
    assert!(claude_json.is_file());
    assert!(t3_dir.join("work-platform-rules.md").is_file());

    // Out-of-order rollback of Batch 1 while Batch 2 remains active
    core.workflow_sync_rollback(SyncRollbackRequest {
        backup_id: Some(b1.backup_id.clone()),
    })
    .unwrap();
    assert!(!codex_home.join("AGENTS.md").exists());
    let after_b1_rb = core.get_workflow(&wf.id).unwrap();
    assert_eq!(
        after_b1_rb.synced_clients,
        vec!["claude".to_string(), "t3".to_string()]
    );

    // Rollback Batch 2 -> all synced_clients cleared
    core.workflow_sync_rollback(SyncRollbackRequest {
        backup_id: Some(b2.backup_id.clone()),
    })
    .unwrap();
    assert!(!t3_dir.join("work-platform-rules.md").exists());
    let after_b2_rb = core.get_workflow(&wf.id).unwrap();
    assert!(
        after_b2_rb.synced_clients.is_empty(),
        "expected empty synced_clients after rolling back all batches, got {:?}",
        after_b2_rb.synced_clients
    );

    // LIFO check: sync B3 (codex), then B4 (t3), rollback latest (None) -> retains codex, then rollback latest -> empty
    let _b3 = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["codex".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    let _b4 = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["t3".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    core.workflow_sync_rollback(SyncRollbackRequest { backup_id: None })
        .unwrap();
    assert_eq!(
        core.get_workflow(&wf.id).unwrap().synced_clients,
        vec!["codex".to_string()]
    );
    core.workflow_sync_rollback(SyncRollbackRequest { backup_id: None })
        .unwrap();
    assert!(core.get_workflow(&wf.id).unwrap().synced_clients.is_empty());
}

#[test]
fn workflow_command_slug_generation_and_deduplication() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _, _, _) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    // 1. Canonical seed helper retains stable slug computation
    assert!(core.list_workflows(None).unwrap().is_empty());
    let seed = builtin_reference_workflow_seed();
    assert_eq!(compute_workflow_command_slug(&seed), "wf-默认模板");

    // 2. Chinese custom name, English name with punctuation, long name cap, and punctuation-only fallback
    let quick = core
        .create_workflow(CreateWorkflowRequest {
            name: "快修".to_string(),
            description: "快速修复小问题".to_string(),
            planner: WorkflowPlannerConfig {
                client_id: "claude".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: "直接修复并验证".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();
    assert_eq!(quick.command_slug, "wf-快修");

    let english = core
        .create_workflow(CreateWorkflowRequest {
            name: "  Bug Fix / Hotfix + QA!  ".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: String::new(),
            bound_project_ids: vec![],
        })
        .unwrap();
    assert_eq!(english.command_slug, "wf-bug-fix-hotfix-qa");

    let long_name = core
        .create_workflow(CreateWorkflowRequest {
            name: "Super Long English Workflow Name Exceeding Limit".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: String::new(),
            bound_project_ids: vec![],
        })
        .unwrap();
    assert!(long_name.command_slug.starts_with("wf-"));
    assert!(
        long_name
            .command_slug
            .strip_prefix("wf-")
            .unwrap()
            .chars()
            .count()
            <= 20
    );
    assert!(!long_name.command_slug.ends_with('-'));

    let punct_only = core
        .create_workflow(CreateWorkflowRequest {
            name: "!!! +++ ///".to_string(),
            description: String::new(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: String::new(),
            bound_project_ids: vec![],
        })
        .unwrap();
    let expected_short: String = punct_only
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    assert_eq!(punct_only.command_slug, format!("wf-{expected_short}"));

    // 3. Duplicate collisions deduplicate deterministically with -2, -3 across all CRUD reads
    let quick_dup_2 = core
        .create_workflow(CreateWorkflowRequest {
            name: "快修".to_string(),
            description: "第二个快修".to_string(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: String::new(),
            bound_project_ids: vec![],
        })
        .unwrap();
    let quick_dup_3 = core
        .clone_workflow(
            &quick.id,
            CloneWorkflowRequest {
                name: Some("快修".to_string()),
            },
        )
        .unwrap();
    assert_eq!(
        core.get_workflow(&quick.id).unwrap().command_slug,
        "wf-快修"
    );
    assert_eq!(quick_dup_2.command_slug, "wf-快修-2");
    assert_eq!(quick_dup_3.command_slug, "wf-快修-3");

    // Updating description (updated_at) must not swap deduplicated slugs
    let quick_updated = core
        .update_workflow(
            &quick_dup_2.id,
            UpdateWorkflowRequest {
                description: Some("更新说明不影响 slug 顺序".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(quick_updated.command_slug, "wf-快修-2");

    // Project binding returns the exact same deduplicated command_slug
    let proj = core
        .create_project(CreateProjectRequest {
            name: "Slug Bind Proj".to_string(),
            slug: Some("slug-bind".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();
    let bound = core
        .set_workflow_projects(
            &quick_dup_2.id,
            SetWorkflowProjectsRequest {
                project_ids: vec![proj.id.clone()],
            },
        )
        .unwrap();
    assert_eq!(bound.command_slug, "wf-快修-2");
    let listed_for_proj = core.list_workflows(Some(&proj.id)).unwrap();
    assert_eq!(listed_for_proj.len(), 1);
    assert_eq!(listed_for_proj[0].command_slug, "wf-快修-2");
}

#[test]
fn workflow_sync_generates_option_b_slash_commands_and_rolls_back_cleanly() {
    let tmp = TempDir::new().unwrap();
    let (roots, gemini_root, codex_home, claude_home, _, cindy_global_home, t3_dir, clients_dir) =
        isolated_roots(tmp.path());
    let cindy_home = clients_dir.join("Cindy").join("codex-home");
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    // Create a bound project and two custom workflows alongside the built-in template
    let repo_dir = tmp.path().join("slash-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let proj = core
        .create_project(CreateProjectRequest {
            name: "Slash Test Project".to_string(),
            slug: Some("slash-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(repo_dir.to_string_lossy().into()),
            quick_commands: vec![],
        })
        .unwrap();

    let quick_wf = core
        .create_workflow(CreateWorkflowRequest {
            name: "快修".to_string(),
            description: "用于紧急线上缺陷的轻量快速修复与只读复核".to_string(),
            planner: WorkflowPlannerConfig {
                client_id: "claude".to_string(),
                model_id: "claude-sonnet-4".to_string(),
                reasoning_effort: "medium".to_string(),
                custom_params: String::new(),
                responsibility: "定位根因并安排最小改动修复".to_string(),
            },
            subagents: vec![
                WorkflowSubagentInput {
                    id: None,
                    sort_order: Some(1),
                    name: "快速修复实施".to_string(),
                    responsibility: "执行最小范围代码修复并运行回归测试".to_string(),
                    is_readonly: false,
                    client_id: "codex".to_string(),
                    model_id: "gpt-5-codex".to_string(),
                    reasoning_effort: "high".to_string(),
                    custom_params: String::new(),
                },
                WorkflowSubagentInput {
                    id: None,
                    sort_order: Some(2),
                    name: "只读回归复核".to_string(),
                    responsibility: "只读核查补丁边界条件与测试真实性".to_string(),
                    is_readonly: true,
                    client_id: "claude".to_string(),
                    model_id: String::new(),
                    reasoning_effort: "high".to_string(),
                    custom_params: String::new(),
                },
            ],
            execution_rules: "1. 先复现再修复；\n2. 必须附真实测试输出。".to_string(),
            bound_project_ids: vec![proj.id.clone()],
        })
        .unwrap();
    assert_eq!(quick_wf.command_slug, "wf-快修");

    let hotfix_wf = core
        .create_workflow(CreateWorkflowRequest {
            name: "Hotfix / QA".to_string(),
            description: "English workflow for QA verification".to_string(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![],
            execution_rules: "Run full QA suite before merge.".to_string(),
            bound_project_ids: vec![],
        })
        .unwrap();
    assert_eq!(hotfix_wf.command_slug, "wf-hotfix-qa");

    // Pre-populate non-workflow user skills and commands that MUST NEVER be touched
    let user_files = vec![
        (
            gemini_root
                .join("config")
                .join("skills")
                .join("my-custom-skill")
                .join("SKILL.md"),
            "---\nname: my-custom-skill\ndescription: user skill\n---\nKeep me!\n",
        ),
        (
            claude_home.join("commands").join("my-cmd.md"),
            "---\ndescription: user cmd\n---\nKeep claude cmd!\n",
        ),
        (
            codex_home
                .join("skills")
                .join("user-codex-skill")
                .join("SKILL.md"),
            "---\nname: user-codex-skill\ndescription: user codex\n---\nKeep codex!\n",
        ),
        (
            cindy_home
                .join("skills")
                .join("user-cindy-skill")
                .join("SKILL.md"),
            "---\nname: user-cindy-skill\ndescription: user cindy\n---\nKeep cindy!\n",
        ),
        (
            cindy_global_home
                .join("skills")
                .join("user-cg-skill")
                .join("SKILL.md"),
            "---\nname: user-cg-skill\ndescription: user cg\n---\nKeep cg!\n",
        ),
        (
            t3_dir.join("skills").join("user-t3-skill").join("SKILL.md"),
            "---\nname: user-t3-skill\ndescription: user t3\n---\nKeep t3!\n",
        ),
    ];
    for (path, content) in &user_files {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    let all_clients = vec![
        "antigravity".to_string(),
        "claude".to_string(),
        "codex".to_string(),
        "cindy".to_string(),
        "cindy_global".to_string(),
        "t3".to_string(),
    ];

    // 1. Dry-run returns slash_commands for every client without touching disk
    let dry = core
        .sync_workflow(
            &quick_wf.id,
            SyncWorkflowRequest {
                client_ids: all_clients.clone(),
                dry_run: true,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    assert!(dry.dry_run);
    assert!(dry.applied_files.is_empty());
    for cr in &dry.clients {
        assert!(cr.slash_commands.contains(&"/workflow".to_string()));
        assert!(cr.slash_commands.contains(&"/wf-快修".to_string()));
        assert!(cr.slash_commands.contains(&"/wf-hotfix-qa".to_string()));
        assert!(cr.slash_commands.contains(&"/wf-skill".to_string()));
        assert_eq!(cr.slash_commands.len(), 4);
    }
    assert!(!gemini_root
        .join("config")
        .join("skills")
        .join("workflow")
        .join("SKILL.md")
        .exists());
    assert!(!claude_home.join("commands").join("workflow.md").exists());

    // 2. Real sync writes unified /workflow + per-workflow /wf-* for all 6 clients + native subagent configs
    let applied = core
        .sync_workflow(
            &quick_wf.id,
            SyncWorkflowRequest {
                client_ids: all_clients.clone(),
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    assert!(!applied.dry_run);
    assert!(!applied.backup_id.is_empty());
    let mut native_paths = Vec::new();
    for cr in &applied.clients {
        assert_eq!(cr.status, "applied");
        assert_eq!(cr.slash_commands.len(), 4);
        assert_eq!(cr.slash_commands[0], "/workflow");
        assert!(cr.slash_commands.contains(&"/wf-快修".to_string()));
        assert!(cr.slash_commands.contains(&"/wf-hotfix-qa".to_string()));
        assert!(cr.slash_commands.contains(&"/wf-skill".to_string()));
        for np in &cr.native_agent_paths {
            let p = PathBuf::from(np);
            assert!(p.is_file(), "expected native agent file at {}", p.display());
            native_paths.push(p);
        }
    }
    assert!(
        !native_paths.is_empty(),
        "expected native agent files on sync"
    );

    // Verify SKILL.md roots for Antigravity, Codex, Cindy, CindyGlobal, T3
    let skill_roots = vec![
        gemini_root.join("config").join("skills"),
        codex_home.join("skills"),
        cindy_home.join("skills"),
        cindy_global_home.join("skills"),
        t3_dir.join("skills"),
    ];
    let expected_slugs = ["workflow", "wf-快修", "wf-hotfix-qa", "wf-skill"];
    for root in &skill_roots {
        for slug in expected_slugs {
            let file = root.join(slug).join("SKILL.md");
            assert!(file.is_file(), "expected SKILL.md at {}", file.display());
            let text = std::fs::read_to_string(&file).unwrap();
            let mut lines = text.lines();
            assert_eq!(
                lines.next(),
                Some("---"),
                "line 1 must be YAML frontmatter delimiter in {}",
                file.display()
            );
            assert_eq!(
                lines.next(),
                Some(format!("name: {slug}").as_str()),
                "line 2 must declare name: {slug} in {}",
                file.display()
            );
            let desc_line = lines.next().unwrap_or("");
            assert!(
                desc_line.starts_with("description: "),
                "line 3 must declare description in {}",
                file.display()
            );
            assert_eq!(
                lines.next(),
                Some("---"),
                "line 4 must close YAML frontmatter in {}",
                file.display()
            );
        }

        let unified = std::fs::read_to_string(root.join("workflow").join("SKILL.md")).unwrap();
        assert!(unified.contains("wf_workflow"));
        assert!(unified.contains("wf_skill"));
        assert!(unified.contains("/wf-快修"));
        assert!(unified.contains("/wf-hotfix-qa"));
        assert!(unified.contains(&quick_wf.id));
        assert!(unified.contains("slash-proj"));

        let single = std::fs::read_to_string(root.join("wf-快修").join("SKILL.md")).unwrap();
        assert!(single.contains(&quick_wf.id));
        assert!(single.contains("wf_workflow("));
        assert!(single.contains("wf_context("));
        assert!(single.contains("wf_skill("));
        assert!(single.contains("快速修复实施"));
        assert!(single.contains("只读回归复核"));
        assert!(single.contains("[只读检查 — 严禁修改代码]"));
        assert!(single.contains("slash-proj"));
        assert!(single.contains("先复现再修复"));
    }

    // Verify Claude Code commands/*.md with frontmatter and $ARGUMENTS
    let claude_cmds = claude_home.join("commands");
    for slug in expected_slugs {
        let file = claude_cmds.join(format!("{slug}.md"));
        assert!(
            file.is_file(),
            "expected Claude command at {}",
            file.display()
        );
        let text = std::fs::read_to_string(&file).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("---"));
        assert!(lines.next().unwrap_or("").starts_with("description: "));
        assert_eq!(lines.next(), Some("---"));
        assert!(
            text.contains("$ARGUMENTS"),
            "Claude command {} must support $ARGUMENTS",
            file.display()
        );
    }
    let claude_unified = std::fs::read_to_string(claude_cmds.join("workflow.md")).unwrap();
    assert!(claude_unified.contains("wf_workflow"));
    assert!(claude_unified.contains("wf_skill"));
    assert!(claude_unified.contains("/wf-快修"));
    let claude_quick = std::fs::read_to_string(claude_cmds.join("wf-快修.md")).unwrap();
    assert!(claude_quick.contains(&quick_wf.id));
    assert!(claude_quick.contains("只读回归复核"));

    // 3. Re-syncing identical state is idempotent (unchanged, no writes)
    let second = core
        .sync_workflow(
            &quick_wf.id,
            SyncWorkflowRequest {
                client_ids: all_clients,
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    assert!(second.applied_files.is_empty());
    assert!(second.clients.iter().all(|c| c.status == "unchanged"));

    // 4. Full rollback cleanly removes all newly created /workflow and /wf-* files without disturbing user files
    core.workflow_sync_rollback(SyncRollbackRequest {
        backup_id: Some(applied.backup_id),
    })
    .unwrap();
    for root in &skill_roots {
        for slug in expected_slugs {
            assert!(
                !root.join(slug).join("SKILL.md").exists(),
                "expected rollback to remove {}",
                root.join(slug).join("SKILL.md").display()
            );
            assert!(
                !root.join(slug).exists(),
                "expected rollback to clean empty dir {}",
                root.join(slug).display()
            );
        }
    }
    for slug in expected_slugs {
        assert!(!claude_cmds.join(format!("{slug}.md")).exists());
    }
    for np in &native_paths {
        assert!(!np.exists(), "expected rollback to remove {}", np.display());
    }
    for (path, expected_content) in &user_files {
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            *expected_content,
            "user file {} must remain untouched after sync + rollback",
            path.display()
        );
    }
}

#[test]
fn custom_client_override_validation_and_multi_client_sync() {
    let tmp = TempDir::new().unwrap();
    let (roots, _, _, _, _, _, _, clients_dir) = isolated_roots(tmp.path());
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
    let wf = create_sample_workflow(&core);

    let custom_skills = clients_dir.join("gpt-custom").join("skills");
    let custom_rule = clients_dir.join("gpt-custom").join("RULES.md");
    std::fs::create_dir_all(&custom_skills).unwrap();

    let gpt = core
        .create_custom_client(UpsertCustomClientRequest {
            name: "ChatGPT Desktop".to_string(),
            rule_file_path: Some(custom_rule.to_string_lossy().into()),
            rule_format: Some("markdown_managed".to_string()),
            skills_dir: Some(custom_skills.to_string_lossy().into()),
            ..Default::default()
        })
        .unwrap();

    // Override `t3` paths cleanly, then reject duplicate override for same builtin
    let t3_rule = clients_dir.join("custom-t3").join("T3_INSTRUCTIONS.md");
    let t3_skills = clients_dir.join("custom-t3").join("skills");
    std::fs::create_dir_all(&t3_skills).unwrap();
    core.create_custom_client(UpsertCustomClientRequest {
        name: "T3 Override".to_string(),
        override_builtin_id: Some("t3".to_string()),
        rule_file_path: Some(t3_rule.to_string_lossy().into()),
        rule_format: Some("markdown_managed".to_string()),
        skills_dir: Some(t3_skills.to_string_lossy().into()),
        ..Default::default()
    })
    .unwrap();

    let dup = core.create_custom_client(UpsertCustomClientRequest {
        name: "T3 Conflict".to_string(),
        override_builtin_id: Some("t3".to_string()),
        ..Default::default()
    });
    assert!(matches!(dup, Err(ref e) if e.kind() == ErrorKind::Conflict));

    let res = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec![gpt.id.clone(), "t3".to_string()],
                dry_run: false,
                register_mcp: Some(false),
                command_path: None,
            },
        )
        .unwrap();
    assert!(res.clients.iter().all(|c| c.status == "applied"));
    assert!(custom_rule.is_file());
    assert!(custom_skills.join("workflow").join("SKILL.md").is_file());
    assert!(t3_rule.is_file());
    assert!(t3_skills.join("workflow").join("SKILL.md").is_file());
}

#[test]
fn sync_wf_skill_router_guards_self_recursion_and_clear_all_preserves_wf_skill_and_mcp() {
    let tmp = TempDir::new().unwrap();
    let (roots, gemini_root, codex_home, claude_home, t3_dir, _, _) = {
        let (r, g, c, cl, _, _, t3, _) = isolated_roots(tmp.path());
        (r, g, c, cl, t3, (), ())
    };
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    // Seed an existing user skill + user rule
    let user_skill_dir = codex_home.join("skills").join("omarchy-make-plugin");
    std::fs::create_dir_all(&user_skill_dir).unwrap();
    std::fs::write(
        user_skill_dir.join("SKILL.md"),
        "---\nname: omarchy-make-plugin\ndescription: Build an Omarchy shell plugin in QML\n---\n# Omarchy Plugin\n",
    )
    .unwrap();
    std::fs::write(
        codex_home.join("AGENTS.md"),
        "# My Personal Codex Rules\n\n- Keep things simple.\n",
    )
    .unwrap();
    std::fs::write(
        gemini_root.join("GEMINI.md"),
        "# My Personal Gemini Rules\n",
    )
    .unwrap();

    // 1. Sync /wf-skill router independently (antigravity + codex + claude)
    let router_sync = core
        .sync_wf_skill_router(wp_core::dto::intelligence::SyncWfSkillRouterRequest {
            client_ids: vec![
                "antigravity".to_string(),
                "codex".to_string(),
                "claude".to_string(),
            ],
            dry_run: false,
            command_path: Some("/usr/local/bin/wp-mcp".to_string()),
        })
        .unwrap();
    assert!(!router_sync.backup_id.is_empty());
    assert!(gemini_root
        .join("config")
        .join("skills")
        .join("wf-skill")
        .join("SKILL.md")
        .is_file());
    assert!(gemini_root.join("config").join("mcp_config.json").is_file());
    assert!(t3_dir
        .join("skills")
        .join("wf-skill")
        .join("SKILL.md")
        .is_file());
    assert!(codex_home
        .join("skills")
        .join("wf-skill")
        .join("SKILL.md")
        .is_file());
    assert!(codex_home.join("config.toml").is_file());
    assert!(claude_home.join("commands").join("wf-skill.md").is_file());

    let status = core.get_wf_skill_router_status().unwrap();
    let ag_status = status
        .clients
        .iter()
        .find(|c| c.client_id == "antigravity")
        .unwrap();
    assert!(ag_status.command_installed);
    assert!(ag_status.mcp_registered);

    // 2. collect_routable_skills MUST exclude /wf-skill and /workflow (self-recursion guard)
    let cands = core.collect_routable_skills(true).unwrap();
    assert!(cands.iter().any(|c| c.slug == "omarchy-make-plugin"));
    assert!(!cands.iter().any(|c| c.slug == "wf-skill"));
    assert!(!cands.iter().any(|c| c.slug == "workflow"));

    // 3. Create & sync a workflow, then clear_all_workflows -> removes workflow artifacts & DB rows
    // while keeping user rules, user skills, /wf-skill, and MCP configs intact!
    let wf = create_sample_workflow(&core);
    core.sync_workflow(
        &wf.id,
        SyncWorkflowRequest {
            client_ids: vec![
                "antigravity".to_string(),
                "codex".to_string(),
                "claude".to_string(),
                "t3".to_string(),
            ],
            dry_run: false,
            register_mcp: Some(true),
            command_path: Some("/usr/local/bin/wp-mcp".to_string()),
        },
    )
    .unwrap();
    assert!(codex_home
        .join("skills")
        .join("workflow")
        .join("SKILL.md")
        .is_file());
    assert!(codex_home
        .join("skills")
        .join(&wf.command_slug)
        .join("SKILL.md")
        .is_file());

    let cleared = core.clear_all_workflows().unwrap();
    assert_eq!(cleared.deleted_workflows, 1);
    assert!(core.list_workflows(None).unwrap().is_empty());

    // Workflow artifacts removed
    assert!(!codex_home.join("skills").join("workflow").exists());
    assert!(!codex_home.join("skills").join(&wf.command_slug).exists());
    assert!(!claude_home.join("commands").join("workflow.md").exists());
    assert!(!t3_dir.join("work-platform-rules.md").exists());

    // User rules, /wf-skill, and MCP configs preserved
    let codex_agents = std::fs::read_to_string(codex_home.join("AGENTS.md")).unwrap();
    assert!(codex_agents.contains("My Personal Codex Rules"));
    assert!(!codex_agents.contains("WORK_PLATFORM:MANAGED"));
    assert!(codex_home
        .join("skills")
        .join("wf-skill")
        .join("SKILL.md")
        .is_file());
    assert!(gemini_root
        .join("config")
        .join("skills")
        .join("wf-skill")
        .join("SKILL.md")
        .is_file());
    assert!(gemini_root.join("config").join("mcp_config.json").is_file());
    assert!(codex_home.join("config.toml").is_file());
}

#[test]
fn codex_sync_registers_ascii_roles_in_config_toml_and_cleans_on_clear_all() {
    let tmp = TempDir::new().unwrap();
    let codex_home = tmp.path().join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::write(
        codex_home.join("config.toml"),
        "# Keep comment\n[agents]\nmax_threads = 4\n\n[agents.user_helper]\ndescription = \"Custom\"\nconfig_file = \"agents/user_helper.toml\"\n",
    )
    .unwrap();

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        codex_home: Some(codex_home.to_string_lossy().into_owned()),
        ..ClientRootsConfig::isolated_empty()
    };
    let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();

    let wf = core
        .create_workflow(CreateWorkflowRequest {
            name: "中文全栈开发流程".to_string(),
            description: "测试中文名称自动转 ASCII 角色".to_string(),
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                model_id: "gpt-5.4".to_string(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
                responsibility: "统筹任务".to_string(),
            },
            subagents: vec![
                WorkflowSubagentInput {
                    id: None,
                    sort_order: Some(1),
                    name: "只读审核".to_string(),
                    responsibility: "只读检查".to_string(),
                    is_readonly: true,
                    client_id: "codex".to_string(),
                    model_id: "gpt-5.4".to_string(),
                    reasoning_effort: "xhigh".to_string(),
                    custom_params: String::new(),
                },
                WorkflowSubagentInput {
                    id: None,
                    sort_order: Some(2),
                    name: "代码实现".to_string(),
                    responsibility: "写代码".to_string(),
                    is_readonly: false,
                    client_id: "codex".to_string(),
                    model_id: "gpt-5.4".to_string(),
                    reasoning_effort: "high".to_string(),
                    custom_params: String::new(),
                },
            ],
            execution_rules: "先审查后合并".to_string(),
            bound_project_ids: Vec::new(),
        })
        .unwrap();

    let sync_res = core
        .sync_workflow(
            &wf.id,
            SyncWorkflowRequest {
                client_ids: vec!["codex".to_string()],
                dry_run: false,
                register_mcp: Some(true),
                command_path: Some("/usr/local/bin/wp-mcp".to_string()),
            },
        )
        .unwrap();
    assert_eq!(sync_res.clients.len(), 1);
    assert_eq!(sync_res.clients[0].native_agent_paths.len(), 2);

    let role1 = wp_core::sync::codex_agents::codex_subagent_role_name(&wf, &wf.subagents[0]);
    let role2 = wp_core::sync::codex_agents::codex_subagent_role_name(&wf, &wf.subagents[1]);
    assert!(role1.is_ascii());
    assert!(role2.is_ascii());
    assert!(codex_home
        .join("agents")
        .join(format!("{role1}.toml"))
        .is_file());
    assert!(codex_home
        .join("agents")
        .join(format!("{role2}.toml"))
        .is_file());

    let cfg_text = std::fs::read_to_string(codex_home.join("config.toml")).unwrap();
    assert!(cfg_text.contains("# Keep comment"));
    assert!(cfg_text.contains("[agents.user_helper]"));
    assert!(cfg_text.contains(&format!("[agents.{role1}]")));
    assert!(cfg_text.contains(&format!("config_file = \"agents/{role1}.toml\"")));
    assert!(cfg_text.contains(&format!("[agents.{role2}]")));
    assert!(cfg_text.contains("[mcp_servers.work-platform]"));

    let settings = core.get_codex_subagent_settings().unwrap();
    assert!(settings.enabled);
    assert_eq!(settings.max_concurrent_threads_per_session, 4);
    assert!(settings
        .registered_roles
        .iter()
        .any(|r| r.name == role1 && r.sandbox_mode == "read-only" && r.file_exists));
    assert!(settings
        .registered_roles
        .iter()
        .any(|r| r.name == role2 && r.sandbox_mode == "workspace-write" && r.file_exists));

    // Update global settings via WpCore
    let updated = core
        .update_codex_subagent_settings(
            wp_core::dto::workflows::UpdateCodexSubagentSettingsRequest {
                enabled: Some(true),
                max_concurrent_threads_per_session: Some(10),
                default_subagent_model: Some("gpt-5.4-mini".to_string()),
                default_subagent_reasoning_effort: Some("medium".to_string()),
                interrupt_message: Some(false),
            },
        )
        .unwrap();
    assert_eq!(updated.max_concurrent_threads_per_session, 10);
    assert_eq!(updated.default_subagent_model, "gpt-5.4-mini");
    assert_eq!(updated.default_subagent_reasoning_effort, "medium");
    assert!(!updated.interrupt_message);

    // Clear all workflows removes managed `[agents.wf-*]` but keeps `user_helper`
    core.clear_all_workflows().unwrap();
    let cfg_after = std::fs::read_to_string(codex_home.join("config.toml")).unwrap();
    assert!(cfg_after.contains("[agents.user_helper]"));
    assert!(!cfg_after.contains(&role1));
    assert!(!cfg_after.contains(&role2));
}
