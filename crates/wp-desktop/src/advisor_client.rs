use super::{
    auth_dir_path_for_core, build_http_client_with_proxy, configure_background_command,
    core_base_dir, effective_agent_api_key, managed_core_loopback_origin, managed_core_tls_enabled,
    GuiConfigFile, GuiConfigState, APP_USER_AGENT,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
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
const MAX_STDERR_CAPTURE_BYTES: usize = 16 * 1024;
const MAX_CODEX_CATALOG_BYTES: u64 = 8 * 1024 * 1024;
const API_STREAM_TIMEOUT_SECS: u64 = 300;
const CLI_STREAM_TIMEOUT_SECS: u64 = 600;
const CLI_VERSION_TIMEOUT_SECS: u64 = 10;

const RECORD_KIND_CLI_PATH: &str = "cli_path";
const BUILTIN_CLI_KINDS: [&str; 3] = ["codex", "claude", "gemini"];

#[derive(Default)]
pub(crate) struct AdvisorClientState {
    active_streams: Mutex<HashMap<String, CancellationToken>>,
    active_child_pids: Mutex<HashMap<String, u32>>,
}

impl AdvisorClientState {
    fn register_stream(&self, stream_id: &str, token: CancellationToken) -> Result<(), String> {
        let mut guard = self
            .active_streams
            .lock()
            .map_err(|_| "Advisor stream registry unavailable".to_string())?;
        guard.insert(stream_id.to_string(), token);
        Ok(())
    }

    fn register_child_pid(&self, stream_id: &str, pid: u32) {
        if let Ok(mut guard) = self.active_child_pids.lock() {
            guard.insert(stream_id.to_string(), pid);
        }
    }

    fn clear_child_pid(&self, stream_id: &str) {
        if let Ok(mut guard) = self.active_child_pids.lock() {
            guard.remove(stream_id);
        }
    }

    fn remove_stream(&self, stream_id: &str) {
        if let Ok(mut guard) = self.active_streams.lock() {
            guard.remove(stream_id);
        }
        self.clear_child_pid(stream_id);
    }

    fn abort_stream(&self, stream_id: &str) -> Result<bool, String> {
        let cancelled = {
            let mut guard = self
                .active_streams
                .lock()
                .map_err(|_| "Advisor stream registry unavailable".to_string())?;
            if let Some(tok) = guard.remove(stream_id) {
                tok.cancel();
                true
            } else {
                false
            }
        };
        let pid = self
            .active_child_pids
            .lock()
            .ok()
            .and_then(|mut guard| guard.remove(stream_id));
        if let Some(pid) = pid {
            terminate_pid_tree(pid);
        }
        Ok(cancelled || pid.is_some())
    }

    pub(crate) fn shutdown(&self) {
        if let Ok(mut guard) = self.active_streams.lock() {
            for (_, token) in guard.drain() {
                token.cancel();
            }
        }
        if let Ok(mut guard) = self.active_child_pids.lock() {
            for (_, pid) in guard.drain() {
                terminate_pid_tree(pid);
            }
        }
    }
}

fn configure_background_tokio_command(command: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.kill_on_drop(true);
}

fn terminate_pid_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        configure_background_command(&mut cmd);
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = cmd.status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportedClientRecord {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) file_path: String,
    pub(crate) format: String,
    pub(crate) detected_protocol: String,
    pub(crate) created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) record_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cli_kind: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdvisorBackendDto {
    pub(crate) id: String,
    pub(crate) source_kind: String, // "agent_cli" | "ecpa_kernel" | "ecpa_oauth" | "acp_account" | "local_file"
    pub(crate) mode: String,        // "cli" | "api"
    pub(crate) cli_kind: Option<String>, // "codex" | "claude" | "gemini" | "custom"
    pub(crate) cli_path: Option<String>,
    pub(crate) supports_reasoning: bool,
    pub(crate) reasoning_levels: Vec<String>,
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
    #[serde(default)]
    pub(crate) reasoning_effort: Option<String>,
    #[serde(default)]
    pub(crate) cwd: Option<String>,
    #[serde(default)]
    pub(crate) scope_paths: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AdvisorStreamEventPayload {
    stream_id: String,
    kind: String, // "delta" | "reasoning" | "tool" | "done" | "error"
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

pub(crate) fn registry_path() -> Result<PathBuf, String> {
    Ok(core_base_dir()?.join(REGISTRY_FILE_NAME))
}

pub(crate) fn load_imported_clients_from(path: &Path) -> Vec<ImportedClientRecord> {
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

pub(crate) fn is_cli_path_record(rec: &ImportedClientRecord) -> bool {
    rec.record_kind.as_deref() == Some(RECORD_KIND_CLI_PATH)
}

pub(crate) fn clean_display_path(path: &Path) -> String {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = canon.to_string_lossy().into_owned();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

pub(crate) fn home_directory() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    }
}

fn normalize_base_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

pub(crate) fn read_non_empty_str(val: Option<&Value>) -> Option<String> {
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

fn push_unique_model(models: &mut Vec<String>, seen: &mut HashSet<String>, m: &str) {
    let clean = m.trim();
    if !clean.is_empty() && seen.insert(clean.to_string()) {
        models.push(clean.to_string());
    }
}

fn reasoning_levels_for_cli(cli_kind: &str) -> Vec<String> {
    match cli_kind {
        "claude" => vec!["auto", "low", "medium", "high", "max"]
            .into_iter()
            .map(String::from)
            .collect(),
        "gemini" => vec!["auto", "none", "low", "medium", "high"]
            .into_iter()
            .map(String::from)
            .collect(),
        _ => vec!["auto", "none", "low", "medium", "high", "xhigh"]
            .into_iter()
            .map(String::from)
            .collect(),
    }
}

fn reasoning_levels_for_protocol(protocol: &str) -> Vec<String> {
    match protocol.trim().to_ascii_lowercase().as_str() {
        "anthropic" | "claude" => vec!["auto", "low", "medium", "high", "max"]
            .into_iter()
            .map(String::from)
            .collect(),
        "gemini" => vec!["auto", "none", "low", "medium", "high"]
            .into_iter()
            .map(String::from)
            .collect(),
        _ => vec!["auto", "none", "low", "medium", "high", "xhigh"]
            .into_iter()
            .map(String::from)
            .collect(),
    }
}

fn normalize_cli_kind(raw: &str) -> Result<&'static str, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "codex" => Ok("codex"),
        "claude" | "claude-code" | "claude_code" => Ok("claude"),
        "gemini" | "gemini-cli" | "gemini_cli" => Ok("gemini"),
        "custom" => Ok("custom"),
        other => Err(format!(
            "Unsupported CLI kind '{other}'. Expected codex, claude, gemini, or custom."
        )),
    }
}

fn normalize_reasoning_effort(raw: Option<&str>) -> Option<String> {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "auto" | "default" => None,
        "none" | "off" | "0" => Some("none".to_string()),
        "low" => Some("low".to_string()),
        "medium" | "med" => Some("medium".to_string()),
        "high" => Some("high".to_string()),
        "xhigh" | "extra_high" | "extra-high" => Some("xhigh".to_string()),
        "max" => Some("max".to_string()),
        _ => {
            if trimmed.len() <= 64 && !trimmed.chars().any(char::is_control) {
                Some(trimmed.to_string())
            } else {
                None
            }
        }
    }
}

fn effective_max_tokens_for_reasoning(requested: u32, effort: Option<&str>) -> u32 {
    match effort {
        Some("minimal") => requested.max(2048),
        Some("low") => requested.max(4096),
        Some("medium") => requested.max(8192),
        Some("high") => requested.max(16384),
        Some("xhigh") | Some("max") | Some("ultra") => requested.max(32768),
        _ => requested,
    }
}

pub(crate) fn find_in_path(names: &[&str]) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn read_codex_cli_path_hint_from_config(codex_dir: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(codex_dir.join("config.toml")).ok()?;
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let toml_val: toml::Value = toml::from_str(stripped).ok()?;
    let json_val = serde_json::to_value(&toml_val).ok()?;
    let hint = json_val
        .pointer("/mcp_servers/node_repl/env/CODEX_CLI_PATH")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let p = PathBuf::from(hint);
    p.is_file().then_some(p)
}

pub(crate) fn home_cli_binary_candidates(home: &Path, cli_kind: &str) -> Vec<PathBuf> {
    match cli_kind {
        "codex" => vec![
            home.join(".local/bin/codex.exe"),
            home.join(".local/bin/codex.cmd"),
            home.join(".local/bin/codex"),
            home.join(".codex/plugins/.plugin-appserver/codex.exe"),
            home.join(".codex/plugins/.plugin-appserver/codex"),
            home.join(".npm-global/bin/codex"),
        ],
        "claude" => vec![
            home.join(".local/bin/claude.exe"),
            home.join(".local/bin/claude.cmd"),
            home.join(".local/bin/claude"),
            home.join(".claude/local/claude.exe"),
            home.join(".claude/local/claude"),
            home.join(".claude/local/node_modules/.bin/claude.cmd"),
            home.join(".npm-global/bin/claude"),
        ],
        "gemini" => vec![
            home.join(".local/bin/gemini.exe"),
            home.join(".local/bin/gemini.cmd"),
            home.join(".local/bin/gemini"),
            home.join(".npm-global/bin/gemini"),
        ],
        _ => Vec::new(),
    }
}

pub(crate) fn find_home_cli_binary(home: Option<&Path>, cli_kind: &str) -> Option<PathBuf> {
    let h = home?;
    home_cli_binary_candidates(h, cli_kind)
        .into_iter()
        .find(|p| p.is_file())
}

pub(crate) fn discover_cli_binary(cli_kind: &str, custom_override: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = custom_override.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        if p.is_file() {
            return Some(p);
        }
    }

    let path_candidates: &[&str] = match cli_kind {
        "codex" => {
            #[cfg(windows)]
            {
                &["codex.exe", "codex.cmd", "codex.bat", "codex"]
            }
            #[cfg(not(windows))]
            {
                &["codex"]
            }
        }
        "claude" => {
            #[cfg(windows)]
            {
                &["claude.exe", "claude.cmd", "claude.bat", "claude"]
            }
            #[cfg(not(windows))]
            {
                &["claude"]
            }
        }
        "gemini" => {
            #[cfg(windows)]
            {
                &["gemini.exe", "gemini.cmd", "gemini.bat", "gemini"]
            }
            #[cfg(not(windows))]
            {
                &["gemini"]
            }
        }
        _ => return None,
    };

    if let Some(found) = find_in_path(path_candidates) {
        return Some(found);
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    let home = home_directory();
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let app_data = std::env::var_os("APPDATA").map(PathBuf::from);

    match cli_kind {
        "codex" => {
            if let Some(env_path) = std::env::var_os("CODEX_CLI_PATH") {
                candidates.push(PathBuf::from(env_path));
            }
            if let Some(ref h) = home {
                let codex_dir = h.join(".codex");
                candidates.extend(home_cli_binary_candidates(h, "codex"));
                if let Some(hint) = read_codex_cli_path_hint_from_config(&codex_dir) {
                    candidates.push(hint);
                }
            }
            if let Some(ref lad) = local_app_data {
                let openai_codex = lad.join("OpenAI").join("Codex");
                candidates.push(openai_codex.join("codex.exe"));
                candidates.push(openai_codex.join("bin").join("codex.exe"));
                candidates.push(openai_codex.join("app").join("resources").join("codex.exe"));
                if let Ok(entries) = fs::read_dir(&openai_codex) {
                    for entry in entries.flatten().take(12) {
                        let sub = entry.path();
                        if sub.is_dir() {
                            candidates.push(sub.join("codex.exe"));
                            candidates.push(sub.join("resources").join("codex.exe"));
                        }
                    }
                }
            }
            if let Some(ref ad) = app_data {
                candidates.push(ad.join("npm").join("codex.cmd"));
                candidates.push(ad.join("npm").join("codex.exe"));
            }
            #[cfg(not(windows))]
            {
                candidates.push(PathBuf::from("/opt/homebrew/bin/codex"));
                candidates.push(PathBuf::from("/usr/local/bin/codex"));
            }
        }
        "claude" => {
            if let Some(ref h) = home {
                candidates.extend(home_cli_binary_candidates(h, "claude"));
            }
            if let Some(ref ad) = app_data {
                candidates.push(ad.join("npm").join("claude.cmd"));
                candidates.push(ad.join("npm").join("claude.exe"));
            }
            if let Some(ref lad) = local_app_data {
                candidates.push(lad.join("Programs").join("claude").join("claude.exe"));
            }
            #[cfg(not(windows))]
            {
                candidates.push(PathBuf::from("/opt/homebrew/bin/claude"));
                candidates.push(PathBuf::from("/usr/local/bin/claude"));
            }
        }
        "gemini" => {
            if let Some(ref ad) = app_data {
                candidates.push(ad.join("npm").join("gemini.cmd"));
                candidates.push(ad.join("npm").join("gemini.exe"));
            }
            if let Some(ref h) = home {
                candidates.extend(home_cli_binary_candidates(h, "gemini"));
            }
            #[cfg(not(windows))]
            {
                candidates.push(PathBuf::from("/opt/homebrew/bin/gemini"));
                candidates.push(PathBuf::from("/usr/local/bin/gemini"));
            }
        }
        _ => {}
    }

    candidates.into_iter().find(|p| p.is_file())
}

