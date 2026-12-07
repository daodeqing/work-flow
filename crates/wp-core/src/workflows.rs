use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use uuid::Uuid;

use crate::capsule::generate_handoff_capsule;
use crate::dto::mcp::{
    WorkflowGetForProjectInput, WorkflowGetForProjectOutput, WorkflowGetInput, WorkflowGetOutput,
    WorkflowListInput, WorkflowListOutput,
};
use crate::dto::projects::ProjectDto;
use crate::dto::workflows::{
    CloneWorkflowRequest, CreateWorkflowRequest, CustomClientEntry, CustomModelEntry,
    GenerateWorkflowLaunchPromptRequest, SetWorkflowProjectsRequest, UpdateWorkflowRequest,
    UpsertCustomClientRequest, UpsertCustomModelRequest, WorkflowConfig,
    WorkflowLaunchPromptResponse, WorkflowPlannerConfig, WorkflowSubagentConfig,
    WorkflowSubagentInput,
};
use crate::error::{WpError, WpResult};
use crate::projects::{resolve_project, to_summary_ref};
use crate::sync::managed_block::{is_xdt_managed_marker_file, validate_no_managed_markers};
use crate::workspace::{slugify, validate_slug};

pub const BUILTIN_WORKFLOW_ID: &str = "builtin-master-fullstack-review";
pub const BUILTIN_WORKFLOW_DEFAULT_NAME: &str =
    "主控统筹 + 全栈实现 + 跨模型独立复核 + 周期检查（参考模板）";
const MAX_WORKFLOW_SLUG_BODY_CHARS: usize = 20;

fn compute_base_command_slug(id: &str, name: &str) -> String {
    let trimmed_name = name.trim();
    if id == BUILTIN_WORKFLOW_ID
        && (trimmed_name == BUILTIN_WORKFLOW_DEFAULT_NAME
            || (trimmed_name.contains("主控统筹") && trimmed_name.contains("参考模板")))
    {
        return "wf-默认模板".to_string();
    }

    let mut body = String::new();
    let mut prev_dash = false;
    for ch in trimmed_name.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                body.push(lower);
            }
            prev_dash = false;
        } else if !body.is_empty() && !prev_dash {
            body.push('-');
            prev_dash = true;
        }
    }

    let trimmed_body = body.trim_matches('-');
    let stripped_body = trimmed_body
        .strip_prefix("wf-")
        .filter(|rest| !rest.is_empty())
        .unwrap_or(trimmed_body);
    let capped: String = stripped_body
        .chars()
        .take(MAX_WORKFLOW_SLUG_BODY_CHARS)
        .collect();
    let final_body = capped.trim_matches('-');

    if final_body.is_empty() {
        let short_id: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let fallback = if short_id.is_empty() {
            "custom".to_string()
        } else {
            short_id
        };
        format!("wf-{fallback}")
    } else {
        format!("wf-{final_body}")
    }
}

pub fn compute_workflow_command_slug(wf: &WorkflowConfig) -> String {
    compute_base_command_slug(&wf.id, &wf.name)
}

fn compute_all_workflow_command_slugs(conn: &Connection) -> WpResult<HashMap<String, String>> {
    let mut stmt = conn.prepare(
        "SELECT id, name
         FROM workflows
         ORDER BY is_builtin DESC, created_at ASC, id ASC",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut used: HashSet<String> = HashSet::with_capacity(rows.len());
    let mut map: HashMap<String, String> = HashMap::with_capacity(rows.len());

    for (id, name) in rows {
        let base = compute_base_command_slug(&id, &name);
        let slug = if used.insert(base.clone()) {
            base
        } else {
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{base}-{suffix}");
                if used.insert(candidate.clone()) {
                    break candidate;
                }
                suffix += 1;
            }
        };
        map.insert(id, slug);
    }

    Ok(map)
}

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

