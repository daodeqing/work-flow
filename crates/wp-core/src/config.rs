use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::dto::relay::{AppSettingsDto, UpdateSettingsRequest};
use crate::error::{WpError, WpResult};
use crate::workspace::atomic_write;

pub const DEFAULT_PORT: u16 = 18420;
pub const DEFAULT_STALE_DAYS: u32 = 7;
pub const DEFAULT_CONTEXT_BUDGET_TOKENS: usize = 1200;
pub const DEFAULT_DECISIONS_API_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/decisions"; // DECOUPLING_ALLOW: opt-in user-configured Gemini Decisions API
pub const DEFAULT_DECISIONS_MODEL: &str = "gemini-decision-1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientRootsConfig {
    #[serde(default = "default_true")]
    pub use_system_defaults: bool,
    #[serde(default)]
    pub agents_skills_dir: Option<String>,
    #[serde(default)]
    pub gemini_root: Option<String>,
    #[serde(default)]
    pub antigravity_root: Option<String>,
    #[serde(default)]
    pub codex_home: Option<String>,
    #[serde(default)]
    pub cindy_home: Option<String>,
    #[serde(default)]
    pub cindy_global_home: Option<String>,
    #[serde(default)]
    pub claude_home: Option<String>,
    #[serde(default)]
    pub claude_json_path: Option<String>,
    #[serde(default)]
    pub hermes_skills_dir: Option<String>,
    #[serde(default)]
    pub t3_export_dir: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for ClientRootsConfig {
    fn default() -> Self {
        Self {
            use_system_defaults: true,
            agents_skills_dir: None,
            gemini_root: None,
            antigravity_root: None,
            codex_home: None,
            cindy_home: None,
            cindy_global_home: None,
            claude_home: None,
            claude_json_path: None,
            hermes_skills_dir: None,
            t3_export_dir: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedClientRoots {
    pub use_system_defaults: bool,
    pub agents_skills_dir: Option<PathBuf>,
    pub gemini_root: Option<PathBuf>,
    pub antigravity_root: Option<PathBuf>,
    pub codex_home: Option<PathBuf>,
    pub cindy_home: Option<PathBuf>,
    pub cindy_global_home: Option<PathBuf>,
    pub claude_home: Option<PathBuf>,
    pub claude_json_path: Option<PathBuf>,
    pub hermes_skills_dir: Option<PathBuf>,
    pub t3_export_dir: Option<PathBuf>,
}

impl ClientRootsConfig {
    pub fn isolated_empty() -> Self {
        Self {
            use_system_defaults: false,
            ..Default::default()
        }
    }

    pub fn from_env_overrides() -> Option<Self> {
        let isolated = is_truthy_env("WP_ISOLATED_CLIENTS") || is_truthy_env("WP_TEST_ISOLATE_ENV");
        let agents_raw = non_empty_env("WP_AGENTS_HUB_DIR");
        let gemini_root = non_empty_env("WP_ANTIGRAVITY_DIR");
        let codex_home = non_empty_env("WP_CODEX_DIR");
        let cindy_home = non_empty_env("WP_CINDY_DIR");
        let cindy_global_home = non_empty_env("WP_CINDY_GLOBAL_DIR");
        let claude_home = non_empty_env("WP_CLAUDE_DIR");
        let claude_json_explicit = non_empty_env("WP_CLAUDE_JSON_PATH");
        let hermes_raw = non_empty_env("WP_HERMES_DIR");
        let t3_export_dir = non_empty_env("WP_T3_DIR");

        let any_override = agents_raw.is_some()
            || gemini_root.is_some()
            || codex_home.is_some()
            || cindy_home.is_some()
            || cindy_global_home.is_some()
            || claude_home.is_some()
            || claude_json_explicit.is_some()
            || hermes_raw.is_some()
            || t3_export_dir.is_some();

        if !isolated && !any_override {
            return None;
        }

        let agents_skills_dir = agents_raw.as_deref().map(resolve_skills_dir_override);
        let hermes_skills_dir = hermes_raw.as_deref().map(resolve_skills_dir_override);
        let claude_json_path = claude_json_explicit.or_else(|| {
            claude_home.as_deref().map(|dir| {
                let p = Path::new(dir);
                let inside = p.join(".claude.json");
                if inside.exists() {
                    inside.to_string_lossy().into_owned()
                } else if let Some(parent) = p.parent().filter(|par| !par.as_os_str().is_empty()) {
                    parent.join(".claude.json").to_string_lossy().into_owned()
                } else {
                    inside.to_string_lossy().into_owned()
                }
            })
        });

        Some(Self {
            use_system_defaults: false,
            agents_skills_dir,
            gemini_root,
            antigravity_root: None,
            codex_home,
            cindy_home,
            cindy_global_home,
            claude_home,
            claude_json_path,
            hermes_skills_dir,
            t3_export_dir,
        })
    }

    pub fn resolve_with(&self, app_config: &AppConfig) -> ResolvedClientRoots {
        let home = if self.use_system_defaults {
            system_home_dir()
        } else {
            None
        };
        let appdata = if self.use_system_defaults {
            system_appdata_dir(home.as_deref())
        } else {
            None
        };

        let opt_path =
            |override_val: &Option<String>, fallback: Option<PathBuf>| -> Option<PathBuf> {
                override_val
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .or(fallback)
            };

        let gemini_root = opt_path(&self.gemini_root, home.as_ref().map(|h| h.join(".gemini")));
        let antigravity_root = opt_path(
            &self.antigravity_root,
            gemini_root.as_ref().map(|g| g.join("antigravity")),
        );

        let t3_export_dir = app_config
            .t3_export_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.t3_export_dir
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .map(PathBuf::from);

        ResolvedClientRoots {
            use_system_defaults: self.use_system_defaults,
            agents_skills_dir: opt_path(
                &self.agents_skills_dir,
                home.as_ref().map(|h| h.join(".agents").join("skills")),
            ),
            gemini_root,
            antigravity_root,
            codex_home: opt_path(&self.codex_home, home.as_ref().map(|h| h.join(".codex"))),
            cindy_home: opt_path(
                &self.cindy_home,
                appdata.as_ref().map(|a| a.join("Cindy").join("codex-home")),
            ),
            cindy_global_home: opt_path(
                &self.cindy_global_home,
                appdata
                    .as_ref()
                    .map(|a| a.join("CindyGlobal").join("codex-home")),
            ),
            claude_home: opt_path(&self.claude_home, home.as_ref().map(|h| h.join(".claude"))),
            claude_json_path: opt_path(
                &self.claude_json_path,
                home.as_ref().map(|h| h.join(".claude.json")),
            ),
            hermes_skills_dir: opt_path(
                &self.hermes_skills_dir,
                home.as_ref().map(|h| h.join(".hermes").join("skills")),
            ),
            t3_export_dir,
        }
    }
}

pub(crate) fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub(crate) fn is_truthy_env(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

fn resolve_skills_dir_override(raw: &str) -> String {
    let p = Path::new(raw);
    if p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("skills"))
    {
        return raw.to_string();
    }
    let nested = p.join("skills");
    if nested.is_dir() {
        return nested.to_string_lossy().into_owned();
    }
    if p.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            for entry in rd.flatten() {
                let child = entry.path();
                if child.is_dir() && child.join("SKILL.md").is_file() {
                    return raw.to_string();
                }
            }
        }
    }
    nested.to_string_lossy().into_owned()
}

pub(crate) fn system_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(v) = std::env::var("USERPROFILE") {
            let t = v.trim();
            if !t.is_empty() {
                return Some(PathBuf::from(t));
            }
        }
    }
    if let Ok(v) = std::env::var("HOME") {
        let t = v.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    None
}

