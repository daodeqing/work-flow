pub mod backup;
pub mod codex_agents;
pub mod managed_block;
pub mod mcp;
pub mod workflow;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::config::{path_or_ancestor_is_non_dir, ResolvedClientRoots};
use crate::dto::common::ClientSource;
use crate::dto::projects::ProjectDto;
use crate::dto::sync::{
    DriftStatus, SyncApplyRequest, SyncApplyResponse, SyncPreviewRequest, SyncPreviewResponse,
    SyncRollbackRequest, SyncRollbackResponse, SyncTargetPreviewDto,
};
use crate::error::{WpError, WpResult};
use crate::handoffs::{
    list_recent_handoffs, render_latest_handoff_block_for_project, HandoffSyncAdapter,
};
use crate::projects::{canonicalize_best_effort, resolve_project};
use crate::sync::backup::{
    create_backup_batch, rollback_batch, rollback_partial_batch, BackupTargetSpec,
};
use crate::sync::managed_block::{
    enforce_antigravity_cap, is_antigravity_rule_path, is_xdt_managed_marker_file,
    upsert_managed_block, ManagedScope, ANTIGRAVITY_MAX_RULE_BYTES,
};
use crate::workspace::{
    acquire_sync_file_lock, atomic_write_bytes, is_reparse_or_symlink, strip_verbatim_prefix,
};

fn is_protected_xdt_path(path: &Path) -> bool {
    is_xdt_managed_marker_file(path)
        || canonicalize_best_effort(path)
            .as_deref()
            .is_some_and(is_xdt_managed_marker_file)
}

#[derive(Debug, Clone)]
struct SyncTargetSpec {
    target_id: String,
    client: ClientSource,
    target_path: PathBuf,
    scope: ManagedScope,
}

#[derive(Debug, Clone)]
struct EvaluatedTarget {
    preview: SyncTargetPreviewDto,
    target_path: PathBuf,
    desired_bytes: Option<Vec<u8>>,
    integrity_error: Option<String>,
    validation_error: Option<String>,
}

pub fn sync_preview(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    budget_threshold_tokens: usize,
    roots: &ResolvedClientRoots,
    req: SyncPreviewRequest,
) -> WpResult<SyncPreviewResponse> {
    let evaluated = evaluate_targets(
        conn,
        data_root,
        stale_threshold_days,
        budget_threshold_tokens,
        roots,
        req.project_id.as_deref(),
        None,
    )?;
    Ok(SyncPreviewResponse {
        targets: evaluated.into_iter().map(|e| e.preview).collect(),
    })
}

