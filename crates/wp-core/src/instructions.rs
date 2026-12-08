use std::collections::HashSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use uuid::Uuid;
use walkdir::WalkDir;

use crate::config::{path_or_ancestor_is_non_dir, ResolvedClientRoots};
use crate::dto::common::{ClientSource, ProjectStatus};
use crate::dto::projects::ProjectDto;
use crate::dto::workbench::{
    ClientInstructionDto, DeleteProjectAgentFileRequest, DeleteProjectAgentFileResponse,
    ExtraClientInstructionDto, InstructionSyncStrategy, InstructionWriteMode,
    InstructionsOverviewResponse, ProjectAgentFileDto, ProjectAgentGroupDto,
    ProjectAgentsOverviewResponse, SyncInstructionsRequest, SyncInstructionsResponse,
    UpdateClientInstructionRequest, UpdateProjectAgentFileRequest,
};
use crate::error::{WpError, WpResult};
use crate::instruction_audit::contains_secret_like_token;
use crate::projects::{list_projects, resolve_project};
use crate::prompts::list_prompt_presets;
use crate::skill_workbench::{effective_t3_root, validate_primary_client, PRIMARY_CLIENTS};
use crate::sync::backup::{create_backup_batch, rollback_partial_batch, BackupTargetSpec};
use crate::sync::managed_block::{
    enforce_antigravity_cap, upsert_managed_block, validate_no_managed_markers, ManagedScope,
};
use crate::workspace::{atomic_write_bytes, strip_verbatim_prefix};

struct InstructionTargetSpec {
    client: ClientSource,
    label: &'static str,
    path: PathBuf,
}

fn instruction_target_spec(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    client: ClientSource,
) -> WpResult<InstructionTargetSpec> {
    validate_primary_client(client)?;
    let isolated_base = data_root.join("isolated_clients");
    let spec = match client {
        ClientSource::Antigravity => InstructionTargetSpec {
            client,
            label: "Antigravity (GEMINI.md)",
            path: roots
                .gemini_root
                .clone()
                .unwrap_or_else(|| isolated_base.join(".gemini"))
                .join("GEMINI.md"),
        },
        ClientSource::Codex => InstructionTargetSpec {
            client,
            label: "ChatGPT / Codex (AGENTS.md)",
            path: roots
                .codex_home
                .clone()
                .unwrap_or_else(|| isolated_base.join(".codex"))
                .join("AGENTS.md"),
        },
        ClientSource::Claude => InstructionTargetSpec {
            client,
            label: "Claude (CLAUDE.md)",
            path: roots
                .claude_home
                .clone()
                .unwrap_or_else(|| isolated_base.join(".claude"))
                .join("CLAUDE.md"),
        },
        ClientSource::T3 => InstructionTargetSpec {
            client,
            label: "T3 (T3_INSTRUCTIONS.md)",
            path: effective_t3_root(data_root, roots).join("T3_INSTRUCTIONS.md"),
        },
        _ => unreachable!(),
    };
    Ok(spec)
}

struct ExtraInstructionTargetSpec {
    client_id: String,
    label: String,
    path: PathBuf,
}

enum InstructionTarget {
    Primary(InstructionTargetSpec),
    Extra(ExtraInstructionTargetSpec),
}

impl InstructionTarget {
    fn client_id(&self) -> &str {
        match self {
            Self::Primary(s) => s.client.as_str(),
            Self::Extra(s) => &s.client_id,
        }
    }

    fn path(&self) -> &PathBuf {
        match self {
            Self::Primary(s) => &s.path,
            Self::Extra(s) => &s.path,
        }
    }
}

fn resolve_extra_instruction_targets(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    primary_specs: &[InstructionTargetSpec],
) -> Vec<ExtraInstructionTargetSpec> {
    let primary_path_keys: HashSet<String> = primary_specs
        .iter()
        .map(|s| crate::projects::normalize_path_key(&strip_verbatim_prefix(&s.path)))
        .collect();
    let adapters =
        crate::client_registry::resolve_all_client_adapters(Some(conn), data_root, roots);
    let mut extras = Vec::new();
    for adapter in adapters {
        if adapter.is_primary || !adapter.detected {
            continue;
        }
        let Some(ref rpath) = adapter.rule_file_path else {
            continue;
        };
        let key = crate::projects::normalize_path_key(&strip_verbatim_prefix(rpath));
        if primary_path_keys.contains(&key) {
            continue;
        }
        let fname = rpath
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("AGENTS.md");
        extras.push(ExtraInstructionTargetSpec {
            client_id: adapter.id,
            label: format!("{} ({fname})", adapter.name),
            path: rpath.clone(),
        });
    }
    extras
}

fn find_extra_instruction_target(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    client_id: &str,
) -> WpResult<ExtraInstructionTargetSpec> {
    let lower = crate::client_registry::normalize_builtin_alias(client_id);
    let adapters =
        crate::client_registry::resolve_all_client_adapters(Some(conn), data_root, roots);
    let adapter = adapters
        .into_iter()
        .find(|a| !a.is_primary && a.id.eq_ignore_ascii_case(&lower))
        .ok_or_else(|| {
            WpError::Validation(format!("unsupported instruction client '{client_id}'"))
        })?;
    let rpath = adapter.rule_file_path.ok_or_else(|| {
        WpError::Validation(format!(
            "client '{}' has no rule file path configured",
            adapter.name
        ))
    })?;
    let fname = rpath
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("AGENTS.md");
    Ok(ExtraInstructionTargetSpec {
        client_id: adapter.id,
        label: format!("{} ({fname})", adapter.name),
        path: rpath,
    })
}

