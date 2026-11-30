use super::{
    auth_dir_path_for_core, build_http_client_with_proxy, configure_background_command,
    core_base_dir, effective_agent_api_key, managed_core_loopback_origin, managed_core_tls_enabled,
    GuiConfigFile, GuiConfigState, APP_USER_AGENT,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{Emitter, Manager};
use tokio_util::sync::CancellationToken;

fn next_advisor_id(prefix: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{nanos}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

const REGISTRY_FILE_NAME: &str = "advisor_imported_clients.json";
const MAX_STREAM_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct AdvisorClientState {
    active_streams: Mutex<HashMap<String, CancellationToken>>,
}

impl AdvisorClientState {
    pub(crate) fn shutdown(&self) {
        if let Ok(mut guard) = self.active_streams.lock() {
            for (_, token) in guard.drain() {
                token.cancel();
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportedClientRecord {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) file_path: String,
    pub(crate) format: String,
    pub(crate) detected_protocol: String,
    pub(crate) created_at: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdvisorBackendDto {
    pub(crate) id: String,
    pub(crate) source_kind: String, // "ecpa_kernel" | "ecpa_oauth" | "acp_account" | "local_file"
    pub(crate) label: String,
    pub(crate) detail: String,
    pub(crate) protocol: String,
    pub(crate) models: Vec<String>,
    pub(crate) available: bool,
    pub(crate) removable: bool,
    pub(crate) note: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdvisorTestResultDto {
    pub(crate) ok: bool,
    pub(crate) latency_ms: u64,
    pub(crate) message: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdvisorChatMessageInput {
    pub(crate) role: String,
    pub(crate) content: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdvisorStreamRequest {
    pub(crate) backend_id: String,
    pub(crate) model_id: String,
    pub(crate) system_prompt: String,
    pub(crate) messages: Vec<AdvisorChatMessageInput>,
    #[serde(default)]
    pub(crate) max_tokens: Option<u32>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AdvisorStreamEventPayload {
    stream_id: String,
    kind: String, // "delta" | "done" | "error"
    text: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedLocalClient {
    pub(crate) label: String,
    pub(crate) format: String,
    pub(crate) protocol: String,
    pub(crate) base_url: String,
    pub(crate) api_key: Option<String>,
    pub(crate) models: Vec<String>,
}

fn registry_path() -> Result<PathBuf, String> {
    Ok(core_base_dir()?.join(REGISTRY_FILE_NAME))
}

fn load_imported_clients_from(path: &Path) -> Vec<ImportedClientRecord> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_imported_clients_to(path: &Path, items: &[ImportedClientRecord]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create advisor dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(items)
        .map_err(|e| format!("Failed to serialize advisor registry: {e}"))?;
    fs::write(path, json).map_err(|e| format!("Failed to write advisor registry: {e}"))
}

fn normalize_base_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

fn read_non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn resolve_env_placeholder(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(var_name) = trimmed
        .strip_prefix("${")
        .and_then(|s| s.strip_suffix('}'))
        .or_else(|| trimmed.strip_prefix('$'))
    {
        return std::env::var(var_name.trim())
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
    }
    Some(trimmed.to_string())
}

pub(crate) fn parse_local_client_config(
    path: &Path,
    label_override: Option<&str>,
) -> Result<ParsedLocalClient, String> {
    if !path.is_file() {
        return Err(format!("Config file does not exist: {}", path.display()));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if ext != "toml" && ext != "json" {
        return Err("Only .toml and .json client configuration files are supported".to_string());
    }
    // Strictly read-only inspection of the user's client configuration file.
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read config file '{}': {e}", path.display()))?;
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let fallback_label = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("local-client")
        .to_string();
    let label = label_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(fallback_label);

    if ext == "toml" {
        let toml_val: toml::Value = toml::from_str(stripped)
            .map_err(|e| format!("Invalid TOML in '{}': {e}", path.display()))?;
        let json_val = serde_json::to_value(&toml_val)
            .map_err(|e| format!("Failed to normalize TOML value: {e}"))?;
        parse_normalized_client_value(&json_val, &label, "toml")
    } else {
        let json_val: Value = serde_json::from_str(stripped)
            .map_err(|e| format!("Invalid JSON in '{}': {e}", path.display()))?;
        parse_normalized_client_value(&json_val, &label, "json")
    }
}

fn push_unique_model(models: &mut Vec<String>, seen: &mut HashSet<String>, m: &str) {
    let clean = m.trim();
    if !clean.is_empty() && seen.insert(clean.to_string()) {
        models.push(clean.to_string());
    }
}

fn parse_normalized_client_value(
    val: &Value,
    label: &str,
    format: &str,
) -> Result<ParsedLocalClient, String> {
    let mut models = Vec::new();
    let mut seen = HashSet::new();

    if let Some(m) = read_non_empty_str(val.get("model")) {
        push_unique_model(&mut models, &mut seen, &m);
    }
    if let Some(arr) = val.get("models").and_then(Value::as_array) {
        for item in arr {
            if let Some(m) = item.as_str() {
                push_unique_model(&mut models, &mut seen, m);
            } else if let Some(m) = item.get("id").and_then(Value::as_str) {
                push_unique_model(&mut models, &mut seen, m);
            }
        }
    }

    // 1. Codex config.toml style: model_provider + [model_providers.<key>]
    if let Some(providers) = val.get("model_providers").and_then(Value::as_object) {
        let active_key = read_non_empty_str(val.get("model_provider"));
        let chosen = active_key
            .as_deref()
            .and_then(|k| providers.get(k))
            .or_else(|| providers.values().next());
        if let Some(prov) = chosen {
            if let Some(base) = read_non_empty_str(prov.get("base_url")) {
                let wire = read_non_empty_str(prov.get("wire_api"))
                    .unwrap_or_else(|| "responses".to_string())
                    .to_ascii_lowercase();
                let protocol = if wire.contains("chat") {
                    "openai-chat"
                } else if wire.contains("anthropic") || wire.contains("claude") {
                    "anthropic"
                } else {
                    "openai-responses"
                };
                let api_key = read_non_empty_str(prov.get("experimental_bearer_token"))
                    .or_else(|| read_non_empty_str(prov.get("api_key")))
                    .or_else(|| {
                        read_non_empty_str(prov.get("env_key")).and_then(|k| std::env::var(k).ok())
                    })
                    .and_then(|s| resolve_env_placeholder(&s));
                if models.is_empty() {
                    push_unique_model(&mut models, &mut seen, "gpt-5.4");
                }
                return Ok(ParsedLocalClient {
                    label: label.to_string(),
                    format: format.to_string(),
                    protocol: protocol.to_string(),
                    base_url: normalize_base_url(&base),
                    api_key,
                    models,
                });
            }
        }
    }

    // 2. Claude settings.json style: { env: { ANTHROPIC_BASE_URL, ANTHROPIC_AUTH_TOKEN, ... }, model }
    if let Some(env_obj) = val.get("env").and_then(Value::as_object) {
        for key in [
            "ANTHROPIC_MODEL",
            "ANTHROPIC_DEFAULT_OPUS_MODEL",
            "ANTHROPIC_DEFAULT_SONNET_MODEL",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL",
        ] {
            if let Some(m) = read_non_empty_str(env_obj.get(key)) {
                push_unique_model(&mut models, &mut seen, &m);
            }
        }
        let ant_base = read_non_empty_str(env_obj.get("ANTHROPIC_BASE_URL"));
        let oai_base = read_non_empty_str(env_obj.get("OPENAI_BASE_URL"))
            .or_else(|| read_non_empty_str(env_obj.get("OPENAI_API_BASE")));
        if let Some(base) = ant_base.or(oai_base.clone()) {
            let is_oai = oai_base.is_some()
                && read_non_empty_str(env_obj.get("ANTHROPIC_BASE_URL")).is_none();
            let api_key = read_non_empty_str(env_obj.get("ANTHROPIC_AUTH_TOKEN"))
                .or_else(|| read_non_empty_str(env_obj.get("ANTHROPIC_API_KEY")))
                .or_else(|| read_non_empty_str(env_obj.get("OPENAI_API_KEY")))
                .and_then(|s| resolve_env_placeholder(&s));
            if models.is_empty() {
                push_unique_model(
                    &mut models,
                    &mut seen,
                    if is_oai {
                        "gpt-5.4"
                    } else {
                        "claude-sonnet-4-6"
                    },
                );
            }
            return Ok(ParsedLocalClient {
                label: label.to_string(),
                format: format.to_string(),
                protocol: if is_oai {
                    "openai-chat".to_string()
                } else {
                    "anthropic".to_string()
                },
                base_url: normalize_base_url(&base),
                api_key,
                models,
            });
        }
    }

    // 3. Generic JSON/TOML { base_url / endpoint / url, api_key / token, protocol, model / models }
    let base_url = read_non_empty_str(val.get("base_url"))
        .or_else(|| read_non_empty_str(val.get("baseUrl")))
        .or_else(|| read_non_empty_str(val.get("endpoint")))
        .or_else(|| read_non_empty_str(val.get("url")))
        .ok_or_else(|| "Client config is missing base_url / endpoint".to_string())?;
    let protocol = read_non_empty_str(val.get("protocol"))
        .map(|p| p.to_ascii_lowercase())
        .unwrap_or_else(|| {
            if base_url.to_ascii_lowercase().contains("anthropic") {
                "anthropic".to_string()
            } else if base_url.to_ascii_lowercase().contains("gemini") {
                "gemini".to_string()
            } else {
                "openai-chat".to_string()
            }
        });
    let api_key = read_non_empty_str(val.get("api_key"))
        .or_else(|| read_non_empty_str(val.get("apiKey")))
        .or_else(|| read_non_empty_str(val.get("token")))
        .or_else(|| read_non_empty_str(val.get("auth_token")))
        .and_then(|s| resolve_env_placeholder(&s));
    if models.is_empty() {
        push_unique_model(&mut models, &mut seen, "default");
    }
    Ok(ParsedLocalClient {
        label: label.to_string(),
        format: format.to_string(),
        protocol,
        base_url: normalize_base_url(&base_url),
        api_key,
        models,
    })
}

fn core_reqwest_client(
    config: &GuiConfigFile,
    timeout_secs: u64,
) -> Result<reqwest::Client, String> {
    let tls_enabled =
        crate::remote_cpa::AGENT_ORIGIN.try_with(|_| ()).is_err() && managed_core_tls_enabled();
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(timeout_secs))
        .danger_accept_invalid_certs(tls_enabled)
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {e}"))
}

fn upstream_reqwest_client(
    config: &GuiConfigFile,
    base_url: &str,
    timeout_secs: u64,
) -> Result<reqwest::Client, String> {
    let is_loopback = reqwest::Url::parse(base_url)
        .ok()
        .and_then(|u| u.host_str().map(super::is_loopback_host))
        .unwrap_or(false);
    let builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(timeout_secs));
    if is_loopback
        || config.proxy_url.trim().is_empty()
        || config.proxy_url.trim().eq_ignore_ascii_case("direct")
    {
        builder
            .no_proxy()
            .build()
            .map_err(|e| format!("Failed to create HTTP client: {e}"))
    } else {
        build_http_client_with_proxy(builder, &config.proxy_url, "Failed to create HTTP client")
    }
}

async fn fetch_ecpa_kernel_models(config: &GuiConfigFile) -> Vec<String> {
    if config.port == 0 {
        return Vec::new();
    }
    let Ok(client) = core_reqwest_client(config, 4) else {
        return Vec::new();
    };
    let origin = managed_core_loopback_origin(config.port);
    let api_key = effective_agent_api_key(config);
    let Ok(resp) = client
        .get(format!("{origin}/v1/models"))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {api_key}"))
        .header(reqwest::header::USER_AGENT, APP_USER_AGENT)
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(val) = resp.json::<Value>().await else {
        return Vec::new();
    };
    extract_model_ids_from_json(&val)
}

fn extract_model_ids_from_json(val: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let entries = val
        .as_array()
        .or_else(|| val.get("data").and_then(Value::as_array))
        .or_else(|| val.get("models").and_then(Value::as_array));
    if let Some(arr) = entries {
        for item in arr {
            let name = item
                .as_str()
                .or_else(|| item.get("id").and_then(Value::as_str))
                .or_else(|| item.get("name").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(m) = name {
                if seen.insert(m.to_string()) {
                    out.push(m.to_string());
                }
            }
        }
    }
    out
}

fn enumerate_oauth_auth_files(config: &GuiConfigFile) -> Vec<(String, String, String)> {
    let Ok(install_dir) = super::core_install_dir() else {
        return Vec::new();
    };
    let Ok(auth_dir) = auth_dir_path_for_core(&config.auth_dir, &install_dir) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&auth_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() || p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(fname) = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToOwned::to_owned)
        else {
            continue;
        };
        let provider = fs::read_to_string(&p)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|v| {
                read_non_empty_str(v.get("type")).or_else(|| read_non_empty_str(v.get("provider")))
            })
            .unwrap_or_else(|| "oauth".to_string());
        out.push((fname.clone(), provider, fname));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[tauri::command]
pub(crate) async fn advisor_list_backends(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    acp_state: tauri::State<'_, super::acp::AcpState>,
) -> Result<Vec<AdvisorBackendDto>, String> {
    let config = gui_config_state.snapshot()?;
    let kernel_models = fetch_ecpa_kernel_models(&config).await;
    let kernel_avail = !kernel_models.is_empty() && config.port > 0;

    let mut backends = Vec::new();
    backends.push(AdvisorBackendDto {
        id: "ecpa_kernel".to_string(),
        source_kind: "ecpa_kernel".to_string(),
        label: "ECPA Kernel".to_string(),
        detail: format!("127.0.0.1:{}", config.port),
        protocol: "openai-chat".to_string(),
        models: if kernel_models.is_empty() {
            vec!["gpt-5.4".to_string(), "claude-sonnet-4-6".to_string()]
        } else {
            kernel_models.clone()
        },
        available: kernel_avail,
        removable: false,
        note: if kernel_avail {
            None
        } else {
            Some("Start ECPA kernel to fetch live models".to_string())
        },
    });

    // Enumerate ECPA OAuth auth files (read-only metadata only)
    for (fname, provider, label) in enumerate_oauth_auth_files(&config) {
        backends.push(AdvisorBackendDto {
            id: format!("ecpa_oauth:{fname}"),
            source_kind: "ecpa_oauth".to_string(),
            label: format!("OAuth · {provider}"),
            detail: label,
            protocol: "openai-chat".to_string(),
            models: if kernel_models.is_empty() {
                vec!["gpt-5.4".to_string(), "claude-sonnet-4-6".to_string()]
            } else {
                kernel_models.clone()
            },
            available: kernel_avail,
            removable: false,
            note: Some(format!("Auth file: {fname}")),
        });
    }

    // Enumerate ACP accounts
    if let Ok(acp_status) = super::acp::get_acp_status(app, acp_state) {
        let acp_models: Vec<String> = acp_status.models.iter().map(|m| m.id.clone()).collect();
        for acct in &acp_status.accounts {
            let mut models = acp_models.clone();
            if models.is_empty() && !acp_status.selected_model.trim().is_empty() {
                models.push(acp_status.selected_model.clone());
            }
            if models.is_empty() {
                models.push("default".to_string());
            }
            let avail = acp_status.upstream_enabled && acp_status.upstream_url.is_some();
            backends.push(AdvisorBackendDto {
                id: format!("acp:{}", acct.id),
                source_kind: "acp_account".to_string(),
                label: format!("ACP · {}", acct.label),
                detail: acct.email.clone().unwrap_or_else(|| acct.id.clone()),
                protocol: "openai-chat".to_string(),
                models,
                available: avail,
                removable: false,
                note: if avail {
                    None
                } else {
                    Some("Enable ACP upstream bridge in ECPA to stream".to_string())
                },
            });
        }
    }

    // Enumerate user-imported local client files (read-only)
    if let Ok(reg_path) = registry_path() {
        for rec in load_imported_clients_from(&reg_path) {
            let parsed = parse_local_client_config(Path::new(&rec.file_path), Some(&rec.label));
            match parsed {
                Ok(p) => backends.push(AdvisorBackendDto {
                    id: format!("local:{}", rec.id),
                    source_kind: "local_file".to_string(),
                    label: p.label,
                    detail: rec.file_path,
                    protocol: p.protocol,
                    models: p.models,
                    available: true,
                    removable: true,
                    note: None,
                }),
                Err(err) => backends.push(AdvisorBackendDto {
                    id: format!("local:{}", rec.id),
                    source_kind: "local_file".to_string(),
                    label: rec.label,
                    detail: rec.file_path,
                    protocol: rec.detected_protocol,
                    models: vec!["default".to_string()],
                    available: false,
                    removable: true,
                    note: Some(err),
                }),
            }
        }
    }

    Ok(backends)
}

pub(crate) fn import_client_file_at(
    registry_file: &Path,
    config_file: &Path,
    label: Option<String>,
) -> Result<AdvisorBackendDto, String> {
    let parsed = parse_local_client_config(config_file, label.as_deref())?;
    let canon = fs::canonicalize(config_file)
        .unwrap_or_else(|_| config_file.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let display_path = canon.strip_prefix(r"\\?\").unwrap_or(&canon).to_string();

    let mut records = load_imported_clients_from(registry_file);
    records.retain(|r| !r.file_path.eq_ignore_ascii_case(&display_path));
    let id = next_advisor_id("local");
    records.push(ImportedClientRecord {
        id: id.clone(),
        label: parsed.label.clone(),
        file_path: display_path.clone(),
        format: parsed.format,
        detected_protocol: parsed.protocol.clone(),
        created_at: chrono::Utc::now().to_rfc3339(),
    });
    save_imported_clients_to(registry_file, &records)?;

    Ok(AdvisorBackendDto {
        id: format!("local:{id}"),
        source_kind: "local_file".to_string(),
        label: parsed.label,
        detail: display_path,
        protocol: parsed.protocol,
        models: parsed.models,
        available: true,
        removable: true,
        note: None,
    })
}

pub(crate) fn remove_client_file_from(
    registry_file: &Path,
    backend_id: &str,
) -> Result<(), String> {
    let clean_id = backend_id.strip_prefix("local:").unwrap_or(backend_id);
    let mut records = load_imported_clients_from(registry_file);
    let before = records.len();
    records.retain(|r| r.id != clean_id);
    if records.len() == before {
        return Err(format!("Imported client '{backend_id}' not found"));
    }
    save_imported_clients_to(registry_file, &records)
}

#[tauri::command]
pub(crate) async fn advisor_import_client_file(
    path: String,
    label: Option<String>,
) -> Result<AdvisorBackendDto, String> {
    let reg = registry_path()?;
    import_client_file_at(&reg, Path::new(path.trim()), label)
}

#[tauri::command]
pub(crate) async fn advisor_remove_client_file(id: String) -> Result<(), String> {
    let reg = registry_path()?;
    remove_client_file_from(&reg, &id)
}

enum ResolvedTarget {
    OpenAiChat {
        url: String,
        api_key: Option<String>,
        extra_headers: Vec<(String, String)>,
        use_core_client: bool,
    },
    OpenAiResponses {
        url: String,
        api_key: Option<String>,
        use_core_client: bool,
    },
    Anthropic {
        url: String,
        api_key: Option<String>,
    },
    Gemini {
        base_url: String,
        api_key: Option<String>,
    },
}

fn resolve_backend_target(
    app: &tauri::AppHandle,
    config: &GuiConfigFile,
    backend_id: &str,
) -> Result<ResolvedTarget, String> {
    if backend_id == "ecpa_kernel" {
        if config.port == 0 {
            return Err("ECPA kernel port is not configured".to_string());
        }
        let origin = managed_core_loopback_origin(config.port);
        return Ok(ResolvedTarget::OpenAiChat {
            url: format!("{origin}/v1/chat/completions"),
            api_key: Some(effective_agent_api_key(config).to_string()),
            extra_headers: Vec::new(),
            use_core_client: true,
        });
    }
    if let Some(auth_file) = backend_id.strip_prefix("ecpa_oauth:") {
        if config.port == 0 {
            return Err("ECPA kernel port is not configured".to_string());
        }
        let origin = managed_core_loopback_origin(config.port);
        return Ok(ResolvedTarget::OpenAiChat {
            url: format!("{origin}/v1/chat/completions"),
            api_key: Some(effective_agent_api_key(config).to_string()),
            extra_headers: vec![("X-CPA-Auth-Index".to_string(), auth_file.to_string())],
            use_core_client: true,
        });
    }
    if let Some(acp_id) = backend_id.strip_prefix("acp:") {
        let acp_state = app.state::<super::acp::AcpState>();
        let status = super::acp::get_acp_status(app.clone(), acp_state)?;
        let upstream = status
            .upstream_url
            .filter(|u| !u.trim().is_empty())
            .ok_or_else(|| "ACP upstream bridge is not running".to_string())?;
        return Ok(ResolvedTarget::OpenAiChat {
            url: format!("{}/v1/chat/completions", normalize_base_url(&upstream)),
            api_key: Some(effective_agent_api_key(config).to_string()),
            extra_headers: vec![("X-ACP-Account".to_string(), acp_id.to_string())],
            use_core_client: true,
        });
    }
    if let Some(local_id) = backend_id.strip_prefix("local:") {
        let reg = registry_path()?;
        let rec = load_imported_clients_from(&reg)
            .into_iter()
            .find(|r| r.id == local_id)
            .ok_or_else(|| format!("Imported client '{local_id}' not found"))?;
        let parsed = parse_local_client_config(Path::new(&rec.file_path), Some(&rec.label))?;
        let base = normalize_base_url(&parsed.base_url);
        return match parsed.protocol.as_str() {
            "anthropic" => {
                let url = if base.ends_with("/v1/messages") {
                    base
                } else if base.ends_with("/v1") {
                    format!("{base}/messages")
                } else {
                    format!("{base}/v1/messages")
                };
                Ok(ResolvedTarget::Anthropic {
                    url,
                    api_key: parsed.api_key,
                })
            }
            "openai-responses" => {
                let url = if base.ends_with("/responses") {
                    base
                } else if base.ends_with("/v1") {
                    format!("{base}/responses")
                } else {
                    format!("{base}/v1/responses")
                };
                Ok(ResolvedTarget::OpenAiResponses {
                    url,
                    api_key: parsed.api_key,
                    use_core_client: false,
                })
            }
            "gemini" => Ok(ResolvedTarget::Gemini {
                base_url: base,
                api_key: parsed.api_key,
            }),
            _ => {
                let url = if base.ends_with("/chat/completions") {
                    base
                } else if base.ends_with("/v1") {
                    format!("{base}/chat/completions")
                } else {
                    format!("{base}/v1/chat/completions")
                };
                Ok(ResolvedTarget::OpenAiChat {
                    url,
                    api_key: parsed.api_key,
                    extra_headers: Vec::new(),
                    use_core_client: false,
                })
            }
        };
    }

    Err(format!("Unknown advisor backend '{backend_id}'"))
}

fn build_chat_request(
    target: &ResolvedTarget,
    config: &GuiConfigFile,
    model_id: &str,
    system_prompt: &str,
    messages: &[AdvisorChatMessageInput],
    max_tokens: u32,
    stream: bool,
    timeout_secs: u64,
) -> Result<reqwest::RequestBuilder, String> {
    match target {
        ResolvedTarget::OpenAiChat {
            url,
            api_key,
            extra_headers,
            use_core_client,
        } => {
            let client = if *use_core_client {
                core_reqwest_client(config, timeout_secs)?
            } else {
                upstream_reqwest_client(config, url, timeout_secs)?
            };
            let mut msg_list = Vec::with_capacity(messages.len() + 1);
            if !system_prompt.trim().is_empty() {
                msg_list.push(serde_json::json!({ "role": "system", "content": system_prompt }));
            }
            for m in messages {
                msg_list.push(serde_json::json!({ "role": m.role, "content": m.content }));
            }
            let body = serde_json::json!({
                "model": model_id,
                "messages": msg_list,
                "max_tokens": max_tokens,
                "stream": stream
            });
            let mut rb = client
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::USER_AGENT, APP_USER_AGENT);
            if stream {
                rb = rb.header(reqwest::header::ACCEPT, "text/event-stream");
            }
            if let Some(ref k) = api_key {
                rb = rb.header(reqwest::header::AUTHORIZATION, format!("Bearer {k}"));
            }
            for (hk, hv) in extra_headers {
                rb = rb.header(hk.as_str(), hv.as_str());
            }
            Ok(rb.json(&body))
        }
        ResolvedTarget::OpenAiResponses {
            url,
            api_key,
            use_core_client,
        } => {
            let client = if *use_core_client {
                core_reqwest_client(config, timeout_secs)?
            } else {
                upstream_reqwest_client(config, url, timeout_secs)?
            };
            let input_items: Vec<Value> = messages
                .iter()
                .map(|m| serde_json::json!({ "role": m.role, "content": m.content }))
                .collect();
            let body = serde_json::json!({
                "model": model_id,
                "instructions": system_prompt,
                "input": input_items,
                "max_output_tokens": max_tokens,
                "stream": stream
            });
            let mut rb = client
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::USER_AGENT, APP_USER_AGENT);
            if stream {
                rb = rb.header(reqwest::header::ACCEPT, "text/event-stream");
            }
            if let Some(ref k) = api_key {
                rb = rb.header(reqwest::header::AUTHORIZATION, format!("Bearer {k}"));
            }
            Ok(rb.json(&body))
        }
        ResolvedTarget::Anthropic { url, api_key } => {
            let client = upstream_reqwest_client(config, url, timeout_secs)?;
            let msgs: Vec<Value> = messages
                .iter()
                .map(|m| {
                    let role = if m.role == "assistant" {
                        "assistant"
                    } else {
                        "user"
                    };
                    serde_json::json!({ "role": role, "content": m.content })
                })
                .collect();
            let body = serde_json::json!({
                "model": model_id,
                "system": system_prompt,
                "messages": msgs,
                "max_tokens": max_tokens,
                "stream": stream
            });
            let mut rb = client
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header("anthropic-version", "2023-06-01")
                .header(reqwest::header::USER_AGENT, APP_USER_AGENT);
            if let Some(ref k) = api_key {
                rb = rb.header("x-api-key", k);
            }
            Ok(rb.json(&body))
        }
        ResolvedTarget::Gemini { base_url, api_key } => {
            let action = if stream {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            let url = format!("{base_url}/v1beta/models/{model_id}:{action}");
            let client = upstream_reqwest_client(config, &url, timeout_secs)?;
            let contents: Vec<Value> = messages
                .iter()
                .map(|m| {
                    let role = if m.role == "assistant" {
                        "model"
                    } else {
                        "user"
                    };
                    serde_json::json!({
                        "role": role,
                        "parts": [{ "text": m.content }]
                    })
                })
                .collect();
            let body = serde_json::json!({
                "systemInstruction": { "parts": [{ "text": system_prompt }] },
                "contents": contents,
                "generationConfig": { "maxOutputTokens": max_tokens }
            });
            let mut rb = client
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::USER_AGENT, APP_USER_AGENT);
            if let Some(ref k) = api_key {
                rb = rb.header("x-goog-api-key", k);
            }
            Ok(rb.json(&body))
        }
    }
}

fn extract_delta_from_sse_json(v: &Value) -> Option<String> {
    if let Some(s) = v
        .pointer("/choices/0/delta/content")
        .and_then(Value::as_str)
    {
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(s) = v
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
    {
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    if v.get("type").and_then(Value::as_str) == Some("response.output_text.delta") {
        if let Some(s) = v.get("delta").and_then(Value::as_str) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    if let Some(s) = v.pointer("/delta/text").and_then(Value::as_str) {
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(arr) = v.pointer("/content").and_then(Value::as_array) {
        let joined: String = arr
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect();
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    if let Some(parts) = v
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
    {
        let joined: String = parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect();
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    None
}

#[tauri::command]
pub(crate) async fn advisor_test_connection(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    backend_id: String,
    model_id: String,
) -> Result<AdvisorTestResultDto, String> {
    let config = gui_config_state.snapshot()?;
    let target = resolve_backend_target(&app, &config, &backend_id)?;
    let started = Instant::now();
    let rb = build_chat_request(
        &target,
        &config,
        model_id.trim(),
        "Reply with OK.",
        &[AdvisorChatMessageInput {
            role: "user".to_string(),
            content: "Reply with OK.".to_string(),
        }],
        16,
        false,
        20,
    )?;
    let resp = rb
        .send()
        .await
        .map_err(|e| format!("Connection test failed: {e}"))?;
    let status = resp.status();
    let latency_ms = started.elapsed().as_millis().max(1) as u64;
    if !status.is_success() {
        let detail = resp.text().await.unwrap_or_default();
        return Ok(AdvisorTestResultDto {
            ok: false,
            latency_ms,
            message: format!(
                "HTTP {}: {}",
                status.as_u16(),
                detail.chars().take(180).collect::<String>()
            ),
        });
    }
    Ok(AdvisorTestResultDto {
        ok: true,
        latency_ms,
        message: format!("Connected ({latency_ms} ms)"),
    })
}

#[tauri::command]
pub(crate) async fn advisor_stream_chat(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    advisor_state: tauri::State<'_, AdvisorClientState>,
    request: AdvisorStreamRequest,
) -> Result<String, String> {
    let config = gui_config_state.snapshot()?;
    let target = resolve_backend_target(&app, &config, &request.backend_id)?;
    let stream_id = next_advisor_id("stream");
    let cancel = CancellationToken::new();

    {
        let mut guard = advisor_state
            .active_streams
            .lock()
            .map_err(|_| "Advisor stream registry unavailable")?;
        guard.insert(stream_id.clone(), cancel.clone());
    }

    let rb = build_chat_request(
        &target,
        &config,
        request.model_id.trim(),
        &request.system_prompt,
        &request.messages,
        request.max_tokens.unwrap_or(1800),
        true,
        120,
    )?;

    let sid = stream_id.clone();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let emit_ev = |kind: &str, text: String| {
            let _ = app_handle.emit(
                "advisor-stream-event",
                AdvisorStreamEventPayload {
                    stream_id: sid.clone(),
                    kind: kind.to_string(),
                    text,
                },
            );
        };

        let result: Result<(), String> = async {
            let resp = tokio::select! {
                _ = cancel.cancelled() => return Err("Aborted by user".to_string()),
                res = rb.send() => res.map_err(|e| format!("Stream request failed: {e}"))?,
            };
            let status = resp.status();
            if !status.is_success() {
                let err_txt = resp.text().await.unwrap_or_default();
                return Err(format!(
                    "HTTP {}: {}",
                    status.as_u16(),
                    err_txt.chars().take(240).collect::<String>()
                ));
            }
            let ctype = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();

            if !ctype.contains("text/event-stream") {
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| format!("Failed to read response: {e}"))?;
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                    if let Some(txt) = extract_delta_from_sse_json(&v) {
                        emit_ev("delta", txt);
                    }
                }
                return Ok(());
            }

            let mut byte_stream = resp.bytes_stream();
            let mut buffer = String::new();
            let mut total_bytes = 0usize;

            loop {
                let next_chunk = tokio::select! {
                    _ = cancel.cancelled() => return Err("Aborted by user".to_string()),
                    c = byte_stream.next() => c,
                };
                let Some(chunk_res) = next_chunk else {
                    break;
                };
                let chunk = chunk_res.map_err(|e| format!("Stream read error: {e}"))?;
                total_bytes = total_bytes.saturating_add(chunk.len());
                if total_bytes > MAX_STREAM_BYTES {
                    return Err("Stream size exceeded 2MB cap".to_string());
                }
                buffer.push_str(&String::from_utf8_lossy(&chunk));

                while let Some(nl_pos) = buffer.find('\n') {
                    let line = buffer[..nl_pos].trim_end_matches('\r').to_string();
                    buffer.drain(..=nl_pos);
                    let trimmed = line.trim();
                    let Some(data) = trimmed.strip_prefix("data:") else {
                        continue;
                    };
                    let data = data.trim();
                    if data.is_empty() || data == "[DONE]" {
                        continue;
                    }
                    if let Ok(val) = serde_json::from_str::<Value>(data) {
                        if let Some(delta) = extract_delta_from_sse_json(&val) {
                            emit_ev("delta", delta);
                        }
                    }
                }
            }
            Ok(())
        }
        .await;

        if let Some(state) = app_handle.try_state::<AdvisorClientState>() {
            if let Ok(mut guard) = state.active_streams.lock() {
                guard.remove(&sid);
            }
        }
        match result {
            Ok(()) => emit_ev("done", String::new()),
            Err(err) => emit_ev("error", err),
        }
    });

    Ok(stream_id)
}

#[tauri::command]
pub(crate) fn advisor_abort_stream(
    advisor_state: tauri::State<'_, AdvisorClientState>,
    stream_id: String,
) -> Result<bool, String> {
    let mut guard = advisor_state
        .active_streams
        .lock()
        .map_err(|_| "Advisor stream registry unavailable")?;
    if let Some(tok) = guard.remove(stream_id.trim()) {
        tok.cancel();
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub(crate) fn advisor_launch_session_resume(
    client: String,
    session_id: String,
    workspace_path: Option<String>,
) -> Result<(), String> {
    let clean_id = session_id.trim();
    if clean_id.is_empty()
        || clean_id.len() > 128
        || !clean_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("Invalid session ID for native terminal resume".to_string());
    }
    let resume_cmd = match client.trim().to_ascii_lowercase().as_str() {
        "codex" => format!("codex resume {clean_id}"),
        "claude" => format!("claude --resume {clean_id}"),
        other => return Err(format!("Native resume not supported for client '{other}'")),
    };

    let valid_dir = workspace_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("cmd");
        configure_background_command(&mut cmd);
        cmd.arg("/C").arg("start").arg("");
        if let Some(ref dir) = valid_dir {
            cmd.arg("/D").arg(dir);
        }
        cmd.arg("cmd").arg("/K").arg(&resume_cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd.spawn()
            .map_err(|e| format!("Failed to open native terminal: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let full = if let Some(ref dir) = valid_dir {
            let escaped = dir.to_string_lossy().replace('\'', "'\\''");
            format!("cd '{escaped}' && {resume_cmd}")
        } else {
            resume_cmd
        };
        let script = format!(
            "tell application \"Terminal\" to do script \"{}\"",
            full.replace('\\', "\\\\").replace('"', "\\\"")
        );
        Command::new("osascript")
            .args(["-e", &script])
            .spawn()
            .map_err(|e| format!("Failed to open Terminal.app: {e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut cmd = Command::new("x-terminal-emulator");
        if let Some(ref dir) = valid_dir {
            cmd.current_dir(dir);
        }
        cmd.args(["-e", "sh", "-lc", &format!("{resume_cmd}; exec sh")]);
        cmd.spawn()
            .map_err(|e| format!("Failed to open terminal emulator: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_codex_toml_and_claude_json_strictly_readonly() {
        let root = crate::unique_test_temp_path("advisor-client-test");
        fs::create_dir_all(&root).unwrap();
        let codex_cfg = root.join("codex-config.toml");
        let codex_body = r#"
model_provider = "custom"
model = "gpt-5.4"

[model_providers.custom]
base_url = "http://127.0.0.1:19999/v1"
wire_api = "responses"
experimental_bearer_token = "synthetic-codex-token-value"
"#;
        fs::write(&codex_cfg, codex_body).unwrap();
        let mtime_before = fs::metadata(&codex_cfg).unwrap().modified().unwrap();

        let claude_cfg = root.join("claude-settings.json");
        let claude_body = r#"{
  "env": {
    "ANTHROPIC_BASE_URL": "http://127.0.0.1:19998",
    "ANTHROPIC_AUTH_TOKEN": "synthetic-claude-token-value",
    "ANTHROPIC_MODEL": "claude-sonnet-4-6"
  }
}"#;
        fs::write(&claude_cfg, claude_body).unwrap();

        let reg_path = root.join("registry.json");
        let imported =
            import_client_file_at(&reg_path, &codex_cfg, Some("My Codex".into())).unwrap();
        assert_eq!(imported.label, "My Codex");
        assert_eq!(imported.protocol, "openai-responses");
        assert_eq!(imported.models, vec!["gpt-5.4".to_string()]);
        // Secret token MUST NEVER appear in the frontend DTO.
        let serialized = serde_json::to_string(&imported).unwrap();
        assert!(!serialized.contains("synthetic-codex-token-value"));

        let parsed_claude = parse_local_client_config(&claude_cfg, None).unwrap();
        assert_eq!(parsed_claude.protocol, "anthropic");
        assert_eq!(parsed_claude.base_url, "http://127.0.0.1:19998");
        assert_eq!(parsed_claude.models, vec!["claude-sonnet-4-6".to_string()]);

        // Remove imported entry from Work Flow registry: MUST NOT delete or modify user's file.
        remove_client_file_from(&reg_path, &imported.id).unwrap();
        assert!(codex_cfg.exists());
        assert_eq!(fs::read_to_string(&codex_cfg).unwrap(), codex_body);
        assert_eq!(
            fs::metadata(&codex_cfg).unwrap().modified().unwrap(),
            mtime_before
        );
        let _ = fs::remove_dir_all(&root);
    }
}