pub(crate) fn system_appdata_dir(home: Option<&Path>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(v) = std::env::var("APPDATA") {
            let t = v.trim();
            if !t.is_empty() {
                return Some(PathBuf::from(t));
            }
        }
        home.map(|h| h.join("AppData").join("Roaming"))
    }
    #[cfg(not(windows))]
    {
        if let Ok(v) = std::env::var("XDG_CONFIG_HOME") {
            let t = v.trim();
            if !t.is_empty() {
                return Some(PathBuf::from(t));
            }
        }
        home.map(|h| h.join(".config"))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelayRuntimeOverrides {
    pub relay_url: Option<String>,
    pub relay_token: Option<String>,
}

impl RelayRuntimeOverrides {
    pub fn from_env_overrides() -> Self {
        Self {
            relay_url: non_empty_env("WP_RELAY_URL"),
            relay_token: non_empty_env("WP_RELAY_TOKEN"),
        }
    }
}

pub fn sha256_hex(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn validate_relay_url(raw: &str) -> WpResult<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(WpError::Validation("relay_url cannot be empty".to_string()));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(WpError::Validation(
            "relay_url must not contain whitespace or control characters".to_string(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let (scheme, rest) = if let Some(after) = lower.strip_prefix("http://") {
        let orig_after = &trimmed["http://".len()..];
        let _ = after;
        ("http://", orig_after)
    } else if let Some(after) = lower.strip_prefix("https://") {
        let orig_after = &trimmed["https://".len()..];
        let _ = after;
        ("https://", orig_after)
    } else {
        return Err(WpError::Validation(
            "relay_url must start with http:// or https://".to_string(),
        ));
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(WpError::Validation(
            "relay_url must include a valid host without embedded credentials".to_string(),
        ));
    }
    if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((ipv6_host, port_part)) = after_bracket.split_once(']') else {
            return Err(WpError::Validation(
                "relay_url has unclosed IPv6 host bracket".to_string(),
            ));
        };
        if ipv6_host.is_empty() {
            return Err(WpError::Validation(
                "relay_url host cannot be empty".to_string(),
            ));
        }
        if !port_part.is_empty() {
            let Some(port_str) = port_part.strip_prefix(':') else {
                return Err(WpError::Validation(
                    "relay_url has invalid port syntax".to_string(),
                ));
            };
            let port: u16 = port_str
                .parse()
                .map_err(|_| WpError::Validation("relay_url port is invalid".to_string()))?;
            if port == 0 {
                return Err(WpError::Validation(
                    "relay_url port must be > 0".to_string(),
                ));
            }
        }
    } else if let Some((host, port_str)) = authority.rsplit_once(':') {
        if host.is_empty() {
            return Err(WpError::Validation(
                "relay_url host cannot be empty".to_string(),
            ));
        }
        let port: u16 = port_str
            .parse()
            .map_err(|_| WpError::Validation("relay_url port is invalid".to_string()))?;
        if port == 0 {
            return Err(WpError::Validation(
                "relay_url port must be > 0".to_string(),
            ));
        }
    }

    Ok(format!("{scheme}{rest}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_stale_days")]
    pub stale_days: u32,
    #[serde(default = "default_context_budget_tokens")]
    pub context_budget_tokens: usize,
    #[serde(default)]
    pub relay_url: Option<String>,
    #[serde(default)]
    pub relay_token_hash: Option<String>,
    #[serde(skip)]
    pub local_client_token: Option<String>,
    #[serde(default)]
    pub t3_export_dir: Option<String>,
    #[serde(default)]
    pub github_oauth_client_id: Option<String>,
    #[serde(default)]
    pub decisions_api_url: Option<String>,
    #[serde(default)]
    pub decisions_model: Option<String>,
    #[serde(default)]
    pub decisions_api_key: Option<String>,
    #[serde(default)]
    pub decisions_daily_limit: Option<u64>,
    #[serde(default)]
    pub client_roots: ClientRootsConfig,
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn default_stale_days() -> u32 {
    DEFAULT_STALE_DAYS
}

fn default_context_budget_tokens() -> usize {
    DEFAULT_CONTEXT_BUDGET_TOKENS
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            stale_days: DEFAULT_STALE_DAYS,
            context_budget_tokens: DEFAULT_CONTEXT_BUDGET_TOKENS,
            relay_url: None,
            relay_token_hash: None,
            local_client_token: None,
            t3_export_dir: None,
            github_oauth_client_id: None,
            decisions_api_url: None,
            decisions_model: None,
            decisions_api_key: None,
            decisions_daily_limit: None,
            client_roots: ClientRootsConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> WpResult<()> {
        if self.port == 0 {
            return Err(WpError::Validation("port must be > 0".to_string()));
        }
        if self.stale_days < 1 {
            return Err(WpError::Validation("stale_days must be >= 1".to_string()));
        }
        if self.context_budget_tokens < 100 {
            return Err(WpError::Validation(
                "context_budget_tokens must be >= 100".to_string(),
            ));
        }
        if let Some(ref url) = self.relay_url {
            if !url.trim().is_empty() {
                validate_relay_url(url)?;
            }
        }
        if let Some(ref url) = self.decisions_api_url {
            if !url.trim().is_empty() {
                validate_relay_url(url)?;
            }
        }
        Ok(())
    }

    pub fn config_path(data_root: &Path) -> PathBuf {
        data_root.join("config.toml")
    }

    pub fn load_or_create(data_root: &Path) -> WpResult<Self> {
        let path = Self::config_path(data_root);
        if path.exists() {
            let raw = std::fs::read_to_string(&path)?;
            let cfg: Self = toml::from_str(&raw)?;
            cfg.validate()?;
            Ok(cfg)
        } else {
            let cfg = Self::default();
            if let Err(err) = cfg.save(data_root) {
                if path.exists() {
                    let raw = std::fs::read_to_string(&path)?;
                    let existing: Self = toml::from_str(&raw)?;
                    existing.validate()?;
                    return Ok(existing);
                }
                return Err(err);
            }
            Ok(cfg)
        }
    }

    pub fn save(&self, data_root: &Path) -> WpResult<()> {
        self.validate()?;
        let path = Self::config_path(data_root);
        let serialized = toml::to_string_pretty(self)?;
        atomic_write(&path, &serialized)
    }

    pub fn effective_relay_url(&self, runtime: &RelayRuntimeOverrides) -> Option<String> {
        self.relay_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                runtime
                    .relay_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
    }

    pub fn effective_relay_token(&self, runtime: &RelayRuntimeOverrides) -> Option<String> {
        self.local_client_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                runtime
                    .relay_token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
    }

    pub fn to_settings_dto(&self) -> AppSettingsDto {
        self.to_settings_dto_with(&RelayRuntimeOverrides::default())
    }

    pub fn to_settings_dto_with(&self, runtime: &RelayRuntimeOverrides) -> AppSettingsDto {
        let relay_token_configured = runtime
            .relay_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty())
            || self
                .local_client_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty())
            || self
                .relay_token_hash
                .as_deref()
                .is_some_and(|h| !h.trim().is_empty());

        let (eff_dec_url, eff_dec_model, eff_dec_key) = self.effective_decisions_config();
        AppSettingsDto {
            port: self.port,
            stale_days: self.stale_days,
            relay_url: self.effective_relay_url(runtime),
            relay_token_configured,
            t3_export_dir: self.t3_export_dir.clone(),
            github_oauth_client_id: self.effective_github_oauth_client_id(),
            decisions_api_url: Some(eff_dec_url),
            decisions_model: Some(eff_dec_model),
            decisions_api_key_configured: eff_dec_key.is_some(),
            decisions_api_key_masked: eff_dec_key.as_deref().map(mask_secret_key),
            decisions_daily_limit: Some(self.decisions_daily_limit.unwrap_or(10_000)),
        }
    }

    pub fn effective_decisions_config(&self) -> (String, String, Option<String>) {
        let url = non_empty_env("WP_DECISIONS_API_URL")
            .or_else(|| {
                self.decisions_api_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| DEFAULT_DECISIONS_API_URL.to_string());
        let model = non_empty_env("WP_DECISIONS_MODEL")
            .or_else(|| {
                self.decisions_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| DEFAULT_DECISIONS_MODEL.to_string());
        let api_key = non_empty_env("WP_DECISIONS_API_KEY").or_else(|| {
            self.decisions_api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        });
        (url, model, api_key)
    }

    pub fn effective_github_oauth_client_id(&self) -> Option<String> {
        non_empty_env("WP_GITHUB_OAUTH_CLIENT_ID").or_else(|| {
            self.github_oauth_client_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
    }

    pub fn apply_update(&mut self, req: UpdateSettingsRequest) -> WpResult<()> {
        if let Some(stale_days) = req.stale_days {
            if stale_days < 1 {
                return Err(WpError::Validation("stale_days must be >= 1".to_string()));
            }
            self.stale_days = stale_days;
        }
        if let Some(relay_url) = req.relay_url {
            let trimmed = relay_url.trim();
            self.relay_url = if trimmed.is_empty() {
                None
            } else {
                Some(validate_relay_url(trimmed)?)
            };
        }
        if let Some(relay_token) = req.relay_token {
            let trimmed = relay_token.trim();
            if trimmed.is_empty() {
                self.local_client_token = None;
                self.relay_token_hash = None;
            } else {
                self.relay_token_hash = Some(sha256_hex(trimmed));
                self.local_client_token = Some(trimmed.to_string());
            }
        }
        if let Some(t3_export_dir) = req.t3_export_dir {
            let trimmed = t3_export_dir.trim().to_string();
            if trimmed.is_empty() {
                self.t3_export_dir = None;
            } else {
                validate_t3_export_dir(&trimmed)?;
                self.t3_export_dir = Some(trimmed);
            }
        }
        if let Some(client_id) = req.github_oauth_client_id {
            let trimmed = client_id.trim().to_string();
            if trimmed.is_empty() {
                self.github_oauth_client_id = None;
            } else {
                if trimmed.len() > 128
                    || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
                {
                    return Err(WpError::Validation(
                        "github_oauth_client_id must be a valid OAuth App client_id".to_string(),
                    ));
                }
                self.github_oauth_client_id = Some(trimmed);
            }
        }
        if let Some(api_url) = req.decisions_api_url {
            let trimmed = api_url.trim();
            self.decisions_api_url = if trimmed.is_empty() {
                None
            } else {
                Some(validate_relay_url(trimmed)?)
            };
        }
        if let Some(model) = req.decisions_model {
            let trimmed = model.trim().to_string();
            if trimmed.is_empty() {
                self.decisions_model = None;
            } else {
                if trimmed.len() > 128
                    || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
                {
                    return Err(WpError::Validation(
                        "decisions_model must be a valid model identifier".to_string(),
                    ));
                }
                self.decisions_model = Some(trimmed);
            }
        }
        if let Some(api_key) = req.decisions_api_key {
            let trimmed = api_key.trim().to_string();
            if trimmed.is_empty() {
                self.decisions_api_key = None;
            } else {
                if trimmed.chars().any(|c| c.is_control()) || trimmed.len() > 512 {
                    return Err(WpError::Validation(
                        "decisions_api_key format is invalid".to_string(),
                    ));
                }
                self.decisions_api_key = Some(trimmed);
            }
        }
        if let Some(daily_limit) = req.decisions_daily_limit {
            self.decisions_daily_limit = Some(daily_limit);
        }
        Ok(())
    }
}

pub fn mask_secret_key(raw: &str) -> String {
    let trimmed = raw.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars[chars.len().saturating_sub(4)..].iter().collect();
    format!("{prefix}...{suffix}")
}

fn validate_t3_export_dir(raw: &str) -> WpResult<()> {
    if raw.contains('\0') {
        return Err(WpError::Validation(
            "t3_export_dir cannot contain null bytes".to_string(),
        ));
    }
    let path = Path::new(raw);
    if path_or_ancestor_is_non_dir(path) {
        return Err(WpError::Validation(format!(
            "t3_export_dir '{}' points to an existing non-directory path",
            path.display()
        )));
    }
    Ok(())
}

pub(crate) fn path_or_ancestor_is_non_dir(path: &Path) -> bool {
    for anc in path.ancestors() {
        if anc.as_os_str().is_empty() {
            break;
        }
        if std::fs::symlink_metadata(anc).is_ok() {
            return match std::fs::metadata(anc) {
                Ok(meta) => !meta.is_dir(),
                Err(_) => true,
            };
        }
    }
    false
}

pub fn default_data_root() -> WpResult<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let trimmed = local_app_data.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed).join("work-platform"));
            }
        }
        if let Ok(user_profile) = std::env::var("USERPROFILE") {
            let trimmed = user_profile.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed)
                    .join("AppData")
                    .join("Local")
                    .join("work-platform"));
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed).join("work-platform"));
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed)
                    .join(".local")
                    .join("share")
                    .join("work-platform"));
            }
        }
    }
    Err(WpError::Config(
        "could not determine default data directory".to_string(),
    ))
}