pub fn get_instructions_overview(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> WpResult<InstructionsOverviewResponse> {
    let mut primary_specs = Vec::with_capacity(PRIMARY_CLIENTS.len());
    let mut clients = Vec::with_capacity(PRIMARY_CLIENTS.len());
    for &cs in &PRIMARY_CLIENTS {
        let spec = instruction_target_spec(data_root, roots, cs)?;
        clients.push(read_client_instruction_dto(&spec)?);
        primary_specs.push(spec);
    }
    let extra_specs = resolve_extra_instruction_targets(conn, data_root, roots, &primary_specs);
    let mut extra_clients = Vec::with_capacity(extra_specs.len());
    for espec in &extra_specs {
        extra_clients.push(read_extra_instruction_dto(espec)?);
    }
    let shared_prompts = list_prompt_presets(conn)?;
    Ok(InstructionsOverviewResponse {
        clients,
        extra_clients,
        shared_prompts,
    })
}

pub fn update_client_instruction(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    client: ClientSource,
    req: UpdateClientInstructionRequest,
) -> WpResult<ClientInstructionDto> {
    let spec = instruction_target_spec(data_root, roots, client)?;
    write_instruction_with_backup(conn, data_root, spec.client.as_str(), &spec.path, &req)?;
    read_client_instruction_dto(&spec)
}

pub fn update_extra_client_instruction(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    client_id: &str,
    req: UpdateClientInstructionRequest,
) -> WpResult<ExtraClientInstructionDto> {
    let spec = find_extra_instruction_target(conn, data_root, roots, client_id)?;
    write_instruction_with_backup(conn, data_root, &spec.client_id, &spec.path, &req)?;
    read_extra_instruction_dto(&spec)
}

fn write_instruction_with_backup(
    conn: &Connection,
    data_root: &Path,
    client_id: &str,
    path: &Path,
    req: &UpdateClientInstructionRequest,
) -> WpResult<()> {
    validate_writable_file_target(path)?;

    let existing_raw = if path.is_file() {
        std::fs::read_to_string(path)?
    } else {
        String::new()
    };

    let desired = compose_updated_file(&existing_raw, &req.content, req.mode)?;
    enforce_antigravity_cap(path, &desired)?;

    let _ = create_instruction_snapshot_files_labeled(data_root, "write", &[(client_id, path)])?;
    let batch_id = create_backup_batch(
        conn,
        data_root,
        "instruction_write",
        &[BackupTargetSpec {
            client: client_id.to_string(),
            target_path: path.to_path_buf(),
        }],
    )?;

    if let Err(err) = atomic_write_bytes(path, desired.as_bytes()) {
        let _ = rollback_partial_batch(conn, &batch_id, 0);
        return Err(err);
    }

    Ok(())
}

pub fn sync_client_instructions(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: SyncInstructionsRequest,
) -> WpResult<SyncInstructionsResponse> {
    if req.target_clients.is_empty() && req.extra_target_clients.is_empty() {
        return Err(WpError::Validation(
            "target_clients must specify at least one client".to_string(),
        ));
    }

    let source_extra_clean = req
        .source_extra_client
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    let source_text = if let Some(ref explicit_content) = req.content {
        explicit_content.clone()
    } else if let Some(sc) = req.source_client {
        let src_spec = instruction_target_spec(data_root, roots, sc)?;
        let src_dto = read_client_instruction_dto(&src_spec)?;
        if !src_dto.exists {
            return Err(WpError::NotFound(format!(
                "source client '{}' instruction file does not exist yet",
                sc.as_str()
            )));
        }
        if req.strategy == InstructionSyncStrategy::OverwriteFull && src_dto.user_content.is_empty()
        {
            src_dto.raw_content
        } else {
            src_dto.user_content
        }
    } else if let Some(ref extra_src) = source_extra_clean {
        let src_spec = find_extra_instruction_target(conn, data_root, roots, extra_src)?;
        let src_dto = read_extra_instruction_dto(&src_spec)?;
        if !src_dto.exists {
            return Err(WpError::NotFound(format!(
                "source client '{}' instruction file does not exist yet",
                extra_src
            )));
        }
        if req.strategy == InstructionSyncStrategy::OverwriteFull && src_dto.user_content.is_empty()
        {
            src_dto.raw_content
        } else {
            src_dto.user_content
        }
    } else {
        return Err(WpError::Validation(
            "either source_client or content must be provided".to_string(),
        ));
    };

    if req.strategy != InstructionSyncStrategy::OverwriteFull {
        validate_no_managed_markers(&source_text, "personal instructions")?;
    }

    let mut seen_primary = HashSet::new();
    let mut seen_extra = HashSet::new();
    let mut target_specs: Vec<InstructionTarget> = Vec::new();
    for &tc in &req.target_clients {
        validate_primary_client(tc)?;
        if req.content.is_none() && req.source_client == Some(tc) {
            continue;
        }
        if seen_primary.insert(tc) {
            target_specs.push(InstructionTarget::Primary(instruction_target_spec(
                data_root, roots, tc,
            )?));
        }
    }
    for raw_extra in &req.extra_target_clients {
        let norm = crate::client_registry::normalize_builtin_alias(raw_extra);
        if norm.is_empty() {
            continue;
        }
        if req.content.is_none() && source_extra_clean.as_deref() == Some(norm.as_str()) {
            continue;
        }
        if seen_extra.insert(norm.clone()) {
            target_specs.push(InstructionTarget::Extra(find_extra_instruction_target(
                conn, data_root, roots, &norm,
            )?));
        }
    }

    if target_specs.is_empty() {
        return Ok(SyncInstructionsResponse {
            updated: Vec::new(),
            extra_updated: Vec::new(),
            backup_paths: Vec::new(),
        });
    }

    // Pre-validate & pre-compute all target payloads atomically before touching disk
    let mut prepared: Vec<(InstructionTarget, Vec<u8>)> = Vec::with_capacity(target_specs.len());
    for target in target_specs {
        validate_writable_file_target(target.path())?;
        let existing_raw = if target.path().is_file() {
            std::fs::read_to_string(target.path())?
        } else {
            String::new()
        };
        let desired = compose_synced_file(&existing_raw, &source_text, req.strategy)?;
        enforce_antigravity_cap(target.path(), &desired)?;
        prepared.push((target, desired.into_bytes()));
    }

    let snap_refs: Vec<(&str, &Path)> = prepared
        .iter()
        .map(|(t, _)| (t.client_id(), t.path().as_path()))
        .collect();
    let backup_paths = create_instruction_snapshot_files_labeled(data_root, "sync", &snap_refs)?;

    let backup_specs: Vec<BackupTargetSpec> = prepared
        .iter()
        .map(|(t, _)| BackupTargetSpec {
            client: t.client_id().to_string(),
            target_path: t.path().clone(),
        })
        .collect();
    let batch_id = create_backup_batch(conn, data_root, "instruction_sync", &backup_specs)?;

    for (written_count, (target, bytes)) in prepared.iter().enumerate() {
        if let Err(err) = atomic_write_bytes(target.path(), bytes) {
            let _ = rollback_partial_batch(conn, &batch_id, written_count);
            return Err(err);
        }
    }

    let mut updated = Vec::new();
    let mut extra_updated = Vec::new();
    for (target, _) in &prepared {
        match target {
            InstructionTarget::Primary(spec) => updated.push(read_client_instruction_dto(spec)?),
            InstructionTarget::Extra(spec) => extra_updated.push(read_extra_instruction_dto(spec)?),
        }
    }

    Ok(SyncInstructionsResponse {
        updated,
        extra_updated,
        backup_paths,
    })
}

// --- Parsing & Composition Helpers ---

struct ParsedInstructionFile {
    file_path: String,
    exists: bool,
    raw_content: String,
    user_content: String,
    managed_content: Option<String>,
    char_count: usize,
    line_count: usize,
    updated_at: Option<String>,
}

fn read_parsed_instruction_file(path: &Path) -> WpResult<ParsedInstructionFile> {
    let file_path = strip_verbatim_prefix(path);
    if !path.is_file() {
        return Ok(ParsedInstructionFile {
            file_path,
            exists: false,
            raw_content: String::new(),
            user_content: String::new(),
            managed_content: None,
            char_count: 0,
            line_count: 0,
            updated_at: None,
        });
    }

    let raw_bytes = std::fs::read(path)?;
    let raw_lossy = String::from_utf8_lossy(&raw_bytes).into_owned();
    let raw_content = raw_lossy
        .strip_prefix('\u{feff}')
        .unwrap_or(&raw_lossy)
        .to_string();

    let (user_content, managed_content, _) = split_instruction_sections(&raw_content);
    let meaningful = if !user_content.is_empty() {
        user_content.as_str()
    } else if let Some(ref mc) = managed_content {
        mc.as_str()
    } else {
        ""
    };
    let char_count = meaningful.chars().count();
    let line_count = if meaningful.is_empty() {
        0
    } else {
        meaningful.lines().count()
    };

    let updated_at = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339());

    Ok(ParsedInstructionFile {
        file_path,
        exists: true,
        raw_content,
        user_content,
        managed_content,
        char_count,
        line_count,
        updated_at,
    })
}

