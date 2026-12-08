use std::collections::HashSet;
use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::{Map, Value};

use crate::config::{path_or_ancestor_is_non_dir, ResolvedClientRoots};
use crate::dto::common::ClientSource;
use crate::dto::sync::{
    McpActionResponse, McpRegisterRequest, McpTargetClient, SyncRollbackRequest,
    SyncRollbackResponse,
};
use crate::error::{WpError, WpResult};
use crate::sync::backup::{
    create_backup_batch, rollback_batch, rollback_partial_batch, BackupTargetSpec,
};
use crate::workspace::{
    acquire_sync_file_lock, atomic_write_bytes, is_reparse_or_symlink, strip_verbatim_prefix,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpConfigFormat {
    Json,
    Toml,
}

struct PreparedMcpTarget {
    client: ClientSource,
    target_path: PathBuf,
    new_bytes: Vec<u8>,
}

pub fn mcp_register(
    conn: &Connection,
    data_root: &std::path::Path,
    roots: &ResolvedClientRoots,
    req: McpRegisterRequest,
) -> WpResult<McpActionResponse> {
    mcp_register_with_args(conn, data_root, roots, req, None)
}

pub fn mcp_register_with_args(
    conn: &Connection,
    data_root: &std::path::Path,
    roots: &ResolvedClientRoots,
    req: McpRegisterRequest,
    args_override: Option<Vec<String>>,
) -> WpResult<McpActionResponse> {
    if req.clients.is_empty() {
        return Err(WpError::Validation(
            "at least one MCP target client must be specified".to_string(),
        ));
    }
    let _sync_lock = acquire_sync_file_lock(data_root)?;

    let command = req
        .command_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(resolve_default_mcp_command);

    let args = args_override
        .unwrap_or_else(|| vec!["--data-dir".to_string(), strip_verbatim_prefix(data_root)]);

    let mut seen_clients: HashSet<String> = HashSet::new();
    let mut prepared: Vec<PreparedMcpTarget> = Vec::new();

    for target_client in &req.clients {
        let key = format!("{target_client:?}");
        if !seen_clients.insert(key) {
            continue;
        }
        let (client_src, target_path, fmt) = resolve_mcp_target(*target_client, roots)?;
        if let Some(parent) = target_path.parent() {
            if path_or_ancestor_is_non_dir(parent) {
                return Err(WpError::Validation(format!(
                    "MCP target parent '{}' points to an existing non-directory path",
                    parent.display()
                )));
            }
        }
        let existing_bytes = match std::fs::symlink_metadata(&target_path) {
            Ok(smeta) => {
                let target_meta = std::fs::metadata(&target_path);
                if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
                    return Err(WpError::Validation(format!(
                        "MCP target '{}' exists and is a directory",
                        target_path.display()
                    )));
                }
                if target_meta.is_err() {
                    return Err(WpError::Validation(format!(
                        "MCP target '{}' is a dangling symlink or reparse point",
                        target_path.display()
                    )));
                }
                if is_reparse_or_symlink(&smeta) {
                    return Err(WpError::PathSafety(format!(
                        "MCP target '{}' cannot be a symlink or reparse point",
                        target_path.display()
                    )));
                }
                Some(std::fs::read(&target_path)?)
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::NotFound
                    || target_path
                        .parent()
                        .is_some_and(path_or_ancestor_is_non_dir) =>
            {
                None
            }
            Err(err) => return Err(err.into()),
        };

        let rendered = match fmt {
            McpConfigFormat::Json => {
                render_json_mcp_config(existing_bytes.as_deref(), &command, &args)?
            }
            McpConfigFormat::Toml => {
                render_toml_mcp_config(existing_bytes.as_deref(), &command, &args)?
            }
        };

        prepared.push(PreparedMcpTarget {
            client: client_src,
            target_path,
            new_bytes: rendered.into_bytes(),
        });
    }

    let backup_specs: Vec<BackupTargetSpec> = prepared
        .iter()
        .map(|p| BackupTargetSpec {
            client: p.client.as_str().to_string(),
            target_path: p.target_path.clone(),
        })
        .collect();

    let backup_id = create_backup_batch(conn, data_root, "mcp_register", &backup_specs)?;

    let mut modified_files = Vec::with_capacity(prepared.len());
    for (written_count, item) in prepared.iter().enumerate() {
        if let Err(err) = atomic_write_bytes(&item.target_path, &item.new_bytes) {
            let _ = rollback_partial_batch(conn, &backup_id, written_count);
            return Err(err);
        }
        modified_files.push(strip_verbatim_prefix(&item.target_path));
    }

    Ok(McpActionResponse {
        backup_id,
        modified_files,
    })
}

pub fn mcp_rollback(conn: &Connection, req: SyncRollbackRequest) -> WpResult<SyncRollbackResponse> {
    rollback_batch(conn, Some("mcp_register"), req.backup_id.as_deref())
}

pub fn mcp_rollback_locked(
    conn: &Connection,
    data_root: &std::path::Path,
    req: SyncRollbackRequest,
) -> WpResult<SyncRollbackResponse> {
    let _sync_lock = acquire_sync_file_lock(data_root)?;
    mcp_rollback(conn, req)
}

pub(crate) fn resolve_default_mcp_command() -> String {
    let bin_name = if cfg!(windows) {
        "wp-mcp.exe"
    } else {
        "wp-mcp"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return strip_verbatim_prefix(&sibling);
            }
        }
    }
    "wp-mcp".to_string()
}

