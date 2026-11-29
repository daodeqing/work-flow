use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::{Duration, Utc};
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;
use wp_core::config::ClientRootsConfig;
use wp_core::dto::common::ClientSource;
use wp_core::dto::ideas::CreateIdeaRequest;
use wp_core::dto::intelligence::{
    AppendAdvisorMessageRequest, BuildAdvisorContextRequest, CreateAdvisorConversationRequest,
    CreateAdvisorReportRequest, CreateConfigSnapshotRequest, ErrorTriageRequest,
    PatchExperienceCardRequest, SimulateSkillTriggerRequest, SnippetSearchQuery, TaskRouteRequest,
    UpsertExperienceCardRequest, UpsertSessionFeedbackRequest, UpsertSkillReviewRequest,
    UpsertWorkModeRequest,
};
use wp_core::dto::mcp::GetWorkflowBriefInput;
use wp_core::dto::projects::CreateProjectRequest;
use wp_core::dto::sessions::IndexSessionsRequest;
use wp_core::WpCore;

struct IsolatedEnv {
    _tmp: TempDir,
    data_dir: PathBuf,
    roots: ClientRootsConfig,
    gemini_root: PathBuf,
    codex_home: PathBuf,
    claude_home: PathBuf,
    t3_dir: PathBuf,
    repo_dir: PathBuf,
}

fn setup_isolated_env() -> IsolatedEnv {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");
    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let cindy_home = clients.join("Cindy").join("codex-home");
    let claude_home = clients.join(".claude");
    let claude_json = clients.join(".claude.json");
    let agents_skills = clients.join(".agents").join("skills");
    let t3_dir = clients.join("t3_export");
    let repo_dir = tmp.path().join("repo-alpha");

    std::fs::create_dir_all(gemini_root.join("config").join("skills")).unwrap();
    std::fs::create_dir_all(codex_home.join("sessions")).unwrap();
    std::fs::create_dir_all(codex_home.join("skills")).unwrap();
    std::fs::create_dir_all(cindy_home.join("sessions")).unwrap();
    std::fs::create_dir_all(claude_home.join("projects").join("demo-proj")).unwrap();
    std::fs::create_dir_all(&agents_skills).unwrap();
    std::fs::create_dir_all(&t3_dir).unwrap();
    std::fs::create_dir_all(&repo_dir).unwrap();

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

    IsolatedEnv {
        _tmp: tmp,
        data_dir,
        roots,
        gemini_root,
        codex_home,
        claude_home,
        t3_dir,
        repo_dir,
    }
}

fn init_git_repo(repo_dir: &Path) {
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo_dir)
            .output()
            .expect("git must run in test");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test User"]);
    std::fs::write(repo_dir.join("README.md"), "# Repo Alpha\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "chore: initial commit"]);
}