fn read_client_instruction_dto(spec: &InstructionTargetSpec) -> WpResult<ClientInstructionDto> {
    let parsed = read_parsed_instruction_file(&spec.path)?;
    Ok(ClientInstructionDto {
        client: spec.client,
        label: spec.label.to_string(),
        file_path: parsed.file_path,
        exists: parsed.exists,
        raw_content: parsed.raw_content,
        user_content: parsed.user_content,
        managed_content: parsed.managed_content,
        char_count: parsed.char_count,
        line_count: parsed.line_count,
        updated_at: parsed.updated_at,
    })
}

fn read_extra_instruction_dto(
    spec: &ExtraInstructionTargetSpec,
) -> WpResult<ExtraClientInstructionDto> {
    let parsed = read_parsed_instruction_file(&spec.path)?;
    Ok(ExtraClientInstructionDto {
        client: spec.client_id.clone(),
        label: spec.label.clone(),
        file_path: parsed.file_path,
        exists: parsed.exists,
        raw_content: parsed.raw_content,
        user_content: parsed.user_content,
        managed_content: parsed.managed_content,
        char_count: parsed.char_count,
        line_count: parsed.line_count,
        updated_at: parsed.updated_at,
    })
}

/// Splits an instruction file into:
/// 1) `user_content` (clean handwritten personal instructions outside managed markers)
/// 2) `managed_content` (`Some(...)` only when managed block contains real non-boilerplate rules)
/// 3) `preserved_blocks` (list of `(ManagedScope, inner_body)` for non-boilerplate blocks)
pub fn split_instruction_sections(
    raw: &str,
) -> (String, Option<String>, Vec<(ManagedScope, String)>) {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();

    let mut user_lines: Vec<&str> = Vec::new();
    let mut non_empty_blocks: Vec<(ManagedScope, String)> = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.starts_with("<!-- WORK_PLATFORM:MANAGED:START") {
            let scope = extract_scope_lenient(trimmed).unwrap_or(ManagedScope::GlobalRules);
            if let Some(end_offset) = lines[i + 1..]
                .iter()
                .position(|l| l.trim().starts_with("<!-- WORK_PLATFORM:MANAGED:END"))
            {
                let end_idx = i + 1 + end_offset;
                let inner = lines[i + 1..end_idx].join("\n");
                if !is_empty_managed_boilerplate(&inner) {
                    non_empty_blocks.push((scope, inner.trim().to_string()));
                }
                i = end_idx + 1;
                continue;
            }
        }
        user_lines.push(lines[i]);
        i += 1;
    }

    while user_lines.first().is_some_and(|l| l.trim().is_empty()) {
        user_lines.remove(0);
    }
    while user_lines.last().is_some_and(|l| l.trim().is_empty()) {
        user_lines.pop();
    }

    let user_content = user_lines.join("\n");
    let managed_content = if non_empty_blocks.is_empty() {
        None
    } else {
        Some(
            non_empty_blocks
                .iter()
                .map(|(_, body)| body.as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    };

    (user_content, managed_content, non_empty_blocks)
}

fn extract_scope_lenient(marker: &str) -> Option<ManagedScope> {
    let pos = marker.find("scope=\"")?;
    let rest = &marker[pos + "scope=\"".len()..];
    let end = rest.find('"')?;
    ManagedScope::from_attr(&rest[..end])
}

pub fn is_empty_managed_boilerplate(inner: &str) -> bool {
    for line in inner.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.eq_ignore_ascii_case("# Global Rules (SSOT)") {
            continue;
        }
        if t.starts_with("<!--") && t.ends_with("-->") {
            continue;
        }
        return false;
    }
    true
}

