//! Zero-trust remote server registry, DPAPI credential storage, and async russh operations.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::Utc;
use regex::Regex;
use russh::keys::{decode_secret_key, HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{client, ChannelMsg};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const STORE_FILE_NAME: &str = "remote_servers.json";
const DPAPI_ENTROPY: &[u8] = b"work-flow-remote-servers-dpapi-v1";
const LOG_EVENT_NAME: &str = "remote-server-log";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
const JOB_TIMEOUT: Duration = Duration::from_secs(1800);
const MAX_STREAM_CHUNK: usize = 32 * 1024;
const MAX_EXCERPT_BYTES: usize = 32 * 1024;

const SETUP_RUNNER_SCRIPT: &str = include_str!("../../../scripts/setup_linux_runner.sh");
const DEPLOY_RELAY_SCRIPT: &str = include_str!("../../../scripts/deploy_relay_remote.sh");

#[derive(Default)]
pub(crate) struct RemoteServersState {
    io_lock: Mutex<()>,
    active_jobs: Mutex<HashMap<String, CancellationToken>>,
}

impl RemoteServersState {
    fn register_job(&self, job_id: &str, token: CancellationToken) {
        if let Ok(mut guard) = self.active_jobs.lock() {
            guard.insert(job_id.to_string(), token);
        }
    }

    fn remove_job(&self, job_id: &str) {
        if let Ok(mut guard) = self.active_jobs.lock() {
            guard.remove(job_id);
        }
    }

    pub(crate) fn abort_job(&self, job_id: &str) -> bool {
        if let Ok(mut guard) = self.active_jobs.lock() {
            if let Some(tok) = guard.remove(job_id.trim()) {
                tok.cancel();
                return true;
            }
        }
        false
    }

    pub(crate) fn shutdown(&self) {
        if let Ok(mut guard) = self.active_jobs.lock() {
            for (_, tok) in guard.drain() {
                tok.cancel();
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RemoteServerRole {
    BuilderHeavy,
    BuilderFast,
    RelayEdge,
    Lightweight,
}

impl Default for RemoteServerRole {
    fn default() -> Self {
        Self::BuilderHeavy
    }
}

impl RemoteServerRole {
    fn as_str(&self) -> &'static str {
        match self {
            Self::BuilderHeavy => "builder_heavy",
            Self::BuilderFast => "builder_fast",
            Self::RelayEdge => "relay_edge",
            Self::Lightweight => "lightweight",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RemoteAuthMode {
    Password,
    KeyFile,
    KeyInline,
}

impl Default for RemoteAuthMode {
    fn default() -> Self {
        Self::KeyFile
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteHostProbeDto {
    pub(crate) os_pretty: String,
    pub(crate) arch: String,
    pub(crate) cpu_cores: u32,
    pub(crate) mem_total_mb: u64,
    pub(crate) mem_avail_mb: u64,
    pub(crate) disk_avail_gb: f64,
    pub(crate) has_rust: bool,
    pub(crate) has_node: bool,
    pub(crate) has_pnpm: bool,
    pub(crate) has_sccache: bool,
    pub(crate) has_lld: bool,
    pub(crate) has_xwin: bool,
    pub(crate) runner_service_active: bool,
    pub(crate) relay_service_active: bool,
    pub(crate) recommended_role: String,
    pub(crate) capability_warning: Option<String>,
    pub(crate) latency_ms: u64,
    pub(crate) probed_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StoredRemoteServer {
    id: String,
    name: String,
    host: String,
    port: u16,
    username: String,
    role: RemoteServerRole,
    auth_mode: RemoteAuthMode,
    #[serde(default)]
    key_path: Option<String>,
    #[serde(default)]
    enc_password: Option<String>,
    #[serde(default)]
    enc_private_key: Option<String>,
    #[serde(default)]
    enc_passphrase: Option<String>,
    #[serde(default)]
    is_default_builder: bool,
    #[serde(default)]
    host_key_fingerprint: Option<String>,
    #[serde(default)]
    last_probe: Option<RemoteHostProbeDto>,
    #[serde(default)]
    notes: Option<String>,
    created_at: String,
    updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct StoredRemoteServersFile {
    version: u32,
    #[serde(default)]
    servers: Vec<StoredRemoteServer>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteServerSummaryDto {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) username: String,
    pub(crate) role: RemoteServerRole,
    pub(crate) auth_mode: RemoteAuthMode,
    pub(crate) key_path: Option<String>,
    pub(crate) is_default_builder: bool,
    pub(crate) host_key_fingerprint: Option<String>,
    pub(crate) has_password: bool,
    pub(crate) has_private_key: bool,
    pub(crate) has_passphrase: bool,
    pub(crate) last_probe: Option<RemoteHostProbeDto>,
    pub(crate) notes: Option<String>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

impl From<&StoredRemoteServer> for RemoteServerSummaryDto {
    fn from(s: &StoredRemoteServer) -> Self {
        Self {
            id: s.id.clone(),
            name: s.name.clone(),
            host: s.host.clone(),
            port: s.port,
            username: s.username.clone(),
            role: s.role.clone(),
            auth_mode: s.auth_mode.clone(),
            key_path: s.key_path.clone(),
            is_default_builder: s.is_default_builder,
            host_key_fingerprint: s.host_key_fingerprint.clone(),
            has_password: s
                .enc_password
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty()),
            has_private_key: s
                .enc_private_key
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty()),
            has_passphrase: s
                .enc_passphrase
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty()),
            last_probe: s.last_probe.clone(),
            notes: s.notes.clone(),
            created_at: s.created_at.clone(),
            updated_at: s.updated_at.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteServerUpsertInput {
    #[serde(default)]
    pub(crate) id: Option<String>,
    pub(crate) name: String,
    pub(crate) host: String,
    #[serde(default)]
    pub(crate) port: Option<u16>,
    pub(crate) username: String,
    #[serde(default)]
    pub(crate) role: Option<RemoteServerRole>,
    #[serde(default)]
    pub(crate) auth_mode: Option<RemoteAuthMode>,
    #[serde(default)]
    pub(crate) password: Option<String>,
    #[serde(default)]
    pub(crate) key_path: Option<String>,
    #[serde(default)]
    pub(crate) private_key_pem: Option<String>,
    #[serde(default)]
    pub(crate) passphrase: Option<String>,
    #[serde(default)]
    pub(crate) is_default_builder: Option<bool>,
    #[serde(default)]
    pub(crate) clear_password: Option<bool>,
    #[serde(default)]
    pub(crate) clear_private_key: Option<bool>,
    #[serde(default)]
    pub(crate) clear_passphrase: Option<bool>,
    #[serde(default)]
    pub(crate) reset_host_fingerprint: Option<bool>,
    #[serde(default)]
    pub(crate) notes: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SshConfigImportCandidateDto {
    pub(crate) alias: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) username: String,
    pub(crate) key_path: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteOpResultDto {
    pub(crate) ok: bool,
    pub(crate) job_id: String,
    pub(crate) exit_code: Option<i32>,
    pub(crate) needs_host_key_trust: bool,
    pub(crate) observed_fingerprint: Option<String>,
    pub(crate) observed_key_type: Option<String>,
    pub(crate) host_key_mismatch: bool,
    pub(crate) probe: Option<RemoteHostProbeDto>,
    pub(crate) message: String,
    pub(crate) output_excerpt: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoteLogEventPayload {
    job_id: String,
    server_id: String,
    stream: String, // "stdout" | "stderr" | "status" | "error" | "done"
    line: String,
}

fn next_job_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{nanos}")
}

fn workflow_config_dir() -> Result<PathBuf, String> {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let p = PathBuf::from(appdata).join("com.workflow.desktop");
            return Ok(p);
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return Ok(PathBuf::from(profile)
                .join("AppData")
                .join("Roaming")
                .join("com.workflow.desktop"));
        }
        Err("Unable to resolve %APPDATA% for Work Flow server store".to_string())
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .ok_or_else(|| "Unable to resolve HOME for Work Flow server store".to_string())?;
        Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("com.workflow.desktop"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            return Ok(PathBuf::from(xdg).join("com.workflow.desktop"));
        }
        let home = std::env::var_os("HOME")
            .ok_or_else(|| "Unable to resolve HOME for Work Flow server store".to_string())?;
        Ok(PathBuf::from(home)
            .join(".config")
            .join("com.workflow.desktop"))
    }
}

fn store_path() -> Result<PathBuf, String> {
    Ok(workflow_config_dir()?.join(STORE_FILE_NAME))
}

#[cfg(windows)]
fn encrypt_secret(plain: &str) -> Result<String, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    if plain.is_empty() {
        return Ok(String::new());
    }
    let bytes = plain.as_bytes();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| "Secret too large for DPAPI".to_string())?,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: DPAPI_ENTROPY.len() as u32,
        pbData: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            &entropy_blob,
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() {
        return Err("Windows DPAPI CryptProtectData failed".to_string());
    }
    let encrypted = unsafe {
        std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
    };
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(format!("dpapi:{}", B64.encode(encrypted)))
}

#[cfg(windows)]
fn decrypt_secret(stored: &str) -> Result<Zeroizing<String>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let Some(payload) = stored.strip_prefix("dpapi:") else {
        return Err("Unsupported secret encoding (expected dpapi:)".to_string());
    };
    let cipher = Zeroizing::new(
        B64.decode(payload)
            .map_err(|e| format!("Corrupt DPAPI payload: {e}"))?,
    );
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher
            .len()
            .try_into()
            .map_err(|_| "Corrupt DPAPI payload length".to_string())?,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: DPAPI_ENTROPY.len() as u32,
        pbData: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            &entropy_blob,
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() {
        return Err("Windows DPAPI CryptUnprotectData failed".to_string());
    }
    let raw = unsafe {
        Zeroizing::new(
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec(),
        )
    };
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    let text = String::from_utf8(raw.to_vec())
        .map_err(|_| "Decrypted secret is not valid UTF-8".to_string())?;
    Ok(Zeroizing::new(text))
}

#[cfg(not(windows))]
fn encrypt_secret(plain: &str) -> Result<String, String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    let masked: Vec<u8> = plain
        .as_bytes()
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ DPAPI_ENTROPY[i % DPAPI_ENTROPY.len()])
        .collect();
    Ok(format!("local64:{}", B64.encode(masked)))
}

#[cfg(not(windows))]
fn decrypt_secret(stored: &str) -> Result<Zeroizing<String>, String> {
    let Some(payload) = stored.strip_prefix("local64:") else {
        return Err("Unsupported secret encoding".to_string());
    };
    let raw = Zeroizing::new(
        B64.decode(payload)
            .map_err(|e| format!("Invalid secret payload: {e}"))?,
    );
    let plain_bytes: Vec<u8> = raw
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ DPAPI_ENTROPY[i % DPAPI_ENTROPY.len()])
        .collect();
    let text = String::from_utf8(plain_bytes)
        .map_err(|_| "Decrypted secret is not valid UTF-8".to_string())?;
    Ok(Zeroizing::new(text))
}

fn load_store_from(path: &Path) -> StoredRemoteServersFile {
    let Ok(raw) = fs::read_to_string(path) else {
        return StoredRemoteServersFile {
            version: 1,
            servers: Vec::new(),
        };
    };
    serde_json::from_str(&raw).unwrap_or(StoredRemoteServersFile {
        version: 1,
        servers: Vec::new(),
    })
}

fn save_store_to(path: &Path, store: &StoredRemoteServersFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create config directory: {e}"))?;
    }
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| format!("Failed to serialize remote servers: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = fs::File::create(&tmp)
            .map_err(|e| format!("Failed to create temporary store file: {e}"))?;
        f.write_all(json.as_bytes())
            .map_err(|e| format!("Failed to write store file: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("Failed to flush store file: {e}"))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path).map_err(|e| format!("Failed to commit remote servers store: {e}"))?;
    Ok(())
}

pub(crate) fn validate_host(raw: &str) -> Result<String, String> {
    let clean = raw.trim();
    if clean.is_empty() || clean.len() > 253 {
        return Err("Host must be 1..253 characters".to_string());
    }
    if clean.starts_with('-')
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
    {
        return Err("Host contains invalid characters".to_string());
    }
    Ok(clean.to_string())
}

pub(crate) fn validate_username(raw: &str) -> Result<String, String> {
    let clean = raw.trim();
    if clean.is_empty() || clean.len() > 64 {
        return Err("Username must be 1..64 characters".to_string());
    }
    if clean.starts_with('-')
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err("Username contains invalid characters".to_string());
    }
    Ok(clean.to_string())
}

pub(crate) fn validate_port(port: u16) -> Result<u16, String> {
    if port == 0 {
        return Err("SSH port must be between 1 and 65535".to_string());
    }
    Ok(port)
}

pub(crate) fn validate_repo_slug(raw: &str) -> Result<String, String> {
    wp_core::github::validate_github_repo_slug(raw).map_err(|e| e.to_string())
}

pub(crate) fn validate_runner_role(raw: &str) -> Result<&'static str, String> {
    match raw.trim() {
        "builder_heavy" => Ok("builder_heavy"),
        "builder_fast" => Ok("builder_fast"),
        other => Err(format!(
            "Unsupported runner role '{other}' (expected builder_heavy or builder_fast)"
        )),
    }
}

pub(crate) fn validate_verify_profile(raw: &str) -> Result<&'static str, String> {
    match raw.trim() {
        "rust_check" => Ok("rust_check"),
        "web_build" => Ok("web_build"),
        "full_verify" => Ok("full_verify"),
        other => Err(format!(
            "Unsupported verification profile '{other}' (expected rust_check, web_build, or full_verify)"
        )),
    }
}

fn posix_single_quote(val: &str) -> Result<String, String> {
    if val.contains('\0') {
        return Err("Control character NUL is not allowed in SSH parameter".to_string());
    }
    Ok(format!("'{}'", val.replace('\'', "'\\''")))
}

fn clean_single_line_token(val: &str, label: &str) -> Result<Zeroizing<String>, String> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(format!("{label} cannot be empty"));
    }
    if trimmed.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Err(format!("{label} contains invalid line break characters"));
    }
    Ok(Zeroizing::new(trimmed.to_string()))
}

pub(crate) fn redact_log_line(raw: &str, ephemeral_secrets: &[&str]) -> String {
    let mut out = raw.to_string();
    for secret in ephemeral_secrets {
        let s = secret.trim();
        if s.len() >= 4 {
            out = out.replace(s, "[REDACTED]");
        }
    }

    static GH_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"\b(?:gh[pousr]_[A-Za-z0-9]{12,}|github_pat_[A-Za-z0-9_]{16,})\b").unwrap()
    });
    static SK_RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"\bsk-[A-Za-z0-9_-]{16,}\b").unwrap());
    static BEARER_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?i)\b(Bearer|token)\s+[A-Za-z0-9._-]{10,}\b").unwrap()
    });
    static PEM_HDR_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        let pat = concat!(
            r"-----BEGIN (?:RSA |OPENSSH |EC |DSA |PGP |ENCRYPTED )?PRI",
            r"VATE KEY-----[\s\S]*?(?:-----END (?:RSA |OPENSSH |EC |DSA |PGP |ENCRYPTED )?PRI",
            r"VATE KEY-----|$)"
        );
        Regex::new(pat).unwrap()
    });

    out = GH_RE.replace_all(&out, "[REDACTED_GH_TOKEN]").into_owned();
    out = SK_RE.replace_all(&out, "[REDACTED_API_KEY]").into_owned();
    out = BEARER_RE.replace_all(&out, "$1 [REDACTED]").into_owned();
    out = PEM_HDR_RE
        .replace_all(&out, "[REDACTED_PRIVATE_KEY]")
        .into_owned();
    out
}

