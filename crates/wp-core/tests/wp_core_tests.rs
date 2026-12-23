use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use chrono::{Duration, Utc};
use tempfile::TempDir;
use wp_core::config::AppConfig;
use wp_core::context::estimate_tokens;
use wp_core::dto::common::{ClientSource, IdeaStatus, ProjectStatus};
use wp_core::dto::context::{
    KnowledgeSourceFile, PromoteKnowledgeRequest, PromotionTargetKind, SlimContextRequest,
};
use wp_core::dto::git::{CreateWipRequest, RollbackWipRequest};
use wp_core::dto::ideas::{
    CreateIdeaRequest, IncubateIdeaRequest, ListIdeasQuery, UpdateIdeaRequest,
};
use wp_core::dto::mcp::{
    CaptureIdeaInput, GetProjectContextInput, HandoffUpdateInput, MemorySearchScope,
    SearchMemoryInput,
};
use wp_core::dto::projects::{
    CreateProjectRequest, ListProjectsQuery, ProjectDto, QuickCommand, UpdateProjectRequest,
};
use wp_core::dto::relay::{RelayIdeaDto, UpdateSettingsRequest};
use wp_core::dto::review::ExportChangelogRequest;
use wp_core::workspace::validate_slug;
use wp_core::{ErrorKind, HandoffSyncAdapter, WpCore, WpResult};

fn run_git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git invocation");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_test_git_repo(dir: &Path) {
    run_git(dir, &["init", "-b", "main"]);
    run_git(dir, &["config", "user.name", "WP Test"]);
    run_git(dir, &["config", "user.email", "test@example.invalid"]);
    run_git(dir, &["config", "core.autocrlf", "false"]);
}

struct RecordingSyncAdapter {
    calls: Mutex<Vec<(String, String)>>,
}

impl RecordingSyncAdapter {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl HandoffSyncAdapter for RecordingSyncAdapter {
    fn sync_project_handoff(
        &self,
        project: &ProjectDto,
        rendered_block: &str,
    ) -> WpResult<Vec<String>> {
        self.calls
            .lock()
            .unwrap()
            .push((project.slug.clone(), rendered_block.to_string()));
        Ok(vec![format!("mock://{}/AGENTS.md", project.slug)])
    }
}

#[test]
fn f01_sqlite_wal_migrations_and_slug_safety() {
    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path()).unwrap();

    {
        let conn = core.conn().unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys;", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
        let timeout: i64 = conn
            .query_row("PRAGMA busy_timeout;", [], |r| r.get(0))
            .unwrap();
        assert_eq!(timeout, 5000);
    }

    // Re-opening is idempotent
    drop(core);
    let core2 = WpCore::open(tmp.path()).unwrap();
    assert!(tmp.path().join("config.toml").exists());
    assert!(tmp.path().join("ssot").join("global_rules.md").exists());
    drop(core2);

    // Slug traversal checks
    assert!(validate_slug("valid-slug-1").is_ok());
    assert!(validate_slug("../evil").is_err());
    assert!(validate_slug("a/b").is_err());
    assert!(validate_slug("a\\b").is_err());
    assert!(validate_slug("-bad").is_err());
    assert!(validate_slug("bad-").is_err());
    assert!(validate_slug("BadUpper").is_err());
    assert!(validate_slug("").is_err());
}