fn compose_updated_file(
    existing_raw: &str,
    new_content: &str,
    mode: InstructionWriteMode,
) -> WpResult<String> {
    match mode {
        InstructionWriteMode::Full => Ok(normalize_trailing_newline(new_content)),
        InstructionWriteMode::UserPreserveManaged => {
            validate_no_managed_markers(new_content, "personal instructions")?;
            let (_, _, preserved_blocks) = split_instruction_sections(existing_raw);
            let mut base = normalize_trailing_newline(new_content.trim());
            for (scope, body) in preserved_blocks {
                base = upsert_managed_block(&base, scope, &body)?;
            }
            Ok(base)
        }
    }
}

fn compose_synced_file(
    existing_target_raw: &str,
    source_text: &str,
    strategy: InstructionSyncStrategy,
) -> WpResult<String> {
    match strategy {
        InstructionSyncStrategy::OverwriteFull => Ok(normalize_trailing_newline(source_text)),
        InstructionSyncStrategy::ReplaceUserSection => compose_updated_file(
            existing_target_raw,
            source_text,
            InstructionWriteMode::UserPreserveManaged,
        ),
        InstructionSyncStrategy::Append => {
            let (existing_user, _, preserved_blocks) =
                split_instruction_sections(existing_target_raw);
            let src_trimmed = source_text.trim();
            let combined_user = if existing_user.trim().is_empty() {
                src_trimmed.to_string()
            } else if src_trimmed.is_empty() || existing_user.contains(src_trimmed) {
                existing_user
            } else {
                format!("{}\n\n{}", existing_user.trim_end(), src_trimmed)
            };
            let mut base = normalize_trailing_newline(&combined_user);
            for (scope, body) in preserved_blocks {
                base = upsert_managed_block(&base, scope, &body)?;
            }
            Ok(base)
        }
    }
}

fn normalize_trailing_newline(s: &str) -> String {
    let clean = s.replace("\r\n", "\n");
    let trimmed_end = clean.trim_end_matches('\n');
    if trimmed_end.is_empty() {
        String::new()
    } else {
        format!("{trimmed_end}\n")
    }
}

fn validate_writable_file_target(target_path: &Path) -> WpResult<()> {
    if let Some(parent) = target_path.parent() {
        if path_or_ancestor_is_non_dir(parent) {
            return Err(WpError::Validation(format!(
                "instruction file parent '{}' points to a non-directory path",
                parent.display()
            )));
        }
    }
    if let Ok(smeta) = std::fs::symlink_metadata(target_path) {
        let target_meta = std::fs::metadata(target_path);
        if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
            return Err(WpError::Validation(format!(
                "instruction target '{}' exists and is a directory",
                target_path.display()
            )));
        }
    }
    Ok(())
}

fn create_instruction_snapshot_files_labeled(
    data_root: &Path,
    op: &str,
    targets: &[(&str, &Path)],
) -> WpResult<Vec<String>> {
    let mut saved = Vec::new();
    let existing: Vec<(&str, &Path)> = targets
        .iter()
        .copied()
        .filter(|(_, p)| p.is_file())
        .collect();
    if existing.is_empty() {
        return Ok(saved);
    }

    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let short_id = &Uuid::new_v4().to_string()[..8];
    let dir = data_root
        .join("backups")
        .join("instructions")
        .join(format!("{stamp}_{op}_{short_id}"));
    std::fs::create_dir_all(&dir)?;

    for (idx, (client_id, path)) in existing.into_iter().enumerate() {
        let bytes = std::fs::read(path)?;
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("INSTRUCTIONS.md");
        let bak_path = dir.join(format!("{idx:02}_{client_id}_{fname}.bak"));
        atomic_write_bytes(&bak_path, &bytes)?;
        saved.push(strip_verbatim_prefix(&bak_path));
    }
    Ok(saved)
}

