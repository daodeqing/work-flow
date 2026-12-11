use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::config::{path_or_ancestor_is_non_dir, ResolvedClientRoots};
use crate::dto::workflows::{
    CodexRegisteredAgentRoleDto, CodexSubagentSettingsDto, UpdateCodexSubagentSettingsRequest,
    WorkflowConfig, WorkflowSubagentConfig,
};
use crate::error::{WpError, WpResult};
use crate::sync::backup::{create_backup_batch, rollback_partial_batch, BackupTargetSpec};
use crate::sync::mcp::render_toml_mcp_config;
use crate::workspace::{
    acquire_sync_file_lock, atomic_write_bytes, is_reparse_or_symlink, strip_verbatim_prefix,
};

pub const DEFAULT_CODEX_MAX_THREADS: usize = 6;
pub const MIN_CODEX_MAX_THREADS: usize = 1;
pub const MAX_CODEX_MAX_THREADS: usize = 64;

const MANAGED_WORKFLOW_AGENT_MARKER: &str = "Work Flow 子代理：";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexAgentRoleRegistration {
    pub name: String,
    pub description: String,
    pub config_file: String,
}

fn extract_ascii_role_body(raw: &str) -> String {
    let mut stem = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            stem.push(ch.to_ascii_lowercase());
            prev_dash = false;
            if stem.len() >= 24 {
                break;
            }
        } else if !stem.is_empty() && !prev_dash {
            stem.push('-');
            prev_dash = true;
        }
    }
    let trimmed = stem.trim_matches('-');
    let body = trimmed
        .strip_prefix("wf-")
        .filter(|rest| !rest.is_empty())
        .unwrap_or(trimmed);
    if body == "wf" {
        String::new()
    } else {
        body.to_string()
    }
}

/// Generates a deterministic, pure-ASCII Codex role prefix (`wf-<ascii>`) for a workflow.
/// Guarantees `[agents.<role>]` in `~/.codex/config.toml` and `agents/<role>.toml` are always
/// valid bare ASCII identifiers regardless of whether the workflow name is Chinese/Unicode.
pub fn codex_workflow_role_prefix(wf: &WorkflowConfig) -> String {
    let from_slug = extract_ascii_role_body(&wf.command_slug);
    let body = if from_slug.len() >= 2 {
        from_slug
    } else {
        extract_ascii_role_body(&wf.name)
    };

    if body.len() >= 2 {
        format!("wf-{body}")
    } else if wf.id == crate::workflows::BUILTIN_WORKFLOW_ID {
        "wf-default".to_string()
    } else {
        let short_id: String = wf
            .id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if short_id.is_empty() {
            "wf-custom".to_string()
        } else {
            format!("wf-{short_id}")
        }
    }
}

/// Pure-ASCII Codex subagent role key registered under `[agents.<role>]` and `agents/<role>.toml`.
pub fn codex_subagent_role_name(wf: &WorkflowConfig, sub: &WorkflowSubagentConfig) -> String {
    let prefix = codex_workflow_role_prefix(wf);
    let step = sub.sort_order.max(1);
    format!("{prefix}-step-{step}")
}

fn resolve_codex_home(roots: &ResolvedClientRoots) -> WpResult<PathBuf> {
    roots
        .codex_home
        .clone()
        .ok_or_else(|| WpError::Config("codex_home is not configured for Codex".to_string()))
}

fn validate_codex_config_writable(config_path: &Path) -> WpResult<()> {
    if let Some(parent) = config_path.parent() {
        if path_or_ancestor_is_non_dir(parent) {
            return Err(WpError::Validation(format!(
                "Codex config parent '{}' points to an existing non-directory path",
                parent.display()
            )));
        }
    }
    if let Ok(smeta) = std::fs::symlink_metadata(config_path) {
        let target_meta = std::fs::metadata(config_path);
        if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
            return Err(WpError::Validation(format!(
                "Codex config '{}' exists and is a directory",
                config_path.display()
            )));
        }
        if target_meta.is_err() {
            return Err(WpError::Validation(format!(
                "Codex config '{}' is a dangling symlink or reparse point",
                config_path.display()
            )));
        }
        if is_reparse_or_symlink(&smeta) {
            return Err(WpError::PathSafety(format!(
                "Codex config '{}' cannot be a symlink or reparse point",
                config_path.display()
            )));
        }
    }
    Ok(())
}

