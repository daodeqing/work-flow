use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::config::{system_appdata_dir, system_home_dir, ResolvedClientRoots};
use crate::dto::workflows::CustomClientEntry;
use crate::error::{WpError, WpResult};
use crate::projects::normalize_path_key;
use crate::workflows::list_custom_clients;
use crate::workspace::strip_verbatim_prefix;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientDiagnosticWarningDto {
    pub client_id: String,
    pub client_name: String,
    pub code: String,
    pub severity: String,
    pub title: String,
    pub detail: String,
    pub inspected_paths: Vec<String>,
    pub dismissed: bool,
    pub suggested_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientDiagnosticAdapterDto {
    pub client_id: String,
    pub name: String,
    pub is_primary: bool,
    pub is_custom: bool,
    pub has_override: bool,
    pub detected: bool,
    pub supports_local_sessions: bool,
    pub scanned_sessions: u32,
    pub color_hint: String,
    pub rule_file_path: Option<String>,
    pub skills_dir: Option<String>,
    pub sessions_dir: Option<String>,
    pub mcp_config_path: Option<String>,
    pub cli_command: Option<String>,
    pub inspected_paths: Vec<String>,
    pub path_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientDiagnosticsOverviewDto {
    pub clients: Vec<ClientDiagnosticAdapterDto>,
    pub warnings: Vec<ClientDiagnosticWarningDto>,
    pub active_warning_count: usize,
    pub dismissed_warning_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DismissClientDiagnosticRequest {
    pub client_id: String,
    pub code: String,
}

#[derive(Debug, Clone)]
pub struct BuiltInClientMeta {
    pub id: &'static str,
    pub display_name: &'static str,
    pub is_primary: bool,
    pub supports_local_sessions: bool,
    pub color_hint: &'static str,
    pub project_skills_rel: &'static str,
    pub default_cli: &'static str,
}

pub const BUILTIN_CLIENT_CATALOG: &[BuiltInClientMeta] = &[
    BuiltInClientMeta {
        id: "codex",
        display_name: "Codex",
        is_primary: true,
        supports_local_sessions: true,
        color_hint: "#10B981",
        project_skills_rel: ".codex/skills",
        default_cli: "codex",
    },
    BuiltInClientMeta {
        id: "antigravity",
        display_name: "Antigravity",
        is_primary: true,
        supports_local_sessions: true,
        color_hint: "#3B82F6",
        project_skills_rel: ".gemini/skills",
        default_cli: "agy",
    },
    BuiltInClientMeta {
        id: "claude",
        display_name: "Claude Code",
        is_primary: true,
        supports_local_sessions: true,
        color_hint: "#F97316",
        project_skills_rel: ".claude/skills",
        default_cli: "claude",
    },
    BuiltInClientMeta {
        id: "t3",
        display_name: "T3 Code",
        is_primary: true,
        supports_local_sessions: true,
        color_hint: "#A855F7",
        project_skills_rel: ".t3/skills",
        default_cli: "t3",
    },
    BuiltInClientMeta {
        id: "gemini_cli",
        display_name: "Gemini CLI",
        is_primary: false,
        supports_local_sessions: true,
        color_hint: "#06B6D4",
        project_skills_rel: ".gemini/skills",
        default_cli: "gemini",
    },
    BuiltInClientMeta {
        id: "opencode",
        display_name: "OpenCode",
        is_primary: false,
        supports_local_sessions: true,
        color_hint: "#14B8A6",
        project_skills_rel: ".opencode/skills",
        default_cli: "opencode",
    },
    BuiltInClientMeta {
        id: "cursor",
        display_name: "Cursor",
        is_primary: false,
        supports_local_sessions: true,
        color_hint: "#6366F1",
        project_skills_rel: ".cursor/skills",
        default_cli: "cursor",
    },
    BuiltInClientMeta {
        id: "windsurf",
        display_name: "Windsurf",
        is_primary: false,
        supports_local_sessions: true,
        color_hint: "#0EA5E9",
        project_skills_rel: ".windsurf/skills",
        default_cli: "windsurf",
    },
    BuiltInClientMeta {
        id: "chatgpt",
        display_name: "ChatGPT / GPT",
        is_primary: false,
        supports_local_sessions: false,
        color_hint: "#10A37F",
        project_skills_rel: ".codex/skills",
        default_cli: "chatgpt",
    },
    BuiltInClientMeta {
        id: "copilot",
        display_name: "GitHub Copilot",
        is_primary: false,
        supports_local_sessions: false,
        color_hint: "#8B5CF6",
        project_skills_rel: ".github/skills",
        default_cli: "gh",
    },
    BuiltInClientMeta {
        id: "zed",
        display_name: "Zed AI",
        is_primary: false,
        supports_local_sessions: true,
        color_hint: "#2563EB",
        project_skills_rel: ".zed/skills",
        default_cli: "zed",
    },
    BuiltInClientMeta {
        id: "cline",
        display_name: "Cline / Roo Code",
        is_primary: false,
        supports_local_sessions: true,
        color_hint: "#EC4899",
        project_skills_rel: ".clinerules/skills",
        default_cli: "cline",
    },
    BuiltInClientMeta {
        id: "aider",
        display_name: "Aider",
        is_primary: false,
        supports_local_sessions: true,
        color_hint: "#EAB308",
        project_skills_rel: ".aider/skills",
        default_cli: "aider",
    },
    BuiltInClientMeta {
        id: "goose",
        display_name: "Goose",
        is_primary: false,
        supports_local_sessions: true,
        color_hint: "#F59E0B",
        project_skills_rel: ".goose/skills",
        default_cli: "goose",
    },
];

pub fn find_builtin_meta(client_id: &str) -> Option<&'static BuiltInClientMeta> {
    let norm = normalize_builtin_alias(client_id);
    BUILTIN_CLIENT_CATALOG.iter().find(|m| m.id == norm)
}

pub fn normalize_builtin_alias(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "claude_code" | "claude-code" => "claude".to_string(),
        "gemini-cli" => "gemini_cli".to_string(),
        "t3code" | "t3-code" | "t3_code" => "t3".to_string(),
        "gpt" | "chatgpt-desktop" | "openai" => "chatgpt".to_string(),
        _ => lower,
    }
}

pub fn project_skills_subdir_for_client(client_id: &str) -> String {
    if let Some(meta) = find_builtin_meta(client_id) {
        return meta.project_skills_rel.to_string();
    }
    let clean: String = client_id
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if clean.is_empty() {
        ".agents/skills".to_string()
    } else {
        format!(".{clean}/skills")
    }
}

pub fn expand_user_path(raw: &str, use_system_defaults: bool) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if rest.trim().is_empty()
            || Path::new(rest).has_root()
            || Path::new(rest).components().any(|c| {
                matches!(
                    c,
                    Component::Prefix(_) | Component::RootDir | Component::ParentDir
                )
            })
        {
            return None;
        }
        let home = if use_system_defaults {
            system_home_dir()
        } else {
            None
        }?;
        return Some(home.join(rest));
    }
    let p = Path::new(trimmed);
    if !p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    Some(p.to_path_buf())
}