pub(crate) fn parse_ssh_config_str(content: &str) -> Vec<SshConfigImportCandidateDto> {
    let mut candidates = Vec::new();
    let mut cur_aliases: Vec<String> = Vec::new();
    let mut cur_host: Option<String> = None;
    let mut cur_port: Option<u16> = None;
    let mut cur_user: Option<String> = None;
    let mut cur_key: Option<String> = None;

    let flush = |aliases: &[String],
                 host_opt: &Option<String>,
                 port_opt: Option<u16>,
                 user_opt: &Option<String>,
                 key_opt: &Option<String>,
                 out: &mut Vec<SshConfigImportCandidateDto>| {
        if aliases.is_empty() {
            return;
        }
        let Some(first_alias) = aliases.first() else {
            return;
        };
        if first_alias.contains('*') || first_alias.contains('?') {
            return;
        }
        let target_host = host_opt
            .clone()
            .unwrap_or_else(|| first_alias.clone());
        if target_host.contains('%') || validate_host(&target_host).is_err() {
            return;
        }
        let user = user_opt
            .clone()
            .filter(|u| validate_username(u).is_ok())
            .unwrap_or_else(|| "root".to_string());
        out.push(SshConfigImportCandidateDto {
            alias: first_alias.clone(),
            host: target_host,
            port: port_opt.unwrap_or(22),
            username: user,
            key_path: key_opt.clone(),
        });
    };

    for raw_line in content.lines() {
        let stripped = raw_line.split('#').next().unwrap_or("").trim();
        if stripped.is_empty() {
            continue;
        }
        let mut parts = stripped.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let key = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let val = parts.next().unwrap_or("").trim().trim_start_matches('=').trim();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "host" => {
                flush(&cur_aliases, &cur_host, cur_port, &cur_user, &cur_key, &mut candidates);
                cur_aliases = val
                    .split_whitespace()
                    .map(|s| s.to_string())
                    .collect();
                cur_host = None;
                cur_port = None;
                cur_user = None;
                cur_key = None;
            }
            "hostname" => {
                cur_host = Some(val.trim_matches('"').to_string());
            }
            "port" => {
                if let Ok(p) = val.parse::<u16>() {
                    if p > 0 {
                        cur_port = Some(p);
                    }
                }
            }
            "user" => {
                cur_user = Some(val.trim_matches('"').to_string());
            }
            "identityfile" => {
                if cur_key.is_none() {
                    cur_key = Some(expand_tilde(val.trim_matches('"')));
                }
            }
            _ => {}
        }
    }
    flush(&cur_aliases, &cur_host, cur_port, &cur_user, &cur_key, &mut candidates);
    candidates
}

fn expand_tilde(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            return PathBuf::from(home).join(rest).to_string_lossy().into_owned();
        }
    }
    raw.to_string()
}

