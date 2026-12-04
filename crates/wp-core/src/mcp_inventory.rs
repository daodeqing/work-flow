use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::Connection;
use serde_json::Value;

use crate::config::ResolvedClientRoots;
use crate::dto::intelligence::{McpInventoryItemDto, McpInventoryResponse};
use crate::error::WpResult;
use crate::projects::{normalize_path_key, resolve_project};

#[derive(Debug, Clone)]
pub struct McpProbeTarget {
    pub item: McpInventoryItemDto,
    pub env: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub working_dir: Option<String>,
}

fn json_string_map(val: Option<&Value>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(obj) = val.and_then(Value::as_object) {
        for (k, v) in obj {
            let clean = v
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string());
            map.insert(k.clone(), clean);
        }
    }
    map
}

fn json_string_vec(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn push_json_servers(
    out: &mut Vec<McpProbeTarget>,
    client: &str,
    scope: &str,
    project_id: Option<&str>,
    working_dir: Option<&str>,
    cfg_path: &Path,
    obj: &serde_json::Map<String, Value>,
) {
    let cfg_str = cfg_path.to_string_lossy().replace('\\', "/");
    for (name, spec) in obj {
        let command = spec
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let url = spec
            .get("url")
            .or_else(|| spec.get("serverUrl"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let explicit_transport = spec
            .get("type")
            .or_else(|| spec.get("transport"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase());
        let transport = match explicit_transport.as_deref() {
            Some("sse") => "sse".to_string(),
            Some("http") | Some("streamable-http") | Some("streamablehttp") => "http".to_string(),
            Some("stdio") => "stdio".to_string(),
            _ if url.as_deref().is_some_and(|u| u.contains("/sse")) => "sse".to_string(),
            _ if url.is_some() => "http".to_string(),
            _ => "stdio".to_string(),
        };
        let args = json_string_vec(spec.get("args"));
        let env = json_string_map(spec.get("env"));
        let headers = json_string_map(spec.get("headers"));
        let env_keys: Vec<String> = env.keys().cloned().collect();
        let id = format!("{client}:{scope}:{name}");

        out.push(McpProbeTarget {
            item: McpInventoryItemDto {
                id,
                name: name.clone(),
                client: client.to_string(),
                scope: scope.to_string(),
                transport,
                command,
                args,
                url,
                env_keys,
                config_path: cfg_str.clone(),
                project_id: project_id.map(str::to_string),
            },
            env,
            headers,
            working_dir: working_dir.map(str::to_string),
        });
    }
}

fn push_toml_codex_servers(
    out: &mut Vec<McpProbeTarget>,
    cfg_path: &Path,
    tbl: &toml::map::Map<String, toml::Value>,
) {
    let cfg_str = cfg_path.to_string_lossy().replace('\\', "/");
    for (name, spec) in tbl {
        let Some(map) = spec.as_table() else {
            continue;
        };
        let command = map
            .get("command")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let url = map
            .get("url")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let transport = if url.as_deref().is_some_and(|u| u.contains("/sse")) {
            "sse".to_string()
        } else if url.is_some() {
            "http".to_string()
        } else {
            "stdio".to_string()
        };
        let args = map
            .get("args")
            .and_then(toml::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut env = BTreeMap::new();
        if let Some(env_tbl) = map.get("env").and_then(toml::Value::as_table) {
            for (k, v) in env_tbl {
                env.insert(
                    k.clone(),
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string()),
                );
            }
        }
        let mut headers = BTreeMap::new();
        if let Some(hdr_tbl) = map.get("http_headers").and_then(toml::Value::as_table) {
            for (k, v) in hdr_tbl {
                headers.insert(
                    k.clone(),
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string()),
                );
            }
        }
        let env_keys: Vec<String> = env.keys().cloned().collect();
        out.push(McpProbeTarget {
            item: McpInventoryItemDto {
                id: format!("codex:global:{name}"),
                name: name.clone(),
                client: "codex".to_string(),
                scope: "global".to_string(),
                transport,
                command,
                args,
                url,
                env_keys,
                config_path: cfg_str.clone(),
                project_id: None,
            },
            env,
            headers,
            working_dir: None,
        });
    }
}

pub fn collect_mcp_probe_targets(
    conn: &Connection,
    roots: &ResolvedClientRoots,
    project_id: Option<&str>,
) -> WpResult<Vec<McpProbeTarget>> {
    let mut out = Vec::new();
    let project_opt = project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|pid| resolve_project(conn, 7, pid).ok());

    // 1. Antigravity
    if let Some(ref gemini_root) = roots.gemini_root {
        let p = gemini_root.join("config").join("mcp_config.json");
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = val.get("mcpServers").and_then(Value::as_object) {
                    push_json_servers(&mut out, "antigravity", "global", None, None, &p, obj);
                }
            }
        }
    }

    // 2. Codex config.toml
    if let Some(ref codex_home) = roots.codex_home {
        let p = codex_home.join("config.toml");
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(val) = toml::from_str::<toml::Value>(&raw) {
                if let Some(tbl) = val.get("mcp_servers").and_then(toml::Value::as_table) {
                    push_toml_codex_servers(&mut out, &p, tbl);
                }
            }
        }
    }

    // 3. Claude (~/.claude.json global + project-specific)
    if let Some(ref claude_json) = roots.claude_json_path {
        if let Ok(raw) = std::fs::read_to_string(claude_json) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = val.get("mcpServers").and_then(Value::as_object) {
                    push_json_servers(&mut out, "claude", "global", None, None, claude_json, obj);
                }
                if let Some(ref proj) = project_opt {
                    if let (Some(lp), Some(projs)) = (
                        proj.local_path.as_deref(),
                        val.get("projects").and_then(Value::as_object),
                    ) {
                        let proj_norm = normalize_path_key(lp);
                        for (k, pv) in projs {
                            if normalize_path_key(k) == proj_norm {
                                if let Some(obj) = pv.get("mcpServers").and_then(Value::as_object) {
                                    push_json_servers(
                                        &mut out,
                                        "claude",
                                        "workspace",
                                        Some(&proj.id),
                                        Some(lp),
                                        claude_json,
                                        obj,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 4. Project-local .mcp.json (Claude / Cursor workspace convention)
    if let Some(ref proj) = project_opt {
        if let Some(ref lp) = proj.local_path {
            let dot_mcp = Path::new(lp).join(".mcp.json");
            if let Ok(raw) = std::fs::read_to_string(&dot_mcp) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    if let Some(obj) = val.get("mcpServers").and_then(Value::as_object) {
                        push_json_servers(
                            &mut out,
                            "workspace",
                            "workspace",
                            Some(&proj.id),
                            Some(lp),
                            &dot_mcp,
                            obj,
                        );
                    }
                }
            }
        }
    }

    Ok(out)
}

pub fn list_mcp_inventory(
    conn: &Connection,
    roots: &ResolvedClientRoots,
    project_id: Option<&str>,
) -> WpResult<McpInventoryResponse> {
    let targets = collect_mcp_probe_targets(conn, roots, project_id)?;
    Ok(McpInventoryResponse {
        project_id: project_id.map(str::to_string),
        servers: targets.into_iter().map(|t| t.item).collect(),
    })
}

pub fn resolve_mcp_probe_target(
    conn: &Connection,
    roots: &ResolvedClientRoots,
    server_id: &str,
    project_id: Option<&str>,
) -> WpResult<Option<McpProbeTarget>> {
    let targets = collect_mcp_probe_targets(conn, roots, project_id)?;
    Ok(targets.into_iter().find(|t| t.item.id == server_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_connection;
    use tempfile::TempDir;

    #[test]
    fn collects_inventory_without_exposing_secret_env_values() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();
        let codex = tmp.path().join(".codex");
        std::fs::create_dir_all(&codex).unwrap();
        std::fs::write(
            codex.join("config.toml"),
            r#"
[mcp_servers.secret_srv]
command = "npx"
args = ["-y", "demo-mcp"]
[mcp_servers.secret_srv.env]
API_TOKEN = "super-secret-value-123"
"#,
        )
        .unwrap();

        let roots = ResolvedClientRoots {
            use_system_defaults: false,
            codex_home: Some(codex),
            ..Default::default()
        };
        let inv = list_mcp_inventory(&conn, &roots, None).unwrap();
        assert_eq!(inv.servers.len(), 1);
        assert_eq!(inv.servers[0].env_keys, vec!["API_TOKEN".to_string()]);
        let json = serde_json::to_string(&inv).unwrap();
        assert!(!json.contains("super-secret-value-123"));
    }
}