pub fn sync_apply(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    budget_threshold_tokens: usize,
    roots: &ResolvedClientRoots,
    req: SyncApplyRequest,
) -> WpResult<SyncApplyResponse> {
    let _sync_lock = acquire_sync_file_lock(data_root)?;
    let evaluated = evaluate_targets(
        conn,
        data_root,
        stale_threshold_days,
        budget_threshold_tokens,
        roots,
        req.project_id.as_deref(),
        req.target_ids.as_deref(),
    )?;

    // Pre-validate all selected targets before creating backups or writing anything
    for item in &evaluated {
        if let Some(ref val_err) = item.validation_error {
            return Err(WpError::Validation(val_err.clone()));
        }
        match item.preview.drift_status {
            DriftStatus::CorruptedMarker => {
                return Err(WpError::Integrity(
                    item.integrity_error.clone().unwrap_or_else(|| {
                        format!(
                            "corrupted managed block marker in '{}'",
                            item.preview.target_path
                        )
                    }),
                ));
            }
            DriftStatus::SizeExceeded => {
                return Err(WpError::Validation(format!(
                    "Antigravity rule file '{}' exceeds {ANTIGRAVITY_MAX_RULE_BYTES}-byte ceiling ({} bytes)",
                    item.preview.target_path, item.preview.byte_size
                )));
            }
            _ => {}
        }
        if matches!(
            item.preview.drift_status,
            DriftStatus::Drifted | DriftStatus::MissingTarget
        ) {
            if let Some(parent) = item.target_path.parent() {
                if path_or_ancestor_is_non_dir(parent) {
                    return Err(WpError::Validation(format!(
                        "sync target parent '{}' points to an existing non-directory path",
                        parent.display()
                    )));
                }
            }
            if let Ok(smeta) = std::fs::symlink_metadata(&item.target_path) {
                let target_meta = std::fs::metadata(&item.target_path);
                if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
                    return Err(WpError::Validation(format!(
                        "sync target '{}' exists and is a directory",
                        item.target_path.display()
                    )));
                }
                if target_meta.is_err() {
                    return Err(WpError::Validation(format!(
                        "sync target '{}' is a dangling symlink or reparse point",
                        item.target_path.display()
                    )));
                }
                if is_reparse_or_symlink(&smeta) {
                    return Err(WpError::PathSafety(format!(
                        "sync target '{}' cannot be a symlink or reparse point",
                        item.target_path.display()
                    )));
                }
            }
        }
    }

    let pending: Vec<&EvaluatedTarget> = evaluated
        .iter()
        .filter(|e| {
            matches!(
                e.preview.drift_status,
                DriftStatus::Drifted | DriftStatus::MissingTarget
            )
        })
        .collect();

    if pending.is_empty() {
        return Ok(SyncApplyResponse {
            backup_id: String::new(),
            applied_targets: Vec::new(),
        });
    }

    let backup_specs: Vec<BackupTargetSpec> = pending
        .iter()
        .map(|e| BackupTargetSpec {
            client: e.preview.client.as_str().to_string(),
            target_path: e.target_path.clone(),
        })
        .collect();

    let backup_id = create_backup_batch(conn, data_root, "rule_sync", &backup_specs)?;

    let mut applied_targets = Vec::with_capacity(pending.len());
    for (written_count, item) in pending.iter().enumerate() {
        let bytes = match item.desired_bytes.as_deref() {
            Some(b) => b,
            None => {
                let _ = rollback_partial_batch(conn, &backup_id, written_count);
                return Err(WpError::Integrity(
                    "missing desired sync payload".to_string(),
                ));
            }
        };
        if let Err(err) = atomic_write_bytes(&item.target_path, bytes) {
            let _ = rollback_partial_batch(conn, &backup_id, written_count);
            return Err(err);
        }
        applied_targets.push(item.preview.target_path.clone());
    }

    Ok(SyncApplyResponse {
        backup_id,
        applied_targets,
    })
}

pub fn sync_rollback(
    conn: &Connection,
    req: SyncRollbackRequest,
) -> WpResult<SyncRollbackResponse> {
    rollback_batch(conn, Some("rule_sync"), req.backup_id.as_deref())
}

pub fn sync_rollback_locked(
    conn: &Connection,
    data_root: &Path,
    req: SyncRollbackRequest,
) -> WpResult<SyncRollbackResponse> {
    let _sync_lock = acquire_sync_file_lock(data_root)?;
    sync_rollback(conn, req)
}

#[derive(Debug, Clone)]
pub struct ManagedBlockHandoffSyncAdapter {
    data_root: PathBuf,
}

impl ManagedBlockHandoffSyncAdapter {
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        Self {
            data_root: data_root.into(),
        }
    }

    fn prepare_targets(
        project: &ProjectDto,
        rendered_block: &str,
    ) -> WpResult<Vec<(SyncTargetSpec, Vec<u8>)>> {
        let Some(raw_local) = project
            .local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(Vec::new());
        };
        let local_dir = Path::new(raw_local);
        if !local_dir.is_dir() {
            return Ok(Vec::new());
        }

        let capped_block: String = rendered_block
            .lines()
            .take(25)
            .collect::<Vec<_>>()
            .join("\n");

        let specs = project_sync_targets(local_dir);
        let mut prepared: Vec<(SyncTargetSpec, Vec<u8>)> = Vec::new();

        for spec in specs {
            if is_protected_xdt_path(&spec.target_path) {
                continue;
            }
            if let Some(parent) = spec.target_path.parent() {
                if path_or_ancestor_is_non_dir(parent) {
                    return Err(WpError::Validation(format!(
                        "sync target parent '{}' points to an existing non-directory path",
                        parent.display()
                    )));
                }
            }
            let existed = match std::fs::symlink_metadata(&spec.target_path) {
                Ok(smeta) => {
                    let target_meta = std::fs::metadata(&spec.target_path);
                    if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
                        return Err(WpError::Validation(format!(
                            "sync target '{}' exists and is a directory",
                            spec.target_path.display()
                        )));
                    }
                    if target_meta.is_err() {
                        return Err(WpError::Validation(format!(
                            "sync target '{}' is a dangling symlink or reparse point",
                            spec.target_path.display()
                        )));
                    }
                    if is_reparse_or_symlink(&smeta) {
                        return Err(WpError::PathSafety(format!(
                            "sync target '{}' cannot be a symlink or reparse point",
                            spec.target_path.display()
                        )));
                    }
                    true
                }
                Err(err)
                    if err.kind() == std::io::ErrorKind::NotFound
                        || spec
                            .target_path
                            .parent()
                            .is_some_and(path_or_ancestor_is_non_dir) =>
                {
                    false
                }
                Err(err) => return Err(err.into()),
            };
            let current_bytes = if existed {
                Some(std::fs::read(&spec.target_path)?)
            } else {
                None
            };
            let current_text = match &current_bytes {
                Some(b) => String::from_utf8(b.clone()).map_err(|err| {
                    WpError::Integrity(format!(
                        "target '{}' is not valid UTF-8: {err}",
                        spec.target_path.display()
                    ))
                })?,
                None => String::new(),
            };
            let desired = upsert_managed_block(&current_text, spec.scope, &capped_block)?;
            enforce_antigravity_cap(&spec.target_path, &desired)?;
            if let Some(canon) = canonicalize_best_effort(&spec.target_path) {
                enforce_antigravity_cap(&canon, &desired)?;
            }
            let desired_bytes = desired.into_bytes();
            let changed = current_bytes.as_deref() != Some(desired_bytes.as_slice());
            if changed {
                prepared.push((spec, desired_bytes));
            }
        }

        Ok(prepared)
    }
}