pub(crate) fn classify_host_capability(
    cpu_cores: u32,
    mem_total_mb: u64,
    _disk_avail_gb: f64,
) -> (String, Option<String>) {
    if mem_total_mb >= 6000 && cpu_cores >= 4 {
        ("builder_heavy".to_string(), None)
    } else if mem_total_mb >= 3000 && cpu_cores >= 2 {
        (
            "builder_fast".to_string(),
            Some("内存低于 6 GB，推荐跑 web-build 与安全检查，不建议启用并发 Rust LTO 链接".to_string()),
        )
    } else {
        (
            "relay_edge".to_string(),
            Some("内存不足 3 GB，严禁分配 Rust Release 编译以免 OOM，推荐部署 wp-relay 移动中继".to_string()),
        )
    }
}

pub(crate) fn upsert_server_at(
    path: &Path,
    input: RemoteServerUpsertInput,
) -> Result<RemoteServerSummaryDto, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return Err("Server name must be 1..80 characters".to_string());
    }
    let host = validate_host(&input.host)?;
    let port = validate_port(input.port.unwrap_or(22))?;
    let username = validate_username(&input.username)?;
    let role = input.role.unwrap_or_default();
    let auth_mode = input.auth_mode.unwrap_or_default();

    let key_path = input
        .key_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(expand_tilde);

    let mut store = load_store_from(path);
    let now = Utc::now().to_rfc3339();
    let target_id = input
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("srv-{}", uuid_simple()));

    let existing_idx = store.servers.iter().position(|s| s.id == target_id);
    let mut rec = if let Some(idx) = existing_idx {
        store.servers[idx].clone()
    } else {
        StoredRemoteServer {
            id: target_id.clone(),
            created_at: now.clone(),
            ..Default::default()
        }
    };

    rec.name = name;
    rec.host = host;
    rec.port = port;
    rec.username = username;
    rec.role = role;
    rec.auth_mode = auth_mode.clone();
    rec.key_path = key_path;
    rec.notes = input
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    rec.updated_at = now;

    if input.reset_host_fingerprint.unwrap_or(false) {
        rec.host_key_fingerprint = None;
    }

    if input.clear_password.unwrap_or(false) {
        rec.enc_password = None;
    } else if let Some(ref pwd) = input.password {
        if !pwd.is_empty() {
            rec.enc_password = Some(encrypt_secret(pwd)?);
        }
    }

    if input.clear_private_key.unwrap_or(false) {
        rec.enc_private_key = None;
    } else if let Some(ref pem) = input.private_key_pem {
        if !pem.trim().is_empty() {
            rec.enc_private_key = Some(encrypt_secret(pem)?);
        }
    }

    if input.clear_passphrase.unwrap_or(false) {
        rec.enc_passphrase = None;
    } else if let Some(ref pp) = input.passphrase {
        if !pp.is_empty() {
            rec.enc_passphrase = Some(encrypt_secret(pp)?);
        }
    }

    // Enforce minimum credential consistency for chosen auth mode
    match rec.auth_mode {
        RemoteAuthMode::Password => {
            if rec.enc_password.is_none() {
                return Err("Password auth mode requires a non-empty password".to_string());
            }
        }
        RemoteAuthMode::KeyFile => {
            if rec.key_path.as_deref().is_none_or(str::is_empty) {
                return Err("Key file auth mode requires a private key file path".to_string());
            }
        }
        RemoteAuthMode::KeyInline => {
            if rec.enc_private_key.is_none() {
                return Err("Inline private key auth mode requires PEM private key text".to_string());
            }
        }
    }

    let make_default = input.is_default_builder.unwrap_or(false);
    if make_default {
        for s in &mut store.servers {
            s.is_default_builder = false;
        }
        rec.is_default_builder = true;
    } else if existing_idx.is_none() && store.servers.is_empty() && rec.role == RemoteServerRole::BuilderHeavy {
        rec.is_default_builder = true;
    } else if let Some(flag) = input.is_default_builder {
        rec.is_default_builder = flag;
    }

    let summary = RemoteServerSummaryDto::from(&rec);
    if let Some(idx) = existing_idx {
        store.servers[idx] = rec;
    } else {
        store.servers.push(rec);
    }
    save_store_to(path, &store)?;
    Ok(summary)
}

pub(crate) fn list_servers_from(path: &Path) -> Vec<RemoteServerSummaryDto> {
    load_store_from(path)
        .servers
        .iter()
        .map(RemoteServerSummaryDto::from)
        .collect()
}

pub(crate) fn delete_server_at(path: &Path, server_id: &str) -> Result<bool, String> {
    let mut store = load_store_from(path);
    let before = store.servers.len();
    store.servers.retain(|s| s.id != server_id.trim());
    let removed = store.servers.len() != before;
    if removed {
        save_store_to(path, &store)?;
    }
    Ok(removed)
}

fn uuid_simple() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}", nanos)
}

#[derive(Default)]
struct HostKeyCheckState {
    expected_fingerprint: Option<String>,
    trust_new: bool,
    observed_fingerprint: Option<String>,
    observed_key_type: Option<String>,
    mismatch: bool,
    untrusted_new: bool,
}

struct TofuSshHandler {
    host_state: Arc<AsyncMutex<HostKeyCheckState>>,
}

impl client::Handler for TofuSshHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let pk = server_public_key.public_key();
        let fp = pk.fingerprint(HashAlg::Sha256).to_string();
        let alg = pk.algorithm().as_str().to_string();

        let mut st = self.host_state.lock().await;
        st.observed_fingerprint = Some(fp.clone());
        st.observed_key_type = Some(alg);

        match &st.expected_fingerprint {
            Some(expected) if expected == &fp => Ok(true),
            Some(_) => {
                st.mismatch = true;
                Ok(false)
            }
            None => {
                if st.trust_new {
                    Ok(true)
                } else {
                    st.untrusted_new = true;
                    Ok(false)
                }
            }
        }
    }
}

enum ResolvedSshSession {
    Ready {
        handle: client::Handle<TofuSshHandler>,
        observed_fingerprint: Option<String>,
        observed_key_type: Option<String>,
    },
    NeedsTrust {
        observed_fingerprint: Option<String>,
        observed_key_type: Option<String>,
    },
    HostKeyMismatch {
        observed_fingerprint: Option<String>,
        expected_fingerprint: Option<String>,
    },
}

struct DecryptedCredentials {
    password: Option<Zeroizing<String>>,
    private_key_pem: Option<Zeroizing<String>>,
    passphrase: Option<Zeroizing<String>>,
}

fn decrypt_server_credentials(rec: &StoredRemoteServer) -> Result<DecryptedCredentials, String> {
    let password = match rec.enc_password.as_deref() {
        Some(enc) if !enc.is_empty() => Some(decrypt_secret(enc)?),
        _ => None,
    };
    let private_key_pem = match rec.enc_private_key.as_deref() {
        Some(enc) if !enc.is_empty() => Some(decrypt_secret(enc)?),
        _ => None,
    };
    let passphrase = match rec.enc_passphrase.as_deref() {
        Some(enc) if !enc.is_empty() => Some(decrypt_secret(enc)?),
        _ => None,
    };
    Ok(DecryptedCredentials {
        password,
        private_key_pem,
        passphrase,
    })
}

async fn connect_and_authenticate(
    rec: &StoredRemoteServer,
    trust_host_key: bool,
    ephemeral_secrets: &[&str],
) -> Result<ResolvedSshSession, String> {
    let creds = decrypt_server_credentials(rec)?;
    let host_state = Arc::new(AsyncMutex::new(HostKeyCheckState {
        expected_fingerprint: rec.host_key_fingerprint.clone(),
        trust_new: trust_host_key,
        ..Default::default()
    }));

    let cfg = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(600)),
        ..Default::default()
    });
    let handler = TofuSshHandler {
        host_state: Arc::clone(&host_state),
    };

    let addr = format!("{}:{}", rec.host, rec.port);
    let connect_fut = client::connect(cfg, addr.as_str(), handler);
    let mut handle = match tokio::time::timeout(CONNECT_TIMEOUT, connect_fut).await {
        Ok(Ok(h)) => h,
        Ok(Err(err)) => {
            let st = host_state.lock().await;
            if st.mismatch {
                return Ok(ResolvedSshSession::HostKeyMismatch {
                    observed_fingerprint: st.observed_fingerprint.clone(),
                    expected_fingerprint: rec.host_key_fingerprint.clone(),
                });
            }
            if st.untrusted_new {
                return Ok(ResolvedSshSession::NeedsTrust {
                    observed_fingerprint: st.observed_fingerprint.clone(),
                    observed_key_type: st.observed_key_type.clone(),
                });
            }
            return Err(redact_log_line(
                &format!("SSH connect failed: {err}"),
                ephemeral_secrets,
            ));
        }
        Err(_) => {
            return Err(format!("SSH connection to {}:{} timed out", rec.host, rec.port));
        }
    };

    let (observed_fingerprint, observed_key_type) = {
        let st = host_state.lock().await;
        (st.observed_fingerprint.clone(), st.observed_key_type.clone())
    };

    let auth_ok = match rec.auth_mode {
        RemoteAuthMode::Password => {
            let pwd = creds
                .password
                .as_ref()
                .ok_or_else(|| "Missing stored SSH password".to_string())?;
            let res = handle
                .authenticate_password(rec.username.as_str(), pwd.as_str())
                .await
                .map_err(|e| format!("SSH password authentication error: {e}"))?;
            res.success()
        }
        RemoteAuthMode::KeyFile => {
            let path = rec
                .key_path
                .as_deref()
                .ok_or_else(|| "Missing SSH private key file path".to_string())?;
            let pem = Zeroizing::new(
                fs::read_to_string(path)
                    .map_err(|e| format!("Cannot read private key '{path}': {e}"))?,
            );
            let pass_opt = creds.passphrase.as_deref().map(String::as_str);
            let key_pair = decode_secret_key(&pem, pass_opt)
                .map_err(|e| format!("Failed to decode SSH private key '{path}': {e}"))?;
            let rsa_hash = handle
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten();
            let res = handle
                .authenticate_publickey(
                    rec.username.as_str(),
                    PrivateKeyWithHashAlg::new(Arc::new(key_pair), rsa_hash),
                )
                .await
                .map_err(|e| format!("SSH key authentication error: {e}"))?;
            res.success()
        }
        RemoteAuthMode::KeyInline => {
            let pem = creds
                .private_key_pem
                .as_ref()
                .ok_or_else(|| "Missing stored inline SSH private key".to_string())?;
            let pass_opt = creds.passphrase.as_deref().map(String::as_str);
            let key_pair = decode_secret_key(pem, pass_opt)
                .map_err(|e| format!("Failed to decode stored PEM private key: {e}"))?;
            let rsa_hash = handle
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten();
            let res = handle
                .authenticate_publickey(
                    rec.username.as_str(),
                    PrivateKeyWithHashAlg::new(Arc::new(key_pair), rsa_hash),
                )
                .await
                .map_err(|e| format!("SSH key authentication error: {e}"))?;
            res.success()
        }
    };

    if !auth_ok {
        let _ = handle
            .disconnect(russh::Disconnect::ByApplication, "auth_failed", "en")
            .await;
        return Err(format!(
            "SSH authentication rejected for {}@{}:{}",
            rec.username, rec.host, rec.port
        ));
    }

    Ok(ResolvedSshSession::Ready {
        handle,
        observed_fingerprint,
        observed_key_type,
    })
}