pub fn builtin_reference_workflow_seed() -> WorkflowConfig {
    WorkflowConfig {
        id: BUILTIN_WORKFLOW_ID.to_string(),
        name: BUILTIN_WORKFLOW_DEFAULT_NAME.to_string(),
        command_slug: "wf-默认模板".to_string(),
        description: "内置可编辑默认参考工作流：先提交任务计划、验收标准和规范到主分支；在隔离工作副本和临时分支开发并交付实际测试证据；前后端分别由全新只读检查子代理独立审核；每 4–5 个任务做一次全局只读清理检查并核实真问题后再修复；全部通过后主控重跑全量测试与界面/关键流程实测再合并主分支、保留归档分支记录并更新文档。".to_string(),
        is_builtin: true,
        planner: WorkflowPlannerConfig {
            client_id: "claude".to_string(),
            model_id: String::new(),
            reasoning_effort: "high".to_string(),
            custom_params: String::new(),
            responsibility: "主控统筹规划：拆解任务并先提交任务计划、验收标准和规范到主分支；为写代码任务分配隔离的工作副本和临时分支；协调全栈实现与跨模型只读复核；每完成 4–5 个任务安排全局只读清理检查并核实真问题；全部通过后重跑全量测试与界面/关键流程实测，确认无误再合并主分支、保留归档分支记录并更新文档。".to_string(),
        },
        subagents: vec![
            WorkflowSubagentConfig {
                id: "builtin-sub-fullstack-impl".to_string(),
                sort_order: 1,
                name: "全栈实现执行者".to_string(),
                responsibility: "在隔离的工作副本和临时分支中完成前后端代码实现，不互相干扰；交付时必须附上实际运行测试的命令和结果；同一任务返工继续用原对话，新任务开新对话隔离上下文。".to_string(),
                is_readonly: false,
                client_id: "codex".to_string(),
                model_id: String::new(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
            },
            WorkflowSubagentConfig {
                id: "builtin-sub-frontend-review".to_string(),
                sort_order: 2,
                name: "前端只读检查子代理".to_string(),
                responsibility: "在全新对话中以只读模式（不改代码，优先使用跨模型独立视角）独立审核前端改动、交互体验、通俗文案与界面规范；发现问题退回原执行者修改并再次复核。".to_string(),
                is_readonly: true,
                client_id: "claude".to_string(),
                model_id: String::new(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
            },
            WorkflowSubagentConfig {
                id: "builtin-sub-backend-review".to_string(),
                sort_order: 3,
                name: "后端只读检查子代理".to_string(),
                responsibility: "在全新对话中以只读模式（不改代码，优先使用跨模型独立视角）独立审核后端改动、架构解耦、数据安全与测试有效性；发现问题退回原执行者修改并再次复核。".to_string(),
                is_readonly: true,
                client_id: "codex".to_string(),
                model_id: String::new(),
                reasoning_effort: "xhigh".to_string(),
                custom_params: String::new(),
            },
            WorkflowSubagentConfig {
                id: "builtin-sub-periodic-cleanup".to_string(),
                sort_order: 4,
                name: "周期全局清理检查".to_string(),
                responsibility: "每完成 4–5 个任务做一次全局只读清理检查，排查死代码、重复代码、无用资源与遗留配置并输出问题清单。".to_string(),
                is_readonly: true,
                client_id: "codex".to_string(),
                model_id: String::new(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
            },
            WorkflowSubagentConfig {
                id: "builtin-sub-cleanup-verifier".to_string(),
                sort_order: 5,
                name: "清理问题核实官".to_string(),
                responsibility: "以只读模式对照真实调用链逐条核实周期清理检查发现的问题，区分真问题与误报，核实真问题后再派工修复。".to_string(),
                is_readonly: true,
                client_id: "claude".to_string(),
                model_id: String::new(),
                reasoning_effort: "high".to_string(),
                custom_params: String::new(),
            },
        ],
        execution_rules: "1. 先提交任务计划、验收标准和规范到主分支；\n2. 写代码在隔离的工作副本和临时分支中进行，不互相干扰；\n3. 交付时必须附上实际运行测试的命令和结果；\n4. 同一任务返工继续用原对话，新任务开新对话隔离上下文；\n5. 前端与后端改动分别由全新的只读检查子代理独立审核，发现问题退回原执行者修改并再次复核；\n6. 每完成 4–5 个任务做一次全局只读清理检查（查死代码、重复代码、无用资源等，核实真问题后再派工修复）；\n7. 全部通过后由主控重跑全量测试与界面/关键流程实测，确认无误再合并主分支、保留归档分支记录并更新文档。".to_string(),
        bound_project_ids: Vec::new(),
        synced_clients: Vec::new(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn validate_text_field(
    raw: &str,
    field: &str,
    min_chars: usize,
    max_chars: usize,
    disallow_control: bool,
) -> WpResult<String> {
    let trimmed = raw.trim().to_string();
    let count = trimmed.chars().count();
    if count < min_chars || count > max_chars {
        if min_chars == 0 {
            return Err(WpError::Validation(format!(
                "{field} cannot exceed {max_chars} chars"
            )));
        }
        return Err(WpError::Validation(format!(
            "{field} must be {min_chars}..={max_chars} chars"
        )));
    }
    if disallow_control && trimmed.chars().any(|c| c.is_control()) {
        return Err(WpError::Validation(format!(
            "{field} cannot contain control characters"
        )));
    }
    validate_no_managed_markers(&trimmed, field)?;
    Ok(trimmed)
}

fn validate_planner(mut planner: WorkflowPlannerConfig) -> WpResult<WorkflowPlannerConfig> {
    planner.client_id = validate_text_field(&planner.client_id, "planner.client_id", 1, 64, true)?;
    planner.model_id = validate_text_field(&planner.model_id, "planner.model_id", 0, 200, true)?;
    planner.reasoning_effort = validate_text_field(
        &planner.reasoning_effort,
        "planner.reasoning_effort",
        0,
        64,
        true,
    )?;
    planner.custom_params = validate_text_field(
        &planner.custom_params,
        "planner.custom_params",
        0,
        4000,
        false,
    )?;
    planner.responsibility = validate_text_field(
        &planner.responsibility,
        "planner.responsibility",
        0,
        4000,
        false,
    )?;
    Ok(planner)
}

fn validate_subagents(
    inputs: Vec<WorkflowSubagentInput>,
    planner_client_id: &str,
) -> WpResult<Vec<WorkflowSubagentConfig>> {
    if inputs.len() > 64 {
        return Err(WpError::Validation(
            "workflow cannot have more than 64 subagents".to_string(),
        ));
    }
    let normalized_client =
        validate_text_field(planner_client_id, "planner.client_id", 1, 64, true)?;
    let mut seen_ids = HashSet::new();
    let mut out = Vec::with_capacity(inputs.len());
    for (idx, sub) in inputs.into_iter().enumerate() {
        let id = match sub.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw_id) => {
                if raw_id.chars().count() > 128 || raw_id.chars().any(|c| c.is_control()) {
                    return Err(WpError::Validation(
                        "subagent id must be 1..=128 non-control chars".to_string(),
                    ));
                }
                if seen_ids.insert(raw_id.to_string()) {
                    raw_id.to_string()
                } else {
                    Uuid::new_v4().to_string()
                }
            }
            None => {
                let gen_id = Uuid::new_v4().to_string();
                seen_ids.insert(gen_id.clone());
                gen_id
            }
        };
        let sort_order = sub.sort_order.unwrap_or((idx as i32) + 1);
        let name = validate_text_field(&sub.name, "subagent.name", 1, 120, true)?;
        let responsibility = validate_text_field(
            &sub.responsibility,
            "subagent.responsibility",
            0,
            4000,
            false,
        )?;
        // Enforce single-client alignment: subagents always inherit planner's selected client.
        if !sub.client_id.trim().is_empty() {
            let _ = validate_text_field(&sub.client_id, "subagent.client_id", 1, 64, true)?;
        }
        let client_id = normalized_client.clone();
        let model_id = validate_text_field(&sub.model_id, "subagent.model_id", 0, 200, true)?;
        let reasoning_effort = validate_text_field(
            &sub.reasoning_effort,
            "subagent.reasoning_effort",
            0,
            64,
            true,
        )?;
        let custom_params =
            validate_text_field(&sub.custom_params, "subagent.custom_params", 0, 4000, false)?;

        out.push(WorkflowSubagentConfig {
            id,
            sort_order,
            name,
            responsibility,
            is_readonly: sub.is_readonly,
            client_id,
            model_id,
            reasoning_effort,
            custom_params,
        });
    }
    out.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(out)
}

fn hydrate_workflows(
    conn: &Connection,
    rows: Vec<WorkflowConfig>,
) -> WpResult<Vec<WorkflowConfig>> {
    if rows.is_empty() {
        return Ok(rows);
    }

    let mut subagents_by_wf: HashMap<String, Vec<WorkflowSubagentConfig>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, workflow_id, sort_order, name, responsibility, is_readonly,
                    client_id, model_id, reasoning_effort, custom_params
             FROM workflow_subagents
             ORDER BY sort_order ASC, rowid ASC",
        )?;
        let iter = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                WorkflowSubagentConfig {
                    id: r.get(0)?,
                    sort_order: r.get(2)?,
                    name: r.get(3)?,
                    responsibility: r.get(4)?,
                    is_readonly: r.get::<_, i64>(5)? != 0,
                    client_id: r.get(6)?,
                    model_id: r.get(7)?,
                    reasoning_effort: r.get(8)?,
                    custom_params: r.get(9)?,
                },
            ))
        })?;
        for item in iter {
            let (wf_id, sub) = item?;
            subagents_by_wf.entry(wf_id).or_default().push(sub);
        }
    }

    let mut bindings_by_wf: HashMap<String, Vec<String>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT workflow_id, project_id
             FROM workflow_project_bindings
             ORDER BY created_at ASC, project_id ASC",
        )?;
        let iter = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for item in iter {
            let (wf_id, pid) = item?;
            bindings_by_wf.entry(wf_id).or_default().push(pid);
        }
    }

    let slug_by_wf = compute_all_workflow_command_slugs(conn)?;

    let mut out = rows;
    for wf in &mut out {
        wf.command_slug = slug_by_wf
            .get(&wf.id)
            .cloned()
            .unwrap_or_else(|| compute_workflow_command_slug(wf));
        if let Some(subs) = subagents_by_wf.remove(&wf.id) {
            wf.subagents = subs;
        }
        if let Some(pids) = bindings_by_wf.remove(&wf.id) {
            wf.bound_project_ids = pids;
        }
    }
    Ok(out)
}