// --- Project-Level Agent Instruction Files (AGENTS.md / CLAUDE.md / GEMINI.md) ---

const ALLOWED_PROJECT_AGENT_FILENAMES: [&str; 4] =
    ["AGENTS.md", "AGENTS.override.md", "CLAUDE.md", "GEMINI.md"];
const MAX_PROJECT_AGENT_SCAN_DEPTH: usize = 4;
const MAX_PROJECT_AGENT_READ_BYTES: u64 = 256 * 1024;
const MAX_PROJECT_AGENT_WRITE_BYTES: usize = 512 * 1024;
const PROJECT_AGENT_IGNORED_DIRS: [&str; 20] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".cache",
    "vendor",
    ".worktrees",
    ".turbo",
    ".idea",
    ".vscode",
    "stage",
    "staging",
    "out",
    "artifacts",
    "release",
];

#[derive(Default)]
struct GitignoreDirRules {
    ignored_names: Vec<String>,
    ignored_prefixes: Vec<String>,
    unignored_names: Vec<String>,
    unignored_prefixes: Vec<String>,
}

fn load_gitignore_dir_rules(root: &Path) -> GitignoreDirRules {
    let mut rules = GitignoreDirRules::default();
    let gitignore_path = root.join(".gitignore");
    let Ok(meta) = std::fs::metadata(&gitignore_path) else {
        return rules;
    };
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return rules;
    }
    let Ok(raw) = std::fs::read_to_string(&gitignore_path) else {
        return rules;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (negated, pat_raw) = if let Some(rest) = trimmed.strip_prefix('!') {
            (true, rest.trim())
        } else {
            (false, trimmed)
        };
        let normalized = pat_raw
            .trim_start_matches("./")
            .trim_matches('/')
            .replace('\\', "/");
        if normalized.is_empty() {
            continue;
        }
        let anchored_or_nested = pat_raw.starts_with('/') || normalized.contains('/');
        if negated {
            if anchored_or_nested {
                rules.unignored_prefixes.push(normalized);
            } else {
                rules.unignored_names.push(normalized);
            }
        } else if anchored_or_nested {
            rules.ignored_prefixes.push(normalized);
        } else {
            rules.ignored_names.push(normalized);
        }
    }
    rules
}

fn matches_simple_pattern(value: &str, pattern: &str) -> bool {
    if value.eq_ignore_ascii_case(pattern) {
        return true;
    }
    if let Some((prefix, suffix)) = pattern.split_once('*') {
        if !suffix.contains('*') {
            let v_low = value.to_ascii_lowercase();
            let p_low = prefix.to_ascii_lowercase();
            let s_low = suffix.to_ascii_lowercase();
            return v_low.starts_with(&p_low)
                && v_low.ends_with(&s_low)
                && v_low.len() >= p_low.len() + s_low.len();
        }
    }
    false
}

fn is_dir_ignored_by_gitignore(root: &Path, dir_path: &Path, rules: &GitignoreDirRules) -> bool {
    let Ok(rel) = dir_path.strip_prefix(root) else {
        return false;
    };
    let rel_norm = rel.to_string_lossy().replace('\\', "/");
    let basename = dir_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if rules
        .unignored_prefixes
        .iter()
        .any(|p| matches_simple_pattern(&rel_norm, p))
        || rules
            .unignored_names
            .iter()
            .any(|p| matches_simple_pattern(basename, p))
    {
        return false;
    }
    rules
        .ignored_prefixes
        .iter()
        .any(|p| matches_simple_pattern(&rel_norm, p))
        || rules
            .ignored_names
            .iter()
            .any(|p| matches_simple_pattern(basename, p))
}

fn classify_agent_file_kind(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if lower.starts_with("claude") {
        "claude"
    } else if lower.starts_with("gemini") {
        "gemini"
    } else {
        "agents"
    }
}

fn is_allowed_agent_filename(file_name: &str) -> bool {
    ALLOWED_PROJECT_AGENT_FILENAMES
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(file_name))
}