async fn exec_ssh_command(
    handle: &client::Handle<TofuSshHandler>,
    remote_cmd: &str,
    stdin_payload: Option<&[u8]>,
    timeout: Duration,
    cancel: Option<&CancellationToken>,
    app: Option<&tauri::AppHandle>,
    job_id: &str,
    server_id: &str,
    ephemeral_secrets: &[&str],
) -> Result<(i32, String), String> {
    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|e| format!("SSH channel open failed: {e}"))?;
    channel
        .exec(true, remote_cmd.as_bytes().to_vec())
        .await
        .map_err(|e| format!("SSH exec failed: {e}"))?;

    if let Some(bytes) = stdin_payload {
        for chunk in bytes.chunks(MAX_STREAM_CHUNK) {
            if let Some(tok) = cancel {
                if tok.is_cancelled() {
                    let _ = channel.close().await;
                    return Err("Aborted by user".to_string());
                }
            }
            channel
                .data_bytes(chunk.to_vec())
                .await
                .map_err(|e| format!("SSH stdin write failed: {e}"))?;
        }
        channel
            .eof()
            .await
            .map_err(|e| format!("SSH stdin eof failed: {e}"))?;
    }

    let mut exit_code: Option<i32> = None;
    let mut output_buf = String::new();
    let mut line_partial = String::new();

    let emit_line = |stream_kind: &str, raw_line: &str| {
        let safe = redact_log_line(raw_line, ephemeral_secrets);
        if let Some(a) = app {
            let _ = a.emit(
                LOG_EVENT_NAME,
                RemoteLogEventPayload {
                    job_id: job_id.to_string(),
                    server_id: server_id.to_string(),
                    stream: stream_kind.to_string(),
                    line: safe,
                },
            );
        }
    };

    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let msg_opt = tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                let _ = channel.close().await;
                return Err("Remote command timed out".to_string());
            }
            _ = async {
                if let Some(tok) = cancel {
                    tok.cancelled().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                let _ = channel.close().await;
                return Err("Aborted by user".to_string());
            }
            m = channel.wait() => m,
        };

        let Some(msg) = msg_opt else {
            break;
        };

        match msg {
            ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                let chunk_str = String::from_utf8_lossy(&data);
                let safe_chunk = redact_log_line(&chunk_str, ephemeral_secrets);
                if output_buf.len() < MAX_EXCERPT_BYTES {
                    let remaining = MAX_EXCERPT_BYTES - output_buf.len();
                    output_buf.push_str(&safe_chunk.chars().take(remaining).collect::<String>());
                }
                line_partial.push_str(&safe_chunk);
                while let Some(nl) = line_partial.find('\n') {
                    let line = line_partial[..nl].trim_end_matches('\r').to_string();
                    line_partial.drain(..=nl);
                    emit_line("stdout", &line);
                }
            }
            ChannelMsg::ExitStatus { exit_status } => {
                exit_code = Some(exit_status as i32);
            }
            ChannelMsg::Close | ChannelMsg::Eof => {}
            _ => {}
        }
    }

    if !line_partial.trim().is_empty() {
        emit_line("stdout", line_partial.trim());
    }

    Ok((exit_code.unwrap_or(-1), output_buf))
}

const FIXED_PROBE_CMD: &str = r#"sh -lc '
OS_PRETTY="$(. /etc/os-release 2>/dev/null && printf "%s" "$PRETTY_NAME" || uname -s)"
ARCH="$(uname -m)"
CORES="$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)"
MEM_KB="$(awk "/MemTotal:/{print \$2}" /proc/meminfo 2>/dev/null || echo 0)"
AVAIL_KB="$(awk "/MemAvailable:/{print \$2}" /proc/meminfo 2>/dev/null || echo 0)"
DISK_KB="$(df -kP / 2>/dev/null | awk "NR==2{print \$4}" || echo 0)"
HAS_RUST="$( (command -v rustc >/dev/null 2>&1 || [ -x "$HOME/.cargo/bin/rustc" ]) && echo 1 || echo 0 )"
HAS_NODE="$(command -v node >/dev/null 2>&1 && echo 1 || echo 0)"
HAS_PNPM="$(command -v pnpm >/dev/null 2>&1 && echo 1 || echo 0)"
HAS_SCCACHE="$( (command -v sccache >/dev/null 2>&1 || [ -x "$HOME/.cargo/bin/sccache" ]) && echo 1 || echo 0 )"
HAS_LLD="$( (command -v lld >/dev/null 2>&1 || command -v ld.lld >/dev/null 2>&1) && echo 1 || echo 0 )"
HAS_XWIN="$( (command -v cargo-xwin >/dev/null 2>&1 || [ -x "$HOME/.cargo/bin/cargo-xwin" ]) && echo 1 || echo 0 )"
RUNNER_ACTIVE="$(systemctl is-active --quiet wp-github-runner.service 2>/dev/null && echo 1 || echo 0)"
RELAY_ACTIVE="$(systemctl is-active --quiet wp-relay.service 2>/dev/null && echo 1 || echo 0)"
printf "OS=%s\nARCH=%s\nCORES=%s\nMEM_KB=%s\nAVAIL_KB=%s\nDISK_KB=%s\nRUST=%s\nNODE=%s\nPNPM=%s\nSCCACHE=%s\nLLD=%s\nXWIN=%s\nRUNNER=%s\nRELAY=%s\n" \
  "$OS_PRETTY" "$ARCH" "$CORES" "$MEM_KB" "$AVAIL_KB" "$DISK_KB" "$HAS_RUST" "$HAS_NODE" "$HAS_PNPM" "$HAS_SCCACHE" "$HAS_LLD" "$HAS_XWIN" "$RUNNER_ACTIVE" "$RELAY_ACTIVE"
'"#;

fn parse_probe_kv(raw: &str, latency_ms: u64) -> RemoteHostProbeDto {
    let mut map: HashMap<String, String> = HashMap::new();
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    let cpu_cores = map
        .get("CORES")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1)
        .max(1);
    let mem_total_mb = map
        .get("MEM_KB")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024;
    let mem_avail_mb = map
        .get("AVAIL_KB")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024;
    let disk_kb = map
        .get("DISK_KB")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0);
    let disk_avail_gb = (disk_kb / (1024.0 * 1024.0) * 10.0).round() / 10.0;
    let flag = |k: &str| map.get(k).is_some_and(|v| v == "1");
    let (recommended_role, capability_warning) =
        classify_host_capability(cpu_cores, mem_total_mb, disk_avail_gb);

    RemoteHostProbeDto {
        os_pretty: map
            .get("OS")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Linux".to_string()),
        arch: map
            .get("ARCH")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "x86_64".to_string()),
        cpu_cores,
        mem_total_mb,
        mem_avail_mb,
        disk_avail_gb,
        has_rust: flag("RUST"),
        has_node: flag("NODE"),
        has_pnpm: flag("PNPM"),
        has_sccache: flag("SCCACHE"),
        has_lld: flag("LLD"),
        has_xwin: flag("XWIN"),
        runner_service_active: flag("RUNNER"),
        relay_service_active: flag("RELAY"),
        recommended_role,
        capability_warning,
        latency_ms,
        probed_at: Utc::now().to_rfc3339(),
    }
}

fn load_server_record(state: &RemoteServersState, server_id: &str) -> Result<StoredRemoteServer, String> {
    let _g = state.io_lock.lock().map_err(|_| "Lock poisoned".to_string())?;
    let path = store_path()?;
    let store = load_store_from(&path);
    store
        .servers
        .into_iter()
        .find(|s| s.id == server_id.trim())
        .ok_or_else(|| format!("Remote server '{server_id}' not found"))
}