fn row_to_workflow_base(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowConfig> {
    let synced_json: String = r.get(10)?;
    let synced_clients: Vec<String> = serde_json::from_str(&synced_json).unwrap_or_default();
    Ok(WorkflowConfig {
        id: r.get(0)?,
        name: r.get(1)?,
        command_slug: String::new(),
        description: r.get(2)?,
        is_builtin: r.get::<_, i64>(3)? != 0,
        planner: WorkflowPlannerConfig {
            client_id: r.get(4)?,
            model_id: r.get(5)?,
            reasoning_effort: r.get(6)?,
            custom_params: r.get(7)?,
            responsibility: r.get(8)?,
        },
        subagents: Vec::new(),
        execution_rules: r.get(9)?,
        bound_project_ids: Vec::new(),
        synced_clients,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

pub fn list_workflows(
    conn: &Connection,
    project_id: Option<&str>,
) -> WpResult<Vec<WorkflowConfig>> {
    let filter_pid = project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            resolve_project(conn, 7, raw)
                .map(|p| p.id)
                .unwrap_or_else(|_| raw.to_string())
        });

    let rows: Vec<WorkflowConfig> = if let Some(pid) = filter_pid {
        let mut stmt = conn.prepare(
            "SELECT w.id, w.name, w.description, w.is_builtin,
                    w.planner_client_id, w.planner_model_id, w.planner_reasoning_effort,
                    w.planner_custom_params, w.planner_responsibility,
                    w.execution_rules, w.synced_clients_json, w.created_at, w.updated_at
             FROM workflows w
             INNER JOIN workflow_project_bindings b ON b.workflow_id = w.id
             WHERE b.project_id = ?1
             ORDER BY w.is_builtin DESC, w.updated_at DESC, w.created_at DESC, w.id ASC",
        )?;
        let iter = stmt.query_map([pid], row_to_workflow_base)?;
        iter.collect::<Result<Vec<_>, _>>()?
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, name, description, is_builtin,
                    planner_client_id, planner_model_id, planner_reasoning_effort,
                    planner_custom_params, planner_responsibility,
                    execution_rules, synced_clients_json, created_at, updated_at
             FROM workflows
             ORDER BY is_builtin DESC, updated_at DESC, created_at DESC, id ASC",
        )?;
        let iter = stmt.query_map([], row_to_workflow_base)?;
        iter.collect::<Result<Vec<_>, _>>()?
    };

    hydrate_workflows(conn, rows)
}

pub fn get_workflow(conn: &Connection, workflow_id: &str) -> WpResult<WorkflowConfig> {
    let id = workflow_id.trim();
    if id.is_empty() {
        return Err(WpError::Validation(
            "workflow_id cannot be empty".to_string(),
        ));
    }
    let base: WorkflowConfig = conn
        .query_row(
            "SELECT id, name, description, is_builtin,
                    planner_client_id, planner_model_id, planner_reasoning_effort,
                    planner_custom_params, planner_responsibility,
                    execution_rules, synced_clients_json, created_at, updated_at
             FROM workflows
             WHERE id = ?1",
            [id],
            row_to_workflow_base,
        )
        .optional()?
        .ok_or_else(|| WpError::NotFound(format!("workflow '{id}' not found")))?;

    let mut hydrated = hydrate_workflows(conn, vec![base])?;
    Ok(hydrated.remove(0))
}

pub fn create_workflow(conn: &Connection, req: CreateWorkflowRequest) -> WpResult<WorkflowConfig> {
    let name = validate_text_field(&req.name, "workflow name", 1, 120, true)?;
    let description =
        validate_text_field(&req.description, "workflow description", 0, 2000, false)?;
    let planner = validate_planner(req.planner)?;
    let subagents = validate_subagents(req.subagents, &planner.client_id)?;
    let execution_rules =
        validate_text_field(&req.execution_rules, "execution_rules", 0, 64_000, false)?;

    let mut resolved_project_ids = Vec::new();
    let mut seen_projects = HashSet::new();
    for raw_pid in &req.bound_project_ids {
        let trimmed = raw_pid.trim();
        if trimmed.is_empty() {
            continue;
        }
        let proj = resolve_project(conn, 7, trimmed)?;
        if seen_projects.insert(proj.id.clone()) {
            resolved_project_ids.push(proj.id);
        }
    }

    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();

    crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<()> {
        for sub in &subagents {
            if let Some(owner_wf_id) = conn
                .query_row(
                    "SELECT workflow_id FROM workflow_subagents WHERE id = ?1 LIMIT 1",
                    [&sub.id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            {
                return Err(WpError::Conflict(format!(
                    "subagent id '{}' already belongs to workflow '{}'",
                    sub.id, owner_wf_id
                )));
            }
        }
        conn.execute(
            "INSERT INTO workflows (
                id, name, description, is_builtin,
                planner_client_id, planner_model_id, planner_reasoning_effort,
                planner_custom_params, planner_responsibility,
                execution_rules, synced_clients_json, created_at, updated_at
            ) VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, ?8, ?9, '[]', ?10, ?10)",
            params![
                id,
                name,
                description,
                planner.client_id,
                planner.model_id,
                planner.reasoning_effort,
                planner.custom_params,
                planner.responsibility,
                execution_rules,
                now,
            ],
        )?;

        for sub in &subagents {
            conn.execute(
                "INSERT INTO workflow_subagents (
                    id, workflow_id, sort_order, name, responsibility, is_readonly,
                    client_id, model_id, reasoning_effort, custom_params
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    sub.id,
                    id,
                    sub.sort_order,
                    sub.name,
                    sub.responsibility,
                    if sub.is_readonly { 1 } else { 0 },
                    sub.client_id,
                    sub.model_id,
                    sub.reasoning_effort,
                    sub.custom_params,
                ],
            )?;
        }

        for pid in &resolved_project_ids {
            conn.execute(
                "INSERT OR IGNORE INTO workflow_project_bindings (workflow_id, project_id, created_at)
                 VALUES (?1, ?2, ?3)",
                params![id, pid, now],
            )?;
        }
        Ok(())
    })();

    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            get_workflow(conn, &id)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn update_workflow(
    conn: &Connection,
    workflow_id: &str,
    req: UpdateWorkflowRequest,
) -> WpResult<WorkflowConfig> {
    let current = get_workflow(conn, workflow_id)?;

    let name = match req.name {
        Some(v) => validate_text_field(&v, "workflow name", 1, 120, true)?,
        None => current.name,
    };
    let description = match req.description {
        Some(v) => validate_text_field(&v, "workflow description", 0, 2000, false)?,
        None => current.description,
    };
    let prev_planner_client = current.planner.client_id.clone();
    let planner = match req.planner {
        Some(p) => validate_planner(p)?,
        None => current.planner,
    };
    let execution_rules = match req.execution_rules {
        Some(r) => validate_text_field(&r, "execution_rules", 0, 64_000, false)?,
        None => current.execution_rules,
    };
    let new_subagents = match req.subagents {
        Some(list) => Some(validate_subagents(list, &planner.client_id)?),
        None => None,
    };

    let now = Utc::now().to_rfc3339();
    crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<()> {
        if let Some(ref subagents) = new_subagents {
            for sub in subagents {
                if let Some(owner_wf_id) = conn
                    .query_row(
                        "SELECT workflow_id FROM workflow_subagents WHERE id = ?1 AND workflow_id != ?2 LIMIT 1",
                        params![&sub.id, &current.id],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                {
                    return Err(WpError::Conflict(format!(
                        "subagent id '{}' already belongs to workflow '{}'",
                        sub.id, owner_wf_id
                    )));
                }
            }
        }
        conn.execute(
            "UPDATE workflows
             SET name = ?1,
                 description = ?2,
                 planner_client_id = ?3,
                 planner_model_id = ?4,
                 planner_reasoning_effort = ?5,
                 planner_custom_params = ?6,
                 planner_responsibility = ?7,
                 execution_rules = ?8,
                 updated_at = ?9
             WHERE id = ?10",
            params![
                name,
                description,
                planner.client_id,
                planner.model_id,
                planner.reasoning_effort,
                planner.custom_params,
                planner.responsibility,
                execution_rules,
                now,
                current.id,
            ],
        )?;

        if let Some(subagents) = new_subagents {
            conn.execute(
                "DELETE FROM workflow_subagents WHERE workflow_id = ?1",
                [&current.id],
            )?;
            for sub in &subagents {
                conn.execute(
                    "INSERT INTO workflow_subagents (
                        id, workflow_id, sort_order, name, responsibility, is_readonly,
                        client_id, model_id, reasoning_effort, custom_params
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        sub.id,
                        current.id,
                        sub.sort_order,
                        sub.name,
                        sub.responsibility,
                        if sub.is_readonly { 1 } else { 0 },
                        sub.client_id,
                        sub.model_id,
                        sub.reasoning_effort,
                        sub.custom_params,
                    ],
                )?;
            }
        } else if planner.client_id != prev_planner_client {
            conn.execute(
                "UPDATE workflow_subagents SET client_id = ?1 WHERE workflow_id = ?2",
                params![planner.client_id, current.id],
            )?;
        }
        Ok(())
    })();

    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            get_workflow(conn, &current.id)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn clone_workflow(
    conn: &Connection,
    workflow_id: &str,
    req: CloneWorkflowRequest,
) -> WpResult<WorkflowConfig> {
    let source = get_workflow(conn, workflow_id)?;
    let cloned_name = match req.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(custom) => validate_text_field(custom, "workflow name", 1, 120, true)?,
        None => {
            let suffix = " (副本)";
            let max_prefix_chars = 120usize.saturating_sub(suffix.chars().count());
            let prefix: String = source.name.chars().take(max_prefix_chars).collect();
            format!("{prefix}{suffix}")
        }
    };

    let subagent_inputs: Vec<WorkflowSubagentInput> = source
        .subagents
        .into_iter()
        .map(|s| WorkflowSubagentInput {
            id: None,
            sort_order: Some(s.sort_order),
            name: s.name,
            responsibility: s.responsibility,
            is_readonly: s.is_readonly,
            client_id: s.client_id,
            model_id: s.model_id,
            reasoning_effort: s.reasoning_effort,
            custom_params: s.custom_params,
        })
        .collect();

    create_workflow(
        conn,
        CreateWorkflowRequest {
            name: cloned_name,
            description: source.description,
            planner: source.planner,
            subagents: subagent_inputs,
            execution_rules: source.execution_rules,
            bound_project_ids: Vec::new(),
        },
    )
}

