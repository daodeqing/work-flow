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
