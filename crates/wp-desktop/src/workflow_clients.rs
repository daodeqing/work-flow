use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    ffi::OsStr,
    fmt, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use wp_core::dto::{
    projects::ProjectDto,
    relay::AppSettingsDto,
    workflows::{
        CustomClientEntry, CustomModelEntry, GenerateWorkflowLaunchPromptRequest, WorkflowConfig,
        WorkflowLaunchPromptResponse,
    },
};

use super::advisor_client::{
    clean_display_path, discover_claude_models_from_file, discover_cli_binary,
    discover_codex_models_from_dir, discover_gemini_models_from_file, enumerate_oauth_auth_files,
    fetch_ecpa_kernel_models, find_home_cli_binary, find_in_path, home_directory,
    is_cli_path_record, load_imported_clients_from, parse_local_client_config, read_non_empty_str,
    registry_path, ImportedClientRecord,
};
use super::{configure_background_command, GuiConfigFile, GuiConfigState, WpCoreState, WpHubState};

#[cfg(windows)]
pub(crate) const WINDOWS_MAX_CMDLINE_UTF16_LEN: usize = 32_000;
#[cfg(not(windows))]
const UNIX_PROMPT_CLI_CHAR_BUDGET: usize = 28_000;
const HUB_FALLBACK_TIMEOUT_SECS: u64 = 2;

const RESERVED_BUILTIN_CLIENT_IDS: &[&str] = &[
    "antigravity",
    "codex",
    "claude",
    "gemini",
    "t3",
    "cindy",
    "cindy_global",
    "manual",
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkflowDiscoveredClientDto {
    pub(crate) client_id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) installed: bool,
    pub(crate) detected: bool,
    pub(crate) binary_path: Option<String>,
    pub(crate) config_path: Option<String>,
    pub(crate) discovered_models: Vec<String>,
    pub(crate) capabilities: Vec<String>,
    pub(crate) rule_sync_supported: bool,
    pub(crate) mcp_sync_supported: bool,
    pub(crate) removable: bool,
    pub(crate) note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkflowLaunchClientResultDto {
    pub(crate) launched: bool,
    pub(crate) client_id: String,
    pub(crate) method: String,
    pub(crate) working_dir: String,
    pub(crate) prompt_text: String,
    pub(crate) note: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct AcpAccountDiscoveryInfo {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) email: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct AcpDiscoverySnapshot {
    pub(crate) available: bool,
    pub(crate) models: Vec<String>,
    pub(crate) accounts: Vec<AcpAccountDiscoveryInfo>,
}

#[derive(Clone, Debug)]
pub(crate) struct WorkflowDiscoveryInputs {
    pub(crate) home_dir: Option<PathBuf>,
    pub(crate) data_dir: PathBuf,
    pub(crate) t3_dir_override: Option<PathBuf>,
    pub(crate) use_system_env: bool,
    pub(crate) imported_records: Vec<ImportedClientRecord>,
    pub(crate) custom_clients: Vec<CustomClientEntry>,
    pub(crate) custom_models: Vec<CustomModelEntry>,
    pub(crate) kernel_models: Vec<String>,
    pub(crate) kernel_available: bool,
    pub(crate) kernel_port: u16,
    pub(crate) oauth_auth_files: Vec<(String, String, String)>,
    pub(crate) acp_snapshot: Option<AcpDiscoverySnapshot>,
}

pub(crate) fn canonical_client_key(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let stripped = trimmed.strip_prefix("cli:").unwrap_or(&trimmed);
    match stripped {
        "claude-code" | "claude_code" => "claude".to_string(),
        "gemini-cli" | "gemini_cli" => "gemini".to_string(),
        "antigravity-cli" | "antigravity_cli" => "antigravity".to_string(),
        "ecpa_api" | "ecpa-api" => "ecpa_kernel".to_string(),
        other => other.to_string(),
    }
}

fn strip_custom_client_prefix(lower: &str) -> Option<&str> {
    lower
        .strip_prefix("cli:custom:")
        .or_else(|| lower.strip_prefix("custom:"))
}

pub(crate) fn custom_model_matches_client(
    entry_client_id: Option<&str>,
    target_client_id: &str,
) -> bool {
    let Some(raw) = entry_client_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let target = target_client_id.trim();
    if raw.eq_ignore_ascii_case(target) {
        return true;
    }
    if canonical_client_key(raw) == canonical_client_key(target) {
        return true;
    }
    let raw_lower = raw.to_ascii_lowercase();
    let target_lower = target.to_ascii_lowercase();
    if target_lower.starts_with("ecpa_oauth:") && canonical_client_key(raw) == "ecpa_kernel" {
        return true;
    }
    if let Some(target_slug) = strip_custom_client_prefix(&target_lower) {
        if raw_lower == target_slug || strip_custom_client_prefix(&raw_lower) == Some(target_slug) {
            return true;
        }
    }
    if let Some(raw_slug) = strip_custom_client_prefix(&raw_lower) {
        if target_lower == raw_slug || strip_custom_client_prefix(&target_lower) == Some(raw_slug) {
            return true;
        }
    }
    false
}

pub(crate) fn merge_custom_models(
    models: &mut Vec<String>,
    client_id: &str,
    custom_models: &[CustomModelEntry],
) {
    let mut seen: HashSet<String> = models
        .iter()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();
    models.retain(|m| !m.trim().is_empty());

    for entry in custom_models {
        if !custom_model_matches_client(entry.client_id.as_deref(), client_id) {
            continue;
        }
        let clean = entry.model_id.trim();
        if !clean.is_empty() && seen.insert(clean.to_string()) {
            models.push(clean.to_string());
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HubHttpError {
    Transport(String),
    HttpStatus { status: u16, message: String },
    InvalidInput(String),
}

impl fmt::Display for HubHttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(msg) | Self::InvalidInput(msg) => f.write_str(msg),
            Self::HttpStatus { message, .. } => f.write_str(message),
        }
    }
}

pub(crate) fn encode_url_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if is_unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn hub_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(HUB_FALLBACK_TIMEOUT_SECS))
        .timeout(Duration::from_secs(HUB_FALLBACK_TIMEOUT_SECS))
        .build()
        .map_err(|e| format!("Failed to build hub HTTP client: {e}"))
}

fn normalize_hub_origin(hub_url: &str) -> String {
    hub_url.trim().trim_end_matches('/').to_string()
}

fn non_empty_path(raw: Option<&str>) -> Option<PathBuf> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn resolve_t3_override_from_env_or_disk(
    data_dir: &Path,
    settings_t3: Option<&str>,
) -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("WP_T3_DIR")
        .and_then(|v| v.into_string().ok())
        .and_then(|s| non_empty_path(Some(&s)))
    {
        return Some(env_dir);
    }
    if let Some(path) = non_empty_path(settings_t3) {
        return Some(path);
    }
    if let Ok(cfg) = wp_core::config::AppConfig::load_or_create(data_dir) {
        if let Some(path) = non_empty_path(cfg.t3_export_dir.as_deref()) {
            return Some(path);
        }
    }
    None
}

pub(crate) async fn fetch_registry_via_http_detailed(
    hub_url: &str,
) -> Result<
    (
        Vec<CustomClientEntry>,
        Vec<CustomModelEntry>,
        Option<String>,
    ),
    HubHttpError,
> {
    let client = hub_http_client().map_err(HubHttpError::Transport)?;
    let base = normalize_hub_origin(hub_url);
    if base.is_empty() {
        return Err(HubHttpError::Transport("Hub URL is empty".to_string()));
    }

    let clients_resp = client
        .get(format!("{base}/api/v1/registry/clients"))
        .send()
        .await
        .map_err(|e| {
            HubHttpError::Transport(format!("Failed to reach hub registry clients: {e}"))
        })?;
    if !clients_resp.status().is_success() {
        let status = clients_resp.status().as_u16();
        let detail = clients_resp.text().await.unwrap_or_default();
        return Err(HubHttpError::HttpStatus {
            status,
            message: format!("Hub registry clients returned HTTP {status}: {detail}"),
        });
    }
    let clients = clients_resp
        .json::<Vec<CustomClientEntry>>()
        .await
        .map_err(|e| HubHttpError::HttpStatus {
            status: 502,
            message: format!("Invalid registry clients JSON: {e}"),
        })?;

    let models_resp = client
        .get(format!("{base}/api/v1/registry/models"))
        .send()
        .await
        .map_err(|e| {
            HubHttpError::Transport(format!("Failed to reach hub registry models: {e}"))
        })?;
    if !models_resp.status().is_success() {
        let status = models_resp.status().as_u16();
        let detail = models_resp.text().await.unwrap_or_default();
        return Err(HubHttpError::HttpStatus {
            status,
            message: format!("Hub registry models returned HTTP {status}: {detail}"),
        });
    }
    let models = models_resp
        .json::<Vec<CustomModelEntry>>()
        .await
        .map_err(|e| HubHttpError::HttpStatus {
            status: 502,
            message: format!("Invalid registry models JSON: {e}"),
        })?;

    let t3_dir = match client.get(format!("{base}/api/v1/settings")).send().await {
        Ok(resp) if resp.status().is_success() => resp
            .json::<AppSettingsDto>()
            .await
            .ok()
            .and_then(|s| s.t3_export_dir),
        Ok(resp) => {
            let status = resp.status().as_u16();
            let detail = resp.text().await.unwrap_or_default();
            return Err(HubHttpError::HttpStatus {
                status,
                message: format!("Hub settings returned HTTP {status}: {detail}"),
            });
        }
        Err(_) => None,
    };

    Ok((clients, models, t3_dir))
}

pub(crate) async fn fetch_registry_via_http(
    hub_url: &str,
) -> Result<
    (
        Vec<CustomClientEntry>,
        Vec<CustomModelEntry>,
        Option<String>,
    ),
    String,
> {
    fetch_registry_via_http_detailed(hub_url)
        .await
        .map_err(|e| e.to_string())
}

pub(crate) async fn try_fetch_registry_and_settings(
    core_state: &WpCoreState,
    hub_state: &WpHubState,
) -> Result<
    (
        Vec<CustomClientEntry>,
        Vec<CustomModelEntry>,
        Option<PathBuf>,
        PathBuf,
    ),
    String,