#[test]
fn migration_0011_and_end_to_end_intelligence_pipeline() {
    let env = setup_isolated_env();
    init_git_repo(&env.repo_dir);

    // Seed global instructions with deliberate >24KB cap breach (Antigravity) + drift + synthetic secret pattern
    let oversized_ag = format!(
        "# Antigravity Global Rules\n- Always run tests before merge\n- Keep UI compact\n{}",
        "- padding rule line for cap test\n".repeat(900)
    );
    let gemini_md_path = env.gemini_root.join("GEMINI.md");
    std::fs::write(&gemini_md_path, &oversized_ag).unwrap();

    let agents_md_path = env.codex_home.join("AGENTS.md");
    let synthetic_tok = ["sk", "-1234567890", "abcdefghijklmnop"].concat();
    let synthetic_gh = ["ghp", "_synthetic", "token0000111122223333"].concat();
    let agents_md_content =
        format!("# Codex Rules\n- Always run tests before merge\n- Never leak {synthetic_gh}\n");
    std::fs::write(&agents_md_path, &agents_md_content).unwrap();

    let claude_md_path = env.claude_home.join("CLAUDE.md");
    std::fs::write(
        &claude_md_path,
        "# Claude Rules\n- Always run tests before merge\n",
    )
    .unwrap();
    std::fs::write(
        env.t3_dir.join("T3_INSTRUCTIONS.md"),
        "# T3 Rules\n- Keep outputs structured\n",
    )
    .unwrap();

    // Hash before auditing to strictly verify read-only guarantee
    let ag_before = std::fs::read(&gemini_md_path).unwrap();
    let codex_before = std::fs::read(&agents_md_path).unwrap();

    // Seed 2 skills with partial overlap
    let skill_a_dir = env.codex_home.join("skills").join("rust-review");
    std::fs::create_dir_all(&skill_a_dir).unwrap();
    std::fs::write(
        skill_a_dir.join("SKILL.md"),
        "---\nname: rust-review\ndescription: Review Rust pull requests cargo clippy borrow checker refactor safety\n---\n\n# Rust Review\nCheck clippy warnings.\n",
    )
    .unwrap();

    let skill_b_dir = env.codex_home.join("skills").join("code-review-rust");
    std::fs::create_dir_all(&skill_b_dir).unwrap();
    std::fs::write(
        skill_b_dir.join("SKILL.md"),
        "---\nname: code-review-rust\ndescription: Review Rust code pull requests cargo clippy borrow checker refactor\n---\n\n# Code Review\nVerify tests.\n",
    )
    .unwrap();

    // Seed Codex session (v4 parser fields: model, skill mention, git branch, code block, friction phrase)
    let now_ts = (Utc::now() - Duration::hours(2)).to_rfc3339();
    let repo_str = env.repo_dir.to_string_lossy().into_owned();
    let codex_rollout = env
        .codex_home
        .join("sessions")
        .join("rollout-2026-11-29T10-00-00-11111111-1111-7111-8111-111111111111.jsonl");
    let rollout_lines = [
        json!({
            "timestamp": now_ts,
            "type": "session_meta",
            "payload": {
                "id": "ext-codex-intel-1",
                "cwd": repo_str,
                "git": { "branch": "feat/advisor" }
            }
        }),
        json!({
            "timestamp": now_ts,
            "type": "turn_context",
            "payload": { "model": "gpt-5.4" }
        }),
        json!({
            "timestamp": now_ts,
            "type": "response_item",
            "payload": {
                "role": "user",
                "content": [{ "type": "input_text", "text": "Use $rust-review and 不要每次都改错路径，please run cargo test first" }]
            }
        }),
        json!({
            "timestamp": now_ts,
            "type": "response_item",
            "payload": {
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "Running checks:\n```rust\nfn health_check() -> bool { true }\n```\nerror: E0502 cannot borrow as mutable fixed cleanly." }]
            }
        }),
    ];
    std::fs::write(
        &codex_rollout,
        rollout_lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();

    let core = WpCore::open_with_roots(&env.data_dir, env.roots.clone()).unwrap();

    // 1. Verify Migration 0011 tables exist
    {
        let conn = Connection::open(env.data_dir.join("hub.db")).unwrap();
        for table in [
            "session_snippets",
            "skill_intel_cache",
            "skill_user_reviews",
            "advisor_reports",
            "advisor_conversations",
            "advisor_messages",
            "habit_experience_cards",
            "work_mode_profiles",
            "config_snapshots",
            "session_feedback_tags",
        ] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "missing table {table} from migration 0011");
        }
    }

    // 2. Create project & idea, index sessions
    let proj = core
        .create_project(CreateProjectRequest {
            name: "Repo Alpha".to_string(),
            slug: Some("repo-alpha".to_string()),
            description: Some("Rust advisor workspace".to_string()),
            status: None,
            next_action: Some("Finish intelligence UI".to_string()),
            local_path: Some(env.repo_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();

    core.create_idea(CreateIdeaRequest {
        title: Some("Optimize rust-review workflow in repo-alpha".to_string()),
        content: None,
        body: Some("Also track E0502 borrow errors".to_string()),
        tags: vec!["rust".to_string()],
        project_hint: None,
        project_id: None,
        source: Some("manual".to_string()),
        source_device: None,
        remote_seq: None,
    })
    .unwrap();

    let idx = core
        .index_sessions(IndexSessionsRequest::default())
        .unwrap();
    assert!(idx.indexed_files >= 1);

    // 3. Verify Habits, Project x Model matrix, hover tags, resume groups, Experiences, WorkModes
    let exp = core
        .upsert_experience_card(UpsertExperienceCardRequest {
            category: "workflow".to_string(),
            title: "Run clippy before PR".to_string(),
            summary: "Always verify clippy across workspace targets.".to_string(),
            evidence: vec!["0011 migration verified".to_string()],
            suggested_rule_text: Some("- Run cargo clippy before push".to_string()),
            source: Some("manual".to_string()),
            pinned: Some(true),
        })
        .unwrap();
    core.patch_experience_card(
        &exp.id,
        PatchExperienceCardRequest {
            pinned: Some(true),
            dismissed: Some(false),
        },
    )
    .unwrap();

    let wm = core
        .upsert_work_mode(UpsertWorkModeRequest {
            id: None,
            name: "Rust Backend Sprint".to_string(),
            icon: Some("🦀".to_string()),
            project_slugs: vec!["repo-alpha".to_string()],
            preferred_backend_id: None,
            preferred_model_id: Some("gpt-5.4".to_string()),
            pinned_skills: vec!["rust-review".to_string()],
            pinned_prompt_ids: vec![],
            is_active: Some(true),
        })
        .unwrap();
    assert!(core.activate_work_mode(&wm.id).unwrap().is_active);

    let habits = core.get_workflow_habits(Some(30)).unwrap();
    assert!(habits.total_sessions_analyzed >= 1);
    assert_eq!(habits.dominant_model.as_deref(), Some("gpt-5.4"));
    assert!(!habits.project_model_matrix.is_empty());
    assert!(!habits.experiences.is_empty());

    let hover_tags = core.list_project_hover_tags().unwrap();
    let tag = hover_tags.get(&proj.id).expect("hover tag missing");
    assert_eq!(tag.dominant_model.as_deref(), Some("gpt-5.4"));
    assert_eq!(tag.top_skill.as_deref(), Some("rust-review"));

    let resume_groups = core.list_session_resume_groups(Some(20)).unwrap();
    assert!(!resume_groups.is_empty());
    let first_sess = &resume_groups[0].sessions[0];
    assert_eq!(first_sess.git_branch.as_deref(), Some("feat/advisor"));
    assert_eq!(
        first_sess.resume_command.as_deref(),
        Some("codex resume ext-codex-intel-1")
    );
    core.upsert_session_feedback(
        &first_sess.id,
        UpsertSessionFeedbackRequest {
            outcome: "smooth".to_string(),
            task_category: Some("rust".to_string()),
            note: Some("Clean execution".to_string()),
        },
    )
    .unwrap();

    // 4. Verify Skill Audit, Overlap, Sparklines, Reviews & Trigger Simulation
    let skill_audit = core.get_skill_audit_overview().unwrap();
    assert_eq!(skill_audit.total_skills, 2);
    assert!(
        !skill_audit.overlap_pairs.is_empty(),
        "expected overlap warning between rust-review and code-review-rust"
    );
    let rust_rev = skill_audit
        .skills
        .iter()
        .find(|s| s.slug == "rust-review")
        .unwrap();
    assert_eq!(rust_rev.usage.sparkline_14d.len(), 14);
    assert!(rust_rev.usage.mentions_30d >= 1);

    core.upsert_skill_user_review(
        "rust-review",
        UpsertSkillReviewRequest {
            rating: Some(5),
            verdict: Some("keep".to_string()),
            tags: Some(vec!["rust".to_string()]),
            notes: Some("Works great".to_string()),
            custom_repo_url: Some("daodeqing/work-flow".to_string()),
            custom_review_url: None,
        },
    )
    .unwrap();

    let sim = core
        .simulate_skill_trigger(SimulateSkillTriggerRequest {
            prompt: "review rust pull request cargo clippy".to_string(),
            client: Some(ClientSource::Codex),
        })
        .unwrap();
    assert!(!sim.matches.is_empty());

    // 5. Verify Instruction Audit (24KB cap, leak, drift, STRICTLY READ-ONLY) & Snapshots
    let instr_audit = core.audit_instructions().unwrap();
    assert!(instr_audit.findings.iter().any(|f| f.category == "cap"));
    assert!(instr_audit.findings.iter().any(|f| f.category == "leak"));
    assert_eq!(std::fs::read(&gemini_md_path).unwrap(), ag_before);
    assert_eq!(std::fs::read(&agents_md_path).unwrap(), codex_before);

    let snap = core
        .create_config_snapshot(CreateConfigSnapshotRequest {
            label: "baseline".to_string(),
            note: Some("pre-edit".to_string()),
        })
        .unwrap();
    let diff = core.diff_config_snapshot(&snap.id).unwrap();
    assert!(!diff.items.is_empty());

    // 6. Verify Friction, Idea Radar, Snippets, Error Triage, Secret Scan, Sanitize, Task Route
    let snippets = core
        .search_session_snippets(SnippetSearchQuery {
            q: "health_check".to_string(),
            language: None,
            kind: None,
            client: None,
            limit: Some(10),
        })
        .unwrap();
    assert!(!snippets.is_empty());

    let radar = core.compute_idea_radar().unwrap();
    assert_eq!(radar.total_inbox_ideas, 1);
    assert_eq!(
        radar.matches[0].recommended_project_id.as_deref(),
        Some(proj.id.as_str())
    );

    let triage = core
        .triage_error(ErrorTriageRequest {
            error_text: format!("error E0502 in {}", env.repo_dir.display()),
            project_id: Some(proj.id.clone()),
        })
        .unwrap();
    assert!(!triage.sanitized_error_text.contains(&repo_str));

    let san = core
        .sanitize_text(&format!("secret={synthetic_tok} path={repo_str}"))
        .unwrap();
    assert!(!san.sanitized.contains(&synthetic_tok));
    assert!(!san.sanitized.contains(&repo_str));
    assert!(san.redactions_count >= 1);

    let scan = core.scan_project_secrets(&proj.id).unwrap();
    assert!(scan.passed);

    let route = core
        .recommend_task_route(TaskRouteRequest {
            task_description: "Debug Rust borrow checker error".to_string(),
            project_id: Some(proj.id.clone()),
            available_models: vec!["gpt-5.4".to_string()],
        })
        .unwrap();
    assert!(!route.recommended_model.is_empty());

    let _friction = core.distill_friction_patterns(Some(20)).unwrap();

    // 7. Verify Worktrees, Project Brief, Portfolio, Advisor Context, Reports/Convos, Workflow Brief, Retro & Relay Sanitization
    let wts = core.list_project_worktrees(&proj.id).unwrap();
    assert_eq!(wts.len(), 1);
    assert!(wts[0].is_main);

    let p_brief = core.get_project_advisor_brief(&proj.id).unwrap();
    assert!(!p_brief.deterministic_next_steps.is_empty());

    let portfolio = core.get_portfolio_brief().unwrap();
    assert_eq!(portfolio.wip_health.total_projects, 1);

    let ctx_bundle = core
        .build_advisor_context_bundle(BuildAdvisorContextRequest {
            scenario: "project_brief".to_string(),
            target_id: Some(proj.id.clone()),
            budget_mode: Some("compact".to_string()),
            extra_query: Some("next step".to_string()),
        })
        .unwrap();
    assert!(!ctx_bundle.evidence_capsules.is_empty());

    let conv = core
        .create_advisor_conversation(CreateAdvisorConversationRequest {
            title: "Alpha Advisor".to_string(),
            context_kind: Some("project_brief".to_string()),
            context_target_id: Some(proj.id.clone()),
            backend_id: Some("ecpa_kernel".to_string()),
            model_id: Some("gpt-5.4".to_string()),
        })
        .unwrap();
    core.append_advisor_message(
        &conv.id,
        AppendAdvisorMessageRequest {
            role: "user".to_string(),
            content: "What next?".to_string(),
            metadata_json: None,
        },
    )
    .unwrap();
    assert_eq!(core.list_advisor_messages(&conv.id).unwrap().len(), 1);

    let rep = core
        .create_advisor_report(CreateAdvisorReportRequest {
            report_kind: "project_brief".to_string(),
            target_id: Some(proj.id.clone()),
            title: "Alpha Weekly Summary".to_string(),
            backend_label: "ECPA Kernel".to_string(),
            model_id: "gpt-5.4".to_string(),
            prompt_fingerprint: ctx_bundle.prompt_fingerprint.clone(),
            estimated_input_tokens: ctx_bundle.estimated_input_tokens,
            content_markdown: "- Finish milestone".to_string(),
            structured_json: None,
            pinned: true,
        })
        .unwrap();
    assert_eq!(core.list_advisor_reports(None, Some(10)).unwrap().len(), 1);
    core.delete_advisor_report(&rep.id).unwrap();

    let wf_brief = core
        .get_workflow_brief(GetWorkflowBriefInput {
            project_slug_or_path: Some("repo-alpha".to_string()),
            include_experiences: Some(true),
            include_skill_hints: Some(true),
        })
        .unwrap();
    assert_eq!(wf_brief.project_slug.as_deref(), Some("repo-alpha"));
    assert!(!wf_brief.pinned_experiences.is_empty());

    let retro = core.generate_weekly_retro(Some(7)).unwrap();
    assert!(retro.markdown_export.contains("7"));

    let sync_req = core.prepare_relay_sync_request().unwrap();
    let brief_snap = sync_req.workflow_brief.expect("workflow_brief populated");
    assert!(!brief_snap.wip_summary.contains(&repo_str));
}

#[test]
fn utf8_chinese_friction_triage_snippets_and_skill_trigger_safety() {
    let env = setup_isolated_env();

    // Skill with Chinese + ASCII keywords
    let skill_dir = env.codex_home.join("skills").join("zh-rust-audit");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: zh-rust-audit\ndescription: 审查 Rust 代码编译报错与 clippy 警告，排查借用冲突\n---\n\n# 中文技能\n",
    )
    .unwrap();

    // Codex session containing 2-char Chinese friction ("错了"), >280-byte Chinese line (110 chars = 330 bytes),
    // and a Chinese code snippet fence.
    let now_ts = (Utc::now() - Duration::hours(1)).to_rfc3339();
    let long_zh_friction = format!(
        "不要改前端无关文件，{}",
        "请只聚焦后端模块并且保持接口兼容".repeat(7)
    );
    assert!(long_zh_friction.len() > 280);
    assert!(long_zh_friction.chars().count() < 280);

    let codex_rollout = env
        .codex_home
        .join("sessions")
        .join("rollout-2026-11-29T11-00-00-22222222-2222-7222-8222-222222222222.jsonl");
    let rollout_lines = [
        json!({
            "timestamp": now_ts,
            "type": "session_meta",
            "payload": {
                "id": "ext-zh-intel-1",
                "cwd": env.repo_dir.to_string_lossy()
            }
        }),
        json!({
            "timestamp": now_ts,
            "type": "response_item",
            "payload": {
                "role": "user",
                "content": [{ "type": "input_text", "text": format!("错了\n{long_zh_friction}") }]
            }
        }),
        json!({
            "timestamp": now_ts,
            "type": "response_item",
            "payload": {
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "修复示例：\n```rust\n// 中文注释：修复数据库连接池锁竞争问题\nfn 修复连接池() -> &'static str { \"数据库连接池已恢复\" }\n```" }]
            }
        }),
    ];
    std::fs::write(
        &codex_rollout,
        rollout_lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();

    let core = WpCore::open_with_roots(&env.data_dir, env.roots.clone()).unwrap();
    core.index_sessions(IndexSessionsRequest::default())
        .unwrap();

    // 1. Friction distiller MUST capture both the 2-char Chinese line and the >280-byte Chinese line
    let friction = core.distill_friction_patterns(Some(20)).unwrap();
    assert!(friction.scanned_sessions >= 1);
    assert!(
        friction
            .patterns
            .iter()
            .any(|p| p.category == "scope_drift" && p.occurrences >= 1),
        "expected >280-byte Chinese scope_drift line to be detected: {friction:?}"
    );
    assert!(
        friction
            .patterns
            .iter()
            .any(|p| p.category == "instruction_ignored" && p.occurrences >= 1),
        "expected 2-char Chinese friction '错了' to be detected: {friction:?}"
    );

    // 2. Chinese code snippet search
    let snippets = core
        .search_session_snippets(SnippetSearchQuery {
            q: "数据库连接池".to_string(),
            language: Some("rust".to_string()),
            kind: None,
            client: None,
            limit: Some(5),
        })
        .unwrap();
    assert!(!snippets.is_empty());
    assert!(snippets[0].content.contains("数据库连接池"));

    // 3. Error triage with Chinese message + Windows/Unix paths + secret token
    let fake_tok = ["sk", "-99998888777766665555", "aaaa"].concat();
    let triage = core
        .triage_error(ErrorTriageRequest {
            error_text: format!(
                "编译报错：数据库连接池 锁竞争 at C:\\Users\\zhangsan\\secret\\db.rs 和 /home/zhangsan/app.rs token={fake_tok}"
            ),
            project_id: None,
        })
        .unwrap();
    assert!(!triage.sanitized_error_text.contains("zhangsan"));
    assert!(!triage.sanitized_error_text.contains(&fake_tok));
    assert!(!triage.query_terms.iter().any(|t| t.contains("zhangsan")));
    assert!(!triage.local_matches.is_empty());

    // 4. Spaceless Chinese skill trigger simulation
    let sim = core
        .simulate_skill_trigger(SimulateSkillTriggerRequest {
            prompt: "帮我排查借用冲突和clippy警告".to_string(),
            client: Some(ClientSource::Codex),
        })
        .unwrap();
    assert!(
        sim.matches.iter().any(|m| m.slug == "zh-rust-audit"),
        "expected zh-rust-audit to match spaceless Chinese prompt: {sim:?}"
    );
}

