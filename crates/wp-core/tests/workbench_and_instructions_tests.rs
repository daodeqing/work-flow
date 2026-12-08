use chrono::{Duration, Utc};
use rusqlite::Connection;
use tempfile::TempDir;
use wp_core::config::{AppConfig, ClientRootsConfig};
use wp_core::dto::common::ClientSource;
use wp_core::dto::projects::{DiscoverProjectsQuery, ImportProjectsRequest};
use wp_core::dto::sessions::IndexSessionsRequest;
use wp_core::dto::sync::{CreatePromptPresetRequest, SyncApplyRequest, UpdateGlobalRulesRequest};
use wp_core::dto::workbench::{
    BatchDeleteSkillItem, BatchDeleteSkillsRequest, DeleteWorkbenchSkillQuery, ExtraSkillFileInput,
    InstructionSyncStrategy, InstructionWriteMode, SkillScopeKind, SkillWorkbenchDetailQuery,
    SkillWorkbenchListQuery, SyncInstructionsRequest, SyncWorkbenchSkillRequest,
    UpdateClientInstructionRequest, UpsertWorkbenchSkillRequest,
};
use wp_core::{ErrorKind, WpCore};

#[test]
fn skill_workbench_unified_and_per_client_crud_sync_readonly_and_backups() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let agents_skills = clients.join(".agents").join("skills");
    let claude_home = clients.join(".claude");
    let t3_dir = clients.join("t3_root");
    let cindy_home = clients.join("Cindy").join("codex-home");

    // 1. Seed Antigravity user skill + read-only plugin skills (direct & nested)
    let ag_user_skill = gemini_root
        .join("config")
        .join("skills")
        .join("paper-writer");
    std::fs::create_dir_all(ag_user_skill.join("references")).unwrap();
    std::fs::write(
        ag_user_skill.join("SKILL.md"),
        "---\nname: paper-writer\ndescription: >-\n  Academic paper workflow\n---\n\n# Steps\nWrite clearly.\n",
    )
    .unwrap();
    std::fs::write(
        ag_user_skill.join("references").join("style.md"),
        "# Style Guide\n",
    )
    .unwrap();

    let ag_plugin_direct = gemini_root
        .join("config")
        .join("plugins")
        .join("android-cli-plugin")
        .join("skills");
    std::fs::create_dir_all(&ag_plugin_direct).unwrap();
    std::fs::write(
        ag_plugin_direct.join("SKILL.md"),
        "---\nname: android-cli\ndescription: Android plugin root skill\n---\nPlugin body\n",
    )
    .unwrap();
    let ag_plugin_nested = ag_plugin_direct.join("compose-preview");
    std::fs::create_dir_all(&ag_plugin_nested).unwrap();
    std::fs::write(
        ag_plugin_nested.join("SKILL.md"),
        "---\nname: compose-preview\ndescription: Compose preview skill\n---\nCompose body\n",
    )
    .unwrap();

    // 2. Seed Codex builtin (.system) skill + shared ~/.agents/skills skill
    let codex_builtin = codex_home
        .join("skills")
        .join(".system")
        .join("skill-creator");
    std::fs::create_dir_all(codex_builtin.join("scripts")).unwrap();
    std::fs::write(
        codex_home
            .join("skills")
            .join(".system")
            .join(".codex-system-skills.marker"),
        "",
    )
    .unwrap();
    std::fs::write(
        codex_builtin.join("SKILL.md"),
        "---\nname: skill-creator\ndescription: Official builtin skill creator\n---\nBuiltin steps\n",
    )
    .unwrap();
    std::fs::write(
        codex_builtin.join("scripts").join("init.py"),
        "print('ok')\n",
    )
    .unwrap();

    let shared_anim = agents_skills.join("motion-craft");
    std::fs::create_dir_all(&shared_anim).unwrap();
    std::fs::write(
        shared_anim.join("SKILL.md"),
        "---\nname: motion-craft\ndescription: Shared animation skill\n---\nAnimate smoothly.\n",
    )
    .unwrap();

    // 3. Seed Claude skill + Cindy noise skill (Cindy MUST NOT appear in 4-client workbench!)
    let claude_skill = claude_home.join("skills").join("motion-craft");
    std::fs::create_dir_all(&claude_skill).unwrap();
    std::fs::write(
        claude_skill.join("SKILL.md"),
        "---\nname: motion-craft\ndescription: Shared animation skill\n---\nAnimate smoothly.\n",
    )
    .unwrap();

    let cindy_noise = cindy_home.join("skills").join("cindy-secret-noise");
    std::fs::create_dir_all(&cindy_noise).unwrap();
    std::fs::write(
        cindy_noise.join("SKILL.md"),
        "---\nname: cindy-secret-noise\ndescription: Legacy Cindy skill\n---\nNoise\n",
    )
    .unwrap();

    let cfg = AppConfig {
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            agents_skills_dir: Some(agents_skills.to_string_lossy().into_owned()),
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            cindy_home: Some(cindy_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();

    // List workbench skills: deduplicated by slug, zero Cindy noise!
    let wb = core
        .list_workbench_skills(SkillWorkbenchListQuery::default())
        .unwrap();
    assert!(
        !wb.skills.iter().any(|s| s.slug.contains("cindy")),
        "Cindy must never appear in 4-client workbench"
    );
    assert_eq!(wb.client_counts.get("antigravity"), Some(&3));
    assert_eq!(wb.client_counts.get("codex"), Some(&2));
    assert_eq!(wb.client_counts.get("claude"), Some(&1));
    assert_eq!(wb.client_counts.get("t3"), Some(&0));

    // Check deduplicated `motion-craft` across Codex (.agents/skills) & Claude
    let motion = wb.skills.iter().find(|s| s.slug == "motion-craft").unwrap();
    assert_eq!(
        motion.installed_clients,
        vec![ClientSource::Codex, ClientSource::Claude]
    );
    assert!(motion.shared_agents_dir);
    assert!(!motion.readonly);

    // Check read-only plugin & builtin skills
    let android_cli = wb.skills.iter().find(|s| s.slug == "android-cli").unwrap();
    assert!(android_cli.readonly);
    assert_eq!(android_cli.locations[0].scope, SkillScopeKind::Plugin);

    let builtin_sc = wb
        .skills
        .iter()
        .find(|s| s.slug == "skill-creator")
        .unwrap();
    assert!(builtin_sc.readonly);
    assert_eq!(builtin_sc.locations[0].scope, SkillScopeKind::Builtin);
    assert_eq!(builtin_sc.subfiles, vec!["scripts/init.py".to_string()]);

    // Detail inspection
    let detail = core
        .get_workbench_skill_detail("paper-writer", SkillWorkbenchDetailQuery::default())
        .unwrap();
    assert!(detail.frontmatter_valid);
    assert_eq!(detail.description, "Academic paper workflow");
    assert!(detail.body_markdown.contains("# Steps"));
    assert_eq!(detail.subfiles.len(), 1);
    assert_eq!(detail.subfiles[0].rel_path, "references/style.md");
    assert_eq!(
        detail.subfiles[0].content.as_deref(),
        Some("# Style Guide\n")
    );

    // Sync a read-only builtin skill (`skill-creator`) to Claude & T3!
    let sync_res = core
        .sync_workbench_skill(
            "skill-creator",
            SyncWorkbenchSkillRequest {
                source_client: Some(ClientSource::Codex),
                target_clients: vec![ClientSource::Claude, ClientSource::T3],
            },
        )
        .unwrap();
    assert_eq!(sync_res.written_paths.len(), 2);
    assert!(claude_home
        .join("skills")
        .join("skill-creator")
        .join("scripts")
        .join("init.py")
        .is_file());
    assert!(t3_dir
        .join("skills")
        .join("skill-creator")
        .join("SKILL.md")
        .is_file());

    // Refuse deleting read-only builtin copy from Codex, while allowing deleting user copy from Claude!
    let ro_del_err = core
        .delete_workbench_skill(
            "skill-creator",
            DeleteWorkbenchSkillQuery {
                clients: Some("codex".to_string()),
                all: None,
            },
        )
        .unwrap_err();
    assert_eq!(ro_del_err.kind(), ErrorKind::PathSafety);
    assert!(codex_builtin.join("SKILL.md").is_file());

    let user_del_ok = core
        .delete_workbench_skill(
            "skill-creator",
            DeleteWorkbenchSkillQuery {
                clients: Some("claude".to_string()),
                all: None,
            },
        )
        .unwrap();
    assert!(user_del_ok.backup_path.is_some());
    assert!(Path::new(user_del_ok.backup_path.as_ref().unwrap()).is_dir());
    assert!(!claude_home.join("skills").join("skill-creator").exists());
    assert!(t3_dir
        .join("skills")
        .join("skill-creator")
        .join("SKILL.md")
        .is_file());

    // Create brand-new official SKILL.md across Antigravity + Codex + Claude + T3
    let created = core
        .upsert_workbench_skill(UpsertWorkbenchSkillRequest {
            slug: "api-smoke-runner".to_string(),
            name: "api-smoke-runner".to_string(),
            description: "Run deterministic API smoke checks before release.".to_string(),
            body_markdown: "# API Smoke Runner\n\n1. Run `./scripts/smoke.sh`.\n".to_string(),
            target_clients: vec![
                ClientSource::Antigravity,
                ClientSource::Codex,
                ClientSource::Claude,
                ClientSource::T3,
            ],
            extra_files: vec![ExtraSkillFileInput {
                rel_path: "scripts/smoke.sh".to_string(),
                content: "#!/usr/bin/env bash\necho ok\n".to_string(),
            }],
        })
        .unwrap();
    assert_eq!(created.written_paths.len(), 4);
    assert!(created.backup_path.is_none()); // brand new, nothing overwritten yet
    let created_md = std::fs::read_to_string(
        codex_home
            .join("skills")
            .join("api-smoke-runner")
            .join("SKILL.md"),
    )
    .unwrap();
    assert!(created_md.starts_with(
        "---\nname: api-smoke-runner\ndescription: >-\n  Run deterministic API smoke checks"
    ));

    // Updating existing skill MUST create a timestamped backup under <data_dir>/backups/skills/
    let updated = core
        .upsert_workbench_skill(UpsertWorkbenchSkillRequest {
            slug: "api-smoke-runner".to_string(),
            name: "api-smoke-runner".to_string(),
            description: "Updated smoke runner trigger description.".to_string(),
            body_markdown: "# Updated Steps\n".to_string(),
            target_clients: vec![ClientSource::Codex],
            extra_files: vec![],
        })
        .unwrap();
    assert!(
        updated.backup_path.is_some(),
        "overwriting existing SKILL.md must create a timestamped backup"
    );
    // Companion script must still be preserved on update!
    assert!(codex_home
        .join("skills")
        .join("api-smoke-runner")
        .join("scripts")
        .join("smoke.sh")
        .is_file());

    // Path safety & Windows reserved slug checks
    assert_eq!(
        core.upsert_workbench_skill(UpsertWorkbenchSkillRequest {
            slug: "../escape".to_string(),
            name: "escape".to_string(),
            description: "bad".to_string(),
            body_markdown: "bad".to_string(),
            target_clients: vec![ClientSource::Codex],
            extra_files: vec![],
        })
        .unwrap_err()
        .kind(),
        ErrorKind::PathSafety
    );
    assert_eq!(
        core.upsert_workbench_skill(UpsertWorkbenchSkillRequest {
            slug: "con".to_string(),
            name: "con".to_string(),
            description: "reserved".to_string(),
            body_markdown: "bad".to_string(),
            target_clients: vec![ClientSource::Codex],
            extra_files: vec![],
        })
        .unwrap_err()
        .kind(),
        ErrorKind::Validation
    );
    assert_eq!(
        core.upsert_workbench_skill(UpsertWorkbenchSkillRequest {
            slug: "safe-skill".to_string(),
            name: "safe-skill".to_string(),
            description: "good".to_string(),
            body_markdown: "good".to_string(),
            target_clients: vec![ClientSource::Codex],
            extra_files: vec![ExtraSkillFileInput {
                rel_path: "outside/evil.sh".to_string(),
                content: "nope".to_string(),
            }],
        })
        .unwrap_err()
        .kind(),
        ErrorKind::PathSafety
    );
}

use std::path::Path;

#[test]
fn live_personal_instructions_preserve_handwritten_agents_md_strip_boilerplate_and_sync_with_backups(
) {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let claude_home = clients.join(".claude");
    std::fs::create_dir_all(&gemini_root).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::create_dir_all(&claude_home).unwrap();

    // Realistic ChatGPT/Codex AGENTS.md with handwritten rules + empty SSOT managed boilerplate
    let handwritten = "需要构建工具时，优先在 D:\\tools 寻找。\n默认用最简单的方式解释。\n\n1. 严禁污染项目源码目录。";
    let empty_boilerplate = "<!-- WORK_PLATFORM:MANAGED:START scope=\"global_rules\" version=\"1\" -->\n# Global Rules (SSOT)\n\n<!-- Promoted and authored global rules appear below -->\n<!-- WORK_PLATFORM:MANAGED:END -->\n";
    std::fs::write(
        codex_home.join("AGENTS.md"),
        format!("{handwritten}\n\n{empty_boilerplate}"),
    )
    .unwrap();

    // Antigravity GEMINI.md & Claude CLAUDE.md have ONLY empty boilerplate (like real host!)
    std::fs::write(gemini_root.join("GEMINI.md"), empty_boilerplate).unwrap();
    std::fs::write(claude_home.join("CLAUDE.md"), empty_boilerplate).unwrap();

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
        codex_home: Some(codex_home.to_string_lossy().into_owned()),
        claude_home: Some(claude_home.to_string_lossy().into_owned()),
        ..ClientRootsConfig::isolated_empty()
    };
    let core = WpCore::open_with_roots(&data_dir, roots).unwrap();
    core.create_prompt_preset(CreatePromptPresetRequest {
        name: "Strict Rust".to_string(),
        category: Some("coding".to_string()),
        content: "Zero warnings in clippy.".to_string(),
        enabled: Some(true),
        target_clients: None,
    })
    .unwrap();

    // 1. GET overview surfaces full handwritten AGENTS.md and strips ugly empty comments on GEMINI/CLAUDE
    let overview = core.get_instructions_overview().unwrap();
    assert_eq!(overview.clients.len(), 4);
    assert_eq!(overview.shared_prompts.len(), 1);

    let codex_dto = overview
        .clients
        .iter()
        .find(|c| c.client == ClientSource::Codex)
        .unwrap();
    assert!(codex_dto.exists);
    assert!(codex_dto
        .raw_content
        .contains("WORK_PLATFORM:MANAGED:START"));
    assert_eq!(codex_dto.user_content, handwritten);
    assert_eq!(codex_dto.managed_content, None);
    assert!(codex_dto.char_count > 20);
    assert_eq!(codex_dto.line_count, 4);

    let gemini_dto = overview
        .clients
        .iter()
        .find(|c| c.client == ClientSource::Antigravity)
        .unwrap();
    assert!(gemini_dto.exists);
    assert_eq!(gemini_dto.user_content, "");
    assert_eq!(gemini_dto.managed_content, None);
    assert_eq!(gemini_dto.char_count, 0);
    assert_eq!(gemini_dto.line_count, 0);

    let t3_dto = overview
        .clients
        .iter()
        .find(|c| c.client == ClientSource::T3)
        .unwrap();
    assert!(!t3_dto.exists);
    assert!(t3_dto.file_path.ends_with("T3_INSTRUCTIONS.md"));

    // 2. Apply real non-empty managed rules to Claude, then sync Codex AGENTS.md -> Claude + Antigravity + T3
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "# Global Rules (SSOT)\n\n- Always run cargo fmt.\n".to_string(),
    })
    .unwrap();
    core.sync_apply(SyncApplyRequest::default()).unwrap();

    let sync_resp = core
        .sync_client_instructions(SyncInstructionsRequest {
            source_client: Some(ClientSource::Codex),
            content: None,
            target_clients: vec![
                ClientSource::Antigravity,
                ClientSource::Claude,
                ClientSource::T3,
            ],
            strategy: InstructionSyncStrategy::ReplaceUserSection,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(sync_resp.updated.len(), 3);
    assert!(!sync_resp.backup_paths.is_empty());
    assert!(data_dir.join("backups").join("instructions").is_dir());

    // Claude has BOTH the synced Codex user instructions AND its preserved managed block!
    let claude_after = std::fs::read_to_string(claude_home.join("CLAUDE.md")).unwrap();
    assert!(claude_after.contains("需要构建工具时"));
    assert!(claude_after.contains("Always run cargo fmt."));
    assert!(claude_after.contains("Strict Rust"));

    // T3 parent directories were created automatically at default <data_dir>/exports/t3/T3_INSTRUCTIONS.md
    let t3_file = data_dir
        .join("exports")
        .join("t3")
        .join("T3_INSTRUCTIONS.md");
    assert!(t3_file.is_file());
    assert!(std::fs::read_to_string(&t3_file)
        .unwrap()
        .contains("需要构建工具时"));

    // 3. Direct PUT update with backup & append strategy
    let updated_codex = core
        .update_client_instruction(
            ClientSource::Codex,
            UpdateClientInstructionRequest {
                content: format!("{handwritten}\n2. 新增规则：保持简洁。"),
                mode: InstructionWriteMode::UserPreserveManaged,
            },
        )
        .unwrap();
    assert!(updated_codex.user_content.contains("新增规则：保持简洁"));

    let append_resp = core
        .sync_client_instructions(SyncInstructionsRequest {
            source_client: None,
            content: Some("补充跨端规范：禁止硬编码密钥。".to_string()),
            target_clients: vec![ClientSource::Antigravity],
            strategy: InstructionSyncStrategy::Append,
            ..Default::default()
        })
        .unwrap();
    assert!(append_resp.updated[0]
        .user_content
        .contains("需要构建工具时"));
    assert!(append_resp.updated[0]
        .user_content
        .contains("补充跨端规范：禁止硬编码密钥。"));
}

#[test]
fn accurate_14d_session_trends_eliminate_fake_today_spikes_and_filter_cindy_by_default() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let gemini_root = clients.join(".gemini");
    let ag_root = gemini_root.join("antigravity");
    let codex_home = clients.join(".codex");
    let claude_home = clients.join(".claude");
    let t3_dir = clients.join("t3");
    let cindy_app = clients.join("Cindy");
    let cindy_codex = cindy_app.join("codex-home");

    let proj_old = tmp.path().join("old-october-project");
    let proj_active = tmp.path().join("active-multi-client");
    let proj_cindy = tmp.path().join("cindy-legacy-only");
    std::fs::create_dir_all(&proj_old).unwrap();
    std::fs::create_dir_all(&proj_active).unwrap();
    std::fs::create_dir_all(&proj_cindy).unwrap();

    let now = Utc::now();
    let day_minus_3 = now - Duration::days(3);
    let day_minus_10 = now - Duration::days(10);
    let day_minus_40 = now - Duration::days(40);

    // 1. Codex rollout files: one 40 days ago (only dated via rollout filename!), one 10 days ago
    let codex_sess_dir = codex_home.join("sessions").join("2026");
    std::fs::create_dir_all(&codex_sess_dir).unwrap();
    let old_fname = format!(
        "rollout-{}-019f0320-528e-7c83-b45d-9e55eace0c18.jsonl",
        day_minus_40.format("%Y-%m-%dT%H-%M-%S")
    );
    std::fs::write(
        codex_sess_dir.join(&old_fname),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "type": "session_meta",
                "payload": { "id": "old-oct-1", "cwd": proj_old.to_string_lossy() }
            }),
            serde_json::json!({
                "type": "response_item",
                "payload": { "role": "user", "content": [{ "type": "input_text", "text": "Old October task" }] }
            })
        ),
    )
    .unwrap();

    let ten_days_fname = format!(
        "rollout-{}-01a199f6-6113-7d31-b7dc-8f25eeb4a3a2.jsonl",
        day_minus_10.format("%Y-%m-%dT%H-%M-%S")
    );
    std::fs::write(
        codex_sess_dir.join(&ten_days_fname),
        format!(
            "{}\n{}\n",
            serde_json::json!({
                "timestamp": day_minus_10.to_rfc3339(),
                "type": "session_meta",
                "payload": { "id": "cx-10d", "cwd": proj_active.to_string_lossy() }
            }),
            serde_json::json!({
                "timestamp": day_minus_10.to_rfc3339(),
                "type": "response_item",
                "payload": { "role": "user", "content": [{ "type": "input_text", "text": "Codex 10d chat" }] }
            })
        ),
    )
    .unwrap();

    // 2. Antigravity DB session 3 days ago
    std::fs::create_dir_all(&ag_root).unwrap();
    {
        let conn = Connection::open(ag_root.join("conversation_summaries.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                preview TEXT NOT NULL DEFAULT '',
                step_count INTEGER NOT NULL DEFAULT 1,
                last_modified_time TEXT NOT NULL DEFAULT '',
                workspace_uris TEXT NOT NULL DEFAULT '',
                project_id TEXT NOT NULL DEFAULT '',
                parent_conversation_id TEXT NOT NULL DEFAULT ''
            );",
        )
        .unwrap();
        let uri = format!(
            "[\"file:///{}\"]",
            proj_active
                .to_string_lossy()
                .replace('\\', "/")
                .replace(':', "%3A")
        );
        conn.execute(
            "INSERT INTO conversation_summaries VALUES ('ag-3d', 'AG 3d chat', 'preview', 4, ?1, ?2, '', '')",
            (day_minus_3.to_rfc3339().replace('T', " "), uri),
        )
        .unwrap();
    }

    // 3. Claude session today
    let claude_bucket = claude_home.join("projects").join("active");
    std::fs::create_dir_all(&claude_bucket).unwrap();
    std::fs::write(
        claude_bucket.join("cl-today.jsonl"),
        format!(
            "{}\n",
            serde_json::json!({
                "type": "user",
                "cwd": proj_active.to_string_lossy(),
                "sessionId": "cl-today-1",
                "timestamp": now.to_rfc3339(),
                "message": { "content": "Claude chat today" }
            })
        ),
    )
    .unwrap();

    // 4. Cindy noise session today (must be excluded by default when t3_export_dir is configured or include_legacy=false)
    std::fs::create_dir_all(&cindy_codex).unwrap();
    {
        let conn = Connection::open(cindy_app.join("cindy-local-v1.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, title TEXT NOT NULL, working_dir TEXT, updated_at INTEGER NOT NULL, created_at INTEGER NOT NULL);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions VALUES ('cd-1', 'Cindy noise', ?1, ?2, ?2)",
            (
                proj_cindy.to_string_lossy().as_ref(),
                now.timestamp_millis(),
            ),
        )
        .unwrap();
    }

    std::fs::create_dir_all(&t3_dir).unwrap();
    let cfg = AppConfig {
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            antigravity_root: Some(ag_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            cindy_home: Some(cindy_codex.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();

    // 4-client discovery (`include_legacy: Some(false)`) scans ONLY 4 primary clients (excludes proj_cindy!)
    let disc = core
        .discover_client_projects_query(DiscoverProjectsQuery {
            include_legacy: Some(false),
        })
        .unwrap();
    assert_eq!(disc.total_discovered, 2);
    assert!(!disc.projects.iter().any(|p| p.name == "cindy-legacy-only"));
    assert_eq!(disc.scanned_clients.len(), 4);

    // Explicit include_legacy=true includes Cindy
    let disc_legacy = core
        .discover_client_projects_query(DiscoverProjectsQuery {
            include_legacy: Some(true),
        })
        .unwrap();
    assert_eq!(disc_legacy.total_discovered, 3);

    // Old 40-day project discovered via rollout filename MUST have 0 activity across all 14d & 7d!
    let old_disc = disc
        .projects
        .iter()
        .find(|p| p.name == "old-october-project")
        .unwrap();
    assert_eq!(old_disc.recent_activity_7d, vec![0; 7]);
    assert_eq!(old_disc.recent_activity_14d, vec![0; 14]);

    // Import only the 2 primary-client projects TODAY -> old project MUST STILL have 0 on today (no fake import spike!)
    let imp = core
        .import_discovered_projects(ImportProjectsRequest {
            import_all_new: false,
            default_status: None,
            items: disc
                .projects
                .iter()
                .map(|p| wp_core::dto::projects::ImportProjectItem {
                    root_path: p.root_path.clone(),
                    name: None,
                    status: None,
                    description: None,
                    next_action: None,
                })
                .collect(),
        })
        .unwrap();
    assert_eq!(imp.imported.len(), 2);
    let old_imported = imp
        .imported
        .iter()
        .find(|p| p.name == "old-october-project")
        .unwrap();
    assert_eq!(
        old_imported.recent_activity_7d,
        vec![0; 7],
        "imported old project must not have a fake today status spike!"
    );
    assert_eq!(old_imported.recent_activity_14d, vec![0; 14]);

    // Index sessions today -> old session MUST STILL NOT bucket into `indexed_at` (today)!
    core.index_sessions(IndexSessionsRequest {
        clients: Some(vec![
            ClientSource::Antigravity,
            ClientSource::Codex,
            ClientSource::Claude,
        ]),
        ..Default::default()
    })
    .unwrap();

    let old_resolved = core.resolve_project(&old_imported.id).unwrap();
    assert_eq!(old_resolved.recent_activity_7d, vec![0; 7]);
    assert_eq!(old_resolved.recent_activity_14d, vec![0; 14]);

    // Global analytics: zero fake status_changes spike today, and accurate 14d daily_client_chats (no double-count!)
    let ga = core.global_analytics_enriched(Some(14)).unwrap();
    assert_eq!(ga.daily_client_chats.len(), 14);
    let today_activity = ga.activity_over_time.last().unwrap();
    assert_eq!(
        today_activity.status_changes, 0,
        "importing discovered projects must not inflate global status_changes today"
    );

    // Day -10 (idx 3): codex = 1; Day -3 (idx 10): antigravity = 1; Today (idx 13): claude = 1
    assert_eq!(ga.daily_client_chats[3].codex, 1);
    assert_eq!(ga.daily_client_chats[3].total, 1);
    assert_eq!(ga.daily_client_chats[10].antigravity, 1);
    assert_eq!(ga.daily_client_chats[10].total, 1);
    assert_eq!(ga.daily_client_chats[13].claude, 1);
    assert_eq!(ga.daily_client_chats[13].codex, 0);
    assert_eq!(ga.daily_client_chats[13].total, 1);

    // 14-day client_activity_14d sessions MUST match the exact sum of daily_client_chats
    let sum_14d = |extract: fn(&wp_core::dto::analytics::DailyClientChatPoint) -> i64| -> u32 {
        ga.daily_client_chats.iter().map(extract).sum::<i64>() as u32
    };
    let find_14d = |cs: ClientSource| {
        ga.client_activity_14d
            .iter()
            .find(|c| c.client_source == cs)
            .unwrap()
    };
    let ag_14d = find_14d(ClientSource::Antigravity);
    let cx_14d = find_14d(ClientSource::Codex);
    let cl_14d = find_14d(ClientSource::Claude);
    let t3_14d = find_14d(ClientSource::T3);
    assert_eq!(ag_14d.sessions, sum_14d(|p| p.antigravity));
    assert_eq!(cx_14d.sessions, sum_14d(|p| p.codex));
    assert_eq!(cl_14d.sessions, sum_14d(|p| p.claude));
    assert_eq!(t3_14d.sessions, sum_14d(|p| p.t3));
    assert_eq!(cx_14d.sessions, 1);
    assert_eq!(cx_14d.total, 1);

    // Recording a 14-day handoff adds to client_activity_14d.handoffs and total
    let active_imported = imp
        .imported
        .iter()
        .find(|p| p.name == "active-multi-client")
        .unwrap();
    core.handoff_update(wp_core::dto::mcp::HandoffUpdateInput {
        project_slug_or_path: active_imported.id.clone(),
        summary_lines: vec![
            "Verified 14d client distribution".to_string(),
            "Matched daily chat series totals".to_string(),
            "Recorded Codex handoff for 14d rollup".to_string(),
        ],
        next_action: Some("Check overview chart".to_string()),
        client_source: ClientSource::Codex.as_str().to_string(),
        decision: None,
        context: None,
    })
    .unwrap();
    let ga_after = core.global_analytics_enriched(Some(14)).unwrap();
    assert!(
        !ga_after
            .dynamic_client_activity_14d
            .iter()
            .any(|c| c.client_id == "cindy" || c.client_id == "cindy_global"),
        "analytics dynamic_client_activity_14d must exclude legacy cindy by default"
    );
    let codex_14d = ga_after
        .client_activity_14d
        .iter()
        .find(|c| c.client_source == ClientSource::Codex)
        .unwrap();
    assert_eq!(codex_14d.sessions, 1);
    assert_eq!(codex_14d.handoffs, 1);
    assert_eq!(codex_14d.total, 2);

    // Delete imported old project -> removes Hub tracking, backs up Hub project dir, NEVER deletes real repo!
    core.delete_project(&old_imported.id).unwrap();
    assert!(
        proj_old.is_dir(),
        "deleting a tracked project must never touch the user's real local_path folder"
    );
    assert!(data_dir.join("backups").join("projects").is_dir());
    assert_eq!(
        core.resolve_project(&old_imported.id).unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

fn create_test_dir_junction_or_symlink(link: &Path, target: &Path) {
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

#[test]
fn batch_delete_workbench_skills_protects_readonly_creates_backups_and_materializes_junctions() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let agents_skills = clients.join(".agents").join("skills");
    let claude_home = clients.join(".claude");
    let t3_dir = clients.join("t3_root");

    // 1. Seed Antigravity readonly plugin skill
    let ag_plugin = gemini_root
        .join("config")
        .join("plugins")
        .join("android-cli-plugin")
        .join("skills")
        .join("android-cli");
    std::fs::create_dir_all(&ag_plugin).unwrap();
    std::fs::write(
        ag_plugin.join("SKILL.md"),
        "---\nname: android-cli\ndescription: Readonly plugin skill\n---\nPlugin body\n",
    )
    .unwrap();

    // 2. Seed Codex readonly builtin skills: one pure builtin, one mixed (also user-installed in Claude)
    let codex_builtin = codex_home
        .join("skills")
        .join(".system")
        .join("skill-creator");
    std::fs::create_dir_all(&codex_builtin).unwrap();
    std::fs::write(
        codex_builtin.join("SKILL.md"),
        "---\nname: skill-creator\ndescription: Readonly builtin\n---\nBuiltin\n",
    )
    .unwrap();

    let codex_mixed_ro = codex_home
        .join("skills")
        .join(".system")
        .join("mixed-builtin");
    std::fs::create_dir_all(&codex_mixed_ro).unwrap();
    std::fs::write(
        codex_mixed_ro.join("SKILL.md"),
        "---\nname: mixed-builtin\ndescription: Readonly builtin side\n---\nBuiltin side\n",
    )
    .unwrap();
    let claude_mixed_rw = claude_home.join("skills").join("mixed-builtin");
    std::fs::create_dir_all(&claude_mixed_rw).unwrap();
    std::fs::write(
        claude_mixed_rw.join("SKILL.md"),
        "---\nname: mixed-builtin\ndescription: Writable claude side\n---\nClaude side\n",
    )
    .unwrap();

    // 3. Seed shared .agents/skills/junction-skill with a directory junction in Claude!
    let shared_junction_target = agents_skills.join("junction-skill");
    std::fs::create_dir_all(shared_junction_target.join("scripts")).unwrap();
    std::fs::write(
        shared_junction_target.join("SKILL.md"),
        "---\nname: junction-skill\ndescription: Shared junction skill\n---\nRun script.\n",
    )
    .unwrap();
    std::fs::write(
        shared_junction_target.join("scripts").join("helper.sh"),
        "#!/usr/bin/env bash\necho hi\n",
    )
    .unwrap();
    let claude_junction = claude_home.join("skills").join("junction-skill");
    create_test_dir_junction_or_symlink(&claude_junction, &shared_junction_target);

    let cfg = AppConfig {
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            agents_skills_dir: Some(agents_skills.to_string_lossy().into_owned()),
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();

    // 4. Create two user skills via upsert (creates SSOT + client dirs + DB row)
    core.upsert_workbench_skill(UpsertWorkbenchSkillRequest {
        slug: "alpha-skill".to_string(),
        name: "alpha-skill".to_string(),
        description: "Alpha batch test skill".to_string(),
        body_markdown: "# Alpha\n".to_string(),
        target_clients: vec![ClientSource::Antigravity, ClientSource::Claude],
        extra_files: vec![ExtraSkillFileInput {
            rel_path: "scripts/run.sh".to_string(),
            content: "echo alpha\n".to_string(),
        }],
    })
    .unwrap();

    core.upsert_workbench_skill(UpsertWorkbenchSkillRequest {
        slug: "beta-skill".to_string(),
        name: "beta-skill".to_string(),
        description: "Beta batch test skill".to_string(),
        body_markdown: "# Beta\n".to_string(),
        target_clients: vec![ClientSource::Codex, ClientSource::T3],
        extra_files: vec![],
    })
    .unwrap();

    // A) Empty batch request -> empty response
    let empty_res = core
        .batch_delete_workbench_skills(BatchDeleteSkillsRequest::default())
        .unwrap();
    assert!(empty_res.deleted.is_empty());
    assert!(empty_res.skipped_readonly.is_empty());
    assert!(empty_res.failed.is_empty());
    assert!(empty_res.backup_paths.is_empty());

    // B) Per-client batch delete on Codex removes .agents/skills/junction-skill & beta-skill(codex),
    //    materializes Claude's junction BEFORE deleting target, and preserves Claude + T3 + SSOT!
    let per_client_res = core
        .batch_delete_workbench_skills(BatchDeleteSkillsRequest {
            items: vec![
                BatchDeleteSkillItem {
                    slug: "junction-skill".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
                BatchDeleteSkillItem {
                    slug: "beta-skill".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
                BatchDeleteSkillItem {
                    slug: "skill-creator".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
            ],
        })
        .unwrap();
    assert_eq!(
        per_client_res.deleted,
        vec!["junction-skill".to_string(), "beta-skill".to_string()]
    );
    assert_eq!(
        per_client_res.skipped_readonly,
        vec!["skill-creator".to_string()]
    );
    assert!(per_client_res.failed.is_empty());
    assert_eq!(per_client_res.backup_paths.len(), 2);
    for bp in &per_client_res.backup_paths {
        assert!(Path::new(bp).is_dir());
    }

    // Codex copies deleted, Claude materialized junction & T3 & SSOT intact!
    assert!(!shared_junction_target.exists());
    assert!(claude_junction.join("SKILL.md").is_file());
    assert!(claude_junction.join("scripts").join("helper.sh").is_file());
    let claude_meta = std::fs::symlink_metadata(&claude_junction).unwrap();
    assert!(
        !claude_meta.file_type().is_symlink(),
        "Claude junction should have been materialized into a real directory"
    );
    assert!(!codex_home.join("skills").join("beta-skill").exists());
    assert!(t3_dir
        .join("skills")
        .join("beta-skill")
        .join("SKILL.md")
        .is_file());
    assert!(data_dir
        .join("ssot")
        .join("skills")
        .join("beta-skill")
        .join("SKILL.md")
        .is_file());
    assert!(codex_builtin.join("SKILL.md").is_file());

    // C) Unified batch delete (all: true) across user, readonly, mixed, duplicate, missing, invalid
    let unified_res = core
        .batch_delete_workbench_skills(BatchDeleteSkillsRequest {
            items: vec![
                BatchDeleteSkillItem {
                    slug: "alpha-skill".to_string(),
                    clients: None,
                    all: Some(true),
                },
                BatchDeleteSkillItem {
                    slug: "alpha-skill".to_string(),
                    clients: None,
                    all: Some(true),
                },
                BatchDeleteSkillItem {
                    slug: "mixed-builtin".to_string(),
                    clients: None,
                    all: Some(true),
                },
                BatchDeleteSkillItem {
                    slug: "skill-creator".to_string(),
                    clients: None,
                    all: Some(true),
                },
                BatchDeleteSkillItem {
                    slug: "android-cli".to_string(),
                    clients: None,
                    all: Some(true),
                },
                BatchDeleteSkillItem {
                    slug: "../escape".to_string(),
                    clients: None,
                    all: Some(true),
                },
                BatchDeleteSkillItem {
                    slug: "does-not-exist".to_string(),
                    clients: None,
                    all: Some(true),
                },
                BatchDeleteSkillItem {
                    slug: "beta-skill".to_string(),
                    clients: None,
                    all: None,
                },
            ],
        })
        .unwrap();

    assert_eq!(
        unified_res.deleted,
        vec!["alpha-skill".to_string(), "mixed-builtin".to_string()]
    );
    assert_eq!(
        unified_res.skipped_readonly,
        vec![
            "mixed-builtin".to_string(),
            "skill-creator".to_string(),
            "android-cli".to_string()
        ]
    );
    assert_eq!(unified_res.failed.len(), 3);
    assert_eq!(unified_res.failed[0].slug, "../escape");
    assert_eq!(unified_res.failed[1].slug, "does-not-exist");
    assert_eq!(unified_res.failed[2].slug, "beta-skill");
    assert_eq!(unified_res.backup_paths.len(), 2);

    // Verify alpha-skill removed from clients + SSOT, and backup contains SKILL.md + companion file
    assert!(!gemini_root
        .join("config")
        .join("skills")
        .join("alpha-skill")
        .exists());
    assert!(!claude_home.join("skills").join("alpha-skill").exists());
    assert!(!data_dir
        .join("ssot")
        .join("skills")
        .join("alpha-skill")
        .exists());
    let alpha_bak = Path::new(&unified_res.backup_paths[0]);
    assert!(alpha_bak.is_dir());
    assert!(alpha_bak.join("00_antigravity").join("SKILL.md").is_file());
    assert!(alpha_bak
        .join("00_antigravity")
        .join("scripts")
        .join("run.sh")
        .is_file());

    // Verify mixed-builtin removed writable Claude copy, preserved Codex .system copy
    assert!(!claude_mixed_rw.exists());
    assert!(codex_mixed_ro.join("SKILL.md").is_file());

    // Verify pure readonly skills untouched
    assert!(codex_builtin.join("SKILL.md").is_file());
    assert!(ag_plugin.join("SKILL.md").is_file());

    // Verify beta-skill was untouched by the invalid (clients: None, all: None) item
    assert!(t3_dir
        .join("skills")
        .join("beta-skill")
        .join("SKILL.md")
        .is_file());

    // Verify SSOT DB row deleted for alpha-skill
    let wb_after = core
        .list_workbench_skills(SkillWorkbenchListQuery::default())
        .unwrap();
    assert!(!wb_after.skills.iter().any(|s| s.slug == "alpha-skill"));
    assert!(wb_after
        .skills
        .iter()
        .any(|s| s.slug == "skill-creator" && s.readonly));
    assert!(wb_after
        .skills
        .iter()
        .any(|s| s.slug == "android-cli" && s.readonly));
    assert!(wb_after
        .skills
        .iter()
        .any(|s| s.slug == "mixed-builtin" && s.readonly));
}

#[test]
fn batch_delete_workbench_skills_deduplicates_overlapping_client_and_all_items() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let claude_home = clients.join(".claude");
    let t3_dir = clients.join("t3_root");

    // Seed user skills in Codex and Claude
    for (base, slug) in [
        (codex_home.join("skills"), "dup-same-client"),
        (codex_home.join("skills"), "dup-all-then-client"),
        (codex_home.join("skills"), "dup-client-then-all"),
        (claude_home.join("skills"), "dup-client-then-all"),
        (codex_home.join("skills"), "dup-sole-client-then-all"),
        (claude_home.join("skills"), "dup-mixed"),
    ] {
        let dir = base.join(slug);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {slug}\ndescription: Test {slug}\n---\nBody\n"),
        )
        .unwrap();
    }

    // Seed readonly .system side for dup-mixed
    let mixed_ro = codex_home.join("skills").join(".system").join("dup-mixed");
    std::fs::create_dir_all(&mixed_ro).unwrap();
    std::fs::write(
        mixed_ro.join("SKILL.md"),
        "---\nname: dup-mixed\ndescription: Readonly side\n---\nRO\n",
    )
    .unwrap();

    let cfg = AppConfig {
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();

    let res = core
        .batch_delete_workbench_skills(BatchDeleteSkillsRequest {
            items: vec![
                // Same client twice
                BatchDeleteSkillItem {
                    slug: "dup-same-client".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
                BatchDeleteSkillItem {
                    slug: "dup-same-client".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
                // all: true then clients: ["codex"]
                BatchDeleteSkillItem {
                    slug: "dup-all-then-client".to_string(),
                    clients: None,
                    all: Some(true),
                },
                BatchDeleteSkillItem {
                    slug: "dup-all-then-client".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
                // clients: ["codex"] then all: true (with remaining claude copy)
                BatchDeleteSkillItem {
                    slug: "dup-client-then-all".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
                BatchDeleteSkillItem {
                    slug: "dup-client-then-all".to_string(),
                    clients: None,
                    all: Some(true),
                },
                // clients: ["codex"] then all: true (sole copy)
                BatchDeleteSkillItem {
                    slug: "dup-sole-client-then-all".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
                BatchDeleteSkillItem {
                    slug: "dup-sole-client-then-all".to_string(),
                    clients: None,
                    all: Some(true),
                },
                // mixed readonly (codex .system) then writable (claude) -> must stay in deleted only
                BatchDeleteSkillItem {
                    slug: "dup-mixed".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
                BatchDeleteSkillItem {
                    slug: "dup-mixed".to_string(),
                    clients: Some(vec![ClientSource::Claude]),
                    all: None,
                },
                BatchDeleteSkillItem {
                    slug: "dup-mixed".to_string(),
                    clients: Some(vec![ClientSource::Codex]),
                    all: None,
                },
            ],
        })
        .unwrap();

    assert_eq!(
        res.deleted,
        vec![
            "dup-same-client".to_string(),
            "dup-all-then-client".to_string(),
            "dup-client-then-all".to_string(),
            "dup-sole-client-then-all".to_string(),
            "dup-mixed".to_string(),
        ]
    );
    assert!(
        res.skipped_readonly.is_empty(),
        "deleted and skipped_readonly must be mutually exclusive: {:?}",
        res.skipped_readonly
    );
    assert!(
        res.failed.is_empty(),
        "overlapping/duplicate batch items must not produce failures: {:?}",
        res.failed
    );
    assert_eq!(res.backup_paths.len(), 6);
    assert!(!codex_home.join("skills").join("dup-same-client").exists());
    assert!(!codex_home
        .join("skills")
        .join("dup-all-then-client")
        .exists());
    assert!(!codex_home
        .join("skills")
        .join("dup-client-then-all")
        .exists());
    assert!(!claude_home
        .join("skills")
        .join("dup-client-then-all")
        .exists());
    assert!(!codex_home
        .join("skills")
        .join("dup-sole-client-then-all")
        .exists());
    assert!(!claude_home.join("skills").join("dup-mixed").exists());
    assert!(mixed_ro.join("SKILL.md").is_file());
}

#[test]
fn mixed_readonly_single_and_batch_delete_and_inner_junction_backup_safety() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let claude_home = clients.join(".claude");
    let t3_dir = clients.join("t3_root");

    // 1. Mixed skill for single delete (?all=true): writable Claude + readonly Codex .system
    let single_rw = claude_home.join("skills").join("single-mixed");
    let single_ro = codex_home
        .join("skills")
        .join(".system")
        .join("single-mixed");
    std::fs::create_dir_all(&single_rw).unwrap();
    std::fs::create_dir_all(&single_ro).unwrap();
    std::fs::write(
        single_rw.join("SKILL.md"),
        "---\nname: single-mixed\ndescription: Writable copy\n---\nRW\n",
    )
    .unwrap();
    std::fs::write(
        single_ro.join("SKILL.md"),
        "---\nname: single-mixed\ndescription: Readonly copy\n---\nRO\n",
    )
    .unwrap();

    // 2. Mixed skill for batch delete (all: true): writable Codex + readonly Antigravity plugin
    let batch_rw = codex_home.join("skills").join("batch-mixed");
    let batch_ro = gemini_root
        .join("config")
        .join("plugins")
        .join("p1")
        .join("skills")
        .join("batch-mixed");
    std::fs::create_dir_all(&batch_rw).unwrap();
    std::fs::create_dir_all(&batch_ro).unwrap();
    std::fs::write(
        batch_rw.join("SKILL.md"),
        "---\nname: batch-mixed\ndescription: Batch RW\n---\nRW\n",
    )
    .unwrap();
    std::fs::write(
        batch_ro.join("SKILL.md"),
        "---\nname: batch-mixed\ndescription: Batch RO\n---\nRO\n",
    )
    .unwrap();

    // 3. Pure readonly skill
    let pure_ro = codex_home
        .join("skills")
        .join(".system")
        .join("pure-ro-only");
    std::fs::create_dir_all(&pure_ro).unwrap();
    std::fs::write(
        pure_ro.join("SKILL.md"),
        "---\nname: pure-ro-only\ndescription: Pure RO\n---\nRO\n",
    )
    .unwrap();

    // 4. Writable skill containing an inner junction pointing outside skills root
    let outside_secret = tmp.path().join("outside_secret");
    std::fs::create_dir_all(&outside_secret).unwrap();
    std::fs::write(outside_secret.join("secret.txt"), "DO_NOT_COPY_OR_DELETE").unwrap();
    let inner_skill = codex_home.join("skills").join("inner-junc-skill");
    std::fs::create_dir_all(&inner_skill).unwrap();
    std::fs::write(
        inner_skill.join("SKILL.md"),
        "---\nname: inner-junc-skill\ndescription: Inner junction test\n---\nBody\n",
    )
    .unwrap();
    create_test_dir_junction_or_symlink(&inner_skill.join("linked_ref"), &outside_secret);

    let cfg = AppConfig {
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();

    // Explicit ?clients=codex on single-mixed targets readonly-only client -> PathSafety
    assert_eq!(
        core.delete_workbench_skill(
            "single-mixed",
            DeleteWorkbenchSkillQuery {
                clients: Some("codex".to_string()),
                all: None,
            },
        )
        .unwrap_err()
        .kind(),
        ErrorKind::PathSafety
    );
    assert!(single_rw.exists());

    // ?all=true on single-mixed deletes writable Claude copy while preserving Codex .system copy
    let single_res = core
        .delete_workbench_skill(
            "single-mixed",
            DeleteWorkbenchSkillQuery {
                clients: None,
                all: Some(true),
            },
        )
        .unwrap();
    assert!(!single_rw.exists());
    assert!(single_ro.join("SKILL.md").is_file());
    assert!(single_res.backup_path.is_some());
    assert!(single_res.skill.is_some());

    // Pure readonly ?all=true still fails PathSafety
    assert_eq!(
        core.delete_workbench_skill(
            "pure-ro-only",
            DeleteWorkbenchSkillQuery {
                clients: None,
                all: Some(true),
            },
        )
        .unwrap_err()
        .kind(),
        ErrorKind::PathSafety
    );

    // Batch delete (all: true) on batch-mixed reports in both deleted and skipped_readonly
    let batch_res = core
        .batch_delete_workbench_skills(BatchDeleteSkillsRequest {
            items: vec![BatchDeleteSkillItem {
                slug: "batch-mixed".to_string(),
                clients: None,
                all: Some(true),
            }],
        })
        .unwrap();
    assert_eq!(batch_res.deleted, vec!["batch-mixed".to_string()]);
    assert_eq!(batch_res.skipped_readonly, vec!["batch-mixed".to_string()]);
    assert!(!batch_rw.exists());
    assert!(batch_ro.join("SKILL.md").is_file());

    // Deleting inner-junc-skill creates backup WITHOUT dereferencing inner junction
    let junc_del = core
        .delete_workbench_skill(
            "inner-junc-skill",
            DeleteWorkbenchSkillQuery {
                clients: None,
                all: Some(true),
            },
        )
        .unwrap();
    assert!(!inner_skill.exists());
    assert_eq!(
        std::fs::read_to_string(outside_secret.join("secret.txt")).unwrap(),
        "DO_NOT_COPY_OR_DELETE"
    );
    let bak_dir = Path::new(junc_del.backup_path.as_ref().unwrap());
    assert!(bak_dir.join("00_codex").join("SKILL.md").is_file());
    assert!(!bak_dir.join("00_codex").join("linked_ref").exists());
    assert!(!bak_dir
        .join("00_codex")
        .join("linked_ref")
        .join("secret.txt")
        .exists());
}