pub fn delete_workflow(conn: &Connection, workflow_id: &str) -> WpResult<()> {
    let wf = get_workflow(conn, workflow_id)?;
    if wf.is_builtin {
        return Err(WpError::Validation(
            "内置默认参考工作流不可删除，可编辑或重置为默认模板".to_string(),
        ));
    }
    conn.execute("DELETE FROM workflows WHERE id = ?1", [&wf.id])?;
    Ok(())
}

pub fn reset_builtin_workflow(conn: &Connection, workflow_id: &str) -> WpResult<WorkflowConfig> {
    let current = get_workflow(conn, workflow_id)?;
    if !current.is_builtin {
        return Err(WpError::Validation(format!(
            "workflow '{}' is not a built-in template and cannot be reset",
            current.id
        )));
    }

    let seed = builtin_reference_workflow_seed();
    let now = Utc::now().to_rfc3339();

    crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<()> {
        conn.execute(
            "UPDATE workflows
             SET name = ?1,
                 description = ?2,
                 planner_client_id = ?3,
                 planner_model_id = ?4,
                 planner_reasoning_effort = ?5,
                 planner_custom_params = ?6,
                 planner_responsibility = ?7,
                 execution_rules = ?8,
                 updated_at = ?9
             WHERE id = ?10",
            params![
                seed.name,
                seed.description,
                seed.planner.client_id,
                seed.planner.model_id,
                seed.planner.reasoning_effort,
                seed.planner.custom_params,
                seed.planner.responsibility,
                seed.execution_rules,
                now,
                current.id,
            ],
        )?;

        conn.execute(
            "DELETE FROM workflow_subagents WHERE workflow_id = ?1",
            [&current.id],
        )?;
        for sub in &seed.subagents {
            conn.execute(
                "INSERT INTO workflow_subagents (
                    id, workflow_id, sort_order, name, responsibility, is_readonly,
                    client_id, model_id, reasoning_effort, custom_params
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    sub.id,
                    current.id,
                    sub.sort_order,
                    sub.name,
                    sub.responsibility,
                    if sub.is_readonly { 1 } else { 0 },
                    sub.client_id,
                    sub.model_id,
                    sub.reasoning_effort,
                    sub.custom_params,
                ],
            )?;
        }
        Ok(())
    })();

    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            get_workflow(conn, &current.id)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn set_workflow_projects(
    conn: &Connection,
    stale_days: u32,
    workflow_id: &str,
    req: SetWorkflowProjectsRequest,
) -> WpResult<WorkflowConfig> {
    let wf = get_workflow(conn, workflow_id)?;
    let mut resolved_ids = Vec::new();
    let mut seen = HashSet::new();
    for raw in &req.project_ids {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let proj = resolve_project(conn, stale_days, trimmed)?;
        if seen.insert(proj.id.clone()) {
            resolved_ids.push(proj.id);
        }
    }

    let now = Utc::now().to_rfc3339();
    crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<()> {
        conn.execute(
            "DELETE FROM workflow_project_bindings WHERE workflow_id = ?1",
            [&wf.id],
        )?;
        for pid in &resolved_ids {
            conn.execute(
                "INSERT INTO workflow_project_bindings (workflow_id, project_id, created_at)
                 VALUES (?1, ?2, ?3)",
                params![wf.id, pid, now],
            )?;
        }
        conn.execute(
            "UPDATE workflows SET updated_at = ?1 WHERE id = ?2",
            params![now, wf.id],
        )?;
        Ok(())
    })();

    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            get_workflow(conn, &wf.id)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn add_workflow_project(
    conn: &Connection,
    stale_days: u32,
    workflow_id: &str,
    project_id_or_slug: &str,
) -> WpResult<WorkflowConfig> {
    let wf = get_workflow(conn, workflow_id)?;
    let project = resolve_project(conn, stale_days, project_id_or_slug)?;
    let now = Utc::now().to_rfc3339();

    crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<()> {
        conn.execute(
            "INSERT OR IGNORE INTO workflow_project_bindings (workflow_id, project_id, created_at)
             VALUES (?1, ?2, ?3)",
            params![wf.id, project.id, now],
        )?;
        conn.execute(
            "UPDATE workflows SET updated_at = ?1 WHERE id = ?2",
            params![now, wf.id],
        )?;
        Ok(())
    })();

    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            get_workflow(conn, &wf.id)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn remove_workflow_project(
    conn: &Connection,
    stale_days: u32,
    workflow_id: &str,
    project_id_or_slug: &str,
) -> WpResult<WorkflowConfig> {
    let wf = get_workflow(conn, workflow_id)?;
    let project = resolve_project(conn, stale_days, project_id_or_slug)?;
    let now = Utc::now().to_rfc3339();

    crate::db::execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<()> {
        conn.execute(
            "DELETE FROM workflow_project_bindings WHERE workflow_id = ?1 AND project_id = ?2",
            params![wf.id, project.id],
        )?;
        conn.execute(
            "UPDATE workflows SET updated_at = ?1 WHERE id = ?2",
            params![now, wf.id],
        )?;
        Ok(())
    })();

    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            get_workflow(conn, &wf.id)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn list_workflows_for_project(
    conn: &Connection,
    stale_days: u32,
    project_id_or_path: &str,
) -> WpResult<(ProjectDto, Vec<WorkflowConfig>)> {
    let project = resolve_project(conn, stale_days, project_id_or_path)?;
    let workflows = list_workflows(conn, Some(&project.id))?;
    Ok((project, workflows))
}

