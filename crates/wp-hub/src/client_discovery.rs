use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::Bytes;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use native_tls::TlsConnector as NativeTlsConnector;
use serde_json::Value;
use tokio::net::TcpStream;
use tokio_native_tls::TlsConnector;
use wp_core::config::ResolvedClientRoots;
use wp_core::dto::workflows::{
    CustomModelEntry, WorkflowDiscoveredClientDto, WorkflowDiscoveredModelDto,
};
use wp_core::workspace::strip_verbatim_prefix;

use crate::cli::is_truthy_env;
use crate::error::ApiError;
use crate::state::AppState;

const DISCOVERY_HTTP_TIMEOUT: Duration = Duration::from_millis(1600);
const MAX_MODEL_LIST_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];

#[derive(Debug, Clone)]
pub struct LocalApiEndpoint {
    pub provider_name: String,
    pub base_url: String,
    pub bearer_token: Option<String>,
}

#[derive(Debug, Clone)]
struct ParsedHttpBase {
    use_tls: bool,
    host: String,
    port: u16,
    host_header: String,
    base_path: String,
}

fn parse_http_base(raw: &str) -> Option<ParsedHttpBase> {
    let trimmed = raw.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    let (use_tls, rest) = if lower.starts_with("https://") {
        (true, &trimmed["https://".len()..])
    } else if lower.starts_with("http://") {
        (false, &trimmed["http://".len()..])
    } else {
        return None;
    };

    let default_port = if use_tls { 443 } else { 80 };
    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].trim_end_matches('/').to_string()),
        None => (rest, String::new()),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }

    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let (ipv6, port_part) = after_bracket.split_once(']')?;
        let port = if let Some(p) = port_part.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else {
            default_port
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_string(), p.parse::<u16>().ok()?)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() || port == 0 {
        return None;
    }

    Some(ParsedHttpBase {
        use_tls,
        host,
        port,
        host_header: authority.to_string(),
        base_path,
    })
}

async fn fetch_models_json_with_timeout(
    base_url: &str,
    bearer_token: Option<&str>,
) -> Option<Value> {
    tokio::time::timeout(
        DISCOVERY_HTTP_TIMEOUT,
        fetch_models_json(base_url, bearer_token),
    )
    .await
    .ok()
    .flatten()
}

async fn fetch_models_json(base_url: &str, bearer_token: Option<&str>) -> Option<Value> {
    let parsed = parse_http_base(base_url)?;
    let tcp = TcpStream::connect((parsed.host.as_str(), parsed.port))
        .await
        .ok()?;
    let req_path = if parsed.base_path.ends_with("/v1") {
        format!("{}/models", parsed.base_path)
    } else if parsed.base_path.is_empty() {
        "/v1/models".to_string()
    } else {
        format!("{}/v1/models", parsed.base_path)
    };

    let mut builder = Request::builder()
        .method(Method::GET)
        .uri(&req_path)
        .header(header::HOST, &parsed.host_header)
        .header(header::ACCEPT, "application/json")
        .header(header::CONNECTION, "close");

    if let Some(tok) = bearer_token.map(str::trim).filter(|s| !s.is_empty()) {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }

    let req = builder.body(Empty::<Bytes>::new()).ok()?;

    let (status, body) = if parsed.use_tls {
        let native = NativeTlsConnector::new().ok()?;
        let connector = TlsConnector::from(native);
        let tls_stream = connector.connect(&parsed.host, tcp).await.ok()?;
        exec_http1_get(tls_stream, req).await?
    } else {
        exec_http1_get(tcp, req).await?
    };

    if status != StatusCode::OK {
        return None;
    }
    serde_json::from_slice::<Value>(&body).ok()
}

async fn exec_http1_get<S>(stream: S, req: Request<Empty<Bytes>>) -> Option<(StatusCode, Bytes)>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io).await.ok()?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let resp = sender.send_request(req).await.ok()?;
    let status = resp.status();
    let collected = Limited::new(resp.into_body(), MAX_MODEL_LIST_BYTES)
        .collect()
        .await
        .ok()?;
    Some((status, collected.to_bytes()))
}

