use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};

use crate::config::{path_or_ancestor_is_non_dir, system_home_dir, ResolvedClientRoots};
use crate::dto::intelligence::{
    SyncWfSkillRouterRequest, SyncWfSkillRouterResponse, WfSkillClientStatusDto,
    WfSkillRouterStatusResponse,
};
use crate::dto::sync::{SyncRollbackRequest, SyncRollbackResponse};
use crate::dto::workflows::{
    ClearAllWorkflowsResponse, SyncWorkflowClientResultDto, SyncWorkflowRequest,
    SyncWorkflowResponse, WorkflowConfig,
};
use crate::error::{WpError, WpResult};
use crate::projects::{canonicalize_best_effort, get_project_by_id, normalize_path_key};
use crate::skill_routing::MANAGED_COMMAND_MARKER;
use crate::skill_workbench::effective_t3_root;
use crate::sync::backup::{
    create_backup_batch, rollback_batch_with_id, rollback_partial_batch, BackupTargetSpec,
};
use crate::sync::codex_agents::{
    codex_subagent_role_name, codex_workflow_role_prefix, remove_managed_codex_agent_roles,
    render_codex_config_with_agents, CodexAgentRoleRegistration,
};
use crate::sync::managed_block::{
    enforce_antigravity_cap, is_antigravity_rule_path, is_xdt_managed_marker_file,
    remove_managed_block, upsert_managed_block, validate_no_managed_markers, ManagedScope,
    ANTIGRAVITY_MAX_RULE_BYTES,
};
use crate::sync::mcp::{
    is_mcp_registered_in_file, render_json_mcp_config, render_opencode_mcp_config,
    render_toml_mcp_config, resolve_default_mcp_command,
};
use crate::workflows::{get_custom_client, get_workflow, list_custom_clients, list_workflows};
use crate::workspace::{
    acquire_sync_file_lock, atomic_write_bytes, is_reparse_or_symlink, strip_verbatim_prefix,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleSyncFormat {
    MarkdownManaged,
    DedicatedFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkflowMcpFormat {
    Json,
    Toml,
    OpenCodeJson,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlashCommandFormat {
    SkillMarkdown,
    ClaudeCommandMarkdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetWriteKind {
    Rule(RuleSyncFormat),
    Mcp(WorkflowMcpFormat),
    SlashCommand(SlashCommandFormat),
    NativeAgent,
}

struct ClaimedTarget {
    client_id: String,
    kind: TargetWriteKind,
    desired_bytes: Vec<u8>,
}

fn is_protected_xdt_path(path: &Path) -> bool {
    is_xdt_managed_marker_file(path)
        || canonicalize_best_effort(path)
            .as_deref()
            .is_some_and(is_xdt_managed_marker_file)
}

fn is_antigravity_rule_or_canon(path: &Path) -> bool {
    is_antigravity_rule_path(path)
        || canonicalize_best_effort(path)
            .as_deref()
            .is_some_and(is_antigravity_rule_path)
}

fn claim_target_write(
    claimed: &mut HashMap<String, ClaimedTarget>,
    all_writes: &mut Vec<PreparedFileWrite>,
    client_id: &str,
    target_path: PathBuf,
    kind: TargetWriteKind,
    desired_bytes: Vec<u8>,
    changed: bool,
) -> WpResult<()> {
    let key = normalize_path_key(&strip_verbatim_prefix(&target_path));
    if let Some(prev) = claimed.get(&key) {
        if prev.kind != kind || prev.desired_bytes != desired_bytes {
            return Err(WpError::Conflict(format!(
                "workflow sync target '{}' conflicts between client '{}' and '{}'",
                strip_verbatim_prefix(&target_path),
                prev.client_id,
                client_id
            )));
        }
        return Ok(());
    }
    claimed.insert(
        key,
        ClaimedTarget {
            client_id: client_id.to_string(),
            kind,
            desired_bytes: desired_bytes.clone(),
        },
    );
    if changed {
        all_writes.push(PreparedFileWrite {
            client_id: client_id.to_string(),
            target_path,
            new_bytes: desired_bytes,
            changed,
        });
    }
    Ok(())
}

struct RuleTargetSpec {
    target_path: PathBuf,
    format: RuleSyncFormat,
}

struct McpTargetSpec {
    target_path: PathBuf,
    format: WorkflowMcpFormat,
    codex_agents_sync: Option<(String, Vec<CodexAgentRoleRegistration>, bool)>,
}

struct SlashCommandTargetSpec {
    command_name: String,
    target_path: PathBuf,
    format: SlashCommandFormat,
    content: String,
}

struct NativeAgentTargetSpec {
    target_path: PathBuf,
    content: String,
}

struct PreparedFileWrite {
    client_id: String,
    target_path: PathBuf,
    new_bytes: Vec<u8>,
    changed: bool,
}

pub fn sync_workflow(
    conn: &Connection,
    data_root: &Path,
    stale_days: u32,
    roots: &ResolvedClientRoots,
    workflow_id: &str,
    req: SyncWorkflowRequest,
) -> WpResult<SyncWorkflowResponse> {
    let wf = get_workflow(conn, workflow_id)?;
    let mut client_ids = Vec::new();
    let mut seen_clients = HashSet::new();
    for raw in &req.client_ids {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen_clients.insert(key) {
            client_ids.push(trimmed.to_string());
        }
    }
    if client_ids.is_empty() {
        client_ids.push(wf.planner.client_id.clone());
    }

    let _sync_lock = if !req.dry_run {
        Some(acquire_sync_file_lock(data_root)?)
    } else {
        None
    };
    let mut all_workflows = list_workflows(conn, None)?;
    // Use a stable ordering independent of `updated_at` so syncing one workflow
    // (which bumps its `updated_at`) never churns `/workflow` table rows or `slash_commands`.
    all_workflows.sort_by(|a, b| {
        b.is_builtin
            .cmp(&a.is_builtin)
            .then_with(|| a.created_at.cmp(&b.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    let project_slug_map = resolve_workflow_project_slugs(conn, stale_days, &all_workflows);

    let bound_project_paths = resolve_bound_project_paths(conn, stale_days, &wf);
    let managed_body = render_workflow_rules_body(&wf, &bound_project_paths);
    validate_no_managed_markers(&managed_body, "workflow rules")?;

    let register_mcp = req.register_mcp.unwrap_or(true);
    let command = req
        .command_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(resolve_default_mcp_command);
    let args = vec!["--data-dir".to_string(), strip_verbatim_prefix(data_root)];

    let mut client_results = Vec::with_capacity(client_ids.len());
    let mut all_writes: Vec<PreparedFileWrite> = Vec::new();
    let mut claimed_targets: HashMap<String, ClaimedTarget> = HashMap::new();

    for client_id in &client_ids {
        let (rule_specs, mcp_spec, slash_specs, native_agent_specs) = resolve_client_targets(
            conn,
            data_root,
            roots,
            client_id,
            &wf,
            &bound_project_paths,
            &all_workflows,
            &project_slug_map,
            register_mcp,
            &command,
        )?;

        let mut rule_target_paths = Vec::new();
        let mut unified_diffs = Vec::new();
        let mut byte_sizes = Vec::new();
        let mut client_exceeds_limit = false;
        let mut client_changed = false;

        for spec in rule_specs {
            validate_writable_target(&spec.target_path, "workflow rule")?;
            let current_bytes = read_existing_bytes(&spec.target_path)?;
            let current_text = match &current_bytes {
                Some(b) => String::from_utf8(b.clone()).map_err(|err| {
                    WpError::Integrity(format!(
                        "workflow rule target '{}' is not valid UTF-8: {err}",
                        spec.target_path.display()
                    ))
                })?,
                None => String::new(),
            };

            let desired = match spec.format {
                RuleSyncFormat::MarkdownManaged => {
                    upsert_managed_block(&current_text, ManagedScope::WorkflowRules, &managed_body)?
                }
                RuleSyncFormat::DedicatedFile => {
                    format!("# Work Flow: {}\n\n{}\n", wf.name, managed_body.trim())
                }
            };

            let byte_size = desired.len();
            let exceeds = is_antigravity_rule_or_canon(&spec.target_path)
                && byte_size > ANTIGRAVITY_MAX_RULE_BYTES;
            if exceeds {
                client_exceeds_limit = true;
                if !req.dry_run {
                    enforce_antigravity_cap(&spec.target_path, &desired)?;
                    if let Some(canon) = canonicalize_best_effort(&spec.target_path) {
                        enforce_antigravity_cap(&canon, &desired)?;
                    }
                }
            }

            let target_display = strip_verbatim_prefix(&spec.target_path);
            let diff = if current_bytes.is_some() && current_text == desired {
                String::new()
            } else {
                similar::TextDiff::from_lines(&current_text, &desired)
                    .unified_diff()
                    .context_radius(3)
                    .header(&format!("a/{client_id}"), &format!("b/{client_id}"))
                    .to_string()
            };

            let desired_bytes = desired.into_bytes();
            let changed = current_bytes.as_deref() != Some(desired_bytes.as_slice());
            if changed {
                client_changed = true;
            }

            rule_target_paths.push(target_display);
            unified_diffs.push(diff);
            byte_sizes.push(byte_size);

            claim_target_write(
                &mut claimed_targets,
                &mut all_writes,
                client_id,
                spec.target_path,
                TargetWriteKind::Rule(spec.format),
                desired_bytes,
                changed,
            )?;
        }

        let mut slash_commands = Vec::with_capacity(slash_specs.len());
        for spec in slash_specs {
            validate_writable_target(&spec.target_path, "workflow slash command")?;
            let existing_bytes = read_existing_bytes(&spec.target_path)?;
            let desired_bytes = spec.content.into_bytes();
            let changed = existing_bytes.as_deref() != Some(desired_bytes.as_slice());
            if changed {
                client_changed = true;
            }
            slash_commands.push(spec.command_name);
            claim_target_write(
                &mut claimed_targets,
                &mut all_writes,
                client_id,
                spec.target_path,
                TargetWriteKind::SlashCommand(spec.format),
                desired_bytes,
                changed,
            )?;
        }

        let mut native_agent_paths = Vec::with_capacity(native_agent_specs.len());
        for spec in native_agent_specs {
            validate_writable_target(&spec.target_path, "workflow native agent")?;
            let existing_bytes = read_existing_bytes(&spec.target_path)?;
            let desired_bytes = spec.content.into_bytes();
            let changed = existing_bytes.as_deref() != Some(desired_bytes.as_slice());
            if changed {
                client_changed = true;
            }
            native_agent_paths.push(strip_verbatim_prefix(&spec.target_path));
            claim_target_write(
                &mut claimed_targets,
                &mut all_writes,
                client_id,
                spec.target_path,
                TargetWriteKind::NativeAgent,
                desired_bytes,
                changed,
            )?;
        }

        let (mcp_target_path, mcp_status) = if let Some(mcp) = mcp_spec {
            validate_writable_target(&mcp.target_path, "MCP config")?;
            let existing_bytes = read_existing_bytes(&mcp.target_path)?;
            let mut mcp_actually_registered = true;
            let rendered = if let Some((wf_prefix, roles, reg_mcp)) = mcp.codex_agents_sync {
                mcp_actually_registered = reg_mcp;
                render_codex_config_with_agents(
                    existing_bytes.as_deref(),
                    reg_mcp,
                    &command,
                    &args,
                    &wf_prefix,
                    &roles,
                )?
            } else {
                match mcp.format {
                    WorkflowMcpFormat::Json => {
                        render_json_mcp_config(existing_bytes.as_deref(), &command, &args)?
                    }
                    WorkflowMcpFormat::Toml => {
                        render_toml_mcp_config(existing_bytes.as_deref(), &command, &args)?
                    }
                    WorkflowMcpFormat::OpenCodeJson => {
                        render_opencode_mcp_config(existing_bytes.as_deref(), &command, &args)?
                    }
                }
            };
            let new_bytes = rendered.into_bytes();
            let changed = existing_bytes.as_deref() != Some(new_bytes.as_slice());
            if changed {
                client_changed = true;
            }
            claim_target_write(
                &mut claimed_targets,
                &mut all_writes,
                client_id,
                mcp.target_path.clone(),
                TargetWriteKind::Mcp(mcp.format),
                new_bytes,
                changed,
            )?;
            (
                Some(strip_verbatim_prefix(&mcp.target_path)),
                Some(if !mcp_actually_registered {
                    "skipped".to_string()
                } else if req.dry_run {
                    if changed {
                        "preview".to_string()
                    } else {
                        "unchanged".to_string()
                    }
                } else if changed {
                    "applied".to_string()
                } else {
                    "unchanged".to_string()
                }),
            )
        } else {
            (None, Some("not_configured".to_string()))
        };

        let status = if client_exceeds_limit {
            "size_exceeded".to_string()
        } else if req.dry_run {
            if client_changed {
                "preview".to_string()
            } else {
                "unchanged".to_string()
            }
        } else if client_changed {
            "applied".to_string()
        } else {
            "unchanged".to_string()
        };

        client_results.push(SyncWorkflowClientResultDto {
            client_id: client_id.clone(),
            rule_target_paths,
            native_agent_paths,
            mcp_target_path,
            mcp_status,
            status,
            unified_diffs,
            byte_sizes,
            exceeds_limit: client_exceeds_limit,
            slash_commands,
        });
    }

    if req.dry_run {
        return Ok(SyncWorkflowResponse {
            workflow_id: wf.id,
            dry_run: true,
            backup_id: String::new(),
            applied_files: Vec::new(),
            clients: client_results,
            synced_clients: wf.synced_clients,
        });
    }

    let pending: Vec<&PreparedFileWrite> = all_writes.iter().filter(|w| w.changed).collect();
    let mut backup_id = String::new();
    let mut applied_files = Vec::new();

    if !pending.is_empty() {
        let backup_specs: Vec<BackupTargetSpec> = pending
            .iter()
            .map(|w| BackupTargetSpec {
                client: w.client_id.clone(),
                target_path: w.target_path.clone(),
            })
            .collect();
        backup_id = create_backup_batch(conn, data_root, "workflow_sync", &backup_specs)?;

        for (written_count, item) in pending.iter().enumerate() {
            if let Err(err) = atomic_write_bytes(&item.target_path, &item.new_bytes) {
                let _ = rollback_partial_batch(conn, &backup_id, written_count);
                return Err(err);
            }
            applied_files.push(strip_verbatim_prefix(&item.target_path));
        }
    }

    if let Err(err) = crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;") {
        if !pending.is_empty() {
            let _ = rollback_partial_batch(conn, &backup_id, pending.len());
        }
        return Err(err);
    }
    let update_res = (|| -> WpResult<Vec<String>> {
        let fresh_json: String = conn.query_row(
            "SELECT synced_clients_json FROM workflows WHERE id = ?1",
            [&wf.id],
            |r| r.get(0),
        )?;
        let mut merged_clients: Vec<String> = serde_json::from_str(&fresh_json).unwrap_or_default();
        let mut existing_set: HashSet<String> = merged_clients
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        for cid in &client_ids {
            if existing_set.insert(cid.to_ascii_lowercase()) {
                merged_clients.push(cid.clone());
            }
        }
        let synced_json = serde_json::to_string(&merged_clients)?;
        let batch_clients_json = serde_json::to_string(&client_ids)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE workflows SET synced_clients_json = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![synced_json, now, wf.id],
        )?;
        if !backup_id.is_empty() {
            conn.execute(
                "INSERT INTO workflow_sync_batches (
                    batch_id, workflow_id, previous_synced_clients_json, batch_clients_json, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![backup_id, wf.id, fresh_json, batch_clients_json, now],
            )?;
        }
        Ok(merged_clients)
    })();
    let merged_clients = match update_res {
        Ok(clients) => {
            if let Err(err) = conn.execute_batch("COMMIT;") {
                let _ = conn.execute_batch("ROLLBACK;");
                if !pending.is_empty() {
                    let _ = rollback_partial_batch(conn, &backup_id, pending.len());
                }
                return Err(err.into());
            }
            clients
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            if !pending.is_empty() {
                let _ = rollback_partial_batch(conn, &backup_id, pending.len());
            }
            return Err(err);
        }
    };

    Ok(SyncWorkflowResponse {
        workflow_id: wf.id,
        dry_run: false,
        backup_id,
        applied_files,
        clients: client_results,
        synced_clients: merged_clients,
    })
}

fn reconcile_synced_clients_on_rollback(
    conn: &Connection,
    batch_id: &str,
) -> WpResult<Option<String>> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT workflow_id, batch_clients_json
             FROM workflow_sync_batches
             WHERE batch_id = ?1",
            [batch_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;

    let Some((wf_id, batch_json)) = row else {
        return Ok(None);
    };

    crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<Option<String>> {
        let mut stmt = conn.prepare(
            "SELECT b.batch_clients_json
             FROM workflow_sync_batches b
             WHERE b.workflow_id = ?1
               AND b.batch_id != ?2
               AND EXISTS (
                   SELECT 1 FROM sync_backups s
                   WHERE COALESCE(s.batch_id, s.id) = b.batch_id
                     AND s.rolled_back = 0
               )",
        )?;
        let remaining_active: Vec<String> = stmt
            .query_map(rusqlite::params![wf_id, batch_id], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut active_lower = HashSet::new();
        for json_str in &remaining_active {
            let items: Vec<String> = serde_json::from_str(json_str).unwrap_or_default();
            for item in items {
                active_lower.insert(item.to_ascii_lowercase());
            }
        }

        let batch_clients: Vec<String> = serde_json::from_str(&batch_json).unwrap_or_default();
        let drop_lower: HashSet<String> = batch_clients
            .into_iter()
            .map(|c| c.to_ascii_lowercase())
            .filter(|c| !active_lower.contains(c))
            .collect();

        let curr_json: Option<String> = conn
            .query_row(
                "SELECT synced_clients_json FROM workflows WHERE id = ?1",
                [&wf_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(curr_json) = curr_json else {
            return Ok(None);
        };
        let curr_clients: Vec<String> = serde_json::from_str(&curr_json).unwrap_or_default();
        let next_clients: Vec<String> = curr_clients
            .into_iter()
            .filter(|c| !drop_lower.contains(&c.to_ascii_lowercase()))
            .collect();

        let next_json = serde_json::to_string(&next_clients)?;
        let now = chrono::Utc::now().to_rfc3339();
        let updated = conn.execute(
            "UPDATE workflows SET synced_clients_json = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![next_json, now, wf_id],
        )?;
        Ok(if updated > 0 { Some(wf_id) } else { None })
    })();

    match res {
        Ok(wf_opt) => {
            conn.execute_batch("COMMIT;")?;
            Ok(wf_opt)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

fn cleanup_empty_workflow_skill_dirs(restored_files: &[String]) {
    for raw_path in restored_files {
        let path = Path::new(raw_path);
        if path.exists() {
            continue;
        }
        let Some(parent) = path.parent() else {
            continue;
        };
        let is_skill_md = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("SKILL.md"));
        if is_skill_md {
            let is_workflow_dir = parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "workflow" || n.starts_with("wf-"));
            let is_under_skills = parent
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("skills"));
            if is_workflow_dir && is_under_skills {
                let _ = std::fs::remove_dir(parent);
            }
            continue;
        }
        if parent
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| matches!(n, "agents" | "workflows" | "global_workflows"))
        {
            let _ = std::fs::remove_dir(parent);
        }
    }
}

pub fn workflow_sync_rollback_with_workflow_id(
    conn: &Connection,
    req: SyncRollbackRequest,
) -> WpResult<(SyncRollbackResponse, Option<String>)> {
    let (resp, batch_id) =
        rollback_batch_with_id(conn, Some("workflow_sync"), req.backup_id.as_deref())?;
    cleanup_empty_workflow_skill_dirs(&resp.restored_files);
    let wf_id = reconcile_synced_clients_on_rollback(conn, &batch_id)?;
    Ok((resp, wf_id))
}

pub fn workflow_sync_rollback(
    conn: &Connection,
    req: SyncRollbackRequest,
) -> WpResult<SyncRollbackResponse> {
    let (resp, _) = workflow_sync_rollback_with_workflow_id(conn, req)?;
    Ok(resp)
}

pub fn workflow_sync_rollback_locked_with_workflow_id(
    conn: &Connection,
    data_root: &Path,
    req: SyncRollbackRequest,
) -> WpResult<(SyncRollbackResponse, Option<String>)> {
    let _sync_lock = acquire_sync_file_lock(data_root)?;
    workflow_sync_rollback_with_workflow_id(conn, req)
}

pub fn workflow_sync_rollback_locked(
    conn: &Connection,
    data_root: &Path,
    req: SyncRollbackRequest,
) -> WpResult<SyncRollbackResponse> {
    let (resp, _) = workflow_sync_rollback_locked_with_workflow_id(conn, data_root, req)?;
    Ok(resp)
}

fn resolve_bound_project_paths(
    conn: &Connection,
    stale_days: u32,
    wf: &WorkflowConfig,
) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for pid in &wf.bound_project_ids {
        if let Ok(proj) = get_project_by_id(conn, stale_days, pid) {
            if let Some(raw_local) = proj
                .local_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let path = PathBuf::from(raw_local);
                if path.is_dir() {
                    out.push((proj.slug, path));
                }
            }
        }
    }
    out
}

fn render_workflow_rules_body(
    wf: &WorkflowConfig,
    bound_project_paths: &[(String, PathBuf)],
) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("## Work Flow 编排工作流：{}", wf.name.trim()));
    lines.push(String::new());
    lines.push(format!("- 工作流 ID：`{}`", wf.id));
    if !wf.description.trim().is_empty() {
        lines.push(format!("- 说明：{}", wf.description.trim()));
    }
    if !bound_project_paths.is_empty() {
        let slugs: Vec<String> = bound_project_paths
            .iter()
            .map(|(slug, _)| format!("`{slug}`"))
            .collect();
        lines.push(format!("- 已绑定项目：{}", slugs.join(", ")));
    }

    lines.push(String::new());
    lines.push("### 规划者（主控）".to_string());
    let p_model = if wf.planner.model_id.trim().is_empty() {
        "默认模型"
    } else {
        wf.planner.model_id.trim()
    };
    let p_effort = if wf.planner.reasoning_effort.trim().is_empty() {
        "默认"
    } else {
        wf.planner.reasoning_effort.trim()
    };
    lines.push(format!(
        "- 客户端：`{}` | 模型：`{}` | 思考深度：`{}`",
        wf.planner.client_id, p_model, p_effort
    ));
    if !wf.planner.custom_params.trim().is_empty() {
        lines.push(format!("- 参数：`{}`", wf.planner.custom_params.trim()));
    }
    if !wf.planner.responsibility.trim().is_empty() {
        lines.push(format!("- 职责：{}", wf.planner.responsibility.trim()));
    }

    lines.push(String::new());
    lines.push("### 子代理列表".to_string());
    if wf.subagents.is_empty() {
        lines.push("- （暂无独立子代理）".to_string());
    } else {
        for sub in &wf.subagents {
            let mode_tag = if sub.is_readonly {
                "[只读检查 — 不改代码]"
            } else {
                "[可写实施]"
            };
            let s_model = if sub.model_id.trim().is_empty() {
                "默认模型"
            } else {
                sub.model_id.trim()
            };
            let s_effort = if sub.reasoning_effort.trim().is_empty() {
                "默认"
            } else {
                sub.reasoning_effort.trim()
            };
            let role_hint = if wf.planner.client_id.eq_ignore_ascii_case("codex") {
                format!(" | Codex 角色：`{}`", codex_subagent_role_name(wf, sub))
            } else {
                String::new()
            };
            lines.push(format!(
                "{}. **{}** {} | `{}` / `{}` / `{}`{}",
                sub.sort_order, sub.name, mode_tag, sub.client_id, s_model, s_effort, role_hint
            ));
            if !sub.custom_params.trim().is_empty() {
                lines.push(format!("   - 参数：`{}`", sub.custom_params.trim()));
            }
            if !sub.responsibility.trim().is_empty() {
                lines.push(format!("   - 职责：{}", sub.responsibility.trim()));
            }
        }
    }

    if !wf.execution_rules.trim().is_empty() {
        lines.push(String::new());
        lines.push("### 核心执行规则".to_string());
        lines.push(wf.execution_rules.trim().to_string());
    }

    lines.push(String::new());
    lines.push("### MCP 工作流工具".to_string());
    lines.push("- 开始项目工作前可调用 `wf_workflow(action=\"get\", project=...)` 读取完整分工与验收规范，需要专精技能时调用 `wf_skill(task=...)`；交付收尾调用 `wf_record(kind=\"handoff\", ...)`。".to_string());

    lines.join("\n")
}

fn resolve_workflow_project_slugs(
    conn: &Connection,
    stale_days: u32,
    workflows: &[WorkflowConfig],
) -> HashMap<String, String> {
    let mut slugs = HashMap::new();
    for wf in workflows {
        for pid in &wf.bound_project_ids {
            if slugs.contains_key(pid) {
                continue;
            }
            if let Ok(proj) = get_project_by_id(conn, stale_days, pid) {
                slugs.insert(pid.clone(), proj.slug);
            }
        }
    }
    slugs
}

fn yaml_double_quoted(raw: &str, max_chars: usize) -> String {
    let single_line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated = if single_line.chars().count() > max_chars {
        let mut s: String = single_line
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        s.push('…');
        s
    } else {
        single_line
    };
    let escaped = truncated.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn md_table_cell(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "\\|")
}

fn format_bound_projects_summary(
    wf: &WorkflowConfig,
    project_slug_map: &HashMap<String, String>,
) -> String {
    if wf.bound_project_ids.is_empty() {
        return "通用 / 未绑定特定项目".to_string();
    }
    let labels: Vec<String> = wf
        .bound_project_ids
        .iter()
        .map(|pid| {
            let slug = project_slug_map
                .get(pid)
                .map(String::as_str)
                .unwrap_or(pid.as_str());
            format!("`{slug}`")
        })
        .collect();
    labels.join(", ")
}

fn render_unified_workflow_command(
    all_workflows: &[WorkflowConfig],
    project_slug_map: &HashMap<String, String>,
    format: SlashCommandFormat,
) -> String {
    let desc = "按当前项目自动匹配并启动 Work Flow 多代理编排工作流（支持 /workflow [工作流名] [任务]；MCP 优先，离线自动降级）。";
    let mut lines: Vec<String> = Vec::new();
    lines.push("---".to_string());
    if format == SlashCommandFormat::SkillMarkdown {
        lines.push("name: workflow".to_string());
    }
    lines.push(format!("description: {}", yaml_double_quoted(desc, 180)));
    lines.push("---".to_string());
    lines.push(String::new());
    lines.push("# Work Flow 统一工作流入口（/workflow）".to_string());
    lines.push(String::new());
    lines.push("当用户触发 `/workflow`（或要求按 Work Flow 工作流执行当前项目任务）时，必须严格按以下步骤调度并执行：".to_string());
    lines.push(String::new());

    if format == SlashCommandFormat::ClaudeCommandMarkdown {
        lines.push("## 用户附带参数".to_string());
        lines.push("$ARGUMENTS".to_string());
        lines.push(String::new());
        lines.push("- 如果 `$ARGUMENTS` 中明确指定了工作流名称、命令别名（如 `wf-...`）或工作流 ID，优先匹配该工作流；其余文本作为本次要执行的任务目标。".to_string());
        lines.push(String::new());
    } else {
        lines.push("## 用户输入识别".to_string());
        lines.push("- 检查用户本条消息是否点名了某个工作流名称、命令别名（如 `wf-...`）或工作流 ID；如有则直接匹配该工作流，其余文本作为本次任务目标。".to_string());
        lines.push(String::new());
    }

    lines.push("## 第一步：优先通过 Work Flow MCP 获取最新工作流".to_string());
    lines.push("1. 如果当前客户端已连接 Work Flow MCP，请先调用 `wf_workflow(action=\"get\", project=...)`（传入当前工作区路径或项目 slug）查询当前项目绑定的工作流；若需智能路由或查看全部工作流，调用 `wf_workflow(action=\"route\"|\"list\")`；需要按需托管技能时调用 `wf_skill(task=...)`。".to_string());
    lines.push("2. 如果当前项目绑定了多个工作流，且用户没有在提示词中指定具体工作流：先清晰列出所有已绑定工作流的名称、对应快捷命令（`/wf-...`）和简短说明，向用户确认要使用哪一个后再开始执行；如果用户已点名某个工作流，则直接匹配执行。".to_string());
    lines.push(
        "3. 如果当前项目只绑定了 1 个工作流，或仅返回默认工作流，直接采用该工作流。".to_string(),
    );
    lines.push(String::new());

    lines.push("## 第二步：MCP 不可用时的本地兜底工作流清单".to_string());
    lines.push("若当前客户端未连接 Work Flow MCP（例如离线环境或纯文本客户端），请从下方已同步的工作流清单中按绑定项目或用户指定名称选择对应工作流（也可直接触发对应的专属快捷命令 `/wf-...`）：".to_string());
    lines.push(String::new());
    lines.push("| 快捷命令 | 工作流名称 | 工作流 ID | 规划者 | 子代理数 | 绑定项目 |".to_string());
    lines.push("| --- | --- | --- | --- | --- | --- |".to_string());
    for w in all_workflows {
        let p_model = if w.planner.model_id.trim().is_empty() {
            "默认模型"
        } else {
            w.planner.model_id.trim()
        };
        let readonly_count = w.subagents.iter().filter(|s| s.is_readonly).count();
        let sub_summary = format!("{}（{} 只读）", w.subagents.len(), readonly_count);
        let bound_summary = format_bound_projects_summary(w, project_slug_map);
        lines.push(format!(
            "| `/{}` | {} | `{}` | `{}` / `{}` | {} | {} |",
            w.command_slug,
            md_table_cell(&w.name),
            w.id,
            md_table_cell(&w.planner.client_id),
            md_table_cell(p_model),
            sub_summary,
            md_table_cell(&bound_summary),
        ));
    }

    lines.push(String::new());
    lines.push("## 第三步：严格按工作流分工与验收规则执行".to_string());
    lines.push("1. **规划者（主控）统筹**：先拆解任务、明确验收标准与变更范围，再按工作流定义的顺序协调各子代理。".to_string());
    lines.push("2. **可写实施与只读复核分离**：标明「只读检查」的子代理严禁修改代码，仅以独立视角审计问题；发现问题退回可写实施者修复并再次复核。".to_string());
    lines.push("3. **真实证据验证与交付**：交付前必须实际运行构建与测试命令并附上真实结果，严禁臆测通过；任务完成后若 MCP 可用，调用 `wf_record(kind=\"handoff\", ...)` 回写项目交接摘要。".to_string());
    lines.push(String::new());

    lines.join("\n")
}

fn render_single_workflow_command(
    wf: &WorkflowConfig,
    project_slug_map: &HashMap<String, String>,
    format: SlashCommandFormat,
) -> String {
    let raw_desc = if wf.description.trim().is_empty() {
        format!(
            "直接按 Work Flow 工作流「{}」执行当前任务（/{}）。",
            wf.name.trim(),
            wf.command_slug
        )
    } else {
        format!(
            "直接按 Work Flow 工作流「{}」（/{}）执行：{}",
            wf.name.trim(),
            wf.command_slug,
            wf.description.trim()
        )
    };

    let mut lines: Vec<String> = Vec::new();
    lines.push("---".to_string());
    if format == SlashCommandFormat::SkillMarkdown {
        lines.push(format!("name: {}", wf.command_slug));
    }
    lines.push(format!(
        "description: {}",
        yaml_double_quoted(&raw_desc, 180)
    ));
    lines.push("---".to_string());
    lines.push(String::new());
    lines.push(format!(
        "# Work Flow 专属工作流：/{} — {}",
        wf.command_slug,
        wf.name.trim()
    ));
    lines.push(String::new());
    lines.push(format!("- 工作流 ID：`{}`", wf.id));
    lines.push(format!("- 快捷命令：`/{}`", wf.command_slug));
    if !wf.description.trim().is_empty() {
        lines.push(format!("- 工作流说明：{}", wf.description.trim()));
    }
    lines.push(format!(
        "- 绑定项目：{}",
        format_bound_projects_summary(wf, project_slug_map)
    ));
    lines.push(String::new());

    if format == SlashCommandFormat::ClaudeCommandMarkdown {
        lines.push("## 本次任务输入".to_string());
        lines.push("$ARGUMENTS".to_string());
        lines.push(String::new());
        lines.push(
            "> 若上方任务输入为空，请先向用户确认具体任务目标，再严格按本工作流启动执行。"
                .to_string(),
        );
        lines.push(String::new());
    }

    lines.push("## 启动前同步最新配置（推荐）".to_string());
    lines.push(format!(
        "1. 若当前客户端已连接 Work Flow MCP，请先调用 `wf_workflow(action: \"get\", workflow_id: \"{}\")` 获取本工作流的最新配置；同时可按当前工作区调用 `wf_context(project: ...)` 读取项目上下文与记忆，需要按需加载技能时调用 `wf_skill(task: ...)`。",
        wf.id
    ));
    lines.push("2. 若 MCP 不可用，直接严格遵循下方已同步的完整工作流快照执行。".to_string());
    lines.push(String::new());

    lines.push("## 规划者（主控）".to_string());
    let p_model = if wf.planner.model_id.trim().is_empty() {
        "默认模型"
    } else {
        wf.planner.model_id.trim()
    };
    let p_effort = if wf.planner.reasoning_effort.trim().is_empty() {
        "默认"
    } else {
        wf.planner.reasoning_effort.trim()
    };
    lines.push(format!(
        "- 客户端：`{}` | 模型：`{}` | 思考深度：`{}`",
        wf.planner.client_id, p_model, p_effort
    ));
    if !wf.planner.custom_params.trim().is_empty() {
        lines.push(format!("- 参数：`{}`", wf.planner.custom_params.trim()));
    }
    if !wf.planner.responsibility.trim().is_empty() {
        lines.push(format!("- 职责：{}", wf.planner.responsibility.trim()));
    }

    lines.push(String::new());
    lines.push("## 子代理分工（按顺序）".to_string());
    if wf.subagents.is_empty() {
        lines.push("- （当前未配置独立子代理，由规划者直接统筹执行）".to_string());
    } else {
        for sub in &wf.subagents {
            let mode_tag = if sub.is_readonly {
                "[只读检查 — 严禁修改代码]"
            } else {
                "[可写实施]"
            };
            let s_model = if sub.model_id.trim().is_empty() {
                "默认模型"
            } else {
                sub.model_id.trim()
            };
            let s_effort = if sub.reasoning_effort.trim().is_empty() {
                "默认"
            } else {
                sub.reasoning_effort.trim()
            };
            let role_hint = if wf.planner.client_id.eq_ignore_ascii_case("codex") {
                format!(" | Codex 角色：`{}`", codex_subagent_role_name(wf, sub))
            } else {
                String::new()
            };
            lines.push(format!(
                "{}. **{}** {} | `{}` / `{}` / `{}`{}",
                sub.sort_order, sub.name, mode_tag, sub.client_id, s_model, s_effort, role_hint
            ));
            if !sub.custom_params.trim().is_empty() {
                lines.push(format!("   - 参数：`{}`", sub.custom_params.trim()));
            }
            if !sub.responsibility.trim().is_empty() {
                lines.push(format!("   - 职责：{}", sub.responsibility.trim()));
            }
        }
    }

    if !wf.execution_rules.trim().is_empty() {
        lines.push(String::new());
        lines.push("## 核心执行与验收规则".to_string());
        lines.push(wf.execution_rules.trim().to_string());
    }

    lines.push(String::new());
    lines.push("## 交付与验证约束".to_string());
    lines.push(
        "- 严格遵守规划者统筹、可写实施与只读复核分离原则；所有只读检查子代理严禁直接改动代码。"
            .to_string(),
    );
    lines.push("- 可优先使用已同步的客户端原生子代理配置，或在 MCP 可用时先调用 `wf_workflow(action=\"verify\", workflow_id=...)` 校验环境，再按步骤调用 `wf_workflow(action=\"dispatch\", ...)` 调度真实模型子代理；需要按需技能规范时调用 `wf_skill(task=...)`。".to_string());
    lines.push("- 交付前必须附上实际运行的构建/测试命令及真实输出；完成后如 MCP 可用，调用 `wf_record(kind=\"handoff\", ...)` 回写进展。".to_string());
    lines.push(String::new());

    lines.join("\n")
}

fn subagent_native_name(
    wf: &WorkflowConfig,
    sub: &crate::dto::workflows::WorkflowSubagentConfig,
) -> String {
    format!("{}--step-{}", wf.command_slug, sub.sort_order)
}

fn first_line_summary(raw: &str, max_chars: usize, fallback: &str) -> String {
    let first = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(fallback);
    let truncated: String = first.chars().take(max_chars).collect();
    if truncated.trim().is_empty() {
        fallback.to_string()
    } else {
        truncated.trim().to_string()
    }
}

fn build_codex_native_agents(
    codex_home: &Path,
    wf: &WorkflowConfig,
) -> (Vec<NativeAgentTargetSpec>, Vec<CodexAgentRoleRegistration>) {
    let agents_dir = codex_home.join("agents");
    let mut specs = Vec::with_capacity(wf.subagents.len());
    let mut registrations = Vec::with_capacity(wf.subagents.len());
    for sub in &wf.subagents {
        let agent_name = codex_subagent_role_name(wf, sub);
        let desc = first_line_summary(&sub.responsibility, 180, &sub.name);
        let mut tbl = toml::map::Map::new();
        tbl.insert("name".to_string(), toml::Value::String(agent_name.clone()));
        tbl.insert("description".to_string(), toml::Value::String(desc.clone()));
        if !sub.model_id.trim().is_empty() {
            tbl.insert(
                "model".to_string(),
                toml::Value::String(sub.model_id.trim().to_string()),
            );
        }
        if !sub.reasoning_effort.trim().is_empty() {
            tbl.insert(
                "model_reasoning_effort".to_string(),
                toml::Value::String(sub.reasoning_effort.trim().to_string()),
            );
        }
        tbl.insert(
            "sandbox_mode".to_string(),
            toml::Value::String(if sub.is_readonly {
                "read-only".to_string()
            } else {
                "workspace-write".to_string()
            }),
        );
        let mut instr = format!(
            "Work Flow 子代理：{}\n所属工作流：{} ({})\n权限模式：{}\n",
            sub.name,
            wf.name,
            wf.id,
            if sub.is_readonly {
                "只读检查（严禁修改代码）"
            } else {
                "可写实施"
            }
        );
        if !sub.responsibility.trim().is_empty() {
            instr.push_str("\n具体职责：\n");
            instr.push_str(sub.responsibility.trim());
            instr.push('\n');
        }
        if !wf.execution_rules.trim().is_empty() {
            instr.push_str("\n工作流协同规则：\n");
            instr.push_str(wf.execution_rules.trim());
            instr.push('\n');
        }
        tbl.insert(
            "developer_instructions".to_string(),
            toml::Value::String(instr),
        );
        let content = toml::to_string_pretty(&toml::Value::Table(tbl)).unwrap_or_default();
        specs.push(NativeAgentTargetSpec {
            target_path: agents_dir.join(format!("{agent_name}.toml")),
            content,
        });
        registrations.push(CodexAgentRoleRegistration {
            config_file: format!("agents/{agent_name}.toml"),
            name: agent_name,
            description: desc,
        });
    }
    (specs, registrations)
}

fn build_claude_native_agents(
    claude_home: &Path,
    wf: &WorkflowConfig,
) -> Vec<NativeAgentTargetSpec> {
    let agents_dir = claude_home.join("agents");
    wf.subagents
        .iter()
        .map(|sub| {
            let agent_name = subagent_native_name(wf, sub);
            let desc = first_line_summary(&sub.responsibility, 180, &sub.name);
            let mut lines = Vec::new();
            lines.push("---".to_string());
            lines.push(format!("name: {agent_name}"));
            lines.push(format!("description: {}", yaml_double_quoted(&desc, 180)));
            if !sub.model_id.trim().is_empty() {
                lines.push(format!("model: {}", sub.model_id.trim()));
            }
            if sub.is_readonly {
                lines.push("tools: Read, Grep, Glob, Bash".to_string());
                lines.push("disallowedTools: Edit, Write, MultiEdit, NotebookEdit".to_string());
                lines.push("permissionMode: plan".to_string());
            }
            lines.push("---".to_string());
            lines.push(String::new());
            lines.push(format!("# {}", sub.name));
            lines.push(String::new());
            if !sub.responsibility.trim().is_empty() {
                lines.push(sub.responsibility.trim().to_string());
                lines.push(String::new());
            }
            if !wf.execution_rules.trim().is_empty() {
                lines.push("## 工作流协同规则".to_string());
                lines.push(wf.execution_rules.trim().to_string());
                lines.push(String::new());
            }
            NativeAgentTargetSpec {
                target_path: agents_dir.join(format!("{agent_name}.md")),
                content: lines.join("\n"),
            }
        })
        .collect()
}

fn resolve_t3_model_target(
    use_system_defaults: bool,
    model_id: &str,
    effort: &str,
) -> Option<serde_json::Value> {
    let clean_model = model_id.trim();
    if clean_model.is_empty() {
        return None;
    }
    let mut driver_kind = if clean_model.starts_with("claude-") {
        "claudeAgent".to_string()
    } else if clean_model.starts_with("gemini-") {
        "antigravity".to_string()
    } else {
        "codex".to_string()
    };
    let mut provider_instance_id = driver_kind.clone();

    if use_system_defaults {
        if let Some(home) = system_home_dir() {
            let userdata = home.join(".t3").join("userdata");
            if let Ok(manifest_raw) = std::fs::read_to_string(userdata.join("model-manifest.json"))
            {
                if let Ok(manifest_val) = serde_json::from_str::<serde_json::Value>(&manifest_raw) {
                    if let Some(providers) = manifest_val
                        .get("manifest")
                        .and_then(|m| m.get("providers"))
                        .and_then(|p| p.as_object())
                    {
                        for (drv, info) in providers {
                            let found_in_models = info
                                .get("models")
                                .and_then(|m| m.as_array())
                                .is_some_and(|arr| {
                                    arr.iter().any(|item| {
                                        item.get("id").and_then(|v| v.as_str()) == Some(clean_model)
                                            || item.get("slug").and_then(|v| v.as_str())
                                                == Some(clean_model)
                                            || item.as_str() == Some(clean_model)
                                    })
                                });
                            if found_in_models {
                                driver_kind = drv.clone();
                                provider_instance_id = drv.clone();
                                break;
                            }
                        }
                    }
                }
            }
            if let Ok(settings_raw) = std::fs::read_to_string(userdata.join("settings.json")) {
                if let Ok(settings_val) = serde_json::from_str::<serde_json::Value>(&settings_raw) {
                    if let Some(instances) = settings_val
                        .get("providerInstances")
                        .and_then(|v| v.as_object())
                    {
                        for (inst_id, cfg) in instances {
                            let enabled =
                                cfg.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                            let drv = cfg.get("driver").and_then(|v| v.as_str()).unwrap_or("");
                            if enabled && drv == driver_kind {
                                provider_instance_id = inst_id.clone();
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut obj = serde_json::json!({
        "driverKind": driver_kind,
        "providerInstanceId": provider_instance_id,
        "model": clean_model,
    });
    if !effort.trim().is_empty() {
        obj["options"] = serde_json::json!({ "reasoningEffort": effort.trim() });
    }
    Some(obj)
}

fn build_t3_native_workflows(
    t3_root: &Path,
    use_system_defaults: bool,
    wf: &WorkflowConfig,
) -> Vec<NativeAgentTargetSpec> {
    let workflows_dir = t3_root.join("workflows");
    let planner_target = resolve_t3_model_target(
        use_system_defaults,
        &wf.planner.model_id,
        &wf.planner.reasoning_effort,
    );
    let subagents_json: Vec<serde_json::Value> = wf
        .subagents
        .iter()
        .map(|sub| {
            let target =
                resolve_t3_model_target(use_system_defaults, &sub.model_id, &sub.reasoning_effort);
            serde_json::json!({
                "id": sub.id,
                "sortOrder": sub.sort_order,
                "name": sub.name,
                "role": if sub.is_readonly { "review" } else { "implementation" },
                "isReadonly": sub.is_readonly,
                "model": sub.model_id,
                "reasoningEffort": sub.reasoning_effort,
                "responsibility": sub.responsibility,
                "delegateTarget": target,
            })
        })
        .collect();

    let payload = serde_json::json!({
        "schemaVersion": 1,
        "workflowId": wf.id,
        "commandSlug": wf.command_slug,
        "name": wf.name,
        "description": wf.description,
        "planner": {
            "clientId": wf.planner.client_id,
            "model": wf.planner.model_id,
            "reasoningEffort": wf.planner.reasoning_effort,
            "responsibility": wf.planner.responsibility,
            "target": planner_target,
        },
        "subagents": subagents_json,
        "executionRules": wf.execution_rules,
    });
    let content = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string());
    vec![NativeAgentTargetSpec {
        target_path: workflows_dir.join(format!("{}.json", wf.command_slug)),
        content,
    }]
}

fn build_antigravity_native_workflows(
    gemini_root: &Path,
    wf: &WorkflowConfig,
    project_slug_map: &HashMap<String, String>,
) -> Vec<NativeAgentTargetSpec> {
    let mut base =
        render_single_workflow_command(wf, project_slug_map, SlashCommandFormat::SkillMarkdown);
    if !wf.subagents.is_empty() {
        base.push_str("\n## Antigravity 原生子代理与模型调度指引\n");
        for sub in &wf.subagents {
            let model_note = if sub.model_id.trim().is_empty() {
                "跟随默认".to_string()
            } else {
                sub.model_id.trim().to_string()
            };
            base.push_str(&format!(
                "- **{}** (`{}`): `define_subagent` 设置 `EnableWriteTools: {}`；若需指定模型 `{}` 或跨 ECPA/Cockpit 执行，优先调用 MCP 工具 `wf_workflow(action: \"dispatch\", workflow_id: \"{}\", subagent_id: \"{}\", task_prompt: \"...\")`。\n",
                sub.name,
                sub.id,
                if sub.is_readonly { "false" } else { "true" },
                model_note,
                wf.id,
                sub.id,
            ));
        }
    }
    vec![NativeAgentTargetSpec {
        target_path: gemini_root
            .join("config")
            .join("global_workflows")
            .join(format!("{}.md", wf.command_slug)),
        content: base,
    }]
}

fn render_wf_skill_command(
    format: SlashCommandFormat,
    client_id: &str,
    mcp_command: &str,
) -> String {
    let desc = "Call Work Flow routing API (MCP wf_skill or wp-mcp skill) to select and load the best matching skill for the task.";
    let mut lines: Vec<String> = Vec::new();
    lines.push("---".to_string());
    if format == SlashCommandFormat::SkillMarkdown {
        lines.push("name: wf-skill".to_string());
    }
    lines.push(format!("description: {}", yaml_double_quoted(desc, 180)));
    lines.push("---".to_string());
    lines.push(MANAGED_COMMAND_MARKER.to_string());
    lines.push("# Work Flow Skill Router (`/wf-skill`)".to_string());
    lines.push(String::new());
    if format == SlashCommandFormat::ClaudeCommandMarkdown {
        lines.push("## Task".to_string());
        lines.push("$ARGUMENTS".to_string());
        lines.push(String::new());
    }
    lines.push(format!(
        "1. If MCP tool `wf_skill` is available, call `wf_skill(task=\"<task>\", client=\"{client_id}\", limit=2)`."
    ));
    lines.push(format!(
        "2. Otherwise run: `{mcp_command} skill \"<task>\" --client {client_id} --limit 2`"
    ));
    lines.push("3. For each returned match, follow `skill_md` directly if inline, else read `skill_path/SKILL.md`.".to_string());
    lines.push(
        "4. If `matches` is empty, proceed directly without forcing an unrelated skill."
            .to_string(),
    );
    lines.push(String::new());
    lines.join("\n")
}

fn build_skill_slash_specs(
    skills_root: &Path,
    all_workflows: &[WorkflowConfig],
    project_slug_map: &HashMap<String, String>,
    client_id: &str,
    mcp_command: &str,
) -> Vec<SlashCommandTargetSpec> {
    let mut specs = Vec::with_capacity(2 + all_workflows.len());
    specs.push(SlashCommandTargetSpec {
        command_name: "/workflow".to_string(),
        target_path: skills_root.join("workflow").join("SKILL.md"),
        format: SlashCommandFormat::SkillMarkdown,
        content: render_unified_workflow_command(
            all_workflows,
            project_slug_map,
            SlashCommandFormat::SkillMarkdown,
        ),
    });
    for wf in all_workflows {
        specs.push(SlashCommandTargetSpec {
            command_name: format!("/{}", wf.command_slug),
            target_path: skills_root.join(&wf.command_slug).join("SKILL.md"),
            format: SlashCommandFormat::SkillMarkdown,
            content: render_single_workflow_command(
                wf,
                project_slug_map,
                SlashCommandFormat::SkillMarkdown,
            ),
        });
    }
    specs.push(SlashCommandTargetSpec {
        command_name: "/wf-skill".to_string(),
        target_path: skills_root.join("wf-skill").join("SKILL.md"),
        format: SlashCommandFormat::SkillMarkdown,
        content: render_wf_skill_command(SlashCommandFormat::SkillMarkdown, client_id, mcp_command),
    });
    specs
}

fn build_claude_slash_specs(
    commands_root: &Path,
    all_workflows: &[WorkflowConfig],
    project_slug_map: &HashMap<String, String>,
    client_id: &str,
    mcp_command: &str,
) -> Vec<SlashCommandTargetSpec> {
    let mut specs = Vec::with_capacity(2 + all_workflows.len());
    specs.push(SlashCommandTargetSpec {
        command_name: "/workflow".to_string(),
        target_path: commands_root.join("workflow.md"),
        format: SlashCommandFormat::ClaudeCommandMarkdown,
        content: render_unified_workflow_command(
            all_workflows,
            project_slug_map,
            SlashCommandFormat::ClaudeCommandMarkdown,
        ),
    });
    for wf in all_workflows {
        specs.push(SlashCommandTargetSpec {
            command_name: format!("/{}", wf.command_slug),
            target_path: commands_root.join(format!("{}.md", wf.command_slug)),
            format: SlashCommandFormat::ClaudeCommandMarkdown,
            content: render_single_workflow_command(
                wf,
                project_slug_map,
                SlashCommandFormat::ClaudeCommandMarkdown,
            ),
        });
    }
    specs.push(SlashCommandTargetSpec {
        command_name: "/wf-skill".to_string(),
        target_path: commands_root.join("wf-skill.md"),
        format: SlashCommandFormat::ClaudeCommandMarkdown,
        content: render_wf_skill_command(
            SlashCommandFormat::ClaudeCommandMarkdown,
            client_id,
            mcp_command,
        ),
    });
    specs
}

type ClientTargetSpecs = (
    Vec<RuleTargetSpec>,
    Option<McpTargetSpec>,
    Vec<SlashCommandTargetSpec>,
    Vec<NativeAgentTargetSpec>,
);

#[allow(clippy::too_many_arguments)]
fn apply_custom_overrides_to_specs(
    ov: &crate::dto::workflows::CustomClientEntry,
    roots: &ResolvedClientRoots,
    all_workflows: &[WorkflowConfig],
    project_slug_map: &HashMap<String, String>,
    register_mcp: bool,
    client_id: &str,
    mcp_command: &str,
    rules: &mut Vec<RuleTargetSpec>,
    mcp: &mut Option<McpTargetSpec>,
    slash_specs: &mut Vec<SlashCommandTargetSpec>,
) -> WpResult<()> {
    if !ov.rule_file_path.trim().is_empty() {
        let rule_path = resolve_custom_target_path(
            &ov.rule_file_path,
            roots.use_system_defaults,
            "rule_file_path",
        )?;
        let format = if ov.rule_format == "dedicated_file" {
            RuleSyncFormat::DedicatedFile
        } else {
            RuleSyncFormat::MarkdownManaged
        };
        *rules = vec![RuleTargetSpec {
            target_path: rule_path,
            format,
        }];
    }
    if register_mcp {
        if let Some(ref raw_mcp_path) = ov.mcp_config_path {
            let mcp_path = resolve_custom_target_path(
                raw_mcp_path,
                roots.use_system_defaults,
                "mcp_config_path",
            )?;
            let fmt = match ov.mcp_config_format.as_deref() {
                Some("toml_mcp_servers") => WorkflowMcpFormat::Toml,
                Some("opencode_mcp") => WorkflowMcpFormat::OpenCodeJson,
                _ => WorkflowMcpFormat::Json,
            };
            *mcp = Some(McpTargetSpec {
                target_path: mcp_path,
                format: fmt,
                codex_agents_sync: None,
            });
        }
    }
    if !ov.skills_dir.trim().is_empty() {
        let sdir =
            resolve_custom_target_path(&ov.skills_dir, roots.use_system_defaults, "skills_dir")?;
        *slash_specs = build_skill_slash_specs(
            &sdir,
            all_workflows,
            project_slug_map,
            client_id,
            mcp_command,
        );
    }
    Ok(())
}

fn find_builtin_override(
    conn: &Connection,
    builtin_id: &str,
) -> Option<crate::dto::workflows::CustomClientEntry> {
    let custom_list = list_custom_clients(conn).ok()?;
    custom_list.into_iter().find(|entry| {
        entry
            .override_builtin_id
            .as_deref()
            .is_some_and(|id| crate::client_registry::normalize_builtin_alias(id) == builtin_id)
    })
}

#[allow(clippy::too_many_arguments)]
fn resolve_client_targets(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    client_id: &str,
    wf: &WorkflowConfig,
    bound_project_paths: &[(String, PathBuf)],
    all_workflows: &[WorkflowConfig],
    project_slug_map: &HashMap<String, String>,
    register_mcp: bool,
    mcp_command: &str,
) -> WpResult<ClientTargetSpecs> {
    let lower = crate::client_registry::normalize_builtin_alias(client_id);
    let builtin_ov = find_builtin_override(conn, &lower);
    match lower.as_str() {
        "antigravity" => {
            if let Some(ref gemini_root) = roots.gemini_root {
                let mut rules = vec![RuleTargetSpec {
                    target_path: gemini_root.join("GEMINI.md"),
                    format: RuleSyncFormat::MarkdownManaged,
                }];
                for (_, proj_dir) in bound_project_paths {
                    rules.push(RuleTargetSpec {
                        target_path: proj_dir
                            .join(".agent")
                            .join("rules")
                            .join("work-platform.md"),
                        format: RuleSyncFormat::MarkdownManaged,
                    });
                }
                let mut mcp = if register_mcp {
                    Some(McpTargetSpec {
                        target_path: gemini_root.join("config").join("mcp_config.json"),
                        format: WorkflowMcpFormat::Json,
                        codex_agents_sync: None,
                    })
                } else {
                    None
                };
                let mut slash_specs = build_skill_slash_specs(
                    &gemini_root.join("config").join("skills"),
                    all_workflows,
                    project_slug_map,
                    "antigravity",
                    mcp_command,
                );
                let native_agents =
                    build_antigravity_native_workflows(gemini_root, wf, project_slug_map);
                if let Some(ref ov) = builtin_ov {
                    apply_custom_overrides_to_specs(
                        ov,
                        roots,
                        all_workflows,
                        project_slug_map,
                        register_mcp,
                        "antigravity",
                        mcp_command,
                        &mut rules,
                        &mut mcp,
                        &mut slash_specs,
                    )?;
                }
                Ok((rules, mcp, slash_specs, native_agents))
            } else if let Some(ref ov) = builtin_ov {
                let mut rules = Vec::new();
                let mut mcp = None;
                let mut slash_specs = Vec::new();
                apply_custom_overrides_to_specs(
                    ov,
                    roots,
                    all_workflows,
                    project_slug_map,
                    register_mcp,
                    "antigravity",
                    mcp_command,
                    &mut rules,
                    &mut mcp,
                    &mut slash_specs,
                )?;
                Ok((rules, mcp, slash_specs, Vec::new()))
            } else {
                Err(WpError::Config(
                    "gemini_root is not configured for Antigravity".to_string(),
                ))
            }
        }
        "codex" => {
            if let Some(ref codex_home) = roots.codex_home {
                let mut rules = vec![RuleTargetSpec {
                    target_path: codex_home.join("AGENTS.md"),
                    format: RuleSyncFormat::MarkdownManaged,
                }];
                let (native_agents, codex_roles) = build_codex_native_agents(codex_home, wf);
                let wf_role_prefix = codex_workflow_role_prefix(wf);
                let mut mcp = if register_mcp || !codex_roles.is_empty() {
                    Some(McpTargetSpec {
                        target_path: codex_home.join("config.toml"),
                        format: WorkflowMcpFormat::Toml,
                        codex_agents_sync: Some((wf_role_prefix, codex_roles, register_mcp)),
                    })
                } else {
                    None
                };
                let mut slash_specs = build_skill_slash_specs(
                    &codex_home.join("skills"),
                    all_workflows,
                    project_slug_map,
                    "codex",
                    mcp_command,
                );
                if let Some(ref ov) = builtin_ov {
                    apply_custom_overrides_to_specs(
                        ov,
                        roots,
                        all_workflows,
                        project_slug_map,
                        register_mcp,
                        "codex",
                        mcp_command,
                        &mut rules,
                        &mut mcp,
                        &mut slash_specs,
                    )?;
                }
                Ok((rules, mcp, slash_specs, native_agents))
            } else if let Some(ref ov) = builtin_ov {
                let mut rules = Vec::new();
                let mut mcp = None;
                let mut slash_specs = Vec::new();
                apply_custom_overrides_to_specs(
                    ov,
                    roots,
                    all_workflows,
                    project_slug_map,
                    register_mcp,
                    "codex",
                    mcp_command,
                    &mut rules,
                    &mut mcp,
                    &mut slash_specs,
                )?;
                Ok((rules, mcp, slash_specs, Vec::new()))
            } else {
                Err(WpError::Config(
                    "codex_home is not configured for Codex".to_string(),
                ))
            }
        }
        "claude" => {
            if let Some(ref claude_home) = roots.claude_home {
                let mut rules = vec![RuleTargetSpec {
                    target_path: claude_home.join("CLAUDE.md"),
                    format: RuleSyncFormat::MarkdownManaged,
                }];
                let mut mcp = if register_mcp {
                    let json_path = roots.claude_json_path.as_ref().ok_or_else(|| {
                        WpError::Config(
                            "claude_json_path is not configured for Claude Code MCP".to_string(),
                        )
                    })?;
                    Some(McpTargetSpec {
                        target_path: json_path.clone(),
                        format: WorkflowMcpFormat::Json,
                        codex_agents_sync: None,
                    })
                } else {
                    None
                };
                let mut slash_specs = build_claude_slash_specs(
                    &claude_home.join("commands"),
                    all_workflows,
                    project_slug_map,
                    "claude",
                    mcp_command,
                );
                let native_agents = build_claude_native_agents(claude_home, wf);
                if let Some(ref ov) = builtin_ov {
                    apply_custom_overrides_to_specs(
                        ov,
                        roots,
                        all_workflows,
                        project_slug_map,
                        register_mcp,
                        "claude",
                        mcp_command,
                        &mut rules,
                        &mut mcp,
                        &mut slash_specs,
                    )?;
                }
                Ok((rules, mcp, slash_specs, native_agents))
            } else if let Some(ref ov) = builtin_ov {
                let mut rules = Vec::new();
                let mut mcp = None;
                let mut slash_specs = Vec::new();
                apply_custom_overrides_to_specs(
                    ov,
                    roots,
                    all_workflows,
                    project_slug_map,
                    register_mcp,
                    "claude",
                    mcp_command,
                    &mut rules,
                    &mut mcp,
                    &mut slash_specs,
                )?;
                Ok((rules, mcp, slash_specs, Vec::new()))
            } else {
                Err(WpError::Config(
                    "claude_home is not configured for Claude Code".to_string(),
                ))
            }
        }
        "t3" => {
            let t3_root = effective_t3_root(data_root, roots);
            let mut rules = vec![RuleTargetSpec {
                target_path: t3_root.join("work-platform-rules.md"),
                format: RuleSyncFormat::MarkdownManaged,
            }];
            let mut mcp = None;
            let mut slash_specs = build_skill_slash_specs(
                &t3_root.join("skills"),
                all_workflows,
                project_slug_map,
                "t3",
                mcp_command,
            );
            let native_agents = build_t3_native_workflows(&t3_root, roots.use_system_defaults, wf);
            if let Some(ref ov) = builtin_ov {
                apply_custom_overrides_to_specs(
                    ov,
                    roots,
                    all_workflows,
                    project_slug_map,
                    register_mcp,
                    "t3",
                    mcp_command,
                    &mut rules,
                    &mut mcp,
                    &mut slash_specs,
                )?;
            }
            Ok((rules, mcp, slash_specs, native_agents))
        }
        "cindy" => {
            let cindy_home = roots.cindy_home.as_ref().ok_or_else(|| {
                WpError::Config("cindy_home is not configured for Cindy".to_string())
            })?;
            let rules = vec![RuleTargetSpec {
                target_path: cindy_home.join("AGENTS.md"),
                format: RuleSyncFormat::MarkdownManaged,
            }];
            let mcp = if register_mcp {
                Some(McpTargetSpec {
                    target_path: cindy_home.join("config.toml"),
                    format: WorkflowMcpFormat::Toml,
                    codex_agents_sync: None,
                })
            } else {
                None
            };
            let slash_specs = build_skill_slash_specs(
                &cindy_home.join("skills"),
                all_workflows,
                project_slug_map,
                "cindy",
                mcp_command,
            );
            Ok((rules, mcp, slash_specs, Vec::new()))
        }
        "cindy_global" => {
            let cindy_global = roots.cindy_global_home.as_ref().ok_or_else(|| {
                WpError::Config("cindy_global_home is not configured for CindyGlobal".to_string())
            })?;
            let rules = vec![RuleTargetSpec {
                target_path: cindy_global.join("AGENTS.md"),
                format: RuleSyncFormat::MarkdownManaged,
            }];
            let mcp = if register_mcp {
                Some(McpTargetSpec {
                    target_path: cindy_global.join("config.toml"),
                    format: WorkflowMcpFormat::Toml,
                    codex_agents_sync: None,
                })
            } else {
                None
            };
            let slash_specs = build_skill_slash_specs(
                &cindy_global.join("skills"),
                all_workflows,
                project_slug_map,
                "cindy_global",
                mcp_command,
            );
            Ok((rules, mcp, slash_specs, Vec::new()))
        }
        _ => {
            if let Ok(custom) = get_custom_client(conn, &lower)
                .or_else(|_| get_custom_client(conn, client_id.trim()))
            {
                let mut rules = Vec::new();
                let mut mcp = None;
                let mut slash_specs = Vec::new();
                apply_custom_overrides_to_specs(
                    &custom,
                    roots,
                    all_workflows,
                    project_slug_map,
                    register_mcp,
                    &custom.id,
                    mcp_command,
                    &mut rules,
                    &mut mcp,
                    &mut slash_specs,
                )?;
                if rules.is_empty() && mcp.is_none() && slash_specs.is_empty() {
                    return Err(WpError::Validation(format!(
                        "custom client '{}' has neither rule_file_path, skills_dir, nor mcp_config_path configured",
                        custom.id
                    )));
                }
                return Ok((rules, mcp, slash_specs, Vec::new()));
            }

            let adapters =
                crate::client_registry::resolve_all_client_adapters(Some(conn), data_root, roots);
            if let Some(adapter) = adapters.into_iter().find(|a| a.id == lower) {
                let mut rules = Vec::new();
                if let Some(ref rpath) = adapter.rule_file_path {
                    let format = if adapter.rule_format == "dedicated_file" {
                        RuleSyncFormat::DedicatedFile
                    } else {
                        RuleSyncFormat::MarkdownManaged
                    };
                    rules.push(RuleTargetSpec {
                        target_path: rpath.clone(),
                        format,
                    });
                }
                let mcp = if register_mcp {
                    adapter.mcp_config_path.map(|mpath| {
                        let fmt = match adapter.mcp_config_format.as_deref() {
                            Some("toml_mcp_servers") => WorkflowMcpFormat::Toml,
                            Some("opencode_mcp") => WorkflowMcpFormat::OpenCodeJson,
                            _ => WorkflowMcpFormat::Json,
                        };
                        McpTargetSpec {
                            target_path: mpath,
                            format: fmt,
                            codex_agents_sync: None,
                        }
                    })
                } else {
                    None
                };
                let slash_specs = adapter
                    .skills_dir
                    .map(|sdir| {
                        build_skill_slash_specs(
                            &sdir,
                            all_workflows,
                            project_slug_map,
                            &adapter.id,
                            mcp_command,
                        )
                    })
                    .unwrap_or_default();
                if rules.is_empty() && mcp.is_none() && slash_specs.is_empty() {
                    if !adapter.detected {
                        return Err(WpError::NotFound(format!(
                            "client '{}' is not detected or configured yet",
                            adapter.id
                        )));
                    }
                    return Err(WpError::Validation(format!(
                        "client '{}' has no rule, skill, or MCP config path configured yet; click '配置路径' to set one",
                        adapter.name
                    )));
                }
                return Ok((rules, mcp, slash_specs, Vec::new()));
            }

            Err(WpError::NotFound(format!(
                "custom client '{lower}' not found"
            )))
        }
    }
}

fn resolve_custom_target_path(
    raw: &str,
    use_system_defaults: bool,
    field: &str,
) -> WpResult<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WpError::Validation(format!("{field} cannot be empty")));
    }

    let expanded = if let Some(rest) = trimmed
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
            return Err(WpError::PathSafety(format!(
                "{field} has invalid home-relative path: '{trimmed}'"
            )));
        }
        if !use_system_defaults {
            return Err(WpError::Config(format!(
                "cannot expand '~/' in {field} when use_system_defaults is false"
            )));
        }
        let home = system_home_dir().ok_or_else(|| {
            WpError::Config(format!(
                "cannot resolve system home directory for {field} '{trimmed}'"
            ))
        })?;
        home.join(rest)
    } else {
        PathBuf::from(trimmed)
    };

    if !expanded.is_absolute() {
        return Err(WpError::PathSafety(format!(
            "{field} must be an absolute path or '~/...': '{trimmed}'"
        )));
    }
    if expanded
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(WpError::PathSafety(format!(
            "{field} cannot contain '..' traversal: '{trimmed}'"
        )));
    }
    if is_protected_xdt_path(&expanded) {
        return Err(WpError::PathSafety(format!(
            "refusing to target protected file '{}'",
            expanded.display()
        )));
    }
    Ok(expanded)
}

fn validate_writable_target(target_path: &Path, kind_label: &str) -> WpResult<()> {
    if is_protected_xdt_path(target_path) {
        return Err(WpError::PathSafety(format!(
            "refusing to modify protected file '{}'",
            target_path.display()
        )));
    }
    if let Some(parent) = target_path.parent() {
        if path_or_ancestor_is_non_dir(parent) {
            return Err(WpError::Validation(format!(
                "{kind_label} target parent '{}' points to an existing non-directory path",
                parent.display()
            )));
        }
    }
    if let Ok(smeta) = std::fs::symlink_metadata(target_path) {
        let target_meta = std::fs::metadata(target_path);
        if smeta.is_dir() || target_meta.as_ref().is_ok_and(|m| m.is_dir()) {
            return Err(WpError::Validation(format!(
                "{kind_label} target '{}' exists and is a directory",
                target_path.display()
            )));
        }
        if target_meta.is_err() {
            return Err(WpError::Validation(format!(
                "{kind_label} target '{}' is a dangling symlink or reparse point",
                target_path.display()
            )));
        }
        if is_reparse_or_symlink(&smeta) {
            return Err(WpError::PathSafety(format!(
                "{kind_label} target '{}' cannot be a symlink or reparse point",
                target_path.display()
            )));
        }
    }
    Ok(())
}

fn read_existing_bytes(target_path: &Path) -> WpResult<Option<Vec<u8>>> {
    match std::fs::symlink_metadata(target_path) {
        Ok(smeta) => {
            if is_reparse_or_symlink(&smeta) {
                return Err(WpError::PathSafety(format!(
                    "sync target '{}' cannot be a symlink or reparse point",
                    target_path.display()
                )));
            }
            Ok(Some(std::fs::read(target_path)?))
        }
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                || target_path
                    .parent()
                    .is_some_and(path_or_ancestor_is_non_dir) =>
        {
            Ok(None)
        }
        Err(err) => Err(err.into()),
    }
}

struct RouterClientTarget {
    client_id: String,
    name: String,
    detected: bool,
    command_specs: Vec<(PathBuf, SlashCommandFormat, String)>,
    mcp_path: Option<(PathBuf, WorkflowMcpFormat)>,
}

fn resolve_router_client_targets(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> Vec<RouterClientTarget> {
    let adapters =
        crate::client_registry::resolve_all_client_adapters(Some(conn), data_root, roots);
    let adapter_detected = |id: &str| {
        adapters
            .iter()
            .find(|a| a.id == id)
            .is_some_and(|a| a.detected)
    };
    let mut out = Vec::new();

    // 1. Antigravity (+ T3 skill dir when present)
    {
        let t3_root = effective_t3_root(data_root, roots);
        let t3_detected = adapter_detected("t3") || t3_root.is_dir();
        let ag_detected = adapter_detected("antigravity") || t3_detected;
        let mut cmds = Vec::new();
        let mut mcp_path = None;
        if let Some(ref gemini_root) = roots.gemini_root {
            cmds.push((
                gemini_root
                    .join("config")
                    .join("skills")
                    .join("wf-skill")
                    .join("SKILL.md"),
                SlashCommandFormat::SkillMarkdown,
                "antigravity".to_string(),
            ));
            mcp_path = Some((
                gemini_root.join("config").join("mcp_config.json"),
                WorkflowMcpFormat::Json,
            ));
        }
        if t3_root.is_dir() || roots.t3_export_dir.is_some() {
            cmds.push((
                t3_root.join("skills").join("wf-skill").join("SKILL.md"),
                SlashCommandFormat::SkillMarkdown,
                "t3".to_string(),
            ));
        }
        out.push(RouterClientTarget {
            client_id: "antigravity".to_string(),
            name: "Antigravity / T3".to_string(),
            detected: ag_detected,
            command_specs: cmds,
            mcp_path,
        });
    }

    // 2. Codex
    {
        let mut cmds = Vec::new();
        let mut mcp_path = None;
        if let Some(ref codex_home) = roots.codex_home {
            cmds.push((
                codex_home.join("skills").join("wf-skill").join("SKILL.md"),
                SlashCommandFormat::SkillMarkdown,
                "codex".to_string(),
            ));
            mcp_path = Some((codex_home.join("config.toml"), WorkflowMcpFormat::Toml));
        }
        out.push(RouterClientTarget {
            client_id: "codex".to_string(),
            name: "Codex".to_string(),
            detected: adapter_detected("codex"),
            command_specs: cmds,
            mcp_path,
        });
    }

    // 3. OpenCode
    {
        let opencode_adapter = adapters.iter().find(|a| a.id == "opencode");
        let opencode_base = opencode_adapter.and_then(|a| {
            a.mcp_config_path
                .as_ref()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf)
                .or_else(|| {
                    a.skills_dir
                        .as_ref()
                        .and_then(|p| p.parent())
                        .map(Path::to_path_buf)
                })
        });
        let mut cmds = Vec::new();
        let mut mcp_path = None;
        if let Some(base) = opencode_base {
            cmds.push((
                base.join("commands").join("wf-skill.md"),
                SlashCommandFormat::ClaudeCommandMarkdown,
                "opencode".to_string(),
            ));
            cmds.push((
                base.join("skills").join("wf-skill").join("SKILL.md"),
                SlashCommandFormat::SkillMarkdown,
                "opencode".to_string(),
            ));
            mcp_path = Some((base.join("opencode.json"), WorkflowMcpFormat::OpenCodeJson));
        }
        out.push(RouterClientTarget {
            client_id: "opencode".to_string(),
            name: "OpenCode".to_string(),
            detected: opencode_adapter.is_some_and(|a| a.detected),
            command_specs: cmds,
            mcp_path,
        });
    }

    // 4. Claude Code
    {
        let mut cmds = Vec::new();
        let mut mcp_path = None;
        if let Some(ref claude_home) = roots.claude_home {
            cmds.push((
                claude_home.join("commands").join("wf-skill.md"),
                SlashCommandFormat::ClaudeCommandMarkdown,
                "claude".to_string(),
            ));
            cmds.push((
                claude_home.join("skills").join("wf-skill").join("SKILL.md"),
                SlashCommandFormat::SkillMarkdown,
                "claude".to_string(),
            ));
        }
        if let Some(ref json_path) = roots.claude_json_path {
            mcp_path = Some((json_path.clone(), WorkflowMcpFormat::Json));
        }
        out.push(RouterClientTarget {
            client_id: "claude".to_string(),
            name: "Claude Code".to_string(),
            detected: adapter_detected("claude"),
            command_specs: cmds,
            mcp_path,
        });
    }

    out
}

fn build_router_status_from_targets(
    data_root: &Path,
    targets: &[RouterClientTarget],
) -> WpResult<WfSkillRouterStatusResponse> {
    let cfg = crate::config::AppConfig::load_or_create(data_root)?;
    let (_, decisions_model, key_opt) = cfg.effective_decisions_config();
    let clients = targets
        .iter()
        .map(|t| {
            let command_installed =
                !t.command_specs.is_empty() && t.command_specs.iter().all(|(p, _, _)| p.is_file());
            let mcp_registered = t.mcp_path.as_ref().is_some_and(|(p, fmt)| match fmt {
                WorkflowMcpFormat::Toml => is_mcp_registered_in_file(p, true, false),
                WorkflowMcpFormat::OpenCodeJson => is_mcp_registered_in_file(p, false, true),
                WorkflowMcpFormat::Json => is_mcp_registered_in_file(p, false, false),
            });
            WfSkillClientStatusDto {
                client_id: t.client_id.clone(),
                name: t.name.clone(),
                detected: t.detected,
                command_installed,
                mcp_registered,
                command_paths: t
                    .command_specs
                    .iter()
                    .map(|(p, _, _)| strip_verbatim_prefix(p))
                    .collect(),
                mcp_config_path: t.mcp_path.as_ref().map(|(p, _)| strip_verbatim_prefix(p)),
            }
        })
        .collect();
    Ok(WfSkillRouterStatusResponse {
        decisions_configured: key_opt.is_some(),
        decisions_model,
        clients,
    })
}

pub fn get_wf_skill_router_status(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> WpResult<WfSkillRouterStatusResponse> {
    let targets = resolve_router_client_targets(conn, data_root, roots);
    build_router_status_from_targets(data_root, &targets)
}

pub fn sync_wf_skill_router(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: SyncWfSkillRouterRequest,
) -> WpResult<SyncWfSkillRouterResponse> {
    let _sync_lock = if !req.dry_run {
        Some(acquire_sync_file_lock(data_root)?)
    } else {
        None
    };

    let targets = resolve_router_client_targets(conn, data_root, roots);
    let mut selected_ids: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for raw in &req.client_ids {
        let norm = crate::client_registry::normalize_builtin_alias(raw);
        let mapped = if norm == "t3" {
            "antigravity".to_string()
        } else {
            norm
        };
        if !mapped.is_empty() && seen.insert(mapped.clone()) {
            selected_ids.push(mapped);
        }
    }
    if selected_ids.is_empty() {
        for t in &targets {
            if t.detected && seen.insert(t.client_id.clone()) {
                selected_ids.push(t.client_id.clone());
            }
        }
    }
    if selected_ids.is_empty() {
        return Err(WpError::Validation(
            "no detected target clients available for /wf-skill sync".to_string(),
        ));
    }

    let command = req
        .command_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(resolve_default_mcp_command);
    let args = vec!["--data-dir".to_string(), strip_verbatim_prefix(data_root)];

    let mut claimed: HashMap<String, ClaimedTarget> = HashMap::new();
    let mut all_writes: Vec<PreparedFileWrite> = Vec::new();
    let mut synced_clients = Vec::new();

    for cid in &selected_ids {
        let Some(target) = targets.iter().find(|t| t.client_id == *cid) else {
            return Err(WpError::NotFound(format!(
                "unsupported /wf-skill sync client '{cid}'"
            )));
        };
        if target.command_specs.is_empty() && target.mcp_path.is_none() {
            return Err(WpError::Config(format!(
                "client '{}' has no skills or MCP path configured",
                target.name
            )));
        }
        synced_clients.push(target.client_id.clone());

        for (cmd_path, fmt, cmd_client) in &target.command_specs {
            validate_writable_target(cmd_path, "wf-skill command")?;
            let existing = read_existing_bytes(cmd_path)?;
            let desired = render_wf_skill_command(*fmt, cmd_client, &command).into_bytes();
            let changed = existing.as_deref() != Some(desired.as_slice());
            claim_target_write(
                &mut claimed,
                &mut all_writes,
                &target.client_id,
                cmd_path.clone(),
                TargetWriteKind::SlashCommand(*fmt),
                desired,
                changed,
            )?;
        }

        if let Some((ref mcp_path, fmt)) = target.mcp_path {
            validate_writable_target(mcp_path, "MCP config")?;
            let existing = read_existing_bytes(mcp_path)?;
            let rendered = match fmt {
                WorkflowMcpFormat::Json => {
                    render_json_mcp_config(existing.as_deref(), &command, &args)?
                }
                WorkflowMcpFormat::Toml => {
                    render_toml_mcp_config(existing.as_deref(), &command, &args)?
                }
                WorkflowMcpFormat::OpenCodeJson => {
                    render_opencode_mcp_config(existing.as_deref(), &command, &args)?
                }
            };
            let desired = rendered.into_bytes();
            let changed = existing.as_deref() != Some(desired.as_slice());
            claim_target_write(
                &mut claimed,
                &mut all_writes,
                &target.client_id,
                mcp_path.clone(),
                TargetWriteKind::Mcp(fmt),
                desired,
                changed,
            )?;
        }
    }

    let mut backup_id = String::new();
    let mut applied_files = Vec::new();
    let pending: Vec<&PreparedFileWrite> = all_writes.iter().filter(|w| w.changed).collect();

    if !req.dry_run && !pending.is_empty() {
        let backup_specs: Vec<BackupTargetSpec> = pending
            .iter()
            .map(|w| BackupTargetSpec {
                client: w.client_id.clone(),
                target_path: w.target_path.clone(),
            })
            .collect();
        backup_id = create_backup_batch(conn, data_root, "wf_skill_router", &backup_specs)?;
        for (written_count, item) in pending.iter().enumerate() {
            if let Err(err) = atomic_write_bytes(&item.target_path, &item.new_bytes) {
                let _ = rollback_partial_batch(conn, &backup_id, written_count);
                return Err(err);
            }
            applied_files.push(strip_verbatim_prefix(&item.target_path));
        }
    } else if req.dry_run {
        applied_files = pending
            .iter()
            .map(|w| strip_verbatim_prefix(&w.target_path))
            .collect();
    }

    let status = build_router_status_from_targets(data_root, &targets)?;
    Ok(SyncWfSkillRouterResponse {
        dry_run: req.dry_run,
        backup_id,
        synced_clients,
        applied_files,
        status,
    })
}

fn is_regular_non_symlink_file(path: &Path) -> bool {
    let Ok(smeta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    !smeta.is_dir() && !is_reparse_or_symlink(&smeta) && !is_protected_xdt_path(path)
}

fn file_looks_like_workflow_artifact(path: &Path, markers: &[&str]) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    markers.iter().any(|m| text.contains(m))
}

pub fn clear_all_workflows(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> WpResult<ClearAllWorkflowsResponse> {
    let _sync_lock = acquire_sync_file_lock(data_root)?;
    let all_workflows = list_workflows(conn, None)?;
    let deleted_workflows = all_workflows.len();

    let mut rule_candidates: Vec<(String, PathBuf, bool)> = Vec::new();
    if let Some(ref g) = roots.gemini_root {
        rule_candidates.push(("antigravity".to_string(), g.join("GEMINI.md"), false));
    }
    if let Some(ref c) = roots.codex_home {
        rule_candidates.push(("codex".to_string(), c.join("AGENTS.md"), false));
    }
    if let Some(ref cl) = roots.claude_home {
        rule_candidates.push(("claude".to_string(), cl.join("CLAUDE.md"), false));
    }
    let t3_root = effective_t3_root(data_root, roots);
    rule_candidates.push((
        "t3".to_string(),
        t3_root.join("work-platform-rules.md"),
        true,
    ));
    if let Some(ref ch) = roots.cindy_home {
        rule_candidates.push(("cindy".to_string(), ch.join("AGENTS.md"), false));
    }
    if let Some(ref cg) = roots.cindy_global_home {
        rule_candidates.push(("cindy_global".to_string(), cg.join("AGENTS.md"), false));
    }
    for wf in &all_workflows {
        for (_, proj_dir) in resolve_bound_project_paths(conn, 30, wf) {
            rule_candidates.push((
                "project".to_string(),
                proj_dir
                    .join(".agent")
                    .join("rules")
                    .join("work-platform.md"),
                true,
            ));
        }
    }
    let adapters =
        crate::client_registry::resolve_all_client_adapters(Some(conn), data_root, roots);
    for ad in &adapters {
        if let Some(ref rpath) = ad.rule_file_path {
            rule_candidates.push((
                ad.id.clone(),
                rpath.clone(),
                ad.rule_format == "dedicated_file",
            ));
        }
    }

    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut writes: Vec<(String, PathBuf, Vec<u8>)> = Vec::new();
    let mut removals: Vec<(String, PathBuf)> = Vec::new();

    for (cid, path, remove_if_empty) in rule_candidates {
        let key = normalize_path_key(&strip_verbatim_prefix(&path));
        if !seen_paths.insert(key) || !is_regular_non_symlink_file(&path) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let cleaned = remove_managed_block(&raw, ManagedScope::WorkflowRules);
        if cleaned != raw {
            if remove_if_empty && cleaned.trim().is_empty() {
                removals.push((cid, path));
            } else {
                writes.push((cid, path, cleaned.into_bytes()));
            }
        }
    }

    let known_slugs: HashSet<String> = all_workflows
        .iter()
        .map(|w| w.command_slug.clone())
        .filter(|s| !s.is_empty() && s != "wf-skill")
        .collect();

    let mut skill_roots: Vec<(String, PathBuf)> = Vec::new();
    if let Some(ref g) = roots.gemini_root {
        skill_roots.push(("antigravity".to_string(), g.join("config").join("skills")));
    }
    if let Some(ref c) = roots.codex_home {
        skill_roots.push(("codex".to_string(), c.join("skills")));
    }
    skill_roots.push(("t3".to_string(), t3_root.join("skills")));
    if let Some(ref ch) = roots.cindy_home {
        skill_roots.push(("cindy".to_string(), ch.join("skills")));
    }
    if let Some(ref cg) = roots.cindy_global_home {
        skill_roots.push(("cindy_global".to_string(), cg.join("skills")));
    }
    for ad in &adapters {
        if let Some(ref sdir) = ad.skills_dir {
            skill_roots.push((ad.id.clone(), sdir.clone()));
        }
    }

    let mut push_removal = |cid: &str, p: PathBuf| {
        let key = normalize_path_key(&strip_verbatim_prefix(&p));
        if seen_paths.insert(key) && is_regular_non_symlink_file(&p) {
            removals.push((cid.to_string(), p));
        }
    };

    for (cid, sroot) in skill_roots {
        if !sroot.is_dir() {
            continue;
        }
        push_removal(&cid, sroot.join("workflow").join("SKILL.md"));
        for slug in &known_slugs {
            push_removal(&cid, sroot.join(slug).join("SKILL.md"));
        }
        if let Ok(entries) = std::fs::read_dir(&sroot) {
            for ent in entries.flatten() {
                let dpath = ent.path();
                let Some(dname) = dpath.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !dpath.is_dir() || dname == "wf-skill" || !dname.starts_with("wf-") {
                    continue;
                }
                let smd = dpath.join("SKILL.md");
                if is_regular_non_symlink_file(&smd)
                    && file_looks_like_workflow_artifact(
                        &smd,
                        &["# Work Flow 专属工作流：", "wf_workflow("],
                    )
                {
                    push_removal(&cid, smd);
                }
            }
        }
    }

    let mut cmd_roots: Vec<(String, PathBuf)> = Vec::new();
    if let Some(ref cl) = roots.claude_home {
        cmd_roots.push(("claude".to_string(), cl.join("commands")));
    }
    if let Some(op_dir) = adapters
        .iter()
        .find(|a| a.id == "opencode")
        .and_then(|a| a.skills_dir.as_ref())
        .and_then(|s| s.parent())
    {
        cmd_roots.push(("opencode".to_string(), op_dir.join("commands")));
    }
    for (cid, croot) in cmd_roots {
        if !croot.is_dir() {
            continue;
        }
        push_removal(&cid, croot.join("workflow.md"));
        for slug in &known_slugs {
            push_removal(&cid, croot.join(format!("{slug}.md")));
        }
        if let Ok(entries) = std::fs::read_dir(&croot) {
            for ent in entries.flatten() {
                let fpath = ent.path();
                let Some(fname) = fpath.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !fname.starts_with("wf-") || fname == "wf-skill.md" || !fname.ends_with(".md") {
                    continue;
                }
                if is_regular_non_symlink_file(&fpath)
                    && file_looks_like_workflow_artifact(
                        &fpath,
                        &["# Work Flow 专属工作流：", "wf_workflow("],
                    )
                {
                    push_removal(&cid, fpath);
                }
            }
        }
    }

    // Native subagent/workflow artifacts
    if let Some(ref c) = roots.codex_home {
        let dir = c.join("agents");
        if dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for ent in entries.flatten() {
                    let p = ent.path();
                    let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if fname.starts_with("wf-")
                        && fname.ends_with(".toml")
                        && is_regular_non_symlink_file(&p)
                        && file_looks_like_workflow_artifact(&p, &["Work Flow 子代理："])
                    {
                        push_removal("codex", p);
                    }
                }
            }
        }
        let cfg_path = c.join("config.toml");
        if is_regular_non_symlink_file(&cfg_path) {
            if let Ok(raw) = std::fs::read(&cfg_path) {
                if let Ok(Some(cleaned)) = remove_managed_codex_agent_roles(&raw) {
                    writes.push(("codex".to_string(), cfg_path, cleaned.into_bytes()));
                }
            }
        }
    }
    if let Some(ref cl) = roots.claude_home {
        let dir = cl.join("agents");
        if dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for ent in entries.flatten() {
                    let p = ent.path();
                    let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if fname.starts_with("wf-")
                        && fname.ends_with(".md")
                        && is_regular_non_symlink_file(&p)
                        && file_looks_like_workflow_artifact(&p, &["## 工作流协同规则"])
                    {
                        push_removal("claude", p);
                    }
                }
            }
        }
    }
    if let Some(ref g) = roots.gemini_root {
        let dir = g.join("config").join("global_workflows");
        if dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for ent in entries.flatten() {
                    let p = ent.path();
                    let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if fname.starts_with("wf-")
                        && fname.ends_with(".md")
                        && is_regular_non_symlink_file(&p)
                        && file_looks_like_workflow_artifact(&p, &["# Work Flow 专属工作流："])
                    {
                        push_removal("antigravity", p);
                    }
                }
            }
        }
    }
    {
        let dir = t3_root.join("workflows");
        if dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for ent in entries.flatten() {
                    let p = ent.path();
                    let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if fname.starts_with("wf-")
                        && fname.ends_with(".json")
                        && is_regular_non_symlink_file(&p)
                        && file_looks_like_workflow_artifact(
                            &p,
                            &["\"workflowId\"", "\"executionRules\""],
                        )
                    {
                        push_removal("t3", p);
                    }
                }
            }
        }
    }

    let mut backup_id = String::new();
    let mut backup_specs: Vec<BackupTargetSpec> = Vec::with_capacity(writes.len() + removals.len());
    for (cid, p, _) in &writes {
        backup_specs.push(BackupTargetSpec {
            client: cid.clone(),
            target_path: p.clone(),
        });
    }
    for (cid, p) in &removals {
        backup_specs.push(BackupTargetSpec {
            client: cid.clone(),
            target_path: p.clone(),
        });
    }

    let mut modified_files = Vec::with_capacity(writes.len());
    let mut removed_files = Vec::with_capacity(removals.len());

    if !backup_specs.is_empty() {
        backup_id = create_backup_batch(conn, data_root, "workflow_clear_all", &backup_specs)?;
        let mut applied_count = 0usize;
        for (_, path, bytes) in &writes {
            if let Err(err) = atomic_write_bytes(path, bytes) {
                let _ = rollback_partial_batch(conn, &backup_id, applied_count);
                return Err(err);
            }
            applied_count += 1;
            modified_files.push(strip_verbatim_prefix(path));
        }
        for (_, path) in &removals {
            if let Err(err) = std::fs::remove_file(path) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    let _ = rollback_partial_batch(conn, &backup_id, applied_count);
                    return Err(err.into());
                }
            }
            applied_count += 1;
            removed_files.push(strip_verbatim_prefix(path));
        }
        cleanup_empty_workflow_skill_dirs(&removed_files);
    }

    crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let db_res = (|| -> WpResult<()> {
        conn.execute("DELETE FROM workflow_sync_batches", [])?;
        conn.execute("DELETE FROM workflow_project_bindings", [])?;
        conn.execute("DELETE FROM workflow_subagents", [])?;
        conn.execute("DELETE FROM workflows", [])?;
        Ok(())
    })();
    match db_res {
        Ok(()) => {
            if let Err(err) = conn.execute_batch("COMMIT;") {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err.into());
            }
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(err);
        }
    }

    Ok(ClearAllWorkflowsResponse {
        deleted_workflows,
        modified_files,
        removed_files,
        backup_id,
    })
}