// --- Custom Models Registry ---

fn row_to_custom_model(r: &rusqlite::Row<'_>) -> rusqlite::Result<CustomModelEntry> {
    Ok(CustomModelEntry {
        id: r.get(0)?,
        client_id: r.get(1)?,
        model_id: r.get(2)?,
        display_name: r.get(3)?,
        reasoning_effort: r.get(4)?,
        params_json: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
    })
}

pub fn list_custom_models(
    conn: &Connection,
    client_id: Option<&str>,
) -> WpResult<Vec<CustomModelEntry>> {
    let filter_cid = client_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    if let Some(cid) = filter_cid {
        let mut stmt = conn.prepare(
            "SELECT id, client_id, model_id, display_name, reasoning_effort, params_json, created_at, updated_at
             FROM custom_models
             WHERE client_id IS NULL OR LOWER(client_id) = ?1
             ORDER BY updated_at DESC, model_id ASC",
        )?;
        let rows = stmt.query_map([cid], row_to_custom_model)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, client_id, model_id, display_name, reasoning_effort, params_json, created_at, updated_at
             FROM custom_models
             ORDER BY updated_at DESC, model_id ASC",
        )?;
        let rows = stmt.query_map([], row_to_custom_model)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

pub fn get_custom_model(conn: &Connection, id: &str) -> WpResult<CustomModelEntry> {
    let clean_id = id.trim();
    if clean_id.is_empty() {
        return Err(WpError::Validation(
            "model entry id cannot be empty".to_string(),
        ));
    }
    conn.query_row(
        "SELECT id, client_id, model_id, display_name, reasoning_effort, params_json, created_at, updated_at
         FROM custom_models
         WHERE id = ?1",
        [clean_id],
        row_to_custom_model,
    )
    .optional()?
    .ok_or_else(|| WpError::NotFound(format!("custom model '{clean_id}' not found")))
}

struct ValidatedCustomModel {
    client_id: Option<String>,
    model_id: String,
    display_name: String,
    reasoning_effort: Option<String>,
    params_json: String,
}

fn validate_model_payload(req: UpsertCustomModelRequest) -> WpResult<ValidatedCustomModel> {
    let model_id = validate_text_field(&req.model_id, "model_id", 1, 200, true)?;
    let client_id = match req
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(c) => Some(validate_text_field(c, "client_id", 1, 64, true)?.to_ascii_lowercase()),
        None => None,
    };
    let display_name = match req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(d) => validate_text_field(d, "display_name", 1, 120, true)?,
        None => model_id.clone(),
    };
    let reasoning_effort = match req
        .reasoning_effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(r) => Some(validate_text_field(r, "reasoning_effort", 1, 64, true)?),
        None => None,
    };
    let params_json = match req
        .params_json
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let val = serde_json::from_str::<Value>(raw).map_err(|err| {
                WpError::Validation(format!("params_json must be valid JSON: {err}"))
            })?;
            if !val.is_object() {
                return Err(WpError::Validation(
                    "params_json must be a JSON object".to_string(),
                ));
            }
            raw.to_string()
        }
        None => "{}".to_string(),
    };
    Ok(ValidatedCustomModel {
        client_id,
        model_id,
        display_name,
        reasoning_effort,
        params_json,
    })
}