fn resolve_safe_project_agent_path(
    project_root: &Path,
    raw_relative: &str,
) -> WpResult<(String, PathBuf, String)> {
    let normalized = raw_relative
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_string();
    if normalized.is_empty() {
        return Err(WpError::Validation(
            "relative_path cannot be empty".to_string(),
        ));
    }

    let mut clean_parts: Vec<String> = Vec::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy().to_string();
                if s.is_empty() {
                    return Err(WpError::PathSafety(
                        "relative_path contains empty segment".to_string(),
                    ));
                }
                clean_parts.push(s);
            }
            _ => {
                return Err(WpError::PathSafety(format!(
                    "relative_path '{raw_relative}' cannot contain parent traversal or root components"
                )));
            }
        }
    }

    let Some(file_name) = clean_parts.last().cloned() else {
        return Err(WpError::Validation(
            "relative_path must specify a filename".to_string(),
        ));
    };
    if !is_allowed_agent_filename(&file_name) {
        return Err(WpError::Validation(format!(
            "unsupported agent filename '{file_name}' (allowed: AGENTS.md, AGENTS.override.md, CLAUDE.md, GEMINI.md)"
        )));
    }
    if clean_parts.len() > MAX_PROJECT_AGENT_SCAN_DEPTH {
        return Err(WpError::Validation(format!(
            "relative_path nesting depth exceeds maximum of {MAX_PROJECT_AGENT_SCAN_DEPTH}"
        )));
    }

    let canon_root = std::fs::canonicalize(project_root).map_err(|err| {
        WpError::NotFound(format!(
            "project local_path '{}' is not accessible: {err}",
            project_root.display()
        ))
    })?;
    if !canon_root.is_dir() {
        return Err(WpError::Validation(format!(
            "project local_path '{}' is not a directory",
            project_root.display()
        )));
    }

    let mut target = canon_root.clone();
    for seg in &clean_parts {
        target.push(seg);
    }

    // Verify nearest existing parent stays strictly inside canon_root (prevents symlink escape).
    if let Some(parent) = target.parent() {
        if path_or_ancestor_is_non_dir(parent) {
            return Err(WpError::Validation(format!(
                "target parent '{}' points to a non-directory path",
                parent.display()
            )));
        }
        let mut cursor = parent;
        while !cursor.exists() {
            let Some(next) = cursor.parent() else {
                break;
            };
            cursor = next;
        }
        let canon_ancestor = std::fs::canonicalize(cursor).map_err(|err| {
            WpError::PathSafety(format!("failed to verify parent path safety: {err}"))
        })?;
        if !canon_ancestor.starts_with(&canon_root) {
            return Err(WpError::PathSafety(format!(
                "target path '{raw_relative}' escapes project root"
            )));
        }
    }

    if let Ok(smeta) = std::fs::symlink_metadata(&target) {
        if smeta.is_dir() {
            return Err(WpError::Validation(format!(
                "target '{}' exists and is a directory",
                target.display()
            )));
        }
        if smeta.file_type().is_symlink() {
            let canon_target = std::fs::canonicalize(&target).map_err(|err| {
                WpError::PathSafety(format!("symlink target cannot be resolved: {err}"))
            })?;
            if !canon_target.starts_with(&canon_root) {
                return Err(WpError::PathSafety(format!(
                    "symlink '{}' escapes project root",
                    target.display()
                )));
            }
        }
    }

    Ok((clean_parts.join("/"), target, file_name))
}

fn read_project_agent_file_dto(
    project: &ProjectDto,
    relative_path: String,
    target_path: &Path,
    file_name: String,
) -> WpResult<ProjectAgentFileDto> {
    let file_path = strip_verbatim_prefix(target_path);
    let kind = classify_agent_file_kind(&file_name).to_string();

    if !target_path.is_file() {
        return Ok(ProjectAgentFileDto {
            project_id: project.id.clone(),
            project_name: project.name.clone(),
            project_slug: project.slug.clone(),
            relative_path,
            file_path,
            file_name,
            kind,
            exists: false,
            content: String::new(),
            char_count: 0,
            line_count: 0,
            byte_count: 0,
            estimated_tokens: 0,
            warnings: Vec::new(),
            updated_at: None,
        });
    }

    let meta = std::fs::metadata(target_path)?;
    let byte_count = meta.len() as usize;
    let file = std::fs::File::open(target_path)?;
    let mut raw_bytes = Vec::with_capacity(byte_count.min(MAX_PROJECT_AGENT_READ_BYTES as usize));
    file.take(MAX_PROJECT_AGENT_READ_BYTES)
        .read_to_end(&mut raw_bytes)?;
    let raw_lossy = String::from_utf8_lossy(&raw_bytes).into_owned();
    let content = raw_lossy
        .strip_prefix('\u{feff}')
        .unwrap_or(&raw_lossy)
        .to_string();

    let char_count = content.chars().count();
    let line_count = if content.is_empty() {
        0
    } else {
        content.lines().count()
    };
    let estimated_tokens = (byte_count as u64).div_ceil(4);

    let mut warnings = Vec::new();
    if content.trim().is_empty() {
        warnings.push("File is empty".to_string());
    }
    if byte_count > crate::sync::managed_block::ANTIGRAVITY_MAX_RULE_BYTES && kind == "gemini" {
        warnings.push(format!("GEMINI.md ({byte_count} bytes) exceeds 24KB cap"));
    } else if byte_count > 18_000 {
        warnings.push(format!(
            "Large instruction file ({byte_count} bytes); consider splitting or slimming"
        ));
    }
    if contains_secret_like_token(&content) {
        warnings.push("Possible credential or token literal detected".to_string());
    }

    let updated_at = meta
        .modified()
        .ok()
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339());

    Ok(ProjectAgentFileDto {
        project_id: project.id.clone(),
        project_name: project.name.clone(),
        project_slug: project.slug.clone(),
        relative_path,
        file_path,
        file_name,
        kind,
        exists: true,
        content,
        char_count,
        line_count,
        byte_count,
        estimated_tokens,
        warnings,
        updated_at,
    })
}

fn create_project_agent_backup_file(
    data_root: &Path,
    op: &str,
    project_slug: &str,
    relative_path: &str,
    target_path: &Path,
) -> WpResult<Option<String>> {
    if !target_path.is_file() {
        return Ok(None);
    }
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let short_id = &Uuid::new_v4().to_string()[..8];
    let safe_rel = relative_path.replace(['/', '\\'], "__");
    let dir = data_root
        .join("backups")
        .join("project_agents")
        .join(format!("{stamp}_{op}_{project_slug}_{short_id}"));
    std::fs::create_dir_all(&dir)?;
    let bak_path = dir.join(format!("{safe_rel}.bak"));
    let bytes = std::fs::read(target_path)?;
    atomic_write_bytes(&bak_path, &bytes)?;
    Ok(Some(strip_verbatim_prefix(&bak_path)))
}