fn update_server_metadata(
    state: &RemoteServersState,
    server_id: &str,
    fingerprint: Option<String>,
    probe: Option<RemoteHostProbeDto>,
) {
    if let Ok(_g) = state.io_lock.lock() {
        if let Ok(path) = store_path() {
            let mut store = load_store_from(&path);
            if let Some(rec) = store.servers.iter_mut().find(|s| s.id == server_id) {
                if let Some(fp) = fingerprint {
                    if rec.host_key_fingerprint.is_none() {
                        rec.host_key_fingerprint = Some(fp);
                    }
                }
                if let Some(pr) = probe {
                    rec.last_probe = Some(pr);
                }
                rec.updated_at = Utc::now().to_rfc3339();
                let _ = save_store_to(&path, &store);
            }
        }
    }
}

async fn fetch_ephemeral_runner_token_from_hub(
    hub_base_url: &str,
    repo_slug: &str,
) -> Result<Zeroizing<String>, String> {
    let parsed = reqwest::Url::parse(hub_base_url.trim())
        .map_err(|e| format!("Invalid local hub URL: {e}"))?;
    let host = parsed.host_str().unwrap_or("");
    if !matches!(host, "127.0.0.1" | "localhost" | "::1") {
        return Err("Refusing to exchange GitHub runner token over non-loopback hub URL".to_string());
    }
    let url = format!(
        "{}/api/v1/github/repos/{}/runner-token",
        hub_base_url.trim_end_matches('/'),
        repo_slug
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("Failed building local HTTP client: {e}"))?;
    let resp = client
        .post(&url)
        .send()
        .await
        .map_err(|e| format!("Hub runner-token request failed: {e}"))?;
    let status = resp.status();
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid runner-token JSON: {e}"))?;
    if !status.is_success() {
        let msg = val
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .unwrap_or("Failed to generate GitHub runner registration token");
        return Err(msg.to_string());
    }
    let token = val
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Hub returned empty runner registration token".to_string())?;
    Ok(Zeroizing::new(token.to_string()))
}

// --- Tauri Commands ---

#[tauri::command]
pub(crate) fn remote_servers_list(
    state: tauri::State<'_, RemoteServersState>,
) -> Result<Vec<RemoteServerSummaryDto>, String> {
    let _g = state.io_lock.lock().map_err(|_| "Lock poisoned".to_string())?;
    let path = store_path()?;
    Ok(list_servers_from(&path))
}

#[tauri::command]
pub(crate) fn remote_servers_upsert(
    state: tauri::State<'_, RemoteServersState>,
    input: RemoteServerUpsertInput,
) -> Result<RemoteServerSummaryDto, String> {
    let _g = state.io_lock.lock().map_err(|_| "Lock poisoned".to_string())?;
    let path = store_path()?;
    upsert_server_at(&path, input)
}

#[tauri::command]
pub(crate) fn remote_servers_delete(
    state: tauri::State<'_, RemoteServersState>,
    server_id: String,
) -> Result<bool, String> {
    let _g = state.io_lock.lock().map_err(|_| "Lock poisoned".to_string())?;
    let path = store_path()?;
    delete_server_at(&path, &server_id)
}

#[tauri::command]
pub(crate) fn remote_servers_import_ssh_config() -> Result<Vec<SshConfigImportCandidateDto>, String> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| "Unable to determine user home directory".to_string())?;
    let cfg_path = home.join(".ssh").join("config");
    if !cfg_path.is_file() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&cfg_path)
        .map_err(|e| format!("Failed reading {}: {e}", cfg_path.display()))?;
    Ok(parse_ssh_config_str(&content))
}

#[tauri::command]
pub(crate) async fn remote_servers_probe(
    app: tauri::AppHandle,
    state: tauri::State<'_, RemoteServersState>,
    server_id: String,
    trust_host_key: Option<bool>,
) -> Result<RemoteOpResultDto, String> {
    let rec = load_server_record(state.inner(), &server_id)?;
    let job_id = next_job_id("probe");
    let started = Instant::now();
    let creds = decrypt_server_credentials(&rec)?;
    let secret_slices: Vec<&str> = [
        creds.password.as_deref().map(String::as_str),
        creds.passphrase.as_deref().map(String::as_str),
    ]
    .into_iter()
    .flatten()
    .collect();

    match connect_and_authenticate(&rec, trust_host_key.unwrap_or(false), &secret_slices).await? {
        ResolvedSshSession::NeedsTrust {
            observed_fingerprint,
            observed_key_type,
        } => Ok(RemoteOpResultDto {
            ok: false,
            job_id,
            exit_code: None,
            needs_host_key_trust: true,
            observed_fingerprint,
            observed_key_type,
            host_key_mismatch: false,
            probe: None,
            message: "首次连接需确认服务器 SSH 主机密钥指纹 (TOFU)".to_string(),
            output_excerpt: String::new(),
        }),
        ResolvedSshSession::HostKeyMismatch {
            observed_fingerprint,
            expected_fingerprint,
        } => Ok(RemoteOpResultDto {
            ok: false,
            job_id,
            exit_code: None,
            needs_host_key_trust: false,
            observed_fingerprint: observed_fingerprint.clone(),
            observed_key_type: None,
            host_key_mismatch: true,
            probe: None,
            message: format!(
                "安全警报：SSH 主机指纹已变更（预期 {:?}，实测 {:?}），已阻止连接",
                expected_fingerprint, observed_fingerprint
            ),
            output_excerpt: String::new(),
        }),
        ResolvedSshSession::Ready {
            handle,
            observed_fingerprint,
            observed_key_type,
        } => {
            let (code, output) = exec_ssh_command(
                &handle,
                FIXED_PROBE_CMD,
                None,
                PROBE_TIMEOUT,
                None,
                Some(&app),
                &job_id,
                &rec.id,
                &secret_slices,
            )
            .await?;
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "done", "en")
                .await;
            let latency_ms = started.elapsed().as_millis() as u64;
            let probe = if code == 0 {
                Some(parse_probe_kv(&output, latency_ms))
            } else {
                None
            };
            update_server_metadata(state.inner(), &rec.id, observed_fingerprint.clone(), probe.clone());
            Ok(RemoteOpResultDto {
                ok: code == 0,
                job_id,
                exit_code: Some(code),
                needs_host_key_trust: false,
                observed_fingerprint,
                observed_key_type,
                host_key_mismatch: false,
                probe,
                message: if code == 0 {
                    format!("连接成功 · {latency_ms} ms")
                } else {
                    format!("探活脚本退出码 {code}")
                },
                output_excerpt: output,
            })
        }
    }
}

#[tauri::command]
pub(crate) async fn remote_servers_bootstrap_runner(
    app: tauri::AppHandle,
    state: tauri::State<'_, RemoteServersState>,
    server_id: String,
    repo_slug: String,
    runner_role: Option<String>,
    runner_name: Option<String>,
    install_xwin: Option<bool>,
    manual_registration_token: Option<String>,
    hub_base_url: Option<String>,
    trust_host_key: Option<bool>,
) -> Result<RemoteOpResultDto, String> {
    let rec = load_server_record(state.inner(), &server_id)?;
    let clean_slug = validate_repo_slug(&repo_slug)?;
    let role = validate_runner_role(runner_role.as_deref().unwrap_or(rec.role.as_str()))?;
    let clean_name = runner_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .map(ToOwned::to_owned);

    let reg_token = match manual_registration_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => clean_single_line_token(t, "Runner registration token")?,
        None => {
            let hub = hub_base_url
                .as_deref()
                .ok_or_else(|| "需要提供 GitHub 注册令牌或本地 Hub 地址以自动换取令牌".to_string())?;
            fetch_ephemeral_runner_token_from_hub(hub, &clean_slug).await?
        }
    };

    let job_id = next_job_id("runner");
    let cancel = CancellationToken::new();
    state.register_job(&job_id, cancel.clone());

    let creds = decrypt_server_credentials(&rec)?;
    let mut secret_slices: Vec<&str> = [
        creds.password.as_deref().map(String::as_str),
        creds.passphrase.as_deref().map(String::as_str),
        Some(reg_token.as_str()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if secret_slices.is_empty() {
        secret_slices.push(reg_token.as_str());
    }

    let res = match connect_and_authenticate(&rec, trust_host_key.unwrap_or(false), &secret_slices).await {
        Ok(ResolvedSshSession::Ready {
            handle,
            observed_fingerprint,
            observed_key_type,
        }) => {
            update_server_metadata(state.inner(), &rec.id, observed_fingerprint.clone(), None);
            let mut preamble = String::new();
            preamble.push_str("umask 077\n");
            preamble.push_str(&format!("export WP_REPO_SLUG={}\n", posix_single_quote(&clean_slug)?));
            preamble.push_str(&format!("export WP_RUNNER_ROLE={}\n", posix_single_quote(role)?));
            preamble.push_str(&format!(
                "export WP_INSTALL_XWIN={}\n",
                if install_xwin.unwrap_or(false) { "1" } else { "0" }
            ));
            if let Some(ref rn) = clean_name {
                preamble.push_str(&format!("export RUNNER_NAME={}\n", posix_single_quote(rn)?));
            }
            preamble.push_str(&format!("export RUNNER_TOKEN={}\n", posix_single_quote(&reg_token)?));
            let script_body = SETUP_RUNNER_SCRIPT.replace("\r\n", "\n");
            let full_payload = Zeroizing::new(format!("{preamble}{script_body}\n"));

            let exec_res = exec_ssh_command(
                &handle,
                "bash -s",
                Some(full_payload.as_bytes()),
                JOB_TIMEOUT,
                Some(&cancel),
                Some(&app),
                &job_id,
                &rec.id,
                &secret_slices,
            )
            .await;
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "done", "en")
                .await;
            match exec_res {
                Ok((code, out)) => Ok(RemoteOpResultDto {
                    ok: code == 0,
                    job_id: job_id.clone(),
                    exit_code: Some(code),
                    needs_host_key_trust: false,
                    observed_fingerprint,
                    observed_key_type,
                    host_key_mismatch: false,
                    probe: None,
                    message: if code == 0 {
                        format!("GitHub Self-Hosted Runner 部署完成 ({role})")
                    } else {
                        format!("Runner 部署脚本退出码 {code}")
                    },
                    output_excerpt: out,
                }),
                Err(e) => Err(e),
            }
        }
        Ok(ResolvedSshSession::NeedsTrust {
            observed_fingerprint,
            observed_key_type,
        }) => Ok(RemoteOpResultDto {
            ok: false,
            job_id: job_id.clone(),
            exit_code: None,
            needs_host_key_trust: true,
            observed_fingerprint,
            observed_key_type,
            host_key_mismatch: false,
            probe: None,
            message: "请先确认服务器 SSH 指纹后再部署 Runner".to_string(),
            output_excerpt: String::new(),
        }),
        Ok(ResolvedSshSession::HostKeyMismatch {
            observed_fingerprint,
            expected_fingerprint,
        }) => Ok(RemoteOpResultDto {
            ok: false,
            job_id: job_id.clone(),
            exit_code: None,
            needs_host_key_trust: false,
            observed_fingerprint: observed_fingerprint.clone(),
            observed_key_type: None,
            host_key_mismatch: true,
            probe: None,
            message: format!(
                "主机指纹不匹配（预期 {:?}，实测 {:?}）",
                expected_fingerprint, observed_fingerprint
            ),
            output_excerpt: String::new(),
        }),
        Err(e) => Err(e),
    };

    state.remove_job(&job_id);
    let _ = app.emit(
        LOG_EVENT_NAME,
        RemoteLogEventPayload {
            job_id: job_id.clone(),
            server_id: rec.id,
            stream: "done".to_string(),
            line: String::new(),
        },
    );
    res
}