impl HandoffSyncAdapter for ManagedBlockHandoffSyncAdapter {
    fn validate_project_handoff(&self, project: &ProjectDto, rendered_block: &str) -> WpResult<()> {
        Self::prepare_targets(project, rendered_block).map(|_| ())
    }

    fn sync_project_handoff(
        &self,
        project: &ProjectDto,
        rendered_block: &str,
    ) -> WpResult<Vec<String>> {
        let _sync_lock = acquire_sync_file_lock(&self.data_root)?;
        let prepared = Self::prepare_targets(project, rendered_block)?;
        if prepared.is_empty() {
            return Ok(Vec::new());
        }

        let db_path = self.data_root.join("hub.db");
        let conn = Connection::open(&db_path)?;
        conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON;")?;

        let backup_specs: Vec<BackupTargetSpec> = prepared
            .iter()
            .map(|(spec, _)| BackupTargetSpec {
                client: spec.client.as_str().to_string(),
                target_path: spec.target_path.clone(),
            })
            .collect();
        let batch_id = create_backup_batch(&conn, &self.data_root, "handoff_sync", &backup_specs)?;

        let mut synced_paths = Vec::with_capacity(prepared.len());
        for (written_count, (spec, bytes)) in prepared.iter().enumerate() {
            if let Err(err) = atomic_write_bytes(&spec.target_path, bytes) {
                let _ = rollback_partial_batch(&conn, &batch_id, written_count);
                return Err(err);
            }
            synced_paths.push(strip_verbatim_prefix(&spec.target_path));
        }

        Ok(synced_paths)
    }
}

fn evaluate_targets(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    budget_threshold_tokens: usize,
    roots: &ResolvedClientRoots,
    project_id: Option<&str>,
    filter_target_ids: Option<&[String]>,
) -> WpResult<Vec<EvaluatedTarget>> {
    let (specs, managed_body, enabled_presets) = match project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => {
            let ssot_path = data_root.join("ssot").join("global_rules.md");
            let body = if ssot_path.exists() {
                std::fs::read_to_string(&ssot_path)?
            } else {
                String::new()
            };
            let presets = crate::prompts::list_enabled_prompt_presets_ordered(conn)?;
            (global_sync_targets(data_root, roots), body, presets)
        }
        Some(pid) => {
            let project = resolve_project(conn, stale_threshold_days, pid)?;
            let Some(local_raw) = project
                .local_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(Vec::new());
            };
            let local_dir = Path::new(local_raw);
            let recent = list_recent_handoffs(conn, &project.id, 1)?;
            let body = if let Some(h) = recent.first() {
                render_latest_handoff_block_for_project(
                    data_root,
                    &project,
                    h,
                    budget_threshold_tokens,
                )?
            } else {
                format!(
                    "## Latest Handoff Summary\n\n- Project: {} (`{}`)\n- Status: `{}`\n- Next Action: {}",
                    project.name,
                    project.slug,
                    project.status.as_str(),
                    project.next_action.as_deref().unwrap_or("(none)")
                )
            };
            (project_sync_targets(local_dir), body, Vec::new())
        }
    };

    let filter_set: Option<HashSet<&str>> =
        filter_target_ids.map(|ids| ids.iter().map(String::as_str).collect());

    let mut out = Vec::new();
    for spec in specs {
        if let Some(ref set) = filter_set {
            if !set.contains(spec.target_id.as_str()) {
                continue;
            }
        }
        if is_protected_xdt_path(&spec.target_path) {
            continue;
        }
        let target_body = if spec.scope == ManagedScope::GlobalRules && !enabled_presets.is_empty()
        {
            crate::prompts::render_global_body_for_client(
                &managed_body,
                &enabled_presets,
                spec.client,
            )
        } else {
            managed_body.clone()
        };
        out.push(evaluate_single_target(&spec, &target_body)?);
    }

    Ok(out)
}