pub fn create_custom_model(
    conn: &Connection,
    req: UpsertCustomModelRequest,
) -> WpResult<CustomModelEntry> {
    let validated = validate_model_payload(req)?;
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO custom_models (
            id, client_id, model_id, display_name, reasoning_effort, params_json, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        params![
            id,
            validated.client_id,
            validated.model_id,
            validated.display_name,
            validated.reasoning_effort,
            validated.params_json,
            now,
        ],
    )?;
    get_custom_model(conn, &id)
}

pub fn update_custom_model(
    conn: &Connection,
    id: &str,
    req: UpsertCustomModelRequest,
) -> WpResult<CustomModelEntry> {
    let existing = get_custom_model(conn, id)?;
    let validated = validate_model_payload(req)?;
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE custom_models
         SET client_id = ?1,
             model_id = ?2,
             display_name = ?3,
             reasoning_effort = ?4,
             params_json = ?5,
             updated_at = ?6
         WHERE id = ?7",
        params![
            validated.client_id,
            validated.model_id,
            validated.display_name,
            validated.reasoning_effort,
            validated.params_json,
            now,
            existing.id,
        ],
    )?;
    get_custom_model(conn, &existing.id)
}

pub fn delete_custom_model(conn: &Connection, id: &str) -> WpResult<()> {
    let existing = get_custom_model(conn, id)?;
    conn.execute("DELETE FROM custom_models WHERE id = ?1", [&existing.id])?;
    Ok(())
}

// --- Custom Clients Registry ---

fn row_to_custom_client(r: &rusqlite::Row<'_>) -> rusqlite::Result<CustomClientEntry> {
    let skills_dir: String = r.get(9)?;
    let sessions_dir: String = r.get(10)?;
    let raw_override: String = r.get(11)?;
    let override_builtin_id = if raw_override.trim().is_empty() {
        None
    } else {
        Some(raw_override.trim().to_string())
    };
    Ok(CustomClientEntry {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        cli_command: r.get(3)?,
        launch_args_template: r.get(4)?,
        rule_file_path: r.get(5)?,
        rule_format: r.get(6)?,
        mcp_config_path: r.get(7)?,
        mcp_config_format: r.get(8)?,
        skills_dir,
        sessions_dir,
        override_builtin_id,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
    })
}

pub fn list_custom_clients(conn: &Connection) -> WpResult<Vec<CustomClientEntry>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, description, cli_command, launch_args_template,
                rule_file_path, rule_format, mcp_config_path, mcp_config_format,
                skills_dir, sessions_dir, override_builtin_id,
                created_at, updated_at
         FROM custom_clients
         ORDER BY updated_at DESC, name ASC",
    )?;
    let rows = stmt.query_map([], row_to_custom_client)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_custom_client(conn: &Connection, id: &str) -> WpResult<CustomClientEntry> {
    let clean_id = id.trim();
    if clean_id.is_empty() {
        return Err(WpError::Validation(
            "custom client id cannot be empty".to_string(),
        ));
    }
    conn.query_row(
        "SELECT id, name, description, cli_command, launch_args_template,
                rule_file_path, rule_format, mcp_config_path, mcp_config_format,
                skills_dir, sessions_dir, override_builtin_id,
                created_at, updated_at
         FROM custom_clients
         WHERE id = ?1",
        [clean_id],
        row_to_custom_client,
    )
    .optional()?
    .ok_or_else(|| WpError::NotFound(format!("custom client '{clean_id}' not found")))
}

fn validate_custom_client_id(raw_id: &str) -> WpResult<String> {
    let id = raw_id.trim().to_ascii_lowercase();
    if RESERVED_BUILTIN_CLIENT_IDS.contains(&id.as_str()) {
        return Err(WpError::Validation(format!(
            "custom client id '{id}' is reserved by built-in clients"
        )));
    }
    validate_slug(&id)?;
    Ok(id)
}

fn validate_optional_file_path(raw: Option<&str>, field: &str) -> WpResult<Option<String>> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(WpError::Validation(format!(
            "{field} cannot contain control characters"
        )));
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
            return Err(WpError::PathSafety(format!(
                "{field} has invalid home-relative path: '{trimmed}'"
            )));
        }
        if is_xdt_managed_marker_file(Path::new(rest))
            || is_xdt_managed_marker_file(Path::new(trimmed))
        {
            return Err(WpError::PathSafety(format!(
                "{field} cannot point to protected AGENTS.md.xdt-managed file"
            )));
        }
    } else {
        let path = Path::new(trimmed);
        if !path.is_absolute() {
            return Err(WpError::PathSafety(format!(
                "{field} must be an absolute path or '~/...': '{trimmed}'"
            )));
        }
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(WpError::PathSafety(format!(
                "{field} cannot contain '..' traversal: '{trimmed}'"
            )));
        }
        if is_xdt_managed_marker_file(path) {
            return Err(WpError::PathSafety(format!(
                "{field} cannot point to protected AGENTS.md.xdt-managed file"
            )));
        }
    }
    Ok(Some(trimmed.to_string()))
}

struct ValidatedCustomClient {
    name: String,
    description: String,
    cli_command: String,
    launch_args_template: String,
    rule_file_path: String,
    rule_format: String,
    mcp_config_path: Option<String>,
    mcp_config_format: Option<String>,
    skills_dir: String,
    sessions_dir: String,
    override_builtin_id: Option<String>,
}