pub const DEFAULT_CPA_USAGE_URL: &str = "http://127.0.0.1:8317"; // DECOUPLING_ALLOW: read-only local CPA usage probe (R3)

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageSourcesConfig {
    pub isolated: bool,
    pub cpa_data_dirs: Vec<PathBuf>,
    pub cockpit_tools_dirs: Vec<PathBuf>,
    pub cpa_usage_url: Option<String>,
}

pub fn resolve_usage_sources() -> UsageSourcesConfig {
    resolve_usage_sources_with_system_defaults(true)
}

pub fn resolve_usage_sources_with_system_defaults(
    allow_system_defaults: bool,
) -> UsageSourcesConfig {
    let env_isolated = is_truthy_env("WP_ISOLATED_CLIENTS") || is_truthy_env("WP_TEST_ISOLATE_ENV");
    let isolated = env_isolated || !allow_system_defaults;

    let cpa_override = non_empty_env("WP_CPA_DATA_DIR");
    let cockpit_override = non_empty_env("WP_COCKPIT_TOOLS_DIR");
    let usage_url_override = non_empty_env("WP_CPA_USAGE_URL");

    let cpa_data_dirs = if let Some(raw) = cpa_override {
        dedup_existing_dirs(vec![PathBuf::from(raw)])
    } else if isolated {
        Vec::new()
    } else {
        discover_host_cpa_data_dirs()
    };

    let cockpit_tools_dirs = if let Some(raw) = cockpit_override {
        let root = PathBuf::from(raw);
        dedup_existing_dirs(vec![
            root.clone(),
            root.join(".antigravity_cockpit"),
            root.join(".cockpit_tools"),
        ])
    } else if isolated {
        Vec::new()
    } else {
        let mut candidates = Vec::new();
        if let Some(home) = system_home_dir() {
            candidates.push(home.join(".cockpit_tools"));
            candidates.push(home.join(".antigravity_cockpit"));
            candidates.push(home.join(".antigravity_cockpit_dev"));
        }
        dedup_existing_dirs(candidates)
    };

    let cpa_usage_url = if let Some(raw) = usage_url_override {
        let trimmed = raw.trim().trim_end_matches('/').to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    } else if isolated {
        None
    } else {
        Some(DEFAULT_CPA_USAGE_URL.to_string())
    };

    UsageSourcesConfig {
        isolated,
        cpa_data_dirs,
        cockpit_tools_dirs,
        cpa_usage_url,
    }
}

