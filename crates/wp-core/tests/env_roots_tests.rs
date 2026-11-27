use std::collections::HashMap;
use std::sync::Mutex;

use tempfile::TempDir;
use wp_core::config::{AppConfig, ClientRootsConfig};
use wp_core::dto::common::{ClientSource, HubEvent};
use wp_core::dto::projects::CreateProjectRequest;
use wp_core::dto::relay::UpdateSettingsRequest;
use wp_core::dto::sessions::{IndexSessionsRequest, SessionSearchQuery};
use wp_core::dto::sync::{
    DiscoverSkillsRequest, McpRegisterRequest, McpTargetClient, SyncApplyRequest,
    SyncPreviewRequest, UpdateGlobalRulesRequest,
};
use wp_core::WpCore;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    saved: Vec<(&'static str, Option<String>)>,
}

impl EnvGuard {
    fn set(vars: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(vars.len());
        for &(key, val) in vars {
            saved.push((key, std::env::var(key).ok()));
            match val {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        Self { saved }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, old) in self.saved.drain(..).rev() {
            match old {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
    }
}

const ALL_WP_ENV_KEYS: &[&str] = &[
    "WP_ISOLATED_CLIENTS",
    "WP_TEST_ISOLATE_ENV",
    "WP_ANTIGRAVITY_DIR",
    "WP_CODEX_DIR",
    "WP_CINDY_DIR",
    "WP_CINDY_GLOBAL_DIR",
    "WP_CLAUDE_DIR",
    "WP_CLAUDE_JSON_PATH",
    "WP_AGENTS_HUB_DIR",
    "WP_HERMES_DIR",
    "WP_T3_DIR",
];

fn clear_all_wp_env() -> EnvGuard {
    let pairs: Vec<(&'static str, Option<&str>)> =
        ALL_WP_ENV_KEYS.iter().map(|&k| (k, None)).collect();
    EnvGuard::set(&pairs)
}

#[test]
fn hub_event_session_indexed_and_empty_search_query_serde() {
    let ev = HubEvent::SessionIndexed {
        indexed_files: 3,
        indexed_messages: 42,
    };
    let json = serde_json::to_string(&ev).unwrap();
    assert!(json.contains("\"type\":\"session_indexed\""), "got {json}");
    assert!(json.contains("\"indexed_files\":3"));
    assert!(json.contains("\"indexed_messages\":42"));
    let back: HubEvent = serde_json::from_str(&json).unwrap();
    assert_eq!(back, ev);

    let q: SessionSearchQuery = serde_json::from_str("{}").unwrap();
    assert_eq!(q.q, "");
    assert!(q.client.is_none());
    assert!(q.limit.is_none());
}

#[test]
fn env_overrides_none_when_unset_and_isolated_when_flag_or_dir_set() {
    let _lock = ENV_LOCK.lock().unwrap();
    let _clear = clear_all_wp_env();

    assert!(ClientRootsConfig::from_env_overrides().is_none());

    {
        let _g = EnvGuard::set(&[("WP_ISOLATED_CLIENTS", Some("true"))]);
        let roots = ClientRootsConfig::from_env_overrides().expect("expected isolated roots");
        assert!(!roots.use_system_defaults);
        assert!(roots.codex_home.is_none());
        assert!(roots.gemini_root.is_none());
    }

    {
        let _g = EnvGuard::set(&[("WP_TEST_ISOLATE_ENV", Some("1"))]);
        let roots =
            ClientRootsConfig::from_env_overrides().expect("expected isolated roots via test flag");
        assert!(!roots.use_system_defaults);
    }

    let tmp = TempDir::new().unwrap();
    let codex_dir = tmp.path().join("codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let codex_str = codex_dir.to_string_lossy().into_owned();

    {
        let _g = EnvGuard::set(&[("WP_CODEX_DIR", Some(&codex_str))]);
        let roots = ClientRootsConfig::from_env_overrides().expect("expected override roots");
        assert!(
            !roots.use_system_defaults,
            "setting any WP_*_DIR must disable system defaults"
        );
        assert_eq!(roots.codex_home.as_deref(), Some(codex_str.as_str()));
        assert!(roots.gemini_root.is_none());
        assert!(roots.cindy_home.is_none());

        let resolved = roots.resolve_with(&AppConfig::default());
        assert_eq!(resolved.codex_home.as_deref(), Some(codex_dir.as_path()));
        assert!(resolved.gemini_root.is_none());
        assert!(resolved.claude_home.is_none());
    }
}

#[test]
fn env_overrides_resolve_claude_json_and_skills_dirs_conventions() {
    let _lock = ENV_LOCK.lock().unwrap();
    let _clear = clear_all_wp_env();

    let tmp = TempDir::new().unwrap();
    let clients = tmp.path().join("clients");

    // 1. Claude dir with sibling .claude.json vs inside .claude.json
    let claude_a = clients.join("a").join(".claude");
    std::fs::create_dir_all(&claude_a).unwrap();
    let claude_a_str = claude_a.to_string_lossy().into_owned();
    {
        let _g = EnvGuard::set(&[("WP_CLAUDE_DIR", Some(&claude_a_str))]);
        let roots = ClientRootsConfig::from_env_overrides().unwrap();
        let expected_parent_json = clients.join("a").join(".claude.json");
        assert_eq!(
            roots.claude_json_path.as_deref(),
            Some(expected_parent_json.to_string_lossy().as_ref())
        );
    }

    let claude_b = clients.join("b");
    std::fs::create_dir_all(&claude_b).unwrap();
    let inside_json = claude_b.join(".claude.json");
    std::fs::write(&inside_json, "{}").unwrap();
    let claude_b_str = claude_b.to_string_lossy().into_owned();
    {
        let _g = EnvGuard::set(&[("WP_CLAUDE_DIR", Some(&claude_b_str))]);
        let roots = ClientRootsConfig::from_env_overrides().unwrap();
        assert_eq!(
            roots.claude_json_path.as_deref(),
            Some(inside_json.to_string_lossy().as_ref())
        );
    }

    // 2. Agents hub & Hermes: <dir>/skills vs already .../skills
    let agents_parent = clients.join(".agents");
    let agents_skills = agents_parent.join("skills");
    std::fs::create_dir_all(agents_skills.join("s1")).unwrap();
    let hermes_skills = clients.join(".hermes").join("skills");
    std::fs::create_dir_all(&hermes_skills).unwrap();

    let ap_str = agents_parent.to_string_lossy().into_owned();
    let hs_str = hermes_skills.to_string_lossy().into_owned();
    {
        let _g = EnvGuard::set(&[
            ("WP_AGENTS_HUB_DIR", Some(&ap_str)),
            ("WP_HERMES_DIR", Some(&hs_str)),
        ]);
        let roots = ClientRootsConfig::from_env_overrides().unwrap();
        assert_eq!(
            roots.agents_skills_dir.as_deref(),
            Some(agents_skills.to_string_lossy().as_ref())
        );
        assert_eq!(
            roots.hermes_skills_dir.as_deref(),
            Some(hermes_skills.to_string_lossy().as_ref())
        );
    }
}

#[test]
fn open_from_env_preserves_config_toml_and_isolates_all_core_operations() {
    let _lock = ENV_LOCK.lock().unwrap();
    let _clear = clear_all_wp_env();

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");

    let agents_skills = clients.join(".agents").join("skills");
    let alpha_skill = agents_skills.join("alpha-skill");
    std::fs::create_dir_all(&alpha_skill).unwrap();
    std::fs::write(
        alpha_skill.join("SKILL.md"),
        "---\nname: alpha-skill\ndescription: Isolated env test\n---\nBody\n",
    )
    .unwrap();

    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    let cindy_home = clients.join("Cindy").join("codex-home");
    let claude_home = clients.join(".claude");
    std::fs::create_dir_all(gemini_root.join("config")).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::create_dir_all(cindy_home.join("sessions")).unwrap();
    std::fs::create_dir_all(&claude_home).unwrap();
    std::fs::write(
        cindy_home.join("sessions").join("cindy-test.jsonl"),
        "{\"timestamp\":\"2026-11-25T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"cindy-env-1\"}}\n{\"timestamp\":\"2026-11-25T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"envisolationtoken check\"}]}}\n",
    )
    .unwrap();

    // Pre-create core without env overrides so config.toml is written with defaults
    {
        let _initial = WpCore::open(&data_dir).unwrap();
    }
    let config_toml_before = std::fs::read_to_string(data_dir.join("config.toml")).unwrap();

    let ag_str = gemini_root.to_string_lossy().into_owned();
    let codex_str = codex_home.to_string_lossy().into_owned();
    let cindy_str = cindy_home.to_string_lossy().into_owned();
    let claude_str = claude_home.to_string_lossy().into_owned();
    let agents_str = clients.join(".agents").to_string_lossy().into_owned();

    let _g = EnvGuard::set(&[
        ("WP_ISOLATED_CLIENTS", Some("1")),
        ("WP_ANTIGRAVITY_DIR", Some(&ag_str)),
        ("WP_CODEX_DIR", Some(&codex_str)),
        ("WP_CINDY_DIR", Some(&cindy_str)),
        ("WP_CLAUDE_DIR", Some(&claude_str)),
        ("WP_AGENTS_HUB_DIR", Some(&agents_str)),
    ]);

    let core = WpCore::open_from_env(&data_dir).unwrap();
    let config_toml_after = std::fs::read_to_string(data_dir.join("config.toml")).unwrap();
    assert_eq!(
        config_toml_before, config_toml_after,
        "open_from_env must not overwrite config.toml with ephemeral runtime roots"
    );

    // 1. discover_skills uses runtime_client_roots
    let discovered = core
        .discover_skills(DiscoverSkillsRequest::default())
        .unwrap();
    let names: Vec<&str> = discovered.skills.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["alpha-skill"]);

    // 2. sync_preview + sync_apply write only to isolated client dirs
    let proj_dir = tmp.path().join("repo");
    std::fs::create_dir_all(&proj_dir).unwrap();
    core.create_project(CreateProjectRequest {
        name: "Env Proj".to_string(),
        slug: Some("env-proj".to_string()),
        description: None,
        status: None,
        next_action: None,
        local_path: Some(proj_dir.to_string_lossy().into_owned()),
        quick_commands: vec![],
    })
    .unwrap();

    let prev = core.sync_preview(SyncPreviewRequest::default()).unwrap();
    assert!(!prev.targets.is_empty());
    let applied = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert!(!applied.applied_targets.is_empty());
    assert!(codex_home.join("AGENTS.md").is_file());
    assert!(gemini_root.join("GEMINI.md").is_file());

    // 3. mcp_register writes to isolated claude.json in parent of .claude
    let reg = core
        .mcp_register(McpRegisterRequest {
            clients: vec![McpTargetClient::Claude, McpTargetClient::Codex],
            command_path: None,
        })
        .unwrap();
    let modified_map: HashMap<String, bool> =
        reg.modified_files.into_iter().map(|p| (p, true)).collect();
    assert_eq!(modified_map.len(), 2);
    assert!(clients.join(".claude.json").is_file());
    assert!(codex_home.join("config.toml").is_file());

    // 4. index_sessions reads only isolated cindy_home
    let idx = core
        .index_sessions(IndexSessionsRequest {
            clients: Some(vec![ClientSource::Cindy]),
        })
        .unwrap();
    assert_eq!(idx.indexed_files, 1);
    let hits = core
        .search_sessions(SessionSearchQuery {
            q: "envisolationtoken".to_string(),
            client: Some(ClientSource::Cindy),
            limit: None,
        })
        .unwrap();
    assert_eq!(hits.total, 1);
}

#[test]
fn t3_export_dir_settings_override_wp_t3_dir_and_fallback_when_empty() {
    let _lock = ENV_LOCK.lock().unwrap();
    let _clear = clear_all_wp_env();

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let env_t3_dir = tmp.path().join("t3_env");
    let custom_t3_dir = tmp.path().join("t3_custom");
    std::fs::create_dir_all(&env_t3_dir).unwrap();
    std::fs::create_dir_all(&custom_t3_dir).unwrap();

    let env_t3_str = env_t3_dir.to_string_lossy().into_owned();
    let custom_t3_str = custom_t3_dir.to_string_lossy().into_owned();
    let _g = EnvGuard::set(&[
        ("WP_ISOLATED_CLIENTS", Some("1")),
        ("WP_T3_DIR", Some(&env_t3_str)),
    ]);

    let roots = ClientRootsConfig::from_env_overrides().expect("expected override roots");
    assert_eq!(
        roots
            .resolve_with(&AppConfig::default())
            .t3_export_dir
            .as_deref(),
        Some(env_t3_dir.as_path())
    );
    let whitespace_cfg = AppConfig {
        t3_export_dir: Some("   ".to_string()),
        ..Default::default()
    };
    assert_eq!(
        roots.resolve_with(&whitespace_cfg).t3_export_dir.as_deref(),
        Some(env_t3_dir.as_path())
    );

    let core = WpCore::open_from_env(&data_dir).unwrap();
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "- Precedence check rule.\n".to_string(),
    })
    .unwrap();

    // Update settings to configure custom t3_export_dir -> must override WP_T3_DIR
    core.update_settings(UpdateSettingsRequest {
        stale_days: None,
        relay_url: None,
        relay_token: None,
        t3_export_dir: Some(format!("  {custom_t3_str}  ")),
    })
    .unwrap();

    let applied_custom = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert!(!applied_custom.applied_targets.is_empty());
    assert!(
        custom_t3_dir.join("work-platform-rules.md").is_file(),
        "expected sync_apply to export rules to updated settings t3_export_dir"
    );
    assert!(
        !env_t3_dir.join("work-platform-rules.md").exists(),
        "WP_T3_DIR must not shadow non-empty settings t3_export_dir"
    );

    // Clear settings t3_export_dir -> must fall back to WP_T3_DIR
    core.update_settings(UpdateSettingsRequest {
        stale_days: None,
        relay_url: None,
        relay_token: None,
        t3_export_dir: Some("   ".to_string()),
    })
    .unwrap();

    let applied_fallback = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert!(!applied_fallback.applied_targets.is_empty());
    assert!(
        env_t3_dir.join("work-platform-rules.md").is_file(),
        "expected sync_apply to fall back to WP_T3_DIR when settings t3_export_dir is empty"
    );
}

#[test]
fn t3_export_dir_rejects_regular_file_and_sync_apply_validates_atomically() {
    use wp_core::ErrorKind;

    let _lock = ENV_LOCK.lock().unwrap();
    let _clear = clear_all_wp_env();

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let clients = tmp.path().join("clients");
    let gemini_root = clients.join(".gemini");
    let codex_home = clients.join(".codex");
    std::fs::create_dir_all(&gemini_root).unwrap();
    std::fs::create_dir_all(&codex_home).unwrap();

    let regular_file = tmp.path().join("not_a_dir.txt");
    std::fs::write(&regular_file, "i am a file").unwrap();
    let regular_file_str = regular_file.to_string_lossy().into_owned();

    let ag_str = gemini_root.to_string_lossy().into_owned();
    let codex_str = codex_home.to_string_lossy().into_owned();
    let _g = EnvGuard::set(&[
        ("WP_ISOLATED_CLIENTS", Some("1")),
        ("WP_ANTIGRAVITY_DIR", Some(&ag_str)),
        ("WP_CODEX_DIR", Some(&codex_str)),
        ("WP_T3_DIR", Some(&regular_file_str)),
    ]);

    let core = WpCore::open_from_env(&data_dir).unwrap();
    core.update_global_rules(UpdateGlobalRulesRequest {
        content: "- Validate t3_export_dir.\n".to_string(),
    })
    .unwrap();
    let cfg_before = std::fs::read_to_string(data_dir.join("config.toml")).unwrap();

    // 1. update_settings rejects existing regular file (and nested child under file / null byte)
    let file_err = core
        .update_settings(UpdateSettingsRequest {
            stale_days: None,
            relay_url: None,
            relay_token: None,
            t3_export_dir: Some(regular_file_str.clone()),
        })
        .unwrap_err();
    assert_eq!(file_err.kind(), ErrorKind::Validation);

    let nested_err = core
        .update_settings(UpdateSettingsRequest {
            stale_days: None,
            relay_url: None,
            relay_token: None,
            t3_export_dir: Some(regular_file.join("subdir").to_string_lossy().into_owned()),
        })
        .unwrap_err();
    assert_eq!(nested_err.kind(), ErrorKind::Validation);

    let nul_err = core
        .update_settings(UpdateSettingsRequest {
            stale_days: None,
            relay_url: None,
            relay_token: None,
            t3_export_dir: Some("bad\0path".to_string()),
        })
        .unwrap_err();
    assert_eq!(nul_err.kind(), ErrorKind::Validation);

    assert_eq!(
        std::fs::read_to_string(data_dir.join("config.toml")).unwrap(),
        cfg_before,
        "failed validation must not mutate config.toml"
    );

    // 2. sync_apply with WP_T3_DIR pointing to regular file fails atomically with Validation
    //    before writing earlier targets (antigravity_global, codex_global)
    let sync_err = core.sync_apply(SyncApplyRequest::default()).unwrap_err();
    assert_eq!(sync_err.kind(), ErrorKind::Validation);
    assert!(
        !gemini_root.join("GEMINI.md").exists(),
        "antigravity target must not be written when sync_apply pre-validation fails"
    );
    assert!(
        !codex_home.join("AGENTS.md").exists(),
        "codex target must not be written when sync_apply pre-validation fails"
    );

    // 3. Nonexistent directory under a valid parent remains allowed and sync_apply creates it
    let future_t3_dir = clients.join("t3_lazy_dir");
    assert!(!future_t3_dir.exists());
    core.update_settings(UpdateSettingsRequest {
        stale_days: None,
        relay_url: None,
        relay_token: None,
        t3_export_dir: Some(future_t3_dir.to_string_lossy().into_owned()),
    })
    .unwrap();
    let applied = core.sync_apply(SyncApplyRequest::default()).unwrap();
    assert!(!applied.applied_targets.is_empty());
    assert!(future_t3_dir.join("work-platform-rules.md").is_file());
}