fn validate_custom_client_fields(
    req: &UpsertCustomClientRequest,
) -> WpResult<ValidatedCustomClient> {
    let name = validate_text_field(&req.name, "custom client name", 1, 120, true)?;
    let description = validate_text_field(
        req.description.as_deref().unwrap_or(""),
        "custom client description",
        0,
        1000,
        false,
    )?;
    let cli_command = validate_text_field(
        req.cli_command.as_deref().unwrap_or(""),
        "cli_command",
        0,
        512,
        true,
    )?;
    let launch_args_template = validate_text_field(
        req.launch_args_template.as_deref().unwrap_or(""),
        "launch_args_template",
        0,
        1000,
        false,
    )?;
    let rule_file_path =
        validate_optional_file_path(req.rule_file_path.as_deref(), "rule_file_path")?
            .unwrap_or_default();
    let rule_format = req
        .rule_format
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("markdown_managed")
        .to_string();
    if rule_format != "markdown_managed" && rule_format != "dedicated_file" {
        return Err(WpError::Validation(format!(
            "unsupported rule_format '{rule_format}' (expected 'markdown_managed' or 'dedicated_file')"
        )));
    }

    let mcp_config_path =
        validate_optional_file_path(req.mcp_config_path.as_deref(), "mcp_config_path")?;
    let mcp_config_format = req
        .mcp_config_format
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    if let Some(ref fmt) = mcp_config_format {
        if fmt != "json_mcp_servers" && fmt != "toml_mcp_servers" {
            return Err(WpError::Validation(format!(
                "unsupported mcp_config_format '{fmt}' (expected 'json_mcp_servers' or 'toml_mcp_servers')"
            )));
        }
    }

    let effective_mcp_format = match (&mcp_config_path, mcp_config_format) {
        (Some(_), None) => Some("json_mcp_servers".to_string()),
        (Some(_), Some(fmt)) => Some(fmt),
        (None, fmt) => fmt,
    };

    let skills_dir =
        validate_optional_file_path(req.skills_dir.as_deref(), "skills_dir")?.unwrap_or_default();
    let sessions_dir = validate_optional_file_path(req.sessions_dir.as_deref(), "sessions_dir")?
        .unwrap_or_default();
    let override_builtin_id = req
        .override_builtin_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let norm = crate::client_registry::normalize_builtin_alias(raw);
            if crate::client_registry::find_builtin_meta(&norm).is_none() {
                return Err(WpError::Validation(format!(
                    "unknown override_builtin_id '{raw}'"
                )));
            }
            Ok(norm)
        })
        .transpose()?;

    Ok(ValidatedCustomClient {
        name,
        description,
        cli_command,
        launch_args_template,
        rule_file_path,
        rule_format,
        mcp_config_path,
        mcp_config_format: effective_mcp_format,
        skills_dir,
        sessions_dir,
        override_builtin_id,
    })
}

pub fn create_custom_client(
    conn: &Connection,
    req: UpsertCustomClientRequest,
) -> WpResult<CustomClientEntry> {
    let validated = validate_custom_client_fields(&req)?;
    let id = match req.id.as_deref() {
        Some(raw) => validate_custom_client_id(raw)?,
        None => {
            if let Some(ref ov) = validated.override_builtin_id {
                format!("override-{ov}")
            } else {
                let short = &Uuid::new_v4().to_string()[..8];
                let mut base = slugify(&validated.name, short);
                if RESERVED_BUILTIN_CLIENT_IDS.contains(&base.as_str()) {
                    base = format!("custom-{base}");
                }
                validate_custom_client_id(&base)?
            }
        }
    };

    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM custom_clients WHERE id = ?1",
        [&id],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Err(WpError::Conflict(format!(
            "custom client '{id}' already exists"
        )));
    }

    if let Some(ref ov) = validated.override_builtin_id {
        let ov_exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM custom_clients WHERE override_builtin_id = ?1",
            [ov],
            |r| r.get(0),
        )?;
        if ov_exists > 0 {
            return Err(WpError::Conflict(format!(
                "an override for built-in client '{ov}' already exists"
            )));
        }
    }

    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO custom_clients (
            id, name, description, cli_command, launch_args_template,
            rule_file_path, rule_format, mcp_config_path, mcp_config_format,
            skills_dir, sessions_dir, override_builtin_id,
            created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
        params![
            id,
            validated.name,
            validated.description,
            validated.cli_command,
            validated.launch_args_template,
            validated.rule_file_path,
            validated.rule_format,
            validated.mcp_config_path,
            validated.mcp_config_format,
            validated.skills_dir,
            validated.sessions_dir,
            validated.override_builtin_id.as_deref().unwrap_or(""),
            now,
        ],
    )?;
    get_custom_client(conn, &id)
}

pub fn update_custom_client(
    conn: &Connection,
    id: &str,
    req: UpsertCustomClientRequest,
) -> WpResult<CustomClientEntry> {
    let existing = get_custom_client(conn, id)?;
    let validated = validate_custom_client_fields(&req)?;
    if let Some(ref ov) = validated.override_builtin_id {
        let ov_exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM custom_clients WHERE override_builtin_id = ?1 AND id != ?2",
            params![ov, existing.id],
            |r| r.get(0),
        )?;
        if ov_exists > 0 {
            return Err(WpError::Conflict(format!(
                "another override for built-in client '{ov}' already exists"
            )));
        }
    }
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE custom_clients
         SET name = ?1,
             description = ?2,
             cli_command = ?3,
             launch_args_template = ?4,
             rule_file_path = ?5,
             rule_format = ?6,
             mcp_config_path = ?7,
             mcp_config_format = ?8,
             skills_dir = ?9,
             sessions_dir = ?10,
             override_builtin_id = ?11,
             updated_at = ?12
         WHERE id = ?13",
        params![
            validated.name,
            validated.description,
            validated.cli_command,
            validated.launch_args_template,
            validated.rule_file_path,
            validated.rule_format,
            validated.mcp_config_path,
            validated.mcp_config_format,
            validated.skills_dir,
            validated.sessions_dir,
            validated.override_builtin_id.as_deref().unwrap_or(""),
            now,
            existing.id,
        ],
    )?;
    get_custom_client(conn, &existing.id)
}

pub fn delete_custom_client(conn: &Connection, id: &str) -> WpResult<()> {
    let existing = get_custom_client(conn, id)?;
    conn.execute("DELETE FROM custom_clients WHERE id = ?1", [&existing.id])?;
    Ok(())
}