#[test]
fn f01_concurrent_wal_reads_and_writes() {
    let tmp = TempDir::new().unwrap();
    let core = Arc::new(WpCore::open(tmp.path()).unwrap());

    let mut handles = Vec::new();
    for t in 0..4 {
        let root = tmp.path().to_path_buf();
        handles.push(std::thread::spawn(move || {
            let c = WpCore::open(&root).unwrap();
            for i in 0..5 {
                c.create_idea(CreateIdeaRequest {
                    title: Some(format!("Concurrent idea {t}-{i}")),
                    body: Some("WAL concurrency test".to_string()),
                    tags: vec!["wal".to_string()],
                    ..Default::default()
                })
                .unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    let ideas = core.list_ideas(ListIdeasQuery::default()).unwrap();
    assert_eq!(ideas.len(), 20);
}

#[test]
fn f02_strict_decoupling_static_check() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml = std::fs::read_to_string(manifest_dir.join("Cargo.toml")).unwrap();
    for forbidden in ["reqwest", "ureq", "hyper", "surf", "isahc"] {
        assert!(
            !cargo_toml.contains(forbidden),
            "wp-core Cargo.toml must not depend on {forbidden}"
        );
    }

    let mut files_to_scan = Vec::new();
    fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                collect_rs(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }
    collect_rs(&manifest_dir.join("src"), &mut files_to_scan);

    for path in files_to_scan {
        let text = std::fs::read_to_string(&path).unwrap();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let allow_read_only_usage_8317 = matches!(file_name, "config.rs" | "usage.rs");
        for forbidden in [
            "8317",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "HTTP_PROXY",
            "HTTPS_PROXY",
        ] {
            if forbidden == "8317" && allow_read_only_usage_8317 {
                continue;
            }
            assert!(
                !text.contains(forbidden),
                "{} must not contain '{forbidden}'",
                path.display()
            );
        }
    }
}

#[test]
fn f03_ideas_tags_bilingual_fts_and_incubation() {
    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path()).unwrap();

    let idea1 = core
        .create_idea(CreateIdeaRequest {
            title: Some("个人多智能体工作平台 Control Plane".to_string()),
            body: Some("支持接力胶囊与 C++ / foo-bar 搜索测试".to_string()),
            tags: vec![
                "#Rust".to_string(),
                "rust".to_string(),
                "  #CLI ".to_string(),
            ],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(idea1.tags, vec!["rust", "cli"]);

    // CJK >=3 chars (trigram FTS5)
    let hits = core
        .list_ideas(ListIdeasQuery {
            q: Some("工作平台".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hits.len(), 1);

    // CJK <3 chars (LIKE fallback)
    let hits_short_cjk = core
        .list_ideas(ListIdeasQuery {
            q: Some("接力".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hits_short_cjk.len(), 1);

    // Punctuation & unclosed quote safety
    let hits_cpp = core
        .list_ideas(ListIdeasQuery {
            q: Some("c++".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hits_cpp.len(), 1);

    let hits_unclosed = core
        .list_ideas(ListIdeasQuery {
            q: Some("\"unclosed".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert!(hits_unclosed.is_empty());

    let hits_hyphen = core
        .list_ideas(ListIdeasQuery {
            q: Some("foo-bar".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hits_hyphen.len(), 1);

    // Tag filter & update
    let by_tag = core
        .list_ideas(ListIdeasQuery {
            tag: Some("#RUST".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(by_tag.len(), 1);

    let updated = core
        .update_idea(
            &idea1.id,
            UpdateIdeaRequest {
                status: Some(IdeaStatus::Inbox),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.status, IdeaStatus::Inbox);

    // Remote dedup by remote_seq
    let remote = RelayIdeaDto {
        id: "remote-1".to_string(),
        seq: 42,
        title: "Mobile quick capture".to_string(),
        body: "From phone".to_string(),
        tags: vec!["#Mobile".to_string()],
        source_device: Some("iphone".to_string()),
        status: IdeaStatus::Inbox,
        created_at: Utc::now().to_rfc3339(),
    };
    let r1 = core.upsert_remote_idea(remote.clone()).unwrap();
    let r2 = core.upsert_remote_idea(remote).unwrap();
    assert_eq!(r1.id, r2.id);

    // Transactional incubate_idea
    let incubated = core
        .incubate_idea(
            &idea1.id,
            IncubateIdeaRequest {
                slug: Some("work-platform-demo".to_string()),
                initial_status: Some(ProjectStatus::InProgress),
                next_action: Some("Implement M2 sync".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(incubated.idea.status, IdeaStatus::Incubated);
    assert_eq!(
        incubated.idea.incubated_project_id.as_deref(),
        Some(incubated.project.id.as_str())
    );
    assert!(tmp
        .path()
        .join("projects")
        .join("work-platform-demo")
        .join("STATUS.md")
        .exists());

    // Double incubation returns Conflict
    let err = core
        .incubate_idea(&idea1.id, IncubateIdeaRequest::default())
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Conflict);

    // Rollback symmetry on conflict during incubation
    let conflict_err = core
        .incubate_idea(
            &r1.id,
            IncubateIdeaRequest {
                slug: Some("work-platform-demo".to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(conflict_err.kind(), ErrorKind::Conflict);
    assert_eq!(core.get_idea(&r1.id).unwrap().status, IdeaStatus::Inbox);

    core.delete_idea(&r1.id).unwrap();
    assert_eq!(
        core.get_idea(&r1.id).unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn f04_projects_double_option_clear_and_windows_path_matching() {
    let tmp = TempDir::new().unwrap();
    let repo_dir = tmp.path().join("Work").join("Repo");
    let sub_dir = repo_dir.join("src");
    let sibling_dir = tmp.path().join("Work").join("Repo2");
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::create_dir_all(&sibling_dir).unwrap();

    let core = WpCore::open(tmp.path()).unwrap();

    // Quick command limit validation (>8 rejected)
    let too_many_cmds: Vec<QuickCommand> = (0..9)
        .map(|i| QuickCommand {
            label: format!("cmd{i}"),
            command: "echo hi".to_string(),
        })
        .collect();
    let err = core
        .create_project(CreateProjectRequest {
            name: "Invalid".to_string(),
            quick_commands: too_many_cmds,
            slug: None,
            description: None,
            status: None,
            next_action: None,
            local_path: None,
        })
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);

    let proj = core
        .create_project(CreateProjectRequest {
            name: "Repo Project".to_string(),
            slug: Some("repo-proj".to_string()),
            description: Some("Desc".to_string()),
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Initial action".to_string()),
            local_path: Some(repo_dir.to_string_lossy().into_owned()),
            quick_commands: vec![QuickCommand {
                label: "Test".to_string(),
                command: "cargo test".to_string(),
            }],
        })
        .unwrap();

    // JSON double-option: omitted preserves next_action; explicit null clears it
    let patch_keep: UpdateProjectRequest = serde_json::from_str(r#"{"name": "Renamed"}"#).unwrap();
    let p1 = core.update_project(&proj.id, patch_keep).unwrap();
    assert_eq!(p1.next_action.as_deref(), Some("Initial action"));
    assert_eq!(p1.last_activity_at, proj.last_activity_at);

    let patch_clear: UpdateProjectRequest =
        serde_json::from_str(r#"{"next_action": null}"#).unwrap();
    let p2 = core.update_project(&proj.id, patch_clear).unwrap();
    assert_eq!(p2.next_action, None);

    // Path matching: exact, forward slash, \\?\ prefix, and subdirectory
    let resolved_sub = core.resolve_project(&sub_dir.to_string_lossy()).unwrap();
    assert_eq!(resolved_sub.id, proj.id);

    let slash_path = repo_dir.to_string_lossy().replace('\\', "/");
    let resolved_slash = core.resolve_project(&format!("{slash_path}/")).unwrap();
    assert_eq!(resolved_slash.id, proj.id);

    if cfg!(windows) {
        let verbatim = format!(r"\\?\{}", repo_dir.display());
        let resolved_verb = core.resolve_project(&verbatim).unwrap();
        assert_eq!(resolved_verb.id, proj.id);
    }

    // Sibling prefix collision MUST NOT match
    let sibling_err = core
        .resolve_project(&sibling_dir.to_string_lossy())
        .unwrap_err();
    assert_eq!(sibling_err.kind(), ErrorKind::NotFound);

    // list_projects filtering
    let listed = core
        .list_projects(ListProjectsQuery {
            status: Some(ProjectStatus::InProgress),
            stalled_only: Some(false),
            q: Some("Renamed".to_string()),
        })
        .unwrap();
    assert_eq!(listed.len(), 1);
}

#[test]
fn f05_f06_f07_analytics_capsule_stall_review_and_changelog() {
    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path()).unwrap();

    // stale_days < 1 rejected
    let bad_cfg = core
        .update_settings(UpdateSettingsRequest {
            stale_days: Some(0),
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(bad_cfg.kind(), ErrorKind::Validation);

    let p_in_prog = core
        .create_project(CreateProjectRequest {
            name: "Active Stalled Check".to_string(),
            slug: Some("active-check".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Keep moving".to_string()),
            local_path: None,
            quick_commands: vec![QuickCommand {
                label: "Check".to_string(),
                command: "cargo check".to_string(),
            }],
        })
        .unwrap();

    let p_paused = core
        .create_project(CreateProjectRequest {
            name: "Paused Check".to_string(),
            slug: Some("paused-check".to_string()),
            description: None,
            status: Some(ProjectStatus::Paused),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();

    // Backdate last_activity_at directly in SQLite to test stale boundary precisely
    {
        let conn = core.conn().unwrap();
        let six_days_ago = (Utc::now() - Duration::days(6)).to_rfc3339();
        let thirty_days_ago = (Utc::now() - Duration::days(30)).to_rfc3339();
        conn.execute(
            "UPDATE projects SET last_activity_at = ?1 WHERE id = ?2",
            rusqlite::params![six_days_ago, p_in_prog.id],
        )
        .unwrap();
        conn.execute(
            "UPDATE projects SET last_activity_at = ?1 WHERE id = ?2",
            rusqlite::params![thirty_days_ago, p_paused.id],
        )
        .unwrap();
    }

    // 6 days < default 7 => not stalled; paused at 30 days => never stalled
    assert!(!core.resolve_project("active-check").unwrap().stalled);
    assert!(!core.resolve_project("paused-check").unwrap().stalled);

    // 7 days >= 7 => stalled = true
    {
        let conn = core.conn().unwrap();
        let seven_days_ago = (Utc::now() - Duration::days(7)).to_rfc3339();
        conn.execute(
            "UPDATE projects SET last_activity_at = ?1 WHERE id = ?2",
            rusqlite::params![seven_days_ago, p_in_prog.id],
        )
        .unwrap();
    }
    let stalled_proj = core.resolve_project("active-check").unwrap();
    assert!(stalled_proj.stalled);
    assert_eq!(stalled_proj.stale_days, 7);

    // Handoff + capsule + analytics + review + idempotent changelog
    core.handoff_update(HandoffUpdateInput {
        project_slug_or_path: "active-check".to_string(),
        summary_lines: vec![
            "Built core module".to_string(),
            "Added analytics aggregation".to_string(),
            "Verified capsule budget".to_string(),
        ],
        next_action: Some("Wire wp-hub".to_string()),
        client_source: ClientSource::Claude.as_str().to_string(),
        decision: Some("Keep SQLite WAL".to_string()),

        context: None,
    })
    .unwrap();

    let capsule = core.generate_handoff_capsule("active-check").unwrap();
    assert!(capsule.char_count <= 1800);
    assert!(capsule.line_count <= 25);
    assert!(capsule.capsule_text.contains("Wire wp-hub"));
    assert!(capsule.capsule_text.contains("cargo check"));

    let p_ana = core.project_analytics("active-check", Some(7)).unwrap();
    assert_eq!(p_ana.activity_series.len(), 7);
    assert_eq!(p_ana.total_handoffs, 1);
    assert_eq!(p_ana.client_distribution.len(), 6);

    let g_ana = core.global_analytics(Some(7)).unwrap();
    assert_eq!(g_ana.projects_by_status.len(), 5);
    assert_eq!(g_ana.client_activity.len(), 6);
    assert_eq!(g_ana.activity_over_time.len(), 7);
    let claude_entry = g_ana
        .client_activity
        .iter()
        .find(|c| c.client_source == ClientSource::Claude)
        .unwrap();
    assert_eq!(claude_entry.handoffs, 1);

    let review = core
        .generate_output_review_card("active-check", Some(14))
        .unwrap();
    assert_eq!(review.recent_handoffs.len(), 1);
    assert!(!review.highlights.is_empty());

    let c1 = core
        .export_changelog("active-check", ExportChangelogRequest::default())
        .unwrap();
    let c2 = core
        .export_changelog("active-check", ExportChangelogRequest::default())
        .unwrap();
    assert_eq!(c1.markdown, c2.markdown);
    assert!(c1.markdown.contains("Built core module"));
    assert!(c1.markdown.contains("Keep SQLite WAL"));
}

#[test]
fn f12_git_unborn_head_wip_and_rollback() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let non_git_dir = tmp.path().join("plain");
    let unborn_repo = tmp.path().join("unborn-repo");
    std::fs::create_dir_all(&non_git_dir).unwrap();
    std::fs::create_dir_all(&unborn_repo).unwrap();
    init_test_git_repo(&unborn_repo);

    let core = WpCore::open(&data_dir).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Plain".to_string(),
        slug: Some("plain".to_string()),
        description: None,
        status: None,
        next_action: None,
        local_path: Some(non_git_dir.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();
    assert!(!core.git_status("plain").unwrap().is_git_repo);

    // Unborn HEAD with untracked CJK/space file
    std::fs::write(unborn_repo.join("notes 测试.txt"), "v1 content\n").unwrap();
    core.create_project(CreateProjectRequest {
        name: "Unborn".to_string(),
        slug: Some("unborn".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: Some(unborn_repo.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();

    let st = core.git_status("unborn").unwrap();
    assert!(st.is_git_repo);
    assert!(st.dirty);
    assert_eq!(st.untracked, 1);

    let wip = core
        .git_wip(
            "unborn",
            CreateWipRequest {
                message: Some("before risky edit".to_string()),
            },
        )
        .unwrap();
    assert!(wip.wip_ref.starts_with("refs/wp-wip/"));

    // Mutate file + create junk untracked file
    std::fs::write(unborn_repo.join("notes 测试.txt"), "broken edit\n").unwrap();
    std::fs::write(unborn_repo.join("extra_junk.txt"), "junk").unwrap();

    let rb = core
        .git_wip_rollback(
            "unborn",
            RollbackWipRequest {
                wip_ref: Some(wip.wip_ref),
                clean_extra_untracked: true,
            },
        )
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(unborn_repo.join("notes 测试.txt")).unwrap(),
        "v1 content\n"
    );
    assert!(!unborn_repo.join("extra_junk.txt").exists());
    assert!(rb.status.is_git_repo);
}

#[test]
fn f14_f15_context_budget_slim_and_knowledge_promotion() {
    let tmp = TempDir::new().unwrap();
    let cfg = AppConfig {
        context_budget_tokens: 100,
        ..Default::default()
    };
    let core = WpCore::open_with_config(tmp.path(), cfg).unwrap();

    assert_eq!(estimate_tokens(""), 0);
    assert_eq!(estimate_tokens("中文测试abcd"), 7);
    assert_eq!(estimate_tokens(&"a".repeat(100)), 25);
    assert_eq!(estimate_tokens(&"中".repeat(100)), 150);

    core.create_project(CreateProjectRequest {
        name: "Slim Proj".to_string(),
        slug: Some("slim-proj".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: None,
        quick_commands: vec![],
    })
    .unwrap();

    let memory_path = tmp
        .path()
        .join("projects")
        .join("slim-proj")
        .join("MEMORY.md");
    let old_ts = (Utc::now() - Duration::days(30)).to_rfc3339();
    let new_ts1 = (Utc::now() - Duration::days(1)).to_rfc3339();
    let new_ts2 = Utc::now().to_rfc3339();
    let memory_body = format!(
        "# Memory: Slim Proj\n\n## Entries\n\n### [{old_ts}] Old Note\nLegacy details {}\n\n### [{new_ts1}] Recent One\nKeep me one\n\n### [{new_ts2}] Recent Two\nKeep me two\n",
        "x".repeat(450)
    );
    std::fs::write(&memory_path, &memory_body).unwrap();

    let health = core.context_health("slim-proj").unwrap();
    assert!(health.needs_slimming);

    // Dry-run leaves file untouched
    let dry = core
        .slim_context(
            "slim-proj",
            SlimContextRequest {
                keep_last_n: Some(2),
                max_age_days: Some(14),
                dry_run: true,
            },
        )
        .unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.archived_entries, 1);
    assert_eq!(std::fs::read_to_string(&memory_path).unwrap(), memory_body);

    // Real slim
    let real = core
        .slim_context(
            "slim-proj",
            SlimContextRequest {
                keep_last_n: Some(2),
                max_age_days: Some(14),
                dry_run: false,
            },
        )
        .unwrap();
    assert!(!real.dry_run);
    assert_eq!(real.archived_entries, 1);
    assert!(real.after_chars < real.before_chars);
    assert!(!real.archive_files.is_empty());

    let arch_file = tmp
        .path()
        .join("projects")
        .join("slim-proj")
        .join(&real.archive_files[0]);
    assert!(arch_file.exists());
    assert!(std::fs::read_to_string(&arch_file)
        .unwrap()
        .contains("Legacy details"));

    // Idempotent second run
    let again = core
        .slim_context(
            "slim-proj",
            SlimContextRequest {
                keep_last_n: Some(2),
                max_age_days: Some(14),
                dry_run: false,
            },
        )
        .unwrap();
    assert_eq!(again.archived_entries, 0);

    // F15: Knowledge promotion (GlobalRule + Skill + dedup + invalid skill rejection)
    let promo_rule = core
        .promote_knowledge(
            "slim-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Always run cargo fmt and clippy before handoff.".to_string(),
                target_kind: PromotionTargetKind::GlobalRule,
                skill_name: None,
                title: Some("Pre-Handoff Checks".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(!promo_rule.deduplicated);
    let global_rules =
        std::fs::read_to_string(tmp.path().join("ssot").join("global_rules.md")).unwrap();
    assert!(global_rules.contains("Always run cargo fmt and clippy before handoff."));

    let promo_dup = core
        .promote_knowledge(
            "slim-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Always run cargo fmt and clippy before handoff.".to_string(),
                target_kind: PromotionTargetKind::GlobalRule,
                skill_name: None,
                title: Some("Pre-Handoff Checks".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(promo_dup.deduplicated);

    let promo_skill = core
        .promote_knowledge(
            "slim-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Decisions,
                entry_text: "Use isolated GIT_INDEX_FILE for WIP commits.".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("git-wip-guard".to_string()),
                title: Some("Git WIP Guard".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(Path::new(&promo_skill.target_path).exists());

    let bad_skill = core
        .promote_knowledge(
            "slim-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Decisions,
                entry_text: "bad".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("../escape".to_string()),
                title: None,
                trigger_sync: false,
            },
        )
        .unwrap_err();
    assert_eq!(bad_skill.kind(), ErrorKind::PathSafety);
}

#[test]
fn mcp_end_to_end_contracts_and_sync_adapter() {
    let tmp = TempDir::new().unwrap();
    let adapter = Arc::new(RecordingSyncAdapter::new());
    let core = WpCore::open(tmp.path())
        .unwrap()
        .with_sync_adapter(adapter.clone());

    let cap = core
        .capture_idea(CaptureIdeaInput {
            title: "MCP Idea".to_string(),
            body: Some("Cross-client handoff flow".to_string()),
            tags: Some(vec!["mcp".to_string()]),
            project_hint: Some("mcp-proj".to_string()),
        })
        .unwrap();

    core.incubate_idea(
        &cap.idea_id,
        IncubateIdeaRequest {
            slug: Some("mcp-proj".to_string()),
            initial_status: Some(ProjectStatus::InProgress),
            ..Default::default()
        },
    )
    .unwrap();

    let handoff = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "mcp-proj".to_string(),
            summary_lines: vec![
                "Line one implemented".to_string(),
                "Line two tested".to_string(),
                "Line three verified".to_string(),
            ],
            next_action: Some("Proceed to M2".to_string()),
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: Some("Zero HTTP in wp-core".to_string()),

            context: None,
        })
        .unwrap();
    assert!(handoff.status_updated);
    assert_eq!(handoff.synced_targets, vec!["mock://mcp-proj/AGENTS.md"]);

    let calls = adapter.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let block_lines = calls[0].1.lines().count();
    assert!(
        (15..=25).contains(&block_lines),
        "rendered handoff block must be 15..=25 lines, got {block_lines}"
    );
    drop(calls);

    let ctx = core
        .get_project_context(GetProjectContextInput {
            project_slug_or_path: "mcp-proj".to_string(),
        })
        .unwrap();
    assert_eq!(ctx.project.slug, "mcp-proj");
    assert_eq!(ctx.pending_next_action.as_deref(), Some("Proceed to M2"));
    assert_eq!(ctx.recent_handoffs.len(), 1);

    let mem_hits = core
        .search_memory(SearchMemoryInput {
            query: "Zero HTTP".to_string(),
            scope: Some(MemorySearchScope::All),
            project_id: None,
            limit: Some(10),
        })
        .unwrap();
    assert!(!mem_hits.hits.is_empty());

    // Sessions scope returns gracefully empty in M1
    let sess_hits = core
        .search_memory(SearchMemoryInput {
            query: "anything".to_string(),
            scope: Some(MemorySearchScope::Sessions),
            project_id: None,
            limit: None,
        })
        .unwrap();
    assert!(sess_hits.hits.is_empty());
}

#[test]
fn f12_committed_repo_snapshot_head_rollback_and_capsule_cap() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let repo_dir = tmp.path().join("committed-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    init_test_git_repo(&repo_dir);

    std::fs::write(repo_dir.join("main.rs"), "fn main() {}\n").unwrap();
    run_git(&repo_dir, &["add", "."]);
    run_git(&repo_dir, &["commit", "-m", "init"]);

    let core = WpCore::open(&data_dir).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Committed Repo".to_string(),
        slug: Some("committed-repo".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: Some("x".repeat(600)),
        local_path: Some(repo_dir.to_string_lossy().into_owned()),
        quick_commands: vec![QuickCommand {
            label: "Test".to_string(),
            command: "cargo test".to_string(),
        }],
    })
    .unwrap();

    // Modify tracked file and add untracked file
    std::fs::write(
        repo_dir.join("main.rs"),
        "fn main() { println!(\"changed\"); }\n",
    )
    .unwrap();
    std::fs::write(repo_dir.join("temp_untracked.txt"), "temp\n").unwrap();

    let snap = core
        .git_snapshot("committed-repo", Some("pre-edit check".to_string()))
        .unwrap();
    assert!(snap.dirty);
    assert_eq!(snap.changed_files, 2);

    // Long handoff lines still stay within MAX_CAPSULE_CHARS (1800) and MAX_CAPSULE_LINES (25)
    core.handoff_update(HandoffUpdateInput {
        project_slug_or_path: "committed-repo".to_string(),
        summary_lines: vec![
            "a".repeat(500),
            "b".repeat(500),
            "c".repeat(500),
            "d".repeat(500),
        ],
        next_action: None,
        client_source: ClientSource::Antigravity.as_str().to_string(),
        decision: None,

        context: None,
    })
    .unwrap();
    let cap = core.generate_handoff_capsule("committed-repo").unwrap();
    assert!(cap.char_count <= 1800, "char_count={}", cap.char_count);
    assert!(cap.line_count <= 25, "line_count={}", cap.line_count);

    // Rollback to HEAD cleans both tracked edits and untracked files
    let rb = core.git_head_rollback("committed-repo").unwrap();
    assert!(!rb.status.dirty);
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("main.rs")).unwrap(),
        "fn main() {}\n"
    );
    assert!(!repo_dir.join("temp_untracked.txt").exists());
}

#[test]
fn regression_concurrent_open_on_fresh_data_root() {
    use std::sync::Barrier;

    for round in 0..5 {
        let tmp = TempDir::new().unwrap();
        let threads = 8usize;
        let barrier = Arc::new(Barrier::new(threads));
        let mut handles = Vec::with_capacity(threads);

        for _ in 0..threads {
            let root = tmp.path().to_path_buf();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                let core = WpCore::open(&root)?;
                let conn = core.conn()?;
                let mode: String = conn.query_row("PRAGMA journal_mode;", [], |r| r.get(0))?;
                assert_eq!(mode.to_lowercase(), "wal");
                Ok::<(), wp_core::WpError>(())
            }));
        }

        for (idx, h) in handles.into_iter().enumerate() {
            let res = h.join().unwrap();
            assert!(
                res.is_ok(),
                "round {round} thread {idx} WpCore::open failed: {:?}",
                res.err()
            );
        }
    }
}

#[test]
fn regression_slim_and_archive_preserves_pinned_and_undated_entries() {
    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path()).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Pinned Memory".to_string(),
        slug: Some("pinned-mem".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: None,
        quick_commands: vec![],
    })
    .unwrap();

    let memory_path = tmp
        .path()
        .join("projects")
        .join("pinned-mem")
        .join("MEMORY.md");
    let old_ts = (Utc::now() - Duration::days(30)).to_rfc3339();
    let new_ts = Utc::now().to_rfc3339();
    let body = format!(
        "# Memory: Pinned Memory\n\n## Entries\n\n- Always keep this pinned note\n- Second pinned bullet\n\n### Manual Note Without Timestamp\nImportant hand-written rule\n\n### [{old_ts}] Old Entry\nArchive me {}\n\n### [{new_ts}] Recent Entry\nKeep recent\n",
        "z".repeat(300)
    );
    std::fs::write(&memory_path, &body).unwrap();

    let res = core
        .slim_context(
            "pinned-mem",
            SlimContextRequest {
                keep_last_n: Some(1),
                max_age_days: Some(14),
                dry_run: false,
            },
        )
        .unwrap();
    assert_eq!(res.archived_entries, 1);

    let after = std::fs::read_to_string(&memory_path).unwrap();
    assert!(after.contains("- Always keep this pinned note"));
    assert!(after.contains("- Second pinned bullet"));
    assert!(after.contains("### Manual Note Without Timestamp"));
    assert!(after.contains("Important hand-written rule"));
    assert!(after.contains("Keep recent"));
    assert!(!after.contains("Archive me"));

    let arch_path = tmp
        .path()
        .join("projects")
        .join("pinned-mem")
        .join(&res.archive_files[0]);
    let archived = std::fs::read_to_string(&arch_path).unwrap();
    assert!(archived.contains("Archive me"));
    assert!(!archived.contains("Manual Note Without Timestamp"));
    assert!(!archived.contains("Always keep this pinned note"));

    // Idempotent second run
    let res2 = core
        .slim_context(
            "pinned-mem",
            SlimContextRequest {
                keep_last_n: Some(1),
                max_age_days: Some(14),
                dry_run: false,
            },
        )
        .unwrap();
    assert_eq!(res2.archived_entries, 0);
    assert_eq!(std::fs::read_to_string(&memory_path).unwrap(), after);
}

#[test]
fn regression_git_wip_rollback_staged_post_wip_and_empty_tree() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let committed_repo = tmp.path().join("committed");
    let empty_unborn_repo = tmp.path().join("empty-unborn");
    std::fs::create_dir_all(&committed_repo).unwrap();
    std::fs::create_dir_all(&empty_unborn_repo).unwrap();
    init_test_git_repo(&committed_repo);
    init_test_git_repo(&empty_unborn_repo);

    std::fs::write(committed_repo.join("base.txt"), "base\n").unwrap();
    run_git(&committed_repo, &["add", "."]);
    run_git(&committed_repo, &["commit", "-m", "init"]);

    let core = WpCore::open(&data_dir).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Committed".to_string(),
        slug: Some("committed".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: Some(committed_repo.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();
    core.create_project(CreateProjectRequest {
        name: "Empty Unborn".to_string(),
        slug: Some("empty-unborn".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: Some(empty_unborn_repo.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();

    // 1. Post-WIP staged file must not leave .git/index in AD dirty state
    let wip1 = core
        .git_wip("committed", CreateWipRequest::default())
        .unwrap();
    std::fs::write(committed_repo.join("staged_extra.txt"), "extra\n").unwrap();
    run_git(&committed_repo, &["add", "staged_extra.txt"]);

    let rb1 = core
        .git_wip_rollback(
            "committed",
            RollbackWipRequest {
                wip_ref: Some(wip1.wip_ref),
                clean_extra_untracked: true,
            },
        )
        .unwrap();
    assert!(!committed_repo.join("staged_extra.txt").exists());
    assert!(
        !rb1.status.dirty,
        "expected clean status, got: {:?}",
        rb1.status
    );
    assert_eq!(rb1.status.staged, 0);

    // 2. Empty-tree WIP rollback on completely clean unborn repo succeeds
    let wip_empty = core
        .git_wip("empty-unborn", CreateWipRequest::default())
        .unwrap();
    let rb_empty_clean = core
        .git_wip_rollback(
            "empty-unborn",
            RollbackWipRequest {
                wip_ref: Some(wip_empty.wip_ref.clone()),
                clean_extra_untracked: true,
            },
        )
        .unwrap();
    assert!(!rb_empty_clean.status.dirty);

    // 3. Empty-tree WIP rollback cleans both post-WIP staged and untracked files
    std::fs::write(empty_unborn_repo.join("post_staged.txt"), "s\n").unwrap();
    run_git(&empty_unborn_repo, &["add", "post_staged.txt"]);
    std::fs::write(empty_unborn_repo.join("post_untracked.txt"), "u\n").unwrap();

    let rb_empty_dirty = core
        .git_wip_rollback(
            "empty-unborn",
            RollbackWipRequest {
                wip_ref: Some(wip_empty.wip_ref),
                clean_extra_untracked: true,
            },
        )
        .unwrap();
    assert!(!empty_unborn_repo.join("post_staged.txt").exists());
    assert!(!empty_unborn_repo.join("post_untracked.txt").exists());
    assert!(!rb_empty_dirty.status.dirty);
}

#[test]
fn regression_handoff_line_count_spec_and_embedded_newline_cap() {
    let tmp = TempDir::new().unwrap();
    let adapter = Arc::new(RecordingSyncAdapter::new());
    let core = WpCore::open(tmp.path())
        .unwrap()
        .with_sync_adapter(adapter.clone());

    core.create_project(CreateProjectRequest {
        name: "Newline\nProject".to_string(),
        slug: Some("newline-proj".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: Some("Initial\nNext".to_string()),
        local_path: None,
        quick_commands: vec![QuickCommand {
            label: "Cmd\nOne".to_string(),
            command: "echo\nhi".to_string(),
        }],
    })
    .unwrap();

    // Enforce 3..=5 lines strictly
    for invalid in [
        vec![],
        vec!["one".to_string()],
        vec!["one".to_string(), "two".to_string()],
        vec![
            "1".to_string(),
            "2".to_string(),
            "3".to_string(),
            "4".to_string(),
            "5".to_string(),
            "6".to_string(),
        ],
    ] {
        let err = core
            .handoff_update(HandoffUpdateInput {
                project_slug_or_path: "newline-proj".to_string(),
                summary_lines: invalid,
                next_action: None,
                client_source: ClientSource::Manual.as_str().to_string(),
                decision: None,

                context: None,
            })
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Validation);
    }

    // Embedded newlines in all single-line fields must still obey <= 25 line cap
    let out = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "newline-proj".to_string(),
            summary_lines: vec![
                "a\nb\nc\nd\ne\nf\ng".to_string(),
                "h\r\ni\nj\nk".to_string(),
                "l\nm\nn\no".to_string(),
            ],
            next_action: Some("next1\nnext2\nnext3\nnext4".to_string()),
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: Some("dec1\ndec2\ndec3\ndec4".to_string()),

            context: None,
        })
        .unwrap();

    assert!(out.capsule.split('\n').count() <= 25);
    let cap = core.generate_handoff_capsule("newline-proj").unwrap();
    assert!(cap.line_count <= 25);
    assert!(cap.capsule_text.split('\n').count() <= 25);

    let calls = adapter.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let block = &calls[0].1;
    let block_lines = block.split('\n').count();
    assert!(
        (15..=25).contains(&block_lines),
        "rendered block must be 15..=25 lines, got {block_lines}:\n{block}"
    );
}

#[test]
fn regression_promote_knowledge_collision_concurrency_and_yaml_quoting() {
    use std::sync::Barrier;

    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path()).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Knowledge Proj".to_string(),
        slug: Some("know-proj".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: None,
        quick_commands: vec![],
    })
    .unwrap();

    // 1. Colliding titles with distinct bodies must NOT overwrite each other
    core.promote_knowledge(
        "know-proj",
        PromoteKnowledgeRequest {
            source_file: KnowledgeSourceFile::Memory,
            entry_text: "First distinct rule body".to_string(),
            target_kind: PromotionTargetKind::GlobalRule,
            skill_name: None,
            title: Some("Rule: Foo!".to_string()),
            trigger_sync: false,
        },
    )
    .unwrap();
    core.promote_knowledge(
        "know-proj",
        PromoteKnowledgeRequest {
            source_file: KnowledgeSourceFile::Memory,
            entry_text: "Second completely different rule body".to_string(),
            target_kind: PromotionTargetKind::GlobalRule,
            skill_name: None,
            title: Some("Rule Foo".to_string()),
            trigger_sync: false,
        },
    )
    .unwrap();

    let rules_text =
        std::fs::read_to_string(tmp.path().join("ssot").join("global_rules.md")).unwrap();
    assert!(rules_text.contains("First distinct rule body"));
    assert!(rules_text.contains("Second completely different rule body"));

    // 2. Skill YAML description quoting when title has ':' and '#'
    let skill_res = core
        .promote_knowledge(
            "know-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Decisions,
                entry_text: "Always verify quotes.".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("yaml-quote-check".to_string()),
                title: Some("Rule: Always #verify".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    let skill_md = std::fs::read_to_string(&skill_res.target_path).unwrap();
    assert!(skill_md.contains("description: \"Rule: Always #verify\""));

    // 3. 4-thread concurrent promote_knowledge deduplication race
    let threads = 4usize;
    let barrier = Arc::new(Barrier::new(threads));
    let mut handles = Vec::with_capacity(threads);
    for _ in 0..threads {
        let root = tmp.path().to_path_buf();
        let b = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let c = WpCore::open(&root).unwrap();
            b.wait();
            c.promote_knowledge(
                "know-proj",
                PromoteKnowledgeRequest {
                    source_file: KnowledgeSourceFile::Memory,
                    entry_text: "Concurrent promotion body".to_string(),
                    target_kind: PromotionTargetKind::GlobalRule,
                    skill_name: None,
                    title: Some("Concurrent Rule".to_string()),
                    trigger_sync: false,
                },
            )
        }));
    }

    let mut non_dedup = 0usize;
    let mut dedup = 0usize;
    for h in handles {
        let resp = h.join().unwrap().unwrap();
        if resp.deduplicated {
            dedup += 1;
        } else {
            non_dedup += 1;
        }
    }
    assert_eq!(non_dedup, 1);
    assert_eq!(dedup, 3);
}

#[test]
fn regression_remote_idea_title_limit_and_search_memory_balance() {
    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path()).unwrap();

    // 1. upsert_remote_idea enforces 1..=200 char title
    let too_long = core
        .upsert_remote_idea(RelayIdeaDto {
            id: "r-long".to_string(),
            seq: 100,
            title: "x".repeat(201),
            body: String::new(),
            tags: vec![],
            source_device: None,
            status: IdeaStatus::Inbox,
            created_at: Utc::now().to_rfc3339(),
        })
        .unwrap_err();
    assert_eq!(too_long.kind(), ErrorKind::Validation);

    let ok_200 = core
        .upsert_remote_idea(RelayIdeaDto {
            id: "r-200".to_string(),
            seq: 101,
            title: "x".repeat(200),
            body: String::new(),
            tags: vec![],
            source_device: None,
            status: IdeaStatus::Inbox,
            created_at: Utc::now().to_rfc3339(),
        })
        .unwrap();
    assert_eq!(ok_200.title.chars().count(), 200);

    // 2. search_memory balances Ideas vs Memory/Decisions and filters by project_id
    core.create_project(CreateProjectRequest {
        name: "Alpha".to_string(),
        slug: Some("alpha".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: None,
        quick_commands: vec![],
    })
    .unwrap();
    core.create_project(CreateProjectRequest {
        name: "Beta".to_string(),
        slug: Some("beta".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: None,
        quick_commands: vec![],
    })
    .unwrap();

    std::fs::write(
        tmp.path().join("projects").join("alpha").join("MEMORY.md"),
        "# Memory: Alpha\n\n## Entries\n\n- sharedtoken alpha memory note\n",
    )
    .unwrap();
    std::fs::write(
        tmp.path()
            .join("projects")
            .join("alpha")
            .join("DECISIONS.md"),
        "# Decisions: Alpha\n\n## Entries\n\n- sharedtoken alpha decision note\n",
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("projects").join("beta").join("MEMORY.md"),
        "# Memory: Beta\n\n## Entries\n\n- sharedtoken beta memory note\n",
    )
    .unwrap();

    for i in 0..8 {
        core.create_idea(CreateIdeaRequest {
            title: Some(format!("sharedtoken idea {i}")),
            project_hint: Some(if i % 2 == 0 { "alpha" } else { "beta" }.to_string()),
            ..Default::default()
        })
        .unwrap();
    }

    let balanced = core
        .search_memory(SearchMemoryInput {
            query: "sharedtoken".to_string(),
            scope: Some(MemorySearchScope::All),
            project_id: None,
            limit: Some(6),
        })
        .unwrap();
    assert_eq!(balanced.hits.len(), 6);
    assert!(balanced.hits.iter().any(|h| h.source_type == "idea"));
    assert!(balanced.hits.iter().any(|h| h.source_type == "memory"));
    assert!(balanced.hits.iter().any(|h| h.source_type == "decisions"));

    let alpha_only = core
        .search_memory(SearchMemoryInput {
            query: "sharedtoken".to_string(),
            scope: Some(MemorySearchScope::All),
            project_id: Some("alpha".to_string()),
            limit: Some(10),
        })
        .unwrap();
    assert!(!alpha_only.hits.is_empty());
    assert!(alpha_only
        .hits
        .iter()
        .all(|h| h.project_slug.as_deref() == Some("alpha")));
}

fn sha256_file(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).unwrap();
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    hex::encode(hasher.finalize())
}

fn create_dir_junction_or_symlink(link: &Path, target: &Path) {
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    #[cfg(windows)]
    {
        let out = Command::new("cmd")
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

fn encode_zstd_raw_frame(payload: &[u8]) -> Vec<u8> {
    // Valid RFC 8878 Zstandard frame using raw uncompressed blocks (max 128 KiB per block)
    let mut out = Vec::new();
    // Magic number
    out.extend_from_slice(&[0x28, 0xB5, 0x2F, 0xFD]);
    // Frame_Header_Descriptor = 0x00 (no single segment, no checksum, no dict),
    // Window_Descriptor = 0x40 (Exponent=8 => windowSize = 256 KiB >= 128 KiB max raw block)
    out.push(0x00);
    out.push(0x40);

    const MAX_RAW_BLOCK: usize = 128 * 1024;
    if payload.is_empty() {
        let header: u32 = 1; // Last_Block=1, Block_Type=0 (Raw), Block_Size=0
        out.extend_from_slice(&header.to_le_bytes()[..3]);
        return out;
    }

    let chunks: Vec<&[u8]> = payload.chunks(MAX_RAW_BLOCK).collect();
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = if idx + 1 == chunks.len() { 1u32 } else { 0u32 };
        let header: u32 = ((chunk.len() as u32) << 3) | is_last;
        out.extend_from_slice(&header.to_le_bytes()[..3]);
        out.extend_from_slice(chunk);
    }
    out
}

#[test]
fn f08_skill_discovery_junctions_nested_frontmatter_and_lossless_import() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sync::{
        DiscoverSkillsRequest, ImportSkillsRequest, UpdateGlobalRulesRequest,
    };

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let roots_dir = tmp.path().join("clients");

    let agents_skills = roots_dir.join(".agents").join("skills");
    let gemini_root = roots_dir.join(".gemini");
    let codex_home = roots_dir.join(".codex");
    let claude_home = roots_dir.join(".claude");
    let hermes_skills = roots_dir.join(".hermes").join("skills");

    // 1. Primary hub skill with subdir + binary asset
    let alpha_dir = agents_skills.join("alpha-tool");
    std::fs::create_dir_all(alpha_dir.join("scripts")).unwrap();
    std::fs::create_dir_all(alpha_dir.join("assets")).unwrap();
    let alpha_skill_md =
        b"---\nname: alpha-tool\ndescription: \"Quoted: #alpha tool\"\n---\n\n# Alpha\n";
    let alpha_script = b"#!/bin/sh\necho alpha\n";
    let alpha_bin: Vec<u8> = vec![0x00, 0xFF, 0x13, 0x37, 0xDE, 0xAD, 0xBE, 0xEF];
    std::fs::write(alpha_dir.join("SKILL.md"), alpha_skill_md).unwrap();
    std::fs::write(alpha_dir.join("scripts").join("run.sh"), alpha_script).unwrap();
    std::fs::write(alpha_dir.join("assets").join("icon.bin"), &alpha_bin).unwrap();

    // 2. Antigravity skill with folded YAML block scalar (>-)
    let ag_skill = gemini_root
        .join("config")
        .join("skills")
        .join("zh-academic");
    std::fs::create_dir_all(&ag_skill).unwrap();
    std::fs::write(
        ag_skill.join("SKILL.md"),
        "---\nname: zh-academic\ndescription: >-\n  Write EI journal papers\n  with CNKI terms.\n---\nBody\n",
    )
    .unwrap();

    // 3. Codex .system skill with marker (MUST be skipped)
    let sys_skill = codex_home.join("skills").join(".system").join("sys-helper");
    std::fs::create_dir_all(&sys_skill).unwrap();
    std::fs::write(
        codex_home
            .join("skills")
            .join(".system")
            .join(".codex-system-skills.marker"),
        "",
    )
    .unwrap();
    std::fs::write(
        sys_skill.join("SKILL.md"),
        "---\nname: sys-helper\ndescription: Internal\n---\n",
    )
    .unwrap();

    // Also a marker inside non-dot folder
    let marked_dir = codex_home.join("skills").join("internal-marked");
    std::fs::create_dir_all(&marked_dir).unwrap();
    std::fs::write(marked_dir.join(".codex-system-skills.marker"), "").unwrap();
    std::fs::write(
        marked_dir.join("SKILL.md"),
        "---\nname: internal-marked\ndescription: Skip me\n---\n",
    )
    .unwrap();

    // 4. Claude: valid junction pointing to .agents/skills/alpha-tool (dedup must prefer !is_junction)
    let claude_skills = claude_home.join("skills");
    std::fs::create_dir_all(&claude_skills).unwrap();
    create_dir_junction_or_symlink(&claude_skills.join("alpha-tool"), &alpha_dir);

    // 5. Claude nested repo (nature-skills/skills/nature-proposal-writer) with CRLF + | scalar + custom name
    let nested_skill = claude_skills
        .join("nature-skills")
        .join("skills")
        .join("nature-proposal-writer");
    std::fs::create_dir_all(&nested_skill).unwrap();
    std::fs::write(
        nested_skill.join("SKILL.md"),
        "---\r\nname: researchwrite\r\ndescription: |\r\n  Line one.\r\n  Line two.\r\n---\r\n\r\n# Nested\r\n",
    )
    .unwrap();

    // 6. Path traversal frontmatter name: ../evil (must sanitize safely inside ssot/skills/)
    let evil_skill = claude_skills.join("evil-folder");
    std::fs::create_dir_all(&evil_skill).unwrap();
    std::fs::write(
        evil_skill.join("SKILL.md"),
        "---\nname: ../evil\ndescription: Safe slug check\n---\n",
    )
    .unwrap();

    // 7. Broken junction in .hermes/skills (must NOT fail discovery)
    std::fs::create_dir_all(&hermes_skills).unwrap();
    let temp_target = tmp.path().join("ephemeral_target");
    std::fs::create_dir_all(&temp_target).unwrap();
    create_dir_junction_or_symlink(&hermes_skills.join("broken-cdp"), &temp_target);
    std::fs::remove_dir_all(&temp_target).unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            agents_skills_dir: Some(agents_skills.to_string_lossy().into_owned()),
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            hermes_skills_dir: Some(hermes_skills.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let sha_before_md = sha256_file(&alpha_dir.join("SKILL.md"));
    let sha_before_bin = sha256_file(&alpha_dir.join("assets").join("icon.bin"));

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    let discovered = core
        .discover_skills(DiscoverSkillsRequest::default())
        .unwrap();

    let names: Vec<&str> = discovered.skills.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"alpha-tool"), "got {names:?}");
    assert!(names.contains(&"zh-academic"), "got {names:?}");
    assert!(names.contains(&"researchwrite"), "got {names:?}");
    assert!(names.contains(&"evil"), "got {names:?}");
    assert!(!names.contains(&"sys-helper"));
    assert!(!names.contains(&"internal-marked"));
    assert_eq!(discovered.skills.len(), 4);

    let alpha_disc = discovered
        .skills
        .iter()
        .find(|s| s.name == "alpha-tool")
        .unwrap();
    assert!(!alpha_disc.is_junction);
    assert_eq!(alpha_disc.source_client, ClientSource::Manual);
    assert_eq!(alpha_disc.description, "Quoted: #alpha tool");
    assert!(!alpha_disc.already_in_ssot);

    let ag_disc = discovered
        .skills
        .iter()
        .find(|s| s.name == "zh-academic")
        .unwrap();
    assert_eq!(
        ag_disc.description,
        "Write EI journal papers with CNKI terms."
    );

    let nested_disc = discovered
        .skills
        .iter()
        .find(|s| s.name == "researchwrite")
        .unwrap();
    assert_eq!(nested_disc.description, "Line one.\nLine two.");

    // Import all discovered paths + duplicate path
    let mut paths: Vec<String> = discovered
        .skills
        .iter()
        .map(|s| s.canonical_path.clone())
        .collect();
    paths.push(alpha_disc.canonical_path.clone());

    let imported = core
        .import_skills(ImportSkillsRequest {
            canonical_paths: paths,
        })
        .unwrap();
    assert_eq!(imported.imported.len(), 4);
    assert_eq!(imported.skipped, 1);

    // Lossless byte-for-byte copy with zero extra metadata files
    let ssot_alpha = data_dir.join("ssot").join("skills").join("alpha-tool");
    assert_eq!(
        std::fs::read(ssot_alpha.join("SKILL.md")).unwrap(),
        alpha_skill_md
    );
    assert_eq!(
        std::fs::read(ssot_alpha.join("scripts").join("run.sh")).unwrap(),
        alpha_script
    );
    assert_eq!(
        std::fs::read(ssot_alpha.join("assets").join("icon.bin")).unwrap(),
        alpha_bin
    );
    assert!(!ssot_alpha.join(".wp-meta.json").exists());
    assert!(data_dir
        .join("ssot")
        .join("skills")
        .join("evil")
        .join("SKILL.md")
        .exists());
    assert!(!data_dir.join("ssot").join("evil").exists());

    // Source files untouched
    assert_eq!(sha256_file(&alpha_dir.join("SKILL.md")), sha_before_md);
    assert_eq!(
        sha256_file(&alpha_dir.join("assets").join("icon.bin")),
        sha_before_bin
    );

    // Second discovery marks already_in_ssot = true; list_skills returns all 4
    let discovered2 = core
        .discover_skills(DiscoverSkillsRequest::default())
        .unwrap();
    assert!(discovered2.skills.iter().all(|s| s.already_in_ssot));
    assert_eq!(core.list_skills().unwrap().len(), 4);

    // Global rules get/update roundtrip
    let updated_rules = core
        .update_global_rules(UpdateGlobalRulesRequest {
            content: "# Global Rules\n\n- Always verify isolated tests.\n".to_string(),
        })
        .unwrap();
    assert!(updated_rules
        .content
        .contains("Always verify isolated tests."));
    assert_eq!(
        core.get_global_rules().unwrap().content,
        updated_rules.content
    );
}

#[test]
fn f09_f10_managed_block_sync_drift_diff_backup_rollback_and_safety() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sync::{
        DriftStatus, SyncApplyRequest, SyncPreviewRequest, SyncRollbackRequest,
        UpdateGlobalRulesRequest,
    };

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let cindy_home = clients.join("Cindy").join("codex-home");
    let cindy_global_home = clients.join("CindyGlobal").join("codex-home");
    let t3_export_dir = clients.join("t3_export");

    std::fs::create_dir_all(&gemini_root).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::create_dir_all(&cindy_home).unwrap();
    std::fs::create_dir_all(&cindy_global_home).unwrap();

    // Codex user rules (LF)
    let codex_agents = codex_home.join("AGENTS.md");
    let codex_orig = b"# Codex User Rules\nKeep local first.\n";
    std::fs::write(&codex_agents, codex_orig).unwrap();

    // CindyGlobal: 0-byte AGENTS.md.xdt-managed + 180-line AGENTS.md (7 user + 173 XDT lines, CRLF)
    let xdt_marker = cindy_global_home.join("AGENTS.md.xdt-managed");
    std::fs::write(&xdt_marker, b"").unwrap();
    let xdt_sha = sha256_file(&xdt_marker);

    let mut cg_lines = Vec::new();
    for i in 1..=7 {
        cg_lines.push(format!("User line {i}"));
    }
    for i in 1..=173 {
        cg_lines.push(format!("XDT managed instruction line {i}"));
    }
    let cg_orig_str = format!("{}\r\n", cg_lines.join("\r\n"));
    let cg_agents = cindy_global_home.join("AGENTS.md");
    std::fs::write(&cg_agents, cg_orig_str.as_bytes()).unwrap();

    let cfg = AppConfig {
        t3_export_dir: Some(t3_export_dir.to_string_lossy().into_owned()),
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            cindy_home: Some(cindy_home.to_string_lossy().into_owned()),
            cindy_global_home: Some(cindy_global_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "- Zero LLM / CPA coupling.\n- Preserve user blocks.\n".to_string(),
    })
    .unwrap();

    // 1. Dry-run preview MUST NOT touch disk
    let preview = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    assert_eq!(preview.targets.len(), 5);
    assert!(!gemini_root.join("GEMINI.md").exists());
    assert!(!t3_export_dir.join("work-platform-rules.md").exists());
    assert_eq!(std::fs::read(&codex_agents).unwrap(), codex_orig);
    assert_eq!(std::fs::read(&cg_agents).unwrap(), cg_orig_str.as_bytes());
    assert_eq!(sha256_file(&xdt_marker), xdt_sha);

    let ag_prev = preview
        .targets
        .iter()
        .find(|t| t.target_id == "antigravity_global")
        .unwrap();
    assert_eq!(ag_prev.drift_status, DriftStatus::MissingTarget);
    assert!(ag_prev
        .unified_diff
        .contains("+<!-- WORK_PLATFORM:MANAGED:START scope=\"global_rules\" version=\"1\" -->"));

    let cg_prev = preview
        .targets
        .iter()
        .find(|t| t.target_id == "cindy_global_shared")
        .unwrap();
    assert_eq!(cg_prev.drift_status, DriftStatus::Drifted);

    // 2. Apply sync -> creates backup + writes files preserving outside text & CRLF
    let applied = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert!(!applied.backup_id.is_empty());
    assert_eq!(applied.applied_targets.len(), 5);

    let cg_after = std::fs::read_to_string(&cg_agents).unwrap();
    assert!(cg_after.contains("\r\n"));
    for i in 1..=173 {
        assert!(cg_after.contains(&format!("XDT managed instruction line {i}")));
    }
    assert!(cg_after.contains("Zero LLM / CPA coupling."));
    assert_eq!(sha256_file(&xdt_marker), xdt_sha);
    assert!(t3_export_dir.join("work-platform-rules.md").exists());

    // Re-preview should report all InSync
    let preview_in_sync = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    assert!(preview_in_sync
        .targets
        .iter()
        .all(|t| t.drift_status == DriftStatus::InSync && t.unified_diff.is_empty()));

    // 3. Rollback restores exact pre-edit bytes and deletes newly created files
    let rb = core
        .sync_rollback(SyncRollbackRequest {
            backup_id: Some(applied.backup_id),
        })
        .unwrap();
    assert_eq!(rb.restored_files.len(), 5);
    assert!(!gemini_root.join("GEMINI.md").exists());
    assert!(!cindy_home.join("AGENTS.md").exists());
    assert!(!t3_export_dir.join("work-platform-rules.md").exists());
    assert_eq!(std::fs::read(&codex_agents).unwrap(), codex_orig);
    assert_eq!(std::fs::read(&cg_agents).unwrap(), cg_orig_str.as_bytes());
    assert_eq!(sha256_file(&xdt_marker), xdt_sha);

    // 4. CorruptedMarker (unclosed START) aborts sync_apply without mutating any target
    std::fs::write(
        &codex_agents,
        "# User\n<!-- WORK_PLATFORM:MANAGED:START scope=\"global_rules\" version=\"1\" -->\nunclosed\n",
    )
    .unwrap();
    let corrupt_prev = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    let codex_prev = corrupt_prev
        .targets
        .iter()
        .find(|t| t.target_id == "codex_global")
        .unwrap();
    assert_eq!(codex_prev.drift_status, DriftStatus::CorruptedMarker);

    let corrupt_err = core.sync_apply(SyncApplyRequest::default()).unwrap_err();
    assert_eq!(corrupt_err.kind(), ErrorKind::Integrity);
    assert!(!gemini_root.join("GEMINI.md").exists());

    // Restore valid codex file, then test Antigravity 24,000-byte ceiling
    std::fs::write(&codex_agents, codex_orig).unwrap();
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "x".repeat(24_100),
    })
    .unwrap();
    let size_prev = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    let ag_size_prev = size_prev
        .targets
        .iter()
        .find(|t| t.target_id == "antigravity_global")
        .unwrap();
    assert_eq!(ag_size_prev.drift_status, DriftStatus::SizeExceeded);
    assert!(ag_size_prev.exceeds_limit);

    let size_err = core.sync_apply(SyncApplyRequest::default()).unwrap_err();
    assert_eq!(size_err.kind(), ErrorKind::Validation);
    assert!(!gemini_root.join("GEMINI.md").exists());
}

#[test]
fn f09_concrete_handoff_sync_adapter_and_f15_promote_sync() {
    use wp_core::config::ClientRootsConfig;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let project_dir = tmp.path().join("my-repo");
    let gemini_root = tmp.path().join("clients").join(".gemini");
    let codex_home = tmp.path().join("clients").join(".codex");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::create_dir_all(&gemini_root).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();

    // Existing hand-written rules in project files
    std::fs::write(
        project_dir.join("AGENTS.md"),
        "# Repo Rules\nNever break existing public APIs.\n",
    )
    .unwrap();
    std::fs::write(
        project_dir.join("GEMINI.md"),
        "# Antigravity Repo Notes\nKeep builds fast.\n",
    )
    .unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    // Default WpCore uses ManagedBlockHandoffSyncAdapter automatically
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    core.create_project(CreateProjectRequest {
        name: "My Repo".to_string(),
        slug: Some("my-repo".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: Some("Finish M2".to_string()),
        local_path: Some(project_dir.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();

    let handoff = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "my-repo".to_string(),
            summary_lines: vec![
                "Implemented managed block syncer".to_string(),
                "Wired concrete HandoffSyncAdapter".to_string(),
                "Verified project spec preservation".to_string(),
            ],
            next_action: Some("Run workspace tests".to_string()),
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: Some("Preserve hand-written rules outside markers".to_string()),

            context: None,
        })
        .unwrap();
    assert_eq!(handoff.synced_targets.len(), 3);

    let agents_after = std::fs::read_to_string(project_dir.join("AGENTS.md")).unwrap();
    assert!(agents_after.contains("Never break existing public APIs."));
    assert!(agents_after.contains("scope=\"project_handoff\""));
    assert!(agents_after.contains("Implemented managed block syncer"));
    assert!(project_dir
        .join(".agent")
        .join("rules")
        .join("work-platform.md")
        .exists());

    // F15: promote_knowledge(..., trigger_sync: true) distributes global rules
    let promo = core
        .promote_knowledge(
            "my-repo",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Always keep isolated TempDir tests.".to_string(),
                target_kind: PromotionTargetKind::GlobalRule,
                skill_name: None,
                title: Some("Test Isolation".to_string()),
                trigger_sync: true,
            },
        )
        .unwrap();
    assert_eq!(promo.synced_targets.len(), 2);
    assert!(std::fs::read_to_string(gemini_root.join("GEMINI.md"))
        .unwrap()
        .contains("Always keep isolated TempDir tests."));
    assert!(std::fs::read_to_string(codex_home.join("AGENTS.md"))
        .unwrap()
        .contains("Always keep isolated TempDir tests."));
}

#[test]
fn f11_mcp_register_json_toml_preservation_and_rollback() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sync::{McpRegisterRequest, McpTargetClient, SyncRollbackRequest};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let cindy_home = clients.join("Cindy").join("codex-home");
    let claude_home = clients.join(".claude");
    let claude_json = clients.join(".claude.json");

    std::fs::create_dir_all(gemini_root.join("config")).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::create_dir_all(&cindy_home).unwrap();
    std::fs::create_dir_all(&claude_home).unwrap();

    // 1. 0-byte Antigravity mcp_config.json
    let ag_mcp = gemini_root.join("config").join("mcp_config.json");
    std::fs::write(&ag_mcp, b"").unwrap();

    // 2. Codex config.toml with comments, single-quoted project paths, model_providers, plugins, sibling mcp_servers
    let codex_toml_path = codex_home.join("config.toml");
    let codex_toml_orig = concat!(
        "# User top comment\n",
        "model_provider = \"cpa-gui\"\n\n",
        "[model_providers.cpa-gui]\n",
        "name = \"cpa-gui\"\n\n",
        "[plugins.\"demo@local\"]\n",
        "enabled = true\n\n",
        "[projects.'\\\\?\\D:\\Work']\n",
        "trust_level = \"trusted\"\n\n",
        "[mcp_servers.node_repl]\n",
        "command = \"node\"\n",
        "args = [\"-i\"]\n"
    );
    std::fs::write(&codex_toml_path, codex_toml_orig).unwrap();
    let codex_sha = sha256_file(&codex_toml_path);

    // 3. Cindy config.toml
    let cindy_toml_path = cindy_home.join("config.toml");
    let cindy_toml_orig = "# Cindy config\n[mcp_servers.nvidia-app]\ncommand = \"nv\"\n";
    std::fs::write(&cindy_toml_path, cindy_toml_orig).unwrap();
    let cindy_sha = sha256_file(&cindy_toml_path);

    // 4. Claude .claude.json + untouched settings.json
    let claude_json_orig = "{\n  \"projects\": { \"demo\": true },\n  \"mcpServers\": {\n    \"other\": { \"command\": \"other-bin\" }\n  }\n}\n";
    std::fs::write(&claude_json, claude_json_orig).unwrap();
    let claude_json_sha = sha256_file(&claude_json);

    let claude_settings = claude_home.join("settings.json");
    std::fs::write(&claude_settings, "{\"env\":{\"CUSTOM\":\"keep\"}}\n").unwrap();
    let settings_sha = sha256_file(&claude_settings);

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            cindy_home: Some(cindy_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            claude_json_path: Some(claude_json.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    let reg = core
        .mcp_register(McpRegisterRequest {
            clients: vec![
                McpTargetClient::Antigravity,
                McpTargetClient::Codex,
                McpTargetClient::Cindy,
                McpTargetClient::Claude,
            ],
            command_path: Some("D:\\tools\\wp-mcp.exe".to_string()),
        })
        .unwrap();
    assert!(!reg.backup_id.is_empty());
    assert_eq!(reg.modified_files.len(), 4);

    // Verify JSON targets
    let ag_val: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ag_mcp).unwrap()).unwrap();
    assert_eq!(
        ag_val["mcpServers"]["work-platform"]["command"].as_str(),
        Some("D:\\tools\\wp-mcp.exe")
    );

    let cl_val: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert_eq!(cl_val["projects"]["demo"].as_bool(), Some(true));
    assert_eq!(
        cl_val["mcpServers"]["other"]["command"].as_str(),
        Some("other-bin")
    );
    assert_eq!(
        cl_val["mcpServers"]["work-platform"]["command"].as_str(),
        Some("D:\\tools\\wp-mcp.exe")
    );
    assert_eq!(sha256_file(&claude_settings), settings_sha);

    // Verify TOML preservation
    let codex_after = std::fs::read_to_string(&codex_toml_path).unwrap();
    assert!(codex_after.contains("# User top comment"));
    assert!(codex_after.contains("[model_providers.cpa-gui]"));
    assert!(codex_after.contains("[plugins.\"demo@local\"]"));
    assert!(codex_after.contains("[projects.'\\\\?\\D:\\Work']"));
    assert!(codex_after.contains("[mcp_servers.node_repl]"));
    assert!(codex_after.contains("[mcp_servers.work-platform]"));

    let cindy_after = std::fs::read_to_string(&cindy_toml_path).unwrap();
    assert!(cindy_after.contains("# Cindy config"));
    assert!(cindy_after.contains("[mcp_servers.nvidia-app]"));
    assert!(cindy_after.contains("[mcp_servers.work-platform]"));

    // Rollback restores 0-byte mcp_config.json and exact TOML/JSON bytes
    let rb = core
        .mcp_rollback(SyncRollbackRequest {
            backup_id: Some(reg.backup_id),
        })
        .unwrap();
    assert_eq!(rb.restored_files.len(), 4);
    assert_eq!(std::fs::read(&ag_mcp).unwrap(), b"");
    assert_eq!(sha256_file(&codex_toml_path), codex_sha);
    assert_eq!(sha256_file(&cindy_toml_path), cindy_sha);
    assert_eq!(sha256_file(&claude_json), claude_json_sha);
    assert_eq!(sha256_file(&claude_settings), settings_sha);
}

#[test]
fn f17_readonly_session_indexer_all_clients_search_and_sha256_invariance() {
    use rusqlite::Connection;
    use wp_core::dto::sessions::{IndexSessionsRequest, SessionSearchQuery};
    use wp_core::sessions::SessionSourceRoots;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let sources = tmp.path().join("sources");

    let codex_home = sources.join(".codex");
    let cindy_home = sources.join("Cindy").join("codex-home");
    let ag_root = sources.join(".gemini").join("antigravity");
    let claude_root = sources.join(".claude");
    let work_proj_dir = tmp.path().join("work").join("记账");

    std::fs::create_dir_all(codex_home.join("sessions").join("2026").join("11")).unwrap();
    std::fs::create_dir_all(codex_home.join("archived_sessions")).unwrap();
    std::fs::create_dir_all(cindy_home.join("sessions")).unwrap();
    std::fs::create_dir_all(ag_root.join("brain").join("uuid-1111").join("scratch")).unwrap();
    std::fs::create_dir_all(
        ag_root
            .join("brain")
            .join("uuid-1111")
            .join(".user_uploaded"),
    )
    .unwrap();
    std::fs::create_dir_all(claude_root.join("projects").join("proj-enc")).unwrap();
    std::fs::create_dir_all(claude_root.join("sessions")).unwrap();
    std::fs::create_dir_all(&work_proj_dir).unwrap();

    // 1. Codex: session_index.jsonl + multi-frame .jsonl.zst (with >2MiB oversized line + trailing corrupt line) + plain .jsonl
    let codex_uuid = "019a0000-0000-7000-8000-000000000001";
    let codex_index_path = codex_home.join("session_index.jsonl");
    std::fs::write(
        &codex_index_path,
        format!("{{\"id\":\"{codex_uuid}\",\"thread_name\":\"Codex MultiFrame Thread\",\"updated_at\":\"2026-11-25T10:00:00Z\"}}\n"),
    )
    .unwrap();

    let work_proj_json =
        serde_json::to_string(&work_proj_dir.to_string_lossy().into_owned()).unwrap();
    let frame1_payload = format!(
        "{{\"timestamp\":\"2026-11-25T09:00:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{codex_uuid}\",\"cwd\":{work_proj_json}}}}}\n\
         {{\"timestamp\":\"2026-11-25T09:00:01Z\",\"type\":\"response_item\",\"payload\":{{\"role\":\"developer\",\"content\":[{{\"type\":\"input_text\",\"text\":\"SYSTEM_SECRET_PROMPT_IGNORE\"}}]}}}}\n"
    );
    let huge_text = "A".repeat(2 * 1024 * 1024 + 512);
    let frame2_payload = format!(
        "{{\"timestamp\":\"2026-11-25T09:01:00Z\",\"type\":\"response_item\",\"payload\":{{\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"{huge_text}\"}}]}}}}\n\
         {{\"timestamp\":\"2026-11-25T09:02:00Z\",\"type\":\"response_item\",\"payload\":{{\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"Implement 接力胶囊 and zstd reader\"}}]}}}}\n\
         {{\"broken_trailing_json\n"
    );
    let mut zst_bytes = encode_zstd_raw_frame(frame1_payload.as_bytes());
    zst_bytes.extend_from_slice(&encode_zstd_raw_frame(frame2_payload.as_bytes()));
    let codex_zst_path = codex_home
        .join("sessions")
        .join("2026")
        .join("11")
        .join(format!(
            "rollout-2026-11-25T09-00-00-{codex_uuid}.jsonl.zst"
        ));
    std::fs::write(&codex_zst_path, &zst_bytes).unwrap();

    let codex_arch_path = codex_home
        .join("archived_sessions")
        .join("rollout-2026-11-24-019a0000-0000-7000-8000-000000000002.jsonl");
    std::fs::write(
        &codex_arch_path,
        "{\"timestamp\":\"2026-11-24T12:00:00Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Archived codex rollout\"}]}}\n",
    )
    .unwrap();

    // 2. Cindy .jsonl
    let cindy_sess_path = cindy_home.join("sessions").join("cindy-sess-1.jsonl");
    std::fs::write(
        &cindy_sess_path,
        "{\"timestamp\":\"2026-11-25T11:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"cindy-1\",\"cwd\":\"D:/work/cindy\"}}\n\
         {\"timestamp\":\"2026-11-25T11:01:00Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Cindy rollout alpha-token\"}]}}\n",
    )
    .unwrap();

    // 3. Antigravity conversation_summaries.db (WAL mode) + brain/*.md
    let ag_db_path = ag_root.join("conversation_summaries.db");
    {
        let ag_conn = Connection::open(&ag_db_path).unwrap();
        ag_conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE conversation_summaries (
                     conversation_id TEXT PRIMARY KEY,
                     title TEXT NOT NULL,
                     preview TEXT NOT NULL,
                     step_count INTEGER NOT NULL,
                     last_modified_time TEXT NOT NULL,
                     workspace_uris TEXT NOT NULL
                 );
                 CREATE TABLE conversations_fts (
                     conversation_id TEXT,
                     workspace TEXT,
                     user_body TEXT,
                     agent_body TEXT
                 );",
            )
            .unwrap();
        let encoded_uri = format!(
            "[\"file:///{}\"]",
            work_proj_dir
                .to_string_lossy()
                .replace('\\', "/")
                .replace(':', "%3A")
                .replace("记账", "%E8%AE%B0%E8%B4%A6")
        );
        ag_conn
            .execute(
                "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    "ag-conv-1",
                    "Antigravity Ledger Session",
                    "Percent decoded workspace test",
                    5,
                    "2026-11-25T12:00:00Z",
                    encoded_uri
                ],
            )
            .unwrap();
        ag_conn
            .execute(
                "INSERT INTO conversations_fts VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    "ag-conv-1",
                    "",
                    "User asks about 记账 SQLite WAL",
                    "Agent verifies read-only mode"
                ],
            )
            .unwrap();
        ag_conn
            .execute(
                "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    "ag-conv-2",
                    "Summary Only Row",
                    "No FTS row for this conversation",
                    2,
                    "2026-11-25T12:05:00Z",
                    "[]"
                ],
            )
            .unwrap();
    }

    let brain_md = ag_root
        .join("brain")
        .join("uuid-1111")
        .join("walkthrough.md");
    std::fs::write(
        &brain_md,
        "# Brain Walkthrough\nNotes on M2 verification.\n",
    )
    .unwrap();
    std::fs::write(
        ag_root
            .join("brain")
            .join("uuid-1111")
            .join("walkthrough.md.metadata.json"),
        "{\"summary\":\"M2 brain summary\",\"updatedAt\":\"2026-11-25T12:10:00Z\"}",
    )
    .unwrap();
    // Ignored brain subdirectories
    std::fs::write(
        ag_root
            .join("brain")
            .join("uuid-1111")
            .join("scratch")
            .join("ignored.md"),
        "# Scratch IgnoreToken\n",
    )
    .unwrap();
    std::fs::write(
        ag_root
            .join("brain")
            .join("uuid-1111")
            .join(".user_uploaded")
            .join("ignored.md"),
        "# Upload IgnoreToken\n",
    )
    .unwrap();

    // 4. Claude projects/*.jsonl + sessions/*.jsonl
    let claude_proj_jsonl = claude_root
        .join("projects")
        .join("proj-enc")
        .join("claude-s1.jsonl");
    std::fs::write(
        &claude_proj_jsonl,
        "{\"type\":\"custom-title\",\"customTitle\":\"Claude Custom Session\",\"sessionId\":\"cl-1\"}\n\
         {\"type\":\"user\",\"sessionId\":\"cl-1\",\"cwd\":\"D:/work/claude\",\"timestamp\":\"2026-11-25T13:00:00Z\",\"message\":{\"role\":\"user\",\"content\":\"String prompt content\"}}\n\
         {\"type\":\"assistant\",\"sessionId\":\"cl-1\",\"timestamp\":\"2026-11-25T13:00:05Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"Array block reply claude-magic-token\"}]}}\n",
    )
    .unwrap();
    let claude_sess_jsonl = claude_root.join("sessions").join("claude-s2.jsonl");
    std::fs::write(
        &claude_sess_jsonl,
        "{\"type\":\"user\",\"sessionId\":\"cl-2\",\"timestamp\":\"2026-11-25T13:05:00Z\",\"message\":{\"role\":\"user\",\"content\":\"Standalone claude session\"}}\n",
    )
    .unwrap();

    // Record pre-index SHA-256 of ALL source files
    let mut tracked_files = vec![
        codex_index_path.clone(),
        codex_zst_path.clone(),
        codex_arch_path.clone(),
        cindy_sess_path.clone(),
        ag_db_path.clone(),
        brain_md.clone(),
        claude_proj_jsonl.clone(),
        claude_sess_jsonl.clone(),
    ];
    let ag_wal = ag_root.join("conversation_summaries.db-wal");
    if ag_wal.exists() {
        tracked_files.push(ag_wal);
    }
    let pre_hashes: Vec<(PathBuf, String)> = tracked_files
        .iter()
        .map(|p| (p.clone(), sha256_file(p)))
        .collect();

    let core = WpCore::open(&data_dir).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Ledger App".to_string(),
        slug: Some("ledger-app".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: Some(work_proj_dir.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();

    let roots = SessionSourceRoots {
        codex_home: Some(codex_home),
        cindy_homes: vec![cindy_home],
        antigravity_root: Some(ag_root),
        claude_root: Some(claude_root),
        ..SessionSourceRoots::isolated_empty()
    };

    let idx1 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx1.indexed_files, 8);
    assert_eq!(idx1.skipped_unchanged, 0);
    assert!(idx1.indexed_messages >= 8);

    // Verify 100% SHA-256 invariance of every source file
    for (p, expected_sha) in &pre_hashes {
        assert_eq!(
            &sha256_file(p),
            expected_sha,
            "source file mutated during read-only indexing: {}",
            p.display()
        );
    }

    // Second run is 100% idempotent (all skipped, zero duplicates)
    let idx2 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx2.indexed_files, 0);
    assert_eq!(idx2.skipped_unchanged, 8);

    // Search sessions across clients + CJK + short query (<3 chars)
    let codex_hits = core
        .search_sessions(SessionSearchQuery {
            q: "接力胶囊".to_string(),
            client: Some(ClientSource::Codex),
            limit: Some(10),
        })
        .unwrap();
    assert_eq!(codex_hits.hits.len(), 1);
    assert_eq!(codex_hits.hits[0].title, "Codex MultiFrame Thread");

    // Developer prompt must NOT have been indexed
    let dev_hits = core
        .search_sessions(SessionSearchQuery {
            q: "SYSTEM_SECRET_PROMPT_IGNORE".to_string(),
            client: None,
            limit: None,
        })
        .unwrap();
    assert!(dev_hits.hits.is_empty());

    // Scratch / .user_uploaded brain files must NOT have been indexed
    let scratch_hits = core
        .search_sessions(SessionSearchQuery {
            q: "IgnoreToken".to_string(),
            client: None,
            limit: None,
        })
        .unwrap();
    assert!(scratch_hits.hits.is_empty());

    // Short CJK (<3 chars) LIKE fallback matching Antigravity decoded workspace_path + FTS body
    let short_cjk = core
        .search_sessions(SessionSearchQuery {
            q: "记账".to_string(),
            client: Some(ClientSource::Antigravity),
            limit: Some(10),
        })
        .unwrap();
    assert_eq!(short_cjk.hits.len(), 1);

    let claude_hits = core
        .search_sessions(SessionSearchQuery {
            q: "claude-magic-token".to_string(),
            client: Some(ClientSource::Claude),
            limit: Some(10),
        })
        .unwrap();
    assert_eq!(claude_hits.hits.len(), 1);
    assert_eq!(claude_hits.hits[0].title, "Claude Custom Session");

    // search_memory(Sessions) with project_id enriches project_slug
    let mem_sess = core
        .search_memory(SearchMemoryInput {
            query: "记账".to_string(),
            scope: Some(MemorySearchScope::Sessions),
            project_id: Some("ledger-app".to_string()),
            limit: Some(10),
        })
        .unwrap();
    assert_eq!(mem_sess.hits.len(), 2); // codex session + antigravity session in work_proj_dir
    assert!(mem_sess
        .hits
        .iter()
        .all(|h| h.project_slug.as_deref() == Some("ledger-app")));

    // search_memory(All) blends ideas and sessions seamlessly
    core.create_idea(CreateIdeaRequest {
        title: Some("记账 App UI 灵感".to_string()),
        body: Some("Add chart".to_string()),
        project_hint: Some("ledger-app".to_string()),
        ..Default::default()
    })
    .unwrap();
    let mem_all = core
        .search_memory(SearchMemoryInput {
            query: "记账".to_string(),
            scope: Some(MemorySearchScope::All),
            project_id: Some("ledger-app".to_string()),
            limit: Some(10),
        })
        .unwrap();
    assert!(mem_all.hits.iter().any(|h| h.source_type == "idea"));
    assert!(mem_all.hits.iter().any(|h| h.source_type == "session"));
    assert!(mem_all
        .hits
        .iter()
        .all(|h| h.project_slug.as_deref() == Some("ledger-app")));

    // Codex session_index.jsonl title rename invalidates skip even if .jsonl.zst SHA-256 unchanged
    std::fs::write(
        &codex_index_path,
        format!("{{\"id\":\"{codex_uuid}\",\"thread_name\":\"Renamed Codex Thread\",\"updated_at\":\"2026-11-25T10:05:00Z\"}}\n"),
    )
    .unwrap();
    let idx3 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx3.indexed_files, 1);
    assert_eq!(idx3.skipped_unchanged, 7);

    let renamed = core
        .search_sessions(SessionSearchQuery {
            q: "Renamed Codex Thread".to_string(),
            client: Some(ClientSource::Codex),
            limit: Some(5),
        })
        .unwrap();
    assert_eq!(renamed.hits.len(), 1);

    // Global analytics reflects indexed session counts
    let ana = core.global_analytics(None).unwrap();
    let ag_count = ana
        .client_activity
        .iter()
        .find(|c| c.client_source == ClientSource::Antigravity)
        .unwrap();
    assert_eq!(ag_count.sessions, 3); // 2 DB rows + 1 brain walkthrough.md
}

#[test]
fn regression_m2_handoff_sync_preview_in_sync_and_prevalidation_atomicity() {
    use wp_core::dto::sync::{DriftStatus, SyncApplyRequest, SyncPreviewRequest};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let git_repo = tmp.path().join("git-proj");
    let plain_dir = tmp.path().join("plain-proj");
    std::fs::create_dir_all(&git_repo).unwrap();
    std::fs::create_dir_all(&plain_dir).unwrap();
    init_test_git_repo(&git_repo);

    std::fs::write(git_repo.join("src.rs"), "pub fn a() {}\n").unwrap();
    run_git(&git_repo, &["add", "."]);
    run_git(&git_repo, &["commit", "-m", "init"]);
    // Also test with a dirty tracked file inside the git repo
    std::fs::write(git_repo.join("src.rs"), "pub fn a() { /* dirty */ }\n").unwrap();

    let core = WpCore::open(&data_dir).unwrap();

    let p_git = core
        .create_project(CreateProjectRequest {
            name: "Git Sync Proj".to_string(),
            slug: Some("git-sync-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Check sync".to_string()),
            local_path: Some(git_repo.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();

    let p_plain = core
        .create_project(CreateProjectRequest {
            name: "Plain Sync Proj".to_string(),
            slug: Some("plain-sync-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Check plain sync".to_string()),
            local_path: Some(plain_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();

    // 1. After handoff_update on bound git repo, sync_preview(Some(id)) reports InSync on all 3 targets
    let h_git = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "git-sync-proj".to_string(),
            summary_lines: vec![
                "Line one".to_string(),
                "Line two".to_string(),
                "Line three".to_string(),
            ],
            next_action: Some("Verify git InSync".to_string()),
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: None,

            context: None,
        })
        .unwrap();
    assert_eq!(h_git.synced_targets.len(), 3);

    let prev_git = core
        .sync_preview(SyncPreviewRequest {
            project_id: Some(p_git.id.clone()),
        })
        .unwrap();
    assert_eq!(prev_git.targets.len(), 3);
    for t in &prev_git.targets {
        assert_eq!(
            t.drift_status,
            DriftStatus::InSync,
            "target {} drifted right after handoff_update:\n{}",
            t.target_id,
            t.unified_diff
        );
        assert!(t.unified_diff.is_empty());
    }
    let apply_git = core
        .sync_apply(SyncApplyRequest {
            project_id: Some(p_git.id.clone()),
            target_ids: None,
        })
        .unwrap();
    assert!(apply_git.applied_targets.is_empty());

    // 2. After handoff_update on bound non-git dir, sync_preview(Some(id)) reports InSync on all 3 targets
    let h_plain = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "plain-sync-proj".to_string(),
            summary_lines: vec![
                "Plain one".to_string(),
                "Plain two".to_string(),
                "Plain three".to_string(),
            ],
            next_action: Some("Verify plain InSync".to_string()),
            client_source: ClientSource::Antigravity.as_str().to_string(),
            decision: None,

            context: None,
        })
        .unwrap();
    assert_eq!(h_plain.synced_targets.len(), 3);

    let prev_plain = core
        .sync_preview(SyncPreviewRequest {
            project_id: Some(p_plain.id.clone()),
        })
        .unwrap();
    assert_eq!(prev_plain.targets.len(), 3);
    for t in &prev_plain.targets {
        assert_eq!(
            t.drift_status,
            DriftStatus::InSync,
            "target {} drifted on non-git dir:\n{}",
            t.target_id,
            t.unified_diff
        );
    }

    // 3. CorruptedMarker on project GEMINI.md aborts handoff_update BEFORE DB or STATUS.md/DECISIONS.md mutation
    let bad_dir = tmp.path().join("bad-proj");
    std::fs::create_dir_all(&bad_dir).unwrap();
    std::fs::write(
        bad_dir.join("GEMINI.md"),
        "<!-- WORK_PLATFORM:MANAGED:START scope=\"project_handoff\" version=\"1\" -->\nunclosed\n",
    )
    .unwrap();
    let p_bad = core
        .create_project(CreateProjectRequest {
            name: "Bad Marker Proj".to_string(),
            slug: Some("bad-marker-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(bad_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();
    let status_before = std::fs::read(
        data_dir
            .join("projects")
            .join("bad-marker-proj")
            .join("STATUS.md"),
    )
    .unwrap();
    let decisions_before = std::fs::read(
        data_dir
            .join("projects")
            .join("bad-marker-proj")
            .join("DECISIONS.md"),
    )
    .unwrap();

    let err_corrupt = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "bad-marker-proj".to_string(),
            summary_lines: vec!["A".to_string(), "B".to_string(), "C".to_string()],
            next_action: Some("Should rollback".to_string()),
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: Some("Should not persist".to_string()),

            context: None,
        })
        .unwrap_err();
    assert_eq!(err_corrupt.kind(), ErrorKind::Integrity);
    assert!(core.list_recent_handoffs(&p_bad.id, 10).unwrap().is_empty());
    assert_eq!(
        std::fs::read(
            data_dir
                .join("projects")
                .join("bad-marker-proj")
                .join("STATUS.md")
        )
        .unwrap(),
        status_before
    );
    assert_eq!(
        std::fs::read(
            data_dir
                .join("projects")
                .join("bad-marker-proj")
                .join("DECISIONS.md")
        )
        .unwrap(),
        decisions_before
    );

    // 4. Non-UTF-8 bytes in project AGENTS.md aborts handoff_update cleanly and surfaces in sync_preview
    let non_utf8_dir = tmp.path().join("non-utf8-proj");
    std::fs::create_dir_all(&non_utf8_dir).unwrap();
    std::fs::write(non_utf8_dir.join("AGENTS.md"), [0xFF, 0xFE, 0x00, 0x80]).unwrap();
    let p_non_utf8 = core
        .create_project(CreateProjectRequest {
            name: "Non UTF8 Proj".to_string(),
            slug: Some("non-utf8-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(non_utf8_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();

    let err_utf8 = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "non-utf8-proj".to_string(),
            summary_lines: vec!["1".to_string(), "2".to_string(), "3".to_string()],
            next_action: None,
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: None,

            context: None,
        })
        .unwrap_err();
    assert_eq!(err_utf8.kind(), ErrorKind::Integrity);
    assert!(core
        .list_recent_handoffs(&p_non_utf8.id, 10)
        .unwrap()
        .is_empty());

    let prev_utf8 = core
        .sync_preview(SyncPreviewRequest {
            project_id: Some(p_non_utf8.id),
        })
        .unwrap();
    let codex_target = prev_utf8
        .targets
        .iter()
        .find(|t| t.target_id == "project_codex")
        .unwrap();
    assert_eq!(codex_target.drift_status, DriftStatus::CorruptedMarker);
}

#[test]
fn regression_m2_utf8_bom_before_line1_managed_marker() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sync::{
        DriftStatus, SyncApplyRequest, SyncPreviewRequest, SyncRollbackRequest,
        UpdateGlobalRulesRequest,
    };

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join("codex");
    std::fs::create_dir_all(&codex_home).unwrap();

    let codex_agents = codex_home.join("AGENTS.md");
    let orig_bom = "\u{feff}<!-- WORK_PLATFORM:MANAGED:START scope=\"global_rules\" version=\"1\" -->\nold rule\n<!-- WORK_PLATFORM:MANAGED:END -->\n";
    std::fs::write(&codex_agents, orig_bom.as_bytes()).unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "new BOM-safe rule\n".to_string(),
    })
    .unwrap();

    let prev = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    assert_eq!(prev.targets.len(), 1);
    assert_eq!(prev.targets[0].drift_status, DriftStatus::Drifted);

    let applied = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert_eq!(applied.applied_targets.len(), 1);

    let after_bytes = std::fs::read(&codex_agents).unwrap();
    assert!(
        after_bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
        "leading UTF-8 BOM must be preserved"
    );
    let after_text = String::from_utf8(after_bytes).unwrap();
    assert!(after_text.starts_with(
        "\u{feff}<!-- WORK_PLATFORM:MANAGED:START scope=\"global_rules\" version=\"1\" -->"
    ));
    assert!(after_text.contains("new BOM-safe rule"));

    let prev2 = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    assert_eq!(prev2.targets[0].drift_status, DriftStatus::InSync);

    core.sync_rollback(SyncRollbackRequest {
        backup_id: Some(applied.backup_id),
    })
    .unwrap();
    assert_eq!(std::fs::read(&codex_agents).unwrap(), orig_bom.as_bytes());
}

#[test]
fn regression_m2_skills_intra_root_junction_cycle_and_reserved_names() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sync::{DiscoverSkillsRequest, ImportSkillsRequest};

    // 1. validate_slug rejects Windows reserved device names with Validation
    for bad in [
        "con", "prn", "aux", "nul", "NUL", "Con", "com1", "com9", "lpt1", "lpt9",
    ] {
        let err = validate_slug(bad).unwrap_err();
        assert_eq!(
            err.kind(),
            ErrorKind::Validation,
            "expected Validation for reserved device name '{bad}', got {err:?}"
        );
    }
    assert!(validate_slug("console").is_ok());
    assert!(validate_slug("nul-skill").is_ok());

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let skills_root = tmp.path().join("skills_root");
    std::fs::create_dir_all(&skills_root).unwrap();

    // 2. Intra-root junction alphabetically earlier than real dir (a_link -> z_real)
    // AND cross-level junction (a_dir/link_to_w -> w_real)
    let z_real = skills_root.join("z_real");
    std::fs::create_dir_all(&z_real).unwrap();
    std::fs::write(
        z_real.join("SKILL.md"),
        "---\nname: z-real\ndescription: Real dir after junction\n---\n",
    )
    .unwrap();
    create_dir_junction_or_symlink(&skills_root.join("a_link"), &z_real);

    let w_real = skills_root.join("w_real");
    std::fs::create_dir_all(&w_real).unwrap();
    std::fs::write(
        w_real.join("SKILL.md"),
        "---\nname: w-real\ndescription: Cross-level real dir\n---\n",
    )
    .unwrap();
    create_dir_junction_or_symlink(&skills_root.join("a_dir").join("link_to_w"), &w_real);

    // 3. Skill with Windows reserved name "NUL"
    let nul_dir = skills_root.join("nul-folder");
    std::fs::create_dir_all(&nul_dir).unwrap();
    std::fs::write(
        nul_dir.join("SKILL.md"),
        "---\nname: NUL\ndescription: Reserved name skill\n---\n",
    )
    .unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            agents_skills_dir: Some(skills_root.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();

    let discovered = core
        .discover_skills(DiscoverSkillsRequest::default())
        .unwrap();
    let z_dto = discovered
        .skills
        .iter()
        .find(|s| s.name == "z-real")
        .unwrap();
    assert!(!z_dto.is_junction, "a_link shadowed z_real: {z_dto:?}");
    assert!(z_dto.path.ends_with("z_real"));

    let w_dto = discovered
        .skills
        .iter()
        .find(|s| s.name == "w-real")
        .unwrap();
    assert!(!w_dto.is_junction, "link_to_w shadowed w_real: {w_dto:?}");

    let nul_dto = discovered
        .skills
        .iter()
        .find(|s| s.name == "nul-skill")
        .expect("NUL skill should disambiguate to nul-skill");
    assert!(!nul_dto.already_in_ssot);

    let imp = core
        .import_skills(ImportSkillsRequest {
            canonical_paths: vec![nul_dto.canonical_path.clone()],
        })
        .unwrap();
    assert_eq!(imp.imported.len(), 1);
    assert_eq!(imp.imported[0].name, "nul-skill");
    assert!(data_dir
        .join("ssot")
        .join("skills")
        .join("nul-skill")
        .join("SKILL.md")
        .exists());

    let discovered2 = core
        .discover_skills(DiscoverSkillsRequest::default())
        .unwrap();
    assert!(
        discovered2
            .skills
            .iter()
            .find(|s| s.name == "nul-skill")
            .unwrap()
            .already_in_ssot
    );

    // 4. Internal junction loop inside a skill dir must fail cleanly without expanding nested dirs
    let loop_skill = tmp.path().join("external_loop").join("loop-skill");
    std::fs::create_dir_all(loop_skill.join("sub")).unwrap();
    std::fs::write(
        loop_skill.join("SKILL.md"),
        "---\nname: loop-skill\ndescription: Has cycle\n---\n",
    )
    .unwrap();
    create_dir_junction_or_symlink(&loop_skill.join("sub").join("cycle"), &loop_skill);

    let loop_err = core
        .import_skills(ImportSkillsRequest {
            canonical_paths: vec![loop_skill.to_string_lossy().into_owned()],
        })
        .unwrap_err();
    assert_eq!(loop_err.kind(), ErrorKind::PathSafety);
    assert!(!data_dir
        .join("ssot")
        .join("skills")
        .join("loop-skill")
        .exists());
}

#[test]
fn regression_m2_codex_non_uuid_rename_and_long_thread_name() {
    use wp_core::dto::sessions::{IndexSessionsRequest, SessionSearchQuery};
    use wp_core::sessions::SessionSourceRoots;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join(".codex");
    std::fs::create_dir_all(codex_home.join("sessions")).unwrap();

    let long_title = "T".repeat(145);
    let idx_path = codex_home.join("session_index.jsonl");
    std::fs::write(
        &idx_path,
        format!(
            "{{\"id\":\"custom-ext-id-1\",\"thread_name\":\"Initial Custom Name\",\"updated_at\":\"2026-11-25T10:00:00Z\"}}\n\
             {{\"id\":\"long-ext-id-2\",\"thread_name\":\"{long_title}\",\"updated_at\":\"2026-11-25T10:00:00Z\"}}\n"
        ),
    )
    .unwrap();

    // Non-UUID filename rollout (id comes from session_meta.payload.id)
    std::fs::write(
        codex_home.join("sessions").join("custom-rollout.jsonl"),
        "{\"timestamp\":\"2026-11-25T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"custom-ext-id-1\"}}\n\
         {\"timestamp\":\"2026-11-25T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Non UUID rollout body\"}]}}\n",
    )
    .unwrap();

    std::fs::write(
        codex_home.join("sessions").join("long-rollout.jsonl"),
        "{\"timestamp\":\"2026-11-25T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"long-ext-id-2\"}}\n\
         {\"timestamp\":\"2026-11-25T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Long thread name body\"}]}}\n",
    )
    .unwrap();

    let core = WpCore::open(&data_dir).unwrap();
    let roots = SessionSourceRoots {
        codex_home: Some(codex_home),
        ..SessionSourceRoots::isolated_empty()
    };

    let idx1 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx1.indexed_files, 2);
    assert_eq!(idx1.skipped_unchanged, 0);

    // Unchanged >120-char thread_name MUST skip cleanly on second run
    let idx2 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx2.indexed_files, 0);
    assert_eq!(idx2.skipped_unchanged, 2);

    // Rename non-UUID rollout in session_index.jsonl -> MUST be detected on third run
    std::fs::write(
        &idx_path,
        format!(
            "{{\"id\":\"custom-ext-id-1\",\"thread_name\":\"Renamed Non-UUID Thread\",\"updated_at\":\"2026-11-25T10:05:00Z\"}}\n\
             {{\"id\":\"long-ext-id-2\",\"thread_name\":\"{long_title}\",\"updated_at\":\"2026-11-25T10:00:00Z\"}}\n"
        ),
    )
    .unwrap();

    let idx3 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx3.indexed_files, 1);
    assert_eq!(idx3.skipped_unchanged, 1);

    let hits = core
        .search_sessions(SessionSearchQuery {
            q: "Renamed Non-UUID Thread".to_string(),
            client: Some(ClientSource::Codex),
            limit: Some(5),
        })
        .unwrap();
    assert_eq!(hits.hits.len(), 1);
}

#[test]
fn regression_m2_rollback_empty_cross_op_and_crlf_toml() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sync::{
        McpRegisterRequest, McpTargetClient, SyncApplyRequest, SyncRollbackRequest,
        UpdateGlobalRulesRequest,
    };

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();

    let codex_toml = codex_home.join("config.toml");
    let crlf_orig = "# Codex CRLF\r\nmodel_provider = \"custom\"\r\n\r\n[model_providers.custom]\r\nname = \"custom\"\r\n";
    std::fs::write(&codex_toml, crlf_orig.as_bytes()).unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "Rule one\n".to_string(),
    })
    .unwrap();

    let sync1 = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert!(!sync1.backup_id.is_empty());

    // No-op sync_apply returns empty backup_id ""
    let sync_noop = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert!(sync_noop.backup_id.is_empty());

    // Passing Some("") or Some("  ") to sync_rollback MUST reject without rolling back sync1
    let empty_err = core
        .sync_rollback(SyncRollbackRequest {
            backup_id: Some(String::new()),
        })
        .unwrap_err();
    assert_eq!(empty_err.kind(), ErrorKind::Validation);
    let ws_err = core
        .sync_rollback(SyncRollbackRequest {
            backup_id: Some("   ".to_string()),
        })
        .unwrap_err();
    assert_eq!(ws_err.kind(), ErrorKind::Validation);
    assert!(codex_home.join("AGENTS.md").exists());

    // Register MCP on CRLF config.toml -> verify zero bare LF
    let mcp1 = core
        .mcp_register(McpRegisterRequest {
            clients: vec![McpTargetClient::Codex],
            command_path: Some("wp-mcp".to_string()),
        })
        .unwrap();
    let raw_toml = std::fs::read_to_string(&codex_toml).unwrap();
    assert!(raw_toml.contains("\r\n[mcp_servers.work-platform]\r\n"));
    assert!(
        !raw_toml.replace("\r\n", "").contains('\n'),
        "CRLF config.toml must not contain bare LF lines:\n{raw_toml:?}"
    );

    // Cross-operation backup_id MUST return NotFound, not Conflict
    let cross_err1 = core
        .sync_rollback(SyncRollbackRequest {
            backup_id: Some(mcp1.backup_id.clone()),
        })
        .unwrap_err();
    assert_eq!(cross_err1.kind(), ErrorKind::NotFound);

    let cross_err2 = core
        .mcp_rollback(SyncRollbackRequest {
            backup_id: Some(sync1.backup_id),
        })
        .unwrap_err();
    assert_eq!(cross_err2.kind(), ErrorKind::NotFound);

    // Real mcp_rollback restores exact CRLF bytes
    core.mcp_rollback(SyncRollbackRequest {
        backup_id: Some(mcp1.backup_id),
    })
    .unwrap();
    assert_eq!(std::fs::read(&codex_toml).unwrap(), crlf_orig.as_bytes());
}

#[test]
fn f15_skill_promotion_collision_idempotency_import_and_concurrency() {
    use std::sync::Barrier;
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sync::ImportSkillsRequest;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");
    let agents_skills = clients.join(".agents").join("skills");
    let imported_dir = agents_skills.join("imported-skill");
    std::fs::create_dir_all(&imported_dir).unwrap();
    let imported_bytes =
        b"---\nname: imported-skill\ndescription: \"Imported\"\n---\n\nOriginal imported body\n";
    std::fs::write(imported_dir.join("SKILL.md"), imported_bytes).unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            agents_skills_dir: Some(agents_skills.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };

    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Knowledge Proj".to_string(),
        slug: Some("knowledge-proj".to_string()),
        description: None,
        status: None,
        next_action: None,
        local_path: None,
        quick_commands: vec![],
    })
    .unwrap();

    // 1. First skill promotion succeeds
    let r1 = core
        .promote_knowledge(
            "knowledge-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "First skill body".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("collision-skill".to_string()),
                title: Some("Collision Skill".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(!r1.deduplicated);
    let skill_path = PathBuf::from(&r1.target_path);
    assert!(skill_path.is_file());
    let first_bytes = std::fs::read(&skill_path).unwrap();

    // 2. Exact-match re-promotion is idempotent (deduplicated == true, disk unchanged)
    let r_dup = core
        .promote_knowledge(
            "knowledge-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "First skill body".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("collision-skill".to_string()),
                title: Some("Collision Skill".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(r_dup.deduplicated);
    assert_eq!(r_dup.target_path, r1.target_path);
    assert_eq!(std::fs::read(&skill_path).unwrap(), first_bytes);

    // 3. Different body on existing skill_name MUST return Conflict and preserve first bytes
    let err = core
        .promote_knowledge(
            "knowledge-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Second skill body".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("collision-skill".to_string()),
                title: Some("Collision Skill".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Conflict);
    assert_eq!(std::fs::read(&skill_path).unwrap(), first_bytes);

    // 4. Manual deletion + exact-hash re-promotion re-materializes SKILL.md cleanly
    std::fs::remove_file(&skill_path).unwrap();
    assert!(!skill_path.exists());
    let r_rewritten = core
        .promote_knowledge(
            "knowledge-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "First skill body".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("collision-skill".to_string()),
                title: Some("Collision Skill".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(!r_rewritten.deduplicated);
    assert!(skill_path.is_file());
    assert_eq!(std::fs::read(&skill_path).unwrap(), first_bytes);

    // 5. Collision against an imported skill (ssot_skills + disk) returns Conflict
    let imp = core
        .import_skills(ImportSkillsRequest {
            canonical_paths: vec![imported_dir.to_string_lossy().into_owned()],
        })
        .unwrap();
    assert_eq!(imp.imported.len(), 1);
    let ssot_imported_md = data_dir
        .join("ssot")
        .join("skills")
        .join("imported-skill")
        .join("SKILL.md");
    assert_eq!(std::fs::read(&ssot_imported_md).unwrap(), imported_bytes);

    let imp_err = core
        .promote_knowledge(
            "knowledge-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Decisions,
                entry_text: "Attempt to overwrite imported skill".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("imported-skill".to_string()),
                title: Some("Overwrite".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap_err();
    assert_eq!(imp_err.kind(), ErrorKind::Conflict);
    assert_eq!(std::fs::read(&ssot_imported_md).unwrap(), imported_bytes);

    // 6. Concurrent promotion race on same skill_name: exactly 1 succeeds, others get Conflict
    let threads_n = 4usize;
    let barrier = Arc::new(Barrier::new(threads_n));
    let mut handles = Vec::with_capacity(threads_n);
    for idx in 0..threads_n {
        let data_dir_c = data_dir.clone();
        let barrier_c = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            let thread_core = WpCore::open(&data_dir_c).unwrap();
            barrier_c.wait();
            thread_core.promote_knowledge(
                "knowledge-proj",
                PromoteKnowledgeRequest {
                    source_file: KnowledgeSourceFile::Memory,
                    entry_text: format!("Concurrent body #{idx}"),
                    target_kind: PromotionTargetKind::Skill,
                    skill_name: Some("race-skill".to_string()),
                    title: Some(format!("Race Title {idx}")),
                    trigger_sync: false,
                },
            )
        }));
    }

    let mut successes = Vec::new();
    let mut conflicts = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(resp) => successes.push(resp),
            Err(e) => {
                assert_eq!(e.kind(), ErrorKind::Conflict, "unexpected error: {e}");
                conflicts += 1;
            }
        }
    }
    assert_eq!(successes.len(), 1);
    assert_eq!(conflicts, threads_n - 1);
    let race_md = data_dir
        .join("ssot")
        .join("skills")
        .join("race-skill")
        .join("SKILL.md");
    let race_content = std::fs::read_to_string(&race_md).unwrap();
    assert!(
        race_content.contains(&successes[0].promoted_title),
        "winner's SKILL.md should be preserved, got:\n{race_content}"
    );

    // 7. GlobalRule distinct entries with same title still succeed without collision
    let g1 = core
        .promote_knowledge(
            "knowledge-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Rule body alpha".to_string(),
                target_kind: PromotionTargetKind::GlobalRule,
                skill_name: None,
                title: Some("Shared Rule Title".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    let g2 = core
        .promote_knowledge(
            "knowledge-proj",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Rule body beta".to_string(),
                target_kind: PromotionTargetKind::GlobalRule,
                skill_name: None,
                title: Some("Shared Rule Title".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(!g1.deduplicated);
    assert!(!g2.deduplicated);
}

#[test]
fn regression_t5_gap01_gap02_handoff_preflight_atomicity_and_marker_injection() {
    use wp_core::dto::common::{ClientSource, ProjectStatus};
    use wp_core::dto::mcp::HandoffUpdateInput;
    use wp_core::dto::projects::CreateProjectRequest;
    use wp_core::dto::sync::UpdateGlobalRulesRequest;
    use wp_core::sync::managed_block::{upsert_managed_block, ManagedScope};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let block_repo = tmp.path().join("block_repo");
    std::fs::create_dir_all(&block_repo).unwrap();
    // Regular file blocking `.agent/rules/work-platform.md`
    std::fs::write(block_repo.join(".agent"), "not-a-directory").unwrap();

    let core = WpCore::open(&data_dir).unwrap();
    let proj = core
        .create_project(CreateProjectRequest {
            name: "Block Repo".to_string(),
            slug: Some("block-repo".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Original Next".to_string()),
            local_path: Some(block_repo.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();

    let status_path = data_dir
        .join("projects")
        .join("block-repo")
        .join("STATUS.md");
    let status_before = std::fs::read(&status_path).unwrap();

    // T5-GAP-01: preflight catches regular `.agents` file with Validation and leaves 0 handoffs
    let err = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "block-repo".to_string(),
            summary_lines: vec![
                "Line 1".to_string(),
                "Line 2".to_string(),
                "Line 3".to_string(),
            ],
            next_action: Some("Should Rollback".to_string()),
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: Some("Should not persist".to_string()),

            context: None,
        })
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);
    assert_eq!(core.list_recent_handoffs(&proj.id, 10).unwrap().len(), 0);
    assert_eq!(std::fs::read(&status_path).unwrap(), status_before);

    // T5-GAP-02: reject WORK_PLATFORM:MANAGED: marker injection across upsert, global rules, and handoff
    let err_upsert = upsert_managed_block(
        "",
        ManagedScope::GlobalRules,
        "# Rules\n<!-- WORK_PLATFORM:MANAGED:END -->\n- Rule 1\n",
    )
    .unwrap_err();
    assert_eq!(err_upsert.kind(), ErrorKind::Validation);

    let global_rules_path = data_dir.join("ssot").join("global_rules.md");
    let rules_before = std::fs::read(&global_rules_path).unwrap();
    let err_rules = core
        .update_global_rules(UpdateGlobalRulesRequest {
            content: "# Rules\n<!-- WORK_PLATFORM:MANAGED:END -->\n- Rule 1\n".to_string(),
        })
        .unwrap_err();
    assert_eq!(err_rules.kind(), ErrorKind::Validation);
    assert_eq!(std::fs::read(&global_rules_path).unwrap(), rules_before);

    let clean_repo = tmp.path().join("clean_repo");
    std::fs::create_dir_all(&clean_repo).unwrap();
    let p_clean = core
        .create_project(CreateProjectRequest {
            name: "Clean Repo".to_string(),
            slug: Some("clean-repo".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: Some(clean_repo.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();

    let err_hoff = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "clean-repo".to_string(),
            summary_lines: vec![
                "Line 1".to_string(),
                "Inject <!-- WORK_PLATFORM:MANAGED:END -->".to_string(),
                "Line 3".to_string(),
            ],
            next_action: None,
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: None,

            context: None,
        })
        .unwrap_err();
    assert_eq!(err_hoff.kind(), ErrorKind::Validation);
    assert_eq!(core.list_recent_handoffs(&p_clean.id, 10).unwrap().len(), 0);
}

#[test]
fn regression_t5_gap04_relay_sync_drains_105_local_ideas_across_batches() {
    use wp_core::dto::ideas::CreateIdeaRequest;
    use wp_core::dto::relay::RelaySyncResponse;

    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path().join("data")).unwrap();

    let mut created_ids = Vec::new();
    for i in 1..=105 {
        let idea = core
            .create_idea(CreateIdeaRequest {
                title: Some(format!("Local Idea {i:03}")),
                body: Some(format!("Body {i:03}")),
                tags: vec!["batch".to_string()],
                source: Some("local".to_string()),
                ..Default::default()
            })
            .unwrap();
        created_ids.push(idea.id);
    }

    // Batch 1: oldest 100
    let req1 = core.prepare_relay_sync_request().unwrap();
    assert_eq!(req1.local_ideas.len(), 100);
    assert_eq!(req1.local_ideas[0].title, "Local Idea 001");
    assert_eq!(req1.local_ideas[99].title, "Local Idea 100");
    let pushed1: Vec<String> = req1.local_ideas.iter().map(|i| i.id.clone()).collect();
    core.apply_relay_sync_response_with_pushed(
        RelaySyncResponse {
            latest_seq: 0,
            remote_ideas: vec![],
            remote_notes: vec![],
        },
        req1.projects_snapshot.len(),
        &pushed1,
    )
    .unwrap();

    // Batch 2: remaining 5 (101..105)
    let req2 = core.prepare_relay_sync_request().unwrap();
    assert_eq!(req2.local_ideas.len(), 5);
    assert_eq!(req2.local_ideas[0].title, "Local Idea 101");
    assert_eq!(req2.local_ideas[4].title, "Local Idea 105");
    let pushed2: Vec<String> = req2.local_ideas.iter().map(|i| i.id.clone()).collect();
    core.apply_relay_sync_response_with_pushed(
        RelaySyncResponse {
            latest_seq: 0,
            remote_ideas: vec![],
            remote_notes: vec![],
        },
        req2.projects_snapshot.len(),
        &pushed2,
    )
    .unwrap();

    // Batch 3: completely drained
    let req3 = core.prepare_relay_sync_request().unwrap();
    assert!(req3.local_ideas.is_empty());

    let _ = created_ids;
}

#[test]
fn regression_t5_gap05_gap06_capsule_and_junction_git_exclusion() {
    use wp_core::dto::common::{ClientSource, ProjectStatus};
    use wp_core::dto::mcp::{GetProjectContextInput, HandoffUpdateInput};
    use wp_core::dto::projects::CreateProjectRequest;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let real_repo = tmp.path().join("real_repo");
    let mono_repo = tmp.path().join("mono_repo");
    let sub_real = mono_repo.join("subproj");
    std::fs::create_dir_all(&real_repo).unwrap();
    std::fs::create_dir_all(&sub_real).unwrap();

    let run_git = |repo: &Path, args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run_git(&real_repo, &["init", "-b", "main"]);
    run_git(&real_repo, &["config", "user.name", "WP Test"]);
    run_git(
        &real_repo,
        &["config", "user.email", "test@example.invalid"],
    );
    run_git(&real_repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(real_repo.join("README.md"), "root\n").unwrap();
    run_git(&real_repo, &["add", "."]);
    run_git(&real_repo, &["commit", "-m", "init"]);

    run_git(&mono_repo, &["init", "-b", "main"]);
    run_git(&mono_repo, &["config", "user.name", "WP Test"]);
    run_git(
        &mono_repo,
        &["config", "user.email", "test@example.invalid"],
    );
    run_git(&mono_repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(sub_real.join("lib.rs"), "pub fn ok() {}\n").unwrap();
    run_git(&mono_repo, &["add", "."]);
    run_git(&mono_repo, &["commit", "-m", "init sub"]);

    let j_repo = tmp.path().join("j_repo");
    let j_sub = tmp.path().join("j_sub");
    create_dir_junction_or_symlink(&j_repo, &real_repo);
    create_dir_junction_or_symlink(&j_sub, &sub_real);

    let core = WpCore::open(&data_dir).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Junction Root".to_string(),
        slug: Some("junc-repo".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: Some("Check clean".to_string()),
        local_path: Some(j_repo.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();
    core.create_project(CreateProjectRequest {
        name: "Junction Sub".to_string(),
        slug: Some("junc-sub".to_string()),
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: Some("Check sub clean".to_string()),
        local_path: Some(j_sub.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();

    // Handoff creates managed targets; commit them, then modify managed targets (T5-GAP-05)
    for slug in ["junc-repo", "junc-sub"] {
        core.handoff_update(HandoffUpdateInput {
            project_slug_or_path: slug.to_string(),
            summary_lines: vec![
                "Init 1".to_string(),
                "Init 2".to_string(),
                "Init 3".to_string(),
            ],
            next_action: None,
            client_source: ClientSource::Antigravity.as_str().to_string(),
            decision: None,

            context: None,
        })
        .unwrap();
    }
    run_git(&real_repo, &["add", "."]);
    run_git(&real_repo, &["commit", "-m", "commit managed"]);
    run_git(&mono_repo, &["add", "."]);
    run_git(&mono_repo, &["commit", "-m", "commit sub managed"]);

    // Second handoff modifies managed files only -> capsule must say "Git: Clean"
    let h2 = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "junc-repo".to_string(),
            summary_lines: vec![
                "Update 1".to_string(),
                "Update 2".to_string(),
                "Update 3".to_string(),
            ],
            next_action: None,
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: None,

            context: None,
        })
        .unwrap();
    assert!(
        h2.capsule.contains("Git: Clean"),
        "expected Clean in handoff_update capsule, got:\n{}",
        h2.capsule
    );
    let cap = core.generate_handoff_capsule("junc-repo").unwrap();
    assert!(
        cap.capsule_text.contains("Git: Clean"),
        "expected Clean in generate_handoff_capsule, got:\n{}",
        cap.capsule_text
    );

    // T5-GAP-06: delete `.agent/` on disk while tracked by Git -> still Clean on junction root & sub
    std::fs::remove_dir_all(real_repo.join(".agent")).unwrap();
    std::fs::remove_dir_all(sub_real.join(".agent")).unwrap();

    for slug in ["junc-repo", "junc-sub"] {
        let ctx = core
            .get_project_context(GetProjectContextInput {
                project_slug_or_path: slug.to_string(),
            })
            .unwrap();
        assert!(
            !ctx.git_uncommitted_warning.dirty,
            "{slug} falsely dirty after deleting .agents/: {:?}",
            ctx.git_uncommitted_warning
        );
        let cap_after = core.generate_handoff_capsule(slug).unwrap();
        assert!(
            cap_after.capsule_text.contains("Git: Clean"),
            "{slug} capsule falsely dirty:\n{}",
            cap_after.capsule_text
        );
    }
}

#[test]
fn regression_t5_gap07_gap08_gap09_gap10_gap11_core_edge_cases() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::common::{ClientSource, ProjectStatus};
    use wp_core::dto::context::{
        KnowledgeSourceFile, PromoteKnowledgeRequest, PromotionTargetKind, SlimContextRequest,
    };
    use wp_core::dto::ideas::{CreateIdeaRequest, ListIdeasQuery};
    use wp_core::dto::mcp::{HandoffUpdateInput, MemorySearchScope, SearchMemoryInput};
    use wp_core::dto::projects::CreateProjectRequest;
    use wp_core::dto::relay::UpdateSettingsRequest;
    use wp_core::dto::sessions::SessionSearchQuery;
    use wp_core::dto::sync::{SyncApplyRequest, UpdateGlobalRulesRequest};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let t3_target = tmp.path().join("t3_real_target");
    std::fs::create_dir_all(&t3_target).unwrap();
    let dangling_link = tmp.path().join("j_dangling");
    create_dir_junction_or_symlink(&dangling_link, &t3_target);
    std::fs::remove_dir_all(&t3_target).unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            t3_export_dir: Some(dangling_link.join("sub").to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();

    // T5-GAP-07: dangling junction rejected by update_settings AND sync_apply with Validation
    let err_set = core
        .update_settings(UpdateSettingsRequest {
            t3_export_dir: Some(dangling_link.join("sub").to_string_lossy().into_owned()),
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(err_set.kind(), ErrorKind::Validation);

    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "- Rule via test\n".to_string(),
    })
    .unwrap();
    let err_apply = core.sync_apply(SyncApplyRequest::default()).unwrap_err();
    assert_eq!(err_apply.kind(), ErrorKind::Validation);

    // T5-GAP-08: knowledge re-materialization for dangling SKILL.md link & deleted global_rules.md
    let proj = core
        .create_project(CreateProjectRequest {
            name: "T5 Edge Proj".to_string(),
            slug: Some("t5-edge".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();

    let p_skill = core
        .promote_knowledge(
            "t5-edge",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Skill body for link test".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("link-test-skill".to_string()),
                title: Some("Link Test Skill".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    let skill_md = PathBuf::from(&p_skill.target_path);
    std::fs::remove_file(&skill_md).unwrap();
    create_dir_junction_or_symlink(&skill_md, &tmp.path().join("nonexistent_skill_target"));
    let err_skill = core
        .promote_knowledge(
            "t5-edge",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Skill body for link test".to_string(),
                target_kind: PromotionTargetKind::Skill,
                skill_name: Some("link-test-skill".to_string()),
                title: Some("Link Test Skill".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap_err();
    assert_eq!(err_skill.kind(), ErrorKind::Conflict);

    let p_rule = core
        .promote_knowledge(
            "t5-edge",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Global rule rematerialization body".to_string(),
                target_kind: PromotionTargetKind::GlobalRule,
                skill_name: None,
                title: Some("Remat Rule".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(!p_rule.deduplicated);
    let global_rules_path = data_dir.join("ssot").join("global_rules.md");
    std::fs::remove_file(&global_rules_path).unwrap();
    let p_rule_re = core
        .promote_knowledge(
            "t5-edge",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Global rule rematerialization body".to_string(),
                target_kind: PromotionTargetKind::GlobalRule,
                skill_name: None,
                title: Some("Remat Rule".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(!p_rule_re.deduplicated);
    assert!(global_rules_path.exists());
    let p_rule_dup = core
        .promote_knowledge(
            "t5-edge",
            PromoteKnowledgeRequest {
                source_file: KnowledgeSourceFile::Memory,
                entry_text: "Global rule rematerialization body".to_string(),
                target_kind: PromotionTargetKind::GlobalRule,
                skill_name: None,
                title: Some("Remat Rule".to_string()),
                trigger_sync: false,
            },
        )
        .unwrap();
    assert!(p_rule_dup.deduplicated);

    // T5-GAP-09: 1,500 short tokens in search (repeated & distinct) must not trigger SQLite expression depth 500
    core.create_idea(CreateIdeaRequest {
        title: Some("Alpha a0 short match".to_string()),
        body: Some("testing short search".to_string()),
        ..Default::default()
    })
    .unwrap();
    let repeated_q = vec!["a"; 1500].join(" ");
    let unique_q = (0..1200)
        .map(|i| format!("x{i:x}"))
        .collect::<Vec<_>>()
        .join(" ");
    for q in [&repeated_q, &unique_q] {
        core.list_ideas(ListIdeasQuery {
            q: Some(q.clone()),
            ..Default::default()
        })
        .unwrap();
        core.search_sessions(SessionSearchQuery {
            q: q.clone(),
            client: None,
            limit: Some(10),
        })
        .unwrap();
        core.search_memory(SearchMemoryInput {
            query: q.clone(),
            scope: Some(MemorySearchScope::All),
            project_id: None,
            limit: Some(10),
        })
        .unwrap();
    }

    // T5-GAP-10: 2-pass multi-month slim_and_archive preserves cumulative count & archive files
    let now = chrono::Utc::now();
    let old1 = now - chrono::Duration::days(95);
    let old2 = now - chrono::Duration::days(60);
    let recent1 = now - chrono::Duration::days(5);
    let recent2 = now - chrono::Duration::days(1);
    let m1 = old1.format("%Y-%m").to_string();
    let m2 = old2.format("%Y-%m").to_string();
    let m3 = recent1.format("%Y-%m").to_string();
    let status_path = data_dir.join("projects").join("t5-edge").join("STATUS.md");
    std::fs::write(
        &status_path,
        format!(
            "# Status\n\n## Recent Handoffs\n\n\
             ### [{}] codex\n- Oldest entry\n\n\
             ### [{}] codex\n- Older entry\n\n\
             ### [{}] codex\n- Recent kept entry\n\n\
             ### [{}] codex\n- Newest entry\n",
            old1.format("%Y-%m-%dT10:00:00Z"),
            old2.format("%Y-%m-%dT10:00:00Z"),
            recent1.format("%Y-%m-%dT10:00:00Z"),
            recent2.format("%Y-%m-%dT10:00:00Z"),
        ),
    )
    .unwrap();
    let slim1 = core
        .slim_context(
            "t5-edge",
            SlimContextRequest {
                keep_last_n: Some(2),
                max_age_days: Some(30),
                dry_run: false,
            },
        )
        .unwrap();
    assert_eq!(slim1.archived_entries, 2);
    let after1 = std::fs::read_to_string(&status_path).unwrap();
    assert!(after1.contains("count=\"2\""), "after1:\n{after1}");
    assert!(
        after1.contains(&format!("STATUS_archive_{m1}.md")),
        "after1:\n{after1}"
    );
    assert!(
        after1.contains(&format!("STATUS_archive_{m2}.md")),
        "after1:\n{after1}"
    );

    let slim2 = core
        .slim_context(
            "t5-edge",
            SlimContextRequest {
                keep_last_n: Some(1),
                max_age_days: Some(30),
                dry_run: false,
            },
        )
        .unwrap();
    assert_eq!(slim2.archived_entries, 1);
    let after2 = std::fs::read_to_string(&status_path).unwrap();
    assert!(after2.contains("count=\"3\""), "after2:\n{after2}");
    assert!(
        after2.contains(&format!("STATUS_archive_{m1}.md")),
        "after2:\n{after2}"
    );
    assert!(
        after2.contains(&format!("STATUS_archive_{m2}.md")),
        "after2:\n{after2}"
    );
    assert!(
        after2.contains(&format!("STATUS_archive_{m3}.md")),
        "after2:\n{after2}"
    );

    // T5-GAP-11: list_recent_handoffs clamps usize::MAX & global_analytics respects window_days
    for i in 0..3 {
        core.handoff_update(HandoffUpdateInput {
            project_slug_or_path: "t5-edge".to_string(),
            summary_lines: vec![format!("H{i} 1"), format!("H{i} 2"), format!("H{i} 3")],
            next_action: None,
            client_source: ClientSource::Manual.as_str().to_string(),
            decision: None,

            context: None,
        })
        .unwrap();
    }
    let conn = rusqlite::Connection::open(data_dir.join("hub.db")).unwrap();
    conn.execute(
        "INSERT INTO handoffs (id, project_id, client_source, summary_lines_json, decision, next_action, capsule_text, created_at)
         VALUES ('old-h-2020', ?1, 'manual', '[\"a\",\"b\",\"c\"]', NULL, NULL, '', '2020-01-01T00:00:00Z')",
        [&proj.id],
    )
    .unwrap();
    assert_eq!(
        core.list_recent_handoffs(&proj.id, usize::MAX)
            .unwrap()
            .len(),
        4
    );
    let ga = core.global_analytics(Some(30)).unwrap();
    let pa = core.project_analytics("t5-edge", Some(30)).unwrap();
    assert_eq!(ga.total_handoffs, 3);
    assert_eq!(pa.total_handoffs, 3);
}

#[test]
fn regression_t5_iter2_01_midwrite_partial_rollback_handoff_and_sync_apply() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::common::{ClientSource, ProjectStatus};
    use wp_core::dto::mcp::HandoffUpdateInput;
    use wp_core::dto::projects::CreateProjectRequest;
    use wp_core::dto::sync::{SyncApplyRequest, SyncRollbackRequest, UpdateGlobalRulesRequest};

    #[cfg(windows)]
    fn set_readonly(path: &Path, readonly: bool) {
        let mut perms = std::fs::metadata(path).unwrap().permissions();
        perms.set_readonly(readonly);
        std::fs::set_permissions(path, perms).unwrap();
    }

    // 1. Handoff mid-write failure: target 1 (AGENTS.md) restored byte-for-byte when target 2 (GEMINI.md) fails
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let repo_dir = tmp.path().join("ro_repo");
    std::fs::create_dir_all(repo_dir.join(".agent").join("rules")).unwrap();

    let agents_path = repo_dir.join("AGENTS.md");
    let gemini_path = repo_dir.join("GEMINI.md");
    let rules_path = repo_dir
        .join(".agent")
        .join("rules")
        .join("work-platform.md");
    let orig_agents = b"# Original AGENTS\nKeep me intact.\n";
    let orig_gemini = b"# Original GEMINI\nReadonly target.\n";
    let orig_rules = b"# Original Rules\nUntouched target 3.\n";
    std::fs::write(&agents_path, orig_agents).unwrap();
    std::fs::write(&gemini_path, orig_gemini).unwrap();
    std::fs::write(&rules_path, orig_rules).unwrap();

    let core = WpCore::open(&data_dir).unwrap();
    let proj = core
        .create_project(CreateProjectRequest {
            name: "RO Midwrite Repo".to_string(),
            slug: Some("ro-midwrite".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Original Next".to_string()),
            local_path: Some(repo_dir.to_string_lossy().into_owned()),
            quick_commands: vec![],
        })
        .unwrap();

    let status_path = data_dir
        .join("projects")
        .join("ro-midwrite")
        .join("STATUS.md");
    let status_before = std::fs::read(&status_path).unwrap();

    #[cfg(windows)]
    set_readonly(&gemini_path, true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let rules_parent = rules_path.parent().unwrap();
        let mut p = std::fs::metadata(rules_parent).unwrap().permissions();
        p.set_mode(0o555);
        std::fs::set_permissions(rules_parent, p).unwrap();
    }

    let err_ho = core
        .handoff_update(HandoffUpdateInput {
            project_slug_or_path: "ro-midwrite".to_string(),
            summary_lines: vec![
                "Midwrite fail 1".to_string(),
                "Midwrite fail 2".to_string(),
                "Midwrite fail 3".to_string(),
            ],
            next_action: Some("Should Rollback".to_string()),
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: Some("Should Rollback Decision".to_string()),

            context: None,
        })
        .unwrap_err();
    assert_eq!(err_ho.kind(), ErrorKind::Io);

    #[cfg(windows)]
    set_readonly(&gemini_path, false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let rules_parent = rules_path.parent().unwrap();
        let mut p = std::fs::metadata(rules_parent).unwrap().permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(rules_parent, p).unwrap();
    }

    assert_eq!(std::fs::read(&agents_path).unwrap(), orig_agents);
    assert_eq!(std::fs::read(&gemini_path).unwrap(), orig_gemini);
    assert_eq!(std::fs::read(&rules_path).unwrap(), orig_rules);
    assert_eq!(std::fs::read(&status_path).unwrap(), status_before);
    assert_eq!(core.list_recent_handoffs(&proj.id, 10).unwrap().len(), 0);

    // 2. sync_apply mid-write failure: codex/AGENTS.md restored byte-for-byte when cindy/AGENTS.md fails
    let tmp2 = TempDir::new().unwrap();
    let data2 = tmp2.path().join("data");
    let codex_dir = tmp2.path().join("codex");
    let cindy_dir = tmp2.path().join("cindy");
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::create_dir_all(&cindy_dir).unwrap();

    let codex_agents = codex_dir.join("AGENTS.md");
    let cindy_agents = cindy_dir.join("AGENTS.md");
    let orig_codex = b"# Original Codex\nKeep me intact.\n";
    let orig_cindy = b"# Original Cindy\nReadonly target.\n";
    std::fs::write(&codex_agents, orig_codex).unwrap();
    std::fs::write(&cindy_agents, orig_cindy).unwrap();

    let cfg2 = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            codex_home: Some(codex_dir.to_string_lossy().into_owned()),
            cindy_home: Some(cindy_dir.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core2 = WpCore::open_with_config(&data2, cfg2).unwrap();
    core2
        .update_global_rules(UpdateGlobalRulesRequest {
            content: "- Shared rule v1\n".to_string(),
        })
        .unwrap();

    #[cfg(windows)]
    set_readonly(&cindy_agents, true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&cindy_dir).unwrap().permissions();
        p.set_mode(0o555);
        std::fs::set_permissions(&cindy_dir, p).unwrap();
    }

    let err_apply = core2.sync_apply(SyncApplyRequest::default()).unwrap_err();
    assert_eq!(err_apply.kind(), ErrorKind::Io);

    #[cfg(windows)]
    set_readonly(&cindy_agents, false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&cindy_dir).unwrap().permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(&cindy_dir, p).unwrap();
    }

    assert_eq!(std::fs::read(&codex_agents).unwrap(), orig_codex);
    assert_eq!(std::fs::read(&cindy_agents).unwrap(), orig_cindy);

    // Normal sync_apply + sync_rollback still works completely intact after recovery
    let applied = core2.sync_apply(SyncApplyRequest::default()).unwrap();
    assert_eq!(applied.applied_targets.len(), 2);
    assert!(std::fs::read_to_string(&codex_agents)
        .unwrap()
        .contains("Shared rule v1"));
    let rolled = core2
        .sync_rollback(SyncRollbackRequest {
            backup_id: Some(applied.backup_id),
        })
        .unwrap();
    assert_eq!(rolled.restored_files.len(), 2);
    assert_eq!(std::fs::read(&codex_agents).unwrap(), orig_codex);
    assert_eq!(std::fs::read(&cindy_agents).unwrap(), orig_cindy);
}

#[test]
fn regression_t5_iter2_02_03_04_05_dir_targets_markers_and_analytics_window() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::common::{ClientSource, ProjectStatus};
    use wp_core::dto::ideas::{CreateIdeaRequest, IncubateIdeaRequest};
    use wp_core::dto::mcp::HandoffUpdateInput;
    use wp_core::dto::projects::{CreateProjectRequest, QuickCommand, UpdateProjectRequest};
    use wp_core::dto::sync::{
        DriftStatus, McpRegisterRequest, McpTargetClient, SyncApplyRequest, SyncPreviewRequest,
        SyncRollbackRequest, UpdateGlobalRulesRequest,
    };

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let gemini_dir = tmp.path().join("gemini");
    let codex_dir = tmp.path().join("codex");
    let t3_dir = tmp.path().join("t3");
    std::fs::create_dir_all(gemini_dir.join("config")).unwrap();
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::create_dir_all(&t3_dir).unwrap();

    // T5-ITER2-02: Directories at sync target paths (<t3>/work-platform-rules.md and <codex>/AGENTS.md)
    std::fs::create_dir_all(t3_dir.join("work-platform-rules.md")).unwrap();
    std::fs::create_dir_all(codex_dir.join("AGENTS.md")).unwrap();
    // T5-ITER2-03: Directory at codex/config.toml
    std::fs::create_dir_all(codex_dir.join("config.toml")).unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_dir.to_string_lossy().into_owned()),
            codex_home: Some(codex_dir.to_string_lossy().into_owned()),
            t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "- Rule check\n".to_string(),
    })
    .unwrap();

    // sync_preview succeeds without 500 Io and marks directory targets as CorruptedMarker
    let prev = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    let t3_prev = prev
        .targets
        .iter()
        .find(|t| t.target_id == "t3_global")
        .unwrap();
    assert_eq!(t3_prev.drift_status, DriftStatus::CorruptedMarker);
    let codex_prev = prev
        .targets
        .iter()
        .find(|t| t.target_id == "codex_global")
        .unwrap();
    assert_eq!(codex_prev.drift_status, DriftStatus::CorruptedMarker);

    // sync_apply rejects directory targets with Validation (422)
    let err_sync_t3 = core
        .sync_apply(SyncApplyRequest {
            project_id: None,
            target_ids: Some(vec!["t3_global".to_string()]),
        })
        .unwrap_err();
    assert_eq!(err_sync_t3.kind(), ErrorKind::Validation);

    let err_sync_codex = core
        .sync_apply(SyncApplyRequest {
            project_id: None,
            target_ids: Some(vec!["codex_global".to_string()]),
        })
        .unwrap_err();
    assert_eq!(err_sync_codex.kind(), ErrorKind::Validation);

    // T5-ITER2-03: mcp_register rejects directory at codex/config.toml with Validation (422)
    let err_mcp_dir = core
        .mcp_register(McpRegisterRequest {
            clients: vec![McpTargetClient::Codex],
            command_path: None,
        })
        .unwrap_err();
    assert_eq!(err_mcp_dir.kind(), ErrorKind::Validation);

    // T5-ITER2-03 mid-write rollback: replace directory with read-only file on target 2
    std::fs::remove_dir_all(codex_dir.join("config.toml")).unwrap();
    let ag_mcp = gemini_dir.join("config").join("mcp_config.json");
    let codex_cfg = codex_dir.join("config.toml");
    let orig_ag = b"{\"mcpServers\":{\"other\":{\"command\":\"ok\"}}}\n";
    let orig_codex_cfg = b"model = \"gpt-5\"\n";
    std::fs::write(&ag_mcp, orig_ag).unwrap();
    std::fs::write(&codex_cfg, orig_codex_cfg).unwrap();

    #[cfg(windows)]
    {
        let mut p = std::fs::metadata(&codex_cfg).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&codex_cfg, p).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&codex_dir).unwrap().permissions();
        p.set_mode(0o555);
        std::fs::set_permissions(&codex_dir, p).unwrap();
    }

    let err_mcp_mid = core
        .mcp_register(McpRegisterRequest {
            clients: vec![McpTargetClient::Antigravity, McpTargetClient::Codex],
            command_path: None,
        })
        .unwrap_err();
    assert_eq!(err_mcp_mid.kind(), ErrorKind::Io);

    #[cfg(windows)]
    #[allow(clippy::permissions_set_readonly_false)]
    {
        let mut p = std::fs::metadata(&codex_cfg).unwrap().permissions();
        p.set_readonly(false);
        std::fs::set_permissions(&codex_cfg, p).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&codex_dir).unwrap().permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(&codex_dir, p).unwrap();
    }

    assert_eq!(std::fs::read(&ag_mcp).unwrap(), orig_ag);
    assert_eq!(std::fs::read(&codex_cfg).unwrap(), orig_codex_cfg);

    // mcp_rollback rejects if a target was turned into a directory after registration
    let ok_mcp = core
        .mcp_register(McpRegisterRequest {
            clients: vec![McpTargetClient::Codex],
            command_path: None,
        })
        .unwrap();
    std::fs::remove_file(&codex_cfg).unwrap();
    std::fs::create_dir_all(&codex_cfg).unwrap();
    let err_mcp_rb = core
        .mcp_rollback(SyncRollbackRequest {
            backup_id: Some(ok_mcp.backup_id),
        })
        .unwrap_err();
    assert_eq!(err_mcp_rb.kind(), ErrorKind::Validation);

    // T5-ITER2-04: Reject WORK_PLATFORM:MANAGED: markers in project.name & quick_commands across create/update/incubate
    let marker_str = "Bad <!-- WORK_PLATFORM:MANAGED:END -->";
    assert_eq!(
        core.create_project(CreateProjectRequest {
            name: marker_str.to_string(),
            slug: None,
            description: None,
            status: None,
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap_err()
        .kind(),
        ErrorKind::Validation
    );
    assert_eq!(
        core.create_project(CreateProjectRequest {
            name: "Valid Name".to_string(),
            slug: None,
            description: None,
            status: None,
            next_action: None,
            local_path: None,
            quick_commands: vec![QuickCommand {
                label: "dev".to_string(),
                command: format!("echo {marker_str}"),
            }],
        })
        .unwrap_err()
        .kind(),
        ErrorKind::Validation
    );
    assert_eq!(
        core.create_project(CreateProjectRequest {
            name: "Valid Name".to_string(),
            slug: None,
            description: None,
            status: None,
            next_action: None,
            local_path: None,
            quick_commands: vec![QuickCommand {
                label: "WORK_PLATFORM:MANAGED:START".to_string(),
                command: "echo ok".to_string(),
            }],
        })
        .unwrap_err()
        .kind(),
        ErrorKind::Validation
    );

    let clean_proj = core
        .create_project(CreateProjectRequest {
            name: "Clean Proj".to_string(),
            slug: Some("clean-proj-m".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();

    assert_eq!(
        core.update_project(
            &clean_proj.id,
            UpdateProjectRequest {
                name: Some(marker_str.to_string()),
                ..Default::default()
            }
        )
        .unwrap_err()
        .kind(),
        ErrorKind::Validation
    );
    assert_eq!(
        core.update_project(
            &clean_proj.id,
            UpdateProjectRequest {
                quick_commands: Some(vec![QuickCommand {
                    label: "dev".to_string(),
                    command: marker_str.to_string(),
                }]),
                ..Default::default()
            }
        )
        .unwrap_err()
        .kind(),
        ErrorKind::Validation
    );

    let evil_idea = core
        .create_idea(CreateIdeaRequest {
            title: Some(marker_str.to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        core.incubate_idea(&evil_idea.id, IncubateIdeaRequest::default())
            .unwrap_err()
            .kind(),
        ErrorKind::Validation
    );
    let clean_idea = core
        .create_idea(CreateIdeaRequest {
            title: Some("Clean Idea".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        core.incubate_idea(
            &clean_idea.id,
            IncubateIdeaRequest {
                quick_commands: vec![QuickCommand {
                    label: "dev".to_string(),
                    command: marker_str.to_string(),
                }],
                ..Default::default()
            }
        )
        .unwrap_err()
        .kind(),
        ErrorKind::Validation
    );

    // T5-ITER2-05: global_analytics.client_activity handoffs respect window_days and sum to total_handoffs
    for i in 0..3 {
        core.handoff_update(HandoffUpdateInput {
            project_slug_or_path: clean_proj.slug.clone(),
            summary_lines: vec![
                format!("Line {i}a"),
                format!("Line {i}b"),
                format!("Line {i}c"),
            ],
            next_action: None,
            client_source: ClientSource::Codex.as_str().to_string(),
            decision: None,

            context: None,
        })
        .unwrap();
    }
    {
        let conn = core.conn().unwrap();
        conn.execute(
            "INSERT INTO handoffs (id, project_id, client_source, summary_lines_json, decision, next_action, capsule_text, created_at)
             VALUES ('old-2020-iter2', ?1, 'claude', '[\"a\",\"b\",\"c\"]', NULL, NULL, '', '2020-01-01T00:00:00Z')",
            [&clean_proj.id],
        )
        .unwrap();
    }
    let ga = core.global_analytics(Some(30)).unwrap();
    let sum_client_handoffs: u32 = ga.client_activity.iter().map(|c| c.handoffs).sum();
    assert_eq!(ga.total_handoffs, 3);
    assert_eq!(sum_client_handoffs, ga.total_handoffs);
}

#[test]
fn project_bound_ideas_7d_dates_and_4client_prompt_presets_sync() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sync::{
        CreatePromptPresetRequest, SyncApplyRequest, SyncPreviewRequest, UpdateGlobalRulesRequest,
        UpdatePromptPresetRequest,
    };

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");
    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let claude_home = clients.join(".claude");
    let t3_dir = clients.join("t3");
    std::fs::create_dir_all(&gemini_root).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::create_dir_all(&claude_home).unwrap();
    std::fs::create_dir_all(&t3_dir).unwrap();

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

    // 1. ProjectDto exposes 7-day dates alongside 7-day counts
    let proj_a = core
        .create_project(CreateProjectRequest {
            name: "Alpha Project".to_string(),
            slug: Some("alpha-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();
    let proj_b = core
        .create_project(CreateProjectRequest {
            name: "Beta Project".to_string(),
            slug: Some("beta-proj".to_string()),
            description: None,
            status: Some(ProjectStatus::Incubating),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();
    assert_eq!(proj_a.recent_activity_7d.len(), 7);
    assert_eq!(proj_a.recent_activity_dates_7d.len(), 7);
    assert!(proj_a
        .recent_activity_dates_7d
        .iter()
        .all(|d| d.len() == 5 && d.as_bytes()[2] == b'/'));

    // 2. Project-bound ideas: create with project_id, filter, reassign, clear, and keep unbound working
    let unbound = core
        .create_idea(CreateIdeaRequest {
            title: Some("Standalone idea".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert!(unbound.project_id.is_none());
    assert!(unbound.project_name.is_none());

    let bound = core
        .create_idea(CreateIdeaRequest {
            title: Some("Alpha feature idea".to_string()),
            body: Some("Add 7d chart".to_string()),
            tags: vec!["ui".to_string()],
            project_id: Some(proj_a.id.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(bound.project_id.as_deref(), Some(proj_a.id.as_str()));
    assert_eq!(bound.project_name.as_deref(), Some("Alpha Project"));

    let only_alpha = core
        .list_ideas(ListIdeasQuery {
            project_id: Some(proj_a.id.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(only_alpha.len(), 1);
    assert_eq!(only_alpha[0].id, bound.id);

    // Filter by slug also works
    let only_alpha_slug = core
        .list_ideas(ListIdeasQuery {
            project_id: Some("alpha-proj".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(only_alpha_slug.len(), 1);

    // Reassign to Beta
    let moved = core
        .update_idea(
            &bound.id,
            UpdateIdeaRequest {
                project_id: Some(Some(proj_b.id.clone())),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(moved.project_id.as_deref(), Some(proj_b.id.as_str()));
    assert_eq!(moved.project_name.as_deref(), Some("Beta Project"));

    // Clear project_id
    let cleared = core
        .update_idea(
            &bound.id,
            UpdateIdeaRequest {
                project_id: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(cleared.project_id.is_none());
    assert!(cleared.project_name.is_none());

    // 3. Personalized Prompt Presets CRUD + 4-Client Sync (Antigravity, Codex, Claude, T3)
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "- Base global rule.\n".to_string(),
    })
    .unwrap();

    let p_all = core
        .create_prompt_preset(CreatePromptPresetRequest {
            name: "Chinese Reply Style".to_string(),
            category: Some("style".to_string()),
            content: "Always answer concisely in Chinese.".to_string(),
            enabled: Some(true),
            target_clients: None, // defaults to all 4: antigravity, codex, claude, t3
        })
        .unwrap();
    assert_eq!(p_all.target_clients.len(), 4);

    let p_claude_only = core
        .create_prompt_preset(CreatePromptPresetRequest {
            name: "Claude XML Reasoning".to_string(),
            category: Some("workflow".to_string()),
            content: "Use structured checkpoints before refactoring.".to_string(),
            enabled: Some(true),
            target_clients: Some(vec![ClientSource::Claude]),
        })
        .unwrap();

    let p_disabled = core
        .create_prompt_preset(CreatePromptPresetRequest {
            name: "Disabled Preset".to_string(),
            category: None,
            content: "Should NOT appear in synced files.".to_string(),
            enabled: Some(false),
            target_clients: None,
        })
        .unwrap();
    assert!(!p_disabled.enabled);

    assert_eq!(core.list_prompt_presets().unwrap().len(), 3);

    let preview = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    let target_ids: Vec<&str> = preview
        .targets
        .iter()
        .map(|t| t.target_id.as_str())
        .collect();
    assert!(target_ids.contains(&"antigravity_global"));
    assert!(target_ids.contains(&"codex_global"));
    assert!(target_ids.contains(&"claude_global"));
    assert!(target_ids.contains(&"t3_global"));

    let applied = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert_eq!(applied.applied_targets.len(), 4);

    let ag_md = std::fs::read_to_string(gemini_root.join("GEMINI.md")).unwrap();
    let codex_md = std::fs::read_to_string(codex_home.join("AGENTS.md")).unwrap();
    let claude_md = std::fs::read_to_string(claude_home.join("CLAUDE.md")).unwrap();
    let t3_md = std::fs::read_to_string(t3_dir.join("work-platform-rules.md")).unwrap();

    for md in [&ag_md, &codex_md, &claude_md, &t3_md] {
        assert!(md.contains("Base global rule."));
        assert!(md.contains("Chinese Reply Style"));
        assert!(!md.contains("Should NOT appear"));
    }
    assert!(claude_md.contains("Claude XML Reasoning"));
    assert!(!codex_md.contains("Claude XML Reasoning"));
    assert!(!ag_md.contains("Claude XML Reasoning"));

    // Toggle off p_claude_only and delete p_disabled
    let toggled = core
        .update_prompt_preset(
            &p_claude_only.id,
            UpdatePromptPresetRequest {
                enabled: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!toggled.enabled);
    core.delete_prompt_preset(&p_disabled.id).unwrap();
    assert_eq!(core.list_prompt_presets().unwrap().len(), 2);

    core.sync_apply(SyncApplyRequest::default()).unwrap();
    let claude_md_after = std::fs::read_to_string(claude_home.join("CLAUDE.md")).unwrap();
    assert!(!claude_md_after.contains("Claude XML Reasoning"));
    assert!(claude_md_after.contains("Chinese Reply Style"));
}

#[test]
fn m2_sessions_instruction_filtering_and_project_discovery_clean_titles() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::sessions::{IndexSessionsRequest, SessionSearchQuery};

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
    let repo_dir = tmp.path().join("repos").join("m2-denoise-app");
    std::fs::create_dir_all(&repo_dir).unwrap();
    std::fs::create_dir_all(codex_home.join("sessions").join("2026").join("11")).unwrap();
    std::fs::create_dir_all(claude_home.join("projects").join("enc-proj")).unwrap();
    std::fs::create_dir_all(gemini_root.join("config")).unwrap();
    std::fs::create_dir_all(&cindy_home).unwrap();
    std::fs::create_dir_all(&agents_skills).unwrap();
    std::fs::create_dir_all(&t3_dir).unwrap();

    let repo_str = repo_dir.to_string_lossy().into_owned();
    let codex_file = codex_home
        .join("sessions")
        .join("2026")
        .join("11")
        .join("rollout-2026-11-26T10-00-00-11111111-1111-7111-8111-111111111111.jsonl");
    let agents_block = "# AGENTS.md instructions for synthetic repo\n\n<INSTRUCTIONS>\nObey repo rules.\n</INSTRUCTIONS>";
    let env_block = "<environment_context>\n<cwd>/synthetic</cwd>\n</environment_context>";
    let lines = [
        serde_json::json!({
            "timestamp": "2026-11-26T10:00:00Z",
            "type": "session_meta",
            "payload": { "id": "denoise-cx-1", "cwd": repo_str }
        }),
        serde_json::json!({
            "timestamp": "2026-11-26T10:00:01Z",
            "type": "response_item",
            "payload": { "role": "developer", "content": [{ "type": "input_text", "text": "SYSTEM_SECRET_PROMPT_IGNORE" }] }
        }),
        serde_json::json!({
            "timestamp": "2026-11-26T10:00:02Z",
            "type": "response_item",
            "payload": { "role": "user", "content": [
                { "type": "input_text", "text": agents_block },
                { "type": "input_text", "text": env_block }
            ] }
        }),
        serde_json::json!({
            "timestamp": "2026-11-26T10:00:03Z",
            "type": "response_item",
            "payload": { "role": "user", "content": [
                { "type": "input_text", "text": format!("{agents_block}\n\nFix WebView2 idle CPU spike") }
            ] }
        }),
        serde_json::json!({
            "timestamp": "2026-11-26T10:00:04Z",
            "type": "response_item",
            "payload": { "role": "assistant", "content": [{ "type": "output_text", "text": "Removed infinite CSS animations." }] }
        }),
    ];
    std::fs::write(
        &codex_file,
        lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();

    let claude_file = claude_home
        .join("projects")
        .join("enc-proj")
        .join("claude-denoise.jsonl");
    let claude_lines = [
        serde_json::json!({
            "type": "user",
            "isMeta": true,
            "sessionId": "denoise-cl-1",
            "cwd": repo_str,
            "timestamp": "2026-11-26T10:05:00Z",
            "message": { "role": "user", "content": "Skill expansion boilerplate" }
        }),
        serde_json::json!({
            "type": "user",
            "sessionId": "denoise-cl-1",
            "cwd": repo_str,
            "timestamp": "2026-11-26T10:05:01Z",
            "message": { "role": "user", "content": "<system-reminder>Internal reminder</system-reminder>\nAudit SQLite read-only mode" }
        }),
        serde_json::json!({
            "type": "user",
            "sessionId": "denoise-cl-1",
            "timestamp": "2026-11-26T10:05:02Z",
            "message": { "role": "user", "content": [{ "type": "tool_result", "content": "tool stdout ok" }] }
        }),
        serde_json::json!({
            "type": "assistant",
            "sessionId": "denoise-cl-1",
            "timestamp": "2026-11-26T10:05:03Z",
            "message": { "role": "assistant", "content": [{ "type": "text", "text": "Verified query_only pragma." }] }
        }),
    ];
    std::fs::write(
        &claude_file,
        claude_lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();

    let roots = ClientRootsConfig {
        use_system_defaults: false,
        gemini_root: Some(gemini_root.to_string_lossy().into_owned()),
        antigravity_root: Some(
            gemini_root
                .join("antigravity")
                .to_string_lossy()
                .into_owned(),
        ),
        codex_home: Some(codex_home.to_string_lossy().into_owned()),
        cindy_home: Some(cindy_home.to_string_lossy().into_owned()),
        cindy_global_home: None,
        claude_home: Some(claude_home.to_string_lossy().into_owned()),
        claude_json_path: Some(claude_json.to_string_lossy().into_owned()),
        agents_skills_dir: Some(agents_skills.to_string_lossy().into_owned()),
        t3_export_dir: Some(t3_dir.to_string_lossy().into_owned()),
        ..Default::default()
    };

    let core = WpCore::open_with_roots(&data_dir, roots.clone()).unwrap();
    let idx = core
        .index_sessions(IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx.indexed_files, 2);

    let recent = core.list_recent_sessions(None, Some(20)).unwrap();
    assert!(!recent.needs_reindex);
    assert_eq!(recent.hits.len(), 2);
    for hit in &recent.hits {
        assert_eq!(
            hit.external_session_id.as_deref(),
            Some(hit.session_id.as_str())
        );
        assert!(!hit.title.contains("AGENTS.md"));
        assert!(!hit.snippet.contains("<INSTRUCTIONS>"));
        assert!(!hit.snippet.contains("<environment_context>"));
        assert!(!hit.snippet.contains("<system-reminder>"));
    }

    let cx_hit = recent
        .hits
        .iter()
        .find(|h| h.session_id == "denoise-cx-1")
        .unwrap();
    assert!(cx_hit.snippet.contains("Fix WebView2 idle CPU spike"));
    assert!(cx_hit.title.contains("Fix WebView2 idle CPU spike"));

    let cl_hit = recent
        .hits
        .iter()
        .find(|h| h.session_id == "denoise-cl-1")
        .unwrap();
    assert!(cl_hit.snippet.contains("Audit SQLite read-only mode"));
    assert!(!cl_hit.snippet.contains("Skill expansion boilerplate"));

    // Developer prompt remains excluded from indexing/search
    let secret_search = core
        .search_sessions(SessionSearchQuery {
            q: "SYSTEM_SECRET_PROMPT_IGNORE".to_string(),
            client: None,
            limit: None,
        })
        .unwrap();
    assert!(secret_search.hits.is_empty());

    // Project discovery recent_titles also exclude injected instructions
    let discovered = core.discover_client_projects_with_roots(&roots).unwrap();
    let proj = discovered
        .projects
        .iter()
        .find(|p| p.name == "m2-denoise-app")
        .expect("discovered project");
    assert!(!proj.recent_titles.is_empty());
    for t in &proj.recent_titles {
        assert!(!t.contains("AGENTS.md"));
        assert!(!t.contains("<INSTRUCTIONS>"));
        assert!(!t.contains("<system-reminder>"));
        assert!(!t.contains("Skill expansion boilerplate"));
    }
}

#[test]
fn m2_sessions_migration_0008_stale_cache_refresh_and_antigravity_uuid_fallback() {
    use rusqlite::Connection;
    use wp_core::dto::sessions::IndexSessionsRequest;
    use wp_core::sessions::SessionSourceRoots;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join(".codex");
    let ag_root = tmp.path().join(".gemini").join("antigravity");
    std::fs::create_dir_all(codex_home.join("sessions")).unwrap();
    std::fs::create_dir_all(&ag_root).unwrap();

    let rollout = codex_home.join("sessions").join("rollout-stale-01.jsonl");
    std::fs::write(
        &rollout,
        concat!(
            "{\"timestamp\":\"2026-11-26T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"stale-01\"}}\n",
            "{\"timestamp\":\"2026-11-26T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"# AGENTS.md instructions\\n<INSTRUCTIONS>rules</INSTRUCTIONS>\"}]}}\n",
            "{\"timestamp\":\"2026-11-26T10:00:02Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Real user question after stale cache\"}]}}\n"
        ),
    )
    .unwrap();

    // Antigravity DB with bare UUID title & chunk_index out of physical insertion order
    let ag_db = ag_root.join("conversation_summaries.db");
    let uuid_conv = "11111111-2222-3333-4444-555555555555";
    {
        let conn = Connection::open(&ag_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT,
                preview TEXT,
                step_count INTEGER,
                last_modified_time TEXT,
                workspace_uris TEXT
            );
            CREATE TABLE conversations_fts (
                conversation_id TEXT,
                chunk_index INTEGER,
                workspace TEXT,
                user_body TEXT,
                agent_body TEXT
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![uuid_conv, uuid_conv, "", 4, "2026-11-26T11:00:00Z", "[]"],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversations_fts VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![uuid_conv, 1, "", "Second chunk user", "Second chunk agent"],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversations_fts VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                uuid_conv,
                0,
                "",
                "First chunk meaningful title",
                "First chunk reply"
            ],
        )
        .unwrap();
    }

    let core = WpCore::open(&data_dir).unwrap();
    let roots = SessionSourceRoots {
        codex_home: Some(codex_home),
        cindy_homes: vec![],
        antigravity_root: Some(ag_root),
        claude_root: None,
        ..SessionSourceRoots::isolated_empty()
    };

    let idx1 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx1.indexed_files, 2);

    // Check Antigravity UUID title fallback & chunk_index ordering
    let hits1 = core.list_recent_sessions(None, Some(10)).unwrap();
    let ag_hit = hits1
        .hits
        .iter()
        .find(|h| h.session_id == uuid_conv)
        .unwrap();
    assert_ne!(ag_hit.title, uuid_conv);
    assert!(ag_hit.title.contains("First chunk meaningful title"));
    let ag_detail = core.get_session_detail(&ag_hit.id).unwrap();
    assert_eq!(ag_detail.messages.len(), 4);
    assert_eq!(
        ag_detail.messages[0].content,
        "First chunk meaningful title"
    );
    assert_eq!(ag_detail.messages[2].content, "Second chunk user");

    // Simulate pre-M2 polluted row with parser_version = 1 and matching source_sha256
    let cx_hit = hits1
        .hits
        .iter()
        .find(|h| h.session_id == "stale-01")
        .unwrap();
    {
        let conn = core.conn().unwrap();
        conn.execute(
            "UPDATE sessions SET parser_version = 1, title = '# AGENTS.md instructions', preview = '# AGENTS.md instructions <INSTRUCTIONS>stale' WHERE id = ?1",
            [&cx_hit.id],
        )
        .unwrap();
    }

    // On-read sanitization hides polluted boilerplate & signals needs_reindex immediately
    let pre_refresh = core.list_recent_sessions(None, Some(10)).unwrap();
    assert!(pre_refresh.needs_reindex);
    let pre_cx = pre_refresh.hits.iter().find(|h| h.id == cx_hit.id).unwrap();
    assert!(!pre_cx.title.contains("AGENTS.md"));
    assert!(!pre_cx.snippet.contains("<INSTRUCTIONS>"));

    // First re-index refreshes only the stale row once
    let idx2 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx2.indexed_files, 1);
    assert_eq!(idx2.skipped_unchanged, 1);

    // Second re-index skips both unchanged rows
    let idx3 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx3.indexed_files, 0);
    assert_eq!(idx3.skipped_unchanged, 2);

    let post_refresh = core.list_recent_sessions(None, Some(10)).unwrap();
    assert!(!post_refresh.needs_reindex);
    let post_cx = post_refresh
        .hits
        .iter()
        .find(|h| h.id == cx_hit.id)
        .unwrap();
    assert!(post_cx
        .snippet
        .contains("Real user question after stale cache"));

    // Simulate parser_version = 2 row (e.g. clean title/preview but 64 KB body cap) -> upgrades to 3 once, then skips
    {
        let conn = core.conn().unwrap();
        conn.execute(
            "UPDATE sessions SET parser_version = 2 WHERE id = ?1",
            [&cx_hit.id],
        )
        .unwrap();
    }
    assert!(
        core.list_recent_sessions(None, Some(10))
            .unwrap()
            .needs_reindex
    );
    let idx4 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx4.indexed_files, 1);
    assert_eq!(idx4.skipped_unchanged, 1);
    let idx5 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx5.indexed_files, 0);
    assert_eq!(idx5.skipped_unchanged, 2);
    assert!(
        !core
            .list_recent_sessions(None, Some(10))
            .unwrap()
            .needs_reindex
    );
}

#[test]
fn m2_sessions_full_detail_beyond_64kb_zst_and_zip_export() {
    use rusqlite::Connection;
    use sha2::{Digest, Sha256};
    use std::io::{Cursor, Read};
    use wp_core::dto::sessions::IndexSessionsRequest;
    use wp_core::sessions::SessionSourceRoots;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join(".codex");
    let ag_root = tmp.path().join(".gemini").join("antigravity");
    let claude_root = tmp.path().join(".claude");
    std::fs::create_dir_all(codex_home.join("sessions")).unwrap();
    std::fs::create_dir_all(ag_root.join("brain").join("brain-01")).unwrap();
    std::fs::create_dir_all(claude_root.join("sessions")).unwrap();

    // 1. Codex > 90 KB .jsonl with traversal external_session_id
    let evil_sid = "../../etc/passwd:测试\\bad";
    let mut big_lines = vec![
        serde_json::json!({
            "timestamp": "2026-11-26T10:00:00Z",
            "type": "session_meta",
            "payload": { "id": evil_sid, "cwd": "d:/synthetic/big" }
        })
        .to_string(),
        serde_json::json!({
            "timestamp": "2026-11-26T10:00:01Z",
            "type": "response_item",
            "payload": { "role": "developer", "content": [{ "type": "input_text", "text": "Dev prompt folded in detail" }] }
        })
        .to_string(),
    ];
    let pad = "x".repeat(2000);
    for i in 0..48 {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        let ctype = if i % 2 == 0 {
            "input_text"
        } else {
            "output_text"
        };
        let text = if i == 47 {
            format!("FINAL_TURN_90KB_MARKER {pad}")
        } else {
            format!("Turn-{i:03} {pad}")
        };
        big_lines.push(
            serde_json::json!({
                "timestamp": format!("2026-11-26T10:{:02}:{:02}Z", i / 60, i % 60),
                "type": "response_item",
                "payload": { "role": role, "content": [{ "type": ctype, "text": text }] }
            })
            .to_string(),
        );
    }
    let big_jsonl = codex_home.join("sessions").join("rollout-big.jsonl");
    std::fs::write(&big_jsonl, big_lines.join("\n") + "\n").unwrap();
    assert!(std::fs::metadata(&big_jsonl).unwrap().len() > 90 * 1024);

    // 2. Multi-frame .jsonl.zst
    let zst_payload_1 = "{\"timestamp\":\"2026-11-26T11:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"zst-detail-1\"}}\n";
    let zst_payload_2 = "{\"timestamp\":\"2026-11-26T11:00:02Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"ZST multi-frame user message\"}]}}\n";
    let mut zst_bytes = encode_zstd_raw_frame(zst_payload_1.as_bytes());
    zst_bytes.extend_from_slice(&encode_zstd_raw_frame(zst_payload_2.as_bytes()));
    let zst_file = codex_home
        .join("sessions")
        .join("rollout-zst-detail.jsonl.zst");
    std::fs::write(&zst_file, zst_bytes).unwrap();

    // 3. Antigravity DB + >70 KB brain/*.md
    let ag_db = ag_root.join("conversation_summaries.db");
    {
        let conn = Connection::open(&ag_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, step_count INTEGER, last_modified_time TEXT, workspace_uris TEXT);
             CREATE TABLE conversations_fts (conversation_id TEXT, chunk_index INTEGER, workspace TEXT, user_body TEXT, agent_body TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES ('ag-zip-1', 'AG Zip Title', 'AG preview', 2, '2026-11-26T12:00:00Z', '[]')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversations_fts VALUES ('ag-zip-1', 0, '', 'AG user turn', 'AG agent turn')",
            [],
        )
        .unwrap();
    }
    let brain_md = ag_root.join("brain").join("brain-01").join("plan.md");
    std::fs::write(
        &brain_md,
        format!(
            "# Brain Full Plan\n{}\nBRAIN_END_TOKEN\n",
            "b".repeat(72 * 1024)
        ),
    )
    .unwrap();

    // 4. Claude with tool_result role normalization
    let claude_file = claude_root.join("sessions").join("cl-detail.jsonl");
    std::fs::write(
        &claude_file,
        concat!(
            "{\"type\":\"user\",\"sessionId\":\"cl-zip-1\",\"timestamp\":\"2026-11-26T13:00:00Z\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"<system-reminder>hint</system-reminder>\\nClaude question\"}]}}\n",
            "{\"type\":\"user\",\"sessionId\":\"cl-zip-1\",\"timestamp\":\"2026-11-26T13:00:01Z\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"content\":\"cargo ok\"}]}}\n",
            "{\"type\":\"assistant\",\"sessionId\":\"cl-zip-1\",\"timestamp\":\"2026-11-26T13:00:02Z\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"All good\"}]}}\n"
        ),
    )
    .unwrap();

    let core = WpCore::open(&data_dir).unwrap();
    let roots = SessionSourceRoots {
        codex_home: Some(codex_home),
        cindy_homes: vec![],
        antigravity_root: Some(ag_root),
        claude_root: Some(claude_root),
        ..SessionSourceRoots::isolated_empty()
    };
    let idx = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx.indexed_files, 5);

    let recent = core.list_recent_sessions(None, Some(20)).unwrap();
    let by_ext: std::collections::HashMap<String, String> = recent
        .hits
        .iter()
        .map(|h| (h.session_id.clone(), h.id.clone()))
        .collect();

    // Verify full detail > 64 KB + developer folded
    let big_id = &by_ext[evil_sid];
    let big_detail = core.get_session_detail(big_id).unwrap();
    assert_eq!(big_detail.messages.len(), 48);
    assert_eq!(big_detail.message_count, 48);
    assert!(big_detail.messages[47]
        .content
        .contains("FINAL_TURN_90KB_MARKER"));
    assert_eq!(big_detail.injected_instructions.len(), 1);
    assert_eq!(big_detail.injected_instructions[0].kind, "developer");
    assert!(big_detail.source_available);

    // Verify brain/*.md > 64 KB
    let brain_detail = core.get_session_detail(&by_ext["brain-01"]).unwrap();
    assert!(brain_detail.messages[0].content.contains("BRAIN_END_TOKEN"));

    // Verify Claude roles ("user", "tool", "assistant") & folded <system-reminder>
    let cl_detail = core.get_session_detail(&by_ext["cl-zip-1"]).unwrap();
    assert_eq!(cl_detail.injected_instructions.len(), 1);
    assert_eq!(cl_detail.messages.len(), 3);
    assert_eq!(cl_detail.messages[0].role, "user");
    assert_eq!(cl_detail.messages[1].role, "tool");
    assert_eq!(cl_detail.messages[2].role, "assistant");

    // Verify batch ZIP export (dedup + traversal sanitization + Antigravity DB without rawEntry)
    let ag_id = &by_ext["ag-zip-1"];
    let zst_id = &by_ext["zst-detail-1"];
    let cl_id = &by_ext["cl-zip-1"];
    let outcome = core
        .export_sessions_zip(&[
            big_id.clone(),
            big_id.clone(),
            zst_id.clone(),
            ag_id.clone(),
            cl_id.clone(),
        ])
        .unwrap();
    assert!(outcome.filename.ends_with(".zip"));
    assert_eq!(&outcome.bytes[..2], b"PK");

    let mut archive = zip::ZipArchive::new(Cursor::new(&outcome.bytes)).unwrap();
    let manifest_val: serde_json::Value = {
        let mut mf = archive.by_name("manifest.json").unwrap();
        let mut s = String::new();
        mf.read_to_string(&mut s).unwrap();
        serde_json::from_str(&s).unwrap()
    };
    assert_eq!(manifest_val["kind"], "wp-session-export");
    assert_eq!(manifest_val["packageVersion"], 1);
    let sess_arr = manifest_val["sessions"].as_array().unwrap();
    assert_eq!(sess_arr.len(), 4);

    for entry in sess_arr {
        let file_entry = entry["fileEntry"].as_str().unwrap();
        assert!(!file_entry.contains(".."));
        assert!(!file_entry.contains('\\'));
        assert!(!file_entry.contains(':'));
        let buf = {
            let mut f = archive.by_name(file_entry).unwrap();
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).unwrap();
            buf
        };
        assert_eq!(entry["sizeBytes"].as_u64().unwrap() as usize, buf.len());
        let actual_sha = hex::encode(Sha256::digest(&buf));
        assert_eq!(entry["sha256"].as_str().unwrap(), actual_sha);

        if entry["id"] == *ag_id {
            assert!(entry.get("rawEntry").is_none());
        } else {
            let raw_entry = entry["rawEntry"].as_str().unwrap();
            let mut rf = archive.by_name(raw_entry).unwrap();
            let mut rbuf = Vec::new();
            rf.read_to_end(&mut rbuf).unwrap();
            assert!(!rbuf.is_empty());
        }
    }

    // Deleted source file falls back gracefully to cached body_text
    std::fs::remove_file(&zst_file).unwrap();
    let fallback_detail = core.get_session_detail(zst_id).unwrap();
    assert!(!fallback_detail.source_available);
    assert!(fallback_detail.messages[0]
        .content
        .contains("ZST multi-frame user message"));
    let fallback_zip = core.export_session_zip(zst_id).unwrap();
    assert_eq!(&fallback_zip.bytes[..2], b"PK");

    // Search finds markers past 64 KB (both Codex >90 KB and Antigravity brain/*.md >72 KB)
    use wp_core::dto::sessions::SessionSearchQuery;
    let search_90kb = core
        .search_sessions(SessionSearchQuery {
            q: "FINAL_TURN_90KB_MARKER".to_string(),
            client: None,
            limit: None,
        })
        .unwrap();
    assert_eq!(search_90kb.hits.len(), 1);
    assert_eq!(search_90kb.hits[0].id, *big_id);

    let search_brain = core
        .search_sessions(SessionSearchQuery {
            q: "BRAIN_END_TOKEN".to_string(),
            client: None,
            limit: None,
        })
        .unwrap();
    assert_eq!(search_brain.hits.len(), 1);
    assert_eq!(search_brain.hits[0].session_id, "brain-01");
}

#[test]
fn m2_r2_search_beyond_512kb_v2_reindex_and_rollout_event_msg_developer_zip_dots() {
    use std::io::{Cursor, Read};
    use wp_core::dto::sessions::{IndexSessionsRequest, SessionSearchQuery};
    use wp_core::sessions::SessionSourceRoots;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join(".codex");
    std::fs::create_dir_all(codex_home.join("sessions")).unwrap();

    // 1. >512 KB, 124-turn Codex rollout session
    let mut big_lines = vec![serde_json::json!({
        "timestamp": "2026-11-26T10:00:00Z",
        "type": "session_meta",
        "payload": { "id": "oversized-512kb-124", "cwd": "d:/synthetic/512kb" }
    })
    .to_string()];
    let pad = "m".repeat(4500);
    for i in 0..124 {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        let ctype = if i % 2 == 0 {
            "input_text"
        } else {
            "output_text"
        };
        let text = if i == 123 {
            format!("END_512KB_124_TURNS_MARKER {pad}")
        } else {
            format!("Turn-{i:03} {pad}")
        };
        big_lines.push(
            serde_json::json!({
                "timestamp": format!("2026-11-26T10:{:02}:{:02}Z", i / 60, i % 60),
                "type": "response_item",
                "payload": { "role": role, "content": [{ "type": ctype, "text": text }] }
            })
            .to_string(),
        );
    }
    let big_file = codex_home.join("sessions").join("rollout-512kb.jsonl");
    std::fs::write(&big_file, big_lines.join("\n") + "\n").unwrap();
    assert!(std::fs::metadata(&big_file).unwrap().len() > 512 * 1024);

    // 2. Rollout with repeated dots in filename, developer response_item, and event_msg turns (no response_item user/assistant)
    let dev_event_file = codex_home.join("sessions").join("foo....bar.jsonl");
    std::fs::write(
        &dev_event_file,
        concat!(
            "{\"timestamp\":\"2026-11-26T11:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"dev-event-only\"}}\n",
            "{\"timestamp\":\"2026-11-26T11:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"developer\",\"content\":[{\"type\":\"input_text\",\"text\":\"Developer system instruction preserved\"}]}}\n",
            "{\"timestamp\":\"2026-11-26T11:00:02Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"Event user question\"}}\n",
            "{\"timestamp\":\"2026-11-26T11:00:03Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"agent_message\",\"message\":\"Event assistant reply\"}}\n"
        ),
    )
    .unwrap();

    let core = WpCore::open(&data_dir).unwrap();
    let roots = SessionSourceRoots {
        codex_home: Some(codex_home),
        cindy_homes: vec![],
        antigravity_root: None,
        claude_root: None,
        ..SessionSourceRoots::isolated_empty()
    };

    let idx1 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx1.indexed_files, 2);

    // Marker past 512 KB is searchable via FTS
    let hit_512 = core
        .search_sessions(SessionSearchQuery {
            q: "END_512KB_124_TURNS_MARKER".to_string(),
            client: None,
            limit: None,
        })
        .unwrap();
    assert_eq!(hit_512.hits.len(), 1);
    let big_id = hit_512.hits[0].id.clone();

    // Simulate legacy parser_version = 2 truncated row -> re-indexes once to v3, then skips
    {
        let conn = core.conn().unwrap();
        conn.execute(
            "UPDATE sessions SET parser_version = 2, body_text = 'truncated_at_64kb' WHERE id = ?1",
            [&big_id],
        )
        .unwrap();
    }
    let pre = core
        .search_sessions(SessionSearchQuery {
            q: "END_512KB_124_TURNS_MARKER".to_string(),
            client: None,
            limit: None,
        })
        .unwrap();
    assert!(pre.hits.is_empty());
    assert!(pre.needs_reindex);

    let idx2 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx2.indexed_files, 1);
    assert_eq!(idx2.skipped_unchanged, 1);

    let idx3 = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx3.indexed_files, 0);
    assert_eq!(idx3.skipped_unchanged, 2);

    let post = core
        .search_sessions(SessionSearchQuery {
            q: "END_512KB_124_TURNS_MARKER".to_string(),
            client: None,
            limit: None,
        })
        .unwrap();
    assert_eq!(post.hits.len(), 1);
    assert!(!post.needs_reindex);

    // Verify load_rollout_detail preserves both developer primary_inj and event_msg fallback_msgs
    let recent = core.list_recent_sessions(None, Some(10)).unwrap();
    let dev_hit = recent
        .hits
        .iter()
        .find(|h| h.session_id == "dev-event-only")
        .unwrap();
    let dev_detail = core.get_session_detail(&dev_hit.id).unwrap();
    assert_eq!(dev_detail.injected_instructions.len(), 1);
    assert_eq!(dev_detail.injected_instructions[0].kind, "developer");
    assert_eq!(
        dev_detail.injected_instructions[0].content,
        "Developer system instruction preserved"
    );
    assert_eq!(dev_detail.messages.len(), 2);
    assert_eq!(dev_detail.messages[0].role, "user");
    assert_eq!(dev_detail.messages[0].content, "Event user question");
    assert_eq!(dev_detail.messages[1].role, "assistant");
    assert_eq!(dev_detail.messages[1].content, "Event assistant reply");

    // Verify sanitize_zip_filename collapses repeated dots (`foo....bar.jsonl` -> `raw-foo.bar.jsonl`)
    let zip_out = core.export_session_zip(&dev_hit.id).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&zip_out.bytes)).unwrap();
    let manifest_val: serde_json::Value = {
        let mut mf = archive.by_name("manifest.json").unwrap();
        let mut s = String::new();
        mf.read_to_string(&mut s).unwrap();
        serde_json::from_str(&s).unwrap()
    };
    let raw_entry = manifest_val["sessions"][0]["rawEntry"].as_str().unwrap();
    assert!(
        !raw_entry.contains(".."),
        "rawEntry still had '..': {raw_entry}"
    );
    assert!(
        raw_entry.ends_with("/raw-foo.bar.jsonl"),
        "expected collapsed dot filename, got: {raw_entry}"
    );
}

#[test]
fn r5_paragraph_first_ideas_and_title_derivation() {
    use wp_core::dto::ideas::{CreateIdeaRequest, ListIdeasQuery, UpdateIdeaRequest};
    use wp_core::dto::mcp::CaptureIdeaInput;
    use wp_core::ideas::derive_idea_title;

    let tmp = TempDir::new().unwrap();
    let core = WpCore::open(tmp.path()).unwrap();

    // 1. CreateIdeaRequest deserialization variants
    let r_content: CreateIdeaRequest =
        serde_json::from_str(r#"{"content":"Only content","project_id":"p1"}"#).unwrap();
    assert_eq!(r_content.title, None);
    assert_eq!(r_content.content.as_deref(), Some("Only content"));
    assert_eq!(r_content.project_id.as_deref(), Some("p1"));

    let r_body: CreateIdeaRequest = serde_json::from_str(r#"{"body":"Only body"}"#).unwrap();
    assert_eq!(r_body.title, None);
    assert_eq!(r_body.body.as_deref(), Some("Only body"));

    let r_null_title: CreateIdeaRequest =
        serde_json::from_str(r#"{"title":null,"content":"Null title fallback"}"#).unwrap();
    assert_eq!(r_null_title.title, None);
    assert_eq!(r_null_title.content.as_deref(), Some("Null title fallback"));

    let r_empty: CreateIdeaRequest = serde_json::from_str(r#"{}"#).unwrap();
    assert_eq!(r_empty.title, None);
    assert_eq!(r_empty.body, None);
    assert_eq!(r_empty.content, None);

    // 2. >200-char English paragraph without title -> derives <= 120 chars and preserves full body
    let long_en = "Build an automated multi-client session watchdog that indexes JSONL logs incrementally, highlights stalled tasks, exports clean ZIP archives, and surfaces concise action prompts without blocking the main desktop UI thread during large workspace scans.";
    assert!(long_en.chars().count() > 200);
    let proj = core
        .create_project(CreateProjectRequest {
            name: "Watchdog Core".to_string(),
            slug: Some("watchdog-core".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: None,
            local_path: None,
            quick_commands: vec![],
        })
        .unwrap();

    let created_long = core
        .create_idea(CreateIdeaRequest {
            content: Some(format!("  {long_en}  ")),
            project_id: Some(proj.id.clone()),
            ..Default::default()
        })
        .unwrap();
    let derived_len = created_long.title.chars().count();
    assert!((1..=120).contains(&derived_len), "len={derived_len}");
    assert!(created_long.title.ends_with("..."));
    assert_eq!(created_long.body, long_en);
    assert_eq!(created_long.project_id.as_deref(), Some(proj.id.as_str()));

    // 3. CJK + multi-line + emoji derivation (<= 120 chars, UTF-8 safe)
    let multiline_cjk = "\n  \n  第一行核心灵感🚀支持两步快速录入与项目关联  \n第二行详细补充说明：记录后可再补标签与状态。\n";
    let created_cjk = core
        .create_idea(CreateIdeaRequest {
            body: Some(multiline_cjk.to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        created_cjk.title,
        "第一行核心灵感🚀支持两步快速录入与项目关联"
    );
    assert!(created_cjk.body.contains("第二行详细补充说明"));

    let single_long_cjk = format!("{}🚀{}", "灵".repeat(130), "感".repeat(20));
    let cjk_title = derive_idea_title(&single_long_cjk, 120);
    assert!(cjk_title.chars().count() <= 120);
    assert!(cjk_title.ends_with("..."));
    assert_eq!(cjk_title.chars().count(), 120);

    // 4. Whitespace / empty payloads rejected with Validation
    for bad in [
        CreateIdeaRequest::default(),
        CreateIdeaRequest {
            content: Some("   \n\t  ".to_string()),
            ..Default::default()
        },
        CreateIdeaRequest {
            title: Some("   ".to_string()),
            body: Some("   ".to_string()),
            ..Default::default()
        },
    ] {
        assert_eq!(
            core.create_idea(bad).unwrap_err().kind(),
            ErrorKind::Validation
        );
    }

    // Explicit title > 200 chars still rejected
    assert_eq!(
        core.create_idea(CreateIdeaRequest {
            title: Some("x".repeat(201)),
            ..Default::default()
        })
        .unwrap_err()
        .kind(),
        ErrorKind::Validation
    );

    // 5. Nonexistent project_id rolls back cleanly with NotFound
    let before_count = core.list_ideas(ListIdeasQuery::default()).unwrap().len();
    assert_eq!(
        core.create_idea(CreateIdeaRequest {
            content: Some("Should rollback".to_string()),
            project_id: Some("missing-proj-999".to_string()),
            ..Default::default()
        })
        .unwrap_err()
        .kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        core.list_ideas(ListIdeasQuery::default()).unwrap().len(),
        before_count
    );

    // 6. UpdateIdeaRequest supports content alias & optional tags/status enrichment
    let updated = core
        .update_idea(
            &created_cjk.id,
            UpdateIdeaRequest {
                content: Some("更新后的完整段落内容".to_string()),
                tags: Some(vec!["#Perf".to_string(), "ui".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.body, "更新后的完整段落内容");
    assert_eq!(updated.tags, vec!["perf", "ui"]);

    // 7. capture_idea (wp-mcp contract) remains backward compatible
    let cap = core
        .capture_idea(CaptureIdeaInput {
            title: "MCP Legacy Title".to_string(),
            body: Some("MCP body".to_string()),
            tags: Some(vec!["mcp".to_string()]),
            project_hint: None,
        })
        .unwrap();
    assert!(!cap.idea_id.is_empty());
    assert!(!cap.created_at.is_empty());
}

#[test]
fn tier5_session_edge_cases_agents_prose_missing_source_count_and_cindy_search() {
    use wp_core::dto::sessions::{IndexSessionsRequest, SessionSearchQuery};
    use wp_core::sessions::SessionSourceRoots;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join(".codex");
    let cindy_home = tmp.path().join("Cindy").join("codex-home");
    std::fs::create_dir_all(codex_home.join("sessions")).unwrap();
    std::fs::create_dir_all(cindy_home.join("sessions")).unwrap();

    // 1. User message starting with "# AGENTS.md instructions" WITHOUT <INSTRUCTIONS> block
    let agents_prose_file = codex_home
        .join("sessions")
        .join("rollout-agents-prose.jsonl");
    std::fs::write(
        &agents_prose_file,
        concat!(
            "{\"timestamp\":\"2026-11-26T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"agents-prose-1\"}}\n",
            "{\"timestamp\":\"2026-11-26T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Hello\"}]}}\n",
            "{\"timestamp\":\"2026-11-26T10:00:02Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hi\"}]}}\n",
            "{\"timestamp\":\"2026-11-26T10:00:03Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"# AGENTS.md instructions\\nNo closing tag here, just talking about AGENTS.md\"}]}}\n"
        ),
    )
    .unwrap();

    // 2. Multi-message rollout that will be deleted after indexing
    let missing_src_file = codex_home
        .join("sessions")
        .join("rollout-missing-src.jsonl");
    std::fs::write(
        &missing_src_file,
        concat!(
            "{\"timestamp\":\"2026-11-26T10:01:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"missing-src-1\"}}\n",
            "{\"timestamp\":\"2026-11-26T10:01:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Turn one missing src\"}]}}\n",
            "{\"timestamp\":\"2026-11-26T10:01:02Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Turn two\"}]}}\n",
            "{\"timestamp\":\"2026-11-26T10:01:03Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Turn three\"}]}}\n",
            "{\"timestamp\":\"2026-11-26T10:01:04Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Turn four\"}]}}\n"
        ),
    )
    .unwrap();

    // 3. Cindy session excluded from default search
    let cindy_file = cindy_home.join("sessions").join("rollout-cindy-t5.jsonl");
    std::fs::write(
        &cindy_file,
        concat!(
            "{\"timestamp\":\"2026-11-26T10:02:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"cindy-t5-1\"}}\n",
            "{\"timestamp\":\"2026-11-26T10:02:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"CINDY_T5_HIDDEN_TOKEN\"}]}}\n"
        ),
    )
    .unwrap();

    let core = WpCore::open(&data_dir).unwrap();
    let roots = SessionSourceRoots {
        codex_home: Some(codex_home),
        cindy_homes: vec![cindy_home],
        antigravity_root: None,
        claude_root: None,
        ..SessionSourceRoots::isolated_empty()
    };
    let idx = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(idx.indexed_files, 3);

    // N2 check: all 3 turns preserved in messages
    let recent = core.list_recent_sessions(None, Some(20)).unwrap();
    let prose_hit = recent
        .hits
        .iter()
        .find(|h| h.session_id == "agents-prose-1")
        .unwrap();
    let prose_detail = core.get_session_detail(&prose_hit.id).unwrap();
    assert_eq!(prose_detail.messages.len(), 3);
    assert!(prose_detail.messages[2]
        .content
        .contains("No closing tag here, just talking about AGENTS.md"));

    // Queued #2 check: deleted source preserves stored_message_count (4, not 1)
    let miss_hit = recent
        .hits
        .iter()
        .find(|h| h.session_id == "missing-src-1")
        .unwrap();
    std::fs::remove_file(&missing_src_file).unwrap();
    let miss_detail = core.get_session_detail(&miss_hit.id).unwrap();
    assert!(!miss_detail.source_available);
    assert_eq!(miss_detail.messages.len(), 1);
    assert_eq!(miss_detail.message_count, 4);

    // N5 check: default search excludes Cindy while explicit client=Cindy finds it
    let default_search = core
        .search_sessions(SessionSearchQuery {
            q: "CINDY_T5_HIDDEN_TOKEN".to_string(),
            client: None,
            limit: Some(10),
        })
        .unwrap();
    assert!(default_search.hits.is_empty());

    let explicit_cindy = core
        .search_sessions(SessionSearchQuery {
            q: "CINDY_T5_HIDDEN_TOKEN".to_string(),
            client: Some(ClientSource::Cindy),
            limit: Some(10),
        })
        .unwrap();
    assert_eq!(explicit_cindy.hits.len(), 1);
    assert_eq!(explicit_cindy.hits[0].session_id, "cindy-t5-1");
}

#[test]
fn work_flow_sessions_mtime_size_fast_path_and_modification_reindex() {
    use std::time::{Duration, SystemTime};
    use wp_core::dto::sessions::{IndexSessionsRequest, SessionSearchQuery};
    use wp_core::sessions::SessionSourceRoots;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join(".codex");
    std::fs::create_dir_all(codex_home.join("sessions")).unwrap();

    let session_file = codex_home.join("sessions").join("rollout-fastpath-1.jsonl");
    let initial_content = concat!(
        "{\"timestamp\":\"2026-11-26T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"fastpath-sess-1\"}}\n",
        "{\"timestamp\":\"2026-11-26T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"FASTPATH_INITIAL_TOKEN\"}]}}\n"
    );
    std::fs::write(&session_file, initial_content).unwrap();

    // Age mtime by 15s so the fast path considers the file settled (>= 2s old).
    let settled_time = SystemTime::now() - Duration::from_secs(15);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&session_file)
        .unwrap()
        .set_modified(settled_time)
        .unwrap();

    let core = WpCore::open(&data_dir).unwrap();
    let roots = SessionSourceRoots {
        codex_home: Some(codex_home.clone()),
        cindy_homes: Vec::new(),
        antigravity_root: None,
        claude_root: None,
        ..SessionSourceRoots::isolated_empty()
    };

    let first = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(first.indexed_files, 1);
    assert_eq!(first.skipped_unchanged, 0);

    // Second pass with identical mtime + size must skip via metadata fast path.
    let second = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(second.indexed_files, 0);
    assert_eq!(second.skipped_unchanged, 1);

    // Append a new message (changes size and mtime) -> must re-index cleanly.
    let updated_content = format!(
        "{}{}",
        initial_content,
        "{\"timestamp\":\"2026-11-26T10:05:00Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"FASTPATH_UPDATED_TOKEN\"}]}}\n"
    );
    std::fs::write(&session_file, updated_content).unwrap();

    let third = core
        .index_sessions_with_roots(&roots, IndexSessionsRequest::default())
        .unwrap();
    assert_eq!(third.indexed_files, 1);

    let search = core
        .search_sessions(SessionSearchQuery {
            q: "FASTPATH_UPDATED_TOKEN".to_string(),
            client: None,
            limit: Some(10),
        })
        .unwrap();
    assert_eq!(search.hits.len(), 1);
    assert_eq!(search.hits[0].session_id, "fastpath-sess-1");
}

#[test]
fn work_flow_mcp_default_command_and_tracked_activity_never_auto_imports() {
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::projects::ListProjectsQuery;
    use wp_core::dto::sync::{McpRegisterRequest, McpTargetClient};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let codex_home = tmp.path().join(".codex");
    let claude_home = tmp.path().join(".claude");
    std::fs::create_dir_all(codex_home.join("sessions")).unwrap();
    std::fs::create_dir_all(&claude_home).unwrap();

    let tracked_dir = tmp.path().join("tracked-alpha");
    let untracked_dir = tmp.path().join("untracked-beta");
    std::fs::create_dir_all(&tracked_dir).unwrap();
    std::fs::create_dir_all(&untracked_dir).unwrap();

    // Seed two Codex sessions pointing at tracked_dir and untracked_dir.
    let tracked_json = serde_json::to_string(&tracked_dir.to_string_lossy().to_string()).unwrap();
    let untracked_json =
        serde_json::to_string(&untracked_dir.to_string_lossy().to_string()).unwrap();

    std::fs::write(
        codex_home.join("sessions").join("rollout-tracked.jsonl"),
        format!(
            "{{\"timestamp\":\"2026-11-26T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"trk-1\",\"cwd\":{tracked_json}}}}}\n{{\"timestamp\":\"2026-11-26T10:00:01Z\",\"type\":\"response_item\",\"payload\":{{\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"work on tracked alpha\"}}]}}}}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        codex_home.join("sessions").join("rollout-untracked.jsonl"),
        format!(
            "{{\"timestamp\":\"2026-11-26T10:01:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"untrk-1\",\"cwd\":{untracked_json}}}}}\n{{\"timestamp\":\"2026-11-26T10:01:01Z\",\"type\":\"response_item\",\"payload\":{{\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"work on untracked beta\"}}]}}}}\n"
        ),
    )
    .unwrap();

    let cfg = AppConfig {
        client_roots: ClientRootsConfig {
            use_system_defaults: false,
            codex_home: Some(codex_home.to_string_lossy().into_owned()),
            claude_home: Some(claude_home.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        },
        ..Default::default()
    };
    let core = WpCore::open_with_config(&data_dir, cfg).unwrap();

    // Track ONLY tracked_dir.
    core.create_project(CreateProjectRequest {
        name: "Tracked Alpha".to_string(),
        slug: None,
        description: None,
        status: Some(ProjectStatus::InProgress),
        next_action: None,
        local_path: Some(tracked_dir.to_string_lossy().into_owned()),
        quick_commands: Vec::new(),
    })
    .unwrap();

    // Sync tracked activity: must report untracked_dir as unimported and NEVER auto-import it.
    let outcome = core.sync_tracked_projects_activity().unwrap();
    assert_eq!(outcome.unimported_projects_count, 1);
    assert_eq!(
        core.list_projects(ListProjectsQuery::default())
            .unwrap()
            .len(),
        1
    );

    // Register MCP with command_path=None -> writes non-empty command referencing wp-mcp.
    let reg = core
        .mcp_register(McpRegisterRequest {
            clients: vec![McpTargetClient::Codex],
            command_path: None,
        })
        .unwrap();
    assert_eq!(reg.modified_files.len(), 1);
    let codex_toml = std::fs::read_to_string(codex_home.join("config.toml")).unwrap();
    assert!(
        codex_toml.contains("wp-mcp"),
        "expected wp-mcp command in config.toml, got: {codex_toml}"
    );
}