#[derive(Debug, Clone)]
pub struct ResolvedClientAdapter {
    pub id: String,
    pub name: String,
    pub is_primary: bool,
    pub is_custom: bool,
    pub override_builtin_id: Option<String>,
    pub supports_local_sessions: bool,
    pub detected: bool,
    pub color_hint: String,
    pub binary_path: Option<String>,
    pub rule_file_path: Option<PathBuf>,
    pub rule_format: String,
    pub skills_dir: Option<PathBuf>,
    pub sessions_dir: Option<PathBuf>,
    pub extra_session_dirs: Vec<PathBuf>,
    pub mcp_config_path: Option<PathBuf>,
    pub mcp_config_format: Option<String>,
    pub cli_command: String,
    pub inspected_paths: Vec<PathBuf>,
    pub explicit_custom_entry: Option<CustomClientEntry>,
}

fn find_bin_in_path(names: &[&str], extra: &[PathBuf], allow_system: bool) -> Option<String> {
    if !allow_system {
        return None;
    }
    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
                #[cfg(windows)]
                {
                    for ext in [".exe", ".cmd", ".bat"] {
                        let c2 = dir.join(format!("{name}{ext}"));
                        if c2.is_file() {
                            return Some(c2.to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }
    }
    for p in extra {
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub fn resolve_t3_userdata_dirs(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    custom_clients: &[CustomClientEntry],
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |p: PathBuf| {
        let key = normalize_path_key(&strip_verbatim_prefix(&p));
        if seen.insert(key) {
            out.push(p);
        }
    };

    // 1. User override on `t3` via custom_clients (`override_builtin_id = "t3"`)
    for c in custom_clients {
        if c.override_builtin_id
            .as_deref()
            .is_some_and(|id| normalize_builtin_alias(id) == "t3")
        {
            if let Some(p) = expand_user_path(&c.sessions_dir, roots.use_system_defaults) {
                push(p);
            }
        }
    }

    // 2. Explicit WP_T3_USERDATA_DIR
    if let Some(p) = env_dir("WP_T3_USERDATA_DIR") {
        push(p);
    }

    // 3. Configured t3_export_dir (tests or custom root)
    if let Some(ref t3_dir) = roots.t3_export_dir {
        let ud = t3_dir.join("userdata");
        if ud.is_dir() {
            push(ud);
        } else {
            push(t3_dir.clone());
        }
    }

    // 4. System default T3 locations across OSes (only when use_system_defaults is true)
    if roots.use_system_defaults {
        if let Some(home) = system_home_dir() {
            push(home.join(".t3").join("userdata"));
            push(home.join(".config").join("t3code-v2"));
            #[cfg(target_os = "macos")]
            {
                push(
                    home.join("Library")
                        .join("Application Support")
                        .join("T3Code")
                        .join("userdata"),
                );
            }
        }
        if let Some(appdata) = system_appdata_dir(system_home_dir().as_deref()) {
            push(appdata.join("T3Code").join("userdata"));
            push(appdata.join("t3code-v2"));
        }
    }

    if !data_root.as_os_str().is_empty() {
        let local_export = data_root.join("exports").join("t3").join("userdata");
        if local_export.is_dir() {
            push(local_export);
        }
    }

    out
}

pub fn resolve_antigravity_extra_roots(
    roots: &ResolvedClientRoots,
    custom_clients: &[CustomClientEntry],
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let primary_key = roots
        .antigravity_root
        .as_ref()
        .map(|p| normalize_path_key(&strip_verbatim_prefix(p)));

    let mut push = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let key = normalize_path_key(&strip_verbatim_prefix(&p));
        if primary_key.as_ref() == Some(&key) {
            return;
        }
        if seen.insert(key) {
            out.push(p);
        }
    };

    if let Some(ref gemini_root) = roots.gemini_root {
        push(gemini_root.join("antigravity-cli"));
    }
    if roots.use_system_defaults {
        if let Some(home) = system_home_dir() {
            push(home.join(".gemini").join("antigravity-cli"));
            push(home.join(".gemini").join("antigravity"));
        }
    }
    for c in custom_clients {
        if c.override_builtin_id
            .as_deref()
            .is_some_and(|id| normalize_builtin_alias(id) == "antigravity")
        {
            if let Some(p) = expand_user_path(&c.sessions_dir, roots.use_system_defaults) {
                push(p);
            }
        }
    }
    out
}

fn first_existing_or_primary(candidates: Vec<PathBuf>) -> (Option<PathBuf>, Vec<PathBuf>) {
    let mut inspected = Vec::new();
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for p in candidates {
        let key = normalize_path_key(&strip_verbatim_prefix(&p));
        if seen.insert(key) {
            inspected.push(p.clone());
            unique.push(p);
        }
    }
    let existing = unique.iter().find(|p| p.exists()).cloned();
    let chosen = existing.or_else(|| unique.into_iter().next());
    (chosen, inspected)
}

fn config_dirs(home: Option<&Path>, appdata: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(xdg) = env_dir("XDG_CONFIG_HOME") {
        dirs.push(xdg);
    }
    if let Some(h) = home {
        dirs.push(h.join(".config"));
        #[cfg(target_os = "macos")]
        dirs.push(h.join("Library").join("Application Support"));
    }
    if let Some(ad) = appdata {
        dirs.push(ad.to_path_buf());
    }
    dirs
}

fn data_dirs(home: Option<&Path>, appdata: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(xdg) = env_dir("XDG_DATA_HOME") {
        dirs.push(xdg);
    }
    if let Some(h) = home {
        dirs.push(h.join(".local").join("share"));
        #[cfg(target_os = "macos")]
        dirs.push(h.join("Library").join("Application Support"));
    }
    if let Some(ad) = appdata {
        dirs.push(ad.to_path_buf());
    }
    dirs
}

pub fn resolve_all_client_adapters(
    conn: Option<&Connection>,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> Vec<ResolvedClientAdapter> {
    let custom_clients = conn
        .and_then(|c| list_custom_clients(c).ok())
        .unwrap_or_default();

    let mut overrides_by_builtin: HashMap<String, CustomClientEntry> = HashMap::new();
    let mut standalone_customs: Vec<CustomClientEntry> = Vec::new();
    for entry in &custom_clients {
        if let Some(ref target) = entry.override_builtin_id {
            let norm = normalize_builtin_alias(target);
            if !norm.is_empty() {
                overrides_by_builtin
                    .entry(norm)
                    .or_insert_with(|| entry.clone());
                continue;
            }
        }
        standalone_customs.push(entry.clone());
    }

    let home = if roots.use_system_defaults {
        system_home_dir()
    } else {
        None
    };
    let appdata = if roots.use_system_defaults {
        system_appdata_dir(home.as_deref())
    } else {
        None
    };
    let cfg_dirs = config_dirs(home.as_deref(), appdata.as_deref());
    let dat_dirs = data_dirs(home.as_deref(), appdata.as_deref());

    let mut adapters = Vec::new();

    for meta in BUILTIN_CLIENT_CATALOG {
        let ov = overrides_by_builtin.get(meta.id);
        let mut inspected = Vec::new();
        let mut extra_session_dirs = Vec::new();
        let mut binary_path = None;
        let mut rule_file_path = None;
        let mut rule_format = "markdown_managed".to_string();
        let mut skills_dir = None;
        let mut sessions_dir = None;
        let mut mcp_config_path = None;
        let mut mcp_config_format = None;
        let mut detected = false;

        match meta.id {
            "codex" => {
                let mut candidates = Vec::new();
                if let Some(ref p) = roots.codex_home {
                    candidates.push(p.clone());
                }
                if roots.use_system_defaults {
                    if let Some(p) = env_dir("CODEX_HOME") {
                        candidates.push(p);
                    }
                    if let Some(ref h) = home {
                        candidates.push(h.join(".codex"));
                    }
                }
                let (base, insp) = first_existing_or_primary(candidates);
                inspected.extend(insp);
                if let Some(ref b) = base {
                    rule_file_path = Some(b.join("AGENTS.md"));
                    skills_dir = Some(b.join("skills"));
                    sessions_dir = Some(b.clone());
                    mcp_config_path = Some(b.join("config.toml"));
                    mcp_config_format = Some("toml_mcp_servers".to_string());
                    if b.is_dir() {
                        detected = true;
                    }
                }
                let extra_bins = home
                    .as_ref()
                    .map(|h| vec![h.join(".local/bin/codex")])
                    .unwrap_or_default();
                binary_path = find_bin_in_path(&["codex"], &extra_bins, roots.use_system_defaults);
                if binary_path.is_some() {
                    detected = true;
                }
            }
            "antigravity" => {
                let mut g_candidates = Vec::new();
                if let Some(ref g) = roots.gemini_root {
                    g_candidates.push(g.clone());
                }
                if roots.use_system_defaults {
                    if let Some(ref h) = home {
                        g_candidates.push(h.join(".gemini"));
                    }
                }
                let (g_base, insp_g) = first_existing_or_primary(g_candidates);
                inspected.extend(insp_g);
                if let Some(ref g) = g_base {
                    rule_file_path = Some(g.join("GEMINI.md"));
                    skills_dir = Some(g.join("config").join("skills"));
                    mcp_config_path = Some(g.join("antigravity").join("mcp_config.json"));
                    mcp_config_format = Some("json_mcp_servers".to_string());
                }
                if let Some(ref ag) = roots.antigravity_root {
                    inspected.push(ag.clone());
                    sessions_dir = Some(ag.clone());
                    if ag.is_dir() {
                        detected = true;
                    }
                }
                let extra = resolve_antigravity_extra_roots(roots, &custom_clients);
                for ex in &extra {
                    inspected.push(ex.clone());
                    if ex.is_dir() {
                        detected = true;
                        if sessions_dir.as_ref().is_none_or(|s| !s.is_dir()) {
                            sessions_dir = Some(ex.clone());
                        }
                    }
                }
                extra_session_dirs = extra;
                let extra_bins = home
                    .as_ref()
                    .map(|h| vec![h.join(".local/bin/agy")])
                    .unwrap_or_default();
                binary_path = find_bin_in_path(
                    &["agy", "antigravity"],
                    &extra_bins,
                    roots.use_system_defaults,
                );
                if binary_path.is_some() {
                    detected = true;
                }
            }
            "claude" => {
                let mut candidates = Vec::new();
                if let Some(ref p) = roots.claude_home {
                    candidates.push(p.clone());
                }
                if roots.use_system_defaults {
                    if let Some(p) = env_dir("CLAUDE_CONFIG_DIR") {
                        candidates.push(p);
                    }
                    if let Some(ref h) = home {
                        candidates.push(h.join(".claude"));
                    }
                }
                let (base, insp) = first_existing_or_primary(candidates);
                inspected.extend(insp);
                if let Some(ref b) = base {
                    rule_file_path = Some(b.join("CLAUDE.md"));
                    skills_dir = Some(b.join("skills"));
                    sessions_dir = Some(b.clone());
                    if b.join("settings.json").is_file() || b.join("projects").is_dir() {
                        detected = true;
                    }
                }
                mcp_config_path = roots.claude_json_path.clone();
                mcp_config_format = Some("json_mcp_servers".to_string());
                binary_path = find_bin_in_path(&["claude"], &[], roots.use_system_defaults);
                if binary_path.is_some() {
                    detected = true;
                }
            }
            "t3" => {
                let t3_ud_candidates = resolve_t3_userdata_dirs(data_root, roots, &custom_clients);
                inspected.extend(t3_ud_candidates.clone());
                let t3_root = crate::skill_workbench::effective_t3_root(data_root, roots);
                rule_file_path = Some(t3_root.join("work-platform-rules.md"));
                skills_dir = Some(t3_root.join("skills"));
                let existing_ud = t3_ud_candidates
                    .iter()
                    .find(|p| p.join("statev2.sqlite").is_file() || p.is_dir())
                    .cloned();
                if let Some(ud) = existing_ud {
                    sessions_dir = Some(ud);
                    detected = true;
                } else if let Some(first) = t3_ud_candidates.into_iter().next() {
                    sessions_dir = Some(first);
                }
                let mut extra_bins = Vec::new();
                if roots.use_system_defaults {
                    if let Some(ref h) = home {
                        extra_bins.push(h.join(".t3/bin/t3"));
                        extra_bins.push(h.join(".local/bin/t3"));
                    }
                }
                binary_path = find_bin_in_path(&["t3"], &extra_bins, roots.use_system_defaults);
                if binary_path.is_some() {
                    detected = true;
                }
            }
            "gemini_cli" => {
                let mut candidates = Vec::new();
                if roots.use_system_defaults {
                    if let Some(p) = env_dir("GEMINI_CLI_HOME") {
                        candidates.push(p);
                    }
                    if let Some(ref h) = home {
                        candidates.push(h.join(".gemini"));
                    }
                }
                let (base, insp) = first_existing_or_primary(candidates);
                inspected.extend(insp);
                if let Some(ref b) = base {
                    rule_file_path = Some(b.join("GEMINI.md"));
                    skills_dir = Some(b.join("skills"));
                    sessions_dir = Some(b.join("tmp"));
                }
                binary_path = find_bin_in_path(&["gemini"], &[], roots.use_system_defaults);
                if binary_path.is_some() {
                    detected = true;
                }
            }
            "opencode" => {
                let mut candidates = Vec::new();
                if roots.use_system_defaults {
                    if let Some(p) = env_dir("OPENCODE_CONFIG_DIR") {
                        candidates.push(p);
                    }
                    for cd in &cfg_dirs {
                        candidates.push(cd.join("opencode"));
                    }
                    if let Some(ref h) = home {
                        candidates.push(h.join(".opencode"));
                    }
                }
                let (base, insp) = first_existing_or_primary(candidates);
                inspected.extend(insp);
                if let Some(ref b) = base {
                    rule_file_path = Some(b.join("AGENTS.md"));
                    skills_dir = Some(b.join("skills"));
                    mcp_config_path = Some(b.join("opencode.json"));
                    mcp_config_format = Some("json_mcp_servers".to_string());
                    if b.is_dir() {
                        detected = true;
                    }
                }
                if roots.use_system_defaults {
                    let mut sess_cands = Vec::new();
                    for dd in &dat_dirs {
                        sess_cands.push(dd.join("opencode"));
                    }
                    let (s_base, s_insp) = first_existing_or_primary(sess_cands);
                    inspected.extend(s_insp);
                    sessions_dir = s_base;
                }
                binary_path = find_bin_in_path(&["opencode"], &[], roots.use_system_defaults);
                if binary_path.is_some() {
                    detected = true;
                }
            }
            "cursor" => {
                let mut candidates = Vec::new();
                if roots.use_system_defaults {
                    if let Some(ref h) = home {
                        candidates.push(h.join(".cursor"));
                    }
                    for cd in &cfg_dirs {
                        candidates.push(cd.join("Cursor").join("User"));
                    }
                }
                let (base, insp) = first_existing_or_primary(candidates);
                inspected.extend(insp);
                if let Some(ref b) = base {
                    rule_file_path = Some(b.join("rules").join("work-flow.mdc"));
                    skills_dir = Some(b.join("skills"));
                    mcp_config_path = Some(b.join("mcp.json"));
                    mcp_config_format = Some("json_mcp_servers".to_string());
                    sessions_dir = Some(b.join("workspaceStorage"));
                    if b.is_dir() {
                        detected = true;
                    }
                }
                binary_path = find_bin_in_path(&["cursor"], &[], roots.use_system_defaults);
                if binary_path.is_some() {
                    detected = true;
                }
            }
            "windsurf" => {
                let mut candidates = Vec::new();
                if roots.use_system_defaults {
                    if let Some(ref h) = home {
                        candidates.push(h.join(".codeium").join("windsurf"));
                    }
                    for cd in &cfg_dirs {
                        candidates.push(cd.join("Windsurf").join("User"));
                    }
                }
                let (base, insp) = first_existing_or_primary(candidates);
                inspected.extend(insp);
                if let Some(ref b) = base {
                    rule_file_path = Some(b.join("memories").join("global_rules.md"));
                    skills_dir = Some(b.join("skills"));
                    mcp_config_path = Some(b.join("mcp_config.json"));
                    mcp_config_format = Some("json_mcp_servers".to_string());
                    if b.is_dir() {
                        detected = true;
                    }
                }
                binary_path = find_bin_in_path(&["windsurf"], &[], roots.use_system_defaults);
                if binary_path.is_some() {
                    detected = true;
                }
            }
            "chatgpt" => {
                if roots.use_system_defaults {
                    if let Some(ref h) = home {
                        let p = h.join(".codex").join("AGENTS.md");
                        inspected.push(p);
                    }
                    let extra_bins = [
                        PathBuf::from("/usr/bin/chatgpt"),
                        PathBuf::from("/Applications/ChatGPT.app/Contents/MacOS/ChatGPT"),
                    ];
                    binary_path = find_bin_in_path(&["chatgpt"], &extra_bins, true);
                    if binary_path.is_some() {
                        detected = true;
                    }
                }
            }
            "copilot" => {
                if roots.use_system_defaults {
                    let mut cands = Vec::new();
                    if let Some(ref h) = home {
                        cands.push(h.join(".copilot"));
                    }
                    for cd in &cfg_dirs {
                        cands.push(cd.join("github-copilot"));
                    }
                    let (base, insp) = first_existing_or_primary(cands);
                    inspected.extend(insp);
                    if let Some(ref b) = base {
                        skills_dir = Some(b.join("skills"));
                        if b.is_dir() {
                            detected = true;
                        }
                    }
                }
            }
            "zed" => {
                if roots.use_system_defaults {
                    let mut cands = Vec::new();
                    for cd in &cfg_dirs {
                        cands.push(cd.join("zed"));
                    }
                    let (base, insp) = first_existing_or_primary(cands);
                    inspected.extend(insp);
                    if let Some(ref b) = base {
                        rule_file_path = Some(b.join("rules.md"));
                        if b.is_dir() {
                            detected = true;
                        }
                    }
                    binary_path = find_bin_in_path(&["zed", "zeditor"], &[], true);
                    if binary_path.is_some() {
                        detected = true;
                    }
                }
            }
            "cline" => {
                if roots.use_system_defaults {
                    let mut cands = Vec::new();
                    if let Some(ref h) = home {
                        cands.push(h.join("Documents").join("Cline").join("Rules"));
                        cands.push(h.join(".cline"));
                    }
                    let (base, insp) = first_existing_or_primary(cands);
                    inspected.extend(insp);
                    if let Some(ref b) = base {
                        rule_file_path = Some(b.join("work-flow.md"));
                        if b.is_dir() {
                            detected = true;
                        }
                    }
                }
            }
            "aider" => {
                if roots.use_system_defaults {
                    if let Some(ref h) = home {
                        let conf = h.join(".aider.conf.yml");
                        inspected.push(conf.clone());
                        if conf.is_file() {
                            detected = true;
                        }
                        rule_file_path = Some(h.join(".aider.rules.md"));
                    }
                    binary_path = find_bin_in_path(&["aider"], &[], true);
                    if binary_path.is_some() {
                        detected = true;
                    }
                }
            }
            "goose" => {
                if roots.use_system_defaults {
                    let mut cands = Vec::new();
                    for cd in &cfg_dirs {
                        cands.push(cd.join("goose"));
                    }
                    let (base, insp) = first_existing_or_primary(cands);
                    inspected.extend(insp);
                    if let Some(ref b) = base {
                        rule_file_path = Some(b.join("AGENTS.md"));
                        skills_dir = Some(b.join("skills"));
                        if b.is_dir() {
                            detected = true;
                        }
                    }
                    binary_path = find_bin_in_path(&["goose"], &[], true);
                    if binary_path.is_some() {
                        detected = true;
                    }
                }
            }
            _ => {}
        }

        let mut cli_command = meta.default_cli.to_string();
        let mut display_name = meta.display_name.to_string();
        if let Some(override_entry) = ov {
            if !override_entry.name.trim().is_empty() {
                display_name = override_entry.name.trim().to_string();
            }
            if !override_entry.cli_command.trim().is_empty() {
                cli_command = override_entry.cli_command.trim().to_string();
            }
            if let Some(p) =
                expand_user_path(&override_entry.rule_file_path, roots.use_system_defaults)
            {
                inspected.push(p.clone());
                if p.exists() {
                    detected = true;
                }
                rule_file_path = Some(p);
            }
            if !override_entry.rule_format.trim().is_empty() {
                rule_format = override_entry.rule_format.trim().to_string();
            }
            if let Some(p) = expand_user_path(&override_entry.skills_dir, roots.use_system_defaults)
            {
                inspected.push(p.clone());
                if p.exists() {
                    detected = true;
                }
                skills_dir = Some(p);
            }
            if let Some(p) =
                expand_user_path(&override_entry.sessions_dir, roots.use_system_defaults)
            {
                inspected.push(p.clone());
                if p.exists() {
                    detected = true;
                }
                sessions_dir = Some(p);
            }
            if let Some(ref raw_mcp) = override_entry.mcp_config_path {
                if let Some(p) = expand_user_path(raw_mcp, roots.use_system_defaults) {
                    inspected.push(p.clone());
                    mcp_config_path = Some(p);
                    mcp_config_format = override_entry
                        .mcp_config_format
                        .clone()
                        .or(mcp_config_format);
                }
            }
        }

        adapters.push(ResolvedClientAdapter {
            id: meta.id.to_string(),
            name: display_name,
            is_primary: meta.is_primary,
            is_custom: ov.is_some(),
            override_builtin_id: ov.and_then(|o| o.override_builtin_id.clone()),
            supports_local_sessions: meta.supports_local_sessions,
            detected,
            color_hint: meta.color_hint.to_string(),
            binary_path,
            rule_file_path,
            rule_format,
            skills_dir,
            sessions_dir,
            extra_session_dirs,
            mcp_config_path,
            mcp_config_format,
            cli_command,
            inspected_paths: inspected,
            explicit_custom_entry: ov.cloned(),
        });
    }

    for custom in standalone_customs {
        let mut inspected = Vec::new();
        let rule_path = expand_user_path(&custom.rule_file_path, roots.use_system_defaults);
        let skills_path = expand_user_path(&custom.skills_dir, roots.use_system_defaults);
        let sessions_path = expand_user_path(&custom.sessions_dir, roots.use_system_defaults);
        let mcp_path = custom
            .mcp_config_path
            .as_deref()
            .and_then(|s| expand_user_path(s, roots.use_system_defaults));

        let mut path_ok = false;
        for p in [&rule_path, &skills_path, &sessions_path, &mcp_path]
            .into_iter()
            .flatten()
        {
            inspected.push(p.clone());
            if p.exists() {
                path_ok = true;
            }
        }
        let bin = if custom.cli_command.trim().is_empty() {
            None
        } else {
            find_bin_in_path(&[custom.cli_command.trim()], &[], roots.use_system_defaults)
        };
        let detected = path_ok || bin.is_some();
        let has_sessions_dir = sessions_path.is_some();

        adapters.push(ResolvedClientAdapter {
            id: custom.id.clone(),
            name: custom.name.clone(),
            is_primary: false,
            is_custom: true,
            override_builtin_id: None,
            supports_local_sessions: has_sessions_dir,
            detected,
            color_hint: "#64748B".to_string(),
            binary_path: bin,
            rule_file_path: rule_path,
            rule_format: custom.rule_format.clone(),
            skills_dir: skills_path,
            sessions_dir: sessions_path,
            extra_session_dirs: Vec::new(),
            mcp_config_path: mcp_path,
            mcp_config_format: custom.mcp_config_format.clone(),
            cli_command: custom.cli_command.clone(),
            inspected_paths: inspected,
            explicit_custom_entry: Some(custom),
        });
    }

    adapters
}

fn dir_contains_unparsed_session_artifacts(dir: &Path) -> Option<(PathBuf, &'static str)> {
    if !dir.exists() {
        return None;
    }
    if dir.is_file() {
        let len = dir.metadata().map(|m| m.len()).unwrap_or(0);
        let name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if (name.ends_with(".sqlite") || name.ends_with(".db")) && len > 4096 {
            return Some((dir.to_path_buf(), "sqlite_db"));
        }
        if name.ends_with(".jsonl") && len > 0 {
            return Some((dir.to_path_buf(), "jsonl"));
        }
        return None;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return None;
    };
    for entry in rd.flatten().take(40) {
        let p = entry.path();
        let fname = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if p.is_file() {
            let len = p.metadata().map(|m| m.len()).unwrap_or(0);
            if (fname == "statev2.sqlite"
                || fname == "conversation_summaries.db"
                || fname.ends_with(".sqlite")
                || fname.ends_with(".db"))
                && len > 8192
            {
                return Some((p, "sqlite_db"));
            }
            if fname.ends_with(".jsonl") && len > 0 {
                return Some((p, "jsonl"));
            }
        } else if p.is_dir()
            && (fname == "sessions" || fname == "brain" || fname == "conversations")
        {
            if let Ok(sub) = std::fs::read_dir(&p) {
                if sub.flatten().next().is_some() {
                    return Some((p, "session_dir"));
                }
            }
        }
    }
    None
}

fn can_read_sqlite_file(path: &Path) -> bool {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .is_ok()
}

pub fn dismiss_client_diagnostic(conn: &Connection, client_id: &str, code: &str) -> WpResult<()> {
    let cid = client_id.trim();
    let cd = code.trim();
    if cid.is_empty() || cd.is_empty() {
        return Err(WpError::Validation(
            "client_id and code cannot be empty".to_string(),
        ));
    }
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT OR REPLACE INTO client_diagnostic_dismissals (client_id, code, dismissed_at)
         VALUES (?1, ?2, ?3)",
        params![cid, cd, now],
    )?;
    Ok(())
}

pub fn restore_client_diagnostic(conn: &Connection, client_id: &str, code: &str) -> WpResult<()> {
    conn.execute(
        "DELETE FROM client_diagnostic_dismissals WHERE client_id = ?1 AND code = ?2",
        params![client_id.trim(), code.trim()],
    )?;
    Ok(())
}

fn load_dismissed_diagnostics(conn: &Connection) -> HashSet<(String, String)> {
    let mut set = HashSet::new();
    let Ok(mut stmt) = conn.prepare("SELECT client_id, code FROM client_diagnostic_dismissals")
    else {
        return set;
    };
    if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
        for r in rows.flatten() {
            set.insert(r);
        }
    }
    set
}

pub fn compute_client_diagnostics(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    session_counts: &BTreeMap<String, u32>,
) -> ClientDiagnosticsOverviewDto {
    let adapters = resolve_all_client_adapters(Some(conn), data_root, roots);
    let dismissed = load_dismissed_diagnostics(conn);

    let mut client_dtos = Vec::with_capacity(adapters.len());
    let mut warnings = Vec::new();

    for adapter in adapters {
        let count = session_counts.get(&adapter.id).copied().unwrap_or(0);
        let inspected_strings: Vec<String> = adapter
            .inspected_paths
            .iter()
            .map(|p| strip_verbatim_prefix(p))
            .collect();
        let path_exists = adapter.inspected_paths.iter().any(|p| p.exists());

        // Check custom / override explicit paths first
        if let Some(ref custom) = adapter.explicit_custom_entry {
            if !custom.sessions_dir.trim().is_empty() {
                let valid = expand_user_path(&custom.sessions_dir, roots.use_system_defaults)
                    .is_some_and(|p| p.exists());
                if !valid {
                    let code = "CUSTOM_PATH_UNREACHABLE";
                    warnings.push(ClientDiagnosticWarningDto {
                        client_id: adapter.id.clone(),
                        client_name: adapter.name.clone(),
                        code: code.to_string(),
                        severity: "error".to_string(),
                        title: format!("{} 自定义会话路径不可访问", adapter.name),
                        detail: format!(
                            "配置路径 '{}' 不存在或当前无读取权限。",
                            custom.sessions_dir
                        ),
                        inspected_paths: inspected_strings.clone(),
                        dismissed: dismissed.contains(&(adapter.id.clone(), code.to_string())),
                        suggested_action: "configure_path".to_string(),
                    });
                }
            }
            if !custom.skills_dir.trim().is_empty() {
                let valid = expand_user_path(&custom.skills_dir, roots.use_system_defaults)
                    .is_some_and(|p| p.exists() || p.parent().is_some_and(|par| par.exists()));
                if !valid {
                    let code = "CUSTOM_PATH_UNREACHABLE";
                    warnings.push(ClientDiagnosticWarningDto {
                        client_id: adapter.id.clone(),
                        client_name: adapter.name.clone(),
                        code: code.to_string(),
                        severity: "warn".to_string(),
                        title: format!("{} 自定义 Skills 目录不可访问", adapter.name),
                        detail: format!("Skills 目录 '{}' 及其父目录不存在。", custom.skills_dir),
                        inspected_paths: inspected_strings.clone(),
                        dismissed: dismissed.contains(&(adapter.id.clone(), code.to_string())),
                        suggested_action: "configure_path".to_string(),
                    });
                }
            }
        }

        // Check verifiable local-artifact-without-sessions signals
        if adapter.detected && adapter.supports_local_sessions && count == 0 {
            let mut artifact_found: Option<(PathBuf, &'static str)> = None;
            if let Some(ref sdir) = adapter.sessions_dir {
                artifact_found = dir_contains_unparsed_session_artifacts(sdir);
            }
            if artifact_found.is_none() {
                for ex in &adapter.extra_session_dirs {
                    artifact_found = dir_contains_unparsed_session_artifacts(ex);
                    if artifact_found.is_some() {
                        break;
                    }
                }
            }

            if let Some((art_path, kind)) = artifact_found {
                let code = "UNRECOGNIZED_SESSION_SCHEMA";
                let unreadable = kind == "sqlite_db" && !can_read_sqlite_file(&art_path);
                warnings.push(ClientDiagnosticWarningDto {
                    client_id: adapter.id.clone(),
                    client_name: adapter.name.clone(),
                    code: code.to_string(),
                    severity: "warn".to_string(),
                    title: if unreadable {
                        format!("{} 会话库无法打开（权限或锁定）", adapter.name)
                    } else {
                        format!("{} 检测到会话数据但未能解析（0 条）", adapter.name)
                    },
                    detail: format!(
                        "在 '{}' 检测到活跃数据文件，但当前解析器提取出 0 条有效会话；可能是客户端版本升级更改了存储结构或格式。",
                        strip_verbatim_prefix(&art_path)
                    ),
                    inspected_paths: inspected_strings.clone(),
                    dismissed: dismissed.contains(&(adapter.id.clone(), code.to_string())),
                    suggested_action: "rescan_or_override".to_string(),
                });
            } else if adapter.is_primary {
                let code = "CLIENT_DETECTED_NO_SESSIONS";
                warnings.push(ClientDiagnosticWarningDto {
                    client_id: adapter.id.clone(),
                    client_name: adapter.name.clone(),
                    code: code.to_string(),
                    severity: "warn".to_string(),
                    title: format!("已检测到 {} 但会话数为 0", adapter.name),
                    detail: "如果该客户端安装在非默认目录，请为其指定自定义会话路径；若暂未使用本地对话可忽略此提醒。".to_string(),
                    inspected_paths: inspected_strings.clone(),
                    dismissed: dismissed.contains(&(adapter.id.clone(), code.to_string())),
                    suggested_action: "configure_path".to_string(),
                });
            }
        } else if adapter.detected && !adapter.is_primary && !adapter.is_custom {
            let code = "UNTRACKED_CLIENTS_FOUND";
            warnings.push(ClientDiagnosticWarningDto {
                client_id: adapter.id.clone(),
                client_name: adapter.name.clone(),
                code: code.to_string(),
                severity: "info".to_string(),
                title: format!("检测到扩展客户端 {}，尚未配置自定义接入", adapter.name),
                detail: if adapter.supports_local_sessions {
                    "已检测到该客户端安装，可一键配置其规则、Skills 与会话目录以同步工作流。"
                        .to_string()
                } else {
                    "已检测到该客户端；若需向其同步工作流规则或 Skills，可点击配置自定义路径。"
                        .to_string()
                },
                inspected_paths: inspected_strings.clone(),
                dismissed: dismissed.contains(&(adapter.id.clone(), code.to_string())),
                suggested_action: "configure_path".to_string(),
            });
        }

        client_dtos.push(ClientDiagnosticAdapterDto {
            client_id: adapter.id,
            name: adapter.name,
            is_primary: adapter.is_primary,
            is_custom: adapter.is_custom,
            has_override: adapter.override_builtin_id.is_some(),
            detected: adapter.detected,
            supports_local_sessions: adapter.supports_local_sessions,
            scanned_sessions: count,
            color_hint: adapter.color_hint,
            rule_file_path: adapter.rule_file_path.map(|p| strip_verbatim_prefix(&p)),
            skills_dir: adapter.skills_dir.map(|p| strip_verbatim_prefix(&p)),
            sessions_dir: adapter.sessions_dir.map(|p| strip_verbatim_prefix(&p)),
            mcp_config_path: adapter.mcp_config_path.map(|p| strip_verbatim_prefix(&p)),
            cli_command: (!adapter.cli_command.trim().is_empty()).then_some(adapter.cli_command),
            inspected_paths: inspected_strings,
            path_exists,
        });
    }

    let active_warning_count = warnings.iter().filter(|w| !w.dismissed).count();
    let dismissed_warning_count = warnings.len().saturating_sub(active_warning_count);

    ClientDiagnosticsOverviewDto {
        clients: client_dtos,
        warnings,
        active_warning_count,
        dismissed_warning_count,
    }
}

#[derive(Debug, Clone)]
pub struct T3ParsedMessage {
    pub role: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct T3ParsedThread {
    pub thread_id: String,
    pub title: String,
    pub workspace_path: Option<String>,
    pub model: Option<String>,
    pub branch: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub message_count: i64,
    pub messages: Vec<T3ParsedMessage>,
}

pub fn is_t3_scratch_workspace(raw_path: &str, project_title: Option<&str>) -> bool {
    let norm = raw_path.trim().replace('\\', "/").to_ascii_lowercase();
    if norm.is_empty() {
        return true;
    }
    if project_title
        .map(str::trim)
        .is_some_and(|t| t.eq_ignore_ascii_case("No project"))
        && (norm.contains("/.t3/scratch") || norm.ends_with("/scratch"))
    {
        return true;
    }
    norm.contains("/.t3/scratch") || norm.ends_with("/.t3/scratch")
}

fn sqlite_has_table_ro(conn: &Connection, table_name: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table_name],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or(0)
        != 0
}

pub fn read_t3_threads_from_sqlite(
    db_path: &Path,
    include_messages: bool,
) -> WpResult<Vec<T3ParsedThread>> {
    if !db_path.is_file() {
        return Ok(Vec::new());
    }
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(1500));

    let has_v2 = sqlite_has_table_ro(&conn, "orchestration_v2_projection_threads")
        && sqlite_has_table_ro(&conn, "projection_projects");
    let has_v1 = sqlite_has_table_ro(&conn, "projection_threads")
        && sqlite_has_table_ro(&conn, "projection_projects");

    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();

    if has_v2 {
        let has_v2_msgs_table = sqlite_has_table_ro(&conn, "orchestration_v2_projection_messages");
        let has_v2_msgs = include_messages && has_v2_msgs_table;
        let msg_cnt_expr = if has_v2_msgs_table {
            "(SELECT COUNT(*) FROM orchestration_v2_projection_messages m WHERE m.thread_id = t.thread_id)"
        } else {
            "0"
        };
        let sql = format!("
            SELECT t.thread_id,
                   COALESCE(t.title, ''),
                   COALESCE(p.title, ''),
                   COALESCE(p.workspace_root, ''),
                   COALESCE(json_extract(t.payload_json, '$.worktreePath'), ''),
                   COALESCE(json_extract(t.payload_json, '$.modelSelection.model'), t.default_provider, ''),
                   COALESCE(json_extract(t.payload_json, '$.branch'), ''),
                   t.created_at,
                   t.updated_at,
                   {msg_cnt_expr} AS msg_cnt
            FROM orchestration_v2_projection_threads t
            LEFT JOIN projection_projects p ON p.project_id = t.project_id
            WHERE t.deleted_at IS NULL
              AND (
                NOT json_valid(t.payload_json)
                OR (
                  COALESCE(json_extract(t.payload_json, '$.lineage.relationshipToParent'), '') != 'subagent'
                  AND COALESCE(json_extract(t.payload_json, '$.lineage.sideChat'), 0) != 1
                  AND COALESCE(json_extract(t.payload_json, '$.lineage.workflowStep'), 0) != 1
                  AND COALESCE(json_type(t.payload_json, '$.delegatedFrom'), '') != 'object'
                )
              )
            ORDER BY t.updated_at DESC
        ");
        if let Ok(mut stmt) = conn.prepare(&sql) {
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, i64>(9)?,
                ))
            })?;

            let mut msg_stmt = if has_v2_msgs {
                Some(conn.prepare(
                    "SELECT role,
                            COALESCE(
                                json_extract(payload_json, '$.text'),
                                json_extract(payload_json, '$.content'),
                                search_text,
                                ''
                            ),
                            created_at
                     FROM orchestration_v2_projection_messages
                     WHERE thread_id = ?1
                     ORDER BY created_at ASC
                     LIMIT 400",
                )?)
            } else {
                None
            };

            for row in rows.flatten() {
                let (
                    thread_id,
                    title,
                    proj_title,
                    ws_root,
                    wt_path,
                    model,
                    branch,
                    created_at,
                    updated_at,
                    msg_cnt,
                ) = row;
                if !seen_ids.insert(thread_id.clone()) {
                    continue;
                }
                let raw_ws = if !ws_root.trim().is_empty() {
                    ws_root.trim()
                } else {
                    wt_path.trim()
                };
                let workspace_path =
                    if raw_ws.is_empty() || is_t3_scratch_workspace(raw_ws, Some(&proj_title)) {
                        None
                    } else {
                        Some(raw_ws.to_string())
                    };

                let mut messages = Vec::new();
                if let Some(ref mut ms) = msg_stmt {
                    if let Ok(mrows) = ms.query_map([&thread_id], |r| {
                        Ok(T3ParsedMessage {
                            role: r.get::<_, String>(0)?,
                            text: r.get::<_, String>(1)?,
                            created_at: r.get::<_, String>(2)?,
                        })
                    }) {
                        for m in mrows.flatten() {
                            if !m.text.trim().is_empty() {
                                messages.push(m);
                            }
                        }
                    }
                }

                out.push(T3ParsedThread {
                    thread_id,
                    title: if title.trim().is_empty() {
                        "T3 Thread".to_string()
                    } else {
                        title.trim().to_string()
                    },
                    workspace_path,
                    model: (!model.trim().is_empty()).then(|| model.trim().to_string()),
                    branch: (!branch.trim().is_empty()).then(|| branch.trim().to_string()),
                    created_at,
                    updated_at,
                    message_count: msg_cnt.max(messages.len() as i64),
                    messages,
                });
            }
        }
    }

    if out.is_empty() && has_v1 {
        let has_v1_msgs =
            include_messages && sqlite_has_table_ro(&conn, "projection_thread_messages");
        let has_v1_sessions = sqlite_has_table_ro(&conn, "projection_thread_sessions");
        let provider_expr = if has_v1_sessions {
            "COALESCE(s.provider_name, '')"
        } else {
            "''"
        };
        let sessions_join = if has_v1_sessions {
            "LEFT JOIN projection_thread_sessions s ON s.thread_id = t.thread_id"
        } else {
            ""
        };
        let sql = format!(
            "
            SELECT t.thread_id,
                   COALESCE(t.title, ''),
                   COALESCE(p.title, ''),
                   COALESCE(p.workspace_root, ''),
                   COALESCE(t.worktree_path, ''),
                   {provider_expr},
                   COALESCE(t.branch, ''),
                   t.created_at,
                   t.updated_at
            FROM projection_threads t
            LEFT JOIN projection_projects p ON p.project_id = t.project_id
            {sessions_join}
            WHERE t.deleted_at IS NULL
            ORDER BY t.updated_at DESC
        "
        );
        if let Ok(mut stmt) = conn.prepare(&sql) {
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                ))
            })?;

            let mut msg_stmt = if has_v1_msgs {
                Some(conn.prepare(
                    "SELECT role, COALESCE(text, ''), created_at
                     FROM projection_thread_messages
                     WHERE thread_id = ?1
                     ORDER BY created_at ASC
                     LIMIT 400",
                )?)
            } else {
                None
            };

            for row in rows.flatten() {
                let (
                    thread_id,
                    title,
                    proj_title,
                    ws_root,
                    wt_path,
                    model,
                    branch,
                    created_at,
                    updated_at,
                ) = row;
                if !seen_ids.insert(thread_id.clone()) {
                    continue;
                }
                let raw_ws = if !ws_root.trim().is_empty() {
                    ws_root.trim()
                } else {
                    wt_path.trim()
                };
                let workspace_path =
                    if raw_ws.is_empty() || is_t3_scratch_workspace(raw_ws, Some(&proj_title)) {
                        None
                    } else {
                        Some(raw_ws.to_string())
                    };
                let mut messages = Vec::new();
                if let Some(ref mut ms) = msg_stmt {
                    if let Ok(mrows) = ms.query_map([&thread_id], |r| {
                        Ok(T3ParsedMessage {
                            role: r.get::<_, String>(0)?,
                            text: r.get::<_, String>(1)?,
                            created_at: r.get::<_, String>(2)?,
                        })
                    }) {
                        for m in mrows.flatten() {
                            if !m.text.trim().is_empty() {
                                messages.push(m);
                            }
                        }
                    }
                }
                let mc = messages.len() as i64;
                out.push(T3ParsedThread {
                    thread_id,
                    title: if title.trim().is_empty() {
                        "T3 Thread".to_string()
                    } else {
                        title.trim().to_string()
                    },
                    workspace_path,
                    model: (!model.trim().is_empty()).then(|| model.trim().to_string()),
                    branch: (!branch.trim().is_empty()).then(|| branch.trim().to_string()),
                    created_at,
                    updated_at,
                    message_count: mc,
                    messages,
                });
            }
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_connection;
    use crate::dto::workflows::UpsertCustomClientRequest;
    use crate::workflows::create_custom_client;
    use tempfile::TempDir;

    #[test]
    fn t3_sqlite_filters_subagents_and_diagnoses_unrecognized_schema_with_dismiss_restore() {
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let conn = open_connection(&data_root.join("hub.db")).unwrap();

        let t3_dir = tmp.path().join("t3_userdata");
        std::fs::create_dir_all(&t3_dir).unwrap();
        let state_db = t3_dir.join("statev2.sqlite");
        {
            let tc = Connection::open(&state_db).unwrap();
            tc.execute_batch(
                "CREATE TABLE projection_projects (
                    project_id TEXT PRIMARY KEY,
                    title TEXT,
                    workspace_root TEXT
                );
                CREATE TABLE orchestration_v2_projection_threads (
                    thread_id TEXT PRIMARY KEY,
                    project_id TEXT,
                    title TEXT,
                    default_provider TEXT,
                    payload_json TEXT,
                    created_at TEXT,
                    updated_at TEXT,
                    deleted_at TEXT
                );
                CREATE TABLE orchestration_v2_projection_messages (
                    message_id TEXT PRIMARY KEY,
                    thread_id TEXT,
                    role TEXT,
                    search_text TEXT,
                    payload_json TEXT,
                    created_at TEXT
                );",
            )
            .unwrap();
            tc.execute(
                "INSERT INTO projection_projects VALUES ('p-app', 'app', '/repo/app')",
                [],
            )
            .unwrap();
            tc.execute(
                "INSERT INTO projection_projects VALUES ('p-scratch', 'No project', '/home/u/.t3/scratch')",
                [],
            )
            .unwrap();
            tc.execute(
                "INSERT INTO orchestration_v2_projection_threads VALUES
                 ('t-main-1', 'p-app', 'Main Thread', 'anthropic', '{}', '2026-12-01T10:00:00Z', '2026-12-01T10:05:00Z', NULL),
                 ('t-sub-1', 'p-app', 'Subagent Thread', 'anthropic', '{\"lineage\":{\"relationshipToParent\":\"subagent\"}}', '2026-12-01T10:01:00Z', '2026-12-01T10:04:00Z', NULL),
                 ('t-side-1', 'p-app', 'SideChat', 'anthropic', '{\"lineage\":{\"sideChat\":1}}', '2026-12-01T10:01:00Z', '2026-12-01T10:04:00Z', NULL),
                 ('t-wf-1', 'p-app', 'WorkflowStep', 'anthropic', '{\"lineage\":{\"workflowStep\":1}}', '2026-12-01T10:01:00Z', '2026-12-01T10:04:00Z', NULL),
                 ('t-del-1', 'p-app', 'Delegated', 'anthropic', '{\"delegatedFrom\":{\"id\":\"t-main-1\"}}', '2026-12-01T10:01:00Z', '2026-12-01T10:04:00Z', NULL),
                 ('t-scratch', 'p-scratch', 'Scratch Thread', 'openai', '{}', '2026-12-01T09:00:00Z', '2026-12-01T09:05:00Z', NULL)",
                [],
            )
            .unwrap();
            tc.execute(
                "INSERT INTO orchestration_v2_projection_messages VALUES ('m1', 't-main-1', 'user', 'Implement feature X', '{\"text\":\"Implement feature X\"}', '2026-12-01T10:00:00Z')",
                [],
            )
            .unwrap();
        }

        let threads = read_t3_threads_from_sqlite(&state_db, true).unwrap();
        assert_eq!(threads.len(), 2);
        let main = threads.iter().find(|t| t.thread_id == "t-main-1").unwrap();
        assert_eq!(main.workspace_path.as_deref(), Some("/repo/app"));
        assert_eq!(main.message_count, 1);
        let scratch = threads.iter().find(|t| t.thread_id == "t-scratch").unwrap();
        assert_eq!(scratch.workspace_path, None);

        // Configure an unrecognized SQLite artifact under an overridden `t3` path
        let weird_dir = tmp.path().join("weird_t3");
        std::fs::create_dir_all(&weird_dir).unwrap();
        let weird_db = weird_dir.join("unknown.sqlite");
        {
            let wc = Connection::open(&weird_db).unwrap();
            wc.execute_batch("CREATE TABLE weird_data (id INT, payload TEXT);")
                .unwrap();
            for i in 0..200 {
                wc.execute(
                    "INSERT INTO weird_data VALUES (?1, ?2)",
                    rusqlite::params![i, "opaque-session-payload-padding-to-exceed-8kb"],
                )
                .unwrap();
            }
        }
        create_custom_client(
            &conn,
            UpsertCustomClientRequest {
                name: "T3 Override".to_string(),
                override_builtin_id: Some("t3".to_string()),
                sessions_dir: Some(weird_dir.to_string_lossy().into()),
                ..Default::default()
            },
        )
        .unwrap();

        let roots = ResolvedClientRoots {
            use_system_defaults: false,
            ..Default::default()
        };
        let diag = compute_client_diagnostics(&conn, &data_root, &roots, &BTreeMap::new());
        let warn = diag
            .warnings
            .iter()
            .find(|w| w.client_id == "t3" && w.code == "UNRECOGNIZED_SESSION_SCHEMA")
            .expect("expected UNRECOGNIZED_SESSION_SCHEMA diagnostic for t3");
        assert!(!warn.dismissed);

        dismiss_client_diagnostic(&conn, "t3", "UNRECOGNIZED_SESSION_SCHEMA").unwrap();
        let diag2 = compute_client_diagnostics(&conn, &data_root, &roots, &BTreeMap::new());
        assert!(
            diag2
                .warnings
                .iter()
                .find(|w| w.client_id == "t3" && w.code == "UNRECOGNIZED_SESSION_SCHEMA")
                .unwrap()
                .dismissed
        );

        restore_client_diagnostic(&conn, "t3", "UNRECOGNIZED_SESSION_SCHEMA").unwrap();
        let diag3 = compute_client_diagnostics(&conn, &data_root, &roots, &BTreeMap::new());
        assert!(
            !diag3
                .warnings
                .iter()
                .find(|w| w.client_id == "t3" && w.code == "UNRECOGNIZED_SESSION_SCHEMA")
                .unwrap()
                .dismissed
        );
    }
}