fn evaluate_single_target(spec: &SyncTargetSpec, managed_body: &str) -> WpResult<EvaluatedTarget> {
    let target_display = strip_verbatim_prefix(&spec.target_path);

    let mut existed = false;
    let current_bytes = match std::fs::symlink_metadata(&spec.target_path) {
        Ok(smeta) => {
            let target_meta = std::fs::metadata(&spec.target_path);
            if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
                let msg = format!(
                    "sync target '{}' exists and is a directory",
                    spec.target_path.display()
                );
                return Ok(EvaluatedTarget {
                    preview: SyncTargetPreviewDto {
                        target_id: spec.target_id.clone(),
                        client: spec.client,
                        target_path: target_display,
                        drift_status: DriftStatus::CorruptedMarker,
                        unified_diff: msg.clone(),
                        byte_size: 0,
                        exceeds_limit: false,
                    },
                    target_path: spec.target_path.clone(),
                    desired_bytes: None,
                    integrity_error: None,
                    validation_error: Some(msg),
                });
            }
            if target_meta.is_err() {
                let msg = format!(
                    "sync target '{}' is a dangling symlink or reparse point",
                    spec.target_path.display()
                );
                return Ok(EvaluatedTarget {
                    preview: SyncTargetPreviewDto {
                        target_id: spec.target_id.clone(),
                        client: spec.client,
                        target_path: target_display,
                        drift_status: DriftStatus::CorruptedMarker,
                        unified_diff: msg.clone(),
                        byte_size: 0,
                        exceeds_limit: false,
                    },
                    target_path: spec.target_path.clone(),
                    desired_bytes: None,
                    integrity_error: None,
                    validation_error: Some(msg),
                });
            }
            if is_reparse_or_symlink(&smeta) {
                return Err(WpError::PathSafety(format!(
                    "sync target '{}' cannot be a symlink or reparse point",
                    spec.target_path.display()
                )));
            }
            existed = true;
            Some(std::fs::read(&spec.target_path)?)
        }
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                || spec
                    .target_path
                    .parent()
                    .is_some_and(path_or_ancestor_is_non_dir) =>
        {
            None
        }
        Err(err) => return Err(err.into()),
    };

    let current_text = match &current_bytes {
        Some(b) => match String::from_utf8(b.clone()) {
            Ok(s) => s,
            Err(err) => {
                let msg = format!("file is not valid UTF-8: {err}");
                return Ok(EvaluatedTarget {
                    preview: SyncTargetPreviewDto {
                        target_id: spec.target_id.clone(),
                        client: spec.client,
                        target_path: target_display,
                        drift_status: DriftStatus::CorruptedMarker,
                        unified_diff: msg.clone(),
                        byte_size: b.len(),
                        exceeds_limit: false,
                    },
                    target_path: spec.target_path.clone(),
                    desired_bytes: None,
                    integrity_error: Some(msg),
                    validation_error: None,
                });
            }
        },
        None => String::new(),
    };

    match upsert_managed_block(&current_text, spec.scope, managed_body) {
        Err(WpError::Validation(msg)) => Err(WpError::Validation(msg)),
        Err(err) => {
            let msg = err.to_string();
            Ok(EvaluatedTarget {
                preview: SyncTargetPreviewDto {
                    target_id: spec.target_id.clone(),
                    client: spec.client,
                    target_path: target_display,
                    drift_status: DriftStatus::CorruptedMarker,
                    unified_diff: msg.clone(),
                    byte_size: current_bytes.as_ref().map_or(0, Vec::len),
                    exceeds_limit: false,
                },
                target_path: spec.target_path.clone(),
                desired_bytes: None,
                integrity_error: Some(msg),
                validation_error: None,
            })
        }
        Ok(desired) => {
            let byte_size = desired.len();
            let exceeds_limit = (is_antigravity_rule_path(&spec.target_path)
                || canonicalize_best_effort(&spec.target_path)
                    .as_deref()
                    .is_some_and(is_antigravity_rule_path))
                && byte_size > ANTIGRAVITY_MAX_RULE_BYTES;

            let diff_str = if existed && current_text == desired {
                String::new()
            } else {
                similar::TextDiff::from_lines(&current_text, &desired)
                    .unified_diff()
                    .context_radius(3)
                    .header(
                        &format!("a/{}", spec.target_id),
                        &format!("b/{}", spec.target_id),
                    )
                    .to_string()
            };

            let drift_status = if exceeds_limit {
                DriftStatus::SizeExceeded
            } else if !existed {
                DriftStatus::MissingTarget
            } else if current_text == desired {
                DriftStatus::InSync
            } else {
                DriftStatus::Drifted
            };

            Ok(EvaluatedTarget {
                preview: SyncTargetPreviewDto {
                    target_id: spec.target_id.clone(),
                    client: spec.client,
                    target_path: target_display,
                    drift_status,
                    unified_diff: diff_str,
                    byte_size,
                    exceeds_limit,
                },
                target_path: spec.target_path.clone(),
                desired_bytes: Some(desired.into_bytes()),
                integrity_error: None,
                validation_error: None,
            })
        }
    }
}