#[tauri::command]
pub(crate) async fn remote_servers_deploy_relay(
    app: tauri::AppHandle,
    state: tauri::State<'_, RemoteServersState>,
    server_id: String,
    relay_binary_path: String,
    listen_port: Option<u16>,
    relay_token: Option<String>,
    trust_host_key: Option<bool>,
) -> Result<RemoteOpResultDto, String> {
    let rec = load_server_record(state.inner(), &server_id)?;
    let bin_path = PathBuf::from(relay_binary_path.trim());
    if !bin_path.is_file() {
        return Err(format!(
            "wp-relay Linux musl 二进制文件不存在: {}",
            bin_path.display()
        ));
    }
    let bin_bytes = fs::read(&bin_path)
        .map_err(|e| format!("Failed reading {}: {e}", bin_path.display()))?;
    if bin_bytes.len() > 120 * 1024 * 1024 {
        return Err("Relay binary exceeds 120 MB safety cap".to_string());
    }
    let port = validate_port(listen_port.unwrap_or(18421))?;
    let tok_opt = match relay_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => Some(clean_single_line_token(t, "Relay token")?),
        None => None,
    };

    use sha2::{Digest, Sha256};
    let sha_hex = format!("{:x}", Sha256::digest(&bin_bytes));

    let job_id = next_job_id("relay");
    let cancel = CancellationToken::new();
    state.register_job(&job_id, cancel.clone());

    let creds = decrypt_server_credentials(&rec)?;
    let mut secret_slices: Vec<&str> = [
        creds.password.as_deref().map(String::as_str),
        creds.passphrase.as_deref().map(String::as_str),
        tok_opt.as_deref().map(String::as_str),
    ]
    .into_iter()
    .flatten()
    .collect();
    if secret_slices.is_empty() {
        secret_slices.push("");
    }

    let res = match connect_and_authenticate(&rec, trust_host_key.unwrap_or(false), &secret_slices).await {
        Ok(ResolvedSshSession::Ready {
            handle,
            observed_fingerprint,
            observed_key_type,
        }) => {
            update_server_metadata(state.inner(), &rec.id, observed_fingerprint.clone(), None);
            let _ = app.emit(
                LOG_EVENT_NAME,
                RemoteLogEventPayload {
                    job_id: job_id.clone(),
                    server_id: rec.id.clone(),
                    stream: "status".to_string(),
                    line: format!("Uploading wp-relay ({} KB, sha256={})...", bin_bytes.len() / 1024, &sha_hex[..12]),
                },
            );
            let remote_tmp = format!("/tmp/wp-relay-upload-{job_id}");
            let upload_cmd = format!("cat > {} && chmod +x {}", posix_single_quote(&remote_tmp)?, posix_single_quote(&remote_tmp)?);
            let (up_code, up_out) = exec_ssh_command(
                &handle,
                &upload_cmd,
                Some(&bin_bytes),
                Duration::from_secs(300),
                Some(&cancel),
                Some(&app),
                &job_id,
                &rec.id,
                &secret_slices,
            )
            .await?;
            if up_code != 0 {
                let _ = handle.disconnect(russh::Disconnect::ByApplication, "err", "en").await;
                state.remove_job(&job_id);
                return Err(format!("Upload failed (exit {up_code}): {up_out}"));
            }

            let mut preamble = format!(
                "trap 'rm -f {rt}' EXIT\nexport WP_RELAY_BIN_PATH={rt}\nexport WP_RELAY_SHA256={sh}\nexport WP_RELAY_PORT='{port}'\n",
                rt = posix_single_quote(&remote_tmp)?,
                sh = posix_single_quote(&sha_hex)?,
            );
            if let Some(ref rt) = tok_opt {
                preamble.push_str(&format!("export WP_RELAY_TOKEN={}\n", posix_single_quote(rt)?));
            }
            let payload = Zeroizing::new(format!("{preamble}{}\n", DEPLOY_RELAY_SCRIPT.replace("\r\n", "\n")));
            let (code, out) = exec_ssh_command(
                &handle,
                "bash -s",
                Some(payload.as_bytes()),
                Duration::from_secs(180),
                Some(&cancel),
                Some(&app),
                &job_id,
                &rec.id,
                &secret_slices,
            )
            .await?;
            let _ = handle.disconnect(russh::Disconnect::ByApplication, "done", "en").await;
            Ok(RemoteOpResultDto {
                ok: code == 0,
                job_id: job_id.clone(),
                exit_code: Some(code),
                needs_host_key_trust: false,
                observed_fingerprint,
                observed_key_type,
                host_key_mismatch: false,
                probe: None,
                message: if code == 0 {
                    format!("wp-relay 已部署并探活通过 (端口 {port})")
                } else {
                    format!("wp-relay 部署失败 (退出码 {code})，已触发自动回滚")
                },
                output_excerpt: out,
            })
        }
        Ok(ResolvedSshSession::NeedsTrust {
            observed_fingerprint,
            observed_key_type,
        }) => Ok(RemoteOpResultDto {
            ok: false,
            job_id: job_id.clone(),
            exit_code: None,
            needs_host_key_trust: true,
            observed_fingerprint,
            observed_key_type,
            host_key_mismatch: false,
            probe: None,
            message: "请先确认服务器 SSH 指纹后再部署 Relay".to_string(),
            output_excerpt: String::new(),
        }),
        Ok(ResolvedSshSession::HostKeyMismatch {
            observed_fingerprint,
            expected_fingerprint,
        }) => Ok(RemoteOpResultDto {
            ok: false,
            job_id: job_id.clone(),
            exit_code: None,
            needs_host_key_trust: false,
            observed_fingerprint: observed_fingerprint.clone(),
            observed_key_type: None,
            host_key_mismatch: true,
            probe: None,
            message: format!(
                "主机指纹不匹配（预期 {:?}，实测 {:?}）",
                expected_fingerprint, observed_fingerprint
            ),
            output_excerpt: String::new(),
        }),
        Err(e) => Err(e),
    };

    state.remove_job(&job_id);
    let _ = app.emit(
        LOG_EVENT_NAME,
        RemoteLogEventPayload {
            job_id: job_id.clone(),
            server_id: rec.id,
            stream: "done".to_string(),
            line: String::new(),
        },
    );
    res
}