pub fn list_project_agent_files(
    conn: &Connection,
    stale_threshold_days: u32,
) -> WpResult<ProjectAgentsOverviewResponse> {
    let projects = list_projects(conn, stale_threshold_days, Default::default())?;
    let mut groups: Vec<ProjectAgentGroupDto> = Vec::new();
    let mut total_files = 0usize;
    let mut total_tokens = 0u64;

    for project in projects {
        if project.status == ProjectStatus::Archived {
            continue;
        }
        let local_root = project
            .local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let exists_on_disk = local_root.as_ref().is_some_and(|p| p.is_dir());

        let mut files: Vec<ProjectAgentFileDto> = Vec::new();
        if let Some(ref root) = local_root {
            if exists_on_disk {
                let gitignore_rules = load_gitignore_dir_rules(root);
                let walker = WalkDir::new(root)
                    .max_depth(MAX_PROJECT_AGENT_SCAN_DEPTH)
                    .follow_links(false)
                    .into_iter()
                    .filter_entry(|entry| {
                        if entry.depth() == 0 {
                            return true;
                        }
                        if entry.file_type().is_dir() {
                            let name = entry.file_name().to_string_lossy();
                            if PROJECT_AGENT_IGNORED_DIRS
                                .iter()
                                .any(|ignored| ignored.eq_ignore_ascii_case(&name))
                            {
                                return false;
                            }
                            return !is_dir_ignored_by_gitignore(
                                root,
                                entry.path(),
                                &gitignore_rules,
                            );
                        }
                        true
                    });

                for entry in walker.flatten() {
                    if !entry.file_type().is_file() {
                        continue;
                    }
                    let fname = entry.file_name().to_string_lossy().to_string();
                    if !is_allowed_agent_filename(&fname) {
                        continue;
                    }
                    let Ok(rel) = entry.path().strip_prefix(root) else {
                        continue;
                    };
                    let rel_str = rel
                        .to_string_lossy()
                        .replace('\\', "/")
                        .trim_start_matches('/')
                        .to_string();
                    if let Ok(dto) =
                        read_project_agent_file_dto(&project, rel_str, entry.path(), fname)
                    {
                        total_tokens += dto.estimated_tokens;
                        files.push(dto);
                    }
                }

                // Sort root-level files first, then alphabetically by relative_path
                files.sort_by(|a, b| {
                    let da = a.relative_path.matches('/').count();
                    let db = b.relative_path.matches('/').count();
                    da.cmp(&db)
                        .then_with(|| a.relative_path.cmp(&b.relative_path))
                });
            }
        }

        total_files += files.len();
        groups.push(ProjectAgentGroupDto {
            project_id: project.id,
            project_name: project.name,
            project_slug: project.slug,
            local_path: project.local_path,
            github_repo: project.github_repo,
            exists_on_disk,
            files,
        });
    }

    // Projects with existing files first, then local projects, then remote-only, alphabetically
    groups.sort_by(|a, b| {
        b.files
            .len()
            .cmp(&a.files.len())
            .then_with(|| b.exists_on_disk.cmp(&a.exists_on_disk))
            .then_with(|| {
                a.project_name
                    .to_lowercase()
                    .cmp(&b.project_name.to_lowercase())
            })
    });

    Ok(ProjectAgentsOverviewResponse {
        projects: groups,
        total_files,
        total_tokens,
    })
}