fn read_role_toml_summary(
    codex_home: &Path,
    config_file: &str,
) -> (bool, String, String, String, bool) {
    let trimmed = config_file.trim();
    if trimmed.is_empty() {
        return (false, String::new(), String::new(), String::new(), false);
    }
    let path = {
        let p = PathBuf::from(trimmed);
        if p.is_absolute() {
            p
        } else {
            codex_home.join(p)
        }
    };
    if !path.is_file() {
        return (false, String::new(), String::new(), String::new(), false);
    }
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return (true, String::new(), String::new(), String::new(), false);
    };
    let managed = raw.contains(MANAGED_WORKFLOW_AGENT_MARKER);
    let Ok(val) = toml::from_str::<toml::Value>(&raw) else {
        return (true, String::new(), String::new(), String::new(), managed);
    };
    let model = val
        .get("model")
        .and_then(toml::Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let effort = val
        .get("model_reasoning_effort")
        .and_then(toml::Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let sandbox = val
        .get("sandbox_mode")
        .and_then(toml::Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    (true, model, effort, sandbox, managed)
}

pub fn read_codex_subagent_settings(
    roots: &ResolvedClientRoots,
) -> WpResult<CodexSubagentSettingsDto> {
    let codex_home = resolve_codex_home(roots)?;
    read_codex_subagent_settings_from_dir(&codex_home)
}

pub fn read_codex_subagent_settings_from_dir(
    codex_home: &Path,
) -> WpResult<CodexSubagentSettingsDto> {
    let config_path = codex_home.join("config.toml");
    let config_exists = config_path.is_file();
    let mut enabled = true;
    let mut max_threads = DEFAULT_CODEX_MAX_THREADS;
    let mut default_model = String::new();
    let mut default_effort = String::new();
    let mut interrupt_message = true;
    let mut registered_roles = Vec::new();

    if config_exists {
        let raw = std::fs::read_to_string(&config_path)?;
        let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let parsed: toml::Value = toml::from_str(stripped).map_err(|err| {
            WpError::Config(format!(
                "Codex config.toml '{}' is not valid TOML: {err}",
                config_path.display()
            ))
        })?;

        if let Some(agents) = parsed.get("agents").and_then(toml::Value::as_table) {
            if let Some(v) = agents.get("enabled").and_then(toml::Value::as_bool) {
                enabled = v;
            }
            if let Some(v) = agents
                .get("max_concurrent_threads_per_session")
                .or_else(|| agents.get("max_threads"))
                .and_then(toml::Value::as_integer)
            {
                if v >= 1 {
                    max_threads = (v as usize).clamp(MIN_CODEX_MAX_THREADS, MAX_CODEX_MAX_THREADS);
                }
            }
            if let Some(v) = agents
                .get("default_subagent_model")
                .and_then(toml::Value::as_str)
            {
                default_model = v.trim().to_string();
            }
            if let Some(v) = agents
                .get("default_subagent_reasoning_effort")
                .and_then(toml::Value::as_str)
            {
                default_effort = v.trim().to_string();
            }
            if let Some(v) = agents
                .get("interrupt_message")
                .and_then(toml::Value::as_bool)
            {
                interrupt_message = v;
            }

            for (key, val) in agents {
                let Some(role_tbl) = val.as_table() else {
                    continue;
                };
                let description = role_tbl
                    .get("description")
                    .and_then(toml::Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let config_file = role_tbl
                    .get("config_file")
                    .and_then(toml::Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let (file_exists, model, reasoning_effort, sandbox_mode, managed_by_file) =
                    read_role_toml_summary(codex_home, &config_file);
                let managed_by_workflow = managed_by_file
                    || (key.starts_with("wf-") && config_file.starts_with("agents/wf-"));
                registered_roles.push(CodexRegisteredAgentRoleDto {
                    name: key.clone(),
                    description,
                    config_file,
                    model,
                    reasoning_effort,
                    sandbox_mode,
                    managed_by_workflow,
                    file_exists,
                });
            }
        }
    }

    registered_roles.sort_by(|a, b| {
        b.managed_by_workflow
            .cmp(&a.managed_by_workflow)
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(CodexSubagentSettingsDto {
        config_path: strip_verbatim_prefix(&config_path),
        config_exists,
        enabled,
        max_concurrent_threads_per_session: max_threads,
        default_subagent_model: default_model,
        default_subagent_reasoning_effort: default_effort,
        interrupt_message,
        registered_roles,
    })
}

fn validate_optional_identifier(raw: &str, field: &str, max_len: usize) -> WpResult<String> {
    let trimmed = raw.trim().to_string();
    if trimmed.chars().count() > max_len {
        return Err(WpError::Validation(format!(
            "{field} cannot exceed {max_len} chars"
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(WpError::Validation(format!(
            "{field} cannot contain control characters"
        )));
    }
    Ok(trimmed)
}

pub fn render_codex_subagent_settings_toml(
    existing_bytes: Option<&[u8]>,
    req: &UpdateCodexSubagentSettingsRequest,
) -> WpResult<String> {
    let raw = match existing_bytes {
        None => String::new(),
        Some(bytes) => String::from_utf8(bytes.to_vec()).map_err(|err| {
            WpError::Config(format!("Codex config.toml is not valid UTF-8: {err}"))
        })?,
    };
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut doc = stripped.parse::<toml_edit::DocumentMut>()?;

    if !doc.contains_key("agents") {
        doc.insert("agents", toml_edit::Item::Table(toml_edit::Table::new()));
    }
    let agents = doc
        .get_mut("agents")
        .and_then(|item| item.as_table_mut())
        .ok_or_else(|| WpError::Config("config.toml 'agents' must be a TOML table".to_string()))?;

    if let Some(enabled) = req.enabled {
        agents["enabled"] = toml_edit::value(enabled);
    }
    if let Some(threads) = req.max_concurrent_threads_per_session {
        if !(MIN_CODEX_MAX_THREADS..=MAX_CODEX_MAX_THREADS).contains(&threads) {
            return Err(WpError::Validation(format!(
                "max_concurrent_threads_per_session must be {MIN_CODEX_MAX_THREADS}..={MAX_CODEX_MAX_THREADS}"
            )));
        }
        // Remove legacy alias `max_threads` so Codex never sees duplicate keys.
        agents.remove("max_threads");
        agents["max_concurrent_threads_per_session"] = toml_edit::value(threads as i64);
    }
    if let Some(ref model_raw) = req.default_subagent_model {
        let model = validate_optional_identifier(model_raw, "default_subagent_model", 200)?;
        if model.is_empty() {
            agents.remove("default_subagent_model");
        } else {
            agents["default_subagent_model"] = toml_edit::value(model);
        }
    }
    if let Some(ref effort_raw) = req.default_subagent_reasoning_effort {
        let effort =
            validate_optional_identifier(effort_raw, "default_subagent_reasoning_effort", 64)?;
        if effort.is_empty() {
            agents.remove("default_subagent_reasoning_effort");
        } else {
            agents["default_subagent_reasoning_effort"] = toml_edit::value(effort);
        }
    }
    if let Some(interrupt_message) = req.interrupt_message {
        agents["interrupt_message"] = toml_edit::value(interrupt_message);
    }

    let mut rendered = doc.to_string();
    if eol == "\r\n" {
        rendered = rendered.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if !rendered.ends_with(eol) {
        rendered.push_str(eol);
    }
    Ok(rendered)
}

pub fn update_codex_subagent_settings(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: UpdateCodexSubagentSettingsRequest,
) -> WpResult<CodexSubagentSettingsDto> {
    let codex_home = resolve_codex_home(roots)?;
    let config_path = codex_home.join("config.toml");
    let _sync_lock = acquire_sync_file_lock(data_root)?;
    validate_codex_config_writable(&config_path)?;

    let existing_bytes = if config_path.exists() {
        Some(std::fs::read(&config_path)?)
    } else {
        None
    };
    let rendered = render_codex_subagent_settings_toml(existing_bytes.as_deref(), &req)?;
    let desired_bytes = rendered.into_bytes();

    if existing_bytes.as_deref() != Some(desired_bytes.as_slice()) {
        let backup_specs = vec![BackupTargetSpec {
            client: "codex".to_string(),
            target_path: config_path.clone(),
        }];
        let backup_id =
            create_backup_batch(conn, data_root, "codex_subagent_settings", &backup_specs)?;
        if let Err(err) = atomic_write_bytes(&config_path, &desired_bytes) {
            let _ = rollback_partial_batch(conn, &backup_id, 0);
            return Err(err);
        }
    }

    read_codex_subagent_settings_from_dir(&codex_home)
}

/// Atomically combines optional MCP registration and workflow `[agents.<role>]` registration
/// into a single lossless `toml_edit` render of `~/.codex/config.toml`.
pub fn render_codex_config_with_agents(
    existing_bytes: Option<&[u8]>,
    register_mcp: bool,
    mcp_command: &str,
    mcp_args: &[String],
    wf_role_prefix: &str,
    roles: &[CodexAgentRoleRegistration],
) -> WpResult<String> {
    let base_text = if register_mcp {
        render_toml_mcp_config(existing_bytes, mcp_command, mcp_args)?
    } else {
        match existing_bytes {
            None => String::new(),
            Some(bytes) => String::from_utf8(bytes.to_vec()).map_err(|err| {
                WpError::Config(format!("Codex config.toml is not valid UTF-8: {err}"))
            })?,
        }
    };

    let eol = if base_text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let stripped = base_text.strip_prefix('\u{feff}').unwrap_or(&base_text);
    let mut doc = stripped.parse::<toml_edit::DocumentMut>()?;

    let expected_names: HashSet<&str> = roles.iter().map(|r| r.name.as_str()).collect();
    let step_prefix = format!("{wf_role_prefix}-step-");

    // Only create `[agents]` if we have roles to register or `[agents]` already exists.
    if !roles.is_empty() || doc.contains_key("agents") {
        if !doc.contains_key("agents") {
            doc.insert("agents", toml_edit::Item::Table(toml_edit::Table::new()));
        }
        let agents = doc
            .get_mut("agents")
            .and_then(|item| item.as_table_mut())
            .ok_or_else(|| {
                WpError::Config("config.toml 'agents' must be a TOML table".to_string())
            })?;

        // Ensure subagents are enabled by default unless the user explicitly set `enabled = false`.
        if !roles.is_empty() && !agents.contains_key("enabled") {
            agents["enabled"] = toml_edit::value(true);
        }

        // Remove stale Work Flow-managed roles belonging to this exact workflow prefix.
        let stale_keys: Vec<String> = agents
            .iter()
            .filter_map(|(key, item)| {
                let tbl = item.as_table()?;
                if !key.starts_with(&step_prefix) || expected_names.contains(key) {
                    return None;
                }
                let cfg = tbl
                    .get("config_file")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if cfg.starts_with("agents/wf-") {
                    Some(key.to_string())
                } else {
                    None
                }
            })
            .collect();
        for key in stale_keys {
            agents.remove(&key);
        }

        for role in roles {
            if !agents.contains_key(&role.name) {
                agents.insert(&role.name, toml_edit::Item::Table(toml_edit::Table::new()));
            }
            let role_tbl = agents
                .get_mut(&role.name)
                .and_then(|item| item.as_table_mut())
                .ok_or_else(|| {
                    WpError::Config(format!(
                        "config.toml 'agents.{}' must be a TOML table",
                        role.name
                    ))
                })?;
            role_tbl["description"] = toml_edit::value(role.description.as_str());
            role_tbl["config_file"] = toml_edit::value(role.config_file.as_str());
        }
    }

    let mut rendered = doc.to_string();
    if eol == "\r\n" {
        rendered = rendered.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if !rendered.ends_with(eol) && !rendered.is_empty() {
        rendered.push_str(eol);
    }
    Ok(rendered)
}

/// Removes all Work Flow-managed `[agents.wf-*]` tables (whose `config_file` starts with
/// `agents/wf-`) from `~/.codex/config.toml` while preserving user-defined roles & global settings.
/// Returns `Ok(Some(updated_toml))` if any table was removed, or `Ok(None)` if unchanged.
pub fn remove_managed_codex_agent_roles(existing_bytes: &[u8]) -> WpResult<Option<String>> {
    let raw = String::from_utf8(existing_bytes.to_vec())
        .map_err(|err| WpError::Config(format!("Codex config.toml is not valid UTF-8: {err}")))?;
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut doc = stripped.parse::<toml_edit::DocumentMut>()?;

    let Some(agents) = doc.get_mut("agents").and_then(|item| item.as_table_mut()) else {
        return Ok(None);
    };

    let to_remove: Vec<String> = agents
        .iter()
        .filter_map(|(key, item)| {
            let tbl = item.as_table()?;
            let cfg = tbl
                .get("config_file")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if key.starts_with("wf-") && cfg.starts_with("agents/wf-") {
                Some(key.to_string())
            } else {
                None
            }
        })
        .collect();

    if to_remove.is_empty() {
        return Ok(None);
    }

    for key in to_remove {
        agents.remove(&key);
    }

    let mut rendered = doc.to_string();
    if eol == "\r\n" {
        rendered = rendered.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if !rendered.ends_with(eol) && !rendered.is_empty() {
        rendered.push_str(eol);
    }
    Ok(Some(rendered))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::workflows::WorkflowPlannerConfig;
    use tempfile::TempDir;

    fn sample_workflow(id: &str, name: &str, slug: &str) -> WorkflowConfig {
        WorkflowConfig {
            id: id.to_string(),
            name: name.to_string(),
            command_slug: slug.to_string(),
            description: String::new(),
            is_builtin: id == crate::workflows::BUILTIN_WORKFLOW_ID,
            planner: WorkflowPlannerConfig {
                client_id: "codex".to_string(),
                ..Default::default()
            },
            subagents: vec![WorkflowSubagentConfig {
                id: "sub-1".to_string(),
                sort_order: 1,
                name: "只读审核员".to_string(),
                responsibility: "检查安全与测试".to_string(),
                is_readonly: true,
                client_id: "codex".to_string(),
                model_id: "gpt-5.4".to_string(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
            }],
            execution_rules: String::new(),
            bound_project_ids: Vec::new(),
            synced_clients: Vec::new(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn ascii_role_names_handle_chinese_and_english_workflows() {
        let zh_wf = sample_workflow("abc12345-6789", "全栈开发工作流", "wf-全栈开发工作流");
        assert_eq!(codex_workflow_role_prefix(&zh_wf), "wf-abc12345");
        assert_eq!(
            codex_subagent_role_name(&zh_wf, &zh_wf.subagents[0]),
            "wf-abc12345-step-1"
        );

        let en_wf = sample_workflow("id-2", "Rust Backend Flow", "wf-rust-backend-flow");
        assert_eq!(codex_workflow_role_prefix(&en_wf), "wf-rust-backend-flow");
        assert_eq!(
            codex_subagent_role_name(&en_wf, &en_wf.subagents[0]),
            "wf-rust-backend-flow-step-1"
        );

        let builtin = sample_workflow(
            crate::workflows::BUILTIN_WORKFLOW_ID,
            "主控统筹（参考模板）",
            "wf-默认模板",
        );
        assert_eq!(codex_workflow_role_prefix(&builtin), "wf-default");
    }

    #[test]
    fn render_codex_config_preserves_user_comments_and_custom_roles() {
        let initial = r#"# User top comment
model = "gpt-5.4"

[agents]
max_threads = 8

[agents.my_custom_scout]
description = "My custom scout"
config_file = "agents/my_custom_scout.toml"

[agents.wf-demo-step-9]
description = "Old step"
config_file = "agents/wf-demo-step-9.toml"
"#;
        let roles = vec![CodexAgentRoleRegistration {
            name: "wf-demo-step-1".to_string(),
            description: "Implementer".to_string(),
            config_file: "agents/wf-demo-step-1.toml".to_string(),
        }];
        let rendered = render_codex_config_with_agents(
            Some(initial.as_bytes()),
            true,
            "/usr/local/bin/wp-mcp",
            &["--data-dir".to_string(), "/tmp/wf".to_string()],
            "wf-demo",
            &roles,
        )
        .unwrap();

        assert!(rendered.contains("# User top comment"));
        assert!(rendered.contains("[agents.my_custom_scout]"));
        assert!(rendered.contains("[agents.wf-demo-step-1]"));
        assert!(!rendered.contains("wf-demo-step-9"));
        assert!(rendered.contains("[mcp_servers.work-platform]"));

        // Removing managed roles keeps user custom role intact
        let cleaned = remove_managed_codex_agent_roles(rendered.as_bytes())
            .unwrap()
            .unwrap();
        assert!(cleaned.contains("[agents.my_custom_scout]"));
        assert!(!cleaned.contains("wf-demo-step-1"));
    }

    #[test]
    fn update_and_read_codex_subagent_settings_round_trip() {
        let tmp = TempDir::new().unwrap();
        let codex_home = tmp.path();
        std::fs::write(
            codex_home.join("config.toml"),
            "[agents]\nmax_threads = 4\ndefault_subagent_model = \"gpt-5.4\"\n",
        )
        .unwrap();

        let initial = read_codex_subagent_settings_from_dir(codex_home).unwrap();
        assert_eq!(initial.max_concurrent_threads_per_session, 4);
        assert_eq!(initial.default_subagent_model, "gpt-5.4");
        assert!(initial.enabled);
        assert!(initial.interrupt_message);

        let updated_toml = render_codex_subagent_settings_toml(
            Some(&std::fs::read(codex_home.join("config.toml")).unwrap()),
            &UpdateCodexSubagentSettingsRequest {
                enabled: Some(true),
                max_concurrent_threads_per_session: Some(10),
                default_subagent_model: Some(String::new()),
                default_subagent_reasoning_effort: Some("high".to_string()),
                interrupt_message: Some(false),
            },
        )
        .unwrap();
        assert!(!updated_toml.contains("max_threads"));
        assert!(updated_toml.contains("max_concurrent_threads_per_session = 10"));
        assert!(!updated_toml.contains("default_subagent_model"));
        assert!(updated_toml.contains("default_subagent_reasoning_effort = \"high\""));
        assert!(updated_toml.contains("interrupt_message = false"));

        std::fs::write(codex_home.join("config.toml"), &updated_toml).unwrap();
        let reread = read_codex_subagent_settings_from_dir(codex_home).unwrap();
        assert_eq!(reread.max_concurrent_threads_per_session, 10);
        assert_eq!(reread.default_subagent_model, "");
        assert_eq!(reread.default_subagent_reasoning_effort, "high");
        assert!(!reread.interrupt_message);
    }
}