fn global_sync_targets(data_root: &Path, roots: &ResolvedClientRoots) -> Vec<SyncTargetSpec> {
    let mut specs = Vec::new();
    if let Some(ref g) = roots.gemini_root {
        specs.push(SyncTargetSpec {
            target_id: "antigravity_global".to_string(),
            client: ClientSource::Antigravity,
            target_path: g.join("GEMINI.md"),
            scope: ManagedScope::GlobalRules,
        });
    }
    if let Some(ref c) = roots.codex_home {
        specs.push(SyncTargetSpec {
            target_id: "codex_global".to_string(),
            client: ClientSource::Codex,
            target_path: c.join("AGENTS.md"),
            scope: ManagedScope::GlobalRules,
        });
    }
    if let Some(ref cl) = roots.claude_home {
        specs.push(SyncTargetSpec {
            target_id: "claude_global".to_string(),
            client: ClientSource::Claude,
            target_path: cl.join("CLAUDE.md"),
            scope: ManagedScope::GlobalRules,
        });
    }
    if let Some(ref c) = roots.cindy_home {
        specs.push(SyncTargetSpec {
            target_id: "cindy_global".to_string(),
            client: ClientSource::Cindy,
            target_path: c.join("AGENTS.md"),
            scope: ManagedScope::GlobalRules,
        });
    }
    if let Some(ref cg) = roots.cindy_global_home {
        specs.push(SyncTargetSpec {
            target_id: "cindy_global_shared".to_string(),
            client: ClientSource::Cindy,
            target_path: cg.join("AGENTS.md"),
            scope: ManagedScope::GlobalRules,
        });
    }
    let effective_t3_dir = roots.t3_export_dir.clone().or_else(|| {
        if roots.use_system_defaults {
            Some(data_root.join("exports").join("t3"))
        } else {
            None
        }
    });
    if let Some(ref t3) = effective_t3_dir {
        specs.push(SyncTargetSpec {
            target_id: "t3_global".to_string(),
            client: ClientSource::T3,
            target_path: t3.join("work-platform-rules.md"),
            scope: ManagedScope::GlobalRules,
        });
    }
    specs
}

pub(crate) fn project_sync_target_paths(local_dir: &Path) -> Vec<PathBuf> {
    project_sync_targets(local_dir)
        .into_iter()
        .map(|s| s.target_path)
        .collect()
}

fn project_sync_targets(local_dir: &Path) -> Vec<SyncTargetSpec> {
    vec![
        SyncTargetSpec {
            target_id: "project_codex".to_string(),
            client: ClientSource::Codex,
            target_path: local_dir.join("AGENTS.md"),
            scope: ManagedScope::ProjectHandoff,
        },
        SyncTargetSpec {
            target_id: "project_antigravity_gemini".to_string(),
            client: ClientSource::Antigravity,
            target_path: local_dir.join("GEMINI.md"),
            scope: ManagedScope::ProjectHandoff,
        },
        SyncTargetSpec {
            target_id: "project_antigravity_rules".to_string(),
            client: ClientSource::Antigravity,
            target_path: local_dir
                .join(".agent")
                .join("rules")
                .join("work-platform.md"),
            scope: ManagedScope::ProjectHandoff,
        },
    ]
}