fn resolve_mcp_target(
    target: McpTargetClient,
    roots: &ResolvedClientRoots,
) -> WpResult<(ClientSource, PathBuf, McpConfigFormat)> {
    match target {
        McpTargetClient::Antigravity => {
            let root = roots.gemini_root.as_ref().ok_or_else(|| {
                WpError::Config("gemini_root is not configured for Antigravity MCP".to_string())
            })?;
            Ok((
                ClientSource::Antigravity,
                root.join("config").join("mcp_config.json"),
                McpConfigFormat::Json,
            ))
        }
        McpTargetClient::Codex => {
            let root = roots.codex_home.as_ref().ok_or_else(|| {
                WpError::Config("codex_home is not configured for Codex MCP".to_string())
            })?;
            Ok((
                ClientSource::Codex,
                root.join("config.toml"),
                McpConfigFormat::Toml,
            ))
        }
        McpTargetClient::Cindy => {
            let root = roots.cindy_home.as_ref().ok_or_else(|| {
                WpError::Config("cindy_home is not configured for Cindy MCP".to_string())
            })?;
            Ok((
                ClientSource::Cindy,
                root.join("config.toml"),
                McpConfigFormat::Toml,
            ))
        }
        McpTargetClient::CindyGlobal => {
            let root = roots.cindy_global_home.as_ref().ok_or_else(|| {
                WpError::Config(
                    "cindy_global_home is not configured for CindyGlobal MCP".to_string(),
                )
            })?;
            Ok((
                ClientSource::Cindy,
                root.join("config.toml"),
                McpConfigFormat::Toml,
            ))
        }
        McpTargetClient::Claude => {
            let path = roots.claude_json_path.as_ref().ok_or_else(|| {
                WpError::Config("claude_json_path is not configured for Claude MCP".to_string())
            })?;
            Ok((ClientSource::Claude, path.clone(), McpConfigFormat::Json))
        }
    }
}