> {
    let embedded = hub_state.running.lock().await.is_some();
    let data_dir = hub_state.data_dir.clone();

    if !embedded {
        match fetch_registry_via_http_detailed(&hub_state.url).await {
            Ok((clients, models, settings_t3)) => {
                let t3_override = std::env::var_os("WP_T3_DIR")
                    .and_then(|v| v.into_string().ok())
                    .and_then(|s| non_empty_path(Some(&s)))
                    .or_else(|| non_empty_path(settings_t3.as_deref()));
                return Ok((clients, models, t3_override, data_dir));
            }
            Err(HubHttpError::Transport(_)) => {}
            Err(err) => return Err(err.to_string()),
        }
    }

    let core_opt = core_state.core().ok();
    let disk_data_dir = data_dir.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let (clients, models, core_t3) = match core_opt {
            Some(core) => (
                core.list_custom_clients().unwrap_or_default(),
                core.list_custom_models(None).unwrap_or_default(),
                core.get_settings().ok().and_then(|s| s.t3_export_dir),
            ),
            None => (Vec::new(), Vec::new(), None),
        };
        let t3_override = resolve_t3_override_from_env_or_disk(&disk_data_dir, core_t3.as_deref());
        (clients, models, t3_override)
    })
    .await;

    match res {
        Ok((clients, models, t3_override)) => Ok((clients, models, t3_override, data_dir)),
        Err(_) => Ok((Vec::new(), Vec::new(), None, data_dir)),
    }
}

pub(crate) async fn fetch_registry_and_settings(
    core_state: &WpCoreState,
    hub_state: &WpHubState,
) -> (
    Vec<CustomClientEntry>,
    Vec<CustomModelEntry>,
    Option<PathBuf>,
    PathBuf,
) {
    let fallback_data_dir = hub_state.data_dir.clone();
    try_fetch_registry_and_settings(core_state, hub_state)
        .await
        .unwrap_or_else(|_| (Vec::new(), Vec::new(), None, fallback_data_dir))
}

fn find_antigravity_binary(home: Option<&Path>, use_system_env: bool) -> Option<PathBuf> {
    if let Some(h) = home {
        if use_system_env {
            if let Some(agy) = super::agents::find_antigravity_cli(h) {
                return Some(agy);
            }
        }
        #[cfg(target_os = "windows")]
        let home_candidates = [
            h.join("AppData/Local/agy/bin/agy.exe"),
            h.join("AppData/Local/Programs/Antigravity/Antigravity.exe"),
            h.join(".local/bin/agy.exe"),
            h.join(".local/bin/agy"),
        ];
        #[cfg(target_os = "macos")]
        let home_candidates = [
            h.join(".local/bin/agy"),
            h.join("Applications/Antigravity.app"),
        ];
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let home_candidates = [h.join(".local/bin/agy"), h.join(".local/bin/antigravity")];

        for candidate in home_candidates {
            if candidate.is_file()
                || (cfg!(target_os = "macos")
                    && candidate
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
                    && candidate.is_dir())
            {
                return Some(candidate);
            }
        }
    }

    if use_system_env {
        #[cfg(target_os = "windows")]
        {
            if let Some(lad) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
                for rel in [
                    "agy/bin/agy.exe",
                    "Programs/Antigravity/Antigravity.exe",
                    "Antigravity/Antigravity.exe",
                ] {
                    let p = lad.join(rel);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
            if let Some(p) = find_in_path(&[
                "agy.exe",
                "agy.cmd",
                "agy",
                "antigravity.exe",
                "antigravity.cmd",
                "antigravity",
            ]) {
                return Some(p);
            }
        }
        #[cfg(target_os = "macos")]
        {
            let sys_app = PathBuf::from("/Applications/Antigravity.app");
            if sys_app.is_dir() {
                return Some(sys_app);
            }
            if let Some(p) = find_in_path(&["agy", "antigravity"]) {
                return Some(p);
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            if let Some(p) = find_in_path(&["agy", "antigravity"]) {
                return Some(p);
            }
        }
    }

    None
}

fn discover_antigravity_models(gemini_dir: Option<&Path>, kernel_models: &[String]) -> Vec<String> {
    let mut models = Vec::new();
    let mut seen = HashSet::new();

    if let Some(dir) = gemini_dir {
        let cli_dir = dir.join("antigravity-cli");
        let settings_path = cli_dir.join("settings.json");
        if let Ok(raw) = fs::read_to_string(&settings_path) {
            let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            if let Ok(val) = serde_json::from_str::<Value>(stripped) {
                if let Some(m) = read_non_empty_str(val.get("model"))
                    .or_else(|| read_non_empty_str(val.pointer("/model/name")))
                {
                    if seen.insert(m.clone()) {
                        models.push(m);
                    }
                }
                if let Some(custom_map) = val
                    .pointer("/customModelsConfig/customModels")
                    .and_then(Value::as_object)
                {
                    for entry in custom_map.values() {
                        if let Some(m) = read_non_empty_str(
                            entry.get("modelName").or_else(|| entry.get("model")),
                        ) {
                            if seen.insert(m.clone()) {
                                models.push(m);
                            }
                        }
                    }
                }
            }
        }

        let conn_path = cli_dir.join("cpa-connection.json");
        if let Ok(raw) = fs::read_to_string(&conn_path) {
            let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            if let Ok(val) = serde_json::from_str::<Value>(stripped) {
                if let Some(m) = read_non_empty_str(val.get("model")) {
                    if seen.insert(m.clone()) {
                        models.push(m);
                    }
                }
            }
        }
    }

    for km in kernel_models {
        let clean = km.trim();
        if !clean.is_empty() && seen.insert(clean.to_string()) {
            models.push(clean.to_string());
        }
    }

    models
}

fn absolutize_executable_path(path: PathBuf) -> PathBuf {
    let abs = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(&path))
            .unwrap_or(path)
    } else {
        path
    };
    PathBuf::from(clean_display_path(&abs))
}