#[tauri::command]
pub(crate) async fn remote_servers_run_verify_bundle(
    app: tauri::AppHandle,
    state: tauri::State<'_, RemoteServersState>,
    server_id: String,
    repo_path: String,
    profile: Option<String>,
    trust_host_key: Option<bool>,
) -> Result<RemoteOpResultDto, String> {
    let rec = load_server_record(state.inner(), &server_id)?;
    let prof = validate_verify_profile(profile.as_deref().unwrap_or("rust_check"))?;
    if rec.role == RemoteServerRole::RelayEdge || rec.role == RemoteServerRole::Lightweight {
        if prof != "web_build" {
            return Err("该轻量节点仅建议运行 web_build，请选择 4C8G 主力编译机运行 Rust 校验".to_string());
        }
    }

    let repo_dir = PathBuf::from(repo_path.trim());
    if !repo_dir.is_dir() || !repo_dir.join(".git").exists() {
        return Err("Target path is not a valid Git worktree/repository".to_string());
    }

    // Local decoupling guard before transferring any bundle
    let check_script = repo_dir.join("scripts").join("check_decoupling.py");
    if check_script.is_file() {
        let mut py = Command::new("python");
        crate::configure_background_command(&mut py);
        let out = py.current_dir(&repo_dir).arg(&check_script).output();
        if let Ok(o) = out {
            if !o.status.success() {
                return Err(format!(
                    "本地防泄漏门禁未通过，已中止上传云端编译：{}",
                    String::from_utf8_lossy(&o.stdout)
                ));
            }
        }
    }

    let job_id = next_job_id("verify");
    let bundle_tmp = std::env::temp_dir().join(format!("wp-verify-{job_id}.bundle"));
    let mut git_cmd = Command::new("git");
    crate::configure_background_command(&mut git_cmd);
    let b_out = git_cmd
        .arg("-C")
        .arg(&repo_dir)
        .args(["bundle", "create"])
        .arg(&bundle_tmp)
        .arg("HEAD")
        .output()
        .map_err(|e| format!("Failed creating git bundle: {e}"))?;
    if !b_out.status.success() {
        let _ = fs::remove_file(&bundle_tmp);
        return Err(format!(
            "git bundle create failed: {}",
            String::from_utf8_lossy(&b_out.stderr)
        ));
    }
    let bundle_bytes = fs::read(&bundle_tmp)
        .map_err(|e| format!("Failed reading git bundle: {e}"))?;
    let _ = fs::remove_file(&bundle_tmp);

    let cancel = CancellationToken::new();
    state.register_job(&job_id, cancel.clone());
    let creds = decrypt_server_credentials(&rec)?;
    let secret_slices: Vec<&str> = [
        creds.password.as_deref().map(String::as_str),
        creds.passphrase.as_deref().map(String::as_str),
    ]
    .into_iter()
    .flatten()
    .collect();

    let res = match connect_and_authenticate(&rec, trust_host_key.unwrap_or(false), &secret_slices).await {
        Ok(ResolvedSshSession::Ready {
            handle,
            observed_fingerprint,
            observed_key_type,
        }) => {
            update_server_metadata(state.inner(), &rec.id, observed_fingerprint.clone(), None);
            let _ = app.emit(
                LOG_EVENT_NAME,
                RemoteLogEventPayload {
                    job_id: job_id.clone(),
                    server_id: rec.id.clone(),
                    stream: "status".to_string(),
                    line: format!("Streaming git bundle ({} KB) for {prof}...", bundle_bytes.len() / 1024),
                },
            );
            let remote_bundle = format!("/tmp/wp-verify-{job_id}.bundle");
            let upload_cmd = format!("cat > {}", posix_single_quote(&remote_bundle)?);
            let (up_code, up_out) = exec_ssh_command(
                &handle,
                &upload_cmd,
                Some(&bundle_bytes),
                Duration::from_secs(300),
                Some(&cancel),
                Some(&app),
                &job_id,
                &rec.id,
                &secret_slices,
            )
            .await?;
            if up_code != 0 {
                let _ = handle.disconnect(russh::Disconnect::ByApplication, "err", "en").await;
                state.remove_job(&job_id);
                return Err(format!("Bundle upload failed: {up_out}"));
            }

            let step_cmd = match prof {
                "web_build" => "pnpm --dir web install --frozen-lockfile && pnpm --dir web exec tsc -b --noEmit && pnpm --dir web build && pnpm --dir web build:relay",
                "full_verify" => "pnpm --dir web install --frozen-lockfile && pnpm --dir web exec tsc -b --noEmit && pnpm --dir web build && pnpm --dir web build:relay && CARGO_BUILD_JOBS=3 nice -n 10 ionice -c 2 -n 7 cargo clippy -p wp-core -p wp-hub -p wp-mcp -p wp-relay --all-targets -- -D warnings && CARGO_BUILD_JOBS=3 nice -n 10 ionice -c 2 -n 7 cargo test -p wp-core -p wp-hub -p wp-mcp -p wp-relay",
                _ => "pnpm --dir web install --frozen-lockfile && pnpm --dir web build && pnpm --dir web build:relay && CARGO_BUILD_JOBS=3 nice -n 10 ionice -c 2 -n 7 cargo check -p wp-core -p wp-hub -p wp-mcp -p wp-relay -p wp-desktop && CARGO_BUILD_JOBS=3 cargo test -p wp-core --lib pipeline",
            };
            let remote_script = format!(
                r#"set -euo pipefail
trap 'rm -f {rb}' EXIT
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
WORKDIR="${{HOME}}/.cache/wp-remote-verify"
mkdir -p "$WORKDIR"
exec 9>"$WORKDIR/.verify.lock"
flock 9
if [ ! -d "$WORKDIR/repo/.git" ]; then
  git clone {rb} "$WORKDIR/repo"
else
  git -C "$WORKDIR/repo" fetch {rb} HEAD
fi
git -C "$WORKDIR/repo" checkout --detach FETCH_HEAD 2>/dev/null || git -C "$WORKDIR/repo" checkout --detach HEAD
git -C "$WORKDIR/repo" reset --hard HEAD
cd "$WORKDIR/repo"
{step_cmd}
"#,
                rb = posix_single_quote(&remote_bundle)?,
                step_cmd = step_cmd
            );

            let (code, out) = exec_ssh_command(
                &handle,
                "bash -s",
                Some(remote_script.as_bytes()),
                JOB_TIMEOUT,
                Some(&cancel),
                Some(&app),
                &job_id,
                &rec.id,
                &secret_slices,
            )
            .await?;
            let _ = handle.disconnect(russh::Disconnect::ByApplication, "done", "en").await;
            Ok(RemoteOpResultDto {
                ok: code == 0,
                job_id: job_id.clone(),
                exit_code: Some(code),
                needs_host_key_trust: false,
                observed_fingerprint,
                observed_key_type,
                host_key_mismatch: false,
                probe: None,
                message: if code == 0 {
                    format!("远端增量编译验证通过 ({prof})")
                } else {
                    format!("远端校验退出码 {code}")
                },
                output_excerpt: out,
            })
        }
        Ok(ResolvedSshSession::NeedsTrust {
            observed_fingerprint,
            observed_key_type,
        }) => Ok(RemoteOpResultDto {
            ok: false,
            job_id: job_id.clone(),
            exit_code: None,
            needs_host_key_trust: true,
            observed_fingerprint,
            observed_key_type,
            host_key_mismatch: false,
            probe: None,
            message: "请先确认服务器 SSH 指纹".to_string(),
            output_excerpt: String::new(),
        }),
        Ok(ResolvedSshSession::HostKeyMismatch {
            observed_fingerprint,
            expected_fingerprint,
        }) => Ok(RemoteOpResultDto {
            ok: false,
            job_id: job_id.clone(),
            exit_code: None,
            needs_host_key_trust: false,
            observed_fingerprint: observed_fingerprint.clone(),
            observed_key_type: None,
            host_key_mismatch: true,
            probe: None,
            message: format!(
                "主机指纹不匹配（预期 {:?}，实测 {:?}）",
                expected_fingerprint, observed_fingerprint
            ),
            output_excerpt: String::new(),
        }),
        Err(e) => Err(e),
    };

    state.remove_job(&job_id);
    let _ = app.emit(
        LOG_EVENT_NAME,
        RemoteLogEventPayload {
            job_id: job_id.clone(),
            server_id: rec.id,
            stream: "done".to_string(),
            line: String::new(),
        },
    );
    res
}

