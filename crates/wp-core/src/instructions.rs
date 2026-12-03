use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use uuid::Uuid;

use crate::config::{path_or_ancestor_is_non_dir, ResolvedClientRoots};
use crate::dto::common::ClientSource;
use crate::dto::workbench::{
    ClientInstructionDto, InstructionSyncStrategy, InstructionWriteMode,
    InstructionsOverviewResponse, SyncInstructionsRequest, SyncInstructionsResponse,
    UpdateClientInstructionRequest,
};
use crate::error::{WpError, WpResult};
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

pub fn get_instructions_overview(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> WpResult<InstructionsOverviewResponse> {
    let mut clients = Vec::with_capacity(PRIMARY_CLIENTS.len());
    for &cs in &PRIMARY_CLIENTS {
        let spec = instruction_target_spec(data_root, roots, cs)?;
        clients.push(read_client_instruction_dto(&spec)?);
    }
    let shared_prompts = list_prompt_presets(conn)?;
    Ok(InstructionsOverviewResponse {
        clients,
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
    validate_writable_file_target(&spec.path)?;

    let existing_raw = if spec.path.is_file() {
        std::fs::read_to_string(&spec.path)?
    } else {
        String::new()
    };

    let desired = compose_updated_file(&existing_raw, &req.content, req.mode)?;
    enforce_antigravity_cap(&spec.path, &desired)?;

    // 1. Always create a timestamped backup under <data_dir>/backups/instructions/ AND sync_backups
    let _ = create_instruction_snapshot_files(data_root, "write", &[(&spec.client, &spec.path)])?;
    let batch_id = create_backup_batch(
        conn,
        data_root,
        "instruction_write",
        &[BackupTargetSpec {
            client: spec.client.as_str().to_string(),
            target_path: spec.path.clone(),
        }],
    )?;

    if let Err(err) = atomic_write_bytes(&spec.path, desired.as_bytes()) {
        let _ = rollback_partial_batch(conn, &batch_id, 0);
        return Err(err);
    }

    read_client_instruction_dto(&spec)
}

pub fn sync_client_instructions(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: SyncInstructionsRequest,
) -> WpResult<SyncInstructionsResponse> {
    if req.target_clients.is_empty() {
        return Err(WpError::Validation(
            "target_clients must specify at least one client".to_string(),
        ));
    }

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
    } else {
        return Err(WpError::Validation(
            "either source_client or content must be provided".to_string(),
        ));
    };

    if req.strategy != InstructionSyncStrategy::OverwriteFull {
        validate_no_managed_markers(&source_text, "personal instructions")?;
    }

    let mut seen = HashSet::new();
    let mut target_specs: Vec<InstructionTargetSpec> = Vec::new();
    for &tc in &req.target_clients {
        validate_primary_client(tc)?;
        if req.content.is_none() && req.source_client == Some(tc) {
            continue;
        }
        if seen.insert(tc) {
            target_specs.push(instruction_target_spec(data_root, roots, tc)?);
        }
    }

    if target_specs.is_empty() {
        return Ok(SyncInstructionsResponse {
            updated: Vec::new(),
            backup_paths: Vec::new(),
        });
    }

    // Pre-validate & pre-compute all target payloads atomically before touching disk
    let mut prepared: Vec<(InstructionTargetSpec, Vec<u8>)> =
        Vec::with_capacity(target_specs.len());
    for spec in target_specs {
        validate_writable_file_target(&spec.path)?;
        let existing_raw = if spec.path.is_file() {
            std::fs::read_to_string(&spec.path)?
        } else {
            String::new()
        };
        let desired = compose_synced_file(&existing_raw, &source_text, req.strategy)?;
        enforce_antigravity_cap(&spec.path, &desired)?;
        prepared.push((spec, desired.into_bytes()));
    }

    let snap_refs: Vec<(&ClientSource, &PathBuf)> =
        prepared.iter().map(|(s, _)| (&s.client, &s.path)).collect();
    let backup_paths = create_instruction_snapshot_files(data_root, "sync", &snap_refs)?;

    let backup_specs: Vec<BackupTargetSpec> = prepared
        .iter()
        .map(|(s, _)| BackupTargetSpec {
            client: s.client.as_str().to_string(),
            target_path: s.path.clone(),
        })
        .collect();
    let batch_id = create_backup_batch(conn, data_root, "instruction_sync", &backup_specs)?;

    for (written_count, (spec, bytes)) in prepared.iter().enumerate() {
        if let Err(err) = atomic_write_bytes(&spec.path, bytes) {
            let _ = rollback_partial_batch(conn, &batch_id, written_count);
            return Err(err);
        }
    }

    let mut updated = Vec::with_capacity(prepared.len());
    for (spec, _) in &prepared {
        updated.push(read_client_instruction_dto(spec)?);
    }

    Ok(SyncInstructionsResponse {
        updated,
        backup_paths,
    })
}

// --- Parsing & Composition Helpers ---

fn read_client_instruction_dto(spec: &InstructionTargetSpec) -> WpResult<ClientInstructionDto> {
    let file_path = strip_verbatim_prefix(&spec.path);
    if !spec.path.is_file() {
        return Ok(ClientInstructionDto {
            client: spec.client,
            label: spec.label.to_string(),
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

    let raw_bytes = std::fs::read(&spec.path)?;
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

    let updated_at = std::fs::metadata(&spec.path)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339());

    Ok(ClientInstructionDto {
        client: spec.client,
        label: spec.label.to_string(),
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

fn create_instruction_snapshot_files(
    data_root: &Path,
    op: &str,
    targets: &[(&ClientSource, &PathBuf)],
) -> WpResult<Vec<String>> {
    let mut saved = Vec::new();
    let existing: Vec<(&ClientSource, &PathBuf)> = targets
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

    for (idx, (client, path)) in existing.into_iter().enumerate() {
        let bytes = std::fs::read(path)?;
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("INSTRUCTIONS.md");
        let bak_path = dir.join(format!("{idx:02}_{}_{fname}.bak", client.as_str()));
        atomic_write_bytes(&bak_path, &bytes)?;
        saved.push(strip_verbatim_prefix(&bak_path));
    }
    Ok(saved)
}