pub(crate) fn resolve_custom_cli_executable(
    cli_command: &str,
    home: Option<&Path>,
    use_system_env: bool,
) -> Option<PathBuf> {
    let clean = cli_command.trim();
    if clean.is_empty() || clean.chars().any(char::is_control) {
        return None;
    }
    let path = PathBuf::from(clean);
    if path.is_file() {
        return Some(absolutize_executable_path(path));
    }
    if clean.contains('/') || clean.contains('\\') {
        return None;
    }
    #[cfg(windows)]
    let names_owned: Vec<String> = if path.extension().is_some() {
        vec![clean.to_string()]
    } else {
        vec![
            format!("{clean}.exe"),
            format!("{clean}.cmd"),
            format!("{clean}.bat"),
            clean.to_string(),
        ]
    };
    #[cfg(not(windows))]
    let names_owned: Vec<String> = vec![clean.to_string()];

    let name_refs: Vec<&str> = names_owned.iter().map(String::as_str).collect();
    if let Some(h) = home {
        let local_dirs = [
            h.join(".local/bin"),
            h.join(".npm-global/bin"),
            h.join(".bun/bin"),
            h.join(".cargo/bin"),
            h.join("bin"),
        ];
        for dir in local_dirs {
            for name in &name_refs {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    if use_system_env {
        if let Some(found) = find_in_path(&name_refs) {
            return Some(found);
        }
        if let Some(h) = home {
            return super::agents::find_named_agent_executable(h, &[clean]);
        }
    }
    None
}

fn find_codex_desktop_app_path(home: Option<&Path>, use_system_env: bool) -> Option<PathBuf> {
    if !use_system_env {
        return None;
    }
    let h = home?;
    match super::agents::find_codex_app_installation(h) {
        Some(super::DesktopAppTarget::Application(p)) => Some(p),
        _ => {
            #[cfg(windows)]
            {
                super::agents::find_windows_codex_app_executable(h)
            }
            #[cfg(not(windows))]
            {
                None
            }
        }
    }
}

fn find_claude_desktop_app_path(home: Option<&Path>, use_system_env: bool) -> Option<PathBuf> {
    if !use_system_env {
        return None;
    }
    home.and_then(super::agents::find_claude_desktop_executable)
}

pub(crate) fn discover_workflow_clients_from_inputs(
    inputs: &WorkflowDiscoveryInputs,
) -> Vec<WorkflowDiscoveredClientDto> {
    let mut clients = Vec::new();
    let home = inputs.home_dir.as_deref();

    // 1. Antigravity (agy CLI + Antigravity IDE + ~/.gemini)
    {
        let gemini_dir = inputs
            .use_system_env
            .then(|| std::env::var_os("WP_ANTIGRAVITY_DIR").map(PathBuf::from))
            .flatten()
            .or_else(|| home.map(|h| h.join(".gemini")));
        let antigravity_bin = find_antigravity_binary(home, inputs.use_system_env);
        let agy_subdir = gemini_dir.as_ref().map(|d| d.join("antigravity"));
        let agy_cli_subdir = gemini_dir.as_ref().map(|d| d.join("antigravity-cli"));
        let gemini_md = gemini_dir.as_ref().map(|d| d.join("GEMINI.md"));
        let mcp_cfg = gemini_dir
            .as_ref()
            .map(|d| d.join("config").join("mcp_config.json"));
        let agy_config_exists = agy_subdir.as_ref().is_some_and(|p| p.exists())
            || agy_cli_subdir.as_ref().is_some_and(|p| p.exists());
        let gemini_root_exists = gemini_dir.as_ref().is_some_and(|p| p.exists())
            || gemini_md.as_ref().is_some_and(|p| p.is_file())
            || mcp_cfg.as_ref().is_some_and(|p| p.is_file());
        let installed = antigravity_bin.is_some() || agy_config_exists;
        let detected = installed || gemini_root_exists;
        let config_path = agy_cli_subdir
            .as_ref()
            .map(|d| d.join("settings.json"))
            .filter(|p| p.is_file())
            .or_else(|| gemini_md.clone().filter(|p| p.is_file()))
            .or_else(|| gemini_dir.clone().filter(|p| p.exists()))
            .map(|p| clean_display_path(&p));
        let mut discovered_models =
            discover_antigravity_models(gemini_dir.as_deref(), &inputs.kernel_models);
        merge_custom_models(&mut discovered_models, "antigravity", &inputs.custom_models);
        let mut capabilities = vec![
            "launch_folder".to_string(),
            "rule_sync".to_string(),
            "mcp_sync".to_string(),
            "reasoning".to_string(),
        ];
        if antigravity_bin.is_some() {
            capabilities.push("cli".to_string());
        }
        clients.push(WorkflowDiscoveredClientDto {
            client_id: "antigravity".to_string(),
            name: "Antigravity".to_string(),
            kind: "ide_and_cli".to_string(),
            installed,
            detected,
            binary_path: antigravity_bin.as_deref().map(clean_display_path),
            config_path,
            discovered_models,
            capabilities,
            rule_sync_supported: true,
            mcp_sync_supported: true,
            removable: false,
            note: if installed {
                None
            } else {
                Some(
                    "未检测到 Antigravity IDE 或 agy CLI，仍可同步 ~/.gemini 规则与 MCP 配置。"
                        .to_string(),
                )
            },
        });
    }

    // 2. Codex CLI / App
    {
        let override_rec = inputs
            .imported_records
            .iter()
            .find(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some("codex"));
        let cli_bin = override_rec
            .map(|r| PathBuf::from(&r.file_path))
            .filter(|p| p.is_file())
            .or_else(|| find_home_cli_binary(home, "codex"))
            .or_else(|| {
                inputs
                    .use_system_env
                    .then(|| discover_cli_binary("codex", None))
                    .flatten()
            });
        let desktop_bin = if cli_bin.is_none() {
            find_codex_desktop_app_path(home, inputs.use_system_env)
        } else {
            None
        };
        let binary_path = cli_bin.or(desktop_bin);
        let codex_dir = inputs
            .use_system_env
            .then(|| {
                std::env::var_os("WP_CODEX_DIR")
                    .or_else(|| std::env::var_os("CODEX_HOME"))
                    .map(PathBuf::from)
            })
            .flatten()
            .or_else(|| home.map(|h| h.join(".codex")));
        let cfg_file = codex_dir.as_ref().map(|d| d.join("config.toml"));
        let config_exists = cfg_file.as_ref().is_some_and(|p| p.is_file())
            || codex_dir.as_ref().is_some_and(|p| p.is_dir());
        let installed = binary_path.is_some();
        let detected = installed || config_exists;
        let mut discovered_models = discover_codex_models_from_dir(codex_dir.as_deref());
        merge_custom_models(&mut discovered_models, "codex", &inputs.custom_models);
        clients.push(WorkflowDiscoveredClientDto {
            client_id: "codex".to_string(),
            name: "Codex".to_string(),
            kind: "cli".to_string(),
            installed,
            detected,
            binary_path: binary_path.as_deref().map(clean_display_path),
            config_path: cfg_file
                .filter(|p| p.is_file())
                .or_else(|| codex_dir.filter(|p| p.is_dir()))
                .as_deref()
                .map(clean_display_path),
            discovered_models,
            capabilities: vec![
                "launch_folder".to_string(),
                "cli_stream".to_string(),
                "rule_sync".to_string(),
                "mcp_sync".to_string(),
                "reasoning".to_string(),
            ],
            rule_sync_supported: true,
            mcp_sync_supported: true,
            removable: false,
            note: if installed {
                None
            } else {
                Some(
                    "未检测到 Codex CLI 或桌面端，可同步 ~/.codex 配置或在注册表自定义路径。"
                        .to_string(),
                )
            },
        });
    }

    // 3. Claude Code CLI / Desktop
    {
        let override_rec = inputs
            .imported_records
            .iter()
            .find(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some("claude"));
        let cli_bin = override_rec
            .map(|r| PathBuf::from(&r.file_path))
            .filter(|p| p.is_file())
            .or_else(|| find_home_cli_binary(home, "claude"))
            .or_else(|| {
                inputs
                    .use_system_env
                    .then(|| discover_cli_binary("claude", None))
                    .flatten()
            });
        let desktop_bin = if cli_bin.is_none() {
            find_claude_desktop_app_path(home, inputs.use_system_env)
        } else {
            None
        };
        let binary_path = cli_bin.or(desktop_bin);
        let claude_dir = inputs
            .use_system_env
            .then(|| std::env::var_os("WP_CLAUDE_DIR").map(PathBuf::from))
            .flatten()
            .or_else(|| home.map(|h| h.join(".claude")));
        let settings_file = claude_dir.as_ref().map(|d| d.join("settings.json"));
        let claude_json = home.map(|h| h.join(".claude.json"));
        let config_exists = settings_file.as_ref().is_some_and(|p| p.is_file())
            || claude_dir.as_ref().is_some_and(|p| p.is_dir())
            || claude_json.as_ref().is_some_and(|p| p.is_file());
        let installed = binary_path.is_some();
        let detected = installed || config_exists;
        let mut discovered_models = discover_claude_models_from_file(settings_file.as_deref());
        merge_custom_models(&mut discovered_models, "claude", &inputs.custom_models);
        clients.push(WorkflowDiscoveredClientDto {
            client_id: "claude".to_string(),
            name: "Claude Code".to_string(),
            kind: "cli".to_string(),
            installed,
            detected,
            binary_path: binary_path.as_deref().map(clean_display_path),
            config_path: settings_file
                .filter(|p| p.is_file())
                .or_else(|| claude_json.filter(|p| p.is_file()))
                .or_else(|| claude_dir.filter(|p| p.is_dir()))
                .as_deref()
                .map(clean_display_path),
            discovered_models,
            capabilities: vec![
                "launch_folder".to_string(),
                "cli_stream".to_string(),
                "rule_sync".to_string(),
                "mcp_sync".to_string(),
                "reasoning".to_string(),
            ],
            rule_sync_supported: true,
            mcp_sync_supported: true,
            removable: false,
            note: if installed {
                None
            } else {
                Some("未检测到 Claude Code CLI 或桌面端，可同步 ~/.claude 配置。".to_string())
            },
        });
    }

    // 4. Gemini CLI
    {
        let override_rec = inputs
            .imported_records
            .iter()
            .find(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some("gemini"));
        let binary_path = override_rec
            .map(|r| PathBuf::from(&r.file_path))
            .filter(|p| p.is_file())
            .or_else(|| find_home_cli_binary(home, "gemini"))
            .or_else(|| {
                inputs
                    .use_system_env
                    .then(|| discover_cli_binary("gemini", None))
                    .flatten()
            });
        let settings_file = home.map(|h| h.join(".gemini").join("settings.json"));
        let config_exists = settings_file.as_ref().is_some_and(|p| p.is_file());
        let installed = binary_path.is_some();
        let detected = installed || config_exists;
        let mut discovered_models = discover_gemini_models_from_file(settings_file.as_deref());
        merge_custom_models(&mut discovered_models, "gemini", &inputs.custom_models);
        clients.push(WorkflowDiscoveredClientDto {
            client_id: "gemini".to_string(),
            name: "Gemini CLI".to_string(),
            kind: "cli".to_string(),
            installed,
            detected,
            binary_path: binary_path.as_deref().map(clean_display_path),
            config_path: settings_file
                .filter(|p| p.is_file())
                .as_deref()
                .map(clean_display_path),
            discovered_models,
            capabilities: vec![
                "launch_folder".to_string(),
                "cli_stream".to_string(),
                "reasoning".to_string(),
            ],
            rule_sync_supported: false,
            mcp_sync_supported: false,
            removable: false,
            note: if installed {
                None
            } else {
                Some("未检测到 Gemini CLI，可通过 npm i -g @google/gemini-cli 安装。".to_string())
            },
        });
    }

    // 5. T3 (web/text export target)
    {
        let env_t3 = inputs
            .use_system_env
            .then(|| {
                std::env::var_os("WP_T3_DIR")
                    .and_then(|v| v.into_string().ok())
                    .and_then(|s| non_empty_path(Some(&s)))
            })
            .flatten();
        let configured_t3 = env_t3.or_else(|| inputs.t3_dir_override.clone());
        let effective_t3 = configured_t3
            .clone()
            .unwrap_or_else(|| inputs.data_dir.join("exports").join("t3"));
        let rule_file = effective_t3.join("work-platform-rules.md");
        let installed = configured_t3.is_some() || effective_t3.is_dir() || rule_file.is_file();
        let detected = installed;
        let mut discovered_models = Vec::new();
        merge_custom_models(&mut discovered_models, "t3", &inputs.custom_models);
        clients.push(WorkflowDiscoveredClientDto {
            client_id: "t3".to_string(),
            name: "T3 (网页/文本端)".to_string(),
            kind: "web_export".to_string(),
            installed,
            detected,
            binary_path: None,
            config_path: Some(clean_display_path(&effective_t3)),
            discovered_models,
            capabilities: vec!["rule_sync".to_string(), "prompt_copy".to_string()],
            rule_sync_supported: true,
            mcp_sync_supported: false,
            removable: false,
            note: Some("T3 通过导出规则文件与复制启动提示词联动（不支持本地 MCP）。".to_string()),
        });
    }

    // 6. User-registered Custom Clients from WpCore
    let mut seen_custom_ids: HashSet<String> = HashSet::new();
    for entry in &inputs.custom_clients {
        let lower_id = entry.id.trim().to_ascii_lowercase();
        if lower_id.is_empty()
            || RESERVED_BUILTIN_CLIENT_IDS.contains(&lower_id.as_str())
            || clients
                .iter()
                .any(|c| c.client_id.eq_ignore_ascii_case(&entry.id))
            || !seen_custom_ids.insert(lower_id)
        {
            continue;
        }
        let bin_path =
            resolve_custom_cli_executable(&entry.cli_command, home, inputs.use_system_env);
        let rule_supported = !entry.rule_file_path.trim().is_empty();
        let mcp_supported = entry
            .mcp_config_path
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let config_path = if rule_supported {
            Some(entry.rule_file_path.trim().to_string())
        } else {
            entry
                .mcp_config_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        };
        let installed = if !entry.cli_command.trim().is_empty() {
            bin_path.is_some()
        } else {
            config_path
                .as_deref()
                .map(Path::new)
                .and_then(Path::parent)
                .is_some_and(Path::exists)
        };
        let mut discovered_models = Vec::new();
        merge_custom_models(&mut discovered_models, &entry.id, &inputs.custom_models);
        let mut capabilities = vec!["reasoning".to_string()];
        if !entry.cli_command.trim().is_empty() {
            capabilities.push("launch_folder".to_string());
            capabilities.push("cli_launch".to_string());
        }
        if rule_supported {
            capabilities.push("rule_sync".to_string());
        }
        if mcp_supported {
            capabilities.push("mcp_sync".to_string());
        }
        clients.push(WorkflowDiscoveredClientDto {
            client_id: entry.id.clone(),
            name: entry.name.clone(),
            kind: "custom".to_string(),
            installed,
            detected: true,
            binary_path: bin_path.as_deref().map(clean_display_path),
            config_path,
            discovered_models,
            capabilities,
            rule_sync_supported: rule_supported,
            mcp_sync_supported: mcp_supported,
            removable: false,
            note: if entry.description.trim().is_empty() {
                None
            } else {
                Some(entry.description.clone())
            },
        });
    }

    // 7. ECPA Kernel & OAuth & ACP live providers
    {
        let mut kernel_discovered = inputs.kernel_models.clone();
        merge_custom_models(&mut kernel_discovered, "ecpa_kernel", &inputs.custom_models);
        clients.push(WorkflowDiscoveredClientDto {
            client_id: "ecpa_kernel".to_string(),
            name: "ECPA Kernel".to_string(),
            kind: "api_provider".to_string(),
            installed: inputs.kernel_available,
            detected: inputs.kernel_available,
            binary_path: None,
            config_path: if inputs.kernel_port > 0 {
                Some(format!("127.0.0.1:{}", inputs.kernel_port))
            } else {
                None
            },
            discovered_models: kernel_discovered,
            capabilities: vec!["api_stream".to_string(), "reasoning".to_string()],
            rule_sync_supported: false,
            mcp_sync_supported: false,
            removable: false,
            note: if inputs.kernel_available {
                None
            } else {
                Some("启动 ECPA 内核后可实时拉取 /v1/models。".to_string())
            },
        });
    }

    for (fname, provider, _label) in &inputs.oauth_auth_files {
        let id = format!("ecpa_oauth:{fname}");
        let mut discovered_models = inputs.kernel_models.clone();
        merge_custom_models(&mut discovered_models, &id, &inputs.custom_models);
        clients.push(WorkflowDiscoveredClientDto {
            client_id: id,
            name: format!("OAuth · {provider}"),
            kind: "api_provider".to_string(),
            installed: inputs.kernel_available,
            detected: true,
            binary_path: None,
            config_path: Some(fname.clone()),
            discovered_models,
            capabilities: vec!["api_stream".to_string(), "reasoning".to_string()],
            rule_sync_supported: false,
            mcp_sync_supported: false,
            removable: false,
            note: Some(format!("Auth file: {fname}")),
        });
    }

    if let Some(ref acp) = inputs.acp_snapshot {
        for acct in &acp.accounts {
            let id = format!("acp:{}", acct.id);
            let mut discovered_models = acp.models.clone();
            merge_custom_models(&mut discovered_models, &id, &inputs.custom_models);
            clients.push(WorkflowDiscoveredClientDto {
                client_id: id,
                name: format!("ACP · {}", acct.label),
                kind: "api_provider".to_string(),
                installed: acp.available,
                detected: true,
                binary_path: None,
                config_path: acct.email.clone().or_else(|| Some(acct.id.clone())),
                discovered_models,
                capabilities: vec!["api_stream".to_string(), "reasoning".to_string()],
                rule_sync_supported: false,
                mcp_sync_supported: false,
                removable: false,
                note: if acp.available {
                    None
                } else {
                    Some("开启 ECPA ACP 上游桥接后可用。".to_string())
                },
            });
        }
    }

    // 8. Imported local clients & custom CLI path records from advisor_imported_clients.json
    for rec in &inputs.imported_records {
        if is_cli_path_record(rec) {
            if rec.cli_kind.as_deref() == Some("custom") {
                let id = format!("cli:custom:{}", rec.id);
                if clients.iter().any(|c| c.client_id == id) {
                    continue;
                }
                let p = PathBuf::from(&rec.file_path);
                let exists = p.is_file();
                let mut discovered_models = Vec::new();
                merge_custom_models(&mut discovered_models, &id, &inputs.custom_models);
                clients.push(WorkflowDiscoveredClientDto {
                    client_id: id,
                    name: rec.label.clone(),
                    kind: "cli".to_string(),
                    installed: exists,
                    detected: exists,
                    binary_path: exists.then(|| clean_display_path(&p)),
                    config_path: None,
                    discovered_models,
                    capabilities: vec![
                        "launch_folder".to_string(),
                        "cli_stream".to_string(),
                        "reasoning".to_string(),
                    ],
                    rule_sync_supported: false,
                    mcp_sync_supported: false,
                    removable: true,
                    note: None,
                });
            }
            continue;
        }
        let id = format!("local:{}", rec.id);
        let parsed = parse_local_client_config(Path::new(&rec.file_path), Some(&rec.label));
        let (name, mut discovered_models, detected, note) = match parsed {
            Ok(p) => (p.label, p.models, true, None),
            Err(err) => (rec.label.clone(), Vec::new(), false, Some(err)),
        };
        merge_custom_models(&mut discovered_models, &id, &inputs.custom_models);
        clients.push(WorkflowDiscoveredClientDto {
            client_id: id,
            name,
            kind: "local_file".to_string(),
            installed: detected,
            detected,
            binary_path: None,
            config_path: Some(rec.file_path.clone()),
            discovered_models,
            capabilities: vec!["api_stream".to_string(), "reasoning".to_string()],
            rule_sync_supported: false,
            mcp_sync_supported: false,
            removable: true,
            note,
        });
    }

    clients
}

pub(crate) async fn run_workflow_discover_clients(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    acp_state: tauri::State<'_, super::acp::AcpState>,
    core_state: tauri::State<'_, WpCoreState>,
    hub_state: tauri::State<'_, WpHubState>,
) -> Result<Vec<WorkflowDiscoveredClientDto>, String> {
    let config = gui_config_state.snapshot()?;
    let kernel_models = fetch_ecpa_kernel_models(&config).await;
    let kernel_available = !kernel_models.is_empty() && config.port > 0;
    let (custom_clients, custom_models, t3_dir_override, data_dir) =
        try_fetch_registry_and_settings(&core_state, &hub_state).await?;
    let imported_records = registry_path()
        .map(|p| load_imported_clients_from(&p))
        .unwrap_or_default();
    let oauth_auth_files = enumerate_oauth_auth_files(&config);
    let acp_snapshot = super::acp::get_acp_status(app, acp_state)
        .ok()
        .map(|status| {
            let mut models: Vec<String> = status.models.iter().map(|m| m.id.clone()).collect();
            if models.is_empty() && !status.selected_model.trim().is_empty() {
                models.push(status.selected_model.clone());
            }
            let available = status.upstream_enabled && status.upstream_url.is_some();
            let accounts = status
                .accounts
                .into_iter()
                .map(|a| AcpAccountDiscoveryInfo {
                    id: a.id,
                    label: a.label,
                    email: a.email,
                })
                .collect();
            AcpDiscoverySnapshot {
                available,
                models,
                accounts,
            }
        });

    let inputs = WorkflowDiscoveryInputs {
        home_dir: home_directory(),
        data_dir,
        t3_dir_override,
        use_system_env: true,
        imported_records,
        custom_clients,
        custom_models,
        kernel_models,
        kernel_available,
        kernel_port: config.port,
        oauth_auth_files,
        acp_snapshot,
    };

    Ok(discover_workflow_clients_from_inputs(&inputs))
}

// ---------------------------------------------------------------------------
// Context-Aware Client Launcher
// ---------------------------------------------------------------------------

pub(crate) fn validate_launch_project_dir(raw: Option<&str>) -> Result<PathBuf, String> {
    let clean = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "projectPath is required to launch a client".to_string())?;
    if clean.chars().any(char::is_control) {
        return Err("projectPath contains invalid control characters".to_string());
    }
    let path = PathBuf::from(clean);
    if !path.is_absolute() {
        return Err(format!(
            "projectPath must be an absolute directory path: {clean}"
        ));
    }
    if !path.is_dir() {
        return Err(format!(
            "Project directory does not exist: {}",
            path.display()
        ));
    }
    Ok(fs::canonicalize(&path).unwrap_or(path))
}

fn substitute_template_placeholders(
    token: &str,
    project_path: &str,
    prompt: &str,
    workflow_id: &str,
    workflow_name: &str,
) -> (String, bool) {
    let mut out = String::with_capacity(token.len());
    let mut rest = token;
    let mut injected_prompt = false;

    while let Some(idx) = rest.find('{') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        if let Some(tail) = after.strip_prefix("{project_path}") {
            out.push_str(project_path);
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("{prompt}") {
            out.push_str(prompt);
            injected_prompt = true;
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("{workflow_id}") {
            out.push_str(workflow_id);
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("{workflow_name}") {
            out.push_str(workflow_name);
            rest = tail;
        } else {
            out.push('{');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    (out, injected_prompt)
}

pub(crate) fn render_launch_args_template(
    template: &str,
    project_path: &str,
    prompt: &str,
    workflow_id: &str,
    workflow_name: &str,
) -> Result<(Vec<String>, bool), String> {
    if template.chars().any(|c| c.is_control() && c != '\t') {
        return Err("launch_args_template cannot contain control characters".to_string());
    }
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Ok((Vec::new(), false));
    }
    let raw_tokens = shlex::split(trimmed).ok_or_else(|| {
        "launch_args_template has unclosed quotes or invalid escaping".to_string()
    })?;
    let mut rendered = Vec::with_capacity(raw_tokens.len());
    let mut injected_prompt = false;
    for tok in raw_tokens {
        let (val, used_prompt) = substitute_template_placeholders(
            &tok,
            project_path,
            prompt,
            workflow_id,
            workflow_name,
        );
        if used_prompt {
            injected_prompt = true;
        }
        rendered.push(val);
    }
    Ok((rendered, injected_prompt))
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedLaunchContext {
    pub(crate) client_id: String,
    pub(crate) working_dir: PathBuf,
    pub(crate) working_dir_display: String,
    pub(crate) workflow_id: String,
    pub(crate) workflow_name: String,
    pub(crate) prompt_text: String,
    pub(crate) custom_clients: Vec<CustomClientEntry>,
}

fn resolve_effective_launch_client_id(
    raw: &str,
    custom_clients: &[CustomClientEntry],
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("clientId cannot be empty".to_string());
    }
    if let Some(matched) = custom_clients
        .iter()
        .find(|c| c.id.eq_ignore_ascii_case(trimmed))
    {
        return Ok(matched.id.clone());
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(slug) = lower.strip_prefix("cli:custom:") {
        let raw_slug = &trimmed["cli:custom:".len()..];
        if !slug.is_empty() {
            return Ok(format!("cli:custom:{raw_slug}"));
        }
    }
    normalize_launch_client_id(trimmed)
}

fn normalize_launch_client_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("clientId cannot be empty".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let stripped = lower.strip_prefix("cli:").unwrap_or(&lower);
    let normalized = match stripped {
        "claude-code" | "claude_code" => "claude".to_string(),
        "antigravity-cli" | "antigravity_cli" => "antigravity".to_string(),
        "gemini-cli" | "gemini_cli" => "gemini".to_string(),
        other => other.to_string(),
    };
    Ok(normalized)
}

fn clean_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

pub(crate) fn resolve_launch_context_with_core(
    core: &wp_core::WpCore,
    client_id: &str,
    project_id: Option<&str>,
    project_path: Option<&str>,
    workflow_id: Option<&str>,
    prompt_text: Option<&str>,
) -> Result<ResolvedLaunchContext, String> {
    let custom_clients = core.list_custom_clients().unwrap_or_default();
    let clean_client_id = resolve_effective_launch_client_id(client_id, &custom_clients)?;
    let pid_opt = clean_opt(project_id);
    let path_opt = clean_opt(project_path);
    let wf_opt = clean_opt(workflow_id);
    let caller_prompt = clean_opt(prompt_text);

    let mut resolved_path = path_opt.clone();
    let mut resolved_prompt = caller_prompt.clone().unwrap_or_default();
    let mut resolved_wf_id = wf_opt.clone().unwrap_or_default();
    let mut resolved_wf_name = String::new();

    if let Some(ref wf_id) = wf_opt {
        if let Some(proj_ref) = pid_opt.clone().or_else(|| path_opt.clone()) {
            match core.build_workflow_launch_prompt(
                wf_id,
                GenerateWorkflowLaunchPromptRequest {
                    project_id: proj_ref,
                    client_id: Some(clean_client_id.clone()),
                },
            ) {
                Ok(resp) => {
                    resolved_wf_id = resp.workflow_id;
                    resolved_wf_name = resp.workflow_name;
                    if caller_prompt.is_none() {
                        resolved_prompt = resp.prompt;
                    }
                    if resolved_path.is_none() {
                        resolved_path = resp.project_local_path;
                    }
                }
                Err(wp_core::WpError::NotFound(_)) if pid_opt.is_none() => {
                    let wf = core.get_workflow(wf_id).map_err(|e| e.to_string())?;
                    resolved_wf_id = wf.id;
                    resolved_wf_name = wf.name;
                }
                Err(err) => return Err(err.to_string()),
            }
        } else {
            let wf = core.get_workflow(wf_id).map_err(|e| e.to_string())?;
            resolved_wf_id = wf.id;
            resolved_wf_name = wf.name;
        }
    } else if let Some(ref pid) = pid_opt {
        if resolved_path.is_none() {
            let proj = core.resolve_project(pid).map_err(|e| e.to_string())?;
            resolved_path = proj.local_path;
        }
    }

    let working_dir = validate_launch_project_dir(resolved_path.as_deref())?;
    let working_dir_display = clean_display_path(&working_dir);

    Ok(ResolvedLaunchContext {
        client_id: clean_client_id,
        working_dir,
        working_dir_display,
        workflow_id: resolved_wf_id,
        workflow_name: resolved_wf_name,
        prompt_text: resolved_prompt,
        custom_clients,
    })
}

pub(crate) async fn resolve_launch_context_via_http_detailed(
    hub_url: &str,
    client_id: &str,
    project_id: Option<&str>,
    project_path: Option<&str>,
    workflow_id: Option<&str>,
    prompt_text: Option<&str>,
) -> Result<ResolvedLaunchContext, HubHttpError> {
    let client = hub_http_client().map_err(HubHttpError::Transport)?;
    let base = normalize_hub_origin(hub_url);
    if base.is_empty() {
        return Err(HubHttpError::Transport("Hub URL is empty".to_string()));
    }

    let custom_clients_resp = client
        .get(format!("{base}/api/v1/registry/clients"))
        .send()
        .await
        .map_err(|e| {
            HubHttpError::Transport(format!("Failed to reach hub registry clients: {e}"))
        })?;
    if !custom_clients_resp.status().is_success() {
        let status = custom_clients_resp.status().as_u16();
        let detail = custom_clients_resp.text().await.unwrap_or_default();
        return Err(HubHttpError::HttpStatus {
            status,
            message: format!("Hub registry clients HTTP {status}: {detail}"),
        });
    }
    let custom_clients = custom_clients_resp
        .json::<Vec<CustomClientEntry>>()
        .await
        .map_err(|e| HubHttpError::HttpStatus {
            status: 502,
            message: format!("Invalid registry clients JSON: {e}"),
        })?;

    let clean_client_id = resolve_effective_launch_client_id(client_id, &custom_clients)
        .map_err(HubHttpError::InvalidInput)?;
    let pid_opt = clean_opt(project_id);
    let path_opt = clean_opt(project_path);
    let wf_opt = clean_opt(workflow_id);
    let caller_prompt = clean_opt(prompt_text);

    let mut resolved_path = path_opt.clone();
    let mut resolved_prompt = caller_prompt.clone().unwrap_or_default();
    let mut resolved_wf_id = wf_opt.clone().unwrap_or_default();
    let mut resolved_wf_name = String::new();

    if let Some(ref wf_id) = wf_opt {
        let encoded_wf_id = encode_url_path_segment(wf_id);
        if let Some(proj_ref) = pid_opt.clone().or_else(|| path_opt.clone()) {
            let resp = client
                .post(format!(
                    "{base}/api/v1/workflows/{encoded_wf_id}/launch-prompt"
                ))
                .json(&GenerateWorkflowLaunchPromptRequest {
                    project_id: proj_ref,
                    client_id: Some(clean_client_id.clone()),
                })
                .send()
                .await
                .map_err(|e| {
                    HubHttpError::Transport(format!("Failed to reach hub launch-prompt: {e}"))
                })?;
            if resp.status().is_success() {
                let data = resp
                    .json::<WorkflowLaunchPromptResponse>()
                    .await
                    .map_err(|e| HubHttpError::HttpStatus {
                        status: 502,
                        message: format!("Invalid launch-prompt JSON: {e}"),
                    })?;
                resolved_wf_id = data.workflow_id;
                resolved_wf_name = data.workflow_name;
                if caller_prompt.is_none() {
                    resolved_prompt = data.prompt;
                }
                if resolved_path.is_none() {
                    resolved_path = data.project_local_path;
                }
            } else if resp.status() == reqwest::StatusCode::NOT_FOUND && pid_opt.is_none() {
                let wf_resp = client
                    .get(format!("{base}/api/v1/workflows/{encoded_wf_id}"))
                    .send()
                    .await
                    .map_err(|e| {
                        HubHttpError::Transport(format!("Failed to reach hub workflow: {e}"))
                    })?;
                if !wf_resp.status().is_success() {
                    let status = wf_resp.status().as_u16();
                    let detail = wf_resp.text().await.unwrap_or_default();
                    return Err(HubHttpError::HttpStatus {
                        status,
                        message: format!("Hub workflow lookup failed with HTTP {status}: {detail}"),
                    });
                }
                let wf = wf_resp.json::<WorkflowConfig>().await.map_err(|e| {
                    HubHttpError::HttpStatus {
                        status: 502,
                        message: format!("Invalid workflow JSON: {e}"),
                    }
                })?;
                resolved_wf_id = wf.id;
                resolved_wf_name = wf.name;
            } else {
                let status = resp.status().as_u16();
                let detail = resp.text().await.unwrap_or_default();
                return Err(HubHttpError::HttpStatus {
                    status,
                    message: format!("Hub launch-prompt HTTP {status}: {detail}"),
                });
            }
        } else {
            let wf_resp = client
                .get(format!("{base}/api/v1/workflows/{encoded_wf_id}"))
                .send()
                .await
                .map_err(|e| {
                    HubHttpError::Transport(format!("Failed to reach hub workflow: {e}"))
                })?;
            if !wf_resp.status().is_success() {
                let status = wf_resp.status().as_u16();
                let detail = wf_resp.text().await.unwrap_or_default();
                return Err(HubHttpError::HttpStatus {
                    status,
                    message: format!("Hub workflow lookup failed with HTTP {status}: {detail}"),
                });
            }
            let wf =
                wf_resp
                    .json::<WorkflowConfig>()
                    .await
                    .map_err(|e| HubHttpError::HttpStatus {
                        status: 502,
                        message: format!("Invalid workflow JSON: {e}"),
                    })?;
            resolved_wf_id = wf.id;
            resolved_wf_name = wf.name;
        }
    } else if let Some(ref pid) = pid_opt {
        if resolved_path.is_none() {
            let encoded_pid = encode_url_path_segment(pid);
            let resp = client
                .get(format!("{base}/api/v1/projects/{encoded_pid}"))
                .send()
                .await
                .map_err(|e| {
                    HubHttpError::Transport(format!("Failed to reach hub project: {e}"))
                })?;
            if !resp.status().is_success() {
                let status = resp.status().as_u16();
                let detail = resp.text().await.unwrap_or_default();
                return Err(HubHttpError::HttpStatus {
                    status,
                    message: format!("Hub project lookup failed with HTTP {status}: {detail}"),
                });
            }
            let proj = resp
                .json::<ProjectDto>()
                .await
                .map_err(|e| HubHttpError::HttpStatus {
                    status: 502,
                    message: format!("Invalid project JSON: {e}"),
                })?;
            resolved_path = proj.local_path;
        }
    }

    let working_dir = validate_launch_project_dir(resolved_path.as_deref())
        .map_err(HubHttpError::InvalidInput)?;
    let working_dir_display = clean_display_path(&working_dir);

    Ok(ResolvedLaunchContext {
        client_id: clean_client_id,
        working_dir,
        working_dir_display,
        workflow_id: resolved_wf_id,
        workflow_name: resolved_wf_name,
        prompt_text: resolved_prompt,
        custom_clients,
    })
}

pub(crate) async fn resolve_launch_context_via_http(
    hub_url: &str,
    client_id: &str,
    project_id: Option<&str>,
    project_path: Option<&str>,
    workflow_id: Option<&str>,
    prompt_text: Option<&str>,
) -> Result<ResolvedLaunchContext, String> {
    resolve_launch_context_via_http_detailed(
        hub_url,
        client_id,
        project_id,
        project_path,
        workflow_id,
        prompt_text,
    )
    .await
    .map_err(|e| e.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaunchAction {
    CliTerminal {
        executable: PathBuf,
        label: String,
        args: Vec<String>,
        note: Option<String>,
    },
    GuiFolder {
        executable: PathBuf,
        label: String,
        note: String,
    },
    DesktopApp {
        target: DesktopLaunchTarget,
        label: String,
        note: String,
    },
    Fallback {
        method: &'static str,
        note: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DesktopLaunchTarget {
    Application(PathBuf),
    #[cfg(target_os = "windows")]
    WindowsAppId(String),
}

#[derive(Clone, Debug)]
pub(crate) struct ClientLaunchPlan {
    pub(crate) client_id: String,
    pub(crate) working_dir: PathBuf,
    pub(crate) working_dir_display: String,
    pub(crate) prompt_text: String,
    pub(crate) action: LaunchAction,
}

#[cfg(any(windows, test))]
pub(crate) fn windows_command_line_utf16_len(program: &OsStr, args: &[&OsStr]) -> usize {
    fn append_arg(out: &mut String, arg: &OsStr, force_quote: bool) {
        let s = arg.to_string_lossy();
        let needs_quote =
            force_quote || s.is_empty() || s.chars().any(|c| c == ' ' || c == '\t' || c == '"');
        if !needs_quote {
            out.push_str(&s);
            return;
        }
        out.push('"');
        let mut backslashes = 0usize;
        for ch in s.chars() {
            if ch == '\\' {
                backslashes += 1;
            } else if ch == '"' {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                backslashes = 0;
                out.push('"');
            } else {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
        for _ in 0..(backslashes * 2) {
            out.push('\\');
        }
        out.push('"');
    }

    let mut cmdline = String::new();
    append_arg(&mut cmdline, program, true);
    for arg in args {
        cmdline.push(' ');
        append_arg(&mut cmdline, arg, false);
    }
    cmdline.encode_utf16().count() + 1
}

fn check_cli_command_budget(
    executable: &Path,
    label: &str,
    working_dir: &Path,
    args: &[String],
    terminal_pref: &str,
) -> Result<bool, String> {
    #[cfg(windows)]
    {
        let cmd =
            build_safe_cli_terminal_command(executable, label, working_dir, args, terminal_pref)?;
        let cmd_args: Vec<&OsStr> = cmd.get_args().collect();
        let utf16_len = windows_command_line_utf16_len(cmd.get_program(), &cmd_args);
        Ok(utf16_len < WINDOWS_MAX_CMDLINE_UTF16_LEN)
    }
    #[cfg(not(windows))]
    {
        let _ = (executable, label, working_dir, terminal_pref);
        let total_len: usize = args.iter().map(|a| a.len()).sum();
        Ok(total_len <= UNIX_PROMPT_CLI_CHAR_BUDGET)
    }
}

pub(crate) fn build_client_launch_plan(
    ctx: &ResolvedLaunchContext,
    custom_cli_command: Option<&str>,
    home: Option<&Path>,
    imported_records: &[ImportedClientRecord],
    use_system_env: bool,
) -> Result<ClientLaunchPlan, String> {
    build_client_launch_plan_with_terminal(
        ctx,
        custom_cli_command,
        home,
        imported_records,
        use_system_env,
        "auto",
    )
}

pub(crate) fn build_client_launch_plan_with_terminal(
    ctx: &ResolvedLaunchContext,
    custom_cli_command: Option<&str>,
    home: Option<&Path>,
    imported_records: &[ImportedClientRecord],
    use_system_env: bool,
    terminal_pref: &str,
) -> Result<ClientLaunchPlan, String> {
    let custom_client_entry = ctx
        .custom_clients
        .iter()
        .find(|c| c.id.eq_ignore_ascii_case(&ctx.client_id));
    let cli_override = clean_opt(custom_cli_command);

    if cli_override.is_some() || custom_client_entry.is_some() {
        let cmd_str = cli_override
            .clone()
            .or_else(|| custom_client_entry.map(|c| c.cli_command.trim().to_string()))
            .unwrap_or_default();
        let label = custom_client_entry
            .map(|c| c.name.clone())
            .unwrap_or_else(|| ctx.client_id.clone());

        if cmd_str.trim().is_empty() {
            return Ok(ClientLaunchPlan {
                client_id: ctx.client_id.clone(),
                working_dir: ctx.working_dir.clone(),
                working_dir_display: ctx.working_dir_display.clone(),
                prompt_text: ctx.prompt_text.clone(),
                action: LaunchAction::Fallback {
                    method: "prompt_only_fallback",
                    note: format!("客户端「{label}」未配置启动命令，请直接复制启动提示词使用。"),
                },
            });
        }
        if cmd_str.chars().any(char::is_control) {
            return Err("customCliCommand contains invalid control characters".to_string());
        }

        let Some(exe) = resolve_custom_cli_executable(&cmd_str, home, use_system_env) else {
            return Ok(ClientLaunchPlan {
                client_id: ctx.client_id.clone(),
                working_dir: ctx.working_dir.clone(),
                working_dir_display: ctx.working_dir_display.clone(),
                prompt_text: ctx.prompt_text.clone(),
                action: LaunchAction::Fallback {
                    method: "not_installed_fallback",
                    note: format!(
                        "未找到客户端「{label}」的可执行命令「{cmd_str}」，请检查路径或复制启动提示词。"
                    ),
                },
            });
        };

        let template = custom_client_entry
            .map(|c| c.launch_args_template.as_str())
            .unwrap_or("");
        let (args, injected_prompt) = if !template.trim().is_empty() {
            let (rendered, injected) = render_launch_args_template(
                template,
                &ctx.working_dir_display,
                &ctx.prompt_text,
                &ctx.workflow_id,
                &ctx.workflow_name,
            )?;
            let fits =
                check_cli_command_budget(&exe, &label, &ctx.working_dir, &rendered, terminal_pref)?;
            if !fits {
                return Ok(ClientLaunchPlan {
                    client_id: ctx.client_id.clone(),
                    working_dir: ctx.working_dir.clone(),
                    working_dir_display: ctx.working_dir_display.clone(),
                    prompt_text: ctx.prompt_text.clone(),
                    action: LaunchAction::Fallback {
                        method: "prompt_only_fallback",
                        note: "启动提示词或参数展开后超过系统命令行长度限制，请复制下方提示词并在客户端中粘贴，或调用 MCP 工具 workflow_get_for_project。".to_string(),
                    },
                });
            }
            (rendered, injected)
        } else if !ctx.prompt_text.is_empty() {
            let candidate = vec![ctx.prompt_text.clone()];
            match check_cli_command_budget(
                &exe,
                &label,
                &ctx.working_dir,
                &candidate,
                terminal_pref,
            ) {
                Ok(true) => (candidate, true),
                Ok(false) => (Vec::new(), false),
                Err(_) => (Vec::new(), false),
            }
        } else {
            (Vec::new(), false)
        };

        let note = if !injected_prompt && !ctx.prompt_text.is_empty() {
            Some("已打开客户端；启动提示词已生成，请直接粘贴或调用 MCP 工具 workflow_get_for_project。".to_string())
        } else {
            None
        };

        return Ok(ClientLaunchPlan {
            client_id: ctx.client_id.clone(),
            working_dir: ctx.working_dir.clone(),
            working_dir_display: ctx.working_dir_display.clone(),
            prompt_text: ctx.prompt_text.clone(),
            action: LaunchAction::CliTerminal {
                executable: exe,
                label,
                args,
                note,
            },
        });
    }

    // Look up imported custom CLI (`cli:custom:<id>`) BEFORE built-in alias matching.
    let imported_custom_cli = {
        let lower_id = ctx.client_id.to_ascii_lowercase();
        strip_custom_client_prefix(&lower_id).and_then(|slug| {
            imported_records.iter().find(|r| {
                is_cli_path_record(r)
                    && r.cli_kind.as_deref() == Some("custom")
                    && r.id.eq_ignore_ascii_case(slug)
            })
        })
    };
    if let Some(rec) = imported_custom_cli {
        let exe_opt = resolve_custom_cli_executable(&rec.file_path, home, use_system_env);
        let Some(exe) = exe_opt else {
            return Ok(ClientLaunchPlan {
                client_id: ctx.client_id.clone(),
                working_dir: ctx.working_dir.clone(),
                working_dir_display: ctx.working_dir_display.clone(),
                prompt_text: ctx.prompt_text.clone(),
                action: LaunchAction::Fallback {
                    method: "not_installed_fallback",
                    note: format!(
                        "未找到自定义 CLI「{}」的可执行文件「{}」，请检查路径或复制启动提示词。",
                        rec.label, rec.file_path
                    ),
                },
            });
        };
        let (args, injected_prompt) = if !ctx.prompt_text.is_empty() {
            let candidate = vec![ctx.prompt_text.clone()];
            match check_cli_command_budget(
                &exe,
                &rec.label,
                &ctx.working_dir,
                &candidate,
                terminal_pref,
            ) {
                Ok(true) => (candidate, true),
                Ok(false) | Err(_) => (Vec::new(), false),
            }
        } else {
            (Vec::new(), false)
        };
        let note = if !injected_prompt && !ctx.prompt_text.is_empty() {
            Some("已打开自定义 CLI；启动提示词已生成，请直接粘贴或调用 MCP 工具 workflow_get_for_project。".to_string())
        } else {
            None
        };
        return Ok(ClientLaunchPlan {
            client_id: ctx.client_id.clone(),
            working_dir: ctx.working_dir.clone(),
            working_dir_display: ctx.working_dir_display.clone(),
            prompt_text: ctx.prompt_text.clone(),
            action: LaunchAction::CliTerminal {
                executable: exe,
                label: rec.label.clone(),
                args,
                note,
            },
        });
    }

    match ctx.client_id.as_str() {
        "antigravity" => {
            if let Some(exe) = find_antigravity_binary(home, use_system_env) {
                return Ok(ClientLaunchPlan {
                    client_id: ctx.client_id.clone(),
                    working_dir: ctx.working_dir.clone(),
                    working_dir_display: ctx.working_dir_display.clone(),
                    prompt_text: ctx.prompt_text.clone(),
                    action: LaunchAction::GuiFolder {
                        executable: exe,
                        label: "Antigravity".to_string(),
                        note: "已使用 Antigravity 打开项目目录。请粘贴已复制的启动提示词，或直接在对话中调用 MCP 工具 workflow_get_for_project。".to_string(),
                    },
                });
            }
            Ok(ClientLaunchPlan {
                client_id: ctx.client_id.clone(),
                working_dir: ctx.working_dir.clone(),
                working_dir_display: ctx.working_dir_display.clone(),
                prompt_text: ctx.prompt_text.clone(),
                action: LaunchAction::Fallback {
                    method: "not_installed_fallback",
                    note:
                        "未检测到 Antigravity IDE 或 agy CLI，请先安装或手动打开目录并粘贴提示词。"
                            .to_string(),
                },
            })
        }
        "codex" => {
            let override_rec = imported_records
                .iter()
                .find(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some("codex"));
            let cli_bin = override_rec
                .map(|r| PathBuf::from(&r.file_path))
                .filter(|p| p.is_file())
                .or_else(|| find_home_cli_binary(home, "codex"))
                .or_else(|| {
                    use_system_env
                        .then(|| discover_cli_binary("codex", None))
                        .flatten()
                });
            if let Some(exe) = cli_bin {
                let base_args = vec!["-C".to_string(), ctx.working_dir_display.clone()];
                let (args, note) = if !ctx.prompt_text.is_empty() {
                    let mut with_prompt = base_args.clone();
                    with_prompt.push(ctx.prompt_text.clone());
                    if check_cli_command_budget(
                        &exe,
                        "Codex CLI",
                        &ctx.working_dir,
                        &with_prompt,
                        terminal_pref,
                    )? {
                        (with_prompt, None)
                    } else {
                        (
                            base_args,
                            Some("启动提示词超过 Windows/系统命令行长度限制，已打开 Codex CLI；请直接粘贴 promptText 中的提示词，或调用 MCP 工具 workflow_get_for_project。".to_string()),
                        )
                    }
                } else {
                    (base_args, None)
                };
                return Ok(ClientLaunchPlan {
                    client_id: ctx.client_id.clone(),
                    working_dir: ctx.working_dir.clone(),
                    working_dir_display: ctx.working_dir_display.clone(),
                    prompt_text: ctx.prompt_text.clone(),
                    action: LaunchAction::CliTerminal {
                        executable: exe,
                        label: "Codex CLI".to_string(),
                        args,
                        note,
                    },
                });
            }
            if use_system_env {
                if let Some(h) = home {
                    if let Some(target) = super::agents::find_codex_app_installation(h) {
                        let mapped = match target {
                            super::DesktopAppTarget::Application(p) => {
                                DesktopLaunchTarget::Application(p)
                            }
                            #[cfg(target_os = "windows")]
                            super::DesktopAppTarget::WindowsAppId(id) => {
                                DesktopLaunchTarget::WindowsAppId(id)
                            }
                        };
                        return Ok(ClientLaunchPlan {
                            client_id: ctx.client_id.clone(),
                            working_dir: ctx.working_dir.clone(),
                            working_dir_display: ctx.working_dir_display.clone(),
                            prompt_text: ctx.prompt_text.clone(),
                            action: LaunchAction::DesktopApp {
                                target: mapped,
                                label: "Codex Desktop".to_string(),
                                note: "已启动 Codex 桌面端，请打开项目目录并粘贴启动提示词。"
                                    .to_string(),
                            },
                        });
                    }
                }
            }
            Ok(ClientLaunchPlan {
                client_id: ctx.client_id.clone(),
                working_dir: ctx.working_dir.clone(),
                working_dir_display: ctx.working_dir_display.clone(),
                prompt_text: ctx.prompt_text.clone(),
                action: LaunchAction::Fallback {
                    method: "not_installed_fallback",
                    note: "未检测到 Codex CLI 或 Codex 桌面端，请先安装或复制提示词手动启动。"
                        .to_string(),
                },
            })
        }
        "claude" => {
            let override_rec = imported_records
                .iter()
                .find(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some("claude"));
            let cli_bin = override_rec
                .map(|r| PathBuf::from(&r.file_path))
                .filter(|p| p.is_file())
                .or_else(|| find_home_cli_binary(home, "claude"))
                .or_else(|| {
                    use_system_env
                        .then(|| discover_cli_binary("claude", None))
                        .flatten()
                });
            if let Some(exe) = cli_bin {
                let (args, note) = if !ctx.prompt_text.is_empty() {
                    let with_prompt = vec![ctx.prompt_text.clone()];
                    if check_cli_command_budget(
                        &exe,
                        "Claude Code",
                        &ctx.working_dir,
                        &with_prompt,
                        terminal_pref,
                    )? {
                        (with_prompt, None)
                    } else {
                        (
                            Vec::new(),
                            Some("启动提示词超过 Windows/系统命令行长度限制，已打开 Claude Code；请直接粘贴 promptText 中的提示词，或调用 MCP 工具 workflow_get_for_project。".to_string()),
                        )
                    }
                } else {
                    (Vec::new(), None)
                };
                return Ok(ClientLaunchPlan {
                    client_id: ctx.client_id.clone(),
                    working_dir: ctx.working_dir.clone(),
                    working_dir_display: ctx.working_dir_display.clone(),
                    prompt_text: ctx.prompt_text.clone(),
                    action: LaunchAction::CliTerminal {
                        executable: exe,
                        label: "Claude Code".to_string(),
                        args,
                        note,
                    },
                });
            }
            if let Some(desktop) = find_claude_desktop_app_path(home, use_system_env) {
                return Ok(ClientLaunchPlan {
                    client_id: ctx.client_id.clone(),
                    working_dir: ctx.working_dir.clone(),
                    working_dir_display: ctx.working_dir_display.clone(),
                    prompt_text: ctx.prompt_text.clone(),
                    action: LaunchAction::DesktopApp {
                        target: DesktopLaunchTarget::Application(desktop),
                        label: "Claude Desktop".to_string(),
                        note: "已启动 Claude Desktop，请打开项目目录并粘贴启动提示词。".to_string(),
                    },
                });
            }
            Ok(ClientLaunchPlan {
                client_id: ctx.client_id.clone(),
                working_dir: ctx.working_dir.clone(),
                working_dir_display: ctx.working_dir_display.clone(),
                prompt_text: ctx.prompt_text.clone(),
                action: LaunchAction::Fallback {
                    method: "not_installed_fallback",
                    note:
                        "未检测到 Claude Code CLI 或 Claude Desktop，请先安装或复制提示词手动启动。"
                            .to_string(),
                },
            })
        }
        "gemini" => {
            let override_rec = imported_records
                .iter()
                .find(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some("gemini"));
            let cli_bin = override_rec
                .map(|r| PathBuf::from(&r.file_path))
                .filter(|p| p.is_file())
                .or_else(|| find_home_cli_binary(home, "gemini"))
                .or_else(|| {
                    use_system_env
                        .then(|| discover_cli_binary("gemini", None))
                        .flatten()
                });
            if let Some(exe) = cli_bin {
                let (args, note) = if !ctx.prompt_text.is_empty() {
                    let with_prompt = vec!["-i".to_string(), ctx.prompt_text.clone()];
                    if check_cli_command_budget(
                        &exe,
                        "Gemini CLI",
                        &ctx.working_dir,
                        &with_prompt,
                        terminal_pref,
                    )? {
                        (with_prompt, None)
                    } else {
                        (
                            Vec::new(),
                            Some("启动提示词超过 Windows/系统命令行长度限制，已打开 Gemini CLI；请直接粘贴 promptText 中的提示词，或调用 MCP 工具 workflow_get_for_project。".to_string()),
                        )
                    }
                } else {
                    (Vec::new(), None)
                };
                return Ok(ClientLaunchPlan {
                    client_id: ctx.client_id.clone(),
                    working_dir: ctx.working_dir.clone(),
                    working_dir_display: ctx.working_dir_display.clone(),
                    prompt_text: ctx.prompt_text.clone(),
                    action: LaunchAction::CliTerminal {
                        executable: exe,
                        label: "Gemini CLI".to_string(),
                        args,
                        note,
                    },
                });
            }
            Ok(ClientLaunchPlan {
                client_id: ctx.client_id.clone(),
                working_dir: ctx.working_dir.clone(),
                working_dir_display: ctx.working_dir_display.clone(),
                prompt_text: ctx.prompt_text.clone(),
                action: LaunchAction::Fallback {
                    method: "not_installed_fallback",
                    note: "未检测到 Gemini CLI，请先安装或复制提示词手动启动。".to_string(),
                },
            })
        }
        "t3" => Ok(ClientLaunchPlan {
            client_id: ctx.client_id.clone(),
            working_dir: ctx.working_dir.clone(),
            working_dir_display: ctx.working_dir_display.clone(),
            prompt_text: ctx.prompt_text.clone(),
            action: LaunchAction::Fallback {
                method: "prompt_only_fallback",
                note: "T3 为网页/纯文本客户端，请复制生成的启动提示词并粘贴到 T3 对话中。"
                    .to_string(),
            },
        }),
        other => Err(format!(
            "Unknown client '{other}'. Register it as a custom client or provide customCliCommand."
        )),
    }
}

fn spawn_gui_folder_launch(
    executable: &Path,
    label: &str,
    project_dir: &Path,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let ext = executable
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat") {
            let (literal_exe, literal_args) =
                super::agents::windows_literal_cli_invocation(executable, &[])?;
            let mut cmd = Command::new(literal_exe);
            cmd.args(literal_args)
                .arg(project_dir)
                .current_dir(project_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            configure_background_command(&mut cmd);
            return cmd
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Failed to start {label}: {e}"));
        }
        let mut cmd = Command::new(executable);
        cmd.arg(project_dir)
            .current_dir(project_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        configure_background_command(&mut cmd);
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to start {label}: {e}"))
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = if let Some(bundle) = executable
            .ancestors()
            .find(|p| p.extension().and_then(|v| v.to_str()) == Some("app"))
        {
            let mut c = Command::new("open");
            c.arg("-a").arg(bundle);
            c
        } else {
            Command::new(executable)
        };
        cmd.arg(project_dir)
            .current_dir(project_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        configure_background_command(&mut cmd);
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to start {label}: {e}"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let mut cmd = Command::new(executable);
        cmd.arg(project_dir)
            .current_dir(project_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        configure_background_command(&mut cmd);
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to start {label}: {e}"))
    }
}

pub(crate) fn build_safe_cli_terminal_command(
    executable: &Path,
    label: &str,
    working_dir: &Path,
    arguments: &[String],
    terminal_pref: &str,
) -> Result<Command, String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

        let (literal_exe, literal_args) = if arguments.is_empty() {
            match super::agents::windows_literal_cli_invocation(executable, arguments) {
                Ok(pair) => pair,
                Err(_) => (executable.to_path_buf(), Vec::new()),
            }
        } else {
            super::agents::windows_literal_cli_invocation(executable, arguments)?
        };
        let encoded_args = super::agents::windows_encoded_cli_launch_arguments(
            &literal_exe,
            working_dir,
            &literal_args,
            "powershell",
        );
        let powershell = super::agents::windows_powershell_executable();

        let use_wt = terminal_pref == "windows-terminal"
            && super::agents::program_on_path("wt.exe").is_some();
        let mut command = if use_wt {
            let wt = super::agents::program_on_path("wt.exe")
                .ok_or_else(|| format!("Failed to start {label}: Windows Terminal not found"))?;
            let mut c = Command::new(wt);
            c.args(["-d", &working_dir.to_string_lossy(), "--"])
                .arg(&powershell);
            c
        } else {
            let mut c = Command::new(&powershell);
            c.creation_flags(CREATE_NEW_CONSOLE);
            c
        };
        command.args(encoded_args);
        command.current_dir(working_dir);
        Ok(command)
    }
    #[cfg(target_os = "macos")]
    {
        let invocation = std::iter::once(super::agents::shell_single_quote(
            &executable.to_string_lossy(),
        ))
        .chain(
            arguments
                .iter()
                .map(|a| super::agents::shell_single_quote(a)),
        )
        .collect::<Vec<_>>()
        .join(" ");
        let full = format!(
            "cd {} && exec {}",
            super::agents::shell_single_quote(&working_dir.to_string_lossy()),
            invocation
        );
        let escaped = full.replace('\\', "\\\\").replace('"', "\\\"");
        let script = match terminal_pref {
            "iterm2" => format!(
                "tell application \"iTerm2\"\nactivate\nset newWindow to (create window with default profile)\ntell current session of newWindow\nwrite text \"{escaped}\"\nend tell\nend tell"
            ),
            "ghostty" => format!(
                "tell application \"Ghostty\"\nactivate\nset surfaceConfig to new surface configuration\nset initial input of surfaceConfig to \"{escaped}\\n\"\nnew window with configuration surfaceConfig\nend tell"
            ),
            _ => format!("tell application \"Terminal\"\nactivate\ndo script \"{escaped}\"\nend tell"),
        };
        let mut command = Command::new("osascript");
        command.args(["-e", &script]);
        Ok(command)
    }
    #[cfg(target_os = "linux")]
    {
        let definitions = super::agents::linux_terminal_definitions();
        for &(id, program, prefix_args, _) in definitions {
            if terminal_pref != "auto" && id != terminal_pref {
                continue;
            }
            if super::agents::program_on_path(program).is_none() {
                continue;
            }
            let mut command = Command::new(program);
            command
                .args(prefix_args)
                .arg(executable)
                .args(arguments)
                .current_dir(working_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            return Ok(command);
        }
        Err(format!(
            "Failed to start {label}: no available terminal emulator found"
        ))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = (executable, working_dir, arguments, terminal_pref);
        Err(format!(
            "The current platform does not support launching {label}"
        ))
    }
}

fn spawn_safe_cli_terminal(
    executable: &Path,
    label: &str,
    working_dir: &Path,
    arguments: &[String],
    terminal_pref: &str,
) -> Result<(), String> {
    let mut cmd =
        build_safe_cli_terminal_command(executable, label, working_dir, arguments, terminal_pref)?;
    #[cfg(target_os = "macos")]
    {
        let output = cmd
            .output()
            .map_err(|e| format!("Failed to start {label} terminal: {e}"))?;
        if output.status.success() {
            Ok(())
        } else {
            let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(format!("Failed to start {label} terminal: {detail}"))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to start {label}: {e}"))
    }
}

fn execute_client_launch_plan(
    plan: ClientLaunchPlan,
    terminal_pref: &str,
) -> Result<WorkflowLaunchClientResultDto, String> {
    match plan.action {
        LaunchAction::CliTerminal {
            executable,
            label,
            args,
            note,
        } => {
            spawn_safe_cli_terminal(&executable, &label, &plan.working_dir, &args, terminal_pref)?;
            Ok(WorkflowLaunchClientResultDto {
                launched: true,
                client_id: plan.client_id,
                method: "cli_terminal".to_string(),
                working_dir: plan.working_dir_display,
                prompt_text: plan.prompt_text,
                note,
            })
        }
        LaunchAction::GuiFolder {
            executable,
            label,
            note,
        } => {
            spawn_gui_folder_launch(&executable, &label, &plan.working_dir)?;
            Ok(WorkflowLaunchClientResultDto {
                launched: true,
                client_id: plan.client_id,
                method: "ide_window".to_string(),
                working_dir: plan.working_dir_display,
                prompt_text: plan.prompt_text,
                note: Some(note),
            })
        }
        LaunchAction::DesktopApp {
            target,
            label,
            note,
        } => {
            match target {
                DesktopLaunchTarget::Application(path) => {
                    super::agents::launch_desktop_agent(&path, &label)?;
                }
                #[cfg(target_os = "windows")]
                DesktopLaunchTarget::WindowsAppId(app_id) => {
                    super::agents::launch_windows_store_app(&app_id, &label)?;
                }
            }
            Ok(WorkflowLaunchClientResultDto {
                launched: true,
                client_id: plan.client_id,
                method: "ide_window".to_string(),
                working_dir: plan.working_dir_display,
                prompt_text: plan.prompt_text,
                note: Some(note),
            })
        }
        LaunchAction::Fallback { method, note } => Ok(WorkflowLaunchClientResultDto {
            launched: false,
            client_id: plan.client_id,
            method: method.to_string(),
            working_dir: plan.working_dir_display,
            prompt_text: plan.prompt_text,
            note: Some(note),
        }),
    }
}

pub(crate) async fn resolve_launch_context_for_states(
    core_state: &WpCoreState,
    hub_state: &WpHubState,
    client_id: &str,
    project_id: Option<&str>,
    project_path: Option<&str>,
    workflow_id: Option<&str>,
    prompt_text: Option<&str>,
) -> Result<ResolvedLaunchContext, String> {
    let embedded = hub_state.running.lock().await.is_some();

    if !embedded {
        match resolve_launch_context_via_http_detailed(
            &hub_state.url,
            client_id,
            project_id,
            project_path,
            workflow_id,
            prompt_text,
        )
        .await
        {
            Ok(ctx) => return Ok(ctx),
            Err(HubHttpError::Transport(_)) => {}
            Err(err) => return Err(err.to_string()),
        }
    }

    let core = core_state.core()?;
    let cid = client_id.to_string();
    let pid = project_id.map(ToOwned::to_owned);
    let ppath = project_path.map(ToOwned::to_owned);
    let wfid = workflow_id.map(ToOwned::to_owned);
    let ptxt = prompt_text.map(ToOwned::to_owned);
    tauri::async_runtime::spawn_blocking(move || {
        resolve_launch_context_with_core(
            &core,
            &cid,
            pid.as_deref(),
            ppath.as_deref(),
            wfid.as_deref(),
            ptxt.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("Context resolution task failed: {e}"))?
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_workflow_launch_client(
    _app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    core_state: tauri::State<'_, WpCoreState>,
    hub_state: tauri::State<'_, WpHubState>,
    client_id: String,
    project_id: Option<String>,
    project_path: Option<String>,
    workflow_id: Option<String>,
    prompt_text: Option<String>,
    custom_cli_command: Option<String>,
) -> Result<WorkflowLaunchClientResultDto, String> {
    let config: GuiConfigFile = gui_config_state.snapshot()?;
    let terminal_pref = super::agents::normalize_agent_terminal(&config.default_terminal);
    let ctx = resolve_launch_context_for_states(
        &core_state,
        &hub_state,
        &client_id,
        project_id.as_deref(),
        project_path.as_deref(),
        workflow_id.as_deref(),
        prompt_text.as_deref(),
    )
    .await?;

    let custom_cmd_clone = custom_cli_command.clone();
    let terminal_pref_clone = terminal_pref.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let imported_records = registry_path()
            .map(|p| load_imported_clients_from(&p))
            .unwrap_or_default();
        let home = home_directory();
        let plan = build_client_launch_plan_with_terminal(
            &ctx,
            custom_cmd_clone.as_deref(),
            home.as_deref(),
            &imported_records,
            true,
            &terminal_pref_clone,
        )?;
        execute_client_launch_plan(plan, &terminal_pref_clone)
    })
    .await
    .map_err(|e| format!("Client launch task failed: {e}"))?
}