fn dedup_existing_dirs(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for p in paths {
        if !p.is_dir() {
            continue;
        }
        let canon = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        let key = crate::workspace::strip_verbatim_prefix(&canon).to_ascii_lowercase();
        if seen.insert(key) {
            out.push(canon);
        }
    }
    out
}

#[cfg(windows)]
fn push_cpa_exe_dir_candidates(exe_path: &Path, out: &mut Vec<PathBuf>) {
    let Some(parent) = exe_path.parent() else {
        return;
    };
    out.push(parent.to_path_buf());
    if parent
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("cpa-core"))
    {
        if let Some(grandparent) = parent.parent() {
            out.push(grandparent.to_path_buf());
        }
    }
}

fn discover_host_cpa_data_dirs() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let home = system_home_dir();
    if let Some(appdata) = system_appdata_dir(home.as_deref()) {
        candidates.push(appdata.join("cli-proxy-api"));
        candidates.push(appdata.join("com.cpa.gui"));
    }
    if let Some(ref h) = home {
        candidates.push(h.join(".cli-proxy-api"));
    }
    #[cfg(windows)]
    {
        if let Some(local_app_data) = non_empty_env("LOCALAPPDATA") {
            let local = PathBuf::from(local_app_data);
            candidates.push(local.join("com.cpa.gui"));
            candidates.push(local.join("Programs").join("EasyCLIProxyAPI"));
        }
        discover_windows_cpa_process_dirs(&mut candidates);
        discover_windows_cpa_muicache_dirs(&mut candidates);
    }

    dedup_existing_dirs(candidates)
}