#[tauri::command]
pub(crate) async fn remote_servers_disk_gc(
    app: tauri::AppHandle,
    state: tauri::State<'_, RemoteServersState>,
    server_id: String,
    trust_host_key: Option<bool>,
) -> Result<RemoteOpResultDto, String> {
    let rec = load_server_record(state.inner(), &server_id)?;
    let job_id = next_job_id("gc");
    let creds = decrypt_server_credentials(&rec)?;
    let secret_slices: Vec<&str> = [
        creds.password.as_deref().map(String::as_str),
        creds.passphrase.as_deref().map(String::as_str),
    ]
    .into_iter()
    .flatten()
    .collect();

    const GC_SCRIPT: &str = r#"set -euo pipefail
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
rm -f /tmp/wp-verify-*.bundle /tmp/wp-relay-upload-* 2>/dev/null || true
if command -v cargo-sweep >/dev/null 2>&1; then
  for d in "$HOME/.cache/wp-remote-verify/repo/target" /opt/wp-actions-runner/_work/*/*/target; do
    [ -d "$d" ] && cargo-sweep --time 14 "$d" || true
  done
fi
if command -v sccache >/dev/null 2>&1; then
  sccache --show-stats || true
fi
df -h / | tail -n 1
"#;

    match connect_and_authenticate(&rec, trust_host_key.unwrap_or(false), &secret_slices).await? {
        ResolvedSshSession::Ready {
            handle,
            observed_fingerprint,
            observed_key_type,
        } => {
            update_server_metadata(state.inner(), &rec.id, observed_fingerprint.clone(), None);
            let (code, out) = exec_ssh_command(
                &handle,
                "bash -s",
                Some(GC_SCRIPT.as_bytes()),
                Duration::from_secs(120),
                None,
                Some(&app),
                &job_id,
                &rec.id,
                &secret_slices,
            )
            .await?;
            let _ = handle.disconnect(russh::Disconnect::ByApplication, "done", "en").await;
            Ok(RemoteOpResultDto {
                ok: code == 0,
                job_id,
                exit_code: Some(code),
                needs_host_key_trust: false,
                observed_fingerprint,
                observed_key_type,
                host_key_mismatch: false,
                probe: None,
                message: "远端缓存统计与磁盘清理完成".to_string(),
                output_excerpt: out,
            })
        }
        ResolvedSshSession::NeedsTrust {
            observed_fingerprint,
            observed_key_type,
        } => Ok(RemoteOpResultDto {
            ok: false,
            job_id,
            exit_code: None,
            needs_host_key_trust: true,
            observed_fingerprint,
            observed_key_type,
            host_key_mismatch: false,
            probe: None,
            message: "请先确认服务器 SSH 指纹".to_string(),
            output_excerpt: String::new(),
        }),
        ResolvedSshSession::HostKeyMismatch {
            observed_fingerprint,
            expected_fingerprint,
        } => Ok(RemoteOpResultDto {
            ok: false,
            job_id,
            exit_code: None,
            needs_host_key_trust: false,
            observed_fingerprint: observed_fingerprint.clone(),
            observed_key_type: None,
            host_key_mismatch: true,
            probe: None,
            message: format!(
                "主机指纹不匹配（预期 {:?}，实测 {:?}）",
                expected_fingerprint, observed_fingerprint
            ),
            output_excerpt: String::new(),
        }),
    }
}

#[tauri::command]
pub(crate) fn remote_servers_abort_job(
    state: tauri::State<'_, RemoteServersState>,
    job_id: String,
) -> Result<bool, String> {
    Ok(state.abort_job(&job_id))
}

#[tauri::command]
pub(crate) fn remote_servers_open_ssh_terminal(
    state: tauri::State<'_, RemoteServersState>,
    server_id: String,
) -> Result<(), String> {
    let rec = load_server_record(state.inner(), &server_id)?;
    let target = format!("{}@{}", rec.username, rec.host);
    let port_str = rec.port.to_string();

    let mut args: Vec<String> = vec!["-p".into(), port_str.clone()];
    if rec.auth_mode == RemoteAuthMode::KeyFile {
        if let Some(ref kp) = rec.key_path {
            if !kp.trim().is_empty() {
                args.push("-i".into());
                args.push(kp.clone());
            }
        }
    }
    args.push(target);

    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("cmd");
        crate::configure_background_command(&mut cmd);
        cmd.args(["/C", "start", "", "ssh"]);
        cmd.args(&args);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd.spawn()
            .map_err(|e| format!("Failed launching SSH terminal: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let joined = args
            .iter()
            .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!("tell application \"Terminal\" to do script \"ssh {joined}\"");
        Command::new("osascript")
            .args(["-e", &script])
            .spawn()
            .map_err(|e| format!("Failed launching Terminal.app: {e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut cmd = Command::new("x-terminal-emulator");
        cmd.arg("-e").arg("ssh");
        cmd.args(&args);
        cmd.spawn()
            .map_err(|e| format!("Failed launching terminal emulator: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip_and_zero_plaintext_in_summary_dto() {
        let dir = crate::unique_test_temp_path("remote-servers-dpapi");
        fs::create_dir_all(&dir).unwrap();
        let store_file = dir.join("remote_servers.json");

        let synthetic_pwd = "synthetic-ssh-pass-value";
        let synthetic_pem = concat!(
            "-----BEGIN ",
            "OPENSSH ",
            "PRIVATE KEY-----\nTEST_BODY\n-----END ",
            "OPENSSH ",
            "PRIVATE KEY-----\n"
        );
        let summary = upsert_server_at(
            &store_file,
            RemoteServerUpsertInput {
                id: None,
                name: "Shanghai 4C8G".into(),
                host: "203.0.113.10".into(),
                port: Some(22),
                username: "ubuntu".into(),
                role: Some(RemoteServerRole::BuilderHeavy),
                auth_mode: Some(RemoteAuthMode::Password),
                password: Some(synthetic_pwd.into()),
                key_path: None,
                private_key_pem: Some(synthetic_pem.into()),
                passphrase: Some("synthetic-pp".into()),
                is_default_builder: Some(true),
                clear_password: None,
                clear_private_key: None,
                clear_passphrase: None,
                reset_host_fingerprint: None,
                notes: None,
            },
        )
        .unwrap();

        assert!(summary.has_password);
        assert!(summary.has_private_key);
        assert!(summary.has_passphrase);
        assert!(summary.is_default_builder);

        let summary_json = serde_json::to_string(&summary).unwrap();
        assert!(!summary_json.contains(synthetic_pwd));
        assert!(!summary_json.contains("TEST_BODY"));
        assert!(!summary_json.contains("synthetic-pp"));

        let disk_text = fs::read_to_string(&store_file).unwrap();
        assert!(!disk_text.contains(synthetic_pwd));
        assert!(!disk_text.contains("TEST_BODY"));

        // Edit metadata with empty secret -> must preserve existing encrypted secrets
        let updated = upsert_server_at(
            &store_file,
            RemoteServerUpsertInput {
                id: Some(summary.id.clone()),
                name: "Shanghai 4C8G Renamed".into(),
                host: "203.0.113.10".into(),
                port: Some(2222),
                username: "ubuntu".into(),
                role: Some(RemoteServerRole::BuilderHeavy),
                auth_mode: Some(RemoteAuthMode::Password),
                password: None,
                key_path: None,
                private_key_pem: None,
                passphrase: None,
                is_default_builder: None,
                clear_password: None,
                clear_private_key: None,
                clear_passphrase: None,
                reset_host_fingerprint: None,
                notes: None,
            },
        )
        .unwrap();
        assert!(updated.has_password);
        let raw_store = load_store_from(&store_file);
        let creds = decrypt_server_credentials(&raw_store.servers[0]).unwrap();
        assert_eq!(creds.password.as_deref().map(String::as_str), Some(synthetic_pwd));
        assert_eq!(creds.private_key_pem.as_deref().map(String::as_str), Some(synthetic_pem));
        assert_eq!(creds.passphrase.as_deref().map(String::as_str), Some("synthetic-pp"));

        assert!(delete_server_at(&store_file, &summary.id).unwrap());
        assert!(list_servers_from(&store_file).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn redacts_tokens_passwords_and_pem_keys_from_ssh_logs() {
        let pem = concat!(
            "line1\n-----BEGIN ",
            "RSA ",
            "PRIVATE KEY-----\nSECRET_LINE\n-----END ",
            "RSA ",
            "PRIVATE KEY-----\nline2"
        );
        let synthetic_gh = concat!("ghp_", "1234567890abcdef1234");
        let sample = format!(
            "auth token Bearer abcd1234efgh5678 github={synthetic_gh} pwd=my-secret-pw\n{pem}"
        );
        let red = redact_log_line(&sample, &["my-secret-pw"]);
        assert!(!red.contains("abcd1234efgh5678"));
        assert!(!red.contains("1234567890"));
        assert!(!red.contains("my-secret-pw"));
        assert!(!red.contains("SECRET_LINE"));
        assert!(red.contains("[REDACTED]"));
        assert!(red.contains("[REDACTED_PRIVATE_KEY]"));
    }

    #[test]
    fn rejects_shell_injection_vectors_and_classifies_node_capabilities() {
        assert!(validate_host("192.168.1.1; rm -rf /").is_err());
        assert!(validate_host("-oProxyCommand=evil").is_err());
        assert!(validate_username("root && id").is_err());
        assert!(validate_port(0).is_err());
        assert!(validate_repo_slug("owner/repo;whoami").is_err());
        assert!(validate_runner_role("builder_heavy").is_ok());
        assert!(validate_runner_role("evil;whoami").is_err());
        assert!(validate_verify_profile("full_verify").is_ok());
        assert!(validate_verify_profile("bad_profile").is_err());

        let (role_heavy, warn_heavy) = classify_host_capability(4, 8192, 120.0);
        assert_eq!(role_heavy, "builder_heavy");
        assert!(warn_heavy.is_none());

        let (role_edge, warn_edge) = classify_host_capability(2, 2048, 30.0);
        assert_eq!(role_edge, "relay_edge");
        assert!(warn_edge.is_some());
    }

    #[test]
    fn parses_ssh_config_readonly_candidates() {
        let cfg = r#"
# Comment
Host *
  ServerAliveInterval 60

Host sh-builder
  HostName 203.0.113.20
  Port 2222
  User ubuntu
  IdentityFile ~/.ssh/id_ed25519

Host sv-relay
  HostName 198.51.100.30
  User debian
"#;
        let parsed = parse_ssh_config_str(cfg);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].alias, "sh-builder");
        assert_eq!(parsed[0].host, "203.0.113.20");
        assert_eq!(parsed[0].port, 2222);
        assert_eq!(parsed[0].username, "ubuntu");
        assert!(parsed[0].key_path.as_deref().unwrap().ends_with("id_ed25519"));
        assert_eq!(parsed[1].port, 22);
        assert_eq!(parsed[1].username, "debian");
    }
}