#[test]
fn advisor_context_bundle_rich_deterministic_output_and_fingerprint_stability() {
    let env = setup_isolated_env();
    let core = WpCore::open_with_roots(&env.data_dir, env.roots.clone()).unwrap();

    // Empty workspace (0 sessions, 0 projects) MUST still return rich deterministic context & capsules
    for scenario in [
        "global",
        "habits",
        "skill_audit",
        "instructions_audit",
        "weekly_retro",
        "friction_distill",
        "task_routing",
        "error_triage",
        "project_brief", // empty target_id falls back gracefully instead of erroring
    ] {
        let b1 = core
            .build_advisor_context_bundle(BuildAdvisorContextRequest {
                scenario: scenario.to_string(),
                target_id: Some("   ".to_string()),
                budget_mode: Some("compact".to_string()),
                extra_query: None,
            })
            .unwrap();
        let b2 = core
            .build_advisor_context_bundle(BuildAdvisorContextRequest {
                scenario: scenario.to_string(),
                target_id: None,
                budget_mode: Some("compact".to_string()),
                extra_query: None,
            })
            .unwrap();
        assert!(
            !b1.context_markdown.trim().is_empty(),
            "empty context_markdown for {scenario}"
        );
        assert!(
            !b1.evidence_capsules.is_empty(),
            "empty evidence_capsules for {scenario}"
        );
        assert_eq!(
            b1.prompt_fingerprint, b2.prompt_fingerprint,
            "prompt_fingerprint must be stable across identical calls for {scenario}"
        );
    }

    // Saving a report with the exact fingerprint hits cached_report on next bundle build
    let global_b = core
        .build_advisor_context_bundle(BuildAdvisorContextRequest {
            scenario: "global".to_string(),
            target_id: None,
            budget_mode: Some("compact".to_string()),
            extra_query: Some("请总结当前状态".to_string()),
        })
        .unwrap();
    assert!(global_b.cached_report.is_none());
    assert!(global_b.evidence_capsules.len() >= 2);
    assert!(global_b.context_markdown.contains("Health Pillars"));

    core.create_advisor_report(CreateAdvisorReportRequest {
        report_kind: "global".to_string(),
        target_id: None,
        title: "Cached Global Brief".to_string(),
        backend_label: "Local".to_string(),
        model_id: "deterministic".to_string(),
        prompt_fingerprint: global_b.prompt_fingerprint.clone(),
        estimated_input_tokens: global_b.estimated_input_tokens,
        content_markdown: "## Cached Summary\n- Ready".to_string(),
        structured_json: None,
        pinned: false,
    })
    .unwrap();

    let global_b_hit = core
        .build_advisor_context_bundle(BuildAdvisorContextRequest {
            scenario: "global".to_string(),
            target_id: None,
            budget_mode: Some("compact".to_string()),
            extra_query: Some("请总结当前状态".to_string()),
        })
        .unwrap();
    assert_eq!(global_b_hit.prompt_fingerprint, global_b.prompt_fingerprint);
    assert!(global_b_hit.cached_report.is_some());

    // Long multibyte Chinese extra_query exceeding compact 8KB cap truncates on valid char boundary
    let huge_zh = "中文边界安全测试".repeat(1500);
    let bounded = core
        .build_advisor_context_bundle(BuildAdvisorContextRequest {
            scenario: "global".to_string(),
            target_id: None,
            budget_mode: Some("compact".to_string()),
            extra_query: Some(huge_zh),
        })
        .unwrap();
    assert!(bounded.context_markdown.len() <= 8_000);
}