#[cfg(windows)]
fn discover_windows_cpa_process_dirs(out: &mut Vec<PathBuf>) {
    use std::os::windows::ffi::OsStringExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn K32EnumProcesses(lpid_process: *mut u32, cb: u32, lpcb_needed: *mut u32) -> i32;
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut std::ffi::c_void;
        fn QueryFullProcessImageNameW(
            h_process: *mut std::ffi::c_void,
            dw_flags: u32,
            lp_exe_name: *mut u16,
            lpdw_size: *mut u32,
        ) -> i32;
        fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
    }

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    let mut pids = vec![0u32; 2048];
    let mut bytes_returned = 0u32;
    let ok = unsafe {
        K32EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * std::mem::size_of::<u32>()) as u32,
            &mut bytes_returned,
        )
    };
    if ok == 0 {
        return;
    }
    let count = (bytes_returned as usize / std::mem::size_of::<u32>()).min(pids.len());
    let mut buf = vec![0u16; 1024];

    for &pid in &pids[..count] {
        if pid == 0 {
            continue;
        }
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            continue;
        }
        let mut len = buf.len() as u32;
        let q_ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
        unsafe {
            CloseHandle(handle);
        }
        if q_ok == 0 || len == 0 {
            continue;
        }
        let os_str = std::ffi::OsString::from_wide(&buf[..len as usize]);
        let exe_path = PathBuf::from(os_str);
        if let Some(name) = exe_path.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower == "easycliproxyapi.exe" || lower == "cli-proxy-api.exe" {
                push_cpa_exe_dir_candidates(&exe_path, out);
            }
        }
    }
}

#[cfg(windows)]
fn discover_windows_cpa_muicache_dirs(out: &mut Vec<PathBuf>) {
    let mut cmd = std::process::Command::new("reg");
    crate::git::configure_background_command(&mut cmd);
    let output = match cmd
        .args([
            "query",
            r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache",
        ])
        .output()
    {
        Ok(out) if out.status.success() => out,
        _ => return,
    };

    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let exe_marker = if let Some(pos) = lower.find("easycliproxyapi.exe") {
            Some(pos + "easycliproxyapi.exe".len())
        } else {
            lower
                .find("cli-proxy-api.exe")
                .map(|pos| pos + "cli-proxy-api.exe".len())
        };
        if let Some(end_idx) = exe_marker {
            let candidate = trimmed[..end_idx].trim();
            if !candidate.is_empty() {
                push_cpa_exe_dir_candidates(Path::new(candidate), out);
            }
        }
    }
}