// --- Launch Prompt Builder ---

pub fn build_workflow_launch_prompt(
    conn: &Connection,
    data_root: &Path,
    stale_days: u32,
    budget_tokens: usize,
    workflow_id: &str,
    req: GenerateWorkflowLaunchPromptRequest,
) -> WpResult<WorkflowLaunchPromptResponse> {
    let wf = get_workflow(conn, workflow_id)?;
    let project = resolve_project(conn, stale_days, &req.project_id)?;
    let capsule =
        generate_handoff_capsule(conn, data_root, stale_days, budget_tokens, &project.id).ok();

    let target_client = req
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("# Work Flow 启动上下文：{}", wf.name));
    lines.push(String::new());
    lines.push("## 目标项目".to_string());
    lines.push(format!("- 项目名称：{} (`{}`)", project.name, project.slug));
    lines.push(format!(
        "- 本地路径：{}",
        project.local_path.as_deref().unwrap_or("(未设置本地路径)")
    ));
    lines.push(format!("- 当前状态：`{}`", project.status.as_str()));
    lines.push(format!(
        "- 下一步行动：{}",
        project.next_action.as_deref().unwrap_or("(暂无)")
    ));
    if let Some(ref cap) = capsule {
        lines.push(String::new());
        lines.push("## 项目上下文摘要（Capsule）".to_string());
        lines.push(cap.capsule_text.clone());
    }

    lines.push(String::new());
    lines.push(format!("## 工作流配置（ID: `{}`）", wf.id));
    if !wf.description.trim().is_empty() {
        lines.push(format!("- 工作流说明：{}", wf.description.trim()));
    }

    lines.push(String::new());
    lines.push("### 规划者（主控）".to_string());
    let planner_model = if wf.planner.model_id.trim().is_empty() {
        "客户端默认模型"
    } else {
        wf.planner.model_id.trim()
    };
    let planner_effort = if wf.planner.reasoning_effort.trim().is_empty() {
        "默认"
    } else {
        wf.planner.reasoning_effort.trim()
    };
    lines.push(format!(
        "- 客户端：`{}` | 模型：`{}` | 思考深度：`{}`",
        wf.planner.client_id, planner_model, planner_effort
    ));
    if !wf.planner.custom_params.trim().is_empty() {
        lines.push(format!(
            "- 自定义参数：`{}`",
            wf.planner.custom_params.trim()
        ));
    }
    if !wf.planner.responsibility.trim().is_empty() {
        lines.push(format!("- 职责说明：{}", wf.planner.responsibility.trim()));
    }

    lines.push(String::new());
    lines.push("### 子代理分工".to_string());
    if wf.subagents.is_empty() {
        lines.push("- （当前未配置独立子代理，由规划者直接统筹执行）".to_string());
    } else {
        for sub in &wf.subagents {
            let mode_tag = if sub.is_readonly {
                "[只读检查 — 严禁修改代码]"
            } else {
                "[可写实施]"
            };
            let sub_model = if sub.model_id.trim().is_empty() {
                "客户端默认模型"
            } else {
                sub.model_id.trim()
            };
            let sub_effort = if sub.reasoning_effort.trim().is_empty() {
                "默认"
            } else {
                sub.reasoning_effort.trim()
            };
            lines.push(format!(
                "{}. **{}** {} — 客户端 `{}` / 模型 `{}` / 思考深度 `{}`",
                sub.sort_order, sub.name, mode_tag, sub.client_id, sub_model, sub_effort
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
        lines.push("### 执行规则与验收规范".to_string());
        lines.push(wf.execution_rules.trim().to_string());
    }

    lines.push(String::new());
    lines.push("### 客户端联动与交接指引".to_string());
    let handoff_client = target_client.as_deref().unwrap_or("manual");
    if target_client
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case("t3"))
    {
        lines.push("- 当前目标客户端为 T3（纯文本/网页对话模式，无本地 MCP）：请直接严格遵循上述工作流规则执行；任务完成后请输出 3–5 条交接摘要，方便复制回 Work Flow。".to_string());
    } else {
        lines.push(format!(
            "- 启动后可调用 MCP 工具 `wf_context`（`project: \"{}\"`）获取最新上下文与绑定工作流，需要专精或按需托管技能时调用 `wf_skill(task: \"...\")`。",
            project.slug
        ));
        lines.push(format!(
            "- 阶段交付或收尾时，请调用 `wf_record`（`kind: \"handoff\"`，`project: \"{}\"`，`client: \"{}\"`）回写进展与下一步计划。",
            project.slug, handoff_client
        ));
    }

    Ok(WorkflowLaunchPromptResponse {
        workflow_id: wf.id,
        workflow_name: wf.name,
        project_id: project.id,
        project_slug: project.slug,
        project_name: project.name,
        project_local_path: project.local_path,
        client_id: target_client,
        prompt: lines.join("\n"),
    })
}

// --- MCP Helpers ---

pub fn mcp_workflow_list(
    conn: &Connection,
    input: WorkflowListInput,
) -> WpResult<WorkflowListOutput> {
    let workflows = list_workflows(conn, input.project_id.as_deref())?;
    let total = workflows.len();
    Ok(WorkflowListOutput { workflows, total })
}

pub fn mcp_workflow_get(conn: &Connection, input: WorkflowGetInput) -> WpResult<WorkflowGetOutput> {
    let workflow = get_workflow(conn, &input.workflow_id)?;
    Ok(WorkflowGetOutput { workflow })
}

pub fn mcp_workflow_get_for_project(
    conn: &Connection,
    stale_days: u32,
    input: WorkflowGetForProjectInput,
) -> WpResult<WorkflowGetForProjectOutput> {
    let needle = input
        .project_slug_or_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            input
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            input
                .project_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .ok_or_else(|| {
            WpError::Validation(
                "one of project_id, project_path, or project_slug_or_path must be provided"
                    .to_string(),
            )
        })?;

    let (project, workflows) = list_workflows_for_project(conn, stale_days, needle)?;
    let default_workflow = if workflows.is_empty() {
        get_workflow(conn, BUILTIN_WORKFLOW_ID).ok().or_else(|| {
            list_workflows(conn, None)
                .ok()
                .and_then(|mut all| (!all.is_empty()).then(|| all.remove(0)))
        })
    } else {
        None
    };
    let total = workflows.len();
    Ok(WorkflowGetForProjectOutput {
        project: to_summary_ref(&project),
        workflows,
        total,
        default_workflow,
    })
}