pub fn update_project_agent_file(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    req: UpdateProjectAgentFileRequest,
) -> WpResult<ProjectAgentFileDto> {
    let project = resolve_project(conn, stale_threshold_days, &req.project_id)?;
    let Some(ref lp) = project.local_path else {
        return Err(WpError::Validation(format!(
            "project '{}' is remote-only and has no local_path",
            project.name
        )));
    };
    let root = Path::new(lp.trim());
    let (clean_rel, target_path, file_name) =
        resolve_safe_project_agent_path(root, &req.relative_path)?;

    let desired = normalize_trailing_newline(&req.content);
    if desired.len() > MAX_PROJECT_AGENT_WRITE_BYTES {
        return Err(WpError::Validation(format!(
            "agent instruction file exceeds maximum size of {}KB",
            MAX_PROJECT_AGENT_WRITE_BYTES / 1024
        )));
    }

    if let Some(parent) = target_path.parent() {
        if !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let _ = create_project_agent_backup_file(
        data_root,
        "write",
        &project.slug,
        &clean_rel,
        &target_path,
    )?;
    let batch_id = create_backup_batch(
        conn,
        data_root,
        "project_agent_write",
        &[BackupTargetSpec {
            client: format!("project:{}", project.slug),
            target_path: target_path.clone(),
        }],
    )?;

    if let Err(err) = atomic_write_bytes(&target_path, desired.as_bytes()) {
        let _ = rollback_partial_batch(conn, &batch_id, 0);
        return Err(err);
    }

    read_project_agent_file_dto(&project, clean_rel, &target_path, file_name)
}

pub fn delete_project_agent_file(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    req: DeleteProjectAgentFileRequest,
) -> WpResult<DeleteProjectAgentFileResponse> {
    let project = resolve_project(conn, stale_threshold_days, &req.project_id)?;
    let Some(ref lp) = project.local_path else {
        return Err(WpError::Validation(format!(
            "project '{}' is remote-only and has no local_path",
            project.name
        )));
    };
    let root = Path::new(lp.trim());
    let (clean_rel, target_path, _) = resolve_safe_project_agent_path(root, &req.relative_path)?;

    if !target_path.is_file() {
        return Err(WpError::NotFound(format!(
            "project agent file '{}' does not exist",
            clean_rel
        )));
    }

    let backup_path = create_project_agent_backup_file(
        data_root,
        "delete",
        &project.slug,
        &clean_rel,
        &target_path,
    )?;
    let _ = create_backup_batch(
        conn,
        data_root,
        "project_agent_delete",
        &[BackupTargetSpec {
            client: format!("project:{}", project.slug),
            target_path: target_path.clone(),
        }],
    )?;

    std::fs::remove_file(&target_path)?;

    Ok(DeleteProjectAgentFileResponse {
        project_id: project.id,
        relative_path: clean_rel,
        deleted_path: strip_verbatim_prefix(&target_path),
        backup_path,
    })
}

#[cfg(test)]
mod project_agent_tests {
    use super::*;
    use crate::db::open_connection;
    use crate::dto::projects::CreateProjectRequest;
    use crate::projects::create_project;
    use tempfile::TempDir;

    #[test]
    fn scans_writes_backs_up_and_deletes_project_agent_files_safely() {
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let repo_root = tmp.path().join("my-repo");
        std::fs::create_dir_all(repo_root.join("engine")).unwrap();
        std::fs::create_dir_all(repo_root.join("node_modules/pkg")).unwrap();
        std::fs::write(repo_root.join("AGENTS.md"), "# Root Agent\nUse Rust.\n").unwrap();
        std::fs::write(repo_root.join("engine/AGENTS.md"), "# Engine Agent\n").unwrap();
        // Should be ignored inside node_modules
        std::fs::write(repo_root.join("node_modules/pkg/AGENTS.md"), "ignored").unwrap();

        let conn = open_connection(&data_root.join("hub.db")).unwrap();
        let proj = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "my-repo".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: None,
                local_path: Some(repo_root.to_string_lossy().into_owned()),
                quick_commands: vec![],
            },
        )
        .unwrap();

        let overview = list_project_agent_files(&conn, 7).unwrap();
        assert_eq!(overview.total_files, 2);
        assert_eq!(overview.projects.len(), 1);
        assert_eq!(overview.projects[0].files[0].relative_path, "AGENTS.md");
        assert_eq!(
            overview.projects[0].files[1].relative_path,
            "engine/AGENTS.md"
        );

        // Create new nested CLAUDE.md
        let created = update_project_agent_file(
            &conn,
            &data_root,
            7,
            UpdateProjectAgentFileRequest {
                project_id: proj.id.clone(),
                relative_path: "ui/CLAUDE.md".to_string(),
                content: "# UI Rules\nKeep components pure.".to_string(),
            },
        )
        .unwrap();
        assert_eq!(created.relative_path, "ui/CLAUDE.md");
        assert_eq!(created.kind, "claude");
        assert!(repo_root.join("ui/CLAUDE.md").is_file());

        // Path traversal & non-whitelist filename must be rejected
        assert!(update_project_agent_file(
            &conn,
            &data_root,
            7,
            UpdateProjectAgentFileRequest {
                project_id: proj.id.clone(),
                relative_path: "../AGENTS.md".to_string(),
                content: "bad".to_string(),
            },
        )
        .is_err());
        assert!(update_project_agent_file(
            &conn,
            &data_root,
            7,
            UpdateProjectAgentFileRequest {
                project_id: proj.id.clone(),
                relative_path: "README.md".to_string(),
                content: "bad".to_string(),
            },
        )
        .is_err());

        // Safe delete with automatic backup
        let deleted = delete_project_agent_file(
            &conn,
            &data_root,
            7,
            DeleteProjectAgentFileRequest {
                project_id: proj.id.clone(),
                relative_path: "ui/CLAUDE.md".to_string(),
            },
        )
        .unwrap();
        assert!(!repo_root.join("ui/CLAUDE.md").exists());
        let bak = deleted.backup_path.expect("backup path must be created");
        assert!(Path::new(&bak).is_file());
    }

    #[test]
    fn list_project_agent_files_skips_stage_and_gitignore_dirs() {
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let repo_root = tmp.path().join("repo-ignore");
        std::fs::create_dir_all(repo_root.join("src")).unwrap();
        std::fs::create_dir_all(repo_root.join("stage/release-0.8.20")).unwrap();
        std::fs::create_dir_all(repo_root.join("vendor_gen/sub")).unwrap();
        std::fs::write(repo_root.join(".gitignore"), "vendor_gen/\n").unwrap();
        std::fs::write(repo_root.join("AGENTS.md"), "# Root").unwrap();
        std::fs::write(repo_root.join("src/AGENTS.md"), "# Src").unwrap();
        std::fs::write(repo_root.join("stage/release-0.8.20/AGENTS.md"), "# Staged").unwrap();
        std::fs::write(repo_root.join("vendor_gen/sub/AGENTS.md"), "# Ignored").unwrap();

        let conn = open_connection(&data_root.join("hub.db")).unwrap();
        create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "repo-ignore".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: None,
                local_path: Some(repo_root.to_string_lossy().into_owned()),
                quick_commands: vec![],
            },
        )
        .unwrap();

        let overview = list_project_agent_files(&conn, 7).unwrap();
        let rels: Vec<&str> = overview.projects[0]
            .files
            .iter()
            .map(|f| f.relative_path.as_str())
            .collect();
        assert_eq!(rels, vec!["AGENTS.md", "src/AGENTS.md"]);
    }
}