pub(crate) fn render_json_mcp_config(
    existing_bytes: Option<&[u8]>,
    command: &str,
    args: &[String],
) -> WpResult<String> {
    let mut root_val = match existing_bytes {
        None => Value::Object(Map::new()),
        Some(bytes) => {
            let text = std::str::from_utf8(bytes).map_err(|err| {
                WpError::Config(format!("MCP JSON config is not valid UTF-8: {err}"))
            })?;
            let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
            if stripped.trim().is_empty() {
                Value::Object(Map::new())
            } else {
                serde_json::from_str::<Value>(stripped)?
            }
        }
    };

    let root_obj = root_val
        .as_object_mut()
        .ok_or_else(|| WpError::Config("MCP JSON root must be a JSON object".to_string()))?;

    let servers_entry = root_obj
        .entry("mcpServers".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let servers_obj = servers_entry.as_object_mut().ok_or_else(|| {
        WpError::Config("MCP JSON 'mcpServers' field must be an object".to_string())
    })?;

    let args_val: Vec<Value> = args.iter().map(|a| Value::String(a.clone())).collect();
    let mut server_obj = Map::new();
    server_obj.insert("command".to_string(), Value::String(command.to_string()));
    server_obj.insert("args".to_string(), Value::Array(args_val));
    servers_obj.insert("work-platform".to_string(), Value::Object(server_obj));

    let mut out = serde_json::to_string_pretty(&root_val)?;
    out.push('\n');
    Ok(out)
}

pub(crate) fn render_toml_mcp_config(
    existing_bytes: Option<&[u8]>,
    command: &str,
    args: &[String],
) -> WpResult<String> {
    let raw = match existing_bytes {
        None => String::new(),
        Some(bytes) => String::from_utf8(bytes.to_vec())
            .map_err(|err| WpError::Config(format!("MCP TOML config is not valid UTF-8: {err}")))?,
    };
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };

    let mut doc = raw.parse::<toml_edit::DocumentMut>()?;

    if !doc.contains_key("mcp_servers") {
        let mut tbl = toml_edit::Table::new();
        tbl.set_implicit(true);
        doc.insert("mcp_servers", toml_edit::Item::Table(tbl));
    }

    let mcp_servers = doc
        .get_mut("mcp_servers")
        .and_then(|item| item.as_table_mut())
        .ok_or_else(|| {
            WpError::Config("config.toml 'mcp_servers' must be a TOML table".to_string())
        })?;

    if !mcp_servers.contains_key("work-platform") {
        mcp_servers.insert(
            "work-platform",
            toml_edit::Item::Table(toml_edit::Table::new()),
        );
    }

    let wp_table = mcp_servers
        .get_mut("work-platform")
        .and_then(|item| item.as_table_mut())
        .ok_or_else(|| {
            WpError::Config(
                "config.toml 'mcp_servers.work-platform' must be a TOML table".to_string(),
            )
        })?;

    wp_table.insert("command", toml_edit::value(command));
    let mut arr = toml_edit::Array::new();
    for a in args {
        arr.push(a.as_str());
    }
    wp_table.insert("args", toml_edit::value(arr));

    let mut out = doc.to_string();
    if eol == "\r\n" {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    Ok(out)
}

pub(crate) fn render_opencode_mcp_config(
    existing_bytes: Option<&[u8]>,
    command: &str,
    args: &[String],
) -> WpResult<String> {
    let mut root_val = match existing_bytes {
        None => Value::Object(Map::new()),
        Some(bytes) => {
            let text = std::str::from_utf8(bytes).map_err(|err| {
                WpError::Config(format!("OpenCode JSON config is not valid UTF-8: {err}"))
            })?;
            let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
            if stripped.trim().is_empty() {
                Value::Object(Map::new())
            } else {
                serde_json::from_str::<Value>(stripped)?
            }
        }
    };

    let root_obj = root_val
        .as_object_mut()
        .ok_or_else(|| WpError::Config("OpenCode JSON root must be a JSON object".to_string()))?;

    let mcp_entry = root_obj
        .entry("mcp".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let mcp_obj = mcp_entry.as_object_mut().ok_or_else(|| {
        WpError::Config("OpenCode JSON 'mcp' field must be an object".to_string())
    })?;

    let mut full_cmd = Vec::with_capacity(1 + args.len());
    full_cmd.push(Value::String(command.to_string()));
    for a in args {
        full_cmd.push(Value::String(a.clone()));
    }

    let mut server_obj = Map::new();
    server_obj.insert("type".to_string(), Value::String("local".to_string()));
    server_obj.insert("command".to_string(), Value::Array(full_cmd));
    server_obj.insert("enabled".to_string(), Value::Bool(true));
    mcp_obj.insert("work-platform".to_string(), Value::Object(server_obj));

    let mut out = serde_json::to_string_pretty(&root_val)?;
    out.push('\n');
    Ok(out)
}

pub(crate) fn is_mcp_registered_in_file(
    path: &std::path::Path,
    is_toml: bool,
    is_opencode: bool,
) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let Ok(raw) = std::str::from_utf8(&bytes) else {
        return false;
    };
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw).trim();
    if text.is_empty() {
        return false;
    }
    if is_toml {
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
            return false;
        };
        return doc
            .get("mcp_servers")
            .and_then(|v| v.as_table())
            .is_some_and(|tbl| tbl.contains_key("work-platform"));
    }
    let Ok(val) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    if is_opencode {
        val.get("mcp")
            .and_then(|v| v.as_object())
            .and_then(|m| m.get("work-platform"))
            .is_some_and(|entry| {
                entry.get("command").is_some()
                    && entry
                        .get("enabled")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(true)
            })
    } else {
        val.get("mcpServers")
            .and_then(|v| v.as_object())
            .is_some_and(|m| m.contains_key("work-platform"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn opencode_mcp_render_preserves_keys_and_uses_mcp_local_schema() {
        let existing = br#"{"$schema":"https://opencode.ai/config.json","update":"disable"}"#;
        let args = vec!["--data-dir".to_string(), "/tmp/wp-data".to_string()];
        let rendered =
            render_opencode_mcp_config(Some(existing), "/usr/local/bin/wp-mcp", &args).unwrap();
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(parsed["$schema"], "https://opencode.ai/config.json");
        assert_eq!(parsed["update"], "disable");
        assert!(parsed.get("mcpServers").is_none());
        let wp = &parsed["mcp"]["work-platform"];
        assert_eq!(wp["type"], "local");
        assert_eq!(wp["enabled"], true);
        assert_eq!(
            wp["command"],
            serde_json::json!(["/usr/local/bin/wp-mcp", "--data-dir", "/tmp/wp-data"])
        );

        let dir = TempDir::new().unwrap();
        let path = dir.path().join("opencode.json");
        std::fs::write(&path, rendered.as_bytes()).unwrap();
        assert!(is_mcp_registered_in_file(&path, false, true));
    }
}