fn system_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Ok(v) = std::env::var("USERPROFILE") {
        let t = v.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    std::env::var("HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn resolve_cockpit_dir(use_system_defaults: bool) -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("WP_COCKPIT_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if !use_system_defaults {
        return None;
    }
    let dir = system_home_dir()?.join(".cockpit_tools");
    dir.is_dir().then_some(dir)
}

fn resolve_t3_userdata_dir(data_root: &Path, roots: &ResolvedClientRoots) -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("WP_T3_USERDATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let Some(ref t3_dir) = roots.t3_export_dir {
        let candidate = t3_dir.join("userdata");
        if candidate.is_dir() {
            return Some(candidate);
        }
        if t3_dir.join("model-manifest.json").is_file() {
            return Some(t3_dir.clone());
        }
    }
    if roots.use_system_defaults {
        if let Some(home) = system_home_dir() {
            let candidate = home.join(".t3").join("userdata");
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    let local_export = data_root.join("exports").join("t3").join("userdata");
    local_export.is_dir().then_some(local_export)
}

fn find_binary_path(
    env_override: &str,
    names: &[&str],
    extra_candidates: &[PathBuf],
    allow_system_scan: bool,
) -> Option<String> {
    if let Ok(raw) = std::env::var(env_override) {
        let trimmed = raw.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if !allow_system_scan {
        return None;
    }
    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
        }
    }
    for candidate in extra_candidates {
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn infer_provider_from_model(model_id: &str, fallback: &str) -> String {
    let lower = model_id.trim().to_ascii_lowercase();
    if lower.starts_with("claude-") {
        "claudeAgent".to_string()
    } else if lower.starts_with("gemini-") {
        "antigravity".to_string()
    } else if lower.starts_with("gpt-")
        || lower.starts_with("codex")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
    {
        "codex".to_string()
    } else if fallback.is_empty() {
        "custom".to_string()
    } else {
        fallback.to_string()
    }
}

#[allow(clippy::too_many_arguments)]
fn push_model(
    by_id: &mut BTreeMap<String, WorkflowDiscoveredModelDto>,
    order: &mut Vec<String>,
    id: &str,
    display_name: Option<&str>,
    provider: &str,
    provider_instance_id: Option<&str>,
    source_label: &str,
    supported_efforts: Vec<String>,
) {
    let clean_id = id.trim();
    if clean_id.is_empty() {
        return;
    }
    let clean_display = display_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(clean_id)
        .to_string();
    let efforts = if supported_efforts.is_empty() {
        DEFAULT_EFFORTS.iter().map(|s| (*s).to_string()).collect()
    } else {
        supported_efforts
    };

    if let Some(existing) = by_id.get_mut(clean_id) {
        if existing.provider.is_empty() && !provider.is_empty() {
            existing.provider = provider.to_string();
        }
        if existing.provider_instance_id.is_none() && provider_instance_id.is_some() {
            existing.provider_instance_id = provider_instance_id.map(ToOwned::to_owned);
        }
        if !existing.source_label.contains(source_label) && !source_label.is_empty() {
            existing.source_label = format!("{} · {}", existing.source_label, source_label);
        }
        return;
    }

    order.push(clean_id.to_string());
    by_id.insert(
        clean_id.to_string(),
        WorkflowDiscoveredModelDto {
            id: clean_id.to_string(),
            display_name: clean_display,
            provider: provider.to_string(),
            provider_instance_id: provider_instance_id.map(ToOwned::to_owned),
            source_label: source_label.to_string(),
            supported_efforts: efforts,
        },
    );
}

fn extract_models_from_catalog_json(raw: &str) -> Vec<(String, String, Vec<String>)> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let arr_opt = val
        .get("models")
        .and_then(Value::as_array)
        .or_else(|| val.get("data").and_then(Value::as_array))
        .or_else(|| val.as_array());
    let Some(arr) = arr_opt else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str() {
            if !s.trim().is_empty() {
                out.push((s.trim().to_string(), s.trim().to_string(), Vec::new()));
            }
            continue;
        }
        let Some(obj) = item.as_object() else {
            continue;
        };
        let id = obj
            .get("slug")
            .or_else(|| obj.get("id"))
            .or_else(|| obj.get("model"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if id.is_empty() {
            continue;
        }
        let display = obj
            .get("display_name")
            .or_else(|| obj.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        let efforts = obj
            .get("supported_reasoning_levels")
            .and_then(Value::as_array)
            .map(|levels| {
                levels
                    .iter()
                    .filter_map(|lvl| {
                        lvl.get("effort")
                            .and_then(Value::as_str)
                            .or_else(|| lvl.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        out.push((id.to_string(), display, efforts));
    }
    out
}

fn extract_codex_endpoint(
    codex_home: &Path,
) -> Option<(LocalApiEndpoint, Option<String>, Option<PathBuf>)> {
    let config_path = codex_home.join("config.toml");
    let raw = std::fs::read_to_string(&config_path).ok()?;
    let val: toml::Value = toml::from_str(&raw).ok()?;
    let tbl = val.as_table()?;

    let default_model = tbl
        .get("model")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let catalog_path = tbl
        .get("model_catalog_json")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|p| {
            let pb = PathBuf::from(p);
            if pb.is_absolute() {
                pb
            } else {
                codex_home.join(pb)
            }
        });

    let active_provider = tbl
        .get("model_provider")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");

    let providers_tbl = tbl.get("model_providers").and_then(toml::Value::as_table)?;
    let chosen_tbl = if !active_provider.is_empty() {
        providers_tbl
            .get(active_provider)
            .and_then(toml::Value::as_table)
    } else {
        providers_tbl.values().find_map(toml::Value::as_table)
    }?;

    let base_url = chosen_tbl
        .get("base_url")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let provider_name = chosen_tbl
        .get("name")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(if active_provider.is_empty() {
            "Local Proxy"
        } else {
            active_provider
        })
        .to_string();
    let bearer_token = chosen_tbl
        .get("experimental_bearer_token")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    Some((
        LocalApiEndpoint {
            provider_name,
            base_url,
            bearer_token,
        },
        default_model,
        catalog_path,
    ))
}

fn extract_claude_endpoint(
    claude_home: &Path,
) -> Option<(Option<LocalApiEndpoint>, Option<String>)> {
    let settings_path = claude_home.join("settings.json");
    let raw = std::fs::read_to_string(&settings_path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let default_model = val
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let env_obj = val.get("env").and_then(Value::as_object);
    let base_url = env_obj
        .and_then(|e| e.get("ANTHROPIC_BASE_URL")) // DECOUPLING_ALLOW: read-only local client settings inspection
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let token = env_obj
        .and_then(|e| {
            e.get("ANTHROPIC_AUTH_TOKEN") // DECOUPLING_ALLOW: read-only local client settings inspection
                .or_else(|| e.get("ANTHROPIC_API_KEY"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let endpoint = base_url.map(|url| LocalApiEndpoint {
        provider_name: "Claude Proxy".to_string(),
        base_url: url,
        bearer_token: token,
    });
    Some((endpoint, default_model))
}

pub fn resolve_client_api_endpoint(
    client_id: &str,
    roots: &ResolvedClientRoots,
) -> Option<LocalApiEndpoint> {
    let lower = client_id.trim().to_ascii_lowercase();
    if lower == "codex" {
        if let Some(ref codex_home) = roots.codex_home {
            if let Some((ep, _, _)) = extract_codex_endpoint(codex_home) {
                return Some(ep);
            }
        }
        if let Some(cockpit_dir) = resolve_cockpit_dir(roots.use_system_defaults) {
            if let Ok(raw) = std::fs::read_to_string(cockpit_dir.join("codex_local_access.json")) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    let enabled = val.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                    let port = val.get("port").and_then(Value::as_u64).unwrap_or(0);
                    if enabled && port > 0 && port <= 65535 {
                        return Some(LocalApiEndpoint {
                            provider_name: "Cockpit Tools".to_string(),
                            base_url: format!("http://127.0.0.1:{port}/v1"),
                            bearer_token: None,
                        });
                    }
                }
            }
        }
    } else if lower == "claude" {
        if let Some(ref claude_home) = roots.claude_home {
            if let Some((Some(ep), _)) = extract_claude_endpoint(claude_home) {
                return Some(ep);
            }
        }
    } else if lower == "t3" || lower == "antigravity" {
        // If Codex local ECPA endpoint is configured on this machine, it serves models for ECPA-backed calls too
        if let Some(ref codex_home) = roots.codex_home {
            if let Some((ep, _, _)) = extract_codex_endpoint(codex_home) {
                return Some(ep);
            }
        }
    }
    None
}

fn push_custom_models(
    by_id: &mut BTreeMap<String, WorkflowDiscoveredModelDto>,
    order: &mut Vec<String>,
    client_id: &str,
    custom_models: &[CustomModelEntry],
) {
    let lower = client_id.trim().to_ascii_lowercase();
    for cm in custom_models {
        let scope = cm
            .client_id
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        let matches = scope == lower
            || scope == format!("cli:custom:{lower}")
            || (scope.is_empty() && !cm.model_id.trim().is_empty());
        if !matches {
            continue;
        }
        let efforts = cm
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|e| vec![e.to_string()])
            .unwrap_or_default();
        push_model(
            by_id,
            order,
            &cm.model_id,
            Some(&cm.display_name),
            &infer_provider_from_model(&cm.model_id, &lower),
            None,
            if scope.is_empty() {
                "全局自定义模型"
            } else {
                "自定义模型"
            },
            efforts,
        );
    }
}

fn add_runtime_source(sources: &mut Vec<String>, src: &str) {
    let clean = src.trim();
    if !clean.is_empty() && !sources.iter().any(|s| s.eq_ignore_ascii_case(clean)) {
        sources.push(clean.to_string());
    }
}

pub async fn discover_workflow_clients(
    state: &AppState,
) -> Result<Vec<WorkflowDiscoveredClientDto>, ApiError> {
    let (data_root, roots, custom_clients, custom_models, adapters) = state
        .run_core(|core| {
            let roots = core.resolved_client_roots()?;
            let clients = core.list_custom_clients()?;
            let models = core.list_custom_models(None)?;
            let conn = core.conn()?;
            let adapters = wp_core::client_registry::resolve_all_client_adapters(
                Some(&conn),
                core.data_root(),
                &roots,
            );
            Ok((
                core.data_root().to_path_buf(),
                roots,
                clients,
                models,
                adapters,
            ))
        })
        .await?;

    let allow_system = roots.use_system_defaults
        && !(is_truthy_env("WP_ISOLATED_CLIENTS") || is_truthy_env("WP_TEST_ISOLATE_ENV"));
    let home = if allow_system {
        system_home_dir()
    } else {
        None
    };
    let cockpit_dir =
        resolve_cockpit_dir(allow_system || std::env::var_os("WP_COCKPIT_DIR").is_some());
    let t3_userdata = resolve_t3_userdata_dir(&data_root, &roots);

    // 1. Discover Codex models (config.toml -> live ECPA /v1/models -> catalog JSON -> Cockpit cache)
    let mut codex_by_id: BTreeMap<String, WorkflowDiscoveredModelDto> = BTreeMap::new();
    let mut codex_order: Vec<String> = Vec::new();
    let mut codex_sources: Vec<String> = Vec::new();
    let mut codex_extra_bins = Vec::new();
    if let Some(ref h) = home {
        codex_extra_bins.push(h.join(".local/state/omarchy/agent-accounts/bin/codex"));
        codex_extra_bins.push(h.join(".local/bin/codex"));
    }
    let codex_bin = find_binary_path("WP_CODEX_BIN", &["codex"], &codex_extra_bins, allow_system);
    let codex_cfg_path = roots
        .codex_home
        .as_ref()
        .map(|d| d.join("config.toml"))
        .filter(|p| p.is_file());

    if let Some(ref codex_home) = roots.codex_home {
        if let Some((ep, default_model, catalog_opt)) = extract_codex_endpoint(codex_home) {
            let src_tag = if ep.provider_name.to_ascii_lowercase().contains("cliproxy")
                || ep.provider_name.to_ascii_lowercase().contains("ecpa")
            {
                "ECPA".to_string()
            } else {
                ep.provider_name.clone()
            };
            if let Some(live_json) =
                fetch_models_json_with_timeout(&ep.base_url, ep.bearer_token.as_deref()).await
            {
                if let Some(arr) = live_json.get("data").and_then(Value::as_array) {
                    add_runtime_source(&mut codex_sources, &src_tag);
                    for item in arr {
                        if let Some(mid) = item.get("id").and_then(Value::as_str) {
                            push_model(
                                &mut codex_by_id,
                                &mut codex_order,
                                mid,
                                None,
                                "codex",
                                None,
                                &src_tag,
                                Vec::new(),
                            );
                        }
                    }
                }
            }
            if let Some(cat_path) = catalog_opt {
                if let Ok(raw) = std::fs::read_to_string(&cat_path) {
                    let parsed = extract_models_from_catalog_json(&raw);
                    if !parsed.is_empty() {
                        add_runtime_source(&mut codex_sources, &src_tag);
                        for (id, disp, eff) in parsed {
                            push_model(
                                &mut codex_by_id,
                                &mut codex_order,
                                &id,
                                Some(&disp),
                                "codex",
                                None,
                                &src_tag,
                                eff,
                            );
                        }
                    }
                }
            }
            if let Some(dm) = default_model {
                push_model(
                    &mut codex_by_id,
                    &mut codex_order,
                    &dm,
                    None,
                    "codex",
                    None,
                    "Codex 默认模型",
                    Vec::new(),
                );
            }
        } else if codex_cfg_path.is_some() {
            if let Ok(raw) = std::fs::read_to_string(codex_home.join("config.toml")) {
                if let Ok(val) = toml::from_str::<toml::Value>(&raw) {
                    if let Some(dm) = val.get("model").and_then(toml::Value::as_str) {
                        push_model(
                            &mut codex_by_id,
                            &mut codex_order,
                            dm,
                            None,
                            "codex",
                            None,
                            "Codex 配置",
                            Vec::new(),
                        );
                    }
                }
            }
        }
    }

    if let Some(ref cdir) = cockpit_dir {
        let cache_file = cdir.join("codex-client-models.cache.json");
        if let Ok(raw) = std::fs::read_to_string(&cache_file) {
            let parsed = extract_models_from_catalog_json(&raw);
            if !parsed.is_empty() {
                add_runtime_source(&mut codex_sources, "Cockpit Tools");
                for (id, disp, eff) in parsed {
                    push_model(
                        &mut codex_by_id,
                        &mut codex_order,
                        &id,
                        Some(&disp),
                        "codex",
                        None,
                        "Cockpit Tools",
                        eff,
                    );
                }
            }
        }
        let local_access_path = cdir.join("codex_local_access.json");
        if let Ok(raw) = std::fs::read_to_string(&local_access_path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                let enabled = val.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                let port = val.get("port").and_then(Value::as_u64).unwrap_or(0);
                if enabled && port > 0 && port <= 65535 {
                    let url = format!("http://127.0.0.1:{port}/v1");
                    if let Some(live_json) = fetch_models_json_with_timeout(&url, None).await {
                        if let Some(arr) = live_json.get("data").and_then(Value::as_array) {
                            add_runtime_source(&mut codex_sources, "Cockpit Tools");
                            for item in arr {
                                if let Some(mid) = item.get("id").and_then(Value::as_str) {
                                    push_model(
                                        &mut codex_by_id,
                                        &mut codex_order,
                                        mid,
                                        None,
                                        "codex",
                                        None,
                                        "Cockpit Local Access",
                                        Vec::new(),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    push_custom_models(&mut codex_by_id, &mut codex_order, "codex", &custom_models);
    let codex_models: Vec<String> = codex_order.clone();
    let codex_details: Vec<WorkflowDiscoveredModelDto> = codex_order
        .iter()
        .filter_map(|id| codex_by_id.get(id).cloned())
        .collect();
    let codex_detected =
        codex_bin.is_some() || codex_cfg_path.is_some() || !codex_models.is_empty();

    // 2. Discover T3 Code (settings.json providerInstances + model-manifest.json + cockpit bindings + enabled codex ECPA models)
    let mut t3_by_id: BTreeMap<String, WorkflowDiscoveredModelDto> = BTreeMap::new();
    let mut t3_order: Vec<String> = Vec::new();
    let mut t3_sources: Vec<String> = Vec::new();
    let mut t3_extra_bins = Vec::new();
    if let Some(ref h) = home {
        t3_extra_bins.push(h.join(".t3/bin/t3"));
        t3_extra_bins.push(h.join(".local/bin/t3"));
    }
    let t3_bin = find_binary_path("WP_T3_BIN", &["t3"], &t3_extra_bins, allow_system);

    let mut t3_enabled_drivers: BTreeMap<String, String> = BTreeMap::new(); // driver -> primary instance_id
    let mut t3_has_settings_instances = false;
    if let Some(ref ud) = t3_userdata {
        if ud.join("t3code_cockpit_bindings.json").is_file() {
            add_runtime_source(&mut t3_sources, "Cockpit Tools");
        }
        if let Ok(settings_raw) = std::fs::read_to_string(ud.join("settings.json")) {
            if let Ok(settings_val) = serde_json::from_str::<Value>(&settings_raw) {
                if let Some(instances) = settings_val
                    .get("providerInstances")
                    .and_then(Value::as_object)
                {
                    t3_has_settings_instances = true;
                    for (inst_id, cfg) in instances {
                        let enabled = cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        let driver = cfg
                            .get("driver")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        if enabled && !driver.is_empty() {
                            t3_enabled_drivers
                                .entry(driver.to_string())
                                .or_insert_with(|| inst_id.clone());
                        }
                    }
                }
            }
        }

        if let Ok(manifest_raw) = std::fs::read_to_string(ud.join("model-manifest.json")) {
            if let Ok(manifest_val) = serde_json::from_str::<Value>(&manifest_raw) {
                let manifest = manifest_val.get("manifest").unwrap_or(&manifest_val);
                let mut manifest_drivers = Vec::new();
                if let Some(curr) = manifest.get("currentModels").and_then(Value::as_object) {
                    for k in curr.keys() {
                        if !manifest_drivers.contains(k) {
                            manifest_drivers.push(k.clone());
                        }
                    }
                }
                if let Some(provs) = manifest.get("providers").and_then(Value::as_object) {
                    for k in provs.keys() {
                        if !manifest_drivers.contains(k) {
                            manifest_drivers.push(k.clone());
                        }
                    }
                }

                let mut added_from_manifest = false;
                for drv in &manifest_drivers {
                    if t3_has_settings_instances && !t3_enabled_drivers.contains_key(drv) {
                        continue;
                    }
                    let inst_id = t3_enabled_drivers
                        .get(drv)
                        .map(String::as_str)
                        .unwrap_or(drv.as_str());
                    let src_label = format!("T3 · {drv}");

                    if let Some(curr_arr) = manifest
                        .get("currentModels")
                        .and_then(|c| c.get(drv))
                        .and_then(Value::as_array)
                    {
                        for m in curr_arr {
                            if let Some(mid) = m.as_str() {
                                added_from_manifest = true;
                                push_model(
                                    &mut t3_by_id,
                                    &mut t3_order,
                                    mid,
                                    None,
                                    drv,
                                    Some(inst_id),
                                    &src_label,
                                    Vec::new(),
                                );
                            }
                        }
                    }
                    if let Some(prov_models) = manifest
                        .get("providers")
                        .and_then(|p| p.get(drv))
                        .and_then(|p| p.get("models"))
                        .and_then(Value::as_array)
                    {
                        for item in prov_models {
                            let mid = item
                                .as_str()
                                .or_else(|| item.get("id").and_then(Value::as_str))
                                .or_else(|| item.get("slug").and_then(Value::as_str));
                            if let Some(mid) = mid {
                                let disp = item
                                    .get("name")
                                    .or_else(|| item.get("displayName"))
                                    .and_then(Value::as_str);
                                added_from_manifest = true;
                                push_model(
                                    &mut t3_by_id,
                                    &mut t3_order,
                                    mid,
                                    disp,
                                    drv,
                                    Some(inst_id),
                                    &src_label,
                                    Vec::new(),
                                );
                            }
                        }
                    }
                }
                if added_from_manifest {
                    add_runtime_source(&mut t3_sources, "T3 Manifest");
                }
            }
        }
    }

    // If T3 has codex driver enabled, also expose local Codex / ECPA / Cockpit models inside T3
    if t3_enabled_drivers.contains_key("codex") {
        let inst_id = t3_enabled_drivers
            .get("codex")
            .map(String::as_str)
            .unwrap_or("codex");
        for m in &codex_details {
            push_model(
                &mut t3_by_id,
                &mut t3_order,
                &m.id,
                Some(&m.display_name),
                "codex",
                Some(inst_id),
                &format!("T3 · {}", m.source_label),
                m.supported_efforts.clone(),
            );
        }
        for s in &codex_sources {
            add_runtime_source(&mut t3_sources, s);
        }
    }
    push_custom_models(&mut t3_by_id, &mut t3_order, "t3", &custom_models);
    let t3_models: Vec<String> = t3_order.clone();
    let t3_details: Vec<WorkflowDiscoveredModelDto> = t3_order
        .iter()
        .filter_map(|id| t3_by_id.get(id).cloned())
        .collect();
    let t3_detected = t3_bin.is_some() || t3_userdata.is_some() || !t3_models.is_empty();

    // 3. Discover Antigravity models (agy binary + ~/.gemini + T3 manifest antigravity + Cockpit accounts)
    let mut ag_by_id: BTreeMap<String, WorkflowDiscoveredModelDto> = BTreeMap::new();
    let mut ag_order: Vec<String> = Vec::new();
    let mut ag_sources: Vec<String> = Vec::new();
    let mut ag_extra_bins = Vec::new();
    if allow_system {
        ag_extra_bins.push(PathBuf::from("/usr/bin/agy"));
        if let Some(ref h) = home {
            ag_extra_bins.push(h.join(".local/bin/agy"));
        }
    }
    let ag_bin = find_binary_path(
        "WP_AGY_BIN",
        &["agy", "antigravity"],
        &ag_extra_bins,
        allow_system,
    );
    if let Some(ref cdir) = cockpit_dir {
        if cdir.join("antigravity_accounts.sqlite").is_file() {
            add_runtime_source(&mut ag_sources, "Cockpit Tools");
        }
    }
    // Pull Antigravity models from T3's model-manifest if present & Antigravity is detected
    let ag_dir_present = roots.gemini_root.as_ref().is_some_and(|g| {
        g.join("antigravity").is_dir()
            || g.join("antigravity-cli").is_dir()
            || g.join("GEMINI.md").is_file()
    });
    if ag_bin.is_some() || ag_dir_present {
        if let Some(ref ud) = t3_userdata {
            if let Ok(manifest_raw) = std::fs::read_to_string(ud.join("model-manifest.json")) {
                if let Ok(manifest_val) = serde_json::from_str::<Value>(&manifest_raw) {
                    let manifest = manifest_val.get("manifest").unwrap_or(&manifest_val);
                    let mut found_ag = false;
                    if let Some(arr) = manifest
                        .get("currentModels")
                        .and_then(|c| c.get("antigravity"))
                        .and_then(Value::as_array)
                    {
                        for m in arr {
                            if let Some(mid) = m.as_str() {
                                found_ag = true;
                                push_model(
                                    &mut ag_by_id,
                                    &mut ag_order,
                                    mid,
                                    None,
                                    "antigravity",
                                    None,
                                    "Antigravity",
                                    Vec::new(),
                                );
                            }
                        }
                    }
                    if let Some(arr) = manifest
                        .get("providers")
                        .and_then(|p| p.get("antigravity"))
                        .and_then(|p| p.get("models"))
                        .and_then(Value::as_array)
                    {
                        for item in arr {
                            let mid = item
                                .as_str()
                                .or_else(|| item.get("id").and_then(Value::as_str))
                                .or_else(|| item.get("slug").and_then(Value::as_str));
                            if let Some(mid) = mid {
                                let disp = item
                                    .get("name")
                                    .or_else(|| item.get("displayName"))
                                    .and_then(Value::as_str);
                                found_ag = true;
                                push_model(
                                    &mut ag_by_id,
                                    &mut ag_order,
                                    mid,
                                    disp,
                                    "antigravity",
                                    None,
                                    "Antigravity",
                                    Vec::new(),
                                );
                            }
                        }
                    }
                    if found_ag {
                        add_runtime_source(&mut ag_sources, "Antigravity ACP");
                    }
                }
            }
        }
    }
    push_custom_models(&mut ag_by_id, &mut ag_order, "antigravity", &custom_models);
    let ag_models: Vec<String> = ag_order.clone();
    let ag_details: Vec<WorkflowDiscoveredModelDto> = ag_order
        .iter()
        .filter_map(|id| ag_by_id.get(id).cloned())
        .collect();
    let ag_detected = ag_bin.is_some() || ag_dir_present || !ag_models.is_empty();

    // 4. Discover Claude Code models (claude binary + settings.json + proxy /v1/models)
    let mut claude_by_id: BTreeMap<String, WorkflowDiscoveredModelDto> = BTreeMap::new();
    let mut claude_order: Vec<String> = Vec::new();
    let mut claude_sources: Vec<String> = Vec::new();
    let mut claude_extra_bins = Vec::new();
    if let Some(ref h) = home {
        claude_extra_bins.push(h.join(".local/bin/claude"));
    }
    let claude_bin = find_binary_path(
        "WP_CLAUDE_BIN",
        &["claude"],
        &claude_extra_bins,
        allow_system,
    );
    let claude_settings_path = roots
        .claude_home
        .as_ref()
        .map(|d| d.join("settings.json"))
        .filter(|p| p.is_file());
    if let Some(ref ch) = roots.claude_home {
        if let Some((ep_opt, default_model)) = extract_claude_endpoint(ch) {
            if let Some(ep) = ep_opt {
                if let Some(live_json) =
                    fetch_models_json_with_timeout(&ep.base_url, ep.bearer_token.as_deref()).await
                {
                    if let Some(arr) = live_json.get("data").and_then(Value::as_array) {
                        add_runtime_source(&mut claude_sources, "Claude Proxy");
                        for item in arr {
                            if let Some(mid) = item.get("id").and_then(Value::as_str) {
                                push_model(
                                    &mut claude_by_id,
                                    &mut claude_order,
                                    mid,
                                    None,
                                    "claudeAgent",
                                    None,
                                    "Claude Proxy",
                                    Vec::new(),
                                );
                            }
                        }
                    }
                }
            }
            if let Some(dm) = default_model {
                push_model(
                    &mut claude_by_id,
                    &mut claude_order,
                    &dm,
                    None,
                    "claudeAgent",
                    None,
                    "Claude 配置",
                    Vec::new(),
                );
            }
        }
    }
    let claude_detected = claude_bin.is_some() || claude_settings_path.is_some();
    if claude_detected && claude_order.is_empty() {
        if let Some(ref ud) = t3_userdata {
            if let Ok(manifest_raw) = std::fs::read_to_string(ud.join("model-manifest.json")) {
                if let Ok(manifest_val) = serde_json::from_str::<Value>(&manifest_raw) {
                    let manifest = manifest_val.get("manifest").unwrap_or(&manifest_val);
                    if let Some(arr) = manifest
                        .get("providers")
                        .and_then(|p| p.get("claudeAgent"))
                        .and_then(|p| p.get("models"))
                        .and_then(Value::as_array)
                    {
                        for item in arr {
                            if let Some(mid) = item
                                .as_str()
                                .or_else(|| item.get("id").and_then(Value::as_str))
                            {
                                push_model(
                                    &mut claude_by_id,
                                    &mut claude_order,
                                    mid,
                                    None,
                                    "claudeAgent",
                                    None,
                                    "Claude Manifest",
                                    Vec::new(),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    push_custom_models(
        &mut claude_by_id,
        &mut claude_order,
        "claude",
        &custom_models,
    );
    let claude_models: Vec<String> = claude_order.clone();
    let claude_details: Vec<WorkflowDiscoveredModelDto> = claude_order
        .iter()
        .filter_map(|id| claude_by_id.get(id).cloned())
        .collect();

    let adapter_by_id: BTreeMap<String, wp_core::client_registry::ResolvedClientAdapter> =
        adapters.into_iter().map(|a| (a.id.clone(), a)).collect();

    let ag_adapter = adapter_by_id.get("antigravity");
    let codex_adapter = adapter_by_id.get("codex");
    let claude_adapter = adapter_by_id.get("claude");
    let t3_adapter = adapter_by_id.get("t3");

    let opt_dir = |p: Option<&PathBuf>| p.map(|pb| strip_verbatim_prefix(pb));

    let mut results = vec![
        WorkflowDiscoveredClientDto {
            client_id: "antigravity".to_string(),
            name: ag_adapter
                .filter(|a| a.is_custom && !a.name.trim().is_empty())
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Antigravity".to_string()),
            kind: "ide_and_cli".to_string(),
            installed: ag_bin.is_some() || ag_dir_present || ag_adapter.is_some_and(|a| a.detected),
            detected: ag_detected || ag_adapter.is_some_and(|a| a.detected),
            binary_path: ag_bin.or_else(|| ag_adapter.and_then(|a| a.binary_path.clone())),
            config_path: ag_adapter
                .and_then(|a| a.rule_file_path.as_ref())
                .map(|p| strip_verbatim_prefix(p))
                .or_else(|| {
                    roots
                        .gemini_root
                        .as_ref()
                        .map(|g| g.join("GEMINI.md").to_string_lossy().into_owned())
                }),
            discovered_models: ag_models,
            model_details: ag_details,
            runtime_sources: ag_sources,
            capabilities: vec![
                "launch_folder".to_string(),
                "rule_sync".to_string(),
                "mcp_sync".to_string(),
                "prompt_copy".to_string(),
            ],
            rule_sync_supported: true,
            mcp_sync_supported: true,
            removable: false,
            note: None,
            skills_dir: ag_adapter.and_then(|a| opt_dir(a.skills_dir.as_ref())),
            sessions_dir: ag_adapter.and_then(|a| opt_dir(a.sessions_dir.as_ref())),
            override_builtin_id: ag_adapter.and_then(|a| a.override_builtin_id.clone()),
            is_custom: ag_adapter.is_some_and(|a| a.is_custom),
            supports_local_sessions: true,
            path_exists: ag_adapter.is_some_and(|a| a.inspected_paths.iter().any(|p| p.exists())),
        },
        WorkflowDiscoveredClientDto {
            client_id: "codex".to_string(),
            name: codex_adapter
                .filter(|a| a.is_custom && !a.name.trim().is_empty())
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Codex".to_string()),
            kind: "cli".to_string(),
            installed: codex_bin.is_some() || codex_adapter.is_some_and(|a| a.detected),
            detected: codex_detected || codex_adapter.is_some_and(|a| a.detected),
            binary_path: codex_bin.or_else(|| codex_adapter.and_then(|a| a.binary_path.clone())),
            config_path: codex_adapter
                .filter(|a| a.is_custom)
                .and_then(|a| a.rule_file_path.as_ref())
                .map(|p| strip_verbatim_prefix(p))
                .or_else(|| {
                    roots
                        .codex_home
                        .as_ref()
                        .map(|c| c.join("config.toml").to_string_lossy().into_owned())
                }),
            discovered_models: codex_models,
            model_details: codex_details,
            runtime_sources: codex_sources,
            capabilities: vec![
                "cli".to_string(),
                "cli_launch".to_string(),
                "rule_sync".to_string(),
                "mcp_sync".to_string(),
                "reasoning".to_string(),
                "prompt_copy".to_string(),
            ],
            rule_sync_supported: true,
            mcp_sync_supported: true,
            removable: false,
            note: None,
            skills_dir: codex_adapter.and_then(|a| opt_dir(a.skills_dir.as_ref())),
            sessions_dir: codex_adapter.and_then(|a| opt_dir(a.sessions_dir.as_ref())),
            override_builtin_id: codex_adapter.and_then(|a| a.override_builtin_id.clone()),
            is_custom: codex_adapter.is_some_and(|a| a.is_custom),
            supports_local_sessions: true,
            path_exists: codex_adapter
                .is_some_and(|a| a.inspected_paths.iter().any(|p| p.exists())),
        },
        WorkflowDiscoveredClientDto {
            client_id: "claude".to_string(),
            name: claude_adapter
                .filter(|a| a.is_custom && !a.name.trim().is_empty())
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Claude Code".to_string()),
            kind: "cli".to_string(),
            installed: claude_bin.is_some() || claude_adapter.is_some_and(|a| a.detected),
            detected: claude_detected
                || !claude_models.is_empty()
                || claude_adapter.is_some_and(|a| a.detected),
            binary_path: claude_bin.or_else(|| claude_adapter.and_then(|a| a.binary_path.clone())),
            config_path: claude_adapter
                .filter(|a| a.is_custom)
                .and_then(|a| a.rule_file_path.as_ref())
                .map(|p| strip_verbatim_prefix(p))
                .or_else(|| {
                    roots
                        .claude_home
                        .as_ref()
                        .map(|c| c.join("settings.json").to_string_lossy().into_owned())
                }),
            discovered_models: claude_models,
            model_details: claude_details,
            runtime_sources: claude_sources,
            capabilities: vec![
                "cli".to_string(),
                "cli_launch".to_string(),
                "rule_sync".to_string(),
                "mcp_sync".to_string(),
                "reasoning".to_string(),
                "prompt_copy".to_string(),
            ],
            rule_sync_supported: true,
            mcp_sync_supported: true,
            removable: false,
            note: None,
            skills_dir: claude_adapter.and_then(|a| opt_dir(a.skills_dir.as_ref())),
            sessions_dir: claude_adapter.and_then(|a| opt_dir(a.sessions_dir.as_ref())),
            override_builtin_id: claude_adapter.and_then(|a| a.override_builtin_id.clone()),
            is_custom: claude_adapter.is_some_and(|a| a.is_custom),
            supports_local_sessions: true,
            path_exists: claude_adapter
                .is_some_and(|a| a.inspected_paths.iter().any(|p| p.exists())),
        },
        WorkflowDiscoveredClientDto {
            client_id: "t3".to_string(),
            name: t3_adapter
                .filter(|a| a.is_custom && !a.name.trim().is_empty())
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "T3".to_string()),
            kind: "ide_and_cli".to_string(),
            installed: t3_bin.is_some()
                || t3_userdata.is_some()
                || t3_adapter.is_some_and(|a| a.detected),
            detected: t3_detected || t3_adapter.is_some_and(|a| a.detected),
            binary_path: t3_bin.or_else(|| t3_adapter.and_then(|a| a.binary_path.clone())),
            config_path: t3_adapter
                .filter(|a| a.is_custom)
                .and_then(|a| a.rule_file_path.as_ref())
                .map(|p| strip_verbatim_prefix(p))
                .or_else(|| {
                    t3_userdata
                        .as_ref()
                        .map(|u| u.join("settings.json").to_string_lossy().into_owned())
                }),
            discovered_models: t3_models,
            model_details: t3_details,
            runtime_sources: t3_sources,
            capabilities: vec![
                "rule_sync".to_string(),
                "subagent_delegate".to_string(),
                "prompt_copy".to_string(),
            ],
            rule_sync_supported: true,
            mcp_sync_supported: false,
            removable: false,
            note: None,
            skills_dir: t3_adapter.and_then(|a| opt_dir(a.skills_dir.as_ref())),
            sessions_dir: t3_adapter.and_then(|a| opt_dir(a.sessions_dir.as_ref())),
            override_builtin_id: t3_adapter.and_then(|a| a.override_builtin_id.clone()),
            is_custom: t3_adapter.is_some_and(|a| a.is_custom),
            supports_local_sessions: true,
            path_exists: t3_adapter.is_some_and(|a| a.inspected_paths.iter().any(|p| p.exists())),
        },
    ];

    // Extended built-in clients (ChatGPT, Cursor, Windsurf, OpenCode, Gemini CLI, Copilot, Zed, Cline, Aider, Goose)
    for meta in wp_core::client_registry::BUILTIN_CLIENT_CATALOG {
        if meta.is_primary {
            continue;
        }
        let Some(adapter) = adapter_by_id.get(meta.id) else {
            continue;
        };
        let mut c_by_id = BTreeMap::new();
        let mut c_order = Vec::new();
        push_custom_models(&mut c_by_id, &mut c_order, meta.id, &custom_models);
        let c_details: Vec<WorkflowDiscoveredModelDto> = c_order
            .iter()
            .filter_map(|id| c_by_id.get(id).cloned())
            .collect();
        let has_rule = adapter.rule_file_path.is_some();
        let has_skills = adapter.skills_dir.is_some();
        let has_mcp = adapter.mcp_config_path.is_some();
        let has_bin = adapter.binary_path.is_some();
        let mut caps = vec!["prompt_copy".to_string()];
        if has_bin || !adapter.cli_command.trim().is_empty() {
            caps.push("cli".to_string());
        }
        if has_rule || has_skills {
            caps.push("rule_sync".to_string());
        }
        if has_mcp {
            caps.push("mcp_sync".to_string());
        }
        let path_exists = adapter.inspected_paths.iter().any(|p| p.exists());
        results.push(WorkflowDiscoveredClientDto {
            client_id: adapter.id.clone(),
            name: adapter.name.clone(),
            kind: "extended".to_string(),
            installed: adapter.detected || has_bin,
            detected: adapter.detected,
            binary_path: adapter.binary_path.clone(),
            config_path: opt_dir(adapter.rule_file_path.as_ref())
                .or_else(|| opt_dir(adapter.mcp_config_path.as_ref()))
                .or_else(|| opt_dir(adapter.skills_dir.as_ref())),
            discovered_models: c_order,
            model_details: c_details,
            runtime_sources: if adapter.is_custom {
                vec!["Extended (Custom Path)".to_string()]
            } else {
                vec!["Extended Built-in".to_string()]
            },
            capabilities: caps,
            rule_sync_supported: has_rule || has_skills || has_mcp,
            mcp_sync_supported: has_mcp,
            removable: false,
            note: adapter
                .explicit_custom_entry
                .as_ref()
                .and_then(|c| (!c.description.trim().is_empty()).then_some(c.description.clone())),
            skills_dir: opt_dir(adapter.skills_dir.as_ref()),
            sessions_dir: opt_dir(adapter.sessions_dir.as_ref()),
            override_builtin_id: adapter.override_builtin_id.clone(),
            is_custom: adapter.is_custom,
            supports_local_sessions: adapter.supports_local_sessions,
            path_exists,
        });
    }

    let mut reserved: HashSet<String> = ["gemini", "cindy", "cindy_global", "manual"]
        .into_iter()
        .map(str::to_string)
        .collect();
    for meta in wp_core::client_registry::BUILTIN_CLIENT_CATALOG {
        reserved.insert(meta.id.to_string());
    }

    for custom in custom_clients {
        if custom
            .override_builtin_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            continue;
        }
        let cid = custom.id.trim().to_string();
        if cid.is_empty() || reserved.contains(&cid.to_ascii_lowercase()) {
            continue;
        }
        let mut c_by_id = BTreeMap::new();
        let mut c_order = Vec::new();
        push_custom_models(&mut c_by_id, &mut c_order, &cid, &custom_models);
        let c_details: Vec<WorkflowDiscoveredModelDto> = c_order
            .iter()
            .filter_map(|id| c_by_id.get(id).cloned())
            .collect();
        let has_rule = !custom.rule_file_path.trim().is_empty();
        let has_skills = !custom.skills_dir.trim().is_empty();
        let has_sessions = !custom.sessions_dir.trim().is_empty();
        let has_mcp = custom
            .mcp_config_path
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let has_cli = !custom.cli_command.trim().is_empty();
        let mut caps = vec!["prompt_copy".to_string()];
        if has_cli {
            caps.push("cli".to_string());
            caps.push("cli_launch".to_string());
        }
        if has_rule || has_skills {
            caps.push("rule_sync".to_string());
        }
        if has_mcp {
            caps.push("mcp_sync".to_string());
        }
        let path_exists = wp_core::client_registry::expand_user_path(
            &custom.sessions_dir,
            roots.use_system_defaults,
        )
        .is_some_and(|p| p.exists())
            || wp_core::client_registry::expand_user_path(
                &custom.rule_file_path,
                roots.use_system_defaults,
            )
            .is_some_and(|p| p.exists())
            || wp_core::client_registry::expand_user_path(
                &custom.skills_dir,
                roots.use_system_defaults,
            )
            .is_some_and(|p| p.exists());

        results.push(WorkflowDiscoveredClientDto {
            client_id: cid.clone(),
            name: if custom.name.trim().is_empty() {
                cid
            } else {
                custom.name
            },
            kind: "custom".to_string(),
            installed: path_exists || has_cli,
            detected: true,
            binary_path: (!custom.cli_command.trim().is_empty()).then_some(custom.cli_command),
            config_path: (!custom.rule_file_path.trim().is_empty())
                .then_some(custom.rule_file_path)
                .or(custom.mcp_config_path)
                .or_else(|| has_skills.then_some(custom.skills_dir.clone())),
            discovered_models: c_order,
            model_details: c_details,
            runtime_sources: vec!["Custom Client".to_string()],
            capabilities: caps,
            rule_sync_supported: has_rule || has_skills || has_mcp,
            mcp_sync_supported: has_mcp,
            removable: true,
            note: (!custom.description.trim().is_empty()).then_some(custom.description),
            skills_dir: has_skills.then_some(custom.skills_dir),
            sessions_dir: has_sessions.then_some(custom.sessions_dir),
            override_builtin_id: None,
            is_custom: true,
            supports_local_sessions: has_sessions,
            path_exists,
        });
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use wp_core::config::ClientRootsConfig;
    use wp_core::WpCore;

    #[tokio::test]
    async fn gemini_cli_not_marked_installed_from_shared_gemini_dir_alone() {
        let tmp = TempDir::new().unwrap();
        let gemini_dir = tmp.path().join(".gemini");
        std::fs::create_dir_all(gemini_dir.join("config")).unwrap();

        let roots = ClientRootsConfig {
            use_system_defaults: false,
            gemini_root: Some(gemini_dir.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        };
        let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
        let state = AppState::new(core, None, true);
        let clients = discover_workflow_clients(&state).await.unwrap();
        if let Some(gcli) = clients.iter().find(|c| c.client_id == "gemini_cli") {
            assert!(
                !gcli.installed,
                "gemini_cli must not be marked installed without detected flag or binary"
            );
        }
    }
}