#[test]
fn relay_workflow_brief_sanitization_and_workflow_brief_bounds_readonly() {
    let env = setup_isolated_env();
    let now_ts = (Utc::now() - Duration::hours(1)).to_rfc3339();
    let codex_rollout = env
        .codex_home
        .join("sessions")
        .join("rollout-2026-11-29T12-00-00-33333333-3333-7333-8333-333333333333.jsonl");
    std::fs::write(
        &codex_rollout,
        format!(
            "{}\n{}\n",
            json!({
                "timestamp": now_ts,
                "type": "session_meta",
                "payload": { "id": "ext-ro-1", "cwd": env.repo_dir.to_string_lossy() }
            }),
            json!({
                "timestamp": now_ts,
                "type": "turn_context",
                "payload": { "model": "gpt-5.4" }
            })
        ),
    )
    .unwrap();

    let core = WpCore::open_with_roots(&env.data_dir, env.roots.clone()).unwrap();
    core.index_sessions(IndexSessionsRequest::default())
        .unwrap();

    // 1. Strict READ-ONLY check: get_workflow_brief MUST NOT seed habit_experience_cards!
    assert!(core.list_experience_cards(true).unwrap().is_empty());
    let _ro_brief = core
        .get_workflow_brief(GetWorkflowBriefInput::default())
        .unwrap();
    assert!(
        core.list_experience_cards(true).unwrap().is_empty(),
        "get_workflow_brief must be strictly read-only and never insert deterministic cards"
    );

    // 2. Seed oversized Chinese fields & raw Windows/Unix paths + tokens to verify bounds & relay scrubbing
    let gh_tok = ["ghp", "_relaytest0000111122223333"].concat();
    let sk_tok = ["sk", "-relaytest9999888877776666"].concat();
    let huge_next = format!(
        "检查 C:\\Users\\secretuser\\repo\\app.rs 和 /home/secretdev/work/main.rs 以及 {gh_tok} {}",
        "执行全量回归验证并输出中文总结".repeat(30)
    );
    core.create_project(CreateProjectRequest {
        name: "Sanitize Proj".to_string(),
        slug: Some("sanitize-proj".to_string()),
        description: Some("Test".to_string()),
        status: None,
        next_action: Some(huge_next),
        local_path: Some(env.repo_dir.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();

    let huge_exp = format!(
        "规则涉及 D:\\机密目录\\prod.env 和 /Users/admin/.aws/creds 与 {sk_tok} {}",
        "请勿提交凭据到远程仓库".repeat(30)
    );
    core.upsert_experience_card(UpsertExperienceCardRequest {
        category: "security".to_string(),
        title: "凭据防泄露规范".to_string(),
        summary: huge_exp,
        evidence: vec![],
        suggested_rule_text: None,
        source: Some("manual".to_string()),
        pinned: Some(true),
    })
    .unwrap();

    core.create_advisor_report(CreateAdvisorReportRequest {
        report_kind: "global".to_string(),
        target_id: None,
        title: "Long Advisor Report".to_string(),
        backend_label: "Local".to_string(),
        model_id: "gpt-5.4".to_string(),
        prompt_fingerprint: "fp-bounds".to_string(),
        estimated_input_tokens: 100,
        content_markdown: "超长中文顾问报告内容".repeat(60),
        structured_json: None,
        pinned: false,
    })
    .unwrap();

    // Verify strict bounds on get_workflow_brief
    let bounded = core
        .get_workflow_brief(GetWorkflowBriefInput {
            project_slug_or_path: Some("sanitize-proj".to_string()),
            include_experiences: Some(true),
            include_skill_hints: Some(true),
        })
        .unwrap();
    assert!(bounded.next_steps.len() <= 4);
    assert!(bounded.next_steps.iter().all(|s| s.chars().count() <= 200));
    assert!(bounded.pinned_experiences.len() <= 3);
    assert!(bounded
        .pinned_experiences
        .iter()
        .all(|s| s.chars().count() <= 220));
    assert!(bounded.skill_hints.len() <= 4);
    assert!(bounded.skill_hints.iter().all(|s| s.chars().count() <= 120));
    assert!(bounded
        .latest_advisor_summary
        .as_deref()
        .is_some_and(|s| s.chars().count() <= 240));

    // Verify RelayWorkflowBriefSnapshot is 100% scrubbed of Windows/Unix paths & tokens
    let sync_req = core.prepare_relay_sync_request().unwrap();
    let snap = sync_req.workflow_brief.expect("workflow_brief present");
    let snap_json = serde_json::to_string(&snap).unwrap();
    assert!(
        !snap_json.contains("secretuser"),
        "leaked Windows path: {snap_json}"
    );
    assert!(
        !snap_json.contains("secretdev"),
        "leaked Unix /home path: {snap_json}"
    );
    assert!(
        !snap_json.contains("机密目录"),
        "leaked D:\\ Chinese path: {snap_json}"
    );
    assert!(
        !snap_json.contains("/Users/admin"),
        "leaked Unix /Users path: {snap_json}"
    );
    assert!(!snap_json.contains(&gh_tok), "leaked GH token: {snap_json}");
    assert!(!snap_json.contains(&sk_tok), "leaked API key: {snap_json}");
}