fn extract_visible_codex_catalog_slugs(raw_json: &str, out: &mut Vec<String>, seen: &mut HashSet<String>) {
    let Ok(root) = serde_json::from_str::<Value>(raw_json) else {
        return;
    };
    let Some(models) = root.get("models").and_then(Value::as_array) else {
        return;
    };
    for entry in models {
        let hidden = entry
            .get("visibility")
            .and_then(Value::as_str)
            .is_some_and(|v| v.eq_ignore_ascii_case("hide"));
        if hidden {
            continue;
        }
        if let Some(slug) = read_non_empty_str(entry.get("slug").or_else(|| entry.get("id"))) {
            push_unique_model(out, seen, &slug);
        }
    }
}

pub(crate) fn discover_codex_models_from_dir(codex_dir: Option<&Path>) -> Vec<String> {
    let mut models = Vec::new();
    let mut seen = HashSet::new();

    if let Some(dir) = codex_dir {
        let cfg_path = dir.join("config.toml");
        if let Ok(raw) = fs::read_to_string(&cfg_path) {
            let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            if let Ok(toml_val) = toml::from_str::<toml::Value>(stripped) {
                if let Ok(json_val) = serde_json::to_value(&toml_val) {
                    if let Some(m) = read_non_empty_str(json_val.get("model")) {
                        push_unique_model(&mut models, &mut seen, &m);
                    }
                    if let Some(m) =
                        read_non_empty_str(json_val.pointer("/agents/default_subagent_model"))
                    {
                        push_unique_model(&mut models, &mut seen, &m);
                    }
                    if let Some(cat_rel) = read_non_empty_str(json_val.get("model_catalog_json")) {
                        let cat_path = {
                            let p = PathBuf::from(&cat_rel);
                            if p.is_absolute() {
                                p
                            } else {
                                dir.join(p)
                            }
                        };
                        if let Ok(meta) = fs::metadata(&cat_path) {
                            if meta.is_file() && meta.len() <= MAX_CODEX_CATALOG_BYTES {
                                if let Ok(cat_raw) = fs::read_to_string(&cat_path) {
                                    extract_visible_codex_catalog_slugs(
                                        &cat_raw,
                                        &mut models,
                                        &mut seen,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(embedded_json) = super::codex_catalog::current_catalog_json() {
        extract_visible_codex_catalog_slugs(&embedded_json, &mut models, &mut seen);
    }

    models
}

pub(crate) fn discover_claude_models_from_file(settings_path: Option<&Path>) -> Vec<String> {
    let mut models = Vec::new();
    let mut seen = HashSet::new();

    if let Some(path) = settings_path {
        if let Ok(raw) = fs::read_to_string(path) {
            let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            if let Ok(val) = serde_json::from_str::<Value>(stripped) {
                if let Some(m) = read_non_empty_str(val.get("model")) {
                    push_unique_model(&mut models, &mut seen, &m);
                }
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
                }
            }
        }
    }

    models
}

pub(crate) fn discover_gemini_models_from_file(settings_path: Option<&Path>) -> Vec<String> {
    let mut models = Vec::new();
    let mut seen = HashSet::new();

    if let Some(path) = settings_path {
        if let Ok(raw) = fs::read_to_string(path) {
            let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            if let Ok(val) = serde_json::from_str::<Value>(stripped) {
                if let Some(m) = read_non_empty_str(val.get("model"))
                    .or_else(|| read_non_empty_str(val.pointer("/model/name")))
                {
                    push_unique_model(&mut models, &mut seen, &m);
                }
            }
        }
    }

    models
}

fn discover_cli_models(cli_kind: &str) -> Vec<String> {
    let home = home_directory();
    match cli_kind {
        "codex" => {
            let dir = home.as_ref().map(|h| h.join(".codex"));
            discover_codex_models_from_dir(dir.as_deref())
        }
        "claude" => {
            let file = home.as_ref().map(|h| h.join(".claude").join("settings.json"));
            discover_claude_models_from_file(file.as_deref())
        }
        "gemini" => {
            let file = home.as_ref().map(|h| h.join(".gemini").join("settings.json"));
            discover_gemini_models_from_file(file.as_deref())
        }
        _ => Vec::new(),
    }
}

fn default_cli_label(cli_kind: &str) -> &'static str {
    match cli_kind {
        "codex" => "Codex CLI",
        "claude" => "Claude Code CLI",
        "gemini" => "Gemini CLI",
        _ => "Custom Agent CLI",
    }
}

fn cli_sandbox_note(cli_kind: &str, available: bool) -> String {
    if available {
        match cli_kind {
            "codex" => "Read-only sandbox (--sandbox read-only)".to_string(),
            "claude" => "Read-only plan mode (--permission-mode plan)".to_string(),
            "gemini" => "Read-only stream mode (no --yolo)".to_string(),
            _ => "Read-only local agent CLI".to_string(),
        }
    } else {
        match cli_kind {
            "codex" => {
                "Not detected. Install Codex CLI or register codex binary path.".to_string()
            }
            "claude" => {
                "Not detected. Install Claude Code CLI or register claude binary path.".to_string()
            }
            "gemini" => {
                "Not detected. Install Gemini CLI (`npm i -g @google/gemini-cli`) or register path."
                    .to_string()
            }
            _ => "CLI binary path not found.".to_string(),
        }
    }
}

fn build_cli_backend_dto(
    id: String,
    cli_kind: &str,
    label: String,
    detected_path: Option<PathBuf>,
    removable: bool,
) -> AdvisorBackendDto {
    let available = detected_path.is_some();
    let path_str = detected_path.as_deref().map(clean_display_path);
    let detail = path_str
        .clone()
        .unwrap_or_else(|| "Not detected on PATH".to_string());
    AdvisorBackendDto {
        id,
        source_kind: "agent_cli".to_string(),
        mode: "cli".to_string(),
        cli_kind: Some(cli_kind.to_string()),
        cli_path: path_str,
        supports_reasoning: true,
        reasoning_levels: reasoning_levels_for_cli(cli_kind),
        label,
        detail,
        protocol: format!("cli-{cli_kind}"),
        models: discover_cli_models(cli_kind),
        available,
        removable,
        note: Some(cli_sandbox_note(cli_kind, available)),
    }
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
    _config: &GuiConfigFile,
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

pub(crate) async fn fetch_ecpa_kernel_models(config: &GuiConfigFile) -> Vec<String> {
    if config.port == 0 {
        return Vec::new();
    }
    let Ok(client) = core_reqwest_client(config, 2) else {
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

pub(crate) fn enumerate_oauth_auth_files(config: &GuiConfigFile) -> Vec<(String, String, String)> {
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

fn list_cli_backends_with_env(
    records: &[ImportedClientRecord],
    home: Option<&Path>,
    use_system_env: bool,
) -> Vec<AdvisorBackendDto> {
    let mut cli_entries = Vec::new();

    for kind in BUILTIN_CLI_KINDS {
        let override_rec = records
            .iter()
            .find(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some(kind));
        let detected = if use_system_env {
            discover_cli_binary(kind, override_rec.map(|r| r.file_path.as_str()))
        } else {
            override_rec
                .map(|r| PathBuf::from(&r.file_path))
                .filter(|p| p.is_file())
        };
        let label = override_rec
            .map(|r| r.label.trim())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| default_cli_label(kind).to_string());
        let models = match kind {
            "codex" => discover_codex_models_from_dir(home.map(|h| h.join(".codex")).as_deref()),
            "claude" => discover_claude_models_from_file(
                home.map(|h| h.join(".claude").join("settings.json"))
                    .as_deref(),
            ),
            "gemini" => discover_gemini_models_from_file(
                home.map(|h| h.join(".gemini").join("settings.json"))
                    .as_deref(),
            ),
            _ => Vec::new(),
        };
        let mut dto = build_cli_backend_dto(
            format!("cli:{kind}"),
            kind,
            label,
            detected,
            false,
        );
        dto.models = models;
        cli_entries.push(dto);
    }

    for rec in records
        .iter()
        .filter(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some("custom"))
    {
        let path = PathBuf::from(&rec.file_path);
        let detected = path.is_file().then_some(path);
        cli_entries.push(build_cli_backend_dto(
            format!("cli:custom:{}", rec.id),
            "custom",
            rec.label.clone(),
            detected,
            true,
        ));
    }

    // Surface detected / available CLIs first while preserving codex -> claude -> gemini -> custom order.
    cli_entries.sort_by_key(|b| !b.available);
    cli_entries
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_advisor_backends_from_inputs(
    kernel_port: u16,
    kernel_models: &[String],
    kernel_avail: bool,
    oauth_files: &[(String, String, String)],
    acp_info: Option<(bool, Vec<String>, Vec<(String, String, Option<String>)>)>,
    registry_records: Vec<ImportedClientRecord>,
    custom_clients: &[wp_core::dto::workflows::CustomClientEntry],
    custom_models: &[wp_core::dto::workflows::CustomModelEntry],
    home: Option<&Path>,
    use_system_env: bool,
) -> Vec<AdvisorBackendDto> {
    let mut backends = Vec::new();

    // 1. Native Read-Only Agent CLI backends FIRST (auto-detected + custom registered paths).
    for mut cli_backend in list_cli_backends_with_env(&registry_records, home, use_system_env) {
        super::workflow_clients::merge_custom_models(
            &mut cli_backend.models,
            &cli_backend.id,
            custom_models,
        );
        backends.push(cli_backend);
    }

    // 2. ECPA Kernel (OpenAI Chat protocol).
    let mut ecpa_models = kernel_models.to_vec();
    super::workflow_clients::merge_custom_models(&mut ecpa_models, "ecpa_kernel", custom_models);
    backends.push(AdvisorBackendDto {
        id: "ecpa_kernel".to_string(),
        source_kind: "ecpa_kernel".to_string(),
        mode: "api".to_string(),
        cli_kind: None,
        cli_path: None,
        supports_reasoning: true,
        reasoning_levels: reasoning_levels_for_protocol("openai-chat"),
        label: "ECPA Kernel".to_string(),
        detail: format!("127.0.0.1:{kernel_port}"),
        protocol: "openai-chat".to_string(),
        models: ecpa_models,
        available: kernel_avail,
        removable: false,
        note: if kernel_avail {
            None
        } else {
            Some("Start ECPA kernel to fetch live models".to_string())
        },
    });

    // 3. ECPA OAuth auth files (read-only metadata only).
    for (fname, provider, label) in oauth_files {
        let id = format!("ecpa_oauth:{fname}");
        let mut models = kernel_models.to_vec();
        super::workflow_clients::merge_custom_models(&mut models, &id, custom_models);
        backends.push(AdvisorBackendDto {
            id,
            source_kind: "ecpa_oauth".to_string(),
            mode: "api".to_string(),
            cli_kind: None,
            cli_path: None,
            supports_reasoning: true,
            reasoning_levels: reasoning_levels_for_protocol("openai-chat"),
            label: format!("OAuth · {provider}"),
            detail: label.clone(),
            protocol: "openai-chat".to_string(),
            models,
            available: kernel_avail,
            removable: false,
            note: Some(format!("Auth file: {fname}")),
        });
    }

    // 4. ACP accounts.
    if let Some((avail, acp_models, accounts)) = acp_info {
        for (acct_id, acct_label, acct_email) in accounts {
            let id = format!("acp:{acct_id}");
            let mut models = acp_models.clone();
            super::workflow_clients::merge_custom_models(&mut models, &id, custom_models);
            backends.push(AdvisorBackendDto {
                id,
                source_kind: "acp_account".to_string(),
                mode: "api".to_string(),
                cli_kind: None,
                cli_path: None,
                supports_reasoning: true,
                reasoning_levels: reasoning_levels_for_protocol("openai-chat"),
                label: format!("ACP · {acct_label}"),
                detail: acct_email.unwrap_or(acct_id),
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

    // 5. User-imported local client files (read-only .toml/.json).
    for rec in registry_records.into_iter().filter(|r| !is_cli_path_record(r)) {
        let id = format!("local:{}", rec.id);
        let parsed = parse_local_client_config(Path::new(&rec.file_path), Some(&rec.label));
        match parsed {
            Ok(mut p) => {
                let reasoning_levels = reasoning_levels_for_protocol(&p.protocol);
                super::workflow_clients::merge_custom_models(&mut p.models, &id, custom_models);
                backends.push(AdvisorBackendDto {
                    id,
                    source_kind: "local_file".to_string(),
                    mode: "api".to_string(),
                    cli_kind: None,
                    cli_path: None,
                    supports_reasoning: true,
                    reasoning_levels,
                    label: p.label,
                    detail: rec.file_path,
                    protocol: p.protocol,
                    models: p.models,
                    available: true,
                    removable: true,
                    note: None,
                });
            }
            Err(err) => {
                let reasoning_levels = reasoning_levels_for_protocol(&rec.detected_protocol);
                let mut models = Vec::new();
                super::workflow_clients::merge_custom_models(&mut models, &id, custom_models);
                backends.push(AdvisorBackendDto {
                    id,
                    source_kind: "local_file".to_string(),
                    mode: "api".to_string(),
                    cli_kind: None,
                    cli_path: None,
                    supports_reasoning: true,
                    reasoning_levels,
                    label: rec.label,
                    detail: rec.file_path,
                    protocol: rec.detected_protocol,
                    models,
                    available: false,
                    removable: true,
                    note: Some(err),
                });
            }
        }
    }

    // 6. User-registered Custom Clients from WpCore.
    for entry in custom_clients {
        let already_exists = backends.iter().any(|b| {
            b.id.eq_ignore_ascii_case(&entry.id)
                || b.id.eq_ignore_ascii_case(&format!("cli:custom:{}", entry.id))
        });
        if already_exists {
            continue;
        }
        let resolved_bin = super::workflow_clients::resolve_custom_cli_executable(
            &entry.cli_command,
            home,
            use_system_env,
        );
        let has_cmd = !entry.cli_command.trim().is_empty();
        let available = has_cmd && resolved_bin.is_some();
        let mut models = Vec::new();
        super::workflow_clients::merge_custom_models(&mut models, &entry.id, custom_models);
        let detail = if has_cmd {
            entry.cli_command.clone()
        } else {
            entry.description.clone()
        };
        let note = if !has_cmd {
            Some("未配置 CLI 命令，仅支持工作流规则/MCP 同步。".to_string())
        } else if resolved_bin.is_none() {
            Some(format!(
                "未检测到可执行命令「{}」，请检查路径。",
                entry.cli_command.trim()
            ))
        } else if entry.description.trim().is_empty() {
            None
        } else {
            Some(entry.description.clone())
        };
        backends.push(AdvisorBackendDto {
            id: entry.id.clone(),
            source_kind: "custom_client".to_string(),
            mode: "cli".to_string(),
            cli_kind: Some("custom".to_string()),
            cli_path: resolved_bin.as_deref().map(clean_display_path),
            supports_reasoning: true,
            reasoning_levels: reasoning_levels_for_protocol("custom"),
            label: entry.name.clone(),
            detail,
            protocol: "custom".to_string(),
            models,
            available,
            removable: false,
            note,
        });
    }

    backends
}

#[tauri::command]
pub(crate) async fn advisor_list_backends(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    acp_state: tauri::State<'_, super::acp::AcpState>,
    core_state: tauri::State<'_, super::WpCoreState>,
    hub_state: tauri::State<'_, super::WpHubState>,
) -> Result<Vec<AdvisorBackendDto>, String> {
    let config = gui_config_state.snapshot()?;
    let kernel_models = fetch_ecpa_kernel_models(&config).await;
    let kernel_avail = !kernel_models.is_empty() && config.port > 0;
    let (custom_clients, custom_models, _t3_dir, _data_dir) =
        super::workflow_clients::try_fetch_registry_and_settings(&core_state, &hub_state).await?;
    let registry_records = registry_path()
        .map(|p| load_imported_clients_from(&p))
        .unwrap_or_default();
    let oauth_files = enumerate_oauth_auth_files(&config);
    let acp_info = super::acp::get_acp_status(app, acp_state).ok().map(|status| {
        let mut models: Vec<String> = status.models.iter().map(|m| m.id.clone()).collect();
        if models.is_empty() && !status.selected_model.trim().is_empty() {
            models.push(status.selected_model.clone());
        }
        let avail = status.upstream_enabled && status.upstream_url.is_some();
        let accounts = status
            .accounts
            .into_iter()
            .map(|a| (a.id, a.label, a.email))
            .collect();
        (avail, models, accounts)
    });
    let home = home_directory();

    Ok(build_advisor_backends_from_inputs(
        config.port,
        &kernel_models,
        kernel_avail,
        &oauth_files,
        acp_info,
        registry_records,
        &custom_clients,
        &custom_models,
        home.as_deref(),
        true,
    ))
}

pub(crate) fn register_cli_path_at(
    registry_file: &Path,
    cli_kind_raw: &str,
    cli_path: &Path,
    label: Option<String>,
) -> Result<AdvisorBackendDto, String> {
    let kind = normalize_cli_kind(cli_kind_raw)?;
    if !cli_path.is_file() {
        return Err(format!("CLI binary does not exist: {}", cli_path.display()));
    }
    let display_path = clean_display_path(cli_path);
    let fallback_label = if kind == "custom" {
        cli_path
            .file_stem()
            .and_then(|n| n.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Custom Agent CLI")
            .to_string()
    } else {
        default_cli_label(kind).to_string()
    };
    let final_label = label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(fallback_label);

    let mut records = load_imported_clients_from(registry_file);
    let (backend_id, record_id, removable) = if kind == "custom" {
        records.retain(|r| {
            !(is_cli_path_record(r)
                && r.cli_kind.as_deref() == Some("custom")
                && r.file_path.eq_ignore_ascii_case(&display_path))
        });
        let id = next_advisor_id("cli-custom");
        (format!("cli:custom:{id}"), id, true)
    } else {
        records.retain(|r| !(is_cli_path_record(r) && r.cli_kind.as_deref() == Some(kind)));
        (format!("cli:{kind}"), format!("cli-{kind}"), false)
    };

    records.push(ImportedClientRecord {
        id: record_id,
        label: final_label.clone(),
        file_path: display_path.clone(),
        format: "cli".to_string(),
        detected_protocol: format!("cli-{kind}"),
        created_at: chrono::Utc::now().to_rfc3339(),
        record_kind: Some(RECORD_KIND_CLI_PATH.to_string()),
        cli_kind: Some(kind.to_string()),
    });
    save_imported_clients_to(registry_file, &records)?;

    Ok(build_cli_backend_dto(
        backend_id,
        kind,
        final_label,
        Some(PathBuf::from(display_path)),
        removable,
    ))
}

pub(crate) fn import_client_file_at(
    registry_file: &Path,
    config_file: &Path,
    label: Option<String>,
) -> Result<AdvisorBackendDto, String> {
    let parsed = parse_local_client_config(config_file, label.as_deref())?;
    let display_path = clean_display_path(config_file);

    let mut records = load_imported_clients_from(registry_file);
    records.retain(|r| {
        is_cli_path_record(r) || !r.file_path.eq_ignore_ascii_case(&display_path)
    });
    let id = next_advisor_id("local");
    records.push(ImportedClientRecord {
        id: id.clone(),
        label: parsed.label.clone(),
        file_path: display_path.clone(),
        format: parsed.format,
        detected_protocol: parsed.protocol.clone(),
        created_at: chrono::Utc::now().to_rfc3339(),
        record_kind: None,
        cli_kind: None,
    });
    save_imported_clients_to(registry_file, &records)?;

    let reasoning_levels = reasoning_levels_for_protocol(&parsed.protocol);
    Ok(AdvisorBackendDto {
        id: format!("local:{id}"),
        source_kind: "local_file".to_string(),
        mode: "api".to_string(),
        cli_kind: None,
        cli_path: None,
        supports_reasoning: true,
        reasoning_levels,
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
    let clean_id = backend_id
        .strip_prefix("local:")
        .or_else(|| backend_id.strip_prefix("cli:custom:"))
        .unwrap_or(backend_id);
    let mut records = load_imported_clients_from(registry_file);
    let before = records.len();
    if let Some(cli_kind) = backend_id.strip_prefix("cli:") {
        if !cli_kind.starts_with("custom:") {
            records.retain(|r| !(is_cli_path_record(r) && r.cli_kind.as_deref() == Some(cli_kind)));
        } else {
            records.retain(|r| r.id != clean_id);
        }
    } else {
        records.retain(|r| r.id != clean_id);
    }
    if records.len() == before {
        return Err(format!("Imported client '{backend_id}' not found"));
    }
    save_imported_clients_to(registry_file, &records)
}

#[tauri::command]
pub(crate) async fn advisor_register_cli_path(
    cli_kind: String,
    path: String,
    label: Option<String>,
) -> Result<AdvisorBackendDto, String> {
    let reg = registry_path()?;
    register_cli_path_at(&reg, &cli_kind, Path::new(path.trim()), label)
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ResolvedTarget {
    AgentCli {
        cli_kind: String,
        cli_path: PathBuf,
    },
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

fn resolve_cli_target(backend_id: &str) -> Result<ResolvedTarget, String> {
    let records = registry_path()
        .map(|p| load_imported_clients_from(&p))
        .unwrap_or_default();

    if let Some(custom_id) = backend_id.strip_prefix("cli:custom:") {
        let rec = records
            .iter()
            .find(|r| is_cli_path_record(r) && r.id == custom_id)
            .ok_or_else(|| format!("Custom CLI '{custom_id}' not found"))?;
        let p = PathBuf::from(&rec.file_path);
        if !p.is_file() {
            return Err(format!("Custom CLI binary not found: {}", p.display()));
        }
        return Ok(ResolvedTarget::AgentCli {
            cli_kind: "custom".to_string(),
            cli_path: p,
        });
    }

    if let Some(raw_kind) = backend_id.strip_prefix("cli:") {
        let kind = normalize_cli_kind(raw_kind)?;
        let override_rec = records
            .iter()
            .find(|r| is_cli_path_record(r) && r.cli_kind.as_deref() == Some(kind));
        let cli_path = discover_cli_binary(kind, override_rec.map(|r| r.file_path.as_str()))
            .ok_or_else(|| {
                format!(
                    "{} binary was not found. Install it or register a custom CLI path.",
                    default_cli_label(kind)
                )
            })?;
        return Ok(ResolvedTarget::AgentCli {
            cli_kind: kind.to_string(),
            cli_path,
        });
    }

    Err(format!("Invalid CLI backend ID '{backend_id}'"))
}

pub(crate) fn resolve_custom_client_target_from_entries(
    backend_id: &str,
    custom_clients: &[wp_core::dto::workflows::CustomClientEntry],
    home: Option<&Path>,
    use_system_env: bool,
) -> Option<Result<ResolvedTarget, String>> {
    let entry = custom_clients
        .iter()
        .find(|c| c.id.eq_ignore_ascii_case(backend_id))?;
    let cmd = entry.cli_command.trim();
    if cmd.is_empty() {
        return Some(Err(format!(
            "Custom client '{}' does not configure a CLI command",
            entry.name
        )));
    }
    match super::workflow_clients::resolve_custom_cli_executable(cmd, home, use_system_env) {
        Some(cli_path) => Some(Ok(ResolvedTarget::AgentCli {
            cli_kind: "custom".to_string(),
            cli_path,
        })),
        None => Some(Err(format!(
            "Custom CLI binary '{}' for '{}' was not found",
            cmd, entry.name
        ))),
    }
}

async fn resolve_backend_target(
    app: &tauri::AppHandle,
    config: &GuiConfigFile,
    backend_id: &str,
) -> Result<ResolvedTarget, String> {
    if backend_id.starts_with("cli:") {
        return resolve_cli_target(backend_id);
    }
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
            .find(|r| !is_cli_path_record(r) && r.id == local_id)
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

    if let (Some(core_state), Some(hub_state)) = (
        app.try_state::<super::WpCoreState>(),
        app.try_state::<super::WpHubState>(),
    ) {
        let (custom_clients, _, _, _) =
            super::workflow_clients::try_fetch_registry_and_settings(&core_state, &hub_state)
                .await?;
        if let Some(res) = resolve_custom_client_target_from_entries(
            backend_id,
            &custom_clients,
            home_directory().as_deref(),
            true,
        ) {
            return res;
        }
    }

    Err(format!("Unknown advisor backend '{backend_id}'"))
}

// ---------------------------------------------------------------------------
// Native Agent CLI Argument Builders, Prompt Formatting & JSONL Stream Parser
// ---------------------------------------------------------------------------

fn resolve_cli_working_dir(cwd: Option<&str>, scope_paths: &[String]) -> Option<PathBuf> {
    if let Some(dir) = cwd
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
    {
        return Some(dir);
    }
    scope_paths
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .find(|p| p.is_dir())
}

fn infer_cli_flavor(cli_kind: &str, cli_path: &Path) -> &'static str {
    match cli_kind {
        "codex" => "codex",
        "claude" => "claude",
        "gemini" => "gemini",
        _ => {
            let stem = cli_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if stem.contains("codex") {
                "codex"
            } else if stem.contains("claude") {
                "claude"
            } else if stem.contains("gemini") {
                "gemini"
            } else {
                "generic"
            }
        }
    }
}

fn build_codex_cli_args(
    model_id: &str,
    reasoning_effort: Option<&str>,
    working_dir: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        "exec".to_string(),
        "--sandbox".to_string(),
        "read-only".to_string(),
        "--ephemeral".to_string(),
        "--skip-git-repo-check".to_string(),
        "--json".to_string(),
    ];
    let clean_model = model_id.trim();
    if !clean_model.is_empty() && !clean_model.eq_ignore_ascii_case("default") {
        args.push("-m".to_string());
        args.push(clean_model.to_string());
    }
    if let Some(effort) = normalize_reasoning_effort(reasoning_effort) {
        let mapped = if effort == "max" {
            "xhigh"
        } else {
            effort.as_str()
        };
        let sanitized: String = mapped
            .chars()
            .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
            .collect();
        if !sanitized.is_empty() {
            args.push("-c".to_string());
            args.push(format!("model_reasoning_effort=\"{sanitized}\""));
        }
    }
    if let Some(dir) = working_dir {
        args.push("-C".to_string());
        args.push(dir.to_string_lossy().into_owned());
    }
    args.push("-".to_string());
    args
}

fn build_claude_cli_args(model_id: &str, reasoning_effort: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "-p".to_string(),
        "--output-format".to_string(),
        "stream-json".to_string(),
        "--verbose".to_string(),
        "--permission-mode".to_string(),
        "plan".to_string(),
    ];
    let clean_model = model_id.trim();
    if !clean_model.is_empty() && !clean_model.eq_ignore_ascii_case("default") {
        args.push("--model".to_string());
        args.push(clean_model.to_string());
    }
    if let Some(effort) = normalize_reasoning_effort(reasoning_effort) {
        let mapped = match effort.as_str() {
            "none" => None,
            "xhigh" | "max" => Some("max"),
            other => Some(other),
        };
        if let Some(level) = mapped {
            args.push("--effort".to_string());
            args.push(level.to_string());
        }
    }
    args
}

fn build_gemini_cli_args(model_id: &str) -> Vec<String> {
    let mut args = vec![
        "-p".to_string(),
        String::new(),
        "--output-format".to_string(),
        "stream-json".to_string(),
    ];
    let clean_model = model_id.trim();
    if !clean_model.is_empty() && !clean_model.eq_ignore_ascii_case("default") {
        args.push("--model".to_string());
        args.push(clean_model.to_string());
    }
    args
}

fn build_cli_stdin_prompt(
    system_prompt: &str,
    messages: &[AdvisorChatMessageInput],
    scope_paths: &[String],
    working_dir: Option<&Path>,
) -> String {
    let mut out = String::new();
    out.push_str(
        "## Strict Read-Only Advisor Policy\n\
You are running inside Work Flow in STRICT READ-ONLY sandbox mode.\n\
- NEVER create, modify, delete, format, or stage files.\n\
- NEVER run mutating git, package-manager, or build-write commands.\n\
- You MAY inspect files and run strictly read-only commands (e.g., `git status`, `git log`, `git diff`, file reads, ripgrep) inside the authorized project directories listed below to verify facts before answering.\n\n",
    );

    let mut dirs = Vec::new();
    let mut seen_dirs = HashSet::new();
    if let Some(cwd) = working_dir {
        let s = cwd.to_string_lossy().into_owned();
        if seen_dirs.insert(s.to_ascii_lowercase()) {
            dirs.push(s);
        }
    }
    for raw in scope_paths {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen_dirs.insert(trimmed.to_ascii_lowercase()) {
            dirs.push(trimmed.to_string());
        }
    }
    if !dirs.is_empty() {
        out.push_str("## Authorized Read-Only Project Directories\n");
        for d in &dirs {
            out.push_str("- ");
            out.push_str(d);
            out.push('\n');
        }
        out.push('\n');
    }

    if !system_prompt.trim().is_empty() {
        out.push_str("## Work Flow Advisor Context\n");
        out.push_str(system_prompt.trim());
        out.push_str("\n\n");
    }

    if messages.len() > 1 {
        out.push_str("## Recent Conversation Turns\n");
        for msg in &messages[..messages.len() - 1] {
            let role_label = if msg.role.eq_ignore_ascii_case("assistant") {
                "Assistant"
            } else {
                "User"
            };
            out.push_str(&format!("### {role_label}\n{}\n\n", msg.content.trim()));
        }
    }

    if let Some(last) = messages.last() {
        out.push_str("## Current Request\n");
        out.push_str(last.content.trim());
        out.push('\n');
    }

    out
}

#[derive(Default)]
struct CliStreamParser {
    emitted_any_delta: bool,
    streamed_text: String,
    streamed_reasoning: String,
    emitted_item_text: HashMap<String, String>,
    emitted_item_reasoning: HashMap<String, String>,
    emitted_tool_ids: HashSet<String>,
    last_error: Option<String>,
}

impl CliStreamParser {
    fn emit_incremental(
        tracked: &mut String,
        full_text: &str,
        kind: &'static str,
        out: &mut Vec<(&'static str, String)>,
    ) {
        if full_text.is_empty() {
            return;
        }
        if let Some(suffix) = full_text.strip_prefix(tracked.as_str()) {
            if !suffix.is_empty() {
                tracked.push_str(suffix);
                out.push((kind, suffix.to_string()));
            }
        } else if full_text != tracked.as_str() {
            tracked.clear();
            tracked.push_str(full_text);
            out.push((kind, full_text.to_string()));
        }
    }

    fn emit_codex_text_for_item(
        &mut self,
        item_id: Option<&str>,
        full_text: &str,
        out: &mut Vec<(&'static str, String)>,
    ) {
        if full_text.is_empty() {
            return;
        }
        if let Some(id) = item_id {
            let prev = self.emitted_item_text.entry(id.to_string()).or_default();
            if let Some(suffix) = full_text.strip_prefix(prev.as_str()) {
                if !suffix.is_empty() {
                    // Also avoid duplicating if deltas already emitted the exact text without item_id.
                    if prev.is_empty() && self.streamed_text.ends_with(full_text) {
                        prev.push_str(full_text);
                        return;
                    }
                    prev.push_str(suffix);
                    self.streamed_text.push_str(suffix);
                    self.emitted_any_delta = true;
                    out.push(("delta", suffix.to_string()));
                }
            } else if prev.as_str() != full_text && !self.streamed_text.ends_with(full_text) {
                prev.clear();
                prev.push_str(full_text);
                self.streamed_text.push_str(full_text);
                self.emitted_any_delta = true;
                out.push(("delta", full_text.to_string()));
            }
        } else if !self.streamed_text.ends_with(full_text) {
            if let Some(suffix) = full_text.strip_prefix(self.streamed_text.as_str()) {
                if !suffix.is_empty() {
                    self.streamed_text.push_str(suffix);
                    self.emitted_any_delta = true;
                    out.push(("delta", suffix.to_string()));
                }
            } else {
                self.streamed_text.push_str(full_text);
                self.emitted_any_delta = true;
                out.push(("delta", full_text.to_string()));
            }
        }
    }

    fn emit_codex_reasoning_for_item(
        &mut self,
        item_id: Option<&str>,
        full_text: &str,
        out: &mut Vec<(&'static str, String)>,
    ) {
        if full_text.is_empty() {
            return;
        }
        if let Some(id) = item_id {
            let prev = self
                .emitted_item_reasoning
                .entry(id.to_string())
                .or_default();
            if prev.is_empty() && self.streamed_reasoning.ends_with(full_text) {
                prev.push_str(full_text);
                return;
            }
            let before_len = out.len();
            Self::emit_incremental(prev, full_text, "reasoning", out);
            if out.len() > before_len {
                if let Some((_, appended)) = out.last() {
                    self.streamed_reasoning.push_str(appended);
                }
            }
        } else if !self.streamed_reasoning.ends_with(full_text) {
            Self::emit_incremental(&mut self.streamed_reasoning, full_text, "reasoning", out);
        }
    }

    fn emit_tool_once(
        &mut self,
        dedup_key: Option<String>,
        label: String,
        out: &mut Vec<(&'static str, String)>,
    ) {
        if label.trim().is_empty() {
            return;
        }
        if let Some(key) = dedup_key {
            if !self.emitted_tool_ids.insert(key) {
                return;
            }
        }
        out.push(("tool", label));
    }

    fn parse_line(&mut self, flavor: &str, line: &str) -> Vec<(&'static str, String)> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            if flavor == "generic" {
                self.emitted_any_delta = true;
                return vec![("delta", format!("{trimmed}\n"))];
            }
            return Vec::new();
        };
        match flavor {
            "codex" => self.parse_codex_json(&val),
            "claude" => self.parse_claude_json(&val),
            "gemini" => self.parse_gemini_json(&val),
            _ => {
                let mut evs = self.parse_codex_json(&val);
                if evs.is_empty() {
                    evs = extract_events_from_sse_json(&val);
                    if evs.iter().any(|(k, _)| *k == "delta") {
                        self.emitted_any_delta = true;
                    }
                }
                evs
            }
        }
    }

    fn parse_codex_json(&mut self, v: &Value) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let ev_type = v.get("type").and_then(Value::as_str).unwrap_or("");

        match ev_type {
            "error" => {
                if let Some(msg) = read_non_empty_str(v.get("message"))
                    .or_else(|| read_non_empty_str(v.pointer("/error/message")))
                {
                    if msg.starts_with("Reconnecting") {
                        out.push(("tool", truncate_chars(&msg, 120)));
                    }
                    self.last_error = Some(msg);
                }
                return out;
            }
            "turn.failed" => {
                let msg = read_non_empty_str(v.pointer("/error/message"))
                    .or_else(|| read_non_empty_str(v.get("message")))
                    .unwrap_or_else(|| "Codex turn failed".to_string());
                self.last_error = Some(msg);
                return out;
            }
            "item.agentMessage.delta"
            | "agent_message_delta"
            | "response.output_text.delta" => {
                if let Some(delta) = v.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        if let Some(id) = read_non_empty_str(v.get("item_id").or_else(|| v.get("itemId"))) {
                            self.emitted_item_text.entry(id).or_default().push_str(delta);
                        }
                        self.streamed_text.push_str(delta);
                        self.emitted_any_delta = true;
                        out.push(("delta", delta.to_string()));
                    }
                }
                return out;
            }
            "item.reasoning.delta"
            | "item.reasoning.summaryTextDelta"
            | "reasoning_delta"
            | "response.reasoning_text.delta"
            | "response.reasoning_summary_text.delta" => {
                if let Some(delta) = v.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        if let Some(id) = read_non_empty_str(v.get("item_id").or_else(|| v.get("itemId"))) {
                            self.emitted_item_reasoning
                                .entry(id)
                                .or_default()
                                .push_str(delta);
                        }
                        self.streamed_reasoning.push_str(delta);
                        out.push(("reasoning", delta.to_string()));
                    }
                }
                return out;
            }
            "item.started" | "item.updated" | "item.completed" => {
                let Some(item) = v.get("item") else {
                    return out;
                };
                let item_id = read_non_empty_str(item.get("id"));
                let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                match item_type {
                    "reasoning" | "thinking" => {
                        let text = extract_item_text(item);
                        self.emit_codex_reasoning_for_item(item_id.as_deref(), &text, &mut out);
                    }
                    "agent_message" | "assistant_message" | "message" => {
                        let text = extract_item_text(item);
                        self.emit_codex_text_for_item(item_id.as_deref(), &text, &mut out);
                    }
                    "command_execution" | "exec_command" | "shell_command" => {
                        let cmd = extract_command_display(item);
                        if !cmd.is_empty() {
                            let key = item_id
                                .map(|id| format!("cmd:{id}"))
                                .or_else(|| Some(format!("cmd:{cmd}")));
                            self.emit_tool_once(
                                key,
                                format!("只读命令: {}", truncate_chars(&cmd, 110)),
                                &mut out,
                            );
                        }
                    }
                    "file_read" | "read_file" | "list_dir" => {
                        let target = read_non_empty_str(item.get("path"))
                            .or_else(|| read_non_empty_str(item.get("file_path")))
                            .or_else(|| read_non_empty_str(item.get("target")))
                            .unwrap_or_default();
                        if !target.is_empty() {
                            let key = item_id
                                .map(|id| format!("read:{id}"))
                                .or_else(|| Some(format!("read:{target}")));
                            self.emit_tool_once(
                                key,
                                format!("读取: {}", truncate_chars(&target, 100)),
                                &mut out,
                            );
                        }
                    }
                    "web_search" | "file_search" | "grep" => {
                        let q = read_non_empty_str(item.get("query"))
                            .or_else(|| read_non_empty_str(item.get("pattern")))
                            .unwrap_or_default();
                        if !q.is_empty() {
                            let key = item_id
                                .map(|id| format!("search:{id}"))
                                .or_else(|| Some(format!("search:{q}")));
                            self.emit_tool_once(
                                key,
                                format!("检索: {}", truncate_chars(&q, 100)),
                                &mut out,
                            );
                        }
                    }
                    "mcp_tool_call" | "tool_call" | "function_call" => {
                        let tool_name = match (
                            read_non_empty_str(item.get("server")),
                            read_non_empty_str(item.get("tool"))
                                .or_else(|| read_non_empty_str(item.get("name"))),
                        ) {
                            (Some(s), Some(t)) => format!("{s}.{t}"),
                            (None, Some(t)) => t,
                            (Some(s), None) => s,
                            (None, None) => "tool".to_string(),
                        };
                        let key = item_id
                            .map(|id| format!("mcp:{id}"))
                            .or_else(|| Some(format!("mcp:{tool_name}")));
                        self.emit_tool_once(
                            key,
                            format!("只读工具: {}", truncate_chars(&tool_name, 100)),
                            &mut out,
                        );
                    }
                    _ => {}
                }
                return out;
            }
            _ => {}
        }

        out
    }

    fn parse_claude_json(&mut self, v: &Value) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let ev_type = v.get("type").and_then(Value::as_str).unwrap_or("");

        match ev_type {
            "stream_event" => {
                if let Some(inner) = v.get("event") {
                    let inner_type = inner.get("type").and_then(Value::as_str).unwrap_or("");
                    if inner_type == "content_block_delta" {
                        if let Some(thinking) = inner.pointer("/delta/thinking").and_then(Value::as_str) {
                            if !thinking.is_empty() {
                                self.streamed_reasoning.push_str(thinking);
                                out.push(("reasoning", thinking.to_string()));
                            }
                        }
                        if let Some(text) = inner.pointer("/delta/text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                self.streamed_text.push_str(text);
                                self.emitted_any_delta = true;
                                out.push(("delta", text.to_string()));
                            }
                        }
                    } else if inner_type == "content_block_start" {
                        if inner.pointer("/content_block/type").and_then(Value::as_str)
                            == Some("tool_use")
                        {
                            let id = read_non_empty_str(inner.pointer("/content_block/id"));
                            let name = read_non_empty_str(inner.pointer("/content_block/name"))
                                .unwrap_or_else(|| "tool".to_string());
                            let key = id
                                .map(|i| format!("claude-tool:{i}"))
                                .or_else(|| Some(format!("claude-tool-start:{name}")));
                            self.emit_tool_once(
                                key,
                                format!("只读工具: {}", truncate_chars(&name, 100)),
                                &mut out,
                            );
                        }
                    }
                }
            }
            "assistant" => {
                if let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) {
                    for block in blocks {
                        let btype = block.get("type").and_then(Value::as_str).unwrap_or("");
                        match btype {
                            "thinking" => {
                                if let Some(t) = block.get("thinking").and_then(Value::as_str) {
                                    if !t.is_empty() && !self.streamed_reasoning.ends_with(t) {
                                        Self::emit_incremental(
                                            &mut self.streamed_reasoning,
                                            t,
                                            "reasoning",
                                            &mut out,
                                        );
                                    }
                                }
                            }
                            "tool_use" => {
                                let id = read_non_empty_str(block.get("id"));
                                let label = format_generic_tool_use(
                                    block.get("name").and_then(Value::as_str).unwrap_or("tool"),
                                    block.get("input"),
                                );
                                let key = id
                                    .map(|i| format!("claude-tool:{i}"))
                                    .or_else(|| Some(format!("claude-tool:{label}")));
                                self.emit_tool_once(key, label, &mut out);
                            }
                            "text" => {
                                if let Some(t) = block.get("text").and_then(Value::as_str) {
                                    if !t.is_empty() && !self.streamed_text.ends_with(t) {
                                        let before = out.len();
                                        Self::emit_incremental(
                                            &mut self.streamed_text,
                                            t,
                                            "delta",
                                            &mut out,
                                        );
                                        if out.len() > before {
                                            self.emitted_any_delta = true;
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "result" => {
                let is_err = v.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                    || v.get("subtype").and_then(Value::as_str) == Some("error");
                if is_err {
                    let msg = read_non_empty_str(v.get("result"))
                        .or_else(|| read_non_empty_str(v.get("error")))
                        .unwrap_or_else(|| "Claude CLI returned an error".to_string());
                    self.last_error = Some(msg);
                } else if !self.emitted_any_delta {
                    if let Some(text) = read_non_empty_str(v.get("result")) {
                        self.streamed_text.push_str(&text);
                        self.emitted_any_delta = true;
                        out.push(("delta", text));
                    }
                }
            }
            "error" => {
                if let Some(msg) = read_non_empty_str(v.get("message"))
                    .or_else(|| read_non_empty_str(v.pointer("/error/message")))
                {
                    self.last_error = Some(msg);
                }
            }
            _ => {}
        }
        out
    }

    fn parse_gemini_json(&mut self, v: &Value) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let ev_type = v.get("type").and_then(Value::as_str).unwrap_or("");

        match ev_type {
            "thought" | "thinking" | "reasoning" => {
                let text = v
                    .get("delta")
                    .or_else(|| v.get("content"))
                    .or_else(|| v.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !text.is_empty() {
                    self.streamed_reasoning.push_str(text);
                    out.push(("reasoning", text.to_string()));
                }
            }
            "tool_use" | "tool_call" => {
                let id = read_non_empty_str(v.get("tool_id").or_else(|| v.get("id")));
                let name = v
                    .get("tool_name")
                    .or_else(|| v.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("tool");
                let label = format_generic_tool_use(
                    name,
                    v.get("parameters").or_else(|| v.get("args")),
                );
                let key = id
                    .map(|i| format!("gemini-tool:{i}"))
                    .or_else(|| Some(format!("gemini-tool:{label}")));
                self.emit_tool_once(key, label, &mut out);
            }
            "message" => {
                let role = v.get("role").and_then(Value::as_str).unwrap_or("");
                if matches!(role, "assistant" | "model" | "") {
                    let is_delta = v.get("delta").and_then(Value::as_bool).unwrap_or(false);
                    if let Some(content) = v.get("content").and_then(Value::as_str) {
                        if !content.is_empty() {
                            if is_delta {
                                self.streamed_text.push_str(content);
                                self.emitted_any_delta = true;
                                out.push(("delta", content.to_string()));
                            } else if !self.streamed_text.ends_with(content) {
                                let before = out.len();
                                Self::emit_incremental(
                                    &mut self.streamed_text,
                                    content,
                                    "delta",
                                    &mut out,
                                );
                                if out.len() > before {
                                    self.emitted_any_delta = true;
                                }
                            }
                        }
                    } else if let Some(parts) = v.get("content").and_then(Value::as_array) {
                        for part in parts {
                            if let Some(t) = part.get("text").and_then(Value::as_str) {
                                if t.is_empty() {
                                    continue;
                                }
                                if part.get("thought").and_then(Value::as_bool) == Some(true) {
                                    self.streamed_reasoning.push_str(t);
                                    out.push(("reasoning", t.to_string()));
                                } else {
                                    self.streamed_text.push_str(t);
                                    self.emitted_any_delta = true;
                                    out.push(("delta", t.to_string()));
                                }
                            }
                        }
                    }
                }
            }
            "result" => {
                if v.get("status").and_then(Value::as_str) == Some("error") {
                    let msg = read_non_empty_str(v.pointer("/error/message"))
                        .or_else(|| read_non_empty_str(v.get("error")))
                        .unwrap_or_else(|| "Gemini CLI returned an error".to_string());
                    self.last_error = Some(msg);
                } else if !self.emitted_any_delta {
                    if let Some(resp) = read_non_empty_str(v.get("response")) {
                        self.streamed_text.push_str(&resp);
                        self.emitted_any_delta = true;
                        out.push(("delta", resp));
                    }
                }
            }
            "error" => {
                if let Some(msg) = read_non_empty_str(v.get("message"))
                    .or_else(|| read_non_empty_str(v.pointer("/error/message")))
                    .or_else(|| read_non_empty_str(v.get("error")))
                {
                    self.last_error = Some(msg);
                }
            }
            _ => {
                let fallback = extract_events_from_sse_json(v);
                for (kind, text) in fallback {
                    if kind == "delta" {
                        self.streamed_text.push_str(&text);
                        self.emitted_any_delta = true;
                    } else if kind == "reasoning" {
                        self.streamed_reasoning.push_str(&text);
                    }
                    out.push((kind, text));
                }
            }
        }
        out
    }
}

fn extract_item_text(item: &Value) -> String {
    if let Some(s) = item.get("text").and_then(Value::as_str) {
        if !s.is_empty() {
            return s.to_string();
        }
    }
    if let Some(s) = item.get("summary").and_then(Value::as_str) {
        if !s.is_empty() {
            return s.to_string();
        }
    }
    if let Some(arr) = item.get("summary").and_then(Value::as_array) {
        let joined: String = arr
            .iter()
            .filter_map(|p| {
                p.as_str()
                    .or_else(|| p.get("text").and_then(Value::as_str))
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !joined.is_empty() {
            return joined;
        }
    }
    if let Some(arr) = item.get("content").and_then(Value::as_array) {
        let joined: String = arr
            .iter()
            .filter_map(|p| {
                p.as_str()
                    .or_else(|| p.get("text").and_then(Value::as_str))
            })
            .collect();
        if !joined.is_empty() {
            return joined;
        }
    }
    String::new()
}

fn extract_command_display(item: &Value) -> String {
    if let Some(s) = item.get("command").and_then(Value::as_str) {
        return s.trim().to_string();
    }
    if let Some(arr) = item.get("command").and_then(Value::as_array) {
        return arr
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .to_string();
    }
    if let Some(s) = item.get("cmd").and_then(Value::as_str) {
        return s.trim().to_string();
    }
    String::new()
}

fn format_generic_tool_use(name: &str, input: Option<&Value>) -> String {
    let lower = name.trim().to_ascii_lowercase();
    if let Some(obj) = input.and_then(Value::as_object) {
        if lower.contains("bash") || lower.contains("shell") || lower.contains("command") {
            if let Some(cmd) = read_non_empty_str(obj.get("command").or_else(|| obj.get("cmd"))) {
                return format!("只读命令: {}", truncate_chars(&cmd, 110));
            }
        }
        if lower.contains("read") || lower.contains("view") || lower.contains("cat") {
            if let Some(p) = read_non_empty_str(
                obj.get("file_path")
                    .or_else(|| obj.get("path"))
                    .or_else(|| obj.get("filePath")),
            ) {
                return format!("读取: {}", truncate_chars(&p, 100));
            }
        }
        if lower.contains("grep") || lower.contains("glob") || lower.contains("search") {
            if let Some(pat) = read_non_empty_str(
                obj.get("pattern")
                    .or_else(|| obj.get("query"))
                    .or_else(|| obj.get("path")),
            ) {
                return format!("检索: {}", truncate_chars(&pat, 100));
            }
        }
    }
    format!("只读工具: {}", truncate_chars(name.trim(), 100))
}

// ---------------------------------------------------------------------------
// API Request Builders & SSE Reasoning/Content Extraction (4 Protocols)
// ---------------------------------------------------------------------------

fn build_chat_payload(
    target: &ResolvedTarget,
    model_id: &str,
    system_prompt: &str,
    messages: &[AdvisorChatMessageInput],
    max_tokens: u32,
    stream: bool,
    reasoning_effort: Option<&str>,
) -> Value {
    let effort = normalize_reasoning_effort(reasoning_effort);
    let scaled_max_tokens = effective_max_tokens_for_reasoning(max_tokens, effort.as_deref());

    match target {
        ResolvedTarget::OpenAiChat { .. } => {
            let mut msg_list = Vec::with_capacity(messages.len() + 1);
            if !system_prompt.trim().is_empty() {
                msg_list.push(serde_json::json!({ "role": "system", "content": system_prompt }));
            }
            for m in messages {
                msg_list.push(serde_json::json!({ "role": m.role, "content": m.content }));
            }
            let mut body = Map::new();
            body.insert("model".to_string(), Value::String(model_id.to_string()));
            body.insert("messages".to_string(), Value::Array(msg_list));
            body.insert("max_tokens".to_string(), Value::from(scaled_max_tokens));
            body.insert("stream".to_string(), Value::Bool(stream));
            if let Some(ref eff) = effort {
                let mapped = if eff == "max" { "xhigh" } else { eff.as_str() };
                body.insert(
                    "reasoning_effort".to_string(),
                    Value::String(mapped.to_string()),
                );
            }
            Value::Object(body)
        }
        ResolvedTarget::OpenAiResponses { .. } => {
            let input_items: Vec<Value> = messages
                .iter()
                .map(|m| serde_json::json!({ "role": m.role, "content": m.content }))
                .collect();
            let mut body = Map::new();
            body.insert("model".to_string(), Value::String(model_id.to_string()));
            body.insert(
                "instructions".to_string(),
                Value::String(system_prompt.to_string()),
            );
            body.insert("input".to_string(), Value::Array(input_items));
            body.insert(
                "max_output_tokens".to_string(),
                Value::from(scaled_max_tokens),
            );
            body.insert("stream".to_string(), Value::Bool(stream));
            if let Some(ref eff) = effort {
                let mapped = if eff == "max" { "xhigh" } else { eff.as_str() };
                body.insert(
                    "reasoning".to_string(),
                    serde_json::json!({ "effort": mapped, "summary": "auto" }),
                );
            }
            Value::Object(body)
        }
        ResolvedTarget::Anthropic { .. } => {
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
            let thinking_budget: Option<u32> = match effort.as_deref() {
                Some("minimal") => Some(1024),
                Some("low") => Some(2048),
                Some("medium") => Some(6144),
                Some("high") => Some(12288),
                Some("xhigh") | Some("max") | Some("ultra") => Some(24576),
                Some("none") | None => None,
                Some(other) => other.parse::<u32>().ok().filter(|&n| n >= 1024),
            };
            let final_max_tokens = match thinking_budget {
                Some(budget) => scaled_max_tokens.max(budget + 4096),
                None => scaled_max_tokens,
            };
            let mut body = Map::new();
            body.insert("model".to_string(), Value::String(model_id.to_string()));
            body.insert(
                "system".to_string(),
                Value::String(system_prompt.to_string()),
            );
            body.insert("messages".to_string(), Value::Array(msgs));
            body.insert("max_tokens".to_string(), Value::from(final_max_tokens));
            body.insert("stream".to_string(), Value::Bool(stream));
            if let Some(budget) = thinking_budget {
                body.insert(
                    "thinking".to_string(),
                    serde_json::json!({ "type": "enabled", "budget_tokens": budget }),
                );
            }
            Value::Object(body)
        }
        ResolvedTarget::Gemini { .. } => {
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
            let mut gen_cfg = Map::new();
            gen_cfg.insert(
                "maxOutputTokens".to_string(),
                Value::from(scaled_max_tokens),
            );
            if let Some(ref eff) = effort {
                let budget: u32 = match eff.as_str() {
                    "none" => 0,
                    "minimal" => 1024,
                    "low" => 2048,
                    "medium" => 6144,
                    "high" => 12288,
                    "xhigh" | "max" | "ultra" => 24576,
                    other => other.parse::<u32>().unwrap_or(8192),
                };
                gen_cfg.insert(
                    "thinkingConfig".to_string(),
                    serde_json::json!({
                        "includeThoughts": true,
                        "thinkingBudget": budget
                    }),
                );
            }
            serde_json::json!({
                "systemInstruction": { "parts": [{ "text": system_prompt }] },
                "contents": contents,
                "generationConfig": Value::Object(gen_cfg)
            })
        }
        ResolvedTarget::AgentCli { .. } => Value::Null,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_chat_request(
    target: &ResolvedTarget,
    config: &GuiConfigFile,
    model_id: &str,
    system_prompt: &str,
    messages: &[AdvisorChatMessageInput],
    max_tokens: u32,
    stream: bool,
    timeout_secs: u64,
    reasoning_effort: Option<&str>,
) -> Result<reqwest::RequestBuilder, String> {
    let body = build_chat_payload(
        target,
        model_id,
        system_prompt,
        messages,
        max_tokens,
        stream,
        reasoning_effort,
    );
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
            let mut rb = client
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::USER_AGENT, APP_USER_AGENT);
            if let Some(ref k) = api_key {
                rb = rb.header("x-goog-api-key", k);
            }
            Ok(rb.json(&body))
        }
        ResolvedTarget::AgentCli { .. } => {
            Err("Agent CLI backend uses local process streaming, not HTTP requests".to_string())
        }
    }
}

fn extract_events_from_sse_json(v: &Value) -> Vec<(&'static str, String)> {
    let mut events = Vec::new();

    // 1. OpenAI Chat Completions (streaming delta & non-streaming message)
    if let Some(choice) = v.pointer("/choices/0") {
        let reasoning_delta = choice
            .pointer("/delta/reasoning_content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                choice
                    .pointer("/delta/reasoning")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                choice
                    .pointer("/delta/thinking")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            });
        if let Some(r) = reasoning_delta {
            events.push(("reasoning", r.to_string()));
        }

        if let Some(c) = choice.pointer("/delta/content").and_then(Value::as_str) {
            if !c.is_empty() {
                events.push(("delta", c.to_string()));
            }
        }

        if choice.get("delta").is_none() {
            let msg_reasoning = choice
                .pointer("/message/reasoning_content")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    choice
                        .pointer("/message/reasoning")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| {
                    choice
                        .pointer("/message/thinking")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                });
            if let Some(r) = msg_reasoning {
                events.push(("reasoning", r.to_string()));
            }
            if let Some(c) = choice.pointer("/message/content").and_then(Value::as_str) {
                if !c.is_empty() {
                    events.push(("delta", c.to_string()));
                }
            }
        }

        if !events.is_empty() {
            return events;
        }
    }

    // 2. OpenAI Responses API streaming events
    if let Some(ev_type) = v.get("type").and_then(Value::as_str) {
        match ev_type {
            "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
                if let Some(s) = v.get("delta").and_then(Value::as_str) {
                    if !s.is_empty() {
                        events.push(("reasoning", s.to_string()));
                    }
                }
                return events;
            }
            "response.output_text.delta" => {
                if let Some(s) = v.get("delta").and_then(Value::as_str) {
                    if !s.is_empty() {
                        events.push(("delta", s.to_string()));
                    }
                }
                return events;
            }
            _ => {}
        }
    } else if let Some(output) = v.get("output").and_then(Value::as_array) {
        // Non-streaming OpenAI Responses JSON payload
        for item in output {
            let itype = item.get("type").and_then(Value::as_str).unwrap_or("");
            if itype == "reasoning" {
                let r = extract_item_text(item);
                if !r.is_empty() {
                    events.push(("reasoning", r));
                }
            } else if let Some(parts) = item.get("content").and_then(Value::as_array) {
                for p in parts {
                    if let Some(t) = p.get("text").and_then(Value::as_str) {
                        if !t.is_empty() {
                            events.push(("delta", t.to_string()));
                        }
                    }
                }
            }
        }
        if !events.is_empty() {
            return events;
        }
    }

    // 3. Anthropic Messages API (streaming content_block_delta & non-streaming content array)
    if let Some(thinking) = v.pointer("/delta/thinking").and_then(Value::as_str) {
        if !thinking.is_empty() {
            events.push(("reasoning", thinking.to_string()));
        }
    }
    if let Some(text) = v.pointer("/delta/text").and_then(Value::as_str) {
        if !text.is_empty() {
            events.push(("delta", text.to_string()));
        }
    }
    if !events.is_empty() {
        return events;
    }
    if let Some(arr) = v.pointer("/content").and_then(Value::as_array) {
        for block in arr {
            let btype = block.get("type").and_then(Value::as_str).unwrap_or("");
            if btype == "thinking" {
                if let Some(t) = block.get("thinking").and_then(Value::as_str) {
                    if !t.is_empty() {
                        events.push(("reasoning", t.to_string()));
                    }
                }
            } else if let Some(t) = block.get("text").and_then(Value::as_str) {
                if !t.is_empty() {
                    events.push(("delta", t.to_string()));
                }
            }
        }
        if !events.is_empty() {
            return events;
        }
    }

    // 4. Gemini API (candidates/0/content/parts with thought == true vs regular text)
    if let Some(parts) = v
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
    {
        for part in parts {
            let Some(text) = part.get("text").and_then(Value::as_str) else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                events.push(("reasoning", text.to_string()));
            } else {
                events.push(("delta", text.to_string()));
            }
        }
    }

    events
}

// ---------------------------------------------------------------------------
// Connection Test & Streaming Commands
// ---------------------------------------------------------------------------

async fn test_cli_connection(cli_kind: &str, cli_path: &Path) -> AdvisorTestResultDto {
    let started = Instant::now();
    let mut cmd = tokio::process::Command::new(cli_path);
    configure_background_tokio_command(&mut cmd);
    cmd.arg("--version")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .env("DISABLE_AUTOUPDATER", "1")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output_res =
        tokio::time::timeout(Duration::from_secs(CLI_VERSION_TIMEOUT_SECS), cmd.output()).await;
    let latency_ms = started.elapsed().as_millis().max(1) as u64;

    match output_res {
        Err(_) => AdvisorTestResultDto {
            ok: false,
            latency_ms,
            message: format!(
                "{} --version timed out after {}s",
                default_cli_label(cli_kind),
                CLI_VERSION_TIMEOUT_SECS
            ),
        },
        Ok(Err(err)) => AdvisorTestResultDto {
            ok: false,
            latency_ms,
            message: format!("Failed to launch CLI: {err}"),
        },
        Ok(Ok(out)) => {
            let stdout_str = String::from_utf8_lossy(&out.stdout);
            let stderr_str = String::from_utf8_lossy(&out.stderr);
            let first_line = stdout_str
                .lines()
                .chain(stderr_str.lines())
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            if out.status.success() {
                let ver = if first_line.is_empty() {
                    format!("{} ready", default_cli_label(cli_kind))
                } else {
                    truncate_chars(first_line, 120)
                };
                AdvisorTestResultDto {
                    ok: true,
                    latency_ms,
                    message: format!("{ver} ({latency_ms} ms)"),
                }
            } else {
                let detail = if first_line.is_empty() {
                    format!("Exited with status {}", out.status)
                } else {
                    truncate_chars(first_line, 160)
                };
                AdvisorTestResultDto {
                    ok: false,
                    latency_ms,
                    message: detail,
                }
            }
        }
    }
}

#[tauri::command]
pub(crate) async fn advisor_test_connection(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    backend_id: String,
    model_id: String,
) -> Result<AdvisorTestResultDto, String> {
    let config = gui_config_state.snapshot()?;
    let target = match resolve_backend_target(&app, &config, &backend_id).await {
        Ok(t) => t,
        Err(err) if backend_id.starts_with("cli:") || err.starts_with("Custom ") => {
            return Ok(AdvisorTestResultDto {
                ok: false,
                latency_ms: 1,
                message: err,
            });
        }
        Err(err) => return Err(err),
    };

    if let ResolvedTarget::AgentCli { cli_kind, cli_path } = target {
        return Ok(test_cli_connection(&cli_kind, &cli_path).await);
    }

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
        128,
        false,
        25,
        None,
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
            message: format!("HTTP {}: {}", status.as_u16(), truncate_chars(detail.trim(), 180)),
        });
    }
    Ok(AdvisorTestResultDto {
        ok: true,
        latency_ms,
        message: format!("Connected ({latency_ms} ms)"),
    })
}

async fn run_agent_cli_stream<F>(
    app_handle: &tauri::AppHandle,
    stream_id: &str,
    cli_kind: &str,
    cli_path: &Path,
    request: &AdvisorStreamRequest,
    cancel: &CancellationToken,
    emit_ev: F,
) -> Result<(), String>
where
    F: Fn(&str, String),
{
    let flavor = infer_cli_flavor(cli_kind, cli_path);
    let working_dir = resolve_cli_working_dir(request.cwd.as_deref(), &request.scope_paths);
    let args = match flavor {
        "codex" => build_codex_cli_args(
            &request.model_id,
            request.reasoning_effort.as_deref(),
            working_dir.as_deref(),
        ),
        "claude" => build_claude_cli_args(&request.model_id, request.reasoning_effort.as_deref()),
        "gemini" => build_gemini_cli_args(&request.model_id),
        _ => Vec::new(),
    };
    let stdin_prompt = build_cli_stdin_prompt(
        &request.system_prompt,
        &request.messages,
        &request.scope_paths,
        working_dir.as_deref(),
    );

    let mut cmd = tokio::process::Command::new(cli_path);
    configure_background_tokio_command(&mut cmd);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(ref dir) = working_dir {
        cmd.current_dir(dir);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start {} CLI: {e}", default_cli_label(cli_kind)))?;
    let child_pid = child.id();
    if let (Some(pid), Some(state)) = (child_pid, app_handle.try_state::<AdvisorClientState>()) {
        state.register_child_pid(stream_id, pid);
    }

    // Write prompt to stdin concurrently to avoid OS pipe buffer deadlocks on large 16K contexts.
    let stdin_task = child.stdin.take().map(|mut stdin| {
        tokio::spawn(async move {
            let _ = stdin.write_all(stdin_prompt.as_bytes()).await;
            let _ = stdin.flush().await;
            drop(stdin);
        })
    });

    // Drain stderr concurrently (bounded) so the child process never blocks on a full stderr pipe.
    let stderr_task = child.stderr.take().map(|mut stderr| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                match stderr.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let remaining = MAX_STDERR_CAPTURE_BYTES.saturating_sub(buf.len());
                        if remaining > 0 {
                            buf.extend_from_slice(&chunk[..n.min(remaining)]);
                        }
                    }
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    });

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to capture CLI stdout".to_string())?;
    let mut lines = BufReader::new(stdout).lines();
    let mut parser = CliStreamParser::default();
    let mut total_bytes = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(CLI_STREAM_TIMEOUT_SECS);

    let stream_res: Result<(), String> = async {
        loop {
            let next_line = tokio::select! {
                _ = cancel.cancelled() => return Err("Aborted by user".to_string()),
                _ = tokio::time::sleep_until(deadline) => {
                    return Err(format!("CLI stream timed out after {}s", CLI_STREAM_TIMEOUT_SECS));
                }
                line = lines.next_line() => line,
            };
            match next_line {
                Ok(Some(line)) => {
                    total_bytes = total_bytes.saturating_add(line.len());
                    if total_bytes > MAX_STREAM_BYTES {
                        return Err("CLI stream size exceeded 2MB cap".to_string());
                    }
                    for (kind, text) in parser.parse_line(flavor, &line) {
                        emit_ev(kind, text);
                    }
                }
                Ok(None) => break,
                Err(err) => return Err(format!("CLI stdout read error: {err}")),
            }
        }
        Ok(())
    }
    .await;

    if let Some(handle) = stdin_task {
        handle.abort();
    }

    if stream_res.is_err() {
        let _ = child.start_kill();
        if let Some(pid) = child_pid {
            terminate_pid_tree(pid);
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        if let Some(state) = app_handle.try_state::<AdvisorClientState>() {
            state.clear_child_pid(stream_id);
        }
        if let Some(handle) = stderr_task {
            handle.abort();
        }
        return stream_res;
    }

    let exit_status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.start_kill();
            if let Some(pid) = child_pid {
                terminate_pid_tree(pid);
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            if let Some(state) = app_handle.try_state::<AdvisorClientState>() {
                state.clear_child_pid(stream_id);
            }
            return Err("Aborted by user".to_string());
        }
        st = child.wait() => st.map_err(|e| format!("Failed waiting for CLI process: {e}"))?,
    };

    if let Some(state) = app_handle.try_state::<AdvisorClientState>() {
        state.clear_child_pid(stream_id);
    }

    let stderr_text = match stderr_task {
        Some(handle) => tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default(),
        None => String::new(),
    };

    if !exit_status.success() && !parser.emitted_any_delta {
        let err_detail = parser
            .last_error
            .or_else(|| {
                let cleaned = stderr_text.trim();
                (!cleaned.is_empty()).then(|| cleaned.to_string())
            })
            .unwrap_or_else(|| format!("CLI exited with status {exit_status}"));
        return Err(truncate_chars(&err_detail, 320));
    }

    if !parser.emitted_any_delta {
        if let Some(err_detail) = parser.last_error {
            return Err(truncate_chars(&err_detail, 320));
        }
    }

    Ok(())
}

#[tauri::command]
pub(crate) async fn advisor_stream_chat(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    advisor_state: tauri::State<'_, AdvisorClientState>,
    request: AdvisorStreamRequest,
) -> Result<String, String> {
    let config = gui_config_state.snapshot()?;
    let target = resolve_backend_target(&app, &config, &request.backend_id).await?;
    let stream_id = next_advisor_id("stream");
    let cancel = CancellationToken::new();
    advisor_state.register_stream(&stream_id, cancel.clone())?;

    let sid = stream_id.clone();
    let app_handle = app.clone();

    if let ResolvedTarget::AgentCli { cli_kind, cli_path } = target {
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
            let result = run_agent_cli_stream(
                &app_handle,
                &sid,
                &cli_kind,
                &cli_path,
                &request,
                &cancel,
                &emit_ev,
            )
            .await;
            if let Some(state) = app_handle.try_state::<AdvisorClientState>() {
                state.remove_stream(&sid);
            }
            match result {
                Ok(()) => emit_ev("done", String::new()),
                Err(err) => emit_ev("error", err),
            }
        });
        return Ok(stream_id);
    }

    let rb = build_chat_request(
        &target,
        &config,
        request.model_id.trim(),
        &request.system_prompt,
        &request.messages,
        request.max_tokens.unwrap_or(1800),
        true,
        API_STREAM_TIMEOUT_SECS,
        request.reasoning_effort.as_deref(),
    )?;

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
                    truncate_chars(err_txt.trim(), 240)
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
                    if let Some(err_msg) = read_non_empty_str(v.pointer("/error/message")) {
                        return Err(truncate_chars(&err_msg, 240));
                    }
                    for (kind, txt) in extract_events_from_sse_json(&v) {
                        emit_ev(kind, txt);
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
                        if val.get("type").and_then(Value::as_str) == Some("error")
                            || val.get("error").is_some_and(|e| !e.is_null())
                        {
                            let msg = read_non_empty_str(val.pointer("/error/message"))
                                .or_else(|| read_non_empty_str(val.get("message")))
                                .unwrap_or_else(|| truncate_chars(&val.to_string(), 240));
                            return Err(msg);
                        }
                        for (kind, text) in extract_events_from_sse_json(&val) {
                            emit_ev(kind, text);
                        }
                    }
                }
            }
            Ok(())
        }
        .await;

        if let Some(state) = app_handle.try_state::<AdvisorClientState>() {
            state.remove_stream(&sid);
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
    advisor_state.abort_stream(stream_id.trim())
}

pub(crate) fn validate_safe_cli_token(raw: &str, label: &str) -> Result<String, String> {
    let clean = raw.trim();
    if clean.is_empty()
        || clean.len() > 240
        || !clean.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/' | '@' | '+')
        })
    {
        return Err(format!("Invalid {label} token"));
    }
    Ok(clean.to_string())
}

#[cfg(target_os = "windows")]
fn resolve_windows_resume_executable(bin: &str) -> String {
    let mut where_cmd = Command::new("where.exe");
    configure_background_command(&mut where_cmd);
    if let Ok(out) = where_cmd.arg(bin).output() {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let candidates: Vec<String> = stdout
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if let Some(best) = candidates
                .iter()
                .find(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower.ends_with(".exe") || lower.ends_with(".cmd")
                })
                .or_else(|| candidates.first())
            {
                return best.clone();
            }
        }
    }
    if let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) {
        for ext in ["exe", "cmd"] {
            let candidate = app_data.join("npm").join(format!("{bin}.{ext}"));
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        let candidate = local_app_data
            .join("Programs")
            .join(bin)
            .join(format!("{bin}.exe"));
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    bin.to_string()
}

fn spawn_terminal_in_directory(dir: Option<&Path>, argv: &[String]) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use super::agents::{windows_encoded_script, windows_powershell_single_quoted_literal};

        let mut stmts: Vec<String> = Vec::new();
        if let Some(d) = dir {
            stmts.push(format!(
                "Set-Location -LiteralPath {}",
                windows_powershell_single_quoted_literal(&d.to_string_lossy())
            ));
        }
        if !argv.is_empty() {
            let exe = resolve_windows_resume_executable(&argv[0]);
            let mut invoke_parts = vec![
                "&".to_string(),
                windows_powershell_single_quoted_literal(&exe),
            ];
            for arg in &argv[1..] {
                invoke_parts.push(windows_powershell_single_quoted_literal(arg));
            }
            stmts.push(invoke_parts.join(" "));
        }
        let script = stmts.join("; ");
        let encoded = windows_encoded_script(&script);

        let mut wt = Command::new("wt.exe");
        wt.arg("new-tab");
        if let Some(d) = dir {
            wt.arg("-d").arg(d);
        }
        wt.args(["--", "powershell.exe", "-NoExit", "-EncodedCommand", &encoded])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if wt.spawn().is_ok() {
            return Ok(());
        }

        let mut ps = Command::new("powershell.exe");
        if let Some(d) = dir {
            ps.current_dir(d);
        }
        ps.args(["-NoExit", "-EncodedCommand", &encoded])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        ps.spawn()
            .map_err(|e| format!("Failed to open native PowerShell terminal: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let cmd_str = if argv.is_empty() {
            "exec $SHELL".to_string()
        } else {
            argv.iter()
                .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let full = if let Some(d) = dir {
            let escaped = d.to_string_lossy().replace('\'', "'\\''");
            format!("cd '{escaped}' && {cmd_str}")
        } else {
            cmd_str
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
        let cmd_str = if argv.is_empty() {
            "exec ${SHELL:-sh}".to_string()
        } else {
            argv.iter()
                .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut cmd = Command::new("x-terminal-emulator");
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        cmd.args(["-e", "sh", "-lc", &format!("{cmd_str}; exec sh")]);
        cmd.spawn()
            .map_err(|e| format!("Failed to open terminal emulator: {e}"))?;
        Ok(())
    }
}

#[tauri::command]
pub(crate) fn advisor_launch_session_resume(
    client: String,
    session_id: String,
    workspace_path: Option<String>,
) -> Result<(), String> {
    let clean_id = validate_safe_cli_token(&session_id, "session_id")?;
    let argv = match client.trim().to_ascii_lowercase().as_str() {
        "codex" => vec!["codex".into(), "resume".into(), clean_id],
        "claude" => vec!["claude".into(), "--resume".into(), clean_id],
        other => return Err(format!("Native resume not supported for client '{other}'")),
    };
    let valid_dir = workspace_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir());
    spawn_terminal_in_directory(valid_dir.as_deref(), &argv)
}

#[tauri::command]
pub(crate) async fn workflow_discover_clients(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    acp_state: tauri::State<'_, super::acp::AcpState>,
    core_state: tauri::State<'_, super::WpCoreState>,
    hub_state: tauri::State<'_, super::WpHubState>,
) -> Result<Vec<super::workflow_clients::WorkflowDiscoveredClientDto>, String> {
    super::workflow_clients::run_workflow_discover_clients(
        app,
        gui_config_state,
        acp_state,
        core_state,
        hub_state,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn workflow_launch_client(
    app: tauri::AppHandle,
    gui_config_state: tauri::State<'_, GuiConfigState>,
    core_state: tauri::State<'_, super::WpCoreState>,
    hub_state: tauri::State<'_, super::WpHubState>,
    client_id: String,
    project_id: Option<String>,
    project_path: Option<String>,
    workflow_id: Option<String>,
    prompt_text: Option<String>,
    custom_cli_command: Option<String>,
) -> Result<super::workflow_clients::WorkflowLaunchClientResultDto, String> {
    super::workflow_clients::run_workflow_launch_client(
        app,
        gui_config_state,
        core_state,
        hub_state,
        client_id,
        project_id,
        project_path,
        workflow_id,
        prompt_text,
        custom_cli_command,
    )
    .await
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
        assert_eq!(imported.mode, "api");
        assert!(imported.supports_reasoning);
        assert!(imported.reasoning_levels.contains(&"high".to_string()));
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

    #[test]
    fn builds_strict_readonly_cli_args_for_codex_claude_and_gemini() {
        let dir = Path::new("/workspace/demo");

        // Codex: strictly --sandbox read-only, --ephemeral, --skip-git-repo-check, --json, max -> xhigh, -C <dir>, stdin '-'
        let codex_args = build_codex_cli_args("gpt-5.4", Some("max"), Some(dir));
        assert_eq!(
            codex_args,
            vec![
                "exec",
                "--sandbox",
                "read-only",
                "--ephemeral",
                "--skip-git-repo-check",
                "--json",
                "-m",
                "gpt-5.4",
                "-c",
                "model_reasoning_effort=\"xhigh\"",
                "-C",
                "/workspace/demo",
                "-",
            ]
        );
        // Codex auto reasoning + default model omits -m and -c
        let codex_auto = build_codex_cli_args("default", Some("auto"), None);
        assert!(!codex_auto.contains(&"-m".to_string()));
        assert!(!codex_auto.contains(&"-c".to_string()));
        assert!(codex_auto.contains(&"--sandbox".to_string()));
        assert!(codex_auto.contains(&"read-only".to_string()));

        // Claude: strictly --permission-mode plan, xhigh -> max
        let claude_args = build_claude_cli_args("claude-opus-4-6", Some("xhigh"));
        assert_eq!(
            claude_args,
            vec![
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-mode",
                "plan",
                "--model",
                "claude-opus-4-6",
                "--effort",
                "max",
            ]
        );
        // Claude skips --effort for auto / none
        let claude_none = build_claude_cli_args("claude-sonnet-4-6", Some("none"));
        assert!(!claude_none.contains(&"--effort".to_string()));

        // Gemini: strictly read-only, NEVER --yolo
        let gemini_args = build_gemini_cli_args("gemini-2.5-pro");
        assert_eq!(
            gemini_args,
            vec![
                "-p",
                "",
                "--output-format",
                "stream-json",
                "--model",
                "gemini-2.5-pro",
            ]
        );
        assert!(!gemini_args.iter().any(|a| a.contains("yolo")));
    }

    #[test]
    fn parses_codex_jsonl_events_with_reasoning_tools_and_deduplication() {
        let mut parser = CliStreamParser::default();

        // 1. Reasoning item
        let r1 = parser.parse_line(
            "codex",
            r#"{"type":"item.completed","item":{"id":"rs_1","type":"reasoning","text":"Checking recent git commits first."}}"#,
        );
        assert_eq!(
            r1,
            vec![("reasoning", "Checking recent git commits first.".to_string())]
        );

        // 2. Read-only command execution (started + completed deduplicated by item.id!)
        let t1 = parser.parse_line(
            "codex",
            r#"{"type":"item.started","item":{"id":"cmd_1","type":"command_execution","command":"git log -n 5"}}"#,
        );
        assert_eq!(t1, vec![("tool", "只读命令: git log -n 5".to_string())]);
        let t1_dup = parser.parse_line(
            "codex",
            r#"{"type":"item.completed","item":{"id":"cmd_1","type":"command_execution","command":"git log -n 5","exit_code":0}}"#,
        );
        assert!(t1_dup.is_empty());

        // 3. File read + MCP tool call
        let t2 = parser.parse_line(
            "codex",
            r#"{"type":"item.started","item":{"id":"fr_1","type":"file_read","path":"README.md"}}"#,
        );
        assert_eq!(t2, vec![("tool", "读取: README.md".to_string())]);

        // 4. Streamed agent message deltas followed by final item.completed -> MUST NOT duplicate!
        let d1 = parser.parse_line(
            "codex",
            r#"{"type":"item.agentMessage.delta","item_id":"msg_1","delta":"Hello "}"#,
        );
        let d2 = parser.parse_line(
            "codex",
            r#"{"type":"item.agentMessage.delta","item_id":"msg_1","delta":"world!"}"#,
        );
        let d_final = parser.parse_line(
            "codex",
            r#"{"type":"item.completed","item":{"id":"msg_1","type":"agent_message","text":"Hello world!"}}"#,
        );
        assert_eq!(d1, vec![("delta", "Hello ".to_string())]);
        assert_eq!(d2, vec![("delta", "world!".to_string())]);
        assert!(d_final.is_empty());

        // 5. Non-streamed completed message emits once cleanly.
        let d_direct = parser.parse_line(
            "codex",
            r#"{"type":"item.completed","item":{"id":"msg_2","type":"agent_message","text":"Summary done."}}"#,
        );
        assert_eq!(d_direct, vec![("delta", "Summary done.".to_string())]);
        assert!(parser.emitted_any_delta);
    }

    #[test]
    fn parses_claude_and_gemini_cli_stream_json() {
        let mut claude = CliStreamParser::default();
        assert_eq!(
            claude.parse_line(
                "claude",
                r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"Inspecting plan..."}}}"#,
            ),
            vec![("reasoning", "Inspecting plan...".to_string())]
        );
        assert_eq!(
            claude.parse_line(
                "claude",
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tu_1","name":"Read","input":{"file_path":"Cargo.toml"}},{"type":"text","text":"All clear."}]}}"#,
            ),
            vec![
                ("tool", "读取: Cargo.toml".to_string()),
                ("delta", "All clear.".to_string()),
            ]
        );
        // Result event does not duplicate already-streamed delta.
        assert!(claude
            .parse_line(
                "claude",
                r#"{"type":"result","subtype":"success","is_error":false,"result":"All clear."}"#,
            )
            .is_empty());

        let mut gemini = CliStreamParser::default();
        assert_eq!(
            gemini.parse_line(
                "gemini",
                r#"{"type":"thought","content":"Checking repo structure"}"#,
            ),
            vec![("reasoning", "Checking repo structure".to_string())]
        );
        assert_eq!(
            gemini.parse_line(
                "gemini",
                r#"{"type":"tool_use","tool_id":"gt_1","tool_name":"read_file","parameters":{"path":"src/main.rs"}}"#,
            ),
            vec![("tool", "读取: src/main.rs".to_string())]
        );
        assert_eq!(
            gemini.parse_line(
                "gemini",
                r#"{"type":"message","role":"assistant","content":"Done.","delta":true}"#,
            ),
            vec![("delta", "Done.".to_string())]
        );
    }

    #[test]
    fn extracts_reasoning_and_content_from_all_four_api_sse_protocols() {
        // OpenAI Chat: reasoning_content + content in same chunk
        let oai_chat = serde_json::json!({
            "choices": [{
                "delta": {
                    "reasoning_content": "step 1",
                    "content": "answer"
                }
            }]
        });
        assert_eq!(
            extract_events_from_sse_json(&oai_chat),
            vec![
                ("reasoning", "step 1".to_string()),
                ("delta", "answer".to_string()),
            ]
        );

        // OpenAI Responses: reasoning_summary_text.delta + output_text.delta
        let oai_resp_r = serde_json::json!({
            "type": "response.reasoning_summary_text.delta",
            "delta": "evaluating git status"
        });
        assert_eq!(
            extract_events_from_sse_json(&oai_resp_r),
            vec![("reasoning", "evaluating git status".to_string())]
        );
        let oai_resp_t = serde_json::json!({
            "type": "response.output_text.delta",
            "delta": "final text"
        });
        assert_eq!(
            extract_events_from_sse_json(&oai_resp_t),
            vec![("delta", "final text".to_string())]
        );

        // Anthropic: delta.thinking + delta.text
        let ant_r = serde_json::json!({
            "type": "content_block_delta",
            "delta": { "type": "thinking_delta", "thinking": "deep thought" }
        });
        assert_eq!(
            extract_events_from_sse_json(&ant_r),
            vec![("reasoning", "deep thought".to_string())]
        );
        let ant_t = serde_json::json!({
            "type": "content_block_delta",
            "delta": { "type": "text_delta", "text": "hello" }
        });
        assert_eq!(
            extract_events_from_sse_json(&ant_t),
            vec![("delta", "hello".to_string())]
        );

        // Gemini: thought == true part + normal text part in same payload
        let gem = serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "text": "internal thought", "thought": true },
                        { "text": "visible reply" }
                    ]
                }
            }]
        });
        assert_eq!(
            extract_events_from_sse_json(&gem),
            vec![
                ("reasoning", "internal thought".to_string()),
                ("delta", "visible reply".to_string()),
            ]
        );
    }

    #[test]
    fn builds_reasoning_payloads_and_scales_max_tokens_across_all_four_protocols() {
        let msgs = vec![AdvisorChatMessageInput {
            role: "user".to_string(),
            content: "Diagnose my workspace".to_string(),
        }];

        // 1. OpenAiChat with high -> reasoning_effort = "high", max_tokens >= 16384
        let oai_chat = build_chat_payload(
            &ResolvedTarget::OpenAiChat {
                url: "http://127.0.0.1:8317/v1/chat/completions".to_string(),
                api_key: None,
                extra_headers: vec![],
                use_core_client: true,
            },
            "o3",
            "sys",
            &msgs,
            1800,
            true,
            Some("high"),
        );
        assert_eq!(oai_chat["reasoning_effort"], "high");
        assert_eq!(oai_chat["max_tokens"], 16384);

        // OpenAiChat with auto -> no reasoning_effort, preserves requested max_tokens
        let oai_auto = build_chat_payload(
            &ResolvedTarget::OpenAiChat {
                url: "http://127.0.0.1:8317/v1/chat/completions".to_string(),
                api_key: None,
                extra_headers: vec![],
                use_core_client: true,
            },
            "gpt-5.4",
            "sys",
            &msgs,
            1800,
            true,
            Some("auto"),
        );
        assert!(oai_auto.get("reasoning_effort").is_none());
        assert_eq!(oai_auto["max_tokens"], 1800);

        // 2. OpenAiResponses with medium -> reasoning { effort: "medium", summary: "auto" }, max_output_tokens >= 8192
        let oai_resp = build_chat_payload(
            &ResolvedTarget::OpenAiResponses {
                url: "http://127.0.0.1:19999/v1/responses".to_string(),
                api_key: None,
                use_core_client: false,
            },
            "gpt-5.4",
            "sys",
            &msgs,
            1800,
            true,
            Some("medium"),
        );
        assert_eq!(oai_resp["reasoning"]["effort"], "medium");
        assert_eq!(oai_resp["reasoning"]["summary"], "auto");
        assert_eq!(oai_resp["max_output_tokens"], 8192);

        // 3. Anthropic with low -> budget 2048, max_tokens >= 2048 + 4096 = 6144
        let ant_low = build_chat_payload(
            &ResolvedTarget::Anthropic {
                url: "http://127.0.0.1:19998/v1/messages".to_string(),
                api_key: None,
            },
            "claude-sonnet-4-6",
            "sys",
            &msgs,
            1800,
            true,
            Some("low"),
        );
        assert_eq!(ant_low["thinking"]["type"], "enabled");
        assert_eq!(ant_low["thinking"]["budget_tokens"], 2048);
        assert_eq!(ant_low["max_tokens"], 6144);

        // Anthropic with max -> budget 24576, max_tokens >= 32768
        let ant_max = build_chat_payload(
            &ResolvedTarget::Anthropic {
                url: "http://127.0.0.1:19998/v1/messages".to_string(),
                api_key: None,
            },
            "claude-opus-4-6",
            "sys",
            &msgs,
            1800,
            true,
            Some("max"),
        );
        assert_eq!(ant_max["thinking"]["budget_tokens"], 24576);
        assert_eq!(ant_max["max_tokens"], 32768);

        // 4. Gemini with high & none
        let gem_high = build_chat_payload(
            &ResolvedTarget::Gemini {
                base_url: "http://127.0.0.1:19997".to_string(),
                api_key: None,
            },
            "gemini-2.5-pro",
            "sys",
            &msgs,
            1800,
            true,
            Some("high"),
        );
        assert_eq!(
            gem_high["generationConfig"]["thinkingConfig"]["includeThoughts"],
            true
        );
        assert_eq!(
            gem_high["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            12288
        );
        assert_eq!(gem_high["generationConfig"]["maxOutputTokens"], 16384);

        let gem_none = build_chat_payload(
            &ResolvedTarget::Gemini {
                base_url: "http://127.0.0.1:19997".to_string(),
                api_key: None,
            },
            "gemini-2.5-flash",
            "sys",
            &msgs,
            1800,
            true,
            Some("none"),
        );
        assert_eq!(
            gem_none["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            0
        );
        assert_eq!(gem_none["generationConfig"]["maxOutputTokens"], 1800);
    }

    #[test]
    fn registers_custom_cli_path_and_preserves_local_file_entries() {
        let root = crate::unique_test_temp_path("advisor-cli-registry-test");
        fs::create_dir_all(&root).unwrap();
        let reg_path = root.join("advisor_imported_clients.json");
        let fake_bin = root.join("my-codex.exe");
        fs::write(&fake_bin, b"stub").unwrap();

        let registered =
            register_cli_path_at(&reg_path, "codex", &fake_bin, Some("Custom Codex".into()))
                .unwrap();
        assert_eq!(registered.id, "cli:codex");
        assert_eq!(registered.mode, "cli");
        assert_eq!(registered.cli_kind.as_deref(), Some("codex"));
        assert!(registered.available);
        assert!(registered.supports_reasoning);
        assert!(registered.cli_path.is_some());

        let custom_bin = root.join("custom-agent.exe");
        fs::write(&custom_bin, b"stub").unwrap();
        let custom_dto =
            register_cli_path_at(&reg_path, "custom", &custom_bin, None).unwrap();
        assert!(custom_dto.id.starts_with("cli:custom:"));
        assert!(custom_dto.removable);
        remove_client_file_from(&reg_path, &custom_dto.id).unwrap();

        let records = load_imported_clients_from(&reg_path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].cli_kind.as_deref(), Some("codex"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_codex_and_claude_models_strictly_readonly() {
        let root = crate::unique_test_temp_path("advisor-model-discovery");
        fs::create_dir_all(&root).unwrap();
        let codex_cfg = root.join("config.toml");
        fs::write(
            &codex_cfg,
            "model = \"custom-codex-default\"\nmodel_catalog_json = \"custom-catalog.json\"\n",
        )
        .unwrap();
        fs::write(
            root.join("custom-catalog.json"),
            r#"{"models":[{"slug":"visible-model","visibility":"list"},{"slug":"secret-hidden","visibility":"hide"}]}"#,
        )
        .unwrap();

        let codex_models = discover_codex_models_from_dir(Some(&root));
        assert_eq!(codex_models.first().map(String::as_str), Some("custom-codex-default"));
        assert!(codex_models.contains(&"visible-model".to_string()));
        assert!(!codex_models.contains(&"secret-hidden".to_string()));

        let claude_settings = root.join("settings.json");
        fs::write(
            &claude_settings,
            r#"{"model":"claude-custom-top","env":{"ANTHROPIC_MODEL":"claude-env-model"}}"#,
        )
        .unwrap();
        let claude_models = discover_claude_models_from_file(Some(&claude_settings));
        assert_eq!(claude_models.first().map(String::as_str), Some("claude-custom-top"));
        assert!(claude_models.contains(&"claude-env-model".to_string()));
        assert!(!claude_models.contains(&"claude-sonnet-4-6".to_string()));

        let empty_claude = root.join("empty-settings.json");
        fs::write(&empty_claude, "{}").unwrap();
        assert!(discover_claude_models_from_file(Some(&empty_claude)).is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn allows_arbitrary_model_ids_and_reasoning_efforts_without_hardcoded_rejections() {
        // 1. normalize_reasoning_effort preserves known aliases, maps auto/default/empty to None,
        // and passes through arbitrary non-control strings up to 64 chars.
        assert_eq!(normalize_reasoning_effort(None), None);
        assert_eq!(normalize_reasoning_effort(Some("")), None);
        assert_eq!(normalize_reasoning_effort(Some("auto")), None);
        assert_eq!(normalize_reasoning_effort(Some("default")), None);
        assert_eq!(normalize_reasoning_effort(Some("med")), Some("medium".into()));
        assert_eq!(normalize_reasoning_effort(Some("off")), Some("none".into()));
        assert_eq!(normalize_reasoning_effort(Some("0")), Some("none".into()));
        assert_eq!(
            normalize_reasoning_effort(Some("extra_high")),
            Some("xhigh".into())
        );
        assert_eq!(
            normalize_reasoning_effort(Some("extra-high")),
            Some("xhigh".into())
        );
        assert_eq!(
            normalize_reasoning_effort(Some("minimal")),
            Some("minimal".into())
        );
        assert_eq!(
            normalize_reasoning_effort(Some("ultra")),
            Some("ultra".into())
        );
        assert_eq!(
            normalize_reasoning_effort(Some("deep-think-v2")),
            Some("deep-think-v2".into())
        );
        assert_eq!(normalize_reasoning_effort(Some("bad\neffort")), None);
        assert_eq!(normalize_reasoning_effort(Some(&"a".repeat(65))), None);

        // 2. CLI arg builders pass through arbitrary models & reasoning efforts (while claude "none" omits --effort).
        let arbitrary_model = "my-org/custom-model@2027+thinking";
        let codex_args = build_codex_cli_args(arbitrary_model, Some("ultra"), None);
        assert!(codex_args.contains(&arbitrary_model.to_string()));
        assert!(codex_args.contains(&"model_reasoning_effort=\"ultra\"".to_string()));

        let claude_args = build_claude_cli_args(arbitrary_model, Some("minimal"));
        assert!(claude_args.contains(&arbitrary_model.to_string()));
        assert!(claude_args.contains(&"--effort".to_string()));
        assert!(claude_args.contains(&"minimal".to_string()));
        let claude_none = build_claude_cli_args(arbitrary_model, Some("none"));
        assert!(!claude_none.contains(&"--effort".to_string()));

        // 3. API payloads pass through arbitrary models & reasoning efforts cleanly across all 4 protocols.
        let msgs = vec![AdvisorChatMessageInput {
            role: "user".to_string(),
            content: "Check status".to_string(),
        }];
        let oai_chat = build_chat_payload(
            &ResolvedTarget::OpenAiChat {
                url: "http://127.0.0.1:19999/v1/chat/completions".to_string(),
                api_key: None,
                extra_headers: vec![],
                use_core_client: false,
            },
            arbitrary_model,
            "sys",
            &msgs,
            1024,
            false,
            Some("ultra"),
        );
        assert_eq!(oai_chat["model"], arbitrary_model);
        assert_eq!(oai_chat["reasoning_effort"], "ultra");

        let oai_resp = build_chat_payload(
            &ResolvedTarget::OpenAiResponses {
                url: "http://127.0.0.1:19999/v1/responses".to_string(),
                api_key: None,
                use_core_client: false,
            },
            arbitrary_model,
            "sys",
            &msgs,
            1024,
            false,
            Some("minimal"),
        );
        assert_eq!(oai_resp["model"], arbitrary_model);
        assert_eq!(oai_resp["reasoning"]["effort"], "minimal");

        let ant = build_chat_payload(
            &ResolvedTarget::Anthropic {
                url: "http://127.0.0.1:19998/v1/messages".to_string(),
                api_key: None,
            },
            arbitrary_model,
            "sys",
            &msgs,
            1024,
            false,
            Some("ultra"),
        );
        assert_eq!(ant["model"], arbitrary_model);
        assert_eq!(ant["thinking"]["budget_tokens"], 24576);

        let gem = build_chat_payload(
            &ResolvedTarget::Gemini {
                base_url: "http://127.0.0.1:19997".to_string(),
                api_key: None,
            },
            arbitrary_model,
            "sys",
            &msgs,
            1024,
            false,
            Some("deep-custom"),
        );
        assert_eq!(
            gem["generationConfig"]["thinkingConfig"]["includeThoughts"],
            true
        );

        // 4. validate_safe_cli_token allows @, +, and up to 240 chars while rejecting shell punctuation.
        assert_eq!(
            validate_safe_cli_token(arbitrary_model, "model_id").unwrap(),
            arbitrary_model
        );
        let long_200 = format!("org/{}", "m".repeat(196));
        assert_eq!(long_200.len(), 200);
        assert!(validate_safe_cli_token(&long_200, "model_id").is_ok());
        assert!(validate_safe_cli_token(&"x".repeat(241), "model_id").is_err());
        assert!(validate_safe_cli_token("bad;token", "model_id").is_err());
    }
}
